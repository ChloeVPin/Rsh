# Compatibility

rsh implements the subset of zsh used in practice: the scripting language,
the expansion system, arrays, arithmetic, globbing, redirections, functions and
the core builtins. It is not a full reimplementation of compsys, ZLE or the
module system.

The reference is zsh 5.9 on macOS. The differential suite
(`tests/run_compat.sh`) runs every case under both shells and requires
identical stdout and exit status.

## Supported

### Command language

- Lists separated by `;`, `&`, newlines; `&&`, `||`; negation `!`.
  `&|` and `&!` run in the background and disown the job.
- Pipelines `|` and `|&` (stderr piped too); `$pipestatus`. The last element
  runs in the current shell when it is a builtin, function or compound command
  (so `print a | read x` sets `x`); explicit subshells and external commands
  still fork.
- Subshells `( list )`, brace groups `{ list }`, and `{ try-list } always
  { always-list }` (the always list runs on every completion except exit, and
  the try list's status and return flow are preserved).
- `if` / `elif` / `else` / `fi`, `while`, `until`, `for` (`in` lists,
  positional form, and C-style `for ((init; cond; step))`), `foreach ... end`,
  `repeat`,
  `case` with `;;`, `;&` (fall through) and `;|` (continue testing), `select`.
- Function definitions `name() cmd`, `function name cmd`, `function name() cmd`,
  and anonymous functions `() cmd args` (`$0` is `(anon)`); recursion;
  `return`; dynamic scoping of `local`, `typeset`, `declare` and `readonly`
  (with `typeset -g` escaping to the global scope).
- `[[ ... ]]` conditionals (see below), `(( ... ))` arithmetic commands.
- Assignments before commands (`FOO=bar cmd`), temporary for the command.
- Aliases as word-list replacements (`alias ll='ls -l'`).

### Expansions

- Quoting: `'...'`, `"..."`, `$'...'` ANSI-C escapes, backslash escapes.
- Parameter expansion, command substitution `$(...)` and backticks,
  arithmetic expansion `$((...))`.
- Process substitution `<(list)` and `>(list)`.
- Brace expansion `{a,b}`, nested braces, ranges `{1..5}`, `{a..e}`,
  `{01..10..2}` (including when the braces surround other expansions).
- Tilde expansion `~`, `~user` (via the system user database), `~+`, `~-`,
  `~N` (directory stack).
- `=command` expansion (EQUALS option).
- Filename generation: `*`, `?`, `[...]`, `[!...]`, `[a-z]`, POSIX classes
  (`[[:alpha:]]`, `[[:digit:]]`, `[[:space:]]`, ...), `**` recursive,
  numeric ranges `<x-y>`, `<x->`, `<-y>`, `<->` in ordinary patterns,
  leading-dot rules, sorted results (locale-collated; `[[ a < b ]]` follows
  zsh's byte-order comparison). Options `GLOB_DOTS`, `NULL_GLOB`,
  `NOMATCH`.
- Extended glob (with `EXTENDED_GLOB`): `^pattern` negation, `pat1~pat2`
  exclusion, `atom#`/`atom##` repetition, `(#i)`/`(#I)` case folding,
  `<x-y>`/`<->` numeric ranges, `(a|b)` groups (working even without the
  option in globbing), and `(#b)`/`(#m)` captures inside `[[ ]]`, `case`
  patterns and `${...}` replacements (`match`, `mbegin`, `mend`, and `MATCH`),
  plus `(#s)`/`(#e)` start/end anchoring and `(#q...)` glob qualifiers (with
  `EXTENDED_GLOB`). `(#i)` applies when it starts the pattern (zsh scopes it to
  the text after it; a trailing `(#i)` is a no-op in both).
- `[[ str =~ regex ]]` regular-expression matching with `$MATCH`, `$match`,
  `$mbegin`, `$mend` capture arrays (Rust regex syntax: no backreferences,
  leftmost-first rather than POSIX leftmost-longest).
- `time pipeline` prints user/system/CPU/elapsed timing to stderr.
- Attached parentheses as pattern groups (`a/(b|d).txt`) and glob qualifiers
  (`*(.)`, `*(/)`, `*(N)`, `*(om)`, `*(.om)`, `*([1,3])`, ...).
- zsh's default field behaviour: no word splitting unless `SH_WORD_SPLIT`;
  unquoted `$array` expands to one word per element; quoted joins with
  `$IFS[1]`; `"$@"` and `"${array[@]}"` split; empty unquoted expansions
  disappear; unquoted command substitution splits on newlines.
  `SH_WORD_SPLIT` follows POSIX IFS rules (IFS whitespace runs collapse and
  yield no empty fields; other IFS characters delimit and do yield them) and
  does not split assignment values.
- RC_EXPAND_PARAM array expansion: `pre${^a}post` (and `pre$^apost`)
  replicates the surrounding text around every element, producing the cross
  product for several arrays; the option enables it for plain `${a}` too.
  Empty arrays produce no words, while an unset parameter is one empty element.

### Parameter expansion

- `${#name}`, `${name:-word}`, `${name-word}`, `${name:=word}`,
  `${name=word}`, `${name:+word}`, `${name+word}`, `${name:?word}`,
  `${name?word}`.
- Trimming `${name#pat}`, `##`, `%`, `%%`; replacement `${name/pat/repl}`,
  `${name//pat/repl}`, anchored `/#pat` and `/%pat`; substring `${name:off}`,
  `${name:off:len}`.
- Subscripts on arrays and scalars: `[n]`, `[n,m]`, `[@]`, `[*]`, negative
  indices, and associative keys.
- Flags: `(U)`, `(L)`, `(C)`, `(q)`, `(qq)`, `(qqq)`, `(q-)`, `(Q)`, `(#)`,
  `(s:sep:)`, `(j:sep:)`,
  `(k)`, `(v)`, `(o)`, `(O)`, `(n)` numeric sort, `(u)`, `(i)`, `(t)`, `(@)`,
  `(e)`, `(P)` indirect, `(%)` prompt expansion, `(z)` shell words,
  `(f)`/`(F)` split/join newlines, `(a)` sort by key, `(S)` substring search,
  `(M)` keep matches, `(^)` force array, `(=)` IFS split, `(w)` word count
  with `#`, `(l:width::fill:)`, `(r:width::fill:)`.
- Filtering: `${name:#pattern}` removes matching elements (keeps them with
  `(M)`).
- History-style modifiers on values: `:h`, `:t`, `:r`, `:e`, `:l`, `:u`, `:q`,
  `:s/pat/repl/`, `:gs/pat/repl/`, chained with further colons, on both
  `${name:...}` and bare `$name:...`.
- Nested expansions: `${(flags)${inner}}`, `${#${inner}}`,
  `${${inner}op}` (trims, replacements and modifiers apply to the inner
  result), and nameless forms `${:-word}`, `${:+word}`, `${:?word}` and
  `${:=word}` (the last errors like zsh).

### Arrays

- Indexed arrays are 1-based (zsh native), created by `a=(...)`, `a+=()`,
  element assignment `a[2]=x`, unset `unset 'a[2]'`, slices, `$#a`.
- Associative arrays via `typeset -A m`, `m[key]=value`, `${m[key]}`,
  `${(k)m}`, `${(v)m}`.
- `KSH_ARRAYS` option switches indexing to 0-based.

### Arithmetic

Full C-like operator set on 64-bit integers, with floating point when a
literal or variable holds a float (`1.5+2`, `typeset -F`/`-E` variables):
`+ - * / % ** << >> & | ^ ~ !`,
comparisons, `&&`, `||`, ternary `?:`, comma, assignments
(`= += -= *= /= %= <<= >>= &= ^= |= **=`), pre/post `++`/`--`, parentheses.
Numbers: decimal (leading zeros are decimal, as in zsh), `0x` hex, `0b`
binary, `base#digits`. Output bases `[#base]` and `[##base]` format the
result (`$(( [#16] 255 ))` is `16#FF`, `$(( [##8] 255 ))` is `377`) and the
strings stored by assignments in the same expression (`(( [#16] x = 255 ))`
sets `x` to `16#FF`; integer-typed parameters keep the number).
Variables are read as integers, recursively evaluating non-numeric contents,
and arrays support `a[i]` subscripts. Division by zero is an error.
Arithmetic is parsed lazily, as in zsh: a syntax error in a `(( ... ))`
command fails only that command (status 2) and the script continues, while
errors in `$(( ... ))` expansion or in a `for (( ... ))` header are fatal
(a bad header part is reported when that part is evaluated — a bad step
only after the first body run).

Fatal-class errors (expansion failures/nomatch, failed ID/readonly
assignments, math errors, for-arith header errors, undefined-module
builtins, readonly `getopts` names) set an internal error flag mirroring
zsh's `errflag`, in every input mode: the rest of the current command list
is skipped (interactively the REPL keeps running after the line), a fatal
`while` condition leaves the loop with the status of the last body run —
0 if the body never ran — while `until` yields 1 (zsh quirk), forked
children (subshell/cmdsub/pipe) suppress their EXIT trap regardless of the
parent's mode, and script/stdin input forces a zero final exit status to
1. `source` and `eval` are fatal-error input units: a fatal inside one
aborts the rest of that unit, the builtin absorbs it (`source` → 126,
`eval` → 1) and the caller continues. The EXIT trap runs at script/stdin/
interactive exit even after a fatal (the flag is cleared first, zexit
semantics); only `-c` mode skips it.

### Redirections

`<`, `>`, `>>`, `>|`, `<>`, `<<`, `<<-`, `<<<`, `>&`, `<&`, `&>`, `&>>`,
explicit fd numbers (`2>`, `3>&1`), fd closing (`2>&-`), here-documents with
parameter/command/arithmetic expansion (unless the delimiter is quoted).
`exec` applies redirections permanently. `>&p`/`<&p` connect to a coprocess
started with `coproc`. With `MULTIOS` (default on) several
output redirections of the same fd write to every destination, and several
input redirections are concatenated. `{name}>file` allocates a descriptor and
assigns it to `name` (also `{name}<file`, `{name}>&1`).

### Special parameters

`$?`, `$status`, `$#`, `$@`, `$*`, `$0`-`$9` and `${10}`, `$$`, `$!`, `$-`,
`$_`, `$argv`, `$ARGC`, `$pipestatus`, `$RANDOM`, `$SECONDS`, `$LINENO`,
`$EPOCHSECONDS`, `$EPOCHREALTIME`, `$epochtime`, `$ZSH_SUBSHELL`, `$funcstack`,
`$functrace`, `$funcfiletrace`, `${+name}` / unbraced `$+name` (is-set
test), `OPTIND`/`OPTARG`
(see `getopts`), and the
`zsh/parameter`-style pseudo-parameters `$commands`, `$functions`, `$aliases`,
`$builtins`, `$options`, `$parameters`, `$history`, `$dirstack`, `$reswords`,
`$jobstates`, `$jobtexts`, `$modules` (subscriptable, with `(k)`/`(v)`, and
`(kv)` interleaving key/value pairs).

The ID special parameters `UID`, `EUID`, `GID`, `EGID`, `USERNAME` and
read-only `PPID` are derived from the kernel and user database at startup
(overriding inherited environment values). Assigning to `UID`/`EUID`/`GID`/
`EGID` goes through arithmetic evaluation and calls the matching
`setuid()`/`seteuid()`/`setgid()`/`setegid()`, re-reading all five params on
success; failures print `failed to change <id>: <strerror>` (errno text with
a lowercased first letter) and are fatal — the rest of the command list is
skipped with status 1. `USERNAME=name` looks the name up with `getpwnam()`
and applies `setgid()` then `setuid()`; an unknown name is silently ignored
and failures never abort (status 0). The prefix form `UID=x cmd` applies the
syscalls in the parent for in-process commands (restoring the previous IDs
afterwards) and in the forked child for external ones, exporting the params
to the child environment. `typeset`/`declare`/`local`/`readonly` with an ID
value run the same side effects; a failed function-local assignment aborts
the body but the function returns status 0 (zsh quirk), while the
top-level/global form exits 1, and a failed restore at scope exit is fatal
too. Read-only is checked before the side effect (even a self-assignment of
a read-only ID parameter fails).

### Builtins

| builtin | notes |
|---|---|
| `:`, `true`, `false` | |
| `echo`, `print`, `printf` | `echo -n/-e/-E`; `print -n -r -l -N -P -u -f -v -s -z -p`; `printf -v name`; printf conversions `%s %d %i %u %o %x %X %c %b %q %f %e %E %g %G %%` with width/precision |
| `cd`, `pwd`, `pushd`, `popd`, `dirs` | `-L`/`-P`, `cd -`, directory stack |
| `test`, `[` | file, string, numeric tests, `!`, `-a`, `-o`, parentheses |
| `let` | arithmetic, status 1 when the last value is 0 |
| `export`, `typeset`, `declare`, `local`, `readonly` | attributes `-a -A -i -l -u -x -r -g -p -U -F -E`; `typeset -p` prints zsh-style declarations (`typeset -i n=5`, arrays/assocs, floats, `export -i`) |
| `unset` | `-f` for functions; `unset 'a[2]'` |
| `set`, `shift` | `set --`, `set -A`, option letters |
| `source`, `.` | `source` searches the cwd first, then `$PATH`; `.` searches `$PATH` only (zsh); a missing file → status 127; a fatal inside the sourced file is absorbed → 126; a parse error in it → 126 |
| `eval`, `exec`, `builtin` | |
| `command` | executes external commands by default; `POSIX_BUILTINS` also permits builtins. `-p` uses the system default search path; `-v` and `-V` report resolution. |
| `type`, `which`, `whence` | |
| `alias`, `unalias` | |
| `jobs`, `fg`, `bg`, `wait`, `disown`, `kill` | terminal-aware job control in interactive shells |
| `trap` | `EXIT` trap (skipped on fatal errors in `-c` mode and in forked children in all modes; script/stdin/interactive run it even after a fatal; a fatal inside the trap body aborts the rest of it without changing the exit status); other signals are stored but not delivered |
| `read` | `-r -A -d -u -p -t -k -q -s`, and `name?prompt` |
| `umask`, `setopt`, `unsetopt`, `emulate` | `emulate -L` scopes options to the function |
| `ulimit` | `-a -H -S` and `-c -d -f -n -s -t -m -l` via getrlimit/setrlimit |
| `hash`, `rehash` | clears the command path cache |
| `zprof`, `log` | `zsh/zprof` profile table, `zsh/watch` logged-in users |
| `ztcp`, `zsocket` | `zsh/net/tcp` and `zsh/net/socket` sessions (`-l -a -c -d -L` for ztcp) |
| `bindkey`, `zstyle` | editor keymap / style database (see Interactive) |
| `compinit`, `compdef`, `compctl`, `compadd`, `compset`, `compquote`, `compcall`, `zle` | compsys foundation (see Interactive) |
| `strftime` | `strftime [-n] [-s scalar] format [epoch [nanoseconds]]`; `strftime -r [-q] [-s scalar] format timestring` |
| `zparseopts` | `zsh/zutil` option parsing (`-D -E -F -K -a -A`, `name`, `name+`, `name:`, `name::`, `name:-`, `=array`) |
| `stat`, `zstat` | `zsh/stat`: `+element`, `-A`, `-H`, `-s`, `-L`, `-f fd` |
| `sysread`, `syswrite` | `zsh/system` fd I/O (`-i -o -s -c -t` for sysread); load the module first |
| `exit`, `return`, `break`, `continue` | |
| `vared` | edit a parameter with the line editor |
| `mkdir`, `rmdir`, `rm`, `mv`, `ln`, `chmod`, `chown`, `chgrp`, `sync` | the `zsh/files` commands |
| `private` | `zsh/param/private`: like `local` but invisible to called functions |
| `history` | print only |
| `getopts` | zsh-faithful: `OPTIND` (integer, seeded 1, clamped ≥1) / `OPTARG` (seeded ""); deferred OPTIND advance for no-arg/invalid/missing-arg options; colon-mode `:`/`?` names and `bad option`/`argument expected` errors; readonly name aborts with status 0 |
| `zmodload` | tracks loaded modules; supports `-A`/`-R` aliases, `-F` feature selection, and `-aF` builtin, math-function, and parameter autoloads |
| `autoload`, `unfunction`, `functions` | `autoload` loads functions from `fpath` on first call |

### Options

Options are accepted by `setopt`/`unsetopt` under both spellings
(`SH_WORD_SPLIT` and `shwordsplit`). Those with real effects:

`SH_WORD_SPLIT`, `NULL_GLOB`, `NOMATCH`, `GLOB_DOTS`, `EXTENDED_GLOB`, `POSIX_BUILTINS`,
`PIPE_FAIL`, `ERREXIT`, `NOUNSET`, `XTRACE`, `NOEXEC`, `ALLEXPORT`,
`MONITOR` (job messages), `INTERACTIVE`, `LOGIN`, `EQUALS`, `BRACE_EXPAND`,
`CASE_GLOB`, `KSH_ARRAYS`, `PROMPT_SUBST`, `PROMPT_PERCENT`, `AUTO_CD`,
`RCS`, `GLOB_SUBST`, `CDABLE_VARS`, `CHASE_LINKS`, `PUSHD_SILENT`,
`HIST_IGNORE_DUPS`, `NO_CLOBBER`/`CLOBBER`, `ALIASES`, `LOCAL_OPTIONS`,
`HIST_EXPAND`, `MULTIOS`, `IGNORE_BRACES`, `AUTO_PUSHD`, `MAGIC_EQUAL_SUBST`,
`MULTIBYTE`, `RC_EXPAND_PARAM`.

Other zsh option names are accepted and stored but currently have no effect
(e.g. `CORRECT`, `HIST_VERIFY`, `SHARE_HISTORY`, `RC_QUOTES`,
`MAGIC_EQUAL_SUBST`, `APPEND_CREATE`, `AUTO_PUSHD`).

### Interactive

- Raw-mode line editor with emacs-style keys: Ctrl-A/E/B/F/K/U/W/L/T,
  Home/End, arrows, Delete, Backspace, word motions (Alt-B/F/D/Backspace),
  kill ring and yank (Ctrl-Y), undo (Ctrl-_), Ctrl-R incremental history
  search, and menu completion on repeated Tab.
- Persistent history (`$HISTFILE`, default `~/.rsh_history`), up/down.
- Tab completion for command names (PATH, functions, aliases, builtins),
  file names (directories only after `cd`/`pushd`), and `$variables`; repeated
  Tab cycles a menu of candidates.
- `bindkey` configures the editor keymap for the widgets rsh implements
  (`accept-line`, `backward-kill-word`, `history-incremental-search-backward`,
  `history-search-backward`/`-forward`, `up-line-or-search`, `push-line`,
  `insert-last-word`, `copy-prev-word`, `kill-whole-line`, `accept-and-hold`,
  `expand-history`, `quoted-insert`, `menu-complete`, `reverse-menu-complete`,
  `accept-and-menu-complete`,
  `redo`, `forward-word`, `backward-word`, `capitalize-word`, `up-case-word`,
  `down-case-word`, `transpose-words`, `quote-line`, `set-mark-command`,
  `exchange-point-and-mark`, `kill-region`, `copy-region-as-kill`,
  `delete-char-or-list`, `expand-word`, `expand-cmd-path`, `expand-alias`,
  `vi-cmd-mode`, `vi-insert`, `menu-select`, `execute-named-cmd`,
  `execute-last-named-cmd`, `neg-argument`, `universal-argument`, `argument-base`,
  `infer-next-history`, `accept-and-infer-next-history`, `history-beginning-search-backward`/`-forward`,
  `split-line`, `forward-line`, `backward-line`, `beginning-of-buffer-or-history`,
  `end-of-buffer-or-history`, `magic-space`, `vi-join`, `up-history`/`down-history`,
  `history-incremental-search-forward`,
  `expand-or-complete`, arrows/history, `yank`, `undo`, ...);
  unsupported widgets keep their default binding. Bindings are per keymap
  (`-M emacs`, `viins`, `vicmd`, `viopp`, `visual`, `isearch`, `command`,
  `.safe`, or `main`); local keymaps (`viopp`/`visual` over `vicmd`,
  `isearch`/`command` over main) override the global map while remaining keys
  fall through. `-L` prints the full default table with zsh's range/`-R`
  formatting, merged with user bindings; `-l` lists the keymap names and
  `-lL` prints them as `bindkey -N`/`-A` commands. `-N` creates a keymap
  (optionally inheriting from another), `-A` links a new name to an existing
  keymap, `-D` deletes names, `-d` resets every keymap and binding to the
  defaults, `-r` unbinds a key, `-s` binds a key to
  replacement text that is then read as input, and a single-key query reports
  its resolved binding. `.safe` is protected from modification and
  self-inserts unbound keys.
  `bindkey -e` and a basic
  `bindkey -v` vi command mode are supported (h/l/w/b/e/0/$ motions, f/t/F/T
  with `;`, x/X, i/a/A/I, d/c/y operators, p/P, u, r, ~, J, s/S/C/Y, G/gg, j/k).
  Operator-pending text objects `iw`, `aw`, `iW`, `aW`, `ia` and `aa` work with
  `d`, `c` and `y`; multi-key sequences wait `$KEYTIMEOUT` hundredths of a
  second (default 0.4 s) for a continuation, as in zsh.
- `describe-key-briefly` reports the binding of the next key in the active
  keymap, naming multi-key sequences the way zsh does (`"^[[A" is ...`).
- Emacs-style extras: Ctrl-Q push-line (stash the line, restore it after the
  next command), Alt-. insert-last-word, Alt-_ copy-prev-word, Ctrl-P/N,
  numeric arguments (ESC digits, C-u, M--, argument-base) for motions, deletes
  and insertions.
- `sched` commands run between prompts in interactive shells.
- `zstyle` is a real style database (`-s -a -b -t -L -d`).
- `zle -N name [function]` registers a shell function as an editor widget;
  bind it with `bindkey`, and it runs with `BUFFER`, `CURSOR`, `LBUFFER`,
  `RBUFFER`, `WIDGET` and `LASTWIDGET` available. `zle -M`, `-A`, `-l`, `-K`
  (keymap switch, including custom keymaps created with `bindkey -N`,
  resolved through their fallback links) and invoking one widget from another
  work too, as does `compcall` to start completion from a widget.
- Compsys foundation: `compinit` scans `fpath` for `#compdef` files,
  `compdef` registers functions, and Tab dispatches to the registered function
  with `words`, `CURRENT`, `PREFIX`, `SUFFIX`, `compstate` and a working
  `compadd`/`compset`/`compquote`. Native `_files`, `_directories`,
  `_commands`, `_parameters`, `_users`, `_hosts`, `_options` and `_tilde` are built in, and the
  framework helpers `_arguments` (options, positionals, actions, `->state`),
  `_describe`, `_values`, `_alternative`, `_wanted` and `_message` are
  intercepted and implemented natively for their common subset, `matcher-list`
  styles drive completion matching (each matcher is tried in order, first match wins), `_files` honors
  `-g`/`-/`/`-W`, `_values -s` completes separator-delimited lists while
  excluding used values, `_describe` supports its two-array form, `--` groups
  and `-J`/`-V`/`-t` options, multi-argument option actions are selected in order,
  `compadd -J/-V` groups are shown with headers, and `_arguments -O/-n`
  (action arguments, `NORMARG`) are supported. The
  `compadd -d/-J/-V` descriptions are displayed in the completion list while
  inserting only the match (`-J` groups sorted, `-V` groups in insertion order), `compadd -X/-x` explanations and `_message` text
  appear with the listing, and `compstate[list]` can suppress it. The ZLE widget set and advanced compsys features
  (matchers, most `_arguments` flags) are not.
- Prompt expansion: `%n %m %M %~ %d %/ %c %C %# %? %h %! %L %N %i %j %T %t %*
  %w %W %D{...} %B %b %U %u %S %s %F{color} %f %K{color} %k %{...%} %(...)`, with
  `PROMPT_SUBST` support.
- Multi-line continuation for unbalanced quotes/braces/parens or trailing `\`.
- Bracketed paste is enabled while editing, so pasted newlines are inserted
  literally and only executed on Enter.
- csh-style history expansion: `!!`, `!$`, `!*`, `!^`, `!n`, `!-n`, `!prefix`,
  `!?substr?`, `^old^new`, and `:h :t :r :e :s/old/new/ :gs/.../ :n` modifiers.
- Job control: process groups and terminal handoff, Ctrl-Z suspension,
  `jobs`, `fg`, `bg`, background jobs, `$!`, and SIGHUP to jobs on exit.

## Limitations and partial support

- **Compsys / ZLE**: the registry, dispatch, native helpers, editing modes,
  and widgets listed above cover a subset of zsh's framework. Complex
  completion functions may fall back to rsh's built-in completion.
  `bindkey -L` reproduces zsh's default tables and splits printed key
  ranges around overrides; ranges mixing plain and meta keys (which occur only
  in the protected `.safe` map) are left unsplit.
- **Glob qualifiers** are partial: `/ . @ * F x r w A I E X U G N D ^ [n,m]`,
  `f` file-mode specs (octal with `?` wildcards, `= + -`, or a delimited
  symbolic list), `m` modification times, `u`/`g` owner and group (numeric or
  delimited names), `l` link counts, `L` sizes with `k/K/m/M/p/P` units,
  `%`/`%b`/`%c` device types, `d` device numbers, `e:string:`/`+cmd`
  evaluated tests, `Yn` short-circuiting, `s`/`S`/`t` setuid/setgid/sticky
  bits, and `M`/`T` marking are applied; `^` toggles the sense of following
  qualifiers; `o`/`O` sort by `n m L l`. Unknown qualifier letters are errors,
  as in zsh.
- **Extended glob** is implemented apart from `(#q)`-style flags.
- **Modules**: `zsh/datetime` registers `strftime` and the read-only live clock
  parameters `$EPOCHSECONDS`, `$EPOCHREALTIME`, and `$epochtime`. `zsh/mathfunc`
  registers numeric, Bessel, and gamma functions and `rand48` with named
  seeds. `zsh/system` registers `syserror`, `sysread`, `syswrite`, `sysopen`,
  `sysseek`, `zsystem`, and `systell()`. It also exposes the read-only `errnos`
  array of platform error names and the live `sysparams` map (`pid`, `ppid`,
  `procsubstpid`). These modules support unloading and `zmodload -F` with
  feature toggles, patterns (`-m`), queries (`-e`), and listing (`-l`, `-L`, `-P`).
  `zmodload -aF module b:name`, `f:name`, or `p:name` registers a builtin,
  math function, or parameter for first-use loading. For modules without a
  feature table (all of rsh's provided modules except the feature modules),
  `zmodload -F` query flags (`-l`, `-L`, `-e`) report ``module `X' is not yet
  loaded`` or ``module `X' does not support features`` (`-e` silences the
  message), and the set path loads the module when no feature operands are
  given; feature operands report ``does not support features`` and leave the
  module unloaded. `zmodload -A` defines
  and lists module aliases; `-R` removes them without unloading the target.
  Many other module features remain available without loading. Other native
  facilities include `zsh/parameter`
  (`$commands` and the other pseudo-parameters), `zsh/zutil` (`zparseopts`,
  `zformat`, `zstyle`), `zsh/stat` (`stat`),
  `zsh/zselect` (`zselect`), `zsh/mapfile` (`$mapfile` reads, writes and
  deletes files), `zsh/sched` (`sched` queues commands for the interactive
  loop), `zsh/terminfo` (`$terminfo`, populated from infocmp(1); legacy or
  cancelled capabilities may be absent) and `zsh/files` (`mkdir`, `rmdir`,
  `rm`, `mv`, `ln`, `chmod`, `chown`, `chgrp`, `sync`, plus the load-gated
  `zf_*` aliases `zf_mkdir`, `zf_rmdir`, `zf_rm`, `zf_mv`, `zf_ln`,
  `zf_chmod`, `zf_chown`, `zf_chgrp`, `zf_sync` — their error messages keep
  the unprefixed builtin name), `zsh/zpty` (`zpty`
  pseudo-terminals), `zsh/zle` (custom widgets via `zle -N`), `zsh/watch`
  (`log`, `WATCH` notifications), `zsh/zprof` (function profiling),
  `zsh/net/tcp` (`ztcp`), `zsh/net/socket` (`zsocket`) and `zsh/regex`
  (`[[ ... -regex-match ... ]]`). Legacy `compctl` completion, `compcall` from
  `zsh/complete`, `private` from `zsh/param/private`, and colored completion
  listings from `zsh/complist` (`ZLS_COLORS`/`ZLS_COLOURS`), and the eight
  comp* helper builtins of `zsh/computil` (compdescribe, comparguments,
  compvalues, compquote, comptags, comptry, compfiles, compgroups) are also
  supported.
- **`zsh/watch`** registers its parameters as autoload stubs at startup
  (zsh's built-in-module mechanism): `WATCH`/`watch` exist from the start
  but scan as `undefined` in `$parameters`, while `LOGCHECK`/`WATCHFMT` do
  not exist until the module first loads — any reference to a stub side
  (read, `${+X}`, `${(t)X}`, subscript, assignment; not `unset`) realizes
  the module and creates the defaults. A side removed by `unset` of its
  stub stays gone (a later assignment creates a plain parameter); a real
  side survives `unset` as unset and resurrects with its module attributes
  on the next assignment. `zmodload -u` restores the stubs and keeps
  `LOGCHECK`/`WATCHFMT`; loading an already-loaded module re-creates
  missing/stub sides adopting the live tied value, and a plain (user)
  `WATCH`/`watch` makes the load report status 2 while still loading.
  Divergences: the `$parameters` scan lacks zsh's `-special`/`-tied`
  suffixes (rsh renders `WATCH` `scalar` where zsh says
  `scalar-special`; `${ (t) }` renders them correctly), and `$modules` has
  no `autoloaded` entry for `zsh/watch` until it loads. The `log` listing
  format (zsh: WATCHFMT-expanded utmp lines; rsh: tab-separated session
  data) is unobservable in practice — utmp has no `USER_PROCESS` entries
  in the test environment, so both print nothing.
- **`zpty`** (pseudo-terminal coprocesses); ordinary coprocesses
  (`coproc`, `>&p`, `<&p`, `print -p`, `read -p`) are supported.
- **History expansion** applies only to lines typed at an interactive prompt;
  `-c` strings, script files, sourced files and stdin input are never
  expanded — exactly as zsh 5.9 does (verified: `!!` stays unexpanded in all
  three non-interactive input modes in both shells). The Interactive section
  above documents the expansion set performed on interactive input.
- **Signal traps** are delivered between commands for
  INT/TERM/HUP/QUIT/USR1/USR2/ALRM; a trap is not run while blocked inside a
  single builtin read. The `EXIT` trap runs at normal exit, on `exit`, on
  ERR_EXIT aborts and after non-fatal command failures. When a fatal error
  aborts the shell (expansion failures such as nomatch, failed
  UID/EUID/GID/EGID/USERNAME assignments, failed readonly assignments,
  math errors, a readonly `getopts` name variable), the EXIT trap is
  skipped only for `-c` command strings; script-file/stdin input runs the
  trap anyway and forces the exit status to 1, and interactive sessions
  keep their statuses (an explicit `exit N` still exits N).
  Traps set inside subshells, command substitutions and
  process substitutions run in the child; an inherited EXIT trap is not
  re-run by a child.
- **Job control** covers foreground/background jobs, suspension, `fg`/`bg`,
  `wait` with `%` job specs and `$!` pids (a bare `wait` returns 0),
  `kill %job` specs (signalling the job's process group under job control),
  and `disown [-a] [%job...]` (jobs stay hidden but are still reaped and
  skipped by SIGHUP on exit). Job numbers are reused once a job is gone. zsh's more
  advanced job features (per-job terminal settings) are not implemented.
- **Non-UTF-8 input** is carried losslessly: shell text uses an internal
  private-use escape (U+10FF00 + byte) for invalid bytes, converted back at OS
  boundaries (exec, open, read_dir, env, fd I/O). Raw bytes in scripts, command
  output, file contents, arguments and filenames round-trip (verified against
  zsh with a sourced script containing 0xff and binary data passthrough).
  With the `MULTIBYTE` option on (the default in UTF-8 locales) `${#x}`,
  substrings and `?` matching count characters; with it off they count bytes,
  exactly as zsh does. The line editor computes display widths for wide
  (CJK/emoji) and zero-width (combining) characters. macOS APFS rejects non-UTF-8
  filenames outright, so that path can only be exercised on filesystems that
  allow them.
- **Aliases containing control structures** are expanded as word lists only;
  global aliases are not supported.

## Error handling

The wording of error messages differs from zsh (`rsh: ...`). Semantics that
are matched:

- A failed filename generation is fatal in a non-interactive shell
  (`no matches found`), exactly as zsh behaves. Interactively it (like
  other fatal-class errors — failed ID/readonly assignments, math
  expansion) aborts the rest of the current line but the prompt comes back:
  the session continues, the EXIT trap runs at the end, and `exit N` keeps
  N (natural EOF exits with the last status).
- `command not found` gives status 127; non-executable/permission failures 126.
- Signals reported as `128 + signal`.
- A `return` in a sourced file stops that file; `exit` exits the shell.

## Tests

- 108 differential cases in `tests/compat/*.zsh`, each requiring identical
  stdout and exit status against `/bin/zsh -f` (a case may ship a
  `.setup.sh` fixture run in each temp directory first).
- 37 unit tests (`cargo test`) for the lexer, parser, arithmetic, globbing,
  history expansion, key notation and shell primitives.
- Pty-driven interactive tests for job control (`tests/pty_job_control.py`),
  the line editor (`tests/pty_editor.py`) and compsys completion
  (`tests/pty_compsys.py`).

Add a case by dropping a new `tests/compat/NNN_name.zsh` file and running
`bash tests/run_compat.sh`.
