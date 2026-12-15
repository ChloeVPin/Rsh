# getopts + OPTARG/OPTIND (roadmap P1.2). Differential vs zsh 5.9.
# zsh specifics pinned here: OPTIND=1/OPTARG="" at startup; deferred
# OPTIND advance for no-arg/invalid/missing-arg options (IND lags inside
# the loop); OPTARG holds the offending char only in colon mode; OPTARG
# preserved when getopts returns done; readonly name aborts the list with
# status 0; OPTIND<1 clamps to 1 (integer param, arithmetic on assign).
print "init IND=${+OPTIND}:${OPTIND} ARG=${+OPTARG}:[${OPTARG}]"
set -- -a first -b second
while getopts ":ab:" o; do
    print "o=$o ARG=[$OPTARG] IND=$OPTIND"
done
print "done IND=$OPTIND"
set -- -aval
getopts "a:" o
print "attached o=$o ARG=[$OPTARG] IND=$OPTIND"
set -- -b val
OPTIND=1
getopts "b:" o
print "nextparam o=$o ARG=[$OPTARG] IND=$OPTIND"
set -- -x -y
while getopts ":ab:" o; do
    print "inv o=[$o] ARG=[$OPTARG] IND=$OPTIND"
done
print "inv-final IND=$OPTIND"
set -- -x
while getopts "ab:" o; do :; done
print "nonsilent IND=$OPTIND ARG=[$OPTARG]"
set -- -b
while getopts ":b:" o; do print "miss-silent o=[$o] ARG=[$OPTARG]"; done
print "miss-silent IND=$OPTIND"
set -- -b
while getopts "b:" o; do print "miss-plain o=[$o] ARG=[$OPTARG]"; done
print "miss-plain IND=$OPTIND"
set -- -a -b
while getopts "ab:" o; do print "spec o=[$o] ARG=[$OPTARG] IND=$OPTIND"; done
OPTARG=zz
set -- plainword
getopts "a" o
print "preserve ARG=[$OPTARG] IND=$OPTIND"
set -- -- -a
while getopts "a:" o; do print "ddash o=$o"; done
print "ddash IND=$OPTIND"
set -- -xy
while getopts ":x" o; do print "multi o=[$o] ARG=[$OPTARG] IND=$OPTIND"; done
print "multi-final IND=$OPTIND"
OPTIND=0
set -- -a
getopts "a" o
print "zero o=[$o] IND=$OPTIND"
OPTIND=-5
set -- -b v
getopts "b:" o
print "neg o=[$o] ARG=[$OPTARG] IND=$OPTIND"
OPTIND=0x2
set -- -a v -b
getopts "ab:" o
print "hex IND=$OPTIND ARG=[$OPTARG]"
getopts "a:" o -a explicit
print "explicit o=[$o] ARG=[$OPTARG]"
getopts
print "usage rc=$?"
(readonly oo; set -- -a; getopts "a" oo; print "ro-inside")
print "ro-outside"