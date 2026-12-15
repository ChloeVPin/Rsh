//! Pattern matching and filename generation.
//!
//! Patterns are byte strings where `\x01` escapes the following character,
//! marking it as literal (it came from a quoted part of a shell word). This
//! keeps quoting information intact without a separate per-character bitmap.

use std::path::Path;

pub const ESC: char = '\x01';

#[derive(Clone, Debug)]
pub struct GlobOptions {
    pub dot_glob: bool,
    pub extended: bool,
    pub null_glob: bool,
    pub nomatch: bool,
}

impl Default for GlobOptions {
    fn default() -> Self {
        GlobOptions {
            dot_glob: false,
            extended: false,
            null_glob: false,
            nomatch: true,
        }
    }
}

/// Does this pattern contain unescaped glob magic?
pub fn has_magic(s: &str) -> bool {
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' if i + 1 < bytes.len() => i += 2,
            0x01 => i += 2,
            b'*' | b'?' | b'(' | b'<' | b'^' => return true,
            b'[' => {
                // An unterminated `[` is literal (zsh agrees: `echo [` works).
                let mut j = i + 1;
                let mut found = false;
                while j < bytes.len() {
                    match bytes[j] {
                        0x01 => j += 2,
                        b']' => {
                            found = true;
                            break;
                        }
                        _ => j += 1,
                    }
                }
                if found {
                    return true;
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    false
}

/// Remove escape markers, yielding the literal string.
pub fn unescape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        if c == ESC {
            if let Some(n) = chars.next() {
                out.push(n);
            }
        } else {
            out.push(c);
        }
    }
    out
}

/// Quote a literal string for use as a pattern (everything literal).
pub fn quote_literal(s: &str) -> String {
    let mut out = String::with_capacity(s.len() + 4);
    for c in s.chars() {
        if matches!(
            c,
            '*' | '?' | '[' | ']' | '\\' | ESC | '(' | ')' | '|' | '^' | '~' | '#'
        ) {
            out.push(ESC);
        }
        out.push(c);
    }
    out
}

struct PatChars<'a> {
    s: &'a str,
    pos: usize,
}

impl<'a> PatChars<'a> {
    fn new(s: &'a str) -> Self {
        PatChars { s, pos: 0 }
    }
    fn rest(&self) -> &'a str {
        &self.s[self.pos..]
    }
    fn peek(&self) -> Option<char> {
        self.rest().chars().next()
    }
    fn next(&mut self) -> Option<char> {
        let c = self.peek()?;
        self.pos += c.len_utf8();
        Some(c)
    }
}

/// Match `text` against shell pattern `pat`.
pub fn pattern_match(pat: &str, text: &str, extended: bool) -> bool {
    if extended {
        return pattern_match_ext(pat, text);
    }
    let needs = pat
        .bytes()
        .any(|b| matches!(b, b'*' | b'?' | b'[' | b'(' | b'<' | 0x01));
    if !needs {
        return pat == text;
    }
    match_here(pat, text, false, 0)
}

/// Extended-glob matching: `#`/`##` repetition, `(#i)` case folding,
/// `<x-y>` numeric ranges, `^` negation and `~` exclusion.
fn pattern_match_ext(pat: &str, text: &str) -> bool {
    let mut p = pat.to_string();
    let ci = strip_ext_flags(&mut p);
    match_ext_inner(&p, text, ci)
}

/// Remove `(#...)` flags: i/I fold case, `(#s)`/`(#e)` are kept as anchors.
fn strip_ext_flags(p: &mut String) -> bool {
    let mut ci = false;
    let mut search = 0usize;
    loop {
        let idx = match p[search..].find("(#") {
            Some(i) => search + i,
            None => break,
        };
        if idx > 0 && p.as_bytes()[idx - 1] == 0x01 {
            search = idx + 2;
            continue;
        }
        let end = match p[idx..].find(')') {
            Some(e) => idx + e,
            None => break,
        };
        let flag = p[idx + 2..end].to_string();
        // zsh's (#i) only affects the pattern text after it. Apply it when it
        // starts the pattern; otherwise drop it (a trailing (#i) is a no-op in
        // zsh, which is the common case).
        if idx == 0 {
            if flag.contains('i') {
                ci = true;
            }
            if flag.contains('I') {
                ci = false;
            }
        }
        if flag == "s" || flag == "e" {
            search = end + 1;
            continue;
        }
        p.replace_range(idx..end + 1, "");
        search = idx;
    }
    ci
}

fn match_ext_inner(pat: &str, text: &str, ci: bool) -> bool {
    if let Some((l, r)) = split_exclusion(pat) {
        return match_ext_inner(l, text, ci) && !match_ext_inner(r, text, ci);
    }
    if let Some(rest) = pat.strip_prefix('^') {
        return !match_ext_inner(rest, text, ci);
    }
    let nodes = compile_ext(pat);
    let mut budget = 200_000u32;
    match_nodes(&nodes, text, 0, ci, &mut budget)
}

#[derive(Clone)]
enum Node {
    Lit(char),
    Any,
    Star,
    Class(CharClass),
    NumRange(Option<i64>, Option<i64>),
    Group(usize, Vec<Vec<Node>>),
    Repeat(Box<Node>, usize, Option<usize>),
    AnchorStart,
    AnchorEnd,
}

fn compile_ext(pat: &str) -> Vec<Node> {
    let mut p = PatChars::new(pat);
    let mut next_id = 0usize;
    compile_until(&mut p, false, &mut next_id)
}

fn compile_until(p: &mut PatChars, in_group: bool, next_id: &mut usize) -> Vec<Node> {
    let mut out = Vec::new();
    while let Some(c) = p.peek() {
        if in_group && (c == ')' || c == '|') {
            break;
        }
        match c {
            ESC => {
                p.next();
                let lit = p.next().unwrap_or(ESC);
                out.push(Node::Lit(lit));
            }
            '*' => {
                p.next();
                out.push(Node::Star);
            }
            '?' => {
                p.next();
                out.push(Node::Any);
            }
            '[' => match parse_class(p) {
                Some(cls) => out.push(Node::Class(cls)),
                None => {
                    p.next();
                    out.push(Node::Lit('['));
                }
            },
            '(' if p.rest().starts_with("(#s)") => {
                for _ in 0..4 {
                    p.next();
                }
                out.push(Node::AnchorStart);
            }
            '(' if p.rest().starts_with("(#e)") => {
                for _ in 0..4 {
                    p.next();
                }
                out.push(Node::AnchorEnd);
            }
            '(' => {
                p.next();
                let id = *next_id;
                *next_id += 1;
                let mut alts = Vec::new();
                loop {
                    let seq = compile_until(p, true, next_id);
                    alts.push(seq);
                    match p.peek() {
                        Some('|') => {
                            p.next();
                        }
                        Some(')') => {
                            p.next();
                            break;
                        }
                        _ => break,
                    }
                }
                out.push(Node::Group(id, alts));
            }
            '<' => {
                p.next();
                let mut spec = String::new();
                while let Some(d) = p.next() {
                    if d == '>' {
                        break;
                    }
                    spec.push(d);
                }
                let (lo, hi) = parse_num_spec(&spec);
                out.push(Node::NumRange(lo, hi));
            }
            '#' => {
                p.next();
                let min = if p.peek() == Some('#') {
                    p.next();
                    1
                } else {
                    0
                };
                if let Some(last) = out.pop() {
                    out.push(Node::Repeat(Box::new(last), min, None));
                } else {
                    out.push(Node::Lit('#'));
                }
            }
            c => {
                p.next();
                out.push(Node::Lit(c));
            }
        }
    }
    out
}

fn parse_num_spec(spec: &str) -> (Option<i64>, Option<i64>) {
    if spec == "-" {
        return (None, None);
    }
    if let Some(rest) = spec.strip_prefix('-') {
        return (None, rest.parse().ok());
    }
    if let Some((a, b)) = spec.split_once('-') {
        let lo = a.parse().ok();
        let hi = if b.is_empty() { None } else { b.parse().ok() };
        return (lo, hi);
    }
    let n = spec.parse().ok();
    (n, n)
}

