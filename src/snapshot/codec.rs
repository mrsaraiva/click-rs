use std::collections::{HashMap, HashSet, VecDeque};
use std::error::Error;
use std::fmt;

use crate::error::ParamType;
use crate::group::CommandLike;
use crate::invocation::InvocationResult;
use crate::value::{ClickDateTime, ClickFloat, ClickValue};
use sha2::{Digest, Sha256};

use super::model::{
    CommandKind, CommandNodeSnapshot, CommandSnapshot, ContextSnapshot, DefaultDisplayDisposition,
    ErrorBundle, ErrorSnapshot, ErrorSuppressedOutcome, HelpBundle, NamedValueSnapshot,
    OptionSpelling, ParameterKind, ParameterSnapshot, RangeDisplay, RegistrationSnapshot,
    RenderChannel, RenderCommandView, RenderContextView, RenderErrorClass, RenderGraphIndex,
    RenderInsertion, RenderNodeIdentity, RenderOperationRole, RenderParameter,
    RenderParameterIdentity, RenderParameterSource, RenderRegistration, RenderRegistrationIdentity,
    SnapshotArtifactReceipt, SnapshotDocument, SnapshotKind, SnapshotProjectionError,
    SpellingBranch, SuggestionCommandSpan,
};

const MAGIC: [u8; 8] = *b"CLKSNP\r\n";
const HEADER_LEN: usize = 48;
const SCHEMA_MAJOR: u16 = 1;
const SCHEMA_MINOR: u16 = 0;
const RECORD_HEADER_LEN: usize = 16;
const FIELD_HEADER_LEN: usize = 16;

const RECORD_COMMAND_TREE: u16 = 1;
const RECORD_COMMAND_NODE: u16 = 2;
const RECORD_REGISTRATION: u16 = 3;
const RECORD_PARAMETER: u16 = 4;
const RECORD_TYPE_DESCRIPTOR: u16 = 5;
const RECORD_CONTEXT_CHAIN: u16 = 6;
const RECORD_CONTEXT_FRAME: u16 = 7;
const RECORD_NAMED_VALUE: u16 = 8;
const RECORD_PARAMETER_SOURCE: u16 = 9;
const RECORD_ERROR: u16 = 10;
const RECORD_ERROR_CONTEXT: u16 = 11;
const RECORD_HELP_BUNDLE: u16 = 12;
const RECORD_ERROR_BUNDLE: u16 = 13;
const RECORD_RENDER_COMMAND: u16 = 14;
const RECORD_RENDER_CONTEXT: u16 = 15;
const RECORD_RENDER_REGISTRATION: u16 = 16;
const RECORD_RENDER_PARAMETER: u16 = 17;
const RECORD_RENDER_GRAPH_INDEX: u16 = 18;
const RECORD_RENDER_NODE_IDENTITY: u16 = 19;
const RECORD_RENDER_PARAMETER_IDENTITY: u16 = 20;
const RECORD_RENDER_REGISTRATION_IDENTITY: u16 = 21;
const RECORD_OPTION_SPELLING: u16 = 22;
const RECORD_RANGE_DISPLAY: u16 = 23;
const RECORD_SUGGESTION_COMMAND_SPAN: u16 = 24;

/// Stable category for a snapshot codec failure.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u32)]
pub enum SnapshotErrorCode {
    InvalidLimits = 1,
    LimitExceeded = 2,
    Truncated = 3,
    InvalidMagic = 4,
    UnsupportedVersion = 5,
    InvalidKind = 6,
    InvalidReserved = 7,
    LengthMismatch = 8,
    InvalidRecord = 9,
    InvalidField = 10,
    InvalidWireType = 11,
    InvalidUtf8 = 12,
    InvalidValue = 13,
    InvalidIdentity = 14,
    InvalidGraph = 15,
    InvalidProjection = 16,
}

/// A deterministic snapshot codec error.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotError {
    code: SnapshotErrorCode,
    offset: usize,
    detail: &'static str,
}

impl SnapshotError {
    fn new(code: SnapshotErrorCode, offset: usize, detail: &'static str) -> Self {
        Self {
            code,
            offset,
            detail,
        }
    }

    /// Stable failure category.
    pub const fn code(&self) -> SnapshotErrorCode {
        self.code
    }

    /// Byte offset at which validation failed, or zero for model/limit errors.
    pub const fn offset(&self) -> usize {
        self.offset
    }
}

impl fmt::Display for SnapshotError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "snapshot {:?} at byte {}: {}",
            self.code, self.offset, self.detail
        )
    }
}

impl Error for SnapshotError {}

impl From<SnapshotProjectionError> for SnapshotError {
    fn from(_: SnapshotProjectionError) -> Self {
        Self::new(
            SnapshotErrorCode::InvalidProjection,
            0,
            "live command graph did not match its stable index",
        )
    }
}

/// Bounded resource policy for encoding and decoding snapshots.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SnapshotLimits {
    pub max_total_bytes: usize,
    pub max_records: usize,
    pub max_fields_per_record: usize,
    pub max_vector_elements: usize,
    pub max_string_bytes: usize,
    pub max_record_depth: usize,
    pub max_value_depth: usize,
    pub max_value_nodes: usize,
    pub max_value_container_items: usize,
}

impl SnapshotLimits {
    pub const HARD_MAX_TOTAL_BYTES: usize = 64 * 1024 * 1024;
    pub const HARD_MAX_RECORDS: usize = 4_000_000;
    pub const HARD_MAX_FIELDS_PER_RECORD: usize = 256;
    pub const HARD_MAX_VECTOR_ELEMENTS: usize = 1_000_000;
    pub const HARD_MAX_STRING_BYTES: usize = 16 * 1024 * 1024;
    pub const HARD_MAX_RECORD_DEPTH: usize = 64;
    pub const HARD_MAX_VALUE_DEPTH: usize = 64;
    pub const HARD_MAX_VALUE_NODES: usize = 1_000_000;
    pub const HARD_MAX_VALUE_CONTAINER_ITEMS: usize = 65_536;

    fn validate(self) -> Result<Self, SnapshotError> {
        let valid = self.max_total_bytes > 0
            && self.max_total_bytes <= Self::HARD_MAX_TOTAL_BYTES
            && self.max_records > 0
            && self.max_records <= Self::HARD_MAX_RECORDS
            && self.max_fields_per_record > 0
            && self.max_fields_per_record <= Self::HARD_MAX_FIELDS_PER_RECORD
            && self.max_vector_elements <= Self::HARD_MAX_VECTOR_ELEMENTS
            && self.max_string_bytes <= Self::HARD_MAX_STRING_BYTES
            && self.max_record_depth > 0
            && self.max_record_depth <= Self::HARD_MAX_RECORD_DEPTH
            && self.max_value_depth > 0
            && self.max_value_depth <= Self::HARD_MAX_VALUE_DEPTH
            && self.max_value_nodes > 0
            && self.max_value_nodes <= Self::HARD_MAX_VALUE_NODES
            && self.max_value_container_items <= Self::HARD_MAX_VALUE_CONTAINER_ITEMS;
        if valid {
            Ok(self)
        } else {
            Err(SnapshotError::new(
                SnapshotErrorCode::InvalidLimits,
                0,
                "limits must be within the stable hard maxima",
            ))
        }
    }
}

impl Default for SnapshotLimits {
    fn default() -> Self {
        Self {
            max_total_bytes: 16 * 1024 * 1024,
            max_records: 262_144,
            max_fields_per_record: 256,
            max_vector_elements: 65_536,
            max_string_bytes: 1024 * 1024,
            max_record_depth: 32,
            max_value_depth: 32,
            max_value_nodes: 65_536,
            max_value_container_items: 16_384,
        }
    }
}

/// An immutable owned canonical snapshot artifact.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SnapshotArtifact {
    bytes: Vec<u8>,
    kind: SnapshotKind,
}

/// One invocation-produced renderer bundle plus its exact copied receipts.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct InvocationSnapshotArtifact {
    pub artifact: SnapshotArtifact,
    pub receipt: SnapshotArtifactReceipt,
    pub insertion: RenderInsertion,
}

impl SnapshotArtifact {
    /// Snapshot a live finished command graph into owned canonical bytes.
    pub fn from_command(
        command: &dyn CommandLike,
        limits: SnapshotLimits,
    ) -> Result<Self, SnapshotError> {
        Self::encode(
            &SnapshotDocument::Command(
                CommandSnapshot::from_command(command).map_err(SnapshotError::from)?,
            ),
            limits,
        )
    }

    /// Produce a bundle and exact result-local insertion receipt using the
    /// supplied context as the sole renderer console authority. Completed and
    /// explicit-exit outcomes return `Ok(None)`.
    pub fn from_invocation(
        command: &dyn CommandLike,
        result: &mut InvocationResult,
        limits: SnapshotLimits,
    ) -> Result<Option<InvocationSnapshotArtifact>, SnapshotError> {
        let slot = match result.render_slot() {
            Some(slot) => slot,
            None => return Ok(None),
        };
        let context = result.render_context_view();
        let render_target_node_id = result.render_target_command_id();
        let render_target_registration_id = result.render_target_registration_id();
        let render_usage = result.render_usage().map(str::to_owned);
        let (document, role, fingerprint, channel) = match result.outcome() {
            crate::invocation::InvocationOutcome::HelpRequested {
                help: _,
                target_command_id,
            } => {
                if render_target_node_id != Some(target_command_id.get()) {
                    return Err(model_error(
                        SnapshotErrorCode::InvalidProjection,
                        "help outcome target disagrees with invocation render facts",
                    ));
                }
                let bundle = HelpBundle::project(
                    command,
                    target_command_id.get(),
                    render_target_registration_id,
                    render_usage.clone().ok_or_else(|| {
                        model_error(
                            SnapshotErrorCode::InvalidProjection,
                            "help outcome is missing exact Click usage",
                        )
                    })?,
                    context,
                    slot.render_request_id(),
                )?;
                let role = bundle.operation_role;
                let fingerprint = bundle.graph_fingerprint;
                (
                    SnapshotDocument::HelpBundle(bundle),
                    role,
                    fingerprint,
                    RenderChannel::Stdout,
                )
            }
            crate::invocation::InvocationOutcome::Error { error } => {
                fn project_failure(
                    error: &crate::invocation::InvocationFailure,
                ) -> Result<ErrorSnapshot, SnapshotError> {
                    let suggestions = error.suggestions().to_vec();
                    let suggestion_command_spans = suggestions
                        .iter()
                        .enumerate()
                        .filter(|(_, suggestion)| !suggestion.is_empty())
                        .map(|(index, suggestion)| {
                            Ok(SuggestionCommandSpan {
                                suggestion_index: u32::try_from(index).map_err(|_| {
                                    model_error(
                                        SnapshotErrorCode::LimitExceeded,
                                        "suggestion index exceeds the CSB u32 range",
                                    )
                                })?,
                                byte_start: 0,
                                byte_end: u32::try_from(suggestion.len()).map_err(|_| {
                                    model_error(
                                        SnapshotErrorCode::LimitExceeded,
                                        "suggestion text exceeds the CSB u32 range",
                                    )
                                })?,
                            })
                        })
                        .collect::<Result<Vec<_>, SnapshotError>>()?;
                    Ok(ErrorSnapshot {
                        kind: error.kind(),
                        exit_code: error.exit_code(),
                        display_text: error.message().to_owned(),
                        command_path: error.context().and_then(|ctx| ctx.command_path.clone()),
                        family: error.family() as u16,
                        semantic_message: error.semantic_message().map(str::to_owned),
                        parameter_id: error.parameter().and_then(|value| value.id()),
                        parameter_name: error
                            .parameter()
                            .and_then(|value| value.name().map(str::to_owned)),
                        parameter_hints: error
                            .parameter()
                            .map_or_else(Vec::new, |value| value.hints().to_vec()),
                        parameter_kind: error.parameter().map(|value| match value.kind() {
                            ParamType::Argument => 1,
                            ParamType::Option => 2,
                            ParamType::Parameter => 3,
                        }),
                        option_name: error.option_name().map(str::to_owned),
                        suggestions,
                        suggestion_command_spans,
                        path: error.path().map(str::to_owned),
                        host_operation: error.host().and_then(|value| value.operation_code()),
                        callback_family: error.callback_family().map(|value| value as u32),
                        retryable: false,
                        stable_host_cause: error.host().and_then(|value| value.stable_code()),
                        limit_kind: error.limit().map(|value| value.kind_code()),
                        cancellation_stage: error.cancellation_stage().map(|value| value as u16),
                        limit_actual: error.limit().map(|value| value.actual()),
                        limit_maximum: error.limit().map(|value| value.maximum()),
                        limit_name: error.limit().map(|value| value.name().to_owned()),
                        graph_fingerprint: None,
                        secondary: error
                            .secondary()
                            .iter()
                            .map(project_failure)
                            .collect::<Result<Vec<_>, _>>()?,
                        suppressed_outcome: error.suppressed_outcome().map(
                            |outcome| match outcome {
                                crate::error::SuppressedOutcome::Completed => {
                                    ErrorSuppressedOutcome::Completed
                                }
                                crate::error::SuppressedOutcome::HelpRequested => {
                                    ErrorSuppressedOutcome::HelpRequested
                                }
                                crate::error::SuppressedOutcome::ExplicitExit(code) => {
                                    ErrorSuppressedOutcome::ExplicitExit(code)
                                }
                            },
                        ),
                    })
                }
                let bundle = ErrorBundle::project(
                    command,
                    project_failure(error)?,
                    render_target_node_id,
                    render_target_registration_id,
                    render_usage.clone().ok_or_else(|| {
                        model_error(
                            SnapshotErrorCode::InvalidProjection,
                            "error outcome is missing exact Click usage",
                        )
                    })?,
                    context,
                    slot.render_request_id(),
                )?;
                let fingerprint = bundle.graph_fingerprint;
                (
                    SnapshotDocument::ErrorBundle(Box::new(bundle)),
                    RenderOperationRole::StructuredError,
                    fingerprint,
                    RenderChannel::Stderr,
                )
            }
            crate::invocation::InvocationOutcome::Completed(_)
            | crate::invocation::InvocationOutcome::ExplicitExit { .. } => return Ok(None),
        };
        let artifact = Self::encode(&document, limits)?;
        let receipt = SnapshotArtifactReceipt {
            render_request_id: slot.render_request_id(),
            required_operation_role: role,
            snapshot_kind: artifact.kind,
            schema_major: SCHEMA_MAJOR,
            schema_minor: SCHEMA_MINOR,
            feature_flags: 0,
            artifact_length: artifact.bytes.len() as u64,
            artifact_sha256: Sha256::digest(&artifact.bytes).into(),
            graph_fingerprint: fingerprint,
        };
        let insertion = RenderInsertion {
            slot_id: slot.slot_id(),
            event_sequence: slot.event_sequence(),
            channel,
        };
        result
            .install_render_artifact(artifact.bytes.clone(), receipt.clone(), insertion, limits)
            .map_err(|_| {
                SnapshotError::new(
                    SnapshotErrorCode::InvalidProjection,
                    0,
                    "invocation render member rejected artifact installation",
                )
            })?;
        Ok(Some(InvocationSnapshotArtifact {
            insertion,
            artifact,
            receipt,
        }))
    }

    /// Encode an owned DTO into canonical snapshot bytes.
    pub fn encode(
        document: &SnapshotDocument,
        limits: SnapshotLimits,
    ) -> Result<Self, SnapshotError> {
        let limits = limits.validate()?;
        validate_document(document, limits)?;
        let mut budget = EncodeBudget::default();
        let root = encode_document(document, limits, &mut budget)?;
        let total_len = HEADER_LEN.checked_add(root.len()).ok_or_else(|| {
            SnapshotError::new(
                SnapshotErrorCode::LimitExceeded,
                0,
                "artifact length overflow",
            )
        })?;
        ensure_limit(
            total_len,
            limits.max_total_bytes,
            "artifact byte limit exceeded",
        )?;

        let mut bytes = Vec::with_capacity(total_len);
        bytes.extend_from_slice(&MAGIC);
        push_u16(&mut bytes, HEADER_LEN as u16);
        push_u16(&mut bytes, SCHEMA_MAJOR);
        push_u16(&mut bytes, SCHEMA_MINOR);
        push_u16(&mut bytes, document.kind() as u16);
        push_u32(&mut bytes, 0);
        push_u32(&mut bytes, 0);
        push_u64(&mut bytes, total_len as u64);
        push_u64(&mut bytes, root.len() as u64);
        push_u64(&mut bytes, 0);
        bytes.extend_from_slice(&root);
        Ok(Self {
            bytes,
            kind: document.kind(),
        })
    }

    /// Validate and take ownership of externally supplied bytes.
    pub fn from_bytes(bytes: Vec<u8>, limits: SnapshotLimits) -> Result<Self, SnapshotError> {
        Self::decode_owned(bytes, limits).map(|(artifact, _)| artifact)
    }

    /// Validate, take ownership, and return the decoded DTO in one bounded pass.
    pub fn decode_owned(
        bytes: Vec<u8>,
        limits: SnapshotLimits,
    ) -> Result<(Self, SnapshotDocument), SnapshotError> {
        let limits = limits.validate()?;
        let document = decode_document(&bytes, limits)?;
        let artifact = Self {
            bytes,
            kind: document.kind(),
        };
        Ok((artifact, document))
    }

    /// Decode and validate this artifact.
    pub fn decode(&self, limits: SnapshotLimits) -> Result<SnapshotDocument, SnapshotError> {
        decode_document(&self.bytes, limits.validate()?)
    }

    /// Borrow the complete artifact bytes.
    pub fn as_bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Consume the artifact and return its owned bytes.
    pub fn into_bytes(self) -> Vec<u8> {
        self.bytes
    }

