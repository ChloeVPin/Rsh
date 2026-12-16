//! Interpreter: evaluates the AST, runs builtins in-process, spawns external
//! commands and pipelines, and manages control flow.

use crate::arith;
use crate::ast::*;
use crate::builtins;
use crate::expand::{self, Context};
use crate::parser;
use crate::proc::{self, ResolvedRedir, ResolvedTarget};
use crate::shell::{Job, JobState, Shell, Var, VarValue};

#[derive(Debug, Clone, Copy)]
pub enum Flow {
    Normal(i32),
    Break(u32),
    Continue(u32),
    Return(i32),
    Exit(i32),
}

impl Flow {
    pub fn status(&self) -> i32 {
        match self {
            Flow::Normal(s) | Flow::Return(s) | Flow::Exit(s) => *s,
            Flow::Break(_) | Flow::Continue(_) => 0,
        }
    }
    pub fn is_normal(&self) -> bool {
        matches!(self, Flow::Normal(_))
    }
}

impl Shell {
    pub fn error(&self, msg: &str) {
        eprintln!("rsh: {msg}");
    }

    /// Fatal-error flow shared by every fatal class (expansion failures,
    /// for-arith header errors, ...): report, close pending fds, return
    /// Exit(1). `mark_fatal` records the sticky state only in non-interactive
    /// shells — interactively the line aborts but the REPL continues and
    /// children keep their EXIT traps (roadmap P1.15/P1.17).
    fn fatal_flow(&mut self, msg: &str) -> Flow {
        self.error(msg);
        self.close_pending_fds();
        self.mark_fatal();
        Flow::Exit(1)
    }

    /// Handle a `pop_scope` ID-restore result at a function exit: a failed
    /// restore of a function-local ID parameter is fatal — it overrides the
    /// body's flow and aborts the caller's list with the body's status
    /// (zsh). Returns None when the restore succeeded.
    fn id_restore_flow(&mut self, r: Result<(), String>, st: i32) -> Option<Flow> {
        match r {
            Err(e) => {
                self.error(&e);
                self.mark_fatal();
                Some(Flow::Exit(st))
            }
            Ok(()) => None,
        }
    }

    /// zsh treats expansion failures as fatal in non-interactive shells.
    /// Interactively the rest of the line is still aborted (Exit flow —
    /// pty-verified: `print *.zzzNo; print AF` prints no AF) but no fatal
    /// state is recorded: the REPL continues, the EXIT trap runs at session
    /// end and statuses are not overridden (roadmap P1.17).
    fn expansion_failure(&mut self, e: String) -> Flow {
        self.fatal_flow(&e)
    }

    /// Fatal error in a `for ((...))` arithmetic header (parse or eval),
    /// reported at the point the offending header part is reached (roadmap
    /// P1.16); same model as expansion failures.
    fn for_arith_fatal(&mut self, msg: &str) -> Flow {
        self.fatal_flow(msg)
    }

    // ---------------- Lists and pipelines ----------------

    pub fn run_list(&mut self, list: &List) -> Flow {
        for item in list {
            if self.errflag {
                // zsh's execlist stops before running any further sublist
                // once a fatal-class error has set the error flag (its loop
                // condition checks `!errflag`); the last status is kept as
                // the list's result. Interactively this aborts the rest of
                // the line while the REPL continues (P1.17). Reaching here
                // means a nested construct swallowed the fatal's Exit flow
                // (the while/until condition quirk) — direct fatals abort
                // via flow propagation instead.
                return Flow::Normal(self.last_status);
            }
            if item.background {
                let st = self.spawn_background(&item.and_or);
                if item.disown != 0 {
                    if let Some(job) = self.jobs.last_mut() {
                        job.disowned = true;
                        if item.disown == 2 {
                            let pgid = job.pgid;
                            let pids = job.pids.clone();
                            unsafe {
                                if self.job_control && pgid > 0 {
                                    libc::kill(-pgid, libc::SIGCONT);
                                } else {
                                    for pid in pids {
                                        libc::kill(pid, libc::SIGCONT);
                                    }
                                }
                            }
                        }
                    }
                }
                self.last_status = st;
                continue;
            }
            let flow = self.run_and_or(&item.and_or);
            match flow {
                Flow::Normal(st) => {
                    self.last_status = st;
                    self.check_pending_trap();
                    if st != 0 && self.options.errexit && self.errexit_suppress == 0 {
                        // errexit ends the session: flag `exiting` so the
                        // interactive REPL returns (a fatal-class line abort
                        // must NOT end it — roadmap P1.17).
                        self.exiting = true;
                        return Flow::Exit(st);
                    }
                }
                other => {
                    self.check_pending_trap();
                    return other;
                }
            }
        }
        Flow::Normal(self.last_status)
    }

    /// Run the EXIT trap once, unless it already ran or the skip flag is
    /// set. Shared by `run_exit_trap` (children: skip on any fatal error)
    /// and `run_main_exit_trap` (main shell: mode-dependent skip).
    fn run_exit_trap_skipping(&mut self, skip: bool) {
        if let Some(trap) = self.traps.get(&0).cloned() {
            if !self.exit_trap_ran && !skip {
                self.exit_trap_ran = true;
                // zexit() does `errflag = 0` before dotrap(SIGEXIT), so a
                // fatal error earlier in the shell must not truncate the
                // trap body.
                self.errflag = false;
                self.errexit_suppress += 1;
                self.run_list(&trap);
            }
        }
    }

    /// Run the EXIT trap in a subshell/command-substitution child. A fatal
    /// error inside the child suppresses the trap — zsh runs the child's
    /// trap from the tail of the top-level execlist, where a pending errflag
    /// suppresses dotrap, regardless of the parent's input mode (pty-
    /// verified: an interactive parent still skips the child trap when the
    /// fatal happened inside the child). The child's errflag only reflects
    /// the child's own execution: `run_string` clears it at the start of
    /// every input unit, so a fatal in an earlier REPL line cannot leak in.
    pub fn run_exit_trap(&mut self) {
        self.run_exit_trap_skipping(self.errflag);
    }

    /// EXIT trap for the main shell at exit. In `-c` command-string mode a
    /// fatal error skips the trap (zsh), but script-file/stdin input runs it
    /// anyway — verified against zsh 5.9: `zsh -f script` runs the trap on
    /// nomatch/ID/math failures while `zsh -fc '...'` skips it (P1.15).
    pub fn run_main_exit_trap(&mut self) {
        self.run_exit_trap_skipping(self.fatal_exit && self.command_string_input);
    }

    /// Run a trap for a signal delivered since the last check.
    pub fn check_pending_trap(&mut self) {
        let sig = PENDING_SIGNAL.swap(0, std::sync::atomic::Ordering::SeqCst);
        if sig == 0 {
            return;
        }
        if let Some(list) = self.traps.get(&sig).cloned() {
            let saved = self.last_status;
            self.errexit_suppress += 1;
            let _ = self.run_list(&list);
            self.errexit_suppress -= 1;
            self.last_status = saved;
        }
    }

    pub fn run_and_or(&mut self, ao: &AndOr) -> Flow {
        let mut flow = self.run_pipeline(&ao.first);
        let mut status = flow.status();
        for (op, p) in &ao.rest {
            if !flow.is_normal() {
                return flow;
            }
            let should_run = match op {
                AndOrOp::And => status == 0,
                AndOrOp::Or => status != 0,
            };
            if should_run {
                flow = self.run_pipeline(p);
                status = flow.status();
            }
        }
        self.last_status = status;
        flow
    }

    pub fn run_pipeline(&mut self, p: &Pipeline) -> Flow {
        if p.coproc {
            return self.run_coproc(p);
        }
        if p.timed {
            return self.run_timed(p);
        }
        if p.cmds.len() == 1 {
            let saved = self.errexit_suppress;
            if p.bang {
                self.errexit_suppress += 1;
            }
            let flow = self.run_command(&p.cmds[0]);
            self.errexit_suppress = saved;
            let raw = flow.status();
            self.pipestatus = vec![raw];
            let st = if p.bang {
                if raw == 0 {
                    1
                } else {
                    0
                }
            } else {
                raw
            };
            self.last_status = st;
            return match flow {
                Flow::Normal(_) => Flow::Normal(st),
                other => other,
            };
        }

        let n = p.cmds.len();
        // zsh runs the last element of a pipeline in the current shell unless
        // it is an explicit subshell or must be forked (external command).
        let last_parent = n > 1 && self.last_runs_in_parent(&p.cmds[n - 1]);
        let mut pipes: Vec<(i32, i32)> = Vec::with_capacity(n - 1);
        for _ in 0..n - 1 {
            match proc::pipe() {
                Ok(x) => pipes.push(x),
                Err(e) => {
                    self.error(&e);
                    for (r, w) in &pipes {
                        proc::close(*r);
                        proc::close(*w);
                    }
                    return Flow::Normal(1);
                }
            }
        }
        let mut pids: Vec<Option<i32>> = vec![None; n];
        let mut pgid: Option<i32> = None;
        // Fork the downstream elements first so a parent-run head can never
        // block on a full pipe. A parent-run last element is excluded.
        let fork_end = if last_parent { n - 1 } else { n };
        for i in 1..fork_end {
            match proc::fork() {
                Ok(0) => {
                    if self.job_control {
                        match pgid {
                            Some(g) => unsafe {
                                libc::setpgid(0, g);
                            },
                            None => unsafe {
                                libc::setpgid(0, 0);
                            },
                        }
                    }
                    self.job_control = false;
                    self.subshell_level += 1;
                    let _ = proc::dup2(pipes[i - 1].0, 0);
                    if i < n - 1 {
                        let _ = proc::dup2(pipes[i].1, 1);
                        if p.stderr_pipe.get(i).copied().unwrap_or(false) {
                            let _ = proc::dup2(pipes[i].1, 2);
                        }
                    }
                    for (r, w) in &pipes {
                        proc::close(*r);
                        proc::close(*w);
                    }
                    proc::reset_child_signals();
                    let flow = match &p.cmds[i].kind {
                        CommandKind::Simple(sc) if p.cmds[i].redirs.is_empty() => {
                            self.child_depth = 1;
                            self.run_simple(sc)
                        }
                        _ => self.run_command(&p.cmds[i]),
                    };
                    proc::exit_now(flow.status());
                }
                Ok(pid) => {
                    if self.job_control {
                        let g = pgid.unwrap_or(pid);
                        unsafe {
                            libc::setpgid(pid, g);
                        }
                        if pgid.is_none() {
                            pgid = Some(pid);
                        }
                    }
                    pids[i] = Some(pid)
                }
                Err(e) => {
                    self.error(&e);
                    for (r, w) in &pipes {
                        proc::close(*r);
                        proc::close(*w);
                    }
                    return Flow::Normal(1);
                }
            }
        }
        // Head element: run a pure builtin in this process when possible,
        // otherwise fork it like any other element.
        let mut head_status: Option<i32> = None;
        // The parent writes into pipes[0]; it must not keep the read end open
        // or a large write would block forever instead of seeing EPIPE. When
        // the last element runs in the parent it needs that read end instead.
        if !(last_parent && n == 2) {
            proc::close(pipes[0].0);
            pipes[0].0 = -1;
        }
        if let Some(g) = pgid {
            self.give_terminal(g);
        }
        if !last_parent && !p.stderr_pipe.first().copied().unwrap_or(false) {
            head_status = self.try_run_pipeline_head(&p.cmds[0], pipes[0].1);
        }
        if head_status.is_none() {
            match proc::fork() {
                Ok(0) => {
                    if self.job_control {
                        if let Some(g) = pgid {
                            unsafe {
                                libc::setpgid(0, g);
                            }
                        }
                    }
                    self.job_control = false;
                    self.subshell_level += 1;
                    let _ = proc::dup2(pipes[0].1, 1);
                    if p.stderr_pipe.first().copied().unwrap_or(false) {
                        let _ = proc::dup2(pipes[0].1, 2);
                    }
                    for (r, w) in &pipes {
                        proc::close(*r);
                        proc::close(*w);
                    }
                    proc::reset_child_signals();
                    let flow = match &p.cmds[0].kind {
                        CommandKind::Simple(sc) if p.cmds[0].redirs.is_empty() => {
                            self.child_depth = 1;
                            self.run_simple(sc)
                        }
                        _ => self.run_command(&p.cmds[0]),
                    };
                    proc::exit_now(flow.status());
                }
                Ok(pid) => {
                    if self.job_control {
                        let g = pgid.unwrap_or(pid);
                        unsafe {
                            libc::setpgid(pid, g);
                        }
                        if pgid.is_none() {
                            pgid = Some(pid);
                        }
                    }
                    pids[0] = Some(pid)
                }
                Err(e) => {
                    self.error(&e);
                    for (r, w) in &pipes {
                        proc::close(*r);
                        proc::close(*w);
                    }
                    return Flow::Normal(1);
                }
            }
        }
        for (j, (r, w)) in pipes.iter().enumerate() {
            if last_parent && j == n - 2 {
                // Keep the read end that feeds the parent-run last element.
                proc::close(*w);
            } else {
                proc::close(*r);
                proc::close(*w);
            }
        }
        let last_flow = if last_parent {
            let read_fd = pipes[n - 2].0;
            let saved = unsafe { libc::dup(0) };
            let _ = proc::dup2(read_fd, 0);
            proc::close(read_fd);
            let flow = self.run_command(&p.cmds[n - 1]);
            if saved >= 0 {
                let _ = proc::dup2(saved, 0);
                proc::close(saved);
            }
            Some(flow)
        } else {
            None
        };
        let last_status = last_flow.as_ref().map(|f| f.status());
        let mut statuses = Vec::with_capacity(n);
        let mut stopped_pids: Vec<i32> = Vec::new();
        for (i, pid) in pids.iter().enumerate() {
            match pid {
                Some(pid) => {
                    if self.job_control {
                        let (s, stop) = proc::wait_pid_untraced(*pid);
                        if stop {
                            stopped_pids.push(*pid);
                        }
                        statuses.push(s);
                    } else {
                        statuses.push(proc::wait_pid(*pid));
                    }
                }
                None => statuses.push(if i == 0 {
                    head_status.unwrap_or(0)
                } else if i + 1 == n {
                    last_status.unwrap_or(0)
                } else {
                    0
                }),
            }
        }
        if self.job_control {
            self.take_terminal();
        }
        if !stopped_pids.is_empty() {
            let cmd = Self::pipeline_display(p);
            let id = self.add_job(
                pgid.unwrap_or(0),
                stopped_pids,
                cmd.clone(),
                JobState::Stopped,
            );
            eprintln!("[{id}] suspended  {cmd}");
            return Flow::Normal(128 + libc::SIGTSTP);
        }
        self.pipestatus = statuses.clone();
        let st = if self.options.pipe_fail {
            statuses
                .iter()
                .rev()
                .find(|s| **s != 0)
                .copied()
                .unwrap_or(0)
        } else {
            *statuses.last().unwrap_or(&0)
        };
        let st = if p.bang {
            if st == 0 {
                1
            } else {
                0
            }
        } else {
            st
        };
        self.last_status = st;
        match last_flow {
            Some(Flow::Exit(c)) => Flow::Exit(c),
            Some(Flow::Return(c)) => Flow::Return(c),
            Some(Flow::Break(c)) => Flow::Break(c),
            Some(Flow::Continue(c)) => Flow::Continue(c),
            _ => Flow::Normal(st),
        }
    }

