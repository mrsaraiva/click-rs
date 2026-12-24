//! Tests for shell completion functionality.

use click::command::Command;
use click::completion::{
    get_completion_class, get_completions, list_shells, make_completion_option, BashComplete,
    CompletionArgs, CompletionCancellationToken, CompletionError, CompletionKind, CompletionLimits,
    CompletionOutcome, CompletionSource, CompletionTarget, FishComplete, ParameterDefaultOverride,
    ShellComplete, StructuredCompletionRequest, StructuredCompletionResult, ZshComplete,
};
use click::group::Group;
use click::host::{
    ClickEnvironment, DirectoryEntry, DirectoryListing, FileKind, FileMetadata, FilesystemHost,
    FilesystemHostError, InvocationHost, InvocationLimits, LogicalCwd, PathFlavor,
};
use click::option::ClickOption;
use click::types::CompletionProviderError;
use click::{
    index_command_graph, Argument, Choice, ClickValue, CompletionItem, PathType, TupleType,
    TypeConversionContext, TypeConversionError, TypeConverter,
};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;

fn completion_error(
    result: Result<StructuredCompletionResult, CompletionError>,
) -> CompletionError {
    let result = result.expect("valid graph returns a completion result envelope");
    assert_eq!(result.outcome(), CompletionOutcome::Error);
    assert!(result.items().is_empty());
    result.error().expect("error outcome has an error").clone()
}

// =============================================================================
// Shell Detection and Registry Tests
// =============================================================================

#[test]
fn test_get_completion_class_supported_shells() {
    assert!(get_completion_class("bash").is_some());
    assert!(get_completion_class("zsh").is_some());
    assert!(get_completion_class("fish").is_some());
}

#[test]
fn test_get_completion_class_unknown_shell() {
    assert!(get_completion_class("powershell").is_none());
    assert!(get_completion_class("cmd").is_none());
    assert!(get_completion_class("").is_none());
}

#[test]
fn test_get_completion_class_case_insensitive() {
    assert!(get_completion_class("BASH").is_some());
    assert!(get_completion_class("Bash").is_some());
    assert!(get_completion_class("bAsH").is_some());
}

#[test]
fn test_list_shells() {
    let shells = list_shells();
    assert!(shells.contains(&"bash"));
    assert!(shells.contains(&"zsh"));
    assert!(shells.contains(&"fish"));
    assert_eq!(shells.len(), 3);
}

// =============================================================================
// Shell Name Tests
// =============================================================================

#[test]
fn test_bash_complete_name() {
    let bash = BashComplete;
    assert_eq!(bash.name(), "bash");
}

#[test]
fn test_zsh_complete_name() {
    let zsh = ZshComplete;
    assert_eq!(zsh.name(), "zsh");
}

#[test]
fn test_fish_complete_name() {
    let fish = FishComplete;
    assert_eq!(fish.name(), "fish");
}

// =============================================================================
// Source Template Tests
// =============================================================================

#[test]
fn test_bash_source_template_structure() {
    let bash = BashComplete;
    let template = bash.source_template();

    // Should contain essential bash completion components
    assert!(template.contains("COMPREPLY"));
    assert!(template.contains("COMP_WORDS"));
    assert!(template.contains("COMP_CWORD"));
    assert!(template.contains("complete"));
}

#[test]
fn test_bash_get_source() {
    let bash = BashComplete;
    let source = bash.get_source("myapp", "_MYAPP_COMPLETE");

    // Placeholders should be replaced
    assert!(source.contains("myapp"));
    assert!(source.contains("_MYAPP_COMPLETE"));
    assert!(source.contains("_myapp_completion"));
    assert!(!source.contains("%(prog_name)s"));
    assert!(!source.contains("%(complete_var)s"));
    assert!(!source.contains("%(complete_func)s"));
}

#[test]
fn test_zsh_source_template_structure() {
    let zsh = ZshComplete;
    let template = zsh.source_template();

    // Should contain essential zsh completion components
    assert!(template.contains("#compdef"));
    assert!(template.contains("compadd"));
    assert!(template.contains("_describe"));
}

#[test]
fn test_zsh_get_source() {
    let zsh = ZshComplete;
    let source = zsh.get_source("myapp", "_MYAPP_COMPLETE");

    assert!(source.contains("#compdef myapp"));
    assert!(source.contains("_MYAPP_COMPLETE"));
}

#[test]
fn test_fish_source_template_structure() {
    let fish = FishComplete;
    let template = fish.source_template();

    // Should contain essential fish completion components
    assert!(template.contains("function"));
    assert!(template.contains("complete -c"));
    assert!(template.contains("commandline"));
}

#[test]
fn test_fish_get_source() {
    let fish = FishComplete;
    let source = fish.get_source("myapp", "_MYAPP_COMPLETE");

    assert!(source.contains("_MYAPP_COMPLETE"));
    assert!(source.contains("complete -c myapp"));
}

#[test]
fn test_prog_name_with_dashes() {
    let bash = BashComplete;
    let source = bash.get_source("my-cli-app", "_MY_CLI_APP_COMPLETE");

    // Function name should use underscores, not dashes
    assert!(source.contains("_my_cli_app_completion"));
    // But the prog name should remain as-is in certain places
    assert!(source.contains("my-cli-app"));
}

// =============================================================================
// Completion Formatting Tests
// =============================================================================

#[test]
fn test_bash_format_completion_plain() {
    let bash = BashComplete;
    let item = CompletionItem::new("--help");

    assert_eq!(bash.format_completion(&item), "plain,--help");
}

#[test]
fn test_bash_format_completion_with_help() {
    let bash = BashComplete;
    let item = CompletionItem::new("--name").with_help("Specify name");

    // Bash includes type + value (help is not included on bash output)
    assert_eq!(bash.format_completion(&item), "plain,--name");
}

#[test]
fn test_zsh_format_completion_plain() {
    let zsh = ZshComplete;
    let item = CompletionItem::new("--help");

    assert_eq!(zsh.format_completion(&item), "plain\n--help\n_");
}

#[test]
fn test_zsh_format_completion_with_help() {
    let zsh = ZshComplete;
    let item = CompletionItem::new("--name").with_help("Specify name");

    assert_eq!(zsh.format_completion(&item), "plain\n--name\nSpecify name");
}

#[test]
fn test_fish_format_completion_plain() {
    let fish = FishComplete;
    let item = CompletionItem::new("--help");

    // Fish uses type,value format
    assert_eq!(fish.format_completion(&item), "plain,--help");
}

#[test]
fn test_fish_format_completion_file_type() {
    let fish = FishComplete;
    let item = CompletionItem::with_type("path", "file");

    assert_eq!(fish.format_completion(&item), "file,path");
}

#[test]
fn test_fish_format_completion_dir_type() {
    let fish = FishComplete;
    let item = CompletionItem::with_type("path", "dir");

    assert_eq!(fish.format_completion(&item), "dir,path");
}

// =============================================================================
// Completion Generation Tests
// =============================================================================

#[test]
fn test_get_completions_help_option() {
    let cmd = Command::new("test").build();
    let completions = get_completions(&cmd, "test", &[], "");

    // Should always have --help
    assert!(completions.iter().any(|c| c.value == "--help"));
}

