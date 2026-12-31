// SPDX-License-Identifier: Apache-2.0
//! Budgeted archive, compound-file, and compression primitives shared by
//! cadmpeg container codecs.
//!
//! - [`ArchiveSnapshot`] and [`EntryRecord`] inspect and inflate ZIP archives
//!   against a [`cadmpeg_core::decode::DecodeContext`] budget.
//! - [`member_options`] gives a written ZIP member the same header on each
//!   machine.
//! - [`MemberPath`] states the place in a package that a member name gives.
//! - [`PackageEvidence`] tells a ZIP-based format from the first bytes of a file.
//! - [`compound`] reads Microsoft Compound File Binary (CFB v3/v4) containers.
//! - [`compression`] inflates zlib, raw-DEFLATE, GZIP, and related streams,
//!   and explodes PKWARE DCL implode members, under decode caps.
//! - [`msgpack`] decodes bounded `MessagePack` values.
//! - [`property_set`] reads OLE property-set streams.
//! - [`scan`] provides bounded container scanning helpers.

mod archive;
pub mod compound;
pub mod compression;
mod layout;
pub mod msgpack;
pub mod property_set;
pub mod scan;

pub use archive::evidence::{local_member_names, LocalMember, PackageEvidence, PackagePolicy};
pub use archive::local::cp437_to_latin1;
pub use archive::write::{
    member_options, push_central_header, push_end_of_central_directory, push_local_header,
    RawZipMember,
};
pub use archive::{
    normalize_member_name, ArchiveSnapshot, EntryRecord, MemberPath, PhysicalSpan, ZipCompression,
    ZipSpanRole,
};
pub use cadmpeg_core::text::has_extension;
