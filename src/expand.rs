//! Word expansion: brace, tilde, parameter, command and arithmetic expansion,
//! followed by filename generation.
//!
//! Quoting is preserved with the same `\x01` escape marker used by the glob
//! matcher: characters that must stay literal are prefixed with the marker.

use crate::arith;
use crate::ast::*;
use crate::glob::{self, GlobOptions, ESC};
use crate::lexer;
use crate::shell::{Shell, VarValue};

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Context {
    /// Ordinary command word: full expansion and globbing.
    Normal,
    /// No filename generation (assignment RHS, here-doc).
    NoGlob,
    /// Pattern context (`case`, `[[ == ]]`): quoting markers kept, no glob.
    Pattern,
    /// Here-document body: double-quote-like.
    Heredoc,
}

fn is_glob_special(c: char) -> bool {
    matches!(
        c,
        '*' | '?' | '[' | ']' | '\\' | '(' | ')' | '|' | '^' | '~' | '#' | '<' | '>' | ESC
    )
}

struct Builder {
    words: Vec<String>,
    /// Parallel alternatives for the current word (more than one only in
    /// RC_EXPAND_PARAM mode, where surrounding text is replicated).
    alts: Vec<String>,
    valid: bool,
}

impl Builder {
    fn new() -> Self {
        Builder {
            words: Vec::new(),
            alts: vec![String::new()],
            valid: false,
        }
    }

    fn append_raw(alt: &mut String, s: &str) {
        if s.contains(ESC) {
            for c in s.chars() {
                if c == ESC {
                    alt.push(ESC);
                }
                alt.push(c);
            }
        } else {
            alt.push_str(s);
        }
    }

    fn append_escaped(alt: &mut String, s: &str) {
        if !s.chars().any(is_glob_special) {
            alt.push_str(s);
            return;
        }
        for c in s.chars() {
            if is_glob_special(c) {
                alt.push(ESC);
            }
            alt.push(c);
        }
    }

    fn append_value(alt: &mut String, s: &str, quoted: bool, glob_active: bool) {
        if quoted {
            Self::append_escaped(alt, s);
        } else if glob_active {
            Self::append_raw(alt, s);
        } else if !s.is_empty() {
            Self::append_escaped(alt, s);
        }
    }

    /// Literal source text: glob-active.
    fn literal(&mut self, s: &str) {
        if s.is_empty() {
            return;
        }
        for alt in &mut self.alts {
            Self::append_raw(alt, s);
        }
        self.valid = true;
    }

    /// Quoted text: every glob-special character becomes literal.
    fn quoted(&mut self, s: &str) {
        for alt in &mut self.alts {
            Self::append_escaped(alt, s);
        }
        self.valid = true;
    }

    /// Result of an expansion. When `glob_active` is false the text is treated
    /// as quoted for globbing purposes (zsh's GLOB_SUBST off).
    fn expansion(&mut self, s: &str, quoted: bool, glob_active: bool) {
        for alt in &mut self.alts {
            Self::append_value(alt, s, quoted, glob_active);
        }
        if quoted || !s.is_empty() {
            self.valid = true;
        }
    }

    /// zsh's ordinary array behaviour: the prefix applies to the first
    /// element, later elements are independent words, and the suffix follows
    /// the last one.
    fn array(&mut self, elems: &[String], quoted: bool, glob_active: bool) {
        if elems.is_empty() {
            return;
        }
        let alts = std::mem::take(&mut self.alts);
        let mut next = Vec::new();
        for alt in alts {
            for (i, e) in elems.iter().enumerate() {
                let mut s = if i == 0 { alt.clone() } else { String::new() };
                Self::append_value(&mut s, e, quoted, glob_active);
                if i + 1 == elems.len() {
                    next.push(s);
                } else if quoted || !s.is_empty() || self.valid {
                    self.words.push(s);
                }
            }
        }
        self.alts = next;
    }

    /// RC_EXPAND_PARAM / `${^a}`: surrounding text is replicated around every
    /// element, producing the cross product.
    fn array_rc(&mut self, elems: &[String], quoted: bool, glob_active: bool) {
        let alts = std::mem::take(&mut self.alts);
        let mut next = Vec::new();
        for alt in alts {
            for e in elems {
                let mut s = alt.clone();
                Self::append_value(&mut s, e, quoted, glob_active);
                next.push(s);
            }
        }
        self.alts = next;
    }

    /// IFS-split fields: empty fields are significant (unlike array()).
    fn split_fields(&mut self, elems: &[String], glob_active: bool) {
        if elems.is_empty() {
            return;
        }
        for (i, e) in elems.iter().enumerate() {
            for alt in &mut self.alts {
                Self::append_value(alt, e, false, glob_active);
            }
            if !e.is_empty() || (i + 1 == elems.len() && elems.len() > 1) {
                self.valid = true;
            }
            if i + 1 < elems.len() {
                let alts = std::mem::take(&mut self.alts);
                self.words.extend(alts);
                self.alts = vec![String::new()];
            }
        }
    }

    fn finish(mut self) -> Vec<String> {
        if self.valid || self.alts.iter().any(|a| !a.is_empty()) {
            self.words.append(&mut self.alts);
        }
        self.words
    }
}

/// Expand one word into zero or more fields.
pub fn expand_word(shell: &mut Shell, word: &Word, ctx: Context) -> Result<Vec<String>, String> {
    // Fast path: a single plain literal needs no machinery at all.
    if word.parts.len() == 1 {
        if let WordPart::Lit(s) = &word.parts[0] {
            let needs_more = s.starts_with('~')
                || (shell.options.equals && s.starts_with('='))
                || (shell.options.magic_equal_subst && s.contains("=~"))
                || (ctx != Context::Pattern && s.contains('{'))
                || (ctx == Context::Normal && glob::has_magic(s))
                || s.contains(ESC);
            if !needs_more {
                return Ok(vec![s.clone()]);
            }
        }
    }
    let brace = matches!(ctx, Context::Normal | Context::NoGlob)
        && shell.options.brace_expand
        && !shell.options.ignore_braces;
    let brace_storage;
    let variants: &[Word] = if brace && word_has_brace(word) {
        brace_storage = brace_expand(word, true);
        &brace_storage
    } else {
        std::slice::from_ref(word)
    };
    let mut out = Vec::new();
    for w in variants {
        let mut b = Builder::new();
        let needs_prefix = matches!(w.parts.first(), Some(WordPart::Lit(s))
            if s.starts_with('~')
                || (shell.options.equals && s.starts_with('='))
                || (shell.options.magic_equal_subst && s.contains("=~")));
        if needs_prefix {
            let mut parts = w.parts.clone();
            tilde_expand_first(shell, &mut parts);
            expand_parts(shell, &parts, false, ctx, &mut b)?;
        } else {
            expand_parts(shell, &w.parts, false, ctx, &mut b)?;
        }
        let fields = b.finish();
        for f in fields {
            out.push(f);
        }
    }
    // Filename generation.
    let mut final_out = Vec::new();
    for f in out {
        if ctx == Context::Normal && glob::has_magic(&f) {
            let opts = GlobOptions {
                dot_glob: shell.options.glob_dots,
                extended: shell.options.extended_glob,
                null_glob: shell.options.null_glob,
                nomatch: shell.options.nomatch,
            };
            let matches = glob::glob(Some(shell), &f, &opts)?;
            for m in matches {
                final_out.push(m);
            }
        } else if ctx == Context::Pattern {
            final_out.push(f);
        } else {
            final_out.push(glob::unescape(&f));
        }
    }
    Ok(final_out)
}

/// Expand a word as a single pattern string (markers retained).
fn word_has_brace(word: &Word) -> bool {
    word.parts.iter().any(|p| match p {
        WordPart::Lit(s) => s.contains('{'),
        _ => false,
    })
}

pub fn expand_pattern<'a>(
    shell: &mut Shell,
    word: &'a Word,
) -> Result<std::borrow::Cow<'a, str>, String> {
    if word.parts.len() == 1 {
        match &word.parts[0] {
            WordPart::Lit(s) => return Ok(std::borrow::Cow::Borrowed(s)),
            WordPart::Sq(s) | WordPart::AnsiC(s) => {
                return Ok(std::borrow::Cow::Owned(glob::quote_literal(s)))
            }
            WordPart::Dq(inner) if inner.is_empty() => return Ok(std::borrow::Cow::Borrowed("")),
            _ => {}
        }
    }
    let v = expand_word(shell, word, Context::Pattern)?;
    Ok(std::borrow::Cow::Owned(
        v.into_iter().next().unwrap_or_default(),
    ))
}

/// Expand a here-document body.
pub fn expand_heredoc(shell: &mut Shell, body: &str, quoted: bool) -> Result<String, String> {
    if quoted {
        return Ok(body.to_string());
    }
    let w = lexer::lex_heredoc_body(body);
    let mut b = Builder::new();
    expand_parts(shell, &w.parts, true, Context::Heredoc, &mut b)?;
    let fields = b.finish();
    // Quoting markers are internal; heredoc text is never globbed.
    Ok(glob::unescape(&fields.join("")))
}

