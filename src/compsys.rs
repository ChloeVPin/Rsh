//! Minimal compsys foundation.
//!
//! This implements the parts of zsh's completion system that a shell can
//! provide natively: the `_comps` registry filled by `compinit`/`compdef`,
//! `compadd`/`compset`/`compstate` for completion functions, dispatch from the
//! line editor, and native `_files`/`_directories`/`_commands` helpers.
//!
//! The full compsys (the `_arguments`/`_describe` framework and every
//! completion function shipped with zsh) remains out of scope.

use crate::exec::Flow;
use crate::interactive;
use crate::shell::{CompCandidate, CompctlAction, Matcher, MatcherList, Shell, Var, VarValue};

#[derive(Clone, Copy)]
pub enum NativeCompletion {
    Files,
    Directories,
    Commands,
    Parameters,
    Users,
    Hosts,
}

fn native_completion(name: &str) -> Option<NativeCompletion> {
    Some(match name {
        "_files" | "_path_files" | "_file" => NativeCompletion::Files,
        "_directories" | "_dirs" | "_path_dirs" => NativeCompletion::Directories,
        "_commands" | "_command_names" => NativeCompletion::Commands,
        "_parameters" | "_vars" => NativeCompletion::Parameters,
        "_users" => NativeCompletion::Users,
        "_hosts" => NativeCompletion::Hosts,
        _ => return None,
    })
}

impl Shell {
    fn comp_lookup(&self, cmd: &str) -> Option<String> {
        match self.get_var("_comps").map(|v| &v.value) {
            Some(VarValue::Assoc(m)) => m.iter().find(|(k, _)| k == cmd).map(|(_, v)| v.clone()),
            _ => None,
        }
    }

    fn comp_set(&mut self, cmd: &str, fname: &str) {
        let mut m = match self.get_var("_comps").map(|v| v.value.clone()) {
            Some(VarValue::Assoc(m)) => m,
            _ => Vec::new(),
        };
        if let Some(e) = m.iter_mut().find(|(k, _)| k == cmd) {
            e.1 = fname.to_string();
        } else {
            m.push((cmd.to_string(), fname.to_string()));
        }
        self.set_var("_comps", VarValue::Assoc(m));
    }

    fn comp_remove(&mut self, cmd: &str) {
        if let Some(VarValue::Assoc(mut m)) = self.get_var("_comps").map(|v| v.value.clone()) {
            m.retain(|(k, _)| k != cmd);
            self.set_var("_comps", VarValue::Assoc(m));
        }
    }

    /// Try compsys completion for the current command line. Returns None to
    /// fall back to the built-in completion.
    pub fn compsys_candidates(
        &mut self,
        words: &[String],
        current: usize,
        prefix: &str,
        suffix: &str,
    ) -> Option<(Vec<CompCandidate>, String, String)> {
        if self.comp_active || words.is_empty() {
            return None;
        }
        let cmd_word = &words[0];
        let cmd = cmd_word.rsplit('/').next().unwrap_or(cmd_word);
        let fname = self.comp_lookup(cmd).filter(|f| !f.is_empty());
        let compctl_actions = if fname.is_none() {
            self.compctl
                .get(cmd)
                .cloned()
                .or_else(|| self.compctl_default.clone())
        } else {
            None
        };
        if fname.is_none() && compctl_actions.is_none() {
            return None;
        }
        self.comp_active = true;
        self.comp_candidates.clear();
        self.comp_explanation = None;
        self.comp_message = None;
        self.push_scope();
        {
            let scope = self.scopes.last_mut().unwrap();
            scope.insert(
                "words".into(),
                Var {
                    value: VarValue::Array(words.to_vec()),
                    ..Default::default()
                },
            );
            scope.insert("CURRENT".into(), Var::scalar(current.to_string()));
            scope.insert("PREFIX".into(), Var::scalar(prefix));
            scope.insert("SUFFIX".into(), Var::scalar(suffix));
            scope.insert("IPREFIX".into(), Var::scalar(""));
            scope.insert("ISUFFIX".into(), Var::scalar(""));
            scope.insert("QIPREFIX".into(), Var::scalar(""));
            scope.insert("QISUFFIX".into(), Var::scalar(""));
            scope.insert(
                "compstate".into(),
                Var {
                    value: VarValue::Assoc(vec![
                        ("context".into(), "command".into()),
                        ("parameter".into(), String::new()),
                        ("redirect".into(), String::new()),
                        ("quote".into(), String::new()),
                        ("insert".into(), String::new()),
                        ("insert-tab".into(), "pending".into()),
                        ("list".into(), "yes".into()),
                        ("iprefix".into(), String::new()),
                        ("isuffix".into(), String::new()),
                        ("exact".into(), String::new()),
                        ("ignored".into(), String::new()),
                        ("vared".into(), String::new()),
                    ]),
                    ..Default::default()
                },
            );
        }
        if let Some(fname) = &fname {
            if let Some(native) = native_completion(fname) {
                self.run_native_completion(native, &[]);
            } else if self.functions.contains_key(fname) {
                let _ = self.call_function(fname, &[], &[]);
            } else {
                self.autoloads.insert(fname.clone());
                let _ = self.load_autoload(fname, &[], &[]);
            }
        } else if let Some(actions) = compctl_actions {
            self.run_compctl(&actions);
        }
        let (insert, list_mode) = match self.get_var("compstate").map(|v| v.value.clone()) {
            Some(VarValue::Assoc(m)) => (
                m.iter()
                    .find(|(k, _)| k == "insert")
                    .map(|(_, v)| v.clone())
                    .unwrap_or_default(),
                m.iter()
                    .find(|(k, _)| k == "list")
                    .map(|(_, v)| v.clone())
                    .unwrap_or_else(|| "yes".to_string()),
            ),
            _ => (String::new(), "yes".to_string()),
        };
        // A compdef function may have declared an ID parameter local;
        // report a failed restore rather than swallowing it.
        if let Err(e) = self.pop_scope() {
            self.error(&e);
        }
        self.comp_active = false;
        self.matcher_override = None;
        Some((std::mem::take(&mut self.comp_candidates), insert, list_mode))
    }

    fn native_candidates(&mut self, native: NativeCompletion, args: &[String]) -> Vec<String> {
        let mut prefix = self.get_str("PREFIX");
        let matchers = MatcherList::from_shell(self);
        let mut dirs_only = matches!(native, NativeCompletion::Directories);
        let mut pattern: Option<String> = None;
        if matches!(
            native,
            NativeCompletion::Files | NativeCompletion::Directories
        ) {
            let mut i = 0;
            while i < args.len() {
                match args[i].as_str() {
                    "-/" => dirs_only = true,
                    "-g" => {
                        i += 1;
                        pattern = args.get(i).cloned();
                    }
                    "-W" => {
                        i += 1;
                        if let Some(d) = args.get(i) {
                            prefix = if d.ends_with('/') {
                                format!("{d}{prefix}")
                            } else {
                                format!("{d}/{prefix}")
                            };
                        }
                    }
                    "-F" => pattern = None,
                    _ => {}
                }
                i += 1;
            }
        }
        if matches!(
            native,
            NativeCompletion::Files | NativeCompletion::Directories
        ) {
            let (dir, base) = match prefix.rfind('/') {
                Some(i) => (&prefix[..i + 1], &prefix[i + 1..]),
                None => ("", prefix.as_str()),
            };
            let all = interactive::file_candidates_filtered(dir, dirs_only);
            let names: Vec<String> = all
                .iter()
                .map(|c| c[dir.len()..].trim_end_matches('/').to_string())
                .collect();
            let mut picked: Vec<String> = matchers
                .filter_indices(&names, base)
                .into_iter()
                .map(|i| all[i].clone())
                .collect();
            if let Some(pat) = pattern {
                let ext = self.options.extended_glob;
                picked.retain(|c| {
                    let base = c.rsplit('/').next().unwrap_or(c);
                    crate::glob::pattern_match(&pat, base, ext)
                });
            }
            return picked;
        }
        let mut cands: Vec<String> = match native {
            NativeCompletion::Commands => interactive::command_candidates("", self),
            NativeCompletion::Parameters => {
                let mut v: Vec<String> = self.global.keys().cloned().collect();
                v.sort();
                v
            }
            NativeCompletion::Users => user_names(),
            NativeCompletion::Hosts => {
                let mut v = Vec::new();
                if let Ok(hosts) = std::fs::read_to_string("/etc/hosts") {
                    for line in hosts.lines() {
                        let line = line.split('#').next().unwrap_or("");
                        for field in line.split_whitespace().skip(1) {
                            v.push(field.to_string());
                        }
                    }
                }
                v
            }
            _ => Vec::new(),
        };
        cands = matchers.filter(&cands, &prefix);
        cands
    }

