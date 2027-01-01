//! AI-6: agentic AI focused on tool use (Rust version).
//!
//! Mirrors the Python implementation in `py/ai_six`: the same config file format and the
//! same session files, so either implementation can resume the other's sessions.

pub mod a2a;
pub mod agent;
pub mod builder;
pub mod config;
pub mod mcp;
pub mod message;
pub mod model_info;
pub mod provider;
pub mod session;
pub mod tool;
pub mod tools;

pub use agent::Agent;
pub use builder::{BuildOptions, Built, ToolObserver, build_agent};
pub use config::Config;
pub use message::{Message, Role, ToolCall, Usage};
pub use provider::{LlmProvider, OpenAIProvider};
pub use session::Session;
pub use tool::Tool;
