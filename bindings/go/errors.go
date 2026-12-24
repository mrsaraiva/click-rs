//go:build cgo

package click

import "fmt"

// ErrorCode is a stable click-ffi result category.
type ErrorCode uint32

const (
	ErrorNullArgument    ErrorCode = 1
	ErrorInvalidArgument ErrorCode = 2
	ErrorInvalidUTF8     ErrorCode = 3
	ErrorInvalidState    ErrorCode = 4
	ErrorLimitExceeded   ErrorCode = 5
	ErrorUnsupported     ErrorCode = 6
	ErrorCallback        ErrorCode = 7
	ErrorHost            ErrorCode = 8
	ErrorSnapshot        ErrorCode = 9
	ErrorNativePanic     ErrorCode = ^ErrorCode(0)
	// ErrorABIMismatch is local and covers unknown native results or malformed outputs.
	ErrorABIMismatch ErrorCode = ^ErrorCode(0) - 1
)

// Error preserves the exact native error category.
type Error struct{ Code ErrorCode }

func (e *Error) Error() string {
	if e == nil {
		return "<nil>"
	}
	switch e.Code {
	case ErrorNullArgument:
		return "click: native null argument"
	case ErrorInvalidArgument:
		return "click: invalid argument"
	case ErrorInvalidUTF8:
		return "click: invalid UTF-8"
	case ErrorInvalidState:
		return "click: invalid or closed state"
	case ErrorLimitExceeded:
		return "click: limit exceeded"
	case ErrorUnsupported:
		return "click: unsupported operation"
	case ErrorCallback:
		return "click: callback failure"
	case ErrorHost:
		return "click: host failure"
	case ErrorSnapshot:
		return "click: snapshot failure"
	case ErrorNativePanic:
		return "click: native panic was contained"
	case ErrorABIMismatch:
		return "click: ABI mismatch"
	default:
		return fmt.Sprintf("click: native error code %d", uint32(e.Code))
	}
}

func (e *Error) Is(target error) bool {
	t, ok := target.(*Error)
	return ok && e != nil && t != nil && e.Code == t.Code
}

var (
	ErrNullArgument    = &Error{Code: ErrorNullArgument}
	ErrInvalidArgument = &Error{Code: ErrorInvalidArgument}
	ErrInvalidUTF8     = &Error{Code: ErrorInvalidUTF8}
	ErrInvalidState    = &Error{Code: ErrorInvalidState}
	ErrLimitExceeded   = &Error{Code: ErrorLimitExceeded}
	ErrUnsupported     = &Error{Code: ErrorUnsupported}
	ErrCallback        = &Error{Code: ErrorCallback}
	ErrHost            = &Error{Code: ErrorHost}
	ErrSnapshot        = &Error{Code: ErrorSnapshot}
	ErrNativePanic     = &Error{Code: ErrorNativePanic}
	ErrABIMismatch     = &Error{Code: ErrorABIMismatch}
)

func checkResult(result uint32) error {
	if result == 0 {
		return nil
	}
	code := ErrorCode(result)
	switch code {
	case ErrorNullArgument, ErrorInvalidArgument, ErrorInvalidUTF8, ErrorInvalidState,
		ErrorLimitExceeded, ErrorUnsupported, ErrorCallback, ErrorHost, ErrorSnapshot,
		ErrorNativePanic:
		return &Error{Code: code}
	default:
		return ErrABIMismatch
	}
}
