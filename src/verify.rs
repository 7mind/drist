//! Verification: whether every activation gives a plan.

use std::fmt;
use std::sync::Arc;

use crate::axis::{Activation, Choice, IntoChoices, unique_choices};
use crate::binding::Binding;
use crate::error::{DefinitionError, DefinitionErrors, Error};
use crate::issue::Issue;
use crate::key::DIKey;
use crate::module::Module;
use crate::planner::{CompiledModule, compile, validated_space};
use crate::solver;

/// The options of [`Injector::verify_with`](crate::Injector::verify_with).
///
/// ```
/// # use drist::{Axis, Verify};
/// # #[derive(Clone, Copy, Axis)] enum Repo { Prod, Dummy }
/// # #[derive(Clone, Copy, Axis)] enum World { Real, Mock }
/// # struct Stdout;
/// let options = Verify::new()
///     .exclude((Repo::Dummy, World::Real))   // a combination that is not supported
///     .provided::<Stdout>();                 // comes from outside
/// # let _ = options;
/// ```
#[derive(Clone, Debug, Default)]
pub struct Verify {
    exclusions: Vec<Vec<Choice>>,
    provided: Vec<DIKey>,
    budget: Option<usize>,
    allow_unused: bool,
}

impl Verify {
    /// The default options: nothing excluded, nothing provided, the default budget, and unused
    /// bindings fail verification.
    pub fn new() -> Verify {
        Verify::default()
    }

    /// Forbids a combination of choices: activations that have all of them are not verified.
    /// Each call forbids one combination, so `exclude((Repo::Dummy, World::Real))` forbids the
    /// dummy repository together with the real world, and leaves both choices permitted
    /// otherwise. To forbid a choice altogether, exclude it alone.
    pub fn exclude(mut self, conjunction: impl IntoChoices) -> Verify {
        self.exclusions.push(conjunction.into_choices());
        self
    }

    /// Names the unnamed key of `T` as one that the surroundings will supply when the module is
    /// used, in addition to what the parent locator of the injector has. A provided key that
    /// nothing binds is not missing.
    pub fn provided<T: ?Sized + 'static>(self) -> Verify {
        self.provided_key(DIKey::of::<T>())
    }

    /// Names the named key of `T` as provided; see [`Verify::provided`].
    pub fn provided_named<T: ?Sized + 'static>(self, name: impl Into<Arc<str>>) -> Verify {
        self.provided_key(DIKey::named::<T>(name))
    }

    /// Names a key as provided; see [`Verify::provided`].
    pub fn provided_key(mut self, key: DIKey) -> Verify {
        self.provided.push(key);
        self
    }

    /// Bounds the work of verification: the number of pairs of a key and a partial activation
    /// it examines. When the budget is exhausted the report is incomplete, which is not a
    /// success. The default suffices for modules of thousands of keys over tens of axes.
    pub fn budget(mut self, pairs: usize) -> Verify {
        self.budget = Some(pairs);
        self
    }

    /// Keeps bindings that no permitted activation ever selects from failing verification. They
    /// are still listed in the report.
    pub fn allow_unused(mut self) -> Verify {
        self.allow_unused = true;
        self
    }
}

/// A defect of the dependency graph together with the activations under which it shows.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Failure {
    /// The defect, as planning reports it under the counterexample.
    pub issue: Issue,
    /// The part of the activation that causes the failure: it has a choice only on the axes
    /// that matter. Every permitted activation that agrees with it fails.
    pub under: Activation,
    /// One complete activation, permitted by the exclusions, under which planning the roots
    /// fails with this issue.
    pub counterexample: Activation,
    /// The number of partial activations under which the defect was found. `under` is the first
    /// of them; when there are more, correcting the defect there can leave it elsewhere.
    pub regions: usize,
}

impl fmt::Display for Failure {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}\n    under: {}", self.issue, self.under)?;
        if self.regions > 1 {
            write!(f, " (and under {} more)", self.regions - 1)?;
        }
        write!(f, "\n    counterexample: {}", self.counterexample)
    }
}

