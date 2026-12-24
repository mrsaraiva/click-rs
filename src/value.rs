//! Binding-safe semantic values used throughout parsing and invocation.
//!
//! `ClickValue` deliberately has a closed set of variants. Rust application
//! services and other process-local resources do not belong in this type; the
//! invocation layer owns those separately.

use std::cmp::Ordering;
use std::collections::HashSet;
use std::error::Error;
use std::fmt;
use std::hash::{Hash, Hasher};
use std::ops::Deref;

/// The canonical quiet-NaN representation used by [`ClickFloat`].
pub const CANONICAL_NAN_BITS: u64 = 0x7ff8_0000_0000_0000;

/// A canonical IEEE-754 binary64 value.
///
/// NaN payload and sign are not semantic. Signed zero remains significant.
#[derive(Clone, Copy, Default)]
pub struct ClickFloat(u64);

impl ClickFloat {
    /// Construct from an `f64`, canonicalizing every NaN.
    pub fn new(value: f64) -> Self {
        Self::from_bits(value.to_bits())
    }

    /// Construct from IEEE-754 bits, canonicalizing every NaN.
    pub fn from_bits(bits: u64) -> Self {
        let value = f64::from_bits(bits);
        if value.is_nan() {
            Self(CANONICAL_NAN_BITS)
        } else {
            Self(bits)
        }
    }

    /// Return the canonical IEEE-754 bits.
    pub const fn bits(self) -> u64 {
        self.0
    }

    /// Return the represented `f64`.
    pub fn get(self) -> f64 {
        f64::from_bits(self.0)
    }
}

impl From<f64> for ClickFloat {
    fn from(value: f64) -> Self {
        Self::new(value)
    }
}

impl PartialEq for ClickFloat {
    fn eq(&self, other: &Self) -> bool {
        self.0 == other.0
    }
}

impl Eq for ClickFloat {}

impl PartialOrd for ClickFloat {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

impl Ord for ClickFloat {
    fn cmp(&self, other: &Self) -> Ordering {
        self.get().total_cmp(&other.get())
    }
}

impl Hash for ClickFloat {
    fn hash<H: Hasher>(&self, state: &mut H) {
        self.0.hash(state);
    }
}

impl fmt::Debug for ClickFloat {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_tuple("ClickFloat").field(&self.get()).finish()
    }
}

/// A UTC-normalized civil instant with nanosecond precision.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct ClickDateTime {
    unix_seconds: i64,
    nanosecond: u32,
}

impl ClickDateTime {
    /// Earliest supported instant, `0000-01-01T00:00:00Z`.
    pub const MIN_UNIX_SECONDS: i64 = -62_167_219_200;
    /// Latest supported whole second, `9999-12-31T23:59:59Z`.
    pub const MAX_UNIX_SECONDS: i64 = 253_402_300_799;

    /// Construct a validated UTC instant.
    pub fn new(unix_seconds: i64, nanosecond: u32) -> Result<Self, ClickValueError> {
        if !(Self::MIN_UNIX_SECONDS..=Self::MAX_UNIX_SECONDS).contains(&unix_seconds) {
            return Err(ClickValueError::DateTimeOutOfRange { unix_seconds });
        }
        if nanosecond >= 1_000_000_000 {
            return Err(ClickValueError::InvalidNanosecond { nanosecond });
        }
        Ok(Self {
            unix_seconds,
            nanosecond,
        })
    }

    /// Whole seconds from `1970-01-01T00:00:00Z`.
    pub const fn unix_seconds(self) -> i64 {
        self.unix_seconds
    }

    /// Nanoseconds within the represented second.
    pub const fn nanosecond(self) -> u32 {
        self.nanosecond
    }
}

/// Stable discriminant for a [`ClickValue`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u8)]
pub enum ClickValueTag {
    Unset = 0,
    Null = 1,
    Bool = 2,
    I64 = 3,
    F64 = 4,
    String = 5,
    Bytes = 6,
    DateTime = 7,
    Uuid = 8,
    List = 9,
    Tuple = 10,
    Map = 11,
}

/// An insertion-ordered map with unique UTF-8 keys.
///
/// The entries are immutable after construction, so duplicate keys cannot be
/// introduced after validation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClickMap {
    entries: Vec<(String, ClickValue)>,
}

impl ClickMap {
    /// Construct a map transactionally, rejecting the complete input if any
    /// key is duplicated.
    pub fn new(entries: Vec<(String, ClickValue)>) -> Result<Self, ClickValueError> {
        let mut keys = HashSet::with_capacity(entries.len());
        for (key, _) in &entries {
            if !keys.insert(key.as_str()) {
                return Err(ClickValueError::DuplicateMapKey { key: key.clone() });
            }
        }
        Ok(Self { entries })
    }

