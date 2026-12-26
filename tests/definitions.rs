//! The definition layer: what a module holds after it was written.

#[macro_use]
mod support;

use std::sync::Arc;

use drist::{
    Access, AsyncLifecycle, Binding, BindingKind, DIKey, Functoid, IntoBindings, Lifecycle, Module,
    Set, Subcontext, make, make_subcontext, many, modify, module,
};
use support::*;

fn only(module: &Module) -> &Binding {
    assert_eq!(module.bindings().len(), 1, "{module}");
    &module.bindings()[0]
}

async fn connect_later(config: Arc<Config>) -> Result<Postgres, std::io::Error> {
    Ok(Postgres {
        dsn: config.dsn.clone(),
    })
}

fn fallible(config: &Config) -> Result<Postgres, std::io::Error> {
    Ok(Postgres::connect(config))
}

fn boxed() -> Box<dyn Repository> {
    Box::new(InMemory)
}

fn shared() -> Arc<dyn Repository> {
    Arc::new(InMemory)
}

fn borrowing(repository: &dyn Repository, config: &Config) -> String {
    format!("{} {}", repository.describe(), config.dsn)
}

#[test]
fn a_constructor_may_have_any_of_the_documented_shapes() {
    let repository = DIKey::of::<dyn Repository>();
    let config = DIKey::of::<Config>();
    // (definition, dependencies, asynchronous)
    let cases: Vec<(Module, Vec<DIKey>, bool)> = vec![
        (
            module![make::<dyn Repository>().from(Postgres::connect)],
            vec![config.clone()],
            false,
        ),
        (
            module![make::<dyn Repository>().from(fallible)],
            vec![config.clone()],
            false,
        ),
        (
            module![make::<dyn Repository>().from(connect_later)],
            vec![config.clone()],
            true,
        ),
        (
            module![make::<dyn Repository>().from(|| InMemory)],
            vec![],
            false,
        ),
        (
            module![make::<dyn Repository>().from(|| Arc::new(InMemory))],
            vec![],
            false,
        ),
        (
            module![make::<dyn Repository>().from(|| Box::new(InMemory))],
            vec![],
            false,
        ),
        (module![make::<dyn Repository>().from(boxed)], vec![], false),
        (
            module![make::<dyn Repository>().from(shared)],
            vec![],
            false,
        ),
        (
            module![make::<dyn Repository>().from(|| Lifecycle::new(InMemory, || ()))],
            vec![],
            false,
        ),
        (
            module![make::<dyn Repository>().from(|| AsyncLifecycle::new(InMemory, || async {}))],
            vec![],
            true,
        ),
        (
            module![
                make::<dyn Repository>().from(|config: Arc<Config>| async move {
                    Postgres {
                        dsn: config.dsn.clone(),
                    }
                })
            ],
            vec![config.clone()],
            true,
        ),
        (
            module![make::<dyn Repository>().from_value(InMemory)],
            vec![],
            false,
        ),
        (
            module![make::<dyn Repository>().from_value(shared())],
            vec![],
            false,
        ),
        (
            module![make::<dyn Repository>().using::<Postgres, _>()],
            vec![DIKey::of::<Postgres>()],
            false,
        ),
    ];
    for (module, dependencies, asynchronous) in cases {
        let binding = only(&module);
        assert_eq!(binding.key(), &repository, "{binding}");
        assert_eq!(binding.kind(), BindingKind::Make, "{binding}");
        assert_eq!(binding.dependencies(), dependencies, "{binding}");
        assert_eq!(binding.is_async(), asynchronous, "{binding}");
        assert!(binding.defects().is_empty(), "{binding}");
    }
}

#[test]
fn parameters_say_how_they_receive_their_component() {
    let module = module![
        make::<String>().from(borrowing),
        make::<Service>().from(Service::new)
    ];
    let borrowed = &module.bindings()[0];
    assert_eq!(
        borrowed.dependencies(),
        vec![DIKey::of::<dyn Repository>(), DIKey::of::<Config>()]
    );
    assert!(
        borrowed
            .params()
            .iter()
            .all(|p| p.access() == Access::Borrowed)
    );
    let kept = &module.bindings()[1];
    assert_eq!(kept.dependencies(), vec![DIKey::of::<dyn Repository>()]);
    assert_eq!(kept.params()[0].access(), Access::Shared);
}

