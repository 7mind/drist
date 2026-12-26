//! The recorded answers of Gore's solver, `tests/corpus/gore-solver-742f5dd.txt.gz`: a reader of
//! its grammar, which refuses every line the grammar does not expect, and the replay.

use super::super::{
    Activation, Binding, Compiled, Finding, Issue, IssueKind, Kind, Point, Problem, Solution,
    Status, Verdict, VerifyOptions,
};
use super::support::corpus_text;

const CORPUS: &str = "gore-solver-742f5dd.txt.gz";
const CORPUS_NAME: &str = "gore-solver";
const FORMAT_VERSION: &str = "1";
/// Stands for none, for an unset axis and for an empty list that is one token.
const ABSENT: &str = "-";
const REVISION_DIGITS: usize = 40;
const DIGEST_DIGITS: usize = 64;
/// Problems with at least this many keys take long in a debug build.
const LARGE_PROBLEM_KEYS: usize = 10_000;

const KINDS: [(&str, Kind); 3] = [
    ("define", Kind::Define),
    ("mutate", Kind::Mutate),
    ("element", Kind::Element),
];
const STATUSES: [(&str, Status); 5] = [
    ("u", Status::Unreached),
    ("b", Status::Bound),
    ("i", Status::Imported),
    ("d", Status::Delegated),
    ("f", Status::Failed),
];
const ISSUES: [(&str, IssueKind); 6] = [
    ("missing", IssueKind::Missing),
    ("conflict", IssueKind::Conflict),
    ("undetermined-element", IssueKind::UndeterminedElement),
    ("undetermined-mutator", IssueKind::UndeterminedMutator),
    (
        "mutator-without-definition",
        IssueKind::MutatorWithoutDefinition,
    ),
    ("cycle", IssueKind::Cycle),
];
const FLAGS: [(&str, bool); 2] = [("0", false), ("1", true)];

pub struct Header {
    pub revision: String,
    pub problems: usize,
    pub solutions: usize,
    pub verdicts: usize,
}

pub struct Solved {
    pub line: usize,
    pub activation: Activation,
    pub solution: Solution,
}

pub struct Verified {
    pub line: usize,
    pub budget: usize,
    /// `all_findings` holds what Gore's OnFinding received.
    pub verdict: Verdict,
}

pub struct Record {
    pub name: String,
    pub problem: Problem,
    pub excluded: Vec<Vec<Point>>,
    pub solved: Vec<Solved>,
    pub verified: Vec<Verified>,
}

pub struct Corpus {
    pub header: Header,
    pub records: Vec<Record>,
}

type Parsed<T> = Result<T, String>;

/// The tokens of one line, consumed from the first to the last.
struct Fields<'a> {
    line: usize,
    tokens: Vec<&'a str>,
    next: usize,
}

impl<'a> Fields<'a> {
    fn fail<T>(&self, what: String) -> Parsed<T> {
        Err(format!("line {}: {what}", self.line))
    }

    fn more(&self) -> bool {
        self.next < self.tokens.len()
    }

    fn at(&self, word: &str) -> bool {
        self.more() && self.tokens[self.next] == word
    }

