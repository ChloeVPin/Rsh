//! Interactive mode: a raw-mode line editor with history, basic completion
//! and prompt rendering.
//!
//! Job control is intentionally simple in this version: the terminal is put
//! back into its original mode around each command, and the shell ignores
//! SIGINT while foreground children run.

use crate::builtins;
use crate::exec::Flow;
use crate::prompt;
use crate::shell::{CompCandidate, Shell};
use std::collections::VecDeque;

struct TermMode {
    orig: libc::termios,
}

impl TermMode {
    fn restore(&self) {
        crate::builtins::write_fd(1, b"\x1b[?2004l");
        unsafe {
            libc::tcsetattr(0, libc::TCSADRAIN, &self.orig);
        }
    }
}

fn enable_raw() -> Option<TermMode> {
    if unsafe { libc::isatty(0) } != 1 {
        return None;
    }
    let mut orig: libc::termios = unsafe { std::mem::zeroed() };
    if unsafe { libc::tcgetattr(0, &mut orig) } != 0 {
        return None;
    }
    let mut raw = orig;
    raw.c_lflag &= !(libc::ICANON | libc::ECHO | libc::ISIG | libc::IEXTEN);
    raw.c_iflag &= !(libc::IXON | libc::ICRNL | libc::BRKINT | libc::INPCK | libc::ISTRIP);
    raw.c_cc[libc::VMIN] = 1;
    raw.c_cc[libc::VTIME] = 0;
    unsafe {
        libc::tcsetattr(0, libc::TCSANOW, &raw);
    }
    // Enable bracketed paste so pasted newlines are not executed.
    crate::builtins::write_fd(1, b"\x1b[?2004h");
    Some(TermMode { orig })
}

fn read_byte() -> Option<u8> {
    let mut b = 0u8;
    loop {
        let n = unsafe { libc::read(0, &mut b as *mut u8 as *mut libc::c_void, 1) };
        if n == 1 {
            return Some(b);
        }
        if n < 0 && std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted {
            continue;
        }
        return None;
    }
}

fn read_byte_timeout(ms: i32) -> Option<u8> {
    let mut pfd = libc::pollfd {
        fd: 0,
        events: libc::POLLIN,
        revents: 0,
    };
    let r = unsafe { libc::poll(&mut pfd, 1, ms) };
    if r > 0 {
        read_byte()
    } else {
        None
    }
}

fn read_char_with(first: u8, mut next: impl FnMut() -> Option<u8>) -> Option<char> {
    let len = if first < 0x80 {
        1
    } else if first >> 5 == 0b110 {
        2
    } else if first >> 4 == 0b1110 {
        3
    } else if first >> 3 == 0b11110 {
        4
    } else {
        1
    };
    let mut bytes = vec![first];
    for _ in 1..len {
        bytes.push(next()?);
    }
    std::str::from_utf8(&bytes).ok()?.chars().next()
}

#[derive(Debug, Clone, PartialEq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Tab,
    CtrlC,
    CtrlD,
    CtrlA,
    CtrlE,
    CtrlB,
    CtrlF,
    CtrlK,
    CtrlU,
    CtrlW,
    CtrlL,
    CtrlT,
    CtrlY,
    CtrlR,
    CtrlG,
    CtrlUnderscore,
    CtrlQ,
    CtrlP,
    CtrlN,
    AltDot,
    AltUnderscore,
    HistSearchBack,
    HistSearchFwd,
    KillWholeLine,
    AcceptAndHold,
    ExpandHistory,
    QuotedInsert,
    MenuComplete,
    ReverseMenuComplete,
    Redo,
    ForwardWord,
    BackwardWord,
    UpSearch,
    DownSearch,
    CapWord,
    UpWord,
    DownWord,
    TransposeWords,
    QuoteLine,
    Paste(String),
    SetMark,
    ExchangeMark,
    KillRegion,
    CopyRegion,
    DeleteCharOrList,
    CtrlS,
    CtrlX,
    ExpandWord,
    ExpandCmdPath,
    ExpandAlias,
    ViCmdMode,
    ViInsert,
    Beep,
    Redisplay,
    DigitArg(u32),
    MenuSelect,
    ExecuteNamedCmd,
    ExecuteLastNamedCmd,
    NegArg,
    UniversalArg,
    ArgumentBase,
    InferNextHistory,
    AcceptAndInferNextHistory,
    SplitLine,
    ForwardLine,
    BackwardLine,
    BufferStart,
    BufferEnd,
    MagicSpace,
    ViJoin,
    AcceptAndMenuComplete,
    WhatCursorPosition,
    SelectInWord,
    SelectAWord,
    SelectInBlankWord,
    SelectABlankWord,
    SelectInShellWord,
    SelectAShellWord,
    DescribeKeyBriefly,
    HistPatternSearchBack,
    CopyPrevShellWord,
    SelfInsertUnmeta,
    AltB,
    AltF,
    AltD,
    AltBackspace,
    Up,
    Down,
    Left,
    Right,
    Home,
    End,
    Delete,
    Esc,
    Unknown,
}

fn read_key() -> Option<Key> {
    read_key_with(|timeout| match timeout {
        Some(ms) => read_byte_timeout(ms),
        None => read_byte(),
    })
}

fn read_key_with(mut next: impl FnMut(Option<i32>) -> Option<u8>) -> Option<Key> {
    let b = next(None)?;
    Some(match b {
        b'\r' | b'\n' => Key::Enter,
        0x7f | 0x08 => Key::Backspace,
        b'\t' => Key::Tab,
        0x03 => Key::CtrlC,
        0x04 => Key::CtrlD,
        0x01 => Key::CtrlA,
        0x05 => Key::CtrlE,
        0x02 => Key::CtrlB,
        0x06 => Key::CtrlF,
        0x0b => Key::CtrlK,
        0x15 => Key::CtrlU,
        0x17 => Key::CtrlW,
        0x0c => Key::CtrlL,
        0x14 => Key::CtrlT,
        0x19 => Key::CtrlY,
        0x12 => Key::CtrlR,
        0x07 => Key::CtrlG,
        0x1f => Key::CtrlUnderscore,
        0x11 => Key::CtrlQ,
        0x00 => Key::SetMark,
        0x13 => Key::CtrlS,
        0x18 => Key::CtrlX,
        0x10 => Key::CtrlP,
        0x0e => Key::CtrlN,
        0x1b => {
            // Escape sequence.
            match next(Some(40)) {
                Some(b'b') => Key::AltB,
                Some(b'f') => Key::AltF,
                Some(b'd') => Key::AltD,
                Some(0x7f) | Some(0x08) => Key::AltBackspace,
                Some(b'.') => Key::AltDot,
                Some(d) if d.is_ascii_digit() => Key::DigitArg((d - b'0') as u32),
                Some(b'_') => Key::AltUnderscore,
                Some(b'-') => Key::NegArg,
                Some(b'[') => {
                    let mut seq = String::new();
                    loop {
                        match next(Some(40)) {
                            Some(b) => {
                                seq.push(b as char);
                                if b.is_ascii_alphabetic() || b == b'~' {
                                    break;
                                }
                            }
                            None => break,
                        }
                    }
                    match seq.as_str() {
                        "A" => Key::Up,
                        "B" => Key::Down,
                        "C" => Key::Right,
                        "D" => Key::Left,
                        "H" => Key::Home,
                        "F" => Key::End,
                        "3~" => Key::Delete,
                        "1~" | "7~" => Key::Home,
                        "4~" | "8~" => Key::End,
                        "200~" => {
                            let mut data: Vec<u8> = Vec::new();
                            let marker = b"\x1b[201~";
                            loop {
                                match next(None) {
                                    Some(b) => {
                                        data.push(b);
                                        if data.ends_with(marker) {
                                            data.truncate(data.len() - marker.len());
                                            break;
                                        }
                                    }
                                    None => break,
                                }
                            }
                            Key::Paste(crate::shell::bytes_to_string(&data))
                        }
                        _ => Key::Unknown,
                    }
                }
                Some(b'O') => match next(Some(40)) {
                    Some(b'A') => Key::Up,
                    Some(b'B') => Key::Down,
                    Some(b'C') => Key::Right,
                    Some(b'D') => Key::Left,
                    Some(b'H') => Key::Home,
                    Some(b'F') => Key::End,
                    _ => Key::Unknown,
                },
                None => Key::Esc,
                Some(_) => Key::Unknown,
            }
        }
        _ => match read_char_with(b, || next(None)) {
            Some(c) if !c.is_control() => Key::Char(c),
            _ => Key::Unknown,
        },
    })
}

pub fn key_name(k: &Key) -> String {
    match k {
        Key::Char(c) => format!("char:{c}"),
        Key::Enter => "enter".into(),
        Key::Backspace => "backspace".into(),
        Key::Tab => "tab".into(),
        Key::CtrlC => "ctrl-c".into(),
        Key::CtrlD => "ctrl-d".into(),
        Key::CtrlA => "ctrl-a".into(),
        Key::CtrlE => "ctrl-e".into(),
        Key::CtrlB => "ctrl-b".into(),
        Key::CtrlF => "ctrl-f".into(),
        Key::CtrlK => "ctrl-k".into(),
        Key::CtrlU => "ctrl-u".into(),
        Key::CtrlW => "ctrl-w".into(),
        Key::CtrlL => "ctrl-l".into(),
        Key::CtrlT => "ctrl-t".into(),
        Key::CtrlY => "ctrl-y".into(),
        Key::CtrlR => "ctrl-r".into(),
        Key::CtrlG => "ctrl-g".into(),
        Key::CtrlUnderscore => "ctrl-_".into(),
        Key::CtrlQ => "ctrl-q".into(),
        Key::CtrlP => "ctrl-p".into(),
        Key::CtrlN => "ctrl-n".into(),
        Key::AltDot => "alt-dot".into(),
        Key::AltUnderscore => "alt-_".into(),
        Key::HistSearchBack => "hist-search-back".into(),
        Key::HistSearchFwd => "hist-search-fwd".into(),
        Key::KillWholeLine => "kill-whole-line".into(),
        Key::AcceptAndHold => "accept-and-hold".into(),
        Key::ExpandHistory => "expand-history".into(),
        Key::QuotedInsert => "quoted-insert".into(),
        Key::MenuComplete => "menu-complete".into(),
        Key::ReverseMenuComplete => "reverse-menu-complete".into(),
        Key::Redo => "redo".into(),
        Key::ForwardWord => "forward-word".into(),
        Key::BackwardWord => "backward-word".into(),
        Key::UpSearch => "up-search".into(),
        Key::DownSearch => "down-search".into(),
        Key::CapWord => "cap-word".into(),
        Key::UpWord => "up-word".into(),
        Key::DownWord => "down-word".into(),
        Key::TransposeWords => "transpose-words".into(),
        Key::QuoteLine => "quote-line".into(),
        Key::Paste(_) => "paste".into(),
        Key::SetMark => "set-mark".into(),
        Key::ExchangeMark => "exchange-mark".into(),
        Key::KillRegion => "kill-region".into(),
        Key::CopyRegion => "copy-region".into(),
        Key::DeleteCharOrList => "delete-char-or-list".into(),
        Key::CtrlS => "ctrl-s".into(),
        Key::CtrlX => "ctrl-x".into(),
        Key::ExpandWord => "expand-word".into(),
        Key::ExpandCmdPath => "expand-cmd-path".into(),
        Key::ExpandAlias => "expand-alias".into(),
        Key::ViCmdMode => "vi-cmd-mode".into(),
        Key::ViInsert => "vi-insert".into(),
        Key::Beep => "beep".into(),
        Key::Redisplay => "redisplay".into(),
        Key::DigitArg(_) => "digit-argument".into(),
        Key::MenuSelect => "menu-select".into(),
        Key::ExecuteNamedCmd => "execute-named-cmd".into(),
        Key::ExecuteLastNamedCmd => "execute-last-named-cmd".into(),
        Key::NegArg => "neg-argument".into(),
        Key::UniversalArg => "universal-argument".into(),
        Key::ArgumentBase => "argument-base".into(),
        Key::InferNextHistory => "infer-next-history".into(),
        Key::AcceptAndInferNextHistory => "accept-and-infer-next-history".into(),
        Key::SplitLine => "split-line".into(),
        Key::ForwardLine => "forward-line".into(),
        Key::BackwardLine => "backward-line".into(),
        Key::BufferStart => "buffer-start".into(),
        Key::BufferEnd => "buffer-end".into(),
        Key::MagicSpace => "magic-space".into(),
        Key::ViJoin => "vi-join".into(),
        Key::AcceptAndMenuComplete => "accept-and-menu-complete".into(),
        Key::WhatCursorPosition => "what-cursor-position".into(),
        Key::SelectInWord => "select-in-word".into(),
        Key::SelectAWord => "select-a-word".into(),
        Key::SelectInBlankWord => "select-in-blank-word".into(),
        Key::SelectABlankWord => "select-a-blank-word".into(),
        Key::SelectInShellWord => "select-in-shell-word".into(),
        Key::SelectAShellWord => "select-a-shell-word".into(),
        Key::DescribeKeyBriefly => "describe-key-briefly".into(),
        Key::HistPatternSearchBack => "hist-pattern-search-back".into(),
        Key::CopyPrevShellWord => "copy-prev-shell-word".into(),
        Key::SelfInsertUnmeta => "self-insert-unmeta".into(),
        Key::AltB => "alt-b".into(),
        Key::AltF => "alt-f".into(),
        Key::AltD => "alt-d".into(),
        Key::AltBackspace => "alt-backspace".into(),
        Key::Up => "up".into(),
        Key::Down => "down".into(),
        Key::Left => "left".into(),
        Key::Right => "right".into(),
        Key::Home => "home".into(),
        Key::End => "end".into(),
        Key::Delete => "delete".into(),
        Key::Esc => "esc".into(),
        Key::Unknown => "unknown".into(),
    }
}

fn notation_unit(chars: &mut std::iter::Peekable<std::str::Chars>) -> Vec<u8> {
    let mut out = Vec::new();
    match chars.next() {
        Some('^') => {
            if let Some(n) = chars.next() {
                match n {
                    '?' => out.push(0x7f),
                    '[' => out.push(0x1b),
                    '\\' => out.push(0x1c),
                    '^' => out.push(0x1e),
                    '_' => out.push(0x1f),
                    other => out.push((other.to_ascii_uppercase() as u8) & 0x1f),
                }
            }
        }
        Some('\\') => match chars.next() {
            Some('e') | Some('E') => out.push(0x1b),
            Some('n') => out.push(b'\n'),
            Some('t') => out.push(b'\t'),
            Some('r') => out.push(b'\r'),
            Some('M') => {
                if chars.next() == Some('-') {
                    let unit = notation_unit(chars);
                    out.push(0x1b);
                    out.extend(unit);
                } else {
                    out.push(b'M');
                }
            }
            Some(other) => {
                let mut b = [0u8; 4];
                out.extend_from_slice(other.encode_utf8(&mut b).as_bytes());
            }
            None => out.push(b'\\'),
        },
        Some(other) => {
            let mut b = [0u8; 4];
            out.extend_from_slice(other.encode_utf8(&mut b).as_bytes());
        }
        None => {}
    }
    out
}

pub(crate) fn notation_bytes(s: &str) -> Vec<u8> {
    let mut chars = s.chars().peekable();
    let mut out = Vec::new();
    while chars.peek().is_some() {
        out.extend(notation_unit(&mut chars));
    }
    out
}

/// The default widget bound to an exact key sequence, from zsh's tables.
pub(crate) fn default_binding(map: Keymap, bytes: &[u8]) -> Option<&'static str> {
    let key = key_notation(bytes);
    let (_, rows) = crate::zle_defaults::DEFAULT_BINDINGS
        .iter()
        .find(|(name, _)| *name == map.name())?;
    rows.iter()
        .find(|(range, text, _, _)| !*range && *text == key)
        .map(|(_, _, widget, _)| *widget)
}

/// Name one byte the way zsh's bindztrdup does (before the final dquoting).
fn bind_name(byte: u8) -> String {
    let mut named = String::new();
    let mut c = byte;
    if c & 0x80 != 0 {
        named.push_str("\\M-");
        c &= 0x7f;
    }
    if c < 32 || c == 0x7f {
        named.push('^');
        c ^= 64;
    }
    if c == b'\\' || c == b'^' {
        named.push('\\');
    }
    named.push(c as char);
    named
}

/// zsh's dquotedztrdup: wrap in quotes, pairing backslashes and escaping
/// `"`, `$` and backtick.
fn dquote_body(named: &str) -> String {
    let mut result = String::new();
    let mut pending = false;
    for c in named.chars() {
        match c {
            '\\' => {
                if pending {
                    result.push('\\');
                }
                result.push('\\');
                pending = true;
            }
            '"' | '$' | '`' => {
                if pending {
                    result.push('\\');
                }
                result.push('\\');
                result.push(c);
                pending = false;
            }
            _ => {
                result.push(c);
                pending = false;
            }
        }
    }
    if pending {
        result.push('\\');
    }
    result
}

