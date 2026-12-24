use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::mpsc;
use std::sync::Arc;
use std::time::Duration;

use click::{
    CancellationStage, ContextGenerationId, DirectoryEntry, DirectoryListing, FileKind,
    FileMetadata, FilesystemHost, FilesystemHostError, InteractiveHost, InteractiveHostError,
    InteractiveOperationId, InteractiveRequest, InteractiveResponse, InvocationCancellation,
    InvocationHost, InvocationLimits, KeyEvent, LogicalCwd, PathFlavor, PromptDeliveryAudit,
    PromptDeliveryToken, PromptKind, TerminalProfile,
};

fn operation_id(value: u64) -> InteractiveOperationId {
    InteractiveOperationId::new(value).expect("nonzero operation ID")
}

fn generation_id() -> ContextGenerationId {
    ContextGenerationId::new(1).expect("nonzero generation ID")
}

struct ClosedResultHost;

impl InteractiveHost for ClosedResultHost {
    fn request(
        &self,
        request: &InteractiveRequest,
        delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        match request {
            InteractiveRequest::ReadBytes { .. } => {
                assert!(delivery_audit.is_none());
                Ok(InteractiveResponse::Bytes(vec![0xff, 0x00]))
            }
            InteractiveRequest::ReadLine { .. } => Ok(InteractiveResponse::Eof),
            InteractiveRequest::ReadHidden { .. } => Ok(InteractiveResponse::Interrupt),
            InteractiveRequest::ReadKey { .. } => {
                Ok(InteractiveResponse::Key(KeyEvent::Character('λ')))
            }
        }
    }
}

#[test]
fn all_interactive_operations_have_closed_bounded_results() {
    let terminal = TerminalProfile::default();
    let host = InvocationHost::none().with_interactive(Arc::new(ClosedResultHost));
    let requests = [
        InteractiveRequest::ReadBytes {
            operation_id: operation_id(1),
            maximum_response_bytes: 2,
            terminal,
            context_generation_id: generation_id(),
        },
        InteractiveRequest::ReadLine {
            operation_id: operation_id(2),
            prompt: "Line: ".to_string(),
            prompt_kind: PromptKind::Value,
            prompt_delivery_token: PromptDeliveryToken::new(2).unwrap(),
            maximum_response_bytes: 32,
            terminal,
            context_generation_id: generation_id(),
        },
        InteractiveRequest::ReadHidden {
            operation_id: operation_id(3),
            prompt: "Secret: ".to_string(),
            prompt_kind: PromptKind::Value,
            prompt_delivery_token: PromptDeliveryToken::new(3).unwrap(),
            maximum_response_bytes: 32,
            terminal,
            context_generation_id: generation_id(),
        },
        InteractiveRequest::ReadKey {
            operation_id: operation_id(4),
            prompt: None,
            prompt_kind: None,
            prompt_delivery_token: None,
            maximum_response_bytes: 4,
            terminal,
            context_generation_id: generation_id(),
        },
    ];
    assert_eq!(
        host.request_interactive(&requests[0])
            .into_result()
            .unwrap(),
        InteractiveResponse::Bytes(vec![0xff, 0x00])
    );
    assert_eq!(
        host.request_interactive(&requests[1])
            .into_result()
            .unwrap(),
        InteractiveResponse::Eof
    );
    assert_eq!(
        host.request_interactive(&requests[2])
            .into_result()
            .unwrap(),
        InteractiveResponse::Interrupt
    );
    assert_eq!(
        host.request_interactive(&requests[3])
            .into_result()
            .unwrap(),
        InteractiveResponse::Key(KeyEvent::Character('λ'))
    );
}

struct CountingHost(AtomicUsize);

impl InteractiveHost for CountingHost {
    fn request(
        &self,
        _request: &InteractiveRequest,
        _delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(InteractiveResponse::Cancelled)
    }
}

struct CancelledHost;

impl InteractiveHost for CancelledHost {
    fn request(
        &self,
        _request: &InteractiveRequest,
        _delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        Ok(InteractiveResponse::Cancelled)
    }
}

