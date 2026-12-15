//! Verified types (core spec "Verified Types"), `Money` and `Range`.
//!
//! Each type can only be built through a validating constructor, so an invalid value
//! cannot exist. Deserialisation goes through the same validation.

use rust_decimal::Decimal;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::str::FromStr;

use crate::rules::{DomainError, DomainResult};

pub use iso_currency::Currency as CurrencyCode;

macro_rules! string_newtype {
    ($(#[$m:meta])* $name:ident, $kind:literal, $validate:expr) => {
        $(#[$m])*
        #[derive(Clone, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
        #[serde(try_from = "String", into = "String")]
        pub struct $name(String);

        impl $name {
            /// Validates (and normalises) `s`; this is the only way to build the type.
            pub fn parse(s: impl AsRef<str>) -> DomainResult<Self> {
                let f: fn(&str) -> Result<String, String> = $validate;
                f(s.as_ref()).map(Self).map_err(|m| DomainError::invalid($kind, m))
            }
            /// The validated string.
            pub fn as_str(&self) -> &str {
                &self.0
            }
        }
        impl TryFrom<String> for $name {
            type Error = DomainError;
            fn try_from(s: String) -> DomainResult<Self> {
                Self::parse(s)
            }
        }
        impl From<$name> for String {
            fn from(v: $name) -> String {
                v.0
            }
        }
        impl FromStr for $name {
            type Err = DomainError;
            fn from_str(s: &str) -> DomainResult<Self> {
                Self::parse(s)
            }
        }
        impl fmt::Display for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                f.write_str(&self.0)
            }
        }
        impl fmt::Debug for $name {
            fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
                write!(f, "{}({:?})", stringify!($name), self.0)
            }
        }
        impl AsRef<str> for $name {
            fn as_ref(&self) -> &str {
                &self.0
            }
        }
    };
}

/// Validator for [`NonEmptyString`]: trims, rejects empty.
fn non_empty_trimmed(s: &str) -> Result<String, String> {
    let t = s.trim();
    if t.is_empty() { Err("must not be empty".into()) } else { Ok(t.to_string()) }
}

string_newtype!(
    /// A string that is non-empty after trimming; stored trimmed.
    NonEmptyString,
    "non-empty string",
    non_empty_trimmed
);

string_newtype!(
    /// Markdown text: non-empty after trim, stored as-is (not trimmed, not rendered).
    Markdown,
    "markdown",
    |s| if s.trim().is_empty() { Err("must not be empty".into()) } else { Ok(s.to_string()) }
);

string_newtype!(
    /// A valid email address (stored trimmed).
    Email,
    "email",
    |s| {
        let t = s.trim();
        if email_address::EmailAddress::is_valid(t) {
            Ok(t.to_string())
        } else {
            Err(format!("{t:?} is not a valid email"))
        }
    }
);

string_newtype!(
    /// A phone number in E.164 form: `+` then 8–15 digits. Spaces, dashes, dots and
    /// parentheses in the input are removed.
    PhoneNumber,
    "phone number",
    |s| {
        let cleaned: String = s.chars().filter(|c| !matches!(c, ' ' | '-' | '.' | '(' | ')')).collect();
        let digits = cleaned.strip_prefix('+').ok_or_else(|| "must start with + and a country code".to_string())?;
        if (8..=15).contains(&digits.len()) && digits.chars().all(|c| c.is_ascii_digit()) && !digits.starts_with('0') {
            Ok(cleaned)
        } else {
            Err("must be + followed by 8–15 digits (E.164)".into())
        }
    }
);

string_newtype!(
    /// Exactly 4 ASCII digits.
    Last4,
    "last 4 digits",
    |s| {
        let t = s.trim();
        if t.len() == 4 && t.chars().all(|c| c.is_ascii_digit()) {
            Ok(t.to_string())
        } else {
            Err("must be exactly 4 digits".into())
        }
    }
);

