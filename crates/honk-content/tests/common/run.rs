//! Requests to a database with website content, for the tests.

use honk_content::{Ask, Batch, Operation, answer};
use honk_core::{Access, Database, Error, ErrorCode, QueryOptions, Result};
use serde_json::{Value as Json, json};

pub fn run_as(
    db: &Database,
    access: Option<&Access>,
    operations: &Json,
    dry: bool,
) -> Result<Json> {
    let mut writer = db.write()?;
    if let Some(access) = access {
        writer.limit_to(access)?;
    }
    let mut batch = Batch::new("test", dry);
    let mut out = Vec::new();
    for operation in operations.as_array().unwrap() {
        let operation: Operation = serde_json::from_value(operation.clone()).unwrap();
        out.push(batch.run(&mut writer, &operation)?);
    }
    if !dry {
        writer.commit()?;
    }
    Ok(out.into())
}

pub fn run(db: &Database, operations: Json) -> Result<Json> {
    run_as(db, None, &operations, false)
}

pub fn ask(db: &Database, ask: Json) -> Result<Json> {
    let ask: Ask = serde_json::from_value(ask).unwrap();
    answer(&db.read()?, &ask, 1 << 20, &QueryOptions::default())
}

pub fn code<T: std::fmt::Debug>(result: Result<T>) -> ErrorCode {
    match result.unwrap_err() {
        Error::Input(error) => error.code,
        other => panic!("{other}"),
    }
}

/// Publishes, and gives the changes of the dry run.
pub fn publish(db: &Database, documents: &[u64], remove: &[u64]) -> Result<Json> {
    let live = ask(db, json!({ "ask": "versions" }))?["live"].clone();
    let mut change = json!([{ "op": "publish", "documents": documents, "remove": remove,
        "expected": live }]);
    let dry = run_as(db, None, &change, true)?[0].clone();
    change[0]["sha256"] = dry["sha256"].clone();
    run(db, change)?;
    Ok(dry["changes"].clone())
}
