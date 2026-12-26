# Mutation testing: a fixed list of deliberate defects

`mutants.py` lists single changes to the library. Each removes one behaviour that the
specification states: the activation rules (Gore's `docs/activation-semantics.md`, which the
solver transcribes), a sentence of the rustdoc of a public item, or a fact decided while the
library was written. The comment above an entry cites the sentence. `run.py` applies every change
to a copy of the tree and tells whether the tests notice it. The working tree is never changed.

The runner follows `tools/mutants/run.py` of dicxx and `internal/tools/mutate` of Gore (both MIT
licence, Copyright (c) 2026 Septimal Mind). The entries of the groups `solver` and `cli` marked
"Gore" are Gore's mutants of the solver and of the command-line parser, transliterated.

## Running it

    nix develop -c python3 tools/mutants/run.py                      # every entry
    nix develop -c python3 tools/mutants/run.py --only '<name>'      # one entry, by its exact name
    nix develop -c python3 tools/mutants/run.py --group planner      # one group
    nix develop -c python3 tools/mutants/run.py --match subcontext   # names that contain the text
    nix develop -c python3 tools/mutants/run.py --list               # the entries, without running

`--jobs N` (8 by default) is the number of copies of the tree that are built and tested at the
same time; each has its own target directory under `target/mutants/`, at a stable path, so a
second run builds incrementally. `--time-limit S` (120) is the least time a test run gets; it
gets ten times what it took on the unchanged copy if that is more. `--verbose` quotes the output
of what was not killed; the output of every entry is kept in `target/mutants/log/`.

First the tool checks that every fragment occurs exactly once in its file, then it runs every
test invocation that the selected entries name on the unchanged copy. Then the positive control
runs (a change that every test of planning notices); if it is not killed, no verdict counts.
The exit status is 0 when every entry was killed, 1 when one survived or was invalid, and 2 when
nothing can be said (a stale fragment, failing tests on the unchanged copy, the control, a stop).

## What an outcome means

An entry names `cargo test` invocations, narrowest first, which are built and run in order.

- **killed**: an invocation failed and its output names a failing test;
- **survived**: every invocation passed;
- **invalid**: an invocation does not build, does not end in time, or fails without naming a
  test. Lints are not run.

A survivor asks one question: is there an input that only the broken check refuses? If not, the
change is equivalent and the entry goes (with a line below). If there is and no test uses it, a
test is missing: it goes into `tests/requirements_*.rs` or into the module. If the original code
is what is wrong, that is a finding to report, not an entry to change.

## Groups

`solver` (the activation rules, the verifier), `cli` (the parser of the role launcher, the help,
declared options), `planner` (scopes of subcontexts, fallback, locals, order of steps, issues),
`definitions` (keys, binding identity, overrides, `validate`, axes), `functoid` (composition,
annotations, factories), `provisioning` (producing, releasing, locators, lifecycles),
`subcontext` (runs), `verify` (what a report says), `fork`, `macros` (`drist-macros`), `roles`
(the role launcher: the command line and its refusals, the steps of a launch and the table of
failures, what must be awaited, the shutdown initiator, the log, the bundled roles, the wiring
check, the exit status of `main`; `docs/roles.md` and Gore's launcher mutants) and `latch` (what
the requests to stop are made of). A rule of the latch whose breaking makes a test wait forever
has no entry: a test that does not end proves nothing. The entry of `main` names
`tests/roles_shop.rs`, which builds the example binary with a cargo of its own; that works in the
copies of the tree.

Removed as equivalent: "check: a selection that leaves no role passes on". Verification refuses
a run without roots, so `App::check` refuses such a selection all the same.
