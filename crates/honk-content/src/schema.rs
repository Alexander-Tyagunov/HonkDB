//! The settings of a type as JSON Schema, for a program or an agent that knows it.

use serde_json::{Map, Value as Json, json};

use crate::definition::{Definition, Kind, Setting};

/// The schema of the values of a block. Some rules have no place in it, and the check of a write knows
/// all of them.
pub(crate) fn schema(name: &str, definition: &Definition) -> Json {
    let mut out = object(&definition.settings);
    out["$schema"] = "https://json-schema.org/draft/2020-12/schema".into();
    out["title"] = name.into();
    if let Some(help) = &definition.help {
        out["description"] = help.as_str().into();
    }
    out
}

fn object(settings: &[Setting]) -> Json {
    let properties: Map<String, Json> =
        settings.iter().map(|setting| (setting.name.clone(), value(setting))).collect();
    let required = settings.iter().filter(|setting| setting.required);
    let required: Vec<_> = required.map(|setting| setting.name.as_str()).collect();
    let mut out =
        json!({ "type": "object", "properties": properties, "additionalProperties": false });
    if !required.is_empty() {
        out["required"] = required.into();
    }
    out
}

fn value(setting: &Setting) -> Json {
    let id = |what: &str| json!({ "type": "integer", "minimum": 1, "description": what });
    let mut out = match setting.kind {
        Kind::Text => json!({ "type": "string" }),
        Kind::Rich => json!({ "type": "array", "items": { "type": "object" } }),
        Kind::Number => json!({ "type": "number" }),
        Kind::Bool => json!({ "type": "boolean" }),
        Kind::Choice => json!({ "enum": setting.choices }),
        Kind::Date => json!({ "type": "string", "format": "date" }),
        Kind::Url => json!({ "type": "string", "format": "uri-reference" }),
        Kind::Color if setting.names.is_empty() => json!({ "type": "string", "pattern": "^#" }),
        Kind::Color => {
            json!({ "type": "string", "pattern": format!("^#|^({})$", setting.names.join("|")) })
        }
        Kind::Length => json!({ "type": "string" }),
        Kind::Media => id("the id of a record in content_media"),
        Kind::File => id("the id of a record in content_media, not of a picture or a font"),
        Kind::Document => id("the id of a document"),
        Kind::List => json!({ "type": "array", "items": object(&setting.items) }),
        Kind::Group => object(&setting.items),
        Kind::Data => json!({}),
    };
    let limits = [("minimum", &setting.min), (most_name(setting.kind), &setting.max)];
    for (name, limit) in limits {
        if let Some(limit) = limit {
            out[name] = limit.clone().into();
        }
    }
    if let Some(default) = &setting.default {
        out["default"] = default.clone();
    }
    if let Some(help) = &setting.help {
        out["description"] = help.as_str().into();
    }
    out
}

fn most_name(kind: Kind) -> &'static str {
    match kind {
        Kind::Text => "maxLength",
        Kind::List => "maxItems",
        _ => "maximum",
    }
}
