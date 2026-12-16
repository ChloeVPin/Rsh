//! Builtin commands.
//!
//! Output builtins write straight to file descriptor 1 with `write(2)` rather
//! than going through Rust's buffered stdout: it is both faster and correct
//! when the descriptor has been redirected.

use crate::arith;
use crate::ast::{List, Redir};
use crate::exec::Flow;
use crate::parser;
use crate::proc;
use crate::shell::{JobState, Shell, Var, VarValue};
use std::ffi::CString;
use std::rc::Rc;

pub fn out(s: &str) {
    write_fd(1, &crate::shell::string_to_bytes(s));
}

pub fn write_fd(fd: i32, mut data: &[u8]) {
    while !data.is_empty() {
        let n = unsafe { libc::write(fd, data.as_ptr() as *const libc::c_void, data.len()) };
        if n <= 0 {
            if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return;
        }
        data = &data[n as usize..];
    }
}

pub fn err(s: &str) {
    write_fd(2, &crate::shell::string_to_bytes(s));
}

pub fn dispatch(shell: &mut Shell, name: &str, args: &[String], redirs: &[Redir]) -> Option<Flow> {
    if !defined_builtin(shell, name) {
        use crate::module_features::FeatureAutoload::*;
        match shell.load_autoloaded_feature('b', name) {
            Absent => return None,
            Loaded => {}
            Unavailable(message) => {
                err(&format!("{message}\n"));
                return Some(Flow::Normal(1));
            }
            Undefined(message) => {
                err(&format!("{message}\n"));
                // Fatal-class error: the errflag aborts the rest of the line
                // in every mode (the REPL continues, P1.17); non-interactive
                // shells also set fatal_exit (the -c/finish trap-suppression
                // marker, P1.15).
                shell.mark_fatal();
                return Some(Flow::Exit(1));
            }
        }
    }
    if name == "exec" {
        return Some(builtin_exec(shell, args, redirs));
    }
    let guard = if redirs.is_empty() {
        None
    } else {
        let plan = match shell.resolve_redirs(redirs) {
            Ok(p) => p,
            Err(e) => {
                shell.error(&e);
                return Some(Flow::Normal(1));
            }
        };
        match shell.apply_redirs_plan(&plan) {
            Ok(g) => Some(g),
            Err(e) => {
                shell.error(&e);
                return Some(Flow::Normal(1));
            }
        }
    };
    let flow = run_builtin(shell, name, args);
    drop(guard);
    Some(flow)
}

pub fn is_builtin(shell: &Shell, name: &str) -> bool {
    defined_builtin(shell, name) || shell.has_builtin_placeholder(name)
}

pub(crate) fn defined_builtin(shell: &Shell, name: &str) -> bool {
    if name == "strftime" {
        return shell.datetime_strftime;
    }
    matches!(
        name,
        ":" | "true"
            | "false"
            | "echo"
            | "print"
            | "printf"
            | "cd"
            | "pwd"
            | "pushd"
            | "popd"
            | "dirs"
            | "test"
            | "["
            | "let"
            | "export"
            | "typeset"
            | "declare"
            | "local"
            | "readonly"
            | "private"
            | "unset"
            | "set"
            | "shift"
            | "source"
            | "."
            | "eval"
            | "exec"
            | "command"
            | "builtin"
            | "type"
            | "which"
            | "whence"
            | "alias"
            | "unalias"
            | "jobs"
            | "fg"
            | "bg"
            | "wait"
            | "disown"
            | "kill"
            | "trap"
            | "read"
            | "umask"
            | "setopt"
            | "unsetopt"
            | "emulate"
            | "hash"
            | "rehash"
            | "exit"
            | "return"
            | "break"
            | "continue"
            | "history"
            | "getopts"
            | "zmodload"
            | "autoload"
            | "unfunction"
            | "functions"
            | "times"
            | "bindkey"
            | "zstyle"
            | "zprof"
            | "log"
            | "zparseopts"
            | "zformat"
            | "zselect"
            | "sched"
            | "vared"
            | "zpty"
            | "ztcp"
            | "zsocket"
            | "mkdir"
            | "rmdir"
            | "rm"
            | "mv"
            | "ln"
            | "chmod"
            | "chown"
            | "chgrp"
            | "sync"
            | "stat"
            | "zstat"
            | "ulimit"
            | "compinit"
            | "compdef"
            | "compctl"
            | "compadd"
            | "compset"
            | "compquote"
            | "zle"
            | "compcall"
            | "comparguments"
            | "compdescribe"
            | "compfiles"
            | "compgroups"
            | "comptags"
            | "comptry"
            | "compvalues"
    ) || crate::module_features::system_builtins(shell).any(|builtin| builtin == name)
        || (files_alias(name) && shell.loaded_modules.contains(FILES_MODULE))
}

/// zsh/files module name; its `zf_*` builtins are load-gated (the
/// unprefixed names are always native in rsh).
const FILES_MODULE: &str = "zsh/files";

/// The `zf_*` builtins zsh/files registers alongside the unprefixed ones
/// (files.c bintab): thin aliases sharing the same handlers.
const FILES_ALIASES: [&str; 9] = [
    "zf_chgrp", "zf_chmod", "zf_chown", "zf_ln", "zf_mkdir", "zf_mv", "zf_rm", "zf_rmdir",
    "zf_sync",
];

fn files_alias(name: &str) -> bool {
    FILES_ALIASES.contains(&name)
}

pub fn builtin_names<'a>(shell: &'a Shell) -> impl Iterator<Item = &'a str> + 'a {
    [
        ":",
        "true",
        "false",
        "echo",
        "print",
        "printf",
        "cd",
        "pwd",
        "pushd",
        "popd",
        "dirs",
        "test",
        "[",
        "let",
        "export",
        "typeset",
        "declare",
        "local",
        "readonly",
        "private",
        "unset",
        "set",
        "shift",
        "source",
        ".",
        "eval",
        "exec",
        "command",
        "builtin",
        "type",
        "which",
        "whence",
        "alias",
        "unalias",
        "jobs",
        "fg",
        "bg",
        "wait",
        "disown",
        "kill",
        "trap",
        "read",
        "umask",
        "setopt",
        "unsetopt",
        "emulate",
        "hash",
        "rehash",
        "exit",
        "return",
        "break",
        "continue",
        "history",
        "getopts",
        "zmodload",
        "autoload",
        "unfunction",
        "functions",
        "times",
        "strftime",
        "bindkey",
        "zstyle",
        "zprof",
        "log",
        "zparseopts",
        "zformat",
        "zselect",
        "sched",
        "vared",
        "zpty",
        "ztcp",
        "zsocket",
        "mkdir",
        "rmdir",
        "rm",
        "mv",
        "ln",
        "chmod",
        "chown",
        "chgrp",
        "sync",
        "stat",
        "zstat",
        "ulimit",
        "compinit",
        "compdef",
        "compctl",
        "compadd",
        "compset",
        "compquote",
        "zle",
        "compcall",
        "comparguments",
        "compdescribe",
        "compfiles",
        "compgroups",
        "comptags",
        "comptry",
        "compvalues",
    ]
    .into_iter()
    .filter(move |name| *name != "strftime" || shell.datetime_strftime)
    .chain(crate::module_features::system_builtins(shell))
    .chain(
        FILES_ALIASES
            .iter()
            .copied()
            .filter(move |_| shell.loaded_modules.contains(FILES_MODULE)),
    )
    .map(|name| -> &'a str { name })
    .chain(
        shell
            .autoload_builtin_names()
            .filter(move |name| !defined_builtin(shell, name)),
    )
}

fn run_builtin(shell: &mut Shell, name: &str, args: &[String]) -> Flow {
    match name {
        ":" | "true" => Flow::Normal(0),
        "false" => Flow::Normal(1),
        "echo" => Flow::Normal(builtin_echo(args)),
        "print" => Flow::Normal(builtin_print(shell, args)),
        "printf" => Flow::Normal(builtin_printf(shell, args)),
        "cd" => Flow::Normal(builtin_cd(shell, args)),
        "pwd" => Flow::Normal(builtin_pwd(shell, args)),
        "pushd" => Flow::Normal(builtin_pushd(shell, args)),
        "popd" => Flow::Normal(builtin_popd(shell, args)),
        "dirs" => Flow::Normal(builtin_dirs(shell, args)),
        "test" => Flow::Normal(builtin_test(shell, args)),
        "[" => {
            let mut a = args.to_vec();
            if a.last().map(|s| s.as_str()) != Some("]") {
                err("[: missing `]'\n");
                return Flow::Normal(2);
            }
            a.pop();
            Flow::Normal(builtin_test(shell, &a))
        }
        "let" => Flow::Normal(builtin_let(shell, args)),
        "export" => builtin_export(shell, args),
        "typeset" | "declare" | "local" | "readonly" | "private" => {
            builtin_typeset(shell, name, args)
        }
        "unset" => Flow::Normal(builtin_unset(shell, args)),
        "set" => Flow::Normal(builtin_set(shell, args)),
        "shift" => Flow::Normal(builtin_shift(shell, args)),
        "source" | "." => {
            if args.is_empty() {
                err("source: file argument required\n");
                return Flow::Normal(1);
            }
            let mut path = args[0].clone();
            if !path.contains('/') {
                // zsh: `source` searches the current directory first, then
                // PATH; `.` is the POSIX dot builtin and searches PATH only
                // (so `source .` and `. missing` fail with 127). Verified
                // against zsh 5.9.
                let mut found = None;
                if name == "source" && std::path::Path::new(&path).is_file() {
                    found = Some(path.clone());
                } else {
                    for d in shell.path_dirs() {
                        let c = d.join(crate::shell::string_to_os(&path));
                        if c.is_file() {
                            found = Some(crate::shell::os_to_string(c.as_os_str()));
                            break;
                        }
                    }
                }
                match found {
                    Some(p) => path = p,
                    None => {
                        err(&format!("{}: no such file or directory\n", args[0]));
                        return Flow::Normal(127);
                    }
                }
            }
            let prev_err = shell.errflag;
            let flow = shell.run_source(&path, &args[1..], true);
            let flow = match flow {
                Flow::Return(st) => Flow::Normal(st),
                other => other,
            };
            // `source` is a fatal-error input unit (zsh): a fatal inside the
            // sourced file aborts the rest of that file but the builtin
            // absorbs it and returns 126, and the caller continues — in
            // every mode (the errflag is the universal fatal marker;
            // `fatal_exit` only carries the non-interactive part).
            if shell.errflag && !prev_err {
                shell.errflag = false;
                shell.fatal_exit = false;
                Flow::Normal(126)
            } else {
                flow
            }
        }
        "eval" => {
            let src = args.join(" ");
            let prev_err = shell.errflag;
            let flow = shell.run_string(&src);
            // `eval` is a fatal-error input unit too: the fatal aborts the
            // rest of the string, the builtin absorbs it and returns 1, and
            // the caller (even the top-level list) continues — in every mode
            // (errflag is the universal fatal marker).
            if shell.errflag && !prev_err {
                shell.errflag = false;
                shell.fatal_exit = false;
                Flow::Normal(1)
            } else {
                flow
            }
        }
        "exec" => unreachable!(),
        "command" => builtin_command(shell, args),
        "builtin" => builtin_builtin(shell, args),
        "type" | "which" | "whence" => Flow::Normal(builtin_type(shell, name, args)),
        "alias" => Flow::Normal(builtin_alias(shell, args)),
        "unalias" => Flow::Normal(builtin_unalias(shell, args)),
        "jobs" => Flow::Normal(builtin_jobs(shell, args)),
        "fg" => Flow::Normal(builtin_fg(shell, args)),
        "bg" => Flow::Normal(builtin_bg(shell, args)),
        "wait" => Flow::Normal(builtin_wait(shell, args)),
        "disown" => Flow::Normal(builtin_disown(shell, args)),
        "kill" => Flow::Normal(builtin_kill(shell, args)),
        "trap" => Flow::Normal(builtin_trap(shell, args)),
        "read" => Flow::Normal(builtin_read(shell, args)),
        "umask" => Flow::Normal(builtin_umask(args)),
        "setopt" => Flow::Normal(builtin_setopt(shell, args, true)),
        "unsetopt" => Flow::Normal(builtin_setopt(shell, args, false)),
        "emulate" => Flow::Normal(builtin_emulate(shell, args)),
        "hash" | "rehash" => {
            shell.hash_invalidate();
            Flow::Normal(0)
        }
        "exit" => {
            let st = args
                .first()
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(shell.last_status);
            // Mark the shell as exiting so the interactive REPL returns on
            // this Exit flow; other Exit flows only abort the current line
            // interactively (roadmap P1.17).
            shell.exiting = true;
            Flow::Exit(st & 0xff)
        }
        "return" => {
            let st = args
                .first()
                .and_then(|s| s.parse::<i32>().ok())
                .unwrap_or(shell.last_status);
            Flow::Return(st & 0xff)
        }
        "break" => {
            let n = args
                .first()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(1)
                .max(1);
            Flow::Break(n)
        }
        "continue" => {
            let n = args
                .first()
                .and_then(|s| s.parse::<u32>().ok())
                .unwrap_or(1)
                .max(1);
            Flow::Continue(n)
        }
        "history" => Flow::Normal(builtin_history(shell, args)),
        "getopts" => builtin_getopts(shell, args),
        "zmodload" => Flow::Normal(shell.builtin_zmodload(args)),
        "zprof" => Flow::Normal(shell.builtin_zprof(args)),
        "log" => Flow::Normal(shell.builtin_log(args)),
        "autoload" => {
            for a in args {
                if !a.starts_with('-') && !a.starts_with('+') {
                    shell.autoloads.insert(a.clone());
                }
            }
            Flow::Normal(0)
        }
        "unfunction" => {
            for a in args {
                shell.functions.remove(a);
            }
            Flow::Normal(0)
        }
        "functions" => {
            let mut names: Vec<&String> = shell.functions.keys().collect();
            names.sort();
            for n in names {
                out(&format!("{n} ()\n{{\n}}\n"));
            }
            Flow::Normal(0)
        }
        "times" => {
            out("0m0.000s 0m0.000s\n0m0.000s 0m0.000s\n");
            Flow::Normal(0)
        }
        "strftime" => Flow::Normal(builtin_strftime(shell, args)),
        "ulimit" => Flow::Normal(builtin_ulimit(args)),
        "zparseopts" => Flow::Normal(shell.builtin_zparseopts(args)),
        "zformat" => Flow::Normal(shell.builtin_zformat(args)),
        "sched" => Flow::Normal(shell.builtin_sched(args)),
        "vared" => Flow::Normal(crate::interactive::vared(shell, args)),
        "mkdir" => Flow::Normal(shell.builtin_mkdir(args)),
        "zpty" => Flow::Normal(shell.builtin_zpty(args)),
        "ztcp" => Flow::Normal(shell.builtin_ztcp(args)),
        "zsocket" => Flow::Normal(shell.builtin_zsocket(args)),
        "rmdir" => Flow::Normal(shell.builtin_rmdir(args)),
        "rm" => Flow::Normal(shell.builtin_rm(args)),
        "mv" => Flow::Normal(shell.builtin_mv(args)),
        "ln" => Flow::Normal(shell.builtin_ln(args)),
        "chmod" => Flow::Normal(shell.builtin_chmod(args)),
        "chown" => Flow::Normal(shell.builtin_chown(args, false)),
        "chgrp" => Flow::Normal(shell.builtin_chown(args, true)),
        "sync" => Flow::Normal(shell.builtin_sync(args)),
        // zsh/files `zf_*` aliases: same handlers as the unprefixed names
        // (zsh's files.c registers both spellings; only the message prefix
        // would differ, and rsh messages hardcode the base name).
        "zf_chgrp" => Flow::Normal(shell.builtin_chown(args, true)),
        "zf_chmod" => Flow::Normal(shell.builtin_chmod(args)),
        "zf_chown" => Flow::Normal(shell.builtin_chown(args, false)),
        "zf_ln" => Flow::Normal(shell.builtin_ln(args)),
        "zf_mkdir" => Flow::Normal(shell.builtin_mkdir(args)),
        "zf_mv" => Flow::Normal(shell.builtin_mv(args)),
        "zf_rm" => Flow::Normal(shell.builtin_rm(args)),
        "zf_rmdir" => Flow::Normal(shell.builtin_rmdir(args)),
        "zf_sync" => Flow::Normal(shell.builtin_sync(args)),
        "zselect" => Flow::Normal(shell.builtin_zselect(args)),
        "stat" | "zstat" => Flow::Normal(shell.builtin_stat(args)),
        "sysread" => Flow::Normal(shell.builtin_sysread(args)),
        "sysopen" => Flow::Normal(shell.builtin_sysopen(args)),
        "sysseek" => Flow::Normal(shell.builtin_sysseek(args)),
        "syserror" => Flow::Normal(shell.builtin_syserror(args)),
        "zsystem" => Flow::Normal(shell.builtin_zsystem(args)),
        "syswrite" => Flow::Normal(shell.builtin_syswrite(args)),
        "bindkey" => Flow::Normal(builtin_bindkey(shell, args)),
        "zstyle" => Flow::Normal(builtin_zstyle(shell, args)),
        "compinit" => Flow::Normal(shell.builtin_compinit(args)),
        "compdef" => Flow::Normal(shell.builtin_compdef(args)),
        "compctl" => Flow::Normal(shell.builtin_compctl(args)),
        "compadd" => Flow::Normal(shell.builtin_compadd(args)),
        "compset" => Flow::Normal(shell.builtin_compset(args)),
        "compquote" => Flow::Normal(shell.builtin_compquote(args)),
        "zle" => Flow::Normal(shell.builtin_zle(args)),
        "compcall" => {
            shell.comp_call_requested = true;
            Flow::Normal(0)
        }
        "comparguments" | "compdescribe" | "compfiles" | "compgroups" | "comptags" | "comptry"
        | "compvalues" => Flow::Normal(1),
        _ => Flow::Normal(1),
    }
}

// ---------------- Output ----------------

fn interpret_escapes(s: &str, stop_on_c: bool) -> (String, bool) {
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '\\' {
            out.push(c);
            continue;
        }
        match chars.next() {
            Some('n') => out.push('\n'),
            Some('t') => out.push('\t'),
            Some('r') => out.push('\r'),
            Some('a') => out.push('\x07'),
            Some('b') => out.push('\x08'),
            Some('f') => out.push('\x0c'),
            Some('v') => out.push('\x0b'),
            Some('e') | Some('E') => out.push('\x1b'),
            Some('\\') => out.push('\\'),
            Some('c') if stop_on_c => return (out, true),
            Some('0') => {
                let mut v = 0u32;
                let mut n = 0;
                while n < 3 {
                    match chars.peek() {
                        Some(d) if d.is_digit(8) => {
                            v = v * 8 + d.to_digit(8).unwrap();
                            chars.next();
                            n += 1;
                        }
                        _ => break,
                    }
                }
                if let Some(ch) = char::from_u32(v) {
                    out.push(ch);
                }
            }
            Some('x') => {
                let mut v = 0u32;
                let mut n = 0;
                while n < 2 {
                    match chars.peek() {
                        Some(d) if d.is_digit(16) => {
                            v = v * 16 + d.to_digit(16).unwrap();
                            chars.next();
                            n += 1;
                        }
                        _ => break,
                    }
                }
                if let Some(ch) = char::from_u32(v) {
                    out.push(ch);
                }
            }
            Some(other) => {
                out.push('\\');
                out.push(other);
            }
            None => out.push('\\'),
        }
    }
    (out, false)
}