#[test]
fn unsized_keys_are_keys_like_any_other() {
    let module = module![
        make::<str>().named("dsn").from(|| "postgres://localhost"),
        make::<str>()
            .named("copy")
            .from(|dsn: &str| dsn.to_string())
            .annotate_arg(0, "dsn"),
        make::<[u8]>().from(|| vec![1u8, 2, 3]),
    ];
    assert_eq!(module.bindings()[0].key(), &DIKey::named::<str>("dsn"));
    assert_eq!(
        module.bindings()[1].dependencies(),
        vec![DIKey::named::<str>("dsn")]
    );
    assert_eq!(module.bindings()[2].key(), &DIKey::of::<[u8]>());
    assert_eq!(module.validate(), Ok(()));
}

#[test]
fn a_binding_remembers_where_it_was_written() {
    let line = line!() + 1;
    let module = module![make::<Config>().from(|| Config { dsn: String::new() })];
    let origin = only(&module).origin();
    assert_eq!(origin.line(), line);
    assert!(
        origin.file().ends_with("definitions.rs"),
        "{}",
        origin.file()
    );
    // an element and an alias have the position of the call that added them
    let first = line!() + 2;
    let set = module![
        many::<dyn Repository>()
            .add(|| InMemory)
            .add(Postgres::connect)
    ];
    let lines: Vec<u32> = set.bindings().iter().map(|b| b.origin().line()).collect();
    assert_eq!(lines, vec![first, first + 1, first + 2]);
}

fn stateless() -> Module {
    module![
        make::<dyn Repository>()
            .tagged(Repo::Prod)
            .from(Postgres::connect),
        make::<dyn Repository>()
            .tagged(Repo::Dummy)
            .from(|| InMemory),
        make::<Service>().from(Service::new),
        many::<String>().add(|config: &Config| config.dsn.clone()),
        modify::<Config>().by(|config: &Config| Config {
            dsn: config.dsn.to_uppercase()
        }),
        make_subcontext::<Service>(module![make::<Service>().from(Service::new)]).local::<Config>(),
    ]
}

fn with_state(dsn: &str) -> Module {
    let dsn = dsn.to_string();
    module![make::<Config>().from(move || Config { dsn: dsn.clone() })]
}

#[test]
fn a_definition_without_state_is_the_same_wherever_it_is_built() {
    let once = stateless();
    let twice = module![stateless(), stateless()];
    assert_eq!(twice.bindings().len(), once.bindings().len());
    assert_eq!(once, twice);
    // the same function bound at another place is the same binding too
    let elsewhere = module![make::<Service>().from(Service::new), stateless()];
    assert_eq!(elsewhere.bindings().len(), once.bindings().len());
}

#[test]
fn a_definition_with_state_is_itself_only() {
    // two closures of one type, each with its own captured value
    let both = module![with_state("a"), with_state("b")];
    assert_eq!(both.bindings().len(), 2);
    // the same definition included twice is there once
    let one = with_state("a");
    assert_eq!(module![one.clone(), one.clone()].bindings().len(), 1);
    // a value is the same value only as the same allocation
    let config = Arc::new(Config {
        dsn: "x".to_string(),
    });
    let same = module![
        make::<Config>().from_value(config.clone()),
        make::<Config>().from_value(config)
    ];
    assert_eq!(same.bindings().len(), 1);
    let different = module![
        make::<Config>().from_value(Config {
            dsn: "x".to_string()
        }),
        make::<Config>().from_value(Config {
            dsn: "x".to_string()
        }),
    ];
    assert_eq!(different.bindings().len(), 2);
}

