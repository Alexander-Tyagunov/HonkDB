#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use super::{guarded, quoted};

/// WEB-22
#[test]
fn a_text_that_a_table_can_run_gets_a_quote() {
    let plain = ["=1+1", "+1+1", "-1+1", "@SUM(1)", "- a"];
    let after_a_space = [" =1+1", "  -1+1", "\t=1+1", "\r=1", "\n@a", "\tx", "\u{a0}=1+1"];
    let after_a_hidden_sign = ["\u{3000}=1", "\u{feff}=1", "\u{200b}=1", "\u{2060}+a", "\0=1"];
    let full_width = ["＝1+1", "＋1+1", "－1+1", "＠SUM(1)", " ＝1+1", "＋46 70 123"];
    for text in [&plain[..], &after_a_space, &after_a_hidden_sign, &full_width].concat() {
        assert_eq!(guarded(text.into()), format!("'{text}"), "{text:?}");
    }
}

/// WEB-22
#[test]
fn a_number_and_a_usual_text_stay_as_they_are() {
    let numbers = ["1", " 1", "-5", " -5", "-1.5", "0017", "+46 70 123", "-"];
    for text in [&numbers[..], &["", " ", "a", " a", "a=1", "a@b.c", "'=1"]].concat() {
        assert_eq!(guarded(text.into()), text, "{text:?}");
    }
}

/// WEB-22
#[test]
fn a_text_with_a_separator_gets_quotes_around_it() {
    for text in ["a;=1+1", "a\t=1+1", "a,b", "a\nb", "a\rb"] {
        assert_eq!(quoted(text.into()), format!("\"{text}\""), "{text:?}");
    }
    assert_eq!(quoted("a;\"b\"".into()), "\"a;\"\"b\"\"\"");
    for text in ["", "a", "a b", "a|b", "#a", "'=1"] {
        assert_eq!(quoted(text.into()), text, "{text:?}");
    }
}

/// A program that splits at semicolons sees one cell in the first column, and more than one in the
/// next columns. The documents tell this limit.
#[test]
fn quotes_protect_only_the_first_column_from_another_separator() {
    let cells = |line: String| -> Vec<String> {
        let mut builder = csv::ReaderBuilder::new();
        let mut reader =
            builder.has_headers(false).delimiter(b';').from_reader(line.as_bytes()).into_records();
        reader.next().unwrap().unwrap().iter().map(str::to_owned).collect()
    };
    let text = quoted("a;=1+1;b".into());
    assert_eq!(cells(format!("{text},5")), ["a;=1+1;b,5"]);
    assert_eq!(cells(format!("5,{text}")), ["5,\"a", "=1+1", "b\""]);
}
