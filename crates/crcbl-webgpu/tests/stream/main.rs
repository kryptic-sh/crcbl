//! The encoding's own suite: every command shape out and back, and every way a
//! buffer can be wrong.
//!
//! An integration test rather than a `#[cfg(test)]` module, because the encoding
//! is a public contract and this is the only place it gets exercised the way its
//! callers will: through the crate's exported surface, with nothing `pub(crate)`
//! in reach.

#[path = "../corpus/mod.rs"]
mod corpus;

mod bindings;
mod malformed;
mod pipelines;
mod resources;
mod transfers;
