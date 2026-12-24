//! Process-independent, ordered invocation output.

use std::cell::RefCell;
use std::rc::Rc;

/// The logical stream targeted by an output event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutputStream {
    /// Standard output.
    Stdout,
    /// Standard error.
    Stderr,
}

/// The subsystem that produced an output event.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum OutputOrigin {
    /// Click's parser or invocation engine.
    Click,
    /// An application command callback.
    CommandCallback,
    /// Echo produced by an explicit interactive host.
    InteractiveEcho,
    /// Bytes supplied by an external renderer.
    ExternalRenderer,
}

/// One immutable event in the authoritative output sequence.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct OutputEvent {
    sequence: u64,
    stream: OutputStream,
    bytes: Vec<u8>,
    flush_after: bool,
    delivered_prefix_bytes: u64,
    origin: OutputOrigin,
}

impl OutputEvent {
    pub(crate) fn external_renderer(sequence: u64, stream: OutputStream, bytes: Vec<u8>) -> Self {
        Self {
            sequence,
            stream,
            bytes,
            flush_after: false,
            delivered_prefix_bytes: 0,
            origin: OutputOrigin::ExternalRenderer,
        }
    }

    /// Zero-based sequence number assigned when the output tape is read.
    pub fn sequence(&self) -> u64 {
        self.sequence
    }

    /// Logical output stream.
    pub fn stream(&self) -> OutputStream {
        self.stream
    }

    /// Exact event bytes.
    pub fn bytes(&self) -> &[u8] {
        &self.bytes
    }

    /// Whether an ambient replay adapter should flush after this event.
    pub fn flush_after(&self) -> bool {
        self.flush_after
    }

    /// Prefix already delivered synchronously by an interactive host.
    pub fn delivered_prefix_bytes(&self) -> u64 {
        self.delivered_prefix_bytes
    }

    /// Event producer.
    pub fn origin(&self) -> OutputOrigin {
        self.origin
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
struct PendingOutputEvent {
    order: u64,
    prompt_reservation_id: Option<u64>,
    stream: OutputStream,
    bytes: Vec<u8>,
    flush_after: bool,
    delivered_prefix_bytes: u64,
    origin: OutputOrigin,
}

#[derive(Debug)]
struct OutputState {
    committed: Vec<PendingOutputEvent>,
    transactions: Vec<Vec<PendingOutputEvent>>,
    maximum_events: u64,
    maximum_bytes: u64,
    staged_events: u64,
    staged_bytes: u64,
    limit_exceeded: Option<OutputLimitExceeded>,
    next_order: u64,
    next_prompt_reservation_id: u64,
}

impl Default for OutputState {
    fn default() -> Self {
        Self {
            committed: Vec::new(),
            transactions: Vec::new(),
            maximum_events: u64::MAX,
            maximum_bytes: u64::MAX,
            staged_events: 0,
            staged_bytes: 0,
            limit_exceeded: None,
            next_order: 0,
            next_prompt_reservation_id: 1,
        }
    }
}

/// An output write rejected before any partial event was staged.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct OutputLimitExceeded {
    /// Event count that would have resulted from the write.
    pub attempted_events: u64,
    /// Aggregate byte count that would have resulted from the write.
    pub attempted_bytes: u64,
    /// Configured maximum event count.
    pub maximum_events: u64,
    /// Configured maximum byte count.
    pub maximum_bytes: u64,
}

/// Invocation-local output recorder.
///
/// The `Rc<RefCell<_>>` representation deliberately makes this type
/// thread-confined. Finished command graphs remain shareable, while each
/// invocation receives a distinct recorder.
#[derive(Debug, Clone, Default)]
pub struct OutputRecorder {
    state: Rc<RefCell<OutputState>>,
}

impl OutputRecorder {
    /// Create an empty output tape.
    pub fn new() -> Self {
        Self::default()
    }

    /// Create an empty tape with finite write limits.
    pub fn with_limits(maximum_events: u64, maximum_bytes: u64) -> Self {
        Self {
            state: Rc::new(RefCell::new(OutputState {
                maximum_events,
                maximum_bytes,
                ..OutputState::default()
            })),
        }
    }

