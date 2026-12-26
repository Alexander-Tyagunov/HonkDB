//! Patterns for text, such as `INV-\d{4}`, and their explanation in plain words.
//!
//! A pattern must fit the complete value. It is a regular expression without look-around and
//! back-references, so the time to test a value grows only with its length and the size of the
//! pattern. `\d`, `\w` and `\s` mean ASCII: a rule for digits must not permit the digits of all
//! scripts.

use std::ops::Range;

use regex_automata::hybrid::dfa::DFA;
use regex_automata::nfa::thompson;
use regex_automata::util::start;
use regex_automata::{Anchored, meta};
use regex_syntax::ast::parse::ParserBuilder;
use regex_syntax::ast::{AssertionKind, Literal};
use regex_syntax::ast::{
    Ast, ClassAscii, ClassAsciiKind, ClassBracketed, ClassPerl, ClassPerlKind, ClassSet,
    ClassSetItem, ClassSetUnion, Flag, Flags, FlagsItem, FlagsItemKind, Group, GroupKind,
    RepetitionKind, RepetitionRange, Span,
};
use regex_syntax::hir::translate::Translator;
use regex_syntax::hir::{Hir, Look};

use crate::error::InputError;

/// The most bytes of a pattern.
const MAX_PATTERN: usize = 1000;
/// The most bytes of a pattern after it is built. `\d{1000}` needs more than its text.
const MAX_BUILT: usize = 256 << 10;
/// The most bytes that the search can keep to be faster.
const MAX_CACHE: usize = 1 << 20;
/// The most bytes of a value. A slow pattern reads less than 1 MiB in a second.
const MAX_VALUE: usize = 64 << 10;
const MAX_LEVELS: u32 = 32;

/// A pattern that is ready to test values.
#[derive(Clone, Debug)]
pub struct Pattern {
    text: String,
    ast: Ast,
    hir: Hir,
    regex: meta::Regex,
}

/// The result of a value and a pattern.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Fit {
    /// The complete value fits.
    Fits,
    /// The character at this byte cannot be there.
    StopsAt(usize),
    /// All characters fit, but more must follow.
    EndsEarly,
}

/// One line of the explanation of a pattern.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Part {
    /// The bytes of the pattern that this line explains.
    pub range: Range<usize>,
    /// The level: a part with a higher one belongs to the last part with a lower one.
    pub level: usize,
    /// For example `exactly 4 times: a digit 0-9`.
    pub text: String,
}

impl PartialEq for Pattern {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
    }
}

impl Pattern {
    /// Reads a pattern. The span of an error is a place in `text`.
    pub fn new(text: &str) -> Result<Self, InputError> {
        // The size and the syntax depend on the version of the library.
        Self::build(text).map_err(InputError::by_version)
    }

    fn build(text: &str) -> Result<Self, InputError> {
        if text.len() > MAX_PATTERN {
            let error = format!("a pattern can have at most {MAX_PATTERN} bytes");
            return Err(InputError::new(error));
        }
        let wrong = |what: String, span: &Span| {
            InputError::new(format!("the pattern is wrong: {what}")).at(range(span))
        };
        let ast = ParserBuilder::new().nest_limit(MAX_LEVELS).build().parse(text);
        let ast = ast.map_err(|error| wrong(error.kind().to_string(), error.span()))?;
        let mut plain = ast.clone();
        use_ascii(&mut plain)?;
        let inner = Translator::new()
            .translate(text, &plain)
            .map_err(|error| wrong(error.kind().to_string(), error.span()))?;
        let hir = Hir::concat(vec![Hir::look(Look::Start), inner, Hir::look(Look::End)]);
        let config = meta::Config::new()
            .nfa_size_limit(Some(MAX_BUILT))
            .onepass_size_limit(Some(MAX_BUILT))
            .hybrid_cache_capacity(MAX_CACHE);
        let regex = meta::Builder::new().configure(config).build_from_hir(&hir);
        let regex = regex.map_err(|_| too_large())?;
        Ok(Self { text: text.to_owned(), ast, hir, regex })
    }

    /// The text of the pattern.
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The most bytes that the pattern and its search use together.
    pub(crate) fn memory(&self) -> usize {
        self.regex.memory_usage() + MAX_CACHE + MAX_BUILT
    }

    /// Returns `true` when the complete value fits. A value that is too long is an error and not
    /// `false`, because `not` would make it true.
    pub fn fits(&self, value: &str) -> Result<bool, InputError> {
        if value.len() > MAX_VALUE {
            let limit = MAX_VALUE >> 10;
            let error = format!("a text of more than {limit} KiB is too long for a pattern");
            return Err(InputError::new(error).hint("use contains or starts_with"));
        }
        Ok(self.regex.is_match(value))
    }

