//! The first bytes of a file, as if the file ended after them.

use std::fs::File;
use std::io::{self, Read, Seek, SeekFrom};

/// The program that sends an uploaded file can put its own data behind it. A reader must not see
/// that data, and a process that cannot write cannot cut it off.
#[derive(Debug)]
pub struct Part {
    file: File,
    size: u64,
    place: u64,
}

impl Part {
    /// The first `size` bytes of the file, from its start.
    pub fn new(mut file: File, size: u64) -> io::Result<Self> {
        file.rewind()?;
        Ok(Self { file, size, place: 0 })
    }

    /// The complete file, with the size that it has now.
    pub fn all(file: File) -> io::Result<Self> {
        let size = file.metadata()?.len();
        Ok(Self { file, size, place: 0 })
    }

    pub(crate) fn size(&self) -> u64 {
        self.size
    }

    pub(crate) fn is_file(&self) -> io::Result<bool> {
        Ok(self.file.metadata()?.is_file())
    }
}

impl Read for Part {
    fn read(&mut self, buffer: &mut [u8]) -> io::Result<usize> {
        let left = self.size.saturating_sub(self.place);
        let size = (&mut self.file).take(left).read(buffer)?;
        self.place += size as u64;
        Ok(size)
    }
}

impl Seek for Part {
    fn seek(&mut self, to: SeekFrom) -> io::Result<u64> {
        let place = match to {
            SeekFrom::Start(place) => Some(place),
            SeekFrom::End(by) => self.size.checked_add_signed(by),
            SeekFrom::Current(by) => self.place.checked_add_signed(by),
        };
        let place = place.ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
        self.place = self.file.seek(SeekFrom::Start(place))?;
        Ok(place)
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use std::fs;

    use super::*;

    #[test]
    fn a_reader_never_gets_what_is_behind_the_part() {
        let path = std::env::temp_dir().join(format!("lobster-part-{}", std::process::id()));
        fs::write(&path, "content|secret").unwrap();
        let mut part = Part::new(File::open(&path).unwrap(), 7).unwrap();
        fs::remove_file(&path).unwrap();
        for (to, expected) in [
            (SeekFrom::Start(0), "content"),
            (SeekFrom::End(-3), "ent"),
            (SeekFrom::Current(-2), "nt"),
            (SeekFrom::Current(0), ""),
            (SeekFrom::Start(9), ""),
            (SeekFrom::End(1), ""),
        ] {
            part.seek(to).unwrap();
            let mut text = String::new();
            part.read_to_string(&mut text).unwrap();
            assert_eq!(text, expected, "{to:?}");
        }
        assert!(part.seek(SeekFrom::End(-8)).is_err());
    }
}