    /// Stage or commit one exact output event.
    pub fn write(&self, stream: OutputStream, bytes: impl Into<Vec<u8>>, origin: OutputOrigin) {
        let _ = self.try_write(stream, bytes, origin);
    }

    /// Fallibly stage or commit one exact output event.
    ///
    /// After the first limit failure, this recorder is poisoned: every later
    /// fallible write returns that same failure and stages no event.
    pub fn try_write(
        &self,
        stream: OutputStream,
        bytes: impl Into<Vec<u8>>,
        origin: OutputOrigin,
    ) -> Result<(), OutputLimitExceeded> {
        self.try_write_with_metadata(stream, bytes, origin, false, 0)
    }

    /// Stage or commit one output event with replay metadata.
    pub fn write_with_metadata(
        &self,
        stream: OutputStream,
        bytes: impl Into<Vec<u8>>,
        origin: OutputOrigin,
        flush_after: bool,
        delivered_prefix_bytes: u64,
    ) {
        let _ = self.try_write_with_metadata(
            stream,
            bytes,
            origin,
            flush_after,
            delivered_prefix_bytes,
        );
    }

    /// Fallibly stage or commit one output event with replay metadata.
    ///
    /// The first returned limit error is retained as the recorder's stable
    /// failure receipt. Every later write returns that same value without
    /// staging output.
    pub fn try_write_with_metadata(
        &self,
        stream: OutputStream,
        bytes: impl Into<Vec<u8>>,
        origin: OutputOrigin,
        flush_after: bool,
        delivered_prefix_bytes: u64,
    ) -> Result<(), OutputLimitExceeded> {
        if let Some(error) = self.state.borrow().limit_exceeded {
            return Err(error);
        }
        let bytes = bytes.into();
        let event_bytes = bytes.len() as u64;
        if delivered_prefix_bytes > event_bytes {
            let mut state = self.state.borrow_mut();
            let error = OutputLimitExceeded {
                attempted_events: state.staged_events.saturating_add(1),
                attempted_bytes: delivered_prefix_bytes,
                maximum_events: state.maximum_events,
                maximum_bytes: event_bytes,
            };
            state.limit_exceeded.get_or_insert(error);
            return Err(error);
        }
        let mut state = self.state.borrow_mut();
        let order = state.next_order;
        state.next_order = state.next_order.saturating_add(1);
        let event = PendingOutputEvent {
            order,
            prompt_reservation_id: None,
            stream,
            bytes,
            flush_after,
            delivered_prefix_bytes,
            origin,
        };
        if let Some(error) = state.limit_exceeded {
            return Err(error);
        }
        let attempted_events = state.staged_events.saturating_add(1);
        let attempted_bytes = state.staged_bytes.saturating_add(event_bytes);
        if attempted_events > state.maximum_events || attempted_bytes > state.maximum_bytes {
            let error = OutputLimitExceeded {
                attempted_events,
                attempted_bytes,
                maximum_events: state.maximum_events,
                maximum_bytes: state.maximum_bytes,
            };
            state.limit_exceeded = Some(error);
            return Err(error);
        }
        state.staged_events = attempted_events;
        state.staged_bytes = attempted_bytes;
        if let Some(transaction) = state.transactions.last_mut() {
            transaction.push(event);
        } else {
            state.committed.push(event);
        }
        Ok(())
    }

    /// Reserve a complete prompt event before dispatching its host operation.
    pub(crate) fn reserve_interactive_prompt(
        &self,
        bytes: Vec<u8>,
    ) -> Result<InteractivePromptReservation, OutputLimitExceeded> {
        if let Some(error) = self.state.borrow().limit_exceeded {
            return Err(error);
        }
        let mut state = self.state.borrow_mut();
        let attempted_events = state.staged_events.saturating_add(1);
        let attempted_bytes = state.staged_bytes.saturating_add(bytes.len() as u64);
        if attempted_events > state.maximum_events || attempted_bytes > state.maximum_bytes {
            let error = OutputLimitExceeded {
                attempted_events,
                attempted_bytes,
                maximum_events: state.maximum_events,
                maximum_bytes: state.maximum_bytes,
            };
            state.limit_exceeded = Some(error);
            return Err(error);
        }
        let reservation_id = state.next_prompt_reservation_id;
        state.next_prompt_reservation_id = reservation_id.saturating_add(1);
        let order = state.next_order;
        state.next_order = order.saturating_add(1);
        let event = PendingOutputEvent {
            order,
            prompt_reservation_id: Some(reservation_id),
            stream: OutputStream::Stdout,
            bytes,
            flush_after: true,
            delivered_prefix_bytes: 0,
            origin: OutputOrigin::InteractiveEcho,
        };
        state.staged_events = attempted_events;
        state.staged_bytes = attempted_bytes;
        if let Some(transaction) = state.transactions.last_mut() {
            transaction.push(event);
        } else {
            state.committed.push(event);
        }
        Ok(InteractivePromptReservation {
            recorder: self.clone(),
            reservation_id,
            active: true,
        })
    }

