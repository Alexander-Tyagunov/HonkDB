//! Makes an AVIF picture ready for the site, without the data of its camera.
//!
//! The file is a list of boxes. The box `meta` has a list of items, and says where the bytes of each one
//! are, counted from the start of the file. So the new file has the same length, and nothing moves. It
//! is zero at first, and this module copies only the parts that it knows: the numbers of the main
//! header, and the bytes of the items with pixels. What it does not copy cannot be in the new file:
//! camera data, names, texts, unknown boxes, bytes that belong to nothing, and pictures that are not a part
//! of the main one. A small picture for a preview can show what somebody cut away from the large one.
//!
//! The bytes can come from an attacker. Each number is compared with the bytes that are left, and all
//! items together are at most as long as the file, so the time is linear in its length.

use std::collections::{HashMap, HashSet};
use std::ops::Range;

/// The most boxes in a box, and the most pieces of all items.
const MAX_PARTS: usize = 10_000;
/// The most items of a picture. A large one is a grid of smaller ones.
const MAX_ITEMS: usize = 1000;
/// The most ids in all links together. A picture needs one for each item, and few more.
const MAX_LINKED: usize = 10_000;
/// The most boxes with pixels. Each piece of an item is compared with all of them.
const MAX_DATA: usize = 100;
/// The most bytes of the list of formats at the start.
const MAX_BRANDS: usize = 256;
/// The properties of a picture: its size, its colors, and how to turn it.
/// What a second picture is for: how transparent the main one is.
const ALPHA: [&[u8]; 2] =
    [b"urn:mpeg:mpegB:cicp:systems:auxiliary:alpha\0", b"urn:mpeg:hevc:2015:auxid:1\0"];
const PROPERTIES: [&[u8; 4]; 13] = [
    b"ispe", b"pixi", b"av1C", b"colr", b"auxC", b"irot", b"imir", b"pasp", b"clli", b"mdcv",
    b"a1op", b"lsel", b"a1lx",
];

/// The new file with its size as a browser shows it, or `None` for a file that is damaged or has more
/// than one picture.
pub(crate) fn clean(bytes: &[u8]) -> Option<(Vec<u8>, u32, u32)> {
    let mut file = Copy { from: bytes, out: vec![0; bytes.len()] };
    let (mut meta, mut pixels) = (None, Vec::new());
    for (i, part) in boxes(bytes, 0..bytes.len())?.into_iter().enumerate() {
        match (i, &part.name) {
            (0, b"ftyp") if part.body.len() <= MAX_BRANDS => file.keep(part.all),
            (0, _) | (_, b"moov") => return None,
            (_, b"meta") if meta.is_none() => {
                file.keep(part.start());
                meta = Some(part.body);
            }
            (_, b"mdat") if pixels.len() < MAX_DATA => {
                file.keep(part.start());
                pixels.push(part.body);
            }
            (_, b"ftyp" | b"meta" | b"mdat") => return None,
            _ => file.empty(&part),
        }
    }
    let (width, height) = header(&mut file, meta?, &pixels)?;
    Some((file.out, width, height))
}

struct Copy<'b> {
    from: &'b [u8],
    out: Vec<u8>,
}

impl Copy<'_> {
    /// Copies a part. All callers have compared it with the length of the file.
    fn keep(&mut self, part: Range<usize>) {
        self.out[part.clone()].copy_from_slice(&self.from[part]);
    }

    /// Makes a box that every program passes over. It keeps its length.
    fn empty(&mut self, part: &Part) {
        self.keep(part.start());
        self.out[part.all.start + 4..part.all.start + 8].copy_from_slice(b"free");
    }
}

/// A box: its name, all its bytes, and the ones after its name.
struct Part {
    name: [u8; 4],
    all: Range<usize>,
    body: Range<usize>,
}

impl Part {
    /// The length and the name.
    fn start(&self) -> Range<usize> {
        self.all.start..self.body.start
    }
}

