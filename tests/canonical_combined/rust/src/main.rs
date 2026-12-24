use std::collections::VecDeque;
use std::env;
use std::sync::{Arc, Mutex};
use std::thread;

use click::completion::{
    CompletionKind, CompletionSource, StructuredCompletionRequest, StructuredCompletionResult,
};
use click::host::{
    InteractiveHostError, InteractiveRequest, InteractiveResponse, PromptDeliveryAudit,
};
use click::types::{Choice, CompletionItem, IntRange};
use click::{
    index_command_graph, invoke_structured, Argument, ClickEnvironment, ClickError, ClickOption,
    ClickValue, Command, CommandCollection, CommandLike, Group, InteractiveHost, InvocationHost,
    InvocationOutcome, InvocationRequest, LogicalCwd, Nargs, OutputOrigin, OutputStream,
    PathFlavor, SnapshotArtifact, SnapshotLimits,
};

const SCHEMA: u32 = 1;
const SECRET_A: &str = "token-A1";
const SECRET_B: &str = "token-B2";

#[derive(Clone, Copy, PartialEq, Eq)]
enum Variant {
    Baseline,
    Region,
    Host,
    SecretA,
    SecretB,
    Config,
}

impl Variant {
    fn parse(value: &str) -> Option<Self> {
        match value {
            "baseline" => Some(Self::Baseline),
            "region" => Some(Self::Region),
            "host" => Some(Self::Host),
            "secret-a" => Some(Self::SecretA),
            "secret-b" => Some(Self::SecretB),
            "config" => Some(Self::Config),
            _ => None,
        }
    }
}

#[derive(Default)]
struct ScriptedInteractiveHost {
    visible: Mutex<VecDeque<String>>,
    hidden: Mutex<VecDeque<String>>,
    calls: Mutex<Vec<String>>,
}

