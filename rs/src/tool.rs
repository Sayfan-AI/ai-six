//! The tool interface and argument helpers.

use anyhow::{Result, anyhow, bail};
use serde_json::{Value, json};

pub trait Tool: Send + Sync {
    fn name(&self) -> &str;
    fn description(&self) -> String;
    /// JSON Schema for the tool's arguments object.
    fn parameters(&self) -> Value;
    fn run(&self, args: &Value) -> Result<String>;

    /// OpenAI Chat Completions function tool definition.
    fn spec(&self) -> Value {
        json!({
            "type": "function",
            "function": {
                "name": self.name(),
                "description": self.description(),
                "parameters": self.parameters(),
            }
        })
    }
}

pub fn str_arg<'a>(args: &'a Value, key: &str) -> Result<&'a str> {
    args.get(key)
        .and_then(Value::as_str)
        .ok_or_else(|| anyhow!("missing required string argument '{key}'"))
}

/// Models sometimes send numbers as strings, so accept both.
pub fn opt_u64(args: &Value, key: &str) -> Result<Option<u64>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Number(n)) => n
            .as_u64()
            .map(Some)
            .ok_or_else(|| anyhow!("argument '{key}' must be a non-negative integer")),
        Some(Value::String(s)) if s.trim().is_empty() => Ok(None),
        Some(Value::String(s)) => s
            .trim()
            .parse()
            .map(Some)
            .map_err(|_| anyhow!("argument '{key}' must be a non-negative integer")),
        Some(_) => bail!("argument '{key}' must be a non-negative integer"),
    }
}

pub fn opt_bool(args: &Value, key: &str) -> Result<Option<bool>> {
    match args.get(key) {
        None | Some(Value::Null) => Ok(None),
        Some(Value::Bool(b)) => Ok(Some(*b)),
        Some(Value::String(s)) => match s.trim().to_ascii_lowercase().as_str() {
            "true" => Ok(Some(true)),
            "false" | "" => Ok(Some(false)),
            _ => bail!("argument '{key}' must be a boolean"),
        },
        Some(_) => bail!("argument '{key}' must be a boolean"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_loose_argument_types() {
        let args = json!({"n": "42", "m": 7, "b": "true", "c": false});
        assert_eq!(opt_u64(&args, "n").unwrap(), Some(42));
        assert_eq!(opt_u64(&args, "m").unwrap(), Some(7));
        assert_eq!(opt_u64(&args, "missing").unwrap(), None);
        assert_eq!(opt_bool(&args, "b").unwrap(), Some(true));
        assert_eq!(opt_bool(&args, "c").unwrap(), Some(false));
        assert!(str_arg(&args, "missing").is_err());
    }
}