fn eq_char(a: char, b: char, ci: bool) -> bool {
    if a == b {
        return true;
    }
    if !ci {
        return false;
    }
    a.to_lowercase().eq(b.to_lowercase())
}

fn read_number(text: &str) -> (Option<i64>, &str) {
    let mut num = String::new();
    let mut rest = text;
    if let Some(c) = rest.chars().next() {
        if c == '-' || c == '+' {
            num.push(c);
            rest = &rest[c.len_utf8()..];
        }
    }
    while let Some(c) = rest.chars().next() {
        if c.is_ascii_digit() {
            num.push(c);
            rest = &rest[c.len_utf8()..];
        } else {
            break;
        }
    }
    (num.parse::<i64>().ok(), rest)
}

fn match_nodes(nodes: &[Node], text: &str, offset: usize, ci: bool, budget: &mut u32) -> bool {
    if *budget == 0 {
        return false;
    }
    *budget -= 1;
    let (node, rest) = match nodes.split_first() {
        None => return text.is_empty(),
        Some(x) => x,
    };
    match node {
        Node::AnchorStart => offset == 0 && match_nodes(rest, text, offset, ci, budget),
        Node::AnchorEnd => text.is_empty() && match_nodes(rest, text, offset, ci, budget),
        Node::Lit(c) => match text.chars().next() {
            Some(t) if eq_char(*c, t, ci) => match_nodes(
                rest,
                &text[t.len_utf8()..],
                offset + t.len_utf8(),
                ci,
                budget,
            ),
            _ => false,
        },
        Node::Any => match text.chars().next() {
            Some(t) => match_nodes(
                rest,
                &text[t.len_utf8()..],
                offset + t.len_utf8(),
                ci,
                budget,
            ),
            None => false,
        },
        Node::Star => {
            if match_nodes(rest, text, offset, ci, budget) {
                return true;
            }
            if text.is_empty() {
                return false;
            }
            for (i, _) in text.char_indices().skip(1) {
                if match_nodes(rest, &text[i..], offset + i, ci, budget) {
                    return true;
                }
            }
            match_nodes(rest, "", offset + text.len(), ci, budget)
        }
        Node::Class(cls) => match text.chars().next() {
            Some(t) if cls.matches_ci(t, ci) => match_nodes(
                rest,
                &text[t.len_utf8()..],
                offset + t.len_utf8(),
                ci,
                budget,
            ),
            _ => false,
        },
        Node::NumRange(lo, hi) => {
            let (num, after) = read_number(text);
            match num {
                Some(v) if lo.map_or(true, |l| v >= l) && hi.map_or(true, |h| v <= h) => {
                    let consumed = text.len() - after.len();
                    match_nodes(rest, after, offset + consumed, ci, budget)
                }
                _ => false,
            }
        }
        Node::Group(_id, alts) => {
            for alt in alts {
                let mut combined = alt.clone();
                combined.extend_from_slice(rest);
                if match_nodes(&combined, text, offset, ci, budget) {
                    return true;
                }
            }
            false
        }
        Node::Repeat(atom, min, max) => {
            let mut levels: Vec<Vec<usize>> = vec![vec![0]];
            let limit = max.unwrap_or(usize::MAX).min(64);
            while levels.len() - 1 < limit {
                let mut next: Vec<usize> = Vec::new();
                for pos in levels.last().unwrap() {
                    for r in match_atom_all(atom, &text[*pos..], ci) {
                        let np = *pos + (text[*pos..].len() - r.len());
                        if !next.contains(&np) {
                            next.push(np);
                        }
                    }
                }
                if next.is_empty() {
                    break;
                }
                levels.push(next);
            }
            let top = levels.len() - 1;
            for k in (*min..=top).rev() {
                for pos in &levels[k] {
                    if match_nodes(rest, &text[*pos..], offset + pos, ci, budget) {
                        return true;
                    }
                }
            }
            false
        }
    }
}

fn match_atom_all<'a>(atom: &Node, text: &'a str, ci: bool) -> Vec<&'a str> {
    match atom {
        Node::Lit(c) => match text.chars().next() {
            Some(t) if eq_char(*c, t, ci) => vec![&text[t.len_utf8()..]],
            _ => Vec::new(),
        },
        Node::Any => match text.chars().next() {
            Some(t) => vec![&text[t.len_utf8()..]],
            None => Vec::new(),
        },
        Node::Class(cls) => match text.chars().next() {
            Some(t) if cls.matches_ci(t, ci) => vec![&text[t.len_utf8()..]],
            _ => Vec::new(),
        },
        Node::NumRange(lo, hi) => {
            let (num, after) = read_number(text);
            match num {
                Some(v) if lo.map_or(true, |l| v >= l) && hi.map_or(true, |h| v <= h) => {
                    vec![after]
                }
                _ => Vec::new(),
            }
        }
        Node::Group(_id, alts) => {
            let mut out = Vec::new();
            for alt in alts {
                if let Some(r) = match_prefix(alt, text, ci) {
                    out.push(r);
                }
            }
            out
        }
        _ => Vec::new(),
    }
}

fn match_prefix<'a>(nodes: &[Node], text: &'a str, ci: bool) -> Option<&'a str> {
    if nodes.is_empty() {
        return Some(text);
    }
    let (node, rest) = nodes.split_first()?;
    match node {
        Node::Lit(c) => {
            let t = text.chars().next()?;
            if eq_char(*c, t, ci) {
                match_prefix(rest, &text[t.len_utf8()..], ci)
            } else {
                None
            }
        }
        Node::Any => {
            let t = text.chars().next()?;
            match_prefix(rest, &text[t.len_utf8()..], ci)
        }
        Node::Class(cls) => {
            let t = text.chars().next()?;
            if cls.matches_ci(t, ci) {
                match_prefix(rest, &text[t.len_utf8()..], ci)
            } else {
                None
            }
        }
        Node::Group(_id, alts) => {
            for alt in alts {
                let mut combined = alt.clone();
                combined.extend_from_slice(rest);
                if let Some(r) = match_prefix(&combined, text, ci) {
                    return Some(r);
                }
            }
            None
        }
        _ => None,
    }
}

/// Split `pat1~pat2` (zsh exclusion) at the first top-level `~`.
fn split_exclusion(pat: &str) -> Option<(&str, &str)> {
    let bytes = pat.as_bytes();
    let mut i = 0;
    let mut depth = 0i32;
    let mut in_class = false;
    while i < bytes.len() {
        match bytes[i] {
            0x01 => i += 2,
            b'[' if !in_class => {
                in_class = true;
                i += 1;
            }
            b']' if in_class => {
                in_class = false;
                i += 1;
            }
            b'(' if !in_class => {
                depth += 1;
                i += 1;
            }
            b')' if !in_class => {
                depth -= 1;
                i += 1;
            }
            b'~' if !in_class && depth == 0 => {
                return Some((&pat[..i], &pat[i + 1..]));
            }
            _ => i += 1,
        }
    }
    None
}

