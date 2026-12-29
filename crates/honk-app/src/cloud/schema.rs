//! The answers of `/v1` as the types that the windows use.
//!
//! The server can be a wrong one. So a name must have the form of a name in HonkDB, and what does not
//! fit is an error or is not there.

use std::collections::{HashMap, HashSet};
use std::time::Duration;

use honk_core::{
    Catalog, ChangeInfo, Choices, Collection, Column, Computed, Error, ErrorCode, Field, File,
    FullRecord, ID, InputError, MAX_FIELDS, QueryResult, RecordChange, State, Stats, Type, Value,
    Zone, ZoneSetting,
};
use serde_json::{Value as Json, json};

use crate::connections::shown;

type Read<T> = Result<T, Error>;

/// What the token may see.
#[derive(Clone, Default)]
pub struct Schema {
    pub catalog: Catalog,
    /// The collections in which the token can change records.
    pub writable: HashSet<String>,
    /// The collections of which the server gives the number of records.
    pub counts: HashMap<String, u64>,
    /// Without this right, the server does not show the history.
    pub can_read_history: bool,
    /// The collections with a field of a type that this version does not know. It is not in the catalog.
    pub with_unknown: HashSet<String>,
}

/// The most columns of an answer, which is more than a collection can have. The window makes each one wide.
const MOST_COLUMNS: usize = 2 * MAX_FIELDS;

fn wrong(what: &str) -> Error {
    InputError::new(format!("The database server sent {what} that this app does not know.")).into()
}

/// The schema without the fields that have a type of a later version.
pub fn schema(json: &Json) -> Read<Schema> {
    let mut schema = Schema::default();
    let role = json["caller"]["role"].as_str().unwrap_or_default();
    let is_owner = json["caller"]["database_role"].is_null();
    let mut known = HashSet::new();
    for (number, part) in list(&json["collections"])?.iter().enumerate() {
        let name = name(&part["name"])?;
        let all = list(&part["fields"])?;
        if all.len() + list(&part["computed"])?.len() >= MOST_COLUMNS {
            return Err(wrong("a collection with too many fields"));
        }
        let fields: Vec<Field> =
            all.iter().filter_map(|json| field(json).transpose()).collect::<Read<_>>()?;
        if fields.len() < all.len() {
            schema.with_unknown.insert(name.clone());
        }
        // The number is only for this one schema.
        let collection = json!({ "number": number, "name": name, "fields": fields });
        let mut collection: Collection =
            serde_json::from_value(collection).map_err(|_| wrong("a collection"))?;
        for json in list(&part["computed"])? {
            let expression = json["expression"].as_str().unwrap_or_default().to_owned();
            collection.computed.push(Computed { name: self::name(&json["name"])?, expression });
        }
        // A record needs one value for each name, and a query finds a collection by its name.
        let mut names = HashSet::from([ID]);
        let fields = collection.fields.iter().map(|field| field.name.as_str());
        let computed = collection.computed.iter().map(|one| one.name.as_str());
        if !fields.chain(computed).all(|name| names.insert(name)) || !known.insert(name.clone()) {
            return Err(wrong("a name two times"));
        }
        collection.memory = part["memory"] == true;
        if part["access"] == "write" && role == "write" {
            schema.writable.insert(name.clone());
        }
        if let Some(count) = part["count"].as_u64() {
            schema.counts.insert(name, count);
        }
        schema.catalog.collections.push(collection);
    }
    let zone = json["zone"].as_str().unwrap_or("UTC").to_owned();
    schema.catalog.zone = Some(ZoneSetting { name: zone, rules: String::new() });
    schema.catalog.zone()?;
    schema.can_read_history = is_owner && role == "write";
    schema.catalog.history = serde_json::from_value(json["history"].clone()).unwrap_or_default();
    Ok(schema)
}

fn list(json: &Json) -> Read<&Vec<Json>> {
    json.as_array().ok_or_else(|| wrong("a schema"))
}

/// A name goes into queries and into the names of files.
fn name(json: &Json) -> Read<String> {
    let is_name = |name: &&str| {
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        name.len() <= 100
            && name.chars().all(is_word)
            && !name.is_empty()
            && !name.starts_with(char::is_numeric)
    };
    json.as_str().filter(is_name).map(str::to_owned).ok_or_else(|| wrong("a name"))
}

