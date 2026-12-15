//! Module loading and feature selection for modules with native registration.

use crate::builtins::{err, out};
use crate::module_parameter::ModuleParameter;
use crate::shell::{Shell, VarValue};

const MATHFUNC: &str = "zsh/mathfunc";
const SYSTEM: &str = "zsh/system";
// In listing order; also searched by arithmetic function name.
const MATH_FEATURES: &[&str] = &[
    "f:abs",
    "f:acos",
    "f:acosh",
    "f:asin",
    "f:asinh",
    "f:atan",
    "f:atanh",
    "f:cbrt",
    "f:ceil",
    "f:copysign",
    "f:cos",
    "f:cosh",
    "f:erf",
    "f:erfc",
    "f:exp",
    "f:expm1",
    "f:fabs",
    "f:float",
    "f:floor",
    "f:fmod",
    "f:gamma",
    "f:hypot",
    "f:ilogb",
    "f:int",
    "f:j0",
    "f:j1",
    "f:jn",
    "f:ldexp",
    "f:lgamma",
    "f:log",
    "f:log10",
    "f:log1p",
    "f:log2",
    "f:logb",
    "f:nextafter",
    "f:rand48",
    "f:rint",
    "f:scalb",
    "f:signgam",
    "f:sin",
    "f:sinh",
    "f:sqrt",
    "f:tan",
    "f:tanh",
    "f:y0",
    "f:y1",
    "f:yn",
];
const SYSTEM_FEATURES: &[&str] = &[
    "b:syserror",
    "b:sysread",
    "b:syswrite",
    "b:sysopen",
    "b:sysseek",
    "b:zsystem",
    "f:systell",
    "p:errnos",
    "p:sysparams",
];

#[derive(Clone, Copy)]
pub(crate) enum FeatureModule {
    Datetime,
    Mathfunc,
    System,
}

#[derive(Default)]
pub(crate) struct FeatureOptions<'a> {
    pub list: bool,
    pub commands: bool,
    pub exists: bool,
    pub patterns: bool,
    pub autoload: bool,
    pub target: Option<&'a str>,
}

pub(crate) enum FeatureAutoload {
    Absent,
    Loaded,
    Unavailable(String),
    Undefined(String),
}

impl FeatureModule {
    pub(crate) const ALL: [Self; 3] = [Self::Datetime, Self::Mathfunc, Self::System];

    pub(crate) fn find(name: &str) -> Option<Self> {
        match name {
            crate::datetime::MODULE => Some(Self::Datetime),
            MATHFUNC => Some(Self::Mathfunc),
            SYSTEM => Some(Self::System),
            _ => None,
        }
    }

