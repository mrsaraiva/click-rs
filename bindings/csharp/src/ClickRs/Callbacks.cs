using System.Runtime.CompilerServices;
using System.Runtime.ExceptionServices;
using System.Runtime.InteropServices;

namespace ClickRs;

public readonly record struct ClickCallbackIdentity(ulong AdapterId, ulong Generation, ulong ContextId);

public sealed record ClickCallbackFailure(ClickCallbackIdentity Identity, Exception Exception);

public delegate ClickCallbackResult ClickCommandCallback(ClickCallbackContext context);

internal readonly record struct CallbackAdapterReceiptPlan(
    bool IsValidSuccess,
    bool IsWellFormed,
    bool FreeManagedState,
    bool DestroyNativeAdapter)
{
    internal static CallbackAdapterReceiptPlan Analyze(uint receipt, nint output)
    {
        bool validSuccess = receipt == NativeConstants.Ok && output != 0;
        return new(
            validSuccess,
            IsWellFormed: validSuccess || (receipt != NativeConstants.Ok && output == 0),
            FreeManagedState: output == 0,
            DestroyNativeAdapter: receipt != NativeConstants.Ok && output != 0);
    }
}

internal unsafe delegate uint CallbackAdapterNewOperation(
    NativeCallbackDescriptor descriptor,
    nint* output);

internal static unsafe class CallbackAdapterConstruction
{
    internal static nint Execute(
        NativeCallbackDescriptor descriptor,
        CallbackAdapterNewOperation operation,
        Action freeManagedState,
        Action<nint> destroyNativeAdapter)
    {
        nint output = 0;
        uint receipt;
        try
        {
            receipt = operation(descriptor, &output);
        }
        catch
        {
            freeManagedState();
            throw;
        }

        CallbackAdapterReceiptPlan plan = CallbackAdapterReceiptPlan.Analyze(receipt, output);
        if (plan.IsValidSuccess)
        {
            return output;
        }
        if (plan.FreeManagedState)
        {
            freeManagedState();
        }
        if (plan.DestroyNativeAdapter)
        {
            destroyNativeAdapter(output);
        }
        if (!plan.IsWellFormed)
        {
            throw ClickException.AbiMismatch("click_callback_adapter_new");
        }
        if (receipt != NativeConstants.Ok)
        {
            NativeCall.Check(receipt, "click_callback_adapter_new");
        }
        throw ClickException.AbiMismatch("click_callback_adapter_new");
    }
}

public abstract record ClickCallbackResult
{
    private ClickCallbackResult() { }

    public static ClickCallbackResult Null() => new ValueResult(new(NativeConstants.ValueNull, 0, null, null));
    public static ClickCallbackResult Boolean(bool value) => new ValueResult(new(NativeConstants.ValueBool, value ? 1 : 0, null, null));
    public static ClickCallbackResult Integer(long value) => new ValueResult(new(NativeConstants.ValueI64, value, null, null));
    public static ClickCallbackResult String(string value)
    {
        ArgumentNullException.ThrowIfNull(value);
        return new ValueResult(new(NativeConstants.ValueString, 0, value, null));
    }
    public static ClickCallbackResult Bytes(ReadOnlySpan<byte> value) => new ValueResult(new(NativeConstants.ValueBytes, 0, null, value.ToArray()));
    public static ClickCallbackResult Exit(int code) => code is >= 0 and <= 255
        ? new ExitResult(code)
        : throw new ArgumentOutOfRangeException(nameof(code), code, "Exit code must be between 0 and 255.");

    internal abstract unsafe uint Publish(NativeCallbackContext context);

    private sealed record ValueResult(CallbackValue Value) : ClickCallbackResult
    {
        internal override unsafe uint Publish(NativeCallbackContext context)
        {
            if (Value.Text is not null)
            {
                using PinnedUtf8 text = new(Value.Text);
                return NativeMethods.CallbackValueSet(context, new NativeValueInput
                {
                    Tag = Value.Tag,
                    Integer = Value.Integer,
                    Bytes = text.BytesView,
                });
            }
            if (Value.Bytes is not null)
            {
                fixed (byte* pointer = Value.Bytes)
                {
                    return NativeMethods.CallbackValueSet(context, new NativeValueInput
                    {
                        Tag = Value.Tag,
                        Integer = Value.Integer,
                        Bytes = new(pointer, checked((ulong)Value.Bytes.Length)),
                    });
                }
            }
            return NativeMethods.CallbackValueSet(context, new NativeValueInput
            {
                Tag = Value.Tag,
                Integer = Value.Integer,
            });
        }
    }

    private sealed record ExitResult(int Code) : ClickCallbackResult
    {
        internal override unsafe uint Publish(NativeCallbackContext context) => NativeMethods.CallbackExit(context, Code);
    }

    internal bool IsExit => this is ExitResult;
}

internal sealed class CallbackContextState(NativeCallbackContext native)
{
    private int active = 1;
    private readonly int ownerThread = Environment.CurrentManagedThreadId;

    internal NativeCallbackContext Native { get; } = native;
    internal bool IsCurrent =>
        Volatile.Read(ref active) != 0 && ownerThread == Environment.CurrentManagedThreadId;
    internal void Tombstone() => Volatile.Write(ref active, 0);
}

