# Design decisions

What was decided, what was rejected and why. drist follows Gore, the Go port of distage, wherever
the behaviour can be the same; this file gives the reasons in this port's terms and says where Rust
led elsewhere. Deviations from the Scala implementation that concern which binding is selected are
listed in `activation-semantics.md`, "Differences from upstream".

## The language

**Stable Rust, edition 2024, no `unsafe`.** The supported minimum is Rust 1.85; the test suite
passed on 1.85.0 and on 1.99.1. The crate forbids `unsafe` code. Without its default features it
has no dependencies; the features add the macros (`syn`, `quote`) and the handling of signals
(`ctrlc`).

**"Implements" is checked by the compiler, after one declaration per trait.** Stable Rust cannot
say generically that a type implements a trait whose object is the key. `#[drist::interface]` on
the trait writes the implementations of `Interface<I>` for every implementation `I`, and from then
on `make::<dyn Repository>().from(Postgres::connect)` compiles only if `Postgres` implements
`Repository`. Gore checks the same with `reflect.Type.AssignableTo` when the binding is built. A
trait that cannot be marked, such as a trait of another crate, works when the constructor returns
`Arc<dyn Trait>` or `Box<dyn Trait>`: that conversion is the compiler's own. Rejected: a macro on
every implementation, which spreads the library over the application's types.

**Borrowing a trait object needs the same mark.** `&dyn Trait` in a signature is a trait object
that lives as long as the borrow, `dyn Trait + 'a`, which is another type than the `dyn Trait` of
the key (`'static`). The mark also writes the bridge between the two (`Borrowable`). For the same
reason `&Alias` with `type Alias = dyn Trait;` cannot be a parameter: the alias fixes the object
lifetime to `'static`, the parameter needs the short one, and trait selection cannot tell the two
apart. `&dyn Trait`, `Arc<Alias>` and `type Alias<'a> = dyn Trait + 'a` work, and the compiler's
message says so. A trait with a lifetime parameter or an associated type is refused by the macro:
its object type cannot be written without knowing more.

**Macros are optional.** `#[drist::interface]`, `#[derive(Axis)]` and `#[derive(Component)]` write
implementations of public traits (`Interface`, `Borrowable`, `Axis`, `Component`) that an
application can also write by hand. Nothing else needs a macro, and there is no code generation
step.

## Definitions

**What the compiler can check, it checks; the rest is collected.** Gore collects every mistake of a
definition at run time, because Go cannot express them in types. Here a constructor of the wrong
shape, a result that does not fit the key, a release function of the wrong shape and an element of
another type are compile errors, with messages of the library
(`#[diagnostic::on_unimplemented]`). What types cannot say is kept with the position of the
definition and returned by `Module::validate`, by planning and by verification: a parameter
position or type that a functoid does not have, an empty dependency name, two choices of one axis
on a binding, a key bound both as a set and as a single component, a modification of a set, an
override of a set by a single binding (which leaves the declaration and the elements behind), and
an axis that is declared wrongly. Rejected, as in Gore: panicking where the definition is written,
and a `Result` from every step of the DSL.

**A component is an `Arc<T>`, and nothing is taken by value.** A component is shared by everything
that depends on it, so a constructor receives `&T`, borrowed for the call, or `Arc<T>`, a handle to
keep. Taking `T` by value would need `T: Clone` or a move out of a shared value, and would make the
cost of a clone invisible; a constructor that wants a copy takes `&T` and clones. `T` is
`Send + Sync + 'static`, because a locator may be read from any thread. The future of an
asynchronous constructor must not keep a borrow of a parameter: it has to be `'static`, since a
future that borrows a parameter cannot be required to be `Send` on stable Rust. An `async fn` or an
`async` block that uses a parameter therefore takes `Arc<T>`; a function that reads `&T` and returns
a future that does not borrow from it is accepted.

