//! The `contract` harness: the checks of `WRITERS.md` for every format on the one-reader, two-writers contract.
//!
//! Each format plugs in with a module that implements [`harness::Format`] and calls [`harness::run`]. `toy.rs` proves
//! each check fails on a document built to break it.

#![allow(clippy::unwrap_used, clippy::expect_used, clippy::panic)]

mod andi;
mod harness;
mod omnic;
mod toy;
