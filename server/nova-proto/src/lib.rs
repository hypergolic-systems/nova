//! Generated bindings for Nova's schemas, and the control channel's framing.
//!
//! - [`save`]: `proto/nova.proto`, the persistence schema (`.nvs`, `.nvc`).
//! - [`control`]: `proto/nova_control.proto`, KSP client <-> server.
//! - [`topics`]: `proto/nova_topics.proto`, UI <-> server.
//! - [`debug`]: `proto/nova_debug.proto`, a development tool <-> server.

/// The persistence schema, under its protobuf package name (the generated
/// control-channel code refers to it as `super::v1`).
pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/nova.v1.rs"));
}
pub use v1 as save;

pub mod control {
    include!(concat!(env!("OUT_DIR"), "/nova.control.rs"));

    /// Numeric protocol version both ends must agree on.
    pub const PROTOCOL: u32 = ProtocolVersion::Current as u32;
}

pub mod topics {
    include!(concat!(env!("OUT_DIR"), "/nova.topics.rs"));

    /// Numeric protocol version both ends must agree on.
    pub const PROTOCOL: u32 = ProtocolVersion::Current as u32;
}

pub mod debug {
    include!(concat!(env!("OUT_DIR"), "/nova.debug.rs"));

    /// Numeric protocol version both ends must agree on.
    pub const PROTOCOL: u32 = ProtocolVersion::Current as u32;
}

pub mod framing;
