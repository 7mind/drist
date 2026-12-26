//! The documents quote compiled code and real output.
//!
//! Every ```` ```rust ```` block of `README.md` and of `docs/*.md` must be a contiguous excerpt,
//! indentation aside, of a file under `examples/` or of this file. Every ```` ```text ```` block
//! that follows a paragraph ending in "prints:" must be what the command named in that paragraph,
//! `cargo run --example <name> [-- <arguments>]`, writes to its standard output, spaces at the
//! ends of lines aside. `cargo test`
//! builds the examples next to this test, which runs them from there.

use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

const ROOT: &str = env!("CARGO_MANIFEST_DIR");
const FENCE: &str = "```";
const OUTPUT_LEAD: &str = "prints:";
const COMMAND_START: &str = "`cargo run";
const EXAMPLE_FLAG: &str = "--example";
/// A code fragment that is not in any example would be an unchecked claim.
const EXCERPT_SOURCES: &str = "examples";

/// A fenced block of a document.
struct Block {
    /// `README.md:12`: the document and the line of the opening fence.
    place: String,
    language: String,
    lines: Vec<String>,
    /// The paragraph before the block, its lines joined by spaces.
    lead: String,
}

fn documents() -> Vec<PathBuf> {
    let root = Path::new(ROOT);
    let mut paths = vec![root.join("README.md")];
    let mut docs: Vec<PathBuf> = match fs::read_dir(root.join("docs")) {
        Ok(entries) => entries
            .map(|entry| entry.expect("docs can be listed").path())
            .filter(|path| path.extension().is_some_and(|e| e == "md"))
            .collect(),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
        Err(e) => panic!("docs cannot be listed: {e}"),
    };
    docs.sort();
    paths.extend(docs);
    paths
}

fn relative(path: &Path) -> String {
    path.strip_prefix(ROOT)
        .expect("documents are inside the repository")
        .display()
        .to_string()
}

fn indentation(line: &str) -> usize {
    line.len() - line.trim_start().len()
}

/// The lines without the indentation they all share; blank lines become empty.
fn dedent<S: AsRef<str>>(lines: &[S]) -> Vec<String> {
    let shared = lines
        .iter()
        .map(AsRef::as_ref)
        .filter(|line| !line.trim().is_empty())
        .map(indentation)
        .min()
        .unwrap_or(0);
    lines
        .iter()
        .map(|line| {
            let line = line.as_ref();
            if line.trim().is_empty() {
                String::new()
            } else {
                line[shared..].trim_end().to_string()
            }
        })
        .collect()
}

fn blocks(path: &Path) -> Vec<Block> {
    let text = fs::read_to_string(path).expect("a document can be read");
    let lines: Vec<&str> = text.lines().collect();
    let mut out = Vec::new();
    let mut index = 0;
    while index < lines.len() {
        let line = lines[index];
        let Some(info) = line.trim_start().strip_prefix(FENCE) else {
            index += 1;
            continue;
        };
        let opening = index;
        let mut end = index + 1;
        while end < lines.len() && lines[end].trim() != FENCE {
            end += 1;
        }
        assert!(
            end < lines.len(),
            "{}:{}: a fence that is not closed",
            relative(path),
            opening + 1
        );
        let mut lead_start = opening;
        while lead_start > 0 && lines[lead_start - 1].trim().is_empty() {
            lead_start -= 1;
        }
        let lead_end = lead_start;
        while lead_start > 0 && !lines[lead_start - 1].trim().is_empty() {
            lead_start -= 1;
        }
        let lead = lines[lead_start..lead_end]
            .iter()
            .map(|l| l.trim())
            .collect::<Vec<_>>()
            .join(" ");
        out.push(Block {
            place: format!("{}:{}", relative(path), opening + 1),
            language: info.trim().to_string(),
            lines: dedent(&lines[opening + 1..end]),
            lead,
        });
        index = end + 1;
    }
    out
}

/// The files a Rust block may be taken from, with their lines.
fn excerpt_sources() -> Vec<(String, Vec<String>)> {
    let root = Path::new(ROOT);
    let mut paths: Vec<PathBuf> = fs::read_dir(root.join(EXCERPT_SOURCES))
        .expect("the repository has a directory examples")
        .map(|entry| entry.expect("examples can be listed").path())
        .filter(|path| path.extension().is_some_and(|e| e == "rs"))
        .collect();
    paths.sort();
    paths.push(root.join("tests").join("readme.rs"));
    paths
        .into_iter()
        .map(|path| {
            let text = fs::read_to_string(&path).expect("a source can be read");
            (relative(&path), text.lines().map(str::to_string).collect())
        })
        .collect()
}

fn is_excerpt(block: &[String], source: &[String]) -> bool {
    if block.is_empty() || block.len() > source.len() {
        return false;
    }
    source
        .windows(block.len())
        .any(|window| dedent(window) == block)
}

