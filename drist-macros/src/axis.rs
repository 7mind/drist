//! `#[derive(Axis)]`.

use proc_macro2::{Span, TokenStream};
use quote::quote;
use syn::ext::IdentExt;
use syn::spanned::Spanned;
use syn::{Attribute, Data, DeriveInput, Error, Fields, LitStr, Result};

use crate::names::kebab_case;

/// The characters that the text form of a choice, `axis:choice` in lists separated by commas,
/// reserves.
const RESERVED: [char; 3] = [':', ',', ' '];

pub(crate) fn expand(item: TokenStream) -> Result<TokenStream> {
    let input: DeriveInput = syn::parse2(item)?;
    let data = match &input.data {
        Data::Enum(data) => data,
        Data::Struct(data) => {
            return Err(Error::new(
                data.struct_token.span,
                "an axis is an enumeration of unit variants; this is a struct",
            ));
        }
        Data::Union(data) => {
            return Err(Error::new(
                data.union_token.span,
                "an axis is an enumeration of unit variants; this is a union",
            ));
        }
    };
    if !input.generics.params.is_empty() || input.generics.where_clause.is_some() {
        return Err(Error::new_spanned(
            &input.generics,
            "an axis cannot have generic parameters: its choices are one closed list",
        ));
    }
    if data.variants.is_empty() {
        return Err(Error::new(
            input.ident.span(),
            "an axis needs at least one choice: the enumeration has no variants",
        ));
    }

    let name = match string_attribute(&input.attrs, "name")? {
        Some(name) => checked(name.value(), name.span())?,
        None => checked(
            kebab_case(&input.ident.unraw().to_string()),
            input.ident.span(),
        )?,
    };

    let mut choices: Vec<String> = Vec::new();
    let mut arms = Vec::new();
    for (index, variant) in data.variants.iter().enumerate() {
        if !matches!(variant.fields, Fields::Unit) {
            return Err(Error::new(
                variant.fields.span(),
                "a choice of an axis is a unit variant; this one has fields",
            ));
        }
        let choice = match string_attribute(&variant.attrs, "rename")? {
            Some(rename) => checked(rename.value(), rename.span())?,
            None => checked(
                kebab_case(&variant.ident.unraw().to_string()),
                variant.ident.span(),
            )?,
        };
        if choices.contains(&choice) {
            return Err(Error::new(
                variant.ident.span(),
                format!("the axis already has a choice named {choice:?}"),
            ));
        }
        choices.push(choice);
        let ident = &variant.ident;
        arms.push(quote!(Self::#ident => #index));
    }

    let ident = &input.ident;
    Ok(quote! {
        #[automatically_derived]
        #[allow(deprecated)]
        impl ::drist::Axis for #ident {
            const NAME: &'static ::core::primitive::str = #name;
            const CHOICES: &'static [&'static ::core::primitive::str] = &[#(#choices),*];
            fn index(self) -> ::core::primitive::usize {
                match self {
                    #(#arms,)*
                }
            }
        }
    })
}

/// The name, if it can be an axis or a choice.
fn checked(name: String, span: Span) -> Result<String> {
    if name.is_empty() {
        return Err(Error::new(span, "the name of an axis or a choice is empty"));
    }
    if name.contains(RESERVED) {
        return Err(Error::new(
            span,
            format!("the name {name:?} must not contain ':', ',' or a space"),
        ));
    }
    Ok(name)
}

/// The value of `key` in the `#[axis(key = "...")]` attributes, which may name no other key.
fn string_attribute(attrs: &[Attribute], key: &str) -> Result<Option<LitStr>> {
    let mut found: Option<LitStr> = None;
    for attr in attrs.iter().filter(|attr| attr.path().is_ident("axis")) {
        attr.parse_nested_meta(|meta| {
            if !meta.path.is_ident(key) {
                return Err(meta.error(format!(
                    "unknown key; here `#[axis({key} = \"...\")]` is expected"
                )));
            }
            if found.is_some() {
                return Err(meta.error(format!("`{key}` is given twice")));
            }
            found = Some(meta.value()?.parse()?);
            Ok(())
        })?;
    }
    Ok(found)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_plain_enumeration_expands() {
        let input = quote! {
            #[axis(name = "repo")]
            enum Repository { Prod = 3, #[axis(rename = "memory")] Dummy = 1 }
        };
        assert!(expand(input).is_ok());
    }

    #[test]
    fn every_documented_refusal_is_an_error() {
        let refused = [
            (
                "a struct",
                quote!(
                    struct Repo;
                ),
            ),
            ("a union", quote!(union Repo { a: u8 })),
            (
                "no variants",
                quote!(
                    enum Repo {}
                ),
            ),
            (
                "a tuple variant",
                quote!(
                    enum Repo {
                        Prod(u8),
                    }
                ),
            ),
            (
                "a struct variant",
                quote!(
                    enum Repo {
                        Prod { a: u8 },
                    }
                ),
            ),
            (
                "a type parameter",
                quote!(
                    enum Repo<T> {
                        Prod,
                    }
                ),
            ),
            (
                "a lifetime parameter",
                quote!(
                    enum Repo<'a> {
                        Prod,
                    }
                ),
            ),
            (
                "a where clause",
                quote!(
                    enum Repo
                    where
                        u8: Copy,
                    {
                        Prod,
                    }
                ),
            ),
            (
                "an empty name",
                quote!(
                    #[axis(name = "")]
                    enum Repo {
                        Prod,
                    }
                ),
            ),
            (
                "an empty rename",
                quote!(
                    enum Repo {
                        #[axis(rename = "")]
                        Prod,
                    }
                ),
            ),
            (
                "a colon",
                quote!(
                    #[axis(name = "a:b")]
                    enum Repo {
                        Prod,
                    }
                ),
            ),
            (
                "a comma",
                quote!(
                    enum Repo {
                        #[axis(rename = "a,b")]
                        Prod,
                    }
                ),
            ),
            (
                "a space",
                quote!(
                    #[axis(name = "a b")]
                    enum Repo {
                        Prod,
                    }
                ),
            ),
            (
                "a repeated choice",
                quote!(
                    enum Repo {
                        Prod,
                        #[axis(rename = "prod")]
                        Dummy,
                    }
                ),
            ),
            (
                "a repeated variant name in kebab case",
                quote!(
                    enum Repo {
                        HttpServer,
                        HTTPServer,
                    }
                ),
            ),
            (
                "an unknown key",
                quote!(
                    #[axis(title = "repo")]
                    enum Repo {
                        Prod,
                    }
                ),
            ),
            (
                "rename on the enumeration",
                quote!(
                    #[axis(rename = "repo")]
                    enum Repo {
                        Prod,
                    }
                ),
            ),
            (
                "name on a variant",
                quote!(
                    enum Repo {
                        #[axis(name = "prod")]
                        Prod,
                    }
                ),
            ),
            (
                "a key given twice",
                quote!(
                    #[axis(name = "a", name = "b")]
                    enum Repo {
                        Prod,
                    }
                ),
            ),
            (
                "an attribute without arguments",
                quote!(
                    #[axis]
                    enum Repo {
                        Prod,
                    }
                ),
            ),
            (
                "a name that is not a string",
                quote!(
                    #[axis(name = 3)]
                    enum Repo {
                        Prod,
                    }
                ),
            ),
        ];
        for (case, input) in refused {
            assert!(expand(input).is_err(), "{case}");
        }
    }
}
