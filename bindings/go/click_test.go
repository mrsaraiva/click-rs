//go:build cgo

package click

import (
	"bytes"
	"errors"
	"runtime"
	"strings"
	"sync"
	"sync/atomic"
	"testing"
	"time"
	"unsafe"
)

func boolSetting(value bool) *bool { return &value }

func requireNoError(t *testing.T, err error) {
	t.Helper()
	if err != nil {
		t.Fatal(err)
	}
}

func closeNoError(t *testing.T, closer interface{ Close() error }) {
	t.Helper()
	requireNoError(t, closer.Close())
}

func buildCanonicalGraph(t *testing.T, callback CommandCallback) (*Command, *atomic.Int32) {
	t.Helper()
	var drops atomic.Int32
	callbackDropObserver.Lock()
	callbackDropObserver.fn = func() { drops.Add(1) }
	callbackDropObserver.Unlock()
	t.Cleanup(func() {
		callbackDropObserver.Lock()
		callbackDropObserver.fn = nil
		callbackDropObserver.Unlock()
	})

	adapter, err := NewCallbackAdapter(callback)
	requireNoError(t, err)
	leaf, err := NewCommandBuilder("greet")
	requireNoError(t, err)
	requireNoError(t, leaf.SetHelp("Emit a greeting."))
	requireNoError(t, leaf.AddBoolOption(BoolOption{Name: "--shout", Help: "Uppercase output."}))
	requireNoError(t, leaf.AddStringArgument(StringArgument{Name: "name", Help: "Name to greet.", Required: true}))
	requireNoError(t, leaf.SetCallback(adapter))
	closeNoError(t, adapter)
	command, err := leaf.Finish()
	requireNoError(t, err)
	if err := leaf.SetHelp("closed"); !errors.Is(err, ErrInvalidState) {
		t.Fatalf("finished builder error = %v", err)
	}

	nested, err := NewGroupBuilder("tools")
	requireNoError(t, err)
	requireNoError(t, nested.SetHelp("Nested tools."))
	requireNoError(t, nested.AddCommand(command))
	closeNoError(t, command)
	nestedCommand, err := nested.Finish()
	requireNoError(t, err)

	root, err := NewGroupBuilder("app")
	requireNoError(t, err)
	requireNoError(t, root.SetHelp("Canonical Go application."))
	requireNoError(t, root.AddCommand(nestedCommand))
	closeNoError(t, nestedCommand)
	graph, err := root.Finish()
	requireNoError(t, err)
	return graph, &drops
}

func canonicalInput(args ...string) InvocationInput {
	input := NewInvocation("app", args...)
	input.Environment = []EnvironmentEntry{{Key: "CLICK_CANONICAL", Value: "explicit"}}
	input.LogicalCWD = "/workspace"
	return input
}

