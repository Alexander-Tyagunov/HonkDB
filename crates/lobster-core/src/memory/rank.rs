//! Finds the notes that fit some words best.
//!
//! The rank is BM25 (Robertson and Zaragoza, 2009) with the parameters k1 = 0.9 and b = 0.4, and with
//! an IDF that is never negative, because a memory can have very few notes. It counts only
//! the notes that the client can see. So a rank never depends on another one: statistics over hidden
//! texts would tell about them.
//!
//! Two words also fit when only their ends are different, such as `refund` and `refunds`. This needs no
//! rules for a language. `docs/memory.md` has the measurements for these choices.

/// The most different words of a question. More of them cost time and find nothing new.
pub(super) const MAX_WORDS: usize = 32;
/// The most bytes of a word. The rest of a longer one does not count.
const MAX_WORD: usize = 64;
const K1: f32 = 0.9;
const B: f32 = 0.4;
/// How much a word counts in tenths: a same one, and one that has only the same start. The counts are
/// whole numbers, so their sum does not depend on the order of the words.
const SAME: u32 = 10;
const SAME_START: u32 = 8;
/// How many deviations the vector of a note that fits is above the others. `docs/memory.md` has the
/// measurement.
const SEPARATION: f64 = 2.0;
/// The shortest start that two different words can share.
pub(super) const MIN_START: usize = 4;

/// Words that nearly each question has. Only a question loses them, and only when it has others.
const COMMON: &[&str] = &[
    "a", "about", "an", "and", "are", "as", "at", "be", "by", "can", "did", "do", "does", "for",
    "from", "had", "has", "have", "he", "her", "his", "how", "i", "in", "is", "it", "its", "me",
    "my", "of", "on", "or", "our", "she", "should", "that", "the", "their", "them", "there",
    "they", "this", "to", "us", "was", "we", "were", "what", "when", "where", "which", "who",
    "whom", "whose", "why", "will", "with", "you", "your", "s",
];

/// Scripts that write no spaces between words. Each two neighbours are a word there.
fn has_no_spaces(c: char) -> bool {
    matches!(u32::from(c), 0x0e00..=0x0eff | 0x3040..=0x30ff | 0x3400..=0x4dbf | 0x4e00..=0x9fff
        | 0xac00..=0xd7af | 0xf900..=0xfaff | 0x20000..=0x3ffff)
}

/// For each ASCII byte of a word its small letter, and 0 for all other bytes.
const SMALL: [u8; 256] = {
    let mut small = [0; 256];
    let mut byte = 0;
    while byte < 128 {
        if (byte as u8).is_ascii_alphanumeric() {
            small[byte] = (byte as u8).to_ascii_lowercase();
        }
        byte += 1;
    }
    small
};

/// Gives each word of a text in small letters to `use_word`.
pub(super) fn words(text: &str, mut use_word: impl FnMut(&str)) {
    scan(text, &[true; 256], |word| use_word(word.unwrap_or_default()));
}

/// Gives each word of a text in small letters to `use_word`, or `None` for a word whose first byte is
/// not in `starts`. Most words of a note are not in the question, so the scan does not copy them.
fn scan(text: &str, starts: &[bool; 256], mut use_word: impl FnMut(Option<&str>)) {
    let bytes = text.as_bytes();
    let mut at = 0;
    while let Some(&byte) = bytes.get(at) {
        if byte.is_ascii() && SMALL[usize::from(byte)] == 0 {
            at += 1;
            continue;
        }
        let rest = &bytes[at..];
        let end = rest.iter().position(|byte| SMALL[usize::from(*byte)] == 0).unwrap_or(rest.len());
        if rest.get(end).is_none_or(u8::is_ascii) {
            if starts[usize::from(SMALL[usize::from(byte)])] {
                let mut word = [0; MAX_WORD];
                let length = end.min(MAX_WORD);
                for (to, from) in word.iter_mut().zip(&rest[..length]) {
                    *to = SMALL[usize::from(*from)];
                }
                use_word(str::from_utf8(&word[..length]).ok());
            } else {
                use_word(None);
            }
            at += end;
            continue;
        }
        // The word has a letter that is not in ASCII. The run ends before the next sign or blank.
        let run = &text[at..];
        let end = run.find(|c: char| !c.is_alphanumeric()).unwrap_or(run.len());
        words_of_run(&run[..end], |word| use_word(Some(word)));
        // One more for a sign that is not in ASCII, because it can be at the start.
        at += end + run[end..].chars().next().map_or(0, char::len_utf8);
    }
}

