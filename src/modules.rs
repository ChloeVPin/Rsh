//! Builtins from commonly used zsh modules:
//! `zsh/zutil` (zparseopts), `zsh/stat` (stat), `zsh/system` (sysread/syswrite).

use crate::shell::{Shell, VarValue};
use std::ffi::CString;

fn write_all_fd(fd: i32, mut data: &[u8]) -> usize {
    let total = data.len();
    while !data.is_empty() {
        let n = unsafe { libc::write(fd, data.as_ptr() as *const libc::c_void, data.len()) };
        if n <= 0 {
            if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
                continue;
            }
            break;
        }
        data = &data[n as usize..];
    }
    total - data.len()
}

struct ZSpec {
    name: String,
    array: Option<String>,
    append: bool,
    colons: u8,
    same: bool,
}

impl Shell {
    // ---------------- zparseopts ----------------

    pub fn builtin_zparseopts(&mut self, args: &[String]) -> i32 {
        let mut delete = false;
        let mut keep_going = false;
        let mut no_modify = false;
        let mut preserve = false;
        let mut default_array: Option<String> = None;
        let mut assoc: Option<String> = None;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-D" => delete = true,
                "-E" => keep_going = true,
                "-F" => {
                    keep_going = true;
                    no_modify = true;
                }
                "-K" => preserve = true,
                "-M" => {}
                "-a" => {
                    i += 1;
                    default_array = args.get(i).cloned();
                }
                "-A" => {
                    i += 1;
                    assoc = args.get(i).cloned();
                }
                "-" => {
                    i += 1;
                    break;
                }
                _ => break,
            }
            i += 1;
        }
        let mut specs: Vec<ZSpec> = Vec::new();
        for a in &args[i..] {
            let (core, arr) = match a.rfind('=') {
                Some(eq) if eq + 1 < a.len() => (&a[..eq], Some(a[eq + 1..].to_string())),
                _ => (a.as_str(), None),
            };
            let mut t = core;
            let mut same = false;
            let mut colons = 0u8;
            if let Some(x) = t.strip_suffix(":-") {
                t = x;
                colons = 1;
                same = true;
            } else {
                while let Some(x) = t.strip_suffix(':') {
                    t = x;
                    colons += 1;
                }
            }
            let mut append = false;
            if let Some(x) = t.strip_suffix('+') {
                t = x;
                append = true;
            }
            if t.is_empty() {
                return 1;
            }
            specs.push(ZSpec {
                name: t.to_string(),
                array: arr,
                append,
                colons,
                same,
            });
        }
        if !preserve {
            if let Some(a) = &default_array {
                self.unset_var(a);
            }
            if let Some(a) = &assoc {
                self.unset_var(a);
            }
            for sp in &specs {
                if let Some(a) = &sp.array {
                    self.unset_var(a);
                }
            }
        }
        let params = self.positional.clone();
        let mut consumed = vec![false; params.len()];
        let mut idx = 0;
        while idx < params.len() {
            let arg = params[idx].clone();
            if arg == "--" || arg == "-" {
                break;
            }
            if !arg.starts_with('-') {
                if !keep_going {
                    break;
                }
                idx += 1;
                continue;
            }
            let mut records: Vec<(String, Option<String>, usize)> = Vec::new();
            let mut used: Vec<usize> = vec![idx];
            let mut pos = 1;
            let mut parsed_all = true;
            while pos < arg.len() {
                let (sname, is_long) = if arg.as_bytes()[1] == b'-' {
                    let rest = &arg[1..];
                    let name = match rest.find('=') {
                        Some(e) => &rest[..e],
                        None => rest,
                    };
                    (name.to_string(), true)
                } else {
                    (arg[pos..].chars().next().unwrap().to_string(), false)
                };
                let sp_idx = match specs.iter().position(|s| s.name == sname) {
                    Some(k) => k,
                    None => {
                        parsed_all = false;
                        break;
                    }
                };
                let sp = &specs[sp_idx];
                let mut value: Option<String> = None;
                if sp.colons > 0 {
                    let attached: Option<String> = if is_long {
                        arg.find('=').map(|e| arg[e + 1..].to_string())
                    } else {
                        let after = pos + sname.len();
                        if after < arg.len() {
                            Some(arg[after..].to_string())
                        } else {
                            None
                        }
                    };
                    if let Some(v) = attached {
                        value = Some(v);
                        pos = arg.len();
                    } else if idx + 1 < params.len()
                        && (sp.colons == 1 || !params[idx + 1].starts_with('-'))
                    {
                        value = Some(params[idx + 1].clone());
                        used.push(idx + 1);
                        pos = arg.len();
                    } else if sp.colons == 1 {
                        value = Some(String::new());
                        pos = arg.len();
                    } else {
                        pos = arg.len();
                    }
                } else if is_long {
                    pos = arg.len();
                } else {
                    pos += sname.len();
                }
                records.push((format!("-{sname}"), value, sp_idx));
            }
            if !parsed_all {
                break;
            }
            for (optname, value, sp_idx) in records {
                let sp = &specs[sp_idx];
                if let Some(a) = &assoc {
                    let val = value.clone().unwrap_or_default();
                    let mut m = match self.get_var(a).map(|v| v.value.clone()) {
                        Some(VarValue::Assoc(m)) => m,
                        _ => Vec::new(),
                    };
                    if let Some(e) = m.iter_mut().find(|(k, _)| *k == optname) {
                        e.1 = val;
                    } else {
                        m.push((optname, val));
                    }
                    self.set_var(a, VarValue::Assoc(m));
                } else {
                    let target = sp.array.clone().or_else(|| default_array.clone());
                    if let Some(t) = target {
                        let mut cur = match self.get_var(&t).map(|v| v.value.clone()) {
                            Some(VarValue::Array(a)) => a,
                            Some(VarValue::Scalar(s)) if !s.is_empty() => vec![s],
                            _ => Vec::new(),
                        };
                        let same = sp.same || sp.colons == 2;
                        if !sp.append {
                            // zsh keeps only the last occurrence without `+`.
                            let mut j = 0;
                            while j < cur.len() {
                                if cur[j] == optname {
                                    let had_value =
                                        j + 1 < cur.len() && !cur[j + 1].starts_with('-');
                                    cur.remove(j);
                                    if had_value {
                                        cur.remove(j);
                                    }
                                } else {
                                    j += 1;
                                }
                            }
                        }
                        if same && value.is_some() {
                            cur.push(format!("{}{}", optname, value.unwrap()));
                        } else {
                            cur.push(optname);
                            if let Some(v) = value {
                                cur.push(v);
                            }
                        }
                        self.set_var(&t, VarValue::Array(cur));
                    }
                }
            }
            let next = used.iter().max().copied().unwrap_or(idx) + 1;
            for u in used {
                consumed[u] = true;
            }
            idx = next;
        }
        if delete && !no_modify {
            let mut remaining = Vec::new();
            for (i, a) in params.into_iter().enumerate() {
                if !consumed[i] {
                    remaining.push(a);
                }
            }
            self.positional = remaining;
        }
        0
    }

    // ---------------- stat / zstat ----------------

    pub fn builtin_stat(&mut self, args: &[String]) -> i32 {
        use std::os::unix::fs::MetadataExt;
        let mut follow = false;
        let mut string_mode = false;
        let mut array: Option<String> = None;
        let mut hash: Option<String> = None;
        let mut fd: Option<i32> = None;
        let mut element: Option<String> = None;
        let mut files: Vec<String> = Vec::new();
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            if let Some(el) = a.strip_prefix('+') {
                element = Some(el.to_string());
                i += 1;
                continue;
            }
            if a.starts_with('-') && a.len() > 1 {
                let chars: Vec<char> = a[1..].chars().collect();
                let mut k = 0;
                while k < chars.len() {
                    match chars[k] {
                        'L' => follow = true,
                        's' => string_mode = true,
                        'A' => {
                            i += 1;
                            array = args.get(i).cloned();
                        }
                        'H' => {
                            i += 1;
                            hash = args.get(i).cloned();
                        }
                        'f' => {
                            i += 1;
                            fd = args.get(i).and_then(|s| s.parse().ok());
                        }
                        'F' => {
                            i += 1;
                        }
                        _ => {}
                    }
                    k += 1;
                }
            } else {
                files.push(a.clone());
            }
            i += 1;
        }
        if let Some(f) = fd {
            let mut st: libc::stat = unsafe { std::mem::zeroed() };
            if unsafe { libc::fstat(f, &mut st) } != 0 {
                crate::builtins::err(&format!(
                    "stat: {}: {}\n",
                    f,
                    std::io::Error::last_os_error()
                ));
                return 1;
            }
            let els = stat_elements_raw(&st, "", string_mode);
            return self.emit_stat(
                &els,
                element.as_deref(),
                array.as_deref(),
                hash.as_deref(),
                "",
            );
        }
        if files.is_empty() {
            crate::builtins::err("stat: file argument expected\n");
            return 1;
        }
        let mut status = 0;
        for f in files {
            let md = if follow {
                std::fs::metadata(&f)
            } else {
                std::fs::symlink_metadata(&f)
            };
            let md = match md {
                Ok(m) => m,
                Err(e) => {
                    crate::builtins::err(&format!("stat: {f}: {e}\n"));
                    status = 1;
                    continue;
                }
            };
            let mut els: Vec<(String, String)> = vec![
                ("device".into(), md.dev().to_string()),
                ("inode".into(), md.ino().to_string()),
                (
                    "mode".into(),
                    if string_mode {
                        mode_string(md.mode())
                    } else {
                        md.mode().to_string()
                    },
                ),
                ("nlink".into(), md.nlink().to_string()),
                (
                    "uid".into(),
                    if string_mode {
                        user_name_for(md.uid())
                    } else {
                        md.uid().to_string()
                    },
                ),
                (
                    "gid".into(),
                    if string_mode {
                        group_name_for(md.gid())
                    } else {
                        md.gid().to_string()
                    },
                ),
                ("rdev".into(), md.rdev().to_string()),
                ("size".into(), md.size().to_string()),
                ("atime".into(), md.atime().to_string()),
                ("mtime".into(), md.mtime().to_string()),
                ("ctime".into(), md.ctime().to_string()),
                ("blksize".into(), md.blksize().to_string()),
                ("blocks".into(), md.blocks().to_string()),
                (
                    "link".into(),
                    std::fs::read_link(&f)
                        .map(|p| p.to_string_lossy().into_owned())
                        .unwrap_or_default(),
                ),
            ];
            if !follow {
                // zsh's default is to stat the link itself for 'link' but
                // sizes come from lstat, which we already used.
                let _ = &mut els;
            }
            if element.is_none() && array.is_none() && hash.is_none() {
                crate::builtins::out(&format!("{f}:\n"));
                for (name, val) in &els {
                    let shown = if matches!(name.as_str(), "atime" | "mtime" | "ctime") {
                        format_time(val)
                    } else {
                        val.clone()
                    };
                    crate::builtins::out(&format!("{:<7} {}\n", name, shown));
                }
            } else {
                let st = self.emit_stat(
                    &els,
                    element.as_deref(),
                    array.as_deref(),
                    hash.as_deref(),
                    &f,
                );
                if st != 0 {
                    status = st;
                }
            }
        }
        status
    }

    fn emit_stat(
        &mut self,
        els: &[(String, String)],
        element: Option<&str>,
        array: Option<&str>,
        hash: Option<&str>,
        _file: &str,
    ) -> i32 {
        if let Some(el) = element {
            match els.iter().find(|(n, _)| n == el) {
                Some((_, v)) => {
                    crate::builtins::out(&format!("{v}\n"));
                    0
                }
                None => 1,
            }
        } else if let Some(h) = hash {
            self.set_var(
                h,
                VarValue::Assoc(els.iter().map(|(n, v)| (n.clone(), v.clone())).collect()),
            );
            0
        } else if let Some(a) = array {
            self.set_array(a, els.iter().map(|(_, v)| v.clone()).collect());
            0
        } else {
            0
        }
    }

    // ---------------- sched ----------------

    pub fn builtin_sched(&mut self, args: &[String]) -> i32 {
        if args.is_empty() || args[0] == "-" || args[0] == "-l" {
            for (t, cmd) in &self.scheduled {
                crate::builtins::out(&format!(
                    "{} {}\n",
                    crate::prompt::strftime_at("%H:%M", *t),
                    cmd
                ));
            }
            return 0;
        }
        if args[0] == "-r" {
            if let Some(idx) = args.get(1).and_then(|s| s.parse::<usize>().ok()) {
                if idx >= 1 && idx <= self.scheduled.len() {
                    self.scheduled.remove(idx - 1);
                }
            } else {
                self.scheduled.clear();
            }
            return 0;
        }
        if args[0] == "-t" {
            return 1;
        }
        let when = match schedule_time(&args[0]) {
            Some(t) => t,
            None => {
                crate::builtins::err(&format!("sched: bad time format: {}\n", args[0]));
                return 1;
            }
        };
        let cmd = args[1..].join(" ");
        if cmd.is_empty() {
            crate::builtins::err("sched: command argument required\n");
            return 1;
        }
        self.scheduled.push((when, cmd));
        self.scheduled.sort_by_key(|(t, _)| *t);
        0
    }

    /// Run any scheduled commands whose time has come (interactive loop).
    pub fn run_scheduled(&mut self) {
        if self.scheduled.is_empty() {
            return;
        }
        let now = epoch_seconds();
        while let Some(i) = self.scheduled.iter().position(|(t, _)| *t <= now) {
            let (_, cmd) = self.scheduled.remove(i);
            let _ = self.run_string(&cmd);
        }
    }

    // ---------------- zsh/net/tcp ----------------

    pub fn builtin_ztcp(&mut self, args: &[String]) -> i32 {
        if args.is_empty() {
            self.list_tcp(false);
            return 0;
        }
        match args[0].as_str() {
            "-L" => {
                self.list_tcp(true);
                0
            }
            "-c" | "-cf" => {
                let fds: Vec<i32> = args[1..]
                    .iter()
                    .filter(|a| !a.starts_with('-'))
                    .filter_map(|a| a.parse::<i32>().ok())
                    .collect();
                if fds.is_empty() {
                    let all: Vec<i32> = self.tcp_sessions.iter().map(|s| s.fd).collect();
                    for fd in all {
                        self.close_tcp(fd);
                    }
                } else {
                    for fd in fds {
                        self.close_tcp(fd);
                    }
                }
                0
            }
            "-l" => {
                let mut target: Option<i32> = None;
                let mut port: u16 = 0;
                let mut i = 1;
                while i < args.len() {
                    match args[i].as_str() {
                        "-d" => {
                            i += 1;
                            target = args.get(i).and_then(|x| x.parse().ok());
                        }
                        "-v" => {}
                        other => {
                            if let Ok(p) = other.parse::<u16>() {
                                port = p;
                            }
                        }
                    }
                    i += 1;
                }
                let fd = match open_listener(port) {
                    Ok(fd) => fd,
                    Err(e) => {
                        crate::builtins::err(&format!("ztcp: {e}\n"));
                        return 1;
                    }
                };
                let fd = self.install_tcp_fd(fd, target);
                let mut local = String::from("0.0.0.0");
                let mut lport = port;
                let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
                let mut len = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
                unsafe {
                    if libc::getsockname(
                        fd,
                        &mut storage as *mut _ as *mut libc::sockaddr,
                        &mut len,
                    ) == 0
                    {
                        let (h, p) = sockaddr_parts(&storage);
                        local = h;
                        lport = p;
                    }
                }
                self.set_scalar("REPLY", fd.to_string());
                self.tcp_sessions.push(crate::shell::TcpSession {
                    fd,
                    kind: 'L',
                    local_host: local,
                    local_port: lport,
                    remote_host: "0.0.0.0".into(),
                    remote_port: 0,
                });
                0
            }
            "-a" => {
                let mut target: Option<i32> = None;
                let mut test = false;
                let mut lfd: i32 = -1;
                let mut i = 1;
                while i < args.len() {
                    match args[i].as_str() {
                        "-d" => {
                            i += 1;
                            target = args.get(i).and_then(|x| x.parse().ok());
                        }
                        "-t" => test = true,
                        "-v" => {}
                        other => {
                            if let Ok(fd) = other.parse::<i32>() {
                                lfd = fd;
                            }
                        }
                    }
                    i += 1;
                }
                if lfd < 0 {
                    crate::builtins::err("ztcp: listen fd required\n");
                    return 1;
                }
                if test {
                    let mut pfd = libc::pollfd {
                        fd: lfd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    if unsafe { libc::poll(&mut pfd, 1, 0) } <= 0 {
                        return 1;
                    }
                }
                let mut storage: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
                let mut len = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
                let newfd = unsafe {
                    libc::accept(lfd, &mut storage as *mut _ as *mut libc::sockaddr, &mut len)
                };
                if newfd < 0 {
                    crate::builtins::err(&format!(
                        "ztcp: accept: {}\n",
                        std::io::Error::last_os_error()
                    ));
                    return 1;
                }
                let fd = self.install_tcp_fd(newfd, target);
                let (rh, rp) = sockaddr_parts(&storage);
                let mut lh = String::from("0.0.0.0");
                let mut lp = 0u16;
                let mut ls: libc::sockaddr_storage = unsafe { std::mem::zeroed() };
                let mut llen = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
                unsafe {
                    if libc::getsockname(fd, &mut ls as *mut _ as *mut libc::sockaddr, &mut llen)
                        == 0
                    {
                        let (h, p) = sockaddr_parts(&ls);
                        lh = h;
                        lp = p;
                    }
                }
                self.set_scalar("REPLY", fd.to_string());
                self.tcp_sessions.push(crate::shell::TcpSession {
                    fd,
                    kind: 'I',
                    local_host: lh,
                    local_port: lp,
                    remote_host: rh,
                    remote_port: rp,
                });
                0
            }
            _ => {
                // Outbound: ztcp [-v] [-d fd] host [port]
                let mut target: Option<i32> = None;
                let mut rest: Vec<String> = Vec::new();
                let mut i = 0;
                while i < args.len() {
                    match args[i].as_str() {
                        "-d" => {
                            i += 1;
                            target = args.get(i).and_then(|x| x.parse().ok());
                        }
                        "-v" => {}
                        other => rest.push(other.to_string()),
                    }
                    i += 1;
                }
                if rest.is_empty() {
                    return 1;
                }
                let host = rest[0].clone();
                let port = rest.get(1).cloned().unwrap_or_else(|| "23".into());
                let (fd, rh, rp) = match connect_tcp(&host, &port) {
                    Ok(x) => x,
                    Err(e) => {
                        crate::builtins::err(&format!("ztcp: {e}\n"));
                        return 1;
                    }
                };
                let fd = self.install_tcp_fd(fd, target);
                self.set_scalar("REPLY", fd.to_string());
                self.tcp_sessions.push(crate::shell::TcpSession {
                    fd,
                    kind: 'O',
                    local_host: "0.0.0.0".into(),
                    local_port: 0,
                    remote_host: rh,
                    remote_port: rp,
                });
                0
            }
        }
    }

    fn install_tcp_fd(&mut self, fd: i32, target: Option<i32>) -> i32 {
        match target {
            Some(t) if t >= 0 && t != fd => {
                unsafe {
                    libc::dup2(fd, t);
                    libc::close(fd);
                }
                t
            }
            _ => fd,
        }
    }

    fn close_tcp(&mut self, fd: i32) {
        unsafe {
            libc::close(fd);
        }
        self.tcp_sessions.retain(|s| s.fd != fd);
    }

    fn list_tcp(&self, parseable: bool) {
        for s in &self.tcp_sessions {
            if parseable {
                crate::builtins::out(&format!(
                    "{} {} {} {} {} {}\n",
                    s.fd, s.kind, s.local_host, s.local_port, s.remote_host, s.remote_port
                ));
            } else {
                crate::builtins::out(&format!(
                    "{} {} {} {} {} {}\n",
                    s.fd, s.kind, s.local_host, s.local_port, s.remote_host, s.remote_port
                ));
            }
        }
    }

    // ---------------- zsh/net/socket ----------------

    pub fn builtin_zsocket(&mut self, args: &[String]) -> i32 {
        if args.is_empty() {
            return 1;
        }
        match args[0].as_str() {
            "-l" => {
                let mut target: Option<i32> = None;
                let mut path = String::new();
                let mut i = 1;
                while i < args.len() {
                    match args[i].as_str() {
                        "-d" => {
                            i += 1;
                            target = args.get(i).and_then(|x| x.parse().ok());
                        }
                        "-v" => {}
                        other => path = other.to_string(),
                    }
                    i += 1;
                }
                let (addr, len) = match unix_addr(&path) {
                    Ok(x) => x,
                    Err(e) => {
                        crate::builtins::err(&format!("zsocket: {e}\n"));
                        return 1;
                    }
                };
                let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
                if fd < 0 {
                    return 1;
                }
                let ok = unsafe {
                    libc::bind(fd, &addr as *const _ as *const libc::sockaddr, len) == 0
                        && libc::listen(fd, 5) == 0
                };
                if !ok {
                    crate::builtins::err(&format!(
                        "zsocket: {}: {}\n",
                        path,
                        std::io::Error::last_os_error()
                    ));
                    unsafe {
                        libc::close(fd);
                    }
                    return 1;
                }
                let fd = self.install_tcp_fd(fd, target);
                self.set_scalar("REPLY", fd.to_string());
                0
            }
            "-a" => {
                let mut target: Option<i32> = None;
                let mut test = false;
                let mut lfd: i32 = -1;
                let mut i = 1;
                while i < args.len() {
                    match args[i].as_str() {
                        "-d" => {
                            i += 1;
                            target = args.get(i).and_then(|x| x.parse().ok());
                        }
                        "-t" => test = true,
                        "-v" => {}
                        other => {
                            if let Ok(fd) = other.parse::<i32>() {
                                lfd = fd;
                            }
                        }
                    }
                    i += 1;
                }
                if lfd < 0 {
                    return 1;
                }
                if test {
                    let mut pfd = libc::pollfd {
                        fd: lfd,
                        events: libc::POLLIN,
                        revents: 0,
                    };
                    if unsafe { libc::poll(&mut pfd, 1, 0) } <= 0 {
                        return 1;
                    }
                }
                let newfd =
                    unsafe { libc::accept(lfd, std::ptr::null_mut(), std::ptr::null_mut()) };
                if newfd < 0 {
                    crate::builtins::err(&format!(
                        "zsocket: accept: {}\n",
                        std::io::Error::last_os_error()
                    ));
                    return 1;
                }
                let fd = self.install_tcp_fd(newfd, target);
                self.set_scalar("REPLY", fd.to_string());
                0
            }
            "-c" => {
                for a in &args[1..] {
                    if let Ok(fd) = a.parse::<i32>() {
                        unsafe {
                            libc::close(fd);
                        }
                    }
                }
                0
            }
            "-v" => 1,
            _ => {
                let mut target: Option<i32> = None;
                let mut path = String::new();
                let mut i = 0;
                while i < args.len() {
                    match args[i].as_str() {
                        "-d" => {
                            i += 1;
                            target = args.get(i).and_then(|x| x.parse().ok());
                        }
                        "-v" => {}
                        other => path = other.to_string(),
                    }
                    i += 1;
                }
                let (addr, len) = match unix_addr(&path) {
                    Ok(x) => x,
                    Err(e) => {
                        crate::builtins::err(&format!("zsocket: {e}\n"));
                        return 1;
                    }
                };
                let fd = unsafe { libc::socket(libc::AF_UNIX, libc::SOCK_STREAM, 0) };
                if fd < 0 {
                    return 1;
                }
                if unsafe { libc::connect(fd, &addr as *const _ as *const libc::sockaddr, len) }
                    != 0
                {
                    crate::builtins::err(&format!(
                        "zsocket: {}: {}\n",
                        path,
                        std::io::Error::last_os_error()
                    ));
                    unsafe {
                        libc::close(fd);
                    }
                    return 1;
                }
                let fd = self.install_tcp_fd(fd, target);
                self.set_scalar("REPLY", fd.to_string());
                0
            }
        }
    }

    // ---------------- zsh/zprof and zsh/watch ----------------

    pub fn builtin_zmodload(&mut self, args: &[String]) -> i32 {
        use crate::builtins::{err, out};
        use crate::module_features::{FeatureModule, FeatureOptions};

        let mut features = false;
        let mut aliases = false;
        let mut remove_aliases = false;
        let mut legacy = false;
        let mut unload = false;
        let mut ignore = false;
        let mut silent = false;
        let mut options = FeatureOptions::default();
        let mut i = 0;
        while let Some(option) = args.get(i).and_then(|s| s.strip_prefix('-')) {
            i += 1;
            if option == "-" {
                break;
            }
            for (index, flag) in option.char_indices() {
                match flag {
                    'F' => features = true,
                    'A' => aliases = true,
                    'R' => remove_aliases = true,
                    'a' => options.autoload = true,
                    'l' => options.list = true,
                    'L' => options.commands = true,
                    'e' => options.exists = true,
                    'm' => options.patterns = true,
                    'u' => unload = true,
                    'i' => ignore = true,
                    's' => silent = true,
                    'P' => {
                        options.target = if index + 1 < option.len() {
                            Some(&option[index + 1..])
                        } else {
                            let name = args.get(i).map(String::as_str);
                            i += 1;
                            name
                        };
                        if options.target.is_none() {
                            err("zmodload: argument expected: -P\n");
                            return 1;
                        }
                        break;
                    }
                    // Legacy autoload/dependency forms are still stubs.
                    'b' | 'c' | 'd' | 'f' | 'I' | 'p' => legacy = true,
                    _ => {
                        err(&format!("zmodload: bad option: -{flag}\n"));
                        return 1;
                    }
                }
            }
        }
        let operands = &args[i..];
        if aliases || remove_aliases {
            if legacy || unload || options.autoload || (remove_aliases && options.exists) {
                err("zmodload: illegal flags combined with -A or -R\n");
                return 1;
            }
            if !options.exists {
                return self.configure_module_aliases(operands, remove_aliases, options.commands);
            }
        }
        if legacy {
            return 0;
        }
        if features {
            if unload {
                err("zmodload: -u cannot be combined with -F\n");
                return 1;
            }
            if options.target.is_some()
                && (!(options.list || options.commands) || operands.is_empty())
            {
                err("zmodload: -P requires a module name and -l or -L\n");
                return 1;
            }
            if options.autoload && options.patterns {
                err("zmodload: -m cannot be used with -a\n");
                return 1;
            }
            if let Some((requested, rest)) = operands.split_first() {
                let name = self.resolve_module_name(requested);
                if let Some(module) = FeatureModule::find(name) {
                    if options.autoload {
                        return module.configure_autoloads(self, requested, rest, &options);
                    }
                    return module.configure(self, rest, &options);
                }
                // Non-feature module: rsh's provided modules carry no
                // feature table (full -F support for them is deferred,
                // roadmap P3 Wave 0). Mirror zsh's observable behavior
                // (module.c bin_zmodload_features): query flags
                // (-l/-L/-e) never load and report "is not yet loaded"
                // or "does not support features" (silenced by -e); the
                // set path loads like a plain zmodload when no feature
                // operands are given, and reports "does not support
                // features" otherwise (zsh checks the operand list
                // against the module's table, which rsh lacks).
                if options.list || options.commands || options.exists {
                    if !self.loaded_modules.contains(name) {
                        if !options.exists {
                            err(&format!("zmodload: module `{name}' is not yet loaded\n"));
                        }
                        return 1;
                    }
                    if !options.exists {
                        err(&format!(
                            "zmodload: module `{name}' does not support features\n"
                        ));
                    }
                    return 1;
                }
                if !rest.is_empty() {
                    err(&format!(
                        "zmodload: module `{name}' does not support features\n"
                    ));
                    return 1;
                }
                if !self.loaded_modules.contains(name) {
                    match PROVIDED_MODULES.iter().find(|&&m| m == name) {
                        Some(&module) => {
                            self.loaded_modules.insert(module);
                            let mut st = 0;
                            match module {
                                "zsh/zprof" => self.profiling = true,
                                "zsh/watch" => {
                                    self.watch_enabled = true;
                                    // boot_ runs on an actual load: install
                                    // the parameters (created sides start
                                    // empty — mkarray resets the shared
                                    // storage) plus the auxiliary defaults.
                                    st = self.init_watch_params(true);
                                    self.watch_boot_defaults();
                                }
                                _ => {}
                            }
                            return st;
                        }
                        None => {
                            if !silent {
                                err(&format!(
                                    "zsh: failed to load module `{name}': module not found\n"
                                ));
                            }
                            return 1;
                        }
                    }
                }
                // Already loaded: require_module still runs
                // do_module_features, which re-adds any zsh/watch side
                // whose paramdef pointer is unset — a stub, a side an
                // earlier realization left missing, or a collided plain
                // side (probe MD: a collided load keeps reporting 2).
                if name == "zsh/watch" {
                    self.watch_enabled = true;
                    return self.init_watch_params(false);
                }
                return 0;
            }
            if !options.commands {
                err("zmodload: -F requires a module name\n");
                return 1;
            }
            if options.autoload {
                for (module, entries) in &self.module_autoloads {
                    if !entries.is_empty() {
                        let names = entries.keys().map(String::as_str).collect::<Vec<_>>();
                        out(&format!("zmodload -Fa {module} {}\n", names.join(" ")));
                    }
                }
                return 0;
            }
            for module in FeatureModule::ALL {
                if self.loaded_modules.contains(module.name()) {
                    module.configure(self, &[], &options);
                }
            }
            return 0;
        }
        if options.autoload {
            return 0;
        }
        if options.list
            || options.target.is_some()
            || options.patterns
            || (options.exists && (unload || options.commands || ignore || silent))
        {
            err("zmodload: incompatible options\n");
            return 1;
        }
        if operands.is_empty() && !unload {
            let prefix = if options.commands { "zmodload " } else { "" };
            let mut names: Vec<_> = self.loaded_modules.iter().copied().collect();
            if aliases && options.exists {
                names.extend(self.module_aliases.keys().filter_map(|name| {
                    self.loaded_modules
                        .contains(self.resolve_module_name(name))
                        .then_some(name.as_str())
                }));
                names.sort_unstable();
            }
            for name in names {
                out(&format!("{prefix}{name}\n"));
            }
            return 0;
        }
        if options.exists {
            return i32::from(
                operands
                    .iter()
                    .any(|name| !self.loaded_modules.contains(self.resolve_module_name(name))),
            );
        }
        if unload && operands.is_empty() {
            err("zmodload: module name required\n");
            return 1;
        }
        let mut status = 0;
        for requested in operands {
            let name = self.resolve_module_name(requested);
            if let Some(module) = FeatureModule::find(name) {
                let result = if unload {
                    module.unload(self, ignore)
                } else {
                    module.load(self)
                };
                status = status.max(result);
            } else if unload {
                if let Some(name) = self.loaded_modules.get(name).copied() {
                    self.loaded_modules.remove(name);
                    match name {
                        "zsh/watch" => {
                            self.watch_enabled = false;
                            self.clear_watch_params();
                        }
                        "zsh/zprof" => self.profiling = false,
                        _ => {}
                    }
                } else if name == "zsh/watch" {
                    // zsh keeps the modulestab entry for a registered
                    // module, so -u on an unloaded one succeeds silently
                    // and the stub restore re-adds any stub an earlier
                    // `unset` removed (probe JB).
                    self.restore_watch_stubs();
                } else if !ignore {
                    err(&format!("zmodload: no such module {name}\n"));
                    status = status.max(1);
                }
            } else if let Some(&module) = PROVIDED_MODULES.iter().find(|&&m| m == name) {
                let fresh = !self.loaded_modules.contains(module);
                self.loaded_modules.insert(module);
                match module {
                    "zsh/zprof" => self.profiling = true,
                    "zsh/watch" => {
                        self.watch_enabled = true;
                        // A colliding (user-owned) WATCH/watch fails like
                        // zsh's addparamdef: the module still loads, but
                        // zmodload reports 2. A load of an already-loaded
                        // module re-adds unset-paramdef sides without
                        // running boot_'s defaults.
                        if fresh {
                            status = status.max(self.init_watch_params(true));
                            self.watch_boot_defaults();
                        } else {
                            status = status.max(self.init_watch_params(false));
                        }
                    }
                    _ => {}
                }
            } else {
                if !silent {
                    err(&format!(
                        "zsh: failed to load module `{name}': module not found\n"
                    ));
                }
                status = status.max(1);
            }
        }
        status
    }

    pub(crate) fn resolve_module_name<'a>(&'a self, mut name: &'a str) -> &'a str {
        while let Some(target) = self.module_aliases.get(name) {
            name = target;
        }
        name
    }

    fn configure_module_aliases(&mut self, args: &[String], remove: bool, commands: bool) -> i32 {
        use crate::builtins::{err, out};

        let print_alias = |name: &str, target: &str| {
            if commands {
                out(&format!("zmodload -A {name}={target}\n"));
            } else {
                out(&format!("{name} -> {target}\n"));
            }
        };
        if args.is_empty() {
            if remove {
                err("zmodload: no module alias to remove\n");
                return 1;
            }
            for (name, target) in &self.module_aliases {
                print_alias(name, target);
            }
            return 0;
        }
        for spec in args {
            let (name, target) = spec
                .split_once('=')
                .map_or((spec.as_str(), None), |(name, target)| (name, Some(target)));
            let real_module =
                self.loaded_modules.contains(name) || self.module_autoloads.contains_key(name);
            if !module_name_ok(name) {
                err(&format!("zmodload: invalid module name `{name}'\n"));
                return 1;
            }
            if real_module {
                err(&format!("zmodload: module is not an alias: {name}\n"));
                return 1;
            }
            if remove {
                if target.is_some() {
                    err(&format!(
                        "zmodload: bad syntax for removing module alias: {name}\n"
                    ));
                    return 1;
                }
                if self.module_aliases.remove(name).is_some() {
                    continue;
                }
            } else if let Some(target) = target {
                if !module_name_ok(target) {
                    err(&format!("zmodload: invalid module name `{target}'\n"));
                    return 1;
                }
                let mut next = Some(target);
                while let Some(link) = next {
                    if link == name {
                        err(&format!(
                            "zmodload: module alias would refer to itself: {name}\n"
                        ));
                        return 1;
                    }
                    next = self.module_aliases.get(link).map(String::as_str);
                }
                self.module_aliases
                    .insert(name.to_owned(), target.to_owned());
                continue;
            } else if let Some(target) = self.module_aliases.get(name) {
                print_alias(name, target);
                continue;
            }
            err(&format!("zmodload: no such module alias: {name}\n"));
            return 1;
        }
        0
    }

    pub fn builtin_zprof(&mut self, args: &[String]) -> i32 {
        if args.iter().any(|a| a == "-c") {
            self.profile.clear();
            return 0;
        }
        let mut entries: Vec<(&String, &(u64, u64))> = self.profile.iter().collect();
        entries.sort_by(|a, b| b.1 .1.cmp(&a.1 .1));
        crate::builtins::out(&format!(
            "{:<6}{:<8}{:<14}{}\n",
            "num", "calls", "time(ms)", "name"
        ));
        crate::builtins::out(&format!("{}\n", "-".repeat(80)));
        for (i, (name, (calls, ns))) in entries.iter().enumerate() {
            crate::builtins::out(&format!(
                "{:<6}{:<8}{:<14.3}{}\n",
                i + 1,
                calls,
                *ns as f64 / 1e6,
                name
            ));
        }
        0
    }

    pub fn builtin_log(&mut self, _args: &[String]) -> i32 {
        // `log` is an autoloadable builtin stub (add_autobin): calling it
        // before the module is loaded triggers a full load — every
        // feature, boot_ included (probe: `log; zmodload -lF` shows
        // +b:log). A colliding plain side reports the addparamdef errors.
        if !self.loaded_modules.contains("zsh/watch") {
            self.loaded_modules.insert("zsh/watch");
            self.init_watch_params(true);
            self.watch_boot_defaults();
            self.watch_enabled = true;
        }
        // zsh's dowatch reads the shared $watch array (WATCH is its
        // colon-joined view); an empty entry acts as a wildcard because
        // zsh compiles it as an (empty) match pattern.
        let watch = match self.get_var("watch").map(|v| v.value.clone()) {
            Some(VarValue::Array(a)) => a,
            Some(VarValue::Scalar(s)) if !s.is_empty() => vec![s],
            _ => Vec::new(),
        };
        let all = watch.iter().any(|w| w == "all" || w.is_empty());
        for (user, line, host) in current_users() {
            if !all && !watch.iter().any(|w| w == &user) {
                continue;
            }
            if host.is_empty() {
                crate::builtins::out(&format!("{user}\t{line}\n"));
            } else {
                crate::builtins::out(&format!("{user}\t{line}\t{host}\n"));
            }
        }
        0
    }

    /// Prompt-time WATCH check for logins/logouts.
    pub fn check_watch(&mut self) {
        if !self.watch_enabled {
            return;
        }
        // The watcher reads the shared $watch array (zsh dowatch:
        // `s = watch`), not the WATCH string.
        let watch = match self.get_var("watch").map(|v| v.value.clone()) {
            Some(VarValue::Array(a)) => a,
            Some(VarValue::Scalar(s)) if !s.is_empty() => vec![s],
            _ => return,
        };
        let now = unsafe { libc::time(std::ptr::null_mut()) } as i64;
        let interval: i64 = self.get_str("LOGCHECK").parse().unwrap_or(60);
        if self.watch_seen.is_some() && now - self.last_watch_check < interval {
            return;
        }
        self.last_watch_check = now;
        let all = watch.iter().any(|w| w == "all" || w.is_empty());
        let users: std::collections::HashSet<String> = current_users()
            .into_iter()
            .filter(|(u, _, _)| all || watch.iter().any(|w| w == u))
            .map(|(u, _, _)| u)
            .collect();
        match &self.watch_seen {
            None => self.watch_seen = Some(users),
            Some(prev) => {
                for u in users.difference(prev) {
                    eprintln!("{u} has logged on");
                }
                for u in prev.difference(&users) {
                    eprintln!("{u} has logged off");
                }
                self.watch_seen = Some(users);
            }
        }
    }

    // ---------------- zpty ----------------

    pub fn builtin_zpty(&mut self, args: &[String]) -> i32 {
        if args.is_empty() || args[0] == "-L" {
            let list = args.first().map(|a| a == "-L").unwrap_or(false);
            for (name, _) in &self.ptys {
                if list {
                    crate::builtins::out(&format!("zpty {} '...'\n", name));
                } else {
                    crate::builtins::out(&format!("{}\n", name));
                }
            }
            return 0;
        }
        match args[0].as_str() {
            "-d" => {
                if args.len() == 1 {
                    let all: Vec<String> = self.ptys.iter().map(|(n, _)| n.clone()).collect();
                    for n in all {
                        self.zpty_delete(&n);
                    }
                } else {
                    for n in &args[1..] {
                        self.zpty_delete(n);
                    }
                }
                0
            }
            "-w" => self.zpty_write(args),
            "-r" => self.zpty_read(args),
            "-b" => {
                let name = match args.get(1) {
                    Some(n) => n.clone(),
                    None => return 1,
                };
                match self.ptys.iter().find(|(n, _)| *n == name) {
                    Some((_, pty)) => {
                        let mut pfd = libc::pollfd {
                            fd: pty.master,
                            events: libc::POLLIN,
                            revents: 0,
                        };
                        if unsafe { libc::poll(&mut pfd, 1, 0) } > 0 {
                            0
                        } else {
                            1
                        }
                    }
                    None => 1,
                }
            }
            "-t" => {
                let name = match args.get(1) {
                    Some(n) => n.clone(),
                    None => return 1,
                };
                self.zpty_running(&name)
            }
            _ => self.zpty_start(args),
        }
    }

    fn zpty_delete(&mut self, name: &str) {
        if let Some(pos) = self.ptys.iter().position(|(n, _)| n == name) {
            let (_, pty) = self.ptys.remove(pos);
            unsafe {
                libc::kill(pty.pid, libc::SIGHUP);
                libc::close(pty.master);
            }
        }
    }

    fn zpty_running(&mut self, name: &str) -> i32 {
        let pos = match self.ptys.iter().position(|(n, _)| n == name) {
            Some(p) => p,
            None => return 1,
        };
        let pid = self.ptys[pos].1.pid;
        let mut status = 0;
        let r = unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) };
        if r == pid {
            let (_, pty) = self.ptys.remove(pos);
            unsafe {
                libc::close(pty.master);
            }
            1
        } else {
            0
        }
    }

    fn zpty_start(&mut self, args: &[String]) -> i32 {
        let mut echo = false;
        let mut nonblocking = false;
        let mut i = 0;
        while i < args.len() && args[i].starts_with('-') && args[i].len() > 1 {
            for c in args[i][1..].chars() {
                match c {
                    'e' => echo = true,
                    'b' => nonblocking = true,
                    _ => {}
                }
            }
            i += 1;
        }
        let name = match args.get(i) {
            Some(n) => n.clone(),
            None => {
                crate::builtins::err("zpty: name required\n");
                return 1;
            }
        };
        let command = args[i + 1..].join(" ");
        if self.ptys.iter().any(|(n, _)| *n == name) {
            crate::builtins::err(&format!("zpty: {name}: already exists\n"));
            return 1;
        }
        let mut master: libc::c_int = -1;
        let pid = unsafe {
            libc::forkpty(
                &mut master,
                std::ptr::null_mut(),
                std::ptr::null_mut(),
                std::ptr::null_mut(),
            )
        };
        if pid < 0 {
            crate::builtins::err(&format!(
                "zpty: forkpty failed: {}\n",
                std::io::Error::last_os_error()
            ));
            return 1;
        }
        if pid == 0 {
            self.job_control = false;
            self.in_subshell = true;
            crate::proc::reset_child_signals();
            // Echo is off unless -e was given.
            unsafe {
                let mut tio: libc::termios = std::mem::zeroed();
                if libc::tcgetattr(0, &mut tio) == 0 {
                    if echo {
                        tio.c_lflag |= libc::ECHO;
                    } else {
                        tio.c_lflag &= !libc::ECHO;
                    }
                    libc::tcsetattr(0, libc::TCSANOW, &tio);
                }
            }
            let flow = self.run_string(&command);
            crate::proc::exit_now(flow.status());
        }
        if nonblocking {
            unsafe {
                let flags = libc::fcntl(master, libc::F_GETFL);
                libc::fcntl(master, libc::F_SETFL, flags | libc::O_NONBLOCK);
            }
        }
        self.set_scalar("REPLY", master.to_string());
        self.ptys.push((
            name,
            crate::shell::Pty {
                master,
                pid,
                nonblocking,
            },
        ));
        0
    }

    fn zpty_write(&mut self, args: &[String]) -> i32 {
        let mut no_newline = false;
        let mut i = 1;
        if args.get(i).map(|a| a.as_str()) == Some("-n") {
            no_newline = true;
            i += 1;
        }
        let name = match args.get(i) {
            Some(n) => n.clone(),
            None => return 1,
        };
        i += 1;
        let master = match self.ptys.iter().find(|(n, _)| *n == name) {
            Some((_, p)) => p.master,
            None => {
                crate::builtins::err(&format!("zpty: {name}: not found\n"));
                return 1;
            }
        };
        let mut data: Vec<u8> = if i < args.len() {
            let mut s = args[i..].join(" ");
            if !no_newline {
                s.push('\n');
            }
            crate::shell::string_to_bytes(&s)
        } else {
            // Copy stdin.
            let mut all = Vec::new();
            let mut chunk = [0u8; 4096];
            loop {
                let n =
                    unsafe { libc::read(0, chunk.as_mut_ptr() as *mut libc::c_void, chunk.len()) };
                if n <= 0 {
                    break;
                }
                all.extend_from_slice(&chunk[..n as usize]);
            }
            all
        };
        let mut off = 0;
        while off < data.len() {
            let n = unsafe {
                libc::write(
                    master,
                    data[off..].as_ptr() as *const libc::c_void,
                    data.len() - off,
                )
            };
            if n <= 0 {
                return 1;
            }
            off += n as usize;
        }
        let _ = &mut data;
        0
    }

    fn zpty_read(&mut self, args: &[String]) -> i32 {
        let mut monitor = false;
        let mut poll_first = false;
        let mut i = 1;
        while i < args.len() && args[i].starts_with('-') && args[i].len() > 1 {
            for c in args[i][1..].chars() {
                match c {
                    'm' => monitor = true,
                    't' => poll_first = true,
                    _ => {}
                }
            }
            i += 1;
        }
        let name = match args.get(i) {
            Some(n) => n.clone(),
            None => return 1,
        };
        let param = args.get(i + 1).cloned();
        let pattern = args.get(i + 2).cloned();
        let (master, nonblocking, pid) = match self.ptys.iter().find(|(n, _)| *n == name) {
            Some((_, p)) => (p.master, p.nonblocking, p.pid),
            None => return 1,
        };
        if poll_first {
            let mut pfd = libc::pollfd {
                fd: master,
                events: libc::POLLIN,
                revents: 0,
            };
            if unsafe { libc::poll(&mut pfd, 1, 0) } <= 0 {
                return 1;
            }
        }
        let mut buf: Vec<u8> = Vec::new();
        let mut chunk = [0u8; 4096];
        let mut eof = false;
        loop {
            if let Some(pat) = &pattern {
                if !buf.is_empty() {
                    let text = String::from_utf8_lossy(&buf);
                    if crate::glob::pattern_match(pat, &text, false) {
                        break;
                    }
                }
                if buf.len() >= 1_048_576 {
                    break;
                }
            } else if param.is_some() && buf.contains(&b'\n') {
                break;
            }
            let n =
                unsafe { libc::read(master, chunk.as_mut_ptr() as *mut libc::c_void, chunk.len()) };
            if n > 0 {
                buf.extend_from_slice(&chunk[..n as usize]);
                if nonblocking && param.is_none() && pattern.is_none() {
                    break;
                }
                continue;
            }
            if n == 0 {
                eof = true;
                break;
            }
            let err = std::io::Error::last_os_error();
            match err.kind() {
                std::io::ErrorKind::Interrupted => continue,
                std::io::ErrorKind::WouldBlock => break,
                _ => {
                    eof = true;
                    break;
                }
            }
        }
        let text = crate::shell::bytes_to_string(&buf);
        let child_done = eof || {
            let mut status = 0;
            unsafe { libc::waitpid(pid, &mut status, libc::WNOHANG) == pid }
        };
        match &param {
            Some(p) => self.set_scalar(p, text.clone()),
            None => crate::builtins::out(&text),
        }
        if let Some(pat) = &pattern {
            let matched = crate::glob::pattern_match(pat, &text, false);
            if matched {
                return 0;
            }
            if monitor {
                return 1;
            }
            if !text.is_empty() && child_done {
                return 0;
            }
            return if child_done { 2 } else { 1 };
        }
        if text.is_empty() {
            if child_done {
                2
            } else {
                1
            }
        } else {
            0
        }
    }

    // ---------------- zsh/system ----------------

    pub fn builtin_sysopen(&mut self, args: &[String]) -> i32 {
        let mut read = false;
        let mut write = false;
        let mut append = false;
        let mut mode: libc::mode_t = 0o666;
        let mut options: Vec<String> = Vec::new();
        let mut fd_spec: Option<String> = None;
        let mut file = String::new();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-r" => read = true,
                "-w" => write = true,
                "-a" => append = true,
                "-m" => {
                    i += 1;
                    mode = args
                        .get(i)
                        .and_then(|s| libc::mode_t::from_str_radix(s, 8).ok())
                        .unwrap_or(0o666);
                }
                "-o" => {
                    i += 1;
                    if let Some(o) = args.get(i) {
                        options.extend(o.split(',').map(|x| x.to_string()));
                    }
                }
                "-u" => {
                    i += 1;
                    fd_spec = args.get(i).cloned();
                }
                other => file = other.to_string(),
            }
            i += 1;
        }
        let mut flags = if append {
            libc::O_WRONLY | libc::O_APPEND
        } else if read && write {
            libc::O_RDWR
        } else if write {
            libc::O_WRONLY
        } else {
            libc::O_RDONLY
        };
        for o in &options {
            flags |= match o.as_str() {
                "creat" => libc::O_CREAT,
                "excl" => libc::O_EXCL,
                "trunc" => libc::O_TRUNC,
                "append" => libc::O_APPEND,
                "nonblock" => libc::O_NONBLOCK,
                "noctty" => libc::O_NOCTTY,
                "sync" => libc::O_SYNC,
                "nofollow" => libc::O_NOFOLLOW,
                "dir" => libc::O_DIRECTORY,
                _ => 0,
            };
        }
        let cpath = match std::ffi::CString::new(crate::shell::string_to_bytes(&file)) {
            Ok(c) => c,
            Err(_) => return 1,
        };
        let fd = unsafe { libc::open(cpath.as_ptr(), flags, mode as libc::c_uint) };
        if fd < 0 {
            crate::builtins::err(&format!(
                "sysopen: {}: {}\n",
                file,
                std::io::Error::last_os_error()
            ));
            return 1;
        }
        match fd_spec {
            Some(spec) => {
                if let Ok(n) = spec.parse::<i32>() {
                    if n != fd {
                        unsafe {
                            libc::dup2(fd, n);
                            libc::close(fd);
                        }
                    }
                } else {
                    self.set_scalar(&spec, fd.to_string());
                }
            }
            None => self.set_scalar("REPLY", fd.to_string()),
        }
        0
    }

    pub fn builtin_sysseek(&mut self, args: &[String]) -> i32 {
        let mut fd: i32 = 0;
        let mut whence = libc::SEEK_SET;
        let mut offset = String::new();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-u" => {
                    i += 1;
                    fd = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
                }
                "-w" => {
                    i += 1;
                    whence = match args.get(i).map(|s| s.as_str()) {
                        Some("end") => libc::SEEK_END,
                        Some("current") => libc::SEEK_CUR,
                        _ => libc::SEEK_SET,
                    };
                }
                other => offset = other.to_string(),
            }
            i += 1;
        }
        let off = crate::arith::eval_str(self, &offset).unwrap_or(0);
        let pos = unsafe { libc::lseek(fd, off, whence) };
        if pos < 0 {
            crate::builtins::err(&format!("sysseek: {}\n", std::io::Error::last_os_error()));
            return 1;
        }
        self.set_scalar("REPLY", pos.to_string());
        0
    }

    pub fn builtin_syserror(&mut self, args: &[String]) -> i32 {
        let mut errvar: Option<String> = None;
        let mut prefix = String::new();
        let mut code: Option<i32> = None;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-e" => {
                    i += 1;
                    errvar = args.get(i).cloned();
                }
                "-p" => {
                    i += 1;
                    prefix = args.get(i).cloned().unwrap_or_default();
                }
                other => {
                    if let Ok(n) = other.parse::<i32>() {
                        code = Some(n);
                    } else if let Some(n) = crate::system::errno_number(other) {
                        code = Some(n);
                    } else {
                        return 2;
                    }
                }
            }
            i += 1;
        }
        let code =
            code.unwrap_or_else(|| std::io::Error::last_os_error().raw_os_error().unwrap_or(0));
        let msg = errno_message(code);
        match errvar {
            Some(v) => self.set_scalar(&v, msg),
            None => crate::builtins::err(&format!("{prefix}{msg}\n")),
        }
        0
    }

    pub fn builtin_zsystem(&mut self, args: &[String]) -> i32 {
        if args.is_empty() {
            return 1;
        }
        match args[0].as_str() {
            "supports" => {
                if args.len() < 2 {
                    return 255;
                }
                if args[1] == "flock" {
                    0
                } else {
                    1
                }
            }
            "flock" => self.zsystem_flock(&args[1..]),
            _ => 1,
        }
    }

    fn zsystem_flock(&mut self, args: &[String]) -> i32 {
        let mut timeout: Option<f64> = None;
        let mut interval: f64 = 0.05;
        let mut var: Option<String> = None;
        let mut unlock: Option<String> = None;
        let mut file = String::new();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-t" => {
                    i += 1;
                    timeout = args.get(i).and_then(|s| s.parse().ok());
                }
                "-i" => {
                    i += 1;
                    interval = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0.05);
                }
                "-f" => {
                    i += 1;
                    var = args.get(i).cloned();
                }
                "-u" => {
                    i += 1;
                    unlock = args.get(i).cloned();
                }
                "-e" | "-r" => {}
                other => file = other.to_string(),
            }
            i += 1;
        }
        if let Some(u) = unlock {
            let fd = if let Ok(n) = u.parse::<i32>() {
                n
            } else {
                self.get_str(&u).parse().unwrap_or(-1)
            };
            if fd >= 0 {
                unsafe {
                    libc::close(fd);
                }
            }
            return 0;
        }
        let cpath = match std::ffi::CString::new(crate::shell::string_to_bytes(&file)) {
            Ok(c) => c,
            Err(_) => return 1,
        };
        let fd = unsafe { libc::open(cpath.as_ptr(), libc::O_RDWR) };
        if fd < 0 {
            crate::builtins::err(&format!(
                "zsystem flock: {}: {}\n",
                file,
                std::io::Error::last_os_error()
            ));
            return 1;
        }
        let mut fl: libc::flock = unsafe { std::mem::zeroed() };
        fl.l_type = libc::F_WRLCK as _;
        fl.l_whence = libc::SEEK_SET as _;
        let start = std::time::Instant::now();
        loop {
            let r = unsafe { libc::fcntl(fd, libc::F_SETLK, &fl) };
            if r == 0 {
                break;
            }
            let timed_out = match timeout {
                Some(t) => start.elapsed().as_secs_f64() >= t,
                None => false,
            };
            if timed_out {
                unsafe {
                    libc::close(fd);
                }
                return 1;
            }
            std::thread::sleep(std::time::Duration::from_secs_f64(interval.max(0.001)));
        }
        if let Some(v) = var {
            self.set_scalar(&v, fd.to_string());
        }
        0
    }

    // ---------------- zsh/files ----------------

    pub fn builtin_mkdir(&mut self, args: &[String]) -> i32 {
        use std::os::unix::fs::PermissionsExt;
        let mut parents = false;
        let mut mode: Option<u32> = None;
        let mut dirs: Vec<&String> = Vec::new();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-p" => parents = true,
                "-m" => {
                    i += 1;
                    mode = args.get(i).and_then(|s| u32::from_str_radix(s, 8).ok());
                }
                a if a.starts_with('-') && a.len() > 1 => {}
                _ => dirs.push(&args[i]),
            }
            i += 1;
        }
        let mut st = 0;
        for d in dirs {
            let res = if parents {
                std::fs::create_dir_all(d)
            } else {
                std::fs::create_dir(d)
            };
            if let Err(e) = res {
                crate::builtins::err(&format!("mkdir: {}: {}\n", d, e));
                st = 1;
                continue;
            }
            if let Some(m) = mode {
                let _ = std::fs::set_permissions(d, std::fs::Permissions::from_mode(m));
            }
        }
        st
    }

    pub fn builtin_rmdir(&mut self, args: &[String]) -> i32 {
        let mut st = 0;
        for d in args.iter().filter(|a| !a.starts_with('-')) {
            if let Err(e) = std::fs::remove_dir(d) {
                crate::builtins::err(&format!("rmdir: {}: {}\n", d, e));
                st = 1;
            }
        }
        st
    }

    pub fn builtin_rm(&mut self, args: &[String]) -> i32 {
        let mut recursive = false;
        let mut force = false;
        let mut ask = false;
        let mut dirs = false;
        let mut files: Vec<&String> = Vec::new();
        for a in args {
            if a.starts_with('-') && a.len() > 1 {
                for c in a[1..].chars() {
                    match c {
                        'R' | 'r' => recursive = true,
                        'f' => force = true,
                        'i' => ask = true,
                        'd' => dirs = true,
                        's' => {}
                        _ => {}
                    }
                }
            } else {
                files.push(a);
            }
        }
        let mut st = 0;
        for f in files {
            if ask && !confirm(&format!("rm: remove '{}'? ", f)) {
                continue;
            }
            let md = std::fs::symlink_metadata(f);
            let res = match md {
                Ok(md) => {
                    if md.file_type().is_dir() && !md.file_type().is_symlink() {
                        if recursive {
                            std::fs::remove_dir_all(f)
                        } else if dirs {
                            std::fs::remove_dir(f)
                        } else {
                            Err(std::io::Error::new(
                                std::io::ErrorKind::Other,
                                "is a directory",
                            ))
                        }
                    } else {
                        std::fs::remove_file(f)
                    }
                }
                Err(e) => {
                    if force {
                        Ok(())
                    } else {
                        Err(e)
                    }
                }
            };
            if let Err(e) = res {
                if !force {
                    crate::builtins::err(&format!("rm: {}: {}\n", f, e));
                    st = 1;
                }
            }
        }
        st
    }

    pub fn builtin_mv(&mut self, args: &[String]) -> i32 {
        let mut force = false;
        let mut ask = false;
        let mut names: Vec<&String> = Vec::new();
        for a in args {
            if a.starts_with('-') && a.len() > 1 {
                for c in a[1..].chars() {
                    match c {
                        'f' => force = true,
                        'i' => ask = true,
                        _ => {}
                    }
                }
            } else {
                names.push(a);
            }
        }
        if names.len() < 2 {
            crate::builtins::err("mv: missing file operand\n");
            return 1;
        }
        let dest = names.pop().unwrap();
        let dest_is_dir = std::fs::metadata(dest).map(|m| m.is_dir()).unwrap_or(false);
        if names.len() > 1 && !dest_is_dir {
            crate::builtins::err(&format!("mv: {}: not a directory\n", dest));
            return 1;
        }
        let mut st = 0;
        for src in names {
            let target = if dest_is_dir {
                let base = std::path::Path::new(src)
                    .file_name()
                    .map(|b| b.to_os_string())
                    .unwrap_or_default();
                std::path::Path::new(dest).join(base)
            } else {
                std::path::PathBuf::from(dest)
            };
            if target.exists() {
                if ask && !confirm(&format!("mv: overwrite '{}'? ", target.display())) {
                    continue;
                }
                if force || !ask {
                    let _ = std::fs::remove_file(&target);
                }
            }
            if let Err(e) = std::fs::rename(src, &target) {
                crate::builtins::err(&format!("mv: {}: {}\n", src, e));
                st = 1;
            }
        }
        st
    }

    pub fn builtin_ln(&mut self, args: &[String]) -> i32 {
        let mut symbolic = false;
        let mut force = false;
        let mut ask = false;
        let mut no_deref = false;
        let mut names: Vec<&String> = Vec::new();
        for a in args {
            if a.starts_with('-') && a.len() > 1 {
                for c in a[1..].chars() {
                    match c {
                        's' => symbolic = true,
                        'f' => force = true,
                        'i' => ask = true,
                        'h' | 'n' => no_deref = true,
                        'd' | 'F' => {}
                        _ => {}
                    }
                }
            } else {
                names.push(a);
            }
        }
        if names.len() < 2 {
            crate::builtins::err("ln: missing file operand\n");
            return 1;
        }
        let dest = names.pop().unwrap();
        let dest_meta = if no_deref {
            std::fs::symlink_metadata(dest)
        } else {
            std::fs::metadata(dest)
        };
        let dest_is_dir = dest_meta.map(|m| m.is_dir()).unwrap_or(false);
        if names.len() > 1 && !dest_is_dir {
            crate::builtins::err(&format!("ln: {}: not a directory\n", dest));
            return 1;
        }
        let mut st = 0;
        for src in names {
            let target = if dest_is_dir {
                let base = std::path::Path::new(src)
                    .file_name()
                    .map(|b| b.to_os_string())
                    .unwrap_or_default();
                std::path::Path::new(dest).join(base)
            } else {
                std::path::PathBuf::from(dest)
            };
            if std::fs::symlink_metadata(&target).is_ok() {
                if ask && !confirm(&format!("ln: replace '{}'? ", target.display())) {
                    continue;
                }
                if force || !ask {
                    let _ = std::fs::remove_file(&target);
                } else {
                    continue;
                }
            }
            let res = if symbolic {
                std::os::unix::fs::symlink(src, &target)
            } else {
                std::fs::hard_link(src, &target)
            };
            if let Err(e) = res {
                crate::builtins::err(&format!("ln: {}: {}\n", src, e));
                st = 1;
            }
        }
        st
    }

    pub fn builtin_chmod(&mut self, args: &[String]) -> i32 {
        let mut recursive = false;
        let mut rest: Vec<&String> = Vec::new();
        for a in args {
            if a.starts_with('-') && a.len() > 1 && !a[1..].chars().all(|c| c.is_ascii_digit()) {
                for c in a[1..].chars() {
                    match c {
                        'R' => recursive = true,
                        's' | 'h' => {}
                        _ => {}
                    }
                }
            } else {
                rest.push(a);
            }
        }
        if rest.len() < 2 {
            crate::builtins::err("chmod: missing operand\n");
            return 1;
        }
        let mode = match u32::from_str_radix(rest[0], 8) {
            Ok(m) => m,
            Err(_) => {
                // Symbolic modes are not part of zsh/files; use the system
                // chmod rather than failing.
                let mut argv = vec!["chmod".to_string()];
                argv.extend(args.iter().cloned());
                return self.run_external(&argv, &[], Vec::new()).status();
            }
        };
        let mut st = 0;
        for f in &rest[1..] {
            let res = chmod_path(std::path::Path::new(f.as_str()), mode, recursive);
            if let Err(e) = res {
                crate::builtins::err(&format!("chmod: {}: {}\n", f, e));
                st = 1;
            }
        }
        st
    }

    pub fn builtin_chown(&mut self, args: &[String], group_only: bool) -> i32 {
        let mut recursive = false;
        let mut nofollow = false;
        let mut rest: Vec<&String> = Vec::new();
        for a in args {
            if a.starts_with('-') && a.len() > 1 {
                for c in a[1..].chars() {
                    match c {
                        'R' => recursive = true,
                        'h' => nofollow = true,
                        's' => {}
                        _ => {}
                    }
                }
            } else {
                rest.push(a);
            }
        }
        if rest.len() < 2 {
            crate::builtins::err("chown: missing operand\n");
            return 1;
        }
        let spec = rest[0];
        let (user, group) = if group_only {
            (None, Some(resolve_group(spec)))
        } else {
            let (u, g) = match spec.find(|c| c == ':' || c == '.') {
                Some(i) => (&spec[..i], Some(&spec[i + 1..])),
                None => (spec.as_str(), None),
            };
            (
                if u.is_empty() {
                    None
                } else {
                    Some(resolve_user(u))
                },
                g.map(resolve_group),
            )
        };
        let mut st = 0;
        for f in &rest[1..] {
            let res = chown_path(
                std::path::Path::new(f.as_str()),
                user,
                group,
                recursive,
                nofollow,
            );
            if let Err(e) = res {
                crate::builtins::err(&format!("chown: {}: {}\n", f, e));
                st = 1;
            }
        }
        st
    }

    pub fn builtin_sync(&mut self, _args: &[String]) -> i32 {
        unsafe {
            libc::sync();
        }
        0
    }

    // ---------------- zformat ----------------

    pub fn builtin_zformat(&mut self, args: &[String]) -> i32 {
        if args.is_empty() {
            return 1;
        }
        match args[0].as_str() {
            "-f" | "-F" => {
                let by_presence = args[0] == "-F";
                let param = match args.get(1) {
                    Some(p) => p.clone(),
                    None => return 1,
                };
                let format = match args.get(2) {
                    Some(f) => f.clone(),
                    None => return 1,
                };
                let mut specs: Vec<(char, String)> = Vec::new();
                for sp in &args[3..] {
                    let mut it = sp.chars();
                    if let Some(c) = it.next() {
                        if it.next() == Some(':') {
                            specs.push((c, it.collect()));
                        }
                    }
                }
                let out = self.zformat_expand(&format, &specs, by_presence);
                self.set_scalar(&param, out);
                0
            }
            "-a" => {
                let arr = match args.get(1) {
                    Some(a) => a.clone(),
                    None => return 1,
                };
                let sep = args.get(2).cloned().unwrap_or_default();
                let mut parsed: Vec<(String, Option<String>)> = Vec::new();
                for sp in &args[3..] {
                    let mut left = String::new();
                    let mut right = None;
                    let mut chars = sp.chars();
                    while let Some(c) = chars.next() {
                        if c == '\\' {
                            if let Some(n) = chars.next() {
                                left.push(n);
                            }
                        } else if c == ':' {
                            right = Some(chars.collect());
                            break;
                        } else {
                            left.push(c);
                        }
                    }
                    parsed.push((left, right));
                }
                let maxw = parsed
                    .iter()
                    .filter(|(_, r)| r.as_ref().map(|x| !x.is_empty()).unwrap_or(false))
                    .map(|(l, _)| l.chars().count())
                    .max()
                    .unwrap_or(0);
                let mut out = Vec::new();
                for (left, right) in parsed {
                    match right {
                        None => out.push(left),
                        Some(r) if r.is_empty() => out.push(left),
                        Some(r) => {
                            let pad = maxw.saturating_sub(left.chars().count());
                            out.push(format!("{}{}{}{}", left, " ".repeat(pad), sep, r));
                        }
                    }
                }
                self.set_array(&arr, out);
                0
            }
            _ => 1,
        }
    }

    fn zformat_expand(&mut self, fmt: &str, specs: &[(char, String)], by_presence: bool) -> String {
        let mut out = String::new();
        let mut chars = fmt.chars().peekable();
        while let Some(c) = chars.next() {
            if c != '%' {
                out.push(c);
                continue;
            }
            if chars.peek() == Some(&'%') {
                chars.next();
                out.push('%');
                continue;
            }
            let mut num = String::new();
            while let Some(&d) = chars.peek() {
                if d.is_ascii_digit() || (d == '-' && num.is_empty()) {
                    num.push(chars.next().unwrap());
                } else {
                    break;
                }
            }
            let minw: i64 = num.parse().unwrap_or(0);
            let mut maxw: Option<usize> = None;
            if chars.peek() == Some(&'.') {
                chars.next();
                let mut m = String::new();
                while let Some(&d) = chars.peek() {
                    if d.is_ascii_digit() {
                        m.push(chars.next().unwrap());
                    } else {
                        break;
                    }
                }
                maxw = m.parse().ok();
            }
            let spec = match chars.next() {
                Some(c) => c,
                None => break,
            };
            if spec == '(' {
                let fchar = chars.next().unwrap_or('?');
                let delim = chars.next().unwrap_or('.');
                let mut t = String::new();
                while let Some(&d) = chars.peek() {
                    if d == delim {
                        chars.next();
                        break;
                    }
                    t.push(chars.next().unwrap());
                }
                let mut f = String::new();
                while let Some(d) = chars.next() {
                    if d == ')' {
                        break;
                    }
                    f.push(d);
                }
                let val = specs
                    .iter()
                    .find(|(c, _)| *c == fchar)
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default();
                let ok = if by_presence {
                    let len = val.chars().count() as i64;
                    if minw < 0 {
                        len <= -minw
                    } else {
                        len >= minw
                    }
                } else {
                    let v = crate::arith::eval_str(self, &val).unwrap_or(0);
                    v == minw
                };
                let chosen = if ok { t } else { f };
                out.push_str(&self.zformat_expand(&chosen, specs, by_presence));
                continue;
            }
            let val = specs
                .iter()
                .find(|(c, _)| *c == spec)
                .map(|(_, v)| v.clone())
                .unwrap_or_default();
            let mut val = val;
            if let Some(m) = maxw {
                val = val.chars().take(m).collect();
            }
            let w = minw.unsigned_abs() as usize;
            let len = val.chars().count();
            if len < w {
                if minw < 0 {
                    val = format!("{}{}", " ".repeat(w - len), val);
                } else {
                    val = format!("{}{}", val, " ".repeat(w - len));
                }
            }
            out.push_str(&val);
        }
        out
    }

    // ---------------- zselect ----------------

    pub fn builtin_zselect(&mut self, args: &[String]) -> i32 {
        let mut mode = libc::POLLIN;
        let mut timeout: i32 = -1;
        let mut array: Option<String> = None;
        let mut assoc: Option<String> = None;
        let mut fds: Vec<(i32, i16)> = Vec::new();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-r" => mode = libc::POLLIN,
                "-w" => mode = libc::POLLOUT,
                "-e" => mode = 0,
                "-t" => {
                    i += 1;
                    // hundredths of a second
                    timeout = args
                        .get(i)
                        .and_then(|s| s.parse::<i32>().ok())
                        .map(|t| t.saturating_mul(10))
                        .unwrap_or(-1);
                }
                "-a" => {
                    i += 1;
                    array = args.get(i).cloned();
                }
                "-A" => {
                    i += 1;
                    assoc = args.get(i).cloned();
                }
                other => {
                    if let Ok(fd) = other.parse::<i32>() {
                        fds.push((fd, if mode == 0 { libc::POLLERR } else { mode }));
                    }
                }
            }
            i += 1;
        }
        if fds.is_empty() {
            if timeout > 0 {
                std::thread::sleep(std::time::Duration::from_millis(timeout as u64));
            }
            return 1;
        }
        let mut pfds: Vec<libc::pollfd> = fds
            .iter()
            .map(|(fd, ev)| libc::pollfd {
                fd: *fd,
                events: *ev,
                revents: 0,
            })
            .collect();
        let r = unsafe { libc::poll(pfds.as_mut_ptr(), pfds.len() as libc::nfds_t, timeout) };
        if r <= 0 {
            return 1;
        }
        let mut ready: Vec<String> = Vec::new();
        let mut map: Vec<(String, String)> = Vec::new();
        for p in &pfds {
            if p.revents == 0 {
                continue;
            }
            let mode_char = if p.events & libc::POLLIN != 0 {
                'r'
            } else if p.events & libc::POLLOUT != 0 {
                'w'
            } else {
                'e'
            };
            ready.push(format!("-{} {}", mode_char, p.fd));
            let mut s = String::new();
            if p.revents & libc::POLLIN != 0 {
                s.push('r');
            }
            if p.revents & libc::POLLOUT != 0 {
                s.push('w');
            }
            if p.revents & (libc::POLLERR | libc::POLLHUP | libc::POLLNVAL) != 0 {
                s.push('e');
            }
            map.push((p.fd.to_string(), s));
        }
        if let Some(a) = assoc {
            self.set_var(&a, VarValue::Assoc(map));
        } else {
            self.set_array(array.as_deref().unwrap_or("reply"), ready);
        }
        0
    }

    // ---------------- sysread / syswrite ----------------

    pub fn builtin_sysread(&mut self, args: &[String]) -> i32 {
        let mut countvar: Option<String> = None;
        let mut infd = 0i32;
        let mut outfd: Option<i32> = None;
        let mut bufsize = 8192usize;
        let mut timeout: Option<i32> = None;
        let mut param: Option<String> = None;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-c" => {
                    i += 1;
                    countvar = args.get(i).cloned();
                }
                "-i" => {
                    i += 1;
                    infd = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(0);
                }
                "-o" => {
                    i += 1;
                    outfd = args.get(i).and_then(|s| s.parse().ok());
                }
                "-s" => {
                    i += 1;
                    bufsize = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(8192);
                }
                "-t" => {
                    i += 1;
                    timeout = args
                        .get(i)
                        .and_then(|s| s.parse::<f64>().ok())
                        .map(|t| (t * 1000.0) as i32);
                }
                other => param = Some(other.to_string()),
            }
            i += 1;
        }
        if let Some(ms) = timeout {
            let mut pfd = libc::pollfd {
                fd: infd,
                events: libc::POLLIN,
                revents: 0,
            };
            let r = unsafe { libc::poll(&mut pfd, 1, ms) };
            if r <= 0 {
                return 1;
            }
        }
        let mut buf = vec![0u8; bufsize];
        let n = unsafe { libc::read(infd, buf.as_mut_ptr() as *mut libc::c_void, bufsize) };
        if n < 0 {
            return 1;
        }
        let n = n as usize;
        if let Some(var) = &countvar {
            self.set_scalar(var, n.to_string());
        }
        if let Some(ofd) = outfd {
            let written = write_all_fd(ofd, &buf[..n]);
            if written < n {
                if let Some(p) = &param {
                    self.set_scalar(p, crate::shell::bytes_to_string(&buf[written..n]));
                }
                return 1;
            }
            return 0;
        }
        if n == 0 {
            return 1;
        }
        let s = crate::shell::bytes_to_string(&buf[..n]);
        self.set_scalar(param.as_deref().unwrap_or("REPLY"), s);
        0
    }

    pub fn builtin_syswrite(&mut self, args: &[String]) -> i32 {
        let mut countvar: Option<String> = None;
        let mut outfd = 1i32;
        let mut data = String::new();
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-c" => {
                    i += 1;
                    countvar = args.get(i).cloned();
                }
                "-o" => {
                    i += 1;
                    outfd = args.get(i).and_then(|s| s.parse().ok()).unwrap_or(1);
                }
                other => data.push_str(other),
            }
            i += 1;
        }
        let n = write_all_fd(outfd, &crate::shell::string_to_bytes(&data));
        if let Some(v) = countvar {
            self.set_scalar(&v, n.to_string());
        }
        if n == data.len() {
            0
        } else {
            1
        }
    }
}

