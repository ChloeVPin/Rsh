# rsh

A fast, from-scratch Rust rewrite of the Z shell core.

`rsh` aims to be a drop-in shell for real zsh scripting and interactive work
while being measurably faster than bare `zsh` on the paths that dominate shell
usage: startup, builtins, expansion, arithmetic, functions, pipelines and
globbing.

```
                     zsh 5.9        rsh 0.1
startup              2.63 ms        1.92 ms     1.37x
loop-1000            3.55 ms        2.57 ms     1.38x
arith-100k          35.90 ms       23.01 ms     1.56x
param-100k          78.27 ms       55.08 ms     1.42x
func-20k            81.34 ms       13.06 ms     6.23x
builtin-100k       132.37 ms       52.00 ms     2.55x
cmdsub-1000        603.67 ms      131.85 ms     4.58x
pipeline-200       429.49 ms      344.08 ms     1.25x
glob-500x20         15.37 ms        8.31 ms     1.85x
script-mixed         5.24 ms        4.12 ms     1.27x
```

Fork/exec-bound work is at parity, not ahead: `cat file | wc -l` pipelines
1.01x, `x=$(cat file)` 0.99x - both shells are bounded by kernel process
creation. Apple M2, macOS 27.2, zsh 5.9, medians of 30 runs. See
[docs/BENCHMARKS.md](docs/BENCHMARKS.md) for methodology and raw numbers.

## Build

```sh
cargo build --release
```

The binary is `target/release/rsh`. The only dependencies are `libc` and `regex`.

## Use

```sh
rsh -c 'for i in {1..3}; do echo $i; done'
rsh script.zsh
rsh            # interactive
```

`rsh` reads `.rshrc` for interactive configuration, falling back to `.zshrc`
when no `.rshrc` exists.

## Test

```sh
cargo test                     # unit tests
bash tests/run_compat.sh       # differential tests against /bin/zsh
```

The differential suite runs each `tests/compat/*.zsh` case under both shells in
fresh temporary directories and requires identical stdout and exit status.

## Benchmark

```sh
./target/release/rbench -n 30          # table
./target/release/rbench -n 30 --md     # markdown
```

## Documentation

- [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) - how the shell is built
- [docs/COMPATIBILITY.md](docs/COMPATIBILITY.md) - what works, what does not
- [docs/BENCHMARKS.md](docs/BENCHMARKS.md) - performance methodology and results

## License

MIT
