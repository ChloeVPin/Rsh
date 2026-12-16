# Roadmap — full zsh 5.9 port

Goal: every zsh 5.9 feature ported to rsh with zsh-identical observable
behavior. This file is the work queue and the persistent memory of the effort:
pick the highest-priority unchecked item, probe zsh, implement, test, commit
(this file updated in the same commit). Never regress the suite:
`cargo test` + `bash tests/run_compat.sh` (109 cases) + pty tests.

Decision rule for ambiguity: match what `/bin/zsh` 5.9 on this machine
actually does, verified empirically. Log every judgment call in the Decision
log at the bottom. WONTDO items get a one-line reason and stay listed.

Regenerate the audit with (from repo root):

```sh
Z=/bin/zsh; R=./target/release/rsh
$Z -fc 'print -l ${(k)builtins}'    | sort > /tmp/zb   # vs $R -fc 'print -l ${(k)builtins}'
$Z -fc 'print -l ${(k)options}'     | sort > /tmp/zo   # vs $R likewise
$Z -fc 'zmodload zsh/parameter; print -l ${(k)parameters}' | sort > /tmp/zp
$Z -fc 'zmodload zsh/parameter; print -l ${(k)widgets}'   | sort > /tmp/zw
ls /usr/lib/x86_64-linux-gnu/zsh/5.9/zsh/                # module .so list
find /usr/share/zsh -name '_*' -type f | wc -l           # 998 completion fns
```

## Audit snapshot (2026-12-15, Ubuntu zsh 5.9)

- builtins: zsh 103, rsh 98 names differ; 23 zsh builtins absent from rsh
  (rsh's "extras" are natively-implemented zsh modules — fine).
- options: zsh 197, rsh 52; ~145 zsh options unimplemented (incl. aliases).
- special parameters: zsh 191, rsh 77; ~114 absent.
- modules: 37 shipped by zsh; rsh implements ~21 natively; 16 absent.
- ZLE widgets: zsh $widgets has 386 keys (incl. dotted internal aliases);
  rsh has no $widgets parameter; registry in zle_defaults.rs needs a proper
  extraction for an exact diff (do this inside the P4 widget item).
- completion functions: 998 in zsh fpath; rsh has native helpers + compinit
  scanning (corpus tested area-by-area inside P4 items, not per-file).
- history expansion: `!!` etc. behave identically in `-c` mode in both shells
  (both: command not found). Interactive-mode parity is covered by pty tests;
  COMPATIBILITY.md's "not performed" line refers to non-interactive and is
  accurate — doc wording tightened in the docs item below.

## P0 — divergences (fix first)

- [x] P0.1 `$options` canonical names diverge: rsh listed `HISTIGNORDUPS`,
      zsh lists `HISTIGNOREDUPS` (commit 0c4874b; old misspelling now
      rejected like zsh; compat test 110). The remaining rsh canonical names
      match zsh's keys; NOUNSET is a deliberate rsh-only extension (Decision
      log).
- [x] P0.2 COMPATIBILITY.md internal contradiction on history expansion —
      resolved: Limitations now states the mode-accurate rule (interactive
      input only), verified empirically: `-c`, stdin, and sourced-file input
      all leave `!!` unexpanded identically in zsh 5.9 and rsh; the engine is
      gated on the interactive tty path (main.rs) and covered by 8 unit tests
      (interactive::tests::bang_* et al.).

## P1 — core language & special parameters

- [x] P1.1 Special params: UID EUID GID EGID USERNAME PPID (+ USER verified
      as pure env passthrough in both shells — no action) — done.
      Verified zsh semantics empirically (zshparam + probes): values from
      getuid/geteuid/getgid/getegid/getpwuid/getppid, overriding inherited
      environment; PPID read-only; assignment goes through arithmetic
      evaluation (`UID=i` uses $i, `0x10`→16, `010`→10 decimal, unknown
      names→0); UID/EUID/GID/EGID map to setuid/seteuid/setgid/setegid and
      re-read all five params on success (setuid also moves EUID; USERNAME
      follows UID). Failures: errno message with first letter lowercased
      ("failed to change user ID: operation not permitted"); UID family is
      FATAL — rest of the command list skipped, status 1, EXIT trap skipped
      (same family as readonly/expansion fatals); USERNAME never aborts and
      an unknown name is silently ignored (setgid-then-setuid with
      short-circuit, status 0). Prefix form `UID=x cmd`: in-process commands
      apply in the parent and restore afterwards (restore failure fatal for
      the UID family; USERNAME restore reports only), external commands defer
      to the forked child (failure skips the command, child exits 1, parent
      untouched); prefix assignments export the param to the child env.
      Subshell aborts stay in the subshell (status 1). Compat test 111.
