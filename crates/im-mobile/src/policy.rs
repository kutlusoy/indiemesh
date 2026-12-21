#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Transport {
    Unknown,
    Wifi,
    Ethernet,
    Cellular,
    Other,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct Observation {
    pub battery_percent: Option<u8>,
    pub charging: bool,
    pub thermal: Option<u8>,
    pub transport: Transport,
    pub metered: bool,
    pub roaming: bool,
    pub foreground: bool,
    pub power_save: bool,
    pub data_saver: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(i32)]
pub enum Reason {
    Ready = 0,
    AwaitingObservation = 1,
    StaleObservation = 2,
    BatteryUnknown = 3,
    BatteryLow = 4,
    ThermalHigh = 5,
    NetworkUnavailable = 6,
    NetworkDisallowed = 7,
    Metered = 8,
    Roaming = 9,
    Background = 10,
    PowerSave = 11,
    DataSaver = 12,
    ThermalUnavailable = 13,
    PayloadBudget = 14,
    Pacing = 15,
}

impl Reason {
    pub fn allows_direct_transfer(self) -> bool {
        matches!(self, Self::Ready | Self::ThermalUnavailable)
    }
}

/// Conservative initial policy for manual, foreground transfers.
pub struct PolicyEngine {
    battery_blocked: bool,
    thermal_blocked: bool,
}

impl Default for PolicyEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl PolicyEngine {
    pub const fn new() -> Self {
        Self {
            battery_blocked: false,
            thermal_blocked: false,
        }
    }

    pub fn evaluate(&mut self, device: Observation) -> Reason {
        let battery = device.battery_percent.filter(|value| *value <= 100);
        if let Some(percent) = battery {
            let recovery = if device.charging { 20 } else { 25 };
            if percent <= 15 {
                self.battery_blocked = true;
            } else if percent >= recovery {
                self.battery_blocked = false;
            }
        }
        let thermal = device.thermal.filter(|value| *value <= 6);
        if let Some(level) = thermal {
            if level >= 3 {
                self.thermal_blocked = true;
            } else if level <= 1 {
                self.thermal_blocked = false;
            }
        }
        if battery.is_none() {
            return Reason::BatteryUnknown;
        }
        if self.battery_blocked {
            return Reason::BatteryLow;
        }
        if self.thermal_blocked {
            return Reason::ThermalHigh;
        }
        if !device.foreground {
            return Reason::Background;
        }
        if device.power_save {
            return Reason::PowerSave;
        }
        if device.data_saver {
            return Reason::DataSaver;
        }
        if device.transport == Transport::Unknown {
            return Reason::NetworkUnavailable;
        }
        if device.roaming {
            return Reason::Roaming;
        }
        if !matches!(device.transport, Transport::Wifi | Transport::Ethernet) {
            return Reason::NetworkDisallowed;
        }
        if device.metered {
            return Reason::Metered;
        }
        if thermal.is_none() {
            return Reason::ThermalUnavailable;
        }
        Reason::Ready
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn healthy() -> Observation {
        Observation {
            battery_percent: Some(80),
            charging: false,
            thermal: Some(0),
            transport: Transport::Wifi,
            metered: false,
            roaming: false,
            foreground: true,
            power_save: false,
            data_saver: false,
        }
    }

    #[test]
    fn battery_hysteresis_respects_charging_recovery_threshold() {
        let mut engine = PolicyEngine::new();
        let mut device = healthy();
        device.battery_percent = Some(15);
        assert_eq!(engine.evaluate(device), Reason::BatteryLow);
        device.battery_percent = Some(20);
        assert_eq!(engine.evaluate(device), Reason::BatteryLow);
        device.charging = true;
        assert_eq!(engine.evaluate(device), Reason::Ready);
        device.battery_percent = Some(14);
        assert_eq!(engine.evaluate(device), Reason::BatteryLow);
        device.charging = false;
        device.battery_percent = Some(24);
        assert_eq!(engine.evaluate(device), Reason::BatteryLow);
        device.battery_percent = Some(25);
        assert_eq!(engine.evaluate(device), Reason::Ready);
    }

    #[test]
    fn thermal_latch_survives_unknown_readings() {
        let mut engine = PolicyEngine::new();
        let mut device = healthy();
        device.thermal = Some(3);
        assert_eq!(engine.evaluate(device), Reason::ThermalHigh);
        device.thermal = None;
        assert_eq!(engine.evaluate(device), Reason::ThermalHigh);
        device.thermal = Some(2);
        assert_eq!(engine.evaluate(device), Reason::ThermalHigh);
        device.thermal = Some(1);
        assert_eq!(engine.evaluate(device), Reason::Ready);
        device.thermal = None;
        assert_eq!(engine.evaluate(device), Reason::ThermalUnavailable);
        assert!(Reason::ThermalUnavailable.allows_direct_transfer());
    }

    #[test]
    fn rejects_disallowed_networks_and_resource_modes() {
        for (device, reason) in [
            (
                Observation {
                    battery_percent: None,
                    ..healthy()
                },
                Reason::BatteryUnknown,
            ),
            (
                Observation {
                    transport: Transport::Unknown,
                    ..healthy()
                },
                Reason::NetworkUnavailable,
            ),
            (
                Observation {
                    transport: Transport::Cellular,
                    ..healthy()
                },
                Reason::NetworkDisallowed,
            ),
            (
                Observation {
                    roaming: true,
                    ..healthy()
                },
                Reason::Roaming,
            ),
            (
                Observation {
                    metered: true,
                    ..healthy()
                },
                Reason::Metered,
            ),
            (
                Observation {
                    foreground: false,
                    ..healthy()
                },
                Reason::Background,
            ),
            (
                Observation {
                    power_save: true,
                    ..healthy()
                },
                Reason::PowerSave,
            ),
            (
                Observation {
                    data_saver: true,
                    ..healthy()
                },
                Reason::DataSaver,
            ),
        ] {
            assert_eq!(PolicyEngine::new().evaluate(device), reason);
            assert!(!reason.allows_direct_transfer());
        }
    }
}