/// Reads the boxes that fill a part of the file.
fn boxes(bytes: &[u8], within: Range<usize>) -> Option<Vec<Part>> {
    let mut parts = Vec::new();
    let mut at = within.start;
    while at < within.end {
        if parts.len() == MAX_PARTS {
            return None;
        }
        let mut read = Numbers { bytes, at, end: within.end };
        let length = read.next(4)?;
        let name = *bytes.get(read.take(4)?)?.first_chunk()?;
        let length = match length {
            // The last box can go to the end of the file.
            0 => within.end - at,
            1 => usize::try_from(read.next(8)?).ok()?,
            length => usize::try_from(length).ok()?,
        };
        let end = at.checked_add(length).filter(|end| (read.at..=within.end).contains(end))?;
        parts.push(Part { name, all: at..end, body: read.at..end });
        at = end;
    }
    Some(parts)
}

/// Reads numbers with the large byte first.
struct Numbers<'b> {
    bytes: &'b [u8],
    at: usize,
    end: usize,
}

impl<'b> Numbers<'b> {
    fn new(bytes: &'b [u8], part: &Range<usize>) -> Self {
        Self { bytes, at: part.start, end: part.end }
    }

    fn take(&mut self, size: usize) -> Option<Range<usize>> {
        let end = self.at.checked_add(size).filter(|end| *end <= self.end)?;
        Some(std::mem::replace(&mut self.at, end)..end)
    }

    /// A number with 0 to 8 bytes.
    fn next(&mut self, size: usize) -> Option<u64> {
        let part = self.take(size)?;
        Some(self.bytes[part].iter().fold(0, |sum, byte| sum << 8 | u64::from(*byte)))
    }

    /// The version of a box, without its flags.
    fn version(&mut self) -> Option<u64> {
        self.next(4).map(|all| all >> 24)
    }
}

/// Copies the parts of the main header that this module knows, and the pixels. Returns the size.
fn header(file: &mut Copy<'_>, meta: Range<usize>, pixels: &[Range<usize>]) -> Option<(u32, u32)> {
    let bytes = file.from;
    let start = meta.start..meta.start.checked_add(4).filter(|end| *end <= meta.end)?;
    let parts = boxes(bytes, start.end..meta.end)?;
    file.keep(start);
    // Each of them is there one time, so two programs cannot use different ones.
    let mut found: HashMap<[u8; 4], Range<usize>> = HashMap::new();
    for part in parts {
        match &part.name {
            b"hdlr" | b"pitm" | b"iloc" | b"iinf" | b"iprp" | b"idat" | b"iref" => {
                file.keep(part.start());
                if found.insert(part.name, part.body).is_some() {
                    return None;
                }
            }
            _ => file.empty(&part),
        }
    }
    // The name after the first 12 bytes is a text for people.
    let mut handler = Numbers::new(bytes, found.get(b"hdlr")?);
    let kept = handler.take(12)?;
    if !bytes[kept.clone()].ends_with(b"pict") {
        return None;
    }
    file.keep(kept);
    let mut main = Numbers::new(bytes, found.get(b"pitm")?);
    let size = if main.version()? == 0 { 2 } else { 4 };
    let main = main.next(size)?;
    file.keep(found[b"pitm"].start..found[b"pitm"].start + 4 + size);

    let links = match found.get(b"iref") {
        Some(list) => links(file, list)?,
        None => Vec::new(),
    };
    let used = parts_of(main, &links);
    let items = items(file, found.get(b"iinf")?, &used)?;
    if !used.iter().all(|id| items.get(id) == Some(&true)) {
        return None;
    }
    for link in links {
        let is_known = matches!(&link.name, b"dimg" | b"auxl" | b"prem");
        let ids = std::iter::once(&link.from).chain(&link.to);
        if !is_known || !ids.into_iter().all(|id| used.contains(id)) {
            // Its numbers stay, because some programs do not pass over it by its length.
            file.out[link.place..link.place + 4].copy_from_slice(b"free");
        }
    }
    copy_items(file, found.get(b"iloc")?, &items, pixels, found.get(b"idat"))?;
    properties(file, found.get(b"iprp")?, main)
}

/// A line of the list that says how items belong together.
struct Link {
    name: [u8; 4],
    /// Where the name is in the file.
    place: usize,
    from: u64,
    to: Vec<u64>,
}

