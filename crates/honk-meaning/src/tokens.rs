//! Cuts a text into the parts that the model knows, as in its training. Only one thing is different: each
//! sign is a word of its own, such as the last one of `12€`. In the training, this whole word was unknown.

use std::collections::HashMap;

const UNKNOWN: u16 = 100;
const START: u16 = 101;
const END: u16 = 102;
/// A longer word is unknown.
const MAX_WORD: usize = 100;
/// The small letters with a mark from U+00E0 to U+017E, each one after the letter without it.
const MARKED: &str = "aàáâãäåāăą cçćĉċč dď eèéêëēĕėęě gĝğġģ hĥ iìíîïĩīĭį jĵ kķ lĺļľ nñńņň oòóôõöōŏő rŕŗř \
     sśŝşš tţť uùúûüũūŭůűų wŵ yýÿŷ zźżž";

/// The parts and their numbers.
pub struct Vocabulary {
    /// The parts at the start of a word, and the ones after it.
    first: HashMap<&'static str, u16>,
    next: HashMap<&'static str, u16>,
    marked: HashMap<char, char>,
}

impl Vocabulary {
    /// Reads one part in each line. The number of a part is the number of its line.
    pub fn read(names: &'static str) -> Self {
        let (mut first, mut next) = (HashMap::new(), HashMap::new());
        for (name, number) in names.lines().zip(0..) {
            match name.strip_prefix("##") {
                Some(name) if !name.is_empty() => next.insert(name, number),
                _ => first.insert(name, number),
            };
        }
        let groups = MARKED.split_whitespace().filter_map(|group| {
            let mut letters = group.chars();
            Some((letters.next()?, letters))
        });
        let marked = groups.flat_map(|(plain, marked)| marked.map(move |letter| (letter, plain)));
        Self { first, next, marked: marked.collect() }
    }

    /// The numbers of the parts of a text, with the signs for its start and its end. The text loses what
    /// is after `most` parts.
    pub fn tokens(&self, text: &str, most: usize) -> Vec<u16> {
        let mut tokens = vec![START];
        let mut word = String::new();
        // The space ends the last word.
        for letter in text.chars().chain([' ']) {
            if tokens.len() >= most {
                break;
            }
            if letter.is_alphanumeric() && !is_alone(letter) {
                for small in letter.to_lowercase().filter(|small| !is_mark(*small)) {
                    word.push(self.marked.get(&small).copied().unwrap_or(small));
                }
            } else if !is_mark(letter) && !letter.is_control() || letter.is_whitespace() {
                self.add(&word, &mut tokens);
                word.clear();
                if !letter.is_whitespace() {
                    self.add(letter.encode_utf8(&mut [0; 4]), &mut tokens);
                }
            }
        }
        tokens.truncate(most - 1);
        tokens.push(END);
        tokens
    }

    /// Adds the parts of one word: always the longest one that the model knows.
    fn add(&self, word: &str, tokens: &mut Vec<u16>) {
        let before = tokens.len();
        let mut rest = word;
        if word.len() > MAX_WORD {
            tokens.push(UNKNOWN);
            return;
        }
        while !rest.is_empty() {
            let names = if rest.len() == word.len() { &self.first } else { &self.next };
            let ends = rest.char_indices().map(|(at, letter)| at + letter.len_utf8()).rev();
            let Some((end, token)) =
                ends.into_iter().find_map(|end| Some((end, *names.get(&rest[..end])?)))
            else {
                tokens.truncate(before);
                tokens.push(UNKNOWN);
                return;
            };
            tokens.push(token);
            rest = &rest[end..];
        }
    }
}

/// A mark on the letter before it.
fn is_mark(letter: char) -> bool {
    matches!(letter, '\u{300}'..='\u{36f}')
}

/// Each sign of Chinese is a word.
fn is_alone(letter: char) -> bool {
    matches!(letter, '\u{3400}'..='\u{4dbf}' | '\u{4e00}'..='\u{9fff}' | '\u{f900}'..='\u{faff}' | '\u{20000}'..='\u{323af}')
}

/// Whether a text has letters and at least half of them are Latin.
pub fn is_latin(text: &str) -> bool {
    let (mut latin, mut others) = (0, 0);
    for letter in text.chars().filter(|letter| letter.is_alphabetic()) {
        if letter <= '\u{24f}' { latin += 1 } else { others += 1 }
    }
    latin > 0 && latin >= others
}