fn match_here(pat: &str, text: &str, extended: bool, depth: usize) -> bool {
    if depth > 200 {
        return false;
    }
    let mut p = PatChars::new(pat);
    let mut t = PatChars::new(text);
    // Iterative for the common cases; recursion on `*`.
    loop {
        match p.peek() {
            None => return t.peek().is_none(),
            Some('*') => {
                p.next();
                // Collapse stars.
                while p.peek() == Some('*') {
                    p.next();
                }
                if p.peek().is_none() {
                    return true;
                }
                let rest = p.rest();
                // Try to match rest at every position.
                let mut tpos = t.pos;
                loop {
                    if match_here(rest, &text[tpos..], extended, depth + 1) {
                        return true;
                    }
                    if tpos >= text.len() {
                        return false;
                    }
                    let c = text[tpos..].chars().next().unwrap();
                    tpos += c.len_utf8();
                }
            }
            Some('?') => {
                p.next();
                if t.next().is_none() {
                    return false;
                }
            }
            Some('[') => {
                let save = p.pos;
                if let Some(class) = parse_class(&mut p) {
                    match t.next() {
                        Some(c) if class.matches(c) => {}
                        _ => return false,
                    }
                } else {
                    p.pos = save;
                    p.next();
                    if t.next() != Some('[') {
                        return false;
                    }
                }
            }
            Some(ESC) => {
                p.next();
                let lit = match p.next() {
                    Some(c) => c,
                    None => return false,
                };
                if t.next() != Some(lit) {
                    return false;
                }
            }
            Some('^') if extended && p.pos == 0 => {
                // Extended glob negation: ^pattern matches anything not
                // matching pattern.
                p.next();
                let rest = p.rest();
                return !pattern_match(rest, text, extended);
            }
            Some('(') => {
                // Group with alternatives (active even without EXTENDED_GLOB
                // in zsh's globbing).
                let save = p.pos;
                match find_group_end(pat, save) {
                    Some(end) => {
                        let inner = &pat[save + 1..end];
                        let after = &pat[end + 1..];
                        let alts = split_alts(inner);
                        for alt in alts {
                            let mut combined = String::with_capacity(alt.len() + after.len());
                            combined.push_str(&alt);
                            combined.push_str(after);
                            if match_here(&combined, t.rest(), extended, depth + 1) {
                                return true;
                            }
                        }
                        return false;
                    }
                    None => {
                        p.next();
                        if t.next() != Some('(') {
                            return false;
                        }
                    }
                }
            }
            Some('<') => {
                // Numeric range <x-y>; anything else is a literal '<'.
                let save = p.pos;
                p.next();
                let mut spec = String::new();
                let mut closed = false;
                while let Some(d) = p.peek() {
                    if d == '>' {
                        p.next();
                        closed = true;
                        break;
                    }
                    if d.is_ascii_digit() || d == '-' {
                        spec.push(d);
                        p.next();
                    } else {
                        break;
                    }
                }
                if !closed || !spec.contains('-') {
                    p.pos = save;
                    p.next();
                    if t.next() != Some('<') {
                        return false;
                    }
                } else {
                    let (lo, hi) = parse_num_spec(&spec);
                    let rest = t.rest();
                    let (num, after) = read_number(rest);
                    match num {
                        Some(v) if lo.map_or(true, |l| v >= l) && hi.map_or(true, |h| v <= h) => {
                            t.pos += rest.len() - after.len();
                        }
                        _ => return false,
                    }
                }
            }
            Some(c) => {
                p.next();
                if t.next() != Some(c) {
                    return false;
                }
            }
        }
    }
}

fn find_group_end(pat: &str, start: usize) -> Option<usize> {
    let mut depth = 0;
    let mut i = start;
    let bytes = pat.as_bytes();
    while i < bytes.len() {
        match bytes[i] {
            0x01 => i += 2,
            b'(' => {
                depth += 1;
                i += 1;
            }
            b')' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
                i += 1;
            }
            _ => i += 1,
        }
    }
    None
}

fn split_alts(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut depth = 0;
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ESC => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth -= 1;
                cur.push(c);
            }
            '|' if depth == 0 => {
                out.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

struct CharClass {
    negated: bool,
    ranges: Vec<(char, char)>,
    named: Vec<String>,
}

impl Clone for CharClass {
    fn clone(&self) -> Self {
        CharClass {
            negated: self.negated,
            ranges: self.ranges.clone(),
            named: self.named.clone(),
        }
    }
}

/// POSIX character class (Unicode-aware where Rust provides it).
fn named_class(name: &str, c: char) -> bool {
    match name {
        "alpha" => c.is_alphabetic(),
        "digit" => c.is_numeric(),
        "alnum" => c.is_alphanumeric(),
        "space" => c.is_whitespace(),
        "blank" => c == ' ' || c == '\t',
        "lower" => c.is_lowercase(),
        "upper" => c.is_uppercase(),
        "punct" => c.is_ascii_punctuation(),
        "graph" => !c.is_whitespace() && !c.is_control(),
        "print" => !c.is_control(),
        "cntrl" => c.is_control(),
        "xdigit" => c.is_ascii_hexdigit(),
        _ => false,
    }
}

impl CharClass {
    fn matches_ci(&self, c: char, ci: bool) -> bool {
        if self.matches(c) {
            return true;
        }
        if !ci {
            return false;
        }
        for l in c.to_lowercase() {
            if self.matches(l) {
                return true;
            }
        }
        for u in c.to_uppercase() {
            if self.matches(u) {
                return true;
            }
        }
        false
    }

    fn matches(&self, c: char) -> bool {
        let hit = self.ranges.iter().any(|(a, b)| c >= *a && c <= *b)
            || self.named.iter().any(|n| named_class(n, c));
        if self.negated {
            !hit
        } else {
            hit
        }
    }
}

/// Parse `[...]`; the cursor is on `[`. Returns None if unterminated.
fn parse_class(p: &mut PatChars) -> Option<CharClass> {
    p.next(); // [
    let mut negated = false;
    match p.peek() {
        Some('!') | Some('^') => {
            negated = true;
            p.next();
        }
        _ => {}
    }
    let mut ranges = Vec::new();
    let mut named: Vec<String> = Vec::new();
    // A `]` first is literal.
    let mut first = true;
    loop {
        let c = p.next()?;
        if c == ']' && !first {
            break;
        }
        first = false;
        // POSIX class: [:alpha:]
        if c == '[' && p.peek() == Some(':') {
            p.next();
            let mut nm = String::new();
            while let Some(d) = p.next() {
                if d == ':' && p.peek() == Some(']') {
                    p.next();
                    break;
                }
                nm.push(d);
            }
            named.push(nm);
            continue;
        }
        let c = if c == ESC { p.next()? } else { c };
        if p.peek() == Some('-') {
            // Range, unless `-]`.
            let save = p.pos;
            p.next();
            match p.peek() {
                Some(']') => {
                    ranges.push((c, c));
                    ranges.push(('-', '-'));
                    p.pos = save;
                }
                Some(_) => {
                    let mut hi = p.next()?;
                    if hi == ESC {
                        hi = p.next()?;
                    }
                    ranges.push((c, hi));
                }
                None => return None,
            }
        } else {
            ranges.push((c, c));
        }
    }
    Some(CharClass {
        negated,
        ranges,
        named,
    })
}

fn split_components(pat: &str) -> Vec<String> {
    let mut comps = Vec::new();
    let mut cur = String::new();
    let mut chars = pat.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            ESC => {
                cur.push(c);
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '/' => {
                comps.push(std::mem::take(&mut cur));
            }
            _ => cur.push(c),
        }
    }
    comps.push(cur);
    comps
}

fn component_magic(comp: &str) -> bool {
    has_magic(comp) || {
        let mut chars = comp.chars().peekable();
        let mut found = false;
        while let Some(c) = chars.next() {
            match c {
                ESC => {
                    chars.next();
                }
                '(' | '|' | '^' | '~' | '#' | '<' => {
                    found = true;
                }
                _ => {}
            }
        }
        found
    }
}

#[derive(Default, Clone)]
struct Quals {
    /// (qualifier char, negated)
    tests: Vec<(char, bool)>,
    /// File-mode tests: (comparison op, value, mask, negated).
    mode: Vec<(char, u32, u32, bool)>,
    /// Modification-time tests: (unit, sign, n, negated).
    times: Vec<(char, i8, f64, bool)>,
    owners: Vec<(u32, bool)>,
    groups: Vec<(u32, bool)>,
    /// Link-count tests: (comparison op, count, negated).
    links: Vec<(char, u64, bool)>,
    /// Device-number tests: (device, negated).
    devs: Vec<(u64, bool)>,
    /// Size tests: (comparison op, n, unit bytes, negated).
    sizes: Vec<(char, u64, Option<u64>, bool)>,
    /// Trailing marks: Some(false) for MARK_DIRS, Some(true) for LIST_TYPES.
    mark: Option<bool>,
    /// `e:string:` / `+cmd` shell code run for each candidate.
    evals: Vec<String>,
    /// `Yn`: keep at most n matches.
    max: Option<u64>,
    /// (sort key, reverse)
    sort: Option<(char, bool)>,
    null: bool,
    dot: bool,
    index: Option<(i64, i64)>,
}

