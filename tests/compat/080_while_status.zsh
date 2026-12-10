i=0
while (( i < 3 )); do (( i++ )); done
print -- "count=$i status=$?"

false
while false; do true; done
print -- "empty-while:$?"
until true; do false; done
print -- "empty-until:$?"

i=0
while (( ++i <= 1 )); do (exit 7); done
print -- "body:$?"

while true; do false; break; done
print -- "break:$?"
i=0
until (( ++i > 1 )); do false; continue; done
print -- "continue:$?"
