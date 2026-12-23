//! A database file in memory.

use std::io;
use std::sync::Mutex;

use lobster_store::Storage;

#[derive(Default)]
pub struct Memory(Mutex<Vec<u8>>);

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
