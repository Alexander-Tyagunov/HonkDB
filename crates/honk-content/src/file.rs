//! Makes a file ready for the public site: a picture without the data of its camera, a font, or any
//! other file, which goes out as it is.
//!
//! What a file is depends only on its bytes. So the same content always gives the same public file, and
//! a photo cannot go out as another file with all its data.
//!
//! **Another file always has the ending `bin`.** A host gives the ending of a file to browsers as its
//! type. With `html` or `svg`, a page that somebody uploaded would run as a part of the website.
//!
//! A photo often has the place and the time where it was made, and some have a short film behind the
//! picture. This module writes a new file with only the parts that a browser needs. It decodes no
//! pixels, so the picture stays exactly the same.
//!
//! [`Image::read`] looks at the file first, so a broken one does not come here.

use honk_core::Result;

use crate::avif::clean;
use crate::definition::wrong;
use crate::image::{Image, Kind, Refusal};

const PNG_START: usize = 8;
/// The most pixels of a side, and of the picture.
const MAX_SIDE: u32 = 16_384;
const MAX_PIXELS: u64 = 100_000_000;
/// The ending of a file that is no picture and no font.
pub(crate) const OTHER: &str = "bin";
/// The most bytes of such a file. An upload to the server has the same limit.
const MAX_OTHER: usize = 25 << 20;
/// The tag of the EXIF data that says how to turn the picture.
const ORIENTATION: u16 = 0x0112;

/// A file for the site.
#[derive(Debug, PartialEq, Eq)]
pub(crate) struct Public {
    pub ending: &'static str,
    pub media_type: &'static str,
    /// 0 for a file that is no picture.
    pub width: u32,
    pub height: u32,
    pub content: Vec<u8>,
}

/// Reads a file, and makes the one for the site.
pub(crate) fn read_file(bytes: &[u8]) -> Result<Public> {
    if bytes.starts_with(b"wOF2") {
        return Ok(font(bytes).ok_or_else(|| wrong("the font is damaged"))?);
    }
    if is_avif(bytes) {
        let damaged = || {
            wrong("the picture is damaged, or has parts that the site does not take")
                .hint("save it again as one picture, without a gain map and without a crop")
        };
        let (content, width, height) = clean(bytes).ok_or_else(damaged)?;
        check_size(width, height)?;
        return Ok(Public { ending: "avif", media_type: "image/avif", width, height, content });
    }
    if !is_picture(bytes) {
        return other(bytes);
    }
    let image = Image::read(bytes).map_err(|refusal| match refusal {
        Refusal::NoPicture => wrong("the site does not take this kind of picture or film")
            .hint("change a picture to PNG, JPEG, WebP or AVIF"),
        Refusal::Damaged => wrong("the picture is damaged"),
        Refusal::Animated => wrong("the picture has several frames").hint("use one with one frame"),
    })?;
    check_size(image.width, image.height)?;
    let (mut width, mut height) = (image.width, image.height);
    let damaged = || wrong("the picture is damaged");
    let (ending, content) = match image.kind {
        Kind::Png => ("png", png(bytes).ok_or_else(damaged)?),
        Kind::Webp => ("webp", webp(bytes).ok_or_else(damaged)?),
        Kind::Jpeg => {
            let (content, turn) = jpeg(bytes).ok_or_else(damaged)?;
            if turn >= 5 {
                // The picture lies on its side.
                (width, height) = (height, width);
            }
            ("jpg", content)
        }
        Kind::Gif => {
            return Err(wrong("the site takes no GIF").hint("change it to PNG or WebP").into());
        }
    };
    Ok(Public { ending, media_type: image.kind.media_type(), width, height, content })
}

fn check_size(width: u32, height: u32) -> Result<()> {
    if width <= MAX_SIDE && height <= MAX_SIDE && u64::from(width) * u64::from(height) <= MAX_PIXELS
    {
        return Ok(());
    }
    let error = format!("the picture is larger than {MAX_SIDE} pixels, or than 100 megapixels");
    Err(wrong(error).hint("make it smaller").into())
}

