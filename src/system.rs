//! Native parameter values for zsh/system.

use crate::shell::{Shell, VarValue};

macro_rules! errno_names {
    ($($name:ident),+ $(,)?) => {
        &[$((libc::$name, stringify!($name))),+]
    };
}

// Keep the platform's canonical name for each number. In particular,
// EWOULDBLOCK aliases EAGAIN, and Linux uses EOPNOTSUPP for ENOTSUP.
const COMMON_ERRNOS: &[(i32, &str)] = errno_names![
    EPERM,
    ENOENT,
    ESRCH,
    EINTR,
    EIO,
    ENXIO,
    E2BIG,
    ENOEXEC,
    EBADF,
    ECHILD,
    EDEADLK,
    ENOMEM,
    EACCES,
    EFAULT,
    ENOTBLK,
    EBUSY,
    EEXIST,
    EXDEV,
    ENODEV,
    ENOTDIR,
    EISDIR,
    EINVAL,
    ENFILE,
    EMFILE,
    ENOTTY,
    ETXTBSY,
    EFBIG,
    ENOSPC,
    ESPIPE,
    EROFS,
    EMLINK,
    EPIPE,
    EDOM,
    ERANGE,
    EAGAIN,
    EINPROGRESS,
    EALREADY,
    ENOTSOCK,
    EDESTADDRREQ,
    EMSGSIZE,
    EPROTOTYPE,
    ENOPROTOOPT,
    EPROTONOSUPPORT,
    ESOCKTNOSUPPORT,
    EPFNOSUPPORT,
    EAFNOSUPPORT,
    EADDRINUSE,
    EADDRNOTAVAIL,
    ENETDOWN,
    ENETUNREACH,
    ENETRESET,
    ECONNABORTED,
    ECONNRESET,
    ENOBUFS,
    EISCONN,
    ENOTCONN,
    ESHUTDOWN,
    ETOOMANYREFS,
    ETIMEDOUT,
    ECONNREFUSED,
    ELOOP,
    ENAMETOOLONG,
    EHOSTDOWN,
    EHOSTUNREACH,
    ENOTEMPTY,
    EUSERS,
    EDQUOT,
    ESTALE,
    EREMOTE,
    ENOLCK,
    ENOSYS,
    EOVERFLOW,
    ECANCELED,
    EIDRM,
    ENOMSG,
    EILSEQ,
    EBADMSG,
    EMULTIHOP,
    ENOLINK,
    EPROTO,
    EOPNOTSUPP,
    ENOTRECOVERABLE,
    EOWNERDEAD,
];

#[cfg(target_vendor = "apple")]
const PLATFORM_ERRNOS: &[(i32, &str)] = errno_names![
    ENOTSUP,
    EPROCLIM,
    EBADRPC,
    ERPCMISMATCH,
    EPROGUNAVAIL,
    EPROGMISMATCH,
    EPROCUNAVAIL,
    EFTYPE,
    EAUTH,
    ENEEDAUTH,
    EPWROFF,
    EDEVERR,
    EBADEXEC,
    EBADARCH,
    ESHLIBVERS,
    EBADMACHO,
    ENOATTR,
    ENODATA,
    ENOSR,
    ENOSTR,
    ETIME,
    ENOPOLICY,
    EQFULL,
    ENOTCAPABLE,
];

#[cfg(any(target_os = "linux", target_os = "android"))]
const PLATFORM_ERRNOS: &[(i32, &str)] = errno_names![
    ECHRNG,
    EL2NSYNC,
    EL3HLT,
    EL3RST,
    ELNRNG,
    EUNATCH,
    ENOCSI,
    EL2HLT,
    EBADE,
    EBADR,
    EXFULL,
    ENOANO,
    EBADRQC,
    EBADSLT,
    EBFONT,
    ENOSTR,
    ENODATA,
    ETIME,
    ENOSR,
    ENONET,
    ENOPKG,
    EADV,
    ESRMNT,
    ECOMM,
    EDOTDOT,
    ENOTUNIQ,
    EBADFD,
    EREMCHG,
    ELIBACC,
    ELIBBAD,
    ELIBSCN,
    ELIBMAX,
    ELIBEXEC,
    ERESTART,
    ESTRPIPE,
    EUCLEAN,
    ENOTNAM,
    ENAVAIL,
    EISNAM,
    EREMOTEIO,
    ENOMEDIUM,
    EMEDIUMTYPE,
    ENOKEY,
    EKEYEXPIRED,
    EKEYREVOKED,
    EKEYREJECTED,
    ERFKILL,
    EHWPOISON,
];

#[cfg(not(any(target_vendor = "apple", target_os = "linux", target_os = "android")))]
const PLATFORM_ERRNOS: &[(i32, &str)] = &[];

fn errno_table() -> &'static [String] {
    static TABLE: std::sync::OnceLock<Vec<String>> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let names = COMMON_ERRNOS.iter().chain(PLATFORM_ERRNOS);
        let max = names.clone().map(|&(number, _)| number).max().unwrap_or(0);
        // Keep unnamed numbers in the array so its zsh indices match errno.
        let mut table: Vec<_> = (1..=max).map(|number| format!("E{number}")).collect();
        for &(number, name) in names {
            table[number as usize - 1] = name.to_owned();
        }
        table
    })
}

pub(crate) fn errnos() -> VarValue {
    VarValue::Array(errno_table().to_vec())
}

pub(crate) fn errno_number(name: &str) -> Option<i32> {
    errno_table()
        .iter()
        .position(|entry| entry == name)
        .map(|index| index as i32 + 1)
}

pub(crate) fn sysparams(shell: &Shell) -> VarValue {
    VarValue::Assoc(vec![
        ("pid".into(), std::process::id().to_string()),
        ("ppid".into(), unsafe { libc::getppid() }.to_string()),
        ("procsubstpid".into(), shell.last_procsubst_pid.to_string()),
    ])
}
