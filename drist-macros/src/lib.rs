//! The macros of drist. Use them through the crate `drist`, which re-exports them.

use proc_macro::TokenStream;

mod axis;
mod component;
mod interface;
mod names;

/// Marks a trait as an interface: a trait whose trait object serves as a key.
///
/// Any implementation of the trait can then be bound to the key `dyn Trait` and to the key
/// `dyn Trait + Send + Sync`, and a constructor can take `&dyn Trait` as a parameter. The
/// trait is emitted unchanged.
///
/// Borrowing `&dyn Trait` needs the trait object to be `Send + Sync`: the macro sees that when
/// the trait names both as supertraits. When they come through another supertrait, write
/// `#[drist::interface(sync)]`.
///
/// A trait with a lifetime parameter or an associated type is refused: its trait object cannot
/// be named here, and a constructor can return `Arc<dyn Trait<...>>` instead.
#[proc_macro_attribute]
pub fn interface(arguments: TokenStream, item: TokenStream) -> TokenStream {
    let item = proc_macro2::TokenStream::from(item);
    match interface::expand(arguments.into(), item.clone()) {
        Ok(expanded) => expanded.into(),
        Err(error) => {
            // the item stays, so that a refusal does not bring errors about a missing trait
            let mut out = error.to_compile_error();
            out.extend(item);
            out.into()
        }
    }
}

/// Makes an enumeration of unit variants an axis.
///
/// The enumeration has no generic parameters and no `where` clause: its choices are one closed
/// list, and the derive refuses both.
///
/// The name of the axis is the name of the enumeration in kebab case (`OutsideWorld` is
/// `outside-world`), or the one given by `#[axis(name = "...")]` on the enumeration. The
/// choices are the variants in the order of their declaration, named the same way, or by
/// `#[axis(rename = "...")]` on a variant. The enumeration must also be `Clone + Copy`.
#[proc_macro_derive(Axis, attributes(axis))]
pub fn derive_axis(item: TokenStream) -> TokenStream {
    axis::expand(item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}

/// Makes a struct a component that is built from its fields.
///
/// A field of type `Arc<T>` receives the component of `T`; a field of any other type `T`
/// receives a clone of the component of `T`, so a field of type `&'static T` receives a copy of
/// the component of type `&'static T`. A field that borrows with any other lifetime is
/// refused. `#[id("name")]` asks for the component of that name, and `#[default]` fills a field
/// with `Default::default()` instead of a component. A struct has at most 16 such dependencies.
///
/// The derive sees how the type of a field is written, not what it resolves to: a path whose
/// last segment is `Arc` with one type argument is taken for `Arc<T>`, and an alias of `Arc`
/// under another name for an ordinary type, whose field receives a clone of the component of
/// type `Arc<T>`.
#[proc_macro_derive(Component, attributes(id, default))]
pub fn derive_component(item: TokenStream) -> TokenStream {
    component::expand(item.into())
        .unwrap_or_else(syn::Error::into_compile_error)
        .into()
}
