"""The fixed list of deliberate defects that run.py applies, one at a time.

Every entry removes one behaviour that the specification states: Gore's activation semantics
(docs/activation-semantics.md of Gore, which drist's solver transcribes), the rustdoc of the
public items of drist, and the facts decided while drist was written. The comment above an entry
cites the sentence. A changed wording, default, name or message is never an entry.

An entry names the cargo test invocations that should notice it, narrowest first: `tests` is a
list of argument lists for `cargo test`, tried in order until one kills the entry.

The entries of the groups `solver` and `cli` marked "Gore" transliterate the mutants of the
solver and of the command-line parser of Gore (internal/tools/mutate/mutants.go, MIT licence,
Copyright (c) 2026 Septimal Mind).
"""

GROUPS = ['solver', 'cli', 'planner', 'definitions', 'functoid', 'provisioning', 'subcontext', 'verify',
          'fork', 'macros', 'roles', 'latch']


class Mutant:
    """One single change: `old` is replaced by `new` in `file`, and `tests` should fail."""

    def __init__(self, group, name, file, old, new, tests, control=False):
        assert group in GROUPS, group
        assert old != new, name
        self.group = group
        self.name = name
        self.file = file
        self.old = old
        self.new = new
        # a list of argument lists, each one invocation of `cargo test`
        self.tests = tuple(tuple(arguments) for arguments in tests)
        assert self.tests and all(self.tests), name
        self.control = control


MUTANTS = []


def entry(group, name, file, old, new, tests, control=False):
    MUTANTS.append(Mutant(group, name, file, old, new, tests, control))


# ---- the test invocations ----

SOLVER = [['--lib', 'solver::']]
WEAK = [['--test', 'gore_weak'], ['--lib', 'solver::']]
CLI = [['--lib', 'cli::'], ['--test', 'cli_corpus']]
PLANNER = [['--test', 'gore_planner'], ['--test', 'smoke'], ['--lib', 'tests::corpus']]
SCOPES = [['--test', 'gore_subcontext'], ['--test', 'gore_planner']]
DEFINITIONS = [['--test', 'gore_module'], ['--test', 'definitions']]
AXES = [['--lib', 'axis::'], ['--test', 'gore_module'], ['--test', 'definitions']]
FUNCTOID = [['--test', 'gore_functoid'], ['--test', 'definitions'], ['--test', 'gore_examples']]
FACTORY = [['--test', 'factory']]
PRODUCE = [['--test', 'gore_produce'], ['--test', 'smoke'], ['--test', 'async_produce']]
ASYNC = [['--test', 'async_produce'], ['--lib', 'tests::gates']]
SUBCONTEXT = [['--test', 'gore_subcontext'], ['--test', 'async_subcontext']]
VERIFY = [['--test', 'gore_verify'], ['--test', 'smoke']]
FORK = [['--test', 'fork']]
MACROS = [['-p', 'drist-macros'], ['--test', 'macros'], ['--test', 'derived']]
ROLES = [['--test', 'roles'], ['--test', 'roles_async']]
ROLES_ASYNC = [['--test', 'roles_async'], ['--test', 'roles']]
ROLES_LOG = [['--test', 'roles'], ['--lib', 'roles::']]
ROLES_CHECK = [['--test', 'roles_check']]
# the example binary, which these tests build with a cargo of their own
ROLES_SHOP = [['--test', 'roles_shop']]
# the tests of wakers, which poll by hand and do not wait for what a broken latch never does
WAKERS = [['--test', 'roles_async', 'a_waker_that_panics_does_not_keep_the_other_wakers_from_being_woken']]
LATCH = [['--lib', 'latch::']]

SOLVE_RS = 'src/solver/solve.rs'
PROBLEM_RS = 'src/solver/problem.rs'
SOLVER_VERIFY_RS = 'src/solver/verify.rs'
CLI_PARSER_RS = 'src/cli/parser.rs'
CLI_FORMAT_RS = 'src/cli/format.rs'
CLI_SCHEMA_RS = 'src/cli/schema.rs'
CLI_CHECK_RS = 'src/cli/check.rs'
PLANNER_RS = 'src/planner.rs'
MODULE_RS = 'src/module.rs'
BINDING_RS = 'src/binding.rs'
AXIS_RS = 'src/axis.rs'
KEY_RS = 'src/key.rs'
DSL_RS = 'src/dsl.rs'
FUNCTOID_RS = 'src/functoid.rs'
FACTORY_RS = 'src/factory.rs'
PRODUCE_RS = 'src/produce.rs'
LOCATOR_RS = 'src/locator.rs'
COMPONENT_RS = 'src/component.rs'
PLAN_RS = 'src/plan.rs'
ERROR_RS = 'src/error.rs'
SUBCONTEXT_RS = 'src/subcontext.rs'
VERIFY_RS = 'src/verify.rs'
FORK_RS = 'src/fork.rs'
MACRO_AXIS_RS = 'drist-macros/src/axis.rs'
MACRO_COMPONENT_RS = 'drist-macros/src/component.rs'
MACRO_INTERFACE_RS = 'drist-macros/src/interface.rs'
MACRO_NAMES_RS = 'drist-macros/src/names.rs'
ROLES_APP_RS = 'src/roles/app.rs'
ROLES_LAUNCH_RS = 'src/roles/launch.rs'
ROLES_INFO_RS = 'src/roles/info.rs'
ROLES_ACTIVATION_RS = 'src/roles/activation.rs'
ROLES_CALL_RS = 'src/roles/call.rs'
ROLES_SIGNAL_RS = 'src/roles/signal.rs'
ROLES_BUNDLED_RS = 'src/roles/bundled.rs'
ROLES_CHECK_RS = 'src/roles/check.rs'
ROLES_LOGGER_RS = 'src/roles/logger.rs'
ROLES_PROGRAM_RS = 'src/roles/program.rs'
LATCH_RS = 'src/latch.rs'


# ---- the positive control ----

# Injector::plan: "The error is ... an Error::Planning that lists every defect found". A plan is
# made from a solution that has issues; every test of a planning failure notices.
entry('planner', 'control: a solution with issues becomes a plan', PLANNER_RS,
      '''    if !solution.ok() {
        let issues = solution''',
      '''    if false && !solution.ok() {
        let issues = solution''',
      [['--test', 'gore_planner']], control=True)


# ======================================================================================
# solver: Gore docs/activation-semantics.md, transcribed in src/solver
# ======================================================================================

# Gore. "Selecting the definition of a key", rule 2: "One is left: it is selected, even when it
# is undetermined."
entry('solver', 'rule: a sole candidate is taken only when satisfied', SOLVE_RS,
      '''                r.def = Some(valid[0]);
''',
      '''                if sole == State::Satisfied {
                    r.def = Some(valid[0]);
                }
''', SOLVER)

# Gore. Rule 3: "a binding is selected if its tags strictly include ... and it is satisfied."
entry('solver', 'rule: the most specific candidate need not be satisfied', SOLVE_RS,
      '''                    eval(&p.bindings[cand].tags, act).0 == State::Satisfied
                        && valid''',
      '''                    true
                        && valid''', SOLVER)

# Gore. Rule 3: "strictly include".
entry('solver', 'rule: equal tag sets count as included', PROBLEM_RS,
      '''    a.len() < b.len() && a.iter().all(|x| b.contains(x))''',
      '''    a.len() <= b.len() && a.iter().all(|x| b.contains(x))''', SOLVER)

# Gore. "Counting tags is not this rule: {a:1, b:1} does not beat {c:1}."
entry('solver', 'rule: more tags win, inclusion is not required', SOLVE_RS,
      '''|| strict_subset(&p.bindings[other].tags, &p.bindings[cand].tags)''',
      '''|| p.bindings[other].tags.len() < p.bindings[cand].tags.len()''', SOLVER)

# Gore. "Take the definitions of the key and drop the contradicted ones."
entry('solver', 'rule: a contradicted binding stays a candidate', SOLVE_RS,
      '''            if st == State::Contradicted {
                continue;
            }
''', '', SOLVER)

# Gore. Terms: "contradicted: the axis of some tag has another choice".
entry('solver', 'rule: another choice of the axis does not contradict', PROBLEM_RS,
      '''            Some(_) => return (State::Contradicted, None),''',
      '''            Some(_) => {}''', SOLVER)

# Terms: "undetermined: nothing contradicts, and the axis of some tag has no choice" -- a
# contradicted point decides even after an unset one.
entry('solver', 'rule: an unset axis hides a contradiction after it', PROBLEM_RS,
      '''            None => {
                if state == State::Satisfied {''',
      '''            None => return (State::Undetermined, Some(t.axis)),
            #[cfg(any())]
            None => {
                if state == State::Satisfied {''', SOLVER)

# Gore. "Sets and mutators": an undetermined element: "planning fails".
entry('solver', 'sets: an element on an unset axis becomes a member', SOLVE_RS,
      '''                        r.issues.push(Issue::new(
                            IssueKind::UndeterminedElement,''',
      '''                        r.members.push(e);
                        let _ = (Issue::new(
                            IssueKind::UndeterminedElement,''', SOLVER)

# Gore. A contradicted element: "not a member".
entry('solver', 'sets: a contradicted element stays a member', SOLVE_RS,
      '''                    (State::Satisfied, _) => {
                        if p.bindings[e].kind == Kind::WeakElement {''',
      '''                    (State::Satisfied | State::Contradicted, _) => {
                        if p.bindings[e].kind == Kind::WeakElement {''', SOLVER)

# Gore. "A mutator is applied ... under the same table: applied, dropped, or planning fails."
entry('solver', 'mutators: a mutator on an unset axis is dropped silently', SOLVE_RS,
      '''                    r.issues.push(Issue::new(
                        IssueKind::UndeterminedMutator,''',
      '''                    let _ = (Issue::new(
                        IssueKind::UndeterminedMutator,''', SOLVER)

# Gore. The same table: a contradicted mutator is dropped.
entry('solver', 'mutators: a contradicted mutator is applied', SOLVE_RS,
      '''                (State::Satisfied, _) => r.mutators.push(m),''',
      '''                (State::Satisfied | State::Contradicted, _) => r.mutators.push(m),''', SOLVER)

# Gore. "A mutator whose key has no selected definition is an error."
entry('solver', 'mutators: a mutator without a definition is accepted', SOLVE_RS,
      '''            } else if !conflict && !r.mutators.is_empty() {''',
      '''            } else if false && !conflict && !r.mutators.is_empty() {''', SOLVER)

# Gore. "Reachability": "The dependencies of a key are those of its selected definition, of its
# applied mutators and of its strong member elements".
entry('solver', 'reach: dependencies of mutators are not followed', SOLVE_RS,
      '''                    .chain(r.mutators.iter())
                    .chain(r.members.iter());''',
      '''                    .chain(r.members.iter());''', SOLVER)

# Gore. The same sentence, the members.
entry('solver', 'reach: dependencies of set members are not followed', SOLVE_RS,
      '''                    .chain(r.mutators.iter())
                    .chain(r.members.iter());''',
      '''                    .chain(r.mutators.iter());''', SOLVER)

# Gore. "Unbound keys", 1: "if it has a fallback key, that key stands in for it."
entry('solver', 'reach: a fallback key is ignored', SOLVE_RS,
      '''                if p.fallback[key].is_some() {
                    r.status = Status::Delegated;''',
      '''                if false {
                    r.status = Status::Delegated;''', SOLVER)

# Gore. "Unbound keys", 2: "if it is provided from outside ... it is an import".
entry('solver', 'reach: a provided key counts as missing', SOLVE_RS,
      '''                } else if p.provided[key] {''',
      '''                } else if false {''', SOLVER)

# Gore. "Unbound keys", 3: "else planning fails with a missing binding".
entry('solver', 'reach: an unbound key is accepted', SOLVE_RS,
      '''                    r.issues
                        .push(Issue::new(IssueKind::Missing, key, Vec::new(), None));''',
      '''                    r.status = Status::Imported;''', SOLVER)

# Gore. "If the selected bindings depend on each other in a circle ... planning fails and
# reports the circle."
entry('solver', 'reach: a cycle is not reported', SOLVE_RS,
      '''                    s.issues.push(Issue {
                        kind: IssueKind::Cycle,''',
      '''                    let _ = (Issue {
                        kind: IssueKind::Cycle,''', SOLVER)

# Gore. Solution::order: "every key after its dependencies".
entry('solver', 'order: a key is listed before its dependencies', SOLVE_RS,
      '''                self.solution.order.push(key);''',
      '''                self.solution.order.insert(0, key);''', SOLVER)

# Gore. "Partial activations": "The planner reports the definitions it selected while
# undetermined."
entry('solver', 'report: a definition selected on an unset axis is not reported', SOLVE_RS,
      '''                r.undetermined = sole == State::Undetermined;''',
      '''                r.undetermined = sole == State::Undetermined && false;''', SOLVER)

# Gore. Terms: "tags: a conjunction of choices, at most one per axis."
entry('solver', 'compile: two tags on one axis are accepted', PROBLEM_RS,
      '''                } else if seen[t.axis] {''',
      '''                } else if false && seen[t.axis] {''', SOLVER)

# Problem::fallback: "the key that stands in for it" -- another key; a key that falls back to
# itself would delegate to itself.
entry('solver', 'compile: a key that falls back to itself is accepted', PROBLEM_RS,
      '''.filter(|&f| !is_key(f) || f == key)''',
      '''.filter(|&f| !is_key(f))''', SOLVER)

# Kind::WeakElement: "Adds its sole dependency to a set key"; Binding::deps: "a weak element
# lists exactly the key it refers to".
entry('solver', 'compile: a weak element with several targets is accepted', PROBLEM_RS,
      '''                        if b.deps.len() != 1 {''',
      '''                        if false && b.deps.len() != 1 {''', SOLVER)

# Gore. "Verification", Method: "A partial activation that a more general one of the same key
# covers is dropped".
entry('solver', 'verify: a more general partial activation is dropped in favour of a specific one',
      SOLVER_VERIFY_RS,
      '''            if subsumes(&e.cube, &cube) {
                return; // nothing new''',
      '''            if subsumes(&cube, &e.cube) {
                return; // nothing new''', [['--lib', 'solver::tests::requirements']])

