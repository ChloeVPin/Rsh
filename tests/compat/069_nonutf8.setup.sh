#!/usr/bin/env bash
# Fixture for 069_nonutf8.zsh: a script containing a raw 0xff byte and a
# binary data file. macOS APFS rejects non-UTF-8 *filenames*, so only raw
# input/output bytes are exercised here.
printf 'plain\n' > plain.txt
perl -e 'open(my $f, ">", "rawscript.zsh") or die $!; print $f "echo raw:\xff\n"; close $f;'
perl -e 'open(my $f, ">", "rawdata.bin") or die $!; print $f "\xff\xfe\x80\n"; close $f;'
