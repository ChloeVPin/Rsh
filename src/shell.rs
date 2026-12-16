//! Shell state: variables, scopes, positional parameters, options, functions,
//! aliases, jobs, and the environment cache used when spawning children.

use crate::ast::{Command, List};
use crate::module_parameter::ModuleParameter;
use std::borrow::Cow;
use std::collections::{BTreeMap, HashMap};
use std::ffi::CString;
use std::path::PathBuf;
use std::rc::Rc;
use std::time::Instant;

#[derive(Clone, Debug)]
pub enum VarValue {
    Scalar(String),
    /// zsh arrays are 1-indexed from the user's perspective; stored 0-based.
    Array(Vec<String>),
    /// Associative array. Insertion order kept for deterministic output.
    Assoc(Vec<(String, String)>),
}

impl VarValue {
    pub fn as_scalar(&self) -> String {
        match self {
            VarValue::Scalar(s) => s.clone(),
            VarValue::Array(a) => a.join(" "),
            VarValue::Assoc(p) => {
                let mut out = Vec::new();
                for (k, v) in p {
                    out.push(v.clone());
                    let _ = k;
                }
                out.join(" ")
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct Var {
    pub value: VarValue,
    pub(crate) module_parameter: Option<ModuleParameter>,
    pub exported: bool,
    pub readonly: bool,
    pub integer: bool,
    pub lower: bool,
    pub upper: bool,
    pub unique: bool,
    /// `typeset -F`/`-E`: (precision, scientific) used when displaying.
    pub float_fmt: Option<(u32, bool)>,
    /// `private`: visible only in the declaring function scope.
    pub private: bool,
    /// PM_SPECIAL: a module/shell-owned parameter (e.g. WATCH after
    /// `zmodload zsh/watch`); shows up as `-special` in `${(t)name}`.
    pub special: bool,
    /// PM_AUTOLOAD stub of `zsh/watch` (zsh module.c add_autoparam): the
    /// parameter exists carrying the module name as its value, and any
    /// reference (read, `${+X}`, `${(t)X}`, subscript, assignment — but
    /// not `unset`, which uses getnode2) fires the autoload trigger that
    /// realizes the whole module. Unsetting a stub removes it; assigning
    /// afterwards creates a plain parameter (probe: `-u; unset WATCH;
    /// WATCH=x` is plain).
    pub watch_stub: bool,
}

impl Default for Var {
    fn default() -> Self {
        Var {
            value: VarValue::Scalar(String::new()),
            module_parameter: None,
            exported: false,
            readonly: false,
            integer: false,
            lower: false,
            upper: false,
            unique: false,
            float_fmt: None,
            private: false,
            special: false,
            watch_stub: false,
        }
    }
}

impl Var {
    pub(crate) fn current_value(&self, shell: &Shell) -> Cow<'_, VarValue> {
        match self.module_parameter {
            Some(ModuleParameter::Clock(clock)) => Cow::Owned(clock.value()),
            Some(ModuleParameter::Sysparams) => Cow::Owned(crate::system::sysparams(shell)),
            _ => Cow::Borrowed(&self.value),
        }
    }

    pub fn scalar(s: impl Into<String>) -> Self {
        Var {
            value: VarValue::Scalar(s.into()),
            ..Default::default()
        }
    }
}

/// Behaviour-affecting options. Defaults follow zsh 5.9 in native mode.
#[derive(Clone, Debug)]
pub struct Options {
    pub sh_word_split: bool,
    pub hist_expand: bool,
    pub null_glob: bool,
    pub nomatch: bool,
    pub glob_dots: bool,
    pub extended_glob: bool,
    pub pipe_fail: bool,
    pub posix_builtins: bool,
    pub errexit: bool,
    pub nounset: bool,
    pub xtrace: bool,
    pub noexec: bool,
    pub allexport: bool,
    pub monitor: bool,
    pub interactive: bool,
    pub login: bool,
    pub rc_quotes: bool,
    pub rc_expand_param: bool,
    pub equals: bool,
    pub brace_expand: bool,
    pub case_glob: bool,
    pub ksh_arrays: bool,
    pub multibyte: bool,
    pub prompt_subst: bool,
    pub auto_cd: bool,
    pub correct: bool,
    pub hist_verify: bool,
    pub share_history: bool,
    pub extended_history: bool,
    pub rcs: bool,
    pub glob_subst: bool,
    pub magic_equal_subst: bool,
    pub cdable_vars: bool,
    pub chase_links: bool,
    pub pushd_silent: bool,
    pub auto_pushd: bool,
    pub pushd_to_home: bool,
    pub hist_ignore_dups: bool,
    pub no_clobber: bool,
    pub append_create: bool,
    pub exec: bool,
    pub single_command: bool,
    pub aliases: bool,
    pub interactive_comments: bool,
    pub multios: bool,
    pub bg_nice: bool,
    pub hash_cmds: bool,
    pub glob_assign: bool,
    pub ignore_braces: bool,
    pub prompt_cr: bool,
    pub prompt_percent: bool,
    pub prompt_sp: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options {
            sh_word_split: false,
            hist_expand: false,
            null_glob: false,
            nomatch: true,
            glob_dots: false,
            extended_glob: false,
            pipe_fail: false,
            posix_builtins: false,
            errexit: false,
            nounset: false,
            xtrace: false,
            noexec: false,
            allexport: false,
            monitor: false,
            interactive: false,
            login: false,
            rc_quotes: false,
            rc_expand_param: false,
            equals: true,
            brace_expand: true,
            case_glob: true,
            ksh_arrays: false,
            multibyte: true,
            prompt_subst: false,
            auto_cd: false,
            correct: false,
            hist_verify: false,
            share_history: false,
            extended_history: false,
            rcs: true,
            glob_subst: false,
            magic_equal_subst: false,
            cdable_vars: false,
            chase_links: false,
            pushd_silent: false,
            auto_pushd: false,
            pushd_to_home: false,
            hist_ignore_dups: false,
            no_clobber: false,
            append_create: false,
            exec: true,
            single_command: false,
            aliases: true,
            interactive_comments: false,
            multios: true,
            bg_nice: true,
            hash_cmds: true,
            glob_assign: true,
            ignore_braces: false,
            prompt_cr: true,
            prompt_percent: true,
            prompt_sp: true,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum JobState {
    Running,
    Stopped,
    Done(i32),
}

#[derive(Clone, Debug)]
pub struct Job {
    pub id: usize,
    pub pgid: i32,
    pub pids: Vec<i32>,
    pub cmd: String,
    pub state: JobState,
    /// Removed from view (`disown`, `&|`, `&!`): not reported, not HUPed.
    pub disowned: bool,
}

/// A keymap target: one of the built-in editor keymaps or a user-created one.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) enum KeymapRef {
    Standard(crate::interactive::Keymap),
    Extra(usize),
}

/// A user-created keymap (`bindkey -N`); the editor itself only uses the
/// built-in keymaps, but bindings can be stored, listed and aliased.
#[derive(Default)]
pub(crate) struct ExtraKeymap {
    pub widgets: BTreeMap<Vec<u8>, String>,
    pub strings: BTreeMap<Vec<u8>, String>,
    pub fallback: Option<KeymapRef>,
}

/// Default keymap name table: the standard maps plus `main`.
pub(crate) fn default_keymap_names() -> BTreeMap<String, KeymapRef> {
    use crate::interactive::Keymap;
    let mut m = BTreeMap::new();
    m.insert(".safe".to_string(), KeymapRef::Standard(Keymap::Safe));
    m.insert("command".to_string(), KeymapRef::Standard(Keymap::Command));
    m.insert("emacs".to_string(), KeymapRef::Standard(Keymap::Emacs));
    m.insert("isearch".to_string(), KeymapRef::Standard(Keymap::Isearch));
    m.insert("main".to_string(), KeymapRef::Standard(Keymap::Emacs));
    m.insert("vicmd".to_string(), KeymapRef::Standard(Keymap::ViCommand));
    m.insert("viins".to_string(), KeymapRef::Standard(Keymap::ViInsert));
    m.insert("viopp".to_string(), KeymapRef::Standard(Keymap::ViOpp));
    m.insert("visual".to_string(), KeymapRef::Standard(Keymap::Visual));
    m
}

pub(crate) fn default_keymap_primary() -> BTreeMap<KeymapRef, String> {
    use crate::interactive::Keymap;
    let mut m = BTreeMap::new();
    for (name, target) in [
        ("emacs", KeymapRef::Standard(Keymap::Emacs)),
        ("viins", KeymapRef::Standard(Keymap::ViInsert)),
        ("vicmd", KeymapRef::Standard(Keymap::ViCommand)),
        ("viopp", KeymapRef::Standard(Keymap::ViOpp)),
        ("visual", KeymapRef::Standard(Keymap::Visual)),
        ("isearch", KeymapRef::Standard(Keymap::Isearch)),
        ("command", KeymapRef::Standard(Keymap::Command)),
    ] {
        m.insert(target, name.to_string());
    }
    m
}

/// zsh special parameters whose assignment has side effects on the process's
/// real/effective user and group IDs (zshparam: UID, EUID, GID, EGID,
/// USERNAME). See `Shell::assign_id_param`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum IdParam {
    Uid,
    Euid,
    Gid,
    Egid,
    Username,
}

impl IdParam {
    pub fn from_name(name: &str) -> Option<IdParam> {
        Some(match name {
            "UID" => IdParam::Uid,
            "EUID" => IdParam::Euid,
            "GID" => IdParam::Gid,
            "EGID" => IdParam::Egid,
            "USERNAME" => IdParam::Username,
            _ => return None,
        })
    }

    pub fn name(self) -> &'static str {
        match self {
            IdParam::Uid => "UID",
            IdParam::Euid => "EUID",
            IdParam::Gid => "GID",
            IdParam::Egid => "EGID",
            IdParam::Username => "USERNAME",
        }
    }

    fn what(self) -> &'static str {
        match self {
            IdParam::Uid => "user ID",
            IdParam::Euid => "effective user ID",
            IdParam::Gid => "group ID",
            IdParam::Egid => "effective group ID",
            IdParam::Username => "user ID",
        }
    }
}

/// Kernel ID state before a batch of ID assignments, so the prefix form
/// (`UID=7 cmd`) can put everything back afterwards.
#[derive(Debug, Clone, Copy)]
pub struct IdSnapshot {
    pub uid: u32,
    pub euid: u32,
    pub gid: u32,
    pub egid: u32,
}

/// A deferred ID assignment from the prefix form: the parameter value is
/// already stored, but the setuid()/setgid() syscall is applied in the
/// parent for in-process commands, or in the forked child for external
/// ones (where a failure skips the command and exits with status 1).
#[derive(Debug, Clone)]
pub struct PendingId {
    pub kind: IdParam,
    pub value: String,
    pub old_var: Option<Var>,
}

pub struct Shell {
    pub global: HashMap<String, Var>,
    /// One map per active function call (dynamic scoping).
    pub scopes: Vec<HashMap<String, Var>>,
    pub positional: Vec<String>,
    pub arg0: String,
    pub positional_stack: Vec<(Vec<String>, String)>,
    pub functions: HashMap<String, Rc<Command>>,
    pub aliases: HashMap<String, String>,
    pub options: Options,
    pub last_status: i32,
    pub pipestatus: Vec<i32>,
    pub last_bg_pid: Option<i32>,
    pub(crate) last_procsubst_pid: i32,
    pub jobs: Vec<Job>,
    pub next_job_id: usize,
    pub traps: HashMap<i32, Rc<List>>,
    pub func_depth: usize,
    pub pid: i32,
    pub start_time: Instant,
    pub env_cache: Option<Vec<CString>>,
    pub path_cache: HashMap<String, PathBuf>,
    pub dir_stack: Vec<String>,
    pub history: Vec<String>,
    pub interactive: bool,
    pub in_subshell: bool,
    pub random_state: u64,
    pub rand48_state: Option<u64>,
    /// Output base of the arithmetic expression currently being evaluated.
    pub arith_output_base: Option<crate::arith::OutputBase>,
    pub gamma_sign: libc::c_int,
    pub(crate) loaded_modules: std::collections::BTreeSet<&'static str>,
    pub(crate) module_aliases: BTreeMap<String, String>,
    // Registrations belong to the resolved module. A visible placeholder
    // holds the module name (possibly an alias) to resolve on invocation.
    pub(crate) module_autoloads: BTreeMap<&'static str, BTreeMap<String, Option<String>>>,
    pub(crate) datetime_strftime: bool,
    pub(crate) math_features: u64,
    pub(crate) system_features: u64,
    pub line_no: usize,
    pub script_name: Option<String>,
    pub source_stack: Vec<String>,
    pub last_arg: String,
    pub exit_trap_ran: bool,
    /// Set when a fatal error (expansion failure, failed ID/readonly
    /// assignment, math error, for-arith header error) aborts a
    /// non-interactive shell. The EXIT-trap suppression marker for the
    /// paths where zsh runs the trap from inside the top-level execlist
    /// and a pending error flag suppresses it: the `-c` mode (gated with
    /// `command_string_input` in `run_main_exit_trap`). Forked children
    /// suppress on `errflag` instead (all modes); script/stdin/interactive
    /// clear the fatal state before the trap runs (zexit semantics), so
    /// they run it even on fatal errors. Always set via `mark_fatal`.
    pub fatal_exit: bool,
    /// zsh's error flag (roadmap P1.12-followup): set by every fatal-class
    /// error via `mark_fatal` in every input mode. While it is set, the
    /// rest of the current command list is skipped (`run_list` mirrors
    /// zsh execlist's `!errflag` loop condition — interactively the REPL
    /// keeps running after the line), a fatal `while`/`until` condition
    /// leaves the loop with the last body status instead of aborting, and
    /// script/stdin modes force a zero final exit status to 1. Cleared at
    /// the start of every `run_string` (each REPL line, command string,
    /// eval) and absorbed by `source`/`eval` input units.
    pub errflag: bool,
    /// True when the top-level input is a `-c` command string: zsh skips the
    /// EXIT trap on fatal errors only in that mode — script-file/stdin input
    /// runs the trap anyway (roadmap P1.15, verified against zsh 5.9).
    pub command_string_input: bool,
    /// Set when an Exit flow should END the interactive session: the `exit`
    /// builtin, an `errexit` abort, or a failed `exec`. The REPL returns on
    /// `Flow::Exit` only when this is set; other Exit flows (fatal-class
    /// errors like a nomatch or a failed ID assignment) abort the rest of
    /// the current line — as zsh does interactively — but the REPL continues
    /// with the next line (roadmap P1.17).
    pub exiting: bool,
    /// ID parameters declared local with a value, paired with their
    /// pre-local value so `pop_scope` can undo the setuid()/setgid() side
    /// effects (roadmap P1.13).
    id_restores: Vec<(IdParam, Option<String>)>,
    /// Per-scope mark into `id_restores` (pushed by `push_scope`, popped by
    /// `pop_scope`) so each scope only restores its own entries.
    scope_id_marks: Vec<usize>,
    pub errexit_suppress: usize,
    pub child_depth: usize,
    pub last_cmdsub_status: Option<i32>,
    /// fds backing process substitutions, closed after the command runs.
    pub pending_fds: Vec<i32>,
    /// Deferred prefix-form ID assignments (`UID=7 cmd`), applied in the
    /// parent or the forked child depending on how the command runs.
    pub pending_ids: Vec<PendingId>,
    /// Kernel IDs + applied kinds recorded before a parent-side ID batch,
    /// consumed by `restore_id_params`.
    pub ids_restore_point: Option<(IdSnapshot, Vec<IdParam>)>,
    /// Saved options for `setopt localoptions` / `emulate -L`, one slot per scope.
    pub local_options: Vec<Option<Options>>,
    /// Compiled regular expressions for `[[ =~ ]]`.
    pub regex_cache: std::collections::HashMap<String, regex::Regex>,
    /// Functions declared with `autoload` but not yet loaded.
    pub autoloads: std::collections::HashSet<String>,
    /// Terminal job control.
    pub shell_pgrp: i32,
    pub tty_fd: i32,
    pub job_control: bool,
    /// Editor kill ring (persists across lines).
    pub kill_ring: Vec<String>,
    /// User overrides keyed by editor keymap and the original input bytes.
    pub(crate) keybindings: HashMap<crate::interactive::Keymap, BTreeMap<Vec<u8>, String>>,
    /// `bindkey -s` string bindings keyed the same way.
    pub(crate) string_bindings: HashMap<crate::interactive::Keymap, BTreeMap<Vec<u8>, String>>,
    /// Keymap name table (including `main` and `.safe`).
    pub(crate) keymap_names: BTreeMap<String, KeymapRef>,
    /// Which name is the primary for each keymap target (for `bindkey -lL`).
    pub(crate) keymap_primary: BTreeMap<KeymapRef, String>,
    /// Keymaps created with `bindkey -N`.
    pub(crate) extra_keymaps: Vec<ExtraKeymap>,
    /// zstyle database: "pattern\0style" -> values.
    pub styles: HashMap<String, Vec<String>>,
    /// Pending MULTIOS copies: captured output + destination list.
    pub pending_multios: Vec<MultioGroup>,
    /// Candidates collected by `compadd` during completion.
    pub comp_candidates: Vec<CompCandidate>,
    /// `compadd -X` explanation shown above the listing.
    pub comp_explanation: Option<String>,
    /// `compadd -x` / `_message` text shown with the listing.
    pub comp_message: Option<String>,
    /// True while a completion function is running.
    pub comp_active: bool,
    /// Commands queued by `sched`: (epoch seconds, command text).
    pub scheduled: Vec<(i64, String)>,
    /// Line stashed by push-line (Ctrl-Q), restored after the next command.
    pub pushed_line: Option<String>,
    /// Vi editing mode (`bindkey -v`).
    pub vi_mode: bool,
    /// Active coprocess.
    pub coproc: Option<Coproc>,
    /// Named pseudo-terminals for `zpty`.
    pub ptys: Vec<(String, Pty)>,
    /// ZLE widget name -> shell function name (`zle -N`).
    pub zle_widgets: HashMap<String, String>,
    /// Per-call matcher override (`_arguments -M`).
    pub matcher_override: Option<Matcher>,
    /// Set by `compcall`; the editor starts completion after the widget.
    pub comp_call_requested: bool,
    /// Set by `zle -K`; the editor switches keymap after the widget.
    pub zle_keymap_request: Option<String>,
    /// Last widget run through `execute-named-cmd`.
    pub zle_last_widget: Option<String>,
    /// Legacy `compctl` registrations.
    pub compctl: HashMap<String, Vec<CompctlAction>>,
    pub compctl_default: Option<Vec<CompctlAction>>,
    /// Extra arguments passed to action functions (`_arguments -O`).
    pub action_extra: Vec<String>,
    /// Names of functions currently executing (outermost first).
    pub func_stack: Vec<String>,
    /// Subshell nesting depth (`$ZSH_SUBSHELL`).
    pub subshell_level: usize,
    /// `zsh/zprof` profiling.
    pub profiling: bool,
    pub profile: HashMap<String, (u64, u64)>,
    /// `zsh/watch` login monitoring. `watch_enabled` tracks the module's
    /// loaded state: zsh registers the preprompt checksched only in boot_,
    /// so the prompt-time check runs only while the module is loaded.
    pub watch_enabled: bool,
    pub watch_seen: Option<std::collections::HashSet<String>>,
    pub last_watch_check: i64,
    /// A `unset`-ed WATCH/watch side whose paramtab node survived as
    /// PM_UNSET (zsh keeps real special nodes on unset; stubs and plain
    /// parameters are removed). The saved Var is restored with its module
    /// attributes by the next assignment — unconditionally, exactly like
    /// zsh clearing PM_UNSET on the surviving node.
    watch_saved_w: Option<Var>,
    watch_saved_a: Option<Var>,
    /// Sessions opened by `ztcp`.
    pub tcp_sessions: Vec<TcpSession>,
}

#[derive(Clone, Debug)]
pub struct TcpSession {
    pub fd: i32,
    pub kind: char,
    pub local_host: String,
    pub local_port: u16,
    pub remote_host: String,
    pub remote_port: u16,
}

#[derive(Clone, Debug)]
pub struct Pty {
    pub master: i32,
    pub pid: i32,
    pub nonblocking: bool,
}

#[derive(Clone, Debug)]
pub struct Coproc {
    /// Write end: shell -> coprocess stdin.
    pub in_fd: i32,
    /// Read end: coprocess stdout -> shell.
    pub out_fd: i32,
}

/// A completion candidate: what gets inserted and what is shown.
#[derive(Clone, Debug)]
pub struct CompCandidate {
    pub insert: String,
    pub display: String,
    /// Completion group name (`compadd -J/-V`).
    pub group: Option<String>,
    /// `-J` groups are sorted; `-V` groups keep insertion order.
    pub sort_group: bool,
}

impl CompCandidate {
    pub fn plain(s: impl Into<String>) -> Self {
        let s = s.into();
        CompCandidate {
            display: s.clone(),
            insert: s,
            group: None,
            sort_group: true,
        }
    }
}

/// Completion matcher derived from the `matcher-list` style.
#[derive(Clone, Debug, Default)]
pub struct Matcher {
    pub case_insensitive: bool,
    pub substring: bool,
}

impl Matcher {
    pub fn matches(&self, cand: &str, prefix: &str) -> bool {
        if prefix.is_empty() {
            return true;
        }
        if self.substring {
            if self.case_insensitive {
                cand.to_lowercase().contains(&prefix.to_lowercase())
            } else {
                cand.contains(prefix)
            }
        } else if self.case_insensitive {
            cand.to_lowercase().starts_with(&prefix.to_lowercase())
        } else {
            cand.starts_with(prefix)
        }
    }
}

/// Ordered `matcher-list`: zsh tries each matcher until one produces matches.
#[derive(Clone, Debug, Default)]
pub struct MatcherList {
    pub list: Vec<Matcher>,
}

impl MatcherList {
    pub fn from_shell(shell: &Shell) -> MatcherList {
        if let Some(m) = &shell.matcher_override {
            return MatcherList {
                list: vec![m.clone()],
            };
        }
        let mut list = Vec::new();
        for (k, v) in &shell.styles {
            if !k.ends_with("matcher-list") {
                continue;
            }
            for spec in v {
                list.push(Matcher {
                    case_insensitive: spec.contains("m:"),
                    substring: spec.contains("r:|") || spec.contains("l:"),
                });
            }
        }
        if list.is_empty() {
            list.push(Matcher::default());
        }
        MatcherList { list }
    }