    /// Return the validated artifact kind.
    pub const fn kind(&self) -> SnapshotKind {
        self.kind
    }
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
enum WireType {
    Bool = 8,
    U32 = 3,
    U64 = 4,
    I32 = 5,
    EnumU16 = 9,
    Utf8 = 10,
    Bytes = 11,
    Record = 12,
    Value = 13,
    VectorU64 = 14,
    VectorUtf8 = 15,
    VectorRecord = 17,
}

#[derive(Clone)]
struct EncodedField {
    id: u16,
    wire: WireType,
    count: u32,
    payload: Vec<u8>,
}

#[derive(Default)]
struct EncodeBudget {
    records: usize,
}

fn encode_document(
    document: &SnapshotDocument,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
) -> Result<Vec<u8>, SnapshotError> {
    match document {
        SnapshotDocument::Command(snapshot) => encode_command(snapshot, limits, budget, 1),
        SnapshotDocument::Context(snapshot) => encode_context(snapshot, limits, budget),
        SnapshotDocument::Error(snapshot) => encode_error(snapshot, None, limits, budget, 1),
        SnapshotDocument::HelpBundle(snapshot) => encode_help_bundle(snapshot, limits, budget),
        SnapshotDocument::ErrorBundle(snapshot) => encode_error_bundle(snapshot, limits, budget),
    }
}

fn encode_command(
    snapshot: &CommandSnapshot,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    let nodes = snapshot
        .nodes
        .iter()
        .map(|node| {
            let mut fields = vec![field_u64(1, node.id), field_enum(2, node.kind as u16)];
            if let Some(name) = &node.name {
                fields.push(field_utf8(3, name));
            }
            if let Some(help) = &node.help {
                fields.push(field_utf8(4, help));
            }
            if let Some(epilog) = &node.epilog {
                fields.push(field_utf8(5, epilog));
            }
            if let Some(short_help) = &node.short_help {
                fields.push(field_utf8(6, short_help));
            }
            fields.extend([
                field_utf8(7, &node.options_metavar),
                field_bool(8, node.add_help_option),
                field_bool(9, node.no_args_is_help),
                field_bool(10, node.hidden),
            ]);
            if let Some(reason) = &node.deprecated_reason {
                fields.push(field_utf8(11, reason));
            }
            fields.extend([
                field_bool(12, node.allow_extra_args),
                field_bool(13, node.allow_interspersed_args),
                field_bool(14, node.ignore_unknown_options),
                field_vector_u64(
                    15,
                    snapshot
                        .parameters
                        .iter()
                        .filter(|p| p.command_id == node.id)
                        .map(|p| p.id)
                        .collect(),
                ),
                field_vector_u64(
                    16,
                    snapshot
                        .registrations
                        .iter()
                        .filter(|r| r.parent_id == node.id)
                        .map(|r| r.id)
                        .collect(),
                ),
                field_bool(17, node.has_command_callback),
            ]);
            if node.kind != CommandKind::Command {
                fields.extend([
                    field_bool(18, node.chain.expect("group snapshot has chain")),
                    field_bool(
                        19,
                        node.invoke_without_command
                            .expect("group snapshot has invoke-without-command"),
                    ),
                    field_bool(
                        20,
                        node.subcommand_required
                            .expect("group snapshot has subcommand-required"),
                    ),
                    field_utf8(
                        21,
                        node.subcommand_metavar
                            .as_deref()
                            .expect("group snapshot has subcommand metavar"),
                    ),
                    field_bool(
                        22,
                        node.has_result_callback
                            .expect("group snapshot has result-callback metadata"),
                    ),
                ]);
            }
            if node.kind == CommandKind::Collection {
                fields.push(field_u32(
                    23,
                    node.collection_source_count
                        .expect("collection snapshot has source count"),
                ));
            }
            encode_record(RECORD_COMMAND_NODE, fields, limits, budget, depth + 1)
        })
        .collect::<Result<Vec<_>, _>>()?;
    let registrations = snapshot
        .registrations
        .iter()
        .map(|registration| {
            encode_record(
                RECORD_REGISTRATION,
                vec![
                    field_u64(1, registration.id),
                    field_u64(2, registration.parent_id),
                    field_u64(3, registration.target_id),
                    field_utf8(4, &registration.name),
                    field_u32(5, registration.display_index),
                    field_bool(6, registration.is_canonical),
                ],
                limits,
                budget,
                depth + 1,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let parameters = snapshot
        .parameters
        .iter()
        .map(|parameter| {
            let type_kind = match parameter.type_label.as_str() {
                "boolean" => 5,
                "integer" => 3,
                "TEXT" | "text" => 1,
                _ => 13,
            };
            let mut descriptor_fields = vec![
                field_enum(1, type_kind),
                field_utf8(2, &parameter.type_label),
            ];
            if !parameter.metavar.is_empty() {
                descriptor_fields.push(field_utf8(3, &parameter.metavar));
            }
            descriptor_fields.extend([field_bool(5, false), field_bool(6, false)]);
            let descriptor = encode_record(
                RECORD_TYPE_DESCRIPTOR,
                descriptor_fields,
                limits,
                budget,
                depth + 2,
            )?;
            let long = parameter
                .spellings
                .iter()
                .filter(|v| v.starts_with("--"))
                .map(|v| {
                    encode_option_spelling(
                        &OptionSpelling {
                            spelling: v.clone(),
                            branch: SpellingBranch::Primary,
                        },
                        limits,
                        budget,
                        depth + 2,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let short = parameter
                .spellings
                .iter()
                .filter(|v| !v.starts_with("--"))
                .map(|v| {
                    encode_option_spelling(
                        &OptionSpelling {
                            spelling: v.clone(),
                            branch: SpellingBranch::Primary,
                        },
                        limits,
                        budget,
                        depth + 2,
                    )
                })
                .collect::<Result<Vec<_>, _>>()?;
            let mut fields = vec![
                field_u64(1, parameter.id),
                field_u64(2, parameter.command_id),
                field_enum(3, parameter.kind as u16),
                field_u32(4, parameter.declaration_index),
                field_utf8(5, &parameter.name),
                field_enum(6, 1),
                field_u32(7, 1),
                field_bool(8, false),
                field_bool(9, false),
                field_bool(10, true),
                field_bool(11, parameter.required),
                field_vector_utf8(12, &[], limits)?,
            ];
            if let Some(help) = &parameter.help {
                fields.push(field_utf8(13, help));
            }
            fields.push(field_bool(14, parameter.hidden));
            if !parameter.metavar.is_empty() {
                fields.push(field_utf8(15, &parameter.metavar));
            }
            fields.extend([
                field_record(17, descriptor),
                field_bool(19, false),
                field_bool(20, false),
            ]);
            if parameter.kind == ParameterKind::Option {
                fields.extend([
                    field_vector_records(21, &long, limits)?,
                    field_vector_records(22, &short, limits)?,
                    field_bool(23, parameter.metavar.is_empty()),
                    field_bool(24, parameter.type_label == "boolean"),
                    field_bool(
                        27,
                        parameter.type_label == "integer" && parameter.metavar.is_empty(),
                    ),
                ]);
            }
            fields.push(field_bool(37, false));
            encode_record(RECORD_PARAMETER, fields, limits, budget, depth + 1)
        })
        .collect::<Result<Vec<_>, SnapshotError>>()?;
    let mut root_fields = vec![
        field_u64(1, snapshot.root_id),
        field_vector_records(2, &nodes, limits)?,
        field_vector_records(3, &parameters, limits)?,
        field_vector_records(4, &registrations, limits)?,
        field_u64(
            5,
            if snapshot
                .nodes
                .iter()
                .any(|n| n.kind == CommandKind::Collection)
            {
                1
            } else {
                0
            },
        ),
        field_u64(6, snapshot.nodes.last().map_or(0, |v| v.id)),
        field_u64(7, snapshot.parameters.last().map_or(0, |v| v.id)),
        field_u64(8, snapshot.registrations.last().map_or(0, |v| v.id)),
    ];
    let mut fingerprint_budget = EncodeBudget::default();
    let fingerprint_source = encode_record(
        RECORD_COMMAND_TREE,
        root_fields.clone(),
        limits,
        &mut fingerprint_budget,
        depth,
    )?;
    let mut hasher = Sha256::new();
    hasher.update(b"click-command-graph\0v1\0");
    hasher.update(fingerprint_source);
    let fingerprint: [u8; 32] = hasher.finalize().into();
    root_fields.push(field_bytes(9, &fingerprint));
    encode_record(RECORD_COMMAND_TREE, root_fields, limits, budget, depth)
}

pub(crate) fn command_graph_fingerprint(snapshot: &CommandSnapshot) -> [u8; 32] {
    let mut budget = EncodeBudget::default();
    encode_command(snapshot, SnapshotLimits::default(), &mut budget, 1)
        .ok()
        .and_then(|bytes| bytes.get(bytes.len().checked_sub(32)?..)?.try_into().ok())
        .unwrap_or([0; 32])
}

fn encode_context(
    snapshot: &ContextSnapshot,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
) -> Result<Vec<u8>, SnapshotError> {
    let mut value_budget = ValueBudget::default();
    let values = snapshot
        .parameters
        .iter()
        .map(|entry| {
            let value = encode_value(&entry.value, limits, &mut value_budget, 1)?;
            encode_record(
                RECORD_NAMED_VALUE,
                vec![field_utf8(1, &entry.name), field_value(3, value)],
                limits,
                budget,
                3,
            )
        })
        .collect::<Result<Vec<_>, SnapshotError>>()?;
    let mut frame_fields = vec![field_u64(1, snapshot.context_id)];
    if let Some(command_id) = snapshot.command_id {
        frame_fields.push(field_u64(3, command_id));
    }
    frame_fields.push(field_utf8(6, &snapshot.command_path));
    frame_fields.push(field_vector_records(7, &values, limits)?);
    frame_fields.push(field_vector_utf8(8, &snapshot.remaining_args, limits)?);
    let frame = encode_record(RECORD_CONTEXT_FRAME, frame_fields, limits, budget, 2)?;
    encode_record(
        RECORD_CONTEXT_CHAIN,
        vec![
            field_vector_records(1, &[frame], limits)?,
            field_u64(2, snapshot.context_id),
        ],
        limits,
        budget,
        1,
    )
}

fn encode_error(
    snapshot: &ErrorSnapshot,
    render_context: Option<&RenderContextView>,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    let mut fields = vec![
        field_u32(1, snapshot.kind),
        field_enum(2, snapshot.family),
        field_i32(3, snapshot.exit_code),
    ];
    if let Some(message) = &snapshot.semantic_message {
        fields.push(field_utf8(4, message));
    }
    fields.push(field_utf8(5, &snapshot.display_text));
    if let Some(parameter_id) = snapshot.parameter_id {
        fields.push(field_u64(6, parameter_id));
    }
    if let Some(name) = &snapshot.parameter_name {
        fields.push(field_utf8(7, name));
    }
    fields.push(field_vector_utf8(8, &snapshot.parameter_hints, limits)?);
    if let Some(kind) = snapshot.parameter_kind {
        fields.push(field_enum(9, kind));
    }
    if let Some(name) = &snapshot.option_name {
        fields.push(field_utf8(10, name));
    }
    fields.push(field_vector_utf8(11, &snapshot.suggestions, limits)?);
    if let Some(path) = &snapshot.path {
        fields.push(field_utf8(12, path));
    }
    if let Some(operation) = snapshot.host_operation {
        fields.push(field_u32(13, operation));
    }
    if let Some(family) = snapshot.callback_family {
        fields.push(field_u32(14, family));
    }
    if let Some(outcome) = snapshot.suppressed_outcome {
        let tag = match outcome {
            ErrorSuppressedOutcome::Completed => 1,
            ErrorSuppressedOutcome::HelpRequested => 2,
            ErrorSuppressedOutcome::ExplicitExit(_) => 4,
        };
        fields.push(field_enum(16, tag));
    }
    if let Some(command_path) = &snapshot.command_path {
        let help_option_names = render_context
            .map(|context| context.help_option_names.as_slice())
            .unwrap_or(&[]);
        let color_policy = render_context.map_or(1, |context| context.color_policy);
        let sources = render_context
            .map(|context| context.parameter_sources.as_slice())
            .unwrap_or(&[])
            .iter()
            .map(|source| {
                let mut fields = Vec::new();
                if let Some(id) = source.parameter_id {
                    fields.push(field_u64(1, id));
                }
                fields.push(field_utf8(2, &source.parameter_name));
                fields.push(field_enum(3, source.source));
                encode_record(RECORD_PARAMETER_SOURCE, fields, limits, budget, depth + 2)
            })
            .collect::<Result<Vec<_>, _>>()?;
        let context = encode_record(
            RECORD_ERROR_CONTEXT,
            vec![
                field_utf8(1, command_path),
                field_vector_utf8(3, help_option_names, limits)?,
                field_enum(4, color_policy),
                field_vector_records(5, &sources, limits)?,
            ],
            limits,
            budget,
            depth + 1,
        )?;
        fields.push(field_record(17, context));
    }
    fields.push(field_bool(18, snapshot.retryable));
    if let Some(code) = snapshot.stable_host_cause {
        fields.push(field_u32(19, code));
    }
    if let Some(kind) = snapshot.limit_kind {
        fields.push(field_u32(20, kind));
    }
    if let Some(stage) = snapshot.cancellation_stage {
        fields.push(field_enum(22, stage));
    }
    let secondary = snapshot
        .secondary
        .iter()
        .map(|error| encode_error(error, render_context, limits, budget, depth + 1))
        .collect::<Result<Vec<_>, _>>()?;
    fields.push(field_vector_records(27, &secondary, limits)?);
    if let Some(actual) = snapshot.limit_actual {
        fields.push(field_u64(28, actual));
    }
    if let Some(maximum) = snapshot.limit_maximum {
        fields.push(field_u64(29, maximum));
    }
    if let Some(name) = &snapshot.limit_name {
        fields.push(field_utf8(30, name));
    }
    fields.push(field_u64(31, 0));
    if let Some(fingerprint) = snapshot.graph_fingerprint {
        fields.push(field_bytes(32, &fingerprint));
    }
    if let Some(ErrorSuppressedOutcome::ExplicitExit(code)) = snapshot.suppressed_outcome {
        fields.push(field_i32(33, code));
    }
    let suggestion_command_spans = snapshot
        .suggestion_command_spans
        .iter()
        .map(|span| {
            encode_record(
                RECORD_SUGGESTION_COMMAND_SPAN,
                vec![
                    field_u32(1, span.suggestion_index),
                    field_u32(2, span.byte_start),
                    field_u32(3, span.byte_end),
                ],
                limits,
                budget,
                depth + 1,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    fields.push(field_vector_records(35, &suggestion_command_spans, limits)?);
    encode_record(RECORD_ERROR, fields, limits, budget, depth)
}

fn encode_render_parameter(
    value: &RenderParameter,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    let long = value
        .long_spellings
        .iter()
        .map(|spelling| encode_option_spelling(spelling, limits, budget, depth + 1))
        .collect::<Result<Vec<_>, _>>()?;
    let short = value
        .short_spellings
        .iter()
        .map(|spelling| encode_option_spelling(spelling, limits, budget, depth + 1))
        .collect::<Result<Vec<_>, _>>()?;
    let mut fields = vec![
        field_u64(1, value.id),
        field_enum(2, value.kind as u16),
        field_u32(3, value.display_index),
        field_utf8(4, &value.name),
        field_vector_records(5, &long, limits)?,
        field_vector_records(6, &short, limits)?,
        field_utf8(7, &value.display_label),
    ];
    if let Some(metavar) = &value.display_metavar {
        fields.push(field_utf8(8, metavar));
    }
    fields.push(field_utf8(9, &value.display_help));
    fields.push(field_bool(10, value.required));
    if let Some(reason) = &value.deprecated_reason {
        fields.push(field_utf8(11, reason));
    }
    fields.push(field_enum(12, value.default_disposition as u16));
    if let Some(text) = &value.default_display_text {
        fields.push(field_utf8(13, text));
    }
    fields.push(field_vector_utf8(14, &value.environment_names, limits)?);
    if let Some(v) = value.is_flag {
        fields.push(field_bool(15, v));
    }
    if let Some(v) = value.is_bool_flag {
        fields.push(field_bool(16, v));
    }
    if let Some(v) = value.count_mode {
        fields.push(field_bool(17, v));
    }
    if let Some(text) = &value.prompt_text {
        fields.push(field_utf8(18, text));
    }
    if let Some(v) = value.confirmation_prompt {
        fields.push(field_bool(19, v));
    }
    if let Some(v) = value.hide_input {
        fields.push(field_bool(20, v));
    }
    if value.synthetic_help_option {
        fields.push(field_enum(21, 1));
    }
    fields.push(field_bool(22, value.effective_show_environment));
    if let Some(v) = value.has_exact_secondary_branch_value {
        fields.push(field_bool(23, v));
    }
    if let Some(range) = &value.range_display {
        let mut range_fields = vec![
            field_enum(1, range.numeric_kind),
            field_enum(2, range.minimum_bound_kind),
        ];
        if let Some(text) = &range.minimum_text {
            range_fields.push(field_utf8(3, text));
        }
        range_fields.push(field_enum(4, range.maximum_bound_kind));
        if let Some(text) = &range.maximum_text {
            range_fields.push(field_utf8(5, text));
        }
        range_fields.push(field_utf8(6, &range.canonical_fragment));
        fields.push(field_record(
            24,
            encode_record(
                RECORD_RANGE_DISPLAY,
                range_fields,
                limits,
                budget,
                depth + 1,
            )?,
        ));
    }
    encode_record(RECORD_RENDER_PARAMETER, fields, limits, budget, depth)
}

fn encode_option_spelling(
    value: &OptionSpelling,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    encode_record(
        RECORD_OPTION_SPELLING,
        vec![
            field_utf8(1, &value.spelling),
            field_enum(2, value.branch as u16),
        ],
        limits,
        budget,
        depth,
    )
}

fn encode_render_registration(
    value: &RenderRegistration,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    let mut fields = vec![
        field_u64(1, value.id),
        field_u64(2, value.target_node_id),
        field_utf8(3, &value.registered_name),
        field_utf8(4, &value.canonical_name),
        field_vector_utf8(5, &value.aliases, limits)?,
        field_utf8(6, &value.short_help),
    ];
    if let Some(reason) = &value.deprecated_reason {
        fields.push(field_utf8(7, reason));
    }
    fields.push(field_u32(8, value.display_index));
    encode_record(RECORD_RENDER_REGISTRATION, fields, limits, budget, depth)
}

fn encode_render_command(
    value: &RenderCommandView,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    let parameters = value
        .effective_parameters
        .iter()
        .map(|v| encode_render_parameter(v, limits, budget, depth + 1))
        .collect::<Result<Vec<_>, _>>()?;
    let registrations = value
        .effective_registrations
        .iter()
        .map(|v| encode_render_registration(v, limits, budget, depth + 1))
        .collect::<Result<Vec<_>, _>>()?;
    let mut fields = vec![
        field_u64(1, value.target_node_id),
        field_enum(2, value.kind as u16),
    ];
    if let Some(id) = value.target_registration_id {
        fields.push(field_u64(3, id));
    }
    if let Some(name) = &value.canonical_name {
        fields.push(field_utf8(4, name));
    }
    fields.extend([
        field_utf8(5, &value.command_path),
        field_utf8(6, &value.usage),
    ]);
    if let Some(help) = &value.help {
        fields.push(field_utf8(7, help));
    }
    if let Some(epilog) = &value.epilog {
        fields.push(field_utf8(8, epilog));
    }
    if let Some(short_help) = &value.short_help {
        fields.push(field_utf8(9, short_help));
    }
    if let Some(reason) = &value.deprecated_reason {
        fields.push(field_utf8(10, reason));
    }
    fields.extend([
        field_vector_records(11, &parameters, limits)?,
        field_vector_records(12, &registrations, limits)?,
        field_u64(13, value.graph_feature_bits),
        field_enum(14, 1),
    ]);
    encode_record(RECORD_RENDER_COMMAND, fields, limits, budget, depth)
}

fn encode_render_context(
    value: &RenderContextView,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    let mut fields = vec![
        field_u64(1, value.active_context_id),
        field_utf8(2, &value.command_path),
        field_u32(3, value.terminal_width),
        field_u32(4, value.terminal_height),
    ];
    if let Some(width) = value.maximum_content_width {
        fields.push(field_u32(5, width));
    }
    let sources = value
        .parameter_sources
        .iter()
        .map(|source| {
            let mut fields = Vec::new();
            if let Some(id) = source.parameter_id {
                fields.push(field_u64(1, id));
            }
            fields.push(field_utf8(2, &source.parameter_name));
            fields.push(field_enum(3, source.source));
            encode_record(RECORD_PARAMETER_SOURCE, fields, limits, budget, depth + 1)
        })
        .collect::<Result<Vec<_>, _>>()?;
    fields.extend([
        field_u64(6, value.terminal_capability_bits),
        field_enum(7, value.color_policy),
        field_enum(8, value.show_default_policy),
        field_vector_utf8(9, &value.help_option_names, limits)?,
        field_vector_records(10, &sources, limits)?,
        field_enum(11, 1),
    ]);
    encode_record(RECORD_RENDER_CONTEXT, fields, limits, budget, depth)
}

fn encode_render_graph_index(
    value: &RenderGraphIndex,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    let nodes = value
        .nodes
        .iter()
        .map(|v| {
            encode_record(
                RECORD_RENDER_NODE_IDENTITY,
                vec![field_u64(1, v.id), field_enum(2, v.kind as u16)],
                limits,
                budget,
                depth + 1,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let parameters = value
        .parameters
        .iter()
        .map(|v| {
            encode_record(
                RECORD_RENDER_PARAMETER_IDENTITY,
                vec![
                    field_u64(1, v.id),
                    field_u64(2, v.owner_node_id),
                    field_enum(3, v.kind as u16),
                ],
                limits,
                budget,
                depth + 1,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let registrations = value
        .registrations
        .iter()
        .map(|v| {
            encode_record(
                RECORD_RENDER_REGISTRATION_IDENTITY,
                vec![
                    field_u64(1, v.id),
                    field_u64(2, v.parent_node_id),
                    field_u64(3, v.target_node_id),
                ],
                limits,
                budget,
                depth + 1,
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    encode_record(
        RECORD_RENDER_GRAPH_INDEX,
        vec![
            field_vector_records(1, &nodes, limits)?,
            field_vector_records(2, &parameters, limits)?,
            field_vector_records(3, &registrations, limits)?,
            field_u64(4, value.maximum_node_id),
            field_u64(5, value.maximum_parameter_id),
            field_u64(6, value.maximum_registration_id),
            field_u64(7, value.graph_feature_bits),
        ],
        limits,
        budget,
        depth,
    )
}

fn encode_help_bundle(
    snapshot: &HelpBundle,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
) -> Result<Vec<u8>, SnapshotError> {
    let command = encode_render_command(&snapshot.command, limits, budget, 2)?;
    let context = encode_render_context(&snapshot.context, limits, budget, 2)?;
    let index = encode_render_graph_index(&snapshot.graph_index, limits, budget, 2)?;
    let mut fields = vec![
        field_record(1, command),
        field_record(2, context),
        field_bytes(3, &snapshot.graph_fingerprint),
        field_u64(4, snapshot.target_node_id),
    ];
    if let Some(id) = snapshot.target_registration_id {
        fields.push(field_u64(5, id));
    }
    fields.extend([
        field_u64(6, snapshot.render_request_id),
        field_record(7, index),
        field_enum(8, snapshot.operation_role as u16),
    ]);
    encode_record(RECORD_HELP_BUNDLE, fields, limits, budget, 1)
}

fn encode_error_bundle(
    snapshot: &ErrorBundle,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
) -> Result<Vec<u8>, SnapshotError> {
    let error = encode_error(&snapshot.error, Some(&snapshot.context), limits, budget, 2)?;
    let command = snapshot
        .command
        .as_ref()
        .map(|v| encode_render_command(v, limits, budget, 2))
        .transpose()?;
    let context = encode_render_context(&snapshot.context, limits, budget, 2)?;
    let mut fields = vec![field_record(1, error)];
    if let Some(command) = command {
        fields.push(field_record(2, command));
    }
    fields.extend([
        field_record(3, context),
        field_bytes(4, &snapshot.graph_fingerprint),
    ]);
    if let Some(id) = snapshot.target_node_id {
        fields.push(field_u64(5, id));
    }
    if let Some(id) = snapshot.target_registration_id {
        fields.push(field_u64(6, id));
    }
    fields.extend([
        field_enum(7, snapshot.render_class as u16),
        field_u64(8, snapshot.render_request_id),
        field_enum(9, 1),
        field_enum(10, snapshot.operation_role as u16),
    ]);
    encode_record(RECORD_ERROR_BUNDLE, fields, limits, budget, 1)
}

fn field_u32(id: u16, value: u32) -> EncodedField {
    EncodedField {
        id,
        wire: WireType::U32,
        count: 1,
        payload: value.to_le_bytes().to_vec(),
    }
}

fn field_u64(id: u16, value: u64) -> EncodedField {
    EncodedField {
        id,
        wire: WireType::U64,
        count: 1,
        payload: value.to_le_bytes().to_vec(),
    }
}

fn field_i32(id: u16, value: i32) -> EncodedField {
    EncodedField {
        id,
        wire: WireType::I32,
        count: 1,
        payload: value.to_le_bytes().to_vec(),
    }
}

fn field_bool(id: u16, value: bool) -> EncodedField {
    EncodedField {
        id,
        wire: WireType::Bool,
        count: 1,
        payload: vec![u8::from(value)],
    }
}

fn field_enum(id: u16, value: u16) -> EncodedField {
    EncodedField {
        id,
        wire: WireType::EnumU16,
        count: 1,
        payload: value.to_le_bytes().to_vec(),
    }
}

fn field_utf8(id: u16, value: &str) -> EncodedField {
    EncodedField {
        id,
        wire: WireType::Utf8,
        count: 1,
        payload: value.as_bytes().to_vec(),
    }
}

fn field_bytes(id: u16, value: &[u8]) -> EncodedField {
    EncodedField {
        id,
        wire: WireType::Bytes,
        count: 1,
        payload: value.to_vec(),
    }
}

fn field_value(id: u16, payload: Vec<u8>) -> EncodedField {
    EncodedField {
        id,
        wire: WireType::Value,
        count: 1,
        payload,
    }
}

fn field_record(id: u16, payload: Vec<u8>) -> EncodedField {
    EncodedField {
        id,
        wire: WireType::Record,
        count: 1,
        payload,
    }
}

fn field_vector_records(
    id: u16,
    records: &[Vec<u8>],
    limits: SnapshotLimits,
) -> Result<EncodedField, SnapshotError> {
    ensure_limit(
        records.len(),
        limits.max_vector_elements,
        "record vector element limit exceeded",
    )?;
    let payload = encode_variable_vector(records.iter().map(Vec::as_slice), records.len(), limits)?;
    Ok(EncodedField {
        id,
        wire: WireType::VectorRecord,
        count: records.len() as u32,
        payload,
    })
}

fn field_vector_utf8(
    id: u16,
    values: &[String],
    limits: SnapshotLimits,
) -> Result<EncodedField, SnapshotError> {
    ensure_limit(
        values.len(),
        limits.max_vector_elements,
        "string vector element limit exceeded",
    )?;
    let payload = encode_variable_vector(
        values.iter().map(|value| value.as_bytes()),
        values.len(),
        limits,
    )?;
    Ok(EncodedField {
        id,
        wire: WireType::VectorUtf8,
        count: values.len() as u32,
        payload,
    })
}

fn field_vector_u64(id: u16, values: Vec<u64>) -> EncodedField {
    let mut payload = Vec::with_capacity(values.len() * 8);
    for value in &values {
        payload.extend_from_slice(&value.to_le_bytes());
    }
    EncodedField {
        id,
        wire: WireType::VectorU64,
        count: values.len() as u32,
        payload,
    }
}

fn encode_variable_vector<'a>(
    values: impl Iterator<Item = &'a [u8]> + Clone,
    count: usize,
    limits: SnapshotLimits,
) -> Result<Vec<u8>, SnapshotError> {
    let table_len = count
        .checked_add(1)
        .and_then(|value| value.checked_mul(8))
        .ok_or_else(|| {
            SnapshotError::new(SnapshotErrorCode::LimitExceeded, 0, "vector table overflow")
        })?;
    let data_len = values.clone().try_fold(0usize, |total, value| {
        total.checked_add(value.len()).ok_or_else(|| {
            SnapshotError::new(SnapshotErrorCode::LimitExceeded, 0, "vector data overflow")
        })
    })?;
    let total_len = table_len.checked_add(data_len).ok_or_else(|| {
        SnapshotError::new(
            SnapshotErrorCode::LimitExceeded,
            0,
            "vector length overflow",
        )
    })?;
    ensure_limit(
        total_len,
        limits.max_total_bytes,
        "vector byte limit exceeded",
    )?;
    let mut payload = Vec::with_capacity(total_len);
    let mut offset = 0u64;
    push_u64(&mut payload, offset);
    for value in values.clone() {
        offset = offset.checked_add(value.len() as u64).ok_or_else(|| {
            SnapshotError::new(
                SnapshotErrorCode::LimitExceeded,
                0,
                "vector offset overflow",
            )
        })?;
        push_u64(&mut payload, offset);
    }
    for value in values {
        payload.extend_from_slice(value);
    }
    Ok(payload)
}

fn encode_record(
    record_type: u16,
    fields: Vec<EncodedField>,
    limits: SnapshotLimits,
    budget: &mut EncodeBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    ensure_limit(
        depth,
        limits.max_record_depth,
        "encoder record depth limit exceeded",
    )?;
    budget.records = budget.records.checked_add(1).ok_or_else(|| {
        model_error(
            SnapshotErrorCode::LimitExceeded,
            "encoder record count overflow",
        )
    })?;
    ensure_limit(
        budget.records,
        limits.max_records,
        "encoder record count limit exceeded",
    )?;
    ensure_limit(
        fields.len(),
        limits.max_fields_per_record,
        "record field limit exceeded",
    )?;
    let mut previous = 0u16;
    let mut total_len = RECORD_HEADER_LEN;
    for field in &fields {
        if field.id == 0 || field.id <= previous {
            return Err(SnapshotError::new(
                SnapshotErrorCode::InvalidField,
                0,
                "encoder fields are not in canonical order",
            ));
        }
        previous = field.id;
        total_len = total_len
            .checked_add(FIELD_HEADER_LEN)
            .and_then(|value| value.checked_add(field.payload.len()))
            .ok_or_else(|| {
                SnapshotError::new(
                    SnapshotErrorCode::LimitExceeded,
                    0,
                    "record length overflow",
                )
            })?;
    }
    ensure_limit(
        total_len,
        limits.max_total_bytes,
        "record byte limit exceeded",
    )?;
    let mut bytes = Vec::with_capacity(total_len);
    push_u16(&mut bytes, record_type);
    push_u16(&mut bytes, 0);
    push_u32(&mut bytes, fields.len() as u32);
    push_u64(&mut bytes, total_len as u64);
    for field in fields {
        push_u16(&mut bytes, field.id);
        bytes.push(field.wire as u8);
        bytes.push(0);
        push_u32(&mut bytes, field.count);
        push_u64(&mut bytes, field.payload.len() as u64);
        bytes.extend_from_slice(&field.payload);
    }
    Ok(bytes)
}

fn validate_document(
    document: &SnapshotDocument,
    limits: SnapshotLimits,
) -> Result<(), SnapshotError> {
    match document {
        SnapshotDocument::Command(snapshot) => validate_command(snapshot, limits),
        SnapshotDocument::Context(snapshot) => {
            if snapshot.context_id == 0 || snapshot.command_id == Some(0) {
                return Err(model_error(
                    SnapshotErrorCode::InvalidIdentity,
                    "context identifiers must be nonzero",
                ));
            }
            validate_string(&snapshot.command_path, limits)?;
            ensure_limit(
                snapshot.parameters.len(),
                limits.max_vector_elements,
                "context parameter limit exceeded",
            )?;
            ensure_limit(
                snapshot.remaining_args.len(),
                limits.max_vector_elements,
                "remaining argument limit exceeded",
            )?;
            let mut names = HashSet::with_capacity(snapshot.parameters.len());
            let mut budget = ValueBudget::default();
            for parameter in &snapshot.parameters {
                validate_string(&parameter.name, limits)?;
                if !names.insert(parameter.name.as_str()) {
                    return Err(model_error(
                        SnapshotErrorCode::InvalidValue,
                        "duplicate context parameter name",
                    ));
                }
                validate_value(&parameter.value, limits, &mut budget, 1)?;
            }
            for argument in &snapshot.remaining_args {
                validate_string(argument, limits)?;
            }
            Ok(())
        }
        SnapshotDocument::Error(snapshot) => validate_error_snapshot(snapshot, limits, 1, true),
        SnapshotDocument::HelpBundle(bundle) => validate_help_bundle(bundle, limits),
        SnapshotDocument::ErrorBundle(bundle) => validate_error_bundle(bundle, limits),
    }
}

fn validate_error_snapshot(
    snapshot: &ErrorSnapshot,
    limits: SnapshotLimits,
    depth: usize,
    allow_suppressed: bool,
) -> Result<(), SnapshotError> {
    ensure_limit(
        depth,
        limits.max_record_depth,
        "error record depth limit exceeded",
    )?;
    let expected_family = match snapshot.kind {
        1000..=1005 => 1,
        1100..=1106 => 2,
        1200..=1201 => 3,
        1300..=1307 => 4,
        1400..=1403 => 5,
        1500..=1504 => 6,
        _ => 0,
    };
    if expected_family == 0 || snapshot.family != expected_family {
        return Err(model_error(
            SnapshotErrorCode::InvalidValue,
            "error kind/family combination is invalid",
        ));
    }
    for text in [
        Some(snapshot.display_text.as_str()),
        snapshot.command_path.as_deref(),
        snapshot.semantic_message.as_deref(),
        snapshot.parameter_name.as_deref(),
        snapshot.option_name.as_deref(),
        snapshot.path.as_deref(),
        snapshot.limit_name.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        validate_string(text, limits)?;
    }
    ensure_limit(
        snapshot.parameter_hints.len(),
        limits.max_vector_elements,
        "error parameter-hint limit exceeded",
    )?;
    ensure_limit(
        snapshot.suggestions.len(),
        limits.max_vector_elements,
        "error suggestion limit exceeded",
    )?;
    ensure_limit(
        snapshot.suggestion_command_spans.len(),
        limits.max_vector_elements,
        "error suggestion-command span limit exceeded",
    )?;
    ensure_limit(
        snapshot.secondary.len(),
        limits.max_vector_elements,
        "secondary-error limit exceeded",
    )?;
    for text in snapshot.parameter_hints.iter().chain(&snapshot.suggestions) {
        validate_string(text, limits)?;
    }
    let mut previous: Option<(u32, u32)> = None;
    for span in &snapshot.suggestion_command_spans {
        let suggestion = snapshot
            .suggestions
            .get(span.suggestion_index as usize)
            .ok_or_else(|| {
                model_error(
                    SnapshotErrorCode::InvalidValue,
                    "suggestion-command span references a missing suggestion",
                )
            })?;
        let start = span.byte_start as usize;
        let end = span.byte_end as usize;
        if start >= end
            || end > suggestion.len()
            || !suggestion.is_char_boundary(start)
            || !suggestion.is_char_boundary(end)
            || previous.is_some_and(|(index, previous_end)| {
                span.suggestion_index < index
                    || (span.suggestion_index == index && span.byte_start < previous_end)
            })
        {
            return Err(model_error(
                SnapshotErrorCode::InvalidValue,
                "suggestion-command spans must be ordered nonoverlapping UTF-8 ranges",
            ));
        }
        previous = Some((span.suggestion_index, span.byte_end));
    }
    if snapshot
        .parameter_kind
        .is_some_and(|kind| !matches!(kind, 1..=3))
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidValue,
            "unknown error parameter kind",
        ));
    }
    if snapshot.parameter_id == Some(0)
        || (snapshot.parameter_id.is_some() && snapshot.graph_fingerprint.is_none())
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidIdentity,
            "graph-local error IDs require a nonzero ID and graph fingerprint",
        ));
    }
    if snapshot
        .callback_family
        .is_some_and(|family| !matches!(family, 1..=13))
        || snapshot
            .cancellation_stage
            .is_some_and(|stage| !matches!(stage, 1..=10))
        || snapshot
            .limit_kind
            .is_some_and(|kind| !matches!(kind, 1..=16))
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidValue,
            "unknown error callback, cancellation, or limit code",
        ));
    }
    let has_limit = snapshot.limit_kind.is_some()
        || snapshot.limit_actual.is_some()
        || snapshot.limit_maximum.is_some()
        || snapshot.limit_name.is_some();
    if has_limit
        && (snapshot.limit_kind.is_none()
            || snapshot.limit_actual.is_none()
            || snapshot.limit_maximum.is_none()
            || snapshot.limit_name.is_none()
            || snapshot.limit_maximum == Some(0))
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidValue,
            "limit errors require a complete nonzero limit descriptor",
        ));
    }
    if (snapshot.kind == 1201) != snapshot.cancellation_stage.is_some()
        || (snapshot.kind == 1403) != snapshot.callback_family.is_some()
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidValue,
            "error kind-specific metadata is missing or forbidden",
        ));
    }
    if !allow_suppressed && snapshot.suppressed_outcome.is_some() {
        return Err(model_error(
            SnapshotErrorCode::InvalidValue,
            "secondary error cannot suppress an invocation outcome",
        ));
    }
    if let Some(ErrorSuppressedOutcome::ExplicitExit(code)) = snapshot.suppressed_outcome {
        if !(0..=255).contains(&code) {
            return Err(model_error(
                SnapshotErrorCode::InvalidValue,
                "suppressed explicit-exit code is outside 0..=255",
            ));
        }
    }
    for secondary in &snapshot.secondary {
        validate_error_snapshot(secondary, limits, depth + 1, false)?;
    }
    Ok(())
}

fn validate_render_context(
    value: &RenderContextView,
    limits: SnapshotLimits,
) -> Result<(), SnapshotError> {
    if value.active_context_id == 0 || value.terminal_width == 0 || value.terminal_height == 0 {
        return Err(model_error(
            SnapshotErrorCode::InvalidIdentity,
            "render context IDs and dimensions must be nonzero",
        ));
    }
    if value.terminal_capability_bits & !0x3f != 0
        || !matches!(value.color_policy, 1..=4)
        || !matches!(value.show_default_policy, 0..=2)
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidValue,
            "render context contains unsupported capabilities or policies",
        ));
    }
    validate_string(&value.command_path, limits)?;
    for name in &value.help_option_names {
        validate_string(name, limits)?;
    }
    let mut source_ids = HashSet::new();
    for source in &value.parameter_sources {
        validate_string(&source.parameter_name, limits)?;
        if source.parameter_id == Some(0)
            || !matches!(source.source, 1..=5)
            || source.parameter_id.is_some_and(|id| !source_ids.insert(id))
        {
            return Err(model_error(
                SnapshotErrorCode::InvalidValue,
                "render parameter source identity/tag is invalid",
            ));
        }
    }
    Ok(())
}