# Gore. The same sentence: what a new, more general one covers is dropped.
entry('solver', 'verify: a partial activation that a new one covers is examined all the same',
      SOLVER_VERIFY_RS,
      '''            covering = covering || subsumes(&cube, &e.cube);
''', '', [['--lib', 'solver::tests::requirements']])

# Gore. "Several exclusions can forbid all of them only together ... without one nothing is
# concluded".
entry('solver', 'verify: a region that exclusions forbid only together is examined', SOLVER_VERIFY_RS,
      '''        let Some(example) = self.permitted(&cube) else {
            return;
        };''',
      '''        let example = self
            .permitted(&cube)
            .unwrap_or_else(|| cube.iter().map(|ch| Some(ch.unwrap_or(0))).collect());''', SOLVER)

# Gore. "What is reported": "a counterexample: one permitted complete activation".
entry('solver', 'verify: a forbidden completion is given as the example', SOLVER_VERIFY_RS,
      '''                (State::Satisfied, _) => return None,''',
      '''                (State::Satisfied, _) => continue,''', SOLVER)

# Gore. Exclusions: a permitted completion is looked for over every choice of an open axis.
entry('solver', 'verify: only the first choice of an axis an exclusion leaves open is tried',
      SOLVER_VERIFY_RS,
      '''                    return (0..self.c.problem.axes[axis])
                        .find_map''',
      '''                    return (0..1)
                        .find_map''', SOLVER)

# Gore. Method: "when the tags of some binding of the key are undetermined, it examines the key
# under each choice of that axis instead."
entry('solver', 'verify: only the first choice of an axis that a key tests is examined',
      SOLVER_VERIFY_RS,
      '''            for ch in 0..self.c.problem.axes[axis] {
                self.examine(key, with(&cube, axis, ch));''',
      '''            for ch in 0..1 {
                self.examine(key, with(&cube, axis, ch));''', SOLVER)

# Gore. The same sentence: the verifier refines instead of selecting a sole undetermined
# candidate as planning under a partial activation does.
entry('solver', 'verify: a key is resolved as under a partial activation of a plan', SOLVER_VERIFY_RS,
      '''        let r = self.c.resolve(key, &cube, true);''',
      '''        let r = self.c.resolve(key, &cube, false);''', SOLVER)

# Gore. Unused: "no permitted activation selects it" -- a selected definition is used.
entry('solver', 'verify: the selected definition is not marked as used', SOLVER_VERIFY_RS,
      '''        for &b in r.def.iter().chain(&r.mutators).chain(&r.members) {''',
      '''        for &b in r.mutators.iter().chain(&r.members) {''', SOLVER)

# Gore. The same, for the members of a set.
entry('solver', 'verify: the members of a set are not marked as used', SOLVER_VERIFY_RS,
      '''        for &b in r.def.iter().chain(&r.mutators).chain(&r.members) {''',
      '''        for &b in r.def.iter().chain(&r.mutators) {''', SOLVER)

# Gore. "there is a budget; when it is exhausted the verdict is incomplete".
entry('solver', 'verify: the budget is not enforced', SOLVER_VERIFY_RS,
      '''        if self.v.examined >= self.budget {''',
      '''        if false && self.v.examined >= self.budget {''', SOLVER)

# Gore. The same: "incomplete, which is not a success".
entry('solver', 'verify: an exhausted budget is not reported', SOLVER_VERIFY_RS,
      '''            self.stopped = true;
            self.v.incomplete = true;''',
      '''            self.stopped = true;''', SOLVER)

# Gore. "A cycle ... After the pass above, the keys that can depend on each other at all are
# searched".
entry('solver', 'verify: cycles are not searched for', SOLVER_VERIFY_RS,
      '''        if !vf.stopped {
            vf.cycles();
        }
''', '', SOLVER)

# Gore. Compiled::cycles: "A key whose walk under a partial activation is finished is not walked
# again under anything that this one subsumes" -- and only then.
entry('solver', 'verify: a key whose walk is finished under one partial activation is skipped under all',
      SOLVER_VERIFY_RS,
      '''        if s.done[key].iter().any(|c| subsumes(c, &cube)) {''',
      '''        if s.done[key].iter().any(|_c| true) {''', SOLVER)

# Gore. "A cycle in the union of all possible dependencies is a failure only if one activation
# selects all its edges" -- a permitted one.
entry('solver', 'verify: a cycle in a forbidden region is reported', SOLVER_VERIFY_RS,
      '''            let example = self.permitted(&cube);
            let start''',
      '''            let example = self
                .permitted(&cube)
                .or_else(|| Some(cube.iter().map(|ch| Some(ch.unwrap_or(0))).collect()));
            let start''', SOLVER)

# Gore. "Every distinct failure once"; cycle_issue: "one cycle found from different keys is one
# issue".
entry('solver', 'verify: one cycle found from two of its keys is two findings', SOLVER_VERIFY_RS,
      '''        .min_by_key(|&i| keys[i])''',
      '''        .min_by_key(|&i| i)''', SOLVER)

# Gore. The cycle search refines "as before": on every choice of the axis.
entry('solver', 'verify: the cycle search splits on the first choice only', SOLVER_VERIFY_RS,
      '''                    if *next < self.c.problem.axes[*axis] {''',
      '''                    if *next < 1 {''', SOLVER)

# Gore. Defect::EmptyExclusion: "An exclusion has no points and would forbid every activation."
entry('solver', 'verify: an empty exclusion is accepted', PROBLEM_RS,
      '''        if points.is_empty() {
            return Some(Defect::EmptyExclusion { exclusion });''',
      '''        if false && points.is_empty() {
            return Some(Defect::EmptyExclusion { exclusion });''', SOLVER)

# Gore. Defect::TwoExclusionPointsOnAxis.
entry('solver', 'verify: an exclusion with two points on one axis is accepted', PROBLEM_RS,
      '''            if seen[point.axis] {
                return Some(Defect::TwoExclusionPointsOnAxis {''',
      '''            if false && seen[point.axis] {
                return Some(Defect::TwoExclusionPointsOnAxis {''', SOLVER)

# Gore. "neither are the bindings of keys that the roots never reach."
entry('solver', 'verify: bindings of keys out of reach are listed as unused', SOLVER_VERIFY_RS,
      '''                if !vf.v.reached[b.key] || vf.v.used[i] || b.kind == Kind::WeakElement {''',
      '''                if vf.v.used[i] || b.kind == Kind::WeakElement {''', SOLVER)

# "Weak elements are optional and never listed as unused."
entry('solver', 'verify: a weak element is listed as unused', SOLVER_VERIFY_RS,
      '''                if !vf.v.reached[b.key] || vf.v.used[i] || b.kind == Kind::WeakElement {''',
      '''                if !vf.v.reached[b.key] || vf.v.used[i] {''', WEAK)

# Gore. "A binding whose tags the exclusions forbid is not reported".
entry('solver', 'verify: a binding whose condition the exclusions forbid is listed as unused',
      SOLVER_VERIFY_RS,
      '''                if vf.permitted(&cube).is_some() {
                    vf.v.unused.push(i);''',
      '''                if vf.permitted(&cube).is_some() || true {
                    vf.v.unused.push(i);''', SOLVER)

# Gore. A failure comes with "the number of partial activations under which it was found".
entry('solver', 'verify: the regions of a finding are not counted', SOLVER_VERIFY_RS,
      '''        findings[at].regions += 1;''',
      '''        findings[at].regions = 1;''', SOLVER)

# "Many[T]().Weak(key) is a weak reference. It never makes key reachable."
entry('solver', 'weak: a weak element is a strong one', SOLVE_RS,
      '''                        if p.bindings[e].kind == Kind::WeakElement {
                            r.weak.push(e);''',
      '''                        if false {
                            r.weak.push(e);''', WEAK)

# "the element is a member if ... its target is reached and bound in this scope. An import, a
# fallback to an enclosing scope and a caller-supplied local are not bindings here."
entry('solver', 'weak: an import or a fallback counts as a binding of the target', SOLVE_RS,
      '''                if self.strong[c.problem.bindings[e].deps[0]] == Status::Bound {''',
      '''                if self.strong[c.problem.bindings[e].deps[0]] != Status::Unreached {''', WEAK)

# "For a weak element the verifier intersects ... Reaching both keys under different activations
# does not suffice."
entry('solver', 'weak: regions on different choices of an axis count as joint', SOLVER_VERIFY_RS,
      '''            if joint[axis].is_some_and(|j| j != ch) {''',
      '''            if false && joint[axis].is_some_and(|j| j != ch) {''', WEAK)


# ======================================================================================
# cli: the parser of the role launcher; src/cli/mod.rs, the corpus of the upstream parser
# ======================================================================================

# Gore. cli module, Syntax: "ROLE is :role-name" -- a colon alone names no role.
entry('cli', 'cli: a lone colon starts a role', CLI_PARSER_RS,
      '''        Some(id) if !id.is_empty() => Some(id),''',
      '''        Some(id) => Some(id),''', CLI)

# Gore. The upstream parser cuts at every role name, also after "--" (the corpus answers so).
entry('cli', 'cli: a role name is not recognised after --', CLI_PARSER_RS,
      '''    for arg in args {
        let arg = arg.as_ref();
        if let Some(id) = role_id(arg) {''',
      '''    let mut quoted = false;
    for arg in args {
        let arg = arg.as_ref();
        quoted = quoted || arg == SEPARATOR;
        if let Some(id) = role_id(arg).filter(|_| !quoted) {''', CLI)

# Gore. "[--] [<role-argument>...]": "--" ends the options, it is no flag.
entry('cli', 'cli: -- is a flag without a name', CLI_PARSER_RS,
      '''    if arg == SEPARATOR {
        return ArgKind::Separator;
    }
''', '', CLI)

# Gore. "--value-name=value": the name ends at the first "=".
entry('cli', 'cli: a value splits at its last =', CLI_PARSER_RS,
      '''        return match name.split_once(VALUE_DELIMITER) {''',
      '''        return match name.rsplit_once(VALUE_DELIMITER) {''', CLI)

# Gore. "-flag", "-shortname value": a single dash takes no "=value".
entry('cli', 'cli: a single dash splits at = too', CLI_PARSER_RS,
      '''        Some(name) => ArgKind::Flag(name),''',
      '''        Some(name) => match name.split_once(VALUE_DELIMITER) {
            Some((name, value)) => ArgKind::Value(name, value),
            None => ArgKind::Flag(name),
        },''', CLI)

# Gore. "-shortname value": the argument after a flag is its value.
entry('cli', 'cli: an argument after a flag stays a free argument', CLI_PARSER_RS,
      '''            ArgKind::Free(value) => match open.take() {''',
      '''            ArgKind::Free(value) => match None::<&str> {''', CLI)

# Gore. parse: "Every argument ends up in exactly one section" -- a flag before a value stays.
entry('cli', 'cli: a flag before a value is lost', CLI_PARSER_RS,
      '''            ArgKind::Value(name, value) => {
                close_flag(&mut out, open.take());''',
      '''            ArgKind::Value(name, value) => {
                open = None;''', CLI)

# Gore. The same, for a flag at the end.
entry('cli', 'cli: a flag at the end is lost', CLI_PARSER_RS,
      '''    close_flag(&mut out, open);
    out.free_args''',
      '''    let _ = open;
    out.free_args''', CLI)

# Gore. "[--] [<role-argument>...]": after "--" everything is a free argument.
entry('cli', 'cli: options are still parsed after --', CLI_PARSER_RS,
      '''                close_flag(&mut out, open.take());
                break;''',
      '''                close_flag(&mut out, open.take());''', CLI)

# Gore. parse: "The only refusal is a command line that names a role twice".
entry('cli', 'cli: a role named twice is accepted', CLI_PARSER_RS,
      '''        .filter(|&(_, n)| n > 1)''',
      '''        .filter(|&(_, n)| n > 2)''', CLI)

# Gore. DuplicatedRoles::roles: "sorted by their bytes".
entry('cli', 'cli: duplicated roles are not sorted', CLI_PARSER_RS,
      '''        .into_iter()
        .filter(|&(_, n)| n > 1)''',
      '''        .into_iter()
        .rev()
        .filter(|&(_, n)| n > 1)''', CLI)

# Gore. "Every argument ends up in exactly one section".
entry('cli', 'cli: the arguments of a role include those of the next', CLI_PARSER_RS,
      '''            modalities.push((id, Vec::new()));''',
      '''            if let Some((_, previous)) = modalities.last_mut() {
                previous.push(arg);
            }
            modalities.push((id, Vec::new()));''', CLI)

# Gore. The help is the upstream formatter's, byte for byte: a flag's long name has one dash.
entry('cli', 'help: the long name of a flag has two dashes', CLI_FORMAT_RS,
      '''        None => (a.long.as_str(), "-"),''',
      '''        None => (a.long.as_str(), "--"),''', CLI)

# Gore. The same: every line is indented, an empty one too.
entry('cli', 'help: empty lines are not indented', CLI_FORMAT_RS,
      '''        .map(|line| format!("{pad}{line}"))''',
      '''        .map(|line| {
            if line.is_empty() {
                String::new()
            } else {
                format!("{pad}{line}")
            }
        })''', CLI)

# Gore. The same: documentation is trimmed.
entry('cli', 'help: documentation is not trimmed', CLI_FORMAT_RS,
      '''        parts.push(shift(trim(doc), doc_shift));''',
      '''        parts.push(shift(doc, doc_shift));''', CLI)

# Gore. The same: trimming removes what java.lang.String.trim removes.
entry('cli', 'help: only spaces are trimmed', CLI_FORMAT_RS,
      '''    s.trim_matches(|c: char| c <= ' ')''',
      '''    s.trim_matches(' ')''', CLI)

# Gore. The same: a role that takes free arguments says so.
entry('cli', 'help: a role that takes free arguments does not say so', CLI_FORMAT_RS,
      '''    if rb.free_args_allowed {''',
      '''    if false && rb.free_args_allowed {''', CLI)

