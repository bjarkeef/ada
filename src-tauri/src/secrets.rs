//! Sign-in secrets live in the Mac's Keychain or Windows Credential Manager, never in a file.

use crate::error::{Error, Result};
use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

const SERVICE: &str = "io.github.bjarkeef.ada";

#[derive(Clone)]
pub enum Secrets {
    System,
    /// Forgotten when the app closes. For tests and for running without Google.
    #[allow(dead_code)]
    Memory(Arc<Mutex<HashMap<String, String>>>),
}

fn entry(name: &str) -> Result<keyring::Entry> {
    keyring::Entry::new(SERVICE, name).map_err(fail)
}

fn fail(e: keyring::Error) -> Error {
    Error::Internal(format!("the password store said: {e}"))
}

impl Secrets {
    /// The system may show a prompt, so this never runs on the thread that answers the window.
    async fn run<T: Send + 'static>(&self, f: impl FnOnce(&Secrets) -> Result<T> + Send + 'static) -> Result<T> {
        let me = self.clone();
        tokio::task::spawn_blocking(move || f(&me))
            .await
            .map_err(|e| Error::Internal(e.to_string()))?
    }

    pub async fn get(&self, name: &'static str) -> Result<Option<String>> {
        self.run(move |s| match s {
            Secrets::System => match entry(name)?.get_password() {
                Ok(v) => Ok(Some(v)),
                Err(keyring::Error::NoEntry) => Ok(None),
                Err(e) => Err(fail(e)),
            },
            Secrets::Memory(m) => Ok(m.lock().unwrap().get(name).cloned()),
        })
        .await
    }

    pub async fn set(&self, name: &'static str, value: String) -> Result<()> {
        self.run(move |s| match s {
            Secrets::System => entry(name)?.set_password(&value).map_err(fail),
            Secrets::Memory(m) => {
                m.lock().unwrap().insert(name.into(), value);
                Ok(())
            }
        })
        .await
    }

    pub async fn clear(&self, name: &'static str) -> Result<()> {
        self.run(move |s| match s {
            Secrets::System => match entry(name)?.delete_credential() {
                Ok(()) | Err(keyring::Error::NoEntry) => Ok(()),
                Err(e) => Err(fail(e)),
            },
            Secrets::Memory(m) => {
                m.lock().unwrap().remove(name);
                Ok(())
            }
        })
        .await
    }
}
