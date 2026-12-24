//! Explicit, process-independent inputs and host capabilities for invocation.

use std::cell::RefCell;
use std::collections::{btree_map::Entry, BTreeMap, BTreeSet};
use std::fmt;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock, TryLockError, Weak};
use std::thread::{self, ThreadId};

use crate::error::{CancellationStage, ClickError};

/// Host-independent path syntax used by an invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum PathFlavor {
    /// POSIX path syntax.
    #[default]
    Posix,
    /// Windows path syntax.
    Windows,
}

/// Validation failure in structured invocation input.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostInputError {
    message: String,
}

impl HostInputError {
    pub(crate) fn new(message: impl Into<String>) -> Self {
        Self {
            message: message.into(),
        }
    }
}

impl fmt::Display for HostInputError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.message)
    }
}

impl std::error::Error for HostInputError {}

/// Closed, case-sensitive environment supplied to one invocation.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ClickEnvironment {
    entries: BTreeMap<String, String>,
}

impl ClickEnvironment {
    /// Create an empty environment. Structured invocation never inherits the
    /// process environment implicitly.
    pub fn empty() -> Self {
        Self::default()
    }

    /// Validate and copy environment entries.
    pub fn from_pairs<I, K, V>(pairs: I) -> Result<Self, HostInputError>
    where
        I: IntoIterator<Item = (K, V)>,
        K: Into<String>,
        V: Into<String>,
    {
        let mut entries = BTreeMap::new();
        for (key, value) in pairs {
            let key = key.into();
            let value = value.into();
            validate_environment_entry(&key, &value)?;
            match entries.entry(key) {
                Entry::Vacant(entry) => {
                    entry.insert(value);
                }
                Entry::Occupied(entry) => {
                    return Err(HostInputError::new(format!(
                        "duplicate environment key {:?}",
                        entry.key()
                    )));
                }
            }
        }
        Ok(Self { entries })
    }

    /// Look up an exact environment key.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.entries.get(key).map(String::as_str)
    }

    /// Iterate in canonical UTF-8 byte order.
    pub fn iter(&self) -> impl ExactSizeIterator<Item = (&str, &str)> {
        self.entries
            .iter()
            .map(|(key, value)| (key.as_str(), value.as_str()))
    }

    /// Number of entries.
    pub fn len(&self) -> usize {
        self.entries.len()
    }

    /// Whether the environment is empty.
    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }
}

fn validate_environment_entry(key: &str, value: &str) -> Result<(), HostInputError> {
    if key.is_empty() {
        return Err(HostInputError::new("environment key must not be empty"));
    }
    if key.contains('\0') || key.contains('=') {
        return Err(HostInputError::new(
            "environment key must not contain NUL or '='",
        ));
    }
    if value.contains('\0') {
        return Err(HostInputError::new(
            "environment value must not contain NUL",
        ));
    }
    Ok(())
}

/// Immutable logical working directory.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogicalCwd {
    path: String,
    flavor: PathFlavor,
}

/// Normalized logical path text plus the absolute path supplied to a host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LogicalPath {
    display_path: String,
    absolute_path: String,
    input_was_absolute: bool,
    flavor: PathFlavor,
}

impl LogicalPath {
    pub fn display_path(&self) -> &str {
        &self.display_path
    }

    pub fn absolute_path(&self) -> &str {
        &self.absolute_path
    }

    pub fn input_was_absolute(&self) -> bool {
        self.input_was_absolute
    }

    pub const fn flavor(&self) -> PathFlavor {
        self.flavor
    }
}

impl Default for LogicalCwd {
    fn default() -> Self {
        Self {
            path: "/".to_string(),
            flavor: PathFlavor::Posix,
        }
    }
}

impl LogicalCwd {
    /// Validate an absolute logical cwd under the selected path flavor.
    pub fn new(path: impl Into<String>, flavor: PathFlavor) -> Result<Self, HostInputError> {
        let path = path.into();
        if path.is_empty() || path.contains('\0') {
            return Err(HostInputError::new(
                "logical cwd must be non-empty UTF-8 without NUL",
            ));
        }
        let path = match flavor {
            PathFlavor::Posix => normalize_posix_absolute(&path)?,
            PathFlavor::Windows => normalize_windows_absolute(&path)?,
        };
        Ok(Self { path, flavor })
    }

    /// Logical path text.
    pub fn as_str(&self) -> &str {
        &self.path
    }

    /// Host-independent syntax used by this path.
    pub fn flavor(&self) -> PathFlavor {
        self.flavor
    }

    /// Normalize `input` and resolve relative text against this logical cwd.
    /// No process cwd, environment, home directory, or filesystem is read.
    pub fn resolve(&self, input: &str) -> Result<LogicalPath, HostInputError> {
        if input.is_empty() || input.contains('\0') {
            return Err(HostInputError::new(
                "logical path must be non-empty UTF-8 without NUL",
            ));
        }
        match self.flavor {
            PathFlavor::Posix => self.resolve_posix(input),
            PathFlavor::Windows => self.resolve_windows(input),
        }
    }

    fn resolve_posix(&self, input: &str) -> Result<LogicalPath, HostInputError> {
        let input_was_absolute = input.starts_with('/');
        let absolute_path = if input_was_absolute {
            normalize_posix_absolute(input)?
        } else {
            normalize_posix_absolute(&format!("{}/{}", self.path, input))?
        };
        let display_path = if input_was_absolute {
            absolute_path.clone()
        } else {
            normalize_relative_display(input, '/')
        };
        Ok(LogicalPath {
            display_path,
            absolute_path,
            input_was_absolute,
            flavor: self.flavor,
        })
    }

    fn resolve_windows(&self, input: &str) -> Result<LogicalPath, HostInputError> {
        let normalized = input.replace('/', "\\");
        let bytes = normalized.as_bytes();
        let input_was_absolute = normalized.starts_with("\\\\")
            || (bytes.len() >= 3
                && bytes[0].is_ascii_alphabetic()
                && bytes[1] == b':'
                && bytes[2] == b'\\');
        if !input_was_absolute
            && (normalized.starts_with('\\')
                || (bytes.len() >= 2 && bytes[0].is_ascii_alphabetic() && bytes[1] == b':'))
        {
            return Err(HostInputError::new(
                "logical path must not be drive-relative or rooted-current-drive",
            ));
        }
        let absolute_path = if input_was_absolute {
            normalize_windows_absolute(&normalized)?
        } else {
            normalize_windows_absolute(&format!("{}\\{}", self.path, normalized))?
        };
        let display_path = if input_was_absolute {
            absolute_path.clone()
        } else {
            normalize_windows_relative_display(&normalized)?
        };
        Ok(LogicalPath {
            display_path,
            absolute_path,
            input_was_absolute,
            flavor: self.flavor,
        })
    }
}

fn normalize_relative_display(input: &str, separator: char) -> String {
    let mut result: Vec<&str> = Vec::new();
    for component in input.split(separator) {
        match component {
            "" | "." => {}
            ".." if result.last().is_some_and(|value| *value != "..") => {
                result.pop();
            }
            value => result.push(value),
        }
    }
    if result.is_empty() {
        ".".to_string()
    } else {
        result.join(&separator.to_string())
    }
}

fn normalize_windows_relative_display(input: &str) -> Result<String, HostInputError> {
    for component in input.split('\\') {
        if !matches!(component, "" | "." | "..") {
            validate_windows_component(component)?;
        }
    }
    Ok(normalize_relative_display(input, '\\'))
}

fn normalize_posix_absolute(path: &str) -> Result<String, HostInputError> {
    if !path.starts_with('/') {
        return Err(HostInputError::new(
            "logical cwd must be absolute for its path flavor",
        ));
    }
    let mut components = Vec::new();
    for component in path.split('/') {
        match component {
            "" | "." => {}
            ".." => {
                if components.pop().is_none() {
                    return Err(HostInputError::new(
                        "logical cwd must not traverse above its root",
                    ));
                }
            }
            value => components.push(value),
        }
    }
    if components.is_empty() {
        Ok("/".to_string())
    } else {
        Ok(format!("/{}", components.join("/")))
    }
}

fn normalize_windows_absolute(path: &str) -> Result<String, HostInputError> {
    let normalized = path.replace('/', "\\");
    let lowercase = normalized.to_ascii_lowercase();
    if lowercase.starts_with("\\\\.\\")
        || lowercase.starts_with("\\\\?\\")
        || lowercase.starts_with("\\??\\")
    {
        return Err(HostInputError::new(
            "logical cwd must not use a Windows device or namespace path",
        ));
    }

    if normalized.starts_with("\\\\") {
        return normalize_windows_unc(&normalized);
    }

    let bytes = normalized.as_bytes();
    if bytes.len() < 3 || !bytes[0].is_ascii_alphabetic() || bytes[1] != b':' || bytes[2] != b'\\' {
        return Err(HostInputError::new(
            "logical cwd must be an absolute Windows drive or UNC path",
        ));
    }
    let drive = (bytes[0] as char).to_ascii_uppercase();
    let components = normalize_windows_components(normalized[3..].split('\\'), 0)?;
    if components.is_empty() {
        Ok(format!("{drive}:\\"))
    } else {
        Ok(format!("{drive}:\\{}", components.join("\\")))
    }
}