- [x] P1.12 EXIT trap must not run on fatal errors — done. Added
      `Shell::fatal_exit` (set by expansion_failure/Undefined-feature/
      getopts-readonly in non-interactive mode); `run_exit_trap()` (shared
      by main `finish` and `run_child_list`) skips the trap when set. Also
      fixed along the way: subshell/cmdsub/procsub children never ran their
      EXIT trap (zsh does); inherited EXIT traps are now suppressed in
      children (marked run at fork; the trap builtin re-arms on a fresh
      set); ERR_EXIT aborts still run the trap (zsh-verified); pipeline-
      element forks run no trap (zsh-verified); fatal errors abort even
      inside `if` conditions (not caught). Compat test 113.
- [x] P1.13 ID side effects through declaration builtins — done. The
      with-value forms (`typeset UID=7`, `local UID=7`, `readonly UID=7`,
      `declare`, `export UID=7`) now run the same setuid()/setgid() path as
      a bare assignment (assign_id_param), with old values recorded for
      restore-at-scope-exit (pop_scope returns the restore error; the three
      function-exit sites and the export/typeset failure sites treat it as
      fatal). zsh quirks reproduced (65-case -fc + 55-case script matrices,
      all statuses match; remaining diffs are message-format-only = P5.1):
      read-only checked before the ID side effect (self-assignment of a
      read-only ID fails); a failed function-local ID assignment aborts the
      body but the function returns status 0 while the top-level/global form
      exits 1; USERNAME failures report but never abort; fatal setters gated
      on `!interactive` (P1.17: no sticky fatal interactively, so children
      keep their traps). Compat test 114 (root caveat documented in-file).
- [x] P1.2 Special params: OPTARG OPTIND + getopts — done. Verified zsh
      semantics empirically (40+ probes): OPTIND seeds as integer 1 and
      OPTARG as "" (neither exported); usage error "not enough arguments"
      status 1; OPTIND<1 clamps to 1 with the variable rewritten (integer
      param, so arithmetic on assign: 0x10→16, abc→0). Option processing
      quirks reproduced: (a) DEFERRED advance — no-arg/invalid/missing-arg
      options mark the word exhausted but keep OPTIND until the next call
      (IND lags inside the loop; final IND matches POSIX); (b) mid-word
      position persists across calls AND across `set --`, keyed on OPTIND:
      the saved position is reused only while OPTIND still holds the value
      the previous call wrote (hidden __rsh_optind/__rsh_optpos); (c)
      OPTARG holds the offending char only in colon mode, emptied in plain
      mode for invalid/missing; (d) missing-arg name is ":" (silent) / "?"
      (plain) with "argument expected after -{c} option" error; invalid
      prints "bad option: -{c}"; (e) OPTARG preserved when getopts returns
      done; (f) readonly NAME variable: error, aborts the list, status 0
      (reported before bad-option/missing messages); readonly OPTARG/OPTIND
      are silently bypassed. Compat test 112.
