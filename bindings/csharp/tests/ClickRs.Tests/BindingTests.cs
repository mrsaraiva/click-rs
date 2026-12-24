using System.Collections.Concurrent;
using System.Diagnostics;
using System.Security.Cryptography;
using System.Text;
using Xunit;

namespace ClickRs.Tests;

public sealed class BindingTests
{
    [Fact]
    public void FrozenHeaderAndCompleteAbiProjectionMatch()
    {
        ClickAbiVersion version = ClickAbi.Validate();
        Assert.Equal(1U, version.AbiMajor);
        Assert.Equal(0U, version.AbiMinor);
        Assert.Equal(1U, version.SnapshotMajor);

        string headerPath = TestSupport.FrozenHeaderPath();
        string hash = Convert.ToHexStringLower(SHA256.HashData(File.ReadAllBytes(headerPath)));
        Assert.Equal("0d1573d15426de95682b0b0206b9453f3cac5c73f450781feeb309f223dfb187", hash);
        Assert.Subset(TestSupport.HeaderSymbols(), TestSupport.ProjectedSymbols());
        Assert.Equal(TestSupport.ReleaseSymbols(), TestSupport.ProjectedSymbols());
        Assert.Equal(48, TestSupport.ProjectedSymbols().Count);
    }

    [Fact]
    public void ScalarValuesRoundTripThroughNativeOwners()
    {
        using ClickValue nullValue = ClickValue.Null();
        using ClickValue boolean = ClickValue.From(true);
        using ClickValue integer = ClickValue.From(-42L);
        using ClickValue text = ClickValue.From("a\0β");
        using ClickValue bytes = ClickValue.From(new byte[] { 0, 1, 255 });

        Assert.Equal(ClickValueKind.Null, nullValue.Kind);
        Assert.True(boolean.AsBoolean());
        Assert.Equal(-42, integer.AsInteger());
        Assert.Equal("a\0β", text.AsString());
        Assert.Equal(new byte[] { 0, 1, 255 }, bytes.AsBytes());
    }

    [Fact]
    public void CallbackStringRejectsNullInsteadOfChangingItsValueKind()
    {
        Assert.Throws<ArgumentNullException>(() => ClickCallbackResult.String(null!));
    }

    [Fact]
    public unsafe void CallbackAdapterConstructorReceiptAssignsGcHandleToExactlyOneOwner()
    {
        nint adapter = 0xA11;
        int frees = 0;
        List<nint> destroys = [];

        nint result = CallbackAdapterConstruction.Execute(
            default,
            (_, output) => { *output = adapter; return NativeConstants.Ok; },
            () => frees++,
            destroys.Add);
        Assert.Equal(adapter, result);
        Assert.Equal(0, frees);
        Assert.Empty(destroys);

        Assert.Throws<ClickException>(() => CallbackAdapterConstruction.Execute(
            default,
            (_, _) => NativeConstants.Ok,
            () => frees++,
            destroys.Add));
        Assert.Equal(1, frees);
        Assert.Empty(destroys);

        Assert.Throws<ClickException>(() => CallbackAdapterConstruction.Execute(
            default,
            (_, _) => NativeConstants.ErrorInvalidState,
            () => frees++,
            destroys.Add));
        Assert.Equal(2, frees);
        Assert.Empty(destroys);

        Assert.Throws<ClickException>(() => CallbackAdapterConstruction.Execute(
            default,
            (_, output) => { *output = adapter; return NativeConstants.ErrorInvalidState; },
            () => frees++,
            destroys.Add));
        Assert.Equal(2, frees);
        Assert.Equal([adapter], destroys);

        InvalidOperationException loaderFailure = new("missing symbol");
        InvalidOperationException observed = Assert.Throws<InvalidOperationException>(() =>
            CallbackAdapterConstruction.Execute(
                default,
                (_, _) => throw loaderFailure,
                () => frees++,
                destroys.Add));
        Assert.Same(loaderFailure, observed);
        Assert.Equal(3, frees);
        Assert.Equal([adapter], destroys);
    }