    /// Indices of candidates matched by the first matcher that matches any.
    pub fn filter_indices(&self, cands: &[String], prefix: &str) -> Vec<usize> {
        for m in &self.list {
            let idx: Vec<usize> = cands
                .iter()
                .enumerate()
                .filter(|(_, c)| m.matches(c, prefix))
                .map(|(i, _)| i)
                .collect();
            if !idx.is_empty() {
                return idx;
            }
        }
        Vec::new()
    }

    pub fn filter(&self, cands: &[String], prefix: &str) -> Vec<String> {
        self.filter_indices(cands, prefix)
            .into_iter()
            .map(|i| cands[i].clone())
            .collect()
    }

    pub fn matches(&self, cand: &str, prefix: &str) -> bool {
        self.list.iter().any(|m| m.matches(cand, prefix))
    }
}

#[derive(Clone, Debug)]
pub enum CompctlAction {
    Files,
    Dirs,
    Commands,
    Variables,
    Keywords,
    Pattern(String),
    Function(String),
}

#[derive(Clone, Debug)]
pub struct MultioGroup {
    pub temp: String,
    /// (path, append)
    pub targets: Vec<(String, bool)>,
}

impl Shell {
    pub fn new() -> Self {
        let mut sh = Shell {
            global: HashMap::with_capacity(64),
            scopes: Vec::new(),
            positional: Vec::new(),
            arg0: "rsh".to_string(),
            positional_stack: Vec::new(),
            functions: HashMap::new(),
            aliases: HashMap::new(),
            options: Options::default(),
            last_status: 0,
            pipestatus: vec![0],
            last_bg_pid: None,
            last_procsubst_pid: 0,
            jobs: Vec::new(),
            next_job_id: 1,
            traps: HashMap::new(),
            func_depth: 0,
            pid: std::process::id() as i32,
            start_time: Instant::now(),
            env_cache: None,
            path_cache: HashMap::new(),
            dir_stack: Vec::new(),
            history: Vec::new(),
            interactive: false,
            in_subshell: false,
            random_state: 0,
            rand48_state: None,
            arith_output_base: None,
            gamma_sign: 0,
            loaded_modules: std::collections::BTreeSet::from(["zsh/main"]),
            module_aliases: BTreeMap::new(),
            module_autoloads: BTreeMap::new(),
            datetime_strftime: false,
            math_features: 0,
            system_features: 0,
            line_no: 1,
            script_name: None,
            source_stack: Vec::new(),
            last_arg: String::new(),
            exit_trap_ran: false,
            fatal_exit: false,
            errflag: false,
            command_string_input: false,
            exiting: false,
            id_restores: Vec::new(),
            scope_id_marks: Vec::new(),
            errexit_suppress: 0,
            child_depth: 0,
            last_cmdsub_status: None,
            pending_fds: Vec::new(),
            pending_ids: Vec::new(),
            ids_restore_point: None,
            local_options: Vec::new(),
            regex_cache: HashMap::new(),
            autoloads: std::collections::HashSet::new(),
            shell_pgrp: 0,
            tty_fd: 0,
            job_control: false,
            kill_ring: Vec::new(),
            keybindings: HashMap::new(),
            string_bindings: HashMap::new(),
            keymap_names: default_keymap_names(),
            keymap_primary: default_keymap_primary(),
            extra_keymaps: Vec::new(),
            styles: HashMap::new(),
            pending_multios: Vec::new(),
            comp_candidates: Vec::new(),
            comp_explanation: None,
            comp_message: None,
            comp_active: false,
            scheduled: Vec::new(),
            pushed_line: None,
            vi_mode: false,
            coproc: None,
            ptys: Vec::new(),
            zle_widgets: HashMap::new(),
            matcher_override: None,
            comp_call_requested: false,
            zle_keymap_request: None,
            zle_last_widget: None,
            compctl: HashMap::new(),
            compctl_default: None,
            action_extra: Vec::new(),
            func_stack: Vec::new(),
            subshell_level: 0,
            profiling: false,
            profile: HashMap::new(),
            watch_enabled: false,
            watch_seen: None,
            last_watch_check: 0,
            watch_saved_w: None,
            watch_saved_a: None,
            tcp_sessions: Vec::new(),
        };
        // Import the environment.
        for (k, v) in std::env::vars_os() {
            let mut var = Var::scalar(os_to_string(&v));
            var.exported = true;
            sh.global.insert(os_to_string(&k), var);
        }
        // ID special parameters are derived from the kernel and user database
        // after the environment import, overriding inherited values (zsh
        // behavior): UID/EUID/GID/EGID/USERNAME plus read-only PPID.
        sh.seed_id_params();
        // getopts state (zsh): OPTIND is an integer initialized to 1 and
        // OPTARG is the empty string; neither is exported.
        let mut optind = Var::scalar("1");
        optind.integer = true;
        sh.global.insert("OPTIND".into(), optind);
        sh.global.insert("OPTARG".into(), Var::scalar(""));
        // zsh/watch is registered (autoloaded) at startup: init_bltinmods
        // marks its parameters and the `log` builtin autoloadable, so
        // WATCH/watch exist as PM_AUTOLOAD stubs whose value is the module
        // name (never observable — any reference realizes them first).
        // LOGCHECK/WATCHFMT do NOT exist until the first realization runs
        // boot_ (probe: fresh `zsh -fc 'print ${+LOGCHECK}'` is 0). A side
        // inherited from the environment is a plain parameter and gets no
        // stub, so it never realizes and never ties (probe: an inherited
        // WATCH keeps its value and stays independent of `watch`).
        sh.register_watch_stubs();
        if !sh.global.contains_key("PATH") {
            sh.global.insert(
                "PATH".into(),
                Var::scalar("/usr/local/bin:/usr/bin:/bin:/usr/sbin:/sbin"),
            );
        }
        if !sh.global.contains_key("IFS") {
            sh.global.insert("IFS".into(), Var::scalar(" \t\n"));
        }
        if !sh.global.contains_key("HOME") {
            if let Some(h) = std::env::var_os("HOME") {
                sh.global
                    .insert("HOME".into(), Var::scalar(h.to_string_lossy().into_owned()));
            }
        }
        let cwd = std::env::current_dir()
            .map(|p| os_to_string(p.as_os_str()))
            .unwrap_or_else(|_| "/".into());
        sh.global.insert("PWD".into(), Var::scalar(cwd));
        if !sh.global.contains_key("OLDPWD") {
            sh.global.insert("OLDPWD".into(), Var::scalar(""));
        }
        if !sh.global.contains_key("PS1") {
            sh.global.insert("PS1".into(), Var::scalar("%m%# "));
        }
        if !sh.global.contains_key("PS2") {
            sh.global.insert("PS2".into(), Var::scalar("> "));
        }
        if !sh.global.contains_key("PS4") {
            sh.global.insert("PS4".into(), Var::scalar("+%N:%i> "));
        }
        if !sh.global.contains_key("RPS1") {
            sh.global.insert("RPS1".into(), Var::scalar(""));
        }
        if !sh.global.contains_key("HISTSIZE") {
            sh.global.insert("HISTSIZE".into(), Var::scalar("10000"));
        }
        if !sh.global.contains_key("HISTFILE") {
            sh.global.insert(
                "HISTFILE".into(),
                Var::scalar(
                    sh.global
                        .get("HOME")
                        .map(|h| format!("{}/.rsh_history", h.value.as_scalar()))
                        .unwrap_or_else(|| ".rsh_history".into()),
                ),
            );
        }
        if !sh.global.contains_key("ZSH_VERSION") {
            if !sh.global.contains_key("fpath") {
                if let Some(fp) = sh.global.get("FPATH").map(|v| v.value.as_scalar()) {
                    if !fp.is_empty() {
                        sh.global.insert(
                            "fpath".into(),
                            Var {
                                value: VarValue::Array(
                                    fp.split(':').map(|s| s.to_string()).collect(),
                                ),
                                ..Default::default()
                            },
                        );
                    }
                }
            }
            sh.global.insert("ZSH_VERSION".into(), Var::scalar("5.9"));
        }
        // zsh defines these unconditionally (they answer 1 to `${+name}` /
        // `$+name` even under non-interactive `-f`); rsh mirrors the
        // no-terminal values. COLUMNS/TTY are terminal-dependent in zsh;
        // the interactive-width deviation is flagged in the P1.14 report.
        if !sh.global.contains_key("histchars") {
            sh.global.insert("histchars".into(), Var::scalar("!^#"));
        }
        if !sh.global.contains_key("ZSH_NAME") {
            sh.global.insert("ZSH_NAME".into(), Var::scalar("zsh"));
        }
        if !sh.global.contains_key("HISTCMD") {
            sh.global.insert("HISTCMD".into(), Var::scalar("0"));
        }
        if !sh.global.contains_key("COLUMNS") {
            sh.global.insert("COLUMNS".into(), Var::scalar("0"));
        }
        if !sh.global.contains_key("TTY") {
            sh.global.insert("TTY".into(), Var::scalar(""));
        }
        sh.global
            .insert("RSH_VERSION".into(), Var::scalar(env!("CARGO_PKG_VERSION")));
        sh.global.insert("SHLVL".into(), Var::scalar("1"));
        // Seed PRNG.
        let seed = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0x1234_5678)
            ^ (sh.pid as u64).wrapping_mul(0x9E37_79B9_7F4A_7C15);
        sh.random_state = seed | 1;
        sh
    }

