//! Default values that come from an expression, such as `issued + 14`.

use crate::conditions::check_text;
use crate::error::InputError;
use crate::query::Formula;
use crate::writer::Writer;
use crate::{Catalog, Collection, Error, Field, Result, Value, Zone, json_limits};

impl Catalog {
    /// Checks the types in the calculated defaults, and gives their fields and expressions.
    pub(crate) fn default_formulas(
        &self,
        collection: &Collection,
    ) -> std::result::Result<Vec<(usize, Formula)>, InputError> {
        let mut all = Vec::new();
        for (f, field) in collection.fields.iter().enumerate() {
            let Some(text) = &field.default_expression else { continue };
            let what = || format!("the default of '{}'", field.name);
            check_text(text, what)?;
            let formula = Formula::default(self, collection, f, text)
                .map_err(|error| error.in_rule(what()))?;
            all.push((f, formula));
        }
        Ok(all)
    }
}

impl Field {
    /// Changes a calculated value to the type of the field.
    pub(crate) fn take(
        &self,
        value: Value<'static>,
        zone: Zone,
    ) -> std::result::Result<Value<'static>, InputError> {
        if value.is_null() || value.fits(&self.ty) {
            // A trigger can copy it from a record that is older than the limits.
            if let Value::Json(text) = &value {
                json_limits::check(text)?;
            }
            return Ok(value);
        }
        // For example an int for a decimal, or a decimal with too many digits for a price.
        Ok(Value::from_text(&value.to_string(), &self.ty, zone)?.into_owned())
    }
}

impl Writer<'_> {
    /// The defaults and the automatic numbers of a new record: the names of the fields and the
    /// values. `is_given` tells whether the caller wrote the field itself.
    pub fn defaults_of(
        &self,
        collection: &str,
        id: u64,
        is_given: impl Fn(&str) -> bool,
    ) -> Result<Vec<(String, Value<'static>)>> {
        let c = self.catalog.position(collection)?;
        let fields = &self.catalog.collections[c].fields;
        let is_own = |field: &Field| {
            field.auto.is_some()
                || (field.default.is_some() || field.default_expression.is_some())
                    && !is_given(&field.name)
        };
        if !fields.iter().any(is_own) {
            return Ok(Vec::new());
        }
        // A trigger can delete the new record, or give it to somebody else.
        if !self.exists(c, id)? || self.is_hidden(c, id)? {
            return Ok(Vec::new());
        }
        let values = fields.iter().zip(self.load(c, id)?);
        let own = values.filter(|(field, value)| is_own(field) && !value.is_null());
        Ok(own.map(|(field, value)| (field.name.clone(), value)).collect())
    }

    /// Calculates the defaults of a new record. `values` has one value for each field, and
    /// `is_given` tells for a position whether the record has the field, also with a null.
    ///
    /// [`Writer::insert_json`] does this itself.
    pub fn calculate_defaults(
        &mut self,
        collection: &str,
        values: &mut [Value<'_>],
        is_given: impl Fn(usize) -> bool,
    ) -> Result<()> {
        let c = self.catalog.position(collection)?;
        let has_one = |collection: &Collection| {
            collection.fields.iter().any(|field| field.default_expression.is_some())
        };
        if !has_one(&self.catalog.collections[c]) {
            return Ok(());
        }
        self.load_formulas(c)?;
        let zone = self.catalog.zone()?;
        for (f, formula) in &self.formulas[&c].defaults {
            if is_given(*f) {
                continue;
            }
            let field = &self.catalog.collections[c].fields[*f];
            let wrong = |error: Error| match error {
                Error::Input(error) => {
                    let hint = format!("correct the record, or give '{}' a value", field.name);
                    Error::from(
                        error.in_rule(format!("the default of '{}'", field.name)).hint(hint),
                    )
                }
                other => other,
            };
            // The expression cannot use the id.
            let value = self.in_time(|end| formula.value(0, values, end)).map_err(wrong)?;
            values[*f] = field.take(value, zone).map_err(|error| wrong(error.into()))?;
        }
        Ok(())
    }
}