    [Fact]
    public void CanonicalGraphReturnsValueOrderedEventsHelpErrorAndExit()
    {
        using ClickCommand root = CanonicalGraph(out _);
        byte[] snapshot = root.Snapshot();
        Assert.True(snapshot.Length > 40);
        Assert.Equal(snapshot, root.Snapshot());
        Assert.Equal(1UL, root.RootId);

        using ClickInvocationResult completed = root.Invoke(Request("greet", "--shout", "Ada"));
        Assert.Equal(ClickInvocationOutcome.Completed, completed.Outcome);
        using ClickValue value = completed.CompletedValue();
        Assert.Equal(ClickValueKind.String, value.Kind);
        Assert.Equal("callback-value", value.AsString());
        Assert.Equal("hello\n", completed.StdoutText);
        Assert.Equal("note\n", completed.StderrText);
        Assert.Equal("hello\nnote\n", completed.CombinedText);
        Assert.Collection(
            completed.Events,
            item => { Assert.Equal(ClickOutputStream.Stdout, item.Stream); Assert.Equal("hello\n", item.Text); },
            item => { Assert.Equal(ClickOutputStream.Stderr, item.Stream); Assert.Equal("note\n", item.Text); });

        using ClickInvocationResult help = root.Invoke(Request("--help"));
        Assert.Equal(ClickInvocationOutcome.Help, help.Outcome);
        Assert.True(help.Snapshot().Length > 40);

        using ClickInvocationResult error = root.Invoke(Request("missing"));
        Assert.Equal(ClickInvocationOutcome.Error, error.Outcome);
        Assert.True(error.Snapshot().Length > 40);

        using ClickInvocationResult exited = root.Invoke(Request("exit"));
        Assert.Equal(ClickInvocationOutcome.ExplicitExit, exited.Outcome);
        Assert.Equal(19, exited.ExitCode);
        Assert.Equal("exit\n", exited.StdoutText);
    }

    [Fact]
    public void CallbackExceptionIsContainedAndCarriesStableIdentity()
    {
        ClickCallbackFailure? failure = null;
        InvalidOperationException sentinel = new("managed sentinel");
        ClickCommand? command = null;
        Exception? nestedFailure = null;
        using ClickCommandBuilder builder = ClickCommandBuilder.Create("throwing")
            .Callback(
                _ => throw sentinel,
                item =>
                {
                    failure = item;
                    nestedFailure = Record.Exception(() => command!.Invoke(Request()));
                });
        using ClickCommand ownedCommand = builder.Finish();
        command = ownedCommand;

        InvalidOperationException thrown = Assert.Throws<InvalidOperationException>(() => ownedCommand.Invoke(Request()));
        Assert.Same(sentinel, thrown);
        Assert.NotNull(failure);
        Assert.NotEqual(0UL, failure.Identity.AdapterId);
        Assert.NotEqual(0UL, failure.Identity.Generation);
        Assert.NotEqual(0UL, failure.Identity.ContextId);
        Assert.Same(sentinel, failure.Exception);
        Assert.IsType<InvalidOperationException>(nestedFailure);
    }

    [Fact]
    public async Task ResultRetainsGraphAndDropsCallbackOnFinalReleasingThread()
    {
        int released = 0;
        int releasedThread = 0;
        ClickCommandBuilder builder = ClickCommandBuilder.Create("retained")
            .CallbackForTest(_ => ClickCallbackResult.Null(), onReleased: () =>
            {
                releasedThread = Environment.CurrentManagedThreadId;
                Interlocked.Increment(ref released);
            });
        ClickCommand command = builder.Finish();
        builder.Dispose();
        ClickInvocationResult result = command.Invoke(Request());
        command.Dispose();
        Assert.Equal(0, Volatile.Read(ref released));
        using ClickValue value = result.CompletedValue();
        Assert.Equal(ClickValueKind.Null, value.Kind);
        int workerThread = 0;
        await Task.Run(() =>
        {
            workerThread = Environment.CurrentManagedThreadId;
            result.Dispose();
        }, TestContext.Current.CancellationToken);
        Assert.Equal(1, Volatile.Read(ref released));
        Assert.Equal(workerThread, releasedThread);
    }

    [Fact]
    public void CallbackScopeCannotSilentlyConsumeCapturedManagedOwner()
    {
        ClickCallbackFailure? failure = null;
        ClickCommand? command = null;
        using ClickCommandBuilder builder = ClickCommandBuilder.Create("guarded")
            .Callback(
                _ =>
                {
                    command!.Dispose();
                    return ClickCallbackResult.Null();
                },
                item => failure = item);
        command = builder.Finish();
        try
        {
            InvalidOperationException exception = Assert.Throws<InvalidOperationException>(() => command.Invoke(Request()));
            Assert.Same(exception, failure!.Exception);
            Assert.NotEqual(0UL, command.RootId);
        }
        finally
        {
            command.Dispose();
        }
    }