#[test]
fn what_tells_two_definitions_apart() {
    let base = || make::<dyn Repository>().from(|| InMemory);
    let same = |a: Module, b: Module| module![a.clone(), b].bindings().len() == a.bindings().len();
    assert!(same(module![base()], module![base()]));
    // another closure, although it does the same
    assert!(!same(
        module![base()],
        module![make::<dyn Repository>().from(|| InMemory)]
    ));
    assert!(!same(module![base()], module![base().named("other")]));
    assert!(!same(module![base()], module![base().tagged(Repo::Prod)]));
    assert!(!same(
        module![base().tagged(Repo::Prod)],
        module![base().tagged(Repo::Dummy)]
    ));
    // the order of the tags is not part of a definition
    assert!(same(
        module![base().tagged((Repo::Prod, Mode::Live))],
        module![base().tagged((Mode::Live, Repo::Prod))]
    ));
    assert!(!same(module![base()], module![base().annotated("role")]));
    assert!(same(
        module![base().annotated("role")],
        module![base().annotated("role")]
    ));
    assert!(!same(
        module![base().annotated("role")],
        module![base().annotated("other")]
    ));
    assert!(!same(
        module![base()],
        module![base().add_dependency::<Config>()]
    ));
    let named = || make::<Service>().from(Service::new);
    assert!(!same(
        module![named()],
        module![named().annotate_arg(0, "replica")]
    ));
    assert!(same(
        module![named().annotate_arg(0, "replica")],
        module![named().annotate_type::<dyn Repository>("replica")]
    ));
    // an element of a set is told apart like a single component
    let element = || many::<dyn Repository>().add(Postgres::connect);
    assert!(same(module![element()], module![element()]));
    assert!(!same(
        module![element()],
        module![element().tagged(Repo::Prod)]
    ));
}

fn one() -> Arc<u8> {
    Arc::new(1)
}
fn twice(x: Arc<u8>) -> Arc<u8> {
    Arc::new(*x * 2)
}
fn triple(x: Arc<u8>) -> u8 {
    *x * 3
}
fn sum(x: Arc<u8>, y: u8) -> u8 {
    *x + y
}

#[test]
fn compositions_of_the_same_functions_are_the_same_only_if_composed_alike() {
    let left = || Functoid::of(one).map(twice).map2(Functoid::of(triple), sum);
    let right = || Functoid::of(one).map2(Functoid::of(twice).map(triple), sum);
    let same = module![many::<u8>().add(left()), many::<u8>().add(left())];
    assert_eq!(same.bindings().len(), 2, "{same}");
    let different = module![
        make::<u8>().from_value(5u8),
        many::<u8>().add(left()).add(right())
    ];
    assert_eq!(different.bindings().len(), 4, "{different}");
    let elements = drist::Injector::new()
        .run(&different, (), |set: &Set<u8>| {
            set.iter().map(|x| **x).collect::<Vec<u8>>()
        })
        .expect("a run");
    assert_eq!(elements, [17, 31]);
}

/// More repetitions than a constructor could be wrapped in, one closure per repetition,
/// without exhausting the stack when it is called or dropped.
const REPEATED: usize = 20_000;

#[test]
fn a_dependency_that_is_declared_again_is_one_dependency() {
    let mut bound = make::<Service>()
        .from(Service::new)
        .add_dependency::<dyn Repository>();
    for _ in 0..REPEATED {
        bound = bound.add_dependency::<Config>();
    }
    let module = module![
        bound,
        make::<Config>().from(|| Config {
            dsn: "db".to_string()
        }),
        make::<dyn Repository>().from(|| InMemory),
    ];
    let service = module
        .bindings()
        .iter()
        .find(|b| b.key() == &DIKey::of::<Service>())
        .expect("the binding of Service");
    // what the constructor takes, then each added dependency once: the repository, which the
    // constructor takes as well, and the configuration
    let accesses: Vec<Access> = service.params().iter().map(|p| p.access()).collect();
    assert_eq!(
        accesses,
        [Access::Shared, Access::OrderOnly, Access::OrderOnly]
    );
    assert_eq!(
        service.dependencies(),
        [DIKey::of::<dyn Repository>(), DIKey::of::<Config>()]
    );
    let described = drist::Injector::new()
        .run(&module, (), |service: &Service| {
            service.repository.describe()
        })
        .expect("a run");
    assert_eq!(described, "memory");

    let mut functoid = Functoid::of(|config: &Config| config.dsn.len());
    for _ in 0..REPEATED {
        functoid = functoid.add_dependency::<Config>();
    }
    assert_eq!(functoid.params().len(), 2);
    assert_eq!(functoid.dependencies(), [DIKey::of::<Config>()]);
}

