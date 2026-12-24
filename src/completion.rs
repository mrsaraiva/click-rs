//! Shell completion support for click-rs.
//!
//! [`complete_structured`] is the shell-neutral entry point. It uses only the
//! environment, logical cwd, filesystem capability, and limits copied into its
//! [`StructuredCompletionRequest`]; it never consults or mutates process-global
//! state and never writes output.
//!
//! The Bash, Zsh, and Fish APIs in the "ambient shell adapters" section are
//! deliberately separate legacy conveniences. They decode process environment
//! variables and [`shell_complete`] writes formatted records to process stdout.
//!
//! # Reference
//!
//! Based on Python Click's `shell_completion.py`.
//!
//! # Example
//!
//! ```no_run
//! use click::completion::{get_completion_class, shell_complete};
//! use click::command::Command;
//!
//! let cmd = Command::new("myapp").build();
//!
//! // Generate completion script for bash
//! if let Some(completer) = get_completion_class("bash") {
//!     let script = completer.source_template();
//!     println!("{}", script.replace("%(prog_name)s", "myapp"));
//! }
//! ```

use std::collections::{HashMap, HashSet};
use std::env;
use std::fmt;
use std::fs;
use std::io::{self, Write};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use crate::command::Command;
use crate::context::ContextBuilder;
use crate::group::{
    index_command_graph, CommandGraphIndex, CommandLike, CommandNodeId, CommandNodeKind,
    GraphParameterKind,
};
use crate::host::{
    ClickEnvironment, DirectoryEntry, DirectoryListing, DirectoryListingCompleteness, FileKind,
    FileMetadata, FilesystemHost, FilesystemHostError, InvocationCancellation, InvocationHost,
    InvocationLimits, LogicalCwd, PathFlavor, TerminalProfile,
};
use crate::output::OutputRecorder;
use crate::parameter::{Nargs, Parameter};
use crate::snapshot::CommandSnapshot;
use crate::types::{
    CompletionItem, CompletionProviderError, TypeConversionContext, TypeConversionError,
};
use crate::utils::split_arg_string;
use crate::value::ClickValue;

/// Finite resource policy for one structured completion call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CompletionLimits {
    max_items: usize,
    max_result_bytes: usize,
    max_diagnostics: usize,
    max_filesystem_entries: usize,
}

impl Default for CompletionLimits {
    fn default() -> Self {
        Self {
            max_items: 256,
            max_result_bytes: 1024 * 1024,
            max_diagnostics: 64,
            max_filesystem_entries: 4_096,
        }
    }
}

impl CompletionLimits {
    pub const HARD_MAX_ITEMS: usize = 4_096;
    pub const HARD_MAX_RESULT_BYTES: usize = 16 * 1024 * 1024;
    pub const HARD_MAX_DIAGNOSTICS: usize = 256;
    pub const HARD_MAX_FILESYSTEM_ENTRIES: usize = 65_536;

    pub const fn max_items(self) -> usize {
        self.max_items
    }

    pub const fn max_result_bytes(self) -> usize {
        self.max_result_bytes
    }

    pub const fn max_diagnostics(self) -> usize {
        self.max_diagnostics
    }

    pub const fn max_filesystem_entries(self) -> usize {
        self.max_filesystem_entries
    }

    pub const fn with_max_items(mut self, maximum: usize) -> Self {
        self.max_items = maximum;
        self
    }

    pub const fn with_max_result_bytes(mut self, maximum: usize) -> Self {
        self.max_result_bytes = maximum;
        self
    }

    pub const fn with_max_diagnostics(mut self, maximum: usize) -> Self {
        self.max_diagnostics = maximum;
        self
    }

    pub const fn with_max_filesystem_entries(mut self, maximum: usize) -> Self {
        self.max_filesystem_entries = maximum;
        self
    }

    pub fn validate(self) -> Result<Self, CompletionError> {
        validate_completion_limits(self)?;
        Ok(self)
    }
}

pub const COMPLETION_HARD_MAX_PROGRAM_NAME_BYTES: usize = 64 * 1024;
pub const COMPLETION_HARD_MAX_ARGS: usize = 65_536;
pub const COMPLETION_HARD_MAX_ARG_BYTES: usize = 16 * 1024 * 1024;
pub const COMPLETION_HARD_MAX_ARGS_BYTES: usize = 16 * 1024 * 1024;
pub const COMPLETION_HARD_MAX_ENVIRONMENT_ENTRIES: usize = 65_536;
pub const COMPLETION_HARD_MAX_ENVIRONMENT_KEY_BYTES: usize = 64 * 1024;
pub const COMPLETION_HARD_MAX_ENVIRONMENT_VALUE_BYTES: usize = 1024 * 1024;
pub const COMPLETION_HARD_MAX_ENVIRONMENT_BYTES: usize = 64 * 1024 * 1024;
pub const COMPLETION_HARD_MAX_LOGICAL_CWD_BYTES: usize = 1024 * 1024;

const COMPLETION_CALLBACK_POLICY_RESOURCE: &str = "click.completion.callback-policy.v1";
const SYNTHETIC_PARAMETER_ID_BIT: u64 = 1 << 63;
pub const COMPLETION_HARD_MAX_DEFAULT_OVERRIDES: usize = 65_536;
const COMPLETION_MAX_DEFAULT_VALUE_DEPTH: usize = 32;
const COMPLETION_MAX_DEFAULT_VALUE_NODES: usize = 65_536;
const COMPLETION_MAX_DEFAULT_SCALAR_BYTES: usize = 1024 * 1024;
const COMPLETION_MAX_DEFAULT_MAP_KEY_BYTES: usize = 4 * 1024;
const COMPLETION_MAX_DEFAULT_CONTAINER_ITEMS: usize = 16_384;
const COMPLETION_MAX_DEFAULT_VALUE_BYTES: usize = 16 * 1024 * 1024;

#[derive(Debug, Clone)]
struct CompletionCallbackPolicy {
    max_filesystem_entries: usize,
    cancellation: Option<CompletionCancellationToken>,
}

pub(crate) fn callback_filesystem_entry_limit(context: &crate::context::Context) -> usize {
    context
        .get_resource::<CompletionCallbackPolicy>(COMPLETION_CALLBACK_POLICY_RESOURCE)
        .map_or(CompletionLimits::HARD_MAX_FILESYSTEM_ENTRIES, |policy| {
            policy.max_filesystem_entries
        })
}

/// Poll the cancellation token associated with the current completion callback.
pub fn cancellation_requested(context: &crate::context::Context) -> bool {
    context
        .get_resource::<CompletionCallbackPolicy>(COMPLETION_CALLBACK_POLICY_RESOURCE)
        .and_then(|policy| policy.cancellation.as_ref().cloned())
        .is_some_and(|token| token.is_cancelled())
}

/// Thread-safe, idempotent cancellation signal for one or more completion calls.
#[derive(Debug, Clone, Default)]
pub struct CompletionCancellationToken {
    cancellation: InvocationCancellation,
}

impl CompletionCancellationToken {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn cancel(&self) {
        self.cancellation.cancel();
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancellation.is_cancelled()
    }
}

/// One graph-scoped semantic default override.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParameterDefaultOverride {
    Set {
        parameter_id: u64,
        value: ClickValue,
    },
    Delete {
        parameter_id: u64,
    },
}

impl ParameterDefaultOverride {
    pub const fn parameter_id(&self) -> u64 {
        match self {
            Self::Set { parameter_id, .. } | Self::Delete { parameter_id } => *parameter_id,
        }
    }

    pub const fn value(&self) -> Option<&ClickValue> {
        match self {
            Self::Set { value, .. } => Some(value),
            Self::Delete { .. } => None,
        }
    }

    pub const fn is_delete(&self) -> bool {
        matches!(self, Self::Delete { .. })
    }
}

/// Shell-neutral, process-independent completion request.
#[derive(Debug, Clone)]
pub struct StructuredCompletionRequest {
    program_name: String,
    args_before_cursor: Vec<String>,
    incomplete: String,
    environment: ClickEnvironment,
    logical_cwd: LogicalCwd,
    path_flavor: PathFlavor,
    host: InvocationHost,
    invocation_limits: InvocationLimits,
    default_overrides: Vec<ParameterDefaultOverride>,
    limits: CompletionLimits,
    cancellation: Option<CompletionCancellationToken>,
}

impl StructuredCompletionRequest {
    pub fn new(program_name: impl Into<String>, args_before_cursor: Vec<String>) -> Self {
        Self {
            program_name: program_name.into(),
            args_before_cursor,
            incomplete: String::new(),
            environment: ClickEnvironment::empty(),
            logical_cwd: LogicalCwd::default(),
            path_flavor: PathFlavor::Posix,
            host: InvocationHost::none(),
            invocation_limits: InvocationLimits::default(),
            default_overrides: Vec::new(),
            limits: CompletionLimits::default(),
            cancellation: None,
        }
    }

    pub fn incomplete(mut self, incomplete: impl Into<String>) -> Self {
        self.incomplete = incomplete.into();
        self
    }

    pub fn environment(mut self, environment: ClickEnvironment) -> Self {
        self.environment = environment;
        self
    }

    pub fn logical_cwd(mut self, logical_cwd: LogicalCwd, path_flavor: PathFlavor) -> Self {
        self.logical_cwd = logical_cwd;
        self.path_flavor = path_flavor;
        self
    }

    pub fn host(mut self, host: InvocationHost) -> Self {
        self.host = host;
        self
    }

    pub fn invocation_limits(mut self, limits: InvocationLimits) -> Self {
        self.invocation_limits = limits;
        self
    }

    pub fn default_overrides(mut self, mut overrides: Vec<ParameterDefaultOverride>) -> Self {
        overrides.sort_by_key(ParameterDefaultOverride::parameter_id);
        self.default_overrides = overrides;
        self
    }

    pub fn limits(mut self, limits: CompletionLimits) -> Self {
        self.limits = limits;
        self
    }

    pub fn cancellation(mut self, cancellation: CompletionCancellationToken) -> Self {
        self.cancellation = Some(cancellation);
        self
    }

    pub fn program_name(&self) -> &str {
        &self.program_name
    }

    pub fn args_before_cursor(&self) -> &[String] {
        &self.args_before_cursor
    }

    pub fn incomplete_text(&self) -> &str {
        &self.incomplete
    }

    pub fn environment_map(&self) -> &ClickEnvironment {
        &self.environment
    }

    pub fn logical_cwd_value(&self) -> &LogicalCwd {
        &self.logical_cwd
    }

    pub const fn path_flavor_value(&self) -> PathFlavor {
        self.path_flavor
    }

    pub fn invocation_host(&self) -> &InvocationHost {
        &self.host
    }

    pub const fn shared_invocation_limits(&self) -> InvocationLimits {
        self.invocation_limits
    }

    pub fn parameter_default_overrides(&self) -> &[ParameterDefaultOverride] {
        &self.default_overrides
    }

    pub fn cancellation_token(&self) -> Option<&CompletionCancellationToken> {
        self.cancellation.as_ref()
    }

    pub const fn completion_limits(&self) -> CompletionLimits {
        self.limits
    }

    /// Validate all copied request fields and limits without indexing the graph
    /// or calling a filesystem host or completion callback.
    pub fn validate(&self) -> Result<(), CompletionError> {
        validate_request(self)
    }
}

/// Closed completion item kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CompletionKind {
    Plain = 1,
    File = 2,
    Directory = 3,
}

impl CompletionKind {
    pub const fn wire_value(self) -> u32 {
        self as u32
    }

    fn from_legacy(value: &str) -> Result<Self, CompletionError> {
        match value {
            "plain" => Ok(Self::Plain),
            "file" => Ok(Self::File),
            "dir" | "directory" => Ok(Self::Directory),
            _ => Err(CompletionError::MalformedItem(
                "completion kind must be plain, file, or directory".to_owned(),
            )),
        }
    }

    fn legacy_name(self) -> &'static str {
        match self {
            Self::Plain => "plain",
            Self::File => "file",
            Self::Directory => "dir",
        }
    }
}

/// Provider that produced an owned structured completion item.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CompletionSource {
    BuiltIn = 1,
    Registration = 2,
    Parameter = 3,
    Callback = 4,
}

impl CompletionSource {
    pub const fn wire_value(self) -> u32 {
        self as u32
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CompletionTargetKind {
    None = 0,
    CommandRegistration = 1,
    OptionName = 2,
    OptionValue = 3,
    ArgumentValue = 4,
}

impl CompletionTargetKind {
    pub const fn wire_value(self) -> u32 {
        self as u32
    }
}

/// Cursor target selected by resilient parsing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionTarget {
    None,
    CommandRegistration { parent_node_id: u64 },
    OptionName { command_node_id: u64 },
    OptionValue { parameter_id: u64, value_index: u64 },
    ArgumentValue { parameter_id: u64, value_index: u64 },
}

impl CompletionTarget {
    pub const fn kind(&self) -> CompletionTargetKind {
        match self {
            Self::None => CompletionTargetKind::None,
            Self::CommandRegistration { .. } => CompletionTargetKind::CommandRegistration,
            Self::OptionName { .. } => CompletionTargetKind::OptionName,
            Self::OptionValue { .. } => CompletionTargetKind::OptionValue,
            Self::ArgumentValue { .. } => CompletionTargetKind::ArgumentValue,
        }
    }

    pub const fn command_node_id(&self) -> Option<u64> {
        match self {
            Self::CommandRegistration { parent_node_id }
            | Self::OptionName {
                command_node_id: parent_node_id,
            } => Some(*parent_node_id),
            _ => None,
        }
    }