    fn run_native_completion(&mut self, native: NativeCompletion, args: &[String]) {
        let iprefix = self.get_str("IPREFIX");
        for c in self.native_candidates(native, args) {
            self.comp_candidates
                .push(CompCandidate::plain(format!("{iprefix}{c}")));
        }
    }

    // ---------------- builtins ----------------

    pub fn builtin_compctl(&mut self, args: &[String]) -> i32 {
        let mut actions: Vec<CompctlAction> = Vec::new();
        let mut cmds: Vec<String> = Vec::new();
        let mut use_default = false;
        let mut remove = false;
        let mut list = false;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-f" => actions.push(CompctlAction::Files),
                "-d" => actions.push(CompctlAction::Dirs),
                "-c" => actions.push(CompctlAction::Commands),
                "-v" => actions.push(CompctlAction::Variables),
                "-k" => actions.push(CompctlAction::Keywords),
                "-g" => {
                    i += 1;
                    if let Some(pat) = args.get(i) {
                        actions.push(CompctlAction::Pattern(pat.clone()));
                    }
                }
                "-K" => {
                    i += 1;
                    if let Some(f) = args.get(i) {
                        actions.push(CompctlAction::Function(f.clone()));
                    }
                }
                "-T" => use_default = true,
                "-L" => list = true,
                "+" => remove = true,
                "-x" => {}
                a if a.starts_with('-') && a.len() > 1 => {}
                a => cmds.push(a.to_string()),
            }
            i += 1;
        }
        if list || (actions.is_empty() && cmds.is_empty() && !remove) {
            let mut keys: Vec<&String> = self.compctl.keys().collect();
            keys.sort();
            for k in keys {
                crate::builtins::out(&format!("{}: {:?}\n", k, self.compctl[k]));
            }
            return 0;
        }
        if cmds.is_empty() && use_default {
            if remove {
                self.compctl_default = None;
            } else {
                self.compctl_default = Some(actions);
            }
            return 0;
        }
        for c in cmds {
            if remove {
                self.compctl.remove(&c);
            } else {
                self.compctl.insert(c, actions.clone());
            }
        }
        0
    }

    fn run_compctl(&mut self, actions: &[CompctlAction]) {
        let prefix = self.get_str("PREFIX");
        let iprefix = self.get_str("IPREFIX");
        let matchers = MatcherList::from_shell(self);
        let mut cands: Vec<String> = Vec::new();
        for a in actions {
            match a {
                CompctlAction::Files => {
                    let (dir, base) = match prefix.rfind('/') {
                        Some(i) => (&prefix[..i + 1], &prefix[i + 1..]),
                        None => ("", prefix.as_str()),
                    };
                    let all = interactive::file_candidates_filtered(dir, false);
                    let names: Vec<String> = all
                        .iter()
                        .map(|c| c[dir.len()..].trim_end_matches('/').to_string())
                        .collect();
                    for i in matchers.filter_indices(&names, base) {
                        cands.push(all[i].clone());
                    }
                }
                CompctlAction::Dirs => {
                    let (dir, base) = match prefix.rfind('/') {
                        Some(i) => (&prefix[..i + 1], &prefix[i + 1..]),
                        None => ("", prefix.as_str()),
                    };
                    let all = interactive::file_candidates_filtered(dir, true);
                    let names: Vec<String> = all
                        .iter()
                        .map(|c| c[dir.len()..].trim_end_matches('/').to_string())
                        .collect();
                    for i in matchers.filter_indices(&names, base) {
                        cands.push(all[i].clone());
                    }
                }
                CompctlAction::Commands => {
                    let all = interactive::command_candidates("", self);
                    cands.extend(matchers.filter(&all, &prefix));
                }
                CompctlAction::Variables => {
                    let mut v: Vec<String> = self.global.keys().cloned().collect();
                    v.sort();
                    cands.extend(matchers.filter(&v, &prefix));
                }
                CompctlAction::Keywords => {
                    let words: Vec<String> = [
                        "if", "then", "else", "elif", "fi", "for", "while", "until", "do", "done",
                        "case", "esac", "function", "repeat", "select", "time", "in",
                    ]
                    .iter()
                    .map(|x| x.to_string())
                    .collect();
                    cands.extend(matchers.filter(&words, &prefix));
                }
                CompctlAction::Pattern(pat) => {
                    let (dir, base) = match prefix.rfind('/') {
                        Some(i) => (&prefix[..i + 1], &prefix[i + 1..]),
                        None => ("", prefix.as_str()),
                    };
                    let read = if dir.is_empty() { "." } else { dir };
                    if let Ok(rd) = std::fs::read_dir(crate::shell::string_to_os(read)) {
                        let mut names: Vec<String> = Vec::new();
                        for e in rd.flatten() {
                            names.push(crate::shell::os_to_string(&e.file_name()));
                        }
                        names.sort();
                        let matching: Vec<String> = names
                            .into_iter()
                            .filter(|n| crate::glob::pattern_match(pat, n, false))
                            .collect();
                        for n in matchers.filter(&matching, base) {
                            cands.push(format!("{dir}{n}"));
                        }
                    }
                }
                CompctlAction::Function(f) => {
                    if self.functions.contains_key(f) || self.autoloads.contains(f) {
                        let _ = self.call_function(f, &[], &[]);
                    }
                }
            }
        }
        for c in cands {
            self.comp_candidates
                .push(CompCandidate::plain(format!("{iprefix}{c}")));
        }
    }

    pub fn builtin_compinit(&mut self, _args: &[String]) -> i32 {
        use std::io::BufRead;
        let mut map: std::collections::BTreeMap<String, String> = std::collections::BTreeMap::new();
        for d in self.fpath_dirs() {
            let rd = match std::fs::read_dir(&d) {
                Ok(rd) => rd,
                Err(_) => continue,
            };
            for e in rd.flatten() {
                let name = e.file_name().to_string_lossy().into_owned();
                let f = match std::fs::File::open(e.path()) {
                    Ok(f) => f,
                    Err(_) => continue,
                };
                let mut rdr = std::io::BufReader::new(f);
                let mut line = String::new();
                if rdr.read_line(&mut line).is_err() {
                    continue;
                }
                if let Some(rest) = line.strip_prefix("#compdef ") {
                    for cmd in rest.split_whitespace() {
                        if cmd.starts_with('-') || cmd == "{" {
                            continue;
                        }
                        map.entry(cmd.to_string()).or_insert(name.clone());
                    }
                }
            }
        }
        let pairs: Vec<(String, String)> = map.into_iter().collect();
        self.set_var("_comps", VarValue::Assoc(pairs));
        0
    }

    pub fn builtin_compdef(&mut self, args: &[String]) -> i32 {
        if args.is_empty() {
            if let Some(VarValue::Assoc(m)) = self.get_var("_comps").map(|v| v.value.clone()) {
                let mut m = m;
                m.sort();
                for (k, v) in m {
                    crate::builtins::out(&format!("{k}={v}\n"));
                }
            }
            return 0;
        }
        let mut i = 0;
        if args[0] == "-d" {
            for c in &args[1..] {
                self.comp_remove(c);
            }
            return 0;
        }
        // Skip option arguments.
        while i < args.len() && args[i].starts_with('-') {
            match args[i].as_str() {
                "-K" | "-k" | "-P" | "-p" | "-N" | "-n" => {
                    i += 2;
                }
                _ => i += 1,
            }
        }
        if i >= args.len() {
            return 0;
        }
        let fname = args[i].clone();
        i += 1;
        for cmd in &args[i..] {
            self.comp_set(cmd, &fname);
        }
        0
    }

    pub fn builtin_compadd(&mut self, args: &[String]) -> i32 {
        if !self.comp_active {
            return 1;
        }
        let mut p_prefix = String::new();
        let mut p_suffix = String::new();
        let mut match_all = false;
        let mut arrays_in: Vec<String> = Vec::new();
        let mut array_out: Option<(String, bool)> = None; // (name, also add)
        let mut desc_array: Option<String> = None;
        let mut group: Option<String> = None;
        let mut group_sorted = true;
        let mut words: Vec<String> = Vec::new();
        let mut i = 0;
        let mut end_opts = false;
        while i < args.len() {
            let a = &args[i];
            if end_opts || !a.starts_with('-') || a == "-" {
                words.push(a.clone());
                i += 1;
                continue;
            }
            if a == "--" {
                end_opts = true;
                i += 1;
                continue;
            }
            let flags: Vec<char> = a[1..].chars().collect();
            let mut k = 0;
            while k < flags.len() {
                let f = flags[k];
                k += 1;
                match f {
                    'P' => {
                        i += 1;
                        if let Some(v) = args.get(i) {
                            p_prefix = v.clone();
                        }
                    }
                    'S' => {
                        i += 1;
                        if let Some(v) = args.get(i) {
                            p_suffix = v.clone();
                        }
                    }
                    'a' => {
                        i += 1;
                        if let Some(v) = args.get(i) {
                            arrays_in.push(v.clone());
                        }
                    }
                    'O' | 'A' => {
                        i += 1;
                        if let Some(v) = args.get(i) {
                            array_out = Some((v.clone(), f == 'A'));
                        }
                    }
                    'U' => match_all = true,
                    'd' => {
                        i += 1;
                        desc_array = args.get(i).cloned();
                    }
                    'X' => {
                        i += 1;
                        self.comp_explanation = args.get(i).cloned();
                    }
                    'x' => {
                        i += 1;
                        self.comp_message = args.get(i).cloned();
                    }
                    'J' | 'V' => {
                        i += 1;
                        group = args.get(i).cloned();
                        group_sorted = f == 'J';
                    }
                    'Q' | 'f' | 'e' | 'l' | 'q' | 'z' | 'k' | 's' | '1' | '2' | 'y' | 'E' | 'r'
                    | 'R' | 'W' | 'M' | 'F' | 'o' => {
                        if matches!(f, 'r' | 'R' | 'W' | 'M' | 'F' | 'o') {
                            i += 1;
                        }
                    }
                    _ => {}
                }
            }
            i += 1;
        }
        let mut cands = words;
        for name in arrays_in {
            match self.get_var(&name).map(|v| v.value.clone()) {
                Some(VarValue::Array(a)) => cands.extend(a),
                Some(VarValue::Scalar(s)) => cands.push(s),
                _ => {}
            }
        }
        let prefix = self.get_str("PREFIX");
        let iprefix = self.get_str("IPREFIX");
        let matchers = MatcherList::from_shell(self);
        let descs: Vec<String> =
            match desc_array.and_then(|n| self.get_var(&n).map(|v| v.value.clone())) {
                Some(VarValue::Array(a)) => a,
                Some(VarValue::Scalar(s)) => vec![s],
                _ => Vec::new(),
            };
        let mut all_pairs: Vec<(String, String)> = Vec::new();
        let mut di = 0usize;
        for c in cands {
            let desc = descs.get(di).cloned().unwrap_or_default();
            di += 1;
            all_pairs.push((format!("{iprefix}{p_prefix}{c}{p_suffix}"), desc));
        }
        let inserts: Vec<String> = all_pairs.iter().map(|(i, _)| i.clone()).collect();
        let idxs: Vec<usize> = if match_all {
            (0..all_pairs.len()).collect()
        } else {
            matchers.filter_indices(&inserts, &prefix)
        };
        let mut added: Vec<CompCandidate> = Vec::new();
        for i in idxs {
            let (insert, desc) = all_pairs[i].clone();
            let display = if desc.is_empty() {
                insert.clone()
            } else {
                format!("{insert} -- {desc}")
            };
            added.push(CompCandidate {
                insert,
                display,
                group: group.clone(),
                sort_group: group_sorted,
            });
        }
        if let Some((arr, also)) = array_out {
            self.set_array(&arr, added.iter().map(|c| c.insert.clone()).collect());
            if !also {
                return 0;
            }
        }
        if added.is_empty() {
            return 1;
        }
        self.comp_candidates.extend(added);
        0
    }

    pub fn builtin_compset(&mut self, args: &[String]) -> i32 {
        if !self.comp_active {
            return 1;
        }
        let ext = self.options.extended_glob;
        let mut changed = false;
        let mut i = 0;
        while i < args.len() {
            let a = &args[i];
            if a == "--" || !a.starts_with('-') {
                break;
            }
            for f in a[1..].chars() {
                match f {
                    'P' | 'S' | 's' => {
                        i += 1;
                        let pat = match args.get(i) {
                            Some(p) => p.clone(),
                            None => continue,
                        };
                        if f == 'P' {
                            let prefix = self.get_str("PREFIX");
                            let rest = crate::glob::remove_prefix(&prefix, &pat, true, ext);
                            let matched = &prefix[..prefix.len() - rest.len()];
                            if !matched.is_empty() {
                                let ip = format!("{}{}", self.get_str("IPREFIX"), matched);
                                self.set_scalar("IPREFIX", ip);
                                self.set_scalar("PREFIX", rest);
                                changed = true;
                            }
                        } else if f == 'S' {
                            let suffix = self.get_str("SUFFIX");
                            let rest = crate::glob::remove_suffix(&suffix, &pat, true, ext);
                            let matched = &suffix[rest.len()..];
                            if !matched.is_empty() {
                                let is = format!("{}{}", matched, self.get_str("ISUFFIX"));
                                self.set_scalar("ISUFFIX", is);
                                self.set_scalar("SUFFIX", rest);
                                changed = true;
                            }
                        } else {
                            // -s sep: split PREFIX at sep
                            let prefix = self.get_str("PREFIX");
                            if let Some(pos) = prefix.find(&pat) {
                                let cut = pos + pat.len();
                                let ip = format!("{}{}", self.get_str("IPREFIX"), &prefix[..cut]);
                                self.set_scalar("IPREFIX", ip);
                                self.set_scalar("PREFIX", prefix[cut..].to_string());
                                changed = true;
                            }
                        }
                    }
                    'q' => {
                        let p = crate::expand::shell_quote_backslash(&self.get_str("PREFIX"));
                        let s = crate::expand::shell_quote_backslash(&self.get_str("SUFFIX"));
                        self.set_scalar("PREFIX", p);
                        self.set_scalar("SUFFIX", s);
                        changed = true;
                    }
                    _ => {}
                }
            }
            i += 1;
        }
        if changed {
            0
        } else {
            1
        }
    }

    pub fn builtin_compquote(&mut self, args: &[String]) -> i32 {
        for name in args {
            let v = self.get_str(name);
            let q = crate::expand::shell_quote_backslash(&v);
            self.set_scalar(name, q);
        }
        0
    }

    pub fn builtin_zle(&mut self, args: &[String]) -> i32 {
        if args.is_empty() {
            return 0;
        }
        match args[0].as_str() {
            "-N" => {
                // zle -N widget [function]
                let widget = match args.get(1) {
                    Some(w) => w.clone(),
                    None => return 1,
                };
                let func = args.get(2).cloned().unwrap_or_else(|| widget.clone());
                self.zle_widgets.insert(widget, func);
                0
            }
            "-A" => {
                // zle -A old new
                if let (Some(old), Some(new)) = (args.get(1), args.get(2)) {
                    if let Some(f) = self.zle_widgets.get(old).cloned() {
                        self.zle_widgets.insert(new.clone(), f);
                    }
                }
                0
            }
            "-l" | "-L" => {
                let mut names: Vec<&String> = self.zle_widgets.keys().collect();
                names.sort();
                for n in names {
                    crate::builtins::out(&format!("{n}\n"));
                }
                0
            }
            "-M" => {
                if let Some(msg) = args.get(1) {
                    crate::builtins::err(msg);
                    crate::builtins::err("\n");
                }
                0
            }
            "-K" => {
                if let Some(km) = args.get(1) {
                    self.zle_keymap_request = Some(km.clone());
                }
                0
            }
            "-R" | "-F" | "-C" | "-a" | "-I" => 0,
            name => {
                // `zle widget-name` invokes another widget.
                if let Some(func) = self.zle_widgets.get(name).cloned() {
                    let _ = self.call_function(&func, &args[1..], &[]);
                    0
                } else {
                    1
                }
            }
        }
    }
}

