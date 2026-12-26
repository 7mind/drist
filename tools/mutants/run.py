#!/usr/bin/env python3
"""Checks that the tests notice a fixed list of deliberate defects (mutation testing).

Every entry of mutants.py replaces one fragment of one file of the library. The change is made in
a copy of the tree under target/mutants, never in the working tree. The copy is built with the
test targets that the entry names, and those tests are run with a time limit:

- killed: cargo failed and its output names a failing test;
- survived: cargo succeeded;
- invalid: anything else (the change does not build, the tests did not end in time, or cargo
  failed without naming a test).

    python3 tools/mutants/run.py                     every entry
    python3 tools/mutants/run.py --only '<name>'     one entry, by its exact name
    python3 tools/mutants/run.py --group planner     the entries of one group
    python3 tools/mutants/run.py --match subcontext  the entries whose name contains the text
    python3 tools/mutants/run.py --list              the selected entries, without running them

The exit status is 0 when every selected entry was killed, 1 when one survived or was invalid,
and 2 when nothing can be said: a fragment does not occur exactly once in its file, the tests
fail on the unchanged copy, the positive control was not killed, or the run was stopped. cargo
is taken from PATH (run the tool inside `nix develop`).

After tools/mutants/run.py of dicxx and internal/tools/mutate/main.go of Gore (both MIT licence,
Copyright (c) 2026 Septimal Mind).
"""
import argparse
import concurrent.futures
import os
import queue
import re
import shutil
import signal
import subprocess
import sys
import threading
import time

# the tool leaves nothing in the working tree, not even compiled Python
sys.dont_write_bytecode = True

import mutants  # noqa: E402  (after the line above on purpose)

ROOT = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__))))
# SCRATCH holds one copy of the tree and one target directory per job, at stable paths, so that
# cargo builds incrementally from one run to the next.
SCRATCH = os.path.join(ROOT, 'target', 'mutants')
DEFAULT_JOBS = 8
# A test run may take TIME_FACTOR times what it took on the unchanged copy, and at least
# TIME_LIMIT seconds (the default of an option), before it counts as one that does not end.
TIME_FACTOR = 10
TIME_LIMIT = 120
# BUILD_TIME_LIMIT bounds the build of the tests of one entry.
BUILD_TIME_LIMIT = 1800
# BASELINE_TIME_LIMIT bounds a test run on the unchanged copy, where its time is measured.
BASELINE_TIME_LIMIT = 1800
# TERMINATION_GRACE is how long a command that is asked to end gets before it is killed.
TERMINATION_GRACE = 5
# SHOWN_LINES is how much of the output of cargo a report quotes.
SHOWN_LINES = 15

EXIT_ALL_KILLED = 0
EXIT_NOT_KILLED = 1
EXIT_UNUSABLE = 2

KILLED = 'killed'
SURVIVED = 'survived'
INVALID = 'invalid'

# the lines of libtest that name a failing test, a doc test included
FAILED_TEST = re.compile(r'^test (.+?) \.\.\. FAILED\s*$', re.MULTILINE)
FAILED_STDOUT = re.compile(r'^---- (.+?) stdout ----\s*$', re.MULTILINE)
# a test that overflows its stack aborts the process before libtest reports it
OVERFLOW = re.compile(r"^thread '(.+?)' has overflowed its stack", re.MULTILINE)


class Unusable(Exception):
    """Unusable says why the tool cannot give a verdict at all."""


class Outcome:
    """Outcome is what happened to one entry: `kind` is KILLED, SURVIVED or INVALID."""

    def __init__(self, kind, detail, output):
        self.kind = kind
        self.detail = detail
        self.output = output
        self.seconds = 0.0


