//! Vertical feature slices. Allowed inter-feature dependency direction:
//! `repo` -> `diff` -> `viewed` (never the reverse).

pub mod repo;
pub mod viewed;
