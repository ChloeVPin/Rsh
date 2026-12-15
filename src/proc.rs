//! Low-level process control: fork/exec/wait, pipes, and redirections.

use crate::ast::RedirOp;
use std::ffi::CString;
use std::io::Write;

pub fn flush_stdout() {
    let _ = std::io::stdout().flush();
}

pub fn fork() -> Result<i32, String> {
    flush_stdout();
    let pid = unsafe { libc::fork() };
    if pid < 0 {
        Err("fork failed".into())
    } else {
        Ok(pid)
    }
}

pub fn pipe() -> Result<(i32, i32), String> {
    let mut fds = [0i32; 2];
    let r = unsafe { libc::pipe(fds.as_mut_ptr()) };
    if r < 0 {
        Err("pipe failed".into())
    } else {
        Ok((fds[0], fds[1]))
    }
}

pub fn dup2(old: i32, new: i32) -> Result<(), String> {
    if old == new {
        return Ok(());
    }
    let r = unsafe { libc::dup2(old, new) };
    if r < 0 {
        Err(format!(
            "dup2({old},{new}): {}",
            std::io::Error::last_os_error()
        ))
    } else {
        Ok(())
    }
}

pub fn close(fd: i32) {
    if fd >= 0 {
        unsafe {
            libc::close(fd);
        }
    }
}

/// Wait for one pid; returns shell-style status.
pub fn wait_pid(pid: i32) -> i32 {
    let mut status: i32 = 0;
    loop {
        let r = unsafe { libc::waitpid(pid, &mut status, 0) };
        if r < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return 127;
        }
        return decode_status(status);
    }
}

pub fn wait_pid_nohang_stopped(pid: i32) -> Option<(bool, i32)> {
    let mut status: i32 = 0;
    let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG | libc::WUNTRACED) };
    if r == pid {
        let stopped = libc::WIFSTOPPED(status);
        Some((stopped, decode_status(status)))
    } else {
        None
    }
}

/// Wait for one pid; returns shell-style status and whether it stopped.
pub fn wait_pid_untraced(pid: i32) -> (i32, bool) {
    let mut status: i32 = 0;
    loop {
        let r = unsafe { libc::waitpid(pid, &mut status, libc::WUNTRACED) };
        if r < 0 {
            if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            return (127, false);
        }
        return (decode_status(status), libc::WIFSTOPPED(status));
    }
}

pub fn decode_status(status: i32) -> i32 {
    if libc::WIFEXITED(status) {
        libc::WEXITSTATUS(status)
    } else if libc::WIFSIGNALED(status) {
        128 + libc::WTERMSIG(status)
    } else if libc::WIFSTOPPED(status) {
        128 + libc::WSTOPSIG(status)
    } else {
        1
    }
}

pub fn exit_now(status: i32) -> ! {
    flush_stdout();
    unsafe { libc::_exit(status) }
}

/// Execute an external program; only returns on failure.
pub fn execve(path: &str, argv: &[String], envp: &[CString]) -> ! {
    let cpath = match CString::new(crate::shell::string_to_bytes(path)) {
        Ok(c) => c,
        Err(_) => exit_now(127),
    };
    let cargs: Vec<CString> = argv
        .iter()
        .map(|a| CString::new(crate::shell::string_to_bytes(a)).unwrap_or_default())
        .collect();
    let mut ptrs: Vec<*const libc::c_char> = cargs.iter().map(|c| c.as_ptr()).collect();
    ptrs.push(std::ptr::null());
    let mut envptrs: Vec<*const libc::c_char> = envp.iter().map(|c| c.as_ptr()).collect();
    envptrs.push(std::ptr::null());
    unsafe {
        libc::execve(cpath.as_ptr(), ptrs.as_ptr(), envptrs.as_ptr());
    }
    let err = std::io::Error::last_os_error();
    let msg = format!("rsh: {}: {}\n", path, err);
    unsafe {
        libc::write(2, msg.as_ptr() as *const libc::c_void, msg.len());
    }
    exit_now(if err.raw_os_error() == Some(libc::ENOENT) {
        127
    } else {
        126
    })
}

