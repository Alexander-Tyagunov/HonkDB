//! Sample notes, as an agent and a person write them in a shop.

use honk_core::{NewNote, RecordRef};

use super::*;

/// Notes as an agent and a person write them in a shop: topic, text, collection, and the positions of
/// earlier notes that it names.
const NOTES: &[(&str, &str, &str, &[usize])] = &[
    (
        "refund rule",
        "We refund an order for 14 days after the delivery. After that, the customer gets a voucher.",
        "orders",
        &[],
    ),
    (
        "return needs a receipt",
        "A return without a receipt gets a voucher and no money.",
        "orders",
        &[0],
    ),
    (
        "bank transfer takes 3 days",
        "Money that goes back by bank transfer arrives after 3 working days.",
        "",
        &[0],
    ),
    (
        "status refunded",
        "An order is refunded only when the money left our account, not when the parcel comes back.",
        "orders",
        &[0, 2],
    ),
    (
        "garden returns",
        "Used garden tools cannot come back, for reasons of hygiene and safety.",
        "products",
        &[0, 1],
    ),
    (
        "holiday season",
        "From November 15 to January 10, customers have 30 days to return an order.",
        "orders",
        &[0],
    ),
    (
        "revenue means paid",
        "Revenue counts orders with the status paid or shipped, and never open ones.",
        "orders",
        &[3],
    ),
    ("currency", "All prices are in euros and include 19% VAT.", "", &[]),
    (
        "price excludes shipping",
        "The total of an order does not include the shipping.",
        "orders",
        &[7],
    ),
    ("free shipping", "Orders above 60 euros ship free within the EU.", "orders", &[8, 7]),
    (
        "big orders need a check",
        "A person looks at each order above 1,000 euros before it ships.",
        "orders",
        &[9],
    ),
    ("tone with customers", "Short sentences, first names, no exclamation marks.", "", &[]),
    (
        "country codes",
        "country has ISO codes with two letters. UK is in the old data and means GB.",
        "customers",
        &[],
    ),
    (
        "two customers named Berg",
        "Ada Berg in Germany and Ada Berg in Sweden are different people. Ask for the city.",
        "customers",
        &[12],
    ),
    (
        "business customers",
        "A customer with a VAT number pays within 30 days, and gets no reminder before that.",
        "customers",
        &[7],
    ),
    (
        "reminder rule",
        "The first reminder goes out 7 days after the payment was due.",
        "orders",
        &[14, 11],
    ),
    (
        "kitchen category",
        "Knives are in kitchen, and need an age check at the delivery.",
        "products",
        &[],
    ),
    (
        "price changes",
        "Prices change on the first Monday of a month. An item keeps the price of its order.",
        "products",
        &[8],
    ),
    (
        "item price is the truth",
        "For past revenue, use the price of the item and not the one of the product.",
        "items",
        &[17, 6],
    ),
    (
        "bundles",
        "A bundle is several items of one order with the same number of the bundle in the note.",
        "items",
        &[18],
    ),
];

const THINGS: [&str; 16] = [
    "delivery window",
    "gift wrapping",
    "late parcels",
    "wrong size",
    "loyalty discount",
    "stock count",
    "broken parts",
    "color names",
    "invoice address",
    "winter sale",
    "phone contact",
    "supplier",
    "packing",
    "warranty",
    "photo of the product",
    "customs form",
];
const PLACES: [&str; 20] = [
    "in Germany",
    "in Sweden",
    "in France",
    "in the UK",
    "in Spain",
    "in Japan",
    "in Brazil",
    "for kitchen",
    "for garden",
    "for office",
    "for toys",
    "for sport",
    "on weekends",
    "in December",
    "for lamps",
    "for desks",
    "for knives",
    "for kites",
    "by phone",
    "by email",
];

/// Fills the memory with `count` notes, and returns when they are saved.
pub(super) fn learn(db: &Database, count: usize) {
    let names = ["orders", "customers", "products", "items"];
    db.change(move |writer| {
        let mut ids: Vec<u64> = Vec::new();
        let mut abouts: Vec<&str> = Vec::new();
        let mut random = 77_u64;
        let mut below = |limit: usize| {
            random = random
                .wrapping_mul(6_364_136_223_846_793_005)
                .wrapping_add(1_442_695_040_888_963_407);
            (random >> 33) as usize % limit
        };
        for n in 0..count {
            writer.sign(["alex", "support-agent", "invoice-agent"][n % 3], None);
            let record = |collection: &str, id: usize| RecordRef {
                collection: collection.into(),
                id: id as u64 + 1,
            };
            let new = if let Some((topic, text, about, links)) = NOTES.get(n) {
                abouts.push(about);
                NewNote {
                    topic: (*topic).into(),
                    text: (*text).into(),
                    about: (!about.is_empty()).then(|| (*about).into()),
                    links: links.iter().map(|at| ids[*at]).collect(),
                    pinned: Some(n % 7 == 0),
                    cites: if n % 4 == 1 { vec![record("orders", 7 * n)] } else { Vec::new() },
                    ..NewNote::default()
                }
            } else {
                let about = names[[0, 0, 0, 1, 1, 1, 1, 2, 2, 3][below(10)]];
                let (thing, place) = (THINGS[n % 16], PLACES[n / 16 % 20]);
                let mut links = Vec::new();
                // Most notes name a note from shortly before, and a few an old one.
                for _ in 0..[0, 1, 1, 1, 2, 3][below(6)] {
                    // People write down what they learned about one thing after the other.
                    let same: Vec<usize> = (0..n).filter(|n| abouts[*n] == about).collect();
                    let other = match below(9) {
                        0 => below(n),
                        1..5 => same[same.len() - 1 - below(same.len().min(6))],
                        _ => same[below(same.len())],
                    };
                    links.push(ids[other]);
                }
                abouts.push(about);
                NewNote {
                    topic: format!("{thing} {place}"),
                    text: format!("What a colleague learned about the {thing} {place}."),
                    about: Some(about.into()),
                    links,
                    record: (below(5) == 0).then(|| below(400) as u64 + 1),
                    cites: (below(8) == 0).then(|| record(about, below(400))).into_iter().collect(),
                    ..NewNote::default()
                }
            };
            // The model needs some milliseconds for each, so a large sample has only some.
            let vector = if n < 400 { vector_of(&new.text_for_vector()) } else { None };
            ids.push(writer.remember(&NewNote { vector, ..new }, true)?.id);
        }
        Ok(())
    })
    .unwrap();
}
