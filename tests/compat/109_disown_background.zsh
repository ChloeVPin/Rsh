# Background disown forms: &|, &!, disown, and their statuses.
sleep 0.2 &|
jobs
print -- "pipe:$?"
true &!
jobs
print -- "bang:$?"
sleep 0.2 & disown
jobs
print -- "disown:$?"
sleep 0.2 & disown %99 2>/dev/null
print -- "missing:$?"
(exit 3) &|
print -- "pipe-status:$?"
sleep 0.2 &|
wait
print -- "wait:$?"