fn normalize_windows_unc(path: &str) -> Result<String, HostInputError> {
    let raw = path[2..]
        .split('\\')
        .filter(|component| !component.is_empty());
    let mut components = normalize_windows_components(raw, 2)?;
    if components.len() < 2 {
        return Err(HostInputError::new(
            "Windows UNC cwd must include non-empty server and share components",
        ));
    }
    let share_and_below = components.split_off(2);
    let mut result = format!("\\\\{}\\{}", components[0], components[1]);
    if !share_and_below.is_empty() {
        result.push('\\');
        result.push_str(&share_and_below.join("\\"));
    }
    Ok(result)
}

fn normalize_windows_components<'a, I>(
    components: I,
    protected_components: usize,
) -> Result<Vec<&'a str>, HostInputError>
where
    I: IntoIterator<Item = &'a str>,
{
    let mut result = Vec::new();
    for component in components {
        match component {
            "" | "." => {}
            ".." => {
                if result.len() <= protected_components {
                    return Err(HostInputError::new(
                        "logical cwd must not traverse above its root",
                    ));
                }
                result.pop();
            }
            value => {
                validate_windows_component(value)?;
                result.push(value);
            }
        }
    }
    Ok(result)
}

fn validate_windows_component(component: &str) -> Result<(), HostInputError> {
    if component.ends_with(['.', ' ']) {
        return Err(HostInputError::new(
            "Windows path components must not end in a dot or space",
        ));
    }
    if component
        .chars()
        .any(|value| value < ' ' || matches!(value, '<' | '>' | '"' | ':' | '|' | '?' | '*'))
    {
        return Err(HostInputError::new(
            "Windows path component contains a reserved character",
        ));
    }
    let stem = component.split('.').next().unwrap_or_default();
    let upper = stem.to_ascii_uppercase();
    let upper_bytes = upper.as_bytes();
    let numbered_device = upper_bytes.len() == 4
        && matches!(&upper_bytes[..3], b"COM" | b"LPT")
        && matches!(upper_bytes[3], b'1'..=b'9');
    if matches!(upper.as_str(), "CON" | "PRN" | "AUX" | "NUL") || numbered_device {
        return Err(HostInputError::new(
            "Windows path component uses a reserved DOS device name",
        ));
    }
    Ok(())
}

/// Immutable terminal facts supplied to one invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
#[repr(u32)]
pub enum TerminalColor {
    #[default]
    None = 0,
    Ansi16 = 1,
    Ansi256 = 2,
    Truecolor = 3,
}

/// Immutable terminal facts supplied to one invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TerminalProfile {
    /// Whether stdin is interactive.
    pub stdin_interactive: bool,
    /// Whether stdout is interactive.
    pub stdout_interactive: bool,
    /// Whether stderr is interactive.
    pub stderr_interactive: bool,
    /// Logical terminal width in columns.
    pub width_columns: u32,
    /// Logical terminal height in rows.
    pub height_rows: u32,
    /// Explicit color capability ceiling.
    pub color: TerminalColor,
    /// Whether Unicode output is supported.
    pub unicode: bool,
    /// Whether cursor-control sequences are supported.
    pub cursor_control: bool,
    /// Whether terminal hyperlinks are supported.
    pub hyperlinks: bool,
}

impl Default for TerminalProfile {
    fn default() -> Self {
        Self {
            stdin_interactive: false,
            stdout_interactive: false,
            stderr_interactive: false,
            width_columns: 80,
            height_rows: 24,
            color: TerminalColor::None,
            unicode: true,
            cursor_control: false,
            hyperlinks: false,
        }
    }
}

/// Finite resource limits for one invocation.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct InvocationLimits {
    /// Maximum argv element count.
    pub argv_items: u64,
    /// Maximum aggregate argv UTF-8 bytes.
    pub argv_bytes: u64,
    /// Maximum environment entry count.
    pub environment_entries: u64,
    /// Maximum UTF-8 bytes in one environment key.
    pub environment_key_bytes: u64,
    /// Maximum UTF-8 bytes in one environment value.
    pub environment_value_bytes: u64,
    /// Maximum aggregate environment UTF-8 bytes.
    pub environment_bytes: u64,
    /// Maximum UTF-8 bytes in the program name.
    pub program_name_bytes: u64,
    /// Maximum UTF-8 bytes in a cwd or logical path.
    pub path_bytes: u64,
    /// Maximum buffered input bytes.
    pub buffered_input_bytes: u64,
    /// Maximum bytes in one line or hidden response.
    pub line_response_bytes: u64,
    /// Maximum bytes in one raw read request or response.
    pub raw_read_bytes: u64,
    /// Maximum output event count.
    pub output_events: u64,
    /// Maximum aggregate output bytes.
    pub output_bytes: u64,
    /// Maximum filesystem and interactive host calls.
    pub host_calls: u64,
    /// Maximum prompt attempts for one parameter.
    pub prompt_attempts: u64,
    /// Maximum entries in one directory response.
    pub directory_entries: u64,
    /// Maximum aggregate bytes in one directory response.
    pub directory_bytes: u64,
    /// Maximum render slots.
    pub render_slots: u64,
    /// Maximum terminal width or height.
    pub terminal_dimension: u64,
    /// Maximum nested invocation context depth.
    pub context_depth: u64,
}

impl Default for InvocationLimits {
    fn default() -> Self {
        Self {
            argv_items: 4_096,
            argv_bytes: 1024 * 1024,
            environment_entries: 4_096,
            environment_key_bytes: 1024,
            environment_value_bytes: 64 * 1024,
            environment_bytes: 4 * 1024 * 1024,
            program_name_bytes: 4 * 1024,
            path_bytes: 32 * 1024,
            buffered_input_bytes: 16 * 1024 * 1024,
            line_response_bytes: 1024 * 1024,
            raw_read_bytes: 1024 * 1024,
            output_events: 1_048_576,
            output_bytes: 64 * 1024 * 1024,
            host_calls: 100_000,
            prompt_attempts: 1_000,
            directory_entries: 100_000,
            directory_bytes: 32 * 1024 * 1024,
            render_slots: 1_024,
            terminal_dimension: 10_000,
            context_depth: 64,
        }
    }
}

impl InvocationLimits {
    /// Stable hard ceilings accepted by structured invocation.
    pub const HARD: Self = Self {
        argv_items: 65_536,
        argv_bytes: 16 * 1024 * 1024,
        environment_entries: 65_536,
        environment_key_bytes: 64 * 1024,
        environment_value_bytes: 1024 * 1024,
        environment_bytes: 64 * 1024 * 1024,
        program_name_bytes: 64 * 1024,
        path_bytes: 1024 * 1024,
        buffered_input_bytes: 64 * 1024 * 1024,
        line_response_bytes: 16 * 1024 * 1024,
        raw_read_bytes: 16 * 1024 * 1024,
        output_events: 4_194_304,
        output_bytes: 256 * 1024 * 1024,
        host_calls: 1_000_000,
        prompt_attempts: 10_000,
        directory_entries: 1_000_000,
        directory_bytes: 128 * 1024 * 1024,
        render_slots: 65_536,
        terminal_dimension: 1_000_000,
        context_depth: 256,
    };

    /// Reject a per-invocation limit above the stable hard ceiling.
    pub fn validate(&self) -> Result<(), HostInputError> {
        let hard = Self::HARD;
        for (name, actual, ceiling) in [
            ("argv_items", self.argv_items, hard.argv_items),
            ("argv_bytes", self.argv_bytes, hard.argv_bytes),
            (
                "environment_entries",
                self.environment_entries,
                hard.environment_entries,
            ),
            (
                "environment_key_bytes",
                self.environment_key_bytes,
                hard.environment_key_bytes,
            ),
            (
                "environment_value_bytes",
                self.environment_value_bytes,
                hard.environment_value_bytes,
            ),
            (
                "environment_bytes",
                self.environment_bytes,
                hard.environment_bytes,
            ),
            (
                "program_name_bytes",
                self.program_name_bytes,
                hard.program_name_bytes,
            ),
            ("path_bytes", self.path_bytes, hard.path_bytes),
            (
                "buffered_input_bytes",
                self.buffered_input_bytes,
                hard.buffered_input_bytes,
            ),
            (
                "line_response_bytes",
                self.line_response_bytes,
                hard.line_response_bytes,
            ),
            ("raw_read_bytes", self.raw_read_bytes, hard.raw_read_bytes),
            ("output_events", self.output_events, hard.output_events),
            ("output_bytes", self.output_bytes, hard.output_bytes),
            ("host_calls", self.host_calls, hard.host_calls),
            (
                "prompt_attempts",
                self.prompt_attempts,
                hard.prompt_attempts,
            ),
            (
                "directory_entries",
                self.directory_entries,
                hard.directory_entries,
            ),
            (
                "directory_bytes",
                self.directory_bytes,
                hard.directory_bytes,
            ),
            ("render_slots", self.render_slots, hard.render_slots),
            (
                "terminal_dimension",
                self.terminal_dimension,
                hard.terminal_dimension,
            ),
            ("context_depth", self.context_depth, hard.context_depth),
        ] {
            if actual > ceiling {
                return Err(HostInputError::new(format!(
                    "invocation limit {name} exceeds hard ceiling {ceiling}"
                )));
            }
        }
        Ok(())
    }
}

/// Invocation-scoped cooperative cancellation signal used while waiting for a
/// serialized host adapter.
#[derive(Debug, Clone, Default)]
pub struct InvocationCancellation {
    cancelled: Arc<AtomicBool>,
}

impl InvocationCancellation {
    pub fn cancel(&self) {
        self.cancelled.store(true, Ordering::Release);
    }

