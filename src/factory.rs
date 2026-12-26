//! Assisted injection: components that are functions which make a value on every call.

use std::any::TypeId;
use std::sync::Arc;

use crate::functoid::{Args, Borrowable, Call, Functoid, Identity, Param, ParamInfo};
use crate::key::short_function_name;

/// A function that can stand behind the factory `K`, for [`Make::from_factory`](crate::Make::from_factory).
///
/// `K` is a function type, `dyn Fn(A) -> R + Send + Sync` with one to three arguments. The
/// function takes components first, each as `&T` or `Arc<T>` and up to eight of them, then the
/// arguments of `K` by value, and returns what `K` returns:
///
/// ```
/// # struct Greeter; struct Letter;
/// type LetterWriter = dyn Fn(String) -> Letter + Send + Sync;
///
/// fn write(greeter: &Greeter, recipient: String) -> Letter {
///     # let _ = (greeter, recipient);
///     Letter
/// }
/// ```
///
/// The parameter `P` only tells the implementations apart.
#[diagnostic::on_unimplemented(
    message = "`{Self}` cannot stand behind the factory `{K}`",
    note = "a factory is a `dyn Fn(A, ...) -> R + Send + Sync` of one to three arguments",
    note = "the function takes components first (`&T` or `Arc<T>`, up to eight), then the arguments of the factory by value, and returns what the factory returns; it is `Send + Sync + 'static`"
)]
pub trait FactoryFn<K: ?Sized, P>: Sized {
    #[doc(hidden)]
    fn into_factory(self) -> Functoid<Arc<K>>;
}

/// Tells the identity of a factory from that of the function behind it.
struct FactoryOf;

macro_rules! factory {
    ([$($p:ident $i:tt),*] [$($a:ident $v:ident),+]) => {
        impl<F, R, $($p: Param,)* $($a: 'static),+>
            FactoryFn<dyn Fn($($a),+) -> R + Send + Sync, (fn($($p,)*), fn($($a,)+))> for F
        where
            F: Send + Sync + 'static,
            F: Fn($($p,)* $($a),+) -> R,
            F: for<'x> Fn($($p::Item<'x>,)* $($a),+) -> R,
            R: 'static,
        {
            fn into_factory(self) -> Functoid<Arc<dyn Fn($($a),+) -> R + Send + Sync>> {
                let function = Arc::new(self);
                let identity = match Identity::of_function::<F, _>(&function) {
                    Identity::Stateless(mut types) => {
                        types.push(TypeId::of::<FactoryOf>());
                        Identity::Stateless(types)
                    }
                    instance => instance,
                };
                let call: Call<Arc<dyn Fn($($a),+) -> R + Send + Sync>> = Arc::new(move |args: Args<'_>| {
                    // the factory keeps what it needs for as long as it lives
                    let components = args.to_vec();
                    let function = Arc::clone(&function);
                    Arc::new(move |$($v: $a),+| {
                        #[allow(unused_variables)]
                        let args = Args::new(&components);
                        (function)($($p::extract(args, $i),)* $($v),+)
                    })
                });
                Functoid {
                    params: vec![$(ParamInfo::of::<$p>()),*],
                    name: Arc::from(format!("factory of {}", short_function_name(std::any::type_name::<F>()))),
                    identity,
                    defects: Vec::new(),
                    call,
                }
            }
        }
    };
}

macro_rules! factories {
    ($($p:ident $i:tt),*) => {
        factory!([$($p $i),*] [A0 a0]);
        factory!([$($p $i),*] [A0 a0, A1 a1]);
        factory!([$($p $i),*] [A0 a0, A1 a1, A2 a2]);
    };
}

factories!();
factories!(P0 0);
factories!(P0 0, P1 1);
factories!(P0 0, P1 1, P2 2);
factories!(P0 0, P1 1, P2 2, P3 3);
factories!(P0 0, P1 1, P2 2, P3 3, P4 4);
factories!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5);
factories!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6);
factories!(P0 0, P1 1, P2 2, P3 3, P4 4, P5 5, P6 6, P7 7);

// A function type is borrowed like a marked trait: `&(dyn Fn(A) -> R + Send + Sync)`.
macro_rules! borrowable_function {
    ($($a:ident),*) => {
        impl<'x, R: 'static, $($a: 'static),*> Borrowable for dyn Fn($($a),*) -> R + Send + Sync + 'x {
            type Key = dyn Fn($($a),*) -> R + Send + Sync;
            type At<'a> = dyn Fn($($a),*) -> R + Send + Sync + 'a;
            fn shorten<'a>(component: &'a Self::Key) -> &'a Self::At<'a> {
                component
            }
        }
    };
}

borrowable_function!();
borrowable_function!(A0);
borrowable_function!(A0, A1);
borrowable_function!(A0, A1, A2);