    pub const fn parameter_id(&self) -> Option<u64> {
        match self {
            Self::OptionValue { parameter_id, .. } | Self::ArgumentValue { parameter_id, .. } => {
                Some(*parameter_id)
            }
            _ => None,
        }
    }

    pub const fn value_index(&self) -> Option<u64> {
        match self {
            Self::OptionValue { value_index, .. } | Self::ArgumentValue { value_index, .. } => {
                Some(*value_index)
            }
            _ => None,
        }
    }
}

/// One fully owned completion result item.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredCompletionItem {
    value: String,
    kind: CompletionKind,
    help: Option<String>,
    source: CompletionSource,
    command_node_id: u64,
    parameter_id: Option<u64>,
    registration_id: Option<u64>,
    deprecated: bool,
}

impl StructuredCompletionItem {
    pub fn value(&self) -> &str {
        &self.value
    }

    pub const fn kind(&self) -> CompletionKind {
        self.kind
    }

    pub fn help(&self) -> Option<&str> {
        self.help.as_deref()
    }

    pub const fn source(&self) -> CompletionSource {
        self.source
    }

    pub const fn command_node_id(&self) -> u64 {
        self.command_node_id
    }

    pub const fn parameter_id(&self) -> Option<u64> {
        self.parameter_id
    }

    pub const fn registration_id(&self) -> Option<u64> {
        self.registration_id
    }

    pub const fn is_deprecated(&self) -> bool {
        self.deprecated
    }

    fn into_legacy(self) -> CompletionItem {
        CompletionItem {
            value: self.value,
            completion_type: self.kind.legacy_name().to_owned(),
            help: self.help,
        }
    }
}

/// Terminal state of one shell-neutral completion operation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CompletionOutcome {
    Completed = 1,
    Error = 2,
    Cancelled = 3,
}

impl CompletionOutcome {
    pub const fn wire_value(self) -> u32 {
        self as u32
    }
}

/// Owned shell-neutral completion result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StructuredCompletionResult {
    outcome: CompletionOutcome,
    command_graph_fingerprint: [u8; 32],
    active_command_node_id: Option<u64>,
    registration_path: Vec<u64>,
    target: CompletionTarget,
    items: Vec<StructuredCompletionItem>,
    diagnostics: Vec<String>,
    error: Option<CompletionError>,
}

impl StructuredCompletionResult {
    pub const fn outcome(&self) -> CompletionOutcome {
        self.outcome
    }

    pub const fn command_graph_fingerprint(&self) -> &[u8; 32] {
        &self.command_graph_fingerprint
    }

    pub const fn active_command_node_id(&self) -> Option<u64> {
        self.active_command_node_id
    }

    pub fn registration_path(&self) -> &[u64] {
        &self.registration_path
    }

    pub fn registration_path_len(&self) -> usize {
        self.registration_path.len()
    }

    pub fn registration_id(&self, index: usize) -> Option<u64> {
        self.registration_path.get(index).copied()
    }

    pub const fn target(&self) -> &CompletionTarget {
        &self.target
    }

    pub fn items(&self) -> &[StructuredCompletionItem] {
        &self.items
    }

    pub fn item_count(&self) -> usize {
        self.items.len()
    }

    pub fn item(&self, index: usize) -> Option<&StructuredCompletionItem> {
        self.items.get(index)
    }

    pub fn diagnostics(&self) -> &[String] {
        &self.diagnostics
    }

    pub const fn error(&self) -> Option<&CompletionError> {
        self.error.as_ref()
    }

    pub fn diagnostic_count(&self) -> usize {
        self.diagnostics.len()
    }

    pub fn diagnostic(&self, index: usize) -> Option<&str> {
        self.diagnostics.get(index).map(String::as_str)
    }

    pub fn into_items(self) -> Vec<StructuredCompletionItem> {
        self.items
    }

    /// Exact byte count of this result's canonical field projection.
    ///
    /// The count includes collection lengths, stable identities, target data,
    /// optional-field tags, string lengths, and copied UTF-8 payloads. It is the
    /// quantity constrained by [`CompletionLimits::max_result_bytes`].
    pub fn projected_size_bytes(&self) -> usize {
        projected_result_size(self).expect("a completed result has a representable byte size")
    }
}

/// Deterministic structured completion failure.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CompletionError {
    InvalidRequest(String),
    InvalidGraph(String),
    CallbackPanicked,
    FilesystemUnavailable,
    FilesystemDenied { stable_code: u64, message: String },
    FilesystemIoError { stable_code: u64, message: String },
    FilesystemProtocolError { message: String },
    FilesystemResponseLimitExceeded { actual: u64, maximum: u64 },
    FilesystemHostPanicked,
    FilesystemReentryDenied,
    ExecutionLimitExceeded { actual: u64, maximum: u64 },
    MalformedItem(String),
    LimitExceeded(&'static str),
    ProviderLimitExceeded { actual: u64, maximum: u64 },
    ProviderFailure { stable_code: u64, message: String },
    ConversionFailed { stable_code: u64, message: String },
    Cancelled,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum CompletionErrorCode {
    InvalidRequest = 1,
    InvalidGraph = 2,
    CallbackPanicked = 3,
    FilesystemUnavailable = 4,
    FilesystemDenied = 5,
    FilesystemIoError = 6,
    MalformedItem = 7,
    LimitExceeded = 8,
    FilesystemHostPanicked = 9,
    ProviderFailure = 10,
    ConversionFailed = 11,
    Cancelled = 12,
    FilesystemProtocolError = 13,
    FilesystemResponseLimitExceeded = 14,
    FilesystemReentryDenied = 15,
    ExecutionLimitExceeded = 16,
}

impl CompletionErrorCode {
    pub const fn wire_value(self) -> u32 {
        self as u32
    }
}

impl CompletionError {
    pub const fn code(&self) -> CompletionErrorCode {
        match self {
            Self::InvalidRequest(_) => CompletionErrorCode::InvalidRequest,
            Self::InvalidGraph(_) => CompletionErrorCode::InvalidGraph,
            Self::CallbackPanicked => CompletionErrorCode::CallbackPanicked,
            Self::FilesystemUnavailable => CompletionErrorCode::FilesystemUnavailable,
            Self::FilesystemDenied { .. } => CompletionErrorCode::FilesystemDenied,
            Self::FilesystemIoError { .. } => CompletionErrorCode::FilesystemIoError,
            Self::FilesystemProtocolError { .. } => CompletionErrorCode::FilesystemProtocolError,
            Self::FilesystemResponseLimitExceeded { .. } => {
                CompletionErrorCode::FilesystemResponseLimitExceeded
            }
            Self::FilesystemHostPanicked => CompletionErrorCode::FilesystemHostPanicked,
            Self::FilesystemReentryDenied => CompletionErrorCode::FilesystemReentryDenied,
            Self::ExecutionLimitExceeded { .. } => CompletionErrorCode::ExecutionLimitExceeded,
            Self::MalformedItem(_) => CompletionErrorCode::MalformedItem,
            Self::LimitExceeded(_) | Self::ProviderLimitExceeded { .. } => {
                CompletionErrorCode::LimitExceeded
            }
            Self::ProviderFailure { .. } => CompletionErrorCode::ProviderFailure,
            Self::ConversionFailed { .. } => CompletionErrorCode::ConversionFailed,
            Self::Cancelled => CompletionErrorCode::Cancelled,
        }
    }

    pub fn detail(&self) -> Option<&str> {
        match self {
            Self::InvalidRequest(detail)
            | Self::InvalidGraph(detail)
            | Self::MalformedItem(detail) => Some(detail),
            Self::FilesystemDenied { message, .. }
            | Self::FilesystemIoError { message, .. }
            | Self::FilesystemProtocolError { message } => Some(message),
            Self::LimitExceeded(limit) => Some(limit),
            Self::ProviderFailure { message, .. } | Self::ConversionFailed { message, .. } => {
                Some(message)
            }
            Self::CallbackPanicked
            | Self::FilesystemUnavailable
            | Self::FilesystemHostPanicked
            | Self::FilesystemReentryDenied
            | Self::ExecutionLimitExceeded { .. }
            | Self::FilesystemResponseLimitExceeded { .. }
            | Self::ProviderLimitExceeded { .. }
            | Self::Cancelled => None,
        }
    }

    pub const fn host_stable_code(&self) -> Option<u64> {
        match self {
            Self::FilesystemDenied { stable_code, .. }
            | Self::FilesystemIoError { stable_code, .. } => Some(*stable_code),
            _ => None,
        }
    }

    pub const fn provider_stable_code(&self) -> Option<u64> {
        match self {
            Self::ProviderFailure { stable_code, .. } => Some(*stable_code),
            _ => None,
        }
    }

    pub const fn provider_limit(&self) -> Option<(u64, u64)> {
        match self {
            Self::ProviderLimitExceeded { actual, maximum }
            | Self::FilesystemResponseLimitExceeded { actual, maximum }
            | Self::ExecutionLimitExceeded { actual, maximum } => Some((*actual, *maximum)),
            _ => None,
        }
    }

    pub const fn conversion_stable_code(&self) -> Option<u64> {
        match self {
            Self::ConversionFailed { stable_code, .. } => Some(*stable_code),
            _ => None,
        }
    }
}

impl fmt::Display for CompletionError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::InvalidRequest(message) => {
                write!(formatter, "invalid completion request: {message}")
            }
            Self::InvalidGraph(message) => write!(formatter, "invalid command graph: {message}"),
            Self::CallbackPanicked => formatter.write_str("completion callback panicked"),
            Self::FilesystemUnavailable => {
                formatter.write_str("completion requires a filesystem host")
            }
            Self::FilesystemDenied {
                stable_code,
                message,
            } => {
                write!(
                    formatter,
                    "completion filesystem denied ({stable_code}): {message}"
                )
            }
            Self::FilesystemIoError {
                stable_code,
                message,
            } => {
                write!(
                    formatter,
                    "completion filesystem I/O error ({stable_code}): {message}"
                )
            }
            Self::FilesystemHostPanicked => {
                formatter.write_str("completion filesystem host panicked")
            }
            Self::FilesystemReentryDenied => {
                formatter.write_str("completion filesystem host reentry denied")
            }
            Self::ExecutionLimitExceeded { actual, maximum } => write!(
                formatter,
                "completion execution limit exceeded: {actual} > {maximum}"
            ),
            Self::FilesystemProtocolError { message } => {
                write!(formatter, "completion filesystem protocol error: {message}")
            }
            Self::FilesystemResponseLimitExceeded { actual, maximum } => write!(
                formatter,
                "completion filesystem response limit exceeded: {actual} > {maximum}"
            ),
            Self::MalformedItem(message) => {
                write!(formatter, "malformed completion item: {message}")
            }
            Self::LimitExceeded(limit) => write!(formatter, "completion {limit} limit exceeded"),
            Self::ProviderLimitExceeded { actual, maximum } => write!(
                formatter,
                "completion provider limit exceeded: {actual} > {maximum}"
            ),
            Self::ProviderFailure {
                stable_code,
                message,
            } => write!(
                formatter,
                "completion provider failed ({stable_code}): {message}"
            ),
            Self::ConversionFailed {
                stable_code,
                message,
            } => write!(
                formatter,
                "completion conversion failed ({stable_code}): {message}"
            ),
            Self::Cancelled => formatter.write_str("completion cancelled"),
        }
    }
}

impl From<CompletionProviderError> for CompletionError {
    fn from(error: CompletionProviderError) -> Self {
        match error {
            CompletionProviderError::FilesystemUnavailable => Self::FilesystemUnavailable,
            CompletionProviderError::FilesystemDenied {
                stable_code,
                message,
            } => Self::FilesystemDenied {
                stable_code,
                message,
            },
            CompletionProviderError::FilesystemIoError {
                stable_code,
                message,
            } => Self::FilesystemIoError {
                stable_code,
                message,
            },
            CompletionProviderError::LimitExceeded { actual, maximum } => {
                Self::ProviderLimitExceeded { actual, maximum }
            }
            CompletionProviderError::MalformedItem { message } => Self::MalformedItem(message),
            CompletionProviderError::ProviderFailure {
                stable_code,
                message,
            } => Self::ProviderFailure {
                stable_code,
                message,
            },
            CompletionProviderError::FilesystemReentryDenied => Self::FilesystemReentryDenied,
            CompletionProviderError::Cancelled => Self::Cancelled,
            CompletionProviderError::ExecutionLimitExceeded { actual, maximum } => {
                Self::ExecutionLimitExceeded { actual, maximum }
            }
        }
    }
}

impl std::error::Error for CompletionError {}

// =============================================================================
// Ambient shell adapters: ShellComplete trait
// =============================================================================

/// Ambient adapter for a shell-specific completion protocol.
///
/// Each shell has different completion mechanisms and script formats.
/// Implementations of this trait provide the necessary integration for each shell.
pub trait ShellComplete: Send + Sync {
    /// Returns the name of the shell (e.g., "bash", "zsh", "fish").
    fn name(&self) -> &str;

    /// Returns the shell script template for enabling completions.
    ///
    /// The template can contain placeholders:
    /// - `%(prog_name)s` - The program name
    /// - `%(complete_func)s` - The completion function name
    /// - `%(complete_var)s` - The completion environment variable
    fn source_template(&self) -> &str;

    /// Get completion arguments from the ambient process environment.
    ///
    /// Parses the completion environment variables set by the shell's completion
    /// system and returns the arguments to complete.
    fn get_completion_args(&self) -> CompletionArgs;

