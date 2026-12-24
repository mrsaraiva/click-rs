//! Owned snapshot data-transfer objects.

use std::collections::HashSet;
use std::error::Error;
use std::fmt;

use crate::group::{
    index_command_graph, CommandGraphIndex, CommandLike, CommandNodeKind, CommandSnapshotMetadata,
    GraphParameterKind,
};
use crate::parameter::Parameter;
use crate::types::ParameterTypeKind;
use crate::value::ClickValue;

/// The kind stored in a snapshot artifact header.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum SnapshotKind {
    /// A finished command graph.
    Command = 1,
    /// One invocation context view.
    Context = 2,
    /// One structured error view.
    Error = 3,
    /// A self-contained renderer-minimal help bundle.
    HelpBundle = 4,
    /// A self-contained renderer-minimal structured-error bundle.
    ErrorBundle = 5,
}

impl SnapshotKind {
    pub(crate) fn from_wire(value: u16) -> Option<Self> {
        match value {
            1 => Some(Self::Command),
            2 => Some(Self::Context),
            3 => Some(Self::Error),
            4 => Some(Self::HelpBundle),
            5 => Some(Self::ErrorBundle),
            _ => None,
        }
    }
}

/// The semantic kind of a command node.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum CommandKind {
    /// A leaf command.
    Command = 1,
    /// A group with child registrations.
    Group = 2,
    /// A resolved command collection.
    Collection = 3,
}

impl CommandKind {
    pub(crate) fn from_wire(value: u16) -> Option<Self> {
        match value {
            1 => Some(Self::Command),
            2 => Some(Self::Group),
            3 => Some(Self::Collection),
            _ => None,
        }
    }
}

/// A command node in stable identifier order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandNodeSnapshot {
    /// Stable, nonzero identifier within this graph.
    pub id: u64,
    /// Whether this node is a command, group, or collection.
    pub kind: CommandKind,
    /// Canonical command name.
    pub name: Option<String>,
    /// Optional help text.
    pub help: Option<String>,
    pub epilog: Option<String>,
    pub short_help: Option<String>,
    pub options_metavar: String,
    pub add_help_option: bool,
    pub no_args_is_help: bool,
    pub hidden: bool,
    pub deprecated_reason: Option<String>,
    pub allow_extra_args: bool,
    pub allow_interspersed_args: bool,
    pub ignore_unknown_options: bool,
    pub has_command_callback: bool,
    pub chain: Option<bool>,
    pub invoke_without_command: Option<bool>,
    pub subcommand_required: Option<bool>,
    pub subcommand_metavar: Option<String>,
    pub has_result_callback: Option<bool>,
    pub collection_source_count: Option<u32>,
}

/// A named registration edge in stable identifier order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistrationSnapshot {
    /// Stable, nonzero registration identifier.
    pub id: u64,
    /// Stable parent node identifier.
    pub parent_id: u64,
    /// Stable target node identifier.
    pub target_id: u64,
    /// Registered command name.
    pub name: String,
    /// Zero-based semantic position within the parent registration list.
    pub display_index: u32,
    /// Whether this registration uses the target's canonical name.
    pub is_canonical: bool,
}

/// Presentation kind of one declared command parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum ParameterKind {
    /// A named option with one or more declared spellings.
    Option = 1,
    /// A positional argument.
    Argument = 2,
}

impl ParameterKind {
    pub(crate) fn from_wire(value: u16) -> Option<Self> {
        match value {
            1 => Some(Self::Option),
            2 => Some(Self::Argument),
            _ => None,
        }
    }
}

/// Bounded presentation data for one declared parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ParameterSnapshot {
    /// Stable, nonzero parameter identifier within this graph.
    pub id: u64,
    /// Stable identifier of the command that declares this parameter.
    pub command_id: u64,
    /// Whether this declaration is an option or positional argument.
    pub kind: ParameterKind,
    /// Zero-based declaration position within the owning command.
    pub declaration_index: u32,
    /// Semantic parameter name used by Click.
    pub name: String,
    /// Declared option spellings in presentation order; empty for arguments.
    pub spellings: Vec<String>,
    /// Optional declared help text.
    pub help: Option<String>,
    /// Whether Click requires a value for this parameter.
    pub required: bool,
    /// Resolved presentation metavar; empty for flag/count options.
    pub metavar: String,
    /// Deterministic presentation label, not an internal converter identity.
    pub type_label: String,
    /// Whether renderers must omit this parameter from presentation.
    pub hidden: bool,
}

/// Stable failure while projecting a live graph into owned presentation data.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotProjectionError;

impl fmt::Display for SnapshotProjectionError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("command graph changed while its snapshot projection was built")
    }
}

impl Error for SnapshotProjectionError {}

/// Minimal finished command-graph projection for the first executable slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CommandSnapshot {
    /// Stable root node identifier.
    pub root_id: u64,
    /// Nodes in ascending identifier order.
    pub nodes: Vec<CommandNodeSnapshot>,
    /// Parameters in ascending identifier and declaration order.
    pub parameters: Vec<ParameterSnapshot>,
    /// Registrations in ascending identifier order.
    pub registrations: Vec<RegistrationSnapshot>,
}

