use std::path::PathBuf;
use std::sync::Mutex;

use click::error::{CallbackFamily, CancellationStage};
use click::host::{
    DirectoryListing, FileKind, FileMetadata, FilesystemHost, FilesystemHostError, LogicalCwd,
    PathFlavor,
};
use click::types::{
    CompletionProviderError, CompletionProviderErrorCode, PathType, TypeConversionContext,
    TypeConversionError, TypeConverter,
};
use click::ClickError;

#[derive(Debug)]
struct RecordingFilesystem {
    stat_result: Result<FileMetadata, FilesystemHostError>,
    canonical_result: Result<String, FilesystemHostError>,
    calls: Mutex<Vec<String>>,
}

impl RecordingFilesystem {
    fn file() -> Self {
        Self {
            stat_result: Ok(FileMetadata {
                kind: FileKind::File,
                readable: true,
                writable: false,
                executable: true,
                size_bytes: Some(4),
            }),
            canonical_result: Ok("/real/tool".to_string()),
            calls: Mutex::new(Vec::new()),
        }
    }

    fn calls(&self) -> Vec<String> {
        self.calls.lock().expect("call log lock").clone()
    }
}

impl FilesystemHost for RecordingFilesystem {
    fn stat(&self, logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        self.calls
            .lock()
            .expect("call log lock")
            .push(format!("stat:{logical_path}"));
        self.stat_result.clone()
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        self.calls
            .lock()
            .expect("call log lock")
            .push(format!("canonicalize:{logical_path}"));
        self.canonical_result.clone()
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        unreachable!("PathType conversion never enumerates directories")
    }
}

fn context<'a>(
    cwd: &'a LogicalCwd,
    filesystem: Option<&'a dyn FilesystemHost>,
) -> TypeConversionContext<'a> {
    TypeConversionContext::new(cwd, filesystem, 1024).unwrap()
}

#[test]
fn lexical_conversion_preserves_relative_form_without_ambient_access() {
    let cwd = LogicalCwd::new("/workspace/project", PathFlavor::Posix).unwrap();
    let value = PathType::new()
        .readable(false)
        .convert_with_context("./src/../Cargo.toml", context(&cwd, None))
        .unwrap();

    assert_eq!(value, PathBuf::from("Cargo.toml"));
}

#[test]
fn checks_use_the_normalized_absolute_host_path_and_report_capabilities() {
    let cwd = LogicalCwd::new("/workspace/project", PathFlavor::Posix).unwrap();
    let filesystem = RecordingFilesystem::file();
    let converter = PathType::new()
        .exists(true)
        .file_okay(true)
        .dir_okay(false)
        .readable(true)
        .executable(true);

    let value = converter
        .convert_with_context("bin/../tool", context(&cwd, Some(&filesystem)))
        .unwrap();

    assert_eq!(value, PathBuf::from("tool"));
    assert_eq!(filesystem.calls(), ["stat:/workspace/project/tool"]);

    let error = RecordingFilesystem {
        stat_result: Ok(FileMetadata {
            kind: FileKind::File,
            readable: true,
            writable: false,
            executable: true,
            size_bytes: Some(4),
        }),
        canonical_result: Ok("/unused".to_string()),
        calls: Mutex::new(Vec::new()),
    };
    let error = PathType::new()
        .writable(true)
        .convert_with_context("tool", context(&cwd, Some(&error)))
        .unwrap_err();
    assert!(error.to_string().contains("not writable"));
}

#[derive(Debug)]
struct MissingFilesystem {
    calls: Mutex<Vec<String>>,
}

impl FilesystemHost for MissingFilesystem {
    fn stat(&self, logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        self.calls
            .lock()
            .expect("call log lock")
            .push(format!("stat:{logical_path}"));
        Err(FilesystemHostError::NotFound)
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        self.calls
            .lock()
            .expect("call log lock")
            .push(format!("canonicalize:{logical_path}"));
        unreachable!("missing allowed paths are resolved lexically")
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        unreachable!("PathType conversion never enumerates directories")
    }
}

