//! A disk in memory that can fail and lose its power.

use std::collections::HashSet;
use std::io;
use std::sync::{Arc, Mutex};

use lobster_store::Storage;

use super::Rng;

/// The disk can change the order of sectors. A cut can also stop in the middle of a sector.
const SECTOR: usize = 512;

/// One step that the engine asked for.
#[derive(Clone)]
pub enum Step {
    Write(usize, Vec<u8>),
    Sync,
    /// A sync that says nothing about sectors that no complete sync had before.
    SyncData,
}

/// What an injected failure does.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fault {
    /// A part of the write happens, and then it fails, as on a full disk.
    Write,
    /// The sync fails. The system forgets which data is not on the disk yet, as Linux does.
    Sync,
    Read,
}

#[derive(Default)]
struct State {
    /// What the system shows to a program.
    view: Vec<u8>,
    safety: Safety,
    log: Vec<Step>,
    /// The fault, and the number of operations of its kind before it.
    fault: Option<(Fault, usize)>,
    seed: u64,
}

/// The bytes of a disk that are safe, and the writes that are not safe yet.
#[derive(Clone, Default)]
pub struct Safety {
    pub durable: Vec<u8>,
    pub pending: Vec<(usize, Vec<u8>)>,
    /// The sectors that were in a write before a complete sync.
    known: HashSet<usize>,
}

impl Safety {
    fn new(durable: Vec<u8>) -> Self {
        let known = (0..durable.len().div_ceil(SECTOR)).collect();
        Self { durable, pending: Vec::new(), known }
    }

    /// Does one step on the disk.
    pub fn step(&mut self, step: &Step) {
        match step {
            Step::Write(offset, bytes) => self.pending.push((*offset, bytes.clone())),
            Step::Sync => {
                for (offset, bytes) in std::mem::take(&mut self.pending) {
                    let sectors = offset / SECTOR..(offset + bytes.len()).div_ceil(SECTOR);
                    self.known.extend(sectors);
                    write(&mut self.durable, offset, &bytes);
                }
            }
            // This is less than Linux promises. There, a longer file and a new place are safe too, but
            // early versions had errors, so the engine must not need it.
            Step::SyncData => {
                for (offset, bytes) in std::mem::take(&mut self.pending) {
                    for (i, sector) in bytes.chunks(SECTOR).enumerate() {
                        let at = offset + i * SECTOR;
                        if self.known.contains(&(at / SECTOR)) {
                            write(&mut self.durable, at, sector);
                        } else {
                            self.pending.push((at, sector.to_vec()));
                        }
                    }
                }
            }
        }
    }
}

/// A clone is the same disk.
#[derive(Clone, Default)]
pub struct Disk(Arc<Mutex<State>>);

impl Disk {
    /// A disk that starts with these bytes.
    pub fn new(bytes: Vec<u8>, seed: u64) -> Self {
        let state =
            State { view: bytes.clone(), safety: Safety::new(bytes), seed, ..State::default() };
        Self(Arc::new(Mutex::new(state)))
    }

    /// Makes one operation of a kind fail, after `count` others of this kind.
    pub fn fail(&self, fault: Fault, count: usize) {
        self.0.lock().unwrap().fault = Some((fault, count));
    }

    /// Returns `true` when the fault did not happen yet. It does not happen after this.
    pub fn take_fault(&self) -> bool {
        self.0.lock().unwrap().fault.take().is_some()
    }

    pub fn safety(&self) -> Safety {
        self.0.lock().unwrap().safety.clone()
    }

    pub fn steps(&self) -> usize {
        self.0.lock().unwrap().log.len()
    }

    pub fn log(&self) -> Vec<Step> {
        self.0.lock().unwrap().log.clone()
    }

    /// The bytes after a power cut at this moment.
    pub fn cut(&self, rng: &mut Rng) -> Vec<u8> {
        let state = self.0.lock().unwrap();
        cut(&state.safety.durable, &state.safety.pending, rng)
    }
}

/// Puts a part of the writes on the disk. Each sector has its old content, the content of any
/// write to it, or a mix of both, because the system and the disk can change the order between two syncs.
pub fn cut(durable: &[u8], pending: &[(usize, Vec<u8>)], rng: &mut Rng) -> Vec<u8> {
    let mut disk = durable.to_vec();
    // Nothing, all, or a random part. The random part is different for each cut.
    let keep = [0, 100, 10, 50, 90, 97][rng.below(6) as usize];
    for (offset, bytes) in pending {
        for (i, sector) in bytes.chunks(SECTOR).enumerate() {
            if rng.below(100) < keep {
                // Most disks finish a sector. Some do not.
                let is_torn = rng.below(12) == 0;
                let len = if is_torn { rng.below(SECTOR as u64) as usize } else { sector.len() };
                write(&mut disk, offset + i * SECTOR, &sector[..len]);
            }
        }
    }
    disk
}

pub fn write(disk: &mut Vec<u8>, offset: usize, bytes: &[u8]) {
    let end = offset + bytes.len();
    if disk.len() < end {
        disk.resize(end, 0);
    }
    disk[offset..end].copy_from_slice(bytes);
}

impl State {
    fn is_fault(&mut self, kind: Fault) -> bool {
        match &mut self.fault {
            Some((fault, 0)) if *fault == kind => {
                self.fault = None;
                true
            }
            Some((fault, count)) if *fault == kind => {
                *count -= 1;
                false
            }
            _ => false,
        }
    }

    fn write(&mut self, offset: usize, bytes: &[u8]) {
        write(&mut self.view, offset, bytes);
        self.log(Step::Write(offset, bytes.to_vec()));
    }

    fn log(&mut self, step: Step) {
        self.safety.step(&step);
        self.log.push(step);
    }

    fn sync(&mut self, step: Step) -> io::Result<()> {
        if self.is_fault(Fault::Sync) {
            let pending = std::mem::take(&mut self.safety.pending);
            let mut rng = Rng(self.seed | 1);
            self.safety.durable = cut(&self.safety.durable, &pending, &mut rng);
            self.seed = rng.next();
            return Err(failure());
        }
        self.log(step);
        Ok(())
    }
}

fn failure() -> io::Error {
    io::Error::other("an injected fault")
}

impl Storage for Disk {
    fn size(&self) -> io::Result<u64> {
        Ok(self.0.lock().unwrap().view.len() as u64)
    }

    fn read_at(&self, buf: &mut [u8], offset: u64) -> io::Result<()> {
        let mut state = self.0.lock().unwrap();
        if state.is_fault(Fault::Read) {
            return Err(failure());
        }
        let start = offset as usize;
        let bytes = state.view.get(start..start + buf.len());
        buf.copy_from_slice(bytes.ok_or(io::ErrorKind::UnexpectedEof)?);
        Ok(())
    }

    fn write_at(&self, buf: &[u8], offset: u64) -> io::Result<()> {
        let mut state = self.0.lock().unwrap();
        if state.is_fault(Fault::Write) {
            let part = buf.len() / 2 / SECTOR * SECTOR;
            state.write(offset as usize, &buf[..part]);
            return Err(failure());
        }
        state.write(offset as usize, buf);
        Ok(())
    }

    fn sync(&self) -> io::Result<()> {
        self.0.lock().unwrap().sync(Step::Sync)
    }

    fn sync_data(&self) -> io::Result<()> {
        self.0.lock().unwrap().sync(Step::SyncData)
    }
}
