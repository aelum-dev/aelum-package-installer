//! Package transactions: the frontend's bridge to the `aelum-packages`
//! service.
//!
//! This crate owns no privileged code at all: every install, removal,
//! refresh, upgrade, local-file install, mirror rewrite, firmware write and
//! keyring repair is a [`TransactionRequest`] sent over the session bus to
//! `dev.aelum.Packages`. The service runs its own `--privileged` mode under
//! `pkexec`/polkit and streams the output and final exit status back to us.

use std::io;
use std::thread;

use crate::client::PackagesClient;
use crate::protocol::{TransactionEvent as ServiceEvent, TransactionRequest};
use futures::channel::mpsc::UnboundedSender;

use crate::i18n;
use crate::progress;

#[derive(Clone, Debug)]
pub enum Txn {
    Refresh,
    Install(Vec<String>),
    /// The AUR plan's repository half — installed **as dependencies**, the
    /// marking makepkg's `-s` uses.
    InstallAsDeps(Vec<String>),
    Remove(Vec<String>),
    Upgrade,
    /// Local package files — an opened `.pkg.tar.zst`, or the requested
    /// package's own files.
    InstallFiles(Vec<std::path::PathBuf>),
    /// The built *dependencies'* archives — the same marking as
    /// `InstallAsDeps`. The requested package stays Explicit.
    InstallFilesAsDeps(Vec<std::path::PathBuf>),
    /// Rewrite the mirror list through the service's `update-mirrors` request.
    UpdateMirrors(Option<String>),
    /// Write firmware through the service's `firmware-update` request.
    FirmwareUpdate,
    /// Rebuild pacman's keyring through the service's `fix-keyring` request.
    FixKeyring,
}

impl Txn {
    /// The service request this transaction asks for.
    pub fn request(&self) -> TransactionRequest {
        match self {
            Txn::Refresh => TransactionRequest::Refresh,
            Txn::Install(packages) => TransactionRequest::Install {
                packages: packages.clone(),
            },
            Txn::InstallAsDeps(packages) => TransactionRequest::InstallAsDeps {
                packages: packages.clone(),
            },
            Txn::Remove(packages) => TransactionRequest::Remove {
                packages: packages.clone(),
            },
            Txn::Upgrade => TransactionRequest::Upgrade,
            Txn::InstallFiles(paths) => TransactionRequest::InstallFiles {
                paths: paths.iter().map(|p| p.display().to_string()).collect(),
            },
            Txn::InstallFilesAsDeps(paths) => TransactionRequest::InstallFilesAsDeps {
                paths: paths.iter().map(|p| p.display().to_string()).collect(),
            },
            Txn::UpdateMirrors(country) => TransactionRequest::UpdateMirrors {
                country: country.clone(),
            },
            Txn::FirmwareUpdate => TransactionRequest::FirmwareUpdate,
            Txn::FixKeyring => TransactionRequest::FixKeyring,
        }
    }

    /// The legacy helper-style argv shape, kept for diagnostics and tests.
    #[allow(dead_code)]
    pub fn argv(&self) -> Vec<String> {
        match self {
            Txn::Refresh => vec!["refresh".into()],
            Txn::Install(pkgs) => {
                let mut a = vec!["install".into()];
                a.extend(pkgs.iter().cloned());
                a
            }
            Txn::InstallAsDeps(pkgs) => {
                let mut a = vec!["install-asdeps".into()];
                a.extend(pkgs.iter().cloned());
                a
            }
            Txn::Remove(pkgs) => {
                let mut a = vec!["remove".into()];
                a.extend(pkgs.iter().cloned());
                a
            }
            Txn::Upgrade => vec!["upgrade".into()],
            Txn::InstallFiles(paths) | Txn::InstallFilesAsDeps(paths) => {
                let verb = match self {
                    Txn::InstallFilesAsDeps(_) => "file-asdeps",
                    _ => "file",
                };
                let mut a = vec![verb.into()];
                a.extend(paths.iter().map(|p| p.display().to_string()));
                a
            }
            Txn::UpdateMirrors(country) => {
                let mut a = vec!["update-mirrors".into()];
                a.extend(country.iter().cloned());
                a
            }
            Txn::FirmwareUpdate => vec!["firmware-update".into()],
            Txn::FixKeyring => vec!["fix-keyring".into()],
        }
    }

