//! The logger of the launcher.

use std::fmt::{self, Display, Write as _};
use std::io::Write;
use std::str::FromStr;
use std::sync::{Arc, Mutex, PoisonError};
use std::time::{SystemTime, UNIX_EPOCH};

/// The level of a log line, from the finest to the most severe.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum Level {
    /// Details that only a search for a defect needs.
    Trace,
    /// Details of what the application decided.
    Debug,
    /// What the application does; the default.
    Info,
    /// Something that may need attention.
    Warn,
    /// A failure.
    Error,
    /// A failure that ends the application.
    Critical,
}

impl Level {
    /// Every level, from the finest to the most severe.
    pub const ALL: [Level; 6] = [
        Level::Trace,
        Level::Debug,
        Level::Info,
        Level::Warn,
        Level::Error,
        Level::Critical,
    ];

    /// The name of the level as `-ll` takes it: `trace`, ..., `critical`.
    pub fn name(self) -> &'static str {
        match self {
            Level::Trace => "trace",
            Level::Debug => "debug",
            Level::Info => "info",
            Level::Warn => "warn",
            Level::Error => "error",
            Level::Critical => "critical",
        }
    }

    fn label(self) -> &'static str {
        match self {
            Level::Trace => "TRACE",
            Level::Debug => "DEBUG",
            Level::Info => "INFO",
            Level::Warn => "WARN",
            Level::Error => "ERROR",
            Level::Critical => "CRITICAL",
        }
    }
}

/// Prints the name that `-ll` takes.
impl Display for Level {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.name())
    }
}

/// The refusal of a text that names no [`Level`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseLevelError {
    /// The text.
    pub value: String,
}

impl Display for ParseLevelError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let names: Vec<&str> = Level::ALL.iter().map(|l| l.name()).collect();
        write!(
            f,
            "unknown log level {:?} (levels: {})",
            self.value,
            names.join(", ")
        )
    }
}

impl std::error::Error for ParseLevelError {}

/// Reads the name of a level, in any case.
impl FromStr for Level {
    type Err = ParseLevelError;
    fn from_str(text: &str) -> Result<Level, ParseLevelError> {
        Level::ALL
            .into_iter()
            .find(|l| l.name().eq_ignore_ascii_case(text))
            .ok_or_else(|| ParseLevelError {
                value: text.to_string(),
            })
    }
}

/// The format of the log.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Format {
    /// One line of text per entry: time, level, message and fields; the default.
    Text,
    /// One JSON object per line.
    Json,
}

/// The refusal of a text that names no [`Format`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ParseFormatError {
    /// The text.
    pub value: String,
}

impl Display for ParseFormatError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(
            f,
            "unknown log format {:?} (formats: text, json)",
            self.value
        )
    }
}

impl std::error::Error for ParseFormatError {}

/// Reads `text` or `json`, in any case.
impl FromStr for Format {
    type Err = ParseFormatError;
    fn from_str(text: &str) -> Result<Format, ParseFormatError> {
        if text.eq_ignore_ascii_case("text") {
            Ok(Format::Text)
        } else if text.eq_ignore_ascii_case("json") {
            Ok(Format::Json)
        } else {
            Err(ParseFormatError {
                value: text.to_string(),
            })
        }
    }
}

struct LoggerInner {
    /// `None` for a logger that discards everything.
    sink: Option<Mutex<Box<dyn Write + Send>>>,
    level: Level,
    format: Format,
}

/// A structured logger: the one that `-ll` and `-lf` configure, which the launcher logs with and
/// makes available as a component.
///
/// It is a cloneable handle that may be used from several threads. Every entry is one line,
/// written with one `write_all`, so the lines of several threads do not interleave. A failure to
/// write is ignored: a log has nowhere to report it.
///
/// A text line is `<time> <LEVEL> <message> key=value ...`, with the time in RFC 3339, UTC, with
/// milliseconds, and a field name or value quoted when it is empty or has a space, a quote, an
/// equals sign or a control character. The control characters of the message are escaped as in
/// a quoted value, so that an entry is one line. A JSON line is an object with `time`, `level`,
/// `msg` and the fields.
///
/// ```
/// use drist::roles::{Buffer, Format, Level, Logger};
///
/// let buffer = Buffer::new();
/// let log = Logger::new(buffer.clone(), Level::Info, Format::Text);
/// log.info("Role initialized", &[("role", &"api")]);
/// log.debug("not written", &[]);
/// assert!(buffer.contents().ends_with(" INFO Role initialized role=api\n"));
/// ```
#[derive(Clone)]
pub struct Logger {
    inner: Arc<LoggerInner>,
}