fn validate_graph_index(value: &RenderGraphIndex) -> Result<(), SnapshotError> {
    if value.nodes.is_empty() || value.graph_feature_bits & !1 != 0 {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "render graph index is empty or has unknown features",
        ));
    }
    if value.nodes.windows(2).any(|pair| pair[0].id >= pair[1].id)
        || value
            .parameters
            .windows(2)
            .any(|pair| pair[0].id >= pair[1].id)
        || value
            .registrations
            .windows(2)
            .any(|pair| pair[0].id >= pair[1].id)
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidIdentity,
            "render graph identities must be strictly ascending",
        ));
    }
    let nodes: HashMap<u64, CommandKind> = value.nodes.iter().map(|v| (v.id, v.kind)).collect();
    if nodes.len() != value.nodes.len()
        || value.nodes.iter().any(|v| v.id == 0)
        || value.maximum_node_id != value.nodes.last().map_or(0, |v| v.id)
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidIdentity,
            "render node identities are not unique canonical IDs",
        ));
    }
    let parameters: HashSet<u64> = value.parameters.iter().map(|v| v.id).collect();
    if parameters.len() != value.parameters.len()
        || value
            .parameters
            .iter()
            .any(|v| v.id == 0 || !nodes.contains_key(&v.owner_node_id))
        || value.maximum_parameter_id != value.parameters.last().map_or(0, |v| v.id)
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "render parameter identity is duplicate or dangling",
        ));
    }
    let registrations: HashSet<u64> = value.registrations.iter().map(|v| v.id).collect();
    if registrations.len() != value.registrations.len()
        || value.registrations.iter().any(|v| {
            v.id == 0
                || !nodes.contains_key(&v.parent_node_id)
                || !nodes.contains_key(&v.target_node_id)
        })
        || value.maximum_registration_id != value.registrations.last().map_or(0, |v| v.id)
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "render registration identity is duplicate or dangling",
        ));
    }
    let mut indegree: HashMap<u64, usize> = nodes.keys().map(|id| (*id, 0)).collect();
    let mut adjacency: HashMap<u64, Vec<u64>> = HashMap::new();
    for edge in &value.registrations {
        if nodes[&edge.parent_node_id] == CommandKind::Command {
            return Err(model_error(
                SnapshotErrorCode::InvalidGraph,
                "leaf command owns a render registration",
            ));
        }
        *indegree
            .get_mut(&edge.target_node_id)
            .expect("registration target validated") += 1;
        adjacency
            .entry(edge.parent_node_id)
            .or_default()
            .push(edge.target_node_id);
    }
    let roots = indegree
        .iter()
        .filter_map(|(id, degree)| (*degree == 0).then_some(*id))
        .collect::<Vec<_>>();
    if roots.len() != 1 {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "render graph requires exactly one root",
        ));
    }
    let mut stack = vec![roots[0]];
    let mut reachable = HashSet::new();
    while let Some(node) = stack.pop() {
        if reachable.insert(node) {
            if let Some(children) = adjacency.get(&node) {
                stack.extend(children.iter().copied());
            }
        }
    }
    if reachable.len() != nodes.len() {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "render graph contains a cycle or unreachable node",
        ));
    }
    fn visit_acyclic(
        node: u64,
        adjacency: &HashMap<u64, Vec<u64>>,
        visiting: &mut HashSet<u64>,
        visited: &mut HashSet<u64>,
    ) -> bool {
        if visited.contains(&node) {
            return true;
        }
        if !visiting.insert(node) {
            return false;
        }
        if adjacency.get(&node).is_some_and(|children| {
            children
                .iter()
                .any(|child| !visit_acyclic(*child, adjacency, visiting, visited))
        }) {
            return false;
        }
        visiting.remove(&node);
        visited.insert(node);
        true
    }
    if !visit_acyclic(
        roots[0],
        &adjacency,
        &mut HashSet::new(),
        &mut HashSet::new(),
    ) {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "render graph contains a cycle",
        ));
    }
    Ok(())
}

