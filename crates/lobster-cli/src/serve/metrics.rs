//! Numbers for Prometheus and similar tools.

use std::collections::BTreeMap;
use std::fmt::Write;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use lobster_core::Usage;

/// The upper limits of the time groups, in seconds.
const TIMES: [f64; 9] = [0.001, 0.005, 0.02, 0.1, 0.25, 0.5, 1.0, 5.0, 30.0];

#[derive(Default)]
pub struct Metrics(Mutex<Counts>);

#[derive(Default)]
struct Counts {
    requests: BTreeMap<(&'static str, u16), u64>,
    times: BTreeMap<&'static str, Times>,
    last_backup: Option<SystemTime>,
    runs: BTreeMap<&'static str, u64>,
}

#[derive(Default)]
struct Times {
    groups: [u64; TIMES.len()],
    count: u64,
    sum: f64,
}

impl Metrics {
    fn lock(&self) -> MutexGuard<'_, Counts> {
        self.0.lock().unwrap_or_else(PoisonError::into_inner)
    }

    pub fn add(&self, route: &'static str, status: u16, time: Duration) {
        let mut counts = self.lock();
        *counts.requests.entry((route, status)).or_default() += 1;
        let seconds = time.as_secs_f64();
        let times = counts.times.entry(route).or_default();
        times.count += 1;
        times.sum += seconds;
        for (group, limit) in times.groups.iter_mut().zip(TIMES) {
            *group += u64::from(seconds <= limit);
        }
    }

    /// Counts one run of a scheduled action.
    pub fn add_run(&self, status: &'static str) {
        *self.lock().runs.entry(status).or_default() += 1;
    }

    pub fn backup_done(&self, at: SystemTime) {
        self.lock().last_backup = Some(at);
    }

    // A write to a String cannot fail, so this function does not look at the results.
    pub fn text(&self, usage: &Usage, free_space: Option<u64>) -> String {
        let counts = self.lock();
        let mut out = String::new();
        let mut one = |name: &str, kind: &str, help: &str, value: u64| {
            let _ = writeln!(out, "# HELP lobster_{name} {help}\n# TYPE lobster_{name} {kind}");
            let _ = writeln!(out, "lobster_{name} {value}");
        };
        one("commits_total", "counter", "Commits since the file exists", usage.commits);
        one("file_bytes", "gauge", "Size of the database file", usage.bytes);
        one("free_page_bytes", "gauge", "Part of the file for new data", usage.free_bytes);
        let behind = usage.commits - usage.oldest_snapshot;
        one("oldest_snapshot_commits", "gauge", "Commits after the oldest snapshot", behind);
        if let Some(bytes) = free_space {
            one("disk_free_bytes", "gauge", "Free space on the disk", bytes);
        }
        let lost = crate::log::lost();
        one("log_lines_lost_total", "counter", "Lines of the log that nobody read", lost);
        if let Some(at) = counts.last_backup {
            let seconds = at.duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
            let help = "Time of the newest checked backup";
            one("last_backup_timestamp_seconds", "gauge", help, seconds);
        }

        let name = "lobster_schedule_runs_total";
        let _ = writeln!(out, "# HELP {name} Scheduled actions\n# TYPE {name} counter");
        for (status, count) in &counts.runs {
            let _ = writeln!(out, "{name}{{status=\"{status}\"}} {count}");
        }
        let name = "lobster_requests_total";
        let _ = writeln!(out, "# HELP {name} Requests\n# TYPE {name} counter");
        for ((route, status), count) in &counts.requests {
            let _ = writeln!(out, "{name}{{route=\"{route}\",status=\"{status}\"}} {count}");
        }
        let name = "lobster_request_seconds";
        let _ = writeln!(out, "# HELP {name} Time of a request\n# TYPE {name} histogram");
        for (route, times) in &counts.times {
            let groups = TIMES.iter().map(ToString::to_string).zip(times.groups);
            for (limit, count) in groups.chain([("+Inf".into(), times.count)]) {
                let _ = writeln!(out, "{name}_bucket{{route=\"{route}\",le=\"{limit}\"}} {count}");
            }
            let _ = writeln!(out, "{name}_sum{{route=\"{route}\"}} {}", times.sum);
            let _ = writeln!(out, "{name}_count{{route=\"{route}\"}} {}", times.count);
        }
        out
    }
}
