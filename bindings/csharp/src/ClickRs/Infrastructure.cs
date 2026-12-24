using Microsoft.Win32.SafeHandles;
using System.Runtime.InteropServices;
using System.Text;

namespace ClickRs;

public enum ClickResultCode : uint
{
    Ok = NativeConstants.Ok,
    NullArgument = NativeConstants.ErrorNullArgument,
    InvalidArgument = NativeConstants.ErrorInvalidArgument,
    InvalidUtf8 = NativeConstants.ErrorInvalidUtf8,
    InvalidState = NativeConstants.ErrorInvalidState,
    LimitExceeded = NativeConstants.ErrorLimitExceeded,
    Unsupported = NativeConstants.ErrorUnsupported,
    Callback = NativeConstants.ErrorCallback,
    Host = NativeConstants.ErrorHost,
    Snapshot = NativeConstants.ErrorSnapshot,
    AbiMismatch = 0xffff_fffe,
    Panic = NativeConstants.ErrorPanic,
}

public sealed class ClickException : Exception
{
    internal ClickException(string operation, uint code)
        : base($"{operation} failed with {Map(code)} ({code}).")
    {
        NativeCode = code;
        ResultCode = Map(code);
    }

    private ClickException(string operation)
        : base($"{operation} returned a malformed ABI receipt.")
    {
        NativeCode = NativeConstants.Ok;
        ResultCode = ClickResultCode.AbiMismatch;
    }

    public ClickResultCode ResultCode { get; }
    public uint NativeCode { get; }

    internal static ClickException AbiMismatch(string operation) => new(operation);

    private static ClickResultCode Map(uint code) => code switch
    {
        NativeConstants.Ok => ClickResultCode.Ok,
        NativeConstants.ErrorNullArgument => ClickResultCode.NullArgument,
        NativeConstants.ErrorInvalidArgument => ClickResultCode.InvalidArgument,
        NativeConstants.ErrorInvalidUtf8 => ClickResultCode.InvalidUtf8,
        NativeConstants.ErrorInvalidState => ClickResultCode.InvalidState,
        NativeConstants.ErrorLimitExceeded => ClickResultCode.LimitExceeded,
        NativeConstants.ErrorUnsupported => ClickResultCode.Unsupported,
        NativeConstants.ErrorCallback => ClickResultCode.Callback,
        NativeConstants.ErrorHost => ClickResultCode.Host,
        NativeConstants.ErrorSnapshot => ClickResultCode.Snapshot,
        NativeConstants.ErrorPanic => ClickResultCode.Panic,
        _ => ClickResultCode.AbiMismatch,
    };
}

internal static class NativeCall
{
    internal static void Check(uint result, string operation)
    {
        if (result != NativeConstants.Ok)
        {
            throw new ClickException(operation, result);
        }
    }

    internal static void CheckOwnerReceipt(uint result, nint output, string operation)
    {
        if ((result == NativeConstants.Ok) != (output != 0))
        {
            throw ClickException.AbiMismatch(operation);
        }
        Check(result, operation);
    }

    internal static void CheckOutputReceipt(uint result, bool outputIsNonNeutral, string operation)
    {
        if (result != NativeConstants.Ok && outputIsNonNeutral)
        {
            throw ClickException.AbiMismatch(operation);
        }
        Check(result, operation);
    }
}

internal static class ManagedCallbackScope
{
    [ThreadStatic]
    private static int depth;

    internal static void Enter() => depth++;
    internal static void Exit() => depth--;

    internal static void ThrowIfActive()
    {
        if (depth != 0)
        {
            throw new InvalidOperationException("Click owner disposal is not permitted from a callback or userdata-release scope.");
        }
    }
}

internal abstract class NativeSafeHandle : SafeHandleZeroOrMinusOneIsInvalid
{
    protected NativeSafeHandle() : base(true) { }

    internal void Initialize(nint value) => SetHandle(value);
    internal void MarkConsumed() => SetHandleAsInvalid();
    internal void CleanupReplacement(nint value)
    {
        if (value != 0)
        {
            Release(ref value);
        }
    }

    protected sealed override bool ReleaseHandle()
    {
        try
        {
            Release(ref handle);
            return true;
        }
        catch
        {
            return false;
        }
    }

    protected abstract void Release(ref nint value);
}

