//! rsh: a fast, from-scratch Rust rewrite of the Z shell core.

mod arith;
mod ast;
mod builtins;
mod compsys;
mod datetime;
mod exec;
mod expand;
mod glob;
mod interactive;
mod lexer;
mod module_features;
mod module_parameter;
mod modules;
mod parser;
mod proc;
mod prompt;
mod shell;
mod system;
mod zle_defaults;

use exec::Flow;
use shell::Shell;

fn main() {
    // The shell itself must survive writes to closed pipes (e.g. a builtin
    // head element of `echo ... | head`); children reset this to default.
    unsafe {
        libc::signal(libc::SIGPIPE, libc::SIG_IGN);
    }
    let args: Vec<String> = std::env::args_os()
        .map(|a| shell::os_to_string(&a))
        .collect();
    let code = real_main(args);
    std::process::exit(code);
}

fn real_main(args: Vec<String>) -> i32 {
    // Activate the locale from the environment, like zsh, so collation and
    // libc formatting follow LC_*.
    unsafe {
        libc::setlocale(libc::LC_ALL, c"".as_ptr());
    }
    shell::init_locale();
    let mut shell = Shell::new();
    let login = args.first().map(|a| a.starts_with('-')).unwrap_or(false);
    shell.options.login = login;

    let mut interactive = false;
    let mut force_stdin = false;
    let mut command: Option<String> = None;
    let mut script: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        let a = args[i].clone();
        if a == "--" {
            i += 1;
            if i < args.len() {
                script = Some(args[i].clone());
                i += 1;
            }
            break;
        }
        if a == "--version" {
            println!(
                "rsh {} (zsh-compatible shell, Rust)",
                env!("CARGO_PKG_VERSION")
            );
            return 0;
        }
        if a == "--help" {
            print_help();
            return 0;
        }
        if a.starts_with('-') && a.len() > 1 {
            let chars: Vec<char> = a[1..].chars().collect();
            let mut k = 0;
            while k < chars.len() {
                match chars[k] {
                    'c' => {
                        i += 1;
                        command = args.get(i).cloned();
                    }
                    'i' => interactive = true,
                    'l' => shell.options.login = true,
                    's' => force_stdin = true,
                    'x' => {
                        shell.options.xtrace = true;
                    }
                    'e' => {
                        shell.options.errexit = true;
                    }
                    'u' => {
                        shell.options.nounset = true;
                    }
                    'n' => {
                        shell.options.noexec = true;
                    }
                    'f' => {
                        shell.options.rcs = false;
                    }
                    'o' => {
                        i += 1;
                        if let Some(o) = args.get(i) {
                            if !shell.set_option(o, true) {
                                eprintln!("rsh: no such option: {o}");
                            }
                        }
                    }
                    'v' => {}
                    'd' => {}
                    'g' => {}
                    'h' | 'k' | 'm' | 'p' | 'r' | 't' | 'b' | 'a' | 'E' | 'F' | 'G' | 'H' | 'J'
                    | 'K' | 'L' | 'M' | 'N' | 'P' | 'R' | 'S' | 'T' | 'U' | 'V' | 'W' | 'X'
                    | 'Y' | 'Z' => {}
                    _ => {}
                }
                k += 1;
            }
        } else if a.starts_with('+') && a.len() > 1 {
            // +o option  /  +x etc: turn options off.
            let chars: Vec<char> = a[1..].chars().collect();
            let mut k = 0;
            while k < chars.len() {
                match chars[k] {
                    'o' => {
                        i += 1;
                        if let Some(o) = args.get(i) {
                            shell.set_option(o, false);
                        }
                    }
                    'x' => {
                        shell.options.xtrace = false;
                    }
                    'e' => {
                        shell.options.errexit = false;
                    }
                    _ => {}
                }
                k += 1;
            }
        } else {
            script = Some(a);
            i += 1;
            break;
        }
        i += 1;
    }
    let rest: Vec<String> = args[i.min(args.len())..].to_vec();

    if let Some(cmd) = command {
        if let Some(first) = rest.first() {
            shell.arg0 = first.clone();
            shell.positional = rest[1..].to_vec();
        } else {
            shell.arg0 = "rsh".to_string();
        }
        // zsh skips the EXIT trap on fatal errors only for -c command
        // strings; script-file/stdin input runs it anyway (P1.15).
        shell.command_string_input = true;
        let flow = shell.run_string(&cmd);
        let st = flow_status(flow);
        return finish(&mut shell, st);
    }

    if let Some(path) = script {
        shell.arg0 = path.clone();
        shell.positional = rest;
        shell.script_name = Some(path.clone());
        let flow = shell.run_source(&path, &shell.positional.clone(), false);
        let st = flow_status(flow);
        return finish(&mut shell, st);
    }

    let stdin_is_tty = unsafe { libc::isatty(0) } == 1;
    if interactive || (stdin_is_tty && !force_stdin) {
        shell.interactive = true;
        shell.options.interactive = true;
        shell.options.monitor = true;
        shell.options.hist_expand = true;
        shell.arg0 = "rsh".to_string();
        shell.positional = rest;
        source_rc_files(&mut shell, login);
        let st = interactive::run_repl(&mut shell);
        return finish(&mut shell, st);
    }

    // Non-interactive stdin.
    shell.arg0 = "rsh".to_string();
    shell.positional = rest;
    let mut raw_stdin = Vec::new();
    use std::io::Read;
    if std::io::stdin().read_to_end(&mut raw_stdin).is_err() {
        return 1;
    }
    let src = shell::bytes_to_string(&raw_stdin);
    let flow = shell.run_string(&src);
    let st = flow_status(flow);
    finish(&mut shell, st)
}