func TestABIAndValues(t *testing.T) {
	requireNoError(t, EnsureABI())
	copied, err := CopyBytes([]byte{0, 0xff, 3})
	requireNoError(t, err)
	if string(copied) != string([]byte{0, 0xff, 3}) {
		t.Fatalf("buffer copy = %v", copied)
	}
	if !errors.Is(checkResult(123456), ErrABIMismatch) {
		t.Fatal("unknown result did not map to ABI mismatch")
	}
	defer func() { nativeBufferReceiptResultFaultHook = nil }()
	nativeBufferReceiptResultFaultHook = func(uint32) uint32 { return uint32(ErrorInvalidArgument) }
	if _, err := CopyBytes(nil); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("neutral error buffer receipt = %v", err)
	}
	if _, err := CopyBytes([]byte("owned")); !errors.Is(err, ErrABIMismatch) {
		t.Fatalf("error plus owned buffer receipt = %v", err)
	}
	nativeBufferReceiptResultFaultHook = nil
	cases := []struct {
		name  string
		input ValueInput
		tag   ValueTag
		check func(*testing.T, *Value)
	}{
		{"null", Null(), ValueNull, func(t *testing.T, value *Value) {}},
		{"bool", Bool(true), ValueBool, func(t *testing.T, value *Value) {
			got, err := value.Bool()
			requireNoError(t, err)
			if !got {
				t.Fatal("bool false")
			}
		}},
		{"i64", I64(-42), ValueI64, func(t *testing.T, value *Value) {
			got, err := value.I64()
			requireNoError(t, err)
			if got != -42 {
				t.Fatalf("i64 = %d", got)
			}
		}},
		{"string", String("hé\x00llo"), ValueString, func(t *testing.T, value *Value) {
			got, err := value.String()
			requireNoError(t, err)
			if got != "hé\x00llo" {
				t.Fatalf("string = %q", got)
			}
		}},
		{"bytes", Bytes([]byte{0, 0xff, 1}), ValueBytes, func(t *testing.T, value *Value) {
			got, err := value.Bytes()
			requireNoError(t, err)
			if string(got) != string([]byte{0, 0xff, 1}) {
				t.Fatalf("bytes = %v", got)
			}
		}},
	}
	for _, test := range cases {
		t.Run(test.name, func(t *testing.T) {
			value, err := NewValue(test.input)
			requireNoError(t, err)
			copyValue := *value
			tag, err := copyValue.Tag()
			requireNoError(t, err)
			if tag != test.tag {
				t.Fatalf("tag = %d", tag)
			}
			test.check(t, &copyValue)
			closeNoError(t, value)
			closeNoError(t, &copyValue)
			if _, err := copyValue.Tag(); !errors.Is(err, ErrInvalidState) {
				t.Fatalf("closed tag error = %v", err)
			}
		})
	}
	if _, err := NewValue(String(string([]byte{0xff}))); !errors.Is(err, ErrInvalidUTF8) {
		t.Fatalf("invalid UTF-8 error = %v", err)
	}
	if _, err := NewValue(ValueInput{Tag: ValueF64}); !errors.Is(err, ErrUnsupported) {
		t.Fatalf("unsupported error = %v", err)
	}
	var zeroValue Value
	if _, err := zeroValue.Tag(); !errors.Is(err, ErrInvalidState) {
		t.Fatalf("zero value error = %v", err)
	}
	var zeroCommand Command
	if _, err := zeroCommand.RootID(); !errors.Is(err, ErrInvalidState) {
		t.Fatalf("zero command error = %v", err)
	}
	var zeroResult InvocationResult
	if _, err := zeroResult.Outcome(); !errors.Is(err, ErrInvalidState) {
		t.Fatalf("zero result error = %v", err)
	}
}

