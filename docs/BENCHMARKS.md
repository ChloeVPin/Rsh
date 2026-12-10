# Benchmarks

Every "faster" claim in this repository comes from `rbench`, a small Rust
harness in `src/bin/rbench.rs` that runs the same script under `/bin/zsh` and
`rsh` and reports wall-clock medians.

## Environment

- Apple M2 (8 CPU cores), 8 GB RAM
- macOS 27.2.1 (Darwin 27.2.0), arm64
- zsh 5.9 (arm64-apple-darwin26.0)
- rsh 0.1.0, built with `cargo build --release`
  (`opt-level=3`, fat LTO, one codegen unit, `panic=abort`, stripped)
- Rust 1.99.1

## Method

Each workload is a script executed as `shell -f -c <script>`, so the measured
time includes startup, parsing, and execution - what a user actually waits
for. The harness:

1. warms up with 3 runs of each shell,
2. runs 30 pairs, alternating which shell runs first,
3. checks that every invocation succeeds and reports min / median / mean,
   using the **median** for the speedup ratio.

Standard output and error go to `/dev/null`. Both shells are invoked with
`-f` to skip user startup files. The glob workload runs in a pre-created directory of 500
`*.txt` files. The same machine, same scripts, same conditions for both shells.

Reproduce:

```sh
cargo build --release
./target/release/rbench -n 30
./target/release/rbench -n 30 --md
```

## Results (30 runs, medians)

| workload | zsh median | rsh median | speedup |
|---|---:|---:|---:|
| startup | 3.16 ms | 2.95 ms | 1.07x |
| loop-1000 | 3.43 ms | 3.00 ms | 1.14x |
| arith-100k | 37.08 ms | 25.90 ms | 1.43x |
| param-100k | 87.88 ms | 66.55 ms | 1.32x |
| func-20k | 97.02 ms | 16.26 ms | 5.97x |
| builtin-100k | 144.90 ms | 60.35 ms | 2.40x |
| cmdsub-1000 | 664.32 ms | 147.69 ms | 4.50x |
| pipeline-200 | 494.77 ms | 387.20 ms | 1.28x |
| pipeline-ext | 503.68 ms | 485.59 ms | 1.04x |
| cmdsub-ext | 365.92 ms | 376.66 ms | 0.97x |
| glob-500x20 | 18.01 ms | 11.22 ms | 1.61x |
| script-mixed | 5.09 ms | 4.65 ms | 1.09x |

Sum of medians: **2425.26 ms zsh vs 1588.01 ms rsh (1.53x)**.

## Workloads

| name | script |
|---|---|
| startup | `exit` |
| loop-1000 | `for i in {1..1000}; do :; done` |
| arith-100k | `i=0; while (( i < 100000 )); do (( i++ )); done` |
| param-100k | `x=hello; i=0; while (( i < 100000 )); do y=${x#he}; (( i++ )); done` |
| func-20k | `f() { :; }; i=0; while (( i < 20000 )); do f; (( i++ )); done` |
| builtin-100k | `i=0; while (( i < 100000 )); do echo -n ''; (( i++ )); done` |
| cmdsub-1000 | `i=0; while (( i < 1000 )); do x=$(echo hi); (( i++ )); done` |
| pipeline-200 | `i=0; while (( i < 200 )); do echo hi \| cat > /dev/null; (( i++ )); done` |
| pipeline-ext | `i=0; while (( i < 200 )); do cat /etc/hosts \| wc -l > /dev/null; (( i++ )); done` |
| cmdsub-ext | `i=0; while (( i < 200 )); do x=$(cat /etc/hosts); (( i++ )); done` |
| glob-500x20 | `i=0; while (( i < 20 )); do echo *.txt > /dev/null; (( i++ )); done` (500 files) |
| script-mixed | `benches/mixed.zsh`: loops, `case`, arrays, parameter modifiers, arithmetic, 100 function calls |

## Analysis

- **Startup** - the dominant cost is process creation and dyld for both
  shells; rsh does less work after that (small Rust binary, no option tables to
  initialize, no rc files).
- **Loops / builtins / functions** - rsh runs builtins in-process
  with no fork, dispatches functions through an AST stored as `Rc<Command>`,
  and takes a fast path in `set_var` for attribute-free variables.
- **Arithmetic** - `(( ))` is parsed to an AST once and evaluated
  against variables in place; numeric reads avoid cloning variable contents.
- **Parameter expansion** - literal-pattern trims are matched and
  appended straight into the field buffer, skipping intermediate vectors and
  strings; patterns are `Cow`-borrowed.
- **Command substitution** - `$(echo hi)` is a single side-effect-free
  builtin, so it is captured through a temporary fd instead of forking a
  subshell.
- **Pipelines** - downstream elements are forked first, then a pure
  builtin head runs in the parent, removing one fork from `echo ... | cmd`.
- **Globbing** - directory scan with a direct pattern matcher; no
  per-entry allocation beyond the name.

### Fork-bound workloads

External command substitution remained slower in rsh in this run.

### What was measured and rejected

A `#![no_main]` entry point (skipping Rust's runtime init) measured 1.35x
startup versus 1.38x in the same conditions - within noise - while complicating
the entry point, so it was reverted. No change is kept unless it moves a
measured number.

## Caveats

- Medians vary with machine load. Small gaps, including startup and
  fork/exec-heavy workloads in this run, can change direction.
- The benchmark harness measures end-to-end process time, not CPU time.
- These numbers compare against **bare** zsh 5.9, not a framework-heavy
  configuration such as Oh My Zsh; beating a bloated config would be easy and
  meaningless.