/// Peel trailing `(...)` glob qualifier groups off a pattern. Only groups
/// whose contents parse entirely as qualifiers and that follow a glob part
/// are removed.
fn extract_quals(pattern: &str, extended: bool) -> Result<(String, Option<Quals>), String> {
    let mut pat = pattern.to_string();
    let mut quals = Quals::default();
    let mut any = false;
    loop {
        if !pat.ends_with(')') {
            break;
        }
        let bytes = pat.as_bytes();
        let mut depth = 0i64;
        let mut open = None;
        let mut i = bytes.len();
        while i > 0 {
            i -= 1;
            match bytes[i] {
                b')' => depth += 1,
                b'(' => {
                    depth -= 1;
                    if depth == 0 {
                        open = Some(i);
                        break;
                    }
                }
                0x01 => {
                    if i > 0 {
                        i -= 1;
                    }
                }
                _ => {}
            }
        }
        let open = match open {
            Some(o) => o,
            None => break,
        };
        let content = &pat[open + 1..pat.len() - 1];
        // Extended-glob qualifier form: (#q...)
        let qcontent = content.strip_prefix("#q").unwrap_or(content);
        match parse_quals(qcontent) {
            Some(q) => {
                merge_quals(&mut quals, q);
                any = true;
                pat.truncate(open);
            }
            None => {
                // With BARE_GLOB_QUAL, a trailing group with no `|` or `(`
                // (or `~` under EXTENDED_GLOB) is qualifiers, so an
                // unparseable one is an error rather than pattern text.
                let bare = !content.contains('|')
                    && !content.contains('(')
                    && !(extended && content.contains('~'));
                if content.starts_with("#q") || (bare && !content.starts_with('#')) {
                    let bad = content
                        .strip_prefix("#q")
                        .unwrap_or(content)
                        .chars()
                        .next()
                        .unwrap_or('?');
                    return Err(format!("unknown file attribute: {bad}"));
                }
                break;
            }
        }
    }
    if any {
        Ok((pat, Some(quals)))
    } else {
        Ok((pattern.to_string(), None))
    }
}

fn merge_quals(dst: &mut Quals, src: Quals) {
    dst.tests.extend(src.tests);
    dst.mode.extend(src.mode);
    dst.times.extend(src.times);
    dst.owners.extend(src.owners);
    dst.groups.extend(src.groups);
    dst.links.extend(src.links);
    dst.devs.extend(src.devs);
    dst.sizes.extend(src.sizes);
    dst.evals.extend(src.evals);
    if src.max.is_some() {
        dst.max = src.max;
    }
    if src.mark == Some(true) {
        dst.mark = Some(true);
    } else if src.mark == Some(false) && dst.mark != Some(true) {
        dst.mark = Some(false);
    }
    if src.sort.is_some() {
        dst.sort = src.sort;
    }
    dst.null |= src.null;
    dst.dot |= src.dot;
    if src.index.is_some() {
        dst.index = src.index;
    }
}

fn parse_quals(s: &str) -> Option<Quals> {
    if s.is_empty() {
        return None;
    }
    let chars: Vec<char> = s.chars().collect();
    let mut q = Quals::default();
    let mut i = 0;
    let mut negate = false;
    let mut recognized = false;
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        match c {
            // `^` toggles the sense of all following qualifiers.
            '^' => negate = !negate,
            '/' | '.' | '@' | '*' | 'F' | 'x' | 'r' | 'w' | 'A' | 'I' | 'E' | 'X' | 'p' | 'R'
            | 'S' | 's' | 't' | 'U' | 'G' => {
                q.tests.push((c, negate));
                recognized = true;
            }
            'm' => {
                let mut unit = 'd';
                if i < chars.len() && "Mwhmsd".contains(chars[i]) {
                    unit = chars[i];
                    i += 1;
                }
                let mut sign = 0i8;
                if i < chars.len() && (chars[i] == '-' || chars[i] == '+') {
                    sign = if chars[i] == '-' { -1 } else { 1 };
                    i += 1;
                }
                let mut num = String::new();
                while i < chars.len() && (chars[i].is_ascii_digit() || chars[i] == '.') {
                    num.push(chars[i]);
                    i += 1;
                }
                q.times.push((unit, sign, num.parse().ok()?, negate));
                recognized = true;
            }
            'u' | 'g' => {
                let id = parse_id_spec(&chars, &mut i, c == 'u')?;
                if c == 'u' {
                    q.owners.push((id, negate));
                } else {
                    q.groups.push((id, negate));
                }
                recognized = true;
            }
            'l' => {
                let mut op = '=';
                if i < chars.len() && (chars[i] == '-' || chars[i] == '+') {
                    op = chars[i];
                    i += 1;
                }
                let mut num = String::new();
                while i < chars.len() && chars[i].is_ascii_digit() {
                    num.push(chars[i]);
                    i += 1;
                }
                q.links.push((op, num.parse().ok()?, negate));
                recognized = true;
            }
            '%' => {
                let kind = if i < chars.len() && (chars[i] == 'b' || chars[i] == 'c') {
                    let k = if chars[i] == 'b' { 'B' } else { 'C' };
                    i += 1;
                    k
                } else {
                    '%'
                };
                q.tests.push((kind, negate));
                recognized = true;
            }
            'd' => {
                let mut num = String::new();
                while i < chars.len() && chars[i].is_ascii_digit() {
                    num.push(chars[i]);
                    i += 1;
                }
                q.devs.push((num.parse().ok()?, negate));
                recognized = true;
            }
            'L' => {
                let unit = if i < chars.len() {
                    let u = match chars[i] {
                        'k' | 'K' => Some(1024u64),
                        'm' | 'M' => Some(1024 * 1024),
                        'p' | 'P' => Some(512),
                        'g' | 'G' => Some(1024 * 1024 * 1024),
                        't' | 'T' => Some(1024u64 * 1024 * 1024 * 1024),
                        _ => None,
                    };
                    if u.is_some() {
                        i += 1;
                    }
                    u
                } else {
                    None
                };
                let mut op = '=';
                if i < chars.len() && (chars[i] == '-' || chars[i] == '+') {
                    op = chars[i];
                    i += 1;
                }
                let mut num = String::new();
                while i < chars.len() && chars[i].is_ascii_digit() {
                    num.push(chars[i]);
                    i += 1;
                }
                q.sizes.push((op, num.parse().ok()?, unit, negate));
                recognized = true;
            }
            'M' | 'T' => {
                if !negate {
                    if c == 'T' {
                        q.mark = Some(true);
                    } else if q.mark != Some(true) {
                        q.mark = Some(false);
                    }
                }
                recognized = true;
            }
            'e' => {
                let open = *chars.get(i)?;
                i += 1;
                let close = match open {
                    '[' => ']',
                    '{' => '}',
                    '<' => '>',
                    c => c,
                };
                let mut code = String::new();
                while i < chars.len() && chars[i] != close {
                    code.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    return None;
                }
                i += 1;
                q.evals.push(code);
                recognized = true;
            }
            '+' => {
                let mut code = String::new();
                while i < chars.len() && (chars[i].is_ascii_alphanumeric() || chars[i] == '_') {
                    code.push(chars[i]);
                    i += 1;
                }
                if code.is_empty() {
                    return None;
                }
                q.evals.push(code);
                recognized = true;
            }
            'Y' => {
                let mut num = String::new();
                while i < chars.len() && chars[i].is_ascii_digit() {
                    num.push(chars[i]);
                    i += 1;
                }
                q.max = Some(num.parse().ok()?);
                recognized = true;
            }
            'f' => {
                let (specs, used) = parse_mode_spec(&chars[i..])?;
                for (op, value, mask) in specs {
                    q.mode.push((op, value, mask, negate));
                }
                i += used;
                recognized = true;
            }
            'N' => {
                if !negate {
                    q.null = true;
                }
                recognized = true;
            }
            'D' => {
                if !negate {
                    q.dot = true;
                }
                recognized = true;
            }
            'o' | 'O' => {
                if i < chars.len() {
                    let k = chars[i];
                    i += 1;
                    if !negate {
                        q.sort = Some((k, c == 'O'));
                    }
                    recognized = true;
                } else {
                    return None;
                }
            }
            '[' => {
                let mut r = String::new();
                while i < chars.len() && chars[i] != ']' {
                    r.push(chars[i]);
                    i += 1;
                }
                if i >= chars.len() {
                    return None;
                }
                i += 1;
                let (a, b) = match r.split_once(',') {
                    Some((a, b)) => (a, b),
                    None => (&r[..], &r[..]),
                };
                let a: i64 = a.parse().ok()?;
                let b: i64 = b.parse().ok()?;
                if !negate {
                    q.index = Some((a, b));
                }
                recognized = true;
            }
            c if c.is_ascii_digit() || c == '-' || c == ',' => {}
            _ => return None,
        }
    }
    if recognized {
        Some(q)
    } else {
        None
    }
}