#[test]
fn a_dependency_added_to_a_named_modification_is_kept_beside_the_component_it_modifies() {
    // the function takes the component under the name of the binding; the added dependency is
    // the unnamed component of the same type, which nothing binds
    let module = module![
        make::<u8>().named("x").from_value(1u8),
        modify::<u8>()
            .named("x")
            .by(|value: &u8| *value + 1)
            .add_dependency::<u8>(),
    ];
    let planned = drist::Injector::new().plan(&module, (), drist::Roots::named::<u8>("x"));
    let Err(drist::Error::Planning(error)) = planned else {
        panic!("the dependency on the unnamed u8 was lost");
    };
    assert_eq!(error.issues.len(), 1);
    assert_eq!(error.issues[0].key, DIKey::of::<u8>());
}

/// Deeper than a comparison, a copy or a destruction of an identity could recurse.
const DEEP: usize = 5_000;

#[test]
fn a_deep_composition_is_copied_and_compared_without_exhausting_the_stack() {
    let deep = || {
        let mut functoid = Functoid::of(|| 1u32);
        for _ in 0..DEEP {
            functoid = functoid.map(std::convert::identity::<u32>);
        }
        functoid
    };
    let (first, second) = (deep(), deep());
    let copy = first.clone();
    // the same composition of the same functions is one definition
    let module = module![make::<u32>().from(first), make::<u32>().from(second)];
    assert_eq!(module.bindings().len(), 1);
    // The chain of closures itself is destroyed link by link, which is not what is tested:
    // it is left alone.
    std::mem::forget((copy, module));
}

#[test]
fn composition_does_not_change_its_operands() {
    let a = stateless();
    let before = a.bindings().len();
    let extended = a
        .clone()
        .with(make::<Config>().from_value(Config { dsn: String::new() }));
    assert_eq!(a.bindings().len(), before);
    assert_eq!(extended.bindings().len(), before + 1);
    let overridden = a.overridden_by(module![
        make::<Service>().from_value(Service::new(Arc::new(InMemory)))
    ]);
    assert_eq!(a.bindings().len(), before);
    assert_eq!(overridden.bindings().len(), before);
}

#[test]
fn an_override_replaces_by_key_and_adds_elements_and_modifications() {
    let base = module![
        make::<dyn Repository>()
            .tagged(Repo::Prod)
            .from(Postgres::connect),
        make::<dyn Repository>()
            .tagged(Repo::Dummy)
            .from(|| InMemory),
        make::<dyn Repository>().named("replica").from(|| InMemory),
        many::<String>().add_value("a".to_string()),
        modify::<Config>().by(|config: &Config| Config {
            dsn: config.dsn.clone()
        }),
    ];
    let over = module![
        make::<dyn Repository>().from(|| InMemory),
        many::<String>().add_value("b".to_string()),
        modify::<Config>().by(|config: &Config| Config {
            dsn: config.dsn.to_uppercase()
        }),
    ];
    let result = base.overridden_by(&over);
    let of = |key: DIKey, kind: BindingKind| {
        result
            .bindings()
            .iter()
            .filter(|b| b.key() == &key && b.kind() == kind)
            .count()
    };
    // both tagged variants are gone; the named key is another key and stays
    assert_eq!(of(DIKey::of::<dyn Repository>(), BindingKind::Make), 1);
    assert!(
        result
            .bindings()
            .iter()
            .all(|b| b.key() != &DIKey::of::<dyn Repository>() || b.tags().is_empty())
    );
    assert_eq!(
        of(DIKey::named::<dyn Repository>("replica"), BindingKind::Make),
        1
    );
    assert_eq!(of(DIKey::of::<Set<String>>(), BindingKind::Set), 1);
    assert_eq!(of(DIKey::of::<Set<String>>(), BindingKind::Element), 2);
    assert_eq!(of(DIKey::of::<Config>(), BindingKind::Modify), 2);
    // overriding again with the same module changes nothing
    assert_eq!(result.overridden_by(&over), result);
    // an override by nothing changes nothing
    assert_eq!(base.overridden_by(Module::new()), base);
}

