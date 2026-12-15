//! Abstract syntax tree for rsh.
//!
//! The tree is intentionally close to the shell grammar: lists of and-or
//! pipelines, each pipeline a vector of commands, each command either a
//! simple command or a compound construct.

/// A sequence of and-or lists separated by `;`, `&` or newlines.
pub type List = Vec<ListItem>;

#[derive(Debug, Clone)]
pub struct ListItem {
    pub and_or: AndOr,
    pub background: bool,
    /// 0 for `&`, 1 for `&|` (disown), 2 for `&!` (disown and continue).
    pub disown: u8,
}

#[derive(Debug, Clone)]
pub struct AndOr {
    pub first: Pipeline,
    pub rest: Vec<(AndOrOp, Pipeline)>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum AndOrOp {
    And,
    Or,
}

#[derive(Debug, Clone)]
pub struct Pipeline {
    pub bang: bool,
    pub timed: bool,
    pub coproc: bool,
    pub cmds: Vec<Command>,
    /// For each pipe between commands: true when written `|&` (stderr too).
    pub stderr_pipe: Vec<bool>,
}

#[derive(Debug, Clone)]
pub struct Command {
    pub kind: CommandKind,
    pub redirs: Vec<Redir>,
}

#[derive(Debug, Clone)]
pub enum CommandKind {
    Simple(SimpleCommand),
    Subshell(List),
    Brace(List),
    /// `{ try-list } always { always-list }`.
    Always {
        try_body: List,
        always_body: List,
    },
    /// `() { list } args`: an unnamed function run with positional arguments.
    AnonFunc {
        body: Box<Command>,
        args: Vec<Word>,
    },
    If {
        arms: Vec<(List, List)>,
        else_body: Option<List>,
    },
    While {
        cond: List,
        body: List,
        until: bool,
    },
    For {
        name: String,
        words: Option<Vec<Word>>,
        body: List,
    },
    ForArith {
        // Parse errors in the header are stored, not raised: zsh reports them
        // when (and if) each part is reached at execution time.
        init: Option<Result<crate::arith::ArithExpr, String>>,
        cond: Option<Result<crate::arith::ArithExpr, String>>,
        step: Option<Result<crate::arith::ArithExpr, String>>,
        body: List,
    },
    Case {
        word: Word,
        arms: Vec<CaseArm>,
    },
    Repeat {
        count: Word,
        body: List,
    },
    FuncDef {
        name: String,
        body: Box<Command>,
    },
    Select {
        name: String,
        words: Vec<Word>,
        body: List,
    },
    /// `[[ ... ]]` conditional expression.
    Cond(CondExpr),
    /// `(( expression ))`. The expression parse is deferred to execution:
    /// a syntax error fails just this command with status 2 (zsh), not the
    /// whole input.
    Arith {
        expr: Result<crate::arith::ArithExpr, String>,
        base: Option<crate::arith::OutputBase>,
    },
}

#[derive(Debug, Clone)]
pub enum CondExpr {
    And(Box<CondExpr>, Box<CondExpr>),
    Or(Box<CondExpr>, Box<CondExpr>),
    Not(Box<CondExpr>),
    Binary(Word, CondOp, Word),
    Unary(CondUnary, Word),
    Str(Word),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CondOp {
    StrLt,
    StrGt,
    NumEq,
    NumNe,
    NumLt,
    NumGt,
    NumLe,
    NumGe,
    PatternEq,
    PatternNe,
    Regex,
    RegexMatch,
    NewerThan,
    OlderThan,
    SameFile,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CondUnary {
    FileExists,
    IsDir,
    IsSymlink,
    IsReadable,
    IsWritable,
    IsExecutable,
    IsNonEmpty,
    IsNonEmptyStr,
    IsEmpty,
    IsBlockDev,
    IsCharDev,
    IsFifo,
    IsSocket,
    IsSetGid,
    IsSetUid,
    IsSticky,
    IsTerminal,
    IsOption(String),
    IsVarSet,
}

#[derive(Debug, Clone)]
pub struct CaseArm {
    pub patterns: Vec<Word>,
    pub body: List,
    pub term: CaseTerm,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum CaseTerm {
    Break,       // ;;
    FallThrough, // ;&
    Continue,    // ;;&
}

#[derive(Debug, Clone)]
pub struct SimpleCommand {
    pub assigns: Vec<Assignment>,
    pub words: Vec<Word>,
    pub redirs: Vec<Redir>,
}

#[derive(Debug, Clone)]
pub struct Assignment {
    pub name: String,
    pub append: bool,
    pub value: AssignmentValue,
}

#[derive(Debug, Clone)]
pub enum AssignmentValue {
    Word(Word),
    Array(Vec<Word>),
}

#[derive(Debug, Clone)]
pub struct Redir {
    pub fd: Option<i32>,
    /// `{name}>file`: allocate a fd and assign it to `name`.
    pub fd_var: Option<String>,
    pub op: RedirOp,
    pub target: RedirTarget,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RedirOp {
    Read,         // <
    Write,        // >
    Append,       // >>
    Clobber,      // >|
    ReadWrite,    // <>
    DupIn,        // <&
    DupOut,       // >&
    Both,         // &>
    BothAppend,   // &>>
    HereDoc,      // <<
    HereDocStrip, // <<-
    HereString,   // <<<
}

#[derive(Debug, Clone)]
pub enum RedirTarget {
    Word(Word),
    HereDoc { body: String, quoted: bool },
}

/// A shell word, kept as a sequence of parts so that quoting is preserved
/// until expansion time.
#[derive(Debug, Clone)]
pub struct Word {
    pub parts: Vec<WordPart>,
}

impl Word {
    pub fn new(parts: Vec<WordPart>) -> Self {
        Word { parts }
    }

    /// If the word is a single literal (no quoting, no expansion), return it.
    pub fn as_literal(&self) -> Option<&str> {
        if self.parts.len() == 1 {
            if let WordPart::Lit(s) = &self.parts[0] {
                return Some(s);
            }
        }
        None
    }

    /// Plain text with all quoting removed, no expansion performed. Used for
    /// reserved-word detection and here-doc delimiters.
    pub fn plain_text(&self) -> String {
        let mut out = String::new();
        for p in &self.parts {
            match p {
                WordPart::Lit(s) | WordPart::Sq(s) | WordPart::AnsiC(s) => out.push_str(s),
                WordPart::Dq(parts) => {
                    for q in parts {
                        match q {
                            WordPart::Lit(s) | WordPart::Sq(s) | WordPart::AnsiC(s) => {
                                out.push_str(s)
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        out
    }

    /// Whether the word contains any quoting or expansion constructs.
    pub fn is_quoted(&self) -> bool {
        !self.parts.iter().all(|p| matches!(p, WordPart::Lit(_)))
    }
}

#[derive(Debug, Clone)]
pub enum WordPart {
    /// Unquoted literal text: subject to brace, tilde and glob expansion.
    Lit(String),
    /// Single-quoted text: completely literal.
    Sq(String),
    /// Double-quoted contents.
    Dq(Vec<WordPart>),
    /// `$'...'`: already decoded, completely literal.
    AnsiC(String),
    Param(ParamExp),
    CmdSub {
        text: String,
        /// Parsed lazily and reused across executions (e.g. inside loops).
        cache: std::rc::Rc<std::cell::OnceCell<List>>,
    },
    /// Process substitution: `<(list)` or `>(list)`.
    ProcSub {
        text: String,
        dir: ProcDir,
    },
    Arith {
        text: String,
        /// Parsed once when the text has no nested expansions.
        cache: std::rc::Rc<std::cell::OnceCell<crate::arith::ArithExpr>>,
    },
    /// `name=(elements)` used as an argument to a declaration builtin.
    ArrayLit(Vec<Word>),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ProcDir {
    /// `<(list)`: the command reads from the substitution.
    In,
    /// `>(list)`: the command writes to the substitution.
    Out,
}

/// A structured `${...}` (or bare `$name`) parameter expansion.
#[derive(Debug, Clone)]
pub struct ParamExp {
    pub flags: String,
    pub name: String,
    pub subscript: Option<Box<Word>>,
    pub op: ParamOp,
    /// `${(flags)${inner}}`: the body is itself an expansion.
    pub nested: Option<Box<Word>>,
    /// Trailing `:s/x/y/` modifier after an is-set test (`${+p:s/x/y/}`,
    /// `$+p:s/x/y/`): applied to the 1/0 result before the history-modifier
    /// flags, since zsh keeps the is-set semantics under trailing
    /// replacements instead of overwriting the op.
    pub post_op: Option<Box<ParamOp>>,
}

#[derive(Debug, Clone)]
pub enum ParamOp {
    None,
    Length,
    Default {
        colon: bool,
        word: Word,
    },
    Assign {
        colon: bool,
        word: Word,
    },
    Alt {
        colon: bool,
        word: Word,
    },
    Error {
        colon: bool,
        word: Word,
    },
    Trim {
        side: TrimSide,
        longest: bool,
        pattern: Word,
    },
    Replace {
        all: bool,
        anchor: Option<TrimSide>,
        pattern: Word,
        repl: Word,
    },
    Substr {
        offset: Word,
        length: Option<Word>,
    },
    /// `${+name}`: 1 when set, 0 otherwise.
    IsSet,
    /// `${name:#pattern}`: remove matching elements (keep them with `(M)`).
    Filter {
        pattern: Word,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TrimSide {
    Head,
    Tail,
}