/// Reads and copies the list of links. It has only numbers.
fn links(file: &mut Copy<'_>, list: &Range<usize>) -> Option<Vec<Link>> {
    let mut read = Numbers::new(file.from, list);
    let size = if read.version()? == 0 { 2 } else { 4 };
    file.keep(list.start..read.at);
    let (mut links, mut left) = (Vec::new(), MAX_LINKED);
    for part in boxes(file.from, read.at..list.end)? {
        let mut read = Numbers::new(file.from, &part.body);
        let from = read.next(size)?;
        let count = read.next(2)?;
        // Before the ids are kept, because a damaged file can have millions of them.
        left = left.checked_sub(usize::try_from(count).ok()?)?;
        let to = (0..count).map(|_| read.next(size)).collect::<Option<_>>()?;
        if read.at != part.body.end {
            return None;
        }
        file.keep(part.all);
        links.push(Link { name: part.name, place: part.body.start.checked_sub(4)?, from, to });
    }
    Some(links)
}

/// The main picture and all that belongs to it: the pictures of a grid, and the layer that says how
/// transparent it is. Each link is used one time, so this is linear in their numbers.
fn parts_of(main: u64, links: &[Link]) -> HashSet<u64> {
    let mut next: HashMap<u64, Vec<u64>> = HashMap::new();
    for link in links {
        match &link.name {
            b"dimg" => next.entry(link.from).or_default().extend(&link.to),
            b"auxl" => link.to.iter().for_each(|to| next.entry(*to).or_default().push(link.from)),
            _ => {}
        }
    }
    let (mut used, mut open) = (HashSet::from([main]), vec![main]);
    while let Some(id) = open.pop() {
        for part in next.remove(&id).unwrap_or_default() {
            if used.insert(part) {
                open.push(part);
            }
        }
    }
    used
}

/// Reads the list of the items: for each id, if the main picture uses its pixels. The others keep no
/// name and no type.
fn items(
    file: &mut Copy<'_>,
    list: &Range<usize>,
    used: &HashSet<u64>,
) -> Option<HashMap<u64, bool>> {
    let mut read = Numbers::new(file.from, list);
    let size = if read.version()? == 0 { 2 } else { 4 };
    let count = read.next(size)?;
    file.keep(list.start..read.at);
    let parts = boxes(file.from, read.at..list.end)?;
    if parts.len() > MAX_ITEMS || parts.len() as u64 != count {
        return None;
    }
    let mut items = HashMap::new();
    for part in parts {
        let mut read = Numbers::new(file.from, &part.body);
        let size = match (&part.name, read.version()?) {
            (b"infe", 2) => 2,
            (b"infe", 3) => 4,
            _ => return None,
        };
        let id = read.next(size)?;
        // A number for a protection that nobody uses.
        if read.next(2)? != 0 {
            return None;
        }
        let name = read.take(4)?;
        file.keep(part.all.start..name.end);
        let has_pixels = match &file.from[name.clone()] {
            b"av01" | b"grid" if used.contains(&id) => true,
            b"av01" | b"grid" | b"Exif" | b"mime" | b"uri " | b"free" => {
                // A program would look for a picture or camera data here and find only zeros.
                file.out[name].copy_from_slice(b"free");
                false
            }
            _ => return None,
        };
        if items.insert(id, has_pixels).is_some() {
            return None;
        }
    }
    Some(items)
}