    // ---- Variables ----

    pub fn get_var(&self, name: &str) -> Option<&Var> {
        let innermost = self.scopes.len().saturating_sub(1);
        for (idx, scope) in self.scopes.iter().enumerate().rev() {
            if let Some(v) = scope.get(name) {
                if v.private && idx != innermost {
                    continue;
                }
                return Some(v);
            }
        }
        self.global.get(name)
    }

    pub fn get_var_mut(&mut self, name: &str) -> Option<&mut Var> {
        let innermost = self.scopes.len().saturating_sub(1);
        for (idx, scope) in self.scopes.iter_mut().enumerate().rev() {
            if let Some(v) = scope.get_mut(name) {
                if v.private && idx != innermost {
                    continue;
                }
                return Some(v);
            }
        }
        self.global.get_mut(name)
    }

    /// Is `name` a private parameter of an enclosing (non-current) scope?
    fn private_outer(&self, name: &str) -> bool {
        let innermost = self.scopes.len().saturating_sub(1);
        self.scopes
            .iter()
            .enumerate()
            .any(|(i, sc)| i != innermost && sc.get(name).map(|v| v.private).unwrap_or(false))
    }

    pub fn get_scalar(&self, name: &str) -> Option<String> {
        self.get_var(name)
            .map(|v| v.current_value(self).as_scalar())
    }

