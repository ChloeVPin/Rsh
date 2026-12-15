//! Benchmark harness for rsh vs zsh.
//!
//! Usage:
//!   rbench [-n runs] [-z zsh] [-r rsh] [workload-filter]
//!   rbench --md            # markdown table for docs
//!
//! Each workload is a script executed with `shell -f -c script`; wall-clock time
//! therefore includes startup, matching what a user experiences.

use std::process::Command;
use std::time::{Duration, Instant};

struct Workload {
    name: &'static str,
    script: &'static str,
    /// Create a directory of fixture files and run there.
    glob_fixture: bool,
}

const WORKLOADS: &[Workload] = &[
    Workload {
        name: "startup",
        script: "exit",
        glob_fixture: false,
    },
    Workload {
        name: "loop-1000",
        script: "for i in {1..1000}; do :; done",
        glob_fixture: false,
    },
    Workload {
        name: "arith-100k",
        script: "i=0; while (( i < 100000 )); do (( i++ )); done",
        glob_fixture: false,
    },
    Workload {
        name: "param-100k",
        script: "x=hello; i=0; while (( i < 100000 )); do y=${x#he}; (( i++ )); done",
        glob_fixture: false,
    },
    Workload {
        name: "func-20k",
        script: "f() { :; }; i=0; while (( i < 20000 )); do f; (( i++ )); done",
        glob_fixture: false,
    },
    Workload {
        name: "builtin-100k",
        script: "i=0; while (( i < 100000 )); do echo -n ''; (( i++ )); done",
        glob_fixture: false,
    },
    Workload {
        name: "cmdsub-1000",
        script: "i=0; while (( i < 1000 )); do x=$(echo hi); (( i++ )); done",
        glob_fixture: false,
    },
    Workload {
        name: "pipeline-200",
        script: "i=0; while (( i < 200 )); do echo hi | cat > /dev/null; (( i++ )); done",
        glob_fixture: false,
    },
    Workload {
        name: "pipeline-ext",
        script: "i=0; while (( i < 200 )); do cat /etc/hosts | wc -l > /dev/null; (( i++ )); done",
        glob_fixture: false,
    },
    Workload {
        name: "cmdsub-ext",
        script: "i=0; while (( i < 200 )); do x=$(cat /etc/hosts); (( i++ )); done",
        glob_fixture: false,
    },
    Workload {
        name: "glob-500x20",
        script: "i=0; while (( i < 20 )); do echo *.txt > /dev/null; (( i++ )); done",
        glob_fixture: true,
    },
    Workload {
        name: "script-mixed",
        script: include_str!("../../benches/mixed.zsh"),
        glob_fixture: false,
    },
];

