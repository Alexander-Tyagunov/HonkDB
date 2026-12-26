//! Changes one trigger, scheduled action or role, and keeps the others. Two people can then change
//! different ones at the same time.

use crate::error::{ErrorCode, InputError, Result};
use crate::roles::Role;
use crate::schedules::Schedule;
use crate::triggers::Trigger;
use crate::writer::Writer;

impl Writer<'_> {
    /// Adds a trigger, or gives the one with this name another rule. Without a rule, removes it.
    pub fn set_trigger(&mut self, collection: &str, name: &str, rule: Option<&str>) -> Result<()> {
        let mut all = self.catalog().collection(collection)?.triggers.clone();
        let new = rule.map(|rule| Trigger { name: name.into(), rule: rule.into() });
        replace(&mut all, new, |trigger| trigger.name == name)
            .map_err(|()| missing(format!("{collection} has no trigger '{name}'")))?;
        self.set_triggers(collection, all)
    }

    /// The same for a scheduled action.
    pub fn set_schedule(&mut self, name: &str, rule: Option<&str>) -> Result<()> {
        let mut all = self.catalog().schedules.clone();
        let new = rule.map(|rule| Schedule { name: name.into(), rule: rule.into() });
        replace(&mut all, new, |schedule| schedule.name == name)
            .map_err(|()| missing(format!("there is no scheduled action '{name}'")))?;
        self.set_schedules(all)
    }

    /// The same for a role. Without it, its clients can do nothing.
    pub fn set_role(&mut self, name: &str, rule: Option<&str>) -> Result<()> {
        let mut all = self.catalog().roles.clone();
        let new = rule.map(|rule| Role { name: name.into(), rule: rule.into() });
        replace(&mut all, new, |role| role.name == name)
            .map_err(|()| missing(format!("there is no role '{name}'")))?;
        self.set_roles(all)
    }
}

/// The new entry gets the place of the old one, because triggers run in their order. An entry that is not
/// there cannot be removed.
fn replace<T>(
    all: &mut Vec<T>,
    new: Option<T>,
    is_same: impl Fn(&T) -> bool,
) -> std::result::Result<(), ()> {
    match (new, all.iter().position(is_same)) {
        (Some(new), Some(i)) => all[i] = new,
        (Some(new), None) => all.push(new),
        (None, Some(i)) => drop(all.remove(i)),
        (None, None) => return Err(()),
    }
    Ok(())
}

fn missing(what: String) -> InputError {
    InputError::new(what).code(ErrorCode::UnknownName)
}
