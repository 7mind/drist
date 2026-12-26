//! The gates: verification against planning under every activation, and provisioning with a
//! failure injected at every operation.

use std::future::Future;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::pin::pin;
use std::sync::{Arc, Once};
use std::task::{Context, Poll, Waker};

use super::rig::{
    Failure, INJECTED_PANIC, Injected, InjectedRelease, Rig, complete_activations, holds_resource,
    label, rig_module,
};
use crate::axis::{Activation, Choice};
use crate::binding::Binding;
use crate::component::unerase;
use crate::error::{Error, ProvisioningError, ProvisioningFailure, ReleaseErrors, ReleaseFailure};
use crate::locator::Locator;
use crate::plan::{Plan, StepKind};
use crate::planner::Roots;
use crate::produce::Injector;
use crate::set::Set;
use crate::solver::tests::conformance::{GenOptions, generate};
use crate::solver::tests::support::Rng;
use crate::verify::Verify;

const SHAPE: GenOptions = GenOptions {
    sets: true,
    mutators: true,
    max_keys: 7,
    max_axes: 3,
};

/// Verifies random modules and compares the report with planning under every complete activation
/// that the exclusions permit: the report has no failure exactly if no plan fails, every
/// counterexample fails planning in the way its failure says, and no binding reported as unused
/// is in any plan. Neither verification nor planning runs a provider.
#[test]
fn verification_agrees_with_planning_under_every_activation() {
    const MODULES: usize = 1500;
    let mut random = Rng::new(77);
    let injector = Injector::new();
    let (mut failing, mut with_exclusions, mut counterexamples, mut unused) = (0, 0, 0, 0);
    for i in 0..MODULES {
        let model = generate(&mut random, &format!("m{i}"), &SHAPE);
        let rig = Rig::new();
        let rigged = rig_module(&model, &rig, false);
        let roots = Roots::keys_of(rigged.roots.clone());
        let axes = rigged.module.axes();

        let mut options = Verify::new();
        let mut exclusions: Vec<Vec<Choice>> = Vec::new();
        if i % 2 == 1 {
            for _ in 0..random.intn(3) {
                let mut conjunction = Vec::new();
                for axis in &axes {
                    if random.chance(0.5) {
                        let names = axis.choices();
                        conjunction.push(
                            axis.choice(names[random.intn(names.len())])
                                .expect("a choice of the axis"),
                        );
                    }
                }
                if !conjunction.is_empty() {
                    options = options.exclude(conjunction.clone());
                    exclusions.push(conjunction);
                }
            }
        }
        if !exclusions.is_empty() {
            with_exclusions += 1;
        }
        let report = injector.verify_with(&rigged.module, &roots, &options);
        assert!(
            report.invalid.is_empty() && !report.incomplete,
            "model {i}: {report}"
        );

        let permitted = |activation: &Activation| {
            !exclusions
                .iter()
                .any(|conjunction| conjunction.iter().all(|c| activation.choices().contains(c)))
        };
        let mut any_fails = false;
        let mut in_plans: Vec<Binding> = Vec::new();
        for activation in complete_activations(&axes) {
            if !permitted(&activation) {
                continue;
            }
            match injector.plan(&rigged.module, &activation, &roots) {
                Ok(plan) => plan
                    .steps()
                    .iter()
                    .for_each(|step| in_plans.extend(step.bindings().cloned())),
                Err(Error::Planning(_)) => any_fails = true,
                Err(other) => panic!("model {i}: {other}"),
            }
        }
        assert_eq!(
            report.failures.is_empty(),
            !any_fails,
            "model {i}: {} failures reported, planning fails somewhere: {any_fails}\n{report}\n{}",
            report.failures.len(),
            model.protocol()
        );
        if any_fails {
            failing += 1;
        }
        for failure in &report.failures {
            counterexamples += 1;
            let example = &failure.counterexample;
            assert!(
                example.choices().len() == axes.len() && permitted(example),
                "model {i}: the counterexample {example} is not a complete permitted activation"
            );
            let Err(Error::Planning(error)) = injector.plan(&rigged.module, example, &roots) else {
                panic!(
                    "model {i}: planning succeeds under the counterexample {example} of\n{failure}"
                );
            };
            let issue = &failure.issue;
            assert!(
                error.issues.iter().any(|found| found.kind == issue.kind
                    && found.key == issue.key
                    && found.path == issue.path),
                "model {i}: under {example} planning reports\n{error}\nand not\n{failure}"
            );
        }
        for binding in &report.unused {
            unused += 1;
            assert!(
                !in_plans
                    .iter()
                    .any(|planned| Arc::ptr_eq(&planned.0, &binding.0)),
                "model {i}: {} is reported as unused and is part of a plan",
                label(binding)
            );
        }
        assert_eq!(
            rig.ops(),
            0,
            "model {i}: verification or planning ran a provider"
        );
    }
    println!(
        "{MODULES} modules: {failing} fail somewhere, {with_exclusions} with exclusions, \
         {counterexamples} counterexamples replayed, {unused} unused bindings"
    );
    assert!(
        failing >= MODULES / 4 && counterexamples >= MODULES / 4 && unused >= MODULES / 10,
        "the test lost its subject"
    );
}

