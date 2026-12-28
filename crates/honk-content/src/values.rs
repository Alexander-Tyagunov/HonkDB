//! Checks the values of a block against the settings of its type.

use honk_core::{InputError, cut, is_invisible};
use serde_json::{Map, Value as Json};

use crate::definition::{Kind, Setting, wrong};
use crate::{atoms, rich};

/// The most bytes of all values of one block, as JSON. A text of 200,000 characters always fits: each one
/// has at most 4 bytes, and the ones that JSON writes in a longer way have 2.
pub const MAX_SETTINGS: usize = 1 << 20;
/// The most characters of a text, when its setting has no `max`.
const MAX_TEXT: usize = 10_000;
/// The most items of a list, when its setting has no `max`. No setting can have more items.
const MAX_ITEMS: usize = 1000;
/// The largest number, so that each program can read it without a loss.
const MAX_NUMBER: f64 = 9_007_199_254_740_991.0;

/// For a value that is no document.
pub(crate) const DOCUMENT_HINT: &str =
    "write its id, or the name that an earlier add_document of this request gave with \"as\"";

/// Looks for the picture or the document with an id. It gets the setting, because that says which ones
/// are permitted.
pub(crate) type Look<'a> = dyn FnMut(&Setting, u64) -> Result<(), InputError> + 'a;

/// Checks the values and returns them in the order of the type, in their short form. A null removes a
/// value.
pub(crate) fn check(
    settings: &[Setting],
    values: &Map<String, Json>,
    look: &mut Look<'_>,
) -> Result<Map<String, Json>, InputError> {
    for name in values.keys() {
        crate::definition::find(settings, name)?;
    }
    let mut out = Map::new();
    for setting in settings {
        match values.get(&setting.name) {
            None | Some(Json::Null) => {
                if setting.required {
                    return Err(wrong(format!("'{}' needs a value", setting.name))
                        .code(honk_core::ErrorCode::Required));
                }
            }
            Some(value) => {
                let value = check_value(setting, value, look)
                    .map_err(|error| error.context(format_args!("'{}'", setting.name)))?;
                out.insert(setting.name.clone(), value);
            }
        }
    }
    Ok(out)
}

/// Checks one value and returns its short form.
pub(crate) fn check_value(
    setting: &Setting,
    value: &Json,
    look: &mut Look<'_>,
) -> Result<Json, InputError> {
    let refuse = |hint: &str| {
        let error = format!("{} is not a valid {}", cut(&value.to_string()), setting.kind.name());
        Err(wrong(error).hint(hint))
    };
    let atom = |read: fn(&str) -> Option<String>, hint: &str| match value.as_str().and_then(read) {
        Some(text) => Ok(Json::String(text)),
        None => refuse(hint),
    };
    match setting.kind {
        Kind::Text => {
            let Some(text) = value.as_str() else { return refuse("write it as a text in quotes") };
            check_text(text)?;
            let most = setting.most().unwrap_or(MAX_TEXT);
            let count = text.chars().count();
            if count > most {
                return Err(wrong(format!(
                    "the text has {count} characters, and the most is {most}"
                )));
            }
            Ok(value.clone())
        }
        Kind::Rich => rich::check(value, setting, look),
        Kind::Number => {
            let Some(number) = value.as_f64().filter(|n| n.abs() <= MAX_NUMBER) else {
                return refuse("write a number without quotes");
            };
            let limit = |limit: &Option<serde_json::Number>| limit.as_ref()?.as_f64();
            if limit(&setting.min).is_some_and(|min| number < min) {
                return refuse(&format!(
                    "the smallest is {}",
                    limit(&setting.min).unwrap_or(number)
                ));
            }
            if limit(&setting.max).is_some_and(|max| number > max) {
                return refuse(&format!(
                    "the largest is {}",
                    limit(&setting.max).unwrap_or(number)
                ));
            }
            Ok(value.clone())
        }
        Kind::Bool if value.is_boolean() => Ok(value.clone()),
        Kind::Bool => refuse("write true or false, without quotes"),
        Kind::Choice => match value.as_str() {
            Some(text) if setting.choices.iter().any(|choice| choice == text) => Ok(value.clone()),
            _ => refuse(&format!("use one of: {}", setting.choices.join(", "))),
        },
        Kind::Date => atom(atoms::date, "write it as 2026-12-27"),
        Kind::Url => atom(atoms::url, "use https://, mailto:, tel:, or a path such as /about"),
        Kind::Color if setting.names.iter().any(|name| Some(name.as_str()) == value.as_str()) => {
            Ok(value.clone())
        }
        Kind::Color if !setting.names.is_empty() => {
            atom(atoms::color, &format!("write it as #1a2b3c, or use {}", setting.names.join(", ")))
        }
        Kind::Color => atom(atoms::color, "write it as #1a2b3c"),
        Kind::Length => atom(atoms::length, "write it as 1.5rem, 20px or 50%"),
        Kind::Media | Kind::File | Kind::Document => {
            let Some(id) = value.as_u64().filter(|id| *id > 0) else {
                if setting.kind == Kind::Document {
                    return refuse(DOCUMENT_HINT);
                }
                return refuse(&format!("write the id of the {}", setting.kind.name()));
            };
            look(setting, id)?;
            Ok(value.clone())
        }
        Kind::List => {
            let Some(items) = value.as_array() else { return refuse("write it as [{...}, {...}]") };
            let most = setting.most().unwrap_or(MAX_ITEMS).min(MAX_ITEMS);
            if items.len() > most {
                let error = format!("the list has {} items, and the most is {most}", items.len());
                return Err(wrong(error));
            }
            let mut out = Vec::with_capacity(items.len());
            for (i, item) in items.iter().enumerate() {
                let context = |error: InputError| error.context(format_args!("item {}", i + 1));
                let Some(item) = item.as_object() else {
                    return Err(context(wrong("an item must be an object with its settings")));
                };
                out.push(Json::Object(check(&setting.items, item, look).map_err(context)?));
            }
            Ok(Json::Array(out))
        }
        Kind::Group => match value.as_object() {
            Some(group) => check(&setting.items, group, look).map(Json::Object),
            None => refuse("write it as an object with its settings, as in {\"url\": \"/about\"}"),
        },
        Kind::Data => Ok(value.clone()),
    }
}

