//! How long planning, producing, closing and verifying take on generated modules of a few sizes.
//!
//! Run it with `cargo run --release --example bench`. Every number is a single run.
//!
//! A module has `keys` named components of one type. Every key but the last depends on the next
//! one and on one more key a little further on, so the first key, the root, needs all of them.
//! Three keys in ten have a binding per choice of one axis instead of one untagged binding, so
//! that every complete activation gives a plan and verification has nothing to stop early on.

use std::time::{Duration, Instant};

use drist::{Activation, Axis, Choice, Injector, Module, Roots, make};

/// The component of every key.
struct Node;

fn node() -> Node {
    Node
}

/// An axis with three choices. Every `N` is an axis of its own, named by `AXIS_NAMES[N]`.
#[derive(Clone, Copy)]
struct Ax<const N: usize>(usize);

const AXIS_NAMES: [&str; 12] = [
    "a0", "a1", "a2", "a3", "a4", "a5", "a6", "a7", "a8", "a9", "a10", "a11",
];
const CHOICES: [&str; 3] = ["x", "y", "z"];

impl<const N: usize> Axis for Ax<N> {
    const NAME: &'static str = AXIS_NAMES[N];
    const CHOICES: &'static [&'static str] = &CHOICES;
    fn index(self) -> usize {
        self.0
    }
}

/// The choice `choice` of axis number `axis`.
fn choice(axis: usize, choice: usize) -> Choice {
    match axis {
        0 => Choice::of(Ax::<0>(choice)),
        1 => Choice::of(Ax::<1>(choice)),
        2 => Choice::of(Ax::<2>(choice)),
        3 => Choice::of(Ax::<3>(choice)),
        4 => Choice::of(Ax::<4>(choice)),
        5 => Choice::of(Ax::<5>(choice)),
        6 => Choice::of(Ax::<6>(choice)),
        7 => Choice::of(Ax::<7>(choice)),
        8 => Choice::of(Ax::<8>(choice)),
        9 => Choice::of(Ax::<9>(choice)),
        10 => Choice::of(Ax::<10>(choice)),
        11 => Choice::of(Ax::<11>(choice)),
        _ => unreachable!("the bench declares {} axes", AXIS_NAMES.len()),
    }
}

/// SplitMix64: enough randomness to shape a module, and the same module on every run.
struct Rng(u64);

impl Rng {
    fn next(&mut self) -> u64 {
        self.0 = self.0.wrapping_add(0x9e37_79b9_7f4a_7c15);
        let mut z = self.0;
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^ (z >> 31)
    }

    fn below(&mut self, bound: usize) -> usize {
        (self.next() % bound as u64) as usize
    }
}

const SEED: u64 = 1;
/// How far ahead the second dependency of a key may be.
const REACH: usize = 40;
/// Out of ten keys, how many have a binding per choice of an axis.
const FORKING_IN_TEN: usize = 3;

fn name(key: usize) -> String {
    format!("k{key}")
}

fn generate(keys: usize, axes: usize) -> Module {
    let mut rng = Rng(SEED);
    let mut module = Module::new();
    for key in 0..keys {
        let mut deps = Vec::new();
        if key + 1 < keys {
            deps.push(key + 1);
            deps.push(key + 1 + rng.below((keys - key - 1).min(REACH)));
        }
        let bind = |tags: Vec<Choice>| {
            let mut bound = make::<Node>().named(name(key)).tagged(tags).from(node);
            for &dep in &deps {
                bound = bound.add_dependency_named::<Node>(name(dep));
            }
            bound
        };
        if rng.below(10) < FORKING_IN_TEN {
            let axis = rng.below(axes);
            for c in 0..CHOICES.len() {
                module = module.with(bind(vec![choice(axis, c)]));
            }
        } else {
            module = module.with(bind(Vec::new()));
        }
    }
    module
}

struct Case {
    keys: usize,
    axes: usize,
}

const CASES: [Case; 2] = [
    Case {
        keys: 1000,
        axes: 8,
    },
    Case {
        keys: 10_000,
        axes: 12,
    },
];

fn timed<T>(work: impl FnOnce() -> T) -> (T, Duration) {
    let start = Instant::now();
    let out = work();
    (out, start.elapsed())
}

/// `12345` as `12,345`.
fn grouped(n: usize) -> String {
    let digits = n.to_string();
    let groups: Vec<&str> = digits
        .as_bytes()
        .rchunks(3)
        .rev()
        .map(|group| std::str::from_utf8(group).expect("digits are ASCII"))
        .collect();
    groups.join(",")
}

fn shown(d: Duration) -> String {
    let micros = d.as_secs_f64() * 1e6;
    if micros < 1000.0 {
        format!("{micros:.0} µs")
    } else if micros < 1e6 {
        format!("{:.1} ms", micros / 1e3)
    } else {
        format!("{:.2} s", micros / 1e6)
    }
}

fn main() {
    let injector = Injector::new();
    println!(
        "{:<10} {:>7} {:>9} {:>12} {:>10}  what",
        "operation", "keys", "bindings", "activations", "time"
    );
    for case in &CASES {
        let (module, built) = timed(|| generate(case.keys, case.axes));
        let bindings = module.bindings().len();
        let activations = CHOICES.len().pow(case.axes as u32);
        let roots = Roots::named::<Node>(name(0));
        let first_choices =
            Activation::of((0..case.axes).map(|a| choice(a, 0)).collect::<Vec<_>>());

        let row = |operation: &str, took: Duration, what: String| {
            println!(
                "{:<10} {:>7} {:>9} {:>12} {:>10}  {what}",
                operation,
                grouped(case.keys),
                grouped(bindings),
                grouped(activations),
                shown(took),
            );
        };

        row("build", built, format!("{} axes of 3 choices", case.axes));

        let (plan, took) = timed(|| injector.plan(&module, &first_choices, &roots));
        let plan = plan.expect("every complete activation gives a plan");
        row(
            "plan",
            took,
            format!("{} steps", grouped(plan.steps().len())),
        );

        let (locator, took) = timed(|| injector.produce(&plan));
        let locator = locator.expect("the constructors cannot fail");
        row(
            "produce",
            took,
            format!("{} components", grouped(locator.keys().len())),
        );

        let (closed, took) = timed(|| locator.close());
        closed.expect("nothing to release can fail");
        row("close", took, String::new());

        let (report, took) = timed(|| injector.verify(&module, &roots));
        assert!(report.ok(), "{report}");
        row(
            "verify",
            took,
            format!("{} pairs examined", grouped(report.examined)),
        );
    }
}
