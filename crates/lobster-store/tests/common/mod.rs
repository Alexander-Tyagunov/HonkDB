//! Helpers for the integration tests.

use std::path::PathBuf;

/// A database path in a private directory. Drop removes the directory.
pub struct TempDb {
    dir: PathBuf,
}

impl TempDb {
    pub fn new(name: &str) -> Self {
        let dir = std::env::temp_dir().join(format!("lobster-{name}-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        Self { dir }
    }

    pub fn path(&self) -> PathBuf {
        self.dir.join("test.lobster")
    }
}

impl Drop for TempDb {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.dir);
    }
}

/// xorshift64*. A fixed seed makes each failure repeatable.
#[allow(dead_code, reason = "not all test files use random data")]
pub struct Rng(pub u64);

#[allow(dead_code, reason = "not all test files use random data")]
impl Rng {
    pub fn next(&mut self) -> u64 {
        self.0 ^= self.0 >> 12;
        self.0 ^= self.0 << 25;
        self.0 ^= self.0 >> 27;
        self.0.wrapping_mul(0x2545_F491_4F6C_DD1D)
    }

    pub fn below(&mut self, limit: u64) -> u64 {
        (self.next() >> 16) % limit
    }
}

#[allow(dead_code, reason = "not all test files change a page")]
fn crc32c(data: impl Iterator<Item = u8>) -> u32 {
    !data.fold(!0u32, |crc, byte| {
        (0..8).fold(crc ^ u32::from(byte), |crc, _| {
            (crc >> 1) ^ (0x82F6_3B78 & (crc & 1).wrapping_neg())
        })
    })
}

/// Writes the correct checksum of page `id`.
#[allow(dead_code, reason = "not all test files change a page")]
pub fn seal(file: &mut [u8], id: usize) {
    let page = &mut file[id * lobster_store::PAGE_SIZE..][..lobster_store::PAGE_SIZE];
    let crc = crc32c((id as u64).to_le_bytes().into_iter().chain(page[4..].iter().copied()));
    page[..4].copy_from_slice(&crc.to_le_bytes());
}

/// Makes a file of format 1 from an empty file of format 2. Only the version is different.
#[allow(dead_code, reason = "not all test files use an old file")]
pub fn make_version_1(path: &std::path::Path) {
    let mut file = std::fs::read(path).unwrap();
    for slot in 0..2 {
        file[slot * lobster_store::PAGE_SIZE + 32..][..4].copy_from_slice(&1u32.to_le_bytes());
        seal(&mut file, slot);
    }
    std::fs::write(path, file).unwrap();
}
