//! Type detection for the cells of a column.

use lobster_core::{Type, Value, Zone};
use serde_json::Value as Json;

/// Reads a cell as a record id.
pub fn positive_id(cell: &Json) -> Option<u64> {
    let id = match cell {
        Json::String(text) if !has_extra_zero(text) => text.parse().ok(),
        other => other.as_u64(),
    };
    id.filter(|id| *id > 0)
}

/// Finds the most exact type that can hold all cells without a loss.
pub fn detect_type<'a>(cells: impl Iterator<Item = &'a Json>, text_only: bool) -> Type {
    let mut possible = vec![
        Type::Bool,
        Type::Int,
        Type::Decimal,
        Type::Float,
        Type::Date,
        Type::Timestamp,
        Type::String,
        Type::Json,
    ];
    let mut empty = true;
    for cell in cells.filter(|cell| !cell.is_null()) {
        empty = false;
        possible.retain(|ty| holds(cell, ty, text_only));
        if possible.len() == 1 {
            break;
        }
    }
    if empty { Type::String } else { possible.swap_remove(0) }
}

fn holds(cell: &Json, ty: &Type, text_only: bool) -> bool {
    match (cell, ty) {
        (_, Type::Json) => true,
        // In JSON, "5" is text because the writer chose the quotes.
        (Json::String(text), Type::Bool | Type::Int | Type::Decimal | Type::Float) => {
            text_only && !has_extra_zero(text) && Value::from_text(text, ty, Zone::UTC).is_ok()
        }
        (Json::String(text), _) => text.is_empty() || Value::from_text(text, ty, Zone::UTC).is_ok(),
        (Json::Number(n), Type::Decimal) => Value::from_text(&n.to_string(), ty, Zone::UTC).is_ok(),
        _ => Value::from_json(cell, ty, Zone::UTC).is_ok(),
    }
}

/// A postal code such as `02134` or a phone number such as `+46...` must stay text.
pub fn has_extra_zero(text: &str) -> bool {
    let digits = text.strip_prefix('-').unwrap_or(text).as_bytes();
    digits.first() == Some(&b'+') || matches!(digits, [b'0', b'0'..=b'9', ..])
}