#[test]
fn cancelled_is_a_closed_result_not_an_adapter_failure() {
    let host = InvocationHost::none().with_interactive(Arc::new(CancelledHost));
    let request = InteractiveRequest::ReadBytes {
        operation_id: operation_id(5),
        maximum_response_bytes: 0,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    assert_eq!(
        host.request_interactive(&request).into_result().unwrap(),
        InteractiveResponse::Cancelled
    );
}

#[test]
fn malformed_prompt_metadata_is_rejected_before_host_entry() {
    let adapter = Arc::new(CountingHost(AtomicUsize::new(0)));
    let host = InvocationHost::none().with_interactive(adapter.clone());
    let malformed = InteractiveRequest::ReadKey {
        operation_id: operation_id(1),
        prompt: Some("Key: ".to_string()),
        prompt_kind: None,
        prompt_delivery_token: Some(PromptDeliveryToken::new(1).unwrap()),
        maximum_response_bytes: 4,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    assert!(host.request_interactive(&malformed).result().is_err());
    assert_eq!(adapter.0.load(Ordering::SeqCst), 0);
}

#[test]
fn operation_and_prompt_ids_cannot_be_reused_within_an_invocation() {
    let adapter = Arc::new(CountingHost(AtomicUsize::new(0)));
    let host = InvocationHost::none().with_interactive(adapter.clone());
    let request = InteractiveRequest::ReadLine {
        operation_id: operation_id(1),
        prompt: "Value: ".to_string(),
        prompt_kind: PromptKind::Value,
        prompt_delivery_token: PromptDeliveryToken::new(1).unwrap(),
        maximum_response_bytes: 8,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    assert_eq!(
        host.request_interactive(&request).into_result().unwrap(),
        InteractiveResponse::Cancelled
    );
    assert!(matches!(
        host.request_interactive(&request).result(),
        Err(click::ClickError::HostProtocolError { .. })
    ));
    assert_eq!(adapter.0.load(Ordering::SeqCst), 1);
}

#[test]
fn logical_paths_are_canonical_and_windows_unsafe_forms_are_rejected() {
    let posix = LogicalCwd::new("/workspace/project", PathFlavor::Posix).unwrap();
    assert_eq!(
        posix.resolve("src/../tests").unwrap().absolute_path(),
        "/workspace/project/tests"
    );

    let windows = LogicalCwd::new(r"c:\workspace\project", PathFlavor::Windows).unwrap();
    assert_eq!(windows.as_str(), r"C:\workspace\project");
    assert_eq!(
        windows.resolve(r"src\..\tests").unwrap().absolute_path(),
        r"C:\workspace\project\tests"
    );
    for unsafe_path in [
        r"C:relative",
        r"\rooted",
        r"\\?\C:\extended",
        r"\\server\share\..\escape",
        r"C:\NUL.txt",
        r"C:\data:stream",
    ] {
        assert!(LogicalCwd::new(unsafe_path, PathFlavor::Windows).is_err());
    }
}

struct MalformedFilesystem {
    truncated: bool,
}

impl FilesystemHost for MalformedFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        Ok(FileMetadata {
            kind: FileKind::File,
            readable: true,
            writable: false,
            executable: false,
            size_bytes: Some(1),
        })
    }

    fn canonicalize(&self, logical_path: &str) -> Result<String, FilesystemHostError> {
        Ok(logical_path.to_string())
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        let entries = vec![
            DirectoryEntry {
                name: "duplicate".to_string(),
                kind: FileKind::File,
            },
            DirectoryEntry {
                name: "duplicate".to_string(),
                kind: FileKind::Unknown,
            },
        ];
        Ok(if self.truncated {
            DirectoryListing::truncated(entries)
        } else {
            DirectoryListing::complete(entries)
        })
    }
}

#[test]
fn guarded_filesystem_rejects_truncated_and_duplicate_listings() {
    for truncated in [false, true] {
        let host =
            InvocationHost::none().with_filesystem(Arc::new(MalformedFilesystem { truncated }));
        assert!(matches!(
            host.filesystem().unwrap().read_dir("/workspace"),
            Err(FilesystemHostError::ProtocolError { .. })
        ));
    }
}

struct PanickingFilesystem;

impl FilesystemHost for PanickingFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        panic!("filesystem panic must remain contained")
    }

    fn canonicalize(&self, _logical_path: &str) -> Result<String, FilesystemHostError> {
        unreachable!()
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        unreachable!()
    }
}