fn stat_elements_raw(st: &libc::stat, _path: &str, string_mode: bool) -> Vec<(String, String)> {
    let mut els: Vec<(String, String)> = vec![
        ("device".into(), st.st_dev.to_string()),
        ("inode".into(), st.st_ino.to_string()),
        (
            "mode".into(),
            if string_mode {
                mode_string(st.st_mode as u32)
            } else {
                st.st_mode.to_string()
            },
        ),
        ("nlink".into(), st.st_nlink.to_string()),
        ("uid".into(), st.st_uid.to_string()),
        ("gid".into(), st.st_gid.to_string()),
        ("rdev".into(), st.st_rdev.to_string()),
        ("size".into(), st.st_size.to_string()),
        ("atime".into(), st.st_atime.to_string()),
        ("mtime".into(), st.st_mtime.to_string()),
        ("ctime".into(), st.st_ctime.to_string()),
        ("blksize".into(), st.st_blksize.to_string()),
        ("blocks".into(), st.st_blocks.to_string()),
        ("link".into(), String::new()),
    ];
    els.shrink_to_fit();
    els
}

fn mode_string(mode: u32) -> String {
    let mut s = String::new();
    s.push(match mode & 0o170000 {
        0o040000 => 'd',
        0o120000 => 'l',
        0o020000 => 'c',
        0o060000 => 'b',
        0o010000 => 'p',
        0o140000 => 's',
        _ => '-',
    });
    let bits = [
        (0o400, 'r'),
        (0o200, 'w'),
        (0o100, 'x'),
        (0o040, 'r'),
        (0o020, 'w'),
        (0o010, 'x'),
        (0o004, 'r'),
        (0o002, 'w'),
        (0o001, 'x'),
    ];
    for (bit, ch) in bits {
        s.push(if mode & bit != 0 { ch } else { '-' });
    }
    s
}