#[test]
fn an_override_of_a_set_by_a_single_binding_is_a_definition_error() {
    let single = module![make::<Set<String>>().from(Set::<String>::default)];
    for set in [
        module![many::<String>()],
        module![many::<String>().add_value("a".to_string())],
    ] {
        let errors = set
            .overridden_by(&single)
            .validate()
            .expect_err("a set and a single component of one key");
        assert_eq!(errors.0.len(), 1, "{errors}");
        assert_eq!(errors.0[0].key, Some(DIKey::of::<Set<String>>()));
    }
}

#[test]
fn a_faulty_definition_is_reported_and_never_dropped() {
    let faulty = module![make::<Service>().from(Service::new).annotate_arg(3, "nope")];
    let errors = faulty.validate().expect_err("the position does not exist");
    assert_eq!(errors.0.len(), 1);
    assert_eq!(errors.0[0].key, Some(DIKey::of::<Service>()));
    assert_eq!(errors.0[0].origin, Some(only(&faulty).origin()));
    let overridden = faulty.overridden_by(module![
        make::<Service>().from_value(Service::new(Arc::new(InMemory)))
    ]);
    assert!(overridden.validate().is_err());
}

#[test]
fn mistakes_that_the_compiler_cannot_see_are_definition_errors() {
    let service = || make::<Service>().from(Service::new);
    let count = |module: Module| {
        module
            .validate()
            .map_or_else(|errors| errors.0.len(), |()| 0)
    };
    assert_eq!(count(module![service()]), 0);
    // a parameter position and a parameter type that the constructor does not have
    assert_eq!(count(module![service().annotate_arg(1, "x")]), 1);
    assert_eq!(count(module![service().annotate_type::<Config>("x")]), 1);
    // an added dependency is named where it is added
    assert_eq!(
        count(module![
            service().add_dependency::<Config>().annotate_arg(1, "x")
        ]),
        1
    );
    assert_eq!(
        count(module![service().add_dependency_named::<Config>("x")]),
        0
    );
    // a type that two parameters have
    let pair = || make::<String>().from(|a: &Config, b: &Config| format!("{}{}", a.dsn, b.dsn));
    assert_eq!(count(module![pair().annotate_type::<Config>("x")]), 1);
    assert_eq!(
        count(module![
            pair().annotate_arg(0, "x").annotate_type::<Config>("y")
        ]),
        0
    );
    // two choices of one axis can never hold together
    assert_eq!(
        count(module![service().tagged(Repo::Prod).tagged(Repo::Dummy)]),
        1
    );
    assert_eq!(
        count(module![service().tagged(Repo::Prod).tagged(Repo::Prod)]),
        0
    );
    // an alias of itself
    assert_eq!(count(module![service().aliased::<Service, _>()]), 1);
    assert_eq!(
        count(module![service().aliased_named::<Service, _>("other")]),
        0
    );
    // a condition before the first element
    assert_eq!(count(module![many::<String>().tagged(Repo::Prod)]), 1);
    // a key that is a set and a single component, and a modification of a set
    let set = || many::<String>().add_value("a".to_string());
    assert_eq!(
        count(module![
            set(),
            make::<Set<String>>().from(Set::<String>::default)
        ]),
        1
    );
    assert_eq!(
        count(module![
            set(),
            modify::<Set<String>>().by(|set: &Set<String>| set.clone())
        ]),
        1
    );
    // the mistakes of the module of a subcontext are mistakes of the module that binds it
    let inner = module![service().annotate_arg(9, "x")];
    assert_eq!(count(module![make_subcontext::<Service>(inner)]), 1);
    // a functoid that does not receive what it modifies
    let unrelated =
        Functoid::of(|config: &Config| Service::new(Arc::new(Postgres::connect(config))));
    assert_eq!(count(module![modify::<Service>().by(unrelated)]), 1);
}

