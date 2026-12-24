//! Parameter types for click-rs.
//!
//! This module provides the `TypeConverter` trait and all built-in types for
//! converting and validating command-line arguments.

use std::fmt;
use std::fs::{self, File as StdFile, OpenOptions};
use std::io::{self, Read, Write};
use std::path::{Path as StdPath, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

use chrono::{Datelike, Duration, NaiveDate, NaiveDateTime};
use uuid::Uuid;

use crate::error::{CallbackFamily, ClickError};
use crate::host::{
    FileKind, FilesystemHost, FilesystemHostError, InvocationLimits, LogicalCwd, PathFlavor,
};
use crate::value::{ClickDateTime, ClickFloat, ClickValue, ClickValueTag, IntoClickValue};

/// Format a float value like Python does (always show decimal point for whole numbers).
fn format_float(value: f64) -> String {
    if value.fract() == 0.0 && value.is_finite() {
        format!("{:.1}", value)
    } else {
        format!("{}", value)
    }
}

fn trim_ascii_edge_whitespace(value: &str) -> &str {
    value.trim_matches(|character| matches!(character, '\u{0009}'..='\u{000d}' | '\u{0020}'))
}

fn parse_click_float(value: &str) -> Option<f64> {
    if value.eq_ignore_ascii_case("nan")
        || value.eq_ignore_ascii_case("+nan")
        || value.eq_ignore_ascii_case("-nan")
    {
        return Some(f64::NAN);
    }
    if value.eq_ignore_ascii_case("inf")
        || value.eq_ignore_ascii_case("infinity")
        || value.eq_ignore_ascii_case("+inf")
        || value.eq_ignore_ascii_case("+infinity")
    {
        return Some(f64::INFINITY);
    }
    if value.eq_ignore_ascii_case("-inf") || value.eq_ignore_ascii_case("-infinity") {
        return Some(f64::NEG_INFINITY);
    }

    let bytes = value.as_bytes();
    let mut index = usize::from(matches!(bytes.first(), Some(b'+' | b'-')));
    let integer_start = index;
    while bytes.get(index).is_some_and(u8::is_ascii_digit) {
        index += 1;
    }
    let integer_digits = index - integer_start;

    let mut fraction_digits = 0;
    if bytes.get(index) == Some(&b'.') {
        index += 1;
        let fraction_start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        fraction_digits = index - fraction_start;
    }
    if integer_digits == 0 && fraction_digits == 0 {
        return None;
    }

    if matches!(bytes.get(index), Some(b'e' | b'E')) {
        index += 1;
        if matches!(bytes.get(index), Some(b'+' | b'-')) {
            index += 1;
        }
        let exponent_start = index;
        while bytes.get(index).is_some_and(u8::is_ascii_digit) {
            index += 1;
        }
        if exponent_start == index {
            return None;
        }
    }

    (index == bytes.len())
        .then(|| value.parse::<f64>().ok())
        .flatten()
}

// =============================================================================
// Canonical parameter type descriptors
// =============================================================================

/// Finite validation limits for an owned [`ParameterTypeDescriptor`] tree.
///
/// Counts and byte lengths use fixed-width fields so the same limits can be
/// projected through snapshots and foreign-language bindings without relying
/// on the native pointer width.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParameterTypeLimits {
    pub max_depth: u64,
    pub max_descriptors: u64,
    pub max_collection_items: u64,
    pub max_string_bytes: u64,
    pub max_total_string_bytes: u64,
}

impl ParameterTypeLimits {
    pub const DEFAULT_MAX_DEPTH: u64 = 32;
    pub const DEFAULT_MAX_DESCRIPTORS: u64 = 65_536;
    pub const DEFAULT_MAX_COLLECTION_ITEMS: u64 = 16_384;
    pub const DEFAULT_MAX_STRING_BYTES: u64 = 1024 * 1024;
    pub const DEFAULT_MAX_TOTAL_STRING_BYTES: u64 = 16 * 1024 * 1024;

    pub const HARD_MAX_DEPTH: u64 = 64;
    pub const HARD_MAX_DESCRIPTORS: u64 = 1_000_000;
    pub const HARD_MAX_COLLECTION_ITEMS: u64 = 65_536;
    pub const HARD_MAX_STRING_BYTES: u64 = 16 * 1024 * 1024;
    pub const HARD_MAX_TOTAL_STRING_BYTES: u64 = 64 * 1024 * 1024;
}

impl Default for ParameterTypeLimits {
    fn default() -> Self {
        Self {
            max_depth: Self::DEFAULT_MAX_DEPTH,
            max_descriptors: Self::DEFAULT_MAX_DESCRIPTORS,
            max_collection_items: Self::DEFAULT_MAX_COLLECTION_ITEMS,
            max_string_bytes: Self::DEFAULT_MAX_STRING_BYTES,
            max_total_string_bytes: Self::DEFAULT_MAX_TOTAL_STRING_BYTES,
        }
    }
}

/// A finite resource tracked while validating a parameter type descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParameterTypeLimit {
    Depth,
    Descriptors,
    CollectionItems,
    StringBytes,
    TotalStringBytes,
}

/// The stable reason a parameter type cannot participate in structured ABI
/// construction or invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum UnsupportedParameterType {
    /// The converter is supplied by Rust application code and has no closed
    /// foreign-language construction contract.
    CustomConverter,
    /// Conversion creates a Rust file resource or process stream.
    FileResource,
}

/// Stable numeric discriminant for [`ParameterTypeDescriptor`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
pub enum ParameterTypeTag {
    String = 1,
    Unprocessed = 2,
    Int = 3,
    Float = 4,
    Bool = 5,
    Uuid = 6,
    IntRange = 7,
    FloatRange = 8,
    DateTime = 9,
    Choice = 10,
    Path = 11,
    Tuple = 12,
    Custom = 13,
    ExcludedResource = 14,
}

/// A closed, owned description of parameter conversion semantics.
///
/// Construct a validated descriptor with [`ParameterTypeDescriptor::try_new`].
/// Collection order is semantic and is never sorted during validation.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParameterTypeKind {
    String,
    Int,
    Float,
    Bool,
    Uuid,
    Unprocessed,
    IntRange {
        min: Option<i64>,
        max: Option<i64>,
        min_open: bool,
        max_open: bool,
        clamp: bool,
    },
    FloatRange {
        min: Option<ClickFloat>,
        max: Option<ClickFloat>,
        min_open: bool,
        max_open: bool,
        clamp: bool,
    },
    DateTime {
        formats: Vec<String>,
    },
    Choice {
        choices: Vec<String>,
        case_sensitive: bool,
    },
    Path {
        exists: bool,
        file_okay: bool,
        dir_okay: bool,
        readable: bool,
        writable: bool,
        executable: bool,
        resolve_path: bool,
        allow_dash: bool,
    },
    Tuple {
        elements: Vec<ParameterTypeDescriptor>,
    },
    Unsupported {
        name: String,
        reason: UnsupportedParameterType,
    },
}

/// A validated, immutable parameter type descriptor.
///
/// Its private payload prevents callers from bypassing finite limits and
/// semantic validation after construction.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct ParameterTypeDescriptor {
    kind: ParameterTypeKind,
}

impl ParameterTypeDescriptor {
    /// Validate and own a descriptor using the default finite limits.
    pub fn try_new(kind: ParameterTypeKind) -> Result<Self, ParameterTypeDescriptorError> {
        Self::try_new_with_limits(kind, ParameterTypeLimits::default())
    }

    /// Validate and own a descriptor using caller-supplied finite limits.
    pub fn try_new_with_limits(
        kind: ParameterTypeKind,
        limits: ParameterTypeLimits,
    ) -> Result<Self, ParameterTypeDescriptorError> {
        let descriptor = Self { kind };
        descriptor.validate(limits)?;
        Ok(descriptor)
    }

    /// Construct an explicit unsupported descriptor after validating the
    /// borrowed name before allocating its owned copy.
    pub fn try_unsupported_with_limits(
        name: &str,
        reason: UnsupportedParameterType,
        limits: ParameterTypeLimits,
    ) -> Result<Self, ParameterTypeDescriptorError> {
        preflight_unsupported_name(name, limits)?;
        Self::try_new_with_limits(
            ParameterTypeKind::Unsupported {
                name: name.to_owned(),
                reason,
            },
            limits,
        )
    }

    /// Borrow the closed descriptor payload.
    pub const fn kind(&self) -> &ParameterTypeKind {
        &self.kind
    }

    /// Return the descriptor's stable numeric type tag.
    pub const fn tag(&self) -> ParameterTypeTag {
        match self.kind {
            ParameterTypeKind::String => ParameterTypeTag::String,
            ParameterTypeKind::Int => ParameterTypeTag::Int,
            ParameterTypeKind::Float => ParameterTypeTag::Float,
            ParameterTypeKind::Bool => ParameterTypeTag::Bool,
            ParameterTypeKind::Uuid => ParameterTypeTag::Uuid,
            ParameterTypeKind::Unprocessed => ParameterTypeTag::Unprocessed,
            ParameterTypeKind::IntRange { .. } => ParameterTypeTag::IntRange,
            ParameterTypeKind::FloatRange { .. } => ParameterTypeTag::FloatRange,
            ParameterTypeKind::DateTime { .. } => ParameterTypeTag::DateTime,
            ParameterTypeKind::Choice { .. } => ParameterTypeTag::Choice,
            ParameterTypeKind::Path { .. } => ParameterTypeTag::Path,
            ParameterTypeKind::Tuple { .. } => ParameterTypeTag::Tuple,
            ParameterTypeKind::Unsupported { reason, .. } => match reason {
                UnsupportedParameterType::CustomConverter => ParameterTypeTag::Custom,
                UnsupportedParameterType::FileResource => ParameterTypeTag::ExcludedResource,
            },
        }
    }

    /// The semantic [`ClickValue`] tag produced by this converter.
    pub const fn value_tag(&self) -> Option<ClickValueTag> {
        match self.kind {
            ParameterTypeKind::String
            | ParameterTypeKind::Choice { .. }
            | ParameterTypeKind::Path { .. }
            | ParameterTypeKind::Unprocessed => Some(ClickValueTag::String),
            ParameterTypeKind::Int | ParameterTypeKind::IntRange { .. } => Some(ClickValueTag::I64),
            ParameterTypeKind::Float | ParameterTypeKind::FloatRange { .. } => {
                Some(ClickValueTag::F64)
            }
            ParameterTypeKind::Bool => Some(ClickValueTag::Bool),
            ParameterTypeKind::Uuid => Some(ClickValueTag::Uuid),
            ParameterTypeKind::DateTime { .. } => Some(ClickValueTag::DateTime),
            ParameterTypeKind::Tuple { .. } => Some(ClickValueTag::Tuple),
            ParameterTypeKind::Unsupported { .. } => None,
        }
    }

    /// Number of raw values consumed by one converted occurrence.
    ///
    /// Unsupported converters have no structured arity contract.
    pub fn arity(&self) -> Option<u32> {
        match &self.kind {
            ParameterTypeKind::Tuple { elements } => u32::try_from(elements.len()).ok(),
            ParameterTypeKind::Unsupported { .. } => None,
            _ => Some(1),
        }
    }

    /// Revalidate this immutable tree against a possibly tighter budget.
    pub fn validate(
        &self,
        limits: ParameterTypeLimits,
    ) -> Result<(), ParameterTypeDescriptorError> {
        validate_parameter_type_limits(limits)?;

        let mut budget = ParameterTypeBudget::default();
        self.validate_inner(limits, 0, &mut budget)
    }

    fn validate_inner(
        &self,
        limits: ParameterTypeLimits,
        depth: u64,
        budget: &mut ParameterTypeBudget,
    ) -> Result<(), ParameterTypeDescriptorError> {
        check_parameter_limit(ParameterTypeLimit::Depth, depth, limits.max_depth)?;
        budget.descriptors = budget.descriptors.saturating_add(1);
        check_parameter_limit(
            ParameterTypeLimit::Descriptors,
            budget.descriptors,
            limits.max_descriptors,
        )?;

        match &self.kind {
            ParameterTypeKind::String
            | ParameterTypeKind::Int
            | ParameterTypeKind::Float
            | ParameterTypeKind::Bool
            | ParameterTypeKind::Uuid
            | ParameterTypeKind::Unprocessed => {}
            ParameterTypeKind::IntRange {
                min,
                max,
                min_open,
                max_open,
                ..
            } => validate_int_range(*min, *max, *min_open, *max_open)?,
            ParameterTypeKind::FloatRange {
                min,
                max,
                min_open,
                max_open,
                clamp,
            } => validate_float_range(*min, *max, *min_open, *max_open, *clamp)?,
            ParameterTypeKind::DateTime { formats } => {
                validate_nonempty_collection(formats.len(), ParameterTypeCollection::DateTime)?;
                add_collection_items(formats.len(), limits, budget)?;
                validate_datetime_formats(formats)?;
                for format in formats {
                    add_string(format, limits, budget)?;
                }
            }
            ParameterTypeKind::Choice {
                choices,
                case_sensitive,
            } => {
                validate_nonempty_collection(choices.len(), ParameterTypeCollection::Choice)?;
                add_collection_items(choices.len(), limits, budget)?;
                validate_choices(choices, *case_sensitive)?;
                for choice in choices {
                    add_string(choice, limits, budget)?;
                }
            }
            ParameterTypeKind::Path {
                file_okay,
                dir_okay,
                ..
            } => {
                if !file_okay && !dir_okay {
                    return Err(ParameterTypeDescriptorError::InvalidPathConstraints);
                }
            }
            ParameterTypeKind::Tuple { elements } => {
                validate_nonempty_collection(elements.len(), ParameterTypeCollection::Tuple)?;
                add_collection_items(elements.len(), limits, budget)?;
                for element in elements {
                    element.validate_inner(limits, depth.saturating_add(1), budget)?;
                }
            }
            ParameterTypeKind::Unsupported { name, .. } => {
                if name.is_empty() {
                    return Err(ParameterTypeDescriptorError::EmptyString {
                        field: ParameterTypeStringField::UnsupportedName,
                    });
                }
                add_string(name, limits, budget)?;
            }
        }
        Ok(())
    }
}

