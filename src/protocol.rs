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
        let mirrors = serde_json::to_string(&TransactionRequest::UpdateMirrors {
            country: None,
        })
        .unwrap();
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