fn builtin_echo(args: &[String]) -> i32 {
    let mut newline = true;
    let mut escapes = true;
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-n" => newline = false,
            "-e" => escapes = true,
            "-E" => escapes = false,
            _ => break,
        }
        i += 1;
    }
    let joined = args[i..].join(" ");
    let (text, stopped) = if escapes {
        interpret_escapes(&joined, true)
    } else {
        (joined, false)
    };
    out(&text);
    if newline && !stopped {
        out("\n");
    }
    0
}

fn builtin_print(shell: &mut Shell, args: &[String]) -> i32 {
    let mut newline = true;
    let mut escapes = true;
    let mut each_line = false;
    let mut nul = false;
    let mut prompt = false;
    let mut fd = 1;
    let mut varname: Option<String> = None;
    let mut to_history = false;
    let mut to_buffer = false;
    let mut to_coproc = false;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            i += 1;
            break;
        }
        if !a.starts_with('-') || a == "-" {
            break;
        }
        // Combined forms like -u2.
        if let Some(rest) = a.strip_prefix("-u") {
            if !rest.is_empty() && rest.chars().all(|c| c.is_ascii_digit()) {
                fd = rest.parse().unwrap_or(1);
                i += 1;
                continue;
            }
        }
        match a.as_str() {
            "-n" => newline = false,
            "-r" => escapes = false,
            "-l" => each_line = true,
            "-N" => {
                nul = true;
                newline = false;
            }
            "-P" => prompt = true,
            "-v" => {
                i += 1;
                varname = args.get(i).cloned();
            }
            "-s" => to_history = true,
            "-z" => to_buffer = true,
            "-p" => to_coproc = true,
            "-u" => {
                i += 1;
                fd = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(1);
            }
            "-f" => {
                // print -f format args
                if i + 1 < args.len() {
                    let fmt = &args[i + 1];
                    let rest = &args[i + 2..];
                    let s = simple_format(fmt, rest);
                    write_fd(fd, s.as_bytes());
                    return 0;
                }
                return 1;
            }
            _ => break,
        }
        i += 1;
    }
    let items = &args[i..];
    let mut buf = String::new();
    for (idx, item) in items.iter().enumerate() {
        if idx > 0 {
            buf.push(if each_line { '\n' } else { ' ' });
        }
        let text = if escapes {
            interpret_escapes(item, false).0
        } else {
            item.clone()
        };
        buf.push_str(&text);
    }
    if prompt {
        buf = crate::prompt::expand_prompt(shell, &buf, true);
    }
    if let Some(v) = varname {
        shell.set_scalar(&v, buf);
        return 0;
    }
    if to_history {
        shell.history.push(buf);
        return 0;
    }
    if to_buffer {
        shell.pushed_line = Some(buf);
        return 0;
    }
    if to_coproc {
        let in_fd = match &shell.coproc {
            Some(c) => c.in_fd,
            None => {
                err("print: no coprocess\n");
                return 1;
            }
        };
        write_fd(in_fd, &crate::shell::string_to_bytes(&buf));
        if newline {
            write_fd(in_fd, b"\n");
        }
        return 0;
    }
    write_fd(fd, &crate::shell::string_to_bytes(&buf));
    if nul {
        write_fd(fd, b"\0");
    } else if newline {
        write_fd(fd, b"\n");
    }
    0
}

fn builtin_printf(shell: &mut Shell, args: &[String]) -> i32 {
    if args.is_empty() {
        err("printf: not enough arguments\n");
        return 1;
    }
    let mut start = 0;
    let mut varname: Option<String> = None;
    if args[0] == "-v" && args.len() >= 3 {
        varname = Some(args[1].clone());
        start = 2;
    }
    let s = simple_format(&args[start], &args[start + 1..]);
    match varname {
        Some(v) => {
            shell.set_scalar(&v, s);
            0
        }
        None => {
            out(&s);
            0
        }
    }
}

/// Minimal printf: supports %s %d %i %u %o %x %X %c %b %q %% with flags/width/
/// precision parsed and applied via Rust's formatting where practical.
fn simple_format(fmt: &str, args: &[String]) -> String {
    let mut out = String::new();
    let mut ai = 0;
    loop {
        let mut used = false;
        let mut chars = fmt.chars().peekable();
        while let Some(c) = chars.next() {
            if c == '\\' {
                match chars.next() {
                    Some('n') => out.push('\n'),
                    Some('t') => out.push('\t'),
                    Some('r') => out.push('\r'),
                    Some('a') => out.push('\x07'),
                    Some('b') => out.push('\x08'),
                    Some('f') => out.push('\x0c'),
                    Some('v') => out.push('\x0b'),
                    Some('e') | Some('E') => out.push('\x1b'),
                    Some('\\') => out.push('\\'),
                    Some('c') => return out,
                    Some('0') => {
                        let mut v = 0u32;
                        let mut n = 0;
                        while n < 3 {
                            match chars.peek() {
                                Some(d) if d.is_digit(8) => {
                                    v = v * 8 + d.to_digit(8).unwrap();
                                    chars.next();
                                    n += 1;
                                }
                                _ => break,
                            }
                        }
                        if let Some(ch) = char::from_u32(v) {
                            out.push(ch);
                        }
                    }
                    Some('x') => {
                        let mut v = 0u32;
                        let mut n = 0;
                        while n < 2 {
                            match chars.peek() {
                                Some(d) if d.is_digit(16) => {
                                    v = v * 16 + d.to_digit(16).unwrap();
                                    chars.next();
                                    n += 1;
                                }
                                _ => break,
                            }
                        }
                        if let Some(ch) = char::from_u32(v) {
                            out.push(ch);
                        }
                    }
                    Some(other) => {
                        out.push('\\');
                        out.push(other);
                    }
                    None => out.push('\\'),
                }
                continue;
            }
            if c != '%' {
                out.push(c);
                continue;
            }
            if chars.peek() == Some(&'%') {
                chars.next();
                out.push('%');
                continue;
            }
            // Collect flags/width/precision.
            let mut spec = String::new();
            while let Some(&d) = chars.peek() {
                if d.is_ascii_digit() || matches!(d, '-' | '+' | ' ' | '#' | '.' | '0') {
                    spec.push(d);
                    chars.next();
                } else {
                    break;
                }
            }
            let conv = match chars.next() {
                Some(c) => c,
                None => break,
            };
            used = true;
            let arg = args.get(ai).cloned().unwrap_or_default();
            ai += 1;
            let formatted = match conv {
                's' => apply_num_spec(&spec, 0.0, &arg, 's'),
                'd' | 'i' => {
                    let n = printf_int(&arg);
                    apply_num_spec(&spec, n as f64, &n.to_string(), conv)
                }
                'u' => {
                    let n = printf_int(&arg);
                    apply_num_spec(&spec, n as f64, &(n as u64).to_string(), conv)
                }
                'o' => {
                    let n = printf_int(&arg);
                    format!("{:o}", n as u64)
                }
                'x' => {
                    let n = printf_int(&arg);
                    format!("{:x}", n)
                }
                'X' => {
                    let n = printf_int(&arg);
                    format!("{:X}", n)
                }
                'f' | 'F' => {
                    let v: f64 = arg.trim().parse().unwrap_or(0.0);
                    let prec = printf_precision(&spec).unwrap_or(6);
                    let text = format!("{:.*}", prec, v);
                    apply_width(&spec, &text)
                }
                'e' | 'E' => {
                    let v: f64 = arg.trim().parse().unwrap_or(0.0);
                    let prec = printf_precision(&spec).unwrap_or(6);
                    let text = format_exp(v, prec, conv == 'E');
                    apply_width(&spec, &text)
                }
                'g' | 'G' => {
                    let v: f64 = arg.trim().parse().unwrap_or(0.0);
                    let prec = printf_precision(&spec).unwrap_or(6).max(1);
                    let text = format_g(v, prec, conv == 'G');
                    apply_width(&spec, &text)
                }
                'c' => arg
                    .chars()
                    .next()
                    .map(|c| c.to_string())
                    .unwrap_or_default(),
                'b' => interpret_escapes(&arg, false).0,
                'q' => crate::expand::shell_quote_backslash(&arg),
                _ => {
                    out.push('%');
                    out.push(conv);
                    continue;
                }
            };
            out.push_str(&formatted);
        }
        // Repeat format while arguments remain.
        if !used || ai >= args.len() {
            break;
        }
    }
    out
}

fn printf_int(arg: &str) -> i64 {
    let t = arg.trim();
    t.parse()
        .or_else(|_| t.parse::<f64>().map(|f| f as i64))
        .unwrap_or(0)
}

fn printf_precision(spec: &str) -> Option<usize> {
    spec.split_once('.').map(|(_, p)| {
        p.chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(0)
    })
}

/// Width/flags only; used for conversions that already formatted themselves.
fn apply_width(spec: &str, text: &str) -> String {
    let width_spec: String = spec.chars().take_while(|c| *c != '.').collect();
    apply_num_spec(&width_spec, 0.0, text, 's')
}

fn format_exp(v: f64, prec: usize, upper: bool) -> String {
    let s = format!("{:.*e}", prec, v);
    let (mant, exp) = s.split_once('e').unwrap_or((&s, "0"));
    let e: i32 = exp.parse().unwrap_or(0);
    let mut text = format!("{}e{}{:02}", mant, if e < 0 { '-' } else { '+' }, e.abs());
    if upper {
        text = text.to_uppercase();
    }
    text
}

fn trim_g(mut s: String) -> String {
    let exp = s
        .find(['e', 'E'])
        .map(|i| s.split_off(i))
        .unwrap_or_default();
    if s.contains('.') {
        while s.ends_with('0') {
            s.pop();
        }
        if s.ends_with('.') {
            s.pop();
        }
    }
    s + &exp
}

fn format_g(v: f64, prec: usize, upper: bool) -> String {
    if v == 0.0 {
        return "0".to_string();
    }
    let exp = v.abs().log10().floor() as i32;
    if exp < -4 || exp >= prec as i32 {
        trim_g(format_exp(v, prec.saturating_sub(1), upper))
    } else {
        let decimals = (prec as i32 - 1 - exp).max(0) as usize;
        trim_g(format!("{:.*}", decimals, v))
    }
}

fn apply_num_spec(spec: &str, _val: f64, text: &str, conv: char) -> String {
    // Handle padding/width only.
    let mut left = false;
    let mut zero = false;
    let mut width = 0usize;
    let mut precision: Option<usize> = None;
    let mut in_prec = false;
    for c in spec.chars() {
        match c {
            '-' => left = true,
            '0' if !in_prec => zero = true,
            '.' => in_prec = true,
            d if d.is_ascii_digit() => {
                if in_prec {
                    precision =
                        Some(precision.unwrap_or(0) * 10 + d.to_digit(10).unwrap() as usize);
                } else {
                    width = width * 10 + d.to_digit(10).unwrap() as usize;
                }
            }
            _ => {}
        }
    }
    let mut s = text.to_string();
    if let Some(p) = precision {
        if conv == 's' {
            s.truncate(p);
        } else if s.len() < p {
            s = format!("{}{}", "0".repeat(p - s.len()), s);
        }
    }
    if s.len() < width {
        let pad = width - s.len();
        if left {
            s = format!("{}{}", s, " ".repeat(pad));
        } else if zero {
            s = format!("{}{}", "0".repeat(pad), s);
        } else {
            s = format!("{}{}", " ".repeat(pad), s);
        }
    }
    s
}

