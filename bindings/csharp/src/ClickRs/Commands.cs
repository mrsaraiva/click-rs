namespace ClickRs;

internal readonly record struct FinishReceiptPlan(
    bool IsValidSuccess,
    bool IsWellFormed,
    bool ConsumeOriginal,
    bool FreeInputAsBuilder,
    bool FreeOutputAsCommand)
{
    internal static FinishReceiptPlan Analyze(nint original, nint input, nint output, uint receipt)
    {
        bool validSuccess = receipt == NativeConstants.Ok && input == 0 && output != 0;
        bool wellFormed = validSuccess ||
            (receipt != NativeConstants.Ok && output == 0 && (input == original || input == 0));
        bool consumeOriginal = input == 0;
        bool freeInput = input != 0 && input != original;
        bool freeOutput = !validSuccess && output != 0 &&
            !((output == original && input != 0) || output == input);
        return new(validSuccess, wellFormed, consumeOriginal, freeInput, freeOutput);
    }
}

public sealed unsafe class ClickCommandBuilder : IDisposable
{
    private readonly CommandBuilderHandle handle;
    private readonly object gate = new();
    private bool consumed;

    private ClickCommandBuilder(CommandBuilderHandle handle) => this.handle = handle;

    public static ClickCommandBuilder Create(string name)
    {
        ManagedCallbackScope.ThrowIfActive();
        ClickRuntime.EnsureAbi();
        using PinnedUtf8 text = new(name);
        nint output = 0;
        CommandBuilderHandle owner = new();
        uint receipt = NativeMethods.CommandBuilderNew(text.StringView, &output);
        if (receipt != NativeConstants.Ok)
        {
            owner.CleanupReplacement(output);
        }
        NativeCall.CheckOwnerReceipt(receipt, output, "click_command_builder_new");
        owner.Initialize(output);
        return new(owner);
    }

    public ClickCommandBuilder Configure(ClickCommandConfig configuration)
    {
        ManagedCallbackScope.ThrowIfActive();
        ArgumentNullException.ThrowIfNull(configuration);
        lock (gate)
        {
            EnsureMutable();
            using NativeHandleLease lease = new(handle);
            using PinnedUtf8 help = Pin(configuration.Help);
            using PinnedUtf8 epilog = Pin(configuration.Epilog);
            using PinnedUtf8 shortHelp = Pin(configuration.ShortHelp);
            using PinnedUtf8 deprecated = Pin(configuration.Deprecated);
            using PinnedUtf8 optionsMetavar = new(
                configuration.OptionsMetavar ?? string.Empty,
                configuration.OptionsMetavar is not null);
            NativeCommandConfigInput input = new()
            {
                Help = View(configuration.Help, help),
                Epilog = View(configuration.Epilog, epilog),
                ShortHelp = View(configuration.ShortHelp, shortHelp),
                Deprecated = View(configuration.Deprecated, deprecated),
                OptionsMetavar = configuration.OptionsMetavar is null ? default : optionsMetavar.StringView,
            };
            AddText(ref input.Present, configuration.Help, NativeConstants.CommandHelp);
            AddText(ref input.Present, configuration.Epilog, NativeConstants.CommandEpilog);
            AddText(ref input.Present, configuration.ShortHelp, NativeConstants.CommandShortHelp);
            AddText(ref input.Present, configuration.Deprecated, NativeConstants.CommandDeprecated);
            if (configuration.OptionsMetavar is not null)
            {
                input.Present |= NativeConstants.CommandOptionsMetavar;
            }
            AddBoolean(ref input.Present, ref input.Flags, configuration.AddHelpOption, NativeConstants.CommandAddHelpOption);
            AddBoolean(ref input.Present, ref input.Flags, configuration.NoArgsIsHelp, NativeConstants.CommandNoArgsIsHelp);
            AddBoolean(ref input.Present, ref input.Flags, configuration.Hidden, NativeConstants.CommandHidden);
            AddBoolean(ref input.Present, ref input.Flags, configuration.AllowExtraArgs, NativeConstants.CommandAllowExtraArgs);
            AddBoolean(ref input.Present, ref input.Flags, configuration.AllowInterspersedArgs, NativeConstants.CommandAllowInterspersedArgs);
            AddBoolean(ref input.Present, ref input.Flags, configuration.IgnoreUnknownOptions, NativeConstants.CommandIgnoreUnknownOptions);
            NativeCall.Check(
                NativeMethods.CommandBuilderConfigure(lease.Pointer, input),
                "click_command_builder_configure");
            return this;
        }
    }

