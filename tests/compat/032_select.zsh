printf '2\n1\nq\n' | select x in one two; do
  echo "picked:$x"
done
echo after