#[derive(Debug, Default)]
struct ParameterTypeBudget {
    descriptors: u64,
    collection_items: u64,
    total_string_bytes: u64,
}

/// A collection field in a type descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParameterTypeCollection {
    DateTime,
    Choice,
    Tuple,
}

/// A string field in a type descriptor.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParameterTypeStringField {
    DateTimeFormat,
    Choice,
    UnsupportedName,
}

/// Why a canonical parameter type descriptor was rejected.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ParameterTypeDescriptorError {
    LimitExceeded {
        limit: ParameterTypeLimit,
        actual: u64,
        maximum: u64,
    },
    InvalidLimit {
        limit: ParameterTypeLimit,
        value: u64,
        hard_maximum: u64,
    },
    EmptyCollection {
        collection: ParameterTypeCollection,
    },
    EmptyString {
        field: ParameterTypeStringField,
    },
    DuplicateString {
        field: ParameterTypeStringField,
        value: String,
    },
    InvalidDateTimeFormat {
        value: String,
    },
    InvalidIntRange,
    InvalidFloatRange,
    NonFiniteFloatRangeBound,
    OpenFloatRangeCannotClamp,
    InvalidPathConstraints,
}

impl fmt::Display for ParameterTypeDescriptorError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::LimitExceeded {
                limit,
                actual,
                maximum,
            } => write!(
                f,
                "parameter type {limit:?} limit exceeded: {actual} > {maximum}"
            ),
            Self::InvalidLimit {
                limit,
                value,
                hard_maximum,
            } => write!(
                f,
                "invalid parameter type {limit:?} limit: {value}; expected 1..={hard_maximum}"
            ),
            Self::EmptyCollection { collection } => {
                write!(
                    f,
                    "parameter type {collection:?} collection must not be empty"
                )
            }
            Self::EmptyString { field } => {
                write!(f, "parameter type {field:?} must not be empty")
            }
            Self::DuplicateString { field, value } => {
                write!(f, "duplicate parameter type {field:?}: {value:?}")
            }
            Self::InvalidDateTimeFormat { value } => {
                write!(f, "invalid datetime format: {value:?}")
            }
            Self::InvalidIntRange => write!(f, "integer range has no representable values"),
            Self::InvalidFloatRange => write!(f, "float range has no representable values"),
            Self::NonFiniteFloatRangeBound => {
                write!(f, "float range bounds must be finite")
            }
            Self::OpenFloatRangeCannotClamp => {
                write!(f, "open float range bounds cannot be clamped")
            }
            Self::InvalidPathConstraints => {
                write!(f, "path type cannot reject both files and directories")
            }
        }
    }
}

impl std::error::Error for ParameterTypeDescriptorError {}

fn check_parameter_limit(
    limit: ParameterTypeLimit,
    actual: u64,
    maximum: u64,
) -> Result<(), ParameterTypeDescriptorError> {
    if actual > maximum {
        return Err(ParameterTypeDescriptorError::LimitExceeded {
            limit,
            actual,
            maximum,
        });
    }
    Ok(())
}

fn validate_parameter_type_limits(
    limits: ParameterTypeLimits,
) -> Result<(), ParameterTypeDescriptorError> {
    for (limit, value, hard_maximum) in [
        (
            ParameterTypeLimit::Depth,
            limits.max_depth,
            ParameterTypeLimits::HARD_MAX_DEPTH,
        ),
        (
            ParameterTypeLimit::Descriptors,
            limits.max_descriptors,
            ParameterTypeLimits::HARD_MAX_DESCRIPTORS,
        ),
        (
            ParameterTypeLimit::CollectionItems,
            limits.max_collection_items,
            ParameterTypeLimits::HARD_MAX_COLLECTION_ITEMS,
        ),
        (
            ParameterTypeLimit::StringBytes,
            limits.max_string_bytes,
            ParameterTypeLimits::HARD_MAX_STRING_BYTES,
        ),
        (
            ParameterTypeLimit::TotalStringBytes,
            limits.max_total_string_bytes,
            ParameterTypeLimits::HARD_MAX_TOTAL_STRING_BYTES,
        ),
    ] {
        if value == 0 || value > hard_maximum {
            return Err(ParameterTypeDescriptorError::InvalidLimit {
                limit,
                value,
                hard_maximum,
            });
        }
    }
    Ok(())
}

fn add_collection_items(
    count: usize,
    limits: ParameterTypeLimits,
    budget: &mut ParameterTypeBudget,
) -> Result<(), ParameterTypeDescriptorError> {
    let count = u64::try_from(count).unwrap_or(u64::MAX);
    budget.collection_items = budget.collection_items.saturating_add(count);
    check_parameter_limit(
        ParameterTypeLimit::CollectionItems,
        budget.collection_items,
        limits.max_collection_items,
    )
}

fn add_string(
    value: &str,
    limits: ParameterTypeLimits,
    budget: &mut ParameterTypeBudget,
) -> Result<(), ParameterTypeDescriptorError> {
    let bytes = u64::try_from(value.len()).unwrap_or(u64::MAX);
    check_parameter_limit(
        ParameterTypeLimit::StringBytes,
        bytes,
        limits.max_string_bytes,
    )?;
    budget.total_string_bytes = budget.total_string_bytes.saturating_add(bytes);
    check_parameter_limit(
        ParameterTypeLimit::TotalStringBytes,
        budget.total_string_bytes,
        limits.max_total_string_bytes,
    )
}

fn preflight_descriptor_strings(
    values: &[String],
    collection: ParameterTypeCollection,
    limits: ParameterTypeLimits,
) -> Result<(), ParameterTypeDescriptorError> {
    let mut budget = ParameterTypeBudget::default();
    validate_parameter_type_limits(limits)?;
    check_parameter_limit(ParameterTypeLimit::Depth, 0, limits.max_depth)?;
    budget.descriptors = 1;
    check_parameter_limit(
        ParameterTypeLimit::Descriptors,
        budget.descriptors,
        limits.max_descriptors,
    )?;
    validate_nonempty_collection(values.len(), collection)?;
    add_collection_items(values.len(), limits, &mut budget)?;
    for value in values {
        add_string(value, limits, &mut budget)?;
    }
    Ok(())
}

fn preflight_descriptor_collection(
    count: usize,
    collection: ParameterTypeCollection,
    limits: ParameterTypeLimits,
) -> Result<(), ParameterTypeDescriptorError> {
    let mut budget = ParameterTypeBudget::default();
    validate_parameter_type_limits(limits)?;
    check_parameter_limit(ParameterTypeLimit::Depth, 0, limits.max_depth)?;
    validate_nonempty_collection(count, collection)?;
    add_collection_items(count, limits, &mut budget)?;
    let child_count = u64::try_from(count).unwrap_or(u64::MAX);
    check_parameter_limit(
        ParameterTypeLimit::Descriptors,
        1_u64.saturating_add(child_count),
        limits.max_descriptors,
    )
}

fn preflight_unsupported_name(
    name: &str,
    limits: ParameterTypeLimits,
) -> Result<(), ParameterTypeDescriptorError> {
    let mut budget = ParameterTypeBudget::default();
    validate_parameter_type_limits(limits)?;
    check_parameter_limit(ParameterTypeLimit::Depth, 0, limits.max_depth)?;
    check_parameter_limit(ParameterTypeLimit::Descriptors, 1, limits.max_descriptors)?;
    if name.is_empty() {
        return Err(ParameterTypeDescriptorError::EmptyString {
            field: ParameterTypeStringField::UnsupportedName,
        });
    }
    add_string(name, limits, &mut budget)
}

fn validate_nonempty_collection(
    len: usize,
    collection: ParameterTypeCollection,
) -> Result<(), ParameterTypeDescriptorError> {
    if len == 0 {
        return Err(ParameterTypeDescriptorError::EmptyCollection { collection });
    }
    Ok(())
}

fn validate_datetime_formats(formats: &[String]) -> Result<(), ParameterTypeDescriptorError> {
    const MAX_FORMATS: usize = 64;
    if formats.len() > MAX_FORMATS {
        return Err(ParameterTypeDescriptorError::LimitExceeded {
            limit: ParameterTypeLimit::CollectionItems,
            actual: u64::try_from(formats.len()).unwrap_or(u64::MAX),
            maximum: MAX_FORMATS as u64,
        });
    }
    for (index, format) in formats.iter().enumerate() {
        if format.is_empty() {
            return Err(ParameterTypeDescriptorError::EmptyString {
                field: ParameterTypeStringField::DateTimeFormat,
            });
        }
        if formats[..index].contains(format) {
            return Err(ParameterTypeDescriptorError::DuplicateString {
                field: ParameterTypeStringField::DateTimeFormat,
                value: format.clone(),
            });
        }
        validate_datetime_format(format)?;
    }
    Ok(())
}

fn validate_datetime_format(format: &str) -> Result<(), ParameterTypeDescriptorError> {
    const YEAR: u16 = 1 << 0;
    const MONTH: u16 = 1 << 1;
    const DAY: u16 = 1 << 2;
    const HOUR: u16 = 1 << 3;
    const MINUTE: u16 = 1 << 4;
    const SECOND: u16 = 1 << 5;
    const FRACTION: u16 = 1 << 6;
    const OFFSET: u16 = 1 << 7;

    let bytes = format.as_bytes();
    let mut directives = 0_u16;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        let Some(directive) = bytes.get(index + 1).copied() else {
            return Err(ParameterTypeDescriptorError::InvalidDateTimeFormat {
                value: format.to_owned(),
            });
        };
        index += 2;
        let bit = match directive {
            b'%' => continue,
            b'Y' => YEAR,
            b'm' => MONTH,
            b'd' => DAY,
            b'H' => HOUR,
            b'M' => MINUTE,
            b'S' => SECOND,
            b'f' => FRACTION,
            b'z' => OFFSET,
            _ => {
                return Err(ParameterTypeDescriptorError::InvalidDateTimeFormat {
                    value: format.to_owned(),
                })
            }
        };
        if directives & bit != 0 {
            return Err(ParameterTypeDescriptorError::InvalidDateTimeFormat {
                value: format.to_owned(),
            });
        }
        directives |= bit;
    }

    let has_date = directives & (YEAR | MONTH | DAY) == YEAR | MONTH | DAY;
    let time = directives & (HOUR | MINUTE | SECOND);
    let has_complete_time = time == HOUR | MINUTE | SECOND;
    let has_no_time = time == 0;
    let fraction_valid = directives & FRACTION == 0 || directives & SECOND != 0;
    let offset_valid = directives & OFFSET == 0 || has_complete_time;
    if !has_date || (!has_complete_time && !has_no_time) || !fraction_valid || !offset_valid {
        return Err(ParameterTypeDescriptorError::InvalidDateTimeFormat {
            value: format.to_owned(),
        });
    }
    Ok(())
}

#[derive(Debug, Clone, PartialEq, Eq)]
enum PortableDateTimeToken {
    Literal(String),
    Year,
    Month,
    Day,
    Hour,
    Minute,
    Second,
    Fraction,
    Offset,
}

#[derive(Debug, Clone, Copy, Default)]
struct PortableDateTimeParts {
    year: i32,
    month: u32,
    day: u32,
    hour: u32,
    minute: u32,
    second: u32,
    nanosecond: u32,
    offset_seconds: Option<i32>,
}

fn push_datetime_literal(tokens: &mut Vec<PortableDateTimeToken>, literal: &str) {
    if let Some(PortableDateTimeToken::Literal(previous)) = tokens.last_mut() {
        previous.push_str(literal);
    } else {
        tokens.push(PortableDateTimeToken::Literal(literal.to_owned()));
    }
}

