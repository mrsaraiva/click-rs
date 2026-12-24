//! Wire-neutral projection for canonical parameter type descriptor records.
//!
//! The enclosing snapshot codec owns record framing. This module owns the
//! kind-specific field matrix and the lossless translation to and from the
//! closed core [`ParameterTypeDescriptor`] model.

use std::collections::HashSet;
use std::fmt;

use crate::types::{
    ParameterTypeDescriptor, ParameterTypeDescriptorError, ParameterTypeKind, ParameterTypeLimits,
    UnsupportedParameterType,
};
use crate::value::ClickFloat;

/// Common, presentation-facing fields of a CSB `TypeDescriptorRecord`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeDescriptorCommon {
    pub(crate) display_name: String,
    pub(crate) metavar: Option<String>,
    pub(crate) missing_message: Option<String>,
    pub(crate) conversion_callback_present: bool,
    pub(crate) completion_callback_present: bool,
}

/// A complete, validated CSB `TypeDescriptorRecord` projection.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeDescriptorRecord {
    pub(crate) common: TypeDescriptorCommon,
    pub(crate) descriptor: ParameterTypeDescriptor,
}

/// Wire-neutral field payload consumed and produced by `snapshot::codec`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TypeDescriptorFieldValue {
    Bool(bool),
    EnumU16(u16),
    U16(u16),
    I64(i64),
    F64Bits(u64),
    Utf8(String),
    VectorUtf8(Vec<String>),
    VectorU16(Vec<u16>),
}

/// One canonical field of record type 5.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct TypeDescriptorField {
    pub(crate) id: u16,
    pub(crate) value: TypeDescriptorFieldValue,
}

/// Stable reason a descriptor record cannot be projected or decoded.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum TypeDescriptorCodecError {
    DuplicateField(u16),
    MissingField(u16),
    UnknownField(u16),
    WrongFieldType(u16),
    ForbiddenField(u16),
    UnknownKind(u16),
    UnknownTupleElement(u16),
    UnsupportedTupleElement,
    UnknownExcludedReason(u16),
    NonFiniteFloatBound(u16),
    InvalidCommonString,
    UnsupportedDisplayNameMismatch,
    Descriptor(ParameterTypeDescriptorError),
}

impl fmt::Display for TypeDescriptorCodecError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::DuplicateField(id) => write!(formatter, "duplicate type-descriptor field {id}"),
            Self::MissingField(id) => write!(formatter, "missing type-descriptor field {id}"),
            Self::UnknownField(id) => write!(formatter, "unknown type-descriptor field {id}"),
            Self::WrongFieldType(id) => {
                write!(formatter, "wrong wire value for type-descriptor field {id}")
            }
            Self::ForbiddenField(id) => write!(
                formatter,
                "type-descriptor field {id} is forbidden for this kind"
            ),
            Self::UnknownKind(value) => write!(formatter, "unknown parameter type kind {value}"),
            Self::UnknownTupleElement(value) => {
                write!(formatter, "unknown tuple element kind {value}")
            }
            Self::UnsupportedTupleElement => {
                formatter.write_str("tuple element is not representable in CSB 1.0")
            }
            Self::UnknownExcludedReason(value) => {
                write!(formatter, "unknown excluded-resource reason {value}")
            }
            Self::NonFiniteFloatBound(id) => {
                write!(formatter, "non-finite float bound in field {id}")
            }
            Self::InvalidCommonString => {
                formatter.write_str("type descriptor common text exceeds finite limits")
            }
            Self::UnsupportedDisplayNameMismatch => formatter
                .write_str("unsupported descriptor name must equal its canonical display name"),
            Self::Descriptor(error) => error.fmt(formatter),
        }
    }
}

impl std::error::Error for TypeDescriptorCodecError {}

impl From<ParameterTypeDescriptorError> for TypeDescriptorCodecError {
    fn from(error: ParameterTypeDescriptorError) -> Self {
        Self::Descriptor(error)
    }
}

