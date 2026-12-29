//! The Secret Service of the desktop, for example of the GNOME Keyring or of KDE Wallet. See
//! <https://specifications.freedesktop.org/secret-service/latest/>.
//!
//! Without this service, for example on a small system, the secrets are in a file, see [`super::file`]. When the
//! service is there and the person refuses to open it, the app says so and writes no file.

use std::collections::HashMap;
use std::future::poll_fn;
use std::path::PathBuf;
use std::pin::Pin;

use zbus::export::futures_core::Stream;
use zbus::fdo::{DBusProxy, Error as BusError};
use zbus::names::BusName;
use zbus::{Connection, Error, OwnedObjectPath, OwnedVariant, Proxy, Variant, block_on};
use zeroize::Zeroizing;

use super::{SERVICE, file};
use crate::known;

const BUS: &str = "org.freedesktop.secrets";
const ROOT: &str = "/org/freedesktop/secrets";
const REFUSED: &str = "you did not open the store for passwords of this system";

type Attributes<'a> = HashMap<&'a str, &'a str>;

pub fn read(id: &str) -> Result<Option<Zeroizing<String>>, String> {
    block_on(async {
        let Some(store) = Store::open().await? else { return file::read(&path()?, id) };
        match store.read(id).await? {
            // It can be from a time without the service.
            None => file::read(&path()?, id),
            text => Ok(text),
        }
    })
}

pub fn save(id: &str, text: &str) -> Result<(), String> {
    block_on(async {
        let Some(store) = Store::open().await? else { return file::save(&path()?, id, text) };
        store.save(id, text).await?;
        file::remove(&path()?, id)
    })
}

pub fn remove(id: &str) -> Result<(), String> {
    block_on(async {
        if let Some(store) = Store::open().await? {
            store.remove(id).await?;
        }
        file::remove(&path()?, id)
    })
}

/// The file with the secrets, when there is no service.
pub fn plain_file() -> Option<PathBuf> {
    let has_none = block_on(async { matches!(Store::open().await, Ok(None)) });
    has_none.then(|| path().ok()).flatten()
}

fn path() -> Result<PathBuf, String> {
    let folder = known::folder().ok_or("this user has no home folder")?;
    Ok(folder.join("credentials.json"))
}

struct Store {
    bus: Connection,
    session: OwnedObjectPath,
}

fn text(error: Error) -> String {
    match error {
        Error::MethodError(_, Some(text), _) => text.trim_end_matches('.').to_owned(),
        other => other.to_string(),
    }
}

impl Store {
    /// `None` when this system has no such service.
    async fn open() -> Result<Option<Self>, String> {
        let Ok(bus) = Connection::session().await else { return Ok(None) };
        let names = DBusProxy::new(&bus).await.map_err(text)?;
        let name = BusName::try_from(BUS).map_err(|error| error.to_string())?;
        if !names.name_has_owner(name).await.map_err(|error| error.to_string())? {
            let name = BUS.try_into().map_err(|error: Error| error.to_string())?;
            match names.start_service_by_name(name, 0).await {
                Ok(_) => {}
                Err(BusError::ServiceUnknown(_)) => return Ok(None),
                Err(error) => return Err(error.to_string()),
            }
        }
        // The values go only over the private socket of this user, so they need no encryption of their own.
        let service = proxy(&bus, ROOT, "Service").await?;
        let plain = ("plain", Variant::from(""));
        let (_, session): (OwnedVariant, OwnedObjectPath) =
            service.call("OpenSession", &plain).await.map_err(text)?;
        Ok(Some(Self { bus, session }))
    }

