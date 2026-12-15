#!/usr/bin/env python3
"""err_diff.py — error-MESSAGE differential harness: zsh 5.9 (reference) vs rsh.

Supports roadmap item P5.1 ("Error-message format decision + alignment
pass", docs/ROADMAP.md). Runs a fixed corpus of error scenarios through
both shells in identical conditions, captures stdout / stderr / exit status
SEPARATELY, and reports how much of rsh's error output matches zsh's —
both RAW (byte-exact) and NORMALIZED (after explicit named rewrite rules).

Usage:
  ./tests/err_diff.py                 # classification report (default), exit 0
  ./tests/err_diff.py --strict        # exit 1 if any NORMALIZED mismatch
  ./tests/err_diff.py --category arith  # filter one category
  ./tests/err_diff.py --json out.json         # machine-readable dump
  ./tests/err_diff.py --list-categories
  options: --zsh PATH --rsh PATH --timeout SEC --workers N --keep-sandbox

Invocation modes (deterministic, non-interactive, rc files skipped via -f):
  stdin   (default)  <binary> -f          script fed on stdin
  c                       <binary> -f -c <script>   (stdin = /dev/null)
  c:stdin   scenarios that declare `stdin` data run as -f -c with that
            data on stdin (script and data cannot share one stdin)
  A subset of scenarios additionally runs in `c` mode (also_c flag) so the
  -c message format is covered too.
Every script is fed with exactly one trailing newline appended (real scripts
end in a newline, and zsh treats the newline after a for/while header as an
implicit 'do' — the corpus must reach both shells identically).

Normalization: rules are applied to stdout AND stderr before the NORMALIZED
comparison, in the order listed below. RAW comparison is always also done,
and the report always shows raw output so normalization can be audited.
  prefix     ^zsh:   ->  rsh:           (shell-name prefix alignment)
  builtincmd ^rsh:cmd:N: -> cmd:        (zsh -c builtin-error prefix form)
  evalprefix ^(eval):N: -> rsh:          (eval-context prefix)
  lineno     ^rsh:N:   ->  rsh:          (line-number plumbing)
  oserror    " (os error N)" -> ""       (Rust errno wrapper suffix)
  panicpid   "thread 'main' (N) panicked" -> "thread 'main' panicked"
             (keeps rsh panic messages comparable across runs)

Environment: minimal fixed env (PATH/HOME/TERM/locale...), fresh per-scenario
cwd+home under a sandbox dir, per-invocation timeout (SIGKILL on expiry,
own session so a stopped shell cannot freeze the harness). Python 3
stdlib only. Deterministic: fixed scenario order, results collected in
corpus order.
"""

import argparse
import concurrent.futures
import json
import os
import re
import shutil
import subprocess
import sys
import tempfile
import time

DEFAULT_ZSH = "/bin/zsh"
DEFAULT_RSH = "/home/chloe-vm/Rsh/target/release/rsh"

# --------------------------------------------------------------------------
# Normalization rules (explicit, named, ordered). Applied to stdout+stderr
# before the NORMALIZED comparison. RAW comparison is byte-exact.
# --------------------------------------------------------------------------
RULES = [
    ("prefix",
     re.compile(r"^zsh:", re.M),
     "rsh:"),
    ("builtincmd",
     re.compile(r"^rsh:([A-Za-z_][A-Za-z0-9_]*):\d+: ", re.M),
     r"\1: "),
    ("evalprefix",
     re.compile(r"^\(eval\):\d+: ", re.M),
     "rsh: "),
    ("lineno",
     re.compile(r"^(rsh):\d+: ", re.M),
     r"\1: "),
    ("oserror",
     re.compile(r" \(os error \d+\)"),
     ""),
    ("panicpid",
     re.compile(r"thread 'main' \(\d+\) panicked"),
     "thread 'main' panicked"),
]

RULE_DESC = {
    "prefix": "^zsh: -> rsh: (shell-name prefix)",
    "builtincmd": "^rsh:cmd:N: -> cmd: (zsh -c builtin-error prefix)",
    "evalprefix": "^(eval):N: -> rsh: (eval-context prefix)",
    "lineno": "^rsh:N: -> rsh: (line numbers)",
    "oserror": "' (os error N)' -> '' (Rust errno suffix)",
    "panicpid": "strip pid from Rust panic banner",
}


def normalize(text):
    for _name, rx, repl in RULES:
        text = rx.sub(repl, text)
    return text


# --------------------------------------------------------------------------
# Corpus. Fields:
#   id      unique scenario id
#   cat     category (see CATEGORIES)
#   script  shell script text (fed via stdin, or -c)
#   stdin   optional stdin data (forces c:stdin mode)
#   also_c  also run the scenario in -c mode (subset for -c coverage)
#   note    analyst note: guessed roadmap target + severity
# --------------------------------------------------------------------------
def S(id, cat, script, stdin=None, also_c=False, note=""):
    return {"id": id, "cat": cat, "script": script, "stdin": stdin,
            "also_c": also_c, "note": note}


CATEGORIES = [
    "cmd_notfound", "builtin_options", "expansion", "parameters",
    "redirection", "arithmetic", "declarations", "syntax", "files",
    "jobs", "traps", "misc",
]

