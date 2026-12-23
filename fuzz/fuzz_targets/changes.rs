//! Sends each line as the changes of one request, to a new database. After it, there is no damage.
#![no_main]

use std::io;
use std::sync::Mutex;

use libfuzzer_sys::fuzz_target;
use lobster_core::{Database, Field, Storage, Type};

#[path = "../../crates/lobster-cli/src/changes.rs"]
mod changes;

#[derive(Default)]
struct Memory(Mutex<Vec<u8>>);

impl Storage for Memory {
    fn size(&self) -> io::Result<u64> {
        Ok(self.0.lock().unwrap().len() as u64)
    }

    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let (bytes, start) = (self.0.lock().unwrap(), offset as usize);
        let part = bytes.get(start..start + buf.len()).ok_or(io::ErrorKind::UnexpectedEof)?;
        buf.copy_from_slice(part);
        Ok(())
    }

    fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        let (mut bytes, start) = (self.0.lock().unwrap(), offset as usize);
        let end = start + buf.len();
        if bytes.len() < end {
            bytes.resize(end, 0);
        }
        bytes[start..end].copy_from_slice(buf);
        Ok(())
    }

    fn sync(&self) -> io::Result<()> {
        Ok(())
    }
}

fuzz_target!(|bytes: &[u8]| {
    let lines = bytes.split(|byte| *byte == b'\n');
    let requests: Vec<changes::Changes> =
        lines.filter_map(|line| serde_json::from_slice(line).ok()).collect();
    if requests.is_empty() {
        return;
    }
    let db = Database::create_in(Box::new(Memory::default())).unwrap();
    let types = [
        ("a", Type::Int),
        ("b", Type::String),
        ("c", Type::Decimal),
        ("d", Type::Date),
        ("e", Type::Float),
        ("f", Type::Json),
        ("g", Type::Link("t".into())),
        ("h", Type::Timestamp),
        ("i", Type::Bool),
    ];
    let mut writer = db.write().unwrap();
    let fields = types.iter().map(|(name, ty)| Field::new(*name, ty.clone())).collect();
    writer.create_collection("t", fields).unwrap();
    writer.create_index("t", "b").unwrap();
    writer.create_index("t", "c").unwrap();
    writer.commit().unwrap();
    for request in requests {
        let _ = request.save(&db);
    }
    db.check().unwrap();
});