/// `None` for a type that this version does not know.
fn field(json: &Json) -> Read<Option<Field>> {
    let ty = match json["choices"].as_array() {
        Some(names) => Choices::new(names.iter().filter_map(Json::as_str)).map(Type::Choice),
        None => json["type"].as_str().unwrap_or_default().parse(),
    };
    let Ok(ty) = ty else { return Ok(None) };
    let mut field = Field::new(name(&json["name"])?, ty);
    let text = |name: &str| json[name].as_str().map(str::to_owned);
    field.indexed = json["indexed"] == true;
    field.required = json["required"] == true;
    field.unique = json["unique"] == true;
    field.default = json.get("default").cloned();
    field.default_expression = text("default_expression");
    field.auto = text("auto");
    Ok(Some(field))
}

/// The rows of `/v1/query`. `known` has the exact types of some columns by their name: an answer does not
/// have the list of a choice.
pub fn rows(json: &Json, known: &HashMap<&str, &Type>, catalog: &Catalog) -> Read<QueryResult> {
    let zone = catalog.zone()?;
    let unknown = || wrong("rows");
    let names = json["columns"].as_array().ok_or_else(unknown)?;
    if names.is_empty() {
        return Err(unknown());
    }
    if names.len() > MOST_COLUMNS {
        let error = format!("The app shows at most {MOST_COLUMNS} columns.");
        return Err(InputError::new(error).hint("select fewer fields").into());
    }
    let types = json["types"].as_array().filter(|types| types.len() == names.len());
    let rows = json["rows"].as_array().ok_or_else(unknown)?;
    let columns =
        names.iter().zip(types.ok_or_else(unknown)?).enumerate().map(|(i, (name, ty))| {
            let name = name.as_str().ok_or_else(unknown)?;
            let ty = match (known.get(name), ty.as_str().ok_or_else(unknown)?) {
                (Some(ty), _) => (*ty).clone(),
                (None, "choice") => {
                    choice(&rows.iter().filter_map(|row| row[i].as_str()).collect(), catalog)
                }
                (None, ty) => ty.parse()?,
            };
            Ok(Column { name: name.to_owned(), ty })
        });
    let columns: Vec<Column> = columns.collect::<Read<_>>()?;
    let rows = rows.iter().map(|row| {
        let row = row.as_array().filter(|row| row.len() == columns.len()).ok_or_else(unknown)?;
        row.iter().zip(&columns).map(|(cell, column)| value(cell, &column.ty, zone)).collect()
    });
    let rows = rows.collect::<Read<_>>()?;
    let stats = &json["stats"];
    let plan = stats["plan"].as_str();
    let stats = Stats {
        plan: shown(plan.unwrap_or_default()),
        scanned: stats["scanned"].as_u64().unwrap_or_default(),
        truncated: stats["truncated"] == true,
        elapsed: Duration::from_micros(stats["elapsed_us"].as_u64().unwrap_or_default()),
        // A client with a role gets no numbers about the work.
        is_hidden: plan.is_none(),
    };
    Ok(QueryResult { columns, rows, stats, versions: None, source: None })
}

/// The records of a collection with their ids. The query asked for the id and then for `names`.
pub fn records(
    json: &Json,
    collection: &Collection,
    names: &[String],
    catalog: &Catalog,
) -> Read<Vec<(u64, Vec<Value<'static>>)>> {
    let types = collection.fields.iter().map(|field| (field.name.as_str(), &field.ty)).collect();
    let result = rows(json, &types, catalog)?;
    let columns = result.columns.iter().map(|column| column.name.as_str());
    if !columns.eq([ID].into_iter().chain(names.iter().map(String::as_str))) {
        return Err(wrong("columns"));
    }
    let record = |row: Vec<Value<'static>>| {
        let mut values = row.into_iter();
        let Some(Value::Int(id)) = values.next() else { return None };
        Some((u64::try_from(id).ok()?, values.collect()))
    };
    Ok(result.rows.into_iter().filter_map(record).collect())
}

/// What happened to a change.
#[derive(Debug)]
pub enum Written {
    Saved(Json),
    Refused(Error),
    /// The change was sent and no good answer came.
    Unknown(String),
}

/// The answer to a change. Only a clear yes or no says what happened.
pub fn written(status: u64, body: &[u8]) -> Written {
    let json: Json = serde_json::from_slice(body).unwrap_or_default();
    match status {
        200 if json["committed"] == true => Written::Saved(json),
        200 => Written::Unknown("The server does not say that it saved the change.".into()),
        // With these, the server says that it saved nothing.
        400..500 | 503 | 507 if json["error"]["code"].is_string() => {
            Written::Refused(error(status, body))
        }
        _ => Written::Unknown(error(status, body).to_string()),
    }
}