fn tokenize_datetime_format(format: &str) -> Option<Vec<PortableDateTimeToken>> {
    let bytes = format.as_bytes();
    let mut tokens = Vec::new();
    let mut literal_start = 0;
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] != b'%' {
            index += 1;
            continue;
        }
        if literal_start < index {
            push_datetime_literal(&mut tokens, &format[literal_start..index]);
        }
        let directive = *bytes.get(index + 1)?;
        index += 2;
        match directive {
            b'%' => push_datetime_literal(&mut tokens, "%"),
            b'Y' => tokens.push(PortableDateTimeToken::Year),
            b'm' => tokens.push(PortableDateTimeToken::Month),
            b'd' => tokens.push(PortableDateTimeToken::Day),
            b'H' => tokens.push(PortableDateTimeToken::Hour),
            b'M' => tokens.push(PortableDateTimeToken::Minute),
            b'S' => tokens.push(PortableDateTimeToken::Second),
            b'f' => tokens.push(PortableDateTimeToken::Fraction),
            b'z' => tokens.push(PortableDateTimeToken::Offset),
            _ => return None,
        }
        literal_start = index;
    }
    if literal_start < format.len() {
        push_datetime_literal(&mut tokens, &format[literal_start..]);
    }
    Some(tokens)
}

fn parse_fixed_ascii_digits(value: &str, width: usize) -> Option<(u32, &str)> {
    let bytes = value.as_bytes();
    let digits = bytes.get(..width)?;
    if !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let number = digits.iter().fold(0_u32, |number, digit| {
        number * 10 + u32::from(*digit - b'0')
    });
    Some((number, &value[width..]))
}

fn parse_datetime_token_sequence<'a>(
    tokens: &[PortableDateTimeToken],
    mut value: &'a str,
    mut parts: PortableDateTimeParts,
) -> Option<(&'a str, PortableDateTimeParts)> {
    for token in tokens {
        match token {
            PortableDateTimeToken::Literal(literal) => {
                value = value.strip_prefix(literal)?;
            }
            PortableDateTimeToken::Year
            | PortableDateTimeToken::Month
            | PortableDateTimeToken::Day
            | PortableDateTimeToken::Hour
            | PortableDateTimeToken::Minute
            | PortableDateTimeToken::Second => {
                let width = if matches!(token, PortableDateTimeToken::Year) {
                    4
                } else {
                    2
                };
                let (number, remaining) = parse_fixed_ascii_digits(value, width)?;
                match token {
                    PortableDateTimeToken::Year => {
                        parts.year = i32::try_from(number).ok()?;
                    }
                    PortableDateTimeToken::Month => parts.month = number,
                    PortableDateTimeToken::Day => parts.day = number,
                    PortableDateTimeToken::Hour => parts.hour = number,
                    PortableDateTimeToken::Minute => parts.minute = number,
                    PortableDateTimeToken::Second => parts.second = number,
                    _ => return None,
                }
                value = remaining;
            }
            PortableDateTimeToken::Fraction => return None,
            PortableDateTimeToken::Offset => {
                if let Some(remaining) = value.strip_prefix('Z') {
                    parts.offset_seconds = Some(0);
                    value = remaining;
                    continue;
                }
                let sign = match value.as_bytes().first()? {
                    b'+' => 1,
                    b'-' => -1,
                    _ => return None,
                };
                let (hour, remaining) = parse_fixed_ascii_digits(&value[1..], 2)?;
                let remaining = remaining.strip_prefix(':')?;
                let (minute, remaining) = parse_fixed_ascii_digits(remaining, 2)?;
                if hour > 23 || minute > 59 {
                    return None;
                }
                parts.offset_seconds = Some(sign * i32::try_from(hour * 3600 + minute * 60).ok()?);
                value = remaining;
            }
        }
    }
    Some((value, parts))
}

fn parse_datetime_tokens(
    tokens: &[PortableDateTimeToken],
    value: &str,
) -> Option<PortableDateTimeParts> {
    let fraction_index = tokens
        .iter()
        .position(|token| matches!(token, PortableDateTimeToken::Fraction));
    let Some(fraction_index) = fraction_index else {
        let (remaining, parts) =
            parse_datetime_token_sequence(tokens, value, PortableDateTimeParts::default())?;
        return remaining.is_empty().then_some(parts);
    };

    let (prefix, suffix_with_fraction) = tokens.split_at(fraction_index);
    let suffix = suffix_with_fraction.get(1..)?;
    let (value, parts) =
        parse_datetime_token_sequence(prefix, value, PortableDateTimeParts::default())?;
    let digit_count = value
        .as_bytes()
        .iter()
        .take(9)
        .take_while(|byte| byte.is_ascii_digit())
        .count();
    for width in 1..=digit_count {
        let (fraction, remaining) = parse_fixed_ascii_digits(value, width)?;
        let mut next = parts;
        next.nanosecond = fraction.checked_mul(10_u32.pow(9 - width as u32))?;
        if let Some((remaining, parsed)) = parse_datetime_token_sequence(suffix, remaining, next) {
            if remaining.is_empty() {
                return Some(parsed);
            }
        }
    }
    None
}

fn parse_portable_datetime(value: &str, format: &str) -> Option<NaiveDateTime> {
    let tokens = tokenize_datetime_format(format)?;
    let parts = parse_datetime_tokens(&tokens, value)?;
    let date = NaiveDate::from_ymd_opt(parts.year, parts.month, parts.day)?;
    let local = date.and_hms_nano_opt(parts.hour, parts.minute, parts.second, parts.nanosecond)?;
    let normalized = match parts.offset_seconds {
        Some(offset) => local.checked_sub_signed(Duration::seconds(i64::from(offset)))?,
        None => local,
    };
    (0..=9999)
        .contains(&normalized.year())
        .then_some(normalized)
}

fn validate_choices(
    choices: &[String],
    case_sensitive: bool,
) -> Result<(), ParameterTypeDescriptorError> {
    for (index, choice) in choices.iter().enumerate() {
        let duplicate = choices[..index].iter().any(|previous| {
            if case_sensitive {
                previous == choice
            } else {
                previous.to_lowercase() == choice.to_lowercase()
            }
        });
        if duplicate {
            return Err(ParameterTypeDescriptorError::DuplicateString {
                field: ParameterTypeStringField::Choice,
                value: choice.clone(),
            });
        }
    }
    Ok(())
}

fn validate_int_range(
    min: Option<i64>,
    max: Option<i64>,
    min_open: bool,
    max_open: bool,
) -> Result<(), ParameterTypeDescriptorError> {
    let effective_min = match (min, min_open) {
        (Some(value), true) => value.checked_add(1),
        (value, false) => value,
        (None, true) => None,
    };
    let effective_max = match (max, max_open) {
        (Some(value), true) => value.checked_sub(1),
        (value, false) => value,
        (None, true) => None,
    };
    if (min.is_some() && effective_min.is_none()) || (max.is_some() && effective_max.is_none()) {
        return Err(ParameterTypeDescriptorError::InvalidIntRange);
    }
    if effective_min
        .zip(effective_max)
        .is_some_and(|(min, max)| min > max)
    {
        return Err(ParameterTypeDescriptorError::InvalidIntRange);
    }
    Ok(())
}

fn validate_float_range(
    min: Option<ClickFloat>,
    max: Option<ClickFloat>,
    min_open: bool,
    max_open: bool,
    clamp: bool,
) -> Result<(), ParameterTypeDescriptorError> {
    if min
        .into_iter()
        .chain(max)
        .any(|bound| !bound.get().is_finite())
    {
        return Err(ParameterTypeDescriptorError::NonFiniteFloatRangeBound);
    }
    if clamp && (min_open || max_open) {
        return Err(ParameterTypeDescriptorError::OpenFloatRangeCannotClamp);
    }
    if min.zip(max).is_some_and(|(min, max)| {
        min.get() > max.get() || (min.get() == max.get() && (min_open || max_open))
    }) {
        return Err(ParameterTypeDescriptorError::InvalidFloatRange);
    }
    Ok(())
}

// =============================================================================
// TypeConverter Trait
// =============================================================================

/// Explicit host-independent inputs available during parameter conversion.
///
/// This view borrows one invocation's immutable logical cwd and optional
/// filesystem capability. Converters must not consult ambient process state.
#[derive(Clone, Copy)]
pub struct TypeConversionContext<'a> {
    logical_cwd: &'a LogicalCwd,
    filesystem: Option<&'a dyn FilesystemHost>,
    max_path_bytes: u64,
}

impl<'a> TypeConversionContext<'a> {
    /// Construct a conversion view from explicit invocation inputs.
    pub fn new(
        logical_cwd: &'a LogicalCwd,
        filesystem: Option<&'a dyn FilesystemHost>,
        max_path_bytes: u64,
    ) -> Result<Self, TypeConversionContextError> {
        if max_path_bytes > InvocationLimits::HARD.path_bytes {
            return Err(TypeConversionContextError::InvalidPathByteLimit {
                value: max_path_bytes,
                hard_maximum: InvocationLimits::HARD.path_bytes,
            });
        }
        Ok(Self {
            logical_cwd,
            filesystem,
            max_path_bytes,
        })
    }

    /// The invocation's immutable logical cwd.
    pub const fn logical_cwd(self) -> &'a LogicalCwd {
        self.logical_cwd
    }

    /// Host-independent syntax used for paths and path-list values.
    pub fn path_flavor(self) -> PathFlavor {
        self.logical_cwd.flavor()
    }

    /// The invocation's filesystem capability, when supplied.
    pub const fn filesystem(self) -> Option<&'a dyn FilesystemHost> {
        self.filesystem
    }

    /// Maximum UTF-8 bytes accepted for input and resolved path text.
    pub const fn max_path_bytes(self) -> u64 {
        self.max_path_bytes
    }
}

/// Invalid explicit conversion inputs.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum TypeConversionContextError {
    /// The path-byte limit exceeds the stable hard ceiling.
    #[error("invalid path byte limit {value}; expected 0..={hard_maximum}")]
    InvalidPathByteLimit { value: u64, hard_maximum: u64 },
}

impl fmt::Debug for TypeConversionContext<'_> {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("TypeConversionContext")
            .field("logical_cwd", &self.logical_cwd)
            .field("path_flavor", &self.logical_cwd.flavor())
            .field("has_filesystem", &self.filesystem.is_some())
            .field("max_path_bytes", &self.max_path_bytes)
            .finish()
    }
}

/// A parameter conversion failure with explicit host failures kept structured.
#[derive(Debug, thiserror::Error)]
pub enum TypeConversionError {
    /// User input was not valid for the selected converter.
    #[error("{0}")]
    InvalidValue(String),
    /// An explicit invocation capability failed.
    #[error(transparent)]
    Click(#[from] ClickError),
}

impl TypeConversionError {
    fn invalid(message: impl Into<String>) -> Self {
        Self::InvalidValue(message.into())
    }
}

/// Trait for parameter types that convert and validate command-line values.
///
/// Each type must define how to convert a string value from the command line
/// into the appropriate Rust type.
pub trait TypeConverter: fmt::Debug + Send + Sync {
    /// The Rust type that this parameter type converts to.
    type Value;

    /// Returns the descriptive name of this type (used in error messages).
    fn name(&self) -> &str;

    /// Convert a string value to the target type.
    ///
    /// Returns an error message if conversion fails.
    fn convert(&self, value: &str) -> Result<Self::Value, String>;

    /// Convert one value using explicit invocation inputs.
    ///
    /// Pure converters delegate to [`TypeConverter::convert`]. Effect-aware
    /// converters override this method and use only the supplied capabilities.
    fn convert_with_context(
        &self,
        value: &str,
        _context: TypeConversionContext<'_>,
    ) -> Result<Self::Value, TypeConversionError> {
        self.convert(value)
            .map_err(TypeConversionError::InvalidValue)
    }

    /// Convert one fixed composite occurrence.
    ///
    /// Scalar converters accept exactly one token. Composite converters
    /// override this method and retain the declared token order.
    fn convert_many(&self, values: &[String]) -> Result<Self::Value, String> {
        if values.len() != 1 {
            return Err(format!(
                "{} consumes one value, but {} were provided",
                self.name(),
                values.len()
            ));
        }
        self.convert(&values[0])
    }

    /// Convert one fixed composite occurrence using explicit invocation inputs.
    fn convert_many_with_context(
        &self,
        values: &[String],
        context: TypeConversionContext<'_>,
    ) -> Result<Self::Value, TypeConversionError> {
        if self.is_composite() {
            return self
                .convert_many(values)
                .map_err(TypeConversionError::InvalidValue);
        }
        if values.len() != 1 {
            return Err(TypeConversionError::invalid(format!(
                "{} consumes one value, but {} were provided",
                self.name(),
                values.len()
            )));
        }
        self.convert_with_context(&values[0], context)
    }

    /// Returns the metavar for this type (used in help text).
    ///
    /// For example, `INT` might return `"INTEGER"`.
    fn get_metavar(&self) -> Option<String> {
        None
    }

