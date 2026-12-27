//! The two meta pages. Commit `txid` writes page `txid % 2`.

use crate::feature::{Feature, Features};
use crate::file::PageFile;
use crate::page::{Kind, PAGE_SIZE, Page, PageId, read_u32, read_u64};
use crate::{Error, Result};

const MAGIC: &[u8; 8] = b"HONKDB\0\0";
/// Version 1 has no list of features. A file keeps its version until a rebuild makes a new file.
pub(crate) const OLD_VERSION: u32 = 1;
const VERSION: u32 = 2;
/// Pages 0 and 1 are the meta pages.
pub(crate) const FIRST_DATA_PAGE: PageId = 2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Meta {
    pub(crate) version: u32,
    pub(crate) txid: u64,
    /// The root of the catalog tree, or 0 when it is empty.
    pub(crate) root: PageId,
    /// The first freelist page, or 0 when there are no free pages.
    pub(crate) freelist: PageId,
    pub(crate) page_count: u64,
    pub(crate) features: Features,
}

impl Meta {
    pub(crate) fn empty(txid: u64) -> Self {
        Self {
            version: VERSION,
            txid,
            root: 0,
            freelist: 0,
            page_count: FIRST_DATA_PAGE,
            features: Features::default(),
        }
    }

    pub(crate) fn slot(&self) -> PageId {
        self.txid % 2
    }

    pub(crate) fn encode(&self) -> Page {
        let mut page = Page::new(Kind::Meta);
        let body = page.body_mut();
        body[..8].copy_from_slice(MAGIC);
        body[8..12].copy_from_slice(&self.version.to_le_bytes());
        body[12..20].copy_from_slice(&self.root.to_le_bytes());
        body[20..28].copy_from_slice(&self.freelist.to_le_bytes());
        body[28..36].copy_from_slice(&self.page_count.to_le_bytes());
        if self.version != OLD_VERSION {
            // The list of optional features is empty: this program has none.
            self.features.encode(&mut body[36..]);
        }
        page.seal(self.slot(), self.txid);
        page
    }

    fn decode(page: &Page, slot: PageId) -> Result<Self> {
        let meta = Self::decode_any(page, slot)?;
        if meta.features.has(Feature::Encryption) { Err(Error::Encrypted) } else { Ok(meta) }
    }

    fn decode_any(page: &Page, slot: PageId) -> Result<Self> {
        page.expect(Kind::Meta, slot)?;
        let body = page.body();
        if &body[..8] != MAGIC {
            return Err(Error::Corrupt("the magic bytes are missing".into()));
        }
        let version = read_u32(body, 8);
        let features = match version {
            OLD_VERSION => Features::default(),
            VERSION => Features::decode(&body[36..])?,
            _ => return Err(Error::UnsupportedVersion(version)),
        };
        let meta = Self {
            version,
            txid: page.txid(),
            root: read_u64(body, 12),
            freelist: read_u64(body, 20),
            page_count: read_u64(body, 28),
            features,
        };
        // No real file gets near this number, and the next commits must not overflow it.
        let valid = meta.txid < u64::MAX / 2
            && meta.page_count >= FIRST_DATA_PAGE
            && meta.root < meta.page_count
            && meta.freelist < meta.page_count;
        if valid { Ok(meta) } else { Err(Error::Corrupt("a meta page is not valid".into())) }
    }

    /// Returns the newest valid meta page, and `true` when both are valid. A torn write leaves
    /// the other one valid.
    ///
    /// A page that needs a newer program is not damage. To go back to the other page would lose the
    /// last commit.
    pub(crate) fn load(file: &PageFile) -> Result<(Self, bool)> {
        let pages = file.page_count()?;
        let read = |slot| {
            let meta = Self::decode(&file.read(slot)?, slot)?;
            if meta.page_count > pages || meta.slot() != slot {
                return Err(Error::Corrupt("the file is shorter than its meta page says".into()));
            }
            Ok(meta)
        };
        match (read(0), read(1)) {
            (Err(e), _) | (_, Err(e)) if needs_newer_program(&e) => Err(e),
            (Ok(a), Ok(b)) => Ok((if a.txid > b.txid { a } else { b }, true)),
            (Ok(m), Err(_)) | (Err(_), Ok(m)) => Ok((m, false)),
            (Err(_), Err(e)) => Err(e),
        }
    }
}

/// The place in the body of an envelope for what the storage needs to find its key.
const SECRET: usize = 1024;

/// Makes one of the two first pages of an encrypted file. It is a meta page with the feature
/// `encryption`, so each program without the key gives a clear error and changes nothing. Page
/// `number % 2` of the file gets it, and a higher `number` is newer. `secret` has at most 1000 bytes
/// and is readable for everybody.
pub fn envelope(number: u64, secret: &[u8]) -> [u8; PAGE_SIZE] {
    assert!(secret.len() <= 1000, "this has no place in an envelope");
    let mut meta = Meta::empty(number);
    meta.features.add(Feature::Encryption);
    let mut page = meta.encode();
    let body = page.body_mut();
    body[SECRET..SECRET + 2].copy_from_slice(&(secret.len() as u16).to_le_bytes());
    body[SECRET + 2..][..secret.len()].copy_from_slice(secret);
    page.seal(meta.slot(), number);
    *page.bytes()
}

/// Reads page `slot` of a file. It returns the number and the secret, or `None` when this is not a
/// complete envelope.
pub fn read_envelope(slot: u64, bytes: &[u8; PAGE_SIZE]) -> Option<(u64, Vec<u8>)> {
    let page = Page::from_disk(*bytes, slot, 0).ok()?;
    let meta = Meta::decode_any(&page, slot).ok()?;
    if !meta.features.has(Feature::Encryption) || meta.slot() != slot {
        return None;
    }
    let body = &page.body()[SECRET..];
    let len = usize::from(u16::from_le_bytes([body[0], body[1]]));
    Some((meta.txid, body.get(2..2 + len)?.to_vec()))
}

/// Looks at page `slot` of a file without a complete envelope. It is an error when this is not a good
/// meta page of a file without encryption.
pub fn check_plain(slot: u64, bytes: &[u8; PAGE_SIZE]) -> Result<()> {
    let page = Page::from_disk(*bytes, slot, 0)?;
    Meta::decode_any(&page, slot).and_then(|meta| {
        let is_plain = !meta.features.has(Feature::Encryption);
        if is_plain { Ok(()) } else { Err(Error::Corrupt("the envelope is damaged".into())) }
    })
}

fn needs_newer_program(error: &Error) -> bool {
    matches!(error, Error::UnsupportedVersion(_) | Error::UnknownFeature(_) | Error::Encrypted)
}