/// Polls a future of the rig to its end. Such a future is ready to be polled again at once.
fn block_on<F: Future>(future: F) -> F::Output {
    let mut future = pin!(future);
    let mut context = Context::from_waker(Waker::noop());
    loop {
        if let Poll::Ready(output) = future.as_mut().poll(&mut context) {
            return output;
        }
    }
}

fn produce(
    injector: &Injector,
    plan: &Plan,
    asynchronous: bool,
) -> Result<Locator, ProvisioningError> {
    if asynchronous {
        block_on(injector.produce_async(plan))
    } else {
        injector.produce(plan)
    }
}

fn close(locator: Locator, asynchronous: bool) -> Result<(), ReleaseErrors> {
    if asynchronous {
        block_on(locator.close_async())
    } else {
        locator.close()
    }
}

/// Separates the acquisitions from the releases, which must all come after them.
fn split(events: &[String]) -> (Vec<String>, Vec<String>) {
    let (mut acquired, mut released) = (Vec::new(), Vec::new());
    for event in events {
        let id = event[4..].to_string();
        if event.starts_with("rel ") {
            released.push(id);
        } else {
            assert!(
                event.starts_with("acq ") && released.is_empty(),
                "an acquisition after a release: {events:?}"
            );
            acquired.push(id);
        }
    }
    (acquired, released)
}

fn resources_reversed(ids: &[String]) -> Vec<String> {
    ids.iter()
        .rev()
        .filter(|id| holds_resource(id))
        .cloned()
        .collect()
}

/// Keeps the injected panics, thousands of them, out of the output of the tests.
fn silence_injected_panics() {
    static ONCE: Once = Once::new();
    ONCE.call_once(|| {
        let default = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |info| {
            if info.payload().downcast_ref::<String>().map(String::as_str) != Some(INJECTED_PANIC) {
                default(info);
            }
        }));
    });
}

