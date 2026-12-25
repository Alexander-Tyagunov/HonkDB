//! Finds out if bytes are a picture, from its headers. It decodes no picture.
//!
//! The bytes can come from an attacker, so the reader compares each length with the bytes that are
//! left, reserves no memory and never calls itself. What it does not understand is no picture.

/// The most parts of one file: chunks, segments and blocks. A GIF with 25 MiB needs about 100,000.
const MOST_PARTS: u32 = 200_000;

const PNG: &[u8] = b"\x89PNG\r\n\x1a\n";
const JPEG: &[u8] = b"\xFF\xD8";

/// The kinds of pictures that all browsers show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Kind {
    Png,
    Jpeg,
    Gif,
    Webp,
}

impl Kind {
    pub fn media_type(self) -> &'static str {
        match self {
            Self::Png => "image/png",
            Self::Jpeg => "image/jpeg",
            Self::Gif => "image/gif",
            Self::Webp => "image/webp",
        }
    }
}

/// A picture with one frame.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Image {
    pub kind: Kind,
    pub width: u32,
    pub height: u32,
}

/// Why nobody gets to see a file as a picture.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Refusal {
    /// The first bytes are not of one of the four kinds.
    NoPicture,
    /// It starts like a picture, but its headers are cut, wrong or unclear.
    Damaged,
    /// It has more than one frame, so two readers can show different ones.
    Animated,
}

type Step<T> = Result<T, Refusal>;
type Size = (u32, u32);

impl Image {
    /// Reads the kind from the first bytes, and the size from the main header.
    pub fn read(bytes: &[u8]) -> Step<Self> {
        let (kind, (width, height)) = if let Some(rest) = bytes.strip_prefix(PNG) {
            (Kind::Png, png(Reader::new(rest))?)
        } else if let Some(rest) = bytes.strip_prefix(JPEG) {
            (Kind::Jpeg, jpeg(Reader::new(rest))?)
        } else if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            (Kind::Gif, gif(Reader::new(&bytes[6..]))?)
        } else if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
            (Kind::Webp, webp(Reader::new(&bytes[4..]))?)
        } else {
            return Err(Refusal::NoPicture);
        };
        if width == 0 || height == 0 {
            return Err(Refusal::Damaged);
        }
        Ok(Self { kind, width, height })
    }

    /// Says if a program that opens the picture stays below these numbers.
    pub fn fits(self, side: u32, pixels: u64) -> bool {
        let all = u64::from(self.width) * u64::from(self.height);
        self.width <= side && self.height <= side && all <= pixels
    }
}

/// The bytes that are left, and the number of parts that can still come.
struct Reader<'b> {
    rest: &'b [u8],
    parts: u32,
}

impl<'b> Reader<'b> {
    fn new(rest: &'b [u8]) -> Self {
        Self { rest, parts: MOST_PARTS }
    }

    /// Counts one part. Each loop below calls it.
    fn part(&mut self) -> Step<()> {
        self.parts = self.parts.checked_sub(1).ok_or(Refusal::Damaged)?;
        Ok(())
    }

    fn take(&mut self, size: u32) -> Step<&'b [u8]> {
        let size = usize::try_from(size).map_err(|_| Refusal::Damaged)?;
        let (taken, rest) = self.rest.split_at_checked(size).ok_or(Refusal::Damaged)?;
        self.rest = rest;
        Ok(taken)
    }

    fn array<const N: usize>(&mut self) -> Step<[u8; N]> {
        let (taken, rest) = self.rest.split_first_chunk().ok_or(Refusal::Damaged)?;
        self.rest = rest;
        Ok(*taken)
    }

    fn byte(&mut self) -> Step<u8> {
        self.array::<1>().map(|[byte]| byte)
    }

    /// Two bytes with the small one first.
    fn small_16(&mut self) -> Step<u32> {
        self.array().map(|bytes| u16::from_le_bytes(bytes).into())
    }

    fn small_24(&mut self) -> Step<u32> {
        self.array().map(|[a, b, c]| u32::from_le_bytes([a, b, c, 0]))
    }

    fn small_32(&mut self) -> Step<u32> {
        self.array().map(u32::from_le_bytes)
    }

    fn large_16(&mut self) -> Step<u32> {
        self.array().map(|bytes| u16::from_be_bytes(bytes).into())
    }

    fn large_32(&mut self) -> Step<u32> {
        self.array().map(u32::from_be_bytes)
    }
}