fn expand_parts(
    shell: &mut Shell,
    parts: &[WordPart],
    quoted: bool,
    ctx: Context,
    b: &mut Builder,
) -> Result<(), String> {
    let glob_active = ctx == Context::Pattern || shell.options.glob_subst;
    for part in parts {
        match part {
            WordPart::Lit(s) => {
                if quoted {
                    b.quoted(s);
                } else {
                    b.literal(s);
                }
            }
            WordPart::Sq(s) | WordPart::AnsiC(s) => b.quoted(s),
            WordPart::Dq(inner) => {
                if inner.is_empty() {
                    b.quoted("");
                } else {
                    expand_parts(shell, inner, true, ctx, b)?;
                }
            }
            WordPart::Param(pe) => {
                shell.load_autoloaded_parameter(&pe.name)?;
                // Any reference realizes a zsh/watch autoload stub (zsh
                // getparamnode trigger); covers the trim fast path below.
                shell.watch_realize_named(&pe.name);
                if fast_literal_trim(shell, pe, quoted, glob_active, b)? {
                    continue;
                }
                let res = eval_param(shell, pe, quoted)?;
                if !quoted
                    && res.array_like
                    && (shell.options.rc_expand_param || pe.flags.contains('^'))
                {
                    b.array_rc(&res.values, quoted, glob_active);
                } else if !quoted && shell.options.sh_word_split {
                    let ifs = shell.get_str("IFS");
                    let mut pieces = Vec::new();
                    for v in &res.values {
                        pieces.extend(split_ifs(v, &ifs));
                    }
                    b.split_fields(&pieces, glob_active);
                } else if res.array_like && (!quoted || res.split_at) {
                    b.array(&res.values, quoted, glob_active);
                } else {
                    let s = if res.array_like {
                        res.values.join(&ifs_join(shell))
                    } else {
                        res.values.into_iter().next().unwrap_or_default()
                    };
                    b.expansion(&s, quoted, glob_active);
                }
            }
            WordPart::CmdSub { text, cache, .. } => {
                let list = match cache.get() {
                    Some(l) => l,
                    None => {
                        let l = crate::parser::parse_cmdsub(text).map_err(|e| {
                            format!("parse error in command substitution: {}", e.msg)
                        })?;
                        let _ = cache.set(l);
                        cache.get().unwrap()
                    }
                };
                let out = shell.run_capture(list)?;
                if quoted {
                    b.expansion(&out, true, glob_active);
                } else if shell.options.sh_word_split {
                    let ifs = shell.get_str("IFS");
                    let pieces = split_ifs(&out, &ifs);
                    b.split_fields(&pieces, glob_active);
                } else if ctx == Context::Normal {
                    // zsh splits unquoted command substitutions at newlines
                    // even without SH_WORD_SPLIT.
                    let pieces: Vec<String> = out.split('\n').map(|s| s.to_string()).collect();
                    b.array(&pieces, false, glob_active);
                } else {
                    b.expansion(&out, false, glob_active);
                }
            }
            WordPart::Arith { text, cache } => {
                let (v, base) = if !text.contains('$') && !text.contains('`') {
                    if text.contains("[#") {
                        let (expr, base) = arith::parse_with_base(text)?;
                        (arith::eval_with_base(shell, &expr, base)?, base)
                    } else {
                        let expr = match cache.get() {
                            Some(e) => e,
                            None => {
                                let e = arith::parse(text)?;
                                let _ = cache.set(e);
                                cache.get().unwrap()
                            }
                        };
                        (arith::eval(shell, expr)?, None)
                    }
                } else {
                    let t = {
                        let w = lexer::lex_arith_text(text);
                        expand_word(shell, &w, Context::NoGlob)?.join("")
                    };
                    let (expr, base) = arith::parse_with_base(&t)?;
                    (arith::eval_with_base(shell, &expr, base)?, base)
                };
                let formatted = match base {
                    Some(base) => arith::format_output(v, base),
                    None => v.to_zsh_string(),
                };
                b.expansion(&formatted, quoted, glob_active);
            }
            WordPart::ArrayLit(elems) => {
                let mut vals = Vec::new();
                for e in elems {
                    vals.extend(expand_word(shell, e, Context::Normal)?);
                }
                let joined = vals.join("\u{1f}");
                b.expansion(&joined, quoted, glob_active);
            }
            WordPart::ProcSub { text, dir } => {
                let path = shell.run_procsub(text, *dir)?;
                b.expansion(&path, quoted, glob_active);
            }
        }
    }
    Ok(())
}

/// Fast path: `${scalar#literal}` / `${scalar%literal}` appended straight to
/// the field being built, with no intermediate Vec or String.
fn fast_literal_trim(
    shell: &Shell,
    pe: &ParamExp,
    quoted: bool,
    glob_active: bool,
    b: &mut Builder,
) -> Result<bool, String> {
    if !pe.flags.is_empty()
        || pe.subscript.is_some()
        || pe.nested.is_some()
        || is_special_name(&pe.name)
    {
        return Ok(false);
    }
    let (side, pattern) = match &pe.op {
        ParamOp::Trim { side, pattern, .. } => (side, pattern),
        _ => return Ok(false),
    };
    let pat = match literal_pattern(pattern) {
        Some(p) => p,
        None => return Ok(false),
    };
    match shell.get_var(&pe.name) {
        Some(v) => match v.current_value(shell).as_ref() {
            VarValue::Scalar(s) => {
                let rest = match side {
                    TrimSide::Head => s.strip_prefix(pat),
                    TrimSide::Tail => s.strip_suffix(pat),
                };
                match rest {
                    Some(r) => b.expansion(r, quoted, glob_active),
                    None => b.expansion(s, quoted, glob_active),
                }
                Ok(true)
            }
            _ => Ok(false),
        },
        None => {
            if shell.options.nounset {
                return Err(format!("{}: parameter not set", pe.name));
            }
            if quoted {
                b.quoted("");
            }
            Ok(true)
        }
    }
}

fn literal_pattern(w: &Word) -> Option<&str> {
    if w.parts.len() == 1 {
        if let WordPart::Lit(s) = &w.parts[0] {
            if !s.bytes().any(|b| {
                matches!(
                    b,
                    b'*' | b'?' | b'[' | 0x01 | b'^' | b'(' | b')' | b'|' | b'~' | b'#'
                )
            }) {
                return Some(s);
            }
        }
    }
    None
}

fn remove_substring(s: &str, pat: &str, longest: bool, ext: bool) -> String {
    let starts: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    for start in starts {
        let mut ends: Vec<usize> = s[start..].char_indices().map(|(i, _)| start + i).collect();
        ends.push(s.len());
        if longest {
            ends.reverse();
        }
        for end in ends {
            if pattern_match_public(pat, &s[start..end], ext) {
                return format!("{}{}", &s[..start], &s[end..]);
            }
        }
    }
    s.to_string()
}

fn pattern_match_public(pat: &str, text: &str, ext: bool) -> bool {
    glob::pattern_match(pat, text, ext)
}

fn self_pairs(shell: &Shell, name: &str) -> Option<Vec<(String, String)>> {
    match shell.get_var(name).map(|v| &v.value) {
        Some(VarValue::Assoc(m)) => Some(m.clone()),
        _ => None,
    }
}

fn display_var_value(v: &crate::shell::Var, s: &str) -> String {
    match v.float_fmt {
        Some((p, sci)) => {
            let f: f64 = s.trim().parse().unwrap_or(0.0);
            if sci {
                // zsh -E: p significant digits, C-style exponent (e+03).
                if f == 0.0 {
                    return format!("{:.*}e+00", p.saturating_sub(1) as usize, 0.0);
                }
                let exp = f.abs().log10().floor() as i32;
                let mant = f / 10f64.powi(exp);
                format!(
                    "{:.*}e{}{:02}",
                    p.saturating_sub(1) as usize,
                    mant,
                    if exp < 0 { '-' } else { '+' },
                    exp.abs()
                )
            } else {
                format!("{:.*}", p as usize, f)
            }
        }
        None => s.to_string(),
    }
}

fn is_special_name(name: &str) -> bool {
    matches!(
        name,
        "?" | "$"
            | "!"
            | "#"
            | "@"
            | "*"
            | "-"
            | "_"
            | "0"
            | "status"
            | "pipestatus"
            | "argv"
            | "ARGC"
            | "RANDOM"
            | "SECONDS"
            | "LINENO"
            | "commands"
            | "functions"
            | "aliases"
            | "builtins"
            | "options"
            | "parameters"
            | "history"
            | "dirstack"
            | "reswords"
            | "jobstates"
            | "jobtexts"
            | "modules"
            | "mapfile"
            | "terminfo"
            | "funcstack"
            | "functrace"
            | "funcfiletrace"
            | "ZSH_SUBSHELL"
    ) || (!name.is_empty() && name.chars().all(|c| c.is_ascii_digit()))
}

/// Lazily build the `terminfo` associative array from infocmp(1).
fn ensure_terminfo(shell: &mut Shell) {
    if shell.var_exists("terminfo") {
        return;
    }
    let term = shell.get_str("TERM");
    let mut pairs: Vec<(String, String)> = Vec::new();
    if !term.is_empty() {
        if let Ok(out) = std::process::Command::new("infocmp")
            .arg("-1")
            .arg(&term)
            .output()
        {
            if out.status.success() {
                let text = String::from_utf8_lossy(&out.stdout);
                for line in text.lines() {
                    // `name=value` for string caps, `name#value` for numeric
                    // caps (the `#` is infocmp's numeric flag).
                    let parsed = line
                        .split_once('=')
                        .map(|p| (p.0, p.1, false))
                        .or_else(|| line.split_once('#').map(|p| (p.0, p.1, true)));
                    if let Some((name, val, numeric)) = parsed {
                        let name = name.trim();
                        if name.is_empty() || name.contains(' ') || name.starts_with('#') {
                            continue;
                        }
                        let val = val.trim_end_matches(',').trim_end();
                        let val = if numeric {
                            decode_terminfo_number(val)
                        } else {
                            decode_terminfo(val)
                        };
                        pairs.push((name.to_string(), val));
                    } else {
                        // Boolean capabilities are printed as `name,' with no
                        // value.
                        let name = line.trim().trim_end_matches(',');
                        if !name.is_empty()
                            && !name.contains(' ')
                            && !name.contains('|')
                            && !name.starts_with('#')
                        {
                            pairs.push((name.to_string(), String::new()));
                        }
                    }
                }
            }
        }
    }
    let mut v = crate::shell::Var {
        value: VarValue::Assoc(pairs),
        ..Default::default()
    };
    v.readonly = true;
    shell.global.insert("terminfo".into(), v);
}

/// infocmp prints some numeric capabilities in hex (`colors#0x100` on
/// Linux's ncurses); zsh stores them as plain decimal numbers (256).
fn decode_terminfo_number(s: &str) -> String {
    let hex = s.strip_prefix("0x").or_else(|| s.strip_prefix("0X"));
    match hex.and_then(|h| i64::from_str_radix(h, 16).ok()) {
        Some(v) => v.to_string(),
        None => s.to_string(),
    }
}

