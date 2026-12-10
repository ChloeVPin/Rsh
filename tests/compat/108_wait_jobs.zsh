# wait: job specs, bare wait status, and $! pids.
(exit 3) & wait %1
print -- "spec:$?"
(exit 5) & wait -n 2>/dev/null
print -- "dashn:$?"
wait
print -- "after:$?"
(exit 7) & wait $!
print -- "pid:$?"
(exit 2) & (exit 4) &
wait %2 %1
print -- "two:$?"
wait
print -- "final:$?"
(sleep 5) & kill %1
print -- "kill:$?"
wait
kill %99 2>/dev/null
print -- "kill-missing:$?"
(sleep 5) & kill -TERM %1
print -- "kill-term:$?"
wait
