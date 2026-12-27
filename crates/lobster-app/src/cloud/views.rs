//! The live views of a server.

use lobster_views::{Act, Listing};
use serde_json::{Value as Json, json};

use super::link::until;
use super::{Cloud, Lost, Read, schema};

impl Cloud {
    /// The live views, and what the token can do with them. `None` for an answer of another form.
    pub fn views(&self) -> Read<Option<Listing>> {
        let answer = self.ask(&json!("views"), b"", None)?;
        Ok(serde_json::from_slice(&answer).ok())
    }

    /// Does one thing with the views, and never sends it again.
    pub fn act(&self, act: &Act) -> Result<Json, Lost> {
        let body = json!(act).to_string();
        let answer = self.0.link.ask(&json!("change_views"), body.as_bytes(), until(None))?;
        let json: Json = serde_json::from_slice(&answer.body).unwrap_or_default();
        if answer.status == 200 {
            return Ok(json);
        }
        // With these, the server says that it changed nothing.
        let is_known = matches!(answer.status, 400..500 | 503) && json["error"]["code"].is_string();
        let text = schema::error(answer.status, &answer.body).to_string();
        Err(Lost { text, is_unknown: !is_known })
    }
}
