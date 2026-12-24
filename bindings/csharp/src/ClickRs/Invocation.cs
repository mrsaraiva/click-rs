namespace ClickRs;

public enum ClickPathFlavor : uint
{
    Posix = NativeConstants.PathPosix,
    Windows = NativeConstants.PathWindows,
}

public enum ClickInvocationOutcome : uint
{
    Completed = NativeConstants.OutcomeCompleted,
    Help = NativeConstants.OutcomeHelp,
    Version = NativeConstants.OutcomeVersion,
    ExplicitExit = NativeConstants.OutcomeExplicitExit,
    Error = NativeConstants.OutcomeError,
}

public enum ClickOutputStream : uint
{
    Stdout = NativeConstants.Stdout,
    Stderr = NativeConstants.Stderr,
}

public enum ClickOutputOrigin : uint
{
    Click = 1,
    CommandCallback = 2,
    InteractiveEcho = 3,
    ExternalRenderer = 4,
}

public sealed record ClickOutputEvent(
    ulong Sequence,
    ClickOutputStream Stream,
    ClickOutputOrigin Origin,
    bool FlushAfter,
    ulong DeliveredPrefixBytes,
    byte[] Bytes)
{
    public string Text => NativeText.StrictUtf8.GetString(Bytes);
}

public sealed class ClickInvocation
{
    public string ProgramName { get; init; } = "click-rs";
    public IReadOnlyList<string> Arguments { get; init; } = [];
    public IReadOnlyDictionary<string, string> Environment { get; init; } = new Dictionary<string, string>();
    public string LogicalCwd { get; init; } = "/";
    public ClickPathFlavor PathFlavor { get; init; } = ClickPathFlavor.Posix;
    public ulong OutputEventLimit { get; init; } = 4096;
    public ulong OutputByteLimit { get; init; } = 16 * 1024 * 1024;

    internal unsafe ClickInvocationResult Invoke(nint command)
    {
        ArgumentNullException.ThrowIfNull(ProgramName);
        ArgumentNullException.ThrowIfNull(Arguments);
        ArgumentNullException.ThrowIfNull(Environment);
        ArgumentNullException.ThrowIfNull(LogicalCwd);

        List<PinnedUtf8> pins = [];
        try
        {
            PinnedUtf8 program = Pin(ProgramName, pins);
            PinnedUtf8 cwd = Pin(LogicalCwd, pins);
            NativeString[] argv = new NativeString[Arguments.Count];
            for (int index = 0; index < argv.Length; index++)
            {
                argv[index] = Pin(Arguments[index], pins).StringView;
            }

            NativeEnvironmentInput[] environment = new NativeEnvironmentInput[Environment.Count];
            int environmentIndex = 0;
            foreach ((string key, string value) in Environment)
            {
                environment[environmentIndex++] = new()
                {
                    Key = Pin(key, pins).StringView,
                    Value = Pin(value, pins).StringView,
                };
            }

            fixed (NativeString* argvPointer = argv)
            fixed (NativeEnvironmentInput* environmentPointer = environment)
            {
                NativeInvocationInput input = new()
                {
                    ProgramName = program.StringView,
                    Argv = argv.Length == 0 ? null : argvPointer,
                    ArgvLength = checked((ulong)argv.Length),
                    Environment = environment.Length == 0 ? null : environmentPointer,
                    EnvironmentLength = checked((ulong)environment.Length),
                    LogicalCwd = cwd.StringView,
                    PathFlavor = (uint)PathFlavor,
                    OutputEvents = OutputEventLimit,
                    OutputBytes = OutputByteLimit,
                };
                nint output = 0;
                ManagedCallbackExceptions.BeginInvocation();
                try
                {
                    uint receipt = NativeMethods.CommandInvoke(command, input, &output);
                    ClickCallbackFailure? callbackFailure = ManagedCallbackExceptions.Take();
                    if (receipt != NativeConstants.Ok)
                    {
                        nint receiptOutput = output;
                        DestroyUnexpectedResult(ref output);
                        NativeCall.CheckOwnerReceipt(receipt, receiptOutput, "click_command_invoke");
                    }
                    if (callbackFailure is not null)
                    {
                        DestroyUnexpectedResult(ref output);
                        ManagedCallbackExceptions.Rethrow(callbackFailure);
                    }
                    if (output == 0)
                    {
                        throw ClickException.AbiMismatch("click_command_invoke");
                    }
                    InvocationResultHandle owner = new();
                    owner.Initialize(output);
                    return new(owner);
                }
                finally
                {
                    _ = ManagedCallbackExceptions.Take();
                }
            }
        }
        finally
        {
            foreach (PinnedUtf8 pin in pins)
            {
                pin.Dispose();
            }
        }
    }

