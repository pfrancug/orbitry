//! Typed core errors. `String` errors live only at the outer edge (the
//! server/API boundary); core internals propagate [`CoreError`] with `?`
//! and the server converts with `to_string()` via `Display`, which
//! reproduces the exact messages the old `String` errors carried.

use std::fmt;
use std::io;
use std::path::PathBuf;

pub type CoreResult<T> = Result<T, CoreError>;

#[derive(Debug)]
pub enum CoreError {
    /// Filesystem failure with its operation and path, e.g. operation
    /// `"read"` renders as `read <path>: <source>`.
    Io {
        operation: &'static str,
        path: PathBuf,
        source: io::Error,
    },
    /// JSON parse failure in the file at `path` (`parse <path>: <source>`).
    /// The serde message (including line/column) is stored verbatim because
    /// `serde_json::Error` is not `Clone` and cached errors must be cloneable.
    Parse { path: PathBuf, message: String },
    /// JSON encode/decode failure without a file context.
    Json(String),
    /// Domain failure whose message is already a complete, user-facing
    /// sentence (validation, spawn exit detail, ...). Display is verbatim.
    Message(String),
}

impl CoreError {
    pub fn message(value: impl Into<String>) -> Self {
        Self::Message(value.into())
    }

    pub fn io(operation: &'static str, path: PathBuf, source: io::Error) -> Self {
        Self::Io {
            operation,
            path,
            source,
        }
    }

    pub fn read(path: &std::path::Path, source: io::Error) -> Self {
        Self::io("read", path.to_path_buf(), source)
    }

    pub fn parse(path: &std::path::Path, source: serde_json::Error) -> Self {
        Self::Parse {
            path: path.to_path_buf(),
            message: source.to_string(),
        }
    }

    /// Message safe to show to API clients: identical meaning to
    /// `Display` for path-free errors, but the filesystem path carried by
    /// the `Io`/`Parse` variants (and any absolute path embedded in a
    /// `Message`/`Json` payload) is dropped/replaced. Full details stay
    /// available server-side via `Display`.
    pub fn client_message(&self) -> String {
        match self {
            Self::Io {
                operation, source, ..
            } => strip_absolute_paths(&format!("{operation}: {source}")),
            Self::Parse { message, .. } => strip_absolute_paths(&format!("parse: {message}")),
            Self::Json(message) | Self::Message(message) => strip_absolute_paths(message),
        }
    }
}

impl Clone for CoreError {
    fn clone(&self) -> Self {
        match self {
            Self::Io {
                operation,
                path,
                source,
            } => Self::Io {
                operation,
                path: path.clone(),
                source: io::Error::new(source.kind(), source.to_string()),
            },
            Self::Parse { path, message } => Self::Parse {
                path: path.clone(),
                message: message.clone(),
            },
            Self::Json(message) => Self::Json(message.clone()),
            Self::Message(message) => Self::Message(message.clone()),
        }
    }
}

impl fmt::Display for CoreError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Io {
                operation,
                path,
                source,
            } => write!(f, "{operation} {}: {source}", path.display()),
            Self::Parse { path, message } => write!(f, "parse {}: {message}", path.display()),
            Self::Json(message) => write!(f, "{message}"),
            Self::Message(message) => write!(f, "{message}"),
        }
    }
}

impl std::error::Error for CoreError {
    fn source(&self) -> Option<&(dyn std::error::Error + 'static)> {
        match self {
            Self::Io { source, .. } => Some(source),
            Self::Parse { .. } | Self::Json(_) => None,
            Self::Message(_) => None,
        }
    }
}

impl From<io::Error> for CoreError {
    fn from(err: io::Error) -> Self {
        Self::Message(err.to_string())
    }
}

impl From<serde_json::Error> for CoreError {
    fn from(err: serde_json::Error) -> Self {
        Self::Json(err.to_string())
    }
}

