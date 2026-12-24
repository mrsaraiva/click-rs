use std::path::Path;

struct LayoutAssertion {
    name: &'static str,
    size: usize,
    align: usize,
    fields: &'static [(&'static str, usize)],
}

const ABI_LAYOUT_ASSERTIONS: &[LayoutAssertion] = &[
    LayoutAssertion {
        name: "ClickResult",
        size: 4,
        align: 4,
        fields: &[],
    },
    LayoutAssertion {
        name: "ClickAbiVersion",
        size: 24,
        align: 8,
        fields: &[
            ("abi_major", 0),
            ("abi_minor", 4),
            ("snapshot_major", 8),
            ("snapshot_minor", 12),
            ("feature_flags", 16),
        ],
    },
    LayoutAssertion {
        name: "ClickAbiLayout",
        size: 312,
        align: 4,
        fields: &[],
    },
    LayoutAssertion {
        name: "ClickBytesView",
        size: 16,
        align: 8,
        fields: &[("data", 0), ("len", 8)],
    },
    LayoutAssertion {
        name: "ClickStr",
        size: 16,
        align: 8,
        fields: &[("data", 0), ("len", 8)],
    },
    LayoutAssertion {
        name: "ClickBuffer",
        size: 16,
        align: 8,
        fields: &[("data", 0), ("len", 8)],
    },
    LayoutAssertion {
        name: "ClickValueInput",
        size: 32,
        align: 8,
        fields: &[("tag", 0), ("reserved", 4), ("integer", 8), ("bytes", 16)],
    },
    LayoutAssertion {
        name: "ClickMapEntryInput",
        size: 40,
        align: 8,
        fields: &[("key", 0), ("value", 16), ("reserved", 24)],
    },
    LayoutAssertion {
        name: "ClickDateTimeValue",
        size: 16,
        align: 8,
        fields: &[("unix_seconds", 0), ("nanosecond", 8), ("reserved", 12)],
    },
    LayoutAssertion {
        name: "ClickOptionalStr",
        size: 24,
        align: 8,
        fields: &[("present", 0), ("reserved", 1), ("value", 8)],
    },
    LayoutAssertion {
        name: "ClickOptionalStrArray",
        size: 24,
        align: 8,
        fields: &[
            ("present", 0),
            ("reserved", 1),
            ("values", 8),
            ("values_len", 16),
        ],
    },
    LayoutAssertion {
        name: "ClickParameterTypeInput",
        size: 104,
        align: 8,
        fields: &[
            ("tag", 0),
            ("flags", 2),
            ("reserved0", 4),
            ("integer_min", 8),
            ("integer_max", 16),
            ("float_min_bits", 24),
            ("float_max_bits", 32),
            ("strings", 40),
            ("strings_len", 48),
            ("tuple_elements", 56),
            ("tuple_elements_len", 64),
            ("reserved", 72),
        ],
    },
    LayoutAssertion {
        name: "ClickOptionInput",
        size: 352,
        align: 8,
        fields: &[
            ("struct_size", 0),
            ("struct_version", 4),
            ("names", 8),
            ("names_len", 16),
            ("dest", 24),
            ("help", 48),
            ("default_value", 72),
            ("envvars", 96),
            ("prompt", 120),
            ("metavar", 144),
            ("flag_value", 168),
            ("type_", 192),
            ("action", 296),
            ("nargs_kind", 298),
            ("required", 300),
            ("multiple", 301),
            ("hidden", 302),
            ("eager", 303),
            ("show_default", 304),
            ("show_envvar", 305),
            ("confirmation_prompt", 306),
            ("hide_input", 307),
            ("reserved0", 308),
            ("nargs_count", 312),
            ("reserved", 320),
        ],
    },
    LayoutAssertion {
        name: "ClickArgumentInput",
        size: 304,
        align: 8,
        fields: &[
            ("struct_size", 0),
            ("struct_version", 4),
            ("name", 8),
            ("help", 24),
            ("default_value", 48),
            ("envvars", 72),
            ("metavar", 96),
            ("deprecated", 120),
            ("type_", 144),
            ("nargs_kind", 248),
            ("reserved0", 250),
            ("required", 252),
            ("multiple", 253),
            ("hidden", 254),
            ("eager", 255),
            ("expose_value", 256),
            ("reserved1", 257),
            ("nargs_count", 264),
            ("reserved", 272),
        ],
    },
    LayoutAssertion {
        name: "ClickEnvironmentInput",
        size: 32,
        align: 8,
        fields: &[("key", 0), ("value", 16)],
    },
    LayoutAssertion {
        name: "ClickInvocationInput",
        size: 88,
        align: 8,
        fields: &[
            ("program_name", 0),
            ("argv", 16),
            ("argv_len", 24),
            ("environment", 32),
            ("environment_len", 40),
            ("logical_cwd", 48),
            ("path_flavor", 64),
            ("reserved", 68),
            ("output_events", 72),
            ("output_bytes", 80),
        ],
    },
    LayoutAssertion {
        name: "ClickOutputEvent",
        size: 48,
        align: 8,
        fields: &[
            ("sequence", 0),
            ("stream", 8),
            ("origin", 12),
            ("flush_after", 16),
            ("reserved", 17),
            ("delivered_prefix_bytes", 24),
            ("bytes", 32),
        ],
    },
    LayoutAssertion {
        name: "ClickRenderInsertion",
        size: 24,
        align: 8,
        fields: &[
            ("slot_id", 0),
            ("event_sequence", 8),
            ("channel", 16),
            ("reserved", 18),
        ],
    },
    LayoutAssertion {
        name: "ClickSnapshotArtifactReceipt",
        size: 112,
        align: 8,
        fields: &[
            ("render_request_id", 0),
            ("required_operation_role", 8),
            ("snapshot_kind", 10),
            ("schema_major", 12),
            ("schema_minor", 14),
            ("feature_flags", 16),
            ("artifact_length", 24),
            ("artifact_sha256", 32),
            ("graph_fingerprint", 64),
            ("reserved", 96),
        ],
    },
    LayoutAssertion {
        name: "ClickRenderArtifact",
        size: 152,
        align: 8,
        fields: &[("bytes", 0), ("receipt", 16), ("insertion", 128)],
    },
    LayoutAssertion {
        name: "ClickRendererReceiptInput",
        size: 80,
        align: 8,
        fields: &[
            ("struct_size", 0),
            ("struct_version", 4),
            ("render_request_id", 8),
            ("operation_role", 16),
            ("reserved0", 18),
            ("input_artifact_sha256", 24),
            ("output_byte_length", 56),
            ("reserved", 64),
        ],
    },
    LayoutAssertion {
        name: "ClickRenderSlot",
        size: 40,
        align: 8,
        fields: &[
            ("present", 0),
            ("reserved0", 1),
            ("slot_id", 8),
            ("render_request_id", 16),
            ("event_sequence", 24),
            ("channel", 32),
            ("reserved", 34),
        ],
    },
    LayoutAssertion {
        name: "ClickRenderAbiLayout",
        size: 48,
        align: 4,
        fields: &[],
    },
    LayoutAssertion {
        name: "ClickCallbackContext",
        size: 32,
        align: 8,
        fields: &[
            ("adapter_id", 0),
            ("generation", 8),
            ("context_id", 16),
            ("reserved", 24),
        ],
    },
    LayoutAssertion {
        name: "ClickCommandCallbackDescriptor",
        size: 48,
        align: 8,
        fields: &[
            ("struct_size", 0),
            ("flags", 4),
            ("userdata", 8),
            ("invoke", 16),
            ("drop", 24),
            ("reserved", 32),
        ],
    },
    LayoutAssertion {
        name: "ClickCommandConfigInput",
        size: 128,
        align: 8,
        fields: &[
            ("present", 0),
            ("flags", 8),
            ("help", 16),
            ("epilog", 32),
            ("short_help", 48),
            ("options_metavar", 64),
            ("deprecated", 80),
            ("reserved", 96),
        ],
    },
    LayoutAssertion {
        name: "ClickGroupConfigInput",
        size: 128,
        align: 8,
        fields: &[
            ("present", 0),
            ("flags", 8),
            ("help", 16),
            ("epilog", 32),
            ("short_help", 48),
            ("deprecated", 64),
            ("subcommand_metavar", 80),
            ("reserved", 96),
        ],
    },
    LayoutAssertion {
        name: "ClickCommandRegistrationInput",
        size: 64,
        align: 8,
        fields: &[
            ("name", 0),
            ("aliases", 16),
            ("aliases_len", 24),
            ("reserved", 32),
        ],
    },
    LayoutAssertion {
        name: "ClickGraphAbiLayout",
        size: 112,
        align: 4,
        fields: &[],
    },
    LayoutAssertion {
        name: "ClickParameterAbiLayout",
        size: 300,
        align: 4,
        fields: &[],
    },
];