    private static PinnedUtf8 Pin(ClickOptionalText text) =>
        new(text.Value ?? string.Empty, text.IsSpecified && text.Value is not null);

    private static NativeString View(ClickOptionalText text, PinnedUtf8 pinned) =>
        text.IsSpecified && text.Value is not null ? pinned.StringView : default;

    private static void AddText(ref ulong present, ClickOptionalText value, ulong bit)
    {
        if (value.IsSpecified)
        {
            present |= bit;
        }
    }

    private static void AddBoolean(ref ulong present, ref ulong flags, bool? value, ulong bit)
    {
        if (value.HasValue)
        {
            present |= bit;
            if (value.Value)
            {
                flags |= bit;
            }
        }
    }

    public ClickCommandBuilder BoolOption(string name, string help = "", bool required = false)
    {
        ManagedCallbackScope.ThrowIfActive();
        lock (gate)
        {
            EnsureMutable();
            using NativeHandleLease lease = new(handle);
            using PinnedUtf8 pinnedName = new(name);
            using PinnedUtf8 pinnedHelp = new(help);
            NativeBoolOptionInput input = new()
            {
                Name = pinnedName.StringView,
                Help = pinnedHelp.StringView,
                Required = required ? (byte)1 : (byte)0,
            };
            NativeCall.Check(NativeMethods.CommandBuilderAddBoolOption(lease.Pointer, input), "click_command_builder_add_bool_option");
            return this;
        }
    }

    public ClickCommandBuilder StringArgument(string name, string help = "", bool required = true)
    {
        ManagedCallbackScope.ThrowIfActive();
        lock (gate)
        {
            EnsureMutable();
            using NativeHandleLease lease = new(handle);
            using PinnedUtf8 pinnedName = new(name);
            using PinnedUtf8 pinnedHelp = new(help);
            NativeStringArgumentInput input = new()
            {
                Name = pinnedName.StringView,
                Help = pinnedHelp.StringView,
                Required = required ? (byte)1 : (byte)0,
            };
            NativeCall.Check(NativeMethods.CommandBuilderAddStringArgument(lease.Pointer, input), "click_command_builder_add_string_argument");
            return this;
        }
    }

    public ClickCommandBuilder Callback(
        ClickCommandCallback callback,
        Action<ClickCallbackFailure>? onException = null) =>
        SetCallback(callback, onException, null);

    internal ClickCommandBuilder CallbackForTest(
        ClickCommandCallback callback,
        Action<ClickCallbackFailure>? onException = null,
        Action? onReleased = null) =>
        SetCallback(callback, onException, onReleased);

    private ClickCommandBuilder SetCallback(
        ClickCommandCallback callback,
        Action<ClickCallbackFailure>? onException,
        Action? onReleased)
    {
        ManagedCallbackScope.ThrowIfActive();
        lock (gate)
        {
            EnsureMutable();
            using NativeHandleLease builder = new(handle);
            using CallbackAdapter adapter = CallbackAdapter.Create(callback, onException, onReleased);
            using NativeHandleLease callbackOwner = adapter.Lease();
            NativeCall.Check(
                NativeMethods.CommandBuilderSetCallback(builder.Pointer, callbackOwner.Pointer),
                "click_command_builder_set_callback");
            return this;
        }
    }

