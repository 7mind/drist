//! The macros of drist. Use them through the crate `drist`, which re-exports them.

use proc_macro::TokenStream;

/// Marks a trait as an interface: a trait whose trait object serves as a key.
#[proc_macro_attribute]
pub fn interface(_arguments: TokenStream, item: TokenStream) -> TokenStream {
    item
}

/// Makes an enumeration an axis.
#[proc_macro_derive(Axis, attributes(axis))]
pub fn derive_axis(_item: TokenStream) -> TokenStream {
    TokenStream::new()
}

/// Makes a struct a component that is built from its fields.
#[proc_macro_derive(Component, attributes(id, default))]
pub fn derive_component(_item: TokenStream) -> TokenStream {
    TokenStream::new()
}
