//! Fields with amounts of one currency.
//!
//! A record stores an amount as a decimal, and the schema has the currency.

use std::fmt;
use std::str::FromStr;

use lobster_store::{Direction, Feature};

use crate::database::damaged_schema;
use crate::error::InputError;
use crate::record::Reader;
use crate::rules::{SHOWN, broken};
use crate::writer::Writer;
use crate::{Decimal, Field, Result, Type, Value, keys};

/// The currencies of ISO 4217, list one, of 2026-09-17, with their digits after the point. Codes
/// without a number of digits, for example for gold, are not here.
///
/// Do not remove a code when a country stops its use: a file with it would not open.
const CURRENCIES: [(u8, &str); 4] = [
    (0, "BIF CLP DJF GNF ISK JPY KMF KRW PYG RWF UGX UYI VND VUV XAF XOF XPF"),
    (
        2,
        "AED AFN ALL AMD AOA ARS AUD AWG AZN BAM BBD BDT BMD BND BOB BOV BRL BSD BTN BWP BYN BZD \
         CAD CDF CHE CHF CHW CNY COP COU CRC CUP CVE CZK DKK DOP DZD EGP ERN ETB EUR FJD FKP GBP \
         GEL GHS GIP GMD GTQ GYD HKD HNL HTG HUF IDR ILS INR IRR JMD KES KGS KHR KPW KYD KZT LAK \
         LBP LKR LRD LSL MAD MDL MGA MKD MMK MNT MOP MRU MUR MVR MWK MXN MXV MYR MZN NAD NGN NIO \
         NOK NPR NZD PAB PEN PGK PHP PKR PLN QAR RON RSD RUB SAR SBD SCR SDG SEK SGD SHP SLE SOS \
         SRD SSP STN SVC SYP SZL THB TJS TMT TOP TRY TTD TWD TZS UAH USD USN UYU UZS VED VES WST \
         XAD XCD XCG YER ZAR ZMW ZWG",
    ),
    (3, "BHD IQD JOD KWD LYD OMR TND"),
    (4, "CLF UYW"),
];

/// A currency of ISO 4217, for example `EUR`.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Currency {
    code: &'static str,
    digits: u8,
}

impl Currency {
    /// The code with three letters.
    pub fn code(self) -> &'static str {
        self.code
    }

    /// The digits after the point: 2 for `EUR`, 0 for `JPY`.
    pub fn digits(self) -> u8 {
        self.digits
    }

    /// Returns `true` when the amount has no more digits than the currency.
    pub(crate) fn fits(self, amount: Decimal) -> bool {
        amount.round(self.digits.into()) == amount
    }
}

impl fmt::Display for Currency {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.code)
    }
}

impl FromStr for Currency {
    type Err = InputError;

    fn from_str(text: &str) -> std::result::Result<Self, InputError> {
        let all = || CURRENCIES.iter().flat_map(|(n, codes)| codes.split(' ').map(|c| (*n, c)));
        let found = all().find(|(_, code)| *code == text);
        found.map(|(digits, code)| Self { code, digits }).ok_or_else(|| {
            let error = InputError::unknown("currency", text, all().map(|(_, code)| code));
            let hint = "use a code of ISO 4217 in capital letters, for example: money EUR";
            if error.hint.is_some() { error } else { error.hint(hint) }
        })
    }
}

impl Value<'_> {
    /// The text for a person: an amount has all digits of its currency, so 12.5 is `12.50`.
    pub fn show(&self, ty: &Type) -> String {
        let text = self.to_string();
        match (self, ty) {
            (Self::Decimal(amount), Type::Money(currency))
                if currency.fits(*amount) && currency.digits > 0 =>
            {
                let (whole, part) = text.split_once('.').unwrap_or((&text, ""));
                format!("{whole}.{part:0<digits$}", digits = usize::from(currency.digits))
            }
            _ => text,
        }
    }
}

impl Writer<'_> {
    /// Changes a decimal field to amounts of one currency. It is an error when an amount has more
    /// digits than the currency, and then nothing changes.
    ///
    /// A money field cannot get another currency, because this does not convert its amounts.
    pub fn set_currency(&mut self, collection: &str, field: &str, currency: &str) -> Result<()> {
        let currency: Currency = currency.parse()?;
        let c = self.catalog.position(collection)?;
        let f = self.catalog.collections[c].field(field)?;
        let old = self.catalog.collections[c].fields[f].clone();
        let new = Field { ty: Type::Money(currency), ..old.clone() };
        if new == old {
            return Ok(());
        }
        if old.ty != Type::Decimal {
            return Err(InputError::new(format!("'{field}' is a {}", old.ty))
                .hint("only a decimal field can get a currency")
                .into());
        }
        new.check_rules()?;
        let records = self.txn.tree(&self.catalog.collections[c].records_tree())?;
        let mut range = records.range(&[], None, Direction::Forward)?;
        let (mut count, mut ids) = (0, Vec::new());
        while let Some(entry) = range.next_entry()? {
            let bytes = entry.value()?;
            self.change.work.step(bytes.len())?;
            if !Reader::new(&bytes, 0).nth(f)?.fits(&new.ty) {
                count += 1;
                if ids.len() < SHOWN {
                    ids.push(keys::id_of(entry.key()).ok_or_else(damaged_schema)?);
                }
            }
        }
        let digits = currency.digits;
        broken(
            count,
            &ids,
            &format!(
                "of {collection} have a '{field}' with more than {digits} digits after the point"
            ),
        )?;
        // The records and the index have decimals already.
        self.catalog.collections[c].fields[f] = new;
        self.must_read.insert(c);
        self.change_schema();
        Ok(self.txn.use_feature(Feature::Money)?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_has_all_codes_one_time() {
        let mut codes: Vec<&str> = CURRENCIES.iter().flat_map(|(_, c)| c.split(' ')).collect();
        assert!(codes.iter().all(|c| c.len() == 3 && c.bytes().all(|b| b.is_ascii_uppercase())));
        codes.sort_unstable();
        codes.dedup();
        assert_eq!(codes.len(), 17 + 139 + 7 + 2);
    }

    #[test]
    fn an_amount_shows_all_its_digits() {
        for (code, amount, text) in [
            ("EUR", "12.5", "12.50"),
            ("EUR", "-3", "-3.00"),
            ("EUR", "0.125", "0.125"),
            ("JPY", "1200", "1200"),
            ("KWD", "0.1", "0.100"),
        ] {
            let ty = Type::Money(code.parse().unwrap());
            assert_eq!(Value::Decimal(amount.parse().unwrap()).show(&ty), text);
        }
    }
}
