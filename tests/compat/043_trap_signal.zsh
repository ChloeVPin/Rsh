trap 'echo got-int' INT
kill -INT $$
echo after
trap 'echo got-usr1' USR1
kill -USR1 $$
echo after2
trap - INT
echo done