    /// Format a completion item for output to the shell.
    ///
    /// Each shell expects completions in a different format.
    fn format_completion(&self, item: &CompletionItem) -> String;

    /// Get the source script with placeholders replaced.
    fn get_source(&self, prog_name: &str, complete_var: &str) -> String {
        let complete_func = format!("_{}_completion", prog_name.replace('-', "_"));
        self.source_template()
            .replace("%(prog_name)s", prog_name)
            .replace("%(complete_func)s", &complete_func)
            .replace("%(complete_var)s", complete_var)
    }
}

/// Arguments parsed from the shell completion environment.
#[derive(Debug, Clone, Default)]
pub struct CompletionArgs {
    /// The arguments up to the cursor position.
    pub args: Vec<String>,
    /// The incomplete word being typed.
    pub incomplete: String,
}

// =============================================================================
// BashComplete
// =============================================================================

/// Bash shell completion implementation.
///
/// Uses `COMP_WORDS` and `COMP_CWORD` environment variables set by bash's
/// completion system.
#[derive(Debug, Clone, Default)]
pub struct BashComplete;

impl BashComplete {
    /// The bash completion script template.
    const SOURCE_TEMPLATE: &'static str = r#"
%(complete_func)s() {
    local IFS=$'\n'
    COMPREPLY=( $( env COMP_WORDS="${COMP_WORDS[*]}" \
                   COMP_CWORD=$COMP_CWORD \
                   %(complete_var)s=bash_complete \
                   %(prog_name)s ) )
    return 0
}

%(complete_func)s_setup() {
    complete -o default -F %(complete_func)s %(prog_name)s
}

%(complete_func)s_setup
"#;
}

impl ShellComplete for BashComplete {
    fn name(&self) -> &str {
        "bash"
    }

    fn source_template(&self) -> &str {
        Self::SOURCE_TEMPLATE
    }

    fn get_completion_args(&self) -> CompletionArgs {
        // Match Python Click: parse COMP_WORDS with shell-like splitting.
        let comp_words = env::var("COMP_WORDS").unwrap_or_default();
        let comp_cword: usize = env::var("COMP_CWORD")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);

        let cwords = split_arg_string(&comp_words);

        let args: Vec<String> = cwords
            .iter()
            .skip(1)
            .take(comp_cword.saturating_sub(1))
            .cloned()
            .collect();

        let incomplete = cwords.get(comp_cword).cloned().unwrap_or_default();

        CompletionArgs { args, incomplete }
    }

    fn format_completion(&self, item: &CompletionItem) -> String {
        // Match Python Click: "type,value"
        format!("{},{}", item.completion_type, item.value)
    }
}

// =============================================================================
// ZshComplete
// =============================================================================

/// Zsh shell completion implementation.
///
/// Uses the `_arguments` style completion with `COMP_WORDS` and `COMP_CWORD`.
#[derive(Debug, Clone, Default)]
pub struct ZshComplete;

impl ZshComplete {
    /// The zsh completion script template.
    const SOURCE_TEMPLATE: &'static str = r#"
#compdef %(prog_name)s

%(complete_func)s() {
    local -a completions
    local -a completions_with_descriptions
    local -a response
    (( ! $+commands[%(prog_name)s] )) && return 1

    response=("${(@f)$(env COMP_WORDS="${words[*]}" COMP_CWORD=$((CURRENT-1)) %(complete_var)s=zsh_complete %(prog_name)s)}")

    for key descr in ${(kv)response}; do
        if [[ "$descr" == "_" ]]; then
            completions+=("$key")
        else
            completions_with_descriptions+=("$key":"$descr")
        fi
    done

    if [ -n "$completions_with_descriptions" ]; then
        _describe -V unsorted completions_with_descriptions -U
    fi

    if [ -n "$completions" ]; then
        compadd -U -V unsorted -a completions
    fi
}

if [[ $zsh_eval_context[-1] == loadautofun ]]; then
    %(complete_func)s "$@"
else
    compdef %(complete_func)s %(prog_name)s
fi
"#;
}

impl ShellComplete for ZshComplete {
    fn name(&self) -> &str {
        "zsh"
    }

    fn source_template(&self) -> &str {
        Self::SOURCE_TEMPLATE
    }

    fn get_completion_args(&self) -> CompletionArgs {
        // Match Python Click: parse COMP_WORDS with shell-like splitting.
        let comp_words = env::var("COMP_WORDS").unwrap_or_default();
        let comp_cword: usize = env::var("COMP_CWORD")
            .ok()
            .and_then(|s| s.parse().ok())
            .unwrap_or(0);

        let cwords = split_arg_string(&comp_words);

        let args: Vec<String> = cwords
            .iter()
            .skip(1)
            .take(comp_cword.saturating_sub(1))
            .cloned()
            .collect();

        let incomplete = cwords.get(comp_cword).cloned().unwrap_or_default();

        CompletionArgs { args, incomplete }
    }

    fn format_completion(&self, item: &CompletionItem) -> String {
        // Match Python Click:
        // - help is "_" when absent
        // - escape ":" in value iff help != "_"
        let help = item
            .help
            .as_deref()
            .filter(|h| !h.is_empty())
            .unwrap_or("_");
        let value = if help != "_" {
            item.value.replace(':', "\\:")
        } else {
            item.value.clone()
        };
        format!("{}\n{}\n{}", item.completion_type, value, help)
    }
}

// =============================================================================
// FishComplete
// =============================================================================

/// Fish shell completion implementation.
///
/// Uses Fish's native completion system with `complete` command.
#[derive(Debug, Clone, Default)]
pub struct FishComplete;

impl FishComplete {
    /// The fish completion script template.
    const SOURCE_TEMPLATE: &'static str = r#"
function %(complete_func)s
    set -l response (env %(complete_var)s=fish_complete COMP_WORDS=(commandline -cp) COMP_CWORD=(commandline -t) %(prog_name)s)

    for completion in $response
        set -l metadata (string split "," -- $completion)

        if [ $metadata[1] = "dir" ]
            __fish_complete_directories $metadata[2]
        else if [ $metadata[1] = "file" ]
            __fish_complete_path $metadata[2]
        else if [ $metadata[1] = "plain" ]
            echo $metadata[2]
        end
    end
end

complete -c %(prog_name)s -f -a "(%(complete_func)s)"
"#;
}

impl ShellComplete for FishComplete {
    fn name(&self) -> &str {
        "fish"
    }

    fn source_template(&self) -> &str {
        Self::SOURCE_TEMPLATE
    }

    fn get_completion_args(&self) -> CompletionArgs {
        // Match Python Click:
        // - COMP_WORDS is split using shell-like rules
        // - COMP_CWORD contains the incomplete word (not an index)
        // - remove incomplete from args if it appears as the last token
        let comp_words = env::var("COMP_WORDS").unwrap_or_default();
        let mut incomplete = env::var("COMP_CWORD").unwrap_or_default();
        if !incomplete.is_empty() {
            incomplete = split_arg_string(&incomplete)
                .into_iter()
                .next()
                .unwrap_or_default();
        }

        let mut args: Vec<String> = split_arg_string(&comp_words).into_iter().skip(1).collect();
        if !incomplete.is_empty() && args.last().is_some_and(|a| a == &incomplete) {
            args.pop();
        }

        CompletionArgs { args, incomplete }
    }

    fn format_completion(&self, item: &CompletionItem) -> String {
        // Match Python Click:
        // - "type,value\\thelp" when help exists
        // - otherwise "type,value"
        if let Some(help) = item.help.as_deref().filter(|h| !h.is_empty()) {
            format!("{},{}\t{}", item.completion_type, item.value, help)
        } else {
            format!("{},{}", item.completion_type, item.value)
        }
    }
}

// =============================================================================
// Shell Registry
// =============================================================================

/// Get a shell completion implementation by name.
///
/// # Arguments
///
/// * `shell` - The shell name ("bash", "zsh", or "fish")
///
/// # Returns
///
/// Returns `Some(Box<dyn ShellComplete>)` if the shell is supported, `None` otherwise.
///
/// # Example
///
/// ```rust
/// use click::completion::get_completion_class;
///
/// if let Some(completer) = get_completion_class("bash") {
///     println!("Shell: {}", completer.name());
/// }
/// ```
pub fn get_completion_class(shell: &str) -> Option<Box<dyn ShellComplete>> {
    match shell.to_lowercase().as_str() {
        "bash" => Some(Box::new(BashComplete)),
        "zsh" => Some(Box::new(ZshComplete)),
        "fish" => Some(Box::new(FishComplete)),
        _ => None,
    }
}

/// Detect the current shell from environment.
///
/// Checks `SHELL` environment variable and tries to determine the shell type.
///
/// # Returns
///
/// Returns the shell name if detected, or `None` if unknown.
pub fn detect_shell() -> Option<String> {
    env::var("SHELL").ok().and_then(|shell| {
        let shell_name = shell.rsplit('/').next()?;
        match shell_name {
            "bash" => Some("bash".to_string()),
            "zsh" => Some("zsh".to_string()),
            "fish" => Some("fish".to_string()),
            _ => None,
        }
    })
}

/// List all supported shell names.
pub fn list_shells() -> Vec<&'static str> {
    vec!["bash", "zsh", "fish"]
}

// =============================================================================
// Ambient shell adapter entry points
// =============================================================================

/// Ambient shell completion entry point.
///
/// This function should be called when the completion environment variable is set.
/// It parses the completion arguments, generates completions, and outputs them
/// in the appropriate format for the shell. Unlike [`complete_structured`], this
/// convenience adapter reads process environment variables and writes process
/// stdout.
///
/// # Arguments
///
/// * `cmd` - The root command to complete for
/// * `prog_name` - The program name
/// * `complete_var` - The environment variable name that triggers completion
///
/// # Example
///
/// ```no_run
/// use click::completion::shell_complete;
/// use click::command::Command;
/// use std::env;
///
/// let cmd = Command::new("myapp").build();
///
/// // In your main(), check if completion is requested
/// if let Ok(shell) = env::var("_MYAPP_COMPLETE") {
///     shell_complete(&cmd, "myapp", "_MYAPP_COMPLETE");
///     return;
/// }
/// ```
pub fn shell_complete(cmd: &dyn CommandLike, prog_name: &str, complete_var: &str) {
    // Get the shell type from the completion variable
    let shell_type = match env::var(complete_var) {
        Ok(val) => {
            // The value is typically "bash_complete", "zsh_complete", etc.
            val.split('_').next().unwrap_or("bash").to_string()
        }
        Err(_) => return,
    };

    let completer = match get_completion_class(&shell_type) {
        Some(c) => c,
        None => return,
    };

    // Get completion arguments from environment
    let comp_args = completer.get_completion_args();

    // Generate completions
    let completions = get_completions(cmd, prog_name, &comp_args.args, &comp_args.incomplete);

    // Output completions in shell-specific format
    let stdout = io::stdout();
    let mut handle = stdout.lock();
    for item in completions {
        let _ = writeln!(handle, "{}", completer.format_completion(&item));
    }
}

/// Legacy shell-adapter completion projection.
///
/// This ambient compatibility helper snapshots the process environment and cwd
/// and installs a process-filesystem adapter before projecting the result back
/// to legacy [`CompletionItem`] values. It does not write output. Prefer
/// [`complete_structured`] for new integrations that require closed inputs,
/// diagnostics, stable IDs, or controlled filesystem access.
///
/// # Arguments
///
/// * `cmd` - The command to complete for
/// * `prog_name` - The program name
/// * `args` - The arguments entered so far
/// * `incomplete` - The incomplete word being typed
///
/// # Returns
///
/// A vector of completion items.
pub fn get_completions(
    cmd: &dyn CommandLike,
    prog_name: &str,
    args: &[String],
    incomplete: &str,
) -> Vec<CompletionItem> {
    ambient_completion_request(prog_name, args, incomplete)
        .and_then(|request| request.complete(cmd))
        .map(|result| {
            result
                .items
                .into_iter()
                .map(StructuredCompletionItem::into_legacy)
                .collect()
        })
        .unwrap_or_default()
}

fn ambient_completion_request(
    program_name: &str,
    args: &[String],
    incomplete: &str,
) -> Result<StructuredCompletionRequest, CompletionError> {
    let environment = ClickEnvironment::from_pairs(
        env::vars_os()
            .filter_map(|(key, value)| Some((key.into_string().ok()?, value.into_string().ok()?))),
    )
    .map_err(|error| CompletionError::InvalidRequest(error.to_string()))?;
    let cwd = env::current_dir()
        .map_err(map_ambient_filesystem_error)?
        .into_os_string()
        .into_string()
        .map_err(|_| {
            CompletionError::InvalidRequest("ambient cwd is not valid UTF-8".to_owned())
        })?;
    let path_flavor = if cfg!(windows) {
        PathFlavor::Windows
    } else {
        PathFlavor::Posix
    };
    let logical_cwd = LogicalCwd::new(cwd, path_flavor)
        .map_err(|error| CompletionError::InvalidRequest(error.to_string()))?;
    Ok(
        StructuredCompletionRequest::new(program_name, args.to_vec())
            .incomplete(incomplete)
            .environment(environment)
            .logical_cwd(logical_cwd, path_flavor)
            .host(InvocationHost::none().with_filesystem(Arc::new(AmbientFilesystem))),
    )
}

#[derive(Debug)]
struct AmbientFilesystem;