fn user_name_for(uid: u32) -> String {
    unsafe {
        let pw = libc::getpwuid(uid);
        if pw.is_null() {
            return uid.to_string();
        }
        std::ffi::CStr::from_ptr((*pw).pw_name)
            .to_string_lossy()
            .into_owned()
    }
}

fn group_name_for(gid: u32) -> String {
    unsafe {
        let gr = libc::getgrgid(gid);
        if gr.is_null() {
            return gid.to_string();
        }
        std::ffi::CStr::from_ptr((*gr).gr_name)
            .to_string_lossy()
            .into_owned()
    }
}

fn format_time(epoch: &str) -> String {
    extern "C" {
        fn ctime(time: *const libc::time_t) -> *mut libc::c_char;
    }

    let t: libc::time_t = epoch.parse().unwrap_or(0);
    unsafe {
        let c = ctime(&t);
        if c.is_null() {
            return epoch.to_string();
        }
        std::ffi::CStr::from_ptr(c)
            .to_string_lossy()
            .trim_end()
            .to_string()
    }
}

#[allow(dead_code)]
fn open_path(path: &str) -> Option<i32> {
    let c = CString::new(path).ok()?;
    let fd = unsafe { libc::open(c.as_ptr(), libc::O_RDONLY) };
    if fd < 0 {
        None
    } else {
        Some(fd)
    }
}

