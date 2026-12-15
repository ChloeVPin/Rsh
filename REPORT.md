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