    pub fn get_str(&self, name: &str) -> String {
        self.get_scalar(name).unwrap_or_default()
    }

    pub fn var_exists(&self, name: &str) -> bool {
        self.get_var(name).is_some()
    }

    /// Assign a variable. For the tied WATCH/watch pair (zsh's
    /// Modules/watch.c shares one char** storage between the two) this
    /// also resyncs the other side: WATCH is the colon-joined view of the
    /// watch array. WATCH rejects array values once it exists as a scalar
    /// (zsh: "attempt to assign array value to non-array", fatal); the
    /// module-owned `watch` coerces a scalar value into a one-element
    /// array, while a plain (or created-plain) watch converts its type
    /// like any ordinary variable.
    ///
    /// Assignment goes through zsh's getvalue, so a reference to a stub
    /// side realizes the module first (watch_realize). A side whose
    /// paramtab node survived a `unset` as PM_UNSET resurrects with its
    /// module attributes on the next assignment (probe: `unset WATCH;
    /// WATCH=y` is `-special`); a removed stub or plain parameter creates
    /// a plain variable instead.
    pub fn set_var(&mut self, name: &str, value: VarValue) {
        if matches!(name, "WATCH" | "watch") {
            self.watch_realize_named(name);
            let resurrected = if self.get_var(name).is_none() {
                self.watch_resolve_saved(name)
            } else {
                None
            };
            if name == "WATCH"
                && matches!(value, VarValue::Array(_))
                && self
                    .get_var(name)
                    .is_some_and(|v| !matches!(v.value, VarValue::Array(_)))
            {
                self.error("WATCH: attempt to assign array value to non-array");
                self.mark_fatal();
                return;
            }
            // A scalar value into the array-typed `watch` becomes a
            // one-element array — but only for the module-owned parameter
            // (a plain watch, or a plain creation, converts its type like
            // any ordinary variable; zsh probe: `unset watch; watch=(a b);
            // watch=x` is a scalar).
            let value = match value {
                VarValue::Scalar(s)
                    if name == "watch"
                        && (self.get_var(name).is_some_and(|v| v.special)
                            || resurrected.as_ref().is_some_and(|v| v.special)) =>
                {
                    VarValue::Array(vec![s])
                }
                other => other,
            };
            self.set_var_inner(name, value);
            if let Some(v) = self.get_var_mut(name) {
                if let Some(saved) = &resurrected {
                    v.special = saved.special;
                    v.exported = saved.exported;
                    v.readonly = saved.readonly;
                    v.integer = saved.integer;
                    v.lower = saved.lower;
                    v.upper = saved.upper;
                    v.unique = saved.unique;
                }
            }
            self.sync_watch_tie(name, false);
            return;
        }
        self.set_var_inner(name, value);
    }

    /// Remember a `unset`-ed side of the tied pair for resurrection (zsh
    /// keeps the PM_UNSET paramtab node; rsh holds the Var aside).
    pub fn watch_save_dead(&mut self, name: &str, var: Option<Var>) {
        match name {
            "WATCH" => self.watch_saved_w = var,
            "watch" => self.watch_saved_a = var,
            _ => {}
        }
    }

    /// Consume a dead side's pending resurrection. Real special nodes
    /// survive `unset` as PM_UNSET and the next assignment simply clears
    /// PM_UNSET — unconditional, no arming or poisoning (zsh params.c
    /// unsetparam_pm keeps nodes with `(flags & (PM_SPECIAL|PM_REMOVABLE))
    /// == PM_SPECIAL`; `zmodload -u` removes them via PM_REMOVABLE and
    /// restores the stubs, so nothing is pending afterwards).
    fn watch_resolve_saved(&mut self, name: &str) -> Option<Var> {
        match name {
            "WATCH" => self.watch_saved_w.take(),
            "watch" => self.watch_saved_a.take(),
            _ => None,
        }
    }