// ---------------- Framework helpers ----------------
//
// Real zsh compsys is zsh code driving the comp* builtins. rsh intercepts the
// framework entry points while completion is active and implements the common
// subset natively: _arguments, _describe, _values, _alternative, _wanted,
// _message and the native helper functions.

#[derive(Clone, Copy, PartialEq, Eq)]
enum ArgMode {
    Separate,
    AttachedOnly,
    AttachedOrSeparate,
    EqualsOrSeparate,
    EqualsOnly,
}

#[derive(Clone)]
struct ArgSpec {
    names: Vec<String>,
    desc: String,
    excludes: Vec<String>,
    actions: Vec<(u8, String)>,
    arg_mode: ArgMode,
    repeat: bool,
}

#[derive(Clone)]
struct PosSpec {
    index: Option<usize>,
    rest: bool,
    actions: Vec<(u8, String)>,
}

/// Split an action string into words, honoring embedded quotes.
fn split_action_words(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut chars = s.chars().peekable();
    let mut in_single = false;
    let mut in_double = false;
    while let Some(c) = chars.next() {
        match c {
            '\'' if !in_double => in_single = !in_single,
            '"' if !in_single => in_double = !in_double,
            '\\' => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            c if c.is_whitespace() && !in_single && !in_double => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Split on ':' at top level, respecting brackets, braces, parens and escapes.
fn split_colons(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    cur.push(n);
                }
            }
            '(' | '[' | '{' => {
                depth += 1;
                cur.push(c);
            }
            ')' | ']' | '}' => {
                depth -= 1;
                cur.push(c);
            }
            ':' if depth == 0 => out.push(std::mem::take(&mut cur)),
            _ => cur.push(c),
        }
    }
    out.push(cur);
    out
}

