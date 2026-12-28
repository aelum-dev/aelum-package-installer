//! The Settings page's pure model: the update schedule bounds, the 24-hour
//! clock time, and conversions to and from the service's wire shape. **No
//! GTK, no D-Bus** — the page builds controls from what this module answers.

use crate::protocol::UpdateSettings;

/// Shortest configurable interval, matching `aelum-config::packages`.
pub const MIN_INTERVAL_HOURS: u32 = 1;
/// Longest configurable interval (thirty days), matching `aelum-config`.
pub const MAX_INTERVAL_HOURS: u32 = 24 * 30;
/// The default interval: once a day.
pub const DEFAULT_INTERVAL_HOURS: u32 = 24;
/// The default local check time: noon.
pub const DEFAULT_HOUR: u8 = 12;
pub const DEFAULT_MINUTE: u8 = 0;

/// A local wall-clock time of day on the 24-hour clock.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CheckTime {
    pub hour: u8,
    pub minute: u8,
}

impl Default for CheckTime {
    fn default() -> Self {
        Self {
            hour: DEFAULT_HOUR,
            minute: DEFAULT_MINUTE,
        }
    }
}

impl CheckTime {
    /// Parse `HH:MM` on the 24-hour clock; anything else is rejected.
    pub fn parse(value: &str) -> Option<Self> {
        let value = value.trim();
        let (hour, minute) = value.split_once(':')?;
        if minute.contains(':') {
            return None;
        }
        let hour: u8 = hour.trim().parse().ok()?;
        let minute: u8 = minute.trim().parse().ok()?;
        (hour < 24 && minute < 60).then_some(Self { hour, minute })
    }

    pub fn format(self) -> String {
        format!("{:02}:{:02}", self.hour, self.minute)
    }
}

/// Clamp an hour count into the range `aelum-config::packages` accepts.
pub fn clamp_interval(hours: u32) -> u32 {
    hours.clamp(MIN_INTERVAL_HOURS, MAX_INTERVAL_HOURS)
}

/// The editable update-check preferences the page shows.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Preferences {
    pub enabled: bool,
    pub interval_hours: u32,
    pub time: CheckTime,
}

impl Default for Preferences {
    fn default() -> Self {
        Self {
            enabled: true,
            interval_hours: DEFAULT_INTERVAL_HOURS,
            time: CheckTime::default(),
        }
    }
}

impl Preferences {
    /// Read the service's answer defensively: an out-of-range interval or
    /// unreadable time falls back to the same defaults the service itself
    /// uses rather than putting a broken control on screen.
    pub fn from_wire(wire: UpdateSettings) -> Self {
        Self {
            enabled: wire.enabled,
            interval_hours: clamp_interval(wire.interval_hours),
            time: CheckTime::parse(&wire.time).unwrap_or_default(),
        }
    }

    pub fn to_wire(self) -> UpdateSettings {
        UpdateSettings {
            enabled: self.enabled,
            interval_hours: clamp_interval(self.interval_hours),
            time: self.time.format(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_is_daily_at_noon() {
        let prefs = Preferences::default();
        assert!(prefs.enabled);
        assert_eq!(prefs.interval_hours, 24);
        assert_eq!(
            prefs.time,
            CheckTime {
                hour: 12,
                minute: 0
            }
        );
    }

    #[test]
    fn clock_times_parse_and_format_on_the_24_hour_clock() {
        assert_eq!(
            CheckTime::parse("07:30"),
            Some(CheckTime {
                hour: 7,
                minute: 30
            })
        );
        assert_eq!(CheckTime::parse("23:59").unwrap().format(), "23:59");
        for bad in ["24:00", "12:60", "noon", "12:00:00", "12", ""] {
            assert_eq!(CheckTime::parse(bad), None, "{bad}");
        }
    }

    #[test]
    fn wire_roundtrip_clamps_interval_and_falls_back_on_bad_time() {
        let wire = UpdateSettings {
            enabled: false,
            interval_hours: 6,
            time: "07:30".into(),
        };
        let prefs = Preferences::from_wire(wire.clone());
        assert_eq!(
            prefs,
            Preferences {
                enabled: false,
                interval_hours: 6,
                time: CheckTime {
                    hour: 7,
                    minute: 30
                },
            }
        );
        assert_eq!(prefs.to_wire(), wire);

        let broken = Preferences::from_wire(UpdateSettings {
            enabled: true,
            interval_hours: 999,
            time: "not a time".into(),
        });
        assert_eq!(broken.interval_hours, MAX_INTERVAL_HOURS);
        assert_eq!(broken.time, CheckTime::default());
        assert_eq!(
            Preferences::from_wire(UpdateSettings {
                enabled: true,
                interval_hours: 0,
                time: "12:00".into(),
            })
            .interval_hours,
            MIN_INTERVAL_HOURS
        );
    }
}
