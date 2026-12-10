f() { g inner; }
g() { echo "funcstack=$funcstack"; }
f
echo "sub0=$ZSH_SUBSHELL"
( echo "sub1=$ZSH_SUBSHELL"; ( echo "sub2=$ZSH_SUBSHELL" ) )
echo "subafter=$ZSH_SUBSHELL"
x=$(echo "csub=$ZSH_SUBSHELL")
echo $x
setopt extendedglob
x=foobar
case $x in
  (#b)(foo)(bar)) echo "m1=$match[1] m2=$match[2]" ;;
esac
case abc in (a*) echo plain-group ;; esac
case x in a|b) echo alt ;; x) echo x ;; esac