#[test]
fn filesystem_panic_is_contained_by_the_adapter_owner() {
    let host = InvocationHost::none().with_filesystem(Arc::new(PanickingFilesystem));
    assert_eq!(
        host.filesystem().unwrap().stat("/workspace"),
        Err(FilesystemHostError::AdapterPanicked)
    );
}

struct CanonicalResponseHost(&'static str);

impl FilesystemHost for CanonicalResponseHost {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        unreachable!()
    }

    fn canonicalize(&self, _logical_path: &str) -> Result<String, FilesystemHostError> {
        Ok(self.0.to_string())
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        unreachable!()
    }
}

#[test]
fn canonicalize_rejects_relative_wrong_flavor_and_non_normalized_responses() {
    for malformed in ["relative", r"C:\wrong", "/workspace/../escape"] {
        let host =
            InvocationHost::none().with_filesystem(Arc::new(CanonicalResponseHost(malformed)));
        assert!(matches!(
            host.filesystem().unwrap().canonicalize("/workspace"),
            Err(FilesystemHostError::ProtocolError { .. })
        ));
    }
}

struct CancellingCanonicalHost {
    cancellation: InvocationCancellation,
    response: &'static str,
}

impl FilesystemHost for CancellingCanonicalHost {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        unreachable!()
    }

    fn canonicalize(&self, _logical_path: &str) -> Result<String, FilesystemHostError> {
        self.cancellation.cancel();
        Ok(self.response.to_string())
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        unreachable!()
    }
}

#[test]
fn filesystem_cancellation_only_replaces_a_valid_success() {
    for (response, expected) in [
        (
            "relative",
            FilesystemHostError::ProtocolError {
                violation: "canonicalize returned a relative or wrong-flavor path",
            },
        ),
        (
            "/workspace",
            FilesystemHostError::Cancelled {
                stage: CancellationStage::AfterHost,
            },
        ),
    ] {
        let cancellation = InvocationCancellation::default();
        let host = InvocationHost::none()
            .with_filesystem(Arc::new(CancellingCanonicalHost {
                cancellation: cancellation.clone(),
                response,
            }))
            .begin_invocation(InvocationLimits::default(), cancellation);
        assert_eq!(
            host.filesystem().unwrap().canonicalize("/workspace"),
            Err(expected)
        );
    }
}

struct CountingFilesystem(AtomicUsize);

impl FilesystemHost for CountingFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Ok(FileMetadata {
            kind: FileKind::File,
            readable: true,
            writable: false,
            executable: false,
            size_bytes: None,
        })
    }

    fn canonicalize(&self, _logical_path: &str) -> Result<String, FilesystemHostError> {
        unreachable!()
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        unreachable!()
    }
}

#[test]
fn filesystem_pre_host_cancellation_is_typed_and_skips_dispatch() {
    let adapter = Arc::new(CountingFilesystem(AtomicUsize::new(0)));
    let cancellation = InvocationCancellation::default();
    cancellation.cancel();
    let host = InvocationHost::none()
        .with_filesystem(adapter.clone())
        .begin_invocation(InvocationLimits::default(), cancellation);
    assert_eq!(
        host.filesystem().unwrap().stat("/workspace"),
        Err(FilesystemHostError::Cancelled {
            stage: CancellationStage::BeforeHost,
        })
    );
    assert_eq!(adapter.0.load(Ordering::SeqCst), 0);
}

struct UnorderedFilesystem;

impl FilesystemHost for UnorderedFilesystem {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        unreachable!()
    }

    fn canonicalize(&self, _logical_path: &str) -> Result<String, FilesystemHostError> {
        unreachable!()
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        Ok(DirectoryListing::complete(vec![
            DirectoryEntry {
                name: "zeta".to_string(),
                kind: FileKind::File,
            },
            DirectoryEntry {
                name: "alpha".to_string(),
                kind: FileKind::Directory,
            },
        ]))
    }
}

#[test]
fn guarded_filesystem_canonicalizes_directory_order() {
    let host = InvocationHost::none().with_filesystem(Arc::new(UnorderedFilesystem));
    let listing = host.filesystem().unwrap().read_dir("/workspace").unwrap();
    assert_eq!(listing.entries()[0].name, "alpha");
    assert_eq!(listing.entries()[1].name, "zeta");
}

