using System.Reflection;
using System.Runtime.InteropServices;
using System.Text.RegularExpressions;

namespace ClickRs.Tests;

internal static partial class TestSupport
{
    internal static string RepositoryRoot()
    {
        DirectoryInfo? current = new(AppContext.BaseDirectory);
        while (current is not null)
        {
            if (File.Exists(Path.Combine(current.FullName, "ffi", "include", "click.h")))
            {
                return current.FullName;
            }
            current = current.Parent;
        }
        throw new DirectoryNotFoundException("Could not locate click-rs repository root.");
    }

    internal static HashSet<string> HeaderSymbols()
    {
        string header = File.ReadAllText(FrozenHeaderPath());
        return SymbolRegex().Matches(header).Select(match => match.Groups[1].Value).ToHashSet(StringComparer.Ordinal);
    }

    internal static string FrozenHeaderPath() =>
        Environment.GetEnvironmentVariable("CLICK_RS_FROZEN_HEADER") is { Length: > 0 } path
            ? Path.GetFullPath(path)
            : Path.Combine(RepositoryRoot(), "ffi", "include", "click.h");

    internal static HashSet<string> ReleaseSymbols() => HeaderSymbols()
        .Where(name => !name.StartsWith("click_test_", StringComparison.Ordinal))
        .ToHashSet(StringComparer.Ordinal);

    internal static HashSet<string> ProjectedSymbols() => typeof(NativeMethods)
        .GetMethods(BindingFlags.Static | BindingFlags.NonPublic)
        .Select(method => method.GetCustomAttribute<LibraryImportAttribute>()?.EntryPoint)
        .Where(name => name is not null && name.StartsWith("click_", StringComparison.Ordinal))
        .Cast<string>()
        .ToHashSet(StringComparer.Ordinal);

    [GeneratedRegex(@"\b(click_[a-z0-9_]+)\s*\(")]
    private static partial Regex SymbolRegex();
}
