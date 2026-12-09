//! Vertical feature slices. Allowed inter-feature dependency direction:
//! `cleanup` -> `github` / `repo`, `github` -> `repo` -> `diff` -> `viewed`
//! (never the reverse), and `root` -> `diff` / `editor` (`root` never imports
//! `repo`; `diff` / `editor` never import `root`). `search`, `terminal`,
//! `editor` and `lsp` depend on no other feature.

pub mod cleanup;
pub mod diff;
pub mod editor;
pub mod github;
pub mod lsp;
pub mod repo;
pub mod root;
pub mod search;
pub mod settings;
pub mod terminal;
pub mod viewed;