- [x] P1.14 `$+name` unbraced is-set test — done. `$+name` (no braces)
      expands to 1/0 only when `+` is followed by an identifier or a greedy
      digit run; anything else leaves `$+` literal (zsh's IIDENT rule):
      `$+?`/`$+*`/`$+@`/`$+$`/`$+-`/`$+#`/trailing `$+` stay literal.
      Digit names are positional params via zstrtol (`$+00`≡`$+0` always
      set; `$+1x` is positional 1 + literal "x"; `$+1_2` stops at `_`).
      Subscripts (`$+a[1]` element test, `$+a[@]` param test) and modifier
      chains apply to the 1/0 result (`$+PATH:h`→`.`, `$+PATH:s/1/ONE/`→
      `ONE`, via a new `ParamExp::post_op` that keeps IsSet under `:s`).
      Expands in double quotes, unquoted heredocs, `$(...)`, `eval`,
      `[[ ]]`, subscripts and arith (new `ArithExpr::IsSet`; bare
      `$`/`?`/`#` operands and the bare-`$`→mypid fallthrough now match
      zsh too, so `$(( $+? ))`→pid+lastval and `$(( $+* ))` errors).
      Braced `${+name}` parity: identifier/all-digit names only
      (`${+*}`/`${+?}`/`${+}`/`${+1x}` → bad substitution, rc=1), optional
      `[subscript]`, strict `:modifier` chain (unknown or trailing `:` →
      "unrecognized modifier"). Also fixed two pre-existing lexer hangs:
      heredoc/arith text with a non-expanding `$` never advanced pos
      (infinite loop). Added specials histchars/ZSH_NAME/HISTCMD/COLUMNS/
      TTY (no-terminal values). Compat tests 118/119; probe matrix 10
      files at 100% stdout+status.
- [x] P1.15 Input-mode-dependent fatal handling — done. Fatal errors
      (nomatch, failed ID/readonly assignment, math-expansion) behave
      differently per input mode (zsh 5.9, verified): script-file/stdin
      input runs the EXIT trap anyway and forces exit status 1; `-c`
      command strings skip the trap and keep the last status. Added
      `Shell::command_string_input` + `run_main_exit_trap` (the main shell)
      while `run_exit_trap` (children) keeps the mode-blind skip; the
      `finish` status override gates on `!interactive` too (pty-verified:
      `exit N` after a fatal line keeps N). Discovered bisecting test 114:
      zsh script mode ran the trap on `typeset UID=7` while `-fc` skipped
      it — all earlier trap probes had used `-fc`. Child traps (subshell/
      cmdsub/pipe) are mode-independent. Compat test 116.
- [x] P1.16 Deferred arithmetic parsing — done. zsh parses `((...))` and
      `for ((...))` headers lazily: a syntax error fails only the command
      that reaches it. `((1+))` as an arithmetic COMMAND is non-fatal
      (status 2, the script continues — AST stores Result, exec reports at
      runtime); `for ((init;cond;step))` header parse AND eval errors are
      fatal (Exit(1) + fatal_exit non-interactive; Exit(1) no-flag
      interactive per P1.17) and fire at each part's own evaluation point
      (a bad step only after the first body run; verified with a 25-probe
      matrix, all matching). Math-EXPANSION `$((...))` errors were already
      fatal. Compat tests 115 + 117; pty_fatal k13/k14 now strict.
- [x] P1.17 Interactive fatal model — done. Interactive mode was broken
      two ways: `expansion_failure` returned Normal(1) so the rest of a
      fatal line still ran (zsh aborts it — pty-verified for nomatch,
      readonly violation, math expansion, `||`/`&&`/`!`, function bodies,
      subshells, cmdsub), and the REPL returned on ANY Flow::Exit, so one
      fatal line ended the session. Fixed: expansion_failure returns
      Exit(1) interactively (line abort, no fatal state); the REPL returns
      only when the `exit` builtin set the new `Shell::exiting` flag;
      fatal-class errors abort the rest of the line but the REPL continues,
      the EXIT trap runs at session end, and statuses are never overridden.
      Children are unaffected by the parent's fatal state (nothing sticky
      is set interactively). New pty gate: tests/pty_fatal.py (14 cases,
      zsh-vs-rsh, file-marker assertions); ID/forarith/while-quirk cases
      join it in their commits.
- [x] P1.18 Per-input-unit fatal/trap scoping — done. `source`/`eval` are
      fatal-error input units: a fatal inside them aborts the rest of the
      unit, the builtin absorbs it (source → 126, eval → 1) and the caller
      continues in every mode. Unit-failure statuses: parse error in a
      sourced file → 126, unopenable input → 127 (also for the main
      script), `source /dir` → silent 0. Lookup fixed: `source` = cwd then
      PATH, `.` = PATH only. Landed as a60bfa3 (cherry-picked from the
      P1.18 worktree, conflicts resolved onto the fast-follow helpers).
- [x] P1.12-followup: while/until fatal-condition status quirk (errflag) —
      done. New `Shell.errflag` mirrors zsh's error flag: set by every
      fatal-class error in EVERY input mode via `mark_fatal`; `run_list`
      mirrors execlist's `!errflag` loop condition (a nested construct that
      swallowed the fatal's Exit — the while quirk — still aborts the rest
      of the list); a fatal `while` condition returns the last body status
      (`oldval`, 0 if the body never ran — k12 closed), `until` returns 1;
      forked children suppress their EXIT trap on `errflag` in all modes
      (pty-verified); `run_exit_trap_skipping` clears errflag before the
      trap body (zexit semantics); `run_string` clears it at the start of
      every input unit; script/stdin `finish` forces only a ZERO final
      status to 1 (zsh: `if (!lastval) lastval = 1`) and sets `last_status`
      before the trap so `$?` sees the final status. Compat 121; pty_fatal
      51 pass / 0 fail / 4 known (a4-a7 PS2 continuation).