/// Parse the spec following `f`: an octal mode (optionally prefixed by
/// `=`, `+` or `-`, with `?` wildcards) or a delimited symbolic list.
/// Returns (op, value, mask) clauses and the number of chars consumed.
fn parse_mode_spec(chars: &[char]) -> Option<(Vec<(char, u32, u32)>, usize)> {
    let mut out = Vec::new();
    match chars.first() {
        Some(&op @ ('=' | '+' | '-')) => {
            let (value, wild, used) = scan_octal_mode(&chars[1..]);
            if used == 0 {
                return None;
            }
            let mask = if op == '=' { 0o7777 & !wild } else { value };
            out.push((op, value, mask));
            Some((out, used + 1))
        }
        Some(c) if c.is_ascii_digit() || *c == '?' => {
            let (value, wild, used) = scan_octal_mode(chars);
            if used == 0 {
                return None;
            }
            out.push(('=', value, 0o7777 & !wild));
            Some((out, used))
        }
        Some(&open) => {
            let close = match open {
                '[' => ']',
                '{' => '}',
                '<' => '>',
                c => c,
            };
            let mut end = 1;
            while end < chars.len() && chars[end] != close {
                end += 1;
            }
            if end >= chars.len() {
                return None;
            }
            let spec: String = chars[1..end].iter().collect();
            for clause in spec.split(',') {
                out.push(parse_symbolic_mode(clause)?);
            }
            Some((out, end + 1))
        }
        None => None,
    }
}

/// Octal digits with `?` wildcards. Returns (value, wildcard bits, used).
fn scan_octal_mode(chars: &[char]) -> (u32, u32, usize) {
    let mut value = 0u32;
    let mut wild = 0u32;
    let mut used = 0;
    for &c in chars {
        if let Some(d) = c.to_digit(8) {
            value = value * 8 + d;
            wild *= 8;
        } else if c == '?' {
            value *= 8;
            wild = wild * 8 + 7;
        } else {
            break;
        }
        used += 1;
    }
    (value, wild, used)
}

/// One comma-separated symbolic clause such as `gu+w` or `o-rx`.
fn parse_symbolic_mode(clause: &str) -> Option<(char, u32, u32)> {
    let chars: Vec<char> = clause.chars().collect();
    let mut i = 0;
    let mut who = Vec::new();
    while i < chars.len() && matches!(chars[i], 'u' | 'g' | 'o' | 'a') {
        who.push(chars[i]);
        i += 1;
    }
    if who.is_empty() {
        who.push('a');
    }
    let op = *chars.get(i)?;
    if !matches!(op, '=' | '+' | '-') {
        return None;
    }
    i += 1;
    let mut value = 0u32;
    let mut who_mask = 0u32;
    let shifts: Vec<u32> = who
        .iter()
        .flat_map(|w| match w {
            'u' => vec![6],
            'g' => vec![3],
            'o' => vec![0],
            _ => vec![6, 3, 0],
        })
        .collect();
    for shift in &shifts {
        who_mask |= 7 << shift;
    }
    while i < chars.len() {
        let c = chars[i];
        i += 1;
        for &shift in &shifts {
            match c {
                'r' => value |= 4 << shift,
                'w' => value |= 2 << shift,
                'x' => value |= 1 << shift,
                's' => value |= if shift == 6 { 0o4000 } else { 0o2000 },
                't' => value |= 0o1000,
                d if d.is_digit(8) => value |= d.to_digit(8).unwrap() << shift,
                _ => return None,
            }
        }
    }
    let mask = if op == '=' { who_mask | 0o7000 } else { value };
    Some((op, value, mask))
}

fn parse_id_spec(chars: &[char], i: &mut usize, user: bool) -> Option<u32> {
    if *i < chars.len() && chars[*i].is_ascii_digit() {
        let mut n = String::new();
        while *i < chars.len() && chars[*i].is_ascii_digit() {
            n.push(chars[*i]);
            *i += 1;
        }
        return n.parse().ok();
    }
    let open = *chars.get(*i)?;
    *i += 1;
    let close = match open {
        '[' => ']',
        '{' => '}',
        '<' => '>',
        c => c,
    };
    let mut name = String::new();
    while *i < chars.len() && chars[*i] != close {
        name.push(chars[*i]);
        *i += 1;
    }
    if *i >= chars.len() {
        return None;
    }
    *i += 1;
    let cname = std::ffi::CString::new(name).ok()?;
    unsafe {
        if user {
            let pw = libc::getpwnam(cname.as_ptr());
            (!pw.is_null()).then(|| (*pw).pw_uid)
        } else {
            let gr = libc::getgrnam(cname.as_ptr());
            (!gr.is_null()).then(|| (*gr).gr_gid)
        }
    }
}

fn qual_exec(p: &str) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(p)
        .map(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
        .unwrap_or(false)
}

fn qual_access(p: &str, mode: i32) -> bool {
    match std::ffi::CString::new(p) {
        Ok(c) => unsafe { libc::access(c.as_ptr(), mode) == 0 },
        Err(_) => false,
    }
}

