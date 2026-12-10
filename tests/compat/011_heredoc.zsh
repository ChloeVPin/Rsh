cat <<EOF
plain
EOF
name=world
cat <<EOF
hello $name
math $((1+2))
cmd $(echo sub)
EOF
cat <<'EOF'
literal $name $(echo no)
EOF
cat <<-EOF
	tabbed
	EOF
cat <<< "here string"
x=5
cat <<EOF2
x is $x
EOF2
