x=foo
case $x in
  $x) echo varpattern ;;
  *) echo other ;;
esac
case "a b" in
  "a b") echo exact ;;
  a*) echo glob ;;
esac
case abc in
  (a*) echo paren-ok ;;
esac
case x in
  x|y) echo alt ;;
  *) echo no ;;
esac
case foo.txt in
  *.txt) echo txt ;;
  *.md) echo md ;;
esac
case foo in
  f?o) echo qmark ;;
esac
case foo in
  [fg]oo) echo class ;;
esac
case foo in
  f*) echo first ;|
  *o) echo continue-match ;|
  z*) echo never ;;
esac