# Gore. The same: the short name comes first.
entry('cli', 'help: the long name comes before the short one', CLI_FORMAT_RS,
      '''        Some(short) => format!("{}, {long}", format_info(Some(short), a, colors)),''',
      '''        Some(short) => format!("{long}, {}", format_info(Some(short), a, colors)),''', CLI)

# Gore. The same: "-shortname value".
entry('cli', 'help: the short form of a value uses =', CLI_FORMAT_RS,
      '''        (true, Some(_)) => format!("{base} {}", a.value_doc),''',
      '''        (true, Some(_)) => format!("{base}={}", a.value_doc),''', CLI)

# Gore. The same: roles are separated by one line break.
entry('cli', 'help: roles are separated by an empty line more', CLI_FORMAT_RS,
      '''    out.push_str(&roles.join("\\n"));''',
      '''    out.push_str(&roles.join("\\n\\n"));''', CLI)

# Gore. make_docs: colors only when asked for.
entry('cli', 'help: colors are written when they are off', CLI_FORMAT_RS,
      '''    if colors {
        format!("{}{s}{ANSI_RESET}", codes.concat())''',
      '''    if colors || !s.is_empty() {
        format!("{}{s}{ANSI_RESET}", codes.concat())''', CLI)

# Gore. ArgDef::matches: an option without a short name does not match the empty name.
entry('cli', 'options: an option without a short name matches the empty name', CLI_SCHEMA_RS,
      '''        name == self.long || self.short_name() == Some(name)''',
      '''        name == self.long || self.short_name().unwrap_or("") == name''', CLI)

# Gore. ParserDef::validate: a name declared twice is a mistake.
entry('cli', 'options: a name declared twice is accepted', CLI_SCHEMA_RS,
      '''                if !name.is_empty() && other.matches(name) {''',
      '''                if !name.is_empty() && other.matches(name) && false {''', CLI)

# ParserDef::validate: an option without a long name is a mistake.
entry('cli', 'options: an option without a name is accepted', CLI_SCHEMA_RS,
      '''        if a.long.is_empty() {''',
      '''        if false && a.long.is_empty() {''', CLI)

# DeclarationMistake::Dashes: names are given without dashes.
entry('cli', 'options: a name with dashes is accepted', CLI_SCHEMA_RS,
      '''    if name.starts_with('-') {''',
      '''    if false && name.starts_with('-') {''', CLI)

# DeclarationMistake::ForbiddenCharacter: "=" or a space cannot be in a name.
entry('cli', 'options: a name with = is accepted', CLI_SCHEMA_RS,
      '''    } else if name.contains(FORBIDDEN_IN_NAMES) {''',
      '''    } else if false && name.contains(FORBIDDEN_IN_NAMES) {''', CLI)

# DeclarationMistake::SameShortAndLong.
entry('cli', 'options: the same short and long name is accepted', CLI_SCHEMA_RS,
      '''        if !short.is_empty() && short == a.long {''',
      '''        if false && !short.is_empty() && short == a.long {''', CLI)

# Gore. ParserDef::check: "It reports options that are not declared".
entry('cli', 'options: an unknown flag is accepted', CLI_CHECK_RS,
      '''                None => problems.push(UsageProblem::UnknownOption {
                    name: flag.name.clone(),
                }),''',
      '''                None => {}''', CLI)

# Gore. The same, for a value.
entry('cli', 'options: an unknown value is accepted', CLI_CHECK_RS,
      '''                None => problems.push(UsageProblem::UnknownOption {
                    name: value.name.clone(),
                }),''',
      '''                None => {}''', CLI)

# Gore. check: "an option that needs a value and has none".
entry('cli', 'options: an option that needs a value may come without', CLI_CHECK_RS,
      '''                Some(def) if def.takes_value => problems.push(UsageProblem::MissingValue {''',
      '''                Some(def) if def.takes_value && false => problems.push(UsageProblem::MissingValue {''',
      CLI)

# Gore. check: "a flag that was given a value".
entry('cli', 'options: a flag may be given a value', CLI_CHECK_RS,
      '''                Some(def) if !def.takes_value => problems.push(UsageProblem::UnexpectedValue {''',
      '''                Some(def) if !def.takes_value && false => problems.push(UsageProblem::UnexpectedValue {''',
      CLI)

# Gore. check: "free arguments where none are accepted".
entry('cli', 'options: free arguments are accepted everywhere', CLI_CHECK_RS,
      '''        if !args.free_args.is_empty() && !free_args_allowed {''',
      '''        if !args.free_args.is_empty() && !free_args_allowed && false {''', CLI)


# ======================================================================================
# planner: a module as a problem of the solver, and the answer as a plan (src/planner.rs)
# ======================================================================================

# Gore "Subcontexts": "A key of the scope without a binding there falls back to the same key of
# the enclosing scope."
entry('planner', 'scope: a key a subcontext does not bind is not taken from around it', PLANNER_RS,
      '''            Some(parent) => fallback = Some(compiler.key(parent, &key)),''',
      '''            Some(_) => fallback = None,''', SCOPES)

# Gore "Subcontexts": "A local dependency is supplied by the caller of every run and is never
# looked for outside."
entry('planner', 'scope: a local dependency is taken from around the subcontext', PLANNER_RS,
      '''                scope.locals.contains(&key) || scope.own.as_ref() == Some(&key),''',
      '''                scope.own.as_ref() == Some(&key),''', SCOPES)

# Gore "Subcontexts": "The key of the subcontext itself is available inside".
entry('planner', 'scope: the subcontext is not available inside itself', PLANNER_RS,
      '''                scope.locals.contains(&key) || scope.own.as_ref() == Some(&key),''',
      '''                scope.locals.contains(&key),''', SCOPES)

# Gore "Subcontexts": "The binding of the subcontext depends on what a run needs in the end".
entry('planner', 'scope: the subcontext does not depend on what its runs need', PLANNER_RS,
      '''                for root in sub.roots() {
                    deps.push(self.key(nested, &root));
                }''',
      '''                let _ = nested;''', SCOPES)

# Step::dependencies: "For the step of a subcontext they are what its runs take from this plan."
entry('planner', 'scope: what the runs take from the module is not a dependency of the subcontext',
      PLANNER_RS,
      '''                            if solution.status[k] == solver::Status::Delegated {''',
      '''                            if false && solution.status[k] == solver::Status::Delegated {''', SCOPES)

# StepKind::Local: "Stands for a local dependency of a subcontext: the caller of a run supplies
# it."
entry('planner', 'scope: a local dependency is planned as an import', PLANNER_RS,
      '''                solver::Status::Imported if self.scopes[scope].locals.contains(&name) => {''',
      '''                solver::Status::Imported if false && self.scopes[scope].locals.contains(&name) => {''',
      SCOPES)

# Plan::undetermined is about the bindings of the plan: a subcontext's are in its subplan.
entry('planner', 'scope: the undetermined bindings of a subcontext are those of the module', PLANNER_RS,
      '''            .filter(|&&b| self.keys[problem.bindings[b].key].0 == scope)''',
      '''            .filter(|&&_b| true)''', SCOPES + [['--test', 'requirements_planner']])

# modify: "The first parameter of the function receives the component as it is so far" -- it is
# no dependency, else every modification would depend on its own key.
entry('planner', 'modify: the component a modification receives counts as its dependency', PLANNER_RS,
      '''                    if binding.kind() == BindingKind::Modify && dependency == *binding.key() {''',
      '''                    if false && binding.kind() == BindingKind::Modify && dependency == *binding.key() {''',
      PLANNER)

# Injector::inherit: "a key that the module does not bind is taken from the parent".
entry('planner', 'imports: what the parent locator has is ignored', PLANNER_RS,
      '''            None => available = provided(&key),''',
      '''            None => available = false,''', PLANNER)

# BindingKind::Set: "A set without active elements is empty" -- a declaration alone makes a set.
entry('planner', 'sets: a declared set without elements is not a set', PLANNER_RS,
      '''                BindingKind::Set => {
                    self.is_set.insert(key, true);''',
      '''                BindingKind::Set => {''', PLANNER)

# Binding::tags: "The condition of the binding"; make().tagged: "it applies only when the
# activation has all the given choices."
entry('planner', 'tags: the conditions of the bindings are dropped', PLANNER_RS,
      '''            let tags = self.points(binding.tags());''',
      '''            let tags: Vec<solver::Point> = Vec::new();''', PLANNER)

# Plan::steps: "among the steps that could come next, the one whose binding the module defines
# first is taken" -- the selected binding, not the first binding of the key.
entry('planner', 'order: a key takes the place of its first binding, not of the selected one',
      PLANNER_RS,
      '''                    Some(definition) => self.position[definition],''',
      '''                    Some(_) => self.first[key],''', PLANNER + [['--test', 'requirements_planner']])

# Plan::steps: the same sentence; the position decides, not the index of the key.
entry('planner', 'order: among the ready steps the key that was met first comes first', PLANNER_RS,
      '''                ready.push(Reverse((priority[key], key)));''',
      '''                ready.push(Reverse((None, key)));''', PLANNER)

# CompiledModule::order: "what comes from outside precedes everything".
entry('planner', 'order: what comes from outside is ordered like a binding', PLANNER_RS,
      '''        let mut priority: Vec<Option<usize>> = vec![None; count];''',
      '''        let mut priority: Vec<Option<usize>> = vec![Some(NO_POSITION); count];''', PLANNER)

# Issue::bindings: "for a missing binding, the bindings that need the key" -- past the keys of
# subcontexts that only pass the question on.
entry('planner', 'issue: who needs a missing key is not looked for past a subcontext', PLANNER_RS,
      '''                    if solution.status[p] != solver::Status::Delegated {''',
      '''                    if true {''', SCOPES)

# Issue::bindings: "the bindings that form a cycle".
entry('planner', 'issue: the bindings of a cycle are not listed', PLANNER_RS,
      '''                    asking(key, issue.cycle[(i + 1) % issue.cycle.len()]);''',
      '''                    let _ = (key, i);''', PLANNER)

# Issue::path: "The way from a root to the key: every key depends on the next."
entry('planner', 'issue: the path to the key at fault is dropped', PLANNER_RS,
      '''            path: self.path_of(&solution.path(issue.key)),''',
      '''            path: vec![self.keys[issue.key].1.clone()],''', PLANNER)

# CompiledModule::path_of: "Where a key of a subcontext falls back to the same key of the
# enclosing module, the key is named once" -- every key depends on the next.
entry('planner', 'issue: a path names a key twice where it falls back', PLANNER_RS,
      '''            if out.last() != Some(key) {''',
      '''            if true {''', SCOPES)

# Issue::axis: "The name of the unset axis of an IssueKind::UnsetAxis issue."
entry('planner', 'issue: the unset axis is not named', PLANNER_RS,
      '''                axis = issue.axis.map(|a| self.axes[a].name());''',
      '''                axis = issue.axis.and(None);''', PLANNER)

# Roots: "The roots are a set: a key that is given several times is one root."
entry('planner', 'roots: a root given twice is two roots', PLANNER_RS,
      '''        if !self.keys.contains(&key) {
            self.keys.push(key);''',
      '''        if true {
            self.keys.push(key);''', PLANNER)

# Activation: an axis that only the activation names is part of the problem; planning under it
# succeeds where no decision depends on it.
entry('planner', 'activation: an axis that only the activation names is not known', PLANNER_RS,
      '''        space.add(conjunction);''',
      '''        let _ = &space;''', PLANNER)

# DefinitionError: "two choices of one axis" and a choice its axis does not have are reported for
# the choices of a call as for a binding.
entry('planner', 'activation: a choice the axis does not have is accepted', PLANNER_RS,
      '''        for defect in conjunction_defects(conjunction) {''',
      '''        for defect in conjunction_defects(&conjunction[..0]) {''', [['--test', 'gore_planner'],
                                                                      ['--test', 'gore_verify'],
                                                                      ['--test', 'gore_module']])


# ======================================================================================
# definitions: keys, bindings, modules, axes (the rustdoc of DIKey, Binding, Module, Axis,
# Activation, make, many, modify)
# ======================================================================================

# DIKey::named: "An empty name is no name: the key is the unnamed one."
entry('definitions', 'key: an empty name is a name', KEY_RS,
      '''        self.name = if name.is_empty() { None } else { Some(name) };''',
      '''        self.name = Some(name);''', DEFINITIONS + [['--lib', 'key::']] + [['--test', 'requirements_definitions']])

# DIKey: "a name that tells apart several components of one type".
entry('definitions', 'key: the name does not tell keys apart', KEY_RS,
      '''        self.type_id == other.type_id && self.name == other.name''',
      '''        self.type_id == other.type_id''', DEFINITIONS + [['--lib', 'key::']])

# Binding: "Two bindings are equal when they are the same definition: the same kind, key, tags
# and annotations, and the same implementation."  The kind: a strong and a weak reference to one
# component are two definitions.
entry('definitions', 'identity: the kind is not part of a definition', BINDING_RS,
      '''        a.kind == b.kind
            && a.key == b.key''',
      '''        a.key == b.key''', DEFINITIONS + [['--test', 'requirements_definitions']])

# The same sentence: the tags.
entry('definitions', 'identity: the tags are not part of a definition', BINDING_RS,
      '''            && same_tags(&a.tags, &b.tags)''',
      '''            && true''', DEFINITIONS)

# The same sentence: the annotations.
entry('definitions', 'identity: the values of the annotations are not part of a definition',
      BINDING_RS,
      '''                .all(|(x, y)| x.same_as(y))''',
      '''                .all(|(_x, _y)| true)''', DEFINITIONS)

# The same sentence: the implementation.
entry('definitions', 'identity: two functions with the same parameters are one definition',
      BINDING_RS,
      '''            (Some(p), Some(q)) => p.identity == q.identity && p.params == q.params,''',
      '''            (Some(p), Some(q)) => p.params == q.params,''', DEFINITIONS)

# The same sentence, for the binding of a subcontext: its module is part of the implementation.
entry('definitions', 'identity: two subcontexts with different modules are one definition',
      SUBCONTEXT_RS,
      '''            && self.module == other.module''',
      '''            && true''', DEFINITIONS + [['--test', 'gore_subcontext']] + [['--test', 'requirements_definitions']])