#[test]
fn test_get_completions_custom_options() {
    let cmd = Command::new("test")
        .option(ClickOption::new(&["--name", "-n"]).help("The name").build())
        .option(
            ClickOption::new(&["--verbose", "-v"])
                .flag("true")
                .help("Be verbose")
                .build(),
        )
        .build();

    let completions = get_completions(&cmd, "test", &[], "--");

    assert!(completions.iter().any(|c| c.value == "--name"));
    assert!(completions.iter().any(|c| c.value == "--verbose"));
    assert!(completions.iter().any(|c| c.value == "--help"));
}

#[test]
fn test_get_completions_short_options() {
    let cmd = Command::new("test")
        .option(ClickOption::new(&["--name", "-n"]).help("The name").build())
        .build();

    let completions = get_completions(&cmd, "test", &[], "-");

    assert!(completions.iter().any(|c| c.value == "-n"));
}

#[test]
fn test_get_completions_option_value_custom_callback() {
    let cmd = Command::new("test")
        .option(
            ClickOption::new(&["--user"])
                .shell_complete(|_ctx, incomplete| {
                    Ok(["alice", "bob", "charlie"]
                        .into_iter()
                        .filter(|name| name.starts_with(incomplete))
                        .map(CompletionItem::new)
                        .collect())
                })
                .build(),
        )
        .build();

    let completions = get_completions(&cmd, "test", &["--user".to_string()], "a");
    assert_eq!(completions.len(), 1);
    assert_eq!(completions[0].value, "alice");
}

#[test]
fn test_get_completions_option_value_inline_assignment() {
    let cmd = Command::new("test")
        .option(
            ClickOption::new(&["--user"])
                .shell_complete(|_ctx, incomplete| {
                    Ok(["alice", "bob"]
                        .into_iter()
                        .filter(|name| name.starts_with(incomplete))
                        .map(CompletionItem::new)
                        .collect())
                })
                .build(),
        )
        .build();

    let completions = get_completions(&cmd, "test", &[], "--user=a");
    assert_eq!(completions.len(), 1);
    assert_eq!(completions[0].value, "--user=alice");
}

#[test]
fn test_get_completions_option_value_from_type() {
    let cmd = Command::new("test")
        .option(
            ClickOption::new(&["--mode"])
                .type_(Choice::new(vec!["fast", "full", "safe"]))
                .build(),
        )
        .build();

    let completions = get_completions(&cmd, "test", &["--mode".to_string()], "f");
    assert!(completions.iter().any(|c| c.value == "fast"));
    assert!(completions.iter().any(|c| c.value == "full"));
    assert!(!completions.iter().any(|c| c.value == "safe"));
}

#[test]
fn test_complete_choices_helper() {
    let complete = click::complete::choices(&["alpha", "beta", "gamma"]);
    let ctx = click::ContextBuilder::new().build();
    let out = complete(&ctx, "a").expect("infallible choices");
    assert!(out.iter().any(|item| item.value == "alpha"));
    assert!(out.iter().any(|item| item.value == "beta"));
}

#[test]
fn test_complete_choices_with_help_helper() {
    let complete = click::complete::choices_with_help(&[("bob", "butcher"), ("alice", "baker")]);
    let ctx = click::ContextBuilder::new().build();
    let out = complete(&ctx, "bak").expect("infallible choices");
    assert_eq!(out.len(), 1);
    assert_eq!(out[0].value, "alice");
    assert_eq!(out[0].help.as_deref(), Some("baker"));
}

#[test]
fn test_get_completions_subcommands() {
    let group = Group::new("cli")
        .command(Command::new("init").help("Initialize").build())
        .command(Command::new("build").help("Build").build())
        .command(Command::new("deploy").help("Deploy").build())
        .build();

    let completions = get_completions(&group, "cli", &[], "");

    assert!(completions.iter().any(|c| c.value == "init"));
    assert!(completions.iter().any(|c| c.value == "build"));
    assert!(completions.iter().any(|c| c.value == "deploy"));
}

#[test]
fn test_get_completions_subcommand_prefix_filter() {
    let group = Group::new("cli")
        .command(Command::new("init").build())
        .command(Command::new("install").build())
        .command(Command::new("build").build())
        .build();

    let completions = get_completions(&group, "cli", &[], "in");

    assert!(completions.iter().any(|c| c.value == "init"));
    assert!(completions.iter().any(|c| c.value == "install"));
    assert!(!completions.iter().any(|c| c.value == "build"));
}

#[test]
fn test_get_completions_subcommand_with_help() {
    let group = Group::new("cli")
        .command(
            Command::new("init")
                .short_help("Initialize the project")
                .build(),
        )
        .build();

    let completions = get_completions(&group, "cli", &[], "");

    let init = completions.iter().find(|c| c.value == "init").unwrap();
    assert!(init.help.is_some());
    assert!(init.help.as_ref().unwrap().contains("Initialize"));
}

#[test]
fn test_get_completions_nested_subcommand() {
    let sub_group = Group::new("db")
        .command(Command::new("migrate").build())
        .command(Command::new("seed").build())
        .build();

    let main_group = Group::new("cli").command(sub_group).build();

    // Complete at top level
    let completions = get_completions(&main_group, "cli", &[], "");
    assert!(completions.iter().any(|c| c.value == "db"));

    // Complete within subgroup
    let completions = get_completions(&main_group, "cli", &["db".to_string()], "");
    assert!(completions.iter().any(|c| c.value == "migrate"));
    assert!(completions.iter().any(|c| c.value == "seed"));
}

// =============================================================================
// Completion Option Tests
// =============================================================================

#[test]
fn test_make_completion_option() {
    let opt = make_completion_option("_MYAPP_COMPLETE");
    assert_eq!(opt.complete_var, "_MYAPP_COMPLETE");
}

#[test]
fn test_completion_option_not_requested() {
    std::env::remove_var("_TEST_COMPLETE_VAR");

    let opt = make_completion_option("_TEST_COMPLETE_VAR");
    assert!(!opt.is_completion_requested());
    assert!(opt.get_completion_shell().is_none());
    assert!(!opt.is_source_request());
}

#[test]
fn test_completion_option_requested() {
    std::env::set_var("_TEST_COMPLETE_VAR2", "bash_complete");

    let opt = make_completion_option("_TEST_COMPLETE_VAR2");
    assert!(opt.is_completion_requested());
    assert_eq!(opt.get_completion_shell(), Some("bash".to_string()));
    assert!(!opt.is_source_request());

    std::env::remove_var("_TEST_COMPLETE_VAR2");
}

#[test]
fn test_completion_option_source_request() {
    std::env::set_var("_TEST_COMPLETE_VAR3", "zsh_source");

    let opt = make_completion_option("_TEST_COMPLETE_VAR3");
    assert!(opt.is_completion_requested());
    assert_eq!(opt.get_completion_shell(), Some("zsh".to_string()));
    assert!(opt.is_source_request());

    std::env::remove_var("_TEST_COMPLETE_VAR3");
}

// =============================================================================
// CompletionArgs Tests
// =============================================================================

#[test]
fn test_completion_args_default() {
    let args = CompletionArgs::default();
    assert!(args.args.is_empty());
    assert!(args.incomplete.is_empty());
}

// =============================================================================
// Edge Case Tests
// =============================================================================

#[test]
fn test_completions_empty_command() {
    let cmd = Command::new("empty").build();
    let completions = get_completions(&cmd, "empty", &[], "");

    // Should still have help
    assert!(completions.iter().any(|c| c.value == "--help"));
}

