//! Recursive-descent parser for the shell grammar.

use crate::ast::*;
use crate::lexer::{self, HereDoc, Op, Token, TokenKind};

#[derive(Debug, Clone)]
pub struct ParseError {
    pub msg: String,
}

impl ParseError {
    fn new(msg: impl Into<String>) -> Self {
        ParseError { msg: msg.into() }
    }
}

pub fn parse(src: &str) -> Result<List, ParseError> {
    let lexed = lexer::tokenize(src).map_err(|e| ParseError::new(e.msg))?;
    let mut p = Parser::new(&lexed.tokens, &lexed.heredocs);
    let list = p.parse_list_until(&[])?;
    p.skip_newlines();
    if !p.at_eof() {
        return Err(ParseError::new(format!(
            "parse error near {}",
            p.describe()
        )));
    }
    Ok(list)
}

/// Parse a command substitution body lazily (at execution time).
pub fn parse_cmdsub(src: &str) -> Result<List, ParseError> {
    parse(src)
}

pub struct Parser<'a> {
    tokens: &'a [Token],
    heredocs: &'a [HereDoc],
    pos: usize,
    brace_depth: usize,
}

impl<'a> Parser<'a> {
    pub fn new(tokens: &'a [Token], heredocs: &'a [HereDoc]) -> Self {
        Parser {
            tokens,
            heredocs,
            pos: 0,
            brace_depth: 0,
        }
    }

