//go:build cgo

package click

import "unsafe"

// ValueTag is the closed ABI-v1 value tag set. The current constructor surface
// supports Null, Bool, I64, String, and Bytes.
type ValueTag uint32

const (
	ValueNull     ValueTag = 1
	ValueBool     ValueTag = 2
	ValueI64      ValueTag = 3
	ValueF64      ValueTag = 4
	ValueString   ValueTag = 5
	ValueBytes    ValueTag = 6
	ValueDateTime ValueTag = 7
	ValueUUID     ValueTag = 8
	ValueList     ValueTag = 9
	ValueTuple    ValueTag = 10
	ValueMap      ValueTag = 11
)

// ValueInput is a copied scalar value suitable for constructors and callbacks.
type ValueInput struct {
	Tag     ValueTag
	boolean bool
	integer int64
	bytes   []byte
}

func Null() ValueInput               { return ValueInput{Tag: ValueNull} }
func Bool(value bool) ValueInput     { return ValueInput{Tag: ValueBool, boolean: value} }
func I64(value int64) ValueInput     { return ValueInput{Tag: ValueI64, integer: value} }
func String(value string) ValueInput { return ValueInput{Tag: ValueString, bytes: []byte(value)} }
func Bytes(value []byte) ValueInput {
	return ValueInput{Tag: ValueBytes, bytes: append([]byte(nil), value...)}
}

// Value owns one native ClickValue. Copies share close state.
type Value struct{ state *ownerState }

func (v *Value) owner() *ownerState {
	if v == nil {
		return nil
	}
	return v.state
}

func NewValue(input ValueInput) (*Value, error) {
	if err := EnsureABI(); err != nil {
		return nil, err
	}
	pointer, err := nativeValueNew(input)
	if err != nil {
		return nil, err
	}
	return &Value{state: newOwner(pointer, ownerValue)}, nil
}

func (v *Value) Close() error {
	if v == nil {
		return nil
	}
	return v.owner().close()
}

func (v *Value) Tag() (tag ValueTag, err error) {
	err = v.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		tag, inner = nativeValueTag(pointer)
		return inner
	})
	return
}

func (v *Value) Bool() (value bool, err error) {
	err = v.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		value, inner = nativeValueBool(pointer)
		return inner
	})
	return
}

func (v *Value) I64() (value int64, err error) {
	err = v.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		value, inner = nativeValueI64(pointer)
		return inner
	})
	return
}

func (v *Value) String() (value string, err error) {
	err = v.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		bytes, inner := nativeValueString(pointer)
		if inner == nil {
			value = string(bytes)
		}
		return inner
	})
	return
}

func (v *Value) Bytes() (value []byte, err error) {
	err = v.owner().withReadPointer(func(pointer unsafe.Pointer) error {
		var inner error
		value, inner = nativeValueBytes(pointer)
		return inner
	})
	return
}
