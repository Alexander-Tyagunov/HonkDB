//! Reads text files: the encoding and the separator are different from program to program.

use encoding_rs::{Encoding, UTF_8, WINDOWS_1252};
use serde_json::Value as Json;

use crate::error::{Error, Result};
use crate::source::check_size;
use crate::tab::Tab;

const SEPARATORS: [u8; 4] = *b",;\t|";
/// The lines that decide about the separator.
const SAMPLE: usize = 100;

/// Decodes a file. A byte order mark tells the encoding. Without one, it is UTF-8, or the encoding
/// of older programs for Windows.
pub fn decode(bytes: Vec<u8>) -> Result<String> {
    if let Some((encoding, _)) = Encoding::for_bom(&bytes)
        && encoding != UTF_8
    {
        let (text, _, has_errors) = encoding.decode(&bytes);
        if has_errors {
            let error = format!("the file is not valid {}", encoding.name());
            return Err(Error::Content(error));
        }
        return Ok(text.into_owned());
    }
    match String::from_utf8(bytes) {
        Ok(mut text) => {
            // Some programs write a byte order mark before the first name.
            if text.starts_with('\u{feff}') {
                text.drain(..'\u{feff}'.len_utf8());
            }
            Ok(text)
        }
        Err(error) => {
            let bytes = error.into_bytes();
            if bytes.contains(&0) {
                return Err(Error::Content("this is not a text file".into()));
            }
            Ok(WINDOWS_1252.decode_without_bom_handling(&bytes).0.into_owned())
        }
    }
}

/// Reads all lines of a CSV file.
pub fn read_csv(name: String, bytes: Vec<u8>, separator: Option<u8>) -> Result<Tab> {
    let text = decode(bytes)?;
    let separator = separator.unwrap_or_else(|| find_separator(&text));
    let mut rows: Vec<Vec<Json>> = Vec::new();
    let mut cells = 0;
    let cell = |text: &str| if text.is_empty() { Json::Null } else { Json::from(text) };
    for record in reader(&text, separator).records() {
        let record = record?;
        // A line has any number of cells here, so this counts them one by one.
        cells += record.len();
        check_size(1, cells)?;
        rows.push(record.iter().map(cell).collect());
    }
    Ok(Tab::of_text(name, rows, separator))
}

fn reader(text: &str, separator: u8) -> csv::Reader<&[u8]> {
    let mut builder = csv::ReaderBuilder::new();
    builder.has_headers(false).flexible(true).delimiter(separator);
    builder.from_reader(text.as_bytes())
}

/// Takes the separator that gives the most lines the same number of cells.
fn find_separator(text: &str) -> u8 {
    let score = |separator: &u8| {
        let lines = reader(text, *separator).into_records().take(SAMPLE);
        let lengths: Vec<usize> =
            lines.map_while(|line| line.ok().map(|line| line.len())).collect();
        let usual = usual_length(&lengths);
        let same = lengths.iter().filter(|length| **length == usual).count();
        // One cell in each line means that the separator is not in the file.
        if usual < 2 { (0, 0) } else { (same, usual) }
    };
    // The first one wins when two are equal.
    SEPARATORS.into_iter().rev().max_by_key(score).unwrap_or(b',')
}

/// The most frequent number of cells. Of two that are equal, it is the larger one.
pub fn usual_length(lengths: &[usize]) -> usize {
    let count = |length: usize| lengths.iter().filter(|other| **other == length).count();
    lengths.iter().copied().max_by_key(|length| (count(*length), *length)).unwrap_or_default()
}
