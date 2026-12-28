//! Packages — a package manager for the Aelum desktop.
//!
//! Six pages over one in-memory model: the explicitly-installed packages
//! (with a real uninstall), everything the configured sync repositories and
//! the distro's own `[aelum]` repository carry (searched, installed), the AUR
//! (searched when asked, built on this machine), device firmware (checked
//! through fwupd when asked, written when confirmed), and the pending
//! updates. At
//! startup the model is read and, unless the databases were last checked
//! minutes ago ([`cache`]), a database refresh checks for updates — quiet on
//! success, a log dialog on failure. A `.pkg.tar.zst` double-clicked in a
//! file manager arrives as the install confirmation popup alone, no manager;
//! dropped on the manager's window it lands over it — both end in the same
//! transaction flow. This is the GTK frontend only: the package state comes
//! from the `aelum-packages` session service over D-Bus ([`client`]), and
//! every privileged operation streams through that service ([`txn`]).
//!
//! The model is loaded from the service's package snapshot on a worker
//! thread ([`model`]). The only subprocesses left in this process are the
//! AUR's half of an install — the RPC, the PKGBUILD download, and makepkg —
//! which run as the user ([`remote`], [`aur`]).

mod aur;
mod cache;
mod client;
mod countries;
mod db;
mod fwupd;
mod i18n;
mod model;
mod progress;
mod protocol;
mod remote;
mod txn;
mod ui;
mod vercmp;

use std::rc::Rc;

use ui::Ui;

use gtk::gio::prelude::{ActionMapExtManual as _, ApplicationCommandLineExt as _};
use gtk::prelude::*;
use libadwaita as adw;

pub(crate) const APP_ID: &str = "aelum.packageinstaller.Packages";

/// Arguments that reach a fresh or already-running instance.
#[derive(Debug, Default, PartialEq, Eq)]
struct CommandArgs {
    /// Page id to open (`--open updates`, `--open=updates`, `--updates`).
    page: Option<String>,
    /// Files handed to the app (the custom MIME type's open flow).
    files: Vec<String>,
}

/// Parse the command line: `--open PAGE` (or `--updates` alias) selects a
/// page; every other non-option argument is a file to open.
fn parse_command_args(args: &[String]) -> CommandArgs {
    let mut parsed = CommandArgs::default();
    let mut options = true;
    let mut iter = args.iter().skip(1);
    while let Some(arg) = iter.next() {
        if options {
            match arg.as_str() {
                "--" => {
                    options = false;
                    continue;
                }
                "--updates" => {
                    parsed.page = Some("updates".to_owned());
                    continue;
                }
                "--open" => {
                    if let Some(page) = iter.next() {
                        let page = page.trim().to_ascii_lowercase();
                        if !page.is_empty() {
                            parsed.page = Some(page);
                        }
                    }
                    continue;
                }
                _ => {}
            }
            if let Some(page) = arg.strip_prefix("--open=") {
                let page = page.trim().to_ascii_lowercase();
                if !page.is_empty() {
                    parsed.page = Some(page);
                }
                continue;
            }
            if arg.starts_with('-') {
                continue;
            }
        }
        parsed.files.push(arg.clone());
    }
    parsed
}

/// Present the manager, or forward a page change to the open one.
fn show_manager(app: &adw::Application, ui: &Ui, page: Option<&str>) {
    if let Some(window) = ui.window.borrow().as_ref() {
        window.present();
        if let Some(page) = page {
            ui.show_page(page);
        }
        return;
    }
    ui::window::build(app, ui, page);
    // Arming the startup check while the first model load is on its way
    // is what lets that read decide whether a check is owed at all.
    ui.load_model();
    ui.auto_check();
}