internal readonly ref struct NativeHandleLease
{
    private readonly NativeSafeHandle owner;
    private readonly bool added;

    internal NativeHandleLease(NativeSafeHandle owner)
    {
        this.owner = owner;
        bool success = false;
        owner.DangerousAddRef(ref success);
        added = success;
        Pointer = owner.DangerousGetHandle();
    }

    internal nint Pointer { get; }

    public void Dispose()
    {
        if (added)
        {
            owner.DangerousRelease();
        }
    }
}

internal sealed class ValueHandle : NativeSafeHandle
{
    protected override unsafe void Release(ref nint value)
    {
        fixed (nint* pointer = &value)
        {
            NativeMethods.ValueDestroy(pointer);
        }
    }
}

internal sealed class CallbackAdapterHandle : NativeSafeHandle
{
    protected override unsafe void Release(ref nint value)
    {
        fixed (nint* pointer = &value)
        {
            NativeMethods.CallbackAdapterDestroy(pointer);
        }
    }
}

internal sealed class CommandBuilderHandle : NativeSafeHandle
{
    protected override unsafe void Release(ref nint value)
    {
        fixed (nint* pointer = &value)
        {
            NativeMethods.CommandBuilderDestroy(pointer);
        }
    }
}

internal sealed class GroupBuilderHandle : NativeSafeHandle
{
    protected override unsafe void Release(ref nint value)
    {
        fixed (nint* pointer = &value)
        {
            NativeMethods.GroupBuilderDestroy(pointer);
        }
    }
}

internal sealed class CommandHandle : NativeSafeHandle
{
    protected override unsafe void Release(ref nint value)
    {
        fixed (nint* pointer = &value)
        {
            NativeMethods.CommandDestroy(pointer);
        }
    }
}

internal sealed class InvocationResultHandle : NativeSafeHandle
{
    protected override unsafe void Release(ref nint value)
    {
        fixed (nint* pointer = &value)
        {
            NativeMethods.InvocationResultDestroy(pointer);
        }
    }
}

internal static class NativeText
{
    internal static readonly Encoding StrictUtf8 = new UTF8Encoding(false, true);
}

internal sealed class PinnedUtf8 : IDisposable
{
    private readonly byte[] bytes;
    private GCHandle pin;

    internal PinnedUtf8(string value, bool preserveEmptyPointer = false)
    {
        ArgumentNullException.ThrowIfNull(value);
        bytes = NativeText.StrictUtf8.GetBytes(value);
        if (bytes.Length != 0 || preserveEmptyPointer)
        {
            pin = GCHandle.Alloc(bytes.Length == 0 ? new byte[1] : bytes, GCHandleType.Pinned);
        }
    }

    internal unsafe NativeString StringView => new(
        pin.IsAllocated ? (byte*)pin.AddrOfPinnedObject() : null,
        checked((ulong)bytes.Length));

    internal unsafe NativeBytesView BytesView => new(
        pin.IsAllocated ? (byte*)pin.AddrOfPinnedObject() : null,
        checked((ulong)bytes.Length));

    public void Dispose()
    {
        if (pin.IsAllocated)
        {
            pin.Free();
        }
    }
}

internal static unsafe class NativeBuffers
{
    internal static void Free(ref NativeBuffer buffer)
    {
        fixed (NativeBuffer* pointer = &buffer)
        {
            NativeMethods.BufferFree(pointer);
        }
    }

    internal static byte[] CopyAndFree(ref NativeBuffer buffer)
    {
        try
        {
            if (!IsValidReceipt(buffer))
            {
                throw ClickException.AbiMismatch("native buffer receipt");
            }
            if (buffer.Length > int.MaxValue)
            {
                throw new ClickException("native buffer copy", NativeConstants.ErrorLimitExceeded);
            }
            return buffer.Length == 0
                ? []
                : new ReadOnlySpan<byte>(buffer.Data, checked((int)buffer.Length)).ToArray();
        }
        finally
        {
            Free(ref buffer);
        }
    }

    internal static bool IsValidReceipt(NativeBuffer buffer) =>
        (buffer.Data == null) == (buffer.Length == 0) && buffer.Length <= int.MaxValue;
}

public readonly record struct ClickAbiVersion(
    uint AbiMajor,
    uint AbiMinor,
    uint SnapshotMajor,
    uint SnapshotMinor,
    ulong FeatureFlags);