    fn set_var_inner(&mut self, name: &str, value: VarValue) {
        if let Err(message) = self.load_autoloaded_parameter(name) {
            self.error(&message);
            return;
        }
        if self.private_outer(name) {
            eprintln!("rsh: {name}: can't change parameter attribute");
            return;
        }
        if name == "PATH" {
            self.invalidate_path();
        }
        // Fast path: a plain variable without special attributes. This is the
        // hot path for loop counters and assignments.
        if !self.options.allexport {
            let plain = match self.get_var(name) {
                Some(v) if v.module_parameter.is_some() => {
                    self.error(&format!("{name}: read-only variable"));
                    return;
                }
                Some(v) => !v.integer && !v.lower && !v.upper && !v.unique,
                None => true,
            };
            if plain {
                let exported = self.get_var(name).map(|v| v.exported).unwrap_or(true);
                if exported {
                    self.env_cache = None;
                }
                for scope in self.scopes.iter_mut().rev() {
                    if let Some(v) = scope.get_mut(name) {
                        v.value = value;
                        return;
                    }
                }
                if let Some(v) = self.global.get_mut(name) {
                    v.value = value;
                    return;
                }
                self.global.insert(
                    name.to_string(),
                    Var {
                        value,
                        ..Default::default()
                    },
                );
                return;
            }
        }
        self.env_cache = None;
        let mut var = match self.get_var(name) {
            Some(v) if v.module_parameter.is_some() => {
                self.error(&format!("{name}: read-only variable"));
                return;
            }
            Some(v) => v.clone(),
            None => Var::default(),
        };
        let mut value = value;
        if var.integer {
            if let VarValue::Scalar(s) = &value {
                let t = s.trim();
                let n = t
                    .parse::<i64>()
                    .ok()
                    .or_else(|| crate::arith::eval_str(self, t).ok());
                if let Some(n) = n {
                    value = VarValue::Scalar(n.to_string());
                }
            }
        }
        if var.lower || var.upper {
            let f = |s: &str| -> String {
                if var.upper {
                    s.to_uppercase()
                } else {
                    s.to_lowercase()
                }
            };
            value = match value {
                VarValue::Scalar(s) => VarValue::Scalar(f(&s)),
                VarValue::Array(a) => VarValue::Array(a.iter().map(|s| f(s)).collect()),
                VarValue::Assoc(a) => {
                    VarValue::Assoc(a.into_iter().map(|(k, v)| (k, f(&v))).collect())
                }
            };
        }
        var.value = value;
        if var.unique {
            if let VarValue::Array(a) = &var.value {
                let mut seen = std::collections::HashSet::new();
                let dedup: Vec<String> = a
                    .iter()
                    .filter(|x| seen.insert((*x).clone()))
                    .cloned()
                    .collect();
                var.value = VarValue::Array(dedup);
            }
        }
        if self.options.allexport {
            var.exported = true;
        }
        // Update nearest existing binding (dynamic scoping), else global.
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                scope.insert(name.to_string(), var);
                return;
            }
        }
        self.global.insert(name.to_string(), var);
    }

    pub fn set_scalar(&mut self, name: &str, value: impl Into<String>) {
        self.set_var(name, VarValue::Scalar(value.into()));
    }

    pub fn set_array(&mut self, name: &str, value: Vec<String>) {
        self.set_var(name, VarValue::Array(value));
    }

    /// Declare a local in the current scope (typeset/local).
    pub fn declare_local(&mut self, name: &str, var: Var) {
        self.env_cache = None;
        if name == "PATH" {
            self.invalidate_path();
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(name.to_string(), var);
        } else {
            self.global.insert(name.to_string(), var);
        }
        if matches!(name, "WATCH" | "watch") {
            self.sync_watch_tie(name, false);
        }
    }

    /// Replace a variable binding outright, preserving its scope (used to
    /// restore temporary command-prefix assignments).
    pub fn set_var_full(&mut self, name: &str, var: Var) {
        self.env_cache = None;
        if name == "PATH" {
            self.invalidate_path();
        }
        if matches!(name, "WATCH" | "watch") {
            self.watch_realize_named(name);
        }
        let existed = self.get_var(name).is_some();
        let resurrected = if matches!(name, "WATCH" | "watch") && !existed {
            self.watch_resolve_saved(name)
        } else {
            None
        };
        for scope in self.scopes.iter_mut().rev() {
            if scope.contains_key(name) {
                scope.insert(name.to_string(), var);
                if matches!(name, "WATCH" | "watch") {
                    self.watch_restore_flags(name, resurrected);
                    self.sync_watch_tie(name, false);
                }
                return;
            }
        }
        self.global.insert(name.to_string(), var);
        if matches!(name, "WATCH" | "watch") {
            self.watch_restore_flags(name, resurrected);
            self.sync_watch_tie(name, false);
        }
    }

    /// Re-apply the attributes of a resurrected WATCH/watch parameter.
    fn watch_restore_flags(&mut self, name: &str, saved: Option<Var>) {
        if let Some(v) = self.get_var_mut(name) {
            if let Some(saved) = saved {
                v.special = saved.special;
                v.exported = saved.exported;
                v.readonly = saved.readonly;
                v.integer = saved.integer;
                v.lower = saved.lower;
                v.upper = saved.upper;
                v.unique = saved.unique;
            }
        }
    }

    /// Remove a variable from the nearest scope, ignoring readonly.
    pub fn unset_var_force(&mut self, name: &str) {
        self.env_cache = None;
        if name == "PATH" {
            self.invalidate_path();
        }
        for scope in self.scopes.iter_mut().rev() {
            if scope.remove(name).is_some() {
                return;
            }
        }
        self.global.remove(name);
    }

    pub fn unset_var(&mut self, name: &str) -> bool {
        self.env_cache = None;
        if name == "PATH" {
            self.invalidate_path();
        }
        for scope in self.scopes.iter_mut().rev() {
            if scope.remove(name).is_some() {
                return true;
            }
        }
        self.global.remove(name).is_some()
    }

    /// Keep the tied WATCH/watch pair in sync (zsh Modules/watch.c: both
    /// parameters view one shared char** array, WATCH colon-joined). Only
    /// a partner that still exists is updated — a removed partner is not
    /// resurrected (zsh keeps each parameter's unset state separate, so
    /// `WATCH=x` after `unset watch` leaves `watch` gone). `unset` selects
    /// the removal semantics: dropping WATCH empties the array (zsh
    /// stdunsetfn -> colonarr setfn(NULL)); dropping watch blanks WATCH
    /// (the shared storage goes away, and the join of nothing is "").
    ///
    /// The tie lives in each paramtab entry, so it only spans two
    /// module-owned (special) entries: a plain side — never module-owned,
    /// or resurrected from a plain saved entry — does not participate (zsh
    /// probe: `unset WATCH; WATCH=(a b)` leaves `watch` untouched). In
    /// unset mode the removed side is already gone; its specialness is the
    /// caller's business (builtin_unset gates on it), here only the partner
    /// is checked.
    pub(crate) fn sync_watch_tie(&mut self, name: &str, unset: bool) {
        let other = if name == "WATCH" { "watch" } else { "WATCH" };
        let partner_tied = self.get_var(other).is_some_and(|v| v.special);
        let self_tied = self.get_var(name).is_some_and(|v| v.special);
        if unset {
            if !partner_tied {
                return;
            }
        } else if !self_tied || !partner_tied {
            return;
        }
        if name == "WATCH" {
            if self.get_var("watch").is_some() {
                let value = if unset {
                    VarValue::Array(Vec::new())
                } else {
                    match self.get_var("WATCH").map(|v| v.value.clone()) {
                        Some(VarValue::Array(a)) => VarValue::Array(a),
                        Some(VarValue::Scalar(s)) => {
                            VarValue::Array(s.split(':').map(str::to_owned).collect())
                        }
                        _ => VarValue::Array(Vec::new()),
                    }
                };
                self.set_var_inner("watch", value);
            }
        } else if name == "watch" && self.get_var("WATCH").is_some() {
            let value = if unset {
                VarValue::Scalar(String::new())
            } else {
                match self.get_var("watch").map(|v| v.value.clone()) {
                    Some(VarValue::Array(a)) => VarValue::Scalar(a.join(":")),
                    Some(VarValue::Scalar(s)) => VarValue::Scalar(s),
                    _ => VarValue::Scalar(String::new()),
                }
            };
            self.set_var_inner("WATCH", value);
        }
    }

    /// Startup registration of the autoloadable `zsh/watch` (zsh
    /// init_bltinmods → bltinmods.list → autofeatures "b:log p:WATCH
    /// p:watch"): the tied pair exist as PM_AUTOLOAD stubs carrying the
    /// module name as their value — a value no observable path can reach,
    /// because any reference realizes the stub first. LOGCHECK/WATCHFMT do
    /// NOT exist yet: boot_ creates them (60 / "%n has %a %l from %m.")
    /// only when the module first loads. A side inherited from the
    /// environment is a plain parameter, gets no stub, and stays
    /// independent of the tie forever (add_autoparam's checkaddparam sees
    /// the node and skips silently under FEAT_IGNORE).
    pub fn register_watch_stubs(&mut self) {
        if self.get_var("WATCH").is_none() {
            let mut v = Var::scalar(String::new());
            v.special = true;
            v.watch_stub = true;
            self.global.insert("WATCH".to_owned(), v);
            self.env_cache = None;
        }
        if self.get_var("watch").is_none() {
            let mut v = Var {
                value: VarValue::Array(Vec::new()),
                ..Default::default()
            };
            v.special = true;
            v.watch_stub = true;
            self.global.insert("watch".to_owned(), v);
            self.env_cache = None;
        }
    }

    /// The zsh getparamnode autoload trigger (params.c:523): a reference
    /// to a PM_AUTOLOAD stub — read, `${+X}`, `${(t)X}`, subscript,
    /// assignment, `$parameters[X]` (but NOT `unset`, which uses getnode2)
    /// — fires ensurefeature → require_module for THAT side. While the
    /// module is unloaded this is a full load whose boot_ then calls
    /// `paramtab->getnode` on the other side too, and that getnode fires
    /// the other side's trigger when it is still a stub (probe: fresh
    /// `print $WATCH` leaves `watch` fully real). A side that is absent
    /// (a removed stub) or plain (environment) never fires and is left
    /// alone (probe: `unset watch; WATCH=x` leaves `watch` gone and the
    /// module unloaded). Realizing is silent: stub → real never fails
    /// checkaddparam.
    pub fn watch_realize(&mut self, side: &str) {
        // The trigger fires for the REFERENCED side only (params.c
        // getparamnode): a reference to a side that is absent, plain, or
        // already real never loads the module (probe: after `unset WATCH`
        // removes the stub, `WATCH=x` stays plain even though `watch` is
        // still a stub).
        if !self.get_var(side).is_some_and(|v| v.watch_stub) {
            return;
        }
        if !self.loaded_modules.contains("zsh/watch") {
            self.loaded_modules.insert("zsh/watch");
            // do_module_features([side]) promotes the referenced stub to
            // a real special node...
            self.watch_make_real(side, watch_empty_value(side));
            // ...and boot_'s paramtab->getnode on the other side fires
            // its trigger too when that side is still a stub (by then
            // require_module finds the module loaded, so this is just
            // do_module_features([other])). An absent or plain other
            // side is left alone (probe ME: `unset watch; WATCH=a:b`
            // leaves `watch` gone).
            let other = if side == "WATCH" { "watch" } else { "WATCH" };
            if self.get_var(other).is_some_and(|v| v.watch_stub) {
                self.watch_make_real(other, watch_empty_value(other));
            }
            // boot_ ran: the preprompt checksched is registered and the
            // two auxiliary parameters get their defaults when absent.
            self.watch_boot_defaults();
            self.watch_enabled = true;
        } else {
            // Loaded with the stub side left over (only reachable via
            // partial `zsh/watch -F`): do_module_features alone promotes
            // the stub — no boot_, no defaults.
            self.watch_make_real(side, watch_empty_value(side));
        }
    }

    /// Name-gated convenience wrapper for call sites that resolve an
    /// arbitrary parameter name (expansion, assignment, typeset).
    pub fn watch_realize_named(&mut self, name: &str) {
        if matches!(name, "WATCH" | "watch") {
            self.watch_realize(name);
        }
    }

    /// Turn a stub side into a real special node with the given (empty)
    /// value — zsh's checkaddparam drops the stub and addparamdef creates
    /// the fresh partab node whose u.data points at the shared char**.
    fn watch_make_real(&mut self, name: &str, value: VarValue) {
        if let Some(v) = self.get_var_mut(name) {
            v.value = value;
            v.special = true;
            v.watch_stub = false;
        }
        self.env_cache = None;
    }

    /// boot_'s auxiliary parameters: LOGCHECK (integer, 60) and WATCHFMT
    /// are created only when absent, so user settings survive — including
    /// across unload/reload (cleanup_ does not touch them: they are not
    /// partab entries).
    pub fn watch_boot_defaults(&mut self) {
        if !self.var_exists("LOGCHECK") {
            let mut v = Var::scalar("60");
            v.integer = true;
            self.set_var_full("LOGCHECK", v);
        }
        if !self.var_exists("WATCHFMT") {
            self.set_var_full("WATCHFMT", Var::scalar("%n has %a %l from %m."));
        }
    }

    /// `zmodload -u zsh/watch` on a module that is not loaded: zsh keeps
    /// the modulestab entry, so the -u succeeds (rc=0) and the stub
    /// restore re-adds any side whose stub was removed by an `unset`
    /// (probe: `zmodload; unset WATCH; zmodload -u` → +WATCH is 1 again).
    /// Real and plain sides cannot exist while unloaded.
    pub fn restore_watch_stubs(&mut self) {
        self.register_watch_stubs();
    }

    /// `zmodload zsh/watch` parameter installation (Modules/watch.c
    /// partab via checkaddparam/addparamdef). Runs on a fresh load AND on
    /// a load of an already-loaded module: require_module still calls
    /// do_module_features, which re-adds any side whose paramdef pointer
    /// is unset — stubs, missing sides, and collided plain sides (probe:
    /// a collided environment WATCH makes every later load report 2).
    ///
    /// Per side: a stub or missing side becomes a real special node; a
    /// real special side (set or PM_UNSET) is kept; a plain side cannot
    /// be added — zsh prints "Can't add module parameter" + "error when
    /// adding parameter" and the load status becomes 2 while the module
    /// still loads. A created side reads the shared char** storage, so it
    /// adopts the other side's current value on a reload (probe MC: a
    /// re-created WATCH joins the live `watch` array); on a fresh load
    /// boot_'s mkarray(NULL) resets the storage afterwards, so created
    /// sides start empty (probe: `zmodload` fresh → WATCH=""). Returns
    /// zsh's load status (0 or 2).
    pub fn init_watch_params(&mut self, fresh: bool) -> i32 {
        let mut status = 0;
        // WATCH side: a stub is replaced by its real node (zsh
        // checkaddparam); a real special side (set or PM_UNSET) is kept;
        // a plain side (environment or an earlier collision) cannot be
        // added — zsh's addparamdef fails and the load reports 2; a
        // missing side is created, unless a pending resurrection marks a
        // surviving PM_UNSET node the load keeps instead (probe HC:
        // `unset WATCH watch; zmodload` leaves +WATCH 0).
        let create_w = match self.get_var("WATCH") {
            Some(v) if v.watch_stub => true,
            Some(v) if v.special => false,
            Some(_) => {
                self.error("Can't add module parameter `WATCH': parameter already exists");
                self.error("zsh/watch: error when adding parameter `WATCH'");
                status = 2;
                false
            }
            None if self.watch_saved_w.is_some() => false,
            None => true,
        };
        if create_w {
            // WATCH is the scalar view of the shared storage: the joined
            // form (probe MC: a re-created WATCH adopts "p:q").
            let joined = if fresh {
                String::new()
            } else {
                self.watch_shared_array().join(":")
            };
            let mut v = Var::scalar(joined);
            v.special = true;
            v.watch_stub = false;
            self.global.insert("WATCH".to_owned(), v);
            self.env_cache = None;
        }
        // watch side: same rules; the array side adopts the shared storage
        // directly (probe IC: an empty WATCH yields an empty array).
        let create_a = match self.get_var("watch") {
            Some(v) if v.watch_stub => true,
            Some(v) if v.special => false,
            Some(_) => {
                self.error("Can't add module parameter `watch': parameter already exists");
                self.error("zsh/watch: error when adding parameter `watch'");
                status = 2;
                false
            }
            None if self.watch_saved_a.is_some() => false,
            None => true,
        };
        if create_a {
            let storage = if fresh {
                Vec::new()
            } else {
                self.watch_shared_array()
            };
            let mut v = Var {
                value: VarValue::Array(storage),
                ..Default::default()
            };
            v.special = true;
            v.watch_stub = false;
            self.global.insert("watch".to_owned(), v);
            self.env_cache = None;
        }
        status
    }

    /// The shared char** storage as rsh models it: the value of the other
    /// real special side (WATCH colon-splits, `watch` is the array). A
    /// missing or plain partner means empty storage (probe IC: creating
    /// `watch` with an empty WATCH yields an empty array, not [""]).
    fn watch_shared_array(&self) -> Vec<String> {
        for (name, scalar) in [("WATCH", true), ("watch", false)] {
            if let Some(v) = self.get_var(name) {
                if v.special && !v.watch_stub {
                    match &v.value {
                        VarValue::Scalar(s) if scalar && !s.is_empty() => {
                            return s.split(':').map(str::to_owned).collect()
                        }
                        VarValue::Array(a) if !scalar => return a.clone(),
                        _ => {}
                    }
                }
            }
        }
        Vec::new()
    }

    /// `zmodload -u zsh/watch`: cleanup_ removes the module's own paramdef
    /// entries — every real special side (set or PM_UNSET) is dropped from
    /// paramtab and restored as a stub; pending resurrections die with
    /// them. Stub sides are removed and re-added (net: stub), plain sides
    /// (environment or load-time collisions) are skipped — their paramdef
    /// pointer was never set — and keep their values without gaining a
    /// stub. LOGCHECK/WATCHFMT are not partab entries and survive
    /// untouched (probe F1: values persist across unload).
    pub fn clear_watch_params(&mut self) {
        self.watch_saved_w = None;
        self.watch_saved_a = None;
        for name in ["WATCH", "watch"] {
            let real = self
                .get_var(name)
                .is_some_and(|v| v.special && !v.watch_stub);
            if real {
                self.unset_var_force(name);
            }
        }
        // The stub restore re-adds every side that has no node now (the
        // removed reals and anything an earlier `unset` of a stub took
        // away); existing stubs and plain sides are left as they are.
        self.register_watch_stubs();
    }

    pub fn export_var(&mut self, name: &str, exported: bool) {
        self.env_cache = None;
        if let Some(v) = self.get_var_mut(name) {
            if exported && !matches!(v.value, VarValue::Scalar(_)) && v.module_parameter.is_some() {
                return;
            }
            if exported && !v.exported {
                if let Some(ModuleParameter::Clock(clock)) = v.module_parameter {
                    v.value = clock.value();
                }
            }
            v.exported = exported;
        }
    }

    pub fn push_scope(&mut self) {
        self.scopes.push(HashMap::new());
        self.local_options.push(None);
        self.scope_id_marks.push(self.id_restores.len());
    }

    /// Record a fatal-class error (expansion failure, failed ID/readonly
    /// assignment, math error, ...): zsh's error flag is set in EVERY input
    /// mode — the rest of the current command list is skipped everywhere
    /// (`run_list` mirrors execlist's `!errflag` loop condition; the REPL
    /// keeps running after the line, P1.17), a fatal `while`/`until`
    /// condition leaves the loop with the last body status, forked children
    /// suppress their EXIT trap, and script/stdin input forces a zero final
    /// status to 1 — plus `fatal_exit`, the non-interactive marker for the
    /// `-c`/finish paths. Every fatal site goes through here.
    pub fn mark_fatal(&mut self) {
        self.errflag = true;
        if !self.interactive {
            self.fatal_exit = true;
        }
    }

    /// Pop a scope, restoring any ID parameters declared local within it
    /// (roadmap P1.13): the kernel IDs go back to their pre-local values and
    /// `assign_id_param` reseeds the variables. Returns Err for a failed
    /// UID-family restore syscall — fatal, like a failed assignment (the
    /// caller converts its flow to `Flow::Exit`); USERNAME failures are
    /// reported and skipped, as everywhere else.
    pub fn pop_scope(&mut self) -> Result<(), String> {
        let popped = self.scopes.pop();
        let resync_watch = popped
            .as_ref()
            .is_some_and(|scope| scope.contains_key("WATCH") || scope.contains_key("watch"));
        if popped
            .as_ref()
            .is_some_and(|scope| scope.contains_key("PATH"))
        {
            self.env_cache = None;
            self.invalidate_path();
        }
        if resync_watch {
            // A local WATCH/watch went out of scope: resync the tied pair
            // from the now-visible globals (zsh restores the shared
            // storage when the local dies). Both directions are a fixed
            // point once the first resync ran.
            self.sync_watch_tie("WATCH", false);
            self.sync_watch_tie("watch", false);
        }
        if let Some(Some(opts)) = self.local_options.pop() {
            self.options = opts;
        }
        let mark = self.scope_id_marks.pop().unwrap_or(0);
        if self.id_restores.len() <= mark {
            return Ok(());
        }
        let tail: Vec<(IdParam, Option<String>)> = self.id_restores.drain(mark..).collect();
        let mut reported: Option<String> = None;
        for (kind, old) in tail.into_iter().rev() {
            let Some(old) = old else { continue };
            if let Err(e) = self.assign_id_param(kind, &old) {
                if kind == IdParam::Username {
                    // Report but never fail (zsh).
                    self.error(&e);
                } else {
                    reported = Some(e);
                    break;
                }
            }
        }
        match reported {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Record an ID parameter declared local with a value so `pop_scope`
    /// restores the kernel IDs when the scope exits.
    pub fn push_id_restore(&mut self, kind: IdParam, old_value: Option<String>) {
        self.id_restores.push((kind, old_value));
    }

    /// Save current options to be restored when the current function returns
    /// (`setopt localoptions`, `emulate -L`).
    pub fn save_local_options(&mut self) {
        if let Some(slot) = self.local_options.last_mut() {
            if slot.is_none() {
                *slot = Some(self.options.clone());
            }
        }
    }

    pub fn push_positional(&mut self, args: Vec<String>, arg0: String) {
        self.positional_stack.push((
            std::mem::take(&mut self.positional),
            std::mem::replace(&mut self.arg0, arg0),
        ));
        self.positional = args;
    }

    pub fn pop_positional(&mut self) {
        if let Some((args, a0)) = self.positional_stack.pop() {
            self.positional = args;
            self.arg0 = a0;
        }
    }

    pub fn random(&mut self) -> u32 {
        // xorshift64*
        let mut x = self.random_state;
        x ^= x >> 12;
        x ^= x << 25;
        x ^= x >> 27;
        self.random_state = x;
        (x.wrapping_mul(0x2545_F491_4F6C_DD1D) >> 33) as u32 % 32768
    }

    // ---- Options ----

    // ---------------- ID special parameters (UID/EUID/GID/EGID/USERNAME) ----

    fn id_snapshot(&self) -> IdSnapshot {
        IdSnapshot {
            uid: unsafe { libc::getuid() },
            euid: unsafe { libc::geteuid() },
            gid: unsafe { libc::getgid() },
            egid: unsafe { libc::getegid() },
        }
    }

    /// Seed UID/EUID/GID/EGID/USERNAME from the kernel and user database and
    /// PPID from the parent process. zsh derives all of them at startup and
    /// overrides inherited environment values; PPID is read-only.
    pub fn seed_id_params(&mut self) {
        self.reseed_id_params();
        let ppid = unsafe { libc::getppid() };
        let mut v = Var::scalar(ppid.to_string());
        v.integer = true;
        v.readonly = true;
        self.global.insert("PPID".into(), v);
    }

    /// Re-read the kernel IDs and the passwd username into the five special
    /// parameters, preserving their attributes. Called at startup and after
    /// every successful ID change so side effects are reflected (setuid()
    /// also changes EUID; USERNAME follows UID).
    pub fn reseed_id_params(&mut self) {
        let ids = [
            ("UID", unsafe { libc::getuid() }),
            ("EUID", unsafe { libc::geteuid() }),
            ("GID", unsafe { libc::getgid() }),
            ("EGID", unsafe { libc::getegid() }),
        ];
        for (name, id) in ids {
            let mut v = self.get_var(name).cloned().unwrap_or_default();
            v.value = VarValue::Scalar(id.to_string());
            v.integer = true;
            self.set_var_full(name, v);
        }
        let uid = unsafe { libc::getuid() };
        let pw = unsafe { libc::getpwuid(uid) };
        let username = if pw.is_null() {
            String::new()
        } else {
            unsafe { std::ffi::CStr::from_ptr((*pw).pw_name) }
                .to_string_lossy()
                .into_owned()
        };
        let mut v = self.get_var("USERNAME").cloned().unwrap_or_default();
        v.value = VarValue::Scalar(username);
        self.set_var_full("USERNAME", v);
    }

    /// Apply one ID assignment. The value goes through arithmetic evaluation
    /// (`UID=i` uses $i, `UID=0x10` is 16, leading zeros are decimal, unknown
    /// names evaluate to 0), exactly as zsh evaluates integer parameters.
    ///
    /// On syscall failure the parameters are left untouched and Err carries
    /// the message: for UID/EUID/GID/EGID zsh treats this as fatal (the rest
    /// of the command list is skipped, status 1); for USERNAME it only prints
    /// and continues with status 0. An unknown username is silently ignored.
    pub fn assign_id_param(&mut self, kind: IdParam, raw: &str) -> Result<(), String> {
        if kind == IdParam::Username {
            return self.assign_username(raw);
        }
        let value = crate::arith::eval_str(self, raw)?;
        let rc = match kind {
            IdParam::Uid => unsafe { libc::setuid(value as libc::uid_t) },
            IdParam::Euid => unsafe { libc::seteuid(value as libc::uid_t) },
            IdParam::Gid => unsafe { libc::setgid(value as libc::gid_t) },
            _ => unsafe { libc::setegid(value as libc::gid_t) },
        };
        if rc != 0 {
            return Err(format!(
                "failed to change {}: {}",
                kind.what(),
                last_errno_text()
            ));
        }
        self.reseed_id_params();
        Ok(())
    }

    fn assign_username(&mut self, name: &str) -> Result<(), String> {
        let Ok(cname) = std::ffi::CString::new(name) else {
            return Ok(());
        };
        let pw = unsafe { libc::getpwnam(cname.as_ptr()) };
        if pw.is_null() {
            // Unknown name: zsh ignores the assignment silently.
            return Ok(());
        }
        let (uid, gid) = unsafe { ((*pw).pw_uid, (*pw).pw_gid) };
        if unsafe { libc::setgid(gid) } != 0 {
            return Err(format!("failed to change group ID: {}", last_errno_text()));
        }
        if unsafe { libc::setuid(uid) } != 0 {
            return Err(format!("failed to change user ID: {}", last_errno_text()));
        }
        self.reseed_id_params();
        Ok(())
    }

    /// Apply deferred prefix-form ID assignments in the current process.
    /// Records a restore point first; on failure every parameter of the batch
    /// is rolled back to its old value and Err is returned.
    pub fn apply_pending_ids(&mut self, pending: Vec<PendingId>) -> Result<(), String> {
        if pending.is_empty() {
            return Ok(());
        }
        self.ids_restore_point =
            Some((self.id_snapshot(), pending.iter().map(|p| p.kind).collect()));
        for p in &pending {
            if let Err(e) = self.assign_id_param(p.kind, &p.value) {
                for q in &pending {
                    match &q.old_var {
                        Some(v) => self.set_var_full(q.kind.name(), v.clone()),
                        None => self.unset_var_force(q.kind.name()),
                    }
                }
                return Err(e);
            }
        }
        Ok(())
    }

    /// Restore the kernel IDs after an in-process prefix-form batch. UID-family
    /// failures are fatal (Err); USERNAME failures are printed and skipped
    /// with zsh's short-circuit (a failed setgid() restore skips setuid()).
    pub fn restore_id_params(&mut self) -> Result<(), String> {
        let (snap, kinds) = match self.ids_restore_point.take() {
            Some(x) => x,
            None => return Ok(()),
        };
        let mut reported: Option<String> = None;
        for kind in kinds.iter().rev() {
            let rc = match kind {
                IdParam::Uid => unsafe { libc::setuid(snap.uid) },
                IdParam::Euid => unsafe { libc::seteuid(snap.euid) },
                IdParam::Gid => unsafe { libc::setgid(snap.gid) },
                IdParam::Egid => unsafe { libc::setegid(snap.egid) },
                IdParam::Username => {
                    // Restore both IDs; report but never fail.
                    if unsafe { libc::setgid(snap.gid) } != 0 {
                        eprintln!("rsh: failed to change group ID: {}", last_errno_text());
                    } else if unsafe { libc::setuid(snap.uid) } != 0 {
                        eprintln!("rsh: failed to change user ID: {}", last_errno_text());
                    }
                    continue;
                }
            };
            if rc != 0 {
                reported = Some(format!(
                    "failed to change {}: {}",
                    kind.what(),
                    last_errno_text()
                ));
                break;
            }
        }
        match reported {
            Some(e) => Err(e),
            None => Ok(()),
        }
    }

    /// Normalize an option name: uppercase, strip underscores.
    fn canon_option(name: &str) -> String {
        name.chars()
            .filter(|c| *c != '_')
            .map(|c| c.to_ascii_uppercase())
            .collect()
    }

    pub fn set_option(&mut self, name: &str, value: bool) -> bool {
        let c = Self::canon_option(name);
        let o = &mut self.options;
        match c.as_str() {
            "SHWORDSPLIT" => o.sh_word_split = value,
            "HISTEXPAND" => o.hist_expand = value,
            "NULLGLOB" => o.null_glob = value,
            "NOMATCH" => o.nomatch = value,
            "GLOBDOTS" | "DOTGLOB" => o.glob_dots = value,
            "EXTENDEDGLOB" => o.extended_glob = value,
            "PIPEFAIL" => o.pipe_fail = value,
            "POSIXBUILTINS" => o.posix_builtins = value,
            "ERREXIT" => o.errexit = value,
            "NOUNSET" => o.nounset = value,
            "XTRACE" => o.xtrace = value,
            "NOEXEC" => o.noexec = value,
            "ALLEXPORT" => o.allexport = value,
            "MONITOR" => o.monitor = value,
            "INTERACTIVE" => o.interactive = value,
            "LOGIN" => o.login = value,
            "RCQUOTES" => o.rc_quotes = value,
            "RCEXPANDPARAM" => o.rc_expand_param = value,
            "EQUALS" => o.equals = value,
            "BRACEEXPAND" => o.brace_expand = value,
            "CASEGLOB" => o.case_glob = value,
            "KSHARRAYS" => o.ksh_arrays = value,
            "MULTIBYTE" => o.multibyte = value,
            "PROMPTSUBST" => o.prompt_subst = value,
            "AUTOCD" => o.auto_cd = value,
            "CORRECT" | "CORRECTALL" => o.correct = value,
            "HISTVERIFY" => o.hist_verify = value,
            "SHAREHISTORY" => o.share_history = value,
            "EXTENDEDHISTORY" => o.extended_history = value,
            "RCS" => o.rcs = value,
            "GLOBSUBST" => o.glob_subst = value,
            "MAGICEQUALSUBST" => o.magic_equal_subst = value,
            "CDABLEVARS" => o.cdable_vars = value,
            "CHASELINKS" => o.chase_links = value,
            "PUSHDISILENT" => o.pushd_silent = value,
            "AUTOPUSHD" => o.auto_pushd = value,
            "PUSHDTOHOME" => o.pushd_to_home = value,
            "HISTIGNOREDUPS" => o.hist_ignore_dups = value,
            "NOCLOBBER" => o.no_clobber = value,
            "CLOBBER" => o.no_clobber = !value,
            "APPENDCREATE" => o.append_create = value,
            "EXEC" => o.exec = value,
            "SINGLECOMMAND" => o.single_command = value,
            "ALIASES" => o.aliases = value,
            "INTERACTIVECOMMENTS" => o.interactive_comments = value,
            "MULTIOS" => o.multios = value,
            "BGNICE" => o.bg_nice = value,
            "HASHCMDS" => o.hash_cmds = value,
            "GLOBASSIGN" => o.glob_assign = value,
            "IGNOREBRACES" => o.ignore_braces = value,
            "PROMPTCR" => o.prompt_cr = value,
            "PROMPTPERCENT" => o.prompt_percent = value,
            "PROMPTSP" => o.prompt_sp = value,
            _ => return false,
        }
        true
    }

    pub fn get_option(&self, name: &str) -> Option<bool> {
        let c = Self::canon_option(name);
        let o = &self.options;
        Some(match c.as_str() {
            "SHWORDSPLIT" => o.sh_word_split,
            "HISTEXPAND" => o.hist_expand,
            "NULLGLOB" => o.null_glob,
            "NOMATCH" => o.nomatch,
            "GLOBDOTS" | "DOTGLOB" => o.glob_dots,
            "EXTENDEDGLOB" => o.extended_glob,
            "PIPEFAIL" => o.pipe_fail,
            "POSIXBUILTINS" => o.posix_builtins,
            "ERREXIT" => o.errexit,
            "NOUNSET" => o.nounset,
            "XTRACE" => o.xtrace,
            "NOEXEC" => o.noexec,
            "ALLEXPORT" => o.allexport,
            "MONITOR" => o.monitor,
            "INTERACTIVE" => o.interactive,
            "LOGIN" => o.login,
            "RCQUOTES" => o.rc_quotes,
            "RCEXPANDPARAM" => o.rc_expand_param,
            "EQUALS" => o.equals,
            "BRACEEXPAND" => o.brace_expand,
            "CASEGLOB" => o.case_glob,
            "KSHARRAYS" => o.ksh_arrays,
            "MULTIBYTE" => o.multibyte,
            "PROMPTSUBST" => o.prompt_subst,
            "AUTOCD" => o.auto_cd,
            "CORRECT" | "CORRECTALL" => o.correct,
            "HISTVERIFY" => o.hist_verify,
            "SHAREHISTORY" => o.share_history,
            "EXTENDEDHISTORY" => o.extended_history,
            "RCS" => o.rcs,
            "GLOBSUBST" => o.glob_subst,
            "MAGICEQUALSUBST" => o.magic_equal_subst,
            "CDABLEVARS" => o.cdable_vars,
            "CHASELINKS" => o.chase_links,
            "PUSHDISILENT" => o.pushd_silent,
            "AUTOPUSHD" => o.auto_pushd,
            "PUSHDTOHOME" => o.pushd_to_home,
            "HISTIGNOREDUPS" => o.hist_ignore_dups,
            "NOCLOBBER" => o.no_clobber,
            "CLOBBER" => !o.no_clobber,
            "APPENDCREATE" => o.append_create,
            "EXEC" => o.exec,
            "SINGLECOMMAND" => o.single_command,
            "ALIASES" => o.aliases,
            "INTERACTIVECOMMENTS" => o.interactive_comments,
            "MULTIOS" => o.multios,
            "BGNICE" => o.bg_nice,
            "HASHCMDS" => o.hash_cmds,
            "GLOBASSIGN" => o.glob_assign,
            "IGNOREBRACES" => o.ignore_braces,
            "PROMPTCR" => o.prompt_cr,
            "PROMPTPERCENT" => o.prompt_percent,
            "PROMPTSP" => o.prompt_sp,
            _ => return None,
        })
    }

    // ---- Environment ----

    pub fn build_env(&mut self) -> &[CString] {
        if self.env_cache.is_none() {
            let mut env = Vec::with_capacity(self.global.len());
            // Scopes shadow globals for exported locals too.
            let mut seen: HashMap<&str, ()> = HashMap::new();
            for scope in self.scopes.iter().rev() {
                for (k, v) in scope {
                    if v.exported && !seen.contains_key(k.as_str()) {
                        if let Some(s) = make_env(k, &v.value) {
                            env.push(s);
                        }
                        seen.insert(k, ());
                    }
                }
            }
            for (k, v) in &self.global {
                if v.exported && !seen.contains_key(k.as_str()) {
                    if let Some(s) = make_env(k, &v.value) {
                        env.push(s);
                    }
                }
            }
            self.env_cache = Some(env);
        }
        self.env_cache.as_ref().unwrap()
    }

    pub fn path_dirs(&self) -> Vec<PathBuf> {
        self.get_str("PATH")
            .split(':')
            .filter(|s| !s.is_empty())
            .map(|s| PathBuf::from(string_to_os(s)))
            .collect()
    }

    pub fn find_command(&mut self, name: &str) -> Option<PathBuf> {
        if name.contains('/') {
            return Some(PathBuf::from(string_to_os(name)));
        }
        if let Some(p) = self.path_cache.get(name) {
            return Some(p.clone());
        }
        for dir in self.path_dirs() {
            let cand = dir.join(string_to_os(name));
            if is_executable(&cand) {
                self.path_cache.insert(name.to_string(), cand.clone());
                return Some(cand);
            }
        }
        None
    }

    pub(crate) fn keymap_widgets_mut(
        &mut self,
        target: KeymapRef,
    ) -> &mut BTreeMap<Vec<u8>, String> {
        match target {
            KeymapRef::Standard(m) => self.keybindings.entry(m).or_default(),
            KeymapRef::Extra(i) => &mut self.extra_keymaps[i].widgets,
        }
    }

    pub(crate) fn keymap_strings_mut(
        &mut self,
        target: KeymapRef,
    ) -> &mut BTreeMap<Vec<u8>, String> {
        match target {
            KeymapRef::Standard(m) => self.string_bindings.entry(m).or_default(),
            KeymapRef::Extra(i) => &mut self.extra_keymaps[i].strings,
        }
    }

    /// `bindkey -d`: drop every keymap and binding, then restore defaults.
    pub(crate) fn reset_keymaps(&mut self) {
        self.keybindings.clear();
        self.string_bindings.clear();
        self.extra_keymaps.clear();
        self.keymap_names = default_keymap_names();
        self.keymap_primary = default_keymap_primary();
        self.vi_mode = false;
    }

    pub fn hash_invalidate(&mut self) {
        self.path_cache.clear();
    }

    fn invalidate_path(&mut self) {
        self.hash_invalidate();
        // The $commands pseudo-association also derives from PATH.
        self.global.remove("commands");
    }

    /// Look up a style by matching stored context patterns against `query`;
    /// the most specific (longest) matching pattern wins.
    pub fn zstyle_lookup(&self, query: &str, style: &str) -> Option<Vec<String>> {
        let mut best: Option<(usize, Vec<String>)> = None;
        for (k, v) in &self.styles {
            let (pat, sty) = match k.split_once('\u{0}') {
                Some(x) => x,
                None => continue,
            };
            if sty != style {
                continue;
            }
            if crate::glob::pattern_match(pat, query, true) {
                let score = pat.len();
                if best.as_ref().map(|(s, _)| score > *s).unwrap_or(true) {
                    best = Some((score, v.clone()));
                }
            }
        }
        best.map(|(_, v)| v)
    }

    pub fn compile_regex(&mut self, pat: &str) -> Result<regex::Regex, String> {
        if let Some(r) = self.regex_cache.get(pat) {
            return Ok(r.clone());
        }
        let r = regex::Regex::new(pat).map_err(|e| format!("bad regex: {e}"))?;
        if self.regex_cache.len() > 256 {
            self.regex_cache.clear();
        }
        self.regex_cache.insert(pat.to_string(), r.clone());
        Ok(r)
    }

    pub fn change_dir(&mut self, dir: &str) -> Result<(), String> {
        let target = if dir == "-" {
            let old = self.get_str("OLDPWD");
            if old.is_empty() {
                return Err("cd: no previous directory".into());
            }
            old
        } else {
            dir.to_string()
        };
        let old = self.get_str("PWD");
        let logical = if target.starts_with('/') {
            normalize_path(&target)
        } else {
            normalize_path(&format!("{old}/{target}"))
        };
        if std::env::set_current_dir(string_to_os(&target)).is_err() {
            return Err(format!("cd: no such file or directory: {target}"));
        }
        let new = if self.options.chase_links {
            std::env::current_dir()
                .map(|p| os_to_string(p.as_os_str()))
                .unwrap_or(logical)
        } else {
            logical
        };
        self.set_scalar("OLDPWD", old);
        self.set_scalar("PWD", new);
        Ok(())
    }
}

/// Lexically normalize an absolute path: collapse `.`, `..` and `//`.
pub fn normalize_path(p: &str) -> String {
    let mut stack: Vec<&str> = Vec::new();
    for comp in p.split('/') {
        match comp {
            "" | "." => {}
            ".." => {
                stack.pop();
            }
            c => stack.push(c),
        }
    }
    format!("/{}", stack.join("/"))
}

fn make_env(k: &str, v: &VarValue) -> Option<CString> {
    let val = match v {
        VarValue::Scalar(s) => s.clone(),
        VarValue::Array(a) => a.join(":"),
        VarValue::Assoc(p) => p
            .iter()
            .map(|(k, v)| format!("{k}={v}"))
            .collect::<Vec<_>>()
            .join(";"),
    };
    CString::new(string_to_bytes(&format!("{k}={val}"))).ok()
}

// ---------------- Byte-preserving strings ----------------
//
// Shell text is a Rust String, which must be valid UTF-8. To carry arbitrary
// bytes (non-UTF-8 filenames, raw input), invalid bytes are encoded as
// U+10FF00 + byte (supplementary private use area B), and a literal character
// in that range is escaped with U+10FEFF. Conversions happen only at OS
// boundaries.

const BYTE_ESCAPE_BASE: u32 = 0x10FF00;
const BYTE_ESCAPE_MARK: u32 = 0x10FEFF;

pub fn bytes_to_string(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        match std::str::from_utf8(&bytes[i..]) {
            Ok(valid) => {
                push_escaped_text(&mut out, valid);
                break;
            }
            Err(e) => {
                let good = e.valid_up_to();
                if good > 0 {
                    let text = std::str::from_utf8(&bytes[i..i + good]).unwrap();
                    push_escaped_text(&mut out, text);
                    i += good;
                }
                let bad = e.error_len().unwrap_or(bytes.len() - i - good);
                for _ in 0..bad {
                    if i >= bytes.len() {
                        break;
                    }
                    out.push(char::from_u32(BYTE_ESCAPE_BASE + bytes[i] as u32).unwrap());
                    i += 1;
                }
            }
        }
    }
    out
}