#[test]
fn a_modification_receives_the_named_component_it_modifies() {
    let module = module![modify::<Config>().named("test").by(
        |config: &Config, repository: &dyn Repository| Config {
            dsn: format!("{}{}", config.dsn, repository.describe())
        }
    )];
    let binding = only(&module);
    assert_eq!(binding.kind(), BindingKind::Modify);
    assert_eq!(binding.key(), &DIKey::named::<Config>("test"));
    assert_eq!(
        binding.dependencies(),
        vec![
            DIKey::named::<Config>("test"),
            DIKey::of::<dyn Repository>()
        ]
    );
}

#[test]
fn an_element_without_the_declaration_of_its_set_makes_the_set() {
    let element = |set: drist::Many<i32>| {
        set.into_bindings()
            .pop()
            .expect("the definition of the element")
    };
    let alone = module![element(many::<i32>().add_value(1))];
    let tagged = module![element(many::<i32>().add_value(2).tagged(Repo::Prod))];
    let injector = drist::Injector::new();
    for (module, activation, expected) in [
        (&alone, drist::Activation::empty(), vec![1]),
        (&tagged, drist::Activation::of(Repo::Prod), vec![2]),
        (&tagged, drist::Activation::of(Repo::Dummy), vec![]),
    ] {
        let report = injector.verify(module, drist::Roots::of::<Set<i32>>());
        assert!(report.ok(), "{report}");
        let elements = injector
            .run(module, activation, |set: &Set<i32>| {
                set.iter().map(|x| **x).collect::<Vec<i32>>()
            })
            .expect("a run");
        assert_eq!(elements, expected);
    }
}

#[test]
fn a_set_is_a_declaration_and_its_elements() {
    let module = module![
        many::<dyn Repository>()
            .add(Postgres::connect)
            .tagged(Repo::Prod)
            .add_value(InMemory)
            .add_ref::<Postgres, _>()
            .weak_named::<InMemory, _>("spare")
            .named("all")
    ];
    let key = DIKey::named::<Set<dyn Repository>>("all");
    let kinds: Vec<BindingKind> = module.bindings().iter().map(Binding::kind).collect();
    assert_eq!(
        kinds,
        vec![
            BindingKind::Set,
            BindingKind::Element,
            BindingKind::Element,
            BindingKind::Element,
            BindingKind::WeakElement
        ]
    );
    assert!(module.bindings().iter().all(|b| b.key() == &key));
    // the condition belongs to the element it follows
    let tagged: Vec<usize> = module.bindings().iter().map(|b| b.tags().len()).collect();
    assert_eq!(tagged, vec![0, 1, 0, 0, 0]);
    assert_eq!(
        module.bindings()[3].dependencies(),
        vec![DIKey::of::<Postgres>()]
    );
    assert_eq!(
        module.bindings()[4].dependencies(),
        vec![DIKey::named::<InMemory>("spare")]
    );
    assert_eq!(module.validate(), Ok(()));
    // every declaration of a set is the same declaration
    let again = module![module.clone(), many::<dyn Repository>().named("all")];
    assert_eq!(again.bindings().len(), module.bindings().len());
}

#[test]
fn an_alias_is_a_second_key_for_the_same_binding() {
    let module = module![
        make::<Postgres>()
            .tagged(Repo::Prod)
            .from(Postgres::connect)
            .aliased::<dyn Repository, _>()
    ];
    assert_eq!(module.bindings().len(), 2);
    let alias = &module.bindings()[1];
    assert_eq!(alias.key(), &DIKey::of::<dyn Repository>());
    assert_eq!(alias.dependencies(), vec![DIKey::of::<Postgres>()]);
    assert_eq!(alias.tags(), module.bindings()[0].tags());
    // the alias follows a name that is given afterwards
    let named = module![
        make::<Postgres>()
            .from(Postgres::connect)
            .aliased::<dyn Repository, _>()
            .named("main")
    ];
    assert_eq!(
        named.bindings()[1].dependencies(),
        vec![DIKey::named::<Postgres>("main")]
    );
}