fn decode_terminfo(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => match chars.next() {
                Some('E') | Some('e') => out.push('\x1b'),
                Some('n') => out.push('\n'),
                Some('t') => out.push('\t'),
                Some('r') => out.push('\r'),
                Some('\\') => out.push('\\'),
                Some(',') => out.push(','),
                Some('s') => out.push(' '),
                Some(d) if d.is_digit(8) => {
                    let mut v = d.to_digit(8).unwrap();
                    let mut n = 1;
                    while n < 3 {
                        match chars.peek() {
                            Some(d2) if d2.is_digit(8) => {
                                v = v * 8 + d2.to_digit(8).unwrap();
                                chars.next();
                                n += 1;
                            }
                            _ => break,
                        }
                    }
                    if let Some(ch) = char::from_u32(v) {
                        out.push(ch);
                    }
                }
                Some(other) => out.push(other),
                None => out.push('\\'),
            },
            '^' => match chars.next() {
                Some(n) => out.push(((n.to_ascii_uppercase() as u8) & 0x1f) as char),
                None => out.push('^'),
            },
            _ => out.push(c),
        }
    }
    out
}

/// Lazily build the `commands` associative array (command name -> path).
fn ensure_commands(shell: &mut Shell) {
    if shell.var_exists("commands") {
        return;
    }
    let mut map: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
    for dir in shell.path_dirs() {
        if let Ok(rd) = std::fs::read_dir(&dir) {
            for e in rd.flatten() {
                if let Ok(ft) = e.file_type() {
                    if ft.is_file() || ft.is_symlink() {
                        let name = crate::shell::os_to_string(&e.file_name());
                        let path = crate::shell::os_to_string(e.path().as_os_str());
                        map.entry(name).or_insert(path);
                    }
                }
            }
        }
    }
    let pairs: Vec<(String, String)> = map.into_iter().collect();
    let mut v = crate::shell::Var {
        value: VarValue::Assoc(pairs),
        ..Default::default()
    };
    v.readonly = true;
    shell.global.insert("commands".into(), v);
}

fn ifs_join(shell: &Shell) -> String {
    let ifs = shell.get_str("IFS");
    ifs.chars().next().unwrap_or(' ').to_string()
}

fn tilde_expand_first(shell: &mut Shell, parts: &mut [WordPart]) {
    if let Some(WordPart::Lit(s)) = parts.first_mut() {
        if let Some(rest) = s.strip_prefix('~') {
            let (user, tail) = match rest.find('/') {
                Some(i) => (&rest[..i], &rest[i..]),
                None => (rest, ""),
            };
            let home = if user.is_empty() {
                Some(shell.get_str("HOME"))
            } else if user == "+" {
                Some(shell.get_str("PWD"))
            } else if user == "-" {
                Some(shell.get_str("OLDPWD"))
            } else if user.chars().all(|c| c.is_ascii_digit()) {
                let n: usize = user.parse().unwrap_or(0);
                shell.dir_stack.get(n.wrapping_sub(1)).cloned()
            } else {
                lookup_home(user)
            };
            if let Some(h) = home {
                *s = format!("{h}{tail}");
            }
        } else if shell.options.equals {
            if let Some(rest) = s.strip_prefix('=') {
                if !rest.is_empty() && !rest.starts_with('/') {
                    let (cmd, tail) = match rest.find('/') {
                        Some(i) => (&rest[..i], &rest[i..]),
                        None => (rest, ""),
                    };
                    if let Some(path) = shell.find_command(cmd) {
                        *s = format!("{}{}", crate::shell::os_to_string(path.as_os_str()), tail);
                    }
                }
            }
        }
        if shell.options.magic_equal_subst {
            if let Some(pos) = s.find("=~") {
                let prefix = s[..pos + 1].to_string();
                let rest = &s[pos + 2..];
                let (user, tail) = match rest.find('/') {
                    Some(i) => (&rest[..i], &rest[i..]),
                    None => (rest, ""),
                };
                let home = if user.is_empty() {
                    Some(shell.get_str("HOME"))
                } else {
                    lookup_home(user)
                };
                if let Some(h) = home {
                    *s = format!("{prefix}{h}{tail}");
                }
            }
        }
    }
}

fn lookup_home(user: &str) -> Option<String> {
    // getpwnam consults the system directory service, unlike /etc/passwd.
    let cuser = std::ffi::CString::new(user).ok()?;
    unsafe {
        let pw = libc::getpwnam(cuser.as_ptr());
        if pw.is_null() {
            return None;
        }
        std::ffi::CStr::from_ptr((*pw).pw_dir)
            .to_str()
            .ok()
            .map(str::to_string)
    }
}

// ---------------- Brace expansion ----------------

#[derive(Clone)]
enum BElem {
    Ch(char),
    Part(WordPart),
}

fn brace_expand(word: &Word, enabled: bool) -> Vec<Word> {
    if !enabled {
        return vec![word.clone()];
    }
    let parts = &word.parts;
    for (i, part) in parts.iter().enumerate() {
        let s = match part {
            WordPart::Lit(s) => s,
            _ => continue,
        };
        for (pi, c) in s.char_indices() {
            if c != '{' {
                continue;
            }
            if let Some(expanded) = try_brace_at(parts, i, pi) {
                let mut out = Vec::new();
                for w in expanded {
                    out.extend(brace_expand(&w, true));
                }
                return out;
            }
        }
    }
    vec![word.clone()]
}

/// Attempt brace expansion for the `{` at part `start_i`, byte `start_pi`.
fn try_brace_at(parts: &[WordPart], start_i: usize, start_pi: usize) -> Option<Vec<Word>> {
    let mut elems: Vec<BElem> = Vec::new();
    let mut depth = 0usize;
    let mut found_end: Option<(usize, usize)> = None;
    'outer: for i in start_i..parts.len() {
        match &parts[i] {
            WordPart::Lit(s) => {
                let begin = if i == start_i { start_pi } else { 0 };
                for (off, c) in s[begin..].char_indices() {
                    let pos = begin + off;
                    if i == start_i && pos == start_pi {
                        depth = 1;
                        continue;
                    }
                    match c {
                        '{' => {
                            depth += 1;
                            elems.push(BElem::Ch(c));
                        }
                        '}' => {
                            depth = depth.saturating_sub(1);
                            if depth == 0 {
                                found_end = Some((i, pos));
                                break 'outer;
                            }
                            elems.push(BElem::Ch(c));
                        }
                        _ => elems.push(BElem::Ch(c)),
                    }
                }
            }
            other => elems.push(BElem::Part(other.clone())),
        }
    }
    let (end_i, end_pi) = found_end?;

    // Split on top-level commas.
    let mut alts: Vec<Vec<BElem>> = vec![Vec::new()];
    let mut d = 0i32;
    for e in elems {
        match &e {
            BElem::Ch('{') => {
                d += 1;
                alts.last_mut().unwrap().push(e);
            }
            BElem::Ch('}') => {
                d -= 1;
                alts.last_mut().unwrap().push(e);
            }
            BElem::Ch(',') if d == 0 => alts.push(Vec::new()),
            _ => alts.last_mut().unwrap().push(e),
        }
    }
    let alternatives: Vec<Vec<BElem>> = if alts.len() > 1 {
        alts
    } else {
        // Range? Only when the whole inner text is literal characters.
        let mut text = String::new();
        for e in &alts[0] {
            match e {
                BElem::Ch(c) => text.push(*c),
                _ => return None,
            }
        }
        match brace_range(&text) {
            Some(range) => range
                .into_iter()
                .map(|r| r.chars().map(BElem::Ch).collect())
                .collect(),
            None => return None,
        }
    };

    let start_s = match &parts[start_i] {
        WordPart::Lit(s) => s,
        _ => return None,
    };
    let end_s = match &parts[end_i] {
        WordPart::Lit(s) => s,
        _ => return None,
    };
    let prefix = &start_s[..start_pi];
    let suffix = &end_s[end_pi + 1..];

    let mut result = Vec::new();
    for alt in alternatives {
        let mut np: Vec<WordPart> = parts[..start_i].to_vec();
        if !prefix.is_empty() {
            np.push(WordPart::Lit(prefix.to_string()));
        }
        push_elems(&mut np, alt);
        if !suffix.is_empty() {
            np.push(WordPart::Lit(suffix.to_string()));
        }
        np.extend(parts[end_i + 1..].iter().cloned());
        result.push(Word::new(np));
    }
    Some(result)
}

fn push_elems(out: &mut Vec<WordPart>, elems: Vec<BElem>) {
    let mut lit = String::new();
    for e in elems {
        match e {
            BElem::Ch(c) => lit.push(c),
            BElem::Part(p) => {
                if !lit.is_empty() {
                    out.push(WordPart::Lit(std::mem::take(&mut lit)));
                }
                out.push(p);
            }
        }
    }
    if !lit.is_empty() {
        out.push(WordPart::Lit(lit));
    }
}

fn brace_range(inner: &str) -> Option<Vec<String>> {
    let parts: Vec<&str> = inner.split("..").collect();
    if parts.len() < 2 || parts.len() > 3 {
        return None;
    }
    let step_given = if parts.len() == 3 {
        Some(parts[2].parse::<i64>().ok()?)
    } else {
        None
    };
    if let (Ok(a), Ok(b)) = (parts[0].parse::<i64>(), parts[1].parse::<i64>()) {
        let pad = (parts[0].len() > 1 && parts[0].starts_with('0'))
            || (parts[1].len() > 1 && parts[1].starts_with('0'));
        let step = step_given.unwrap_or(if a <= b { 1 } else { -1 }).abs();
        if step == 0 {
            return None;
        }
        let mut out = Vec::new();
        if a <= b {
            let mut v = a;
            while v <= b {
                out.push(if pad {
                    format!("{:0width$}", v, width = parts[0].len().max(parts[1].len()))
                } else {
                    v.to_string()
                });
                if out.len() > 100_000 {
                    return None;
                }
                v += step;
            }
        } else {
            let mut v = a;
            while v >= b {
                out.push(if pad {
                    format!("{:0width$}", v, width = parts[0].len().max(parts[1].len()))
                } else {
                    v.to_string()
                });
                if out.len() > 100_000 {
                    return None;
                }
                v -= step;
            }
        }
        return Some(out);
    }
    let ac: Vec<char> = parts[0].chars().collect();
    let bc: Vec<char> = parts[1].chars().collect();
    if ac.len() == 1 && bc.len() == 1 {
        let a = ac[0] as i64;
        let b = bc[0] as i64;
        let step = step_given.unwrap_or(if a <= b { 1 } else { -1 }).abs();
        if step == 0 {
            return None;
        }
        let mut out = Vec::new();
        if a <= b {
            let mut v = a;
            while v <= b {
                out.push(char::from_u32(v as u32)?.to_string());
                v += step;
            }
        } else {
            let mut v = a;
            while v >= b {
                out.push(char::from_u32(v as u32)?.to_string());
                v -= step;
            }
        }
        return Some(out);
    }
    None
}