/// The example and its arguments, from `cargo run --example <name> [-- <arguments>]` in a
/// paragraph.
fn command(lead: &str) -> Option<(String, Vec<String>)> {
    let start = lead.find(COMMAND_START)? + 1;
    let length = lead[start..].find('`')?;
    let words: Vec<&str> = lead[start..start + length].split_whitespace().collect();
    let flag = words.iter().position(|w| *w == EXAMPLE_FLAG)?;
    let name = words.get(flag + 1)?.to_string();
    let arguments = match words.iter().position(|w| *w == "--") {
        Some(separator) => words[separator + 1..]
            .iter()
            .map(|w| w.to_string())
            .collect(),
        None => Vec::new(),
    };
    Some((name, arguments))
}

/// Where `cargo test` put the examples: `target/<profile>/examples`, next to `deps`, which holds
/// this test.
fn examples_dir() -> PathBuf {
    let exe = std::env::current_exe().expect("the test knows its executable");
    exe.parent()
        .and_then(Path::parent)
        .expect("a test runs from target/<profile>/deps")
        .join("examples")
}

fn run_example(name: &str, arguments: &[String]) -> Result<String, String> {
    let path = examples_dir().join(name);
    let output = Command::new(&path)
        .args(arguments)
        .current_dir(ROOT)
        .output()
        .map_err(|e| {
            format!(
                "cannot run {}: {e} (`cargo test` builds the examples; `cargo test --test \
                 readme` alone does not)",
                path.display()
            )
        })?;
    let text =
        String::from_utf8(output.stdout).map_err(|e| format!("{name} printed no UTF-8: {e}"))?;
    // a document keeps no spaces at the end of a line
    Ok(text
        .lines()
        .map(|line| format!("{}\n", line.trim_end()))
        .collect())
}

#[test]
fn rust_blocks_are_excerpts_of_compiled_code() {
    let sources = excerpt_sources();
    let mut failures = Vec::new();
    let mut checked = 0;
    for document in documents() {
        for block in blocks(&document) {
            if block.language != "rust" {
                continue;
            }
            checked += 1;
            if !sources
                .iter()
                .any(|(_, lines)| is_excerpt(&block.lines, lines))
            {
                failures.push(format!(
                    "{}: the block is not an excerpt of a file under examples/ or of \
                     tests/readme.rs; it begins with {:?}",
                    block.place,
                    block.lines.first().map_or("", String::as_str)
                ));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
    assert!(checked > 0, "the documents have no Rust block to check");
}

#[test]
fn quoted_output_is_what_the_examples_print() {
    let mut failures = Vec::new();
    let mut checked = 0;
    for document in documents() {
        for block in blocks(&document) {
            if !block.lead.ends_with(OUTPUT_LEAD) {
                continue;
            }
            if block.language != "text" {
                failures.push(format!(
                    "{}: quoted output is a text block, not {:?}",
                    block.place, block.language
                ));
                continue;
            }
            let Some((name, arguments)) = command(&block.lead) else {
                failures.push(format!(
                    "{}: the paragraph before the output names no `cargo run --example <name>`",
                    block.place
                ));
                continue;
            };
            checked += 1;
            let mut want = block.lines.join("\n");
            want.push('\n');
            match run_example(&name, &arguments) {
                Ok(got) if got == want => {}
                Ok(got) => failures.push(format!(
                    "{}: `{name} {}` printed\n{got}\ninstead of\n{want}",
                    block.place,
                    arguments.join(" ")
                )),
                Err(e) => failures.push(format!("{}: {e}", block.place)),
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n\n"));
    assert!(checked > 0, "the documents quote no output to check");
}

#[test]
fn a_changed_line_is_not_an_excerpt() {
    let source: Vec<String> = [
        "fn main() {",
        "    let a = 1;",
        "    println!(\"{a}\");",
        "}",
    ]
    .map(String::from)
    .to_vec();
    let block = dedent(&["let a = 1;", "println!(\"{a}\");"]);
    assert!(is_excerpt(&block, &source));
    let changed = dedent(&["let a = 2;", "println!(\"{a}\");"]);
    assert!(!is_excerpt(&changed, &source));
    let gap = dedent(&["fn main() {", "    println!(\"{a}\");"]);
    assert!(!is_excerpt(&gap, &source));
}

#[test]
fn a_command_is_read_with_its_arguments() {
    let lead = "`cargo run --example roles_shop -- -u repo:prod :help` prints:";
    assert_eq!(
        command(lead),
        Some((
            "roles_shop".to_string(),
            vec![
                "-u".to_string(),
                "repo:prod".to_string(),
                ":help".to_string()
            ]
        ))
    );
    assert_eq!(command("`cargo test` prints:"), None);
}