SCENARIOS = [
    # ---------------- command not found ----------------
    S("cn_plain", "cmd_notfound", "nosuchcmd", also_c=True,
      note="P5.1: prefix-only (expect raw diff, norm match)."),
    S("cn_flags", "cmd_notfound", "nosuchcmd --flag",
      note="P5.1: prefix-only."),
    S("cn_command_prefix", "cmd_notfound", "command nosuchcmd",
      note="P5.1: prefix-only."),
    S("cn_exec", "cmd_notfound", "exec nosuchcmd",
      note="P5.1: prefix-only; status 127 both."),

    # ---------------- builtin options ----------------
    S("bo_print_Z", "builtin_options", "print -Z x", also_c=True,
      note="P2.10: rsh print does not validate options at all (prints '-Z x', rc 0); zsh 'print: bad option: -Z' rc 1."),
    S("bo_print_nZ", "builtin_options", "print -n -Z",
      note="P2.10: same missing-option-validation family as print -Z."),
    S("bo_print_u99", "builtin_options", "print -u99 x",
      note="P2.10: zsh 'print: bad file number: 99'; rsh silently ignores -u99 (rc 0, no output)."),
    S("bo_print_rn", "builtin_options", "print -rn",
      note="P2.10: zsh parses -r/-n (prints nothing rc 0); rsh prints literal '-rn'."),
    S("bo_print_v", "builtin_options", "print -v",
      note="rsh BUG: panic at builtins.rs (slice index) — 'print: argument expected: -v' in zsh. Panic banner normalized via panicpid rule."),
    S("bo_print_p", "builtin_options", "print -p",
      note="P5.1: wording — zsh 'print: -p: no coprocess' vs rsh 'print: no coprocess'."),
    S("bo_typeset_Q", "builtin_options", "typeset -Q x",
      note="P2.10: zsh 'typeset: bad option: -Q' rc 1; rsh accepts silently (rc 0)."),
    S("bo_read_Z", "builtin_options", "read -Z x",
      note="P5.1/P2.10: zsh 'read: bad option: -Z' rc 1; rsh rc 1 but no message at all."),
    S("bo_read_a", "builtin_options", 'read -a x; print "rc=$? n=$#x a=[$x]"',
      stdin="1 2\n",
      note="P2.10: zsh 5.9 read has no -a ('bad option: -a'); rsh accepts it (array read). Reverse-direction divergence."),
    S("bo_alias_Z", "builtin_options", "alias -Z x=y",
      note="P5.1: zsh 'alias: bad option: -Z'; rsh 'alias: no such alias: -Z' (treats -Z as a name)."),
    S("bo_alias_list", "builtin_options", "alias",
      note="P2.1: zsh -f still defines run-help/which-command aliases; rsh defines none (empty output)."),
    S("bo_whence_Z", "builtin_options", "whence -Z x",
      note="P5.1: zsh 'whence: bad option: -Z'; rsh rc 1 silent."),
    S("bo_jobs_Z", "builtin_options", "jobs -Z",
      note="P5.1: zsh 'jobs: -Z requires one argument'; rsh rc 0 silent."),
    S("bo_disown_Z", "builtin_options", "disown -Z",
      note="P5.1: zsh 'disown: job not found: -Z' rc 127; rsh rc 0 silent."),
    S("bo_setopt_bad", "builtin_options", "setopt nosuchopt",
      note="P5.1: prefix-only (expect norm match)."),
    S("bo_unsetopt_bad", "builtin_options", "unsetopt nosuchopt",
      note="rsh BUG: unsetopt reports 'setopt: no such option' (wrong builtin name). zsh 'unsetopt: no such option: nosuchopt'."),
    S("bo_setopt_Z", "builtin_options", "setopt -Z",
      note="P5.1: wording — zsh \"setopt: can't change option: -Z\" vs rsh 'setopt: no such option: -Z'."),
    S("bo_set_o_bad", "builtin_options", "set -o nosuchopt",
      note="P5.1: zsh 'set: no such option: nosuchopt' rc 1; rsh rc 0 silent."),
    S("bo_unset_Z", "builtin_options", "unset -Z x",
      note="P2.10: zsh 'unset: bad option: -Z'; rsh ignores (rc 0)."),
    S("bo_export_Z", "builtin_options", "export -Z x=1",
      note="Control: both accept (rc 0)."),
    S("bo_builtin_Z", "builtin_options", "builtin -Z x",
      note="P5.1: zsh 'zsh: no such builtin: -Z' vs rsh 'builtin: not a shell builtin: -Z'."),
    S("bo_command_Z", "builtin_options", "command -Z x",
      note="Control: both 'command not found: -Z' rc 127 (norm match)."),
    S("bo_getopts_Z", "builtin_options", "getopts -Z ab",
      note="Control: both rc 1 silent (match)."),
    S("bo_getopts_badarg", "builtin_options",
      'set -- -Z; while getopts "ab" o; do print "got=$o ARG=$OPTARG"; done',
      also_c=True,
      note="P5.1: zsh prefixes 'zsh:1: bad option: -Z', rsh prints bare 'bad option: -Z' — prefix-only."),
    S("bo_test_dashx", "builtin_options", "[ -x ]",
      note="P5.1: zsh accepts unary -x with no arg (rc 0); rsh 'test: argument expected' rc 2."),
    S("bo_test_eq_str", "builtin_options", "[ 1 -eq x ]",
      note="P5.1: zsh '[: integer expression expected: x' rc 2; rsh rc 1 silent."),
    S("bo_test_unary", "builtin_options", "[ ! ]",
      note="P5.1: zsh rc 0; rsh 'test: argument expected' rc 2."),
    S("bo_ulimit_Z", "builtin_options", "ulimit -Z",
      note="P2.10: zsh 'ulimit: bad option: -Z'; rsh ignores -Z, prints 'unlimited' rc 0."),
    S("bo_bindkey_Z", "builtin_options", "bindkey -Z",
      note="P2.10: zsh 'bindkey: bad option: -Z'; rsh treats -Z as a keymap ('\"-Z\" undefined-key' rc 0)."),
    S("bo_history_Z", "builtin_options", "history -Z",
      note="P5.1: zsh 'history: bad option: -Z'; rsh rc 0 silent."),
    S("bo_fc_Z", "builtin_options", "fc -Z",
      note="P2.4: rsh has no fc builtin at all (rc 127 command not found); zsh 'fc: bad option: -Z'."),
    S("bo_where_Z", "builtin_options", "where -Z x",
      note="P2.1: rsh has no where builtin (rc 127); zsh 'where: bad option: -Z'."),
    S("bo_let_Z", "builtin_options", "let -Z x",
      note="Control: both rc 1 silent (match)."),
    S("bo_echo_q", "builtin_options", "echo -q",
      note="Control (task example): both print '-q' rc 0 — echo treats unknown flags as strings."),

    # ---------------- expansion ----------------
    S("ex_nomatch", "expansion", "echo *.zzzNoSuch", also_c=True,
      note="P5.1: prefix-only (expect norm match)."),
    S("ex_nomatch_cmd", "expansion", "ls *.zzzNoSuch",
      note="P5.1: prefix-only."),
    S("ex_dollar_open", "expansion", "echo ${",
      note="P5.1: wording — zsh 'closing brace expected' vs rsh 'unmatched ${'."),
    S("ex_dollar_x_open", "expansion", "echo ${x:-",
      note="P5.1: same 'closing brace expected' vs 'unmatched ${' family."),
    S("ex_dollar_flag_open", "expansion", "echo ${(q",
      note="P5.1: same family (${(q ...)."),
    S("ex_dollar_zflag", "expansion", "echo ${(z)",
      note="P5.1: same family."),
    S("ex_dollar_mod3", "expansion", "x=1; echo ${x:1:2:3}",
      note="P5.1: zsh \"unrecognized modifier `3'\" vs rsh \"bad math expression: unexpected `:3'\"."),
    S("ex_dollar_colon", "expansion", "echo ${x::1}",
      note="Control: both rc 0 (match)."),
    S("ex_dollar_pct", "expansion", "echo ${x%}",
      note="Control: both rc 0 (match)."),
    S("ex_quote_dq", "expansion", 'echo "abc', also_c=True,
      note="P5.1: prefix-only (expect norm match)."),
    S("ex_quote_sq", "expansion", "echo 'abc",
      note="P5.1: prefix-only."),
    S("ex_quote_bt", "expansion", "echo `date",
      note="P5.1: prefix-only ('unmatched `')."),
    S("ex_glob_qual_bad", "expansion", "echo *(bogus)",
      note="P5.1: prefix-only ('unknown file attribute: b')."),
    S("ex_glob_open_paren", "expansion", "echo *(",
      note="P5.1: zsh 'bad pattern: *(<newline>' vs rsh 'unmatched ('."),
    S("ex_brace_open", "expansion", "echo {a,b",
      note="Control: both print literal '{a,b' rc 0 (match)."),
    S("ex_regex_bad", "expansion", "[[ x =~ [ ]]",
      note="P5.1: zsh 'failed to compile regex: Invalid regular expression' vs rsh dumping the regex crate multi-line parse error."),
    S("ex_regex_empty", "expansion", "[[ x =~ ]]",
      note="P5.1: zsh 'parse error: condition expected: x' rc 1; rsh rc 0 silent."),
    S("ex_arith_open", "expansion", "echo $(( ",
      note="P5.1: zsh \"parse error near `$(( '\" vs rsh 'unmatched $(('."),
    S("ex_tilde_user", "expansion", "echo ~nosuchuser",
      note="Semantic: zsh errors rc 1 'no such user or named directory'; rsh expands to literal '~nosuchuser' rc 0."),

    # ---------------- parameters ----------------
    S("pa_readonly_reassign", "parameters", "readonly x=1\nx=2",
      note="P5.1: word order — zsh 'read-only variable: x' vs rsh 'x: read-only variable' (known, ROADMAP P1.2 decision log)."),
    S("pa_readonly_arr", "parameters", "readonly -a a\na+=(1)",
      note="P5.1: same word-order family."),
    S("pa_unset_readonly", "parameters", "readonly x=1\nunset x",
      note="P5.1: zsh 'read-only variable: x' vs rsh 'unset: x: read-only variable' (word order + builtin prefix)."),
    S("pa_undef_msg", "parameters", "echo ${nosuchvar:?msg}",
      note="P5.1: prefix-only (expect norm match)."),
    S("pa_undef_nomsg", "parameters", "echo ${nosuchvar:?}",
      note="P5.1: prefix-only ('nosuchvar: parameter not set')."),
    S("pa_null_subst", "parameters", 'x=""; echo ${x:?}',
      note="P5.1: prefix-only."),
    S("pa_sub_zero", "parameters", "a=(1 2); echo $a[0]",
      note="Semantic: rsh arrays are 0-based (a[0]=1); zsh a[0] is empty. Subscript-base divergence, no explicit roadmap item."),
    S("pa_sub_str", "parameters", "a=(1 2); echo $a[x]",
      note="Semantic: rsh evaluates 'x'->0 then clamps to first elem; zsh empty."),
    S("pa_sub_unclosed", "parameters", "a=(1 2); echo $a[1",
      note="P5.1: zsh 'invalid subscript' vs rsh 'unmatched ['."),
    S("pa_sub_range", "parameters", "a=(1 2); echo $a[3,1]",
      note="Control: both rc 0 empty (match)."),
    S("pa_sub_neg_oob", "parameters", "a=(1 2); echo $a[-99]",
      note="Semantic: zsh empty; rsh clamps to first element."),
    S("pa_sub_str_idx", "parameters", 'a=(1 2); echo $a["x"]',
      note="Semantic: rsh clamps to first element; zsh empty."),
    S("pa_sub_empty", "parameters", "a=(1 2); echo $a[]",
      note="Semantic+P5.1: zsh 'bad math expression: empty string' rc 1; rsh prints first elem rc 0."),
    S("pa_sub_oldstyle", "parameters", "echo $[1/0]",
      note="Semantic: rsh does not support old-style $[...] at all (treats as glob: 'no matches found: $[1/0]'); zsh evaluates (division by zero)."),
    S("pa_oo_bad", "parameters", "[[ -o nosuchopt ]]",
      note="P5.1: zsh rc 3 'no such option: nosuchopt'; rsh rc 1 silent."),
    S("pa_cond_extra", "parameters", "[[ x == y z ]]",
      note="P5.1: zsh \"parse error: condition expected: x\" rc 1; rsh rc 1 silent."),
    S("pa_flag_h", "parameters", "print ${(h)x}",
      note="P5.1: zsh \"error in flags near position 4 in '${(h)x}'\"; rsh silently ignores unknown flag (h)."),

    # ---------------- redirection ----------------
    S("rd_nodir", "redirection", "echo hi > /no/such/dir/f", also_c=True,
      note="P5.1: zsh 'no such file or directory: /no/such/dir/f' vs rsh '/no/such/dir/f: No such file or directory (os error 2)' (word order + errno wrapper)."),
    S("rd_append_nodir", "redirection", "echo hi >> /no/such/dir/f",
      note="P5.1: same family as rd_nodir."),
    S("rd_closed_in", "redirection", "echo hi <&9",
      note="P5.1: zsh '9: bad file descriptor' vs rsh 'dup2(9,0): Bad file descriptor (os error 9)'."),
    S("rd_closed_out", "redirection", "exec 9>&-\necho hi >&9",
      note="P5.1: same bad-file-descriptor family (>&9 after close)."),
    S("rd_read_closed", "redirection", "read x <&9",
      note="P5.1: same bad-file-descriptor family on read."),
    S("rd_fdname", "redirection", "echo hi >&abc",
      note="Control: both rc 0 (named fd accepted)."),

    # ---------------- arithmetic ----------------
    S("ar_div0", "arithmetic", "echo $((1/0))", also_c=True,
      note="P5.1: prefix-only ('division by zero'; expect norm match)."),
    S("ar_mod0", "arithmetic", "echo $((1%0))",
      note="P5.1: prefix-only (zsh also says 'division by zero' for %0)."),
    S("ar_badop_end", "arithmetic", "echo $((1 & ))",
      note="P5.1: zsh 'operand expected at end of string' vs rsh \"operand expected at `\" (rsh format string drops the token and closing quote — BUG)."),
    S("ar_parse_open", "arithmetic", "echo $((1+",
      note="P5.1: zsh \"parse error near `$((1+'\" vs rsh 'unmatched $(( '."),
    S("ar_base", "arithmetic", "echo $((8#9))",
      note="P5.1: zsh \"bad math expression: operator expected at `9'\" vs rsh 'bad number in base 8'."),
    S("ar_var", "arithmetic", "echo $((1x))",
      note="P5.1: zsh \"operator expected at `x'\" vs rsh \"bad math expression: unexpected `x'\"."),
    S("ar_imag", "arithmetic", "echo $((-2 ** 0.5))",
      note="Semantic: zsh 'bad math expression: imaginary power' rc 1; rsh prints NaN rc 0."),
    S("ar_plusplus", "arithmetic", "echo $((1++))",
      note="P5.1: zsh 'lvalue required' vs rsh 'not an lvalue'."),
    S("ar_xy", "arithmetic", "echo $((x y))",
      note="P5.1: zsh \"operator expected at `y'\" vs rsh \"unexpected `y'\"."),
    S("ar_tilde", "arithmetic", "echo $((~))",
      note="P5.1: operand-expected wording family (rsh drops token)."),
    S("ar_bang", "arithmetic", "echo $((!!))",
      note="P5.1: operand-expected wording family."),
    S("ar_shift", "arithmetic", "echo $((1 >> ))",
      note="P5.1: operand-expected wording family."),
    S("ar_assign", "arithmetic", "echo $((x=))",
      note="P5.1: operand-expected wording family."),
    S("ar_empty", "arithmetic", "(( ))",
      note="Control: both rc 1 silent (match)."),
    S("ar_let_plus", "arithmetic", 'let "x=1+"',
      note="P5.1: zsh has no builtin prefix ('bad math expression: operand expected at end of string'); rsh prefixes 'let: ' and drops the token."),
    S("ar_let_bad", "arithmetic", 'let "1+"',
      note="P5.1: operand-expected wording family via let."),
    S("ar_for_hdr", "arithmetic", "for ((i=0; i<1+; i++)); do :; done",
      note="P5.1/P1.16: operand-expected wording family in for-header (deferred arith)."),
    S("ar_undef_var", "arithmetic", "(( nosuchvar ))",
      note="Control (task: undefined var in (( ))): both rc 1 silent (match)."),

    # ---------------- declarations / identifiers ----------------
    S("id_typeset_1x", "declarations", "typeset 1x=1",
      note="P2.10: zsh 'typeset: not an identifier: 1x' rc 1; rsh rc 0 silent."),
    S("id_declare_1x", "declarations", "declare 1x=1",
      note="P2.10: zsh 'declare: not an identifier: 1x'; rsh rc 0 silent."),
    S("id_export_1x", "declarations", "export 1x=1",
      note="P2.10: zsh 'export: not an identifier: 1x'; rsh rc 0 silent."),
    S("id_assign_1x", "declarations", "1x=1",
      note="Control: both 'command not found: 1x=1' rc 127 (norm match)."),
    S("id_function_bad", "declarations", "function 1x { :; }",
      note="Control: both rc 0 (zsh allows non-identifier function names with 'function')."),
    S("id_f_nospace", "declarations", "f(){ :; }\nf",
      note="Parser gap: rsh does not support the no-space 'f(){...}' function sugar (treats 'f(){' as a glob -> nomatch); zsh fine."),
    S("id_arr_assign", "declarations", "a[]=(1)",
      note="P2.10: zsh 'not an identifier: a[]' rc 1; rsh rc 0 silent."),
    S("id_local_out", "declarations", "local x=1",
      note="Control: both rc 0 silent (match)."),

    # ---------------- syntax ----------------
    S("sy_paren_open", "syntax", "echo (",
      note="P5.1: zsh \"bad pattern: (<newline>\" vs rsh \"parse error near `('\"."),
    S("sy_paren_alone", "syntax", "(",
      note="P5.1: same 'bad pattern' vs 'parse error' family."),
    S("sy_bracket_cmd", "syntax", "[",
      note="P5.1: bare '[' test builtin: zsh \": ']' expected\" vs rsh \": missing `]'\" (both rc 2)."),
    S("sy_if_nofi", "syntax", "if true; then echo hi", also_c=True,
      note="P5.1: zsh \"parse error near `\\n'\" vs rsh \"parse error: expected `fi' near end of input\"."),
    S("sy_if_nosemi", "syntax", "if true\nprint A\nfi",
      note="P5.1: 'if' without 'then': same parse-error-wording family (zsh requires 'then')."),
    S("sy_for_nodo", "syntax", "for i in 1 2",
      note="Parser semantics: zsh accepts EOF/newline after for-wordlist as implicit empty 'do' (rc 0, silent); rsh always errors \"expected `do' near end of input\" (without trailing NL zsh also errors: \"parse error near `2'\")."),
    S("sy_for_body", "syntax", "for i in 1 2\nprint A",
      note="Parser semantics: zsh treats newline/';' after for-wordlist as implicit 'do' (prints A twice, rc 0); rsh \"parse error: expected `do' near `print'\" rc 1."),
    S("sy_while_nodo", "syntax", "while true\nprint A\nbreak",
      note="Parser semantics: zsh implicit 'do' after while-condition newline (prints A); rsh errors."),
    S("sy_case_noin", "syntax", "case x in",
      note="P5.1: zsh \"parse error near `\\n'\" vs rsh 'parse error: missing esac'."),
    S("sy_case_noesac", "syntax", "case x in (a) print 1;;",
      note="P5.1: same missing-esac wording family."),
    S("sy_case_badpat", "syntax", "case x in [a- ) print 1;; esac",
      note="Semantic: unclosed bracket class in case pattern — zsh 'bad pattern: [a-<NL>' rc 1; rsh silently accepts (rc 0)."),
    S("sy_and_dangling", "syntax", "true &&",
      note="Parser semantics: zsh accepts trailing '&&' at EOF (rc 0); rsh 'parse error near end of input' rc 1."),
    S("sy_or_dangling", "syntax", "true ||",
      note="Parser semantics: same trailing '||' family."),
    S("sy_empty", "syntax", "",
      note="Control (task: empty command): both rc 0 (match)."),
    S("sy_semi", "syntax", ";",
      note="Control: both rc 0 (match)."),
    S("sy_ddparen", "syntax", "[[ x",
      note="P5.1: zsh \"parse error near `\\n'\" vs rsh \"expected `]]' near newline\"."),
    S("sy_dparen_unary", "syntax", "[[ ! ]]",
      note="P5.1: same [[-parse family ('condition expected' vs \"expected `]]'\"))."),
    S("sy_oo_noarg", "syntax", "[[ -o ]]",
      note="P5.1: zsh 'unknown condition: -o' rc 2; rsh \"parse error: expected `]]'\" rc 1."),
    S("sy_eval_if", "syntax", 'eval "if"',
      note="P5.1: zsh \"parse error near `if'\" vs rsh \"expected `then' near end of input\"."),
    S("sy_eval_semi", "syntax", 'eval ";;"',
      note="Control: both \"parse error near `;;'\" (norm match)."),
    S("sy_break_out", "syntax", "break",
      note="P5.1/semantic: zsh 'break: not in while, until, select, or repeat loop' rc 1; rsh silently rc 0."),
    S("sy_continue_out", "syntax", "continue",
      note="P5.1/semantic: same not-in-a-loop family."),
    S("sy_return_out", "syntax", "return 1",
      note="Control: both rc 1 silent (match)."),
    S("sy_repeat_neg", "syntax", "repeat -1 echo hi",
      note="Control: both rc 0 silent (match)."),

    # ---------------- files ----------------
    S("fi_source_nofile", "files", "source nosuchfile.zsh",
      note="P5.1: zsh 'source: no such file or directory: X' vs rsh 'X: no such file or directory' (word order; both rc 127 — status now aligned by P1.18)."),
    S("fi_dot_nofile", "files", ". nosuchfile.zsh",
      note="P5.1: same family via '.' (zsh prefixes the builtin name '.:'); both rc 127."),
    S("fi_dot_dir", "files", ". /tmp",
      note="Control: '.' on a directory — both rc 0 silent now. (Probes on the pre-P1.18 binary showed rsh rc 1 'Is a directory'; changed by the a60bfa3/P1.18 input-unit fatal scoping.)"),
    S("fi_source_noarg", "files", "source",
      note="P5.1: zsh 'source: not enough arguments' vs rsh 'source: file argument required'."),
    S("fi_cat_nofile", "files", "cat nosuchfile.zsh",
      note="Control: external cat — identical messages (match)."),
    S("fi_zmodload_bad", "files", "zmodload nosuchmodule",
      note="P5.1/P3.0: zsh includes searched .so path + dlerror text; rsh 'module not found' (rsh even prefixes 'zsh:' here)."),

    # ---------------- jobs ----------------
    S("jo_kill_nojob", "jobs", "kill %1",
      note="P5.1: zsh 'kill: %1: no such job' vs rsh '%1: no such job' (rsh drops the builtin prefix)."),
    S("jo_wait_nojob", "jobs", "wait %5",
      note="P5.1: zsh 'wait: %5: no such job' vs rsh 'wait: job not found: %5' (both rc 127)."),
    S("jo_wait_badpid", "jobs", "wait 99999",
      note="P5.1: zsh 'wait: pid 99999 is not a child of this shell' rc 127; rsh rc 127 silent."),
    S("jo_fg", "jobs", "fg",
      note="P5.1: zsh 'fg: no job control in this shell.' vs rsh 'fg: no current job'."),
    S("jo_bg", "jobs", "bg",
      note="P5.1: same no-job-control family."),
    S("jo_kill_Z", "jobs", "kill -Z $$",
      note="Semantic: zsh 'kill: unknown signal: SIGZ' + hint line, rc 1; rsh maps -Z to SIGTERM and kills ITSELF (rc 143/-15)."),
    S("jo_kill_badsig", "jobs", "kill -s NOSIG $$",
      note="Semantic: same unknown-signal family (-s NOSIG)."),

    # ---------------- traps ----------------
    S("tr_badsig", "traps", 'trap "" nosuchsig',
      note="P5.1+status: zsh 'trap: undefined signal: nosuchsig' rc 1; rsh 'trap: bad signal: nosuchsig' rc 0."),
    S("tr_err", "traps", 'trap "echo handled" ERR\nfalse',
      note="Functional gap: rsh parse_signal lacks ERR/TRAPERR/DEBUG — zsh runs the ERR trap (prints 'handled'); rsh 'trap: bad signal: ERR'."),
    S("tr_traperr", "traps", 'trap "" TRAPERR',
      note="P5.1: zsh also rejects TRAPERR ('undefined signal: TRAPERR') rc 1; rsh rc 0 'bad signal'."),
    S("tr_num99", "traps", 'trap "" 99',
      note="P5.1: zsh 'trap: undefined signal: 99' rc 1; rsh 'trap: bad signal: 99' rc 0."),
    S("tr_dash", "traps", 'trap "" -',
      note="P5.1: same undefined-signal family ('-')."),
    S("tr_Z", "traps", 'trap -Z ""',
      note="P5.1: zsh 'trap: undefined signal: ' (empty!) rc 1; rsh 'trap: bad signal: ' rc 0."),
    S("tr_bare", "traps", "trap foo",
      note="P5.1/semantic: zsh 'trap foo' = set SIGTRAP trap (rc 0, silent); rsh executes foo ('command not found: foo') though status is 0 in both (P1.18 changed this; was rc 1 pre-P1.18)."),

    # ---------------- misc builtins ----------------
    S("mi_cd_noent", "misc", "cd /no/such/dir", also_c=True,
      note="P5.1: expect norm match ('cd: no such file or directory: /no/such/dir' both)."),
    S("mi_cd_homedir", "misc", "cd ~nosuchuser",
      note="P5.1: zsh 'no such user or named directory: nosuchuser' vs rsh 'cd: no such file or directory: ~nosuchuser'."),
    S("mi_cd_notdir", "misc", "cd /etc/hostname",
      note="P5.1: zsh 'cd: not a directory: ...' vs rsh 'cd: no such file or directory: ...'."),
    S("mi_cd_Z", "misc", "cd -Z /tmp",
      note="P5.1: zsh 'cd: string not in pwd: -Z' (odd zsh message) vs rsh 'cd: no such file or directory: -Z'."),
    S("mi_popd_empty", "misc", "popd",
      note="P5.1: prefix-only ('popd: directory stack empty')."),
    S("mi_pushd_99", "misc", "pushd +99",
      note="P5.1: zsh 'pushd: no such entry in dir stack' vs rsh 'cd: no such file or directory: +99'."),
    S("mi_pushd_neg", "misc", "pushd -1",
      note="P5.1: same dir-stack family (zsh errors; rsh pushes/rotates rc 0)."),
    S("mi_eval_empty", "misc", 'eval ""',
      note="Control: both rc 0 (match)."),
    S("mi_zformat_extra", "misc", "zformat -f r '%q' 1 2",
      note="P5.1: zsh 'zformat: invalid argument: 1' rc 1; rsh rc 0."),
    S("mi_zformat_noargs", "misc", "zformat -f r",
      note="P5.1: zsh 'zformat: not enough arguments' rc 1; rsh rc 1 silent."),
    S("mi_zformat_P", "misc", "zformat -P r '%q' 1",
      note="P5.1/P2.10: zsh 'zformat: invalid option: -P' rc 1; rsh rc 1 silent."),
    S("mi_printf_z", "misc", "printf '%z'",
      note="P5.1: zsh \"printf: %z: invalid directive\" rc 1; rsh prints '%z' rc 0."),
    S("mi_printf_star", "misc", "printf '%*d' abc 5",
      note="P2.10/P5.1: zsh prints '5'; rsh prints '%*d%*d' (no * width support, format doubled — BUG)."),
    S("mi_unalias_noarg", "misc", "unalias",
      note="P5.1: zsh 'unalias: not enough arguments' rc 1; rsh rc 0 silent."),
    S("mi_unalias_bad", "misc", "unalias nosuchalias",
      note="P5.1: zsh 'unalias: no such hash table element: nosuchalias' rc 1; rsh rc 0 silent."),
    S("mi_suspend", "misc", "suspend",
      note="P2.2: rsh has no suspend builtin (rc 127 command not found); zsh rc 0 no-op non-interactively."),
    S("mi_vared", "misc", "vared x",
      note="Control: both 'vared: no such variable: x' (norm match)."),
    S("mi_strfmt", "misc", "strfmt",
      note="Control: neither has strfmt (rc 127, norm match)."),
    S("mi_mapfile", "misc", "mapfile x",
      note="Control: neither has mapfile under -f (rc 127, norm match)."),
    S("mi_cap", "misc", "cap nosuch",
      note="Control: neither has cap (zsh/cap not loaded; rc 127 norm match) — P3.3 would add it to rsh."),
    S("mi_whence_v", "misc", "whence -v nosuchcmd",
      note="Control: both 'nosuchcmd not found' rc 1 (match)."),
    S("mi_print_P", "misc", "print -P '%#'",
      note="Control: both print '%' (match)."),

    # ---------------- stdin-data scenarios (run as -f -c with data on stdin) ----
    S("sd_read_ok", "misc", 'read x; print "rc=$? x=[$x]"', stdin="hello\n",
      note="Control: stdin plumbing works; both rc 0 x=[hello]."),
    S("sd_read_eof", "misc", 'read x; print "rc=$? x=[$x]"', stdin="",
      note="Control: read at EOF; both rc 1 x=[] (match)."),
    S("sd_while_read", "misc", 'while IFS= read -r l; do print "[$l]"; done',
      stdin="a\nb\n",
      note="Control: while-read loop; both [a][b]."),
    S("sd_select", "misc", 'select x in a b; do print "sel=$REPLY"; break; done',
      stdin="1\n",
      note="Semantic: zsh prompt '?# ' + list on stderr and sets REPLY=1; rsh list has different spacing, no prompt, REPLY empty."),
]