    /// Begin a nested output transaction.
    ///
    /// Dropping the returned guard rolls the transaction back. Call
    /// [`OutputTransaction::commit`] only after the enclosing operation has
    /// succeeded.
    pub fn begin_transaction(&self) -> OutputTransaction {
        self.state.borrow_mut().transactions.push(Vec::new());
        OutputTransaction {
            recorder: self.clone(),
            active: true,
        }
    }

    /// Return the immutable public event sequence.
    pub fn events(&self) -> Vec<OutputEvent> {
        let state = self.state.borrow();
        let mut committed: Vec<_> = state.committed.iter().collect();
        committed.sort_by_key(|event| event.order);
        committed
            .into_iter()
            .enumerate()
            .map(|(sequence, event)| OutputEvent {
                sequence: sequence as u64,
                stream: event.stream,
                bytes: event.bytes.clone(),
                flush_after: event.flush_after,
                delivered_prefix_bytes: event.delivered_prefix_bytes,
                origin: event.origin,
            })
            .collect()
    }

    /// Concatenate all committed bytes written to one stream.
    pub fn stream_bytes(&self, stream: OutputStream) -> Vec<u8> {
        let state = self.state.borrow();
        let mut committed: Vec<_> = state.committed.iter().collect();
        committed.sort_by_key(|event| event.order);
        committed
            .into_iter()
            .filter(|event| event.stream == stream)
            .flat_map(|event| event.bytes.iter().copied())
            .collect()
    }

    /// Concatenate committed bytes in event order across both streams.
    pub fn combined_bytes(&self) -> Vec<u8> {
        let state = self.state.borrow();
        let mut committed: Vec<_> = state.committed.iter().collect();
        committed.sort_by_key(|event| event.order);
        committed
            .into_iter()
            .flat_map(|event| event.bytes.iter().copied())
            .collect()
    }

