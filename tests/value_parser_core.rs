use click::types::{
    Choice, CompletionProviderError, CompletionProviderErrorCode, DateTimeType, FloatRange,
    IntRange, ParameterTypeCollection, ParameterTypeDescriptor, ParameterTypeDescriptorError,
    ParameterTypeKind, ParameterTypeLimit, ParameterTypeLimits, ParameterTypeTag,
    StructuredTypeConverter, TupleTypeError, UnsupportedParameterType, BOOL, STRING, UNPROCESSED,
    UUID,
};
use click::ClickValueTag;
use click::{
    Argument, ClickMap, ClickOption, ClickValue, ContextBuilder, FileMode, FileType,
    IntoClickValue, InvocationLimits, LazyFile, LogicalCwd, Nargs, OptionAction, OptionParser,
    Parameter, ParsedValue, PathFlavor, PathType, TupleType, TypeConversionContext,
    TypeConversionError, TypeConverter, ValueTypeConverter, FLOAT, INT,
};
use std::path::PathBuf;

fn conversion_context(cwd: &LogicalCwd) -> TypeConversionContext<'_> {
    TypeConversionContext::new(cwd, None, InvocationLimits::default().path_bytes).unwrap()
}

fn convert_argument(argument: &Argument, value: &str) -> Result<ClickValue, TypeConversionError> {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    argument.convert_value(value, conversion_context(&cwd))
}

fn convert_option(option: &ClickOption, value: &str) -> Result<ClickValue, TypeConversionError> {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    option.convert_value(value, conversion_context(&cwd))
}

fn convert_values(
    converter: &dyn ValueTypeConverter,
    values: &[String],
) -> Result<ClickValue, TypeConversionError> {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    converter.convert_values(values, conversion_context(&cwd))
}

#[test]
fn built_in_converters_produce_click_values() {
    let integer = Argument::new("count").type_(INT).build();
    assert_eq!(
        convert_argument(&integer, "42").unwrap(),
        ClickValue::I64(42)
    );

    let float = ClickOption::new(&["--ratio"]).type_(FLOAT).build();
    assert_eq!(
        convert_option(&float, "NaN").unwrap(),
        ClickValue::f64(f64::NAN)
    );

    let tuple = Argument::new("pair")
        .type_(TupleType::new(["string", "int"]).unwrap())
        .build();
    assert_eq!(tuple.nargs(), Nargs::Count(2));
    assert_eq!(
        convert_values(tuple.type_converter(), &["age".into(), "42".into()]).unwrap(),
        ClickValue::Tuple(vec!["age".into(), ClickValue::I64(42)])
    );
}

#[test]
fn parameter_callbacks_transform_only_click_values() {
    let option = ClickOption::new(&["--name"])
        .callback(|_, _, value| {
            let name = value
                .as_str()
                .ok_or_else(|| click::ClickError::usage("name must be a string"))?;
            Ok(ClickValue::String(name.to_uppercase()))
        })
        .build();
    let callback = option.config.callback.as_ref().unwrap();
    let context = ContextBuilder::new().build();

    assert_eq!(
        callback(&context, &option, ClickValue::String("alice".into())).unwrap(),
        ClickValue::String("ALICE".into())
    );
}

#[test]
fn parser_counts_use_semantic_i64_width() {
    let mut parser = OptionParser::new();
    parser.add_option(
        &["-v", "--verbose"],
        "verbose",
        OptionAction::Count,
        0,
        None,
    );
    let (values, remaining, order) = parser
        .parse_args(vec!["-vv".into(), "tail".into()])
        .unwrap();

    assert_eq!(values.get("verbose"), Some(&ParsedValue::Count(2)));
    assert_eq!(remaining, vec!["tail"]);
    assert_eq!(order, vec!["verbose", "verbose"]);
}

#[derive(Debug)]
struct CustomType;

#[derive(Debug)]
struct CustomValue(i64);

impl IntoClickValue for CustomValue {
    fn into_click_value(self) -> Result<ClickValue, String> {
        ClickValue::map(vec![("custom".into(), ClickValue::I64(self.0))])
            .map_err(|error| error.to_string())
    }
}

