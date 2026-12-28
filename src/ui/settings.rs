//! The Settings page: the background update checker's schedule and the
//! signing-key repair. The package service owns both the config file and the
//! running checker, so every edit goes over D-Bus and applies immediately.

use std::cell::Cell;
use std::rc::Rc;

use futures::StreamExt;
use gtk::glib;
use gtk::prelude::*;
use libadwaita as adw;
use libadwaita::prelude::*;

use super::app::Ui;
use crate::client::PackagesClient;
use crate::i18n;
use crate::settings::{self, CheckTime, Preferences};
use crate::txn::Txn;

#[derive(Clone)]
pub struct Page {
    enabled: adw::SwitchRow,
    interval: adw::SpinRow,
    hour: gtk::SpinButton,
    minute: gtk::SpinButton,
    /// Controls stay insensitive until the service's saved values arrive, so
    /// no edit can overwrite the config with built-in defaults first.
    loaded: Rc<Cell<bool>>,
    /// Loading the saved values fires the same change signals as a user edit;
    /// this guard keeps those from saving.
    applying: Rc<Cell<bool>>,
}

pub fn build(ui: &Ui) -> (Page, adw::PreferencesPage) {
    let root = adw::PreferencesPage::new();

    let updates_group = adw::PreferencesGroup::builder()
        .title(i18n::t("settings.updates"))
        .description(i18n::t("settings.updatesBody"))
        .build();
    let enabled = adw::SwitchRow::builder()
        .title(i18n::t("settings.enabled"))
        .subtitle(i18n::t("settings.enabledBody"))
        .build();
    let interval = adw::SpinRow::with_range(
        f64::from(settings::MIN_INTERVAL_HOURS),
        f64::from(settings::MAX_INTERVAL_HOURS),
        1.0,
    );
    interval.set_digits(0);
    interval.set_numeric(true);
    interval.set_title(&i18n::t("settings.interval"));
    interval.set_subtitle(&i18n::t("settings.intervalBody"));
    interval.set_value(f64::from(settings::DEFAULT_INTERVAL_HOURS));

    let time_row = adw::ActionRow::builder()
        .title(i18n::t("settings.time"))
        .subtitle(i18n::t("settings.timeBody"))
        .build();
    let hour = gtk::SpinButton::with_range(0.0, 23.0, 1.0);
    hour.set_digits(0);
    hour.set_numeric(true);
    hour.set_wrap(true);
    hour.set_width_chars(2);
    hour.set_valign(gtk::Align::Center);
    hour.set_value(f64::from(settings::DEFAULT_HOUR));
    let minute = gtk::SpinButton::with_range(0.0, 59.0, 1.0);
    minute.set_digits(0);
    minute.set_numeric(true);
    minute.set_wrap(true);
    minute.set_width_chars(2);
    minute.set_valign(gtk::Align::Center);
    minute.set_value(f64::from(settings::DEFAULT_MINUTE));
    // Display both parts as a 24-hour clock (`07:30`), not GTK's scalar
    // decimal format (`7.00`).
    for spin in [&hour, &minute] {
        spin.connect_output(|spin| {
            spin.set_text(&format!("{:02}", spin.value_as_int()));
            glib::Propagation::Stop
        });
    }
    let colon = gtk::Label::new(Some(":"));
    colon.set_valign(gtk::Align::Center);
    let clock = gtk::Box::new(gtk::Orientation::Horizontal, 4);
    clock.set_valign(gtk::Align::Center);
    clock.append(&hour);
    clock.append(&colon);
    clock.append(&minute);
    time_row.add_suffix(&clock);

    updates_group.add(&enabled);
    updates_group.add(&interval);
    updates_group.add(&time_row);
    root.add(&updates_group);

    let maintenance_group = adw::PreferencesGroup::builder()
        .title(i18n::t("settings.maintenance"))
        .build();

    let check_row = adw::ActionRow::builder()
        .title(i18n::t("settings.checkUpdates"))
        .subtitle(i18n::t("settings.checkUpdatesBody"))
        .build();
    let check = gtk::Button::builder()
        .label(i18n::t("action.check"))
        .valign(gtk::Align::Center)
        .build();
    {
        let ui = ui.clone();
        check.connect_clicked(move |_| ui.start_txn(Txn::Refresh));
    }
    check_row.add_suffix(&check);
    maintenance_group.add(&check_row);

    let mirrors_row = adw::ActionRow::builder()
        .title(i18n::t("mirrors.title"))
        .subtitle(i18n::t("mirrors.body"))
        .build();
    let mirrors = gtk::Button::builder()
        .label(i18n::t("action.update"))
        .valign(gtk::Align::Center)
        .build();
    {
        let ui = ui.clone();
        mirrors.connect_clicked(move |_| ui.update_mirrors());
    }
    mirrors_row.add_suffix(&mirrors);
    maintenance_group.add(&mirrors_row);

    let keys_row = adw::ActionRow::builder()
        .title(i18n::t("keyring.menu"))
        .subtitle(i18n::t("keyring.body"))
        .build();
    keys_row.set_subtitle_lines(5);
    let repair = gtk::Button::builder()
        .label(i18n::t("action.repair"))
        .valign(gtk::Align::Center)
        .build();
    {
        let ui = ui.clone();
        repair.connect_clicked(move |_| ui.fix_keyring());
    }
    keys_row.add_suffix(&repair);
    maintenance_group.add(&keys_row);
    root.add(&maintenance_group);

    let page = Page {
        enabled: enabled.clone(),
        interval: interval.clone(),
        hour: hour.clone(),
        minute: minute.clone(),
        loaded: Rc::new(Cell::new(false)),
        applying: Rc::new(Cell::new(false)),
    };
    page.set_sensitive(false);

    {
        let page = page.clone();
        let ui = ui.clone();
        enabled.connect_active_notify(move |_| page.changed(&ui));
    }
    {
        let page = page.clone();
        let ui = ui.clone();
        interval.connect_value_notify(move |_| page.changed(&ui));
    }
    {
        let page = page.clone();
        let ui = ui.clone();
        hour.connect_value_changed(move |_| page.changed(&ui));
    }
    {
        let page = page.clone();
        let ui = ui.clone();
        minute.connect_value_changed(move |_| page.changed(&ui));
    }

    page.load(ui);
    (page, root)
}