    async fn service(&self) -> Result<Proxy<'static>, String> {
        proxy(&self.bus, ROOT, "Service").await
    }

    /// The entry of this name, and it is open.
    async fn find(&self, id: &str) -> Result<Option<OwnedObjectPath>, String> {
        let (open, locked): (Vec<OwnedObjectPath>, Vec<OwnedObjectPath>) =
            self.service().await?.call("SearchItems", &(attributes(id),)).await.map_err(text)?;
        if let Some(item) = open.into_iter().next() {
            return Ok(Some(item));
        }
        let Some(item) = locked.into_iter().next() else { return Ok(None) };
        self.unlock(&item).await?;
        Ok(Some(item))
    }

    async fn unlock(&self, path: &OwnedObjectPath) -> Result<(), String> {
        let (_, prompt): (Vec<OwnedObjectPath>, OwnedObjectPath) =
            self.service().await?.call("Unlock", &(vec![path],)).await.map_err(text)?;
        self.ask(&prompt).await.map(drop)
    }

    /// The system asks the person. `/` means that no question is necessary.
    async fn ask(&self, prompt: &OwnedObjectPath) -> Result<Option<OwnedVariant>, String> {
        if prompt.as_str() == "/" {
            return Ok(None);
        }
        let prompt = proxy(&self.bus, prompt.as_str(), "Prompt").await?;
        let mut done = prompt.receive_signal("Completed").await.map_err(text)?;
        let () = prompt.call("Prompt", &("",)).await.map_err(text)?;
        let answer = poll_fn(|context| Pin::new(&mut done).poll_next(context)).await;
        let answer = answer.ok_or("the store for passwords ended")?;
        let (is_dismissed, result): (bool, OwnedVariant) =
            answer.body().deserialize().map_err(text)?;
        if is_dismissed { Err(REFUSED.into()) } else { Ok(Some(result)) }
    }

    /// The place for new entries, and it is open.
    async fn collection(&self) -> Result<OwnedObjectPath, String> {
        let service = self.service().await?;
        let path: OwnedObjectPath = service.call("ReadAlias", &("default",)).await.map_err(text)?;
        if path.as_str() != "/" {
            let collection = proxy(&self.bus, path.as_str(), "Collection").await?;
            if collection.get_property::<bool>("Locked").await.map_err(text)? {
                self.unlock(&path).await?;
            }
            return Ok(path);
        }
        let label = Variant::from("Default keyring");
        let properties = HashMap::from([("org.freedesktop.Secret.Collection.Label", label)]);
        let (path, prompt): (OwnedObjectPath, OwnedObjectPath) =
            service.call("CreateCollection", &(properties, "default")).await.map_err(text)?;
        match self.ask(&prompt).await? {
            Some(path) => path.try_into().map_err(text),
            None => Ok(path),
        }
    }

    async fn read(&self, id: &str) -> Result<Option<Zeroizing<String>>, String> {
        let Some(item) = self.find(id).await? else { return Ok(None) };
        let item = proxy(&self.bus, item.as_str(), "Item").await?;
        let (_, _, value, _): (OwnedObjectPath, Vec<u8>, Vec<u8>, String) =
            item.call("GetSecret", &(&self.session,)).await.map_err(text)?;
        let value = Zeroizing::new(value);
        Ok(std::str::from_utf8(&value).ok().map(|text| Zeroizing::new(text.to_owned())))
    }

    async fn save(&self, id: &str, value: &str) -> Result<(), String> {
        let path = self.collection().await?;
        let collection = proxy(&self.bus, path.as_str(), "Collection").await?;
        let label = format!("HonkDB {id}");
        let properties = HashMap::from([
            ("org.freedesktop.Secret.Item.Label", Variant::from(label)),
            ("org.freedesktop.Secret.Item.Attributes", Variant::from(attributes(id))),
        ]);
        let secret = (&self.session, Vec::<u8>::new(), value.as_bytes(), "text/plain");
        let (_, prompt): (OwnedObjectPath, OwnedObjectPath) =
            collection.call("CreateItem", &(properties, secret, true)).await.map_err(text)?;
        self.ask(&prompt).await.map(drop)
    }

    async fn remove(&self, id: &str) -> Result<(), String> {
        let Some(item) = self.find(id).await? else { return Ok(()) };
        let item = proxy(&self.bus, item.as_str(), "Item").await?;
        let prompt: OwnedObjectPath = item.call("Delete", &()).await.map_err(text)?;
        self.ask(&prompt).await.map(drop)
    }
}

fn attributes(id: &str) -> Attributes<'_> {
    HashMap::from([("application", SERVICE), ("connection", id)])
}

async fn proxy(bus: &Connection, path: &str, name: &str) -> Result<Proxy<'static>, String> {
    let path = OwnedObjectPath::try_from(path).map_err(|error| error.to_string())?;
    let interface = format!("org.freedesktop.Secret.{name}");
    Proxy::new_owned(bus.clone(), BUS, path, interface).await.map_err(text)
}