impl TypeConverter for CustomType {
    type Value = CustomValue;

    fn name(&self) -> &str {
        "CUSTOM"
    }

    fn convert(&self, value: &str) -> Result<Self::Value, String> {
        value
            .parse()
            .map(CustomValue)
            .map_err(|_| "invalid custom integer".into())
    }
}

#[test]
fn custom_converters_explicitly_project_into_click_value() {
    let argument = Argument::new("custom").custom_type(CustomType).build();
    assert_eq!(
        convert_argument(&argument, "7").unwrap(),
        ClickValue::map(vec![("custom".into(), ClickValue::I64(7))]).unwrap()
    );
}

#[test]
fn public_map_payload_cannot_bypass_duplicate_validation() {
    let error = ClickMap::new(vec![
        ("same".into(), ClickValue::I64(1)),
        ("same".into(), ClickValue::I64(2)),
    ])
    .unwrap_err();
    assert!(error.to_string().contains("duplicate ClickValue map key"));

    let map = ClickMap::new(vec![("valid".into(), ClickValue::Bool(true))]).unwrap();
    let value = ClickValue::Map(map);
    assert_eq!(
        value.as_map(),
        Some(&[("valid".into(), ClickValue::Bool(true))][..])
    );
}

#[test]
fn path_conversion_never_falls_back_to_ambient_filesystem_state() {
    let lexical_argument = Argument::new("path")
        .type_(PathType::new().readable(false))
        .build();
    let lexical = convert_argument(&lexical_argument, "relative/../target").unwrap();
    assert_eq!(lexical, ClickValue::String("target".into()));

    let checked = Argument::new("path")
        .type_(PathType::new().exists(true))
        .build();
    let error = convert_argument(&checked, ".").unwrap_err();
    assert!(matches!(
        error,
        TypeConversionError::Click(click::ClickError::UnsupportedHostOperation {
            family: "Filesystem",
            operation: "stat"
        })
    ));

    let file_type = FileType::new();
    assert!(file_type.convert("-").is_err());
    assert_eq!(
        file_type.split_envvar_value("input:output"),
        vec!["input:output"]
    );

    let resource = LazyFile::new(PathBuf::from("never-opened"), FileMode::Read);
    let error = resource.into_click_value().unwrap_err();
    assert!(error.contains("Rust-only resource"));
}

