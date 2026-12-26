//! The macros: `#[drist::interface]`, `#[derive(Axis)]` and `#[derive(Component)]`, used as an
//! application uses them.
#![cfg(feature = "macros")]

use std::sync;
use std::sync::Arc;
use std::sync::atomic::AtomicU64;

use drist::{
    Access, Activation, Axis, Choice, Component, DIKey, Functoid, Interface, make, module,
};

#[drist::interface]
trait Repository: Send + Sync {
    fn describe(&self) -> String;
}

struct InMemory;

impl Repository for InMemory {
    fn describe(&self) -> String {
        "memory".to_string()
    }
}

/// `Send + Sync` come through another supertrait, which the macro cannot see.
trait Threadsafe: Send + Sync {}
impl<T: Send + Sync> Threadsafe for T {}

#[drist::interface(sync)]
trait Clock: Threadsafe {
    fn now(&self) -> u64;
}

struct Fixed;

impl Clock for Fixed {
    fn now(&self) -> u64 {
        7
    }
}

/// Neither `Send` nor `Sync`: only the trait object with both added can be a key.
#[drist::interface]
trait Local {
    fn tag(&self) -> &'static str;
}

impl Local for Fixed {
    fn tag(&self) -> &'static str {
        "local"
    }
}

#[drist::interface]
trait Handler<Req>: Send + Sync {
    fn handle(&self, request: Req) -> String;
}

struct Echo;

impl Handler<u32> for Echo {
    fn handle(&self, request: u32) -> String {
        format!("number {request}")
    }
}

impl Handler<String> for Echo {
    fn handle(&self, request: String) -> String {
        format!("text {request}")
    }
}

/// Bounds, defaults, a where clause, and a parameter name that the generated code also uses.
#[drist::interface]
trait Codec<__T: Clone = String, const N: usize = 1>: Send + Sync
where
    __T: Send,
{
    fn encode(&self, value: __T) -> [u8; N];
}

impl Codec for Echo {
    fn encode(&self, value: String) -> [u8; 1] {
        [value.len() as u8]
    }
}

fn keys(functoid: &Functoid<String>) -> Vec<(DIKey, Access)> {
    functoid
        .params()
        .iter()
        .map(|param| (param.key().clone(), param.access()))
        .collect()
}

#[test]
fn an_interface_upcasts_the_implementation_without_a_copy() {
    let implementation = Arc::new(InMemory);
    let plain = <dyn Repository as Interface<InMemory>>::upcast(Arc::clone(&implementation));
    let sync =
        <dyn Repository + Send + Sync as Interface<InMemory>>::upcast(Arc::clone(&implementation));
    assert_eq!(plain.describe(), "memory");
    assert_eq!(sync.describe(), "memory");
    let address = Arc::as_ptr(&implementation) as *const ();
    assert_eq!(Arc::as_ptr(&plain) as *const (), address);
    assert_eq!(Arc::as_ptr(&sync) as *const (), address);
}

#[test]
fn an_implementation_can_be_bound_to_both_trait_objects() {
    let app = module![
        make::<dyn Repository>().from(|| InMemory),
        make::<dyn Repository + Send + Sync>().from(|| InMemory),
        make::<dyn Clock>().from(|| Fixed),
        make::<dyn Local + Send + Sync>().from(|| Fixed),
    ];
    assert_eq!(
        app.keys(),
        vec![
            DIKey::of::<dyn Repository>(),
            DIKey::of::<dyn Repository + Send + Sync>(),
            DIKey::of::<dyn Clock>(),
            DIKey::of::<dyn Local + Send + Sync>(),
        ]
    );
}

#[test]
fn a_constructor_takes_an_interface_borrowed_or_shared() {
    fn report(
        repository: &dyn Repository,
        shared: Arc<dyn Repository>,
        sync: &(dyn Repository + Send + Sync),
        clock: &dyn Clock,
        local: &(dyn Local + Send + Sync),
    ) -> String {
        format!(
            "{} {} {} {} {}",
            repository.describe(),
            shared.describe(),
            sync.describe(),
            clock.now(),
            local.tag()
        )
    }
    assert_eq!(
        keys(&Functoid::of(report)),
        vec![
            (DIKey::of::<dyn Repository>(), Access::Borrowed),
            (DIKey::of::<dyn Repository>(), Access::Shared),
            (
                DIKey::of::<dyn Repository + Send + Sync>(),
                Access::Borrowed
            ),
            (DIKey::of::<dyn Clock>(), Access::Borrowed),
            (DIKey::of::<dyn Local + Send + Sync>(), Access::Borrowed),
        ]
    );
}