    fn token(&mut self) -> Parsed<&'a str> {
        if !self.more() {
            return self.fail("the line ends too early".to_string());
        }
        self.next += 1;
        Ok(self.tokens[self.next - 1])
    }

    fn word(&mut self, expected: &str) -> Parsed<()> {
        let found = self.token()?;
        if found != expected {
            return self.fail(format!("{found:?} where {expected:?} is expected"));
        }
        Ok(())
    }

    fn end(&self) -> Parsed<()> {
        if self.more() {
            return self.fail(format!(
                "unexpected {:?} at the end of the line",
                self.tokens[self.next]
            ));
        }
        Ok(())
    }

    /// A decimal number without a sign and without leading zeros.
    fn number_of(&self, token: &str) -> Parsed<usize> {
        let canonical = !token.is_empty()
            && token.bytes().all(|b| b.is_ascii_digit())
            && (token.len() == 1 || !token.starts_with('0'));
        match token.parse::<usize>() {
            Ok(n) if canonical => Ok(n),
            _ => self.fail(format!("{token:?} is not a number")),
        }
    }

    fn num(&mut self) -> Parsed<usize> {
        let t = self.token()?;
        self.number_of(t)
    }

    fn opt(&mut self) -> Parsed<Option<usize>> {
        let t = self.token()?;
        if t == ABSENT {
            Ok(None)
        } else {
            self.number_of(t).map(Some)
        }
    }

    /// Numbers up to the given word, which stays, or up to the end of the line.
    fn nums(&mut self, until: &str) -> Parsed<Vec<usize>> {
        let mut out = Vec::new();
        while self.more() && !self.at(until) {
            out.push(self.num()?);
        }
        Ok(out)
    }

    fn expect(&self, count: usize) -> Parsed<()> {
        if self.tokens.len() - self.next < count {
            return self.fail("the line ends too early".to_string());
        }
        Ok(())
    }

    fn opts(&mut self, count: usize) -> Parsed<Vec<Option<usize>>> {
        self.expect(count)?;
        (0..count).map(|_| self.opt()).collect()
    }

    /// A list that is one token.
    fn list(&mut self) -> Parsed<Vec<usize>> {
        let t = self.token()?;
        if t == ABSENT {
            return Ok(Vec::new());
        }
        t.split(',').map(|n| self.number_of(n)).collect()
    }

    fn points(&mut self, until: &str) -> Parsed<Vec<Point>> {
        let mut out = Vec::new();
        while self.more() && !self.at(until) {
            let t = self.token()?;
            let Some((axis, choice)) = t.split_once(':') else {
                return self.fail(format!("{t:?} is not a point"));
            };
            out.push(Point {
                axis: self.number_of(axis)?,
                choice: self.number_of(choice)?,
            });
        }
        Ok(out)
    }

    fn value<V: Copy>(&mut self, names: &[(&str, V)]) -> Parsed<V> {
        let t = self.token()?;
        match names.iter().find(|(name, _)| *name == t) {
            Some(&(_, v)) => Ok(v),
            None => self.fail(format!("unknown token {t:?}")),
        }
    }

    fn values<V: Copy>(&mut self, names: &[(&str, V)], count: usize) -> Parsed<Vec<V>> {
        self.expect(count)?;
        (0..count).map(|_| self.value(names)).collect()
    }

    fn digits(&mut self, count: usize) -> Parsed<String> {
        let t = self.token()?;
        if t.len() != count
            || !t
                .bytes()
                .all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
        {
            return self.fail(format!(
                "{t:?} is not a hexadecimal number of {count} digits"
            ));
        }
        Ok(t.to_string())
    }

    fn issue(&mut self) -> Parsed<Issue> {
        let kind = self.value(&ISSUES)?;
        self.word("key")?;
        let key = self.num()?;
        self.word("bindings")?;
        let bindings = self.nums("axis")?;
        self.word("axis")?;
        let axis = self.opt()?;
        self.word("cycle")?;
        let cycle = self.nums("cube")?;
        Ok(Issue {
            kind,
            key,
            bindings,
            axis,
            cycle,
        })
    }

    fn finding(&mut self, axes: usize) -> Parsed<Finding> {
        let issue = self.issue()?;
        self.word("cube")?;
        let cube = self.opts(axes)?;
        self.word("example")?;
        let example = self.opts(axes)?;
        self.word("regions")?;
        let regions = self.num()?;
        self.end()?;
        Ok(Finding {
            issue,
            cube,
            example,
            regions,
        })
    }
}

struct Reader<'a> {
    lines: Vec<&'a str>,
    next: usize,
}

impl<'a> Reader<'a> {
    fn new(text: &'a str) -> Parsed<Reader<'a>> {
        let Some(body) = text.strip_suffix('\n') else {
            return Err("the last line is not terminated".to_string());
        };
        Ok(Reader {
            lines: body.split('\n').collect(),
            next: 0,
        })
    }

    fn done(&self) -> bool {
        self.next == self.lines.len()
    }

    fn at(&self, keyword: &str) -> bool {
        !self.done() && self.lines[self.next].split(' ').next() == Some(keyword)
    }

    fn take(&mut self, keyword: &str) -> Parsed<Fields<'a>> {
        if self.done() {
            return Err(format!(
                "line {}: the text ends where a line {keyword:?} is expected",
                self.next + 1
            ));
        }
        let line = self.next + 1;
        let text = self.lines[self.next];
        self.next += 1;
        let tokens: Vec<&str> = text.split(' ').collect();
        let mut f = Fields {
            line,
            tokens,
            next: 0,
        };
        if f.tokens.iter().any(|t| t.is_empty()) {
            return f
                .fail("tokens are separated by single spaces and no line is empty".to_string());
        }
        f.word(keyword)?;
        Ok(f)
    }