**Binding identity follows upstream where the implementation has no state.** Scala distage treats a
module as a set: two bindings with the same key, implementation and tags are one. Gore could not,
because Go functions cannot be compared, and identifies a binding by its definition. In Rust every
function item and every closure has a type of its own, so a function or a closure whose captures
have no size (one that captures nothing, for instance) is identified by its type: the same
definition written in a function that builds a module is one binding however often the function is
called, and a module that two others include is there once. A closure that captures something of
non-zero size, a value given to `from_value` and a function pointer are identified by their
instance, as upstream compares instances. Two elements of a set with one stateless
implementation are therefore one element, as upstream has it.

**Every step of the DSL is a value.** `tagged`, `named`, `from` and the others take the definition
and return a new one; a definition can be cloned and the clone changed. A definition takes effect
when it is put into a module.

**Axes are enumerations, closed, and identified by their type.** An axis lists its choices, and
the verifier needs the list: a choice that no binding mentions is still a configuration. An
enumeration is the natural closed list, and the compiler checks every choice that is named. The
identity of an axis is its Rust type, which is exact; two axis types with one name in one module
are a definition error, because choices are printed and read by name (`-u repo:prod`) and could
not be told apart. Gore identifies axes by name and requires two declarations of one name to agree.
An axis whose declaration is wrong (no choices, a choice twice, a position out of range in an
implementation by hand) is reported by `validate` and left out of `Module::axes`.

**An empty name is no name.** `DIKey::named::<T>("")` is the unnamed key of `T`. Naming a
parameter with an empty name (`annotate_arg`, `annotate_type`) is a definition error: it is more
likely a mistake than a wish for the unnamed key.

**Overrides are by key.** `overridden_by` replaces every binding of a key, whatever its tags, as
upstream does; elements and modifications accumulate. A single binding that overrides a set leaves
the declaration and the elements of the set behind, which is reported as a definition error and
not resolved silently.

## Functoids

**Dependencies are declared, never asked for.** A functoid is a function with the list of what it
needs. There is no parameter through which a constructor could reach the locator, and no
`flat_map`: what a computation needs must not depend on a value that exists only when it runs.

**One way to make one.** Every function or closure of up to 16 parameters, each `&T` or `Arc<T>`,
is a functoid through a trait implemented for its signature, and is called directly. Gore has two
ways, by reflection and through generated adapters, because Go cannot read a signature at compile
time. The combinators are `map`, `map2`, `zip`, `pure`, `identity`, `add_dependency`,
`annotate_arg` and `annotate_type`; Gore's `Ap` and `FlatAp` are not provided, `map2` covers what
they are used for.

**Names are given from outside or by a derived struct.** A constructor's parameters are positional
and their names cannot be read. A named dependency is declared on the binding
(`annotate_arg(0, "primary")`), or the component is a struct that derives `Component`, whose
fields carry `#[id("primary")]`. The derive takes the place of Gore's struct tags. `annotate_type`
refuses a type that several unnamed parameters have: naming all of them would be a guess.

**There is no context parameter.** Gore passes a `context.Context` to constructors that ask for
one. Here an asynchronous constructor is a future, and a future that is dropped is cancelled; a
synchronous constructor cannot be interrupted in either language. A deadline or a cancellation
signal that an application wants is an ordinary component.

**The destructor is the first release.** A locator lets go of its components in the reverse order
of construction, so `Drop` releases what a value owns. `from_resource(acquire, release)` adds a
release that is a function of the value, and a constructor that returns a `Lifecycle` gives any
other release; `AsyncLifecycle` and a release function that returns a future give one that is
awaited. Gore recognises resources by the shape of the constructor's result, `(T, func())` and the
like; here the shape is a type, and `from_resource` checks the release function at compile time.

## Planning

**The semantics live in one place, on integers.** `src/solver` is a transcription of Gore's
`internal/solver` and knows nothing of Rust types. That makes it possible to replay the recorded
answers of the Scala implementation as ordinary tests, and lets the planner and the verifier share
the one function that selects bindings.

**An unbound key is a planning error.** Upstream turns it into an import that fails at
provisioning. The injector knows its parent locator, so the planner can tell an import from a
mistake. `Verify::provided` names keys that will come from outside.

**Cycles are errors.** Upstream resolves them with runtime proxies. Rust has none that a library
could make for an arbitrary type, and a cycle among constructors is usually a design mistake that
a factory or a subcontext expresses better.