    fn peek(&self) -> Option<&'a Token> {
        self.tokens.get(self.pos)
    }

    fn peek_at(&self, n: usize) -> Option<&'a Token> {
        self.tokens.get(self.pos + n)
    }

    fn next(&mut self) -> Option<&'a Token> {
        let t = self.tokens.get(self.pos);
        if t.is_some() {
            self.pos += 1;
        }
        t
    }

    fn at_eof(&self) -> bool {
        matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Eof) | None)
    }

    fn describe(&self) -> String {
        match self.peek().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => format!("`{}'", w.plain_text()),
            Some(TokenKind::Op(o)) => format!("`{}'", op_name(*o)),
            Some(TokenKind::IoNumber(n)) => format!("`{n}'"),
            Some(TokenKind::Newline) => "newline".into(),
            _ => "end of input".into(),
        }
    }

    fn skip_newlines(&mut self) {
        while matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Newline)) {
            self.pos += 1;
        }
    }

    fn eat_op(&mut self, op: Op) -> bool {
        if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Op(o)) if *o == op) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn eat_word(&mut self, kw: &str) -> bool {
        if self.at_kw(kw) {
            self.pos += 1;
            true
        } else {
            false
        }
    }

    fn at_kw(&self, kw: &str) -> bool {
        match self.peek().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => w.as_literal() == Some(kw),
            _ => false,
        }
    }

    fn expect_word(&mut self, kw: &str) -> Result<(), ParseError> {
        if self.eat_word(kw) {
            Ok(())
        } else {
            Err(ParseError::new(format!(
                "parse error: expected `{kw}' near {}",
                self.describe()
            )))
        }
    }

    fn at_op(&self, op: Op) -> bool {
        matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Op(o)) if *o == op)
    }

    fn at_redir(&self) -> bool {
        match self.peek().map(|t| &t.kind) {
            Some(TokenKind::Op(Op::Redir(_))) => true,
            Some(TokenKind::IoNumber(_)) | Some(TokenKind::VarFd(_)) => {
                matches!(
                    self.peek_at(1).map(|t| &t.kind),
                    Some(TokenKind::Op(Op::Redir(_)))
                )
            }
            _ => false,
        }
    }

    fn is_stop(&self, stops: &[&str]) -> bool {
        if stops.contains(&")") && self.at_op(Op::RParen) {
            return true;
        }
        if stops.contains(&";;") && self.at_op(Op::DSemi) {
            return true;
        }
        if stops.contains(&";&") && self.at_op(Op::SemiAmp) {
            return true;
        }
        if stops.contains(&";;&") && self.at_op(Op::DSemiAmp) {
            return true;
        }
        if stops.contains(&";|") && self.at_op(Op::SemiPipe) {
            return true;
        }
        match self.peek().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => w.as_literal().map(|s| stops.contains(&s)).unwrap_or(false),
            _ => false,
        }
    }

    pub fn parse_list_until(&mut self, stops: &[&str]) -> Result<List, ParseError> {
        let mut items: List = Vec::new();
        loop {
            // Separators.
            loop {
                if self.eat_op(Op::Semi) {
                    continue;
                }
                if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Newline)) {
                    self.pos += 1;
                    continue;
                }
                break;
            }
            if self.at_eof() || self.is_stop(stops) {
                break;
            }
            let and_or = self.parse_and_or()?;
            let (background, disown) = if self.eat_op(Op::Amp) {
                (true, 0)
            } else if self.eat_op(Op::AmpPipe) {
                (true, 1)
            } else if self.eat_op(Op::AmpBang) {
                (true, 2)
            } else {
                (false, 0)
            };
            items.push(ListItem {
                and_or,
                background,
                disown,
            });
            if background {
                continue;
            }
            if self.at_eof() || self.is_stop(stops) {
                break;
            }
            if self.eat_op(Op::Semi) {
                continue;
            }
            if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Newline)) {
                self.pos += 1;
                continue;
            }
            // A `&` was already handled; `&&`/`||` are inside and-or.
            return Err(ParseError::new(format!(
                "parse error near {}",
                self.describe()
            )));
        }
        Ok(items)
    }

    fn parse_and_or(&mut self) -> Result<AndOr, ParseError> {
        let first = self.parse_pipeline()?;
        let mut rest = Vec::new();
        loop {
            let op = if self.eat_op(Op::AndIf) {
                AndOrOp::And
            } else if self.eat_op(Op::OrIf) {
                AndOrOp::Or
            } else {
                break;
            };
            self.skip_newlines();
            let p = self.parse_pipeline()?;
            rest.push((op, p));
        }
        Ok(AndOr { first, rest })
    }

    fn parse_pipeline(&mut self) -> Result<Pipeline, ParseError> {
        let timed = self.eat_word("time");
        let coproc = self.eat_word("coproc");
        let bang = if coproc { false } else { self.eat_word("!") };
        let first = self.parse_command()?;
        let mut cmds = vec![first];
        let mut stderr_pipe = Vec::new();
        loop {
            if self.eat_op(Op::Pipe) {
                stderr_pipe.push(false);
            } else if self.eat_op(Op::PipeAmp) {
                stderr_pipe.push(true);
            } else {
                break;
            }
            self.skip_newlines();
            cmds.push(self.parse_command()?);
        }
        Ok(Pipeline {
            bang,
            timed,
            coproc,
            cmds,
            stderr_pipe,
        })
    }

    fn parse_command(&mut self) -> Result<Command, ParseError> {
        // Leading redirections (valid before a command).
        let mut leading_redirs = Vec::new();
        while self.at_redir() {
            leading_redirs.push(self.parse_redir()?);
        }

        let kind = match self.peek().map(|t| &t.kind) {
            Some(TokenKind::Op(Op::LParen)) => {
                self.pos += 1;
                if self.eat_op(Op::RParen) {
                    // Anonymous function: `() { list } args`.
                    let body = self.parse_command()?;
                    let mut args = Vec::new();
                    while let Some(TokenKind::Word(w)) = self.peek().map(|t| &t.kind) {
                        args.push(w.clone());
                        self.pos += 1;
                    }
                    CommandKind::AnonFunc {
                        body: Box::new(body),
                        args,
                    }
                } else {
                    let list = self.parse_list_until(&[")"])?;
                    if !self.eat_op(Op::RParen) {
                        return Err(ParseError::new("parse error: expected `)'"));
                    }
                    CommandKind::Subshell(list)
                }
            }
            Some(TokenKind::Word(w)) if w.as_literal() == Some("{") => {
                self.pos += 1;
                self.brace_depth += 1;
                let list = self.parse_list_until(&["}"]);
                self.brace_depth -= 1;
                let list = list?;
                self.expect_word("}")?;
                if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Word(w)) if w.as_literal() == Some("always"))
                {
                    self.pos += 1;
                    if !matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Word(w)) if w.as_literal() == Some("{"))
                    {
                        return Err(ParseError::new("parse error near `always'"));
                    }
                    self.pos += 1;
                    self.brace_depth += 1;
                    let always = self.parse_list_until(&["}"]);
                    self.brace_depth -= 1;
                    let always = always?;
                    self.expect_word("}")?;
                    CommandKind::Always {
                        try_body: list,
                        always_body: always,
                    }
                } else {
                    CommandKind::Brace(list)
                }
            }
            Some(TokenKind::Word(w)) if w.as_literal() == Some("if") => {
                self.pos += 1;
                self.parse_if()?
            }
            Some(TokenKind::Word(w)) if w.as_literal() == Some("while") => {
                self.pos += 1;
                self.parse_while(false)?
            }
            Some(TokenKind::Word(w)) if w.as_literal() == Some("until") => {
                self.pos += 1;
                self.parse_while(true)?
            }
            Some(TokenKind::Word(w))
                if w.as_literal() == Some("for") || w.as_literal() == Some("foreach") =>
            {
                let foreach = w.as_literal() == Some("foreach");
                self.pos += 1;
                self.parse_for(foreach)?
            }
            Some(TokenKind::Word(w)) if w.as_literal() == Some("case") => {
                self.pos += 1;
                self.parse_case()?
            }
            Some(TokenKind::Word(w)) if w.as_literal() == Some("repeat") => {
                self.pos += 1;
                self.parse_repeat()?
            }
            Some(TokenKind::Word(w)) if w.as_literal() == Some("select") => {
                self.pos += 1;
                self.parse_select()?
            }
            Some(TokenKind::Word(w)) if w.as_literal() == Some("function") => {
                self.pos += 1;
                self.parse_function_kw()?
            }
            Some(TokenKind::Word(w)) if w.as_literal() == Some("[[") => {
                self.pos += 1;
                let e = self.parse_cond_or()?;
                self.expect_word("]]")?;
                CommandKind::Cond(e)
            }
            Some(TokenKind::Arith(text)) => {
                self.pos += 1;
                let text = text.clone();
                // A parse error is stored for execution time: zsh fails just
                // the `((...))` command (status 2) and the script continues
                // (roadmap P1.16).
                let (expr, base) = match crate::arith::parse_with_base(&text) {
                    Ok((expr, base)) => (Ok(expr), base),
                    Err(e) => (Err(e), None),
                };
                CommandKind::Arith { expr, base }
            }
            _ => {
                // Function definition: name ( ) ...
                if let Some(TokenKind::Word(w)) = self.peek().map(|t| &t.kind) {
                    if let Some(name) = w.as_literal().and_then(|s| s.strip_suffix("()")) {
                        if is_ident(name) {
                            let name = name.to_string();
                            self.pos += 1;
                            self.skip_newlines();
                            let body = self.parse_command()?;
                            CommandKind::FuncDef {
                                name,
                                body: Box::new(body),
                            }
                        } else {
                            CommandKind::Simple(self.parse_simple()?)
                        }
                    } else if !w.plain_text().contains('=')
                        && matches!(
                            self.peek_at(1).map(|t| &t.kind),
                            Some(TokenKind::Op(Op::LParen))
                        )
                        && matches!(
                            self.peek_at(2).map(|t| &t.kind),
                            Some(TokenKind::Op(Op::RParen))
                        )
                    {
                        let name = w.plain_text();
                        self.pos += 3;
                        self.skip_newlines();
                        let body = self.parse_command()?;
                        CommandKind::FuncDef {
                            name,
                            body: Box::new(body),
                        }
                    } else {
                        CommandKind::Simple(self.parse_simple()?)
                    }
                } else {
                    CommandKind::Simple(self.parse_simple()?)
                }
            }
        };

        let mut redirs = leading_redirs;
        while self.at_redir() {
            redirs.push(self.parse_redir()?);
        }
        Ok(Command { kind, redirs })
    }

    fn parse_if(&mut self) -> Result<CommandKind, ParseError> {
        let cond = self.parse_list_until(&["then"])?;
        self.expect_word("then")?;
        let body = self.parse_list_until(&["elif", "else", "fi"])?;
        let mut arms = vec![(cond, body)];
        let mut else_body = None;
        loop {
            if self.eat_word("elif") {
                let c = self.parse_list_until(&["then"])?;
                self.expect_word("then")?;
                let b = self.parse_list_until(&["elif", "else", "fi"])?;
                arms.push((c, b));
            } else if self.eat_word("else") {
                else_body = Some(self.parse_list_until(&["fi"])?);
                self.expect_word("fi")?;
                break;
            } else {
                self.expect_word("fi")?;
                break;
            }
        }
        Ok(CommandKind::If { arms, else_body })
    }

    fn parse_while(&mut self, until: bool) -> Result<CommandKind, ParseError> {
        let cond = self.parse_list_until(&["do"])?;
        self.expect_word("do")?;
        let body = self.parse_list_until(&["done"])?;
        self.expect_word("done")?;
        Ok(CommandKind::While { cond, body, until })
    }

    fn parse_for(&mut self, foreach: bool) -> Result<CommandKind, ParseError> {
        // C-style: for (( init; cond; step )); do ...; done
        if let Some(TokenKind::Arith(text)) = self.peek().map(|t| &t.kind) {
            let text = text.clone();
            self.pos += 1;
            let parts = split_arith_for(&text);
            let mut exprs: [Option<Result<crate::arith::ArithExpr, String>>; 3] =
                [None, None, None];
            for (i, part) in parts.iter().enumerate().take(3) {
                let t = part.trim();
                if !t.is_empty() {
                    // Parse errors are deferred to each part's evaluation
                    // point (roadmap P1.16, zsh semantics).
                    exprs[i] = Some(crate::arith::parse(t));
                }
            }
            if !self.eat_op(Op::Semi) {
                if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Newline)) {
                    self.pos += 1;
                }
            }
            self.skip_newlines();
            let body = if self.eat_word("do") {
                let b = self.parse_list_until(&["done"])?;
                self.expect_word("done")?;
                b
            } else {
                vec![ListItem {
                    and_or: AndOr {
                        first: Pipeline {
                            bang: false,
                            timed: false,
                            coproc: false,
                            cmds: vec![self.parse_command()?],
                            stderr_pipe: Vec::new(),
                        },
                        rest: Vec::new(),
                    },
                    background: false,
                    disown: 0,
                }]
            };
            return Ok(CommandKind::ForArith {
                init: exprs[0].take(),
                cond: exprs[1].take(),
                step: exprs[2].take(),
                body,
            });
        }
        // Name.
        let name = match self.next().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => w.plain_text(),
            _ => return Err(ParseError::new("parse error: expected loop variable name")),
        };
        if self.eat_op(Op::LParen) {
            // zsh short form: for x (a b) cmd
            let mut words = Vec::new();
            loop {
                self.skip_newlines();
                if self.eat_op(Op::RParen) {
                    break;
                }
                match self.next().map(|t| &t.kind) {
                    Some(TokenKind::Word(w)) => words.push(w.clone()),
                    _ => return Err(ParseError::new("parse error in for word list")),
                }
            }
            self.skip_newlines();
            let body = if self.eat_word("do") {
                let b = self.parse_list_until(&["done"])?;
                self.expect_word("done")?;
                b
            } else if foreach {
                // foreach's body is terminated by `end`.
                if !self.eat_op(Op::Semi) {
                    if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Newline)) {
                        self.pos += 1;
                    }
                }
                self.skip_newlines();
                let b = self.parse_list_until(&["end"])?;
                self.expect_word("end")?;
                b
            } else if self.eat_op(Op::Semi)
                || matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Newline))
            {
                self.skip_newlines();
                if self.eat_word("do") {
                    let b = self.parse_list_until(&["done"])?;
                    self.expect_word("done")?;
                    b
                } else {
                    vec![ListItem {
                        and_or: AndOr {
                            first: Pipeline {
                                bang: false,
                                timed: false,
                                coproc: false,
                                cmds: vec![self.parse_command()?],
                                stderr_pipe: Vec::new(),
                            },
                            rest: Vec::new(),
                        },
                        background: false,
                        disown: 0,
                    }]
                }
            } else {
                vec![ListItem {
                    and_or: AndOr {
                        first: Pipeline {
                            bang: false,
                            timed: false,
                            coproc: false,
                            cmds: vec![self.parse_command()?],
                            stderr_pipe: Vec::new(),
                        },
                        rest: Vec::new(),
                    },
                    background: false,
                    disown: 0,
                }]
            };
            return Ok(CommandKind::For {
                name,
                words: Some(words),
                body,
            });
        }

        let mut words = None;
        if self.eat_word("in") {
            let mut ws = Vec::new();
            loop {
                match self.peek().map(|t| &t.kind) {
                    Some(TokenKind::Word(w)) if w.as_literal() != Some("do") => {
                        ws.push(w.clone());
                        self.pos += 1;
                    }
                    _ => break,
                }
            }
            words = Some(ws);
        }
        // Optional separator.
        if !self.eat_op(Op::Semi) {
            if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Newline)) {
                self.pos += 1;
            }
        }
        self.skip_newlines();
        if foreach && !self.at_kw("do") {
            let body = self.parse_list_until(&["end"])?;
            self.expect_word("end")?;
            return Ok(CommandKind::For { name, words, body });
        }
        self.expect_word("do")?;
        let body = self.parse_list_until(&["done"])?;
        self.expect_word("done")?;
        Ok(CommandKind::For { name, words, body })
    }

    fn parse_select(&mut self) -> Result<CommandKind, ParseError> {
        let name = match self.next().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => w.plain_text(),
            _ => {
                return Err(ParseError::new(
                    "parse error: expected select variable name",
                ))
            }
        };
        let mut words = Vec::new();
        if self.eat_word("in") {
            while let Some(TokenKind::Word(w)) = self.peek().map(|t| &t.kind) {
                if w.as_literal() == Some("do") {
                    break;
                }
                words.push(w.clone());
                self.pos += 1;
            }
        }
        if !self.eat_op(Op::Semi) {
            if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Newline)) {
                self.pos += 1;
            }
        }
        self.skip_newlines();
        self.expect_word("do")?;
        let body = self.parse_list_until(&["done"])?;
        self.expect_word("done")?;
        Ok(CommandKind::Select { name, words, body })
    }

    fn parse_case(&mut self) -> Result<CommandKind, ParseError> {
        let word = match self.next().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => w.clone(),
            _ => return Err(ParseError::new("parse error: case needs a word")),
        };
        self.skip_newlines();
        self.expect_word("in")?;
        let mut arms = Vec::new();
        loop {
            self.skip_newlines();
            if self.at_kw("esac") {
                self.pos += 1;
                break;
            }
            if self.at_eof() {
                return Err(ParseError::new("parse error: missing esac"));
            }
            // Optional leading '(' is syntactic, unless the pattern starts
            // with an extended-glob flag like (#b).
            let starts_with_flag = self.at_op(Op::LParen)
                && matches!(self.peek_at(1).map(|t| &t.kind),
                    Some(TokenKind::Word(w)) if w.as_literal().map(|s| s.starts_with('#')).unwrap_or(false));
            if !starts_with_flag {
                self.eat_op(Op::LParen);
            }
            let mut patterns: Vec<Word> = Vec::new();
            let mut parts: Vec<WordPart> = Vec::new();
            let mut depth = 0i32;
            loop {
                match self.peek().map(|t| &t.kind) {
                    Some(TokenKind::Word(w)) => {
                        parts.extend(w.parts.iter().cloned());
                        self.pos += 1;
                    }
                    Some(TokenKind::Op(Op::LParen)) => {
                        depth += 1;
                        parts.push(WordPart::Lit("(".into()));
                        self.pos += 1;
                    }
                    Some(TokenKind::Op(Op::RParen)) => {
                        if depth == 0 {
                            self.pos += 1;
                            patterns.push(Word::new(std::mem::take(&mut parts)));
                            break;
                        }
                        depth -= 1;
                        parts.push(WordPart::Lit(")".into()));
                        self.pos += 1;
                    }
                    Some(TokenKind::Op(Op::Pipe)) if depth == 0 => {
                        self.pos += 1;
                        patterns.push(Word::new(std::mem::take(&mut parts)));
                    }
                    Some(TokenKind::Op(Op::Pipe)) => {
                        parts.push(WordPart::Lit("|".into()));
                        self.pos += 1;
                    }
                    Some(TokenKind::Op(Op::Redir(op))) => {
                        let t = match op {
                            RedirOp::Read => "<",
                            RedirOp::Write => ">",
                            _ => "",
                        };
                        if !t.is_empty() {
                            parts.push(WordPart::Lit(t.into()));
                        }
                        self.pos += 1;
                    }
                    Some(TokenKind::IoNumber(n)) => {
                        parts.push(WordPart::Lit(n.to_string()));
                        self.pos += 1;
                    }
                    _ => return Err(ParseError::new("parse error: bad case pattern")),
                }
            }
            let body = self.parse_list_until(&[";;", ";&", ";|", ";;&", "esac"])?;
            let term = if self.eat_op(Op::DSemi) {
                CaseTerm::Break
            } else if self.eat_op(Op::SemiAmp) {
                CaseTerm::FallThrough
            } else if self.eat_op(Op::SemiPipe) {
                CaseTerm::Continue
            } else if self.eat_op(Op::DSemiAmp) {
                CaseTerm::Continue
            } else {
                CaseTerm::Break
            };
            arms.push(CaseArm {
                patterns,
                body,
                term,
            });
            if self.at_kw("esac") {
                self.pos += 1;
                break;
            }
        }
        Ok(CommandKind::Case { word, arms })
    }

    fn parse_repeat(&mut self) -> Result<CommandKind, ParseError> {
        let count = match self.next().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => w.clone(),
            _ => return Err(ParseError::new("parse error: repeat needs a count")),
        };
        if !self.eat_op(Op::Semi) {
            if matches!(self.peek().map(|t| &t.kind), Some(TokenKind::Newline)) {
                self.pos += 1;
            }
        }
        self.skip_newlines();
        let body = if self.eat_word("do") {
            let b = self.parse_list_until(&["done"])?;
            self.expect_word("done")?;
            b
        } else {
            vec![ListItem {
                and_or: AndOr {
                    first: Pipeline {
                        bang: false,
                        timed: false,
                        coproc: false,
                        cmds: vec![self.parse_command()?],
                        stderr_pipe: Vec::new(),
                    },
                    rest: Vec::new(),
                },
                background: false,
                disown: 0,
            }]
        };
        Ok(CommandKind::Repeat { count, body })
    }

    // ---- [[ ]] conditional expressions ----

    fn parse_cond_or(&mut self) -> Result<CondExpr, ParseError> {
        let mut lhs = self.parse_cond_and()?;
        while self.eat_op(Op::OrIf) {
            let rhs = self.parse_cond_and()?;
            lhs = CondExpr::Or(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_cond_and(&mut self) -> Result<CondExpr, ParseError> {
        let mut lhs = self.parse_cond_not()?;
        while self.eat_op(Op::AndIf) {
            let rhs = self.parse_cond_not()?;
            lhs = CondExpr::And(Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn parse_cond_not(&mut self) -> Result<CondExpr, ParseError> {
        if self.at_kw("!") {
            self.pos += 1;
            let e = self.parse_cond_not()?;
            return Ok(CondExpr::Not(Box::new(e)));
        }
        self.parse_cond_primary()
    }

    fn cond_word(&mut self) -> Result<Word, ParseError> {
        // `<` and `>` were lexed as redirection operators inside [[ ]].
        if self.at_op(Op::Redir(RedirOp::Read)) {
            self.pos += 1;
            return Ok(Word::new(vec![WordPart::Sq("<".into())]));
        }
        if self.at_op(Op::Redir(RedirOp::Write)) {
            self.pos += 1;
            return Ok(Word::new(vec![WordPart::Sq(">".into())]));
        }
        match self.next().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => Ok(w.clone()),
            _ => Err(ParseError::new(format!(
                "parse error in [[ ]]: unexpected {}",
                self.describe()
            ))),
        }
    }

    /// Collect the right-hand side of a pattern/regex operator: everything up
    /// to `]]`, `&&` or `||`, concatenated (zsh treats `(a|b)` as one pattern).
    fn cond_rhs(&mut self) -> Result<Word, ParseError> {
        let mut parts: Vec<WordPart> = Vec::new();
        loop {
            match self.peek().map(|t| &t.kind) {
                Some(TokenKind::Word(w)) => {
                    if w.as_literal() == Some("]]") {
                        break;
                    }
                    parts.extend(w.parts.iter().cloned());
                    self.pos += 1;
                }
                Some(TokenKind::Op(Op::AndIf)) | Some(TokenKind::Op(Op::OrIf)) => break,
                Some(TokenKind::Op(op)) => {
                    let text = match op {
                        Op::LParen => "(",
                        Op::RParen => ")",
                        Op::Pipe | Op::PipeAmp => "|",
                        Op::Redir(crate::ast::RedirOp::Read) => "<",
                        Op::Redir(crate::ast::RedirOp::Write) => ">",
                        _ => break,
                    };
                    parts.push(WordPart::Lit(text.to_string()));
                    self.pos += 1;
                }
                _ => break,
            }
        }
        Ok(Word::new(parts))
    }

    fn parse_cond_primary(&mut self) -> Result<CondExpr, ParseError> {
        if self.eat_op(Op::LParen) {
            let e = self.parse_cond_or()?;
            if !self.eat_op(Op::RParen) {
                return Err(ParseError::new("parse error in [[ ]]: expected `)'"));
            }
            return Ok(e);
        }
        let first = self.cond_word()?;
        if let Some(op) = cond_unary_op(&first) {
            let operand = self.cond_word()?;
            return Ok(CondExpr::Unary(op, operand));
        }
        // Binary operator?
        if let Some(tok) = self.peek().map(|t| &t.kind) {
            match tok {
                TokenKind::Word(w) => {
                    if let Some(op) = cond_binary_op(w.as_literal().unwrap_or("")) {
                        self.pos += 1;
                        let rhs = match op {
                            CondOp::Regex | CondOp::PatternEq | CondOp::PatternNe => {
                                self.cond_rhs()?
                            }
                            _ => self.cond_word()?,
                        };
                        return Ok(CondExpr::Binary(first, op, rhs));
                    }
                }
                TokenKind::Op(Op::Redir(RedirOp::Read)) => {
                    self.pos += 1;
                    let rhs = self.cond_word()?;
                    return Ok(CondExpr::Binary(first, CondOp::StrLt, rhs));
                }
                TokenKind::Op(Op::Redir(RedirOp::Write)) => {
                    self.pos += 1;
                    let rhs = self.cond_word()?;
                    return Ok(CondExpr::Binary(first, CondOp::StrGt, rhs));
                }
                _ => {}
            }
        }
        Ok(CondExpr::Str(first))
    }

    fn parse_function_kw(&mut self) -> Result<CommandKind, ParseError> {
        let name = match self.next().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => {
                let s = w.plain_text();
                s.strip_suffix("()").map(|x| x.to_string()).unwrap_or(s)
            }
            _ => return Err(ParseError::new("parse error: function needs a name")),
        };
        if self.eat_op(Op::LParen) {
            if !self.eat_op(Op::RParen) {
                return Err(ParseError::new("parse error: expected `)'"));
            }
        }
        self.skip_newlines();
        let body = self.parse_command()?;
        Ok(CommandKind::FuncDef {
            name,
            body: Box::new(body),
        })
    }

    fn parse_simple(&mut self) -> Result<SimpleCommand, ParseError> {
        let mut assigns = Vec::new();
        let mut words = Vec::new();
        let mut redirs = Vec::new();
        loop {
            if self.at_redir() {
                redirs.push(self.parse_redir()?);
                continue;
            }
            match self.peek().map(|t| &t.kind) {
                Some(TokenKind::Word(w)) if self.brace_depth > 0 && w.as_literal() == Some("}") => {
                    break;
                }
                Some(TokenKind::Word(w)) => {
                    if words.is_empty() {
                        if let Some(a) = self.try_parse_assignment(w) {
                            assigns.push(a);
                            continue;
                        }
                    }
                    // typeset/local/... name=( elements )
                    if is_decl_command(&words)
                        && word_ends_eq(w)
                        && matches!(
                            self.peek_at(1).map(|t| &t.kind),
                            Some(TokenKind::Op(Op::LParen))
                        )
                    {
                        self.pos += 2; // word and '('
                        let mut elems = Vec::new();
                        loop {
                            self.skip_newlines();
                            if self.eat_op(Op::RParen) {
                                break;
                            }
                            match self.next().map(|t| &t.kind) {
                                Some(TokenKind::Word(e)) => elems.push(e.clone()),
                                _ => break,
                            }
                        }
                        let mut parts = w.parts.clone();
                        parts.push(WordPart::ArrayLit(elems));
                        words.push(Word::new(parts));
                        continue;
                    }
                    words.push(w.clone());
                    self.pos += 1;
                }
                _ => break,
            }
        }
        if assigns.is_empty() && words.is_empty() && redirs.is_empty() {
            return Err(ParseError::new(format!(
                "parse error near {}",
                self.describe()
            )));
        }
        Ok(SimpleCommand {
            assigns,
            words,
            redirs,
        })
    }

    /// Try to interpret a word as `NAME=value` (or `NAME+=value`).
    fn try_parse_assignment(&mut self, w: &'a Word) -> Option<Assignment> {
        let first = match w.parts.first() {
            Some(WordPart::Lit(s)) => s,
            _ => return None,
        };
        let eq = first.find('=')?;
        let (name_part, _) = first.split_at(eq);
        let (name, append) = if let Some(n) = name_part.strip_suffix('+') {
            (n, true)
        } else {
            (name_part, false)
        };
        let valid = if name.is_empty() {
            false
        } else if is_ident(name) {
            true
        } else if let Some(br) = name.find('[') {
            name.ends_with(']') && is_ident(&name[..br])
        } else {
            false
        };
        if !valid {
            return None;
        }
        self.pos += 1;
        let rest_after_eq = &first[eq + 1..];
        // Value: remainder of first literal + remaining parts.
        let mut value_parts: Vec<WordPart> = Vec::new();
        if !rest_after_eq.is_empty() {
            value_parts.push(WordPart::Lit(rest_after_eq.to_string()));
        }
        value_parts.extend(w.parts[1..].iter().cloned());
        // Array assignment: NAME=( words )
        if rest_after_eq.is_empty()
            && matches!(
                self.peek().map(|t| &t.kind),
                Some(TokenKind::Op(Op::LParen))
            )
        {
            self.pos += 1;
            let mut elems = Vec::new();
            loop {
                self.skip_newlines();
                if self.eat_op(Op::RParen) {
                    break;
                }
                match self.next().map(|t| &t.kind) {
                    Some(TokenKind::Word(w)) => elems.push(w.clone()),
                    _ => {
                        return Some(Assignment {
                            name: name.to_string(),
                            append,
                            value: AssignmentValue::Array(elems),
                        })
                    }
                }
            }
            return Some(Assignment {
                name: name.to_string(),
                append,
                value: AssignmentValue::Array(elems),
            });
        }
        Some(Assignment {
            name: name.to_string(),
            append,
            value: AssignmentValue::Word(Word::new(value_parts)),
        })
    }

    fn parse_redir(&mut self) -> Result<Redir, ParseError> {
        let mut fd = None;
        let mut fd_var = None;
        match self.peek().map(|t| &t.kind) {
            Some(TokenKind::IoNumber(n)) => {
                fd = Some(*n);
                self.pos += 1;
            }
            Some(TokenKind::VarFd(name)) => {
                fd_var = Some(name.clone());
                self.pos += 1;
            }
            _ => {}
        }
        let op = match self.next().map(|t| &t.kind) {
            Some(TokenKind::Op(Op::Redir(op))) => *op,
            _ => return Err(ParseError::new("parse error: expected redirection")),
        };
        let heredoc = self.tokens.get(self.pos - 1).and_then(|t| t.heredoc);
        if matches!(op, RedirOp::HereDoc | RedirOp::HereDocStrip) {
            // Delimiter word.
            let _delim = match self.next().map(|t| &t.kind) {
                Some(TokenKind::Word(w)) => w,
                _ => return Err(ParseError::new("parse error: expected here-doc delimiter")),
            };
            let hd = heredoc
                .and_then(|i| self.heredocs.get(i))
                .cloned()
                .unwrap_or(HereDoc {
                    body: String::new(),
                    quoted: false,
                });
            return Ok(Redir {
                fd,
                fd_var,
                op,
                target: RedirTarget::HereDoc {
                    body: hd.body,
                    quoted: hd.quoted,
                },
            });
        }
        let target = match self.next().map(|t| &t.kind) {
            Some(TokenKind::Word(w)) => RedirTarget::Word(w.clone()),
            _ => return Err(ParseError::new("parse error: expected redirection target")),
        };
        Ok(Redir {
            fd,
            fd_var,
            op,
            target,
        })
    }
}

fn split_arith_for(s: &str) -> Vec<String> {
    let mut parts = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '(' | '[' | '{' => {
                depth += 1;
                cur.push(c);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                cur.push(c);
            }
            ';' if depth == 0 => parts.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    parts.push(cur);
    parts
}

fn is_decl_command(words: &[Word]) -> bool {
    words
        .first()
        .and_then(|w| w.as_literal())
        .map(|s| {
            matches!(
                s,
                "typeset" | "declare" | "local" | "readonly" | "export" | "integer" | "float"
            )
        })
        .unwrap_or(false)
}

fn word_ends_eq(w: &Word) -> bool {
    match w.parts.last() {
        Some(WordPart::Lit(s)) => s.ends_with('='),
        _ => false,
    }
}

pub(crate) fn is_ident(s: &str) -> bool {
    let mut chars = s.chars();
    match chars.next() {
        Some(c) if c.is_ascii_alphabetic() || c == '_' => {}
        _ => return false,
    }
    chars.all(|c| c.is_ascii_alphanumeric() || c == '_')
}

fn cond_unary_op(w: &Word) -> Option<CondUnary> {
    let s = w.as_literal()?;
    Some(match s {
        "-f" | "-e" => CondUnary::FileExists,
        "-d" => CondUnary::IsDir,
        "-L" | "-h" => CondUnary::IsSymlink,
        "-r" => CondUnary::IsReadable,
        "-w" => CondUnary::IsWritable,
        "-x" => CondUnary::IsExecutable,
        "-s" => CondUnary::IsNonEmpty,
        "-z" => CondUnary::IsEmpty,
        "-n" => CondUnary::IsNonEmptyStr,
        "-b" => CondUnary::IsBlockDev,
        "-c" => CondUnary::IsCharDev,
        "-p" => CondUnary::IsFifo,
        "-S" => CondUnary::IsSocket,
        "-g" => CondUnary::IsSetGid,
        "-u" => CondUnary::IsSetUid,
        "-k" => CondUnary::IsSticky,
        "-t" => CondUnary::IsTerminal,
        "-o" => CondUnary::IsOption(String::new()),
        "-v" => CondUnary::IsVarSet,
        _ => return None,
    })
}

fn cond_binary_op(s: &str) -> Option<CondOp> {
    Some(match s {
        "==" | "=" => CondOp::PatternEq,
        "!=" => CondOp::PatternNe,
        "<" => CondOp::StrLt,
        ">" => CondOp::StrGt,
        "-eq" => CondOp::NumEq,
        "-ne" => CondOp::NumNe,
        "-lt" => CondOp::NumLt,
        "-gt" => CondOp::NumGt,
        "-le" => CondOp::NumLe,
        "-ge" => CondOp::NumGe,
        "=~" => CondOp::Regex,
        "-regex-match" => CondOp::RegexMatch,
        "-nt" => CondOp::NewerThan,
        "-ot" => CondOp::OlderThan,
        "-ef" => CondOp::SameFile,
        _ => return None,
    })
}

fn op_name(op: Op) -> &'static str {
    match op {
        Op::Semi => ";",
        Op::SemiPipe => ";|",
        Op::DSemi => ";;",
        Op::SemiAmp => ";&",
        Op::DSemiAmp => ";;&",
        Op::Amp => "&",
        Op::AmpPipe => "&|",
        Op::AmpBang => "&!",
        Op::AndIf => "&&",
        Op::OrIf => "||",
        Op::Pipe => "|",
        Op::PipeAmp => "|&",
        Op::LParen => "(",
        Op::RParen => ")",
        Op::Redir(_) => "redirection",
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parse_simple() {
        let list = parse("echo hi > /tmp/x").unwrap();
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn parse_if() {
        let list = parse("if true; then echo yes; else echo no; fi").unwrap();
        assert_eq!(list.len(), 1);
    }

    #[test]
    fn parse_for() {
        parse("for i in 1 2 3; do echo $i; done").unwrap();
    }

    #[test]
    fn parse_case() {
        parse("case $x in a) echo a;; b|c) echo bc;; esac").unwrap();
    }

    #[test]
    fn parse_func() {
        parse("f() { echo hi; }").unwrap();
        parse("function g { echo hi }").unwrap();
    }

    #[test]
    fn parse_pipeline() {
        parse("cat /etc/passwd | grep root | wc -l").unwrap();
    }

    #[test]
    fn parse_heredoc() {
        parse("cat <<EOF\nhello\nEOF\n").unwrap();
    }

    #[test]
    fn parse_subshell() {
        parse("(echo a; echo b)").unwrap();
    }

    #[test]
    fn parse_assignment() {
        let list = parse("x=1 y=2 echo $x").unwrap();
        match &list[0].and_or.first.cmds[0].kind {
            CommandKind::Simple(s) => assert_eq!(s.assigns.len(), 2),
            _ => panic!(),
        }
    }
}
