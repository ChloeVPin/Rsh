mkdir -p d
touch f1
touch f2
chmod +x f2
ln -s f1 lnk
echo "files: $(echo *(.) | tr '\n' ' ')"
echo "dirs: $(echo *(/) | tr '\n' ' ')"
echo "links: $(echo *(@) | tr '\n' ' ')"
echo "exec: $(echo *(*) | tr '\n' ' ')"
echo "null: $(echo *(N) | tr '\n' ' ')"
echo "notdir: $(echo *(^/) | tr '\n' ' ')"
echo "index: $(echo *([1,2]) | tr '\n' ' ')"
echo "sorted: $(echo *(On) | tr '\n' ' ')"