/// Copies the bytes of all items with pixels.
fn copy_items(
    file: &mut Copy<'_>,
    list: &Range<usize>,
    items: &HashMap<u64, bool>,
    pixels: &[Range<usize>],
    inner: Option<&Range<usize>>,
) -> Option<()> {
    let mut read = Numbers::new(file.from, list);
    let version = read.version()?;
    let sizes = read.next(2)?;
    let size = |shift: u32| {
        let size = usize::try_from(sizes >> shift & 0xF).ok()?;
        matches!(size, 0 | 4 | 8).then_some(size)
    };
    let (offset, length, base) = (size(12)?, size(8)?, size(4)?);
    let index = if version == 0 { 0 } else { size(0)? };
    let of_id = if version < 2 { 2 } else { 4 };
    let count = read.next(of_id)?;
    // All items together, so that many entries for the same bytes cannot cost much.
    let (mut left, mut pieces) = (file.from.len(), 0);
    let mut seen = HashMap::new();
    for _ in 0..count {
        let id = read.next(of_id)?;
        let has_pixels = *items.get(&id)?;
        let place = if version == 0 { 0 } else { read.next(2)? & 0xF };
        // The bytes are in this file.
        if read.next(2)? != 0 || seen.insert(id, ()).is_some() {
            return None;
        }
        let base = read.next(base)?;
        for _ in 0..read.next(2)? {
            pieces += 1;
            if pieces > MAX_PARTS {
                return None;
            }
            read.next(index)?;
            let from = base.checked_add(read.next(offset)?)?;
            let length = usize::try_from(read.next(length)?).ok()?;
            if !has_pixels {
                continue;
            }
            let from = usize::try_from(from).ok()?;
            let from = match place {
                0 => from,
                1 => inner?.start.checked_add(from)?,
                _ => return None,
            };
            let part = from..from.checked_add(length)?;
            // Only in a box for pixels, and never in the header or in a box that went away.
            let holds = |all: &Range<usize>| all.start <= part.start && part.end <= all.end;
            let is_good =
                if place == 0 { pixels.iter().any(holds) } else { inner.is_some_and(holds) };
            left = left.checked_sub(length)?;
            if !is_good || length == 0 {
                return None;
            }
            file.keep(part);
        }
    }
    file.keep(list.start..read.at);
    items.iter().all(|(id, has_pixels)| !has_pixels || seen.contains_key(id)).then_some(())
}

/// Copies the properties, and returns the size of the main picture.
fn properties(file: &mut Copy<'_>, list: &Range<usize>, main: u64) -> Option<(u32, u32)> {
    let mut all: Vec<([u8; 4], Range<usize>)> = Vec::new();
    let mut size = None;
    for (i, part) in boxes(file.from, list.clone())?.into_iter().enumerate() {
        match (i, &part.name) {
            (0, b"ipco") => {
                file.keep(part.start());
                for part in boxes(file.from, part.body)? {
                    if &part.name == b"auxC" {
                        // The kind of a layer is a text. After 4 bytes, only two are permitted.
                        let kind = file.from.get(part.body.start.checked_add(4)?..part.body.end)?;
                        if !ALPHA.contains(&kind) {
                            return None;
                        }
                    }
                    if PROPERTIES.contains(&&part.name) {
                        file.keep(part.all);
                    } else if &part.name == b"clap" {
                        // The size on a page would be another one.
                        return None;
                    } else {
                        file.empty(&part);
                    }
                    all.push((part.name, part.body));
                }
            }
            (1.., b"ipma") => {
                file.keep(part.all);
                let found = size_of(file.from, &part.body, &all, main)?;
                if size.is_some() && found.is_some() {
                    return None;
                }
                size = size.or(found);
            }
            _ => return None,
        }
    }
    size
}