impl Page {
    fn set_sensitive(&self, sensitive: bool) {
        self.enabled.set_sensitive(sensitive);
        self.interval.set_sensitive(sensitive);
        self.hour.set_sensitive(sensitive);
        self.minute.set_sensitive(sensitive);
    }

    fn preferences(&self) -> Preferences {
        let hour = u8::try_from(self.hour.value_as_int().clamp(0, 23)).unwrap_or(0);
        let minute = u8::try_from(self.minute.value_as_int().clamp(0, 59)).unwrap_or(0);
        let hours = self.interval.value().round();
        let interval = if hours.is_finite() && hours >= 1.0 {
            hours as u32
        } else {
            settings::DEFAULT_INTERVAL_HOURS
        };
        Preferences {
            enabled: self.enabled.is_active(),
            interval_hours: settings::clamp_interval(interval),
            time: CheckTime { hour, minute },
        }
    }

    fn apply(&self, prefs: Preferences) {
        self.applying.set(true);
        self.enabled.set_active(prefs.enabled);
        self.interval.set_value(f64::from(prefs.interval_hours));
        self.hour.set_value(f64::from(prefs.time.hour));
        self.minute.set_value(f64::from(prefs.time.minute));
        self.applying.set(false);
        self.set_sensitive(true);
        self.loaded.set(true);
    }

    /// Read the saved values on a worker so opening the manager never blocks
    /// on the D-Bus round trip; only the newest load (there is one) applies.
    fn load(&self, ui: &Ui) {
        let (tx, mut rx) = futures::channel::mpsc::unbounded();
        std::thread::spawn(move || {
            let result = PackagesClient::from_env().and_then(|client| client.update_settings());
            let _ = tx.unbounded_send(result);
        });
        let page = self.clone();
        let ui = ui.clone();
        glib::MainContext::default().spawn_local(async move {
            let Some(result) = rx.next().await else {
                return;
            };
            match result {
                Ok(wire) => page.apply(Preferences::from_wire(wire)),
                Err(err) => {
                    ui.toast(&i18n::t_fmt("toast.settingsLoad", &[("error", &err)]));
                }
            }
        });
    }

    fn changed(&self, ui: &Ui) {
        if !self.loaded.get() || self.applying.get() {
            return;
        }
        let prefs = self.preferences();
        if let Err(err) = PackagesClient::from_env()
            .and_then(|client| client.set_update_settings(&prefs.to_wire()))
        {
            ui.toast(&i18n::t_fmt("toast.settingsSave", &[("error", &err)]));
        }
    }
}