/// Project one validated descriptor to the exact CSB 1.0 field set.
pub(crate) fn encode_type_descriptor_fields(
    record: &TypeDescriptorRecord,
    limits: ParameterTypeLimits,
) -> Result<Vec<TypeDescriptorField>, TypeDescriptorCodecError> {
    record.descriptor.validate(limits)?;
    validate_common(&record.common, &record.descriptor, limits)?;
    if let ParameterTypeKind::Unsupported { name, .. } = record.descriptor.kind() {
        if name != &record.common.display_name {
            return Err(TypeDescriptorCodecError::UnsupportedDisplayNameMismatch);
        }
    }

    let mut fields = vec![
        enum_field(1, record.descriptor.tag() as u16),
        utf8_field(2, &record.common.display_name),
    ];
    if let Some(value) = &record.common.metavar {
        fields.push(utf8_field(3, value));
    }
    if let Some(value) = &record.common.missing_message {
        fields.push(utf8_field(4, value));
    }
    fields.extend([
        bool_field(5, record.common.conversion_callback_present),
        bool_field(6, record.common.completion_callback_present),
    ]);

    match record.descriptor.kind() {
        ParameterTypeKind::String
        | ParameterTypeKind::Unprocessed
        | ParameterTypeKind::Int
        | ParameterTypeKind::Float
        | ParameterTypeKind::Bool
        | ParameterTypeKind::Uuid => {}
        ParameterTypeKind::IntRange {
            min,
            max,
            min_open,
            max_open,
            clamp,
        } => {
            if let Some(value) = min {
                fields.push(field(7, TypeDescriptorFieldValue::I64(*value)));
            }
            if let Some(value) = max {
                fields.push(field(8, TypeDescriptorFieldValue::I64(*value)));
            }
            fields.extend([
                bool_field(11, *min_open),
                bool_field(12, *max_open),
                bool_field(13, *clamp),
            ]);
        }
        ParameterTypeKind::FloatRange {
            min,
            max,
            min_open,
            max_open,
            clamp,
        } => {
            if let Some(value) = min {
                fields.push(field(9, TypeDescriptorFieldValue::F64Bits(value.bits())));
            }
            if let Some(value) = max {
                fields.push(field(10, TypeDescriptorFieldValue::F64Bits(value.bits())));
            }
            fields.extend([
                bool_field(11, *min_open),
                bool_field(12, *max_open),
                bool_field(13, *clamp),
            ]);
        }
        ParameterTypeKind::DateTime { formats } => fields.push(field(
            14,
            TypeDescriptorFieldValue::VectorUtf8(formats.clone()),
        )),
        ParameterTypeKind::Choice {
            choices,
            case_sensitive,
        } => fields.extend([
            field(15, TypeDescriptorFieldValue::VectorUtf8(choices.clone())),
            bool_field(16, *case_sensitive),
        ]),
        ParameterTypeKind::Path {
            exists,
            file_okay,
            dir_okay,
            readable,
            writable,
            executable,
            resolve_path,
            allow_dash,
        } => fields.extend([
            bool_field(17, *exists),
            bool_field(18, *file_okay),
            bool_field(19, *dir_okay),
            bool_field(20, *readable),
            bool_field(21, *writable),
            bool_field(22, *executable),
            bool_field(23, *resolve_path),
            bool_field(24, *allow_dash),
            field(25, TypeDescriptorFieldValue::U16(1)),
        ]),
        ParameterTypeKind::Tuple { elements } => {
            let elements = elements
                .iter()
                .map(|element| match element.kind() {
                    ParameterTypeKind::String => Ok(1),
                    ParameterTypeKind::Int => Ok(2),
                    ParameterTypeKind::Float => Ok(3),
                    ParameterTypeKind::Bool => Ok(4),
                    _ => Err(TypeDescriptorCodecError::UnsupportedTupleElement),
                })
                .collect::<Result<Vec<_>, _>>()?;
            fields.push(field(26, TypeDescriptorFieldValue::VectorU16(elements)));
        }
        ParameterTypeKind::Unsupported { reason, .. } => {
            if *reason == UnsupportedParameterType::FileResource {
                fields.push(enum_field(27, 1));
            }
        }
    }

    fields.sort_by_key(|value| value.id);
    Ok(fields)
}

