#![forbid(unsafe_code)]

//! Pure decisions; the caller commits only after locked preflight.
/// Compare repository values, baselines and local state.
pub mod data;
pub mod diff;
pub mod document;
/// Resolve interrupted effect dispatches.
pub mod runtime;
/// Recover writes to individual settings.
pub mod store;
pub mod template;