fn epoch_seconds() -> i64 {
    unsafe { libc::time(std::ptr::null_mut()) as i64 }
}

fn parse_hhmm(s: &str) -> Option<(i64, i64)> {
    let (h, m) = s.split_once(':')?;
    let h: i64 = h.parse().ok()?;
    let m: i64 = m.parse().ok()?;
    if !(0..24).contains(&h) || !(0..60).contains(&m) {
        return None;
    }
    Some((h, m))
}

fn schedule_time(spec: &str) -> Option<i64> {
    let now = epoch_seconds();
    if let Some(rest) = spec.strip_prefix('+') {
        let (h, m) = parse_hhmm(rest)?;
        return Some(now + h * 3600 + m * 60);
    }
    let (h, m) = parse_hhmm(spec)?;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    let now_t: libc::time_t = now as libc::time_t;
    unsafe {
        libc::localtime_r(&now_t, &mut tm);
    }
    tm.tm_hour = h as i32;
    tm.tm_min = m as i32;
    tm.tm_sec = 0;
    let t = unsafe { libc::mktime(&mut tm) } as i64;
    Some(if t <= now { t + 86400 } else { t })
}

fn confirm(question: &str) -> bool {
    crate::builtins::err(question);
    let mut b = [0u8; 1];
    loop {
        let n = unsafe { libc::read(0, b.as_mut_ptr() as *mut libc::c_void, 1) };
        if n <= 0 {
            return false;
        }
        match b[0] {
            b'y' | b'Y' => return true,
            b'n' | b'N' => return false,
            _ => {}
        }
    }
}