    private static unsafe void DestroyUnexpectedResult(ref nint value)
    {
        if (value == 0)
        {
            return;
        }
        fixed (nint* pointer = &value)
        {
            NativeMethods.InvocationResultDestroy(pointer);
        }
    }

    private static PinnedUtf8 Pin(string value, List<PinnedUtf8> pins)
    {
        PinnedUtf8 pin = new(value);
        pins.Add(pin);
        return pin;
    }
}

public sealed unsafe class ClickInvocationResult : IDisposable
{
    private readonly InvocationResultHandle handle;

    internal ClickInvocationResult(InvocationResultHandle handle) => this.handle = handle;

    public ulong Id
    {
        get
        {
            ulong value = ReadU64(NativeMethods.InvocationResultId, "click_invocation_result_id");
            return value != 0
                ? value
                : throw ClickException.AbiMismatch("click_invocation_result_id receipt");
        }
    }

    public ClickInvocationOutcome Outcome
    {
        get
        {
            ManagedCallbackScope.ThrowIfActive();
            using NativeHandleLease lease = new(handle);
            uint value = 0;
            NativeCall.Check(NativeMethods.InvocationResultOutcome(lease.Pointer, &value), "click_invocation_result_outcome");
            if (value is < NativeConstants.OutcomeCompleted or > NativeConstants.OutcomeError)
            {
                throw ClickException.AbiMismatch("click_invocation_result_outcome receipt");
            }
            return (ClickInvocationOutcome)value;
        }
    }

    public int ExitCode
    {
        get
        {
            ManagedCallbackScope.ThrowIfActive();
            using NativeHandleLease lease = new(handle);
            int value = 0;
            NativeCall.Check(NativeMethods.InvocationResultExitCode(lease.Pointer, &value), "click_invocation_result_exit_code");
            if (value is < 0 or > 255)
            {
                throw ClickException.AbiMismatch("click_invocation_result_exit_code receipt");
            }
            return value;
        }
    }

    public ClickValue CompletedValue()
    {
        ManagedCallbackScope.ThrowIfActive();
        using NativeHandleLease lease = new(handle);
        nint output = 0;
        uint receipt = NativeMethods.InvocationResultCopyValue(lease.Pointer, &output);
        if (receipt != NativeConstants.Ok)
        {
            ValueHandle unexpected = new();
            unexpected.CleanupReplacement(output);
        }
        NativeCall.CheckOwnerReceipt(receipt, output, "click_invocation_result_copy_value");
        return ClickValue.FromOwned(output);
    }

    public IReadOnlyList<ClickOutputEvent> Events
    {
        get
        {
            ManagedCallbackScope.ThrowIfActive();
            using NativeHandleLease lease = new(handle);
            ulong count = 0;
            NativeCall.Check(NativeMethods.InvocationResultEventCount(lease.Pointer, &count), "click_invocation_result_event_count");
            if (count > 4_194_304 || count > int.MaxValue)
            {
                throw ClickException.AbiMismatch("output event count receipt");
            }
            List<ClickOutputEvent> events = new(checked((int)count));
            for (ulong index = 0; index < count; index++)
            {
                NativeOutputEvent native = default;
                try
                {
                    uint receipt = NativeMethods.InvocationResultEvent(lease.Pointer, index, &native);
                    NativeCall.CheckOutputReceipt(
                        receipt,
                        !IsNeutralEvent(native),
                        "click_invocation_result_event");
                    ValidateEvent(native, index);
                    byte[] bytes = native.Bytes.Length == 0
                        ? []
                        : new ReadOnlySpan<byte>(native.Bytes.Data, checked((int)native.Bytes.Length)).ToArray();
                    events.Add(new(
                        native.Sequence,
                        (ClickOutputStream)native.Stream,
                        (ClickOutputOrigin)native.Origin,
                        native.FlushAfter != 0,
                        native.DeliveredPrefixBytes,
                        bytes));
                }
                finally
                {
                    NativeMethods.OutputEventDestroy(&native);
                }
            }
            return events;
        }
    }

