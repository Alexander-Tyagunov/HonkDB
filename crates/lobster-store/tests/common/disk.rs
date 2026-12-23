//! A disk in memory that can fail and lose its power.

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
    /// What survives a power cut.
    durable: Vec<u8>,
    /// The writes since the last sync.
    pending: Vec<(usize, Vec<u8>)>,
    log: Vec<Step>,
    /// The fault, and the number of operations of its kind before it.
    fault: Option<(Fault, usize)>,
    seed: u64,
}

/// A clone is the same disk.
#[derive(Clone, Default)]
pub struct Disk(Arc<Mutex<State>>);

impl Disk {
    /// A disk that starts with these bytes.
    pub fn new(bytes: Vec<u8>, seed: u64) -> Self {
        let state = State { view: bytes.clone(), durable: bytes, seed, ..State::default() };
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

    /// The bytes that are safe, and the writes that are not safe yet.
    pub fn unsafe_state(&self) -> (Vec<u8>, Vec<(usize, Vec<u8>)>) {
        let state = self.0.lock().unwrap();
        (state.durable.clone(), state.pending.clone())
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
        cut(&state.durable, &state.pending, rng)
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
        self.pending.push((offset, bytes.to_vec()));
        self.log.push(Step::Write(offset, bytes.to_vec()));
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
        let mut state = self.0.lock().unwrap();
        let pending = std::mem::take(&mut state.pending);
        if state.is_fault(Fault::Sync) {
            let mut rng = Rng(state.seed | 1);
            state.durable = cut(&state.durable, &pending, &mut rng);
            state.seed = rng.next();
            return Err(failure());
        }
        for (offset, bytes) in pending {
            write(&mut state.durable, offset, &bytes);
        }
        state.log.push(Step::Sync);
        Ok(())
    }
}