fn apply_quals(
    mut items: Vec<String>,
    q: &Quals,
    mut shell: Option<&mut crate::shell::Shell>,
) -> Vec<String> {
    // The eval qualifiers set REPLY/reply; restore whatever was there before.
    let saved_reply = if q.evals.is_empty() {
        None
    } else {
        shell
            .as_ref()
            .map(|sh| (sh.get_var("REPLY").cloned(), sh.get_var("reply").cloned()))
    };
    if !q.tests.is_empty()
        || !q.mode.is_empty()
        || !q.times.is_empty()
        || !q.owners.is_empty()
        || !q.groups.is_empty()
        || !q.links.is_empty()
        || !q.devs.is_empty()
        || !q.sizes.is_empty()
        || !q.evals.is_empty()
    {
        use std::os::unix::fs::{FileTypeExt, MetadataExt, PermissionsExt};
        let now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0);
        let mut kept = Vec::with_capacity(items.len());
        for item in items {
            let p = &item;
            let md = std::fs::symlink_metadata(p);
            // zsh's default is to apply qualifiers to the link itself.
            let meta = std::fs::symlink_metadata(p);
            let mode = meta
                .as_ref()
                .map(|m| m.permissions().mode() & 0o7777)
                .unwrap_or(0);
            let tests_ok = q.tests.iter().all(|(kind, neg)| {
                let base = match kind {
                    '/' => md.as_ref().map(|m| m.is_dir()).unwrap_or(false),
                    '.' => md
                        .as_ref()
                        .map(|m| m.file_type().is_file())
                        .unwrap_or(false),
                    '@' => md
                        .as_ref()
                        .map(|m| m.file_type().is_symlink())
                        .unwrap_or(false),
                    '*' => qual_exec(p),
                    'F' => meta
                        .as_ref()
                        .map(|m| m.is_dir() && m.len() > 0)
                        .unwrap_or(false),
                    'x' => qual_access(p, libc::X_OK),
                    'r' => qual_access(p, libc::R_OK),
                    'w' => qual_access(p, libc::W_OK),
                    'U' => {
                        (unsafe { libc::geteuid() })
                            == meta.as_ref().map(|m| m.uid()).unwrap_or(u32::MAX)
                    }
                    'G' => {
                        (unsafe { libc::getegid() })
                            == meta.as_ref().map(|m| m.gid()).unwrap_or(u32::MAX)
                    }
                    '%' => meta
                        .as_ref()
                        .map(|m| m.file_type().is_block_device() || m.file_type().is_char_device())
                        .unwrap_or(false),
                    'B' => meta
                        .as_ref()
                        .map(|m| m.file_type().is_block_device())
                        .unwrap_or(false),
                    'C' => meta
                        .as_ref()
                        .map(|m| m.file_type().is_char_device())
                        .unwrap_or(false),
                    's' => mode & 0o4000 != 0,
                    'S' => mode & 0o2000 != 0,
                    't' => mode & 0o1000 != 0,
                    _ => true,
                };
                if *neg {
                    !base
                } else {
                    base
                }
            });
            let mode_ok = q.mode.iter().all(|(op, val, mask, neg)| {
                let ok = match op {
                    '=' => mode & mask == *val,
                    '+' => mode & val == *val,
                    '-' => mode & val == 0,
                    _ => true,
                };
                if *neg {
                    !ok
                } else {
                    ok
                }
            });
            let uid = meta.as_ref().map(|m| m.uid()).unwrap_or(u32::MAX);
            let gid = meta.as_ref().map(|m| m.gid()).unwrap_or(u32::MAX);
            let nlink = meta.as_ref().map(|m| m.nlink()).unwrap_or(0);
            let owner_ok = q.owners.iter().all(|(u, neg)| (uid == *u) != *neg);
            let group_ok = q.groups.iter().all(|(g, neg)| (gid == *g) != *neg);
            let dev = meta.as_ref().map(|m| m.dev()).unwrap_or(u64::MAX);
            let dev_ok = q.devs.iter().all(|(d, neg)| (dev == *d) != *neg);
            let size = meta.as_ref().map(|m| m.len()).unwrap_or(0);
            let size_ok = q.sizes.iter().all(|(op, n, unit, neg)| {
                let ok = match unit {
                    None => match op {
                        '+' => size > *n,
                        '-' => size < *n,
                        _ => size == *n,
                    },
                    Some(u) => {
                        let rounded = size.div_ceil(*u);
                        match op {
                            '+' => size > n * u,
                            '-' => size <= n.saturating_sub(1) * u,
                            _ => rounded == *n,
                        }
                    }
                };
                ok != *neg
            });
            let links_ok = q.links.iter().all(|(op, n, neg)| {
                let ok = match op {
                    '+' => nlink > *n,
                    '-' => nlink < *n,
                    _ => nlink == *n,
                };
                ok != *neg
            });
            let mtime = meta
                .as_ref()
                .ok()
                .and_then(|m| m.modified().ok())
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map(|d| d.as_secs_f64())
                .unwrap_or(0.0);
            let time_ok = q.times.iter().all(|(unit, sign, n, neg)| {
                let unit_secs = match unit {
                    'M' => 30.0 * 86400.0,
                    'w' => 7.0 * 86400.0,
                    'h' => 3600.0,
                    'm' => 60.0,
                    's' => 1.0,
                    _ => 86400.0,
                };
                let diff = ((now - mtime) / unit_secs).trunc();
                let ok = match sign {
                    -1 => diff < *n,
                    1 => diff > *n,
                    _ => diff == *n,
                };
                ok != *neg
            });
            if !(tests_ok
                && mode_ok
                && owner_ok
                && group_ok
                && links_ok
                && time_ok
                && dev_ok
                && size_ok)
            {
                continue;
            }
            // e:string: / +cmd qualifiers run shell code with REPLY set.
            let mut accepted = vec![item];
            let mut ok = true;
            for code in &q.evals {
                let Some(sh) = shell.as_mut() else { break };
                sh.set_scalar("REPLY", accepted.first().cloned().unwrap_or_default());
                let _ = sh.unset_var("reply");
                let flow = sh.run_string(&unescape(code));
                if !flow.is_normal() || flow.status() != 0 {
                    ok = false;
                    break;
                }
                if let Some(v) = sh.get_var("reply") {
                    match v.value.clone() {
                        crate::shell::VarValue::Array(a) => accepted = a,
                        crate::shell::VarValue::Scalar(s) => accepted = vec![s],
                        crate::shell::VarValue::Assoc(_) => {}
                    }
                } else if let Some(v) = sh.get_var("REPLY") {
                    accepted = vec![v.value.as_scalar()];
                }
            }
            if ok {
                kept.extend(accepted);
            }
        }
        items = kept;
    }
    if let Some((key, reverse)) = q.sort {
        match key {
            'm' => items.sort_by_key(|p| std::fs::metadata(p).and_then(|m| m.modified()).ok()),
            'L' => items.sort_by_key(|p| std::fs::metadata(p).map(|m| m.len()).unwrap_or(0)),
            'l' => {
                use std::os::unix::fs::MetadataExt;
                items.sort_by_key(|p| std::fs::metadata(p).map(|m| m.nlink()).unwrap_or(0))
            }
            _ => items.sort(),
        }
        // mtime/size/link sorts default to descending under `o`; name sorts
        // default ascending.
        let do_reverse = match key {
            'm' | 'L' | 'l' => !reverse,
            _ => reverse,
        };
        if do_reverse {
            items.reverse();
        }
    } else if q.max.filter(|n| *n > 0).is_none() {
        // zsh sorts the final result; multi-word `reply` expansions can
        // change the order, so sort again here.
        items.sort_by(|a, b| crate::shell::collate(a, b));
    }
    if let Some((a, b)) = q.index {
        let n = items.len() as i64;
        let norm = |v: i64| -> usize {
            if v < 0 {
                (n + v).max(0) as usize
            } else {
                (v - 1).max(0) as usize
            }
        };
        let start = norm(a).min(items.len());
        let end = (norm(b) + 1).min(items.len());
        if start < end {
            items = items[start..end].to_vec();
        } else {
            items.clear();
        }
    }
    if let Some((reply_param, reply_array)) = saved_reply {
        if let Some(sh) = shell.as_mut() {
            match reply_param {
                Some(v) => sh.set_var_full("REPLY", v),
                None => {
                    let _ = sh.unset_var("REPLY");
                }
            }
            match reply_array {
                Some(v) => sh.set_var_full("reply", v),
                None => {
                    let _ = sh.unset_var("reply");
                }
            }
        }
    }
    if let Some(kind) = q.mark {
        use std::os::unix::fs::{FileTypeExt, PermissionsExt};
        for p in &mut items {
            let md = std::fs::symlink_metadata(&*p);
            let mark = match md {
                Ok(m) if kind => {
                    let ft = m.file_type();
                    if ft.is_dir() {
                        "/"
                    } else if ft.is_symlink() {
                        "@"
                    } else if ft.is_fifo() {
                        "|"
                    } else if ft.is_socket() {
                        "="
                    } else if ft.is_block_device() || ft.is_char_device() {
                        "%"
                    } else if ft.is_file() && m.permissions().mode() & 0o111 != 0 {
                        "*"
                    } else if ft.is_file() {
                        " "
                    } else {
                        ""
                    }
                }
                Ok(m) if m.is_dir() => "/",
                _ => "",
            };
            p.push_str(mark);
        }
    }
    items
}

