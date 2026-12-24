// Command callbacks deliberately receive the explicit Arc of a thread-confined
// context so pass-context adapters never recover it from TLS.
#![allow(clippy::arc_with_non_send_sync)]

//! Decorator-like convenience helpers.
//!
//! Python Click exposes a decorator factory `make_pass_decorator()` that creates
//! decorators to pass a Rust-only resource from the context into callbacks.
//!
//! Rust doesn't have function decorators, so click-rs provides a small adapter
//! that converts a function `Fn(&T, &Context)` into a standard `CommandCallback`,
//! looking up `T` from the explicitly retained invocation context.

use std::marker::PhantomData;
use std::sync::Arc;

use crate::command::CommandCallback;
use crate::context::Context;
use crate::error::{ClickError, Result};
use crate::value::ClickValue;

/// A decorator factory for passing a process-local resource of type `T` to a callback.
///
/// Create one with [`make_pass_decorator`], then call [`PassDecorator::decorate`]
/// to wrap a function that expects `&T`.
///
/// Resources are stored outside [`ClickValue`] semantics under their Rust type
/// name and are never projected into snapshots or foreign bindings.
pub struct PassDecorator<T> {
    _marker: PhantomData<T>,
}

/// Create a pass-decorator for `T`.
///
/// # Example
///
/// ```rust
/// use click::{make_pass_decorator, ContextBuilder};
///
/// #[derive(Debug)]
/// struct AppState {
///     value: i32,
/// }
///
/// let cb = make_pass_decorator::<AppState>().decorate(|state, _ctx| {
///     assert_eq!(state.value, 123);
///     Ok(().into())
/// });
///
/// let ctx = std::sync::Arc::new(
///     ContextBuilder::new()
///         .resource(std::any::type_name::<AppState>(), AppState { value: 123 })
///         .build(),
/// );
/// cb(&ctx).unwrap();
/// ```
pub fn make_pass_decorator<T: Send + Sync + 'static>() -> PassDecorator<T> {
    PassDecorator {
        _marker: PhantomData,
    }
}

impl<T: Send + Sync + 'static> PassDecorator<T> {
    /// Wrap a function that expects `&T` into a click-rs [`CommandCallback`].
    pub fn decorate<F>(self, f: F) -> CommandCallback
    where
        F: Fn(&T, &Context) -> Result<ClickValue> + Send + Sync + 'static,
    {
        Box::new(move |ctx: &Arc<Context>| {
            let resource = ctx
                .get_resource::<T>(std::any::type_name::<T>())
                .ok_or_else(|| {
                    ClickError::usage("Missing typed resource for make_pass_decorator().")
                })?;
            f(resource, ctx.as_ref())
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::context::ContextBuilder;

    #[derive(Debug)]
    struct AppState {
        value: i32,
    }

    #[test]
    fn test_make_pass_decorator_passes_obj() {
        let cb = make_pass_decorator::<AppState>().decorate(|state, _ctx| {
            assert_eq!(state.value, 7);
            Ok(ClickValue::Null)
        });

        let ctx = Arc::new(
            ContextBuilder::new()
                .resource(std::any::type_name::<AppState>(), AppState { value: 7 })
                .build(),
        );
        cb(&ctx).unwrap();
    }

    #[test]
    fn test_make_pass_decorator_finds_obj_from_parent() {
        let cb = make_pass_decorator::<AppState>().decorate(|state, _ctx| {
            assert_eq!(state.value, 9);
            Ok(ClickValue::Null)
        });

        let parent = Arc::new(
            ContextBuilder::new()
                .resource(std::any::type_name::<AppState>(), AppState { value: 9 })
                .build(),
        );
        let child = Arc::new(ContextBuilder::new().parent(parent).build());
        cb(&child).unwrap();
    }
}