/// The gate of provisioning. For random modules and every complete activation under which they
/// can be planned, every invocation of a provider is made to fail in turn, by an error and by a
/// panic. Each time everything that was acquired before the failure, and nothing else, must be
/// released, in the reverse order of acquisition, and nothing may run after the failure. The
/// same is checked for closing a locator, with a release that fails.
fn a_failure_at_every_operation(asynchronous: bool) {
    const MODELS: usize = 400;
    silence_injected_panics();
    let mut random = Rng::new(5);
    let injector = Injector::new();
    let (mut plans, mut failures, mut with_release) = (0, 0, 0);
    for i in 0..MODELS {
        let model = generate(&mut random, &format!("m{i}"), &SHAPE);
        let rig = Rig::new();
        let rigged = rig_module(&model, &rig, asynchronous);
        let roots = Roots::keys_of(rigged.roots.clone());
        for activation in complete_activations(&rigged.module.axes()) {
            let Ok(plan) = injector.plan(&rigged.module, &activation, &roots) else {
                continue; // not every generated module can be planned under every activation
            };
            assert_eq!(
                plan.is_async(),
                asynchronous && plan.steps().iter().any(|s| s.bindings().next().is_some())
            );
            plans += 1;
            let context = format!("model {i} under {activation}");

            // no failure: what the plan says is what is made, in its order
            rig.start(None, Failure::None, None);
            let locator = produce(&injector, &plan, asynchronous)
                .unwrap_or_else(|error| panic!("{context}: {error}"));
            let (all, released) = split(&rig.events());
            assert!(
                released.is_empty(),
                "{context}: released before the locator was closed"
            );
            let mut planned: Vec<String> = Vec::new();
            for step in plan.steps() {
                let want: Vec<&str> = step.bindings().map(label).collect();
                planned.extend(want.iter().map(|id| id.to_string()));
                // the component is what the plan says: the binding, then its modifications in
                // order; for a set, its elements in order
                let component = locator
                    .lookup(step.key())
                    .unwrap_or_else(|error| panic!("{context}: {error}"));
                match step.kind() {
                    StepKind::Set => {
                        let set = unerase::<Set<String>>(&component);
                        let got: Vec<&str> = set.iter().map(|element| element.as_str()).collect();
                        assert_eq!(got, want, "{context}: the set {}", step.key());
                    }
                    StepKind::Make => {
                        assert_eq!(
                            **unerase::<String>(&component),
                            want.join("+"),
                            "{context}: {}",
                            step.key()
                        );
                    }
                    other => panic!("{context}: a step of the kind {other}"),
                }
            }
            assert_eq!(
                all, planned,
                "{context}: what ran is not what the plan lists"
            );
            let total = rig.ops();
            let held = resources_reversed(&all);
            let fail_release = (!held.is_empty()).then(|| held[random.intn(held.len())].clone());
            if fail_release.is_some() {
                with_release += 1;
            }
            rig.fail_release(fail_release.as_deref());
            rig.clear_events();
            let closed = close(locator, asynchronous);
            let (_, released) = split(&rig.events());
            assert_eq!(
                released, held,
                "{context}: closing released something else than what was acquired"
            );
            match (&fail_release, closed) {
                (None, Ok(())) => {}
                (Some(id), Err(errors)) => {
                    let bind = model
                        .binds
                        .iter()
                        .find(|bind| bind.id == *id)
                        .expect("the id of a binding");
                    assert_eq!(errors.0.len(), 1, "{context}: {errors}");
                    assert_eq!(
                        errors.0[0].key,
                        rigged.key(&bind.key),
                        "{context}: {errors}"
                    );
                    assert!(
                        matches!(&errors.0[0].failure, ReleaseFailure::Failed(cause) if cause.is::<InjectedRelease>()),
                        "{context}: {errors}"
                    );
                }
                (expected, closed) => {
                    panic!("{context}: the release of {expected:?} was to fail: {closed:?}")
                }
            }

            // a failure at every operation
            for fail_at in 0..total {
                for mode in [Failure::Error, Failure::Panic] {
                    failures += 1;
                    let context = format!("{context}, {mode:?} at {fail_at}");
                    rig.start(Some(fail_at), mode, fail_release.as_deref());
                    let outcome =
                        catch_unwind(AssertUnwindSafe(|| produce(&injector, &plan, asynchronous)));
                    let (acquired, released) = split(&rig.events());
                    assert_eq!(
                        acquired,
                        all[..fail_at],
                        "{context}: what ran before the failure"
                    );
                    assert_eq!(
                        released,
                        resources_reversed(&acquired),
                        "{context}: what was released"
                    );
                    assert_eq!(
                        rig.ops(),
                        fail_at + 1,
                        "{context}: something ran after the failure"
                    );
                    let failed_release = fail_release
                        .as_ref()
                        .is_some_and(|id| released.contains(id));
                    match (mode, outcome) {
                        (Failure::Error, Ok(Err(error))) => {
                            let ProvisioningFailure::Constructor { cause, binding, .. } =
                                &error.failure
                            else {
                                panic!("{context}: {error}");
                            };
                            assert!(cause.is::<Injected>(), "{context}: {error}");
                            assert_eq!(
                                label(binding),
                                all[fail_at],
                                "{context}: the binding that failed"
                            );
                            assert_eq!(
                                !error.cleanup.is_empty(),
                                failed_release,
                                "{context}: {error}"
                            );
                        }
                        (Failure::Panic, Err(panic)) => {
                            let message = panic.downcast_ref::<String>().map(String::as_str);
                            assert_eq!(message, Some(INJECTED_PANIC), "{context}: another panic");
                        }
                        (_, Ok(Ok(_))) => panic!("{context}: a locator was produced"),
                        (_, Ok(Err(error))) => panic!("{context}: {error}"),
                        (_, Err(_)) => panic!("{context}: a panic"),
                    }
                }
            }
        }
    }
    println!(
        "{plans} plans, {failures} injected failures, {with_release} plans with a failing release"
    );
    assert!(
        plans >= 300 && failures >= 2000,
        "the test lost its subject: {plans} plans, {failures} failures"
    );
}

#[test]
fn a_failure_at_every_operation_releases_what_was_acquired() {
    a_failure_at_every_operation(false);
}

#[test]
fn a_failure_at_every_asynchronous_operation_releases_what_was_acquired() {
    a_failure_at_every_operation(true);
}

/// The futures of the asynchronous calls can move between the threads of a runtime.
#[test]
fn the_asynchronous_calls_are_send() {
    fn send<T: Send>(_: &T) {}
    let injector = Injector::new();
    let module = crate::module![crate::make::<String>().from(|| async { String::new() })];
    let plan = injector
        .plan(&module, (), Roots::of::<String>())
        .expect("a plan");
    send(&injector.produce_async(&plan));
    send(&injector.run_async(&module, (), |text: Arc<String>| async move { text.len() }));
    let locator = block_on(injector.produce_async(&plan)).expect("a locator");
    send(&locator.close_async());
}