# --------------------------------------------------------------------------
# Runner
# --------------------------------------------------------------------------

def build_env(home):
    env = {
        "PATH": "/usr/bin:/bin",
        "HOME": home,
        "USER": "errdiff",
        "LOGNAME": "errdiff",
        "TERM": "dumb",
        "LANG": "C",
        "LC_ALL": "C",
        "COLUMNS": "80",
        "LINES": "24",
        "PS1": "%# ",
        "PS2": "%_ ",
        "PROMPT": "%# ",
        "RPROMPT": "",
        "HISTFILE": os.path.join(home, ".histfile"),
        "HISTSIZE": "0",
        "SAVEHIST": "0",
    }
    return env


def run_shell(binary, mode, script, stdin_data, cwd, env, timeout):
    """Run one shell in one mode; return {rc, out, err, timed_out}.

    Scripts are normalized to end in exactly one newline (real scripts do;
    zsh's parser also treats the trailing newline of for/while headers as an
    implicit 'do', so the corpus must be fed the same way in both shells).
    """
    text = script if script.endswith("\n") else script + "\n"
    if mode == "stdin":
        argv = [binary, "-f"]
        inp = text.encode()
    elif mode == "c":
        argv = [binary, "-f", "-c", text]
        inp = b""
    elif mode == "c:stdin":
        argv = [binary, "-f", "-c", text]
        inp = (stdin_data or "").encode()
    else:
        raise ValueError(mode)
    try:
        p = subprocess.run(
            argv, input=inp, stdout=subprocess.PIPE, stderr=subprocess.PIPE,
            cwd=cwd, env=env, timeout=timeout, start_new_session=True)
        return {
            "rc": p.returncode,
            "out": p.stdout.decode("utf-8", "replace"),
            "err": p.stderr.decode("utf-8", "replace"),
            "timed_out": False,
        }
    except subprocess.TimeoutExpired:
        return {"rc": None, "out": "", "err": "<TIMEOUT>", "timed_out": True}