/// Decode and validate one complete CSB 1.0 record type 5 field set.
pub(crate) fn decode_type_descriptor_fields(
    fields: Vec<TypeDescriptorField>,
    limits: ParameterTypeLimits,
) -> Result<TypeDescriptorRecord, TypeDescriptorCodecError> {
    let fields = FieldSet::new(fields)?;
    let kind = fields.required_enum(1)?;
    let common = TypeDescriptorCommon {
        display_name: fields.required_utf8(2)?.to_owned(),
        metavar: fields.optional_utf8(3)?.map(str::to_owned),
        missing_message: fields.optional_utf8(4)?.map(str::to_owned),
        conversion_callback_present: fields.required_bool(5)?,
        completion_callback_present: fields.required_bool(6)?,
    };

    let (allowed, descriptor_kind): (&[u16], ParameterTypeKind) = match kind {
        1 => (&[1, 2, 3, 4, 5, 6], ParameterTypeKind::String),
        2 => (&[1, 2, 3, 4, 5, 6], ParameterTypeKind::Unprocessed),
        3 => (&[1, 2, 3, 4, 5, 6], ParameterTypeKind::Int),
        4 => (&[1, 2, 3, 4, 5, 6], ParameterTypeKind::Float),
        5 => (&[1, 2, 3, 4, 5, 6], ParameterTypeKind::Bool),
        6 => (&[1, 2, 3, 4, 5, 6], ParameterTypeKind::Uuid),
        7 => (
            &[1, 2, 3, 4, 5, 6, 7, 8, 11, 12, 13],
            ParameterTypeKind::IntRange {
                min: fields.optional_i64(7)?,
                max: fields.optional_i64(8)?,
                min_open: fields.required_bool(11)?,
                max_open: fields.required_bool(12)?,
                clamp: fields.required_bool(13)?,
            },
        ),
        8 => (
            &[1, 2, 3, 4, 5, 6, 9, 10, 11, 12, 13],
            ParameterTypeKind::FloatRange {
                min: fields.optional_finite_float(9)?,
                max: fields.optional_finite_float(10)?,
                min_open: fields.required_bool(11)?,
                max_open: fields.required_bool(12)?,
                clamp: fields.required_bool(13)?,
            },
        ),
        9 => (
            &[1, 2, 3, 4, 5, 6, 14],
            ParameterTypeKind::DateTime {
                formats: fields.required_vector_utf8(14)?.to_vec(),
            },
        ),
        10 => (
            &[1, 2, 3, 4, 5, 6, 15, 16],
            ParameterTypeKind::Choice {
                choices: fields.required_vector_utf8(15)?.to_vec(),
                case_sensitive: fields.required_bool(16)?,
            },
        ),
        11 => {
            if fields.required_u16(25)? != 1 {
                return Err(TypeDescriptorCodecError::WrongFieldType(25));
            }
            (
                &[1, 2, 3, 4, 5, 6, 17, 18, 19, 20, 21, 22, 23, 24, 25],
                ParameterTypeKind::Path {
                    exists: fields.required_bool(17)?,
                    file_okay: fields.required_bool(18)?,
                    dir_okay: fields.required_bool(19)?,
                    readable: fields.required_bool(20)?,
                    writable: fields.required_bool(21)?,
                    executable: fields.required_bool(22)?,
                    resolve_path: fields.required_bool(23)?,
                    allow_dash: fields.required_bool(24)?,
                },
            )
        }
        12 => {
            let elements = fields
                .required_vector_u16(26)?
                .iter()
                .map(|kind| {
                    let kind = match *kind {
                        1 => ParameterTypeKind::String,
                        2 => ParameterTypeKind::Int,
                        3 => ParameterTypeKind::Float,
                        4 => ParameterTypeKind::Bool,
                        value => return Err(TypeDescriptorCodecError::UnknownTupleElement(value)),
                    };
                    ParameterTypeDescriptor::try_new_with_limits(kind, limits).map_err(Into::into)
                })
                .collect::<Result<Vec<_>, TypeDescriptorCodecError>>()?;
            (
                &[1, 2, 3, 4, 5, 6, 26],
                ParameterTypeKind::Tuple { elements },
            )
        }
        13 => (
            &[1, 2, 3, 4, 5, 6],
            ParameterTypeKind::Unsupported {
                name: common.display_name.clone(),
                reason: UnsupportedParameterType::CustomConverter,
            },
        ),
        14 => {
            let reason = fields.required_enum(27)?;
            if reason != 1 {
                return Err(TypeDescriptorCodecError::UnknownExcludedReason(reason));
            }
            (
                &[1, 2, 3, 4, 5, 6, 27],
                ParameterTypeKind::Unsupported {
                    name: common.display_name.clone(),
                    reason: UnsupportedParameterType::FileResource,
                },
            )
        }
        value => return Err(TypeDescriptorCodecError::UnknownKind(value)),
    };

    fields.reject_forbidden(allowed)?;
    let descriptor = ParameterTypeDescriptor::try_new_with_limits(descriptor_kind, limits)?;
    validate_common(&common, &descriptor, limits)?;
    Ok(TypeDescriptorRecord { common, descriptor })
}