/// Expand a glob pattern into matching paths (sorted). Returns Ok(vec![]) when
/// nothing matched and NULL_GLOB is active; Err when NOMATCH is active.
pub fn glob(
    shell: Option<&mut crate::shell::Shell>,
    pattern: &str,
    opts: &GlobOptions,
) -> Result<Vec<String>, String> {
    let original = pattern;
    let (stripped, quals) = extract_quals(pattern, opts.extended)?;
    let pattern = stripped.as_str();
    let mut adjusted = opts.clone();
    if let Some(q) = &quals {
        if q.dot {
            adjusted.dot_glob = true;
        }
    }
    let opts = &adjusted;
    let null_glob = opts.null_glob || quals.as_ref().map(|q| q.null).unwrap_or(false);
    // Fast path: no magic at all.
    if !has_magic(pattern) {
        let mut items = vec![unescape(pattern)];
        if let Some(q) = &quals {
            items = apply_quals(items, q, shell);
        }
        return Ok(items);
    }
    let comps = split_components(pattern);
    let absolute = pattern.starts_with('/');
    let mut bases: Vec<String> = if absolute {
        vec!["/".to_string()]
    } else {
        vec![String::new()]
    };

    for (ci, comp) in comps.iter().enumerate() {
        let is_last = ci == comps.len() - 1;
        if comp.is_empty() {
            continue;
        }
        let magic = component_magic(comp);
        if !magic {
            let lit = unescape(comp);
            let mut next = Vec::new();
            for b in &bases {
                let joined = join_path(b, &lit);
                let ospath = crate::shell::string_to_os(&joined);
                if is_last {
                    if Path::new(&ospath).exists() {
                        next.push(joined);
                    }
                } else if Path::new(&ospath).is_dir() {
                    next.push(joined);
                }
            }
            bases = next;
            if bases.is_empty() {
                break;
            }
            continue;
        }
        // `**` recursion component.
        if comp == "**" {
            let mut all = Vec::new();
            for b in &bases {
                collect_dirs(b, opts.dot_glob, &mut all, 0);
            }
            all.sort_by(|a, b| crate::shell::collate(a, b));
            bases = all;
            continue;
        }
        let mut next = Vec::new();
        for b in &bases {
            let dir = if b.is_empty() { "." } else { b.as_str() };
            let rd = match std::fs::read_dir(crate::shell::string_to_os(dir)) {
                Ok(rd) => rd,
                Err(_) => continue,
            };
            let mut names: Vec<String> = Vec::new();
            for entry in rd.flatten() {
                names.push(crate::shell::os_to_string(&entry.file_name()));
            }
            names.sort_by(|a, b| crate::shell::collate(a, b));
            for name in names {
                if name.starts_with('.') && !opts.dot_glob {
                    // Explicit leading dot in pattern required.
                    let first = comp.chars().next();
                    let explicit_dot = match first {
                        Some('.') => true,
                        Some(ESC) => comp.chars().nth(1) == Some('.'),
                        _ => false,
                    };
                    if !explicit_dot {
                        continue;
                    }
                }
                if !pattern_match(comp, &name, opts.extended) {
                    continue;
                }
                let joined = join_path(b, &name);
                let ospath = crate::shell::string_to_os(&joined);
                if is_last {
                    next.push(joined);
                } else if Path::new(&ospath).is_dir() {
                    next.push(joined);
                }
            }
        }
        bases = next;
        if bases.is_empty() {
            break;
        }
    }

    if bases.is_empty() {
        if null_glob {
            return Ok(Vec::new());
        }
        if opts.nomatch {
            return Err(format!("no matches found: {}", unescape(original)));
        }
        return Ok(vec![unescape(pattern)]);
    }
    // zsh presents matches in sorted order; `Yn` implies unsorted traversal
    // order unless an explicit sort qualifier was given.
    let short_circuit = quals.as_ref().and_then(|q| q.max).filter(|n| *n > 0);
    let explicit_sort = quals.as_ref().is_some_and(|q| q.sort.is_some());
    bases.sort_by(|a, b| crate::shell::collate(a, b));
    if short_circuit.is_some() && !explicit_sort {
        // `Yn` implies `oN` when no sort qualifier was given.
        bases.reverse();
    }
    if let Some(q) = &quals {
        bases = apply_quals(bases, q, shell);
        if let Some(n) = q.max.filter(|n| *n > 0) {
            bases.truncate(n as usize);
        }
        if bases.is_empty() {
            if null_glob {
                return Ok(Vec::new());
            }
            if opts.nomatch {
                return Err(format!("no matches found: {}", unescape(original)));
            }
        }
    }
    Ok(bases)
}

fn join_path(base: &str, name: &str) -> String {
    if base.is_empty() {
        name.to_string()
    } else if base.ends_with('/') {
        format!("{base}{name}")
    } else {
        format!("{base}/{name}")
    }
}

fn collect_dirs(base: &str, dot: bool, out: &mut Vec<String>, depth: usize) {
    if depth > 64 {
        return;
    }
    out.push(if base.is_empty() {
        String::new()
    } else {
        base.to_string()
    });
    let dir = if base.is_empty() { "." } else { base };
    let rd = match std::fs::read_dir(crate::shell::string_to_os(dir)) {
        Ok(rd) => rd,
        Err(_) => return,
    };
    let mut names = Vec::new();
    for e in rd.flatten() {
        if let Ok(ft) = e.file_type() {
            if ft.is_dir() {
                let n = crate::shell::os_to_string(&e.file_name());
                if !dot && n.starts_with('.') {
                    continue;
                }
                names.push(n);
            }
        }
    }
    names.sort_by(|a, b| crate::shell::collate(a, b));
    for n in names {
        let child = join_path(base, &n);
        collect_dirs(&child, dot, out, depth + 1);
    }
}

/// Remove the shortest/longest matching prefix.
pub fn remove_prefix<'a>(
    s: &'a str,
    pat: &str,
    longest: bool,
    extended: bool,
) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    // Literal pattern: there is at most one match.
    let literal = !pat.bytes().any(|b| matches!(b, b'*' | b'?' | b'[' | 0x01))
        && !(extended
            && pat
                .bytes()
                .any(|b| matches!(b, b'^' | b'(' | b')' | b'|' | b'~' | b'#')));
    if literal {
        return match s.strip_prefix(pat) {
            Some(rest) => Cow::Owned(rest.to_string()),
            None => Cow::Borrowed(s),
        };
    }
    if longest {
        let mut i = s.len();
        loop {
            if pattern_match(pat, &s[..i], extended) {
                return Cow::Owned(s[i..].to_string());
            }
            if i == 0 {
                break;
            }
            i -= 1;
            while !s.is_char_boundary(i) {
                i -= 1;
            }
        }
    } else {
        let mut i = 0;
        loop {
            if pattern_match(pat, &s[..i], extended) {
                return Cow::Owned(s[i..].to_string());
            }
            match s[i..].chars().next() {
                Some(c) => i += c.len_utf8(),
                None => break,
            }
        }
    }
    Cow::Borrowed(s)
}

/// Remove the shortest/longest matching suffix.
pub fn remove_suffix<'a>(
    s: &'a str,
    pat: &str,
    longest: bool,
    extended: bool,
) -> std::borrow::Cow<'a, str> {
    use std::borrow::Cow;
    let literal = !pat.bytes().any(|b| matches!(b, b'*' | b'?' | b'[' | 0x01))
        && !(extended
            && pat
                .bytes()
                .any(|b| matches!(b, b'^' | b'(' | b')' | b'|' | b'~' | b'#')));
    if literal {
        return match s.strip_suffix(pat) {
            Some(rest) => Cow::Owned(rest.to_string()),
            None => Cow::Borrowed(s),
        };
    }
    if longest {
        let mut i = 0;
        loop {
            if pattern_match(pat, &s[i..], extended) {
                return Cow::Owned(s[..i].to_string());
            }
            match s[i..].chars().next() {
                Some(c) => i += c.len_utf8(),
                None => break,
            }
        }
    } else {
        let mut i = s.len();
        loop {
            if pattern_match(pat, &s[i..], extended) {
                return Cow::Owned(s[..i].to_string());
            }
            if i == 0 {
                break;
            }
            i -= 1;
            while !s.is_char_boundary(i) {
                i -= 1;
            }
        }
    }
    Cow::Borrowed(s)
}

/// Find the earliest (and at that position longest) match of pat in s.
pub fn find_match(s: &str, pat: &str, extended: bool) -> Option<(usize, usize)> {
    let mut starts: Vec<usize> = s.char_indices().map(|(i, _)| i).collect();
    starts.push(s.len());
    for &start in &starts {
        let mut ends: Vec<usize> = s[start..].char_indices().map(|(i, _)| start + i).collect();
        ends.push(s.len());
        for &end in ends.iter().rev() {
            if end > start && pattern_match(pat, &s[start..end], extended) {
                return Some((start, end));
            }
        }
        // Also allow empty match.
        if pattern_match(pat, "", extended) {
            return Some((start, start));
        }
    }
    None
}

type Caps = Vec<(usize, usize, usize)>;

pub struct CaptureMatch {
    /// Captured spans by group id (0-based); None when a group did not match.
    pub groups: Vec<Option<(usize, usize)>>,
}