/// The outcome of a verification.
///
/// It prints as a verdict line, then every failure and every unused binding:
///
/// ```text
/// verification failed: 1 failure, 0 unused bindings
///
/// missing binding: Config
///     path: Service -> dyn Repository -> Config
///     needed by:
///         make dyn Repository {repo:prod} := Postgres::connect(&Config) (src/main.rs:45)
///     under: repo:prod
///     counterexample: repo:prod
/// ```
#[derive(Clone, Debug)]
pub struct Report {
    /// Why verification could not run: mistakes in definitions, as
    /// [`Module::validate`](crate::Module::validate) reports them, or unusable options. Empty
    /// when verification ran.
    pub invalid: Vec<DefinitionError>,
    /// The defects found, each once, with a counterexample.
    pub failures: Vec<Failure>,
    /// The bindings that no permitted activation selects although they could apply: a default
    /// that more specific bindings always override, or a binding whose condition never holds
    /// where its key is needed. Bindings of keys the roots never need are not looked at; weak
    /// elements, bindings whose condition the exclusions forbid, and bindings named in a
    /// failure are left out. Unless unused bindings were allowed, one makes the report fail.
    pub unused: Vec<Binding>,
    /// Set when the budget was exhausted. Nothing is proved then, whatever the other fields
    /// say.
    pub incomplete: bool,
    /// The number of pairs of a key and a partial activation that were examined.
    pub examined: usize,
    unused_allowed: bool,
}

impl Report {
    /// Whether every permitted activation gives a valid plan for the roots: verification ran to
    /// the end, found no failure and, unless unused bindings were allowed, no unused binding.
    pub fn ok(&self) -> bool {
        self.invalid.is_empty()
            && !self.incomplete
            && self.failures.is_empty()
            && (self.unused_allowed || self.unused.is_empty())
    }

    /// `Ok` when the report is [`ok`](Report::ok), the definition errors when verification
    /// could not run, and otherwise an [`Error::Verification`] that carries the report. In a
    /// test, one line checks every assembly of an application:
    ///
    /// ```
    /// # use drist::{make, module, Injector, Roots};
    /// # struct Service;
    /// # let app = module![make::<Service>().from(|| Service)];
    /// Injector::new().verify(&app, Roots::of::<Service>()).into_result()?;
    /// # Ok::<(), drist::Error>(())
    /// ```
    pub fn into_result(self) -> Result<(), Error> {
        if self.ok() {
            Ok(())
        } else if !self.invalid.is_empty() {
            Err(Error::Definition(DefinitionErrors(self.invalid)))
        } else {
            Err(Error::Verification(Box::new(self)))
        }
    }

    pub(crate) fn refused(invalid: Vec<DefinitionError>, options: &Verify) -> Report {
        Report {
            invalid,
            failures: Vec::new(),
            unused: Vec::new(),
            incomplete: false,
            examined: 0,
            unused_allowed: options.allow_unused,
        }
    }
}

fn plural(count: usize, noun: &str) -> String {
    if count == 1 {
        format!("1 {noun}")
    } else {
        format!("{count} {noun}s")
    }
}

impl fmt::Display for Report {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        if !self.invalid.is_empty() {
            return write!(
                f,
                "verification did not run: {}",
                DefinitionErrors(self.invalid.clone())
            );
        }
        if self.incomplete {
            write!(
                f,
                "verification is incomplete: the budget was exhausted after {} pairs of a key and a partial activation; nothing is proved",
                self.examined
            )?;
        } else if self.ok() {
            write!(
                f,
                "verification passed: every permitted activation gives a plan ({} pairs of a key and a partial activation examined)",
                self.examined
            )?;
        } else {
            write!(
                f,
                "verification failed: {}, {}",
                plural(self.failures.len(), "failure"),
                plural(self.unused.len(), "unused binding")
            )?;
        }
        for failure in &self.failures {
            write!(f, "\n\n{failure}")?;
        }
        if !self.unused.is_empty() {
            f.write_str("\n\nnever selected under any permitted activation:")?;
            for binding in &self.unused {
                write!(f, "\n    {binding}")?;
            }
        }
        Ok(())
    }
}

fn option_error(message: String) -> DefinitionError {
    DefinitionError {
        key: None,
        origin: None,
        message,
    }
}

