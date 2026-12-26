# Architecture

## Phases

```text
Module + Activation + Roots
            |
            v
         Planner            compile -> solver::Compiled::solve -> Plan      src/planner.rs
            |
            v
           Plan             immutable, inspectable, reusable                src/plan.rs
            |
            v
        Execution           one engine: produce, produce_async              src/produce.rs
            |
            v
   Locator + releases       close, close_async, drop release in reverse     src/locator.rs
```

Verification is a second consumer of the same description:

```text
Module + Roots + Verify options -> compile -> solver::Compiled::verify -> Report    src/verify.rs
```

What holds, and where it is checked:

| Property | Enforced by | Checked by |
| --- | --- | --- |
| A module describes a family of graphs and is immutable | every DSL step returns a new definition; `module!`, `Module::with` and `overridden_by` return new modules and copy shared data before they change it | `composition_does_not_mutate_its_operands`, `definitions_are_values` (`tests/gore_module.rs`), `composition_does_not_change_its_operands` (`tests/definitions.rs`) |
| A definition without state is one binding wherever it is built | its identity is the type of its function; a module keeps equal bindings once | `a_definition_without_state_is_the_same_wherever_it_is_built`, `a_definition_with_state_is_itself_only`, `what_tells_two_definitions_apart` |
| Planning and verification run no constructor | they read only the parameters of a binding, never its function | `corpus_through_the_public_api`, `verify_against_planning`, `the_planner_answers_as_distage_does`, `verification_agrees_with_planning_under_every_activation` count the calls |
| Only what the roots need is planned and made | the solver walks from the roots | `plan_selects_by_activation_and_prunes`, `only_what_the_roots_need_is_planned_and_made`, `produce` |
| Dependencies are known before anything runs | a functoid cannot ask for a component while it runs, and there is no `flat_map` | by construction: no parameter gives access to the locator |
| Conditions are data | tags are choices of axes, not predicates | `Binding::tags` |
| A plan can be executed many times, each time with its own components | every execution builds a new locator | `produce`, `concurrent_use` |
| A synchronous call refuses an asynchronous plan before anything runs | `Plan::is_async` is known from the types of the constructors and releases | `the_synchronous_calls_refuse_what_is_asynchronous`, `a_plan_with_asynchronous_steps_is_refused_by_the_synchronous_calls_before_anything_runs` |
| What was acquired is released, in reverse order, also after a failure or a panic | a release is recorded as soon as its constructor returns; a panic continues only after the releases ran | `failure_at_every_operation`, `a_failure_at_every_operation_releases_what_was_acquired`, `a_failure_at_every_asynchronous_operation_releases_what_was_acquired`, `a_constructor_that_panics_releases_what_was_acquired_before_the_panic_continues` |

## Modules

```text
drist                          the crate: everything a user imports
  src/key.rs                   DIKey: a type and an optional name
  src/axis.rs                  Axis, AxisInfo, Choice, Activation, parse_choices; the axes of a module
  src/functoid.rs              Functoid, Param (&T, Arc<T>), Borrowable, Inject, IntoFunctoid; identity, combinators
  src/component.rs             what a constructor may return (Outcome, IntoShared, Interface),
                               Lifecycle, AsyncLifecycle, Component, the shapes of from_resource
  src/factory.rs               FactoryFn: assisted injection
  src/fork.rs                  fork, Fiber, FiberError, StopToken: background workers
  src/latch.rs                 a flag set once, which threads and futures wait for
  src/set.rs                   Set<T>
  src/binding.rs               Binding, BindingKind, Origin; the provider without its types
  src/dsl.rs                   make, many, modify, make_subcontext: drafts sealed into bindings
  src/module.rs                Module, module!, overridden_by, validate
  src/planner.rs               Roots; compile into a problem of the solver, the plan from its answer
  src/plan.rs                  Plan, Step, StepKind; the printed plan, to_dot
  src/issue.rs                 Issue, IssueKind, PlanningError
  src/produce.rs               Injector: plan, produce, produce_async, run, run_async, verify; the engine
  src/locator.rs               Locator: lookup, close, close_async, drop
  src/subcontext.rs            Subcontext<T>, Run
  src/verify.rs                Verify, Report, Failure
  src/error.rs                 the errors of definitions, provisioning, releases, lookups, runs; Error
  src/solver/                  the semantics, on integers: Problem, Compiled::solve, Compiled::verify
  src/cli/                     drist::cli: parse, ParserDef, the check of arguments, make_docs
  src/roles/                   drist::roles: roles, App, the launch, the wiring check, logger, signals
  src/tests/                   the corpus replay through the planner, and the gates
drist-macros                   #[interface], #[derive(Axis)], #[derive(Component)]
examples/quickstart.rs         the program README.md quotes
examples/roles_shop.rs         a role application with the roles seed, orders and api
```