# Binding: "An implementation without state, such as a function or a closure that captures
# nothing, is the same wherever it is written".
entry('definitions', 'identity: a function without state is identified by its instance',
      FUNCTOID_RS,
      '''        if std::mem::size_of::<F>() == 0 {''',
      '''        if false && std::mem::size_of::<F>() == 0 {''',
      DEFINITIONS + [['--test', 'macros'], ['--test', 'factory']])

# Binding: "one with state, such as a closure that captures or a value, is the same only as that
# instance."
entry('definitions', 'identity: a closure that captures is identified by its type', FUNCTOID_RS,
      '''        if std::mem::size_of::<F>() == 0 {''',
      '''        if true || std::mem::size_of::<F>() == 0 {''', DEFINITIONS)

# module!: "A definition that occurs several times ... is taken once, at its first position".
entry('definitions', 'module: a definition included twice is two bindings', MODULE_RS,
      '''        if self.contains(&binding) {
            return;
        }''',
      '''        if false && self.contains(&binding) {
            return;
        }''', DEFINITIONS)

# Module::overridden_by: "every such binding of the receiver for that key is dropped".
entry('definitions', 'override: what is overridden is kept', MODULE_RS,
      '''            if !replaced {''',
      '''            if true {''', DEFINITIONS)

# overridden_by: "Set elements and modifications are not replaced: those of over are added after
# those of the receiver."
entry('definitions', 'override: modifications and elements of an overridden key are dropped',
      MODULE_RS,
      '''            _ => false,
        };''',
      '''            _ => true,
        };''', DEFINITIONS)

# overridden_by: "when over makes a key or declares it as a set" -- only those replace.
entry('definitions', 'override: an element or a modification in over replaces a binding',
      MODULE_RS,
      '''            BindingKind::Make => matches!(by.kind(), BindingKind::Make | BindingKind::Set),''',
      '''            BindingKind::Make => true,''', DEFINITIONS)

# overridden_by: "A faulty definition is never dropped: its mistake must be reported."
entry('definitions', 'override: a faulty definition is dropped', MODULE_RS,
      '''            let replaced = binding.defects().is_empty()
                && !over''',
      '''            let replaced = true
                && !over''', DEFINITIONS)

# overridden_by: "A definition that over has too stays where it is, so that overriding twice
# changes nothing."
entry('definitions', 'override: overriding twice moves the overriding definitions', MODULE_RS,
      '''                && !over.data.contains(binding)
                && over''',
      '''                && over''', DEFINITIONS)

# Module::validate: "keys that are bound both as a set and as a single component".
entry('definitions', 'validate: a key bound as a set and as a single component is accepted',
      MODULE_RS,
      '''            if let Some(single) = first_of(|k| k == BindingKind::Make) {''',
      '''            if let Some(single) = first_of(|_k| false) {''', DEFINITIONS)

# Module::validate: "modifications of sets".
entry('definitions', 'validate: a modification of a set is accepted', MODULE_RS,
      '''            if let Some(modification) = first_of(|k| k == BindingKind::Modify) {''',
      '''            if let Some(modification) = first_of(|_k| false) {''', DEFINITIONS)

# Module::validate: "Reports the mistakes in the definitions of the module and of the modules of
# its subcontexts".
entry('definitions', 'validate: the modules of subcontexts are not looked at', MODULE_RS,
      '''            if let Some((module, _)) = binding.subcontext() {''',
      '''            if let Some((module, _)) = binding.subcontext().filter(|_| false) {''',
      DEFINITIONS + [['--test', 'gore_subcontext']])

# Module::validate: "and axes that are declared wrongly".
entry('definitions', 'validate: wrongly declared axes are not reported', MODULE_RS,
      '''        let mut errors = self.definition_errors(&mut space);
        errors.extend(axis_errors(&space));
        if errors.is_empty() {
            Ok(())''',
      '''        let errors = self.definition_errors(&mut space);
        if errors.is_empty() {
            Ok(())''', AXES)

# Module::axes: "An axis that is declared wrongly ... is reported by Module::validate and is not
# listed."
entry('definitions', 'axes: a wrongly declared axis is listed', MODULE_RS,
      '''            .filter(|axis| !space.faulty.contains(axis))''',
      '''            .filter(|_axis| true)''', AXES)

# Module::axes: "the axes that the bindings ... are tagged with, in the order of their first
# occurrence" -- each once.
entry('definitions', 'axes: an axis is listed once per binding that names it', AXIS_RS,
      '''            if self.axes.contains(&axis) {
                continue;
            }''',
      '''            if false && self.axes.contains(&axis) {
                continue;
            }''', AXES)

# Axis identity is the Rust type (facts decided while the library was written; Gore "axes are
# identified by type").
entry('definitions', 'axis: axes are identified by name', AXIS_RS,
      '''        self.type_id == other.type_id
    }''',
      '''        self.name == other.name
    }''', AXES)

# "Two axis types with one name in one module are a definition error."
entry('definitions', 'axis: two axes with one name are accepted', AXIS_RS,
      '''            if let Some(other) = self.axes.iter().find(|a| a.name == axis.name) {''',
      '''            if let Some(other) = self.axes.iter().find(|a| false && a.name == axis.name) {''', AXES)

# Axis: "The list of choices is closed: verification relies on it" -- an axis without choices is
# declared wrongly (Module::axes: "it has no choices, say").
entry('definitions', 'axis: an axis without choices is accepted', AXIS_RS,
      '''        if self.choices.is_empty() {
            out.push(''',
      '''        if false && self.choices.is_empty() {
            out.push(''', AXES + [['--test', 'requirements_definitions']])

# parse_choices reads "axis:choice" separated by spaces or commas: a name with ':' or ',' could
# not be read back.
entry('definitions', 'axis: a name with a colon is accepted', AXIS_RS,
      '''        if self.name.contains([':', ',', ' ']) {''',
      '''        if false && self.name.contains([':', ',', ' ']) {''', AXES)

# Axis::CHOICES: "The names of the choices"; a choice listed twice cannot be told apart.
entry('definitions', 'axis: a choice listed twice is accepted', AXIS_RS,
      '''            if self.choices[..i].contains(choice) {''',
      '''            if false && self.choices[..i].contains(choice) {''', AXES)

# Gore "axis: a value that is not a choice of the axis is accepted": Choice::defect, "an
# implementation of Axis written by hand can return a position that its list of choices does not
# have."
entry('definitions', 'axis: a position the axis does not have is accepted', AXIS_RS,
      '''        if self.index < self.axis.choices.len() {''',
      '''        if true || self.index < self.axis.choices.len() {''', AXES)

# DefinitionError: "two choices of one axis on one binding".
entry('definitions', 'axis: two choices of one axis in a condition are accepted', AXIS_RS,
      '''            .find(|c| c.axis == choice.axis && c.index != choice.index && c.defect().is_none());''',
      '''            .find(|c| false && c.axis == choice.axis && c.index != choice.index && c.defect().is_none());''',
      AXES)

# Activation::with: "a choice of an axis that already has one replaces it."
entry('definitions', 'activation: a later choice of an axis is ignored', AXIS_RS,
      '''            self.choices.retain(|c| c.axis != choice.axis);
            self.choices.push(choice);''',
      '''            if self.choices.iter().any(|c| c.axis == choice.axis) {
                continue;
            }
            self.choices.push(choice);''', AXES)

# Bound::aliased: "under the same condition".
entry('definitions', 'alias: an alias loses the condition of its binding', DSL_RS,
      '''            draft.tags = self.draft.tags.clone();
''', '', DEFINITIONS)

# Many::named: "Gives the key of the set a name" -- the elements belong to the named set.
entry('definitions', 'sets: the elements of a named set stay in the unnamed one', DSL_RS,
      '''            element.name(Arc::clone(&name));''',
      '''            let _ = (element, &name);''', DEFINITIONS)

# Many::tagged: "A set itself has no condition."
entry('definitions', 'sets: a condition before the first element is accepted', DSL_RS,
      '''            None => self.declaration.defects.push(''',
      '''            None => drop(''', DEFINITIONS)

# modify: "The first parameter of the function receives the component as it is so far" -- a
# functoid given as a value whose first parameter cannot receive it is a definition error.
entry('definitions', 'modify: a function whose first parameter cannot receive the component is accepted',
      DSL_RS,
      '''        if !receives {''',
      '''        if false && !receives {''', DEFINITIONS)

# modify().named: "Selects the named component of type K" -- the first parameter receives that
# component.
entry('definitions', 'modify: the first parameter is not tied to the named key', DSL_RS,
      '''            first.key = key;''',
      '''            let _ = (first, key);''', DEFINITIONS)


# ======================================================================================
# functoid: parameters, composition, annotations, factories (the rustdoc of Functoid, Make,
# FactoryFn)
# ======================================================================================

# Functoid::dependencies, Binding::dependencies: "The keys ..., each once".
entry('functoid', 'dependencies: a key is listed once per parameter', FUNCTOID_RS,
      '''        if !out.contains(&key) {
            out.push(key);''',
      '''        if true {
            out.push(key);''', FUNCTOID + [['--test', 'gore_planner']])

# Functoid::map2: "Combines the values of two functoids. The result needs what both need." The
# values of the first come from its parameters, which may repeat a key.
entry('functoid', 'map2: the arguments are split at the number of distinct keys', FUNCTOID_RS,
      '''        let first = self.params.len();''',
      '''        let first = self.dependencies().len();''', FUNCTOID + [['--test', 'requirements_definitions']])

# Functoid::map2: "The result needs what both need."
entry('functoid', 'map2: the result does not need what the second needs', FUNCTOID_RS,
      '''        params.extend(other.params);''',
      '''        let _ = other.params;''', FUNCTOID)

# Functoid::defects: "The mistakes that were made while the functoid was composed ... A module
# that holds the functoid reports them."
entry('functoid', 'map2: the mistakes of the second are lost', FUNCTOID_RS,
      '''        defects.extend(other.defects);''',
      '''        let _ = other.defects;''', FUNCTOID)

# Binding: "the same implementation" -- a functoid mapped by another function is another
# computation.
entry('functoid', 'map: a mapped functoid is the same definition as the one it maps', FUNCTOID_RS,
      '''            vec![identity, Identity::of_function::<G, _>(&call)],''',
      '''            vec![identity],''', FUNCTOID + [['--test', 'requirements_definitions']])

# Binding: "one with state ... is the same only as that instance" -- a part with state makes the
# composition one with state, so two compositions of the same part are two definitions.
entry('functoid', 'composition: compositions of one part with state are one definition',
      FUNCTOID_RS,
      '''                Identity::Instance(_) => return Identity::of_allocation(allocation),''',
      '''                Identity::Instance(_) => {}''', FUNCTOID + [['--test', 'requirements_definitions']])

# Make::from_resource: the release is part of the implementation of the binding.
entry('functoid', 'resource: two releases of one acquisition are one definition', DSL_RS,
      '''            vec![identity, release_identity],''',
      '''            vec![identity],''', FUNCTOID + [['--test', 'requirements_definitions']])

# Access::OrderOnly: "The component is made first and is not passed"; an added dependency is
# told apart from a parameter.
entry('functoid', 'add_dependency: an added dependency is a parameter that receives a handle',
      FUNCTOID_RS,
      '''        params.push(ParamInfo {
            key,
            access: Access::OrderOnly,''',
      '''        params.push(ParamInfo {
            key,
            access: Access::Shared,''', FUNCTOID)

# Functoid::annotate_arg: "A position that the functoid does not have is a mistake of the
# definition".
entry('functoid', 'annotate_arg: a position the functoid does not have is accepted', FUNCTOID_RS,
      '''        None => Err(format!(
            "annotate_arg: {function} has {count} parameters, so there is no parameter {index}"
        )),''',
      '''        None => Ok(drop(count)),''', FUNCTOID)

# "naming a parameter with an empty name (annotate_arg, annotate_type) is a definition error."
entry('functoid', 'annotate_arg: an empty name is accepted', FUNCTOID_RS,
      '''        return Err(format!("annotate_arg: {EMPTY_NAME}"));''',
      '''        let _ = EMPTY_NAME;''', FUNCTOID)

# The same, for annotate_type.
entry('functoid', 'annotate_type: an empty name is accepted', FUNCTOID_RS,
      '''        return Err(format!("annotate_type: {EMPTY_NAME}"));''',
      '''        let _ = EMPTY_NAME;''', FUNCTOID + [['--test', 'requirements_definitions']])

# Bound::annotate_type: "Makes the only unnamed parameter of the type T depend on a named
# component".
entry('functoid', 'annotate_type: several matching parameters are accepted', FUNCTOID_RS,
      '''    match matching.as_slice() {''',
      '''    match &matching[..matching.len().min(1)] {''', FUNCTOID)

# The same sentence: there must be one.
entry('functoid', 'annotate_type: a type the functoid does not take is accepted', FUNCTOID_RS,
      '''        [] => Err(format!(
            "annotate_type: {function} has no unnamed parameter of type {wanted}"
        )),''',
      '''        [] => Ok(()),''', FUNCTOID)

# The same sentence: an unnamed parameter.
entry('functoid', 'annotate_type: a named parameter of the type is renamed', FUNCTOID_RS,
      '''        .filter(|(_, p)| p.access != Access::OrderOnly && p.key == wanted)''',
      '''        .filter(|(_, p)| p.access != Access::OrderOnly && p.key.type_id() == wanted.type_id())''',
      FUNCTOID)

# Injector::run: a functoid with mistakes is reported as a definition error before planning.
entry('functoid', 'run: the mistakes of the function are not reported', PRODUCE_RS,
      '''        if !defects.is_empty() {
            // the mistakes''',
      '''        if false && !defects.is_empty() {
            // the mistakes''', FUNCTOID + [['--test', 'gore_produce']])

# Make::from_factory: "everything else the function needs is a dependency of the factory, taken
# from the object graph once, when the factory is made."
entry('functoid', 'factory: what the function needs is not a dependency of the factory', FACTORY_RS,
      '''                let params = vec![$(ParamInfo::of::<$p>()),*];''',
      '''                let params: Vec<ParamInfo> = Vec::new();''', FACTORY)