fn sequential_u32_fields(source: &str, name: &str) -> Vec<String> {
    let terminator = format!("}} {name};");
    let end = source
        .find(&terminator)
        .unwrap_or_else(|| panic!("generated header contains {name}"));
    let prefix = &source[..end];
    let start = prefix
        .rfind("typedef struct {")
        .unwrap_or_else(|| panic!("generated header contains {name} body"));
    prefix[start + "typedef struct {".len()..]
        .lines()
        .filter_map(|line| {
            line.trim()
                .strip_prefix("uint32_t ")
                .and_then(|field| field.strip_suffix(';'))
                .map(str::to_owned)
        })
        .collect()
}

fn append_compile_time_layout_assertions(generated: &mut Vec<u8>) {
    use std::fmt::Write;

    let mut source = String::from_utf8(std::mem::take(generated)).expect("cbindgen UTF-8 header");
    let guard = "#endif  /* CLICK_H */";
    let insertion = source
        .rfind(guard)
        .expect("cbindgen include guard terminator");
    let sequential_layouts = [
        "ClickAbiLayout",
        "ClickGraphAbiLayout",
        "ClickParameterAbiLayout",
    ]
    .map(|name| {
        let fields = sequential_u32_fields(&source, name);
        (name, fields)
    });
    let assertions = String::from(
        "#include <stddef.h>\n\n#if defined(__cplusplus)\n\
#define CLICK_FFI_STATIC_ASSERT(condition, message) static_assert(condition, message)\n\
#define CLICK_FFI_ALIGNOF(type) alignof(type)\n\
#else\n\
#define CLICK_FFI_STATIC_ASSERT(condition, message) _Static_assert(condition, message)\n\
#define CLICK_FFI_ALIGNOF(type) _Alignof(type)\n\
#endif\n\
#define CLICK_FFI_ASSERT_TYPE(type, expected_size, expected_align) \\\n+  CLICK_FFI_STATIC_ASSERT(sizeof(type) == (expected_size), \"unexpected size for \" #type); \\\n+  CLICK_FFI_STATIC_ASSERT(CLICK_FFI_ALIGNOF(type) == (expected_align), \"unexpected alignment for \" #type)\n\
#define CLICK_FFI_ASSERT_FIELD(type, field, expected_offset) \\\n+  CLICK_FFI_STATIC_ASSERT(offsetof(type, field) == (expected_offset), \"unexpected offset for \" #type \".\" #field)\n\n",
    );
    let mut assertions = assertions.replace("\n+", "\n");
    for layout in ABI_LAYOUT_ASSERTIONS {
        writeln!(
            assertions,
            "CLICK_FFI_ASSERT_TYPE({}, {}, {});",
            layout.name, layout.size, layout.align
        )
        .expect("write layout assertion");
        for (field, offset) in layout.fields {
            writeln!(
                assertions,
                "CLICK_FFI_ASSERT_FIELD({}, {}, {});",
                layout.name, field, offset
            )
            .expect("write field assertion");
        }
    }
    for (name, fields) in sequential_layouts {
        for (index, field) in fields.iter().enumerate() {
            writeln!(
                assertions,
                "CLICK_FFI_ASSERT_FIELD({}, {}, {});",
                name,
                field,
                index * std::mem::size_of::<u32>()
            )
            .expect("write sequential layout field assertion");
        }
    }
    assertions.push_str(
        "\n#undef CLICK_FFI_ASSERT_FIELD\n\
#undef CLICK_FFI_ASSERT_TYPE\n\
#undef CLICK_FFI_ALIGNOF\n\
#undef CLICK_FFI_STATIC_ASSERT\n\n",
    );
    source.insert_str(insertion, &assertions);
    *generated = source.into_bytes();
}

pub fn generate(crate_dir: &Path) -> Vec<u8> {
    let config =
        cbindgen::Config::from_file(crate_dir.join("cbindgen.toml")).expect("read cbindgen.toml");
    let bindings = cbindgen::Builder::new()
        .with_crate(crate_dir)
        .with_config(config)
        .generate()
        .expect("generate Click C header");
    let mut generated = Vec::new();
    bindings.write(&mut generated);
    append_compile_time_layout_assertions(&mut generated);
    generated
}

pub fn ensure_matches(canonical: &[u8], generated: &[u8]) -> Result<(), &'static str> {
    let normalize =
        |bytes: &[u8]| -> Vec<u8> { bytes.iter().copied().filter(|&b| b != b'\r').collect() };
    if normalize(canonical) == normalize(generated) {
        Ok(())
    } else {
        Err("ffi/include/click.h has drifted from the Rust ABI")
    }
}