/// The words of letters without a sign or a blank between them.
fn words_of_run(run: &str, mut use_word: impl FnMut(&str)) {
    let mut word = String::with_capacity(MAX_WORD);
    let mut before = None;
    for c in run.chars() {
        let is_dense = has_no_spaces(c);
        if is_dense {
            if !word.is_empty() {
                use_word(&word);
                word.clear();
            }
            word.extend(before);
            word.push(c);
            use_word(&word);
            word.clear();
        } else if word.len() < MAX_WORD {
            word.extend(c.to_lowercase());
        }
        before = is_dense.then_some(c);
    }
    if !word.is_empty() {
        use_word(&word);
    }
}

/// The different words of a question.
pub(super) struct Question {
    words: Vec<String>,
    /// The first bytes of these words.
    starts: [bool; 256],
}

/// How often a note has each word of a question, in tenths, and the number of its words. A word in a
/// part with more weight counts more in both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(super) struct Counted {
    pub(super) counts: [u32; MAX_WORDS],
    pub(super) length: u32,
}

impl Question {
    pub(super) fn new(text: &str) -> Self {
        let mut found: Vec<String> = Vec::new();
        words(text, |word| {
            if !found.iter().any(|other| other == word) {
                found.push(word.to_owned());
            }
        });
        if found.iter().any(|word| !COMMON.contains(&word.as_str())) {
            found.retain(|word| !COMMON.contains(&word.as_str()));
        }
        found.truncate(MAX_WORDS);
        let mut starts = [false; 256];
        for first in found.iter().filter_map(|word| word.as_bytes().first()) {
            starts[usize::from(*first)] = true;
        }
        Self { words: found, starts }
    }

    pub(super) fn words(&self) -> &[String] {
        &self.words
    }

    /// Looks for the words in a note. Each part of its text has a weight.
    pub(super) fn count(&self, parts: &[(&str, u32)]) -> Counted {
        let mut counted = Counted::default();
        for (text, weight) in parts {
            scan(text, &self.starts, |word| {
                counted.length += weight;
                let Some(word) = word else { return };
                for (count, asked) in counted.counts.iter_mut().zip(&self.words) {
                    *count += weight * fit(asked.as_bytes(), word.as_bytes());
                }
            });
        }
        counted
    }
}

/// How well two words fit, from 0 to [`SAME`]. Two different ones share at least [`MIN_START`] bytes.
pub(super) fn fit(a: &[u8], b: &[u8]) -> u32 {
    // Most words end here.
    if a.first() != b.first() {
        return 0;
    }
    if a == b {
        return SAME;
    }
    let same = a.iter().zip(b).take_while(|(a, b)| a == b).count();
    let (short, long) = (a.len().min(b.len()), a.len().max(b.len()));
    let has_same_start = same >= MIN_START && same + 2 >= short && same * 10 >= long * 6;
    // Two numbers with the same start are different numbers.
    let is_number = |word: &[u8]| word.iter().any(u8::is_ascii_digit);
    if has_same_start && !is_number(a) && !is_number(b) { SAME_START } else { 0 }
}

/// How much the vectors tell that a note fits, on the scale of the words.
///
/// BM25 is near to a logarithm of odds: how much more often a note that fits has these words than
/// another one. The meaning gets the same scale, so that the two can be added. Nearly all notes do not
/// fit, so their mean and their deviation describe a note that does not. With `z`, the distance from
/// this mean in deviations, and with notes that fit `D` deviations higher, the logarithm of the odds is
/// `D * z - D * D / 2`. A note without a vector tells nothing, and has 0.
///
/// The best of three notes is always far above their mean, also when none of them fits. So what is
/// `usual` for the model counts as much as [`USUAL_NOTES`] notes.
fn meanings(near: &[Option<f32>], usual: Option<Usual>) -> Vec<f32> {
    let known = || near.iter().flatten().map(|near| f64::from(*near));
    let (before, usual) = usual.map_or((0.0, Usual::default()), |usual| (USUAL_NOTES, usual));
    let count = (before + known().count() as f64).max(1.0);
    let mean = (before * usual.mean + known().sum::<f64>()) / count;
    let usual_square = usual.deviation.powi(2) + (usual.mean - mean).powi(2);
    let square = known().map(|near| (near - mean).powi(2)).sum::<f64>();
    let deviation = ((before * usual_square + square) / count).sqrt();
    // All vectors are as near as the others, so they do not tell which note is better.
    if deviation < 1e-6 {
        return vec![0.0; near.len()];
    }
    let odds = |near: f32| SEPARATION * ((f64::from(near) - mean) / deviation - SEPARATION / 2.0);
    near.iter().map(|near| near.map_or(0.0, |near| odds(near) as f32)).collect()
}

