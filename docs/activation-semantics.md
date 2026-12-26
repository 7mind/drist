# Activation semantics

This is the specification of how a plan is chosen from a module. It is implemented in
`src/solver` and nowhere else; `src/planner.rs` translates a module into a problem of the solver
and the answer back into a plan. The solver is a transcription of Gore's, the Go port, and the
Scala implementation of distage is the authority. The section "Conformance" says how far the
agreement has been checked, "Differences from upstream" lists every place where this port decides
otherwise on purpose, and "Differences from Gore" the places where it departs from the Go port.

The examples are excerpts of `examples/readme_activation.rs`, whose `main` runs every case and
asserts its outcome.

## Terms

An **axis** is an enumeration that derives `Axis`; its **choices** are its variants, so the list
of choices is closed and declared with the axis. An axis is identified by its Rust type. Its name
(`repo` for `enum Repo`) is what reports print and what a command line reads; two axis types with
one name in one module are a definition error. An axis implemented by hand with a mistake (no
choices, say, or a choice listed twice) is reported by `Module::validate` and is left out of
`Module::axes`.

An **activation** gives a choice to some axes: `Activation::of((Repo::Prod, Mode::Test))`. It is
**complete** when it gives one to every axis and **partial** otherwise. A binding carries
**tags**, given with `tagged`: a conjunction of choices, at most one per axis. Two choices of one
axis on a binding are a definition error.

Under an activation the tags of a binding are in one of three states:

| State | Meaning |
| --- | --- |
| contradicted | the axis of some tag has another choice |
| satisfied | the axis of every tag has that tag's choice |
| undetermined | nothing contradicts, and the axis of some tag has no choice |

An untagged binding is always satisfied. Under a complete activation nothing is undetermined.

## Selecting the definition of a key

Take the definitions of the key and drop the contradicted ones.

1. None is left: the key is **unbound** (see "Unbound keys").
2. One is left: it is selected, even when it is undetermined.
3. Several are left: a binding is selected if its tags strictly include the tags of every other
   remaining binding **and** it is satisfied. Otherwise the bindings **conflict** and planning fails.

Consequences, each with a module that upstream tests use:

| Bindings of the key | Activation | Outcome | Rule |
| --- | --- | --- | --- |
| untagged; `repo:prod` | `repo:prod` | the tagged one | 3 |
| untagged; `repo:prod` | `repo:dummy` | the untagged one | 2 |
| untagged; `repo:prod` | none | conflict: the tagged one is not satisfied | 3 |
| `repo:prod, mode:prod` only | none, or one of the two | that binding | 2 |
| `mode:test`; `mode:prod`; `mode:prod, style:caps` | `mode:prod, style:caps` | the third | 3 |
| the same | `style:normal` | conflict: no binding includes the others | 3 |
| `a:1`; `a:2`; `b:1`; `b:2` | `a:2, b:2` | conflict: two satisfied bindings, neither includes the other | 3 |
| two untagged bindings | any | conflict | 3 |

In code, each row is a module planned under an activation:

```rust
/// The component whose binding is selected; it carries the name of that binding.
struct Chosen(&'static str);

/// A binding of `Chosen` under the given tags.
fn binding(name: &'static str, tags: impl IntoChoices) -> Bound<Chosen> {
    make::<Chosen>().tagged(tags).from_value(Chosen(name))
}

/// Plans `Chosen` under an activation and constructs it: the name of the selected binding, or
/// the kind of the first planning failure.
fn outcome(module: &Module, activation: impl Into<Activation>) -> String {
    match Injector::new().run(module, activation, |chosen: &Chosen| chosen.0) {
        Ok(name) => name.to_string(),
        Err(Error::Planning(error)) => error.issues[0].kind.to_string(),
        Err(other) => panic!("only planning can fail here: {other}"),
    }
}

fn selection() {
    let default = module![binding("untagged", ()), binding("prod", Repo::Prod)];
    assert_eq!(outcome(&default, Repo::Prod), "prod");
    assert_eq!(outcome(&default, Repo::Dummy), "untagged");
    assert_eq!(outcome(&default, ()), "conflicting bindings");

    let sole = module![binding("prod+prod", (Repo::Prod, Mode::Prod))];
    assert_eq!(outcome(&sole, ()), "prod+prod");
    assert_eq!(outcome(&sole, Repo::Prod), "prod+prod");
    assert_eq!(outcome(&sole, Mode::Prod), "prod+prod");

    let specific = module![
        binding("test", Mode::Test),
        binding("prod", Mode::Prod),
        binding("prod+caps", (Mode::Prod, Style::Caps)),
    ];
    assert_eq!(outcome(&specific, (Mode::Prod, Style::Caps)), "prod+caps");
    assert_eq!(outcome(&specific, Style::Normal), "conflicting bindings");

    let crossed = module![
        binding("a1", A::One),
        binding("a2", A::Two),
        binding("b1", B::One),
        binding("b2", B::Two),
    ];
    assert_eq!(outcome(&crossed, (A::Two, B::Two)), "conflicting bindings");

    let two_defaults = module![binding("first", ()), binding("second", ())];
    assert_eq!(outcome(&two_defaults, Repo::Prod), "conflicting bindings");
```