# ======================================================================================
# provisioning: executing a plan, locators, releases (the rustdoc of Injector, Locator,
# Lifecycle, AsyncLifecycle, Make::from_resource, Plan::is_async, the errors)
# ======================================================================================

# Injector::produce: "A plan with asynchronous steps (Plan::is_async) is refused before anything
# runs".
entry('provisioning', 'produce: a plan with asynchronous steps is accepted', PRODUCE_RS,
      '''        refuse_asynchronous(plan)?;''',
      '''        let _ = refuse_asynchronous(plan);''', ASYNC + [['--test', 'smoke']])

# ProvisioningFailure::MissingImport: "The plan takes a key from outside that the parent locator
# does not have. Nothing was run."
entry('provisioning', 'produce: a missing import is found only when a step needs it', PRODUCE_RS,
      '''    for key in plan.imports() {''',
      '''    for key in plan.imports().into_iter().filter(|_| false) {''', PRODUCE)

# ProvisioningFailure::ParentClosed: "The parent locator was closed. Nothing was run."
entry('provisioning', 'produce: a closed parent locator is accepted', PRODUCE_RS,
      '''    if parent.as_ref().is_some_and(|parent| parent.is_closed()) {''',
      '''    if false && parent.as_ref().is_some_and(|parent| parent.is_closed()) {''', PRODUCE)

# ProvisioningError::cleanup: "The releases that failed while what had been acquired was
# released."
entry('provisioning', 'produce: what the releases after a failure report is dropped', PRODUCE_RS,
      '''                error.cleanup = locator.inner().close_async().await;''',
      '''                let _ = locator.inner().close_async().await;''', PRODUCE)

# Injector::produce_async: "A failure and a panic of a constructor release what was acquired,
# awaiting the asynchronous releases."
entry('provisioning', 'produce: a panic of a constructor does not await the asynchronous releases',
      PRODUCE_RS,
      '''                let _ = locator.inner().close_async().await;
                resume_unwind(panic);''',
      '''                resume_unwind(panic);''', ASYNC)

# The rustdoc of modify: "The first parameter of the function receives the component as it is so
# far".
entry('provisioning', 'modify: a modification does not receive the component so far', PRODUCE_RS,
      '''                component = call(locator, &step.key, modification, Some(&component)).await?;''',
      '''                component = call(locator, &step.key, modification, None).await?;''', PRODUCE)

# modify: "further parameters are dependencies, as for a constructor".
entry('provisioning', 'modify: every parameter receives the component so far', PRODUCE_RS,
      '''            Some((key, component)) if param.key == *key => Ok(Arc::clone(component)),''',
      '''            Some((_, component)) => Ok(Arc::clone(component)),''', PRODUCE)

# modify: "The modifications of a key ... are applied in the order of their definition".
entry('provisioning', 'modify: modifications are applied in reverse', PRODUCE_RS,
      '''            for modification in &step.modifications {''',
      '''            for modification in step.modifications.iter().rev() {''', PRODUCE)

# many: "the set holds the elements whose condition the activation satisfies, in the order of
# their definition."
entry('provisioning', 'sets: the elements are made in reverse', PRODUCE_RS,
      '''            for element in &step.elements {''',
      '''            for element in step.elements.iter().rev() {''', PRODUCE)

# Make::from_resource: "release receives what it acquired when the locator is closed" -- what a
# constructor acquired is recorded.
entry('provisioning', 'produce: what a constructor acquired is not recorded', PRODUCE_RS,
      '''            if let Some(release) = release {
                locator.acquired(key.clone(), release);
            }''',
      '''            drop(release);''', PRODUCE)

# Injector::run: "What the function returns is returned, unless a release fails."
entry('provisioning', 'run: a failed release is not reported', PRODUCE_RS,
      '''        locator.close()?;
        Ok(result)''',
      '''        let _ = locator.close();
        Ok(result)''', PRODUCE)

# Injector::run_async: the same, the releases awaited.
entry('provisioning', 'run: a failed asynchronous release is not reported', PRODUCE_RS,
      '''                locator.close_async().await?;''',
      '''                let _ = locator.close_async().await;''', ASYNC + [['--test', 'requirements_runs']])

# Locator: "closing it, or dropping it, releases what the constructors acquired and lets go of
# the components, in the reverse order of construction."
entry('provisioning', 'locator: releases run in the order of acquisition', LOCATOR_RS,
      '''        self.undo
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .pop()''',
      '''        let mut undo = self.undo.lock().unwrap_or_else(PoisonError::into_inner);
        if undo.is_empty() {
            None
        } else {
            Some(undo.remove(0))
        }''', PRODUCE)

# "A locator releases what a step acquired and then lets go of the component of that step".
entry('provisioning', 'locator: a component is let go of before its release', LOCATOR_RS,
      '''            .insert(mark, Undo::Made(key));''',
      '''            .push(Undo::Made(key));''', PRODUCE)

# Locator::close: "Every release runs, whatever the others return".
entry('provisioning', 'locator: a release that fails stops the others', LOCATOR_RS,
      '''            if let Err(failure) = outcome {
                errors.push(ReleaseError { key, failure });
            }''',
      '''            if let Err(failure) = outcome {
                errors.push(ReleaseError { key, failure });
                break;
            }''', PRODUCE)

# Locator::close: "a release that panics is one that failed."
entry('provisioning', 'locator: a panic of a release escapes close', LOCATOR_RS,
      '''                    (key, guarded(release).map_err(ReleaseFailure::Failed))''',
      '''                    (key, release().map_err(ReleaseFailure::Failed))''', PRODUCE)

# Locator::close_async: the same for an asynchronous release.
entry('provisioning', 'locator: a panic of an asynchronous release escapes close_async', LOCATOR_RS,
      '''                        Ok(future) => Guarded { future }.await,''',
      '''                        Ok(future) => future.await,''', ASYNC)

# Locator::close: "An asynchronous release does not run and is reported".
entry('provisioning', 'locator: an asynchronous release that cannot run is not reported', LOCATOR_RS,
      '''                    (key, Err(ReleaseFailure::NeedsAsync))''',
      '''                    (key, Ok(()))''', ASYNC)

# Locator::close_async: "awaiting the asynchronous releases".
entry('provisioning', 'locator: close_async does not run the asynchronous releases', LOCATOR_RS,
      '''                    let outcome = match guarded_value(release) {''',
      '''                    let outcome = match guarded_value(|| drop(release)).map(|()| Box::pin(async { Ok(()) }) as BoxFuture<Result<(), BoxError>>) {''',
      ASYNC)

# Locator::get: "one that this locator made or one of its parents."
entry('provisioning', 'locator: a child does not see the components of its parent', LOCATOR_RS,
      '''                return Some(Arc::clone(found));
            }
            at = locator.parent.as_deref();''',
      '''                return Some(Arc::clone(found));
            }
            at = None;''', PRODUCE)

# LookupError::Closed: "The component is gone: a parent of the locator ... was closed before the
# locator."
entry('provisioning', 'locator: a closed parent is reported as a missing component', LOCATOR_RS,
      '''            if locator.is_closed() {
                return true;
            }
            at = locator.parent.as_deref();''',
      '''            if locator.is_closed() {
                return true;
            }
            at = None;''', PRODUCE + [['--test', 'requirements_runs']])

# The same: closing marks the locator as closed for its children.
entry('provisioning', 'locator: closing does not mark the locator as closed', LOCATOR_RS,
      '''        self.closed.store(true, Ordering::SeqCst);''',
      '''        let _ = Ordering::SeqCst;''', PRODUCE + [['--test', 'gore_subcontext']])

# Locator: "closing it, or dropping it, releases what the constructors acquired".
entry('provisioning', 'locator: dropping a locator releases nothing', LOCATOR_RS,
      '''        let _ = self.inner.close_sync();''',
      '''        let _ = &self.inner;''', PRODUCE)

# Lifecycle::map: "If the function panics, the release runs before the panic continues."
entry('provisioning', 'lifecycle: map leaks the release when its function panics', COMPONENT_RS,
      '''        let mapped = f(value);
        Lifecycle {
            value: Some(mapped),
            release: self.release.take(),''',
      '''        let release = self.release.take();
        let mapped = f(value);
        Lifecycle {
            value: Some(mapped),
            release,''', FUNCTOID + [['--test', 'gore_produce']] + [['--test', 'lifecycle']])

# Lifecycle: "The release runs once, when the locator that holds the component is closed or
# dropped".
entry('provisioning', 'lifecycle: the release of a lifecycle is dropped', COMPONENT_RS,
      '''            release: release.map(Release::Sync),''',
      '''            release: release.and(None),''', PRODUCE + [['--test', 'fork']] + [['--test', 'lifecycle']])

# AsyncLifecycle: "A component that is bound to an AsyncLifecycle makes its plan asynchronous".
entry('provisioning', 'lifecycle: an asynchronous lifecycle does not make the plan asynchronous',
      COMPONENT_RS,
      '''    const ASYNC: bool = true;
    fn settle(self) -> Settled<K> {
        Settled::Ready(Ok(Made {''',
      '''    const ASYNC: bool = false;
    fn settle(self) -> Settled<K> {
        Settled::Ready(Ok(Made {''', ASYNC)

# Binding::is_async: "Whether making the component, or releasing it, must be awaited."
entry('provisioning', 'resource: an asynchronous release does not make the binding asynchronous',
      DSL_RS,
      '''            is_async: X::ASYNC || Rel::ASYNC,''',
      '''            is_async: X::ASYNC,''', ASYNC + [['--test', 'requirements_runs']])

# Plan::is_async: "The plans of subcontexts do not count: a run of a subcontext is asked for on its
# own".
entry('provisioning', 'plan: an asynchronous subcontext makes the plan asynchronous', PLAN_RS,
      '''            .filter(|s| s.bindings().any(Binding::is_async))''',
      '''            .filter(|s| {
                s.bindings().any(Binding::is_async) || s.subplan.as_ref().is_some_and(Plan::is_async)
            })''', [['--test', 'async_subcontext'], ['--test', 'async_produce']])

# PanicError::message: "What was passed to panic!, if it was a text" -- a formatted text too.
entry('provisioning', 'panic: a formatted panic message is lost', ERROR_RS,
      '''        } else if let Some(text) = payload.downcast_ref::<String>() {''',
      '''        } else if let Some(text) = None::<&String> {''', PRODUCE + [['--test', 'fork']] + [['--test', 'requirements_runs']])


# ======================================================================================
# subcontext: runs (the rustdoc of Subcontext, Run, SubcontextError)
# ======================================================================================

# Subcontext: "A run that is asked for after the locator of the subcontext was closed is
# refused" (SubcontextError::Closed).
entry('subcontext', 'run: a run after the locator was closed is accepted', SUBCONTEXT_RS,
      '''            Some(parent) if !parent.is_closed() => Ok(parent),''',
      '''            Some(parent) => Ok(parent),''', SUBCONTEXT + [['--test', 'requirements_runs']])

# Run::run: "one that is not declared is refused" (SubcontextError::NotLocal).
entry('subcontext', 'run: a local dependency that is not declared is accepted', SUBCONTEXT_RS,
      '''            if !self.def.locals.contains(key) {''',
      '''            if false && !self.def.locals.contains(key) {''', SUBCONTEXT)

# SubcontextError::GivenTwice: "A local dependency was given twice."
entry('subcontext', 'run: a local dependency given twice is accepted', SUBCONTEXT_RS,
      '''            if locals[..i].iter().any(|(earlier, _)| earlier == key) {''',
      '''            if false && locals[..i].iter().any(|(earlier, _)| earlier == key) {''', SUBCONTEXT)

# Run::run: "Every local dependency that the T needs must have been provided"
# (SubcontextError::NotGiven).
entry('subcontext', 'run: a local dependency that is not given is found by a constructor',
      SUBCONTEXT_RS,
      '''            if !locals.iter().any(|(given, _)| *given == key) {''',
      '''            if false && !locals.iter().any(|(given, _)| *given == key) {''', SUBCONTEXT)

# Run::run: "one that is declared and not needed may be left out".
entry('subcontext', 'run: a declared local dependency that the run does not need is required',
      SUBCONTEXT_RS,
      '''        for key in self.plan.of_kind(StepKind::Local) {''',
      '''        for key in self.def.locals.clone() {''', SUBCONTEXT)

# Run::run: "A run that has asynchronous steps is refused: it is done with Run::run_async."
entry('subcontext', 'run: a run with asynchronous steps is accepted by run', SUBCONTEXT_RS,
      '''        if !keys.is_empty() {
            return Err(SubcontextError::Asynchronous {''',
      '''        if false && !keys.is_empty() {
            return Err(SubcontextError::Asynchronous {''', SUBCONTEXT)

# The same sentence: an asynchronous extractor makes the run asynchronous.
entry('subcontext', 'run: an asynchronous extractor does not make the run asynchronous',
      SUBCONTEXT_RS,
      '''            .is_some_and(|extract| extract.is_async)''',
      '''            .is_some_and(|_extract| false)''', SUBCONTEXT)

# Subcontext: every run "releases what it constructed" -- what the extractor acquired too.
entry('subcontext', 'extract: what the extractor acquired is not released', SUBCONTEXT_RS,
      '''                if let Some(release) = release {
                    child.inner().acquired(self.def.result.clone(), release);
                }''',
      '''                drop(release);''', SUBCONTEXT + [['--test', 'requirements_runs']])

# "A panic of a constructor is held back until everything acquired was released, asynchronous
# releases awaited" -- the extractor of a run included.
entry('subcontext', 'extract: a panic of the extractor does not await the asynchronous releases',
      SUBCONTEXT_RS,
      '''            Err(panic) => {
                let _ = child.inner().close_async().await;
                resume_unwind(panic)
            }
        };''',
      '''            Err(panic) => resume_unwind(panic),
        };''', SUBCONTEXT + [['--test', 'requirements_runs']])

# Run::run: "What the function returns is returned, unless a release fails."
entry('subcontext', 'run: a failed release of a run is not reported', SUBCONTEXT_RS,
      '''        child.close()?;
        Ok(result)''',
      '''        drop(child.close());
        Ok(result)''', SUBCONTEXT + [['--test', 'requirements_runs']])