pub(crate) fn key_notation(bytes: &[u8]) -> String {
    // Mirrors zsh: bindztrdup() names the bytes, then dquotedztrdup() quotes.
    let named: String = bytes.iter().map(|b| bind_name(*b)).collect();
    format!("\"{}\"", dquote_body(&named))
}

/// Notation for a meta (ESC-prefixed) key, as zsh prints `\M-x`.
pub(crate) fn meta_notation(c: u8) -> String {
    let named = format!("\\M-{}", bind_name(c));
    format!("\"{}\"", dquote_body(&named))
}

/// Notation for a raw input sequence, using zsh's meta form for ESC + char.
pub(crate) fn binding_notation(bytes: &[u8]) -> String {
    match bytes {
        [0x1b, c] => meta_notation(*c),
        _ => key_notation(bytes),
    }
}

fn keymap_widgets(
    shell: &Shell,
    m: crate::shell::KeymapRef,
) -> Option<&std::collections::BTreeMap<Vec<u8>, String>> {
    match m {
        crate::shell::KeymapRef::Standard(s) => shell.keybindings.get(&s),
        crate::shell::KeymapRef::Extra(i) => shell.extra_keymaps.get(i).map(|k| &k.widgets),
    }
}

fn keymap_strings(
    shell: &Shell,
    m: crate::shell::KeymapRef,
) -> Option<&std::collections::BTreeMap<Vec<u8>, String>> {
    match m {
        crate::shell::KeymapRef::Standard(s) => shell.string_bindings.get(&s),
        crate::shell::KeymapRef::Extra(i) => shell.extra_keymaps.get(i).map(|k| &k.strings),
    }
}

fn keymap_widget_binding(
    shell: &Shell,
    m: crate::shell::KeymapRef,
    bytes: &[u8],
) -> Option<String> {
    keymap_widgets(shell, m)
        .and_then(|keys| keys.get(bytes))
        .cloned()
}

fn keymap_string_binding(
    shell: &Shell,
    m: crate::shell::KeymapRef,
    bytes: &[u8],
) -> Option<String> {
    keymap_strings(shell, m)
        .and_then(|keys| keys.get(bytes))
        .cloned()
}

fn keymap_default_widget(m: crate::shell::KeymapRef, bytes: &[u8]) -> Option<&'static str> {
    match m {
        crate::shell::KeymapRef::Standard(s) => s.default_widget(bytes),
        crate::shell::KeymapRef::Extra(_) => None,
    }
}

fn keymap_sequences(m: crate::shell::KeymapRef) -> &'static [(&'static [u8], &'static str)] {
    match m {
        crate::shell::KeymapRef::Standard(s) => s.sequences(),
        crate::shell::KeymapRef::Extra(_) => &[],
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum Keymap {
    Emacs,
    ViInsert,
    ViCommand,
    ViOpp,
    Visual,
    Isearch,
    Command,
    Safe,
}

impl Keymap {
    pub(crate) fn main(shell: &Shell) -> Self {
        if shell.vi_mode {
            Self::ViInsert
        } else {
            Self::Emacs
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Emacs => "emacs",
            Self::ViInsert => "viins",
            Self::ViCommand => "vicmd",
            Self::ViOpp => "viopp",
            Self::Visual => "visual",
            Self::Isearch => "isearch",
            Self::Command => "command",
            Self::Safe => ".safe",
        }
    }

    fn sequences(self) -> &'static [(&'static [u8], &'static str)] {
        match self {
            Self::Emacs => EMACS_SEQUENCES,
            Self::ViCommand => VI_COMMAND_SEQUENCES,
            Self::Command => COMMAND_SEQUENCES,
            Self::ViOpp => VI_OPP_SEQUENCES,
            _ => &[],
        }
    }

    pub(crate) fn default_widget(self, bytes: &[u8]) -> Option<&'static str> {
        if let Some((_, widget)) = self.sequences().iter().find(|(seq, _)| *seq == bytes) {
            return Some(widget);
        }
        match self {
            Self::Safe => return safe_widget(bytes),
            Self::Isearch | Self::Command | Self::ViOpp | Self::Visual => return None,
            _ => {}
        }
        let vi = self != Self::Emacs;
        Some(match bytes {
            b"\n" | b"\r" => "accept-line",
            b"\x0c" => "clear-screen",
            b"\x1b[A" | b"\x1bOA" => "up-line-or-history",
            b"\x1b[B" | b"\x1bOB" => "down-line-or-history",
            b"\x1b[C" | b"\x1bOC" => {
                if vi {
                    "vi-forward-char"
                } else {
                    "forward-char"
                }
            }
            b"\x1b[D" | b"\x1bOD" => {
                if vi {
                    "vi-backward-char"
                } else {
                    "backward-char"
                }
            }
            b"\x1b[200~" => "bracketed-paste",
            _ => {
                return match self {
                    Self::Emacs => emacs_widget(bytes),
                    Self::ViCommand => vi_command_widget(bytes),
                    Self::ViInsert => vi_insert_widget(bytes),
                    _ => None,
                }
            }
        })
    }
}

/// `.safe` is the fallback keymap: every key self-inserts except Enter.
fn safe_widget(bytes: &[u8]) -> Option<&'static str> {
    if bytes == b"\n" || bytes == b"\r" {
        return Some("accept-line");
    }
    let text = std::str::from_utf8(bytes).ok()?;
    let mut chars = text.chars();
    (chars.next().is_some() && chars.next().is_none()).then_some("self-insert")
}

const EMACS_SEQUENCES: &[(&[u8], &str)] = &[
    (b"\x18\x02", "vi-match-bracket"),
    (b"\x18\x06", "vi-find-next-char"),
    (b"\x18\n", "vi-join"),
    (b"\x18\x0b", "kill-buffer"),
    (b"\x18\x0e", "infer-next-history"),
    (b"\x18\x0f", "overwrite-mode"),
    (b"\x18\x15", "undo"),
    (b"\x18\x16", "vi-cmd-mode"),
    (b"\x18\x18", "exchange-point-and-mark"),
    (b"\x18*", "expand-word"),
    (b"\x18=", "what-cursor-position"),
    (b"\x18G", "list-expand"),
    (b"\x18g", "list-expand"),
    (b"\x18r", "history-incremental-search-backward"),
    (b"\x18s", "history-incremental-search-forward"),
    (b"\x18u", "undo"),
];

const VI_COMMAND_SEQUENCES: &[(&[u8], &str)] = &[
    (b"gg", "beginning-of-buffer-or-history"),
    (b"ga", "what-cursor-position"),
    (b"gE", "vi-backward-blank-word-end"),
    (b"ge", "vi-backward-word-end"),
    (b"gU", "vi-up-case"),
    (b"gu", "vi-down-case"),
    (b"g~", "vi-oper-swap-case"),
];

/// The `command` keymap reads a widget name; it overrides a few main keys.
const COMMAND_SEQUENCES: &[(&[u8], &str)] = &[
    (b"\x07", "send-break"),
    (b"\n", "accept-line"),
    (b"\r", "accept-line"),
];

/// Operator-pending text objects.
const VI_OPP_SEQUENCES: &[(&[u8], &str)] = &[
    (b"iw", "select-in-word"),
    (b"aw", "select-a-word"),
    (b"iW", "select-in-blank-word"),
    (b"aW", "select-a-blank-word"),
    (b"ia", "select-in-shell-word"),
    (b"aa", "select-a-shell-word"),
];

fn self_insert(bytes: &[u8]) -> Option<&'static str> {
    let mut chars = std::str::from_utf8(bytes).ok()?.chars();
    (chars.next().is_some_and(|ch| !ch.is_control()) && chars.next().is_none())
        .then_some("self-insert")
}

fn emacs_widget(bytes: &[u8]) -> Option<&'static str> {
    Some(match bytes {
        b"\x00" => "set-mark-command",
        b"\x01" => "beginning-of-line",
        b"\x02" => "backward-char",
        b"\x04" => "delete-char-or-list",
        b"\x05" => "end-of-line",
        b"\x06" => "forward-char",
        b"\x07" => "send-break",
        b"\x08" | b"\x7f" => "backward-delete-char",
        b"\t" => "expand-or-complete",
        b"\x0b" => "kill-line",
        b"\x0e" => "down-line-or-history",
        b"\x0f" => "accept-line-and-down-history",
        b"\x10" => "up-line-or-history",
        b"\x11" => "push-line",
        b"\x12" => "history-incremental-search-backward",
        b"\x13" => "history-incremental-search-forward",
        b"\x14" => "transpose-chars",
        b"\x15" => "kill-whole-line",
        b"\x16" => "quoted-insert",
        b"\x17" => "backward-kill-word",
        b"\x19" => "yank",
        b"\x1f" => "undo",
        b"\x1b\x04" => "list-choices",
        b"\x1b\x07" => "send-break",
        b"\x1b\x08" | b"\x1b\x7f" => "backward-kill-word",
        b"\x1b\t" | b"\x1b\n" | b"\x1b\r" => "self-insert-unmeta",
        b"\x1b\x0c" => "clear-screen",
        b"\x1b\x1f" => "copy-prev-word",
        b"\x1b " | b"\x1b!" => "expand-history",
        b"\x1b\"" => "quote-region",
        b"\x1b$" | b"\x1bS" | b"\x1bs" => "spell-word",
        b"\x1b'" => "quote-line",
        b"\x1b-" => "neg-argument",
        b"\x1b." | b"\x1b_" => "insert-last-word",
        b"\x1b<" => "beginning-of-buffer-or-history",
        b"\x1b>" => "end-of-buffer-or-history",
        b"\x1b?" => "which-command",
        b"\x1bA" | b"\x1ba" => "accept-and-hold",
        b"\x1bB" | b"\x1bb" => "backward-word",
        b"\x1bC" | b"\x1bc" => "capitalize-word",
        b"\x1bD" | b"\x1bd" => "kill-word",
        b"\x1bF" | b"\x1bf" => "forward-word",
        b"\x1bG" | b"\x1bg" => "get-line",
        b"\x1bH" | b"\x1bh" => "run-help",
        b"\x1bL" | b"\x1bl" => "down-case-word",
        b"\x1bN" | b"\x1bn" => "history-search-forward",
        b"\x1bP" | b"\x1bp" => "history-search-backward",
        b"\x1bQ" | b"\x1bq" => "push-line",
        b"\x1bT" | b"\x1bt" => "transpose-words",
        b"\x1bU" | b"\x1bu" => "up-case-word",
        b"\x1bW" | b"\x1bw" => "copy-region-as-kill",
        b"\x1bx" => "execute-named-cmd",
        b"\x1by" => "yank-pop",
        b"\x1bz" => "execute-last-named-cmd",
        b"\x1b|" => "vi-goto-column",
        [0x1b, b'0'..=b'9'] => "digit-argument",
        _ => return self_insert(bytes),
    })
}

fn vi_command_widget(bytes: &[u8]) -> Option<&'static str> {
    Some(match bytes {
        b"\x04" | b"=" => "list-choices",
        b"\x07" => "list-expand",
        b"\x08" | b"\x7f" | b"h" => "vi-backward-char",
        b"\x0e" => "down-history",
        b"\x10" => "up-history",
        b"\x12" => "redo",
        b"\x1b" => "beep",
        b" " | b"l" => "vi-forward-char",
        b"\"" => "vi-set-buffer",
        b"#" => "pound-insert",
        b"$" => "vi-end-of-line",
        b"%" => "vi-match-bracket",
        b"'" => "vi-goto-mark-line",
        b"+" => "vi-down-line-or-history",
        b"," => "vi-rev-repeat-find",
        b"-" => "vi-up-line-or-history",
        b"." => "vi-repeat-change",
        b"/" => "vi-history-search-backward",
        b"0" => "vi-digit-or-beginning-of-line",
        [b'1'..=b'9'] => "digit-argument",
        b":" => "execute-named-cmd",
        b";" => "vi-repeat-find",
        b"<" => "vi-unindent",
        b">" => "vi-indent",
        b"?" => "vi-history-search-forward",
        b"A" => "vi-add-eol",
        b"B" => "vi-backward-blank-word",
        b"C" => "vi-change-eol",
        b"D" => "vi-kill-eol",
        b"E" => "vi-forward-blank-word-end",
        b"F" => "vi-find-prev-char",
        b"G" => "vi-fetch-history",
        b"I" => "vi-insert-bol",
        b"J" => "vi-join",
        b"N" => "vi-rev-repeat-search",
        b"O" => "vi-open-line-above",
        b"P" => "vi-put-before",
        b"R" => "vi-replace",
        b"S" => "vi-change-whole-line",
        b"T" => "vi-find-prev-char-skip",
        b"V" => "visual-line-mode",
        b"W" => "vi-forward-blank-word",
        b"X" => "vi-backward-delete-char",
        b"Y" => "vi-yank-whole-line",
        b"^" => "vi-first-non-blank",
        b"`" => "vi-goto-mark",
        b"a" => "vi-add-next",
        b"b" => "vi-backward-word",
        b"c" => "vi-change",
        b"d" => "vi-delete",
        b"e" => "vi-forward-word-end",
        b"f" => "vi-find-next-char",
        b"i" => "vi-insert",
        b"j" => "down-line-or-history",
        b"k" => "up-line-or-history",
        b"m" => "vi-set-mark",
        b"n" => "vi-repeat-search",
        b"o" => "vi-open-line-below",
        b"p" => "vi-put-after",
        b"r" => "vi-replace-chars",
        b"s" => "vi-substitute",
        b"t" => "vi-find-next-char-skip",
        b"u" => "undo",
        b"v" => "visual-mode",
        b"w" => "vi-forward-word",
        b"x" => "vi-delete-char",
        b"y" => "vi-yank",
        b"|" => "vi-goto-column",
        b"~" => "vi-swap-case",
        _ => return None,
    })
}

fn vi_insert_widget(bytes: &[u8]) -> Option<&'static str> {
    Some(match bytes {
        b"\x04" => "list-choices",
        b"\x07" => "list-expand",
        b"\x08" | b"\x7f" => "vi-backward-delete-char",
        b"\t" => "expand-or-complete",
        b"\x11" | b"\x16" => "vi-quoted-insert",
        b"\x12" => "redisplay",
        b"\x15" => "vi-kill-line",
        b"\x17" => "vi-backward-kill-word",
        b"\x1b" => "vi-cmd-mode",
        [1..=3 | 5..=6 | 11 | 14..=16 | 19..=20 | 25..=26 | 28..=31] => "self-insert",
        _ => return self_insert(bytes),
    })
}

pub fn widget_to_key(w: &str) -> Option<Key> {
    Some(match w {
        "accept-line" => Key::Enter,
        "backward-delete-char" => Key::Backspace,
        "delete-char" => Key::Delete,
        "backward-char" => Key::Left,
        "forward-char" => Key::Right,
        "beginning-of-line" => Key::Home,
        "end-of-line" => Key::End,
        "kill-line" => Key::CtrlK,
        "backward-kill-line" => Key::CtrlU,
        "backward-kill-word" => Key::CtrlW,
        "kill-word" => Key::AltD,
        "yank" => Key::CtrlY,
        "up-line-or-history" => Key::Up,
        "down-line-or-history" => Key::Down,
        "history-incremental-search-backward" => Key::CtrlR,
        "expand-or-complete" | "complete-word" | "list-choices" => Key::Tab,
        "clear-screen" => Key::CtrlL,
        "undo" => Key::CtrlUnderscore,
        "transpose-chars" => Key::CtrlT,
        "history-search-backward" => Key::HistSearchBack,
        "history-search-forward" => Key::HistSearchFwd,
        "up-line-or-search" => Key::UpSearch,
        "down-line-or-search" => Key::DownSearch,
        "kill-whole-line" => Key::KillWholeLine,
        "capitalize-word" => Key::CapWord,
        "up-case-word" => Key::UpWord,
        "down-case-word" => Key::DownWord,
        "transpose-words" => Key::TransposeWords,
        "quote-line" => Key::QuoteLine,
        "accept-and-hold" => Key::AcceptAndHold,
        "expand-history" => Key::ExpandHistory,
        "quoted-insert" => Key::QuotedInsert,
        "menu-complete" => Key::MenuComplete,
        "reverse-menu-complete" => Key::ReverseMenuComplete,
        "redo" => Key::Redo,
        "forward-word" => Key::ForwardWord,
        "backward-word" => Key::BackwardWord,
        "insert-last-word" => Key::AltDot,
        "copy-prev-word" => Key::AltUnderscore,
        "push-line" | "push-line-or-edit" => Key::CtrlQ,
        "set-mark-command" => Key::SetMark,
        "exchange-point-and-mark" => Key::ExchangeMark,
        "kill-region" => Key::KillRegion,
        "copy-region-as-kill" => Key::CopyRegion,
        "delete-char-or-list" => Key::DeleteCharOrList,
        "history-incremental-search-forward" => Key::CtrlS,
        "expand-word" => Key::ExpandWord,
        "expand-cmd-path" => Key::ExpandCmdPath,
        "expand-alias" => Key::ExpandAlias,
        "vi-cmd-mode" => Key::ViCmdMode,
        "vi-insert" => Key::ViInsert,
        "beep" => Key::Beep,
        "undefined-key" => Key::Unknown,
        "redisplay" => Key::Redisplay,
        "menu-select" => Key::MenuSelect,
        "execute-named-cmd" => Key::ExecuteNamedCmd,
        "execute-last-named-cmd" => Key::ExecuteLastNamedCmd,
        "neg-argument" => Key::NegArg,
        "universal-argument" => Key::UniversalArg,
        "argument-base" => Key::ArgumentBase,
        "infer-next-history" => Key::InferNextHistory,
        "accept-and-infer-next-history" => Key::AcceptAndInferNextHistory,
        "history-beginning-search-backward" => Key::HistSearchBack,
        "up-history" => Key::Up,
        "down-history" => Key::Down,
        "beginning-of-buffer-or-history" => Key::BufferStart,
        "end-of-buffer-or-history" => Key::BufferEnd,
        "split-line" => Key::SplitLine,
        "forward-line" => Key::ForwardLine,
        "backward-line" => Key::BackwardLine,
        "magic-space" => Key::MagicSpace,
        "vi-join" => Key::ViJoin,
        "accept-and-menu-complete" => Key::AcceptAndMenuComplete,
        "what-cursor-position" => Key::WhatCursorPosition,
        "select-in-word" => Key::SelectInWord,
        "select-a-word" => Key::SelectAWord,
        "select-in-blank-word" => Key::SelectInBlankWord,
        "select-a-blank-word" => Key::SelectABlankWord,
        "select-in-shell-word" => Key::SelectInShellWord,
        "select-a-shell-word" => Key::SelectAShellWord,
        "describe-key-briefly" => Key::DescribeKeyBriefly,
        "history-incremental-pattern-search-backward" => Key::HistPatternSearchBack,
        "copy-prev-shell-word" => Key::CopyPrevShellWord,
        "self-insert-unmeta" => Key::SelfInsertUnmeta,
        "history-beginning-search-forward" => Key::HistSearchFwd,
        _ => return None,
    })
}