/// The cosines of a model for two texts that have nothing to do with each other.
#[derive(Clone, Copy, Default)]
pub(super) struct Usual {
    mean: f64,
    deviation: f64,
}

/// How many notes the usual cosines count for.
const USUAL_NOTES: f64 = 30.0;

/// What we measured for the model that the programs of LobsterDB have. Other models are not known.
pub(super) fn usual(model: &str) -> Option<Usual> {
    (model == "all-MiniLM-L6-v2").then_some(Usual { mean: 0.2, deviation: 0.13 })
}

/// The score of a note, as a logarithm of odds.
#[derive(Clone, Copy, Debug)]
pub(super) struct Score {
    pub(super) words: f32,
    pub(super) meaning: f32,
    /// The note has a word of the question, or its meaning raises the odds. Without the usual cosines of a
    /// model, nobody can say this for a few notes, so each vector of such a model fits.
    pub(super) fits: bool,
}

/// Collects notes, and then gives a score to the ones that fit.
pub(super) struct Rank<T> {
    /// The number of words in the question.
    words: usize,
    seen: Vec<T>,
    /// For each of these notes: how often it has each word of the question.
    counts: Vec<f32>,
    lengths: Vec<f32>,
    /// How near its vector is to the one of the question.
    near: Vec<Option<f32>>,
    usual: Option<Usual>,
    notes: usize,
    length: u64,
}

impl<T> Rank<T> {
    pub(super) fn new(question: &Question, usual: Option<Usual>) -> Self {
        Self {
            words: question.words.len(),
            seen: Vec::new(),
            counts: Vec::new(),
            lengths: Vec::new(),
            near: Vec::new(),
            usual,
            notes: 0,
            length: 0,
        }
    }

    /// Adds a note. The result is `false` when it has nothing to compare.
    ///
    /// `counts` is empty for a note without a word of the question.
    pub(super) fn add(&mut self, counts: &[u32], length: u32, near: Option<f32>, note: T) -> bool {
        self.notes += 1;
        self.length += u64::from(length);
        let fits = near.is_some() || counts.iter().any(|count| *count > 0);
        if fits {
            self.seen.push(note);
            let counts = counts.iter().map(|count| *count as f32 / SAME as f32);
            self.counts.extend(counts.chain(std::iter::repeat(0.0)).take(self.words));
            self.lengths.push(length as f32);
            self.near.push(near);
        }
        fits
    }

