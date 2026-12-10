setopt extendedglob
x=foobar
echo "${x/(#b)(foo)(bar)/$match[2]-$match[1]}"
x=abcabc
echo "${x//(#b)(a)(b)/$match[2]$match[1]}"
echo "${x/(#b)(a)(b)/[$match[1]]}"
y="a1 b2 c3"
echo "${y//(#b)([a-z])([0-9])/$match[2]$match[1]}"
z=abc
echo "${z//(#b)(a*)/<$match[1]>}"
x=foobar
echo "${x/(#b)(foo)(bar)/M=[$MATCH]}"
echo "${x/(#m)(foo)(bar)/M=[$MATCH]}"
