//! Shell lexer.
//!
//! Produces a token stream where words keep their quoting structure as a
//! sequence of [`WordPart`]s. Here-document bodies are collected when the
//! terminating newline of the command line is reached and attached to the
//! corresponding redirection token.

use crate::ast::{ParamExp, ParamOp, ProcDir, RedirOp, TrimSide, Word, WordPart};

#[derive(Debug, Clone)]
pub struct Token {
    pub kind: TokenKind,
    pub heredoc: Option<usize>,
}

#[derive(Debug, Clone)]
pub enum TokenKind {
    Word(Word),
    Op(Op),
    IoNumber(i32),
    /// `{name}` immediately before a redirection operator.
    VarFd(String),
    /// `(( expression ))`
    Arith(String),
    Newline,
    Eof,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Op {
    Semi,
    SemiPipe,
    DSemi,
    SemiAmp,
    DSemiAmp,
    Amp,
    AmpPipe,
    AmpBang,
    AndIf,
    OrIf,
    Pipe,
    PipeAmp,
    LParen,
    RParen,
    Redir(RedirOp),
}

#[derive(Debug, Clone)]
pub struct HereDoc {
    pub body: String,
    pub quoted: bool,
}

pub struct Lexed {
    pub tokens: Vec<Token>,
    pub heredocs: Vec<HereDoc>,
}

#[derive(Debug, Clone)]
pub struct LexError {
    pub msg: String,
    /// Byte offset of the error, kept for diagnostics.
    #[allow(dead_code)]
    pub offset: usize,
}

struct PendingHereDoc {
    token_idx: usize,
    delim: String,
    quoted: bool,
    strip: bool,
}

pub struct Lexer<'a> {
    src: &'a str,
    pos: usize,
    tokens: Vec<Token>,
    heredocs: Vec<HereDoc>,
    pending_heredocs: Vec<PendingHereDoc>,
    /// Set right after a `<<` / `<<-` operator: the next word is the delimiter.
    awaiting_heredoc: Option<(usize, bool)>,
    /// Fragment mode: whitespace and operator characters are literal (used
    /// for the inside of `${...}` modifiers and subscripts).
    fragment: bool,
    /// Inside `[[ ... ]]`: `#` is not a comment there.
    in_cond: bool,
}

pub fn tokenize(src: &str) -> Result<Lexed, LexError> {
    let mut lx = Lexer {
        src,
        pos: 0,
        tokens: Vec::new(),
        heredocs: Vec::new(),
        pending_heredocs: Vec::new(),
        awaiting_heredoc: None,
        fragment: false,
        in_cond: false,
    };
    lx.run()?;
    Ok(Lexed {
        tokens: lx.tokens,
        heredocs: lx.heredocs,
    })
}