/// Verifies the roots of a module; `outside` tells which keys the parent locator has.
pub(crate) fn verify(
    module: &Module,
    roots: &[DIKey],
    options: &Verify,
    outside: &dyn Fn(&DIKey) -> bool,
) -> Report {
    let conjunctions: Vec<&[Choice]> = options.exclusions.iter().map(Vec::as_slice).collect();
    let (space, mut invalid) = match validated_space(module, &conjunctions) {
        Ok(space) => (Some(space), Vec::new()),
        Err(DefinitionErrors(errors)) => (None, errors),
    };
    for (i, conjunction) in options.exclusions.iter().enumerate() {
        if conjunction.is_empty() {
            invalid.push(option_error(format!(
                "exclusion {i} has no choices: it would forbid every activation"
            )));
        }
    }
    if roots.is_empty() {
        invalid.push(option_error(
            "verification needs at least one root".to_string(),
        ));
    }
    if options.budget == Some(0) {
        invalid.push(option_error("the budget must be positive".to_string()));
    }
    let Some(space) = space.filter(|_| invalid.is_empty()) else {
        return Report::refused(invalid, options);
    };

    let provided = |key: &DIKey| options.provided.contains(key) || outside(key);
    let compiled = compile(module, roots, &space, &provided);
    let excluded = options
        .exclusions
        .iter()
        .map(|conjunction| {
            unique_choices(conjunction)
                .iter()
                .map(|choice| solver::Point {
                    axis: space
                        .index_of(&choice.axis())
                        .expect("invariant: the axis of a validated choice is in the axis space"),
                    choice: choice.index(),
                })
                .collect()
        })
        .collect();
    let solver_options = solver::VerifyOptions {
        excluded,
        budget: options.budget.unwrap_or(0),
        keep_all_findings: false,
    };
    let verdict = compiled
        .solver
        .verify(&solver_options)
        .unwrap_or_else(|error| {
            panic!("drist: internal error: the planner built invalid exclusions: {error}")
        });

    let failures = verdict
        .findings
        .iter()
        .map(|finding| Failure {
            issue: counterexample_issue(&compiled, finding),
            under: compiled.activation_of(&finding.cube),
            counterexample: compiled.activation_of(&finding.example),
            regions: finding.regions,
        })
        .collect();
    // A module can serve several subcontexts, and a function that builds a module can be called
    // for each of them: the same definition is then in the problem several times. It is unused
    // if it is selected in none of its places, and it is not listed when a failure names it.
    let of = |indices: &mut dyn Iterator<Item = usize>| -> Vec<&Binding> {
        indices.map(|index| &compiled.bindings[index]).collect()
    };
    let named = of(&mut verdict
        .findings
        .iter()
        .flat_map(|f| f.issue.bindings.iter().copied()));
    let used = of(&mut verdict
        .used
        .iter()
        .enumerate()
        .filter(|(_, used)| **used)
        .map(|(index, _)| index));
    let mut unused: Vec<Binding> = Vec::new();
    for &index in &verdict.unused {
        let binding = &compiled.bindings[index];
        let known = named.iter().chain(&used).any(|other| *other == binding);
        if !known && !unused.contains(binding) {
            unused.push(binding.clone());
        }
    }
    Report {
        invalid: Vec::new(),
        failures,
        unused,
        incomplete: verdict.incomplete,
        examined: verdict.examined,
        unused_allowed: options.allow_unused,
    }
}

/// Whether two lists of keys are the same cycle, possibly starting at different keys.
fn same_cycle(a: &[usize], b: &[usize]) -> bool {
    a.len() == b.len()
        && (a.is_empty() || (0..a.len()).any(|shift| a[shift..].iter().chain(&a[..shift]).eq(b)))
}

/// Plans under the example of a finding and returns the issue as planning reports it there,
/// with the path from a root and the bindings concerned.
fn counterexample_issue(compiled: &CompiledModule, finding: &solver::Finding) -> Issue {
    let solution = compiled
        .solver
        .solve(&finding.example)
        .unwrap_or_else(|error| {
            panic!("drist: internal error: the verifier gave an invalid example: {error}")
        });
    for issue in &solution.issues {
        if issue.kind != finding.issue.kind {
            continue;
        }
        let same = if issue.kind == solver::IssueKind::Cycle {
            // planning may close the same circle at another key
            same_cycle(&issue.cycle, &finding.issue.cycle)
        } else {
            issue.key == finding.issue.key && issue.bindings == finding.issue.bindings
        };
        if same {
            return compiled.issue(&solution, issue);
        }
    }
    if finding.issue.kind == solver::IssueKind::Cycle {
        // planning met another circle first and did not walk this one
        return compiled.issue(&solution, &finding.issue);
    }
    // not reached if the verifier is right: planning under its example fails as it says
    panic!(
        "drist: internal error: planning under the counterexample of a finding does not show it: {:?} at {}",
        finding.issue.kind,
        compiled.key_of(finding.issue.key)
    );
}
