use super::schema::{ArgDef, ParserDef, ParserSchema, RoleParserSchema};

// ANSI escape sequences, as scala.Console has them.
const ANSI_RESET: &str = "\x1b[0m";
const ANSI_BOLD: &str = "\x1b[1m";
const ANSI_GREEN: &str = "\x1b[32m";
const ANSI_YELLOW: &str = "\x1b[33m";
const ANSI_MAGENTA: &str = "\x1b[35m";

/// The indentation of the options of the application and of a role.
const OPTIONS_SHIFT: usize = 2;
/// The indentation of the options within their section.
const OPTION_LIST_SHIFT: usize = 2;
/// The indentation of the doc and the notes of a role; those of the application have none.
const ROLE_DOC_SHIFT: usize = 2;
const GLOBAL_DOC_SHIFT: usize = 0;

/// Renders the help of an application: the options of the application, then one section per role
/// in the given order. With `colors`, names are highlighted with ANSI escape sequences, and
/// removing those gives the text without colors.
///
/// The text is that of the distage role launcher, byte for byte, which includes lines that
/// consist of indentation only.
pub fn make_docs(schema: &ParserSchema, colors: bool) -> String {
    let mut out = String::new();
    let g = &schema.global_args_schema;
    let main = format_parser(
        &g.parser,
        &g.doc,
        &g.notes,
        OPTIONS_SHIFT,
        GLOBAL_DOC_SHIFT,
        colors,
    );
    if !main.is_empty() {
        out.push_str(&main);
        out.push_str("\n\n");
    }
    let roles: Vec<String> = schema
        .descriptors
        .iter()
        .map(|d| format_role_help(d, colors))
        .collect();
    out.push_str(&roles.join("\n"));
    out
}

fn paint(s: &str, colors: bool, codes: &[&str]) -> String {
    if colors {
        format!("{}{s}{ANSI_RESET}", codes.concat())
    } else {
        s.to_owned()
    }
}

fn format_role_help(rb: &RoleParserSchema, colors: bool) -> String {
    let mut out = paint(&format!(":{}", rb.id), colors, &[ANSI_GREEN, ANSI_BOLD]);
    if !rb.parser.is_empty() {
        out.push_str(&paint(" [options]", colors, &[ANSI_YELLOW]));
    }
    if rb.free_args_allowed {
        out.push_str(&paint(" <args>", colors, &[ANSI_MAGENTA]));
    }
    out.push('\n');
    let doc = format_parser(
        &rb.parser,
        &rb.doc,
        &rb.notes,
        OPTIONS_SHIFT,
        ROLE_DOC_SHIFT,
        colors,
    );
    if !doc.is_empty() {
        out.push('\n');
        out.push_str(&doc);
        out.push('\n');
    }
    out
}

/// Indents every line, empty ones too.
fn shift(s: &str, delta: usize) -> String {
    let pad = " ".repeat(delta);
    s.split('\n')
        .map(|line| format!("{pad}{line}"))
        .collect::<Vec<_>>()
        .join("\n")
}

/// Removes what `java.lang.String.trim` removes: characters up to U+0020 at both ends.
fn trim(s: &str) -> &str {
    s.trim_matches(|c: char| c <= ' ')
}

fn format_parser(
    parser: &ParserDef,
    doc: &str,
    notes: &str,
    opt_shift: usize,
    doc_shift: usize,
    colors: bool,
) -> String {
    let mut parts = Vec::new();
    if !doc.is_empty() {
        parts.push(shift(trim(doc), doc_shift));
    }
    if !parser.is_empty() {
        let opts: Vec<String> = parser
            .enumerate()
            .iter()
            .map(|a| format_arg(a, colors))
            .collect();
        let text = format!(
            "Options:\n\n{}\n",
            shift(&opts.join("\n\n"), OPTION_LIST_SHIFT)
        );
        parts.push(shift(trim(&text), opt_shift));
    }
    if !notes.is_empty() {
        parts.push(shift(trim(notes), doc_shift));
    }
    parts.join("\n\n")
}

fn format_arg(a: &ArgDef, colors: bool) -> String {
    let long = format_info(None, a, colors);
    let usage = match a.short_name() {
        Some(short) => format!("{}, {long}", format_info(Some(short), a, colors)),
        None => long,
    };
    format!("{usage}\n    {}", a.doc)
}

/// Renders one name of the option; `short` is the short name, or `None` for the long one.
fn format_info(short: Option<&str>, a: &ArgDef, colors: bool) -> String {
    let (name, prefix) = match short {
        Some(short) => (short, "-"),
        None if a.takes_value => (a.long.as_str(), "--"),
        None => (a.long.as_str(), "-"),
    };
    let base = paint(&format!("{prefix}{name}"), colors, &[ANSI_YELLOW]);
    match (a.takes_value, short) {
        (false, _) => base,
        (true, Some(_)) => format!("{base} {}", a.value_doc),
        (true, None) => format!("{base}={}", a.value_doc),
    }
}

#[cfg(test)]
mod tests {
    use super::trim;

    #[test]
    fn trim_removes_what_java_trim_removes() {
        // java.lang.String.trim removes every character up to U+0020, control characters
        // included, and nothing above it, not even a no-break space
        assert_eq!(trim("\u{0}\u{1}\u{1f} x \u{b}\u{c}\r"), "x");
        assert_eq!(trim("\u{a0}x\u{2003}"), "\u{a0}x\u{2003}");
        assert_eq!(trim("\u{7f}x"), "\u{7f}x");
    }
}