impl ScriptedInteractiveHost {
    fn new(username: &str, secret: &str) -> Self {
        Self {
            visible: Mutex::new(VecDeque::from([username.to_owned()])),
            hidden: Mutex::new(VecDeque::from([secret.to_owned(), secret.to_owned()])),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn audit(&self) -> Vec<String> {
        self.calls.lock().expect("host audit lock").clone()
    }

    fn exhausted(&self) -> bool {
        self.visible.lock().expect("visible script lock").is_empty()
            && self.hidden.lock().expect("hidden script lock").is_empty()
    }
}

impl InteractiveHost for ScriptedInteractiveHost {
    fn request(
        &self,
        request: &InteractiveRequest,
        delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        if let (Some(audit), Some(token), Some(prompt)) = (
            delivery_audit,
            request.prompt_delivery_token(),
            request.prompt(),
        ) {
            if !prompt.is_empty() {
                audit
                    .report_prefix(token, prompt.len() as u64)
                    .map_err(|error| InteractiveHostError::AdapterFailure {
                        message: error.to_string(),
                    })?;
            }
        }
        match request {
            InteractiveRequest::ReadLine { prompt, .. } => {
                self.calls
                    .lock()
                    .expect("host audit lock")
                    .push(format!("line:{prompt}"));
                Ok(self
                    .visible
                    .lock()
                    .expect("visible script lock")
                    .pop_front()
                    .map_or(InteractiveResponse::Eof, InteractiveResponse::Line))
            }
            InteractiveRequest::ReadHidden { prompt, .. } => {
                self.calls
                    .lock()
                    .expect("host audit lock")
                    .push(format!("hidden:{prompt}"));
                Ok(self
                    .hidden
                    .lock()
                    .expect("hidden script lock")
                    .pop_front()
                    .map_or(InteractiveResponse::Eof, InteractiveResponse::Hidden))
            }
            InteractiveRequest::ReadBytes { .. } | InteractiveRequest::ReadKey { .. } => {
                Ok(InteractiveResponse::Eof)
            }
        }
    }
}

fn map(entries: Vec<(&str, ClickValue)>) -> ClickValue {
    ClickValue::map(
        entries
            .into_iter()
            .map(|(key, value)| (key.to_owned(), value))
            .collect(),
    )
    .expect("canonical map keys are unique")
}

fn canonical_graph(variant: Variant) -> Group {
    let range_max = if variant == Variant::Config { 6 } else { 5 };
    let show = Command::new("show")
        .help("Show normalized values.")
        .epilog("Values come from the structured invocation context.")
        .short_help("Show values.")
        .option(
            ClickOption::new(&["--level"])
                .help("Level from 1 through 5.")
                .default("3")
                .show_default()
                .type_(IntRange::new().range(1, range_max))
                .callback(|_ctx, _parameter, value| Ok(value))
                .build(),
        )
        .option(
            ClickOption::new(&["--format"])
                .help("Output format.")
                .default("text")
                .type_(Choice::new(["text", "json"]))
                .build(),
        )
        .option(
            ClickOption::new(&["--secret-note"])
                .help("Hidden note.")
                .hidden()
                .build(),
        )
        .argument(Argument::new("target").help("Object to show.").build())
        .argument(
            Argument::new("extra")
                .help("Additional objects.")
                .nargs(Nargs::Variadic)
                .required(false)
                .build(),
        )
        .callback(|ctx| {
            ctx.write_stdout(b"show:begin\n".to_vec());
            ctx.write_stderr(b"show:validated\n".to_vec());
            ctx.write_stdout(b"show:end\n".to_vec());
            Ok(map(vec![
                (
                    "target",
                    ctx.get_param("target").cloned().unwrap_or(ClickValue::Null),
                ),
                (
                    "level",
                    ctx.get_param("level").cloned().unwrap_or(ClickValue::Null),
                ),
                (
                    "format",
                    ctx.get_param("format").cloned().unwrap_or(ClickValue::Null),
                ),
                (
                    "region",
                    ctx.find_root()
                        .get_param("region")
                        .cloned()
                        .unwrap_or(ClickValue::Null),
                ),
                ("cwd", ClickValue::from(ctx.logical_cwd().as_str())),
            ]))
        })
        .build();

    let deploy = Arc::new(
        Command::new("deploy")
            .help("Deploy a release.")
            .option(
                ClickOption::new(&["--force", "-f"])
                    .bool_flag()
                    .help("Deploy without checks.")
                    .build(),
            )
            .argument(Argument::new("release").help("Release identifier.").build())
            .callback(|ctx| {
                let release = ctx
                    .get_param("release")
                    .and_then(ClickValue::as_str)
                    .unwrap_or("missing");
                ctx.write_stdout(format!("deploy:{release}\n").into_bytes());
                Ok(map(vec![
                    ("release", ClickValue::from(release)),
                    (
                        "force",
                        ctx.get_param("force")
                            .cloned()
                            .unwrap_or(ClickValue::Bool(false)),
                    ),
                    (
                        "invoked_name",
                        ClickValue::from(ctx.info_name().unwrap_or("missing")),
                    ),
                ]))
            })
            .build(),
    );
    let admin = Group::new("admin")
        .help("Administrative commands.")
        .option(
            ClickOption::new(&["--scope"])
                .default("team")
                .help("Administrative scope.")
                .build(),
        )
        .command_shared_with_name("deploy", deploy.clone())
        .command_shared_with_name("ship", deploy)
        .build();

    let lookup = Command::new("lookup")
        .help("Resolve a plugin-owned object.")
        .argument(Argument::new("key").build())
        .callback(|ctx| {
            let key = ctx
                .get_param("key")
                .and_then(ClickValue::as_str)
                .unwrap_or("missing");
            ctx.write_stdout(format!("lookup:{key}\n").into_bytes());
            Ok(ClickValue::from(key))
        })
        .build();
    let plugin_source = Group::new("plugin-source").command(lookup).build();
    let catalog = CommandCollection::new("catalog")
        .source(plugin_source)
        .build();

    let login = Command::new("login")
        .help("Use explicit interactive capabilities.")
        .option(ClickOption::new(&["--username"]).prompt("Username").build())
        .option(
            ClickOption::new(&["--token"])
                .prompt("Token")
                .hide_input(true)
                .confirmation_prompt(true)
                .build(),
        )
        .callback(|ctx| {
            let username = ctx
                .get_param("username")
                .and_then(ClickValue::as_str)
                .unwrap_or("missing");
            ctx.write_stdout(format!("login:{username}\n").into_bytes());
            Ok(map(vec![
                ("username", ClickValue::from(username)),
                ("token_redacted", ClickValue::Bool(true)),
            ]))
        })
        .build();

    let complete = Command::new("complete")
        .option(
            ClickOption::new(&["--account"])
                .shell_complete(|_ctx, incomplete| {
                    Ok(["alice", "alex", "bob"]
                        .into_iter()
                        .filter(|value| value.starts_with(incomplete))
                        .map(|value| CompletionItem::new(value).with_help("account"))
                        .collect())
                })
                .build(),
        )
        .build();

    let explicit_exit = Command::new("exit")
        .callback(|ctx| {
            ctx.write_stderr(b"exit:requested\n".to_vec());
            Err(ctx.exit(23))
        })
        .build();
    let fault = Command::new("fault")
        .hidden()
        .callback(|ctx| {
            ctx.write_stdout(b"rollback:one\n".to_vec());
            ctx.write_stderr(b"rollback:two\n".to_vec());
            Err(ClickError::usage("canonical callback failure"))
        })
        .build();

    Group::new("atlas")
        .help("Manage deterministic parity jobs.")
        .epilog("Canonical public-API fixture.")
        .option(
            ClickOption::new(&["--verbose", "-v"])
                .count()
                .help("Increase verbosity.")
                .build(),
        )
        .option(
            ClickOption::new(&["--region"])
                .envvar("ATLAS_REGION")
                .default("local")
                .help("Execution region.")
                .build(),
        )
        .callback(|ctx| {
            ctx.write_stdout(b"root:ready\n".to_vec());
            Ok(ClickValue::Null)
        })
        .command(show)
        .command(admin)
        .command(catalog)
        .command(login)
        .command(complete)
        .command(explicit_exit)
        .command(fault)
        .build()
}

fn request(args: &[&str], region: &str, host: InvocationHost) -> InvocationRequest {
    InvocationRequest::new(
        "atlas",
        args.iter().map(|value| (*value).to_owned()).collect(),
    )
    .environment(ClickEnvironment::from_pairs([("ATLAS_REGION", region)]).unwrap())
    .logical_cwd(
        LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap(),
        PathFlavor::Posix,
    )
    .host(host)
}

fn json_escape(value: &str) -> String {
    let mut output = String::new();
    for character in value.chars() {
        match character {
            '"' => output.push_str("\\\""),
            '\\' => output.push_str("\\\\"),
            '\n' => output.push_str("\\n"),
            '\r' => output.push_str("\\r"),
            '\t' => output.push_str("\\t"),
            value if value <= '\u{1f}' => output.push_str(&format!("\\u{:04x}", value as u32)),
            value => output.push(value),
        }
    }
    output
}

fn quoted(value: &str) -> String {
    format!("\"{}\"", json_escape(value))
}

fn hex(bytes: &[u8]) -> String {
    const DIGITS: &[u8; 16] = b"0123456789abcdef";
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        output.push(DIGITS[(byte >> 4) as usize] as char);
        output.push(DIGITS[(byte & 0x0f) as usize] as char);
    }
    output
}

fn value_json(value: &ClickValue) -> String {
    match value {
        ClickValue::Unset => "{\"tag\":\"unset\"}".to_owned(),
        ClickValue::Null => "{\"tag\":\"null\"}".to_owned(),
        ClickValue::Bool(value) => format!("{{\"tag\":\"bool\",\"value\":{value}}}"),
        ClickValue::I64(value) => format!("{{\"tag\":\"i64\",\"value\":{value}}}"),
        ClickValue::F64(value) => format!("{{\"tag\":\"f64\",\"bits\":\"{:016x}\"}}", value.bits()),
        ClickValue::String(value) => format!("{{\"tag\":\"string\",\"value\":{}}}", quoted(value)),
        ClickValue::Bytes(value) => {
            format!("{{\"tag\":\"bytes\",\"hex\":{}}}", quoted(&hex(value)))
        }
        ClickValue::DateTime(value) => format!(
            "{{\"tag\":\"datetime\",\"seconds\":{},\"nanos\":{}}}",
            value.unix_seconds(),
            value.nanosecond()
        ),
        ClickValue::Uuid(value) => format!("{{\"tag\":\"uuid\",\"hex\":{}}}", quoted(&hex(value))),
        ClickValue::List(values) | ClickValue::Tuple(values) => {
            let tag = if matches!(value, ClickValue::List(_)) {
                "list"
            } else {
                "tuple"
            };
            format!(
                "{{\"tag\":{tag:?},\"items\":[{}]}}",
                values.iter().map(value_json).collect::<Vec<_>>().join(",")
            )
        }
        ClickValue::Map(values) => format!(
            "{{\"tag\":\"map\",\"entries\":[{}]}}",
            values
                .iter()
                .map(|(key, value)| format!("[{},{}]", quoted(key), value_json(value)))
                .collect::<Vec<_>>()
                .join(",")
        ),
    }
}

fn outcome_json(outcome: &InvocationOutcome) -> String {
    match outcome {
        InvocationOutcome::Completed(value) => {
            format!("{{\"kind\":\"completed\",\"value\":{}}}", value_json(value))
        }
        InvocationOutcome::HelpRequested {
            help,
            target_command_id,
        } => format!(
            "{{\"kind\":\"help\",\"target_command_id\":{},\"text_hex\":{}}}",
            target_command_id.get(),
            quoted(&hex(help.as_bytes()))
        ),
        InvocationOutcome::ExplicitExit { code } => {
            format!("{{\"kind\":\"explicit_exit\",\"code\":{code}}}")
        }
        InvocationOutcome::Error { error } => format!(
            "{{\"kind\":\"error\",\"error_kind\":{},\"message_hex\":{}}}",
            error.kind(),
            quoted(&hex(error.message().as_bytes()))
        ),
    }
}

fn run_json(name: &str, graph: &dyn CommandLike, result: &mut click::InvocationResult) -> String {
    let events = result
        .events()
        .iter()
        .map(|event| {
            let stream = match event.stream() {
                OutputStream::Stdout => "stdout",
                OutputStream::Stderr => "stderr",
            };
            let origin = match event.origin() {
                OutputOrigin::Click => "click",
                OutputOrigin::CommandCallback => "callback",
                OutputOrigin::InteractiveEcho => "interactive",
                OutputOrigin::ExternalRenderer => "renderer",
            };
            format!(
                "{{\"sequence\":{},\"stream\":{stream:?},\"origin\":{origin:?},\"bytes_hex\":{}}}",
                event.sequence(),
                quoted(&hex(event.bytes()))
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    let snapshot = SnapshotArtifact::from_invocation(graph, result, SnapshotLimits::default())
        .expect("snapshot projection")
        .map(|published| quoted(&hex(published.artifact.as_bytes())))
        .unwrap_or_else(|| "null".to_owned());
    let pending_render_slot = result.render_slot().map_or_else(
        || "null".to_owned(),
        |slot| {
            format!(
                "{{\"slot_id\":{},\"render_request_id\":{},\"event_sequence\":{},\"stream\":{}}}",
                slot.slot_id(),
                slot.render_request_id(),
                slot.event_sequence(),
                quoted(match slot.stream() {
                    OutputStream::Stdout => "stdout",
                    OutputStream::Stderr => "stderr",
                })
            )
        },
    );
    let stdout = result
        .stdout()
        .map(|value| quoted(&hex(value)))
        .unwrap_or_else(|_| "null".to_owned());
    let stderr = result
        .stderr()
        .map(|value| quoted(&hex(value)))
        .unwrap_or_else(|_| "null".to_owned());
    let combined = result
        .combined()
        .map(|value| quoted(&hex(value)))
        .unwrap_or_else(|_| "null".to_owned());
    format!(
        "{{\"run\":{},\"invocation_id\":{},\"outcome\":{},\"exit_code\":{},\"events\":[{}],\"stdout_hex\":{},\"stderr_hex\":{},\"combined_hex\":{},\"snapshot_hex\":{},\"pending_render_slot\":{}}}",
        quoted(name),
        result.invocation_id().get(),
        outcome_json(result.outcome()),
        result.exit_code(),
        events,
        stdout,
        stderr,
        combined,
        snapshot,
        pending_render_slot
    )
}

fn completion_json(result: StructuredCompletionResult) -> String {
    let items = result
        .items()
        .iter()
        .map(|item| {
            let kind = match item.kind() {
                CompletionKind::Plain => "plain",
                CompletionKind::File => "file",
                CompletionKind::Directory => "directory",
            };
            let source = match item.source() {
                CompletionSource::BuiltIn => "builtin",
                CompletionSource::Registration => "registration",
                CompletionSource::Parameter => "parameter",
                CompletionSource::Callback => "callback",
            };
            format!(
                "{{\"value\":{},\"kind\":{kind:?},\"source\":{source:?},\"help\":{}}}",
                quoted(item.value()),
                item.help().map(quoted).unwrap_or_else(|| "null".to_owned())
            )
        })
        .collect::<Vec<_>>()
        .join(",");
    format!(
        "{{\"active_command_node_id\":{},\"target_kind\":{},\"items\":[{}],\"diagnostics\":{}}}",
        result
            .active_command_node_id()
            .map_or_else(|| "null".to_owned(), |value| value.to_string()),
        result.target().kind() as u32,
        items,
        result.diagnostics().len()
    )
}

fn full_manifest(run_id: &str, variant: Variant) -> String {
    let graph = Arc::new(canonical_graph(variant));
    let region = if variant == Variant::Region {
        "remote"
    } else {
        "local"
    };
    let username = if variant == Variant::Host {
        "Grace"
    } else {
        "Ada"
    };
    let secret = if variant == Variant::SecretB {
        SECRET_B
    } else {
        SECRET_A
    };
    let interactive = Arc::new(ScriptedInteractiveHost::new(username, secret));
    let host = InvocationHost::none().with_interactive(interactive.clone());

    let mut cases = [
        (
            "success",
            invoke_structured(
                graph.as_ref(),
                request(
                    &["show", "vessel", "--level", "4", "--format", "json"],
                    region,
                    InvocationHost::none(),
                ),
            ),
        ),
        (
            "alias",
            invoke_structured(
                graph.as_ref(),
                request(
                    &["admin", "ship", "r7", "--force"],
                    region,
                    InvocationHost::none(),
                ),
            ),
        ),
        (
            "collection",
            invoke_structured(
                graph.as_ref(),
                request(
                    &["catalog", "lookup", "engine"],
                    region,
                    InvocationHost::none(),
                ),
            ),
        ),
        (
            "prompt",
            invoke_structured(graph.as_ref(), request(&["login"], region, host)),
        ),
        (
            "help",
            invoke_structured(
                graph.as_ref(),
                request(&["show", "--help"], region, InvocationHost::none()),
            ),
        ),
        (
            "constraint_error",
            invoke_structured(
                graph.as_ref(),
                request(
                    &["show", "vessel", "--level", "99"],
                    region,
                    InvocationHost::none(),
                ),
            ),
        ),
        (
            "range_boundary",
            invoke_structured(
                graph.as_ref(),
                request(
                    &["show", "vessel", "--level", "6"],
                    region,
                    InvocationHost::none(),
                ),
            ),
        ),
        (
            "explicit_exit",
            invoke_structured(
                graph.as_ref(),
                request(&["exit"], region, InvocationHost::none()),
            ),
        ),
        (
            "callback_failure",
            invoke_structured(
                graph.as_ref(),
                request(&["fault"], region, InvocationHost::none()),
            ),
        ),
    ];

    let mut concurrent = Vec::new();
    for (name, target) in [("concurrent_a", "alpha"), ("concurrent_b", "beta")] {
        let graph = graph.clone();
        concurrent.push(thread::spawn(move || {
            let result = invoke_structured(
                graph.as_ref(),
                request(&["show", target], "local", InvocationHost::none()),
            );
            (name, result)
        }));
    }
    let mut concurrent = concurrent
        .into_iter()
        .map(|thread| thread.join().expect("concurrent invocation"))
        .collect::<Vec<_>>();

    let completion = StructuredCompletionRequest::new(
        "atlas",
        vec!["complete".to_owned(), "--account".to_owned()],
    )
    .incomplete("al")
    .logical_cwd(
        LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap(),
        PathFlavor::Posix,
    )
    .complete(graph.as_ref())
    .expect("structured completion");

    let index = index_command_graph(graph.as_ref());
    let graph_snapshot = SnapshotArtifact::from_command(graph.as_ref(), SnapshotLimits::default())
        .expect("command snapshot");
    let mut runs = cases
        .iter_mut()
        .map(|(name, result)| run_json(name, graph.as_ref(), result))
        .collect::<Vec<_>>();
    runs.extend(
        concurrent
            .iter_mut()
            .map(|(name, result)| run_json(name, graph.as_ref(), result)),
    );
    let trace = cases
        .iter()
        .chain(concurrent.iter())
        .flat_map(|(name, result)| {
            result.events().iter().map(move |event| {
                format!(
                    "{{\"run\":{},\"sequence\":{},\"family\":\"output\",\"stream\":{},\"origin\":{},\"bytes_hex\":{}}}",
                    quoted(name),
                    event.sequence(),
                    quoted(match event.stream() {
                        OutputStream::Stdout => "stdout",
                        OutputStream::Stderr => "stderr",
                    }),
                    quoted(match event.origin() {
                        OutputOrigin::Click => "click",
                        OutputOrigin::CommandCallback => "callback",
                        OutputOrigin::InteractiveEcho => "interactive",
                        OutputOrigin::ExternalRenderer => "renderer",
                    }),
                    quoted(&hex(event.bytes()))
                )
            })
        })
        .collect::<Vec<_>>()
        .join(",");

    assert!(
        interactive.exhausted(),
        "prompt host script must be exhausted"
    );
    format!(
        "{{\"schema\":{SCHEMA},\"adapter\":\"rust\",\"run_id\":{},\"capabilities\":[\"group\",\"collection\",\"alias\",\"command_config\",\"option_argument_constraints\",\"parameter_callback\",\"closed_environment\",\"logical_cwd\",\"ordered_output\",\"interactive_host\",\"help_error_snapshots\",\"structured_completion\",\"explicit_exit\",\"callback_rollback\",\"concurrent_graph_invocation\",\"retained_children\"],\"excluded\":[\"interactive_confirm_host_operation_not_consumed_by_current_prompt_parser\",\"native_internal_trace_not_exposed_by_public_core\",\"rich_rendering_not_in_click_core\"],\"graph\":{{\"nodes\":{},\"parameters\":{},\"registrations\":{},\"snapshot_hex\":{}}},\"runs\":[{}],\"completion\":{},\"host_audit\":[{}],\"public_trace\":[{}]}}",
        quoted(run_id),
        index.nodes().len(),
        index.parameters().len(),
        index.registrations().len(),
        quoted(&hex(graph_snapshot.as_bytes())),
        runs.join(","),
        completion_json(completion),
        interactive.audit().iter().map(|entry| quoted(entry)).collect::<Vec<_>>().join(","),
        trace
    )
}

fn ffi_probe_manifest(run_id: &str, malformed: bool) -> String {
    let child = Command::new("probe")
        .option(
            ClickOption::new(&["--loud"])
                .bool_flag()
                .help("Loud output.")
                .build(),
        )
        .argument(Argument::new("name").help("Probe name.").build())
        .callback(|ctx| {
            ctx.write_stdout(b"ffi:ok\n".to_vec());
            Ok(ClickValue::I64(7))
        })
        .build();
    let graph = Group::new("atlas-ffi-current").command(child).build();
    let argv = if malformed {
        vec!["probe"]
    } else {
        vec!["probe", "Ada", "--loud"]
    };
    let mut result = invoke_structured(
        &graph,
        InvocationRequest::new(
            "atlas-ffi-current",
            argv.into_iter().map(str::to_owned).collect(),
        ),
    );
    let snapshot = SnapshotArtifact::from_command(&graph, SnapshotLimits::default()).unwrap();
    format!(
        "{{\"schema\":{SCHEMA},\"adapter\":\"rust-ffi-current\",\"run_id\":{},\"capabilities\":[\"group\",\"bool_option\",\"string_argument\",\"command_callback\",\"ordered_output\",\"command_snapshot\",\"ownership\"],\"excluded\":[\"aliases\",\"collections\",\"parameter_types_beyond_bool_and_string\",\"interactive_host\",\"structured_completion\"],\"graph_snapshot_hex\":{},\"result\":{}}}",
        quoted(run_id),
        quoted(&hex(snapshot.as_bytes())),
        run_json("main", &graph, &mut result)
    )
}

fn valid_run_id(value: &str) -> bool {
    value.len() == 32
        && value
            .bytes()
            .all(|byte| byte.is_ascii_hexdigit() && !byte.is_ascii_uppercase())
}

fn main() {
    let mut args = env::args().skip(1);
    let mode = args.next().unwrap_or_else(|| "full".to_owned());
    let run_id = args.next().unwrap_or_else(|| {
        eprintln!("missing explicit run ID");
        std::process::exit(2);
    });
    if !valid_run_id(&run_id) {
        eprintln!("run ID must be exactly 32 lowercase hexadecimal characters");
        std::process::exit(2);
    }
    let output = match mode.as_str() {
        "full" => {
            let variant = args
                .next()
                .as_deref()
                .and_then(Variant::parse)
                .unwrap_or(Variant::Baseline);
            full_manifest(&run_id, variant)
        }
        "ffi-success" => ffi_probe_manifest(&run_id, false),
        "ffi-error" => ffi_probe_manifest(&run_id, true),
        _ => {
            eprintln!("unknown mode: {mode}");
            std::process::exit(2);
        }
    };
    println!("{output}");
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run_id() -> String {
        "01".repeat(16)
    }

    #[test]
    fn full_manifest_is_capability_backed_and_secret_free() {
        let baseline = full_manifest(&run_id(), Variant::SecretA);
        let changed_environment = full_manifest(&run_id(), Variant::Region);
        assert!(baseline.contains("\"structured_completion\""));
        assert!(baseline.contains("\"callback_failure\""));
        assert!(baseline.contains("\"range_boundary\""));
        assert!(!baseline.contains(SECRET_A));
        assert_ne!(baseline, changed_environment);
    }

    #[test]
    fn current_ffi_projection_exercises_success_and_error() {
        let success = ffi_probe_manifest(&run_id(), false);
        let error = ffi_probe_manifest(&run_id(), true);
        assert!(success.contains("\"kind\":\"completed\""));
        assert!(error.contains("\"kind\":\"error\""));
        assert_ne!(success, error);
    }

    #[test]
    fn run_ids_are_strict_lowercase_hex() {
        assert!(valid_run_id(&run_id()));
        assert!(!valid_run_id(&"GG".repeat(16)));
        assert!(!valid_run_id("short"));
    }
}