string_newtype!(
    /// A bank routing number. 9 digits are checked with the US ABA checksum; other
    /// formats (non-US institutions) must be 4–34 alphanumeric characters.
    RoutingNumber,
    "routing number",
    |s| {
        let t: String = s.trim().chars().filter(|c| *c != ' ' && *c != '-').collect();
        if t.len() == 9 && t.chars().all(|c| c.is_ascii_digit()) {
            let d: Vec<u32> = t.chars().map(|c| c.to_digit(10).unwrap()).collect();
            let sum = 3 * (d[0] + d[3] + d[6]) + 7 * (d[1] + d[4] + d[7]) + (d[2] + d[5] + d[8]);
            if sum.is_multiple_of(10) { Ok(t) } else { Err("ABA checksum failed".into()) }
        } else if (4..=34).contains(&t.len()) && t.chars().all(|c| c.is_ascii_alphanumeric()) {
            Ok(t.to_uppercase())
        } else {
            Err("must be a 9-digit ABA number or 4–34 letters/digits".into())
        }
    }
);

/// A non-negative decimal percentage (`>= 0`). Values above 100 are allowed (e.g. extra credit).
#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize)]
#[serde(try_from = "Decimal", into = "Decimal")]
pub struct Percent(Decimal);

impl Percent {
    /// Validates `d >= 0` and normalises it (strips trailing zeros).
    pub fn new(d: Decimal) -> DomainResult<Self> {
        if d.is_sign_negative() && !d.is_zero() {
            Err(DomainError::invalid("percent", "must be >= 0"))
        } else {
            Ok(Self(d.normalize()))
        }
    }
    /// Parses a decimal string such as `"12.5"` (no `%` sign).
    pub fn parse(s: &str) -> DomainResult<Self> {
        Self::new(Decimal::from_str(s.trim()).map_err(|e| DomainError::invalid("percent", e.to_string()))?)
    }
    /// The percentage as a decimal (`12.5` means 12.5 %).
    pub fn value(&self) -> Decimal {
        self.0
    }
}
impl TryFrom<Decimal> for Percent {
    type Error = DomainError;
    fn try_from(d: Decimal) -> DomainResult<Self> {
        Self::new(d)
    }
}
impl From<Percent> for Decimal {
    fn from(p: Percent) -> Decimal {
        p.0
    }
}
impl fmt::Debug for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}%", self.0)
    }
}
impl fmt::Display for Percent {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.0)
    }
}

/// An exact amount in a currency.
///
/// **MO1** `amount.scale() <= currency.minor_units()`.
#[derive(Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "MoneyRepr", into = "MoneyRepr")]
pub struct Money {
    amount: Decimal,
    currency: CurrencyCode,
}

/// Amounts compare only within one currency; different currencies are unordered.
impl PartialOrd for Money {
    fn partial_cmp(&self, o: &Self) -> Option<std::cmp::Ordering> {
        (self.currency == o.currency).then(|| self.amount.cmp(&o.amount))
    }
}

#[derive(Serialize, Deserialize)]
/// Serde shape of [`Money`]: the amount as a decimal string (exact) plus the ISO code.
struct MoneyRepr {
    #[serde(with = "rust_decimal::serde::str")]
    amount: Decimal,
    currency: String,
}

impl Money {
    /// Validates **MO1** (no more decimal places than the currency allows) and normalises the amount.
    pub fn new(amount: Decimal, currency: CurrencyCode) -> DomainResult<Self> {
        let amount = amount.normalize();
        let minor = currency.exponent().unwrap_or(0) as u32;
        if amount.scale() > minor {
            return Err(DomainError::rule("MO1", format!("{currency} allows {minor} decimal places, got {amount}")));
        }
        Ok(Self { amount, currency })
    }
    /// Parses `"42.50"` with `currency`, or `"42.50 EUR"`.
    pub fn parse(s: &str, default_currency: Option<CurrencyCode>) -> DomainResult<Self> {
        let mut parts = s.split_whitespace();
        let amt = parts.next().ok_or_else(|| DomainError::invalid("money", "empty"))?;
        let amount = Decimal::from_str(amt).map_err(|e| DomainError::invalid("money", e.to_string()))?;
        let currency = match parts.next() {
            Some(code) => parse_currency(code)?,
            None => default_currency.ok_or_else(|| DomainError::invalid("money", "currency missing"))?,
        };
        Self::new(amount, currency)
    }
    /// The amount (may be negative, e.g. for reversals and debt balances).
    pub fn amount(&self) -> Decimal {
        self.amount
    }
    /// The ISO 4217 currency.
    pub fn currency(&self) -> CurrencyCode {
        self.currency
    }
    /// `amount > 0`.
    pub fn is_positive(&self) -> bool {
        self.amount > Decimal::ZERO
    }
    /// Adds two amounts of the same currency.
    pub fn checked_add(&self, o: &Money) -> Option<Money> {
        (self.currency == o.currency).then(|| Money { amount: self.amount + o.amount, currency: self.currency })
    }
    /// The same amount with the sign flipped.
    pub fn neg(&self) -> Money {
        Money { amount: -self.amount, currency: self.currency }
    }
    /// Zero in `currency`.
    pub fn zero(currency: CurrencyCode) -> Money {
        Money { amount: Decimal::ZERO, currency }
    }
}

