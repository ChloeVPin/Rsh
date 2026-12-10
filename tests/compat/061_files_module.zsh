zmodload zsh/files
mkdir -p d1/d2
echo x > f1
ln -s f1 link1
[ -L link1 ] && echo link-ok
ln f1 f2
[ -f f2 ] && echo hard-ok
mv f1 f3
[ -e f3 ] && echo moved
rm f2
[ ! -e f2 ] && echo removed
rm -r d1
[ ! -e d1 ] && echo rmdir-ok
mkdir m1
rmdir m1
[ ! -e m1 ] && echo rmdir2-ok
chmod 600 f3
[[ $(ls -ld f3 | cut -c1-10) == "-rw-------" ]] && echo mode-ok
mkdir -m 700 m2
[[ $(ls -ld m2 | cut -c1-10) == "drwx------" ]] && echo dirmode-ok
mkdir t
touch a b
mv a b t
ls t | sort | tr '\n' ' '
echo
rm -f nonexistent
echo "force=$?"
sync
echo done