    fn header(&mut self) -> Parsed<Header> {
        let mut f = self.take("corpus")?;
        f.word(CORPUS_NAME)?;
        f.word(FORMAT_VERSION)?;
        f.end()?;
        let mut f = self.take("gore")?;
        let revision = f.digits(REVISION_DIGITS)?;
        f.end()?;
        let mut f = self.take("recorder")?;
        f.digits(DIGEST_DIGITS)?;
        f.end()?;
        let mut f = self.take("seeds")?;
        for word in ["problems", "activations", "scale"] {
            f.word(word)?;
            f.num()?;
        }
        f.end()?;
        let mut f = self.take("counts")?;
        f.word("problems")?;
        let problems = f.num()?;
        f.word("solutions")?;
        let solutions = f.num()?;
        f.word("verdicts")?;
        let verdicts = f.num()?;
        f.end()?;
        Ok(Header {
            revision,
            problems,
            solutions,
            verdicts,
        })
    }

    fn record(&mut self) -> Parsed<Record> {
        let mut f = self.take("problem")?;
        let name = f.token()?.to_string();
        if !name
            .bytes()
            .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
        {
            return f.fail(format!("{name:?} is not a name"));
        }
        f.end()?;
        let mut f = self.take("axes")?;
        let axes = f.nums("")?;
        let mut f = self.take("keys")?;
        let keys = f.num()?;
        f.end()?;
        let mut f = self.take("sets")?;
        let is_set = f.values(&FLAGS, keys)?;
        f.end()?;
        let mut f = self.take("provided")?;
        let provided = f.values(&FLAGS, keys)?;
        f.end()?;
        let mut f = self.take("fallback")?;
        let fallback = f.opts(keys)?;
        f.end()?;
        let mut f = self.take("roots")?;
        let roots = f.nums("")?;
        let mut bindings = Vec::new();
        while self.at("binding") {
            let mut f = self.take("binding")?;
            let key = f.num()?;
            let kind = f.value(&KINDS)?;
            f.word("tags")?;
            let tags = f.points("deps")?;
            f.word("deps")?;
            let deps = f.nums("")?;
            bindings.push(Binding {
                key,
                kind,
                tags,
                deps,
            });
        }
        let mut excluded = Vec::new();
        while self.at("exclusion") {
            let mut f = self.take("exclusion")?;
            let points = f.points("")?;
            if points.is_empty() {
                return f.fail("an exclusion has at least one point".to_string());
            }
            excluded.push(points);
        }
        let n_axes = axes.len();
        let n_bindings = bindings.len();
        let problem = Problem {
            axes,
            keys,
            bindings,
            is_set,
            provided,
            fallback,
            roots,
        };

        let mut solved = Vec::new();
        while self.at("solve") {
            let mut f = self.take("solve")?;
            let line = f.line;
            let activation = f.opts(n_axes)?;
            f.end()?;
            let mut f = self.take("status")?;
            let status = f.values(&STATUSES, keys)?;
            f.end()?;
            let mut f = self.take("def")?;
            let def = f.opts(keys)?;
            f.end()?;
            let mut f = self.take("mutators")?;
            let mutators = (0..keys).map(|_| f.list()).collect::<Parsed<Vec<_>>>()?;
            f.end()?;
            let mut f = self.take("members")?;
            let members = (0..keys).map(|_| f.list()).collect::<Parsed<Vec<_>>>()?;
            f.end()?;
            let mut f = self.take("order")?;
            let order = f.nums("")?;
            let mut f = self.take("parent")?;
            let parent = f.opts(keys)?;
            f.end()?;
            let mut f = self.take("undetermined")?;
            let undetermined = f.nums("")?;
            let mut issues = Vec::new();
            while self.at("issue") {
                let mut f = self.take("issue")?;
                issues.push(f.issue()?);
                f.end()?;
            }
            solved.push(Solved {
                line,
                activation,
                solution: Solution {
                    status,
                    def,
                    mutators,
                    members,
                    order,
                    parent,
                    undetermined,
                    issues,
                },
            });
        }
        let mut verified = Vec::new();
        while self.at("verify") {
            let mut f = self.take("verify")?;
            let line = f.line;
            f.word("budget")?;
            let budget = f.num()?;
            f.end()?;
            let mut findings = Vec::new();
            while self.at("finding") {
                findings.push(self.take("finding")?.finding(n_axes)?);
            }
            let mut all_findings = Vec::new();
            while self.at("on-finding") {
                all_findings.push(self.take("on-finding")?.finding(n_axes)?);
            }
            let mut f = self.take("reached")?;
            let reached = f.values(&FLAGS, keys)?;
            f.end()?;
            let mut f = self.take("used")?;
            let used = f.values(&FLAGS, n_bindings)?;
            f.end()?;
            let mut f = self.take("unused")?;
            let unused = f.nums("")?;
            let mut f = self.take("incomplete")?;
            let incomplete = f.value(&FLAGS)?;
            f.end()?;
            let mut f = self.take("examined")?;
            let examined = f.num()?;
            f.end()?;
            verified.push(Verified {
                line,
                budget,
                verdict: Verdict {
                    findings,
                    all_findings,
                    reached,
                    used,
                    unused,
                    incomplete,
                    examined,
                },
            });
        }
        self.take("end")?.end()?;
        Ok(Record {
            name,
            problem,
            excluded,
            solved,
            verified,
        })
    }
}