impl CommandSnapshot {
    /// Deterministic graph fingerprint used to bind selectors and bundles.
    pub fn graph_fingerprint(&self) -> [u8; 32] {
        super::codec::command_graph_fingerprint(self)
    }
    fn from_index_and_presentations(
        index: &CommandGraphIndex,
        node_metadata: Vec<CommandSnapshotMetadata>,
        presentations: Vec<ParameterPresentation>,
    ) -> Result<Self, SnapshotProjectionError> {
        if index.parameters().len() != presentations.len()
            || index.nodes().len() != node_metadata.len()
        {
            return Err(SnapshotProjectionError);
        }
        let parameters = index
            .parameters()
            .iter()
            .zip(presentations)
            .map(|(descriptor, presentation)| {
                let kind = match descriptor.kind {
                    GraphParameterKind::Option => ParameterKind::Option,
                    GraphParameterKind::Argument => ParameterKind::Argument,
                };
                if descriptor.name != presentation.name || kind != presentation.kind {
                    return Err(SnapshotProjectionError);
                }
                Ok(ParameterSnapshot {
                    id: descriptor.id.get(),
                    command_id: descriptor.command_id.get(),
                    kind,
                    declaration_index: presentation.declaration_index,
                    name: presentation.name,
                    spellings: presentation.spellings,
                    help: presentation.help,
                    required: presentation.required,
                    metavar: presentation.metavar,
                    type_label: presentation.type_label,
                    hidden: presentation.hidden,
                })
            })
            .collect::<Result<Vec<_>, _>>()?;
        Ok(Self {
            root_id: index.root_id().get(),
            nodes: index
                .nodes()
                .iter()
                .zip(node_metadata)
                .map(|(node, metadata)| {
                    if node.name != metadata.canonical_name {
                        return Err(SnapshotProjectionError);
                    }
                    Ok(CommandNodeSnapshot {
                        id: node.id.get(),
                        kind: match node.kind {
                            CommandNodeKind::Command => CommandKind::Command,
                            CommandNodeKind::Group => CommandKind::Group,
                            CommandNodeKind::Collection => CommandKind::Collection,
                        },
                        name: metadata.canonical_name,
                        help: metadata.help,
                        epilog: metadata.epilog,
                        short_help: metadata.short_help,
                        options_metavar: metadata.options_metavar,
                        add_help_option: metadata.add_help_option,
                        no_args_is_help: metadata.no_args_is_help,
                        hidden: metadata.hidden,
                        deprecated_reason: metadata.deprecated,
                        allow_extra_args: metadata.allow_extra_args,
                        allow_interspersed_args: metadata.allow_interspersed_args,
                        ignore_unknown_options: metadata.ignore_unknown_options,
                        has_command_callback: metadata.has_command_callback,
                        chain: metadata.chain,
                        invoke_without_command: metadata.invoke_without_command,
                        subcommand_required: metadata.subcommand_required,
                        subcommand_metavar: metadata.subcommand_metavar,
                        has_result_callback: metadata.has_result_callback,
                        collection_source_count: metadata.collection_source_count,
                    })
                })
                .collect::<Result<Vec<_>, SnapshotProjectionError>>()?,
            parameters,
            registrations: index
                .registrations()
                .iter()
                .map(|registration| {
                    let display_index = index
                        .registrations()
                        .iter()
                        .take_while(|candidate| candidate.id != registration.id)
                        .filter(|candidate| candidate.parent_id == registration.parent_id)
                        .count();
                    let target_name = index
                        .nodes()
                        .iter()
                        .find(|node| node.id == registration.target_id)
                        .and_then(|node| node.name.as_deref());
                    Ok(RegistrationSnapshot {
                        id: registration.id.get(),
                        parent_id: registration.parent_id.get(),
                        target_id: registration.target_id.get(),
                        name: registration.name.clone(),
                        display_index: u32::try_from(display_index)
                            .map_err(|_| SnapshotProjectionError)?,
                        is_canonical: target_name == Some(registration.name.as_str()),
                    })
                })
                .collect::<Result<Vec<_>, SnapshotProjectionError>>()?,
        })
    }

    /// Build and copy the deterministic stable index of a live finished graph.
    /// The returned snapshot owns all of its data and retains no command handle.
    pub fn from_command(command: &dyn CommandLike) -> Result<Self, SnapshotProjectionError> {
        let index = index_command_graph(command);
        let node_metadata = collect_node_metadata(command);
        let presentations = collect_parameter_presentations(command)?;
        Self::from_index_and_presentations(&index, node_metadata, presentations)
    }
}

fn collect_node_metadata(root: &dyn CommandLike) -> Vec<CommandSnapshotMetadata> {
    fn visit(
        command: &dyn CommandLike,
        seen: &mut HashSet<[u8; 16]>,
        output: &mut Vec<CommandSnapshotMetadata>,
    ) {
        if !seen.insert(command.definition_identity()) {
            return;
        }
        output.push(command.snapshot_metadata());
        for registration in command.declared_registrations() {
            visit(registration.command, seen, output);
        }
    }
    let mut output = Vec::new();
    visit(root, &mut HashSet::new(), &mut output);
    output
}

struct ParameterPresentation {
    kind: ParameterKind,
    declaration_index: u32,
    name: String,
    spellings: Vec<String>,
    help: Option<String>,
    required: bool,
    metavar: String,
    type_label: String,
    hidden: bool,
}

