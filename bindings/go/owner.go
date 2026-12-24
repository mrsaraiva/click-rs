//go:build cgo

package click

import (
	"runtime"
	"sync"
	"unsafe"
)

type nativeOwnerKind uint8

const (
	ownerCommandBuilder nativeOwnerKind = iota + 1
	ownerGroupBuilder
	ownerCommand
	ownerInvocationResult
	ownerValue
	ownerCallbackAdapter
)

type ownerState struct {
	mu     sync.RWMutex
	ptr    unsafe.Pointer
	kind   nativeOwnerKind
	closed bool
}

func newOwner(pointer unsafe.Pointer, kind nativeOwnerKind) *ownerState {
	state := &ownerState{ptr: pointer, kind: kind}
	runtime.SetFinalizer(state, (*ownerState).finalize)
	return state
}

func (s *ownerState) finalize() { _ = s.close() }

func (s *ownerState) close() error {
	if s == nil {
		return nil
	}
	if nativeInCallbackScope() {
		return ErrCallback
	}
	s.mu.Lock()
	if s.closed {
		s.mu.Unlock()
		return nil
	}
	pointer := s.ptr
	s.ptr = nil
	s.closed = true
	runtime.SetFinalizer(s, nil)
	s.mu.Unlock()
	if pointer != nil {
		nativeDestroy(s.kind, pointer)
	}
	return nil
}

func (s *ownerState) withPointer(fn func(unsafe.Pointer) error) error {
	if nativeInCallbackScope() {
		return ErrCallback
	}
	if s == nil {
		return ErrInvalidState
	}
	s.mu.Lock()
	defer s.mu.Unlock()
	if s.closed || s.ptr == nil {
		return ErrInvalidState
	}
	return fn(s.ptr)
}

func (s *ownerState) withReadPointer(fn func(unsafe.Pointer) error) error {
	if nativeInCallbackScope() {
		return ErrCallback
	}
	if s == nil {
		return ErrInvalidState
	}
	s.mu.RLock()
	defer s.mu.RUnlock()
	if s.closed || s.ptr == nil {
		return ErrInvalidState
	}
	return fn(s.ptr)
}

func withOwnerPair(first, second *ownerState, fn func(unsafe.Pointer, unsafe.Pointer) error) error {
	if nativeInCallbackScope() {
		return ErrCallback
	}
	if first == nil || second == nil || first == second {
		return ErrInvalidState
	}
	first.mu.Lock()
	defer first.mu.Unlock()
	if first.closed || first.ptr == nil {
		return ErrInvalidState
	}
	second.mu.Lock()
	defer second.mu.Unlock()
	if second.closed || second.ptr == nil {
		return ErrInvalidState
	}
	return fn(first.ptr, second.ptr)
}
