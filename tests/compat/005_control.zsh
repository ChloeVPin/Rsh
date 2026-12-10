if true; then echo yes; else echo no; fi
if false; then echo yes; elif true; then echo elif; else echo no; fi
for i in 1 2 3; do echo "for$i"; done
for i in a b; do
  for j in x y; do
    echo "$i$j"
  done
done
i=0
while (( i < 2 )); do echo "while$i"; (( i++ )); done
until (( i >= 4 )); do echo "until$i"; (( i++ )); done
case foo in
  bar) echo bar ;;
  f*) echo foo-like ;;
  *) echo other ;;
esac
case xyz in
  x*) echo x1 ;&
  *) echo fallthrough ;;
esac
case abc in
  a*) echo cont1 ;|
  b*) echo cont2 ;|
  *c) echo cont3 ;;
esac
repeat 3 echo rep
for i in 1 2 3 4 5; do
  if (( i == 2 )); then continue; fi
  if (( i == 4 )); then break; fi
  echo "bc$i"
done