- [ ] P1.19 Interactive keyword-continuation prompts (PS2 stack): zsh keeps
      prompting with context PS2s (`if> `, `then> `, `while> `, `for> `,
      `quote> `, `cursh> `) until the construct closes; a fatal aborts the
      whole construct. rsh continues quotes/braces with `> ` but parse-
      errors per line on open `if`/`while`/`for` (pty_fatal a4-a7). Also:
      EOF in an open quote BELs and re-prompts (zsh) vs rsh `unmatched '`
      + exit 1; EOF in an open `if`/`while` offers a possibilities list.
      Probe the zsh lexer context stack; fold PROMPT2-4 (P1.5) in.
- [ ] P1.20 Parser/lexer gap batch (review_lexparse.md F10-F18): F10 `[[ ( …
      ) ]]`/`! ( … )`/`|| ( … )` groupings fail (cond_rhs eats `(` with no
      depth tracking — HIGH, silently wrong); F11 input MULTIOS groups only
      `File` targets — `cat <<A <<B` loses the first body (HIGH, silent
      data loss; `setopt nomultios` reproduces); F18 11 redirect forms
      missing (`>!` misparses and CREATES A FILE NAMED `!`, `>>!`, `>>|`,
      `>>&`, `&>|`, …); F15 `foreach i (a b); do … done` one-liner rejected;
      F16 `$[...]` legacy arith unsupported; F17 `((` in argument position
      (`echo ((1))` → zsh prints 1, rsh parse error); F12 backslash-at-EOF
      literal; F13 CRLF `\r` stripped. Fix order: F10 → F11 → F14
      (incremental-parse architecture — schedule deliberately).
- [ ] P1.21 Review MINOR batch: `print -v` with no names panics
      (builtins.rs:690 `&args[i..]`); `bytes_to_string` debug-build overflow
      panic (shell.rs:1671, eager `unwrap_or` double-subtracts `good`);
      `exit` extra args ignored + `exit foo` → rsh 1 vs zsh 0; failed `exec`
      should skip the EXIT trap in ALL modes (zsh; probe first); `kill -Z $$`
      SIGTERM's rsh itself; `select` never sets `$REPLY`; `printf '%*d'`
      doubles the format; assoc-assignment values get globbed; trap ERR /
      TRAPERR / numeric-signal unsupported (parse_signal); rsh-only `read
      -a` (zsh 5.9 lacks it — document or gate); array subscripts 0-based-
      with-clamping vs zsh 1-based-with-empty (see P2.12 audit).
- [ ] P1.3 Special params: FIGNORE CDPATH MAILPATH MAILCHECK (+ mail warning
      semantics on prompt in interactive shells — probe zsh).
- [ ] P1.4 Special params: COLUMNS LINES TTY TMPPREFIX FUNCNEST (COLUMNS/LINES
      must track terminal size interactively — probe with pty).
- [ ] P1.5 Special params: PSVAR PROMPT2 PROMPT3 PROMPT4 PROMPT_SP (PROMPT2-4
      feed continuation prompts; probe zsh multiline behavior).
- [ ] P1.6 Special params: HISTCMD HISTSIZE SAVEHIST HISTFILE HISTCHARS
      LISTMAX (history subsystem params; some may exist partially).
- [ ] P1.7 Special params: ZSH_EVAL_CONTEXT ZSH_EXECUTION_STRING ZSH_NAME
      ZSH_PATCHLEVEL ZSH_ARGZERO (exact zsh 5.9 values/semantics).
- [ ] P1.8 Pseudo-parameters batch A: widgets keymaps signals (zsh/parameter).
      Requires extracting rsh's real widget registry (see P4.1).
- [ ] P1.9 Pseudo-parameters batch B: functions_source patchars nameddirs
      userdirs jobdirs historywords zsh_scheduled_events dis_* arrays.
- [ ] P1.10 Verify glob-qualifier coverage vs zsh's full qualifier set
      (COMPATIBILITY says partial; enumerate zsh 5.9 qualifiers, diff, fill).
- [ ] P1.11 Verify/complete option effects COMPATIBILITY lists as "no effect
      yet" that are cheap: RCS ALIAS-FUNC-DEF? etc. (probe each).

## P2 — builtins & options

Missing builtins (23), grouped; one commit per group:
- [ ] P2.1 Trivial aliases/wrappers: chdir r float integer getln pushln noglob
      unhash limit unlimit where (probe each: zsh defines these as builtins
      aliasing others; match exact behavior incl. `r` = `fc -l -` semantics).
- [ ] P2.2 Shell-control: bye logout suspend ttyctl disable enable
      (disable/enable affect command resolution — probe interaction with
      functions/builtins/externals).