/// Looks for the main picture in a list that gives each item its properties.
#[allow(clippy::option_option, reason = "damaged, or not in this list")]
fn size_of(
    bytes: &[u8],
    list: &Range<usize>,
    all: &[([u8; 4], Range<usize>)],
    main: u64,
) -> Option<Option<(u32, u32)>> {
    let mut read = Numbers::new(bytes, list);
    let start = read.next(4)?;
    let of_id = if start >> 24 == 0 { 2 } else { 4 };
    let (of_index, mask) = if start & 1 == 0 { (1, 0x7F) } else { (2, 0x7FFF) };
    let mut size = None;
    for _ in 0..read.next(4)? {
        let id = read.next(of_id)?;
        let (mut own, mut is_turned) = (None, false);
        for _ in 0..read.next(1)? {
            let index = usize::try_from(read.next(of_index)? & mask).ok()?;
            // Number 0 means none.
            let Some((name, body)) = index.checked_sub(1).map(|i| all.get(i)).unwrap_or_default()
            else {
                continue;
            };
            let mut read = Numbers::new(bytes, body);
            match name {
                b"ispe" => {
                    read.version()?;
                    let size = |n: u64| u32::try_from(n).ok().filter(|n| *n > 0);
                    own = Some((size(read.next(4)?)?, size(read.next(4)?)?));
                }
                b"irot" => is_turned = read.next(1)? & 1 == 1,
                _ => {}
            }
        }
        if id == main {
            let (width, height) = own?;
            size = Some(if is_turned { (height, width) } else { (width, height) });
        }
    }
    (read.at == list.end).then_some(size)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A picture of 40 x 30 pixels that lies on its side, with a transparent layer, EXIF and XMP.
    const CAMERA: &[u8] = include_bytes!("../tests/pictures/camera.avif");

    fn has(bytes: &[u8], part: &[u8]) -> bool {
        bytes.windows(part.len()).any(|window| window == part)
    }

    #[test]
    fn a_picture_keeps_its_pixels_and_loses_all_else() {
        let (clean_one, width, height) = clean(CAMERA).unwrap();
        assert_eq!((width, height, clean_one.len()), (30, 40, CAMERA.len()));
        assert!(has(CAMERA, b"GPS") && has(CAMERA, b"Exif"));
        for part in [&b"GPS"[..], b"Exif", b"xmpmeta", b"rdf", b"mime", b"Color"] {
            assert!(!has(&clean_one, part));
        }
        // The pixels are the last items of this file: 57 bytes, and 98 bytes.
        let pixels = CAMERA.len() - 57 - 98;
        assert_eq!(clean_one[pixels..], CAMERA[pixels..]);
        assert!(clean(&clean_one) == Some((clean_one.clone(), 30, 40)));

        // An unknown box, and bytes in the box for pixels that no item uses.
        let mut more = CAMERA.to_vec();
        more.extend(b"\0\0\0\x0buuidGPS\0\0\0\x0bmdatGPS");
        let (more, ..) = clean(&more).unwrap();
        assert!(!has(&more, b"GPS") && more.ends_with(b"\0\0\0\x0bmdat\0\0\0"));
        assert!(more[..CAMERA.len()] == clean_one);
    }

    /// A small picture for a preview, and one that nothing uses.
    #[test]
    fn only_the_main_picture_and_its_layer_stay() {
        let at = CAMERA.windows(4).position(|part| part == b"auxl").unwrap();
        let end = CAMERA.len();
        // The layer has the first of the last two items, or the second one.
        let (first, second) = (end - 57 - 98..end - 98, end - 98..end);
        let (first, second) = if second.len() > 57 { (first, second) } else { (second, first) };
        for name in [b"thmb", b"abcd"] {
            let mut bytes = CAMERA.to_vec();
            bytes[at..at + 4].copy_from_slice(name);
            let (new, ..) = clean(&bytes).unwrap();
            assert!(!has(&new, name) && new[at..at + 4] == *b"free");
            let gone = |part: &Range<usize>| new[part.clone()].iter().all(|byte| *byte == 0);
            let kept = |part: &Range<usize>| new[part.clone()] == CAMERA[part.clone()];
            let (first_gone, second_gone) = (gone(&first), gone(&second));
            assert!(first_gone != second_gone, "exactly one is a part of the picture");
            assert!(if first_gone { kept(&second) } else { kept(&first) });
            assert!(clean(&new).unwrap().0 == new);
        }
        // A list with too many ids is refused, also when its lines are good.
        for (lines, is_good) in [(3, true), (4, false)] {
            let line = [&b"\0\0\x17\x7Ccdsc\0\x01\x0B\xB8"[..], &[0; 6000]].concat();
            let bytes = [&[0; 4][..], &line.repeat(lines)].concat();
            let mut file = Copy { from: &bytes, out: vec![0; bytes.len()] };
            assert_eq!(links(&mut file, &(0..bytes.len())).is_some(), is_good);
        }
        // The kind of a layer cannot be another text.
        let at = CAMERA.windows(9).position(|part| part == b"auxiliary").unwrap();
        let mut bytes = CAMERA.to_vec();
        bytes[at] = b'A';
        assert!(clean(&bytes).is_none());
    }

    /// Bytes from an attacker give a picture that reads the same again, or nothing, and no panic.
    #[test]
    fn random_changes_give_a_good_picture_or_nothing() {
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        let mut good = 0;
        for _ in 0..100_000 {
            let mut bytes = CAMERA.to_vec();
            for _ in 0..=below(3) {
                let at = below(700);
                bytes[at] = [below(256), 0, 1, 255][below(4)] as u8;
            }
            bytes.truncate(bytes.len() - below(3) / 2);
            if let Some((new, width, height)) = clean(&bytes) {
                good += 1;
                assert!(clean(&new) == Some((new.clone(), width, height)));
            }
        }
        assert!(good > 1000, "{good}");
    }
}
