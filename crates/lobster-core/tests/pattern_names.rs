//! Other names for fields and collections when the rules have patterns.
#![allow(clippy::unwrap_used, clippy::panic, reason = "a failure must stop the test")]

mod common;

use std::fmt::Write as _;
use std::time::Duration;

use common::TestDb;
use lobster_core::{
    Access, Check, Computed, Error, ErrorCode, Field, InputError, QueryOptions, Result, Role,
    Schedule, Trigger, Type, Value,
};

/// The name of the field is also a text in each rule, and that one must stay.
const CHECK: &str = r#"code matches "[A-Z]{2}-\d+|code\\\.\x22""#;
const DEFAULT: &str = r#"code matches 'DE-\d+' or code = "code""#;
const COMPUTED: &str = r#"code matches "DE-\d+""#;
const TRIGGER: &str = r#"on insert when new.code matches "FR-\d+" do insert log { text: code }; delete orders where code matches "\d+" and id = 1"#;
const ACTION: &str = r#"every day at 09:00 do delete orders where code matches "XX-\d\d""#;
const ROLE: &str = r#"read orders where is_german and code matches "[^\s]+"; write orders where code matches "DE-\d{1,3}""#;

fn staff() -> Access {
    Access { role: "staff".into(), user: "anna".into() }
}

fn role(rule: &str) -> Role {
    Role { name: "staff".into(), rule: rule.into() }
}

fn text(value: &str) -> Value<'static> {
    Value::Str(value.to_owned().into())
}

fn input<T>(result: Result<T>) -> InputError {
    match result {
        Err(Error::Input(error)) => error,
        Err(other) => panic!("{other}"),
        Ok(_) => panic!("no error"),
    }
}

/// Orders with a pattern in each kind of rule.
fn shop(name: &str) -> TestDb {
    let test = TestDb::new(name);
    let change = test.db.change_alone(|w| {
        w.create_collection("log", vec![Field::new("text", Type::String)])?;
        let mut home = Field::new("home", Type::Bool);
        home.default_expression = Some(DEFAULT.into());
        w.create_collection("orders", vec![Field::new("code", Type::String), home])?;
        w.set_checks("orders", vec![Check { condition: CHECK.into(), message: None }])?;
        let computed = Computed { name: "is_german".into(), expression: COMPUTED.into() };
        w.set_computed("orders", vec![computed])?;
        w.set_triggers("orders", vec![Trigger { name: "french".into(), rule: TRIGGER.into() }])?;
        w.set_schedules(vec![Schedule { name: "clean".into(), rule: ACTION.into() }])?;
        w.set_roles(vec![role(ROLE)])
    });
    change.unwrap();
    test
}