#[test]
fn test_completions_omit_hidden_options_from_discovery() {
    let cmd = Command::new("test")
        .option(
            ClickOption::new(&["--visible"])
                .help("Visible option")
                .build(),
        )
        .option(
            ClickOption::new(&["--hidden"])
                .help("Hidden option")
                .hidden()
                .build(),
        )
        .build();

    let completions = get_completions(&cmd, "test", &[], "--");

    assert!(completions.iter().any(|c| c.value == "--visible"));
    assert!(!completions.iter().any(|c| c.value == "--hidden"));
}

#[test]
fn test_completions_no_matching_prefix() {
    let group = Group::new("cli")
        .command(Command::new("build").build())
        .command(Command::new("test").build())
        .build();

    let completions = get_completions(&group, "cli", &[], "xyz");

    // No subcommands should match
    let subcommand_completions: Vec<_> = completions
        .iter()
        .filter(|c| !c.value.starts_with('-'))
        .collect();
    assert!(subcommand_completions.is_empty());
}

#[test]
fn test_completions_exact_match_prefix() {
    let group = Group::new("cli")
        .command(Command::new("build").build())
        .command(Command::new("builder").build())
        .build();

    let completions = get_completions(&group, "cli", &[], "build");

    assert!(completions.iter().any(|c| c.value == "build"));
    assert!(completions.iter().any(|c| c.value == "builder"));
}

#[test]
fn structured_completion_uses_closed_environment_and_click_values() {
    std::env::set_var("AMBIENT_CANARY", "must-not-leak");
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--mode"])
                .type_(Choice::new(["fast", "safe"]))
                .build(),
        )
        .option(
            ClickOption::new(&["--user"])
                .shell_complete(|ctx, incomplete| {
                    assert_eq!(
                        ctx.get_param("mode"),
                        Some(&ClickValue::String("fast".to_owned()))
                    );
                    assert_eq!(ctx.environment().get("VISIBLE"), Some("alice"));
                    assert_eq!(ctx.environment().get("AMBIENT_CANARY"), None);
                    Ok(["alice", "bob"]
                        .into_iter()
                        .filter(|candidate| candidate.starts_with(incomplete))
                        .map(CompletionItem::new)
                        .collect())
                })
                .build(),
        )
        .build();
    let environment =
        ClickEnvironment::from_pairs([("VISIBLE", "alice")]).expect("valid environment");
    let request =
        StructuredCompletionRequest::new("test", vec!["--mode".to_owned(), "fast".to_owned()])
            .incomplete("--user=a")
            .environment(environment);

    let result = request.complete(&command).expect("structured completion");
    std::env::remove_var("AMBIENT_CANARY");
    assert_eq!(
        *result.target(),
        CompletionTarget::OptionValue {
            parameter_id: 2,
            value_index: 0,
        }
    );
    assert_eq!(result.items().len(), 1);
    assert_eq!(result.items()[0].value(), "--user=alice");
    assert_eq!(result.items()[0].kind(), CompletionKind::Plain);
    assert_eq!(result.items()[0].source(), CompletionSource::Callback);
    assert_eq!(result.items()[0].command_node_id(), 1);
    assert_eq!(result.items()[0].parameter_id(), Some(2));
}

#[derive(Debug)]
struct CompletionFilesystem;

impl FilesystemHost for CompletionFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        Err(FilesystemHostError::NotFound)
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        Ok(logical_path.to_owned())
    }

    fn read_dir(&self, logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        assert_eq!(logical_path, "/workspace/src");
        Ok(DirectoryListing::complete(vec![
            DirectoryEntry {
                name: "zeta.rs".to_owned(),
                kind: FileKind::File,
            },
            DirectoryEntry {
                name: "alpha".to_owned(),
                kind: FileKind::Directory,
            },
            DirectoryEntry {
                name: "aardvark.rs".to_owned(),
                kind: FileKind::File,
            },
        ]))
    }
}

#[test]
fn structured_path_completion_uses_logical_cwd_and_owned_sorted_host_results() {
    let command = Command::new("test")
        .argument(Argument::new("path").type_(PathType::new()).build())
        .build();
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).expect("valid cwd");
    let request = StructuredCompletionRequest::new("test", Vec::new())
        .incomplete("src/a")
        .logical_cwd(cwd, PathFlavor::Posix)
        .host(InvocationHost::none().with_filesystem(Arc::new(CompletionFilesystem)));

    let result = request.complete(&command).expect("path completion");
    assert_eq!(
        result
            .items()
            .iter()
            .map(|item| item.value())
            .collect::<Vec<_>>(),
        vec!["src/aardvark.rs", "src/alpha"]
    );
    assert_eq!(result.items()[0].kind(), CompletionKind::File);
    assert_eq!(result.items()[1].kind(), CompletionKind::Directory);
    assert!(result
        .items()
        .iter()
        .all(|item| item.parameter_id() == Some(1)));
}

#[test]
fn structured_completion_copies_canonical_graph_ids_and_hides_discovery() {
    let hidden = Command::new("secret").hidden().build();
    let visible = Command::new("visible")
        .option(ClickOption::new(&["--value"]).build())
        .build();
    let group = Group::new("cli").command(hidden).command(visible).build();
    let index = index_command_graph(&group);
    let visible_registration = index
        .registrations()
        .iter()
        .find(|registration| registration.name == "visible")
        .expect("visible registration");

    let top = StructuredCompletionRequest::new("cli", Vec::new())
        .complete(&group)
        .expect("top-level completion");
    assert!(!top.items().iter().any(|item| item.value() == "secret"));
    let visible_item = top
        .items()
        .iter()
        .find(|item| item.value() == "visible")
        .expect("visible completion");
    assert_eq!(
        visible_item.command_node_id(),
        visible_registration.target_id.get()
    );
    assert_eq!(
        visible_item.registration_id(),
        Some(visible_registration.id.get())
    );

    let nested = StructuredCompletionRequest::new("cli", vec!["visible".to_owned()])
        .incomplete("--")
        .complete(&group)
        .expect("nested completion");
    assert_eq!(
        nested.registration_path(),
        vec![visible_registration.id.get()]
    );
    assert_eq!(
        nested.active_command_node_id(),
        Some(visible_registration.target_id.get())
    );
    assert!(nested.items().iter().any(|item| item.value() == "--value"));
}

#[test]
fn complete_env_vars_reads_only_the_context_environment_in_canonical_order() {
    let environment = ClickEnvironment::from_pairs([
        ("Z_VISIBLE", "last"),
        ("A_VISIBLE", "first"),
        ("IGNORED", "no"),
    ])
    .expect("valid environment");
    let context = click::ContextBuilder::new()
        .environment(environment)
        .build();

    let items = click::complete::env_vars(&context, "visible").expect("environment completion");
    assert_eq!(
        items
            .iter()
            .map(|item| item.value.as_str())
            .collect::<Vec<_>>(),
        vec!["A_VISIBLE", "Z_VISIBLE"]
    );
}

#[test]
fn legacy_completion_adapter_snapshots_ambient_environment() {
    const CANARY: &str = "CLICK_RS_LEGACY_COMPLETION_AMBIENT_CANARY_7F93";
    std::env::set_var(CANARY, "visible");
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--environment"])
                .shell_complete(click::complete::env_vars)
                .build(),
        )
        .build();
    let items = get_completions(
        &command,
        "test",
        &["--environment".to_owned()],
        "CLICK_RS_LEGACY_COMPLETION_AMBIENT",
    );
    std::env::remove_var(CANARY);

    assert!(items.iter().any(|item| item.value == CANARY));
}