fn chmod_path(path: &std::path::Path, mode: u32, recursive: bool) -> std::io::Result<()> {
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(path, std::fs::Permissions::from_mode(mode))?;
    if recursive {
        if let Ok(rd) = std::fs::read_dir(path) {
            for e in rd.flatten() {
                let p = e.path();
                if let Ok(md) = std::fs::symlink_metadata(&p) {
                    if md.is_dir() && !md.file_type().is_symlink() {
                        chmod_path(&p, mode, true)?;
                    } else {
                        let _ = std::fs::set_permissions(&p, std::fs::Permissions::from_mode(mode));
                    }
                }
            }
        }
    }
    Ok(())
}

fn resolve_user(name: &str) -> u32 {
    if let Ok(n) = name.parse::<u32>() {
        return n;
    }
    if let Ok(c) = std::ffi::CString::new(name) {
        unsafe {
            let pw = libc::getpwnam(c.as_ptr());
            if !pw.is_null() {
                return (*pw).pw_uid;
            }
        }
    }
    0
}

fn resolve_group(name: &str) -> u32 {
    if let Ok(n) = name.parse::<u32>() {
        return n;
    }
    if let Ok(c) = std::ffi::CString::new(name) {
        unsafe {
            let gr = libc::getgrnam(c.as_ptr());
            if !gr.is_null() {
                return (*gr).gr_gid;
            }
        }
    }
    0
}