#[test]
fn invocation_specific_filesystem_limits_are_not_silent_truncation() {
    let base = InvocationHost::none().with_filesystem(Arc::new(UnorderedFilesystem));
    let limits = InvocationLimits {
        directory_bytes: 3,
        ..InvocationLimits::default()
    };
    let host = base.begin_invocation(limits, InvocationCancellation::default());
    assert!(matches!(
        host.filesystem().unwrap().read_dir("/workspace"),
        Err(FilesystemHostError::ResponseLimitExceeded {
            actual: 9,
            maximum: 3
        })
    ));
}

struct NotDirectoryHost;

impl FilesystemHost for NotDirectoryHost {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        Err(FilesystemHostError::NotDirectory)
    }

    fn canonicalize(&self, _logical_path: &str) -> Result<String, FilesystemHostError> {
        Err(FilesystemHostError::NotDirectory)
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        Err(FilesystemHostError::NotDirectory)
    }
}

#[test]
fn not_directory_is_valid_only_for_read_dir() {
    let host = InvocationHost::none().with_filesystem(Arc::new(NotDirectoryHost));
    let filesystem = host.filesystem().unwrap();
    assert!(matches!(
        filesystem.stat("/workspace"),
        Err(FilesystemHostError::ProtocolError { .. })
    ));
    assert!(matches!(
        filesystem.canonicalize("/workspace"),
        Err(FilesystemHostError::ProtocolError { .. })
    ));
    assert_eq!(
        filesystem.read_dir("/workspace"),
        Err(FilesystemHostError::NotDirectory)
    );
}

struct ConcurrentInteractiveHost {
    active: AtomicUsize,
    maximum: AtomicUsize,
}

struct ConcurrentFilesystemHost {
    active: AtomicUsize,
    maximum: AtomicUsize,
}

impl FilesystemHost for ConcurrentFilesystemHost {
    fn stat(&self, _logical_path: &str) -> Result<FileMetadata, FilesystemHostError> {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.maximum.fetch_max(active, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(5));
        self.active.fetch_sub(1, Ordering::SeqCst);
        Ok(FileMetadata {
            kind: FileKind::File,
            readable: true,
            writable: false,
            executable: false,
            size_bytes: None,
        })
    }

    fn canonicalize(&self, _logical_path: &str) -> Result<String, FilesystemHostError> {
        unreachable!()
    }

    fn read_dir(&self, _logical_path: &str) -> Result<DirectoryListing, FilesystemHostError> {
        unreachable!()
    }
}

#[test]
fn distinct_invocation_hosts_serialize_one_filesystem_adapter() {
    let adapter = Arc::new(ConcurrentFilesystemHost {
        active: AtomicUsize::new(0),
        maximum: AtomicUsize::new(0),
    });
    std::thread::scope(|scope| {
        for _ in 0..8 {
            let host = InvocationHost::none().with_filesystem(adapter.clone());
            scope.spawn(move || {
                host.filesystem().unwrap().stat("/workspace").unwrap();
            });
        }
    });
    assert_eq!(adapter.maximum.load(Ordering::SeqCst), 1);
}

impl InteractiveHost for ConcurrentInteractiveHost {
    fn request(
        &self,
        _request: &InteractiveRequest,
        _delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        let active = self.active.fetch_add(1, Ordering::SeqCst) + 1;
        self.maximum.fetch_max(active, Ordering::SeqCst);
        std::thread::sleep(Duration::from_millis(5));
        self.active.fetch_sub(1, Ordering::SeqCst);
        Ok(InteractiveResponse::Eof)
    }
}

#[test]
fn cloned_invocation_hosts_serialize_one_interactive_adapter() {
    let adapter = Arc::new(ConcurrentInteractiveHost {
        active: AtomicUsize::new(0),
        maximum: AtomicUsize::new(0),
    });
    std::thread::scope(|scope| {
        for id in 1..=8 {
            let host = InvocationHost::none().with_interactive(adapter.clone());
            scope.spawn(move || {
                let request = InteractiveRequest::ReadBytes {
                    operation_id: operation_id(id),
                    maximum_response_bytes: 1,
                    terminal: TerminalProfile::default(),
                    context_generation_id: generation_id(),
                };
                assert!(host.request_interactive(&request).result().is_ok());
            });
        }
    });
    assert_eq!(adapter.maximum.load(Ordering::SeqCst), 1);
}