    pub fn as_slice(&self) -> &[(String, ClickValue)] {
        &self.entries
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

impl Deref for ClickMap {
    type Target = [(String, ClickValue)];

    fn deref(&self) -> &Self::Target {
        self.as_slice()
    }
}

impl<'a> IntoIterator for &'a ClickMap {
    type Item = &'a (String, ClickValue);
    type IntoIter = std::slice::Iter<'a, (String, ClickValue)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.iter()
    }
}

impl IntoIterator for ClickMap {
    type Item = (String, ClickValue);
    type IntoIter = std::vec::IntoIter<(String, ClickValue)>;

    fn into_iter(self) -> Self::IntoIter {
        self.entries.into_iter()
    }
}

/// A closed, immutable-by-ownership semantic value for Click execution.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub enum ClickValue {
    /// No semantic value was produced.
    Unset,
    /// An intentional unit/empty value.
    #[default]
    Null,
    Bool(bool),
    I64(i64),
    F64(ClickFloat),
    String(String),
    Bytes(Vec<u8>),
    DateTime(ClickDateTime),
    /// UUID bytes in RFC 4122/network field order.
    Uuid([u8; 16]),
    List(Vec<ClickValue>),
    Tuple(Vec<ClickValue>),
    /// Insertion-ordered, unique UTF-8 keys.
    Map(ClickMap),
}

impl ClickValue {
    /// Construct a canonical floating-point value.
    pub fn f64(value: f64) -> Self {
        Self::F64(ClickFloat::new(value))
    }

    /// Construct an insertion-ordered map, rejecting duplicate keys.
    pub fn map(entries: Vec<(String, ClickValue)>) -> Result<Self, ClickValueError> {
        ClickMap::new(entries).map(Self::Map)
    }

    /// Return this value's stable tag.
    pub const fn tag(&self) -> ClickValueTag {
        match self {
            Self::Unset => ClickValueTag::Unset,
            Self::Null => ClickValueTag::Null,
            Self::Bool(_) => ClickValueTag::Bool,
            Self::I64(_) => ClickValueTag::I64,
            Self::F64(_) => ClickValueTag::F64,
            Self::String(_) => ClickValueTag::String,
            Self::Bytes(_) => ClickValueTag::Bytes,
            Self::DateTime(_) => ClickValueTag::DateTime,
            Self::Uuid(_) => ClickValueTag::Uuid,
            Self::List(_) => ClickValueTag::List,
            Self::Tuple(_) => ClickValueTag::Tuple,
            Self::Map(_) => ClickValueTag::Map,
        }
    }

    pub const fn is_unset(&self) -> bool {
        matches!(self, Self::Unset)
    }

    pub const fn is_null(&self) -> bool {
        matches!(self, Self::Null)
    }

    pub const fn as_bool(&self) -> Option<bool> {
        match self {
            Self::Bool(value) => Some(*value),
            _ => None,
        }
    }