    /// Tells where a value stops to fit. It is slower than [`Self::fits`].
    pub fn test(&self, value: &str) -> Result<Fit, InputError> {
        if self.fits(value)? {
            return Ok(Fit::Fits);
        }
        let config = thompson::Config::new().nfa_size_limit(Some(MAX_BUILT));
        let nfa = thompson::Compiler::new().configure(config).build_from_hir(&self.hir);
        let config = DFA::config().cache_capacity(MAX_CACHE).skip_cache_capacity_check(true);
        let dfa = DFA::builder().configure(config).build_from_nfa(nfa.map_err(|_| too_large())?);
        let dfa = dfa.map_err(|_| too_large())?;
        let mut cache = dfa.create_cache();
        let start = start::Config::new().anchored(Anchored::Yes);
        let mut state = dfa.start_state(&mut cache, &start).map_err(|_| too_large())?;
        for (at, byte) in value.bytes().enumerate() {
            state = dfa.next_state(&mut cache, state, byte).map_err(|_| too_large())?;
            if state.is_dead() {
                // The byte can be inside of a character.
                let start = (0..=at).rev().find(|at| value.is_char_boundary(*at));
                return Ok(Fit::StopsAt(start.unwrap_or(0)));
            }
        }
        Ok(Fit::EndsEarly)
    }

    /// Explains each part of the pattern in plain words, in the order of its text.
    pub fn explain(&self) -> Vec<Part> {
        let mut parts = Vec::new();
        explain(&self.ast, 0, "", &mut parts);
        parts
    }
}

fn too_large() -> InputError {
    InputError::new("the pattern is too large").hint("use smaller numbers in { }")
}

fn range(span: &Span) -> Range<usize> {
    span.start.offset..span.end.offset
}

/// Gives `\d`, `\w`, `\s` and `\b` their ASCII meaning. `.` is still a complete character.
fn use_ascii(ast: &mut Ast) -> Result<(), InputError> {
    match ast {
        Ast::ClassPerl(class) => *ast = Ast::class_bracketed(ascii(class)),
        Ast::ClassBracketed(class) => use_ascii_in(&mut class.kind),
        Ast::Assertion(assertion) if is_word_edge(&assertion.kind) => {
            let span = assertion.span;
            let item = |kind| FlagsItem { span, kind };
            let items =
                vec![item(FlagsItemKind::Negation), item(FlagsItemKind::Flag(Flag::Unicode))];
            let kind = GroupKind::NonCapturing(Flags { span, items });
            let inner = Box::new(Ast::Assertion(assertion.clone()));
            *ast = Ast::group(Group { span, kind, ast: inner });
        }
        Ast::Flags(flags) => check_flags(&flags.flags)?,
        Ast::Group(group) => {
            if let GroupKind::NonCapturing(flags) = &group.kind {
                check_flags(flags)?;
            }
            use_ascii(&mut group.ast)?;
        }
        Ast::Repetition(repetition) => use_ascii(&mut repetition.ast)?,
        Ast::Alternation(list) => list.asts.iter_mut().try_for_each(use_ascii)?,
        Ast::Concat(list) => list.asts.iter_mut().try_for_each(use_ascii)?,
        Ast::Empty(_)
        | Ast::Literal(_)
        | Ast::Dot(_)
        | Ast::Assertion(_)
        | Ast::ClassUnicode(_) => {}
    }
    Ok(())
}

/// The other flags change the meaning of characters that a person reads in the pattern.
fn check_flags(flags: &Flags) -> Result<(), InputError> {
    let is_wrong = |item: &&FlagsItem| {
        !matches!(item.kind, FlagsItemKind::Flag(Flag::CaseInsensitive) | FlagsItemKind::Negation)
    };
    match flags.items.iter().find(is_wrong) {
        Some(item) => Err(InputError::new("the pattern is wrong: only the flag i is possible")
            .hint("(?i) ignores upper and lower case")
            .at(range(&item.span))),
        None => Ok(()),
    }
}

fn is_word_edge(kind: &AssertionKind) -> bool {
    !matches!(
        kind,
        AssertionKind::StartLine
            | AssertionKind::EndLine
            | AssertionKind::StartText
            | AssertionKind::EndText
    )
}

