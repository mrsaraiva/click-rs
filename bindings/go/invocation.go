//go:build cgo

package click

import (
	"errors"
	"unsafe"
)

type PathFlavor uint32

const (
	PathPOSIX   PathFlavor = 1
	PathWindows PathFlavor = 2
)

type EnvironmentEntry struct {
	Key   string
	Value string
}

// InvocationInput is a closed process-independent request. Zero output limits
// mean zero; callers must choose their finite budget explicitly.
type InvocationInput struct {
	ProgramName  string
	Args         []string
	Environment  []EnvironmentEntry
	LogicalCWD   string
	PathFlavor   PathFlavor
	OutputEvents uint64
	OutputBytes  uint64
}

func NewInvocation(programName string, args ...string) InvocationInput {
	return InvocationInput{
		ProgramName:  programName,
		Args:         append([]string(nil), args...),
		LogicalCWD:   "/",
		PathFlavor:   PathPOSIX,
		OutputEvents: 4096,
		OutputBytes:  4 * 1024 * 1024,
	}
}

type Outcome uint32

const (
	OutcomeCompleted    Outcome = 1
	OutcomeHelp         Outcome = 2
	OutcomeVersion      Outcome = 3
	OutcomeExplicitExit Outcome = 4
	OutcomeError        Outcome = 5
)

type OutputOrigin uint32

const (
	OriginClick            OutputOrigin = 1
	OriginCommandCallback  OutputOrigin = 2
	OriginInteractiveEcho  OutputOrigin = 3
	OriginExternalRenderer OutputOrigin = 4
)

type OutputEvent struct {
	Sequence             uint64
	Stream               OutputStream
	Origin               OutputOrigin
	FlushAfter           bool
	DeliveredPrefixBytes uint64
	Bytes                []byte
}

type resultBufferKind uint8

const (
	resultStdout resultBufferKind = iota + 1
	resultStderr
	resultCombined
	resultSnapshot
)

// InvocationResult owns copied immutable native invocation state. CallbackError
// restores the exact Go error identity when a Go callback failed.
type InvocationResult struct {
	state       *ownerState
	callbackErr error
}

func (r *InvocationResult) owner() *ownerState {
	if r == nil {
		return nil
	}
	return r.state
}

func (c *Command) Invoke(input InvocationInput) (result *InvocationResult, err error) {
	if nativeInCallbackScope() {
		return nil, ErrCallback
	}
	if c == nil || c.state == nil {
		return nil, ErrInvalidState
	}
	cookie := invocationCookie.Add(1)
	if cookie == 0 {
		cookie = invocationCookie.Add(1)
	}
	_ = takeCallbackFailures(cookie)
	defer func() {
		failures := takeCallbackFailures(cookie)
		if len(failures) == 0 {
			return
		}
		callbackErr := failures[0]
		if result != nil {
			result.callbackErr = callbackErr
		} else if err == nil || errors.Is(err, ErrCallback) {
			err = callbackErr
		}
	}()
	err = c.state.withReadPointer(func(pointer unsafe.Pointer) error {
		owner, inner := nativeCommandInvoke(pointer, input, cookie)
		if inner != nil {
			return inner
		}
		result = &InvocationResult{state: newOwner(owner, ownerInvocationResult)}
		return nil
	})
	return
}

func (r *InvocationResult) Close() error {
	if r == nil {
		return nil
	}
	return r.owner().close()
}

func (r *InvocationResult) CallbackError() error {
	if r == nil {
		return nil
	}
	return r.callbackErr
}

func (r *InvocationResult) ID() (value uint64, err error) {
	err = r.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		value, inner = nativeResultID(pointer)
		return inner
	})
	return
}

func (r *InvocationResult) Outcome() (value Outcome, err error) {
	err = r.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		value, inner = nativeResultOutcome(pointer)
		return inner
	})
	return
}

func (r *InvocationResult) ExitCode() (value int32, err error) {
	err = r.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		value, inner = nativeResultExitCode(pointer)
		return inner
	})
	return
}

func (r *InvocationResult) EventCount() (value uint64, err error) {
	err = r.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		value, inner = nativeResultEventCount(pointer)
		return inner
	})
	return
}

func (r *InvocationResult) Event(index uint64) (value OutputEvent, err error) {
	err = r.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		value, inner = nativeResultEvent(pointer, index)
		return inner
	})
	return
}

func (r *InvocationResult) buffer(kind resultBufferKind) (value []byte, err error) {
	err = r.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		value, inner = nativeResultBuffer(pointer, kind)
		return inner
	})
	return
}

func (r *InvocationResult) Stdout() ([]byte, error)   { return r.buffer(resultStdout) }
func (r *InvocationResult) Stderr() ([]byte, error)   { return r.buffer(resultStderr) }
func (r *InvocationResult) Combined() ([]byte, error) { return r.buffer(resultCombined) }
func (r *InvocationResult) Snapshot() ([]byte, error) { return r.buffer(resultSnapshot) }

func (r *InvocationResult) Value() (value *Value, err error) {
	err = r.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		owner, inner := nativeResultValue(pointer)
		if inner == nil {
			value = &Value{state: newOwner(owner, ownerValue)}
		}
		return inner
	})
	return
}