impl FilesystemHost for AmbientFilesystem {
    fn stat(&self, logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        let metadata = fs::metadata(logical_path).map_err(map_io_filesystem_error)?;
        let kind = file_kind(&metadata.file_type());
        Ok(FileMetadata {
            kind,
            readable: true,
            writable: !metadata.permissions().readonly(),
            executable: true,
            size_bytes: Some(metadata.len()),
        })
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        fs::canonicalize(logical_path)
            .map_err(map_io_filesystem_error)?
            .into_os_string()
            .into_string()
            .map_err(|_| FilesystemHostError::IoError {
                stable_code: 0,
                message: "filesystem returned a non-UTF-8 canonical path".to_owned(),
            })
    }

    fn read_dir(&self, logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        let entries =
            fs::read_dir(logical_path)
                .map_err(map_io_filesystem_error)?
                .map(|entry| {
                    let entry = entry.map_err(map_io_filesystem_error)?;
                    let name = entry.file_name().into_string().map_err(|_| {
                        FilesystemHostError::IoError {
                            stable_code: 0,
                            message: "filesystem returned a non-UTF-8 directory entry".to_owned(),
                        }
                    })?;
                    let file_type = entry.file_type().map_err(map_io_filesystem_error)?;
                    Ok(DirectoryEntry {
                        name,
                        kind: file_kind(&file_type),
                    })
                })
                .collect::<Result<Vec<_>, _>>()?;
        Ok(DirectoryListing::complete(entries))
    }
}

fn file_kind(file_type: &fs::FileType) -> FileKind {
    if file_type.is_dir() {
        FileKind::Directory
    } else if file_type.is_file() {
        FileKind::File
    } else if file_type.is_symlink() {
        FileKind::Symlink
    } else {
        FileKind::Other
    }
}

fn map_io_filesystem_error(error: io::Error) -> FilesystemHostError {
    if is_not_directory_error(&error) {
        return FilesystemHostError::NotDirectory;
    }
    match error.kind() {
        io::ErrorKind::NotFound => FilesystemHostError::NotFound,
        io::ErrorKind::PermissionDenied => FilesystemHostError::Denied {
            stable_code: error.raw_os_error().unwrap_or_default() as u32,
            message: error.to_string(),
        },
        _ => FilesystemHostError::IoError {
            stable_code: error.raw_os_error().unwrap_or_default() as u32,
            message: error.to_string(),
        },
    }
}

#[cfg(unix)]
fn is_not_directory_error(error: &io::Error) -> bool {
    // POSIX ENOTDIR. `ErrorKind::NotADirectory` is newer than the crate MSRV.
    error.raw_os_error() == Some(20)
}

#[cfg(windows)]
fn is_not_directory_error(error: &io::Error) -> bool {
    // Win32 ERROR_DIRECTORY.
    error.raw_os_error() == Some(267)
}

#[cfg(not(any(unix, windows)))]
fn is_not_directory_error(_error: &io::Error) -> bool {
    false
}

fn map_ambient_filesystem_error(error: io::Error) -> CompletionError {
    match map_io_filesystem_error(error) {
        FilesystemHostError::Denied {
            stable_code,
            message,
        } => CompletionError::FilesystemDenied {
            stable_code: stable_code.into(),
            message,
        },
        FilesystemHostError::IoError {
            stable_code,
            message,
        } => CompletionError::FilesystemIoError {
            stable_code: stable_code.into(),
            message,
        },
        FilesystemHostError::NotFound | FilesystemHostError::NotDirectory => {
            CompletionError::FilesystemUnavailable
        }
        FilesystemHostError::ProtocolError { violation } => {
            CompletionError::FilesystemProtocolError {
                message: violation.to_owned(),
            }
        }
        FilesystemHostError::ResponseLimitExceeded { actual, maximum } => {
            CompletionError::FilesystemResponseLimitExceeded { actual, maximum }
        }
        FilesystemHostError::AdapterPanicked => CompletionError::FilesystemHostPanicked,
        FilesystemHostError::ReentryDenied => CompletionError::FilesystemReentryDenied,
        FilesystemHostError::Cancelled { .. } => CompletionError::Cancelled,
        FilesystemHostError::ExecutionLimitExceeded { actual, maximum } => {
            CompletionError::ExecutionLimitExceeded { actual, maximum }
        }
    }
}

impl StructuredCompletionRequest {
    /// Complete against explicit invocation inputs without consulting ambient
    /// environment, cwd, filesystem, terminal, or process output.
    pub fn complete(
        &self,
        root: &dyn CommandLike,
    ) -> Result<StructuredCompletionResult, CompletionError> {
        let snapshot = CommandSnapshot::from_command(root).map_err(|_| {
            CompletionError::InvalidGraph("command graph snapshot projection failed".to_owned())
        })?;
        let command_graph_fingerprint = snapshot.graph_fingerprint();
        let graph = GraphIds::build(root)?;
        let mut failure_active_command_node_id = None;
        let mut failure_registration_path = Vec::new();
        let mut failure_diagnostics = Vec::new();
        let operation = (|| {
            validate_request(self)?;
            let cancellation = self
                .cancellation
                .as_ref()
                .map(|token| token.cancellation.clone())
                .unwrap_or_default();
            let mut confined_request = self.clone();
            confined_request.host = self
                .host
                .begin_invocation(self.invocation_limits, cancellation);
            let request = &confined_request;
            validate_default_overrides(request, &graph)?;
            check_cancelled(request)?;
            let parsed = parse_active_command(root, request, &graph)?;
            check_cancelled(request)?;
            let active_node_id = graph.node_id(parsed.command)?;
            failure_active_command_node_id = Some(active_node_id);
            failure_registration_path.clone_from(&parsed.registration_path);
            failure_diagnostics.clone_from(&parsed.state.diagnostics);
            let command = base_command(parsed.command)?;
            let (target, items) = select_items(
                parsed.command,
                command,
                &parsed.context,
                &parsed.state,
                request,
                &graph,
                active_node_id,
            )?;
            check_cancelled(request)?;
            let result = StructuredCompletionResult {
                outcome: CompletionOutcome::Completed,
                command_graph_fingerprint,
                active_command_node_id: Some(active_node_id),
                registration_path: parsed.registration_path,
                target,
                items,
                diagnostics: parsed.state.diagnostics,
                error: None,
            };
            enforce_result_limits(&result, request.limits)?;
            Ok(result)
        })();

        let result = match operation {
            Ok(result) => result,
            Err(CompletionError::Cancelled) => StructuredCompletionResult {
                outcome: CompletionOutcome::Cancelled,
                command_graph_fingerprint,
                active_command_node_id: failure_active_command_node_id,
                registration_path: failure_registration_path,
                target: CompletionTarget::None,
                items: Vec::new(),
                diagnostics: failure_diagnostics,
                error: None,
            },
            Err(error) => StructuredCompletionResult {
                outcome: CompletionOutcome::Error,
                command_graph_fingerprint,
                active_command_node_id: failure_active_command_node_id,
                registration_path: failure_registration_path,
                target: CompletionTarget::None,
                items: Vec::new(),
                diagnostics: failure_diagnostics,
                error: Some(error),
            },
        };
        enforce_result_limits(&result, self.limits)?;
        Ok(result)
    }
}

/// Public shell-neutral entry point used by Rust and foreign projections.
pub fn complete_structured(
    root: &dyn CommandLike,
    request: &StructuredCompletionRequest,
) -> Result<StructuredCompletionResult, CompletionError> {
    request.complete(root)
}

fn validate_request(request: &StructuredCompletionRequest) -> Result<(), CompletionError> {
    if request.program_name.is_empty() {
        return Err(CompletionError::InvalidRequest(
            "program name must be non-empty".to_owned(),
        ));
    }
    let limits = request.limits;
    validate_completion_limits(limits)?;
    request
        .invocation_limits
        .validate()
        .map_err(|error| CompletionError::InvalidRequest(error.to_string()))?;
    if request.logical_cwd.flavor() != request.path_flavor {
        return Err(CompletionError::InvalidRequest(
            "logical cwd and path flavor must match".to_owned(),
        ));
    }
    if exceeds_u64(
        request.program_name.len(),
        request.invocation_limits.program_name_bytes,
    ) || request.program_name.len() > COMPLETION_HARD_MAX_PROGRAM_NAME_BYTES
    {
        return Err(CompletionError::LimitExceeded("program name byte"));
    }
    if exceeds_u64(
        request.args_before_cursor.len(),
        request.invocation_limits.argv_items,
    ) || request.args_before_cursor.len() > COMPLETION_HARD_MAX_ARGS
    {
        return Err(CompletionError::LimitExceeded("argument count"));
    }
    let mut argument_bytes = checked_preflight_add(0, request.incomplete.len(), "argument byte")?;
    if request.incomplete.len() > COMPLETION_HARD_MAX_ARG_BYTES {
        return Err(CompletionError::LimitExceeded("one argument byte"));
    }
    for argument in &request.args_before_cursor {
        if argument.len() > COMPLETION_HARD_MAX_ARG_BYTES {
            return Err(CompletionError::LimitExceeded("one argument byte"));
        }
        argument_bytes = checked_preflight_add(argument_bytes, argument.len(), "argument byte")?;
    }
    if exceeds_u64(argument_bytes, request.invocation_limits.argv_bytes)
        || argument_bytes > COMPLETION_HARD_MAX_ARGS_BYTES
    {
        return Err(CompletionError::LimitExceeded("argument byte"));
    }
    if exceeds_u64(
        request.environment.len(),
        request.invocation_limits.environment_entries,
    ) || request.environment.len() > COMPLETION_HARD_MAX_ENVIRONMENT_ENTRIES
    {
        return Err(CompletionError::LimitExceeded("environment entry count"));
    }
    let mut environment_bytes = 0;
    for (key, value) in request.environment.iter() {
        if exceeds_u64(key.len(), request.invocation_limits.environment_key_bytes)
            || key.len() > COMPLETION_HARD_MAX_ENVIRONMENT_KEY_BYTES
        {
            return Err(CompletionError::LimitExceeded("environment key byte"));
        }
        if exceeds_u64(
            value.len(),
            request.invocation_limits.environment_value_bytes,
        ) || value.len() > COMPLETION_HARD_MAX_ENVIRONMENT_VALUE_BYTES
        {
            return Err(CompletionError::LimitExceeded("environment value byte"));
        }
        environment_bytes =
            checked_preflight_add(environment_bytes, key.len(), "environment aggregate byte")?;
        environment_bytes =
            checked_preflight_add(environment_bytes, value.len(), "environment aggregate byte")?;
    }
    if exceeds_u64(
        environment_bytes,
        request.invocation_limits.environment_bytes,
    ) || environment_bytes > COMPLETION_HARD_MAX_ENVIRONMENT_BYTES
    {
        return Err(CompletionError::LimitExceeded("environment aggregate byte"));
    }
    if exceeds_u64(
        request.logical_cwd.as_str().len(),
        request.invocation_limits.path_bytes,
    ) || request.logical_cwd.as_str().len() > COMPLETION_HARD_MAX_LOGICAL_CWD_BYTES
    {
        return Err(CompletionError::LimitExceeded("logical cwd byte"));
    }
    if request.default_overrides.len() > COMPLETION_HARD_MAX_DEFAULT_OVERRIDES {
        return Err(CompletionError::LimitExceeded("default override count"));
    }
    let mut override_ids = HashSet::with_capacity(request.default_overrides.len());
    let mut value_nodes = 0usize;
    let mut value_bytes = 0usize;
    for entry in &request.default_overrides {
        if entry.parameter_id() == 0 {
            return Err(CompletionError::InvalidRequest(
                "default override parameter ID must be nonzero".to_owned(),
            ));
        }
        if !override_ids.insert(entry.parameter_id()) {
            return Err(CompletionError::InvalidRequest(
                "default override parameter IDs must be unique".to_owned(),
            ));
        }
        if let Some(value) = entry.value() {
            validate_default_value(value, 0, &mut value_nodes, &mut value_bytes)?;
        }
    }
    Ok(())
}

fn exceeds_u64(actual: usize, maximum: u64) -> bool {
    u64::try_from(actual).map_or(true, |actual| actual > maximum)
}

fn validate_default_overrides(
    request: &StructuredCompletionRequest,
    graph: &GraphIds,
) -> Result<(), CompletionError> {
    if request.default_overrides.len() > COMPLETION_HARD_MAX_DEFAULT_OVERRIDES {
        return Err(CompletionError::LimitExceeded("default override count"));
    }
    let known: HashSet<u64> = graph
        .index
        .parameters()
        .iter()
        .map(|parameter| parameter.id.get())
        .collect();
    let mut seen = HashSet::with_capacity(request.default_overrides.len());
    for entry in &request.default_overrides {
        let parameter_id = entry.parameter_id();
        if parameter_id == 0 || !known.contains(&parameter_id) {
            return Err(CompletionError::InvalidRequest(
                "default override parameter ID is not in the command graph".to_owned(),
            ));
        }
        if !seen.insert(parameter_id) {
            return Err(CompletionError::InvalidRequest(
                "default override parameter IDs must be unique".to_owned(),
            ));
        }
    }
    Ok(())
}