fn main() -> gtk::glib::ExitCode {
    // Locale + catalogs, before any string is built.
    i18n::init();

    let app = adw::Application::new(
        Some(APP_ID),
        gtk::gio::ApplicationFlags::HANDLES_OPEN | gtk::gio::ApplicationFlags::HANDLES_COMMAND_LINE,
    );
    let ui = Rc::new(ui::Ui::new());
    // The popup flow keeps the application handle: its dialogs are windows
    // the application does not know about, and it holds the process up
    // while they are shown (`Ui::present_dialog`).
    *ui.app.borrow_mut() = Some(app.clone());

    // The "⋯" menu's owners (window.rs). Application actions, not window
    // actions: the manager's window is one-shot, and the acts — the mirror
    // update, the keyring repair, About, and leaving — outlive any single
    // window. The application handle arrives as the callback's own argument,
    // so no closure has to keep one.
    app.add_action_entries([
        {
            let ui = Rc::clone(&ui);
            gtk::gio::ActionEntry::builder("update-mirrors")
                .activate(move |_app: &adw::Application, _action, _parameter| {
                    ui.update_mirrors();
                })
                .build()
        },
        {
            let ui = Rc::clone(&ui);
            gtk::gio::ActionEntry::builder("fix-keyring")
                .activate(move |_app: &adw::Application, _action, _parameter| {
                    ui.fix_keyring();
                })
                .build()
        },
        {
            let ui = Rc::clone(&ui);
            gtk::gio::ActionEntry::builder("about")
                .activate(move |_app: &adw::Application, _action, _parameter| {
                    ui.show_about();
                })
                .build()
        },
        gtk::gio::ActionEntry::builder("quit")
            .activate(move |app: &adw::Application, _action, _parameter| app.quit())
            .build(),
    ]);

    app.connect_activate({
        let ui = Rc::clone(&ui);
        move |app| {
            show_manager(app, &ui, None);
        }
    });

    // A second launch (the tray icon's Open / the desktop entry) reaches the
    // running instance here: `--open updates` switches its page instead of
    // leaving the new process with a window that is not shown.
    app.connect_command_line({
        let ui = Rc::clone(&ui);
        move |app, cmdline| {
            let args: Vec<String> = cmdline
                .arguments()
                .iter()
                .map(|arg| arg.to_string_lossy().into_owned())
                .collect();
            let parsed = parse_command_args(&args);
            let files: Vec<gtk::gio::File> = parsed
                .files
                .iter()
                .map(|arg| cmdline.create_file_for_arg(arg))
                .collect();
            if parsed.page.is_some() || files.is_empty() {
                show_manager(app, &ui, parsed.page.as_deref());
                if !files.is_empty() {
                    ui.open_files(&files);
                }
            } else {
                // File-manager double-click with no page request: keep the
                // popup flow when no manager window is open.
                match ui.window.borrow().clone() {
                    Some(window) => {
                        window.present();
                        ui.open_files(&files);
                    }
                    None => ui.open_files_popup(files),
                }
            }
            gtk::glib::ExitCode::SUCCESS
        }
    });

    // A file manager hands us the opened files here. With the manager
    // open, its window comes forward and the first file gets the dialog
    // over it. With none — the double-click the custom MIME routes here —
    // the confirmation runs as a popup of its own and the manager is
    // never built: no pages to fill, no databases to read, no check to
    // ask authorization for.
    app.connect_open({
        let ui = Rc::clone(&ui);
        move |_app, files, _hint| match ui.window.borrow().clone() {
            Some(window) => {
                window.present();
                ui.open_files(files);
            }
            None => ui.open_files_popup(files.to_vec()),
        }
    });

    app.run()
}

#[cfg(test)]
mod tests {
    use super::parse_command_args;

    fn args(words: &[&str]) -> Vec<String> {
        words.iter().map(|word| (*word).to_owned()).collect()
    }

    #[test]
    fn open_page_parses_update_page_spellings() {
        assert_eq!(
            parse_command_args(&args(&["aelum-package-installer", "--open", "Updates"])).page,
            Some("updates".to_owned())
        );
        assert_eq!(
            parse_command_args(&args(&["aelum-package-installer", "--open=updates"])).page,
            Some("updates".to_owned())
        );
        assert_eq!(
            parse_command_args(&args(&["aelum-package-installer", "--updates"])).page,
            Some("updates".to_owned())
        );
        assert_eq!(
            parse_command_args(&args(&["aelum-package-installer"])).page,
            None
        );
    }

    #[test]
    fn file_arguments_survive_page_flags() {
        let parsed = parse_command_args(&args(&[
            "aelum-package-installer",
            "--open",
            "updates",
            "/tmp/foo.pkg.tar.zst",
        ]));
        assert_eq!(parsed.page.as_deref(), Some("updates"));
        assert_eq!(parsed.files, ["/tmp/foo.pkg.tar.zst"]);
        assert_eq!(
            parse_command_args(&args(&["aelum-package-installer", "/tmp/a.pkg.tar.zst"])).files,
            ["/tmp/a.pkg.tar.zst"]
        );
    }
}
