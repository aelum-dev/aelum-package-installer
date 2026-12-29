//! Wire shapes shared with the `dev.aelum.Packages` session service.
//!
//! The service serializes these same JSON shapes; keeping a local copy keeps
//! the frontend repository standalone (no build-time dependency on the
//! desktop checkout) while every package operation still goes through the
//! service over D-Bus.

use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};

use crate::db::{LocalPackage, SyncPackage};

/// One privileged package operation the service can run.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "action", rename_all = "snake_case")]
pub enum TransactionRequest {
    Refresh,
    Install { packages: Vec<String> },
    InstallAsDeps { packages: Vec<String> },
    Remove { packages: Vec<String> },
    Upgrade,
    InstallFiles { paths: Vec<String> },
    InstallFilesAsDeps { paths: Vec<String> },
    UpdateMirrors { country: Option<String> },
    FirmwareUpdate,
    FixKeyring,
}

/// One event from a running service transaction.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "snake_case")]
pub enum TransactionEvent {
    Line { line: String },
    Step { step: String },
    Finished { code: i32 },
}

/// The complete pacman snapshot served by `GetPackageSnapshot`.
#[derive(Debug, Clone, Default, Serialize, Deserialize)]
pub struct PackageSnapshot {
    pub local: Vec<LocalPackage>,
    pub sync: Vec<SyncPackage>,
    pub db_fresh_nanos: Option<u64>,
    pub db_errors: Vec<String>,
}

/// The background update checker's preferences, as the service's
/// `GetUpdateSettings` / `SetUpdateSettings` methods carry them.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct UpdateSettings {
    pub enabled: bool,
    pub interval_hours: u32,
    pub time: String,
    /// Last completed automatic check (Unix seconds), read-only status from
    /// the service (older services omit it).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_check: Option<i64>,
    /// Next scheduled automatic check (Unix seconds), read-only status from
    /// the service (`None` while periodic checks are off or on older services).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub next_check: Option<i64>,
}

impl PackageSnapshot {
    pub fn db_fresh(&self) -> Option<SystemTime> {
        self.db_fresh_nanos
            .map(|nanos| UNIX_EPOCH + Duration::from_nanos(nanos))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transaction_json_matches_the_service_wire_shape() {
        let install = serde_json::to_string(&TransactionRequest::Install {
            packages: vec!["htop".into()],
        })
        .unwrap();
        assert_eq!(install, r#"{"action":"install","packages":["htop"]}"#);
        let mirrors =
            serde_json::to_string(&TransactionRequest::UpdateMirrors { country: None }).unwrap();
        assert_eq!(mirrors, r#"{"action":"update_mirrors","country":null}"#);
        let event: TransactionEvent =
            serde_json::from_str(r#"{"type":"line","line":"hello"}"#).unwrap();
        assert_eq!(
            event,
            TransactionEvent::Line {
                line: "hello".into()
            }
        );
        let finished: TransactionEvent =
            serde_json::from_str(r#"{"type":"finished","code":7}"#).unwrap();
        assert_eq!(finished, TransactionEvent::Finished { code: 7 });
    }

    #[test]
    fn update_settings_json_matches_the_service_shape() {
        let settings: UpdateSettings =
            serde_json::from_str(r#"{"enabled":false,"interval_hours":6,"time":"07:30"}"#).unwrap();
        assert_eq!(
            settings,
            UpdateSettings {
                enabled: false,
                interval_hours: 6,
                time: "07:30".into(),
                last_check: None,
                next_check: None,
            }
        );
        assert_eq!(
            serde_json::to_string(&settings).unwrap(),
            r#"{"enabled":false,"interval_hours":6,"time":"07:30"}"#
        );
        let with_status: UpdateSettings = serde_json::from_str(
            r#"{"enabled":true,"interval_hours":6,"time":"12:00","last_check":100,"next_check":200}"#,
        )
        .unwrap();
        assert_eq!(with_status.last_check, Some(100));
        assert_eq!(with_status.next_check, Some(200));
    }

    #[test]
    fn package_snapshot_json_decodes_the_service_shape() {
        let json = r#"{
            "local": [{
                "name": "hello",
                "base": "hello",
                "version": "1-1",
                "desc": "greeting",
                "reason": "Dependency",
                "depends": ["glibc"],
                "provides": []
            }],
            "sync": [{
                "name": "hello",
                "base": "hello",
                "version": "2-1",
                "desc": "greeting",
                "url": "https://example.invalid",
                "repository": "extra",
                "csize": 10,
                "isize": 20,
                "depends": ["glibc"],
                "provides": ["hi"]
            }],
            "db_fresh_nanos": 1000,
            "db_errors": []
        }"#;
        let snapshot: PackageSnapshot = serde_json::from_str(json).unwrap();
        assert_eq!(snapshot.local[0].name, "hello");
        assert_eq!(snapshot.local[0].reason, crate::db::Reason::Dependency);
        assert_eq!(snapshot.sync[0].repository, "extra");
        assert_eq!(snapshot.db_fresh_nanos, Some(1000));
    }
}