    pub(crate) fn name(self) -> &'static str {
        match self {
            Self::Datetime => crate::datetime::MODULE,
            Self::Mathfunc => MATHFUNC,
            Self::System => SYSTEM,
        }
    }

    fn names(self) -> &'static [&'static str] {
        match self {
            Self::Datetime => crate::datetime::FEATURES,
            Self::Mathfunc => MATH_FEATURES,
            Self::System => SYSTEM_FEATURES,
        }
    }

    fn enabled(self, shell: &Shell, index: usize) -> bool {
        match self {
            Self::Datetime => shell.datetime_feature_enabled(index),
            Self::Mathfunc => shell.math_features & (1 << index) != 0,
            Self::System => {
                if let Some((name, parameter)) = system_parameter(index) {
                    shell
                        .global
                        .get(name)
                        .is_some_and(|v| v.module_parameter == Some(parameter))
                } else {
                    shell.system_features & (1 << index) != 0
                }
            }
        }
    }

    fn set_enabled(self, shell: &mut Shell, index: usize, enabled: bool) -> i32 {
        let status = self.apply_enabled(shell, index, enabled);
        if status == 0 && enabled {
            let feature = self.names()[index];
            if let Some(pending) = shell
                .module_autoloads
                .get_mut(self.name())
                .and_then(|entries| entries.get_mut(feature))
            {
                *pending = None;
            }
        }
        status
    }

    fn apply_enabled(self, shell: &mut Shell, index: usize, enabled: bool) -> i32 {
        let features = match self {
            Self::Datetime => return shell.set_datetime_feature(index, enabled),
            Self::Mathfunc => &mut shell.math_features,
            Self::System => {
                if let Some((name, parameter)) = system_parameter(index) {
                    return shell.set_module_parameter(SYSTEM, name, parameter, enabled);
                }
                &mut shell.system_features
            }
        };
        if enabled {
            *features |= 1 << index;
        } else {
            *features &= !(1 << index);
        }
        0
    }

    pub(crate) fn load(self, shell: &mut Shell) -> i32 {
        self.cancel_missing_autoloads(shell);
        shell.loaded_modules.insert(self.name());
        (0..self.names().len())
            .map(|index| self.set_enabled(shell, index, true))
            .max()
            .unwrap_or(0)
    }

    pub(crate) fn unload(self, shell: &mut Shell, ignore_missing: bool) -> i32 {
        let name = self.name();
        if !shell.loaded_modules.remove(name) {
            if !ignore_missing {
                err(&format!("zmodload: no such module {name}\n"));
                return 1;
            }
            return 0;
        }
        for index in 0..self.names().len() {
            self.set_enabled(shell, index, false);
        }
        if let Some(entries) = shell.module_autoloads.get_mut(name) {
            for pending in entries.values_mut() {
                *pending = Some(name.to_owned());
            }
        }
        0
    }

    pub(crate) fn configure(
        self,
        shell: &mut Shell,
        args: &[String],
        options: &FeatureOptions,
    ) -> i32 {
        let name = self.name();
        if (options.list || options.commands || options.exists)
            && !shell.loaded_modules.contains(name)
        {
            if !options.exists {
                err(&format!("zmodload: module `{name}' is not yet loaded\n"));
            }
            return 1;
        }
        let features = self.names();
        let mut settings = vec![None; features.len()];
        let mut listed = vec![args.is_empty(); features.len()];
        for arg in args {
            let (feature, state) = if let Some(feature) = arg.strip_prefix('+') {
                (feature, Some(true))
            } else if let Some(feature) = arg.strip_prefix('-') {
                (feature, Some(false))
            } else {
                (arg.as_str(), None)
            };
            let mut found = false;
            for (index, &candidate) in features.iter().enumerate() {
                let matched = if options.patterns {
                    crate::glob::pattern_match(feature, candidate, shell.options.extended_glob)
                } else {
                    feature == candidate
                };
                if !matched {
                    continue;
                }
                found = true;
                if options.exists && state.is_some_and(|state| state != self.enabled(shell, index))
                {
                    return 1;
                }
                settings[index] = Some(state.unwrap_or(true));
                // zsh 5.9 matches the raw argument for exact list filters.
                listed[index] |= options.patterns || state.is_none();
            }
            if !found {
                if !options.exists {
                    err(&format!(
                        "zmodload: module `{name}' has no such feature: `{arg}'\n"
                    ));
                }
                return 1;
            }
        }
        if options.exists {
            return 0;
        }
        if options.list || options.commands {
            let values = features
                .iter()
                .enumerate()
                .filter_map(|(index, &feature)| {
                    if !listed[index] {
                        return None;
                    }
                    let enabled = self.enabled(shell, index);
                    if options.list {
                        let sign = if enabled { '+' } else { '-' };
                        Some(format!("{sign}{feature}"))
                    } else {
                        enabled.then(|| feature.to_owned())
                    }
                })
                .collect::<Vec<_>>();
            return show_features(shell, "zmodload -F", name, values, options);
        }
        self.cancel_missing_autoloads(shell);
        shell.loaded_modules.insert(name);
        settings
            .into_iter()
            .enumerate()
            .filter_map(|(index, enabled)| {
                enabled.map(|enabled| self.set_enabled(shell, index, enabled))
            })
            .max()
            .unwrap_or(0)
    }

    pub(crate) fn configure_autoloads(
        self,
        shell: &mut Shell,
        requested: &str,
        args: &[String],
        options: &FeatureOptions,
    ) -> i32 {
        let module = self.name();
        if options.exists || options.list || options.commands {
            let Some(entries) = shell.module_autoloads.get(module) else {
                return 1;
            };
            if options.exists {
                let matches = args.iter().all(|arg| {
                    autoload_feature(arg)
                        .is_some_and(|(feature, present)| entries.contains_key(feature) == present)
                });
                return i32::from(!matches);
            }
            let values = entries.keys().cloned().collect();
            return show_features(shell, "zmodload -aF", module, values, options);
        }

        let mut status = 0;
        for arg in args {
            let Some((feature, add)) = autoload_feature(arg) else {
                err(&format!(
                    "zmodload: expected a builtin, math function, or parameter feature: `{arg}'\n"
                ));
                status = 1;
                continue;
            };
            if !add {
                if let Some(entries) = shell.module_autoloads.get_mut(module) {
                    entries.remove(feature);
                }
                continue;
            }
            if shell.loaded_modules.contains(module) {
                let Some(index) = self.feature_index(feature) else {
                    err(&format!(
                        "zmodload: module `{module}' has no such feature: `{feature}'\n"
                    ));
                    status = 1;
                    continue;
                };
                if self.enabled(shell, index) {
                    continue;
                }
            }
            let defined = if let Some(name) = feature.strip_prefix("b:") {
                crate::builtins::defined_builtin(shell, name)
            } else if let Some(name) = feature.strip_prefix("p:") {
                shell.var_exists(name)
            } else {
                math_function_defined(shell, &feature[2..])
            };
            let pending = !defined && shell.autoload_reference(feature).is_none();
            let entry = shell
                .module_autoloads
                .entry(module)
                .or_default()
                .entry(feature.to_owned())
                .or_default();
            if pending {
                *entry = Some(requested.to_owned());
            }
        }
        status
    }

    fn feature_index(self, feature: &str) -> Option<usize> {
        self.names()
            .iter()
            .position(|&candidate| candidate == feature)
    }

    fn cancel_missing_autoloads(self, shell: &mut Shell) {
        if let Some(entries) = shell.module_autoloads.get_mut(self.name()) {
            entries.retain(|feature, _| {
                if self.feature_index(feature).is_some() {
                    return true;
                }
                err(&format!(
                    "zmodload: module `{}' has no such feature: `{feature}': autoload cancelled\n",
                    self.name()
                ));
                false
            });
        }
    }
}