impl Logger {
    /// A logger that writes the entries of `level` and above to `sink`.
    pub fn new(sink: impl Write + Send + 'static, level: Level, format: Format) -> Logger {
        Logger {
            inner: Arc::new(LoggerInner {
                sink: Some(Mutex::new(Box::new(sink))),
                level,
                format,
            }),
        }
    }

    /// A logger that writes nothing.
    pub fn discard() -> Logger {
        Logger {
            inner: Arc::new(LoggerInner {
                sink: None,
                level: Level::Critical,
                format: Format::Text,
            }),
        }
    }

    /// Whether an entry of the level would be written.
    pub fn enabled(&self, level: Level) -> bool {
        self.inner.sink.is_some() && level >= self.inner.level
    }

    /// Writes an entry: a message and fields, each a name and a value.
    pub fn log(&self, level: Level, message: &str, fields: &[(&str, &dyn Display)]) {
        let Some(sink) = &self.inner.sink else {
            return;
        };
        if level < self.inner.level {
            return;
        }
        let time = timestamp(SystemTime::now());
        let line = match self.inner.format {
            Format::Text => text_line(&time, level, message, fields),
            Format::Json => json_line(&time, level, message, fields),
        };
        let mut sink = sink.lock().unwrap_or_else(PoisonError::into_inner);
        // a log has nowhere to report its own failure
        let _ = sink.write_all(line.as_bytes());
        let _ = sink.flush();
    }

    /// Writes an entry of the level [`Level::Trace`].
    pub fn trace(&self, message: &str, fields: &[(&str, &dyn Display)]) {
        self.log(Level::Trace, message, fields);
    }

    /// Writes an entry of the level [`Level::Debug`].
    pub fn debug(&self, message: &str, fields: &[(&str, &dyn Display)]) {
        self.log(Level::Debug, message, fields);
    }

    /// Writes an entry of the level [`Level::Info`].
    pub fn info(&self, message: &str, fields: &[(&str, &dyn Display)]) {
        self.log(Level::Info, message, fields);
    }

    /// Writes an entry of the level [`Level::Warn`].
    pub fn warn(&self, message: &str, fields: &[(&str, &dyn Display)]) {
        self.log(Level::Warn, message, fields);
    }

    /// Writes an entry of the level [`Level::Error`].
    pub fn error(&self, message: &str, fields: &[(&str, &dyn Display)]) {
        self.log(Level::Error, message, fields);
    }

    /// Writes an entry of the level [`Level::Critical`].
    pub fn critical(&self, message: &str, fields: &[(&str, &dyn Display)]) {
        self.log(Level::Critical, message, fields);
    }
}

impl fmt::Debug for Logger {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Logger")
            .field("level", &self.inner.level)
            .field("format", &self.inner.format)
            .field("discards", &self.inner.sink.is_none())
            .finish()
    }
}

fn needs_quotes(value: &str) -> bool {
    value.is_empty()
        || value
            .chars()
            .any(|c| c.is_whitespace() || c.is_control() || c == '"' || c == '=')
}

/// Appends a name or a value of a field, quoted when it could be misread.
fn push_word(line: &mut String, word: &str) {
    if needs_quotes(word) {
        let _ = write!(line, "{word:?}");
    } else {
        line.push_str(word);
    }
}

fn text_line(time: &str, level: Level, message: &str, fields: &[(&str, &dyn Display)]) -> String {
    let mut line = format!("{time} {} ", level.label());
    for c in message.chars() {
        if c.is_control() {
            line.extend(c.escape_debug());
        } else {
            line.push(c);
        }
    }
    for (name, value) in fields {
        line.push(' ');
        push_word(&mut line, name);
        line.push('=');
        push_word(&mut line, &value.to_string());
    }
    line.push('\n');
    line
}

