//! Shared low-level byte-reading primitives for the CATIA codec.
//!
//! `wire` owns the checked [`Cursor`] and the compact-int / reference-token
//! readers shared by the `b5` and `e5` families.

pub(crate) mod bytes;
pub(crate) mod compact_unsigned;
pub(crate) mod cursor;
pub(crate) mod object_reference;
pub(crate) mod proxy;
pub(crate) mod records;
pub(crate) mod source_frame;
pub(crate) mod stored_identity;
pub(crate) mod tokens;
