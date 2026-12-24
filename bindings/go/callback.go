//go:build cgo

package click

import "sync/atomic"

// OutputStream identifies one authoritative output stream.
type OutputStream uint32

const (
	Stdout OutputStream = 1
	Stderr OutputStream = 2
)

// CallbackContext is valid only for the dynamic extent of one callback.
type CallbackContext struct {
	token  callbackToken
	active atomic.Bool
}

func (c *CallbackContext) Write(stream OutputStream, bytes []byte) error {
	if c == nil || !c.active.Load() {
		return ErrInvalidState
	}
	return nativeCallbackOutput(c.token, stream, bytes)
}

func (c *CallbackContext) WriteStdout(value string) error {
	return c.Write(Stdout, []byte(value))
}

func (c *CallbackContext) WriteStderr(value string) error {
	return c.Write(Stderr, []byte(value))
}

func (c *CallbackContext) publishValue(value ValueInput) error {
	if c == nil || !c.active.Load() {
		return ErrInvalidState
	}
	return nativeCallbackValue(c.token, value)
}

func (c *CallbackContext) publishExit(code int32) error {
	if c == nil || !c.active.Load() {
		return ErrInvalidState
	}
	return nativeCallbackExit(c.token, code)
}

// CallbackResult is either one copied scalar value or one explicit exit.
type CallbackResult struct {
	value ValueInput
	exit  *int32
}

func Return(value ValueInput) CallbackResult { return CallbackResult{value: value} }

func ExplicitExit(code int32) CallbackResult {
	return CallbackResult{exit: &code}
}

// CommandCallback is synchronous and serialized by native adapter identity.
type CommandCallback func(*CallbackContext) (CallbackResult, error)

// CallbackAdapter owns one native serialized callback identity. Native graphs
// retain it independently; copies share close state.
type CallbackAdapter struct{ state *ownerState }

func NewCallbackAdapter(callback CommandCallback) (*CallbackAdapter, error) {
	if callback == nil {
		return nil, ErrInvalidArgument
	}
	if err := EnsureABI(); err != nil {
		return nil, err
	}
	pointer, err := nativeCallbackAdapterNew(callback)
	if err != nil {
		return nil, err
	}
	return &CallbackAdapter{state: newOwner(pointer, ownerCallbackAdapter)}, nil
}

func (a *CallbackAdapter) Close() error {
	if a == nil {
		return nil
	}
	return a.state.close()
}