/// The formats in the first box of a file, when it starts as the pictures of new telephones do.
fn brands(bytes: &[u8]) -> impl Iterator<Item = &[u8]> {
    let length = bytes.first_chunk().map_or(0, |length| u32::from_be_bytes(*length));
    let is_there = bytes.get(4..8) == Some(b"ftyp");
    let end = usize::try_from(length).unwrap_or(0).min(bytes.len()).min(256);
    let list = bytes.get(8..end).filter(|_| is_there).unwrap_or_default();
    list.as_chunks::<4>().0.iter().map(<[u8; 4]>::as_slice)
}

fn is_avif(bytes: &[u8]) -> bool {
    brands(bytes).any(|brand| matches!(brand, b"avif" | b"avis"))
}

/// Returns `true` for the start of a picture or a film, also when the site does not take it or it is
/// damaged. Such a file can have the data of a camera, so it never goes out as it is: otherwise a small
/// damage would be the way around the cleaning.
fn is_picture(bytes: &[u8]) -> bool {
    /// PNG, JPEG, GIF, TIFF and the raw files of cameras, JPEG XL, WebP and AVI, Photoshop, and Matroska films.
    const STARTS: [&[u8]; 17] = [
        b"\x89PNG",
        b"\xFF\xD8",
        b"GIF8",
        b"II*\0",
        b"MM\0*",
        b"II+\0",
        b"MM\0+",
        b"IIU\0",
        b"IIRO",
        b"MMOR",
        b"FUJIFILM",
        b"FOVb",
        b"\xFF\x0A",
        b"RIFF",
        b"8BPS",
        b"\x1A\x45\xDF\xA3",
        b"OggS",
    ];
    /// The first box of a film, HEIF, AVIF, JPEG XL and JPEG 2000. Its length is before the name.
    const BOXES: [&[u8]; 7] = [b"ftyp", b"moov", b"mdat", b"wide", b"skip", b"JXL ", b"jP  "];
    // "BM" alone could be the start of a normal text.
    let is_bmp = bytes.starts_with(b"BM") && bytes.get(6..10) == Some(&[0; 4]);
    is_bmp
        || STARTS.iter().any(|start| bytes.starts_with(start))
        || bytes.get(4..8).is_some_and(|name| BOXES.contains(&name))
}

/// A file that the site gives out exactly as somebody uploaded it.
fn other(bytes: &[u8]) -> Result<Public> {
    if bytes.is_empty() {
        return Err(wrong("the file is empty").into());
    }
    if bytes.len() > MAX_OTHER {
        return Err(wrong(format!("the file has more than {} MB", MAX_OTHER >> 20)).into());
    }
    Ok(Public {
        ending: OTHER,
        media_type: "application/octet-stream",
        width: 0,
        height: 0,
        content: bytes.to_vec(),
    })
}

fn font(bytes: &[u8]) -> Option<Public> {
    let length = u32::from_be_bytes(*bytes.get(8..)?.first_chunk()?);
    (usize::try_from(length).ok()? == bytes.len()).then(|| Public {
        ending: "woff2",
        media_type: "font/woff2",
        width: 0,
        height: 0,
        content: bytes.to_vec(),
    })
}

/// Keeps the chunks that change the picture. All chunks with texts, times and camera data go away, and
/// also ones that this list does not know.
fn png(bytes: &[u8]) -> Option<Vec<u8>> {
    const KEPT: [&[u8; 4]; 12] = [
        b"IHDR", b"PLTE", b"IDAT", b"IEND", b"tRNS", b"gAMA", b"cHRM", b"sRGB", b"iCCP", b"cICP",
        b"sBIT", b"pHYs",
    ];
    let (start, mut rest) = bytes.split_at_checked(PNG_START)?;
    let mut out = start.to_vec();
    loop {
        let length = usize::try_from(u32::from_be_bytes(*rest.first_chunk()?)).ok()?;
        // The length, the name, the body and the checksum.
        let (chunk, after) = rest.split_at_checked(length.checked_add(12)?)?;
        let name: &[u8; 4] = chunk[4..8].try_into().ok()?;
        if KEPT.contains(&name) {
            out.extend_from_slice(chunk);
        }
        if name == b"IEND" {
            // Bytes behind the end are no part of the picture.
            return Some(out);
        }
        rest = after;
    }
}