public readonly struct ClickCallbackContext
{
    private readonly CallbackContextState? state;

    internal ClickCallbackContext(CallbackContextState state) => this.state = state;

    public ClickCallbackIdentity Identity
    {
        get
        {
            NativeCallbackContext native = Native;
            return new(native.AdapterId, native.Generation, native.ContextId);
        }
    }

    public void WriteStdout(string text) => WriteText(ClickOutputStream.Stdout, text);
    public void WriteStderr(string text) => WriteText(ClickOutputStream.Stderr, text);

    public unsafe void Write(ClickOutputStream stream, ReadOnlySpan<byte> bytes)
    {
        fixed (byte* pointer = bytes)
        {
            NativeCall.Check(
                NativeMethods.CallbackOutputWrite(Native, (uint)stream, new(pointer, checked((ulong)bytes.Length))),
                "click_callback_output_write");
        }
    }

    private unsafe void WriteText(ClickOutputStream stream, string text)
    {
        using PinnedUtf8 pinned = new(text);
        NativeCall.Check(
            NativeMethods.CallbackOutputWrite(Native, (uint)stream, pinned.BytesView),
            "click_callback_output_write");
    }

    private NativeCallbackContext Native => state is { IsCurrent: true } active
        ? active.Native
        : throw new InvalidOperationException("This callback context is no longer active.");
}

internal sealed class CallbackState(
    ClickCommandCallback callback,
    Action<ClickCallbackFailure>? onException,
    Action? onReleased)
{
    internal ClickCommandCallback Callback { get; } = callback;
    internal Action<ClickCallbackFailure>? OnException { get; } = onException;
    internal Action? OnReleased { get; } = onReleased;
}

internal static class ManagedCallbackExceptions
{
    [ThreadStatic]
    private static ClickCallbackFailure? failure;

    internal static void BeginInvocation() => failure = null;
    internal static void Record(ClickCallbackFailure value) => failure ??= value;
    internal static ClickCallbackFailure? Take()
    {
        ClickCallbackFailure? value = failure;
        failure = null;
        return value;
    }

    internal static void Rethrow(ClickCallbackFailure failure) =>
        ExceptionDispatchInfo.Capture(failure.Exception).Throw();
}

internal sealed unsafe class CallbackAdapter : IDisposable
{
    private readonly CallbackAdapterHandle handle;

    private CallbackAdapter(CallbackAdapterHandle handle, CallbackState state)
    {
        this.handle = handle;
        State = state;
    }

    internal CallbackState State { get; }

    internal static CallbackAdapter Create(
        ClickCommandCallback callback,
        Action<ClickCallbackFailure>? onException,
        Action? onReleased)
    {
        ArgumentNullException.ThrowIfNull(callback);
        CallbackState state = new(callback, onException, onReleased);
        GCHandle stateHandle = GCHandle.Alloc(state);
        NativeCallbackDescriptor descriptor = new()
        {
            StructSize = checked((uint)sizeof(NativeCallbackDescriptor)),
            Userdata = GCHandle.ToIntPtr(stateHandle),
            Invoke = &Invoke,
            Drop = &Drop,
        };
        nint output = CallbackAdapterConstruction.Execute(
            descriptor,
            NativeMethods.CallbackAdapterNew,
            stateHandle.Free,
            pointer =>
            {
                CallbackAdapterHandle unexpected = new();
                unexpected.CleanupReplacement(pointer);
            });
        CallbackAdapterHandle owner = new();
        owner.Initialize(output);
        return new(owner, state);
    }

    internal NativeHandleLease Lease() => new(handle);

    public void Dispose() => handle.Dispose();

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static uint Invoke(nint userdata, NativeCallbackContext context)
    {
        CallbackState? state = null;
        CallbackContextState? contextState = null;
        ManagedCallbackScope.Enter();
        try
        {
            state = (CallbackState)GCHandle.FromIntPtr(userdata).Target!;
            contextState = new(context);
            ClickCallbackResult result = state.Callback(new ClickCallbackContext(contextState))
                ?? throw new InvalidOperationException("A Click callback returned null instead of an explicit result.");
            uint publication = result.Publish(context);
            if (publication != NativeConstants.Ok)
            {
                throw new ClickException("callback result publication", publication);
            }
            return result.IsExit ? NativeConstants.CallbackControl : NativeConstants.CallbackOk;
        }
        catch (Exception exception)
        {
            ClickCallbackFailure failure = new(
                new(context.AdapterId, context.Generation, context.ContextId),
                exception);
            if (state?.OnException is { } handler)
            {
                try
                {
                    handler(failure);
                }
                catch
                {
                }
            }
            ManagedCallbackExceptions.Record(failure);
            return NativeConstants.CallbackError;
        }
        finally
        {
            contextState?.Tombstone();
            ManagedCallbackScope.Exit();
        }
    }

    [UnmanagedCallersOnly(CallConvs = [typeof(CallConvCdecl)])]
    private static void Drop(nint userdata)
    {
        ManagedCallbackScope.Enter();
        try
        {
            GCHandle stateHandle = GCHandle.FromIntPtr(userdata);
            CallbackState? state = stateHandle.Target as CallbackState;
            stateHandle.Free();
            try
            {
                state?.OnReleased?.Invoke();
            }
            catch
            {
            }
        }
        catch
        {
        }
        finally
        {
            ManagedCallbackScope.Exit();
        }
    }
}
