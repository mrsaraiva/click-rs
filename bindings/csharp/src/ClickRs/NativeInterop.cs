using System.Reflection;
using System.Runtime.CompilerServices;
using System.Runtime.InteropServices;

namespace ClickRs;

[StructLayout(LayoutKind.Sequential)]
internal struct NativeAbiVersion
{
    internal uint AbiMajor;
    internal uint AbiMinor;
    internal uint SnapshotMajor;
    internal uint SnapshotMinor;
    internal ulong FeatureFlags;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeAbiLayout
{
    internal fixed uint Fields[80];
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeGraphAbiLayout
{
    internal fixed uint Fields[28];
}

[StructLayout(LayoutKind.Sequential)]
internal readonly unsafe struct NativeBytesView(byte* data, ulong length)
{
    internal readonly byte* Data = data;
    internal readonly ulong Length = length;
}

[StructLayout(LayoutKind.Sequential)]
internal readonly unsafe struct NativeString(byte* data, ulong length)
{
    internal readonly byte* Data = data;
    internal readonly ulong Length = length;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeBuffer
{
    internal byte* Data;
    internal ulong Length;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeValueInput
{
    internal uint Tag;
    internal uint Reserved;
    internal long Integer;
    internal NativeBytesView Bytes;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeBoolOptionInput
{
    internal NativeString Name;
    internal NativeString Help;
    internal byte Required;
    internal fixed byte Reserved[7];
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeStringArgumentInput
{
    internal NativeString Name;
    internal NativeString Help;
    internal byte Required;
    internal fixed byte Reserved[7];
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeCommandConfigInput
{
    internal ulong Present;
    internal ulong Flags;
    internal NativeString Help;
    internal NativeString Epilog;
    internal NativeString ShortHelp;
    internal NativeString OptionsMetavar;
    internal NativeString Deprecated;
    internal fixed ulong Reserved[4];
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeGroupConfigInput
{
    internal ulong Present;
    internal ulong Flags;
    internal NativeString Help;
    internal NativeString Epilog;
    internal NativeString ShortHelp;
    internal NativeString Deprecated;
    internal NativeString SubcommandMetavar;
    internal fixed ulong Reserved[4];
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeCommandRegistrationInput
{
    internal NativeString Name;
    internal NativeString* Aliases;
    internal ulong AliasesLength;
    internal fixed ulong Reserved[4];
}

[StructLayout(LayoutKind.Sequential)]
internal struct NativeEnvironmentInput
{
    internal NativeString Key;
    internal NativeString Value;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeInvocationInput
{
    internal NativeString ProgramName;
    internal NativeString* Argv;
    internal ulong ArgvLength;
    internal NativeEnvironmentInput* Environment;
    internal ulong EnvironmentLength;
    internal NativeString LogicalCwd;
    internal uint PathFlavor;
    internal uint Reserved;
    internal ulong OutputEvents;
    internal ulong OutputBytes;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeOutputEvent
{
    internal ulong Sequence;
    internal uint Stream;
    internal uint Origin;
    internal byte FlushAfter;
    internal fixed byte Reserved[7];
    internal ulong DeliveredPrefixBytes;
    internal NativeBuffer Bytes;
}

[StructLayout(LayoutKind.Sequential)]
internal readonly struct NativeCallbackContext
{
    internal readonly ulong AdapterId;
    internal readonly ulong Generation;
    internal readonly ulong ContextId;
    internal readonly ulong Reserved;
}

[StructLayout(LayoutKind.Sequential)]
internal unsafe struct NativeCallbackDescriptor
{
    internal uint StructSize;
    internal uint Flags;
    internal nint Userdata;
    internal delegate* unmanaged[Cdecl]<nint, NativeCallbackContext, uint> Invoke;
    internal delegate* unmanaged[Cdecl]<nint, void> Drop;
    internal fixed ulong Reserved[2];
}

internal static class NativeConstants
{
    internal const uint Ok = 0;
    internal const uint ErrorNullArgument = 1;
    internal const uint ErrorInvalidArgument = 2;
    internal const uint ErrorInvalidUtf8 = 3;
    internal const uint ErrorInvalidState = 4;
    internal const uint ErrorLimitExceeded = 5;
    internal const uint ErrorUnsupported = 6;
    internal const uint ErrorCallback = 7;
    internal const uint ErrorHost = 8;
    internal const uint ErrorSnapshot = 9;
    internal const uint ErrorPanic = uint.MaxValue;

    internal const uint CallbackOk = 0;
    internal const uint CallbackError = 1;
    internal const uint CallbackControl = 2;

    internal const uint ValueNull = 1;
    internal const uint ValueBool = 2;
    internal const uint ValueI64 = 3;
    internal const uint ValueF64 = 4;
    internal const uint ValueString = 5;
    internal const uint ValueBytes = 6;
    internal const uint ValueDateTime = 7;
    internal const uint ValueUuid = 8;
    internal const uint ValueList = 9;
    internal const uint ValueTuple = 10;
    internal const uint ValueMap = 11;

    internal const uint OutcomeCompleted = 1;
    internal const uint OutcomeHelp = 2;
    internal const uint OutcomeVersion = 3;
    internal const uint OutcomeExplicitExit = 4;
    internal const uint OutcomeError = 5;

    internal const uint Stdout = 1;
    internal const uint Stderr = 2;
    internal const uint PathPosix = 1;
    internal const uint PathWindows = 2;

    internal const ulong CommandHelp = 1UL << 0;
    internal const ulong CommandEpilog = 1UL << 1;
    internal const ulong CommandShortHelp = 1UL << 2;
    internal const ulong CommandOptionsMetavar = 1UL << 3;
    internal const ulong CommandDeprecated = 1UL << 4;
    internal const ulong CommandAddHelpOption = 1UL << 16;
    internal const ulong CommandNoArgsIsHelp = 1UL << 17;
    internal const ulong CommandHidden = 1UL << 18;
    internal const ulong CommandAllowExtraArgs = 1UL << 19;
    internal const ulong CommandAllowInterspersedArgs = 1UL << 20;
    internal const ulong CommandIgnoreUnknownOptions = 1UL << 21;

    internal const ulong GroupHelp = 1UL << 0;
    internal const ulong GroupEpilog = 1UL << 1;
    internal const ulong GroupShortHelp = 1UL << 2;
    internal const ulong GroupDeprecated = 1UL << 3;
    internal const ulong GroupSubcommandMetavar = 1UL << 4;
    internal const ulong GroupAddHelpOption = 1UL << 16;
    internal const ulong GroupNoArgsIsHelp = 1UL << 17;
    internal const ulong GroupHidden = 1UL << 18;
    internal const ulong GroupChain = 1UL << 19;
    internal const ulong GroupInvokeWithoutCommand = 1UL << 20;
    internal const ulong GroupSubcommandRequired = 1UL << 21;

    internal const int GraphMaxChildren = 4096;

    internal const ulong RequiredFeatures = 0x3f;
}

internal static unsafe partial class NativeMethods
{
    private const string Library = NativeLibraryResolver.LogicalName;

    [LibraryImport(Library, EntryPoint = "click_abi_version")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint AbiVersion(NativeAbiVersion* output);

    [LibraryImport(Library, EntryPoint = "click_abi_layout")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint AbiLayout(NativeAbiLayout* output);

    [LibraryImport(Library, EntryPoint = "click_graph_abi_layout")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint GraphAbiLayout(NativeGraphAbiLayout* output);

    [LibraryImport(Library, EntryPoint = "click_buffer_copy")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint BufferCopy(NativeBytesView value, NativeBuffer* output);

    [LibraryImport(Library, EntryPoint = "click_buffer_free")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial void BufferFree(NativeBuffer* value);

    [LibraryImport(Library, EntryPoint = "click_callback_value_set")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CallbackValueSet(NativeCallbackContext context, NativeValueInput value);

    [LibraryImport(Library, EntryPoint = "click_callback_exit")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CallbackExit(NativeCallbackContext context, int code);

    [LibraryImport(Library, EntryPoint = "click_callback_adapter_new")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CallbackAdapterNew(NativeCallbackDescriptor descriptor, nint* output);

    [LibraryImport(Library, EntryPoint = "click_callback_output_write")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CallbackOutputWrite(NativeCallbackContext context, uint stream, NativeBytesView bytes);

    [LibraryImport(Library, EntryPoint = "click_callback_adapter_destroy")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial void CallbackAdapterDestroy(nint* value);

    [LibraryImport(Library, EntryPoint = "click_command_builder_new")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandBuilderNew(NativeString name, nint* output);

    [LibraryImport(Library, EntryPoint = "click_command_builder_set_callback")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandBuilderSetCallback(nint builder, nint adapter);

    [LibraryImport(Library, EntryPoint = "click_command_builder_set_help")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandBuilderSetHelp(nint builder, NativeString help);

    [LibraryImport(Library, EntryPoint = "click_command_builder_configure")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandBuilderConfigure(nint builder, NativeCommandConfigInput input);

    [LibraryImport(Library, EntryPoint = "click_command_builder_add_bool_option")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandBuilderAddBoolOption(nint builder, NativeBoolOptionInput input);

    [LibraryImport(Library, EntryPoint = "click_command_builder_add_string_argument")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandBuilderAddStringArgument(nint builder, NativeStringArgumentInput input);

    [LibraryImport(Library, EntryPoint = "click_command_builder_finish")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandBuilderFinish(nint* builder, nint* output);

    [LibraryImport(Library, EntryPoint = "click_group_builder_new")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint GroupBuilderNew(NativeString name, nint* output);

    [LibraryImport(Library, EntryPoint = "click_group_builder_set_help")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint GroupBuilderSetHelp(nint builder, NativeString help);

    [LibraryImport(Library, EntryPoint = "click_group_builder_configure")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint GroupBuilderConfigure(nint builder, NativeGroupConfigInput input);

    [LibraryImport(Library, EntryPoint = "click_group_builder_add_command")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint GroupBuilderAddCommand(nint builder, nint command);

    [LibraryImport(Library, EntryPoint = "click_group_builder_add_command_registration")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint GroupBuilderAddCommandRegistration(
        nint builder,
        nint command,
        NativeCommandRegistrationInput input);

    [LibraryImport(Library, EntryPoint = "click_group_builder_finish")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint GroupBuilderFinish(nint* builder, nint* output);

    [LibraryImport(Library, EntryPoint = "click_command_root_id")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandRootId(nint command, ulong* output);

    [LibraryImport(Library, EntryPoint = "click_command_snapshot")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandSnapshot(nint command, NativeBuffer* output);

    [LibraryImport(Library, EntryPoint = "click_command_builder_destroy")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial void CommandBuilderDestroy(nint* value);

    [LibraryImport(Library, EntryPoint = "click_group_builder_destroy")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial void GroupBuilderDestroy(nint* value);

    [LibraryImport(Library, EntryPoint = "click_command_destroy")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial void CommandDestroy(nint* value);

    [LibraryImport(Library, EntryPoint = "click_command_invoke")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint CommandInvoke(nint command, NativeInvocationInput input, nint* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_id")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultId(nint result, ulong* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_outcome")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultOutcome(nint result, uint* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_exit_code")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultExitCode(nint result, int* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_copy_value")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultCopyValue(nint result, nint* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_event_count")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultEventCount(nint result, ulong* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_event")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultEvent(nint result, ulong index, NativeOutputEvent* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_copy_stdout")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultCopyStdout(nint result, NativeBuffer* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_copy_stderr")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultCopyStderr(nint result, NativeBuffer* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_copy_combined")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultCopyCombined(nint result, NativeBuffer* output);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_snapshot")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint InvocationResultSnapshot(nint result, NativeBuffer* output);

    [LibraryImport(Library, EntryPoint = "click_output_event_destroy")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial void OutputEventDestroy(NativeOutputEvent* value);

    [LibraryImport(Library, EntryPoint = "click_invocation_result_destroy")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial void InvocationResultDestroy(nint* value);

    [LibraryImport(Library, EntryPoint = "click_value_new")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint ValueNew(NativeValueInput input, nint* output);

    [LibraryImport(Library, EntryPoint = "click_value_tag")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint ValueTag(nint value, uint* output);

    [LibraryImport(Library, EntryPoint = "click_value_get_bool")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint ValueGetBool(nint value, byte* output);

    [LibraryImport(Library, EntryPoint = "click_value_get_i64")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint ValueGetI64(nint value, long* output);

    [LibraryImport(Library, EntryPoint = "click_value_copy_string")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint ValueCopyString(nint value, NativeBuffer* output);

    [LibraryImport(Library, EntryPoint = "click_value_copy_bytes")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial uint ValueCopyBytes(nint value, NativeBuffer* output);

    [LibraryImport(Library, EntryPoint = "click_value_destroy")]
    [UnmanagedCallConv(CallConvs = [typeof(CallConvCdecl)])]
    internal static partial void ValueDestroy(nint* value);
}

internal static class NativeLibraryResolver
{
    internal const string LogicalName = "click_ffi";
    internal const string OverrideVariable = "CLICK_RS_NATIVE_LIBRARY";

    [ModuleInitializer]
    internal static void Install() => NativeLibrary.SetDllImportResolver(typeof(NativeLibraryResolver).Assembly, Resolve);

    private static nint Resolve(string name, Assembly assembly, DllImportSearchPath? searchPath)
    {
        if (!string.Equals(name, LogicalName, StringComparison.Ordinal))
        {
            return 0;
        }

        string? explicitPath = Environment.GetEnvironmentVariable(OverrideVariable);
        if (!string.IsNullOrWhiteSpace(explicitPath))
        {
            if (!Path.IsPathFullyQualified(explicitPath))
            {
                throw new DllNotFoundException($"{OverrideVariable} must be an absolute path.");
            }
            if (NativeLibrary.TryLoad(explicitPath, out nint explicitHandle))
            {
                return explicitHandle;
            }
            throw new DllNotFoundException($"Unable to load click-rs native library from {explicitPath}.");
        }

        string platformName = OperatingSystem.IsWindows()
            ? "click_ffi.dll"
            : OperatingSystem.IsMacOS() ? "libclick_ffi.dylib" : "libclick_ffi.so";
        if (NativeLibrary.TryLoad(platformName, assembly, searchPath, out nint handle))
        {
            return handle;
        }
        throw new DllNotFoundException($"Unable to load {platformName}. Set {OverrideVariable} to an absolute path.");
    }
}
