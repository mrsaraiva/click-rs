namespace ClickRs;

public enum ClickValueKind : uint
{
    Null = NativeConstants.ValueNull,
    Boolean = NativeConstants.ValueBool,
    Integer = NativeConstants.ValueI64,
    Float = NativeConstants.ValueF64,
    String = NativeConstants.ValueString,
    Bytes = NativeConstants.ValueBytes,
    DateTime = NativeConstants.ValueDateTime,
    Uuid = NativeConstants.ValueUuid,
    List = NativeConstants.ValueList,
    Tuple = NativeConstants.ValueTuple,
    Map = NativeConstants.ValueMap,
}

public sealed unsafe class ClickValue : IDisposable
{
    private readonly ValueHandle handle;

    private ClickValue(ValueHandle handle) => this.handle = handle;

    public static ClickValue Null()
    {
        ManagedCallbackScope.ThrowIfActive();
        return Create(NativeConstants.ValueNull, 0, []);
    }
    public static ClickValue From(bool value)
    {
        ManagedCallbackScope.ThrowIfActive();
        return Create(NativeConstants.ValueBool, value ? 1 : 0, []);
    }
    public static ClickValue From(long value)
    {
        ManagedCallbackScope.ThrowIfActive();
        return Create(NativeConstants.ValueI64, value, []);
    }
    public static ClickValue From(string value)
    {
        ManagedCallbackScope.ThrowIfActive();
        using PinnedUtf8 bytes = new(value);
        return Create(NativeConstants.ValueString, 0, bytes.BytesView);
    }
    public static ClickValue From(ReadOnlySpan<byte> value)
    {
        ManagedCallbackScope.ThrowIfActive();
        fixed (byte* pointer = value)
        {
            return Create(NativeConstants.ValueBytes, 0, new NativeBytesView(pointer, checked((ulong)value.Length)));
        }
    }

    public ClickValueKind Kind
    {
        get
        {
            ManagedCallbackScope.ThrowIfActive();
            using NativeHandleLease lease = new(handle);
            uint value = 0;
            NativeCall.Check(NativeMethods.ValueTag(lease.Pointer, &value), "click_value_tag");
            return value is >= NativeConstants.ValueNull and <= NativeConstants.ValueMap
                ? (ClickValueKind)value
                : throw ClickException.AbiMismatch("click_value_tag receipt");
        }
    }

    public bool AsBoolean()
    {
        ManagedCallbackScope.ThrowIfActive();
        using NativeHandleLease lease = new(handle);
        byte value = 0;
        NativeCall.Check(NativeMethods.ValueGetBool(lease.Pointer, &value), "click_value_get_bool");
        if (value > 1)
        {
            throw ClickException.AbiMismatch("click_value_get_bool receipt");
        }
        return value == 1;
    }

    public long AsInteger()
    {
        ManagedCallbackScope.ThrowIfActive();
        using NativeHandleLease lease = new(handle);
        long value = 0;
        NativeCall.Check(NativeMethods.ValueGetI64(lease.Pointer, &value), "click_value_get_i64");
        return value;
    }

    public string AsString()
    {
        ManagedCallbackScope.ThrowIfActive();
        return NativeText.StrictUtf8.GetString(CopyBuffer(NativeMethods.ValueCopyString, "click_value_copy_string"));
    }
    public byte[] AsBytes()
    {
        ManagedCallbackScope.ThrowIfActive();
        return CopyBuffer(NativeMethods.ValueCopyBytes, "click_value_copy_bytes");
    }

    public void Dispose()
    {
        ManagedCallbackScope.ThrowIfActive();
        handle.Dispose();
    }

    internal static ClickValue FromOwned(nint pointer)
    {
        ValueHandle handle = new();
        handle.Initialize(pointer);
        return new(handle);
    }

    internal CallbackValue SnapshotForCallback() => Kind switch
    {
        ClickValueKind.Null => new(NativeConstants.ValueNull, 0, null, null),
        ClickValueKind.Boolean => new(NativeConstants.ValueBool, AsBoolean() ? 1 : 0, null, null),
        ClickValueKind.Integer => new(NativeConstants.ValueI64, AsInteger(), null, null),
        ClickValueKind.String => new(NativeConstants.ValueString, 0, AsString(), null),
        ClickValueKind.Bytes => new(NativeConstants.ValueBytes, 0, null, AsBytes()),
        _ => throw new NotSupportedException($"Value kind {Kind} is not projected by ABI v1."),
    };

    private static ClickValue Create(uint tag, long integer, ReadOnlySpan<byte> bytes)
    {
        fixed (byte* pointer = bytes)
        {
            return Create(tag, integer, new NativeBytesView(pointer, checked((ulong)bytes.Length)));
        }
    }

    private static ClickValue Create(uint tag, long integer, NativeBytesView bytes)
    {
        ClickRuntime.EnsureAbi();
        NativeValueInput input = new() { Tag = tag, Integer = integer, Bytes = bytes };
        nint output = 0;
        uint receipt = NativeMethods.ValueNew(input, &output);
        if (receipt != NativeConstants.Ok)
        {
            ValueHandle unexpected = new();
            unexpected.CleanupReplacement(output);
        }
        NativeCall.CheckOwnerReceipt(receipt, output, "click_value_new");
        return FromOwned(output);
    }

    private delegate uint BufferCopy(nint value, NativeBuffer* output);

    private byte[] CopyBuffer(BufferCopy operation, string name)
    {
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

internal readonly record struct CallbackValue(uint Tag, long Integer, string? Text, byte[]? Bytes);
