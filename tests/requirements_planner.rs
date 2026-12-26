//! Requirements of plans that no other test held: the place of a step, and which plans report a
//! binding selected on an open axis.

use drist::{Activation, Axis, DIKey, Injector, Roots, Subcontext, make, make_subcontext, module};

#[derive(Clone, Copy)]
enum Mode {
    Fast,
    Slow,
}

impl Axis for Mode {
    const NAME: &'static str = "mode";
    const CHOICES: &'static [&'static str] = &["fast", "slow"];
    fn index(self) -> usize {
        self as usize
    }
}

struct First;
struct Second;

#[test]
fn a_step_takes_the_place_of_the_selected_binding() {
    let app = module![
        make::<First>().tagged(Mode::Fast).from(|| First),
        make::<Second>().from(|| Second),
        make::<First>().from(|| First),
    ];
    let roots = Roots::of::<First>().and::<Second>();
    let order = |activation: Activation| -> Vec<DIKey> {
        let plan = Injector::new()
            .plan(&app, activation, roots.clone())
            .expect("the module plans");
        plan.steps().iter().map(|step| step.key().clone()).collect()
    };
    // the default of First is defined after Second, the binding for fast before it
    assert_eq!(
        order(Activation::of(Mode::Slow)),
        [DIKey::of::<Second>(), DIKey::of::<First>()]
    );
    assert_eq!(
        order(Activation::of(Mode::Fast)),
        [DIKey::of::<First>(), DIKey::of::<Second>()]
    );
}

#[test]
fn a_binding_of_a_subcontext_selected_on_an_open_axis_is_reported_by_its_plan_and_the_one_around_it()
 {
    let per_run = module![make::<First>().tagged(Mode::Fast).from(|| First)];
    let app = module![make_subcontext::<First>(per_run)];
    let plan = Injector::new()
        .plan(&app, (), Roots::of::<Subcontext<First>>())
        .expect("the module plans");
    let subplan = plan
        .step(&DIKey::of::<Subcontext<First>>())
        .and_then(|step| step.subplan())
        .expect("the step of the subcontext has the plan of a run");
    assert_eq!(subplan.undetermined().len(), 1, "{subplan}");
    // and by the plan that holds it: completing the activation can change what a run makes
    assert_eq!(plan.undetermined(), subplan.undetermined(), "{plan}");
}

#[test]
fn the_plan_of_a_run_does_not_report_the_undetermined_bindings_of_the_module_around_it() {
    let per_run = module![make::<First>().tagged(Mode::Fast).from(|| First)];
    let app = module![
        make_subcontext::<First>(per_run),
        make::<Second>().tagged(Mode::Fast).from(|| Second),
    ];
    let plan = Injector::new()
        .plan(&app, (), Roots::of::<Subcontext<First>>().and::<Second>())
        .expect("the module plans");
    assert_eq!(plan.undetermined().len(), 2, "{plan}");
    let subplan = plan
        .step(&DIKey::of::<Subcontext<First>>())
        .and_then(|step| step.subplan())
        .expect("the step of the subcontext has the plan of a run");
    let keys: Vec<&DIKey> = subplan.undetermined().iter().map(|b| b.key()).collect();
    assert_eq!(keys, [&DIKey::of::<First>()], "{subplan}");
}