    pub fn is_cancelled(&self) -> bool {
        self.cancelled.load(Ordering::Acquire)
    }
}

#[derive(Debug)]
struct InvocationHostBudget {
    limits: InvocationLimits,
    calls: AtomicU64,
    operation_ids: Mutex<BTreeSet<u64>>,
    prompt_tokens: Mutex<BTreeSet<u64>>,
    cancellation: InvocationCancellation,
}

impl InvocationHostBudget {
    fn new(limits: InvocationLimits, cancellation: InvocationCancellation) -> Self {
        Self {
            limits,
            calls: AtomicU64::new(0),
            operation_ids: Mutex::new(BTreeSet::new()),
            prompt_tokens: Mutex::new(BTreeSet::new()),
            cancellation,
        }
    }

    fn charge_call(&self) -> Result<(), (u64, u64)> {
        let actual = self.calls.fetch_add(1, Ordering::AcqRel).saturating_add(1);
        if actual > self.limits.host_calls {
            Err((actual, self.limits.host_calls))
        } else {
            Ok(())
        }
    }

    fn register_interactive_request(
        &self,
        request: &InteractiveRequest,
    ) -> Result<(), &'static str> {
        let operation_id = request.operation_id().get();
        let mut operations = self
            .operation_ids
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        if !operations.insert(operation_id) {
            return Err("interactive operation ID was reused within the invocation");
        }
        drop(operations);
        if let Some(token) = request.prompt_delivery_token() {
            let mut tokens = self
                .prompt_tokens
                .lock()
                .unwrap_or_else(|poison| poison.into_inner());
            if !tokens.insert(token.get()) {
                return Err("prompt delivery token was reused within the invocation");
            }
        }
        Ok(())
    }
}

/// Host-independent filesystem entry kind.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileKind {
    File,
    Directory,
    Symlink,
    Other,
    /// Entry kind not known by the supplying filesystem host.
    Unknown,
}

/// Minimal metadata used by Click path validation and completion.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileMetadata {
    pub kind: FileKind,
    pub readable: bool,
    pub writable: bool,
    pub executable: bool,
    pub size_bytes: Option<u64>,
}

/// One deterministic directory entry.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryEntry {
    pub name: String,
    pub kind: FileKind,
}

/// Completeness receipt for one directory enumeration.
///
/// A truncated result is never a partial success: consumers must surface it as
/// a host/limit failure rather than producing candidates from the prefix.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum DirectoryListingCompleteness {
    Complete,
    Truncated,
}

/// One copied directory enumeration and its mandatory completeness receipt.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DirectoryListing {
    entries: Vec<DirectoryEntry>,
    completeness: DirectoryListingCompleteness,
}

impl DirectoryListing {
    /// Construct a complete directory listing.
    pub fn complete(entries: Vec<DirectoryEntry>) -> Self {
        Self {
            entries,
            completeness: DirectoryListingCompleteness::Complete,
        }
    }

    /// Construct a truncated listing. Consumers must reject it without using
    /// any returned entries.
    pub fn truncated(entries: Vec<DirectoryEntry>) -> Self {
        Self {
            entries,
            completeness: DirectoryListingCompleteness::Truncated,
        }
    }

    /// Copied entries in host-supplied order.
    pub fn entries(&self) -> &[DirectoryEntry] {
        &self.entries
    }

    /// Mandatory host completeness receipt.
    pub fn completeness(&self) -> DirectoryListingCompleteness {
        self.completeness
    }

    /// Consume the receipt and return its copied entries.
    pub fn into_entries(self) -> Vec<DirectoryEntry> {
        self.entries
    }
}

/// Stable semantic filesystem-host error identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum FilesystemHostErrorCode {
    NotFound = 1,
    NotDirectory = 2,
    Denied = 3,
    IoError = 4,
    ProtocolError = 5,
    ResponseLimitExceeded = 6,
    AdapterPanicked = 7,
    ReentryDenied = 8,
    Cancelled = 9,
    ExecutionLimitExceeded = 10,
}

/// Closed filesystem-host failure result.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FilesystemHostError {
    NotFound,
    NotDirectory,
    Denied { stable_code: u32, message: String },
    IoError { stable_code: u32, message: String },
    ProtocolError { violation: &'static str },
    ResponseLimitExceeded { actual: u64, maximum: u64 },
    AdapterPanicked,
    ReentryDenied,
    Cancelled { stage: CancellationStage },
    ExecutionLimitExceeded { actual: u64, maximum: u64 },
}

impl FilesystemHostError {
    pub fn code(&self) -> FilesystemHostErrorCode {
        match self {
            Self::NotFound => FilesystemHostErrorCode::NotFound,
            Self::NotDirectory => FilesystemHostErrorCode::NotDirectory,
            Self::Denied { .. } => FilesystemHostErrorCode::Denied,
            Self::IoError { .. } => FilesystemHostErrorCode::IoError,
            Self::ProtocolError { .. } => FilesystemHostErrorCode::ProtocolError,
            Self::ResponseLimitExceeded { .. } => FilesystemHostErrorCode::ResponseLimitExceeded,
            Self::AdapterPanicked => FilesystemHostErrorCode::AdapterPanicked,
            Self::ReentryDenied => FilesystemHostErrorCode::ReentryDenied,
            Self::Cancelled { .. } => FilesystemHostErrorCode::Cancelled,
            Self::ExecutionLimitExceeded { .. } => FilesystemHostErrorCode::ExecutionLimitExceeded,
        }
    }
}

/// Read-only filesystem capability for structured invocation.
pub trait FilesystemHost: Send + Sync {
    fn stat(&self, logical_path: &str) -> Result<FileMetadata, FilesystemHostError>;
    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError>;
    fn read_dir(&self, logical_path: &str) -> Result<DirectoryListing, FilesystemHostError>;
}

thread_local! {
    static ACTIVE_FILESYSTEM_ADAPTERS: RefCell<BTreeSet<usize>> = const { RefCell::new(BTreeSet::new()) };
    static ACTIVE_INTERACTIVE_ADAPTERS: RefCell<BTreeSet<usize>> = const { RefCell::new(BTreeSet::new()) };
}

#[derive(Clone, Copy)]
enum AdapterFamily {
    Filesystem,
    Interactive,
}

struct ActiveAdapter {
    family: AdapterFamily,
    identity: usize,
}

impl ActiveAdapter {
    fn enter(family: AdapterFamily, identity: usize) -> Option<Self> {
        let inserted = match family {
            AdapterFamily::Filesystem => {
                ACTIVE_FILESYSTEM_ADAPTERS.with(|active| active.borrow_mut().insert(identity))
            }
            AdapterFamily::Interactive => {
                ACTIVE_INTERACTIVE_ADAPTERS.with(|active| active.borrow_mut().insert(identity))
            }
        };
        inserted.then_some(Self { family, identity })
    }
}

impl Drop for ActiveAdapter {
    fn drop(&mut self) {
        match self.family {
            AdapterFamily::Filesystem => ACTIVE_FILESYSTEM_ADAPTERS.with(|active| {
                active.borrow_mut().remove(&self.identity);
            }),
            AdapterFamily::Interactive => ACTIVE_INTERACTIVE_ADAPTERS.with(|active| {
                active.borrow_mut().remove(&self.identity);
            }),
        }
    }
}

fn lock_cancellable<'a>(
    gate: &'a Mutex<()>,
    cancellation: &InvocationCancellation,
) -> Option<MutexGuard<'a, ()>> {
    let mut contended = false;
    loop {
        if contended && cancellation.is_cancelled() {
            return None;
        }
        match gate.try_lock() {
            Ok(guard) => return Some(guard),
            Err(TryLockError::Poisoned(poison)) => return Some(poison.into_inner()),
            Err(TryLockError::WouldBlock) => {
                contended = true;
                thread::yield_now();
            }
        }
    }
}

struct GuardedFilesystemHost {
    inner: Arc<dyn FilesystemHost>,
    gate: Arc<Mutex<()>>,
    budget: Arc<InvocationHostBudget>,
    identity: usize,
}

type FilesystemGateRegistry = Vec<(Weak<dyn FilesystemHost>, Weak<Mutex<()>>)>;
type InteractiveGateRegistry = Vec<(Weak<dyn InteractiveHost>, Weak<Mutex<()>>)>;

fn shared_filesystem_gate(host: &Arc<dyn FilesystemHost>) -> Arc<Mutex<()>> {
    static REGISTRY: OnceLock<Mutex<FilesystemGateRegistry>> = OnceLock::new();
    let mut registry = REGISTRY
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    registry.retain(|(adapter, gate)| adapter.strong_count() != 0 && gate.strong_count() != 0);
    if let Some(gate) = registry.iter().find_map(|(adapter, gate)| {
        adapter
            .upgrade()
            .filter(|adapter| Arc::ptr_eq(adapter, host))
            .and_then(|_| gate.upgrade())
    }) {
        return gate;
    }
    let gate = Arc::new(Mutex::new(()));
    registry.push((Arc::downgrade(host), Arc::downgrade(&gate)));
    gate
}