func TestA1GraphLayoutReceiptAndAtomicConfiguration(t *testing.T) {
	nativeGraphLayoutReceiptFaultHook = func(result uint32, _ bool) (uint32, bool) {
		return result, false
	}
	if err := EnsureABI(); !errors.Is(err, ErrABIMismatch) {
		t.Fatalf("malformed graph layout receipt = %v", err)
	}
	nativeGraphLayoutReceiptFaultHook = func(_ uint32, valid bool) (uint32, bool) {
		return 0x7fff_ffff, valid
	}
	if err := EnsureABI(); !errors.Is(err, ErrABIMismatch) {
		t.Fatalf("unknown graph layout result = %v", err)
	}
	nativeGraphLayoutReceiptFaultHook = nil
	requireNoError(t, EnsureABI())

	leaf, err := NewCommandBuilder("configured")
	requireNoError(t, err)
	t.Cleanup(func() { _ = leaf.Close() })
	optionsMetavar := "[OPTS]"
	requireNoError(t, leaf.Configure(CommandConfig{
		Help:                  SomeText("before-help"),
		Epilog:                SomeText("epilog-text"),
		ShortHelp:             SomeText("short-text"),
		OptionsMetavar:        &optionsMetavar,
		Deprecated:            SomeText("deprecated-text"),
		AddHelpOption:         boolSetting(true),
		NoArgsIsHelp:          boolSetting(false),
		Hidden:                boolSetting(false),
		AllowExtraArgs:        boolSetting(true),
		AllowInterspersedArgs: boolSetting(false),
		IgnoreUnknownOptions:  boolSetting(true),
	}))
	if err := leaf.Configure(CommandConfig{Help: SomeText("bad\x00help")}); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("NUL config error = %v", err)
	}
	requireNoError(t, leaf.Configure(CommandConfig{Help: ClearText(), ShortHelp: SomeText("")}))
	command, err := leaf.Finish()
	requireNoError(t, err)
	defer command.Close()
	helpResult, err := command.Invoke(NewInvocation("configured", "--help"))
	requireNoError(t, err)
	defer helpResult.Close()
	helpOutcome, err := helpResult.Outcome()
	requireNoError(t, err)
	if helpOutcome != OutcomeHelp {
		t.Fatalf("configured command help outcome = %d", helpOutcome)
	}
	snapshot, err := helpResult.Snapshot()
	requireNoError(t, err)
	for _, expected := range [][]byte{[]byte("epilog-text"), []byte("deprecated-text"), []byte("[OPTS]")} {
		if !bytes.Contains(snapshot, expected) {
			t.Fatalf("snapshot lacks configured text %q", expected)
		}
	}
	if bytes.Contains(snapshot, []byte("before-help")) || bytes.Contains(snapshot, []byte("bad\x00help")) {
		t.Fatal("clear or failed atomic update leaked into snapshot")
	}

	group, err := NewGroupBuilder("configured-group")
	requireNoError(t, err)
	t.Cleanup(func() { _ = group.Close() })
	requireNoError(t, group.Configure(GroupConfig{
		Help:                 SomeText("group-before"),
		Epilog:               SomeText("group-epilog"),
		ShortHelp:            SomeText("group-short"),
		Deprecated:           SomeText("group-deprecated"),
		SubcommandMetavar:    SomeText("ACTION"),
		AddHelpOption:        boolSetting(true),
		NoArgsIsHelp:         boolSetting(true),
		Hidden:               boolSetting(false),
		Chain:                boolSetting(false),
		InvokeWithoutCommand: boolSetting(false),
		SubcommandRequired:   boolSetting(true),
	}))
	if err := group.Configure(GroupConfig{
		Help:                 SomeText("group-after"),
		InvokeWithoutCommand: boolSetting(true),
		SubcommandRequired:   boolSetting(true),
	}); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("contradictory group config = %v", err)
	}
	requireNoError(t, group.Configure(GroupConfig{SubcommandMetavar: ClearText()}))
	groupCommand, err := group.Finish()
	requireNoError(t, err)
	defer groupCommand.Close()
	groupHelp, err := groupCommand.Invoke(NewInvocation("configured-group", "--help"))
	requireNoError(t, err)
	defer groupHelp.Close()
	groupHelpOutcome, err := groupHelp.Outcome()
	requireNoError(t, err)
	if groupHelpOutcome != OutcomeHelp {
		t.Fatalf("configured group help outcome = %d", groupHelpOutcome)
	}
	groupSnapshot, err := groupHelp.Snapshot()
	requireNoError(t, err)
	if !bytes.Contains(groupSnapshot, []byte("group-before")) || bytes.Contains(groupSnapshot, []byte("group-after")) ||
		bytes.Contains(groupSnapshot, []byte("ACTION")) {
		t.Fatal("group configure was not atomic")
	}
}

func TestA1RegistrationAliasesRetainAndExecuteCommand(t *testing.T) {
	adapter, err := NewCallbackAdapter(func(context *CallbackContext) (CallbackResult, error) {
		if err := context.WriteStdout("alias-executed\n"); err != nil {
			return CallbackResult{}, err
		}
		return Return(Null()), nil
	})
	requireNoError(t, err)
	defer adapter.Close()
	leaf, err := NewCommandBuilder("implementation-name")
	requireNoError(t, err)
	requireNoError(t, leaf.SetCallback(adapter))
	command, err := leaf.Finish()
	requireNoError(t, err)
	group, err := NewGroupBuilder("app")
	requireNoError(t, err)
	registration := CommandRegistration{Name: "run", Aliases: []string{"r", "execute"}}
	requireNoError(t, group.AddCommandRegistration(command, registration))
	if err := group.AddCommandRegistration(command, registration); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("duplicate registration error = %v", err)
	}
	closeNoError(t, command)
	graph, err := group.Finish()
	requireNoError(t, err)
	defer graph.Close()

	for _, spelling := range []string{"run", "r", "execute"} {
		result, err := graph.Invoke(NewInvocation("app", spelling))
		requireNoError(t, err)
		if callbackErr := result.CallbackError(); callbackErr != nil {
			t.Fatal(callbackErr)
		}
		stdout, err := result.Stdout()
		requireNoError(t, err)
		if string(stdout) != "alias-executed\n" {
			t.Fatalf("%q stdout = %q", spelling, stdout)
		}
		closeNoError(t, result)
	}
}