    /// Returns an optional message when a required value is missing.
    fn get_missing_message(&self) -> Option<String> {
        None
    }

    /// Split an environment variable value into multiple values.
    ///
    /// By default, splits on whitespace. Path-based types override this
    /// to split on the platform's path separator.
    fn split_envvar_value(&self, value: &str) -> Vec<String> {
        value.split_whitespace().map(|s| s.to_string()).collect()
    }

    /// Split an environment value using explicit invocation inputs.
    fn split_envvar_value_with_context(
        &self,
        value: &str,
        _context: TypeConversionContext<'_>,
    ) -> Vec<String> {
        self.split_envvar_value(value)
    }

    /// Returns shell completion items for the given incomplete value.
    ///
    /// Most types return an empty list; types like `Choice` and `Path`
    /// can provide completions.
    fn shell_complete(&self, _incomplete: &str) -> Vec<CompletionItem> {
        Vec::new()
    }

    /// Whether this type is a composite type (like Tuple).
    fn is_composite(&self) -> bool {
        false
    }

    /// The arity (number of values consumed) for composite types.
    fn arity(&self) -> usize {
        1
    }
}

mod structured_type_sealed {
    pub trait Sealed {}
}

/// Built-in converter types with an authoritative structured descriptor.
///
/// This trait is sealed: application-defined [`TypeConverter`] values use the
/// explicit custom-converter path and cannot impersonate built-in semantics.
pub trait StructuredTypeConverter: TypeConverter + structured_type_sealed::Sealed {
    fn structured_descriptor_with_limits(
        &self,
        limits: ParameterTypeLimits,
    ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError>;

    fn structured_descriptor(
        &self,
    ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError> {
        self.structured_descriptor_with_limits(ParameterTypeLimits::default())
    }
}

/// A shell completion item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CompletionItem {
    /// The completion value.
    pub value: String,
    /// The type of completion (e.g., "file", "dir", "plain").
    pub completion_type: String,
    /// Optional help text for the completion.
    pub help: Option<String>,
}

/// Stable category for a fallible foreign or Rust completion provider.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
pub enum CompletionProviderErrorCode {
    FilesystemUnavailable = 1,
    FilesystemDenied = 2,
    FilesystemIoError = 3,
    LimitExceeded = 4,
    MalformedItem = 5,
    ProviderFailure = 6,
    FilesystemReentryDenied = 7,
    Cancelled = 8,
    ExecutionLimitExceeded = 9,
}

/// A closed, owned completion-provider failure.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum CompletionProviderError {
    FilesystemUnavailable,
    FilesystemDenied { stable_code: u64, message: String },
    FilesystemIoError { stable_code: u64, message: String },
    LimitExceeded { actual: u64, maximum: u64 },
    MalformedItem { message: String },
    ProviderFailure { stable_code: u64, message: String },
    FilesystemReentryDenied,
    Cancelled,
    ExecutionLimitExceeded { actual: u64, maximum: u64 },
}

impl CompletionProviderError {
    pub const fn code(&self) -> CompletionProviderErrorCode {
        match self {
            Self::FilesystemUnavailable => CompletionProviderErrorCode::FilesystemUnavailable,
            Self::FilesystemDenied { .. } => CompletionProviderErrorCode::FilesystemDenied,
            Self::FilesystemIoError { .. } => CompletionProviderErrorCode::FilesystemIoError,
            Self::LimitExceeded { .. } => CompletionProviderErrorCode::LimitExceeded,
            Self::MalformedItem { .. } => CompletionProviderErrorCode::MalformedItem,
            Self::ProviderFailure { .. } => CompletionProviderErrorCode::ProviderFailure,
            Self::FilesystemReentryDenied => CompletionProviderErrorCode::FilesystemReentryDenied,
            Self::Cancelled => CompletionProviderErrorCode::Cancelled,
            Self::ExecutionLimitExceeded { .. } => {
                CompletionProviderErrorCode::ExecutionLimitExceeded
            }
        }
    }
}

impl fmt::Display for CompletionProviderError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::FilesystemUnavailable => write!(f, "completion filesystem is unavailable"),
            Self::FilesystemDenied {
                stable_code,
                message,
            } => write!(f, "completion filesystem denied ({stable_code}): {message}"),
            Self::FilesystemIoError {
                stable_code,
                message,
            } => write!(f, "completion filesystem error ({stable_code}): {message}"),
            Self::LimitExceeded { actual, maximum } => write!(
                f,
                "completion provider limit exceeded: {actual} > {maximum}"
            ),
            Self::MalformedItem { message } => {
                write!(
                    f,
                    "completion provider returned a malformed item: {message}"
                )
            }
            Self::ProviderFailure {
                stable_code,
                message,
            } => write!(f, "completion provider failed ({stable_code}): {message}"),
            Self::FilesystemReentryDenied => {
                write!(f, "recursive completion filesystem access was denied")
            }
            Self::Cancelled => write!(f, "completion was cancelled"),
            Self::ExecutionLimitExceeded { actual, maximum } => write!(
                f,
                "completion execution limit exceeded: {actual} > {maximum}"
            ),
        }
    }
}

impl std::error::Error for CompletionProviderError {}

impl CompletionItem {
    /// Create a new completion item with the given value.
    pub fn new(value: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            completion_type: "plain".to_string(),
            help: None,
        }
    }

    /// Create a new completion item with a specific type.
    pub fn with_type(value: impl Into<String>, completion_type: impl Into<String>) -> Self {
        Self {
            value: value.into(),
            completion_type: completion_type.into(),
            help: None,
        }
    }

    /// Add help text to this completion item.
    pub fn with_help(mut self, help: impl Into<String>) -> Self {
        self.help = Some(help.into());
        self
    }
}

// =============================================================================
// STRING Type
// =============================================================================

/// A string parameter type (the default).
///
/// Passes through string values unchanged.
#[derive(Debug, Clone, Copy, Default)]
pub struct StringType;

impl TypeConverter for StringType {
    type Value = String;

    fn name(&self) -> &str {
        "TEXT"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        Ok(value.to_string())
    }

    fn get_metavar(&self) -> Option<String> {
        Some("TEXT".to_string())
    }
}

/// Singleton instance for string type.
pub const STRING: StringType = StringType;

// =============================================================================
// INT Type
// =============================================================================

/// An integer parameter type.
#[derive(Debug, Clone, Copy, Default)]
pub struct IntType;

impl TypeConverter for IntType {
    type Value = i64;

    fn name(&self) -> &str {
        "INTEGER"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        trim_ascii_edge_whitespace(value)
            .parse::<i64>()
            .map_err(|_| format!("'{}' is not a valid integer.", value))
    }

    fn get_metavar(&self) -> Option<String> {
        Some("INTEGER".to_string())
    }
}

/// Singleton instance for integer type.
pub const INT: IntType = IntType;

// =============================================================================
// FLOAT Type
// =============================================================================

/// A floating-point parameter type.
#[derive(Debug, Clone, Copy, Default)]
pub struct FloatType;

impl TypeConverter for FloatType {
    type Value = f64;

    fn name(&self) -> &str {
        "FLOAT"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        parse_click_float(trim_ascii_edge_whitespace(value))
            .ok_or_else(|| format!("'{}' is not a valid float.", value))
    }

    fn get_metavar(&self) -> Option<String> {
        Some("FLOAT".to_string())
    }
}

/// Singleton instance for float type.
pub const FLOAT: FloatType = FloatType;

// =============================================================================
// BOOL Type
// =============================================================================

/// A boolean parameter type.
///
/// Accepts various string representations of boolean values:
/// - True: "1", "true", "yes", "on", "t", "y"
/// - False: "0", "false", "no", "off", "f", "n", ""
#[derive(Debug, Clone, Copy, Default)]
pub struct BoolType;

impl BoolType {
    /// Convert a string to a boolean, returning None if not recognized.
    pub fn str_to_bool(value: &str) -> Option<bool> {
        match trim_ascii_edge_whitespace(value)
            .to_ascii_lowercase()
            .as_str()
        {
            "1" | "true" | "yes" | "on" | "t" | "y" => Some(true),
            "0" | "false" | "no" | "off" | "f" | "n" | "" => Some(false),
            _ => None,
        }
    }

    /// List of recognized boolean string values (includes empty string at start).
    pub const BOOL_STATES: &'static [&'static str] = &[
        "", "0", "1", "f", "false", "n", "no", "off", "on", "t", "true", "y", "yes",
    ];
}

impl TypeConverter for BoolType {
    type Value = bool;

    fn name(&self) -> &str {
        "BOOLEAN"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        Self::str_to_bool(value).ok_or_else(|| {
            format!(
                "'{}' is not a valid boolean. Recognized values: {}",
                value,
                Self::BOOL_STATES.join(", ")
            )
        })
    }

    fn get_metavar(&self) -> Option<String> {
        Some("BOOLEAN".to_string())
    }
}

/// Singleton instance for boolean type.
pub const BOOL: BoolType = BoolType;

// =============================================================================
// UUID Type
// =============================================================================

/// A UUID parameter type.
#[derive(Debug, Clone, Copy, Default)]
pub struct UuidType;

impl TypeConverter for UuidType {
    type Value = Uuid;

    fn name(&self) -> &str {
        "UUID"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        Uuid::parse_str(trim_ascii_edge_whitespace(value))
            .map_err(|_| format!("'{}' is not a valid UUID", value))
    }

    fn get_metavar(&self) -> Option<String> {
        Some("UUID".to_string())
    }
}

/// Singleton instance for UUID type.
pub const UUID: UuidType = UuidType;

// =============================================================================
// UNPROCESSED Type
// =============================================================================

/// A type that passes through values without any processing.
///
/// This is useful when you want to defer processing to a callback
/// or when working with raw byte paths.
#[derive(Debug, Clone, Copy, Default)]
pub struct UnprocessedType;

impl TypeConverter for UnprocessedType {
    type Value = String;

    fn name(&self) -> &str {
        "TEXT"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        Ok(value.to_string())
    }
}

/// Singleton instance for unprocessed type.
pub const UNPROCESSED: UnprocessedType = UnprocessedType;

// =============================================================================
// IntRange Type
// =============================================================================

/// An integer type restricted to a range of values.
///
/// If `min` or `max` are `None`, the range is unbounded in that direction.
/// If `clamp` is true, out-of-range values are clamped to the boundary
/// instead of producing an error.
#[derive(Debug, Clone, Copy)]
pub struct IntRange {
    /// Minimum allowed value (inclusive unless `min_open` is true).
    pub min: Option<i64>,
    /// Maximum allowed value (inclusive unless `max_open` is true).
    pub max: Option<i64>,
    /// If true, the minimum bound is exclusive (value must be > min).
    pub min_open: bool,
    /// If true, the maximum bound is exclusive (value must be < max).
    pub max_open: bool,
    /// If true, clamp out-of-range values instead of failing.
    pub clamp: bool,
}

impl Default for IntRange {
    fn default() -> Self {
        Self::new()
    }
}

impl IntRange {
    /// Create a new unbounded integer range.
    pub const fn new() -> Self {
        Self {
            min: None,
            max: None,
            min_open: false,
            max_open: false,
            clamp: false,
        }
    }

    /// Set the minimum value (inclusive).
    pub const fn min(mut self, min: i64) -> Self {
        self.min = Some(min);
        self
    }

    /// Set the maximum value (inclusive).
    pub const fn max(mut self, max: i64) -> Self {
        self.max = Some(max);
        self
    }

    /// Set both minimum and maximum values.
    pub const fn range(mut self, min: i64, max: i64) -> Self {
        self.min = Some(min);
        self.max = Some(max);
        self
    }

    /// Make the minimum bound exclusive (value must be > min).
    pub const fn min_open(mut self, open: bool) -> Self {
        self.min_open = open;
        self
    }

    /// Make the maximum bound exclusive (value must be < max).
    pub const fn max_open(mut self, open: bool) -> Self {
        self.max_open = open;
        self
    }

    /// Enable clamping of out-of-range values.
    pub const fn clamp(mut self, clamp: bool) -> Self {
        self.clamp = clamp;
        self
    }

    /// Describe the range for error messages.
    fn describe_range(&self) -> String {
        match (self.min, self.max) {
            (None, None) => "any integer".to_string(),
            (Some(min), None) => {
                let op = if self.min_open { ">" } else { ">=" };
                format!("x{}{}", op, min)
            }
            (None, Some(max)) => {
                let op = if self.max_open { "<" } else { "<=" };
                format!("x{}{}", op, max)
            }
            (Some(min), Some(max)) => {
                let lop = if self.min_open { "<" } else { "<=" };
                let rop = if self.max_open { "<" } else { "<=" };
                format!("{}{lop}x{rop}{}", min, max)
            }
        }
    }

