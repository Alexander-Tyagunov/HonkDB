//! A change of the schema in two steps. The first step shows what the change does and saves nothing. The
//! second one saves it, and only when it still does exactly what the person saw.

use eframe::egui::Ui;
use lobster_core::{Catalog, Database, Error, Result, RoleChange, Snapshot, Writer};

use crate::history::BY;
use crate::import_fields::YES_ROLES;
use crate::task::{CHANGE_FAULT, Task, finished};
use crate::ui::problem;

/// A change that a form describes.
pub trait Plan: Clone + PartialEq + Send + 'static {
    /// What the change does to the database as it is now.
    type Effect: Clone + PartialEq + Send + 'static;

    /// Makes the change in a transaction. `before` is the state before it.
    fn run(&self, before: &Snapshot, writer: &mut Writer<'_>) -> Result<Self::Effect>;

    /// The text of an error. The hints of the engine can name operations that the dialog does not have.
    fn explain(error: Error) -> String;
}

#[derive(Clone, PartialEq)]
pub struct Summary<P: Plan> {
    pub plan: P,
    pub effect: P::Effect,
    /// The roles that work again after the change.
    pub changed: Vec<RoleChange>,
    /// The schema before the change. A role with another rule needs another yes, also when no name
    /// changes, and so does another collection that has the same name now.
    before: Catalog,
}

enum Outcome<P: Plan> {
    /// Nothing is saved. `is_other` is true when the person saw something else before.
    Look {
        now: Box<Summary<P>>,
        is_other: bool,
    },
    Saved,
}

/// What arrived from the other thread.
pub enum Step {
    /// There is a new summary. A yes is only for what the person saw, so the dialog must ask again.
    Look,
    Saved,
}

/// The state of a dialog with these two steps.
pub struct Steps<P: Plan> {
    /// What the change does. It is there on the second page.
    pub shown: Option<Summary<P>>,
    /// The person said yes to the roles that work again.
    gives_back: bool,
    running: Option<Task<std::result::Result<Outcome<P>, String>>>,
    pub error: Option<String>,
}

impl<P: Plan> Summary<P> {
    fn new(plan: &P, before: &Snapshot, writer: &mut Writer<'_>) -> Result<Self> {
        let effect = plan.run(before, writer)?;
        let (changed, before) = (writer.roles_changed()?, before.catalog().clone());
        Ok(Self { plan: plan.clone(), effect, changed, before })
    }

    fn of(plan: &P, db: &Database) -> Result<Box<Self>> {
        db.dry_run(|before, writer| Self::new(plan, before, writer)).map(Box::new)
    }

    /// Saves the change when it still does the same.
    fn save(self, db: &Database) -> Result<Outcome<P>> {
        let mut writer = db.write()?;
        // No one can commit after the first line, so both have the same state.
        let before = db.read()?;
        writer.sign(BY, None);
        if Self::new(&self.plan, &before, &mut writer)? == self {
            writer.commit()?;
            return Ok(Outcome::Saved);
        }
        drop(writer);
        Ok(Outcome::Look { now: Self::of(&self.plan, db)?, is_other: true })
    }
}

impl<P: Plan> Steps<P> {
    pub fn new() -> Self {
        Self { shown: None, gives_back: false, running: None, error: None }
    }

    pub fn is_running(&self) -> bool {
        self.running.is_some()
    }

    /// Goes back to the form.
    pub fn back(&mut self) {
        (self.shown, self.error) = (None, None);
    }

    /// Finds out what the change does.
    pub fn look(&mut self, ui: &Ui, db: &Database, plan: Result<P>) {
        match plan {
            Ok(plan) => self.start(ui, db, move |db| {
                Ok(Outcome::Look { now: Summary::of(&plan, db)?, is_other: false })
            }),
            Err(error) => self.error = Some(P::explain(error)),
        }
    }

    /// Saves the change that the page shows.
    pub fn save(&mut self, ui: &Ui, db: &Database) {
        if let Some(shown) = self.shown.clone() {
            self.start(ui, db, move |db| shown.save(db));
            self.running = self.running.take().map(|task| task.on_fault(CHANGE_FAULT));
        }
    }

    fn start(
        &mut self,
        ui: &Ui,
        db: &Database,
        work: impl FnOnce(&Database) -> Result<Outcome<P>> + Send + 'static,
    ) {
        let db = db.clone();
        self.error = None;
        self.running = Some(Task::start(ui.ctx(), move || work(&db).map_err(P::explain)));
    }

    /// Takes the result of the other thread when it is there.
    pub fn finish(&mut self) -> Option<Step> {
        match finished(&mut self.running)? {
            Ok(Outcome::Look { now, is_other }) => {
                self.gives_back = false;
                self.shown = Some(*now);
                self.error = is_other.then(|| {
                    "The database changed in the meantime, so nothing is saved. This is what the \
                     change does now."
                        .to_owned()
                });
                Some(Step::Look)
            }
            Ok(Outcome::Saved) => Some(Step::Saved),
            Err(error) => {
                self.error = Some(error);
                None
            }
        }
    }

    /// Asks for a yes to the roles that work again.
    pub fn ask_roles(&mut self, ui: &mut Ui, with: &str) {
        let Some(shown) = self.shown.as_ref().filter(|shown| !shown.changed.is_empty()) else {
            return;
        };
        ui.add_space(6.0);
        for role in &shown.changed {
            problem(ui, &format!("With {with}, {role}."));
        }
        ui.checkbox(&mut self.gives_back, YES_ROLES);
    }

    /// The name of the box for these roles while it has no yes.
    pub fn missing(&self) -> Option<&'static str> {
        let has_roles = self.shown.as_ref().is_some_and(|shown| !shown.changed.is_empty());
        (has_roles && !self.gives_back).then_some(YES_ROLES)
    }
}
