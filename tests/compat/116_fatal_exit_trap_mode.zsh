# P1.15: fatal errors are input-mode dependent (zsh 5.9). Script-file/stdin
# input — what this harness runs — still runs the EXIT trap when a fatal
# error (nomatch here; also failed ID/readonly assignments, math-expansion
# errors) aborts the shell, and forces the exit status to 1. Only `-c`
# command strings skip the trap on fatal errors; verified manually:
#   zsh -fc 'trap "print T" EXIT; print *.zzzNo'   -> nothing, rc=1
#   zsh -f script.zsh (same body)                  -> T, rc=1
# Contained fatals (subshells, command substitution) never skip the main
# trap, in either mode. The status-override half of the rule (script mode
# exits 1 even when the last flow status was 0, e.g. a failed function-local
# ID assignment) is covered by 114_typeset_id_side_effects.zsh, which needs
# the P1.13 builtins.
trap 'print TRAP-A' EXIT
print START
(print *.zzzNo; print UNREACHED)
print AFTER-SUB
print *.zzzNo
print NEVER