fn write_all(s: &str) {
    builtins::write_fd(1, &crate::shell::string_to_bytes(s));
}

/// Visible width of a prompt: skips ANSI escape sequences.
fn display_width(s: &str) -> usize {
    let mut w = 0;
    let mut chars = s.chars().peekable();
    while let Some(c) = chars.next() {
        if c == '\x1b' {
            if chars.peek() == Some(&'[') {
                chars.next();
                while let Some(&d) = chars.peek() {
                    chars.next();
                    if d.is_ascii_alphabetic() {
                        break;
                    }
                }
            }
            continue;
        }
        if c == '\n' {
            w = 0;
            continue;
        }
        w += char_width(c);
    }
    w
}

/// Terminal cell width of a character (0 combining, 2 wide, else 1).
fn char_width(c: char) -> usize {
    let u = c as u32;
    if (0x0300..=0x036F).contains(&u)
        || (0x1AB0..=0x1AFF).contains(&u)
        || (0x200B..=0x200F).contains(&u)
        || (0x20D0..=0x20FF).contains(&u)
        || (0xFE00..=0xFE0F).contains(&u)
        || (0xFE20..=0xFE2F).contains(&u)
        || (0x1F3FB..=0x1F3FF).contains(&u)
    {
        return 0;
    }
    if (0x1100..=0x115F).contains(&u)
        || (0x2E80..=0xA4CF).contains(&u)
        || (0xAC00..=0xD7A3).contains(&u)
        || (0xF900..=0xFAFF).contains(&u)
        || (0xFE30..=0xFE4F).contains(&u)
        || (0xFF00..=0xFF60).contains(&u)
        || (0xFFE0..=0xFFE6).contains(&u)
        || (0x1F300..=0x1F64F).contains(&u)
        || (0x1F900..=0x1F9FF).contains(&u)
        || (0x20000..=0x3FFFD).contains(&u)
    {
        return 2;
    }
    1
}

struct Menu {
    start: usize,
    candidates: Vec<CompCandidate>,
    selected: Option<usize>,
}

struct KeyInput {
    key: Key,
    bytes: Vec<u8>,
    widget: Option<String>,
    /// The replacement text when the sequence is a `bindkey -s` binding.
    text: Option<String>,
    mapped: bool,
}

struct Editor<'a> {
    shell: &'a mut Shell,
    buf: Vec<char>,
    cursor: usize,
    hist_index: Option<usize>,
    saved_line: Vec<char>,
    undo: Vec<(Vec<char>, usize)>,
    redo: Vec<(Vec<char>, usize)>,
    pending_insert: String,
    comp_list_mode: String,
    current_key: String,
    ps2: String,
    mark: Option<usize>,
    arg: Option<i64>,
    arg_base: u32,
    arg_fresh: bool,
    replace_mode: bool,
    vi_last_search: Option<(String, bool)>,
    menu_select: bool,
    queued_key: Option<Key>,
    unread_keys: VecDeque<u8>,
    vi_last_find: Option<(char, bool, bool)>,
    menu: Option<Menu>,
    vi_command: bool,
    vi_visual: bool,
    in_search: bool,
    reading_command: bool,
    keymap_override: Option<String>,
    vi_pending: Option<char>,
    vi_count: usize,
}

impl<'a> Editor<'a> {
    fn new(shell: &'a mut Shell) -> Self {
        Editor {
            shell,
            buf: Vec::new(),
            cursor: 0,
            hist_index: None,
            saved_line: Vec::new(),
            undo: Vec::new(),
            redo: Vec::new(),
            pending_insert: String::new(),
            comp_list_mode: "yes".to_string(),
            current_key: String::new(),
            ps2: "> ".to_string(),
            mark: None,
            arg: None,
            arg_base: 10,
            arg_fresh: false,
            replace_mode: false,
            vi_last_search: None,
            menu_select: false,
            queued_key: None,
            unread_keys: VecDeque::new(),
            vi_last_find: None,
            menu: None,
            vi_command: false,
            vi_visual: false,
            in_search: false,
            reading_command: false,
            keymap_override: None,
            vi_pending: None,
            vi_count: 0,
        }
    }

    fn line(&self) -> String {
        self.buf.iter().collect()
    }

    fn colorize(&self, display: &str) -> String {
        let spec = match self
            .shell
            .get_var("ZLS_COLORS")
            .or_else(|| self.shell.get_var("ZLS_COLOURS"))
        {
            Some(v) => v.value.as_scalar(),
            None => return display.to_string(),
        };
        let path = display.split(" -- ").next().unwrap_or(display);
        let key = match std::fs::symlink_metadata(crate::shell::string_to_os(path)) {
            Ok(md) if md.file_type().is_symlink() => "ln",
            Ok(md) if md.is_dir() => "di",
            Ok(md)
                if {
                    use std::os::unix::fs::PermissionsExt;
                    md.permissions().mode() & 0o111 != 0 && md.is_file()
                } =>
            {
                "ex"
            }
            Ok(_) => "fi",
            Err(_) => "no",
        };
        let mut color = None;
        for part in spec.split(':') {
            if let Some((k, v)) = part.split_once('=') {
                if k == key {
                    color = Some(v.to_string());
                    break;
                }
            }
        }
        let color = match color {
            Some(c) => c,
            None if spec.is_empty() => match key {
                "di" => "32".to_string(),
                "ln" => "36".to_string(),
                "ex" => "32".to_string(),
                _ => String::new(),
            },
            None => String::new(),
        };
        if color.is_empty() || color == "0" {
            display.to_string()
        } else {
            format!("\x1b[{}m{}\x1b[0m", color, display)
        }
    }

    fn keymap(&self) -> Keymap {
        if self.reading_command {
            return Keymap::Command;
        }
        if self.in_search {
            return Keymap::Isearch;
        }
        if self.shell.vi_mode && self.vi_command {
            if self.vi_pending.is_some() {
                Keymap::ViOpp
            } else if self.vi_visual {
                Keymap::Visual
            } else {
                Keymap::ViCommand
            }
        } else {
            Keymap::main(self.shell)
        }
    }

    /// The active keymap and its fallback chain, following `zle -K`
    /// overrides and links created by `bindkey -N`/`-A`.
    fn keymap_chain(&self) -> Vec<crate::shell::KeymapRef> {
        use crate::shell::KeymapRef;
        let mut current = self
            .keymap_override
            .as_ref()
            .and_then(|name| self.shell.keymap_names.get(name).copied())
            .unwrap_or(KeymapRef::Standard(self.keymap()));
        let mut chain = vec![current];
        while chain.len() < 8 {
            let next: Option<KeymapRef> = match current {
                KeymapRef::Standard(Keymap::Isearch) | KeymapRef::Standard(Keymap::Command) => {
                    self.shell.keymap_names.get("main").copied()
                }
                KeymapRef::Standard(Keymap::ViOpp) | KeymapRef::Standard(Keymap::Visual) => {
                    self.shell.keymap_names.get("vicmd").copied()
                }
                KeymapRef::Standard(_) => None,
                KeymapRef::Extra(i) => self.shell.extra_keymaps[i].fallback,
            };
            match next {
                Some(n) if !chain.contains(&n) => {
                    chain.push(n);
                    current = n;
                }
                _ => break,
            }
        }
        chain
    }

    fn input_byte(&mut self, timeout: Option<i32>) -> Option<u8> {
        self.unread_keys.pop_front().or_else(|| match timeout {
            Some(ms) => read_byte_timeout(ms),
            None => read_byte(),
        })
    }

    fn read_input(&mut self, expand_strings: bool) -> Option<KeyInput> {
        // zsh's KEYTIMEOUT is in hundredths of a second (default 40).
        let key_timeout = self
            .shell
            .get_str("KEYTIMEOUT")
            .trim()
            .parse::<i32>()
            .ok()
            .filter(|t| *t >= 0)
            .unwrap_or(40)
            * 10;
        loop {
            let mut bytes = Vec::with_capacity(6);
            let mut key = read_key_with(|timeout| {
                let timeout = timeout.map(|_| key_timeout);
                let byte = self.input_byte(timeout)?;
                if bytes.as_slice() != b"\x1b[200~" {
                    bytes.push(byte);
                }
                Some(byte)
            })?;
            let decoded_len = bytes.len();
            let maps = self.keymap_chain();
            let resolve =
                |bytes: &[u8], shell: &Shell| -> Option<(Option<String>, Option<String>, bool)> {
                    // A local keymap entry (even a default one) hides the same
                    // sequence in the keymap it falls back to.
                    for m in &maps {
                        if let Some(text) = keymap_string_binding(shell, *m, bytes) {
                            return Some((None, Some(text), true));
                        }
                        if let Some(widget) = keymap_widget_binding(shell, *m, bytes) {
                            return Some((Some(widget), None, true));
                        }
                        if let Some(widget) = keymap_default_widget(*m, bytes) {
                            return Some((Some(widget.to_string()), None, false));
                        }
                    }
                    None
                };
            let matched = |bytes: &[u8], shell: &Shell| resolve(bytes, shell).is_some();
            let has_longer = |bytes: &[u8], shell: &Shell| {
                let extends = |seq: &[u8]| seq.len() > bytes.len() && seq.starts_with(bytes);
                maps.iter().any(|m| {
                    keymap_sequences(*m).iter().any(|(seq, _)| extends(seq))
                        || keymap_widgets(shell, *m)
                            .is_some_and(|keys| keys.keys().any(|seq| extends(seq)))
                        || keymap_strings(shell, *m)
                            .is_some_and(|keys| keys.keys().any(|seq| extends(seq)))
                })
            };
            let mut longest = matched(&bytes, self.shell).then_some(bytes.len());
            while has_longer(&bytes, self.shell) {
                let Some(byte) = self.input_byte(longest.map(|_| key_timeout)) else {
                    break;
                };
                bytes.push(byte);
                if matched(&bytes, self.shell) {
                    longest = Some(bytes.len());
                }
            }
            let mut keep = longest.unwrap_or(bytes.len());
            let mut resolved = resolve(&bytes[..keep], self.shell);
            if resolved.is_none() {
                // No binding for the whole sequence: use the longest bound
                // prefix and leave the rest for the next read (zsh does this
                // for ESC in vi insert mode, for example).
                for len in (1..keep).rev() {
                    if let Some(binding) = resolve(&bytes[..len], self.shell) {
                        keep = len;
                        resolved = Some(binding);
                        break;
                    }
                }
            }
            if keep < bytes.len() {
                for byte in bytes.drain(keep..).rev() {
                    self.unread_keys.push_front(byte);
                }
            }
            if let Some((_, Some(text), _)) = &resolved {
                let text = text.clone();
                if expand_strings {
                    // String bindings are pushed back and processed as input.
                    for byte in text.bytes().rev() {
                        self.unread_keys.push_front(byte);
                    }
                    continue;
                }
                return Some(KeyInput {
                    key: Key::Unknown,
                    bytes,
                    widget: None,
                    text: Some(text),
                    mapped: true,
                });
            }
            let (widget, mut mapped) = match resolved {
                Some((widget, _, custom)) => (widget, custom),
                None => (None, false),
            };
            if mapped || key == Key::Unknown || bytes.len() != decoded_len {
                if let Some(action) = widget.as_deref().and_then(widget_to_key) {
                    key = action;
                    // Text objects are consumed by the vi operator-pending path.
                    mapped = !matches!(
                        key,
                        Key::SelectInWord
                            | Key::SelectAWord
                            | Key::SelectInBlankWord
                            | Key::SelectABlankWord
                            | Key::SelectInShellWord
                            | Key::SelectAShellWord
                    );
                } else if bytes.len() != decoded_len {
                    key = Key::Unknown;
                }
            }
            return Some(KeyInput {
                key,
                bytes,
                widget,
                text: None,
                mapped,
            });
        }
    }

    fn describe_key_briefly(&mut self) {
        write_all("\nDescribe key briefly: _");
        if let Some(input) = self.read_input(false) {
            let keys = key_notation(&input.bytes);
            let description = match input.text {
                Some(text) => key_notation(text.as_bytes()),
                None => input.widget.unwrap_or_else(|| "undefined-key".into()),
            };
            write_all(&format!("\r\x1b[K{keys} is {description}\n"));
        } else {
            write_all("\r\x1b[K");
        }
    }

    fn redraw(&self, prompt: &str, prompt_width: usize) {
        let mut s = String::new();
        s.push('\r');
        s.push_str("\x1b[K");
        let lines: Vec<String> = self
            .buf
            .iter()
            .collect::<String>()
            .split('\n')
            .map(|x| x.to_string())
            .collect();
        for (i, line) in lines.iter().enumerate() {
            if i == 0 {
                s.push_str(prompt);
            } else {
                s.push('\n');
                s.push_str(&self.ps2);
            }
            s.push_str(line);
            s.push_str("\x1b[K");
        }
        // Reposition the cursor: count lines/columns before it.
        let mut cl = 0usize;
        let mut col = 0usize;
        for c in &self.buf[..self.cursor] {
            if *c == '\n' {
                cl += 1;
                col = 0;
            } else {
                col += char_width(*c);
            }
        }
        let total = lines.len() - 1;
        if cl < total {
            s.push_str(&format!("\x1b[{}A", total - cl));
        }
        s.push('\r');
        let base = if cl == 0 {
            prompt_width
        } else {
            display_width(&self.ps2)
        };
        let target = base + col;
        if target > 0 {
            s.push_str(&format!("\x1b[{target}C"));
        }
        write_all(&s);
    }

    fn snapshot(&mut self) {
        if self.undo.len() >= 200 {
            self.undo.remove(0);
        }
        self.redo.clear();
        self.undo.push((self.buf.clone(), self.cursor));
    }

    fn undo(&mut self) {
        if let Some((b, c)) = self.undo.pop() {
            self.redo.push((self.buf.clone(), self.cursor));
            self.buf = b;
            self.cursor = c;
        }
    }

    fn redo(&mut self) {
        if let Some((b, c)) = self.redo.pop() {
            self.undo.push((self.buf.clone(), self.cursor));
            self.buf = b;
            self.cursor = c;
        }
    }

    fn menu_apply(&mut self) {
        if let Some(menu) = &self.menu {
            let Some(index) = menu.selected else {
                return;
            };
            let cand = &menu.candidates[index].insert;
            let start = menu.start;
            self.buf.splice(start..self.cursor, cand.chars());
            self.cursor = start + cand.chars().count();
        }
    }

    fn menu_step(&mut self, forward: bool) {
        if let Some(menu) = &mut self.menu {
            let n = menu.candidates.len();
            menu.selected = Some(match (menu.selected, forward) {
                (Some(index), true) => (index + 1) % n,
                (Some(index), false) => (index + n - 1) % n,
                (None, true) => 0,
                (None, false) => n - 1,
            });
        }
        self.menu_apply();
    }

