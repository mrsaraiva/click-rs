//! Built-in shell completion helpers for common patterns.

use std::panic::{catch_unwind, AssertUnwindSafe};

use crate::completion::callback_filesystem_entry_limit;
use crate::host::{DirectoryListingCompleteness, FileKind, FilesystemHostError, PathFlavor};
use crate::types::{CompletionItem, CompletionProviderError};
use crate::Context;

const FILESYSTEM_HOST_PANIC_CODE: u64 = 1;

/// Complete environment variable names using case-insensitive substring matching.
pub fn env_vars(
    ctx: &Context,
    incomplete: &str,
) -> Result<Vec<CompletionItem>, CompletionProviderError> {
    let needle = incomplete.to_lowercase();
    Ok(ctx
        .environment()
        .iter()
        .filter(|(key, _)| key.to_lowercase().contains(&needle))
        .map(|(key, _)| CompletionItem::new(key.to_owned()))
        .collect())
}

/// Complete directory paths.
///
/// Supports both bare names (`src`) and nested prefixes (`foo/bar`).
pub fn directories(
    ctx: &Context,
    incomplete: &str,
) -> Result<Vec<CompletionItem>, CompletionProviderError> {
    let Some(filesystem) = ctx.host().filesystem() else {
        return Err(CompletionProviderError::FilesystemUnavailable);
    };
    let (parent_text, prefix, separator) = split_incomplete(incomplete, ctx.path_flavor());
    let logical_parent = ctx
        .logical_cwd()
        .resolve(if parent_text.is_empty() {
            "."
        } else {
            parent_text
        })
        .map_err(|error| CompletionProviderError::MalformedItem {
            message: error.to_string(),
        })?;
    let entries = match catch_unwind(AssertUnwindSafe(|| {
        filesystem.read_dir(logical_parent.absolute_path())
    })) {
        Err(_) => {
            return Err(CompletionProviderError::ProviderFailure {
                stable_code: FILESYSTEM_HOST_PANIC_CODE,
                message: "filesystem host panicked".to_owned(),
            });
        }
        Ok(Ok(entries)) => entries,
        Ok(Err(FilesystemHostError::NotFound | FilesystemHostError::NotDirectory)) => {
            return Ok(Vec::new());
        }
        Ok(Err(FilesystemHostError::Denied {
            stable_code,
            message,
        })) => {
            return Err(CompletionProviderError::FilesystemDenied {
                stable_code: stable_code.into(),
                message,
            });
        }
        Ok(Err(FilesystemHostError::IoError {
            stable_code,
            message,
        })) => {
            return Err(CompletionProviderError::FilesystemIoError {
                stable_code: stable_code.into(),
                message,
            });
        }
        Ok(Err(FilesystemHostError::ProtocolError { violation })) => {
            return Err(CompletionProviderError::ProviderFailure {
                stable_code: 5,
                message: violation.to_owned(),
            });
        }
        Ok(Err(FilesystemHostError::ResponseLimitExceeded { actual, maximum })) => {
            return Err(CompletionProviderError::LimitExceeded { actual, maximum });
        }
        Ok(Err(FilesystemHostError::ExecutionLimitExceeded { actual, maximum })) => {
            return Err(CompletionProviderError::ExecutionLimitExceeded { actual, maximum });
        }
        Ok(Err(FilesystemHostError::AdapterPanicked)) => {
            return Err(CompletionProviderError::ProviderFailure {
                stable_code: 7,
                message: "filesystem host adapter panicked".to_owned(),
            });
        }
        Ok(Err(FilesystemHostError::ReentryDenied)) => {
            return Err(CompletionProviderError::FilesystemReentryDenied);
        }
        Ok(Err(FilesystemHostError::Cancelled { .. })) => {
            return Err(CompletionProviderError::Cancelled);
        }
    };
    if entries.completeness() == DirectoryListingCompleteness::Truncated {
        return Err(CompletionProviderError::ProviderFailure {
            stable_code: 2,
            message: "filesystem host returned a truncated directory listing".to_owned(),
        });
    }
    let entries = entries.into_entries();
    let maximum = callback_filesystem_entry_limit(ctx);
    if entries.len() > maximum {
        return Err(CompletionProviderError::LimitExceeded {
            actual: entries.len() as u64,
            maximum: maximum as u64,
        });
    }

    let mut items: Vec<_> = entries
        .into_iter()
        .filter(|entry| {
            entry.kind == FileKind::Directory
                && entry.name != "."
                && entry.name != ".."
                && entry.name.starts_with(prefix)
        })
        .map(|entry| {
            let value = if parent_text.is_empty() {
                entry.name
            } else {
                format!("{parent_text}{separator}{}", entry.name)
            };
            CompletionItem::with_type(value, "dir")
        })
        .collect();
    items.sort_by(|left, right| left.value.as_bytes().cmp(right.value.as_bytes()));
    Ok(items)
}

fn split_incomplete(incomplete: &str, flavor: PathFlavor) -> (&str, &str, char) {
    let separator = match flavor {
        PathFlavor::Posix => '/',
        PathFlavor::Windows => '\\',
    };
    let split = match flavor {
        PathFlavor::Posix => incomplete.rfind('/'),
        PathFlavor::Windows => incomplete.rfind(['/', '\\']),
    };
    match split {
        Some(index) => (&incomplete[..index], &incomplete[index + 1..], separator),
        None => ("", incomplete, separator),
    }
}

/// Build a completion callback from static values.
pub fn choices(
    values: &'static [&'static str],
) -> impl Fn(&Context, &str) -> Result<Vec<CompletionItem>, CompletionProviderError>
       + Send
       + Sync
       + 'static {
    move |_ctx: &Context, incomplete: &str| {
        Ok(values
            .iter()
            .copied()
            .filter(|value| value.contains(incomplete))
            .map(CompletionItem::new)
            .collect())
    }
}

/// Build a completion callback from static `(value, help)` pairs.
pub fn choices_with_help(
    values: &'static [(&'static str, &'static str)],
) -> impl Fn(&Context, &str) -> Result<Vec<CompletionItem>, CompletionProviderError>
       + Send
       + Sync
       + 'static {
    move |_ctx: &Context, incomplete: &str| {
        Ok(values
            .iter()
            .copied()
            .filter(|(value, help)| value.contains(incomplete) || help.contains(incomplete))
            .map(|(value, help)| CompletionItem::new(value).with_help(help))
            .collect())
    }
}
