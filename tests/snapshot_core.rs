use std::sync::Arc;

use click::snapshot::{
    CommandKind, CommandNodeSnapshot, CommandSnapshot, ContextSnapshot, ErrorSnapshot,
    ErrorSuppressedOutcome, NamedValueSnapshot, ParameterKind, ParameterSnapshot,
    RegistrationSnapshot, RenderChannel, RenderNodeIdentity, RenderOperationRole,
    RenderRegistrationIdentity, SnapshotArtifact, SnapshotDocument, SnapshotErrorCode,
    SnapshotKind, SnapshotLimits, SuggestionCommandSpan,
};

fn set_field_count(bytes: &mut [u8], field_id: u16, wire: u8, count: u32) {
    let mut prefix = Vec::with_capacity(8);
    prefix.extend_from_slice(&field_id.to_le_bytes());
    prefix.push(wire);
    prefix.push(0);
    prefix.extend_from_slice(&1u32.to_le_bytes());
    let matches = bytes
        .windows(prefix.len())
        .enumerate()
        .filter_map(|(offset, window)| (window == prefix).then_some(offset))
        .collect::<Vec<_>>();
    assert_eq!(matches.len(), 1, "field header must be unique in fixture");
    let count_offset = matches[0] + 4;
    bytes[count_offset..count_offset + 4].copy_from_slice(&count.to_le_bytes());
}
use click::{
    invoke_structured, Argument, ClickDateTime, ClickError, ClickErrorKind, ClickOption,
    ClickValue, Command, Group, IntRange, InvocationOutcome, InvocationRequest,
};

fn command_node(id: u64, kind: CommandKind, name: &str, help: Option<&str>) -> CommandNodeSnapshot {
    let is_container = kind != CommandKind::Command;
    CommandNodeSnapshot {
        id,
        kind,
        name: Some(name.to_owned()),
        help: help.map(str::to_owned),
        epilog: None,
        short_help: None,
        options_metavar: "[OPTIONS]".to_owned(),
        add_help_option: true,
        no_args_is_help: false,
        hidden: false,
        deprecated_reason: None,
        allow_extra_args: false,
        allow_interspersed_args: true,
        ignore_unknown_options: false,
        has_command_callback: false,
        chain: is_container.then_some(false),
        invoke_without_command: is_container.then_some(false),
        subcommand_required: is_container.then_some(true),
        subcommand_metavar: is_container.then(|| "COMMAND [ARGS]...".to_owned()),
        has_result_callback: is_container.then_some(false),
        collection_source_count: (kind == CommandKind::Collection).then_some(0),
    }
}

fn command_document() -> SnapshotDocument {
    SnapshotDocument::Command(CommandSnapshot {
        root_id: 1,
        nodes: vec![
            command_node(1, CommandKind::Group, "cli", Some("Root command")),
            command_node(2, CommandKind::Command, "greet", Some("Greet someone")),
        ],
        parameters: vec![
            ParameterSnapshot {
                id: 1,
                command_id: 2,
                kind: ParameterKind::Option,
                declaration_index: 0,
                name: "verbose".to_owned(),
                spellings: vec!["-v".to_owned(), "--verbose".to_owned()],
                help: Some("Show details".to_owned()),
                required: false,
                metavar: String::new(),
                type_label: "boolean".to_owned(),
                hidden: false,
            },
            ParameterSnapshot {
                id: 2,
                command_id: 2,
                kind: ParameterKind::Argument,
                declaration_index: 1,
                name: "name".to_owned(),
                spellings: Vec::new(),
                help: Some("Person to greet".to_owned()),
                required: true,
                metavar: "NAME".to_owned(),
                type_label: "text".to_owned(),
                hidden: false,
            },
        ],
        registrations: vec![RegistrationSnapshot {
            id: 1,
            parent_id: 1,
            target_id: 2,
            name: "greet".to_owned(),
            display_index: 0,
            is_canonical: true,
        }],
    })
}

#[test]
fn command_snapshot_is_deterministic_and_round_trips() {
    let document = command_document();
    let left = SnapshotArtifact::encode(&document, SnapshotLimits::default()).unwrap();
    let right = SnapshotArtifact::encode(&document, SnapshotLimits::default()).unwrap();

    assert_eq!(left.kind(), SnapshotKind::Command);
    assert_eq!(left.as_bytes(), right.as_bytes());
    assert_eq!(left.decode(SnapshotLimits::default()).unwrap(), document);
    assert_eq!(&left.as_bytes()[..8], b"CLKSNP\r\n");
    assert_eq!(
        u64::from_le_bytes(left.as_bytes()[24..32].try_into().unwrap()),
        left.as_bytes().len() as u64
    );
}

#[test]
fn owned_decode_validates_once_and_preserves_the_private_copy() {
    let document = command_document();
    let bytes = SnapshotArtifact::encode(&document, SnapshotLimits::default())
        .unwrap()
        .into_bytes();
    let (artifact, decoded) =
        SnapshotArtifact::decode_owned(bytes.clone(), SnapshotLimits::default()).unwrap();
    assert_eq!(artifact.as_bytes(), bytes);
    assert_eq!(decoded, document);
    assert_eq!(SnapshotErrorCode::InvalidLimits as u32, 1);
    assert_eq!(SnapshotErrorCode::InvalidProjection as u32, 16);
}