class Processes:
    """Processes runs commands in process groups of their own, so that all of them can be stopped."""

    def __init__(self):
        self._lock = threading.Lock()
        self._running = set()
        self._stopping = False

    def run(self, command, directory, environment, limit):
        """run returns the exit status and the output; the status is None when the limit passed."""
        with self._lock:
            if self._stopping:
                raise Unusable('stopped')
            process = subprocess.Popen(command, cwd=directory, env=environment, stdin=subprocess.DEVNULL,
                                       stdout=subprocess.PIPE, stderr=subprocess.STDOUT, encoding='utf-8',
                                       errors='replace', start_new_session=True)
            self._running.add(process)
        try:
            try:
                output, _ = process.communicate(timeout=limit)
                return process.returncode, output
            except subprocess.TimeoutExpired:
                self._stop([process])
                output, _ = process.communicate()
                return None, output
        except BaseException:
            self._stop([process])
            raise
        finally:
            with self._lock:
                self._running.discard(process)

    def stop_all(self):
        with self._lock:
            self._stopping = True
            running = list(self._running)
        self._stop(running)

    @staticmethod
    def _stop(processes):
        def send(process, signal_number):
            try:
                os.killpg(process.pid, signal_number)
            except ProcessLookupError:
                pass

        for process in processes:
            send(process, signal.SIGTERM)
        deadline = time.monotonic() + TERMINATION_GRACE
        for process in processes:
            try:
                process.wait(timeout=max(0.0, deadline - time.monotonic()))
            except subprocess.TimeoutExpired:
                send(process, signal.SIGKILL)
                process.wait()


PROCESSES = Processes()


def tracked_files():
    """tracked_files lists the files that git knows: tracked, and untracked but not ignored."""
    output = subprocess.run(['git', 'ls-files', '-z', '--cached', '--others', '--exclude-standard'], cwd=ROOT,
                            check=True, stdout=subprocess.PIPE).stdout.decode('utf-8')
    files = sorted({name for name in output.split('\0') if name})
    # a tracked file that was deleted in the working tree is not part of it
    return [name for name in files if os.path.isfile(os.path.join(ROOT, name))]


def read(path):
    with open(path, encoding='utf-8') as file:
        return file.read()


def write(path, text):
    with open(path, 'w', encoding='utf-8') as file:
        file.write(text)


class Job:
    """Job is one copy of the tree with a target directory of its own."""

    def __init__(self, number, files):
        self.directory = os.path.join(SCRATCH, 'job-%d' % number)
        self.tree = os.path.join(self.directory, 'tree')
        self.environment = dict(os.environ, CARGO_TARGET_DIR=os.path.join(self.directory, 'target'),
                                CARGO_TERM_COLOR='never', RUST_BACKTRACE='0')
        self._sync(files)

    def _sync(self, files):
        """_sync makes the copy equal to the working tree; an unchanged file keeps its time, so
        that cargo does not rebuild what did not change."""
        wanted = set(files)
        for name in files:
            source = os.path.join(ROOT, name)
            destination = os.path.join(self.tree, name)
            if os.path.isfile(destination) and not os.path.islink(destination):
                with open(source, 'rb') as a, open(destination, 'rb') as b:
                    if a.read() == b.read():
                        continue
            os.makedirs(os.path.dirname(destination), exist_ok=True)
            if os.path.lexists(destination):
                os.remove(destination)
            shutil.copy2(source, destination, follow_symlinks=False)
        for directory, _, names in os.walk(self.tree, topdown=False):
            for name in names:
                path = os.path.join(directory, name)
                if os.path.relpath(path, self.tree) not in wanted:
                    os.remove(path)
            if directory != self.tree and not os.listdir(directory):
                os.rmdir(directory)

    def cargo(self, arguments, limit):
        return PROCESSES.run(['cargo'] + arguments, self.tree, self.environment, limit)


def failing_tests(output):
    names = FAILED_TEST.findall(output) + FAILED_STDOUT.findall(output) + OVERFLOW.findall(output)
    unique = []
    for name in names:
        if name not in unique:
            unique.append(name)
    return unique


def tail(output):
    return '\n'.join(output.rstrip().splitlines()[-SHOWN_LINES:])


def baseline(job, tests):
    """baseline builds and runs the tests on the unchanged copy and returns their time."""
    status, output = job.cargo(['test', '--no-run'] + tests, BUILD_TIME_LIMIT)
    if status != 0:
        raise Unusable('the unchanged copy does not build with %s:\n%s' % (' '.join(tests), tail(output)))
    started = time.monotonic()
    status, output = job.cargo(['test'] + tests, BASELINE_TIME_LIMIT)
    seconds = time.monotonic() - started
    if status != 0:
        raise Unusable('the tests %s fail on the unchanged copy:\n%s' % (' '.join(tests), tail(output)))
    return seconds


