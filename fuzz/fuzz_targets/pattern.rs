//! Runs any pattern on any text. The parts of the input have a line end between them.
#![no_main]

use libfuzzer_sys::fuzz_target;
use lobster_core::{Fit, Pattern};

fuzz_target!(|input: &str| {
    let (text, value) = input.split_once('\n').unwrap_or((input, ""));
    let Ok(pattern) = Pattern::new(text) else { return };
    for part in pattern.explain() {
        assert!(text.get(part.range).is_some(), "a part is not in the pattern");
    }
    let Ok(fits) = pattern.fits(value) else { return };
    match pattern.test(value).unwrap() {
        Fit::Fits => assert!(fits),
        Fit::EndsEarly => assert!(!fits),
        Fit::StopsAt(at) => assert!(!fits && value.is_char_boundary(at) && at < value.len()),
    }
    let _ = pattern.condition("a", true);
});