    public ClickCommand Finish()
    {
        ManagedCallbackScope.ThrowIfActive();
        lock (gate)
        {
            EnsureMutable();
            using NativeHandleLease lease = new(handle);
            nint original = lease.Pointer;
            nint builder = original;
            nint command = 0;
            uint receipt = NativeMethods.CommandBuilderFinish(&builder, &command);
            CommandHandle outputOwner = new();
            FinishReceiptPlan plan = FinishReceiptPlan.Analyze(original, builder, command, receipt);
            ApplyReceiptPlan(plan, builder, command, outputOwner);
            if (!plan.IsWellFormed)
            {
                throw ClickException.AbiMismatch("click_command_builder_finish");
            }
            if (receipt != NativeConstants.Ok)
            {
                NativeCall.Check(receipt, "click_command_builder_finish");
            }
            if (!plan.IsValidSuccess)
            {
                throw ClickException.AbiMismatch("click_command_builder_finish");
            }
            outputOwner.Initialize(command);
            return new(outputOwner);
        }
    }

    public void Dispose()
    {
        ManagedCallbackScope.ThrowIfActive();
        lock (gate)
        {
            handle.Dispose();
            consumed = true;
        }
    }

    private void EnsureMutable()
    {
        ObjectDisposedException.ThrowIf(consumed || handle.IsClosed || handle.IsInvalid, this);
    }

    private void ApplyReceiptPlan(
        FinishReceiptPlan plan,
        nint input,
        nint output,
        CommandHandle outputOwner)
    {
        if (plan.ConsumeOriginal)
        {
            handle.MarkConsumed();
            consumed = true;
        }
        if (plan.FreeInputAsBuilder)
        {
            handle.CleanupReplacement(input);
        }
        if (plan.FreeOutputAsCommand)
        {
            outputOwner.CleanupReplacement(output);
        }
    }
}

public sealed unsafe class ClickGroupBuilder : IDisposable
{
    private readonly GroupBuilderHandle handle;
    private readonly object gate = new();
    private bool consumed;

    private ClickGroupBuilder(GroupBuilderHandle handle) => this.handle = handle;

    public static ClickGroupBuilder Create(string name)
    {
        ManagedCallbackScope.ThrowIfActive();
        ClickRuntime.EnsureAbi();
        using PinnedUtf8 text = new(name);
        nint output = 0;
        GroupBuilderHandle owner = new();
        uint receipt = NativeMethods.GroupBuilderNew(text.StringView, &output);
        if (receipt != NativeConstants.Ok)
        {
            owner.CleanupReplacement(output);
        }
        NativeCall.CheckOwnerReceipt(receipt, output, "click_group_builder_new");
        owner.Initialize(output);
        return new(owner);
    }