// ---------------- Directory builtins ----------------

fn builtin_cd(shell: &mut Shell, args: &[String]) -> i32 {
    let mut physical = false;
    let mut targets: Vec<&String> = Vec::new();
    for a in args {
        match a.as_str() {
            "-L" => physical = false,
            "-P" => physical = true,
            "-q" | "-s" => {}
            _ => targets.push(a),
        }
    }
    let target = if targets.is_empty() {
        shell.get_str("HOME")
    } else {
        targets[0].clone()
    };
    if shell.options.auto_pushd {
        let old = shell.get_str("PWD");
        shell.dir_stack.insert(0, old);
    }
    if target.is_empty() {
        err("cd: no home directory\n");
        return 1;
    }
    // cdable vars
    let mut target = target;
    if !target.starts_with('/')
        && shell.options.cdable_vars
        && !std::path::Path::new(&target).exists()
    {
        if let Some(v) = shell.get_scalar(&target) {
            target = v;
        }
    }
    let result = if physical {
        let old = shell.get_str("PWD");
        match std::env::set_current_dir(&target) {
            Ok(()) => {
                let new = std::env::current_dir()
                    .map(|p| p.to_string_lossy().into_owned())
                    .unwrap_or_else(|_| target.clone());
                shell.set_scalar("OLDPWD", old);
                shell.set_scalar("PWD", new);
                Ok(())
            }
            Err(_) => Err(format!("cd: no such file or directory: {target}")),
        }
    } else {
        shell.change_dir(&target)
    };
    match result {
        Ok(()) => {
            if target == "-" || targets.first().map(|s| s.as_str()) == Some("-") {
                out(&format!("{}\n", shell.get_str("PWD")));
            }
            0
        }
        Err(e) => {
            err(&format!("{e}\n"));
            1
        }
    }
}

fn builtin_pwd(shell: &mut Shell, args: &[String]) -> i32 {
    let physical = args.iter().any(|a| a == "-P");
    if physical {
        match std::env::current_dir() {
            Ok(p) => out(&format!("{}\n", p.display())),
            Err(_) => out(&format!("{}\n", shell.get_str("PWD"))),
        }
    } else {
        out(&format!("{}\n", shell.get_str("PWD")));
    }
    0
}

fn builtin_pushd(shell: &mut Shell, args: &[String]) -> i32 {
    let target = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .cloned()
        .unwrap_or_else(|| shell.get_str("HOME"));
    let old = shell.get_str("PWD");
    match shell.change_dir(&target) {
        Ok(()) => {
            shell.dir_stack.insert(0, old);
            if !shell.options.pushd_silent {
                builtin_dirs(shell, &[]);
            }
            0
        }
        Err(e) => {
            err(&format!("{e}\n"));
            1
        }
    }
}

fn builtin_popd(shell: &mut Shell, _args: &[String]) -> i32 {
    if shell.dir_stack.is_empty() {
        err("popd: directory stack empty\n");
        return 1;
    }
    let target = shell.dir_stack.remove(0);
    match shell.change_dir(&target) {
        Ok(()) => {
            if !shell.options.pushd_silent {
                builtin_dirs(shell, &[]);
            }
            0
        }
        Err(e) => {
            err(&format!("{e}\n"));
            1
        }
    }
}

fn builtin_dirs(shell: &mut Shell, args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-c") {
        shell.dir_stack.clear();
        return 0;
    }
    let mut items = vec![shell.get_str("PWD")];
    items.extend(shell.dir_stack.iter().cloned());
    let home = shell.get_str("HOME");
    let pretty: Vec<String> = items
        .iter()
        .map(|p| {
            if !home.is_empty() && p.starts_with(&home) {
                format!("~{}", &p[home.len()..])
            } else {
                p.clone()
            }
        })
        .collect();
    out(&format!("{}\n", pretty.join(" ")));
    0
}

// ---------------- test ----------------

fn builtin_test(shell: &mut Shell, args: &[String]) -> i32 {
    if args.is_empty() {
        return 1;
    }
    let mut p = TestParser { args, pos: 0 };
    match p.expr(shell) {
        Ok(b) => {
            if p.pos < args.len() {
                err("test: too many arguments\n");
                return 2;
            }
            if b {
                0
            } else {
                1
            }
        }
        Err(e) => {
            err(&format!("test: {e}\n"));
            2
        }
    }
}

struct TestParser<'a> {
    args: &'a [String],
    pos: usize,
}

impl<'a> TestParser<'a> {
    fn peek(&self) -> Option<&'a str> {
        self.args.get(self.pos).map(|s| s.as_str())
    }
    fn next(&mut self) -> Option<&'a str> {
        let v = self.peek();
        if v.is_some() {
            self.pos += 1;
        }
        v
    }

    fn expr(&mut self, shell: &mut Shell) -> Result<bool, String> {
        let mut left = self.and_expr(shell)?;
        while self.peek() == Some("-o") {
            self.pos += 1;
            let right = self.and_expr(shell)?;
            left = left || right;
        }
        Ok(left)
    }

    fn and_expr(&mut self, shell: &mut Shell) -> Result<bool, String> {
        let mut left = self.not_expr(shell)?;
        while self.peek() == Some("-a") {
            self.pos += 1;
            let right = self.not_expr(shell)?;
            left = left && right;
        }
        Ok(left)
    }

    fn not_expr(&mut self, shell: &mut Shell) -> Result<bool, String> {
        if self.peek() == Some("!") {
            self.pos += 1;
            return Ok(!self.not_expr(shell)?);
        }
        self.primary(shell)
    }

    fn primary(&mut self, shell: &mut Shell) -> Result<bool, String> {
        if self.peek() == Some("(") {
            self.pos += 1;
            let v = self.expr(shell)?;
            if self.next() != Some(")") {
                return Err("expected `)'".into());
            }
            return Ok(v);
        }
        let first = match self.next() {
            Some(s) => s,
            None => return Err("argument expected".into()),
        };
        if is_test_unary(first) {
            let arg = self.next().ok_or("argument expected")?;
            return Ok(test_unary(shell, first, arg));
        }
        // Binary?
        if let Some(second) = self.peek() {
            if is_test_binary(second) {
                self.pos += 1;
                let rhs = self.next().ok_or("argument expected")?;
                return Ok(test_binary(first, second, rhs));
            }
        }
        Ok(!first.is_empty())
    }
}

fn is_test_unary(s: &str) -> bool {
    matches!(
        s,
        "-f" | "-d"
            | "-e"
            | "-L"
            | "-h"
            | "-r"
            | "-w"
            | "-x"
            | "-s"
            | "-z"
            | "-n"
            | "-b"
            | "-c"
            | "-p"
            | "-S"
            | "-g"
            | "-u"
            | "-k"
            | "-t"
            | "-o"
            | "-v"
    )
}

fn is_test_binary(s: &str) -> bool {
    matches!(
        s,
        "=" | "=="
            | "!="
            | "<"
            | ">"
            | "-eq"
            | "-ne"
            | "-lt"
            | "-gt"
            | "-le"
            | "-ge"
            | "-nt"
            | "-ot"
            | "-ef"
    )
}

fn test_unary(shell: &mut Shell, op: &str, arg: &str) -> bool {
    use std::os::unix::fs::FileTypeExt;
    let ospath = crate::shell::string_to_os(arg);
    let md = std::fs::metadata(&ospath);
    match op {
        "-f" | "-e" => md.is_ok(),
        "-d" => md.map(|m| m.is_dir()).unwrap_or(false),
        "-L" | "-h" => std::fs::symlink_metadata(&ospath)
            .map(|m| m.file_type().is_symlink())
            .unwrap_or(false),
        "-r" => access_path(arg, libc::R_OK),
        "-w" => access_path(arg, libc::W_OK),
        "-x" => access_path(arg, libc::X_OK),
        "-s" => md.map(|m| m.len() > 0).unwrap_or(false),
        "-z" => arg.is_empty(),
        "-n" => !arg.is_empty(),
        "-b" => md.map(|m| m.file_type().is_block_device()).unwrap_or(false),
        "-c" => md.map(|m| m.file_type().is_char_device()).unwrap_or(false),
        "-p" => md.map(|m| m.file_type().is_fifo()).unwrap_or(false),
        "-S" => md.map(|m| m.file_type().is_socket()).unwrap_or(false),
        "-g" => mode_bits(arg, 0o2000),
        "-u" => mode_bits(arg, 0o4000),
        "-k" => mode_bits(arg, 0o1000),
        "-t" => arg
            .parse::<i32>()
            .map(|fd| unsafe { libc::isatty(fd) } == 1)
            .unwrap_or(false),
        "-o" => shell.get_option(arg).unwrap_or(false),
        "-v" => crate::expand::test_parameter(shell, arg),
        _ => false,
    }
}

fn mode_bits(path: &str, bits: u32) -> bool {
    use std::os::unix::fs::PermissionsExt;
    std::fs::metadata(crate::shell::string_to_os(path))
        .map(|m| m.permissions().mode() & bits != 0)
        .unwrap_or(false)
}

fn access_path(path: &str, mode: i32) -> bool {
    match CString::new(crate::shell::string_to_bytes(path)) {
        Ok(c) => unsafe { libc::access(c.as_ptr(), mode) == 0 },
        Err(_) => false,
    }
}

