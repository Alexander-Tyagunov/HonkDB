//! Helpers for the integration tests.

use std::path::PathBuf;

use lobster_core::{Database, Error, QueryOptions, QueryResult};

/// A new database in a private directory. Drop removes the directory.
pub struct TestDb {
    dir: PathBuf,
    pub db: Database,
}

impl TestDb {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lobster-core-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let db = Database::create(dir.join("test.lobster")).unwrap();
        Self { dir, db }
    }

    #[allow(dead_code, reason = "not all test files use it")]
    pub fn path(&self, name: &str) -> PathBuf {
        self.dir.join(name)
    }

    pub fn query(&self, text: &str) -> QueryResult {
        self.db.query(text, &QueryOptions::default()).unwrap_or_else(|e| panic!("{text}: {e}"))
    }

    /// Returns only the rows, as JSON.
    #[allow(dead_code, reason = "not all test files use it")]
    pub fn rows(&self, text: &str) -> String {
        let json = self.query(text).into_json();
        let start = json.find("\"rows\":").unwrap() + 7;
        json[start..json.rfind(",\"stats\"").unwrap()].to_owned()
    }

    #[allow(dead_code, reason = "not all test files use it")]
    pub fn error(&self, text: &str) -> String {
        match self.db.query(text, &QueryOptions::default()) {
            Err(Error::Input(error)) => error.to_string(),
            other => panic!("{text}: {other:?}"),
        }
    }
}

impl Drop for TestDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}