    [Fact]
    public void CopiedCallbackContextIsTombstonedWhenCallbackReturns()
    {
        ClickCallbackContext captured = default;
        using ClickCommandBuilder builder = ClickCommandBuilder.Create("scoped")
            .Callback(context =>
            {
                captured = context;
                return ClickCallbackResult.Null();
            });
        using ClickCommand command = builder.Finish();
        using ClickInvocationResult result = command.Invoke(Request());
        Assert.Equal(ClickInvocationOutcome.Completed, result.Outcome);
        Assert.Throws<InvalidOperationException>(() => captured.WriteStdout("stale"));
    }

    [Fact]
    public void ConsumedBuildersRejectSecondFinishAndMutation()
    {
        using ClickCommandBuilder commandBuilder = ClickCommandBuilder.Create("once");
        using ClickCommand command = commandBuilder.Finish();
        Assert.NotEqual(0UL, command.RootId);
        Assert.True(command.Snapshot().Length > 40);
        Assert.Throws<ObjectDisposedException>(() => commandBuilder.Configure(new ClickCommandConfig
        {
            Help = ClickOptionalText.From("late"),
        }));
        Assert.Throws<ObjectDisposedException>(() => commandBuilder.Finish());

        using ClickGroupBuilder groupBuilder = ClickGroupBuilder.Create("group").Command(command);
        using ClickCommand group = groupBuilder.Finish();
        Assert.NotEqual(0UL, group.RootId);
        Assert.True(group.Snapshot().Length > 40);
        Assert.Throws<ObjectDisposedException>(() => groupBuilder.Configure(new ClickGroupConfig
        {
            Help = ClickOptionalText.From("late"),
        }));
        Assert.Throws<ObjectDisposedException>(() => groupBuilder.Finish());
        group.Dispose();
        group.Dispose();
        command.Dispose();
        command.Dispose();
    }

    [Fact]
    public void FinishReceiptPlanSeparatesBuilderAndCommandFamiliesForEveryPointerShape()
    {
        nint original = 0x11;
        nint replacement = 0x22;
        nint output = 0x33;

        AssertPlan(2, original, 0, false, true, false, false, false);
        AssertPlan(2, 0, 0, false, true, true, false, false);
        AssertPlan(0, 0, output, true, true, true, false, false);
        AssertPlan(0, original, 0, false, false, false, false, false);
        AssertPlan(0, original, output, false, false, false, false, true);
        AssertPlan(0, replacement, 0, false, false, false, true, false);
        AssertPlan(0, replacement, output, false, false, false, true, true);
        AssertPlan(0, replacement, replacement, false, false, false, true, false);
        AssertPlan(0, original, original, false, false, false, false, false);
        AssertPlan(4, 0, original, false, false, true, false, true);

        void AssertPlan(
            uint receipt,
            nint input,
            nint returnedOutput,
            bool valid,
            bool wellFormed,
            bool consume,
            bool freeBuilder,
            bool freeCommand)
        {
            FinishReceiptPlan plan = FinishReceiptPlan.Analyze(original, input, returnedOutput, receipt);
            Assert.Equal(valid, plan.IsValidSuccess);
            Assert.Equal(wellFormed, plan.IsWellFormed);
            Assert.Equal(consume, plan.ConsumeOriginal);
            Assert.Equal(freeBuilder, plan.FreeInputAsBuilder);
            Assert.Equal(freeCommand, plan.FreeOutputAsCommand);
        }
    }

    [Fact]
    public unsafe void UnknownResultsMalformedReceiptsAndUtf8AreAbiMismatches()
    {
        ClickException unknown = Assert.Throws<ClickException>(() => NativeCall.Check(1234, "unknown"));
        Assert.Equal(ClickResultCode.AbiMismatch, unknown.ResultCode);
        Assert.Equal(1234U, unknown.NativeCode);

        ClickException malformed = Assert.Throws<ClickException>(() =>
            CallbackAdapterConstruction.Execute(
                default,
                (_, _) => NativeConstants.Ok,
                () => { },
                _ => { }));
        Assert.Equal(ClickResultCode.AbiMismatch, malformed.ResultCode);
        ClickException malformedOutput = Assert.Throws<ClickException>(() =>
            NativeCall.CheckOutputReceipt(NativeConstants.ErrorInvalidState, true, "malformed output"));
        Assert.Equal(ClickResultCode.AbiMismatch, malformedOutput.ResultCode);
        Assert.Throws<DecoderFallbackException>(() => NativeText.StrictUtf8.GetString([0xff]));
    }