fn validate_common(
    common: &TypeDescriptorCommon,
    descriptor: &ParameterTypeDescriptor,
    limits: ParameterTypeLimits,
) -> Result<(), TypeDescriptorCodecError> {
    let values = [
        Some(common.display_name.as_str()),
        common.metavar.as_deref(),
        common.missing_message.as_deref(),
    ];
    let mut total = descriptor_extra_string_bytes(descriptor);
    for value in values.into_iter().flatten() {
        let length = u64::try_from(value.len()).unwrap_or(u64::MAX);
        total = total.saturating_add(length);
        if length > limits.max_string_bytes || total > limits.max_total_string_bytes {
            return Err(TypeDescriptorCodecError::InvalidCommonString);
        }
    }
    if common.display_name.is_empty() {
        return Err(TypeDescriptorCodecError::InvalidCommonString);
    }
    Ok(())
}

fn descriptor_extra_string_bytes(descriptor: &ParameterTypeDescriptor) -> u64 {
    match descriptor.kind() {
        ParameterTypeKind::DateTime { formats } => formats.iter().fold(0_u64, |total, value| {
            total.saturating_add(u64::try_from(value.len()).unwrap_or(u64::MAX))
        }),
        ParameterTypeKind::Choice { choices, .. } => choices.iter().fold(0_u64, |total, value| {
            total.saturating_add(u64::try_from(value.len()).unwrap_or(u64::MAX))
        }),
        // The unsupported name is encoded by common field 2, so count it once.
        _ => 0,
    }
}

fn field(id: u16, value: TypeDescriptorFieldValue) -> TypeDescriptorField {
    TypeDescriptorField { id, value }
}

fn bool_field(id: u16, value: bool) -> TypeDescriptorField {
    field(id, TypeDescriptorFieldValue::Bool(value))
}

fn enum_field(id: u16, value: u16) -> TypeDescriptorField {
    field(id, TypeDescriptorFieldValue::EnumU16(value))
}

fn utf8_field(id: u16, value: &str) -> TypeDescriptorField {
    field(id, TypeDescriptorFieldValue::Utf8(value.to_owned()))
}

struct FieldSet {
    fields: Vec<TypeDescriptorField>,
}

impl FieldSet {
    fn new(fields: Vec<TypeDescriptorField>) -> Result<Self, TypeDescriptorCodecError> {
        let mut ids = HashSet::with_capacity(fields.len());
        for field in &fields {
            if !(1..=27).contains(&field.id) {
                return Err(TypeDescriptorCodecError::UnknownField(field.id));
            }
            if !ids.insert(field.id) {
                return Err(TypeDescriptorCodecError::DuplicateField(field.id));
            }
        }
        Ok(Self { fields })
    }

    fn get(&self, id: u16) -> Option<&TypeDescriptorFieldValue> {
        self.fields
            .iter()
            .find(|field| field.id == id)
            .map(|field| &field.value)
    }

    fn required_bool(&self, id: u16) -> Result<bool, TypeDescriptorCodecError> {
        match self.get(id) {
            Some(TypeDescriptorFieldValue::Bool(value)) => Ok(*value),
            Some(_) => Err(TypeDescriptorCodecError::WrongFieldType(id)),
            None => Err(TypeDescriptorCodecError::MissingField(id)),
        }
    }

