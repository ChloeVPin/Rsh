# P1.14 Report — unbraced `$+name` is-set expansion

Implementation of roadmap item P1.14 in worktree `/tmp/opencode/wt_plusname`
(branch `p114-plusname`, rebased onto main `b4eae95` = P1.16 deferred arith).
Ground truth:
`/bin/zsh` 5.9. Research basis: `/tmp/opencode/research_p114/SPEC.md`
(~150 probes) plus the probe matrix below.

## 1. zsh behavior spec (verified)

### 1.1 Trigger grammar

`$+` becomes the is-set test **only** when `+` is immediately followed by an
identifier start (`[A-Za-z_]`, then `[A-Za-z0-9_]*`) or a **greedy digit run**
(`[0-9]+`, decimal positional index, leading zeros allowed). Everything else
leaves `$+` literal and the rest of the word lexes normally (may glob):

| input | result | note |
|---|---|---|
| `$+PATH` | `1` | set |
| `$+NOTSET` | `0` | unset |
| `$+?` `$+*` | glob-abort `no matches found` (rc=1) | `$+` literal, `?`/`*` glob |
| `$+@` `$+$` `$+-` `$+#` `$+!` | literal (`$+@` etc.) | not glob chars |
| trailing `$+` / `x$+` | literal | end of word |
| `$+{PATH}` `$+~PATH` `$+(i)PATH` | literal `$+...` | `{`/`~`/`(` not name chars |
| `$+$PPID` | `$+<pid>` | literal `$+`, then `$PPID` expands |
| `$+1x` | `0x` | name = `1`, `x` literal |
| `$+1_2` | `0_2` | digit run stops at `_` |
| `$+00` / `$+01` | `1` / `0` | `00`≡`0` (always set), `01`≡`1` |
| `$+PATHy` | `0` | identifier greedy (`PATHy`) |

Set-ness = "exists in the parameter table": set-but-empty (`x=`), `typeset`
declared-null, empty arrays (`aa=()`), `[@]`/`[*]` subscripts and the no-
subscript form all yield 1 when the parameter exists; specific element/key
subscripts (`$+a[9]`, `$+h[zz]`) test that element. Positionals: `$+0` always
1; `$+N` (N≥1) set iff N positionals exist. Functions are invisible
(`$+myfunc` → 0). Works unquoted, in double quotes, unquoted heredocs,
`$(...)`, `eval`, `[[ ]]`, subscripts (`$a[$+q]`), `${(e)...}`, and arith.
Literal in single quotes, quoted heredocs, `\$` escapes, `print -P`.

### 1.2 Braced `${+name}` parity

Only identifier/all-digit names are valid: `${+*}` `${+?}` `${+@}` `${+#}`
`${+$}` `${+-}` `${+!}` `${+}` `${+1x}` → **bad substitution** (rc=1, aborts).
`${+PATH:h}` → `.`; `${+PATH:s/1/ONE/}` → `ONE`; `${+a[1]:h}` → `.`; modifier
chain is strict: `${+PATH:z}` / `${+PATH:}` / `${+PATH:h:z}` →
"unrecognized modifier" (rc=1). Unquoted `$+PATH:z` / `$+PATH:` stay literal
(`1:z` / `1:`) — the lenient unbraced form differs from the strict braced one.

### 1.3 Arithmetic

