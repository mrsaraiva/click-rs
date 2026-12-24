use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

use click::{
    get_current_context, index_command_graph, invoke_structured, Argument, ClickEnvironment,
    ClickError, ClickOption, ClickValue, Command, Context, Group, InvocationLimits,
    InvocationOutcome, InvocationRequest, OutputOrigin, OutputStream, SnapshotArtifact,
    SnapshotDocument, SnapshotKind, SnapshotLimits,
};

const AMBIENT_SENTINEL: &str = "CLICK_RS_BINDINGS_CORE_AMBIENT_SENTINEL";

struct RestoreEnvironment {
    key: &'static str,
    previous: Option<std::ffi::OsString>,
}

impl RestoreEnvironment {
    fn set(key: &'static str, value: &str) -> Self {
        let previous = std::env::var_os(key);
        std::env::set_var(key, value);
        Self { key, previous }
    }
}

impl Drop for RestoreEnvironment {
    fn drop(&mut self) {
        if let Some(previous) = self.previous.take() {
            std::env::set_var(self.key, previous);
        } else {
            std::env::remove_var(self.key);
        }
    }
}

fn canonical_cli() -> Group {
    Group::new("bindings-core")
        .help("Exercise the binding-safe Click execution path.")
        .command(
            Command::new("greet")
                .help("Emit a greeting and return it as a Click value.")
                .option(
                    ClickOption::new(&["--shout"])
                        .bool_flag()
                        .help("Uppercase the greeting.")
                        .build(),
                )
                .argument(Argument::new("name").help("Name to greet.").build())
                .callback(greet)
                .build(),
        )
        .build()
}

fn greet(ctx: &Arc<Context>) -> click::Result<ClickValue> {
    let name = ctx
        .get_param("name")
        .and_then(ClickValue::as_str)
        .expect("required arguments are validated before callback entry");
    let shout = ctx
        .get_param("shout")
        .and_then(ClickValue::as_bool)
        .unwrap_or(false);

    let mut greeting = format!("Hello, {name}!");
    if shout {
        greeting.make_ascii_uppercase();
    }

    ctx.write_stdout(format!("{greeting}\n").into_bytes());
    ctx.write_stderr(b"greet callback complete\n".to_vec());
    Ok(greeting.into())
}

fn invoke(args: &[&str]) -> click::InvocationResult {
    let cli = canonical_cli();
    let request = InvocationRequest::new(
        "bindings-core",
        args.iter().map(|arg| (*arg).to_owned()).collect(),
    );
    invoke_structured(&cli, request)
}

#[test]
fn canonical_success_uses_click_values_and_ordered_output() {
    let result = invoke(&["greet", "--shout", "Ada"]);

    assert_eq!(
        result.outcome(),
        &InvocationOutcome::Completed(ClickValue::from("HELLO, ADA!"))
    );
    assert_eq!(result.stdout().unwrap(), b"HELLO, ADA!\n");
    assert_eq!(result.stderr().unwrap(), b"greet callback complete\n");
    assert_eq!(
        result.combined().unwrap(),
        b"HELLO, ADA!\ngreet callback complete\n"
    );

    let events = result.events();
    assert_eq!(events.len(), 2);
    assert_eq!(events[0].sequence(), 0);
    assert_eq!(events[0].stream(), OutputStream::Stdout);
    assert_eq!(events[0].origin(), OutputOrigin::CommandCallback);
    assert_eq!(events[1].sequence(), 1);
    assert_eq!(events[1].stream(), OutputStream::Stderr);
    assert_eq!(events[1].origin(), OutputOrigin::CommandCallback);
}

#[test]
fn canonical_help_is_a_structured_outcome() {
    let result = invoke(&["greet", "--help"]);

    assert!(matches!(
        result.outcome(),
        InvocationOutcome::HelpRequested { .. }
    ));
    assert_eq!(result.exit_code(), 0);
}

#[test]
fn canonical_missing_argument_is_a_structured_error() {
    let result = invoke(&["greet"]);

    assert!(matches!(result.outcome(), InvocationOutcome::Error { .. }));
    assert_eq!(result.exit_code(), 2);
}

#[test]
fn structured_invocation_never_inherits_ambient_environment() {
    let _environment = RestoreEnvironment::set(AMBIENT_SENTINEL, "ambient");
    let command = Command::new("environment")
        .option(
            ClickOption::new(&["--source"])
                .required()
                .envvar(AMBIENT_SENTINEL)
                .build(),
        )
        .callback(|ctx| {
            Ok(ctx
                .get_param("source")
                .expect("required source is present")
                .clone())
        })
        .build();

    let closed = invoke_structured(&command, InvocationRequest::new("environment", Vec::new()));
    assert!(matches!(closed.outcome(), InvocationOutcome::Error { .. }));

    let explicit = ClickEnvironment::from_pairs([(AMBIENT_SENTINEL, "explicit")]).unwrap();
    let supplied = invoke_structured(
        &command,
        InvocationRequest::new("environment", Vec::new()).environment(explicit),
    );
    assert_eq!(
        supplied.outcome(),
        &InvocationOutcome::Completed(ClickValue::from("explicit"))
    );
}

#[test]
fn failed_callback_rolls_back_its_output_transaction() {
    let command = Command::new("fail")
        .callback(|ctx| {
            ctx.write_stdout(b"must be rolled back".to_vec());
            Err(ClickError::usage("callback failed"))
        })
        .build();

    let result = invoke_structured(&command, InvocationRequest::new("fail", Vec::new()));
    assert!(matches!(result.outcome(), InvocationOutcome::Error { .. }));
    assert!(result.events().is_empty());
    assert_eq!(result.combined().unwrap_err().slot_ids(), &[1]);
}