    /// The notes that have a word of the question, or a vector to compare, with their scores. The order
    /// is the one in which they came.
    pub(super) fn scores(self) -> Vec<(Score, T)> {
        let notes = self.notes as f32;
        let average = (self.length as f64 / self.notes.max(1) as f64).max(1.0) as f32;
        let weights: Vec<f32> = (0..self.words)
            .map(|i| {
                let of_word = self.counts.iter().skip(i).step_by(self.words);
                let with = of_word.filter(|count| **count > 0.0).count() as f32;
                (1.0 + (notes - with + 0.5) / (with + 0.5)).ln()
            })
            .collect();
        let score = |(i, length): (usize, &f32)| -> f32 {
            let limit = K1 * (1.0 - B + B * length / average);
            let counts = &self.counts[i * self.words..][..self.words];
            counts.iter().zip(&weights).map(|(n, weight)| weight * n / (n + limit)).sum()
        };
        let words = self.lengths.iter().enumerate().map(score);
        let meanings = meanings(&self.near, self.usual).into_iter().zip(&self.near);
        let score = |(words, (meaning, near)): (f32, (f32, &Option<f32>))| {
            let is_unknown = self.usual.is_none() && near.is_some();
            Score { words, meaning, fits: words > 0.0 || meaning > 0.0 || is_unknown }
        };
        let scores: Vec<_> = words.zip(meanings).map(score).collect();
        scores.into_iter().zip(self.seen).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn all(text: &str) -> Vec<String> {
        let mut found = Vec::new();
        words(text, |word| found.push(word.to_owned()));
        found
    }

    #[test]
    fn a_text_becomes_words() {
        assert_eq!(all("Order_total is 24.50, OK?"), ["order", "total", "is", "24", "50", "ok"]);
        assert_eq!(all("Größe ÉTÉ"), ["größe", "été"]);
        assert_eq!(all("東京都 is"), ["東", "東京", "京都", "is"]);
        assert!(all("").is_empty() && all("-- !").is_empty());
        assert_eq!(all("a–b … Überß x2é東ab, ı"), ["a", "b", "überß", "x2é", "東", "ab", "ı"]);
        assert!(all(&"x".repeat(9000))[0].len() <= MAX_WORD + 4);
        assert!(all(&"é".repeat(9000))[0].len() <= MAX_WORD + 4);
    }

    #[test]
    fn only_a_question_with_other_words_loses_the_common_ones() {
        assert_eq!(Question::new("What is the refund refund rule?").words, ["refund", "rule"]);
        assert_eq!(Question::new("who are you").words, ["who", "are", "you"]);
    }

    #[test]
    fn words_with_other_ends_fit() {
        let fit = |a: &str, b: &str| fit(a.as_bytes(), b.as_bytes());
        for (a, b) in [("refund", "refunds"), ("shipping", "shipped"), ("rechnung", "rechnungen")] {
            assert!(fit(a, b) > 0 && fit(b, a) > 0, "{a} {b}");
        }
        for (a, b) in
            [("order", "ordinary"), ("cat", "cats2"), ("2025", "2026"), ("10001", "10002")]
        {
            assert!(fit(a, b) == 0, "{a} {b}");
        }
    }

    #[test]
    fn a_rare_word_counts_more_than_a_frequent_one() {
        let question = Question::new("customer iban");
        let mut rank = Rank::new(&question, None);
        for i in 0..20 {
            let text =
                if i == 7 { "the iban is on file" } else { "customer customer prefers mail" };
            let counted = question.count(&[(text, 1)]);
            rank.add(&counted.counts, counted.length, None, i);
        }
        let best = rank.scores().into_iter().max_by(|a, b| a.0.words.total_cmp(&b.0.words));
        assert_eq!(best.unwrap().1, 7);
    }

    #[test]
    fn the_meaning_does_not_depend_on_the_scale_of_a_model() {
        let near = [None, Some(0.8), Some(0.9), Some(0.7), Some(0.7), Some(0.75)];
        let found = meanings(&near, None);
        assert!(found[0] == 0.0 && found[2] > found[1] && found[1] > found[3], "{found:?}");
        // The same numbers with another start and scale, as from another model.
        let other = meanings(&near.map(|near| near.map(|near| near * 0.4 - 0.3)), None);
        assert!(found.iter().zip(other).all(|(a, b)| (a - b).abs() < 1e-3));
        // Nobody can tell which one of these is the better one.
        assert_eq!(meanings(&[Some(0.2)], None), [0.0]);
        assert_eq!(meanings(&[Some(0.2), Some(0.2), None], None), [0.0; 3]);
        assert!(meanings(&[], None).is_empty());
    }

    /// Three notes that have nothing to do with the question, and then one that has.
    #[test]
    fn a_few_notes_use_what_is_known_of_the_model() {
        let known = usual("all-MiniLM-L6-v2");
        assert!(usual("m").is_none());
        let others = [Some(0.05), Some(0.12), Some(0.2)];
        assert!(meanings(&others, None).iter().any(|meaning| *meaning > 0.0));
        assert!(meanings(&others, known).iter().all(|meaning| *meaning < 0.0));
        let found = meanings(&[Some(0.05), Some(0.6), None], known);
        assert!(found[0] < 0.0 && found[1] > 1.0 && found[2] == 0.0, "{found:?}");
        assert!(meanings(&[Some(0.6)], known)[0] > 0.0);
        // Many notes tell more than what is usual.
        let many: Vec<_> = (0..10_000).map(|i| Some(0.2 + (i % 100) as f32 / 200.0)).collect();
        let pairs = meanings(&many, None).into_iter().zip(meanings(&many, known));
        assert!(pairs.into_iter().all(|(a, b)| (a - b).abs() < 0.2));
    }

    #[test]
    fn the_meaning_is_the_logarithm_of_the_odds() {
        // Two normal distributions with the deviation 1 and the means 0 and SEPARATION.
        let density = |x: f64, mean: f64| (-(x - mean).powi(2) / 2.0).exp();
        let near = [-1.5, -0.5, 0.0, 0.5, 1.5_f32];
        let deviation = near.iter().map(|x| f64::from(x * x)).sum::<f64>() / 5.0;
        for (near, odds) in near.iter().zip(meanings(&near.map(Some), None)) {
            let z = f64::from(*near) / deviation.sqrt();
            let exact = (density(z, SEPARATION) / density(z, 0.0)).ln();
            assert!((exact - f64::from(odds)).abs() < 1e-4);
        }
    }
}