// ---------------- Parameter expansion ----------------

struct ParamResult {
    values: Vec<String>,
    array_like: bool,
    split_at: bool,
}

#[derive(Debug, Clone)]
enum Flag {
    Upper,
    Lower,
    Quote(u8),
    Split(String),
    Join(String),
    Keys,
    Values,
    SortAsc,
    SortDesc,
    Unique,
    Index,
    Type,
    At,
    Eval,
    Prompt,
    Indirect,
    HistMod(char),
    Cap,
    PadLeft(usize, char),
    PadRight(usize, char),
    ForceArray,
    SplitIfs,
    NumericSort,
    MatchOnly,
    SplitNewline,
    JoinNewline,
    ShellWords,
    SortByKey,
    SubstringSearch,
    CountWords,
    Unquote,
    CharCode,
}

fn parse_flags(raw: &str) -> Vec<Flag> {
    let mut out = Vec::new();
    let chars: Vec<char> = raw.chars().collect();
    let mut i = 0;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            'U' => out.push(Flag::Upper),
            'L' => out.push(Flag::Lower),
            'q' => {
                let mut n = 1;
                while i < chars.len() && chars[i] == 'q' && n < 3 {
                    n += 1;
                    i += 1;
                }
                if n == 1 && i < chars.len() && matches!(chars[i], '-' | '+') {
                    i += 1;
                    n = 0;
                }
                out.push(Flag::Quote(n));
            }
            'Q' => out.push(Flag::Unquote),
            '#' => out.push(Flag::CharCode),
            's' => {
                // s:sep: (any delimiter may replace ':')
                if i < chars.len() {
                    let delim = chars[i];
                    i += 1;
                    let mut sep = String::new();
                    while i < chars.len() && chars[i] != delim {
                        if chars[i] == '\\' && i + 1 < chars.len() {
                            i += 1;
                        }
                        sep.push(chars[i]);
                        i += 1;
                    }
                    if i < chars.len() {
                        i += 1;
                    }
                    out.push(Flag::Split(sep));
                }
            }
            'j' => {
                if i < chars.len() && chars[i] != ' ' {
                    let delim = chars[i];
                    i += 1;
                    let mut sep = String::new();
                    while i < chars.len() && chars[i] != delim {
                        sep.push(chars[i]);
                        i += 1;
                    }
                    if i < chars.len() {
                        i += 1;
                    }
                    out.push(Flag::Join(sep));
                } else {
                    out.push(Flag::Join(" ".into()));
                }
            }
            'k' => out.push(Flag::Keys),
            'v' => out.push(Flag::Values),
            'o' => out.push(Flag::SortAsc),
            'O' => out.push(Flag::SortDesc),
            'u' => out.push(Flag::Unique),
            'i' => out.push(Flag::Index),
            't' => out.push(Flag::Type),
            '@' => out.push(Flag::At),
            '%' => out.push(Flag::Prompt),
            'e' => out.push(Flag::Eval),
            'P' => out.push(Flag::Indirect),
            'H' => out.push(Flag::HistMod('h')),
            'T' => out.push(Flag::HistMod('t')),
            'R' => out.push(Flag::HistMod('r')),
            'E' => out.push(Flag::HistMod('e')),
            'C' => out.push(Flag::Cap),
            'l' | 'r' => {
                // l:width::fill:
                let mut width = 0usize;
                let mut fill = ' ';
                if i < chars.len() && chars[i] == ':' {
                    i += 1;
                    let mut w = String::new();
                    while i < chars.len() && chars[i] != ':' {
                        w.push(chars[i]);
                        i += 1;
                    }
                    width = w.parse().unwrap_or(0);
                    if i < chars.len() {
                        i += 1; // ':' after width
                    }
                    if i < chars.len() && chars[i] == ':' {
                        i += 1; // ':' before fill
                        let mut f = String::new();
                        while i < chars.len() && chars[i] != ':' {
                            f.push(chars[i]);
                            i += 1;
                        }
                        if let Some(ch) = f.chars().next() {
                            fill = ch;
                        }
                        if i < chars.len() {
                            i += 1;
                        }
                    }
                }
                out.push(if c == 'l' {
                    Flag::PadLeft(width, fill)
                } else {
                    Flag::PadRight(width, fill)
                });
            }
            '^' => out.push(Flag::ForceArray),
            '=' => out.push(Flag::SplitIfs),
            'n' => out.push(Flag::NumericSort),
            'M' => out.push(Flag::MatchOnly),
            'f' => out.push(Flag::SplitNewline),
            'F' => out.push(Flag::JoinNewline),
            'z' => out.push(Flag::ShellWords),
            'a' => out.push(Flag::SortByKey),
            'S' => out.push(Flag::SubstringSearch),
            'w' => out.push(Flag::CountWords),
            ':' => {}
            _ => {}
        }
    }
    out
}

