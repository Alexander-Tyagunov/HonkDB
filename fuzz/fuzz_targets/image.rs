//! Reads any bytes as a picture. The reader must end, never panic, and give the same answer again.
#![no_main]

use libfuzzer_sys::fuzz_target;

// The command has no library, and this file needs only `std`.
#[path = "../../crates/lobster-cli/src/image.rs"]
mod image;

use image::Image;

/// The inputs of the fuzzer rarely have the right first bytes, so each one is also tried behind these.
const STARTS: [&[u8]; 6] = [
    b"",
    b"\x89PNG\r\n\x1a\n\0\0\0\rIHDR",
    b"\xff\xd8\xff",
    b"GIF89a",
    b"RIFF\0\0\0\0WEBPVP8 ",
    b"RIFF\0\0\0\0WEBPVP8X",
];

fuzz_target!(|bytes: &[u8]| {
    for start in STARTS {
        let mut file = [start, bytes].concat();
        if start.starts_with(b"RIFF") {
            // Without the right size, the reader stops at once.
            let size = u32::try_from(file.len() - 8).unwrap();
            file[4..8].copy_from_slice(&size.to_le_bytes());
        }
        let found = Image::read(&file);
        assert_eq!(found, Image::read(&file));
        let Ok(image) = found else { continue };
        assert!(image.width > 0 && image.height > 0, "{image:?}");
        assert!(image.fits(u32::MAX, u64::MAX) && !image.fits(image.width - 1, u64::MAX));
        assert!(image.kind.media_type().starts_with("image/"));
    }
});