// ---------------- Redirections ----------------

#[derive(Debug, Clone)]
pub enum ResolvedTarget {
    File(String),
    Dup(i32),
    Close,
    /// Here-doc / here-string contents.
    Body(Vec<u8>),
    /// No operation (used by `>&p-`).
    Noop,
}

#[derive(Debug, Clone)]
pub struct ResolvedRedir {
    pub fd: Option<i32>,
    pub fd_var: Option<String>,
    pub op: RedirOp,
    pub target: ResolvedTarget,
    pub no_clobber: bool,
}

pub struct RedirGuard {
    saved: Vec<(i32, i32)>,
    assigned: Vec<(String, i32)>,
    armed: bool,
}

impl RedirGuard {
    /// `{fd}` assignments made while applying these redirections.
    pub fn assigned(&self) -> &[(String, i32)] {
        &self.assigned
    }

    pub fn disarm(mut self) {
        self.armed = false;
        for (_, s) in self.saved.drain(..) {
            if s >= 0 {
                close(s);
            }
        }
    }
}

impl Drop for RedirGuard {
    fn drop(&mut self) {
        if !self.armed {
            return;
        }
        for (orig, saved) in self.saved.iter().rev() {
            if *saved >= 0 {
                unsafe {
                    libc::dup2(*saved, *orig);
                    libc::close(*saved);
                }
            } else {
                unsafe {
                    libc::close(*orig);
                }
            }
        }
    }
}

fn save_fd(fd: i32, saved: &mut Vec<(i32, i32)>) {
    let copy = unsafe { libc::fcntl(fd, libc::F_DUPFD_CLOEXEC, 10) };
    saved.push((fd, copy));
}

fn open_file(path: &str, flags: i32) -> Result<i32, String> {
    let c = CString::new(crate::shell::string_to_bytes(path))
        .map_err(|_| format!("invalid path: {path}"))?;
    let fd = unsafe { libc::open(c.as_ptr(), flags, 0o666) };
    if fd < 0 {
        Err(format!("{}: {}", path, std::io::Error::last_os_error()))
    } else {
        Ok(fd)
    }
}

/// Open for writing without clobbering existing regular files, but allow
/// special files (e.g. /dev/null).
fn open_noclobber(path: &str) -> Result<i32, String> {
    match open_file(path, libc::O_WRONLY | libc::O_CREAT | libc::O_EXCL) {
        Ok(fd) => Ok(fd),
        Err(_) => {
            let special = std::fs::metadata(path)
                .map(|m| !m.is_file())
                .unwrap_or(false);
            if special {
                open_file(path, libc::O_WRONLY | libc::O_CREAT)
            } else {
                Err(format!("{path}: file exists"))
            }
        }
    }
}

fn body_to_fd(body: &[u8]) -> Result<i32, String> {
    // Use a pipe for small bodies (fits in the kernel buffer), a temp file
    // otherwise so we never block before the reader exists.
    if body.len() <= 32768 {
        let (r, w) = pipe()?;
        let mut off = 0;
        while off < body.len() {
            let n = unsafe {
                libc::write(
                    w,
                    body[off..].as_ptr() as *const libc::c_void,
                    body.len() - off,
                )
            };
            if n <= 0 {
                close(r);
                close(w);
                return Err("here-doc write failed".into());
            }
            off += n as usize;
        }
        close(w);
        return Ok(r);
    }
    let dir = std::env::temp_dir();
    let path = dir.join(format!(
        "rsh-heredoc-{}-{}",
        std::process::id(),
        unique_id()
    ));
    {
        let mut f = std::fs::File::create(&path).map_err(|e| e.to_string())?;
        f.write_all(body).map_err(|e| e.to_string())?;
    }
    let c = CString::new(path.to_string_lossy().as_bytes()).map_err(|e| e.to_string())?;
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY) };
    let _ = std::fs::remove_file(&path);
    if fd < 0 {
        return Err("here-doc temp file failed".into());
    }
    Ok(fd)
}

