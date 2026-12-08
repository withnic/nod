//! Vertical feature slices. Allowed inter-feature dependency direction:
//! `cleanup` -> `github` / `repo`, `github` -> `repo` -> `diff` -> `viewed` (never the reverse). `search`, `terminal`,
//! `editor` and `lsp` depend on no other feature.

pub mod cleanup;
pub mod diff;
pub mod editor;
pub mod github;
pub mod lsp;
pub mod repo;
pub mod search;
pub mod settings;
pub mod terminal;
pub mod viewed;
