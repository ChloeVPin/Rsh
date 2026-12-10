x=héllo
echo $x
echo ${#x}
echo ${x:1:2}
y="日本語"
echo $y
echo ${#y}
echo "🎉" '🎉'
echo "mixed: aé中🎉 end"
f() { echo "$1"; }
f "héllo wörld"
