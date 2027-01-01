//! Structured file tools: read with line numbers, write, and exact-string edit.

use std::fs;
use std::path::{Path, PathBuf};

use anyhow::{Context, Result, bail};
use serde_json::{Value, json};

use crate::tool::{Tool, opt_bool, opt_u64, str_arg};

pub const DEFAULT_READ_LIMIT: u64 = 2000;
pub const MAX_LINE_CHARS: usize = 2000;

fn resolve(cwd: &Path, path: &str) -> PathBuf {
    let p = Path::new(path);
    if p.is_absolute() {
        p.to_path_buf()
    } else {
        cwd.join(p)
    }
}

pub struct ReadFile {
    cwd: PathBuf,
}

impl ReadFile {
    pub fn new(cwd: &Path) -> Self {
        ReadFile {
            cwd: cwd.to_path_buf(),
        }
    }
}

impl Tool for ReadFile {
    fn name(&self) -> &str {
        "read_file"
    }

    fn description(&self) -> String {
        format!(
            "Read a text file and return its lines numbered like `cat -n`. Relative paths are \
             resolved against {}. Returns up to limit lines (default {DEFAULT_READ_LIMIT}) starting \
             at the 1-based line offset (default 1); lines longer than {MAX_LINE_CHARS} characters \
             are truncated.",
            self.cwd.display()
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file to read"},
                "offset": {"type": "integer", "description": "1-based line number to start from"},
                "limit": {"type": "integer", "description": "Maximum number of lines to return"},
            },
            "required": ["path"],
        })
    }

    fn run(&self, args: &Value) -> Result<String> {
        let path = resolve(&self.cwd, str_arg(args, "path")?);
        let offset = opt_u64(args, "offset")?.unwrap_or(1).max(1) as usize;
        let limit = opt_u64(args, "limit")?.unwrap_or(DEFAULT_READ_LIMIT).max(1) as usize;
        let bytes = fs::read(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let text = String::from_utf8_lossy(&bytes);
        if text.is_empty() {
            return Ok("(empty file)".into());
        }
        let lines: Vec<&str> = text.lines().collect();
        let total = lines.len();
        if offset > total {
            return Ok(format!(
                "(file has {total} lines; offset {offset} is past the end)"
            ));
        }
        let start = offset - 1;
        let end = (start + limit).min(total);
        let mut out = String::new();
        for (i, line) in lines[start..end].iter().enumerate() {
            let shown = if line.chars().count() > MAX_LINE_CHARS {
                let head: String = line.chars().take(MAX_LINE_CHARS).collect();
                format!("{head}... [line truncated]")
            } else {
                line.to_string()
            };
            out.push_str(&format!("{:>6}\t{shown}\n", start + i + 1));
        }
        if end < total {
            out.push_str(&format!(
                "... ({} more lines; read again with offset={})\n",
                total - end,
                end + 1
            ));
        }
        Ok(out)
    }
}

pub struct WriteFile {
    cwd: PathBuf,
}

impl WriteFile {
    pub fn new(cwd: &Path) -> Self {
        WriteFile {
            cwd: cwd.to_path_buf(),
        }
    }
}

impl Tool for WriteFile {
    fn name(&self) -> &str {
        "write_file"
    }

    fn description(&self) -> String {
        format!(
            "Create or overwrite a file with the given content, creating parent directories as \
             needed. Relative paths are resolved against {}. Prefer edit_file for changes to \
             existing files.",
            self.cwd.display()
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file to write"},
                "content": {"type": "string", "description": "The full file content"},
            },
            "required": ["path", "content"],
        })
    }

    fn run(&self, args: &Value) -> Result<String> {
        let path = resolve(&self.cwd, str_arg(args, "path")?);
        let content = str_arg(args, "content")?;
        if let Some(parent) = path.parent().filter(|p| !p.as_os_str().is_empty()) {
            fs::create_dir_all(parent)
                .with_context(|| format!("cannot create {}", parent.display()))?;
        }
        fs::write(&path, content).with_context(|| format!("cannot write {}", path.display()))?;
        Ok(format!(
            "Wrote {} bytes to {}",
            content.len(),
            path.display()
        ))
    }
}

pub struct EditFile {
    cwd: PathBuf,
}

impl EditFile {
    pub fn new(cwd: &Path) -> Self {
        EditFile {
            cwd: cwd.to_path_buf(),
        }
    }
}

impl Tool for EditFile {
    fn name(&self) -> &str {
        "edit_file"
    }

    fn description(&self) -> String {
        format!(
            "Edit a file by replacing an exact string. old_string must match the file exactly, \
             including whitespace and indentation, and must occur once unless replace_all is \
             true; include surrounding lines to make it unique. Read the file first. Relative \
             paths are resolved against {}.",
            self.cwd.display()
        )
    }