    [Fact]
    public unsafe void MalformedBufferAndEventReceiptsAreRejectedBeforeManagedCopy()
    {
        NativeBuffer neutral = default;
        Assert.True(NativeBuffers.IsValidReceipt(neutral));
        NativeBuffer nullWithLength = new() { Data = null, Length = 1 };
        Assert.False(NativeBuffers.IsValidReceipt(nullWithLength));
        NativeBuffer pointerWithoutLength = new() { Data = (byte*)1, Length = 0 };
        Assert.False(NativeBuffers.IsValidReceipt(pointerWithoutLength));

        NativeOutputEvent valid = new()
        {
            Sequence = 0,
            Stream = NativeConstants.Stdout,
            Origin = 2,
            FlushAfter = 1,
        };
        ClickInvocationResult.ValidateEvent(valid, 0);
        NativeOutputEvent invalidStream = valid;
        invalidStream.Stream = 99;
        AssertInvalidEvent(invalidStream);
        NativeOutputEvent invalidReserved = valid;
        invalidReserved.Reserved[3] = 1;
        AssertInvalidEvent(invalidReserved);
        NativeOutputEvent invalidPrefix = valid;
        invalidPrefix.DeliveredPrefixBytes = 1;
        AssertInvalidEvent(invalidPrefix);
        NativeOutputEvent invalidBuffer = valid;
        invalidBuffer.Bytes = pointerWithoutLength;
        AssertInvalidEvent(invalidBuffer);
    }

    [Fact]
    public async Task ActiveCallbackContextRejectsUseFromAnotherManagedThread()
    {
        using ManualResetEventSlim entered = new();
        using ManualResetEventSlim resume = new();
        ClickCallbackContext captured = default;
        using ClickCommandBuilder builder = ClickCommandBuilder.Create("thread-scoped")
            .Callback(context =>
            {
                captured = context;
                entered.Set();
                if (!resume.Wait(TimeSpan.FromSeconds(10)))
                {
                    throw new TimeoutException("Callback did not resume.");
                }
                return ClickCallbackResult.Null();
            });
        using ClickCommand command = builder.Finish();
        Task<ClickInvocationResult> invocation = Task.Run(
            () => command.Invoke(Request()),
            TestContext.Current.CancellationToken);
        Assert.True(entered.Wait(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken));
        Assert.Throws<InvalidOperationException>(() => captured.WriteStdout("wrong-thread"));
        resume.Set();
        using ClickInvocationResult result = await invocation;
        Assert.Equal(ClickInvocationOutcome.Completed, result.Outcome);
    }

    [Fact]
    public async Task ExactManagedExceptionIsRestoredAfterNativeResultCleanup()
    {
        using ManualResetEventSlim entered = new();
        using ManualResetEventSlim resume = new();
        InvalidOperationException sentinel = new("restore exact instance");
        int released = 0;
        using ClickCommandBuilder builder = ClickCommandBuilder.Create("restore")
            .CallbackForTest(_ =>
            {
                entered.Set();
                if (!resume.Wait(TimeSpan.FromSeconds(10)))
                {
                    throw new TimeoutException("Callback did not resume.");
                }
                throw sentinel;
            }, onReleased: () => Interlocked.Increment(ref released));
        ClickCommand command = builder.Finish();
        Task<ClickInvocationResult> invocation = Task.Run(
            () => command.Invoke(Request()),
            TestContext.Current.CancellationToken);
        Assert.True(entered.Wait(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken));
        command.Dispose();
        resume.Set();
        InvalidOperationException thrown = await Assert.ThrowsAsync<InvalidOperationException>(async () =>
        {
            using ClickInvocationResult unexpected = await invocation;
        });
        Assert.Same(sentinel, thrown);
        Assert.Equal(1, Volatile.Read(ref released));
    }

