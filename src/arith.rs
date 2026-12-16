//! Arithmetic expansion and the `(( ))` command.
//!
//! Expressions are parsed into an AST at parse time and evaluated against the
//! shell's variables. Integer semantics follow C on i64 (wrapping), matching
//! zsh's `intmax_t` behaviour on 64-bit platforms.

use crate::shell::{Shell, VarValue};

mod libm {
    #[link(name = "m")]
    extern "C" {
        pub fn erf(x: f64) -> f64;
        pub fn erfc(x: f64) -> f64;
        pub fn tgamma(x: f64) -> f64;
        pub fn lgamma_r(x: f64, sign: *mut libc::c_int) -> f64;
        pub fn logb(x: f64) -> f64;
        pub fn ilogb(x: f64) -> libc::c_int;
        pub fn j0(x: f64) -> f64;
        pub fn j1(x: f64) -> f64;
        pub fn jn(n: libc::c_int, x: f64) -> f64;
        pub fn y0(x: f64) -> f64;
        pub fn y1(x: f64) -> f64;
        pub fn yn(n: libc::c_int, x: f64) -> f64;
        pub fn ldexp(x: f64, n: libc::c_int) -> f64;
        pub fn nextafter(x: f64, toward: f64) -> f64;
        pub fn rint(x: f64) -> f64;
    }
}