    /// One line shown in the log while it runs.
    pub fn summary(&self) -> String {
        match self {
            Txn::Refresh => i18n::t("txn.summaryRefresh"),
            Txn::Install(pkgs) | Txn::InstallAsDeps(pkgs) => {
                i18n::t_fmt("txn.summaryInstall", &[("names", &pkgs.join(", "))])
            }
            Txn::Remove(pkgs) => i18n::t_fmt("txn.summaryRemove", &[("names", &pkgs.join(", "))]),
            Txn::Upgrade => i18n::t("txn.summaryUpgrade"),
            Txn::InstallFiles(paths) | Txn::InstallFilesAsDeps(paths) => i18n::t_fmt(
                "txn.summaryFile",
                &[(
                    "file",
                    &paths
                        .iter()
                        .map(|p| {
                            p.file_name()
                                .unwrap_or_default()
                                .to_string_lossy()
                                .into_owned()
                        })
                        .collect::<Vec<_>>()
                        .join(", "),
                )],
            ),
            Txn::UpdateMirrors(_) => i18n::t("mirrors.title"),
            Txn::FirmwareUpdate => i18n::t("txn.summaryFirmware"),
            Txn::FixKeyring => i18n::t("txn.summaryKeyring"),
        }
    }

    /// Which progress bands this request runs through (`progress::Track`).
    pub fn verb(&self) -> crate::progress::Verb {
        match self {
            Txn::Refresh => crate::progress::Verb::Refresh,
            Txn::Install(_) | Txn::InstallAsDeps(_) => crate::progress::Verb::Install,
            Txn::Remove(_) => crate::progress::Verb::Remove,
            Txn::Upgrade => crate::progress::Verb::Upgrade,
            Txn::InstallFiles(_) | Txn::InstallFilesAsDeps(_) => crate::progress::Verb::File,
            Txn::FirmwareUpdate => crate::progress::Verb::Firmware,
            Txn::FixKeyring => crate::progress::Verb::Keyring,
            Txn::UpdateMirrors(_) => unreachable!(
                "update-mirrors runs under the mirrors dialog's spinner, never a progress bar"
            ),
        }
    }

    /// Whether this verb fetches the sync databases. Only those two leave the
    /// databases current, so only their success may mark a check as done.
    pub fn syncs_databases(&self) -> bool {
        matches!(self, Txn::Refresh | Txn::Upgrade)
    }
}

/// Progress of a running transaction, streamed to the UI.
#[derive(Clone, Debug)]
pub enum TxnEvent {
    Line(String),
    /// A named step of a multi-step job (the AUR flow) began.
    Step(progress::StepKind),
    /// Ok(()) on success; Err(code) for any other exit (127 refusal, 1
    /// dismissed prompt, pacman's own failure code).
    Finished(Result<(), i32>),
}

fn step_kind(name: &str) -> Option<progress::StepKind> {
    match name {
        "plan" => Some(progress::StepKind::Plan),
        "fetch_deps" => Some(progress::StepKind::FetchDeps),
        "build" => Some(progress::StepKind::Build),
        "install_built" => Some(progress::StepKind::InstallBuilt),
        "cleanup" => Some(progress::StepKind::Cleanup),
        _ => None,
    }
}

/// Run one service job on the calling thread, forwarding its events, and
/// return the job's exit status. Any failure to reach or talk to the service
/// is reported as a log line and a non-zero status so the dialog explains it.
fn execute(requests: &[TransactionRequest], tx: &UnboundedSender<TxnEvent>) -> Result<(), i32> {
    let client = match PackagesClient::from_env() {
        Ok(client) => client,
        Err(err) => {
            let _ = tx.unbounded_send(TxnEvent::Line(err));
            return Err(-1);
        }
    };
    let mut code = 0;
    let mut answered = false;
    let result = client.run_transactions(requests, |event| match event {
        ServiceEvent::Line { line } => {
            let _ = tx.unbounded_send(TxnEvent::Line(line));
        }
        ServiceEvent::Step { step } => {
            if let Some(kind) = step_kind(&step) {
                let _ = tx.unbounded_send(TxnEvent::Step(kind));
            }
        }
        ServiceEvent::Finished { code: finished } => {
            code = finished;
            answered = true;
        }
    });
    match result {
        Ok(()) if answered && code == 0 => Ok(()),
        Ok(()) if answered => Err(code),
        Ok(()) => Err(-1),
        Err(err) => {
            let _ = tx.unbounded_send(TxnEvent::Line(err));
            Err(-1)
        }
    }
}

/// Start the transaction. Output lines and the exit status arrive on `tx`;
/// the worker thread is left to stream and reap the service job.
#[allow(dead_code)]
pub fn run(txn: &Txn, tx: UnboundedSender<TxnEvent>) -> io::Result<()> {
    run_all(std::slice::from_ref(txn), tx)
}

/// Several transactions as one job: every step runs in order in the service
/// (stopping at the first failure), all output streams into the same channel,
/// and the exit status of the job is the failing step's.
pub fn run_all(steps: &[Txn], tx: UnboundedSender<TxnEvent>) -> io::Result<()> {
    let requests: Vec<TransactionRequest> = steps.iter().map(Txn::request).collect();
    thread::Builder::new()
        .name("aelum-package-installer-txn".into())
        .spawn(move || {
            let result = execute(&requests, &tx);
            let _ = tx.unbounded_send(TxnEvent::Finished(result));
        })
        .map(|_| ())
}