    /// Clamp a value to the range bounds.
    fn clamp_value(&self, value: i64) -> i64 {
        let mut result = value;
        if let Some(min) = self.min {
            // Use saturating_add to avoid overflow when min == i64::MAX and min_open
            let effective_min = if self.min_open {
                min.saturating_add(1)
            } else {
                min
            };
            if result < effective_min {
                result = effective_min;
            }
        }
        if let Some(max) = self.max {
            // Use saturating_sub to avoid underflow when max == i64::MIN and max_open
            let effective_max = if self.max_open {
                max.saturating_sub(1)
            } else {
                max
            };
            if result > effective_max {
                result = effective_max;
            }
        }
        result
    }
}

impl TypeConverter for IntRange {
    type Value = i64;

    fn name(&self) -> &str {
        "INTEGER RANGE"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        let parsed: i64 = trim_ascii_edge_whitespace(value)
            .parse()
            .map_err(|_| format!("'{}' is not a valid integer range.", value))?;

        // Check if value is below minimum
        let lt_min = self.min.is_some_and(|min| {
            if self.min_open {
                parsed <= min
            } else {
                parsed < min
            }
        });

        // Check if value is above maximum
        let gt_max = self.max.is_some_and(|max| {
            if self.max_open {
                parsed >= max
            } else {
                parsed > max
            }
        });

        if self.clamp && (lt_min || gt_max) {
            return Ok(self.clamp_value(parsed));
        }

        if lt_min || gt_max {
            return Err(format!(
                "{} is not in the range {}.",
                parsed,
                self.describe_range()
            ));
        }

        Ok(parsed)
    }

    fn get_metavar(&self) -> Option<String> {
        Some(format!("INTEGER RANGE {}", self.describe_range()))
    }
}

// =============================================================================
// FloatRange Type
// =============================================================================

/// A floating-point type restricted to a range of values.
///
/// If `min` or `max` are `None`, the range is unbounded in that direction.
/// If `clamp` is true, out-of-range values are clamped to the boundary
/// instead of producing an error. Note: clamping is not supported with
/// open bounds.
#[derive(Debug, Clone, Copy)]
pub struct FloatRange {
    /// Minimum allowed value (inclusive unless `min_open` is true).
    pub min: Option<f64>,
    /// Maximum allowed value (inclusive unless `max_open` is true).
    pub max: Option<f64>,
    /// If true, the minimum bound is exclusive (value must be > min).
    pub min_open: bool,
    /// If true, the maximum bound is exclusive (value must be < max).
    pub max_open: bool,
    /// If true, clamp out-of-range values instead of failing.
    /// Not supported with open bounds.
    pub clamp: bool,
}

impl Default for FloatRange {
    fn default() -> Self {
        Self::new()
    }
}

impl FloatRange {
    /// Create a new unbounded float range.
    pub const fn new() -> Self {
        Self {
            min: None,
            max: None,
            min_open: false,
            max_open: false,
            clamp: false,
        }
    }

    /// Set the minimum value (inclusive).
    pub fn min(mut self, min: f64) -> Self {
        self.min = Some(min);
        self
    }

    /// Set the maximum value (inclusive).
    pub fn max(mut self, max: f64) -> Self {
        self.max = Some(max);
        self
    }

    /// Set both minimum and maximum values.
    pub fn range(mut self, min: f64, max: f64) -> Self {
        self.min = Some(min);
        self.max = Some(max);
        self
    }

    /// Make the minimum bound exclusive (value must be > min).
    ///
    /// # Panics
    /// Panics if clamping is enabled, as clamping is not supported for open bounds.
    pub fn min_open(mut self, open: bool) -> Self {
        if open && self.clamp {
            panic!("Clamping is not supported for open bounds");
        }
        self.min_open = open;
        self
    }

    /// Make the maximum bound exclusive (value must be < max).
    ///
    /// # Panics
    /// Panics if clamping is enabled, as clamping is not supported for open bounds.
    pub fn max_open(mut self, open: bool) -> Self {
        if open && self.clamp {
            panic!("Clamping is not supported for open bounds");
        }
        self.max_open = open;
        self
    }

    /// Enable clamping of out-of-range values.
    ///
    /// # Panics
    /// Panics if either bound is open, as clamping is not supported for open bounds.
    pub fn clamp(mut self, clamp: bool) -> Self {
        if clamp && (self.min_open || self.max_open) {
            panic!("Clamping is not supported for open bounds");
        }
        self.clamp = clamp;
        self
    }

    /// Describe the range for error messages.
    fn describe_range(&self) -> String {
        match (self.min, self.max) {
            (None, None) => "any float".to_string(),
            (Some(min), None) => {
                let op = if self.min_open { ">" } else { ">=" };
                format!("x{}{}", op, format_float(min))
            }
            (None, Some(max)) => {
                let op = if self.max_open { "<" } else { "<=" };
                format!("x{}{}", op, format_float(max))
            }
            (Some(min), Some(max)) => {
                let lop = if self.min_open { "<" } else { "<=" };
                let rop = if self.max_open { "<" } else { "<=" };
                format!("{}{lop}x{rop}{}", format_float(min), format_float(max))
            }
        }
    }
}

impl TypeConverter for FloatRange {
    type Value = f64;

    fn name(&self) -> &str {
        "FLOAT RANGE"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        validate_float_range(
            self.min.map(ClickFloat::new),
            self.max.map(ClickFloat::new),
            self.min_open,
            self.max_open,
            self.clamp,
        )
        .map_err(|error| format!("invalid FLOAT RANGE configuration: {error}"))?;

        let parsed = parse_click_float(trim_ascii_edge_whitespace(value))
            .ok_or_else(|| format!("'{}' is not a valid float range.", value))?;

        if parsed.is_nan() {
            return Err(format!("'{}' is not a valid float range.", value));
        }

        // Check if value is below minimum
        let lt_min = self.min.is_some_and(|min| {
            if self.min_open {
                parsed <= min
            } else {
                parsed < min
            }
        });

        // Check if value is above maximum
        let gt_max = self.max.is_some_and(|max| {
            if self.max_open {
                parsed >= max
            } else {
                parsed > max
            }
        });

        if self.clamp {
            if lt_min {
                return Ok(self.min.unwrap());
            }
            if gt_max {
                return Ok(self.max.unwrap());
            }
        }

        if lt_min || gt_max {
            return Err(format!(
                "{} is not in the range {}.",
                format_float(parsed),
                self.describe_range()
            ));
        }

        Ok(parsed)
    }

    fn get_metavar(&self) -> Option<String> {
        Some(format!("FLOAT RANGE {}", self.describe_range()))
    }
}

// =============================================================================
// DateTime Type
// =============================================================================

/// A datetime parameter type that parses ISO 8601 format strings.
///
/// By default, attempts to parse using these formats (in order):
/// - `%Y-%m-%d` (date only)
/// - `%Y-%m-%dT%H:%M:%S` (datetime with T separator)
/// - `%Y-%m-%d %H:%M:%S` (datetime with space separator)
///
/// Custom formats can be specified using the `formats` field.
#[derive(Debug, Clone)]
pub struct DateTimeType {
    /// The datetime formats to try, in order.
    pub formats: Vec<String>,
}

impl Default for DateTimeType {
    fn default() -> Self {
        Self::new()
    }
}

impl DateTimeType {
    /// Default datetime formats.
    pub const DEFAULT_FORMATS: &'static [&'static str] = &[
        "%Y-%m-%d",
        "%Y-%m-%dT%H:%M:%S",
        "%Y-%m-%dT%H:%M:%S.%f",
        "%Y-%m-%dT%H:%M:%S%z",
        "%Y-%m-%dT%H:%M:%S.%f%z",
        "%Y-%m-%d %H:%M:%S",
        "%Y-%m-%d %H:%M:%S.%f",
        "%Y-%m-%d %H:%M:%S%z",
        "%Y-%m-%d %H:%M:%S.%f%z",
    ];

    /// Create a new datetime type with default formats.
    pub fn new() -> Self {
        Self {
            formats: Self::DEFAULT_FORMATS
                .iter()
                .map(|s| s.to_string())
                .collect(),
        }
    }

    /// Create a datetime type with custom formats.
    pub fn with_formats(formats: impl IntoIterator<Item = impl Into<String>>) -> Self {
        Self {
            formats: formats.into_iter().map(|s| s.into()).collect(),
        }
    }
}

impl TypeConverter for DateTimeType {
    type Value = NaiveDateTime;

    fn name(&self) -> &str {
        "DATETIME"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        let value = trim_ascii_edge_whitespace(value);

        // Try each validated portable format in declaration order.
        for format in &self.formats {
            if validate_datetime_format(format).is_ok() {
                if let Some(datetime) = parse_portable_datetime(value, format) {
                    return Ok(datetime);
                }
            }
        }

        Err(format!(
            "'{}' does not match the formats: {}",
            value,
            self.formats.join(", ")
        ))
    }

    fn get_metavar(&self) -> Option<String> {
        Some(format!("[{}]", self.formats.join("|")))
    }
}

// =============================================================================
// Choice Type
// =============================================================================

/// A parameter type that restricts values to a fixed set of choices.
///
/// By default, matching is case-sensitive. Set `case_sensitive` to false
/// to enable case-insensitive matching.
#[derive(Debug, Clone)]
pub struct Choice {
    /// The valid choices.
    pub choices: Vec<String>,
    /// Whether matching is case-sensitive.
    pub case_sensitive: bool,
}

impl Choice {
    /// Create a new choice type with the given choices.
    pub fn new<I, S>(choices: I) -> Self
    where
        I: IntoIterator<Item = S>,
        S: Into<String>,
    {
        Self {
            choices: choices.into_iter().map(|s| s.into()).collect(),
            case_sensitive: true,
        }
    }

    /// Set whether matching is case-sensitive.
    pub fn case_sensitive(mut self, case_sensitive: bool) -> Self {
        self.case_sensitive = case_sensitive;
        self
    }

    /// Normalize a value for comparison.
    fn normalize(&self, value: &str) -> String {
        if self.case_sensitive {
            value.to_string()
        } else {
            value.to_lowercase()
        }
    }
}

impl TypeConverter for Choice {
    type Value = String;

    fn name(&self) -> &str {
        "CHOICE"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        let normalized_value = self.normalize(value);

        for choice in &self.choices {
            if self.normalize(choice) == normalized_value {
                // Return the original choice, not the input value
                return Ok(choice.clone());
            }
        }

        if self.choices.len() == 1 {
            Err(format!("'{}' is not '{}'.", value, self.choices[0]))
        } else {
            let choices_str = self
                .choices
                .iter()
                .map(|c| format!("'{}'", c))
                .collect::<Vec<_>>()
                .join(", ");
            Err(format!("'{}' is not one of {}.", value, choices_str))
        }
    }

    fn get_missing_message(&self) -> Option<String> {
        Some(format!("Choose from:\n\t{}", self.choices.join(",\n\t")))
    }

    fn shell_complete(&self, incomplete: &str) -> Vec<CompletionItem> {
        let normalized_incomplete = self.normalize(incomplete);
        self.choices
            .iter()
            .filter(|choice| {
                let normalized_choice = self.normalize(choice);
                normalized_choice.starts_with(&normalized_incomplete)
            })
            .map(|choice| CompletionItem::new(choice.clone()))
            .collect()
    }

    fn get_metavar(&self) -> Option<String> {
        if self.choices.is_empty() {
            return Some("CHOICE".to_string());
        }
        Some(self.choices.join("|"))
    }
}

// =============================================================================
// Path Type
// =============================================================================

/// A parameter type for file system paths with optional validation.
///
/// Unlike the `File` type, this returns the path as a `PathBuf` rather
/// than opening the file.
#[derive(Debug, Clone)]
pub struct PathType {
    /// Whether the path must exist.
    pub exists: bool,
    /// Whether files are allowed.
    pub file_okay: bool,
    /// Whether directories are allowed.
    pub dir_okay: bool,
    /// Whether the path must be readable.
    pub readable: bool,
    /// Whether the path must be writable.
    pub writable: bool,
    /// Whether the path must be executable.
    pub executable: bool,
    /// Whether to resolve the path to an absolute path.
    pub resolve_path: bool,
    /// Whether to allow "-" to indicate stdin/stdout.
    pub allow_dash: bool,
}

impl Default for PathType {
    fn default() -> Self {
        Self::new()
    }
}

impl PathType {
    /// Create a new path type with default settings.
    pub const fn new() -> Self {
        Self {
            exists: false,
            file_okay: true,
            dir_okay: true,
            readable: true,
            writable: false,
            executable: false,
            resolve_path: false,
            allow_dash: false,
        }
    }

    /// Require the path to exist.
    pub const fn exists(mut self, exists: bool) -> Self {
        self.exists = exists;
        self
    }

    /// Allow only files (not directories).
    pub const fn file_okay(mut self, file_okay: bool) -> Self {
        self.file_okay = file_okay;
        self
    }

    /// Allow only directories (not files).
    pub const fn dir_okay(mut self, dir_okay: bool) -> Self {
        self.dir_okay = dir_okay;
        self
    }