fn collect_parameter_presentations(
    root: &dyn CommandLike,
) -> Result<Vec<ParameterPresentation>, SnapshotProjectionError> {
    fn visit(
        command: &dyn CommandLike,
        seen: &mut HashSet<[u8; 16]>,
        output: &mut Vec<ParameterPresentation>,
    ) -> Result<(), SnapshotProjectionError> {
        if !seen.insert(command.definition_identity()) {
            return Ok(());
        }

        let declaration = command.declared_command();
        for (declaration_index, option) in declaration.options.iter().enumerate() {
            let metavar = if option.is_flag || option.count {
                String::new()
            } else {
                option.get_metavar().unwrap_or_default()
            };
            let type_label = if option.is_bool_flag {
                "boolean".to_owned()
            } else if option.count {
                "integer".to_owned()
            } else if option.is_flag {
                "flag".to_owned()
            } else {
                metavar.clone()
            };
            output.push(ParameterPresentation {
                kind: ParameterKind::Option,
                declaration_index: u32::try_from(declaration_index)
                    .map_err(|_| SnapshotProjectionError)?,
                name: option.name().to_owned(),
                spellings: option.short.iter().chain(&option.long).cloned().collect(),
                help: option.help().map(str::to_owned),
                required: option.required(),
                metavar,
                type_label,
                hidden: option.hidden(),
            });
        }
        let first_argument = declaration.options.len();
        for (argument_index, argument) in declaration.arguments.iter().enumerate() {
            output.push(ParameterPresentation {
                kind: ParameterKind::Argument,
                declaration_index: u32::try_from(
                    first_argument
                        .checked_add(argument_index)
                        .ok_or(SnapshotProjectionError)?,
                )
                .map_err(|_| SnapshotProjectionError)?,
                name: argument.name().to_owned(),
                spellings: Vec::new(),
                help: argument.help().map(str::to_owned),
                required: argument.required(),
                metavar: argument.make_metavar(),
                type_label: argument.type_converter().name().to_owned(),
                hidden: argument.hidden(),
            });
        }

        for registration in command.declared_registrations() {
            visit(registration.command, seen, output)?;
        }
        Ok(())
    }

    let mut seen = HashSet::new();
    let mut output = Vec::new();
    visit(root, &mut seen, &mut output)?;
    Ok(output)
}

/// Minimal invocation-context projection for the first executable slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ContextSnapshot {
    /// Stable, nonzero context identifier.
    pub context_id: u64,
    /// Stable command node identifier, when the context is graph-bound.
    pub command_id: Option<u64>,
    /// Click-computed command path.
    pub command_path: String,
    /// Parsed parameter values in semantic parameter order.
    pub parameters: Vec<NamedValueSnapshot>,
    /// Unconsumed UTF-8 arguments in semantic order.
    pub remaining_args: Vec<String>,
}

/// An ordered named semantic value in a context snapshot.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct NamedValueSnapshot {
    /// Semantic parameter or metadata name.
    pub name: String,
    /// Closed Click semantic value.
    pub value: ClickValue,
}

/// Minimal structured-error projection for the first executable slice.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorSnapshot {
    /// Stable semantic error kind.
    pub kind: u32,
    /// Process-independent requested exit status.
    pub exit_code: i32,
    /// Authoritative default display text.
    pub display_text: String,
    /// Click-computed command path, when available.
    pub command_path: Option<String>,
    pub family: u16,
    pub semantic_message: Option<String>,
    /// Stable graph-local parameter identity, when retained by the failure.
    pub parameter_id: Option<u64>,
    pub parameter_name: Option<String>,
    pub parameter_hints: Vec<String>,
    pub parameter_kind: Option<u16>,
    pub option_name: Option<String>,
    pub suggestions: Vec<String>,
    /// Ordered command-token byte spans within the UTF-8 suggestion strings.
    pub suggestion_command_spans: Vec<SuggestionCommandSpan>,
    pub path: Option<String>,
    /// Stable host-operation code, when the failure arose from a host call.
    pub host_operation: Option<u32>,
    /// Stable callback-family code, when callback identity is relevant.
    pub callback_family: Option<u32>,
    pub retryable: bool,
    /// Stable host cause code, when supplied by the host protocol.
    pub stable_host_cause: Option<u32>,
    /// Stable invocation-limit kind.
    pub limit_kind: Option<u32>,
    /// Stable cancellation safe-point code.
    pub cancellation_stage: Option<u16>,
    /// Actual bounded count for a limit failure.
    pub limit_actual: Option<u64>,
    /// Maximum bounded count for a limit failure.
    pub limit_maximum: Option<u64>,
    /// Stable limit name for diagnostics and independent decoders.
    pub limit_name: Option<String>,
    /// Graph fingerprint required whenever this error carries graph-local IDs.
    pub graph_fingerprint: Option<[u8; 32]>,
    /// Cleanup/execution failures in their original occurrence order.
    pub secondary: Vec<ErrorSnapshot>,
    /// Successful/control-flow outcome suppressed by this failure.
    pub suppressed_outcome: Option<ErrorSuppressedOutcome>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ErrorSuppressedOutcome {
    Completed,
    HelpRequested,
    ExplicitExit(i32),
}