func TestA1ConfigureConcurrentClose(t *testing.T) {
	builder, err := NewCommandBuilder("race")
	requireNoError(t, err)
	var wait sync.WaitGroup
	errorsCh := make(chan error, 33)
	for index := 0; index < 32; index++ {
		wait.Add(1)
		go func(index int) {
			defer wait.Done()
			errorsCh <- builder.Configure(CommandConfig{Hidden: boolSetting(index%2 == 0)})
		}(index)
	}
	wait.Add(1)
	go func() {
		defer wait.Done()
		errorsCh <- builder.Close()
	}()
	wait.Wait()
	close(errorsCh)
	for err := range errorsCh {
		if err != nil && !errors.Is(err, ErrInvalidState) {
			t.Fatalf("concurrent configure/close error = %v", err)
		}
	}
	closeNoError(t, builder)
}

func TestCanonicalInvocationEventsSnapshotsAndRetention(t *testing.T) {
	var escaped *CallbackContext
	graph, drops := buildCanonicalGraph(t, func(context *CallbackContext) (CallbackResult, error) {
		escaped = context
		if err := context.WriteStdout("hello\n"); err != nil {
			return CallbackResult{}, err
		}
		if err := context.WriteStderr("note\n"); err != nil {
			return CallbackResult{}, err
		}
		return Return(String("callback-value")), nil
	})

	id, err := graph.RootID()
	requireNoError(t, err)
	if id == 0 {
		t.Fatal("zero root ID")
	}
	snapshot1, err := graph.Snapshot()
	requireNoError(t, err)
	snapshot2, err := graph.Snapshot()
	requireNoError(t, err)
	if len(snapshot1) <= 40 || string(snapshot1) != string(snapshot2) {
		t.Fatal("command snapshot is empty or nondeterministic")
	}
	originalSnapshot := append([]byte(nil), snapshot2...)
	snapshot1[0] ^= 0xff
	snapshot3, err := graph.Snapshot()
	requireNoError(t, err)
	if string(snapshot3) != string(originalSnapshot) {
		t.Fatal("opaque command snapshot aliases native or prior returned storage")
	}

	result, err := graph.Invoke(canonicalInput("tools", "greet", "--shout", "Ada"))
	requireNoError(t, err)
	if result.CallbackError() != nil {
		t.Fatal(result.CallbackError())
	}
	closeNoError(t, graph)
	if drops.Load() != 0 {
		t.Fatalf("callback dropped before retained result: %d", drops.Load())
	}

	outcome, err := result.Outcome()
	requireNoError(t, err)
	if outcome != OutcomeCompleted {
		t.Fatalf("outcome = %d", outcome)
	}
	code, err := result.ExitCode()
	requireNoError(t, err)
	if code != 0 {
		t.Fatalf("exit = %d", code)
	}
	count, err := result.EventCount()
	requireNoError(t, err)
	if count != 2 {
		t.Fatalf("events = %d", count)
	}
	if _, err := result.Event(count); !errors.Is(err, ErrInvalidArgument) {
		t.Fatalf("neutral event error receipt = %v", err)
	}
	defer func() { nativeEventReceiptResultFaultHook = nil }()
	nativeEventReceiptResultFaultHook = func(uint32) uint32 { return uint32(ErrorInvalidArgument) }
	if _, err := result.Event(0); !errors.Is(err, ErrABIMismatch) {
		t.Fatalf("error plus owned event receipt = %v", err)
	}
	nativeEventReceiptResultFaultHook = nil
	first, err := result.Event(0)
	requireNoError(t, err)
	second, err := result.Event(1)
	requireNoError(t, err)
	if first.Sequence != 0 || first.Stream != Stdout || first.Origin != OriginCommandCallback || string(first.Bytes) != "hello\n" {
		t.Fatalf("first event = %+v", first)
	}
	if second.Sequence != 1 || second.Stream != Stderr || string(second.Bytes) != "note\n" {
		t.Fatalf("second event = %+v", second)
	}
	stdout, err := result.Stdout()
	requireNoError(t, err)
	stderr, err := result.Stderr()
	requireNoError(t, err)
	combined, err := result.Combined()
	requireNoError(t, err)
	if string(stdout) != "hello\n" || string(stderr) != "note\n" || string(combined) != "hello\nnote\n" {
		t.Fatalf("streams = %q %q %q", stdout, stderr, combined)
	}
	value, err := result.Value()
	requireNoError(t, err)
	valueString, err := value.String()
	requireNoError(t, err)
	if valueString != "callback-value" {
		t.Fatalf("value = %q", valueString)
	}
	closeNoError(t, value)
	if err := escaped.WriteStdout("stale"); !errors.Is(err, ErrInvalidState) {
		t.Fatalf("stale context error = %v", err)
	}

	done := make(chan error, 1)
	go func() { done <- result.Close() }()
	requireNoError(t, <-done)
	if drops.Load() != 1 {
		t.Fatalf("callback drops = %d", drops.Load())
	}
	closeNoError(t, result)
}