struct BlockingInteractiveHost {
    entered: mpsc::Sender<()>,
    release: std::sync::Mutex<mpsc::Receiver<()>>,
    calls: AtomicUsize,
}

impl InteractiveHost for BlockingInteractiveHost {
    fn request(
        &self,
        _request: &InteractiveRequest,
        _delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        if self.calls.fetch_add(1, Ordering::SeqCst) == 0 {
            self.entered.send(()).unwrap();
            self.release.lock().unwrap().recv().unwrap();
        }
        Ok(InteractiveResponse::Eof)
    }
}

#[test]
fn cancelled_gate_waiter_never_enters_the_adapter() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let adapter = Arc::new(BlockingInteractiveHost {
        entered: entered_tx,
        release: std::sync::Mutex::new(release_rx),
        calls: AtomicUsize::new(0),
    });
    let base = InvocationHost::none().with_interactive(adapter.clone());
    let first = base.begin_invocation(
        InvocationLimits::default(),
        InvocationCancellation::default(),
    );
    let cancellation = InvocationCancellation::default();
    let second = base.begin_invocation(InvocationLimits::default(), cancellation.clone());
    let request = || InteractiveRequest::ReadBytes {
        operation_id: operation_id(1),
        maximum_response_bytes: 1,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    std::thread::scope(|scope| {
        let first_thread = scope.spawn(|| first.request_interactive(&request()));
        entered_rx.recv().unwrap();
        let second_thread = scope.spawn(|| second.request_interactive(&request()));
        std::thread::sleep(Duration::from_millis(5));
        cancellation.cancel();
        let second_exchange = second_thread.join().unwrap();
        assert!(matches!(
            second_exchange.into_result(),
            Err(click::ClickError::Cancelled {
                stage: CancellationStage::AdapterGateWait,
            })
        ));
        release_tx.send(()).unwrap();
        assert!(first_thread.join().unwrap().result().is_ok());
    });
    assert_eq!(adapter.calls.load(Ordering::SeqCst), 1);
}