fn validate_default_value(
    value: &ClickValue,
    depth: usize,
    nodes: &mut usize,
    bytes: &mut usize,
) -> Result<(), CompletionError> {
    if depth > COMPLETION_MAX_DEFAULT_VALUE_DEPTH {
        return Err(CompletionError::LimitExceeded("default value depth"));
    }
    *nodes = nodes
        .checked_add(1)
        .ok_or(CompletionError::LimitExceeded("default value node count"))?;
    if *nodes > COMPLETION_MAX_DEFAULT_VALUE_NODES {
        return Err(CompletionError::LimitExceeded("default value node count"));
    }
    *bytes = bytes
        .checked_add(1)
        .ok_or(CompletionError::LimitExceeded("default value byte"))?;
    match value {
        ClickValue::Unset | ClickValue::Null => {}
        ClickValue::Bool(_) => add_default_value_bytes(bytes, 1)?,
        ClickValue::I64(_) | ClickValue::F64(_) | ClickValue::DateTime(_) => {
            add_default_value_bytes(bytes, 12)?;
        }
        ClickValue::Uuid(_) => add_default_value_bytes(bytes, 16)?,
        ClickValue::String(value) => {
            validate_default_scalar_bytes(value.len())?;
            add_default_value_bytes(bytes, 8 + value.len())?;
        }
        ClickValue::Bytes(value) => {
            validate_default_scalar_bytes(value.len())?;
            add_default_value_bytes(bytes, 8 + value.len())?;
        }
        ClickValue::List(values) | ClickValue::Tuple(values) => {
            validate_default_container_items(values.len())?;
            add_default_value_bytes(bytes, 8)?;
            for value in values {
                validate_default_value(value, depth + 1, nodes, bytes)?;
            }
        }
        ClickValue::Map(entries) => {
            validate_default_container_items(entries.len())?;
            add_default_value_bytes(bytes, 8)?;
            for (key, value) in entries {
                if key.len() > COMPLETION_MAX_DEFAULT_MAP_KEY_BYTES {
                    return Err(CompletionError::LimitExceeded("default map key byte"));
                }
                add_default_value_bytes(bytes, 8 + key.len())?;
                validate_default_value(value, depth + 1, nodes, bytes)?;
            }
        }
    }
    if *bytes > COMPLETION_MAX_DEFAULT_VALUE_BYTES {
        return Err(CompletionError::LimitExceeded("default value byte"));
    }
    Ok(())
}

fn validate_default_scalar_bytes(bytes: usize) -> Result<(), CompletionError> {
    if bytes > COMPLETION_MAX_DEFAULT_SCALAR_BYTES {
        Err(CompletionError::LimitExceeded("one default scalar byte"))
    } else {
        Ok(())
    }
}

fn validate_default_container_items(items: usize) -> Result<(), CompletionError> {
    if items > COMPLETION_MAX_DEFAULT_CONTAINER_ITEMS {
        Err(CompletionError::LimitExceeded(
            "one default container item count",
        ))
    } else {
        Ok(())
    }
}

fn add_default_value_bytes(bytes: &mut usize, addition: usize) -> Result<(), CompletionError> {
    *bytes = bytes
        .checked_add(addition)
        .ok_or(CompletionError::LimitExceeded("default value byte"))?;
    Ok(())
}

fn check_cancelled(request: &StructuredCompletionRequest) -> Result<(), CompletionError> {
    if request
        .cancellation
        .as_ref()
        .is_some_and(CompletionCancellationToken::is_cancelled)
    {
        Err(CompletionError::Cancelled)
    } else {
        Ok(())
    }
}

fn validate_completion_limits(limits: CompletionLimits) -> Result<(), CompletionError> {
    if limits.max_items == 0
        || limits.max_result_bytes == 0
        || limits.max_diagnostics == 0
        || limits.max_filesystem_entries == 0
    {
        return Err(CompletionError::InvalidRequest(
            "completion limits must be nonzero".to_owned(),
        ));
    }
    if limits.max_items > CompletionLimits::HARD_MAX_ITEMS
        || limits.max_result_bytes > CompletionLimits::HARD_MAX_RESULT_BYTES
        || limits.max_diagnostics > CompletionLimits::HARD_MAX_DIAGNOSTICS
        || limits.max_filesystem_entries > CompletionLimits::HARD_MAX_FILESYSTEM_ENTRIES
    {
        return Err(CompletionError::LimitExceeded(
            "configured completion hard maximum",
        ));
    }
    Ok(())
}

fn checked_preflight_add(
    current: usize,
    addition: usize,
    limit: &'static str,
) -> Result<usize, CompletionError> {
    current
        .checked_add(addition)
        .ok_or(CompletionError::LimitExceeded(limit))
}

fn option_accepts_value(opt: &crate::option::ClickOption) -> bool {
    !opt.is_flag && !opt.count
}

fn base_command(command: &dyn CommandLike) -> Result<&Command, CompletionError> {
    Ok(command.declared_command())
}

fn registrations(command: &dyn CommandLike) -> Vec<(String, &dyn CommandLike)> {
    command
        .declared_registrations()
        .into_iter()
        .map(|registration| (registration.name.to_owned(), registration.command))
        .collect()
}

struct GraphIds {
    index: CommandGraphIndex,
    nodes_by_definition: HashMap<[u8; 16], CommandNodeId>,
}

impl GraphIds {
    fn build(root: &dyn CommandLike) -> Result<Self, CompletionError> {
        let index = index_command_graph(root);
        let mut nodes_by_definition = HashMap::new();
        let mut expanded = HashSet::new();
        map_canonical_nodes(
            root,
            index.root_id(),
            &index,
            &mut nodes_by_definition,
            &mut expanded,
        )?;
        Ok(Self {
            index,
            nodes_by_definition,
        })
    }

    fn node_id(&self, command: &dyn CommandLike) -> Result<u64, CompletionError> {
        self.nodes_by_definition
            .get(&command.definition_identity())
            .copied()
            .map(CommandNodeId::get)
            .ok_or_else(|| {
                CompletionError::InvalidGraph("command node has no stable ID".to_owned())
            })
    }

    fn parameter_id(
        &self,
        command: &dyn CommandLike,
        option: bool,
        index: usize,
    ) -> Result<u64, CompletionError> {
        let command_id = self
            .nodes_by_definition
            .get(&command.definition_identity())
            .copied()
            .ok_or_else(|| {
                CompletionError::InvalidGraph("command node has no stable ID".to_owned())
            })?;
        let kind = if option {
            GraphParameterKind::Option
        } else {
            GraphParameterKind::Argument
        };
        self.index
            .parameters()
            .iter()
            .filter(|parameter| parameter.command_id == command_id && parameter.kind == kind)
            .nth(index)
            .map(|parameter| parameter.id.get())
            .ok_or_else(|| CompletionError::InvalidGraph("parameter has no stable ID".to_owned()))
    }

    fn registration_id(
        &self,
        parent: &dyn CommandLike,
        name: &str,
    ) -> Result<u64, CompletionError> {
        let parent_id = self
            .nodes_by_definition
            .get(&parent.definition_identity())
            .copied()
            .ok_or_else(|| {
                CompletionError::InvalidGraph("parent node has no stable ID".to_owned())
            })?;
        self.index
            .child_registrations(parent_id)
            .find(|registration| registration.name == name)
            .map(|registration| registration.id.get())
            .ok_or_else(|| {
                CompletionError::InvalidGraph("registration has no stable ID".to_owned())
            })
    }
}

fn map_canonical_nodes(
    command: &dyn CommandLike,
    command_id: CommandNodeId,
    index: &CommandGraphIndex,
    nodes: &mut HashMap<[u8; 16], CommandNodeId>,
    expanded: &mut HashSet<[u8; 16]>,
) -> Result<(), CompletionError> {
    let definition = command.definition_identity();
    if let Some(existing) = nodes.insert(definition, command_id) {
        if existing != command_id {
            return Err(CompletionError::InvalidGraph(
                "one command definition maps to multiple stable IDs".to_owned(),
            ));
        }
    }
    if !expanded.insert(definition) {
        return Ok(());
    }
    let declared = command.declared_registrations();
    let canonical: Vec<_> = index.child_registrations(command_id).collect();
    if declared.len() != canonical.len() {
        return Err(CompletionError::InvalidGraph(
            "registration projection does not match stable graph index".to_owned(),
        ));
    }
    for (registration, descriptor) in declared.into_iter().zip(canonical) {
        if registration.name != descriptor.name {
            return Err(CompletionError::InvalidGraph(
                "registration order does not match stable graph index".to_owned(),
            ));
        }
        map_canonical_nodes(
            registration.command,
            descriptor.target_id,
            index,
            nodes,
            expanded,
        )?;
    }
    Ok(())
}

#[derive(Debug, Clone, Copy)]
struct PendingValue {
    option_index: usize,
    value_index: usize,
}

#[derive(Default)]
struct PartialParseState {
    pending_value: Option<PendingValue>,
    positional_counts: Vec<usize>,
    positional_values: Vec<Vec<String>>,
    options_enabled: bool,
    diagnostics: Vec<String>,
    successful_options: HashSet<String>,
}

struct ActiveParse<'a> {
    command: &'a dyn CommandLike,
    context: crate::context::Context,
    state: PartialParseState,
    registration_path: Vec<u64>,
}

#[allow(clippy::arc_with_non_send_sync)]
fn parse_active_command<'a>(
    root: &'a dyn CommandLike,
    request: &StructuredCompletionRequest,
    graph: &GraphIds,
) -> Result<ActiveParse<'a>, CompletionError> {
    let input_carrier = Arc::new(
        ContextBuilder::new()
            .invocation_inputs(
                request.environment.clone(),
                request.logical_cwd.clone(),
                request.path_flavor,
                request.host.clone(),
                TerminalProfile::default(),
                OutputRecorder::new(),
            )
            .invocation_limits(request.invocation_limits)
            .resource(
                COMPLETION_CALLBACK_POLICY_RESOURCE,
                CompletionCallbackPolicy {
                    max_filesystem_entries: request
                        .limits
                        .max_filesystem_entries
                        .min(request.invocation_limits.directory_entries as usize),
                    cancellation: request.cancellation.clone(),
                },
            )
            .build(),
    );
    let mut command = root;
    let mut tokens = request.args_before_cursor.as_slice();
    let mut parent = Some(Arc::clone(&input_carrier));
    let mut registration_path = Vec::new();
    let mut diagnostics = Vec::new();
    let mut info_name = request.program_name.clone();
    let mut chain_parent: Option<(&'a dyn CommandLike, Arc<crate::context::Context>)> = None;

    loop {
        check_cancelled(request)?;
        let defaults = completion_defaults(command, request, graph)?;
        let mut builder = ContextBuilder::new()
            .info_name(&info_name)
            .resilient_parsing(true)
            .allow_extra_args(true);
        if !defaults.is_empty() {
            builder = builder.default_map(defaults.clone());
        }
        if let Some(parent_context) = parent {
            builder = builder.parent(parent_context);
        }
        let mut context = builder.build();
        context
            .validate_execution_limits()
            .map_err(context_limit_error)?;
        let base = base_command(command)?;
        let (mut state, child) = parse_segment(
            command,
            base,
            &mut context,
            tokens,
            request.limits,
            request,
            chain_parent.as_ref().map(|(owner, _)| *owner),
        )?;
        if diagnostics.len().saturating_add(state.diagnostics.len())
            > request.limits.max_diagnostics
        {
            return Err(CompletionError::LimitExceeded("diagnostic count"));
        }
        if let Some((registration_name, child, registration_owner, consumed)) = child {
            diagnostics.append(&mut state.diagnostics);
            let registration_id = graph.registration_id(registration_owner, &registration_name)?;
            registration_path.push(registration_id);
            if registration_owner.definition_identity() == command.definition_identity() {
                let context = Arc::new(context);
                if matches!(
                    command.command_kind(),
                    CommandNodeKind::Group | CommandNodeKind::Collection
                ) && command.snapshot_metadata().chain == Some(true)
                {
                    chain_parent = Some((command, Arc::clone(&context)));
                } else {
                    chain_parent = None;
                }
                parent = Some(context);
            } else {
                parent = Some(chain_parent.as_ref().map_or_else(
                    || Arc::clone(&input_carrier),
                    |(_, context)| Arc::clone(context),
                ));
            }
            command = child;
            tokens = &tokens[consumed..];
            info_name = registration_name;
        } else {
            diagnostics.append(&mut state.diagnostics);
            state.diagnostics = diagnostics;
            return Ok(ActiveParse {
                command,
                context,
                state,
                registration_path,
            });
        }
    }
}

type ChildRegistration<'a> = Option<(String, &'a dyn CommandLike, &'a dyn CommandLike, usize)>;