fn ascii(class: &ClassPerl) -> ClassBracketed {
    let span = class.span;
    let kind = match class.kind {
        ClassPerlKind::Digit => ClassAsciiKind::Digit,
        ClassPerlKind::Space => ClassAsciiKind::Space,
        ClassPerlKind::Word => ClassAsciiKind::Word,
    };
    let items = vec![ClassSetItem::Ascii(ClassAscii { span, kind, negated: false })];
    let kind = ClassSet::union(ClassSetUnion { span, items });
    ClassBracketed { span, negated: class.negated, kind }
}

fn use_ascii_in(set: &mut ClassSet) {
    match set {
        ClassSet::Item(item) => use_ascii_item(item),
        ClassSet::BinaryOp(op) => {
            use_ascii_in(&mut op.lhs);
            use_ascii_in(&mut op.rhs);
        }
    }
}

fn use_ascii_item(item: &mut ClassSetItem) {
    match item {
        ClassSetItem::Perl(class) => *item = ClassSetItem::Bracketed(Box::new(ascii(class))),
        ClassSetItem::Bracketed(class) => use_ascii_in(&mut class.kind),
        ClassSetItem::Union(union) => union.items.iter_mut().for_each(use_ascii_item),
        _ => {}
    }
}

/// Adds the lines for one part. `before` is the start of its first line.
fn explain(ast: &Ast, level: usize, before: &str, parts: &mut Vec<Part>) {
    if let Some(text) = phrase(ast) {
        parts.push(Part { range: range(ast.span()), level, text: format!("{before}{text}") });
        return;
    }
    let mut head = |text: &str| {
        let text = format!("{before}{text}");
        parts.push(Part { range: range(ast.span()), level, text });
    };
    match ast {
        Ast::Group(group) => {
            // The brackets belong to the first line of what is in them.
            let first = parts.len();
            explain(&group.ast, level, if before.is_empty() { "a group: " } else { before }, parts);
            if let Some(part) = parts.get_mut(first) {
                part.range = range(&group.span);
            }
        }
        Ast::Repetition(repetition) => {
            let first = parts.len();
            let times = format!("{before}{}", times(&repetition.op.kind));
            explain(&repetition.ast, level, &times, parts);
            if let Some(part) = parts.get_mut(first) {
                part.range = range(&repetition.span);
            }
        }
        Ast::Alternation(list) => {
            head("one of these:");
            for ast in &list.asts {
                explain(ast, level + 1, "", parts);
            }
        }
        Ast::Concat(list) => {
            let mut level = level;
            if !before.is_empty() {
                head("these parts, one after the other:");
                level += 1;
            } else if level > 0 {
                head("these parts:");
                level += 1;
            }
            let mut rest = &list.asts[..];
            while let Some(first) = rest.first() {
                let count = rest.iter().take_while(|ast| matches!(ast, Ast::Literal(_))).count();
                if count > 1 {
                    let range = first.span().start.offset..rest[count - 1].span().end.offset;
                    let text = format!("the text {:?}", text_of(&rest[..count]));
                    parts.push(Part { range, level, text });
                } else {
                    explain(first, level, "", parts);
                }
                rest = &rest[count.max(1)..];
            }
        }
        // The function `phrase` has all others.
        _ => head("another instruction"),
    }
}

/// The words for a part that fits on one line.
fn phrase(ast: &Ast) -> Option<String> {
    Some(match ast {
        Ast::Empty(_) => "nothing".to_owned(),
        Ast::Flags(flags) => case_of(&flags.flags, "from here").to_owned(),
        Ast::Literal(literal) => format!("the character {}", character(literal)),
        Ast::Dot(_) => "any character, but not a line break".to_owned(),
        Ast::ClassPerl(class) => perl(class),
        Ast::ClassUnicode(_) => "a character of a group".to_owned(),
        Ast::ClassBracketed(class) => bracketed(class),
        Ast::Assertion(assertion) => match assertion.kind {
            AssertionKind::StartLine | AssertionKind::StartText => "the start of the value",
            AssertionKind::EndLine | AssertionKind::EndText => "the end of the value",
            AssertionKind::NotWordBoundary => "not the edge of a word",
            _ => "the edge of a word",
        }
        .to_owned(),
        Ast::Repetition(repetition) => {
            format!("{}{}", times(&repetition.op.kind), phrase(&repetition.ast)?)
        }
        Ast::Group(group) => {
            let inner = phrase(&group.ast)?;
            match &group.kind {
                GroupKind::NonCapturing(flags) if !flags.items.is_empty() => {
                    format!("{inner} ({})", case_of(flags, "here"))
                }
                _ => inner,
            }
        }
        Ast::Alternation(list) => {
            let all: Option<Vec<String>> = list.asts.iter().map(phrase).collect();
            format!("one of: {}", all?.join(" / "))
        }
        Ast::Concat(list) if list.asts.iter().all(|ast| matches!(ast, Ast::Literal(_))) => {
            format!("the text {:?}", text_of(&list.asts))
        }
        Ast::Concat(_) => return None,
    })
}