/// Keeps the tables and the pixels. Of the camera data, only the direction of the picture stays.
fn jpeg(bytes: &[u8]) -> Option<(Vec<u8>, u16)> {
    let mut out = vec![0xFF, 0xD8];
    let mut rest = bytes.get(2..)?;
    let mut turn = 1;
    let mut has_turn = false;
    loop {
        while rest.first() == Some(&0xFF) && rest.get(1) == Some(&0xFF) {
            rest = &rest[1..];
        }
        let marker = *rest.get(1).filter(|_| rest[0] == 0xFF)?;
        if marker == 0xD9 {
            out.extend_from_slice(&[0xFF, 0xD9]);
            return Some((out, turn));
        }
        let length = usize::from(u16::from_be_bytes(*rest.get(2..)?.first_chunk()?));
        let (segment, after) = rest.split_at_checked(length.checked_add(2)?)?;
        let body = segment.get(4..)?;
        rest = after;
        let is_kept = match marker {
            // The pixels and the tables.
            0xC0..=0xC2 | 0xC4 | 0xDA | 0xDB | 0xDD => true,
            // How to read the pixels, and the colors.
            0xE0 if body.starts_with(b"JFIF\0") => {
                // A small picture can follow, which shows also what somebody cut away later. So only the
                // version and the shape of a pixel stay.
                out.extend_from_slice(b"\xFF\xE0\0\x10");
                out.extend_from_slice(body.get(..12)?);
                out.extend_from_slice(&[0, 0]);
                false
            }
            0xE2 => body.starts_with(b"ICC_PROFILE\0"),
            0xEE if body.starts_with(b"Adobe") => {
                // The last one of these bytes says how to read the colors.
                out.extend_from_slice(b"\xFF\xEE\0\x0E");
                out.extend_from_slice(body.get(..12)?);
                false
            }
            0xE1 if body.starts_with(b"Exif\0\0") && !has_turn => {
                has_turn = true;
                turn = orientation(&body[6..]).unwrap_or(1);
                if turn != 1 {
                    out.extend_from_slice(&only_orientation(turn));
                }
                false
            }
            0xE0..=0xEF | 0xFE => false,
            _ => return None,
        };
        if is_kept {
            out.extend_from_slice(segment);
        }
        if marker == 0xDA {
            let end = end_of_pixels(rest)?;
            out.extend_from_slice(&rest[..end]);
            rest = &rest[end..];
        }
    }
}

/// The place of the next marker. In the pixels, `FF` comes before `00` or before one of 8 marks for a
/// new start.
fn end_of_pixels(bytes: &[u8]) -> Option<usize> {
    bytes.windows(2).position(|pair| pair[0] == 0xFF && !matches!(pair[1], 0 | 0xD0..=0xD7 | 0xFF))
}

/// Reads how to turn the picture, 1 to 8.
fn orientation(tiff: &[u8]) -> Option<u16> {
    let is_little = match tiff.get(..4)? {
        b"II*\0" => true,
        b"MM\0*" => false,
        _ => return None,
    };
    let short = |at: usize| {
        let bytes = *tiff.get(at..)?.first_chunk()?;
        Some(if is_little { u16::from_le_bytes(bytes) } else { u16::from_be_bytes(bytes) })
    };
    let bytes = *tiff.get(4..)?.first_chunk()?;
    let start = if is_little { u32::from_le_bytes(bytes) } else { u32::from_be_bytes(bytes) };
    let start = usize::try_from(start).ok()?;
    // Each entry has 12 bytes: the tag, the type, the number of values, and the value.
    let entry = |i: usize| start.checked_add(2 + i * 12);
    let at =
        (0..short(start)?.into()).map_while(entry).find(|at| short(*at) == Some(ORIENTATION))?;
    short(at.checked_add(8)?).filter(|turn| (1..=8).contains(turn))
}

/// The smallest EXIF segment: one entry with the direction.
fn only_orientation(turn: u16) -> Vec<u8> {
    let [high, low] = turn.to_be_bytes();
    let mut out = b"\xFF\xE1\0\x22Exif\0\0MM\0*\0\0\0\x08\0\x01\x01\x12\0\x03\0\0\0\x01".to_vec();
    out.extend_from_slice(&[high, low, 0, 0, 0, 0, 0, 0]);
    out
}

