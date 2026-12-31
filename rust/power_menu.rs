#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Operation {
    Suspend,
    Restart,
    ShutDown,
}

pub const ORDER: [Operation; 3] = [Operation::Suspend, Operation::Restart, Operation::ShutDown];
impl Operation {
    pub fn methods(self) -> (&'static str, &'static str) {
        match self {
            Self::Suspend => ("CanSuspend", "Suspend"),
            Self::Restart => ("CanReboot", "Reboot"),
            Self::ShutDown => ("CanPowerOff", "PowerOff"),
        }
    }
}

pub fn power_row(op: Operation) -> (&'static str, &'static str, &'static str) {
    match op {
        Operation::Suspend => (
            "Suspend",
            "Lock the screen and sleep",
            "weather-clear-night-symbolic",
        ),
        Operation::Restart => (
            "Restart",
            "Close applications and restart",
            "system-reboot-symbolic",
        ),
        Operation::ShutDown => (
            "Shut Down",
            "Close applications and power off",
            "system-shutdown-symbolic",
        ),
    }
}
