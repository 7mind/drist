//! Replays the answers of the command-line parser and the help formatter of
//! `io.7mind.izumi:fundamentals-platform_2.13:1.2.25`, recorded in
//! `tests/corpus/cli-upstream-1.2.25.txt.gz`.
//!
//! The corpus has comment lines (`# ...`), then one line per question:
//! `P <args> => <answer>` for a command line and `D <name> <text>` for the help of a schema.
//! Strings are written in hex, `.` for the empty string; a list joins them with commas, `-` for
//! the empty list. An answer is `OK <application>[ | <role> <arguments>]...`, each section as
//! `r=<raw>;f=<flags>;v=<name>:<value>,...;a=<free arguments>`, or `ERR <duplicated roles>`.

use std::collections::BTreeMap;
use std::fs::File;
use std::io::{BufRead, BufReader};

use drist::cli::{
    DuplicatedRoles, EntrypointArgs, GlobalArgsSchema, ParserDef, ParserSchema, RoleAppArgs,
    RoleParserSchema, make_docs, parse,
};

const CORPUS: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/tests/corpus/cli-upstream-1.2.25.txt.gz"
);
const COMMAND_LINES: usize = 34_425;
const HELP_SCHEMAS: usize = 6;
const MISMATCHES_SHOWN: usize = 5;

/// The names of the help schemas, in the order of the corpus.
const DOC_NAMES: [&str; HELP_SCHEMAS] = [
    "launcher",
    "empty",
    "global-doc",
    "roles-only",
    "whitespace",
    "options-no-doc",
];

struct Case {
    args: Vec<String>,
    upstream: String,
}

struct Corpus {
    header: Vec<String>,
    cases: Vec<Case>,
    docs: BTreeMap<String, String>,
}

fn encode(s: &str) -> String {
    if s.is_empty() {
        return ".".to_owned();
    }
    s.bytes().map(|b| format!("{b:02x}")).collect()
}

fn decode(s: &str) -> String {
    if s == "." {
        return String::new();
    }
    const HEX_DIGITS_PER_BYTE: usize = 2;
    let bytes: Vec<u8> = s
        .as_bytes()
        .chunks(HEX_DIGITS_PER_BYTE)
        .map(|pair| {
            let pair = std::str::from_utf8(pair)
                .ok()
                .filter(|p| p.len() == HEX_DIGITS_PER_BYTE);
            pair.and_then(|p| u8::from_str_radix(p, 16).ok())
                .unwrap_or_else(|| panic!("malformed hex {s:?}"))
        })
        .collect();
    String::from_utf8(bytes).unwrap_or_else(|e| panic!("hex {s:?} is not UTF-8: {e}"))
}

fn list<I: IntoIterator<Item = String>>(xs: I) -> String {
    let xs: Vec<String> = xs.into_iter().collect();
    if xs.is_empty() {
        "-".to_owned()
    } else {
        xs.join(",")
    }
}

fn entrypoint(a: &EntrypointArgs) -> String {
    format!(
        "r={};f={};v={};a={}",
        list(a.raw.iter().map(|s| encode(s))),
        list(a.flags.iter().map(|f| encode(&f.name))),
        list(
            a.values
                .iter()
                .map(|v| format!("{}:{}", encode(&v.name), encode(&v.value)))
        ),
        list(a.free_args.iter().map(|s| encode(s))),
    )
}

/// Renders the outcome of `parse` the way the driver renders an upstream answer.
fn canon(outcome: &Result<RoleAppArgs, DuplicatedRoles>) -> String {
    match outcome {
        Err(dup) => format!("ERR {}", list(dup.roles.iter().map(|r| encode(r)))),
        Ok(parsed) => {
            let mut s = format!("OK {}", entrypoint(&parsed.global_parameters));
            for r in &parsed.roles {
                s.push_str(&format!(
                    " | {} {}",
                    encode(&r.role),
                    entrypoint(&r.role_parameters)
                ));
            }
            s
        }
    }
}