fn chown_path(
    path: &std::path::Path,
    user: Option<u32>,
    group: Option<u32>,
    recursive: bool,
    nofollow: bool,
) -> std::io::Result<()> {
    use std::os::unix::ffi::OsStrExt;
    let c = std::ffi::CString::new(path.as_os_str().as_bytes())
        .map_err(|_| std::io::Error::from(std::io::ErrorKind::InvalidInput))?;
    let uid = user.unwrap_or(u32::MAX);
    let gid = group.unwrap_or(u32::MAX);
    let r = unsafe {
        if nofollow {
            libc::lchown(c.as_ptr(), uid, gid)
        } else {
            libc::chown(c.as_ptr(), uid, gid)
        }
    };
    if r != 0 {
        return Err(std::io::Error::last_os_error());
    }
    if recursive {
        if let Ok(rd) = std::fs::read_dir(path) {
            for e in rd.flatten() {
                let p = e.path();
                if let Ok(md) = std::fs::symlink_metadata(&p) {
                    if md.is_dir() && !md.file_type().is_symlink() {
                        chown_path(&p, user, group, true, nofollow)?;
                    } else {
                        let _ = chown_path(&p, user, group, false, nofollow);
                    }
                }
            }
        }
    }
    Ok(())
}

fn module_name_ok(name: &str) -> bool {
    name.chars()
        .all(|ch| ch.is_alphanumeric() || ch == '_' || ch == '/')
}

