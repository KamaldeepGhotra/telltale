//! Speaks ELM327 and standard OBD-II (SAE J1979), read-only.
//!
//! All commands leave through `session::Session::send`, which checks the allowlist.

pub mod allowlist;
pub mod decode;
pub mod reply;
pub mod session;