fn unique_id() -> u64 {
    use std::sync::atomic::{AtomicU64, Ordering};
    static N: AtomicU64 = AtomicU64::new(0);
    let t = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.subsec_nanos() as u64)
        .unwrap_or(0);
    t ^ (N.fetch_add(1, Ordering::Relaxed) << 32)
}

/// Apply redirections, returning a guard that restores the original fds when
/// dropped (used for builtins running in the shell process).
pub fn apply_redirs(redirs: &[ResolvedRedir]) -> Result<RedirGuard, String> {
    let mut guard = RedirGuard {
        saved: Vec::new(),
        assigned: Vec::new(),
        armed: true,
    };
    if let Err(e) = apply_redirs_inner(redirs, &mut guard.saved, &mut guard.assigned) {
        drop(guard);
        return Err(e);
    }
    Ok(guard)
}

/// Apply redirections in a forked child (no restore).
pub fn apply_redirs_child(redirs: &[ResolvedRedir]) {
    let mut saved = Vec::new();
    let mut assigned = Vec::new();
    if let Err(e) = apply_redirs_inner(redirs, &mut saved, &mut assigned) {
        let msg = format!("rsh: {}\n", e);
        unsafe {
            libc::write(2, msg.as_ptr() as *const libc::c_void, msg.len());
        }
        exit_now(1);
    }
    for (_, s) in saved {
        if s >= 0 {
            close(s);
        }
    }
}