/// The same transaction, run to completion on the calling thread, with its
/// output on `tx` and its exit code as the return value.
pub fn run_wait(txn: &Txn, tx: &UnboundedSender<TxnEvent>) -> Result<(), i32> {
    execute(&[txn.request()], tx)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn transactions_map_to_the_service_requests() {
        assert_eq!(Txn::Refresh.request(), TransactionRequest::Refresh);
        assert_eq!(
            Txn::Install(vec!["htop".into()]).request(),
            TransactionRequest::Install {
                packages: vec!["htop".into()]
            }
        );
        assert_eq!(
            Txn::InstallAsDeps(vec!["cmake".into()]).request(),
            TransactionRequest::InstallAsDeps {
                packages: vec!["cmake".into()]
            }
        );
        assert_eq!(
            Txn::Remove(vec!["a".into(), "b".into()]).request(),
            TransactionRequest::Remove {
                packages: vec!["a".into(), "b".into()]
            }
        );
        assert_eq!(Txn::Upgrade.request(), TransactionRequest::Upgrade);
        assert_eq!(
            Txn::InstallFiles(vec!["/t/x.pkg.tar.zst".into()]).request(),
            TransactionRequest::InstallFiles {
                paths: vec!["/t/x.pkg.tar.zst".into()]
            }
        );
        assert_eq!(
            Txn::InstallFilesAsDeps(vec!["/t/d.pkg.tar.zst".into()]).request(),
            TransactionRequest::InstallFilesAsDeps {
                paths: vec!["/t/d.pkg.tar.zst".into()]
            }
        );
        assert_eq!(
            Txn::UpdateMirrors(Some("ua".into())).request(),
            TransactionRequest::UpdateMirrors {
                country: Some("ua".into())
            }
        );
        assert_eq!(
            Txn::UpdateMirrors(None).request(),
            TransactionRequest::UpdateMirrors { country: None }
        );
        assert_eq!(
            Txn::FirmwareUpdate.request(),
            TransactionRequest::FirmwareUpdate
        );
        assert_eq!(Txn::FixKeyring.request(), TransactionRequest::FixKeyring);
    }

    #[test]
    fn only_the_verbs_that_fetch_databases_mark_them_current() {
        for txn in [Txn::Refresh, Txn::Upgrade] {
            assert!(txn.syncs_databases(), "{txn:?} fetches the databases");
        }
        for txn in [
            Txn::Install(vec!["htop".into()]),
            Txn::InstallAsDeps(vec!["cmake".into()]),
            Txn::Remove(vec!["htop".into()]),
            Txn::InstallFiles(vec!["/t/x.pkg.tar.zst".into()]),
            Txn::InstallFilesAsDeps(vec!["/t/x.pkg.tar.zst".into()]),
            Txn::UpdateMirrors(Some("ua".into())),
            Txn::UpdateMirrors(None),
            Txn::FirmwareUpdate,
            Txn::FixKeyring,
        ] {
            assert!(!txn.syncs_databases(), "{txn:?} only reads the databases");
        }
    }

    #[test]
    fn argv_matches_the_service_verbs() {
        assert_eq!(Txn::Refresh.argv(), ["refresh"]);
        assert_eq!(
            Txn::Install(vec!["htop".into()]).argv(),
            ["install", "htop"]
        );
        assert_eq!(
            Txn::InstallAsDeps(vec!["cmake".into()]).argv(),
            ["install-asdeps", "cmake"]
        );
        assert_eq!(
            Txn::Remove(vec!["a".into(), "b".into()]).argv(),
            ["remove", "a", "b"]
        );
        assert_eq!(Txn::Upgrade.argv(), ["upgrade"]);
        assert_eq!(
            Txn::InstallFiles(vec!["/home/u/x.pkg.tar.zst".into()]).argv(),
            ["file", "/home/u/x.pkg.tar.zst"]
        );
        assert_eq!(
            Txn::InstallFiles(vec!["/t/a.pkg.tar.zst".into(), "/t/b.pkg.tar.zst".into()]).argv(),
            ["file", "/t/a.pkg.tar.zst", "/t/b.pkg.tar.zst"]
        );
        assert_eq!(
            Txn::InstallFilesAsDeps(vec!["/t/helper.pkg.tar.zst".into()]).argv(),
            ["file-asdeps", "/t/helper.pkg.tar.zst"]
        );
        assert_eq!(
            Txn::UpdateMirrors(Some("ua".into())).argv(),
            ["update-mirrors", "ua"]
        );
        assert_eq!(Txn::UpdateMirrors(None).argv(), ["update-mirrors"]);
        assert_eq!(Txn::FirmwareUpdate.argv(), ["firmware-update"]);
        assert_eq!(Txn::FixKeyring.argv(), ["fix-keyring"]);
    }
}