`src/solver` knows nothing about Rust types, constructors or modules. A problem has keys and
axes numbered from zero, bindings with a kind (define, mutate, element, weak element), tags and
dependencies, and three properties per key: whether it is a set, whether the surroundings
provide it, and which key stands in for it when nothing binds it. The planner translates a
module into such a problem (`compile` in `src/planner.rs`) and translates the answer back. The
recorded answers of Scala distage are replayed against the solver directly and through the
planner.

One function, `resolve` in `src/solver/solve.rs`, holds the rule that selects the bindings of
a key under an activation. Planning calls it with the activation as it is; verification calls
it in a mode in which an undecided condition is not decided but returned as the axis to split
on.

`drist::cli` and `drist::roles` use the planner, the injector and the verifier through the
public API. They also use a few items of the crate that are not public: the lookup of a
component by its key, without its type, to call a role that the launcher found in the module;
the constructor of `PanicError`,
for a role that panics; and the latch of `src/latch.rs`, for `Interrupt` and
`ShutdownInitiator`. The functions that declare roles record the position of their caller, so
that a role has the position of its declaration in the application.

## From a definition to a component

1. A step of the DSL (`make::<K>()`, `.tagged(...)`, `.from(...)`) changes a draft that the
   definition holds by value. `make`, `many`, `modify`, `make_subcontext` and the methods that
   add an element record the position of their caller. Putting the definition into a module
   seals the draft into a `Binding`. An alias becomes a binding of its own that refers to the
   key it is an alias of. A mistake that the compiler cannot see, such as a parameter position
   that the function does not have, is kept in the binding as a defect.