    public ClickGroupBuilder Configure(ClickGroupConfig configuration)
    {
        ManagedCallbackScope.ThrowIfActive();
        ArgumentNullException.ThrowIfNull(configuration);
        if (configuration.Chain is true)
        {
            throw new NotSupportedException(
                "Frozen ABI A1 cannot inspect composite ClickValue chain results. Chain=true requires the later container-accessor ABI slice.");
        }
        lock (gate)
        {
            EnsureMutable();
            using NativeHandleLease lease = new(handle);
            using PinnedUtf8 help = Pin(configuration.Help);
            using PinnedUtf8 epilog = Pin(configuration.Epilog);
            using PinnedUtf8 shortHelp = Pin(configuration.ShortHelp);
            using PinnedUtf8 deprecated = Pin(configuration.Deprecated);
            using PinnedUtf8 subcommandMetavar = Pin(configuration.SubcommandMetavar);
            NativeGroupConfigInput input = new()
            {
                Help = View(configuration.Help, help),
                Epilog = View(configuration.Epilog, epilog),
                ShortHelp = View(configuration.ShortHelp, shortHelp),
                Deprecated = View(configuration.Deprecated, deprecated),
                SubcommandMetavar = View(configuration.SubcommandMetavar, subcommandMetavar),
            };
            AddText(ref input.Present, configuration.Help, NativeConstants.GroupHelp);
            AddText(ref input.Present, configuration.Epilog, NativeConstants.GroupEpilog);
            AddText(ref input.Present, configuration.ShortHelp, NativeConstants.GroupShortHelp);
            AddText(ref input.Present, configuration.Deprecated, NativeConstants.GroupDeprecated);
            AddText(ref input.Present, configuration.SubcommandMetavar, NativeConstants.GroupSubcommandMetavar);
            AddBoolean(ref input.Present, ref input.Flags, configuration.AddHelpOption, NativeConstants.GroupAddHelpOption);
            AddBoolean(ref input.Present, ref input.Flags, configuration.NoArgsIsHelp, NativeConstants.GroupNoArgsIsHelp);
            AddBoolean(ref input.Present, ref input.Flags, configuration.Hidden, NativeConstants.GroupHidden);
            AddBoolean(ref input.Present, ref input.Flags, configuration.Chain, NativeConstants.GroupChain);
            AddBoolean(ref input.Present, ref input.Flags, configuration.InvokeWithoutCommand, NativeConstants.GroupInvokeWithoutCommand);
            AddBoolean(ref input.Present, ref input.Flags, configuration.SubcommandRequired, NativeConstants.GroupSubcommandRequired);
            NativeCall.Check(
                NativeMethods.GroupBuilderConfigure(lease.Pointer, input),
                "click_group_builder_configure");
            return this;
        }
    }

    public ClickGroupBuilder Command(ClickCommand command)
    {
        ManagedCallbackScope.ThrowIfActive();
        ArgumentNullException.ThrowIfNull(command);
        lock (gate)
        {
            EnsureMutable();
            using NativeHandleLease builder = new(handle);
            using NativeHandleLease child = command.Lease();
            NativeCall.Check(NativeMethods.GroupBuilderAddCommand(builder.Pointer, child.Pointer), "click_group_builder_add_command");
            return this;
        }
    }

    public ClickGroupBuilder Register(ClickCommand command, ClickCommandRegistration registration)
    {
        ManagedCallbackScope.ThrowIfActive();
        ArgumentNullException.ThrowIfNull(command);
        ArgumentNullException.ThrowIfNull(registration);
        lock (gate)
        {
            EnsureMutable();
            using NativeHandleLease builder = new(handle);
            using NativeHandleLease child = command.Lease();
            using PinnedUtf8 name = new(registration.Name, preserveEmptyPointer: true);
            PinnedUtf8[] aliases = new PinnedUtf8[registration.Aliases.Count];
            int pinnedAliases = 0;
            try
            {
                for (; pinnedAliases < aliases.Length; pinnedAliases++)
                {
                    aliases[pinnedAliases] = new PinnedUtf8(
                        registration.Aliases[pinnedAliases],
                        preserveEmptyPointer: true);
                }
                NativeString[] nativeAliases = aliases.Select(alias => alias.StringView).ToArray();
                fixed (NativeString* aliasPointer = nativeAliases)
                {
                    NativeCommandRegistrationInput input = new()
                    {
                        Name = name.StringView,
                        Aliases = nativeAliases.Length == 0 ? null : aliasPointer,
                        AliasesLength = checked((ulong)nativeAliases.Length),
                    };
                    NativeCall.Check(
                        NativeMethods.GroupBuilderAddCommandRegistration(builder.Pointer, child.Pointer, input),
                        "click_group_builder_add_command_registration");
                }
            }
            finally
            {
                for (int index = 0; index < pinnedAliases; index++)
                {
                    aliases[index].Dispose();
                }
            }
            return this;
        }
    }

    private static PinnedUtf8 Pin(ClickOptionalText text) =>
        new(text.Value ?? string.Empty, text.IsSpecified && text.Value is not null);

    private static NativeString View(ClickOptionalText text, PinnedUtf8 pinned) =>
        text.IsSpecified && text.Value is not null ? pinned.StringView : default;

