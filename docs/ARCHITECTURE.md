# Architecture

rsh is a single Rust binary organized as a conventional shell pipeline:

```
source text
   |
   v
lexer.rs    tokens: words with quoting preserved, operators, here-doc bodies
   |
   v
parser.rs   AST: lists -> and-or -> pipelines -> commands (simple/compound)
   |
   v
expand.rs   brace -> tilde -> parameter/command/arithmetic -> split -> glob
   |          (arith.rs, glob.rs)
   v
exec.rs     interprets the AST, runs builtins in-process, forks for externals
   |          (builtins.rs, proc.rs, shell.rs)
   v
interactive.rs (line editor, history, completion) / main.rs (CLI)
```

## Modules

| module | responsibility |
|---|---|
| `main.rs` | argument parsing, `-c`, script files, stdin, interactive entry |
| `lexer.rs` | byte-level tokenizer; preserves quoting as `WordPart`s; collects here-docs |
| `parser.rs` | recursive-descent parser for the zsh grammar subset; parses `[[ ]]` and `(( ))` |
| `ast.rs` | AST types (`List`, `AndOr`, `Pipeline`, `Command`, `Word`, `ParamExp`, ...) |
| `expand.rs` | word expansion and field building |
| `arith.rs` | arithmetic expression parser and evaluator (i64, C precedence) |
| `glob.rs` | zsh pattern matching and filename generation |
| `exec.rs` | interpreter: control flow, pipelines, redirections, command dispatch |
| `builtins.rs` | builtin commands |
| `proc.rs` | fork/exec/wait, pipes, fd-level redirection |
| `shell.rs` | shell state: variables, scopes, positional parameters, options, jobs |
| `prompt.rs` | `%` prompt escapes |
| `interactive.rs` | raw-mode line editor, history search, completion menu, keymap |
| `compsys.rs` | compsys foundation: `_comps` registry, `compadd`/`compset`, native helpers |
| `modules.rs` | module builtins: `zparseopts`, `stat`, `sysread`/`syswrite` |

## Words preserve quoting

A `Word` is a sequence of parts rather than a flat string:

```rust
enum WordPart {
    Lit(String),      // unquoted: brace/tilde/glob active
    Sq(String),       // '...': literal
    Dq(Vec<WordPart>),// "...": literal except $ and ` expansions
    AnsiC(String),    // $'...': decoded, literal
    Param(ParamExp),  // structured ${...}
    CmdSub { .. },    // $(...) with a cached parsed AST
    ProcSub { .. },   // <(...) / >(...)
    Arith { .. },     // $((...)) with a cached parsed AST
    ArrayLit(..),     // name=(...) arguments to declaration builtins
}
```

This is what makes `'*.txt'`, `\*.txt` and `"$x"` behave differently from
`*.txt` and `$x` without re-parsing text. During field building, characters
that must stay literal for globbing are prefixed with a `\x01` marker; the glob
engine understands the marker, and it is stripped at the end.

## Execution model

- **Builtins run in-process.** No fork for `echo`, `cd`, `read`, `typeset`,
  arithmetic, etc. This is the single biggest win over naive shell designs.
- **External commands** fork once and `execve` directly (no double fork).
  In a pipeline child, the final `exec` replaces the child itself.
- **Pipelines** create all pipes up front, fork downstream elements first, and
  run the head element in the parent when it is a pure builtin with
  side-effect-free arguments. This removes a fork from the common
  `echo ... | cmd` shape without violating subshell semantics.
- **Command substitution** also has a no-fork path when the body is a single
  side-effect-free builtin invocation; output is captured through a temporary
  fd. Otherwise it forks with a pipe and reads concurrently with the child.
- **Redirections** are resolved in the parent and applied with `dup`/`dup2`.
  Builtins get a RAII guard that restores the original descriptors; children
  apply them without restore before `exec`.
- **Subshells** (`( )`, command substitution, pipeline elements, background
  jobs) fork and `_exit`, so no Rust destructors run in a forked child.
- **Job control** (interactive): the shell owns its own process group and the
  terminal; each foreground pipeline gets a process group, the terminal is
  handed to it while it runs, and reclaimed afterwards. Wait uses `WUNTRACED`
  so Ctrl-Z creates a job that `jobs`/`fg`/`bg` can manage.

## Parsing and caching

Scripts and `-c` strings are parsed once into an AST. Function bodies are
stored as `Rc<Command>`, and `$((...))` / `$(...)` word parts cache their parsed
AST in an `Rc<OnceCell<_>>`, so a loop body is never re-parsed per iteration.

## State and scoping

`Shell` owns global variables plus a stack of function scopes. Lookup walks the
scope stack (zsh's dynamic scoping); `local` declares in the innermost scope.
Positional parameters and `$0` are stacked on function calls. Options are a
plain struct; `setopt localoptions` / `emulate -L` snapshot it per scope.

## Performance principles

1. Parse once, execute many: AST + cached sub-expressions.
2. No fork unless semantics require it.
3. Borrow before allocating: `Cow` patterns, fast literal paths, escaped
   strings appended directly into the field being built.
4. Attribute-free variables take a fast `set_var` path that mutates the
   existing binding instead of cloning and reinserting it.
5. Write builtin output straight to fd 1 with `write(2)` (fast and correct
   under redirection).

## Extending

- Add a builtin: implement it in `builtins.rs`, add the name to
  `BUILTIN_NAMES` (`is_builtin` + `builtin_names`) and to `run_builtin`.
- Add an option: add a field to `Options`, then map it in `Shell::set_option`
  and `Shell::get_option` (names are canonicalized to uppercase without
  underscores, so `NO_CLOBBER` and `noclobber` both work).
- Add a grammar construct: lexer token (if needed) -> AST variant -> parser ->
  executor match arm.
- Add a compatibility test: drop a `tests/compat/NNN_name.zsh` file; the
  harness runs it under zsh and rsh and diffs stdout + exit status.
