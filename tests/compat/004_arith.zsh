x=5
echo $((x * 2))
(( x += 3 ))
echo $x
(( x > 5 )) && echo big
(( x < 5 )) || echo notsmall
i=0
while (( i < 3 )); do
  echo "w$i"
  (( i++ ))
done
for ((j = 0; j < 3; j++)); do
  echo "f$j"
done
echo $(( 2 ** 10 ))
echo $(( 7 / 2 )) $(( 7 % 2 ))
echo $(( 1 << 4 )) $(( 16 >> 2 ))
echo $(( 5 & 3 )) $(( 5 | 3 )) $(( 5 ^ 3 ))
echo $(( 1 ? 10 : 20 ))
z=abc
echo $(( ${#z} + 1 ))