    fn accept_and_menu_complete(&mut self) {
        if !self
            .menu
            .as_ref()
            .is_some_and(|menu| menu.selected.is_some())
        {
            write_all("\x07");
            return;
        }
        self.snapshot();
        self.buf.insert(self.cursor, ' ');
        self.cursor += 1;
        // Subsequent cycles replace only the pending match, leaving the
        // earlier arguments intact.
        self.menu.as_mut().unwrap().start = self.cursor;
        self.menu_step(true);
    }

    fn take_signed_arg(&mut self) -> i64 {
        self.arg.take().unwrap_or(1)
    }

    fn take_arg(&mut self) -> usize {
        let n = self.arg.take().unwrap_or(1);
        n.unsigned_abs().max(1) as usize
    }

    fn push_kill(&mut self, from: usize, to: usize) {
        if from < to {
            let killed: String = self.buf[from..to].iter().collect();
            self.shell.kill_ring.push(killed);
            if self.shell.kill_ring.len() > 32 {
                self.shell.kill_ring.remove(0);
            }
        }
    }

    fn kill_range(&mut self, from: usize, to: usize) {
        if from < to {
            self.push_kill(from, to);
            self.buf.drain(from..to);
            self.cursor = from;
        }
    }

    fn yank(&mut self) {
        if let Some(s) = self.shell.kill_ring.last().cloned() {
            self.snapshot();
            for c in s.chars() {
                self.buf.insert(self.cursor, c);
                self.cursor += 1;
            }
        }
    }

    fn set_history(&mut self, i: usize) {
        self.hist_index = Some(i);
        self.buf = self.shell.history[i].chars().collect();
        self.cursor = self.buf.len();
    }

    fn history_search(&mut self, forward: bool) {
        let prefix: String = self.buf[..self.cursor].iter().collect();
        let hist = &self.shell.history;
        if forward {
            let start = self.hist_index.map(|i| i + 1).unwrap_or(0);
            if let Some(pos) = hist[start..].iter().position(|h| h.starts_with(&prefix)) {
                self.set_history(start + pos);
            }
        } else {
            let end = self.hist_index.unwrap_or(hist.len());
            if let Some(pos) = hist[..end].iter().rposition(|h| h.starts_with(&prefix)) {
                self.set_history(pos);
            }
        }
    }

    fn next_history_match(&self) -> Option<usize> {
        let prefix: String = self.buf[..self.cursor].iter().collect();
        let hist = &self.shell.history;
        if hist.is_empty() {
            return None;
        }
        let start = self.hist_index.map(|i| i + 1).unwrap_or(0);
        hist[start..]
            .iter()
            .position(|h| h.starts_with(&prefix))
            .map(|p| start + p)
    }

    fn infer_next_history(&mut self) {
        if let Some(i) = self.next_history_match() {
            self.set_history(i);
        }
    }

    fn insert_last_word(&mut self) {
        if let Some(last) = self.shell.history.last().cloned() {
            if let Some(w) = last.split_whitespace().last().map(|w| w.to_string()) {
                self.snapshot();
                for c in w.chars() {
                    self.buf.insert(self.cursor, c);
                    self.cursor += 1;
                }
            }
        }
    }

    fn copy_prev_word(&mut self) {
        let before: String = self.buf[..self.cursor].iter().collect();
        let word = before.split_whitespace().last().unwrap_or("").to_string();
        if word.is_empty() {
            return;
        }
        self.snapshot();
        for c in word.chars() {
            self.buf.insert(self.cursor, c);
            self.cursor += 1;
        }
    }

    fn call_widget(&mut self, widget: &str, func: &str) {
        let buffer: String = self.buf.iter().collect();
        let lbuffer: String = self.buf[..self.cursor].iter().collect();
        let rbuffer: String = self.buf[self.cursor..].iter().collect();
        self.shell.push_scope();
        {
            let sc = self.shell.scopes.last_mut().unwrap();
            sc.insert("BUFFER".into(), crate::shell::Var::scalar(buffer.clone()));
            sc.insert(
                "CURSOR".into(),
                crate::shell::Var::scalar(self.cursor.to_string()),
            );
            sc.insert("LBUFFER".into(), crate::shell::Var::scalar(lbuffer.clone()));
            sc.insert("RBUFFER".into(), crate::shell::Var::scalar(rbuffer.clone()));
            sc.insert("WIDGET".into(), crate::shell::Var::scalar(widget));
            sc.insert("LASTWIDGET".into(), crate::shell::Var::scalar(widget));
            sc.insert(
                "KEYS".into(),
                crate::shell::Var::scalar(self.current_key.clone()),
            );
            sc.insert(
                "NUMERIC".into(),
                crate::shell::Var::scalar(self.arg.map(|n| n.to_string()).unwrap_or_default()),
            );
            sc.insert(
                "MARK".into(),
                crate::shell::Var::scalar(self.mark.map(|n| n.to_string()).unwrap_or_default()),
            );
            sc.insert(
                "REGION_ACTIVE".into(),
                crate::shell::Var::scalar(if self.mark.is_some() { "1" } else { "0" }),
            );
            sc.insert(
                "HISTNO".into(),
                crate::shell::Var::scalar(self.shell.history.len().to_string()),
            );
            sc.insert("PREDISPLAY".into(), crate::shell::Var::scalar(""));
            sc.insert("POSTDISPLAY".into(), crate::shell::Var::scalar(""));
        }
        let _ = self.shell.call_function(func, &[], &[]);
        let mut new_buffer = self.shell.get_str("BUFFER");
        let mut new_cursor: usize = self.shell.get_str("CURSOR").parse().unwrap_or(self.cursor);
        let new_l = self.shell.get_str("LBUFFER");
        let new_r = self.shell.get_str("RBUFFER");
        if new_buffer == buffer && (new_l != lbuffer || new_r != rbuffer) {
            new_buffer = format!("{new_l}{new_r}");
            new_cursor = new_l.chars().count();
        }
        let new_numeric = self.shell.get_str("NUMERIC");
        self.arg = new_numeric.parse::<i64>().ok();
        // A widget function may have declared an ID parameter local
        // (`my-widget() { local UID=7 }`); report a failed restore rather
        // than swallowing it (the editor has no flow to abort here).
        if let Err(e) = self.shell.pop_scope() {
            self.shell.error(&e);
        }
        self.buf = new_buffer.chars().collect();
        self.cursor = new_cursor.min(self.buf.len());
    }

    fn next_word_range(&self) -> (usize, usize) {
        let mut i = self.cursor;
        while i < self.buf.len() && self.buf[i].is_whitespace() {
            i += 1;
        }
        let start = i;
        while i < self.buf.len() && !self.buf[i].is_whitespace() {
            i += 1;
        }
        (start, i)
    }

    fn word_case(&mut self, kind: u8) {
        let (a, b) = self.next_word_range();
        if a == b {
            return;
        }
        self.snapshot();
        for i in a..b {
            let c = self.buf[i];
            self.buf[i] = match kind {
                0 => {
                    if i == a {
                        c.to_uppercase().next().unwrap_or(c)
                    } else {
                        c.to_lowercase().next().unwrap_or(c)
                    }
                }
                1 => c.to_uppercase().next().unwrap_or(c),
                _ => c.to_lowercase().next().unwrap_or(c),
            };
        }
        self.cursor = b;
    }

    fn transpose_words(&mut self) {
        let mut i = self.cursor;
        while i > 0 && self.buf[i - 1].is_whitespace() {
            i -= 1;
        }
        let w2_end = i;
        while i > 0 && !self.buf[i - 1].is_whitespace() {
            i -= 1;
        }
        let w2_start = i;
        let mut j = self.cursor;
        while j < self.buf.len() && self.buf[j].is_whitespace() {
            j += 1;
        }
        let w1_start = j;
        while j < self.buf.len() && !self.buf[j].is_whitespace() {
            j += 1;
        }
        let w1_end = j;
        if w1_start < w1_end && w2_start < w2_end {
            self.snapshot();
            let w2: Vec<char> = self.buf[w2_start..w2_end].to_vec();
            let w1: Vec<char> = self.buf[w1_start..w1_end].to_vec();
            let sep: Vec<char> = self.buf[w2_end..w1_start].to_vec();
            let mut nb = self.buf[..w2_start].to_vec();
            nb.extend(w1);
            nb.extend(sep);
            nb.extend(w2);
            nb.extend_from_slice(&self.buf[w1_end..]);
            self.buf = nb;
            self.cursor = w1_end;
        } else if w2_start < w2_end {
            // No word after the cursor: swap the two words before it.
            let mut k = w2_start;
            while k > 0 && self.buf[k - 1].is_whitespace() {
                k -= 1;
            }
            let w0_end = k;
            while k > 0 && !self.buf[k - 1].is_whitespace() {
                k -= 1;
            }
            let w0_start = k;
            if w0_start == w0_end {
                return;
            }
            self.snapshot();
            let w0: Vec<char> = self.buf[w0_start..w0_end].to_vec();
            let w2: Vec<char> = self.buf[w2_start..w2_end].to_vec();
            let sep: Vec<char> = self.buf[w0_end..w2_start].to_vec();
            let mut nb = self.buf[..w0_start].to_vec();
            nb.extend(w2);
            nb.extend(sep);
            nb.extend(w0);
            nb.extend_from_slice(&self.buf[w2_end..]);
            self.buf = nb;
            self.cursor = w2_end;
        }
    }

    fn quote_line(&mut self) {
        self.snapshot();
        let text: String = self.buf.iter().collect();
        let quoted = format!("'{}'", text.replace('\'', "'\\''"));
        self.buf = quoted.chars().collect();
        self.cursor = self.buf.len();
    }

    fn expand_word_line(&mut self) {
        let line: String = self.buf.iter().collect();
        if let Ok(w) = crate::lexer::lex_fragment(&line) {
            if let Ok(fields) =
                crate::expand::expand_word(self.shell, &w, crate::expand::Context::NoGlob)
            {
                self.snapshot();
                self.buf = fields.join(" ").chars().collect();
                self.cursor = self.buf.len();
            }
        }
    }

    fn expand_cmd_path(&mut self) {
        let line: String = self.buf.iter().collect();
        let mut parts = line.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("").to_string();
        let rest = parts.next().unwrap_or("").to_string();
        if cmd.is_empty() {
            return;
        }
        if let Some(p) = self.shell.find_command(&cmd) {
            let new = if rest.is_empty() {
                p.to_string_lossy().into_owned()
            } else {
                format!("{} {rest}", p.to_string_lossy())
            };
            self.snapshot();
            self.buf = new.chars().collect();
            self.cursor = self.buf.len();
        }
    }

    fn expand_alias_line(&mut self) {
        let line: String = self.buf.iter().collect();
        let mut parts = line.splitn(2, char::is_whitespace);
        let cmd = parts.next().unwrap_or("").to_string();
        let rest = parts.next().unwrap_or("").to_string();
        if let Some(val) = self.shell.aliases.get(&cmd).cloned() {
            let new = if rest.is_empty() {
                val
            } else {
                format!("{val} {rest}")
            };
            self.snapshot();
            self.buf = new.chars().collect();
            self.cursor = self.buf.len();
        }
    }

    fn read_prompt_line(&mut self, prompt: &str) -> Option<String> {
        let saved = std::mem::replace(&mut self.reading_command, true);
        let result = self.read_prompt_line_inner(prompt);
        self.reading_command = saved;
        result
    }

    fn read_prompt_line_inner(&mut self, prompt: &str) -> Option<String> {
        let mut line: Vec<char> = Vec::new();
        let mut cursor = 0usize;
        loop {
            let mut s = String::from("\r\x1b[K");
            s.push_str(prompt);
            for c in &line {
                s.push(*c);
            }
            s.push_str("\x1b[K\r");
            let col = display_width(prompt) + cursor;
            if col > 0 {
                s.push_str(&format!("\x1b[{col}C"));
            }
            write_all(&s);
            let input = self.read_input(true)?;
            if let Some(widget) = input.widget {
                if let Some(func) = self.shell.zle_widgets.get(&widget).cloned() {
                    self.call_widget(&widget, &func);
                    continue;
                }
            }
            match input.key {
                Key::Enter => {
                    write_all("\n");
                    return Some(line.iter().collect());
                }
                Key::Char(c) => {
                    line.insert(cursor, c);
                    cursor += 1;
                }
                Key::Backspace => {
                    if cursor > 0 {
                        cursor -= 1;
                        line.remove(cursor);
                    }
                }
                Key::Left => cursor = cursor.saturating_sub(1),
                Key::Right => cursor = (cursor + 1).min(line.len()),
                Key::CtrlC | Key::CtrlG => return None,
                _ => {}
            }
        }
    }

    fn run_named_widget(&mut self, name: &str) {
        if let Some(k) = widget_to_key(name) {
            if !matches!(k, Key::ExecuteNamedCmd | Key::ExecuteLastNamedCmd) {
                self.queued_key = Some(k);
            }
        } else if let Some(f) = self.shell.zle_widgets.get(name).cloned() {
            self.call_widget(name, &f);
        }
    }

    fn copy_prev_shell_word(&mut self) {
        let before: String = self.buf[..self.cursor].iter().collect();
        if let Ok(lexed) = crate::lexer::tokenize(&before) {
            let last = lexed.tokens.iter().rev().find_map(|t| match &t.kind {
                crate::lexer::TokenKind::Word(w) => Some(w.plain_text()),
                _ => None,
            });
            if let Some(w) = last {
                self.snapshot();
                for c in w.chars() {
                    self.buf.insert(self.cursor, c);
                    self.cursor += 1;
                }
            }
        }
    }

    fn self_insert_unmeta(&mut self) {
        if let Some(k) = read_key() {
            if let Some(c) = key_control_char(&k) {
                self.snapshot();
                self.buf.insert(self.cursor, c);
                self.cursor += 1;
            }
        }
    }

    fn match_bracket(&mut self) {
        let open = "([{";
        let close = ")]}";
        let le = line_end(&self.buf, self.cursor);
        let mut i = self.cursor;
        while i < le && !open.contains(self.buf[i]) && !close.contains(self.buf[i]) {
            i += 1;
        }
        if i >= le {
            return;
        }
        let c = self.buf[i];
        let (target, dir): (char, i64) = if open.contains(c) {
            (
                match c {
                    '(' => ')',
                    '[' => ']',
                    _ => '}',
                },
                1,
            )
        } else {
            (
                match c {
                    ')' => '(',
                    ']' => '[',
                    _ => '{',
                },
                -1,
            )
        };
        let mut depth = 0i32;
        let mut j = i as i64;
        while j >= 0 && (j as usize) < self.buf.len() {
            let ch = self.buf[j as usize];
            if ch == c {
                depth += 1;
            } else if ch == target {
                depth -= 1;
                if depth == 0 {
                    self.cursor = j as usize;
                    return;
                }
            }
            j += dir;
        }
    }

    fn indent_line(&mut self, unindent: bool) {
        let ls = line_start(&self.buf, self.cursor);
        self.snapshot();
        if unindent {
            let mut n = 0;
            while ls + n < self.buf.len() && n < 2 && self.buf[ls + n] == ' ' {
                n += 1;
            }
            for _ in 0..n {
                self.buf.remove(ls);
            }
            self.cursor = self.cursor.saturating_sub(n);
        } else {
            for _ in 0..2 {
                self.buf.insert(ls, ' ');
            }
            self.cursor += 2;
        }
    }

    fn vi_search(&mut self, forward: bool, again: bool) {
        let (query, dir) = if again {
            match &self.vi_last_search {
                Some(x) => x.clone(),
                None => return,
            }
        } else {
            let prompt = if forward { "?" } else { "/" };
            let q = match self.read_prompt_line(prompt) {
                Some(q) if !q.is_empty() => q,
                _ => return,
            };
            self.vi_last_search = Some((q.clone(), forward));
            (q, forward)
        };
        let hist = &self.shell.history;
        if hist.is_empty() {
            return;
        }
        let start = self.hist_index.unwrap_or(hist.len());
        if dir {
            for i in start..hist.len() {
                if hist[i].contains(&query) {
                    self.set_history(i);
                    return;
                }
            }
        } else {
            let end = start.min(hist.len());
            for i in (0..end).rev() {
                if hist[i].contains(&query) {
                    self.set_history(i);
                    return;
                }
            }
        }
    }

    fn paste(&mut self, after: bool) {
        if let Some(s) = self.shell.kill_ring.last().cloned() {
            self.snapshot();
            let pos = if after {
                (self.cursor + 1).min(self.buf.len())
            } else {
                self.cursor
            };
            let mut idx = pos;
            for c in s.chars() {
                self.buf.insert(idx, c);
                idx += 1;
            }
            self.cursor = idx.saturating_sub(1);
        }
    }

    fn word_forward_pos(&self) -> usize {
        let mut i = self.cursor;
        while i < self.buf.len() && self.buf[i].is_whitespace() {
            i += 1;
        }
        while i < self.buf.len() && !self.buf[i].is_whitespace() {
            i += 1;
        }
        i
    }