func TestHelpErrorAndExplicitExit(t *testing.T) {
	graph, _ := buildCanonicalGraph(t, func(context *CallbackContext) (CallbackResult, error) {
		if err := context.WriteStdout("exit\n"); err != nil {
			return CallbackResult{}, err
		}
		return ExplicitExit(17), nil
	})
	defer graph.Close()

	help, err := graph.Invoke(canonicalInput("tools", "greet", "--help"))
	requireNoError(t, err)
	defer help.Close()
	outcome, err := help.Outcome()
	requireNoError(t, err)
	if outcome != OutcomeHelp {
		t.Fatalf("help outcome = %d", outcome)
	}
	helpSnapshot, err := help.Snapshot()
	requireNoError(t, err)
	if len(helpSnapshot) <= 40 {
		t.Fatal("help snapshot too small")
	}
	helpCopy := append([]byte(nil), helpSnapshot...)
	helpSnapshot[0] ^= 0xff
	helpAgain, err := help.Snapshot()
	requireNoError(t, err)
	if string(helpAgain) != string(helpCopy) {
		t.Fatal("opaque help snapshot aliases prior returned storage")
	}

	invalid, err := graph.Invoke(canonicalInput("tools", "greet"))
	requireNoError(t, err)
	defer invalid.Close()
	outcome, err = invalid.Outcome()
	requireNoError(t, err)
	if outcome != OutcomeError {
		t.Fatalf("error outcome = %d", outcome)
	}
	errorSnapshot, err := invalid.Snapshot()
	requireNoError(t, err)
	if len(errorSnapshot) <= 40 {
		t.Fatal("error snapshot too small")
	}
	errorCopy := append([]byte(nil), errorSnapshot...)
	errorSnapshot[0] ^= 0xff
	errorAgain, err := invalid.Snapshot()
	requireNoError(t, err)
	if string(errorAgain) != string(errorCopy) {
		t.Fatal("opaque error snapshot aliases prior returned storage")
	}

	exit, err := graph.Invoke(canonicalInput("tools", "greet", "Ada"))
	requireNoError(t, err)
	defer exit.Close()
	outcome, err = exit.Outcome()
	requireNoError(t, err)
	if outcome != OutcomeExplicitExit {
		t.Fatalf("exit outcome = %d", outcome)
	}
	code, err := exit.ExitCode()
	requireNoError(t, err)
	if code != 17 {
		t.Fatalf("exit code = %d", code)
	}
	stdout, err := exit.Stdout()
	requireNoError(t, err)
	if string(stdout) != "exit\n" {
		t.Fatalf("exit stdout = %q", stdout)
	}
}