/// `'static` among the supertraits.
#[drist::interface]
trait Lasting: Send + Sync + 'static {
    fn value(&self) -> u32;
}

/// `'static` as a bound of `Self`.
#[drist::interface]
trait Enduring: Send + Sync
where
    Self: 'static,
{
    fn value(&self) -> u32;
}

impl Lasting for Fixed {
    fn value(&self) -> u32 {
        1
    }
}

impl Enduring for Fixed {
    fn value(&self) -> u32 {
        10
    }
}

#[test]
fn an_interface_whose_trait_is_static_is_borrowed_and_shared() {
    let module = module![
        make::<dyn Lasting>().from(|| Fixed),
        make::<dyn Lasting + Send + Sync>().from(|| Fixed),
        make::<dyn Enduring>().from(|| Fixed),
        make::<dyn Enduring + Send + Sync>().from(|| Fixed),
    ];
    let sum = drist::Injector::new()
        .run(
            &module,
            (),
            |lasting: &dyn Lasting,
             shared: Arc<dyn Lasting>,
             sync: &(dyn Lasting + Send + Sync),
             enduring: &dyn Enduring,
             also_shared: Arc<dyn Enduring>,
             also_sync: &(dyn Enduring + Send + Sync)| {
                lasting.value()
                    + shared.value()
                    + sync.value()
                    + enduring.value()
                    + also_shared.value()
                    + also_sync.value()
            },
        )
        .expect("a run");
    assert_eq!(sum, 33);
}

#[test]
fn a_generic_interface_is_one_per_type_argument() {
    let number = <dyn Handler<u32> as Interface<Echo>>::upcast(Arc::new(Echo));
    let text = <dyn Handler<String> + Send + Sync as Interface<Echo>>::upcast(Arc::new(Echo));
    assert_eq!(number.handle(3), "number 3");
    assert_eq!(text.handle("a".to_string()), "text a");

    let functoid = Functoid::of(|handler: &dyn Handler<u32>, codec: &dyn Codec| {
        format!("{} {:?}", handler.handle(1), codec.encode("ab".to_string()))
    });
    assert_eq!(
        keys(&functoid),
        vec![
            (DIKey::of::<dyn Handler<u32>>(), Access::Borrowed),
            (DIKey::of::<dyn Codec<String, 1>>(), Access::Borrowed),
        ]
    );
    let app = module![
        make::<dyn Handler<u32>>().from(|| Echo),
        make::<dyn Handler<String>>().from(|| Echo),
    ];
    assert_eq!(
        app.keys(),
        vec![
            DIKey::of::<dyn Handler<u32>>(),
            DIKey::of::<dyn Handler<String>>()
        ]
    );
}

#[derive(Clone, Copy, Debug, PartialEq, Axis)]
enum OutsideWorld {
    Real,
    #[axis(rename = "mock")]
    Dummy,
}

#[derive(Clone, Copy, Debug, PartialEq, Axis)]
#[axis(name = "repo")]
enum Storage {
    Prod = 7,
    Dummy = 2,
    HTTPServer = 0,
}

#[derive(Clone, Copy, Debug, PartialEq, Axis)]
enum r#Mode {
    r#Live,
}

#[test]
fn an_axis_is_named_in_kebab_case_unless_renamed() {
    assert_eq!(OutsideWorld::NAME, "outside-world");
    assert_eq!(OutsideWorld::CHOICES, ["real", "mock"]);
    assert_eq!(Storage::NAME, "repo");
    assert_eq!(Storage::CHOICES, ["prod", "dummy", "http-server"]);
    assert_eq!(Mode::NAME, "mode");
    assert_eq!(Mode::CHOICES, ["live"]);
}

#[test]
fn the_index_of_a_choice_is_its_position_not_its_discriminant() {
    assert_eq!(Storage::Prod.index(), 0);
    assert_eq!(OutsideWorld::Real.index(), 0);
    assert_eq!(Mode::Live.index(), 0);
    assert_eq!(Storage::Dummy.index(), 1);
    assert_eq!(Storage::HTTPServer.index(), 2);
    assert_eq!(OutsideWorld::Dummy.index(), 1);
    assert_eq!(
        Choice::of(Storage::HTTPServer).to_string(),
        "repo:http-server"
    );
    assert_eq!(
        Activation::of((OutsideWorld::Dummy, Storage::Prod)).to_string(),
        "outside-world:mock, repo:prod"
    );
}

// the fields of the components are filled by their derived constructors, which these tests
// do not run
#[allow(dead_code)]
#[derive(Clone)]
struct Config {
    url: String,
}

struct Database;