fn user_names() -> Vec<String> {
    let mut v = Vec::new();
    // getpwent consults the system directory service, unlike /etc/passwd.
    unsafe {
        libc::setpwent();
        loop {
            let pw = libc::getpwent();
            if pw.is_null() {
                break;
            }
            if let Ok(name) = std::ffi::CStr::from_ptr((*pw).pw_name).to_str() {
                v.push(name.to_string());
            }
        }
        libc::endpwent();
    }
    v
}

fn find_bracket_end(s: &str) -> Option<usize> {
    let mut depth = 0;
    for (i, c) in s.char_indices() {
        match c {
            '[' => depth += 1,
            ']' => {
                depth -= 1;
                if depth == 0 {
                    return Some(i);
                }
            }
            _ => {}
        }
    }
    None
}

impl Shell {
    pub fn run_compsys_helper(&mut self, name: &str, args: &[String]) -> Option<Flow> {
        let native = match name {
            "_files" | "_path_files" | "_file" => Some(NativeCompletion::Files),
            "_directories" | "_dirs" | "_path_dirs" => Some(NativeCompletion::Directories),
            "_commands" | "_command_names" => Some(NativeCompletion::Commands),
            "_parameters" | "_vars" => Some(NativeCompletion::Parameters),
            "_users" => Some(NativeCompletion::Users),
            "_hosts" => Some(NativeCompletion::Hosts),
            _ => None,
        };
        if let Some(n) = native {
            self.run_native_completion(n, args);
            return Some(Flow::Normal(0));
        }
        match name {
            "_options" => {
                let prefix = self.get_str("PREFIX");
                let names: Vec<String> = crate::shell::OPTION_NAMES
                    .iter()
                    .map(|s| s.to_string())
                    .collect();
                let matchers = MatcherList::from_shell(self);
                let mut candidates: Vec<String> = matchers.filter(&names, &prefix);
                if prefix.len() >= 2 && prefix[..2].eq_ignore_ascii_case("no") {
                    for name in matchers.filter(&names, &prefix[2..]) {
                        candidates.push(format!("no{name}"));
                    }
                }
                candidates.sort();
                candidates.dedup();
                for c in candidates {
                    self.comp_candidates.push(CompCandidate::plain(c));
                }
                Some(Flow::Normal(0))
            }
            "_tilde" => {
                let prefix = self.get_str("PREFIX");
                let (tilde, rest) = match prefix.strip_prefix('~') {
                    Some(r) => ("~", r.to_string()),
                    None => ("", prefix.clone()),
                };
                let mut users = user_names();
                users.sort();
                let matchers = MatcherList::from_shell(self);
                for c in matchers.filter(&users, &rest) {
                    self.comp_candidates
                        .push(CompCandidate::plain(format!("{tilde}{c}/")));
                }
                Some(Flow::Normal(0))
            }
            "_message" => {
                if !args.is_empty() {
                    self.comp_message = Some(args.join(" "));
                }
                Some(Flow::Normal(0))
            }
            "_describe" => {
                self.helper_describe(args);
                Some(Flow::Normal(0))
            }
            "_values" => {
                self.helper_values(args);
                Some(Flow::Normal(0))
            }
            "_alternative" => {
                self.helper_alternative(args);
                Some(Flow::Normal(0))
            }
            "_wanted" => {
                if args.len() >= 3 {
                    let act = args[2..].join(" ");
                    let _ = self.apply_action(&act);
                }
                Some(Flow::Normal(0))
            }
            "_arguments" => Some(Flow::Normal(self.helper_arguments(args))),
            "_tags" | "_requested" | "_next_label" | "_guard" | "_description" | "_all_labels"
            | "_comp_tags" => Some(Flow::Normal(0)),
            "_history" => {
                let prefix = self.get_str("PREFIX");
                let matchers = MatcherList::from_shell(self);
                let lines: Vec<String> = self.history.iter().cloned().rev().collect();
                for c in matchers.filter(&lines, &prefix) {
                    self.comp_candidates.push(CompCandidate::plain(c));
                }
                Some(Flow::Normal(0))
            }
            "_signals" => {
                let prefix = self.get_str("PREFIX");
                let matchers = MatcherList::from_shell(self);
                let sigs: Vec<String> = [
                    "HUP", "INT", "QUIT", "ILL", "TRAP", "ABRT", "BUS", "FPE", "KILL", "USR1",
                    "SEGV", "USR2", "PIPE", "ALRM", "TERM", "CHLD", "CONT", "STOP", "TSTP", "TTIN",
                    "TTOU", "WINCH",
                ]
                .iter()
                .map(|x| x.to_string())
                .collect();
                for c in matchers.filter(&sigs, &prefix) {
                    self.comp_candidates.push(CompCandidate::plain(c));
                }
                Some(Flow::Normal(0))
            }
            "_jobs" => {
                let prefix = self.get_str("PREFIX");
                let jobs: Vec<String> = self.jobs.iter().map(|j| format!("%{}", j.id)).collect();
                for c in MatcherList::from_shell(self).filter(&jobs, &prefix) {
                    self.comp_candidates.push(CompCandidate::plain(c));
                }
                Some(Flow::Normal(0))
            }
            "_multi_parts" => {
                self.helper_multi_parts(args);
                Some(Flow::Normal(0))
            }
            "_dispatch" => {
                if let Some(cmd) = args.first() {
                    if let Some(fname) = self.comp_lookup(cmd) {
                        let fargs: Vec<String> = args[1..].to_vec();
                        if self.functions.contains_key(&fname) {
                            let _ = self.call_function(&fname, &fargs, &[]);
                        } else {
                            self.autoloads.insert(fname.clone());
                            let _ = self.load_autoload(&fname, &fargs, &[]);
                        }
                    }
                }
                Some(Flow::Normal(0))
            }
            "_call_function" => {
                if let Some(fname) = args.first() {
                    let fargs: Vec<String> = args[1..].to_vec();
                    if self.functions.contains_key(fname) {
                        let _ = self.call_function(fname, &fargs, &[]);
                    }
                }
                Some(Flow::Normal(0))
            }
            _ => None,
        }
    }

    fn apply_action(&mut self, action: &str) -> i32 {
        match self.run_action(action) {
            Ok(cands) => {
                self.comp_candidates.extend(cands);
                0
            }
            Err(e) if e == "__state__" => 300,
            Err(_) => 1,
        }
    }

    fn run_action(&mut self, action: &str) -> Result<Vec<CompCandidate>, String> {
        let a = action.trim();
        if a.is_empty() {
            return Ok(Vec::new());
        }
        if let Some(state) = a.strip_prefix("->") {
            self.set_scalar("state", state.trim());
            return Err("__state__".into());
        }
        let ip = self.get_str("IPREFIX");
        if a.starts_with('(') && a.ends_with(')') {
            return Ok(a[1..a.len() - 1]
                .split_whitespace()
                .map(|x| CompCandidate::plain(format!("{ip}{x}")))
                .collect());
        }
        if let Some(rest) = a.strip_prefix('$') {
            let name = rest
                .split(|c| c == '[' || c == ' ' || c == ':')
                .next()
                .unwrap_or(rest);
            if let Some(v) = self.get_var(name) {
                return Ok(match &v.value {
                    VarValue::Scalar(s) => vec![CompCandidate::plain(format!("{ip}{s}"))],
                    VarValue::Array(arr) => arr
                        .iter()
                        .map(|s| CompCandidate::plain(format!("{ip}{s}")))
                        .collect(),
                    VarValue::Assoc(m) => m
                        .iter()
                        .map(|(_, v)| CompCandidate::plain(format!("{ip}{v}")))
                        .collect(),
                });
            }
            return Ok(Vec::new());
        }
        let words = split_action_words(a);
        if words.is_empty() {
            return Ok(Vec::new());
        }
        let name = words[0].clone();
        if let Some(native) = native_completion(&name) {
            let ip = self.get_str("IPREFIX");
            return Ok(self
                .native_candidates(native, &words[1..])
                .into_iter()
                .map(|c| CompCandidate::plain(format!("{ip}{c}")))
                .collect());
        }
        if self.run_compsys_helper(&name, &words[1..]).is_some() {
            return Ok(Vec::new());
        }
        if self.functions.contains_key(&name) || self.autoloads.contains(&name) {
            let before = self.comp_candidates.len();
            let mut fargs: Vec<String> = words[1..].to_vec();
            fargs.extend(self.action_extra.iter().cloned());
            let _ = self.call_function(&name, &fargs, &[]);
            return Ok(self.comp_candidates.split_off(before));
        }
        Ok(Vec::new())
    }