/// The empty initial value of a realized zsh/watch side: WATCH is the
/// scalar (colon-joined) view, `watch` the array (Modules/watch.c shares
/// one char**; boot_'s mkarray(NULL) resets it to empty on load).
fn watch_empty_value(side: &str) -> VarValue {
    if side == "WATCH" {
        VarValue::Scalar(String::new())
    } else {
        VarValue::Array(Vec::new())
    }
}

fn push_escaped_text(out: &mut String, text: &str) {
    for c in text.chars() {
        let u = c as u32;
        if u == BYTE_ESCAPE_MARK || (BYTE_ESCAPE_BASE..=BYTE_ESCAPE_BASE + 0xFF).contains(&u) {
            out.push(char::from_u32(BYTE_ESCAPE_MARK).unwrap());
        }
        out.push(c);
    }
}

/// Inverse of bytes_to_string.
pub fn string_to_bytes(s: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(s.len());
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        let u = c as u32;
        if u == BYTE_ESCAPE_MARK {
            if let Some(n) = chars.next() {
                let mut buf = [0u8; 4];
                out.extend_from_slice(n.encode_utf8(&mut buf).as_bytes());
            }
        } else if (BYTE_ESCAPE_BASE..=BYTE_ESCAPE_BASE + 0xFF).contains(&u) {
            out.push((u - BYTE_ESCAPE_BASE) as u8);
        } else {
            let mut buf = [0u8; 4];
            out.extend_from_slice(c.encode_utf8(&mut buf).as_bytes());
        }
    }
    out
}

