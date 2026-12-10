set -- -a -b val -c x y
while getopts "ab:c" opt; do
  echo "opt=$opt arg=${OPTARG:-}"
done
echo "rest:$@"
set -- -q
getopts "q" o
echo "q:$o"
set -- -Z
getopts "q" o 2>/dev/null
echo "unknown:$o"
