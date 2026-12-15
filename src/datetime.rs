//! Native feature registration for zsh/datetime.

use crate::module_parameter::ModuleParameter;
use crate::shell::{Shell, VarValue};

pub(crate) const MODULE: &str = "zsh/datetime";
pub(crate) const FEATURES: &[&str] = &[
    "b:strftime",
    "p:EPOCHSECONDS",
    "p:EPOCHREALTIME",
    "p:epochtime",
];

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ClockParameter {
    Seconds,
    Realtime,
    Time,
}

impl ClockParameter {
    pub(crate) fn value(self) -> VarValue {
        let (seconds, nanos) = now();
        match self {
            Self::Seconds => VarValue::Scalar(seconds.to_string()),
            Self::Realtime => {
                VarValue::Scalar(format!("{:.10}", seconds as f64 + f64::from(nanos) * 1e-9))
            }
            Self::Time => VarValue::Array(vec![seconds.to_string(), nanos.to_string()]),
        }
    }
}

pub(crate) fn now() -> (i64, u32) {
    let mut now = libc::timespec {
        tv_sec: 0,
        tv_nsec: 0,
    };
    unsafe { libc::clock_gettime(libc::CLOCK_REALTIME, &mut now) };
    (now.tv_sec as i64, now.tv_nsec as u32)
}

impl Shell {
    pub(crate) fn datetime_feature_enabled(&self, index: usize) -> bool {
        if index == 0 {
            self.datetime_strftime
        } else {
            self.global
                .get(&FEATURES[index][2..])
                .is_some_and(|v| matches!(v.module_parameter, Some(ModuleParameter::Clock(_))))
        }
    }

    pub(crate) fn set_datetime_feature(&mut self, index: usize, enabled: bool) -> i32 {
        if index == 0 {
            self.datetime_strftime = enabled;
            return 0;
        }
        let name = &FEATURES[index][2..];
        let clock = [
            ClockParameter::Seconds,
            ClockParameter::Realtime,
            ClockParameter::Time,
        ][index - 1];
        self.set_module_parameter(MODULE, name, ModuleParameter::Clock(clock), enabled)
    }
}