    fn required_enum(&self, id: u16) -> Result<u16, TypeDescriptorCodecError> {
        match self.get(id) {
            Some(TypeDescriptorFieldValue::EnumU16(value)) => Ok(*value),
            Some(_) => Err(TypeDescriptorCodecError::WrongFieldType(id)),
            None => Err(TypeDescriptorCodecError::MissingField(id)),
        }
    }

    fn required_u16(&self, id: u16) -> Result<u16, TypeDescriptorCodecError> {
        match self.get(id) {
            Some(TypeDescriptorFieldValue::U16(value)) => Ok(*value),
            Some(_) => Err(TypeDescriptorCodecError::WrongFieldType(id)),
            None => Err(TypeDescriptorCodecError::MissingField(id)),
        }
    }

    fn required_utf8(&self, id: u16) -> Result<&str, TypeDescriptorCodecError> {
        match self.get(id) {
            Some(TypeDescriptorFieldValue::Utf8(value)) => Ok(value),
            Some(_) => Err(TypeDescriptorCodecError::WrongFieldType(id)),
            None => Err(TypeDescriptorCodecError::MissingField(id)),
        }
    }

    fn optional_utf8(&self, id: u16) -> Result<Option<&str>, TypeDescriptorCodecError> {
        match self.get(id) {
            Some(TypeDescriptorFieldValue::Utf8(value)) => Ok(Some(value)),
            Some(_) => Err(TypeDescriptorCodecError::WrongFieldType(id)),
            None => Ok(None),
        }
    }

    fn optional_i64(&self, id: u16) -> Result<Option<i64>, TypeDescriptorCodecError> {
        match self.get(id) {
            Some(TypeDescriptorFieldValue::I64(value)) => Ok(Some(*value)),
            Some(_) => Err(TypeDescriptorCodecError::WrongFieldType(id)),
            None => Ok(None),
        }
    }

    fn optional_finite_float(
        &self,
        id: u16,
    ) -> Result<Option<ClickFloat>, TypeDescriptorCodecError> {
        match self.get(id) {
            Some(TypeDescriptorFieldValue::F64Bits(bits)) => {
                let value = ClickFloat::from_bits(*bits);
                if value.bits() != *bits || !value.get().is_finite() {
                    Err(TypeDescriptorCodecError::NonFiniteFloatBound(id))
                } else {
                    Ok(Some(value))
                }
            }
            Some(_) => Err(TypeDescriptorCodecError::WrongFieldType(id)),
            None => Ok(None),
        }
    }

    fn required_vector_utf8(&self, id: u16) -> Result<&[String], TypeDescriptorCodecError> {
        match self.get(id) {
            Some(TypeDescriptorFieldValue::VectorUtf8(values)) => Ok(values),
            Some(_) => Err(TypeDescriptorCodecError::WrongFieldType(id)),
            None => Err(TypeDescriptorCodecError::MissingField(id)),
        }
    }

    fn required_vector_u16(&self, id: u16) -> Result<&[u16], TypeDescriptorCodecError> {
        match self.get(id) {
            Some(TypeDescriptorFieldValue::VectorU16(values)) => Ok(values),
            Some(_) => Err(TypeDescriptorCodecError::WrongFieldType(id)),
            None => Err(TypeDescriptorCodecError::MissingField(id)),
        }
    }

