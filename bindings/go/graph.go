//go:build cgo

package click

import (
	"runtime"
	"unsafe"
)

type BoolOption struct {
	Name     string
	Help     string
	Required bool
}

type StringArgument struct {
	Name     string
	Help     string
	Required bool
}

// OptionalText is a tri-state configuration update. The zero value leaves the
// native field unchanged, SomeText stores a value (including an empty value),
// and ClearText clears it.
type OptionalText struct {
	present bool
	value   *string
}

func SomeText(value string) OptionalText { return OptionalText{present: true, value: &value} }

func ClearText() OptionalText { return OptionalText{present: true} }

// CommandConfig is an atomic partial update. Nil booleans and absent text
// fields leave the corresponding setting unchanged.
type CommandConfig struct {
	Help                  OptionalText
	Epilog                OptionalText
	ShortHelp             OptionalText
	OptionsMetavar        *string
	Deprecated            OptionalText
	AddHelpOption         *bool
	NoArgsIsHelp          *bool
	Hidden                *bool
	AllowExtraArgs        *bool
	AllowInterspersedArgs *bool
	IgnoreUnknownOptions  *bool
}

// GroupConfig is an atomic partial update. SubcommandRequired and
// InvokeWithoutCommand cannot both be true; native validation is authoritative.
type GroupConfig struct {
	Help                 OptionalText
	Epilog               OptionalText
	ShortHelp            OptionalText
	Deprecated           OptionalText
	SubcommandMetavar    OptionalText
	AddHelpOption        *bool
	NoArgsIsHelp         *bool
	Hidden               *bool
	Chain                *bool
	InvokeWithoutCommand *bool
	SubcommandRequired   *bool
}

// CommandRegistration atomically registers one retained command under Name
// and its aliases. Inputs are copied by native code.
type CommandRegistration struct {
	Name    string
	Aliases []string
}

// CommandBuilder owns one mutable leaf-command builder. Copies share state.
type CommandBuilder struct{ state *ownerState }

func (b *CommandBuilder) owner() *ownerState {
	if b == nil {
		return nil
	}
	return b.state
}

func NewCommandBuilder(name string) (*CommandBuilder, error) {
	if err := EnsureABI(); err != nil {
		return nil, err
	}
	pointer, err := nativeCommandBuilderNew(name)
	if err != nil {
		return nil, err
	}
	return &CommandBuilder{state: newOwner(pointer, ownerCommandBuilder)}, nil
}

func (b *CommandBuilder) SetHelp(help string) error {
	return b.owner().withPointer(func(pointer unsafe.Pointer) error { return nativeCommandSetHelp(pointer, help) })
}

func (b *CommandBuilder) Configure(config CommandConfig) error {
	return b.owner().withPointer(func(pointer unsafe.Pointer) error {
		return nativeCommandConfigure(pointer, config)
	})
}

func (b *CommandBuilder) AddBoolOption(option BoolOption) error {
	return b.owner().withPointer(func(pointer unsafe.Pointer) error { return nativeAddBoolOption(pointer, option) })
}

func (b *CommandBuilder) AddStringArgument(argument StringArgument) error {
	return b.owner().withPointer(func(pointer unsafe.Pointer) error { return nativeAddStringArgument(pointer, argument) })
}

func (b *CommandBuilder) SetCallback(adapter *CallbackAdapter) error {
	if nativeInCallbackScope() {
		return ErrCallback
	}
	if b == nil || adapter == nil {
		return ErrInvalidState
	}
	return withOwnerPair(b.owner(), adapter.state, nativeCommandSetCallback)
}

func (b *CommandBuilder) Finish() (*Command, error) {
	return finishBuilder(b.owner(), nativeCommandFinish)
}

func (b *CommandBuilder) Close() error {
	if b == nil {
		return nil
	}
	return b.owner().close()
}

// GroupBuilder owns one mutable group builder. Copies share state.
type GroupBuilder struct{ state *ownerState }

func (b *GroupBuilder) owner() *ownerState {
	if b == nil {
		return nil
	}
	return b.state
}

func NewGroupBuilder(name string) (*GroupBuilder, error) {
	if err := EnsureABI(); err != nil {
		return nil, err
	}
	pointer, err := nativeGroupBuilderNew(name)
	if err != nil {
		return nil, err
	}
	return &GroupBuilder{state: newOwner(pointer, ownerGroupBuilder)}, nil
}

func (b *GroupBuilder) SetHelp(help string) error {
	return b.owner().withPointer(func(pointer unsafe.Pointer) error { return nativeGroupSetHelp(pointer, help) })
}

func (b *GroupBuilder) Configure(config GroupConfig) error {
	return b.owner().withPointer(func(pointer unsafe.Pointer) error {
		return nativeGroupConfigure(pointer, config)
	})
}

func (b *GroupBuilder) AddCommand(command *Command) error {
	if nativeInCallbackScope() {
		return ErrCallback
	}
	if b == nil || command == nil {
		return ErrInvalidState
	}
	return withOwnerPair(b.owner(), command.state, nativeGroupAddCommand)
}

func (b *GroupBuilder) AddCommandRegistration(command *Command, registration CommandRegistration) error {
	if nativeInCallbackScope() {
		return ErrCallback
	}
	if b == nil || command == nil {
		return ErrInvalidState
	}
	return withOwnerPair(b.owner(), command.state, func(group, child unsafe.Pointer) error {
		return nativeGroupAddCommandRegistration(group, child, registration)
	})
}

func (b *GroupBuilder) Finish() (*Command, error) {
	return finishBuilder(b.owner(), nativeGroupFinish)
}

func (b *GroupBuilder) Close() error {
	if b == nil {
		return nil
	}
	return b.owner().close()
}

// Command owns one immutable command graph. Copies share state and invocations
// may run concurrently; Close waits for active calls.
type Command struct{ state *ownerState }

func (c *Command) owner() *ownerState {
	if c == nil {
		return nil
	}
	return c.state
}

func (c *Command) Close() error {
	if c == nil {
		return nil
	}
	return c.owner().close()
}

func (c *Command) RootID() (id uint64, err error) {
	err = c.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		id, inner = nativeCommandRootID(pointer)
		return inner
	})
	return
}

func (c *Command) Snapshot() (snapshot []byte, err error) {
	err = c.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		snapshot, inner = nativeCommandSnapshot(pointer)
		return inner
	})
	return
}

type nativeFinishFunc func(unsafe.Pointer) (unsafe.Pointer, unsafe.Pointer, error)

func finishBuilder(state *ownerState, finish nativeFinishFunc) (*Command, error) {
	if nativeInCallbackScope() {
		return nil, ErrCallback
	}
	if state == nil {
		return nil, ErrInvalidState
	}
	state.mu.Lock()
	defer state.mu.Unlock()
	if state.closed || state.ptr == nil {
		return nil, ErrInvalidState
	}
	original := state.ptr
	remaining, finished, callErr := finish(original)
	if callErr == nil && remaining == nil && finished != nil {
		state.ptr = nil
		state.closed = true
		runtime.SetFinalizer(state, nil)
		return &Command{state: newOwner(finished, ownerCommand)}, nil
	}

	// The pointer-to-pointer remaining value is the sole authoritative builder
	// owner after the native call, even for a malformed receipt.
	state.ptr = remaining
	state.closed = remaining == nil
	if state.closed {
		runtime.SetFinalizer(state, nil)
	}
	if finished != nil {
		nativeDestroy(ownerCommand, finished)
	}
	if callErr != nil && remaining == original && finished == nil {
		return nil, callErr
	}
	return nil, ErrABIMismatch
}