#[allow(dead_code)]
#[derive(Component)]
struct Service {
    repository: Arc<dyn Repository>,
    #[id("replica")]
    replica: sync::Arc<Database>,
    config: Config,
    #[default]
    hits: AtomicU64,
    #[id("greeting")]
    greeting: String,
}

#[allow(dead_code)]
#[derive(Component)]
struct Pair(std::sync::Arc<Config>, #[id("name")] String, #[default] u8);

#[derive(Component)]
struct Marker;

#[allow(dead_code)]
#[derive(Component)]
struct Holder<T>
where
    T: Clone + Send + Sync + 'static,
{
    value: T,
    shared: Arc<T>,
}

fn params<T: Component>() -> Vec<(DIKey, Access)> {
    T::constructor()
        .params()
        .iter()
        .map(|param| (param.key().clone(), param.access()))
        .collect()
}

#[test]
fn a_component_depends_on_its_fields_that_are_not_defaulted() {
    assert_eq!(
        params::<Service>(),
        vec![
            (DIKey::of::<dyn Repository>(), Access::Shared),
            (DIKey::named::<Database>("replica"), Access::Shared),
            (DIKey::of::<Config>(), Access::Borrowed),
            (DIKey::named::<String>("greeting"), Access::Borrowed),
        ]
    );
    assert_eq!(
        Service::constructor().dependencies(),
        vec![
            DIKey::of::<dyn Repository>(),
            DIKey::named::<Database>("replica"),
            DIKey::of::<Config>(),
            DIKey::named::<String>("greeting"),
        ]
    );
    assert_eq!(
        params::<Pair>(),
        vec![
            (DIKey::of::<Config>(), Access::Shared),
            (DIKey::named::<String>("name"), Access::Borrowed),
        ]
    );
    assert_eq!(params::<Marker>(), vec![]);
    assert_eq!(
        params::<Holder<u32>>(),
        vec![
            (DIKey::of::<u32>(), Access::Borrowed),
            (DIKey::of::<u32>(), Access::Shared),
        ]
    );
}

#[test]
fn every_call_of_the_constructor_is_the_same_definition() {
    let app = module![
        make::<Service>(),
        make::<Service>(),
        make::<Holder<u32>>(),
        make::<Holder<u32>>(),
        make::<Holder<u64>>(),
    ];
    assert_eq!(
        app.keys(),
        vec![
            DIKey::of::<Service>(),
            DIKey::of::<Holder<u32>>(),
            DIKey::of::<Holder<u64>>(),
        ]
    );
    assert_eq!(app.bindings().len(), 3);
    assert!(app.validate().is_ok());
}

#[test]
fn a_derived_component_can_be_bound_like_any_constructor() {
    let app = module![
        make::<Config>().from_value(Config {
            url: "db".to_string()
        }),
        make::<String>()
            .named("name")
            .from_value("pair".to_string()),
        make::<Pair>(),
    ];
    let pair = app
        .bindings()
        .iter()
        .find(|binding| binding.key() == &DIKey::of::<Pair>())
        .expect("the module binds Pair");
    assert_eq!(
        pair.dependencies(),
        vec![DIKey::of::<Config>(), DIKey::named::<String>("name")]
    );
}

/// What the macros generate compiles among names that an application may define: types that
/// shadow primitive types, and constants with the names of the bindings of generated code.
#[allow(dead_code, non_camel_case_types, non_upper_case_globals)]
mod shadowing {
    struct str;
    struct usize;
    const this: u8 = 0;
    const component: u8 = 1;
    const __p0: u8 = 2;

    #[derive(Clone, Copy, drist::Axis)]
    pub enum Side {
        Left,
        Right,
    }

    #[drist::interface]
    pub trait Store: Send + Sync {}

    #[derive(drist::Component)]
    pub struct Holder(pub u8);
}

#[test]
fn the_macros_compile_among_names_that_shadow_theirs() {
    assert_eq!(shadowing::Side::CHOICES, ["left", "right"]);
    assert_eq!(shadowing::Side::Right.index(), 1);
    let holder = drist::Injector::new()
        .run(
            &module![make::<u8>().from_value(3u8), make::<shadowing::Holder>()],
            (),
            |holder: &shadowing::Holder| holder.0,
        )
        .expect("a run");
    assert_eq!(holder, 3);
}

#[derive(Component)]
struct Greeting(&'static str);

#[test]
fn a_field_of_a_static_reference_receives_a_copy_of_that_component() {
    let greeting = drist::Injector::new()
        .run(
            &module![
                make::<&'static str>().from_value("hello"),
                make::<Greeting>()
            ],
            (),
            |greeting: &Greeting| greeting.0,
        )
        .expect("a run");
    assert_eq!(greeting, "hello");
}