    public byte[] Stdout => CopyBuffer(NativeMethods.InvocationResultCopyStdout, "click_invocation_result_copy_stdout");
    public byte[] Stderr => CopyBuffer(NativeMethods.InvocationResultCopyStderr, "click_invocation_result_copy_stderr");
    public byte[] Combined => CopyBuffer(NativeMethods.InvocationResultCopyCombined, "click_invocation_result_copy_combined");
    public byte[] Snapshot() => CopyBuffer(NativeMethods.InvocationResultSnapshot, "click_invocation_result_snapshot");

    public string StdoutText => NativeText.StrictUtf8.GetString(Stdout);
    public string StderrText => NativeText.StrictUtf8.GetString(Stderr);
    public string CombinedText => NativeText.StrictUtf8.GetString(Combined);

    public void Dispose()
    {
        ManagedCallbackScope.ThrowIfActive();
        handle.Dispose();
    }

    private delegate uint ReadU64Operation(nint value, ulong* output);
    private delegate uint BufferOperation(nint value, NativeBuffer* output);

    internal static void ValidateEvent(NativeOutputEvent value, ulong expectedSequence)
    {
        bool reservedIsZero = true;
        for (int index = 0; index < 7; index++)
        {
            reservedIsZero &= value.Reserved[index] == 0;
        }
        bool valid = value.Sequence == expectedSequence &&
            value.Stream is NativeConstants.Stdout or NativeConstants.Stderr &&
            value.Origin is >= 1 and <= 4 &&
            value.FlushAfter <= 1 &&
            reservedIsZero &&
            value.DeliveredPrefixBytes <= value.Bytes.Length &&
            ((value.Bytes.Data == null) == (value.Bytes.Length == 0)) &&
            value.Bytes.Length <= int.MaxValue;
        if (!valid)
        {
            throw ClickException.AbiMismatch("click_invocation_result_event receipt");
        }
    }

    private static bool IsNeutralEvent(NativeOutputEvent value)
    {
        bool reservedIsZero = true;
        for (int index = 0; index < 7; index++)
        {
            reservedIsZero &= value.Reserved[index] == 0;
        }
        return value.Sequence == 0 && value.Stream == 0 && value.Origin == 0 &&
            value.FlushAfter == 0 && reservedIsZero && value.DeliveredPrefixBytes == 0 &&
            value.Bytes.Data == null && value.Bytes.Length == 0;
    }

    private ulong ReadU64(ReadU64Operation operation, string name)
    {
        ManagedCallbackScope.ThrowIfActive();
        using NativeHandleLease lease = new(handle);
        ulong output = 0;
        NativeCall.Check(operation(lease.Pointer, &output), name);
        return output;
    }

    private byte[] CopyBuffer(BufferOperation operation, string name)
    {
        ManagedCallbackScope.ThrowIfActive();
        using NativeHandleLease lease = new(handle);
        NativeBuffer output = default;
        uint receipt = operation(lease.Pointer, &output);
        if (receipt != NativeConstants.Ok)
        {
            bool outputIsNonNeutral = output.Data != null || output.Length != 0;
            NativeBuffers.Free(ref output);
            NativeCall.CheckOutputReceipt(receipt, outputIsNonNeutral, name);
        }
        return NativeBuffers.CopyAndFree(ref output);
    }
}