fn make_fixture() -> std::path::PathBuf {
    let dir = std::env::temp_dir().join(format!("rbench-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&dir);
    std::fs::create_dir_all(&dir).unwrap();
    for i in 0..500 {
        std::fs::write(dir.join(format!("file{:03}.txt", i)), "").unwrap();
    }
    dir
}

fn run_once(shell: &str, script: &str, cwd: Option<&std::path::Path>) -> Duration {
    let mut cmd = Command::new(shell);
    cmd.args(["-f", "-c", script]);
    cmd.stdout(std::process::Stdio::null());
    cmd.stderr(std::process::Stdio::null());
    if let Some(d) = cwd {
        cmd.current_dir(d);
    }
    let t = Instant::now();
    let mut child = cmd.spawn().expect("spawn shell");
    let status = child.wait().expect("wait for shell");
    let elapsed = t.elapsed();
    assert!(status.success(), "{shell}: workload exited with {status}");
    elapsed
}

fn stats(mut v: Vec<Duration>) -> (Duration, Duration, Duration) {
    v.sort();
    let min = v[0];
    let median = v[v.len() / 2];
    let mean = v.iter().sum::<Duration>() / v.len() as u32;
    (min, median, mean)
}

fn fmt_ms(d: Duration) -> String {
    format!("{:.2}", d.as_secs_f64() * 1000.0)
}

fn main() {
    let mut runs = 25usize;
    let mut zsh = "/bin/zsh".to_string();
    let mut rsh = "./target/release/rsh".to_string();
    let mut filter: Option<String> = None;
    let mut md = false;
    let mut args = std::env::args().skip(1);
    while let Some(a) = args.next() {
        match a.as_str() {
            "-n" => runs = args.next().and_then(|s| s.parse().ok()).unwrap_or(25),
            "-z" => zsh = args.next().unwrap_or(zsh),
            "-r" => rsh = args.next().unwrap_or(rsh),
            "--md" => md = true,
            other => filter = Some(other.to_string()),
        }
    }
    if !std::path::Path::new(&rsh).exists() {
        eprintln!("rsh binary not found: {rsh} (cargo build --release first)");
        std::process::exit(1);
    }
    // Make paths absolute so changing the working directory for a workload
    // does not break spawn.
    let rsh = std::fs::canonicalize(&rsh)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or(rsh);
    let zsh = std::fs::canonicalize(&zsh)
        .map(|p| p.to_string_lossy().into_owned())
        .unwrap_or(zsh);
    let fixture = make_fixture();

    if md {
        println!("| workload | zsh median | rsh median | speedup |");
        println!("|---|---:|---:|---:|");
    } else {
        println!(
            "{:<14} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>8}",
            "workload",
            "zsh min",
            "zsh med",
            "zsh mean",
            "rsh min",
            "rsh med",
            "rsh mean",
            "speedup"
        );
    }

    let mut total_z = Duration::ZERO;
    let mut total_r = Duration::ZERO;
    for w in WORKLOADS {
        if let Some(f) = &filter {
            if !w.name.contains(f.as_str()) {
                continue;
            }
        }
        let cwd = if w.glob_fixture {
            Some(fixture.as_path())
        } else {
            None
        };
        // Warmup.
        for _ in 0..3 {
            run_once(&zsh, w.script, cwd);
            run_once(&rsh, w.script, cwd);
        }
        let mut zs = Vec::with_capacity(runs);
        let mut rs = Vec::with_capacity(runs);
        for pair in 0..runs {
            if pair % 2 == 0 {
                zs.push(run_once(&zsh, w.script, cwd));
                rs.push(run_once(&rsh, w.script, cwd));
            } else {
                rs.push(run_once(&rsh, w.script, cwd));
                zs.push(run_once(&zsh, w.script, cwd));
            }
        }
        let (zmin, zmed, zmean) = stats(zs);
        let (rmin, rmed, rmean) = stats(rs);
        total_z += zmed;
        total_r += rmed;
        let speedup = zmed.as_secs_f64() / rmed.as_secs_f64();
        if md {
            println!(
                "| {} | {} ms | {} ms | {:.2}x |",
                w.name,
                fmt_ms(zmed),
                fmt_ms(rmed),
                speedup
            );
        } else {
            println!(
                "{:<14} {:>8}ms {:>8}ms {:>8}ms {:>8}ms {:>8}ms {:>8}ms {:>7.2}x",
                w.name,
                fmt_ms(zmin),
                fmt_ms(zmed),
                fmt_ms(zmean),
                fmt_ms(rmin),
                fmt_ms(rmed),
                fmt_ms(rmean),
                speedup
            );
        }
    }
    if !md && filter.is_none() {
        println!(
            "{:<14} {:>10} {:>10} {:>10} {:>10} {:>10} {:>10} {:>7.2}x",
            "TOTAL(med)",
            "",
            fmt_ms(total_z),
            "",
            "",
            fmt_ms(total_r),
            "",
            total_z.as_secs_f64() / total_r.as_secs_f64()
        );
    }
    let _ = std::fs::remove_dir_all(&fixture);
}