    fn helper_multi_parts(&mut self, args: &[String]) {
        let sep = args.first().cloned().unwrap_or_else(|| "/".to_string());
        let elems: Vec<String> = match args.get(1) {
            Some(name) => match self.get_var(name).map(|v| v.value.clone()) {
                Some(VarValue::Array(a)) => a,
                Some(VarValue::Scalar(x)) => vec![x],
                _ => name.split_whitespace().map(|x| x.to_string()).collect(),
            },
            None => return,
        };
        let prefix = self.get_str("PREFIX");
        let parts: Vec<&str> = prefix.split(sep.as_str()).collect();
        let base = &parts[..parts.len().saturating_sub(1)];
        let last = parts.last().copied().unwrap_or("");
        let matchers = MatcherList::from_shell(self);
        let mut out: Vec<String> = Vec::new();
        for elem in &elems {
            let ec: Vec<&str> = elem.split(sep.as_str()).collect();
            if ec.len() <= base.len() {
                continue;
            }
            if ec[..base.len()] != *base {
                continue;
            }
            let comp = ec[base.len()];
            if !matchers.matches(comp, last) {
                continue;
            }
            let mut cand = String::new();
            for c in &ec[..=base.len()] {
                if !cand.is_empty() {
                    cand.push_str(&sep);
                }
                cand.push_str(c);
            }
            if ec.len() > base.len() + 1 {
                cand.push_str(&sep);
            }
            if !out.contains(&cand) {
                out.push(cand);
            }
        }
        for c in out {
            self.comp_candidates.push(CompCandidate::plain(c));
        }
    }

    fn helper_describe(&mut self, args: &[String]) {
        let mut i = 0;
        let mut group: Option<String> = None;
        while i < args.len() && args[i].starts_with('-') && args[i] != "-" {
            match args[i].as_str() {
                "-J" | "-V" => {
                    i += 1;
                    group = args.get(i).cloned().or(group);
                }
                "-t" | "-X" | "-y" | "-q" | "-r" | "-R" | "-S" | "-l" | "-d" => {
                    i += 2;
                }
                _ => i += 1,
            }
        }
        let matchers = MatcherList::from_shell(self);
        while i < args.len() {
            i += 1; // description
            if i >= args.len() {
                break;
            }
            let name1 = args[i].clone();
            i += 1;
            let mut name2: Option<String> = None;
            if i < args.len()
                && !args[i].starts_with('-')
                && args[i] != "--"
                && self.var_exists(&args[i])
            {
                name2 = Some(args[i].clone());
                i += 1;
            }
            // Completion options for this group are skipped.
            while i < args.len() && args[i] != "--" {
                i += 1;
            }
            if i < args.len() && args[i] == "--" {
                i += 1;
            }
            let vals1: Vec<String> = match self.get_var(&name1).map(|v| v.value.clone()) {
                Some(VarValue::Array(a)) => a,
                Some(VarValue::Scalar(s)) => vec![s],
                _ => vec![name1.clone()],
            };
            let vals2: Option<Vec<String>> =
                name2
                    .as_ref()
                    .and_then(|n| match self.get_var(n).map(|v| v.value.clone()) {
                        Some(VarValue::Array(a)) => Some(a),
                        Some(VarValue::Scalar(s)) => Some(vec![s]),
                        _ => None,
                    });
            let mut pairs: Vec<(String, String)> = Vec::new();
            for (idx, raw) in vals1.iter().enumerate() {
                let (word, desc) = split_completion_desc(raw);
                let insert = vals2
                    .as_ref()
                    .and_then(|v| v.get(idx).cloned())
                    .unwrap_or(word);
                pairs.push((insert, desc));
            }
            let insert_list: Vec<String> = pairs.iter().map(|(i, _)| i.clone()).collect();
            let prefix = self.get_str("PREFIX");
            for i in matchers.filter_indices(&insert_list, &prefix) {
                let (insert, desc) = pairs[i].clone();
                let display = if desc.is_empty() {
                    insert.clone()
                } else {
                    format!("{insert} -- {desc}")
                };
                self.comp_candidates.push(CompCandidate {
                    insert,
                    display,
                    group: group.clone(),
                    sort_group: true,
                });
            }
        }
    }

    fn helper_values(&mut self, args: &[String]) {
        let mut i = 0;
        let mut sep = String::new();
        while i < args.len() && args[i].starts_with('-') && args[i] != "-" {
            match args[i].as_str() {
                "-s" | "-S" => {
                    i += 1;
                    if let Some(v) = args.get(i) {
                        sep = v.clone();
                    }
                }
                "-A" | "-O" | "-w" | "-d" => i += 2,
                _ => i += 1,
            }
            i += 1;
        }
        if i < args.len() {
            i += 1; // description
        }
        let prefix = self.get_str("PREFIX");
        let (base, last) = if sep.is_empty() {
            (String::new(), prefix.clone())
        } else {
            match prefix.rfind(&sep) {
                Some(pos) => (
                    prefix[..pos + sep.len()].to_string(),
                    prefix[pos + sep.len()..].to_string(),
                ),
                None => (String::new(), prefix.clone()),
            }
        };
        let segment = last.clone();
        if !sep.is_empty() {
            self.set_scalar("PREFIX", last);
        }
        let matchers = MatcherList::from_shell(self);
        let mut collected: Vec<CompCandidate> = Vec::new();
        while i < args.len() {
            let spec = args[i].clone();
            i += 1;
            let parts = split_colons(&spec);
            let word_part = parts.first().cloned().unwrap_or_default();
            let action = parts.last().cloned().unwrap_or_default();
            if parts.len() >= 2 && !action.is_empty() {
                if let Ok(c) = self.run_action(&action) {
                    collected.extend(c);
                }
            } else {
                let w = word_part
                    .split('[')
                    .next()
                    .unwrap_or(&word_part)
                    .to_string();
                if !w.is_empty() && matchers.matches(&w, &segment) {
                    collected.push(CompCandidate::plain(w));
                }
            }
        }
        if !sep.is_empty() {
            self.set_scalar("PREFIX", prefix);
            let existing: Vec<String> = base
                .split(&sep)
                .filter(|x| !x.is_empty())
                .map(|x| x.to_string())
                .collect();
            for c in collected {
                if existing.iter().any(|e| *e == c.insert) {
                    continue;
                }
                let insert = format!("{base}{}", c.insert);
                let display = format!("{base}{}", c.display);
                self.comp_candidates.push(CompCandidate {
                    insert,
                    display,
                    group: c.group,
                    sort_group: c.sort_group,
                });
            }
        } else {
            self.comp_candidates.extend(collected);
        }
    }

    fn helper_alternative(&mut self, args: &[String]) {
        for spec in args {
            let action = match spec.split_once(':') {
                Some((_, a)) => a,
                None => spec.as_str(),
            };
            if let Ok(c) = self.run_action(action) {
                if !c.is_empty() {
                    self.comp_candidates.extend(c);
                    return;
                }
            }
        }
    }