# Run::run_async: the same, the releases awaited.
entry('subcontext', 'run: a failed asynchronous release of a run is not reported', SUBCONTEXT_RS,
      '''                closed(released)?;''',
      '''                let _ = closed(released);''', SUBCONTEXT + [['--test', 'requirements_runs']])

# Run::run_async: "what the function returns is awaited before the components of the run are
# released" -- also when its future panics, the asynchronous releases are awaited.
entry('subcontext', 'run: a panic of the function of run_async does not await the releases',
      SUBCONTEXT_RS,
      '''        let released = child.inner().close_async().await;''',
      '''        let released = if outcome.is_ok() {
            child.inner().close_async().await
        } else {
            Vec::new()
        };''', SUBCONTEXT + [['--test', 'requirements_runs']])


# ======================================================================================
# verify: what a report says (the rustdoc of Verify, Report, Failure, Injector::verify_with)
# ======================================================================================

# Report::ok: "unless unused bindings were allowed, no unused binding".
entry('verify', 'report: an unused binding does not fail the report', VERIFY_RS,
      '''            && (self.unused_allowed || self.unused.is_empty())''',
      '''            && (true || self.unused.is_empty())''', VERIFY)

# Verify::allow_unused: "Keeps bindings that no permitted activation ever selects from failing
# verification."
entry('verify', 'report: allow_unused has no effect', VERIFY_RS,
      '''            && (self.unused_allowed || self.unused.is_empty())''',
      '''            && (false || self.unused.is_empty())''', VERIFY)

# Report::incomplete: "Set when the budget was exhausted. Nothing is proved then".
entry('verify', 'report: an incomplete report is ok', VERIFY_RS,
      '''            && !self.incomplete
            && self.failures.is_empty()''',
      '''            && self.failures.is_empty()''', VERIFY)

# Report::into_result: "the definition errors when verification could not run".
entry('verify', 'report: a report that could not run is a failed verification', VERIFY_RS,
      '''        } else if !self.invalid.is_empty() {''',
      '''        } else if false {''', VERIFY)

# Report::invalid: "unusable options" -- an exclusion without choices "would forbid every
# activation".
entry('verify', 'options: an exclusion without choices is accepted', VERIFY_RS,
      '''        if conjunction.is_empty() {''',
      '''        if false && conjunction.is_empty() {''', VERIFY)

# Report::invalid: "unusable options" -- verification of nothing proves nothing.
entry('verify', 'options: verification without roots runs', VERIFY_RS,
      '''    if roots.is_empty() {''',
      '''    if false && roots.is_empty() {''', VERIFY)

# Verify::budget: a budget bounds the work; a budget of nothing is unusable.
entry('verify', 'options: a budget of zero is accepted', VERIFY_RS,
      '''    if options.budget == Some(0) {''',
      '''    if false && options.budget == Some(0) {''', VERIFY)

# Verify::budget: "When the budget is exhausted the report is incomplete".
entry('verify', 'options: the budget is not passed on', VERIFY_RS,
      '''        budget: options.budget.unwrap_or(0),''',
      '''        budget: 0,''', VERIFY)

# Gore "report: the exclusions are not passed on". Verify::exclude: "activations that have all of
# them are not verified."
entry('verify', 'options: the exclusions are not passed on', VERIFY_RS,
      '''    let excluded = options
        .exclusions
        .iter()''',
      '''    let excluded = Vec::<Vec<Choice>>::new()
        .iter()''', VERIFY)

# Verify::provided: "A provided key that nothing binds is not missing."
entry('verify', 'options: provided keys are ignored', VERIFY_RS,
      '''    let provided = |key: &DIKey| options.provided.contains(key) || outside(key);''',
      '''    let provided = |key: &DIKey| outside(key);''', VERIFY)

# Injector::verify_with: "A key that the module does not bind is missing unless the parent
# locator of the injector has it".
entry('verify', 'options: the parent locator is ignored', VERIFY_RS,
      '''    let provided = |key: &DIKey| options.provided.contains(key) || outside(key);''',
      '''    let provided = |key: &DIKey| options.provided.contains(key);''', VERIFY)

# Failure::under: "it has a choice only on the axes that matter."
entry('verify', 'failure: under is the counterexample', VERIFY_RS,
      '''            under: compiled.activation_of(&finding.cube),''',
      '''            under: compiled.activation_of(&finding.example),''', VERIFY)

# Failure::counterexample: "One complete activation".
entry('verify', 'failure: the counterexample is the partial activation', VERIFY_RS,
      '''            counterexample: compiled.activation_of(&finding.example),''',
      '''            counterexample: compiled.activation_of(&finding.cube),''', VERIFY)

# Report::unused: "bindings named in a failure are left out."
entry('verify', 'unused: a binding that a failure names is listed as unused too', VERIFY_RS,
      '''        let known = named.iter().chain(&used).any(|other| *other == binding);''',
      '''        let known = used.iter().any(|other| *other == binding);''', VERIFY + [['--test', 'lifecycle']])

# Gore "Subcontexts": "A module that serves several subcontexts is a scope in each of them; a
# binding of it is unused only if none of them selects it."
entry('verify', 'unused: a binding that another subcontext selects is listed as unused', VERIFY_RS,
      '''        let known = named.iter().chain(&used).any(|other| *other == binding);''',
      '''        let known = named.iter().any(|other| *other == binding);''', VERIFY + [['--test', 'gore_subcontext']] + [['--test', 'lifecycle']])


# ======================================================================================
# fork: a worker thread as a resource (the rustdoc of fork, Fiber, FiberError)
# ======================================================================================

# fork: "The release reports how the worker ended: an error it returned, or its panic".
entry('fork', 'release: how the worker ended is not reported', FORK_RS,
      '''        let outcome = self.wait();
        let thread''',
      '''        self.state.done.wait();
        let outcome: Result<(), FiberError> = Ok(());
        let thread''', FORK)

# FiberError::Failed: "The worker returned an error."
entry('fork', 'worker: an error the worker returned is success', FORK_RS,
      '''                Ok(Err(cause)) => Err(FiberError::Failed(Arc::from(cause))),''',
      '''                Ok(Err(_cause)) => Ok(()),''', FORK)

# FiberError::Panicked: "The worker panicked."
entry('fork', 'worker: a panic of the worker is success', FORK_RS,
      '''                Err(panic) => Err(FiberError::Panicked(Arc::new(PanicError::new(panic)))),''',
      '''                Err(_panic) => Ok(()),''', FORK)

# Fiber::wait: "Every caller receives the same result."
entry('fork', 'wait: the result goes to the first caller only', FORK_RS,
      '''            .unwrap_or_else(PoisonError::into_inner)
            .clone()
            .expect''',
      '''            .unwrap_or_else(PoisonError::into_inner)
            .take()
            .expect''', FORK)


# ======================================================================================
# macros: #[interface], #[derive(Axis)], #[derive(Component)] (the rustdoc of drist-macros)
# ======================================================================================

# derive(Axis): "The choices are the variants in the order of their declaration".
entry('macros', 'axis: every variant is the first choice', MACRO_AXIS_RS,
      '''        arms.push(quote!(Self::#ident => #index));''',
      '''        arms.push(quote!(Self::#ident => 0usize));''', MACROS)

# derive(Axis): "the name of the enumeration in kebab case (OutsideWorld is outside-world)" --
# an acronym ends where a word begins.
entry('macros', 'axis: an acronym runs into the next word', MACRO_NAMES_RS,
      '''                if after_lower_or_digit || ends_a_run {''',
      '''                if after_lower_or_digit {''', MACROS)

# derive(Axis): "or the one given by #[axis(name = "...")] on the enumeration".
entry('macros', 'axis: the name given by the attribute is ignored', MACRO_AXIS_RS,
      '''        Some(name) => checked(name.value(), name.span())?,''',
      '''        Some(_) => checked(kebab_case(&input.ident.unraw().to_string()), input.ident.span())?,''',
      MACROS)

# derive(Axis): "or by #[axis(rename = "...")] on a variant".
entry('macros', 'axis: the rename of a variant is ignored', MACRO_AXIS_RS,
      '''            Some(rename) => checked(rename.value(), rename.span())?,''',
      '''            Some(_) => checked(kebab_case(&variant.ident.unraw().to_string()), variant.ident.span())?,''',
      MACROS)

# Axis::CHOICES: choices are told apart by name; two variants with one name are refused.
entry('macros', 'axis: two variants with one name are accepted', MACRO_AXIS_RS,
      '''        if choices.contains(&choice) {''',
      '''        if false && choices.contains(&choice) {''', MACROS)

# Axis: a closed list of choices; an enumeration without variants has none.
entry('macros', 'axis: an enumeration without variants is accepted', MACRO_AXIS_RS,
      '''    if data.variants.is_empty() {''',
      '''    if false && data.variants.is_empty() {''', MACROS)

# parse_choices reads "axis:choice": a name with ':', ',' or a space is refused.
entry('macros', 'axis: a derived name with a colon is accepted', MACRO_AXIS_RS,
      '''    if name.contains(RESERVED) {''',
      '''    if false && name.contains(RESERVED) {''', MACROS)

# derive(Component): "A field of type Arc<T> receives the component of T".
entry('macros', 'component: an Arc field asks for the key Arc<T>', MACRO_COMPONENT_RS,
      '''                if is_arc(ty) {''',
      '''                if false && is_arc(ty) {''', MACROS)

# derive(Component): "#[id("name")] asks for the component of that name".
entry('macros', 'component: #[id] is ignored', MACRO_COMPONENT_RS,
      '''                    names.push(quote!((#index, #name)));''',
      '''                    if false {
                        names.push(quote!((#index, #name)));
                    }''', MACROS)

# derive(Component): "#[default] fills a field with Default::default() instead of a component".
entry('macros', 'component: a #[default] field is a dependency', MACRO_COMPONENT_RS,
      '''        (None, Some(_)) => Ok(Source::Default),''',
      '''        (None, Some(_)) => Ok(Source::Component(None)),''', MACROS)

# derive(Component): "A struct has at most 16 such dependencies."
entry('macros', 'component: more than sixteen dependencies are accepted', MACRO_COMPONENT_RS,
      '''    if parameters.len() > MAX_PARAMETERS {''',
      '''    if false && parameters.len() > MAX_PARAMETERS {''', MACROS)

# interface: "A trait with a lifetime parameter or an associated type is refused".
entry('macros', 'interface: a trait with a lifetime parameter is accepted', MACRO_INTERFACE_RS,
      '''    if let Some(lifetime) = definition.generics.lifetimes().next() {''',
      '''    if let Some(lifetime) = definition.generics.lifetimes().next().filter(|_| false) {''', MACROS)

# The same sentence: an associated type.
entry('macros', 'interface: a trait with an associated type is accepted', MACRO_INTERFACE_RS,
      '''        TraitItem::Type(associated) if associated.default.is_none() => Some(associated),''',
      '''        TraitItem::Type(associated) if false && associated.default.is_none() => Some(associated),''',
      MACROS)

# interface: "Borrowing &dyn Trait needs the trait object to be Send + Sync: the macro sees that
# when the trait names both as supertraits."
entry('macros', 'interface: a trait that is not Send and Sync is borrowable', MACRO_INTERFACE_RS,
      '''    if asserts_sync || names_send_and_sync(definition) {''',
      '''    if true {''', MACROS)

# interface: "When they come through another supertrait, write #[drist::interface(sync)]."
entry('macros', 'interface: the argument sync is ignored', MACRO_INTERFACE_RS,
      '''    if asserts_sync || names_send_and_sync(definition) {''',
      '''    if names_send_and_sync(definition) {''', MACROS)

# interface: "Any implementation of the trait can then be bound to the key dyn Trait and to the
# key dyn Trait + Send + Sync".
entry('macros', 'interface: dyn Trait + Send + Sync is not an interface', MACRO_INTERFACE_RS,
      '''    out.extend(interface_impl(
        &generics,
        &implementation,
        &sync,''',
      '''    let _ = ((
        &generics,
        &implementation,
        &sync,''', MACROS)


# ======================================================================================
# roles: the role launcher (docs/roles.md, the rustdoc of drist::roles; Gore docs/roles.md where
# the two agree)
# ======================================================================================

# Gore. "What a launch does", 8: "It stops the services in the reverse order of their start."
entry('roles', 'launch: services are stopped in the order they started', ROLES_LAUNCH_RS,
      '''    while let Some((id, stopper)) = running.services.pop() {''',
      '''    while let Some((id, stopper)) =
        (!running.services.is_empty()).then(|| running.services.remove(0))
    {''', ROLES)

# Gore. Step 1: "a role that the command line names too is launched once, with the arguments from
# there."
entry('roles', 'launch: a required role runs again when the command line names it', ROLES_APP_RS,
      '''        if !out.iter().any(|r| r.role == role.role) {''',
      '''        if true {''', ROLES)

# Gore. The command line: every role has the options of its own section.
entry('roles', 'launch: every role gets the arguments of the first', ROLES_LAUNCH_RS,
      '''        let (id, args) = (role.descriptor.id(), &given.role_parameters);''',
      '''        let (id, args) = (role.descriptor.id(), &launch.args.roles[0].role_parameters);''',
      ROLES)

# Gore. "A command line is refused ... when it names ... a role that the application does not
# have".
entry('roles', 'command line: an unknown role is left out silently', ROLES_APP_RS,
      '''        if !unknown.is_empty() {
            let error = CommandLineError::UnknownRoles''',
      '''        if false && !unknown.is_empty() {
            let error = CommandLineError::UnknownRoles''', ROLES)

# Gore. "it names no role, and the application requires none".
entry('roles', 'command line: a launch without roles succeeds', ROLES_APP_RS,
      '''        if info.required.is_empty() {''',
      '''        if false && info.required.is_empty() {''', ROLES)

# Gore. "an option that nobody declared, a value for a flag, an option without its value" -- in
# the section of a role.
entry('roles', 'command line: the arguments of a role are not checked', ROLES_APP_RS,
      '''                .check(&given.role_parameters, descriptor.free_args_allowed())
            {''',
      '''                .check(&given.role_parameters, descriptor.free_args_allowed())
                .or(Ok(()))
            {''', ROLES)