**Weak set references are decided at planning time.** Looking up a component while building the
set would make membership depend on which component happened to be constructed first. The solver
first finds the bindings reached without weak references, then retains just the references to
those bindings. A weak element that is never retained is not an unused binding.

**The order of construction is defined.** Every step comes after its dependencies; among the steps
that could come next, the one that the module defines first. Elements of a set and modifications
are applied in the order of their definition. Upstream leaves the order of modifications open.

## Verification

**Exact, and not by enumeration.** The verifier is Gore's, transcribed: forward reachability with
an antichain of partial activations per key, refined only on the axes that the bindings on the way
test. Gore chose it after prototyping three algorithms against an exhaustive oracle. The answer is
the answer of planning under every permitted complete activation. A module can be built that
forces exponentially many incomparable partial activations; the budget turns that into an
incomplete report, never into a success.

**The oracle stays in the tests.** Planning under every permitted activation is the definition of
the property, and `src/tests/gates.rs` compares the verifier with it on random modules through the
public API on every run; `src/solver/tests` does the same on the solver.

**Unused bindings fail verification, narrowly.** A binding fails verification if it is never
selected although it could be: its key is needed under some permitted activation, and its tags hold
under some permitted activation. A binding whose tags the exclusions forbid is not reported, and
neither is a binding named in a failure. `allow_unused` turns the check into a listing.

**One failure, one counterexample, a count.** A defect that shows in many regions of the activation
space is reported once, with the first region, a complete activation to reproduce it, and the
number of regions.

## Provisioning

**One engine for both ways of construction.** Whether a binding is asynchronous is known from its
type when it is defined, and a plan knows whether it has such a step. Execution is written once, as
asynchronous code. `produce_async` is that code as a future; `produce` refuses an asynchronous plan
before anything runs and otherwise polls the same future once, with a waker that does nothing,
which is enough because nothing in it waits. The futures need no particular runtime. Rejected: two
engines that would have to agree on order and on releases, and blocking on a runtime inside
`produce`, which would tie the library to one.

**Sequential.** Steps run one after another, also asynchronous ones. Parallel construction was not
in scope and would need a policy for the order of releases.

**A panic of a constructor is not turned into an error.** In Rust a panic is a defect, not a
failure that a caller handles. The engine catches it only to release, in reverse order, what was
acquired, awaiting the asynchronous releases, and then lets it continue. Gore returns it as an
error of `Produce`. A panic of a release function is different: it would stop the other releases,
so it becomes a `PanicError` among the `ReleaseErrors` and the other releases still run.
`Lifecycle::map` releases when its function panics; `AsyncLifecycle::map` cannot, because an
asynchronous release cannot run while a panic is under way.

**A locator is closed once, and dropping it closes it.** `close(self)` consumes the locator, so a
second close does not compile. Dropping a locator runs its synchronous releases; asynchronous
ones cannot run in a destructor and are lost then, so a locator that `produce_async` made is closed
with `close_async`. Gore's `Close(ctx)` may be called twice and does nothing the second time.

**Closing takes one thing to undo at a time.** For each step the locator records what it acquired
and then the component. Closing pops one record at a time: it runs the release, then lets go of the
component. A future of `close_async`, `produce_async` or `run_async` that is dropped halfway
abandons the release it was awaiting and leaves the rest to the drop of the locator, which runs the
synchronous ones. A component that someone else still holds lives on after the locator let go of
it; its release ran all the same.

**A child cannot outlive its parent's components.** A locator produced by `Injector::inherit` looks
up what it does not have in its parent. Once the parent is closed, such a lookup fails with
`LookupError::Closed`, and producing on a closed parent is refused, rather than handing out
components whose releases ran.

**A background worker is a thread with a stop token.** `fork(run)` starts `run` on a thread and
returns a `Lifecycle<Fiber>`; a constructor returns it, so a worker is an ordinary resource. Its
release asks the worker to stop through its `StopToken` and joins the thread, and must wait as long
as that takes: returning early would release what the worker still uses. A worker that ends does
not stop anything; `Fiber::wait`, `wait_timeout`, `is_done` and the future `finished` observe it,
and the release reports its error or its panic as a `FiberError`. Gore's `Fork` starts a goroutine
with a child context. An asynchronous task belongs to the runtime of the application, which the
library does not choose.