fn shared_interactive_gate(host: &Arc<dyn InteractiveHost>) -> Arc<Mutex<()>> {
    static REGISTRY: OnceLock<Mutex<InteractiveGateRegistry>> = OnceLock::new();
    let mut registry = REGISTRY
        .get_or_init(|| Mutex::new(Vec::new()))
        .lock()
        .unwrap_or_else(|poison| poison.into_inner());
    registry.retain(|(adapter, gate)| adapter.strong_count() != 0 && gate.strong_count() != 0);
    if let Some(gate) = registry.iter().find_map(|(adapter, gate)| {
        adapter
            .upgrade()
            .filter(|adapter| Arc::ptr_eq(adapter, host))
            .and_then(|_| gate.upgrade())
    }) {
        return gate;
    }
    let gate = Arc::new(Mutex::new(()));
    registry.push((Arc::downgrade(host), Arc::downgrade(&gate)));
    gate
}

impl GuardedFilesystemHost {
    fn call<T>(
        &self,
        filesystem_operation: FilesystemOperation,
        operation: impl FnOnce(&dyn FilesystemHost) -> Result<T, FilesystemHostError>,
    ) -> Result<T, FilesystemHostError> {
        if self.budget.cancellation.is_cancelled() {
            return Err(FilesystemHostError::Cancelled {
                stage: CancellationStage::BeforeHost,
            });
        }
        self.budget.charge_call().map_err(|(actual, maximum)| {
            FilesystemHostError::ExecutionLimitExceeded { actual, maximum }
        })?;
        let _active = ActiveAdapter::enter(AdapterFamily::Filesystem, self.identity)
            .ok_or(FilesystemHostError::ReentryDenied)?;
        let _guard = lock_cancellable(&self.gate, &self.budget.cancellation).ok_or(
            FilesystemHostError::Cancelled {
                stage: CancellationStage::AdapterGateWait,
            },
        )?;
        if self.budget.cancellation.is_cancelled() {
            return Err(FilesystemHostError::Cancelled {
                stage: CancellationStage::BeforeHost,
            });
        }
        match catch_unwind(AssertUnwindSafe(|| operation(self.inner.as_ref()))) {
            Ok(Ok(value)) => Ok(value),
            Ok(Err(error)) => Err(validate_external_filesystem_error(
                error,
                filesystem_operation,
                self.budget.limits.line_response_bytes,
            )),
            Err(_) => Err(FilesystemHostError::AdapterPanicked),
        }
    }

    fn finish_success<T>(&self, value: T) -> Result<T, FilesystemHostError> {
        if self.budget.cancellation.is_cancelled() {
            Err(FilesystemHostError::Cancelled {
                stage: CancellationStage::AfterHost,
            })
        } else {
            Ok(value)
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum FilesystemOperation {
    Stat,
    Canonicalize,
    ReadDir,
}

impl FilesystemHost for GuardedFilesystemHost {
    fn stat(&self, logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        validate_host_path(logical_path)?;
        let metadata = self.call(FilesystemOperation::Stat, |host| host.stat(logical_path))?;
        if matches!(metadata.kind, FileKind::Symlink | FileKind::Unknown) {
            return Err(FilesystemHostError::ProtocolError {
                violation: "stat returned a directory-entry-only file kind",
            });
        }
        self.finish_success(metadata)
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        let flavor = validate_host_path(logical_path)?;
        let path = self.call(FilesystemOperation::Canonicalize, |host| {
            host.canonicalize(logical_path)
        })?;
        if path.is_empty() || path.contains('\0') {
            return Err(FilesystemHostError::ProtocolError {
                violation: "canonicalize returned an empty or NUL-containing path",
            });
        }
        let actual = path.len() as u64;
        let maximum = self.budget.limits.path_bytes;
        if actual > maximum {
            return Err(FilesystemHostError::ResponseLimitExceeded { actual, maximum });
        }
        let normalized =
            LogicalCwd::new(&path, flavor).map_err(|_| FilesystemHostError::ProtocolError {
                violation: "canonicalize returned a relative or wrong-flavor path",
            })?;
        if normalized.as_str() != path {
            return Err(FilesystemHostError::ProtocolError {
                violation: "canonicalize returned a non-normalized path",
            });
        }
        self.finish_success(path)
    }

    fn read_dir(&self, logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        validate_host_path(logical_path)?;
        let listing = self.call(FilesystemOperation::ReadDir, |host| {
            host.read_dir(logical_path)
        })?;
        if listing.completeness() == DirectoryListingCompleteness::Truncated {
            return Err(FilesystemHostError::ProtocolError {
                violation: "read_dir returned a truncated listing",
            });
        }
        let actual_entries = listing.entries().len() as u64;
        let maximum_entries = self.budget.limits.directory_entries;
        if actual_entries > maximum_entries {
            return Err(FilesystemHostError::ResponseLimitExceeded {
                actual: actual_entries,
                maximum: maximum_entries,
            });
        }
        let mut names = BTreeSet::new();
        let mut total_bytes = 0_u64;
        for entry in listing.entries() {
            if entry.name.is_empty()
                || matches!(entry.name.as_str(), "." | "..")
                || entry.name.contains(['/', '\\', '\0'])
            {
                return Err(FilesystemHostError::ProtocolError {
                    violation: "read_dir returned a malformed entry name",
                });
            }
            if !names.insert(entry.name.as_str()) {
                return Err(FilesystemHostError::ProtocolError {
                    violation: "read_dir returned duplicate entry names",
                });
            }
            total_bytes = total_bytes.saturating_add(entry.name.len() as u64);
        }
        let maximum_bytes = self.budget.limits.directory_bytes;
        if total_bytes > maximum_bytes {
            return Err(FilesystemHostError::ResponseLimitExceeded {
                actual: total_bytes,
                maximum: maximum_bytes,
            });
        }
        let mut entries = listing.into_entries();
        entries.sort_by(|left, right| left.name.as_bytes().cmp(right.name.as_bytes()));
        self.finish_success(DirectoryListing::complete(entries))
    }
}

fn validate_host_path(path: &str) -> Result<PathFlavor, FilesystemHostError> {
    let flavor = infer_absolute_path_flavor(path).ok_or(FilesystemHostError::ProtocolError {
        violation: "filesystem request path was not normalized and absolute",
    })?;
    let normalized =
        LogicalCwd::new(path, flavor).map_err(|_| FilesystemHostError::ProtocolError {
            violation: "filesystem request path was invalid",
        })?;
    if normalized.as_str() != path {
        return Err(FilesystemHostError::ProtocolError {
            violation: "filesystem request path was not normalized",
        });
    }
    Ok(flavor)
}

fn infer_absolute_path_flavor(path: &str) -> Option<PathFlavor> {
    let bytes = path.as_bytes();
    if path.starts_with("\\\\")
        || (bytes.len() >= 3
            && bytes[0].is_ascii_alphabetic()
            && bytes[1] == b':'
            && bytes[2] == b'\\')
    {
        Some(PathFlavor::Windows)
    } else if path.starts_with('/') && !path.starts_with("//") {
        Some(PathFlavor::Posix)
    } else {
        None
    }
}

fn validate_external_filesystem_error(
    error: FilesystemHostError,
    operation: FilesystemOperation,
    maximum_message_bytes: u64,
) -> FilesystemHostError {
    match error {
        FilesystemHostError::Denied {
            stable_code,
            message,
        } => validate_filesystem_message(message, maximum_message_bytes).map_or_else(
            |error| error,
            |message| FilesystemHostError::Denied {
                stable_code,
                message,
            },
        ),
        FilesystemHostError::IoError {
            stable_code,
            message,
        } => validate_filesystem_message(message, maximum_message_bytes).map_or_else(
            |error| error,
            |message| FilesystemHostError::IoError {
                stable_code,
                message,
            },
        ),
        FilesystemHostError::NotFound => error,
        FilesystemHostError::NotDirectory if operation == FilesystemOperation::ReadDir => error,
        FilesystemHostError::NotDirectory => FilesystemHostError::ProtocolError {
            violation: "filesystem host returned NotDirectory for a non-read_dir operation",
        },
        FilesystemHostError::ProtocolError { .. }
        | FilesystemHostError::ResponseLimitExceeded { .. }
        | FilesystemHostError::AdapterPanicked
        | FilesystemHostError::ReentryDenied
        | FilesystemHostError::Cancelled { .. }
        | FilesystemHostError::ExecutionLimitExceeded { .. } => {
            FilesystemHostError::ProtocolError {
                violation: "filesystem host returned an engine-owned error variant",
            }
        }
    }
}

fn validate_filesystem_message(
    message: String,
    maximum: u64,
) -> Result<String, FilesystemHostError> {
    if message.contains('\0') {
        return Err(FilesystemHostError::ProtocolError {
            violation: "filesystem host error message contained NUL",
        });
    }
    let actual = message.len() as u64;
    if actual > maximum {
        return Err(FilesystemHostError::ResponseLimitExceeded { actual, maximum });
    }
    Ok(message)
}

/// Stable interactive operation identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum InteractiveOperation {
    ReadBytes = 1,
    ReadLine = 2,
    ReadHidden = 3,
    ReadKey = 4,
}

impl InteractiveOperation {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::ReadBytes => "ReadBytes",
            Self::ReadLine => "ReadLine",
            Self::ReadHidden => "ReadHidden",
            Self::ReadKey => "ReadKey",
        }
    }
}

macro_rules! nonzero_interactive_id {
    ($name:ident, $description:literal) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub struct $name(u64);

        impl $name {
            pub fn new(value: u64) -> Result<Self, HostInputError> {
                if value == 0 {
                    Err(HostInputError::new(concat!(
                        $description,
                        " must be nonzero"
                    )))
                } else {
                    Ok(Self(value))
                }
            }

            pub fn get(self) -> u64 {
                self.0
            }
        }
    };
}

