//! `#[drist::interface]`.

use proc_macro2::{Ident, Span, TokenStream};
use quote::{ToTokens, quote};
use syn::parse::Parser;
use syn::punctuated::Punctuated;
use syn::{
    Error, Generics, Item, ItemTrait, Lifetime, Result, Token, TraitItem, Type, TypeParamBound,
    WherePredicate, parse_quote,
};

use crate::names::{fresh_ident, fresh_lifetime, identifiers};

pub(crate) fn expand(arguments: TokenStream, item: TokenStream) -> Result<TokenStream> {
    let asserts_sync = parse_arguments(arguments)?;
    let item: Item = syn::parse2(item)?;
    let Item::Trait(definition) = &item else {
        return Err(Error::new_spanned(
            &item,
            "#[drist::interface] marks a trait; for another type, a constructor can return `Arc<dyn Trait>` instead",
        ));
    };
    refuse_unnameable(definition)?;

    let mut taken = identifiers(definition.to_token_stream());
    let implementation = fresh_ident("__T", &mut taken);
    let outer = fresh_lifetime("__x", &mut taken);
    let inner = fresh_lifetime("__a", &mut taken);

    let ident = &definition.ident;
    let (_, arguments, _) = definition.generics.split_for_impl();
    let trait_path = quote!(#ident #arguments);
    let mut generics = definition.generics.clone();
    for param in generics.type_params_mut() {
        param.bounds.push(parse_quote!('static));
        param.default = None;
    }
    let auto = quote!(::std::marker::Send + ::std::marker::Sync);
    let plain = quote!(dyn #trait_path);
    let sync = quote!(dyn #trait_path + #auto);

    // the trait object of a trait that is `'static` has no shorter lifetime to borrow it with
    let outer = (!is_static(definition)).then_some(&outer);
    let mut out = item.to_token_stream();
    out.extend(interface_impl(
        &generics,
        &implementation,
        &plain,
        &trait_path,
    ));
    if asserts_sync || names_send_and_sync(definition) {
        out.extend(borrowable_impl(&generics, outer, &inner, &plain));
    }
    out.extend(interface_impl(
        &generics,
        &implementation,
        &sync,
        &quote!(#trait_path + #auto),
    ));
    out.extend(borrowable_impl(&generics, outer, &inner, &sync));
    Ok(out)
}

/// Whether the attribute is written `#[drist::interface(sync)]`.
fn parse_arguments(arguments: TokenStream) -> Result<bool> {
    let mut sync = false;
    let parser = syn::meta::parser(|meta| {
        if !meta.path.is_ident("sync") {
            return Err(meta.error("unknown argument; the only argument is `sync`"));
        }
        if sync {
            return Err(meta.error("`sync` is given twice"));
        }
        sync = true;
        Ok(())
    });
    parser.parse2(arguments)?;
    Ok(sync)
}

/// Refuses a trait whose trait object type the macro cannot write without knowing more.
fn refuse_unnameable(definition: &ItemTrait) -> Result<()> {
    let ident = &definition.ident;
    if let Some(lifetime) = definition.generics.lifetimes().next() {
        return Err(Error::new_spanned(
            lifetime,
            format!(
                "#[drist::interface] cannot name the trait object of `{ident}`, which has a lifetime parameter; a constructor can return `Arc<dyn {ident}<...>>` instead, which needs no mark"
            ),
        ));
    }
    let undefined = definition.items.iter().find_map(|item| match item {
        TraitItem::Type(associated) if associated.default.is_none() => Some(associated),
        _ => None,
    });
    match undefined {
        Some(associated) => Err(Error::new_spanned(
            associated,
            format!(
                "#[drist::interface] cannot name the trait object of `{ident}`, which has the associated type `{}`; a constructor can return `Arc<dyn {ident}<{} = ...>>` instead, which needs no mark",
                associated.ident, associated.ident
            ),
        )),
        None => Ok(()),
    }
}

/// Whether the supertraits of the trait, or the bounds of `Self` in its where clause, name both
/// `Send` and `Sync`.
fn names_send_and_sync(definition: &ItemTrait) -> bool {
    let mut names: Vec<String> = bound_names(&definition.supertraits);
    if let Some(where_clause) = &definition.generics.where_clause {
        for predicate in &where_clause.predicates {
            match predicate {
                WherePredicate::Type(predicate) if is_self(&predicate.bounded_ty) => {
                    names.extend(bound_names(&predicate.bounds));
                }
                _ => {}
            }
        }
    }
    names.iter().any(|name| name == "Send") && names.iter().any(|name| name == "Sync")
}

/// Whether the supertraits of the trait, or the bounds of `Self` in its where clause, name the
/// lifetime `'static`.
fn is_static(definition: &ItemTrait) -> bool {
    let names_static = |bounds: &Punctuated<TypeParamBound, Token![+]>| {
        bounds.iter().any(|bound| match bound {
            TypeParamBound::Lifetime(lifetime) => lifetime.ident == "static",
            _ => false,
        })
    };
    names_static(&definition.supertraits)
        || definition
            .generics
            .where_clause
            .iter()
            .flat_map(|where_clause| &where_clause.predicates)
            .any(|predicate| match predicate {
                WherePredicate::Type(predicate) => {
                    is_self(&predicate.bounded_ty) && names_static(&predicate.bounds)
                }
                _ => false,
            })
}

fn is_self(ty: &Type) -> bool {
    match ty {
        Type::Path(path) => path.qself.is_none() && path.path.is_ident("Self"),
        Type::Group(group) => is_self(&group.elem),
        Type::Paren(paren) => is_self(&paren.elem),
        _ => false,
    }
}

/// The last segments of the paths of the trait bounds that are not relaxed (`?Trait`).
fn bound_names(bounds: &Punctuated<TypeParamBound, Token![+]>) -> Vec<String> {
    bounds
        .iter()
        .filter_map(|bound| match bound {
            TypeParamBound::Trait(bound) if bound.maybe.is_none() => bound
                .path
                .segments
                .last()
                .map(|segment| segment.ident.to_string()),
            _ => None,
        })
        .collect()
}

/// `Interface<I>` for the trait object `object`, for every implementation `I` of `bounds`.
fn interface_impl(
    generics: &Generics,
    implementation: &Ident,
    object: &TokenStream,
    bounds: &TokenStream,
) -> TokenStream {
    let mut generics = generics.clone();
    generics
        .params
        .push(parse_quote!(#implementation: #bounds + 'static));
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    let this = Ident::new("__drist_this", Span::mixed_site());
    quote! {
        #[automatically_derived]
        #[allow(clippy::type_repetition_in_bounds)]
        impl #impl_generics ::drist::Interface<#implementation> for #object #where_clause {
            fn upcast(#this: ::std::sync::Arc<#implementation>) -> ::std::sync::Arc<Self> {
                #this
            }
        }
    }
}

/// `Borrowable` for the trait object `object`. With `outer`, for the trait object of any
/// lifetime, which a parameter sees as that of the lifetime `inner` for the time of a call;
/// without, for the trait object itself, which is then `'static`.
fn borrowable_impl(
    generics: &Generics,
    outer: Option<&Lifetime>,
    inner: &Lifetime,
    object: &TokenStream,
) -> TokenStream {
    let mut generics = generics.clone();
    let (borrowed, at) = match outer {
        Some(outer) => {
            generics.params.insert(0, parse_quote!(#outer));
            (quote!(#object + #outer), quote!(#object + #inner))
        }
        None => (object.clone(), object.clone()),
    };
    let (impl_generics, _, where_clause) = generics.split_for_impl();
    let component = Ident::new("__drist_component", Span::mixed_site());
    quote! {
        #[automatically_derived]
        #[allow(clippy::type_repetition_in_bounds)]
        impl #impl_generics ::drist::Borrowable for #borrowed #where_clause {
            type Key = #object;
            type At<#inner> = #at;
            fn shorten<#inner>(#component: &#inner Self::Key) -> &#inner Self::At<#inner> {
                #component
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// How many `Borrowable` impls the expansion has.
    fn borrowable_impls(arguments: TokenStream, item: TokenStream) -> usize {
        impls_of("Borrowable", arguments, item)
    }

    /// How many impls of the trait with this last path segment the expansion has.
    fn impls_of(trait_name: &str, arguments: TokenStream, item: TokenStream) -> usize {
        let expanded = expand(arguments, item).expect("the trait is accepted");
        let file: syn::File = syn::parse2(expanded).expect("the expansion is a list of items");
        file.items
            .iter()
            .filter(|item| match item {
                Item::Impl(implementation) => implementation
                    .trait_
                    .as_ref()
                    .and_then(|(path, _)| path.segments.last())
                    .is_some_and(|segment| segment.ident == trait_name),
                _ => false,
            })
            .count()
    }

    // "Any implementation of the trait can then be bound to the key `dyn Trait` and to the key
    // `dyn Trait + Send + Sync`", whether or not the trait object is borrowable.
    /// The numbers of lifetime parameters of the `Borrowable` impls of the expansion.
    fn borrowable_lifetimes(item: TokenStream) -> Vec<usize> {
        let expanded = expand(quote!(), item).expect("the trait is accepted");
        let file: syn::File = syn::parse2(expanded).expect("the expansion is a list of items");
        file.items
            .iter()
            .filter_map(|item| match item {
                Item::Impl(implementation)
                    if implementation
                        .trait_
                        .as_ref()
                        .and_then(|(path, _)| path.segments.last())
                        .is_some_and(|segment| segment.ident == "Borrowable") =>
                {
                    Some(implementation.generics.lifetimes().count())
                }
                _ => None,
            })
            .collect()
    }

    // the trait object of a trait that is `'static` is borrowed as itself, with no shorter
    // lifetime, whichever way the bound is written
    #[test]
    fn a_static_trait_object_is_borrowed_without_a_lifetime_parameter() {
        for item in [
            quote!(
                trait A: Send + Sync + 'static {}
            ),
            quote!(
                trait A where
                    Self: Send + Sync + 'static,
                {
                }
            ),
        ] {
            let text = item.to_string();
            assert_eq!(borrowable_lifetimes(item), [0, 0], "{text}");
        }
        assert_eq!(
            borrowable_lifetimes(quote!(
                trait A: Send + Sync {}
            )),
            [1, 1]
        );
    }

    #[test]
    fn both_trait_objects_are_interfaces() {
        for item in [
            quote!(
                trait A: Send + Sync {}
            ),
            quote!(
                trait A {}
            ),
        ] {
            let text = item.to_string();
            assert_eq!(impls_of("Interface", quote!(), item), 2, "{text}");
        }
    }

    #[test]
    fn the_plain_trait_object_is_borrowable_only_when_it_is_send_and_sync() {
        let cases = [
            (
                quote!(),
                quote!(
                    trait A: Send + Sync {}
                ),
                2,
            ),
            (
                quote!(),
                quote!(
                    trait A: Sync + std::marker::Send {}
                ),
                2,
            ),
            (
                quote!(),
                quote!(
                    trait A where
                        Self: Send + Sync,
                    {
                    }
                ),
                2,
            ),
            (
                quote!(),
                quote!(
                    trait A: Send {}
                ),
                1,
            ),
            (
                quote!(),
                quote!(
                    trait A: ?Sized + Sync {}
                ),
                1,
            ),
            (
                quote!(),
                quote!(
                    trait A: Other {}
                ),
                1,
            ),
            (
                quote!(sync),
                quote!(
                    trait A: Other {}
                ),
                2,
            ),
            (
                quote!(),
                quote!(
                    trait A<T: Clone = u8>
                    where
                        T: Send,
                    {
                    }
                ),
                1,
            ),
        ];
        for (arguments, item, expected) in cases {
            let text = item.to_string();
            assert_eq!(borrowable_impls(arguments, item), expected, "{text}");
        }
    }

    #[test]
    fn every_documented_refusal_is_an_error() {
        let refused = [
            (
                "a struct",
                quote!(),
                quote!(
                    struct A;
                ),
            ),
            (
                "a function",
                quote!(),
                quote!(
                    fn a() {}
                ),
            ),
            (
                "a lifetime parameter",
                quote!(),
                quote!(
                    trait A<'a>: Send + Sync {}
                ),
            ),
            (
                "an associated type",
                quote!(),
                quote!(
                    trait A: Send + Sync {
                        type Output;
                    }
                ),
            ),
            (
                "an unknown argument",
                quote!(send),
                quote!(
                    trait A {}
                ),
            ),
            (
                "an argument with a value",
                quote!(sync = true),
                quote!(
                    trait A {}
                ),
            ),
            (
                "a repeated argument",
                quote!(sync, sync),
                quote!(
                    trait A {}
                ),
            ),
        ];
        for (case, arguments, item) in refused {
            assert!(expand(arguments, item).is_err(), "{case}");
        }
    }
}