Counting tags is not this rule: `{a:1, b:1}` does not beat `{c:1}`. Filtering by the activation and
expecting one survivor is not this rule either: it loses the default beside a more specific binding.

"Two untagged bindings" means two definitions. The same function bound twice is one binding and
does not conflict with itself; see "Differences from upstream", row 3.

## Sets and modifications

A set key is always bound. Each of its element bindings is examined on its own:

| State of the element | Outcome |
| --- | --- |
| satisfied | a member, subject to the weak reference rule below |
| contradicted | not a member |
| undetermined | planning fails |

A modification (`modify`) is applied to the selected definition of its key under the same table:
applied, dropped, or planning fails. Modifications are applied in the order in which they were
declared, and elements are listed in that order too; `overridden_by` adds the elements and
modifications of the overriding module after those of the receiver. A modification whose key has
no selected definition is an error, also when a parent locator has the component.

In the code below, `members` and `greet` return what a run receives, or the kind of the planning
failure:

```rust
fn checks() -> Module {
    module![
        many::<Check>()
            .add(|| Check("always"))
            .add(|| Check("prod"))
            .tagged(Repo::Prod)
            .add(|| Check("test"))
            .tagged(Mode::Test),
    ]
}
```

```rust
    let checks = checks();
    assert_eq!(
        members(&checks, (Repo::Prod, Mode::Test)),
        Ok(vec!["always", "prod", "test"])
    );
    assert_eq!(
        members(&checks, (Repo::Dummy, Mode::Prod)),
        Ok(vec!["always"])
    );
    assert_eq!(members(&checks, Repo::Prod), Err(IssueKind::UnsetAxis));
```

```rust
fn greeting() -> Module {
    module![
        make::<Greeting>().from(|| Greeting("hello".to_string())),
        modify::<Greeting>().by(|g: &Greeting| Greeting(format!("{}, world", g.0))),
        modify::<Greeting>()
            .tagged(Style::Caps)
            .by(|g: &Greeting| Greeting(g.0.to_uppercase())),
    ]
}
```

```rust
    let greeting = greeting();
    assert_eq!(
        greet(&greeting, Style::Caps),
        Ok("HELLO, WORLD".to_string())
    );
    assert_eq!(
        greet(&greeting, Style::Normal),
        Ok("hello, world".to_string())
    );
    assert_eq!(greet(&greeting, ()), Err(IssueKind::UnsetAxis));

    let alone = module![modify::<Greeting>().by(|g: &Greeting| Greeting(g.0.clone()))];
    assert_eq!(
        greet(&alone, ()),
        Err(IssueKind::ModificationWithoutBinding)
    );
```

## Reachability

Resolution starts at the roots. The dependencies of a key are those of its selected definition, of
its applied modifications and of its strong member elements; only keys reached this way are
resolved. A conflict, an undetermined element or a missing binding on a key that is not reached is
not an error and is not looked at.

Planning does not stop at the first failure: a failed key is recorded, its dependencies are not
followed, and everything reached through other bindings is still resolved. A `PlanningError`
lists every issue it found.

`many::<T>().weak::<K, _>()` (and `weak_named`) is a weak reference. It never makes `K` reachable.
Once all strong paths have been followed, the element is a member if its condition holds and its
target is reached and bound in this scope. An import from a parent locator, a fallback to an
enclosing scope and a local dependency that the caller of a subcontext run supplies are not
bindings here. A missing or ambiguous target that only weak references mention is harmless. An
unset axis of the element itself is still an error on a reached set.

