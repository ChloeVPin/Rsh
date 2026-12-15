//! Prompt expansion: the `%` escapes used in PS1/PS2 and by `print -P`.

use crate::shell::Shell;

pub fn expand_prompt(shell: &mut Shell, fmt: &str, _for_print: bool) -> String {
    let s = if shell.options.prompt_percent {
        expand_percent(shell, fmt)
    } else {
        fmt.to_string()
    };
    if shell.options.prompt_subst && s.contains('$') {
        // PROMPT_SUBST: parameter/command/arithmetic expansion on the result.
        if let Ok(w) = crate::lexer::lex_fragment(&s) {
            if let Ok(fields) =
                crate::expand::expand_word(shell, &w, crate::expand::Context::NoGlob)
            {
                return fields.join(" ");
            }
        }
    }
    s
}

fn home_abbrev(path: &str, home: &str) -> String {
    if !home.is_empty() && path == home {
        "~".to_string()
    } else if !home.is_empty()
        && path.starts_with(home)
        && path.as_bytes().get(home.len()) == Some(&b'/')
    {
        format!("~{}", &path[home.len()..])
    } else {
        path.to_string()
    }
}

fn expand_percent(shell: &mut Shell, fmt: &str) -> String {
    let mut out = String::with_capacity(fmt.len() + 16);
    let mut chars = fmt.chars().peekable();
    while let Some(c) = chars.next() {
        if c != '%' {
            out.push(c);
            continue;
        }
        let n = match chars.next() {
            Some(n) => n,
            None => {
                out.push('%');
                break;
            }
        };
        match n {
            '%' => out.push('%'),
            'n' => out.push_str(&user_name()),
            'm' => {
                let h = host_name();
                out.push_str(h.split('.').next().unwrap_or(&h));
            }
            'M' => out.push_str(&host_name()),
            '~' => {
                let pwd = shell.get_str("PWD");
                let home = shell.get_str("HOME");
                out.push_str(&home_abbrev(&pwd, &home));
            }
            'd' | '/' => out.push_str(&shell.get_str("PWD")),
            'c' => {
                let pwd = shell.get_str("PWD");
                let base = pwd.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/");
                out.push_str(base);
            }
            'C' => {
                let pwd = shell.get_str("PWD");
                let base = pwd.rsplit('/').find(|s| !s.is_empty()).unwrap_or("/");
                out.push_str(base);
            }
            '#' => out.push(if unsafe { libc::geteuid() } == 0 {
                '#'
            } else {
                '%'
            }),
            '?' => out.push_str(&shell.last_status.to_string()),
            'h' | '!' => out.push_str(&(shell.history.len() + 1).to_string()),
            'L' => out.push_str(&shell.get_str("SHLVL")),
            'N' => out.push_str(&shell.arg0),
            'i' => out.push_str(&shell.line_no.to_string()),
            'j' => out.push_str(&shell.jobs.len().to_string()),
            'T' => out.push_str(&now_strftime("%H:%M")),
            't' | '*' => out.push_str(&now_strftime("%H:%M:%S")),
            'w' => out.push_str(&now_strftime("%a")),
            'W' => out.push_str(&now_strftime("%m/%d/%y")),
            'D' => {
                if chars.peek() == Some(&'{') {
                    chars.next();
                    let mut f = String::new();
                    for d in chars.by_ref() {
                        if d == '}' {
                            break;
                        }
                        f.push(d);
                    }
                    out.push_str(&now_strftime(&f));
                } else {
                    out.push_str(&now_strftime("%y-%m-%d"));
                }
            }
            'B' => out.push_str("\x1b[1m"),
            'b' => out.push_str("\x1b[22m"),
            'U' => out.push_str("\x1b[4m"),
            'u' => out.push_str("\x1b[24m"),
            'S' => out.push_str("\x1b[7m"),
            's' => out.push_str("\x1b[27m"),
            'F' => {
                if let Some(color) = read_braced(&mut chars) {
                    out.push_str(&color_code(&color, false));
                }
            }
            'K' => {
                if let Some(color) = read_braced(&mut chars) {
                    out.push_str(&color_code(&color, true));
                }
            }
            'f' => out.push_str("\x1b[39m"),
            'k' => out.push_str("\x1b[49m"),
            '{' => {
                // Literal escape sequence: %{...%}
                while let Some(d) = chars.next() {
                    if d == '%' {
                        if chars.peek() == Some(&'}') {
                            chars.next();
                            break;
                        }
                        out.push('%');
                        continue;
                    }
                    out.push(d);
                }
            }
            '(' => {
                // %(x.true.false)
                let test = chars.next().unwrap_or('?');
                let mut body = String::new();
                let mut depth = 0i32;
                for d in chars.by_ref() {
                    match d {
                        '(' => {
                            depth += 1;
                            body.push(d);
                        }
                        ')' => {
                            if depth == 0 {
                                break;
                            }
                            depth -= 1;
                            body.push(d);
                        }
                        _ => body.push(d),
                    }
                }
                let (t, f) = body.split_once('.').unwrap_or((body.as_str(), ""));
                let ok = match test {
                    '?' => shell.last_status != 0,
                    '#' => (unsafe { libc::geteuid() } == 0),
                    _ => false,
                };
                let chosen = if ok { t } else { f };
                out.push_str(&expand_percent(shell, chosen));
            }
            other => {
                out.push('%');
                out.push(other);
            }
        }
    }
    out
}

