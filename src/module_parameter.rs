//! Read-only variables owned by native modules.

use crate::datetime::ClockParameter;
use crate::shell::{Shell, Var, VarValue};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ModuleParameter {
    Clock(ClockParameter),
    Errnos,
    Sysparams,
}

impl ModuleParameter {
    pub(crate) fn type_name(self, exported: bool) -> String {
        let kind = match self {
            Self::Clock(ClockParameter::Seconds) => "integer",
            Self::Clock(ClockParameter::Realtime) => "float",
            Self::Clock(ClockParameter::Time) | Self::Errnos => "array",
            Self::Sysparams => "association",
        };
        let export = if exported { "-export" } else { "" };
        format!("{kind}-readonly{export}-hide-hideval-special")
    }

    pub(crate) fn type_flag(self) -> char {
        match self {
            Self::Clock(ClockParameter::Seconds) => 'i',
            Self::Clock(ClockParameter::Realtime) => 'F',
            Self::Clock(ClockParameter::Time) | Self::Errnos => 'a',
            Self::Sysparams => 'A',
        }
    }
}

impl Shell {
    pub(crate) fn set_module_parameter(
        &mut self,
        module: &str,
        name: &str,
        parameter: ModuleParameter,
        enabled: bool,
    ) -> i32 {
        let registered = self
            .global
            .get(name)
            .is_some_and(|var| var.module_parameter == Some(parameter));
        if registered == enabled {
            return 0;
        }
        if !enabled {
            self.global.remove(name);
            self.env_cache = None;
            return 0;
        }
        if self.var_exists(name) {
            crate::builtins::err(&format!(
                "{module}: can't add parameter {name}: parameter already exists\n"
            ));
            return 2;
        }
        let value = match parameter {
            ModuleParameter::Clock(ClockParameter::Time) => VarValue::Array(Vec::new()),
            ModuleParameter::Clock(_) => VarValue::Scalar(String::new()),
            ModuleParameter::Errnos => crate::system::errnos(),
            ModuleParameter::Sysparams => VarValue::Assoc(Vec::new()),
        };
        self.global.insert(
            name.to_owned(),
            Var {
                value,
                module_parameter: Some(parameter),
                integer: parameter == ModuleParameter::Clock(ClockParameter::Seconds),
                readonly: true,
                ..Var::default()
            },
        );
        0
    }
}