/// Interpret a string as raw bytes (each byte one Latin-1 char). Used when
/// the MULTIBYTE option is off, matching zsh's byte semantics.
pub fn byte_chars(s: &str) -> String {
    string_to_bytes(s)
        .into_iter()
        .map(|b| char::from_u32(b as u32).unwrap())
        .collect()
}

pub fn os_to_string(os: &std::ffi::OsStr) -> String {
    use std::os::unix::ffi::OsStrExt;
    bytes_to_string(os.as_bytes())
}

pub fn string_to_os(s: &str) -> std::ffi::OsString {
    use std::os::unix::ffi::OsStringExt;
    std::ffi::OsString::from_vec(string_to_bytes(s))
}

static LOCALE_IS_C: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(true);

/// Called once after setlocale(): record whether collation is plain byte order.
pub fn init_locale() {
    let r = unsafe {
        libc::strcoll(
            b"a\0".as_ptr() as *const libc::c_char,
            b"B\0".as_ptr() as *const libc::c_char,
        )
    };
    // In C/C.UTF-8, "a" sorts after "B"; in most other locales before it.
    LOCALE_IS_C.store(r > 0, std::sync::atomic::Ordering::Relaxed);
}

/// Locale-aware string collation (glob result ordering).
pub fn collate(a: &str, b: &str) -> std::cmp::Ordering {
    if a == b {
        return std::cmp::Ordering::Equal;
    }
    if LOCALE_IS_C.load(std::sync::atomic::Ordering::Relaxed) {
        return a.cmp(b);
    }
    match (std::ffi::CString::new(a), std::ffi::CString::new(b)) {
        (Ok(ca), Ok(cb)) => {
            let r = unsafe { libc::strcoll(ca.as_ptr(), cb.as_ptr()) };
            r.cmp(&0)
        }
        _ => a.cmp(b),
    }
}