#[test]
fn output_limits_reject_whole_events_and_select_an_error_outcome() {
    let command = Command::new("limited")
        .callback(|ctx| {
            ctx.write_stdout(b"kept".to_vec());
            ctx.write_stderr(b"rejected".to_vec());
            Ok(ClickValue::Null)
        })
        .build();
    let limits = InvocationLimits {
        output_events: 1,
        ..InvocationLimits::default()
    };

    let result = invoke_structured(
        &command,
        InvocationRequest::new("limited", Vec::new()).limits(limits),
    );

    assert!(matches!(result.outcome(), InvocationOutcome::Error { .. }));
    assert_eq!(result.events().len(), 1);
    assert_eq!(result.events()[0].bytes(), b"kept");
    assert_eq!(result.stdout().unwrap_err().slot_ids(), &[1]);
    assert_eq!(result.stderr().unwrap_err().slot_ids(), &[1]);
}

#[test]
fn canonical_graph_ids_are_nonzero_and_deterministic() {
    let first = index_command_graph(&canonical_cli());
    let second = index_command_graph(&canonical_cli());

    assert_eq!(first, second);
    assert_eq!(first.root_id().get(), 1);
    assert_eq!(
        first
            .nodes()
            .iter()
            .map(|node| node.id.get())
            .collect::<Vec<_>>(),
        vec![1, 2]
    );
    assert_eq!(
        first
            .parameters()
            .iter()
            .map(|parameter| (parameter.id.get(), parameter.command_id.get()))
            .collect::<Vec<_>>(),
        vec![(1, 2), (2, 2)]
    );
    assert_eq!(first.registrations().len(), 1);
    assert_eq!(first.registrations()[0].id.get(), 1);
    assert_eq!(first.registrations()[0].parent_id.get(), 1);
    assert_eq!(first.registrations()[0].target_id.get(), 2);
}

#[test]
fn callback_panic_is_contained_and_raii_cleanup_runs_once() {
    let cleanup_count = Arc::new(AtomicUsize::new(0));
    let cleanup_from_callback = Arc::clone(&cleanup_count);
    let command = Command::new("panic")
        .callback(move |ctx| {
            let cleanup = Arc::clone(&cleanup_from_callback);
            ctx.call_on_close(move || {
                cleanup.fetch_add(1, Ordering::SeqCst);
            });
            ctx.write_stdout(b"must be rolled back".to_vec());
            panic!("binding callback panic seam");
        })
        .build();

    let result = invoke_structured(&command, InvocationRequest::new("panic", Vec::new()));

    assert!(matches!(result.outcome(), InvocationOutcome::Error { .. }));
    assert_eq!(result.exit_code(), 1);
    assert!(result.events().is_empty());
    assert_eq!(cleanup_count.load(Ordering::SeqCst), 1);
    assert!(get_current_context().is_none());
}

#[test]
fn canonical_help_and_error_snapshots_round_trip_from_real_outcomes() {
    let command = canonical_cli();
    let limits = SnapshotLimits::default();
    let mut help_result = invoke_structured(
        &command,
        InvocationRequest::new("bindings-core", vec!["greet".into(), "--help".into()]),
    );
    let InvocationOutcome::HelpRequested {
        help,
        target_command_id,
    } = help_result.outcome()
    else {
        panic!("help invocation produced another outcome");
    };
    let expected_help = help.clone();
    assert_eq!(target_command_id.get(), 2);
    let help_artifact = SnapshotArtifact::from_invocation(&command, &mut help_result, limits)
        .unwrap()
        .expect("help produces a help snapshot")
        .artifact;
    let copied = SnapshotArtifact::from_bytes(help_artifact.as_bytes().to_vec(), limits).unwrap();

    assert_eq!(help_artifact.kind(), SnapshotKind::HelpBundle);
    assert_eq!(copied.as_bytes(), help_artifact.as_bytes());
    let SnapshotDocument::HelpBundle(snapshot) = copied.decode(limits).unwrap() else {
        panic!("help projection decoded as another snapshot kind");
    };
    assert!(expected_help.contains("Usage: bindings-core greet"));
    assert_eq!(
        snapshot.command.help.as_deref(),
        Some("Emit a greeting and return it as a Click value.")
    );
    assert_eq!(snapshot.graph_index.nodes[0].id, 1);
    assert_eq!(snapshot.graph_index.nodes.len(), 2);
    assert_eq!(snapshot.graph_index.registrations.len(), 1);
    assert_eq!(snapshot.graph_index.registrations[0].parent_node_id, 1);
    assert_eq!(snapshot.graph_index.registrations[0].target_node_id, 2);

    let mut error_result = invoke_structured(
        &command,
        InvocationRequest::new("bindings-core", vec!["greet".into()]),
    );
    let error_artifact = SnapshotArtifact::from_invocation(&command, &mut error_result, limits)
        .unwrap()
        .expect("structured errors produce error snapshots")
        .artifact;
    let copied = SnapshotArtifact::from_bytes(error_artifact.as_bytes().to_vec(), limits).unwrap();

    assert_eq!(error_artifact.kind(), SnapshotKind::ErrorBundle);
    assert_eq!(copied.as_bytes(), error_artifact.as_bytes());
    let SnapshotDocument::ErrorBundle(snapshot) = copied.decode(limits).unwrap() else {
        panic!("error projection decoded as another snapshot kind");
    };
    assert_eq!(snapshot.error.exit_code, 2);
    assert!(!snapshot.error.display_text.is_empty());
}