fn eval_param(shell: &mut Shell, pe: &ParamExp, quoted: bool) -> Result<ParamResult, String> {
    // Fast path: plain name, no flags/subscript, simple trim or no-op.
    if pe.flags.is_empty()
        && pe.subscript.is_none()
        && pe.nested.is_none()
        && !is_special_name(&pe.name)
    {
        match &pe.op {
            ParamOp::None => {
                if let Some(v) = shell.get_var(&pe.name) {
                    match v.current_value(shell).as_ref() {
                        VarValue::Scalar(s) => {
                            return Ok(ParamResult {
                                values: vec![display_var_value(v, s)],
                                array_like: false,
                                split_at: false,
                            })
                        }
                        VarValue::Array(a) => {
                            return Ok(ParamResult {
                                values: a.clone(),
                                array_like: true,
                                split_at: false,
                            })
                        }
                        VarValue::Assoc(m) => {
                            return Ok(ParamResult {
                                values: m.iter().map(|(_, v)| v.clone()).collect(),
                                array_like: true,
                                split_at: false,
                            })
                        }
                    }
                }
                if shell.options.nounset {
                    return Err(format!("{}: parameter not set", pe.name));
                }
                return Ok(ParamResult {
                    values: Vec::new(),
                    array_like: false,
                    split_at: false,
                });
            }
            ParamOp::Trim {
                side,
                longest,
                pattern,
            } => {
                let pat = expand_pattern(shell, pattern)?;
                let ext = shell.options.extended_glob;
                let mut values = Vec::new();
                let mut array_like = false;
                if let Some(v) = shell.get_var(&pe.name) {
                    match v.current_value(shell).as_ref() {
                        VarValue::Scalar(s) => {
                            let r = match side {
                                TrimSide::Head => glob::remove_prefix(s, &pat, *longest, ext),
                                TrimSide::Tail => glob::remove_suffix(s, &pat, *longest, ext),
                            };
                            values.push(r.into_owned());
                        }
                        VarValue::Array(a) => {
                            array_like = true;
                            for s in a {
                                let r = match side {
                                    TrimSide::Head => glob::remove_prefix(s, &pat, *longest, ext),
                                    TrimSide::Tail => glob::remove_suffix(s, &pat, *longest, ext),
                                };
                                values.push(r.into_owned());
                            }
                        }
                        VarValue::Assoc(m) => {
                            array_like = true;
                            for (_, s) in m {
                                let r = match side {
                                    TrimSide::Head => glob::remove_prefix(s, &pat, *longest, ext),
                                    TrimSide::Tail => glob::remove_suffix(s, &pat, *longest, ext),
                                };
                                values.push(r.into_owned());
                            }
                        }
                    }
                }
                return Ok(ParamResult {
                    values,
                    array_like,
                    split_at: false,
                });
            }
            _ => {}
        }
    }
    let flags = parse_flags(&pe.flags);
    let mut array_like = false;
    let mut split_at = false;
    let mut param_unset = false;
    let mut special_pairs: Option<Vec<(String, String)>> = None;
    let mut subscript_done = false;
    let mut expanded_subscript = None;
    // True only when a subscript selecting a single element/key (not `@`/`*`)
    // was applied; used by `${+name}` / `$+name` to decide between "is the
    // parameter set" and "is that element set".
    let mut specific_sub = false;

    // Base values.
    let mut values: Vec<String>;
    let name = pe.name.as_str();
    if let Some(word) = &pe.nested {
        values = expand_word(shell, word, Context::NoGlob)?;
        array_like = values.len() > 1;
    } else {
        match name {
            "?" => values = vec![shell.last_status.to_string()],
            "$" => values = vec![shell.pid.to_string()],
            "!" => values = vec![shell.last_bg_pid.map(|p| p.to_string()).unwrap_or_default()],
            "#" => values = vec![shell.positional.len().to_string()],
            "@" => {
                values = shell.positional.clone();
                array_like = true;
                split_at = true;
            }
            "*" => {
                values = shell.positional.clone();
                array_like = true;
            }
            "0" => values = vec![shell.arg0.clone()],
            "-" => values = vec![option_letters(shell)],
            "_" => values = vec![shell.last_arg.clone()],
            n if !n.is_empty() && n.chars().all(|c| c.is_ascii_digit()) => {
                let idx: usize = n.parse().unwrap_or(0);
                if idx == 0 {
                    // `$00`, `$000`, ... denote positional parameter 0, i.e.
                    // `$0` (zsh parses all-digit names with zstrtol).
                    values = vec![shell.arg0.clone()];
                } else if let Some(v) = shell.positional.get(idx - 1) {
                    values = vec![v.clone()];
                } else {
                    // Unset positional: keep one empty element for value
                    // expansion, but record it as unset so `${+N}`/`$+N` and
                    // NOUNSET behave like zsh.
                    values = vec![String::new()];
                    param_unset = true;
                }
            }
            _ => {
                let mut assoc = false;
                let special_array = matches!(
                    name,
                    "pipestatus"
                        | "argv"
                        | "dirstack"
                        | "history"
                        | "funcstack"
                        | "functrace"
                        | "funcfiletrace"
                );
                match name {
                    "pipestatus" => {
                        values = shell.pipestatus.iter().map(|s| s.to_string()).collect();
                        array_like = true;
                    }
                    "argv" => {
                        values = shell.positional.clone();
                        array_like = true;
                    }
                    "ARGC" => values = vec![shell.positional.len().to_string()],
                    "status" => values = vec![shell.last_status.to_string()],
                    "RANDOM" => values = vec![shell.random().to_string()],
                    "SECONDS" => values = vec![shell.start_time.elapsed().as_secs().to_string()],
                    "LINENO" => values = vec![shell.line_no.to_string()],
                    "ZSH_SUBSHELL" => values = vec![shell.subshell_level.to_string()],
                    "funcstack" => {
                        values = shell.func_stack.iter().rev().cloned().collect();
                        array_like = true;
                    }
                    "functrace" | "funcfiletrace" => {
                        values = shell
                            .func_stack
                            .iter()
                            .map(|n| format!("{n}:{}", shell.line_no))
                            .collect();
                        array_like = true;
                    }
                    "terminfo" => {
                        ensure_terminfo(shell);
                        values = Vec::new();
                        if let Some(crate::shell::Var {
                            value: VarValue::Assoc(m),
                            ..
                        }) = shell.get_var("terminfo")
                        {
                            values = m.iter().map(|(_, v)| v.clone()).collect();
                            special_pairs = Some(m.clone());
                            array_like = true;
                            assoc = true;
                        }
                    }
                    "commands" => {
                        ensure_commands(shell);
                        values = Vec::new();
                        if let Some(crate::shell::Var {
                            value: VarValue::Assoc(m),
                            ..
                        }) = shell.get_var("commands")
                        {
                            values = m.iter().map(|(_, v)| v.clone()).collect();
                            special_pairs = Some(m.clone());
                            array_like = true;
                            assoc = true;
                        }
                    }
                    "functions" => {
                        let mut pairs: Vec<(String, String)> = shell
                            .functions
                            .keys()
                            .map(|k| (k.clone(), "() { }".to_string()))
                            .collect();
                        pairs.sort();
                        values = pairs.iter().map(|(_, v)| v.clone()).collect();
                        special_pairs = Some(pairs);
                        array_like = true;
                        assoc = true;
                    }
                    "aliases" => {
                        let mut pairs: Vec<(String, String)> = shell
                            .aliases
                            .iter()
                            .map(|(k, v)| (k.clone(), v.clone()))
                            .collect();
                        pairs.sort();
                        values = pairs.iter().map(|(_, v)| v.clone()).collect();
                        special_pairs = Some(pairs);
                        array_like = true;
                        assoc = true;
                    }
                    "builtins" => {
                        let pairs: Vec<(String, String)> = crate::builtins::builtin_names(shell)
                            .map(|n| {
                                let state = if crate::builtins::defined_builtin(shell, n) {
                                    "defined"
                                } else {
                                    "undefined"
                                };
                                (n.to_owned(), state.to_owned())
                            })
                            .collect();
                        values = pairs.iter().map(|(_, v)| v.clone()).collect();
                        special_pairs = Some(pairs);
                        array_like = true;
                        assoc = true;
                    }
                    "options" => {
                        let pairs: Vec<(String, String)> = crate::shell::OPTION_NAMES
                            .iter()
                            .map(|n| {
                                (
                                    n.to_string(),
                                    if shell.get_option(n) == Some(true) {
                                        "on".to_string()
                                    } else {
                                        "off".to_string()
                                    },
                                )
                            })
                            .collect();
                        values = pairs.iter().map(|(_, v)| v.clone()).collect();
                        special_pairs = Some(pairs);
                        array_like = true;
                        assoc = true;
                    }
                    "parameters" => {
                        if let Some(subscript) = &pe.subscript {
                            let key = expand_word(shell, subscript, Context::NoGlob)?.join("");
                            let key = glob::unescape(&key);
                            // ${parameters[WATCH]} goes through
                            // getparamnode, so a stub side realizes here
                            // and the scan below renders the real types.
                            shell.watch_realize_named(&key);
                            if !shell.module_autoloads.is_empty() {
                                shell.load_autoloaded_parameter(&key)?;
                            }
                            expanded_subscript = Some(key);
                        }
                        let mut pairs: Vec<(String, String)> = shell
                            .global
                            .iter()
                            .map(|(k, v)| {
                                if v.watch_stub {
                                    // PM_AUTOLOAD: the scan does not
                                    // trigger, so stubs render their
                                    // autoload type (parameter.c
                                    // paramtypestr).
                                    return (k.clone(), "undefined".to_string());
                                }
                                if let Some(parameter) = v.module_parameter {
                                    return (k.clone(), parameter.type_name(v.exported));
                                }
                                let t = match &v.value {
                                    VarValue::Scalar(_) => {
                                        if v.integer {
                                            "integer"
                                        } else if v.exported {
                                            "export-scalar"
                                        } else {
                                            "scalar"
                                        }
                                    }
                                    VarValue::Array(_) => "array",
                                    VarValue::Assoc(_) => "association",
                                };
                                (k.clone(), t.to_string())
                            })
                            .collect();
                        pairs.extend(
                            shell
                                .autoload_parameter_names()
                                .filter(|name| !shell.global.contains_key(*name))
                                .map(|name| (name.to_owned(), "undefined".to_owned())),
                        );
                        pairs.sort();
                        values = pairs.iter().map(|(_, v)| v.clone()).collect();
                        special_pairs = Some(pairs);
                        array_like = true;
                        assoc = true;
                    }
                    "history" => {
                        values = shell.history.clone();
                        array_like = true;
                    }
                    "mapfile" => {
                        if let Some(sub) = &pe.subscript {
                            let subwords = expand_word(shell, sub, Context::NoGlob)?;
                            let path = subwords.join("");
                            values = vec![std::fs::read(&crate::shell::string_to_os(&path))
                                .map(|b| crate::shell::bytes_to_string(&b))
                                .unwrap_or_default()];
                            subscript_done = true;
                        } else {
                            let mut pairs: Vec<(String, String)> = Vec::new();
                            if let Ok(rd) = std::fs::read_dir(".") {
                                for e in rd.flatten() {
                                    pairs.push((
                                        crate::shell::os_to_string(&e.file_name()),
                                        String::new(),
                                    ));
                                }
                            }
                            pairs.sort();
                            values = pairs.iter().map(|(_, v)| v.clone()).collect();
                            special_pairs = Some(pairs);
                            array_like = true;
                            assoc = true;
                        }
                    }
                    "dirstack" => {
                        values = shell.dir_stack.clone();
                        array_like = true;
                    }
                    "reswords" => {
                        let words = [
                            "if", "then", "else", "elif", "fi", "for", "while", "until", "do",
                            "done", "case", "esac", "function", "repeat", "select", "time", "in",
                            "[[", "]]", "{", "}",
                        ];
                        let pairs: Vec<(String, String)> = words
                            .iter()
                            .map(|w| (w.to_string(), "reserved".to_string()))
                            .collect();
                        values = pairs.iter().map(|(_, v)| v.clone()).collect();
                        special_pairs = Some(pairs);
                        array_like = true;
                        assoc = true;
                    }
                    "jobstates" | "jobtexts" => {
                        let is_states = name == "jobstates";
                        let pairs: Vec<(String, String)> = shell
                            .jobs
                            .iter()
                            .map(|j| {
                                let v = if is_states {
                                    match j.state {
                                        crate::shell::JobState::Running => "running",
                                        crate::shell::JobState::Stopped => "suspended",
                                        crate::shell::JobState::Done(_) => "done",
                                    }
                                    .to_string()
                                } else {
                                    j.cmd.clone()
                                };
                                (j.id.to_string(), v)
                            })
                            .collect();
                        values = pairs.iter().map(|(_, v)| v.clone()).collect();
                        special_pairs = Some(pairs);
                        array_like = true;
                        assoc = true;
                    }
                    "modules" => {
                        let mut pairs: Vec<_> = shell
                            .loaded_modules
                            .iter()
                            .map(|&name| (name.to_owned(), "loaded".to_owned()))
                            .collect();
                        pairs.extend(shell.module_autoloads.iter().filter_map(
                            |(&name, entries)| {
                                (!entries.is_empty() && !shell.loaded_modules.contains(name))
                                    .then(|| (name.to_owned(), "autoloaded".to_owned()))
                            },
                        ));
                        pairs.extend(
                            shell
                                .module_aliases
                                .iter()
                                .map(|(name, target)| (name.clone(), format!("alias:{target}"))),
                        );
                        values = pairs.iter().map(|(_, state)| state.clone()).collect();
                        special_pairs = Some(pairs);
                        array_like = true;
                        assoc = true;
                    }
                    _ => match shell.get_var(name) {
                        Some(v) => match v.current_value(shell).as_ref() {
                            VarValue::Scalar(s) => values = vec![display_var_value(v, s)],
                            VarValue::Array(a) => {
                                values = a.clone();
                                array_like = true;
                            }
                            VarValue::Assoc(m) => {
                                values = m.iter().map(|(_, v)| v.clone()).collect();
                                if v.module_parameter
                                    == Some(crate::module_parameter::ModuleParameter::Sysparams)
                                {
                                    special_pairs = Some(m.clone());
                                }
                                array_like = true;
                                assoc = true;
                            }
                        },
                        None => {
                            values = Vec::new();
                            param_unset = true;
                        }
                    },
                }
                if !subscript_done && !param_unset {
                    if let Some(sub) = &pe.subscript {
                        let subtext = match expanded_subscript.take() {
                            Some(key) => key,
                            None => expand_word(shell, sub, Context::NoGlob)?.join(""),
                        };
                        specific_sub = !(subtext == "@" || subtext == "*");
                        if let Some(pairs) = &special_pairs {
                            if subtext == "@" || subtext == "*" {
                                values = pairs.iter().map(|(_, v)| v.clone()).collect();
                                split_at = subtext == "@";
                                array_like = true;
                            } else {
                                values = pairs
                                    .iter()
                                    .find(|(k, _)| *k == subtext)
                                    .map(|(_, v)| vec![v.clone()])
                                    .unwrap_or_default();
                                array_like = false;
                            }
                        } else if shell.get_var(name).is_some_and(|v| {
                            v.module_parameter.is_some() && matches!(v.value, VarValue::Array(_))
                        }) {
                            if subtext == "@" || subtext == "*" {
                                split_at = subtext == "@";
                            } else {
                                values =
                                    select_array_subscript(shell, &values, subtext.trim(), true)?;
                                array_like = subtext.contains(',');
                            }
                        } else if special_array {
                            if subtext == "@" || subtext == "*" {
                                split_at = subtext == "@";
                            } else {
                                let n = arith::eval_str(shell, &subtext).unwrap_or(1);
                                let pos = if n <= 0 { 0 } else { (n - 1) as usize };
                                values = values.get(pos).cloned().into_iter().collect();
                                array_like = false;
                            }
                        } else {
                            let selected = select_subscript(shell, name, &subtext, assoc)?;
                            values = selected;
                            array_like = true;
                            if subtext == "@" {
                                split_at = true;
                            }
                            if subtext == "*" {
                                split_at = false;
                            }
                        }
                    }
                }
            }
        }
    }

    // NOUNSET: referring to an unset parameter is an error unless a default
    // operator can handle it.
    if param_unset && shell.options.nounset {
        match &pe.op {
            ParamOp::Default { .. }
            | ParamOp::Assign { .. }
            | ParamOp::Alt { .. }
            | ParamOp::Error { .. }
            | ParamOp::IsSet => {}
            _ => return Err(format!("{name}: parameter not set")),
        }
    }

    // Primary operation.
    match &pe.op {
        ParamOp::None => {}
        ParamOp::IsSet => {
            // zsh: `${+name}` / `$+name` yield 1 when the parameter is set.
            // With a single-element/key subscript the check is whether that
            // element is set; with `[@]`/`[*]` (or no subscript) it is whether
            // the parameter itself exists, so a declared-but-empty array still
            // counts as set.
            let is_set = if specific_sub {
                !values.is_empty()
            } else {
                !param_unset
            };
            values = vec![if is_set { "1" } else { "0" }.to_string()];
            array_like = false;
            split_at = false;
        }
        ParamOp::Length => {
            let n = if array_like {
                values.len()
            } else {
                let v = values.first().map(|s| s.as_str()).unwrap_or("");
                if flags.iter().any(|f| matches!(f, Flag::CountWords)) {
                    v.split_whitespace().count()
                } else if shell.options.multibyte {
                    v.chars().count()
                } else {
                    crate::shell::string_to_bytes(v).len()
                }
            };
            values = vec![n.to_string()];
            array_like = false;
            split_at = false;
        }
        ParamOp::Default { colon, word }
        | ParamOp::Assign { colon, word }
        | ParamOp::Alt { colon, word }
        | ParamOp::Error { colon, word } => {
            let is_set = !values.is_empty();
            let empty = values.is_empty() || values.iter().all(|v| v.is_empty());
            let trigger = if *colon { empty } else { !is_set };
            match &pe.op {
                ParamOp::Default { .. } => {
                    if trigger {
                        let mut def = expand_word(shell, word, Context::NoGlob)?;
                        if def.is_empty() {
                            def.push(String::new());
                        }
                        values = def;
                        array_like = false;
                        split_at = false;
                    }
                }
                ParamOp::Assign { .. } => {
                    if trigger {
                        if name.is_empty() {
                            return Err("not an identifier: ".into());
                        }
                        let mut def = expand_word(shell, word, Context::NoGlob)?;
                        if def.is_empty() {
                            def.push(String::new());
                        }
                        shell.set_scalar(name, def.join(" "));
                        values = def;
                        array_like = false;
                        split_at = false;
                    }
                }
                ParamOp::Alt { .. } => {
                    if trigger {
                        values = Vec::new();
                        array_like = false;
                        split_at = false;
                    } else {
                        values = expand_word(shell, word, Context::NoGlob)?;
                        array_like = false;
                        split_at = false;
                    }
                }
                ParamOp::Error { .. } => {
                    if trigger {
                        let msg = expand_word(shell, word, Context::NoGlob)?.join(" ");
                        let msg = if msg.is_empty() {
                            format!("{name}: parameter not set")
                        } else {
                            format!("{name}: {msg}")
                        };
                        return Err(msg);
                    }
                }
                _ => {}
            }
        }
        ParamOp::Trim {
            side,
            longest,
            pattern,
        } => {
            let pat = expand_pattern(shell, pattern)?;
            let ext = shell.options.extended_glob;
            let substr = flags.iter().any(|f| matches!(f, Flag::SubstringSearch));
            values = values
                .into_iter()
                .map(|v| {
                    if substr {
                        remove_substring(&v, &pat, *longest, ext)
                    } else {
                        match side {
                            TrimSide::Head => {
                                glob::remove_prefix(&v, &pat, *longest, ext).into_owned()
                            }
                            TrimSide::Tail => {
                                glob::remove_suffix(&v, &pat, *longest, ext).into_owned()
                            }
                        }
                    }
                })
                .collect();
        }
        ParamOp::Replace {
            all,
            anchor,
            pattern,
            repl,
        } => {
            let pat = expand_pattern(shell, pattern)?;
            let ext = shell.options.extended_glob;
            if pat.contains("(#b)") || pat.contains("(#m)") {
                let mut out = Vec::with_capacity(values.len());
                for v in values {
                    out.push(replace_with_captures(
                        shell, &v, &pat, repl, *all, ext, *anchor,
                    )?);
                }
                values = out;
            } else {
                let rep = expand_word(shell, repl, Context::NoGlob)?.join("");
                values = values
                    .into_iter()
                    .map(|v| replace_in(&v, &pat, &rep, *all, ext, *anchor))
                    .collect();
            }
        }
        ParamOp::Filter { pattern } => {
            let pat = expand_pattern(shell, pattern)?;
            let ext = shell.options.extended_glob;
            let keep_matching = flags.iter().any(|f| matches!(f, Flag::MatchOnly));
            values.retain(|v| {
                let m = glob::pattern_match(&pat, v, ext);
                if keep_matching {
                    m
                } else {
                    !m
                }
            });
        }
        ParamOp::Substr { offset, length } => {
            let off_s = expand_word(shell, offset, Context::NoGlob)?.join("");
            let off = arith::eval_str(shell, &off_s)?;
            let len = match length {
                Some(l) => {
                    let ls = expand_word(shell, l, Context::NoGlob)?.join("");
                    Some(arith::eval_str(shell, &ls)?)
                }
                None => None,
            };
            if array_like {
                let n = values.len() as i64;
                let start = if off < 0 { (n + off).max(0) } else { off } as usize;
                let end = match len {
                    Some(l) if l >= 0 => ((start as i64 + l) as usize).min(values.len()),
                    Some(l) => ((values.len() as i64 + l) as usize).min(values.len()),
                    None => values.len(),
                };
                values = values
                    .into_iter()
                    .enumerate()
                    .filter(|(i, _)| *i >= start && *i < end)
                    .map(|(_, v)| v)
                    .collect();
            } else {
                let s = values.first().cloned().unwrap_or_default();
                if !shell.options.multibyte {
                    let bytes = crate::shell::string_to_bytes(&s);
                    let n = bytes.len() as i64;
                    let start = if off < 0 {
                        (n + off).max(0)
                    } else {
                        off.min(n)
                    } as usize;
                    let end = match len {
                        Some(l) if l >= 0 => ((start as i64 + l) as usize).min(bytes.len()),
                        Some(l) => ((bytes.len() as i64 + l) as usize).min(bytes.len()),
                        None => bytes.len(),
                    };
                    values = vec![crate::shell::bytes_to_string(&bytes[start.min(end)..end])];
                } else {
                    let chars: Vec<char> = s.chars().collect();
                    let n = chars.len() as i64;
                    let start = if off < 0 {
                        (n + off).max(0)
                    } else {
                        off.min(n)
                    } as usize;
                    let end = match len {
                        Some(l) if l >= 0 => ((start as i64 + l) as usize).min(chars.len()),
                        Some(l) => ((chars.len() as i64 + l) as usize).min(chars.len()),
                        None => chars.len(),
                    };
                    values = vec![chars[start.min(end)..end].iter().collect()];
                }
            }
        }
    }

    // `${+name}:s/x/y/` / `$+name:s/x/y/`: a trailing replacement modifier
    // applies to the is-set 1/0 result (the primary op stays IsSet; zsh
    // keeps `${+...}` semantics under trailing replacements).
    if let Some(ParamOp::Replace {
        all,
        anchor,
        pattern,
        repl,
    }) = pe.post_op.as_deref()
    {
        let pat = expand_pattern(shell, pattern)?;
        let ext = shell.options.extended_glob;
        if pat.contains("(#b)") || pat.contains("(#m)") {
            let mut out = Vec::with_capacity(values.len());
            for v in values {
                out.push(replace_with_captures(
                    shell, &v, &pat, repl, *all, ext, *anchor,
                )?);
            }
            values = out;
        } else {
            let rep = expand_word(shell, repl, Context::NoGlob)?.join("");
            values = values
                .into_iter()
                .map(|v| replace_in(&v, &pat, &rep, *all, ext, *anchor))
                .collect();
        }
    }

    // Flags.
    let want_k = flags.iter().any(|f| matches!(f, Flag::Keys));
    let want_v = flags.iter().any(|f| matches!(f, Flag::Values));
    if want_k && want_v {
        let k_first = flags
            .iter()
            .position(|f| matches!(f, Flag::Keys))
            .unwrap_or(0)
            < flags
                .iter()
                .position(|f| matches!(f, Flag::Values))
                .unwrap_or(usize::MAX);
        let pairs: Option<Vec<(String, String)>> = if let Some(ps) = &special_pairs {
            Some(ps.clone())
        } else {
            match self_pairs(shell, name) {
                Some(m) => Some(m),
                None => None,
            }
        };
        if let Some(pairs) = pairs {
            let mut flat = Vec::with_capacity(pairs.len() * 2);
            for (k, v) in pairs {
                if k_first {
                    flat.push(k);
                    flat.push(v);
                } else {
                    flat.push(v);
                    flat.push(k);
                }
            }
            values = flat;
            array_like = true;
        }
    }
    for f in &flags {
        if want_k && want_v && matches!(f, Flag::Keys | Flag::Values) {
            continue;
        }
        match f {
            Flag::Upper => values = values.into_iter().map(|v| v.to_uppercase()).collect(),
            Flag::Lower => values = values.into_iter().map(|v| v.to_lowercase()).collect(),
            Flag::Quote(n) => {
                values = values
                    .into_iter()
                    .map(|v| match n {
                        0 => minimal_quote(&v),
                        1 => shell_quote_backslash(&v),
                        2 => shell_quote_single(&v),
                        _ => shell_quote_double(&v),
                    })
                    .collect();
            }
            Flag::Unquote => {
                values = values.into_iter().map(|v| unquote_once(&v)).collect();
            }
            Flag::CharCode => {
                values = values
                    .into_iter()
                    .map(|v| {
                        let n = arith::eval_str(shell, &v).unwrap_or(0);
                        char::from_u32(n as u32)
                            .map(String::from)
                            .unwrap_or_default()
                    })
                    .collect();
            }
            Flag::Split(sep) => {
                let mut nv = Vec::new();
                for v in values {
                    for piece in v.split(sep.as_str()) {
                        nv.push(piece.to_string());
                    }
                }
                values = nv;
                array_like = true;
            }
            Flag::Join(sep) => {
                values = vec![values.join(sep)];
                array_like = false;
                split_at = false;
            }
            Flag::Keys => {
                if let Some(pairs) = &special_pairs {
                    values = pairs.iter().map(|(k, _)| k.clone()).collect();
                    array_like = true;
                } else if let Some(crate::shell::Var {
                    value: VarValue::Assoc(m),
                    ..
                }) = shell.get_var(name)
                {
                    values = m.iter().map(|(k, _)| k.clone()).collect();
                    array_like = true;
                }
            }
            Flag::Values => {}
            Flag::Unique => {
                let mut seen = std::collections::HashSet::new();
                values.retain(|v| seen.insert(v.clone()));
            }
            Flag::Index => {
                values = (1..=values.len()).map(|i| i.to_string()).collect();
                array_like = true;
            }
            Flag::Type => {
                let kind = shell.get_var(name).map_or_else(String::new, |var| {
                    if let Some(parameter) = var.module_parameter {
                        return parameter.type_name(var.exported);
                    }
                    // Attribute order follows zsh (subst.c): base kind, then
                    // -lower -upper -readonly -export -unique -special. (rsh
                    // Vars carry none of -local/-left/-right/-tag/-tied/
                    // -hide/-hideval, so those are never emitted.)
                    let mut s = match &var.value {
                        VarValue::Scalar(_) if var.integer => "integer",
                        VarValue::Scalar(_) if var.float_fmt.is_some() => "float",
                        VarValue::Scalar(_) => "scalar",
                        VarValue::Array(_) => "array",
                        VarValue::Assoc(_) => "association",
                    }
                    .to_owned();
                    if var.lower {
                        s.push_str("-lower");
                    }
                    if var.upper {
                        s.push_str("-upper");
                    }
                    if var.readonly {
                        s.push_str("-readonly");
                    }
                    if var.exported {
                        s.push_str("-export");
                    }
                    if var.unique {
                        s.push_str("-unique");
                    }
                    if var.special {
                        s.push_str("-special");
                    }
                    s
                });
                values = vec![kind];
                array_like = false;
            }
            Flag::At => {
                array_like = true;
                split_at = true;
            }
            Flag::Eval => {
                let joined = values.join(" ");
                let mut b = Builder::new();
                let w = lexer::lex_fragment(&joined).map_err(|e| e.msg)?;
                expand_parts(shell, &w.parts, false, Context::NoGlob, &mut b)?;
                values = b.finish();
            }
            Flag::Prompt => {
                let expanded = crate::prompt::expand_prompt(shell, &values.join(" "), true);
                values = vec![expanded];
                array_like = false;
            }
            Flag::Indirect => {
                values = values.into_iter().map(|v| shell.get_str(&v)).collect();
            }
            Flag::HistMod(m) => {
                values = values.into_iter().map(|v| apply_hist_mod(&v, *m)).collect();
            }
            Flag::Cap => {
                values = values.into_iter().map(|v| capitalize_words(&v)).collect();
            }
            Flag::ForceArray => {
                // An unset parameter still expands to one empty element.
                if !param_unset {
                    array_like = true;
                }
            }
            Flag::SplitIfs => {
                let ifs = shell.get_str("IFS");
                let mut nv = Vec::new();
                for v in values {
                    for piece in v.split(|c: char| ifs.contains(c)) {
                        if !piece.is_empty() {
                            nv.push(piece.to_string());
                        }
                    }
                }
                values = nv;
                array_like = true;
            }
            Flag::SplitNewline => {
                let mut nv = Vec::new();
                for v in values {
                    for piece in v.split('\n') {
                        nv.push(piece.to_string());
                    }
                }
                values = nv;
                array_like = true;
            }
            Flag::JoinNewline => {
                values = vec![values.join("\n")];
                array_like = false;
                split_at = false;
            }
            Flag::ShellWords => {
                let mut nv = Vec::new();
                for v in values {
                    match crate::lexer::tokenize(&v) {
                        Ok(lexed) => {
                            for t in lexed.tokens {
                                if let crate::lexer::TokenKind::Word(w) = t.kind {
                                    nv.push(w.plain_text());
                                }
                            }
                        }
                        Err(_) => nv.push(v),
                    }
                }
                values = nv;
                array_like = true;
            }
            Flag::SortByKey => {
                if let Some(pairs) = &mut special_pairs {
                    pairs.sort();
                    values = pairs.iter().map(|(_, v)| v.clone()).collect();
                } else if let Some(crate::shell::Var {
                    value: VarValue::Assoc(m),
                    ..
                }) = shell.get_var(name)
                {
                    let mut m = m.clone();
                    m.sort();
                    values = m.iter().map(|(_, v)| v.clone()).collect();
                }
            }
            Flag::NumericSort | Flag::MatchOnly | Flag::SubstringSearch | Flag::CountWords => {}
            Flag::SortAsc | Flag::SortDesc => {}
            Flag::PadLeft(w, fill) => {
                values = values
                    .into_iter()
                    .map(|v| {
                        let n = v.chars().count();
                        if n < *w {
                            format!("{}{}", fill.to_string().repeat(*w - n), v)
                        } else {
                            v
                        }
                    })
                    .collect();
            }
            Flag::PadRight(w, fill) => {
                values = values
                    .into_iter()
                    .map(|v| {
                        let n = v.chars().count();
                        if n < *w {
                            format!("{}{}", v, fill.to_string().repeat(*w - n))
                        } else {
                            v
                        }
                    })
                    .collect();
            }
        }
    }

    // Sorting is applied after the other flags.
    let numeric = flags.iter().any(|f| matches!(f, Flag::NumericSort));
    if let Some(desc) = flags.iter().find_map(|f| match f {
        Flag::SortAsc => Some(false),
        Flag::SortDesc => Some(true),
        _ => None,
    }) {
        if numeric {
            values.sort_by(|a, b| match (a.parse::<i64>(), b.parse::<i64>()) {
                (Ok(x), Ok(y)) => x.cmp(&y),
                _ => a.cmp(b),
            });
        } else {
            values.sort();
        }
        if desc {
            values.reverse();
        }
    } else if numeric {
        values.sort_by(|a, b| match (a.parse::<i64>(), b.parse::<i64>()) {
            (Ok(x), Ok(y)) => x.cmp(&y),
            _ => a.cmp(b),
        });
    }

    // In quoted context, "$@" is special: it splits even without flags.
    if quoted && name == "@" {
        split_at = true;
        array_like = true;
    }
    if quoted && name == "*" {
        split_at = false;
        array_like = true;
    }

    Ok(ParamResult {
        values,
        array_like,
        split_at,
    })
}