/// Refuses control characters, and characters that can hide a part of a text or turn it around.
pub(crate) fn check_text(text: &str) -> Result<(), InputError> {
    // The joiner is a part of many emoji, and of the scripts of Persian and of India.
    let is_joiner = |c: char| matches!(c, '\u{200c}' | '\u{200d}' | '\u{ad}');
    let is_bad = |c: char| {
        (c.is_control() && !matches!(c, '\n' | '\t')) || (is_invisible(c) && !is_joiner(c))
    };
    match text.chars().find(|c| is_bad(*c)) {
        Some(c) => {
            let error =
                format!("the text has the character U+{:04X}, which nobody can see", u32::from(c));
            Err(wrong(error).hint("write it without this character"))
        }
        None => Ok(()),
    }
}

/// Adds the words of all texts, for the search.
pub(crate) fn words(settings: &[Setting], values: &Map<String, Json>, out: &mut String) {
    for setting in settings {
        let Some(value) = values.get(&setting.name) else { continue };
        match setting.kind {
            Kind::Text => add_words(value.as_str().unwrap_or_default(), out),
            Kind::Rich => rich::words(value, out),
            Kind::List | Kind::Group => {
                objects(value).for_each(|object| words(&setting.items, object, out));
            }
            _ => {}
        }
    }
}

pub(crate) fn add_words(text: &str, out: &mut String) {
    if !(out.is_empty() || text.is_empty()) {
        out.push('\n');
    }
    out.push_str(text);
}

/// Calls `visit` for each picture and each document in the values.
pub(crate) fn references(
    settings: &[Setting],
    values: &Map<String, Json>,
    visit: &mut dyn FnMut(Kind, u64),
) {
    for setting in settings {
        let Some(value) = values.get(&setting.name) else { continue };
        match setting.kind {
            Kind::Media | Kind::File | Kind::Document => {
                if let Some(id) = value.as_u64() {
                    visit(setting.kind, id);
                }
            }
            Kind::Rich => rich::links(value, &mut |id| visit(Kind::Document, id)),
            Kind::List | Kind::Group => {
                objects(value).for_each(|object| references(&setting.items, object, visit));
            }
            _ => {}
        }
    }
}

/// The objects with settings in a value: each item of a list, or the one of a group.
fn objects(value: &Json) -> impl Iterator<Item = &Map<String, Json>> {
    let items = match value {
        Json::Array(items) => items.as_slice(),
        one => std::slice::from_ref(one),
    };
    items.iter().filter_map(Json::as_object)
}

/// Lets `visit` change each picture and each document in the values, before a check of them. A value can
/// still have a wrong form, and stays then.
pub(crate) fn change_references(
    settings: &[Setting],
    values: &mut Map<String, Json>,
    visit: &mut dyn FnMut(Kind, &mut Json),
) {
    for setting in settings {
        let Some(value) = values.get_mut(&setting.name) else { continue };
        match setting.kind {
            Kind::Media | Kind::File | Kind::Document => visit(setting.kind, value),
            Kind::Rich => rich::change_links(value, &mut |link| visit(Kind::Document, link)),
            Kind::List | Kind::Group => {
                let items = match value {
                    Json::Array(items) => items.as_mut_slice(),
                    one => std::slice::from_mut(one),
                };
                for object in items.iter_mut().filter_map(Json::as_object_mut) {
                    change_references(&setting.items, object, visit);
                }
            }
            _ => {}
        }
    }
}
