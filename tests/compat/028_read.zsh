printf 'a b c\n1 2 3\n' | {
  read x y
  echo "[$x][$y]"
  read -A arr
  echo $#arr ${arr[2]}
}
printf 'raw\\nline\n' | { read -r v; echo "[$v]"; }
printf 'esc\\tline\n' | { read v; echo "[$v]"; }
echo "input" | { read v; echo "got:$v"; }
read a b <<< "here string words"
echo "[$a][$b]"
