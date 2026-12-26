//! New versions of Ada. They are fetched ahead of time and put in place only when the person restarts.

use crate::error::{Error, Result};
use std::time::Duration;
use tauri::AppHandle;
use tauri_plugin_updater::{Error as Failure, Update, UpdaterExt};
use tokio::sync::Mutex;

/// The version that is fetched and checked, waiting for a restart.
#[derive(Default)]
pub struct Updates(Mutex<Option<(Update, Vec<u8>)>>);

impl Updates {
    /// Fetches a newer version if there is one, and gives its number.
    pub async fn look(&self, app: &AppHandle) -> Result<Option<String>> {
        let mut ready = self.0.lock().await;
        if ready.is_none() {
            let Some(builder) = builder(app)? else {
                return Ok(None);
            };
            let updater = builder
                .configure_client(|c| {
                    c.connect_timeout(Duration::from_secs(15))
                        .read_timeout(Duration::from_secs(30))
                })
                .build()?;
            if let Some(update) = updater.check().await? {
                let bytes = update.download(|_, _| (), || ()).await?;
                *ready = Some((update, bytes));
            }
        }
        Ok(ready.as_ref().map(|(update, _)| update.version.clone()))
    }

    /// Puts the fetched version in place and starts it. On Windows the installer closes Ada and does the rest.
    pub async fn install(&self, app: &AppHandle) -> Result<()> {
        let Some((update, bytes)) = self.0.lock().await.clone() else {
            return Err(Error::Update("There is no update waiting.".into()));
        };
        tokio::task::spawn_blocking(move || update.install(bytes))
            .await
            .map_err(|e| Error::Internal(e.to_string()))??;
        app.restart()
    }
}

/// Debug builds only look for updates where `ADA_UPDATES` points, so a build in progress never replaces itself.
fn builder(app: &AppHandle) -> Result<Option<tauri_plugin_updater::UpdaterBuilder>> {
    #[cfg(debug_assertions)]
    return match std::env::var("ADA_UPDATES") {
        Ok(at) => {
            let at = at
                .parse()
                .map_err(|_| Error::Update("ADA_UPDATES is not an address.".into()))?;
            let mut builder = app.updater_builder().endpoints(vec![at])?;
            if let Ok(key) = std::env::var("ADA_UPDATES_KEY") {
                builder = builder.pubkey(key);
            }
            Ok(Some(builder))
        }
        Err(_) => Ok(None),
    };
    #[cfg(not(debug_assertions))]
    Ok(Some(app.updater_builder()))
}

impl From<Failure> for Error {
    fn from(e: Failure) -> Self {
        Error::Update(match e {
            Failure::Reqwest(_) | Failure::Network(_) | Failure::ReleaseNotFound => {
                "Ada could not reach GitHub, where its updates are.".into()
            }
            Failure::Minisign(_) | Failure::MissingSignedVersion | Failure::SignedVersionMismatch { .. } => {
                "Ada could not confirm that the update is genuine, so it was not installed.".into()
            }
            e => format!("The update did not work: {e}"),
        })
    }
}