/// The only list of the database with all these names. With two such lists it is a text, because a wrong
/// list gives wrong colors.
fn choice(names: &HashSet<&str>, catalog: &Catalog) -> Type {
    let has_all = |ty: &&Type| match ty {
        Type::Choice(list) => {
            list.names().filter(|name| names.contains(name)).count() == names.len()
        }
        _ => false,
    };
    let fields = catalog.collections.iter().flat_map(|collection| &collection.fields);
    let mut lists = fields.map(|field| &field.ty).filter(has_all);
    match lists.next() {
        Some(first) if lists.all(|list| list == first) => first.clone(),
        _ => Type::String,
    }
}

/// One value of an answer.
pub fn value(json: &Json, ty: &Type, zone: Zone) -> Read<Value<'static>> {
    if *ty == Type::File {
        if json.is_null() {
            return Ok(Value::Null);
        }
        let text = |name: &str| json[name].as_str();
        let file = || {
            let (name, media_type) = (text("name")?, text("type")?);
            File::known(name, media_type, json["size"].as_u64()?, text("sha256")?)
        };
        return file().map(|file| Value::File(Box::new(file))).ok_or_else(|| wrong("a file"));
    }
    Ok(Value::from_json(json, ty, zone)?.into_owned())
}

/// The answer to a request with an error.
pub fn error(status: u64, body: &[u8]) -> Error {
    let json: Json = serde_json::from_slice(body).unwrap_or_default();
    let error = &json["error"];
    let Some(message) = error["message"].as_str() else {
        let text = match status {
            401 => "The database server does not accept this token any more.".to_owned(),
            _ => format!("The database server answered {status}."),
        };
        return InputError::new(text).into();
    };
    let mut input = InputError::new(shown(message));
    input.hint = error["hint"].as_str().map(shown);
    let at = |name: &str| error[name].as_u64().map(|at| at as usize);
    input.span = at("start").zip(at("end")).map(|(start, end)| start..end);
    // The windows need no other ones.
    input.code = match error["code"].as_str().unwrap_or_default() {
        "unknown_name" => ErrorCode::UnknownName,
        "invalid_value" => ErrorCode::InvalidValue,
        "record_changed" => ErrorCode::RecordChanged,
        "record_not_found" => ErrorCode::RecordNotFound,
        "result_too_large" => ErrorCode::QueryTooLarge,
        _ => ErrorCode::default(),
    };
    input.into()
}

/// The lines of the log of all changes.
pub fn changes(json: &Json) -> Read<Vec<ChangeInfo>> {
    list(&json["changes"])?.iter().map(change).collect()
}

fn change(json: &Json) -> Read<ChangeInfo> {
    let number = |name: &str| json[name].as_u64();
    let text = |name: &str| json[name].as_str().map(shown);
    let (Some(at), Some(change)) = (json["at"].as_str(), number("change")) else {
        return Err(wrong("a change"));
    };
    let Value::Timestamp(at) = Value::from_text(at, &Type::Timestamp, Zone::UTC)? else {
        return Err(wrong("a change"));
    };
    Ok(ChangeInfo {
        number: change,
        at,
        by: text("by"),
        reason: text("reason"),
        undoes: number("undoes"),
        records: number("records").unwrap_or_default(),
        schema: json["schema"] == true,
        renamed: Vec::new(),
    })
}

/// The records of one change.
pub fn changed_records(json: &Json, catalog: &Catalog) -> Read<Vec<RecordChange>> {
    let change = change(json)?;
    let record = |state: &Json| {
        let collection = name(&state["collection"])?;
        let id =
            state["id"].as_str().and_then(|id| id.parse().ok()).ok_or_else(|| wrong("an id"))?;
        both(state, catalog, change.clone(), collection, id)
    };
    list(&json["states"])?.iter().map(record).collect()
}

/// The changes of one record.
pub fn record_history(
    json: &Json,
    catalog: &Catalog,
    name: &str,
    id: u64,
) -> Read<Vec<RecordChange>> {
    let one = |json: &Json| both(json, catalog, change(json)?, name.to_owned(), id);
    list(&json["changes"])?.iter().map(one).collect()
}