/// Reads all chunks up to the end, because a chunk for an animation can be in each place.
fn png(mut reader: Reader<'_>) -> Step<Size> {
    let (mut size, mut has_pixels) = (None, false);
    loop {
        reader.part()?;
        let length = reader.large_32()?;
        let name = reader.array::<4>()?;
        let body = reader.take(length)?;
        // The checksum. A browser compares it.
        reader.take(4)?;
        match (&name, size) {
            (b"IHDR", None) => size = Some(png_size(Reader::new(body))?),
            (b"acTL" | b"fcTL" | b"fdAT", _) => return Err(Refusal::Animated),
            (b"IDAT", Some(_)) => has_pixels = true,
            (b"IEND", Some(size)) if has_pixels => return Ok(size),
            (b"IHDR" | b"IEND", _) | (_, None) => return Err(Refusal::Damaged),
            _ => {}
        }
    }
}

fn png_size(mut header: Reader<'_>) -> Step<Size> {
    let size = (header.large_32()?, header.large_32()?);
    // The bits of a colour, the kind of colours, the compression, the filter and the order of lines.
    match header.rest {
        [1 | 2 | 4 | 8 | 16, 0 | 2 | 3 | 4 | 6, 0, 0, 0 | 1] => Ok(size),
        _ => Err(Refusal::Damaged),
    }
}

/// Reads the segments up to the pixels. A second main header is an error, also for a browser that
/// finds it after the pixels. A small picture inside a segment has its own header, which does not count.
fn jpeg(mut reader: Reader<'_>) -> Step<Size> {
    let mut size = None;
    loop {
        reader.part()?;
        if reader.byte()? != 0xFF {
            return Err(Refusal::Damaged);
        }
        let mut marker = reader.byte()?;
        // More of these bytes can fill the place before a marker.
        while marker == 0xFF {
            reader.part()?;
            marker = reader.byte()?;
        }
        let length = reader.large_16()?.checked_sub(2).ok_or(Refusal::Damaged)?;
        let body = reader.take(length)?;
        match marker {
            0xC0..=0xC2 if size.is_none() => size = Some(jpeg_size(Reader::new(body))?),
            // The pixels start here.
            0xDA => return size.ok_or(Refusal::Damaged),
            // Tables, data of programs and comments.
            0xC4 | 0xDB | 0xDD | 0xE0..=0xEF | 0xFE => {}
            _ => return Err(Refusal::Damaged),
        }
    }
}

fn jpeg_size(mut header: Reader<'_>) -> Step<Size> {
    let bits = header.byte()?;
    let (height, width) = (header.large_16()?, header.large_16()?);
    let colours = header.byte()?;
    let is_known = bits == 8 && matches!(colours, 1 | 3 | 4);
    if is_known && header.rest.len() == usize::from(colours) * 3 {
        Ok((width, height))
    } else {
        Err(Refusal::Damaged)
    }
}

/// Reads all blocks up to the end, to count the frames.
fn gif(mut reader: Reader<'_>) -> Step<Size> {
    let (width, height) = (reader.small_16()?, reader.small_16()?);
    let flags = reader.byte()?;
    reader.take(2)?;
    colours(&mut reader, flags)?;
    let mut has_frame = false;
    loop {
        reader.part()?;
        match reader.byte()? {
            // An extension: its kind, and its blocks.
            0x21 => {
                reader.byte()?;
                blocks(&mut reader)?;
            }
            0x2C if has_frame => return Err(Refusal::Animated),
            0x2C => {
                let (left, top) = (reader.small_16()?, reader.small_16()?);
                let (across, down) = (reader.small_16()?, reader.small_16()?);
                // Some browsers make the picture larger for a frame that does not fit.
                if across == 0 || down == 0 || left + across > width || top + down > height {
                    return Err(Refusal::Damaged);
                }
                let flags = reader.byte()?;
                colours(&mut reader, flags)?;
                reader.byte()?;
                blocks(&mut reader)?;
                has_frame = true;
            }
            0x3B if has_frame => return Ok((width, height)),
            _ => return Err(Refusal::Damaged),
        }
    }
}

/// Goes over the list of colours, if the flags say that there is one.
fn colours(reader: &mut Reader<'_>, flags: u8) -> Step<()> {
    if flags & 0x80 != 0 {
        reader.take(3 << ((flags & 7) + 1))?;
    }
    Ok(())
}

/// Goes over the blocks of a GIF up to the empty one.
fn blocks(reader: &mut Reader<'_>) -> Step<()> {
    loop {
        reader.part()?;
        let size = reader.byte()?;
        if size == 0 {
            return Ok(());
        }
        reader.take(size.into())?;
    }
}

