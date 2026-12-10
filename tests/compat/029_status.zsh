true
echo $?
false
echo $?
(exit 5)
echo $?
f() { return 4; }
f
echo $?
false && echo no
false || echo yes
true && echo t
! true
echo $?
! false
echo $?
nonexistent_cmd 2>/dev/null
echo $?
for i in 1 2 3; do
  if (( i == 2 )); then
    continue
  fi
  echo "i$i"
done