def fmt_rc(r):
    if r is None:
        return "TIMEOUT"
    if r < 0:
        return f"{r} (signal {-r})"
    return str(r)


def compare_unit(scen, mode, zres, rres):
    raw = (zres["rc"] == rres["rc"] and zres["out"] == rres["out"]
           and zres["err"] == rres["err"])
    zout, zerr = normalize(zres["out"]), normalize(zres["err"])
    rout, rerr = normalize(rres["out"]), normalize(rres["err"])
    norm = (zres["rc"] == rres["rc"] and zout == rout and zerr == rerr)
    if norm:
        kind = None
    elif zres["rc"] == rres["rc"] and zout == rout:
        kind = "message"
    else:
        kind = "semantic"
    return {
        "id": scen["id"], "mode_suffix": mode, "category": scen["cat"],
        "script": scen["script"], "stdin": scen["stdin"],
        "note": scen["note"],
        "zsh": zres, "rsh": rres,
        "zsh_norm": {"rc": zres["rc"], "out": zout, "err": zerr},
        "rsh_norm": {"rc": rres["rc"], "out": rout, "err": rerr},
        "raw_match": raw, "norm_match": norm, "kind": kind,
    }


def unit_modes(scen):
    modes = ["c:stdin"] if scen["stdin"] is not None else ["stdin"]
    if scen["also_c"] and scen["stdin"] is None:
        modes.append("c")
    return modes