2. `module![...]` appends the bindings of its parts in order and skips a binding that is equal
   to one it holds already (see [Functoids](#functoids) for equality). `overridden_by` drops
   the bindings that make a key when the other module makes it or declares it as a set, and the
   declarations of a set when the other module declares it too, and appends the other module.
3. Planning first collects the defects of the bindings, the keys that are bound both as a set
   and as a single component, the modifications of sets and the axes declared wrongly, with
   the defects of the activation. Any of them is an `Error::Definition`, and nothing is
   solved.
4. `compile` numbers the keys, the axes and the bindings. The declaration of a set is no
   binding of the problem: it marks its key as a set and keeps the function that assembles
   the set. A modification does not depend on its own key. The module of a subcontext becomes
   a **scope**: its keys are numbered separately, and a key of the scope that nothing binds
   there falls back to the same key of the enclosing scope. The local dependencies and the
   subcontext itself are available in the scope without a binding. The binding of the
   subcontext depends on what its runs need in the end, inside its scope. A key of the
   outermost scope is provided when the parent locator of the injector has it, and for
   verification also when the options name it.
5. `Compiled::solve` walks from the roots: for every key it selects a definition, the
   modifications that apply and, for a set, the elements; it follows their dependencies; it
   records every failure and goes on with the keys that other bindings reach. For modules with
   weak elements, a first walk without those edges determines which targets are reached and
   bound independently.
6. `scope_plan` orders the reached keys of a scope: dependencies first, then the position of
   the selected binding in the module; what comes from outside comes first. Every key becomes
   one `Step`: `Import` for a key from outside, `Local` for a local dependency, `Set` with its
   elements, or `Make` with the binding and the modifications. The step of a subcontext holds
   the plan of one run, and its dependencies are the keys that its runs take from the
   enclosing plan.
7. `execute` runs the steps into a new locator. A constructor is called through `call`, which
   records what it acquired before anything else happens. The modifications of a key receive
   the component as it is so far. The step of a subcontext makes a `Subcontext<T>` that holds
   the plan of a run and refers to the locator weakly; every run executes that plan into a
   child locator.

## One engine for both ways of construction

Whether a binding is asynchronous is known from the type of what its constructor returns, and
of its release, when the definition is built. A step is asynchronous when its binding, a
modification or an element is. `Plan::is_async` tells whether a plan has such a step; the
plans of subcontexts do not count, because a run is asked for on its own.
`Subcontext::is_async` tells whether a run has to be awaited, counting its extracting function.

`execute` in `src/produce.rs` is an `async fn`, and it is the only code that executes a plan.
A provider returns either the component or a future of it; the engine awaits the future.

- `produce` refuses a plan with asynchronous steps (`ProvisioningFailure::Asynchronous`)
  before anything runs. It then polls the future of `execute` once, with a waker that does
  nothing. A plan without asynchronous steps never waits, so the future is ready at that poll;
  a future that is not ready is a violated invariant and panics with an internal error.
- `produce_async` returns the future of `execute` itself. The engine spawns nothing and uses
  no timer, so the future needs no particular runtime: it waits only for the futures of
  constructors and releases.
- `run`, `run_async`, `Run::run` and `Run::run_async` plan, execute, call the function and
  close, on the same engine. A run of a subcontext is asynchronous when its plan has an
  asynchronous step or the function given to `extract_with` is asynchronous; `Run::run`
  refuses it.

Every step runs inside `caught`, which polls it under `catch_unwind`. When a constructor
returns an error, the engine closes the locator made so far, awaiting asynchronous releases,
and returns a `ProvisioningError` whose `cleanup` lists the releases that failed. When a
constructor panics, the engine closes the locator in the same way and then lets the panic
continue with `resume_unwind`; what the releases report has nowhere to go. A panic of the
function given to `run_async` or to `Run::run_async` is handled the same way. In the
synchronous `run`, a panic of the function drops the locator, and the drop runs the releases.

A locator keeps a record of what to undo. Before a step runs, the engine notes the length of
the record. Every release that the step's constructors acquire is appended; when the step has
made its component, an entry that lets go of the component is inserted at the noted position.
Closing takes the entries from the end, one at a time:

- the releases of a step run before the locator lets go of its component, and the steps are
  undone in the reverse order of construction;
- a component that someone else still holds lives on; its release ran all the same;
- `close` and the drop of a locator run synchronous releases; an asynchronous release does not
  run there and is reported as `ReleaseFailure::NeedsAsync`. `close_async` awaits it;
- a release that returns an error or panics is reported (a panic as a `PanicError`), and the
  next one runs;
- a `close_async`, `produce_async` or `run_async` future that is dropped halfway abandons the
  release it was awaiting and leaves the rest to the drop of the locator.

`close` consumes the locator, so it is used once; the drop after it finds nothing to undo.

## Functoids

A `Functoid<R>` is a function over components together with its parameters: for each, the key
and how it receives the component (`Access::Borrowed` for `&T`, `Access::Shared` for
`Arc<T>`, `Access::OrderOnly` for a dependency added with `add_dependency`, which is made first
and not passed). It also holds a name for messages, its identity and the defects of its
composition. A module keeps the function behind an `Arc` as `Fn + Send + Sync + 'static`; it
is called once per locator whose plan selects it.

The parameters are read from the signature by the compiler. `IntoFunctoid` and `Inject` are
implemented for functions and closures of up to 16 parameters, each of which implements
`Param`:

- A component is stored as an `Arc<K>` behind `Arc<dyn Any + Send + Sync>`. A call receives
  the components of its parameters in order.
- `Arc<T>` clones the handle of the component of the key `T`.
- `&T` borrows the component for the call. The key is `T::Key` of `Borrowable`. For a sized
  type the key is the type itself. A trait object `&dyn Trait` in a signature lives as long as
  the borrow, which is another type than the `dyn Trait` of the key. `#[drist::interface]`
  generates the `Borrowable` that maps one to the other.
- The planner selects bindings by key, and a binding produces the type of its key, so a
  component of another type than its key says is a violated invariant (an internal error).

What a constructor returns becomes the component through `Outcome<K, M>`, chosen by the
compiler when the definition is built: `K`, `Arc<K>`, `Box<K>`, an implementation of a marked
trait, `Lifecycle`, `AsyncLifecycle`, `Result` of these, or a future of these. Each form says
whether it must be awaited. When `Arc<T>` implements the marked trait wherever `T` does, a
returned `Arc` fits two forms and the compiler asks for a type: the constructor returns the
implementation by value, or a `Shared`, which fits one form only.

The combinators are `map`, `map2`, `zip`, `add_dependency` (and its named and key forms),
`annotate_arg` and `annotate_type`. A position or a type that the functoid does not have is a
defect, reported when the module is validated, planned or verified. There is no `flat_map`.

A functoid has no notion of a release: a `Lifecycle` is a value that it returns, and it owns its
release until a locator takes it over. A `Lifecycle` that is dropped before that, for example
because the other side of a `map2` failed or because the function of `Lifecycle::map` panicked,
runs its release. An `AsyncLifecycle` cannot: dropped before a locator has it, it loses its
release.

**Identity.** A function item, and a closure whose captures have no size (one that captures
nothing, for instance), has a type of size zero and no state. Its identity is that type, so two
such closures from one expression are one implementation even when each captured a value of a
type of size zero. A composition of such functions is identified by its structure: the operation
(`map`, `map2`, a resource, a factory) and the identities of its parts in order. Anything else is
identified by its instance: a closure that captures something of non-zero size, a function
pointer, a value given with `from_value` or `Functoid::pure`, and a composition with one such
part. Two bindings are equal when they have the same kind, key, tags (in any order),
annotations, defects, identity and parameters; the binding of a subcontext also compares its
module, its local dependencies and its extracting function. The position of the definition is
not part of it.

## Background workers

`fork(run)` starts `run` on a new thread and returns `std::io::Result<Lifecycle<Fiber>>`; the
error is that of the operating system when it cannot start a thread. A constructor returns it,
so a worker is a resource of the locator like any other, and it starts when its component is
constructed.

The worker receives a `StopToken` and must return once the token says so. The `Fiber` is a
handle that may be cloned and used from any thread: `cancel`, `is_done`, `wait`,
`wait_timeout`, and `finished`, a future that needs no particular runtime. The worker catches
its own panic and stores its outcome before it sets the flag that it is done, so every `wait`
reads the same outcome. The release cancels the worker, waits until it has finished and joins
its thread, however long that takes. It reports an error that the worker returned, or its
panic, as a `FiberError`. A failure of a later constructor stops and joins the worker through
the same release.

The flags of `StopToken` and of the end of a worker are latches (`src/latch.rs`): set once,
waited for by threads on a condition variable and by futures through their wakers. The
`Interrupt` and the `ShutdownInitiator` of the role launcher are made of the same latch.

## Errors

| Error | When | Carries |
| --- | --- | --- |
| `DefinitionErrors` | `Module::validate`; `Injector::plan`, `run`, `run_async` as `Error::Definition`; `Report::invalid` | every `DefinitionError`: the key and the position of the definition, when there are some, and what is wrong |
| `PlanningError` | `Injector::plan`, `run`, `run_async` as `Error::Planning` | the activation, the roots and every `Issue`: kind, key, path from a root, bindings concerned, the unset axis, the keys of a cycle |
| `ProvisioningError` | `produce`, `produce_async`; `run`, `run_async`, runs of subcontexts as `Error::Provisioning` | the failure (a constructor with its key, binding and cause; an asynchronous plan; an import the parent lacks; a closed parent) and the releases that failed in the cleanup |
| `ReleaseErrors` | `Locator::close`, `close_async`; `run`, `run_async` as `Error::Release` | every `ReleaseError`: the key, and the cause or that an asynchronous release did not run |
| `PanicError` | a release that panicked, inside a `ReleaseError`; a role that panicked | the message of the panic, if it was a text |
| `FiberError` | `Fiber::wait`, `wait_timeout`, `finished`; the release of a worker, inside a `ReleaseError` | the error the worker returned, or its `PanicError` |
| `LookupError` | `Locator::get`, `get_named` | the key without a component, or that a parent locator was closed before its child |
| `SubcontextError` | runs of subcontexts as `Error::Subcontext` | the key of the subcontext and the local dependency that is not declared, given twice or not given; a closed locator; the keys of an asynchronous run |
| `Error` | `run`, `run_async`, runs of subcontexts, `Report::into_result` | one of the above, or `Verification` with the report |

A `Report` is a value, not an error: the definition errors that kept verification from
running, every failure with the partial activation that causes it, a counterexample and the
number of regions, the unused bindings, whether the budget ran out, and the number of pairs
examined. `Report::into_result` turns it into an error. A defect of an activation, such as a
choice that a hand-written axis does not have, is a definition error; there is no separate
type for it.

## Concurrency

`Module`, `Binding`, `Plan`, `Injector`, `Locator`, `Report` and `Error` are `Send + Sync`; the
tests of the crate assert it when they are compiled. Modules, plans and injectors are immutable
and can be shared. A component is an `Arc<T>` with `T: Send + Sync`.

A locator does not change after `produce` returned it, until it is closed; several threads may
read it at once. `close` consumes the locator, so no borrow of it can see the close. A locator
that has a parent, through `Injector::inherit` or as the run of a subcontext, holds it; a parent
closed before its child makes a lookup in the child return `LookupError::Closed`.

Execution is sequential: the steps of a plan run one after another, inside one future, on the
thread that calls `produce` or polls `produce_async`. The futures of `produce_async` and
`close_async` are `Send`, and so is that of `run_async` when the function and its future are.
A subcontext may be run from several threads at once; every run has a locator of its own.

A background worker is a `Lifecycle<Fiber>`, a thread with a `StopToken`, not a way to
construct in parallel. Its state belongs to one acquisition. The release cancels it and joins
it, on the ordinary path of releases: closing, dropping, and the cleanup after a failure.

## The macros crate

`drist-macros` holds three macros, which `drist` re-exports with its default feature `macros`:

- `#[drist::interface]` emits the trait unchanged and implements `Interface<I>` for every
  implementation `I`, for `dyn Trait` and for `dyn Trait + Send + Sync`. It implements the
  `Borrowable` that lets a constructor take `&dyn Trait` for `dyn Trait + Send + Sync`, and
  for `dyn Trait` when the trait names `Send` and `Sync` as supertraits or the attribute is
  written `#[drist::interface(sync)]`; for a trait that is `'static`, the trait object itself is
  borrowed, as it has no shorter lifetime. It refuses a trait with a lifetime
  parameter or an associated type without a default, whose trait object it cannot name.
- `#[derive(Axis)]` makes an enumeration of unit variants, without generic parameters and
  without a `where` clause, an axis: the name in kebab case, the variants in the order of their
  declaration, `#[axis(name = "...")]` and `#[axis(rename = "...")]` for other names.
- `#[derive(Component)]` makes a struct a component built from its fields: a type written
  `Arc<T>` receives the component, another type a clone of it (`&'static T` included),
  `#[id("name")]` a named component, `#[default]` its `Default` value; at most 16 dependencies.
  It sees how a type is written, so an alias of `Arc` under another name is another type to it.

## `drist::cli` and `drist::roles`

`drist::cli` parses the command line of a role application by the rules of the parser of the
distage launcher, checks it against the declared options and renders the help. It is held to
the recorded answers of the upstream parser and formatter.

`drist::roles` launches the roles that a command line names: it builds the activation from
`-u`, plans the roles as the roots of one plan, constructs it, runs the tasks, starts the
services, waits for a request to stop, stops the services in reverse and releases. The
synchronous `App::run` and the asynchronous `App::run_async` share the code of the launch, as
`produce` and `produce_async` do. `App::check` runs the verifier over the roles. `docs/roles.md`
specifies the launch.

## Tests

| Kind | What | Where |
| --- | --- | --- |
| Recorded corpus | 56,459 and 51,535 answers of distage-core 1.2.25, replayed against the solver, through the planner, and through the public API | `src/solver/tests/upstream_corpus.rs`, `src/tests/corpus.rs`, `corpus_through_the_public_api` and `references_corpus_through_the_public_api` in `tests/gore_planner.rs` |
| Gore's solver | 28,827 solutions and 4,803 verdicts of Gore's solver on 2,403 problems, compared field by field | `src/solver/tests/gore_corpus.rs`; the large problems are behind `#[ignore]` |
| Command line | 34,425 command lines and the help of 6 schemas of the upstream parser | `tests/cli_corpus.rs` |
| Transcribed upstream tests | `AxisTest`, `PlanVerifierTest`, `CliParserTest`; `SubcontextTest` and one case of `GcBasicTests` through Gore | `src/solver/tests/solve_test.rs`, `src/solver/tests/verify_test.rs`, `src/cli/tests.rs`, `tests/gore_subcontext.rs`, `tests/gore_weak.rs` |
| Ported Gore tests | functoids, modules, planning, provisioning, subcontexts, verification, weak elements, the examples | `tests/gore_*.rs` |
| Oracle | the verifier against planning under every permitted activation, on random problems and random modules; the four modules on which the upstream verifier and planner disagree | `verify_agrees_with_exhaustive_planning`, `fuzz_verify_seeds`, `upstream_verifier_repro`, `verification_agrees_with_planning_under_every_activation`, `verify_against_planning` |
| Failure injection | an error and a panic at every provider call of the plans of random modules, synchronous and asynchronous; a release that fails on close | `failure_at_every_operation` in `tests/gore_produce.rs`, `src/tests/gates.rs` |
| Properties | composition, value semantics, determinism, preservation under completion, roots as a set | `tests/gore_module.rs`, `plans_are_deterministic`, `roots_are_a_set`, `order_is_topological_and_deterministic`, `completions_preserve_a_successful_plan` |
| Scale | long chains, large sets, long cycles; verification of layered modules (the largest behind `#[ignore]`) | `src/solver/tests/depth.rs`, `verify_scale`, `verify_scale_large` |
| Asynchronous construction | awaiting, failures, panics, dropped futures, threads | `tests/async_produce.rs`, `tests/async_subcontext.rs` |
| Background workers | a worker from construction to close, its end, its panic, a failure after it started | `tests/fork.rs` |
| Roles | the synchronous and the asynchronous launch, the wiring check, the example run as a process | `tests/roles.rs`, `tests/roles_async.rs`, `tests/roles_check.rs`, `tests/roles_shop.rs` |
| Documents | every Rust block of the documents is an excerpt of a compiled example; quoted output is what the example prints | `tests/readme.rs` |

What the compiler refuses, such as a parameter taken by value or a result that does not fit
the key, is not tested, with one exception: a doc test shows that a definition of one key does
not coerce to a definition of another. As in Gore, a fixed list of single changes to the
library, each of which the tests must notice, checks the tests themselves (`tools/mutants`,
`make mutants`).