fn validate_render_command(
    value: &RenderCommandView,
    limits: SnapshotLimits,
) -> Result<(), SnapshotError> {
    if value.target_node_id == 0 || value.graph_feature_bits & !1 != 0 {
        return Err(model_error(
            SnapshotErrorCode::InvalidIdentity,
            "render command target is invalid",
        ));
    }
    validate_string(&value.command_path, limits)?;
    validate_string(&value.usage, limits)?;
    if let Some(v) = &value.canonical_name {
        validate_string(v, limits)?;
    }
    if let Some(v) = &value.help {
        validate_string(v, limits)?;
    }
    for text in [
        value.epilog.as_deref(),
        value.short_help.as_deref(),
        value.deprecated_reason.as_deref(),
    ]
    .into_iter()
    .flatten()
    {
        validate_string(text, limits)?;
    }
    for (index, parameter) in value.effective_parameters.iter().enumerate() {
        if parameter.id == 0 || parameter.display_index as usize != index {
            return Err(model_error(
                SnapshotErrorCode::InvalidIdentity,
                "render parameter order/identity is invalid",
            ));
        }
        validate_string(&parameter.name, limits)?;
        validate_string(&parameter.display_label, limits)?;
        validate_string(&parameter.display_help, limits)?;
        for spelling in parameter
            .long_spellings
            .iter()
            .chain(&parameter.short_spellings)
        {
            validate_string(&spelling.spelling, limits)?;
        }
        let mut spelling_set = HashSet::new();
        for spelling in &parameter.long_spellings {
            let suffix = spelling.spelling.strip_prefix("--");
            if suffix.map_or(true, |suffix| suffix.is_empty() || suffix.starts_with('-'))
                || !spelling_set.insert(spelling.spelling.as_str())
            {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "invalid or duplicate long option spelling",
                ));
            }
        }
        for spelling in &parameter.short_spellings {
            let suffix = spelling.spelling.strip_prefix('-');
            if suffix.map_or(true, |suffix| suffix.len() != 1 || suffix.starts_with('-'))
                || !spelling_set.insert(spelling.spelling.as_str())
            {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "invalid or duplicate short option spelling",
                ));
            }
        }
        match parameter.kind {
            ParameterKind::Argument => {
                if !parameter.long_spellings.is_empty()
                    || !parameter.short_spellings.is_empty()
                    || parameter.is_flag.is_some()
                    || parameter.is_bool_flag.is_some()
                    || parameter.count_mode.is_some()
                    || parameter.confirmation_prompt.is_some()
                    || parameter.hide_input.is_some()
                    || parameter.has_exact_secondary_branch_value.is_some()
                {
                    return Err(model_error(
                        SnapshotErrorCode::InvalidValue,
                        "argument contains option-only renderer fields",
                    ));
                }
            }
            ParameterKind::Option => {
                if parameter.is_flag.is_none()
                    || parameter.is_bool_flag.is_none()
                    || parameter.count_mode.is_none()
                    || parameter.confirmation_prompt.is_none()
                    || parameter.hide_input.is_none()
                    || parameter.has_exact_secondary_branch_value.is_none()
                {
                    return Err(model_error(
                        SnapshotErrorCode::InvalidValue,
                        "option lacks required renderer fields",
                    ));
                }
                let secondary = parameter.has_exact_secondary_branch_value == Some(true);
                if parameter.synthetic_help_option
                    && parameter
                        .long_spellings
                        .iter()
                        .chain(&parameter.short_spellings)
                        .any(|spelling| spelling.branch == SpellingBranch::Secondary)
                {
                    return Err(model_error(
                        SnapshotErrorCode::InvalidValue,
                        "synthetic help option cannot have a secondary spelling",
                    ));
                }
                let mut has_primary = false;
                for spelling in parameter
                    .long_spellings
                    .iter()
                    .chain(&parameter.short_spellings)
                {
                    match spelling.branch {
                        SpellingBranch::Primary => has_primary = true,
                        SpellingBranch::Secondary
                            if parameter.is_bool_flag == Some(true)
                                && parameter.is_flag == Some(true)
                                && parameter.count_mode == Some(false)
                                && secondary => {}
                        SpellingBranch::Secondary => {
                            return Err(model_error(
                                SnapshotErrorCode::InvalidValue,
                                "secondary spelling lacks exact boolean branch",
                            ))
                        }
                    }
                }
                if !has_primary {
                    return Err(model_error(
                        SnapshotErrorCode::InvalidValue,
                        "option requires a primary spelling",
                    ));
                }
            }
        }
        match parameter.default_disposition {
            DefaultDisplayDisposition::None if parameter.default_display_text.is_some() => {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "NONE default disposition carries text",
                ))
            }
            DefaultDisplayDisposition::Visible | DefaultDisplayDisposition::Redacted
                if parameter.default_display_text.is_none() =>
            {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "displayed default lacks text",
                ))
            }
            _ => {}
        }
        if parameter.kind == ParameterKind::Argument
            && (!parameter.long_spellings.is_empty() || !parameter.short_spellings.is_empty())
        {
            return Err(model_error(
                SnapshotErrorCode::InvalidValue,
                "argument has option spellings",
            ));
        }
        if let Some(range) = &parameter.range_display {
            if parameter.count_mode == Some(true) {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "count option cannot carry a range display",
                ));
            }
            validate_range_display(range, limits)?;
        }
    }
    for (index, registration) in value.effective_registrations.iter().enumerate() {
        if registration.id == 0
            || registration.target_node_id == 0
            || registration.display_index as usize != index
        {
            return Err(model_error(
                SnapshotErrorCode::InvalidIdentity,
                "render registration order/identity is invalid",
            ));
        }
        for text in [
            registration.registered_name.as_str(),
            registration.canonical_name.as_str(),
            registration.short_help.as_str(),
        ] {
            validate_string(text, limits)?;
        }
        if let Some(reason) = &registration.deprecated_reason {
            validate_string(reason, limits)?;
        }
        let mut aliases = HashSet::new();
        for alias in &registration.aliases {
            validate_string(alias, limits)?;
            if alias == &registration.registered_name || !aliases.insert(alias.as_str()) {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "render registration aliases are not canonical unique aliases",
                ));
            }
        }
        if registration
            .aliases
            .windows(2)
            .any(|pair| pair[0] >= pair[1])
        {
            return Err(model_error(
                SnapshotErrorCode::InvalidValue,
                "render registration aliases must be sorted",
            ));
        }
    }
    Ok(())
}

fn canonical_float_text(value: f64) -> String {
    if value == 0.0 {
        if value.is_sign_negative() {
            "-0.0".to_owned()
        } else {
            "0.0".to_owned()
        }
    } else {
        let mut text = value.to_string().replace("e+", "e");
        if !text.contains('.') && !text.contains('e') {
            text.push_str(".0");
        }
        text
    }
}

pub(crate) fn canonical_float_text_for_projection(value: f64) -> String {
    canonical_float_text(value)
}

fn validate_range_display(
    range: &RangeDisplay,
    limits: SnapshotLimits,
) -> Result<(), SnapshotError> {
    if !matches!(range.numeric_kind, 1..=2)
        || !matches!(range.minimum_bound_kind, 1..=3)
        || !matches!(range.maximum_bound_kind, 1..=3)
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidValue,
            "unknown range display enum",
        ));
    }
    let endpoints = [
        (range.minimum_bound_kind, range.minimum_text.as_deref()),
        (range.maximum_bound_kind, range.maximum_text.as_deref()),
    ];
    for (kind, text) in endpoints {
        if (kind == 1) != text.is_none() {
            return Err(model_error(
                SnapshotErrorCode::InvalidValue,
                "range bound kind/text presence mismatch",
            ));
        }
        if let Some(text) = text {
            validate_string(text, limits)?;
            if text.len() > 32 || !text.is_ascii() {
                return Err(model_error(
                    SnapshotErrorCode::LimitExceeded,
                    "range endpoint exceeds its canonical bound",
                ));
            }
        }
    }
    validate_string(&range.canonical_fragment, limits)?;
    if range.canonical_fragment.is_empty()
        || range.canonical_fragment.len() > 96
        || !range.canonical_fragment.is_ascii()
    {
        return Err(model_error(
            SnapshotErrorCode::LimitExceeded,
            "range fragment exceeds its canonical bound",
        ));
    }

    if range.numeric_kind == 1 {
        let parse_integer = |text: &str| -> Result<i64, SnapshotError> {
            let value = text.parse::<i64>().map_err(|_| {
                model_error(
                    SnapshotErrorCode::InvalidValue,
                    "invalid integer range endpoint",
                )
            })?;
            if value.to_string() != text {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "non-canonical integer range endpoint",
                ));
            }
            Ok(value)
        };
        let minimum = range
            .minimum_text
            .as_deref()
            .map(parse_integer)
            .transpose()?;
        let maximum = range
            .maximum_text
            .as_deref()
            .map(parse_integer)
            .transpose()?;
        if minimum
            .zip(maximum)
            .is_some_and(|(minimum, maximum)| minimum > maximum)
        {
            return Err(model_error(
                SnapshotErrorCode::InvalidValue,
                "descending range display",
            ));
        }
    } else {
        let parse_float = |text: &str| -> Result<f64, SnapshotError> {
            let value = text.parse::<f64>().map_err(|_| {
                model_error(
                    SnapshotErrorCode::InvalidValue,
                    "invalid float range endpoint",
                )
            })?;
            if !value.is_finite() || canonical_float_text(value) != text {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "non-canonical float range endpoint",
                ));
            }
            Ok(value)
        };
        let minimum = range.minimum_text.as_deref().map(parse_float).transpose()?;
        let maximum = range.maximum_text.as_deref().map(parse_float).transpose()?;
        if minimum
            .zip(maximum)
            .is_some_and(|(minimum, maximum)| minimum > maximum)
        {
            return Err(model_error(
                SnapshotErrorCode::InvalidValue,
                "descending range display",
            ));
        }
    }
    let expected = match (
        range.minimum_bound_kind,
        range.minimum_text.as_deref(),
        range.maximum_bound_kind,
        range.maximum_text.as_deref(),
    ) {
        (1, None, 1, None) => {
            if range.numeric_kind == 1 {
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
        _ => unreachable!("bound presence was validated"),
    };
    if range.canonical_fragment != expected {
        return Err(model_error(
            SnapshotErrorCode::InvalidValue,
            "range fragment is not canonical",
        ));
    }
    Ok(())
}

fn validate_help_bundle(value: &HelpBundle, limits: SnapshotLimits) -> Result<(), SnapshotError> {
    validate_render_context(&value.context, limits)?;
    validate_render_command(&value.command, limits)?;
    validate_graph_index(&value.graph_index)?;
    if value.render_request_id == 0
        || value.target_node_id != value.command.target_node_id
        || value.target_registration_id != value.command.target_registration_id
        || value.command.graph_feature_bits != value.graph_index.graph_feature_bits
        || !value
            .graph_index
            .nodes
            .iter()
            .any(|node| node.id == value.target_node_id && node.kind == value.command.kind)
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidProjection,
            "help bundle target/index metadata disagree",
        ));
    }
    let expected = match value.command.kind {
        CommandKind::Command => RenderOperationRole::CommandHelp,
        CommandKind::Group => RenderOperationRole::GroupHelp,
        CommandKind::Collection => RenderOperationRole::CollectionHelp,
    };
    if value.operation_role != expected {
        return Err(model_error(
            SnapshotErrorCode::InvalidProjection,
            "help bundle operation role disagrees with view kind",
        ));
    }
    if value.graph_fingerprint == [0; 32] {
        return Err(model_error(
            SnapshotErrorCode::InvalidIdentity,
            "graph fingerprint cannot be zero",
        ));
    }
    for parameter in &value.command.effective_parameters {
        if !value.graph_index.parameters.iter().any(|identity| {
            identity.id == parameter.id
                && identity.kind == parameter.kind
                && identity.owner_node_id == value.target_node_id
        }) {
            return Err(model_error(
                SnapshotErrorCode::InvalidGraph,
                "render parameter is absent or wrong-kind in graph index",
            ));
        }
    }
    for registration in &value.command.effective_registrations {
        if !value.graph_index.registrations.iter().any(|identity| {
            identity.id == registration.id
                && identity.parent_node_id == value.target_node_id
                && identity.target_node_id == registration.target_node_id
        }) {
            return Err(model_error(
                SnapshotErrorCode::InvalidGraph,
                "render registration is absent or wrong-kind in graph index",
            ));
        }
    }
    for source in &value.context.parameter_sources {
        if let Some(id) = source.parameter_id {
            if !value
                .graph_index
                .parameters
                .iter()
                .any(|item| item.id == id)
            {
                return Err(model_error(
                    SnapshotErrorCode::InvalidGraph,
                    "render parameter source is absent from graph index",
                ));
            }
        }
    }
    Ok(())
}

fn validate_error_bundle(value: &ErrorBundle, limits: SnapshotLimits) -> Result<(), SnapshotError> {
    validate_render_context(&value.context, limits)?;
    validate_error_snapshot(&value.error, limits, 2, true)?;
    if value.render_request_id == 0
        || value.operation_role != RenderOperationRole::StructuredError
        || value.graph_fingerprint == [0; 32]
    {
        return Err(model_error(
            SnapshotErrorCode::InvalidProjection,
            "error bundle request, role, or fingerprint is invalid",
        ));
    }
    if let Some(command) = &value.command {
        validate_render_command(command, limits)?;
        if value.target_node_id != Some(command.target_node_id)
            || value.target_registration_id != command.target_registration_id
        {
            return Err(model_error(
                SnapshotErrorCode::InvalidProjection,
                "error bundle command selector disagrees with view",
            ));
        }
    }
    fn is_redacted(error: &ErrorSnapshot) -> bool {
        error.display_text == "Error"
            && error.semantic_message.is_none()
            && error.parameter_hints.is_empty()
            && error.option_name.is_none()
            && error.suggestions.is_empty()
            && error.path.is_none()
            && error.secondary.iter().all(is_redacted)
    }
    if !is_redacted(&value.error) {
        return Err(model_error(
            SnapshotErrorCode::InvalidProjection,
            "error bundle contains unredacted renderer text",
        ));
    }
    Ok(())
}