- [ ] P2.3 echotc echoti (terminfo emit; rsh already parses infocmp).
- [ ] P2.4 fc (history list/edit builtin — needs history store; probe -e -r
      -I -D forms, EDITFUL vs $FCEDIT/$EDITOR).
- [ ] P2.5 zregexparse (parse regex into $REPLY? probe exact output).
- [ ] P2.6 zcompile (+ .zwc reading? decide scope: emit zsh-compatible .zwc
      or document divergence; probe `zmodload`/source of .zwc in zsh).
- [ ] P2.7 Options batch A (history): SHARE_HISTORY APPEND_HISTORY
      INC_APPEND_HISTORY INC_APPEND_HISTORY_TIME HIST_IGNORE_ALL_DUPS
      HIST_FIND_NO_DUPS HIST_REDUCE_BLANKS HIST_SAVE_BY_COPY
      HIST_NO_FUNCTIONS HIST_NO_STORE HIST_EXPIRE_DUPS_FIRST
      HIST_IGNORE_SPACE HIST_IGNORE_DUPS (exists?) — needs P1.6 params first.
- [ ] P2.8 Options batch B (behavioral): RC_QUOTES CORRECT CORRECT_ALL
      FLOW_CONTROL ERRRETURN CONTINUE_ON_ERROR WARN_CREATE_GLOBAL
      BADPATTERN CASEMATCH BAREGLOBQUAL GLOB (master switch) KSHGLOB
      AUTO_PUSHD PUSHD_IGNORE_DUPS PUSHD_MINUS MULTIFUNCDEF ALIAS_FUNC_DEF
      + sweep remaining functional options from the audit list.
- [ ] P2.9 Options batch C (zle/display, do with P4): LISTMAX-related
      LIST_* AUTOLIST AUTOMENU BASH_AUTOLIST MENUCOMPLETE SINGLELINEZLE
      ZLE HUP NOTIFY BGNICE (exists as bg_nice? canonicalize) etc.