#[derive(Debug, Clone)]
pub enum ArithExpr {
    Num(i64),
    Float(f64),
    Var(String, Option<Box<ArithExpr>>),
    /// `$+name` unbraced is-set test inside `((...))` / `$((...))`; yields 1
    /// when the parameter is set, else 0.
    IsSet(String),
    Unary(UnOp, Box<ArithExpr>),
    Binary(BinOp, Box<ArithExpr>, Box<ArithExpr>),
    Ternary(Box<ArithExpr>, Box<ArithExpr>, Box<ArithExpr>),
    Assign(Box<ArithExpr>, AssignOp, Box<ArithExpr>),
    PreInc(Box<ArithExpr>, bool),
    PostInc(Box<ArithExpr>, bool),
    Comma(Box<ArithExpr>, Box<ArithExpr>),
    MathFunc(String, Vec<ArithExpr>),
    Rand48(Option<String>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum UnOp {
    Neg,
    Pos,
    Not,
    BitNot,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BinOp {
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Pow,
    Shl,
    Shr,
    Lt,
    Le,
    Gt,
    Ge,
    Eq,
    Ne,
    BitAnd,
    BitXor,
    BitOr,
    LogAnd,
    LogOr,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AssignOp {
    Set,
    Add,
    Sub,
    Mul,
    Div,
    Mod,
    Shl,
    Shr,
    And,
    Xor,
    Or,
    Pow,
}

// ---------------- Parsing ----------------

struct P<'a> {
    s: &'a [u8],
    src: &'a str,
    pos: usize,
}

pub fn parse(input: &str) -> Result<ArithExpr, String> {
    parse_with_base(input).map(|(expr, _)| expr)
}

/// Output base from zsh's `[#base]` / `[##base]` arithmetic directive.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputBase {
    pub radix: u32,
    /// Whether the `base#` prefix is included ([#16] vs [##16]).
    pub prefix: bool,
}

/// Parse an expression that may contain `[#base]` or `[##base]` output-base
/// directives. Anywhere in the expression is allowed; the last one wins.
pub fn parse_with_base(input: &str) -> Result<(ArithExpr, Option<OutputBase>), String> {
    let mut base = None;
    let mut text = String::with_capacity(input.len());
    let mut rest = input;
    while let Some(idx) = rest.find("[#") {
        let after = &rest[idx + 2..];
        let end = after
            .find(']')
            .ok_or_else(|| "bad output format specification".to_string())?;
        let mut spec = &after[..end];
        let prefix = !spec.starts_with('#');
        if !prefix {
            spec = &spec[1..];
        }
        let radix: u32 = spec
            .trim()
            .parse()
            .map_err(|_| "bad output format specification".to_string())?;
        if !(2..=36).contains(&radix) {
            return Err(format!("invalid base (must be 2 to 36 inclusive): {radix}"));
        }
        base = Some(OutputBase { radix, prefix });
        text.push_str(&rest[..idx]);
        rest = &after[end + 1..];
    }
    text.push_str(rest);
    Ok((parse_expr(&text)?, base))
}

fn parse_expr(input: &str) -> Result<ArithExpr, String> {
    let mut p = P {
        s: input.as_bytes(),
        src: input,
        pos: 0,
    };
    p.skip_ws();
    if p.pos >= p.s.len() {
        return Ok(ArithExpr::Num(0));
    }
    let e = p.comma()?;
    p.skip_ws();
    if p.pos < p.s.len() {
        return Err(format!(
            "bad math expression: unexpected `{}'",
            &p.src[p.pos..]
        ));
    }
    Ok(e)
}

/// Render a result using an output base, as zsh does for `$(( [#16] n ))`.
/// Floats are truncated and digits above 9 are uppercase.
pub fn format_output(n: Num, base: OutputBase) -> String {
    let v = n.to_i64();
    let mut u = v.unsigned_abs();
    let mut digits = Vec::new();
    loop {
        let d = (u % base.radix as u64) as u32;
        digits.push(
            char::from_digit(d, base.radix)
                .unwrap_or('?')
                .to_ascii_uppercase(),
        );
        u /= base.radix as u64;
        if u == 0 {
            break;
        }
    }
    let digits: String = digits.into_iter().rev().collect();
    let prefix = if base.prefix && base.radix != 10 {
        format!("{}#", base.radix)
    } else {
        String::new()
    };
    format!("{}{prefix}{digits}", if v < 0 { "-" } else { "" })
}

impl<'a> P<'a> {
    fn skip_ws(&mut self) {
        while self.pos < self.s.len() && self.s[self.pos].is_ascii_whitespace() {
            self.pos += 1;
        }
    }

    fn peek(&self) -> u8 {
        self.s.get(self.pos).copied().unwrap_or(0)
    }

    fn peek_at(&self, n: usize) -> u8 {
        self.s.get(self.pos + n).copied().unwrap_or(0)
    }

    fn eat(&mut self, tok: &str) -> bool {
        if self.src[self.pos..].starts_with(tok) {
            // Avoid matching a prefix of a longer operator where that matters.
            self.pos += tok.len();
            true
        } else {
            false
        }
    }

    fn eat_op(&mut self, tok: &str) -> bool {
        self.skip_ws();
        // Longest-match guard for operators sharing prefixes.
        let rest = &self.src[self.pos..];
        if !rest.starts_with(tok) {
            return false;
        }
        let next = rest[tok.len()..].chars().next();
        let guard = match tok {
            "&" => next == Some('&') || next == Some('='),
            "|" => next == Some('|') || next == Some('='),
            "<" => next == Some('<') || next == Some('='),
            ">" => next == Some('>') || next == Some('='),
            "*" => next == Some('*') || next == Some('='),
            "+" | "-" | "/" | "%" | "^" => next == Some('='),
            "<<" | ">>" | "**" => next == Some('='),
            _ => false,
        };
        if guard {
            return false;
        }
        self.pos += tok.len();
        true
    }

    fn comma(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.assign()?;
        loop {
            self.skip_ws();
            if self.peek() == b',' {
                self.pos += 1;
                let rhs = self.assign()?;
                lhs = ArithExpr::Comma(Box::new(lhs), Box::new(rhs));
            } else {
                return Ok(lhs);
            }
        }
    }

    fn assign(&mut self) -> Result<ArithExpr, String> {
        let lhs = self.ternary()?;
        self.skip_ws();
        let ops: &[(&str, AssignOp)] = &[
            ("**=", AssignOp::Pow),
            ("<<=", AssignOp::Shl),
            (">>=", AssignOp::Shr),
            ("+=", AssignOp::Add),
            ("-=", AssignOp::Sub),
            ("*=", AssignOp::Mul),
            ("/=", AssignOp::Div),
            ("%=", AssignOp::Mod),
            ("&=", AssignOp::And),
            ("^=", AssignOp::Xor),
            ("|=", AssignOp::Or),
            ("=", AssignOp::Set),
        ];
        for (tok, op) in ops {
            let rest = &self.src[self.pos..];
            if rest.starts_with(tok) {
                // `==` is not an assignment.
                if *tok == "=" && rest.starts_with("==") {
                    continue;
                }
                self.pos += tok.len();
                let rhs = self.assign()?;
                return Ok(ArithExpr::Assign(Box::new(lhs), *op, Box::new(rhs)));
            }
        }
        Ok(lhs)
    }

    fn ternary(&mut self) -> Result<ArithExpr, String> {
        let cond = self.log_or()?;
        self.skip_ws();
        if self.peek() == b'?' {
            self.pos += 1;
            let then_e = self.assign()?;
            self.skip_ws();
            if self.peek() != b':' {
                return Err("bad math expression: expected `:'".into());
            }
            self.pos += 1;
            let else_e = self.ternary()?;
            return Ok(ArithExpr::Ternary(
                Box::new(cond),
                Box::new(then_e),
                Box::new(else_e),
            ));
        }
        Ok(cond)
    }

    fn log_or(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.log_and()?;
        while self.eat_op("||") {
            let rhs = self.log_and()?;
            lhs = ArithExpr::Binary(BinOp::LogOr, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn log_and(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.bit_or()?;
        while self.eat_op("&&") {
            let rhs = self.bit_or()?;
            lhs = ArithExpr::Binary(BinOp::LogAnd, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn bit_or(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.bit_xor()?;
        while self.eat_op("|") {
            let rhs = self.bit_xor()?;
            lhs = ArithExpr::Binary(BinOp::BitOr, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn bit_xor(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.bit_and()?;
        while self.eat_op("^") {
            let rhs = self.bit_and()?;
            lhs = ArithExpr::Binary(BinOp::BitXor, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn bit_and(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.equality()?;
        while self.eat_op("&") {
            let rhs = self.equality()?;
            lhs = ArithExpr::Binary(BinOp::BitAnd, Box::new(lhs), Box::new(rhs));
        }
        Ok(lhs)
    }

    fn equality(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.relational()?;
        loop {
            if self.eat_op("==") {
                let rhs = self.relational()?;
                lhs = ArithExpr::Binary(BinOp::Eq, Box::new(lhs), Box::new(rhs));
            } else if self.eat_op("!=") {
                let rhs = self.relational()?;
                lhs = ArithExpr::Binary(BinOp::Ne, Box::new(lhs), Box::new(rhs));
            } else {
                return Ok(lhs);
            }
        }
    }

    fn relational(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.shift()?;
        loop {
            if self.eat_op("<=") {
                let rhs = self.shift()?;
                lhs = ArithExpr::Binary(BinOp::Le, Box::new(lhs), Box::new(rhs));
            } else if self.eat_op(">=") {
                let rhs = self.shift()?;
                lhs = ArithExpr::Binary(BinOp::Ge, Box::new(lhs), Box::new(rhs));
            } else if self.eat_op("<") {
                let rhs = self.shift()?;
                lhs = ArithExpr::Binary(BinOp::Lt, Box::new(lhs), Box::new(rhs));
            } else if self.eat_op(">") {
                let rhs = self.shift()?;
                lhs = ArithExpr::Binary(BinOp::Gt, Box::new(lhs), Box::new(rhs));
            } else {
                return Ok(lhs);
            }
        }
    }

    fn shift(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.additive()?;
        loop {
            if self.eat_op("<<") {
                let rhs = self.additive()?;
                lhs = ArithExpr::Binary(BinOp::Shl, Box::new(lhs), Box::new(rhs));
            } else if self.eat_op(">>") {
                let rhs = self.additive()?;
                lhs = ArithExpr::Binary(BinOp::Shr, Box::new(lhs), Box::new(rhs));
            } else {
                return Ok(lhs);
            }
        }
    }

    fn additive(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.multiplicative()?;
        loop {
            if self.eat_op("+") {
                let rhs = self.multiplicative()?;
                lhs = ArithExpr::Binary(BinOp::Add, Box::new(lhs), Box::new(rhs));
            } else if self.eat_op("-") {
                let rhs = self.multiplicative()?;
                lhs = ArithExpr::Binary(BinOp::Sub, Box::new(lhs), Box::new(rhs));
            } else {
                return Ok(lhs);
            }
        }
    }

    fn multiplicative(&mut self) -> Result<ArithExpr, String> {
        let mut lhs = self.power()?;
        loop {
            if self.eat_op("*") {
                let rhs = self.power()?;
                lhs = ArithExpr::Binary(BinOp::Mul, Box::new(lhs), Box::new(rhs));
            } else if self.eat_op("/") {
                let rhs = self.power()?;
                lhs = ArithExpr::Binary(BinOp::Div, Box::new(lhs), Box::new(rhs));
            } else if self.eat_op("%") {
                let rhs = self.power()?;
                lhs = ArithExpr::Binary(BinOp::Mod, Box::new(lhs), Box::new(rhs));
            } else {
                return Ok(lhs);
            }
        }
    }

    fn power(&mut self) -> Result<ArithExpr, String> {
        let base = self.unary()?;
        if self.eat_op("**") {
            let exp = self.power()?; // right associative
            return Ok(ArithExpr::Binary(BinOp::Pow, Box::new(base), Box::new(exp)));
        }
        Ok(base)
    }

    fn unary(&mut self) -> Result<ArithExpr, String> {
        self.skip_ws();
        if self.eat_op("++") {
            let e = self.unary()?;
            return Ok(ArithExpr::PreInc(Box::new(e), true));
        }
        if self.eat_op("--") {
            let e = self.unary()?;
            return Ok(ArithExpr::PreInc(Box::new(e), false));
        }
        if self.eat_op("!") {
            let e = self.unary()?;
            return Ok(ArithExpr::Unary(UnOp::Not, Box::new(e)));
        }
        if self.eat_op("~") {
            let e = self.unary()?;
            return Ok(ArithExpr::Unary(UnOp::BitNot, Box::new(e)));
        }
        if self.eat_op("+") {
            let e = self.unary()?;
            return Ok(ArithExpr::Unary(UnOp::Pos, Box::new(e)));
        }
        if self.eat_op("-") {
            let e = self.unary()?;
            return Ok(ArithExpr::Unary(UnOp::Neg, Box::new(e)));
        }
        let mut e = self.primary()?;
        self.skip_ws();
        if self.eat_op("++") {
            e = ArithExpr::PostInc(Box::new(e), true);
        } else if self.eat_op("--") {
            e = ArithExpr::PostInc(Box::new(e), false);
        }
        Ok(e)
    }

    fn primary(&mut self) -> Result<ArithExpr, String> {
        self.skip_ws();
        if self.eat("(") {
            let e = self.comma()?;
            self.skip_ws();
            if !self.eat(")") {
                return Err("bad math expression: missing `)'".into());
            }
            return Ok(e);
        }
        let b = self.peek();
        if b.is_ascii_digit() || (b == b'.' && self.peek_at(1).is_ascii_digit()) {
            return self.number();
        }
        if b == b'$' {
            self.pos += 1;
            let c = self.peek();
            if c == b'+' && (self.peek_at(1).is_ascii_alphanumeric() || self.peek_at(1) == b'_') {
                // `$+name` unbraced is-set test (zsh expands it inside arith).
                self.pos += 1;
                let st = self.pos;
                if self.peek().is_ascii_digit() {
                    while self.peek().is_ascii_digit() {
                        self.pos += 1;
                    }
                } else {
                    while self.peek().is_ascii_alphanumeric() || self.peek() == b'_' {
                        self.pos += 1;
                    }
                }
                return Ok(ArithExpr::IsSet(self.src[st..self.pos].to_string()));
            }
            if c.is_ascii_digit() {
                let st = self.pos;
                while self.peek().is_ascii_digit() {
                    self.pos += 1;
                }
                return Ok(ArithExpr::Var(self.src[st..self.pos].to_string(), None));
            }
            if matches!(c, b'?' | b'#' | b'@' | b'*' | b'$' | b'!' | b'-') {
                self.pos += 1;
                return Ok(ArithExpr::Var((c as char).to_string(), None));
            }
            if !(c.is_ascii_alphanumeric() || c == b'_') {
                // Bare `$` (e.g. `$+?`, `$+$`, `$+-` where the is-set test
                // does not trigger): zsh's math lexer yields mypid for `$`
                // and lexes the remainder separately.
                return Ok(ArithExpr::Var("$".to_string(), None));
            }
        }
        if b == b'?' || b == b'#' {
            // Bare `?` and `#` are operands in zsh arithmetic: the last
            // exit status and the positional count. The ternary `?` is
            // consumed at the ternary level and never reaches here.
            self.pos += 1;
            return Ok(ArithExpr::Var((b as char).to_string(), None));
        }
        let start = self.pos;
        if self.peek().is_ascii_alphabetic() || self.peek() == b'_' {
            self.pos += 1;
            while self.peek().is_ascii_alphanumeric() || self.peek() == b'_' {
                self.pos += 1;
            }
            let name = self.src[start..self.pos].to_string();
            self.skip_ws();
            if self.peek() == b'(' {
                if name == "rand48" {
                    let start = self.pos + 1;
                    let end = self.src[start..]
                        .find(')')
                        .map(|i| start + i)
                        .ok_or("bad math expression: missing `)'")?;
                    let parameter = self.src[start..end].trim();
                    self.pos = end + 1;
                    return Ok(ArithExpr::Rand48(
                        (!parameter.is_empty()).then(|| parameter.to_owned()),
                    ));
                }
                // Math function call: name(arg, ...)
                self.pos += 1;
                let mut fargs = Vec::new();
                self.skip_ws();
                if self.peek() != b')' {
                    loop {
                        fargs.push(self.assign()?);
                        self.skip_ws();
                        if self.peek() == b',' {
                            self.pos += 1;
                            continue;
                        }
                        break;
                    }
                }
                self.skip_ws();
                if !self.eat(")") {
                    return Err("bad math expression: missing `)'".into());
                }
                return Ok(ArithExpr::MathFunc(name, fargs));
            }
            let mut sub = None;
            if self.peek() == b'[' {
                self.pos += 1;
                let inner = self.comma()?;
                self.skip_ws();
                if !self.eat("]") {
                    return Err("bad math expression: missing `]'".into());
                }
                sub = Some(Box::new(inner));
            }
            return Ok(ArithExpr::Var(name, sub));
        }
        Err(format!(
            "bad math expression: operand expected at `{}'",
            &self.src[self.pos..]
        ))
    }

    fn number(&mut self) -> Result<ArithExpr, String> {
        let start = self.pos;
        // Floating point: [digits].digits[e[+-]digits]
        if self.peek() == b'.' {
            self.pos += 1;
            while self.peek().is_ascii_digit() {
                self.pos += 1;
            }
            self.scan_exponent();
            let text = &self.src[start..self.pos];
            let v: f64 = text
                .parse()
                .map_err(|_| "bad floating point number".to_string())?;
            return Ok(ArithExpr::Float(v));
        }
        if self.peek() == b'0' && (self.peek_at(1) == b'x' || self.peek_at(1) == b'X') {
            self.pos += 2;
            while self.peek().is_ascii_hexdigit() {
                self.pos += 1;
            }
            let v = i64::from_str_radix(&self.src[start + 2..self.pos], 16)
                .map_err(|_| "bad hex number".to_string())?;
            return Ok(ArithExpr::Num(v));
        }
        if self.peek() == b'0' && (self.peek_at(1) == b'b' || self.peek_at(1) == b'B') {
            self.pos += 2;
            while self.peek() == b'0' || self.peek() == b'1' {
                self.pos += 1;
            }
            let v = i64::from_str_radix(&self.src[start + 2..self.pos], 2)
                .map_err(|_| "bad binary number".to_string())?;
            return Ok(ArithExpr::Num(v));
        }
        while self.peek().is_ascii_digit() {
            self.pos += 1;
        }
        // Floating point like 1.5 or 1e3.
        if self.peek() == b'.'
            || ((self.peek() == b'e' || self.peek() == b'E')
                && (self.peek_at(1).is_ascii_digit()
                    || ((self.peek_at(1) == b'+' || self.peek_at(1) == b'-')
                        && self.peek_at(2).is_ascii_digit())))
        {
            if self.peek() == b'.' {
                self.pos += 1;
                while self.peek().is_ascii_digit() {
                    self.pos += 1;
                }
            }
            self.scan_exponent();
            let text = &self.src[start..self.pos];
            let v: f64 = text
                .parse()
                .map_err(|_| "bad floating point number".to_string())?;
            return Ok(ArithExpr::Float(v));
        }
        // base#number
        if self.peek() == b'#' {
            let base: u32 = self.src[start..self.pos].parse().unwrap_or(10);
            self.pos += 1;
            let nstart = self.pos;
            while self.peek().is_ascii_alphanumeric() || self.peek() == b'@' || self.peek() == b'_'
            {
                self.pos += 1;
            }
            let digits = &self.src[nstart..self.pos];
            let mut v: i64 = 0;
            for c in digits.chars() {
                let d = if c.is_ascii_digit() {
                    c as u32 - '0' as u32
                } else if c.is_ascii_uppercase() {
                    c as u32 - 'A' as u32 + 10
                } else if c.is_ascii_lowercase() {
                    if base <= 36 {
                        c as u32 - 'a' as u32 + 10
                    } else {
                        c as u32 - 'a' as u32 + 36
                    }
                } else {
                    continue;
                };
                if base < 2 || base > 64 || d >= base {
                    return Err(format!("bad number in base {base}"));
                }
                v = v.wrapping_mul(base as i64).wrapping_add(d as i64);
            }
            return Ok(ArithExpr::Num(v));
        }
        let text = &self.src[start..self.pos];
        let v: i64 = text.parse().map_err(|_| "bad number".to_string())?;
        Ok(ArithExpr::Num(v))
    }

    fn scan_exponent(&mut self) {
        if self.peek() == b'e' || self.peek() == b'E' {
            let mut p = 1;
            if self.peek_at(1) == b'+' || self.peek_at(1) == b'-' {
                p = 2;
            }
            if self.peek_at(p).is_ascii_digit() {
                self.pos += 1 + p;
                while self.peek().is_ascii_digit() {
                    self.pos += 1;
                }
            }
        }
    }
}

// ---------------- Evaluation ----------------

#[derive(Clone, Copy, Debug)]
pub enum Num {
    Int(i64),
    Float(f64),
}

impl Num {
    pub fn to_f64(self) -> f64 {
        match self {
            Num::Int(n) => n as f64,
            Num::Float(f) => f,
        }
    }
    pub fn to_i64(self) -> i64 {
        match self {
            Num::Int(n) => n,
            Num::Float(f) => f as i64,
        }
    }
    pub fn is_zero(self) -> bool {
        match self {
            Num::Int(n) => n == 0,
            Num::Float(f) => f == 0.0,
        }
    }
    pub fn to_zsh_string(self) -> String {
        match self {
            Num::Int(n) => n.to_string(),
            Num::Float(f) => fmt_zsh_float(f),
        }
    }
}

/// zsh prints arithmetic floats with C `%g`-like 17-digit precision, keeping
/// a trailing `.` for integral values (`3.`).
pub fn fmt_zsh_float(f: f64) -> String {
    if f.is_nan() {
        return "NaN".into();
    }
    if f.is_infinite() {
        return if f > 0.0 { "Inf".into() } else { "-Inf".into() };
    }
    if f == 0.0 {
        return if f.is_sign_negative() {
            "-0.".into()
        } else {
            "0.".into()
        };
    }
    // Use the rounded exponent to choose %g notation. Computing the
    // mantissa with division can round twice or underflow for subnormals.
    let scientific = format!("{f:.16e}");
    let (mantissa, exponent) = scientific.split_once('e').unwrap();
    let e = exponent.parse::<i32>().unwrap();
    if e < -4 || e >= 17 {
        let m = mantissa.trim_end_matches('0').trim_end_matches('.');
        return format!("{}e{}{:02}", m, if e < 0 { '-' } else { '+' }, e.abs());
    }
    let decimals = (16 - e).max(0) as usize;
    let mut s = format!("{:.*}", decimals, f);
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
    } else {
        s.push('.');
    }
    s
}

pub fn eval(shell: &mut Shell, e: &ArithExpr) -> Result<Num, String> {
    eval_depth(shell, e, 0)
}

fn eval_depth(shell: &mut Shell, e: &ArithExpr, depth: usize) -> Result<Num, String> {
    if depth > 20 {
        return Err("bad math expression: too much recursion".into());
    }
    match e {
        ArithExpr::Num(n) => Ok(Num::Int(*n)),
        ArithExpr::Float(f) => Ok(Num::Float(*f)),
        ArithExpr::Var(name, sub) => read_var(shell, name, sub.as_deref(), depth),
        ArithExpr::IsSet(name) => {
            // Mirror the word-level `${+name}`/`$+name` semantics: an
            // all-digit name is a positional parameter (0 is `$0`, always
            // set); anything else is set iff the variable exists.
            let is_set = if !name.is_empty() && name.chars().all(|c| c.is_ascii_digit()) {
                let idx: usize = name.parse().unwrap_or(0);
                if idx == 0 {
                    true
                } else {
                    shell.positional.get(idx - 1).is_some()
                }
            } else {
                shell.get_var(name).is_some()
            };
            Ok(Num::Int(if is_set { 1 } else { 0 }))
        }
        ArithExpr::Unary(op, a) => {
            let v = eval_depth(shell, a, depth)?;
            Ok(match op {
                UnOp::Neg => match v {
                    Num::Int(n) => Num::Int(n.wrapping_neg()),
                    Num::Float(f) => Num::Float(-f),
                },
                UnOp::Pos => v,
                UnOp::Not => Num::Int(if v.is_zero() { 1 } else { 0 }),
                UnOp::BitNot => Num::Int(!v.to_i64()),
            })
        }
        ArithExpr::Binary(op, a, b) => {
            match op {
                BinOp::LogAnd => {
                    let l = eval_depth(shell, a, depth)?;
                    if l.is_zero() {
                        return Ok(Num::Int(0));
                    }
                    let r = eval_depth(shell, b, depth)?;
                    return Ok(Num::Int(if r.is_zero() { 0 } else { 1 }));
                }
                BinOp::LogOr => {
                    let l = eval_depth(shell, a, depth)?;
                    if !l.is_zero() {
                        return Ok(Num::Int(1));
                    }
                    let r = eval_depth(shell, b, depth)?;
                    return Ok(Num::Int(if r.is_zero() { 0 } else { 1 }));
                }
                _ => {}
            }
            let l = eval_depth(shell, a, depth)?;
            let r = eval_depth(shell, b, depth)?;
            apply_binop(*op, l, r)
        }
        ArithExpr::Ternary(c, t, f) => {
            let cv = eval_depth(shell, c, depth)?;
            if !cv.is_zero() {
                eval_depth(shell, t, depth)
            } else {
                eval_depth(shell, f, depth)
            }
        }
        ArithExpr::Assign(lhs, op, rhs) => {
            let r = eval_depth(shell, rhs, depth)?;
            let newv = if *op == AssignOp::Set {
                r
            } else {
                let cur = eval_depth(shell, lhs, depth)?;
                let bin = match op {
                    AssignOp::Set => BinOp::Add,
                    AssignOp::Add => BinOp::Add,
                    AssignOp::Sub => BinOp::Sub,
                    AssignOp::Mul => BinOp::Mul,
                    AssignOp::Div => BinOp::Div,
                    AssignOp::Mod => BinOp::Mod,
                    AssignOp::Shl => BinOp::Shl,
                    AssignOp::Shr => BinOp::Shr,
                    AssignOp::And => BinOp::BitAnd,
                    AssignOp::Xor => BinOp::BitXor,
                    AssignOp::Or => BinOp::BitOr,
                    AssignOp::Pow => BinOp::Pow,
                };
                apply_binop(bin, cur, r)?
            };
            write_lvalue(shell, lhs, newv)?;
            Ok(newv)
        }
        ArithExpr::PreInc(lhs, inc) => {
            let cur = eval_depth(shell, lhs, depth)?;
            let nv = step(cur, *inc);
            write_lvalue(shell, lhs, nv)?;
            Ok(nv)
        }
        ArithExpr::PostInc(lhs, inc) => {
            let cur = eval_depth(shell, lhs, depth)?;
            let nv = step(cur, *inc);
            write_lvalue(shell, lhs, nv)?;
            Ok(cur)
        }
        ArithExpr::Comma(a, b) => {
            eval_depth(shell, a, depth)?;
            eval_depth(shell, b, depth)
        }
        ArithExpr::MathFunc(name, fargs) => {
            require_math_function(shell, name)?;
            let mut vals = Vec::with_capacity(fargs.len());
            for a in fargs {
                vals.push(eval_depth(shell, a, depth)?);
            }
            eval_math_func(shell, name, &vals)
        }
        ArithExpr::Rand48(parameter) => {
            require_math_function(shell, "rand48")?;
            eval_rand48(shell, parameter.as_deref())
        }
    }
}

fn require_math_function(shell: &mut Shell, name: &str) -> Result<(), String> {
    use crate::module_features::{math_function_defined, FeatureAutoload::*};

    if math_function_defined(shell, name) {
        return Ok(());
    }
    match shell.load_autoloaded_feature('f', name) {
        Loaded => Ok(()),
        Absent => Err(format!("unknown function: {name}")),
        Unavailable(message) | Undefined(message) => Err(message),
    }
}

fn eval_math_func(shell: &mut Shell, name: &str, args: &[Num]) -> Result<Num, String> {
    let valid_arity = match name {
        "abs" | "acos" | "acosh" | "asin" | "asinh" | "atanh" | "cbrt" | "ceil" | "cos"
        | "cosh" | "erf" | "erfc" | "exp" | "expm1" | "fabs" | "float" | "floor" | "gamma"
        | "ilogb" | "int" | "j0" | "j1" | "lgamma" | "log" | "log10" | "log1p" | "log2"
        | "logb" | "rint" | "sin" | "sinh" | "sqrt" | "tan" | "tanh" | "y0" | "y1" => {
            args.len() == 1
        }
        "copysign" | "fmod" | "hypot" | "jn" | "yn" | "ldexp" | "scalb" | "nextafter" => {
            args.len() == 2
        }
        "atan" => (1..=2).contains(&args.len()),
        "signgam" => args.is_empty(),
        _ => true,
    };
    if !valid_arity {
        return Err(format!("wrong number of arguments: {name}"));
    }
    let f = |i: usize| args.get(i).map(|n| n.to_f64()).unwrap_or(0.0);
    let n = |i: usize| args[i].to_i64() as libc::c_int;
    Ok(match name {
        "abs" => match args.first().copied().unwrap_or(Num::Int(0)) {
            Num::Int(v) => Num::Int(v.wrapping_abs()),
            Num::Float(v) => Num::Float(v.abs()),
        },
        "int" => Num::Int(f(0) as i64),
        "float" => Num::Float(f(0)),
        "sqrt" => Num::Float(f(0).sqrt()),
        "cbrt" => Num::Float(f(0).cbrt()),
        "log" => Num::Float(f(0).ln()),
        "log10" => Num::Float(f(0).log10()),
        "exp" => Num::Float(f(0).exp()),
        "expm1" => Num::Float(f(0).exp_m1()),
        "sin" => Num::Float(f(0).sin()),
        "cos" => Num::Float(f(0).cos()),
        "tan" => Num::Float(f(0).tan()),
        "asin" => Num::Float(f(0).asin()),
        "acos" => Num::Float(f(0).acos()),
        "atan" if args.len() == 2 => Num::Float(f(0).atan2(f(1))),
        "atan" => Num::Float(f(0).atan()),
        "atan2" => Num::Float(f(0).atan2(f(1))),
        "sinh" => Num::Float(f(0).sinh()),
        "cosh" => Num::Float(f(0).cosh()),
        "tanh" => Num::Float(f(0).tanh()),
        "asinh" => Num::Float(f(0).asinh()),
        "acosh" => Num::Float(f(0).acosh()),
        "atanh" => Num::Float(f(0).atanh()),
        "log1p" => Num::Float(f(0).ln_1p()),
        "log2" => Num::Float(f(0).log2()),
        "logb" => Num::Float(unsafe { libm::logb(f(0)) }),
        "ilogb" => Num::Int(i64::from(unsafe { libm::ilogb(f(0)) })),
        "floor" => Num::Float(f(0).floor()),
        "ceil" => Num::Float(f(0).ceil()),
        "round" => Num::Float(f(0).round()),
        "rint" => Num::Float(unsafe { libm::rint(f(0)) }),
        "hypot" => Num::Float(f(0).hypot(f(1))),
        "fmod" => Num::Float(f(0) % f(1)),
        "copysign" => Num::Float(f(0).copysign(f(1))),
        "fabs" => Num::Float(f(0).abs()),
        "gamma" => Num::Float(unsafe { libm::tgamma(f(0)) }),
        "lgamma" => Num::Float(unsafe { libm::lgamma_r(f(0), &mut shell.gamma_sign) }),
        "signgam" => Num::Int(i64::from(shell.gamma_sign)),
        "erf" => Num::Float(unsafe { libm::erf(f(0)) }),
        "erfc" => Num::Float(unsafe { libm::erfc(f(0)) }),
        "j0" => Num::Float(unsafe { libm::j0(f(0)) }),
        "j1" => Num::Float(unsafe { libm::j1(f(0)) }),
        "jn" => Num::Float(unsafe { libm::jn(n(0), f(1)) }),
        "y0" => Num::Float(unsafe { libm::y0(f(0)) }),
        "y1" => Num::Float(unsafe { libm::y1(f(0)) }),
        "yn" => Num::Float(unsafe { libm::yn(n(0), f(1)) }),
        "ldexp" | "scalb" => Num::Float(unsafe { libm::ldexp(f(0), n(1)) }),
        "nextafter" => Num::Float(unsafe { libm::nextafter(f(0), f(1)) }),
        "pow" => Num::Float(f(0).powf(f(1))),
        "rand" => Num::Int(shell.random() as i64),
        "systell" => Num::Int(unsafe {
            libc::lseek(
                args.first().map(|n| n.to_i64()).unwrap_or(0) as i32,
                0,
                libc::SEEK_CUR,
            ) as i64
        }),
        "srand" => {
            shell.random_state = (f(0) as u64) | 1;
            Num::Int(0)
        }
        _ => return Err(format!("unknown function: {name}")),
    })
}

fn eval_rand48(shell: &mut Shell, parameter: Option<&str>) -> Result<Num, String> {
    let seed = if let Some(name) = parameter {
        if !crate::parser::is_ident(name) {
            return Err(format!("not an identifier: {name}"));
        }
        if shell.get_var(name).is_some_and(|var| var.readonly) {
            return Err(format!("{name}: read-only variable"));
        }
        let value = shell.get_str(name);
        (|| {
            let hex = value.get(..12)?;
            if !hex.bytes().all(|b| b.is_ascii_hexdigit()) {
                return None;
            }
            let low = u64::from_str_radix(&hex[..4], 16).ok()?;
            let middle = u64::from_str_radix(&hex[4..8], 16).ok()?;
            let high = u64::from_str_radix(&hex[8..], 16).ok()?;
            Some(low | (middle << 16) | (high << 32))
        })()
    } else {
        shell.rand48_state
    };
    let seed = seed.unwrap_or_else(|| {
        u64::from(shell.random())
            | (u64::from(shell.random()) << 16)
            | (u64::from(shell.random()) << 32)
    });
    const MODULUS: u64 = 1 << 48;
    let state = seed.wrapping_mul(0x5deece66d).wrapping_add(0xb) & (MODULUS - 1);
    if let Some(name) = parameter {
        shell.set_scalar(
            name,
            format!(
                "{:04x}{:04x}{:04x}",
                state & 0xffff,
                (state >> 16) & 0xffff,
                state >> 32
            ),
        );
    } else {
        shell.rand48_state = Some(state);
    }
    Ok(Num::Float(state as f64 / MODULUS as f64))
}

fn step(v: Num, inc: bool) -> Num {
    match v {
        Num::Int(n) => Num::Int(if inc {
            n.wrapping_add(1)
        } else {
            n.wrapping_sub(1)
        }),
        Num::Float(f) => Num::Float(if inc { f + 1.0 } else { f - 1.0 }),
    }
}

fn int_pow(mut base: i64, exp: i64) -> i64 {
    let mut acc: i64 = 1;
    let mut b = exp.max(0) as u64;
    while b > 0 {
        if b & 1 == 1 {
            acc = acc.wrapping_mul(base);
        }
        base = base.wrapping_mul(base);
        b >>= 1;
    }
    acc
}

fn apply_binop(op: BinOp, l: Num, r: Num) -> Result<Num, String> {
    if let (Num::Int(a), Num::Int(b)) = (l, r) {
        let v = match op {
            BinOp::Add => i64::wrapping_add(a, b),
            BinOp::Sub => i64::wrapping_sub(a, b),
            BinOp::Mul => i64::wrapping_mul(a, b),
            BinOp::Div => {
                if b == 0 {
                    return Err("division by zero".into());
                }
                a.wrapping_div(b)
            }
            BinOp::Mod => {
                if b == 0 {
                    return Err("division by zero".into());
                }
                a.wrapping_rem(b)
            }
            BinOp::Pow => int_pow(a, b),
            BinOp::Shl => a.wrapping_shl(b as u32),
            BinOp::Shr => a.wrapping_shr(b as u32),
            BinOp::Lt => (a < b) as i64,
            BinOp::Le => (a <= b) as i64,
            BinOp::Gt => (a > b) as i64,
            BinOp::Ge => (a >= b) as i64,
            BinOp::Eq => (a == b) as i64,
            BinOp::Ne => (a != b) as i64,
            BinOp::BitAnd => a & b,
            BinOp::BitXor => a ^ b,
            BinOp::BitOr => a | b,
            BinOp::LogAnd => ((a != 0) && (b != 0)) as i64,
            BinOp::LogOr => ((a != 0) || (b != 0)) as i64,
        };
        return Ok(Num::Int(v));
    }
    let (a, b) = (l.to_f64(), r.to_f64());
    let v = match op {
        BinOp::Add => Num::Float(a + b),
        BinOp::Sub => Num::Float(a - b),
        BinOp::Mul => Num::Float(a * b),
        BinOp::Div => {
            if b == 0.0 {
                return Err("division by zero".into());
            }
            Num::Float(a / b)
        }
        BinOp::Mod => Num::Float(a % b),
        BinOp::Pow => Num::Float(a.powf(b)),
        BinOp::Shl => Num::Int((a as i64).wrapping_shl(b as u32)),
        BinOp::Shr => Num::Int((a as i64).wrapping_shr(b as u32)),
        BinOp::Lt => Num::Int((a < b) as i64),
        BinOp::Le => Num::Int((a <= b) as i64),
        BinOp::Gt => Num::Int((a > b) as i64),
        BinOp::Ge => Num::Int((a >= b) as i64),
        BinOp::Eq => Num::Int((a == b) as i64),
        BinOp::Ne => Num::Int((a != b) as i64),
        BinOp::BitAnd => Num::Int((a as i64) & (b as i64)),
        BinOp::BitXor => Num::Int((a as i64) ^ (b as i64)),
        BinOp::BitOr => Num::Int((a as i64) | (b as i64)),
        BinOp::LogAnd => Num::Int(((a != 0.0) && (b != 0.0)) as i64),
        BinOp::LogOr => Num::Int(((a != 0.0) || (b != 0.0)) as i64),
    };
    Ok(v)
}

fn to_int(s: &str) -> Option<i64> {
    let t = s.trim();
    if t.is_empty() {
        return Some(0);
    }
    if let Some(h) = t.strip_prefix("0x").or_else(|| t.strip_prefix("0X")) {
        return i64::from_str_radix(h, 16).ok();
    }
    t.parse::<i64>().ok()
}

fn to_num(s: &str) -> Option<Num> {
    let t = s.trim();
    if t.is_empty() {
        return Some(Num::Int(0));
    }
    if let Some(n) = to_int(t) {
        return Some(Num::Int(n));
    }
    if t.contains('.') || t.contains('e') || t.contains('E') {
        if let Ok(f) = t.parse::<f64>() {
            return Some(Num::Float(f));
        }
    }
    None
}

fn read_var(
    shell: &mut Shell,
    name: &str,
    sub: Option<&ArithExpr>,
    depth: usize,
) -> Result<Num, String> {
    // Special parameters usable inside arithmetic.
    if name.chars().all(|c| c.is_ascii_digit()) && !name.is_empty() {
        let idx: usize = name.parse().unwrap_or(0);
        let raw = shell
            .positional
            .get(idx.wrapping_sub(1))
            .cloned()
            .unwrap_or_default();
        if let Some(n) = to_num(&raw) {
            return Ok(n);
        }
        return match parse(&raw) {
            Ok(expr) => eval_depth(shell, &expr, depth + 1),
            Err(_) => Ok(Num::Int(0)),
        };
    }
    match name {
        "?" => return Ok(Num::Int(shell.last_status as i64)),
        "#" => return Ok(Num::Int(shell.positional.len() as i64)),
        "$" => return Ok(Num::Int(shell.pid as i64)),
        "!" => return Ok(Num::Int(shell.last_bg_pid.unwrap_or(0) as i64)),
        "@" | "*" => {
            let raw = shell.positional.first().cloned().unwrap_or_default();
            return Ok(to_num(&raw).unwrap_or(Num::Int(0)));
        }
        "-" => return Ok(Num::Int(0)),
        _ => {}
    }
    shell.load_autoloaded_parameter(name)?;
    // An arithmetic reference realizes a zsh/watch autoload stub.
    shell.watch_realize_named(name);
    let lookup = shell.get_var(name);
    if let Some(crate::module_parameter::ModuleParameter::Clock(clock)) =
        lookup.and_then(|v| v.module_parameter)
    {
        use crate::datetime::ClockParameter;
        match clock {
            ClockParameter::Seconds if sub.is_none() => {
                return Ok(Num::Int(crate::datetime::now().0));
            }
            ClockParameter::Realtime if sub.is_none() => {
                let (seconds, nanos) = crate::datetime::now();
                return Ok(Num::Float(seconds as f64 + f64::from(nanos) * 1e-9));
            }
            ClockParameter::Time => {
                let index = if let Some(sub) = sub {
                    eval_depth(shell, sub, depth)?.to_i64()
                } else if shell.options.ksh_arrays {
                    0
                } else {
                    return Err("epochtime: array subscript required".into());
                };
                let (seconds, nanos) = crate::datetime::now();
                let value = match (shell.options.ksh_arrays, index) {
                    (false, -2 | 1) | (true, -2 | 0) => seconds,
                    (false, -1 | 2) | (true, -1 | 1) => i64::from(nanos),
                    _ => 0,
                };
                return Ok(Num::Int(value));
            }
            _ => {}
        }
    }
    // Fast path: plain scalar (or first array element) that is already numeric.
    if sub.is_none() {
        if let Some(v) = lookup {
            if v.float_fmt.is_some() {
                if let VarValue::Scalar(s) = &v.value {
                    if let Ok(f) = s.trim().parse::<f64>() {
                        return Ok(Num::Float(f));
                    }
                }
            }
            match &v.value {
                VarValue::Scalar(s) => {
                    if let Some(n) = to_num(s) {
                        return Ok(n);
                    }
                }
                VarValue::Array(a) => {
                    if let Some(first) = a.first() {
                        if let Some(n) = to_num(first) {
                            return Ok(n);
                        }
                    }
                }
                _ => {}
            }
        }
    }
    let var = match lookup {
        Some(v) => v.clone(),
        None => {
            if name == "RANDOM" {
                return Ok(Num::Int(shell.random() as i64));
            }
            if name == "SECONDS" {
                return Ok(Num::Int(shell.start_time.elapsed().as_secs() as i64));
            }
            return Ok(Num::Int(0));
        }
    };
    let raw: String = match (var.current_value(shell).as_ref(), sub) {
        (VarValue::Scalar(s), None) => s.clone(),
        (VarValue::Scalar(s), Some(idx)) => {
            let i = eval_depth(shell, idx, depth)?.to_i64();
            let chars: Vec<char> = s.chars().collect();
            let pos = if i <= 0 { 0 } else { i as usize - 1 };
            chars.get(pos).map(|c| c.to_string()).unwrap_or_default()
        }
        (VarValue::Array(a), None) => a.first().cloned().unwrap_or_default(),
        (VarValue::Array(a), Some(idx)) => {
            let i = eval_depth(shell, idx, depth)?.to_i64();
            if shell.options.ksh_arrays {
                a.get(i.max(0) as usize).cloned().unwrap_or_default()
            } else if i == 0 {
                a.first().cloned().unwrap_or_default()
            } else {
                a.get(i as usize - 1).cloned().unwrap_or_default()
            }
        }
        (VarValue::Assoc(m), Some(idx)) => {
            let key = key_string(shell, idx, depth)?;
            m.iter()
                .find(|(k, _)| *k == key)
                .map(|(_, v)| v.clone())
                .unwrap_or_default()
        }
        (VarValue::Assoc(_), None) => String::new(),
    };
    if var.float_fmt.is_some() {
        if let Ok(f) = raw.trim().parse::<f64>() {
            return Ok(Num::Float(f));
        }
    }
    if let Some(n) = to_num(&raw) {
        return Ok(n);
    }
    // zsh recursively evaluates non-numeric variable contents as expressions.
    match parse(&raw) {
        Ok(expr) => eval_depth(shell, &expr, depth + 1),
        Err(_) => Ok(Num::Int(0)),
    }
}

fn key_string(shell: &mut Shell, e: &ArithExpr, depth: usize) -> Result<String, String> {
    match e {
        ArithExpr::Var(n, None) => Ok(n.clone()),
        ArithExpr::Num(n) => Ok(n.to_string()),
        _ => Ok(eval_depth(shell, e, depth)?.to_zsh_string()),
    }
}

/// How an arithmetic assignment stores its value: integer parameters keep
/// the number, other parameters use the current output base when one is set.
fn lvalue_text(shell: &Shell, name: &str, value: Num) -> String {
    let integer = shell.get_var(name).is_some_and(|v| v.integer);
    if !integer {
        if let Some(base) = shell.arith_output_base {
            return format_output(value, base);
        }
    }
    value.to_zsh_string()
}

fn write_lvalue(shell: &mut Shell, lhs: &ArithExpr, value: Num) -> Result<(), String> {
    if let ArithExpr::Var(name, _) = lhs {
        shell.load_autoloaded_parameter(name)?;
        shell.watch_realize_named(name);
        if shell.get_var(name).is_some_and(|var| var.readonly) {
            return Err(format!("{name}: read-only variable"));
        }
    }
    match lhs {
        ArithExpr::Var(name, None) => {
            let s = lvalue_text(shell, name, value);
            let is_assoc = matches!(
                shell.get_var(name).map(|v| &v.value),
                Some(VarValue::Assoc(_))
            );
            if is_assoc {
                shell.set_scalar(name, s);
            } else {
                let is_array = matches!(
                    shell.get_var(name).map(|v| &v.value),
                    Some(VarValue::Array(_))
                );
                if is_array {
                    if let Some(VarValue::Array(a)) = shell.get_var(name).map(|v| v.value.clone()) {
                        let mut a = a;
                        if a.is_empty() {
                            a.push(s);
                        } else {
                            a[0] = s;
                        }
                        shell.set_array(name, a);
                    }
                } else {
                    shell.set_scalar(name, s);
                }
            }
            Ok(())
        }
        ArithExpr::Var(name, Some(sub)) => {
            let idx = eval_depth(shell, sub, 0)?;
            match shell.get_var(name).map(|v| v.value.clone()) {
                Some(VarValue::Assoc(mut m)) => {
                    let key = key_string(shell, sub, 0)?;
                    let val = lvalue_text(shell, name, value);
                    if let Some(entry) = m.iter_mut().find(|(k, _)| *k == key) {
                        entry.1 = val;
                    } else {
                        m.push((key, val));
                    }
                    shell.set_var(name, VarValue::Assoc(m));
                }
                Some(VarValue::Array(mut a)) => {
                    let idx = idx.to_i64();
                    let pos = if shell.options.ksh_arrays {
                        idx.max(0) as usize
                    } else if idx <= 0 {
                        0
                    } else {
                        idx as usize - 1
                    };
                    while a.len() <= pos {
                        a.push(String::new());
                    }
                    a[pos] = lvalue_text(shell, name, value);
                    shell.set_array(name, a);
                }
                Some(VarValue::Scalar(s)) => {
                    let mut chars: Vec<char> = s.chars().collect();
                    let idx = idx.to_i64();
                    let pos = if idx <= 0 { 0 } else { idx as usize - 1 };
                    while chars.len() <= pos {
                        chars.push(' ');
                    }
                    let n = value.to_i64();
                    chars[pos] = char::from_digit((n.rem_euclid(10)) as u32, 10).unwrap_or('0');
                    shell.set_scalar(name, chars.into_iter().collect::<String>());
                }
                None => {
                    let mut a = Vec::new();
                    let idx = idx.to_i64();
                    let pos = if idx <= 0 { 0 } else { idx as usize - 1 };
                    while a.len() <= pos {
                        a.push(String::new());
                    }
                    a[pos] = lvalue_text(shell, name, value);
                    shell.set_array(name, a);
                }
            }
            Ok(())
        }
        _ => Err("bad math expression: not an lvalue".into()),
    }
}

/// Evaluate an arithmetic expression to an integer (truncating floats), for
/// subscripts, offsets and other integer-only contexts.
pub fn eval_str(shell: &mut Shell, s: &str) -> Result<i64, String> {
    let e = parse(s)?;
    Ok(eval(shell, &e)?.to_i64())
}

/// Evaluate with an output base active for assignments in the expression.
pub fn eval_with_base(
    shell: &mut Shell,
    e: &ArithExpr,
    base: Option<OutputBase>,
) -> Result<Num, String> {
    let saved = shell.arith_output_base;
    shell.arith_output_base = base;
    let result = eval(shell, e);
    shell.arith_output_base = saved;
    result
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::Shell;

    fn ev(s: &str) -> i64 {
        let mut sh = Shell::new();
        eval_str(&mut sh, s).unwrap()
    }

    #[test]
    fn basic() {
        assert_eq!(ev("1+2*3"), 7);
        assert_eq!(ev("(1+2)*3"), 9);
        assert_eq!(ev("2**10"), 1024);
        assert_eq!(ev("1 << 4"), 16);
        assert_eq!(ev("7 / 2"), 3);
        assert_eq!(ev("7 % 2"), 1);
        assert_eq!(ev("1 ? 10 : 20"), 10);
        assert_eq!(ev("0 ? 10 : 20"), 20);
        assert_eq!(ev("0x10 + 1"), 17);
        assert_eq!(ev("0b101"), 5);
        assert_eq!(ev("16#ff"), 255);
        // zsh treats leading zeros as decimal, not C octal.
        assert_eq!(ev("017 + 1"), 18);
        assert_eq!(ev("08"), 8);
    }

    #[test]
    fn output_base() {
        let mut sh = Shell::new();
        let render = |sh: &mut Shell, s: &str| {
            let (expr, base) = parse_with_base(s).unwrap();
            format_output(eval(sh, &expr).unwrap(), base.unwrap())
        };
        assert_eq!(render(&mut sh, "[#16] 255"), "16#FF");
        assert_eq!(render(&mut sh, "[##16] 255"), "FF");
        assert_eq!(render(&mut sh, "[##8] 255"), "377");
        assert_eq!(render(&mut sh, "[#36] 1295"), "36#ZZ");
        assert_eq!(render(&mut sh, "[#10] 255"), "255");
        assert_eq!(render(&mut sh, "[#16] -255"), "-16#FF");
        assert_eq!(render(&mut sh, "[#16] 255 + [#8] 8"), "8#407");
        assert_eq!(render(&mut sh, "[#16] 255.5"), "16#FF");
        assert!(parse_with_base("[#1] 255").is_err());
        assert!(parse_with_base("[#37] 255").is_err());
    }

    #[test]
    fn vars() {
        let mut sh = Shell::new();
        sh.set_scalar("x", "5");
        assert_eq!(eval_str(&mut sh, "x * 2").unwrap(), 10);
        assert_eq!(eval_str(&mut sh, "x += 3").unwrap(), 8);
        assert_eq!(sh.get_str("x"), "8");
        assert_eq!(eval_str(&mut sh, "x++").unwrap(), 8);
        assert_eq!(sh.get_str("x"), "9");
        assert_eq!(eval_str(&mut sh, "++x").unwrap(), 10);
    }

    #[test]
    fn arr() {
        let mut sh = Shell::new();
        sh.set_array("a", vec!["10".into(), "20".into()]);
        assert_eq!(eval_str(&mut sh, "a[1]").unwrap(), 10);
        assert_eq!(eval_str(&mut sh, "a[2]").unwrap(), 20);
        eval_str(&mut sh, "a[2] = 99").unwrap();
        assert_eq!(
            sh.get_var("a").map(|v| v.value.as_scalar()).unwrap(),
            "10 99"
        );
    }

    #[test]
    fn logical_shortcircuit() {
        let mut sh = Shell::new();
        sh.set_scalar("called", "0");
        assert_eq!(eval_str(&mut sh, "0 && called++").unwrap(), 0);
        assert_eq!(sh.get_str("called"), "0");
        assert_eq!(eval_str(&mut sh, "1 || called++").unwrap(), 1);
        assert_eq!(sh.get_str("called"), "0");
    }
}