    fn word_backward_pos(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && self.buf[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !self.buf[i - 1].is_whitespace() {
            i -= 1;
        }
        i
    }

    fn move_line(&mut self, up: bool) {
        let ls = line_start(&self.buf, self.cursor);
        let col = self.cursor - ls;
        if up {
            if ls == 0 {
                self.history_move(true);
                return;
            }
            let prev_start = line_start(&self.buf, ls - 1);
            let prev_end = ls - 1;
            self.cursor = (prev_start + col).min(prev_end);
        } else {
            let le = line_end(&self.buf, self.cursor);
            if le == self.buf.len() {
                self.history_move(false);
                return;
            }
            let next_start = le + 1;
            let next_end = line_end(&self.buf, next_start);
            self.cursor = (next_start + col).min(next_end);
        }
    }

    fn history_move(&mut self, up: bool) {
        let hist = &self.shell.history;
        if hist.is_empty() {
            return;
        }
        if up {
            let idx = match self.hist_index {
                Some(i) if i > 0 => i - 1,
                Some(_) => return,
                None => {
                    self.saved_line = self.buf.clone();
                    hist.len() - 1
                }
            };
            self.hist_index = Some(idx);
            self.buf = hist[idx].chars().collect();
            self.cursor = self.buf.len();
        } else {
            match self.hist_index {
                Some(i) if i + 1 < hist.len() => {
                    self.hist_index = Some(i + 1);
                    self.buf = hist[i + 1].chars().collect();
                    self.cursor = self.buf.len();
                }
                Some(_) => {
                    self.hist_index = None;
                    self.buf = self.saved_line.clone();
                    self.cursor = self.buf.len();
                }
                None => {}
            }
        }
    }

    fn word_start(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && self.buf[i - 1].is_whitespace() {
            i -= 1;
        }
        while i > 0 && !self.buf[i - 1].is_whitespace() && !";|&<>()".contains(self.buf[i - 1]) {
            i -= 1;
        }
        i
    }

    /// Start of the word being completed: unlike word_start, a cursor after
    /// whitespace begins a new (empty) word.
    fn completion_word_start(&self) -> usize {
        let mut i = self.cursor;
        while i > 0 && !self.buf[i - 1].is_whitespace() && !";|&<>()".contains(self.buf[i - 1]) {
            i -= 1;
        }
        i
    }

    // ---- incremental history search (Ctrl-R) ----

    fn find_history(
        &self,
        query: &str,
        from: usize,
        pattern_mode: bool,
    ) -> Option<(usize, String)> {
        if query.is_empty() {
            return None;
        }
        let hist = &self.shell.history;
        let end = from.min(hist.len());
        hist[..end]
            .iter()
            .rposition(|h| {
                if pattern_mode {
                    crate::glob::pattern_match(query, h, self.shell.options.extended_glob)
                } else {
                    h.contains(query)
                }
            })
            .map(|i| (i, hist[i].clone()))
    }

    fn incremental_search(&mut self, pattern_mode: bool) {
        let saved = std::mem::replace(&mut self.in_search, true);
        self.incremental_search_inner(pattern_mode);
        self.in_search = saved;
    }

    fn incremental_search_inner(&mut self, pattern_mode: bool) {
        let saved_buf = self.buf.clone();
        let saved_cursor = self.cursor;
        // Like zsh, start from the text already on the line.
        let mut query: String = self.buf[..self.cursor].iter().collect();
        let mut from = self.shell.history.len();
        let mut current: Option<String> =
            self.find_history(&query, from, pattern_mode).map(|(i, l)| {
                from = i;
                l
            });
        loop {
            let shown = current.clone().unwrap_or_default();
            write_all(&format!("\r\x1b[K(reverse-i-search)`{query}': {shown}"));
            let input = match self.read_input(true) {
                Some(k) => k,
                None => break,
            };
            if let Some(widget) = input.widget {
                if let Some(func) = self.shell.zle_widgets.get(&widget).cloned() {
                    self.call_widget(&widget, &func);
                    continue;
                }
            }
            match input.key {
                Key::Char(c) => {
                    query.push(c);
                    from = self.shell.history.len();
                    current = self.find_history(&query, from, pattern_mode).map(|(i, l)| {
                        from = i;
                        l
                    });
                }
                Key::Backspace => {
                    query.pop();
                    from = self.shell.history.len();
                    current = self.find_history(&query, from, pattern_mode).map(|(i, l)| {
                        from = i;
                        l
                    });
                }
                Key::CtrlR => {
                    current = self.find_history(&query, from, pattern_mode).map(|(i, l)| {
                        from = i;
                        l
                    });
                }
                Key::CtrlG | Key::CtrlC => {
                    self.buf = saved_buf;
                    self.cursor = saved_cursor;
                    write_all("\r\x1b[K");
                    return;
                }
                Key::Enter => {
                    if let Some(l) = current {
                        self.buf = l.chars().collect();
                        self.cursor = self.buf.len();
                    }
                    write_all("\r\x1b[K");
                    return;
                }
                _ => {
                    write_all("\r\x1b[K");
                    return;
                }
            }
        }
        self.buf = saved_buf;
        self.cursor = saved_cursor;
    }

    // ---- completion ----

    fn candidates(&mut self, prefix: &str, start: usize) -> Vec<String> {
        if prefix.starts_with('$') {
            let p = &prefix[1..];
            let mut v: Vec<String> = self
                .shell
                .global
                .keys()
                .filter(|k| k.starts_with(p))
                .map(|k| format!("${k}"))
                .collect();
            v.sort();
            return v;
        }
        if prefix.contains('/') {
            return file_candidates_filtered(prefix, false);
        }
        if start == 0 {
            return command_candidates(prefix, self.shell);
        }
        let first: String = self.buf[..start].iter().collect();
        let cmd = first.split_whitespace().next().unwrap_or("");
        let dirs_only = matches!(cmd, "cd" | "pushd" | "popd" | "rmdir");
        file_candidates_filtered(prefix, dirs_only)
    }

    fn complete(&mut self, prompt: &str, prompt_width: usize) {
        self.shell.comp_explanation = None;
        self.shell.comp_message = None;
        if self.menu.is_some() {
            self.menu_step(true);
            self.redraw(prompt, prompt_width);
            return;
        }
        let start = self.completion_word_start();
        let prefix: String = self.buf[start..self.cursor].iter().collect();
        let mut e = self.cursor;
        while e < self.buf.len() && !self.buf[e].is_whitespace() {
            e += 1;
        }
        let suffix: String = self.buf[self.cursor..e].iter().collect();
        let (candidates, insert_mode, list_mode) =
            match self.compsys_candidates(start, &prefix, &suffix) {
                Some((c, mode, list)) => (c, mode, list),
                None => (
                    self.candidates(&prefix, start)
                        .into_iter()
                        .map(CompCandidate::plain)
                        .collect(),
                    String::new(),
                    "yes".to_string(),
                ),
            };
        self.pending_insert = insert_mode;
        self.comp_list_mode = list_mode;
        self.show_candidates(start, candidates, prompt, prompt_width);
    }

    /// Dispatch to a compsys completion function, if one is registered for
    /// the command word.
    fn compsys_candidates(
        &mut self,
        start: usize,
        prefix: &str,
        suffix: &str,
    ) -> Option<(Vec<CompCandidate>, String, String)> {
        let before: String = self.buf[..start].iter().collect();
        let mut words: Vec<String> = before.split_whitespace().map(|s| s.to_string()).collect();
        words.push(prefix.to_string());
        let current = words.len();
        self.shell
            .compsys_candidates(&words, current, prefix, suffix)
    }

    fn show_candidates(
        &mut self,
        start: usize,
        candidates: Vec<CompCandidate>,
        prompt: &str,
        prompt_width: usize,
    ) {
        if candidates.is_empty() {
            return;
        }
        let candidates = order_candidates(candidates);
        if self.pending_insert == "all" {
            let joined = candidates
                .iter()
                .map(|c| c.insert.clone())
                .collect::<Vec<_>>()
                .join(" ");
            self.buf.drain(start..self.cursor);
            self.cursor = start;
            for c in joined.chars() {
                self.buf.insert(self.cursor, c);
                self.cursor += 1;
            }
            return;
        }
        if candidates.len() == 1 {
            let cand = candidates[0].insert.clone();
            self.buf.drain(start..self.cursor);
            self.cursor = start;
            for c in cand.chars() {
                self.buf.insert(self.cursor, c);
                self.cursor += 1;
            }
            if !cand.ends_with('/') {
                self.buf.insert(self.cursor, ' ');
                self.cursor += 1;
            }
            self.redraw(prompt, prompt_width);
            return;
        }
        let current_len = self.cursor - start;
        let inserts: Vec<String> = candidates.iter().map(|c| c.insert.clone()).collect();
        let common = common_prefix(&inserts);
        if common.chars().count() > current_len {
            for c in common.chars().skip(current_len) {
                self.buf.insert(self.cursor, c);
                self.cursor += 1;
            }
        }
        let expl = self.shell.comp_explanation.clone();
        let msg = self.shell.comp_message.clone();
        let listing = self.comp_list_mode != "no" && !self.comp_list_mode.is_empty();
        if listing {
            write_all("\n");
            if let Some(e) = &expl {
                write_all(&format!("{e}\n"));
            }
            if let Some(m) = &msg {
                write_all(&format!("{m}\n"));
            }
        }
        let mut groups: Vec<(String, Vec<String>)> = Vec::new();
        for c in &candidates {
            let g = c.group.clone().unwrap_or_default();
            if let Some(entry) = groups.iter_mut().find(|(name, _)| *name == g) {
                entry.1.push(c.display.clone());
            } else {
                groups.push((g, vec![c.display.clone()]));
            }
        }
        if listing {
            for (g, items) in groups {
                if !g.is_empty() {
                    write_all(&format!("{g}\n"));
                }
                let colored: Vec<String> = items.iter().map(|x| self.colorize(x)).collect();
                write_all(&colored.join("  "));
                write_all("\n");
            }
        }
        self.menu = Some(Menu {
            start,
            candidates,
            selected: None,
        });
        if self.pending_insert == "menu" {
            self.menu_step(true);
        }
        self.redraw(prompt, prompt_width);
    }
}

fn find_char(
    buf: &[char],
    from: usize,
    target: char,
    forward: bool,
    till: bool,
    count: usize,
) -> usize {
    let mut pos = from;
    for _ in 0..count.max(1) {
        if forward {
            let mut i = pos + 1;
            while i < buf.len() && buf[i] != target {
                i += 1;
            }
            if i >= buf.len() {
                return pos;
            }
            pos = if till { i.saturating_sub(1) } else { i };
        } else {
            if pos == 0 {
                return pos;
            }
            let mut i = pos - 1;
            loop {
                if buf[i] == target {
                    break;
                }
                if i == 0 {
                    return pos;
                }
                i -= 1;
            }
            pos = if till { i + 1 } else { i };
        }
    }
    pos
}

/// Group matches by name in first-appearance order; `-J` groups are sorted,
/// `-V` groups keep their order.
fn order_candidates(cands: Vec<CompCandidate>) -> Vec<CompCandidate> {
    let mut groups: Vec<String> = Vec::new();
    for c in &cands {
        let g = c.group.clone().unwrap_or_default();
        if !groups.contains(&g) {
            groups.push(g);
        }
    }
    let mut out = Vec::with_capacity(cands.len());
    for g in groups {
        let mut items: Vec<CompCandidate> = cands
            .iter()
            .filter(|c| c.group.clone().unwrap_or_default() == g)
            .cloned()
            .collect();
        if !g.is_empty() && items.iter().all(|c| c.sort_group) {
            items.sort_by(|a, b| a.display.cmp(&b.display));
        }
        out.extend(items);
    }
    out
}

/// The character a control key stands for (for self-insert-unmeta).
fn key_control_char(k: &Key) -> Option<char> {
    let b = match k {
        Key::Char(c) => return Some(*c),
        Key::CtrlA => 0x01,
        Key::CtrlB => 0x02,
        Key::CtrlC => 0x03,
        Key::CtrlD => 0x04,
        Key::CtrlE => 0x05,
        Key::CtrlF => 0x06,
        Key::CtrlG => 0x07,
        Key::CtrlK => 0x0b,
        Key::CtrlL => 0x0c,
        Key::CtrlN => 0x0e,
        Key::CtrlP => 0x10,
        Key::CtrlQ => 0x11,
        Key::CtrlR => 0x12,
        Key::CtrlS => 0x13,
        Key::CtrlT => 0x14,
        Key::CtrlU => 0x15,
        Key::CtrlW => 0x17,
        Key::CtrlX => 0x18,
        Key::CtrlY => 0x19,
        Key::CtrlUnderscore => 0x1f,
        _ => return None,
    };
    char::from_u32(b as u32)
}

fn line_start(buf: &[char], cursor: usize) -> usize {
    buf[..cursor]
        .iter()
        .rposition(|c| *c == '\n')
        .map(|i| i + 1)
        .unwrap_or(0)
}

fn line_end(buf: &[char], cursor: usize) -> usize {
    buf[cursor..]
        .iter()
        .position(|c| *c == '\n')
        .map(|i| cursor + i)
        .unwrap_or(buf.len())
}

fn word_forward_from(buf: &[char], mut i: usize) -> usize {
    let n = buf.len();
    while i < n && !buf[i].is_whitespace() {
        i += 1;
    }
    while i < n && buf[i].is_whitespace() {
        i += 1;
    }
    if n == 0 {
        0
    } else {
        i.min(n - 1)
    }
}

fn word_backward_from(buf: &[char], mut i: usize) -> usize {
    while i > 0 && buf[i - 1].is_whitespace() {
        i -= 1;
    }
    while i > 0 && !buf[i - 1].is_whitespace() {
        i -= 1;
    }
    i
}

fn word_end_from(buf: &[char], mut i: usize) -> usize {
    let n = buf.len();
    if n == 0 {
        return 0;
    }
    if i + 1 >= n {
        return n - 1;
    }
    i += 1;
    while i < n && buf[i].is_whitespace() {
        i += 1;
    }
    while i + 1 < n && !buf[i + 1].is_whitespace() {
        i += 1;
    }
    i.min(n - 1)
}

/// zsh's vi word classes: blanks, alphanumerics (plus `_`), punctuation.
fn vi_char_class(c: char) -> u8 {
    if c.is_whitespace() {
        0
    } else if c.is_alphanumeric() || c == '_' {
        1
    } else {
        2
    }
}

fn inner_word_range(buf: &[char], cursor: usize) -> (usize, usize) {
    if buf.is_empty() {
        return (0, 0);
    }
    let c = cursor.min(buf.len() - 1);
    let class = vi_char_class(buf[c]);
    if class == 0 {
        // On blanks zsh selects the preceding word.
        let mut i = c;
        while i > 0 && buf[i - 1].is_whitespace() {
            i -= 1;
        }
        if i == 0 {
            return (0, 0);
        }
        return inner_word_range(buf, i - 1);
    }
    let mut start = c;
    while start > 0 && vi_char_class(buf[start - 1]) == class {
        start -= 1;
    }
    let mut end = c + 1;
    while end < buf.len() && vi_char_class(buf[end]) == class {
        end += 1;
    }
    (start, end)
}

fn a_word_range(buf: &[char], cursor: usize) -> (usize, usize) {
    let (start, end) = inner_word_range(buf, cursor);
    if start == end {
        return (start, end);
    }
    let mut e = end;
    while e < buf.len() && buf[e].is_whitespace() {
        e += 1;
    }
    if e > end {
        return (start, e);
    }
    let mut s = start;
    while s > 0 && buf[s - 1].is_whitespace() {
        s -= 1;
    }
    (s, end)
}

fn inner_blank_word_range(buf: &[char], cursor: usize) -> (usize, usize) {
    if buf.is_empty() {
        return (0, 0);
    }
    let c = cursor.min(buf.len() - 1);
    if buf[c].is_whitespace() {
        let mut i = c;
        while i > 0 && buf[i - 1].is_whitespace() {
            i -= 1;
        }
        if i == 0 {
            return (0, 0);
        }
        return inner_blank_word_range(buf, i - 1);
    }
    let mut start = c;
    while start > 0 && !buf[start - 1].is_whitespace() {
        start -= 1;
    }
    let mut end = c + 1;
    while end < buf.len() && !buf[end].is_whitespace() {
        end += 1;
    }
    (start, end)
}

fn a_blank_word_range(buf: &[char], cursor: usize) -> (usize, usize) {
    let (start, end) = inner_blank_word_range(buf, cursor);
    if start == end {
        return (start, end);
    }
    let mut e = end;
    while e < buf.len() && buf[e].is_whitespace() {
        e += 1;
    }
    if e > end {
        return (start, e);
    }
    let mut s = start;
    while s > 0 && buf[s - 1].is_whitespace() {
        s -= 1;
    }
    (s, end)
}

/// Spans of shell words in the edit buffer, respecting quotes, escapes and
/// `$(...)`/`${...}` substitutions.
fn shell_word_spans(buf: &[char]) -> Vec<(usize, usize)> {
    let mut spans = Vec::new();
    let mut i = 0;
    let n = buf.len();
    while i < n {
        if buf[i].is_whitespace() {
            i += 1;
            continue;
        }
        let start = i;
        while i < n {
            let c = buf[i];
            match c {
                '\\' => i = (i + 2).min(n),
                '\'' | '"' | '`' => {
                    let quote = c;
                    i += 1;
                    while i < n {
                        if buf[i] == '\\' && quote == '"' {
                            i += 2;
                            continue;
                        }
                        if buf[i] == quote {
                            i += 1;
                            break;
                        }
                        i += 1;
                    }
                }
                '$' if i + 1 < n && buf[i + 1] == '(' => {
                    i = skip_balanced(buf, i + 2, '(', ')');
                }
                '$' if i + 1 < n && buf[i + 1] == '{' => {
                    i = skip_balanced(buf, i + 2, '{', '}');
                }
                c if c.is_whitespace() || matches!(c, ';' | '|' | '&' | '(' | ')' | '<' | '>') => {
                    break
                }
                _ => i += 1,
            }
        }
        spans.push((start, i));
    }
    spans
}

fn skip_balanced(buf: &[char], mut i: usize, open: char, close: char) -> usize {
    let mut depth = 1;
    while i < buf.len() && depth > 0 {
        match buf[i] {
            '\\' => i += 1,
            '\'' | '"' | '`' => {
                let quote = buf[i];
                i += 1;
                while i < buf.len() {
                    if buf[i] == quote {
                        break;
                    }
                    if buf[i] == '\\' {
                        i += 1;
                    }
                    i += 1;
                }
            }
            c if c == open => depth += 1,
            c if c == close => depth -= 1,
            _ => {}
        }
        i += 1;
    }
    i
}

fn shell_word_span(buf: &[char], cursor: usize) -> Option<(usize, usize)> {
    let spans = shell_word_spans(buf);
    if let Some(&span) = spans.iter().find(|(s, e)| cursor >= *s && cursor < *e) {
        return Some(span);
    }
    // On blanks zsh uses the preceding argument.
    spans
        .iter()
        .rev()
        .find(|(_, e)| *e <= cursor)
        .copied()
        .or_else(|| spans.first().copied())
}

fn inner_shell_word_range(buf: &[char], cursor: usize) -> (usize, usize) {
    let Some((s, e)) = shell_word_span(buf, cursor) else {
        return (cursor, cursor);
    };
    if cursor < s || cursor >= e {
        // On blanks the selection is empty.
        return (cursor, cursor);
    }
    let mut start = s;
    let mut end = e;
    if start < end && buf[start] == '$' {
        start += 1;
    }
    if start < end {
        let close = match buf[start] {
            '(' => Some(')'),
            '{' => Some('}'),
            '\'' => Some('\''),
            '"' => Some('"'),
            '`' => Some('`'),
            _ => None,
        };
        if let Some(close) = close {
            if buf[end - 1] == close {
                start += 1;
                end -= 1;
            }
        }
    }
    (start, end)
}

fn a_shell_word_range(buf: &[char], cursor: usize) -> (usize, usize) {
    let Some((s, e)) = shell_word_span(buf, cursor) else {
        return (cursor, cursor);
    };
    let mut end = e;
    while end < buf.len() && buf[end].is_whitespace() {
        end += 1;
    }
    if end > e {
        // The first argument keeps no trailing blanks, as in zsh.
        if s > 0 {
            return (s, end);
        }
        return (s, e);
    }
    let mut start = s;
    while start > 0 && buf[start - 1].is_whitespace() {
        start -= 1;
    }
    (start, e)
}

fn vi_command_key(ed: &mut Editor, key: Key) -> bool {
    if key == Key::Enter {
        return true;
    }
    if let Key::Char(c) = key {
        if c.is_ascii_digit() && !(c == '0' && ed.vi_count == 0) {
            ed.vi_count = ed.vi_count * 10 + c.to_digit(10).unwrap() as usize;
            return false;
        }
    }
    let count = if ed.vi_count == 0 { 1 } else { ed.vi_count };
    if let Some(op) = ed.vi_pending {
        ed.vi_pending = None;
        if op == 'r' {
            if let Key::Char(c) = key {
                if ed.cursor < ed.buf.len() {
                    ed.snapshot();
                    ed.buf[ed.cursor] = c;
                }
            }
            ed.vi_count = 0;
            return false;
        }
        if matches!(op, 'f' | 't' | 'F' | 'T') {
            if let Key::Char(c) = key {
                let (forward, till) = match op {
                    'f' => (true, false),
                    't' => (true, true),
                    'F' => (false, false),
                    _ => (false, true),
                };
                ed.vi_last_find = Some((c, forward, till));
                ed.cursor = find_char(&ed.buf, ed.cursor, c, forward, till, count);
            }
            ed.vi_count = 0;
            return false;
        }
        if op == 'g' {
            if key == Key::Char('g') {
                ed.cursor = 0;
            }
            ed.vi_count = 0;
            return false;
        }
        if op == '>' || op == '<' {
            if key == Key::Char(op) {
                ed.indent_line(op == '<');
            }
            ed.vi_count = 0;
            return false;
        }
        if matches!(op, 'd' | 'c' | 'y') {
            let range = match key {
                Key::SelectInWord => Some(inner_word_range(&ed.buf, ed.cursor)),
                Key::SelectAWord => Some(a_word_range(&ed.buf, ed.cursor)),
                Key::SelectInBlankWord => Some(inner_blank_word_range(&ed.buf, ed.cursor)),
                Key::SelectABlankWord => Some(a_blank_word_range(&ed.buf, ed.cursor)),
                Key::SelectInShellWord => Some(inner_shell_word_range(&ed.buf, ed.cursor)),
                Key::SelectAShellWord => Some(a_shell_word_range(&ed.buf, ed.cursor)),
                _ => None,
            };
            if let Some((start, end)) = range {
                match op {
                    'd' => {
                        ed.snapshot();
                        ed.kill_range(start, end);
                    }
                    'c' => {
                        ed.snapshot();
                        ed.kill_range(start, end);
                        ed.vi_command = false;
                    }
                    'y' => ed.push_kill(start, end),
                    _ => {}
                }
                ed.vi_count = 0;
                return false;
            }
        }
        let mut target = ed.cursor;
        match key {
            Key::Char('w') => {
                for _ in 0..count {
                    target = word_forward_from(&ed.buf, target);
                }
            }
            Key::Char('b') => {
                for _ in 0..count {
                    target = word_backward_from(&ed.buf, target);
                }
            }
            Key::Char('e') => {
                for _ in 0..count {
                    target = word_end_from(&ed.buf, target);
                }
            }
            Key::Char('$') => target = ed.buf.len(),
            Key::Char('0') => target = 0,
            Key::Char('d') | Key::Char('c') | Key::Char('y') => {
                match op {
                    'y' => ed.push_kill(0, ed.buf.len()),
                    _ => {
                        ed.snapshot();
                        ed.kill_range(0, ed.buf.len());
                        if op == 'c' {
                            ed.vi_command = false;
                        }
                    }
                }
                ed.vi_count = 0;
                return false;
            }
            _ => {
                ed.vi_count = 0;
                return false;
            }
        }
        match op {
            'd' => {
                ed.snapshot();
                let (a, b) = (ed.cursor.min(target), ed.cursor.max(target));
                ed.kill_range(a, b);
            }
            'c' => {
                ed.snapshot();
                let (a, b) = (ed.cursor.min(target), ed.cursor.max(target));
                ed.kill_range(a, b);
                ed.vi_command = false;
            }
            'y' => {
                let (a, b) = (ed.cursor.min(target), ed.cursor.max(target));
                ed.push_kill(a, b);
            }
            _ => {}
        }
        ed.vi_count = 0;
        return false;
    }
    if ed.vi_visual {
        match key {
            Key::Esc => {
                ed.vi_visual = false;
                ed.mark = None;
                return false;
            }
            Key::Char('v') | Key::Char('V') => {
                ed.vi_visual = false;
                ed.mark = None;
                return false;
            }
            Key::Char('d') | Key::Char('x') => {
                if let Some(mark) = ed.mark {
                    let (a, b) = (mark.min(ed.cursor), mark.max(ed.cursor));
                    ed.snapshot();
                    ed.kill_range(a, (b + 1).min(ed.buf.len()));
                }
                ed.vi_visual = false;
                ed.mark = None;
                return false;
            }
            Key::Char('y') => {
                if let Some(mark) = ed.mark {
                    let (a, b) = (mark.min(ed.cursor), mark.max(ed.cursor));
                    ed.push_kill(a, (b + 1).min(ed.buf.len()));
                }
                ed.vi_visual = false;
                ed.mark = None;
                return false;
            }
            Key::Char('c') => {
                if let Some(mark) = ed.mark {
                    let (a, b) = (mark.min(ed.cursor), mark.max(ed.cursor));
                    ed.snapshot();
                    ed.kill_range(a, (b + 1).min(ed.buf.len()));
                }
                ed.vi_visual = false;
                ed.mark = None;
                ed.vi_command = false;
                return false;
            }
            Key::Char(
                'h' | 'l' | 'w' | 'b' | 'e' | '0' | '$' | '^' | 'j' | 'k' | 'f' | 't' | 'F' | 'T'
                | 'g' | '%' | ';' | ',',
            )
            | Key::SelectInWord
            | Key::SelectAWord
            | Key::SelectInBlankWord
            | Key::SelectABlankWord
            | Key::SelectInShellWord
            | Key::SelectAShellWord
            | Key::Left
            | Key::Right
            | Key::Up
            | Key::Down
            | Key::Home
            | Key::End => {}
            _ => {
                ed.vi_visual = false;
                ed.mark = None;
            }
        }
    }
    match key {
        Key::Char('h') | Key::Left => ed.cursor = ed.cursor.saturating_sub(count),
        Key::Char('l') | Key::Right => {
            ed.cursor = (ed.cursor + count).min(ed.buf.len().saturating_sub(1))
        }
        Key::Char('0') => ed.cursor = 0,
        Key::Char('$') => ed.cursor = ed.buf.len().saturating_sub(1),
        Key::Char('^') => ed.cursor = ed.buf.iter().position(|c| !c.is_whitespace()).unwrap_or(0),
        Key::Char('w') => {
            for _ in 0..count {
                ed.cursor = word_forward_from(&ed.buf, ed.cursor);
            }
        }
        Key::Char('b') => {
            for _ in 0..count {
                ed.cursor = word_backward_from(&ed.buf, ed.cursor);
            }
        }
        Key::Char('e') => {
            for _ in 0..count {
                ed.cursor = word_end_from(&ed.buf, ed.cursor);
            }
        }
        Key::Char('x') => {
            ed.snapshot();
            let end = (ed.cursor + count).min(ed.buf.len());
            ed.kill_range(ed.cursor, end);
        }
        Key::Char('X') => {
            ed.snapshot();
            let start = ed.cursor.saturating_sub(count);
            ed.kill_range(start, ed.cursor);
        }
        Key::Char('i') => ed.vi_command = false,
        Key::Char('a') => {
            ed.vi_command = false;
            if ed.cursor < ed.buf.len() {
                ed.cursor += 1;
            }
        }
        Key::Char('A') => {
            ed.vi_command = false;
            ed.cursor = ed.buf.len();
        }
        Key::Char('I') => {
            ed.vi_command = false;
            ed.cursor = 0;
        }
        Key::Char('D') => {
            ed.snapshot();
            let c = ed.cursor;
            ed.kill_range(c, ed.buf.len());
        }
        Key::Char('p') => ed.paste(true),
        Key::Char('P') => ed.paste(false),
        Key::Char('u') => ed.undo(),
        Key::Char('o') => {
            ed.snapshot();
            let le = line_end(&ed.buf, ed.cursor);
            ed.buf.insert(le, '\n');
            ed.cursor = le + 1;
            ed.vi_command = false;
        }
        Key::Char('O') => {
            ed.snapshot();
            let ls = line_start(&ed.buf, ed.cursor);
            ed.buf.insert(ls, '\n');
            ed.cursor = ls;
            ed.vi_command = false;
        }
        Key::Char('~') => {
            if ed.cursor < ed.buf.len() {
                ed.snapshot();
                let c = ed.buf[ed.cursor];
                ed.buf[ed.cursor] = if c.is_uppercase() {
                    c.to_lowercase().next().unwrap_or(c)
                } else {
                    c.to_uppercase().next().unwrap_or(c)
                };
                ed.cursor += 1;
            }
        }
        Key::Char('j') => ed.history_move(false),
        Key::Char('k') => ed.history_move(true),
        Key::Char('d')
        | Key::Char('c')
        | Key::Char('y')
        | Key::Char('r')
        | Key::Char('f')
        | Key::Char('t')
        | Key::Char('F')
        | Key::Char('T')
        | Key::Char('g') => {
            if let Key::Char(ch) = key {
                ed.vi_pending = Some(ch);
            }
        }
        Key::Char('J') => {
            let le = line_end(&ed.buf, ed.cursor);
            if le < ed.buf.len() {
                ed.snapshot();
                ed.buf.remove(le);
                if ed.buf.get(le) != Some(&' ') {
                    ed.buf.insert(le, ' ');
                }
                ed.cursor = le;
            }
        }
        Key::Char('s') => {
            ed.snapshot();
            let end = (ed.cursor + count).min(ed.buf.len());
            ed.kill_range(ed.cursor, end);
            ed.vi_command = false;
        }
        Key::Char('S') => {
            ed.snapshot();
            ed.kill_range(0, ed.buf.len());
            ed.vi_command = false;
        }
        Key::Char('v') | Key::Char('V') => {
            ed.vi_visual = true;
            ed.mark = Some(ed.cursor);
        }
        Key::Char('%') => ed.match_bracket(),
        Key::Char('|') => ed.cursor = count.saturating_sub(1).min(ed.buf.len()),
        Key::Char('>') | Key::Char('<') => {
            if let Key::Char(ch) = key {
                ed.vi_pending = Some(ch);
            }
        }
        Key::Char('/') => ed.vi_search(false, false),
        Key::Char('?') => ed.vi_search(true, false),
        Key::Char('n') => ed.vi_search(false, true),
        Key::Char('N') => ed.vi_search(true, true),
        Key::Char('R') => {
            ed.vi_command = false;
            ed.replace_mode = true;
        }
        Key::Char('C') => {
            ed.snapshot();
            let c = ed.cursor;
            ed.kill_range(c, ed.buf.len());
            ed.vi_command = false;
        }
        Key::Char('Y') => ed.push_kill(0, ed.buf.len()),
        Key::Char('G') => ed.cursor = ed.buf.len().saturating_sub(1),
        Key::Char(';') => {
            if let Some((c, fwd, till)) = ed.vi_last_find {
                ed.cursor = find_char(&ed.buf, ed.cursor, c, fwd, till, count);
            }
        }
        _ => {}
    }
    ed.vi_count = 0;
    false
}

fn common_prefix(items: &[String]) -> String {
    let first = match items.first() {
        Some(f) => f,
        None => return String::new(),
    };
    let mut end = first.len();
    for it in &items[1..] {
        let mut e = 0;
        for (a, b) in first.chars().zip(it.chars()) {
            if a != b {
                break;
            }
            e += a.len_utf8();
        }
        end = end.min(e);
    }
    first[..end].to_string()
}

pub fn file_candidates_filtered(prefix: &str, dirs_only: bool) -> Vec<String> {
    let (dir, base) = match prefix.rfind('/') {
        Some(i) => (&prefix[..i + 1], &prefix[i + 1..]),
        None => ("", prefix),
    };
    let read_dir = if dir.is_empty() { "." } else { dir };
    let mut out = Vec::new();
    if let Ok(rd) = std::fs::read_dir(crate::shell::string_to_os(read_dir)) {
        for e in rd.flatten() {
            let name = crate::shell::os_to_string(&e.file_name());
            if name.starts_with(base) {
                let is_dir = e.path().is_dir();
                if dirs_only && !is_dir {
                    continue;
                }
                let mut full = format!("{dir}{name}");
                if is_dir {
                    full.push('/');
                }
                out.push(full);
            }
        }
    }
    out.sort();
    out
}

pub fn command_candidates(prefix: &str, shell: &mut Shell) -> Vec<String> {
    let mut out: Vec<String> = Vec::new();
    for dir in shell.path_dirs() {
        if let Ok(rd) = std::fs::read_dir(dir) {
            for e in rd.flatten() {
                let name = crate::shell::os_to_string(&e.file_name());
                if name.starts_with(prefix) && crate::shell::is_executable(&e.path()) {
                    out.push(name);
                }
            }
        }
    }
    out.extend(
        shell
            .functions
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned(),
    );
    out.extend(
        shell
            .aliases
            .keys()
            .filter(|k| k.starts_with(prefix))
            .cloned(),
    );
    for b in builtins::builtin_names(shell) {
        if b.starts_with(prefix) {
            out.push((*b).to_string());
        }
    }
    out.sort();
    out.dedup();
    out
}

fn read_line_edited(shell: &mut Shell, prompt: &str, initial: Option<String>) -> Option<String> {
    let ps2_raw = shell.get_str("PS2");
    let ps2 = crate::prompt::expand_prompt(shell, &ps2_raw, false);
    let mut ed = Editor::new(shell);
    ed.ps2 = ps2;
    if let Some(init) = initial {
        ed.buf = init.chars().collect();
        ed.cursor = ed.buf.len();
    }
    let pw = display_width(prompt);
    ed.redraw(prompt, pw);
    loop {
        let (key, mapped, widget) = match ed.queued_key.take() {
            Some(key) => (key, true, None),
            None => {
                let input = ed.read_input(true)?;
                (input.key, input.mapped, input.widget)
            }
        };
        if mapped {
            if let Some(widget) = widget {
                if let Some(func) = ed.shell.zle_widgets.get(&widget).cloned() {
                    ed.current_key = key_name(&key);
                    ed.call_widget(&widget, &func);
                    // A widget run in operator-pending mode completes the operator.
                    ed.vi_pending = None;
                    if let Some(km) = ed.shell.zle_keymap_request.take() {
                        match km.as_str() {
                            "vicmd" => {
                                ed.shell.vi_mode = true;
                                ed.vi_command = true;
                            }
                            "viins" => {
                                ed.shell.vi_mode = true;
                                ed.vi_command = false;
                            }
                            "emacs" => {
                                ed.shell.vi_mode = false;
                                ed.vi_command = false;
                            }
                            _ => {
                                if ed.shell.keymap_names.contains_key(&km) {
                                    ed.keymap_override = Some(km);
                                }
                            }
                        }
                    }
                    if ed.shell.comp_call_requested {
                        ed.shell.comp_call_requested = false;
                        ed.complete(prompt, pw);
                    }
                    ed.redraw(prompt, pw);
                    continue;
                }
            }
        }
        if !matches!(
            key,
            Key::Tab
                | Key::MenuComplete
                | Key::ReverseMenuComplete
                | Key::AcceptAndMenuComplete
                | Key::MenuSelect
        ) && !(ed.menu_select && matches!(key, Key::Up | Key::Left | Key::Down | Key::Right))
        {
            ed.menu = None;
        }
        if ed.menu_select {
            match key {
                Key::Up | Key::Left => {
                    ed.menu_step(false);
                    ed.redraw(prompt, pw);
                    continue;
                }
                Key::Down | Key::Right => {
                    ed.menu_step(true);
                    ed.redraw(prompt, pw);
                    continue;
                }
                Key::Enter => {
                    ed.menu_select = false;
                    write_all("\n");
                    return Some(ed.line());
                }
                _ => ed.menu_select = false,
            }
        }
        if ed.shell.vi_mode {
            if ed.vi_command && !mapped {
                if vi_command_key(&mut ed, key) {
                    ed.cursor = ed.buf.len();
                    ed.redraw(prompt, pw);
                    write_all("\n");
                    return Some(ed.line());
                }
                ed.redraw(prompt, pw);
                continue;
            }
            if !ed.vi_command && key == Key::Esc {
                ed.replace_mode = false;
                ed.vi_command = true;
                if ed.cursor > 0 {
                    ed.cursor -= 1;
                }
                ed.vi_count = 0;
                ed.vi_pending = None;
                ed.redraw(prompt, pw);
                continue;
            }
        }
        match key {
            Key::Enter => {
                ed.cursor = ed.buf.len();
                ed.redraw(prompt, pw);
                write_all("\n");
                return Some(ed.line());
            }
            Key::CtrlD => {
                if ed.buf.is_empty() {
                    write_all("\n");
                    return None;
                }
                if ed.cursor < ed.buf.len() {
                    ed.snapshot();
                    ed.buf.remove(ed.cursor);
                }
            }
            Key::CtrlC => {
                write_all("^C\n");
                ed.buf.clear();
                ed.cursor = 0;
                ed.hist_index = None;
                ed.menu = None;
                write_all(prompt);
                continue;
            }
            Key::Backspace => {
                let count = ed.take_arg();
                for _ in 0..count {
                    if ed.cursor > 0 {
                        ed.snapshot();
                        ed.cursor -= 1;
                        ed.buf.remove(ed.cursor);
                    }
                }
            }
            Key::Delete => {
                let count = ed.take_arg();
                for _ in 0..count {
                    if ed.cursor < ed.buf.len() {
                        ed.snapshot();
                        ed.buf.remove(ed.cursor);
                    }
                }
            }
            Key::Left => {
                let n = ed.take_signed_arg();
                if n >= 0 {
                    ed.cursor = ed.cursor.saturating_sub(n as usize);
                } else {
                    ed.cursor = (ed.cursor + (-n) as usize).min(ed.buf.len());
                }
            }
            Key::Right => {
                let n = ed.take_signed_arg();
                if n >= 0 {
                    ed.cursor = (ed.cursor + n as usize).min(ed.buf.len());
                } else {
                    ed.cursor = ed.cursor.saturating_sub((-n) as usize);
                }
            }
            Key::DigitArg(d) => {
                ed.arg = Some(ed.arg.unwrap_or(0) * ed.arg_base as i64 + d as i64);
                ed.arg_fresh = false;
            }
            Key::NegArg => {
                ed.arg = Some(-ed.arg.unwrap_or(1));
            }
            Key::UniversalArg => {
                ed.arg = Some(match ed.arg {
                    Some(n) => n * 4,
                    None => 4,
                });
                ed.arg_fresh = true;
            }
            Key::ArgumentBase => {
                ed.arg_base = match ed.arg.take() {
                    Some(n) => n.unsigned_abs().max(2) as u32,
                    None => 10,
                };
            }
            Key::MenuSelect => {
                if let Some(menu) = &ed.menu {
                    ed.menu_select = true;
                    if menu.selected.is_none() {
                        ed.menu_step(true);
                    }
                }
            }
            Key::Home | Key::CtrlA => ed.cursor = line_start(&ed.buf, ed.cursor),
            Key::End | Key::CtrlE => ed.cursor = line_end(&ed.buf, ed.cursor),
            Key::CtrlB => ed.cursor = ed.cursor.saturating_sub(1),
            Key::CtrlF => ed.cursor = (ed.cursor + 1).min(ed.buf.len()),
            Key::CtrlK => {
                ed.snapshot();
                let n = ed.buf.len();
                let c = ed.cursor;
                ed.kill_range(c, n);
            }
            Key::CtrlU => {
                ed.snapshot();
                let c = ed.cursor;
                ed.kill_range(0, c);
            }
            Key::CtrlW => {
                ed.snapshot();
                let st = ed.word_start();
                let c = ed.cursor;
                ed.kill_range(st, c);
            }
            Key::CtrlL => {
                write_all("\x1b[2J\x1b[H");
            }
            Key::CtrlT => {
                if ed.cursor > 0 && ed.cursor < ed.buf.len() {
                    ed.snapshot();
                    ed.buf.swap(ed.cursor - 1, ed.cursor);
                    ed.cursor += 1;
                }
            }
            Key::CtrlY => ed.yank(),
            Key::CtrlQ => {
                ed.shell.pushed_line = Some(ed.line());
                ed.buf.clear();
                ed.cursor = 0;
                return Some(String::new());
            }
            Key::CtrlP => ed.history_move(true),
            Key::CtrlN => ed.history_move(false),
            Key::AltDot => ed.insert_last_word(),
            Key::AltUnderscore => ed.copy_prev_word(),
            Key::HistSearchBack => ed.history_search(false),
            Key::HistSearchFwd => ed.history_search(true),
            Key::KillWholeLine => {
                ed.snapshot();
                ed.kill_range(0, ed.buf.len());
            }
            Key::AcceptAndHold => {
                let l = ed.line();
                ed.shell.pushed_line = Some(l.clone());
                ed.cursor = ed.buf.len();
                ed.redraw(prompt, pw);
                write_all("\n");
                return Some(l);
            }
            Key::ExpandHistory => {
                if let Some(l) = hist_expand(ed.shell, &ed.line()) {
                    ed.buf = l.chars().collect();
                    ed.cursor = ed.buf.len();
                }
            }
            Key::QuotedInsert => {
                if let Some(Key::Char(c)) = read_key() {
                    ed.snapshot();
                    ed.buf.insert(ed.cursor, c);
                    ed.cursor += 1;
                }
            }
            Key::MenuComplete => {
                if ed.menu.is_some() {
                    ed.menu_step(true);
                } else {
                    ed.complete(prompt, pw);
                    if ed.menu.as_ref().is_some_and(|menu| menu.selected.is_none()) {
                        ed.menu_step(true);
                    }
                }
            }
            Key::ReverseMenuComplete => {
                if ed.menu.is_some() {
                    ed.menu_step(false);
                } else {
                    ed.complete(prompt, pw);
                    ed.menu_step(false);
                }
            }
            Key::Redo => ed.redo(),
            Key::CapWord => ed.word_case(0),
            Key::UpWord => ed.word_case(1),
            Key::DownWord => ed.word_case(2),
            Key::TransposeWords => ed.transpose_words(),
            Key::QuoteLine => ed.quote_line(),
            Key::Paste(text) => {
                ed.snapshot();
                for c in text.chars() {
                    ed.buf.insert(ed.cursor, c);
                    ed.cursor += 1;
                }
            }
            Key::ForwardWord => ed.cursor = ed.word_forward_pos(),
            Key::BackwardWord => ed.cursor = ed.word_backward_pos(),
            Key::InferNextHistory => ed.infer_next_history(),
            Key::AcceptAndInferNextHistory => {
                let line = ed.line();
                if let Some(i) = ed.next_history_match() {
                    ed.shell.pushed_line = Some(ed.shell.history[i].clone());
                }
                ed.cursor = ed.buf.len();
                ed.redraw(prompt, pw);
                write_all("\n");
                return Some(line);
            }
            Key::UpSearch => {
                if ed.buf.is_empty() {
                    ed.history_move(true);
                } else {
                    ed.history_search(false);
                }
            }
            Key::DownSearch => {
                if ed.buf.is_empty() {
                    ed.history_move(false);
                } else {
                    ed.history_search(true);
                }
            }
            Key::CtrlUnderscore => ed.undo(),
            Key::CtrlR => ed.incremental_search(false),
            Key::HistPatternSearchBack => ed.incremental_search(true),
            Key::AltB => {
                let n = ed.take_signed_arg();
                if n >= 0 {
                    for _ in 0..n {
                        ed.cursor = ed.word_backward_pos();
                    }
                } else {
                    for _ in 0..(-n) {
                        ed.cursor = ed.word_forward_pos();
                    }
                }
            }
            Key::AltF => {
                let n = ed.take_signed_arg();
                if n >= 0 {
                    for _ in 0..n {
                        ed.cursor = ed.word_forward_pos();
                    }
                } else {
                    for _ in 0..(-n) {
                        ed.cursor = ed.word_backward_pos();
                    }
                }
            }
            Key::AltD => {
                ed.snapshot();
                let e = ed.word_forward_pos();
                let c = ed.cursor;
                ed.kill_range(c, e);
            }
            Key::AltBackspace => {
                ed.snapshot();
                let st = ed.word_backward_pos();
                let c = ed.cursor;
                ed.kill_range(st, c);
            }
            Key::Up => {
                if ed.buf.contains(&'\n') {
                    ed.move_line(true);
                } else {
                    ed.history_move(true);
                }
            }
            Key::Down => {
                if ed.buf.contains(&'\n') {
                    ed.move_line(false);
                } else {
                    ed.history_move(false);
                }
            }
            Key::Tab => ed.complete(prompt, pw),
            Key::Char(c) => {
                if c.is_ascii_digit() && ed.arg.is_some() {
                    let d = c.to_digit(10).unwrap() as i64;
                    let cur = ed.arg.unwrap();
                    ed.arg = Some(if ed.arg_fresh {
                        d
                    } else {
                        cur * ed.arg_base as i64 + d
                    });
                    ed.arg_fresh = false;
                } else if ed.replace_mode {
                    ed.snapshot();
                    if ed.cursor < ed.buf.len() {
                        ed.buf[ed.cursor] = c;
                    } else {
                        ed.buf.insert(ed.cursor, c);
                    }
                    ed.cursor += 1;
                } else {
                    let count = ed.take_arg();
                    ed.snapshot();
                    for _ in 0..count {
                        ed.buf.insert(ed.cursor, c);
                        ed.cursor += 1;
                    }
                }
            }
            Key::SetMark => ed.mark = Some(ed.cursor),
            Key::ExchangeMark => {
                if let Some(m) = ed.mark {
                    let c = ed.cursor;
                    ed.cursor = m.min(ed.buf.len());
                    ed.mark = Some(c);
                }
            }
            Key::KillRegion => {
                if let Some(m) = ed.mark {
                    ed.snapshot();
                    let (a, b) = (m.min(ed.cursor), m.max(ed.cursor));
                    ed.kill_range(a, b);
                    ed.mark = None;
                }
            }
            Key::CopyRegion => {
                if let Some(m) = ed.mark {
                    let (a, b) = (m.min(ed.cursor), m.max(ed.cursor));
                    ed.push_kill(a, b);
                }
            }
            Key::DeleteCharOrList => {
                if ed.cursor < ed.buf.len() {
                    ed.snapshot();
                    ed.buf.remove(ed.cursor);
                } else {
                    ed.complete(prompt, pw);
                }
            }
            Key::CtrlS => ed.history_search(true),
            Key::ExpandWord => ed.expand_word_line(),
            Key::ExpandCmdPath => ed.expand_cmd_path(),
            Key::ExpandAlias => ed.expand_alias_line(),
            Key::ViCmdMode => {
                ed.shell.vi_mode = true;
                ed.vi_command = true;
                if ed.cursor > 0 {
                    ed.cursor -= 1;
                }
            }
            Key::ViInsert => {
                ed.shell.vi_mode = true;
                ed.vi_command = false;
            }
            Key::Beep => write_all("\x07"),
            Key::Redisplay => {}
            Key::CtrlX => {
                if let Some(Key::CtrlX) = read_key() {
                    if let Some(m) = ed.mark {
                        let c = ed.cursor;
                        ed.cursor = m.min(ed.buf.len());
                        ed.mark = Some(c);
                    }
                }
            }
            Key::ExecuteNamedCmd => {
                if let Some(name) = ed.read_prompt_line("execute: ") {
                    ed.shell.zle_last_widget = Some(name.clone());
                    ed.run_named_widget(&name);
                }
            }
            Key::ExecuteLastNamedCmd => {
                if let Some(name) = ed.shell.zle_last_widget.clone() {
                    ed.run_named_widget(&name);
                }
            }

            Key::SplitLine => {
                ed.snapshot();
                ed.buf.insert(ed.cursor, '\n');
                ed.cursor += 1;
            }
            Key::ForwardLine => ed.move_line(false),
            Key::BackwardLine => ed.move_line(true),
            Key::BufferStart => ed.cursor = 0,
            Key::BufferEnd => ed.cursor = ed.buf.len(),
            Key::MagicSpace => {
                let line: String = ed.buf.iter().collect();
                if let Some(expanded) = hist_expand(ed.shell, &line) {
                    ed.buf = expanded.chars().collect();
                    ed.cursor = ed.buf.len();
                }
                ed.snapshot();
                ed.buf.insert(ed.cursor, ' ');
                ed.cursor += 1;
            }
            Key::CopyPrevShellWord => ed.copy_prev_shell_word(),
            Key::SelfInsertUnmeta => ed.self_insert_unmeta(),
            Key::AcceptAndMenuComplete => ed.accept_and_menu_complete(),
            Key::WhatCursorPosition => {
                let msg = match ed.buf.get(ed.cursor).copied() {
                    Some(c) => format!("char: '{}' (0x{:x}), column {}", c, c as u32, ed.cursor),
                    None => "end of line".to_string(),
                };
                write_all("\n");
                write_all(&msg);
                write_all("\n");
            }
            Key::DescribeKeyBriefly => ed.describe_key_briefly(),
            Key::SelectInWord
            | Key::SelectAWord
            | Key::SelectInBlankWord
            | Key::SelectABlankWord
            | Key::SelectInShellWord
            | Key::SelectAShellWord => {
                if ed.vi_visual {
                    let (start, end) = match key {
                        Key::SelectInWord => inner_word_range(&ed.buf, ed.cursor),
                        Key::SelectAWord => a_word_range(&ed.buf, ed.cursor),
                        Key::SelectInBlankWord => inner_blank_word_range(&ed.buf, ed.cursor),
                        Key::SelectABlankWord => a_blank_word_range(&ed.buf, ed.cursor),
                        Key::SelectInShellWord => inner_shell_word_range(&ed.buf, ed.cursor),
                        _ => a_shell_word_range(&ed.buf, ed.cursor),
                    };
                    ed.mark = Some(start);
                    ed.cursor = end.saturating_sub(1).max(start);
                }
            }
            Key::ViJoin => {
                let le = line_end(&ed.buf, ed.cursor);
                if le < ed.buf.len() {
                    ed.snapshot();
                    ed.buf.remove(le);
                    if ed.buf.get(le) != Some(&' ') {
                        ed.buf.insert(le, ' ');
                    }
                    ed.cursor = le;
                }
            }
            Key::Unknown | Key::CtrlG | Key::Esc => {}
        }
        ed.redraw(prompt, pw);
    }
}

// ---------------- History expansion ----------------

fn hist_words(s: &str) -> Vec<String> {
    s.split_whitespace().map(|w| w.to_string()).collect()
}

fn hist_event(shell: &Shell, spec: &str) -> Option<String> {
    let hist = &shell.history;
    let last = hist.last()?;
    match spec {
        "" => Some(last.clone()),
        "$" => hist_words(last).last().cloned(),
        "*" => {
            let w = hist_words(last);
            Some(if w.len() > 1 {
                w[1..].join(" ")
            } else {
                String::new()
            })
        }
        "^" => hist_words(last).get(1).cloned(),
        _ => {
            if let Some(nstr) = spec.strip_prefix('-') {
                if let Ok(n) = nstr.parse::<usize>() {
                    return hist.get(hist.len().checked_sub(n)?).cloned();
                }
            }
            if let Ok(n) = spec.parse::<usize>() {
                return hist.get(n.checked_sub(1)?).cloned();
            }
            if let Some(q) = spec.strip_prefix('?') {
                let needle = q.strip_suffix('?').unwrap_or(q);
                return hist.iter().rev().find(|h| h.contains(needle)).cloned();
            }
            hist.iter().rev().find(|h| h.starts_with(spec)).cloned()
        }
    }
}

fn path_dir(s: &str) -> String {
    match s.rfind('/') {
        Some(0) => "/".to_string(),
        Some(i) => s[..i].to_string(),
        None => s.to_string(),
    }
}

fn path_base(s: &str) -> String {
    match s.rfind('/') {
        Some(i) => s[i + 1..].to_string(),
        None => s.to_string(),
    }
}

fn strip_ext(s: &str) -> String {
    match s.rfind('.') {
        Some(i) => s[..i].to_string(),
        None => s.to_string(),
    }
}

fn ext_only(s: &str) -> String {
    match s.rfind('.') {
        Some(i) => s[i + 1..].to_string(),
        None => String::new(),
    }
}

fn do_subst(s: String, chars: &mut std::iter::Peekable<std::str::Chars>, global: bool) -> String {
    let delim = match chars.next() {
        Some(d) => d,
        None => return s,
    };
    let mut old = String::new();
    for c in chars.by_ref() {
        if c == delim {
            break;
        }
        old.push(c);
    }
    let mut new = String::new();
    for c in chars.by_ref() {
        if c == delim {
            break;
        }
        new.push(c);
    }
    if old.is_empty() {
        return s;
    }
    if global {
        s.replace(&old, &new)
    } else {
        s.replacen(&old, &new, 1)
    }
}

fn apply_mods(mut s: String, mods: &str) -> String {
    let mut chars = mods.chars().peekable();
    while let Some(m) = chars.next() {
        match m {
            'h' => s = path_dir(&s),
            't' => s = path_base(&s),
            'r' => s = strip_ext(&s),
            'e' => s = ext_only(&s),
            'p' | 'q' | 'x' | ':' => {}
            'n' => {
                let mut n = String::new();
                while let Some(d) = chars.peek() {
                    if d.is_ascii_digit() {
                        n.push(chars.next().unwrap());
                    } else {
                        break;
                    }
                }
                let idx: usize = n.parse().unwrap_or(0);
                s = hist_words(&s).get(idx).cloned().unwrap_or_default();
            }
            '$' => s = hist_words(&s).last().cloned().unwrap_or_default(),
            '*' => {
                let w = hist_words(&s);
                s = if w.len() > 1 {
                    w[1..].join(" ")
                } else {
                    String::new()
                };
            }
            'g' => {
                if chars.peek() == Some(&'s') {
                    chars.next();
                    s = do_subst(s, &mut chars, true);
                }
            }
            's' => s = do_subst(s, &mut chars, false),
            _ => {}
        }
    }
    s
}

fn read_modifiers(chars: &mut std::iter::Peekable<std::str::Chars>) -> String {
    let mut mods = String::new();
    loop {
        if chars.peek() != Some(&':') {
            break;
        }
        chars.next();
        match chars.peek().copied() {
            Some(c) if c.is_ascii_digit() => {
                mods.push('n');
                while let Some(d) = chars.peek() {
                    if d.is_ascii_digit() {
                        mods.push(chars.next().unwrap());
                    } else {
                        break;
                    }
                }
            }
            Some('s') => {
                chars.next();
                mods.push('s');
                let delim = match chars.next() {
                    Some(d) => d,
                    None => break,
                };
                mods.push(delim);
                for c in chars.by_ref() {
                    mods.push(c);
                    if c == delim {
                        break;
                    }
                }
                for c in chars.by_ref() {
                    mods.push(c);
                    if c == delim {
                        break;
                    }
                }
            }
            Some('g') => {
                chars.next();
                if chars.peek() == Some(&'s') {
                    chars.next();
                    mods.push_str("gs");
                    let delim = match chars.next() {
                        Some(d) => d,
                        None => break,
                    };
                    mods.push(delim);
                    for c in chars.by_ref() {
                        mods.push(c);
                        if c == delim {
                            break;
                        }
                    }
                    for c in chars.by_ref() {
                        mods.push(c);
                        if c == delim {
                            break;
                        }
                    }
                }
            }
            Some(c) if "htrepqx$*".contains(c) => {
                mods.push(chars.next().unwrap());
            }
            _ => break,
        }
    }
    mods
}

/// Perform csh-style history expansion. Returns None when an event was not
/// found (the line should not be executed).
pub fn hist_expand(shell: &Shell, line: &str) -> Option<String> {
    if !shell.options.hist_expand {
        return Some(line.to_string());
    }
    if !line.contains('!') && !line.starts_with('^') {
        return Some(line.to_string());
    }
    // ^old^new quick substitution on the previous command.
    if let Some(rest) = line.strip_prefix('^') {
        if let Some((old, tail)) = rest.split_once('^') {
            let new = tail.strip_suffix('^').unwrap_or(tail);
            if let Some(last) = shell.history.last() {
                return Some(last.replacen(old, new, 1));
            }
        }
    }
    let mut out = String::with_capacity(line.len());
    let mut chars = line.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                out.push(c);
                if let Some(n) = chars.next() {
                    out.push(n);
                }
            }
            '\'' if !in_double => {
                in_single = !in_single;
                out.push(c);
            }
            '"' if !in_single => {
                in_double = !in_double;
                out.push(c);
            }
            '!' if !in_single => {
                let mut spec = String::new();
                match chars.peek().copied() {
                    Some('!') => {
                        chars.next();
                        spec.push('!');
                    }
                    Some('$') | Some('*') | Some('^') => {
                        spec.push(chars.next().unwrap());
                    }
                    Some('-') => {
                        chars.next();
                        spec.push('-');
                        while chars.peek().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                            spec.push(chars.next().unwrap());
                        }
                    }
                    Some(c) if c.is_ascii_digit() => {
                        while chars.peek().map(|c| c.is_ascii_digit()).unwrap_or(false) {
                            spec.push(chars.next().unwrap());
                        }
                    }
                    Some('?') => {
                        chars.next();
                        spec.push('?');
                        for c in chars.by_ref() {
                            spec.push(c);
                            if c == '?' {
                                break;
                            }
                        }
                    }
                    Some(c) if c.is_alphabetic() || c == '_' => {
                        let _ = c;
                        while let Some(&c) = chars.peek() {
                            if c.is_alphanumeric() || c == '_' || c == '-' {
                                spec.push(chars.next().unwrap());
                            } else {
                                break;
                            }
                        }
                    }
                    _ => {
                        out.push('!');
                        continue;
                    }
                }
                let mods = read_modifiers(&mut chars);
                let lookup = if spec == "!" { "" } else { spec.as_str() };
                match hist_event(shell, lookup) {
                    Some(ev) => out.push_str(&apply_mods(ev, &mods)),
                    None => {
                        eprintln!("rsh: event not found: {spec}");
                        return None;
                    }
                }
            }
            _ => out.push(c),
        }
    }
    Some(out)
}