nonzero_interactive_id!(InteractiveOperationId, "interactive operation ID");
nonzero_interactive_id!(ContextGenerationId, "context generation ID");
nonzero_interactive_id!(PromptDeliveryToken, "prompt delivery token");

/// Click-owned semantic purpose of prompt bytes.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum PromptKind {
    Value = 1,
    Confirmation = 2,
}

/// Closed request supplied synchronously to an interactive host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractiveRequest {
    ReadBytes {
        operation_id: InteractiveOperationId,
        maximum_response_bytes: u64,
        terminal: TerminalProfile,
        context_generation_id: ContextGenerationId,
    },
    ReadLine {
        operation_id: InteractiveOperationId,
        prompt: String,
        prompt_kind: PromptKind,
        prompt_delivery_token: PromptDeliveryToken,
        maximum_response_bytes: u64,
        terminal: TerminalProfile,
        context_generation_id: ContextGenerationId,
    },
    ReadHidden {
        operation_id: InteractiveOperationId,
        prompt: String,
        prompt_kind: PromptKind,
        prompt_delivery_token: PromptDeliveryToken,
        maximum_response_bytes: u64,
        terminal: TerminalProfile,
        context_generation_id: ContextGenerationId,
    },
    ReadKey {
        operation_id: InteractiveOperationId,
        prompt: Option<String>,
        prompt_kind: Option<PromptKind>,
        prompt_delivery_token: Option<PromptDeliveryToken>,
        maximum_response_bytes: u64,
        terminal: TerminalProfile,
        context_generation_id: ContextGenerationId,
    },
}

impl InteractiveRequest {
    pub fn operation(&self) -> InteractiveOperation {
        match self {
            Self::ReadBytes { .. } => InteractiveOperation::ReadBytes,
            Self::ReadLine { .. } => InteractiveOperation::ReadLine,
            Self::ReadHidden { .. } => InteractiveOperation::ReadHidden,
            Self::ReadKey { .. } => InteractiveOperation::ReadKey,
        }
    }

    pub fn operation_id(&self) -> InteractiveOperationId {
        match self {
            Self::ReadBytes { operation_id, .. }
            | Self::ReadLine { operation_id, .. }
            | Self::ReadHidden { operation_id, .. }
            | Self::ReadKey { operation_id, .. } => *operation_id,
        }
    }

    pub fn context_generation_id(&self) -> ContextGenerationId {
        match self {
            Self::ReadBytes {
                context_generation_id,
                ..
            }
            | Self::ReadLine {
                context_generation_id,
                ..
            }
            | Self::ReadHidden {
                context_generation_id,
                ..
            }
            | Self::ReadKey {
                context_generation_id,
                ..
            } => *context_generation_id,
        }
    }

    pub fn maximum_response_bytes(&self) -> u64 {
        match self {
            Self::ReadBytes {
                maximum_response_bytes,
                ..
            }
            | Self::ReadLine {
                maximum_response_bytes,
                ..
            }
            | Self::ReadHidden {
                maximum_response_bytes,
                ..
            }
            | Self::ReadKey {
                maximum_response_bytes,
                ..
            } => *maximum_response_bytes,
        }
    }

    pub fn prompt(&self) -> Option<&str> {
        match self {
            Self::ReadBytes { .. } => None,
            Self::ReadLine { prompt, .. } | Self::ReadHidden { prompt, .. } => Some(prompt),
            Self::ReadKey { prompt, .. } => prompt.as_deref(),
        }
    }

    pub fn prompt_delivery_token(&self) -> Option<PromptDeliveryToken> {
        match self {
            Self::ReadBytes { .. } => None,
            Self::ReadLine {
                prompt_delivery_token,
                ..
            }
            | Self::ReadHidden {
                prompt_delivery_token,
                ..
            } => Some(*prompt_delivery_token),
            Self::ReadKey {
                prompt_delivery_token,
                ..
            } => *prompt_delivery_token,
        }
    }

    pub fn prompt_kind(&self) -> Option<PromptKind> {
        match self {
            Self::ReadBytes { .. } => None,
            Self::ReadLine { prompt_kind, .. } | Self::ReadHidden { prompt_kind, .. } => {
                Some(*prompt_kind)
            }
            Self::ReadKey { prompt_kind, .. } => *prompt_kind,
        }
    }

    pub fn terminal(&self) -> TerminalProfile {
        match self {
            Self::ReadBytes { terminal, .. }
            | Self::ReadLine { terminal, .. }
            | Self::ReadHidden { terminal, .. }
            | Self::ReadKey { terminal, .. } => *terminal,
        }
    }

    fn validate(&self, limits: InvocationLimits) -> Result<(), &'static str> {
        let terminal = self.terminal();
        if terminal.width_columns == 0 || terminal.height_rows == 0 {
            return Err("terminal dimensions must be nonzero");
        }
        if u64::from(terminal.width_columns) > InvocationLimits::HARD.terminal_dimension
            || u64::from(terminal.height_rows) > InvocationLimits::HARD.terminal_dimension
        {
            return Err("terminal dimensions exceeded the hard ceiling");
        }
        if u64::from(terminal.width_columns) > limits.terminal_dimension
            || u64::from(terminal.height_rows) > limits.terminal_dimension
        {
            return Err("terminal dimensions exceeded the invocation limit");
        }
        let response_ceiling = match self {
            Self::ReadBytes { .. } => InvocationLimits::HARD.raw_read_bytes,
            Self::ReadLine { .. } | Self::ReadHidden { .. } | Self::ReadKey { .. } => {
                InvocationLimits::HARD.line_response_bytes
            }
        };
        if self.maximum_response_bytes() > response_ceiling {
            return Err("interactive response bound exceeded the hard ceiling");
        }
        let invocation_response_limit = match self {
            Self::ReadBytes { .. } => limits.raw_read_bytes,
            Self::ReadLine { .. } | Self::ReadHidden { .. } | Self::ReadKey { .. } => {
                limits.line_response_bytes
            }
        };
        if self.maximum_response_bytes() > invocation_response_limit {
            return Err("interactive response bound exceeded the invocation limit");
        }
        if self.prompt().is_some_and(|prompt| prompt.contains('\0')) {
            return Err("interactive prompt contained NUL");
        }
        if let Self::ReadKey {
            prompt,
            prompt_kind,
            prompt_delivery_token,
            ..
        } = self
        {
            let all_absent =
                prompt.is_none() && prompt_kind.is_none() && prompt_delivery_token.is_none();
            let all_present =
                prompt.is_some() && prompt_kind.is_some() && prompt_delivery_token.is_some();
            if !all_absent && !all_present {
                return Err("read-key prompt metadata must be entirely present or absent");
            }
        }
        Ok(())
    }
}

/// Stable key event returned by hosted or buffered input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum KeyEvent {
    Character(char),
    Enter,
    Backspace,
    Tab,
    Escape,
    Interrupt,
    Eof,
}

/// Closed response returned by an interactive host.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractiveResponse {
    Bytes(Vec<u8>),
    Line(String),
    Hidden(String),
    Key(KeyEvent),
    Eof,
    Interrupt,
    Cancelled,
}

/// Irreversible prompt-display receipt captured independently of host success.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptDeliveryReceipt {
    token: Option<PromptDeliveryToken>,
    confirmed_prefix_bytes: u64,
}

impl PromptDeliveryReceipt {
    pub fn token(self) -> Option<PromptDeliveryToken> {
        self.token
    }

    pub fn confirmed_prefix_bytes(self) -> u64 {
        self.confirmed_prefix_bytes
    }

    pub fn was_displayed(self) -> bool {
        self.confirmed_prefix_bytes != 0
    }
}

/// One interactive result together with the independently captured delivery
/// receipt. The receipt remains available even when `result` is an error.
#[derive(Debug)]
pub struct InteractiveExchange {
    result: Result<InteractiveResponse, ClickError>,
    delivery: PromptDeliveryReceipt,
}

impl InteractiveExchange {
    pub fn result(&self) -> &Result<InteractiveResponse, ClickError> {
        &self.result
    }

    pub fn into_result(self) -> Result<InteractiveResponse, ClickError> {
        self.result
    }

    pub fn delivery(&self) -> PromptDeliveryReceipt {
        self.delivery
    }
}

/// Failure to report an exact, monotonic prompt-delivery prefix.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct PromptDeliveryAuditError {
    message: &'static str,
}

impl fmt::Display for PromptDeliveryAuditError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.message)
    }
}

impl std::error::Error for PromptDeliveryAuditError {}

#[derive(Debug)]
struct PromptDeliveryAuditState {
    confirmed_prefix_bytes: u64,
    violation: Option<&'static str>,
    active: bool,
}

/// Invocation-owned audit sink supplied only for prompt-bearing requests.
#[derive(Debug)]
pub struct PromptDeliveryAudit {
    token: PromptDeliveryToken,
    operation_id: InteractiveOperationId,
    context_generation_id: ContextGenerationId,
    prompt_bytes: u64,
    owner_thread: ThreadId,
    state: Mutex<PromptDeliveryAuditState>,
}

impl PromptDeliveryAudit {
    fn new(
        token: PromptDeliveryToken,
        operation_id: InteractiveOperationId,
        context_generation_id: ContextGenerationId,
        prompt_bytes: u64,
    ) -> Self {
        Self {
            token,
            operation_id,
            context_generation_id,
            prompt_bytes,
            owner_thread: thread::current().id(),
            state: Mutex::new(PromptDeliveryAuditState {
                confirmed_prefix_bytes: 0,
                violation: None,
                active: true,
            }),
        }
    }