# Gore. "or free arguments for a role that takes none".
entry('roles', 'command line: a role accepts free arguments whatever it declares', ROLES_APP_RS,
      '''                .check(&given.role_parameters, descriptor.free_args_allowed())''',
      '''                .check(&given.role_parameters, true)''', ROLES)

# Gore. The same, before the first role: the options of the application.
entry('roles', 'command line: the arguments before the first role are not checked', ROLES_APP_RS,
      '''        if let Err(usage) = options.check(&parsed.global_parameters, false) {''',
      '''        if let Err(usage) = options.check(&parsed.global_parameters, false).or(Ok(())) {''',
      ROLES)

# Gore. "An application adds options of its own with App::options".
entry('roles', 'command line: the options of the application are unknown to the launcher',
      ROLES_APP_RS,
      '''        for def in [&launcher.def, &self.options] {''',
      '''        for def in [&launcher.def] {''', ROLES)

# Gore. Table of failures: the options declared wrongly (step 1) -> Declaration.
entry('roles', 'command line: a mistake in the declared options is not reported', ROLES_APP_RS,
      '''        if let Err(errors) = options.validate() {
            return Err(LaunchError::of(LaunchFailure::Declaration(''',
      '''        if let Err(errors) = options.validate().or(Ok(())) {
            return Err(LaunchError::of(LaunchFailure::Declaration(''', ROLES)

# Gore. Step 7 ends with the interrupt; steps 8 and 9 follow and the launch succeeds.
entry('roles', 'launch: an interrupt while waiting is a failure', ROLES_LAUNCH_RS,
      '''            log.warn("Termination requested", &[]);''',
      '''            log.warn("Termination requested", &[]);
            failures.push(LaunchFailure::InterruptedBeforeConstruction);''', ROLES)

# Gore. Step 7: "It waits until the Interrupt is requested or a component asks for the end".
entry('roles', 'launch: the launcher does not wait for a request to stop', ROLES_LAUNCH_RS,
      '''    if failure.is_none() && !immediate {''',
      '''    if false && failure.is_none() && !immediate {''', ROLES)

# Gore. "The interrupt is looked at ... before every task" (Interrupted).
entry('roles', 'launch: tasks go on after the interrupt', ROLES_LAUNCH_RS,
      '''    for task in &tasks {
        if launch.interrupt.is_requested() {''',
      '''    for task in &tasks {
        if false && launch.interrupt.is_requested() {''', ROLES)

# Gore. "... before every start of a service": "starts no further service, stops those that run".
entry('roles', 'launch: services go on starting after the interrupt', ROLES_LAUNCH_RS,
      '''        if launch.interrupt.is_requested() {
            // asked to stop while starting: stop what runs''',
      '''        if false && launch.interrupt.is_requested() {
            // asked to stop while starting: stop what runs''', ROLES)

# Gore. "A release fails (step 9) ... Library, with every failed release".
entry('roles', 'launch: the failure of a release is dropped', ROLES_LAUNCH_RS,
      '''    if let Err(errors) = closed {
        failures.push(LaunchFailure::Library(Error::Release(errors)));
    }''',
      '''    drop(closed);''', ROLES)

# Gore. "ShutdownInitiator::fail(cause) ... Shutdown".
entry('roles', 'shutdown: the cause given to fail is dropped', ROLES_LAUNCH_RS,
      '''    if let Some(cause) = launch.shutdown.take_cause() {
        failures.push(LaunchFailure::Shutdown { cause });
    }''',
      '''    drop(launch.shutdown.take_cause());''', ROLES)

# Gore. "Only the first call to either counts."
entry('roles', 'shutdown: the last call of fail counts', ROLES_SIGNAL_RS,
      '''            if decision.made {
                return;
            }
''', '', ROLES)

# Gore. "A service fails to stop ... ServiceStopFailed ..., for every such service".
entry('roles', 'launch: the failure of a stop is dropped', ROLES_LAUNCH_RS,
      '''                failures.push(LaunchFailure::ServiceStopFailed { role: id, cause });''',
      '''                drop((id, cause));''', ROLES)

# Gore. "A service fails to start ... starts no further service, stops those that run".
entry('roles', 'launch: a service that fails to start leaves the others running', ROLES_LAUNCH_RS,
      '''                    cause,
                });
                break;''',
      '''                    cause,
                });
                running.services.clear();
                break;''', ROLES)

# Gore. The same: "starts no further service".
entry('roles', 'launch: services start after one failed to', ROLES_LAUNCH_RS,
      '''                    cause,
                });
                break;''',
      '''                    cause,
                });
                continue;''', ROLES)

# Gore. "A task fails or panics (step 5): runs no further task, starts no service".
entry('roles', 'launch: a task that fails does not end the launch', ROLES_LAUNCH_RS,
      '''                cause,
            });
            return;''',
      '''                cause,
            });''', ROLES)

# Gore. "A task, a start or a stop that panics is a failure whose cause is a PanicError" -- the
# stop.
entry('roles', 'panic: the panic of a stop is not caught', ROLES_CALL_RS,
      '''pub(crate) fn stop_sync(stop: StopFn) -> Result<(), BoxError> {
    guarded(stop)''',
      '''pub(crate) fn stop_sync(stop: StopFn) -> Result<(), BoxError> {
    stop()''', ROLES)

# Gore. "What the launcher provides": "A binding of the application for the same key replaces the
# launcher's."
entry('roles', 'provided: the launcher replaces the bindings of the application', ROLES_APP_RS,
      '''        launcher.overridden_by(&self.module)''',
      '''        self.module.overridden_by(&launcher)''', ROLES)

# Gore. Step 2: "App::default_activation, with every choice of -u replacing the default on its
# axis."
entry('roles', 'activation: the default activation wins over the command line', ROLES_APP_RS,
      '''        let activation = self.default_activation.clone().with(choices);''',
      '''        let activation =
            crate::axis::Activation::of(choices).with(self.default_activation.choices().to_vec());''',
      ROLES)

# Gore. "Two components under one name are a mistake that every launch and App::check report".
entry('roles', 'declaration: two components under one role name are accepted', ROLES_INFO_RS,
      '''            Some(role) if role.key != *binding.key() => {''',
      '''            Some(role) if false && role.key != *binding.key() => {''', ROLES)

# Gore. "A descriptor with an empty name, a name that starts with a colon or contains a space ...
# is a mistake that every launch reports".
entry('roles', 'declaration: a descriptor is not checked', ROLES_INFO_RS,
      '''        if !faults.is_empty() {''',
      '''        if false && !faults.is_empty() {''', ROLES)

# Gore. The same sentence: "or options declared wrongly".
entry('roles', 'declaration: the mistakes of the options of a role are not reported', ROLES_INFO_RS,
      '''    if let Err(mistakes) = descriptor.option_defs().validate() {''',
      '''    if let Err(mistakes) = descriptor.option_defs().validate().or(Ok(())) {''', ROLES)

# Gore. RolesInfo::available: "All roles of the application, sorted by name."
entry('roles', 'info: the available roles are listed in reverse', ROLES_INFO_RS,
      '''    available.sort_by(|a, b| a.descriptor.id().cmp(b.descriptor.id()));''',
      '''    available.sort_by(|a, b| b.descriptor.id().cmp(a.descriptor.id()));''', ROLES)

# Gore. "The bundled roles are not among the roles that :all-tasks and :all-roles run."
entry('roles', 'bundled: the bundled roles count as roles of the application', ROLES_APP_RS,
      '''            if bundled {
                continue;
            }''',
      '''            if false && bundled {
                continue;
            }''', ROLES)

# Gore. -u: a choice that "contradicts another choice on the same axis" is refused.
entry('roles', 'activation: of two choices on one axis the last wins', ROLES_ACTIVATION_RS,
      '''    if conflicts.is_empty() {''',
      '''    if true || conflicts.is_empty() {''', ROLES)

# Gore. "(the same choice twice is one choice)".
entry('roles', 'activation: the same choice twice is a conflict', ROLES_ACTIVATION_RS,
      '''        if !names.iter().any(|n| n == choice_name) {''',
      '''        if true {''', ROLES)

# Gore. "the level or the format of the log is unknown" -> refused.
entry('roles', 'log: an unknown level means info', ROLES_LOGGER_RS,
      '''            .find(|l| l.name().eq_ignore_ascii_case(text))''',
      '''            .find(|l| l.name().eq_ignore_ascii_case(text))
            .or(Some(Level::Info))''', ROLES_LOG)

# Gore. "-lf format ... the format of the log: text (the default) or json".
entry('roles', 'log: the format option is ignored', ROLES_APP_RS,
      '''    Ok(Logger::new(sink, level, format))''',
      '''    Ok(Logger::new(sink, level, {
        let _ = format;
        Format::Text
    }))''', ROLES_LOG)

# Gore. "-ll level": entries below the level are not written.
entry('roles', 'log: entries below the level are written', ROLES_LOGGER_RS,
      '''        if level < self.inner.level {
            return;
        }''',
      '''        if false && level < self.inner.level {
            return;
        }''', ROLES_LOG)

# Gore. Bundled roles: "a role bound under several conditions runs once".
entry('roles', 'bundled: a role with two conditional bindings runs twice', ROLES_BUNDLED_RS,
      '''        .filter(|e| seen.insert(id(e).to_string()))''',
      '''        .filter(|e| {
            seen.insert(id(e).to_string());
            true
        })''', ROLES)

# Gore. ":all-roles ... stops them in reverse".
entry('roles', 'bundled: all-roles stops its services in the order they started', ROLES_BUNDLED_RS,
      '''    for (role, stop) in running.into_iter().rev() {''',
      '''    for (role, stop) in running.into_iter() {''', ROLES)

# Gore. "A failure among the roles they run is the failure of the bundled role" -- what started is
# stopped.
entry('roles', 'bundled: all-roles leaves services running when one fails to start', ROLES_BUNDLED_RS,
      '''                    failures.extend(stop_all_sync(running));''',
      '''                    drop(running);''', ROLES)

# Gore. The same: :all-tasks stops at a failure.
entry('roles', 'bundled: all-tasks goes on after a task failed', ROLES_BUNDLED_RS,
      '''            run_task_sync(&entry.task, args).map_err(|cause| task_failed(&entry.id, cause))?;''',
      '''            let _ = run_task_sync(&entry.task, args).map_err(|cause| task_failed(&entry.id, cause));''',
      ROLES)

# Gore. "They follow the activation: a role that exists only under another choice is left out".
entry('roles', 'bundled: the tasks of all-tasks exist whatever their condition', ROLES_APP_RS,
      '''                    tasks = tasks.add(functoid).tagged(tags).annotated(entry);''',
      '''                    tasks = tasks
                        .add(functoid)
                        .tagged(Vec::<crate::axis::Choice>::new())
                        .annotated(entry);''', ROLES)

# Gore. ":help prints ... every role with its options".
entry('roles', 'bundled: the help lists no roles', ROLES_APP_RS,
      '''            descriptors: available.iter().map(|r| r.descriptor.schema()).collect(),''',
      '''            descriptors: available.iter().take(0).map(|r| r.descriptor.schema()).collect(),''',
      ROLES)

# Gore. CheckConfig::roles: "* -role1 -role2: all but these."
entry('roles', 'check: the roles that a selection excludes are checked', ROLES_CHECK_RS,
      '''        .filter(|r| named.contains(r.descriptor.id()) != excluding)''',
      '''        .filter(|r| named.contains(r.descriptor.id()) != excluding || excluding)''', ROLES_CHECK)

# Gore. "A selection ... that cannot be understood ... gives a report that is not ok" -- an unknown
# role.
entry('roles', 'check: an unknown role in a selection is ignored', ROLES_CHECK_RS,
      '''    if !unknown.is_empty() {''',
      '''    if false && !unknown.is_empty() {''', ROLES_CHECK)

# Gore. CheckConfig::exclude_activations.
entry('roles', 'check: the excluded activations are ignored', ROLES_CHECK_RS,
      '''                verify.exclude(combination)''',
      '''                drop(combination);
                verify''', ROLES_CHECK)

# Gore. "A combination of several choices forbids them together, not each of them."
entry('roles', 'check: an exclusion of several choices forbids each of them', ROLES_CHECK_RS,
      '''                verify.exclude(combination)''',
      '''                combination
                    .into_iter()
                    .fold(verify, |verify, choice| verify.exclude(choice))''', ROLES_CHECK)

# Gore. CheckConfig::verify: "further options of Injector::verify_with".
entry('roles', 'check: the further options of the verification are dropped', ROLES_CHECK_RS,
      '''            .fold(config.verify.clone(), |verify, combination| {''',
      '''            .fold(Verify::new(), |verify, combination| {''', ROLES_CHECK)

# Gore. "a mistake in the declaration of roles or options give a report that is not ok".
entry('roles', 'check: a clash of role names is not reported', ROLES_CHECK_RS,
      '''        if !discovery.errors.is_empty() {
            return refused(''',
      '''        if false && !discovery.errors.is_empty() {
            return refused(''', ROLES_CHECK)

# Gore. The same, the options of the application.
entry('roles', 'check: wrongly declared options are not reported', ROLES_CHECK_RS,
      '''        if let Err(errors) = options.validate() {
            return refused(''',
      '''        if let Err(errors) = options.validate().or(Ok(())) {
            return refused(''', ROLES_CHECK)

# App::run: "A launch ... whose plan has asynchronous steps, is refused before anything is
# constructed (LaunchFailure::NeedsAsync)".
entry('roles', 'async: App::run takes a plan with asynchronous steps', ROLES_LAUNCH_RS,
      '''        if !roles.is_empty() || !keys.is_empty() {''',
      '''        if !roles.is_empty() {''', ROLES_ASYNC)

# App::run: "A launch that names a role declared with make_async_task or make_async_service".
entry('roles', 'async: App::run takes a role declared as asynchronous', ROLES_LAUNCH_RS,
      '''        .filter(|r| r.is_async)''',
      '''        .filter(|r| false && r.is_async)''', ROLES_ASYNC)

