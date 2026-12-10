zmodload zsh/datetime
TZ=UTC0
strftime '%Z' 0 >/dev/null
strftime '%Y-%m-%d %T %z | %f %K %L | %N %3. %6. %9. %%N' 0 123456789
strftime '%N %. %8. %0.' 0 999999999
strftime -n -- '-%Y' 0
print ':no-newline'
strftime -s stamp '%Y/%m/%d' -86400
print -- "$stamp"
strftime -rn '%Y-%m-%d %T' '1969-12-31 23:59:59'
print 'reverse-ended'
strftime -rs epoch '%Y-%m-%d' 1970-01-02
print -- "$(( epoch + 1 ))"
values=(before after)
strftime -s 'values[2]' '%Y' 0
print -- "${values[@]}"
strftime -qr '%Y-%m-%d' '1970-01-02 trailing text'
strftime -qr '%Y-%m-%d' invalid
print -- "bad-date:$?"
strftime '%Y' invalid
print -- "bad-epoch:$?"
strftime '%N' 0 1000000000
print -- "bad-nanos:$?"
TZ=EST5 strftime '%F %T %z' 0
strftime '%F %T %z' 0
sample=("${epochtime[@]}")
print -- "${#epochtime} ${#sample}"
(( sample[1] > 0 && sample[2] >= 0 && sample[2] < 1000000000 )) && print valid-clock
slice=(${epochtime[1,2]})
[[ ${epochtime[-1]} = [0-9]* ]] && print -- "indexed:${#slice}"
(( EPOCHSECONDS > 0 && EPOCHREALTIME > 0 && epochtime[1] > 0 && epochtime[-1] >= 0 )) && print arithmetic-clock