impl<'a> Lexer<'a> {
    fn bytes(&self) -> &'a [u8] {
        self.src.as_bytes()
    }

    fn peek(&self) -> u8 {
        self.bytes().get(self.pos).copied().unwrap_or(0)
    }

    fn peek_at(&self, n: usize) -> u8 {
        self.bytes().get(self.pos + n).copied().unwrap_or(0)
    }

    fn bump(&mut self) -> u8 {
        let b = self.peek();
        if b != 0 {
            self.pos += 1;
        }
        b
    }

    fn err(&self, msg: impl Into<String>) -> LexError {
        LexError {
            msg: msg.into(),
            offset: self.pos,
        }
    }

    fn push_op(&mut self, op: Op) {
        self.tokens.push(Token {
            kind: TokenKind::Op(op),
            heredoc: None,
        });
    }

    fn run(&mut self) -> Result<(), LexError> {
        loop {
            // Skip blanks and line continuations.
            loop {
                match self.peek() {
                    b' ' | b'\t' | b'\r' => {
                        self.pos += 1;
                    }
                    b'\\' if self.peek_at(1) == b'\n' => {
                        self.pos += 2;
                    }
                    _ => break,
                }
            }
            if self.pos >= self.src.len() {
                // A here-doc without a terminating newline gets whatever was
                // left; read it now.
                if !self.pending_heredocs.is_empty() {
                    self.read_heredocs(true)?;
                }
                self.tokens.push(Token {
                    kind: TokenKind::Eof,
                    heredoc: None,
                });
                return Ok(());
            }
            let b = self.peek();
            if ((b == b'<' || b == b'>') && self.peek_at(1) == b'(')
                || (b == b'<' && self.numeric_range_len().is_some())
            {
                let w = self.scan_word()?;
                self.push_word(w);
                continue;
            }
            match b {
                b'\n' => {
                    self.pos += 1;
                    self.tokens.push(Token {
                        kind: TokenKind::Newline,
                        heredoc: None,
                    });
                    self.read_heredocs(false)?;
                }
                b'#' if !self.in_cond && !(self.pos > 0 && self.bytes()[self.pos - 1] == b'(') => {
                    // Comment at token boundary.
                    while self.peek() != b'\n' && self.pos < self.src.len() {
                        self.pos += 1;
                    }
                }
                b';' => {
                    self.pos += 1;
                    if self.peek() == b';' {
                        self.pos += 1;
                        if self.peek() == b'&' {
                            self.pos += 1;
                            self.push_op(Op::DSemiAmp);
                        } else {
                            self.push_op(Op::DSemi);
                        }
                    } else if self.peek() == b'&' {
                        self.pos += 1;
                        self.push_op(Op::SemiAmp);
                    } else if self.peek() == b'|' {
                        self.pos += 1;
                        self.push_op(Op::SemiPipe);
                    } else {
                        self.push_op(Op::Semi);
                    }
                }
                b'&' => {
                    self.pos += 1;
                    match self.peek() {
                        b'&' => {
                            self.pos += 1;
                            self.push_op(Op::AndIf);
                        }
                        b'>' => {
                            self.pos += 1;
                            if self.peek() == b'>' {
                                self.pos += 1;
                                self.push_op(Op::Redir(RedirOp::BothAppend));
                            } else {
                                self.push_op(Op::Redir(RedirOp::Both));
                            }
                        }
                        b'|' => {
                            self.pos += 1;
                            self.push_op(Op::AmpPipe);
                        }
                        b'!' => {
                            self.pos += 1;
                            self.push_op(Op::AmpBang);
                        }
                        _ => self.push_op(Op::Amp),
                    }
                }
                b'|' => {
                    self.pos += 1;
                    match self.peek() {
                        b'|' => {
                            self.pos += 1;
                            self.push_op(Op::OrIf);
                        }
                        b'&' => {
                            self.pos += 1;
                            self.push_op(Op::PipeAmp);
                        }
                        _ => self.push_op(Op::Pipe),
                    }
                }
                b'(' => {
                    if self.peek_at(1) == b'#' {
                        let w = self.scan_word()?;
                        self.push_word(w);
                    } else if self.peek_at(1) == b'(' {
                        self.pos += 2;
                        let text = self.scan_arith_body()?;
                        self.tokens.push(Token {
                            kind: TokenKind::Arith(text),
                            heredoc: None,
                        });
                    } else {
                        self.pos += 1;
                        self.push_op(Op::LParen);
                    }
                }
                b')' => {
                    self.pos += 1;
                    self.push_op(Op::RParen);
                }
                b'<' => {
                    self.pos += 1;
                    let op = match self.peek() {
                        b'<' => {
                            self.pos += 1;
                            match self.peek() {
                                b'-' => {
                                    self.pos += 1;
                                    RedirOp::HereDocStrip
                                }
                                b'<' => {
                                    self.pos += 1;
                                    RedirOp::HereString
                                }
                                _ => RedirOp::HereDoc,
                            }
                        }
                        b'>' => {
                            self.pos += 1;
                            RedirOp::ReadWrite
                        }
                        b'&' => {
                            self.pos += 1;
                            RedirOp::DupIn
                        }
                        _ => RedirOp::Read,
                    };
                    let idx = self.tokens.len();
                    self.push_op(Op::Redir(op));
                    if matches!(op, RedirOp::HereDoc | RedirOp::HereDocStrip) {
                        self.awaiting_heredoc = Some((idx, op == RedirOp::HereDocStrip));
                    }
                }
                b'>' => {
                    self.pos += 1;
                    let op = match self.peek() {
                        b'>' => {
                            self.pos += 1;
                            RedirOp::Append
                        }
                        b'|' => {
                            self.pos += 1;
                            RedirOp::Clobber
                        }
                        b'&' => {
                            self.pos += 1;
                            RedirOp::DupOut
                        }
                        _ => RedirOp::Write,
                    };
                    self.push_op(Op::Redir(op));
                }
                b'{' => {
                    if let Some((name, len)) = self.scan_var_fd() {
                        self.pos += len;
                        self.tokens.push(Token {
                            kind: TokenKind::VarFd(name),
                            heredoc: None,
                        });
                    } else {
                        let w = self.scan_word()?;
                        self.push_word(w);
                    }
                }
                b'0'..=b'9' => {
                    // Possible IO number: digits directly followed by < or >.
                    let start = self.pos;
                    let mut p = self.pos;
                    let bs = self.bytes();
                    while p < bs.len() && bs[p].is_ascii_digit() {
                        p += 1;
                    }
                    if p < bs.len() && (bs[p] == b'<' || bs[p] == b'>') {
                        let n: i32 = self.src[start..p].parse().unwrap_or(0);
                        self.pos = p;
                        self.tokens.push(Token {
                            kind: TokenKind::IoNumber(n),
                            heredoc: None,
                        });
                    } else {
                        let w = self.scan_word()?;
                        self.push_word(w);
                    }
                }
                _ => {
                    let w = self.scan_word()?;
                    self.push_word(w);
                }
            }
        }
    }

    fn push_word(&mut self, w: Word) {
        match w.as_literal() {
            Some("[[") => self.in_cond = true,
            Some("]]") => self.in_cond = false,
            _ => {}
        }
        if let Some((idx, strip)) = self.awaiting_heredoc.take() {
            let delim = w.plain_text();
            let quoted = w.is_quoted();
            self.pending_heredocs.push(PendingHereDoc {
                token_idx: idx,
                delim,
                quoted,
                strip,
            });
            self.tokens.push(Token {
                kind: TokenKind::Word(w),
                heredoc: None,
            });
            return;
        }
        self.tokens.push(Token {
            kind: TokenKind::Word(w),
            heredoc: None,
        });
    }

    /// Read here-doc bodies for all pending here-docs. Called after a newline
    /// token has been emitted.
    fn read_heredocs(&mut self, at_eof: bool) -> Result<(), LexError> {
        let pending: Vec<PendingHereDoc> = std::mem::take(&mut self.pending_heredocs);
        for ph in pending {
            let mut body = String::new();
            loop {
                if self.pos >= self.src.len() {
                    if at_eof {
                        break;
                    }
                    // Missing delimiter at EOF: shells accept what they got.
                    break;
                }
                let line_start = self.pos;
                let mut line_end = self.pos;
                while line_end < self.src.len() && self.bytes()[line_end] != b'\n' {
                    line_end += 1;
                }
                let mut line = &self.src[line_start..line_end];
                let had_nl = line_end < self.src.len();
                self.pos = if had_nl { line_end + 1 } else { line_end };
                if ph.strip {
                    line = line.trim_start_matches('\t');
                }
                let is_delim = line == ph.delim;
                if is_delim {
                    if had_nl {
                        // newline already consumed as part of the delimiter line
                    }
                    break;
                }
                // For <<- strip leading tabs of body lines too.
                if ph.strip {
                    body.push_str(line.trim_start_matches('\t'));
                } else {
                    body.push_str(line);
                }
                if had_nl {
                    body.push('\n');
                }
            }
            let id = self.heredocs.len();
            self.heredocs.push(HereDoc {
                body,
                quoted: ph.quoted,
            });
            if let Some(tok) = self.tokens.get_mut(ph.token_idx) {
                tok.heredoc = Some(id);
            }
        }
        Ok(())
    }

    /// Recognize `{ident}` immediately followed by `<` or `>`.
    fn scan_var_fd(&self) -> Option<(String, usize)> {
        let bytes = self.bytes();
        if self.peek() != b'{' {
            return None;
        }
        let mut p = self.pos + 1;
        let start = p;
        while p < bytes.len() && (bytes[p].is_ascii_alphanumeric() || bytes[p] == b'_') {
            p += 1;
        }
        if p == start || p >= bytes.len() || bytes[p] != b'}' {
            return None;
        }
        let name = self.src[start..p].to_string();
        p += 1;
        if p < bytes.len() && (bytes[p] == b'<' || bytes[p] == b'>') {
            Some((name, p - self.pos))
        } else {
            None
        }
    }

    /// Length of a numeric-range glob `<x-y>` at the current position.
    fn numeric_range_len(&self) -> Option<usize> {
        if self.peek() != b'<' {
            return None;
        }
        let bs = self.bytes();
        let mut p = self.pos + 1;
        while p < bs.len() && bs[p].is_ascii_digit() {
            p += 1;
        }
        if p >= bs.len() || bs[p] != b'-' {
            return None;
        }
        p += 1;
        while p < bs.len() && bs[p].is_ascii_digit() {
            p += 1;
        }
        (p < bs.len() && bs[p] == b'>').then_some(p + 1 - self.pos)
    }

    fn scan_word(&mut self) -> Result<Word, LexError> {
        let mut parts: Vec<WordPart> = Vec::new();
        let mut lit = String::new();
        // Parentheses attached to a word (glob qualifiers, extended-glob
        // groups) are part of it; at token start they are shell operators.
        let mut paren_depth = 0i32;

        macro_rules! flush_lit {
            () => {
                if !lit.is_empty() {
                    parts.push(WordPart::Lit(std::mem::take(&mut lit)));
                }
            };
        }

        loop {
            let b = self.peek();
            if b == 0 {
                break;
            }
            if b == b'(' && paren_depth == 0 {
                if ((!lit.is_empty() || !parts.is_empty()) && !lit.ends_with('='))
                    || self.peek_at(1) == b'#'
                {
                    paren_depth = 1;
                    lit.push('(');
                    self.pos += 1;
                    continue;
                }
            } else if b == b'(' && paren_depth > 0 {
                paren_depth += 1;
                lit.push('(');
                self.pos += 1;
                continue;
            } else if b == b')' && paren_depth > 0 {
                paren_depth -= 1;
                lit.push(')');
                self.pos += 1;
                continue;
            }
            if b == b'\n' && paren_depth > 0 {
                return Err(self.err("unmatched ("));
            }
            if (b == b'<' || b == b'>') && self.peek_at(1) == b'(' {
                flush_lit!();
                let dir = if b == b'<' { ProcDir::In } else { ProcDir::Out };
                self.pos += 2;
                let text = self.scan_cmdsub_body()?;
                parts.push(WordPart::ProcSub { text, dir });
                continue;
            }
            if b == b'<' {
                if let Some(len) = self.numeric_range_len() {
                    for _ in 0..len {
                        lit.push(self.peek() as char);
                        self.pos += 1;
                    }
                    continue;
                }
            }
            if !self.fragment
                && paren_depth == 0
                && matches!(
                    b,
                    b' ' | b'\t' | b'\r' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<' | b'>'
                )
            {
                break;
            }
            match b {
                b'\\' => {
                    if self.peek_at(1) == b'\n' {
                        self.pos += 2;
                    } else if self.peek_at(1) == 0 {
                        lit.push('\\');
                        self.pos += 1;
                    } else {
                        // The escaped character is quoted: keep it as a quoted
                        // part so it never undergoes brace/glob expansion.
                        flush_lit!();
                        self.pos += 1;
                        let start = self.pos;
                        self.pos += 1;
                        while self.pos < self.src.len() && !self.src.is_char_boundary(self.pos) {
                            self.pos += 1;
                        }
                        parts.push(WordPart::Sq(self.src[start..self.pos].to_string()));
                    }
                }
                b'\'' => {
                    flush_lit!();
                    self.pos += 1;
                    let start = self.pos;
                    loop {
                        if self.pos >= self.src.len() {
                            return Err(self.err("unmatched '"));
                        }
                        if self.bytes()[self.pos] == b'\'' {
                            break;
                        }
                        self.pos += 1;
                    }
                    parts.push(WordPart::Sq(self.src[start..self.pos].to_string()));
                    self.pos += 1;
                }
                b'"' => {
                    flush_lit!();
                    self.pos += 1;
                    let inner = self.scan_double_quoted()?;
                    parts.push(WordPart::Dq(inner));
                }
                b'$' => {
                    flush_lit!();
                    if let Some(p) = self.scan_dollar(false)? {
                        parts.push(p);
                    } else {
                        lit.push('$');
                        self.pos += 1;
                    }
                }
                b'`' => {
                    flush_lit!();
                    self.pos += 1;
                    let text = self.scan_backtick()?;
                    parts.push(WordPart::CmdSub {
                        text,
                        cache: std::rc::Rc::new(std::cell::OnceCell::new()),
                    });
                }
                _ => {
                    // Copy one UTF-8 char.
                    let start = self.pos;
                    self.pos += 1;
                    while self.pos < self.src.len() && !self.src.is_char_boundary(self.pos) {
                        self.pos += 1;
                    }
                    lit.push_str(&self.src[start..self.pos]);
                }
            }
        }
        if paren_depth > 0 {
            return Err(self.err("unmatched ("));
        }
        flush_lit!();
        Ok(Word::new(parts))
    }

    fn scan_double_quoted(&mut self) -> Result<Vec<WordPart>, LexError> {
        let mut parts: Vec<WordPart> = Vec::new();
        let mut lit = String::new();
        macro_rules! flush_lit {
            () => {
                if !lit.is_empty() {
                    parts.push(WordPart::Lit(std::mem::take(&mut lit)));
                }
            };
        }
        loop {
            let b = self.peek();
            if b == 0 {
                return Err(self.err("unmatched \""));
            }
            match b {
                b'"' => {
                    self.pos += 1;
                    flush_lit!();
                    return Ok(parts);
                }
                b'\\' => {
                    let n = self.peek_at(1);
                    match n {
                        b'$' | b'`' | b'"' | b'\\' => {
                            self.pos += 2;
                            lit.push(n as char);
                        }
                        b'\n' => {
                            self.pos += 2;
                        }
                        _ => {
                            lit.push('\\');
                            self.pos += 1;
                        }
                    }
                }
                b'$' => {
                    flush_lit!();
                    if let Some(p) = self.scan_dollar(true)? {
                        parts.push(p);
                    } else {
                        lit.push('$');
                        self.pos += 1;
                    }
                }
                b'`' => {
                    flush_lit!();
                    self.pos += 1;
                    let text = self.scan_backtick()?;
                    parts.push(WordPart::CmdSub {
                        text,
                        cache: std::rc::Rc::new(std::cell::OnceCell::new()),
                    });
                }
                _ => {
                    let start = self.pos;
                    self.pos += 1;
                    while self.pos < self.src.len() && !self.src.is_char_boundary(self.pos) {
                        self.pos += 1;
                    }
                    lit.push_str(&self.src[start..self.pos]);
                }
            }
        }
    }

    fn scan_backtick(&mut self) -> Result<String, LexError> {
        let mut out = String::new();
        loop {
            let b = self.peek();
            if b == 0 {
                return Err(self.err("unmatched `"));
            }
            self.pos += 1;
            match b {
                b'`' => return Ok(out),
                b'\\' => {
                    let n = self.peek();
                    match n {
                        b'`' | b'\\' | b'$' => {
                            self.pos += 1;
                            out.push(n as char);
                        }
                        _ => out.push('\\'),
                    }
                }
                _ => {
                    let start = self.pos - 1;
                    while self.pos < self.src.len() && !self.src.is_char_boundary(self.pos) {
                        self.pos += 1;
                    }
                    out.push_str(&self.src[start..self.pos]);
                }
            }
        }
    }

    /// Scan a `$` construct. `self.pos` is at `$`. Returns None when the `$`
    /// is literal (nothing recognizable follows).
    fn scan_dollar(&mut self, in_dq: bool) -> Result<Option<WordPart>, LexError> {
        debug_assert_eq!(self.peek(), b'$');
        let start = self.pos;
        match self.peek_at(1) {
            b'\'' if !in_dq => {
                self.pos += 2;
                let s = self.scan_ansi_c()?;
                Ok(Some(WordPart::AnsiC(s)))
            }
            b'(' => {
                if self.peek_at(2) == b'(' {
                    self.pos += 3;
                    let text = self.scan_arith_body()?;
                    Ok(Some(WordPart::Arith {
                        text,
                        cache: std::rc::Rc::new(std::cell::OnceCell::new()),
                    }))
                } else {
                    self.pos += 2;
                    let text = self.scan_cmdsub_body()?;
                    Ok(Some(WordPart::CmdSub {
                        text,
                        cache: std::rc::Rc::new(std::cell::OnceCell::new()),
                    }))
                }
            }
            b'{' => {
                self.pos += 2;
                let raw = self.scan_braced_body()?;
                let param = parse_braced_param(&raw).map_err(|m| LexError {
                    msg: m,
                    offset: start,
                })?;
                Ok(Some(WordPart::Param(param)))
            }
            b'0'..=b'9' => {
                self.pos += 2;
                let name = (self.src.as_bytes()[start + 1] as char).to_string();
                let subscript = self.scan_bare_subscript()?;
                let mut param = ParamExp {
                    flags: String::new(),
                    name,
                    subscript,
                    op: ParamOp::None,
                    nested: None,
                    post_op: None,
                };
                self.scan_bare_modifiers(&mut param)?;
                Ok(Some(WordPart::Param(param)))
            }
            b'#' if self.peek_at(2).is_ascii_alphabetic() || self.peek_at(2) == b'_' => {
                // zsh short form: $#name is ${#name}.
                self.pos += 2;
                let name_start = self.pos;
                while self.peek().is_ascii_alphanumeric() || self.peek() == b'_' {
                    self.pos += 1;
                }
                let name = self.src[name_start..self.pos].to_string();
                let subscript = self.scan_bare_subscript()?;
                let mut param = ParamExp {
                    flags: String::new(),
                    name,
                    subscript,
                    op: ParamOp::Length,
                    nested: None,
                    post_op: None,
                };
                self.scan_bare_modifiers(&mut param)?;
                Ok(Some(WordPart::Param(param)))
            }
            b'+' => {
                // zsh's unbraced is-set test `$+name` (P1.14). It only kicks
                // in when the `+` is followed by an identifier character
                // ([A-Za-z0-9_]); otherwise `$+` is emitted literally, which
                // mirrors zsh's paramsubst (it checks
                // itype_end(s+1, IIDENT, 0) != s+1 before setting chkset).
                let c = self.peek_at(2);
                if c.is_ascii_alphanumeric() || c == b'_' {
                    self.pos += 2;
                    let bs = self.bytes();
                    let name_start = self.pos;
                    if bs[self.pos].is_ascii_digit() {
                        // All-digit name: zsh parses it as a positional
                        // parameter with zstrtol, consuming every digit
                        // (`$+00` is positional 0, `$+1x` is positional 1 + "x").
                        while self.pos < bs.len() && bs[self.pos].is_ascii_digit() {
                            self.pos += 1;
                        }
                    } else {
                        while self.pos < bs.len()
                            && (bs[self.pos].is_ascii_alphanumeric() || bs[self.pos] == b'_')
                        {
                            self.pos += 1;
                        }
                    }
                    let name = self.src[name_start..self.pos].to_string();
                    let subscript = self.scan_bare_subscript()?;
                    let mut param = ParamExp {
                        flags: String::new(),
                        name,
                        subscript,
                        op: ParamOp::IsSet,
                        nested: None,
                        post_op: None,
                    };
                    self.scan_bare_modifiers(&mut param)?;
                    Ok(Some(WordPart::Param(param)))
                } else {
                    // `$+` not followed by a name: leave the `$` literal and
                    // let the scanner treat `+...` as ordinary text.
                    Ok(None)
                }
            }
            _ => {
                // $name, with zsh's inline ^ (force array) and = (split) flags.
                let bs = self.bytes();
                let mut flags = String::new();
                let mut p = self.pos + 1;
                while p < bs.len() && (bs[p] == b'^' || bs[p] == b'=') {
                    flags.push(bs[p] as char);
                    p += 1;
                }
                let name_start = p;
                if p < bs.len() && (bs[p].is_ascii_alphabetic() || bs[p] == b'_') {
                    p += 1;
                    while p < bs.len() && (bs[p].is_ascii_alphanumeric() || bs[p] == b'_') {
                        p += 1;
                    }
                } else if p < bs.len() && is_special_param(bs[p]) {
                    p += 1;
                } else {
                    return Ok(None);
                }
                let name = self.src[name_start..p].to_string();
                self.pos = p;
                let subscript = self.scan_bare_subscript()?;
                let mut param = ParamExp {
                    flags,
                    name,
                    subscript,
                    op: ParamOp::None,
                    nested: None,
                    post_op: None,
                };
                self.scan_bare_modifiers(&mut param)?;
                Ok(Some(WordPart::Param(param)))
            }
        }
    }

    /// After a bare `$name`, zsh accepts a `[subscript]` directly.
    fn scan_bare_subscript(&mut self) -> Result<Option<Box<Word>>, LexError> {
        if self.peek() != b'[' {
            return Ok(None);
        }
        let start = self.pos + 1;
        let mut depth = 0usize;
        let mut p = self.pos;
        let bs = self.bytes();
        while p < bs.len() {
            match bs[p] {
                b'[' => depth += 1,
                b']' => {
                    depth -= 1;
                    if depth == 0 {
                        let inner = self.src[start..p].to_string();
                        self.pos = p + 1;
                        let w = lex_fragment(inner.trim()).map_err(|e| LexError {
                            msg: e.msg,
                            offset: start,
                        })?;
                        return Ok(Some(Box::new(w)));
                    }
                }
                b'\\' => p += 1,
                _ => {}
            }
            p += 1;
        }
        Err(self.err("unmatched ["))
    }

    /// Parse `:modifier` chains after a bare parameter (`$x:h:t`, `$x:s/a/b/`).
    fn scan_bare_modifiers(&mut self, param: &mut ParamExp) -> Result<(), LexError> {
        let (flags, replace, used) =
            parse_modifier_chain(&self.src[self.pos..]).map_err(|msg| LexError {
                msg,
                offset: self.pos,
            })?;
        if used > 0 {
            param.flags.push_str(&flags);
            if let Some(op) = replace {
                if matches!(param.op, ParamOp::IsSet) {
                    // `$+name:s/x/y/`: keep the is-set op and apply the
                    // replacement to its 1/0 result (post_op).
                    param.post_op = Some(Box::new(op));
                } else {
                    param.op = op;
                }
            }
            self.pos += used;
        }
        Ok(())
    }

    fn scan_ansi_c(&mut self) -> Result<String, LexError> {
        let mut out = String::new();
        loop {
            let b = self.peek();
            if b == 0 {
                return Err(self.err("unmatched $'"));
            }
            self.pos += 1;
            if b == b'\'' {
                return Ok(out);
            }
            if b != b'\\' {
                let start = self.pos - 1;
                while self.pos < self.src.len() && !self.src.is_char_boundary(self.pos) {
                    self.pos += 1;
                }
                out.push_str(&self.src[start..self.pos]);
                continue;
            }
            let e = self.bump();
            match e {
                b'n' => out.push('\n'),
                b't' => out.push('\t'),
                b'r' => out.push('\r'),
                b'a' => out.push('\x07'),
                b'b' => out.push('\x08'),
                b'f' => out.push('\x0c'),
                b'v' => out.push('\x0b'),
                b'e' | b'E' => out.push('\x1b'),
                b'\\' => out.push('\\'),
                b'\'' => out.push('\''),
                b'"' => out.push('"'),
                b'`' => out.push('`'),
                b'$' => out.push('$'),
                b'\n' => {}
                b'x' => {
                    let mut v = 0u32;
                    let mut n = 0;
                    while n < 2 {
                        let c = self.peek();
                        if let Some(d) = (c as char).to_digit(16) {
                            self.pos += 1;
                            v = v * 16 + d;
                            n += 1;
                        } else {
                            break;
                        }
                    }
                    out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                }
                b'u' => {
                    let mut v = 0u32;
                    let mut n = 0;
                    while n < 4 {
                        let c = self.peek();
                        if let Some(d) = (c as char).to_digit(16) {
                            self.pos += 1;
                            v = v * 16 + d;
                            n += 1;
                        } else {
                            break;
                        }
                    }
                    out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                }
                b'U' => {
                    let mut v = 0u32;
                    let mut n = 0;
                    while n < 8 {
                        let c = self.peek();
                        if let Some(d) = (c as char).to_digit(16) {
                            self.pos += 1;
                            v = v * 16 + d;
                            n += 1;
                        } else {
                            break;
                        }
                    }
                    out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                }
                b'0'..=b'7' => {
                    let mut v = (e - b'0') as u32;
                    let mut n = 1;
                    while n < 3 {
                        let c = self.peek();
                        if (b'0'..=b'7').contains(&c) {
                            self.pos += 1;
                            v = v * 8 + (c - b'0') as u32;
                            n += 1;
                        } else {
                            break;
                        }
                    }
                    out.push(char::from_u32(v).unwrap_or('\u{fffd}'));
                }
                other => {
                    out.push('\\');
                    out.push(other as char);
                }
            }
        }
    }

    /// After `$((`, scan to the matching `))`, returning the expression text.
    fn scan_arith_body(&mut self) -> Result<String, LexError> {
        let start = self.pos;
        let mut depth = 0usize;
        loop {
            let b = self.peek();
            if b == 0 {
                return Err(self.err("unmatched $(( "));
            }
            match b {
                b'(' => {
                    depth += 1;
                    self.pos += 1;
                }
                b')' => {
                    if depth == 0 {
                        if self.peek_at(1) == b')' {
                            let text = self.src[start..self.pos].to_string();
                            self.pos += 2;
                            return Ok(text);
                        }
                        self.pos += 1;
                    } else {
                        depth -= 1;
                        self.pos += 1;
                    }
                }
                b'\'' => {
                    self.pos += 1;
                    while self.peek() != b'\'' && self.peek() != 0 {
                        self.pos += 1;
                    }
                    if self.peek() == b'\'' {
                        self.pos += 1;
                    }
                }
                b'"' => {
                    self.pos += 1;
                    let _ = self.scan_double_quoted()?;
                }
                b'\\' => {
                    self.pos += 2;
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
    }

    /// After `$(`, scan to the matching `)`.
    fn scan_cmdsub_body(&mut self) -> Result<String, LexError> {
        let start = self.pos;
        let mut depth = 0usize;
        // `$((` is arithmetic: heredoc syntax does not apply there.
        let arithmetic = self.src[self.pos..].starts_with("((");
        let mut pending: Vec<(String, bool)> = Vec::new();
        loop {
            let b = self.peek();
            if b == 0 {
                return Err(self.err("unmatched $("));
            }
            match b {
                b'(' => {
                    depth += 1;
                    self.pos += 1;
                }
                b')' => {
                    if depth == 0 {
                        let text = self.src[start..self.pos].to_string();
                        self.pos += 1;
                        return Ok(text);
                    }
                    depth -= 1;
                    self.pos += 1;
                }
                b'\'' => {
                    self.pos += 1;
                    while self.peek() != b'\'' && self.peek() != 0 {
                        self.pos += 1;
                    }
                    if self.peek() == b'\'' {
                        self.pos += 1;
                    }
                }
                b'"' => {
                    self.pos += 1;
                    let _ = self.scan_double_quoted()?;
                }
                b'`' => {
                    self.pos += 1;
                    let _ = self.scan_backtick()?;
                }
                b'\\' => {
                    self.pos += 2;
                }
                b'\n' => {
                    self.pos += 1;
                    if !pending.is_empty() {
                        for (delim, strip) in std::mem::take(&mut pending) {
                            self.skip_heredoc_body(&delim, strip);
                        }
                    }
                }
                b'<' if !arithmetic
                    && self.peek_at(1) == b'<'
                    && self.peek_at(2) != b'<'
                    && (self.pos == 0 || self.bytes()[self.pos - 1] != b'<') =>
                {
                    // A here-document: its body may contain `)`.
                    self.pos += 2;
                    let strip = self.peek() == b'-';
                    if strip {
                        self.pos += 1;
                    }
                    while matches!(self.peek(), b' ' | b'\t') {
                        self.pos += 1;
                    }
                    let mut delim = String::new();
                    loop {
                        match self.peek() {
                            b'\'' => {
                                self.pos += 1;
                                while self.peek() != b'\'' && self.peek() != 0 {
                                    if let Some(c) = self.next_char() {
                                        delim.push(c);
                                    }
                                }
                                if self.peek() == b'\'' {
                                    self.pos += 1;
                                }
                            }
                            b'"' => {
                                self.pos += 1;
                                while self.peek() != b'"' && self.peek() != 0 {
                                    if self.peek() == b'\\' {
                                        self.pos += 1;
                                    }
                                    if let Some(c) = self.next_char() {
                                        delim.push(c);
                                    }
                                }
                                if self.peek() == b'"' {
                                    self.pos += 1;
                                }
                            }
                            b'\\' => {
                                self.pos += 1;
                                if let Some(c) = self.next_char() {
                                    delim.push(c);
                                }
                            }
                            b' ' | b'\t' | b'\n' | b';' | b'&' | b'|' | b'(' | b')' | b'<'
                            | b'>' | 0 => break,
                            _ => {
                                if let Some(c) = self.next_char() {
                                    delim.push(c);
                                }
                            }
                        }
                    }
                    pending.push((delim, strip));
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
    }

    /// Skip a here-document body up to its delimiter line.
    fn skip_heredoc_body(&mut self, delim: &str, strip_tabs: bool) {
        loop {
            if self.pos >= self.src.len() {
                return;
            }
            let line_start = self.pos;
            let mut end = line_start;
            while end < self.src.len() && self.bytes()[end] != b'\n' {
                end += 1;
            }
            let raw = &self.src[line_start..end];
            let line = if strip_tabs {
                raw.trim_start_matches('\t')
            } else {
                raw
            };
            let had_newline = end < self.src.len();
            self.pos = if had_newline { end + 1 } else { end };
            if line == delim || !had_newline {
                return;
            }
        }
    }

    /// After `${`, scan to the matching `}`, honoring nesting and quotes.
    fn scan_braced_body(&mut self) -> Result<String, LexError> {
        let start = self.pos;
        let mut depth = 0usize;
        loop {
            let b = self.peek();
            if b == 0 {
                return Err(self.err("unmatched ${"));
            }
            match b {
                b'{' if self.pos > start => {
                    // Only `${` nests.
                    if self.pos > 0 && self.bytes()[self.pos - 1] == b'$' {
                        depth += 1;
                    }
                    self.pos += 1;
                }
                b'}' => {
                    if depth == 0 {
                        let text = self.src[start..self.pos].to_string();
                        self.pos += 1;
                        return Ok(text);
                    }
                    depth -= 1;
                    self.pos += 1;
                }
                b'\'' => {
                    self.pos += 1;
                    while self.peek() != b'\'' && self.peek() != 0 {
                        self.pos += 1;
                    }
                    if self.peek() == b'\'' {
                        self.pos += 1;
                    }
                }
                b'"' => {
                    self.pos += 1;
                    let _ = self.scan_double_quoted()?;
                }
                b'`' => {
                    self.pos += 1;
                    let _ = self.scan_backtick()?;
                }
                b'\\' => {
                    self.pos += 2;
                }
                b'$' if self.peek_at(1) == b'(' => {
                    self.pos += 2;
                    if self.peek() == b'(' {
                        self.pos += 1;
                        let _ = self.scan_arith_body()?;
                    } else {
                        let _ = self.scan_cmdsub_body()?;
                    }
                }
                _ => {
                    self.pos += 1;
                }
            }
        }
    }
}

/// Lex a here-document body: quotes are literal, but `$...` and backticks are
/// expanded unless the delimiter was quoted.
pub fn lex_heredoc_body(src: &str) -> Word {
    let mut lx = Lexer {
        src,
        pos: 0,
        tokens: Vec::new(),
        heredocs: Vec::new(),
        pending_heredocs: Vec::new(),
        awaiting_heredoc: None,
        fragment: false,
        in_cond: false,
    };
    let mut parts: Vec<WordPart> = Vec::new();
    let mut lit = String::new();
    macro_rules! flush {
        () => {
            if !lit.is_empty() {
                parts.push(WordPart::Lit(std::mem::take(&mut lit)));
            }
        };
    }
    while lx.pos < src.len() {
        let b = lx.peek();
        match b {
            b'\\' => {
                let n = lx.peek_at(1);
                match n {
                    b'$' | b'`' | b'\\' => {
                        lx.pos += 2;
                        lit.push(n as char);
                    }
                    b'\n' => {
                        lx.pos += 2;
                    }
                    _ => {
                        lit.push('\\');
                        lx.pos += 1;
                    }
                }
            }
            b'$' => {
                flush!();
                match lx.scan_dollar(true) {
                    Ok(Some(p)) => parts.push(p),
                    _ => {
                        // Not an expansion (e.g. a bare `$` or `$+?`): keep
                        // the `$` literal and advance, or we would loop here
                        // forever (scan_dollar does not move pos on None).
                        lit.push('$');
                        lx.pos += 1;
                    }
                }
            }
            b'`' => {
                flush!();
                lx.pos += 1;
                match lx.scan_backtick() {
                    Ok(text) => parts.push(WordPart::CmdSub {
                        text,
                        cache: std::rc::Rc::new(std::cell::OnceCell::new()),
                    }),
                    Err(_) => lit.push('`'),
                }
            }
            _ => {
                let start = lx.pos;
                lx.pos += 1;
                while lx.pos < src.len() && !src.is_char_boundary(lx.pos) {
                    lx.pos += 1;
                }
                lit.push_str(&src[start..lx.pos]);
            }
        }
    }
    flush!();
    Word::new(parts)
}

/// Lex arithmetic text: like a here-doc body, it expands `$...` and backticks
/// but every operator character is literal.
pub fn lex_arith_text(src: &str) -> Word {
    let mut lx = Lexer {
        src,
        pos: 0,
        tokens: Vec::new(),
        heredocs: Vec::new(),
        pending_heredocs: Vec::new(),
        awaiting_heredoc: None,
        fragment: false,
        in_cond: false,
    };
    let mut parts: Vec<WordPart> = Vec::new();
    let mut lit = String::new();
    macro_rules! flush {
        () => {
            if !lit.is_empty() {
                parts.push(WordPart::Lit(std::mem::take(&mut lit)));
            }
        };
    }
    while lx.pos < src.len() {
        let b = lx.peek();
        match b {
            b'$' => {
                flush!();
                match lx.scan_dollar(true) {
                    Ok(Some(p)) => parts.push(p),
                    _ => {
                        // Not an expansion (e.g. a bare `$` or `$+?`): keep
                        // the `$` literal and advance, or we would loop here
                        // forever (scan_dollar does not move pos on None).
                        lit.push('$');
                        lx.pos += 1;
                    }
                }
            }
            b'`' => {
                flush!();
                lx.pos += 1;
                match lx.scan_backtick() {
                    Ok(text) => parts.push(WordPart::CmdSub {
                        text,
                        cache: std::rc::Rc::new(std::cell::OnceCell::new()),
                    }),
                    Err(_) => lit.push('`'),
                }
            }
            b'\\' => {
                lx.pos += 1;
                if let Some(n) = lx.next_char() {
                    lit.push(n);
                }
            }
            _ => {
                let start = lx.pos;
                lx.pos += 1;
                while lx.pos < src.len() && !src.is_char_boundary(lx.pos) {
                    lx.pos += 1;
                }
                lit.push_str(&src[start..lx.pos]);
            }
        }
    }
    flush!();
    Word::new(parts)
}

impl<'a> Lexer<'a> {
    fn next_char(&mut self) -> Option<char> {
        let c = self.src[self.pos..].chars().next()?;
        self.pos += c.len_utf8();
        Some(c)
    }
}

fn is_special_param(b: u8) -> bool {
    matches!(
        b,
        b'@' | b'*' | b'#' | b'?' | b'$' | b'!' | b'-' | b'_' | b'0'..=b'9'
    )
}

/// Lex a fragment (used for subscripts and pattern words inside `${...}`).
pub fn lex_fragment(src: &str) -> Result<Word, LexError> {
    let mut lx = Lexer {
        src,
        pos: 0,
        tokens: Vec::new(),
        heredocs: Vec::new(),
        pending_heredocs: Vec::new(),
        awaiting_heredoc: None,
        fragment: true,
        in_cond: false,
    };
    let w = lx.scan_word()?;
    Ok(w)
}

/// Parse the contents of `${...}` (without the braces).
fn parse_braced_param(raw: &str) -> Result<ParamExp, String> {
    let mut flags = String::new();
    let mut rest = raw;
    if rest.starts_with('(') {
        // Find matching ')'.
        let mut depth = 0;
        let mut end = None;
        for (i, c) in rest.char_indices() {
            match c {
                '(' => depth += 1,
                ')' => {
                    depth -= 1;
                    if depth == 0 {
                        end = Some(i);
                        break;
                    }
                }
                _ => {}
            }
        }
        let end = end.ok_or_else(|| "unmatched ( in parameter expansion".to_string())?;
        flags = rest[1..end].to_string();
        rest = &rest[end + 1..];
    }
    if rest.is_empty() {
        return Err("bad substitution".into());
    }
    let mut nested: Option<Box<Word>> = None;
    // ${+name}
    if let Some(rest2) = rest.strip_prefix('+') {
        // zsh: only identifier or all-digit names are valid after `${+`;
        // `${+*}`, `${+?}`, `${+}`, `${+1x}` &co are bad substitution.
        let b2 = rest2.as_bytes();
        let mut ne = 0usize;
        if b2
            .first()
            .is_some_and(|c| c.is_ascii_alphabetic() || *c == b'_')
        {
            while ne < b2.len() && (b2[ne].is_ascii_alphanumeric() || b2[ne] == b'_') {
                ne += 1;
            }
        } else if b2.first().is_some_and(|c| c.is_ascii_digit()) {
            while ne < b2.len() && b2[ne].is_ascii_digit() {
                ne += 1;
            }
            // A digit name must be followed by `[`, `:` or the end of the
            // body; `${+1x}` is bad substitution (zsh).
            if ne < b2.len() && b2[ne] != b'[' && b2[ne] != b':' {
                return Err("bad substitution".into());
            }
        } else {
            return Err("bad substitution".into());
        }
        let name = rest2[..ne].to_string();
        let mut tail = &rest2[ne..];
        // Optional subscript (same depth-aware scan as the general path).
        let mut subscript = None;
        if tail.starts_with('[') {
            let mut depth = 0;
            let mut end = None;
            for (i, c) in tail.char_indices() {
                match c {
                    '[' => depth += 1,
                    ']' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let end = end.ok_or_else(|| "unmatched [ in parameter expansion".to_string())?;
            let inner = &tail[1..end];
            let w = lex_fragment(inner.trim()).map_err(|e| e.msg)?;
            subscript = Some(Box::new(w));
            tail = &tail[end + 1..];
        }
        // Trailing modifier chain. Strict: an unknown modifier character or
        // a trailing ':' is zsh's "unrecognized modifier" (rc=1), unlike the
        // lenient unbraced form which leaves them literal.
        let mut post_op = None;
        if !tail.is_empty() {
            let (mod_flags, replace, used) = parse_modifier_chain(tail)?;
            let leftover = &tail[used..];
            if !leftover.is_empty() {
                let ch = leftover
                    .strip_prefix(':')
                    .unwrap_or(leftover)
                    .chars()
                    .next();
                return Err(match ch {
                    Some(c) => format!("unrecognized modifier `{c}'"),
                    None => "unrecognized modifier".into(),
                });
            }
            flags.push_str(&mod_flags);
            post_op = replace.map(Box::new);
        }
        return Ok(ParamExp {
            flags,
            name,
            subscript,
            op: ParamOp::IsSet,
            nested: None,
            post_op,
        });
    }
    // ${#name} length (but ${#} is $#).
    if rest.starts_with('#') && rest.len() > 1 {
        let body = &rest[1..];
        if body.starts_with("${")
            || (body.starts_with(':')
                && matches!(body.as_bytes().get(1), Some(b'-' | b'=' | b'+' | b'?')))
        {
            // Length of a nested expansion, with any trailing operators.
            let inner = parse_braced_param(body)?;
            let word = Word::new(vec![WordPart::Param(inner)]);
            return Ok(ParamExp {
                flags,
                name: String::new(),
                subscript: None,
                op: ParamOp::Length,
                nested: Some(Box::new(word)),
                post_op: None,
            });
        }
        let (name, subscript) = split_subscript(body)?;
        return Ok(ParamExp {
            flags,
            name,
            subscript,
            op: ParamOp::Length,
            nested: None,
            post_op: None,
        });
    }
    // Leading ^ / = flags in zsh (${^array}, ${=spec}).
    while let Some(c) = rest.chars().next() {
        if c == '^' || c == '=' {
            flags.push(c);
            rest = &rest[1..];
        } else {
            break;
        }
    }
    // Nested expansion body: ${(flags)${inner}...} or ${(flags)$(cmd)...}.
    let mut name = String::new();
    let mut subscript = None;
    if rest.starts_with("${") || rest.starts_with("$(") {
        let end = if rest.starts_with("${") {
            nested_param_end(rest)
        } else {
            nested_cmdsub_end(rest)
        }
        .ok_or_else(|| "bad substitution".to_string())?;
        nested = Some(Box::new(frag_word(&rest[..=end])?));
        rest = &rest[end + 1..];
    } else if rest.starts_with(':')
        && matches!(rest.as_bytes().get(1), Some(b'-' | b'=' | b'+' | b'?'))
    {
        // ${:-word} and friends: the parameter name is empty.
    } else {
        // Name: identifier, digits, or special char.
        let name_end: usize = {
            let bs = rest.as_bytes();
            if bs.is_empty() {
                return Err("bad substitution".into());
            }
            if bs[0].is_ascii_alphabetic() || bs[0] == b'_' {
                let mut e = 1;
                while e < bs.len() && (bs[e].is_ascii_alphanumeric() || bs[e] == b'_') {
                    e += 1;
                }
                e
            } else if is_special_param(bs[0]) {
                1
            } else {
                return Err("bad substitution".into());
            }
        };
        name = rest[..name_end].to_string();
        rest = &rest[name_end..];

        // Optional subscript.
        if rest.starts_with('[') {
            let mut depth = 0;
            let mut end = None;
            for (i, c) in rest.char_indices() {
                match c {
                    '[' => depth += 1,
                    ']' => {
                        depth -= 1;
                        if depth == 0 {
                            end = Some(i);
                            break;
                        }
                    }
                    _ => {}
                }
            }
            let end = end.ok_or_else(|| "unmatched [ in parameter expansion".to_string())?;
            let inner = &rest[1..end];
            let w = lex_fragment(inner.trim()).map_err(|e| e.msg)?;
            subscript = Some(Box::new(w));
            rest = &rest[end + 1..];
        }
    }

    if rest.is_empty() {
        return Ok(ParamExp {
            flags,
            name,
            subscript,
            op: ParamOp::None,
            nested,
            post_op: None,
        });
    }

    if let Some(stripped) = rest.strip_prefix(":#") {
        return Ok(ParamExp {
            flags,
            name,
            subscript,
            op: ParamOp::Filter {
                pattern: frag_word(stripped)?,
            },
            nested,
            post_op: None,
        });
    }

    let op = if let Some(stripped) = rest.strip_prefix(":-") {
        ParamOp::Default {
            colon: true,
            word: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix(":=") {
        ParamOp::Assign {
            colon: true,
            word: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix(":?") {
        ParamOp::Error {
            colon: true,
            word: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix(":+") {
        ParamOp::Alt {
            colon: true,
            word: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix("-") {
        ParamOp::Default {
            colon: false,
            word: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix("=") {
        ParamOp::Assign {
            colon: false,
            word: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix("?") {
        ParamOp::Error {
            colon: false,
            word: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix("+") {
        ParamOp::Alt {
            colon: false,
            word: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix("##") {
        ParamOp::Trim {
            side: TrimSide::Head,
            longest: true,
            pattern: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix('#') {
        ParamOp::Trim {
            side: TrimSide::Head,
            longest: false,
            pattern: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix("%%") {
        ParamOp::Trim {
            side: TrimSide::Tail,
            longest: true,
            pattern: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix('%') {
        ParamOp::Trim {
            side: TrimSide::Tail,
            longest: false,
            pattern: frag_word(stripped)?,
        }
    } else if let Some(stripped) = rest.strip_prefix("//") {
        let (anchor, stripped) = strip_replace_anchor(stripped);
        let (pat, repl) = split_replace(stripped);
        ParamOp::Replace {
            all: true,
            anchor,
            pattern: frag_word(pat)?,
            repl: frag_word(repl)?,
        }
    } else if let Some(stripped) = rest.strip_prefix('/') {
        let (anchor, stripped) = strip_replace_anchor(stripped);
        let (pat, repl) = split_replace(stripped);
        ParamOp::Replace {
            all: false,
            anchor,
            pattern: frag_word(pat)?,
            repl: frag_word(repl)?,
        }
    } else if let Some(stripped) = rest.strip_prefix(':') {
        // History modifiers (`:h`, `:t`, `:s/x/y/`, ...) or substring.
        let (mod_flags, replace, used) = parse_modifier_chain(rest)?;
        if used > 0 {
            let mut all_flags = flags;
            all_flags.push_str(&mod_flags);
            return Ok(ParamExp {
                flags: all_flags,
                name,
                subscript,
                op: replace.unwrap_or(ParamOp::None),
                nested,
                post_op: None,
            });
        }
        // ${x:offset} or ${x:offset:length}
        let (off, len) = split_substr(stripped);
        ParamOp::Substr {
            offset: frag_word(off.trim_start())?,
            length: if len.trim().is_empty() {
                None
            } else {
                Some(frag_word(len.trim_start())?)
            },
        }
    } else {
        return Err(format!("bad substitution: ${{{raw}}}"));
    };
    Ok(ParamExp {
        flags,
        name,
        subscript,
        op,
        nested,
        post_op: None,
    })
}

/// End index (inclusive) of the `${...}` expansion starting at `s[0..]`.
fn nested_param_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if !s.starts_with("${") {
        return None;
    }
    let mut depth = 0i32;
    let mut i = 0;
    while i < bytes.len() {
        match bytes[i] {
            b'\\' => i += 1,
            b'{' => depth += 1,
            b'}' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
        i += 1;
    }
    None
}

/// End index (inclusive) of the `$(...)` substitution starting at `s[0..]`.
fn nested_cmdsub_end(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if !s.starts_with("$(") {
        return None;
    }
    let mut depth = 0i32;
    let mut quote: Option<u8> = None;
    let mut i = 0;
    while i < bytes.len() {
        let b = bytes[i];
        if b == b'\\' && quote != Some(b'\'') {
            i += 2;
            continue;
        }
        match quote {
            Some(q) => {
                if b == q {
                    quote = None;
                }
            }
            None => match b {
                b'\'' | b'"' | b'`' => quote = Some(b),
                b'(' => depth += 1,
                b')' => {
                    depth -= 1;
                    if depth == 0 {
                        return Some(i);
                    }
                }
                _ => {}
            },
        }
        i += 1;
    }
    None
}

fn split_subscript(s: &str) -> Result<(String, Option<Box<Word>>), String> {
    if let Some(bracket) = s.find('[') {
        let name = s[..bracket].to_string();
        let rest = &s[bracket..];
        if rest.ends_with(']') {
            let inner = &rest[1..rest.len() - 1];
            let w = lex_fragment(inner.trim()).map_err(|e| e.msg)?;
            return Ok((name, Some(Box::new(w))));
        }
    }
    Ok((s.to_string(), None))
}

fn frag_word(s: &str) -> Result<Word, String> {
    if s.is_empty() {
        return Ok(Word::new(Vec::new()));
    }
    lex_fragment(s).map_err(|e| e.msg)
}

fn split_replace(s: &str) -> (&str, &str) {
    // Split at first unescaped '/'.
    let bs = s.as_bytes();
    let mut i = 0;
    while i < bs.len() {
        if bs[i] == b'\\' {
            i += 2;
            continue;
        }
        if bs[i] == b'/' {
            return (&s[..i], &s[i + 1..]);
        }
        i += 1;
    }
    (s, "")
}

/// `${x/#pat/repl}` and `${x/%pat/repl}` anchor the match.
fn strip_replace_anchor(s: &str) -> (Option<TrimSide>, &str) {
    if let Some(rest) = s.strip_prefix('#') {
        (Some(TrimSide::Head), rest)
    } else if let Some(rest) = s.strip_prefix('%') {
        (Some(TrimSide::Tail), rest)
    } else {
        (None, s)
    }
}

/// Parse a chain of history modifiers (`:h:t`, `:gs/x/y/`, ...).
/// Returns the equivalent flags, a replacement op if one was given, and the
/// number of bytes consumed.
fn parse_modifier_chain(s: &str) -> Result<(String, Option<ParamOp>, usize), String> {
    let mut flags = String::new();
    let mut replace = None;
    let mut used = 0usize;
    let bs = s.as_bytes();
    while bs.get(used) == Some(&b':') {
        let at = used + 1;
        match bs.get(at) {
            Some(b'h') => flags.push('H'),
            Some(b't') => flags.push('T'),
            Some(b'r') => flags.push('R'),
            Some(b'e') => flags.push('E'),
            Some(b'l') => flags.push('L'),
            Some(b'u') => flags.push('U'),
            Some(b'q') => flags.push('q'),
            Some(b's') => {
                let (pat, repl, len) = split_modifier_replace(&s[at + 1..])?;
                replace = Some(ParamOp::Replace {
                    all: false,
                    anchor: None,
                    pattern: frag_word(pat)?,
                    repl: frag_word(repl)?,
                });
                used = at + 1 + len;
                continue;
            }
            Some(b'g') if bs.get(at + 1) == Some(&b's') => {
                let (pat, repl, len) = split_modifier_replace(&s[at + 2..])?;
                replace = Some(ParamOp::Replace {
                    all: true,
                    anchor: None,
                    pattern: frag_word(pat)?,
                    repl: frag_word(repl)?,
                });
                used = at + 2 + len;
                continue;
            }
            _ => break,
        }
        used = at + 1;
    }
    Ok((flags, replace, used))
}

/// `s/delim/pattern/delim/replacement/delim` (leading `s` already consumed).
/// Returns the pattern, replacement, and bytes consumed including the `s`.
fn split_modifier_replace(s: &str) -> Result<(&str, &str, usize), String> {
    let bs = s.as_bytes();
    let delim = *bs.first().ok_or("bad substitution")?;
    let mut first = None;
    let mut i = 1;
    while i < bs.len() {
        if bs[i] == b'\\' {
            i += 2;
            continue;
        }
        if bs[i] == delim {
            match first {
                None => first = Some(i),
                Some(start) => {
                    return Ok((&s[1..start], &s[start + 1..i], i + 1));
                }
            }
        }
        i += 1;
    }
    // The closing delimiter is optional: the replacement runs to the end.
    if let Some(start) = first {
        return Ok((&s[1..start], &s[start + 1..], bs.len()));
    }
    Err("bad substitution".into())
}

fn split_substr(s: &str) -> (&str, &str) {
    let mut depth = 0;
    let bs = s.as_bytes();
    let mut i = 0;
    while i < bs.len() {
        match bs[i] {
            b'(' | b'[' | b'{' => depth += 1,
            b')' | b']' | b'}' => depth -= 1,
            b':' if depth == 0 => return (&s[..i], &s[i + 1..]),
            b'\\' => i += 1,
            _ => {}
        }
        i += 1;
    }
    (s, "")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn words(src: &str) -> Vec<String> {
        let lexed = tokenize(src).unwrap();
        lexed
            .tokens
            .iter()
            .filter_map(|t| match &t.kind {
                TokenKind::Word(w) => Some(w.plain_text()),
                _ => None,
            })
            .collect()
    }

    #[test]
    fn simple_words() {
        assert_eq!(words("echo foo bar"), vec!["echo", "foo", "bar"]);
    }

    #[test]
    fn quoting() {
        assert_eq!(
            words(r#"echo 'a b' "c d" e\ f"#),
            vec!["echo", "a b", "c d", "e f"]
        );
    }

    #[test]
    fn operators() {
        let lexed = tokenize("a && b || c | d; e & f").unwrap();
        let ops: Vec<_> = lexed
            .tokens
            .iter()
            .filter_map(|t| match &t.kind {
                TokenKind::Op(o) => Some(*o),
                _ => None,
            })
            .collect();
        assert_eq!(ops, vec![Op::AndIf, Op::OrIf, Op::Pipe, Op::Semi, Op::Amp]);
    }

    #[test]
    fn heredoc() {
        let lexed = tokenize("cat <<EOF\nhello $x\nEOF\n").unwrap();
        assert_eq!(lexed.heredocs.len(), 1);
        assert_eq!(lexed.heredocs[0].body, "hello $x\n");
        assert!(!lexed.heredocs[0].quoted);
    }

    #[test]
    fn heredoc_quoted_delim() {
        let lexed = tokenize("cat <<'EOF'\nhello $x\nEOF\n").unwrap();
        assert_eq!(lexed.heredocs[0].body, "hello $x\n");
        assert!(lexed.heredocs[0].quoted);
    }

    #[test]
    fn nested_cmdsub() {
        let lexed = tokenize("echo $(echo $(date))").unwrap();
        let w = match &lexed.tokens[1].kind {
            TokenKind::Word(w) => w,
            _ => panic!(),
        };
        match &w.parts[0] {
            WordPart::CmdSub { text, .. } => assert_eq!(text, "echo $(date)"),
            _ => panic!("expected cmdsub"),
        }
    }

    #[test]
    fn io_numbers() {
        let lexed = tokenize("echo hi 2>/dev/null").unwrap();
        let has_io = lexed
            .tokens
            .iter()
            .any(|t| matches!(t.kind, TokenKind::IoNumber(2)));
        assert!(has_io);
    }
}