    pub fn token(&self) -> PromptDeliveryToken {
        self.token
    }

    pub fn operation_id(&self) -> InteractiveOperationId {
        self.operation_id
    }

    pub fn context_generation_id(&self) -> ContextGenerationId {
        self.context_generation_id
    }

    pub fn prompt_bytes(&self) -> u64 {
        self.prompt_bytes
    }

    /// Report a newly confirmed exact prefix of Click-owned prompt bytes.
    pub fn report_prefix(
        &self,
        token: PromptDeliveryToken,
        confirmed_prefix_bytes: u64,
    ) -> Result<(), PromptDeliveryAuditError> {
        let violation = if thread::current().id() != self.owner_thread {
            Some("prompt delivery was reported from the wrong thread")
        } else if token != self.token {
            Some("prompt delivery token did not match the active operation")
        } else if confirmed_prefix_bytes == 0 {
            Some("prompt delivery prefix must be nonzero")
        } else if confirmed_prefix_bytes > self.prompt_bytes {
            Some("prompt delivery prefix exceeded the prompt length")
        } else {
            None
        };
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let violation = violation.or_else(|| {
            if !state.active {
                Some("prompt delivery audit is no longer active")
            } else if confirmed_prefix_bytes <= state.confirmed_prefix_bytes {
                Some("prompt delivery prefix must increase strictly")
            } else {
                None
            }
        });
        if let Some(message) = violation {
            state.violation.get_or_insert(message);
            return Err(PromptDeliveryAuditError { message });
        }
        state.confirmed_prefix_bytes = confirmed_prefix_bytes;
        Ok(())
    }

    fn finish(&self) -> (PromptDeliveryReceipt, Option<&'static str>) {
        let mut state = self
            .state
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        state.active = false;
        (
            PromptDeliveryReceipt {
                token: (state.confirmed_prefix_bytes != 0).then_some(self.token),
                confirmed_prefix_bytes: state.confirmed_prefix_bytes,
            },
            state.violation,
        )
    }
}

/// Stable interactive host failure identity.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(u32)]
pub enum InteractiveHostErrorCode {
    AdapterFailure = 1301,
    Denied = 1305,
    IoError = 1306,
}

/// Closed failure returned by an interactive host adapter.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum InteractiveHostError {
    AdapterFailure { message: String },
    Denied { stable_code: u32, message: String },
    IoError { stable_code: u32, message: String },
}

impl InteractiveHostError {
    pub fn code(&self) -> InteractiveHostErrorCode {
        match self {
            Self::AdapterFailure { .. } => InteractiveHostErrorCode::AdapterFailure,
            Self::Denied { .. } => InteractiveHostErrorCode::Denied,
            Self::IoError { .. } => InteractiveHostErrorCode::IoError,
        }
    }
}

/// Synchronous interactive capability for structured invocation.
pub trait InteractiveHost: Send + Sync {
    fn request(
        &self,
        request: &InteractiveRequest,
        delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError>;
}

/// Explicit optional effect capabilities for one invocation.
#[derive(Clone)]
pub struct InvocationHost {
    filesystem: Option<Arc<dyn FilesystemHost>>,
    filesystem_source: Option<Arc<dyn FilesystemHost>>,
    filesystem_gate: Option<Arc<Mutex<()>>>,
    filesystem_identity: Option<usize>,
    interactive: Option<Arc<dyn InteractiveHost>>,
    interactive_gate: Option<Arc<Mutex<()>>>,
    budget: Arc<InvocationHostBudget>,
}

impl Default for InvocationHost {
    fn default() -> Self {
        Self {
            filesystem: None,
            filesystem_source: None,
            filesystem_gate: None,
            filesystem_identity: None,
            interactive: None,
            interactive_gate: None,
            budget: Arc::new(InvocationHostBudget::new(
                InvocationLimits::default(),
                InvocationCancellation::default(),
            )),
        }
    }
}

impl InvocationHost {
    /// No effect capabilities. Unsupported operations must fail explicitly.
    pub fn none() -> Self {
        Self::default()
    }

    /// Install a filesystem capability.
    pub fn with_filesystem(mut self, host: Arc<dyn FilesystemHost>) -> Self {
        let gate = shared_filesystem_gate(&host);
        let identity = Arc::as_ptr(&host) as *const () as usize;
        self.filesystem = Some(Arc::new(GuardedFilesystemHost {
            inner: Arc::clone(&host),
            gate: Arc::clone(&gate),
            budget: Arc::clone(&self.budget),
            identity,
        }));
        self.filesystem_source = Some(host);
        self.filesystem_gate = Some(gate);
        self.filesystem_identity = Some(identity);
        self
    }

    /// Install an interactive capability.
    pub fn with_interactive(mut self, host: Arc<dyn InteractiveHost>) -> Self {
        let gate = shared_interactive_gate(&host);
        self.interactive = Some(host);
        self.interactive_gate = Some(gate);
        self
    }

    /// Create invocation-confined accounting over the same adapter identities.
    pub fn begin_invocation(
        &self,
        limits: InvocationLimits,
        cancellation: InvocationCancellation,
    ) -> Self {
        let budget = Arc::new(InvocationHostBudget::new(limits, cancellation));
        let filesystem = self.filesystem_source.as_ref().map(|inner| {
            Arc::new(GuardedFilesystemHost {
                inner: Arc::clone(inner),
                gate: Arc::clone(
                    self.filesystem_gate
                        .as_ref()
                        .expect("filesystem source must have a gate"),
                ),
                budget: Arc::clone(&budget),
                identity: self
                    .filesystem_identity
                    .expect("filesystem source must have an identity"),
            }) as Arc<dyn FilesystemHost>
        });
        Self {
            filesystem,
            filesystem_source: self.filesystem_source.clone(),
            filesystem_gate: self.filesystem_gate.clone(),
            filesystem_identity: self.filesystem_identity,
            interactive: self.interactive.clone(),
            interactive_gate: self.interactive_gate.clone(),
            budget,
        }
    }

    /// Invocation cancellation signal observed while waiting for host gates.
    pub fn cancellation(&self) -> &InvocationCancellation {
        &self.budget.cancellation
    }

    /// Borrow the filesystem capability.
    pub fn filesystem(&self) -> Option<&Arc<dyn FilesystemHost>> {
        self.filesystem.as_ref()
    }