    /// Whether a pipeline's last element runs in this shell (zsh runs
    /// builtins, functions and compound commands there, but forks explicit
    /// subshells and external commands).
    fn last_runs_in_parent(&self, cmd: &Command) -> bool {
        match &cmd.kind {
            CommandKind::Subshell(_) => false,
            CommandKind::Simple(sc) => match sc.words.first() {
                None => true,
                Some(w) => match w.as_literal() {
                    Some(name) => {
                        crate::builtins::is_builtin(self, name) || self.functions.contains_key(name)
                    }
                    None => false,
                },
            },
            _ => true,
        }
    }

    /// Run a pipeline's first element in this process when it is a pure
    /// builtin invocation with side-effect-free words and no redirections.
    /// Returns the exit status, or None when the element must be forked.
    fn try_run_pipeline_head(&mut self, cmd: &Command, write_fd: i32) -> Option<i32> {
        if !cmd.redirs.is_empty() {
            return None;
        }
        let sc = match &cmd.kind {
            CommandKind::Simple(sc) => sc,
            _ => return None,
        };
        if !sc.assigns.is_empty() || !sc.redirs.is_empty() {
            return None;
        }
        for w in &sc.words {
            if !word_is_side_effect_free(w) {
                return None;
            }
        }
        let mut argv: Vec<String> = Vec::new();
        for w in &sc.words {
            match expand::expand_word(self, w, Context::Normal) {
                Ok(f) => argv.extend(f),
                Err(_) => return None,
            }
        }
        let name = argv.first()?.clone();
        if self.functions.contains_key(&name) || self.aliases.contains_key(&name) {
            return None;
        }
        if !matches!(
            name.as_str(),
            "echo" | "printf" | "print" | "true" | "false" | ":" | "pwd"
        ) {
            return None;
        }
        proc::flush_stdout();
        let saved = unsafe { libc::dup(1) };
        if saved < 0 {
            return None;
        }
        if unsafe { libc::dup2(write_fd, 1) } < 0 {
            unsafe { libc::close(saved) };
            return None;
        }
        self.subshell_level += 1;
        let flow = self.run_named_command(&argv, &[]);
        self.subshell_level -= 1;
        let st = flow.status();
        unsafe {
            libc::dup2(saved, 1);
            libc::close(saved);
        }
        Some(st)
    }

    pub fn close_coproc(&mut self) {
        if let Some(c) = self.coproc.take() {
            proc::close(c.in_fd);
            proc::close(c.out_fd);
        }
    }

    fn run_coproc(&mut self, p: &Pipeline) -> Flow {
        self.close_coproc();
        let (in_r, in_w) = match proc::pipe() {
            Ok(x) => x,
            Err(e) => {
                self.error(&e);
                return Flow::Normal(1);
            }
        };
        let (out_r, out_w) = match proc::pipe() {
            Ok(x) => x,
            Err(e) => {
                proc::close(in_r);
                proc::close(in_w);
                self.error(&e);
                return Flow::Normal(1);
            }
        };
        match proc::fork() {
            Ok(0) => {
                if self.job_control {
                    unsafe {
                        libc::setpgid(0, 0);
                    }
                }
                self.job_control = false;
                proc::close(in_w);
                proc::close(out_r);
                let _ = proc::dup2(in_r, 0);
                let _ = proc::dup2(out_w, 1);
                proc::close(in_r);
                proc::close(out_w);
                proc::reset_child_signals();
                self.in_subshell = true;
                let mut inner = p.clone();
                inner.coproc = false;
                let flow = if inner.cmds.len() == 1 {
                    match &inner.cmds[0].kind {
                        CommandKind::Simple(sc) if inner.cmds[0].redirs.is_empty() => {
                            self.child_depth = 1;
                            self.run_simple(sc)
                        }
                        _ => self.run_command(&inner.cmds[0]),
                    }
                } else {
                    self.run_pipeline(&inner)
                };
                proc::exit_now(flow.status());
            }
            Ok(pid) => {
                proc::close(in_r);
                proc::close(out_w);
                if self.job_control {
                    unsafe {
                        libc::setpgid(pid, pid);
                    }
                    self.add_job(pid, vec![pid], "coproc".to_string(), JobState::Running);
                }
                self.last_bg_pid = Some(pid);
                self.coproc = Some(crate::shell::Coproc {
                    in_fd: in_w,
                    out_fd: out_r,
                });
                Flow::Normal(0)
            }
            Err(e) => {
                proc::close(in_r);
                proc::close(in_w);
                proc::close(out_r);
                proc::close(out_w);
                self.error(&e);
                Flow::Normal(1)
            }
        }
    }

    fn children_rusage() -> (f64, f64) {
        let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
        if unsafe { libc::getrusage(libc::RUSAGE_CHILDREN, &mut ru) } == 0 {
            (
                ru.ru_utime.tv_sec as f64 + ru.ru_utime.tv_usec as f64 / 1e6,
                ru.ru_stime.tv_sec as f64 + ru.ru_stime.tv_usec as f64 / 1e6,
            )
        } else {
            (0.0, 0.0)
        }
    }

    fn pipeline_display(p: &Pipeline) -> String {
        let mut parts = Vec::new();
        for c in &p.cmds {
            match &c.kind {
                CommandKind::Simple(sc) => {
                    let ws: Vec<String> = sc.words.iter().map(|w| w.plain_text()).collect();
                    parts.push(ws.join(" "));
                }
                _ => parts.push("...".into()),
            }
        }
        parts.join(" | ")
    }

    fn run_timed(&mut self, p: &Pipeline) -> Flow {
        let mut inner = p.clone();
        inner.timed = false;
        let name = Self::pipeline_display(&inner);
        let (u0, s0) = Self::children_rusage();
        let t0 = std::time::Instant::now();
        let flow = self.run_pipeline(&inner);
        let real = t0.elapsed().as_secs_f64();
        let (u1, s1) = Self::children_rusage();
        let user = (u1 - u0).max(0.0);
        let sys = (s1 - s0).max(0.0);
        let cpu = user + sys;
        let pct = if real > 0.0 {
            (cpu / real * 100.0).round() as i64
        } else {
            0
        };
        eprintln!(
            "{}  {:.2}s user {:.2}s system {}% cpu {:.3} total",
            name, user, sys, pct, real
        );
        flow
    }

    fn spawn_background(&mut self, ao: &AndOr) -> i32 {
        match proc::fork() {
            Ok(0) => {
                if self.job_control {
                    unsafe {
                        libc::setpgid(0, 0);
                    }
                }
                self.job_control = false;
                proc::reset_child_signals();
                self.in_subshell = true;
                self.subshell_level += 1;
                let flow = self.run_and_or(ao);
                proc::exit_now(flow.status());
            }
            Ok(pid) => {
                self.last_bg_pid = Some(pid);
                if self.job_control {
                    unsafe {
                        libc::setpgid(pid, pid);
                    }
                }
                let id = self.add_job(
                    pid,
                    vec![pid],
                    "background job".to_string(),
                    JobState::Running,
                );
                if self.interactive && self.options.monitor {
                    eprintln!("[{id}] {pid}");
                }
                0
            }
            Err(e) => {
                self.error(&e);
                1
            }
        }
    }

    // ---------------- Terminal job control ----------------

    pub fn init_job_control(&mut self) {
        if self.job_control || !self.interactive || !self.options.monitor {
            return;
        }
        unsafe {
            let pid = libc::getpid();
            if libc::getpgrp() != pid {
                libc::setpgid(0, 0);
            }
            self.shell_pgrp = libc::getpgrp();
            self.tty_fd = 0;
            libc::tcsetpgrp(0, self.shell_pgrp);
            libc::signal(libc::SIGTTOU, libc::SIG_IGN);
            libc::signal(libc::SIGTTIN, libc::SIG_IGN);
            libc::signal(libc::SIGTSTP, libc::SIG_IGN);
        }
        self.job_control = true;
    }

    pub fn give_terminal(&self, pgid: i32) {
        if self.job_control {
            unsafe {
                libc::tcsetpgrp(self.tty_fd, pgid);
            }
        }
    }

    pub fn take_terminal(&self) {
        if self.job_control {
            unsafe {
                libc::tcsetpgrp(self.tty_fd, self.shell_pgrp);
            }
        }
    }