#[test]
fn resolution_canonicalizes_existing_paths_but_not_allowed_missing_paths() {
    let cwd = LogicalCwd::new("/workspace/project", PathFlavor::Posix).unwrap();
    let existing = RecordingFilesystem::file();
    let resolved = PathType::new()
        .resolve_path(true)
        .convert_with_context("tool", context(&cwd, Some(&existing)))
        .unwrap();
    assert_eq!(resolved, PathBuf::from("/real/tool"));
    assert_eq!(
        existing.calls(),
        [
            "stat:/workspace/project/tool",
            "canonicalize:/workspace/project/tool"
        ]
    );

    let missing = MissingFilesystem {
        calls: Mutex::new(Vec::new()),
    };
    let resolved = PathType::new()
        .resolve_path(true)
        .convert_with_context("generated/output", context(&cwd, Some(&missing)))
        .unwrap();
    assert_eq!(
        resolved,
        PathBuf::from("/workspace/project/generated/output")
    );
    assert_eq!(
        missing.calls.lock().unwrap().as_slice(),
        ["stat:/workspace/project/generated/output"]
    );
}

#[test]
fn required_missing_path_and_non_normalized_canonical_response_fail() {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    let missing = MissingFilesystem {
        calls: Mutex::new(Vec::new()),
    };
    let error = PathType::new()
        .exists(true)
        .convert_with_context("missing", context(&cwd, Some(&missing)))
        .unwrap_err();
    assert!(error.to_string().contains("does not exist"));

    let malformed = RecordingFilesystem {
        canonical_result: Ok("/real/../tool".to_string()),
        ..RecordingFilesystem::file()
    };
    let error = PathType::new()
        .resolve_path(true)
        .convert_with_context("tool", context(&cwd, Some(&malformed)))
        .unwrap_err();
    assert!(matches!(
        error,
        TypeConversionError::Click(ClickError::HostProtocolError {
            family: "Filesystem",
            operation: "canonicalize",
            ..
        })
    ));
}

#[test]
fn missing_capability_and_host_denial_remain_structured() {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    let missing_host = PathType::new()
        .convert_with_context("tool", context(&cwd, None))
        .unwrap_err();
    assert!(matches!(
        missing_host,
        TypeConversionError::Click(ClickError::UnsupportedHostOperation {
            family: "Filesystem",
            operation: "stat"
        })
    ));

    let denied = RecordingFilesystem {
        stat_result: Err(FilesystemHostError::Denied {
            stable_code: 77,
            message: "sandbox boundary".to_string(),
        }),
        canonical_result: Ok("/unused".to_string()),
        calls: Mutex::new(Vec::new()),
    };
    let error = PathType::new()
        .convert_with_context("tool", context(&cwd, Some(&denied)))
        .unwrap_err();
    assert!(matches!(
        error,
        TypeConversionError::Click(ClickError::HostDenied {
            family: "Filesystem",
            operation: "stat",
            stable_code: 77,
            ..
        })
    ));
}