/// strerror() for the calling thread's last errno, as zsh words its
/// "failed to change ..." messages: no "(os error N)" suffix and the first
/// letter lowercased ("operation not permitted", "invalid argument").
fn last_errno_text() -> String {
    let err = std::io::Error::last_os_error();
    let mut text = match err.raw_os_error() {
        Some(code) => unsafe { std::ffi::CStr::from_ptr(libc::strerror(code)) }
            .to_string_lossy()
            .into_owned(),
        None => err.to_string(),
    };
    if let Some(first) = text.get(0..1) {
        let lowered = first.to_ascii_lowercase();
        if lowered != *first {
            text.replace_range(0..1, &lowered);
        }
    }
    text
}

pub fn is_executable(path: &std::path::Path) -> bool {
    use std::os::unix::fs::PermissionsExt;
    match std::fs::metadata(path) {
        Ok(md) => md.is_file() && md.permissions().mode() & 0o111 != 0,
        Err(_) => false,
    }
}

pub(crate) fn find_default_command(name: &str) -> Option<PathBuf> {
    use std::ffi::OsString;
    use std::os::unix::ffi::OsStringExt;
    use std::sync::OnceLock;

    if name.contains('/') {
        return None;
    }
    static PATH: OnceLock<OsString> = OnceLock::new();
    let path = PATH.get_or_init(|| {
        let size = unsafe { libc::confstr(libc::_CS_PATH, std::ptr::null_mut(), 0) };
        if size != 0 {
            let mut bytes = vec![0u8; size];
            let written = unsafe { libc::confstr(libc::_CS_PATH, bytes.as_mut_ptr().cast(), size) };
            if (2..=size).contains(&written) {
                bytes.truncate(written - 1);
                return OsString::from_vec(bytes);
            }
        }
        OsString::from("/bin:/usr/bin")
    });
    let name = string_to_os(name);
    std::env::split_paths(path)
        .filter(|dir| dir.is_absolute())
        .map(|dir| dir.join(&name))
        .find(|candidate| is_executable(candidate))
}

pub const OPTION_NAMES: &[&str] = &[
    "aliases",
    "allexport",
    "appendcreate",
    "autocd",
    "autopushd",
    "bgnice",
    "braceexpand",
    "caseglob",
    "cdablevars",
    "chaselinks",
    "clobber",
    "correct",
    "equals",
    "errexit",
    "exec",
    "extendedglob",
    "extendedhistory",
    "functionargzero",
    "globassign",
    "globdots",
    "globsubst",
    "hashcmds",
    "histexpand",
    "histignoredups",
    "histverify",
    "ignorebraces",
    "interactive",
    "interactivecomments",
    "ksharrays",
    "login",
    "magicequalsubst",
    "monitor",
    "multibyte",
    "multios",
    "nomatch",
    "nounset",
    "nullglob",
    "pipefail",
    "posixbuiltins",
    "promptcr",
    "promptpercent",
    "promptsp",
    "promptsubst",
    "pushdtohome",
    "pushdsilent",
    "rcquotes",
    "rcexpandparam",
    "rcs",
    "sharehistory",
    "shwordsplit",
    "singlecommand",
    "xtrace",
];
