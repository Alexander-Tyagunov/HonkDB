//! `/v1/info`: what a client must know about the server and its own token.

use lobster_core::{Date, MAX_FILE};
use serde_json::json;

use super::api::{App, MAX_ROWS};
use super::labels::MAX_LABELS;
use super::limits::MAX_RESPONSE;
use super::load::MAX_HEAD;
use super::route::Reply;
use crate::changes::MAX_WORK;
use crate::mcp::{Client, MAX_MESSAGE};

impl App {
    pub(super) fn info(&self, client: &Client) -> Reply {
        let token = client.token.as_deref();
        let last_day = token.and_then(|token| token.last_day);
        let last_day =
            last_day.and_then(|day| Date::from_days(day.into())).map(|day| day.to_string());
        let life = self.db.answer_life().map(|life| json!({ "seconds": life.as_secs() }));
        let answer = json!({
            "name": "lobsterdb",
            "version": env!("CARGO_PKG_VERSION"),
            "commit": env!("LOBSTER_SOURCE_COMMIT"),
            "api": "1",
            "instance": self.instance,
            "token": {
                "name": client.author.name,
                "role": client.role,
                "database_role": token.and_then(|token| token.only.as_deref()),
                "can": null,
                "last_day": last_day,
            },
            "idempotency": life,
            "request_check": true,
            "load_create": true,
            "load_refs": true,
            "memory": true,
            "schema_changes": ["add_fields", "rename_field", "rename_collection"],
            "limits": {
                "request_bytes": self.limits.request_bytes,
                "mcp_request_bytes": MAX_MESSAGE,
                "response_bytes": MAX_RESPONSE,
                "write_work_bytes": MAX_WORK,
                "file_bytes": MAX_FILE,
                "load_bytes": self.limits.load_bytes,
                "load_labels": MAX_LABELS,
                "load_head_bytes": MAX_HEAD,
                "rows": MAX_ROWS,
                "requests_per_second": self.limits.rate,
            },
        });
        Reply::json(answer.to_string())
    }
}