Each retained reference then acts like `add_ref::<K, _>()`: it orders the set after the target,
takes the same instance after modifications and keeps its position among the elements. If the
selected bindings depend on each other in a circle, including through retained references,
planning fails and reports the circle.

```rust
fn http() -> Module {
    module![
        make::<Health>().from(|| Health),
        make::<AdminApi>().from(|| AdminApi),
        many::<dyn Route>()
            .add_ref::<Health, _>()
            .weak::<AdminApi, _>(),
        make::<Http>().from(|routes: Arc<Set<dyn Route>>| Http { routes }),
    ]
}
```

A plan for `Http` alone constructs no `AdminApi`; a plan that also needs `AdminApi` puts that one
instance into the set:

```rust
    let injector = Injector::new();
    let alone = injector.run(&http(), (), |http: &Http| paths(http));
    assert_eq!(alone.expect("plans"), ["/health"]);

    let with_admin = injector.run(&http(), (), |http: &Http, admin: Arc<AdminApi>| {
        let member = Arc::clone(&http.routes[1]);
        (
            paths(http),
            Arc::ptr_eq(&(admin as Arc<dyn Route>), &member),
        )
    });
    assert_eq!(
        with_admin.expect("plans"),
        (vec!["/health", "/admin"], true)
    );
```

The same rules are tested in `tests/gore_weak.rs`, which ports Gore's weak reference tests.

## Unbound keys

A reached key without a selectable definition is resolved in this order:

1. if it has a **fallback** key, that key stands in for it. A subcontext is planned as a nested
   scope whose keys fall back to the keys of the enclosing scope;
2. else, if it is **provided** from outside (the parent locator of `Injector::inherit` has it, or
   the caller of verification declared it with `Verify::provided`), it is an import;
3. else planning fails with a missing binding, and the issue carries the path from a root
   (`Issue::path`).

## Subcontexts

The binding of a subcontext (`make_subcontext`) carries a module of its own. That module is
planned with the module around it, under the same activation, as a **scope**: a second set of keys
with the same rules.

- The binding of the subcontext depends on what a run needs in the end: the parameters of its
  extracting function (`extract_with`), or the key of its result.
- A key of the scope is resolved among the bindings of the module of the subcontext.
- A key of the scope without a binding there **falls back** to the same key of the enclosing scope.
  Whatever is reached that way is a dependency of the subcontext in the enclosing module: it is
  constructed once, before the subcontext, and shared by all runs.
- Two kinds of key do not fall back. A **local dependency** (`local::<L>()`) is supplied by the
  caller of every run and is never looked for outside. The **key of the subcontext itself** is
  available inside, so a component of a run can start further runs; otherwise the subcontext
  would depend on itself.

Here the database comes from the enclosing module, is constructed once and is the same in both
runs; the request is a local dependency:

```rust
    let handled = Injector::new().run(&app, (), |handlers: Arc<Subcontext<Handler>>| {
        let mut seen = Vec::new();
        let mut databases = Vec::new();
        for id in [1, 2] {
            let (number, database) = handlers
                .provide(Request(id))
                .run(|handler| (handler.request.0, Arc::clone(&handler.database)))
                .expect("a run needs nothing else");
            seen.push(number);
            databases.push(database);
        }
        (seen, Arc::ptr_eq(&databases[0], &databases[1]))
    });
    assert_eq!(handled.expect("plans"), (vec![1, 2], true));
    assert_eq!(connections.load(Ordering::SeqCst), 1);
```

Scopes nest. Verification needs nothing more: a fallback is an edge like any other, so failures
inside a subcontext, unused bindings there and cycles through it are found by the same pass. A
`Module` value that serves several subcontexts is a scope in each of them; a binding of it is
unused only if none of them selects it.

The six tests of upstream's `SubcontextTest` that Gore transcribed are ported in
`tests/gore_subcontext.rs`, from `subcontext_local_contexts` to `subcontext_value_types`. The
recorded answers of upstream do not cover subcontexts.

## Partial activations

Planning under a partial activation is legitimate, and two facts about it hold. They are checked by
`completions_preserve_a_successful_plan` in `src/solver/tests/solve_test.rs`.

- Completing an activation under which planning succeeded never gives a key another binding and
  never reaches a new key. The only possible change: a definition that was selected by rule 2 while
  undetermined becomes contradicted, and its key becomes unbound. A weak reference to a target
  that loses its binding no longer contributes a member.