fn test_binary(l: &str, op: &str, r: &str) -> bool {
    match op {
        "=" | "==" => l == r,
        "!=" => l != r,
        "<" => l < r,
        ">" => l > r,
        "-eq" | "-ne" | "-lt" | "-gt" | "-le" | "-ge" => {
            let a: i64 = l.trim().parse().unwrap_or(0);
            let b: i64 = r.trim().parse().unwrap_or(0);
            match op {
                "-eq" => a == b,
                "-ne" => a != b,
                "-lt" => a < b,
                "-gt" => a > b,
                "-le" => a <= b,
                "-ge" => a >= b,
                _ => false,
            }
        }
        "-nt" => match (
            std::fs::metadata(crate::shell::string_to_os(l)).and_then(|m| m.modified()),
            std::fs::metadata(crate::shell::string_to_os(r)).and_then(|m| m.modified()),
        ) {
            (Ok(a), Ok(b)) => a > b,
            (Ok(_), Err(_)) => true,
            _ => false,
        },
        "-ot" => match (
            std::fs::metadata(crate::shell::string_to_os(l)).and_then(|m| m.modified()),
            std::fs::metadata(crate::shell::string_to_os(r)).and_then(|m| m.modified()),
        ) {
            (Ok(a), Ok(b)) => a < b,
            (Err(_), Ok(_)) => true,
            _ => false,
        },
        "-ef" => {
            use std::os::unix::fs::MetadataExt;
            match (
                std::fs::metadata(crate::shell::string_to_os(l)),
                std::fs::metadata(crate::shell::string_to_os(r)),
            ) {
                (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
                _ => false,
            }
        }
        _ => false,
    }
}

// ---------------- Variables ----------------

fn builtin_let(shell: &mut Shell, args: &[String]) -> i32 {
    let mut last = 0;
    for a in args {
        match arith::eval_str(shell, a) {
            Ok(v) => last = v,
            Err(e) => {
                err(&format!("let: {e}\n"));
                return 1;
            }
        }
    }
    if last != 0 {
        0
    } else {
        1
    }
}

fn builtin_export(shell: &mut Shell, args: &[String]) -> Flow {
    if args.is_empty() || args.iter().all(|a| a == "-p") {
        let mut entries: Vec<_> = shell.global.iter().filter(|(_, v)| v.exported).collect();
        entries.sort_by_key(|(name, _)| *name);
        for (k, v) in entries {
            if !print_module_declaration(k, v) {
                out(&format!(
                    "export {}={}\n",
                    k,
                    crate::expand::shell_quote_for_display(&v.value.as_scalar())
                ));
            }
        }
        return Flow::Normal(0);
    }
    for a in args {
        if a.starts_with('-') {
            continue;
        }
        if let Some(eq) = a.find('=') {
            let name = &a[..eq];
            let val = &a[eq + 1..];
            if let Err(e) = shell.assign_var(name, VarValue::Scalar(val.to_owned()), false) {
                err(&format!("export: {e}\n"));
                // A failed assignment is fatal, like every other assignment
                // form (roadmap P1.13): the rest of the list is skipped.
                // The EXIT trap runs at script/stdin exit but is skipped in
                // `-c` mode (P1.15); interactively the REPL continues (P1.17).
                shell.mark_fatal();
                return Flow::Exit(1);
            }
            shell.export_var(name, true);
        } else {
            shell.watch_realize_named(a);
            if let Err(message) = shell.load_autoloaded_parameter(a) {
                err(&format!("export: {message}\n"));
                return Flow::Normal(1);
            }
            if shell.var_exists(a) {
                shell.export_var(a, true);
            } else {
                let mut v = Var::default();
                v.exported = true;
                shell.global.insert(a.clone(), v);
            }
        }
    }
    Flow::Normal(0)
}

fn print_module_declaration(name: &str, var: &Var) -> bool {
    let Some(parameter) = var.module_parameter else {
        return false;
    };
    let command = if var.exported { "export" } else { "typeset" };
    out(&format!("{command} -{}r {name}\n", parameter.type_flag()));
    true
}

/// Quote a value the way zsh's `typeset -p` does: bare when safe, single
/// quotes when the text has shell metacharacters, `$'...'` for controls.
fn zsh_quote(s: &str) -> String {
    if s.is_empty() {
        return "''".into();
    }
    if s.chars().any(|c| c.is_control()) {
        let mut out = String::from("$'");
        for c in s.chars() {
            match c {
                '\n' => out.push_str("\\n"),
                '\t' => out.push_str("\\t"),
                '\r' => out.push_str("\\r"),
                '\x1b' => out.push_str("\\e"),
                '\\' => out.push_str("\\\\"),
                '\'' => out.push_str("\\'"),
                c if c.is_control() => out.push_str(&format!("\\x{:02x}", c as u32)),
                c => out.push(c),
            }
        }
        out.push('\'');
        return out;
    }
    let unsafe_char = |c: char| {
        matches!(
            c,
            ' ' | '"'
                | '#'
                | '$'
                | '&'
                | '\''
                | '('
                | ')'
                | '*'
                | ';'
                | '<'
                | '='
                | '>'
                | '?'
                | '['
                | '\\'
                | ']'
                | '^'
                | '`'
                | '{'
                | '|'
                | '}'
                | '~'
        )
    };
    if !s.chars().any(unsafe_char) {
        return s.to_string();
    }
    let mut out = String::from("'");
    for c in s.chars() {
        if c == '\'' {
            out.push_str("'\\''");
        } else {
            out.push(c);
        }
    }
    out.push('\'');
    out
}

/// Reconstruct the declaration `typeset -p` prints for a parameter.
fn typeset_declaration(name: &str, var: &Var) -> String {
    use crate::shell::VarValue;

    let mut flags = String::new();
    if matches!(&var.value, VarValue::Array(_)) {
        flags.push('a');
    }
    if matches!(&var.value, VarValue::Assoc(_)) {
        flags.push('A');
    }
    if var.integer {
        flags.push('i');
    }
    if let Some((_, sci)) = var.float_fmt {
        flags.push(if sci { 'E' } else { 'F' });
    }
    if var.lower {
        flags.push('l');
    }
    if var.upper {
        flags.push('u');
    }
    let scalar_export = var.exported && matches!(&var.value, VarValue::Scalar(_));
    if var.exported && !scalar_export {
        flags.push('x');
    }
    if var.readonly {
        flags.push('r');
    }
    if var.unique {
        flags.push('U');
    }
    let command = if scalar_export { "export" } else { "typeset" };
    let value = match &var.value {
        VarValue::Scalar(s) => {
            if var.integer && s.is_empty() {
                "0".to_string()
            } else if let Some((prec, sci)) = var.float_fmt {
                let v: f64 = s.parse().unwrap_or(0.0);
                if sci {
                    format_exp(v, prec.saturating_sub(1) as usize, false)
                } else {
                    format!("{:.*}", prec as usize, v)
                }
            } else {
                zsh_quote(s)
            }
        }
        VarValue::Array(a) => {
            let items: Vec<String> = a.iter().map(|e| zsh_quote(e)).collect();
            format!("( {} )", items.join(" "))
        }
        VarValue::Assoc(m) => {
            if m.is_empty() {
                "( )".to_string()
            } else {
                let mut entries: Vec<&(String, String)> = m.iter().collect();
                entries.sort_by(|a, b| a.0.cmp(&b.0));
                let items: Vec<String> = entries
                    .iter()
                    .map(|(k, v)| format!("[{}]={}", zsh_quote(k), zsh_quote(v)))
                    .collect();
                format!("( {} )", items.join(" "))
            }
        }
    };
    if flags.is_empty() {
        format!("{command} {name}={value}\n")
    } else {
        format!("{command} -{flags} {name}={value}\n")
    }
}

fn builtin_typeset(shell: &mut Shell, cmd: &str, args: &[String]) -> Flow {
    let mut array = false;
    let mut assoc = false;
    let mut integer = false;
    let mut lower = false;
    let mut upper = false;
    let mut export = false;
    let mut global = false;
    let mut print = false;
    let mut unique = false;
    let mut float_flag: Option<bool> = None;
    let mut names: Vec<&String> = Vec::new();
    let private_decl = cmd == "private";
    // In a function, typeset/declare/readonly create locals like `local`.
    let local_default = matches!(cmd, "local" | "typeset" | "declare" | "readonly") || private_decl;
    let mut readonly = cmd == "readonly";
    let mut remove_readonly = false;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            i += 1;
            while i < args.len() {
                names.push(&args[i]);
                i += 1;
            }
            break;
        }
        if a.starts_with('-') && a.len() > 1 {
            for c in a[1..].chars() {
                match c {
                    'a' => array = true,
                    'A' => assoc = true,
                    'i' => integer = true,
                    'l' => lower = true,
                    'u' => upper = true,
                    'x' => export = true,
                    'r' => readonly = true,
                    'g' => global = true,
                    'p' => print = true,
                    'U' => unique = true,
                    'F' => float_flag = Some(false),
                    'E' => float_flag = Some(true),
                    _ => {}
                }
            }
        } else if a.starts_with('+') && a.len() > 1 {
            remove_readonly |= a[1..].contains('r');
        } else {
            names.push(a);
        }
        i += 1;
    }
    let mut float_precision = 10u32;
    if float_flag.is_some() {
        if let Some(first) = names.first() {
            if let Ok(p) = first.parse::<u32>() {
                float_precision = p;
                names.remove(0);
            }
        }
    }
    if names.is_empty() {
        let mut entries: Vec<(String, Var)> = shell
            .global
            .iter()
            .map(|(k, v)| (k.clone(), v.clone()))
            .collect();
        entries.sort_by(|a, b| a.0.cmp(&b.0));
        for (k, v) in entries {
            if print {
                if !print_module_declaration(&k, &v) {
                    out(&typeset_declaration(&k, &v));
                }
            } else if v.module_parameter.is_none() {
                out(&format!("{}={}\n", k, v.value.as_scalar()));
            }
        }
        return Flow::Normal(0);
    }
    for spec in names {
        let (name, value) = match spec.find('=') {
            Some(eq) => (&spec[..eq], Some(spec[eq + 1..].to_string())),
            None => (spec.as_str(), None),
        };
        let name = name.to_string();
        if print {
            shell.watch_realize_named(&name);
            if let Some(v) = shell.get_var(&name) {
                if !print_module_declaration(&name, v) {
                    out(&typeset_declaration(&name, v));
                }
            } else if !shell.has_parameter_placeholder(&name) {
                err(&format!("typeset: no such variable: {name}\n"));
            }
            continue;
        }
        let base = crate::exec::split_name_subscript(&name).map_or(name.as_str(), |(base, _)| base);
        shell.watch_realize_named(base);
        let auto = shell.has_parameter_placeholder(base);
        let parameter = shell.get_var(&name).and_then(|v| v.module_parameter);
        let use_local = (local_default || (cmd == "typeset" && (parameter.is_some() || auto)))
            && !global
            && !shell.scopes.is_empty();
        if auto && !use_local {
            if value.is_some() || export {
                if let Err(message) = shell.load_autoloaded_parameter(base) {
                    err(&format!("{cmd}: {message}\n"));
                    return Flow::Normal(1);
                }
            } else {
                if array
                    || assoc
                    || integer
                    || float_flag.is_some()
                    || lower
                    || upper
                    || unique
                    || readonly
                    || remove_readonly
                {
                    err(&format!(
                        "{cmd}: {base}: can't change type of autoloaded parameter\n"
                    ));
                    return Flow::Normal(1);
                }
                out(&format!("{name}\n"));
                continue;
            }
        }
        if base != name && !use_local {
            if value.is_some()
                && shell
                    .get_var(base)
                    .is_some_and(|v| v.module_parameter.is_some())
            {
                err(&format!("{cmd}: {base}: read-only variable\n"));
                return Flow::Normal(1);
            }
        }
        let parameter = shell.get_var(&name).and_then(|v| v.module_parameter);
        if use_local {
            // ID parameters (UID & co.) declared local run the same
            // setuid()/setgid() side effects as a bare assignment; the old
            // value is remembered so `pop_scope` can undo them (P1.13).
            let id_kind = crate::shell::IdParam::from_name(&name);
            let had_value = value.is_some();
            let old_id_value = id_kind
                .is_some()
                .then(|| shell.get_var(&name).map(|v| v.value.as_scalar()))
                .flatten();
            let mut v = shell
                .get_var(&name)
                .filter(|v| v.module_parameter.is_none())
                .cloned()
                .unwrap_or_default();
            if let Some(val) = value {
                match id_kind {
                    Some(kind) => {
                        // Read-only is checked before the ID side effect
                        // here too. A failed function-local ID assignment
                        // aborts the body and the function returns status 0
                        // (zsh quirk; the top-level/global form exits 1).
                        // The script-vs-`-c` status difference lives in
                        // `finish`: script/stdin input exits 1 when a fatal
                        // error aborted the shell (P1.15/P1.13).
                        if !remove_readonly
                            && shell.get_var(&name).map(|v| v.readonly).unwrap_or(false)
                        {
                            shell.error(&format!("{name}: read-only variable"));
                            shell.mark_fatal();
                            return Flow::Exit(0);
                        }
                        match shell.assign_id_param(kind, &val) {
                            Ok(()) => {
                                if let Some(nv) = shell.get_var(&name) {
                                    v.value = nv.value.clone();
                                }
                            }
                            Err(e) => {
                                shell.error(&e);
                                if kind == crate::shell::IdParam::Username {
                                    // Report but not fatal: keep the old value.
                                    continue;
                                }
                                // zsh quirk: a failed function-local ID
                                // assignment aborts the body and the function
                                // returns status 0, while the top-level/
                                // global form exits 1.
                                shell.mark_fatal();
                                return Flow::Exit(0);
                            }
                        }
                    }
                    None => {
                        v.value = parse_typed_value(shell, &val, array, assoc);
                    }
                }
            }
            v.integer |= integer;
            v.lower |= lower;
            v.upper |= upper;
            v.exported |= export;
            v.readonly |= readonly;
            v.unique |= unique;
            if let Some(sci) = float_flag {
                v.float_fmt = Some((float_precision, sci));
            }
            v.private = private_decl;
            shell.declare_local(&name, v);
            if let Some(kind) = id_kind {
                if had_value {
                    shell.push_id_restore(kind, old_id_value);
                }
            }
            continue;
        }
        if let Some(parameter) = parameter {
            let flag = parameter.type_flag();
            let changes_type = remove_readonly
                || (assoc && flag != 'A')
                || (array && flag != 'a')
                || (integer && flag != 'i')
                || (float_flag.is_some() && flag != 'F');
            if changes_type || value.is_some() {
                let message = if changes_type {
                    "can't change type of a special parameter"
                } else {
                    "read-only variable"
                };
                err(&format!("{cmd}: {name}: {message}\n"));
                return Flow::Normal(1);
            }
            if export {
                shell.export_var(&name, true);
            } else if !(assoc
                || array
                || integer
                || float_flag.is_some()
                || lower
                || upper
                || unique
                || readonly)
            {
                if let Some(var) = shell.get_var(&name) {
                    let value = match var.current_value(shell).as_ref() {
                        VarValue::Scalar(value) => value.clone(),
                        VarValue::Array(values) => format!("( {} )", values.join(" ")),
                        VarValue::Assoc(pairs) => {
                            let entries = pairs
                                .iter()
                                .map(|(k, v)| format!("[{k}]={v}"))
                                .collect::<Vec<_>>();
                            format!("( {} )", entries.join(" "))
                        }
                    };
                    out(&format!("{name}={value}\n"));
                }
            }
            continue;
        }
        let mut v = shell.get_var(&name).cloned().unwrap_or_default();
        // zsh checks read-only before applying the value (roadmap P1.13);
        // `+r` lifts the flag first (full flag removal is P2.11).
        if value.is_some()
            && !remove_readonly
            && shell.get_var(&name).map(|v| v.readonly).unwrap_or(false)
        {
            shell.error(&format!("{name}: read-only variable"));
            shell.mark_fatal();
            return Flow::Exit(1);
        }
        if array && !matches!(v.value, VarValue::Array(_)) {
            v.value = VarValue::Array(Vec::new());
        }
        if assoc && !matches!(v.value, VarValue::Assoc(_)) {
            v.value = VarValue::Assoc(Vec::new());
        }
        if let Some(val) = value {
            // ID parameters assigned through the global form run the same
            // setuid()/setgid() side effects as a bare assignment (P1.13).
            match crate::shell::IdParam::from_name(&name) {
                Some(kind) => match shell.assign_id_param(kind, &val) {
                    Ok(()) => {
                        if let Some(nv) = shell.get_var(&name) {
                            v.value = nv.value.clone();
                        }
                    }
                    Err(e) => {
                        shell.error(&e);
                        if kind != crate::shell::IdParam::Username {
                            // Fatal for the UID family: status 1, the rest
                            // of the list is skipped. The EXIT trap runs at
                            // script/stdin exit, is skipped in `-c` mode
                            // (P1.15); interactively the REPL continues.
                            shell.mark_fatal();
                            return Flow::Exit(1);
                        }
                        // USERNAME: report but not fatal; the old value
                        // stays and the flags below still apply.
                    }
                },
                None => {
                    v.value = parse_typed_value(shell, &val, array, assoc);
                }
            }
        }
        v.integer |= integer;
        v.lower |= lower;
        v.upper |= upper;
        v.exported |= export;
        v.readonly |= readonly;
        v.unique |= unique;
        if let Some(sci) = float_flag {
            v.float_fmt = Some((float_precision, sci));
        }
        if let VarValue::Array(a) = &v.value {
            if v.unique {
                let mut seen = std::collections::HashSet::new();
                v.value = VarValue::Array(
                    a.iter()
                        .filter(|x| seen.insert((*x).clone()))
                        .cloned()
                        .collect(),
                );
            }
        }
        shell.set_var_full(&name, v);
    }
    Flow::Normal(0)
}

fn parse_typed_value(_shell: &mut Shell, val: &str, array: bool, assoc: bool) -> VarValue {
    if val.contains('\u{1f}') {
        let elems: Vec<String> = val.split('\u{1f}').map(|s| s.to_string()).collect();
        if assoc {
            let mut m = Vec::new();
            let mut it = elems.into_iter();
            while let (Some(k), Some(v)) = (it.next(), it.next()) {
                m.push((k, v));
            }
            return VarValue::Assoc(m);
        }
        return VarValue::Array(elems);
    }
    if array {
        return VarValue::Array(val.split_whitespace().map(|s| s.to_string()).collect());
    }
    if assoc {
        let mut m = Vec::new();
        for pair in val.split_whitespace() {
            if let Some(eq) = pair.find('=') {
                m.push((pair[..eq].to_string(), pair[eq + 1..].to_string()));
            }
        }
        return VarValue::Assoc(m);
    }
    VarValue::Scalar(val.to_string())
}

fn builtin_unset(shell: &mut Shell, args: &[String]) -> i32 {
    let mut funcs = false;
    let mut status = 0;
    for a in args {
        match a.as_str() {
            "-f" => {
                funcs = true;
                continue;
            }
            "-v" => {
                funcs = false;
                continue;
            }
            _ => {}
        }
        if funcs {
            shell.functions.remove(a);
        } else {
            let subscript = crate::exec::split_name_subscript(a);
            let base = subscript.map_or(a.as_str(), |(base, _)| base);
            if subscript.is_some()
                && !shell.var_exists(base)
                && shell.has_parameter_placeholder(base)
            {
                err(&format!(
                    "unset: {base}: assignment to invalid subscript range\n"
                ));
                status = 1;
                continue;
            }
            if shell.get_var(base).is_some_and(|v| v.readonly) {
                err(&format!("unset: {base}: read-only variable\n"));
                status = 1;
                continue;
            }
            shell.unset_parameter_placeholder(base);
            // A real special side survives `unset` as a PM_UNSET
            // paramtab node whose attributes the next assignment
            // resurrects (zsh unsetparam_pm keeps
            // `(flags & (PM_SPECIAL|PM_REMOVABLE)) == PM_SPECIAL`); rsh
            // holds the Var aside. Stubs and plain sides are removed
            // outright — zsh's unset uses getnode2 (no autoload) and
            // drops the non-special node, so a later assignment creates
            // a plain parameter (probe: `-u; unset WATCH; WATCH=x`).
            let dead = match base {
                "WATCH" | "watch" => shell
                    .get_var(base)
                    .filter(|v| v.special && !v.watch_stub)
                    .cloned(),
                _ => None,
            };
            let removed = shell.unset_element(a);
            if removed && subscript.is_none() {
                // Whole-parameter removal of the tied pair: dropping a
                // real side frees the shared char** storage, so the
                // partner — if it is still a set special — blanks
                // (zsh stdunsetfn; probes AF1/AF2). A removed stub or
                // plain side has no storage to free. Element removals
                // resync themselves via unset_element's set_var.
                match base {
                    "WATCH" | "watch" if dead.is_some() => {
                        shell.watch_save_dead(base, dead);
                        shell.sync_watch_tie(base, true);
                    }
                    _ => {}
                }
            }
        }
    }
    status
}