fn both(
    json: &Json,
    catalog: &Catalog,
    change: ChangeInfo,
    collection: String,
    id: u64,
) -> Read<RecordChange> {
    let schema = catalog.collection(&collection)?;
    let zone = catalog.zone()?;
    let state = |json: &Json| match json {
        Json::Object(fields) => {
            // A field of a type that this version does not know is not in the schema.
            let known = fields.iter().filter_map(|(name, json)| {
                let field = &schema.fields[schema.field(name).ok()?];
                Some(value(json, &field.ty, zone).map(|value| (name.clone(), value)))
            });
            Ok(State::Record(known.collect::<Read<FullRecord>>()?))
        }
        Json::String(text) if text == "purged" => Ok(State::Purged),
        Json::Null => Ok(State::Absent),
        _ => Err(wrong("a state")),
    };
    let (before, after) = (state(&json["before"])?, state(&json["after"])?);
    Ok(RecordChange { change, collection, id, before, after })
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::*;

    fn collection(name: &str, fields: &[&str], computed: &[&str]) -> Json {
        let fields: Vec<Json> =
            fields.iter().map(|name| json!({ "name": name, "type": "string" })).collect();
        let computed: Vec<Json> =
            computed.iter().map(|name| json!({ "name": name, "expression": "id" })).collect();
        json!({ "name": name, "fields": fields, "computed": computed })
    }

    fn read(collections: &[Json]) -> Read<Schema> {
        schema(&json!({ "collections": collections }))
    }

    #[test]
    fn a_schema_says_where_a_field_is_missing() {
        let mut new = collection("new", &["x"], &[]);
        let field = json!({ "name": "y", "type": "of a later version" });
        new["fields"].as_array_mut().unwrap().push(field);
        let schema = read(&[collection("old", &["x"], &[]), new]).unwrap();
        assert_eq!(schema.with_unknown, HashSet::from(["new".to_owned()]));
        assert_eq!(schema.catalog.collections[1].fields.len(), 1);
    }

    #[test]
    fn a_schema_has_each_name_one_time() {
        assert!(
            read(&[collection("a", &["x", "y"], &["z"]), collection("b", &["x"], &[])]).is_ok()
        );
        for bad in [
            vec![collection("a", &["x", "x"], &[])],
            vec![collection("a", &["x"], &["x"])],
            vec![collection("a", &["x"], &["y", "y"])],
            vec![collection("a", &["id"], &[])],
            vec![collection("a", &["x"], &[]), collection("a", &["y"], &[])],
        ] {
            assert!(read(&bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn an_answer_has_a_limit_for_its_columns() {
        let many = |count: usize| (0..count).map(|i| format!("f{i}")).collect::<Vec<_>>();
        for (count, is_good) in [(MOST_COLUMNS - 1, true), (MOST_COLUMNS + 1, false)] {
            let names = many(count);
            let answer = json!({ "columns": names, "types": vec!["int"; count], "rows": [] });
            assert_eq!(rows(&answer, &HashMap::new(), &Catalog::default()).is_ok(), is_good);
            let fields: Vec<&str> = names.iter().map(String::as_str).collect();
            assert_eq!(read(&[collection("a", &fields, &[])]).is_ok(), is_good);
        }
    }

    #[test]
    fn rows_need_a_column() {
        let catalog = Catalog::default();
        let rows = |json: &Json| rows(json, &HashMap::new(), &catalog);
        assert!(rows(&json!({ "columns": [], "types": [], "rows": [[], []] })).is_err());
        assert!(rows(&json!({ "columns": ["a"], "types": ["int"], "rows": [[]] })).is_err());
        assert!(rows(&json!({ "columns": ["a"], "types": ["int"], "rows": [["1"]] })).is_ok());
    }

    #[test]
    fn a_record_has_exactly_the_columns_of_its_query() {
        let schema = read(&[collection("a", &["x", "y"], &[])]).unwrap();
        let names = ["x".to_owned(), "y".to_owned()];
        let records = |columns: &[&str]| {
            let types: Vec<&str> =
                columns.iter().map(|name| if *name == ID { "int" } else { "string" }).collect();
            let row = vec!["1"; columns.len()];
            let json = json!({ "columns": columns, "types": types, "rows": [row] });
            records(&json, &schema.catalog.collections[0], &names, &schema.catalog)
        };
        let good = records(&["id", "x", "y"]).unwrap();
        assert_eq!((good[0].0, good[0].1.len()), (1, 2));
        for bad in [
            &["id"][..],
            &["id", "x"],
            &["id", "y", "x"],
            &["x", "y", "id"],
            &[],
            &["id", "x", "y", "z"],
        ] {
            assert!(records(bad).is_err(), "{bad:?}");
        }
    }

    #[test]
    fn only_a_clear_answer_says_what_happened_to_a_change() {
        let refused = br#"{"error":{"code":"record_changed","message":"m"}}"#;
        assert!(matches!(written(200, br#"{"committed":true}"#), Written::Saved(_)));
        for status in [400, 401, 409, 503, 507] {
            assert!(matches!(written(status, refused), Written::Refused(_)), "{status}");
        }
        for (status, body) in [
            (200, &b""[..]),
            (200, b"{}"),
            (200, br#"{"committed":false}"#),
            (400, b""),
            (409, b"<html>"),
            (409, br#"{"error":{"message":"m"}}"#),
            (500, refused),
            (502, refused),
        ] {
            assert!(matches!(written(status, body), Written::Unknown(_)), "{status}");
        }
    }
}
