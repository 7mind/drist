//! Requirements of definitions that no other test held: when two definitions are one, names,
//! axes declared wrongly, and the composition of functoids.

use drist::{Axis, BindingKind, DIKey, Functoid, Injector, make, make_subcontext, many, module};

struct Part;
struct Handler;

/// An axis declared by hand without choices: a mistake that `derive(Axis)` refuses.
#[derive(Clone, Copy)]
struct NoChoices;

impl Axis for NoChoices {
    const NAME: &'static str = "no-choices";
    const CHOICES: &'static [&'static str] = &[];
    fn index(self) -> usize {
        0
    }
}

fn open() -> Part {
    Part
}

fn close_quietly(_: &Part) {}

fn close_loudly(_: &Part) {
    println!("closed");
}

fn increment(n: u32) -> u32 {
    n + 1
}

#[test]
fn an_empty_name_is_no_name() {
    assert_eq!(DIKey::named::<String>(""), DIKey::of::<String>());
    assert_eq!(DIKey::named::<String>("").name(), None);
}

#[test]
fn a_strong_and_a_weak_reference_to_one_component_are_two_definitions() {
    let app = module![
        make::<String>().from(|| "x".to_string()),
        many::<String>().add_ref::<String, _>(),
        many::<String>().weak::<String, _>(),
    ];
    let kinds: Vec<BindingKind> = app.bindings().iter().map(|b| b.kind()).collect();
    assert!(kinds.contains(&BindingKind::Element), "{app}");
    assert!(kinds.contains(&BindingKind::WeakElement), "{app}");
}

#[test]
fn subcontexts_with_different_modules_are_two_definitions() {
    let app = module![
        make_subcontext::<Handler>(module![make::<Handler>().from(|| Handler)]),
        make_subcontext::<Handler>(module![make::<Handler>().from(|| Handler)]),
    ];
    assert_eq!(app.bindings().len(), 2, "{app}");
}

#[test]
fn an_axis_without_choices_is_not_listed() {
    let app = module![make::<Part>().tagged(NoChoices).from(open)];
    assert!(app.validate().is_err());
    assert!(app.axes().is_empty(), "{:?}", app.axes());
}

#[test]
fn functoids_mapped_by_different_functions_are_two_definitions() {
    let base = Functoid::of(|| 1u32);
    let app = module![
        make::<u32>().from(base.clone().map(|n| n + 1)),
        make::<u32>().from(base.map(|n| n + 2)),
    ];
    assert_eq!(app.bindings().len(), 2, "{app}");
}

#[test]
fn a_composition_with_a_part_that_has_state_is_itself_only() {
    let app = module![
        make::<u32>().from(Functoid::pure(1u32).map(increment)),
        make::<u32>().from(Functoid::pure(2u32).map(increment)),
    ];
    assert_eq!(app.bindings().len(), 2, "{app}");
}

#[test]
fn resources_with_different_releases_are_two_definitions() {
    let app = module![
        make::<Part>().from_resource(open, close_quietly),
        make::<Part>().from_resource(open, close_loudly),
    ];
    assert_eq!(app.bindings().len(), 2, "{app}");
    // the same acquisition and release, written twice, are one definition
    let twice = module![
        make::<Part>().from_resource(open, close_quietly),
        make::<Part>().from_resource(open, close_quietly),
    ];
    assert_eq!(twice.bindings().len(), 1, "{twice}");
}

#[test]
fn annotating_a_type_with_an_empty_name_is_a_definition_error() {
    let app = module![
        make::<String>()
            .from(|n: &u32| n.to_string())
            .annotate_type::<u32>("")
    ];
    assert!(app.validate().is_err());
    let functoid = Functoid::of(|n: &u32| n.to_string()).annotate_type::<u32>("");
    assert!(!functoid.defects().is_empty());
}

#[test]
fn map2_gives_each_functoid_its_own_arguments_when_a_key_repeats() {
    let sum = Functoid::of(|a: &u32, b: &u32| a + b);
    let length = Functoid::of(|text: &String| text.len() as u32);
    let both = sum.map2(length, |sum, length| (sum, length));
    let app = module![
        make::<u32>().from_value(2u32),
        make::<String>().from_value("abc".to_string()),
    ];
    let result = Injector::new()
        .run(&app, (), both)
        .expect("the run succeeds");
    assert_eq!(result, (4, 3));
}

#[test]
fn two_compositions_of_one_part_with_state_are_two_definitions() {
    let counted = Functoid::pure(1u32);
    let app = module![
        make::<u32>().from(counted.clone().map(increment)),
        make::<u32>().from(counted.map(increment)),
    ];
    assert_eq!(app.bindings().len(), 2, "{app}");
}