/// Reads a corpus. The error names the line that the grammar does not allow.
pub fn parse(text: &str) -> Parsed<Corpus> {
    let mut reader = Reader::new(text)?;
    let header = reader.header()?;
    let mut records = Vec::new();
    let (mut solutions, mut verdicts) = (0, 0);
    while !reader.done() {
        let record = reader.record()?;
        solutions += record.solved.len();
        verdicts += record.verified.len();
        records.push(record);
    }
    if header.problems != records.len()
        || header.solutions != solutions
        || header.verdicts != verdicts
    {
        return Err(format!(
            "the corpus has {} problems, {solutions} solutions and {verdicts} verdicts, its header counts {}, {} and {}",
            records.len(),
            header.problems,
            header.solutions,
            header.verdicts
        ));
    }
    Ok(Corpus { header, records })
}

/// The first field in which two solutions differ.
fn solution_difference(gore: &Solution, here: &Solution) -> Option<&'static str> {
    [
        ("status", gore.status == here.status),
        ("def", gore.def == here.def),
        ("mutators", gore.mutators == here.mutators),
        ("members", gore.members == here.members),
        ("order", gore.order == here.order),
        ("parent", gore.parent == here.parent),
        ("undetermined", gore.undetermined == here.undetermined),
        ("issues", gore.issues == here.issues),
    ]
    .into_iter()
    .find(|(_, same)| !same)
    .map(|(field, _)| field)
}

/// The first field in which two verdicts differ.
fn verdict_difference(gore: &Verdict, here: &Verdict) -> Option<&'static str> {
    [
        ("findings", gore.findings == here.findings),
        ("all_findings", gore.all_findings == here.all_findings),
        ("reached", gore.reached == here.reached),
        ("used", gore.used == here.used),
        ("unused", gore.unused == here.unused),
        ("incomplete", gore.incomplete == here.incomplete),
        ("examined", gore.examined == here.examined),
    ]
    .into_iter()
    .find(|(_, same)| !same)
    .map(|(field, _)| field)
}

#[derive(Default)]
struct Replay {
    solutions: usize,
    verdicts: usize,
    problems: usize,
    mismatches: Vec<String>,
}

fn replay_record(record: &Record, out: &mut Replay) {
    out.problems += 1;
    let compiled = match Compiled::new(record.problem.clone()) {
        Ok(c) => c,
        Err(e) => {
            out.mismatches
                .push(format!("problem {}: refused: {e}", record.name));
            return;
        }
    };
    for s in &record.solved {
        out.solutions += 1;
        match compiled.solve(&s.activation) {
            Err(e) => out.mismatches.push(format!(
                "problem {} line {}: solve refused: {e}",
                record.name, s.line
            )),
            Ok(here) => {
                if let Some(field) = solution_difference(&s.solution, &here) {
                    out.mismatches.push(format!(
                        "problem {} line {} (solve {:?}): {field} differs\n  gore: {:?}\n  here: {:?}",
                        record.name, s.line, s.activation, s.solution, here
                    ));
                }
            }
        }
    }
    for v in &record.verified {
        out.verdicts += 1;
        let options = VerifyOptions {
            excluded: record.excluded.clone(),
            budget: v.budget,
            keep_all_findings: true,
        };
        match compiled.verify(&options) {
            Err(e) => out.mismatches.push(format!(
                "problem {} line {}: verify refused: {e}",
                record.name, v.line
            )),
            Ok(here) => {
                if let Some(field) = verdict_difference(&v.verdict, &here) {
                    out.mismatches.push(format!(
                        "problem {} line {} (verify budget {}): {field} differs\n  gore: {:?}\n  here: {:?}",
                        record.name, v.line, v.budget, v.verdict, here
                    ));
                }
            }
        }
    }
}

fn load() -> Corpus {
    parse(&corpus_text(CORPUS)).unwrap_or_else(|e| panic!("{CORPUS}: {e}"))
}

fn assert_no_mismatches(replay: &Replay) {
    const SHOWN: usize = 5;
    assert!(
        replay.mismatches.is_empty(),
        "{} answers differ from Gore's; the first:\n{}",
        replay.mismatches.len(),
        replay.mismatches[..replay.mismatches.len().min(SHOWN)].join("\n")
    );
}