impl Shell {
    fn autoload_reference(&self, feature: &str) -> Option<(&'static str, &str)> {
        self.module_autoloads
            .iter()
            .find_map(|(&owner, entries)| Some((owner, entries.get(feature)?.as_deref()?)))
    }

    fn remove_autoload_placeholder(&mut self, feature: &str) {
        if let Some(reference) = self.module_autoloads.values_mut().find_map(|entries| {
            entries
                .get_mut(feature)
                .filter(|reference| reference.is_some())
        }) {
            *reference = None;
        }
    }

    pub(crate) fn load_autoloaded_feature(&mut self, kind: char, name: &str) -> FeatureAutoload {
        use FeatureAutoload::*;

        if self.module_autoloads.is_empty() {
            return Absent;
        }
        let feature = format!("{kind}:{name}");
        let Some((owner, requested)) = self.autoload_reference(&feature) else {
            return Absent;
        };
        let target = self.resolve_module_name(requested);
        let Some(module) = FeatureModule::find(target) else {
            let error = format!("zmodload: failed to load module `{target}': module not found");
            self.remove_autoload_placeholder(&feature);
            return Unavailable(error);
        };
        let index = module.feature_index(&feature);
        if target != owner && index.is_none() {
            let error = format!("zmodload: module `{target}' has no such feature: `{feature}'");
            self.remove_autoload_placeholder(&feature);
            return Unavailable(error);
        }
        module.cancel_missing_autoloads(self);
        if let Some(index) = index {
            self.loaded_modules.insert(module.name());
            if module.set_enabled(self, index, true) == 0 {
                return Loaded;
            }
        }
        let description = match kind {
            'b' => "builtin",
            'f' => "math function",
            _ => "parameter",
        };
        Undefined(format!(
            "zmodload: autoloading module {} failed to define {description}: {name}",
            module.name()
        ))
    }

