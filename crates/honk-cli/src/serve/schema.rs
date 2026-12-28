//! `/v1/schema`: the structure of the database for a program. `/v1/describe` is for a reader.

use aws_lc_rs::hmac;
use honk_core::{Collection, Field, Protection, Snapshot, Type, Value, Zone};
use serde_json::{Map, Value as Json, json};

use crate::mcp::Client;
use crate::token;
use crate::users::Role;

/// The answer has only what the snapshot shows, so a role sees nothing of the other collections. `key`
/// is the secret of this start of the server.
pub(super) fn text(
    view: &Snapshot,
    client: &Client,
    key: Option<&hmac::Key>,
) -> honk_core::Result<String> {
    let catalog = view.catalog();
    let zone = catalog.zone()?;
    let mut answer = json!({
        "version": "",
        "zone": zone.name(),
        "caller": {
            "name": client.author.name,
            "role": client.role,
            "database_role": client.author.sight.access.as_ref().map(|access| &access.role),
        },
    });
    // A client with a role does not see the memory in the collections.
    if client.role.permits(Role::Write) && view.can_remember() {
        answer["caller"]["can_remember"] = true.into();
    }
    if client.author.sight.access.is_none() {
        answer["history"] = catalog.history.map_or(Json::Null, |kept| json!({ "days": kept.days }));
    }
    let collections = catalog.collections.iter().map(|of| collection(view, client, of, zone));
    answer["collections"] = collections.collect::<honk_core::Result<_>>()?;
    // The version is about this answer, so a change of something hidden does not change it.
    let shown = answer.to_string();
    answer["version"] = match (view.role_rule(), key) {
        // Another rule shows other records. With a plain hash, a client could test guesses of the rule.
        (Some(rule), Some(key)) => {
            let mut context = hmac::Context::with_key(key);
            context.update(shown.as_bytes());
            // JSON never has this byte, so the two texts cannot run into each other.
            context.update(&[0]);
            context.update(rule.as_bytes());
            token::hex(&context.sign().as_ref()[..8]).into()
        }
        _ => token::hash(&shown)[..16].into(),
    };
    let shown = answer["collections"].as_array_mut().into_iter().flatten();
    for (shown, of) in shown.zip(&catalog.collections) {
        if view.sees_all(of) {
            shown["count"] = view.count(of)?.into();
        }
    }
    Ok(answer.to_string())
}

fn collection(
    view: &Snapshot,
    client: &Client,
    of: &Collection,
    zone: Zone,
) -> honk_core::Result<Json> {
    // Only remember and forget write notes, and only the operations for content write its trees.
    let is_kept = of.memory || of.content == Some(Protection::Records);
    let can_write = client.role.permits(Role::Write) && view.can_write_to(of) && !is_kept;
    let fields = of.fields.iter().map(|of| field(of, zone));
    let columns = view.catalog().computed_columns(of)?;
    let computed = of.computed.iter().zip(columns).map(|(computed, column)| {
        json!({
            "name": computed.name, "type": column.ty.short_name(), "expression": computed.expression,
        })
    });
    let mut answer = json!({
        "name": of.name,
        "access": if can_write { "write" } else { "read" },
        "is_filtered": !view.sees_all(of),
        "count": null,
        "fields": fields.collect::<honk_core::Result<Json>>()?,
        "computed": computed.collect::<Json>(),
        "checks": of.checks,
        "unique_together": of.together.iter().map(|group| &group.fields).collect::<Vec<_>>(),
    });
    if of.memory {
        answer["memory"] = true.into();
    }
    Ok(answer)
}

fn field(of: &Field, zone: Zone) -> honk_core::Result<Json> {
    let mut shown = Map::new();
    shown.insert("name".into(), of.name.clone().into());
    shown.insert("type".into(), of.ty.short_name().into());
    if let Type::Choice(choices) = &of.ty {
        shown.insert("choices".into(), choices.names().collect());
    }
    for (name, is_on) in [("indexed", of.indexed), ("required", of.required), ("unique", of.unique)]
    {
        shown.insert(name.into(), is_on.into());
    }
    if let Some(default) = &of.default {
        shown.insert("default".into(), exact(default, &of.ty, zone)?);
    }
    for (name, text) in [("default_expression", &of.default_expression), ("auto", &of.auto)] {
        if let Some(text) = text {
            shown.insert(name.into(), text.clone().into());
        }
    }
    Ok(shown.into())
}

/// A default in the form of all other values in `/v1`. The schema can have it as a JSON number.
fn exact(default: &Json, ty: &Type, zone: Zone) -> honk_core::Result<Json> {
    if !matches!(ty, Type::Int | Type::Decimal | Type::Money(_) | Type::Link(_)) {
        return Ok(default.clone());
    }
    let mut text = String::new();
    Value::from_json(default, ty, zone)?.write_exact_json(ty, &mut text);
    Ok(serde_json::from_str(&text).unwrap_or(Json::Null))
}