/// Every question of the corpus about a problem of fewer than [`LARGE_PROBLEM_KEYS`] keys is asked
/// again, and every field of the answer is compared with what Gore answered.
#[test]
fn answers_as_gore_did() {
    let corpus = load();
    assert_eq!(corpus.header.problems, 2403);
    assert_eq!(corpus.header.solutions, 28827);
    assert_eq!(corpus.header.verdicts, 4803);
    let mut replay = Replay::default();
    let (mut imported, mut delegated, mut planned_cycles, mut found_cycles, mut incomplete) =
        (0, 0, 0, 0, 0);
    let mut large = 0;
    for record in &corpus.records {
        if record.problem.keys >= LARGE_PROBLEM_KEYS {
            large += 1;
            continue;
        }
        for s in &record.solved {
            imported += s
                .solution
                .status
                .iter()
                .filter(|&&st| st == Status::Imported)
                .count();
            delegated += s
                .solution
                .status
                .iter()
                .filter(|&&st| st == Status::Delegated)
                .count();
            planned_cycles += s
                .solution
                .issues
                .iter()
                .filter(|i| i.kind == IssueKind::Cycle)
                .count();
        }
        for v in &record.verified {
            found_cycles += v
                .verdict
                .findings
                .iter()
                .filter(|f| f.issue.kind == IssueKind::Cycle)
                .count();
            incomplete += usize::from(v.verdict.incomplete);
        }
        replay_record(record, &mut replay);
    }
    eprintln!(
        "compared {} solutions and {} verdicts of {} problems with Gore {}: {} answers differ",
        replay.solutions,
        replay.verdicts,
        replay.problems,
        corpus.header.revision,
        replay.mismatches.len()
    );
    assert_no_mismatches(&replay);
    assert_eq!(
        large, 1,
        "one problem is left to the test of the large problems"
    );
    assert_eq!(replay.problems + large, corpus.header.problems);
    assert_eq!(replay.solutions, corpus.header.solutions);
    assert_eq!(replay.verdicts + large, corpus.header.verdicts);
    // what the corpus is recorded for: without these the replay has lost its subject
    assert!(
        imported > 0 && delegated > 0 && planned_cycles > 0 && found_cycles > 0 && incomplete > 0
    );
}

/// The questions about the problems of [`LARGE_PROBLEM_KEYS`] keys or more.
#[test]
#[ignore = "about 75 seconds in debug; run with --release -- --ignored"]
fn answers_as_gore_did_for_large_problems() {
    let corpus = load();
    let mut replay = Replay::default();
    for record in &corpus.records {
        if record.problem.keys >= LARGE_PROBLEM_KEYS {
            replay_record(record, &mut replay);
        }
    }
    assert_no_mismatches(&replay);
    assert_eq!(replay.verdicts, 1);
}

#[test]
fn the_reader_refuses_what_the_grammar_does_not_allow() {
    let header = "corpus gore-solver 1\ngore 742f5ddd085f180423e81632705de8c88a2724f4\nrecorder 6e4752d339a13d6d046579b1574ac98a620f548b1849fd03f2aba49a64eb54a0\nseeds problems 1 activations 2 scale 3\n";
    let problem = "problem p\naxes 2\nkeys 1\nsets 0\nprovided 0\nfallback -\nroots 0\nbinding 0 define tags 0:1 deps\n";
    let solve =
        "solve -\nstatus b\ndef 0\nmutators -\nmembers -\norder 0\nparent -\nundetermined 0\n";
    let good = format!("{header}counts problems 1 solutions 1 verdicts 0\n{problem}{solve}end\n");
    let corpus = parse(&good).expect("a valid corpus");
    assert_eq!(corpus.records[0].solved[0].solution.undetermined, [0]);
    for (what, text) in [
        ("an unknown line", good.replace("end\n", "comment\nend\n")),
        ("an unknown kind", good.replace("define", "weak")),
        ("a leading zero", good.replace("roots 0", "roots 00")),
        (
            "a missing per-key value",
            good.replace("status b", "status"),
        ),
        (
            "an extra per-key value",
            good.replace("status b", "status b b"),
        ),
        ("two spaces", good.replace("roots 0", "roots  0")),
        ("a wrong count", good.replace("solutions 1", "solutions 2")),
        ("an unterminated line", good.trim_end().to_string()),
        (
            "an empty exclusion",
            good.replace("deps\nsolve", "deps\nexclusion\nsolve"),
        ),
    ] {
        assert!(parse(&text).is_err(), "{what} was accepted");
    }
}