    pub fn add_job(&mut self, pgid: i32, pids: Vec<i32>, cmd: String, state: JobState) -> usize {
        // zsh reuses job numbers once they are gone.
        let id = (1..)
            .find(|n| !self.jobs.iter().any(|j| j.id == *n))
            .unwrap_or(1);
        self.next_job_id = self.next_job_id.max(id + 1);
        self.jobs.push(Job {
            id,
            pgid,
            pids,
            cmd,
            state,
            disowned: false,
        });
        id
    }

    pub fn hup_jobs(&mut self) {
        if !self.job_control {
            return;
        }
        for job in &self.jobs {
            if job.disowned {
                continue;
            }
            if matches!(job.state, JobState::Running | JobState::Stopped) {
                unsafe {
                    libc::kill(-job.pgid, libc::SIGHUP);
                }
            }
        }
        self.jobs.clear();
    }

    pub fn reap_jobs(&mut self) {
        let mut msgs: Vec<(usize, &'static str, String)> = Vec::new();
        let mut done: Vec<usize> = Vec::new();
        for (idx, job) in self.jobs.iter_mut().enumerate() {
            if matches!(job.state, JobState::Done(_)) {
                continue;
            }
            let mut remaining = Vec::new();
            let mut stopped = false;
            let mut last = 0;
            for pid in &job.pids {
                match proc::wait_pid_nohang_stopped(*pid) {
                    Some((true, st)) => {
                        stopped = true;
                        last = st;
                        remaining.push(*pid);
                    }
                    Some((false, st)) => {
                        last = st;
                    }
                    None => remaining.push(*pid),
                }
            }
            job.pids = remaining;
            if stopped {
                job.state = JobState::Stopped;
                msgs.push((job.id, "suspended", job.cmd.clone()));
            } else if job.pids.is_empty() {
                job.state = JobState::Done(last);
                done.push(idx);
                msgs.push((job.id, "done", job.cmd.clone()));
            }
        }
        for idx in done.into_iter().rev() {
            self.jobs.remove(idx);
        }
        if self.interactive {
            for (id, state, cmd) in msgs {
                eprintln!("[{id}] {state}  {cmd}");
            }
        }
    }

    // ---------------- Commands ----------------

    pub fn run_command(&mut self, cmd: &Command) -> Flow {
        let flow = self.run_command_inner(cmd);
        self.flush_multios();
        flow
    }

    fn run_command_inner(&mut self, cmd: &Command) -> Flow {
        if self.options.noexec {
            return Flow::Normal(0);
        }
        match &cmd.kind {
            CommandKind::Simple(sc) => self.run_simple(sc),
            CommandKind::Subshell(list) => {
                let plan = match self.resolve_redirs(&cmd.redirs) {
                    Ok(p) => p,
                    Err(e) => {
                        self.error(&e);
                        return Flow::Normal(1);
                    }
                };
                match proc::fork() {
                    Ok(0) => {
                        proc::reset_child_signals();
                        self.job_control = false;
                        self.in_subshell = true;
                        self.subshell_level += 1;
                        proc::apply_redirs_child(&plan);
                        let flow = self.run_child_list(list);
                        proc::exit_now(flow.status());
                    }
                    Ok(pid) => Flow::Normal(proc::wait_pid(pid)),
                    Err(e) => {
                        self.error(&e);
                        Flow::Normal(1)
                    }
                }
            }
            CommandKind::Brace(list) => self.guarded(&cmd.redirs, |sh| sh.run_list(list)),
            CommandKind::Always {
                try_body,
                always_body,
            } => self.guarded(&cmd.redirs, |sh| {
                let try_flow = sh.run_list(try_body);
                let try_status = try_flow.status();
                // Like zsh, an exit (explicit or from ERR_EXIT) in the try
                // list skips the always list entirely.
                if let Flow::Exit(code) = try_flow {
                    return Flow::Exit(code);
                }
                sh.last_status = try_status;
                let always_flow = sh.run_list(always_body);
                if let Flow::Exit(code) = always_flow {
                    return Flow::Exit(code);
                }
                // break/continue in the always list still reach the loop;
                // return and status there are discarded.
                match always_flow {
                    Flow::Break(n) => Flow::Break(n),
                    Flow::Continue(n) => Flow::Continue(n),
                    _ => match try_flow {
                        Flow::Normal(_) => Flow::Normal(try_status),
                        other => other,
                    },
                }
            }),
            CommandKind::AnonFunc { body, args } => self.guarded(&cmd.redirs, |sh| {
                let mut argv = Vec::new();
                for w in args {
                    match expand::expand_word(sh, w, Context::Normal) {
                        Ok(fields) => argv.extend(fields),
                        Err(e) => return sh.expansion_failure(e),
                    }
                }
                sh.func_depth += 1;
                sh.push_scope();
                sh.push_positional(argv, "(anon)".to_string());
                sh.func_stack.push("(anon)".to_string());
                let flow = sh.run_command(body);
                sh.func_stack.pop();
                sh.pop_positional();
                let id_restore_err = sh.pop_scope();
                sh.func_depth -= 1;
                // A failed restore of a function-local ID parameter is fatal:
                // it aborts the rest of the caller's list (zsh). Interactively
                // the REPL continues (no sticky fatal state, P1.17).
                if let Some(f) = sh.id_restore_flow(id_restore_err, flow.status()) {
                    return f;
                }
                match flow {
                    Flow::Return(st) => Flow::Normal(st),
                    other => other,
                }
            }),
            CommandKind::If { arms, else_body } => self.guarded(&cmd.redirs, |sh| {
                for (cond, body) in arms {
                    sh.errexit_suppress += 1;
                    let c = sh.run_list(cond);
                    sh.errexit_suppress -= 1;
                    match c {
                        Flow::Normal(0) => return sh.run_list(body),
                        Flow::Normal(_) => continue,
                        other => return other,
                    }
                }
                match else_body {
                    Some(b) => sh.run_list(b),
                    None => Flow::Normal(0),
                }
            }),
            CommandKind::While { cond, body, until } => self.guarded(&cmd.redirs, |sh| {
                let mut status = 0;
                loop {
                    sh.errexit_suppress += 1;
                    let c = sh.run_list(cond);
                    sh.errexit_suppress -= 1;
                    let cst = match c {
                        Flow::Normal(s) => s,
                        // zsh's execwhile has no errflag check between the
                        // condition and the loop-exit test: a fatal-class
                        // error in the condition leaves `while` with the
                        // status of the last body run (`oldval`, 0 if the
                        // body never ran) instead of aborting. The errflag
                        // stays set, so the enclosing list is still skipped.
                        // `until` instead falls through to the (no-op) body
                        // execlist and comes back with status 1. Real exits
                        // (`exit`, errexit) carry no errflag and propagate.
                        Flow::Exit(_) if sh.errflag => {
                            return Flow::Normal(if *until { 1 } else { status });
                        }
                        other => return other,
                    };
                    let go = if *until { cst != 0 } else { cst == 0 };
                    if !go {
                        break;
                    }
                    match sh.run_list(body) {
                        Flow::Normal(s) => status = s,
                        Flow::Break(n) => {
                            if n > 1 {
                                return Flow::Break(n - 1);
                            }
                            return Flow::Normal(0);
                        }
                        Flow::Continue(n) => {
                            if n > 1 {
                                return Flow::Continue(n - 1);
                            }
                            status = 0;
                        }
                        other => return other,
                    }
                    if sh.errflag {
                        // zsh's execwhile: a fatal error anywhere in the
                        // body (including one swallowed by a nested loop)
                        // ends the loop with status 1, and the errflag
                        // blocks further iterations.
                        return Flow::Normal(1);
                    }
                }
                Flow::Normal(status)
            }),
            CommandKind::For { name, words, body } => self.guarded(&cmd.redirs, |sh| {
                let items: Vec<String> = match words {
                    Some(ws) => {
                        let mut out = Vec::new();
                        for w in ws {
                            match expand::expand_word(sh, w, Context::Normal) {
                                Ok(f) => out.extend(f),
                                Err(e) => {
                                    sh.error(&e);
                                    return Flow::Normal(1);
                                }
                            }
                        }
                        out
                    }
                    None => sh.positional.clone(),
                };
                for item in items {
                    sh.set_scalar(name, item);
                    match sh.run_list(body) {
                        Flow::Normal(_) => {}
                        Flow::Break(n) => {
                            if n > 1 {
                                return Flow::Break(n - 1);
                            }
                            break;
                        }
                        Flow::Continue(n) => {
                            if n > 1 {
                                return Flow::Continue(n - 1);
                            }
                            continue;
                        }
                        other => return other,
                    }
                }
                Flow::Normal(sh.last_status)
            }),
            CommandKind::Case { word, arms } => self.guarded(&cmd.redirs, |sh| {
                let subject = match expand::expand_word(sh, word, Context::NoGlob) {
                    Ok(f) => f.join(" "),
                    Err(e) => {
                        sh.error(&e);
                        return Flow::Normal(1);
                    }
                };
                let mut force = false;
                for arm in arms {
                    let mut matched = force;
                    force = false;
                    if !matched {
                        for p in &arm.patterns {
                            let pat = match expand::expand_pattern(sh, p) {
                                Ok(p) => p,
                                Err(e) => {
                                    sh.error(&e);
                                    return Flow::Normal(1);
                                }
                            };
                            let hit = if sh.options.case_glob {
                                sh.match_pattern_set(&pat, &subject)
                            } else {
                                pat == subject
                            };
                            if hit {
                                matched = true;
                                break;
                            }
                        }
                    }
                    if matched {
                        match sh.run_list(&arm.body) {
                            Flow::Normal(_) => {}
                            other => return other,
                        }
                        match arm.term {
                            CaseTerm::Break => break,
                            CaseTerm::FallThrough => force = true,
                            CaseTerm::Continue => {}
                        }
                    }
                }
                Flow::Normal(sh.last_status)
            }),
            CommandKind::ForArith {
                init,
                cond,
                step,
                body,
            } => self.guarded(&cmd.redirs, |sh| {
                // Parse/eval errors in any header part are fatal and reported
                // at that part's own evaluation point, matching zsh: a bad
                // step fires only after the first body run, a bad init fires
                // before any (P1.16).
                if let Some(r) = init {
                    let e = match r {
                        Ok(e) => e,
                        Err(msg) => return sh.for_arith_fatal(msg),
                    };
                    if let Err(msg) = arith::eval(sh, e) {
                        return sh.for_arith_fatal(&msg);
                    }
                }
                loop {
                    if let Some(r) = cond {
                        match r {
                            Ok(c) => match arith::eval(sh, c) {
                                Ok(v) if v.is_zero() => break,
                                Ok(_) => {}
                                Err(msg) => return sh.for_arith_fatal(&msg),
                            },
                            Err(msg) => return sh.for_arith_fatal(msg),
                        }
                    }
                    match sh.run_list(body) {
                        Flow::Normal(_) => {}
                        Flow::Break(n) => {
                            if n > 1 {
                                return Flow::Break(n - 1);
                            }
                            break;
                        }
                        Flow::Continue(n) => {
                            if n > 1 {
                                return Flow::Continue(n - 1);
                            }
                        }
                        other => return other,
                    }
                    if let Some(r) = step {
                        match r {
                            Ok(e) => {
                                if let Err(msg) = arith::eval(sh, e) {
                                    return sh.for_arith_fatal(&msg);
                                }
                            }
                            Err(msg) => return sh.for_arith_fatal(msg),
                        }
                    }
                }
                Flow::Normal(sh.last_status)
            }),
            CommandKind::Repeat { count, body } => self.guarded(&cmd.redirs, |sh| {
                let n = match expand::expand_word(sh, count, Context::NoGlob) {
                    Ok(f) => arith::eval_str(sh, &f.join("")).unwrap_or(0),
                    Err(e) => {
                        sh.error(&e);
                        return Flow::Normal(1);
                    }
                };
                for _ in 0..n.max(0) {
                    match sh.run_list(body) {
                        Flow::Normal(_) => {}
                        Flow::Break(k) => {
                            if k > 1 {
                                return Flow::Break(k - 1);
                            }
                            break;
                        }
                        Flow::Continue(k) => {
                            if k > 1 {
                                return Flow::Continue(k - 1);
                            }
                            continue;
                        }
                        other => return other,
                    }
                }
                Flow::Normal(sh.last_status)
            }),
            CommandKind::Select { name, words, body } => self.guarded(&cmd.redirs, |sh| {
                let mut list = Vec::new();
                for w in words {
                    if let Ok(f) = expand::expand_word(sh, w, Context::Normal) {
                        list.extend(f);
                    }
                }
                if list.is_empty() {
                    list = sh.positional.clone();
                }
                loop {
                    for (i, item) in list.iter().enumerate() {
                        eprintln!("{}) {}", i + 1, item);
                    }
                    let mut line = String::new();
                    if std::io::stdin().read_line(&mut line).unwrap_or(0) == 0 {
                        break;
                    }
                    let trimmed = line.trim_end_matches(['\n', '\r']);
                    if trimmed.is_empty() {
                        continue;
                    }
                    let choice: usize = trimmed.parse().unwrap_or(0);
                    // zsh assigns an empty value for an out-of-range reply and
                    // still runs the body.
                    sh.set_scalar(
                        name,
                        if choice >= 1 && choice <= list.len() {
                            list[choice - 1].clone()
                        } else {
                            String::new()
                        },
                    );
                    match sh.run_list(body) {
                        Flow::Normal(_) => {}
                        Flow::Break(_) => break,
                        Flow::Continue(_) => continue,
                        other => return other,
                    }
                }
                Flow::Normal(sh.last_status)
            }),
            CommandKind::FuncDef { name, body } => {
                self.functions
                    .insert(name.clone(), std::rc::Rc::new((**body).clone()));
                Flow::Normal(0)
            }
            CommandKind::Cond(e) => {
                let ok = self.eval_cond(e);
                Flow::Normal(if ok { 0 } else { 1 })
            }
            CommandKind::Arith { expr, base } => match expr {
                Ok(expr) => match crate::arith::eval_with_base(self, expr, *base) {
                    Ok(v) => Flow::Normal(if v.is_zero() { 1 } else { 0 }),
                    Err(msg) => {
                        self.error(&msg);
                        Flow::Normal(2)
                    }
                },
                // A parse error fails just this command (zsh defers it to
                // execution): status 2, the script continues (P1.16).
                Err(msg) => {
                    self.error(msg);
                    Flow::Normal(2)
                }
            },
        }
    }

    fn guarded<F>(&mut self, redirs: &[Redir], f: F) -> Flow
    where
        F: FnOnce(&mut Shell) -> Flow,
    {
        if redirs.is_empty() {
            return f(self);
        }
        let plan = match self.resolve_redirs(redirs) {
            Ok(p) => p,
            Err(e) => {
                self.error(&e);
                return Flow::Normal(1);
            }
        };
        let guard = match self.apply_redirs_plan(&plan) {
            Ok(g) => g,
            Err(e) => {
                self.error(&e);
                return Flow::Normal(1);
            }
        };
        let flow = f(self);
        drop(guard);
        flow
    }

    // ---------------- Simple commands ----------------

    fn run_simple(&mut self, sc: &SimpleCommand) -> Flow {
        self.last_cmdsub_status = None;
        let mut assigns: Vec<(String, VarValue, bool)> = Vec::with_capacity(sc.assigns.len());
        for a in &sc.assigns {
            match self.expand_assignment(a) {
                Ok(v) => assigns.push(v),
                Err(e) => {
                    return self.expansion_failure(e);
                }
            }
        }
        let mut argv: Vec<String> = Vec::with_capacity(sc.words.len() + 1);
        for w in &sc.words {
            match expand::expand_word(self, w, Context::Normal) {
                Ok(fields) => argv.extend(fields),
                Err(e) => {
                    return self.expansion_failure(e);
                }
            }
        }
        self.expand_aliases(&mut argv, 0);

        if argv.is_empty() {
            let plan = match self.resolve_redirs(&sc.redirs) {
                Ok(p) => p,
                Err(e) => {
                    self.error(&e);
                    return Flow::Normal(1);
                }
            };
            let guard = match self.apply_redirs_plan(&plan) {
                Ok(g) => g,
                Err(e) => {
                    self.error(&e);
                    return Flow::Normal(1);
                }
            };
            for (name, val, append) in assigns {
                if let Err(e) = self.assign_var(&name, val, append) {
                    drop(guard);
                    return self.expansion_failure(e);
                }
            }
            drop(guard);
            let st = self.last_cmdsub_status.take().unwrap_or(0);
            self.close_pending_fds();
            return Flow::Normal(st);
        }

        if self.options.xtrace {
            let mut line = String::from("+");
            for a in &argv {
                line.push(' ');
                line.push_str(a);
            }
            eprintln!("{line}");
        }

        let saved = match self.apply_temp_assignments(&assigns) {
            Ok(s) => s,
            Err(e) => {
                return self.expansion_failure(e);
            }
        };
        let flow = self.run_named_command(&argv, &sc.redirs);
        // Restore deferred ID syscalls first: a failed restore is fatal for
        // the UID family and overrides the command's flow (zsh skips the rest
        // of the list), while USERNAME failures only print.
        let id_err = self.restore_id_params();
        self.restore_temp_assignments(saved);
        self.close_pending_fds();
        if let Err(e) = id_err {
            return self.expansion_failure(e);
        }
        flow
    }

    /// Whether `name` will be executed by forking. Mirrors the dispatch order
    /// of `run_named_command`; used to decide where deferred ID assignments
    /// are applied. The compsys-helper early return is not mirrored: a
    /// prefix ID assignment during completion is dropped, which is close
    /// enough to zsh for completion-internal commands.
    fn command_forks(&self, name: &str) -> bool {
        !(builtins::is_builtin(self, name)
            || self.functions.contains_key(name)
            || self.autoloads.contains(name)
            || (self.options.auto_cd && std::path::Path::new(name).is_dir()))
    }

    fn run_named_command(&mut self, argv: &[String], redirs: &[Redir]) -> Flow {
        let name = argv[0].clone();
        // Deferred ID assignments (prefix form `UID=7 cmd`): in-process
        // commands apply the syscalls here; external commands hand them to
        // the forked child, where a failure skips the command (exit status
        // 1) and leaves the parent's IDs untouched.
        let pending = std::mem::take(&mut self.pending_ids);
        let mut child_pending: Vec<crate::shell::PendingId> = Vec::new();
        if !pending.is_empty() {
            if self.command_forks(&name) {
                child_pending = pending;
            } else if let Err(e) = self.apply_pending_ids(pending) {
                return self.expansion_failure(e);
            }
        }
        if self.comp_active {
            if let Some(flow) = self.run_compsys_helper(&name, &argv[1..]) {
                return flow;
            }
        }
        // A function takes precedence over a module's autoloaded builtin.
        let shadows_autoload = !self.module_autoloads.is_empty()
            && (self.functions.contains_key(&name) || self.autoloads.contains(&name))
            && self.has_builtin_autoload(&name);
        if !shadows_autoload {
            if let Some(flow) = builtins::dispatch(self, &name, &argv[1..], redirs) {
                return flow;
            }
        }
        if self.functions.contains_key(&name) {
            return self.call_function(&name, &argv[1..], redirs);
        }
        if self.autoloads.contains(&name) {
            return self.load_autoload(&name, &argv[1..], redirs);
        }
        if self.options.auto_cd && std::path::Path::new(&name).is_dir() {
            let st = match self.change_dir(&name) {
                Ok(()) => 0,
                Err(e) => {
                    self.error(&e);
                    1
                }
            };
            return Flow::Normal(st);
        }
        self.run_external(argv, redirs, child_pending)
    }

    pub fn call_function(&mut self, name: &str, args: &[String], redirs: &[Redir]) -> Flow {
        let body = match self.functions.get(name).cloned() {
            Some(b) => b,
            None => return Flow::Normal(127),
        };
        if self.func_depth > 1000 {
            self.error("maximum function nesting depth exceeded");
            return Flow::Normal(1);
        }
        let mut guard = match self.resolve_redirs(redirs) {
            Ok(plan) => match self.apply_redirs_plan(&plan) {
                Ok(g) => Some(g),
                Err(e) => {
                    self.error(&e);
                    return Flow::Normal(1);
                }
            },
            Err(e) => {
                self.error(&e);
                return Flow::Normal(1);
            }
        };
        self.func_depth += 1;
        self.push_scope();
        self.push_positional(args.to_vec(), name.to_string());
        self.func_stack.push(name.to_string());
        let started = if self.profiling {
            Some(std::time::Instant::now())
        } else {
            None
        };
        let flow = self.run_command(&body);
        if let Some(t) = started {
            let ns = t.elapsed().as_nanos() as u64;
            let e = self.profile.entry(name.to_string()).or_insert((0, 0));
            e.0 += 1;
            e.1 += ns;
        }
        self.func_stack.pop();
        self.pop_positional();
        let id_restore_err = self.pop_scope();
        self.func_depth -= 1;
        if let Some(g) = guard.take() {
            drop(g);
        }
        // A failed restore of a function-local ID parameter is fatal: it
        // overrides the body's flow and aborts the caller's list (zsh),
        // returning the body's status; the script-vs-`-c` difference lives
        // in `finish` (P1.15). Interactively the REPL continues (P1.17).
        if let Some(f) = self.id_restore_flow(id_restore_err, flow.status()) {
            return f;
        }
        match flow {
            Flow::Return(st) => Flow::Normal(st),
            other => other,
        }
    }

    fn expand_assignment(&mut self, a: &Assignment) -> Result<(String, VarValue, bool), String> {
        match &a.value {
            AssignmentValue::Word(w) => {
                // Assignments are not field-split by SH_WORD_SPLIT.
                let saved_split = self.options.sh_word_split;
                self.options.sh_word_split = false;
                let fields = expand::expand_word(self, w, Context::NoGlob);
                self.options.sh_word_split = saved_split;
                let fields = fields?;
                let joined = if fields.len() == 1 {
                    fields.into_iter().next().unwrap()
                } else {
                    fields.join(" ")
                };
                if self.get_var(&a.name).map(|v| v.integer).unwrap_or(false) {
                    let n = arith::eval_str(self, &joined)?;
                    return Ok((a.name.clone(), VarValue::Scalar(n.to_string()), a.append));
                }
                Ok((a.name.clone(), VarValue::Scalar(joined), a.append))
            }
            AssignmentValue::Array(ws) => {
                let mut elems = Vec::new();
                for w in ws {
                    elems.extend(expand::expand_word(self, w, Context::Normal)?);
                }
                Ok((a.name.clone(), VarValue::Array(elems), a.append))
            }
        }
    }

    pub(crate) fn assign_var(
        &mut self,
        name: &str,
        value: VarValue,
        append: bool,
    ) -> Result<(), String> {
        // UID/EUID/GID/EGID/USERNAME carry setuid()/setgid() side effects.
        // Plain assignments only; `UID+=1` keeps the ordinary integer path.
        if !append {
            if let Some(kind) = crate::shell::IdParam::from_name(name) {
                // zsh checks read-only before the ID side effect (even a
                // self-assignment of a read-only parameter fails).
                if self.get_var(name).map(|v| v.readonly).unwrap_or(false) {
                    return Err(format!("{name}: read-only variable"));
                }
                let raw = value.as_scalar();
                if kind == crate::shell::IdParam::Username {
                    // USERNAME failures are reported but not fatal (zsh).
                    if let Err(e) = self.assign_id_param(kind, &raw) {
                        self.error(&e);
                    }
                    return Ok(());
                }
                return self.assign_id_param(kind, &raw);
            }
        }
        // Any assignment to a zsh/watch side realizes its autoload stub
        // (zsh getvalue trigger) before the value logic runs.
        self.watch_realize_named(name);
        if name == "WATCH"
            && !append
            && matches!(value, VarValue::Array(_))
            && self
                .get_var(name)
                .is_some_and(|v| !matches!(v.value, VarValue::Array(_)))
        {
            // zsh rejects array values for the scalar WATCH (fatal); the
            // set_var wrapper carries the same guard for the paths that
            // bypass assign_var (prefix assignments and the like).
            return Err("WATCH: attempt to assign array value to non-array".into());
        }
        if let Some((base, sub)) = split_name_subscript(name) {
            self.load_autoloaded_parameter(base)?;
            if self.get_var(base).map(|v| v.readonly).unwrap_or(false) {
                return Err(format!("{base}: read-only variable"));
            }
            self.assign_element(base, sub, value, append)?;
            return Ok(());
        }
        self.load_autoloaded_parameter(name)?;
        if self.get_var(name).map(|v| v.readonly).unwrap_or(false) {
            return Err(format!("{name}: read-only variable"));
        }
        if append {
            if let Some(oldvar) = self.get_var(name).cloned() {
                if oldvar.integer {
                    let old = oldvar.value.as_scalar();
                    let add = match &value {
                        VarValue::Scalar(s) => s.clone(),
                        _ => String::new(),
                    };
                    let n = arith::eval_str(self, &format!("({old}) + ({add})")).unwrap_or(0);
                    self.set_scalar(name, n.to_string());
                    return Ok(());
                }
                let old = oldvar.value;
                let merged = match (old, value) {
                    (VarValue::Scalar(a), VarValue::Scalar(b)) => {
                        VarValue::Scalar(format!("{a}{b}"))
                    }
                    (VarValue::Array(mut a), VarValue::Array(b)) => {
                        a.extend(b);
                        VarValue::Array(a)
                    }
                    (VarValue::Array(mut a), VarValue::Scalar(b)) => {
                        a.push(b);
                        VarValue::Array(a)
                    }
                    (VarValue::Assoc(mut a), VarValue::Assoc(b)) => {
                        for (k, v) in b {
                            if let Some(e) = a.iter_mut().find(|(kk, _)| *kk == k) {
                                e.1 = v;
                            } else {
                                a.push((k, v));
                            }
                        }
                        VarValue::Assoc(a)
                    }
                    (old, _) => old,
                };
                self.set_var(name, merged);
                return Ok(());
            }
        }
        self.set_var(name, value);
        Ok(())
    }

    /// Assign to `name[sub]`, handling arrays, associative arrays and scalar
    /// character positions.
    fn assign_element(
        &mut self,
        base: &str,
        sub: &str,
        value: VarValue,
        append: bool,
    ) -> Result<(), String> {
        let expanded = crate::lexer::lex_fragment(sub)
            .ok()
            .and_then(|w| expand::expand_word(self, &w, Context::NoGlob).ok())
            .map(|f| f.join(""))
            .unwrap_or_else(|| sub.to_string());
        if base == "mapfile" {
            // Assigning mapfile[file] writes the file.
            let content = match value {
                VarValue::Scalar(s) => s,
                VarValue::Array(a) => a.join("\n"),
                VarValue::Assoc(_) => String::new(),
            };
            let _ = std::fs::write(&expanded, content);
            return Ok(());
        }
        let val = match value {
            VarValue::Scalar(s) => s,
            VarValue::Array(a) => a.join(" "),
            VarValue::Assoc(_) => String::new(),
        };
        match self.get_var(base).map(|v| v.value.clone()) {
            Some(VarValue::Assoc(mut m)) => {
                let key = expanded;
                if let Some(e) = m.iter_mut().find(|(k, _)| *k == key) {
                    if append {
                        e.1.push_str(&val);
                    } else {
                        e.1 = val;
                    }
                } else {
                    m.push((key, val));
                }
                self.set_var(base, VarValue::Assoc(m));
                Ok(())
            }
            Some(VarValue::Array(mut a)) => {
                let idx = if expanded == "@" || expanded == "*" {
                    a.len() as i64 + 1
                } else {
                    arith::eval_str(self, &expanded).unwrap_or(1)
                };
                let pos = if self.options.ksh_arrays {
                    idx.max(0) as usize
                } else if idx == 0 {
                    return Err(format!("{base}: assignment to invalid subscript range"));
                } else if idx < 0 {
                    let pos = a.len() as i64 + idx;
                    if pos < 0 {
                        // Out of range below the start: zsh prepends.
                        a.insert(0, val);
                        self.set_var(base, VarValue::Array(a));
                        return Ok(());
                    }
                    pos as usize
                } else {
                    (idx - 1) as usize
                };
                while a.len() <= pos {
                    a.push(String::new());
                }
                if append {
                    a[pos].push_str(&val);
                } else {
                    a[pos] = val;
                }
                self.set_var(base, VarValue::Array(a));
                Ok(())
            }
            Some(VarValue::Scalar(s)) => {
                let idx = arith::eval_str(self, &expanded).unwrap_or(1);
                let mut chars: Vec<char> = s.chars().collect();
                if idx == 0 {
                    return Err(format!("{base}: assignment to invalid subscript range"));
                }
                let pos = if idx < 0 {
                    let pos = chars.len() as i64 + idx;
                    if pos < 0 {
                        chars.insert(0, val.chars().next().unwrap_or(' '));
                        self.set_scalar(base, chars.into_iter().collect::<String>());
                        return Ok(());
                    }
                    pos as usize
                } else {
                    idx as usize - 1
                };
                while chars.len() <= pos {
                    chars.push(' ');
                }
                if append {
                    chars.insert(pos, val.chars().next().unwrap_or(' '));
                } else {
                    chars[pos] = val.chars().next().unwrap_or(' ');
                }
                self.set_scalar(base, chars.into_iter().collect::<String>());
                Ok(())
            }
            None => {
                let idx = arith::eval_str(self, &expanded).unwrap_or(0);
                let pos = if idx <= 0 { 0 } else { (idx - 1) as usize };
                let mut a = Vec::new();
                while a.len() <= pos {
                    a.push(String::new());
                }
                a[pos] = val;
                self.set_var(base, VarValue::Array(a));
                Ok(())
            }
        }
    }

    /// Remove a variable, or one element of an array/assoc array.
    pub fn unset_element(&mut self, name: &str) -> bool {
        if let Some((base, sub)) = split_name_subscript(name) {
            if base == "mapfile" {
                let expanded = crate::lexer::lex_fragment(sub)
                    .ok()
                    .and_then(|w| expand::expand_word(self, &w, Context::NoGlob).ok())
                    .map(|f| f.join(""))
                    .unwrap_or_else(|| sub.to_string());
                let _ = std::fs::remove_file(&expanded);
                return true;
            }
            let expanded = crate::lexer::lex_fragment(sub)
                .ok()
                .and_then(|w| expand::expand_word(self, &w, Context::NoGlob).ok())
                .map(|f| f.join(""))
                .unwrap_or_else(|| sub.to_string());
            match self.get_var(base).map(|v| v.value.clone()) {
                Some(VarValue::Assoc(mut m)) => {
                    m.retain(|(k, _)| *k != expanded);
                    self.set_var(base, VarValue::Assoc(m));
                    true
                }
                Some(VarValue::Array(mut a)) => {
                    let idx = arith::eval_str(self, &expanded).unwrap_or(1);
                    let pos = if self.options.ksh_arrays {
                        idx.max(0) as usize
                    } else if idx <= 0 {
                        0
                    } else {
                        (idx - 1) as usize
                    };
                    if pos < a.len() {
                        a.remove(pos);
                    }
                    self.set_var(base, VarValue::Array(a));
                    true
                }
                Some(VarValue::Scalar(s)) => {
                    let idx = arith::eval_str(self, &expanded).unwrap_or(1);
                    let mut chars: Vec<char> = s.chars().collect();
                    let pos = if idx <= 0 { 0 } else { idx as usize - 1 };
                    if pos < chars.len() {
                        chars.remove(pos);
                    }
                    self.set_scalar(base, chars.into_iter().collect::<String>());
                    true
                }
                None => false,
            }
        } else {
            self.unset_var(name)
        }
    }

    fn apply_temp_assignments(
        &mut self,
        assigns: &[(String, VarValue, bool)],
    ) -> Result<Vec<(String, Option<Var>)>, String> {
        let mut saved: Vec<(String, Option<Var>)> = Vec::with_capacity(assigns.len());
        for (name, val, append) in assigns {
            let base = split_name_subscript(name).map_or(name.as_str(), |(base, _)| base);
            if let Err(message) = self.load_autoloaded_parameter(base) {
                self.restore_temp_assignments(saved);
                return Err(message);
            }
            if self.get_var(base).map(|v| v.readonly).unwrap_or(false) {
                self.restore_temp_assignments(saved);
                return Err(format!("{base}: read-only variable"));
            }
            saved.push((name.clone(), self.get_var(name).cloned()));
            if *append {
                if let Err(e) = self.assign_var(name, val.clone(), true) {
                    self.restore_temp_assignments(saved);
                    return Err(e);
                }
            } else if let Some(kind) = crate::shell::IdParam::from_name(base) {
                // Defer the syscall: run_named_command applies it in the
                // parent for in-process commands, run_external in the child.
                // The parameter value is stored now (already evaluated) so
                // the child environment and ${...} see it before the fork.
                let raw = val.as_scalar();
                let stored = if kind == crate::shell::IdParam::Username {
                    raw.clone()
                } else {
                    match crate::arith::eval_str(self, &raw) {
                        Ok(n) => n.to_string(),
                        Err(e) => {
                            self.restore_temp_assignments(saved);
                            return Err(e);
                        }
                    }
                };
                self.set_var(name, VarValue::Scalar(stored));
                let old_var = saved.last().and_then(|(_, v)| v.clone());
                self.pending_ids.push(crate::shell::PendingId {
                    kind,
                    value: raw,
                    old_var,
                });
            } else {
                self.set_var(name, val.clone());
            }
            if let Some(v) = self.get_var_mut(name) {
                v.exported = true;
            }
        }
        Ok(saved)
    }

    fn restore_temp_assignments(&mut self, saved: Vec<(String, Option<Var>)>) {
        self.pending_ids.clear();
        for (name, old) in saved.into_iter().rev() {
            match old {
                Some(v) => self.set_var_full(&name, v),
                None => {
                    self.unset_var_force(&name);
                }
            }
        }
    }

    fn expand_aliases(&mut self, argv: &mut Vec<String>, depth: usize) {
        if depth > 16 || !self.options.aliases || argv.is_empty() {
            return;
        }
        let name = argv[0].clone();
        let val = match self.aliases.get(&name).cloned() {
            Some(v) => v,
            None => return,
        };
        let lexed = match crate::lexer::tokenize(&val) {
            Ok(l) => l,
            Err(_) => return,
        };
        let mut new_words = Vec::new();
        for t in &lexed.tokens {
            if let crate::lexer::TokenKind::Word(w) = &t.kind {
                if let Ok(fields) = expand::expand_word(self, w, Context::NoGlob) {
                    new_words.extend(fields);
                }
            }
        }
        argv.drain(0..1);
        for (i, w) in new_words.into_iter().enumerate() {
            argv.insert(i, w);
        }
        self.expand_aliases(argv, depth + 1);
    }

    pub fn fpath_dirs(&self) -> Vec<String> {
        match self.get_var("fpath").map(|v| &v.value) {
            Some(VarValue::Array(a)) => a.clone(),
            _ => self
                .get_str("FPATH")
                .split(':')
                .filter(|s| !s.is_empty())
                .map(|s| s.to_string())
                .collect(),
        }
    }

    fn find_in_fpath(&self, name: &str) -> Option<std::path::PathBuf> {
        for d in self.fpath_dirs() {
            let p = std::path::Path::new(&d).join(crate::shell::string_to_os(name));
            if p.is_file() {
                return Some(p);
            }
        }
        None
    }

    /// Load an autoloaded function from fpath and run it. If the file defines
    /// `name () { ... }`, that function is called; otherwise the file contents
    /// are the function body.
    pub fn load_autoload(&mut self, name: &str, args: &[String], redirs: &[Redir]) -> Flow {
        let path = match self.find_in_fpath(name) {
            Some(p) => p,
            None => {
                self.error(&format!("{name}: function definition file not found"));
                return Flow::Normal(127);
            }
        };
        let src = match std::fs::read(&path) {
            Ok(bytes) => crate::shell::bytes_to_string(&bytes),
            Err(e) => {
                self.error(&format!("{}: {e}", path.display()));
                return Flow::Normal(1);
            }
        };
        self.autoloads.remove(name);
        let list = match parser::parse(&src) {
            Ok(l) => l,
            Err(e) => {
                self.error(&format!("{}: {}", path.display(), e.msg));
                return Flow::Normal(1);
            }
        };
        if list_defines_function(&list, name) {
            let flow = self.run_list(&list);
            if !flow.is_normal() {
                return flow;
            }
            return self.call_function(name, args, redirs);
        }
        let guard = if redirs.is_empty() {
            None
        } else {
            match self.resolve_redirs(redirs) {
                Ok(plan) => match self.apply_redirs_plan(&plan) {
                    Ok(g) => Some(g),
                    Err(e) => {
                        self.error(&e);
                        return Flow::Normal(1);
                    }
                },
                Err(e) => {
                    self.error(&e);
                    return Flow::Normal(1);
                }
            }
        };
        self.push_scope();
        self.push_positional(args.to_vec(), name.to_string());
        let flow = self.run_list(&list);
        self.pop_positional();
        let id_restore_err = self.pop_scope();
        drop(guard);
        // A failed restore of a function-local ID parameter is fatal: it
        // aborts the rest of the caller's list (zsh). Interactively the
        // REPL continues (no sticky fatal state, P1.17).
        if let Some(f) = self.id_restore_flow(id_restore_err, flow.status()) {
            return f;
        }
        match flow {
            Flow::Return(st) => Flow::Normal(st),
            other => other,
        }
    }

    pub fn run_external(
        &mut self,
        argv: &[String],
        redirs: &[Redir],
        pending_ids: Vec<crate::shell::PendingId>,
    ) -> Flow {
        self.run_external_with_path(argv, redirs, false, pending_ids)
    }

    /// Apply deferred ID assignments inside a forked child: a failure is
    /// fatal for the command — zsh prints the error, does not run it, and
    /// the child exits with status 1.
    fn apply_child_ids(&mut self, pending: &[crate::shell::PendingId]) {
        if pending.is_empty() {
            return;
        }
        let owned: Vec<crate::shell::PendingId> = pending.to_vec();
        if let Err(e) = self.apply_pending_ids(owned) {
            eprintln!("rsh: {e}");
            unsafe { libc::_exit(1) };
        }
    }

    fn run_external_with_path(
        &mut self,
        argv: &[String],
        redirs: &[Redir],
        default_path: bool,
        pending_ids: Vec<crate::shell::PendingId>,
    ) -> Flow {
        let name = &argv[0];
        let path = if default_path && !name.contains('/') {
            crate::shell::find_default_command(name)
        } else {
            self.find_command(name)
        };
        let path = match path {
            Some(p) => p,
            None => {
                eprintln!("rsh: command not found: {name}");
                return Flow::Normal(127);
            }
        };
        let plan = match self.resolve_redirs(redirs) {
            Ok(p) => p,
            Err(e) => {
                self.error(&e);
                return Flow::Normal(1);
            }
        };
        let env = self.build_env().to_vec();
        let path_str = crate::shell::os_to_string(path.as_os_str());
        if self.child_depth > 0 {
            proc::apply_redirs_child(&plan);
            self.apply_child_ids(&pending_ids);
            proc::execve(&path_str, argv, &env);
        }
        match proc::fork() {
            Ok(0) => {
                if self.job_control {
                    unsafe {
                        libc::setpgid(0, 0);
                    }
                }
                self.job_control = false;
                proc::reset_child_signals();
                proc::apply_redirs_child(&plan);
                self.apply_child_ids(&pending_ids);
                proc::execve(&path_str, argv, &env);
            }
            Ok(pid) => {
                if self.job_control {
                    unsafe {
                        libc::setpgid(pid, pid);
                    }
                    self.give_terminal(pid);
                    let (st, stopped) = proc::wait_pid_untraced(pid);
                    self.take_terminal();
                    if stopped {
                        let cmd = argv.join(" ");
                        let id = self.add_job(pid, vec![pid], cmd.clone(), JobState::Stopped);
                        eprintln!("[{id}] suspended  {cmd}");
                        return Flow::Normal(128 + libc::SIGTSTP);
                    }
                    Flow::Normal(st)
                } else {
                    Flow::Normal(proc::wait_pid(pid))
                }
            }
            Err(e) => {
                self.error(&e);
                Flow::Normal(1)
            }
        }
    }

    // ---------------- Redirections ----------------

    pub fn apply_redirs_plan(
        &mut self,
        plan: &[ResolvedRedir],
    ) -> Result<proc::RedirGuard, String> {
        let guard = proc::apply_redirs(plan)?;
        let assigned: Vec<(String, i32)> = guard.assigned().to_vec();
        for (name, fd) in assigned {
            self.set_scalar(&name, fd.to_string());
        }
        Ok(guard)
    }

    pub fn resolve_redirs(&mut self, redirs: &[Redir]) -> Result<Vec<ResolvedRedir>, String> {
        let mut out = Vec::with_capacity(redirs.len());
        for r in redirs {
            let target = match (&r.target, r.op) {
                (RedirTarget::HereDoc { body, quoted }, _) => {
                    let text = expand::expand_heredoc(self, body, *quoted)?;
                    ResolvedTarget::Body(crate::shell::string_to_bytes(&text))
                }
                (RedirTarget::Word(w), RedirOp::HereString) => {
                    let fields = expand::expand_word(self, w, Context::NoGlob)?;
                    let mut s = fields.join(" ");
                    s.push('\n');
                    ResolvedTarget::Body(crate::shell::string_to_bytes(&s))
                }
                (RedirTarget::Word(w), op) => {
                    let fields = expand::expand_word(self, w, Context::Normal)?;
                    match op {
                        RedirOp::DupIn | RedirOp::DupOut => {
                            if fields.len() == 1 {
                                let s = &fields[0];
                                if s == "p" || s == "p-" {
                                    if s == "p-" {
                                        self.close_coproc();
                                        ResolvedTarget::Noop
                                    } else {
                                        match &self.coproc {
                                            Some(c) => {
                                                ResolvedTarget::Dup(if op == RedirOp::DupIn {
                                                    c.out_fd
                                                } else {
                                                    c.in_fd
                                                })
                                            }
                                            None => return Err("no coprocess".into()),
                                        }
                                    }
                                } else if s == "-" {
                                    ResolvedTarget::Close
                                } else if let Ok(n) = s.parse::<i32>() {
                                    ResolvedTarget::Dup(n)
                                } else {
                                    ResolvedTarget::File(s.clone())
                                }
                            } else if fields.is_empty() {
                                ResolvedTarget::Close
                            } else {
                                return Err(format!("{}: ambiguous redirect", w.plain_text()));
                            }
                        }
                        _ => {
                            if fields.is_empty() {
                                return Err(format!("{}: no match", w.plain_text()));
                            }
                            if fields.len() > 1 {
                                return Err(format!("{}: ambiguous redirect", w.plain_text()));
                            }
                            ResolvedTarget::File(fields.into_iter().next().unwrap())
                        }
                    }
                }
            };
            if let Some(name) = &r.fd_var {
                if matches!(target, ResolvedTarget::Close) {
                    let n = self.get_str(name).parse::<i32>().ok();
                    out.push(ResolvedRedir {
                        fd: n,
                        fd_var: None,
                        op: r.op,
                        target: ResolvedTarget::Close,
                        no_clobber: false,
                    });
                    continue;
                }
            }
            out.push(ResolvedRedir {
                fd: r.fd,
                fd_var: r.fd_var.clone(),
                op: r.op,
                target,
                no_clobber: self.options.no_clobber && r.op == RedirOp::Write,
            });
        }
        if self.options.multios && !self.in_subshell && self.child_depth == 0 {
            self.plan_multios(&mut out)?;
        }
        Ok(out)
    }

    /// MULTIOS: when an fd is redirected to several files, capture the output
    /// once and copy it to every destination afterwards.
    fn plan_multios(&mut self, redirs: &mut Vec<ResolvedRedir>) -> Result<(), String> {
        use std::collections::{HashMap, HashSet};
        let mut groups: HashMap<i32, Vec<usize>> = HashMap::new();
        for (i, r) in redirs.iter().enumerate() {
            let fd = match r.op {
                RedirOp::Write | RedirOp::Append | RedirOp::Clobber => r.fd.unwrap_or(1),
                _ => continue,
            };
            if matches!(r.target, ResolvedTarget::File(_)) {
                groups.entry(fd).or_default().push(i);
            }
        }
        let mut skip: HashSet<usize> = HashSet::new();
        let mut replacements: HashMap<usize, ResolvedRedir> = HashMap::new();
        for (fd, idxs) in groups {
            if idxs.len() < 2 {
                continue;
            }
            let temp = std::env::temp_dir()
                .join(format!("rsh-multio-{}-{}", std::process::id(), unique_id()))
                .to_string_lossy()
                .into_owned();
            std::fs::File::create(&temp).map_err(|e| e.to_string())?;
            let mut targets = Vec::new();
            for &i in &idxs {
                if let ResolvedTarget::File(p) = &redirs[i].target {
                    targets.push((p.clone(), redirs[i].op == RedirOp::Append));
                }
            }
            self.pending_multios.push(crate::shell::MultioGroup {
                temp: temp.clone(),
                targets,
            });
            let first = idxs[0];
            replacements.insert(
                first,
                ResolvedRedir {
                    fd: Some(fd),
                    fd_var: None,
                    op: RedirOp::Write,
                    target: ResolvedTarget::File(temp),
                    no_clobber: false,
                },
            );
            for &i in &idxs[1..] {
                skip.insert(i);
            }
        }
        // Input MULTIOS: several read targets are concatenated.
        let mut reads: Vec<usize> = Vec::new();
        for (i, r) in redirs.iter().enumerate() {
            if r.op == RedirOp::Read && r.fd.unwrap_or(0) == 0 {
                if matches!(r.target, ResolvedTarget::File(_)) {
                    reads.push(i);
                }
            }
        }
        if reads.len() >= 2 {
            let temp = std::env::temp_dir()
                .join(format!(
                    "rsh-multio-in-{}-{}",
                    std::process::id(),
                    unique_id()
                ))
                .to_string_lossy()
                .into_owned();
            let mut content: Vec<u8> = Vec::new();
            for &i in &reads {
                if let ResolvedTarget::File(p) = &redirs[i].target {
                    if let Ok(data) = std::fs::read(p) {
                        content.extend_from_slice(&data);
                    }
                }
            }
            std::fs::write(&temp, &content).map_err(|e| e.to_string())?;
            let first = reads[0];
            replacements.insert(
                first,
                ResolvedRedir {
                    fd: Some(0),
                    fd_var: None,
                    op: RedirOp::Read,
                    target: ResolvedTarget::File(temp),
                    no_clobber: false,
                },
            );
            for &i in &reads[1..] {
                skip.insert(i);
            }
        }
        if skip.is_empty() {
            return Ok(());
        }
        let old = std::mem::take(redirs);
        for (i, r) in old.into_iter().enumerate() {
            if skip.contains(&i) {
                continue;
            }
            redirs.push(replacements.remove(&i).unwrap_or(r));
        }
        Ok(())
    }

    /// Copy captured MULTIOS output to all destinations.
    pub fn flush_multios(&mut self) {
        if self.pending_multios.is_empty() {
            return;
        }
        let groups = std::mem::take(&mut self.pending_multios);
        for g in groups {
            let data = match std::fs::read(&g.temp) {
                Ok(d) => d,
                Err(_) => {
                    let _ = std::fs::remove_file(&g.temp);
                    continue;
                }
            };
            for (path, append) in &g.targets {
                let opath = crate::shell::string_to_os(path);
                let res = if *append {
                    std::fs::OpenOptions::new()
                        .create(true)
                        .append(true)
                        .open(&opath)
                        .and_then(|mut f| std::io::Write::write_all(&mut f, &data))
                } else {
                    std::fs::File::create(&opath)
                        .and_then(|mut f| std::io::Write::write_all(&mut f, &data))
                };
                if let Err(e) = res {
                    self.error(&format!("{path}: {e}"));
                }
            }
            let _ = std::fs::remove_file(&g.temp);
        }
    }

    // ---------------- [[ ]] ----------------

    fn eval_cond(&mut self, e: &CondExpr) -> bool {
        match e {
            CondExpr::And(a, b) => self.eval_cond(a) && self.eval_cond(b),
            CondExpr::Or(a, b) => self.eval_cond(a) || self.eval_cond(b),
            CondExpr::Not(a) => !self.eval_cond(a),
            CondExpr::Str(w) => {
                let s = self.expand_cond_word(w).unwrap_or_default();
                !s.is_empty()
            }
            CondExpr::Unary(op, w) => {
                let s = self.expand_cond_word(w).unwrap_or_default();
                self.eval_cond_unary(op.clone(), &s)
            }
            CondExpr::Binary(l, op, r) => {
                let ls = self.expand_cond_word(l).unwrap_or_default();
                match op {
                    CondOp::PatternEq | CondOp::PatternNe => {
                        let pat = match expand::expand_pattern(self, r) {
                            Ok(p) => p,
                            Err(e) => {
                                self.error(&e);
                                return false;
                            }
                        };
                        let hit = self.match_pattern_set(&pat, &ls);
                        if *op == CondOp::PatternEq {
                            hit
                        } else {
                            !hit
                        }
                    }
                    CondOp::Regex | CondOp::RegexMatch => {
                        let rs = self.expand_cond_word(r).unwrap_or_default();
                        let re = match self.compile_regex(&rs) {
                            Ok(re) => re,
                            Err(e) => {
                                self.error(&e);
                                return false;
                            }
                        };
                        match re.captures(&ls) {
                            Some(caps) => {
                                let whole = caps
                                    .get(0)
                                    .map(|m| m.as_str().to_string())
                                    .unwrap_or_default();
                                let mut groups = Vec::new();
                                let mut begins = Vec::new();
                                let mut ends = Vec::new();
                                for i in 1..caps.len() {
                                    match caps.get(i) {
                                        Some(m) => {
                                            groups.push(m.as_str().to_string());
                                            begins.push((m.start() + 1).to_string());
                                            ends.push(m.end().to_string());
                                        }
                                        None => {
                                            groups.push(String::new());
                                            begins.push("0".into());
                                            ends.push("0".into());
                                        }
                                    }
                                }
                                self.set_scalar("MATCH", whole);
                                self.set_array("match", groups);
                                self.set_array("mbegin", begins);
                                self.set_array("mend", ends);
                                true
                            }
                            None => false,
                        }
                    }
                    CondOp::NumEq
                    | CondOp::NumNe
                    | CondOp::NumLt
                    | CondOp::NumGt
                    | CondOp::NumLe
                    | CondOp::NumGe => {
                        let rs = self.expand_cond_word(r).unwrap_or_default();
                        let a = arith::eval_str(self, &ls).unwrap_or(0);
                        let b = arith::eval_str(self, &rs).unwrap_or(0);
                        match op {
                            CondOp::NumEq => a == b,
                            CondOp::NumNe => a != b,
                            CondOp::NumLt => a < b,
                            CondOp::NumGt => a > b,
                            CondOp::NumLe => a <= b,
                            CondOp::NumGe => a >= b,
                            _ => false,
                        }
                    }
                    CondOp::StrLt | CondOp::StrGt => {
                        let rs = self.expand_cond_word(r).unwrap_or_default();
                        match op {
                            CondOp::StrLt => ls < rs,
                            _ => ls > rs,
                        }
                    }
                    CondOp::NewerThan | CondOp::OlderThan | CondOp::SameFile => {
                        let rs = self.expand_cond_word(r).unwrap_or_default();
                        let lop = crate::shell::string_to_os(&ls);
                        let rop = crate::shell::string_to_os(&rs);
                        let lm = std::fs::metadata(&lop).and_then(|m| m.modified());
                        let rm = std::fs::metadata(&rop).and_then(|m| m.modified());
                        match op {
                            CondOp::NewerThan => match (lm, rm) {
                                (Ok(a), Ok(b)) => a > b,
                                (Ok(_), Err(_)) => true,
                                _ => false,
                            },
                            CondOp::OlderThan => match (lm, rm) {
                                (Ok(a), Ok(b)) => a < b,
                                (Err(_), Ok(_)) => true,
                                _ => false,
                            },
                            _ => {
                                use std::os::unix::fs::MetadataExt;
                                match (std::fs::metadata(&lop), std::fs::metadata(&rop)) {
                                    (Ok(a), Ok(b)) => a.dev() == b.dev() && a.ino() == b.ino(),
                                    _ => false,
                                }
                            }
                        }
                    }
                }
            }
        }
    }

    /// Pattern match, setting MATCH/match/mbegin/mend for (#m)/(#b).
    pub fn match_pattern_set(&mut self, pat: &str, subject: &str) -> bool {
        if !self.options.multibyte && !pat.contains("(#") {
            let pb = crate::shell::byte_chars(pat);
            let tb = crate::shell::byte_chars(subject);
            return crate::glob::pattern_match(&pb, &tb, self.options.extended_glob);
        }
        if self.options.extended_glob && (pat.contains("(#b)") || pat.contains("(#m)")) {
            match crate::glob::pattern_match_capture(pat, subject) {
                Some(caps) => {
                    if pat.contains("(#m)") {
                        self.set_scalar("MATCH", subject.to_string());
                    }
                    if pat.contains("(#b)") {
                        let mut groups = Vec::new();
                        let mut begins = Vec::new();
                        let mut ends = Vec::new();
                        for g in &caps.groups {
                            match g {
                                Some((a, b)) => {
                                    groups.push(subject[*a..*b].to_string());
                                    begins.push((a + 1).to_string());
                                    ends.push(b.to_string());
                                }
                                None => {
                                    groups.push(String::new());
                                    begins.push("0".into());
                                    ends.push("0".into());
                                }
                            }
                        }
                        self.set_array("match", groups);
                        self.set_array("mbegin", begins);
                        self.set_array("mend", ends);
                    }
                    true
                }
                None => false,
            }
        } else {
            crate::glob::pattern_match(pat, subject, self.options.extended_glob)
        }
    }

    fn expand_cond_word(&mut self, w: &Word) -> Result<String, String> {
        let fields = expand::expand_word(self, w, Context::NoGlob)?;
        Ok(fields.join(" "))
    }

    fn eval_cond_unary(&mut self, op: CondUnary, s: &str) -> bool {
        use std::os::unix::fs::FileTypeExt;
        let ospath = crate::shell::string_to_os(s);
        let md = std::fs::metadata(&ospath);
        let lmd = std::fs::symlink_metadata(&ospath);
        match op {
            CondUnary::FileExists => md.is_ok(),
            CondUnary::IsDir => md.map(|m| m.is_dir()).unwrap_or(false),
            CondUnary::IsSymlink => lmd.map(|m| m.file_type().is_symlink()).unwrap_or(false),
            CondUnary::IsReadable => access(s, libc::R_OK),
            CondUnary::IsWritable => access(s, libc::W_OK),
            CondUnary::IsExecutable => access(s, libc::X_OK),
            CondUnary::IsNonEmpty => md.map(|m| m.len() > 0).unwrap_or(false),
            CondUnary::IsNonEmptyStr => !s.is_empty(),
            CondUnary::IsEmpty => s.is_empty(),
            CondUnary::IsBlockDev => md.map(|m| m.file_type().is_block_device()).unwrap_or(false),
            CondUnary::IsCharDev => md.map(|m| m.file_type().is_char_device()).unwrap_or(false),
            CondUnary::IsFifo => md.map(|m| m.file_type().is_fifo()).unwrap_or(false),
            CondUnary::IsSocket => md.map(|m| m.file_type().is_socket()).unwrap_or(false),
            CondUnary::IsSetGid => {
                use std::os::unix::fs::PermissionsExt;
                md.map(|m| m.permissions().mode() & 0o2000 != 0)
                    .unwrap_or(false)
            }
            CondUnary::IsSetUid => {
                use std::os::unix::fs::PermissionsExt;
                md.map(|m| m.permissions().mode() & 0o4000 != 0)
                    .unwrap_or(false)
            }
            CondUnary::IsSticky => {
                use std::os::unix::fs::PermissionsExt;
                md.map(|m| m.permissions().mode() & 0o1000 != 0)
                    .unwrap_or(false)
            }
            CondUnary::IsTerminal => s
                .parse::<i32>()
                .map(|fd| unsafe { libc::isatty(fd) } == 1)
                .unwrap_or(false),
            CondUnary::IsOption(_) => self.get_option(&s).unwrap_or(false),
            CondUnary::IsVarSet => expand::test_parameter(self, s),
        }
    }

    // ---------------- Command substitution ----------------

    /// No-fork fast path for command substitutions that invoke a single
    /// side-effect-free builtin, e.g. `x=$(echo hi)`.
    fn try_capture_builtin(&mut self, list: &List) -> Option<Result<String, String>> {
        let item = list.first()?;
        if list.len() != 1 || item.background {
            return None;
        }
        let ao = &item.and_or;
        if !ao.rest.is_empty() {
            return None;
        }
        let p = &ao.first;
        if p.bang || p.cmds.len() != 1 {
            return None;
        }
        let cmd = &p.cmds[0];
        if !cmd.redirs.is_empty() {
            return None;
        }
        let sc = match &cmd.kind {
            CommandKind::Simple(sc) => sc,
            _ => return None,
        };
        if !sc.assigns.is_empty() || !sc.redirs.is_empty() {
            return None;
        }
        for w in &sc.words {
            if !word_is_side_effect_free(w) {
                return None;
            }
        }
        let mut argv: Vec<String> = Vec::new();
        for w in &sc.words {
            match expand::expand_word(self, w, Context::Normal) {
                Ok(f) => argv.extend(f),
                Err(e) => {
                    // An expansion error inside a command substitution ends
                    // only the substitution, not the enclosing shell.
                    self.error(&e);
                    self.last_status = 1;
                    self.last_cmdsub_status = Some(1);
                    return Some(Ok(String::new()));
                }
            }
        }
        let name = argv.first()?.clone();
        if self.functions.contains_key(&name) || self.aliases.contains_key(&name) {
            return None;
        }
        if !matches!(
            name.as_str(),
            "echo" | "printf" | "print" | "true" | "false" | ":" | "pwd"
        ) {
            return None;
        }
        let path = std::env::temp_dir().join(format!(
            "rsh-capture-{}-{}",
            std::process::id(),
            unique_id()
        ));
        let mut file = match std::fs::OpenOptions::new()
            .create_new(true)
            .read(true)
            .write(true)
            .open(&path)
        {
            Ok(f) => f,
            Err(e) => return Some(Err(e.to_string())),
        };
        let _ = std::fs::remove_file(&path);
        use std::os::unix::io::AsRawFd;
        let fd = file.as_raw_fd();
        proc::flush_stdout();
        let saved = unsafe { libc::dup(1) };
        if saved < 0 {
            return Some(Err("dup failed".into()));
        }
        if unsafe { libc::dup2(fd, 1) } < 0 {
            unsafe { libc::close(saved) };
            return Some(Err("dup2 failed".into()));
        }
        self.subshell_level += 1;
        let flow = self.run_named_command(&argv, &[]);
        self.subshell_level -= 1;
        let st = flow.status();
        unsafe {
            libc::dup2(saved, 1);
            libc::close(saved);
        }
        use std::io::{Read, Seek, SeekFrom};
        let _ = file.seek(SeekFrom::Start(0));
        let mut raw = Vec::new();
        let _ = file.read_to_end(&mut raw);
        let mut s = crate::shell::bytes_to_string(&raw);
        drop(file);
        while s.ends_with('\n') {
            s.pop();
        }
        self.last_cmdsub_status = Some(st);
        self.last_status = st;
        Some(Ok(s))
    }

    pub fn run_procsub(&mut self, text: &str, dir: ProcDir) -> Result<String, String> {
        let list = parser::parse_cmdsub(text)
            .map_err(|e| format!("parse error in process substitution: {}", e.msg))?;
        let (r, w) = proc::pipe()?;
        match proc::fork()? {
            0 => {
                proc::reset_child_signals();
                if dir == ProcDir::In {
                    proc::close(r);
                    if proc::dup2(w, 1).is_err() {
                        proc::exit_now(1);
                    }
                    proc::close(w);
                } else {
                    proc::close(w);
                    if proc::dup2(r, 0).is_err() {
                        proc::exit_now(1);
                    }
                    proc::close(r);
                }
                self.in_subshell = true;
                self.subshell_level += 1;
                let flow = self.run_child_list(&list);
                proc::exit_now(flow.status());
            }
            pid => {
                self.last_procsubst_pid = pid;
                if dir == ProcDir::In {
                    proc::close(w);
                    self.pending_fds.push(r);
                    Ok(format!("/dev/fd/{r}"))
                } else {
                    proc::close(r);
                    self.pending_fds.push(w);
                    Ok(format!("/dev/fd/{w}"))
                }
            }
        }
    }

    pub fn close_pending_fds(&mut self) {
        for fd in self.pending_fds.drain(..) {
            proc::close(fd);
        }
    }

    /// Run a list inside a forked child. If the whole list is one simple
    /// external command, exec it directly instead of forking twice.
    pub fn run_child_list(&mut self, list: &List) -> Flow {
        // The child does not re-run an inherited EXIT trap; only a trap set
        // after the fork runs here (the trap builtin re-arms exit_trap_ran).
        if self.traps.contains_key(&0) {
            self.exit_trap_ran = true;
        }
        let flow = match self.try_direct_exec(list) {
            Some(flow) => flow,
            None => self.run_list(list),
        };
        // Explicit subshells and command/process substitutions run their
        // EXIT trap here; pipeline-element forks don't use this path (zsh
        // doesn't run traps there either). Fatal errors skip the trap.
        self.run_exit_trap();
        flow
    }

    fn try_direct_exec(&mut self, list: &List) -> Option<Flow> {
        if list.len() != 1 {
            return None;
        }
        let item = &list[0];
        if item.background || !item.and_or.rest.is_empty() {
            return None;
        }
        let p = &item.and_or.first;
        if p.bang || p.cmds.len() != 1 {
            return None;
        }
        let cmd = &p.cmds[0];
        if !cmd.redirs.is_empty() {
            return None;
        }
        let sc = match &cmd.kind {
            CommandKind::Simple(sc) => sc,
            _ => return None,
        };
        if !sc.assigns.is_empty() || !sc.redirs.is_empty() {
            return None;
        }
        if !sc.words.iter().all(word_is_side_effect_free) {
            return None;
        }
        let mut argv: Vec<String> = Vec::new();
        for w in &sc.words {
            match expand::expand_word(self, w, Context::Normal) {
                Ok(f) => argv.extend(f),
                Err(_) => return None,
            }
        }
        let name = argv.first()?;
        if self.functions.contains_key(name)
            || self.aliases.contains_key(name)
            || builtins::is_builtin(self, name)
        {
            return None;
        }
        let path = self.find_command(name)?;
        let env = self.build_env().to_vec();
        proc::execve(&crate::shell::os_to_string(path.as_os_str()), &argv, &env);
    }

    pub fn run_capture(&mut self, list: &List) -> Result<String, String> {
        if let Some(res) = self.try_capture_builtin(list) {
            return res;
        }
        let (r, w) = proc::pipe()?;
        match proc::fork()? {
            0 => {
                proc::close(r);
                if proc::dup2(w, 1).is_err() {
                    proc::exit_now(1);
                }
                proc::close(w);
                proc::reset_child_signals();
                self.in_subshell = true;
                self.subshell_level += 1;
                let flow = self.run_child_list(&list);
                proc::exit_now(flow.status());
            }
            pid => {
                proc::close(w);
                let mut out: Vec<u8> = Vec::new();
                let mut buf = [0u8; 8192];
                loop {
                    let n =
                        unsafe { libc::read(r, buf.as_mut_ptr() as *mut libc::c_void, buf.len()) };
                    if n < 0 {
                        if std::io::Error::last_os_error().kind() == std::io::ErrorKind::Interrupted
                        {
                            continue;
                        }
                        break;
                    }
                    if n == 0 {
                        break;
                    }
                    out.extend_from_slice(&buf[..n as usize]);
                }
                proc::close(r);
                let st = proc::wait_pid(pid);
                self.last_cmdsub_status = Some(st);
                self.last_status = st;
                let mut s = crate::shell::bytes_to_string(&out);
                while s.ends_with('\n') {
                    s.pop();
                }
                Ok(s)
            }
        }
    }

    // ---------------- Entry points ----------------

    pub fn run_string(&mut self, src: &str) -> Flow {
        // zsh clears the error flag before each input unit (each REPL line,
        // command string, eval, sourced file), so a fatal error never leaks
        // into the next unit's list-abort decisions.
        self.errflag = false;
        match parser::parse(src) {
            Ok(list) => self.run_list(&list),
            Err(e) => {
                self.error(&e.msg);
                Flow::Normal(1)
            }
        }
    }

    pub fn run_source(&mut self, path: &str, args: &[String], fatal_unit: bool) -> Flow {
        let src = match std::fs::read(path) {
            Ok(bytes) => crate::shell::bytes_to_string(&bytes),
            Err(e) => {
                if fatal_unit && std::fs::metadata(path).map(|m| m.is_dir()).unwrap_or(false) {
                    // zsh's `source` builtin silently skips directories
                    // (reads nothing, status 0), pty/script-verified.
                    return Flow::Normal(0);
                }
                // Unreadable input: zsh exits 127 ("can't open input file")
                // for the main script and `source` returns 127.
                self.error(&format!("{path}: {e}"));
                return Flow::Normal(127);
            }
        };
        self.source_stack.push(path.to_string());
        let saved_pos = std::mem::take(&mut self.positional);
        let saved_arg0 = std::mem::replace(&mut self.arg0, path.to_string());
        if !args.is_empty() {
            self.positional = args.to_vec();
        }
        // A parse error in the file is not fatal but fails the input unit:
        // zsh's `source` builtin returns 126 for it, while the main script
        // path just exits 1 (verified against zsh 5.9).
        let flow = match parser::parse(&src) {
            Ok(list) => self.run_list(&list),
            Err(e) => {
                self.error(&e.msg);
                Flow::Normal(if fatal_unit { 126 } else { 1 })
            }
        };
        self.positional = saved_pos;
        self.arg0 = saved_arg0;
        self.source_stack.pop();
        flow
    }

    pub fn wait_for_jobs(&mut self) -> i32 {
        let mut last = 0;
        for job in self.jobs.iter_mut() {
            if job.disowned {
                continue;
            }
            if let Some(pid) = job.pids.first().copied() {
                let st = proc::wait_pid(pid);
                job.state = JobState::Done(st);
                last = st;
            }
        }
        self.jobs.retain(|j| j.disowned);
        last
    }

    /// `command` bypasses shell functions and normally selects only externals.
    pub fn run_command_prefix(&mut self, argv: &[String], default_path: bool) -> Flow {
        if argv.is_empty() {
            return Flow::Normal(0);
        }
        if self.options.posix_builtins {
            if let Some(flow) = builtins::dispatch(self, &argv[0], &argv[1..], &[]) {
                return flow;
            }
        }
        self.run_external_with_path(argv, &[], default_path, Vec::new())
    }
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

fn list_defines_function(list: &List, name: &str) -> bool {
    fn cmd_defines(c: &Command, name: &str) -> bool {
        match &c.kind {
            CommandKind::FuncDef { name: n, .. } => n == name,
            CommandKind::Brace(l) => list_defines_function(l, name),
            CommandKind::Always {
                try_body,
                always_body,
            } => list_defines_function(try_body, name) || list_defines_function(always_body, name),
            CommandKind::AnonFunc { body, .. } => cmd_defines(body, name),
            _ => false,
        }
    }
    list.iter().any(|i| {
        i.and_or.first.cmds.iter().any(|c| cmd_defines(c, name))
            || i.and_or
                .rest
                .iter()
                .any(|(_, p)| p.cmds.iter().any(|c| cmd_defines(c, name)))
    })
}

fn word_is_side_effect_free(w: &Word) -> bool {
    fn parts_ok(parts: &[WordPart]) -> bool {
        parts.iter().all(|p| match p {
            WordPart::Lit(_) | WordPart::Sq(_) | WordPart::AnsiC(_) => true,
            WordPart::Dq(inner) => parts_ok(inner),
            _ => false,
        })
    }
    parts_ok(&w.parts)
}

pub(crate) fn split_name_subscript(name: &str) -> Option<(&str, &str)> {
    let i = name.find('[')?;
    if name.ends_with(']') && i + 1 <= name.len() - 1 {
        Some((&name[..i], &name[i + 1..name.len() - 1]))
    } else {
        None
    }
}

fn access(path: &str, mode: i32) -> bool {
    use std::ffi::CString;
    let c = match CString::new(path) {
        Ok(c) => c,
        Err(_) => return false,
    };
    unsafe { libc::access(c.as_ptr(), mode) == 0 }
}

// ---------------- Signals ----------------

static PENDING_SIGNAL: std::sync::atomic::AtomicI32 = std::sync::atomic::AtomicI32::new(0);

extern "C" fn trap_handler(sig: i32) {
    PENDING_SIGNAL.store(sig, std::sync::atomic::Ordering::SeqCst);
}

pub fn install_trap_handler(sig: i32) {
    unsafe {
        let mut sa: libc::sigaction = std::mem::zeroed();
        sa.sa_sigaction = trap_handler as extern "C" fn(i32) as libc::sighandler_t;
        libc::sigemptyset(&mut sa.sa_mask);
        sa.sa_flags = 0;
        libc::sigaction(sig, &sa, std::ptr::null_mut());
    }
}

pub fn restore_default_signal(sig: i32) {
    unsafe {
        libc::signal(sig, libc::SIG_DFL);
    }
}

pub fn clear_pending_signal() {
    PENDING_SIGNAL.store(0, std::sync::atomic::Ordering::SeqCst);
}