# App::run: "that runs one through :all-tasks or :all-roles".
entry('roles', 'async: App::run takes an asynchronous role that all-tasks would run', ROLES_LAUNCH_RS,
      '''                .filter(|e| e.is_async && !out.contains(&e.role));''',
      '''                .filter(|e| false && e.is_async && !out.contains(&e.role));''', ROLES_ASYNC)

# "Every declaration of the role must agree in its descriptor, its kind and whether it is
# asynchronous; declarations that disagree are a mistake that every launch and App::check report".
entry('roles', 'declaration: declarations of one role that disagree are accepted', ROLES_INFO_RS,
      '''                if !differences.is_empty() {''',
      '''                if false && !differences.is_empty() {''', ROLES_ASYNC)

# The same sentence: the descriptor.
entry('roles', 'declaration: declarations with different descriptors agree', ROLES_INFO_RS,
      '''    if first.descriptor != tag.descriptor {''',
      '''    if false && first.descriptor != tag.descriptor {''', ROLES_ASYNC)

# The same sentence: "So whether a role is asynchronous does not depend on the activation."
entry('roles', 'declaration: a synchronous and an asynchronous declaration agree', ROLES_INFO_RS,
      '''    if first.is_async != tag.is_async {''',
      '''    if false && first.is_async != tag.is_async {''', ROLES_ASYNC)

# LaunchError: "A cause given to ShutdownInitiator::fail ... is listed last".
entry('roles', 'shutdown: the cause given to fail is listed first', ROLES_LAUNCH_RS,
      '''        failures.push(LaunchFailure::Shutdown { cause });''',
      '''        failures.insert(0, LaunchFailure::Shutdown { cause });''', ROLES)

# The same: "is collected at the end of the launch, on every path ... whenever it was given".
entry('roles', 'shutdown: the cause given to fail is lost when the launch failed otherwise',
      ROLES_LAUNCH_RS,
      '''        Err(error) => error.failures,
    };''',
      '''        Err(error) => return Err(error),
    };''', ROLES)

# "A task, a start or a stop that panics is a failure whose cause is a PanicError" -- the task.
entry('roles', 'panic: the panic of a task is not caught', ROLES_CALL_RS,
      '''        TaskImpl::Sync(task) => guarded(|| task.run(args)),
        TaskImpl::Dual(task) => guarded(|| task.run_sync(args)),''',
      '''        TaskImpl::Sync(task) => task.run(args),
        TaskImpl::Dual(task) => guarded(|| task.run_sync(args)),''', ROLES)

# The same: the start of a service.
entry('roles', 'panic: the panic of a start is not caught', ROLES_CALL_RS,
      '''        ServiceImpl::Sync(service) => guarded(|| service.start(args))?,''',
      '''        ServiceImpl::Sync(service) => service.start(args)?,''', ROLES)

# The same, for what is awaited: a future of a role that panics fails the role.
entry('roles', 'panic: the panic of an asynchronous role is not caught', ROLES_CALL_RS,
      '''        Ok(future) => {
            CatchPanic {
                future: Some(future),
            }
            .await
        }''',
      '''        Ok(future) => future.await,''', ROLES_ASYNC)

# Table of failures: a service that fails to start -> "stops those that run" -- in an asynchronous
# launch too, where a stop is awaited.
entry('roles', 'launch: after a failed start the services are left to be dropped', ROLES_LAUNCH_RS,
      '''    failures.extend(failure);
''',
      '''    if failure.is_some() {
        failures.extend(failure);
        return;
    }
''', ROLES_ASYNC)

# "control characters in the message are escaped as in a quoted value, so one call is always one
# line."
entry('roles', 'log: a line break in a message breaks the line', ROLES_LOGGER_RS,
      '''        if c.is_control() {
            line.extend(c.escape_debug());''',
      '''        if false && c.is_control() {
            line.extend(c.escape_debug());''', ROLES_LOG)

# "a value or a field name in quotes when it is empty or has a space, a quote, an equals sign or a
# control character".
entry('roles', 'log: a value with an equals sign is not quoted', ROLES_LOGGER_RS,
      '''            .any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '=')''',
      '''            .any(|c| c.is_whitespace() || c.is_control() || c == '"')''', ROLES_LOG)

# roles::main: "The process exits with status 0, or with status 1 after printing the error".
entry('roles', 'main: a failed launch exits with status 0', ROLES_PROGRAM_RS,
      '''            Err(error) => {
                report(error);
                i32::from(FAILURE)
            }''',
      '''            Err(error) => {
                report(error);
                0
            }''', ROLES_SHOP)


# ======================================================================================
# latch: src/latch.rs, what the requests to stop are made of
# ======================================================================================

# Latch: "A flag that is set once" -- a latch that was set stays set, and a waiter that comes later
# is ready at once.
entry('latch', 'poll: a future polled after the latch was set waits', LATCH_RS,
      '''        if state.set {
            drop(state);
            return Poll::Ready(());
        }''',
      '''        if false && state.set {
            drop(state);
            return Poll::Ready(());
        }''', WAKERS + LATCH)

# Latch::set: "a waker that panics does not keep the others from being woken."
entry('latch', 'set: a waker that panics keeps the others', LATCH_RS,
      '''            if let Err(payload) = catch_unwind(AssertUnwindSafe(|| waker.wake())) {
                dispose(payload);
            }''',
      '''            waker.wake();''', WAKERS + LATCH)

# dispose: "what that panic carries is forgotten rather than dropped, so that no panic leaves
# here."
entry('latch', 'set: the payload of a panicking waker is dropped', LATCH_RS,
      '''                dispose(payload);''',
      '''                drop(payload);''', WAKERS + LATCH)

# Latch::forward_to: "Makes follower set when this latch is set".
entry('latch', 'set: following latches are not set', LATCH_RS,
      '''        for follower in followers.iter().filter_map(Weak::upgrade) {
            follower.set();
        }''',
      '''        drop(followers);''', LATCH)

# Latch::forward_to: "at once if it is set already."
entry('latch', 'forward: a latch set already does not set its follower', LATCH_RS,
      '''        if state.set {
            drop(state);
            follower.set();
            return;
        }''',
      '''        if false && state.set {
            drop(state);
            follower.set();
            return;
        }''', LATCH)

# poll_set: "registering its waker" -- the waker of the latest poll is the one woken.
entry('latch', 'poll: a future polled again keeps the waker of its first poll', LATCH_RS,
      '''                Some(entry) => Some(std::mem::replace(&mut entry.1, waker)),''',
      '''                Some(_entry) => Some(waker),''', LATCH + [['--test', 'requirements_roles']])

# Latch::wait_timeout: "returns whether it is set."
entry('latch', 'wait_timeout: a wait that timed out says the latch is set', LATCH_RS,
      '''                    _ => return false,''',
      '''                    _ => return true,''', [['--test', 'fork']] + LATCH + [['--test', 'requirements_roles']])


# ======================================================================================
# the corrections of the core after its review: behaviour that the rustdoc states now
# ======================================================================================

# Lifecycle: "A Lifecycle that is dropped before it became a component runs its release".
entry('provisioning', 'lifecycle: a lifecycle dropped before it became a component releases nothing',
      COMPONENT_RS,
      '''        if let Some(release) = self.release.take() {
            // The value never became a component''',
      '''        if let Some(release) = self.release.take().filter(|_| false) {
            // The value never became a component''', [['--test', 'lifecycle']] + PRODUCE)

# ProvisioningFailure::LocalNotGiven: produce refuses a plan with a local dependency that was not
# given, before anything is acquired; a local is never taken from a parent.
entry('provisioning', 'produce: a plan with a local dependency that was not given is executed',
      PRODUCE_RS,
      '''        if !preset.iter().any(|(given, _)| *given == key) {''',
      '''        if false && !preset.iter().any(|(given, _)| *given == key) {''',
      [['--test', 'lifecycle']] + PRODUCE + SUBCONTEXT)

# Binding: two composed functoids are one definition only if composed alike: the identity of a
# composition records its structure (each composition and the number of its parts, before the
# parts), not only the functions in their order.
entry('functoid', 'composition: a composition is identified by the flat list of its parts',
      FUNCTOID_RS,
      '''        let mut structure = vec![Part::Composed(composition, parts.len())];''',
      '''        let mut structure = vec![Part::Composed(composition, parts.len())];
        structure.clear();''', FUNCTOID)

# many: an element binding without the declaration of its set still makes the set.
entry('definitions', 'sets: an element without the declaration of its set cannot assemble it',
      DSL_RS,
      '''        draft.assemble = self.declaration.assemble;''',
      '''        let _ = self.declaration.assemble;''', DEFINITIONS + [['--test', 'lifecycle']])

# Functoid::add_dependency: a dependency that was added before is not added again.
entry('functoid', 'add_dependency: a dependency declared again is a second dependency', FUNCTOID_RS,
      '''    if !params.iter().any(added) {''',
      '''    if true || !params.iter().any(added) {''', FUNCTOID)

# Report::failures: "The defects found, each once" -- each cycle is named in its own failure.
entry('verify', 'failure: every cycle failure names the first cycle planning met', VERIFY_RS,
      '''            same_cycle(&issue.cycle, &finding.issue.cycle)''',
      '''            same_cycle(&issue.cycle, &issue.cycle)''', VERIFY + [['--test', 'lifecycle']])

# MakeSubcontext::local: a local dependency declared twice is declared once.
entry('definitions', 'subcontext: a local dependency declared twice is two', DSL_RS,
      '''        if !self.def.locals.contains(&key) {''',
      '''        if true {''', DEFINITIONS + SUBCONTEXT + [['--test', 'lifecycle']])

# Module::overridden_by, Module::validate: a set overridden by a single binding is a definition
# error, also an empty one: the declaration of the set stays.
entry('definitions', 'override: an empty set overridden by a single binding is replaced', MODULE_RS,
      '''            BindingKind::Set => by.kind() == BindingKind::Set,''',
      '''            BindingKind::Set => matches!(by.kind(), BindingKind::Make | BindingKind::Set),''',
      DEFINITIONS + [['--test', 'lifecycle']])

# Injector::run: the mistakes of the module and of its function are reported together.
entry('functoid', 'run: the mistakes of the module are left out beside those of the function',
      PRODUCE_RS,
      '''                Err(DefinitionErrors(errors)) => errors,''',
      '''                Err(DefinitionErrors(_)) => Vec::new(),''',
      FUNCTOID + [['--test', 'gore_produce'], ['--test', 'lifecycle']] + [['--test', 'async_produce']])

# Activation: "It prints as axis:choice, axis:choice in the order of the names" -- of the axes,
# then of the choices.
entry('definitions', 'activation: the text is sorted as text', AXIS_RS,
      '''    sorted.sort_by_key(|choice| (choice.axis.name, choice.name()));''',
      '''    sorted.sort_by_key(|choice| choice.to_string());''', AXES + [['--test', 'lifecycle']])

# Run::run: what a run extracted is kept by the locator of the run until its release ran, like a
# component.
entry('subcontext', 'extract: what a run extracted is let go of before its release', SUBCONTEXT_RS,
      '''                    .held(self.def.result.clone(), Arc::clone(&value));''',
      '''                    .held(self.def.result.clone(), Arc::new(()));''',
      SUBCONTEXT + [['--test', 'lifecycle'], ['--test', 'destructors']])

# Locator: a destructor that panics while the locator lets go of what it was given (preset, or
# left by a failed step) is a release that failed.
entry('provisioning', 'locator: a destructor that panics while the rest is let go of is not reported',
      LOCATOR_RS,
      '''            if let Err(cause) = let_go_of(component) {''',
      '''            if let Some(Err(cause)) = Some(let_go_of(component)).filter(|_| false) {''',
      [['--test', 'destructors']] + PRODUCE + SUBCONTEXT)

# Run::run: the locator of the run is what lets go of the component that the run produced, in
# its place among the releases; a destructor that panics there is a release that failed.
entry('subcontext', 'run: what a run made outlives the locator of the run', SUBCONTEXT_RS,
      '''        let result = function(&shared);
        drop(shared);
        child.close()?;''',
      '''        let result = function(&shared);
        child.close()?;
        drop(shared);''', SUBCONTEXT + [['--test', 'destructors']])

# Functoid::add_dependency: an added dependency is compared with the added ones only, since the
# key of a parameter can still change (the component that a named modification modifies).
entry('functoid', 'add_dependency: a dependency with the key of a parameter is not added', FUNCTOID_RS,
      '''    let added = |param: &ParamInfo| param.access == Access::OrderOnly && param.key == key;''',
      '''    let added = |param: &ParamInfo| param.key == key;''', FUNCTOID)

# Subcontext::is_async: whether a run has to be awaited, counting the extracting function.
entry('subcontext', 'is_async: an asynchronous extractor is not counted', SUBCONTEXT_RS,
      '''        !self.core.async_steps().is_empty()''',
      '''        !self.core.plan.async_steps().is_empty()''', SUBCONTEXT + [['--test', 'lifecycle']])

# #[interface]: a trait with a 'static bound is borrowed as itself (`dyn Trait` is `'static`).
entry('macros', "interface: a trait with a 'static bound is borrowed with a shorter lifetime",
      MACRO_INTERFACE_RS,
      '''    let outer = (!is_static(definition)).then_some(&outer);''',
      '''    let outer = Some(&outer);''', MACROS)

# #[interface]: the same, for `where Self: 'static`.
entry('macros', "interface: where Self: 'static is not seen", MACRO_INTERFACE_RS,
      '''                    is_self(&predicate.bounded_ty) && names_static(&predicate.bounds)''',
      '''                    false && is_self(&predicate.bounded_ty) && names_static(&predicate.bounds)''',
      MACROS)

# derive(Component): a field of type &'static T is accepted and receives a copy of the component.
entry('macros', "component: a &'static field is refused", MACRO_COMPONENT_RS,
      '''        Type::Reference(reference)
            if reference.mutability.is_none()''',
      '''        Type::Reference(reference)
            if false && reference.mutability.is_none()''', MACROS)

# derive(Component): a field that borrows with any other lifetime is refused.
entry('macros', 'component: a borrow of another lifetime is accepted', MACRO_COMPONENT_RS,
      '''                    .is_some_and(|lifetime| lifetime.ident == "static") =>''',
      '''                    .is_some_and(|_lifetime| true) =>''', MACROS)