fn case_of(flags: &Flags, place: &str) -> String {
    let is_on = flags.flag_state(Flag::CaseInsensitive) == Some(true);
    let what = if is_on { "are the same" } else { "are different" };
    format!("{place}, upper and lower case {what}")
}

fn text_of(literals: &[Ast]) -> String {
    let character =
        |ast: &Ast| if let Ast::Literal(literal) = ast { Some(literal.c) } else { None };
    literals.iter().filter_map(character).collect()
}

fn character(literal: &Literal) -> String {
    match literal.c {
        ' ' => "space".to_owned(),
        c => format!("{c:?}"),
    }
}

fn times(kind: &RepetitionKind) -> String {
    let (least, most) = match kind {
        RepetitionKind::ZeroOrOne => return "can be missing: ".to_owned(),
        RepetitionKind::ZeroOrMore => return "any number of times, also zero: ".to_owned(),
        RepetitionKind::OneOrMore => return "one or more times: ".to_owned(),
        RepetitionKind::Range(RepetitionRange::Exactly(n)) => {
            return format!("exactly {n} times: ");
        }
        RepetitionKind::Range(RepetitionRange::AtLeast(n)) => {
            return format!("at least {n} times: ");
        }
        RepetitionKind::Range(RepetitionRange::Bounded(least, most)) => (least, most),
    };
    format!("{least} to {most} times: ")
}

fn perl(class: &ClassPerl) -> String {
    let what = match class.kind {
        ClassPerlKind::Digit => "a digit 0-9",
        ClassPerlKind::Space => "a space, a tab or a line break",
        ClassPerlKind::Word => "a letter a-z or A-Z, a digit or _",
    };
    if class.negated { format!("any character, but not {what}") } else { what.to_owned() }
}

fn bracketed(class: &ClassBracketed) -> String {
    let mut all = Vec::new();
    members(&class.kind, &mut all);
    let all = all.join(" / ");
    if class.negated { format!("any character, but not: {all}") } else { all }
}

fn members(set: &ClassSet, all: &mut Vec<String>) {
    match set {
        ClassSet::Item(item) => member(item, all),
        ClassSet::BinaryOp(_) => all.push("a character of combined groups".to_owned()),
    }
}

fn member(item: &ClassSetItem, all: &mut Vec<String>) {
    all.push(match item {
        ClassSetItem::Empty(_) => return,
        ClassSetItem::Union(union) => return union.items.iter().for_each(|item| member(item, all)),
        ClassSetItem::Bracketed(class) if !class.negated => return members(&class.kind, all),
        ClassSetItem::Bracketed(class) => bracketed(class),
        ClassSetItem::Literal(literal) => character(literal),
        ClassSetItem::Perl(class) => perl(class),
        ClassSetItem::Range(range) => match (range.start.c, range.end.c) {
            ('0', '9') => "a digit 0-9".to_owned(),
            ('a', 'z') => "a small letter a-z".to_owned(),
            ('A', 'Z') => "a capital letter A-Z".to_owned(),
            _ => format!("{} to {}", character(&range.start), character(&range.end)),
        },
        ClassSetItem::Ascii(_) | ClassSetItem::Unicode(_) => "a character of a group".to_owned(),
    });
}

#[cfg(test)]
#[allow(clippy::unwrap_used)]
mod tests {
    use super::*;

    fn fits(pattern: &str, value: &str) -> bool {
        Pattern::new(pattern).unwrap().fits(value).unwrap()
    }

    #[test]
    fn the_complete_value_must_fit() {
        assert!(fits(r"\d{5}", "10115"));
        for wrong in ["x10115", "101150", "10115\n", ""] {
            assert!(!fits(r"\d{5}", wrong), "{wrong:?}");
        }
        // Without a group of its own, each side of | would have only one of the two ends.
        assert!(!fits("cat|dog", "catalog"));
        assert!(fits("cat|dog", "dog"));
        assert!(fits(".*bc.*", "abcd"));
    }

