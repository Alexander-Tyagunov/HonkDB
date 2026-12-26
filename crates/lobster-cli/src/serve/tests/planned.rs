//! Scheduled actions that need too much time.

use lobster_core::Timestamp;

use super::*;

/// Other writers wait for a run, so slow patterns in a check must not make it long.
#[tokio::test(flavor = "multi_thread")]
async fn a_scheduled_action_stops_at_slow_checks() {
    let server = Server::start().await;
    let mut random = 1_u32;
    let mut letter = || {
        random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
        char::from(b'A' + (random >> 24) as u8 % 26)
    };
    // The patterns are slow only for small letters, which the action writes.
    let text: String = (0..20_000).map(|_| letter()).collect();
    let slow = |i: usize| format!(r"not name matches '(.*[a-m].{{12,{}}}){{3}}\d'", 40 + i);
    let checks: Vec<_> = (0..20).map(slow).collect();
    let check = json!([{ "condition": checks.join(" and ") }]);
    let mut writer = server.db.write().unwrap();
    writer.insert("items", None, &[Value::Str(text.into())]).unwrap();
    writer.set_checks("items", serde_json::from_value(check).unwrap()).unwrap();
    writer.commit().unwrap();
    let rule = "every minute do update items where id > 0 set name = lower(name)";
    let schedule = Schedule { name: "slow".into(), rule: rule.into() };
    let start = Instant::now();
    let mut writer = server.db.write().unwrap();
    writer.set_schedules(vec![schedule]).unwrap();
    writer.commit().unwrap();
    let error = loop {
        let states = server.db.read().unwrap().schedules(Timestamp::now()).unwrap();
        if let Some(error) = states.into_iter().find_map(|state| state.error) {
            break error;
        }
        assert!(
            start.elapsed() < Duration::from_secs(30),
            "the action did not run or did not stop"
        );
        sleep(Duration::from_millis(20)).await;
    };
    assert!(error.contains("the rules of this change need more than 200ms"), "{error}");
    let changed = "items | where name = lower(name) | agg count()";
    let rows = server.db.query(changed, &QueryOptions::default()).unwrap().rows;
    assert_eq!(rows[0][0].to_string(), "0");
    server.stop().await;
}