#[test]
fn guarded_host_failures_keep_their_structured_identity() {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    let protocol = RecordingFilesystem {
        stat_result: Err(FilesystemHostError::ProtocolError {
            violation: "malformed stat receipt",
        }),
        canonical_result: Ok("/unused".to_string()),
        calls: Mutex::new(Vec::new()),
    };
    assert!(matches!(
        PathType::new()
            .convert_with_context("entry", context(&cwd, Some(&protocol)))
            .unwrap_err(),
        TypeConversionError::Click(ClickError::HostProtocolError {
            family: "Filesystem",
            operation: "stat",
            violation: "malformed stat receipt"
        })
    ));

    let limited = RecordingFilesystem {
        stat_result: Err(FilesystemHostError::ResponseLimitExceeded {
            actual: 9,
            maximum: 8,
        }),
        canonical_result: Ok("/unused".to_string()),
        calls: Mutex::new(Vec::new()),
    };
    assert!(matches!(
        PathType::new()
            .convert_with_context("entry", context(&cwd, Some(&limited)))
            .unwrap_err(),
        TypeConversionError::Click(ClickError::HostResponseLimitExceeded {
            family: "Filesystem",
            operation: "stat",
            actual: 9,
            maximum: 8,
            ..
        })
    ));

    let panicked = RecordingFilesystem {
        stat_result: Err(FilesystemHostError::AdapterPanicked),
        canonical_result: Ok("/unused".to_string()),
        calls: Mutex::new(Vec::new()),
    };
    assert!(matches!(
        PathType::new()
            .convert_with_context("entry", context(&cwd, Some(&panicked)))
            .unwrap_err(),
        TypeConversionError::Click(ClickError::InternalPanic { .. })
    ));

    let reentry = RecordingFilesystem {
        stat_result: Err(FilesystemHostError::ReentryDenied),
        canonical_result: Ok("/unused".to_string()),
        calls: Mutex::new(Vec::new()),
    };
    assert!(matches!(
        PathType::new()
            .convert_with_context("entry", context(&cwd, Some(&reentry)))
            .unwrap_err(),
        TypeConversionError::Click(ClickError::ReentryDenied {
            callback_family: CallbackFamily::HostStat
        })
    ));

    let cancelled = RecordingFilesystem {
        stat_result: Err(FilesystemHostError::Cancelled {
            stage: CancellationStage::AdapterGateWait,
        }),
        canonical_result: Ok("/unused".to_string()),
        calls: Mutex::new(Vec::new()),
    };
    assert!(matches!(
        PathType::new()
            .convert_with_context("entry", context(&cwd, Some(&cancelled)))
            .unwrap_err(),
        TypeConversionError::Click(ClickError::Cancelled {
            stage: CancellationStage::AdapterGateWait
        })
    ));

    let canonical_reentry = RecordingFilesystem {
        canonical_result: Err(FilesystemHostError::ReentryDenied),
        ..RecordingFilesystem::file()
    };
    assert!(matches!(
        PathType::new()
            .resolve_path(true)
            .convert_with_context("entry", context(&cwd, Some(&canonical_reentry)))
            .unwrap_err(),
        TypeConversionError::Click(ClickError::ReentryDenied {
            callback_family: CallbackFamily::HostCanonicalize
        })
    ));

    let execution_limited = RecordingFilesystem {
        stat_result: Err(FilesystemHostError::ExecutionLimitExceeded {
            actual: 3,
            maximum: 2,
        }),
        canonical_result: Ok("/unused".to_string()),
        calls: Mutex::new(Vec::new()),
    };
    assert!(matches!(
        PathType::new()
            .convert_with_context("entry", context(&cwd, Some(&execution_limited)))
            .unwrap_err(),
        TypeConversionError::Click(ClickError::ExecutionLimitExceeded {
            name: "host_calls",
            actual: 3,
            maximum: 2
        })
    ));
}

#[test]
fn directory_only_stat_kinds_are_protocol_errors() {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    for kind in [FileKind::Symlink, FileKind::Unknown] {
        let filesystem = RecordingFilesystem {
            stat_result: Ok(FileMetadata {
                kind,
                readable: true,
                writable: true,
                executable: false,
                size_bytes: None,
            }),
            canonical_result: Ok("/unused".to_string()),
            calls: Mutex::new(Vec::new()),
        };
        let error = PathType::new()
            .convert_with_context("entry", context(&cwd, Some(&filesystem)))
            .unwrap_err();
        assert!(matches!(
            error,
            TypeConversionError::Click(ClickError::HostProtocolError {
                family: "Filesystem",
                operation: "stat",
                ..
            })
        ));
    }
}

