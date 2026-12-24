//! Token generation for projecting closed `ClickValue` semantics into Rust fields.

use proc_macro2::TokenStream;
use quote::quote;
use syn::{Error, GenericArgument, PathArguments, Result, Type};

fn terminal_ident(ty: &Type) -> Option<String> {
    match ty {
        Type::Path(path) => path
            .path
            .segments
            .last()
            .map(|segment| segment.ident.to_string()),
        _ => None,
    }
}

fn generic_inner<'a>(ty: &'a Type, expected: &str) -> Option<&'a Type> {
    let Type::Path(path) = ty else {
        return None;
    };
    let segment = path.path.segments.last()?;
    if segment.ident != expected {
        return None;
    }
    let PathArguments::AngleBracketed(arguments) = &segment.arguments else {
        return None;
    };
    match arguments.args.first()? {
        GenericArgument::Type(inner) => Some(inner),
        _ => None,
    }
}

fn vec_inner(ty: &Type) -> Option<&Type> {
    generic_inner(ty, "Vec")
}

/// Generate an `Option<T>` expression that copies one `ClickValue` into `T`.
///
/// `value` must evaluate to `&click::ClickValue`. The generated projection is
/// deliberately closed: supported fields use the matching semantic variant and
/// lists recurse element-by-element. Unknown Rust types are rejected instead of
/// inferring a `FromStr` projection. Custom converters must expose their result
/// through an explicitly supported `ClickValue` representation.
pub fn conversion(value: TokenStream, ty: &Type) -> Result<TokenStream> {
    if let Some(inner) = vec_inner(ty) {
        let inner_conversion = conversion(quote! { __click_item }, inner)?;
        return Ok(quote! {
            (#value)
                .as_list()
                .or_else(|| (#value).as_tuple())
                .and_then(|__click_values| {
                    __click_values
                        .iter()
                        .map(|__click_item| #inner_conversion)
                        .collect::<Option<Vec<_>>>()
                })
        });
    }

    let conversion = match terminal_ident(ty).as_deref() {
        Some("ClickValue") => quote! { Some((#value).clone()) },
        Some("ClickDateTime") => quote! { (#value).as_datetime() },
        Some("Uuid") => quote! {
            (#value)
                .as_uuid_bytes()
                .map(|__click_value| #ty::from_bytes(*__click_value))
        },
        Some("NaiveDateTime") => quote! {
            (#value).as_datetime().and_then(|__click_value| {
                #ty::from_timestamp_opt(
                    __click_value.unix_seconds(),
                    __click_value.nanosecond(),
                )
            })
        },
        Some("TupleValue") => quote! {
            match (#value) {
                click::ClickValue::String(__click_value) => {
                    Some(#ty::String(__click_value.clone()))
                }
                click::ClickValue::I64(__click_value) => Some(#ty::Int(*__click_value)),
                click::ClickValue::F64(__click_value) => Some(#ty::Float(__click_value.get())),
                click::ClickValue::Bool(__click_value) => Some(#ty::Bool(*__click_value)),
                _ => None,
            }
        },
        Some("String") => quote! { (#value).as_str().map(str::to_owned) },
        Some("bool") => quote! { (#value).as_bool() },
        Some("i64") => quote! { (#value).as_i64() },
        Some("i32") => quote! {
            (#value)
                .as_i64()
                .and_then(|__click_value| i32::try_from(__click_value).ok())
        },
        Some("i16") => quote! {
            (#value)
                .as_i64()
                .and_then(|__click_value| i16::try_from(__click_value).ok())
        },
        Some("i8") => quote! {
            (#value)
                .as_i64()
                .and_then(|__click_value| i8::try_from(__click_value).ok())
        },
        Some("isize") => quote! {
            (#value)
                .as_i64()
                .and_then(|__click_value| isize::try_from(__click_value).ok())
        },
        Some("u64") => quote! {
            (#value)
                .as_i64()
                .and_then(|__click_value| u64::try_from(__click_value).ok())
        },
        Some("u32") => quote! {
            (#value)
                .as_i64()
                .and_then(|__click_value| u32::try_from(__click_value).ok())
        },
        Some("u16") => quote! {
            (#value)
                .as_i64()
                .and_then(|__click_value| u16::try_from(__click_value).ok())
        },
        Some("u8") => quote! {
            (#value)
                .as_i64()
                .and_then(|__click_value| u8::try_from(__click_value).ok())
        },
        Some("usize") => quote! {
            (#value)
                .as_i64()
                .and_then(|__click_value| usize::try_from(__click_value).ok())
        },
        Some("f64") => quote! { (#value).as_f64() },
        Some("f32") => quote! {
            (#value)
                .as_f64()
                .map(|__click_value| __click_value as f32)
        },
        _ => {
            return Err(Error::new_spanned(
                ty,
                "unsupported derived field type: use a Rust type with an explicit ClickValue projection; custom_type converters should use ClickValue when they produce an application-defined representation",
            ));
        }
    };
    Ok(conversion)
}

/// Generate a conversion error tied to a concrete Click parameter.
pub fn mismatch_error(param_name: TokenStream) -> TokenStream {
    quote! {
        click::ClickError::bad_parameter_named(
            "semantic value does not match the derived Rust field type",
            #param_name,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unknown_field_types_do_not_infer_from_str() {
        let ty: Type = syn::parse_quote!(ApplicationValue);
        let error = conversion(quote! { value }, &ty).unwrap_err();
        assert!(error.to_string().contains("unsupported derived field type"));
    }

    #[test]
    fn unknown_list_element_types_do_not_infer_from_str() {
        let ty: Type = syn::parse_quote!(Vec<ApplicationValue>);
        let error = conversion(quote! { value }, &ty).unwrap_err();
        assert!(error.to_string().contains("unsupported derived field type"));
    }
}