    fn parse_arguments_spec(&self, spec: &str, opts: &mut Vec<ArgSpec>, pos: &mut Vec<PosSpec>) {
        let mut t = spec;
        let mut excludes: Vec<String> = Vec::new();
        while t.starts_with('(') {
            match t.find(')') {
                Some(e) => {
                    for nm in t[1..e].split_whitespace() {
                        excludes.push(nm.to_string());
                    }
                    t = &t[e + 1..];
                }
                None => break,
            }
        }
        let mut rest = false;
        let mut repeat = false;
        if let Some(r) = t.strip_prefix('*') {
            if r.starts_with('-') || r.starts_with('+') {
                repeat = true;
                t = r;
            } else {
                rest = true;
                t = r;
            }
        }
        let mut index = None;
        let digits: String = t.chars().take_while(|c| c.is_ascii_digit()).collect();
        if !digits.is_empty() {
            index = digits.parse().ok();
            t = &t[digits.len()..];
        }
        let mut names: Vec<String> = Vec::new();
        let mut arg_mode = ArgMode::Separate;
        if t.starts_with('-') || t.starts_with('+') {
            let end = t.find(|c| c == '[' || c == ':').unwrap_or(t.len());
            let mut names_part = &t[..end];
            if let Some(x) = names_part.strip_suffix("=-") {
                names_part = x;
                arg_mode = ArgMode::EqualsOnly;
            } else if let Some(x) = names_part.strip_suffix('=') {
                names_part = x;
                arg_mode = ArgMode::EqualsOrSeparate;
            } else if let Some(x) = names_part.strip_suffix('-') {
                names_part = x;
                arg_mode = ArgMode::AttachedOnly;
            } else if let Some(x) = names_part.strip_suffix('+') {
                names_part = x;
                arg_mode = ArgMode::AttachedOrSeparate;
            }
            if names_part.starts_with("-+") || names_part.starts_with("+-") {
                for nm in names_part[2..].split(',') {
                    if !nm.is_empty() {
                        names.push(format!("-{nm}"));
                        names.push(format!("+{nm}"));
                    }
                }
            } else {
                for nm in names_part.split(',') {
                    if !nm.is_empty() {
                        names.push(nm.to_string());
                    }
                }
            }
            t = &t[end..];
        }
        let mut desc = String::new();
        if t.starts_with('[') {
            if let Some(e) = find_bracket_end(t) {
                desc = t[1..e].to_string();
                t = &t[e + 1..];
            }
        }
        let mut actions: Vec<(u8, String)> = Vec::new();
        if t.starts_with(':') {
            let parts = split_colons(t);
            let mut k = 1;
            while k < parts.len() {
                let mut colons = 0u8;
                while k < parts.len() && parts[k].is_empty() && k + 1 < parts.len() {
                    colons += 1;
                    k += 1;
                }
                let action = parts.get(k + 1).cloned().unwrap_or_default();
                actions.push((colons, action));
                k += 2;
            }
        }
        if !names.is_empty() {
            opts.push(ArgSpec {
                names,
                desc,
                excludes,
                actions,
                arg_mode,
                repeat,
            });
        } else {
            pos.push(PosSpec {
                index,
                rest,
                actions,
            });
        }
    }

    /// `_arguments --`: derive option specs from the command's --help output.
    fn help_specs(&mut self, rest: &[String], opts: &mut Vec<ArgSpec>) {
        let mut locale_c = true;
        let mut ignore: Vec<String> = Vec::new();
        let mut helpspecs: Vec<(String, String, String)> = Vec::new();
        let mut i = 0;
        while i < rest.len() {
            match rest[i].as_str() {
                "-l" => {
                    locale_c = false;
                    i += 1;
                }
                "-i" => {
                    i += 1;
                    if let Some(spec) = rest.get(i) {
                        if spec.starts_with('(') && spec.ends_with(')') {
                            ignore.extend(split_pattern_list(&spec[1..spec.len() - 1]));
                        } else if let Some(VarValue::Array(a)) =
                            self.get_var(spec).map(|v| v.value.clone())
                        {
                            ignore.extend(a);
                        } else {
                            ignore.push(spec.clone());
                        }
                    }
                    i += 1;
                }
                "-s" => {
                    i += 2;
                }
                other => {
                    let parts = split_colons(other);
                    if parts.len() >= 3 {
                        helpspecs.push((parts[0].clone(), parts[1].clone(), parts[2..].join(":")));
                    }
                    i += 1;
                }
            }
        }
        let cmd = match self.get_var("words").map(|v| v.value.clone()) {
            Some(VarValue::Array(a)) => a.first().cloned().unwrap_or_default(),
            Some(VarValue::Scalar(x)) => x,
            _ => String::new(),
        };
        if cmd.is_empty() {
            return;
        }
        let text = match self.command_help(&cmd, locale_c) {
            Some(t) => t,
            None => return,
        };
        let mut seen: std::collections::HashSet<String> = std::collections::HashSet::new();
        for line in text.lines() {
            let (names, desc, arg) = match parse_help_line(line) {
                Some(x) => x,
                None => continue,
            };
            if names.iter().any(|n| n == "--help" || n == "-h") {
                continue;
            }
            if names.iter().any(|n| {
                ignore
                    .iter()
                    .any(|pat| crate::glob::pattern_match(pat, n, true))
            }) {
                continue;
            }
            if names.iter().any(|n| seen.contains(n)) {
                continue;
            }
            for n in &names {
                seen.insert(n.clone());
            }
            let mut actions = Vec::new();
            if let Some(arg) = &arg {
                let mut act = None;
                for (pat, _msg, action) in &helpspecs {
                    let p = pat.strip_suffix("(-)").unwrap_or(pat);
                    if crate::glob::pattern_match(p, arg, true)
                        || crate::glob::pattern_match(p, &desc, true)
                    {
                        act = Some(action.clone());
                        break;
                    }
                }
                let a = arg.to_uppercase();
                let action = act.unwrap_or_else(|| {
                    if a.contains("DIR") || a.contains("PATH") {
                        "_files -/".to_string()
                    } else {
                        "_files".to_string()
                    }
                });
                actions.push((0u8, action));
            }
            opts.push(ArgSpec {
                names,
                desc,
                excludes: Vec::new(),
                actions,
                arg_mode: ArgMode::Separate,
                repeat: false,
            });
        }
    }

    /// Run `cmd --help` with a timeout and return its output.
    fn command_help(&mut self, cmd: &str, locale_c: bool) -> Option<String> {
        use std::io::Read;
        let path = self.find_command(cmd)?;
        let mut c = std::process::Command::new(&path);
        c.arg("--help");
        c.stdout(std::process::Stdio::piped());
        c.stderr(std::process::Stdio::piped());
        if locale_c {
            c.env("LC_ALL", "C");
        }
        let mut child = c.spawn().ok()?;
        let start = std::time::Instant::now();
        loop {
            match child.try_wait() {
                Ok(Some(_)) => break,
                Ok(None) => {
                    if start.elapsed() > std::time::Duration::from_millis(2000) {
                        let _ = child.kill();
                        let _ = child.wait();
                        return None;
                    }
                    std::thread::sleep(std::time::Duration::from_millis(5));
                }
                Err(_) => {
                    let _ = child.kill();
                    return None;
                }
            }
        }
        let mut text = String::new();
        if let Some(mut out) = child.stdout.take() {
            let _ = out.read_to_string(&mut text);
        }
        if let Some(mut e) = child.stderr.take() {
            let _ = e.read_to_string(&mut text);
        }
        Some(text)
    }