impl ErrorSnapshot {
    pub fn new(kind: u32, family: u16, exit_code: i32, display_text: impl Into<String>) -> Self {
        Self {
            kind,
            family,
            exit_code,
            display_text: display_text.into(),
            command_path: None,
            semantic_message: None,
            parameter_id: None,
            parameter_name: None,
            parameter_hints: Vec::new(),
            parameter_kind: None,
            option_name: None,
            suggestions: Vec::new(),
            suggestion_command_spans: Vec::new(),
            path: None,
            host_operation: None,
            callback_family: None,
            retryable: false,
            stable_host_cause: None,
            limit_kind: None,
            cancellation_stage: None,
            limit_actual: None,
            limit_maximum: None,
            limit_name: None,
            graph_fingerprint: None,
            secondary: Vec::new(),
            suppressed_outcome: None,
        }
    }
}

/// One exact UTF-8 byte range styled as a command inside an error suggestion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SuggestionCommandSpan {
    pub suggestion_index: u32,
    pub byte_start: u32,
    pub byte_end: u32,
}

/// Renderer operation bound into a bundle and its copied receipt.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum RenderOperationRole {
    CommandHelp = 1,
    GroupHelp = 2,
    CollectionHelp = 3,
    StructuredError = 4,
}

impl RenderOperationRole {
    pub(crate) fn from_wire(value: u16) -> Option<Self> {
        match value {
            1 => Some(Self::CommandHelp),
            2 => Some(Self::GroupHelp),
            3 => Some(Self::CollectionHelp),
            4 => Some(Self::StructuredError),
            _ => None,
        }
    }
}

/// Explicit renderer console authority. No field is inferred from the process.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderContextView {
    pub active_context_id: u64,
    pub command_path: String,
    pub terminal_width: u32,
    pub terminal_height: u32,
    pub maximum_content_width: Option<u32>,
    pub terminal_capability_bits: u64,
    pub color_policy: u16,
    pub show_default_policy: u16,
    pub help_option_names: Vec<String>,
    pub parameter_sources: Vec<RenderParameterSource>,
}

/// Renderer-safe parameter source; it carries identity, never a value.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderParameterSource {
    pub parameter_id: Option<u64>,
    pub parameter_name: String,
    /// COMMAND_LINE=1, ENVIRONMENT=2, DEFAULT_MAP=3, PROMPT=4, DEFAULT=5.
    pub source: u16,
}

/// Value-free stable identity of one graph node.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderNodeIdentity {
    pub id: u64,
    pub kind: CommandKind,
}

/// Value-free stable identity of one graph parameter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderParameterIdentity {
    pub id: u64,
    pub owner_node_id: u64,
    pub kind: ParameterKind,
}

/// Value-free stable identity of one registration edge.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderRegistrationIdentity {
    pub id: u64,
    pub parent_node_id: u64,
    pub target_node_id: u64,
}

/// Whole-graph reference index used only for stable selector validation.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderGraphIndex {
    pub nodes: Vec<RenderNodeIdentity>,
    pub parameters: Vec<RenderParameterIdentity>,
    pub registrations: Vec<RenderRegistrationIdentity>,
    pub maximum_node_id: u64,
    pub maximum_parameter_id: u64,
    pub maximum_registration_id: u64,
    pub graph_feature_bits: u64,
}

/// Redacted renderer-only parameter record. It contains no `ClickValue`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderParameter {
    pub id: u64,
    pub kind: ParameterKind,
    pub display_index: u32,
    pub name: String,
    pub long_spellings: Vec<OptionSpelling>,
    pub short_spellings: Vec<OptionSpelling>,
    pub display_label: String,
    pub display_metavar: Option<String>,
    pub display_help: String,
    pub required: bool,
    pub deprecated_reason: Option<String>,
    pub default_disposition: DefaultDisplayDisposition,
    pub default_display_text: Option<String>,
    pub environment_names: Vec<String>,
    pub is_flag: Option<bool>,
    pub is_bool_flag: Option<bool>,
    pub count_mode: Option<bool>,
    pub prompt_text: Option<String>,
    pub confirmation_prompt: Option<bool>,
    pub hide_input: Option<bool>,
    pub synthetic_help_option: bool,
    pub effective_show_environment: bool,
    pub has_exact_secondary_branch_value: Option<bool>,
    pub range_display: Option<RangeDisplay>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum SpellingBranch {
    Primary = 1,
    Secondary = 2,
}