fn parse_segment<'a>(
    semantic_command: &'a dyn CommandLike,
    command: &Command,
    context: &mut crate::context::Context,
    tokens: &[String],
    limits: CompletionLimits,
    request: &StructuredCompletionRequest,
    chain_parent: Option<&'a dyn CommandLike>,
) -> Result<(PartialParseState, ChildRegistration<'a>), CompletionError> {
    let mut state = PartialParseState {
        positional_counts: vec![0; command.arguments.len()],
        positional_values: vec![Vec::new(); command.arguments.len()],
        options_enabled: true,
        ..PartialParseState::default()
    };
    let mut index = 0;
    while index < tokens.len() {
        check_cancelled(request)?;
        let token = &tokens[index];
        if state.options_enabled && token == "--" {
            state.options_enabled = false;
            index += 1;
            continue;
        }
        if state.options_enabled && token.starts_with("--") {
            if let Some((spelling, value)) = token.split_once('=') {
                if let Some(option_index) = find_long_option(command, spelling) {
                    let option = &command.options[option_index];
                    if option_accepts_value(option) {
                        store_option_values(
                            context,
                            option,
                            &[value.to_owned()],
                            &mut state,
                            limits,
                        )?;
                    }
                    index += 1;
                    continue;
                }
            }
            if let Some(option_index) = find_option(command, token) {
                index += consume_option(
                    context,
                    &command.options[option_index],
                    option_index,
                    tokens,
                    index,
                    &mut state,
                    limits,
                )?;
                continue;
            }
            push_diagnostic(&mut state, format!("unknown option {token:?}"), limits)?;
            index += 1;
            continue;
        }
        if state.options_enabled && token.starts_with('-') && token.len() > 1 {
            if let Some(option_index) = find_option(command, token) {
                index += consume_option(
                    context,
                    &command.options[option_index],
                    option_index,
                    tokens,
                    index,
                    &mut state,
                    limits,
                )?;
                continue;
            }
            if consume_short_cluster(context, command, token, &mut state, limits)? {
                index += 1;
                continue;
            }
            push_diagnostic(&mut state, format!("unknown option {token:?}"), limits)?;
            index += 1;
            continue;
        }
        if next_argument(command, &state.positional_counts).is_some() {
            store_positional(context, command, token, &mut state, limits)?;
            if !command.allow_interspersed_args {
                state.options_enabled = false;
            }
            index += 1;
            continue;
        }
        if let Some(registration) = semantic_command
            .declared_registrations()
            .into_iter()
            .find(|registration| registration.name == token)
        {
            return Ok((
                state,
                Some((
                    registration.name.to_owned(),
                    registration.command,
                    semantic_command,
                    index + 1,
                )),
            ));
        }
        if let Some(chain_parent) = chain_parent {
            if let Some(registration) = chain_parent
                .declared_registrations()
                .into_iter()
                .find(|registration| registration.name == token)
            {
                return Ok((
                    state,
                    Some((
                        registration.name.to_owned(),
                        registration.command,
                        chain_parent,
                        index + 1,
                    )),
                ));
            }
        }
        store_positional(context, command, token, &mut state, limits)?;
        index += 1;
    }
    Ok((state, None))
}

fn completion_defaults(
    command: &dyn CommandLike,
    request: &StructuredCompletionRequest,
    graph: &GraphIds,
) -> Result<HashMap<String, ClickValue>, CompletionError> {
    let declaration = base_command(command)?;
    let conversion_context = TypeConversionContext::new(
        &request.logical_cwd,
        request.host.filesystem().map(Arc::as_ref),
        request.invocation_limits.path_bytes,
    )
    .map_err(|error| CompletionError::InvalidRequest(error.to_string()))?;
    let mut defaults = HashMap::new();
    for (index, option) in declaration.options.iter().enumerate() {
        check_cancelled(request)?;
        let parameter_id = graph.parameter_id(command, true, index)?;
        match request
            .default_overrides
            .iter()
            .find(|entry| entry.parameter_id() == parameter_id)
        {
            Some(ParameterDefaultOverride::Set { value, .. }) => {
                defaults.insert(option.name().to_owned(), value.clone());
            }
            Some(ParameterDefaultOverride::Delete { .. }) => {
                defaults.insert(option.name().to_owned(), ClickValue::Unset);
            }
            None => {
                if let Some(raw) = option.default.as_deref() {
                    let converted = catch_unwind(AssertUnwindSafe(|| {
                        option.convert_value(raw, conversion_context)
                    }));
                    check_cancelled(request)?;
                    let converted = converted.map_err(|_| CompletionError::CallbackPanicked)?;
                    let value =
                        converted.map_err(|error| default_conversion_error(parameter_id, error))?;
                    defaults.insert(option.name().to_owned(), value);
                } else {
                    defaults.insert(option.name().to_owned(), ClickValue::Unset);
                }
            }
        }
    }
    for (index, argument) in declaration.arguments.iter().enumerate() {
        check_cancelled(request)?;
        let parameter_id = graph.parameter_id(command, false, index)?;
        match request
            .default_overrides
            .iter()
            .find(|entry| entry.parameter_id() == parameter_id)
        {
            Some(ParameterDefaultOverride::Set { value, .. }) => {
                defaults.insert(argument.name().to_owned(), value.clone());
            }
            Some(ParameterDefaultOverride::Delete { .. }) => {
                defaults.insert(argument.name().to_owned(), ClickValue::Unset);
            }
            None => {
                if let Some(raw) = argument.default_value() {
                    let converted = catch_unwind(AssertUnwindSafe(|| {
                        argument.convert_value(raw, conversion_context)
                    }));
                    check_cancelled(request)?;
                    let converted = converted.map_err(|_| CompletionError::CallbackPanicked)?;
                    let value =
                        converted.map_err(|error| default_conversion_error(parameter_id, error))?;
                    defaults.insert(argument.name().to_owned(), value);
                } else {
                    defaults.insert(argument.name().to_owned(), ClickValue::Unset);
                }
            }
        }
    }
    Ok(defaults)
}

fn default_conversion_error(parameter_id: u64, error: TypeConversionError) -> CompletionError {
    match error {
        TypeConversionError::InvalidValue(message) => CompletionError::InvalidGraph(format!(
            "default for parameter {parameter_id} is invalid: {message}"
        )),
        TypeConversionError::Click(error) => hard_conversion_error(error),
    }
}

fn hard_conversion_error(error: crate::error::ClickError) -> CompletionError {
    let stable_code = error.kind().map_or(0, |kind| u64::from(kind as u32));
    CompletionError::ConversionFailed {
        stable_code,
        message: error.to_string(),
    }
}

fn context_limit_error(error: crate::error::ClickError) -> CompletionError {
    match error {
        crate::error::ClickError::HostResponseLimitExceeded {
            actual, maximum, ..
        } => CompletionError::ProviderLimitExceeded { actual, maximum },
        crate::error::ClickError::ExecutionLimitExceeded {
            actual, maximum, ..
        } => CompletionError::ExecutionLimitExceeded { actual, maximum },
        error => hard_conversion_error(error),
    }
}

fn find_long_option(command: &Command, spelling: &str) -> Option<usize> {
    command
        .options
        .iter()
        .position(|option| option.long.iter().any(|name| name == spelling))
}

fn find_option(command: &Command, spelling: &str) -> Option<usize> {
    command.options.iter().position(|option| {
        option.long.iter().any(|name| name == spelling)
            || option.short.iter().any(|name| name == spelling)
    })
}

fn option_arity(option: &crate::option::ClickOption) -> usize {
    match option.nargs() {
        Nargs::Count(count) => count,
        Nargs::Optional => 1,
        Nargs::Variadic => 1,
    }
}

fn consume_option(
    context: &mut crate::context::Context,
    option: &crate::option::ClickOption,
    option_index: usize,
    tokens: &[String],
    start: usize,
    state: &mut PartialParseState,
    limits: CompletionLimits,
) -> Result<usize, CompletionError> {
    if option.count {
        let current = context
            .get_param(option.name())
            .and_then(|value| match value {
                ClickValue::I64(value) => Some(*value),
                _ => None,
            })
            .unwrap_or(0);
        context
            .params_mut()
            .insert(option.name().to_owned(), ClickValue::I64(current + 1));
        state.successful_options.insert(option.name().to_owned());
        return Ok(1);
    }
    if option.is_flag {
        let value = if option.is_bool_flag {
            Ok(ClickValue::Bool(true))
        } else {
            let conversion_context = completion_conversion_context(context)?;
            let converted = catch_unwind(AssertUnwindSafe(|| {
                option.convert_value(
                    option.flag_value.as_deref().unwrap_or("true"),
                    conversion_context,
                )
            }));
            if cancellation_requested(context) {
                return Err(CompletionError::Cancelled);
            }
            converted.map_err(|_| CompletionError::CallbackPanicked)?
        };
        if cancellation_requested(context) {
            return Err(CompletionError::Cancelled);
        }
        match value {
            Ok(value) => {
                context.params_mut().insert(option.name().to_owned(), value);
                state.successful_options.insert(option.name().to_owned());
            }
            Err(TypeConversionError::InvalidValue(error)) => {
                push_diagnostic(
                    state,
                    format!("{}: {error}", option.human_readable_name()),
                    limits,
                )?;
                context
                    .params_mut()
                    .insert(option.name().to_owned(), ClickValue::Unset);
            }
            Err(TypeConversionError::Click(error)) => return Err(hard_conversion_error(error)),
        }
        return Ok(1);
    }
    let arity = option_arity(option);
    let available = tokens.len().saturating_sub(start + 1).min(arity);
    if available < arity {
        state.pending_value = Some(PendingValue {
            option_index,
            value_index: available,
        });
        return Ok(1 + available);
    }
    let values = &tokens[start + 1..start + 1 + arity];
    store_option_values(context, option, values, state, limits)?;
    Ok(1 + arity)
}

fn consume_short_cluster(
    context: &mut crate::context::Context,
    command: &Command,
    token: &str,
    state: &mut PartialParseState,
    limits: CompletionLimits,
) -> Result<bool, CompletionError> {
    for (offset, character) in token[1..].char_indices() {
        let spelling = format!("-{character}");
        let Some(option_index) = find_option(command, &spelling) else {
            return Ok(false);
        };
        let option = &command.options[option_index];
        if option.count || option.is_flag {
            consume_option(context, option, option_index, &[], 0, state, limits)?;
            continue;
        }
        let value_start = 1 + offset + character.len_utf8();
        if value_start < token.len() {
            store_option_values(
                context,
                option,
                &[token[value_start..].to_owned()],
                state,
                limits,
            )?;
        } else {
            state.pending_value = Some(PendingValue {
                option_index,
                value_index: 0,
            });
        }
        return Ok(true);
    }
    Ok(true)
}

fn store_option_values(
    context: &mut crate::context::Context,
    option: &crate::option::ClickOption,
    values: &[String],
    state: &mut PartialParseState,
    limits: CompletionLimits,
) -> Result<(), CompletionError> {
    let conversion_context = completion_conversion_context(context)?;
    let converted = catch_unwind(AssertUnwindSafe(|| {
        if values.len() == 1 {
            option.convert_value(&values[0], conversion_context)
        } else {
            option.convert_values(values, conversion_context)
        }
    }));
    if cancellation_requested(context) {
        return Err(CompletionError::Cancelled);
    }
    let converted = converted.map_err(|_| CompletionError::CallbackPanicked)?;
    match converted {
        Ok(value) => {
            if option.multiple() {
                let entry = context
                    .params_mut()
                    .entry(option.name().to_owned())
                    .or_insert_with(|| ClickValue::List(Vec::new()));
                if entry.is_unset() {
                    *entry = ClickValue::List(Vec::new());
                }
                let ClickValue::List(accumulated) = entry else {
                    return Err(CompletionError::InvalidGraph(
                        "multiple option context value is not a list".to_owned(),
                    ));
                };
                match value {
                    ClickValue::List(values) => accumulated.extend(values),
                    value => accumulated.push(value),
                }
            } else {
                context.params_mut().insert(option.name().to_owned(), value);
            }
            state.successful_options.insert(option.name().to_owned());
        }
        Err(TypeConversionError::InvalidValue(error)) => {
            push_diagnostic(
                state,
                format!("{}: {error}", option.human_readable_name()),
                limits,
            )?;
            context
                .params_mut()
                .insert(option.name().to_owned(), ClickValue::Unset);
        }
        Err(TypeConversionError::Click(error)) => return Err(hard_conversion_error(error)),
    }
    Ok(())
}

fn store_positional(
    context: &mut crate::context::Context,
    command: &Command,
    value: &str,
    state: &mut PartialParseState,
    limits: CompletionLimits,
) -> Result<(), CompletionError> {
    let Some((argument_index, _)) = next_argument(command, &state.positional_counts) else {
        push_diagnostic(state, format!("unexpected argument {value:?}"), limits)?;
        return Ok(());
    };
    let argument = &command.arguments[argument_index];
    state.positional_counts[argument_index] += 1;
    state.positional_values[argument_index].push(value.to_owned());
    let complete_value = match argument.nargs() {
        Nargs::Count(required) => state.positional_counts[argument_index] == required,
        Nargs::Optional | Nargs::Variadic => true,
    };
    if !complete_value {
        return Ok(());
    }
    let raw_values = if argument.nargs().is_variadic() {
        vec![value.to_owned()]
    } else {
        state.positional_values[argument_index].clone()
    };
    let conversion_context = completion_conversion_context(context)?;
    let converted = catch_unwind(AssertUnwindSafe(|| {
        if raw_values.len() == 1 {
            argument.convert_value(&raw_values[0], conversion_context)
        } else {
            argument
                .type_converter()
                .convert_values(&raw_values, conversion_context)
        }
    }));
    if cancellation_requested(context) {
        return Err(CompletionError::Cancelled);
    }
    let converted = converted.map_err(|_| CompletionError::CallbackPanicked)?;
    match converted {
        Ok(converted) if argument.multiple() || argument.nargs().is_variadic() => {
            let entry = context
                .params_mut()
                .entry(argument.name().to_owned())
                .or_insert_with(|| ClickValue::List(Vec::new()));
            if entry.is_unset() {
                *entry = ClickValue::List(Vec::new());
            }
            if let ClickValue::List(values) = entry {
                values.push(converted);
            }
        }
        Ok(converted) => {
            context
                .params_mut()
                .insert(argument.name().to_owned(), converted);
        }
        Err(TypeConversionError::InvalidValue(error)) => {
            push_diagnostic(
                state,
                format!("{}: {error}", argument.human_readable_name()),
                limits,
            )?;
            context
                .params_mut()
                .insert(argument.name().to_owned(), ClickValue::Unset);
        }
        Err(TypeConversionError::Click(error)) => return Err(hard_conversion_error(error)),
    }
    Ok(())
}