    /// Return the first output limit failure, if a write was rejected.
    pub fn limit_exceeded(&self) -> Option<OutputLimitExceeded> {
        self.state.borrow().limit_exceeded
    }
}

/// A fully budgeted prompt event awaiting a synchronous host delivery receipt.
pub(crate) struct InteractivePromptReservation {
    recorder: OutputRecorder,
    reservation_id: u64,
    active: bool,
}

impl InteractivePromptReservation {
    /// Record the exact delivered prefix. Any externally visible prefix promotes
    /// the complete event to invocation-root ownership so callback rollback
    /// cannot erase bytes already observed by the user.
    pub(crate) fn finish(mut self, delivered_prefix_bytes: u64) -> Result<(), OutputLimitExceeded> {
        let mut state = self.recorder.state.borrow_mut();
        let staged_events = state.staged_events;
        let maximum_events = state.maximum_events;
        let mut found = None;
        for (transaction_index, transaction) in state.transactions.iter_mut().enumerate().rev() {
            if let Some(event_index) = transaction
                .iter()
                .position(|event| event.prompt_reservation_id == Some(self.reservation_id))
            {
                let event = &mut transaction[event_index];
                if delivered_prefix_bytes > event.bytes.len() as u64 {
                    return Err(OutputLimitExceeded {
                        attempted_events: staged_events,
                        attempted_bytes: delivered_prefix_bytes,
                        maximum_events,
                        maximum_bytes: event.bytes.len() as u64,
                    });
                }
                event.delivered_prefix_bytes = delivered_prefix_bytes;
                found = Some((transaction_index, event_index));
                break;
            }
        }
        if let Some((transaction_index, event_index)) = found {
            if delivered_prefix_bytes > 0 {
                let event = state.transactions[transaction_index].remove(event_index);
                state.committed.push(event);
            }
        } else if let Some(event) = state
            .committed
            .iter_mut()
            .find(|event| event.prompt_reservation_id == Some(self.reservation_id))
        {
            if delivered_prefix_bytes > event.bytes.len() as u64 {
                return Err(OutputLimitExceeded {
                    attempted_events: staged_events,
                    attempted_bytes: delivered_prefix_bytes,
                    maximum_events,
                    maximum_bytes: event.bytes.len() as u64,
                });
            }
            event.delivered_prefix_bytes = delivered_prefix_bytes;
        } else {
            return Err(OutputLimitExceeded {
                attempted_events: state.staged_events,
                attempted_bytes: delivered_prefix_bytes,
                maximum_events: state.maximum_events,
                maximum_bytes: state.maximum_bytes,
            });
        }
        self.active = false;
        Ok(())
    }
}

impl Drop for InteractivePromptReservation {
    fn drop(&mut self) {
        if !self.active {
            return;
        }
        let mut state = self.recorder.state.borrow_mut();
        for transaction in state.transactions.iter_mut().rev() {
            if let Some(index) = transaction
                .iter()
                .position(|event| event.prompt_reservation_id == Some(self.reservation_id))
            {
                let event = transaction.remove(index);
                state.staged_events = state.staged_events.saturating_sub(1);
                state.staged_bytes = state.staged_bytes.saturating_sub(event.bytes.len() as u64);
                return;
            }
        }
    }
}

/// RAII output transaction.
pub struct OutputTransaction {
    recorder: OutputRecorder,
    active: bool,
}

impl OutputTransaction {
    /// Commit this transaction into its parent transaction or the root tape.
    pub fn commit(mut self) {
        let mut state = self.recorder.state.borrow_mut();
        let events = state
            .transactions
            .pop()
            .expect("output transactions must be closed in stack order");
        if let Some(parent) = state.transactions.last_mut() {
            parent.extend(events);
        } else {
            state.committed.extend(events);
        }
        self.active = false;
    }

    /// Explicitly roll back this transaction.
    pub fn rollback(mut self) {
        self.rollback_inner();
    }