- So when no selected definition is undetermined, the plan is the plan of every completion.
  `Plan::undetermined` lists the definitions that were selected while undetermined, those of the
  plans of its subcontexts included.

```rust
fn partial_activations() {
    let injector = Injector::new();
    let sole = module![binding("prod", Repo::Prod)];
    let plan = injector
        .plan(&sole, (), Roots::of::<Chosen>())
        .expect("the sole binding is selected");
    assert_eq!(plan.undetermined().len(), 1);
    assert_eq!(outcome(&sole, Repo::Dummy), "missing binding");
```

The generated modules of that test have no weak references. The exception for them is shown by
`partial_activations_and_weak_references` in the example: a weak target whose only binding is
tagged `repo:prod`, and which a parent locator also has, is a member under the empty activation
and under `repo:prod`, and is not under `repo:dummy`, where it becomes an import.

"Planning succeeds under every complete activation" and "planning succeeds under this partial
activation" are different properties and neither implies the other. The verifier checks the first.

## Verification

Verification (`Injector::verify`, `Injector::verify_with`) answers one question without
constructing anything: does planning the roots succeed under **every permitted complete
activation**? The activations are all combinations of the choices of the axes that the bindings
(those of subcontext modules included) and the exclusions mention. An **exclusion**
(`Verify::exclude`) is a conjunction of choices; a complete activation that has all the choices of
some exclusion is not permitted.

The verdict is exact. It is the verdict of planning under each permitted complete activation in
turn. `verify_agrees_with_exhaustive_planning` in `src/solver/tests/verify_test.rs` compares the
two on 40,000 random problems per run, with cycles, exclusions, provided keys, fallbacks and weak
elements; `verify_against_planning` and `verify_against_planning_with_references` in
`tests/gore_verify.rs` do the same through the public interface.

### Method

The activations are not enumerated. For every key the verifier keeps the **partial** activations
under which planning reaches the key, starting with the empty one for the roots. To examine a key
under a partial activation it applies the selection rule; when the tags of some binding of the key
are undetermined, it examines the key under each choice of that axis instead. Otherwise the outcome
is the same for every completion, and the dependencies of what was selected are reached under the
same partial activation. A partial activation that a more general one of the same key covers is
dropped, and keys are taken in dependency order so that the general ones arrive first. A partial
activation is thus refined only on the axes that the bindings on the way actually test.

Exclusions need care in one place. A partial activation is skipped when one exclusion forbids all
its completions. Several exclusions can forbid all of them only together; that is found by looking
for a permitted completion before anything is concluded, and without one nothing is concluded:
neither a failure nor that the dependencies are reached. `jointly_excluded_region` tests that case.

For a weak element the verifier intersects the regions where the set is reached and the element's
condition holds with those where a strong path binds the target. An edge exists only in such an
intersection with a permitted completion. Reaching both keys under different activations does not
suffice. Each attempted intersection counts against the budget.

A cycle in the union of all possible dependencies is a failure only if one activation selects all
its edges. After the pass above, the keys that can depend on each other at all are searched depth
first under the partial activations that reach them, refining as before; a key met again on the
current path closes a cycle under the activation at hand.

The work is counted in pairs of a key and a partial activation. A module can be built on which
their number explodes, so there is a budget (`Verify::budget`, 4,000,000 pairs unless set); when
it is exhausted the report is **incomplete**, which is not a success.

### What is reported

- Every distinct **failure** once: a missing binding, a conflict, a condition on an unset axis, a
  modification of a key that nothing makes, or a cycle. It comes with the partial activation under
  which it was first found (`Failure::under`), the number of partial activations under which it
  was found (`regions`), and a **counterexample**: one permitted complete activation under which
  planning fails that way. The issue itself is the one that planning reports under the
  counterexample, with its path from a root.
- The bindings that are **never selected although they could be**: the key is reached under some
  permitted activation, some permitted activation satisfies the tags of the binding, and no
  permitted activation selects it. Typical cases are a default beside bindings for every choice of
  an axis, and a binding whose tags never hold where its key is needed. A binding whose tags the
  exclusions forbid is not reported, and neither are the bindings of keys that the roots never
  reach, nor a binding that a failure already names. Weak elements are optional and never listed
  as unused. By default an unused binding fails verification; `Verify::allow_unused` keeps the
  list and lets the report pass.

A module in which payments exist only in the real world, and whose untagged database is a default
beside a binding for every choice of `repo`:

