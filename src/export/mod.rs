//! Writers that turn a neutral measurement into an open file format.
//!
//! A writer takes only a neutral struct of numbers and closed enums, never a vendor file, so no text from a lab
//! file can reach its output. See [`mzml`].

pub mod mzml;