    fn rollback_inner(&mut self) {
        if self.active {
            let mut state = self.recorder.state.borrow_mut();
            let discarded = state
                .transactions
                .pop()
                .expect("output transactions must be closed in stack order");
            state.staged_events = state.staged_events.saturating_sub(discarded.len() as u64);
            state.staged_bytes = state.staged_bytes.saturating_sub(
                discarded
                    .iter()
                    .map(|event| event.bytes.len() as u64)
                    .sum::<u64>(),
            );
            self.active = false;
        }
    }
}

impl Drop for OutputTransaction {
    fn drop(&mut self) {
        self.rollback_inner();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn preserves_event_and_stream_order() {
        let output = OutputRecorder::new();
        output.write(OutputStream::Stdout, b"one".to_vec(), OutputOrigin::Click);
        output.write(
            OutputStream::Stderr,
            b"two".to_vec(),
            OutputOrigin::CommandCallback,
        );
        output.write(
            OutputStream::Stdout,
            b"three".to_vec(),
            OutputOrigin::CommandCallback,
        );

        let events = output.events();
        assert_eq!(events.len(), 3);
        assert_eq!(events[0].sequence(), 0);
        assert_eq!(events[1].stream(), OutputStream::Stderr);
        assert_eq!(output.stream_bytes(OutputStream::Stdout), b"onethree");
        assert_eq!(output.stream_bytes(OutputStream::Stderr), b"two");
        assert_eq!(output.combined_bytes(), b"onetwothree");
    }

    #[test]
    fn failed_nested_transaction_consumes_no_sequence() {
        let output = OutputRecorder::new();
        output.write(
            OutputStream::Stdout,
            b"before".to_vec(),
            OutputOrigin::Click,
        );
        {
            let _transaction = output.begin_transaction();
            output.write(
                OutputStream::Stdout,
                b"discard".to_vec(),
                OutputOrigin::CommandCallback,
            );
        }
        output.write(OutputStream::Stderr, b"after".to_vec(), OutputOrigin::Click);

        let events = output.events();
        assert_eq!(events.len(), 2);
        assert_eq!(events[1].sequence(), 1);
        assert_eq!(output.combined_bytes(), b"beforeafter");
    }

    #[test]
    fn successful_nested_transactions_preserve_call_order() {
        let output = OutputRecorder::new();
        let outer = output.begin_transaction();
        output.write(OutputStream::Stdout, b"a".to_vec(), OutputOrigin::Click);
        let inner = output.begin_transaction();
        output.write(OutputStream::Stderr, b"b".to_vec(), OutputOrigin::Click);
        inner.commit();
        output.write(OutputStream::Stdout, b"c".to_vec(), OutputOrigin::Click);
        outer.commit();

        assert_eq!(output.combined_bytes(), b"abc");
    }

    #[test]
    fn fallible_writes_accept_exact_event_limit_then_poison_at_plus_one() {
        let output = OutputRecorder::with_limits(2, 16);
        assert_eq!(
            output.try_write(OutputStream::Stdout, b"a", OutputOrigin::CommandCallback),
            Ok(())
        );
        assert_eq!(
            output.try_write(OutputStream::Stderr, b"b", OutputOrigin::CommandCallback),
            Ok(())
        );

        let first = output
            .try_write(OutputStream::Stdout, Vec::new(), OutputOrigin::Click)
            .unwrap_err();
        assert_eq!(
            first,
            OutputLimitExceeded {
                attempted_events: 3,
                attempted_bytes: 2,
                maximum_events: 2,
                maximum_bytes: 16,
            }
        );
        assert_eq!(output.limit_exceeded(), Some(first));

        let later = output
            .try_write(
                OutputStream::Stderr,
                b"would otherwise fit",
                OutputOrigin::Click,
            )
            .unwrap_err();
        assert_eq!(later, first);
        output.write(OutputStream::Stdout, b"ignored", OutputOrigin::Click);
        assert_eq!(output.combined_bytes(), b"ab");
    }

    #[test]
    fn fallible_writes_accept_exact_byte_limit_then_poison_at_plus_one() {
        let output = OutputRecorder::with_limits(4, 3);
        assert_eq!(
            output.try_write(OutputStream::Stdout, b"abc", OutputOrigin::CommandCallback,),
            Ok(())
        );

        let first = output
            .try_write(OutputStream::Stderr, b"d", OutputOrigin::CommandCallback)
            .unwrap_err();
        assert_eq!(
            first,
            OutputLimitExceeded {
                attempted_events: 2,
                attempted_bytes: 4,
                maximum_events: 4,
                maximum_bytes: 3,
            }
        );
        assert_eq!(
            output
                .try_write(OutputStream::Stderr, Vec::new(), OutputOrigin::Click)
                .unwrap_err(),
            first
        );
        assert_eq!(output.events().len(), 1);
        assert_eq!(output.combined_bytes(), b"abc");
    }

    #[test]
    fn delivered_prompt_is_reserved_before_dispatch_and_survives_outer_rollback() {
        let output = OutputRecorder::with_limits(2, 16);
        let transaction = output.begin_transaction();
        output
            .try_write(
                OutputStream::Stdout,
                b"discarded",
                OutputOrigin::CommandCallback,
            )
            .unwrap();
        let prompt = output
            .reserve_interactive_prompt(b"Name: ".to_vec())
            .unwrap();
        prompt.finish(3).unwrap();
        transaction.rollback();

        let events = output.events();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].bytes(), b"Name: ");
        assert_eq!(events[0].delivered_prefix_bytes(), 3);
        assert_eq!(events[0].origin(), OutputOrigin::InteractiveEcho);
    }

    #[test]
    fn undisplayed_prompt_rolls_back_with_its_transaction() {
        let output = OutputRecorder::with_limits(1, 6);
        let transaction = output.begin_transaction();
        let prompt = output
            .reserve_interactive_prompt(b"Name: ".to_vec())
            .unwrap();
        prompt.finish(0).unwrap();
        transaction.rollback();
        assert!(output.events().is_empty());
        assert!(output.combined_bytes().is_empty());
    }
}