def version_of(binary):
    try:
        p = subprocess.run([binary, "--version"], capture_output=True,
                           timeout=10)
        first = p.stdout.decode("utf-8", "replace").splitlines()
        return first[0] if first else ""
    except Exception:
        return "<unavailable>"


def emit_report(results, meta, summary, out):
    w = out.write
    w("=" * 72 + "\n")
    w(" rsh vs zsh error-message differential (P5.1 support harness)\n")
    w("=" * 72 + "\n")
    w(f"zsh : {meta['zsh']}  [{meta['zsh_version']}]\n")
    w(f"rsh : {meta['rsh']}  [{meta['rsh_version']}]\n")
    w(f"scenarios: {meta['scenarios']}   run-units: {summary['units']} "
      f"(stdin-mode: {summary['stdin_units']}, -c: {summary['c_units']}, "
      f"-c+stdin: {summary['cstdin_units']})\n")
    w("normalization rules applied to stdout+stderr BEFORE normalized "
      "comparison (raw output shown below, always):\n")
    for name in RULE_DESC:
        w(f"  [{name}] {RULE_DESC[name]}\n")
    w("\n")
    w(f"RAW         match: {summary['raw_match']}/{summary['units']} "
      f"({100.0 * summary['raw_match'] / max(1, summary['units']):.1f}%)\n")
    w(f"NORMALIZED  match: {summary['norm_match']}/{summary['units']} "
      f"({100.0 * summary['norm_match'] / max(1, summary['units']):.1f}%)\n")
    w(f"  mismatches: {summary['mismatches']} "
      f"(message-only: {summary['message_only']}, "
      f"semantic (status/stdout differ): {summary['semantic']})\n")
    by = summary["by_category"]
    w("\nper-category (units matched raw / normalized / total):\n")
    for cat in CATEGORIES:
        if cat in by:
            b = by[cat]
            w(f"  {cat:<18} {b['raw']}/{b['norm']}/{b['total']}\n")

    for cat in CATEGORIES:
        units = [u for u in results if u["category"] == cat]
        if not units:
            continue
        w("\n" + "-" * 72 + "\n")
        cat_norm = sum(1 for u in units if u["norm_match"])
        w(f"category: {cat}  ({cat_norm}/{len(units)} normalized matches)\n")
        for u in units:
            tag = "" if u["norm_match"] else (
                " [SEMANTIC]" if u["kind"] == "semantic" else " [message]")
            w(f"\n### [{u['id']}#{u['mode_suffix']}]{tag}\n")
            script = u["script"] if u["script"] else "<empty>"
            w(f"  script: {script!r}\n")
            if u["stdin"] is not None:
                w(f"  stdin : {u['stdin']!r}\n")
            for side in ("zsh", "rsh"):
                r = u[side]
                w(f"  {side:<4}: rc={fmt_rc(r['rc'])} "
                  f"out={r['out']!r} err={r['err']!r}\n")
            if not u["norm_match"]:
                zn, rn = u["zsh_norm"], u["rsh_norm"]
                if zn["out"] != rn["out"]:
                    w(f"  norm out: zsh={zn['out']!r} rsh={rn['out']!r}\n")
                if zn["err"] != rn["err"]:
                    w(f"  norm err: zsh={zn['err']!r}\n"
                      f"            rsh={rn['err']!r}\n")
                if u["note"]:
                    w(f"  note: {u['note']}\n")
    w("\n" + "=" * 72 + "\n")
    w("note kinds: [SEMANTIC] = exit status or stdout differs too; "
      "[message] = status+stdout equal, stderr wording differs.\n")


