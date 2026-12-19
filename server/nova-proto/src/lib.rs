//! Generated bindings for Nova's schemas, and the control channel's framing.
//!
//! - [`save`]: `proto/nova.proto`, the persistence schema (`.nvs`, `.nvc`).
//! - [`control`]: `proto/nova_control.proto`, KSP client <-> server.
//! - [`topics`]: `proto/nova_topics.proto`, UI <-> server.
//! - [`debug`]: `proto/nova_debug.proto`, a development tool <-> server.
//! - [`realtime`]: `proto/nova_realtime.proto`, KSP client <-> server over
//!   UDP (snapshots and input).
//! - [`journal`]: `proto/nova_journal.proto`, the black box's journal of
//!   the server's inputs (nova-server alone writes and reads it).
//!
//! With the `json` feature every generated type is also `Serialize` and
//! `Deserialize` in protobuf's JSON mapping (pbjson), keeping the `.proto`
//! field names: a oneof's case is a key under its field name
//! (`{"dev_place": {...}}`), enums are their value names
//! (`"TOPIC_KIND_CLOCK"`; numbers are accepted too), 64-bit integers are
//! strings, bytes base64, and fields at their default value are printed
//! too.

/// The persistence schema, under its protobuf package name (the generated
/// control-channel code refers to it as `super::v1`).
#[allow(clippy::all)] // generated
pub mod v1 {
    include!(concat!(env!("OUT_DIR"), "/nova.v1.rs"));
    #[cfg(feature = "json")]
    include!(concat!(env!("OUT_DIR"), "/nova.v1.serde.rs"));
}
pub use v1 as save;

#[allow(clippy::all)] // generated
pub mod control {
    include!(concat!(env!("OUT_DIR"), "/nova.control.rs"));
    #[cfg(feature = "json")]
    include!(concat!(env!("OUT_DIR"), "/nova.control.serde.rs"));

    /// Numeric protocol version both ends must agree on.
    pub const PROTOCOL: u32 = ProtocolVersion::Current as u32;
}

#[allow(clippy::all)] // generated
pub mod topics {
    include!(concat!(env!("OUT_DIR"), "/nova.topics.rs"));
    #[cfg(feature = "json")]
    include!(concat!(env!("OUT_DIR"), "/nova.topics.serde.rs"));

    /// Numeric protocol version both ends must agree on.
    pub const PROTOCOL: u32 = ProtocolVersion::Current as u32;
}

#[allow(clippy::all)] // generated
pub mod debug {
    include!(concat!(env!("OUT_DIR"), "/nova.debug.rs"));
    #[cfg(feature = "json")]
    include!(concat!(env!("OUT_DIR"), "/nova.debug.serde.rs"));

    /// Numeric protocol version both ends must agree on.
    pub const PROTOCOL: u32 = ProtocolVersion::Current as u32;
}

/// The real-time channel's messages. Its version is the control channel's
/// (`control::PROTOCOL`).
#[allow(clippy::all)] // generated
pub mod realtime {
    include!(concat!(env!("OUT_DIR"), "/nova.realtime.rs"));
    #[cfg(feature = "json")]
    include!(concat!(env!("OUT_DIR"), "/nova.realtime.serde.rs"));
}

/// The black box's journal: a header and the core's inputs. Not a peer
/// protocol, so it has no version.
#[allow(clippy::all)] // generated
pub mod journal {
    include!(concat!(env!("OUT_DIR"), "/nova.journal.rs"));
    #[cfg(feature = "json")]
    include!(concat!(env!("OUT_DIR"), "/nova.journal.serde.rs"));
}

pub mod framing;
