//! Adapters implementing the application ports.

pub mod claude_host;
pub mod claude_settings;
pub mod claude_stream;
pub mod claude_titles;
pub mod clock;
pub mod data_move;
pub mod desktop;
pub mod error_log;
pub mod git_changes;
pub mod git_worktrees;
pub mod github_prs;
pub mod github_releases;
pub mod hook_setup;
pub mod memory;
pub mod paths;
pub mod preferences;
pub mod sqlite;
pub mod terminal;
pub mod updater;