/// Reads all chunks. The size of the canvas and the one of the picture on it must be the same.
fn webp(mut reader: Reader<'_>) -> Step<Size> {
    let length = reader.small_32()?;
    let mut reader = Reader::new(reader.take(length)?);
    // The name `WEBP`, which the caller compared.
    reader.take(4)?;
    let (mut canvas, mut size) = (None, None);
    while !reader.rest.is_empty() {
        reader.part()?;
        let name = reader.array::<4>()?;
        let length = reader.small_32()?;
        let mut body = Reader::new(reader.take(length)?);
        // Each chunk starts at an even place.
        reader.take(length % 2)?;
        match &name {
            b"VP8X" if canvas.is_none() && size.is_none() => {
                let [flags, ..] = body.array::<4>()?;
                if flags & 2 != 0 {
                    return Err(Refusal::Animated);
                }
                canvas = Some((body.small_24()? + 1, body.small_24()? + 1));
            }
            b"ANIM" | b"ANMF" => return Err(Refusal::Animated),
            b"VP8 " if size.is_none() => size = Some(webp_lossy(body)?),
            b"VP8L" if size.is_none() => size = Some(webp_exact(body)?),
            b"VP8X" | b"VP8 " | b"VP8L" => return Err(Refusal::Damaged),
            _ => {}
        }
    }
    let size = size.ok_or(Refusal::Damaged)?;
    if canvas.is_some_and(|canvas| canvas != size) { Err(Refusal::Damaged) } else { Ok(size) }
}

fn webp_lossy(mut body: Reader<'_>) -> Step<Size> {
    let [flags, _, _, start @ ..] = body.array::<6>()?;
    // A picture is always a key frame, whose first bit is zero.
    if flags & 1 != 0 || start != [0x9D, 0x01, 0x2A] {
        return Err(Refusal::Damaged);
    }
    // The two highest bits only tell how to show it.
    Ok((body.small_16()? & 0x3FFF, body.small_16()? & 0x3FFF))
}

fn webp_exact(mut body: Reader<'_>) -> Step<Size> {
    let mark = body.byte()?;
    let bits = body.small_32()?;
    // The three highest bits are the version.
    if mark != 0x2F || bits >> 29 != 0 {
        return Err(Refusal::Damaged);
    }
    Ok(((bits & 0x3FFF) + 1, ((bits >> 14) & 0x3FFF) + 1))
}

/// Pictures for tests. They have correct headers and no useful pixels.
#[cfg(test)]
pub mod samples {
    pub fn png(width: u32, height: u32, more: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut out = super::PNG.to_vec();
        let mut chunk = |name: &[u8; 4], body: &[u8]| {
            out.extend(u32::try_from(body.len()).unwrap_or(u32::MAX).to_be_bytes());
            out.extend(name);
            out.extend(body);
            out.extend([0; 4]);
        };
        let size = [width.to_be_bytes(), height.to_be_bytes()].concat();
        chunk(b"IHDR", &[&size[..], &[8, 6, 0, 0, 0]].concat());
        for (name, body) in more {
            chunk(name, body);
        }
        chunk(b"IDAT", b"pixels");
        chunk(b"IEND", b"");
        out
    }

    pub fn jpeg_segment(marker: u8, body: &[u8]) -> Vec<u8> {
        let size = u16::try_from(body.len() + 2).unwrap_or(u16::MAX).to_be_bytes();
        [&[0xFF, marker][..], &size, body].concat()
    }

    pub fn jpeg(width: u16, height: u16, more: &[u8]) -> Vec<u8> {
        let ([a, b], [c, d]) = (height.to_be_bytes(), width.to_be_bytes());
        let frame = jpeg_segment(0xC0, &[8, a, b, c, d, 1, 1, 0x11, 0]);
        let scan = jpeg_segment(0xDA, &[1, 1, 0, 0, 63, 0]);
        [super::JPEG, more, &frame, &scan, b"pixels\xFF\xD9"].concat()
    }

    pub fn gif(width: u16, height: u16, frames: usize) -> Vec<u8> {
        let size = [width.to_le_bytes(), height.to_le_bytes()].concat();
        let mut out = [&b"GIF89a"[..], &size, &[0x80, 0, 0], &[0; 6]].concat();
        for _ in 0..frames {
            out.extend([0x21, 0xF9, 4, 0, 0, 0, 0, 0, 0x2C, 0, 0, 0, 0]);
            out.extend(&size);
            out.extend([0, 2, 2, 0x4C, 0x01, 0]);
        }
        out.push(0x3B);
        out
    }