impl SpellingBranch {
    pub(crate) fn from_wire(value: u16) -> Option<Self> {
        match value {
            1 => Some(Self::Primary),
            2 => Some(Self::Secondary),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OptionSpelling {
    pub spelling: String,
    pub branch: SpellingBranch,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum DefaultDisplayDisposition {
    None = 1,
    Visible = 2,
    Redacted = 3,
}

impl DefaultDisplayDisposition {
    pub(crate) fn from_wire(value: u16) -> Option<Self> {
        match value {
            1 => Some(Self::None),
            2 => Some(Self::Visible),
            3 => Some(Self::Redacted),
            _ => None,
        }
    }
}

/// Canonical Click-computed numeric range presentation (record 23).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RangeDisplay {
    pub numeric_kind: u16,
    pub minimum_bound_kind: u16,
    pub minimum_text: Option<String>,
    pub maximum_bound_kind: u16,
    pub maximum_text: Option<String>,
    pub canonical_fragment: String,
}

/// Renderer-only registration record in effective display order.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderRegistration {
    pub id: u64,
    pub target_node_id: u64,
    pub registered_name: String,
    pub canonical_name: String,
    pub aliases: Vec<String>,
    pub short_help: String,
    pub deprecated_reason: Option<String>,
    pub display_index: u32,
}

/// Click-computed presentation of one command target.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RenderCommandView {
    pub target_node_id: u64,
    pub kind: CommandKind,
    pub target_registration_id: Option<u64>,
    pub canonical_name: Option<String>,
    pub command_path: String,
    pub usage: String,
    pub help: Option<String>,
    pub epilog: Option<String>,
    pub short_help: Option<String>,
    pub deprecated_reason: Option<String>,
    pub effective_parameters: Vec<RenderParameter>,
    pub effective_registrations: Vec<RenderRegistration>,
    pub graph_feature_bits: u64,
}

/// CSB `HELP_BUNDLE` semantic DTO.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HelpBundle {
    pub command: RenderCommandView,
    pub context: RenderContextView,
    pub graph_fingerprint: [u8; 32],
    pub target_node_id: u64,
    pub target_registration_id: Option<u64>,
    pub render_request_id: u64,
    pub graph_index: RenderGraphIndex,
    pub operation_role: RenderOperationRole,
}

/// Stable renderer class for a structured error.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum RenderErrorClass {
    Usage = 1,
    Validation = 2,
    Abort = 3,
    Callback = 4,
    Host = 5,
    Panic = 6,
    ExplicitExit = 7,
    Cleanup = 8,
}

impl RenderErrorClass {
    pub(crate) fn from_wire(value: u16) -> Option<Self> {
        match value {
            1 => Some(Self::Usage),
            2 => Some(Self::Validation),
            3 => Some(Self::Abort),
            4 => Some(Self::Callback),
            5 => Some(Self::Host),
            6 => Some(Self::Panic),
            7 => Some(Self::ExplicitExit),
            8 => Some(Self::Cleanup),
            _ => None,
        }
    }
}

/// CSB `ERROR_BUNDLE` semantic DTO. Error text is already safely redacted.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ErrorBundle {
    pub error: ErrorSnapshot,
    pub command: Option<RenderCommandView>,
    pub context: RenderContextView,
    pub graph_fingerprint: [u8; 32],
    pub target_node_id: Option<u64>,
    pub target_registration_id: Option<u64>,
    pub render_class: RenderErrorClass,
    pub render_request_id: u64,
    pub operation_role: RenderOperationRole,
}

/// Output channel owned by one unresolved renderer insertion.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u16)]
pub enum RenderChannel {
    Stdout = 1,
    Stderr = 2,
}

/// Exact result-local location at which renderer bytes replace a typed slot.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct RenderInsertion {
    pub slot_id: u64,
    pub event_sequence: u64,
    pub channel: RenderChannel,
}

/// Copied non-pointer consistency receipt for one invocation bundle.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotArtifactReceipt {
    pub render_request_id: u64,
    pub required_operation_role: RenderOperationRole,
    pub snapshot_kind: SnapshotKind,
    pub schema_major: u16,
    pub schema_minor: u16,
    pub feature_flags: u32,
    pub artifact_length: u64,
    pub artifact_sha256: [u8; 32],
    pub graph_fingerprint: [u8; 32],
}

const GRAPH_FEATURE_CONTAINS_COLLECTION: u64 = 1;

fn project_graph(snapshot: &CommandSnapshot) -> RenderGraphIndex {
    let graph_feature_bits = if snapshot
        .nodes
        .iter()
        .any(|node| node.kind == CommandKind::Collection)
    {
        GRAPH_FEATURE_CONTAINS_COLLECTION
    } else {
        0
    };
    RenderGraphIndex {
        nodes: snapshot
            .nodes
            .iter()
            .map(|node| RenderNodeIdentity {
                id: node.id,
                kind: node.kind,
            })
            .collect(),
        parameters: snapshot
            .parameters
            .iter()
            .map(|parameter| RenderParameterIdentity {
                id: parameter.id,
                owner_node_id: parameter.command_id,
                kind: parameter.kind,
            })
            .collect(),
        registrations: snapshot
            .registrations
            .iter()
            .map(|registration| RenderRegistrationIdentity {
                id: registration.id,
                parent_node_id: registration.parent_id,
                target_node_id: registration.target_id,
            })
            .collect(),
        maximum_node_id: snapshot.nodes.last().map_or(0, |item| item.id),
        maximum_parameter_id: snapshot.parameters.last().map_or(0, |item| item.id),
        maximum_registration_id: snapshot.registrations.last().map_or(0, |item| item.id),
        graph_feature_bits,
    }
}

