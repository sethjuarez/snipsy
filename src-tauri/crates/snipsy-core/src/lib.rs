//! Snipsy's project model, rules, validator and file store, shared by the
//! desktop app and the `snipsy-cli` command line. Nothing here runs an
//! automation or reads the launch trust store; `probe` only checks whether
//! a launch target exists or a wait target answers.

pub mod check;
pub mod images;
pub mod models;
pub mod ops;
pub mod preview;
pub mod probe;
pub mod rules;
pub mod schema;
pub mod snippet_text;
pub mod spec;
pub mod store;
pub mod tokens;
pub mod validate;