fn load_history(shell: &mut Shell) {
    let path = shell.get_str("HISTFILE");
    if path.is_empty() {
        return;
    }
    if let Ok(bytes) = std::fs::read(crate::shell::string_to_os(&path)) {
        let content = crate::shell::bytes_to_string(&bytes);
        let max: usize = shell.get_str("HISTSIZE").parse().unwrap_or(10000);
        for line in content.lines() {
            shell.history.push(line.to_string());
        }
        if shell.history.len() > max {
            let cut = shell.history.len() - max;
            shell.history.drain(0..cut);
        }
    }
}

fn save_history(shell: &Shell) {
    let path = shell.get_str("HISTFILE");
    if path.is_empty() {
        return;
    }
    let max: usize = shell.get_str("HISTSIZE").parse().unwrap_or(10000);
    let start = shell.history.len().saturating_sub(max);
    let mut content = shell.history[start..].join("\n");
    content.push('\n');
    let _ = std::fs::write(
        crate::shell::string_to_os(&path),
        crate::shell::string_to_bytes(&content),
    );
}

/// Heuristic: does this input need more lines?
fn needs_continuation(src: &str) -> bool {
    let mut in_single = false;
    let mut in_double = false;
    let mut depth = 0i32;
    let mut chars = src.chars().peekable();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                } else {
                    chars.next();
                }
            }
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '{' | '(' if !in_single && !in_double => depth += 1,
            '}' | ')' if !in_single && !in_double => depth -= 1,
            _ => {}
        }
    }
    in_single || in_double || depth > 0 || src.trim_end().ends_with('\\')
}