    [Fact]
    public async Task FinishedGraphSupportsConcurrentImmutableInvocation()
    {
        int active = 0;
        int maximum = 0;
        using ClickCommandBuilder builder = ClickCommandBuilder.Create("concurrent")
            .Callback(_ =>
            {
                int now = Interlocked.Increment(ref active);
                InterlockedExtensions.Max(ref maximum, now);
                Thread.SpinWait(100_000);
                Interlocked.Decrement(ref active);
                return ClickCallbackResult.Integer(77);
            });
        using ClickCommand command = builder.Finish();

        ClickInvocationResult[] results = await Task.WhenAll(
            Enumerable.Range(0, 12).Select(_ => Task.Run(() => command.Invoke(Request()))));
        try
        {
            Assert.Equal(1, maximum);
            foreach (ClickInvocationResult result in results)
            {
                Assert.NotEqual(0UL, result.Id);
                Assert.Equal(ClickInvocationOutcome.Completed, result.Outcome);
                using ClickValue value = result.CompletedValue();
                Assert.Equal(77, value.AsInteger());
            }
        }
        finally
        {
            foreach (ClickInvocationResult result in results)
            {
                result.Dispose();
            }
        }
    }

    [Fact]
    public async Task DisposeDuringInvocationCannotReleaseTheInFlightNativeOwner()
    {
        using ManualResetEventSlim entered = new();
        using ManualResetEventSlim resume = new();
        int released = 0;
        using ClickCommandBuilder builder = ClickCommandBuilder.Create("race")
            .CallbackForTest(_ =>
            {
                entered.Set();
                Assert.True(resume.Wait(TimeSpan.FromSeconds(10)));
                return ClickCallbackResult.Integer(5);
            }, onReleased: () => Interlocked.Increment(ref released));
        ClickCommand command = builder.Finish();
        Task<ClickInvocationResult> invocation = Task.Run(
            () => command.Invoke(Request()),
            TestContext.Current.CancellationToken);
        Assert.True(entered.Wait(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken));
        command.Dispose();
        Assert.Equal(0, Volatile.Read(ref released));
        resume.Set();
        using ClickInvocationResult result = await invocation;
        Assert.Equal(ClickInvocationOutcome.Completed, result.Outcome);
        using ClickValue value = result.CompletedValue();
        Assert.Equal(5, value.AsInteger());
        Assert.Equal(0, Volatile.Read(ref released));
        result.Dispose();
        Assert.Equal(1, Volatile.Read(ref released));
    }

    [Fact]
    public async Task DistinctCallbackAdaptersMakeOverlappingProgressWithoutManagedGraphLock()
    {
        using CountdownEvent bothEntered = new(2);
        using ManualResetEventSlim resume = new();
        ClickCommandCallback callback = _ =>
        {
            bothEntered.Signal();
            if (!resume.Wait(TimeSpan.FromSeconds(10)))
            {
                throw new TimeoutException("Concurrent callback did not resume.");
            }
            return ClickCallbackResult.Null();
        };
        using ClickCommandBuilder leftBuilder = ClickCommandBuilder.Create("left").Callback(callback);
        using ClickCommand left = leftBuilder.Finish();
        using ClickCommandBuilder rightBuilder = ClickCommandBuilder.Create("right").Callback(callback);
        using ClickCommand right = rightBuilder.Finish();
        using ClickGroupBuilder group = ClickGroupBuilder.Create("parallel").Command(left).Command(right);
        using ClickCommand root = group.Finish();

        Task<ClickInvocationResult> leftInvocation = Task.Run(
            () => root.Invoke(Request("left")),
            TestContext.Current.CancellationToken);
        Task<ClickInvocationResult> rightInvocation = Task.Run(
            () => root.Invoke(Request("right")),
            TestContext.Current.CancellationToken);
        Assert.True(bothEntered.Wait(TimeSpan.FromSeconds(10), TestContext.Current.CancellationToken));
        resume.Set();
        using ClickInvocationResult leftResult = await leftInvocation;
        using ClickInvocationResult rightResult = await rightInvocation;
        Assert.Equal(ClickInvocationOutcome.Completed, leftResult.Outcome);
        Assert.Equal(ClickInvocationOutcome.Completed, rightResult.Outcome);
    }