/// Modules whose facilities rsh provides.
const PROVIDED_MODULES: &[&str] = &[
    "zsh/complete",
    "zsh/complist",
    "zsh/compctl",
    "zsh/computil",
    "zsh/datetime",
    "zsh/files",
    "zsh/main",
    "zsh/mapfile",
    "zsh/mathfunc",
    "zsh/net/socket",
    "zsh/net/tcp",
    "zsh/parameter",
    "zsh/param/private",
    "zsh/regex",
    "zsh/sched",
    "zsh/stat",
    "zsh/terminfo",
    "zsh/watch",
    "zsh/zle",
    "zsh/zprof",
    "zsh/zpty",
    "zsh/zselect",
    "zsh/zutil",
];

fn current_users() -> Vec<(String, String, String)> {
    let mut out = Vec::new();
    unsafe {
        libc::setutxent();
        loop {
            let ent = libc::getutxent();
            if ent.is_null() {
                break;
            }
            let e = &*ent;
            if e.ut_type == libc::USER_PROCESS {
                let user = std::ffi::CStr::from_ptr(e.ut_user.as_ptr())
                    .to_string_lossy()
                    .into_owned();
                let line = std::ffi::CStr::from_ptr(e.ut_line.as_ptr())
                    .to_string_lossy()
                    .into_owned();
                let host = std::ffi::CStr::from_ptr(e.ut_host.as_ptr())
                    .to_string_lossy()
                    .into_owned();
                out.push((user, line, host));
            }
        }
        libc::endutxent();
    }
    out
}