- [ ] P2.10 Builtin option-parsing model: zsh scans each post-expansion
      argument starting with "-" char-by-char (combined flags like `-nr`,
      unknown flag → "bad option: -{c}" error, flags that take values
      consume the next word, e.g. print's `-v` takes an identifier:
      `print -v 1+1` → "not an identifier: 1+1"); rsh exact-matches whole
      option words and silently treats unknown ones as arguments (verified:
      `opts=-verbose...; print "$opts"` — zsh re-parses the expanded word,
      rsh prints it). Audit which builtins diverge (print confirmed; check
      printf, test/[ , local/declare flags, etc.) and align the parser.
- [ ] P2.11 typeset display: integer params print as `-i10` in zsh
      (`typeset -p OPTIND` → "typeset -i10 OPTIND=1"); rsh prints `-i`.
      Check zsh's full attribute display order/format while there.

## P3 — modules (16 absent; verify-existing first)

### P3 Wave 0 — quick wins (spec: research_p3wave/SPEC.md, one commit each)

- [x] W0.1 `zsh/computil` registered in PROVIDED_MODULES (the eight comp*
      builtins were already native; only the load status was missing).
- [x] W0.2 `zf_*` aliases for zsh/files.
- [ ] W0.3 zsh/system completion: `zsystem` messages + `flock` option
      semantics (-e -r -t -i -u -f, CLOEXEC, lock-fd tracking).
- [x] W0.4 zsh/watch load side effects: WATCH/watch/LOGCHECK/WATCHFMT
      (autoload stubs, per-side realization, unset/resurrect, -u restore,
      collision status 2, reload adoption; env-inherited sides probe-only).
- [ ] W0.5 `$zsh_scheduled_events` + sched builtin alignment (-o, -<n>
      delete, display format, time parsing).
- [ ] W0.6 `echoti` (record terminfo cap TYPE during decode; mini-tparm).
- [ ] W0.7 zleparameter: `$widgets` + `$keymaps`.
- [x] W0.8 zmodload -F message fix for unloaded non-Feature modules.

- [ ] P3.0 Audit existing modules for completeness gaps: zsh/system
      (syspayload sysstop syscont syswakeup flock fstat sysformat?),
      zsh/datetime (strptime builtin — zsh 5.8+), zsh/zutil (zformat?),
      zsh/stat (full forms), zsh/mathfunc (full fn list vs zsh 5.9),
      zsh/parameter (reswords etc.), zsh/files (movebits setuid setgid?).
- [ ] P3.1 zsh/deltochar: delchar/delchar-region widgets + delchar builtin.
- [ ] P3.2 zsh/computil: probe what it provides (compadd-era helpers).
- [ ] P3.3 zsh/cap: cap builtin (-r -w -x via access(2)).
- [ ] P3.4 zsh/langinfo: probe ($langinfo? charsetml?) then port.
- [ ] P3.5 zsh/nearcolor: color-name -> terminfo mapping for completions.
- [ ] P3.6 zsh/attr: probe (setattr/getattr?) then port.
- [ ] P3.7 zsh/clone: probe purpose/API then port.
- [ ] P3.8 zsh/newuser: probe purpose/API then port.
- [ ] P3.9 zsh/zleparameter: probe purpose/API then port.
- [ ] P3.10 zsh/pcre: pcre_compile pcre_match pcre_study pcre_regexec
      pcre_version + PCRE_* params (needs a regex backend decision: regex
      crate covers most; document backreference/lookaround divergence).
- [ ] P3.11 zsh/termcap: legacy tgetstr layer — likely WONTDO (terminfo
      covers it); decide with probe.
- [ ] P3.12 zsh/curses: cr* builtins (big; needs terminal init/teardown).
- [ ] P3.13 zsh/db: dbload builtin + $dbload array (gdbm/ndbm readers in
      Rust — no new deps allowed per project policy? decide).
- [ ] P3.14 zsh/zftp: zftp builtin (FTP protocol; large surface, ~40 params).
- [ ] P3.15 zsh/example: WONTDO candidate (documentation example).

## P4 — ZLE / compsys / completion

- [ ] P4.1 Extract rsh's real widget registry into a testable list; diff
      against zsh's 386 $widgets keys (strip dotted aliases first); add
      missing widgets (region ops, rectangle ops, search/history variants,
      case-convert, digit-argument family, ...).
- [ ] P4.2 $widgets/$keymaps parameters (feeds P1.8).
- [ ] P4.3 compsys: _arguments flag sweep vs zsh 5.9 (-A -G -J -K -S -s -w
      -C -D -F -k -1 -2 ...), matcher-list full semantics, compstate fields.
- [ ] P4.4 complist: colors (ZLS_COLORS), headers, completion highlighting.
- [ ] P4.5 compctl full legacy semantics (rsh has a foundation).
- [ ] P4.6 zle options + bindkey completeness sweep (vi-op/visual maps,
      keymap inheritance edge cases).
- [ ] P4.7 Completion corpus smoke tests: run rsh's compinit against a subset
      of zsh's 998 fpath functions; triage crashes/wrong-results vs zsh.

## P5 — cosmetic & docs

- [ ] P5.1 Error-message format decision + alignment pass. Current:
      `rsh: ...` vs zsh `zsh:script:line: ...`. Decide policy (keep rsh
      prefix, match structure?) and apply consistently.
- [ ] P5.2 README benchmark table refresh on Linux (current numbers are
      macOS M2; this box: 1.69x total per rbench).

## WONTDO log

- (none yet)

## Decision log

- 2026-12-15: terminfo hex numerics decoded to decimal (commit 7a44649).
- 2026-12-15: rsh-only NOUNSET option kept (zsh has no such option; it's a
  harmless extension) — revisit if $options parity is required verbatim.
- 2026-12-15: P1.1 — arith-eval errors on ID assignment propagate as fatal
  (`UID='1+'` aborts like zsh's "bad math expression"). `UID+=1` keeps the
  ordinary integer-append path without syscalls (edge; revisit if ever hit).
  Prefix ID assignment on a compsys-helper command drops the syscalls
  (completion-internal, theoretical). typeset/local-with-value deferred to
  P1.13 to keep P1.1 shippable.
- 2026-12-15: P1.2 — reproduce zsh's getopts quirks verbatim even where they
  look like upstream bugs: deferred OPTIND advance for no-arg/invalid/
  missing-arg options (IND lags inside the loop), and mid-word position
  persisting across `set --` keyed on the OPTIND value (hidden
  __rsh_optind/__rsh_optpos). readonly-name abort uses status 0 (zsh:
  `readonly oo; getopts "a" oo; print AFTER` skips AFTER, script exits 0).
  readonly message keeps rsh's "{name}: read-only variable" order (zsh:
  "read-only variable: {name}") — P5.1 aligns all error messages. Usage
  error message/status matched to zsh ("not enough arguments", 1).
- 2026-12-15: P1.12 — child EXIT-trap semantics: a forked subshell/cmdsub/
  procsub runs only a trap set after the fork (inherited trap suppressed at
  fork; `trap ... EXIT` re-arms). Known minor divergence left: a fatal in a
  `while` condition — mode-dependent (refined during P1.15): script-file
  input agrees (status 1, rest skipped); `-c` and interactive input exit 0
  in zsh but 1 in rsh (follow-up item, research agent speccing the full
  matrix). Math-command conditions (`while ((1+))`) instead continue in
  zsh — covered by P1.16's deferred arith parse. `if`-condition fatals
  abort with status 1 in all modes (script/`-c` verified).
- 2026-12-15: P1.15 — fatal-error handling is input-mode dependent:
  script/stdin runs the EXIT trap and forces status 1; `-c` skips the trap
  and keeps the last status; interactive keeps statuses (explicit `exit N`
  wins, pty-verified) and never sets `fatal_exit` for expansion failures
  (pre-existing gate) — the `finish` override additionally gates on
  `!interactive` for safety. Child traps stay mode-blind.
- 2026-12-15: P1.17 — interactive fatal errors abort the rest of the
  current line (Exit flow, not Normal: pty-verified that zsh skips the rest
  of `print *.zzzNo; print AF`, including across `||`/`&&`/`!` and function
  boundaries) but the REPL continues: only the `exit` builtin ends the
  session (new `Shell::exiting` flag). `fatal_exit` stays unset in
  interactive mode so no sticky state leaks into children or the final
  status. Known follow-ups found by review: `command_string_input` is
  session-wide while zsh scopes the fatal/trap rule per input unit (a fatal
  in a sourced file under `-c` skips the trap in rsh but runs it in zsh;
  zsh also exits 126 for fatals in sourced files) — new roadmap item; a
  fatal inside `eval` is absorbed by the enclosing function in zsh but not
  rsh (pre-existing, all fatal paths).
- 2026-12-15: P1.13 — ID side effects run through all declaration forms
  (typeset/declare/local/readonly/export with `NAME=value`), verified with
  65-case `-fc` + 55-case script differential matrices (all statuses match;
  residual diffs are message word-order/prefix only, P5.1): read-only is
  checked before the side effect (even `readonly UID; UID=$UID` fails), a
  failed function-local assignment aborts the body but returns status 0
  (top-level form exits 1), USERNAME failures report but never abort, and a
  failed restore at scope exit is fatal (function-exit sites report it and
  abort the caller's list). All `fatal_exit` setters now gate on
  `!interactive` (P1.17 consistency: no sticky fatal state interactively,
  so child EXIT traps keep running). The widget/compdef scope pops report
  restore failures instead of swallowing them (review finding).
- 2026-12-15: P1.16 — arithmetic parsing is deferred to execution, zsh-
  style. `((...))` commands store a parse Result in the AST: a syntax
  error fails just that command (status 2) and the script continues, where
  previously the whole input died at parse time. `for ((...))` headers are
  split and parsed lazily; init/cond/step parse AND eval errors are fatal
  (same model as expansion failures) and reported at each part's own
  evaluation point — a bad step fires only after the first body run, a bad
  init before the first cond. Ported from the ForArith worktree (d149180,
  25/25 probe matrix) with one adaptation: interactive fatals are Exit(1)
  flows per P1.17 (the worktree predated it and used Normal(1)). Known
  follow-ups from the worktree report, filed under P1.18/P5.1: fatals in
  `source`d files exit 126 in zsh; a fatal inside `eval` is absorbed by
  the enclosing function in zsh but not rsh; arith error wording drift.
- 2026-12-15: P1.14 — `$+name` is-set: flagged deviations (zsh 5.9
  verified): `${+p:1}`-style colon-subscripts after an is-set test are
  substrings of the 1/0 result in zsh but are rejected as unrecognized
  modifiers in rsh (the `${+p:0:1}`→0 case stays unexplained in zsh
  itself); bare `$00`/`$12` still consume one digit (pre-existing, out of
  scope); `$(( $+1x ))` inherits zsh's `0x`→0 number-lexing quirk (rsh:
  "bad hex number"); rsh parses whole files upfront, so a mid-file lex
  error (bad substitution) drops prior stdout that line-by-line zsh would
  have printed — compat test 119 isolates error cases via eval'd
  subshells; `$+HISTFILE` is 1 in rsh (its history subsystem needs the
  param) vs 0 in zsh -f; COLUMNS/TTY keep the no-terminal values even
  interactively.
- 2026-12-16: P3 Wave 0 / W0.1 — `zsh/computil` registered in
  PROVIDED_MODULES; the eight comp* builtins (compdescribe comparguments
  compvalues compquote comptags comptry compfiles compgroups) were already
  native, so only the load status was missing. No feature table for
  computil: `zmodload -F` feature listing for provided modules stays
  deferred (W0.8 fixes only the unloaded-module message).
- 2026-12-16: P3 Wave 0 / W0.2 — `zf_*` builtins (zf_chgrp zf_chmod zf_chown
  zf_ln zf_mkdir zf_mv zf_rm zf_rmdir zf_sync) gated on zsh/files in
  loaded_modules, mirroring the system_builtins pattern; they share the base
  handlers, so their error messages keep the unprefixed name (zsh says
  "zf_mkdir: ..." — message-prefix divergence, recorded in
  COMPATIBILITY.md). Compat test 129 avoids `whence -w` output comparison:
  its "name: type" format is a pre-existing rsh divergence (rsh prints just
  the name), out of W0.2 scope.
- 2026-12-16: P3 Wave 0 / W0.8 — `zmodload -F` on non-Feature modules now
  mirrors zsh's observable behavior (module.c bin_zmodload_features,
  probe-verified): query flags (-l/-L/-e) never load and say "module `X' is
  not yet loaded" (unloaded) or "does not support features" (loaded), -e
  silences both; the set path without feature operands loads like plain
  zmodload; set path WITH operands says "does not support features" and
  leaves the module unloaded (zsh checks operands against the feature
  table, which rsh's provided modules lack). Deferred: full -F for
  provided modules (zsh/files b:mkdir etc. would rc=0 in zsh, rsh says
  "does not support features"); -Fa registration for non-Feature modules
  (zsh: rc=0 + "autoloaded" state); -P feature-list capture; unknown-module
  message tail stays rsh's "module not found" (dlopen path is zsh-only).
  Compat test 130 compares message tails after the last ": " (P5.1 owns the
  {script}:{builtin}:{line}: prefix).
- 2026-12-16: P3 Wave 0 / W0.4 — zsh/watch reworked to zsh's actual
  autoload mechanism (module.c/params.c/Modules/watch.c, probe-verified).
  Startup registers WATCH/watch as PM_AUTOLOAD stubs only (mkbltnmlst.sh →
  autofeatures FEAT_IGNORE, no AUTOALL): LOGCHECK/WATCHFMT do NOT exist
  until the first realization runs boot_ (defaults 60 / "%n has %a %l from
  %m." when absent). The getparamnode trigger fires for the REFERENCED
  side only: a stub reference loads the module (do_module_features promotes
  that stub), and boot_'s getnode on the other side promotes it too when it
  is still a stub — but an absent side (stub removed by `unset`) or a plain
  environment side is never created by a load (probe ME/MA). Realized sides
  start empty (boot_'s mkarray(NULL) resets the shared char**; no adoption
  on a fresh load). unset: a real special side survives as PM_UNSET (rsh
  holds the Var aside) and the next assignment resurrects it unconditionally
  (no arming/dirty flags); a stub or plain side is removed and the next
  assignment creates a plain parameter. `zmodload -u` removes the real sides
  (pending resurrections die), restores the stubs, leaves LOGCHECK/WATCHFMT
  and plain (collided) sides untouched, and on an unloaded module still
  succeeds (rc=0) re-adding stubs. Explicit load of a loaded module is
  require_module → do_module_features only: no boot_, no storage reset, and
  missing/stub sides are (re)created ADOPTING the live shared storage
  (probe MC: re-created WATCH joins "p:q"); a plain side makes every later
  load report status 2 (two addparamdef error lines) while still loading.
  $parameters scan renders stubs "undefined" and never triggers; a
  `$parameters[X]` subscript triggers (getnode). check_watch is gated on
  the loaded state (zsh registers the preprompt checksched only in boot_).
  `log` called while unloaded triggers a full load. Divergences kept:
  $parameters scan lacks the -special/-tied suffixes (pre-existing, rsh
  renders WATCH "scalar" where zsh says "scalar-special"; ${ (t) } is
  correct); $modules shows no "autoloaded" entry for zsh/watch until loaded
  (zsh's bltinmods entry is modulestab-only); the log message format
  (WATCHFMT vs tab-separated listing) stays — utmp has no USER_PROCESS
  entries here so both shells print nothing. Env-inherited WATCH/watch
  (plain side: no stub, never ties, load reports 2, -u skips it silently)
  is probe-verified (AF3-AF5/KA/KB/MD/JB) but not in test 131 — the harness
  cannot inject per-section environment. Compat test 131.