fn validate_command(
    snapshot: &CommandSnapshot,
    limits: SnapshotLimits,
) -> Result<(), SnapshotError> {
    if snapshot.root_id == 0 || snapshot.nodes.is_empty() {
        return Err(model_error(
            SnapshotErrorCode::InvalidIdentity,
            "command graph requires a nonzero root and at least one node",
        ));
    }
    ensure_limit(
        snapshot.nodes.len(),
        limits.max_vector_elements,
        "command node limit exceeded",
    )?;
    ensure_limit(
        snapshot.parameters.len(),
        limits.max_vector_elements,
        "command parameter limit exceeded",
    )?;
    ensure_limit(
        snapshot.registrations.len(),
        limits.max_vector_elements,
        "registration limit exceeded",
    )?;
    let mut nodes = HashMap::with_capacity(snapshot.nodes.len());
    let mut previous = 0;
    for node in &snapshot.nodes {
        if node.id == 0 || node.id <= previous {
            return Err(model_error(
                SnapshotErrorCode::InvalidIdentity,
                "command nodes must have strictly ascending nonzero IDs",
            ));
        }
        previous = node.id;
        if let Some(name) = &node.name {
            validate_string(name, limits)?;
        }
        if let Some(help) = &node.help {
            validate_string(help, limits)?;
        }
        for text in [
            node.epilog.as_deref(),
            node.short_help.as_deref(),
            node.deprecated_reason.as_deref(),
            node.subcommand_metavar.as_deref(),
        ]
        .into_iter()
        .flatten()
        {
            validate_string(text, limits)?;
        }
        validate_string(&node.options_metavar, limits)?;
        let group_fields = [
            node.chain.is_some(),
            node.invoke_without_command.is_some(),
            node.subcommand_required.is_some(),
            node.subcommand_metavar.is_some(),
            node.has_result_callback.is_some(),
        ];
        match node.kind {
            CommandKind::Command
                if group_fields.into_iter().any(|present| present)
                    || node.collection_source_count.is_some() =>
            {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "leaf command contains group-only configuration",
                ));
            }
            CommandKind::Group
                if group_fields.into_iter().any(|present| !present)
                    || node.collection_source_count.is_some() =>
            {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "group snapshot configuration is incomplete",
                ));
            }
            CommandKind::Collection
                if group_fields.into_iter().any(|present| !present)
                    || node.collection_source_count.is_none() =>
            {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "collection snapshot configuration is incomplete",
                ));
            }
            _ => {}
        }
        nodes.insert(node.id, node.kind);
    }
    if !nodes.contains_key(&snapshot.root_id) {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "root command node is absent",
        ));
    }

    let mut previous_parameter = 0;
    let mut parameter_spellings = HashSet::new();
    let mut next_declaration_index: HashMap<u64, u32> = HashMap::new();
    for parameter in &snapshot.parameters {
        if parameter.id == 0 || parameter.id <= previous_parameter {
            return Err(model_error(
                SnapshotErrorCode::InvalidIdentity,
                "parameters must have strictly ascending nonzero IDs",
            ));
        }
        previous_parameter = parameter.id;
        if !nodes.contains_key(&parameter.command_id) {
            return Err(model_error(
                SnapshotErrorCode::InvalidGraph,
                "parameter owner command is absent",
            ));
        }
        let expected_index = next_declaration_index
            .entry(parameter.command_id)
            .or_default();
        if parameter.declaration_index != *expected_index {
            return Err(model_error(
                SnapshotErrorCode::InvalidGraph,
                "parameter declaration indices must be contiguous per command",
            ));
        }
        *expected_index = expected_index.checked_add(1).ok_or_else(|| {
            model_error(
                SnapshotErrorCode::LimitExceeded,
                "parameter declaration index overflow",
            )
        })?;
        validate_string(&parameter.name, limits)?;
        ensure_limit(
            parameter.spellings.len(),
            limits.max_vector_elements,
            "parameter spelling limit exceeded",
        )?;
        match parameter.kind {
            ParameterKind::Option if parameter.spellings.is_empty() => {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "option parameter requires at least one spelling",
                ));
            }
            ParameterKind::Option => {
                for spelling in &parameter.spellings {
                    validate_string(spelling, limits)?;
                    if !spelling.starts_with('-') {
                        return Err(model_error(
                            SnapshotErrorCode::InvalidValue,
                            "option spelling must begin with a dash",
                        ));
                    }
                    if !parameter_spellings.insert((parameter.command_id, spelling.as_str())) {
                        return Err(model_error(
                            SnapshotErrorCode::InvalidGraph,
                            "duplicate option spelling under one command",
                        ));
                    }
                }
            }
            ParameterKind::Argument if !parameter.spellings.is_empty() => {
                return Err(model_error(
                    SnapshotErrorCode::InvalidValue,
                    "argument parameter cannot have option spellings",
                ));
            }
            ParameterKind::Argument => {}
        }
        if let Some(help) = &parameter.help {
            validate_string(help, limits)?;
        }
        validate_string(&parameter.metavar, limits)?;
        validate_string(&parameter.type_label, limits)?;
    }

    let mut adjacency: HashMap<u64, Vec<u64>> = HashMap::new();
    let mut indegree: HashMap<u64, usize> = nodes.keys().map(|id| (*id, 0)).collect();
    let mut names = HashSet::with_capacity(snapshot.registrations.len());
    previous = 0;
    for registration in &snapshot.registrations {
        if registration.id == 0 || registration.id <= previous {
            return Err(model_error(
                SnapshotErrorCode::InvalidIdentity,
                "registrations must have strictly ascending nonzero IDs",
            ));
        }
        previous = registration.id;
        validate_string(&registration.name, limits)?;
        let parent_kind = nodes.get(&registration.parent_id).ok_or_else(|| {
            model_error(
                SnapshotErrorCode::InvalidGraph,
                "registration parent is absent",
            )
        })?;
        if *parent_kind == CommandKind::Command {
            return Err(model_error(
                SnapshotErrorCode::InvalidGraph,
                "leaf command cannot own a registration",
            ));
        }
        if !nodes.contains_key(&registration.target_id) {
            return Err(model_error(
                SnapshotErrorCode::InvalidGraph,
                "registration target is absent",
            ));
        }
        if !names.insert((registration.parent_id, registration.name.as_str())) {
            return Err(model_error(
                SnapshotErrorCode::InvalidGraph,
                "duplicate registration name under one parent",
            ));
        }
        adjacency
            .entry(registration.parent_id)
            .or_default()
            .push(registration.target_id);
        *indegree
            .get_mut(&registration.target_id)
            .expect("target checked") += 1;
    }
    if indegree.get(&snapshot.root_id).copied().unwrap_or(0) != 0 {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "root command cannot be a registration target",
        ));
    }

    let mut reachable = HashSet::new();
    let mut stack = vec![snapshot.root_id];
    while let Some(node) = stack.pop() {
        if reachable.insert(node) {
            if let Some(children) = adjacency.get(&node) {
                stack.extend(children.iter().copied());
            }
        }
    }
    if reachable.len() != nodes.len() {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "command graph contains an unreachable node",
        ));
    }

    let mut queue: VecDeque<u64> = indegree
        .iter()
        .filter_map(|(id, degree)| (*degree == 0).then_some(*id))
        .collect();
    let mut visited = 0usize;
    while let Some(node) = queue.pop_front() {
        visited += 1;
        if let Some(children) = adjacency.get(&node) {
            for child in children {
                let degree = indegree.get_mut(child).expect("target checked");
                *degree -= 1;
                if *degree == 0 {
                    queue.push_back(*child);
                }
            }
        }
    }
    if visited != nodes.len() {
        return Err(model_error(
            SnapshotErrorCode::InvalidGraph,
            "command graph contains a cycle",
        ));
    }
    Ok(())
}

fn validate_string(value: &str, limits: SnapshotLimits) -> Result<(), SnapshotError> {
    ensure_limit(
        value.len(),
        limits.max_string_bytes,
        "UTF-8 string byte limit exceeded",
    )
}

fn model_error(code: SnapshotErrorCode, detail: &'static str) -> SnapshotError {
    SnapshotError::new(code, 0, detail)
}

fn ensure_limit(actual: usize, maximum: usize, detail: &'static str) -> Result<(), SnapshotError> {
    if actual > maximum {
        Err(model_error(SnapshotErrorCode::LimitExceeded, detail))
    } else {
        Ok(())
    }
}

#[derive(Default)]
struct ValueBudget {
    nodes: usize,
}

fn validate_value(
    value: &ClickValue,
    limits: SnapshotLimits,
    budget: &mut ValueBudget,
    depth: usize,
) -> Result<(), SnapshotError> {
    ensure_limit(depth, limits.max_value_depth, "ClickValue depth exceeded")?;
    budget.nodes = budget.nodes.checked_add(1).ok_or_else(|| {
        model_error(
            SnapshotErrorCode::LimitExceeded,
            "ClickValue node count overflow",
        )
    })?;
    ensure_limit(
        budget.nodes,
        limits.max_value_nodes,
        "ClickValue node limit exceeded",
    )?;
    match value {
        ClickValue::String(value) => validate_string(value, limits),
        ClickValue::Bytes(value) => ensure_limit(
            value.len(),
            limits.max_string_bytes,
            "ClickValue byte length exceeded",
        ),
        ClickValue::List(values) | ClickValue::Tuple(values) => {
            ensure_limit(
                values.len(),
                limits.max_value_container_items,
                "ClickValue container item limit exceeded",
            )?;
            for value in values {
                validate_value(value, limits, budget, depth + 1)?;
            }
            Ok(())
        }
        ClickValue::Map(entries) => {
            ensure_limit(
                entries.len(),
                limits.max_value_container_items,
                "ClickValue map item limit exceeded",
            )?;
            let mut keys = HashSet::with_capacity(entries.len());
            for (key, value) in entries {
                validate_string(key, limits)?;
                if !keys.insert(key.as_str()) {
                    return Err(model_error(
                        SnapshotErrorCode::InvalidValue,
                        "duplicate ClickValue map key",
                    ));
                }
                validate_value(value, limits, budget, depth + 1)?;
            }
            Ok(())
        }
        _ => Ok(()),
    }
}

fn encode_value(
    value: &ClickValue,
    limits: SnapshotLimits,
    budget: &mut ValueBudget,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    validate_value(value, limits, budget, depth)?;
    let mut bytes = vec![value.tag() as u8];
    match value {
        ClickValue::Unset | ClickValue::Null => {}
        ClickValue::Bool(value) => bytes.push(u8::from(*value)),
        ClickValue::I64(value) => bytes.extend_from_slice(&value.to_le_bytes()),
        ClickValue::F64(value) => bytes.extend_from_slice(&value.bits().to_le_bytes()),
        ClickValue::String(value) => push_len_bytes(&mut bytes, value.as_bytes()),
        ClickValue::Bytes(value) => push_len_bytes(&mut bytes, value),
        ClickValue::DateTime(value) => {
            bytes.extend_from_slice(&value.unix_seconds().to_le_bytes());
            bytes.extend_from_slice(&value.nanosecond().to_le_bytes());
            bytes.extend_from_slice(&0u32.to_le_bytes());
        }
        ClickValue::Uuid(value) => bytes.extend_from_slice(value),
        ClickValue::List(values) | ClickValue::Tuple(values) => {
            push_u64(&mut bytes, values.len() as u64);
            for value in values {
                let nested = encode_value_unchecked(value, limits, depth + 1)?;
                push_len_bytes(&mut bytes, &nested);
            }
        }
        ClickValue::Map(entries) => {
            push_u64(&mut bytes, entries.len() as u64);
            for (key, value) in entries {
                push_len_bytes(&mut bytes, key.as_bytes());
                let nested = encode_value_unchecked(value, limits, depth + 1)?;
                push_len_bytes(&mut bytes, &nested);
            }
        }
    }
    ensure_limit(
        bytes.len(),
        limits.max_total_bytes,
        "ClickValue encoded byte limit exceeded",
    )?;
    Ok(bytes)
}

fn encode_value_unchecked(
    value: &ClickValue,
    limits: SnapshotLimits,
    depth: usize,
) -> Result<Vec<u8>, SnapshotError> {
    // The complete tree was validated and charged before emission. A local
    // budget avoids charging shared caller state twice during recursive write.
    let mut budget = ValueBudget::default();
    encode_value(value, limits, &mut budget, depth)
}

fn push_len_bytes(output: &mut Vec<u8>, value: &[u8]) {
    push_u64(output, value.len() as u64);
    output.extend_from_slice(value);
}

#[derive(Default)]
struct DecodeBudget {
    records: usize,
    value_nodes: usize,
}

#[derive(Clone, Copy)]
struct Field<'a> {
    id: u16,
    wire: u8,
    count: u32,
    payload: &'a [u8],
    payload_offset: usize,
}

fn decode_document(
    bytes: &[u8],
    limits: SnapshotLimits,
) -> Result<SnapshotDocument, SnapshotError> {
    ensure_limit(
        bytes.len(),
        limits.max_total_bytes,
        "artifact byte limit exceeded",
    )?;
    if bytes.len() < HEADER_LEN {
        return Err(at(
            SnapshotErrorCode::Truncated,
            bytes.len(),
            "truncated header",
        ));
    }
    if bytes[..8] != MAGIC {
        return Err(at(
            SnapshotErrorCode::InvalidMagic,
            0,
            "wrong snapshot magic",
        ));
    }
    if read_u16(bytes, 8)? as usize != HEADER_LEN {
        return Err(at(
            SnapshotErrorCode::LengthMismatch,
            8,
            "wrong header length",
        ));
    }
    if read_u16(bytes, 10)? != SCHEMA_MAJOR || read_u16(bytes, 12)? != SCHEMA_MINOR {
        return Err(at(
            SnapshotErrorCode::UnsupportedVersion,
            10,
            "unsupported snapshot schema version",
        ));
    }
    let kind = SnapshotKind::from_wire(read_u16(bytes, 14)?)
        .ok_or_else(|| at(SnapshotErrorCode::InvalidKind, 14, "unknown snapshot kind"))?;
    if read_u32(bytes, 16)? != 0 || read_u32(bytes, 20)? != 0 || read_u64(bytes, 40)? != 0 {
        return Err(at(
            SnapshotErrorCode::InvalidReserved,
            16,
            "nonzero feature or reserved header field",
        ));
    }
    let total_len = usize_from_u64(read_u64(bytes, 24)?, 24)?;
    let root_len = usize_from_u64(read_u64(bytes, 32)?, 32)?;
    if total_len != bytes.len() || root_len != bytes.len() - HEADER_LEN {
        return Err(at(
            SnapshotErrorCode::LengthMismatch,
            24,
            "header lengths do not match input",
        ));
    }
    let mut budget = DecodeBudget::default();
    let root = &bytes[HEADER_LEN..];
    match kind {
        SnapshotKind::Command => decode_command(root, HEADER_LEN, limits, &mut budget, 1),
        SnapshotKind::Context => decode_context(root, HEADER_LEN, limits, &mut budget),
        SnapshotKind::Error => decode_error(root, HEADER_LEN, limits, &mut budget),
        SnapshotKind::HelpBundle => decode_help_bundle(root, HEADER_LEN, limits, &mut budget),
        SnapshotKind::ErrorBundle => decode_error_bundle(root, HEADER_LEN, limits, &mut budget),
    }
}