#[test]
fn cancellation_observed_after_callback_discards_its_success() {
    let (entered_tx, entered_rx) = mpsc::channel();
    let (release_tx, release_rx) = mpsc::channel();
    let adapter = Arc::new(BlockingInteractiveHost {
        entered: entered_tx,
        release: std::sync::Mutex::new(release_rx),
        calls: AtomicUsize::new(0),
    });
    let cancellation = InvocationCancellation::default();
    let host = InvocationHost::none()
        .with_interactive(adapter)
        .begin_invocation(InvocationLimits::default(), cancellation.clone());
    let request = InteractiveRequest::ReadBytes {
        operation_id: operation_id(1),
        maximum_response_bytes: 1,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    std::thread::scope(|scope| {
        let worker = scope.spawn(|| host.request_interactive(&request));
        entered_rx.recv().unwrap();
        cancellation.cancel();
        release_tx.send(()).unwrap();
        assert!(matches!(
            worker.join().unwrap().into_result(),
            Err(click::ClickError::Cancelled {
                stage: CancellationStage::AfterHost,
            })
        ));
    });
}

#[derive(Clone, Copy)]
enum CancellingFailure {
    Error,
    Mismatched,
    Panic,
}

struct CancellingFailureHost {
    cancellation: InvocationCancellation,
    failure: CancellingFailure,
}

impl InteractiveHost for CancellingFailureHost {
    fn request(
        &self,
        _request: &InteractiveRequest,
        _delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        self.cancellation.cancel();
        match self.failure {
            CancellingFailure::Error => Err(InteractiveHostError::Denied {
                stable_code: 7,
                message: "denied".to_string(),
            }),
            CancellingFailure::Mismatched => Ok(InteractiveResponse::Line("wrong".to_string())),
            CancellingFailure::Panic => panic!("panic raced cancellation"),
        }
    }
}

#[test]
fn cancellation_does_not_hide_error_panic_or_malformed_response() {
    for failure in [
        CancellingFailure::Error,
        CancellingFailure::Mismatched,
        CancellingFailure::Panic,
    ] {
        let cancellation = InvocationCancellation::default();
        let host = InvocationHost::none()
            .with_interactive(Arc::new(CancellingFailureHost {
                cancellation: cancellation.clone(),
                failure,
            }))
            .begin_invocation(InvocationLimits::default(), cancellation);
        let request = InteractiveRequest::ReadBytes {
            operation_id: operation_id(1),
            maximum_response_bytes: 1,
            terminal: TerminalProfile::default(),
            context_generation_id: generation_id(),
        };
        let exchange = host.request_interactive(&request);
        match failure {
            CancellingFailure::Error => assert!(matches!(
                exchange.result(),
                Err(click::ClickError::HostDenied { .. })
            )),
            CancellingFailure::Mismatched => assert!(matches!(
                exchange.result(),
                Err(click::ClickError::HostProtocolError { .. })
            )),
            CancellingFailure::Panic => assert!(matches!(
                exchange.result(),
                Err(click::ClickError::InternalPanic { .. })
            )),
        }
    }
}

#[test]
fn host_call_exhaustion_is_an_execution_limit() {
    let adapter = Arc::new(CountingHost(AtomicUsize::new(0)));
    let limits = InvocationLimits {
        host_calls: 0,
        ..InvocationLimits::default()
    };
    let host = InvocationHost::none()
        .with_interactive(adapter.clone())
        .begin_invocation(limits, InvocationCancellation::default());
    let request = InteractiveRequest::ReadBytes {
        operation_id: operation_id(1),
        maximum_response_bytes: 1,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    assert!(matches!(
        host.request_interactive(&request).result(),
        Err(click::ClickError::ExecutionLimitExceeded {
            name: "host_calls",
            ..
        })
    ));
    assert_eq!(adapter.0.load(Ordering::SeqCst), 0);
}

struct ReenteringInteractiveHost {
    invocation_host: std::sync::Mutex<Option<InvocationHost>>,
    denied: AtomicUsize,
}

impl InteractiveHost for ReenteringInteractiveHost {
    fn request(
        &self,
        request: &InteractiveRequest,
        _delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        if request.operation_id().get() == 1 {
            let nested = InteractiveRequest::ReadBytes {
                operation_id: operation_id(2),
                maximum_response_bytes: 1,
                terminal: TerminalProfile::default(),
                context_generation_id: generation_id(),
            };
            let nested = self
                .invocation_host
                .lock()
                .unwrap()
                .as_ref()
                .unwrap()
                .request_interactive(&nested);
            if matches!(
                nested.result(),
                Err(click::ClickError::HostProtocolError { .. })
            ) {
                self.denied.store(1, Ordering::SeqCst);
            }
        }
        Ok(InteractiveResponse::Eof)
    }
}

#[test]
fn recursive_same_adapter_entry_is_denied_before_the_gate() {
    let adapter = Arc::new(ReenteringInteractiveHost {
        invocation_host: std::sync::Mutex::new(None),
        denied: AtomicUsize::new(0),
    });
    let host = InvocationHost::none().with_interactive(adapter.clone());
    *adapter.invocation_host.lock().unwrap() = Some(host.clone());
    let request = InteractiveRequest::ReadBytes {
        operation_id: operation_id(1),
        maximum_response_bytes: 1,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    assert!(host.request_interactive(&request).result().is_ok());
    assert_eq!(adapter.denied.load(Ordering::SeqCst), 1);
}

struct PanickingInteractiveHost;

impl InteractiveHost for PanickingInteractiveHost {
    fn request(
        &self,
        _request: &InteractiveRequest,
        _delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        panic!("must remain contained")
    }
}

#[test]
fn interactive_panic_is_contained_as_internal_panic() {
    let host = InvocationHost::none().with_interactive(Arc::new(PanickingInteractiveHost));
    let request = InteractiveRequest::ReadLine {
        operation_id: operation_id(1),
        prompt: "Secret: ".to_string(),
        prompt_kind: PromptKind::Value,
        prompt_delivery_token: PromptDeliveryToken::new(1).unwrap(),
        maximum_response_bytes: 32,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    let exchange = host.request_interactive(&request);
    assert!(matches!(
        exchange.result(),
        Err(click::ClickError::InternalPanic { .. })
    ));
    assert!(!exchange.delivery().was_displayed());
}

#[derive(Clone, Copy)]
enum PrefixFailure {
    Error,
    Mismatched,
    Oversized,
    Panic,
}

struct PrefixFailureHost(PrefixFailure);

impl InteractiveHost for PrefixFailureHost {
    fn request(
        &self,
        request: &InteractiveRequest,
        delivery_audit: Option<&PromptDeliveryAudit>,
    ) -> Result<InteractiveResponse, InteractiveHostError> {
        let audit = delivery_audit.unwrap();
        audit
            .report_prefix(request.prompt_delivery_token().unwrap(), 2)
            .unwrap();
        match self.0 {
            PrefixFailure::Error => Err(InteractiveHostError::Denied {
                stable_code: 7,
                message: "denied".to_string(),
            }),
            PrefixFailure::Mismatched => Ok(InteractiveResponse::Hidden("secret".to_string())),
            PrefixFailure::Oversized => Ok(InteractiveResponse::Line("oversized".to_string())),
            PrefixFailure::Panic => panic!("panic after prefix"),
        }
    }
}

#[test]
fn delivered_prefix_survives_every_later_failure_class() {
    for failure in [
        PrefixFailure::Error,
        PrefixFailure::Mismatched,
        PrefixFailure::Oversized,
        PrefixFailure::Panic,
    ] {
        let host = InvocationHost::none().with_interactive(Arc::new(PrefixFailureHost(failure)));
        let request = InteractiveRequest::ReadLine {
            operation_id: operation_id(1),
            prompt: "Prompt".to_string(),
            prompt_kind: PromptKind::Value,
            prompt_delivery_token: PromptDeliveryToken::new(1).unwrap(),
            maximum_response_bytes: 3,
            terminal: TerminalProfile::default(),
            context_generation_id: generation_id(),
        };
        let exchange = host.request_interactive(&request);
        assert!(exchange.result().is_err());
        assert_eq!(exchange.delivery().confirmed_prefix_bytes(), 2);
    }
}

#[test]
fn terminal_dimensions_are_checked_before_host_entry() {
    let adapter = Arc::new(CountingHost(AtomicUsize::new(0)));
    let host = InvocationHost::none().with_interactive(adapter.clone());
    let terminal = TerminalProfile {
        width_columns: 0,
        ..TerminalProfile::default()
    };
    let request = InteractiveRequest::ReadBytes {
        operation_id: operation_id(1),
        maximum_response_bytes: 1,
        terminal,
        context_generation_id: generation_id(),
    };
    assert!(host.request_interactive(&request).result().is_err());
    assert_eq!(adapter.0.load(Ordering::SeqCst), 0);
}

#[test]
fn pre_cancel_and_lower_interactive_limits_are_checked_before_host_entry() {
    let adapter = Arc::new(CountingHost(AtomicUsize::new(0)));
    let base = InvocationHost::none().with_interactive(adapter.clone());
    let cancellation = InvocationCancellation::default();
    cancellation.cancel();
    let cancelled = base.begin_invocation(InvocationLimits::default(), cancellation);
    let request = InteractiveRequest::ReadBytes {
        operation_id: operation_id(1),
        maximum_response_bytes: 1,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    assert!(matches!(
        cancelled.request_interactive(&request).into_result(),
        Err(click::ClickError::Cancelled {
            stage: CancellationStage::BeforeHost,
        })
    ));

    let limits = InvocationLimits {
        raw_read_bytes: 1,
        terminal_dimension: 40,
        ..InvocationLimits::default()
    };
    let limited = base.begin_invocation(limits, InvocationCancellation::default());
    let over_response = InteractiveRequest::ReadBytes {
        operation_id: operation_id(2),
        maximum_response_bytes: 2,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    assert!(limited
        .request_interactive(&over_response)
        .result()
        .is_err());
    let over_terminal = InteractiveRequest::ReadBytes {
        operation_id: operation_id(3),
        maximum_response_bytes: 1,
        terminal: TerminalProfile::default(),
        context_generation_id: generation_id(),
    };
    assert!(limited
        .request_interactive(&over_terminal)
        .result()
        .is_err());
    assert_eq!(adapter.0.load(Ordering::SeqCst), 0);
}