    pub fn webp(chunks: &[(&[u8; 4], &[u8])]) -> Vec<u8> {
        let mut body = b"WEBP".to_vec();
        for (name, content) in chunks {
            body.extend(*name);
            body.extend(u32::try_from(content.len()).unwrap_or(u32::MAX).to_le_bytes());
            body.extend(*content);
            body.resize(body.len().next_multiple_of(2), 0);
        }
        let size = u32::try_from(body.len()).unwrap_or(u32::MAX).to_le_bytes();
        [&b"RIFF"[..], &size, &body].concat()
    }

    /// The content of a chunk `VP8 `.
    pub fn lossy(width: u16, height: u16) -> Vec<u8> {
        [&[0, 0, 0, 0x9D, 1, 0x2A][..], &width.to_le_bytes(), &height.to_le_bytes()].concat()
    }

    /// The content of a chunk `VP8X`.
    pub fn canvas(flags: u8, width: u32, height: u32) -> Vec<u8> {
        let side = |side: u32| (side - 1).to_le_bytes();
        [&[flags, 0, 0, 0][..], &side(width)[..3], &side(height)[..3]].concat()
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

    use super::samples::{canvas, gif, jpeg, jpeg_segment, lossy, png, webp};
    use super::*;

    /// One picture of each kind, with the size 40 x 30.
    fn all() -> Vec<(Kind, Vec<u8>)> {
        let exact = [&[0x2F][..], &(39_u32 | (29 << 14)).to_le_bytes()].concat();
        let (canvas, lossy) = (canvas(0, 40, 30), lossy(40, 30));
        vec![
            (Kind::Png, png(40, 30, &[(b"tEXt", b"a")])),
            (Kind::Jpeg, jpeg(40, 30, &jpeg_segment(0xE0, b"JFIF"))),
            (Kind::Gif, gif(40, 30, 1)),
            (Kind::Webp, webp(&[(b"VP8L", &exact)])),
            (Kind::Webp, webp(&[(b"VP8 ", &lossy)])),
            (Kind::Webp, webp(&[(b"VP8X", &canvas), (b"EXIF", b"abc"), (b"VP8 ", &lossy)])),
        ]
    }

    #[test]
    fn a_picture_has_the_kind_and_size_of_its_header() {
        for (kind, bytes) in all() {
            assert_eq!(Image::read(&bytes), Ok(Image { kind, width: 40, height: 30 }), "{kind:?}");
            // Other content after the end changes nothing: the kind stays the one of the first bytes.
            let both = [&bytes[..], b"<html><script>alert(1)</script>"].concat();
            assert_eq!(Image::read(&both).unwrap().kind, kind);
        }
        // Some programs fill the place before a marker.
        let filled = jpeg(40, 30, &[&[0xFF; 9][..], &jpeg_segment(0xFE, b"a")].concat());
        assert_eq!(Image::read(&filled).unwrap().width, 40);
    }

    #[test]
    fn other_content_is_no_picture() {
        for bytes in [
            &b""[..],
            b"<!doctype html><title>photo.png</title>",
            b"<svg xmlns=\"http://www.w3.org/2000/svg\"/>",
            b"%PDF-1.7",
            b"\0\0\0\x18ftypheic",
            b"BM",
            b"RIFF\x04\0\0\0WAVE",
            b"GIF88a",
            b" \x89PNG\r\n\x1a\n",
        ] {
            assert_eq!(Image::read(bytes), Err(Refusal::NoPicture), "{bytes:?}");
        }
    }

    #[test]
    fn a_picture_with_frames_is_animated() {
        let lossy = lossy(40, 30);
        for bytes in [
            gif(40, 30, 2),
            gif(40, 30, 1000),
            png(40, 30, &[(b"acTL", &[0; 8])]),
            png(40, 30, &[(b"fcTL", &[0; 26])]),
            webp(&[(b"VP8X", &canvas(2, 40, 30)), (b"VP8 ", &lossy)]),
            // The flag says that there is no animation.
            webp(&[(b"VP8X", &canvas(0, 40, 30)), (b"ANMF", &lossy)]),
            webp(&[(b"VP8 ", &lossy), (b"ANIM", &[0; 6])]),
        ] {
            assert_eq!(Image::read(&bytes), Err(Refusal::Animated), "{bytes:?}");
        }
    }

    #[test]
    fn an_unclear_header_is_damaged() {
        let frame = |bytes: &[u8]| jpeg_segment(0xC0, bytes);
        let large = [8, 0xFF, 0xFF, 0xFF, 0xFF, 1, 1, 0x11, 0];
        let lossy = lossy(40, 30);
        let mut wide = gif(40, 30, 1);
        // The width of the only frame, after 13 bytes, 6 for the colours, 8 and 5.
        wide[32] = 41;
        for (what, bytes) in [
            ("no width", png(0, 30, &[])),
            ("no height", jpeg(40, 0, b"")),
            ("no size", gif(0, 0, 1)),
            ("no frame", gif(40, 30, 0)),
            ("a frame that is too wide", wide),
            ("two headers", png(40, 30, &[(b"IHDR", &[0; 13])])),
            ("two frames", jpeg(40, 30, &frame(&large))),
            ("a frame without colours", jpeg(40, 30, &frame(&large[..5]))),
            ("a frame of a kind that no browser reads", jpeg(40, 30, &jpeg_segment(0xC3, &large))),
            ("a segment of length 1", jpeg(40, 30, &[0xFF, 0xE0, 0, 1])),
            ("no segment", jpeg(40, 30, b"text")),
            ("two pictures", webp(&[(b"VP8 ", &lossy), (b"VP8 ", &lossy)])),
            ("another canvas", webp(&[(b"VP8X", &canvas(0, 41, 30)), (b"VP8 ", &lossy)])),
            ("only a canvas", webp(&[(b"VP8X", &canvas(0, 40, 30))])),
            ("nothing", webp(&[])),
        ] {
            assert_eq!(Image::read(&bytes), Err(Refusal::Damaged), "{what}");
        }
    }

    /// The small picture in a segment is smaller than the main one, or the other way round.
    #[test]
    fn a_picture_in_a_segment_does_not_count() {
        let inside = jpeg_segment(0xE1, &jpeg(1, 1, b""));
        assert_eq!(Image::read(&jpeg(9000, 9000, &inside)).unwrap().width, 9000);
    }

    #[test]
    fn a_limit_is_for_each_side_and_for_all_pixels() {
        let fits = |width, height| Image { kind: Kind::Png, width, height }.fits(100, 5000);
        assert!(fits(100, 50) && fits(1, 100));
        assert!(!fits(100, 51) && !fits(101, 1) && !fits(1, 101) && !fits(u32::MAX, u32::MAX));
        let huge = Image::read(&png(u32::MAX, u32::MAX, &[])).unwrap();
        assert!(!huge.fits(u32::MAX, u64::MAX / 2));
    }

    #[test]
    fn a_cut_file_is_damaged_or_has_the_same_size() {
        for (kind, bytes) in all() {
            for end in 0..bytes.len() {
                let found = Image::read(&bytes[..end]);
                // The pixels of a JPEG have no length, so only its headers are complete.
                let is_good = kind == Kind::Jpeg && found == Image::read(&bytes);
                assert!(is_good || found.is_err(), "{kind:?} {end}: {found:?}");
            }
        }
    }

    /// The numbers are the same in each run, so a failure comes again.
    #[test]
    fn random_changes_cause_no_panic() {
        let mut state = 1_u64;
        let mut next = |most: usize| {
            state = state.wrapping_mul(6_364_136_223_846_793_005).wrapping_add(1);
            usize::try_from(state >> 33).unwrap() % most
        };
        for (kind, bytes) in all() {
            for _ in 0..20_000 {
                let mut bytes = bytes.clone();
                for _ in 0..=next(4) {
                    let at = next(bytes.len());
                    bytes[at] = [0, 1, 0x7F, 0x80, 0xFF, next(256) as u8][next(6)];
                }
                bytes.truncate(bytes.len() - next(4));
                if let Ok(image) = Image::read(&bytes) {
                    assert!(image.width > 0 && image.height > 0, "{kind:?}");
                }
            }
        }
    }

    #[test]
    fn many_parts_end() {
        let mut many = gif(40, 30, 1);
        many.pop();
        many.extend([0x21_u8, 0xFE, 0].repeat(MOST_PARTS as usize));
        assert_eq!(Image::read(&many), Err(Refusal::Damaged));
        let filled = jpeg(40, 30, &vec![0xFF; MOST_PARTS as usize + 1]);
        assert_eq!(Image::read(&filled), Err(Refusal::Damaged));
    }
}