    pub(crate) fn has_builtin_placeholder(&self, name: &str) -> bool {
        !self.module_autoloads.is_empty() && self.autoload_reference(&format!("b:{name}")).is_some()
    }

    pub(crate) fn has_builtin_autoload(&self, name: &str) -> bool {
        let feature = format!("b:{name}");
        self.module_autoloads
            .values()
            .any(|entries| entries.contains_key(&feature))
    }

    pub(crate) fn load_autoloaded_parameter(&mut self, name: &str) -> Result<(), String> {
        use FeatureAutoload::*;

        if self.module_autoloads.is_empty() || self.var_exists(name) {
            return Ok(());
        }
        match self.load_autoloaded_feature('p', name) {
            Absent | Loaded => Ok(()),
            Unavailable(message) | Undefined(message) => Err(message),
        }
    }

    pub(crate) fn has_parameter_placeholder(&self, name: &str) -> bool {
        !self.module_autoloads.is_empty() && self.autoload_reference(&format!("p:{name}")).is_some()
    }

    pub(crate) fn unset_parameter_placeholder(&mut self, name: &str) {
        if !self.module_autoloads.is_empty() && !self.var_exists(name) {
            self.remove_autoload_placeholder(&format!("p:{name}"));
        }
    }

    pub(crate) fn autoload_parameter_names(&self) -> impl Iterator<Item = &str> {
        self.module_autoloads.values().flat_map(|entries| {
            entries.iter().filter_map(|(feature, reference)| {
                reference.as_ref()?;
                feature.strip_prefix("p:")
            })
        })
    }

    pub(crate) fn autoload_builtin_names(&self) -> impl Iterator<Item = &str> {
        self.module_autoloads.values().flat_map(|entries| {
            entries.iter().filter_map(|(feature, reference)| {
                reference.as_ref()?;
                feature.strip_prefix("b:")
            })
        })
    }
}

fn autoload_feature(arg: &str) -> Option<(&str, bool)> {
    let feature = arg.strip_prefix(['+', '-']).unwrap_or(arg);
    let (kind, name) = feature.split_once(':')?;
    if !matches!(kind, "b" | "f" | "p") {
        return None;
    }
    (!name.is_empty() && !name.contains('/')).then_some((feature, !arg.starts_with('-')))
}

fn system_parameter(index: usize) -> Option<(&'static str, ModuleParameter)> {
    match SYSTEM_FEATURES[index] {
        "p:errnos" => Some(("errnos", ModuleParameter::Errnos)),
        "p:sysparams" => Some(("sysparams", ModuleParameter::Sysparams)),
        _ => None,
    }
}

fn show_features(
    shell: &mut Shell,
    command: &str,
    module: &str,
    values: Vec<String>,
    options: &FeatureOptions,
) -> i32 {
    if let Some(name) = options.target {
        if let Err(e) = shell.assign_var(name, VarValue::Array(values), false) {
            err(&format!("zmodload: {e}\n"));
            return 1;
        }
    } else if options.commands {
        let features = values.join(" ");
        let separator = if features.is_empty() { "" } else { " " };
        out(&format!("{command} {module}{separator}{features}\n"));
    } else if !values.is_empty() {
        out(&format!("{}\n", values.join("\n")));
    }
    0
}

pub(crate) fn math_function_defined(shell: &Shell, name: &str) -> bool {
    if matches!(name, "atan2" | "round" | "pow" | "rand" | "srand") {
        return true;
    }
    if name == "systell" {
        return SYSTEM_FEATURES
            .iter()
            .position(|&feature| feature == "f:systell")
            .is_some_and(|index| FeatureModule::System.enabled(shell, index));
    }
    MATH_FEATURES
        .binary_search_by(|feature| feature[2..].cmp(name))
        .is_ok_and(|index| FeatureModule::Mathfunc.enabled(shell, index))
}

pub(crate) fn system_builtins(shell: &Shell) -> impl Iterator<Item = &'static str> + '_ {
    SYSTEM_FEATURES
        .iter()
        .enumerate()
        .filter_map(move |(index, feature)| {
            let name = feature.strip_prefix("b:")?;
            (shell.system_features & (1 << index) != 0).then_some(name)
        })
}