fn sockaddr_parts(storage: &libc::sockaddr_storage) -> (String, u16) {
    unsafe {
        if storage.ss_family as i32 == libc::AF_INET {
            let a = &*(storage as *const _ as *const libc::sockaddr_in);
            let ip = u32::from_be(a.sin_addr.s_addr);
            let host = format!(
                "{}.{}.{}.{}",
                (ip >> 24) & 255,
                (ip >> 16) & 255,
                (ip >> 8) & 255,
                ip & 255
            );
            return (host, u16::from_be(a.sin_port));
        }
    }
    ("0.0.0.0".to_string(), 0)
}

fn open_listener(port: u16) -> Result<i32, String> {
    unsafe {
        let fd = libc::socket(libc::AF_INET, libc::SOCK_STREAM, 0);
        if fd < 0 {
            return Err(format!("socket: {}", std::io::Error::last_os_error()));
        }
        let one: libc::c_int = 1;
        libc::setsockopt(
            fd,
            libc::SOL_SOCKET,
            libc::SO_REUSEADDR,
            &one as *const _ as *const libc::c_void,
            std::mem::size_of::<libc::c_int>() as libc::socklen_t,
        );
        let mut addr: libc::sockaddr_in = std::mem::zeroed();
        #[cfg(any(target_os = "macos", target_os = "ios"))]
        {
            addr.sin_len = std::mem::size_of::<libc::sockaddr_in>() as u8;
        }
        addr.sin_family = libc::AF_INET as libc::sa_family_t;
        addr.sin_port = port.to_be();
        addr.sin_addr.s_addr = libc::INADDR_ANY;
        if libc::bind(
            fd,
            &addr as *const _ as *const libc::sockaddr,
            std::mem::size_of::<libc::sockaddr_in>() as libc::socklen_t,
        ) != 0
        {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            return Err(format!("bind: {e}"));
        }
        if libc::listen(fd, 5) != 0 {
            let e = std::io::Error::last_os_error();
            libc::close(fd);
            return Err(format!("listen: {e}"));
        }
        Ok(fd)
    }
}

fn connect_tcp(host: &str, port: &str) -> Result<(i32, String, u16), String> {
    let c_host = std::ffi::CString::new(host).map_err(|_| "bad host".to_string())?;
    let c_port = std::ffi::CString::new(port).map_err(|_| "bad port".to_string())?;
    unsafe {
        let mut hints: libc::addrinfo = std::mem::zeroed();
        hints.ai_family = libc::AF_INET;
        hints.ai_socktype = libc::SOCK_STREAM;
        let mut res: *mut libc::addrinfo = std::ptr::null_mut();
        let rc = libc::getaddrinfo(c_host.as_ptr(), c_port.as_ptr(), &hints, &mut res);
        if rc != 0 {
            return Err(format!(
                "{}",
                std::ffi::CStr::from_ptr(libc::gai_strerror(rc)).to_string_lossy()
            ));
        }
        let mut cur = res;
        let mut result: Option<(i32, String, u16)> = None;
        while !cur.is_null() {
            let ai = &*cur;
            let fd = libc::socket(ai.ai_family, ai.ai_socktype, ai.ai_protocol);
            if fd >= 0 {
                if libc::connect(fd, ai.ai_addr, ai.ai_addrlen) == 0 {
                    let mut storage: libc::sockaddr_storage = std::mem::zeroed();
                    let mut len = std::mem::size_of::<libc::sockaddr_storage>() as libc::socklen_t;
                    libc::getpeername(fd, &mut storage as *mut _ as *mut libc::sockaddr, &mut len);
                    let (h, p) = sockaddr_parts(&storage);
                    result = Some((fd, h, p));
                    break;
                }
                libc::close(fd);
            }
            cur = ai.ai_next;
        }
        libc::freeaddrinfo(res);
        result.ok_or_else(|| "connection failed".to_string())
    }
}

fn unix_addr(path: &str) -> Result<(libc::sockaddr_un, libc::socklen_t), String> {
    let bytes = crate::shell::string_to_bytes(path);
    let mut addr: libc::sockaddr_un = unsafe { std::mem::zeroed() };
    let cap = addr.sun_path.len();
    if bytes.len() + 1 > cap {
        return Err(format!("path too long: {path}"));
    }
    addr.sun_family = libc::AF_UNIX as libc::sa_family_t;
    for (i, b) in bytes.iter().enumerate() {
        addr.sun_path[i] = *b as libc::c_char;
    }
    #[cfg(any(target_os = "macos", target_os = "ios"))]
    {
        addr.sun_len = std::mem::size_of::<libc::sockaddr_un>() as u8;
    }
    let len = std::mem::size_of::<libc::sockaddr_un>() as libc::socklen_t;
    Ok((addr, len))
}

fn errno_message(code: i32) -> String {
    unsafe {
        let p = libc::strerror(code);
        if p.is_null() {
            format!("Unknown error {code}")
        } else {
            std::ffi::CStr::from_ptr(p).to_string_lossy().into_owned()
        }
    }
}