/// Enumerate all ways `nodes` can match a prefix of `text`. Each result is
/// (consumed bytes, captures). Bounded by `limit` results and `budget` steps.
fn matches_prefix(
    nodes: &[Node],
    text: &str,
    base: usize,
    ci: bool,
    budget: &mut u32,
    limit: usize,
) -> Vec<(usize, Caps)> {
    if *budget == 0 {
        return Vec::new();
    }
    *budget -= 1;
    let (node, rest) = match nodes.split_first() {
        None => return vec![(0, Vec::new())],
        Some(x) => x,
    };
    let mut out: Vec<(usize, Caps)> = Vec::new();
    match node {
        Node::AnchorStart => {
            if base == 0 {
                return matches_prefix(rest, text, base, ci, budget, limit);
            }
        }
        Node::AnchorEnd => {
            if text.is_empty() {
                return matches_prefix(rest, text, base, ci, budget, limit);
            }
        }
        Node::Lit(c) => {
            if let Some(t) = text.chars().next() {
                if eq_char(*c, t, ci) {
                    let n = t.len_utf8();
                    for (m, caps) in matches_prefix(rest, &text[n..], base + n, ci, budget, limit) {
                        out.push((n + m, caps));
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
            }
        }
        Node::Any => {
            if let Some(t) = text.chars().next() {
                let n = t.len_utf8();
                for (m, caps) in matches_prefix(rest, &text[n..], base + n, ci, budget, limit) {
                    out.push((n + m, caps));
                    if out.len() >= limit {
                        break;
                    }
                }
            }
        }
        Node::Class(cls) => {
            if let Some(t) = text.chars().next() {
                if cls.matches_ci(t, ci) {
                    let n = t.len_utf8();
                    for (m, caps) in matches_prefix(rest, &text[n..], base + n, ci, budget, limit) {
                        out.push((n + m, caps));
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
            }
        }
        Node::NumRange(lo, hi) => {
            let (num, after) = read_number(text);
            if let Some(v) = num {
                if lo.map_or(true, |l| v >= l) && hi.map_or(true, |h| v <= h) {
                    let n = text.len() - after.len();
                    for (m, caps) in matches_prefix(rest, after, base + n, ci, budget, limit) {
                        out.push((n + m, caps));
                        if out.len() >= limit {
                            break;
                        }
                    }
                }
            }
        }
        Node::Star => {
            let mut positions = vec![0usize];
            positions.extend(text.char_indices().skip(1).map(|(i, _)| i));
            positions.push(text.len());
            for i in positions {
                for (n, caps) in matches_prefix(rest, &text[i..], base + i, ci, budget, limit) {
                    out.push((i + n, caps));
                    if out.len() >= limit {
                        break;
                    }
                }
                if out.len() >= limit {
                    break;
                }
            }
        }
        Node::Group(id, alts) => {
            for alt in alts {
                let alt_matches = matches_prefix(alt, text, base, ci, budget, limit);
                for (n1, mut caps1) in alt_matches {
                    caps1.push((*id, base, base + n1));
                    for (n2, caps2) in
                        matches_prefix(rest, &text[n1..], base + n1, ci, budget, limit)
                    {
                        let mut caps = caps1.clone();
                        caps.extend(caps2);
                        out.push((n1 + n2, caps));
                        if out.len() >= limit {
                            break;
                        }
                    }
                    if out.len() >= limit {
                        break;
                    }
                }
                if out.len() >= limit {
                    break;
                }
            }
        }
        Node::Repeat(atom, min, max) => {
            let mut levels: Vec<Vec<(usize, Caps)>> = vec![vec![(0, Vec::new())]];
            let lim = max.unwrap_or(usize::MAX).min(16);
            while levels.len() - 1 < lim {
                let mut next: Vec<(usize, Caps)> = Vec::new();
                for (off, caps) in levels.last().unwrap() {
                    for (n, c2) in matches_prefix(
                        std::slice::from_ref(atom),
                        &text[*off..],
                        base + off,
                        ci,
                        budget,
                        limit,
                    ) {
                        let mut nc = caps.clone();
                        nc.extend(c2);
                        next.push((off + n, nc));
                        if next.len() >= limit {
                            break;
                        }
                    }
                    if next.len() >= limit {
                        break;
                    }
                }
                if next.is_empty() {
                    break;
                }
                levels.push(next);
            }
            for count in (*min..levels.len()).rev() {
                for (off, caps) in &levels[count] {
                    for (n, caps2) in
                        matches_prefix(rest, &text[*off..], base + off, ci, budget, limit)
                    {
                        let mut c = caps.clone();
                        c.extend(caps2);
                        out.push((off + n, c));
                        if out.len() >= limit {
                            break;
                        }
                    }
                    if out.len() >= limit {
                        break;
                    }
                }
                if out.len() >= limit {
                    break;
                }
            }
        }
    }
    out
}

/// Match with capture support for `(#b)`/`(#m)`. Returns group spans on the
/// first full match.
pub fn pattern_match_capture(pat: &str, text: &str) -> Option<CaptureMatch> {
    let mut p = pat.to_string();
    let ci = strip_ext_flags(&mut p);
    if p.starts_with('^') {
        // Negation with captures: fall back to the boolean matcher.
        return if pattern_match(&p[1..], text, true) {
            None
        } else {
            Some(CaptureMatch { groups: Vec::new() })
        };
    }
    let nodes = compile_ext(&p);
    let mut budget = 200_000u32;
    let results = matches_prefix(&nodes, text, 0, ci, &mut budget, 128);
    for (consumed, caps) in results {
        if consumed == text.len() {
            let max_id = caps.iter().map(|(id, _, _)| *id).max();
            let mut groups: Vec<Option<(usize, usize)>> =
                vec![None; max_id.map(|m| m + 1).unwrap_or(0)];
            for (id, a, b) in caps {
                if id < groups.len() {
                    groups[id] = Some((a, b));
                }
            }
            return Some(CaptureMatch { groups });
        }
    }
    None
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn stars() {
        assert!(pattern_match("a*", "abc", false));
        assert!(pattern_match("*c", "abc", false));
        assert!(pattern_match("a*c", "abc", false));
        assert!(!pattern_match("a*c", "abd", false));
        assert!(pattern_match("*", "", false));
    }

    #[test]
    fn question() {
        assert!(pattern_match("a?c", "abc", false));
        assert!(!pattern_match("a?c", "ac", false));
        assert!(pattern_match("?", "é", false));
    }

    #[test]
    fn classes() {
        assert!(pattern_match("[abc]", "b", false));
        assert!(!pattern_match("[abc]", "d", false));
        assert!(pattern_match("[a-z]", "m", false));
        assert!(pattern_match("[!a-z]", "M", false));
    }

    #[test]
    fn escapes() {
        let p = format!("a{ESC}*b");
        assert!(pattern_match(&p, "a*b", false));
        assert!(!pattern_match(&p, "axxb", false));
    }

    #[test]
    fn prefix_suffix() {
        assert_eq!(remove_prefix("hello", "h*", false, false), "ello");
        assert_eq!(remove_prefix("hello", "h*", true, false), "");
        assert_eq!(remove_suffix("hello", "*o", false, false), "hell");
        assert_eq!(remove_suffix("hello", "*o", true, false), "");
    }

    #[test]
    fn ext_repeat() {
        assert!(pattern_match("a#", "aaa", true));
        assert!(pattern_match("a##", "aaa", true));
        assert!(!pattern_match("a##", "", true));
        assert!(pattern_match("(a|b)#", "aab", true));
        assert!(pattern_match("(ab)#", "abab", true));
    }

    #[test]
    fn glob_dir() {
        let tmp = std::env::temp_dir().join(format!("rshglob{}", std::process::id()));
        let _ = std::fs::create_dir_all(&tmp);
        std::fs::write(tmp.join("a.txt"), "").unwrap();
        std::fs::write(tmp.join("b.txt"), "").unwrap();
        std::fs::write(tmp.join("c.md"), "").unwrap();
        let pat = format!("{}/*.txt", tmp.display());
        let got = glob(None, &pat, &GlobOptions::default()).unwrap();
        assert_eq!(got.len(), 2);
        let _ = std::fs::remove_dir_all(&tmp);
    }
}