#[test]
fn a_rename_keeps_the_patterns_in_all_rules() {
    let test = shop("pattern-rename");
    let renamed = test.db.change_alone(|w| {
        let code = w.rename_field("orders", "code", "number")?;
        let german = w.rename_field("orders", "is_german", "german")?;
        let orders = w.rename_collection("orders", "sales")?;
        Ok([code.rule_count, german.rule_count, orders.rule_count])
    });
    // The first name is in each of the six rules.
    assert_eq!(renamed.unwrap(), [6, 1, 3]);

    let catalog = test.db.read().unwrap().catalog().clone();
    let sales = catalog.collection("sales").unwrap();
    assert_eq!(sales.checks[0].condition, r#"number matches "[A-Z]{2}-\d+|code\\\.\x22""#);
    assert_eq!(
        sales.fields[1].default_expression.as_deref(),
        Some(r#"number matches 'DE-\d+' or number = "code""#)
    );
    assert_eq!(sales.computed[0].expression, r#"number matches "DE-\d+""#);
    assert_eq!(
        sales.triggers[0].rule,
        r#"on insert when new.number matches "FR-\d+" do insert log { text: number }; delete sales where number matches "\d+" and id = 1"#
    );
    assert_eq!(
        catalog.schedules[0].rule,
        r#"every day at 09:00 do delete sales where number matches "XX-\d\d""#
    );
    assert_eq!(
        catalog.roles[0].rule,
        r#"read sales where german and number matches "[^\s]+"; write sales where number matches "DE-\d{1,3}""#
    );

    // Each rule still does its work.
    let add = |code: &str| {
        let mut object = serde_json::Map::new();
        object.insert("number".into(), code.into());
        test.db.change_alone(|w| w.insert_json("sales", &object).map(drop))
    };
    for code in ["DE-1", "FR-2", "code\\.\"", "DE-3000"] {
        add(code).unwrap();
    }
    assert_eq!(input(add("code")).code, ErrorCode::CheckFailed);
    let rows = |query: &str| {
        let mut all = String::new();
        for row in test.db.query(query, &QueryOptions::default()).unwrap().rows {
            write!(all, "{} ", row[0]).unwrap();
        }
        all
    };
    assert_eq!(rows("sales | where german | select number"), "DE-1 DE-3000 ");
    assert_eq!(rows("sales | where home | select number"), "DE-1 DE-3000 ");
    assert_eq!(rows("log | select text"), "FR-2 ");
    let access = staff();
    let seen = test.db.read_as(Some(&access)).unwrap();
    assert_eq!(seen.query("sales", &QueryOptions::default()).unwrap().rows.len(), 2);
    let update = |id: u64| {
        test.db.change_alone(|w| {
            w.limit_to(&access)?;
            w.update("sales", id, &[(1, Value::Null)])
        })
    };
    update(1).unwrap();
    assert_eq!(input(update(4)).code, ErrorCode::NotAllowed);
    test.db.check().unwrap();
}

#[test]
fn a_field_with_a_pattern_goes_away_only_when_no_rule_uses_it() {
    let test = shop("pattern-remove");
    let remove = || test.db.change_alone(|w| w.set_computed("orders", Vec::new()));
    let error = input(remove());
    assert!(error.to_string().contains("the role 'staff'"), "{error}");
    test.db.change_alone(|w| w.set_roles(Vec::new())).unwrap();
    remove().unwrap();
    // The old name stays in the list, and a field with a pattern cannot take it by accident.
    let again = Computed { name: "is_german".into(), expression: r#"code matches "D.*""#.into() };
    let error = input(test.db.change_alone(|w| w.set_computed("orders", vec![again.clone()])));
    assert!(error.to_string().contains("is_german"), "{error}");
    test.db.change(|w| w.insert("orders", None, &[text("DE-1"), Value::Null]).map(drop)).unwrap();
    test.db.check().unwrap();
}

/// Another pattern in a computed field changes what a role shows.
#[test]
fn only_the_owner_can_change_a_pattern_that_a_role_uses() {
    let test = shop("pattern-guard");
    let other = Computed { name: "is_german".into(), expression: r#"code matches ".*""#.into() };
    let error = test.db.change_alone(|w| {
        w.keep_roles();
        w.set_computed("orders", vec![other.clone()])
    });
    assert_eq!(input(error).code, ErrorCode::NotAllowed);
    let changed = test.db.change_alone(|w| {
        w.set_computed("orders", vec![other.clone()])?;
        w.changed_roles()
    });
    assert_eq!(changed.unwrap(), ["staff"]);
}

/// Roles can have 500 patterns, and each rename looks at all of them.
#[test]
fn many_renames_obey_the_time_of_the_rules() {
    let test = shop("pattern-rename-time");
    let large = (0..20).map(|i| format!(r#"code matches "(\w{{90}}|{i}){{2}}""#));
    let rule = format!("read orders where {}", large.collect::<Vec<_>>().join(" or "));
    let roles = (0..20).map(|i| Role { name: format!("r{i}"), rule: rule.clone() }).collect();
    test.db.change_alone(|w| w.set_roles(roles)).unwrap();
    let error = test.db.change_alone(|w| {
        w.limit_rules(Duration::from_millis(200));
        for i in 0..100 {
            let name = |i: usize| if i == 0 { "code".into() } else { format!("code{i}") };
            w.rename_field("orders", &name(i), &name(i + 1))?;
        }
        Ok(())
    });
    assert_eq!(input(error).code, ErrorCode::QueryTimeout);
}