#[test]
fn built_in_descriptors_round_trip_exact_value_tags_and_constraints() {
    let scalar_cases = [
        (
            Argument::new("text").type_(STRING).build(),
            "hello",
            ClickValueTag::String,
        ),
        (
            Argument::new("int").type_(INT).build(),
            "42",
            ClickValueTag::I64,
        ),
        (
            Argument::new("float").type_(FLOAT).build(),
            "-0.0",
            ClickValueTag::F64,
        ),
        (
            Argument::new("bool").type_(BOOL).build(),
            "yes",
            ClickValueTag::Bool,
        ),
        (
            Argument::new("uuid").type_(UUID).build(),
            "550e8400-e29b-41d4-a716-446655440000",
            ClickValueTag::Uuid,
        ),
        (
            Argument::new("raw").type_(UNPROCESSED).build(),
            "raw",
            ClickValueTag::String,
        ),
    ];
    for (argument, raw, expected_tag) in scalar_cases {
        let descriptor = argument.type_converter().descriptor().unwrap();
        assert_eq!(descriptor.value_tag(), Some(expected_tag));
        assert_eq!(
            convert_argument(&argument, raw).unwrap().tag(),
            expected_tag
        );
    }

    let integer = IntRange::new()
        .range(-10, 20)
        .min_open(true)
        .max_open(true)
        .clamp(true);
    assert_eq!(
        integer.structured_descriptor().unwrap().kind(),
        &ParameterTypeKind::IntRange {
            min: Some(-10),
            max: Some(20),
            min_open: true,
            max_open: true,
            clamp: true,
        }
    );
    let integer_argument = Argument::new("bounded-int").type_(integer).build();
    let integer_value = convert_argument(&integer_argument, "-100").unwrap();
    assert_eq!(integer_value, ClickValue::I64(-9));
    assert_eq!(
        integer_argument
            .type_converter()
            .descriptor()
            .unwrap()
            .value_tag(),
        Some(integer_value.tag())
    );

    let float = FloatRange::new().range(-0.0, 2.5).clamp(true);
    assert_eq!(
        float.structured_descriptor().unwrap().kind(),
        &ParameterTypeKind::FloatRange {
            min: Some((-0.0).into()),
            max: Some(2.5.into()),
            min_open: false,
            max_open: false,
            clamp: true,
        }
    );
    let float_argument = Argument::new("bounded-float").type_(float).build();
    let float_value = convert_argument(&float_argument, "9.0").unwrap();
    assert_eq!(float_value, ClickValue::f64(2.5));
    assert_eq!(
        float_argument
            .type_converter()
            .descriptor()
            .unwrap()
            .value_tag(),
        Some(float_value.tag())
    );

    let datetime = DateTimeType::with_formats(["%Y/%m/%d", "%Y-%m-%d"]);
    assert_eq!(
        datetime.structured_descriptor().unwrap().kind(),
        &ParameterTypeKind::DateTime {
            formats: vec!["%Y/%m/%d".into(), "%Y-%m-%d".into()]
        }
    );
    let datetime_argument = Argument::new("datetime").type_(datetime).build();
    let datetime_value = convert_argument(&datetime_argument, "2024/01/15").unwrap();
    assert_eq!(datetime_value.tag(), ClickValueTag::DateTime);

    let choice = Choice::new(["Alpha", "beta"]).case_sensitive(false);
    let choice_argument = Argument::new("choice").type_(choice).build();
    let choice_descriptor = choice_argument.type_converter().descriptor().unwrap();
    assert_eq!(
        choice_descriptor.kind(),
        &ParameterTypeKind::Choice {
            choices: vec!["Alpha".into(), "beta".into()],
            case_sensitive: false,
        }
    );
    assert_eq!(
        convert_argument(&choice_argument, "ALPHA").unwrap(),
        ClickValue::String("Alpha".into())
    );

    let path = PathType::new().allow_dash(true);
    assert_eq!(
        path.structured_descriptor().unwrap().kind(),
        &ParameterTypeKind::Path {
            exists: false,
            file_okay: true,
            dir_okay: true,
            readable: true,
            writable: false,
            executable: false,
            resolve_path: false,
            allow_dash: true,
        }
    );
    let path_argument = Argument::new("path").type_(path).build();
    assert_eq!(
        convert_argument(&path_argument, "-").unwrap(),
        ClickValue::String("-".into())
    );

    let tuple = Argument::new("tuple")
        .type_(TupleType::new(["string", "int", "bool"]).unwrap())
        .build();
    let tuple_descriptor = tuple.type_converter().descriptor().unwrap();
    let ParameterTypeKind::Tuple { elements } = tuple_descriptor.kind() else {
        panic!("expected tuple descriptor");
    };
    assert_eq!(tuple_descriptor.arity(), Some(3));
    assert_eq!(elements.len(), 3);
    assert_eq!(
        elements
            .iter()
            .map(ParameterTypeDescriptor::value_tag)
            .collect::<Vec<_>>(),
        vec![
            Some(ClickValueTag::String),
            Some(ClickValueTag::I64),
            Some(ClickValueTag::Bool),
        ]
    );
    let value = convert_values(
        tuple.type_converter(),
        &["name".into(), "7".into(), "true".into()],
    )
    .unwrap();
    assert_eq!(value.tag(), ClickValueTag::Tuple);
}