fn load() -> Corpus {
    let file = File::open(CORPUS).unwrap_or_else(|e| panic!("{CORPUS}: {e}"));
    let reader = BufReader::new(flate2::read::GzDecoder::new(file));
    let mut corpus = Corpus {
        header: Vec::new(),
        cases: Vec::new(),
        docs: BTreeMap::new(),
    };
    for (n, line) in reader.lines().enumerate() {
        let line = line.unwrap_or_else(|e| panic!("line {}: {e}", n + 1));
        if let Some(comment) = line.strip_prefix("# ") {
            corpus.header.push(comment.to_owned());
        } else if let Some(rest) = line.strip_prefix("P ") {
            let (enc, answer) = rest
                .split_once(" => ")
                .unwrap_or_else(|| panic!("line {}: no answer in {line:?}", n + 1));
            let args = if enc == "-" {
                Vec::new()
            } else {
                enc.split(',').map(decode).collect()
            };
            corpus.cases.push(Case {
                args,
                upstream: answer.to_owned(),
            });
        } else if let Some(rest) = line.strip_prefix("D ") {
            let (name, enc) = rest
                .split_once(' ')
                .unwrap_or_else(|| panic!("line {}: no text in {line:?}", n + 1));
            corpus.docs.insert(name.to_owned(), decode(enc));
        } else {
            panic!("line {}: unexpected line {line:?}", n + 1);
        }
    }
    corpus
}

/// Reads the number that precedes `label` in the header line of the generator.
fn header_count(corpus: &Corpus, label: &str) -> usize {
    let generator = corpus
        .header
        .iter()
        .find_map(|h| h.strip_prefix("generator: "))
        .expect("the header names the generator");
    let words: Vec<&str> = generator.split_whitespace().collect();
    let label: Vec<&str> = label.split_whitespace().collect();
    let at = words
        .windows(label.len())
        .position(|w| w == label.as_slice())
        .unwrap_or_else(|| panic!("no {label:?} in {generator:?}"));
    assert!(at > 0, "no number before {label:?} in {generator:?}");
    words[at - 1]
        .parse()
        .unwrap_or_else(|e| panic!("{generator:?}: {e}"))
}

// Every recorded answer of the upstream parser.
#[test]
fn corpus() {
    let c = load();
    assert_eq!(header_count(&c, "command lines"), COMMAND_LINES);
    assert_eq!(c.cases.len(), COMMAND_LINES);
    let (mut with_roles, mut errs, mut mismatches) = (0, 0, 0);
    for case in &c.cases {
        let outcome = parse(&case.args);
        let got = canon(&outcome);
        match &outcome {
            Err(_) => errs += 1,
            Ok(parsed) if !parsed.roles.is_empty() => with_roles += 1,
            Ok(_) => {}
        }
        if got != case.upstream {
            mismatches += 1;
            if mismatches <= MISMATCHES_SHOWN {
                eprintln!(
                    "parse({:?})\n upstream: {}\n here:     {got}",
                    case.args, case.upstream
                );
            }
        }
    }
    assert!(
        errs > 0 && with_roles > 0,
        "the corpus lost its subject: {with_roles} with roles, {errs} with duplicated roles"
    );
    assert_eq!(mismatches, 0, "mismatches with upstream");
}