fn completion_conversion_context(
    context: &crate::context::Context,
) -> Result<TypeConversionContext<'_>, CompletionError> {
    TypeConversionContext::new(
        context.logical_cwd(),
        context.host().filesystem().map(Arc::as_ref),
        context.path_byte_limit(),
    )
    .map_err(|error| CompletionError::InvalidRequest(error.to_string()))
}

fn push_diagnostic(
    state: &mut PartialParseState,
    diagnostic: String,
    limits: CompletionLimits,
) -> Result<(), CompletionError> {
    if state.diagnostics.len() >= limits.max_diagnostics {
        return Err(CompletionError::LimitExceeded("diagnostic count"));
    }
    state.diagnostics.push(diagnostic);
    Ok(())
}

fn next_argument(command: &Command, counts: &[usize]) -> Option<(usize, usize)> {
    for (index, argument) in command.arguments.iter().enumerate() {
        let count = counts.get(index).copied().unwrap_or(0);
        match argument.nargs() {
            Nargs::Count(required) if count < required => return Some((index, count)),
            Nargs::Optional if count == 0 => return Some((index, 0)),
            Nargs::Variadic => return Some((index, count)),
            _ if argument.multiple() => return Some((index, count)),
            _ => {}
        }
    }
    None
}

fn select_items(
    semantic_command: &dyn CommandLike,
    command: &Command,
    context: &crate::context::Context,
    state: &PartialParseState,
    request: &StructuredCompletionRequest,
    graph: &GraphIds,
    command_node_id: u64,
) -> Result<(CompletionTarget, Vec<StructuredCompletionItem>), CompletionError> {
    if let Some((spelling, fragment)) = request.incomplete.split_once('=') {
        if let Some(option_index) = find_long_option(command, spelling) {
            let option = &command.options[option_index];
            if option_accepts_value(option) {
                let parameter_id = graph.parameter_id(semantic_command, true, option_index)?;
                let items = parameter_items(
                    option,
                    context,
                    fragment,
                    Some(format!("{spelling}=")),
                    request,
                    command_node_id,
                    parameter_id,
                )?;
                return Ok((
                    CompletionTarget::OptionValue {
                        parameter_id,
                        value_index: 0,
                    },
                    items,
                ));
            }
        }
    }
    if let Some(pending) = state.pending_value {
        let option = &command.options[pending.option_index];
        let parameter_id = graph.parameter_id(semantic_command, true, pending.option_index)?;
        let items = parameter_items(
            option,
            context,
            &request.incomplete,
            None,
            request,
            command_node_id,
            parameter_id,
        )?;
        return Ok((
            CompletionTarget::OptionValue {
                parameter_id,
                value_index: pending.value_index as u64,
            },
            items,
        ));
    }
    if state.options_enabled && request.incomplete.starts_with('-') {
        return Ok((
            CompletionTarget::OptionName { command_node_id },
            option_name_items(
                semantic_command,
                command,
                context,
                &request.incomplete,
                graph,
                request,
                state,
            )?,
        ));
    }

    let mut items = Vec::new();
    let registration_entries = registrations(semantic_command);
    if !registration_entries.is_empty() {
        for (name, child) in registration_entries {
            check_cancelled(request)?;
            if child.is_hidden() || !name.starts_with(&request.incomplete) {
                continue;
            }
            let help = nonempty(child.get_short_help());
            items.push(StructuredCompletionItem {
                value: name.clone(),
                kind: CompletionKind::Plain,
                help,
                source: CompletionSource::Registration,
                command_node_id: graph.node_id(child)?,
                parameter_id: None,
                registration_id: Some(graph.registration_id(semantic_command, &name)?),
                deprecated: base_command(child)?.deprecated.is_some(),
            });
        }
    }

    let argument_target = next_argument(command, &state.positional_counts);
    if let Some((argument_index, value_index)) = argument_target {
        let argument = &command.arguments[argument_index];
        let parameter_id = graph.parameter_id(semantic_command, false, argument_index)?;
        items.extend(argument_items(
            argument,
            context,
            &request.incomplete,
            request,
            command_node_id,
            parameter_id,
        )?);
        return Ok((
            CompletionTarget::ArgumentValue {
                parameter_id,
                value_index: value_index as u64,
            },
            items,
        ));
    }
    if state.options_enabled && request.incomplete.is_empty() {
        items.extend(option_name_items(
            semantic_command,
            command,
            context,
            "",
            graph,
            request,
            state,
        )?);
    }
    let target = if !registrations(semantic_command).is_empty() {
        CompletionTarget::CommandRegistration {
            parent_node_id: command_node_id,
        }
    } else {
        CompletionTarget::None
    };
    Ok((target, items))
}

fn option_name_items(
    semantic_command: &dyn CommandLike,
    command: &Command,
    context: &crate::context::Context,
    incomplete: &str,
    graph: &GraphIds,
    request: &StructuredCompletionRequest,
    state: &PartialParseState,
) -> Result<Vec<StructuredCompletionItem>, CompletionError> {
    let command_node_id = graph.node_id(semantic_command)?;
    let mut items = Vec::new();
    for (index, option) in command.options.iter().enumerate() {
        check_cancelled(request)?;
        if option.hidden()
            || (state.successful_options.contains(option.name())
                && !option.multiple()
                && !option.count)
        {
            continue;
        }
        let parameter_id = graph.parameter_id(semantic_command, true, index)?;
        for spelling in option.long.iter().chain(&option.short) {
            check_cancelled(request)?;
            if spelling.starts_with(incomplete) {
                items.push(StructuredCompletionItem {
                    value: spelling.clone(),
                    kind: CompletionKind::Plain,
                    help: option.help().and_then(nonempty_ref),
                    source: CompletionSource::Parameter,
                    command_node_id,
                    parameter_id: Some(parameter_id),
                    registration_id: None,
                    deprecated: option.config.deprecated.is_some(),
                });
            }
        }
    }
    if let Some(help) = command.get_help_option(context) {
        let parameter_id = SYNTHETIC_PARAMETER_ID_BIT | command_node_id;
        for spelling in help.long.iter().chain(&help.short) {
            check_cancelled(request)?;
            if spelling.starts_with(incomplete) {
                items.push(StructuredCompletionItem {
                    value: spelling.clone(),
                    kind: CompletionKind::Plain,
                    help: help.help().and_then(nonempty_ref),
                    source: CompletionSource::BuiltIn,
                    command_node_id,
                    parameter_id: Some(parameter_id),
                    registration_id: None,
                    deprecated: false,
                });
            }
        }
    }
    Ok(items)
}

fn parameter_items(
    option: &crate::option::ClickOption,
    context: &crate::context::Context,
    incomplete: &str,
    prefix: Option<String>,
    request: &StructuredCompletionRequest,
    command_node_id: u64,
    parameter_id: u64,
) -> Result<Vec<StructuredCompletionItem>, CompletionError> {
    let callback = option.has_shell_complete_callback();
    check_cancelled(request)?;
    let callback_result = catch_unwind(AssertUnwindSafe(|| {
        option.get_completions(context, incomplete)
    }));
    check_cancelled(request)?;
    let legacy = callback_result
        .map_err(|_| CompletionError::CallbackPanicked)?
        .map_err(CompletionError::from)?;
    provider_items(
        legacy,
        ProviderItemRequest {
            callback,
            converter_name: option.type_converter().name(),
            incomplete,
            prefix: prefix.as_deref(),
            request,
            command_node_id,
            parameter_id,
            deprecated: option.config.deprecated.is_some(),
        },
    )
}

fn argument_items(
    argument: &crate::argument::Argument,
    context: &crate::context::Context,
    incomplete: &str,
    request: &StructuredCompletionRequest,
    command_node_id: u64,
    parameter_id: u64,
) -> Result<Vec<StructuredCompletionItem>, CompletionError> {
    let callback = argument.has_shell_complete_callback();
    check_cancelled(request)?;
    let callback_result = catch_unwind(AssertUnwindSafe(|| {
        argument.get_completions(context, incomplete)
    }));
    check_cancelled(request)?;
    let legacy = callback_result
        .map_err(|_| CompletionError::CallbackPanicked)?
        .map_err(CompletionError::from)?;
    provider_items(
        legacy,
        ProviderItemRequest {
            callback,
            converter_name: argument.type_converter().name(),
            incomplete,
            prefix: None,
            request,
            command_node_id,
            parameter_id,
            deprecated: argument.config.deprecated.is_some(),
        },
    )
}

struct ProviderItemRequest<'a> {
    callback: bool,
    converter_name: &'a str,
    incomplete: &'a str,
    prefix: Option<&'a str>,
    request: &'a StructuredCompletionRequest,
    command_node_id: u64,
    parameter_id: u64,
    deprecated: bool,
}

fn provider_items(
    legacy: Vec<CompletionItem>,
    input: ProviderItemRequest<'_>,
) -> Result<Vec<StructuredCompletionItem>, CompletionError> {
    let ProviderItemRequest {
        callback,
        converter_name,
        incomplete,
        prefix,
        request,
        command_node_id,
        parameter_id,
        deprecated,
    } = input;
    let is_path = !callback && matches!(converter_name, "PATH" | "FILE" | "DIRECTORY");
    let legacy = if is_path {
        filesystem_items(request, incomplete, converter_name)?
    } else {
        legacy
    };
    if legacy.len() > request.limits.max_items {
        return Err(CompletionError::LimitExceeded("item count"));
    }
    let mut items = Vec::with_capacity(legacy.len());
    for item in legacy {
        check_cancelled(request)?;
        items.push(StructuredCompletionItem {
            value: prefix.map_or(item.value.clone(), |prefix| {
                format!("{prefix}{}", item.value)
            }),
            kind: CompletionKind::from_legacy(&item.completion_type)?,
            help: item.help,
            source: if callback {
                CompletionSource::Callback
            } else {
                CompletionSource::Parameter
            },
            command_node_id,
            parameter_id: Some(parameter_id),
            registration_id: None,
            deprecated,
        });
    }
    Ok(items)
}

fn filesystem_items(
    request: &StructuredCompletionRequest,
    incomplete: &str,
    converter_name: &str,
) -> Result<Vec<CompletionItem>, CompletionError> {
    let filesystem = request
        .host
        .filesystem()
        .ok_or(CompletionError::FilesystemUnavailable)?;
    let (parent, prefix, separator) = split_logical_incomplete(incomplete, request.path_flavor);
    let logical_parent = request
        .logical_cwd
        .resolve(if parent.is_empty() { "." } else { parent })
        .map_err(|error| CompletionError::InvalidRequest(error.to_string()))?;
    check_cancelled(request)?;
    let host_result = catch_unwind(AssertUnwindSafe(|| {
        filesystem.read_dir(logical_parent.absolute_path())
    }));
    check_cancelled(request)?;
    let entries = match host_result {
        Err(_) => return Err(CompletionError::FilesystemHostPanicked),
        Ok(result) => match result {
            Ok(entries) => entries,
            Err(FilesystemHostError::NotFound | FilesystemHostError::NotDirectory) => {
                return Ok(Vec::new());
            }
            Err(FilesystemHostError::Denied {
                stable_code,
                message,
            }) => {
                return Err(CompletionError::FilesystemDenied {
                    stable_code: stable_code.into(),
                    message,
                });
            }
            Err(FilesystemHostError::IoError {
                stable_code,
                message,
            }) => {
                return Err(CompletionError::FilesystemIoError {
                    stable_code: stable_code.into(),
                    message,
                });
            }
            Err(FilesystemHostError::ProtocolError { violation }) => {
                return Err(CompletionError::FilesystemProtocolError {
                    message: violation.to_owned(),
                });
            }
            Err(FilesystemHostError::ResponseLimitExceeded { actual, maximum }) => {
                return Err(CompletionError::FilesystemResponseLimitExceeded { actual, maximum });
            }
            Err(FilesystemHostError::AdapterPanicked) => {
                return Err(CompletionError::FilesystemHostPanicked);
            }
            Err(FilesystemHostError::ReentryDenied) => {
                return Err(CompletionError::FilesystemReentryDenied);
            }
            Err(FilesystemHostError::Cancelled { .. }) => return Err(CompletionError::Cancelled),
            Err(FilesystemHostError::ExecutionLimitExceeded { actual, maximum }) => {
                return Err(CompletionError::ExecutionLimitExceeded { actual, maximum });
            }
        },
    };
    if entries.completeness() == DirectoryListingCompleteness::Truncated {
        return Err(CompletionError::LimitExceeded(
            "filesystem listing completeness",
        ));
    }
    let entries = entries.into_entries();
    if entries.len()
        > request
            .limits
            .max_filesystem_entries
            .min(request.invocation_limits.directory_entries as usize)
    {
        return Err(CompletionError::LimitExceeded("filesystem entry count"));
    }
    let mut items = Vec::new();
    for entry in entries {
        check_cancelled(request)?;
        if entry.name == "." || entry.name == ".." || !entry.name.starts_with(prefix) {
            continue;
        }
        let kind = match entry.kind {
            FileKind::Directory if converter_name != "FILE" => "dir",
            FileKind::File | FileKind::Symlink if converter_name != "DIRECTORY" => "file",
            _ => continue,
        };
        let value = if parent.is_empty() {
            entry.name
        } else {
            format!("{parent}{separator}{}", entry.name)
        };
        items.push(CompletionItem::with_type(value, kind));
    }
    items.sort_by(|left, right| {
        left.value
            .as_bytes()
            .cmp(right.value.as_bytes())
            .then_with(|| left.completion_type.cmp(&right.completion_type))
    });
    Ok(items)
}