fn option_letters(shell: &Shell) -> String {
    let mut s = String::new();
    if shell.options.interactive {
        s.push('i');
    }
    if shell.options.login {
        s.push('l');
    }
    if shell.options.xtrace {
        s.push('x');
    }
    if shell.options.errexit {
        s.push('e');
    }
    if shell.options.nounset {
        s.push('u');
    }
    if shell.options.noexec {
        s.push('n');
    }
    if shell.options.monitor {
        s.push('m');
    }
    s
}

pub(crate) fn test_parameter(shell: &mut Shell, expression: &str) -> bool {
    let (name, subscript) = crate::exec::split_name_subscript(expression)
        .map_or((expression, None), |(name, sub)| (name, Some(sub)));
    if let Err(message) = shell.load_autoloaded_parameter(name) {
        shell.error(&message);
        return false;
    }
    let Some(var) = shell.get_var(name) else {
        return false;
    };
    let Some(subscript) = subscript else {
        return true;
    };
    let assoc = matches!(var.value, VarValue::Assoc(_));
    select_subscript(shell, name, subscript, assoc).is_ok_and(|values| !values.is_empty())
}

fn select_subscript(
    shell: &mut Shell,
    name: &str,
    sub: &str,
    assoc: bool,
) -> Result<Vec<String>, String> {
    let var = shell.get_var(name).cloned().unwrap_or_default();
    let sub = sub.trim();
    let value = var.current_value(shell);
    if assoc {
        match value.as_ref() {
            VarValue::Assoc(m) => {
                if sub == "@" || sub == "*" {
                    return Ok(m.iter().map(|(_, v)| v.clone()).collect());
                }
                let key = glob::unescape(sub);
                return Ok(m
                    .iter()
                    .find(|(k, _)| *k == key)
                    .map(|(_, v)| vec![v.clone()])
                    .unwrap_or_default());
            }
            _ => return Ok(Vec::new()),
        }
    }
    match value.as_ref() {
        VarValue::Array(a) => select_array_subscript(shell, a, sub, var.module_parameter.is_some()),
        VarValue::Scalar(s) => {
            if sub == "@" || sub == "*" {
                // A scalar subscripted with [@]/[*] yields the scalar itself.
                return Ok(vec![s.clone()]);
            }
            let chars: Vec<char> = s.chars().collect();
            let n = chars.len() as i64;
            let to_idx = |i: i64| -> usize {
                if i < 0 {
                    (n + i).max(0) as usize
                } else if i == 0 {
                    0
                } else {
                    (i - 1) as usize
                }
            };
            if let Some((l, r)) = sub.split_once(',') {
                let li = arith::eval_str(shell, l)?;
                let ri = arith::eval_str(shell, r)?;
                let start = to_idx(li).min(chars.len());
                let end = (to_idx(ri) + 1).min(chars.len());
                Ok(vec![chars[start.min(end)..end].iter().collect()])
            } else {
                let i = arith::eval_str(shell, sub)?;
                let idx = to_idx(i);
                Ok(chars
                    .get(idx)
                    .map(|c| vec![c.to_string()])
                    .unwrap_or_default())
            }
        }
        VarValue::Assoc(_) => Ok(Vec::new()),
    }
}

