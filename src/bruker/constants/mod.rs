//! Bruker TopSpin constants, by table kind: vendor file hashes, the parameter names `jcamp.rs` knows, the old cleaner's
//! allowlists, and the sourced closed tables of the measurement document.

mod cleaner;
mod hashes;
mod keys;
mod sourced;

pub use cleaner::*;
pub use hashes::*;
pub use keys::*;
pub use sourced::*;
