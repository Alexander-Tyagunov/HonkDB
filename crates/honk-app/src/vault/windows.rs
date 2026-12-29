//! The Credential Manager of Windows. It encrypts an entry for this user.

use keyring_core::api::CredentialStoreApi;
use keyring_core::{Entry, Error};
use windows_native_keyring_store::Store;
use zeroize::Zeroizing;

use super::SERVICE;

fn entry(id: &str) -> Result<Entry, String> {
    // The entry stays on this computer.
    let more = [("persistence", "Local")].into();
    let store = Store::new().map_err(|error| error.to_string())?;
    store.build(SERVICE, id, Some(&more)).map_err(|error| error.to_string())
}

pub fn read(id: &str) -> Result<Option<Zeroizing<String>>, String> {
    match entry(id)?.get_password() {
        Ok(text) => Ok(Some(Zeroizing::new(text))),
        Err(Error::NoEntry) => Ok(None),
        Err(error) => Err(error.to_string()),
    }
}

pub fn save(id: &str, text: &str) -> Result<(), String> {
    entry(id)?.set_password(text).map_err(|error| error.to_string())
}

pub fn remove(id: &str) -> Result<(), String> {
    match entry(id)?.delete_credential() {
        Ok(()) | Err(Error::NoEntry) => Ok(()),
        Err(error) => Err(error.to_string()),
    }
}