fn select_array_subscript(
    shell: &mut Shell,
    array: &[String],
    sub: &str,
    module_array: bool,
) -> Result<Vec<String>, String> {
    if sub == "@" || sub == "*" {
        return Ok(array.to_vec());
    }
    let ksh_arrays = shell.options.ksh_arrays;
    let to_idx = |i: i64| -> usize {
        if module_array && i < 0 {
            usize::try_from(array.len() as i64 + i).unwrap_or(usize::MAX)
        } else if ksh_arrays {
            i.max(0) as usize
        } else if i < 0 {
            (array.len() as i64 + i).max(0) as usize
        } else {
            (i - 1).max(0) as usize
        }
    };
    if let Some((first, last)) = sub.split_once(',') {
        let start = to_idx(arith::eval_str(shell, first)?).min(array.len());
        let last = arith::eval_str(shell, last)?;
        let end = if module_array && ((!ksh_arrays && last == 0) || last < -(array.len() as i64)) {
            0
        } else {
            to_idx(last).saturating_add(1).min(array.len())
        };
        Ok(array[start.min(end)..end].to_vec())
    } else {
        let index = arith::eval_str(shell, sub)?;
        if module_array && !ksh_arrays && index == 0 {
            return Ok(Vec::new());
        }
        let index = to_idx(index);
        Ok(array.get(index).cloned().into_iter().collect())
    }
}

