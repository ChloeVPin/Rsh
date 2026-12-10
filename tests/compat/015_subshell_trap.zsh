trap 'echo exiting' EXIT
echo body
x=sub
( x=inner; echo "sub:$x" )
echo "outer:$x"
{ x=brace; }
echo "brace:$x"
( exit 3 )
echo "substatus:$?"
echo end