fn decode_command(
    bytes: &[u8],
    base: usize,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<SnapshotDocument, SnapshotError> {
    let fields = parse_record(bytes, base, RECORD_COMMAND_TREE, limits, budget, depth)?;
    validate_fields(
        &fields,
        &[1, 2, 3, 4, 5, 6, 7, 8, 9],
        &[1, 2, 3, 4, 5, 6, 7, 8, 9],
        base,
    )?;
    let root_id = scalar_u64(field(&fields, 1)?, WireType::U64)?;
    let node_fields = vector_records(
        field(&fields, 2)?,
        RECORD_COMMAND_NODE,
        limits,
        budget,
        depth + 1,
    )?;
    let mut nodes = Vec::with_capacity(node_fields.len());
    for record in node_fields {
        validate_fields(
            &record,
            &[1, 2, 7, 8, 9, 10, 12, 13, 14, 15, 16, 17],
            &[
                1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23,
            ],
            base,
        )?;
        let kind_field = field(&record, 2)?;
        expect_wire(kind_field, WireType::EnumU16)?;
        let kind = CommandKind::from_wire(scalar_u16(kind_field)?).ok_or_else(|| {
            at(
                SnapshotErrorCode::InvalidValue,
                kind_field.payload_offset,
                "unknown command kind",
            )
        })?;
        nodes.push(CommandNodeSnapshot {
            id: scalar_u64(field(&record, 1)?, WireType::U64)?,
            kind,
            name: optional_field(&record, 3)
                .map(|value| utf8(value, limits).map(str::to_owned))
                .transpose()?,
            help: optional_field(&record, 4)
                .map(|value| utf8(value, limits).map(str::to_owned))
                .transpose()?,
            epilog: optional_field(&record, 5)
                .map(|value| utf8(value, limits).map(str::to_owned))
                .transpose()?,
            short_help: optional_field(&record, 6)
                .map(|value| utf8(value, limits).map(str::to_owned))
                .transpose()?,
            options_metavar: utf8(field(&record, 7)?, limits)?.to_owned(),
            add_help_option: scalar_bool(field(&record, 8)?)?,
            no_args_is_help: scalar_bool(field(&record, 9)?)?,
            hidden: scalar_bool(field(&record, 10)?)?,
            deprecated_reason: optional_field(&record, 11)
                .map(|value| utf8(value, limits).map(str::to_owned))
                .transpose()?,
            allow_extra_args: scalar_bool(field(&record, 12)?)?,
            allow_interspersed_args: scalar_bool(field(&record, 13)?)?,
            ignore_unknown_options: scalar_bool(field(&record, 14)?)?,
            has_command_callback: scalar_bool(field(&record, 17)?)?,
            chain: optional_field(&record, 18).map(scalar_bool).transpose()?,
            invoke_without_command: optional_field(&record, 19).map(scalar_bool).transpose()?,
            subcommand_required: optional_field(&record, 20).map(scalar_bool).transpose()?,
            subcommand_metavar: optional_field(&record, 21)
                .map(|value| utf8(value, limits).map(str::to_owned))
                .transpose()?,
            has_result_callback: optional_field(&record, 22).map(scalar_bool).transpose()?,
            collection_source_count: optional_field(&record, 23)
                .map(|value| scalar_u32(value, WireType::U32))
                .transpose()?,
        });
    }
    let parameter_fields = vector_records(
        field(&fields, 3)?,
        RECORD_PARAMETER,
        limits,
        budget,
        depth + 1,
    )?;
    let mut parameters = Vec::with_capacity(parameter_fields.len());
    for record in parameter_fields {
        validate_fields(
            &record,
            &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 14, 17, 19, 20, 37],
            &[
                1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 17, 19, 20, 21, 22, 23, 24, 27,
                37,
            ],
            base,
        )?;
        let kind_field = field(&record, 3)?;
        expect_wire(kind_field, WireType::EnumU16)?;
        let kind = ParameterKind::from_wire(scalar_u16(kind_field)?).ok_or_else(|| {
            at(
                SnapshotErrorCode::InvalidValue,
                kind_field.payload_offset,
                "unknown parameter kind",
            )
        })?;
        let descriptor = decode_nested(
            field(&record, 17)?,
            RECORD_TYPE_DESCRIPTOR,
            limits,
            budget,
            depth + 2,
        )?;
        validate_fields(&descriptor, &[1, 2, 5, 6], &[1, 2, 3, 5, 6], base)?;
        for id in [8, 9, 10, 11, 14, 19, 20, 37] {
            scalar_bool(field(&record, id)?)?;
        }
        if kind == ParameterKind::Option {
            for id in [23, 24, 27] {
                scalar_bool(field(&record, id)?)?;
            }
        }
        let spellings = if kind == ParameterKind::Option {
            let mut values = Vec::new();
            // ParameterSnapshot preserves Click's presentation order: short,
            // then long. The wire keeps the two vectors separate.
            for id in [22, 21] {
                for spelling in vector_records(
                    field(&record, id)?,
                    RECORD_OPTION_SPELLING,
                    limits,
                    budget,
                    depth + 2,
                )? {
                    validate_fields(&spelling, &[1, 2], &[1, 2], base)?;
                    values.push(utf8(field(&spelling, 1)?, limits)?.to_owned());
                }
            }
            values
        } else {
            Vec::new()
        };
        parameters.push(ParameterSnapshot {
            id: scalar_u64(field(&record, 1)?, WireType::U64)?,
            command_id: scalar_u64(field(&record, 2)?, WireType::U64)?,
            kind,
            declaration_index: scalar_u32(field(&record, 4)?, WireType::U32)?,
            name: utf8(field(&record, 5)?, limits)?.to_owned(),
            spellings,
            help: optional_field(&record, 13)
                .map(|value| utf8(value, limits).map(str::to_owned))
                .transpose()?,
            required: scalar_bool(field(&record, 11)?)?,
            metavar: optional_field(&record, 15)
                .map(|v| utf8(v, limits).map(str::to_owned))
                .transpose()?
                .unwrap_or_default(),
            type_label: utf8(field(&descriptor, 2)?, limits)?.to_owned(),
            hidden: scalar_bool(field(&record, 14)?)?,
        });
    }
    let registration_fields = vector_records(
        field(&fields, 4)?,
        RECORD_REGISTRATION,
        limits,
        budget,
        depth + 1,
    )?;
    let mut registrations = Vec::with_capacity(registration_fields.len());
    for record in registration_fields {
        validate_fields(&record, &[1, 2, 3, 4, 5, 6], &[1, 2, 3, 4, 5, 6], base)?;
        registrations.push(RegistrationSnapshot {
            id: scalar_u64(field(&record, 1)?, WireType::U64)?,
            parent_id: scalar_u64(field(&record, 2)?, WireType::U64)?,
            target_id: scalar_u64(field(&record, 3)?, WireType::U64)?,
            name: utf8(field(&record, 4)?, limits)?.to_owned(),
            display_index: scalar_u32(field(&record, 5)?, WireType::U32)?,
            is_canonical: scalar_bool(field(&record, 6)?)?,
        });
    }
    let document = SnapshotDocument::Command(CommandSnapshot {
        root_id,
        nodes,
        parameters,
        registrations,
    });
    if let SnapshotDocument::Command(command) = &document {
        if scalar_u64(field(&fields, 5)?, WireType::U64)?
            != if command
                .nodes
                .iter()
                .any(|n| n.kind == CommandKind::Collection)
            {
                1
            } else {
                0
            }
            || scalar_u64(field(&fields, 6)?, WireType::U64)?
                != command.nodes.last().map_or(0, |v| v.id)
            || scalar_u64(field(&fields, 7)?, WireType::U64)?
                != command.parameters.last().map_or(0, |v| v.id)
            || scalar_u64(field(&fields, 8)?, WireType::U64)?
                != command.registrations.last().map_or(0, |v| v.id)
            || fixed_bytes_32(field(&fields, 9)?)? != command.graph_fingerprint()
        {
            return Err(at(
                SnapshotErrorCode::InvalidGraph,
                base,
                "command graph metadata/fingerprint mismatch",
            ));
        }
    }
    validate_document(&document, limits)?;
    Ok(document)
}

fn decode_context(
    bytes: &[u8],
    base: usize,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
) -> Result<SnapshotDocument, SnapshotError> {
    let fields = parse_record(bytes, base, RECORD_CONTEXT_CHAIN, limits, budget, 1)?;
    validate_fields(&fields, &[1, 2], &[1, 2], base)?;
    let active_id = scalar_u64(field(&fields, 2)?, WireType::U64)?;
    let frames = vector_records(field(&fields, 1)?, RECORD_CONTEXT_FRAME, limits, budget, 2)?;
    if frames.len() != 1 {
        return Err(at(
            SnapshotErrorCode::InvalidRecord,
            field(&fields, 1)?.payload_offset,
            "first slice requires exactly one context frame",
        ));
    }
    let frame = &frames[0];
    validate_fields(frame, &[1, 6, 7, 8], &[1, 3, 6, 7, 8], base)?;
    let context_id = scalar_u64(field(frame, 1)?, WireType::U64)?;
    if context_id != active_id {
        return Err(at(
            SnapshotErrorCode::InvalidIdentity,
            field(&fields, 2)?.payload_offset,
            "active context does not match frame",
        ));
    }
    let value_records = vector_records(field(frame, 7)?, RECORD_NAMED_VALUE, limits, budget, 3)?;
    let mut parameters = Vec::with_capacity(value_records.len());
    for record in value_records {
        validate_fields(&record, &[1, 3], &[1, 3], base)?;
        let value_field = field(&record, 3)?;
        expect_scalar_wire(value_field, WireType::Value)?;
        parameters.push(NamedValueSnapshot {
            name: utf8(field(&record, 1)?, limits)?.to_owned(),
            value: decode_value(
                value_field.payload,
                value_field.payload_offset,
                limits,
                budget,
                1,
            )?,
        });
    }
    let document = SnapshotDocument::Context(ContextSnapshot {
        context_id,
        command_id: optional_field(frame, 3)
            .map(|field| scalar_u64(field, WireType::U64))
            .transpose()?,
        command_path: utf8(field(frame, 6)?, limits)?.to_owned(),
        parameters,
        remaining_args: vector_utf8(field(frame, 8)?, limits)?,
    });
    validate_document(&document, limits)?;
    Ok(document)
}

fn decode_error(
    bytes: &[u8],
    base: usize,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
) -> Result<SnapshotDocument, SnapshotError> {
    let fields = parse_record(bytes, base, RECORD_ERROR, limits, budget, 1)?;
    let error = decode_error_fields(&fields, base, limits, budget, 1)?;
    let document = SnapshotDocument::Error(error);
    validate_document(&document, limits)?;
    Ok(document)
}