    [Fact]
    public void AtomicConfigurationPreservesUnsetClearEmptyAndBooleanValues()
    {
        using ClickCommandBuilder builder = ClickCommandBuilder.Create("configured")
            .Configure(new ClickCommandConfig
            {
                Help = ClickOptionalText.From("configured help"),
                Epilog = ClickOptionalText.From(string.Empty),
                Deprecated = ClickOptionalText.Clear,
                OptionsMetavar = "[FLAGS]",
                AddHelpOption = true,
                NoArgsIsHelp = false,
                Hidden = false,
                AllowExtraArgs = true,
                AllowInterspersedArgs = false,
                IgnoreUnknownOptions = true,
            });
        using ClickCommand command = builder.Finish();
        using ClickInvocationResult help = command.Invoke(Request("--help"));
        Assert.Equal(ClickInvocationOutcome.Help, help.Outcome);
        Assert.True(help.Snapshot().Length > 40);
    }

    [Fact]
    public void GroupConfigurationAndAliasRegistrationAreAtomicAndExecutable()
    {
        using ClickCommandBuilder childBuilder = ClickCommandBuilder.Create("native")
            .Callback(_ => ClickCallbackResult.String("alias-result"));
        using ClickCommand child = childBuilder.Finish();
        string[] aliases = ["n", "native-alias"];
        ClickCommandRegistration registration = new("run", aliases);
        aliases[0] = "mutated-after-construction";
        using ClickGroupBuilder groupBuilder = ClickGroupBuilder.Create("aliases")
            .Configure(new ClickGroupConfig
            {
                Help = ClickOptionalText.From("group help"),
                Epilog = ClickOptionalText.From(string.Empty),
                Deprecated = ClickOptionalText.Clear,
                SubcommandMetavar = ClickOptionalText.From("ACTION [ARGS]..."),
                AddHelpOption = true,
                NoArgsIsHelp = false,
                Hidden = false,
                Chain = false,
                InvokeWithoutCommand = false,
                SubcommandRequired = true,
            })
            .Register(child, registration);

        Assert.Throws<ClickException>(() => groupBuilder.Configure(new ClickGroupConfig
        {
            InvokeWithoutCommand = true,
        }));

        using ClickCommand root = groupBuilder.Finish();
        foreach (string spelling in new[] { "run", "n", "native-alias" })
        {
            using ClickInvocationResult result = root.Invoke(Request(spelling));
            Assert.Equal(ClickInvocationOutcome.Completed, result.Outcome);
            using ClickValue value = result.CompletedValue();
            Assert.Equal("alias-result", value.AsString());
        }
    }

    [Fact]
    public void RegistrationRejectsInvalidManagedInputsBeforeNativeMutation()
    {
        Assert.Throws<ArgumentException>(() => new ClickCommandRegistration("run", [null!]));
        Assert.Throws<ArgumentOutOfRangeException>(() =>
            new ClickCommandRegistration("run", new string[NativeConstants.GraphMaxChildren + 1]));

        using ClickCommandBuilder childBuilder = ClickCommandBuilder.Create("child")
            .Callback(_ => ClickCallbackResult.Null());
        using ClickCommand child = childBuilder.Finish();
        using ClickGroupBuilder groupBuilder = ClickGroupBuilder.Create("root");
        Assert.Throws<EncoderFallbackException>(() =>
            groupBuilder.Register(child, new ClickCommandRegistration("run", "\ud800")));
        groupBuilder.Register(child, new ClickCommandRegistration("run", "r"));
        using ClickCommand root = groupBuilder.Finish();
        using ClickInvocationResult result = root.Invoke(Request("r"));
        Assert.Equal(ClickInvocationOutcome.Completed, result.Outcome);
    }

    [Fact]
    public void ChainedGroupsAreRejectedUntilCompositeValueAccessorsFreeze()
    {
        using ClickGroupBuilder groupBuilder = ClickGroupBuilder.Create("chain");
        NotSupportedException exception = Assert.Throws<NotSupportedException>(() =>
            groupBuilder.Configure(new ClickGroupConfig { Chain = true }));
        Assert.Contains("composite ClickValue", exception.Message, StringComparison.Ordinal);

        groupBuilder.Configure(new ClickGroupConfig { Chain = false });
        using ClickCommand group = groupBuilder.Finish();
        Assert.NotEqual(0UL, group.RootId);
    }