```rust
fn shop() -> Module {
    module![
        make::<Database>().from(Database::embedded),
        make::<Database>()
            .tagged(Repo::Prod)
            .from(Database::connect),
        make::<Database>()
            .tagged(Repo::Dummy)
            .from(Database::in_memory),
        make::<Payments>().tagged(World::Real).from(Payments::real),
        make::<Shop>().from(Shop::new),
    ]
}
```

`cargo run --example readme_activation` prints:

```text
verification failed: 1 failure, 1 unused binding

missing binding: Payments
    path: Shop -> Payments
    needed by:
        make Shop := Shop::new(&Database, &Payments) (examples/readme_activation.rs:504)
    under: world:mock
    counterexample: repo:prod, world:mock

never selected under any permitted activation:
    make Database := Database::embedded() (examples/readme_activation.rs:496)
```

The failure needs only `world:mock`, so `under` has no choice of `repo`; the counterexample
completes it.

### The upstream verifier

Upstream's `PlanVerifier` checks axes one at a time and takes the choices of an axis from the tags
it sees. `tests/corpus/verifier-repro.in` and `.out`, copied from Gore, record its answers and the
answers of the upstream planner for four small modules (distage-core 1.2.25, no exclusions). The
last column is this port's verifier, as `upstream_verifier_repro` in
`src/solver/tests/upstream_corpus.rs` asserts it:

| Module | Upstream verifier | Upstream planner | Here |
| --- | --- | --- | --- |
| `k` under `{x0:v1, x2:v1}` and under `{x0:v0}` | passes | under `x0:v1, x2:v0` the key is left unbound | fails: missing under `x0:v1, x2:v0` |
| `k` under `{x0:v1, x1:v0}` and under `{x0:v0, x1:v1}` | passes | unbound under `x0:v0, x1:v0` and `x0:v1, x1:v1` | fails: missing, in two regions |
| `k` untagged and under `{repo:prod}`; `dummy` occurs nowhere | fails: the default is shadowed | under `repo:dummy` the default is selected | passes |
| the same, with `repo:dummy` on a binding of an unrelated key | passes | the same | passes |

The expectations of upstream's `PlanVerifierTest`, as Gore transcribed them, are in
`upstream_verifier_expectations` in `src/solver/tests/verify_test.rs`, with the upstream verdict
beside each.

## Conformance

Three recorded corpora are replayed without a JVM. Their origins are listed in
`tests/corpus/README.md`.

`tests/corpus/distage-1.2.25.txt.gz`, the corpus of Gore, holds the answers of
`io.7mind.izumi:distage-core_2.13:1.2.25` for 4,000 random modules, each planned under every
partial activation of its axes. `tests/corpus/distage-1.2.25-references.txt.gz`, recorded for the
TypeScript port with the same artifact, holds 3,000 random modules whose sets have elements that
are references to other keys, weak and not. `solver_matches_upstream` and
`solver_matches_upstream_for_references` in `src/solver/tests/upstream_corpus.rs` replay them
against the solver:

| | Main corpus | References corpus |
| --- | --- | --- |
| questions | 56,459 | 51,535 |
| of which under a partial activation | 39,184 | 35,128 |
| same verdict, same definition per key, same modifications, same set members, same unbound keys | 52,885 | 46,343 |
| upstream refuses for the module-wide reason of row 1 below, this port plans | 3,574 | 5,192 |
| any other difference | 0 | 0 |

`the_planner_answers_as_distage_does` and `the_planner_answers_as_distage_does_on_references` in
`src/tests/corpus.rs` replay both corpora through the planner, with every model built as a real
module, and require the same answers; `tests/gore_planner.rs` does it once more through the public
interface.

The modules have up to 10 keys and 4 axes; they contain definitions, set elements and
modifications, and no cycles. In the references corpus a set refers to a key at most once and
never to a set. So the recorded answers cover weak references in acyclic modules, including which
weak elements upstream keeps and drops; they say nothing about
cycles, subcontexts, weak references in a cycle or inside a subcontext, elements that share an
implementation, or modifications of a key that can lose its definition. Those are checked by the
tests of Gore that were ported (`tests/gore_weak.rs`, `tests/gore_subcontext.rs`) and in the
comparison with exhaustive planning.

In the 3,574 and 5,192 cases the corpus cannot show whether upstream would also have failed for a
reason this port agrees with; the refusal hides it.