fn builtin_set(shell: &mut Shell, args: &[String]) -> i32 {
    if args.is_empty() {
        let mut entries: Vec<(String, String)> = shell
            .global
            .iter()
            .filter(|(_, v)| v.module_parameter.is_none())
            .map(|(k, v)| (k.clone(), v.value.as_scalar()))
            .collect();
        entries.sort();
        for (k, v) in entries {
            out(&format!(
                "{}={}\n",
                k,
                crate::expand::shell_quote_for_display(&v)
            ));
        }
        return 0;
    }
    // set -- positional params
    if args[0] == "--" {
        shell.positional = args[1..].to_vec();
        return 0;
    }
    if args[0] == "-A" {
        // set -A array values...
        if args.len() >= 2 {
            shell.set_array(&args[1], args[2..].to_vec());
        }
        return 0;
    }
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "--" {
            shell.positional = args[i + 1..].to_vec();
            return 0;
        }
        if (a.starts_with('-') || a.starts_with('+')) && a.len() > 1 {
            let on = a.starts_with('-');
            for c in a[1..].chars() {
                match c {
                    'e' => {
                        shell.set_option("errexit", on);
                    }
                    'x' => {
                        shell.set_option("xtrace", on);
                    }
                    'u' => {
                        shell.set_option("nounset", on);
                    }
                    'n' => {
                        shell.set_option("noexec", on);
                    }
                    'f' => {
                        shell.set_option("rcs", !on);
                    }
                    'a' => {
                        shell.set_option("allexport", on);
                    }
                    'm' => {
                        shell.set_option("monitor", on);
                    }
                    'v' => {}
                    's' => {}
                    _ => {}
                }
            }
        } else {
            shell.positional = args[i..].to_vec();
            return 0;
        }
        i += 1;
    }
    0
}

fn builtin_shift(shell: &mut Shell, args: &[String]) -> i32 {
    let n = args
        .first()
        .and_then(|s| s.parse::<usize>().ok())
        .unwrap_or(1);
    if n > shell.positional.len() {
        return 1;
    }
    shell.positional.drain(0..n);
    0
}

// ---------------- External dispatch wrappers ----------------

fn builtin_command(shell: &mut Shell, args: &[String]) -> Flow {
    let mut show = false;
    let mut verbose = false;
    let mut default_path = false;
    let mut i = 0;
    while let Some(flags) = args.get(i).and_then(|arg| arg.strip_prefix('-')) {
        if flags.is_empty() {
            break;
        }
        if flags == "-" {
            i += 1;
            break;
        }
        if !flags.bytes().all(|flag| matches!(flag, b'p' | b'v' | b'V')) {
            // zsh treats unrecognized flags as part of the command line.
            return shell.run_command_prefix(args, false);
        }
        default_path |= flags.contains('p');
        show |= flags.contains('v') || flags.contains('V');
        verbose |= flags.contains('V');
        i += 1;
    }
    if show {
        let mut status = i32::from(i == args.len());
        for name in &args[i..] {
            status |= describe_command(shell, name, verbose, default_path);
        }
        return Flow::Normal(status);
    }
    shell.run_command_prefix(&args[i..], default_path)
}

fn builtin_builtin(shell: &mut Shell, args: &[String]) -> Flow {
    if args.is_empty() {
        return Flow::Normal(0);
    }
    let name = &args[0];
    if is_builtin(shell, name) {
        dispatch(shell, name, &args[1..], &[]).unwrap_or(Flow::Normal(1))
    } else {
        err(&format!("builtin: not a shell builtin: {name}\n"));
        Flow::Normal(1)
    }
}

fn describe_command(shell: &mut Shell, name: &str, verbose: bool, default_path: bool) -> i32 {
    if !default_path {
        if let Some(val) = shell.aliases.get(name) {
            out(&format!("{}: aliased to {}\n", name, val));
            return 0;
        }
        if shell.functions.contains_key(name) {
            if verbose {
                out(&format!("{} is a shell function\n", name));
            } else {
                out(&format!("{}\n", name));
            }
            return 0;
        }
    }
    if is_builtin(shell, name) {
        if verbose {
            out(&format!("{} is a shell builtin\n", name));
        } else {
            out(&format!("{}\n", name));
        }
        return 0;
    }
    let path = if default_path {
        crate::shell::find_default_command(name)
    } else {
        shell.find_command(name)
    };
    match path {
        Some(p) => {
            if verbose {
                out(&format!("{} is {}\n", name, p.display()));
            } else {
                out(&format!("{}\n", p.display()));
            }
            0
        }
        None => {
            if verbose {
                out(&format!("{} not found\n", name));
            }
            1
        }
    }
}

fn builtin_type(shell: &mut Shell, cmd: &str, args: &[String]) -> i32 {
    let verbose = cmd == "which" || cmd == "type" || args.iter().any(|a| a == "-v" || a == "-V");
    let names: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    let mut st = 0;
    for n in names {
        if describe_command(shell, n, verbose, false) != 0 {
            st = 1;
        }
    }
    st
}

// ---------------- Aliases ----------------

fn builtin_alias(shell: &mut Shell, args: &[String]) -> i32 {
    if args.is_empty() {
        let mut entries: Vec<(&String, &String)> = shell.aliases.iter().collect();
        entries.sort();
        for (k, v) in entries {
            out(&format!("{}={}\n", k, v));
        }
        return 0;
    }
    let mut st = 0;
    for a in args {
        match a.find('=') {
            Some(eq) => {
                shell
                    .aliases
                    .insert(a[..eq].to_string(), a[eq + 1..].to_string());
            }
            None => {
                if let Some(v) = shell.aliases.get(a) {
                    out(&format!("{}={}\n", a, v));
                } else {
                    err(&format!("alias: no such alias: {a}\n"));
                    st = 1;
                }
            }
        }
    }
    st
}

fn builtin_unalias(shell: &mut Shell, args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-m") {
        shell.aliases.clear();
        return 0;
    }
    for a in args {
        shell.aliases.remove(a);
    }
    0
}

// ---------------- Jobs ----------------

fn builtin_jobs(shell: &mut Shell, _args: &[String]) -> i32 {
    shell.reap_jobs();
    for job in &shell.jobs {
        if job.disowned {
            continue;
        }
        let state = match job.state {
            JobState::Running => "running",
            JobState::Stopped => "suspended",
            JobState::Done(st) => {
                if st == 0 {
                    "done"
                } else {
                    "done(exit)"
                }
            }
        };
        out(&format!("[{}]  {}  {}\n", job.id, state, job.cmd));
    }
    0
}

fn parse_job_spec(shell: &mut Shell, spec: Option<&String>) -> Option<usize> {
    let s = spec?;
    if let Some(rest) = s.strip_prefix('%') {
        let n: usize = rest.parse().ok()?;
        shell.jobs.iter().position(|j| j.id == n)
    } else {
        None
    }
}

fn builtin_fg(shell: &mut Shell, args: &[String]) -> i32 {
    shell.reap_jobs();
    let idx = parse_job_spec(shell, args.first()).or_else(|| shell.jobs.len().checked_sub(1));
    let idx = match idx {
        Some(i) if i < shell.jobs.len() => i,
        _ => {
            err("fg: no current job\n");
            return 1;
        }
    };
    let job = shell.jobs[idx].clone();
    if shell.job_control {
        shell.give_terminal(job.pgid);
        unsafe {
            libc::kill(-job.pgid, libc::SIGCONT);
        }
    } else {
        for pid in &job.pids {
            unsafe {
                libc::kill(*pid, libc::SIGCONT);
            }
        }
    }
    let mut st = 0;
    let mut stopped = false;
    for pid in &job.pids {
        if shell.job_control {
            let (s, stop) = proc::wait_pid_untraced(*pid);
            st = s;
            if stop {
                stopped = true;
            }
        } else {
            st = proc::wait_pid(*pid);
        }
    }
    if shell.job_control {
        shell.take_terminal();
    }
    if stopped {
        if let Some(j) = shell.jobs.get_mut(idx) {
            j.state = JobState::Stopped;
        }
        eprintln!("[{}] suspended  {}", job.id, job.cmd);
    } else {
        shell.jobs.remove(idx);
    }
    st
}

fn builtin_bg(shell: &mut Shell, args: &[String]) -> i32 {
    shell.reap_jobs();
    let idx = parse_job_spec(shell, args.first()).or_else(|| shell.jobs.len().checked_sub(1));
    match idx {
        Some(i) if i < shell.jobs.len() => {
            let job = shell.jobs[i].clone();
            if shell.job_control {
                unsafe {
                    libc::kill(-job.pgid, libc::SIGCONT);
                }
            } else {
                for pid in &job.pids {
                    unsafe {
                        libc::kill(*pid, libc::SIGCONT);
                    }
                }
            }
            if let Some(j) = shell.jobs.get_mut(i) {
                j.state = JobState::Running;
            }
            out(&format!("[{}] {}\n", job.id, job.cmd));
            0
        }
        None => {
            err("bg: no current job\n");
            1
        }
        _ => {
            err("bg: no current job\n");
            1
        }
    }
}

fn builtin_wait(shell: &mut Shell, args: &[String]) -> i32 {
    if args.is_empty() {
        shell.wait_for_jobs();
        // Like zsh (and POSIX), a bare `wait` returns 0.
        return 0;
    }
    let mut st = 0;
    for a in args {
        if let Some(idx) = parse_job_spec(shell, Some(a)) {
            let pids = match shell.jobs.get(idx) {
                Some(job) => job.pids.clone(),
                None => Vec::new(),
            };
            for pid in pids {
                st = proc::wait_pid(pid);
            }
        } else if let Ok(pid) = a.parse::<i32>() {
            st = proc::wait_pid(pid);
        } else {
            err(&format!("wait: job not found: {a}\n"));
            return 127;
        }
    }
    st
}

fn builtin_disown(shell: &mut Shell, args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-a") {
        for job in &mut shell.jobs {
            job.disowned = true;
        }
        return 0;
    }
    let specs: Vec<&String> = args.iter().filter(|a| !a.starts_with('-')).collect();
    if specs.is_empty() {
        if let Some(job) = shell.jobs.last_mut() {
            job.disowned = true;
        }
        return 0;
    }
    let mut st = 0;
    for spec in specs {
        match parse_job_spec(shell, Some(spec)) {
            Some(idx) => shell.jobs[idx].disowned = true,
            None => {
                err(&format!("{spec}: no such job\n"));
                st = 127;
            }
        }
    }
    st
}

fn builtin_kill(shell: &mut Shell, args: &[String]) -> i32 {
    let mut sig = libc::SIGTERM;
    let mut targets: Vec<&String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        if a == "-l" {
            out("HUP INT QUIT KILL TERM USR1 USR2\n");
            return 0;
        }
        if a == "-s" || a == "-n" {
            i += 1;
            if let Some(s) = args.get(i) {
                sig = parse_signal(s).unwrap_or(libc::SIGTERM);
            }
        } else if let Some(rest) = a.strip_prefix('-') {
            if let Some(s) = parse_signal(rest) {
                sig = s;
            }
        } else {
            targets.push(a);
        }
        i += 1;
    }
    let mut st = 0;
    for t in targets {
        if t.starts_with('%') {
            let Some(idx) = parse_job_spec(shell, Some(t)) else {
                err(&format!("{t}: no such job\n"));
                st = 1;
                continue;
            };
            let job = shell.jobs[idx].clone();
            let mut ok = false;
            if shell.job_control && job.pgid > 0 {
                ok = unsafe { libc::kill(-job.pgid, sig) } == 0;
            }
            if !ok {
                for pid in &job.pids {
                    if unsafe { libc::kill(*pid, sig) } == 0 {
                        ok = true;
                    }
                }
            }
            if !ok {
                err(&format!("kill: {}: no such process\n", t));
                st = 1;
            }
            continue;
        }
        let pid: i32 = match t.parse() {
            Ok(p) => p,
            Err(_) => {
                err(&format!("kill: {}: no such process\n", t));
                st = 1;
                continue;
            }
        };
        if unsafe { libc::kill(pid, sig) } != 0 {
            err(&format!("kill: {}: no such process\n", t));
            st = 1;
        }
    }
    st
}

fn parse_signal(s: &str) -> Option<i32> {
    let s = s.trim_start_matches("SIG").to_uppercase();
    Some(match s.as_str() {
        "HUP" | "1" => libc::SIGHUP,
        "INT" | "2" => libc::SIGINT,
        "QUIT" | "3" => libc::SIGQUIT,
        "ILL" | "4" => libc::SIGILL,
        "TRAP" | "5" => libc::SIGTRAP,
        "ABRT" | "6" => libc::SIGABRT,
        "BUS" | "10" => libc::SIGBUS,
        "FPE" | "8" => libc::SIGFPE,
        "KILL" | "9" => libc::SIGKILL,
        "USR1" | "30" => libc::SIGUSR1,
        "SEGV" | "11" => libc::SIGSEGV,
        "USR2" | "31" => libc::SIGUSR2,
        "PIPE" | "13" => libc::SIGPIPE,
        "ALRM" | "14" => libc::SIGALRM,
        "TERM" | "15" => libc::SIGTERM,
        "CHLD" | "20" => libc::SIGCHLD,
        "CONT" | "19" => libc::SIGCONT,
        "STOP" | "17" => libc::SIGSTOP,
        "TSTP" | "18" => libc::SIGTSTP,
        "TTIN" | "21" => libc::SIGTTIN,
        "TTOU" | "22" => libc::SIGTTOU,
        "WINCH" | "28" => libc::SIGWINCH,
        _ => return None,
    })
}

// ---------------- traps ----------------

fn builtin_trap(shell: &mut Shell, args: &[String]) -> i32 {
    if args.is_empty() {
        let mut keys: Vec<(&i32, &Rc<List>)> = shell.traps.iter().collect();
        keys.sort_by_key(|(k, _)| **k);
        for (k, _) in keys {
            let name = if *k == 0 {
                "EXIT".to_string()
            } else {
                signal_name(*k)
            };
            out(&format!("trap -- '{}' {}\n", "", name));
        }
        return 0;
    }
    if args[0] == "-l" {
        out("HUP INT QUIT ILL TRAP ABRT BUS FPE KILL USR1 SEGV USR2 PIPE ALRM TERM\n");
        return 0;
    }
    let action = &args[0];
    let signals: Vec<String> = if args.len() == 1 {
        vec!["EXIT".to_string()]
    } else {
        args[1..].to_vec()
    };
    for sig in &signals {
        let num = if sig.eq_ignore_ascii_case("EXIT") || sig == "0" {
            0
        } else if sig.eq_ignore_ascii_case("ZERR") {
            -1
        } else {
            match parse_signal(sig) {
                Some(n) => n,
                None => {
                    err(&format!("trap: bad signal: {sig}\n"));
                    continue;
                }
            }
        };
        if action == "-" {
            shell.traps.remove(&num);
            if num > 0 {
                crate::exec::restore_default_signal(num);
            }
        } else {
            match parser::parse(action) {
                Ok(list) => {
                    shell.traps.insert(num, Rc::new(list));
                    if num == 0 {
                        // A freshly set EXIT trap re-arms execution: child
                        // processes suppress the inherited trap (run_child_list
                        // marks it as run) until one is set here.
                        shell.exit_trap_ran = false;
                    }
                    if num > 0 {
                        crate::exec::install_trap_handler(num);
                    }
                }
                Err(e) => {
                    err(&format!("trap: {}\n", e.msg));
                }
            }
        }
    }
    0
}

