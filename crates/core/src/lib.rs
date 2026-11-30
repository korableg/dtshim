//! Wire protocol shared by the `dtshim` client and the `dtshimd` host daemon.
//!
//! This crate is an implementation detail of those two programs: they pin its
//! exact version, and its API may change in any release.

pub mod codec;
pub mod env;
pub mod model;
pub mod socket;