/// Parses an ISO 4217 code like `USD`.
pub fn parse_currency(code: &str) -> DomainResult<CurrencyCode> {
    CurrencyCode::from_code(&code.trim().to_uppercase())
        .ok_or_else(|| DomainError::invalid("currency", format!("unknown currency {code:?}")))
}

impl TryFrom<MoneyRepr> for Money {
    type Error = DomainError;
    fn try_from(r: MoneyRepr) -> DomainResult<Self> {
        Money::new(r.amount, parse_currency(&r.currency)?)
    }
}
impl From<Money> for MoneyRepr {
    fn from(m: Money) -> Self {
        MoneyRepr { amount: m.amount, currency: m.currency.code().to_string() }
    }
}
impl fmt::Debug for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{} {}", self.amount, self.currency.code())
    }
}
impl fmt::Display for Money {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let minor = self.currency.exponent().unwrap_or(0) as u32;
        let mut a = self.amount;
        a.rescale(minor);
        write!(f, "{} {}", a, self.currency.code())
    }
}

/// `Range<T>` with **R1** `min <= max`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
pub struct Range<T> {
    min: T,
    max: T,
}

impl<T: PartialOrd> Range<T> {
    /// Checks **R1** (`min <= max`).
    pub fn new(min: T, max: T) -> DomainResult<Self> {
        if min <= max { Ok(Self { min, max }) } else { Err(DomainError::rule("R1", "min must be <= max")) }
    }
}
impl<T> Range<T> {
    /// Lower bound (inclusive).
    pub fn min(&self) -> &T {
        &self.min
    }
    /// Upper bound (inclusive).
    pub fn max(&self) -> &T {
        &self.max
    }
}

impl<'de, T: Deserialize<'de> + PartialOrd> Deserialize<'de> for Range<T> {
    fn deserialize<D: serde::Deserializer<'de>>(d: D) -> Result<Self, D::Error> {
        #[derive(Deserialize)]
        /// Serde shape of [`Range`], validated through [`Range::new`] on the way in.
        struct R<T> {
            min: T,
            max: T,
        }
        let r = R::<T>::deserialize(d)?;
        Range::new(r.min, r.max).map_err(serde::de::Error::custom)
    }
}

/// An availability schedule in OpenStreetMap `opening_hours` syntax, e.g. `Mo-Fr 09:00-17:00`.
/// Stored as the (trimmed) expression; validated with the `opening-hours-syntax` parser.
#[derive(Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(try_from = "String", into = "String")]
pub struct Availability(String);

impl Availability {
    /// Trims and validates the expression with the `opening-hours-syntax` parser.
    pub fn parse(s: impl AsRef<str>) -> DomainResult<Self> {
        let t = s.as_ref().trim();
        if t.is_empty() {
            return Err(DomainError::invalid("availability", "must not be empty"));
        }
        opening_hours_syntax::parse(t).map_err(|e| DomainError::invalid("availability", e.to_string()))?;
        Ok(Self(t.to_string()))
    }
    /// The stored expression.
    pub fn as_str(&self) -> &str {
        &self.0
    }
}
impl TryFrom<String> for Availability {
    type Error = DomainError;
    fn try_from(s: String) -> DomainResult<Self> {
        Self::parse(s)
    }
}
impl From<Availability> for String {
    fn from(a: Availability) -> String {
        a.0
    }
}
impl fmt::Debug for Availability {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Availability({:?})", self.0)
    }
}