fn signal_name(n: i32) -> String {
    match n {
        libc::SIGHUP => "HUP",
        libc::SIGINT => "INT",
        libc::SIGQUIT => "QUIT",
        libc::SIGTERM => "TERM",
        libc::SIGKILL => "KILL",
        libc::SIGUSR1 => "USR1",
        libc::SIGUSR2 => "USR2",
        libc::SIGPIPE => "PIPE",
        libc::SIGALRM => "ALRM",
        libc::SIGCHLD => "CHLD",
        _ => "SIG",
    }
    .to_string()
}

// ---------------- read ----------------

fn read_byte_fd(fd: i32) -> Option<u8> {
    let mut b = 0u8;
    loop {
        let n = unsafe { libc::read(fd, &mut b as *mut u8 as *mut libc::c_void, 1) };
        if n == 1 {
            return Some(b);
        }
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        return None;
    }
}

fn builtin_read(shell: &mut Shell, args: &[String]) -> i32 {
    let mut raw = false;
    let mut array: Option<String> = None;
    let mut delim = b'\n';
    let mut fd = 0i32;
    let mut prompt: Option<String> = None;
    let mut names: Vec<String> = Vec::new();
    let mut timeout: Option<f64> = None;
    let mut read_chars: Option<usize> = None;
    let mut quiet = false;
    let mut no_echo = false;
    let mut coproc_input = false;
    let mut i = 0;
    while i < args.len() {
        let a = &args[i];
        match a.as_str() {
            "-r" => raw = true,
            "-A" => {
                i += 1;
                array = args.get(i).cloned();
            }
            "-d" => {
                i += 1;
                if let Some(d) = args.get(i) {
                    delim = d.bytes().next().unwrap_or(b'\n');
                }
            }
            "-u" => {
                i += 1;
                fd = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
            }
            "-p" => coproc_input = true,
            "-t" => {
                i += 1;
                timeout = args.get(i).and_then(|s| s.parse().ok());
            }
            "-k" => {
                i += 1;
                read_chars = args.get(i).and_then(|s| s.parse().ok());
            }
            "-q" => quiet = true,
            "-s" => no_echo = true,
            _ => {
                if let Some(q) = a.find('?') {
                    prompt = Some(a[q + 1..].to_string());
                    names.push(a[..q].to_string());
                } else {
                    names.push(a.clone());
                }
            }
        }
        i += 1;
    }
    if coproc_input {
        match &shell.coproc {
            Some(c) => fd = c.out_fd,
            None => {
                err("read: no coprocess\n");
                return 1;
            }
        }
    }
    if let Some(t) = timeout {
        let mut pfd = libc::pollfd {
            fd,
            events: libc::POLLIN,
            revents: 0,
        };
        let ms = (t * 1000.0) as i32;
        if unsafe { libc::poll(&mut pfd, 1, ms) } <= 0 {
            return 1;
        }
    }
    if quiet {
        let b = read_byte_fd(fd);
        let c = b.map(|b| b as char).unwrap_or('\0');
        shell.set_scalar("REPLY", c.to_string());
        return if c == 'y' || c == 'Y' { 0 } else { 1 };
    }
    if let Some(n) = read_chars {
        let mut bytes = Vec::new();
        for _ in 0..n {
            match read_byte_fd(fd) {
                Some(b) => bytes.push(b),
                None => break,
            }
        }
        let text = crate::shell::bytes_to_string(&bytes);
        let target = names
            .first()
            .cloned()
            .unwrap_or_else(|| "REPLY".to_string());
        return read_assign(shell, &target, VarValue::Scalar(text));
    }
    let _echo_guard = if no_echo && unsafe { libc::isatty(fd) } == 1 {
        EchoGuard::disable(fd)
    } else {
        None
    };
    if let Some(p) = prompt {
        err(&p);
    }
    let mut bytes = Vec::new();
    loop {
        match read_byte_fd(fd) {
            Some(b) if b == delim => break,
            Some(b'\\') if !raw => match read_byte_fd(fd) {
                Some(b'\n') => {}
                Some(other) => bytes.push(other),
                None => break,
            },
            Some(b) => bytes.push(b),
            None => {
                if bytes.is_empty() {
                    return 1;
                }
                break;
            }
        }
    }
    let line = crate::shell::bytes_to_string(&bytes);
    if let Some(name) = array {
        let ifs = shell.get_str("IFS");
        let fields: Vec<String> = line
            .split(|c: char| ifs.contains(c))
            .filter(|s| !s.is_empty())
            .map(|s| s.to_string())
            .collect();
        return read_assign(shell, &name, VarValue::Array(fields));
    }
    if names.is_empty() {
        shell.set_scalar("REPLY", line);
        return 0;
    }
    let ifs = shell.get_str("IFS");
    let is_sep = |c: char| ifs.contains(c);
    let mut rest: &str = line.as_str();
    for (idx, name) in names.iter().enumerate() {
        let text = rest.trim_start_matches(is_sep);
        let val = if idx + 1 == names.len() {
            text
        } else {
            let end = text.find(is_sep).unwrap_or(text.len());
            rest = &text[end..];
            &text[..end]
        };
        if read_assign(shell, name, VarValue::Scalar(val.to_owned())) != 0 {
            return 1;
        }
    }
    0
}

fn read_assign(shell: &mut Shell, name: &str, value: VarValue) -> i32 {
    if let Err(e) = shell.assign_var(name, value, false) {
        err(&format!("read: {e}\n"));
        return 1;
    }
    0
}

// ---------------- misc ----------------

fn builtin_umask(args: &[String]) -> i32 {
    if args.is_empty() {
        let mask = unsafe { libc::umask(0) };
        unsafe { libc::umask(mask) };
        out(&format!("{:04o}\n", mask));
        return 0;
    }
    if args[0] == "-S" {
        let mask = unsafe { libc::umask(0) };
        unsafe { libc::umask(mask) };
        out(&format!(
            "u={} g={} o={}\n",
            7 - ((mask >> 6) & 7),
            7 - ((mask >> 3) & 7),
            7 - (mask & 7)
        ));
        return 0;
    }
    if let Ok(m) = u32::from_str_radix(&args[0], 8) {
        unsafe { libc::umask(m as libc::mode_t) };
        0
    } else {
        err("umask: invalid mask\n");
        1
    }
}

fn builtin_setopt(shell: &mut Shell, args: &[String], on: bool) -> i32 {
    if args.is_empty() {
        for name in crate::shell::OPTION_NAMES {
            if shell.get_option(name) == Some(on) {
                out(&format!("{name}\n"));
            }
        }
        return 0;
    }
    let mut st = 0;
    for a in args {
        let canon: String = a
            .chars()
            .filter(|c| *c != '_' && *c != '-')
            .map(|c| c.to_ascii_uppercase())
            .collect();
        if canon == "LOCALOPTIONS" {
            if on {
                shell.save_local_options();
            } else if let Some(slot) = shell.local_options.last_mut() {
                *slot = None;
            }
            continue;
        }
        let target = if let Some(rest) = a.strip_prefix("no") {
            // `setopt nonomatch` etc.
            if shell.get_option(rest).is_some() {
                shell.set_option(rest, !on);
                continue;
            }
            a.as_str()
        } else {
            a.as_str()
        };
        if !shell.set_option(target, on) {
            err(&format!("setopt: no such option: {a}\n"));
            st = 1;
        }
    }
    st
}

fn builtin_emulate(shell: &mut Shell, args: &[String]) -> i32 {
    if args.iter().any(|a| a == "-L") {
        shell.save_local_options();
    }
    let mode = args
        .iter()
        .find(|a| !a.starts_with('-'))
        .cloned()
        .unwrap_or_else(|| "zsh".to_string());
    if mode == "sh" || mode == "ksh" {
        shell.options = crate::shell::Options::default();
        shell.set_option("shwordsplit", true);
        shell.set_option("ksharrays", true);
        shell.set_option("nomatch", false);
        shell.set_option("equals", false);
        shell.options.posix_builtins = true;
    } else {
        shell.options = crate::shell::Options::default();
        shell.options.interactive = shell.interactive;
    }
    0
}

fn builtin_bindkey(shell: &mut Shell, args: &[String]) -> i32 {
    use crate::interactive::{key_notation, notation_bytes, widget_to_key};
    use crate::shell::KeymapRef;

    let mut map_name: Option<String> = None;
    let mut remove = false;
    let mut commands = false;
    let mut string = false;
    let mut list_names = false;
    let mut list_verbose = false;
    let mut create = false;
    let mut link = false;
    let mut delete = false;
    let mut reset = false;
    let mut selected_ev = false;
    let mut i = 0;
    while i < args.len() {
        let a = args[i].as_str();
        match a {
            "-e" | "-v" => {
                shell.vi_mode = a == "-v";
                let target = if a == "-v" { "viins" } else { "emacs" };
                if let Some(t) = shell.keymap_names.get(target).copied() {
                    shell.keymap_names.insert("main".into(), t);
                }
                map_name = Some(target.to_string());
                selected_ev = true;
            }
            "-a" => map_name = Some("vicmd".into()),
            "-M" => {
                i += 1;
                let Some(name) = args.get(i) else {
                    err("bindkey: argument expected: -M\n");
                    return 1;
                };
                map_name = Some(name.clone());
            }
            "-N" => create = true,
            "-A" => link = true,
            "-D" => delete = true,
            "-d" => reset = true,
            "-l" => list_names = true,
            "-L" => commands = true,
            "-lL" | "-Ll" => {
                list_names = true;
                list_verbose = true;
            }
            "-r" => remove = true,
            "-s" => string = true,
            "--" => {
                i += 1;
                break;
            }
            _ => break,
        }
        i += 1;
    }
    let rest: Vec<String> = args[i..].to_vec();

    if reset {
        shell.reset_keymaps();
        return 0;
    }

    if list_names {
        let names: Vec<String> = if rest.is_empty() {
            shell.keymap_names.keys().cloned().collect()
        } else {
            let mut v = Vec::new();
            for n in &rest {
                if !shell.keymap_names.contains_key(n) {
                    err(&format!("bindkey: no such keymap: `{n}'\n"));
                    return 1;
                }
                v.push(n.clone());
            }
            v
        };
        for n in names {
            if list_verbose {
                if n == ".safe" {
                    continue;
                }
                let target = shell.keymap_names[&n];
                match shell.keymap_primary.get(&target) {
                    Some(primary) if *primary != n => out(&format!("bindkey -A {primary} {n}\n")),
                    _ => out(&format!("bindkey -N {n}\n")),
                }
            } else {
                out(&format!("{n}\n"));
            }
        }
        return 0;
    }

    if delete {
        for n in &rest {
            if n == ".safe" {
                err("bindkey: keymap name `.safe' is protected\n");
                return 1;
            }
            let Some(target) = shell.keymap_names.remove(n) else {
                err(&format!("bindkey: no such keymap `{n}'\n"));
                return 1;
            };
            if shell
                .keymap_primary
                .get(&target)
                .map(|p| p == n)
                .unwrap_or(false)
            {
                shell.keymap_primary.remove(&target);
                if let Some((next, _)) = shell.keymap_names.iter().find(|(_, t)| **t == target) {
                    shell.keymap_primary.insert(target, next.clone());
                }
            }
        }
        return 0;
    }
    if create {
        let Some(n) = rest.first() else {
            err("bindkey: not enough arguments for -N\n");
            return 1;
        };
        if n == ".safe" {
            err("bindkey: keymap name `.safe' is protected\n");
            return 1;
        }
        let base = match rest.get(1) {
            Some(b) => match shell.keymap_names.get(b).copied() {
                Some(t) => Some(t),
                None => {
                    err(&format!("bindkey: no such keymap `{b}'\n"));
                    return 1;
                }
            },
            None => None,
        };
        shell.extra_keymaps.push(crate::shell::ExtraKeymap {
            fallback: base,
            ..Default::default()
        });
        let idx = shell.extra_keymaps.len() - 1;
        let target = KeymapRef::Extra(idx);
        if let Some(old) = shell.keymap_names.insert(n.clone(), target) {
            if shell
                .keymap_primary
                .get(&old)
                .map(|p| p == n)
                .unwrap_or(false)
            {
                shell.keymap_primary.remove(&old);
            }
        }
        shell.keymap_primary.insert(target, n.clone());
        return 0;
    }
    if link {
        let (Some(old), Some(new)) = (rest.first(), rest.get(1)) else {
            err("bindkey: not enough arguments for -A\n");
            return 1;
        };
        let Some(target) = shell.keymap_names.get(old).copied() else {
            err(&format!("bindkey: no such keymap `{old}'\n"));
            return 1;
        };
        if new == ".safe" {
            err("bindkey: keymap name `.safe' is protected\n");
            return 1;
        }
        shell.keymap_names.insert(new.clone(), target);
        return 0;
    }

    let name = map_name.clone().unwrap_or_else(|| "main".to_string());
    let Some(target) = shell.keymap_names.get(&name).copied() else {
        err(&format!("bindkey: no such keymap `{name}'\n"));
        return 1;
    };
    // With -e/-v and fewer than two arguments zsh silently does nothing.
    if selected_ev && !remove && !string && rest.len() < 2 {
        return 0;
    }
    if name == ".safe" && (remove || string || rest.len() > 1) {
        err("bindkey: keymap `.safe' is protected\n");
        return 1;
    }
    let map_flag = if name == "main" {
        String::new()
    } else if name == "vicmd" {
        "-a".to_string()
    } else {
        format!("-M {name}")
    };
    let show = |bytes: &[u8], value: &str, is_string: bool| {
        let dotted;
        let value = if name == ".safe" && !is_string && !value.starts_with('.') {
            dotted = format!(".{value}");
            dotted.as_str()
        } else {
            value
        };
        let key = key_notation(bytes);
        if commands {
            let mut flags = String::new();
            if is_string {
                flags.push_str(" -s");
            }
            if !map_flag.is_empty() {
                flags.push(' ');
                flags.push_str(&map_flag);
            }
            out(&format!("bindkey{flags} {key} {value}\n"));
        } else {
            out(&format!("{key} {value}\n"));
        }
    };

    if remove {
        for arg in &rest {
            let bytes = notation_bytes(arg);
            shell.keymap_strings_mut(target).remove(&bytes);
            shell
                .keymap_widgets_mut(target)
                .insert(bytes, "undefined-key".into());
        }
    } else if rest.is_empty() {
        let (chain_map, chain_widgets, chain_strings) = keymap_chain(shell, target);
        if commands {
            print_keymap_bindings(
                &map_flag,
                chain_map,
                Some(&chain_widgets),
                Some(&chain_strings),
            );
        } else {
            for (bytes, widget) in &chain_widgets {
                show(bytes, widget, false);
            }
            for (bytes, text) in &chain_strings {
                show(bytes, &key_notation(text.as_bytes()), true);
            }
        }
    } else if rest.len() == 1 {
        let bytes = notation_bytes(&rest[0]);
        let (chain_map, chain_widgets, chain_strings) = keymap_chain(shell, target);
        if let Some(text) = chain_strings.get(&bytes) {
            let text = key_notation(text.as_bytes());
            show(&bytes, &text, true);
        } else {
            let widget = chain_widgets
                .get(&bytes)
                .map(String::as_str)
                .or_else(|| chain_map.and_then(|m| crate::interactive::default_binding(m, &bytes)))
                .or_else(|| chain_map.and_then(|m| m.default_widget(&bytes)))
                .unwrap_or("undefined-key");
            show(&bytes, widget, false);
        }
    } else if string {
        for pair in rest.chunks_exact(2) {
            let bytes = notation_bytes(&pair[0]);
            if bytes.is_empty() {
                continue;
            }
            shell.keymap_widgets_mut(target).remove(&bytes);
            shell
                .keymap_strings_mut(target)
                .insert(bytes, pair[1].clone());
        }
    } else {
        for pair in rest.chunks_exact(2) {
            let bytes = notation_bytes(&pair[0]);
            let widget = &pair[1];
            if !bytes.is_empty()
                && (widget_to_key(widget).is_some() || shell.zle_widgets.contains_key(widget))
            {
                shell.keymap_strings_mut(target).remove(&bytes);
                shell
                    .keymap_widgets_mut(target)
                    .insert(bytes, widget.clone());
            }
        }
    }
    0
}