    private static void AddText(ref ulong present, ClickOptionalText value, ulong bit)
    {
        if (value.IsSpecified)
        {
            present |= bit;
        }
    }

    private static void AddBoolean(ref ulong present, ref ulong flags, bool? value, ulong bit)
    {
        if (value.HasValue)
        {
            present |= bit;
            if (value.Value)
            {
                flags |= bit;
            }
        }
    }

    public ClickCommand Finish()
    {
        ManagedCallbackScope.ThrowIfActive();
        lock (gate)
        {
            EnsureMutable();
            using NativeHandleLease lease = new(handle);
            nint original = lease.Pointer;
            nint builder = original;
            nint command = 0;
            uint receipt = NativeMethods.GroupBuilderFinish(&builder, &command);
            CommandHandle outputOwner = new();
            FinishReceiptPlan plan = FinishReceiptPlan.Analyze(original, builder, command, receipt);
            ApplyReceiptPlan(plan, builder, command, outputOwner);
            if (!plan.IsWellFormed)
            {
                throw ClickException.AbiMismatch("click_group_builder_finish");
            }
            if (receipt != NativeConstants.Ok)
            {
                NativeCall.Check(receipt, "click_group_builder_finish");
            }
            if (!plan.IsValidSuccess)
            {
                throw ClickException.AbiMismatch("click_group_builder_finish");
            }
            outputOwner.Initialize(command);
            return new(outputOwner);
        }
    }

    public void Dispose()
    {
        ManagedCallbackScope.ThrowIfActive();
        lock (gate)
        {
            handle.Dispose();
            consumed = true;
        }
    }

    private void EnsureMutable()
    {
        ObjectDisposedException.ThrowIf(consumed || handle.IsClosed || handle.IsInvalid, this);
    }

    private void ApplyReceiptPlan(
        FinishReceiptPlan plan,
        nint input,
        nint output,
        CommandHandle outputOwner)
    {
        if (plan.ConsumeOriginal)
        {
            handle.MarkConsumed();
            consumed = true;
        }
        if (plan.FreeInputAsBuilder)
        {
            handle.CleanupReplacement(input);
        }
        if (plan.FreeOutputAsCommand)
        {
            outputOwner.CleanupReplacement(output);
        }
    }
}

public sealed unsafe class ClickCommand : IDisposable
{
    private readonly CommandHandle handle;

    internal ClickCommand(CommandHandle handle) => this.handle = handle;

    public ulong RootId
    {
        get
        {
            ManagedCallbackScope.ThrowIfActive();
            using NativeHandleLease lease = new(handle);
            ulong value = 0;
            NativeCall.Check(NativeMethods.CommandRootId(lease.Pointer, &value), "click_command_root_id");
            if (value == 0)
            {
                throw ClickException.AbiMismatch("click_command_root_id receipt");
            }
            return value;
        }
    }

    public byte[] Snapshot()
    {
        ManagedCallbackScope.ThrowIfActive();
        using NativeHandleLease lease = new(handle);
        NativeBuffer output = default;
        uint receipt = NativeMethods.CommandSnapshot(lease.Pointer, &output);
        if (receipt != NativeConstants.Ok)
        {
            bool outputIsNonNeutral = output.Data != null || output.Length != 0;
            NativeBuffers.Free(ref output);
            NativeCall.CheckOutputReceipt(receipt, outputIsNonNeutral, "click_command_snapshot");
        }
        return NativeBuffers.CopyAndFree(ref output);
    }

    public ClickInvocationResult Invoke(ClickInvocation request)
    {
        ManagedCallbackScope.ThrowIfActive();
        ArgumentNullException.ThrowIfNull(request);
        using NativeHandleLease lease = new(handle);
        return request.Invoke(lease.Pointer);
    }

    internal NativeHandleLease Lease() => new(handle);

    public void Dispose()
    {
        ManagedCallbackScope.ThrowIfActive();
        handle.Dispose();
    }
}
