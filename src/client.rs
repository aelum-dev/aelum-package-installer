//! Synchronous D-Bus client for the `dev.aelum.Packages` session service.

use std::future::Future;

use zbus::proxy::CacheProperties;
use zbus::Connection;

use crate::protocol::{PackageSnapshot, TransactionEvent, TransactionRequest, UpdateSettings};

/// A thin synchronous handle over the package service.
#[derive(Clone)]
pub struct PackagesClient {
    /// `None` talks to the session bus; tests point at a private bus.
    address: Option<String>,
}

impl std::fmt::Debug for PackagesClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("PackagesClient")
            .field("address", &self.address)
            .finish_non_exhaustive()
    }
}

impl PackagesClient {
    pub fn new() -> Result<Self, String> {
        Ok(Self { address: None })
    }

    /// Connect to a specific D-Bus address instead of the session bus.
    pub fn with_address(address: impl Into<String>) -> Result<Self, String> {
        Ok(Self {
            address: Some(address.into()),
        })
    }

    /// Use `AELUM_PACKAGES_ADDRESS` when set, else the session bus.
    pub fn from_env() -> Result<Self, String> {
        match std::env::var("AELUM_PACKAGES_ADDRESS") {
            Ok(address) if !address.is_empty() => Self::with_address(address),
            _ => Self::new(),
        }
    }

    fn block_on<F: Future>(future: F) -> Result<F::Output, String> {
        let runtime = tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()
            .map_err(|err| format!("could not start the package service client: {err}"))?;
        Ok(runtime.block_on(future))
    }

    /// The full local + sync package snapshot the service reads from pacman's
    /// on-disk state. Frontends render from this without touching pacman.
    pub fn package_snapshot(&self) -> Result<PackageSnapshot, String> {
        let address = self.address.clone();
        let json = Self::block_on(async move {
            let connection = session_connection(address.as_deref()).await?;
            let proxy = packages_proxy(&connection).await?;
            proxy
                .get_package_snapshot()
                .await
                .map_err(|err| dbus_error("could not read the package databases", &err))
        })??;
        serde_json::from_str(&json)
            .map_err(|err| format!("could not read the package snapshot: {err}"))
    }

    /// The background update checker's saved preferences.
    pub fn update_settings(&self) -> Result<UpdateSettings, String> {
        let address = self.address.clone();
        let json = Self::block_on(async move {
            let connection = session_connection(address.as_deref()).await?;
            let proxy = packages_proxy(&connection).await?;
            proxy
                .get_update_settings()
                .await
                .map_err(|err| dbus_error("could not read the update settings", &err))
        })??;
        serde_json::from_str(&json)
            .map_err(|err| format!("could not read the update settings: {err}"))
    }

    /// Save new update-check preferences and apply them to the running checker.
    pub fn set_update_settings(&self, settings: &UpdateSettings) -> Result<(), String> {
        let json = serde_json::to_string(settings)
            .map_err(|err| format!("could not serialize the update settings: {err}"))?;
        let address = self.address.clone();
        Self::block_on(async move {
            let connection = session_connection(address.as_deref()).await?;
            let proxy = packages_proxy(&connection).await?;
            proxy
                .set_update_settings(&json)
                .await
                .map_err(|err| dbus_error("could not save the update settings", &err))
        })?
    }

    /// Run one transaction job (one or more ordered steps) and stream its
    /// events to `on_event` until the service reports `Finished`. Returns
    /// `Err` only when the service could not be reached or the wire reply was
    /// malformed; a failing privileged operation arrives as `Finished { code }`.
    pub fn run_transactions(
        &self,
        requests: &[TransactionRequest],
        mut on_event: impl FnMut(TransactionEvent),
    ) -> Result<(), String> {
        let request_json = serde_json::to_string(requests)
            .map_err(|err| format!("could not serialize the transaction request: {err}"))?;
        let address = self.address.clone();
        Self::block_on(async move {
            let connection = session_connection(address.as_deref()).await?;
            let proxy = packages_proxy(&connection).await?;
            let id = proxy
                .start_transaction(&request_json)
                .await
                .map_err(|err| dbus_error("could not start the package operation", &err))?;
            loop {
                let event_json = proxy.next_transaction_event(id).await.map_err(|err| {
                    dbus_error("could not read the package operation output", &err)
                })?;
                let event: TransactionEvent = serde_json::from_str(&event_json).map_err(|err| {
                    format!("could not read the package operation output: {err}")
                })?;
                let finished = matches!(event, TransactionEvent::Finished { .. });
                on_event(event);
                if finished {
                    return Ok(());
                }
            }
        })?
    }
}

async fn session_connection(address: Option<&str>) -> Result<Connection, String> {
    let builder = address.map_or_else(
        zbus::connection::Builder::session,
        zbus::connection::Builder::address,
    );
    builder
        .build()
        .await
        .map_err(|err| format!("could not connect to the session bus: {err}"))
}

async fn packages_proxy(connection: &Connection) -> Result<PackagesProxy<'_>, String> {
    PackagesProxy::builder(connection)
        .cache_properties(CacheProperties::No)
        .build()
        .await
        .map_err(|err| dbus_error("could not reach the package service", &err))
}

fn dbus_error(action: &str, err: &zbus::Error) -> String {
    match err {
        zbus::Error::FDO(fdo)
            if matches!(
                fdo.as_ref(),
                zbus::fdo::Error::ServiceUnknown(_) | zbus::fdo::Error::NameHasNoOwner(_)
            ) =>
        {
            "The app service isn't running.".to_owned()
        }
        zbus::Error::FDO(fdo) => match fdo.as_ref() {
            zbus::fdo::Error::Failed(message) if !message.is_empty() => message.clone(),
            _ => format!("{action}: {err}"),
        },
        _ => format!("{action}: {err}"),
    }
}

#[zbus::proxy(
    interface = "dev.aelum.Packages",
    default_service = "dev.aelum.Packages",
    default_path = "/dev/aelum/Packages"
)]
trait Packages {
    #[zbus(name = "GetPackageSnapshot")]
    fn get_package_snapshot(&self) -> zbus::Result<String>;

    #[zbus(name = "GetUpdateSettings")]
    fn get_update_settings(&self) -> zbus::Result<String>;

    #[zbus(name = "SetUpdateSettings")]
    fn set_update_settings(&self, settings_json: &str) -> zbus::Result<()>;

    #[zbus(name = "StartTransaction")]
    fn start_transaction(&self, request_json: &str) -> zbus::Result<u64>;

    #[zbus(name = "NextTransactionEvent")]
    fn next_transaction_event(&self, id: u64) -> zbus::Result<String>;
}