public static unsafe class ClickAbi
{
    public static ClickAbiVersion Validate()
    {
        ManagedCallbackScope.ThrowIfActive();
        return ClickRuntime.Version;
    }

    internal static ClickAbiVersion ValidateCore()
    {
        NativeAbiVersion version = default;
        NativeCall.Check(NativeMethods.AbiVersion(&version), "click_abi_version");
        if (version.AbiMajor != 1 || version.AbiMinor != 0 ||
            version.SnapshotMajor != 1 || version.SnapshotMinor != 0 ||
            (version.FeatureFlags & NativeConstants.RequiredFeatures) != NativeConstants.RequiredFeatures)
        {
            throw new PlatformNotSupportedException("The loaded click-rs library is not the required ABI 1.0 snapshot 1.0 surface.");
        }

        NativeAbiLayout layout = default;
        NativeCall.Check(NativeMethods.AbiLayout(&layout), "click_abi_layout");
        ValidateLayout(layout);
        NativeGraphAbiLayout graphLayout = default;
        NativeCall.Check(NativeMethods.GraphAbiLayout(&graphLayout), "click_graph_abi_layout");
        ValidateGraphLayout(graphLayout);
        return new(version.AbiMajor, version.AbiMinor, version.SnapshotMajor, version.SnapshotMinor, version.FeatureFlags);
    }

    private static void ValidateLayout(NativeAbiLayout layout)
    {
        uint[] expected =
        [
            320, 4, 4, 4,
            (uint)sizeof(NativeAbiVersion), 8, 0, 4, 8, 12, 16,
            (uint)sizeof(NativeBytesView), 8, 0, 8,
            (uint)sizeof(NativeString), 8, 0, 8,
            (uint)sizeof(NativeBuffer), 8, 0, 8,
            (uint)sizeof(NativeValueInput), 8, 0, 4, 8, 16,
            (uint)sizeof(NativeBoolOptionInput), 8, 0, 16, 32, 33,
            (uint)sizeof(NativeStringArgumentInput), 8, 0, 16, 32, 33,
            (uint)sizeof(NativeEnvironmentInput), 8, 0, 16,
            (uint)sizeof(NativeInvocationInput), 8, 0, 16, 24, 32, 40, 48, 64, 68, 72, 80,
            (uint)sizeof(NativeOutputEvent), 8, 0, 8, 12, 16, 17, 24, 32,
            (uint)sizeof(NativeCallbackContext), 8, 0, 8, 16, 24,
            (uint)sizeof(NativeCallbackDescriptor), 8, 0, 4, 8, 16, 24, 32,
        ];
        if (expected.Length != 80)
        {
            throw new InvalidOperationException("Managed ABI layout table is malformed.");
        }
        for (int index = 0; index < expected.Length; index++)
        {
            if (layout.Fields[index] != expected[index])
            {
                throw new PlatformNotSupportedException(
                    $"click-rs ABI layout mismatch at field {index}: native={layout.Fields[index]}, managed={expected[index]}.");
            }
        }
    }

    private static void ValidateGraphLayout(NativeGraphAbiLayout layout)
    {
        uint[] expected =
        [
            112, 4,
            (uint)sizeof(NativeCommandConfigInput), 8, 0, 8, 16, 32, 48, 64, 80, 96,
            (uint)sizeof(NativeGroupConfigInput), 8, 0, 8, 16, 32, 48, 64, 80, 96,
            (uint)sizeof(NativeCommandRegistrationInput), 8, 0, 16, 24, 32,
        ];
        if (expected.Length != 28)
        {
            throw new InvalidOperationException("Managed graph ABI layout table is malformed.");
        }
        for (int index = 0; index < expected.Length; index++)
        {
            if (layout.Fields[index] != expected[index])
            {
                throw new PlatformNotSupportedException(
                    $"click-rs graph ABI layout mismatch at field {index}: native={layout.Fields[index]}, managed={expected[index]}.");
            }
        }
    }
}

internal static class ClickRuntime
{
    private static readonly Lazy<ClickAbiVersion> Validated = new(
        ClickAbi.ValidateCore,
        LazyThreadSafetyMode.ExecutionAndPublication);

    internal static ClickAbiVersion Version => Validated.Value;
    internal static void EnsureAbi() => _ = Validated.Value;
}
