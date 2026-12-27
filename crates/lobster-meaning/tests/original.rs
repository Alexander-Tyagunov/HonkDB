//! Compares the numbers with the ones of the original model.

#![allow(clippy::unwrap_used, reason = "a failure must stop the test")]

use lobster_meaning::meaning;

/// Each line has a text, and the 384 numbers from the original model times 1,000. The texts have marks,
/// signs, a rare word, Chinese, an unknown sign, and more parts than the model reads.
const ORIGINAL: &str = include_str!("original.txt");

#[test]
fn the_numbers_are_the_ones_of_the_original_model() {
    let mut count = 0;
    for line in ORIGINAL.lines() {
        let (text, numbers) = line.split_once('\t').unwrap();
        let expected: Vec<f32> = numbers.split(' ').map(|n| n.parse().unwrap()).collect();
        let found = meaning(text).unwrap();
        let length = |numbers: &[f32]| numbers.iter().map(|n| n * n).sum::<f32>().sqrt();
        assert!((length(&found) - 1.0).abs() < 1e-5);
        let product: f32 = found.iter().zip(&expected).map(|(a, b)| a * b).sum();
        let cosine = product / length(&expected);
        assert!(found.len() == 384 && cosine > 0.999, "{cosine}: {text}");
        count += 1;
    }
    assert_eq!(count, 12);
}

#[test]
fn a_text_that_is_not_english_enough_has_no_numbers() {
    for text in ["", " \n", "12.50 €", "Клиент платит поздно", "顧客は遅れて支払う"]
    {
        assert!(meaning(text).is_none(), "{text}");
    }
    assert!(meaning("Клиент 42 = customer number forty-two").is_some());
}

#[test]
fn near_texts_have_near_numbers() {
    let cosine = |a: &str, b: &str| -> f32 {
        meaning(a).unwrap().iter().zip(meaning(b).unwrap()).map(|(a, b)| a * b).sum()
    };
    let question = "can this customer get the money back?";
    assert!(cosine(question, "We refund an order for 30 days.") > 0.3);
    assert!(cosine(question, "The office has a new coffee machine.") < 0.2);
}