def try_entry(job, entry, limits):
    """try_entry applies the entry, builds and runs its test invocations in order until one kills
    it, and restores the file. A later invocation that does not build makes the entry invalid
    although an earlier one built: the change does not build everywhere it should."""
    path = os.path.join(job.tree, entry.file)
    original = read(path)
    write(path, original.replace(entry.old, entry.new, 1))
    outputs = []
    try:
        for tests in entry.tests:
            status, output = job.cargo(['test', '--no-run'] + list(tests), BUILD_TIME_LIMIT)
            if status != 0:
                outputs.append(output)
                return Outcome(INVALID, 'does not build (%s)' % ' '.join(tests), '\n'.join(outputs))
            limit = limits[tests]
            status, output = job.cargo(['test'] + list(tests), limit)
            outputs.append(output)
            if status is None:
                return Outcome(INVALID, 'did not end within %d s' % limit, '\n'.join(outputs))
            if status == 0:
                continue
            names = failing_tests(output)
            if not names:
                return Outcome(INVALID, 'cargo failed without naming a test', '\n'.join(outputs))
            shown = names[0] if len(names) == 1 else '%s and %d more' % (names[0], len(names) - 1)
            return Outcome(KILLED, shown, '\n'.join(outputs))
        return Outcome(SURVIVED, '', '\n'.join(outputs))
    finally:
        write(path, original)


def stale_entries(entries):
    stale = []
    for entry in entries:
        path = os.path.join(ROOT, entry.file)
        if not os.path.isfile(path):
            stale.append((entry, 'no such file'))
            continue
        count = read(path).count(entry.old)
        if count != 1:
            stale.append((entry, 'the fragment occurs %d times' % count))
    return stale


def select(arguments):
    entries = list(mutants.MUTANTS)
    names = [entry.name for entry in entries]
    duplicates = sorted({name for name in names if names.count(name) > 1})
    if duplicates:
        raise Unusable('names given to more than one entry: %s' % ', '.join(duplicates))
    if arguments.only:
        unknown = [name for name in arguments.only if name not in names]
        if unknown:
            raise Unusable('no entry has the name %s' % ', '.join(repr(name) for name in unknown))
        entries = [entry for entry in entries if entry.name in arguments.only]
    if arguments.group:
        unknown = [group for group in arguments.group if group not in mutants.GROUPS]
        if unknown:
            raise Unusable('no group %s; the groups are %s' % (', '.join(unknown), ', '.join(mutants.GROUPS)))
        entries = [entry for entry in entries if entry.group in arguments.group]
    for text in arguments.match:
        entries = [entry for entry in entries if text in entry.name]
    return entries


def log_path(entry):
    slug = re.sub(r'[^A-Za-z0-9]+', '-', '%s-%s' % (entry.group, entry.name)).strip('-')
    return os.path.join(SCRATCH, 'log', slug + '.txt')


