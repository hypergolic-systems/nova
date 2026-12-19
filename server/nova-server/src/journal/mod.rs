//! The black box: journals of the server's inputs, and their replay
//! (docs/superpowers/specs/2026-12-19-black-box-design.md).
//!
//! - [`input`]: the core's [`crate::core::Input`] to and from a journal record.

pub mod input;

pub use input::{input_from_proto, input_to_proto, kind_name};
pub use nova_proto::journal as pj;
