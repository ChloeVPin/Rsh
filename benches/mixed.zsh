# Mixed script workload: exercises the common scripting paths together.
sum=0
str=""
for i in {1..200}; do
  x=$(( i * 3 ))
  if (( x % 2 == 0 )); then
    sum=$(( sum + x ))
  else
    sum=$(( sum - 1 ))
  fi
  case $i in
    1*) str="ten";;
    *) str="n";;
  esac
  a=(one two three)
  y=${a[2]}
  z=${str:-fallback}
done
f() {
  local t=$1
  echo $(( t + 1 )) > /dev/null
}
for i in {1..100}; do
  f $i
done
echo done > /dev/null