    fn helper_arguments(&mut self, args: &[String]) -> i32 {
        let words: Vec<String> = match self.get_var("words").map(|v| v.value.clone()) {
            Some(VarValue::Array(a)) => a,
            Some(VarValue::Scalar(s)) if !s.is_empty() => vec![s],
            _ => Vec::new(),
        };
        let current: usize = self.get_str("CURRENT").parse().unwrap_or(1);
        let mut option_specs: Vec<ArgSpec> = Vec::new();
        let mut pos_specs: Vec<PosSpec> = Vec::new();
        let mut allow_c = false;
        let mut allow_stack = false;
        let mut allow_stack_args = false;
        let mut want_normarg = false;
        let mut ignore_pattern: Option<String> = None;
        let mut help_mode = false;
        let mut i = 0;
        while i < args.len() {
            match args[i].as_str() {
                "-A" => {
                    ignore_pattern = args.get(i + 1).cloned();
                    i += 2;
                    continue;
                }
                "-O" => {
                    if let Some(name) = args.get(i + 1) {
                        self.action_extra = match self.get_var(name).map(|v| v.value.clone()) {
                            Some(VarValue::Array(a)) => a,
                            Some(VarValue::Scalar(x)) => vec![x],
                            _ => Vec::new(),
                        };
                    }
                    i += 2;
                    continue;
                }
                "-M" => {
                    if let Some(spec) = args.get(i + 1) {
                        self.matcher_override = Some(Matcher {
                            case_insensitive: spec.contains("m:"),
                            substring: spec.contains("r:|") || spec.contains("l:"),
                        });
                    }
                    i += 2;
                    continue;
                }
                "-i" | "-W" => {
                    i += 2;
                    continue;
                }
                "-C" => {
                    allow_c = true;
                    i += 1;
                    continue;
                }
                "-S" => {
                    i += 1;
                    continue;
                }
                "-s" => {
                    allow_stack = true;
                    i += 1;
                    continue;
                }
                "-w" => {
                    allow_stack_args = true;
                    i += 1;
                    continue;
                }
                "-n" => {
                    want_normarg = true;
                    i += 1;
                    continue;
                }
                "-E" | "-F" | "-e" | "-d" => {
                    i += 1;
                    continue;
                }
                ":" => {
                    i += 1;
                    break;
                }
                "--" => {
                    help_mode = true;
                    i += 1;
                    break;
                }
                _ => break,
            }
        }
        if help_mode {
            self.help_specs(&args[i..], &mut option_specs);
        } else {
            while i < args.len() {
                let spec = args[i].clone();
                i += 1;
                self.parse_arguments_spec(&spec, &mut option_specs, &mut pos_specs);
            }
        }
        let cur_word = words
            .get(current.saturating_sub(1))
            .cloned()
            .unwrap_or_default();
        let mut after_dd = false;
        let mut seen_nonopt = false;
        let mut used: Vec<String> = Vec::new();
        for w in words.iter().take(current.saturating_sub(1)).skip(1) {
            if w == "--" {
                after_dd = true;
            } else if !after_dd && (w.starts_with('-') || w.starts_with('+')) && w != "-" {
                let base = w.split('=').next().unwrap_or(w).to_string();
                if allow_stack && base.len() > 2 && !base.starts_with("--") {
                    for c in base[1..].chars() {
                        let nm = format!("-{c}");
                        used.push(nm.clone());
                        if let Some(sp) = option_specs
                            .iter()
                            .find(|sp| sp.names.iter().any(|n| *n == nm))
                        {
                            if !sp.actions.is_empty() {
                                break;
                            }
                        }
                    }
                } else {
                    used.push(base);
                }
            } else if let Some(pat) = &ignore_pattern {
                if !crate::glob::pattern_match(pat, w, self.options.extended_glob) {
                    seen_nonopt = true;
                }
            } else {
                seen_nonopt = true;
            }
        }
        // opt_args: option name -> argument(s), as zsh exposes it to the
        // completion function after _arguments runs.
        let mut opt_args: Vec<(String, String)> = Vec::new();
        {
            let mut idx = 1usize;
            while idx < current.saturating_sub(1) {
                let w = &words[idx];
                if w == "--" {
                    break;
                }
                if w.starts_with('-') || w.starts_with('+') {
                    let base = w.split('=').next().unwrap_or(w).to_string();
                    if let Some(sp) = option_specs
                        .iter()
                        .find(|sp| sp.names.iter().any(|n| *n == base))
                    {
                        let mut vals: Vec<String> = Vec::new();
                        if let Some(eq) = w.find('=') {
                            vals.push(w[eq + 1..].to_string());
                        }
                        let mut k = idx + 1;
                        while vals.len() < sp.actions.len() && k < current.saturating_sub(1) {
                            vals.push(words[k].clone());
                            k += 1;
                        }
                        let val = if vals.is_empty() {
                            "1".to_string()
                        } else {
                            vals.iter()
                                .map(|v| v.replace('\\', "\\\\").replace(':', "\\:"))
                                .collect::<Vec<_>>()
                                .join(":")
                        };
                        opt_args.push((base, val));
                        idx = k;
                        continue;
                    }
                }
                idx += 1;
            }
        }
        if !opt_args.is_empty() {
            if let Some(scope) = self.scopes.last_mut() {
                scope.insert(
                    "opt_args".into(),
                    Var {
                        value: VarValue::Assoc(opt_args),
                        ..Default::default()
                    },
                );
            } else {
                self.set_var("opt_args", VarValue::Assoc(opt_args));
            }
        }

        // line: the normal arguments after option processing.
        let mut line_args: Vec<String> = Vec::new();
        {
            let mut idx = 1usize;
            let stop = current.saturating_sub(1);
            while idx < stop {
                let w = &words[idx];
                if w == "--" {
                    line_args.extend_from_slice(&words[idx + 1..stop]);
                    break;
                }
                if w.starts_with('-') || w.starts_with('+') {
                    let base = w.split('=').next().unwrap_or(w);
                    if let Some(sp) = option_specs
                        .iter()
                        .find(|sp| sp.names.iter().any(|n| n == base))
                    {
                        let attached = w.contains('=');
                        let nargs = if attached { 0 } else { sp.actions.len() };
                        idx += 1 + nargs;
                        continue;
                    }
                }
                line_args.push(w.clone());
                idx += 1;
            }
        }
        if let Some(scope) = self.scopes.last_mut() {
            scope.insert(
                "line".into(),
                Var {
                    value: VarValue::Array(line_args.clone()),
                    ..Default::default()
                },
            );
        }

        if want_normarg {
            let mut normarg: i64 = -1;
            let mut idx = 1usize;
            while idx < current.saturating_sub(1) {
                let w = &words[idx];
                if w == "--" {
                    if idx + 1 < current {
                        normarg = (idx + 2) as i64;
                    }
                    break;
                }
                if w.starts_with('-') && w != "-" {
                    let base = w.split('=').next().unwrap_or(w);
                    let takes = option_specs
                        .iter()
                        .find(|sp| sp.names.iter().any(|n| n == base))
                        .map(|sp| sp.actions.len())
                        .unwrap_or(0);
                    idx += 1 + takes;
                } else {
                    normarg = (idx + 1) as i64;
                    break;
                }
            }
            self.set_scalar("NORMARG", normarg.to_string());
        }
        let options_active = !after_dd && (allow_c || !seen_nonopt);
        if options_active && (cur_word.starts_with('-') || cur_word.starts_with('+')) {
            if let Some(eq) = cur_word.find('=') {
                let nm = &cur_word[..eq];
                let val = &cur_word[eq + 1..];
                if let Some(sp) = option_specs
                    .iter()
                    .find(|sp| sp.names.iter().any(|n| n == nm))
                {
                    if let Some((_, act)) = sp.actions.first() {
                        let saved_prefix = self.get_str("PREFIX");
                        let saved_ip = self.get_str("IPREFIX");
                        self.set_scalar("PREFIX", val.to_string());
                        self.set_scalar("IPREFIX", format!("{saved_ip}{nm}="));
                        let st = self.apply_action(act);
                        self.set_scalar("PREFIX", saved_prefix);
                        self.set_scalar("IPREFIX", saved_ip);
                        return st;
                    }
                }
                return 0;
            }
            if cur_word.len() > 2 && !cur_word.starts_with("--") && cur_word.is_ascii() {
                let nm = &cur_word[..2];
                let val = &cur_word[2..];
                if let Some(sp) = option_specs
                    .iter()
                    .find(|sp| sp.names.iter().any(|n| n == nm))
                {
                    if matches!(
                        sp.arg_mode,
                        ArgMode::AttachedOnly | ArgMode::AttachedOrSeparate
                    ) {
                        if let Some((_, act)) = sp.actions.first() {
                            let saved_prefix = self.get_str("PREFIX");
                            let saved_ip = self.get_str("IPREFIX");
                            self.set_scalar("PREFIX", val.to_string());
                            self.set_scalar("IPREFIX", format!("{saved_ip}{nm}"));
                            let st = self.apply_action(act);
                            self.set_scalar("PREFIX", saved_prefix);
                            self.set_scalar("IPREFIX", saved_ip);
                            return st;
                        }
                    }
                }
            }
            if allow_stack
                && cur_word.len() >= 2
                && !cur_word.starts_with("--")
                && !cur_word.contains('=')
            {
                let chars: Vec<char> = cur_word[1..].chars().collect();
                let mut all_known = true;
                let mut used_in_word: Vec<String> = Vec::new();
                let mut arg_tail: Option<String> = None;
                for (k, c) in chars.iter().enumerate() {
                    let nm = format!("-{c}");
                    match option_specs
                        .iter()
                        .find(|sp| sp.names.iter().any(|n| *n == nm))
                    {
                        Some(sp) => {
                            used_in_word.push(nm);
                            if !sp.actions.is_empty() && k + 1 < chars.len() {
                                if allow_stack_args {
                                    arg_tail = Some(chars[k + 1..].iter().collect());
                                }
                                break;
                            }
                        }
                        None => {
                            all_known = false;
                            break;
                        }
                    }
                }
                if all_known {
                    if let Some(tail) = arg_tail {
                        let last = used_in_word.last().cloned().unwrap_or_default();
                        if let Some((_, act)) = option_specs
                            .iter()
                            .find(|sp| sp.names.iter().any(|n| *n == last))
                            .and_then(|s| s.actions.first())
                        {
                            let saved_prefix = self.get_str("PREFIX");
                            let saved_ip = self.get_str("IPREFIX");
                            let base = cur_word[..cur_word.len() - tail.len()].to_string();
                            self.set_scalar("PREFIX", tail);
                            self.set_scalar("IPREFIX", format!("{saved_ip}{base}"));
                            let st = self.apply_action(act);
                            self.set_scalar("PREFIX", saved_prefix);
                            self.set_scalar("IPREFIX", saved_ip);
                            return st;
                        }
                    } else {
                        let letters: Vec<char> = option_specs
                            .iter()
                            .flat_map(|sp| {
                                sp.names.iter().filter_map(|n| {
                                    if n.len() == 2 && n.starts_with('-') {
                                        n.chars().nth(1)
                                    } else {
                                        None
                                    }
                                })
                            })
                            .collect();
                        for c in letters {
                            let nm = format!("-{c}");
                            if used_in_word.iter().any(|u| u == &nm)
                                || used.iter().any(|u| u == &nm)
                            {
                                continue;
                            }
                            self.comp_candidates
                                .push(CompCandidate::plain(format!("{cur_word}{c}")));
                        }
                        return 0;
                    }
                }
            }
            let matchers = MatcherList::from_shell(self);
            let mut offered: Vec<(String, String)> = Vec::new();
            for sp in &option_specs {
                if sp.excludes.iter().any(|e| used.iter().any(|u| u == e)) {
                    continue;
                }
                for nm in &sp.names {
                    if !sp.repeat && used.iter().any(|u| u == nm) {
                        continue;
                    }
                    offered.push((nm.clone(), sp.desc.clone()));
                }
            }
            let names_only: Vec<String> = offered.iter().map(|(n, _)| n.clone()).collect();
            for i in matchers.filter_indices(&names_only, &cur_word) {
                let (nm, desc) = offered[i].clone();
                self.comp_candidates.push(CompCandidate {
                    insert: nm.clone(),
                    display: if desc.is_empty() {
                        nm
                    } else {
                        format!("{nm} -- {desc}")
                    },
                    group: None,
                    sort_group: true,
                });
            }
            {}
            return 0;
        }
        // Previous word is an option that takes an argument.
        if cur_word.is_empty() && current >= 2 {
            let prev_idx = current - 2;
            let prev = words[prev_idx].clone();
            if let Some(sp) = option_specs
                .iter()
                .find(|sp| sp.names.iter().any(|n| *n == prev))
            {
                if matches!(sp.arg_mode, ArgMode::AttachedOnly | ArgMode::EqualsOnly) {
                    return 0;
                }
                // Pick the action for the next argument of a multi-arg option.
                let mut used = 0usize;
                for w in &words[prev_idx + 1..current - 1] {
                    if !w.starts_with('-') && !w.starts_with('+') {
                        used += 1;
                    } else {
                        break;
                    }
                }
                let act_idx = used.min(sp.actions.len().saturating_sub(1));
                if let Some((_, act)) = sp.actions.get(act_idx) {
                    return self.apply_action(act);
                }
            }
        }
        // Positional argument number.
        let mut pos = 0usize;
        for w in words.iter().take(current.saturating_sub(1)).skip(1) {
            if w == "--" {
                after_dd = true;
                continue;
            }
            if after_dd || !w.starts_with('-') {
                if let Some(pat) = &ignore_pattern {
                    if crate::glob::pattern_match(pat, w, self.options.extended_glob) {
                        continue;
                    }
                }
                pos += 1;
            }
        }
        pos += 1;
        let spec = pos_specs
            .iter()
            .find(|sp| sp.index == Some(pos))
            .or_else(|| pos_specs.iter().find(|sp| sp.rest))
            .or_else(|| pos_specs.iter().find(|sp| sp.index.is_none()));
        if let Some(sp) = spec {
            if let Some((colons, act)) = sp.actions.first() {
                if *colons >= 1 {
                    // *:: / *::: restrict words/CURRENT to normal arguments
                    // while the action runs.
                    let saved_words = self
                        .get_var("words")
                        .map(|v| v.value.clone())
                        .unwrap_or(VarValue::Array(Vec::new()));
                    let saved_current = self.get_str("CURRENT");
                    let mut normal: Vec<String> = Vec::new();
                    if let Some(VarValue::Array(ws)) =
                        self.get_var("words").map(|v| v.value.clone())
                    {
                        if let Some(first) = ws.first() {
                            normal.push(first.clone());
                        }
                    }
                    // Normal arguments: words not beginning with - or +.
                    for w in &words[1..current.saturating_sub(1)] {
                        if !w.starts_with('-') && !w.starts_with('+') {
                            normal.push(w.clone());
                        }
                    }
                    normal.push(cur_word.clone());
                    let new_current = normal.len();
                    self.set_var("words", VarValue::Array(normal));
                    self.set_scalar("CURRENT", new_current.to_string());
                    let st = self.apply_action(act);
                    if !act.trim().starts_with("->") {
                        self.set_var("words", saved_words);
                        self.set_scalar("CURRENT", saved_current);
                    }
                    return st;
                }
                return self.apply_action(act);
            }
        }
        0
    }
}