    /// Require the path to be readable.
    pub const fn readable(mut self, readable: bool) -> Self {
        self.readable = readable;
        self
    }

    /// Require the path to be writable.
    pub const fn writable(mut self, writable: bool) -> Self {
        self.writable = writable;
        self
    }

    /// Require the path to be executable.
    pub const fn executable(mut self, executable: bool) -> Self {
        self.executable = executable;
        self
    }

    /// Resolve the path to an absolute path.
    pub const fn resolve_path(mut self, resolve_path: bool) -> Self {
        self.resolve_path = resolve_path;
        self
    }

    /// Allow "-" to indicate stdin/stdout.
    pub const fn allow_dash(mut self, allow_dash: bool) -> Self {
        self.allow_dash = allow_dash;
        self
    }

    fn requires_filesystem_host(&self) -> bool {
        self.exists
            || !self.file_okay
            || !self.dir_okay
            || self.readable
            || self.writable
            || self.executable
            || self.resolve_path
    }

    fn convert_explicit(
        &self,
        value: &str,
        context: TypeConversionContext<'_>,
    ) -> Result<PathBuf, TypeConversionError> {
        if !self.file_okay && !self.dir_okay {
            return Err(TypeConversionError::invalid(
                "No path is valid (file_okay=false and dir_okay=false)",
            ));
        }
        enforce_path_input_limit(value, context.max_path_bytes())?;
        if value == "-" {
            if self.file_okay && self.allow_dash {
                return Ok(PathBuf::from("-"));
            }
            return Err(TypeConversionError::invalid("'-' is not allowed"));
        }

        let path = context
            .logical_cwd()
            .resolve(value)
            .map_err(|error| TypeConversionError::invalid(error.to_string()))?;
        enforce_path_input_limit(path.display_path(), context.max_path_bytes())?;
        enforce_path_input_limit(path.absolute_path(), context.max_path_bytes())?;
        if !self.requires_filesystem_host() {
            return Ok(PathBuf::from(path.display_path()));
        }

        let filesystem = context
            .filesystem()
            .ok_or(ClickError::UnsupportedHostOperation {
                family: "Filesystem",
                operation: "stat",
            })?;
        let metadata = match filesystem.stat(path.absolute_path()) {
            Ok(metadata) => Some(metadata),
            Err(FilesystemHostError::NotFound) if !self.exists => None,
            Err(error) => return Err(format_filesystem_error("stat", path.absolute_path(), error)),
        };

        if let Some(metadata) = metadata.as_ref() {
            if matches!(metadata.kind, FileKind::Symlink | FileKind::Unknown) {
                return Err(ClickError::HostProtocolError {
                    family: "Filesystem",
                    operation: "stat",
                    violation: "stat returned a kind reserved for directory enumeration",
                }
                .into());
            }
            match metadata.kind {
                FileKind::File if !self.file_okay => {
                    return Err(TypeConversionError::invalid(format!(
                        "path {:?} is a file",
                        value
                    )));
                }
                FileKind::Directory if !self.dir_okay => {
                    return Err(TypeConversionError::invalid(format!(
                        "path {:?} is a directory",
                        value
                    )));
                }
                FileKind::Other if !self.file_okay || !self.dir_okay => {
                    return Err(TypeConversionError::invalid(format!(
                        "path {:?} is neither an allowed file nor directory",
                        value
                    )));
                }
                _ => {}
            }
            if self.readable && !metadata.readable {
                return Err(TypeConversionError::invalid(format!(
                    "path {:?} is not readable",
                    value
                )));
            }
            if self.writable && !metadata.writable {
                return Err(TypeConversionError::invalid(format!(
                    "path {:?} is not writable",
                    value
                )));
            }
            if self.executable && !metadata.executable {
                return Err(TypeConversionError::invalid(format!(
                    "path {:?} is not executable",
                    value
                )));
            }
        }

        if !self.resolve_path {
            return Ok(PathBuf::from(path.display_path()));
        }
        if metadata.is_none() {
            return Ok(PathBuf::from(path.absolute_path()));
        }

        let canonical = filesystem
            .canonicalize(path.absolute_path())
            .map_err(|error| {
                format_filesystem_error("canonicalize", path.absolute_path(), error)
            })?;
        let canonical_bytes = u64::try_from(canonical.len()).unwrap_or(u64::MAX);
        if canonical_bytes > context.max_path_bytes() {
            return Err(ClickError::HostResponseLimitExceeded {
                family: "Filesystem",
                operation: "canonicalize",
                actual: canonical_bytes,
                maximum: context.max_path_bytes(),
                message: "canonical path byte limit exceeded".to_string(),
            }
            .into());
        }
        let validated =
            LogicalCwd::new(canonical.as_str(), context.path_flavor()).map_err(|_| {
                ClickError::HostProtocolError {
                    family: "Filesystem",
                    operation: "canonicalize",
                    violation: "response path is not valid absolute text for the requested flavor",
                }
            })?;
        if validated.as_str() != canonical {
            return Err(ClickError::HostProtocolError {
                family: "Filesystem",
                operation: "canonicalize",
                violation: "response path is not normalized",
            }
            .into());
        }
        Ok(PathBuf::from(canonical))
    }
}

fn enforce_path_input_limit(path: &str, maximum: u64) -> Result<(), TypeConversionError> {
    let actual = u64::try_from(path.len()).unwrap_or(u64::MAX);
    if actual > maximum {
        return Err(TypeConversionError::invalid(format!(
            "path byte limit exceeded: {actual} > {maximum}",
        )));
    }
    Ok(())
}

fn format_filesystem_error(
    operation: &'static str,
    logical_path: &str,
    error: FilesystemHostError,
) -> TypeConversionError {
    match error {
        FilesystemHostError::NotFound => {
            TypeConversionError::invalid(format!("path {logical_path:?} does not exist"))
        }
        FilesystemHostError::NotDirectory => ClickError::HostProtocolError {
            family: "Filesystem",
            operation,
            violation: "operation returned a NotDirectory result that it does not define",
        }
        .into(),
        FilesystemHostError::Denied {
            stable_code,
            message,
        } => ClickError::HostDenied {
            family: "Filesystem",
            operation,
            stable_code,
            message,
        }
        .into(),
        FilesystemHostError::IoError {
            stable_code,
            message,
        } => ClickError::HostIoError {
            family: "Filesystem",
            operation,
            stable_code,
            message,
        }
        .into(),
        FilesystemHostError::ProtocolError { violation } => ClickError::HostProtocolError {
            family: "Filesystem",
            operation,
            violation,
        }
        .into(),
        FilesystemHostError::ResponseLimitExceeded { actual, maximum } => {
            ClickError::HostResponseLimitExceeded {
                family: "Filesystem",
                operation,
                actual,
                maximum,
                message: "filesystem host response exceeded its bounded result limit".to_string(),
            }
            .into()
        }
        FilesystemHostError::AdapterPanicked => ClickError::InternalPanic {
            message: format!("filesystem host adapter panicked during {operation}"),
        }
        .into(),
        FilesystemHostError::ReentryDenied => ClickError::ReentryDenied {
            callback_family: filesystem_callback_family(operation),
        }
        .into(),
        FilesystemHostError::Cancelled { stage } => ClickError::Cancelled { stage }.into(),
        FilesystemHostError::ExecutionLimitExceeded { actual, maximum } => {
            ClickError::ExecutionLimitExceeded {
                name: "host_calls",
                actual,
                maximum,
            }
            .into()
        }
    }
}

fn filesystem_callback_family(operation: &str) -> CallbackFamily {
    match operation {
        "stat" => CallbackFamily::HostStat,
        "canonicalize" => CallbackFamily::HostCanonicalize,
        "read_dir" => CallbackFamily::HostReadDir,
        _ => CallbackFamily::HostStat,
    }
}

impl TypeConverter for PathType {
    type Value = PathBuf;

    fn name(&self) -> &str {
        if self.file_okay && !self.dir_okay {
            "FILE"
        } else if self.dir_okay && !self.file_okay {
            "DIRECTORY"
        } else {
            "PATH"
        }
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        // If neither files nor directories are allowed, reject everything
        if !self.file_okay && !self.dir_okay {
            return Err("No path is valid (file_okay=false and dir_okay=false)".to_string());
        }

        // Handle dash for stdin/stdout
        if value == "-" {
            if self.file_okay && self.allow_dash {
                return Ok(PathBuf::from("-"));
            }
            return Err("'-' is not allowed".to_string());
        }

        if self.requires_filesystem_host() {
            return Err(
                "path checks and resolution require an explicit FilesystemHost; ambient filesystem access is disabled"
                    .to_string(),
            );
        }

        Ok(PathBuf::from(value))
    }

    fn convert_with_context(
        &self,
        value: &str,
        context: TypeConversionContext<'_>,
    ) -> Result<Self::Value, TypeConversionError> {
        self.convert_explicit(value, context)
    }

    fn split_envvar_value(&self, value: &str) -> Vec<String> {
        // Splitting requires the invocation's explicit path flavor. Preserve
        // the value until a capability-aware conversion interface is present.
        vec![value.to_string()]
    }

    fn split_envvar_value_with_context(
        &self,
        value: &str,
        context: TypeConversionContext<'_>,
    ) -> Vec<String> {
        value
            .split(match context.path_flavor() {
                PathFlavor::Posix => ':',
                PathFlavor::Windows => ';',
            })
            .map(str::to_owned)
            .collect()
    }

    fn shell_complete(&self, incomplete: &str) -> Vec<CompletionItem> {
        let completion_type = if self.dir_okay && !self.file_okay {
            "dir"
        } else {
            "file"
        };
        vec![CompletionItem::with_type(incomplete, completion_type)]
    }
}

// =============================================================================
// File Type
// =============================================================================

/// The mode for opening a file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum FileMode {
    /// Open for reading (file must exist).
    #[default]
    Read,
    /// Open for writing (creates or truncates).
    Write,
    /// Open for appending (creates if doesn't exist).
    Append,
    /// Open for reading and writing.
    ReadWrite,
}

impl FileMode {
    /// Parse a mode string (like Python's open modes).
    pub fn parse(s: &str) -> Option<Self> {
        match s {
            "r" | "rb" => Some(FileMode::Read),
            "w" | "wb" => Some(FileMode::Write),
            "a" | "ab" => Some(FileMode::Append),
            "r+" | "rb+" | "r+b" => Some(FileMode::ReadWrite),
            "w+" | "wb+" | "w+b" => Some(FileMode::ReadWrite),
            "a+" | "ab+" | "a+b" => Some(FileMode::ReadWrite), // read+append
            _ => None,
        }
    }

    /// Returns true if this mode is for reading.
    pub fn is_read(&self) -> bool {
        matches!(self, FileMode::Read | FileMode::ReadWrite)
    }

    /// Returns true if this mode is for writing.
    pub fn is_write(&self) -> bool {
        matches!(
            self,
            FileMode::Write | FileMode::Append | FileMode::ReadWrite
        )
    }
}

/// The source of a file handle (regular file or stdio).
#[derive(Debug)]
enum FileSource {
    /// A regular file on disk.
    File(StdFile),
    /// Standard input.
    Stdin,
    /// Standard output.
    Stdout,
}

/// Counter for generating unique temp file names.
static TEMP_COUNTER: AtomicU64 = AtomicU64::new(0);

/// A wrapper around a file that supports lazy opening and stdin/stdout.
///
/// When `atomic` is enabled for write operations, writes go to a temporary file
/// in the same directory. The temp file is renamed to the final path when
/// `close()` is called or the `LazyFile` is dropped.
#[derive(Debug)]
pub struct LazyFile {
    path: PathBuf,
    mode: FileMode,
    source: Option<FileSource>,
    is_stdio: bool,
    atomic: bool,
    /// Path to the temporary file when using atomic writes.
    temp_path: Option<PathBuf>,
}

impl LazyFile {
    /// Create a new lazy file.
    pub fn new(path: PathBuf, mode: FileMode) -> Self {
        let is_stdio = path.as_os_str() == "-";
        Self {
            path,
            mode,
            source: None,
            is_stdio,
            atomic: false,
            temp_path: None,
        }
    }

    /// Create a lazy file for stdin.
    pub fn stdin() -> Self {
        Self {
            path: PathBuf::from("-"),
            mode: FileMode::Read,
            source: None,
            is_stdio: true,
            atomic: false,
            temp_path: None,
        }
    }

    /// Create a lazy file for stdout.
    pub fn stdout() -> Self {
        Self {
            path: PathBuf::from("-"),
            mode: FileMode::Write,
            source: None,
            is_stdio: true,
            atomic: false,
            temp_path: None,
        }
    }

    /// Set whether to use atomic writes.
    pub fn atomic(mut self, atomic: bool) -> Self {
        self.atomic = atomic;
        self
    }

    /// Get the path to this file.
    pub fn path(&self) -> &StdPath {
        &self.path
    }