fn split_logical_incomplete(incomplete: &str, flavor: PathFlavor) -> (&str, &str, char) {
    let (split, separator) = match flavor {
        PathFlavor::Posix => (incomplete.rfind('/'), '/'),
        PathFlavor::Windows => (incomplete.rfind(['/', '\\']), '\\'),
    };
    match split {
        Some(index) => (&incomplete[..index], &incomplete[index + 1..], separator),
        None => ("", incomplete, separator),
    }
}

fn enforce_result_limits(
    result: &StructuredCompletionResult,
    limits: CompletionLimits,
) -> Result<(), CompletionError> {
    if result.items.len() > limits.max_items {
        return Err(CompletionError::LimitExceeded("item count"));
    }
    if projected_result_size(result).map_or(true, |bytes| bytes > limits.max_result_bytes) {
        return Err(CompletionError::LimitExceeded("result byte"));
    }
    Ok(())
}

fn projected_result_size(result: &StructuredCompletionResult) -> Option<usize> {
    // u32 outcome + 32-byte graph fingerprint + optional u64 active ID,
    // registration count + target kind/slots + item and diagnostic counts.
    let mut bytes = 97usize;
    bytes = bytes.checked_add(result.registration_path.len().checked_mul(8)?)?;
    for item in &result.items {
        // u64 value length + u32 kind + u8 help tag + u64 help length +
        // u32 source + u64 command ID + two (u8 tag + u64 ID) + u8 bool.
        bytes = bytes.checked_add(52)?;
        bytes = bytes.checked_add(item.value.len())?;
        bytes = bytes.checked_add(item.help.as_deref().map_or(0, str::len))?;
    }
    for diagnostic in &result.diagnostics {
        bytes = bytes.checked_add(8)?.checked_add(diagnostic.len())?;
    }
    if let Some(error) = &result.error {
        bytes = bytes.checked_add(5)?.checked_add(error.to_string().len())?;
    }
    Some(bytes)
}

fn nonempty(value: String) -> Option<String> {
    (!value.is_empty()).then_some(value)
}

fn nonempty_ref(value: &str) -> Option<String> {
    (!value.is_empty()).then(|| value.to_owned())
}

/// Build an ambient shell completion option adapter.
///
/// This returns options that can be added to a command to enable
/// shell completion script generation.
///
/// # Example
///
/// ```
/// use click::completion::make_completion_option;
///
/// let opt = make_completion_option("_MYAPP_COMPLETE");
/// assert!(!opt.is_completion_requested());
/// ```
pub fn make_completion_option(complete_var: &str) -> CompletionOption {
    CompletionOption {
        complete_var: complete_var.to_string(),
    }
}

/// Configuration for an ambient shell completion option.
///
/// Its query and handling methods read the configured process environment
/// variable; handling a completion request may write to process stdout.
#[derive(Debug, Clone)]
pub struct CompletionOption {
    /// The environment variable that triggers completion.
    pub complete_var: String,
}

impl CompletionOption {
    /// Check if completion is requested via environment variable.
    pub fn is_completion_requested(&self) -> bool {
        env::var(&self.complete_var).is_ok()
    }

    /// Get the completion shell type if completion is requested.
    pub fn get_completion_shell(&self) -> Option<String> {
        env::var(&self.complete_var).ok().and_then(|val| {
            // Values are like "bash_complete", "bash_source", etc.
            let parts: Vec<&str> = val.split('_').collect();
            if parts.len() >= 2 {
                Some(parts[0].to_string())
            } else {
                None
            }
        })
    }

    /// Check if this is a "source" request (print the completion script).
    pub fn is_source_request(&self) -> bool {
        env::var(&self.complete_var)
            .map(|v| v.ends_with("_source"))
            .unwrap_or(false)
    }

    /// Handle completion if requested.
    ///
    /// Returns `true` if completion was handled and the program should exit.
    pub fn handle_completion(&self, cmd: &dyn CommandLike, prog_name: &str) -> bool {
        if !self.is_completion_requested() {
            return false;
        }

        if let Some(shell) = self.get_completion_shell() {
            if self.is_source_request() {
                // Print the completion script
                if let Some(completer) = get_completion_class(&shell) {
                    println!("{}", completer.get_source(prog_name, &self.complete_var));
                }
            } else {
                // Generate completions
                shell_complete(cmd, prog_name, &self.complete_var);
            }
            return true;
        }

        false
    }
}

// =============================================================================
// Tests
// =============================================================================

#[cfg(test)]
mod tests {
    use super::*;
    use crate::group::Group;

    #[cfg(unix)]
    #[test]
    fn ambient_filesystem_maps_posix_enotdir_on_msrv() {
        assert_eq!(
            map_io_filesystem_error(io::Error::from_raw_os_error(20)),
            FilesystemHostError::NotDirectory
        );
    }

    #[cfg(windows)]
    #[test]
    fn ambient_filesystem_maps_windows_error_directory_on_msrv() {
        assert_eq!(
            map_io_filesystem_error(io::Error::from_raw_os_error(267)),
            FilesystemHostError::NotDirectory
        );
    }

    #[test]
    fn test_get_completion_class() {
        assert!(get_completion_class("bash").is_some());
        assert!(get_completion_class("zsh").is_some());
        assert!(get_completion_class("fish").is_some());
        assert!(get_completion_class("unknown").is_none());

        // Case insensitive
        assert!(get_completion_class("BASH").is_some());
        assert!(get_completion_class("Zsh").is_some());
    }

    #[test]
    fn test_shell_names() {
        let bash = BashComplete;
        assert_eq!(bash.name(), "bash");

        let zsh = ZshComplete;
        assert_eq!(zsh.name(), "zsh");

        let fish = FishComplete;
        assert_eq!(fish.name(), "fish");
    }

    #[test]
    fn test_list_shells() {
        let shells = list_shells();
        assert!(shells.contains(&"bash"));
        assert!(shells.contains(&"zsh"));
        assert!(shells.contains(&"fish"));
    }

    #[test]
    fn test_bash_source_template() {
        let bash = BashComplete;
        let source = bash.get_source("myapp", "_MYAPP_COMPLETE");

        assert!(source.contains("myapp"));
        assert!(source.contains("_MYAPP_COMPLETE"));
        assert!(source.contains("_myapp_completion"));
        assert!(source.contains("COMP_WORDS"));
        assert!(source.contains("COMP_CWORD"));
    }

    #[test]
    fn test_zsh_source_template() {
        let zsh = ZshComplete;
        let source = zsh.get_source("myapp", "_MYAPP_COMPLETE");

        assert!(source.contains("#compdef myapp"));
        assert!(source.contains("_MYAPP_COMPLETE"));
        assert!(source.contains("_myapp_completion"));
    }

    #[test]
    fn test_fish_source_template() {
        let fish = FishComplete;
        let source = fish.get_source("myapp", "_MYAPP_COMPLETE");

        assert!(source.contains("function _myapp_completion"));
        assert!(source.contains("_MYAPP_COMPLETE"));
        assert!(source.contains("complete -c myapp"));
    }

    #[test]
    fn test_bash_format_completion() {
        let bash = BashComplete;

        let item = CompletionItem::new("--help");
        assert_eq!(bash.format_completion(&item), "plain,--help");

        let item_with_help = CompletionItem::new("--name").with_help("Specify name");
        assert_eq!(bash.format_completion(&item_with_help), "plain,--name");
    }

    #[test]
    fn test_zsh_format_completion() {
        let zsh = ZshComplete;

        let item = CompletionItem::new("--help");
        assert_eq!(zsh.format_completion(&item), "plain\n--help\n_");

        let item_with_help = CompletionItem::new("--name").with_help("Specify name");
        assert_eq!(
            zsh.format_completion(&item_with_help),
            "plain\n--name\nSpecify name"
        );
    }

    #[test]
    fn test_fish_format_completion() {
        let fish = FishComplete;

        let item = CompletionItem::new("--help");
        assert_eq!(fish.format_completion(&item), "plain,--help");

        let item_file = CompletionItem::with_type("path", "file");
        assert_eq!(fish.format_completion(&item_file), "file,path");
    }

    #[test]
    fn test_completion_args_default() {
        let args = CompletionArgs::default();
        assert!(args.args.is_empty());
        assert!(args.incomplete.is_empty());
    }

    #[test]
    fn test_get_completions_empty() {
        let cmd = Command::new("test").build();
        let completions = get_completions(&cmd, "test", &[], "");

        // Should at least have --help
        assert!(completions.iter().any(|c| c.value == "--help"));
    }

    #[test]
    fn test_get_completions_options() {
        let cmd = Command::new("test")
            .option(
                crate::option::ClickOption::new(&["--name", "-n"])
                    .help("The name")
                    .build(),
            )
            .build();

        let completions = get_completions(&cmd, "test", &[], "--");

        assert!(completions.iter().any(|c| c.value == "--name"));
        assert!(completions.iter().any(|c| c.value == "--help"));
    }

    #[test]
    fn test_get_completions_subcommands() {
        let group = Group::new("cli")
            .command(Command::new("init").help("Initialize").build())
            .command(Command::new("build").help("Build").build())
            .build();

        let completions = get_completions(&group, "cli", &[], "");

        assert!(completions.iter().any(|c| c.value == "init"));
        assert!(completions.iter().any(|c| c.value == "build"));
    }

    #[test]
    fn test_get_completions_subcommand_prefix() {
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
    fn test_completion_option() {
        let opt = make_completion_option("_TEST_COMPLETE");
        assert_eq!(opt.complete_var, "_TEST_COMPLETE");
    }

    #[test]
    fn test_completion_option_not_requested() {
        // Clear any existing env var
        env::remove_var("_TEST_COMPLETE");

        let opt = make_completion_option("_TEST_COMPLETE");
        assert!(!opt.is_completion_requested());
        assert!(opt.get_completion_shell().is_none());
        assert!(!opt.is_source_request());
    }

    #[test]
    fn test_prog_name_with_dash() {
        let bash = BashComplete;
        let source = bash.get_source("my-app", "_MY_APP_COMPLETE");

        // Function name should have underscore, not dash
        assert!(source.contains("_my_app_completion"));
    }

    // =========================================================================
    // Tests for argument completions
    // =========================================================================

    #[test]
    fn test_get_completions_argument_with_choice_type() {
        use crate::argument::Argument;
        use crate::types::Choice;

        let cmd = Command::new("test")
            .argument(
                Argument::new("format")
                    .type_(Choice::new(["json", "xml", "yaml"]))
                    .build(),
            )
            .build();

        let completions = get_completions(&cmd, "test", &[], "j");

        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].value, "json");
    }

    #[test]
    fn test_get_completions_argument_with_custom_callback() {
        use crate::argument::Argument;

        let cmd = Command::new("test")
            .argument(
                Argument::new("filename")
                    .shell_complete(|_ctx, incomplete| {
                        Ok(vec![
                            CompletionItem::new(format!("{}.txt", incomplete)),
                            CompletionItem::new(format!("{}.md", incomplete)),
                        ])
                    })
                    .build(),
            )
            .build();

        let completions = get_completions(&cmd, "test", &[], "file");

        assert_eq!(completions.len(), 2);
        assert!(completions.iter().any(|c| c.value == "file.txt"));
        assert!(completions.iter().any(|c| c.value == "file.md"));
    }

    #[test]
    fn test_get_completions_second_argument() {
        use crate::argument::Argument;
        use crate::types::Choice;

        let cmd = Command::new("test")
            .argument(Argument::new("first").build())
            .argument(
                Argument::new("second")
                    .type_(Choice::new(["a", "b", "c"]))
                    .build(),
            )
            .build();

        // First argument has no completions (STRING type)
        let completions = get_completions(&cmd, "test", &[], "x");
        assert!(completions.is_empty());

        // Second argument should complete after first is provided
        let completions = get_completions(&cmd, "test", &["value1".to_string()], "a");
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].value, "a");
    }

    #[test]
    fn test_get_completions_variadic_argument() {
        use crate::argument::Argument;
        use crate::types::Choice;

        let cmd = Command::new("test")
            .argument(
                Argument::new("files")
                    .multiple()
                    .type_(Choice::new(["foo.txt", "bar.txt", "baz.txt"]))
                    .build(),
            )
            .build();

        // First value
        let completions = get_completions(&cmd, "test", &[], "f");
        assert_eq!(completions.len(), 1);
        assert_eq!(completions[0].value, "foo.txt");

        // Second value (variadic continues to complete)
        let completions = get_completions(&cmd, "test", &["foo.txt".to_string()], "b");
        assert_eq!(completions.len(), 2);
        assert!(completions.iter().any(|c| c.value == "bar.txt"));
        assert!(completions.iter().any(|c| c.value == "baz.txt"));
    }

    #[test]
    fn test_get_completions_no_more_arguments() {
        use crate::argument::Argument;

        let cmd = Command::new("test")
            .argument(Argument::new("single").build())
            .build();

        // After the single argument is provided, no more completions
        let completions = get_completions(&cmd, "test", &["value".to_string()], "x");
        // Should be empty (no more arguments to complete)
        // Note: options might still complete if incomplete doesn't start with '-'
        assert!(completions.is_empty());
    }
}