/// Replace absolute filesystem paths embedded in free-form text with
/// `[path]`: Windows drive paths (`C:\…`, `C:/…`), UNC paths
/// (`\\server\share\…`), and POSIX paths with at least two segments
/// (`/home/user/…`). Path segments containing spaces are consumed while
/// the following word still looks like a path segment. URLs, route-like
/// single-segment slashes, and ordinary prose pass through unchanged.
///
/// This is a best-effort scrub for `Message` payloads; the structured
/// `Io`/`Parse` variants never reach it (see `client_message`).
pub fn strip_absolute_paths(text: &str) -> String {
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut last = 0;
    let mut i = 0;
    while i < bytes.len() {
        let start = match path_start_at(bytes, i) {
            Some(start) => start,
            None => {
                i += 1;
                continue;
            }
        };
        let end = consume_path(bytes, start);
        if end <= start {
            i += 1;
            continue;
        }
        out.push_str(&text[last..start]);
        out.push_str("[path]");
        last = end;
        i = end;
    }
    out.push_str(&text[last..]);
    out
}

fn path_delimiter(byte: u8) -> bool {
    byte.is_ascii_whitespace() || matches!(byte, b'"' | b'\'' | b'`' | b'<' | b'>')
}

fn consume_path(bytes: &[u8], start: usize) -> usize {
    let mut end = start;
    while end < bytes.len() && !path_delimiter(bytes[end]) {
        end += 1;
    }
    // Paths with spaces: keep consuming " word" pieces while the next
    // word still looks like a path segment (contains a separator).
    for _ in 0..4 {
        if end >= bytes.len() || bytes[end] != b' ' {
            break;
        }
        let mut next_end = end + 1;
        while next_end < bytes.len() && !path_delimiter(bytes[next_end]) {
            next_end += 1;
        }
        let word = &bytes[end + 1..next_end];
        if word.contains(&b'/') || word.contains(&b'\\') {
            end = next_end;
        } else {
            break;
        }
    }
    while end > start
        && matches!(bytes[end - 1], b':' | b';' | b',' | b')' | b']' | b'}')
    {
        end -= 1;
    }
    end
}

fn has_two_segments(bytes: &[u8], start: usize, end: usize) -> bool {
    bytes[start..end].iter().filter(|byte| **byte == b'/').count() >= 2
}

fn path_start_at(bytes: &[u8], i: usize) -> Option<usize> {
    let prev_is_word = i > 0
        && (bytes[i - 1].is_ascii_alphanumeric()
            || matches!(bytes[i - 1], b'_' | b'-' | b'\\'));
    // Windows drive path: <letter>:\ or <letter>:/ at a word boundary
    // (the boundary check keeps URL schemes like "https://" intact).
    if !prev_is_word
        && bytes[i].is_ascii_alphabetic()
        && bytes.len() > i + 2
        && bytes[i + 1] == b':'
        && matches!(bytes[i + 2], b'\\' | b'/')
    {
        return Some(i);
    }
    // UNC path: \\server\share\...
    if !prev_is_word
        && bytes[i] == b'\\'
        && bytes.len() > i + 2
        && bytes[i + 1] == b'\\'
        && bytes[i + 2].is_ascii_alphanumeric()
    {
        return Some(i);
    }
    // POSIX path: /seg/seg at a boundary (not part of a URL: a preceding
    // '/' or alphanumeric rules the URL "://" and host segments out).
    if bytes[i] == b'/'
        && (i == 0
            || !(bytes[i - 1].is_ascii_alphanumeric()
                || matches!(bytes[i - 1], b'/' | b'_' | b'-' | b'.')))
        && bytes.len() > i + 1
        && (bytes[i + 1].is_ascii_alphanumeric() || matches!(bytes[i + 1], b'_' | b'.' | b'-'))
    {
        let end = consume_path(bytes, i);
        if has_two_segments(bytes, i, end) {
            return Some(i);
        }
    }
    None
}