`tests/corpus/gore-solver-742f5dd.txt.gz` holds what the solver of Gore at `742f5dd` answers on
2,403 generated problems: 28,827 solutions and 4,803 verdicts. `answers_as_gore_did` in
`src/solver/tests/gore_corpus.rs` compares every field of every answer with Gore's, except the
one verdict on a problem of 20,000 keys, which `answers_as_gore_did_for_large_problems` compares
(ignored by default; `cargo test --release -- --ignored`). No answer differs. That corpus has
exclusions, and the test fails unless it has cycles, imports, fallbacks and incomplete verdicts; it
has no weak elements.

The corpora are recorded by the drivers in the repositories named in `tests/corpus/README.md`;
this repository only replays them. The first lines of each name what recorded it, the seeds and the
digest of the recording program.

## Differences from upstream

| | Upstream | Here | Reason |
| --- | --- | --- | --- |
| 1 | A set element or a modification on an unset axis fails planning wherever it is in the module | Only when its key is reached | A module should not fail on a branch the roots do not use |
| 2 | An unbound key becomes an import; the failure comes at provisioning | A planning error, unless the key is provided or has a fallback | The planner knows the parent locator |
| 3 | Two set elements with one implementation are one element; if both are active, planning fails | Bindings with one key, kind, tags and stateless implementation are one binding, wherever they are written; a reference is identified by its target. Two element bindings with one implementation and different tags are two elements, and both are members where both apply | Rust tells functions apart by type; see below |
| 4 | Modifications are applied in an unspecified order | In declaration order | Determinism |
| 5 | A modification without a definition is planned into a degenerate chain | A planning error | The upstream result refers to itself |
| 6 | Cycles are resolved with proxies | A planning error | A component is an `Arc` that exists only once its constructor has returned; nothing can stand in for it before |
| 7 | The choices of an axis are those that tags mention | Declared with the axis: the variants of the enumeration | A choice nobody mentions is still a configuration |
| 8 | The verifier checks each axis on its own | Exact: the verdict of planning under every permitted complete activation | The first two modules of the table under "The upstream verifier" |
| 9 | A shadowed binding is a verification failure; so is a binding on an axis that is not saturated | One notion: a binding that is never selected although it could be | Both upstream checks approximate it |

Row 3 in detail. A function item and a closure whose captures have no size (one that captures
nothing, for instance) have a type of their own and no state, so such an implementation is
identified by its type: a module that a function builds is the same bindings however often the
function is called, and two modules that include it have each binding once. A closure that
captures something of non-zero size, a value given with `from_value` and a function pointer are
identified by their instance. Tags, the name of the key, annotations and named parameters are part
of a binding; where it was written is not.

```rust
    // one function written twice is one binding, so nothing conflicts
    let twice = module![
        make::<Chosen>().from(the_default),
        make::<Chosen>().from(the_default)
    ];
    assert_eq!(twice.bindings().len(), 1);
    assert_eq!(outcome(&twice, ()), "default");

    // a function pointer, like a closure with state and a value, is identified by its instance
    let pointer: fn() -> Chosen = the_default;
    let pointers = module![
        make::<Chosen>().from(pointer),
        make::<Chosen>().from(pointer)
    ];
    assert_eq!(outcome(&pointers, ()), "conflicting bindings");

    // one implementation with the same tags is one element; with other tags, another element
    let elements = module![
        many::<Check>().add(always).add(always),
        many::<Check>().add(always).tagged(Repo::Prod),
    ];
    assert_eq!(members(&elements, Repo::Dummy), Ok(vec!["always"]));
    assert_eq!(members(&elements, Repo::Prod), Ok(vec!["always", "always"]));
```

The upstream side of row 3 is Gore's statement. No recorded corpus has elements that share an
implementation, so it was not replayed here.

## Differences from Gore

The solver is Gore's and answers as Gore's does (see "Conformance"). The definitions around it
differ:

- **Binding identity.** Gore identifies a binding by its definition, because Go functions cannot
  be compared: a function that builds a module gives new bindings on every call, and every element
  binding is an element. Here bindings follow upstream where the implementation has no state (row
  3 above), so shared modules need not be kept in a single value.
- **Axes.** Gore identifies an axis by its name, and two declarations with one name must list the
  same choices. Here an axis is identified by its Rust type, its choices are its variants, and two
  axis types with one name in one module are a definition error.
- **Weak references are recorded.** Gore checks them only against its own tests and exhaustive
  planning; here a second corpus of upstream answers covers them in acyclic modules.