    fn reject_forbidden(&self, allowed: &[u16]) -> Result<(), TypeDescriptorCodecError> {
        if let Some(field) = self
            .fields
            .iter()
            .find(|field| !allowed.contains(&field.id))
        {
            Err(TypeDescriptorCodecError::ForbiddenField(field.id))
        } else {
            Ok(())
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn common() -> TypeDescriptorCommon {
        TypeDescriptorCommon {
            display_name: "type".to_owned(),
            metavar: Some("VALUE".to_owned()),
            missing_message: None,
            conversion_callback_present: false,
            completion_callback_present: true,
        }
    }

    fn round_trip(kind: ParameterTypeKind) {
        let record = TypeDescriptorRecord {
            common: common(),
            descriptor: ParameterTypeDescriptor::try_new(kind).unwrap(),
        };
        let fields =
            encode_type_descriptor_fields(&record, ParameterTypeLimits::default()).unwrap();
        assert_eq!(
            decode_type_descriptor_fields(fields, ParameterTypeLimits::default()).unwrap(),
            record
        );
    }

    #[test]
    fn exact_kind_matrices_round_trip() {
        round_trip(ParameterTypeKind::String);
        round_trip(ParameterTypeKind::Unprocessed);
        round_trip(ParameterTypeKind::Int);
        round_trip(ParameterTypeKind::Float);
        round_trip(ParameterTypeKind::Bool);
        round_trip(ParameterTypeKind::Uuid);
        round_trip(ParameterTypeKind::IntRange {
            min: Some(-2),
            max: Some(9),
            min_open: false,
            max_open: true,
            clamp: false,
        });
        round_trip(ParameterTypeKind::FloatRange {
            min: Some(ClickFloat::new(-0.0)),
            max: Some(ClickFloat::new(3.5)),
            min_open: false,
            max_open: false,
            clamp: true,
        });
        round_trip(ParameterTypeKind::DateTime {
            formats: vec!["%Y-%m-%d".to_owned()],
        });
        round_trip(ParameterTypeKind::Choice {
            choices: vec!["a".to_owned(), "b".to_owned()],
            case_sensitive: true,
        });
        round_trip(ParameterTypeKind::Path {
            exists: true,
            file_okay: true,
            dir_okay: false,
            readable: true,
            writable: false,
            executable: false,
            resolve_path: true,
            allow_dash: false,
        });
        round_trip(ParameterTypeKind::Tuple {
            elements: vec![
                ParameterTypeDescriptor::try_new(ParameterTypeKind::String).unwrap(),
                ParameterTypeDescriptor::try_new(ParameterTypeKind::Int).unwrap(),
            ],
        });
    }

    #[test]
    fn excluded_and_custom_round_trip() {
        for reason in [
            UnsupportedParameterType::CustomConverter,
            UnsupportedParameterType::FileResource,
        ] {
            let descriptor = ParameterTypeDescriptor::try_new(ParameterTypeKind::Unsupported {
                name: "opaque".to_owned(),
                reason,
            })
            .unwrap();
            let record = TypeDescriptorRecord {
                common: TypeDescriptorCommon {
                    display_name: "opaque".to_owned(),
                    ..common()
                },
                descriptor,
            };
            let fields =
                encode_type_descriptor_fields(&record, ParameterTypeLimits::default()).unwrap();
            assert_eq!(
                decode_type_descriptor_fields(fields, ParameterTypeLimits::default()).unwrap(),
                record
            );
        }
    }

    #[test]
    fn forbidden_kind_field_is_rejected() {
        let record = TypeDescriptorRecord {
            common: common(),
            descriptor: ParameterTypeDescriptor::try_new(ParameterTypeKind::String).unwrap(),
        };
        let mut fields =
            encode_type_descriptor_fields(&record, ParameterTypeLimits::default()).unwrap();
        fields.push(bool_field(11, false));
        assert_eq!(
            decode_type_descriptor_fields(fields, ParameterTypeLimits::default()).unwrap_err(),
            TypeDescriptorCodecError::ForbiddenField(11)
        );
    }

    #[test]
    fn noncanonical_float_bits_are_rejected() {
        let record = TypeDescriptorRecord {
            common: common(),
            descriptor: ParameterTypeDescriptor::try_new(ParameterTypeKind::FloatRange {
                min: Some(ClickFloat::new(1.0)),
                max: None,
                min_open: false,
                max_open: false,
                clamp: false,
            })
            .unwrap(),
        };
        let mut fields =
            encode_type_descriptor_fields(&record, ParameterTypeLimits::default()).unwrap();
        let bound = fields.iter_mut().find(|field| field.id == 9).unwrap();
        bound.value = TypeDescriptorFieldValue::F64Bits(f64::NAN.to_bits());
        assert_eq!(
            decode_type_descriptor_fields(fields, ParameterTypeLimits::default()).unwrap_err(),
            TypeDescriptorCodecError::NonFiniteFloatBound(9)
        );
    }
}