    #[test]
    fn short_classes_are_ascii_and_a_dot_is_a_character() {
        assert!(!fits(r"\d{5}", "١٢٣٤٥"));
        assert!(!fits(r"[\d]", "١") && !fits(r"\w", "é") && !fits(r"\s", "\u{a0}"));
        assert!(fits(r"\D", "é") && fits(r"[^\d]", "é") && fits(".{5}", "éèêëà"));
        assert!(fits(r".*\bcat\b.*", "a cat.") && !fits(r".*\bcat\b.*", "a catalog"));
        assert!(fits(r"é\Bé", "éé"));
        assert!(fits("(?i)é[a-c]", "ÉB") && fits("(?i:a)b", "Ab") && !fits("(?i:a)b", "AB"));
    }

    #[test]
    fn a_value_tells_where_it_stops_to_fit() {
        let test = |pattern: &str, value: &str| Pattern::new(pattern).unwrap().test(value).unwrap();
        let invoice = r"INV-20\d{2}-\d{4,6}";
        assert_eq!(test(invoice, "INV-2024-00017"), Fit::Fits);
        assert_eq!(test(invoice, "INV-24-17"), Fit::StopsAt(5));
        assert_eq!(test(invoice, "INV-2024-12"), Fit::EndsEarly);
        assert_eq!(test(invoice, "INV-2024-1234567"), Fit::StopsAt(15));
        // é and è have the same first byte.
        assert_eq!(test("aé", "aè"), Fit::StopsAt(1));
        assert_eq!(test("", ""), Fit::Fits);
    }

    #[test]
    fn an_explanation_has_a_line_for_each_part() {
        let lines = |text: &str| {
            let line = |part: Part| {
                format!("{}{} = {}", "  ".repeat(part.level), &text[part.range], part.text)
            };
            Pattern::new(text).unwrap().explain().into_iter().map(line).collect::<Vec<_>>()
        };
        assert_eq!(
            lines(r"(DE|FR)\d{5}( [A-Z]+)?"),
            [
                r#"(DE|FR) = one of: the text "DE" / the text "FR""#,
                r"\d{5} = exactly 5 times: a digit 0-9",
                "( [A-Z]+)? = can be missing: these parts, one after the other:",
                "    = the character space",
                "  [A-Z]+ = one or more times: a capital letter A-Z",
            ]
        );
        assert_eq!(
            lines(r"[^@\s]+|a\d"),
            [
                r"[^@\s]+|a\d = one of these:",
                r"  [^@\s]+ = one or more times: any character, but not: '@' / a space, a tab or a line break",
                r"  a\d = these parts:",
                "    a = the character 'a'",
                r"    \d = a digit 0-9",
            ]
        );
    }

    #[test]
    fn a_wrong_pattern_tells_the_place() {
        for (text, place) in [
            ("a(?=b)", 1..4),
            (r"(a)\1", 3..5),
            ("x[0-9", 1..2),
            ("a{5,2}", 1..6),
            ("(?x) a", 2..3),
        ] {
            let error = Pattern::new(text).unwrap_err();
            assert_eq!(error.span, Some(place), "{text}: {error}");
        }
        assert!(Pattern::new(r"\p{L}").is_err());
    }

    #[test]
    fn a_search_uses_only_the_memory_that_a_query_counts() {
        let mut random = 1_u32;
        let mut letter = || {
            random = random.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            char::from(b'a' + (random >> 24) as u8 % 26)
        };
        let text: String = (0..20_000).map(|_| letter()).collect();
        for pattern in
            ["a", ".*", r"(.*[a-m].{12,60}){3}\d", r".*\b(\w{1,80} ?){1,9}x", "(a|b)*c[a-z]{900}"]
        {
            let pattern = Pattern::new(pattern).unwrap();
            let mut cache = pattern.regex.create_cache();
            let input = regex_automata::Input::new(&text);
            pattern.regex.search_half_with(&mut cache, &input);
            let used = pattern.regex.memory_usage() + cache.memory_usage();
            assert!(used <= pattern.memory(), "{}: {used} {}", pattern.text, pattern.memory());
        }
    }

    #[test]
    fn a_pattern_has_limits() {
        assert!(Pattern::new(&"a".repeat(MAX_PATTERN)).is_ok());
        assert!(Pattern::new(&"a".repeat(MAX_PATTERN + 1)).is_err());
        for large in ["((a{1000}){1000}){1000}", "(.{1000}){1000}", "(((((a{0,99}){0,99}){0,99})))"]
        {
            assert!(Pattern::new(large).unwrap_err().message.contains("too large"), "{large}");
        }
        assert!(Pattern::new(&"(".repeat(200)).is_err());
        let pattern = Pattern::new("(a+)+").unwrap();
        assert!(pattern.fits(&"a".repeat(MAX_VALUE)).unwrap());
        // `not` must not make this true.
        assert!(pattern.fits(&"a".repeat(MAX_VALUE + 1)).is_err());
    }
}