func TestCallbackErrorIdentityCleanupAndOutputRollback(t *testing.T) {
	sentinel := errors.New("exact callback identity")
	var calls atomic.Int32
	graph, _ := buildCanonicalGraph(t, func(context *CallbackContext) (CallbackResult, error) {
		if calls.Add(1) == 1 {
			if err := context.WriteStdout("rolled back"); err != nil {
				return CallbackResult{}, err
			}
			return CallbackResult{}, sentinel
		}
		return Return(Null()), nil
	})
	defer graph.Close()

	failed, err := graph.Invoke(canonicalInput("tools", "greet", "Ada"))
	requireNoError(t, err)
	if failed.CallbackError() != sentinel {
		t.Fatalf("callback identity = %v", failed.CallbackError())
	}
	stdout, err := failed.Stdout()
	requireNoError(t, err)
	if len(stdout) != 0 {
		t.Fatalf("failed output committed: %q", stdout)
	}
	closeNoError(t, failed)

	success, err := graph.Invoke(canonicalInput("tools", "greet", "Ada"))
	requireNoError(t, err)
	defer success.Close()
	if success.CallbackError() != nil {
		t.Fatalf("stale callback error = %v", success.CallbackError())
	}
	outcome, err := success.Outcome()
	requireNoError(t, err)
	if outcome != OutcomeCompleted {
		t.Fatalf("success outcome = %d", outcome)
	}
}

func TestConcurrentInvocationsSerializeOneAdapter(t *testing.T) {
	var active atomic.Int32
	var maximum atomic.Int32
	graph, _ := buildCanonicalGraph(t, func(context *CallbackContext) (CallbackResult, error) {
		current := active.Add(1)
		for {
			old := maximum.Load()
			if current <= old || maximum.CompareAndSwap(old, current) {
				break
			}
		}
		time.Sleep(time.Millisecond)
		active.Add(-1)
		return Return(I64(int64(current))), nil
	})
	defer graph.Close()

	const workers = 16
	var wait sync.WaitGroup
	errorsCh := make(chan error, workers)
	for index := 0; index < workers; index++ {
		wait.Add(1)
		go func() {
			defer wait.Done()
			result, err := graph.Invoke(canonicalInput("tools", "greet", "Ada"))
			if err == nil {
				err = result.CallbackError()
			}
			if result != nil {
				_ = result.Close()
			}
			errorsCh <- err
		}()
	}
	wait.Wait()
	close(errorsCh)
	for err := range errorsCh {
		requireNoError(t, err)
	}
	if maximum.Load() != 1 {
		t.Fatalf("callbacks overlapped: max=%d", maximum.Load())
	}
	if active.Load() != 0 {
		t.Fatalf("active callbacks = %d", active.Load())
	}
	runtime.GC()
}

func TestOutputLimitFailureIsExactAndPoisoned(t *testing.T) {
	graph, _ := buildCanonicalGraph(t, func(context *CallbackContext) (CallbackResult, error) {
		if err := context.WriteStdout("too large"); err != nil {
			return CallbackResult{}, err
		}
		return Return(Null()), nil
	})
	defer graph.Close()
	input := canonicalInput("tools", "greet", "Ada")
	input.OutputBytes = 1
	result, err := graph.Invoke(input)
	requireNoError(t, err)
	defer result.Close()
	if !errors.Is(result.CallbackError(), ErrLimitExceeded) {
		t.Fatalf("callback limit error = %v", result.CallbackError())
	}
	stdout, err := result.Stdout()
	requireNoError(t, err)
	if len(stdout) != 0 {
		t.Fatalf("limited output committed: %q", stdout)
	}
}

