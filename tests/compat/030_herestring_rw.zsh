cat <<< "hello"
cat <<< $'multi\nline'
echo x > rw.txt
cat rw.txt
echo y >> rw.txt
cat < rw.txt
echo z > z.txt
cat <> z.txt
echo appended >> z.txt
cat z.txt
echo "no-clobber test" > nc.txt
setopt noclobber
echo "should fail" > nc.txt 2>/dev/null || echo "clobber blocked"
cat nc.txt
setopt clobber
echo "now works" > nc.txt
cat nc.txt