## Subcontexts and factories

**A subcontext is a scope of the same plan.** Its module is compiled into the same solver problem.
A key that it does not bind falls back to the enclosing module, and what is reached that way is a
dependency of the subcontext: constructed once, before it, and shared by all runs. So a missing
binding inside a subcontext is found when the application is planned, and verification covers
subcontexts without special cases.

**Local dependencies never fall back.** A key declared as a local dependency is supplied by the
caller of every run and is not looked for in the enclosing module, even if that module binds it. A
local dependency that the run needs and that is not given is refused before anything runs; one
that is declared and not needed may be left out, as upstream allows; one that is not declared is
refused.

**Whether a run must be awaited is a property of the run.** `Plan::is_async` does not count the
plans of subcontexts, because a run is asked for on its own. `Subcontext::is_async` tells whether a
run must be awaited, counting an asynchronous function given to `extract_with`;
`Subcontext::plan().is_async()` speaks of the steps of a run only. The synchronous `run` refuses a
run that must be awaited, before anything runs.

**Assisted injection is a function type.** A factory is the key
`dyn Fn(A) -> R + Send + Sync`, bound with `make::<…>().from_factory(f)`. The function takes
components first, `&T` or `Arc<T>` and up to eight of them, then the one to three arguments of the
factory by value. The draft of this design wrote `.from(factory(f))`; type inference needs the key
to know which parameters are arguments, hence a method of `Make`. What a factory makes belongs to
its caller: the locator neither shares nor releases it. Gore builds the function with
`reflect.MakeFunc` and matches arguments by type; here the positions decide.

## Roles and the command line

What a launch does is specified in [roles.md](roles.md); this section gives the reasons.

**Roles are bindings with an annotation.** A role is declared where its component is bound, and the
launcher finds roles by reading the module. For that a binding can carry annotations: values that
planning ignores and tools read back (`annotated`, `Binding::annotation`). Upstream does the same
with a tag on the binding. Rejected, as in Gore: a registry of roles beside the module, which has
to be kept in step with it by hand; and a trait method through which a role describes itself,
which needs an instance before anything is planned.

**Four functions declare roles.** `make_task`, `make_service`, `make_async_task` and
`make_async_service` each require their trait, so the compiler checks the kind and whether the
role is awaited. Every declaration of one role, bound under several conditions, must agree in its
descriptor, its kind and whether it is asynchronous; declarations that disagree are a mistake that
every launch and `App::check` report. So whether a role is asynchronous does not depend on the
activation; whether its plan has asynchronous constructors or releases still can. Gore takes the
descriptor and kind of the first declaration.

**A service returns its stop.** `start` returns when the service runs, with a `Stop`
(`AsyncStop`) that stops it. The launcher therefore knows when a service has started, can start
the next one after it, tell a failure to start from a later one, and stop the services one by one
in reverse. Rejected, as in Gore: a blocking `run` that ends when the application does, with which
"has started" is not observable and all services end together in no order.

**There is no context; the request to stop is a value.** Gore's launch ends when its
`context.Context` does. Here the request from outside is an `Interrupt`, which `roles::main`
requests on a signal and a caller of `App::run` passes in `RunOptions`. The request from inside is
the `ShutdownInitiator`: `initiate()` ends the launch normally and `fail(cause)` makes it fail with
the cause, in place of Gore's `Initiate(cause)`, whose nil cause meant "no failure".

**A synchronous and an asynchronous launch.** `App::run` is synchronous and refuses, before
anything is constructed, a launch that needs awaiting: an asynchronous role it names, one that
`:all-tasks` or `:all-roles` would run, or a plan with asynchronous steps. `App::run_async` runs
every launch; its future is `Send + 'static` and needs no particular runtime, so the application
keeps its own.

