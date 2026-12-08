//! Snipsy's project model, rules, validator and file store, shared by the
//! desktop app and the `snipsy-cli` command line. Nothing here runs an
//! automation, touches the network, or reads the launch trust store.

pub mod models;
pub mod ops;
pub mod rules;
pub mod schema;
pub mod snippet_text;
pub mod store;
pub mod validate;