#[test]
fn descriptor_validation_is_finite_strict_and_order_preserving() {
    let limits = ParameterTypeLimits {
        max_depth: 1,
        max_descriptors: 3,
        max_collection_items: 3,
        max_string_bytes: 5,
        max_total_string_bytes: 9,
    };
    let choices = ParameterTypeDescriptor::try_new_with_limits(
        ParameterTypeKind::Choice {
            choices: vec!["beta".into(), "alpha".into()],
            case_sensitive: true,
        },
        limits,
    )
    .unwrap();
    let ParameterTypeKind::Choice {
        choices: preserved, ..
    } = choices.kind()
    else {
        panic!("expected choice descriptor");
    };
    assert_eq!(preserved, &["beta", "alpha"]);

    let too_long = ParameterTypeDescriptor::try_new_with_limits(
        ParameterTypeKind::Choice {
            choices: vec!["lengthy".into()],
            case_sensitive: true,
        },
        limits,
    )
    .unwrap_err();
    assert_eq!(
        too_long,
        ParameterTypeDescriptorError::LimitExceeded {
            limit: ParameterTypeLimit::StringBytes,
            actual: 7,
            maximum: 5,
        }
    );

    assert_eq!(
        Choice::new(["same", "SAME"])
            .case_sensitive(false)
            .structured_descriptor()
            .unwrap_err(),
        ParameterTypeDescriptorError::DuplicateString {
            field: click::types::ParameterTypeStringField::Choice,
            value: "SAME".into(),
        }
    );
    assert_eq!(
        DateTimeType::with_formats(Vec::<String>::new())
            .structured_descriptor()
            .unwrap_err(),
        ParameterTypeDescriptorError::EmptyCollection {
            collection: ParameterTypeCollection::DateTime,
        }
    );
    assert_eq!(
        DateTimeType::with_formats(["%Q"])
            .structured_descriptor()
            .unwrap_err(),
        ParameterTypeDescriptorError::InvalidDateTimeFormat { value: "%Q".into() }
    );
    assert_eq!(
        IntRange::new()
            .min(i64::MAX)
            .min_open(true)
            .structured_descriptor()
            .unwrap_err(),
        ParameterTypeDescriptorError::InvalidIntRange
    );
    assert_eq!(
        FloatRange::new()
            .min(f64::NAN)
            .structured_descriptor()
            .unwrap_err(),
        ParameterTypeDescriptorError::NonFiniteFloatRangeBound
    );

    let leaf = ParameterTypeDescriptor::try_new(ParameterTypeKind::String).unwrap();
    let inner = ParameterTypeDescriptor::try_new(ParameterTypeKind::Tuple {
        elements: vec![leaf],
    })
    .unwrap();
    assert_eq!(
        ParameterTypeDescriptor::try_new_with_limits(
            ParameterTypeKind::Tuple {
                elements: vec![inner],
            },
            limits,
        )
        .unwrap_err(),
        ParameterTypeDescriptorError::LimitExceeded {
            limit: ParameterTypeLimit::Depth,
            actual: 2,
            maximum: 1,
        }
    );
}

#[test]
fn resource_and_custom_converters_are_explicitly_unsupported() {
    let file_descriptor = FileType::new().structured_descriptor().unwrap();
    assert_eq!(
        file_descriptor.kind(),
        &ParameterTypeKind::Unsupported {
            name: "FILENAME".into(),
            reason: UnsupportedParameterType::FileResource,
        }
    );
    assert_eq!(file_descriptor.tag(), ParameterTypeTag::ExcludedResource);

    let custom = Argument::new("custom").custom_type(CustomType).build();
    let custom_descriptor = custom.type_converter().descriptor().unwrap();
    assert_eq!(
        custom_descriptor.kind(),
        &ParameterTypeKind::Unsupported {
            name: "CUSTOM".into(),
            reason: UnsupportedParameterType::CustomConverter,
        }
    );
    assert_eq!(custom_descriptor.tag(), ParameterTypeTag::Custom);
}

