//! Records as JSON. `/v1` and `/mcp` use the same functions, so a value looks the same in a result,
//! a dry run, the history and the defaults.

use std::collections::{BTreeMap, HashMap};

use honk_core::{Catalog, FullRecord, Result, Type, Value, Vector, write_json_text};
use serde::de::Error as _;
use serde::{Deserialize, Deserializer};
use serde_json::Value as Json;

/// How an answer shows records.
#[derive(Clone, Copy, Debug)]
pub struct Form {
    /// After this many bytes, an answer gets no more records.
    pub max: usize,
    /// Integers, amounts and ids are texts, and the answer has the types of the fields. Many
    /// programs read each JSON number as a float, and that loses digits.
    pub is_exact: bool,
}

impl Default for Form {
    fn default() -> Self {
        Self { max: 256 << 10, is_exact: false }
    }
}

impl Form {
    pub const EXACT: Self = Self { max: 256 << 10, is_exact: true };

    /// The id of a record.
    pub fn id(self, id: u64) -> Json {
        if self.is_exact { id.to_string().into() } else { id.into() }
    }

    pub fn ids(self, ids: &[u64]) -> Json {
        ids.iter().map(|id| self.id(*id)).collect()
    }
}

/// A vector as the client sends it, see [`Vector`].
#[derive(Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct SentVector {
    #[serde(deserialize_with = "other_model")]
    model: String,
    values: Vec<f32>,
}

/// The name of a model of the client. With the name of the model of this program, a client could choose
/// numbers that put its note before the others for many questions, and nobody would see why.
fn other_model<'de, D: Deserializer<'de>>(from: D) -> std::result::Result<String, D::Error> {
    let name = String::deserialize(from)?;
    if name == honk_meaning::MODEL {
        let error = format!("{name} is the model of HonkDB: send the text without a vector");
        return Err(D::Error::custom(error));
    }
    Ok(name)
}

impl From<SentVector> for Vector {
    fn from(SentVector { model, values }: SentVector) -> Self {
        Self { model, values }
    }
}

/// The vector of a text from the small model of this program, for a client that sends none. The text stays
/// on this computer. There is none for a text that is not English enough, see
/// [`honk_meaning::meaning`].
pub fn vector_of(text: &str) -> Option<Vector> {
    let values = honk_meaning::meaning(text)?;
    Some(Vector { model: honk_meaning::MODEL.to_owned(), values })
}

/// The names and the JSON texts of values.
pub type Fields = Vec<(String, String)>;

/// Writes records, and remembers the types of the fields that it wrote.
pub struct Encoder<'c> {
    catalog: &'c Catalog,
    pub form: Form,
    known: HashMap<String, HashMap<String, Type>>,
    shown: BTreeMap<String, BTreeMap<String, String>>,
}

impl<'c> Encoder<'c> {
    /// `catalog` has all collections and fields that the records can have.
    pub fn new(catalog: &'c Catalog, form: Form) -> Self {
        Self { catalog, form, known: HashMap::new(), shown: BTreeMap::new() }
    }

    pub fn values(&mut self, collection: &str, record: FullRecord) -> Result<Fields> {
        if self.form.is_exact && !self.known.contains_key(collection) {
            let target = self.catalog.collection(collection)?;
            let stored = target.fields.iter().map(|field| (field.name.clone(), field.ty.clone()));
            let computed = self.catalog.computed_columns(target)?;
            let computed = computed.into_iter().map(|column| (column.name, column.ty));
            self.known.insert(collection.to_owned(), stored.chain(computed).collect());
        }
        let types = self.known.get(collection);
        let text = |(name, value): (String, Value<'_>)| {
            let mut out = String::new();
            match types.and_then(|types| types.get(&name)) {
                Some(ty) => value.write_exact_json(ty, &mut out),
                None => value.write_json(&mut out),
            }
            (name, out)
        };
        Ok(record.into_iter().map(text).collect())
    }

    /// Writes an object, and keeps the types of its fields for [`Self::types`].
    pub fn object(&mut self, collection: &str, fields: &[(String, String)]) -> String {
        if let Some(types) = self.known.get(collection) {
            let shown = self.shown.entry(collection.to_owned()).or_default();
            for (name, _) in fields {
                if let Some(ty) = types.get(name).filter(|_| !shown.contains_key(name)) {
                    shown.insert(name.clone(), ty.short_name());
                }
            }
        }
        let fields: Vec<_> =
            fields.iter().map(|(name, value)| format!("{}:{value}", quoted(name))).collect();
        format!("{{{}}}", fields.join(","))
    }

    /// The member `types` of an answer with a comma, or nothing when the form is not exact.
    pub fn types(&self) -> String {
        if !self.form.is_exact {
            return String::new();
        }
        format!(r#""types":{},"#, serde_json::json!(self.shown))
    }
}

pub fn quoted(text: &str) -> String {
    let mut out = String::new();
    write_json_text(text, &mut out);
    out
}

/// Reads an id: a JSON number, or its text as in an exact answer.
pub mod id {
    use serde::{Deserialize, Deserializer, de::Error};

    #[derive(Deserialize)]
    #[serde(untagged)]
    enum Id {
        Number(u64),
        Text(String),
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(from: D) -> Result<u64, D::Error> {
        let wrong = || D::Error::custom("this is not a valid id");
        match Id::deserialize(from).map_err(|_| wrong())? {
            Id::Number(id) => Ok(id),
            Id::Text(text) => honk_core::id_from_text(&text).ok_or_else(wrong),
        }
    }

    /// The same for a value that is JSON already.
    pub fn of(json: &serde_json::Value) -> Option<u64> {
        deserialize(json).ok()
    }

    /// The same for a list of ids.
    pub fn list<'de, D: Deserializer<'de>>(from: D) -> Result<Vec<u64>, D::Error> {
        #[derive(Deserialize)]
        struct Given(#[serde(with = "super::id")] u64);
        Ok(Vec::<Given>::deserialize(from)?.into_iter().map(|id| id.0).collect())
    }

    /// The same for an id that can be missing.
    pub fn optional<'de, D: Deserializer<'de>>(from: D) -> Result<Option<u64>, D::Error> {
        #[derive(Deserialize)]
        struct Given(#[serde(with = "super::id")] u64);
        Ok(Option::<Given>::deserialize(from)?.map(|id| id.0))
    }
}
