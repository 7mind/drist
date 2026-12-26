//! Where roles print, and an in-memory sink for tests.

use std::fmt;
use std::io::{self, Write};
use std::sync::{Arc, Mutex, PoisonError};

/// Where the roles of an application print what they are asked for, such as the text of
/// `:help`. The launcher makes it available as a component; its own log goes elsewhere.
///
/// It is a cloneable handle that may be used from several threads. It implements
/// [`Write`] for `Output` and for `&Output`, and the bytes of one call, `write!` and `writeln!`
/// included, are written together:
///
/// ```
/// use std::io::Write;
/// use std::sync::Arc;
/// use drist::roles::{Buffer, Output};
///
/// let buffer = Buffer::new();
/// let output = Arc::new(Output::new(buffer.clone(), false));
/// writeln!(&*output, "listening on {}", "127.0.0.1:8080").unwrap();
/// assert_eq!(buffer.contents(), "listening on 127.0.0.1:8080\n");
/// ```
#[derive(Clone)]
pub struct Output {
    sink: Arc<Mutex<Box<dyn Write + Send>>>,
    colors: bool,
}

impl Output {
    /// The output that writes to `sink`; `colors` tells that it is a terminal that shows colours.
    pub fn new(sink: impl Write + Send + 'static, colors: bool) -> Output {
        Output {
            sink: Arc::new(Mutex::new(Box::new(sink))),
            colors,
        }
    }

    /// Whether the output is a terminal that shows colours.
    pub fn colors(&self) -> bool {
        self.colors
    }

    fn sink(&self) -> std::sync::MutexGuard<'_, Box<dyn Write + Send>> {
        self.sink.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Write for &Output {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.sink().write(buf)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        self.sink().write_all(buf)
    }

    fn write_fmt(&mut self, arguments: fmt::Arguments<'_>) -> io::Result<()> {
        // formatted first, so that the pieces of one call are not interleaved with other writes
        let text = fmt::format(arguments);
        self.sink().write_all(text.as_bytes())
    }

    fn flush(&mut self) -> io::Result<()> {
        self.sink().flush()
    }
}

impl Write for Output {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        (&*self).write(buf)
    }

    fn write_all(&mut self, buf: &[u8]) -> io::Result<()> {
        (&*self).write_all(buf)
    }

    fn write_fmt(&mut self, arguments: fmt::Arguments<'_>) -> io::Result<()> {
        (&*self).write_fmt(arguments)
    }

    fn flush(&mut self) -> io::Result<()> {
        (&*self).flush()
    }
}

impl fmt::Debug for Output {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Output")
            .field("colors", &self.colors)
            .finish_non_exhaustive()
    }
}

/// A sink in memory, for tests: a cloneable handle whose clones share the bytes written.
#[derive(Clone, Default)]
pub struct Buffer {
    bytes: Arc<Mutex<Vec<u8>>>,
}

impl Buffer {
    /// An empty buffer.
    pub fn new() -> Buffer {
        Buffer::default()
    }

    /// What was written so far, as text; bytes that are not UTF-8 are replaced.
    pub fn contents(&self) -> String {
        String::from_utf8_lossy(&self.bytes.lock().unwrap_or_else(PoisonError::into_inner))
            .into_owned()
    }
}

impl Write for Buffer {
    fn write(&mut self, buf: &[u8]) -> io::Result<usize> {
        self.bytes
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .extend_from_slice(buf);
        Ok(buf.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

impl fmt::Debug for Buffer {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Buffer({:?})", self.contents())
    }
}