fn range_display(kind: &ParameterTypeKind, count_mode: bool) -> Option<RangeDisplay> {
    let (numeric_kind, minimum_bound_kind, minimum_text, maximum_bound_kind, maximum_text) =
        match kind {
            ParameterTypeKind::IntRange {
                min,
                max,
                min_open,
                max_open,
                ..
            } if !(count_mode && *min == Some(0) && !*min_open && max.is_none()) => (
                1,
                if min.is_none() {
                    1
                } else if *min_open {
                    3
                } else {
                    2
                },
                min.map(|value| value.to_string()),
                if max.is_none() {
                    1
                } else if *max_open {
                    3
                } else {
                    2
                },
                max.map(|value| value.to_string()),
            ),
            ParameterTypeKind::FloatRange {
                min,
                max,
                min_open,
                max_open,
                ..
            } => (
                2,
                if min.is_none() {
                    1
                } else if *min_open {
                    3
                } else {
                    2
                },
                min.map(|value| super::codec::canonical_float_text_for_projection(value.get())),
                if max.is_none() {
                    1
                } else if *max_open {
                    3
                } else {
                    2
                },
                max.map(|value| super::codec::canonical_float_text_for_projection(value.get())),
            ),
            _ => return None,
        };
    let fragment = match (
        minimum_bound_kind,
        minimum_text.as_deref(),
        maximum_bound_kind,
        maximum_text.as_deref(),
    ) {
        (1, None, 1, None) => {
            if numeric_kind == 1 {
                "any integer".to_owned()
            } else {
                "any float".to_owned()
            }
        }
        (1, None, 2, Some(maximum)) => format!("x<={maximum}"),
        (1, None, 3, Some(maximum)) => format!("x<{maximum}"),
        (2, Some(minimum), 1, None) => format!("x>={minimum}"),
        (3, Some(minimum), 1, None) => format!("x>{minimum}"),
        (2, Some(minimum), 2, Some(maximum)) => format!("{minimum}<=x<={maximum}"),
        (2, Some(minimum), 3, Some(maximum)) => format!("{minimum}<=x<{maximum}"),
        (3, Some(minimum), 2, Some(maximum)) => format!("{minimum}<x<={maximum}"),
        (3, Some(minimum), 3, Some(maximum)) => format!("{minimum}<x<{maximum}"),
        _ => return None,
    };
    Some(RangeDisplay {
        numeric_kind,
        minimum_bound_kind,
        minimum_text,
        maximum_bound_kind,
        maximum_text,
        canonical_fragment: fragment,
    })
}

fn collect_render_parameters(
    root: &dyn CommandLike,
    snapshot: &CommandSnapshot,
    show_default_policy: u16,
) -> Result<Vec<RenderParameter>, SnapshotProjectionError> {
    fn visit(
        command: &dyn CommandLike,
        seen: &mut HashSet<[u8; 16]>,
        output: &mut Vec<RenderParameter>,
        show_default_policy: u16,
    ) -> Result<(), SnapshotProjectionError> {
        if !seen.insert(command.definition_identity()) {
            return Ok(());
        }
        let declaration = command.declared_command();
        for option in &declaration.options {
            let descriptor = option
                .type_converter()
                .descriptor()
                .map_err(|_| SnapshotProjectionError)?;
            let hidden_default = option.hide_input && option.default.is_some();
            let (default_disposition, default_display_text) = if hidden_default {
                (
                    DefaultDisplayDisposition::Redacted,
                    Some("[redacted]".to_owned()),
                )
            } else if match show_default_policy {
                1 => false,
                2 => true,
                _ => option.show_default,
            } {
                match &option.default {
                    Some(value) => (DefaultDisplayDisposition::Visible, Some(value.clone())),
                    None => (DefaultDisplayDisposition::None, None),
                }
            } else {
                (DefaultDisplayDisposition::None, None)
            };
            let mut display_help = option.help().unwrap_or_default().to_owned();
            let mut extras = Vec::new();
            if option.show_envvar {
                if let Some(names) = option.envvar() {
                    extras.push(format!("env var: {}", names.join(", ")));
                }
            }
            if let Some(text) = &default_display_text {
                if !text.is_empty() {
                    extras.push(format!("default: {text}"));
                }
            }
            if option.required() {
                extras.push("required".to_owned());
            }
            if !extras.is_empty() {
                let suffix = extras.join("; ");
                if display_help.is_empty() {
                    display_help = format!("[{suffix}]");
                } else {
                    display_help = format!("{display_help}  [{suffix}]");
                }
            }
            output.push(RenderParameter {
                id: 0,
                kind: ParameterKind::Option,
                display_index: 0,
                name: option.name().to_owned(),
                long_spellings: option
                    .long
                    .iter()
                    .map(|spelling| OptionSpelling {
                        spelling: spelling.clone(),
                        branch: SpellingBranch::Primary,
                    })
                    .collect(),
                short_spellings: option
                    .short
                    .iter()
                    .map(|spelling| OptionSpelling {
                        spelling: spelling.clone(),
                        branch: SpellingBranch::Primary,
                    })
                    .collect(),
                display_label: option.opts_string(),
                display_metavar: (!option.is_flag && !option.count)
                    .then(|| option.get_metavar())
                    .flatten(),
                display_help,
                required: option.required(),
                deprecated_reason: option
                    .config
                    .deprecated
                    .as_ref()
                    .map(|value| value.message.clone().unwrap_or_default()),
                default_disposition,
                default_display_text,
                environment_names: option.envvar().unwrap_or(&[]).to_vec(),
                is_flag: Some(option.is_flag),
                is_bool_flag: Some(option.is_bool_flag),
                count_mode: Some(option.count),
                prompt_text: option.prompt.clone(),
                confirmation_prompt: Some(option.confirmation_prompt),
                hide_input: Some(option.hide_input),
                synthetic_help_option: false,
                effective_show_environment: option.show_envvar,
                has_exact_secondary_branch_value: Some(option.secondary_value.is_some()),
                range_display: range_display(descriptor.kind(), option.count),
            });
        }
        for argument in &declaration.arguments {
            let descriptor = argument
                .type_converter()
                .descriptor()
                .map_err(|_| SnapshotProjectionError)?;
            output.push(RenderParameter {
                id: 0,
                kind: ParameterKind::Argument,
                display_index: 0,
                name: argument.name().to_owned(),
                long_spellings: Vec::new(),
                short_spellings: Vec::new(),
                display_label: argument.make_metavar(),
                display_metavar: Some(argument.make_metavar()),
                display_help: argument.help().unwrap_or_default().to_owned(),
                required: argument.required(),
                deprecated_reason: argument
                    .config
                    .deprecated
                    .as_ref()
                    .map(|value| value.message.clone().unwrap_or_default()),
                default_disposition: if show_default_policy == 2
                    && argument.default_value().is_some()
                {
                    DefaultDisplayDisposition::Visible
                } else {
                    DefaultDisplayDisposition::None
                },
                default_display_text: if show_default_policy == 2 {
                    argument.default_value().map(str::to_owned)
                } else {
                    None
                },
                environment_names: argument.envvar().unwrap_or(&[]).to_vec(),
                is_flag: None,
                is_bool_flag: None,
                count_mode: None,
                prompt_text: None,
                confirmation_prompt: None,
                hide_input: None,
                synthetic_help_option: false,
                effective_show_environment: false,
                has_exact_secondary_branch_value: None,
                range_display: range_display(descriptor.kind(), false),
            });
        }
        for registration in command.declared_registrations() {
            visit(registration.command, seen, output, show_default_policy)?;
        }
        Ok(())
    }

    let mut output = Vec::new();
    visit(root, &mut HashSet::new(), &mut output, show_default_policy)?;
    if output.len() != snapshot.parameters.len() {
        return Err(SnapshotProjectionError);
    }
    for (parameter, identity) in output.iter_mut().zip(&snapshot.parameters) {
        if parameter.kind != identity.kind || parameter.name != identity.name {
            return Err(SnapshotProjectionError);
        }
        parameter.id = identity.id;
    }
    Ok(output)
}