#[test]
fn a_subcontext_carries_its_module_and_its_local_dependencies() {
    let inner = module![make::<Service>().from(Service::new)];
    let module = module![
        make_subcontext::<Service>(&inner)
            .local::<Config>()
            .local_named::<String>("user")
            .tagged(Mode::Live)
    ];
    let binding = only(&module);
    assert_eq!(binding.key(), &DIKey::of::<Subcontext<Service>>());
    let (submodule, locals) = binding.subcontext().expect("the binding of a subcontext");
    assert_eq!(submodule, &inner);
    assert_eq!(
        locals,
        [DIKey::of::<Config>(), DIKey::named::<String>("user")]
    );
    // the axes of a module include those of the modules of its subcontexts
    let tagged_inside = module![make_subcontext::<Service>(module![
        make::<Service>().tagged(Repo::Prod).from(Service::new)
    ])];
    let axes: Vec<&str> = tagged_inside.axes().iter().map(|a| a.name()).collect();
    assert_eq!(axes, vec!["repo"]);
}

#[test]
fn a_local_dependency_declared_twice_is_declared_once() {
    let twice = || {
        make_subcontext::<Service>(module![])
            .local::<Config>()
            .local::<Config>()
            .local_named::<String>("user")
            .local_named::<String>("user")
    };
    let module = module![twice()];
    let (_, locals) = only(&module)
        .subcontext()
        .expect("the binding of a subcontext");
    assert_eq!(
        locals,
        [DIKey::of::<Config>(), DIKey::named::<String>("user")]
    );
    let once = module![
        make_subcontext::<Service>(module![])
            .local::<Config>()
            .local_named::<String>("user")
    ];
    assert_eq!(module![&module, &once].bindings().len(), 1);
    assert_eq!(module![&once, &module].bindings().len(), 1);
    // the same number of declarations, but other keys
    let other = module![
        make_subcontext::<Service>(module![])
            .local::<Config>()
            .local::<Postgres>()
    ];
    assert_eq!(module![&module, &other].bindings().len(), 2);
    assert_eq!(module![&other, &module].bindings().len(), 2);
}

#[test]
fn the_axes_of_a_module_are_those_of_its_tags_in_order() {
    let module = module![
        make::<Service>().tagged(Mode::Test).from(Service::new),
        make::<dyn Repository>()
            .tagged((Repo::Prod, Mode::Live))
            .from(|| InMemory),
    ];
    let axes: Vec<&str> = module.axes().iter().map(|a| a.name()).collect();
    assert_eq!(axes, vec!["mode", "repo"]);
    assert_eq!(
        module.keys(),
        vec![DIKey::of::<Service>(), DIKey::of::<dyn Repository>()]
    );
}

#[test]
fn functoids_compose_and_declare_what_their_parts_need() {
    let length = Functoid::of(|config: &Config| config.dsn.len());
    let title = Functoid::<Arc<String>>::identity().annotate_arg(0, "title");
    let summary = length
        .map2(title, |n, title| format!("{n} {title}"))
        .add_dependency::<Service>();
    assert_eq!(
        summary.dependencies(),
        vec![
            DIKey::of::<Config>(),
            DIKey::named::<String>("title"),
            DIKey::of::<Service>()
        ]
    );
    let accesses: Vec<Access> = summary.params().iter().map(|p| p.access()).collect();
    assert_eq!(
        accesses,
        vec![Access::Borrowed, Access::Shared, Access::OrderOnly]
    );
    // a repeated key is one dependency
    let twice = Functoid::of(|a: &Config, b: Arc<Config>| a.dsn.len() + b.dsn.len());
    assert_eq!(twice.dependencies(), vec![DIKey::of::<Config>()]);
    assert_eq!(twice.params().len(), 2);
    assert!(
        Functoid::pure(3u8)
            .zip(Functoid::pure("x"))
            .dependencies()
            .is_empty()
    );
}