    pub const fn as_i64(&self) -> Option<i64> {
        match self {
            Self::I64(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_f64(&self) -> Option<f64> {
        match self {
            Self::F64(value) => Some(value.get()),
            _ => None,
        }
    }

    pub fn as_str(&self) -> Option<&str> {
        match self {
            Self::String(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_bytes(&self) -> Option<&[u8]> {
        match self {
            Self::Bytes(value) => Some(value),
            _ => None,
        }
    }

    pub const fn as_datetime(&self) -> Option<ClickDateTime> {
        match self {
            Self::DateTime(value) => Some(*value),
            _ => None,
        }
    }

    pub fn as_uuid_bytes(&self) -> Option<&[u8; 16]> {
        match self {
            Self::Uuid(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_list(&self) -> Option<&[ClickValue]> {
        match self {
            Self::List(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_tuple(&self) -> Option<&[ClickValue]> {
        match self {
            Self::Tuple(value) => Some(value),
            _ => None,
        }
    }

    pub fn as_map(&self) -> Option<&[(String, ClickValue)]> {
        match self {
            Self::Map(value) => Some(value),
            _ => None,
        }
    }
}

impl From<()> for ClickValue {
    fn from(_: ()) -> Self {
        Self::Null
    }
}

impl From<bool> for ClickValue {
    fn from(value: bool) -> Self {
        Self::Bool(value)
    }
}

impl From<i64> for ClickValue {
    fn from(value: i64) -> Self {
        Self::I64(value)
    }
}

impl From<i32> for ClickValue {
    fn from(value: i32) -> Self {
        Self::I64(i64::from(value))
    }
}

impl From<f64> for ClickValue {
    fn from(value: f64) -> Self {
        Self::f64(value)
    }
}

impl From<String> for ClickValue {
    fn from(value: String) -> Self {
        Self::String(value)
    }
}

impl From<&str> for ClickValue {
    fn from(value: &str) -> Self {
        Self::String(value.to_owned())
    }
}

impl From<Vec<u8>> for ClickValue {
    fn from(value: Vec<u8>) -> Self {
        Self::Bytes(value)
    }
}

impl From<ClickDateTime> for ClickValue {
    fn from(value: ClickDateTime) -> Self {
        Self::DateTime(value)
    }
}

impl From<[u8; 16]> for ClickValue {
    fn from(value: [u8; 16]) -> Self {
        Self::Uuid(value)
    }
}

/// Rejection from constructing an invalid semantic value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ClickValueError {
    DuplicateMapKey { key: String },
    DateTimeOutOfRange { unix_seconds: i64 },
    InvalidNanosecond { nanosecond: u32 },
}

impl fmt::Display for ClickValueError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateMapKey { key } => write!(f, "duplicate ClickValue map key: {key:?}"),
            Self::DateTimeOutOfRange { unix_seconds } => {
                write!(
                    f,
                    "ClickValue datetime second is out of range: {unix_seconds}"
                )
            }
            Self::InvalidNanosecond { nanosecond } => {
                write!(f, "ClickValue nanosecond is out of range: {nanosecond}")
            }
        }
    }
}

impl Error for ClickValueError {}

/// Conversion into the closed semantic value model.
///
/// Custom Rust converters may implement this trait for their result type. The
/// conversion must copy all CLI-semantic data into `ClickValue`; process-local
/// services and open resources must return an error instead.
pub trait IntoClickValue {
    fn into_click_value(self) -> Result<ClickValue, String>;
}

macro_rules! infallible_into_click_value {
    ($($type:ty),+ $(,)?) => {
        $(
            impl IntoClickValue for $type {
                fn into_click_value(self) -> Result<ClickValue, String> {
                    Ok(self.into())
                }
            }
        )+
    };
}

infallible_into_click_value!(
    ClickValue,
    (),
    bool,
    i32,
    i64,
    f64,
    String,
    Vec<u8>,
    ClickDateTime,
    [u8; 16],
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn float_canonicalizes_nan_and_preserves_signed_zero() {
        let left = ClickValue::f64(f64::from_bits(0xfff0_0000_0000_0001));
        let right = ClickValue::f64(f64::NAN);
        assert_eq!(left, right);
        assert_ne!(ClickValue::f64(0.0), ClickValue::f64(-0.0));
    }

    #[test]
    fn map_is_ordered_and_rejects_duplicate_keys() {
        let value = ClickValue::map(vec![
            ("z".to_owned(), ClickValue::I64(1)),
            ("a".to_owned(), ClickValue::I64(2)),
        ])
        .unwrap();
        assert_eq!(value.as_map().unwrap()[0].0, "z");

        let error = ClickValue::map(vec![
            ("same".to_owned(), ClickValue::Null),
            ("same".to_owned(), ClickValue::Null),
        ])
        .unwrap_err();
        assert_eq!(
            error,
            ClickValueError::DuplicateMapKey {
                key: "same".to_owned()
            }
        );
    }

    #[test]
    fn datetime_validates_wire_fields() {
        assert!(ClickDateTime::new(0, 999_999_999).is_ok());
        assert_eq!(
            ClickDateTime::new(0, 1_000_000_000),
            Err(ClickValueError::InvalidNanosecond {
                nanosecond: 1_000_000_000
            })
        );
        assert!(ClickDateTime::new(ClickDateTime::MAX_UNIX_SECONDS + 1, 0).is_err());
    }

    #[test]
    fn tags_have_frozen_numeric_values() {
        let tags = [
            ClickValueTag::Unset,
            ClickValueTag::Null,
            ClickValueTag::Bool,
            ClickValueTag::I64,
            ClickValueTag::F64,
            ClickValueTag::String,
            ClickValueTag::Bytes,
            ClickValueTag::DateTime,
            ClickValueTag::Uuid,
            ClickValueTag::List,
            ClickValueTag::Tuple,
            ClickValueTag::Map,
        ];
        assert_eq!(
            tags.map(|tag| tag as u8),
            [0, 1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11]
        );
    }
}