def main(argv=None):
    ap = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    g = ap.add_mutually_exclusive_group()
    g.add_argument("--report", action="store_true",
                   help="classification report (default), exit 0")
    g.add_argument("--strict", action="store_true",
                   help="exit 1 if any NORMALIZED mismatch")
    ap.add_argument("--category", help="filter one category")
    ap.add_argument("--json", metavar="OUT", help="write machine-readable dump")
    ap.add_argument("--zsh", default=DEFAULT_ZSH)
    ap.add_argument("--rsh", default=DEFAULT_RSH)
    ap.add_argument("--timeout", type=float, default=10.0,
                    help="per-invocation timeout seconds (default 10)")
    ap.add_argument("--workers", type=int, default=8)
    ap.add_argument("--list-categories", action="store_true")
    ap.add_argument("--keep-sandbox", action="store_true")
    args = ap.parse_args(argv)

    if args.list_categories:
        for c in CATEGORIES:
            n = sum(1 for s in SCENARIOS if s["cat"] == c)
            print(f"{c}: {n}")
        return 0

    # sanity: unique ids, known categories
    ids = [s["id"] for s in SCENARIOS]
    if len(ids) != len(set(ids)):
        dupes = sorted({i for i in ids if ids.count(i) > 1})
        print(f"err_diff: duplicate scenario ids: {dupes}", file=sys.stderr)
        return 2
    for s in SCENARIOS:
        if s["cat"] not in CATEGORIES:
            print(f"err_diff: scenario {s['id']} unknown category "
                  f"{s['cat']}", file=sys.stderr)
            return 2

    scenarios = SCENARIOS
    if args.category:
        scenarios = [s for s in SCENARIOS if s["cat"] == args.category]
        if not scenarios:
            print(f"err_diff: no scenarios in category {args.category!r} "
                  f"(known: {', '.join(CATEGORIES)})", file=sys.stderr)
            return 2

    # Deterministic sandbox path (fixed name; scenario cwd paths can leak
    # into output, e.g. pushd/dirs listings — a random mkdtemp name would
    # make raw output differ between runs).
    base = ("/tmp/opencode" if os.path.isdir("/tmp/opencode")
            else tempfile.gettempdir())
    sandbox = os.path.join(base, "rsh_errdiff_sandbox")
    shutil.rmtree(sandbox, ignore_errors=True)
    os.makedirs(sandbox)
    home = os.path.join(sandbox, "home")
    os.makedirs(home, exist_ok=True)
    env = build_env(home)

    meta = {
        "zsh": args.zsh, "rsh": args.rsh,
        "zsh_version": version_of(args.zsh),
        "rsh_version": version_of(args.rsh),
        "scenarios": len(scenarios),
        "rules": [{"name": n, "pattern": rx.pattern, "replacement": rp}
                  for n, rx, rp in RULES],
        "generated_utc": time.strftime("%Y-%m-%dT%H:%M:%SZ", time.gmtime()),
    }

    # Build the ordered unit list (deterministic).
    units = []
    for s in scenarios:
        for m in unit_modes(s):
            units.append((s, m))

    t0 = time.time()
    results = [None] * len(units)

    def do(idx):
        s, m = units[idx]
        d = os.path.join(sandbox, s["id"])
        os.makedirs(d, exist_ok=True)
        zres = run_shell(args.zsh, m, s["script"], s["stdin"], d, env,
                         args.timeout)
        rres = run_shell(args.rsh, m, s["script"], s["stdin"], d, env,
                         args.timeout)
        return idx, compare_unit(s, m, zres, rres)

    with concurrent.futures.ThreadPoolExecutor(
            max_workers=max(1, args.workers)) as ex:
        futs = [ex.submit(do, i) for i in range(len(units))]
        for fut in concurrent.futures.as_completed(futs):
            idx, res = fut.result()
            results[idx] = res
    elapsed = time.time() - t0

    n_units = len(units)
    raw_match = sum(1 for u in results if u["raw_match"])
    norm_match = sum(1 for u in results if u["norm_match"])
    mism = [u for u in results if not u["norm_match"]]
    summary = {
        "units": n_units,
        "stdin_units": sum(1 for u in results if u["mode_suffix"] == "stdin"),
        "c_units": sum(1 for u in results if u["mode_suffix"] == "c"),
        "cstdin_units": sum(1 for u in results
                            if u["mode_suffix"] == "c:stdin"),
        "raw_match": raw_match,
        "norm_match": norm_match,
        "mismatches": len(mism),
        "message_only": sum(1 for u in mism if u["kind"] == "message"),
        "semantic": sum(1 for u in mism if u["kind"] == "semantic"),
        "elapsed_sec": round(elapsed, 2),
        "by_category": {},
    }
    for cat in CATEGORIES:
        cs = [u for u in results if u["category"] == cat]
        if cs:
            summary["by_category"][cat] = {
                "total": len(cs),
                "raw": sum(1 for u in cs if u["raw_match"]),
                "norm": sum(1 for u in cs if u["norm_match"]),
            }

    emit_report(results, meta, summary, sys.stdout)
    print(f"(runtime {summary['elapsed_sec']}s)")

    if args.json:
        doc = {"meta": meta, "summary": summary, "units": results}
        with open(args.json, "w", encoding="utf-8") as f:
            json.dump(doc, f, indent=1, ensure_ascii=False)
            f.write("\n")
        print(f"json written: {args.json}")

    if not args.keep_sandbox:
        shutil.rmtree(sandbox, ignore_errors=True)

    if args.strict and mism:
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())