/// Keeps the pixels, the transparency and the colors.
fn webp(bytes: &[u8]) -> Option<Vec<u8>> {
    /// The bits in the header for camera data, XMP data and an animation.
    const DROPPED: u8 = 0x08 | 0x04 | 0x02;
    let length = usize::try_from(u32::from_le_bytes(*bytes.get(4..)?.first_chunk()?)).ok()?;
    let mut rest = bytes.get(12..length.checked_add(8)?)?;
    let mut out = b"RIFF\0\0\0\0WEBP".to_vec();
    while !rest.is_empty() {
        let length = usize::try_from(u32::from_le_bytes(*rest.get(4..)?.first_chunk()?)).ok()?;
        let (chunk, after) = rest.split_at_checked(length.checked_add(8 + length % 2)?)?;
        let start = out.len();
        if matches!(&chunk[..4], b"VP8X" | b"VP8 " | b"VP8L" | b"ALPH" | b"ICCP") {
            out.extend_from_slice(chunk);
        }
        if chunk.starts_with(b"VP8X") {
            *out.get_mut(start + 8)? &= !DROPPED;
        }
        rest = after;
    }
    let length = u32::try_from(out.len() - 8).ok()?;
    out[4..8].copy_from_slice(&length.to_le_bytes());
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::image::samples;

    const SECRET: &[u8] = b"GPS 52.5200 13.4050";

    fn has(bytes: &[u8], part: &[u8]) -> bool {
        bytes.windows(part.len()).any(|window| window == part)
    }

    /// A small EXIF with a direction, a place and either order of bytes.
    fn exif(turn: u16, is_little: bool) -> Vec<u8> {
        let short = |n: u16| if is_little { n.to_le_bytes() } else { n.to_be_bytes() };
        let long = |n: u32| if is_little { n.to_le_bytes() } else { n.to_be_bytes() };
        let mut out = b"Exif\0\0".to_vec();
        out.extend(if is_little { b"II*\0" } else { b"MM\0*" });
        out.extend(long(8));
        out.extend(short(2));
        for (tag, value) in [(0x010F, 9), (ORIENTATION, turn)] {
            out.extend(short(tag));
            out.extend(short(3));
            out.extend(long(1));
            out.extend(short(value));
            out.extend([0, 0]);
        }
        out.extend(long(0));
        out.extend(SECRET);
        out
    }

    #[test]
    fn a_public_picture_has_no_data_of_the_camera() {
        let mut png = samples::png(
            4,
            3,
            &[(b"tEXt", SECRET), (b"eXIf", SECRET), (b"gAMA", b"\0\0\0\x01"), (b"zzZz", SECRET)],
        );
        png.extend(SECRET);
        let public = read_file(&png).unwrap();
        assert!(!has(&public.content, SECRET) && has(&public.content, b"gAMA"));
        assert_eq!(public.content, samples::png(4, 3, &[(b"gAMA", b"\0\0\0\x01")]));

        let webp = samples::webp(&[
            (b"VP8X", &samples::canvas(0x0C, 4, 3)),
            (b"VP8 ", &samples::lossy(4, 3)),
            (b"EXIF", SECRET),
            (b"XMP ", SECRET),
        ]);
        let public = read_file(&webp).unwrap();
        assert_eq!(
            public.content,
            samples::webp(&[
                (b"VP8X", &samples::canvas(0, 4, 3)),
                (b"VP8 ", &samples::lossy(4, 3))
            ])
        );

        for (turn, is_little) in [(1, true), (3, false), (6, true), (8, false)] {
            let mut parts = samples::jpeg_segment(0xE1, &exif(turn, is_little));
            parts.extend(samples::jpeg_segment(
                0xE1,
                b"http://ns.adobe.com/xap/1.0/\0GPS 52.5200 13.4050",
            ));
            parts.extend(samples::jpeg_segment(0xFE, SECRET));
            let small = [&b"JFIF\0\x01\x01\0\0\x01\0\x01\x02\x01"[..], b"GPSGPS"].concat();
            parts.extend(samples::jpeg_segment(0xE0, &small));
            parts.extend(samples::jpeg_segment(0xEE, b"Adobe\0\x64\0\0\0\0\x01GPS"));
            let mut jpeg = samples::jpeg(40, 30, &parts);
            jpeg.truncate(jpeg.len() - b"pixels\xFF\xD9".len());
            jpeg.extend(b"\x12\xFF\0\x34\xFF\xD0\x56\xFF\xD9");
            jpeg.extend(SECRET);
            let public = read_file(&jpeg).unwrap();
            assert!(!has(&public.content, b"GPS"));
            assert!(has(&public.content, b"\0\x10JFIF\0\x01\x01\0\0\x01\0\x01\0\0\xFF"));
            assert!(has(&public.content, b"\0\x0EAdobe\0\x64\0\0\0\0\x01\xFF"));
            assert!(public.content.ends_with(b"\x12\xFF\0\x34\xFF\xD0\x56\xFF\xD9"));
            assert_eq!((public.width, public.height), if turn > 4 { (30, 40) } else { (40, 30) });
            assert_eq!(has(&public.content, b"Exif"), turn != 1);
            // The new file has the same direction, and a second time changes nothing.
            assert_eq!(read_file(&public.content).unwrap(), public);
        }
    }

    #[test]
    fn other_files_and_damaged_ones_are_refused() {
        let font = b"wOF2\0\x01\0\0\0\0\0\x10abcd".to_vec();
        assert_eq!(read_file(&font).unwrap().ending, "woff2");
        assert!(read_file(&font[..15]).is_err());
        for bytes in [
            samples::gif(4, 3, 1),
            samples::png(20_000, 1, &[]),
            b"\x89PNG".to_vec(),
            b"II*\0a photo".to_vec(),
            b"\0\0\0\x18ftypheic\0\0\0\0mif1heic".to_vec(),
            b"\0\0\0\x18ftypmif1\0\0\0\0mif1avif".to_vec(),
            b"\0\0\0\x18ftypisom\0\0\0\0isommp42".to_vec(),
            b"RIFF\x04\0\0\0WAVE".to_vec(),
            b"BM\x46\0\0\0\0\0\0\0\x36\0\0\0".to_vec(),
            b"\x1A\x45\xDF\xA3webm".to_vec(),
            // A picture with a small damage.
            samples::jpeg(40, 30, &[])[..20].to_vec(),
            Vec::new(),
            vec![b'a'; MAX_OTHER + 1],
        ] {
            assert!(read_file(&bytes).is_err());
        }
    }

    /// Nothing in the file can choose another ending.
    #[test]
    fn a_file_that_is_no_picture_goes_out_as_it_is_and_never_as_a_page() {
        for bytes in [
            &b"<!doctype html><script>x</script>"[..],
            b"<svg xmlns='http://www.w3.org/2000/svg' onload='x'/>",
            b"glTF\x02\0\0\0",
            b"BMI,Name\n21,Ada\n",
            b"%PDF-1.7",
            b"\0",
        ] {
            let public = read_file(bytes).unwrap();
            assert_eq!((public.ending, public.media_type), ("bin", "application/octet-stream"));
            assert_eq!(public.content, bytes);
        }
        let avif = read_file(include_bytes!("../tests/pictures/camera.avif")).unwrap();
        assert_eq!((avif.ending, avif.width, avif.height), ("avif", 30, 40));
    }

    /// Bytes from an attacker give an error or a picture that reads the same again, and no panic.
    #[test]
    fn random_changes_give_a_good_picture_or_an_error() {
        let mut parts = samples::jpeg_segment(0xE1, &exif(6, true));
        parts.extend(samples::jpeg_segment(0xFE, SECRET));
        let mut jpeg = samples::jpeg(40, 30, &parts);
        jpeg.extend(b"\x12\xFF\0\x34\xFF\xD9");
        let webp = samples::webp(&[
            (b"VP8X", &samples::canvas(8, 4, 3)),
            (b"VP8 ", &samples::lossy(4, 3)),
            (b"EXIF", SECRET),
        ]);
        let files = [jpeg, webp, samples::png(4, 3, &[(b"tEXt", SECRET)])];
        let mut state = 0x2545_F491_4F6C_DD1D_u64;
        let mut below = |n: usize| {
            state ^= state << 13;
            state ^= state >> 7;
            state ^= state << 17;
            (state % n as u64) as usize
        };
        for i in 0..60_000 {
            let mut bytes = files[i % files.len()].clone();
            for _ in 0..=below(3) {
                let at = below(bytes.len());
                bytes[at] = below(256) as u8;
            }
            bytes.truncate(bytes.len() - below(3));
            if let Ok(public) = read_file(&bytes) {
                let again = read_file(&public.content).unwrap();
                assert_eq!(again, public);
            }
        }
    }
}