    [Fact]
    public void IsolatedWrongAndMissingNativeLibrariesFailBeforeOrdinaryUse()
    {
        string demo = Path.Combine(
            TestSupport.RepositoryRoot(),
            "bindings", "csharp", "examples", "ClickRs.Demo", "bin", "Release", "net10.0", "ClickRs.Demo.dll");
        Assert.True(File.Exists(demo));

        string invalidLibrary = Path.GetTempFileName();
        string wrongLibrary = Path.Combine(Path.GetTempPath(), $"wrong-click-{Guid.NewGuid():N}.so");
        try
        {
            AssertLoaderFailure(invalidLibrary, "Unable to load click-rs native library");
            AssertLoaderFailure(
                Path.Combine(Path.GetTempPath(), $"missing-click-{Guid.NewGuid():N}.so"),
                "Unable to load click-rs native library");

            string source = Path.Combine(
                TestSupport.RepositoryRoot(), "bindings", "csharp", "tests", "native", "wrong_abi.c");
            ProcessStartInfo compiler = new("cc")
            {
                RedirectStandardError = true,
                UseShellExecute = false,
            };
            compiler.ArgumentList.Add("-shared");
            compiler.ArgumentList.Add("-fPIC");
            compiler.ArgumentList.Add(source);
            compiler.ArgumentList.Add("-o");
            compiler.ArgumentList.Add(wrongLibrary);
            using (Process process = Process.Start(compiler)!)
            {
                string compilerError = process.StandardError.ReadToEnd();
                Assert.True(process.WaitForExit(10_000));
                Assert.True(process.ExitCode == 0, compilerError);
            }
            AssertLoaderFailure(wrongLibrary, "required ABI 1.0 snapshot 1.0 surface");
        }
        finally
        {
            File.Delete(invalidLibrary);
            File.Delete(wrongLibrary);
        }

        void AssertLoaderFailure(string library, string expectedError)
        {
            ProcessStartInfo start = new("dotnet")
            {
                RedirectStandardError = true,
                RedirectStandardOutput = true,
                UseShellExecute = false,
            };
            start.ArgumentList.Add(demo);
            start.Environment["CLICK_RS_NATIVE_LIBRARY"] = library;
            using Process process = Process.Start(start)!;
            string error = process.StandardError.ReadToEnd();
            Assert.True(process.WaitForExit(10_000));
            Assert.NotEqual(0, process.ExitCode);
            Assert.Contains(expectedError, error, StringComparison.Ordinal);
        }
    }

    private static ClickCommand CanonicalGraph(out int released)
    {
        released = 0;
        using ClickCommandBuilder greetBuilder = ClickCommandBuilder.Create("greet")
            .Configure(new ClickCommandConfig { Help = ClickOptionalText.From("Emit a greeting.") })
            .BoolOption("--shout", "Uppercase the greeting.")
            .StringArgument("name", "Name to greet.")
            .Callback(context =>
            {
                context.WriteStdout("hello\n");
                context.WriteStderr("note\n");
                return ClickCallbackResult.String("callback-value");
            });
        using ClickCommand greet = greetBuilder.Finish();
        using ClickCommandBuilder exitBuilder = ClickCommandBuilder.Create("exit")
            .Callback(context =>
            {
                context.WriteStdout("exit\n");
                return ClickCallbackResult.Exit(19);
            });
        using ClickCommand exit = exitBuilder.Finish();
        using ClickGroupBuilder group = ClickGroupBuilder.Create("bindings-core")
            .Configure(new ClickGroupConfig { Help = ClickOptionalText.From("Binding-safe graph.") })
            .Command(greet)
            .Command(exit);
        return group.Finish();
    }

    private static ClickInvocation Request(params string[] arguments) => new()
    {
        ProgramName = "bindings-core",
        Arguments = arguments,
        Environment = new Dictionary<string, string> { ["CLICK_CANONICAL"] = "explicit" },
        LogicalCwd = "/workspace",
        PathFlavor = ClickPathFlavor.Posix,
    };

    private static unsafe void AssertInvalidEvent(NativeOutputEvent value)
    {
        try
        {
            ClickInvocationResult.ValidateEvent(value, 0);
        }
        catch (ClickException)
        {
            return;
        }
        Assert.Fail("Malformed native event receipt was accepted.");
    }
}

internal static class InterlockedExtensions
{
    internal static void Max(ref int location, int value)
    {
        int observed;
        do
        {
            observed = Volatile.Read(ref location);
            if (observed >= value)
            {
                return;
            }
        }
        while (Interlocked.CompareExchange(ref location, value, observed) != observed);
    }
}