fn split_completion_desc(s: &str) -> (String, String) {
    let mut word = String::new();
    let mut chars = s.chars();
    while let Some(c) = chars.next() {
        match c {
            '\\' => {
                if let Some(n) = chars.next() {
                    word.push(n);
                }
            }
            ':' => return (word, chars.collect()),
            _ => word.push(c),
        }
    }
    (word, String::new())
}

/// Split a literal pattern list like `a b (c d)` on top-level spaces.
fn split_pattern_list(s: &str) -> Vec<String> {
    let mut out = Vec::new();
    let mut cur = String::new();
    let mut depth = 0i32;
    for c in s.chars() {
        match c {
            '(' => {
                depth += 1;
                cur.push(c);
            }
            ')' => {
                depth -= 1;
                cur.push(c);
            }
            c if c.is_whitespace() && depth == 0 => {
                if !cur.is_empty() {
                    out.push(std::mem::take(&mut cur));
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        out.push(cur);
    }
    out
}

/// Extract (option names, description, argument name) from a --help line.
fn parse_help_line(line: &str) -> Option<(Vec<String>, String, Option<String>)> {
    let t = line.trim_start();
    if !t.starts_with('-') {
        return None;
    }
    let bytes = t.as_bytes();
    let mut pos = 0usize;
    let mut names: Vec<String> = Vec::new();
    let mut arg: Option<String> = None;
    loop {
        while pos < bytes.len() && (bytes[pos] == b' ' || bytes[pos] == b'\t') {
            pos += 1;
        }
        if pos >= bytes.len() || bytes[pos] != b'-' {
            break;
        }
        let start = pos;
        while pos < bytes.len() && !matches!(bytes[pos], b' ' | b'\t' | b',' | b'=' | b'[') {
            pos += 1;
        }
        let tok = t[start..pos].trim_end_matches(':');
        if tok == "--" || tok == "-" {
            break;
        }
        names.push(tok.to_string());
        if pos < bytes.len() && bytes[pos] == b'=' {
            pos += 1;
            let astart = pos;
            while pos < bytes.len() && !matches!(bytes[pos], b' ' | b'\t' | b',') {
                pos += 1;
            }
            let a = t[astart..pos]
                .trim_matches(|c| c == '[' || c == ']' || c == '<' || c == '>' || c == '=');
            if !a.is_empty() {
                arg = Some(a.to_string());
            }
        } else if pos < bytes.len() && bytes[pos] == b'[' {
            // --opt[=ARG]
            if let Some(close) = t[pos..].find(']') {
                let inside = &t[pos + 1..pos + close];
                if let Some(eq) = inside.find('=') {
                    let a = inside[eq + 1..].trim_matches(|c| c == '[' || c == ']');
                    if !a.is_empty() {
                        arg = Some(a.to_string());
                    }
                }
                pos += close + 1;
            }
        }
        let mut p2 = pos;
        while p2 < bytes.len() && (bytes[p2] == b',' || bytes[p2] == b' ') {
            p2 += 1;
        }
        if p2 < bytes.len() && bytes[p2] == b'-' {
            pos = p2;
            continue;
        }
        pos = p2;
        break;
    }
    if names.is_empty() {
        return None;
    }
    let mut desc = t[pos..].trim().to_string();
    // A leading all-caps token is the argument name: "-o FILE  output file".
    if arg.is_none() {
        let mut it = desc.splitn(2, char::is_whitespace);
        if let (Some(first), Some(rest)) = (it.next(), it.next()) {
            let all_caps = !first.is_empty()
                && first
                    .chars()
                    .all(|c| c.is_ascii_uppercase() || c.is_ascii_digit() || c == '_' || c == '-');
            if all_caps && first.chars().any(|c| c.is_ascii_uppercase()) {
                arg = Some(first.to_string());
                desc = rest.trim().to_string();
            }
        }
    }
    Some((names, desc, arg))
}