#[test]
fn descriptor_and_completion_error_wire_codes_are_frozen() {
    let type_tags = [
        ParameterTypeTag::String,
        ParameterTypeTag::Unprocessed,
        ParameterTypeTag::Int,
        ParameterTypeTag::Float,
        ParameterTypeTag::Bool,
        ParameterTypeTag::Uuid,
        ParameterTypeTag::IntRange,
        ParameterTypeTag::FloatRange,
        ParameterTypeTag::DateTime,
        ParameterTypeTag::Choice,
        ParameterTypeTag::Path,
        ParameterTypeTag::Tuple,
        ParameterTypeTag::Custom,
        ParameterTypeTag::ExcludedResource,
    ];
    assert_eq!(
        type_tags.map(|tag| tag as u16),
        [1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14]
    );

    let provider_errors = [
        CompletionProviderError::FilesystemUnavailable,
        CompletionProviderError::FilesystemDenied {
            stable_code: 7,
            message: "denied".into(),
        },
        CompletionProviderError::FilesystemIoError {
            stable_code: 8,
            message: "io".into(),
        },
        CompletionProviderError::LimitExceeded {
            actual: 2,
            maximum: 1,
        },
        CompletionProviderError::MalformedItem {
            message: "bad".into(),
        },
        CompletionProviderError::ProviderFailure {
            stable_code: 9,
            message: "failed".into(),
        },
    ];
    assert_eq!(
        provider_errors.map(|error| error.code() as u16),
        [
            CompletionProviderErrorCode::FilesystemUnavailable as u16,
            CompletionProviderErrorCode::FilesystemDenied as u16,
            CompletionProviderErrorCode::FilesystemIoError as u16,
            CompletionProviderErrorCode::LimitExceeded as u16,
            CompletionProviderErrorCode::MalformedItem as u16,
            CompletionProviderErrorCode::ProviderFailure as u16,
        ]
    );
}

#[test]
fn tuple_datetime_and_limits_reject_invalid_graph_state_before_projection() {
    assert!(matches!(
        TupleType::new(Vec::<String>::new()),
        Err(TupleTypeError::Empty)
    ));
    assert_eq!(
        TupleType::new(["string", "mystery"]).unwrap_err(),
        TupleTypeError::UnknownSpecifier {
            index: 1,
            value: "mystery".into(),
        }
    );

    for format in [
        "%Y-%m",
        "%Y-%m-%d %H",
        "%Y-%m-%d %f",
        "%Y-%m-%d %z",
        "%Y-%m-%d %Y",
        "%Y-%m-%d %a",
        "%Y-%m-%d%",
    ] {
        assert!(DateTimeType::with_formats([format])
            .structured_descriptor()
            .is_err());
    }
    let too_many_formats = (0..65)
        .map(|index| format!("%Y-%m-%d literal-{index}"))
        .collect::<Vec<_>>();
    assert!(DateTimeType::with_formats(too_many_formats)
        .structured_descriptor()
        .is_err());

    let zero_limit = ParameterTypeLimits {
        max_depth: 0,
        ..ParameterTypeLimits::default()
    };
    assert!(STRING
        .structured_descriptor_with_limits(zero_limit)
        .is_err());
    let too_large_limit = ParameterTypeLimits {
        max_string_bytes: ParameterTypeLimits::HARD_MAX_STRING_BYTES + 1,
        ..ParameterTypeLimits::default()
    };
    assert!(STRING
        .structured_descriptor_with_limits(too_large_limit)
        .is_err());

    let tiny = ParameterTypeLimits {
        max_string_bytes: 3,
        ..ParameterTypeLimits::default()
    };
    assert_eq!(
        Choice::new(["four"])
            .structured_descriptor_with_limits(tiny)
            .unwrap_err(),
        ParameterTypeDescriptorError::LimitExceeded {
            limit: ParameterTypeLimit::StringBytes,
            actual: 4,
            maximum: 3,
        }
    );

    let two_descriptor_limit = ParameterTypeLimits {
        max_descriptors: 2,
        ..ParameterTypeLimits::default()
    };
    assert_eq!(
        TupleType::new(["string", "int"])
            .unwrap()
            .structured_descriptor_with_limits(two_descriptor_limit)
            .unwrap_err(),
        ParameterTypeDescriptorError::LimitExceeded {
            limit: ParameterTypeLimit::Descriptors,
            actual: 3,
            maximum: 2,
        }
    );
}