    /// Execute and validate one closed interactive request while preserving any
    /// irreversible prompt-delivery receipt independently of the result.
    pub fn request_interactive(&self, request: &InteractiveRequest) -> InteractiveExchange {
        let operation = request.operation().as_str();
        if let Err(violation) = request.validate(self.budget.limits) {
            return InteractiveExchange {
                result: Err(ClickError::HostProtocolError {
                    family: "Interactive",
                    operation,
                    violation,
                }),
                delivery: PromptDeliveryReceipt {
                    token: None,
                    confirmed_prefix_bytes: 0,
                },
            };
        }
        if let Err(violation) = self.budget.register_interactive_request(request) {
            return InteractiveExchange {
                result: Err(ClickError::HostProtocolError {
                    family: "Interactive",
                    operation,
                    violation,
                }),
                delivery: PromptDeliveryReceipt {
                    token: None,
                    confirmed_prefix_bytes: 0,
                },
            };
        }
        if self.budget.cancellation.is_cancelled() {
            return InteractiveExchange {
                result: Err(ClickError::Cancelled {
                    stage: CancellationStage::BeforeHost,
                }),
                delivery: PromptDeliveryReceipt {
                    token: None,
                    confirmed_prefix_bytes: 0,
                },
            };
        }
        if let Err((actual, maximum)) = self.budget.charge_call() {
            return InteractiveExchange {
                result: Err(ClickError::ExecutionLimitExceeded {
                    name: "host_calls",
                    actual,
                    maximum,
                }),
                delivery: PromptDeliveryReceipt {
                    token: None,
                    confirmed_prefix_bytes: 0,
                },
            };
        }
        let audit = request.prompt_delivery_token().map(|token| {
            PromptDeliveryAudit::new(
                token,
                request.operation_id(),
                request.context_generation_id(),
                request.prompt().unwrap_or_default().len() as u64,
            )
        });
        let result = self.interactive.as_ref().map_or_else(
            || {
                Err(ClickError::UnsupportedHostOperation {
                    family: "Interactive",
                    operation,
                })
            },
            |host| {
                let gate = self
                    .interactive_gate
                    .as_ref()
                    .expect("installed interactive host must have a gate");
                let identity = Arc::as_ptr(host) as *const () as usize;
                let Some(_active) = ActiveAdapter::enter(AdapterFamily::Interactive, identity)
                else {
                    return Err(ClickError::HostProtocolError {
                        family: "Interactive",
                        operation,
                        violation: "recursive entry into the same interactive adapter was denied",
                    });
                };
                let Some(_guard) = lock_cancellable(gate, &self.budget.cancellation) else {
                    return Err(ClickError::Cancelled {
                        stage: CancellationStage::AdapterGateWait,
                    });
                };
                if self.budget.cancellation.is_cancelled() {
                    return Err(ClickError::Cancelled {
                        stage: CancellationStage::BeforeHost,
                    });
                }
                match catch_unwind(AssertUnwindSafe(|| host.request(request, audit.as_ref()))) {
                    Ok(result) => result.map_err(|error| {
                        map_interactive_host_error(
                            error,
                            operation,
                            self.budget.limits.line_response_bytes,
                        )
                    }),
                    Err(_) => Err(ClickError::InternalPanic {
                        message: "interactive host adapter panicked".to_string(),
                    }),
                }
            },
        );
        let (delivery, audit_violation) = audit.as_ref().map_or(
            (
                PromptDeliveryReceipt {
                    token: None,
                    confirmed_prefix_bytes: 0,
                },
                None,
            ),
            PromptDeliveryAudit::finish,
        );
        let result = if let Some(violation) = audit_violation {
            Err(ClickError::HostProtocolError {
                family: "Interactive",
                operation,
                violation,
            })
        } else {
            match result.and_then(|response| validate_interactive_response(request, response)) {
                Ok(_) if self.budget.cancellation.is_cancelled() => Err(ClickError::Cancelled {
                    stage: CancellationStage::AfterHost,
                }),
                result => result,
            }
        };
        InteractiveExchange { result, delivery }
    }
}

fn map_interactive_host_error(
    error: InteractiveHostError,
    operation: &'static str,
    maximum_message_bytes: u64,
) -> ClickError {
    match error {
        InteractiveHostError::AdapterFailure { message } => {
            match validate_interactive_message(message, operation, maximum_message_bytes) {
                Ok(message) => ClickError::HostFailure {
                    family: "Interactive",
                    operation,
                    message,
                },
                Err(error) => error,
            }
        }
        InteractiveHostError::Denied {
            stable_code,
            message,
        } => match validate_interactive_message(message, operation, maximum_message_bytes) {
            Ok(message) => ClickError::HostDenied {
                family: "Interactive",
                operation,
                stable_code,
                message,
            },
            Err(error) => error,
        },
        InteractiveHostError::IoError {
            stable_code,
            message,
        } => match validate_interactive_message(message, operation, maximum_message_bytes) {
            Ok(message) => ClickError::HostIoError {
                family: "Interactive",
                operation,
                stable_code,
                message,
            },
            Err(error) => error,
        },
    }
}

fn validate_interactive_message(
    message: String,
    operation: &'static str,
    maximum: u64,
) -> Result<String, ClickError> {
    if message.contains('\0') {
        return Err(ClickError::HostProtocolError {
            family: "Interactive",
            operation,
            violation: "interactive host error message contained NUL",
        });
    }
    let actual = message.len() as u64;
    if actual > maximum {
        return Err(ClickError::HostResponseLimitExceeded {
            family: "Interactive",
            operation,
            actual,
            maximum,
            message: "interactive host error message exceeded its byte bound".to_string(),
        });
    }
    Ok(message)
}

fn validate_interactive_response(
    request: &InteractiveRequest,
    response: InteractiveResponse,
) -> Result<InteractiveResponse, ClickError> {
    let operation = request.operation().as_str();
    let valid_variant = matches!(
        (request, &response),
        (
            InteractiveRequest::ReadBytes { .. },
            InteractiveResponse::Bytes(_)
        ) | (
            InteractiveRequest::ReadBytes { .. },
            InteractiveResponse::Eof
        ) | (
            InteractiveRequest::ReadBytes { .. },
            InteractiveResponse::Interrupt
        ) | (
            InteractiveRequest::ReadBytes { .. },
            InteractiveResponse::Cancelled
        ) | (
            InteractiveRequest::ReadLine { .. },
            InteractiveResponse::Line(_)
        ) | (
            InteractiveRequest::ReadLine { .. },
            InteractiveResponse::Eof
        ) | (
            InteractiveRequest::ReadLine { .. },
            InteractiveResponse::Interrupt
        ) | (
            InteractiveRequest::ReadLine { .. },
            InteractiveResponse::Cancelled
        ) | (
            InteractiveRequest::ReadHidden { .. },
            InteractiveResponse::Hidden(_)
        ) | (
            InteractiveRequest::ReadHidden { .. },
            InteractiveResponse::Eof
        ) | (
            InteractiveRequest::ReadHidden { .. },
            InteractiveResponse::Interrupt
        ) | (
            InteractiveRequest::ReadHidden { .. },
            InteractiveResponse::Cancelled
        ) | (
            InteractiveRequest::ReadKey { .. },
            InteractiveResponse::Key(_)
        ) | (
            InteractiveRequest::ReadKey { .. },
            InteractiveResponse::Cancelled
        )
    );
    if !valid_variant {
        return Err(ClickError::HostProtocolError {
            family: "Interactive",
            operation,
            violation: "response variant did not match request operation",
        });
    }
    let response_bytes = match &response {
        InteractiveResponse::Bytes(value) => value.len() as u64,
        InteractiveResponse::Line(value) | InteractiveResponse::Hidden(value) => {
            if value.contains('\0') {
                return Err(ClickError::HostProtocolError {
                    family: "Interactive",
                    operation,
                    violation: "text response contained NUL",
                });
            }
            value.len() as u64
        }
        InteractiveResponse::Key(KeyEvent::Character(value)) => value.len_utf8() as u64,
        InteractiveResponse::Key(_)
        | InteractiveResponse::Eof
        | InteractiveResponse::Interrupt
        | InteractiveResponse::Cancelled => 0,
    };
    if response_bytes > request.maximum_response_bytes() {
        return Err(ClickError::HostResponseLimitExceeded {
            family: "Interactive",
            operation,
            actual: response_bytes,
            maximum: request.maximum_response_bytes(),
            message: "interactive response exceeded the request byte bound".to_string(),
        });
    }
    Ok(response)
}

impl fmt::Debug for InvocationHost {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter
            .debug_struct("InvocationHost")
            .field("filesystem", &self.filesystem.as_ref().map(|_| "<host>"))
            .field("interactive", &self.interactive.as_ref().map(|_| "<host>"))
            .finish()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    struct ProtocolHost {
        response: InteractiveResponse,
    }

    impl InteractiveHost for ProtocolHost {
        fn request(
            &self,
            _request: &InteractiveRequest,
            _delivery_audit: Option<&PromptDeliveryAudit>,
        ) -> Result<InteractiveResponse, InteractiveHostError> {
            Ok(self.response.clone())
        }
    }

    #[test]
    fn environment_is_closed_sorted_and_rejects_duplicates() {
        let environment = ClickEnvironment::from_pairs([("Z", "last"), ("A", "first")])
            .expect("valid environment");
        assert_eq!(
            environment.iter().collect::<Vec<_>>(),
            vec![("A", "first"), ("Z", "last")]
        );
        assert!(ClickEnvironment::from_pairs([("A", "one"), ("A", "two")]).is_err());
    }

    #[test]
    fn logical_cwd_uses_explicit_path_flavor() {
        let posix = LogicalCwd::new("//work/./tree/../repo", PathFlavor::Posix).unwrap();
        assert_eq!(posix.as_str(), "/work/repo");
        assert_eq!(posix.flavor(), PathFlavor::Posix);
        assert!(LogicalCwd::new("relative", PathFlavor::Posix).is_err());
        assert!(LogicalCwd::new("/../../escape", PathFlavor::Posix).is_err());

        let drive = LogicalCwd::new(r"c:/work//tree/../repo", PathFlavor::Windows).unwrap();
        assert_eq!(drive.as_str(), r"C:\work\repo");
        let unc = LogicalCwd::new(r"\\server\share\tree\..\repo", PathFlavor::Windows).unwrap();
        assert_eq!(unc.as_str(), r"\\server\share\repo");
        assert!(LogicalCwd::new("/work", PathFlavor::Windows).is_err());
    }

    #[test]
    fn logical_cwd_rejects_unsafe_windows_forms() {
        for invalid in [
            r"C:relative",
            r"\rooted",
            r"\\server",
            r"\\.\device",
            r"\\?\C:\extended",
            r"\??\C:\native",
            r"C:\safe\..\..\escape",
            r"\\server\share\..\escape",
            r"C:\stream:name",
            r"C:\CON",
            r"C:\con.txt",
            r"C:\COM1.log",
            r"C:\trailing.",
            r"C:\trailing ",
        ] {
            assert!(
                LogicalCwd::new(invalid, PathFlavor::Windows).is_err(),
                "accepted unsafe Windows path {invalid:?}"
            );
        }
    }

    #[test]
    fn logical_path_resolution_preserves_display_form_and_is_ambient_free() {
        let cwd = LogicalCwd::new("/workspace/project", PathFlavor::Posix).unwrap();
        let relative = cwd.resolve("./src/../tests").unwrap();
        assert_eq!(relative.display_path(), "tests");
        assert_eq!(relative.absolute_path(), "/workspace/project/tests");
        assert!(!relative.input_was_absolute());
        let absolute = cwd.resolve("//tmp/./fixture").unwrap();
        assert_eq!(absolute.display_path(), "/tmp/fixture");
        assert_eq!(absolute.absolute_path(), "/tmp/fixture");
        assert!(absolute.input_was_absolute());

        let windows = LogicalCwd::new(r"C:\workspace\project", PathFlavor::Windows).unwrap();
        let resolved = windows.resolve(r"src/../tests").unwrap();
        assert_eq!(resolved.display_path(), "tests");
        assert_eq!(resolved.absolute_path(), r"C:\workspace\project\tests");
        assert!(windows.resolve(r"D:relative").is_err());
        assert!(windows.resolve(r"\rooted").is_err());
    }