fn decode_error_fields(
    fields: &[Field<'_>],
    base: usize,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<ErrorSnapshot, SnapshotError> {
    validate_fields(
        fields,
        &[1, 2, 3, 5, 8, 11, 18, 27, 31, 35],
        &[
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 16, 17, 18, 19, 20, 22, 27, 28, 29, 30,
            31, 32, 33, 35,
        ],
        base,
    )?;
    let family = field(fields, 2)?;
    expect_wire(family, WireType::EnumU16)?;
    if !matches!(scalar_u16(family)?, 1..=6) {
        return Err(at(
            SnapshotErrorCode::InvalidValue,
            family.payload_offset,
            "unknown error family",
        ));
    }
    let parameter_hints = vector_utf8(field(fields, 8)?, limits)?;
    let suggestions = vector_utf8(field(fields, 11)?, limits)?;
    let suggestion_command_spans = vector_records(
        field(fields, 35)?,
        RECORD_SUGGESTION_COMMAND_SPAN,
        limits,
        budget,
        depth + 1,
    )?
    .iter()
    .map(|span| {
        validate_fields(span, &[1, 2, 3], &[1, 2, 3], base)?;
        Ok(SuggestionCommandSpan {
            suggestion_index: scalar_u32(field(span, 1)?, WireType::U32)?,
            byte_start: scalar_u32(field(span, 2)?, WireType::U32)?,
            byte_end: scalar_u32(field(span, 3)?, WireType::U32)?,
        })
    })
    .collect::<Result<Vec<_>, SnapshotError>>()?;
    let secondaries = vector_records(field(fields, 27)?, RECORD_ERROR, limits, budget, depth + 1)?
        .iter()
        .map(|secondary| decode_error_fields(secondary, base, limits, budget, depth + 1))
        .collect::<Result<Vec<_>, _>>()?;
    if scalar_u64(field(fields, 31)?, WireType::U64)? != 0 {
        return Err(at(
            SnapshotErrorCode::InvalidProjection,
            field(fields, 31)?.payload_offset,
            "renderer error contains sensitive fields",
        ));
    }
    let retryable = scalar_bool(field(fields, 18)?)?;
    let command_path = if let Some(context_field) = optional_field(fields, 17) {
        expect_scalar_wire(context_field, WireType::Record)?;
        let context = parse_record(
            context_field.payload,
            context_field.payload_offset,
            RECORD_ERROR_CONTEXT,
            limits,
            budget,
            depth + 1,
        )?;
        validate_fields(
            &context,
            &[3, 4, 5],
            &[1, 2, 3, 4, 5, 6, 7, 8],
            context_field.payload_offset,
        )?;
        let color = field(&context, 4)?;
        expect_wire(color, WireType::EnumU16)?;
        if !matches!(scalar_u16(color)?, 1..=4) {
            return Err(at(
                SnapshotErrorCode::InvalidValue,
                color.payload_offset,
                "unknown error-context color policy",
            ));
        }
        let _help_names = vector_utf8(field(&context, 3)?, limits)?;
        for source in vector_records(
            field(&context, 5)?,
            RECORD_PARAMETER_SOURCE,
            limits,
            budget,
            depth + 2,
        )? {
            validate_fields(&source, &[2, 3], &[1, 2, 3], context_field.payload_offset)?;
            if optional_field(&source, 1)
                .map(|value| scalar_u64(value, WireType::U64))
                .transpose()?
                == Some(0)
            {
                return Err(at(
                    SnapshotErrorCode::InvalidIdentity,
                    context_field.payload_offset,
                    "zero error-context parameter ID",
                ));
            }
            let _name = utf8(field(&source, 2)?, limits)?;
            let source_kind = field(&source, 3)?;
            expect_wire(source_kind, WireType::EnumU16)?;
            if !matches!(scalar_u16(source_kind)?, 1..=5) {
                return Err(at(
                    SnapshotErrorCode::InvalidValue,
                    source_kind.payload_offset,
                    "unknown error-context parameter source",
                ));
            }
        }
        optional_field(&context, 1)
            .map(|value| utf8(value, limits).map(str::to_owned))
            .transpose()?
    } else {
        None
    };
    let suppressed_outcome = optional_field(fields, 16)
        .map(|value| {
            expect_wire(value, WireType::EnumU16)?;
            match scalar_u16(value)? {
                1 if optional_field(fields, 33).is_none() => Ok(ErrorSuppressedOutcome::Completed),
                2 if optional_field(fields, 33).is_none() => {
                    Ok(ErrorSuppressedOutcome::HelpRequested)
                }
                4 => Ok(ErrorSuppressedOutcome::ExplicitExit(scalar_i32(field(
                    fields, 33,
                )?)?)),
                _ => Err(at(
                    SnapshotErrorCode::InvalidValue,
                    value.payload_offset,
                    "invalid suppressed outcome fields",
                )),
            }
        })
        .transpose()?;
    if optional_field(fields, 16).is_none() && optional_field(fields, 33).is_some() {
        return Err(at(
            SnapshotErrorCode::InvalidValue,
            base,
            "suppressed exit code lacks an outcome tag",
        ));
    }
    Ok(ErrorSnapshot {
        kind: scalar_u32(field(fields, 1)?, WireType::U32)?,
        exit_code: scalar_i32(field(fields, 3)?)?,
        display_text: utf8(field(fields, 5)?, limits)?.to_owned(),
        command_path,
        family: scalar_u16(family)?,
        semantic_message: optional_field(fields, 4)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        parameter_id: optional_field(fields, 6)
            .map(|v| scalar_u64(v, WireType::U64))
            .transpose()?,
        parameter_name: optional_field(fields, 7)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        parameter_hints,
        parameter_kind: optional_field(fields, 9)
            .map(|v| {
                expect_wire(v, WireType::EnumU16)?;
                let kind = scalar_u16(v)?;
                if !matches!(kind, 1..=3) {
                    return Err(at(
                        SnapshotErrorCode::InvalidValue,
                        v.payload_offset,
                        "unknown error parameter kind",
                    ));
                }
                Ok(kind)
            })
            .transpose()?,
        option_name: optional_field(fields, 10)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        suggestions,
        suggestion_command_spans,
        path: optional_field(fields, 12)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        host_operation: optional_field(fields, 13)
            .map(|v| scalar_u32(v, WireType::U32))
            .transpose()?,
        callback_family: optional_field(fields, 14)
            .map(|v| scalar_u32(v, WireType::U32))
            .transpose()?,
        retryable,
        stable_host_cause: optional_field(fields, 19)
            .map(|v| scalar_u32(v, WireType::U32))
            .transpose()?,
        limit_kind: optional_field(fields, 20)
            .map(|v| scalar_u32(v, WireType::U32))
            .transpose()?,
        cancellation_stage: optional_field(fields, 22)
            .map(|v| {
                expect_wire(v, WireType::EnumU16)?;
                scalar_u16(v)
            })
            .transpose()?,
        limit_actual: optional_field(fields, 28)
            .map(|v| scalar_u64(v, WireType::U64))
            .transpose()?,
        limit_maximum: optional_field(fields, 29)
            .map(|v| scalar_u64(v, WireType::U64))
            .transpose()?,
        limit_name: optional_field(fields, 30)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        graph_fingerprint: optional_field(fields, 32).map(fixed_bytes_32).transpose()?,
        secondary: secondaries,
        suppressed_outcome,
    })
}

fn decode_nested<'a>(
    field: Field<'a>,
    expected: u16,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<Vec<Field<'a>>, SnapshotError> {
    expect_scalar_wire(field, WireType::Record)?;
    parse_record(
        field.payload,
        field.payload_offset,
        expected,
        limits,
        budget,
        depth,
    )
}

fn decode_render_parameter(
    fields: &[Field<'_>],
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
) -> Result<RenderParameter, SnapshotError> {
    validate_fields(
        fields,
        &[1, 2, 3, 4, 5, 6, 7, 9, 10, 12, 14, 22],
        &[
            1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14, 15, 16, 17, 18, 19, 20, 21, 22, 23, 24,
        ],
        0,
    )?;
    let kind_field = field(fields, 2)?;
    expect_wire(kind_field, WireType::EnumU16)?;
    let kind = ParameterKind::from_wire(scalar_u16(kind_field)?).ok_or_else(|| {
        at(
            SnapshotErrorCode::InvalidValue,
            kind_field.payload_offset,
            "unknown render parameter kind",
        )
    })?;
    let decode_spellings = |source: Field<'_>,
                            budget: &mut DecodeBudget|
     -> Result<Vec<OptionSpelling>, SnapshotError> {
        let records = vector_records(source, RECORD_OPTION_SPELLING, limits, budget, 4)?;
        records
            .into_iter()
            .map(|record| {
                validate_fields(&record, &[1, 2], &[1, 2], source.payload_offset)?;
                let branch = field(&record, 2)?;
                expect_wire(branch, WireType::EnumU16)?;
                Ok(OptionSpelling {
                    spelling: utf8(field(&record, 1)?, limits)?.to_owned(),
                    branch: SpellingBranch::from_wire(scalar_u16(branch)?).ok_or_else(|| {
                        at(
                            SnapshotErrorCode::InvalidValue,
                            branch.payload_offset,
                            "unknown option spelling branch",
                        )
                    })?,
                })
            })
            .collect()
    };
    let disposition_field = field(fields, 12)?;
    expect_wire(disposition_field, WireType::EnumU16)?;
    let disposition = DefaultDisplayDisposition::from_wire(scalar_u16(disposition_field)?)
        .ok_or_else(|| {
            at(
                SnapshotErrorCode::InvalidValue,
                disposition_field.payload_offset,
                "unknown default display disposition",
            )
        })?;
    let synthetic = optional_field(fields, 21)
        .map(|v| {
            expect_wire(v, WireType::EnumU16)?;
            if scalar_u16(v)? != 1 {
                return Err(at(
                    SnapshotErrorCode::InvalidValue,
                    v.payload_offset,
                    "unknown synthetic parameter kind",
                ));
            }
            Ok(true)
        })
        .transpose()?
        .unwrap_or(false);
    let range_display = optional_field(fields, 24)
        .map(|value| {
            let record = decode_nested(value, RECORD_RANGE_DISPLAY, limits, budget, 4)?;
            validate_fields(
                &record,
                &[1, 2, 4, 6],
                &[1, 2, 3, 4, 5, 6],
                value.payload_offset,
            )?;
            let enum_value = |id| -> Result<u16, SnapshotError> {
                let v = field(&record, id)?;
                expect_wire(v, WireType::EnumU16)?;
                scalar_u16(v)
            };
            let numeric_kind = enum_value(1)?;
            let minimum_bound_kind = enum_value(2)?;
            let maximum_bound_kind = enum_value(4)?;
            if !matches!(numeric_kind, 1..=2)
                || !matches!(minimum_bound_kind, 1..=3)
                || !matches!(maximum_bound_kind, 1..=3)
            {
                return Err(at(
                    SnapshotErrorCode::InvalidValue,
                    value.payload_offset,
                    "unknown range display enum",
                ));
            }
            Ok(RangeDisplay {
                numeric_kind,
                minimum_bound_kind,
                minimum_text: optional_field(&record, 3)
                    .map(|v| utf8(v, limits).map(str::to_owned))
                    .transpose()?,
                maximum_bound_kind,
                maximum_text: optional_field(&record, 5)
                    .map(|v| utf8(v, limits).map(str::to_owned))
                    .transpose()?,
                canonical_fragment: utf8(field(&record, 6)?, limits)?.to_owned(),
            })
        })
        .transpose()?;
    Ok(RenderParameter {
        id: scalar_u64(field(fields, 1)?, WireType::U64)?,
        kind,
        display_index: scalar_u32(field(fields, 3)?, WireType::U32)?,
        name: utf8(field(fields, 4)?, limits)?.to_owned(),
        long_spellings: decode_spellings(field(fields, 5)?, budget)?,
        short_spellings: decode_spellings(field(fields, 6)?, budget)?,
        display_label: utf8(field(fields, 7)?, limits)?.to_owned(),
        display_metavar: optional_field(fields, 8)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        display_help: utf8(field(fields, 9)?, limits)?.to_owned(),
        required: scalar_bool(field(fields, 10)?)?,
        deprecated_reason: optional_field(fields, 11)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        default_disposition: disposition,
        default_display_text: optional_field(fields, 13)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        environment_names: vector_utf8(field(fields, 14)?, limits)?,
        is_flag: optional_field(fields, 15).map(scalar_bool).transpose()?,
        is_bool_flag: optional_field(fields, 16).map(scalar_bool).transpose()?,
        count_mode: optional_field(fields, 17).map(scalar_bool).transpose()?,
        prompt_text: optional_field(fields, 18)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        confirmation_prompt: optional_field(fields, 19).map(scalar_bool).transpose()?,
        hide_input: optional_field(fields, 20).map(scalar_bool).transpose()?,
        synthetic_help_option: synthetic,
        effective_show_environment: scalar_bool(field(fields, 22)?)?,
        has_exact_secondary_branch_value: optional_field(fields, 23)
            .map(scalar_bool)
            .transpose()?,
        range_display,
    })
}

fn decode_render_registration(
    fields: &[Field<'_>],
    limits: SnapshotLimits,
) -> Result<RenderRegistration, SnapshotError> {
    validate_fields(fields, &[1, 2, 3, 4, 5, 6, 8], &[1, 2, 3, 4, 5, 6, 7, 8], 0)?;
    Ok(RenderRegistration {
        id: scalar_u64(field(fields, 1)?, WireType::U64)?,
        target_node_id: scalar_u64(field(fields, 2)?, WireType::U64)?,
        registered_name: utf8(field(fields, 3)?, limits)?.to_owned(),
        canonical_name: utf8(field(fields, 4)?, limits)?.to_owned(),
        aliases: vector_utf8(field(fields, 5)?, limits)?,
        short_help: utf8(field(fields, 6)?, limits)?.to_owned(),
        deprecated_reason: optional_field(fields, 7)
            .map(|value| utf8(value, limits).map(str::to_owned))
            .transpose()?,
        display_index: scalar_u32(field(fields, 8)?, WireType::U32)?,
    })
}

fn decode_render_command(
    field_value: Field<'_>,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<RenderCommandView, SnapshotError> {
    let fields = decode_nested(field_value, RECORD_RENDER_COMMAND, limits, budget, depth)?;
    validate_fields(
        &fields,
        &[1, 2, 5, 6, 11, 12, 13, 14],
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12, 13, 14],
        field_value.payload_offset,
    )?;
    let kind_field = field(&fields, 2)?;
    expect_wire(kind_field, WireType::EnumU16)?;
    let kind = CommandKind::from_wire(scalar_u16(kind_field)?).ok_or_else(|| {
        at(
            SnapshotErrorCode::InvalidValue,
            kind_field.payload_offset,
            "unknown render command kind",
        )
    })?;
    let profile = field(&fields, 14)?;
    expect_wire(profile, WireType::EnumU16)?;
    if scalar_u16(profile)? != 1 {
        return Err(at(
            SnapshotErrorCode::InvalidValue,
            profile.payload_offset,
            "unsupported render projection profile",
        ));
    }
    let parameter_fields = vector_records(
        field(&fields, 11)?,
        RECORD_RENDER_PARAMETER,
        limits,
        budget,
        depth + 1,
    )?;
    let parameters = parameter_fields
        .iter()
        .map(|v| decode_render_parameter(v, limits, budget))
        .collect::<Result<Vec<_>, _>>()?;
    let registration_fields = vector_records(
        field(&fields, 12)?,
        RECORD_RENDER_REGISTRATION,
        limits,
        budget,
        depth + 1,
    )?;
    let registrations = registration_fields
        .iter()
        .map(|v| decode_render_registration(v, limits))
        .collect::<Result<Vec<_>, _>>()?;
    Ok(RenderCommandView {
        target_node_id: scalar_u64(field(&fields, 1)?, WireType::U64)?,
        kind,
        target_registration_id: optional_field(&fields, 3)
            .map(|v| scalar_u64(v, WireType::U64))
            .transpose()?,
        canonical_name: optional_field(&fields, 4)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        command_path: utf8(field(&fields, 5)?, limits)?.to_owned(),
        usage: utf8(field(&fields, 6)?, limits)?.to_owned(),
        help: optional_field(&fields, 7)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        epilog: optional_field(&fields, 8)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        short_help: optional_field(&fields, 9)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        deprecated_reason: optional_field(&fields, 10)
            .map(|v| utf8(v, limits).map(str::to_owned))
            .transpose()?,
        effective_parameters: parameters,
        effective_registrations: registrations,
        graph_feature_bits: scalar_u64(field(&fields, 13)?, WireType::U64)?,
    })
}

fn decode_render_context(
    field_value: Field<'_>,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<RenderContextView, SnapshotError> {
    let fields = decode_nested(field_value, RECORD_RENDER_CONTEXT, limits, budget, depth)?;
    validate_fields(
        &fields,
        &[1, 2, 3, 4, 6, 7, 8, 9, 10, 11],
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11],
        field_value.payload_offset,
    )?;
    let source_records = vector_records(
        field(&fields, 10)?,
        RECORD_PARAMETER_SOURCE,
        limits,
        budget,
        depth + 1,
    )?;
    let mut parameter_sources = Vec::with_capacity(source_records.len());
    for record in source_records {
        validate_fields(&record, &[2, 3], &[1, 2, 3], 0)?;
        let source_field = field(&record, 3)?;
        expect_wire(source_field, WireType::EnumU16)?;
        let source = scalar_u16(source_field)?;
        if !matches!(source, 1..=5) {
            return Err(at(
                SnapshotErrorCode::InvalidValue,
                source_field.payload_offset,
                "unknown parameter source",
            ));
        }
        parameter_sources.push(RenderParameterSource {
            parameter_id: optional_field(&record, 1)
                .map(|v| scalar_u64(v, WireType::U64))
                .transpose()?,
            parameter_name: utf8(field(&record, 2)?, limits)?.to_owned(),
            source,
        });
    }
    for id in [7, 8, 11] {
        expect_wire(field(&fields, id)?, WireType::EnumU16)?;
    }
    if scalar_u16(field(&fields, 11)?)? != 1 {
        return Err(at(
            SnapshotErrorCode::InvalidValue,
            field(&fields, 11)?.payload_offset,
            "unsupported context projection profile",
        ));
    }
    Ok(RenderContextView {
        active_context_id: scalar_u64(field(&fields, 1)?, WireType::U64)?,
        command_path: utf8(field(&fields, 2)?, limits)?.to_owned(),
        terminal_width: scalar_u32(field(&fields, 3)?, WireType::U32)?,
        terminal_height: scalar_u32(field(&fields, 4)?, WireType::U32)?,
        maximum_content_width: optional_field(&fields, 5)
            .map(|v| scalar_u32(v, WireType::U32))
            .transpose()?,
        terminal_capability_bits: scalar_u64(field(&fields, 6)?, WireType::U64)?,
        color_policy: scalar_u16(field(&fields, 7)?)?,
        show_default_policy: scalar_u16(field(&fields, 8)?)?,
        help_option_names: vector_utf8(field(&fields, 9)?, limits)?,
        parameter_sources,
    })
}

fn decode_render_graph_index(
    field_value: Field<'_>,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<RenderGraphIndex, SnapshotError> {
    let fields = decode_nested(
        field_value,
        RECORD_RENDER_GRAPH_INDEX,
        limits,
        budget,
        depth,
    )?;
    validate_fields(
        &fields,
        &[1, 2, 3, 4, 5, 6, 7],
        &[1, 2, 3, 4, 5, 6, 7],
        field_value.payload_offset,
    )?;
    let node_fields = vector_records(
        field(&fields, 1)?,
        RECORD_RENDER_NODE_IDENTITY,
        limits,
        budget,
        depth + 1,
    )?;
    let mut nodes = Vec::with_capacity(node_fields.len());
    for value in node_fields {
        validate_fields(&value, &[1, 2], &[1, 2], 0)?;
        let k = field(&value, 2)?;
        expect_wire(k, WireType::EnumU16)?;
        nodes.push(RenderNodeIdentity {
            id: scalar_u64(field(&value, 1)?, WireType::U64)?,
            kind: CommandKind::from_wire(scalar_u16(k)?).ok_or_else(|| {
                at(
                    SnapshotErrorCode::InvalidValue,
                    k.payload_offset,
                    "unknown node identity kind",
                )
            })?,
        });
    }
    let parameter_fields = vector_records(
        field(&fields, 2)?,
        RECORD_RENDER_PARAMETER_IDENTITY,
        limits,
        budget,
        depth + 1,
    )?;
    let mut parameters = Vec::with_capacity(parameter_fields.len());
    for value in parameter_fields {
        validate_fields(&value, &[1, 2, 3], &[1, 2, 3], 0)?;
        let k = field(&value, 3)?;
        expect_wire(k, WireType::EnumU16)?;
        parameters.push(RenderParameterIdentity {
            id: scalar_u64(field(&value, 1)?, WireType::U64)?,
            owner_node_id: scalar_u64(field(&value, 2)?, WireType::U64)?,
            kind: ParameterKind::from_wire(scalar_u16(k)?).ok_or_else(|| {
                at(
                    SnapshotErrorCode::InvalidValue,
                    k.payload_offset,
                    "unknown parameter identity kind",
                )
            })?,
        });
    }
    let registration_fields = vector_records(
        field(&fields, 3)?,
        RECORD_RENDER_REGISTRATION_IDENTITY,
        limits,
        budget,
        depth + 1,
    )?;
    let mut registrations = Vec::with_capacity(registration_fields.len());
    for value in registration_fields {
        validate_fields(&value, &[1, 2, 3], &[1, 2, 3], 0)?;
        registrations.push(RenderRegistrationIdentity {
            id: scalar_u64(field(&value, 1)?, WireType::U64)?,
            parent_node_id: scalar_u64(field(&value, 2)?, WireType::U64)?,
            target_node_id: scalar_u64(field(&value, 3)?, WireType::U64)?,
        });
    }
    Ok(RenderGraphIndex {
        nodes,
        parameters,
        registrations,
        maximum_node_id: scalar_u64(field(&fields, 4)?, WireType::U64)?,
        maximum_parameter_id: scalar_u64(field(&fields, 5)?, WireType::U64)?,
        maximum_registration_id: scalar_u64(field(&fields, 6)?, WireType::U64)?,
        graph_feature_bits: scalar_u64(field(&fields, 7)?, WireType::U64)?,
    })
}

fn fixed_bytes_32(field: Field<'_>) -> Result<[u8; 32], SnapshotError> {
    expect_scalar_wire(field, WireType::Bytes)?;
    field.payload.try_into().map_err(|_| {
        at(
            SnapshotErrorCode::InvalidField,
            field.payload_offset,
            "fingerprint must be exactly 32 bytes",
        )
    })
}

fn decode_help_bundle(
    bytes: &[u8],
    base: usize,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
) -> Result<SnapshotDocument, SnapshotError> {
    let fields = parse_record(bytes, base, RECORD_HELP_BUNDLE, limits, budget, 1)?;
    validate_fields(
        &fields,
        &[1, 2, 3, 4, 6, 7, 8],
        &[1, 2, 3, 4, 5, 6, 7, 8],
        base,
    )?;
    let role_field = field(&fields, 8)?;
    expect_wire(role_field, WireType::EnumU16)?;
    let document = SnapshotDocument::HelpBundle(HelpBundle {
        command: decode_render_command(field(&fields, 1)?, limits, budget, 2)?,
        context: decode_render_context(field(&fields, 2)?, limits, budget, 2)?,
        graph_fingerprint: fixed_bytes_32(field(&fields, 3)?)?,
        target_node_id: scalar_u64(field(&fields, 4)?, WireType::U64)?,
        target_registration_id: optional_field(&fields, 5)
            .map(|v| scalar_u64(v, WireType::U64))
            .transpose()?,
        render_request_id: scalar_u64(field(&fields, 6)?, WireType::U64)?,
        graph_index: decode_render_graph_index(field(&fields, 7)?, limits, budget, 2)?,
        operation_role: RenderOperationRole::from_wire(scalar_u16(role_field)?).ok_or_else(
            || {
                at(
                    SnapshotErrorCode::InvalidValue,
                    role_field.payload_offset,
                    "unknown render operation role",
                )
            },
        )?,
    });
    validate_document(&document, limits)?;
    Ok(document)
}

fn decode_error_bundle(
    bytes: &[u8],
    base: usize,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
) -> Result<SnapshotDocument, SnapshotError> {
    let fields = parse_record(bytes, base, RECORD_ERROR_BUNDLE, limits, budget, 1)?;
    validate_fields(
        &fields,
        &[1, 3, 4, 7, 8, 9, 10],
        &[1, 2, 3, 4, 5, 6, 7, 8, 9, 10],
        base,
    )?;
    let error_field = field(&fields, 1)?;
    expect_scalar_wire(error_field, WireType::Record)?;
    let error = match decode_error(
        error_field.payload,
        error_field.payload_offset,
        limits,
        budget,
    )? {
        SnapshotDocument::Error(v) => v,
        _ => unreachable!(),
    };
    let class_field = field(&fields, 7)?;
    expect_wire(class_field, WireType::EnumU16)?;
    let profile = field(&fields, 9)?;
    expect_wire(profile, WireType::EnumU16)?;
    if scalar_u16(profile)? != 1 {
        return Err(at(
            SnapshotErrorCode::InvalidValue,
            profile.payload_offset,
            "unsupported error projection profile",
        ));
    }
    let role_field = field(&fields, 10)?;
    expect_wire(role_field, WireType::EnumU16)?;
    let document = SnapshotDocument::ErrorBundle(Box::new(ErrorBundle {
        error,
        command: optional_field(&fields, 2)
            .map(|v| decode_render_command(v, limits, budget, 2))
            .transpose()?,
        context: decode_render_context(field(&fields, 3)?, limits, budget, 2)?,
        graph_fingerprint: fixed_bytes_32(field(&fields, 4)?)?,
        target_node_id: optional_field(&fields, 5)
            .map(|v| scalar_u64(v, WireType::U64))
            .transpose()?,
        target_registration_id: optional_field(&fields, 6)
            .map(|v| scalar_u64(v, WireType::U64))
            .transpose()?,
        render_class: RenderErrorClass::from_wire(scalar_u16(class_field)?).ok_or_else(|| {
            at(
                SnapshotErrorCode::InvalidValue,
                class_field.payload_offset,
                "unknown render error class",
            )
        })?,
        render_request_id: scalar_u64(field(&fields, 8)?, WireType::U64)?,
        operation_role: RenderOperationRole::from_wire(scalar_u16(role_field)?).ok_or_else(
            || {
                at(
                    SnapshotErrorCode::InvalidValue,
                    role_field.payload_offset,
                    "unknown render operation role",
                )
            },
        )?,
    }));
    validate_document(&document, limits)?;
    Ok(document)
}

fn parse_record<'a>(
    bytes: &'a [u8],
    base: usize,
    expected_type: u16,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<Vec<Field<'a>>, SnapshotError> {
    ensure_decode_limit(
        depth,
        limits.max_record_depth,
        base,
        "record depth exceeded",
    )?;
    if bytes.len() < RECORD_HEADER_LEN {
        return Err(at(
            SnapshotErrorCode::Truncated,
            base + bytes.len(),
            "truncated record header",
        ));
    }
    if read_u16(bytes, 0)? != expected_type {
        return Err(at(
            SnapshotErrorCode::InvalidRecord,
            base,
            "unexpected record type",
        ));
    }
    if read_u16(bytes, 2)? != 0 {
        return Err(at(
            SnapshotErrorCode::InvalidReserved,
            base + 2,
            "nonzero record flags",
        ));
    }
    let field_count = read_u32(bytes, 4)? as usize;
    ensure_decode_limit(
        field_count,
        limits.max_fields_per_record,
        base + 4,
        "record field limit exceeded",
    )?;
    let record_len = usize_from_u64(read_u64(bytes, 8)?, base + 8)?;
    if record_len != bytes.len() {
        return Err(at(
            SnapshotErrorCode::LengthMismatch,
            base + 8,
            "record length mismatch",
        ));
    }
    budget.records = budget.records.checked_add(1).ok_or_else(|| {
        at(
            SnapshotErrorCode::LimitExceeded,
            base,
            "record budget overflow",
        )
    })?;
    ensure_decode_limit(
        budget.records,
        limits.max_records,
        base,
        "record count limit exceeded",
    )?;
    let minimum_fields = field_count.checked_mul(FIELD_HEADER_LEN).ok_or_else(|| {
        at(
            SnapshotErrorCode::LimitExceeded,
            base + 4,
            "field table overflow",
        )
    })?;
    if RECORD_HEADER_LEN
        .checked_add(minimum_fields)
        .map_or(true, |minimum| minimum > bytes.len())
    {
        return Err(at(
            SnapshotErrorCode::Truncated,
            base + RECORD_HEADER_LEN,
            "truncated field headers",
        ));
    }
    let mut fields = Vec::with_capacity(field_count);
    let mut position = RECORD_HEADER_LEN;
    let mut previous = 0u16;
    for _ in 0..field_count {
        if position + FIELD_HEADER_LEN > bytes.len() {
            return Err(at(
                SnapshotErrorCode::Truncated,
                base + position,
                "truncated field header",
            ));
        }
        let id = read_u16(bytes, position)?;
        if id == 0 || id <= previous {
            return Err(at(
                SnapshotErrorCode::InvalidField,
                base + position,
                "field IDs are not canonical",
            ));
        }
        previous = id;
        let wire = bytes[position + 2];
        if bytes[position + 3] != 0 {
            return Err(at(
                SnapshotErrorCode::InvalidReserved,
                base + position + 3,
                "nonzero field flags",
            ));
        }
        let count = read_u32(bytes, position + 4)?;
        let payload_len = usize_from_u64(read_u64(bytes, position + 8)?, base + position + 8)?;
        let payload_start = position + FIELD_HEADER_LEN;
        let payload_end = payload_start.checked_add(payload_len).ok_or_else(|| {
            at(
                SnapshotErrorCode::LimitExceeded,
                base + position + 8,
                "field length overflow",
            )
        })?;
        if payload_end > bytes.len() {
            return Err(at(
                SnapshotErrorCode::Truncated,
                base + payload_start,
                "truncated field payload",
            ));
        }
        fields.push(Field {
            id,
            wire,
            count,
            payload: &bytes[payload_start..payload_end],
            payload_offset: base + payload_start,
        });
        position = payload_end;
    }
    if position != bytes.len() {
        return Err(at(
            SnapshotErrorCode::LengthMismatch,
            base + position,
            "trailing record bytes",
        ));
    }
    Ok(fields)
}