fn json_line(time: &str, level: Level, message: &str, fields: &[(&str, &dyn Display)]) -> String {
    let mut line = String::from("{");
    let mut field = |name: &str, value: &str| {
        if line.len() > 1 {
            line.push(',');
        }
        json_string(&mut line, name);
        line.push(':');
        json_string(&mut line, value);
    };
    field("time", time);
    field("level", level.label());
    field("msg", message);
    for (name, value) in fields {
        field(name, &value.to_string());
    }
    line.push_str("}\n");
    line
}

/// Appends a JSON string: quoted, with quotes, backslashes and control characters escaped.
fn json_string(out: &mut String, text: &str) {
    out.push('"');
    for c in text.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c if u32::from(c) < 0x20 => {
                let _ = write!(out, "\\u{:04x}", u32::from(c));
            }
            c => out.push(c),
        }
    }
    out.push('"');
}

const SECONDS_PER_DAY: u64 = 86_400;

/// The time as RFC 3339 in UTC with milliseconds: `2026-12-06T12:00:00.000Z`. A time before 1970
/// is written as 1970.
fn timestamp(time: SystemTime) -> String {
    let since = time.duration_since(UNIX_EPOCH).unwrap_or_default();
    let seconds = since.as_secs();
    let (days, of_day) = (seconds / SECONDS_PER_DAY, seconds % SECONDS_PER_DAY);
    let (year, month, day) = civil_from_days(days);
    format!(
        "{year:04}-{month:02}-{day:02}T{:02}:{:02}:{:02}.{:03}Z",
        of_day / 3600,
        of_day % 3600 / 60,
        of_day % 60,
        since.subsec_millis()
    )
}

/// The proleptic Gregorian date of a number of days since 1970-01-01 (H. Hinnant's
/// `civil_from_days`, for days that are not negative).
fn civil_from_days(days: u64) -> (u64, u64, u64) {
    const DAYS_PER_ERA: u64 = 146_097;
    // the days from 0000-03-01 to 1970-01-01
    let z = days + 719_468;
    let era = z / DAYS_PER_ERA;
    let doe = z - era * DAYS_PER_ERA;
    let yoe = (doe - doe / 1460 + doe / 36_524 - doe / 146_096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let day = doy - (153 * mp + 2) / 5 + 1;
    let month = if mp < 10 { mp + 3 } else { mp - 9 };
    let year = yoe + era * 400 + u64::from(month <= 2);
    (year, month, day)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;

    fn at(seconds: u64, millis: u64) -> String {
        timestamp(UNIX_EPOCH + Duration::from_secs(seconds) + Duration::from_millis(millis))
    }

    #[test]
    fn timestamps_fall_on_the_right_day() {
        assert_eq!(at(0, 0), "1970-01-01T00:00:00.000Z");
        // the last second of a leap day, of a century that is a leap year, and of a year
        assert_eq!(at(951_868_799, 999), "2000-02-29T23:59:59.999Z");
        assert_eq!(at(4_107_542_399, 5), "2100-02-28T23:59:59.005Z");
        assert_eq!(at(4_107_542_400, 0), "2100-03-01T00:00:00.000Z");
        assert_eq!(at(1_798_761_599, 0), "2026-12-31T23:59:59.000Z");
    }

    #[test]
    fn values_that_would_be_misread_are_quoted() {
        let line = text_line(
            "T",
            Level::Info,
            "m",
            &[
                ("a", &"plain"),
                ("b", &"two words"),
                ("c", &"k=v"),
                ("d", &"say \"hi\""),
                ("e", &""),
            ],
        );
        assert_eq!(
            line,
            "T INFO m a=plain b=\"two words\" c=\"k=v\" d=\"say \\\"hi\\\"\" e=\"\"\n"
        );
    }

    #[test]
    fn json_strings_are_escaped() {
        let line = json_line("T", Level::Warn, "a \"b\"\n", &[("k\\", &"\u{1}")]);
        assert_eq!(
            line,
            "{\"time\":\"T\",\"level\":\"WARN\",\"msg\":\"a \\\"b\\\"\\n\",\"k\\\\\":\"\\u0001\"}\n"
        );
    }
}