#[test]
fn not_directory_is_rejected_as_an_operation_protocol_mismatch() {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    let stat_mismatch = RecordingFilesystem {
        stat_result: Err(FilesystemHostError::NotDirectory),
        canonical_result: Ok("/unused".to_string()),
        calls: Mutex::new(Vec::new()),
    };
    let error = PathType::new()
        .convert_with_context("entry", context(&cwd, Some(&stat_mismatch)))
        .unwrap_err();
    assert!(matches!(
        error,
        TypeConversionError::Click(ClickError::HostProtocolError {
            family: "Filesystem",
            operation: "stat",
            ..
        })
    ));

    let canonical_mismatch = RecordingFilesystem {
        canonical_result: Err(FilesystemHostError::NotDirectory),
        ..RecordingFilesystem::file()
    };
    let error = PathType::new()
        .resolve_path(true)
        .convert_with_context("entry", context(&cwd, Some(&canonical_mismatch)))
        .unwrap_err();
    assert!(matches!(
        error,
        TypeConversionError::Click(ClickError::HostProtocolError {
            family: "Filesystem",
            operation: "canonicalize",
            ..
        })
    ));
}

#[test]
fn path_byte_limit_applies_before_host_calls_and_to_canonical_responses() {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    let filesystem = RecordingFilesystem::file();
    let error = PathType::new()
        .convert_with_context(
            "tool",
            TypeConversionContext::new(&cwd, Some(&filesystem), 3).unwrap(),
        )
        .unwrap_err();
    assert!(matches!(error, TypeConversionError::InvalidValue(_)));
    assert!(filesystem.calls().is_empty());

    let oversized = RecordingFilesystem {
        canonical_result: Ok("/canonical/path/is/too/long".to_string()),
        ..RecordingFilesystem::file()
    };
    let error = PathType::new()
        .resolve_path(true)
        .convert_with_context(
            "/tool",
            TypeConversionContext::new(&cwd, Some(&oversized), 16).unwrap(),
        )
        .unwrap_err();
    assert!(matches!(
        error,
        TypeConversionError::Click(ClickError::HostResponseLimitExceeded {
            family: "Filesystem",
            operation: "canonicalize",
            ..
        })
    ));
}

#[test]
fn conversion_context_rejects_invalid_path_limits() {
    let cwd = LogicalCwd::new("/workspace", PathFlavor::Posix).unwrap();
    let zero = TypeConversionContext::new(&cwd, None, 0).unwrap();
    assert!(matches!(
        PathType::new().convert_with_context("x", zero),
        Err(TypeConversionError::InvalidValue(_))
    ));
    assert!(TypeConversionContext::new(
        &cwd,
        None,
        click::host::InvocationLimits::HARD.path_bytes + 1
    )
    .is_err());
}

#[test]
fn completion_control_errors_have_stable_distinct_codes() {
    let reentry = CompletionProviderError::FilesystemReentryDenied;
    assert_eq!(
        reentry.code(),
        CompletionProviderErrorCode::FilesystemReentryDenied
    );
    assert!(reentry.to_string().contains("recursive"));

    let cancelled = CompletionProviderError::Cancelled;
    assert_eq!(cancelled.code(), CompletionProviderErrorCode::Cancelled);
    assert_eq!(cancelled.to_string(), "completion was cancelled");

    let execution = CompletionProviderError::ExecutionLimitExceeded {
        actual: 5,
        maximum: 4,
    };
    assert_eq!(
        execution.code(),
        CompletionProviderErrorCode::ExecutionLimitExceeded
    );
    assert!(execution.to_string().contains("5 > 4"));
}

#[test]
fn windows_flavor_controls_normalization_and_path_list_splitting() {
    let cwd = LogicalCwd::new(r"c:/Work/Project", PathFlavor::Windows).unwrap();
    let conversion = context(&cwd, None);
    let value = PathType::new()
        .readable(false)
        .convert_with_context(r"src/../Cargo.toml", conversion)
        .unwrap();
    assert_eq!(value, PathBuf::from(r"Cargo.toml"));
    assert_eq!(
        PathType::new().split_envvar_value_with_context(r"one;two;C:\three", conversion),
        ["one", "two", r"C:\three"]
    );
}
