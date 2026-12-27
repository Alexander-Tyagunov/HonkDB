//! `/v1/rules`: the triggers, scheduled actions and roles for a program. They are not in `/v1/schema`,
//! because a published live frame refuses a member that it does not know.

use lobster_core::{Catalog, Collection, ErrorCode, InputError, Role, ScheduleState, Snapshot};
use lobster_core::{Timestamp, Trigger};
use serde_json::{Value as Json, json};

use crate::mcp::Client;

/// `/v1/describe` shows the same to the same clients.
pub(super) fn text(view: &Snapshot, client: &Client) -> lobster_core::Result<String> {
    if client.author.sight.access.is_some() {
        let error = "a client with a role cannot see the triggers, scheduled actions and roles";
        return Err(InputError::new(error).code(ErrorCode::NotAllowed).into());
    }
    let catalog = view.catalog();
    let mut answer = json!({ "triggers": triggers(catalog), "schedules": schedules(view)? });
    if client.author.is_owner {
        answer["roles"] = roles(catalog);
    }
    Ok(answer.to_string())
}

/// The triggers of a collection are in the order of their runs.
pub fn triggers(catalog: &Catalog) -> Json {
    let one = |of: &Collection, trigger: &Trigger| json!({ "collection": of.name, "name": trigger.name, "rule": trigger.rule });
    let all = catalog.collections.iter();
    all.flat_map(|of| of.triggers.iter().map(move |trigger| one(of, trigger))).collect()
}

/// The scheduled actions with their runs.
pub fn schedules(view: &Snapshot) -> lobster_core::Result<Json> {
    let states = view.schedules(Timestamp::now())?;
    let one = |state: &ScheduleState| {
        json!({
            "name": state.schedule.name,
            "rule": state.schedule.rule,
            "next": state.next.map(|at| at.to_string()),
            "last": state.last.map(|at| at.to_string()),
            "error": state.error,
        })
    };
    Ok(states.iter().map(one).collect())
}

/// The roles, and why one does not work.
pub fn roles(catalog: &Catalog) -> Json {
    let broken = catalog.broken_roles();
    let one = |role: &Role| {
        let reason = broken.iter().find(|broken| broken.name == role.name);
        let reason = reason.map(|broken| broken.reason.to_string());
        json!({ "name": role.name, "rule": role.rule, "error": reason })
    };
    catalog.roles.iter().map(one).collect()
}