#[test]
fn structured_completion_parses_root_options_before_nested_commands() {
    let child = Command::new("child")
        .option(
            ClickOption::new(&["--choice"])
                .type_(Choice::new(["alpha", "beta"]))
                .build(),
        )
        .build();
    let group = Group::new("cli")
        .option(ClickOption::new(&["--profile"]).build())
        .command(child)
        .build();
    let request = StructuredCompletionRequest::new(
        "cli",
        vec![
            "--profile".to_owned(),
            "local".to_owned(),
            "child".to_owned(),
            "--choice".to_owned(),
        ],
    )
    .incomplete("a");

    let result = request.complete(&group).expect("nested completion");
    assert_eq!(result.items().len(), 1);
    assert_eq!(result.items()[0].value(), "alpha");
    assert_eq!(result.registration_path().len(), 1);
}

#[test]
fn structured_completion_contains_callback_panics_and_discards_items() {
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .shell_complete(
                    |_, _| -> Result<Vec<CompletionItem>, CompletionProviderError> {
                        panic!("completion canary")
                    },
                )
                .build(),
        )
        .build();
    let request = StructuredCompletionRequest::new("test", vec!["--value".to_owned()]);

    assert_eq!(
        completion_error(request.complete(&command)),
        CompletionError::CallbackPanicked
    );
}

#[test]
fn structured_completion_rejects_item_limit_overflow_without_partial_results() {
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .shell_complete(|_, _| {
                    Ok(vec![CompletionItem::new("one"), CompletionItem::new("two")])
                })
                .build(),
        )
        .build();
    let request = StructuredCompletionRequest::new("test", vec!["--value".to_owned()])
        .limits(CompletionLimits::default().with_max_items(1));

    assert_eq!(
        completion_error(request.complete(&command)),
        CompletionError::LimitExceeded("item count")
    );
}

#[test]
fn structured_completion_rejects_diagnostic_limit_plus_one() {
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--mode"])
                .type_(Choice::new(["fast", "safe"]))
                .build(),
        )
        .build();
    let exact_limit = StructuredCompletionRequest::new(
        "test",
        vec!["--mode".to_owned(), "invalid-one".to_owned()],
    )
    .limits(CompletionLimits::default().with_max_diagnostics(1));
    let exact_result = exact_limit
        .complete(&command)
        .expect("one diagnostic fits the configured limit");
    assert_eq!(exact_result.diagnostics().len(), 1);

    let over_limit = StructuredCompletionRequest::new(
        "test",
        vec![
            "--mode".to_owned(),
            "invalid-one".to_owned(),
            "--mode".to_owned(),
            "invalid-two".to_owned(),
        ],
    )
    .limits(CompletionLimits::default().with_max_diagnostics(1));

    assert_eq!(
        completion_error(over_limit.complete(&command)),
        CompletionError::LimitExceeded("diagnostic count")
    );
}

#[test]
fn structured_completion_aggregates_diagnostics_across_command_segments() {
    let child = Command::new("child")
        .option(
            ClickOption::new(&["--child-mode"])
                .type_(Choice::new(["fast"]))
                .build(),
        )
        .build();
    let group = Group::new("cli")
        .option(
            ClickOption::new(&["--root-mode"])
                .type_(Choice::new(["safe"]))
                .build(),
        )
        .command(child)
        .build();
    let request = StructuredCompletionRequest::new(
        "cli",
        vec![
            "--root-mode".to_owned(),
            "invalid-root".to_owned(),
            "child".to_owned(),
            "--child-mode".to_owned(),
            "invalid-child".to_owned(),
        ],
    )
    .limits(CompletionLimits::default().with_max_diagnostics(1));

    assert_eq!(
        completion_error(request.complete(&group)),
        CompletionError::LimitExceeded("diagnostic count")
    );
}

#[test]
fn structured_completion_copies_composite_argument_value_for_later_callback() {
    let command = Command::new("test")
        .argument(
            Argument::new("pair")
                .type_(TupleType::new(["string", "int"]).expect("valid tuple descriptor"))
                .build(),
        )
        .argument(
            Argument::new("target")
                .shell_complete(|context, _| {
                    assert_eq!(
                        context.get_param("pair"),
                        Some(&ClickValue::Tuple(vec![
                            ClickValue::String("alice".to_owned()),
                            ClickValue::I64(42),
                        ]))
                    );
                    Ok(vec![CompletionItem::new("observed")])
                })
                .build(),
        )
        .build();
    let result =
        StructuredCompletionRequest::new("test", vec!["alice".to_owned(), "42".to_owned()])
            .complete(&command)
            .expect("tuple is available to later completion");

    assert_eq!(result.item_count(), 1);
    assert_eq!(result.item(0).map(|item| item.value()), Some("observed"));
}

#[test]
fn structured_completion_accumulates_repeated_multiple_option_values() {
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--tag"])
                .multiple()
                .type_(Choice::new(["red", "blue"]))
                .build(),
        )
        .option(
            ClickOption::new(&["--target"])
                .shell_complete(|ctx, _| {
                    assert_eq!(
                        ctx.get_param("tag"),
                        Some(&ClickValue::List(vec![
                            ClickValue::String("red".to_owned()),
                            ClickValue::String("blue".to_owned()),
                        ]))
                    );
                    Ok(vec![CompletionItem::new("seen")])
                })
                .build(),
        )
        .build();
    let request = StructuredCompletionRequest::new(
        "test",
        vec![
            "--tag".to_owned(),
            "red".to_owned(),
            "--tag".to_owned(),
            "blue".to_owned(),
            "--target".to_owned(),
        ],
    );

    let result = request.complete(&command).expect("completion succeeds");
    assert_eq!(result.items().len(), 1);
    assert_eq!(result.items()[0].value(), "seen");
}

#[test]
fn structured_completion_stable_wire_codes_and_accessors() {
    assert_eq!(CompletionKind::Plain.wire_value(), 1);
    assert_eq!(CompletionKind::File.wire_value(), 2);
    assert_eq!(CompletionKind::Directory.wire_value(), 3);
    assert_eq!(CompletionSource::BuiltIn.wire_value(), 1);
    assert_eq!(CompletionSource::Callback.wire_value(), 4);
    assert_eq!(
        CompletionError::LimitExceeded("test").code().wire_value(),
        8
    );

    let target = CompletionTarget::OptionValue {
        parameter_id: 9,
        value_index: 2,
    };
    assert_eq!(target.kind().wire_value(), 3);
    assert_eq!(target.command_node_id(), None);
    assert_eq!(target.parameter_id(), Some(9));
    assert_eq!(target.value_index(), Some(2));
}