#[test]
fn live_command_projection_reuses_stable_graph_ids_and_owns_its_bytes() {
    let command = Group::new("cli")
        .help("Root command")
        .command(
            Command::new("greet")
                .help("Greet someone")
                .option(
                    ClickOption::new(&["-v", "--verbose"])
                        .help("Show details")
                        .bool_flag()
                        .build(),
                )
                .argument(Argument::new("name").help("Person to greet").build())
                .callback(|_| Ok(ClickValue::String("done".to_owned())))
                .build(),
        )
        .build();

    let projected = CommandSnapshot::from_command(&command).unwrap();
    assert_eq!(projected.root_id, 1);
    assert_eq!(
        projected
            .nodes
            .iter()
            .map(|node| node.id)
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(projected.registrations[0].id, 1);
    assert_eq!(projected.registrations[0].parent_id, 1);
    assert_eq!(projected.registrations[0].target_id, 2);
    assert_eq!(projected.parameters.len(), 2);
    assert_eq!(projected.parameters[0].id, 1);
    assert_eq!(projected.parameters[0].command_id, 2);
    assert_eq!(projected.parameters[0].kind, ParameterKind::Option);
    assert_eq!(projected.parameters[0].declaration_index, 0);
    assert_eq!(projected.parameters[0].name, "verbose");
    assert_eq!(projected.parameters[0].spellings, ["-v", "--verbose"]);
    assert_eq!(
        projected.parameters[0].help.as_deref(),
        Some("Show details")
    );
    assert!(!projected.parameters[0].required);
    assert_eq!(projected.parameters[0].metavar, "");
    assert_eq!(projected.parameters[0].type_label, "boolean");
    assert!(!projected.parameters[0].hidden);
    assert_eq!(projected.parameters[1].kind, ParameterKind::Argument);
    assert_eq!(projected.parameters[1].declaration_index, 1);
    assert_eq!(projected.parameters[1].spellings, Vec::<String>::new());
    assert_eq!(projected.parameters[1].metavar, "NAME");
    assert_eq!(projected.parameters[1].type_label, "TEXT");
    assert!(!projected.parameters[1].hidden);

    let artifact = SnapshotArtifact::from_command(&command, SnapshotLimits::default()).unwrap();
    drop(command);
    assert_eq!(
        artifact.decode(SnapshotLimits::default()).unwrap(),
        SnapshotDocument::Command(projected)
    );
}

#[test]
fn command_snapshot_allows_distinct_options_with_a_shared_destination() {
    let command = Command::new("cli")
        .option(ClickOption::new(&["--shout"]).dest("output").build())
        .option(ClickOption::new(&["--uppercase"]).dest("output").build())
        .build();
    let artifact = SnapshotArtifact::from_command(&command, SnapshotLimits::default()).unwrap();
    let decoded = artifact.decode(SnapshotLimits::default()).unwrap();
    let SnapshotDocument::Command(snapshot) = decoded else {
        panic!("expected command snapshot")
    };
    assert_eq!(snapshot.parameters.len(), 2);
    assert_eq!(snapshot.parameters[0].name, "output");
    assert_eq!(snapshot.parameters[1].name, "output");
    assert_ne!(snapshot.parameters[0].id, snapshot.parameters[1].id);
}

#[test]
fn hidden_option_and_argument_state_survives_live_projection_and_round_trip() {
    let command = Command::new("hidden")
        .option(
            ClickOption::new(&["--secret"])
                .help("Hidden option")
                .hidden()
                .build(),
        )
        .argument(
            Argument::new("internal")
                .help("Hidden argument")
                .hidden(true)
                .build(),
        )
        .callback(|_| Ok(ClickValue::Null))
        .build();

    let projected = CommandSnapshot::from_command(&command).unwrap();
    assert_eq!(projected.parameters.len(), 2);
    assert_eq!(projected.parameters[0].kind, ParameterKind::Option);
    assert_eq!(projected.parameters[0].name, "secret");
    assert!(projected.parameters[0].hidden);
    assert_eq!(projected.parameters[1].kind, ParameterKind::Argument);
    assert_eq!(projected.parameters[1].name, "internal");
    assert!(projected.parameters[1].hidden);

    let artifact = SnapshotArtifact::from_command(&command, SnapshotLimits::default()).unwrap();
    assert_eq!(
        artifact.decode(SnapshotLimits::default()).unwrap(),
        SnapshotDocument::Command(projected)
    );
}

#[test]
fn live_option_labels_are_deterministic_presentation_not_converter_handles() {
    let command = Command::new("labels")
        .option(ClickOption::new(&["--bool"]).bool_flag().build())
        .option(ClickOption::new(&["--count"]).count().build())
        .option(ClickOption::new(&["--mode"]).flag("active").build())
        .option(ClickOption::new(&["--name"]).build())
        .callback(|_| Ok(ClickValue::Null))
        .build();

    let snapshot = CommandSnapshot::from_command(&command).unwrap();
    assert_eq!(
        snapshot
            .parameters
            .iter()
            .map(|parameter| (
                parameter.declaration_index,
                parameter.metavar.as_str(),
                parameter.type_label.as_str(),
            ))
            .collect::<Vec<_>>(),
        vec![
            (0, "", "boolean"),
            (1, "", "integer"),
            (2, "", "flag"),
            (3, "TEXT", "TEXT"),
        ]
    );
}

#[test]
fn shared_command_aliases_retain_one_node_and_parameter_identity() {
    let shared = Arc::new(
        Command::new("canonical")
            .option(ClickOption::new(&["--name"]).build())
            .callback(|_| Ok(ClickValue::Null))
            .build(),
    );
    let command = Group::new("cli")
        .command_shared_with_name("first", shared.clone())
        .command_shared_with_name("second", shared)
        .build();

    let snapshot = CommandSnapshot::from_command(&command).unwrap();
    assert_eq!(snapshot.nodes.len(), 2);
    assert_eq!(snapshot.nodes[1].id, 2);
    assert_eq!(snapshot.nodes[1].name.as_deref(), Some("canonical"));
    assert_eq!(snapshot.parameters.len(), 1);
    assert_eq!(snapshot.parameters[0].id, 1);
    assert_eq!(snapshot.parameters[0].command_id, 2);
    assert_eq!(snapshot.parameters[0].declaration_index, 0);
    assert_eq!(snapshot.registrations.len(), 2);
    assert_eq!(
        snapshot
            .registrations
            .iter()
            .map(|edge| (edge.id, edge.parent_id, edge.target_id, edge.name.as_str()))
            .collect::<Vec<_>>(),
        vec![(1, 1, 2, "first"), (2, 1, 2, "second")]
    );
}

#[test]
fn live_invocation_help_and_error_project_to_owned_artifacts() {
    let help_command = Command::new("cli")
        .help("Live help")
        .callback(|_| {
            Err(ClickError::HelpRequested {
                help: "CUSTOM CALLBACK HELP\nλ\0".to_owned(),
            })
        })
        .build();
    let mut help_result =
        invoke_structured(&help_command, InvocationRequest::new("cli", Vec::new()));
    assert!(matches!(
        help_result.outcome(),
        InvocationOutcome::HelpRequested { .. }
    ));
    let help_artifact = SnapshotArtifact::from_invocation(
        &help_command,
        &mut help_result,
        SnapshotLimits::default(),
    )
    .unwrap()
    .expect("help outcome must publish a command snapshot")
    .artifact;
    assert_eq!(help_artifact.kind(), SnapshotKind::HelpBundle);

    let exact_string_limit = SnapshotLimits {
        max_string_bytes: "Usage: cli [OPTIONS]".len(),
        ..SnapshotLimits::default()
    };
    let help_document = help_artifact.decode(SnapshotLimits::default()).unwrap();
    SnapshotArtifact::encode(&help_document, exact_string_limit)
        .expect("exact help byte limit must pass");
    let below_string_limit = SnapshotLimits {
        max_string_bytes: exact_string_limit.max_string_bytes - 1,
        ..SnapshotLimits::default()
    };
    assert_eq!(
        SnapshotArtifact::encode(&help_document, below_string_limit)
            .unwrap_err()
            .code(),
        SnapshotErrorCode::LimitExceeded
    );

    let mut malformed_help = help_artifact.as_bytes().to_vec();
    let help_bytes = b"Live help";
    let help_offset = malformed_help
        .windows(help_bytes.len())
        .position(|window| window == help_bytes)
        .expect("exact help payload must be present");
    malformed_help[help_offset + help_bytes.len() - 1] = 0xff;
    assert_eq!(
        SnapshotArtifact::from_bytes(malformed_help, SnapshotLimits::default())
            .unwrap_err()
            .code(),
        SnapshotErrorCode::InvalidUtf8
    );
    drop(help_result);
    drop(help_command);
    match help_artifact.decode(SnapshotLimits::default()).unwrap() {
        SnapshotDocument::HelpBundle(help) => {
            assert_eq!(help.command.help.as_deref(), Some("Live help"));
            assert_eq!(help.target_node_id, 1);
            assert_eq!(help.render_request_id, 1);
            assert_eq!(help.graph_index.nodes[0].id, 1);
        }
        other => panic!("unexpected live help projection: {other:?}"),
    }

    let error_command = Command::new("cli")
        .callback(|_| Err(ClickError::usage("live failure")))
        .build();
    let mut error_result =
        invoke_structured(&error_command, InvocationRequest::new("cli", Vec::new()));
    let error_artifact = SnapshotArtifact::from_invocation(
        &error_command,
        &mut error_result,
        SnapshotLimits::default(),
    )
    .unwrap()
    .expect("error outcome must publish an error snapshot")
    .artifact;
    drop(error_result);
    drop(error_command);
    match error_artifact.decode(SnapshotLimits::default()).unwrap() {
        SnapshotDocument::ErrorBundle(error) => {
            assert_eq!(error.error.kind, ClickErrorKind::UsageError as u32);
            assert_eq!(error.error.exit_code, 2);
            assert_eq!(error.error.display_text, "Error");
            assert!(error.error.semantic_message.is_none());
        }
        other => panic!("unexpected live error projection: {other:?}"),
    }
}

#[test]
fn invocation_bundle_receipt_binds_hash_role_fingerprint_and_exact_slot() {
    let command = Command::new("cli")
        .help("Bundle help")
        .callback(|_| Ok(ClickValue::Null))
        .build();
    let mut result = invoke_structured(
        &command,
        InvocationRequest::new("cli", vec!["--help".to_owned()]),
    );
    let context = result.render_context_view();
    let published =
        SnapshotArtifact::from_invocation(&command, &mut result, SnapshotLimits::default())
            .unwrap()
            .expect("help produces one bundle");
    assert_eq!(published.receipt.render_request_id, 1);
    assert_eq!(published.receipt.snapshot_kind, SnapshotKind::HelpBundle);
    assert_eq!(
        published.receipt.required_operation_role,
        RenderOperationRole::CommandHelp
    );
    assert_eq!(
        published.receipt.artifact_length,
        published.artifact.as_bytes().len() as u64
    );
    assert_ne!(published.receipt.artifact_sha256, [0; 32]);
    assert_ne!(published.receipt.graph_fingerprint, [0; 32]);
    assert_eq!(published.insertion.slot_id, 1);
    assert_eq!(
        published.insertion.event_sequence,
        result.events().len() as u64
    );
    assert_eq!(published.insertion.channel, RenderChannel::Stdout);
    match published
        .artifact
        .decode(SnapshotLimits::default())
        .unwrap()
    {
        SnapshotDocument::HelpBundle(bundle) => {
            assert_eq!(bundle.context, context);
            assert_eq!(
                bundle.graph_fingerprint,
                published.receipt.graph_fingerprint
            );
            assert_eq!(
                bundle.render_request_id,
                published.receipt.render_request_id
            );
            assert_eq!(
                bundle.operation_role,
                published.receipt.required_operation_role
            );
        }
        other => panic!("unexpected bundle: {other:?}"),
    }
}

#[test]
fn help_bundle_projects_live_parameter_presentation_without_values() {
    let command = Command::new("cli")
        .option(
            ClickOption::new(&["--count", "-c"])
                .help("Count")
                .default("2")
                .show_default()
                .envvar("COUNT")
                .show_envvar()
                .type_(IntRange::new().range(1, 3))
                .build(),
        )
        .option(
            ClickOption::new(&["--secret"])
                .default("do-not-copy")
                .show_default()
                .prompt("Secret")
                .hide_input(true)
                .build(),
        )
        .build();
    let mut result = invoke_structured(
        &command,
        InvocationRequest::new("cli", vec!["--help".to_owned()]),
    );
    let artifact =
        SnapshotArtifact::from_invocation(&command, &mut result, SnapshotLimits::default())
            .unwrap()
            .unwrap()
            .artifact;
    let SnapshotDocument::HelpBundle(bundle) = artifact.decode(SnapshotLimits::default()).unwrap()
    else {
        panic!("expected help bundle")
    };
    let count = &bundle.command.effective_parameters[0];
    assert_eq!(count.environment_names, ["COUNT"]);
    assert!(count.effective_show_environment);
    assert_eq!(count.default_display_text.as_deref(), Some("2"));
    assert_eq!(
        count.range_display.as_ref().unwrap().canonical_fragment,
        "1<=x<=3"
    );
    let secret = &bundle.command.effective_parameters[1];
    assert_eq!(secret.prompt_text.as_deref(), Some("Secret"));
    assert_eq!(secret.hide_input, Some(true));
    assert_eq!(secret.default_display_text.as_deref(), Some("[redacted]"));
    assert!(!artifact
        .as_bytes()
        .windows(b"do-not-copy".len())
        .any(|window| window == b"do-not-copy"));
}

#[test]
fn help_bundle_rejects_truncation_roles_fingerprints_and_malformed_graph_index() {
    let child = Command::new("child")
        .callback(|_| Ok(ClickValue::Null))
        .build();
    let command = Group::new("cli").command(child).build();
    let mut result = invoke_structured(
        &command,
        InvocationRequest::new("cli", vec!["--help".to_owned()]),
    );
    let artifact =
        SnapshotArtifact::from_invocation(&command, &mut result, SnapshotLimits::default())
            .unwrap()
            .unwrap()
            .artifact;
    for end in 0..artifact.as_bytes().len() {
        assert!(
            SnapshotArtifact::from_bytes(
                artifact.as_bytes()[..end].to_vec(),
                SnapshotLimits::default(),
            )
            .is_err(),
            "truncation at {end} was accepted"
        );
    }
    let bundle = match artifact.decode(SnapshotLimits::default()).unwrap() {
        SnapshotDocument::HelpBundle(value) => value,
        other => panic!("unexpected bundle: {other:?}"),
    };
    let mut malformed = bundle.clone();
    malformed.render_request_id = 0;
    assert_eq!(
        SnapshotArtifact::encode(
            &SnapshotDocument::HelpBundle(malformed.clone()),
            SnapshotLimits::default()
        )
        .unwrap_err()
        .code(),
        SnapshotErrorCode::InvalidProjection
    );
    let mut malformed = bundle.clone();
    malformed.operation_role = RenderOperationRole::StructuredError;
    assert_eq!(
        SnapshotArtifact::encode(
            &SnapshotDocument::HelpBundle(malformed.clone()),
            SnapshotLimits::default()
        )
        .unwrap_err()
        .code(),
        SnapshotErrorCode::InvalidProjection
    );
    let mut malformed = bundle.clone();
    malformed.graph_fingerprint = [0; 32];
    assert_eq!(
        SnapshotArtifact::encode(
            &SnapshotDocument::HelpBundle(malformed),
            SnapshotLimits::default()
        )
        .unwrap_err()
        .code(),
        SnapshotErrorCode::InvalidIdentity
    );
    let mut malformed = bundle.clone();
    malformed
        .graph_index
        .nodes
        .push(malformed.graph_index.nodes[0].clone());
    assert_eq!(
        SnapshotArtifact::encode(
            &SnapshotDocument::HelpBundle(malformed),
            SnapshotLimits::default()
        )
        .unwrap_err()
        .code(),
        SnapshotErrorCode::InvalidIdentity
    );
    let mut malformed = bundle.clone();
    malformed.graph_index.registrations[0].target_node_id = 999;
    assert_eq!(
        SnapshotArtifact::encode(
            &SnapshotDocument::HelpBundle(malformed),
            SnapshotLimits::default()
        )
        .unwrap_err()
        .code(),
        SnapshotErrorCode::InvalidGraph
    );
    let mut malformed = bundle;
    malformed.graph_index.registrations[0].target_node_id = 1;
    assert_eq!(
        SnapshotArtifact::encode(
            &SnapshotDocument::HelpBundle(malformed.clone()),
            SnapshotLimits::default()
        )
        .unwrap_err()
        .code(),
        SnapshotErrorCode::InvalidGraph
    );

    let mut attached_cycle = malformed;
    attached_cycle.graph_index.nodes = vec![
        RenderNodeIdentity {
            id: 1,
            kind: CommandKind::Group,
        },
        RenderNodeIdentity {
            id: 2,
            kind: CommandKind::Group,
        },
        RenderNodeIdentity {
            id: 3,
            kind: CommandKind::Group,
        },
    ];
    attached_cycle.graph_index.registrations = vec![
        RenderRegistrationIdentity {
            id: 1,
            parent_node_id: 1,
            target_node_id: 2,
        },
        RenderRegistrationIdentity {
            id: 2,
            parent_node_id: 2,
            target_node_id: 3,
        },
        RenderRegistrationIdentity {
            id: 3,
            parent_node_id: 3,
            target_node_id: 2,
        },
    ];
    attached_cycle.graph_index.maximum_node_id = 3;
    attached_cycle.graph_index.maximum_registration_id = 3;
    assert_eq!(
        SnapshotArtifact::encode(
            &SnapshotDocument::HelpBundle(attached_cycle),
            SnapshotLimits::default()
        )
        .unwrap_err()
        .code(),
        SnapshotErrorCode::InvalidGraph
    );
}

#[test]
fn nested_help_snapshot_identifies_the_exact_target_command() {
    let command = Group::new("cli")
        .command(
            Command::new("greet")
                .help("Nested help")
                .callback(|_| Ok(ClickValue::Null))
                .build(),
        )
        .build();
    let mut result = invoke_structured(
        &command,
        InvocationRequest::new("cli", vec!["greet".to_owned(), "--help".to_owned()]),
    );
    let artifact =
        SnapshotArtifact::from_invocation(&command, &mut result, SnapshotLimits::default())
            .unwrap()
            .expect("nested help publishes a snapshot")
            .artifact;
    let mut unknown_target = match artifact.decode(SnapshotLimits::default()).unwrap() {
        SnapshotDocument::HelpBundle(value) => value,
        other => panic!("unexpected nested help projection: {other:?}"),
    };
    unknown_target.target_node_id = 99;
    assert_eq!(
        SnapshotArtifact::encode(
            &SnapshotDocument::HelpBundle(unknown_target),
            SnapshotLimits::default()
        )
        .unwrap_err()
        .code(),
        SnapshotErrorCode::InvalidProjection
    );
    match artifact.decode(SnapshotLimits::default()).unwrap() {
        SnapshotDocument::HelpBundle(help) => {
            assert_eq!(help.target_node_id, 2);
            assert_eq!(help.command.canonical_name.as_deref(), Some("greet"));
            assert!(help
                .command
                .help
                .as_deref()
                .unwrap()
                .contains("Nested help"));
        }
        other => panic!("unexpected nested help projection: {other:?}"),
    }
}

#[test]
fn completed_and_explicit_exit_invocations_publish_no_snapshot() {
    let completed = Command::new("ok")
        .callback(|_| Ok(ClickValue::String("done".to_owned())))
        .build();
    let mut completed_result =
        invoke_structured(&completed, InvocationRequest::new("ok", Vec::new()));
    assert!(SnapshotArtifact::from_invocation(
        &completed,
        &mut completed_result,
        SnapshotLimits::default(),
    )
    .unwrap()
    .is_none());

    let exiting = Command::new("exit")
        .callback(|_| Err(ClickError::exit(7)))
        .build();
    let mut exit_result = invoke_structured(&exiting, InvocationRequest::new("exit", Vec::new()));
    assert!(SnapshotArtifact::from_invocation(
        &exiting,
        &mut exit_result,
        SnapshotLimits::default(),
    )
    .unwrap()
    .is_none());
}

#[test]
fn context_snapshot_round_trips_ordered_click_values() {
    let document = SnapshotDocument::Context(ContextSnapshot {
        context_id: 7,
        command_id: Some(2),
        command_path: "cli greet".to_owned(),
        parameters: vec![
            NamedValueSnapshot {
                name: "name".to_owned(),
                value: ClickValue::String("Zoë\0".to_owned()),
            },
            NamedValueSnapshot {
                name: "count".to_owned(),
                value: ClickValue::I64(2),
            },
            NamedValueSnapshot {
                name: "meta".to_owned(),
                value: ClickValue::map(vec![
                    (
                        "when".to_owned(),
                        ClickValue::DateTime(ClickDateTime::new(1, 2).unwrap()),
                    ),
                    (
                        "items".to_owned(),
                        ClickValue::List(vec![ClickValue::Bool(true), ClickValue::Null]),
                    ),
                ])
                .unwrap(),
            },
        ],
        remaining_args: vec!["tail".to_owned(), "λ".to_owned()],
    });

    let artifact = SnapshotArtifact::encode(&document, SnapshotLimits::default()).unwrap();
    let copied =
        SnapshotArtifact::from_bytes(artifact.as_bytes().to_vec(), SnapshotLimits::default())
            .unwrap();
    assert_eq!(copied.kind(), SnapshotKind::Context);
    assert_eq!(copied.decode(SnapshotLimits::default()).unwrap(), document);
}

#[test]
fn error_snapshot_round_trips_without_a_live_context_handle() {
    let mut error = ErrorSnapshot::new(1003, 1, 2, "No such option: --wat");
    error.command_path = Some("cli greet".to_owned());
    let document = SnapshotDocument::Error(error);
    let artifact = SnapshotArtifact::encode(&document, SnapshotLimits::default()).unwrap();

    assert_eq!(artifact.kind(), SnapshotKind::Error);
    assert_eq!(
        artifact.decode(SnapshotLimits::default()).unwrap(),
        document
    );
}

#[test]
fn structured_error_preserves_ordered_secondaries_and_suppressed_exit() {
    let mut primary = ErrorSnapshot::new(1502, 6, 1, "cleanup failed");
    primary.suppressed_outcome = Some(ErrorSuppressedOutcome::ExplicitExit(7));
    primary.secondary = vec![
        ErrorSnapshot::new(1306, 4, 1, "first cleanup failure"),
        ErrorSnapshot::new(1400, 5, 1, "second cleanup failure"),
    ];
    let document = SnapshotDocument::Error(primary);
    let artifact = SnapshotArtifact::encode(&document, SnapshotLimits::default()).unwrap();
    assert_eq!(
        artifact.decode(SnapshotLimits::default()).unwrap(),
        document
    );
}

#[test]
fn suggestion_command_spans_are_exact_utf8_ranges() {
    let mut error = ErrorSnapshot::new(1003, 1, 2, "No such command");
    error.suggestions = vec!["déploy".to_owned(), "status".to_owned()];
    error.suggestion_command_spans = vec![
        SuggestionCommandSpan {
            suggestion_index: 0,
            byte_start: 0,
            byte_end: "déploy".len() as u32,
        },
        SuggestionCommandSpan {
            suggestion_index: 1,
            byte_start: 0,
            byte_end: "status".len() as u32,
        },
    ];
    let document = SnapshotDocument::Error(error.clone());
    let artifact = SnapshotArtifact::encode(&document, SnapshotLimits::default()).unwrap();
    assert_eq!(
        artifact.decode(SnapshotLimits::default()).unwrap(),
        document
    );

    let mut malformed = error.clone();
    malformed.suggestion_command_spans[0].byte_start = 2;
    assert_eq!(
        SnapshotArtifact::encode(
            &SnapshotDocument::Error(malformed),
            SnapshotLimits::default()
        )
        .unwrap_err()
        .code(),
        SnapshotErrorCode::InvalidValue
    );

    let mut overlap = error.clone();
    overlap.suggestion_command_spans.insert(
        1,
        SuggestionCommandSpan {
            suggestion_index: 0,
            byte_start: 1,
            byte_end: 3,
        },
    );
    assert_eq!(
        SnapshotArtifact::encode(&SnapshotDocument::Error(overlap), SnapshotLimits::default())
            .unwrap_err()
            .code(),
        SnapshotErrorCode::InvalidValue
    );

    let mut missing = error;
    missing.suggestion_command_spans[1].suggestion_index = 2;
    assert_eq!(
        SnapshotArtifact::encode(&SnapshotDocument::Error(missing), SnapshotLimits::default())
            .unwrap_err()
            .code(),
        SnapshotErrorCode::InvalidValue
    );
}

#[test]
fn malformed_headers_and_lengths_are_rejected() {
    let artifact =
        SnapshotArtifact::encode(&command_document(), SnapshotLimits::default()).unwrap();

    for length in 0..48 {
        let error = SnapshotArtifact::from_bytes(
            artifact.as_bytes()[..length].to_vec(),
            SnapshotLimits::default(),
        )
        .unwrap_err();
        assert_eq!(error.code(), SnapshotErrorCode::Truncated);
    }

    let mut wrong_magic = artifact.as_bytes().to_vec();
    wrong_magic[0] ^= 0xff;
    assert_eq!(
        SnapshotArtifact::from_bytes(wrong_magic, SnapshotLimits::default())
            .unwrap_err()
            .code(),
        SnapshotErrorCode::InvalidMagic
    );

    let mut wrong_length = artifact.as_bytes().to_vec();
    wrong_length[24..32].copy_from_slice(&1u64.to_le_bytes());
    assert_eq!(
        SnapshotArtifact::from_bytes(wrong_length, SnapshotLimits::default())
            .unwrap_err()
            .code(),
        SnapshotErrorCode::LengthMismatch
    );

    let mut impossible_node_count = artifact.as_bytes().to_vec();
    // Header (48), root record header (16), field 1 header and payload (24),
    // then four bytes into field 2's header reaches its element count.
    impossible_node_count[92..96].copy_from_slice(&65_537u32.to_le_bytes());
    let unpublished =
        SnapshotArtifact::from_bytes(impossible_node_count, SnapshotLimits::default());
    assert_eq!(
        unpublished.unwrap_err().code(),
        SnapshotErrorCode::LimitExceeded
    );
}

#[test]
fn parameter_records_reject_malformed_bool_and_every_truncation() {
    let artifact =
        SnapshotArtifact::encode(&command_document(), SnapshotLimits::default()).unwrap();
    let mut malformed_bool = artifact.as_bytes().to_vec();
    let bool_header = [14, 0, 8, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    let required_offset = malformed_bool
        .windows(bool_header.len())
        .position(|window| window == bool_header)
        .expect("parameter required BOOL field must exist")
        + bool_header.len();
    malformed_bool[required_offset] = 2;
    assert_eq!(
        SnapshotArtifact::from_bytes(malformed_bool, SnapshotLimits::default())
            .unwrap_err()
            .code(),
        SnapshotErrorCode::InvalidValue
    );

    let mut malformed_hidden = artifact.as_bytes().to_vec();
    let hidden_header = [24, 0, 8, 0, 1, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0];
    let hidden_offset = malformed_hidden
        .windows(hidden_header.len())
        .position(|window| window == hidden_header)
        .expect("parameter hidden BOOL field must exist")
        + hidden_header.len();
    malformed_hidden[hidden_offset] = 2;
    assert_eq!(
        SnapshotArtifact::from_bytes(malformed_hidden, SnapshotLimits::default())
            .unwrap_err()
            .code(),
        SnapshotErrorCode::InvalidValue
    );

    for length in 48..artifact.as_bytes().len() {
        let mut truncated = artifact.as_bytes()[..length].to_vec();
        truncated[24..32].copy_from_slice(&(length as u64).to_le_bytes());
        truncated[32..40].copy_from_slice(&((length - 48) as u64).to_le_bytes());
        assert!(SnapshotArtifact::from_bytes(truncated, SnapshotLimits::default()).is_err());
    }
}

#[test]
fn scalar_value_and_nested_record_counts_must_be_exactly_one() {
    let context = SnapshotDocument::Context(ContextSnapshot {
        context_id: 1,
        command_id: Some(1),
        command_path: "cli".to_owned(),
        parameters: vec![NamedValueSnapshot {
            name: "name".to_owned(),
            value: ClickValue::String("Ada".to_owned()),
        }],
        remaining_args: Vec::new(),
    });
    let context_artifact = SnapshotArtifact::encode(&context, SnapshotLimits::default()).unwrap();
    for count in [0, 2] {
        let mut malformed = context_artifact.as_bytes().to_vec();
        set_field_count(&mut malformed, 3, 13, count);
        assert_eq!(
            SnapshotArtifact::from_bytes(malformed, SnapshotLimits::default())
                .unwrap_err()
                .code(),
            SnapshotErrorCode::InvalidField
        );
    }

    let mut snapshot = ErrorSnapshot::new(1000, 1, 2, "failed");
    snapshot.command_path = Some("cli".to_owned());
    let error = SnapshotDocument::Error(snapshot);
    let error_artifact = SnapshotArtifact::encode(&error, SnapshotLimits::default()).unwrap();
    for count in [0, 2] {
        let mut malformed = error_artifact.as_bytes().to_vec();
        set_field_count(&mut malformed, 17, 12, count);
        assert_eq!(
            SnapshotArtifact::from_bytes(malformed, SnapshotLimits::default())
                .unwrap_err()
                .code(),
            SnapshotErrorCode::InvalidField
        );
    }
}

#[test]
fn parameter_vector_limit_is_exact_and_failure_publishes_nothing() {
    let mut parameters = match command_document() {
        SnapshotDocument::Command(command) => command.parameters,
        _ => unreachable!(),
    };
    for parameter in &mut parameters {
        parameter.command_id = 1;
    }
    let document = SnapshotDocument::Command(CommandSnapshot {
        root_id: 1,
        nodes: vec![command_node(1, CommandKind::Command, "greet", None)],
        parameters,
        registrations: Vec::new(),
    });
    let exact = SnapshotLimits {
        max_vector_elements: 2,
        ..SnapshotLimits::default()
    };
    let artifact = SnapshotArtifact::encode(&document, exact).unwrap();
    assert_eq!(artifact.decode(exact).unwrap(), document);

    let below = SnapshotLimits {
        max_vector_elements: 1,
        ..SnapshotLimits::default()
    };
    assert_eq!(
        SnapshotArtifact::encode(&document, below)
            .unwrap_err()
            .code(),
        SnapshotErrorCode::LimitExceeded
    );
    assert_eq!(
        SnapshotArtifact::from_bytes(artifact.into_bytes(), below)
            .unwrap_err()
            .code(),
        SnapshotErrorCode::LimitExceeded
    );

    let presentation_string_limit = SnapshotLimits {
        max_string_bytes: "COMMAND [ARGS]...".len(),
        ..SnapshotLimits::default()
    };
    SnapshotArtifact::encode(&command_document(), presentation_string_limit)
        .expect("longest parameter presentation string fits exactly");
    let below_string_limit = SnapshotLimits {
        max_string_bytes: presentation_string_limit.max_string_bytes - 1,
        ..SnapshotLimits::default()
    };
    assert_eq!(
        SnapshotArtifact::encode(&command_document(), below_string_limit)
            .unwrap_err()
            .code(),
        SnapshotErrorCode::LimitExceeded
    );

    let exact_parameter_field_limit = SnapshotLimits {
        max_fields_per_record: 23,
        ..SnapshotLimits::default()
    };
    SnapshotArtifact::encode(&command_document(), exact_parameter_field_limit)
        .expect("all required parameter fields fit exactly");
    let below_parameter_field_limit = SnapshotLimits {
        max_fields_per_record: 22,
        ..SnapshotLimits::default()
    };
    assert_eq!(
        SnapshotArtifact::encode(&command_document(), below_parameter_field_limit)
            .unwrap_err()
            .code(),
        SnapshotErrorCode::LimitExceeded
    );
}

#[test]
fn record_limit_is_exact_and_failed_encode_publishes_nothing() {
    let document = command_document();
    let baseline = SnapshotArtifact::encode(&document, SnapshotLimits::default()).unwrap();

    // Root + two nodes + two parameters + two descriptors + two spellings + registration.
    let at_limit = SnapshotLimits {
        max_records: 10,
        ..SnapshotLimits::default()
    };
    let artifact = SnapshotArtifact::encode(&document, at_limit).unwrap();
    assert_eq!(artifact.as_bytes(), baseline.as_bytes());
    assert_eq!(artifact.decode(at_limit).unwrap(), document);

    let mut below_limit = at_limit;
    below_limit.max_records = 9;
    let unpublished = SnapshotArtifact::encode(&document, below_limit);
    assert_eq!(
        unpublished.unwrap_err().code(),
        SnapshotErrorCode::LimitExceeded
    );
    assert_eq!(
        SnapshotArtifact::from_bytes(artifact.as_bytes().to_vec(), below_limit)
            .unwrap_err()
            .code(),
        SnapshotErrorCode::LimitExceeded
    );

    // A failed transaction does not perturb or partially publish a later one.
    let after_failure = SnapshotArtifact::encode(&document, at_limit).unwrap();
    assert_eq!(after_failure.as_bytes(), baseline.as_bytes());
}

#[test]
fn limits_and_invalid_graphs_fail_without_partial_artifacts() {
    let document = command_document();
    let limits = SnapshotLimits {
        max_total_bytes: 64,
        ..SnapshotLimits::default()
    };
    assert_eq!(
        SnapshotArtifact::encode(&document, limits)
            .unwrap_err()
            .code(),
        SnapshotErrorCode::LimitExceeded
    );

    let invalid = SnapshotDocument::Command(CommandSnapshot {
        root_id: 1,
        nodes: vec![command_node(1, CommandKind::Group, "cli", None)],
        parameters: Vec::new(),
        registrations: vec![RegistrationSnapshot {
            id: 1,
            parent_id: 1,
            target_id: 99,
            name: "missing".to_owned(),
            display_index: 0,
            is_canonical: true,
        }],
    });
    assert_eq!(
        SnapshotArtifact::encode(&invalid, SnapshotLimits::default())
            .unwrap_err()
            .code(),
        SnapshotErrorCode::InvalidGraph
    );
}