`$(( $+NAME ))` / `(( $+NAME ))` → 1/0 (new `ArithExpr::IsSet`). Non-name
chars fall back to zsh's bare-operand rules, now reproduced: bare `$` → mypid
(so `$(( $+? ))` → pid+lastval, `$(( $+$ ))` → 2·pid, `$(( $+# ))` → pid+#),
bare `?` → lastval, bare `#` → positional count; `$+*` `$+@` `$+-` `$+!` →
"bad math expression" (as in zsh). `(( t += $+q ))` works.

## 2. Implementation (locations + rationale)

All six spec changes implemented; no new crate dependencies.

1. **`src/lexer.rs` `scan_dollar` new `b'+'` arm** (change 1): emits
   `ParamExp{op: IsSet}` for identifier/greedy-digit names, reusing
   `scan_bare_subscript` + `scan_bare_modifiers` (free `$+a[1]`, `$+a[@]`,
   `$+PATH:h` support). Non-name → `Ok(None)` **without consuming `+`**, so
   callers push a literal `$` and re-lex `+...` (exact zsh §1.2 behavior,
   including glob-aborts).
2. **`src/expand.rs` IsSet evaluation** (change 2): digit names route through
   the positional table (`0` → arg0 always set; `N` → `positional[N-1]`);
   `specific_sub` flag + `param_unset` distinguish element tests (`[@]`/`[*]`/
   none → parameter existence, so empty arrays count) from element-existence
   tests. Also fixes the pre-existing `${+1}`→1 and `${+aa}`→0 bugs and the
   `set -u; $1` no-error bug.
3. **`src/lexer.rs` `parse_braced_param` IsSet branch rewritten** (change 3):
   identifier/all-digit name validation (`${+1x}` rejected: digit run must be
   followed by `[`, `:` or end), depth-aware `[subscript]` scan, strict
   `parse_modifier_chain` with "unrecognized modifier" errors for unknown or
   trailing `:`.
4. **`src/ast.rs` `ParamExp::post_op` + `scan_bare_modifiers` + expand.rs
   application** (change 4): `:s///`/`:gs///` after an is-set test stores the
   `Replace` op in the new `post_op` slot (applied to the 1/0 result before
   history-modifier flags) instead of overwriting `op` — `$+q:s/1/ONE/` and
   `${+q:s/1/ONE/}` → `ONE`. 10 literal sites updated mechanically.
5. **`src/arith.rs`** (change 5): `ArithExpr::IsSet(String)` variant +
   tokenizer arm (`$+` identifier/digit names) + eval (same positional/
   variable existence semantics); bare `$` → `Var("$")` (mypid) fallthrough;
   bare `?`/`#` operands (ternary `?` unaffected — consumed at the ternary
   level). `$(( $+q ))` also works via the word-level path (`lex_arith_text`
   + `scan_dollar`).
6. **`src/lexer.rs` hang fixes** (change 6): `lex_heredoc_body` and
   `lex_arith_text` never advanced `pos` when `scan_dollar` returned `None`
   → infinite loop. Fixed both (`lit.push('$'); lx.pos += 1;`). Verified:
   `cat <<EOF` with body `$`, `$+?` in heredocs/arith all terminate.

Also: **`src/shell.rs`** — added specials `histchars` (`!^#`), `ZSH_NAME`
(`zsh`), `HISTCMD` (`0`), `COLUMNS` (`0`), `TTY` (`""`) so `$+name` agrees
with zsh's non-interactive `-f` set-ness (spec §3.3). Docs: ROADMAP P1.14
marked done + decision-log entry; COMPATIBILITY special-parameters line
updated.

## 3. Differential matrix — 100% (stdout + status)

`/bin/zsh -f <file>` vs `./target/release/rsh <file>`, 10/10 PASS
(probe scratch in `/tmp/opencode/probes_backup/`, runner
`/tmp/opencode/run_matrix.sh`):

| file | coverage | result |
|---|---|---|
| probes1 | special names after `$+` | PASS |
| probes2 | name-shape rules (26 cases) | PASS |
| probes3 | digit-name edge cases (eval-isolated bad subs) | PASS |
| probes4 | braced specials, arrays, subscripts (eval-isolated) | PASS |
| probes5 | arith/heredoc/quoting/funcs/globbing/options | PASS |
| probes6 | `$+X` in `$((...))`/`((...))` incl. error statuses | PASS |
| probes7 | braced is-set matrix (arrays/assoc/positionals) | PASS |
| probes8 | tricky contexts (heredocs, escapes, arith, for) | PASS |
| matrix_braced | 18-case braced differential | PASS |
| test118.zsh | 50-line standalone compat test (below) | PASS |

Probes were restructured where rsh's architecture forces it (see §6):
bad-substitution cases are eval-isolated (rsh parses whole files upfront),
pid-dependent arith results are compared against `$$`, and cases hitting
pre-existing deviations (`$00`, `$1x`, `$(( $+1x ))`) are noted inline.

## 4. Suite status

- `bash tests/run_compat.sh`: **119 passed, 0 failed** (117 pre-existing
  incl. P1.16's 115/117, + my 118/119).
- `cargo test --release`: **37 passed, 0 failed**.
- `cargo fmt --check`: clean.
- `cargo clippy --release`: **72 (grep -c) = baseline** — zero new warnings
  (the one new `manual_strip` hit in my braced-IsSet code was fixed with
  `strip_prefix` before committing).

## 5. Compat tests

- **`test118.zsh`** (worktree root, standalone artifact): 50-line probe
  covering basic/special names, quoting, word combos, arrays/subscripts,
  unset-then-set, braced regression, `$+`-alone forms, arith, heredocs,
  for-loop/globbing, functions/options, assignment RHS, escape suppression.
  The `$+$PPID` line compares against `'$+'$PPID` (pid-independent).
  Verified byte-identical under zsh -f and rsh.
- **`tests/compat/118_iset_unbraced.zsh`**: spec §4 File 1 (verified
  verbatim body + house-style header): 32 deterministic lines — set/unset/
  declared/empty-array, subscripts, digit names, modifiers incl. `:s`, arith
  both forms, heredocs both quoting styles, eval, cmdsub, for-loop,
  `if $+q` command-position, positionals via `set --`.
- **`tests/compat/119_iset_errors.zsh`**: error cases, each isolated in an
  eval'd subshell with status capture (rsh parses whole files upfront, so a
  bare mid-file lex error would drop earlier stdout that zsh prints):
  `${+*}`/`${+?}`/`${+@}`/`${+#}`/`${+$}`/`${+-}`/`${+!}`/`${+}`/`${+1x}`/
  `${+PATH]}`/`${+PATH:z}`/`${+PATH:}`/`${+PATH:h:z}` bad substitution &
  unrecognized modifier (rc=1); `$+?`/`$+*` glob-abort (rc=1) vs `$+@`
  literal (rc=0); nonomatch variants literal (rc=0).

## 6. Flagged deviations / unreproduced behaviors

Pre-existing, out of scope (spec §3.9 + found during verification):

1. **Upfront parsing**: rsh parses the whole file before executing, so a
   mid-file lex error (bad substitution) drops prior stdout zsh (line-by-line
   lexing) would print. Compat test 119 works around it via eval isolation;
   not fixed (architectural).
2. **`${+p:1}` colon-subscript after is-set**: zsh applies it as a substring
   of the 1/0 result (`${+p:1}`→``, `${+p:0}`→`1`; the `${+p:0:1}`→0 case is
   unexplained in zsh itself); rsh rejects it as "unrecognized modifier".
3. **Bare `$00`/`$12`**: rsh consumes one digit (`$0`+`0`), zsh reads the
   greedy digit run (param `00`≡arg0). The new `$+` arm is greedy; the bare
   `$0-9` arm is untouched (spec §3.9.2).
4. **`$(( $+1x ))`**: inherits zsh's `0x`→0 number-lexing quirk; rsh:
   "bad hex number". Exotic; not fixed.
5. **`$+HISTFILE`**: rsh 1 (history subsystem reads it), zsh `-f` 0.
6. **COLUMNS/TTY values**: rsh keeps the no-terminal values (`0`/`""`) even
   interactively; zsh uses the terminal width/path. Set-ness matches.
7. **`rsh -c` positional off-by-one** (spec §3.9.1): first non-option arg
   after the command string is consumed as `$0` differently than zsh.
8. **Multibyte param names** (spec §3.9.3): `$+é` — rsh is ASCII-only.
9. **`${(Q)'$+PATH'}`** → zsh `PATH` (spec §3.9.4, "ignore").
10. **`${}`**: zsh → empty string, rc=0; rsh → "bad substitution", rc=1
    (pre-existing, found during verification; not `$+`-specific).
11. **`print` backslash escapes**: zsh's print unescapes `\$` → `$`, rsh's
    does not (pre-existing; probes8 case 5 reworked to test word-level
    `\$` suppression via double quotes instead).
12. **HISTCMD/COLUMNS values**: rsh sets static `0`s; zsh increments
    HISTCMD per command. Only set-ness is tested.

## 7. Reproduction

```sh
cd /tmp/opencode/wt_plusname
cargo build --release
bash /tmp/opencode/run_matrix.sh   # 10/10 PASS
bash tests/run_compat.sh           # 119/119
cargo test --release               # 37/37
```

---

# P1.18 — per-input-unit fatal/trap scoping (`source`/`eval` absorb fatals)

Worktree: `/tmp/opencode/wt_p118` (from `main` @ b4eae95). Harnesses:
`probe.sh` (13 drivers × script/-c) and `cells.sh` (31 cells × -c/script),
both self-contained (regenerate `p118_payload/`); interactive checks via
pty (results below).

## Verified zsh 5.9 rules (probe matrix)

**Absorption**: a fatal-class error (for-arith, expansion/nounset, nomatch,
read-only variable/ID, getopts-readonly, autoload-undefined non-interactively)
inside `source` or `eval` aborts the rest of *that input unit only*; the
builtin returns and the caller — even the top-level list — continues:

| cell | zsh behavior (all modes: script, `-c`, interactive) |
|---|---|
| `source f; print AFTER` (f fatal) | rest of f skipped, AFTER printed, no shell death |
| `source` return status when unit dies | **126** |
| `eval '…fatal…'` | rest of string skipped, `eval` returns **1**, caller continues |
| fatal in func called from sourced file | kills rest of sourced file only; source still returns |
| nested source (a→b→c, fatal in c) | unwinds to innermost `source` only; every level continues |
| `eval` inside `source` / func around either | innermost unit absorbs |
| fatal in eval'd func call | kills rest of eval string only |
| EXIT trap after absorbed fatal | runs normally (trap state is global, not restored; last trap wins) |
| child process (subshell/cmdsub) trap on fatal | **skipped** — in interactive sessions too (pty-verified; zsh prints no C-T/X-T) |
| interactive REPL | each line an independent unit; `$?` = 126/1; next line unaffected; line with `fatal; print X` skips the print |

**Not absorbed** (must not be):
- `exit N` in a sourced file → exits (shell/subshell) with N.
- **errexit**: `setopt errexit` + failing cmd → `Flow::Exit` that is NOT
  fatal-class: caller list skipped, status passes through (not 126).
- Parse errors in the *top-level* unit (script/`-c`): status 1, not absorbed
  (there is nothing above).

**Unit-failure statuses for non-fatal causes**:
- Parse error in a sourced file → source returns **126** (script-mode main
  script parse error stays 1).
- `source missing` / unreadable (incl. permission) → **127**; main script
  unopenable → **127** (`zsh: can't open input file`).
- `source /dir` (slash'd directory) → silently reads nothing, status **0**.

**Lookup** (discovered while matching 127s): slash-less names — `source`
searches **cwd first, then PATH**; `.` (POSIX dot) searches **PATH only**
(so `source .` → 127, and `. f.zsh` fails when f.zsh is only in cwd).
Slash'd names open directly.

## Design

`fatal_exit` becomes the *fatal-class marker* set in **all** modes (the
interactive branch that skipped it is gone); the flow stays `Flow::Exit`
for list abort. Consumers were audited:

- `src/exec.rs`: `expansion_failure`, `for_arith_fatal`, and the three
  function-local ID-restore sites now set `fatal_exit = true`
  unconditionally (interactive included).
- `src/builtins.rs`: export/typeset/ID/getopts fatal sites likewise.
  `autoload`-undefined and getopts-readonly keep their interactive
  `Flow::Normal` returns (pty-verified: zsh does not abort the line
  interactively there either).
- `src/interactive.rs`: the REPL resets `shell.fatal_exit = false` before
  each line — per-line unit scoping; prevents a stale flag from leaking
  into the next line's absorption gate or child-process trap skipping.
- `src/builtins.rs` `source`/`.`/`eval`: save/absorb/restore —
  `if shell.fatal_exit && !prev { fatal_exit = false; Normal(126|1) }`.
  Errexit/`exit` flows have `fatal_exit == false`, so they pass through.
- `src/exec.rs` `run_source(path, args, fatal_unit)`: `fatal_unit=true`
  for the builtin (parse error → 126, directory → silent 0, open error →
  127), `false` for main script/rc files (parse error → 1, open error →
  127).
- Child-process EXIT-trap skipping (`run_exit_trap_skipping(fatal_exit)`)
  needed no change: the now-unconditional flag makes interactive children
  skip traps on fatals, matching zsh (was a divergence).
- `finish()` / `run_main_exit_trap` (P1.15) needed no change: both already
  gate on mode/interactive; absorbed fatals never reach them.

No `command_string_input` per-unit save/restore turned out to be needed:
since every fatal inside a unit is absorbed at the unit boundary, the
session-wide `-c` flag only ever observes top-level fatals.

## Results

- `probe.sh`: **13/13 PASS**; `cells.sh`: **31/31 PASS** (each cell runs in
  both `-c` and script mode).
- Interactive pty (zsh vs rsh): identical — `ALIVE1 126` (source absorbs,
  status 126), `ALIVE2 1` (eval), `ALIVE3 126` (parse err), C-T skipped in
  child, `fatal; print ALIVE5` skips the print, trap still runs at EOF.
- `cargo test`: 37 passed / 0 failed.
- `bash tests/run_compat.sh`: **118 passed / 0 failed** (new
  `118_source_eval_fatal_units.zsh` + setup).
- `cargo fmt --check`: clean. `cargo clippy --release`: **72** warnings
  (baseline).

## Diff stat

```
 .gitignore         |  1 +
 src/builtins.rs    | 68 ++++++++++++++++++-----------------
 src/exec.rs        | 42 ++++++++++-----------
 src/interactive.rs |  4 +++
 src/main.rs        | 10 +++---   (run_source call sites, fatal_unit arg)
```
plus `tests/compat/118_source_eval_fatal_units.{zsh,setup.sh}`,
`probe.sh`, `cells.sh`, this REPORT.

## Notes / leftover divergences

- Error-message *wording* differs (pre-existing, stderr-only): rsh prints
  `rsh: <file>: No such file or directory (os error 2)` vs zsh
  `zsh:source:1: no such file or directory: X`; no `file:line:` prefixes;
  arith messages (e.g. `operand expected at `'` vs `end of string`). The
  compat harness compares stdout+status only.
- `zsh -f` reading a *stdin* script: treated like script mode (trap runs);
  not pty-probed exhaustively, follows from the mode gates.
-autoload-undefined/getopts-readonly interactive non-abort behavior is
  pty-verified but only spot-checked (not part of the absorption gate).

---

# P1.12-followup: while/until condition fatal status quirk — REPORT

Worktree: /tmp/opencode/wt_whilecond (detached at 5dc33ae, P1.12)
Commit: "P1.12-followup: while/until condition fatal status quirk"

## The exact rule (verified against zsh 5.9 source + probes)

A **fatal-class error** (expansion failure/nomatch, failed ID assignment,
readonly-assignment violation — rsh routes all three through
`expansion_failure`) has these effects, per invocation mode:

1. **Rest of the current list is skipped** — in EVERY mode, including
   interactive (zsh: execlist's loop condition `!errflag`; the REPL keeps
   running after the line, and the error flag is cleared before the next
   line's preprompt).
2. **while/until/if condition semantics** (zsh `Src/loop.c`):
   - `execwhile`: after the condition list there is NO errflag check before
     the loop-exit test, so a fatal condition exits the loop with
     `lastval = oldval` — the status of the last body run, **0 if the body
     never ran** (this is the status quirk). Verified: body-last-status-7
     case gives rc=7 in all modes (script too).
   - `until`: the exit test does not fire (lastval=1), control falls into
     the body execlist which no-ops (errflag), then `if (errflag) { lastval
     = 1; break; }` → status **1**. oldval is discarded.
   - `execif`: lastval stays 1 (the `if (!retflag && !errflag) lastval = 0`
     guard fails) → status **1**; then/elif/else bodies all no-op.
   - top-level / function: status stays 1; the error propagates out of the
     function into the caller's list (which then aborts).
3. **Final exit status**:
   - script file + stdin pipe (zsh_main's top-level loop):
     `if (errflag && !interact && !CONTINUEONERROR) { if (!lastval) lastval = 1; }`
     → a zero final status is **forced to 1** ("Make sure a fatal error
     exits with non-zero status"). Only the while-quirk (oldval 0) can hit
     this; until/if/top are already 1.
   - `-c` (init_misc → `zexit(lastval)` directly) and interactive (zexit at
     REPL exit): **no forcing** → the while quirk yields rc=0; until/if/top
     yield rc=1.
4. **EXIT trap** (zsh `dotrap`/`dotrapargs` refuse to run while errflag is
   set; `zexit` clears errflag before `dotrap(SIGEXIT)`):
   - `-c` mode: zsh runs the trap from *inside* the top-level execlist
     (`execstring(cmd, 0, 1, ...)` → execlist tail `if (exiting &&
     sigtrapped[SIGEXIT]) dotrap(...)`), where the pending errflag
     suppresses it; execlist then clears `sigtrapped[SIGEXIT]` unconditionally,
     so zexit's dotrap cannot run it either → **trap skipped on fatal**.
   - script/stdin: execlist runs with exiting=0 (no trap there); zexit
     clears errflag first → **trap runs** (and sees `$?` = the forced/final
     status, since zexit sets `lastval = exit_val` first).
   - interactive: zexit at REPL exit clears errflag first → **trap runs**.
   - forked children (subshell/cmdsub): `execode(..., exiting=1)` → same as
     `-c`: **trap skipped on fatal**, regardless of the parent's mode.
     (rsh's `run_child_list` → `run_exit_trap` already had this rule.)

So the complete status/trap matrix (fatal condition, no prior body runs):

| mode            | while rc | until/if/top rc | EXIT trap runs? |
|-----------------|----------|-----------------|-----------------|
| script file     | 1 (forced from 0) | 1        | yes ($?=forced) |
| stdin pipe      | 1 (forced from 0) | 1        | yes ($?=forced) |
| -c              | 0 (oldval)        | 1        | no              |
| interactive pty | 0 (oldval)        | 1        | yes (at exit)   |

`if` shares the rest-of-list abort and status-1 rule but NOT the status-0
quirk (only `while` has it). The trap runs in script/stdin/interactive even
when fatal — P1.12's blanket "skip trap on fatal_exit" was only correct for
`-c` and children.

## Implementation (hunks, for porting)

Dedicated mechanism: a new `Shell.errflag` field mirroring zsh's errflag,
kept SEPARATE from `fatal_exit` (whose meaning is narrowed to "fatal error
that suppresses the EXIT trap in the -c/child paths"). `fatal_exit` keeps
its existing setters' non-interactive branch; nothing else reads it.

1. **src/shell.rs**: new field `pub errflag: bool` (+ initializer), with
   doc comments; `fatal_exit` doc comment updated (semantics narrowed).
2. **src/exec.rs `expansion_failure`**: sets `errflag = true` in BOTH modes;
   interactive branch now returns `Flow::Exit(1)` (was `Flow::Normal(1)`) —
   the flag, not the flow variant, distinguishes fatal aborts from real
   exits. `fatal_exit` still set only when `!interactive`.
3. **src/exec.rs `run_list`**: at the top of each loop iteration,
   `if self.errflag { return Flow::Normal(self.last_status); }` — mirrors
   zsh execlist's `while (... && !errflag)` loop condition (no further
   sublist starts once the flag is set).
4. **src/exec.rs `CommandKind::While` handler** (shared by while/until):
   - condition flow `Flow::Exit(_) if sh.errflag` → return
     `Flow::Normal(if *until { 1 } else { status })` where `status` is the
     existing oldval variable. Non-fatal `Flow::Exit` (real `exit` builtin,
     ERR_EXIT) still propagates — the `if sh.errflag` guard is essential.
   - after the body match: `if sh.errflag { return Flow::Normal(1); }` —
     zsh's post-body `if (errflag) { lastval = 1; break; }`; catches fatal
     errors in the body and nested-loop swallows (interactive mode would
     otherwise loop forever on `while true; do print *.nomatch; done`).
5. **src/exec.rs `run_exit_trap`**: clears `self.errflag = false` before
   running the trap body (zexit's `errflag = intrap = 0;`), so a fatal
     error earlier cannot truncate the trap body. Child path unchanged.
6. **src/exec.rs `run_string`**: clears `errflag` at entry (zsh clears it
   before each REPL line / sourced file / command string).
7. **src/builtins.rs** (two other fatal_exit setters, same treatment):
   - autoloaded-builtin `Undefined` stub failure: `errflag = true`,
     `fatal_exit` only when `!interactive`, always `Flow::Exit(1)`
     (interactive was `Flow::Normal(1)` — same rationale as hunk 2).
   - getopts readonly-name fatal: `errflag = true`, `fatal_exit` only when
     `!interactive`, always `Flow::Exit(0)` (status 0 preserved; script
     modes still force the final status to 1 via the errflag).
8. **src/main.rs**:
   - script + stdin branches: after `flow_status`,
     `let st = if shell.errflag && st == 0 { 1 } else { st };`
     (zsh_main's forcing; rsh has no CONTINUEONERROR option to gate on).
   - `finish(shell, st, command_string: bool)`: when `!command_string`,
     clears `shell.fatal_exit` before `run_exit_trap()` (zexit-clears-flag
     semantics → trap runs in script/stdin/interactive even on fatal);
     sets `shell.last_status = st` so the trap body's `$?` sees the final
     (forced) status like zexit's `lastval = exit_val`. The `-c` branch
     passes `true` (fatal_exit survives → trap skipped, as before).
9. **src/interactive.rs `run_repl`**: `Flow::Exit(st) if !shell.errflag =>
   return st` — a fatal-class error aborts the line but keeps the REPL
   running; only real exits (exit builtin, ERR_EXIT/errexit) terminate it.
   (Interactive fatal lines now produce Flow::Exit(1) — hunk 2 — so this
   guard is required.)

### Port notes / interactions with in-flight commits

- **P1.15 (mode-dependent EXIT trap `command_string_input` /
  `run_main_exit_trap`)**: hunks 5+8 implement the same rule P1.15 targets
  (trap skipped on fatal only for `-c`/children; runs in
  script/stdin/interactive). When P1.15 lands, reconcile: its
  `run_main_exit_trap` should subsume hunk 8's `finish()` flag-clearing;
  hunk 5 (errflag clear inside `run_exit_trap`) and the `errflag` field
  itself are still needed for hunks 3/4/9. If P1.15 introduces a
  "is command-string input" shell field, hunk 8's `command_string`
  parameter can read it instead of the main.rs branch argument.
- **P1.16 (deferred `((...))` math parse errors)**: NO dependency in either
  direction. The math condition class is deliberately NOT fixed here
  (rsh HEAD parses `((...))` eagerly in parser.rs, so `while ((1+))` fails
  the whole parse). Once P1.16 defers parse errors to runtime status 2
  (no errflag), the math cells fall out of this fix automatically:
  `while ((1+))` → cond status 2 ≠ 0 → loop ends normally → AFTER runs,
  rc=0 (all modes); `until ((1+))` → body runs, condition re-errors →
  infinite loop, exactly like zsh (verified: zsh times out printing BODY
  forever). `if ((1+))`/top-level/func → status 2, list continues, rc=0.
  Verified by design trace; the matrix's d/* cells stay MISMATCH until
  P1.16 lands (documented below).
- **ID side effects through typeset**: unaffected; the bare `UID=7`
  assignment path (assign_var → assign_id_param → Err → expansion_failure)
  is what classes (b) exercises.
- **ERR trap**: rsh has no ERR/ZERR trap implementation at HEAD; if one is
  added later, note zsh's `dotrap(SIGZERR)` also checks errflag.
- The forcing in hunk 8 omits zsh's `!isset(CONTINUEONERROR)` gate because
  rsh has no such option yet; add the gate if the option is implemented.

## Matrix (zsh vs rsh, post-fix)

See /tmp/opencode/wt_whilecond/matrix.sh (+ matrix_pty.py) — run
`bash matrix.sh [rsh-binary]`. 4 condition classes × 5 constructs ×
2 trap variants × 4 modes = 160 cells per shell.

RESULT_PLACEHOLDER

## Suite status

- `cargo test --release`: 37 passed, 0 failed (unchanged).
- `cargo fmt`: clean (see below).
- `cargo clippy --release`: warning count vs baseline.
- `tests/run_compat.sh`: 114 passed, 0 failed (113 existing + new
  119_whilecond_fatal.zsh, which is test119.zsh copied in; the orchestrator
  may renumber). test119.zsh at the repo root is the deliverable; it FAILS
  on HEAD rsh (while-st=1, uid-st=1, oldval-st=1, no T-EXIT) and passes on
  the fixed build, so it pins the fix.
- tests/pty_compsys.py, pty_editor.py, pty_job_control.py: see below.
- ipty6.py probe (8 interactive cases incl. cmdsub/subshell/pipe-mid):
  all match post-fix.