#[test]
fn structured_completion_request_hard_boundaries_and_owned_accessors() {
    let limits = CompletionLimits::default()
        .with_max_items(CompletionLimits::HARD_MAX_ITEMS)
        .with_max_result_bytes(CompletionLimits::HARD_MAX_RESULT_BYTES)
        .with_max_diagnostics(CompletionLimits::HARD_MAX_DIAGNOSTICS)
        .with_max_filesystem_entries(CompletionLimits::HARD_MAX_FILESYSTEM_ENTRIES)
        .validate()
        .expect("exact hard maxima are valid");
    assert_eq!(limits.max_items(), CompletionLimits::HARD_MAX_ITEMS);
    assert_eq!(
        limits.max_filesystem_entries(),
        CompletionLimits::HARD_MAX_FILESYSTEM_ENTRIES
    );
    assert_eq!(
        CompletionLimits::default()
            .with_max_items(CompletionLimits::HARD_MAX_ITEMS + 1)
            .validate(),
        Err(CompletionError::LimitExceeded(
            "configured completion hard maximum"
        ))
    );

    let program_name = "p".repeat(click::completion::COMPLETION_HARD_MAX_PROGRAM_NAME_BYTES);
    let environment = ClickEnvironment::from_pairs([("KEY", "value")]).expect("environment");
    let exact = StructuredCompletionRequest::new(program_name.clone(), vec!["arg".to_owned()])
        .incomplete("fragment")
        .environment(environment)
        .invocation_limits(InvocationLimits::HARD)
        .limits(limits);
    exact.validate().expect("exact program-name maximum fits");
    assert_eq!(exact.program_name(), program_name);
    assert_eq!(exact.args_before_cursor(), &["arg".to_owned()]);
    assert_eq!(exact.incomplete_text(), "fragment");
    assert_eq!(exact.environment_map().get("KEY"), Some("value"));
    assert_eq!(exact.completion_limits(), limits);
    assert_eq!(exact.shared_invocation_limits(), InvocationLimits::HARD);

    let over = StructuredCompletionRequest::new(format!("{program_name}p"), Vec::new());
    assert_eq!(
        over.validate(),
        Err(CompletionError::LimitExceeded("program name byte"))
    );
    assert_eq!(
        StructuredCompletionRequest::new("", Vec::new()).validate(),
        Err(CompletionError::InvalidRequest(
            "program name must be non-empty".to_owned()
        ))
    );
}

#[test]
fn structured_completion_rejects_malformed_callback_kind() {
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .shell_complete(|_, _| Ok(vec![CompletionItem::with_type("value", "socket")]))
                .build(),
        )
        .build();
    let request = StructuredCompletionRequest::new("test", vec!["--value".to_owned()]);

    let error = completion_error(request.complete(&command));
    assert_eq!(
        error.code(),
        click::completion::CompletionErrorCode::MalformedItem
    );
    assert!(error.detail().is_some_and(|detail| detail.contains("kind")));
}

#[test]
fn structured_completion_preflight_calls_no_callback() {
    let calls = Arc::new(AtomicUsize::new(0));
    let host_calls = Arc::new(AtomicUsize::new(0));
    let callback_calls = Arc::clone(&calls);
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .shell_complete(move |_, _| {
                    callback_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(vec![CompletionItem::new("should-not-run")])
                })
                .build(),
        )
        .build();
    let request = StructuredCompletionRequest::new("x".repeat(64 * 1024 + 1), vec![])
        .incomplete("--value=")
        .host(
            InvocationHost::none().with_filesystem(Arc::new(DeniedCompletionFilesystem {
                calls: Arc::clone(&host_calls),
            })),
        );

    let error = completion_error(request.complete(&command));
    assert_eq!(
        error.code(),
        click::completion::CompletionErrorCode::LimitExceeded
    );
    assert_eq!(calls.load(Ordering::SeqCst), 0);
    assert_eq!(host_calls.load(Ordering::SeqCst), 0);
}

#[derive(Debug)]
struct DeniedCompletionFilesystem {
    calls: Arc<AtomicUsize>,
}

impl FilesystemHost for DeniedCompletionFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        Err(FilesystemHostError::NotFound)
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        Ok(logical_path.to_owned())
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        self.calls.fetch_add(1, Ordering::SeqCst);
        Err(FilesystemHostError::Denied {
            stable_code: 73,
            message: "completion denied".to_owned(),
        })
    }
}

#[test]
fn structured_completion_preserves_explicit_host_denial() {
    let calls = Arc::new(AtomicUsize::new(0));
    let command = Command::new("test")
        .argument(Argument::new("path").type_(PathType::new()).build())
        .build();
    let request = StructuredCompletionRequest::new("test", Vec::new())
        .incomplete("a")
        .host(
            InvocationHost::none().with_filesystem(Arc::new(DeniedCompletionFilesystem {
                calls: Arc::clone(&calls),
            })),
        );

    let error = completion_error(request.complete(&command));
    assert_eq!(
        error.code(),
        click::completion::CompletionErrorCode::FilesystemDenied
    );
    assert_eq!(error.host_stable_code(), Some(73));
    assert_eq!(error.detail(), Some("completion denied"));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[test]
fn fallible_directory_helper_preserves_typed_denial() {
    let calls = Arc::new(AtomicUsize::new(0));
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--directory"])
                .shell_complete(click::complete::directories)
                .build(),
        )
        .build();
    let request = StructuredCompletionRequest::new("test", vec!["--directory".to_owned()])
        .incomplete("a")
        .host(
            InvocationHost::none().with_filesystem(Arc::new(DeniedCompletionFilesystem {
                calls: Arc::clone(&calls),
            })),
        );

    let error = completion_error(request.complete(&command));
    assert_eq!(
        error.code(),
        click::completion::CompletionErrorCode::FilesystemDenied
    );
    assert_eq!(error.host_stable_code(), Some(73));
    assert_eq!(calls.load(Ordering::SeqCst), 1);
}

#[derive(Debug)]
struct ManyDirectoriesFilesystem;

impl FilesystemHost for ManyDirectoriesFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        Err(FilesystemHostError::NotFound)
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        Ok(logical_path.to_owned())
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        Ok(DirectoryListing::complete(vec![
            DirectoryEntry {
                name: "alpha".to_owned(),
                kind: FileKind::Directory,
            },
            DirectoryEntry {
                name: "beta".to_owned(),
                kind: FileKind::Directory,
            },
        ]))
    }
}

#[derive(Debug)]
struct TruncatedCompletionFilesystem;

impl FilesystemHost for TruncatedCompletionFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        Err(FilesystemHostError::NotFound)
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        Ok(logical_path.to_owned())
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        Ok(DirectoryListing::truncated(vec![DirectoryEntry {
            name: "partial".to_owned(),
            kind: FileKind::Directory,
        }]))
    }
}

#[derive(Debug)]
struct DottedCompletionFilesystem;

impl FilesystemHost for DottedCompletionFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        Err(FilesystemHostError::NotFound)
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        Ok(logical_path.to_owned())
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        Ok(DirectoryListing::complete(vec![
            DirectoryEntry {
                name: ".".to_owned(),
                kind: FileKind::Directory,
            },
            DirectoryEntry {
                name: "..".to_owned(),
                kind: FileKind::Directory,
            },
            DirectoryEntry {
                name: "alpha".to_owned(),
                kind: FileKind::Directory,
            },
        ]))
    }
}

#[test]
fn directory_callback_rejects_dot_entries_without_publishing_items() {
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--directory"])
                .shell_complete(click::complete::directories)
                .build(),
        )
        .build();
    let result = StructuredCompletionRequest::new("test", vec!["--directory".to_owned()])
        .host(InvocationHost::none().with_filesystem(Arc::new(DottedCompletionFilesystem)))
        .complete(&command)
        .expect("completion");

    assert_eq!(result.outcome(), CompletionOutcome::Error);
    assert!(result.items().is_empty());
    assert!(matches!(
        result.error(),
        Some(CompletionError::ProviderFailure { stable_code: 5, message })
            if message.contains("malformed entry")
    ));
}

