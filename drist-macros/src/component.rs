//! `#[derive(Component)]`.

use proc_macro2::{Span, TokenStream};
use quote::{format_ident, quote};
use syn::{
    Attribute, Data, DeriveInput, Error, Field, Fields, GenericArgument, LitStr, PathArguments,
    Result, Type,
};

/// The most parameters a constructor function can have: the limit of `drist::IntoFunctoid`.
const MAX_PARAMETERS: usize = 16;

/// What a field receives.
enum Source {
    /// `Default::default()`.
    Default,
    /// The component of its type, named or not.
    Component(Option<LitStr>),
}

pub(crate) fn expand(item: TokenStream) -> Result<TokenStream> {
    let input: DeriveInput = syn::parse2(item)?;
    let fields = match &input.data {
        Data::Struct(data) => &data.fields,
        Data::Enum(data) => {
            return Err(Error::new(
                data.enum_token.span,
                "#[derive(Component)] builds a struct from its fields; this is an enumeration",
            ));
        }
        Data::Union(data) => {
            return Err(Error::new(
                data.union_token.span,
                "#[derive(Component)] builds a struct from its fields; this is a union",
            ));
        }
    };

    let mut parameters = Vec::new();
    let mut values = Vec::new();
    let mut names = Vec::new();
    for field in fields {
        let value = match source(field)? {
            Source::Default => quote!(::std::default::Default::default()),
            Source::Component(name) => {
                refuse_reference(&field.ty)?;
                let index = parameters.len();
                let parameter = format_ident!("__drist_p{}", index, span = Span::mixed_site());
                let ty = &field.ty;
                if let Some(name) = name {
                    names.push(quote!((#index, #name)));
                }
                if is_arc(ty) {
                    parameters.push(quote!(#parameter: #ty));
                    quote!(#parameter)
                } else {
                    parameters.push(quote!(#parameter: &#ty));
                    quote!(::std::clone::Clone::clone(#parameter))
                }
            }
        };
        values.push(value);
    }
    if parameters.len() > MAX_PARAMETERS {
        return Err(Error::new(
            input.ident.span(),
            format!(
                "#[derive(Component)] supports at most {MAX_PARAMETERS} dependencies, the most parameters a constructor can have; this struct has {}. Group some of them into a component of their own, or mark fields with #[default]",
                parameters.len()
            ),
        ));
    }

    let body = match fields {
        Fields::Named(_) => {
            let members = fields.iter().map(|field| &field.ident);
            quote!(Self { #(#members: #values),* })
        }
        Fields::Unnamed(_) => quote!(Self(#(#values),*)),
        Fields::Unit => quote!(Self),
    };
    let ident = &input.ident;
    let (impl_generics, type_generics, where_clause) = input.generics.split_for_impl();
    Ok(quote! {
        #[automatically_derived]
        #[allow(deprecated)]
        impl #impl_generics ::drist::Component for #ident #type_generics #where_clause {
            fn constructor() -> ::drist::Functoid<Self> {
                ::drist::__private::component_functoid::<Self, _, _>(
                    |#(#parameters),*| #body,
                    &[#(#names),*],
                )
            }
        }
    })
}

/// What the field receives, from its attributes `#[id("name")]` and `#[default]`.
fn source(field: &Field) -> Result<Source> {
    let mut name: Option<LitStr> = None;
    let mut default: Option<&Attribute> = None;
    for attr in &field.attrs {
        if attr.path().is_ident("id") {
            if name.is_some() {
                return Err(Error::new_spanned(attr, "a field has at most one #[id]"));
            }
            let list = attr.meta.require_list().map_err(|_| {
                Error::new_spanned(
                    attr,
                    "#[id] takes the name of the component: #[id(\"name\")]",
                )
            })?;
            name = Some(list.parse_args()?);
        } else if attr.path().is_ident("default") {
            if default.is_some() {
                return Err(Error::new_spanned(
                    attr,
                    "a field has at most one #[default]",
                ));
            }
            attr.meta.require_path_only()?;
            default = Some(attr);
        }
    }
    match (name, default) {
        (Some(_), Some(attr)) => Err(Error::new_spanned(
            attr,
            "a field is either a named component, #[id(...)], or #[default], not both",
        )),
        (name, None) => Ok(Source::Component(name)),
        (None, Some(_)) => Ok(Source::Default),
    }
}

/// Refuses a field that borrows, unless it is a shared reference that is `'static`: a copy of
/// such a component borrows nothing from the locator.
fn refuse_reference(ty: &Type) -> Result<()> {
    match ty {
        Type::Reference(reference)
            if reference.mutability.is_none()
                && reference
                    .lifetime
                    .as_ref()
                    .is_some_and(|lifetime| lifetime.ident == "static") =>
        {
            Ok(())
        }
        Type::Reference(reference) => Err(Error::new(
            reference.and_token.span,
            "a component cannot borrow another: take `Arc<T>` to share the component of `T`",
        )),
        Type::Group(group) => refuse_reference(&group.elem),
        Type::Paren(paren) => refuse_reference(&paren.elem),
        _ => Ok(()),
    }
}

/// Whether the type is written as a path that ends in `Arc<X>`.
fn is_arc(ty: &Type) -> bool {
    match ty {
        Type::Path(path) if path.qself.is_none() => {
            path.path.segments.last().is_some_and(|segment| {
                segment.ident == "Arc"
                    && matches!(
                        &segment.arguments,
                        PathArguments::AngleBracketed(arguments)
                            if arguments.args.len() == 1
                                && matches!(arguments.args.first(), Some(GenericArgument::Type(_)))
                    )
            })
        }
        Type::Group(group) => is_arc(&group.elem),
        Type::Paren(paren) => is_arc(&paren.elem),
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arc_is_recognised_by_the_last_segment_of_the_path() {
        let shared: [Type; 5] = [
            syn::parse_quote!(Arc<Config>),
            syn::parse_quote!(sync::Arc<dyn Repository>),
            syn::parse_quote!(::std::sync::Arc<str>),
            syn::parse_quote!(std::sync::Arc<Vec<u8>>),
            syn::parse_quote!((Arc<Config>)),
        ];
        for ty in shared {
            assert!(is_arc(&ty), "{}", quote!(#ty));
        }
        let cloned: [Type; 7] = [
            syn::parse_quote!(Config),
            syn::parse_quote!(Arc),
            syn::parse_quote!(Option<Arc<Config>>),
            syn::parse_quote!(Arc<'static>),
            syn::parse_quote!(Arc<Config, Global>),
            syn::parse_quote!(<Wrapper as Trait>::Arc<Config>),
            syn::parse_quote!(ArcSwap<Config>),
        ];
        for ty in cloned {
            assert!(!is_arc(&ty), "{}", quote!(#ty));
        }
    }

    #[test]
    fn each_kind_of_struct_expands() {
        let accepted = [
            quote!(
                struct S {
                    a: Arc<A>,
                    #[id("b")]
                    b: B,
                    #[default]
                    c: u64,
                }
            ),
            quote!(
                struct S(Arc<A>, #[id("b")] B);
            ),
            quote!(
                struct S;
            ),
            quote!(
                struct S<T: Send + Sync + 'static>
                where
                    T: Clone,
                {
                    t: T,
                }
            ),
            quote!(
                struct S {
                    #[default]
                    text: &'static str,
                }
            ),
            quote!(
                struct S {
                    a: &'static Config,
                }
            ),
            quote!(
                struct S(&'static str);
            ),
        ];
        for input in accepted {
            let text = input.to_string();
            assert!(expand(input).is_ok(), "{text}");
        }
    }

    #[test]
    fn every_documented_refusal_is_an_error() {
        let seventeen = (0..=MAX_PARAMETERS).map(|i| format_ident!("f{}", i));
        let too_many = quote!(struct S { #(#seventeen: u8),* });
        let refused = [
            (
                "an enumeration",
                quote!(
                    enum S {
                        A,
                    }
                ),
            ),
            ("a union", quote!(union S { a: u8 })),
            ("too many dependencies", too_many),
            (
                "#[id] with #[default]",
                quote!(
                    struct S {
                        #[id("a")]
                        #[default]
                        a: u8,
                    }
                ),
            ),
            (
                "#[id] without a name",
                quote!(
                    struct S {
                        #[id]
                        a: u8,
                    }
                ),
            ),
            (
                "#[id] with an empty list",
                quote!(
                    struct S {
                        #[id()]
                        a: u8,
                    }
                ),
            ),
            (
                "#[id] with two names",
                quote!(
                    struct S {
                        #[id("a", "b")]
                        a: u8,
                    }
                ),
            ),
            (
                "#[id] with a number",
                quote!(
                    struct S {
                        #[id(1)]
                        a: u8,
                    }
                ),
            ),
            (
                "#[id] with a value",
                quote!(
                    struct S {
                        #[id = "a"]
                        a: u8,
                    }
                ),
            ),
            (
                "#[id] twice",
                quote!(
                    struct S {
                        #[id("a")]
                        #[id("b")]
                        a: u8,
                    }
                ),
            ),
            (
                "#[default] with arguments",
                quote!(
                    struct S {
                        #[default(1)]
                        a: u8,
                    }
                ),
            ),
            (
                "a reference of a lifetime parameter",
                quote!(
                    struct S<'a> {
                        a: &'a Config,
                    }
                ),
            ),
            (
                "a reference without a lifetime in a tuple struct",
                quote!(
                    struct S(&str);
                ),
            ),
            (
                "a mutable reference",
                quote!(
                    struct S(&'static mut u8);
                ),
            ),
        ];
        for (case, input) in refused {
            assert!(expand(input).is_err(), "{case}");
        }
    }

    #[test]
    fn sixteen_dependencies_are_accepted() {
        let sixteen = (0..MAX_PARAMETERS).map(|i| format_ident!("f{}", i));
        assert!(expand(quote!(struct S { #(#sixteen: u8),*, #[default] extra: u8 })).is_ok());
    }
}
