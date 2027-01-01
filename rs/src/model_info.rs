//! Context window sizes, mirroring `py/ai_six/llm_providers/model_info.py`. Unknown models fall
//! back to [`DEFAULT_CONTEXT_WINDOW`]; set `context_window_size` in the config to override.

pub const DEFAULT_CONTEXT_WINDOW: u64 = 128_000;

const CONTEXT_WINDOWS: &[(&str, u64)] = &[
    ("gpt-5", 400_000),
    ("gpt-4o", 128_000),
    ("auto/coding:free", 128_000),
    ("auto/chat:free", 128_000),
    ("auto/reasoning:free", 128_000),
    ("qwen2.5-coder:32b", 128_000),
    ("qwen3.6:35b-a3b-coding-nvfp4", 128_000),
    ("gpt-oss:20b", 128_000),
    ("gpt-oss:120b", 128_000),
    ("deepseek-r1:70b", 128_000),
    ("devstral:24b", 128_000),
];

pub fn context_window_size(model_id: &str) -> Option<u64> {
    CONTEXT_WINDOWS
        .iter()
        .find(|(id, _)| *id == model_id)
        .map(|(_, size)| *size)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looks_up_known_models() {
        assert_eq!(context_window_size("gpt-5"), Some(400_000));
        assert_eq!(context_window_size("unknown"), None);
    }
}