fn validate_fields(
    fields: &[Field<'_>],
    required: &[u16],
    allowed: &[u16],
    base: usize,
) -> Result<(), SnapshotError> {
    for field in fields {
        if !allowed.contains(&field.id) {
            return Err(at(
                SnapshotErrorCode::InvalidField,
                field.payload_offset,
                "unknown field",
            ));
        }
    }
    for id in required {
        if optional_field(fields, *id).is_none() {
            return Err(at(
                SnapshotErrorCode::InvalidField,
                base,
                "missing required field",
            ));
        }
    }
    Ok(())
}

fn field<'a>(fields: &'a [Field<'a>], id: u16) -> Result<Field<'a>, SnapshotError> {
    optional_field(fields, id)
        .ok_or_else(|| at(SnapshotErrorCode::InvalidField, 0, "missing required field"))
}

fn optional_field<'a>(fields: &'a [Field<'a>], id: u16) -> Option<Field<'a>> {
    fields.iter().copied().find(|field| field.id == id)
}

fn expect_wire(field: Field<'_>, expected: WireType) -> Result<(), SnapshotError> {
    if field.wire != expected as u8 {
        return Err(at(
            SnapshotErrorCode::InvalidWireType,
            field.payload_offset,
            "wrong field wire type",
        ));
    }
    Ok(())
}

fn expect_scalar_wire(field: Field<'_>, expected: WireType) -> Result<(), SnapshotError> {
    expect_wire(field, expected)?;
    if field.count != 1 {
        return Err(at(
            SnapshotErrorCode::InvalidField,
            field.payload_offset,
            "scalar field count must be one",
        ));
    }
    Ok(())
}

fn scalar_u64(field: Field<'_>, wire: WireType) -> Result<u64, SnapshotError> {
    expect_wire(field, wire)?;
    if field.count != 1 || field.payload.len() != 8 {
        return Err(at(
            SnapshotErrorCode::InvalidField,
            field.payload_offset,
            "invalid u64 scalar",
        ));
    }
    read_u64(field.payload, 0).map_err(|mut error| {
        error.offset += field.payload_offset;
        error
    })
}

fn scalar_u32(field: Field<'_>, wire: WireType) -> Result<u32, SnapshotError> {
    expect_wire(field, wire)?;
    if field.count != 1 || field.payload.len() != 4 {
        return Err(at(
            SnapshotErrorCode::InvalidField,
            field.payload_offset,
            "invalid u32 scalar",
        ));
    }
    read_u32(field.payload, 0).map_err(|mut error| {
        error.offset += field.payload_offset;
        error
    })
}

fn scalar_i32(field: Field<'_>) -> Result<i32, SnapshotError> {
    expect_wire(field, WireType::I32)?;
    if field.count != 1 || field.payload.len() != 4 {
        return Err(at(
            SnapshotErrorCode::InvalidField,
            field.payload_offset,
            "invalid i32 scalar",
        ));
    }
    let mut value = [0u8; 4];
    value.copy_from_slice(field.payload);
    Ok(i32::from_le_bytes(value))
}

fn scalar_bool(field: Field<'_>) -> Result<bool, SnapshotError> {
    expect_wire(field, WireType::Bool)?;
    if field.count != 1 || field.payload.len() != 1 {
        return Err(at(
            SnapshotErrorCode::InvalidField,
            field.payload_offset,
            "invalid bool scalar",
        ));
    }
    match field.payload[0] {
        0 => Ok(false),
        1 => Ok(true),
        _ => Err(at(
            SnapshotErrorCode::InvalidValue,
            field.payload_offset,
            "bool scalar must be zero or one",
        )),
    }
}

fn scalar_u16(field: Field<'_>) -> Result<u16, SnapshotError> {
    if field.count != 1 || field.payload.len() != 2 {
        return Err(at(
            SnapshotErrorCode::InvalidField,
            field.payload_offset,
            "invalid u16 scalar",
        ));
    }
    read_u16(field.payload, 0).map_err(|mut error| {
        error.offset += field.payload_offset;
        error
    })
}

fn utf8<'a>(field: Field<'a>, limits: SnapshotLimits) -> Result<&'a str, SnapshotError> {
    expect_wire(field, WireType::Utf8)?;
    if field.count != 1 {
        return Err(at(
            SnapshotErrorCode::InvalidField,
            field.payload_offset,
            "invalid UTF-8 scalar count",
        ));
    }
    ensure_decode_limit(
        field.payload.len(),
        limits.max_string_bytes,
        field.payload_offset,
        "UTF-8 string limit exceeded",
    )?;
    std::str::from_utf8(field.payload).map_err(|error| {
        at(
            SnapshotErrorCode::InvalidUtf8,
            field.payload_offset + error.valid_up_to(),
            "invalid UTF-8",
        )
    })
}

fn vector_records<'a>(
    field: Field<'a>,
    expected_type: u16,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<Vec<Vec<Field<'a>>>, SnapshotError> {
    expect_wire(field, WireType::VectorRecord)?;
    let slices = vector_slices(field, limits)?;
    let mut records = Vec::with_capacity(slices.len());
    for (slice, offset) in slices {
        if slice.len() < 2 {
            return Err(at(
                SnapshotErrorCode::Truncated,
                offset,
                "truncated vector record",
            ));
        }
        records.push(parse_record(
            slice,
            offset,
            expected_type,
            limits,
            budget,
            depth,
        )?);
    }
    Ok(records)
}

fn vector_utf8(field: Field<'_>, limits: SnapshotLimits) -> Result<Vec<String>, SnapshotError> {
    expect_wire(field, WireType::VectorUtf8)?;
    vector_slices(field, limits)?
        .into_iter()
        .map(|(slice, offset)| {
            ensure_decode_limit(
                slice.len(),
                limits.max_string_bytes,
                offset,
                "UTF-8 string limit exceeded",
            )?;
            std::str::from_utf8(slice)
                .map(str::to_owned)
                .map_err(|error| {
                    at(
                        SnapshotErrorCode::InvalidUtf8,
                        offset + error.valid_up_to(),
                        "invalid UTF-8",
                    )
                })
        })
        .collect()
}

fn vector_slices<'a>(
    field: Field<'a>,
    limits: SnapshotLimits,
) -> Result<Vec<(&'a [u8], usize)>, SnapshotError> {
    let count = field.count as usize;
    ensure_decode_limit(
        count,
        limits.max_vector_elements,
        field.payload_offset,
        "vector element limit exceeded",
    )?;
    let table_len = count
        .checked_add(1)
        .and_then(|value| value.checked_mul(8))
        .ok_or_else(|| {
            at(
                SnapshotErrorCode::LimitExceeded,
                field.payload_offset,
                "vector table overflow",
            )
        })?;
    if table_len > field.payload.len() {
        return Err(at(
            SnapshotErrorCode::Truncated,
            field.payload_offset,
            "truncated vector offset table",
        ));
    }
    let data = &field.payload[table_len..];
    let mut offsets = Vec::with_capacity(count + 1);
    for index in 0..=count {
        offsets.push(usize_from_u64(
            read_u64(field.payload, index * 8)?,
            field.payload_offset + index * 8,
        )?);
    }
    if offsets.first() != Some(&0) || offsets.last() != Some(&data.len()) {
        return Err(at(
            SnapshotErrorCode::LengthMismatch,
            field.payload_offset,
            "invalid vector terminal offset",
        ));
    }
    let mut slices = Vec::with_capacity(count);
    for pair in offsets.windows(2) {
        if pair[0] > pair[1] || pair[1] > data.len() {
            return Err(at(
                SnapshotErrorCode::LengthMismatch,
                field.payload_offset,
                "invalid vector offset order",
            ));
        }
        slices.push((
            &data[pair[0]..pair[1]],
            field.payload_offset + table_len + pair[0],
        ));
    }
    Ok(slices)
}

fn decode_value(
    bytes: &[u8],
    base: usize,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<ClickValue, SnapshotError> {
    ensure_decode_limit(
        depth,
        limits.max_value_depth,
        base,
        "ClickValue depth exceeded",
    )?;
    budget.value_nodes = budget.value_nodes.checked_add(1).ok_or_else(|| {
        at(
            SnapshotErrorCode::LimitExceeded,
            base,
            "ClickValue node budget overflow",
        )
    })?;
    ensure_decode_limit(
        budget.value_nodes,
        limits.max_value_nodes,
        base,
        "ClickValue node limit exceeded",
    )?;
    let (&tag, payload) = bytes
        .split_first()
        .ok_or_else(|| at(SnapshotErrorCode::Truncated, base, "missing ClickValue tag"))?;
    match tag {
        0 if payload.is_empty() => Ok(ClickValue::Unset),
        1 if payload.is_empty() => Ok(ClickValue::Null),
        2 if payload == [0] => Ok(ClickValue::Bool(false)),
        2 if payload == [1] => Ok(ClickValue::Bool(true)),
        3 if payload.len() == 8 => Ok(ClickValue::I64(read_i64(payload))),
        4 if payload.len() == 8 => {
            let bits = read_raw_u64(payload);
            let value = ClickFloat::from_bits(bits);
            if value.bits() != bits {
                return Err(at(
                    SnapshotErrorCode::InvalidValue,
                    base + 1,
                    "noncanonical ClickValue NaN",
                ));
            }
            Ok(ClickValue::F64(value))
        }
        5 => {
            let value = decode_len_bytes(payload, base + 1, limits.max_string_bytes)?;
            let value = std::str::from_utf8(value).map_err(|error| {
                at(
                    SnapshotErrorCode::InvalidUtf8,
                    base + 9 + error.valid_up_to(),
                    "invalid ClickValue UTF-8",
                )
            })?;
            Ok(ClickValue::String(value.to_owned()))
        }
        6 => Ok(ClickValue::Bytes(
            decode_len_bytes(payload, base + 1, limits.max_string_bytes)?.to_vec(),
        )),
        7 if payload.len() == 16 => {
            if read_raw_u32(&payload[12..]) != 0 {
                return Err(at(
                    SnapshotErrorCode::InvalidValue,
                    base + 13,
                    "nonzero DateTime reserved bytes",
                ));
            }
            ClickDateTime::new(read_i64(payload), read_raw_u32(&payload[8..12]))
                .map(ClickValue::DateTime)
                .map_err(|_| {
                    at(
                        SnapshotErrorCode::InvalidValue,
                        base + 1,
                        "invalid ClickValue DateTime",
                    )
                })
        }
        8 if payload.len() == 16 => {
            let mut value = [0u8; 16];
            value.copy_from_slice(payload);
            Ok(ClickValue::Uuid(value))
        }
        9 | 10 => {
            let values = decode_value_sequence(payload, base + 1, limits, budget, depth)?;
            if tag == 9 {
                Ok(ClickValue::List(values))
            } else {
                Ok(ClickValue::Tuple(values))
            }
        }
        11 => decode_value_map(payload, base + 1, limits, budget, depth),
        _ => Err(at(
            SnapshotErrorCode::InvalidValue,
            base,
            "invalid ClickValue encoding",
        )),
    }
}

fn decode_value_sequence(
    payload: &[u8],
    base: usize,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<Vec<ClickValue>, SnapshotError> {
    let (count, mut position) = decode_count(payload, base, limits.max_value_container_items)?;
    let mut values = Vec::with_capacity(count);
    for _ in 0..count {
        let (value, next) = take_len_bytes(payload, position, base, limits.max_total_bytes)?;
        values.push(decode_value(
            value,
            base + position + 8,
            limits,
            budget,
            depth + 1,
        )?);
        position = next;
    }
    if position != payload.len() {
        return Err(at(
            SnapshotErrorCode::LengthMismatch,
            base + position,
            "trailing ClickValue sequence bytes",
        ));
    }
    Ok(values)
}

fn decode_value_map(
    payload: &[u8],
    base: usize,
    limits: SnapshotLimits,
    budget: &mut DecodeBudget,
    depth: usize,
) -> Result<ClickValue, SnapshotError> {
    let (count, mut position) = decode_count(payload, base, limits.max_value_container_items)?;
    let mut entries = Vec::with_capacity(count);
    let mut keys = HashSet::with_capacity(count);
    for _ in 0..count {
        let (key_bytes, next) = take_len_bytes(payload, position, base, limits.max_string_bytes)?;
        let key = std::str::from_utf8(key_bytes)
            .map_err(|error| {
                at(
                    SnapshotErrorCode::InvalidUtf8,
                    base + position + 8 + error.valid_up_to(),
                    "invalid map key UTF-8",
                )
            })?
            .to_owned();
        if !keys.insert(key.clone()) {
            return Err(at(
                SnapshotErrorCode::InvalidValue,
                base + position,
                "duplicate ClickValue map key",
            ));
        }
        position = next;
        let (value_bytes, next) = take_len_bytes(payload, position, base, limits.max_total_bytes)?;
        let value = decode_value(value_bytes, base + position + 8, limits, budget, depth + 1)?;
        position = next;
        entries.push((key, value));
    }
    if position != payload.len() {
        return Err(at(
            SnapshotErrorCode::LengthMismatch,
            base + position,
            "trailing ClickValue map bytes",
        ));
    }
    ClickValue::map(entries).map_err(|_| {
        at(
            SnapshotErrorCode::InvalidValue,
            base,
            "duplicate ClickValue map key",
        )
    })
}

fn decode_count(
    payload: &[u8],
    base: usize,
    maximum: usize,
) -> Result<(usize, usize), SnapshotError> {
    if payload.len() < 8 {
        return Err(at(
            SnapshotErrorCode::Truncated,
            base + payload.len(),
            "truncated container count",
        ));
    }
    let count = usize_from_u64(read_raw_u64(payload), base)?;
    ensure_decode_limit(
        count,
        maximum,
        base,
        "ClickValue container item limit exceeded",
    )?;
    Ok((count, 8))
}

fn decode_len_bytes(payload: &[u8], base: usize, maximum: usize) -> Result<&[u8], SnapshotError> {
    let (value, next) = take_len_bytes(payload, 0, base, maximum)?;
    if next != payload.len() {
        return Err(at(
            SnapshotErrorCode::LengthMismatch,
            base + next,
            "trailing length-delimited bytes",
        ));
    }
    Ok(value)
}

fn take_len_bytes(
    payload: &[u8],
    position: usize,
    base: usize,
    maximum: usize,
) -> Result<(&[u8], usize), SnapshotError> {
    if position
        .checked_add(8)
        .map_or(true, |end| end > payload.len())
    {
        return Err(at(
            SnapshotErrorCode::Truncated,
            base + position,
            "truncated length prefix",
        ));
    }
    let length = usize_from_u64(read_raw_u64(&payload[position..]), base + position)?;
    ensure_decode_limit(
        length,
        maximum,
        base + position,
        "length-delimited byte limit exceeded",
    )?;
    let start = position + 8;
    let end = start.checked_add(length).ok_or_else(|| {
        at(
            SnapshotErrorCode::LimitExceeded,
            base + position,
            "length overflow",
        )
    })?;
    if end > payload.len() {
        return Err(at(
            SnapshotErrorCode::Truncated,
            base + start,
            "truncated length-delimited bytes",
        ));
    }
    Ok((&payload[start..end], end))
}

fn ensure_decode_limit(
    actual: usize,
    maximum: usize,
    offset: usize,
    detail: &'static str,
) -> Result<(), SnapshotError> {
    if actual > maximum {
        Err(at(SnapshotErrorCode::LimitExceeded, offset, detail))
    } else {
        Ok(())
    }
}

fn at(code: SnapshotErrorCode, offset: usize, detail: &'static str) -> SnapshotError {
    SnapshotError::new(code, offset, detail)
}

fn usize_from_u64(value: u64, offset: usize) -> Result<usize, SnapshotError> {
    usize::try_from(value).map_err(|_| {
        at(
            SnapshotErrorCode::LimitExceeded,
            offset,
            "length does not fit usize",
        )
    })
}

fn read_u16(bytes: &[u8], offset: usize) -> Result<u16, SnapshotError> {
    let end = offset
        .checked_add(2)
        .ok_or_else(|| at(SnapshotErrorCode::LimitExceeded, offset, "offset overflow"))?;
    let source = bytes
        .get(offset..end)
        .ok_or_else(|| at(SnapshotErrorCode::Truncated, bytes.len(), "truncated u16"))?;
    let mut value = [0u8; 2];
    value.copy_from_slice(source);
    Ok(u16::from_le_bytes(value))
}

fn read_u32(bytes: &[u8], offset: usize) -> Result<u32, SnapshotError> {
    let end = offset
        .checked_add(4)
        .ok_or_else(|| at(SnapshotErrorCode::LimitExceeded, offset, "offset overflow"))?;
    let source = bytes
        .get(offset..end)
        .ok_or_else(|| at(SnapshotErrorCode::Truncated, bytes.len(), "truncated u32"))?;
    Ok(read_raw_u32(source))
}

fn read_u64(bytes: &[u8], offset: usize) -> Result<u64, SnapshotError> {
    let end = offset
        .checked_add(8)
        .ok_or_else(|| at(SnapshotErrorCode::LimitExceeded, offset, "offset overflow"))?;
    let source = bytes
        .get(offset..end)
        .ok_or_else(|| at(SnapshotErrorCode::Truncated, bytes.len(), "truncated u64"))?;
    Ok(read_raw_u64(source))
}

fn read_raw_u32(bytes: &[u8]) -> u32 {
    let mut value = [0u8; 4];
    value.copy_from_slice(&bytes[..4]);
    u32::from_le_bytes(value)
}

fn read_raw_u64(bytes: &[u8]) -> u64 {
    let mut value = [0u8; 8];
    value.copy_from_slice(&bytes[..8]);
    u64::from_le_bytes(value)
}

fn read_i64(bytes: &[u8]) -> i64 {
    let mut value = [0u8; 8];
    value.copy_from_slice(&bytes[..8]);
    i64::from_le_bytes(value)
}

fn push_u16(output: &mut Vec<u8>, value: u16) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(output: &mut Vec<u8>, value: u32) {
    output.extend_from_slice(&value.to_le_bytes());
}

fn push_u64(output: &mut Vec<u8>, value: u64) {
    output.extend_from_slice(&value.to_le_bytes());
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn click_value_decoder_rejects_noncanonical_nan_payloads() {
        let mut bytes = vec![4];
        bytes.extend_from_slice(&0x7ff8_0000_0000_0001u64.to_le_bytes());
        let error = decode_value(
            &bytes,
            0,
            SnapshotLimits::default(),
            &mut DecodeBudget::default(),
            1,
        )
        .unwrap_err();
        assert_eq!(error.code(), SnapshotErrorCode::InvalidValue);
        assert_eq!(error.offset(), 1);
    }
}
