use super::guarded;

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