#[test]
fn structured_completion_rejects_truncated_filesystem_receipts() {
    let command = Command::new("test")
        .argument(Argument::new("path").type_(PathType::new()).build())
        .build();
    let result = StructuredCompletionRequest::new("test", Vec::new())
        .incomplete("p")
        .host(InvocationHost::none().with_filesystem(Arc::new(TruncatedCompletionFilesystem)))
        .complete(&command);

    assert_eq!(
        completion_error(result),
        CompletionError::FilesystemProtocolError {
            message: "read_dir returned a truncated listing".to_owned(),
        }
    );
}

#[test]
fn fallible_directory_helper_applies_request_filesystem_entry_limit() {
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--directory"])
                .shell_complete(click::complete::directories)
                .build(),
        )
        .build();
    let request = StructuredCompletionRequest::new("test", vec!["--directory".to_owned()])
        .incomplete("a")
        .host(InvocationHost::none().with_filesystem(Arc::new(ManyDirectoriesFilesystem)))
        .limits(CompletionLimits::default().with_max_filesystem_entries(1));

    let error = completion_error(request.complete(&command));
    assert_eq!(
        error.code(),
        click::completion::CompletionErrorCode::LimitExceeded
    );
    assert_eq!(error.provider_limit(), Some((2, 1)));
}

#[test]
fn fallible_completion_provider_failure_is_copied() {
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .shell_complete(|_, _| {
                    Err(CompletionProviderError::ProviderFailure {
                        stable_code: 404,
                        message: "provider canary".to_owned(),
                    })
                })
                .build(),
        )
        .build();
    let error = completion_error(
        StructuredCompletionRequest::new("test", vec!["--value".to_owned()]).complete(&command),
    );

    assert_eq!(
        error.code(),
        click::completion::CompletionErrorCode::ProviderFailure
    );
    assert_eq!(error.provider_stable_code(), Some(404));
    assert_eq!(error.detail(), Some("provider canary"));
}

#[derive(Debug)]
struct ErrorCompletionFilesystem(FilesystemHostError);

impl FilesystemHost for ErrorCompletionFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        Err(FilesystemHostError::NotFound)
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        Ok(logical_path.to_owned())
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        Err(self.0.clone())
    }
}

#[derive(Debug)]
struct CancellingErrorCompletionFilesystem {
    cancellation: CompletionCancellationToken,
}

impl FilesystemHost for CancellingErrorCompletionFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        Err(FilesystemHostError::NotFound)
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        Ok(logical_path.to_owned())
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        self.cancellation.cancel();
        Err(FilesystemHostError::Denied {
            stable_code: 91,
            message: "must be discarded".to_owned(),
        })
    }
}

#[derive(Debug)]
struct PanickingCompletionFilesystem;

impl FilesystemHost for PanickingCompletionFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        unreachable!("stat is not used for completion")
    }

    fn canonicalize(&self, _logical_path: &str) -> Result<String, FilesystemHostError> {
        unreachable!("canonicalize is not used for completion")
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        panic!("filesystem host canary")
    }
}

fn complete_with_filesystem_error(error: FilesystemHostError) -> StructuredCompletionResult {
    let command = Command::new("test")
        .argument(Argument::new("path").type_(PathType::new()).build())
        .build();
    let request = StructuredCompletionRequest::new("test", Vec::new())
        .incomplete("a")
        .host(InvocationHost::none().with_filesystem(Arc::new(ErrorCompletionFilesystem(error))));
    request.complete(&command).expect("valid graph")
}

#[test]
fn structured_completion_maps_all_explicit_filesystem_responses() {
    assert_eq!(
        complete_with_filesystem_error(FilesystemHostError::NotFound).item_count(),
        0
    );
    assert_eq!(
        complete_with_filesystem_error(FilesystemHostError::NotDirectory).item_count(),
        0
    );
    let io_result = complete_with_filesystem_error(FilesystemHostError::IoError {
        stable_code: 91,
        message: "disk failure".to_owned(),
    });
    let io_error = io_result.error().expect("I/O error is hard");
    assert_eq!(
        io_error.code(),
        click::completion::CompletionErrorCode::FilesystemIoError
    );
    assert_eq!(io_error.host_stable_code(), Some(91));
    assert_eq!(io_error.detail(), Some("disk failure"));

    assert_eq!(
        CompletionError::from(CompletionProviderError::FilesystemReentryDenied),
        CompletionError::FilesystemReentryDenied
    );
    assert_eq!(
        CompletionError::from(CompletionProviderError::Cancelled),
        CompletionError::Cancelled
    );
}

#[test]
fn structured_completion_maps_filesystem_host_call_budget_exactly() {
    let command = Command::new("test")
        .argument(Argument::new("path").type_(PathType::new()).build())
        .build();
    let invocation_limits = InvocationLimits {
        host_calls: 0,
        ..InvocationLimits::default()
    };
    let result = StructuredCompletionRequest::new("test", Vec::new())
        .incomplete("a")
        .invocation_limits(invocation_limits)
        .host(
            InvocationHost::none().with_filesystem(Arc::new(ErrorCompletionFilesystem(
                FilesystemHostError::NotFound,
            ))),
        )
        .complete(&command)
        .expect("valid graph");

    assert_eq!(result.outcome(), CompletionOutcome::Error);
    assert_eq!(
        result.error(),
        Some(&CompletionError::ExecutionLimitExceeded {
            actual: 1,
            maximum: 0,
        })
    );
    assert_eq!(
        result.error().expect("execution limit").code().wire_value(),
        16
    );
}

#[test]
fn structured_completion_cancellation_wins_over_filesystem_error() {
    let cancellation = CompletionCancellationToken::new();
    let command = Command::new("test")
        .argument(Argument::new("path").type_(PathType::new()).build())
        .build();
    let request = StructuredCompletionRequest::new("test", Vec::new())
        .incomplete("a")
        .cancellation(cancellation.clone())
        .host(InvocationHost::none().with_filesystem(Arc::new(
            CancellingErrorCompletionFilesystem { cancellation },
        )));
    let result = request.complete(&command).expect("valid graph");

    assert_eq!(result.outcome(), CompletionOutcome::Cancelled);
    assert!(result.items().is_empty());
    assert!(result.error().is_none());
}

#[test]
fn structured_completion_contains_filesystem_host_panics() {
    let command = Command::new("test")
        .argument(Argument::new("path").type_(PathType::new()).build())
        .build();
    let request = StructuredCompletionRequest::new("test", Vec::new())
        .incomplete("a")
        .host(InvocationHost::none().with_filesystem(Arc::new(PanickingCompletionFilesystem)));

    assert_eq!(
        completion_error(request.complete(&command)),
        CompletionError::FilesystemHostPanicked
    );
    assert_eq!(
        CompletionError::FilesystemHostPanicked.code().wire_value(),
        9
    );
}