    fn parameters(&self) -> Value {
        json!({
            "type": "object",
            "properties": {
                "path": {"type": "string", "description": "Path of the file to edit"},
                "old_string": {"type": "string", "description": "Exact text to replace"},
                "new_string": {"type": "string", "description": "Replacement text"},
                "replace_all": {"type": "boolean", "description": "Replace every occurrence (default false)"},
            },
            "required": ["path", "old_string", "new_string"],
        })
    }

    fn run(&self, args: &Value) -> Result<String> {
        let path = resolve(&self.cwd, str_arg(args, "path")?);
        let old = str_arg(args, "old_string")?;
        let new = str_arg(args, "new_string")?;
        let replace_all = opt_bool(args, "replace_all")?.unwrap_or(false);
        if old.is_empty() {
            bail!("old_string must not be empty; use write_file to create or overwrite a file");
        }
        if old == new {
            bail!("old_string and new_string are identical; nothing to change");
        }
        let text =
            fs::read_to_string(&path).with_context(|| format!("cannot read {}", path.display()))?;
        let count = text.matches(old).count();
        if count == 0 {
            bail!(
                "old_string not found in {}; it must match exactly, including whitespace and indentation",
                path.display()
            );
        }
        if count > 1 && !replace_all {
            bail!(
                "old_string occurs {count} times in {}; include more surrounding context to make it unique, or set replace_all to true",
                path.display()
            );
        }
        let (updated, replaced) = if replace_all {
            (text.replace(old, new), count)
        } else {
            (text.replacen(old, new, 1), 1)
        };
        fs::write(&path, updated).with_context(|| format!("cannot write {}", path.display()))?;
        let plural = if replaced == 1 { "" } else { "s" };
        Ok(format!(
            "Replaced {replaced} occurrence{plural} in {}",
            path.display()
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn writes_reads_and_edits() {
        let dir = tempfile::tempdir().unwrap();
        let cwd = dir.path();
        let out = WriteFile::new(cwd)
            .run(&json!({"path": "sub/a.txt", "content": "one\ntwo\ntwo\n"}))
            .unwrap();
        assert!(out.starts_with("Wrote 12 bytes"));

        let read = ReadFile::new(cwd)
            .run(&json!({"path": "sub/a.txt"}))
            .unwrap();
        assert_eq!(read, "     1\tone\n     2\ttwo\n     3\ttwo\n");
        let page = ReadFile::new(cwd)
            .run(&json!({"path": "sub/a.txt", "offset": 2, "limit": 1}))
            .unwrap();
        assert_eq!(
            page,
            "     2\ttwo\n... (1 more lines; read again with offset=3)\n"
        );

        let edit = EditFile::new(cwd);
        let err = edit
            .run(&json!({"path": "sub/a.txt", "old_string": "two", "new_string": "2"}))
            .unwrap_err();
        assert!(err.to_string().contains("occurs 2 times"));
        let err = edit
            .run(&json!({"path": "sub/a.txt", "old_string": "three", "new_string": "3"}))
            .unwrap_err();
        assert!(err.to_string().contains("not found"));
        edit.run(&json!({"path": "sub/a.txt", "old_string": "one\n", "new_string": "1\n"}))
            .unwrap();
        let out = edit
            .run(&json!({"path": "sub/a.txt", "old_string": "two", "new_string": "2", "replace_all": true}))
            .unwrap();
        assert!(out.starts_with("Replaced 2 occurrences"));
        assert_eq!(
            fs::read_to_string(cwd.join("sub/a.txt")).unwrap(),
            "1\n2\n2\n"
        );
    }

    #[test]
    fn rejects_empty_and_no_op_edits() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("a.txt"), "x").unwrap();
        let edit = EditFile::new(dir.path());
        assert!(
            edit.run(&json!({"path": "a.txt", "old_string": "", "new_string": "y"}))
                .is_err()
        );
        assert!(
            edit.run(&json!({"path": "a.txt", "old_string": "x", "new_string": "x"}))
                .is_err()
        );
    }

    #[test]
    fn preserves_crlf_line_endings() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("crlf.txt");
        fs::write(&path, b"a\r\nb\r\n").unwrap();
        let read = ReadFile::new(dir.path())
            .run(&json!({"path": "crlf.txt"}))
            .unwrap();
        assert_eq!(read, "     1\ta\n     2\tb\n");
        EditFile::new(dir.path())
            .run(&json!({"path": "crlf.txt", "old_string": "b", "new_string": "c"}))
            .unwrap();
        assert_eq!(fs::read(&path).unwrap(), b"a\r\nc\r\n");
    }

    #[test]
    fn reads_empty_and_missing_files() {
        let dir = tempfile::tempdir().unwrap();
        fs::write(dir.path().join("empty.txt"), "").unwrap();
        let read = ReadFile::new(dir.path());
        assert_eq!(
            read.run(&json!({"path": "empty.txt"})).unwrap(),
            "(empty file)"
        );
        assert!(read.run(&json!({"path": "nope.txt"})).is_err());
    }
}
