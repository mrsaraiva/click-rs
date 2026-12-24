//! Bounded, deterministic snapshots of Click command and invocation state.
//!
//! Snapshot artifacts contain owned bytes only. They do not retain references
//! to commands, contexts, callbacks, hosts, or allocators.

mod codec;
mod model;

pub use codec::{
    InvocationSnapshotArtifact, SnapshotArtifact, SnapshotError, SnapshotErrorCode, SnapshotLimits,
};
pub use model::{
    CommandKind, CommandNodeSnapshot, CommandSnapshot, ContextSnapshot, DefaultDisplayDisposition,
    ErrorBundle, ErrorSnapshot, ErrorSuppressedOutcome, HelpBundle, NamedValueSnapshot,
    OptionSpelling, ParameterKind, ParameterSnapshot, RangeDisplay, RegistrationSnapshot,
    RenderChannel, RenderCommandView, RenderContextView, RenderErrorClass, RenderGraphIndex,
    RenderInsertion, RenderNodeIdentity, RenderOperationRole, RenderParameter,
    RenderParameterIdentity, RenderParameterSource, RenderRegistration, RenderRegistrationIdentity,
    SnapshotArtifactReceipt, SnapshotDocument, SnapshotKind, SnapshotProjectionError,
    SpellingBranch, SuggestionCommandSpan,
};

/// CSB schema major emitted and accepted by this implementation.
pub const SCHEMA_MAJOR: u16 = 1;
/// CSB schema minor emitted and accepted by this implementation.
pub const SCHEMA_MINOR: u16 = 0;
/// Header feature bits accepted for renderer-minimal bundles.
pub const RENDER_BUNDLE_HEADER_FEATURE_MASK: u32 = 0;
/// Semantic graph feature bits known by CSB 1.0.
pub const KNOWN_GRAPH_FEATURE_MASK: u64 = 1;
/// SHA-256 of the reviewed CSB 1.0 schema source used by this implementation.
pub const SCHEMA_SOURCE_SHA256: [u8; 32] = [
    0x39, 0x53, 0x26, 0xdf, 0x3b, 0x2e, 0xbe, 0x4a, 0x18, 0x96, 0x5a, 0xea, 0x9a, 0xe0, 0x32, 0x60,
    0x5e, 0xeb, 0x04, 0x7f, 0xc1, 0x2e, 0x9b, 0xe2, 0x9d, 0x7f, 0x5d, 0x29, 0x42, 0x1d, 0x4d, 0x66,
];