#[test]
fn structured_completion_result_limit_counts_registration_path_and_metadata() {
    let group = Group::new("cli")
        .command(Command::new("child").build())
        .build();
    let root = StructuredCompletionRequest::new("cli", Vec::new())
        .incomplete("no-match")
        .complete(&group)
        .expect("root completion");
    let nested = StructuredCompletionRequest::new("cli", vec!["child".to_owned()])
        .incomplete("no-match")
        .complete(&group)
        .expect("nested completion");
    assert_eq!(
        nested.projected_size_bytes(),
        root.projected_size_bytes() + 8
    );

    let exact = StructuredCompletionRequest::new("cli", vec!["child".to_owned()])
        .incomplete("no-match")
        .limits(CompletionLimits::default().with_max_result_bytes(nested.projected_size_bytes()))
        .complete(&group)
        .expect("exact projected size fits");
    assert_eq!(exact.projected_size_bytes(), nested.projected_size_bytes());

    let over = StructuredCompletionRequest::new("cli", vec!["child".to_owned()])
        .incomplete("no-match")
        .limits(
            CompletionLimits::default().with_max_result_bytes(nested.projected_size_bytes() - 1),
        );
    assert_eq!(
        over.complete(&group),
        Err(CompletionError::LimitExceeded("result byte"))
    );
}

#[test]
fn immutable_graph_supports_concurrent_structured_completion() {
    let command = Arc::new(
        Command::new("test")
            .option(
                ClickOption::new(&["--mode"])
                    .type_(Choice::new(["alpha", "beta"]))
                    .build(),
            )
            .build(),
    );
    let mut threads = Vec::new();
    for _ in 0..8 {
        let command = Arc::clone(&command);
        threads.push(std::thread::spawn(move || {
            StructuredCompletionRequest::new("test", vec!["--mode".to_owned()])
                .incomplete("a")
                .complete(command.as_ref())
                .expect("concurrent completion")
        }));
    }
    let results: Vec<_> = threads
        .into_iter()
        .map(|thread| thread.join().expect("completion thread"))
        .collect();
    assert!(results.iter().all(|result| {
        result.active_command_node_id() == Some(1)
            && result.items().len() == 1
            && result.items()[0].value() == "alpha"
            && result.items()[0].parameter_id() == Some(1)
    }));
}

#[test]
fn structured_completion_applies_parameter_id_default_overrides() {
    let command = Command::new("test")
        .option(ClickOption::new(&["--mode"]).default("static").build())
        .argument(
            Argument::new("target")
                .shell_complete(|context, _| {
                    Ok(vec![CompletionItem::new(
                        context
                            .lookup_default("mode")
                            .and_then(ClickValue::as_str)
                            .unwrap_or("missing"),
                    )])
                })
                .build(),
        )
        .build();
    let parameter_id = index_command_graph(&command).parameters()[0].id.get();

    let result = StructuredCompletionRequest::new("test", Vec::new())
        .default_overrides(vec![ParameterDefaultOverride::Set {
            parameter_id,
            value: ClickValue::String("override".to_owned()),
        }])
        .complete(&command)
        .expect("valid graph");

    assert_eq!(result.outcome(), CompletionOutcome::Completed);
    assert_eq!(result.items()[0].value(), "override");
}

#[test]
fn structured_completion_delete_override_suppresses_static_default() {
    let command = Command::new("test")
        .option(ClickOption::new(&["--mode"]).default("static").build())
        .argument(
            Argument::new("target")
                .shell_complete(|context, _| {
                    Ok(vec![CompletionItem::new(
                        context
                            .lookup_default("mode")
                            .and_then(ClickValue::as_str)
                            .unwrap_or("missing"),
                    )])
                })
                .build(),
        )
        .build();
    let parameter_id = index_command_graph(&command).parameters()[0].id.get();

    let result = StructuredCompletionRequest::new("test", Vec::new())
        .default_overrides(vec![ParameterDefaultOverride::Delete { parameter_id }])
        .complete(&command)
        .expect("valid graph");

    assert_eq!(result.items()[0].value(), "missing");
}

#[test]
fn structured_completion_cancellation_discards_provider_items() {
    let cancellation = CompletionCancellationToken::new();
    let callback_cancellation = cancellation.clone();
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .shell_complete(move |context, _| {
                    assert!(!click::completion::cancellation_requested(context));
                    callback_cancellation.cancel();
                    assert!(click::completion::cancellation_requested(context));
                    Ok(vec![CompletionItem::new("must-not-commit")])
                })
                .build(),
        )
        .build();
    let result = StructuredCompletionRequest::new("test", vec!["--value".to_owned()])
        .cancellation(cancellation)
        .complete(&command)
        .expect("valid graph");

    assert_eq!(result.outcome(), CompletionOutcome::Cancelled);
    assert_ne!(*result.command_graph_fingerprint(), [0; 32]);
    assert!(result.items().is_empty());
    assert!(result.error().is_none());
}

#[test]
fn structured_completion_cancellation_wins_over_callback_error() {
    let cancellation = CompletionCancellationToken::new();
    let callback_cancellation = cancellation.clone();
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .shell_complete(move |_, _| {
                    callback_cancellation.cancel();
                    Err(CompletionProviderError::ProviderFailure {
                        stable_code: 404,
                        message: "must be discarded".to_owned(),
                    })
                })
                .build(),
        )
        .build();
    let result = StructuredCompletionRequest::new("test", vec!["--value".to_owned()])
        .cancellation(cancellation)
        .complete(&command)
        .expect("valid graph");

    assert_eq!(result.outcome(), CompletionOutcome::Cancelled);
    assert!(result.items().is_empty());
    assert!(result.error().is_none());
}

#[derive(Debug)]
struct CancellingErrorConverter {
    cancellation: CompletionCancellationToken,
}

#[derive(Debug)]
struct CancellingPanicConverter {
    cancellation: CompletionCancellationToken,
}

impl TypeConverter for CancellingPanicConverter {
    type Value = String;

    fn name(&self) -> &str {
        "CANCELLING_PANIC"
    }

    fn convert(&self, _value: &str) -> Result<Self::Value, String> {
        unreachable!("structured completion supplies a conversion context")
    }

    fn convert_with_context(
        &self,
        _value: &str,
        _context: TypeConversionContext<'_>,
    ) -> Result<Self::Value, TypeConversionError> {
        self.cancellation.cancel();
        panic!("must be contained and discarded")
    }
}

impl TypeConverter for CancellingErrorConverter {
    type Value = String;

    fn name(&self) -> &str {
        "CANCELLING"
    }

    fn convert(&self, _value: &str) -> Result<Self::Value, String> {
        unreachable!("structured completion supplies a conversion context")
    }

    fn convert_with_context(
        &self,
        _value: &str,
        _context: TypeConversionContext<'_>,
    ) -> Result<Self::Value, TypeConversionError> {
        self.cancellation.cancel();
        Err(TypeConversionError::InvalidValue(
            "must be discarded".to_owned(),
        ))
    }
}

#[test]
fn structured_completion_cancellation_wins_over_converter_error() {
    let cancellation = CompletionCancellationToken::new();
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .custom_type(CancellingErrorConverter {
                    cancellation: cancellation.clone(),
                })
                .build(),
        )
        .build();
    let result =
        StructuredCompletionRequest::new("test", vec!["--value".to_owned(), "bad".to_owned()])
            .incomplete("--")
            .cancellation(cancellation)
            .complete(&command)
            .expect("valid graph");

    assert_eq!(result.outcome(), CompletionOutcome::Cancelled);
    assert!(result.items().is_empty());
    assert!(result.error().is_none());
}

#[test]
fn structured_completion_cancellation_wins_over_converter_panic() {
    let cancellation = CompletionCancellationToken::new();
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .custom_type(CancellingPanicConverter {
                    cancellation: cancellation.clone(),
                })
                .build(),
        )
        .build();
    let result =
        StructuredCompletionRequest::new("test", vec!["--value".to_owned(), "bad".to_owned()])
            .incomplete("--")
            .cancellation(cancellation)
            .complete(&command)
            .expect("valid graph");

    assert_eq!(result.outcome(), CompletionOutcome::Cancelled);
    assert!(result.items().is_empty());
    assert!(result.error().is_none());
}