/// `vared name`: edit a parameter with the line editor.
pub fn vared(shell: &mut Shell, args: &[String]) -> i32 {
    let mut prompt: Option<String> = None;
    let mut create = false;
    let mut names: Vec<String> = Vec::new();
    let mut i = 0;
    while i < args.len() {
        match args[i].as_str() {
            "-c" => create = true,
            "-p" => {
                i += 1;
                prompt = args.get(i).cloned();
            }
            "-h" | "-e" => {}
            other => names.push(other.to_string()),
        }
        i += 1;
    }
    let name = match names.first() {
        Some(n) => n.clone(),
        None => {
            eprintln!("vared: parameter name required");
            return 1;
        }
    };
    if !create && !shell.var_exists(&name) {
        eprintln!("vared: no such variable: {name}");
        return 1;
    }
    let prompt = prompt.unwrap_or_else(|| format!("{name}> "));
    let mode = match enable_raw() {
        Some(m) => m,
        None => return 1,
    };
    let initial = shell.get_str(&name);
    let line = read_line_edited(shell, &prompt, Some(initial));
    mode.restore();
    match line {
        Some(l) => {
            shell.set_scalar(&name, l);
            0
        }
        None => 1,
    }
}

pub fn run_repl(shell: &mut Shell) -> i32 {
    load_history(shell);
    shell.init_job_control();
    // The shell ignores SIGINT while children run; children reset it.
    unsafe {
        libc::signal(libc::SIGINT, libc::SIG_IGN);
        libc::signal(libc::SIGQUIT, libc::SIG_IGN);
    }
    let mut last_status = 0;
    let mut added_history = Vec::new();
    let mut initial: Option<String> = None;
    loop {
        shell.reap_jobs();
        shell.run_scheduled();
        shell.check_watch();
        let ps1 = prompt::expand_prompt(shell, &shell.get_str("PS1"), false);
        let mode = match enable_raw() {
            Some(m) => m,
            None => break,
        };
        let mut line = match read_line_edited(shell, &ps1, initial.take()) {
            Some(l) => l,
            None => {
                mode.restore();
                break;
            }
        };
        while needs_continuation(&line) {
            let ps2 = prompt::expand_prompt(shell, &shell.get_str("PS2"), false);
            match read_line_edited(shell, &ps2, None) {
                Some(l) => {
                    line.push('\n');
                    line.push_str(&l);
                }
                None => break,
            }
        }
        mode.restore();
        let line = if shell.options.hist_expand {
            match hist_expand(shell, &line) {
                Some(l) => {
                    if l != line {
                        write_all(&l);
                        write_all("\n");
                    }
                    l
                }
                None => continue,
            }
        } else {
            line
        };
        let trimmed = line.trim();
        let nonempty = !trimmed.is_empty();
        if !nonempty {
            continue;
        }
        if !(shell.options.hist_ignore_dups
            && shell.history.last().map(|h| h == &line).unwrap_or(false))
        {
            shell.history.push(line.clone());
            added_history.push(line.clone());
        }
        // Each REPL line is its own fatal-error input unit (P1.18): stale
        // fatal state from a previous aborted line must not leak into the
        // next one (source/eval absorption, child-process trap skipping).
        shell.fatal_exit = false;
        let flow = shell.run_string(&line);
        last_status = flow.status();
        if nonempty {
            initial = shell.pushed_line.take();
        }
        // Only the `exit` builtin ends the REPL (it sets `exiting`).
        // Fatal-class errors (Flow::Exit from expansion_failure et al.)
        // abort the rest of the current line but the REPL continues — zsh
        // interactive behavior, pty-verified (roadmap P1.17).
        match flow {
            Flow::Exit(st) if shell.exiting => return st,
            _ => {}
        }
    }
    let _ = added_history;
    save_history(shell);
    last_status
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shell::Shell;

    fn sh_with(hist: &[&str]) -> Shell {
        let mut s = Shell::new();
        s.options.hist_expand = true;
        s.history = hist.iter().map(|x| x.to_string()).collect();
        s
    }

    #[test]
    fn bang_bang() {
        let s = sh_with(&["echo one two"]);
        assert_eq!(hist_expand(&s, "!!").unwrap(), "echo one two");
        assert_eq!(hist_expand(&s, "echo !!").unwrap(), "echo echo one two");
    }

    #[test]
    fn bang_words() {
        let s = sh_with(&["echo one two"]);
        assert_eq!(hist_expand(&s, "!$").unwrap(), "two");
        assert_eq!(hist_expand(&s, "!*").unwrap(), "one two");
        assert_eq!(hist_expand(&s, "!^").unwrap(), "one");
    }

    #[test]
    fn bang_numbers() {
        let s = sh_with(&["first", "second", "third"]);
        assert_eq!(hist_expand(&s, "!1").unwrap(), "first");
        assert_eq!(hist_expand(&s, "!-2").unwrap(), "second");
        assert_eq!(hist_expand(&s, "!se").unwrap(), "second");
    }

    #[test]
    fn bang_search() {
        let s = sh_with(&["echo alpha", "ls beta"]);
        assert_eq!(hist_expand(&s, "!?alp?").unwrap(), "echo alpha");
    }

    #[test]
    fn modifiers() {
        let s = sh_with(&["ls /tmp/file.txt"]);
        assert_eq!(hist_expand(&s, "!$:h").unwrap(), "/tmp");
        assert_eq!(hist_expand(&s, "!$:t").unwrap(), "file.txt");
        assert_eq!(hist_expand(&s, "!$:r").unwrap(), "/tmp/file");
        assert_eq!(hist_expand(&s, "!$:e").unwrap(), "txt");
        assert_eq!(
            hist_expand(&s, "!$:s/file/thing/").unwrap(),
            "/tmp/thing.txt"
        );
    }

    #[test]
    fn quick_sub() {
        let s = sh_with(&["echo foo bar"]);
        assert_eq!(hist_expand(&s, "^foo^baz").unwrap(), "echo baz bar");
    }

    #[test]
    fn quoting() {
        let s = sh_with(&["echo one"]);
        assert_eq!(hist_expand(&s, "echo '!$'").unwrap(), "echo '!$'");
        assert_eq!(hist_expand(&s, r"echo \!$").unwrap(), r"echo \!$");
    }

    #[test]
    fn not_found() {
        let s = sh_with(&["echo one"]);
        assert!(hist_expand(&s, "!zzz").is_none());
    }

    #[test]
    fn key_notation_matches_zsh() {
        assert_eq!(key_notation(b"\x01"), "\"^A\"");
        assert_eq!(key_notation(b"\x1b[A"), "\"^[[A\"");
        assert_eq!(key_notation(b"\t"), "\"^I\"");
        assert_eq!(key_notation(b"\x7f"), "\"^?\"");
        assert_eq!(key_notation(b"x"), "\"x\"");
        assert_eq!(key_notation(b"\""), "\"\\\"\"");
        assert_eq!(key_notation(b"$"), "\"\\$\"");
        // zsh names the backslash twice (bindztrdup, then dquoting).
        assert_eq!(key_notation(b"\\"), "\"\\\\\\\\\"");
        assert_eq!(key_notation("é".as_bytes()), "\"\\M-C\\M-)\"");
    }
}