**A failing role is caught, a panicking constructor is not.** A task or a service that returns an
error or panics is a role that failed: the launcher stops the rest and reports it, as Gore does. A
constructor that panics during the launch is a defect as anywhere in this library: what was
acquired is released and the panic continues.

**Every failure is listed.** `LaunchError::failures` lists the failures of a launch in the order
of its steps; a cause given to `ShutdownInitiator::fail` is collected at the end of the launch, on
every path, and is listed last. Gore joins them into one error; a list lets a caller tell them
apart by their type.

**The launcher is a value.** `App` has methods for what applications set (name, module, default
activation, required roles, options), and what the launcher provides to the application is bound
in the module that is planned, where a binding of the application replaces it.

**The command line is checked against what is declared.** An option that neither the launcher, the
application nor the role declares is an error, as are free arguments for a role that takes none.
Upstream ignores both. A mistyped `--lisen=:80` that silently leaves a server on its default port
is the case this prevents.

**The parser is upstream's, including what looks odd.** `:name` starts a role even after `--`, and
a flag before a plain word takes the word as its value. 34,425 recorded parses hold the port to
it, through Gore's corpus. The words of `-u axis:choice` are read by the launcher's own code
following Gore's rules.

**Roles print to an output, the launcher logs elsewhere.** What a role is asked for goes to
`Output`, the standard output of a program; the log goes to the standard error. The logger is the
library's own small one (`Logger`, `Level`, `Format`), text or JSON lines, because the standard
library has none and the crate has no dependencies. In the text format control characters in the
message and in field names are escaped, so one call is always one line.

**Signals are a feature.** With the feature `signals` (the crate `ctrlc`), `roles::main` turns the
first SIGINT, SIGTERM or SIGHUP into the interrupt, and a second ends the process with status 130.
`roles::main` exits with 0 or 1; `roles::main_async` returns the exit code, so that the runtime
that polls it can shut down.

**The wiring check plans what a launch plans.** `App::check` builds the module of a launch, with
stand-ins for the values of a command line, and verifies the selected roles as roots. A defect that
a launch would meet under some activation is therefore one that the check meets.

**No configuration files.** Upstream's launcher loads HOCON files and binds their sections to
types. That is a subsystem of its own and is left out, as in Gore. An application declares options
of its command line and binds components that read them from `RoleAppArgs`.

**The origin of a role is where the application declares it.** The functions that declare roles
are `#[track_caller]`, so the position of a role's binding is the line of the application.

## Naming

`Injector`, `Plan`, `Locator`, `Module`, `Subcontext`, `DIKey` and `Functoid` are the names of the
Scala library; the DSL is Gore's vocabulary in Rust's case: `make`, `many`, `modify`,
`make_subcontext`, `module![...]`, `overridden_by`. A key prints its type without module paths
(`dyn Repository`, `Set<dyn HealthCheck>`), and `{:#}` prints the paths.

## Not ported

Optional dependencies, struct tags (a derived `Component` with `#[id("...")]` takes their place),
`Roots::Everything`, auto-sets, locator privacy, integration checks, by-name parameters, automatic
implementations of interfaces, effect types, configuration binding, plugins, the testkit, and
Gore's `Ap` and `FlatAp`. Cycle proxies will not be ported.

## Known limits

- Provisioning is sequential, also when it is asynchronous.
- The conformance corpora cover definitions, set elements (references and weak references among
  them) and modifications in small acyclic modules. They do not cover subcontexts, and where the
  upstream planner refuses a module for a reason this port does not share, agreement cannot be
  shown.
- Verification can need a number of partial activations that is exponential in the number of axes
  on adversarial modules; the budget makes that visible and does not solve it.
- `&Alias` with `type Alias = dyn Trait;` cannot be a parameter, and a trait with a lifetime
  parameter or an associated type cannot be marked as an interface.
- A dropped `close_async` abandons the asynchronous release it was awaiting; `AsyncLifecycle::map`
  loses the release when its function panics.
- The role launcher is checked by tests of its own and by the role examples of Gore, not by a
  recording of the Scala launcher and not by a transcription of upstream's `RoleAppTest`.
- Only Linux was tried.