#[test]
fn structured_completion_pre_cancel_skips_callbacks() {
    let calls = Arc::new(AtomicUsize::new(0));
    let callback_calls = Arc::clone(&calls);
    let command = Command::new("test")
        .option(
            ClickOption::new(&["--value"])
                .shell_complete(move |_, _| {
                    callback_calls.fetch_add(1, Ordering::SeqCst);
                    Ok(vec![CompletionItem::new("must-not-run")])
                })
                .build(),
        )
        .build();
    let cancellation = CompletionCancellationToken::new();
    cancellation.cancel();
    cancellation.cancel();
    let result = StructuredCompletionRequest::new("test", vec!["--value".to_owned()])
        .cancellation(cancellation)
        .complete(&command)
        .expect("valid graph");

    assert_eq!(result.outcome(), CompletionOutcome::Cancelled);
    assert_eq!(calls.load(Ordering::SeqCst), 0);
}

#[test]
fn structured_completion_carries_canonical_graph_fingerprint() {
    let command = Command::new("test").build();
    let expected = click::snapshot::CommandSnapshot::from_command(&command)
        .expect("snapshot")
        .graph_fingerprint();
    let result = StructuredCompletionRequest::new("test", Vec::new())
        .complete(&command)
        .expect("completion");

    assert_ne!(expected, [0; 32]);
    assert_eq!(*result.command_graph_fingerprint(), expected);
}

#[test]
fn structured_completion_rejects_unknown_and_duplicate_default_ids() {
    let command = Command::new("test")
        .option(ClickOption::new(&["--mode"]).build())
        .build();
    let unknown = StructuredCompletionRequest::new("test", Vec::new())
        .default_overrides(vec![ParameterDefaultOverride::Delete { parameter_id: 99 }])
        .complete(&command);
    assert!(matches!(
        completion_error(unknown),
        CompletionError::InvalidRequest(message) if message.contains("not in the command graph")
    ));

    let duplicate = StructuredCompletionRequest::new("test", Vec::new()).default_overrides(vec![
        ParameterDefaultOverride::Delete { parameter_id: 1 },
        ParameterDefaultOverride::Set {
            parameter_id: 1,
            value: ClickValue::Null,
        },
    ]);
    assert!(matches!(
        duplicate.validate(),
        Err(CompletionError::InvalidRequest(message)) if message.contains("must be unique")
    ));

    let oversized = StructuredCompletionRequest::new("test", Vec::new()).default_overrides(vec![
        ParameterDefaultOverride::Set {
            parameter_id: 1,
            value: ClickValue::String("x".repeat(1024 * 1024 + 1)),
        },
    ]);
    assert_eq!(
        oversized.validate(),
        Err(CompletionError::LimitExceeded("one default scalar byte"))
    );
}

#[test]
fn structured_completion_consumes_group_arguments_before_registration() {
    let group = Group::new("cli")
        .argument(Argument::new("scope").build())
        .command(
            Command::new("child")
                .option(ClickOption::new(&["--child-value"]).build())
                .build(),
        )
        .build();
    let result =
        StructuredCompletionRequest::new("cli", vec!["production".to_owned(), "child".to_owned()])
            .incomplete("--child")
            .complete(&group)
            .expect("completion");

    assert_eq!(result.outcome(), CompletionOutcome::Completed);
    assert!(result
        .items()
        .iter()
        .any(|item| item.value() == "--child-value"));
}

#[test]
fn structured_completion_resolves_later_chain_segment() {
    let group = Group::new("cli")
        .chain(true)
        .command(Command::new("one").build())
        .command(
            Command::new("two")
                .option(ClickOption::new(&["--second"]).build())
                .build(),
        )
        .build();
    let result = StructuredCompletionRequest::new("cli", vec!["one".to_owned(), "two".to_owned()])
        .incomplete("--")
        .complete(&group)
        .expect("completion");

    assert_eq!(result.registration_path_len(), 2);
    assert!(result.items().iter().any(|item| item.value() == "--second"));
}

#[test]
fn structured_completion_does_not_chain_plain_group_siblings() {
    let group = Group::new("cli")
        .command(
            Command::new("one")
                .option(ClickOption::new(&["--first"]).build())
                .build(),
        )
        .command(
            Command::new("two")
                .option(ClickOption::new(&["--second"]).build())
                .build(),
        )
        .build();
    let result = StructuredCompletionRequest::new("cli", vec!["one".to_owned(), "two".to_owned()])
        .incomplete("--")
        .complete(&group)
        .expect("completion");

    assert_eq!(result.registration_path_len(), 1);
    assert!(result.items().iter().any(|item| item.value() == "--first"));
    assert!(!result.items().iter().any(|item| item.value() == "--second"));
}

#[test]
fn structured_completion_enforces_context_depth_at_nested_boundary() {
    let group = Group::new("cli")
        .command(Command::new("child").build())
        .build();
    let invocation_limits = InvocationLimits {
        context_depth: 1,
        ..InvocationLimits::default()
    };
    let result = StructuredCompletionRequest::new("cli", vec!["child".to_owned()])
        .invocation_limits(invocation_limits)
        .complete(&group)
        .expect("valid graph");

    assert_eq!(result.outcome(), CompletionOutcome::Error);
    let error = result.error().expect("depth overflow is structured");
    assert_eq!(error.provider_limit(), Some((2, 1)));
}

#[test]
fn structured_completion_suppresses_used_nonrepeatable_options_and_ids_help() {
    let command = Command::new("test")
        .option(ClickOption::new(&["--once"]).build())
        .option(ClickOption::new(&["--many"]).multiple().build())
        .build();
    let result =
        StructuredCompletionRequest::new("test", vec!["--once".to_owned(), "value".to_owned()])
            .incomplete("--")
            .complete(&command)
            .expect("completion");

    assert!(!result.items().iter().any(|item| item.value() == "--once"));
    assert!(result.items().iter().any(|item| item.value() == "--many"));
    let help = result
        .items()
        .iter()
        .find(|item| item.value() == "--help")
        .expect("generated help candidate");
    assert_eq!(
        help.parameter_id(),
        Some((1 << 63) | index_command_graph(&command).root_id().get())
    );
}

#[test]
fn structured_completion_help_ids_are_unique_across_nested_nodes() {
    let group = Group::new("cli")
        .command(Command::new("child").build())
        .build();
    let index = index_command_graph(&group);
    let root_help = StructuredCompletionRequest::new("cli", Vec::new())
        .incomplete("--help")
        .complete(&group)
        .expect("root completion")
        .into_items()
        .into_iter()
        .find(|item| item.value() == "--help")
        .expect("root help")
        .parameter_id()
        .expect("synthetic ID");
    let child_help = StructuredCompletionRequest::new("cli", vec!["child".to_owned()])
        .incomplete("--help")
        .complete(&group)
        .expect("child completion")
        .into_items()
        .into_iter()
        .find(|item| item.value() == "--help")
        .expect("child help")
        .parameter_id()
        .expect("synthetic ID");

    assert_eq!(root_help, (1 << 63) | index.root_id().get());
    assert_eq!(child_help, (1 << 63) | index.nodes()[1].id.get());
    assert_ne!(root_help, child_help);
}