    /// Returns true if this is stdin or stdout.
    pub fn is_stdio(&self) -> bool {
        self.is_stdio
    }

    /// Open the file (lazily).
    fn open(&mut self) -> io::Result<()> {
        if self.source.is_some() {
            return Ok(());
        }

        let source = if self.is_stdio {
            if self.mode.is_read() {
                FileSource::Stdin
            } else {
                FileSource::Stdout
            }
        } else if self.atomic && self.mode == FileMode::Write {
            // For atomic writes, create a temp file in the same directory
            let parent = self.path.parent().unwrap_or(StdPath::new("."));
            let counter = TEMP_COUNTER.fetch_add(1, Ordering::SeqCst);
            let file_name = self
                .path
                .file_name()
                .and_then(|name| name.to_str())
                .ok_or_else(|| {
                    io::Error::new(
                        io::ErrorKind::InvalidInput,
                        "atomic file path must have a UTF-8 file name",
                    )
                })?;
            let temp_name = format!(".{file_name}.tmp.{counter}");
            let temp_path = parent.join(&temp_name);
            let file = StdFile::create(&temp_path)?;
            self.temp_path = Some(temp_path);
            FileSource::File(file)
        } else {
            let file = match self.mode {
                FileMode::Read => StdFile::open(&self.path),
                FileMode::Write => StdFile::create(&self.path),
                FileMode::Append => OpenOptions::new()
                    .append(true)
                    .create(true)
                    .open(&self.path),
                FileMode::ReadWrite => OpenOptions::new()
                    .read(true)
                    .write(true)
                    .create(true)
                    .truncate(false)
                    .open(&self.path),
            }?;
            FileSource::File(file)
        };
        self.source = Some(source);
        Ok(())
    }

    /// Close the file and finalize atomic writes.
    ///
    /// For atomic writes, this renames the temp file to the final path.
    /// Returns an error if the rename fails.
    ///
    /// Note: This is called automatically on drop, but errors during drop
    /// are silently ignored. Call this explicitly if you need to handle errors.
    pub fn close(&mut self) -> io::Result<()> {
        // Flush and drop the file handle first
        if let Some(FileSource::File(mut f)) = self.source.take() {
            f.flush()?;
            // File is dropped here, releasing the handle
        }

        // Now rename the temp file to the final path
        if let Some(temp_path) = self.temp_path.take() {
            fs::rename(&temp_path, &self.path)?;
        }

        Ok(())
    }
}

impl Drop for LazyFile {
    fn drop(&mut self) {
        // Best-effort close on drop; errors are silently ignored
        let _ = self.close();
    }
}

impl Read for LazyFile {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        self.open()?;
        match self.source.as_mut() {
            Some(FileSource::File(f)) => f.read(buf),
            Some(FileSource::Stdin) => io::stdin().read(buf),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Cannot read from write-only file",
            )),
        }
    }
}

impl Write for LazyFile {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.open()?;
        match self.source.as_mut() {
            Some(FileSource::File(f)) => f.write(buf),
            Some(FileSource::Stdout) => io::stdout().write(buf),
            _ => Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                "Cannot write to read-only file",
            )),
        }
    }

    fn flush(&mut self) -> io::Result<()> {
        match self.source.as_mut() {
            Some(FileSource::File(f)) => f.flush(),
            Some(FileSource::Stdout) => io::stdout().flush(),
            _ => Ok(()),
        }
    }
}

/// A Rust-only file descriptor that is excluded from structured conversion.
///
/// Opening files, stdin, or stdout requires an explicit host capability. The
/// context-free [`TypeConverter`] entry point therefore rejects every value.
#[derive(Debug, Clone)]
pub struct FileType {
    /// The mode to open the file in.
    pub mode: FileMode,
    /// Whether to open the file lazily.
    pub lazy: Option<bool>,
    /// Whether to use atomic writes.
    pub atomic: bool,
}

impl Default for FileType {
    fn default() -> Self {
        Self::new()
    }
}

impl FileType {
    /// Create a new file type for reading.
    pub const fn new() -> Self {
        Self {
            mode: FileMode::Read,
            lazy: None,
            atomic: false,
        }
    }

    /// Set the file mode.
    pub const fn mode(mut self, mode: FileMode) -> Self {
        self.mode = mode;
        self
    }

    /// Set whether to open lazily.
    pub const fn lazy(mut self, lazy: bool) -> Self {
        self.lazy = Some(lazy);
        self
    }

    /// Set whether to use atomic writes.
    pub const fn atomic(mut self, atomic: bool) -> Self {
        self.atomic = atomic;
        self
    }
}

impl TypeConverter for FileType {
    type Value = LazyFile;

    fn name(&self) -> &str {
        "FILENAME"
    }

    fn convert(&self, _value: &str) -> Result<Self::Value, String> {
        Err(
            "FileType requires an explicit resource/filesystem host and is excluded from structured conversion"
                .to_string(),
        )
    }

    fn split_envvar_value(&self, value: &str) -> Vec<String> {
        // Splitting requires the invocation's explicit path flavor. Preserve
        // the value until a capability-aware resource interface is present.
        vec![value.to_string()]
    }

    fn shell_complete(&self, incomplete: &str) -> Vec<CompletionItem> {
        vec![CompletionItem::with_type(incomplete, "file")]
    }
}

// =============================================================================
// Tuple Type
// =============================================================================

/// A boxed parameter type for runtime polymorphism.
pub type BoxedTypeConverter<T> = Box<dyn TypeConverter<Value = T> + Send + Sync>;

/// A composite parameter type that collects multiple values with different types.
///
/// Unlike regular types with `nargs`, each position in a tuple can have
/// a different type.
#[derive(Debug)]
pub struct TupleType {
    /// The types for each position in the tuple.
    types: Vec<TupleElementType>,
}

/// Closed element type and stable tuple-element wire ID.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
#[repr(u16)]
pub enum TupleElementType {
    String = 1,
    Int = 2,
    Float = 3,
    Bool = 4,
}

/// Invalid tuple type construction.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TupleTypeError {
    Empty,
    UnknownSpecifier { index: u64, value: String },
}

impl fmt::Display for TupleTypeError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Empty => write!(f, "tuple type must contain at least one element"),
            Self::UnknownSpecifier { index, value } => {
                write!(f, "unknown tuple type at index {index}: {value:?}")
            }
        }
    }
}

impl std::error::Error for TupleTypeError {}

impl TryFrom<&str> for TupleElementType {
    type Error = TupleTypeError;

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value.to_ascii_lowercase().as_str() {
            "string" | "str" | "text" => Ok(Self::String),
            "int" | "integer" => Ok(Self::Int),
            "float" => Ok(Self::Float),
            "bool" | "boolean" => Ok(Self::Bool),
            _ => Err(TupleTypeError::UnknownSpecifier {
                index: 0,
                value: value.to_owned(),
            }),
        }
    }
}