/// Resolve a keymap and its fallback chain into (default table, bindings).
fn keymap_chain(
    shell: &Shell,
    target: crate::shell::KeymapRef,
) -> (
    Option<crate::interactive::Keymap>,
    std::collections::BTreeMap<Vec<u8>, String>,
    std::collections::BTreeMap<Vec<u8>, String>,
) {
    fn walk(
        shell: &Shell,
        target: crate::shell::KeymapRef,
        depth: usize,
        out: &mut (
            Option<crate::interactive::Keymap>,
            std::collections::BTreeMap<Vec<u8>, String>,
            std::collections::BTreeMap<Vec<u8>, String>,
        ),
    ) {
        if depth > 16 {
            return;
        }
        match target {
            crate::shell::KeymapRef::Standard(m) => {
                if out.0.is_none() {
                    out.0 = Some(m);
                }
                if let Some(keys) = shell.keybindings.get(&m) {
                    out.1.extend(keys.clone());
                }
                if let Some(keys) = shell.string_bindings.get(&m) {
                    out.2.extend(keys.clone());
                }
            }
            crate::shell::KeymapRef::Extra(i) => {
                let km = &shell.extra_keymaps[i];
                if let Some(fallback) = km.fallback {
                    walk(shell, fallback, depth + 1, out);
                }
                out.1.extend(km.widgets.clone());
                out.2.extend(km.strings.clone());
            }
        }
    }
    let mut out = (
        None,
        std::collections::BTreeMap::new(),
        std::collections::BTreeMap::new(),
    );
    walk(shell, target, 0, &mut out);
    out
}

/// One line of `bindkey -L` output: a single key or a range of
/// single-character keys, with the widget (or string replacement) bound.
#[derive(Clone)]
struct BindRow {
    range: Option<((bool, u8), (bool, u8))>,
    key: String,
    value: String,
    is_string: bool,
}

fn first_quoted_len(s: &str) -> Option<usize> {
    let bytes = s.as_bytes();
    if bytes.first() != Some(&b'"') {
        return None;
    }
    let mut i = 1;
    while i < bytes.len() {
        if bytes[i] == b'\\' {
            i += 2;
            continue;
        }
        if bytes[i] == b'"' {
            return Some(i + 1);
        }
        i += 1;
    }
    None
}

/// Parse one logical character of zsh's bind notation (ignoring any
/// remaining text after it).
fn parse_endpoint_body(s: &str) -> Option<u8> {
    let mut chars = s.chars();
    match chars.next()? {
        '^' => {
            let c = chars.next()?;
            Some(match c {
                '?' => 0x7f,
                '[' => 0x1b,
                '\\' => 0x1c,
                '^' => 0x1e,
                '_' => 0x1f,
                c => (c.to_ascii_uppercase() as u8) & 0x1f,
            })
        }
        '\\' => Some(chars.next()? as u8),
        c => Some(c as u8),
    }
}

fn parse_endpoint(text: &str) -> Option<(bool, u8)> {
    let inner = text.strip_prefix('"')?.strip_suffix('"')?;
    if let Some(rest) = inner.strip_prefix("\\M-") {
        return Some((true, parse_endpoint_body(rest)?));
    }
    Some((false, parse_endpoint_body(inner)?))
}

fn parse_range_keytext(s: &str) -> Option<((bool, u8), (bool, u8))> {
    let first_len = first_quoted_len(s)?;
    let last = s[first_len..].strip_prefix('-')?;
    Some((parse_endpoint(&s[..first_len])?, parse_endpoint(last)?))
}

fn endpoint_notation((meta, code): (bool, u8)) -> String {
    if meta {
        crate::interactive::meta_notation(code)
    } else {
        crate::interactive::key_notation(&[code])
    }
}

fn decode_single(bytes: &[u8]) -> Option<(bool, u8)> {
    match bytes {
        [b] => Some((false, *b)),
        [0x1b, b] => Some((true, *b)),
        _ => None,
    }
}

fn range_row(first: (bool, u8), last: (bool, u8), value: String, is_string: bool) -> BindRow {
    if first == last {
        BindRow {
            range: None,
            key: endpoint_notation(first),
            value,
            is_string,
        }
    } else {
        BindRow {
            range: Some((first, last)),
            key: String::new(),
            value,
            is_string,
        }
    }
}

/// Sort key approximating zsh's metafied key ordering.
fn notation_sort_key(text: &str) -> Vec<u8> {
    let Some(inner) = text.strip_prefix('"').and_then(|s| s.strip_suffix('"')) else {
        return vec![0xff];
    };
    let mut out = Vec::new();
    let mut chars = inner.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                let Some(n) = chars.next() else { break };
                if n == 'M' && chars.peek() == Some(&'-') {
                    chars.next();
                    let rest: String = chars.clone().collect();
                    if let Some(code) = parse_endpoint_body(&rest) {
                        out.push(0x83);
                        out.push(code ^ 32);
                    }
                    // Skip the logical character that was named.
                    match chars.next() {
                        Some('^') | Some('\\') => {
                            chars.next();
                        }
                        _ => {}
                    }
                } else {
                    out.push(n as u8);
                }
            }
            '^' => {
                let Some(n) = chars.next() else { break };
                out.push(match n {
                    '?' => 0x7f,
                    '[' => 0x1b,
                    '\\' => 0x1c,
                    '^' => 0x1e,
                    '_' => 0x1f,
                    c => (c.to_ascii_uppercase() as u8) & 0x1f,
                });
            }
            c => out.push(c as u8),
        }
    }
    out
}

fn row_sort_key(row: &BindRow) -> Vec<u8> {
    match row.range {
        Some((first, _)) => notation_sort_key(&endpoint_notation(first)),
        None => notation_sort_key(&row.key),
    }
}

/// `bindkey -L` output for one keymap: zsh's default table (with ranges and
/// `-R`) merged with user bindings; ranges are split around overrides.
fn print_keymap_bindings(
    map_flag: &str,
    default_map: Option<crate::interactive::Keymap>,
    widgets: Option<&std::collections::BTreeMap<Vec<u8>, String>>,
    strings: Option<&std::collections::BTreeMap<Vec<u8>, String>>,
) {
    use crate::interactive::{binding_notation, key_notation};

    let mut rows: Vec<BindRow> = Vec::new();
    if let Some(map) = default_map {
        if let Some((_, defaults)) = crate::zle_defaults::DEFAULT_BINDINGS
            .iter()
            .find(|(name, _)| *name == map.name())
        {
            for (range, keytext, value, is_string) in *defaults {
                let parsed = if *range {
                    parse_range_keytext(keytext)
                } else {
                    None
                };
                rows.push(BindRow {
                    range: parsed,
                    key: keytext.to_string(),
                    value: value.to_string(),
                    is_string: *is_string,
                });
            }
        }
    }
    let mut overrides: Vec<(Vec<u8>, String, bool)> = Vec::new();
    if let Some(widgets) = widgets {
        for (bytes, widget) in widgets {
            overrides.push((bytes.clone(), widget.clone(), false));
        }
    }
    if let Some(strings) = strings {
        for (bytes, text) in strings {
            overrides.push((bytes.clone(), key_notation(text.as_bytes()), true));
        }
    }
    for (bytes, value, is_string) in overrides {
        let key = binding_notation(&bytes);
        if let Some(row) = rows.iter_mut().find(|r| r.range.is_none() && r.key == key) {
            row.value = value;
            row.is_string = is_string;
            continue;
        }
        let decoded = decode_single(&bytes);
        let split = decoded.and_then(|(meta, code)| {
            rows.iter().position(|row| match row.range {
                Some((first, last)) => {
                    first.0 == last.0 && first.0 == meta && code >= first.1 && code <= last.1
                }
                None => false,
            })
        });
        if let Some(idx) = split {
            let row = rows.remove(idx);
            let (first, last) = row.range.unwrap();
            let (meta, code) = decoded.unwrap();
            let mut pieces = Vec::new();
            if code > first.1 {
                pieces.push(range_row(
                    first,
                    (meta, code - 1),
                    row.value.clone(),
                    row.is_string,
                ));
            }
            pieces.push(BindRow {
                range: None,
                key,
                value,
                is_string,
            });
            if code < last.1 {
                pieces.push(range_row(
                    (meta, code + 1),
                    last,
                    row.value.clone(),
                    row.is_string,
                ));
            }
            rows.splice(idx..idx, pieces);
            continue;
        }
        let new_row = BindRow {
            range: None,
            key,
            value,
            is_string,
        };
        // Keep zsh's key order: insert before the first greater key.
        let new_key = row_sort_key(&new_row);
        let pos = rows
            .iter()
            .position(|r| row_sort_key(r) > new_key)
            .unwrap_or(rows.len());
        rows.insert(pos, new_row);
    }

    for row in rows {
        let mut line = String::from("bindkey ");
        if row.range.is_some() {
            line.push_str("-R ");
        }
        if row.is_string {
            line.push_str("-s ");
        }
        if !map_flag.is_empty() {
            line.push_str(map_flag);
            line.push(' ');
        }
        let keytext = match row.range {
            Some((first, last)) if first.0 == last.0 => {
                format!("{}-{}", endpoint_notation(first), endpoint_notation(last))
            }
            _ => row.key.clone(),
        };
        // zsh prints `--` when the first key begins with `-` and no -M flag
        // (or the -a shorthand) precedes it.
        if (map_flag.is_empty() || map_flag == "-a") && keytext.starts_with("\"-") {
            line.push_str("-- ");
        }
        line.push_str(&keytext);
        line.push(' ');
        line.push_str(&row.value);
        line.push('\n');
        out(&line);
    }
}

fn builtin_zstyle(shell: &mut Shell, args: &[String]) -> i32 {
    if args.is_empty() {
        list_styles(shell, None, None);
        return 0;
    }
    let mut mode: Option<char> = None;
    let mut delete = false;
    let mut list = false;
    let mut i = 0;
    while i < args.len() && args[i].starts_with('-') && args[i].len() > 1 {
        match args[i].as_str() {
            "-L" => list = true,
            "-d" => delete = true,
            "-s" => mode = Some('s'),
            "-b" => mode = Some('b'),
            "-a" => mode = Some('a'),
            "-t" => mode = Some('t'),
            "-g" | "-e" => {}
            _ => {}
        }
        i += 1;
    }
    if i >= args.len() {
        if list {
            list_styles(shell, None, None);
        }
        return 0;
    }
    let pattern = args[i].clone();
    i += 1;
    if i >= args.len() {
        list_styles(shell, Some(&pattern), None);
        return 0;
    }
    let style = args[i].clone();
    i += 1;
    let key = format!("{pattern}\u{0}{style}");
    if delete {
        shell.styles.remove(&key);
        return 0;
    }
    if list {
        list_styles(shell, Some(&pattern), Some(&style));
        return 0;
    }
    if let Some(kind) = mode {
        let vals = shell.zstyle_lookup(&pattern, &style).unwrap_or_default();
        if kind == 't' {
            if vals.is_empty() {
                return 2;
            }
            let want = &args[i..];
            let good = if want.is_empty() {
                vals[0] != "false" && vals[0] != "no" && vals[0] != "0"
            } else {
                vals == want
            };
            return if good { 0 } else { 1 };
        }
        let varname = match args.get(i) {
            Some(v) => v.clone(),
            None => return 1,
        };
        match kind {
            's' => shell.set_scalar(&varname, vals.join(" ")),
            'a' => shell.set_array(&varname, vals),
            'b' => {
                let truth =
                    vals.len() == 1 && matches!(vals[0].as_str(), "yes" | "true" | "on" | "1");
                shell.set_scalar(&varname, if truth { "yes" } else { "no" });
            }
            _ => {}
        }
        return 0;
    }
    shell.styles.insert(key, args[i..].to_vec());
    0
}

fn list_styles(shell: &Shell, pattern: Option<&str>, style: Option<&str>) {
    let mut entries: Vec<(&String, &Vec<String>)> = shell.styles.iter().collect();
    entries.sort();
    for (k, v) in entries {
        let (pat, sty) = match k.split_once('\u{0}') {
            Some(x) => x,
            None => continue,
        };
        if let Some(p) = pattern {
            if pat != p {
                continue;
            }
        }
        if let Some(st) = style {
            if sty != st {
                continue;
            }
        }
        out(&format!("zstyle '{}' {} {}\n", pat, sty, v.join(" ")));
    }
}

fn builtin_ulimit(args: &[String]) -> i32 {
    let mut hard = false;
    let mut soft = false;
    let mut show_all = false;
    let mut resources = Vec::new();
    let mut limit: Option<String> = None;
    for a in args {
        if a.starts_with('-') && a.len() > 1 && limit.is_none() {
            for c in a[1..].chars() {
                match c {
                    'H' => hard = true,
                    'S' => soft = true,
                    'a' => show_all = true,
                    'c' => resources.push(('c', libc::RLIMIT_CORE, "core file size")),
                    'd' => resources.push(('d', libc::RLIMIT_DATA, "data seg size")),
                    'f' => resources.push(('f', libc::RLIMIT_FSIZE, "file size")),
                    'n' => resources.push(('n', libc::RLIMIT_NOFILE, "open files")),
                    's' => resources.push(('s', libc::RLIMIT_STACK, "stack size")),
                    't' => resources.push(('t', libc::RLIMIT_CPU, "cpu time")),
                    'm' => resources.push(('m', libc::RLIMIT_RSS, "resident set size")),
                    'l' => resources.push(('l', libc::RLIMIT_MEMLOCK, "locked memory")),
                    _ => {}
                }
            }
        } else {
            limit = Some(a.clone());
        }
    }
    if show_all {
        let all = [
            ('c', libc::RLIMIT_CORE, "core file size"),
            ('d', libc::RLIMIT_DATA, "data seg size"),
            ('f', libc::RLIMIT_FSIZE, "file size"),
            ('l', libc::RLIMIT_MEMLOCK, "locked memory"),
            ('m', libc::RLIMIT_RSS, "resident set size"),
            ('n', libc::RLIMIT_NOFILE, "open files"),
            ('s', libc::RLIMIT_STACK, "stack size"),
            ('t', libc::RLIMIT_CPU, "cpu time"),
        ];
        for (flag, res, label) in all {
            let mut rl: libc::rlimit = unsafe { std::mem::zeroed() };
            if unsafe { libc::getrlimit(res, &mut rl) } == 0 {
                out(&format!(
                    "{:>16} (-{}) {}\n",
                    label,
                    flag,
                    fmt_limit(rl.rlim_cur)
                ));
            }
        }
        return 0;
    }
    if resources.is_empty() {
        resources.push(('f', libc::RLIMIT_FSIZE, "file size"));
    }
    let mut status = 0;
    for (flag, res, label) in resources {
        let mut rl: libc::rlimit = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrlimit(res, &mut rl) } != 0 {
            status = 1;
            continue;
        }
        match &limit {
            Some(v) => {
                let n: libc::rlim_t = if v == "unlimited" {
                    libc::RLIM_INFINITY
                } else {
                    match v.parse::<u64>() {
                        Ok(x) => x * ulimit_unit(flag),
                        Err(_) => {
                            err(&format!("ulimit: invalid number: {v}\n"));
                            return 1;
                        }
                    }
                };
                if hard || !soft {
                    rl.rlim_max = n;
                }
                if soft || !hard {
                    rl.rlim_cur = n;
                }
                if unsafe { libc::setrlimit(res, &rl) } != 0 {
                    err(&format!(
                        "ulimit: cannot modify limit: {}\n",
                        std::io::Error::last_os_error()
                    ));
                    status = 1;
                }
            }
            None => {
                out(&format!("{}\n", fmt_limit_scaled(rl.rlim_cur, flag)));
            }
        }
        let _ = label;
    }
    status
}

