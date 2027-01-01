//! Built-in tools: a `bash` tool plus structured file tools.
//!
//! The shell tool covers what the Python version wraps one command at a time (ls, git,
//! kubectl, ...). The file tools exist because models edit files far more reliably with exact
//! string replacement than with sed or patch. None of this is a security boundary; run the
//! agent in a sandbox for that.

pub mod bash;
pub mod files;

use std::path::Path;

pub use bash::Bash;
pub use files::{EditFile, ReadFile, WriteFile};

use crate::tool::Tool;

/// Per-stream output limit for tool results sent back to the model.
pub const MAX_OUTPUT_BYTES: usize = 30_000;

pub fn builtin_tools(cwd: &Path) -> Vec<Box<dyn Tool>> {
    vec![
        Box::new(Bash::new(cwd)),
        Box::new(ReadFile::new(cwd)),
        Box::new(WriteFile::new(cwd)),
        Box::new(EditFile::new(cwd)),
    ]
}

/// Keep the head and tail of oversized output, noting how much was cut from the middle.
pub fn truncate_middle(bytes: &[u8], limit: usize) -> String {
    if bytes.len() <= limit {
        return String::from_utf8_lossy(bytes).into_owned();
    }
    let half = limit / 2;
    format!(
        "{}\n... [{} bytes truncated] ...\n{}",
        String::from_utf8_lossy(&bytes[..half]),
        bytes.len() - 2 * half,
        String::from_utf8_lossy(&bytes[bytes.len() - half..])
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn truncates_the_middle() {
        assert_eq!(truncate_middle(b"short", 10), "short");
        let out = truncate_middle(b"aaaaXXXXXXbbbb", 8);
        assert_eq!(out, "aaaa\n... [6 bytes truncated] ...\nbbbb");
    }
}