fn apply_redirs_inner(
    redirs: &[ResolvedRedir],
    saved: &mut Vec<(i32, i32)>,
    assigned: &mut Vec<(String, i32)>,
) -> Result<(), String> {
    // Move `f` onto `target`, closing `f` unless it already is `target`.
    fn install(f: i32, target: i32, saved: &mut Vec<(i32, i32)>) -> Result<(), String> {
        save_fd(target, saved);
        if f != target {
            dup2(f, target)?;
            close(f);
        }
        Ok(())
    }
    for r in redirs {
        if matches!(r.target, ResolvedTarget::Noop) {
            continue;
        }
        if let Some(name) = &r.fd_var {
            let (src, owned) = match &r.target {
                ResolvedTarget::File(p) => {
                    let flags = match r.op {
                        RedirOp::Read => libc::O_RDONLY,
                        RedirOp::Write | RedirOp::Clobber => {
                            libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC
                        }
                        RedirOp::Append => libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND,
                        RedirOp::ReadWrite => libc::O_RDWR | libc::O_CREAT,
                        _ => libc::O_RDONLY,
                    };
                    (open_file(p, flags)?, true)
                }
                ResolvedTarget::Dup(n) => (*n, false),
                ResolvedTarget::Close => {
                    assigned.push((name.clone(), -1));
                    continue;
                }
                ResolvedTarget::Body(body) => (body_to_fd(body)?, true),
                ResolvedTarget::Noop => continue,
            };
            let newfd = unsafe { libc::fcntl(src, libc::F_DUPFD_CLOEXEC, 10) };
            if owned {
                close(src);
            }
            if newfd < 0 {
                return Err(format!(
                    "cannot allocate fd: {}",
                    std::io::Error::last_os_error()
                ));
            }
            assigned.push((name.clone(), newfd));
            continue;
        }
        match r.op {
            RedirOp::Read => {
                let fd = r.fd.unwrap_or(0);
                let f = match &r.target {
                    ResolvedTarget::File(p) => open_file(p, libc::O_RDONLY)?,
                    _ => return Err("bad read redirection".into()),
                };
                install(f, fd, saved)?;
            }
            RedirOp::Write | RedirOp::Clobber => {
                let fd = r.fd.unwrap_or(1);
                let f = match &r.target {
                    ResolvedTarget::File(p) => {
                        if r.no_clobber && r.op == RedirOp::Write {
                            open_noclobber(p)?
                        } else {
                            open_file(p, libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC)?
                        }
                    }
                    _ => return Err("bad write redirection".into()),
                };
                install(f, fd, saved)?;
            }
            RedirOp::Append => {
                let fd = r.fd.unwrap_or(1);
                let f = match &r.target {
                    ResolvedTarget::File(p) => {
                        open_file(p, libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND)?
                    }
                    _ => return Err("bad append redirection".into()),
                };
                install(f, fd, saved)?;
            }
            RedirOp::ReadWrite => {
                let fd = r.fd.unwrap_or(0);
                let f = match &r.target {
                    ResolvedTarget::File(p) => open_file(p, libc::O_RDWR | libc::O_CREAT)?,
                    _ => return Err("bad read-write redirection".into()),
                };
                install(f, fd, saved)?;
            }
            RedirOp::DupIn | RedirOp::DupOut => {
                let default = if r.op == RedirOp::DupIn { 0 } else { 1 };
                let fd = r.fd.unwrap_or(default);
                match &r.target {
                    ResolvedTarget::Dup(other) => {
                        save_fd(fd, saved);
                        dup2(*other, fd)?;
                    }
                    ResolvedTarget::Close => {
                        save_fd(fd, saved);
                        close(fd);
                    }
                    ResolvedTarget::File(p) => {
                        // zsh: `>& file` redirects both stdout and stderr
                        // when no fd was given; otherwise treat as a file on
                        // that fd.
                        let f = open_file(p, libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC)?;
                        if r.fd.is_none() {
                            save_fd(1, saved);
                            save_fd(2, saved);
                            if f != 1 {
                                dup2(f, 1)?;
                            }
                            if f != 2 {
                                dup2(f, 2)?;
                            }
                            if f != 1 && f != 2 {
                                close(f);
                            }
                        } else {
                            install(f, fd, saved)?;
                        }
                    }
                    ResolvedTarget::Body(_) => return Err("bad dup redirection".into()),
                    ResolvedTarget::Noop => {}
                }
            }
            RedirOp::Both | RedirOp::BothAppend => {
                let p = match &r.target {
                    ResolvedTarget::File(p) => p,
                    _ => return Err("bad &> redirection".into()),
                };
                let flags = if r.op == RedirOp::BothAppend {
                    libc::O_WRONLY | libc::O_CREAT | libc::O_APPEND
                } else {
                    libc::O_WRONLY | libc::O_CREAT | libc::O_TRUNC
                };
                let f = open_file(p, flags)?;
                save_fd(1, saved);
                save_fd(2, saved);
                if f != 1 {
                    dup2(f, 1)?;
                }
                if f != 2 {
                    dup2(f, 2)?;
                }
                if f != 1 && f != 2 {
                    close(f);
                }
            }
            RedirOp::HereDoc | RedirOp::HereDocStrip | RedirOp::HereString => {
                let fd = r.fd.unwrap_or(0);
                let body = match &r.target {
                    ResolvedTarget::Body(b) => b,
                    ResolvedTarget::File(p) => p.as_bytes(),
                    _ => return Err("bad here-doc redirection".into()),
                };
                let f = body_to_fd(body)?;
                install(f, fd, saved)?;
            }
        }
    }
    Ok(())
}

/// Restore default signal dispositions in a forked child before exec.
pub fn reset_child_signals() {
    crate::exec::clear_pending_signal();
    unsafe {
        for sig in [
            libc::SIGINT,
            libc::SIGQUIT,
            libc::SIGTSTP,
            libc::SIGTTIN,
            libc::SIGTTOU,
            libc::SIGCHLD,
            libc::SIGPIPE,
            libc::SIGTERM,
            libc::SIGHUP,
            libc::SIGALRM,
            libc::SIGUSR1,
            libc::SIGUSR2,
        ] {
            libc::signal(sig, libc::SIG_DFL);
        }
    }
}