/// The schemas that the Scala driver of the corpus builds for the upstream formatter.
fn doc_schemas() -> BTreeMap<&'static str, ParserSchema> {
    let mut launcher = ParserDef::new();
    launcher.arg(
        "log-level-root",
        "ll",
        "root log level",
        "{trace|debug|info|warn|error|critical}",
    );
    launcher.arg("log-format", "lf", "log format", "{text|json}");
    launcher.flag("debug-dump-graph", "", "dump DI graph for debugging");
    launcher.arg(
        "use",
        "u",
        "activate a choice on functionality axis",
        "<axis>:<choice>",
    );

    let mut convert = ParserDef::new();
    convert.arg("quality", "q", "output quality", "<0..100>");
    convert.flag("force", "f", "overwrite the output");
    convert.arg("format", "", "output format", "{jpg|png}");
    convert.flag("quiet", "", "print nothing");

    let mut multiline = ParserDef::new();
    multiline.arg("alpha", "a", "first line\nsecond line", "<v>");
    multiline.flag("beta", "", "");

    for def in [&launcher, &convert, &multiline] {
        assert_eq!(def.validate(), Ok(()));
    }

    let base_doc = "izumi/distage role application launcher\n\nGeneral commandline format:\n\n  * launcher [launcher options] [:role-name [role options] -- <role-args>]";
    let notes = "Notes:\n\n  * Example:\n\n    launcher :help :my-role -- my-role-arg :role2\n\nAvailable functionality choices:\n  - repo:\n    - prod\n    - dummy";

    let global = |parser: &ParserDef, doc: &str, notes: &str| GlobalArgsSchema {
        parser: parser.clone(),
        doc: doc.to_owned(),
        notes: notes.to_owned(),
    };
    let role =
        |id: &str, parser: &ParserDef, doc: &str, notes: &str, free: bool| RoleParserSchema {
            id: id.to_owned(),
            parser: parser.clone(),
            doc: doc.to_owned(),
            notes: notes.to_owned(),
            free_args_allowed: free,
        };
    let none = ParserDef::new();

    BTreeMap::from([
        (
            "launcher",
            ParserSchema {
                global_args_schema: global(&launcher, base_doc, notes),
                descriptors: vec![
                    role(
                        "convert",
                        &convert,
                        "convert images",
                        "Notes:\n\n  * the input is not modified",
                        true,
                    ),
                    role("help", &none, "show commandline help", "", false),
                    role("bare", &none, "", "", false),
                    role("args-only", &none, "", "", true),
                ],
            },
        ),
        ("empty", ParserSchema::default()),
        (
            "global-doc",
            ParserSchema {
                global_args_schema: global(&none, "just a doc", ""),
                descriptors: Vec::new(),
            },
        ),
        (
            "roles-only",
            ParserSchema {
                global_args_schema: GlobalArgsSchema::default(),
                descriptors: vec![
                    role("a", &convert, "", "", false),
                    role("b", &none, "b doc", "b notes", true),
                ],
            },
        ),
        (
            "whitespace",
            ParserSchema {
                global_args_schema: global(
                    &multiline,
                    "\n\n  doc with\n\n  blank lines \n\n",
                    "\tnotes\twith tabs\t\n",
                ),
                descriptors: vec![role("w", &multiline, "  d  ", "n\n\nn2", true)],
            },
        ),
        (
            "options-no-doc",
            ParserSchema {
                global_args_schema: global(&convert, "", "notes only"),
                descriptors: vec![role("z", &none, "", "only notes", false)],
            },
        ),
    ])
}

#[test]
fn help_is_upstreams_byte_for_byte() {
    let c = load();
    assert_eq!(header_count(&c, "help schemas"), HELP_SCHEMAS);
    let schemas = doc_schemas();
    assert_eq!(c.docs.len(), HELP_SCHEMAS);
    assert_eq!(schemas.len(), HELP_SCHEMAS);
    for name in DOC_NAMES {
        let want = c
            .docs
            .get(name)
            .unwrap_or_else(|| panic!("no recorded help for {name}"));
        let got = make_docs(&schemas[name], false);
        assert_eq!(&got, want, "schema {name}");
    }
}

/// Removes the escape sequences `ESC [ <digits> m`.
fn strip_ansi(s: &str) -> String {
    const ESCAPE: &str = "\x1b[";
    let mut out = String::new();
    let mut rest = s;
    while let Some(at) = rest.find(ESCAPE) {
        out.push_str(&rest[..at]);
        let after = &rest[at + ESCAPE.len()..];
        let digits = after.len() - after.trim_start_matches(|c: char| c.is_ascii_digit()).len();
        assert!(
            digits > 0 && after[digits..].starts_with('m'),
            "a malformed escape sequence in {s:?}"
        );
        rest = &after[digits + 1..];
    }
    out.push_str(rest);
    out
}

// With colors the text is the same, with names wrapped in escape sequences.
#[test]
fn help_colors() {
    for (name, schema) in doc_schemas() {
        let plain = make_docs(&schema, false);
        let colored = make_docs(&schema, true);
        assert_eq!(
            strip_ansi(&colored),
            plain,
            "schema {name}: colors change the text"
        );
        assert!(
            !plain.contains('\x1b'),
            "schema {name}: escape sequences without colors"
        );
    }
    let mut def = ParserDef::new();
    def.arg("port", "p", "the port", "<n>");
    def.flag("quiet", "", "say nothing");
    let schema = ParserSchema {
        global_args_schema: GlobalArgsSchema::default(),
        descriptors: vec![RoleParserSchema {
            id: "serve".to_owned(),
            parser: def,
            doc: String::new(),
            notes: String::new(),
            free_args_allowed: true,
        }],
    };
    let want = concat!(
        "\x1b[32m\x1b[1m:serve\x1b[0m\x1b[33m [options]\x1b[0m\x1b[35m <args>\x1b[0m\n\n",
        "  Options:\n  \n    \x1b[33m-p\x1b[0m <n>, \x1b[33m--port\x1b[0m=<n>\n        the port\n    \n    \x1b[33m-quiet\x1b[0m\n        say nothing\n",
    );
    assert_eq!(make_docs(&schema, true), want);
}