def run(arguments):
    entries = select(arguments)
    if arguments.list:
        for entry in entries:
            print('%-12s %s' % (entry.group, entry.name))
        print('%d entries' % len(entries))
        return EXIT_ALL_KILLED
    if not entries:
        raise Unusable('no entry is selected')

    stale = stale_entries(entries)
    if stale:
        for entry, why in stale:
            print('STALE   %s: %s (%s)' % (entry.name, why, entry.file))
        raise Unusable('%d entries do not fit the code' % len(stale))

    jobs_wanted = max(1, min(arguments.jobs, len(entries)))
    files = tracked_files()
    os.makedirs(os.path.join(SCRATCH, 'log'), exist_ok=True)
    print('copying the tree into %d work directories under %s' % (jobs_wanted, os.path.relpath(SCRATCH, ROOT)))
    jobs = [Job(number, files) for number in range(jobs_wanted)]

    # the unchanged copies: every job builds what its entries need, and the tests are timed once
    test_sets = []
    for entry in entries:
        for tests in entry.tests:
            if tests not in test_sets:
                test_sets.append(tests)
    print('running %d sets of tests on the unchanged copy' % len(test_sets))
    times = {}
    available = queue.Queue()
    for job in jobs:
        available.put(job)

    def measure(tests):
        job = available.get()
        try:
            return tests, baseline(job, list(tests))
        finally:
            available.put(job)

    with concurrent.futures.ThreadPoolExecutor(max_workers=len(jobs)) as pool:
        for tests, seconds in pool.map(measure, test_sets):
            times[tests] = seconds

    # the positive control goes first; when it is not killed, no verdict counts
    entries.sort(key=lambda entry: not entry.control)
    results = []
    lock = threading.Lock()
    started = time.monotonic()

    def attempt(entry):
        job = available.get()
        try:
            limits = {tests: int(max(arguments.time_limit, TIME_FACTOR * times[tests])) for tests in entry.tests}
            began = time.monotonic()
            outcome = try_entry(job, entry, limits)
            outcome.seconds = time.monotonic() - began
        finally:
            available.put(job)
        with lock:
            results.append((entry, outcome))
            write(log_path(entry), outcome.output)
            print('%-8s %-12s %s  (%s%.0f s)' % (outcome.kind.upper(), entry.group, entry.name,
                                                 outcome.detail + ', ' if outcome.detail else '', outcome.seconds),
                  flush=True)
            if arguments.verbose and outcome.kind != KILLED:
                print('    ' + tail(outcome.output).replace('\n', '\n    '))
        return outcome

    controls = [entry for entry in entries if entry.control]
    for control in controls:
        if attempt(control).kind != KILLED:
            raise Unusable('the positive control %r was not killed: the tool is broken' % control.name)
    rest = [entry for entry in entries if not entry.control]
    with concurrent.futures.ThreadPoolExecutor(max_workers=len(jobs)) as pool:
        for future in [pool.submit(attempt, entry) for entry in rest]:
            future.result()

    summary(results, time.monotonic() - started)
    if all(outcome.kind == KILLED for _, outcome in results):
        return EXIT_ALL_KILLED
    return EXIT_NOT_KILLED


def summary(results, seconds):
    order = {entry.name: i for i, entry in enumerate(mutants.MUTANTS)}
    results.sort(key=lambda pair: order[pair[0].name])
    print()
    print('%-12s %8s %8s %8s %8s' % ('group', 'entries', 'killed', 'survived', 'invalid'))
    for group in mutants.GROUPS + ['total']:
        chosen = [outcome for entry, outcome in results if group in ('total', entry.group)]
        if not chosen:
            continue
        counts = [sum(1 for outcome in chosen if outcome.kind == kind) for kind in (KILLED, SURVIVED, INVALID)]
        print('%-12s %8d %8d %8d %8d' % (group, len(chosen), counts[0], counts[1], counts[2]))
    for entry, outcome in results:
        if outcome.kind != KILLED:
            print('%s: %s / %s (%s) -- output in %s' % (outcome.kind.upper(), entry.group, entry.name, entry.file,
                                                         os.path.relpath(log_path(entry), ROOT)))
    print('%d entries in %.0f s' % (len(results), seconds))


def main():
    parser = argparse.ArgumentParser(description='Checks that the tests notice a fixed list of deliberate defects.')
    parser.add_argument('--only', action='append', default=[], metavar='NAME', help='the entry with this exact name')
    parser.add_argument('--group', action='append', default=[], metavar='GROUP', help='the entries of this group')
    parser.add_argument('--match', action='append', default=[], metavar='TEXT',
                        help='the entries whose name contains this text')
    parser.add_argument('--list', action='store_true', help='list the selected entries and stop')
    parser.add_argument('--jobs', type=int, default=DEFAULT_JOBS, metavar='N',
                        help='copies of the tree that are built and tested at the same time (%d)' % DEFAULT_JOBS)
    parser.add_argument('--time-limit', type=int, default=TIME_LIMIT, metavar='SECONDS',
                        help='the least time a test run gets (%d); it gets %d times what it took on the unchanged '
                             'copy if that is more' % (TIME_LIMIT, TIME_FACTOR))
    parser.add_argument('--verbose', action='store_true', help='quote the output of what survived or was invalid')
    arguments = parser.parse_args()

    def stop(signal_number, _frame):
        PROCESSES.stop_all()
        raise KeyboardInterrupt

    signal.signal(signal.SIGTERM, stop)
    try:
        return run(arguments)
    except Unusable as reason:
        print('no verdict: %s' % reason, file=sys.stderr)
        return EXIT_UNUSABLE
    except KeyboardInterrupt:
        PROCESSES.stop_all()
        print('no verdict: stopped', file=sys.stderr)
        return EXIT_UNUSABLE


if __name__ == '__main__':
    sys.exit(main())