func TestCallbackPanicAndCapturedOwnerCloseAreContained(t *testing.T) {
	var graph *Command
	var closeErr error
	var callErr error
	var finishErr error
	var calls atomic.Int32
	panicIdentity := errors.New("exact panic identity")
	other, err := NewCommandBuilder("other")
	requireNoError(t, err)
	defer other.Close()
	built, _ := buildCanonicalGraph(t, func(context *CallbackContext) (CallbackResult, error) {
		closeErr = graph.Close()
		_, callErr = graph.RootID()
		_, finishErr = other.Finish()
		if calls.Add(1) == 1 {
			panic(panicIdentity)
		}
		return Return(Null()), nil
	})
	graph = built
	defer graph.Close()

	failed, err := graph.Invoke(canonicalInput("tools", "greet", "Ada"))
	requireNoError(t, err)
	if failed.CallbackError() != panicIdentity {
		t.Fatalf("callback panic identity = %v", failed.CallbackError())
	}
	closeNoError(t, failed)
	if !errors.Is(closeErr, ErrCallback) {
		t.Fatalf("callback-scope Close error = %v", closeErr)
	}
	if !errors.Is(callErr, ErrCallback) {
		t.Fatalf("callback-scope call error = %v", callErr)
	}
	if !errors.Is(finishErr, ErrCallback) {
		t.Fatalf("callback-scope finish error = %v", finishErr)
	}

	success, err := graph.Invoke(canonicalInput("tools", "greet", "Ada"))
	requireNoError(t, err)
	defer success.Close()
	if success.CallbackError() != nil {
		t.Fatalf("panic record leaked: %v", success.CallbackError())
	}
	outcome, err := success.Outcome()
	requireNoError(t, err)
	if outcome != OutcomeCompleted {
		t.Fatalf("outcome after panic = %d", outcome)
	}

	callbackFailures.Lock()
	pending := len(callbackFailures.values)
	callbackFailures.Unlock()
	if pending != 0 {
		t.Fatalf("pending callback records = %d", pending)
	}
	otherCommand, err := other.Finish()
	requireNoError(t, err)
	closeNoError(t, otherCommand)
}

func TestInvocationHardLimitsValidateBeforeNativeAllocation(t *testing.T) {
	oneMiB := strings.Repeat("x", 1024*1024)
	sixteenMiB := strings.Repeat("x", 16*1024*1024)
	cases := []struct {
		name  string
		input InvocationInput
		want  error
	}{
		{"program exact", InvocationInput{ProgramName: strings.Repeat("p", 64*1024)}, nil},
		{"program plus one", InvocationInput{ProgramName: strings.Repeat("p", 64*1024+1)}, ErrLimitExceeded},
		{"cwd exact", InvocationInput{LogicalCWD: oneMiB}, nil},
		{"cwd plus one", InvocationInput{LogicalCWD: oneMiB + "x"}, ErrLimitExceeded},
		{"argv exact", InvocationInput{Args: []string{sixteenMiB}}, nil},
		{"argv plus one", InvocationInput{Args: []string{sixteenMiB + "x"}}, ErrLimitExceeded},
		{"environment key plus one", InvocationInput{Environment: []EnvironmentEntry{{Key: strings.Repeat("k", 64*1024+1)}}}, ErrLimitExceeded},
		{"environment value plus one", InvocationInput{Environment: []EnvironmentEntry{{Value: oneMiB + "x"}}}, ErrLimitExceeded},
		{"events exact", InvocationInput{OutputEvents: 4_194_304}, nil},
		{"events plus one", InvocationInput{OutputEvents: 4_194_305}, ErrLimitExceeded},
		{"output exact", InvocationInput{OutputBytes: 256 * 1024 * 1024}, nil},
		{"output plus one", InvocationInput{OutputBytes: 256*1024*1024 + 1}, ErrLimitExceeded},
	}
	for _, test := range cases {
		t.Run(test.name, func(t *testing.T) {
			err := validateInvocationInput(test.input)
			if !errors.Is(err, test.want) {
				t.Fatalf("limit error = %v, want %v", err, test.want)
			}
		})
	}
	environment := make([]EnvironmentEntry, 64)
	for index := range environment {
		environment[index].Value = oneMiB
	}
	if err := validateInvocationInput(InvocationInput{Environment: environment}); err != nil {
		t.Fatalf("environment exact: %v", err)
	}
	environment = append(environment, EnvironmentEntry{Value: "x"})
	if err := validateInvocationInput(InvocationInput{Environment: environment}); !errors.Is(err, ErrLimitExceeded) {
		t.Fatalf("environment plus one: %v", err)
	}
}