impl TupleType {
    /// Create a new tuple type from a list of type specifiers.
    ///
    /// Each specifier should be one of: "string", "int", "float", "bool"
    pub fn new<I, S>(types: I) -> Result<Self, TupleTypeError>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<str>,
    {
        let types = types
            .into_iter()
            .enumerate()
            .map(|(index, specifier)| {
                TupleElementType::try_from(specifier.as_ref()).map_err(|error| match error {
                    TupleTypeError::UnknownSpecifier { value, .. } => {
                        TupleTypeError::UnknownSpecifier {
                            index: u64::try_from(index).unwrap_or(u64::MAX),
                            value,
                        }
                    }
                    TupleTypeError::Empty => TupleTypeError::Empty,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        if types.is_empty() {
            return Err(TupleTypeError::Empty);
        }
        Ok(Self { types })
    }

    /// Create a tuple of strings.
    pub fn strings(count: usize) -> Result<Self, TupleTypeError> {
        if count == 0 {
            return Err(TupleTypeError::Empty);
        }
        Ok(Self {
            types: vec![TupleElementType::String; count],
        })
    }

    /// Create a tuple of integers.
    pub fn ints(count: usize) -> Result<Self, TupleTypeError> {
        if count == 0 {
            return Err(TupleTypeError::Empty);
        }
        Ok(Self {
            types: vec![TupleElementType::Int; count],
        })
    }
}

/// A converted tuple value with dynamic types.
#[derive(Debug, Clone, PartialEq)]
pub enum TupleValue {
    String(String),
    Int(i64),
    Float(f64),
    Bool(bool),
}

impl TupleValue {
    /// Get as string, if this is a string value.
    pub fn as_string(&self) -> Option<&str> {
        match self {
            TupleValue::String(s) => Some(s),
            _ => None,
        }
    }

    /// Get as integer, if this is an integer value.
    pub fn as_int(&self) -> Option<i64> {
        match self {
            TupleValue::Int(i) => Some(*i),
            _ => None,
        }
    }

    /// Get as float, if this is a float value.
    pub fn as_float(&self) -> Option<f64> {
        match self {
            TupleValue::Float(f) => Some(*f),
            _ => None,
        }
    }

    /// Get as bool, if this is a bool value.
    pub fn as_bool(&self) -> Option<bool> {
        match self {
            TupleValue::Bool(b) => Some(*b),
            _ => None,
        }
    }
}

impl TupleType {
    /// Convert a single element at the given index.
    ///
    /// This is the preferred way to convert tuple elements - the parser
    /// should call this once for each argument consumed.
    pub fn convert_element(&self, index: usize, value: &str) -> Result<TupleValue, String> {
        let element_type = self.types.get(index).ok_or_else(|| {
            format!(
                "tuple index {} out of bounds (arity {})",
                index,
                self.types.len()
            )
        })?;

        match element_type {
            TupleElementType::String => Ok(TupleValue::String(value.to_string())),
            TupleElementType::Int => INT.convert(value).map(TupleValue::Int),
            TupleElementType::Float => FLOAT.convert(value).map(TupleValue::Float),
            TupleElementType::Bool => {
                let b = BoolType::str_to_bool(value)
                    .ok_or_else(|| format!("'{}' is not a valid boolean", value))?;
                Ok(TupleValue::Bool(b))
            }
        }
    }

    /// Convert a slice of pre-split values into a tuple.
    ///
    /// This is the standard Click-compatible conversion - the parser provides
    /// already-split argument values.
    pub fn convert_values(&self, values: &[&str]) -> Result<Vec<TupleValue>, String> {
        if values.len() != self.types.len() {
            return Err(format!(
                "{} values are required, but {} were given",
                self.types.len(),
                values.len()
            ));
        }

        values
            .iter()
            .enumerate()
            .map(|(i, v)| self.convert_element(i, v))
            .collect()
    }
}

impl TypeConverter for TupleType {
    type Value = Vec<TupleValue>;

    fn name(&self) -> &str {
        "TUPLE"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        // When called with a single value, this is typically for a single-element
        // tuple or when the entire tuple is provided as one string (e.g., from envvar).
        // For envvar compatibility, split on whitespace. For proper CLI parsing,
        // use convert_values() with pre-split arguments.
        let parts: Vec<&str> = value.split_whitespace().collect();
        self.convert_values(&parts)
    }

    fn convert_many(&self, values: &[String]) -> Result<Self::Value, String> {
        let values = values.iter().map(String::as_str).collect::<Vec<_>>();
        self.convert_values(&values)
    }

    fn get_metavar(&self) -> Option<String> {
        let names: Vec<&str> = self
            .types
            .iter()
            .map(|t| match t {
                TupleElementType::String => "TEXT",
                TupleElementType::Int => "INTEGER",
                TupleElementType::Float => "FLOAT",
                TupleElementType::Bool => "BOOLEAN",
            })
            .collect();
        Some(format!("<{}>", names.join(" ")))
    }

    fn is_composite(&self) -> bool {
        true
    }

    fn arity(&self) -> usize {
        self.types.len()
    }
}

macro_rules! structured_scalar_converter {
    ($($type:ty => $kind:expr),+ $(,)?) => {
        $(
            impl structured_type_sealed::Sealed for $type {}

            impl StructuredTypeConverter for $type {
                fn structured_descriptor_with_limits(
                    &self,
                    limits: ParameterTypeLimits,
                ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError> {
                    ParameterTypeDescriptor::try_new_with_limits($kind, limits)
                }
            }
        )+
    };
}

structured_scalar_converter!(
    StringType => ParameterTypeKind::String,
    IntType => ParameterTypeKind::Int,
    FloatType => ParameterTypeKind::Float,
    BoolType => ParameterTypeKind::Bool,
    UuidType => ParameterTypeKind::Uuid,
    UnprocessedType => ParameterTypeKind::Unprocessed,
);

impl structured_type_sealed::Sealed for IntRange {}

impl StructuredTypeConverter for IntRange {
    fn structured_descriptor_with_limits(
        &self,
        limits: ParameterTypeLimits,
    ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError> {
        ParameterTypeDescriptor::try_new_with_limits(
            ParameterTypeKind::IntRange {
                min: self.min,
                max: self.max,
                min_open: self.min_open,
                max_open: self.max_open,
                clamp: self.clamp,
            },
            limits,
        )
    }
}

impl structured_type_sealed::Sealed for FloatRange {}

impl StructuredTypeConverter for FloatRange {
    fn structured_descriptor_with_limits(
        &self,
        limits: ParameterTypeLimits,
    ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError> {
        ParameterTypeDescriptor::try_new_with_limits(
            ParameterTypeKind::FloatRange {
                min: self.min.map(ClickFloat::new),
                max: self.max.map(ClickFloat::new),
                min_open: self.min_open,
                max_open: self.max_open,
                clamp: self.clamp,
            },
            limits,
        )
    }
}

impl structured_type_sealed::Sealed for PathType {}

impl StructuredTypeConverter for PathType {
    fn structured_descriptor_with_limits(
        &self,
        limits: ParameterTypeLimits,
    ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError> {
        ParameterTypeDescriptor::try_new_with_limits(
            ParameterTypeKind::Path {
                exists: self.exists,
                file_okay: self.file_okay,
                dir_okay: self.dir_okay,
                readable: self.readable,
                writable: self.writable,
                executable: self.executable,
                resolve_path: self.resolve_path,
                allow_dash: self.allow_dash,
            },
            limits,
        )
    }
}

impl structured_type_sealed::Sealed for DateTimeType {}

impl StructuredTypeConverter for DateTimeType {
    fn structured_descriptor_with_limits(
        &self,
        limits: ParameterTypeLimits,
    ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError> {
        preflight_descriptor_strings(&self.formats, ParameterTypeCollection::DateTime, limits)?;
        validate_datetime_formats(&self.formats)?;
        ParameterTypeDescriptor::try_new_with_limits(
            ParameterTypeKind::DateTime {
                formats: self.formats.clone(),
            },
            limits,
        )
    }
}

impl structured_type_sealed::Sealed for Choice {}

impl StructuredTypeConverter for Choice {
    fn structured_descriptor_with_limits(
        &self,
        limits: ParameterTypeLimits,
    ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError> {
        preflight_descriptor_strings(&self.choices, ParameterTypeCollection::Choice, limits)?;
        validate_choices(&self.choices, self.case_sensitive)?;
        ParameterTypeDescriptor::try_new_with_limits(
            ParameterTypeKind::Choice {
                choices: self.choices.clone(),
                case_sensitive: self.case_sensitive,
            },
            limits,
        )
    }
}

impl structured_type_sealed::Sealed for FileType {}

impl StructuredTypeConverter for FileType {
    fn structured_descriptor_with_limits(
        &self,
        limits: ParameterTypeLimits,
    ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError> {
        ParameterTypeDescriptor::try_unsupported_with_limits(
            self.name(),
            UnsupportedParameterType::FileResource,
            limits,
        )
    }
}

impl structured_type_sealed::Sealed for TupleType {}

impl StructuredTypeConverter for TupleType {
    fn structured_descriptor_with_limits(
        &self,
        limits: ParameterTypeLimits,
    ) -> Result<ParameterTypeDescriptor, ParameterTypeDescriptorError> {
        preflight_descriptor_collection(self.types.len(), ParameterTypeCollection::Tuple, limits)?;
        let elements = self
            .types
            .iter()
            .map(|element| {
                let kind = match element {
                    TupleElementType::String => ParameterTypeKind::String,
                    TupleElementType::Int => ParameterTypeKind::Int,
                    TupleElementType::Float => ParameterTypeKind::Float,
                    TupleElementType::Bool => ParameterTypeKind::Bool,
                };
                ParameterTypeDescriptor::try_new(kind)
            })
            .collect::<Result<Vec<_>, _>>()?;
        ParameterTypeDescriptor::try_new_with_limits(ParameterTypeKind::Tuple { elements }, limits)
    }
}

impl IntoClickValue for Uuid {
    fn into_click_value(self) -> Result<ClickValue, String> {
        Ok(ClickValue::Uuid(*self.as_bytes()))
    }
}

impl IntoClickValue for NaiveDateTime {
    fn into_click_value(self) -> Result<ClickValue, String> {
        let utc = self.and_utc();
        ClickDateTime::new(utc.timestamp(), utc.timestamp_subsec_nanos())
            .map(ClickValue::DateTime)
            .map_err(|error| error.to_string())
    }
}

impl IntoClickValue for PathBuf {
    fn into_click_value(self) -> Result<ClickValue, String> {
        self.into_os_string()
            .into_string()
            .map(ClickValue::String)
            .map_err(|_| "path cannot be represented as UTF-8".to_string())
    }
}

impl IntoClickValue for LazyFile {
    fn into_click_value(self) -> Result<ClickValue, String> {
        drop(self);
        Err("FileType produces a Rust-only resource and is not a ClickValue".to_string())
    }
}

impl IntoClickValue for Vec<TupleValue> {
    fn into_click_value(self) -> Result<ClickValue, String> {
        Ok(ClickValue::Tuple(
            self.into_iter()
                .map(|value| match value {
                    TupleValue::String(value) => ClickValue::String(value),
                    TupleValue::Int(value) => ClickValue::I64(value),
                    TupleValue::Float(value) => ClickValue::f64(value),
                    TupleValue::Bool(value) => ClickValue::Bool(value),
                })
                .collect(),
        ))
    }
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_string_type() {
        assert_eq!(STRING.convert("hello").unwrap(), "hello");
        assert_eq!(STRING.convert("  spaces  ").unwrap(), "  spaces  ");
        assert_eq!(STRING.name(), "TEXT");
    }

    #[test]
    fn test_int_type() {
        assert_eq!(INT.convert("42").unwrap(), 42);
        assert_eq!(INT.convert("-123").unwrap(), -123);
        assert_eq!(INT.convert("  456  ").unwrap(), 456);
        assert!(INT.convert("not a number").is_err());
        assert!(INT.convert("3.14").is_err());
    }

    #[test]
    fn test_float_type() {
        assert_eq!(FLOAT.convert("2.75").unwrap(), 2.75);
        assert_eq!(FLOAT.convert("-2.5").unwrap(), -2.5);
        assert_eq!(FLOAT.convert("42").unwrap(), 42.0);
        assert!(FLOAT.convert("not a number").is_err());
    }

    #[test]
    fn test_bool_type() {
        assert!(BOOL.convert("true").unwrap());
        assert!(BOOL.convert("True").unwrap());
        assert!(BOOL.convert("TRUE").unwrap());
        assert!(BOOL.convert("yes").unwrap());
        assert!(BOOL.convert("1").unwrap());
        assert!(BOOL.convert("on").unwrap());
        assert!(!BOOL.convert("false").unwrap());
        assert!(!BOOL.convert("no").unwrap());
        assert!(!BOOL.convert("0").unwrap());
        assert!(!BOOL.convert("off").unwrap());
        assert!(BOOL.convert("maybe").is_err());
    }

    #[test]
    fn test_uuid_type() {
        let uuid_str = "550e8400-e29b-41d4-a716-446655440000";
        let result = UUID.convert(uuid_str).unwrap();
        assert_eq!(result.to_string(), uuid_str);
        assert!(UUID.convert("not-a-uuid").is_err());
    }

    #[test]
    fn test_int_range() {
        let range = IntRange::new().range(0, 100);
        assert_eq!(range.convert("50").unwrap(), 50);
        assert_eq!(range.convert("0").unwrap(), 0);
        assert_eq!(range.convert("100").unwrap(), 100);
        assert!(range.convert("-1").is_err());
        assert!(range.convert("101").is_err());
    }

    #[test]
    fn test_int_range_open() {
        let range = IntRange::new().min(0).max(10).min_open(true).max_open(true);
        assert!(range.convert("0").is_err()); // min is open
        assert!(range.convert("10").is_err()); // max is open
        assert_eq!(range.convert("1").unwrap(), 1);
        assert_eq!(range.convert("9").unwrap(), 9);
    }

    #[test]
    fn test_int_range_clamp() {
        let range = IntRange::new().range(0, 100).clamp(true);
        assert_eq!(range.convert("-50").unwrap(), 0);
        assert_eq!(range.convert("150").unwrap(), 100);
        assert_eq!(range.convert("50").unwrap(), 50);
    }

    #[test]
    fn test_float_range() {
        let range = FloatRange::new().range(0.0, 1.0);
        assert_eq!(range.convert("0.5").unwrap(), 0.5);
        assert_eq!(range.convert("0.0").unwrap(), 0.0);
        assert_eq!(range.convert("1.0").unwrap(), 1.0);
        assert!(range.convert("-0.1").is_err());
        assert!(range.convert("1.1").is_err());
    }

    #[test]
    fn test_datetime_type() {
        let dt = DateTimeType::new();

        // Date only
        let result = dt.convert("2024-01-15").unwrap();
        assert_eq!(result.date().to_string(), "2024-01-15");

        // Datetime with T
        let result = dt.convert("2024-01-15T10:30:00").unwrap();
        assert_eq!(result.to_string(), "2024-01-15 10:30:00");

        // Datetime with space
        let result = dt.convert("2024-01-15 10:30:00").unwrap();
        assert_eq!(result.to_string(), "2024-01-15 10:30:00");

        assert!(dt.convert("not a date").is_err());
    }

    #[test]
    fn test_choice() {
        let choice = Choice::new(["one", "two", "three"]);
        assert_eq!(choice.convert("one").unwrap(), "one");
        assert_eq!(choice.convert("two").unwrap(), "two");
        assert!(choice.convert("four").is_err());
    }

    #[test]
    fn test_choice_case_insensitive() {
        let choice = Choice::new(["One", "Two", "Three"]).case_sensitive(false);
        assert_eq!(choice.convert("one").unwrap(), "One");
        assert_eq!(choice.convert("ONE").unwrap(), "One");
        assert_eq!(choice.convert("oNe").unwrap(), "One");
    }

    #[test]
    fn test_choice_shell_complete() {
        let choice = Choice::new(["apple", "apricot", "banana"]);
        let completions = choice.shell_complete("ap");
        assert_eq!(completions.len(), 2);
        assert!(completions.iter().any(|c| c.value == "apple"));
        assert!(completions.iter().any(|c| c.value == "apricot"));
    }

    #[test]
    fn test_path_type() {
        let path = PathType::new().readable(false);
        // Pure conversion preserves text and does not resolve against ambient cwd.
        let result = path.convert("/some/path").unwrap();
        assert_eq!(result, PathBuf::from("/some/path"));

        let relative = path.convert("relative/../value").unwrap();
        assert_eq!(relative, PathBuf::from("relative/../value"));
    }

    #[test]
    fn test_path_effects_require_explicit_host() {
        let configurations = [
            PathType::new().exists(true),
            PathType::new().file_okay(false),
            PathType::new().dir_okay(false),
            PathType::new().readable(true),
            PathType::new().writable(true),
            PathType::new().executable(true),
            PathType::new().resolve_path(true),
        ];
        for path in configurations {
            let error = path.convert(".").unwrap_err();
            assert!(error.contains("explicit FilesystemHost"));
        }

        let path = PathType::new();
        assert_eq!(
            path.split_envvar_value("first:second"),
            vec!["first:second"]
        );
    }

    #[test]
    fn test_file_type_rejects_context_free_conversion() {
        let file_type = FileType::new();
        for value in ["-", "relative.txt", "/absolute.txt"] {
            let error = file_type.convert(value).unwrap_err();
            assert!(error.contains("explicit resource/filesystem host"));
        }
        assert_eq!(
            file_type.split_envvar_value("first:second"),
            vec!["first:second"]
        );
    }

    #[test]
    fn test_tuple_type() {
        let tuple = TupleType::new(["string", "int", "bool"]).unwrap();
        let result = tuple.convert("hello 42 true").unwrap();
        assert_eq!(result.len(), 3);
        assert_eq!(result[0].as_string(), Some("hello"));
        assert_eq!(result[1].as_int(), Some(42));
        assert_eq!(result[2].as_bool(), Some(true));
    }

    #[test]
    fn test_tuple_type_wrong_count() {
        let tuple = TupleType::new(["string", "int"]).unwrap();
        assert!(tuple.convert("hello").is_err());
        assert!(tuple.convert("hello 42 extra").is_err());
    }

    #[test]
    fn test_unprocessed() {
        assert_eq!(UNPROCESSED.convert("raw value").unwrap(), "raw value");
        assert_eq!(UNPROCESSED.name(), "TEXT");
    }

    #[test]
    fn test_completion_item() {
        let item = CompletionItem::new("test");
        assert_eq!(item.value, "test");
        assert_eq!(item.completion_type, "plain");
        assert!(item.help.is_none());

        let item = CompletionItem::with_type("path", "file").with_help("A file path");
        assert_eq!(item.value, "path");
        assert_eq!(item.completion_type, "file");
        assert_eq!(item.help, Some("A file path".to_string()));
    }
}