fn read_braced(chars: &mut std::iter::Peekable<std::str::Chars>) -> Option<String> {
    if chars.peek() != Some(&'{') {
        return None;
    }
    chars.next();
    let mut s = String::new();
    for c in chars.by_ref() {
        if c == '}' {
            return Some(s);
        }
        s.push(c);
    }
    None
}

fn color_code(name: &str, background: bool) -> String {
    let n: u32 = match name {
        "black" => 0,
        "red" => 1,
        "green" => 2,
        "yellow" => 3,
        "blue" => 4,
        "magenta" => 5,
        "cyan" => 6,
        "white" => 7,
        "default" => {
            return if background {
                "\x1b[49m".into()
            } else {
                "\x1b[39m".into()
            }
        }
        _ => name.parse().unwrap_or(7),
    };
    if n < 8 {
        let base = if background { 40 } else { 30 };
        format!("\x1b[{}m", base + n)
    } else {
        let base = if background { 48 } else { 38 };
        format!("\x1b[{base};5;{n}m")
    }
}

pub fn user_name() -> String {
    std::env::var("USER")
        .or_else(|_| std::env::var("LOGNAME"))
        .unwrap_or_else(|_| {
            let uid = unsafe { libc::getuid() };
            unsafe {
                let pw = libc::getpwuid(uid);
                if pw.is_null() {
                    return "user".to_string();
                }
                std::ffi::CStr::from_ptr((*pw).pw_name)
                    .to_string_lossy()
                    .into_owned()
            }
        })
}

pub fn host_name() -> String {
    let mut buf = [0u8; 256];
    let r = unsafe { libc::gethostname(buf.as_mut_ptr() as *mut libc::c_char, buf.len()) };
    if r == 0 {
        if let Some(nul) = buf.iter().position(|b| *b == 0) {
            return String::from_utf8_lossy(&buf[..nul]).into_owned();
        }
    }
    "localhost".to_string()
}

fn now_strftime(fmt: &str) -> String {
    let t = unsafe { libc::time(std::ptr::null_mut()) } as i64;
    strftime_at(fmt, t)
}

/// Format epoch time `t` with strftime(3) in local time.
pub fn strftime_at(fmt: &str, t: i64) -> String {
    format_time(fmt, t, 0).unwrap_or_default()
}

pub(crate) fn format_time(fmt: &str, t: i64, nanos: u32) -> Option<String> {
    let tt: libc::time_t = t.try_into().ok()?;
    let mut tm: libc::tm = unsafe { std::mem::zeroed() };
    if unsafe { libc::localtime_r(&tt, &mut tm) }.is_null() {
        return None;
    }

    let bytes = crate::shell::string_to_bytes(fmt);
    // A literal prefix distinguishes an empty result from a short buffer.
    let mut format = Vec::with_capacity(bytes.len() + 1);
    format.push(b' ');
    let mut input = bytes.as_slice();
    while let Some(percent) = input.iter().position(|&b| b == b'%') {
        format.extend_from_slice(&input[..percent]);
        input = &input[percent + 1..];
        let strip = input.starts_with(b"-");
        let spec = if strip { &input[1..] } else { input };
        let digits = spec.iter().take_while(|b| b.is_ascii_digit()).count();
        if spec.get(digits) == Some(&b'.') {
            let width = if digits == 0 {
                3
            } else {
                spec[..digits]
                    .iter()
                    .fold(0usize, |n, &b| (n * 10 + usize::from(b - b'0')).min(9))
            };
            if width != 0 {
                let divisor = 10u32.pow(9 - width as u32);
                let rounded = ((nanos + divisor / 2) / divisor).min(10u32.pow(width as u32) - 1);
                format.extend_from_slice(format!("{rounded:0width$}").as_bytes());
            }
            input = &spec[digits + 1..];
            continue;
        }
        let number = match spec.first() {
            Some(b'N') => {
                format.extend_from_slice(format!("{nanos:09}").as_bytes());
                input = &spec[1..];
                continue;
            }
            Some(b'f') => Some(tm.tm_mday),
            Some(b'K') => Some(tm.tm_hour),
            Some(b'L') => Some((tm.tm_hour + 11) % 12 + 1),
            Some(b'd' | b'e') if strip => Some(tm.tm_mday),
            Some(b'H' | b'k') if strip => Some(tm.tm_hour),
            Some(b'l') if strip => Some((tm.tm_hour + 11) % 12 + 1),
            Some(b'm') if strip => Some(tm.tm_mon + 1),
            Some(b'M') if strip => Some(tm.tm_min),
            Some(b'S') if strip => Some(tm.tm_sec),
            Some(b'y') if strip => Some(tm.tm_year.rem_euclid(100)),
            _ => None,
        };
        if let Some(number) = number {
            format.extend_from_slice(number.to_string().as_bytes());
            input = &spec[1..];
        } else {
            format.push(b'%');
            // Consume escaped percent signs as a pair, without expanding the
            // next character as a directive.
            match input.first() {
                Some(b'%') => {
                    format.push(b'%');
                    input = &input[1..];
                }
                None => format.push(b'%'),
                _ => {}
            }
        }
    }
    format.extend_from_slice(input);
    let format = std::ffi::CString::new(format).ok()?;
    let mut out = vec![0u8; 256.max(format.as_bytes().len() + 1)];
    for _ in 0..8 {
        let n = unsafe { libc::strftime(out.as_mut_ptr().cast(), out.len(), format.as_ptr(), &tm) };
        if n != 0 {
            return Some(crate::shell::bytes_to_string(&out[1..n]));
        }
        out.resize(out.len() * 2, 0);
    }
    None
}