fn project_command_view(
    snapshot: &CommandSnapshot,
    render_parameters: &[RenderParameter],
    target_node_id: u64,
    target_registration_id: Option<u64>,
    usage: String,
    command_path: String,
) -> Result<RenderCommandView, SnapshotProjectionError> {
    let node = snapshot
        .nodes
        .iter()
        .find(|node| node.id == target_node_id)
        .ok_or(SnapshotProjectionError)?;
    let parameters = render_parameters
        .iter()
        .filter(|parameter| {
            snapshot
                .parameters
                .iter()
                .find(|identity| identity.id == parameter.id)
                .is_some_and(|identity| identity.command_id == target_node_id && !identity.hidden)
        })
        .enumerate()
        .map(|(display_index, parameter)| {
            let mut parameter = parameter.clone();
            parameter.display_index = display_index as u32;
            parameter
        })
        .collect();
    let mut seen_targets = HashSet::new();
    let registrations = snapshot
        .registrations
        .iter()
        .filter(|registration| registration.parent_id == target_node_id)
        .filter(|registration| {
            snapshot
                .nodes
                .iter()
                .find(|node| node.id == registration.target_id)
                .is_some_and(|node| !node.hidden)
        })
        .filter(|registration| seen_targets.insert(registration.target_id))
        .enumerate()
        .map(|(display_index, first_registration)| {
            let target = snapshot
                .nodes
                .iter()
                .find(|node| node.id == first_registration.target_id)
                .ok_or(SnapshotProjectionError)?;
            let siblings = snapshot
                .registrations
                .iter()
                .filter(|registration| {
                    registration.parent_id == target_node_id
                        && registration.target_id == first_registration.target_id
                })
                .collect::<Vec<_>>();
            let registration = target
                .name
                .as_deref()
                .and_then(|name| {
                    siblings
                        .iter()
                        .find(|registration| registration.name == name)
                })
                .copied()
                .unwrap_or(first_registration);
            let mut aliases = siblings
                .iter()
                .filter(|candidate| candidate.id != registration.id)
                .map(|candidate| candidate.name.clone())
                .collect::<Vec<_>>();
            aliases.sort();
            aliases.dedup();
            let short_help = target.short_help.clone().unwrap_or_else(|| {
                target
                    .help
                    .as_deref()
                    .unwrap_or_default()
                    .lines()
                    .next()
                    .unwrap_or_default()
                    .split('.')
                    .next()
                    .unwrap_or_default()
                    .trim()
                    .to_owned()
            });
            Ok(RenderRegistration {
                id: registration.id,
                target_node_id: registration.target_id,
                registered_name: registration.name.clone(),
                canonical_name: target
                    .name
                    .clone()
                    .unwrap_or_else(|| registration.name.clone()),
                aliases,
                short_help,
                deprecated_reason: target.deprecated_reason.clone(),
                display_index: display_index as u32,
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    if let Some(registration_id) = target_registration_id {
        let registration = snapshot
            .registrations
            .iter()
            .find(|registration| registration.id == registration_id)
            .ok_or(SnapshotProjectionError)?;
        if registration.target_id != target_node_id {
            return Err(SnapshotProjectionError);
        }
    }
    let graph = project_graph(snapshot);
    Ok(RenderCommandView {
        target_node_id,
        kind: node.kind,
        target_registration_id,
        canonical_name: node.name.clone(),
        command_path,
        usage,
        help: node.help.clone(),
        epilog: node.epilog.clone(),
        short_help: node.short_help.clone(),
        deprecated_reason: node.deprecated_reason.clone(),
        effective_parameters: parameters,
        effective_registrations: registrations,
        graph_feature_bits: graph.graph_feature_bits,
    })
}

impl HelpBundle {
    /// Project a finished graph and exact Click help outcome into redacted renderer input.
    pub fn project(
        command: &dyn CommandLike,
        target_node_id: u64,
        target_registration_id: Option<u64>,
        exact_usage: String,
        context: RenderContextView,
        render_request_id: u64,
    ) -> Result<Self, SnapshotProjectionError> {
        if render_request_id == 0 {
            return Err(SnapshotProjectionError);
        }
        let snapshot = CommandSnapshot::from_command(command)?;
        let render_parameters =
            collect_render_parameters(command, &snapshot, context.show_default_policy)?;
        let graph_index = project_graph(&snapshot);
        let fingerprint = snapshot.graph_fingerprint();
        let view = project_command_view(
            &snapshot,
            &render_parameters,
            target_node_id,
            target_registration_id,
            exact_usage,
            context.command_path.clone(),
        )?;
        let role = match view.kind {
            CommandKind::Command => RenderOperationRole::CommandHelp,
            CommandKind::Group => RenderOperationRole::GroupHelp,
            CommandKind::Collection => RenderOperationRole::CollectionHelp,
        };
        Ok(Self {
            target_registration_id: view.target_registration_id,
            command: view,
            context,
            graph_fingerprint: fingerprint,
            target_node_id,
            render_request_id,
            graph_index,
            operation_role: role,
        })
    }
}

impl ErrorBundle {
    /// Project one structured error into a self-contained redacted renderer bundle.
    pub fn project(
        command: &dyn CommandLike,
        mut error: ErrorSnapshot,
        target_node_id: Option<u64>,
        target_registration_id: Option<u64>,
        exact_usage: String,
        context: RenderContextView,
        render_request_id: u64,
    ) -> Result<Self, SnapshotProjectionError> {
        if render_request_id == 0 {
            return Err(SnapshotProjectionError);
        }
        // Renderer bundles never copy token/path/host detail without an
        // explicit sensitivity classification.
        // Render bundles therefore use the conservative canonical redaction
        // instead of copying potentially secret argv/prompt/host text.
        fn redact(error: &mut ErrorSnapshot) {
            error.display_text = "Error".to_owned();
            error.semantic_message = None;
            error.parameter_hints.clear();
            error.option_name = None;
            error.path = None;
            for secondary in &mut error.secondary {
                redact(secondary);
            }
        }
        redact(&mut error);
        let snapshot = CommandSnapshot::from_command(command)?;
        let render_parameters =
            collect_render_parameters(command, &snapshot, context.show_default_policy)?;
        let graph_fingerprint = snapshot.graph_fingerprint();
        fn bind_graph(error: &mut ErrorSnapshot, fingerprint: [u8; 32]) {
            error.graph_fingerprint = Some(fingerprint);
            for secondary in &mut error.secondary {
                bind_graph(secondary, fingerprint);
            }
        }
        bind_graph(&mut error, graph_fingerprint);
        let target_node_id = target_node_id.or(Some(snapshot.root_id));
        let command_view = project_command_view(
            &snapshot,
            &render_parameters,
            target_node_id.ok_or(SnapshotProjectionError)?,
            target_registration_id,
            exact_usage,
            context.command_path.clone(),
        )?;
        let render_class = match error.kind {
            1000..=1099 => RenderErrorClass::Usage,
            1100..=1199 => RenderErrorClass::Validation,
            1200..=1299 => RenderErrorClass::Abort,
            1300..=1399 => RenderErrorClass::Host,
            1400..=1499 => RenderErrorClass::Callback,
            1503 => RenderErrorClass::Panic,
            _ => RenderErrorClass::Cleanup,
        };
        Ok(Self {
            error,
            target_registration_id,
            command: Some(command_view),
            context,
            graph_fingerprint,
            target_node_id,
            render_class,
            render_request_id,
            operation_role: RenderOperationRole::StructuredError,
        })
    }
}

/// One decoded snapshot document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum SnapshotDocument {
    /// A command-graph snapshot.
    Command(CommandSnapshot),
    /// An invocation-context snapshot.
    Context(ContextSnapshot),
    /// A structured-error snapshot.
    Error(ErrorSnapshot),
    /// A self-contained renderer-minimal help bundle.
    HelpBundle(HelpBundle),
    /// A self-contained renderer-minimal error bundle.
    ErrorBundle(Box<ErrorBundle>),
}

impl SnapshotDocument {
    /// Return the artifact kind for this document.
    pub fn kind(&self) -> SnapshotKind {
        match self {
            Self::Command(_) => SnapshotKind::Command,
            Self::Context(_) => SnapshotKind::Context,
            Self::Error(_) => SnapshotKind::Error,
            Self::HelpBundle(_) => SnapshotKind::HelpBundle,
            Self::ErrorBundle(_) => SnapshotKind::ErrorBundle,
        }
    }
}