fn capitalize_words(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut at_start = true;
    for c in s.chars() {
        if at_start && c.is_alphabetic() {
            out.extend(c.to_uppercase());
            at_start = false;
        } else {
            out.push(c);
            if c.is_whitespace() {
                at_start = true;
            }
        }
    }
    out
}

fn apply_hist_mod(s: &str, m: char) -> String {
    match m {
        'h' => match s.rfind('/') {
            Some(0) => "/".to_string(),
            Some(i) => s[..i].to_string(),
            None => ".".to_string(),
        },
        't' => match s.rfind('/') {
            Some(i) => s[i + 1..].to_string(),
            None => s.to_string(),
        },
        'r' => match s.rfind('.') {
            Some(i) => s[..i].to_string(),
            None => s.to_string(),
        },
        'e' => match s.rfind('.') {
            Some(i) => s[i + 1..].to_string(),
            None => String::new(),
        },
        _ => s.to_string(),
    }
}

/// Find a replacement match, honoring `#` (start) and `%` (end) anchors.
fn find_replace_match(
    s: &str,
    pat: &str,
    ext: bool,
    anchor: Option<TrimSide>,
) -> Option<(usize, usize)> {
    match anchor {
        None => glob::find_match(s, pat, ext),
        Some(TrimSide::Head) => glob::find_match(s, pat, ext).filter(|(start, _)| *start == 0),
        Some(TrimSide::Tail) => {
            let mut offset = 0;
            while offset <= s.len() {
                let rest = &s[offset..];
                match glob::find_match(rest, pat, ext) {
                    Some((start, end)) if offset + end == s.len() => {
                        return Some((offset + start, offset + end))
                    }
                    Some((start, _)) => {
                        offset += start + rest[start..].chars().next().map_or(1, char::len_utf8);
                    }
                    None => return None,
                }
            }
            None
        }
    }
}

fn replace_with_captures(
    shell: &mut Shell,
    s: &str,
    pat: &str,
    repl: &Word,
    all: bool,
    ext: bool,
    anchor: Option<TrimSide>,
) -> Result<String, String> {
    let mut out = String::new();
    let mut pos = 0usize;
    loop {
        let rest = &s[pos..];
        let (start, end) = match find_replace_match(rest, pat, ext, anchor) {
            Some(x) => x,
            None => {
                out.push_str(rest);
                break;
            }
        };
        out.push_str(&rest[..start]);
        let matched = &rest[start..end];
        if let Some(caps) = glob::pattern_match_capture(pat, matched) {
            if pat.contains("(#m)") {
                shell.set_scalar("MATCH", matched.to_string());
            }
            if pat.contains("(#b)") {
                let mut groups = Vec::new();
                let mut begins = Vec::new();
                let mut ends = Vec::new();
                for g in &caps.groups {
                    match g {
                        Some((a, b)) => {
                            groups.push(matched[*a..*b].to_string());
                            begins.push((a + 1).to_string());
                            ends.push(b.to_string());
                        }
                        None => {
                            groups.push(String::new());
                            begins.push("0".into());
                            ends.push("0".into());
                        }
                    }
                }
                shell.set_array("match", groups);
                shell.set_array("mbegin", begins);
                shell.set_array("mend", ends);
            }
        }
        let rep = expand_word(shell, repl, Context::NoGlob)?.join(" ");
        out.push_str(&rep);
        pos += end;
        if !all || anchor.is_some() {
            out.push_str(&s[pos..]);
            break;
        }
        if start == end {
            if let Some(c) = s[pos..].chars().next() {
                out.push(c);
                pos += c.len_utf8();
            } else {
                break;
            }
        }
    }
    Ok(out)
}

fn replace_in(
    s: &str,
    pat: &str,
    repl: &str,
    all: bool,
    ext: bool,
    anchor: Option<TrimSide>,
) -> String {
    let mut out = String::new();
    let mut rest = s;
    loop {
        match find_replace_match(rest, pat, ext, anchor) {
            Some((start, end)) => {
                out.push_str(&rest[..start]);
                out.push_str(repl);
                rest = &rest[end..];
                if !all || anchor.is_some() {
                    out.push_str(rest);
                    return out;
                }
                if start == end {
                    // Zero-length match: advance one character to guarantee
                    // termination.
                    match rest.chars().next() {
                        Some(c) => {
                            out.push(c);
                            rest = &rest[c.len_utf8()..];
                        }
                        None => return out,
                    }
                }
            }
            None => {
                out.push_str(rest);
                return out;
            }
        }
    }
}

pub fn shell_quote_for_display(s: &str) -> String {
    shell_quote_single(s)
}

pub fn shell_quote_backslash(s: &str) -> String {
    let mut out = String::new();
    for c in s.chars() {
        if matches!(
            c,
            ' ' | '\t'
                | '\n'
                | '$'
                | '`'
                | '"'
                | '\''
                | '\\'
                | '&'
                | ';'
                | '|'
                | '<'
                | '>'
                | '('
                | ')'
                | '*'
                | '?'
                | '['
                | ']'
                | '{'
                | '}'
                | '!'
                | '#'
                | '~'
                | '^'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
    out
}

fn shell_quote_single(s: &str) -> String {
    let mut out = String::from("'");
    for c in s.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

fn shell_quote_double(s: &str) -> String {
    let mut out = String::from("\"");
    for c in s.chars() {
        if matches!(c, '"' | '\\' | '$' | '`') {
            out.push('\\');
        }
        out.push(c);
    }
    out.push('"');
    out
}

/// Remove one level of shell quoting (`${(Q)...}`).
fn unquote_once(s: &str) -> String {
    let mut out = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            }
            '\'' => {
                for n in chars.by_ref() {
                    if n == '\'' {
                        break;
                    }
                    out.push(n);
                }
            }
            '"' => {
                while let Some(n) = chars.next() {
                    if n == '"' {
                        break;
                    }
                    if n == '\\' {
                        if let Some(m) = chars.next() {
                            out.push(m);
                        }
                    } else {
                        out.push(n);
                    }
                }
            }
            _ => out.push(c),
        }
    }
    out
}

/// POSIX IFS field splitting: whitespace runs collapse and produce no empty
/// fields, while non-whitespace delimiters do.
fn split_ifs(s: &str, ifs: &str) -> Vec<String> {
    if ifs.is_empty() {
        return vec![s.to_string()];
    }
    let is_ifs = |c: char| ifs.contains(c);
    let is_ws = |c: char| c == ' ' || c == '\t' || c == '\n';
    let chars: Vec<char> = s.chars().collect();
    let mut fields = Vec::new();
    let mut i = 0;
    let mut trailing_nonws = false;
    while i < chars.len() {
        while i < chars.len() && is_ifs(chars[i]) && is_ws(chars[i]) {
            i += 1;
        }
        if i >= chars.len() {
            break;
        }
        let start = i;
        while i < chars.len() && !is_ifs(chars[i]) {
            i += 1;
        }
        fields.push(chars[start..i].iter().collect());
        if i >= chars.len() {
            trailing_nonws = false;
            break;
        }
        if is_ws(chars[i]) {
            while i < chars.len() && is_ifs(chars[i]) && is_ws(chars[i]) {
                i += 1;
            }
            if i < chars.len() && is_ifs(chars[i]) && !is_ws(chars[i]) {
                i += 1;
                while i < chars.len() && is_ifs(chars[i]) && is_ws(chars[i]) {
                    i += 1;
                }
            }
            trailing_nonws = false;
        } else {
            i += 1;
            while i < chars.len() && is_ifs(chars[i]) && is_ws(chars[i]) {
                i += 1;
            }
            trailing_nonws = i >= chars.len();
        }
    }
    if trailing_nonws {
        fields.push(String::new());
    }
    fields
}

fn minimal_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    if s.chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '_' | '-' | '.' | '/' | ':'))
    {
        return s.to_string();
    }
    shell_quote_single(s)
}