    #[test]
    fn directory_listing_requires_an_explicit_completeness_receipt() {
        let entry = DirectoryEntry {
            name: "alpha".to_string(),
            kind: FileKind::Unknown,
        };
        let complete = DirectoryListing::complete(vec![entry.clone()]);
        assert_eq!(
            complete.completeness(),
            DirectoryListingCompleteness::Complete
        );
        assert_eq!(complete.entries(), std::slice::from_ref(&entry));
        let truncated = DirectoryListing::truncated(vec![entry]);
        assert_eq!(
            truncated.completeness(),
            DirectoryListingCompleteness::Truncated
        );
    }

    #[test]
    fn invocation_limit_hard_ceilings_and_nonzero_ids_are_explicit() {
        assert!(InvocationLimits::default().validate().is_ok());
        assert!(InvocationLimits::HARD.validate().is_ok());
        let invalid = InvocationLimits {
            raw_read_bytes: InvocationLimits::HARD.raw_read_bytes + 1,
            ..InvocationLimits::default()
        };
        assert!(invalid.validate().is_err());
        assert!(InteractiveOperationId::new(0).is_err());
        assert!(ContextGenerationId::new(0).is_err());
        assert!(PromptDeliveryToken::new(0).is_err());
    }

    #[test]
    fn filesystem_failures_have_closed_stable_codes() {
        assert_eq!(
            FilesystemHostError::NotFound.code() as u32,
            FilesystemHostErrorCode::NotFound as u32
        );
        assert_eq!(
            FilesystemHostError::NotDirectory.code() as u32,
            FilesystemHostErrorCode::NotDirectory as u32
        );
        assert_eq!(
            FilesystemHostError::Denied {
                stable_code: 41,
                message: "policy".to_string(),
            }
            .code() as u32,
            3
        );
        assert_eq!(
            FilesystemHostError::IoError {
                stable_code: 42,
                message: "device".to_string(),
            }
            .code() as u32,
            4
        );
    }

    fn line_request(terminal: TerminalProfile) -> InteractiveRequest {
        InteractiveRequest::ReadLine {
            operation_id: InteractiveOperationId::new(7).unwrap(),
            prompt: "Name: ".to_string(),
            prompt_kind: PromptKind::Value,
            prompt_delivery_token: PromptDeliveryToken::new(11).unwrap(),
            maximum_response_bytes: 20,
            terminal,
            context_generation_id: ContextGenerationId::new(3).unwrap(),
        }
    }

    #[test]
    fn interactive_protocol_rejects_mismatched_nul_and_oversized_text() {
        let terminal = TerminalProfile {
            stdin_interactive: true,
            stdout_interactive: false,
            stderr_interactive: true,
            width_columns: 111,
            height_rows: 37,
            ..TerminalProfile::default()
        };
        let line = line_request(terminal);
        let mismatched = InvocationHost::none().with_interactive(Arc::new(ProtocolHost {
            response: InteractiveResponse::Hidden("secret".to_string()),
        }));
        assert!(matches!(
            mismatched.request_interactive(&line).into_result(),
            Err(ClickError::HostProtocolError { .. })
        ));

        let nul = InvocationHost::none().with_interactive(Arc::new(ProtocolHost {
            response: InteractiveResponse::Line("private\0payload".to_string()),
        }));
        let error = nul.request_interactive(&line).into_result().unwrap_err();
        assert!(matches!(error, ClickError::HostProtocolError { .. }));
        assert!(!error.to_string().contains("private"));

        let oversized = InvocationHost::none().with_interactive(Arc::new(ProtocolHost {
            response: InteractiveResponse::Line("x".repeat(21)),
        }));
        assert!(matches!(
            oversized.request_interactive(&line).into_result(),
            Err(ClickError::HostResponseLimitExceeded { .. })
        ));
    }

    struct AuditingHost;

    impl InteractiveHost for AuditingHost {
        fn request(
            &self,
            request: &InteractiveRequest,
            delivery_audit: Option<&PromptDeliveryAudit>,
        ) -> Result<InteractiveResponse, InteractiveHostError> {
            let audit = delivery_audit.expect("prompt-bearing request has audit");
            let token = request.prompt_delivery_token().unwrap();
            audit.report_prefix(token, 2).unwrap();
            audit.report_prefix(token, 6).unwrap();
            Ok(InteractiveResponse::Eof)
        }
    }

    #[test]
    fn prompt_delivery_receipt_survives_eof() {
        let host = InvocationHost::none().with_interactive(Arc::new(AuditingHost));
        let exchange = host.request_interactive(&line_request(TerminalProfile::default()));
        assert!(matches!(exchange.result(), Ok(InteractiveResponse::Eof)));
        assert_eq!(exchange.delivery().confirmed_prefix_bytes(), 6);
        assert_eq!(exchange.delivery().token().unwrap().get(), 11);
    }

    struct InvalidAuditHost;

    impl InteractiveHost for InvalidAuditHost {
        fn request(
            &self,
            request: &InteractiveRequest,
            delivery_audit: Option<&PromptDeliveryAudit>,
        ) -> Result<InteractiveResponse, InteractiveHostError> {
            let audit = delivery_audit.unwrap();
            audit
                .report_prefix(request.prompt_delivery_token().unwrap(), 4)
                .unwrap();
            let _ = audit.report_prefix(request.prompt_delivery_token().unwrap(), 3);
            Ok(InteractiveResponse::Line("Ada".to_string()))
        }
    }

    #[test]
    fn invalid_audit_is_protocol_error_without_erasing_valid_prefix() {
        let host = InvocationHost::none().with_interactive(Arc::new(InvalidAuditHost));
        let exchange = host.request_interactive(&line_request(TerminalProfile::default()));
        assert!(matches!(
            exchange.result(),
            Err(ClickError::HostProtocolError { .. })
        ));
        assert_eq!(exchange.delivery().confirmed_prefix_bytes(), 4);
    }

    struct WrongThreadAuditHost;

    impl InteractiveHost for WrongThreadAuditHost {
        fn request(
            &self,
            request: &InteractiveRequest,
            delivery_audit: Option<&PromptDeliveryAudit>,
        ) -> Result<InteractiveResponse, InteractiveHostError> {
            let audit = delivery_audit.unwrap();
            let token = request.prompt_delivery_token().unwrap();
            thread::scope(|scope| {
                scope.spawn(|| {
                    let _ = audit.report_prefix(token, 1);
                });
            });
            Ok(InteractiveResponse::Line("Ada".to_string()))
        }
    }

    #[test]
    fn wrong_thread_audit_is_a_protocol_error() {
        let host = InvocationHost::none().with_interactive(Arc::new(WrongThreadAuditHost));
        let exchange = host.request_interactive(&line_request(TerminalProfile::default()));
        assert!(matches!(
            exchange.result(),
            Err(ClickError::HostProtocolError { .. })
        ));
        assert!(!exchange.delivery().was_displayed());
    }

    #[test]
    fn audit_rejects_wrong_token_duplicate_and_tombstoned_reports() {
        let token = PromptDeliveryToken::new(9).unwrap();
        let audit = PromptDeliveryAudit::new(
            token,
            InteractiveOperationId::new(7).unwrap(),
            ContextGenerationId::new(3).unwrap(),
            5,
        );
        assert_eq!(audit.operation_id().get(), 7);
        assert_eq!(audit.context_generation_id().get(), 3);
        assert!(audit
            .report_prefix(PromptDeliveryToken::new(8).unwrap(), 1)
            .is_err());
        assert!(audit.report_prefix(token, 1).is_ok());
        assert!(audit.report_prefix(token, 1).is_err());
        let (receipt, violation) = audit.finish();
        assert_eq!(receipt.confirmed_prefix_bytes(), 1);
        assert!(violation.is_some());
        assert!(audit.report_prefix(token, 2).is_err());
    }

    #[test]
    fn interactive_failures_map_to_exact_click_error_kinds() {
        struct FailingHost(InteractiveHostError);
        impl InteractiveHost for FailingHost {
            fn request(
                &self,
                _request: &InteractiveRequest,
                _delivery_audit: Option<&PromptDeliveryAudit>,
            ) -> Result<InteractiveResponse, InteractiveHostError> {
                Err(self.0.clone())
            }
        }

        let request = InteractiveRequest::ReadHidden {
            operation_id: InteractiveOperationId::new(1).unwrap(),
            prompt: "Password: ".to_string(),
            prompt_kind: PromptKind::Value,
            prompt_delivery_token: PromptDeliveryToken::new(1).unwrap(),
            maximum_response_bytes: 1024,
            terminal: TerminalProfile::default(),
            context_generation_id: ContextGenerationId::new(1).unwrap(),
        };
        for (failure, expected) in [
            (
                InteractiveHostError::AdapterFailure {
                    message: "adapter".to_string(),
                },
                crate::error::ClickErrorKind::HostFailure,
            ),
            (
                InteractiveHostError::Denied {
                    stable_code: 7,
                    message: "policy".to_string(),
                },
                crate::error::ClickErrorKind::HostDenied,
            ),
            (
                InteractiveHostError::IoError {
                    stable_code: 8,
                    message: "terminal".to_string(),
                },
                crate::error::ClickErrorKind::HostIoError,
            ),
        ] {
            let host = InvocationHost::none().with_interactive(Arc::new(FailingHost(failure)));
            assert_eq!(
                host.request_interactive(&request)
                    .into_result()
                    .unwrap_err()
                    .kind(),
                Some(expected)
            );
        }
    }

    #[test]
    fn cancellation_without_gate_contention_is_not_a_gate_wait() {
        let gate = Mutex::new(());
        let cancellation = InvocationCancellation::default();
        cancellation.cancel();
        assert!(lock_cancellable(&gate, &cancellation).is_some());
    }
}