#[test]
fn numeric_converters_use_fixed_ascii_edge_whitespace_and_ranges_reject_nan() {
    assert_eq!(INT.convert("\t 42\r\n").unwrap(), 42);
    assert!(INT.convert("\u{00a0}42\u{00a0}").is_err());
    assert!(BOOL.convert("\u{00a0}true\u{00a0}").is_err());
    assert!(UUID
        .convert("\u{00a0}550e8400-e29b-41d4-a716-446655440000")
        .is_err());
    assert!(FloatRange::new().convert("NaN").is_err());

    for spelling in ["inf", "INF", "Infinity", "+iNfInItY"] {
        assert_eq!(FLOAT.convert(spelling).unwrap(), f64::INFINITY);
    }
    for spelling in ["-inf", "-INFINITY"] {
        assert_eq!(FLOAT.convert(spelling).unwrap(), f64::NEG_INFINITY);
    }
    for spelling in ["nAn", "+NAN", "-nan"] {
        let converted = FLOAT.convert(spelling).unwrap();
        assert!(converted.is_nan());
        assert_eq!(ClickValue::f64(converted), ClickValue::f64(f64::NAN));
    }
    for spelling in ["infinite", "1e", ".", "1_000"] {
        assert!(FLOAT.convert(spelling).is_err(), "accepted {spelling:?}");
    }
    assert_eq!(FLOAT.convert("-.5e+2").unwrap(), -50.0);

    let tuple = TupleType::new(["int", "float"]).unwrap();
    let converted = tuple.convert_many(&["\t42\r".into(), " +INFINITY\n".into()]);
    assert_eq!(
        converted.unwrap(),
        vec![
            click::TupleValue::Int(42),
            click::TupleValue::Float(f64::INFINITY),
        ]
    );
    assert!(tuple
        .convert_many(&["\u{00a0}42".into(), "1.0".into()])
        .is_err());

    let invalid_bounds = FloatRange {
        min: Some(f64::NAN),
        max: Some(10.0),
        min_open: false,
        max_open: false,
        clamp: false,
    };
    assert!(invalid_bounds.convert("5.0").is_err());
    let reversed_bounds = FloatRange::new().range(10.0, 1.0);
    assert!(reversed_bounds.convert("5.0").is_err());
}

#[test]
fn datetime_defaults_enforce_portable_fraction_and_offset_semantics() {
    let converter = DateTimeType::new();
    assert_eq!(
        converter.formats,
        [
            "%Y-%m-%d",
            "%Y-%m-%dT%H:%M:%S",
            "%Y-%m-%dT%H:%M:%S.%f",
            "%Y-%m-%dT%H:%M:%S%z",
            "%Y-%m-%dT%H:%M:%S.%f%z",
            "%Y-%m-%d %H:%M:%S",
            "%Y-%m-%d %H:%M:%S.%f",
            "%Y-%m-%d %H:%M:%S%z",
            "%Y-%m-%d %H:%M:%S.%f%z",
        ]
    );

    let fractional = converter
        .convert(" 2024-01-15T10:30:00.123456789Z\r\n")
        .unwrap();
    assert_eq!(fractional.to_string(), "2024-01-15 10:30:00.123456789");
    let normalized = converter.convert("2024-01-15T00:30:00+01:00").unwrap();
    assert_eq!(normalized.to_string(), "2024-01-14 23:30:00");

    assert!(converter
        .convert("2024-01-15T10:30:00.1234567890Z")
        .is_err());
    assert!(converter.convert("2024-1-15").is_err());
    assert!(converter.convert("2024-01-15T10:30:00z").is_err());
    assert!(converter.convert("\u{00a0}2024-01-15\u{00a0}").is_err());

    let date_suffix = "%Y-%m-%d";
    let escaped_percent_count =
        (ParameterTypeLimits::DEFAULT_MAX_STRING_BYTES as usize - date_suffix.len()) / 2;
    let format = format!("{}{}", "%%".repeat(escaped_percent_count), date_suffix);
    assert!(format.len() <= ParameterTypeLimits::DEFAULT_MAX_STRING_BYTES as usize);
    let large_converter = DateTimeType::with_formats([format]);
    large_converter.structured_descriptor().unwrap();
    let value = format!("{}2024-01-15", "%".repeat(escaped_percent_count));
    assert_eq!(
        large_converter.convert(&value).unwrap().to_string(),
        "2024-01-15 00:00:00"
    );
}