fn flow_status(flow: Flow) -> i32 {
    match flow {
        Flow::Normal(s) | Flow::Return(s) | Flow::Exit(s) => s,
        Flow::Break(_) | Flow::Continue(_) => 0,
    }
}

fn finish(shell: &mut Shell, st: i32) -> i32 {
    // zsh_main(): "Make sure a fatal error exits with non-zero status" —
    // script/stdin input forces a zero final status to 1 when a fatal-class
    // error was recorded; `-c` command strings keep the last status
    // (verified against zsh 5.9: a script running `f() { local UID=7; }`
    // then `f` exits 1 while `zsh -fc` with the same text exits 0, and a
    // subshell containing the function exits 0 in both modes). Interactive
    // sessions keep the last status too: an explicit `exit N` after a fatal
    // line still exits N (pty-verified), and fatal_exit is not set there
    // anyway (mark_fatal gates it). The forcing applies only to a zero
    // status (zsh: `if (!lastval) lastval = 1`): a fatal `while` condition
    // that keeps a non-zero last body status (oldval) exits with it (e.g.
    // 7), matching zsh in script mode as well.
    let st = if shell.fatal_exit && !shell.command_string_input && !shell.interactive && st == 0 {
        1
    } else {
        st
    };
    // zexit() sets lastval to the exit value before running the EXIT trap,
    // so the trap body's $? sees the final (possibly forced) status.
    shell.last_status = st;
    shell.run_main_exit_trap();
    shell.hup_jobs();
    st
}

fn source_rc_files(shell: &mut Shell, login: bool) {
    if !shell.options.rcs {
        return;
    }
    let home = shell.get_str("HOME");
    let exists = |p: &str| std::path::Path::new(p).exists();
    if login {
        for f in [".zprofile", ".zsh_profile"] {
            let p = format!("{home}/{f}");
            if exists(&p) {
                let _ = shell.run_source(&p, &[], false);
            }
        }
    }
    let rshrc = format!("{home}/.rshrc");
    let zshrc = format!("{home}/.zshrc");
    if exists(&rshrc) {
        let _ = shell.run_source(&rshrc, &[], false);
    } else if exists(&zshrc) {
        let _ = shell.run_source(&zshrc, &[], false);
    }
    if login {
        for f in [".zlogin", ".zsh_login"] {
            let p = format!("{home}/{f}");
            if exists(&p) {
                let _ = shell.run_source(&p, &[], false);
            }
        }
    }
}

fn print_help() {
    println!(
        "rsh {} - a fast zsh-compatible shell\n\
         \n\
         Usage: rsh [options] [script [args...]]\n\
         \x20      rsh -c command [name [args...]]\n\
         \n\
         Options:\n\
         \x20 -c cmd    execute cmd\n\
         \x20 -i        interactive\n\
         \x20 -l        login shell\n\
         \x20 -s        read from stdin\n\
         \x20 -e        exit on error\n\
         \x20 -u        error on unset parameters\n\
         \x20 -x        trace commands\n\
         \x20 -n        parse but do not execute\n\
         \x20 -f        skip rc files\n\
         \x20 -o opt    enable option\n\
         \x20 --version print version\n",
        env!("CARGO_PKG_VERSION")
    );
}