fn ulimit_unit(flag: char) -> u64 {
    match flag {
        'c' | 'f' => 512,
        'd' | 's' | 'm' | 'l' => 1024,
        _ => 1,
    }
}

fn fmt_limit(v: libc::rlim_t) -> String {
    if v == libc::RLIM_INFINITY {
        "unlimited".to_string()
    } else {
        v.to_string()
    }
}

fn fmt_limit_scaled(v: libc::rlim_t, flag: char) -> String {
    if v == libc::RLIM_INFINITY {
        "unlimited".to_string()
    } else {
        (v / ulimit_unit(flag) as libc::rlim_t).to_string()
    }
}

fn builtin_strftime(shell: &mut Shell, mut args: &[String]) -> i32 {
    use std::os::unix::ffi::OsStrExt;

    let mut target = None;
    let mut newline = true;
    let mut reverse = false;
    let mut quiet = false;
    while let Some(option) = args.first().and_then(|s| s.strip_prefix('-')) {
        if option.is_empty() {
            break;
        }
        args = &args[1..];
        if option == "-" {
            break;
        }
        for (index, flag) in option.char_indices() {
            match flag {
                'n' => newline = false,
                'r' => reverse = true,
                'q' => quiet = true,
                's' => {
                    let attached = &option[index + 1..];
                    target = if !attached.is_empty() {
                        Some(attached)
                    } else if let Some((name, rest)) = args.split_first() {
                        args = rest;
                        Some(name.as_str())
                    } else {
                        err("strftime: argument expected: -s\n");
                        return 1;
                    };
                    break;
                }
                _ => {
                    err(&format!("strftime: bad option: -{flag}\n"));
                    return 1;
                }
            }
        }
    }
    let Some((format, operands)) = args.split_first() else {
        err("strftime: format argument required\n");
        return 1;
    };
    if operands.len() > 2 {
        err("strftime: too many arguments\n");
        return 1;
    }
    let base = target.map(|name| {
        crate::exec::split_name_subscript(name)
            .map(|(base, _)| base)
            .unwrap_or(name)
    });
    if let Some(base) = base {
        if !parser::is_ident(base) {
            err(&format!(
                "strftime: not an identifier: {}\n",
                target.unwrap_or(base)
            ));
            return 1;
        }
    }

    // The shell keeps its own environment. libc's timezone routines instead
    // read the process environment, including for reverse conversion.
    extern "C" {
        fn tzset();
    }
    let tz = shell.get_str("TZ");
    let old_tz = std::env::var_os("TZ");
    let tz_bytes = crate::shell::string_to_bytes(&tz);
    // This runs on the shell's only thread, and no shell code is evaluated
    // until the process environment has been restored.
    let changed_tz = !tz_bytes.contains(&0)
        && old_tz.as_deref().map(OsStrExt::as_bytes) != Some(tz_bytes.as_slice())
        && (!tz_bytes.is_empty() || old_tz.is_some());
    if changed_tz {
        if tz_bytes.is_empty() {
            std::env::remove_var("TZ");
        } else {
            std::env::set_var("TZ", std::ffi::OsStr::from_bytes(&tz_bytes));
        }
        unsafe { tzset() };
    }
    let value = strftime_value(format, operands, reverse, quiet);
    if changed_tz {
        if let Some(old_tz) = old_tz {
            std::env::set_var("TZ", old_tz);
        } else {
            std::env::remove_var("TZ");
        }
        unsafe { tzset() };
    }
    let Some(value) = value else {
        return 1;
    };
    if let Some(name) = target {
        if let Err(e) = shell.assign_var(name, VarValue::Scalar(value), false) {
            err(&format!("strftime: {e}\n"));
            return 1;
        }
        if reverse && base == Some(name) {
            if let Some(var) = shell.get_var_mut(name) {
                var.integer = true;
                var.float_fmt = None;
            }
        }
    } else {
        out(&value);
        // zsh's reverse conversion always terminates the output line.
        if reverse || newline {
            out("\n");
        }
    }
    0
}

fn strftime_value(format: &str, args: &[String], reverse: bool, quiet: bool) -> Option<String> {
    if reverse {
        let Some(text) = args.first() else {
            err("strftime: timestring expected\n");
            return None;
        };
        let format = CString::new(crate::shell::string_to_bytes(format)).ok()?;
        let text = CString::new(crate::shell::string_to_bytes(text)).ok()?;
        let mut tm: libc::tm = unsafe { std::mem::zeroed() };
        tm.tm_mday = 1;
        tm.tm_isdst = -1;
        let end = unsafe { libc::strptime(text.as_ptr(), format.as_ptr(), &mut tm) };
        if end.is_null() {
            if !quiet {
                err("strftime: format not matched\n");
            }
            return None;
        }
        if !quiet && unsafe { *end } != 0 {
            err("strftime: warning: input string not completely matched\n");
        }
        return Some(unsafe { libc::mktime(&mut tm) }.to_string());
    }

    let (seconds, nanos) = if let Some(epoch) = args.first() {
        let epoch_text = epoch.trim_start_matches(|c: char| c.is_ascii_whitespace());
        let (digits, negative) = if let Some(digits) = epoch_text.strip_prefix('-') {
            (digits, true)
        } else {
            (epoch_text.strip_prefix('+').unwrap_or(epoch_text), false)
        };
        let Some(seconds) = digits
            .bytes()
            .next()
            .filter(u8::is_ascii_digit)
            .and_then(|_| digits.parse::<u64>().ok())
        else {
            err(&format!("strftime: {epoch}: invalid argument\n"));
            return None;
        };
        let seconds = if negative {
            seconds.wrapping_neg()
        } else {
            seconds
        } as i64;
        let nanos = if let Some(arg) = args.get(1) {
            match arg
                .trim_start_matches(|c: char| c.is_ascii_whitespace())
                .parse::<i64>()
            {
                Ok(nanos @ 0..=999_999_999) => nanos as u32,
                _ => {
                    err(&format!("strftime: {arg}: invalid nanosecond value\n"));
                    return None;
                }
            }
        } else {
            0
        };
        (seconds, nanos)
    } else {
        crate::datetime::now()
    };
    let result = crate::prompt::format_time(format, seconds, nanos);
    if result.is_none() {
        err(&format!(
            "strftime: unable to format time with '{format}'\n"
        ));
    }
    result
}

fn builtin_history(shell: &mut Shell, args: &[String]) -> i32 {
    let n: usize = args
        .iter()
        .filter_map(|a| a.parse::<usize>().ok())
        .next()
        .unwrap_or(shell.history.len());
    let start = shell.history.len().saturating_sub(n);
    for (i, h) in shell.history[start..].iter().enumerate() {
        out(&format!("{:5}  {}\n", start + i + 1, h));
    }
    0
}

fn builtin_getopts(shell: &mut Shell, args: &[String]) -> Flow {
    if args.len() < 2 {
        err("not enough arguments\n");
        return Flow::Normal(1);
    }
    let optstring = &args[0];
    let name = &args[1];
    let params: Vec<String> = if args.len() > 2 {
        args[2..].to_vec()
    } else {
        shell.positional.clone()
    };
    // zsh keeps the position within the current option word across calls,
    // keyed on OPTIND: the saved position is reused only while OPTIND still
    // holds the value the previous call wrote; any other value starts fresh.
    // Values below 1 are clamped to 1 and the variable rewritten.
    let raw_optind: i64 = shell.get_str("OPTIND").parse().unwrap_or(0);
    let seen: Option<i64> = shell
        .get_var("__rsh_optind")
        .and_then(|v| v.value.as_scalar().parse().ok());
    let mut charpos: usize = if seen == Some(raw_optind) {
        shell
            .get_var("__rsh_optpos")
            .and_then(|v| v.value.as_scalar().parse().ok())
            .unwrap_or(1)
    } else {
        1
    };
    let optind: usize = if raw_optind >= 1 {
        raw_optind as usize
    } else {
        shell.set_scalar("OPTIND", "1");
        1
    };
    let mut idx = optind - 1;
    // Write OPTIND plus the saved position state in one step.
    macro_rules! set_pos {
        ($ind:expr, $pos:expr) => {
            shell.set_scalar("OPTIND", $ind.to_string());
            shell.set_scalar("__rsh_optind", $ind.to_string());
            shell.set_scalar("__rsh_optpos", $pos.to_string());
        };
    }
    if idx >= params.len() {
        if let Ok(cur) = shell.get_str("OPTIND").parse::<i64>() {
            set_pos!(cur, 1);
        }
        return Flow::Normal(1);
    }
    let arg = &params[idx];
    if !arg.starts_with('-') || arg == "-" {
        if let Ok(cur) = shell.get_str("OPTIND").parse::<i64>() {
            set_pos!(cur, 1);
        }
        return Flow::Normal(1);
    }
    if arg == "--" {
        set_pos!(idx + 2, 1);
        return Flow::Normal(1);
    }
    let chars: Vec<char> = arg.chars().collect();
    if charpos >= chars.len() {
        idx += 1;
        set_pos!(idx + 1, 1);
        return builtin_getopts(shell, args);
    }
    let c = chars[charpos];
    charpos += 1;
    // Every path below assigns the name variable; a readonly name is fatal
    // (zsh: print, abort the rest of the list, status 0) and is reported
    // before the bad-option/argument-expected messages.
    if shell.get_var(name).map(|v| v.readonly).unwrap_or(false) {
        shell.error(&format!("{name}: read-only variable"));
        // Fatal-class error with status 0 (zsh: print, abort the rest of
        // the list, status 0); script/stdin modes still force a zero final
        // status to 1 via the errflag (P1.12-followup).
        shell.mark_fatal();
        return Flow::Exit(0);
    }
    let silent = optstring.starts_with(':');
    let spec = optstring.trim_start_matches(':');
    let needs_arg = spec
        .find(c)
        .map(|p| spec[p + 1..].starts_with(':'))
        .unwrap_or(false);
    if !spec.contains(c) {
        // Invalid option: zsh reports "-{c}" unless silent, sets OPTARG to
        // the offending character only in silent mode, and defers advancing
        // past this word to the next call.
        if !silent {
            err(&format!("bad option: -{c}\n"));
        }
        shell.set_scalar(name, "?");
        shell.set_scalar("OPTARG", if silent { c.to_string() } else { String::new() });
        set_pos!(idx + 1, charpos);
        return Flow::Normal(0);
    }
    if needs_arg {
        if charpos < chars.len() {
            let val: String = chars[charpos..].iter().collect();
            shell.set_scalar("OPTARG", val);
            idx += 1;
            charpos = 1;
        } else if idx + 1 < params.len() {
            shell.set_scalar("OPTARG", params[idx + 1].clone());
            idx += 2;
            charpos = 1;
        } else {
            // Missing argument: the name becomes ":" when silent, otherwise
            // "?"; OPTARG holds the option character only in silent mode;
            // the advance is deferred.
            if !silent {
                err(&format!("argument expected after -{c} option\n"));
            }
            shell.set_scalar(name, if silent { ":" } else { "?" });
            shell.set_scalar("OPTARG", if silent { c.to_string() } else { String::new() });
            set_pos!(idx + 1, charpos);
            return Flow::Normal(0);
        }
        shell.set_scalar(name, c.to_string());
        set_pos!(idx + 1, charpos);
        return Flow::Normal(0);
    }
    // No-argument option: OPTARG is emptied; when the word is exhausted the
    // advance is deferred (zsh keeps OPTIND until the next call).
    shell.set_scalar("OPTARG", "");
    shell.set_scalar(name, c.to_string());
    set_pos!(idx + 1, charpos);
    Flow::Normal(0)
}

// ---------------- exec ----------------

fn builtin_exec(shell: &mut Shell, args: &[String], redirs: &[Redir]) -> Flow {
    let plan = match shell.resolve_redirs(redirs) {
        Ok(p) => p,
        Err(e) => {
            shell.error(&e);
            return Flow::Normal(1);
        }
    };
    if args.is_empty() {
        match shell.apply_redirs_plan(&plan) {
            Ok(g) => {
                g.disarm();
                Flow::Normal(0)
            }
            Err(e) => {
                shell.error(&e);
                Flow::Normal(1)
            }
        }
    } else {
        // Redirections stay in place for the exec'd program.
        match shell.apply_redirs_plan(&plan) {
            Ok(g) => g.disarm(),
            Err(e) => {
                shell.error(&e);
                return Flow::Normal(1);
            }
        }
        let name = &args[0];
        let path = match shell.find_command(name) {
            Some(p) => p,
            None => {
                eprintln!("rsh: command not found: {name}");
                // A failed `exec` is a special-builtin failure: the shell
                // exits even interactively (zsh-verified), so flag `exiting`
                // for the REPL (roadmap P1.17).
                shell.exiting = true;
                return Flow::Exit(127);
            }
        };
        let env = shell.build_env().to_vec();
        proc::execve(&crate::shell::os_to_string(path.as_os_str()), args, &env);
    }
}

/// Temporarily disable terminal echo for `read -s`.
struct EchoGuard {
    fd: i32,
    orig: libc::termios,
}

impl EchoGuard {
    fn disable(fd: i32) -> Option<EchoGuard> {
        unsafe {
            let mut orig: libc::termios = std::mem::zeroed();
            if libc::tcgetattr(fd, &mut orig) != 0 {
                return None;
            }
            let mut raw = orig;
            raw.c_lflag &= !libc::ECHO;
            libc::tcsetattr(fd, libc::TCSANOW, &raw);
            Some(EchoGuard { fd, orig })
        }
    }
}

impl Drop for EchoGuard {
    fn drop(&mut self) {
        unsafe {
            libc::tcsetattr(self.fd, libc::TCSANOW, &self.orig);
        }
    }
}