func TestMalformedFinishReceiptReconcilesReplacementOwner(t *testing.T) {
	commandBuilder, err := NewCommandBuilder("original")
	requireNoError(t, err)
	nativeCommandFinishReceiptHook = func(_ unsafe.Pointer, finished unsafe.Pointer, _ error) (unsafe.Pointer, unsafe.Pointer, error) {
		replacement, createErr := nativeCommandBuilderNew("replacement")
		requireNoError(t, createErr)
		return replacement, finished, ErrInvalidState
	}
	_, err = commandBuilder.Finish()
	nativeCommandFinishReceiptHook = nil
	if !errors.Is(err, ErrABIMismatch) {
		t.Fatalf("command malformed finish = %v", err)
	}
	requireNoError(t, commandBuilder.SetHelp("replacement remains live"))
	closeNoError(t, commandBuilder)

	groupBuilder, err := NewGroupBuilder("original-group")
	requireNoError(t, err)
	nativeGroupFinishReceiptHook = func(_ unsafe.Pointer, finished unsafe.Pointer, _ error) (unsafe.Pointer, unsafe.Pointer, error) {
		replacement, createErr := nativeGroupBuilderNew("replacement-group")
		requireNoError(t, createErr)
		return replacement, finished, ErrInvalidState
	}
	_, err = groupBuilder.Finish()
	nativeGroupFinishReceiptHook = nil
	if !errors.Is(err, ErrABIMismatch) {
		t.Fatalf("group malformed finish = %v", err)
	}
	requireNoError(t, groupBuilder.SetHelp("replacement remains live"))
	closeNoError(t, groupBuilder)
}

func TestMalformedOwnerReceiptsDestroyExactlyOnce(t *testing.T) {
	run := func(name string, kind nativeOwnerKind, operation func() error) {
		t.Run(name, func(t *testing.T) {
			destroys := 0
			nativeOwnerReceiptFaultHook = func(receiptKind nativeOwnerKind, result uint32, pointer unsafe.Pointer) (uint32, unsafe.Pointer) {
				if receiptKind == kind && result == 0 && pointer != nil {
					return uint32(ErrorInvalidState), pointer
				}
				return result, pointer
			}
			nativeDestroyObserver = func(destroyedKind nativeOwnerKind) {
				if destroyedKind == kind {
					destroys++
				}
			}
			defer func() {
				nativeOwnerReceiptFaultHook = nil
				nativeDestroyObserver = nil
			}()
			if err := operation(); !errors.Is(err, ErrABIMismatch) {
				t.Fatalf("malformed receipt error = %v", err)
			}
			if destroys != 1 {
				t.Fatalf("destroy count = %d", destroys)
			}
		})
	}

	run("value constructor", ownerValue, func() error {
		_, err := NewValue(Null())
		return err
	})
	run("command builder constructor", ownerCommandBuilder, func() error {
		_, err := NewCommandBuilder("malformed")
		return err
	})
	run("group builder constructor", ownerGroupBuilder, func() error {
		_, err := NewGroupBuilder("malformed")
		return err
	})

	graph, _ := buildCanonicalGraph(t, func(*CallbackContext) (CallbackResult, error) {
		return Return(String("value")), nil
	})
	defer graph.Close()
	run("invocation result", ownerInvocationResult, func() error {
		_, err := graph.Invoke(canonicalInput("tools", "greet", "Ada"))
		return err
	})
	result, err := graph.Invoke(canonicalInput("tools", "greet", "Ada"))
	requireNoError(t, err)
	defer result.Close()
	run("copied result value", ownerValue, func() error {
		_, err := result.Value()
		return err
	})
}
