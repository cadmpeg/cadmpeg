// SPDX-License-Identifier: Apache-2.0
//! Opt-in ISO 10303-26 (Part 26 HDF5, edition 1) profile adapter for AP242.
//!
//! Uses a clean-room, pure-Rust HDF5 Version 2 binary framing (8-byte HDF5
//! signature `\x89HDF\r\n\x1a\n`, superblock v2 with Jenkins lookup3 checksum,
//! `OHDR` v2 object headers with hard-link, attribute, datatype, dataspace,
//! fill-value, and contiguous data-layout messages).
//!
//! Default un-opted [`crate::StepCodec::decode`] and
//! [`crate::StepCodec::inspect`] continue to classify and refuse
//! `step:part26-hdf5` inputs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::bytes::take_at_checked;
use cadmpeg_core::bytes::RangeError;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{bounded_len, View};
use cadmpeg_ir::document::CadIr;

use crate::dialect::registry_ids::STEP_PART26_HDF5;
use crate::dialect::StepSchema;
use crate::express_population::{
    ap242_schema_oid, validate_reference_depth, Population, PopulationHeader, PopulationPartial,
    PopulationRecord, PopulationValue, AP242_EXPRESS_SCHEMA,
};
use crate::options::StepWriteOptions;

/// HDF5 8-byte file signature.
const HDF5_SIGNATURE: &[u8; 8] = b"\x89HDF\r\n\x1a\n";
/// Undefined 64-bit HDF5 address sentinel.
const UNDEF_ADDR: u64 = u64::MAX;
/// Superblock v2 fixed size in bytes.
const SUPERBLOCK_V2_SIZE: usize = 48;

/// Canonical mapping edition label for ISO/TS 10303-26 edition 1.
pub(crate) const PART26_ED1_EDITION: &str = "ISO/TS 10303-26:2011 ed-1";

// HDF5 OHDR v2 message types used by this clean-room writer/reader.
const MSG_DATASPACE: u8 = 0x01;
const MSG_DATATYPE: u8 = 0x03;
const MSG_FILL_VALUE: u8 = 0x05;
const MSG_LINK: u8 = 0x06;
const MSG_DATA_LAYOUT: u8 = 0x08;
const MSG_ATTRIBUTE: u8 = 0x0C;

// Typed value tags inside Part 26 entity instance dataset rows.
const TAG_OMITTED: u8 = 0x00;
const TAG_DERIVED: u8 = 0x01;
const TAG_INTEGER: u8 = 0x02;
const TAG_REAL: u8 = 0x03;
const TAG_STRING: u8 = 0x04;
const TAG_ENUMERATION: u8 = 0x05;
const TAG_BINARY: u8 = 0x06;
const TAG_INSTANCE_REF_HANDLE: u8 = 0x07;
const TAG_LIST: u8 = 0x08;
const TAG_TYPED: u8 = 0x09;
const TAG_EXTERNAL_REF: u8 = 0x0A;
const TAG_CONST_ENTITY: u8 = 0x0B;
const TAG_CONST_VALUE: u8 = 0x0C;
const TAG_RESOURCE: u8 = 0x0D;
const TAG_RAW_STRING_BYTES: u8 = 0x0E;

/// Explicit profile binding required to admit an ISO 10303-26 HDF5 population.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part26Hdf5Profile {
    /// Stable profile identifier recorded in decoded source provenance.
    pub profile_id: String,
    /// Bound AP242 application protocol edition (`Ap242Edition1..=3`).
    pub ap_edition: StepSchema,
    /// Governing EXPRESS schema name.
    pub express_schema: String,
    /// Governing EXPRESS schema identifier (name + OID arcs).
    pub schema_identifier: String,
    /// Bound ISO/TS 10303-26 mapping edition label.
    pub mapping_edition: String,
}

impl Part26Hdf5Profile {
    /// Default AP242 Edition 3 profile bound to ISO/TS 10303-26 edition 1.
    #[must_use]
    pub fn ap242_ed3() -> Self {
        Self::build_ap242(StepSchema::Ap242Edition3, "ed3", "1 0 10303 442 4 1 4")
    }

    /// Constructs a Part 26 HDF5 profile for an AP242 edition (`Ap242Edition1`,
    /// `Ap242Edition2`, or `Ap242Edition3`).
    ///
    /// # Errors
    ///
    /// Returns [`Part26Hdf5Error::UnsupportedProfile`] for non-AP242 schemas.
    pub fn for_ap242_edition(schema: StepSchema) -> Result<Self, Part26Hdf5Error> {
        let oid = ap242_schema_oid(schema).ok_or_else(|| Part26Hdf5Error::UnsupportedProfile {
            detail: format!("Part 26 HDF5 profile only supports AP242 editions, got {schema:?}"),
        })?;
        let tag = match schema {
            StepSchema::Ap242Edition1 => "ed1",
            StepSchema::Ap242Edition2 => "ed2",
            StepSchema::Ap242Edition3 => "ed3",
            StepSchema::Ap203Edition1 | StepSchema::Ap203Edition2 | StepSchema::Ap214 => {
                return Err(Part26Hdf5Error::UnsupportedProfile {
                    detail: format!(
                        "Part 26 HDF5 profile only supports AP242 editions, got {schema:?}"
                    ),
                });
            }
        };
        Ok(Self::build_ap242(schema, tag, oid))
    }

    fn build_ap242(ap_edition: StepSchema, tag: &str, oid: &str) -> Self {
        Self {
            profile_id: format!("ap242-{tag}-part26-ed1"),
            ap_edition,
            express_schema: AP242_EXPRESS_SCHEMA.to_owned(),
            schema_identifier: format!("{AP242_EXPRESS_SCHEMA} {{ {oid} }}"),
            mapping_edition: PART26_ED1_EDITION.to_owned(),
        }
    }

    fn schema_group_name(&self) -> String {
        format!("{}_encoding", self.express_schema)
    }
}

/// Resource and expansion limits enforced by [`decode_part26_hdf5`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Part26Hdf5Limits {
    /// Maximum accepted input byte length.
    pub max_bytes: usize,
    /// Maximum accepted entity dataset count.
    pub max_datasets: usize,
    /// Maximum accepted entity instance count across all datasets.
    pub max_instances: usize,
    /// Maximum accepted length of any ordered aggregate.
    pub max_aggregate_len: usize,
    /// Maximum accepted acyclic entity-reference chain depth.
    pub max_ref_depth: usize,
}

impl Default for Part26Hdf5Limits {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024 * 1024,
            max_datasets: 10_000,
            max_instances: 100_000,
            max_aggregate_len: 10_000,
            max_ref_depth: 64,
        }
    }
}

/// Typed structured error returned by the opt-in Part 26 HDF5 adapter.
#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum Part26Hdf5Error {
    /// Input exceeds [`Part26Hdf5Limits::max_bytes`].
    #[error("Part 26 HDF5 input size {actual} exceeds limit {limit}")]
    ByteLimitExceeded {
        /// Actual byte length.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Dataset count exceeds [`Part26Hdf5Limits::max_datasets`].
    #[error("Part 26 HDF5 dataset count {actual} exceeds limit {limit}")]
    DatasetLimitExceeded {
        /// Actual dataset count.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Total instance count exceeds [`Part26Hdf5Limits::max_instances`].
    #[error("Part 26 HDF5 instance count {actual} exceeds limit {limit}")]
    InstanceLimitExceeded {
        /// Actual instance count.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Ordered aggregate length exceeds [`Part26Hdf5Limits::max_aggregate_len`].
    #[error("Part 26 HDF5 entity #{entity_id} aggregate length {actual} exceeds limit {limit}")]
    AggregateLimitExceeded {
        /// Owning entity instance identifier.
        entity_id: u64,
        /// Actual aggregate length.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Acyclic reference chain exceeds [`Part26Hdf5Limits::max_ref_depth`].
    #[error(
        "Part 26 HDF5 reference chain at entity #{entity_id} depth {actual} exceeds limit {limit}"
    )]
    ReferenceDepthExceeded {
        /// Entity instance identifier where the limit was reached.
        entity_id: u64,
        /// Actual chain depth.
        actual: usize,
        /// Configured limit.
        limit: usize,
    },
    /// Input does not begin with a valid HDF5 signature.
    #[error("invalid HDF5 file signature")]
    InvalidSignature,
    /// Jenkins lookup3 checksum verification failed.
    #[error("HDF5 checksum mismatch in {context}")]
    InvalidChecksum {
        /// Container section where checksum verification failed.
        context: String,
    },
    /// HDF5 container framing is malformed or truncated.
    #[error("malformed Part 26 HDF5 container: {detail}")]
    MalformedContainer {
        /// Framing error detail.
        detail: String,
    },
    /// Declared schema identifier does not match the bound profile.
    #[error("Part 26 HDF5 schema mismatch: expected {expected:?}, got {actual:?}")]
    SchemaMismatch {
        /// Expected schema identifier.
        expected: String,
        /// Observed schema identifier.
        actual: Option<String>,
    },
    /// Declared mapping edition does not match the bound profile.
    #[error("Part 26 HDF5 mapping edition mismatch: expected {expected:?}, got {actual:?}")]
    MappingEditionMismatch {
        /// Expected mapping edition label.
        expected: String,
        /// Observed mapping edition label.
        actual: Option<String>,
    },
    /// Two entity rows declare the same `Entity-Instance-Identifier`.
    #[error("Part 26 HDF5 contains duplicate Entity-Instance-Identifier #{id}")]
    DuplicateEntityId {
        /// Duplicated instance identifier.
        id: u64,
    },
    /// An `_HDF_INSTANCE_REFERENCE_HANDLE_` points outside dataset/row bounds.
    #[error("Part 26 HDF5 entity #{from_id} references missing handle (dataset={dataset_index}, instance={instance_index})")]
    MissingReferenceTarget {
        /// Source entity instance identifier.
        from_id: u64,
        /// Referenced dataset index.
        dataset_index: u32,
        /// Referenced row index within that dataset.
        instance_index: u32,
    },
    /// An entity row's `set_unset_bitmap` disagrees with its encoded argument presence.
    #[error("Part 26 HDF5 entity #{entity_id} arg {arg_index} invalid set_unset_bitmap: {detail}")]
    InvalidOptionalBitmap {
        /// Owning entity instance identifier.
        entity_id: u64,
        /// Argument position within the partial.
        arg_index: usize,
        /// Bitmap mismatch detail.
        detail: String,
    },
    /// A row contains an invalid tag or malformed literal.
    #[error("Part 26 HDF5 entity #{entity_id} invalid value: {detail}")]
    InvalidValue {
        /// Owning entity instance identifier.
        entity_id: u64,
        /// Value validation error detail.
        detail: String,
    },
    /// Requested profile binding is unsupported.
    #[error("unsupported Part 26 HDF5 profile: {detail}")]
    UnsupportedProfile {
        /// Reason the profile was rejected.
        detail: String,
    },
    /// Underlying codec error while bridging with the Part 21 pipeline.
    #[error("Part 26 HDF5 codec error: {message}")]
    Codec {
        /// Codec error message.
        message: String,
    },
}

/// Validates and decodes an ISO 10303-26 HDF5 binary population under an
/// explicit [`Part26Hdf5Profile`] binding and [`Part26Hdf5Limits`].
///
/// # Errors
///
/// Returns a typed [`Part26Hdf5Error`] when limits, HDF5 checksums/framing,
/// schema/edition binding, `set_unset_bitmap`, typed reference handles, or
/// value encodings fail validation.
pub fn decode_part26_hdf5(
    bytes: &[u8],
    profile: &Part26Hdf5Profile,
    limits: &Part26Hdf5Limits,
) -> Result<CadIr, Part26Hdf5Error> {
    if bytes.len() > limits.max_bytes {
        return Err(Part26Hdf5Error::ByteLimitExceeded {
            actual: bytes.len(),
            limit: limits.max_bytes,
        });
    }
    let population = read_population_hdf5(bytes, profile, limits)?;

    let mut attrs = BTreeMap::new();
    attrs.insert(
        cadmpeg_core::nonblank_literal!("part26_profile"),
        profile.profile_id.clone(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_literal!("part26_mapping_edition"),
        profile.mapping_edition.clone(),
    );
    attrs.insert(
        cadmpeg_core::nonblank_literal!("part26_express_schema"),
        profile.schema_identifier.clone(),
    );

    population
        .decode_to_ir(bytes, STEP_PART26_HDF5, attrs)
        .map_err(|e| Part26Hdf5Error::Codec {
            message: e.to_string(),
        })
}

/// Serializes `ir` as a deterministic ISO 10303-26 HDF5 binary file bound to
/// `profile` using clean-room pure-Rust HDF5 Version 2 framing.
///
/// # Errors
///
/// Returns a typed [`Part26Hdf5Error`] if export or binary framing fails.
pub fn write_part26_hdf5(
    ir: &CadIr,
    profile: &Part26Hdf5Profile,
    options: &StepWriteOptions,
) -> Result<Vec<u8>, Part26Hdf5Error> {
    let population = Population::from_ir(ir, profile.ap_edition, options).map_err(|e| {
        Part26Hdf5Error::Codec {
            message: e.to_string(),
        }
    })?;
    write_population_hdf5(&population, profile)
}

// ---------------------------------------------------------------------------
// Jenkins lookup3 (HDF5 H5_checksum_lookup3, initval = 0)
// ---------------------------------------------------------------------------

#[inline]
fn rot32(x: u32, k: u32) -> u32 {
    x.rotate_left(k)
}

#[inline]
fn mix(a: &mut u32, b: &mut u32, c: &mut u32) {
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *a = a.wrapping_sub(*c);
    *a ^= rot32(*c, 4);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *c = c.wrapping_add(*b);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *b = b.wrapping_sub(*a);
    *b ^= rot32(*a, 6);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *a = a.wrapping_add(*c);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *c = c.wrapping_sub(*b);
    *c ^= rot32(*b, 8);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *b = b.wrapping_add(*a);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *a = a.wrapping_sub(*c);
    *a ^= rot32(*c, 16);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *c = c.wrapping_add(*b);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *b = b.wrapping_sub(*a);
    *b ^= rot32(*a, 19);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *a = a.wrapping_add(*c);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *c = c.wrapping_sub(*b);
    *c ^= rot32(*b, 4);
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *b = b.wrapping_add(*a);
}

#[inline]
fn final_mix(a: &mut u32, b: &mut u32, c: &mut u32) {
    *c ^= *b;
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *c = c.wrapping_sub(rot32(*b, 14));
    *a ^= *c;
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *a = a.wrapping_sub(rot32(*c, 11));
    *b ^= *a;
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *b = b.wrapping_sub(rot32(*a, 25));
    *c ^= *b;
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *c = c.wrapping_sub(rot32(*b, 16));
    *a ^= *c;
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *a = a.wrapping_sub(rot32(*c, 4));
    *b ^= *a;
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *b = b.wrapping_sub(rot32(*a, 14));
    *c ^= *b;
    // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
    *c = c.wrapping_sub(rot32(*b, 24));
}

fn jenkins_lookup3(data: &[u8]) -> u32 {
    let len_u32 = u32::try_from(data.len()).unwrap_or(0);
    // wrapping-exception: HDF5 lookup3 checksum initializes state modulo 2^32
    let init = 0xdead_beef_u32.wrapping_add(len_u32);
    let mut a = init;
    let mut b = init;
    let mut c = init;

    if data.is_empty() {
        return c;
    }

    let mut pos = 0_usize;
    while data.len().checked_sub(pos).is_some_and(|rem| rem > 12) {
        let Some(p1) = pos.checked_add(4) else {
            break;
        };
        let Some(p2) = pos.checked_add(8) else {
            break;
        };
        let Some(p3) = pos.checked_add(12) else {
            break;
        };
        let w0 = View::u32_le_at(data, pos).unwrap_or(0);
        let w1 = View::u32_le_at(data, p1).unwrap_or(0);
        let w2 = View::u32_le_at(data, p2).unwrap_or(0);
        // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
        a = a.wrapping_add(w0);
        // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
        b = b.wrapping_add(w1);
        // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
        c = c.wrapping_add(w2);
        mix(&mut a, &mut b, &mut c);
        pos = p3;
    }

    let rem = data.get(pos..).unwrap_or_default();
    if let Some(tail) = rem.get(8..) {
        let mut buf = [0u8; 4];
        for (slot, byte) in buf.iter_mut().zip(tail) {
            *slot = *byte;
        }
        // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
        c = c.wrapping_add(View::u32_le_at(&buf, 0).unwrap_or(0));
    }
    if rem.len() > 4 {
        let end = rem.len().min(8);
        let mut buf = [0u8; 4];
        for (slot, byte) in buf.iter_mut().zip(rem.get(4..end).unwrap_or_default()) {
            *slot = *byte;
        }
        // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
        b = b.wrapping_add(View::u32_le_at(&buf, 0).unwrap_or(0));
    }
    {
        let end = rem.len().min(4);
        let mut buf = [0u8; 4];
        for (slot, byte) in buf.iter_mut().zip(rem.get(..end).unwrap_or_default()) {
            *slot = *byte;
        }
        // wrapping-exception: HDF5 lookup3 checksum uses modular 2^32 arithmetic
        a = a.wrapping_add(View::u32_le_at(&buf, 0).unwrap_or(0));
    }
    final_mix(&mut a, &mut b, &mut c);
    c
}

// ---------------------------------------------------------------------------
// Clean-room HDF5 v2 writer
// ---------------------------------------------------------------------------

struct Hdf5Msg {
    kind: u8,
    data: Vec<u8>,
}

fn try_vec_with_capacity<T>(cap: usize, context: &str) -> Result<Vec<T>, Part26Hdf5Error> {
    let mut out = Vec::new();
    out.try_reserve_exact(cap)
        .map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: allocation failed for {cap} elements"),
        })?;
    Ok(out)
}

fn write_slice_at(
    dst: &mut [u8],
    range: std::ops::Range<usize>,
    src: &[u8],
) -> Result<(), Part26Hdf5Error> {
    let slot = dst
        .get_mut(range)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: "superblock write out of bounds".to_owned(),
        })?;
    if slot.len() != src.len() {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: "superblock write length mismatch".to_owned(),
        });
    }
    slot.copy_from_slice(src);
    Ok(())
}

fn encode_ohdr_v2(msgs: &[Hdf5Msg]) -> Result<Vec<u8>, Part26Hdf5Error> {
    let mut body = Vec::new();
    for msg in msgs {
        let size =
            u16::try_from(msg.data.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
                detail: format!("OHDR message type 0x{:02x} exceeds 65535 bytes", msg.kind),
            })?;
        body.push(msg.kind);
        body.extend_from_slice(&size.to_le_bytes());
        body.push(0); // message flags
        body.extend_from_slice(&msg.data);
    }
    let chunk_size =
        u32::try_from(body.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: "OHDR chunk exceeds u32".to_owned(),
        })?;
    let out_cap =
        body.len()
            .checked_add(14)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: "OHDR size overflow".to_owned(),
            })?;
    let mut out = try_vec_with_capacity(out_cap, "OHDR buffer")?;
    out.extend_from_slice(b"OHDR");
    out.push(2); // OHDR version 2
                 // Flags: bits 0..=1 = 2 (4-byte chunk#0 size field)
    out.push(2);
    out.extend_from_slice(&chunk_size.to_le_bytes());
    out.extend_from_slice(&body);
    let csum = jenkins_lookup3(&out);
    out.extend_from_slice(&csum.to_le_bytes());
    Ok(out)
}

fn msg_link_hard(name: &str, target_addr: u64) -> Result<Hdf5Msg, Part26Hdf5Error> {
    let name_bytes = name.as_bytes();
    let name_len =
        u16::try_from(name_bytes.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: "HDF5 link name too long".to_owned(),
        })?;
    let mut data = Vec::new();
    data.push(1); // Link message version 1
                  // Flags: bits 0..=1 = 1 (2-byte name length), bit 3 = 0 (hard link), bit 4 = 1 (charset present)
    data.push(0x11);
    data.push(1); // UTF-8 character set
    data.extend_from_slice(&name_len.to_le_bytes());
    data.extend_from_slice(name_bytes);
    data.extend_from_slice(&target_addr.to_le_bytes());
    Ok(Hdf5Msg {
        kind: MSG_LINK,
        data,
    })
}

fn msg_attr_string(name: &str, value: &str) -> Result<Hdf5Msg, Part26Hdf5Error> {
    let val_bytes = value.as_bytes();
    // Ensure non-zero fixed-length string datatype size (HDF5 requires size >= 1).
    let (dtype_size, padded_val): (u32, Vec<u8>) = if val_bytes.is_empty() {
        (1, vec![0])
    } else {
        let len =
            u32::try_from(val_bytes.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
                detail: "HDF5 string attribute too long".to_owned(),
            })?;
        (len, val_bytes.to_vec())
    };
    // String datatype class = 3, version = 1 -> 0x13; bitfield: pad=1 (null-pad), charset=1 (UTF-8) -> 0x11
    let mut dt = vec![0x13_u8, 0x11, 0x00, 0x00];
    dt.extend_from_slice(&dtype_size.to_le_bytes());

    // Scalar dataspace v2 (rank = 0, type = 0)
    let ds = [2_u8, 0, 0, 0];
    encode_attr_msg(name, &dt, &ds, &padded_val)
}

fn msg_attr_u64(name: &str, value: u64) -> Result<Hdf5Msg, Part26Hdf5Error> {
    // Fixed-point integer class=0, version=1 -> 0x10; unsigned LE 8-byte
    let dt = [0x10_u8, 0x00, 0x00, 0x00, 8, 0, 0, 0, 0, 0, 64, 0];
    let ds = [2_u8, 0, 0, 0];
    encode_attr_msg(name, &dt, &ds, &value.to_le_bytes())
}

fn msg_attr_u32(name: &str, value: u32) -> Result<Hdf5Msg, Part26Hdf5Error> {
    let dt = [0x10_u8, 0x00, 0x00, 0x00, 4, 0, 0, 0, 0, 0, 32, 0];
    let ds = [2_u8, 0, 0, 0];
    encode_attr_msg(name, &dt, &ds, &value.to_le_bytes())
}

fn encode_attr_msg(
    name: &str,
    datatype: &[u8],
    dataspace: &[u8],
    raw_value: &[u8],
) -> Result<Hdf5Msg, Part26Hdf5Error> {
    let mut name_bytes = name.as_bytes().to_vec();
    name_bytes.push(0); // NUL-terminated UTF-8 name
    let name_size =
        u16::try_from(name_bytes.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: "HDF5 attribute name too long".to_owned(),
        })?;
    let dt_size =
        u16::try_from(datatype.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: "HDF5 attribute datatype too long".to_owned(),
        })?;
    let ds_size =
        u16::try_from(dataspace.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: "HDF5 attribute dataspace too long".to_owned(),
        })?;
    let mut data = Vec::new();
    data.push(3); // Attribute message version 3
    data.push(0); // flags
    data.extend_from_slice(&name_size.to_le_bytes());
    data.extend_from_slice(&dt_size.to_le_bytes());
    data.extend_from_slice(&ds_size.to_le_bytes());
    data.push(1); // UTF-8 name charset
    data.extend_from_slice(&name_bytes);
    data.extend_from_slice(datatype);
    data.extend_from_slice(dataspace);
    data.extend_from_slice(raw_value);
    Ok(Hdf5Msg {
        kind: MSG_ATTRIBUTE,
        data,
    })
}

fn msg_dataset_opaque_u8_1d(len: u64, raw_data_addr: u64) -> Vec<Hdf5Msg> {
    // Datatype: fixed-point unsigned 1-byte LE integer (u8)
    let dt = vec![0x10_u8, 0x00, 0x00, 0x00, 1, 0, 0, 0, 0, 0, 8, 0];
    // Dataspace v2: rank=1, flags=0, type=1 (simple), dim[0]=len
    let [l0, l1, l2, l3, l4, l5, l6, l7] = len.to_le_bytes();
    let ds = vec![2, 1, 0, 1, l0, l1, l2, l3, l4, l5, l6, l7];
    // Fill value v3: flags = 0 (default)
    let fv = vec![3_u8, 0];
    // Data layout v3: class = 1 (contiguous), address, size
    let [a0, a1, a2, a3, a4, a5, a6, a7] = raw_data_addr.to_le_bytes();
    let dl = vec![
        3, 1, a0, a1, a2, a3, a4, a5, a6, a7, l0, l1, l2, l3, l4, l5, l6, l7,
    ];
    vec![
        Hdf5Msg {
            kind: MSG_DATATYPE,
            data: dt,
        },
        Hdf5Msg {
            kind: MSG_DATASPACE,
            data: ds,
        },
        Hdf5Msg {
            kind: MSG_FILL_VALUE,
            data: fv,
        },
        Hdf5Msg {
            kind: MSG_DATA_LAYOUT,
            data: dl,
        },
    ]
}

fn write_population_hdf5(
    population: &Population,
    profile: &Part26Hdf5Profile,
) -> Result<Vec<u8>, Part26Hdf5Error> {
    // Group records by canonical Part 26 table name (sorted alphabetically).
    let mut table_map: BTreeMap<String, Vec<&PopulationRecord>> = BTreeMap::new();
    for rec in &population.records {
        let table = Population::table_name(rec);
        table_map.entry(table).or_default().push(rec);
    }
    let table_names: Vec<String> = table_map.keys().cloned().collect();

    // Map each Entity-Instance-Identifier -> (dataset_index, instance_index) handle!
    let mut handle_map: BTreeMap<u64, (u32, u32)> = BTreeMap::new();
    for (ds_idx, name) in table_names.iter().enumerate() {
        let ds_u32 = u32::try_from(ds_idx).map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: "dataset index exceeds u32".to_owned(),
        })?;
        let rows = table_map
            .get(name)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("missing grouped table {name:?}"),
            })?;
        for (row_idx, rec) in rows.iter().enumerate() {
            let row_u32 =
                u32::try_from(row_idx).map_err(|_| Part26Hdf5Error::MalformedContainer {
                    detail: "instance index exceeds u32".to_owned(),
                })?;
            handle_map.insert(rec.id, (ds_u32, row_u32));
        }
    }

    // Encode each entity table's contiguous instance dataset payload.
    let mut dataset_payloads: Vec<(String, u64, Vec<u8>)> =
        try_vec_with_capacity(table_names.len(), "dataset payloads")?;
    for name in &table_names {
        let recs = table_map
            .get(name)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("missing grouped table {name:?}"),
            })?;
        let mut buf = Vec::new();
        for rec in recs {
            encode_entity_row(&mut buf, rec, &handle_map)?;
        }
        let count = u64::try_from(recs.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: "row count overflow".to_owned(),
        })?;
        dataset_payloads.push((name.clone(), count, buf));
    }

    // Build all HDF5 objects and lay them out sequentially after the 48-byte superblock.
    // Layout order:
    //   [Superblock v2 (48B)]
    //   [raw dataset bytes ...]
    //   [dataset OHDRs ...]
    //   [<entity>_objects group OHDRs ...]
    //   [population group OHDR]
    //   [<schema>_encoding group OHDR]
    //   [root group OHDR]
    let mut file = [0_u8; SUPERBLOCK_V2_SIZE].to_vec();

    // Write raw dataset payloads first so their addresses are known.
    let mut ds_addrs: Vec<u64> =
        try_vec_with_capacity(dataset_payloads.len(), "dataset addresses")?;
    for (_, _, payload) in &dataset_payloads {
        let addr = u64::try_from(file.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: "file offset overflow".to_owned(),
        })?;
        ds_addrs.push(addr);
        file.extend_from_slice(payload);
    }

    // Write dataset OHDRs and entity_objects group OHDRs.
    let mut pop_msgs = vec![
        msg_attr_string("iso_10303-26_data", &profile.schema_identifier)?,
        msg_attr_string("iso_10303_26_mapping_edition", &profile.mapping_edition)?,
        msg_attr_string("iso_10303_26_data_set_names", &table_names.join("\n"))?,
        msg_attr_string("header_name", &population.header.name)?,
        msg_attr_string(
            "header_description",
            &population.header.description.join("\n"),
        )?,
        msg_attr_string("header_timestamp", &population.header.timestamp)?,
        msg_attr_string("header_author", &population.header.author.join("\n"))?,
        msg_attr_string(
            "header_organization",
            &population.header.organization.join("\n"),
        )?,
        msg_attr_string(
            "header_preprocessor_version",
            &population.header.preprocessor_version,
        )?,
        msg_attr_string(
            "header_originating_system",
            &population.header.originating_system,
        )?,
        msg_attr_string("header_authorization", &population.header.authorization)?,
        msg_attr_string(
            "header_implementation_level",
            &population.header.implementation_level,
        )?,
    ];

    for (ds_idx, ((name, count, payload), &raw_addr)) in
        dataset_payloads.iter().zip(ds_addrs.iter()).enumerate()
    {
        let payload_len =
            u64::try_from(payload.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
                detail: "payload length overflow".to_owned(),
            })?;
        let ds_idx_u32 =
            u32::try_from(ds_idx).map_err(|_| Part26Hdf5Error::MalformedContainer {
                detail: "dataset index exceeds u32".to_owned(),
            })?;
        let mut ds_msgs = msg_dataset_opaque_u8_1d(payload_len, raw_addr);
        ds_msgs.push(msg_attr_string("entity_name", name)?);
        ds_msgs.push(msg_attr_u64("instance_count", *count)?);
        ds_msgs.push(msg_attr_u32("dataset_index", ds_idx_u32)?);
        ds_msgs.push(msg_attr_u32("format_version", 1)?);
        let ds_ohdr = encode_ohdr_v2(&ds_msgs)?;
        let ds_ohdr_addr =
            u64::try_from(file.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
                detail: "file offset overflow".to_owned(),
            })?;
        file.extend_from_slice(&ds_ohdr);

        let obj_group_msgs = vec![msg_link_hard(&format!("{name}_instances"), ds_ohdr_addr)?];
        let obj_group_ohdr = encode_ohdr_v2(&obj_group_msgs)?;
        let obj_group_addr =
            u64::try_from(file.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
                detail: "file offset overflow".to_owned(),
            })?;
        file.extend_from_slice(&obj_group_ohdr);

        pop_msgs.push(msg_link_hard(&format!("{name}_objects"), obj_group_addr)?);
    }

    let pop_ohdr = encode_ohdr_v2(&pop_msgs)?;
    let pop_addr = u64::try_from(file.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
        detail: "file offset overflow".to_owned(),
    })?;
    file.extend_from_slice(&pop_ohdr);

    let schema_msgs = vec![
        msg_attr_string("iso_10303_26_schema", &profile.schema_identifier)?,
        msg_attr_string("iso_10303_26_mapping_edition", &profile.mapping_edition)?,
    ];
    let schema_ohdr = encode_ohdr_v2(&schema_msgs)?;
    let schema_addr =
        u64::try_from(file.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
            detail: "file offset overflow".to_owned(),
        })?;
    file.extend_from_slice(&schema_ohdr);

    let root_msgs = vec![
        msg_link_hard(&profile.schema_group_name(), schema_addr)?,
        msg_link_hard("population", pop_addr)?,
    ];
    let root_ohdr = encode_ohdr_v2(&root_msgs)?;
    let root_addr = u64::try_from(file.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
        detail: "file offset overflow".to_owned(),
    })?;
    file.extend_from_slice(&root_ohdr);

    // Patch Superblock v2 at offset 0.
    let eof_addr = u64::try_from(file.len()).map_err(|_| Part26Hdf5Error::MalformedContainer {
        detail: "file length overflow".to_owned(),
    })?;
    write_slice_at(&mut file, 0..8, HDF5_SIGNATURE)?;
    write_slice_at(&mut file, 8..12, &[2, 8, 8, 0])?;
    write_slice_at(&mut file, 12..20, &0_u64.to_le_bytes())?; // base address
    write_slice_at(&mut file, 20..28, &UNDEF_ADDR.to_le_bytes())?; // superblock extension addr
    write_slice_at(&mut file, 28..36, &eof_addr.to_le_bytes())?;
    write_slice_at(&mut file, 36..44, &root_addr.to_le_bytes())?;
    let sb_prefix = file
        .get(0..44)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: "superblock prefix truncated".to_owned(),
        })?;
    let sb_csum = jenkins_lookup3(sb_prefix);
    write_slice_at(&mut file, 44..48, &sb_csum.to_le_bytes())?;

    Ok(file)
}

fn encode_entity_row(
    out: &mut Vec<u8>,
    rec: &PopulationRecord,
    handle_map: &BTreeMap<u64, (u32, u32)>,
) -> Result<(), Part26Hdf5Error> {
    out.extend_from_slice(&rec.id.to_le_bytes());
    let partial_count =
        u32::try_from(rec.partials.len()).map_err(|_| Part26Hdf5Error::InvalidValue {
            entity_id: rec.id,
            detail: "partial count exceeds u32".to_owned(),
        })?;
    out.extend_from_slice(&partial_count.to_le_bytes());

    for partial in &rec.partials {
        write_len_bytes(out, partial.name.as_bytes(), rec.id)?;
        let arg_count =
            u32::try_from(partial.args.len()).map_err(|_| Part26Hdf5Error::InvalidValue {
                entity_id: rec.id,
                detail: "arg count exceeds u32".to_owned(),
            })?;
        out.extend_from_slice(&arg_count.to_le_bytes());

        // set_unset_bitmap: bit i is 1 iff arg i is present (not Omitted).
        let bitmap_len = partial.args.len().checked_add(7).map_or(0, |n| n / 8);
        let mut bitmap: Vec<u8> = try_vec_with_capacity(bitmap_len, "set_unset_bitmap")?;
        bitmap.extend((0..bitmap_len).map(|_| 0_u8));
        for (idx, arg) in partial.args.iter().enumerate() {
            if !matches!(arg, PopulationValue::Omitted) {
                let byte_idx = idx / 8;
                let bit_shift = u32::try_from(idx % 8).unwrap_or(0);
                if let (Some(slot), Some(mask)) =
                    (bitmap.get_mut(byte_idx), 1_u8.checked_shl(bit_shift))
                {
                    *slot |= mask;
                }
            }
        }
        out.extend_from_slice(&bitmap);

        for arg in &partial.args {
            encode_value(out, arg, rec.id, handle_map)?;
        }
    }
    Ok(())
}

fn encode_value(
    out: &mut Vec<u8>,
    value: &PopulationValue,
    from_id: u64,
    handle_map: &BTreeMap<u64, (u32, u32)>,
) -> Result<(), Part26Hdf5Error> {
    match value {
        PopulationValue::Omitted => out.push(TAG_OMITTED),
        PopulationValue::Derived => out.push(TAG_DERIVED),
        PopulationValue::Integer(v) => {
            out.push(TAG_INTEGER);
            out.extend_from_slice(&v.to_le_bytes());
        }
        PopulationValue::Real(v) => {
            if !v.is_finite() {
                return Err(Part26Hdf5Error::InvalidValue {
                    entity_id: from_id,
                    detail: "non-finite real value".to_owned(),
                });
            }
            out.push(TAG_REAL);
            out.extend_from_slice(&v.to_le_bytes());
        }
        PopulationValue::String(s) => {
            out.push(TAG_STRING);
            write_len_bytes(out, s.as_bytes(), from_id)?;
        }
        PopulationValue::Enumeration(e) => {
            out.push(TAG_ENUMERATION);
            write_len_bytes(out, e.trim_matches('.').as_bytes(), from_id)?;
        }
        PopulationValue::Binary(bytes) => {
            out.push(TAG_BINARY);
            write_len_bytes(out, bytes, from_id)?;
        }
        PopulationValue::Reference(target_id) => {
            let &(ds_idx, row_idx) =
                handle_map
                    .get(target_id)
                    .ok_or_else(|| Part26Hdf5Error::InvalidValue {
                        entity_id: from_id,
                        detail: format!("missing handle for target entity #{target_id}"),
                    })?;
            out.push(TAG_INSTANCE_REF_HANDLE);
            out.extend_from_slice(&ds_idx.to_le_bytes());
            out.extend_from_slice(&row_idx.to_le_bytes());
        }
        PopulationValue::List(items) => {
            out.push(TAG_LIST);
            let count = u32::try_from(items.len()).map_err(|_| Part26Hdf5Error::InvalidValue {
                entity_id: from_id,
                detail: "list length exceeds u32".to_owned(),
            })?;
            out.extend_from_slice(&count.to_le_bytes());
            for item in items {
                encode_value(out, item, from_id, handle_map)?;
            }
        }
        PopulationValue::Typed(name, inner) => {
            out.push(TAG_TYPED);
            write_len_bytes(out, name.as_bytes(), from_id)?;
            encode_value(out, inner, from_id, handle_map)?;
        }
        PopulationValue::ExternalReference(id) => {
            out.push(TAG_EXTERNAL_REF);
            out.extend_from_slice(&id.to_le_bytes());
        }
        PopulationValue::ConstantEntity(name) => {
            out.push(TAG_CONST_ENTITY);
            write_len_bytes(out, name.as_bytes(), from_id)?;
        }
        PopulationValue::ExpressValueConstant(name) => {
            out.push(TAG_CONST_VALUE);
            write_len_bytes(out, name.as_bytes(), from_id)?;
        }
        PopulationValue::Resource(uri) => {
            out.push(TAG_RESOURCE);
            write_len_bytes(out, uri.as_bytes(), from_id)?;
        }
        PopulationValue::RawStringBytes(bytes) => {
            out.push(TAG_RAW_STRING_BYTES);
            write_len_bytes(out, bytes, from_id)?;
        }
    }
    Ok(())
}

fn write_len_bytes(out: &mut Vec<u8>, bytes: &[u8], entity_id: u64) -> Result<(), Part26Hdf5Error> {
    let len = u32::try_from(bytes.len()).map_err(|_| Part26Hdf5Error::InvalidValue {
        entity_id,
        detail: "byte sequence length exceeds u32".to_owned(),
    })?;
    out.extend_from_slice(&len.to_le_bytes());
    out.extend_from_slice(bytes);
    Ok(())
}

// ---------------------------------------------------------------------------
// Clean-room HDF5 v2 reader & strict Part 26 validator
// ---------------------------------------------------------------------------

struct ParsedOhdr {
    links: BTreeMap<String, u64>,
    attrs: BTreeMap<String, AttrValue>,
    contiguous_layout: Option<(u64, u64)>,
}

enum AttrValue {
    String(String),
}

impl AttrValue {
    fn as_str(&self) -> &str {
        let Self::String(s) = self;
        s.as_str()
    }
}

fn read_ohdr_v2(bytes: &[u8], addr: u64, context: &str) -> Result<ParsedOhdr, Part26Hdf5Error> {
    let start = usize::try_from(addr).map_err(|_| Part26Hdf5Error::MalformedContainer {
        detail: format!("{context}: address overflow"),
    })?;
    let header_end = start
        .checked_add(10)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: OHDR header overflow"),
        })?;
    if header_end > bytes.len() {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated OHDR header"),
        });
    }
    let version_off = start
        .checked_add(4)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: OHDR version offset overflow"),
        })?;
    if bytes.get(start..version_off) != Some(b"OHDR") {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: missing OHDR signature"),
        });
    }
    let flags_off = start
        .checked_add(5)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: OHDR flags offset overflow"),
        })?;
    let mut cursor = start
        .checked_add(6)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: OHDR chunk offset overflow"),
        })?;
    let version = *bytes
        .get(version_off)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated OHDR version"),
        })?;
    if version != 2 {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: unsupported OHDR version {version}"),
        });
    }
    let flags = *bytes
        .get(flags_off)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated OHDR flags"),
        })?;
    let chunk_size_width = flags & 0x03;
    let chunk_size = match chunk_size_width {
        0 => {
            let v = *bytes
                .get(cursor)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: truncated chunk size"),
                })?;
            cursor = cursor
                .checked_add(1)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: cursor overflow"),
                })?;
            usize::from(v)
        }
        1 => {
            let val = View::u16_le_at(bytes, cursor).ok_or_else(|| {
                Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: truncated chunk size"),
                }
            })?;
            cursor = cursor
                .checked_add(2)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: chunk size overflow"),
                })?;
            usize::from(val)
        }
        2 => {
            let val = View::u32_le_at(bytes, cursor).ok_or_else(|| {
                Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: truncated chunk size"),
                }
            })?;
            cursor = cursor
                .checked_add(4)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: chunk size overflow"),
                })?;
            usize::try_from(val).map_err(|_| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: chunk size exceeds usize"),
            })?
        }
        _ => {
            return Err(Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: unsupported chunk size width {chunk_size_width}"),
            });
        }
    };

    let body_end =
        cursor
            .checked_add(chunk_size)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: chunk body overflow"),
            })?;
    let csum_end = body_end
        .checked_add(4)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: checksum overflow"),
        })?;
    if csum_end > bytes.len() {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated OHDR body or checksum"),
        });
    }
    let expected_csum =
        View::u32_le_at(bytes, body_end).ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated OHDR checksum"),
        })?;
    let csum_slice =
        bytes
            .get(start..body_end)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: truncated OHDR body"),
            })?;
    let actual_csum = jenkins_lookup3(csum_slice);
    if actual_csum != expected_csum {
        return Err(Part26Hdf5Error::InvalidChecksum {
            context: context.to_owned(),
        });
    }

    let mut links = BTreeMap::new();
    let mut attrs = BTreeMap::new();
    let mut contiguous_layout = None;

    while cursor < body_end {
        let msg_hdr_end =
            cursor
                .checked_add(4)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: message header overflow"),
                })?;
        if msg_hdr_end > body_end {
            return Err(Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: truncated message header"),
            });
        }
        let kind = *bytes
            .get(cursor)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: truncated message kind"),
            })?;
        let size_off =
            cursor
                .checked_add(1)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: message size offset overflow"),
                })?;
        let size = usize::from(View::u16_le_at(bytes, size_off).ok_or_else(|| {
            Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: truncated message size"),
            }
        })?);
        let data_end =
            msg_hdr_end
                .checked_add(size)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: message body overflow"),
                })?;
        if data_end > body_end {
            return Err(Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: truncated message body"),
            });
        }
        let msg_data = bytes.get(msg_hdr_end..data_end).ok_or_else(|| {
            Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: truncated message body"),
            }
        })?;
        match kind {
            MSG_LINK => {
                let (name, target) = parse_link_msg(msg_data, context)?;
                links.insert(name, target);
            }
            MSG_ATTRIBUTE => {
                if let Some((name, val)) = parse_attr_msg(msg_data, context)? {
                    attrs.insert(name, val);
                }
            }
            MSG_DATA_LAYOUT
                if msg_data.len() >= 18
                    && msg_data.first() == Some(&3)
                    && msg_data.get(1) == Some(&1) =>
            {
                let data_addr = read_u64_le(msg_data, 2, context)?;
                let data_len = read_u64_le(msg_data, 10, context)?;
                contiguous_layout = Some((data_addr, data_len));
            }
            _ => {}
        }
        cursor = data_end;
    }

    Ok(ParsedOhdr {
        links,
        attrs,
        contiguous_layout,
    })
}

fn parse_link_msg(data: &[u8], context: &str) -> Result<(String, u64), Part26Hdf5Error> {
    let (Some(&1), Some(&flags)) = (data.first(), data.get(1)) else {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: invalid link message"),
        });
    };
    if data.len() < 3 {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: invalid link message"),
        });
    }
    if (flags & 0x08) != 0 {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: only hard links are supported"),
        });
    }
    let mut cursor = 2_usize;
    if (flags & 0x10) != 0 {
        cursor = cursor
            .checked_add(1)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: link cursor overflow"),
            })?; // charset byte
    }
    let len_width = flags & 0x03;
    let name_len = match len_width {
        0 => {
            let v = *data
                .get(cursor)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: truncated link name length"),
                })?;
            cursor = cursor
                .checked_add(1)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: link cursor overflow"),
                })?;
            usize::from(v)
        }
        1 => {
            let val = View::u16_le_at(data, cursor).ok_or_else(|| {
                Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: truncated link name length"),
                }
            })?;
            cursor = cursor
                .checked_add(2)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: link cursor overflow"),
                })?;
            usize::from(val)
        }
        _ => {
            return Err(Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: unsupported link name length width {len_width}"),
            });
        }
    };
    let name_end =
        cursor
            .checked_add(name_len)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: link name overflow"),
            })?;
    let name_bytes =
        data.get(cursor..name_end)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: truncated link name"),
            })?;
    let name = std::str::from_utf8(name_bytes)
        .map_err(|e| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: invalid UTF-8 link name: {e}"),
        })?
        .to_owned();
    let target = read_u64_le(data, name_end, context)?;
    Ok((name, target))
}

fn parse_attr_msg(
    data: &[u8],
    context: &str,
) -> Result<Option<(String, AttrValue)>, Part26Hdf5Error> {
    if data.len() < 9 || data.first() != Some(&3) {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: invalid attribute message"),
        });
    }
    let name_size = usize::from(View::u16_le_at(data, 2).ok_or_else(|| {
        Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated attr name size"),
        }
    })?);
    let dt_size = usize::from(View::u16_le_at(data, 4).ok_or_else(|| {
        Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated attr datatype size"),
        }
    })?);
    let ds_size = usize::from(View::u16_le_at(data, 6).ok_or_else(|| {
        Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated attr dataspace size"),
        }
    })?);
    let name_start = 9_usize;
    let name_end =
        name_start
            .checked_add(name_size)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: attr name overflow"),
            })?;
    let dt_end =
        name_end
            .checked_add(dt_size)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: attr datatype overflow"),
            })?;
    let ds_end =
        dt_end
            .checked_add(ds_size)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: attr dataspace overflow"),
            })?;
    if ds_end > data.len() {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated attribute message"),
        });
    }
    let raw_name =
        data.get(name_start..name_end)
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: format!("{context}: truncated attribute name"),
            })?;
    let name_trimmed = raw_name.strip_suffix(&[0]).unwrap_or(raw_name);
    let name = std::str::from_utf8(name_trimmed)
        .map_err(|e| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: invalid UTF-8 attr name: {e}"),
        })?
        .to_owned();
    let dt = data
        .get(name_end..dt_end)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated attribute datatype"),
        })?;
    let raw_val = data
        .get(ds_end..)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated attribute value"),
        })?;
    if dt.len() < 8 {
        return Ok(None);
    }
    let class = dt.first().copied().unwrap_or(0) & 0x0F;
    let size = usize::try_from(View::u32_le_at(dt, 4).ok_or_else(|| {
        Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated attr datatype size"),
        }
    })?)
    .map_err(|_| Part26Hdf5Error::MalformedContainer {
        detail: format!("{context}: attr datatype size overflow"),
    })?;
    let sbytes_opt = raw_val.get(..size);
    if sbytes_opt.is_none() {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("{context}: truncated attribute value"),
        });
    }
    let val = match class {
        3 => {
            let sbytes = sbytes_opt.unwrap_or_default();
            let trimmed = sbytes.strip_suffix(&[0]).unwrap_or(sbytes);
            let s = std::str::from_utf8(trimmed)
                .map_err(|e| Part26Hdf5Error::MalformedContainer {
                    detail: format!("{context}: invalid UTF-8 string attr: {e}"),
                })?
                .to_owned();
            AttrValue::String(s)
        }
        _ => return Ok(None),
    };
    Ok(Some((name, val)))
}

fn read_u64_le(bytes: &[u8], at: usize, context: &str) -> Result<u64, Part26Hdf5Error> {
    View::u64_le_at(bytes, at).ok_or_else(|| Part26Hdf5Error::MalformedContainer {
        detail: format!("{context}: truncated u64"),
    })
}

fn read_population_hdf5(
    bytes: &[u8],
    profile: &Part26Hdf5Profile,
    limits: &Part26Hdf5Limits,
) -> Result<Population, Part26Hdf5Error> {
    if bytes.len() < SUPERBLOCK_V2_SIZE || !bytes.starts_with(HDF5_SIGNATURE) {
        return Err(Part26Hdf5Error::InvalidSignature);
    }
    let version = bytes.get(8).copied().unwrap_or(0);
    if version != 2 {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!("unsupported HDF5 superblock version {version}"),
        });
    }
    if bytes.get(9) != Some(&8) || bytes.get(10) != Some(&8) {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: "only 8-byte HDF5 offsets and lengths are supported".to_owned(),
        });
    }
    let expected_sb_csum =
        View::u32_le_at(bytes, 44).ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: "truncated superblock checksum".to_owned(),
        })?;
    let sb_prefix = bytes
        .get(0..44)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: "truncated superblock".to_owned(),
        })?;
    let actual_sb_csum = jenkins_lookup3(sb_prefix);
    if actual_sb_csum != expected_sb_csum {
        return Err(Part26Hdf5Error::InvalidChecksum {
            context: "superblock".to_owned(),
        });
    }
    let eof_addr = read_u64_le(bytes, 28, "superblock")?;
    if usize::try_from(eof_addr).ok() != Some(bytes.len()) {
        return Err(Part26Hdf5Error::MalformedContainer {
            detail: format!(
                "superblock EOF address {eof_addr} does not match file length {}",
                bytes.len()
            ),
        });
    }
    let root_addr = read_u64_le(bytes, 36, "superblock")?;
    let root = read_ohdr_v2(bytes, root_addr, "root group")?;

    // Validate schema group binding.
    let schema_group_name = profile.schema_group_name();
    let &schema_addr =
        root.links
            .get(&schema_group_name)
            .ok_or_else(|| Part26Hdf5Error::SchemaMismatch {
                expected: profile.schema_identifier.clone(),
                actual: root
                    .links
                    .keys()
                    .find(|k| k.ends_with("_encoding"))
                    .cloned(),
            })?;
    let schema_group = read_ohdr_v2(bytes, schema_addr, "schema group")?;
    let schema_attr = schema_group
        .attrs
        .get("iso_10303_26_schema")
        .map(AttrValue::as_str);
    if schema_attr != Some(profile.schema_identifier.as_str()) {
        return Err(Part26Hdf5Error::SchemaMismatch {
            expected: profile.schema_identifier.clone(),
            actual: schema_attr.map(str::to_owned),
        });
    }
    let schema_edition = schema_group
        .attrs
        .get("iso_10303_26_mapping_edition")
        .map(AttrValue::as_str);
    if schema_edition != Some(profile.mapping_edition.as_str()) {
        return Err(Part26Hdf5Error::MappingEditionMismatch {
            expected: profile.mapping_edition.clone(),
            actual: schema_edition.map(str::to_owned),
        });
    }

    // Validate population group binding.
    let &pop_addr =
        root.links
            .get("population")
            .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                detail: "missing population group".to_owned(),
            })?;
    let pop_group = read_ohdr_v2(bytes, pop_addr, "population group")?;
    let pop_schema = pop_group
        .attrs
        .get("iso_10303-26_data")
        .map(AttrValue::as_str);
    if pop_schema != Some(profile.schema_identifier.as_str()) {
        return Err(Part26Hdf5Error::SchemaMismatch {
            expected: profile.schema_identifier.clone(),
            actual: pop_schema.map(str::to_owned),
        });
    }
    let pop_edition = pop_group
        .attrs
        .get("iso_10303_26_mapping_edition")
        .map(AttrValue::as_str);
    if pop_edition != Some(profile.mapping_edition.as_str()) {
        return Err(Part26Hdf5Error::MappingEditionMismatch {
            expected: profile.mapping_edition.clone(),
            actual: pop_edition.map(str::to_owned),
        });
    }

    let names_raw = pop_group
        .attrs
        .get("iso_10303_26_data_set_names")
        .map(AttrValue::as_str)
        .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
            detail: "missing iso_10303_26_data_set_names attribute".to_owned(),
        })?;
    let dataset_names: Vec<&str> = if names_raw.is_empty() {
        Vec::new()
    } else {
        names_raw.split('\n').collect()
    };
    if dataset_names.len() > limits.max_datasets {
        return Err(Part26Hdf5Error::DatasetLimitExceeded {
            actual: dataset_names.len(),
            limit: limits.max_datasets,
        });
    }

    let mut header = PopulationHeader::for_schema(profile.schema_identifier.clone());
    if let Some(s) = pop_group.attrs.get("header_name").map(AttrValue::as_str) {
        s.clone_into(&mut header.name);
    }
    if let Some(s) = pop_group
        .attrs
        .get("header_description")
        .map(AttrValue::as_str)
    {
        header.description = s.split('\n').map(str::to_owned).collect();
    }
    if let Some(s) = pop_group
        .attrs
        .get("header_timestamp")
        .map(AttrValue::as_str)
    {
        s.clone_into(&mut header.timestamp);
    }
    if let Some(s) = pop_group.attrs.get("header_author").map(AttrValue::as_str) {
        header.author = s.split('\n').map(str::to_owned).collect();
    }
    if let Some(s) = pop_group
        .attrs
        .get("header_organization")
        .map(AttrValue::as_str)
    {
        header.organization = s.split('\n').map(str::to_owned).collect();
    }
    if let Some(s) = pop_group
        .attrs
        .get("header_preprocessor_version")
        .map(AttrValue::as_str)
    {
        s.clone_into(&mut header.preprocessor_version);
    }
    if let Some(s) = pop_group
        .attrs
        .get("header_originating_system")
        .map(AttrValue::as_str)
    {
        s.clone_into(&mut header.originating_system);
    }
    if let Some(s) = pop_group
        .attrs
        .get("header_authorization")
        .map(AttrValue::as_str)
    {
        s.clone_into(&mut header.authorization);
    }
    if let Some(s) = pop_group
        .attrs
        .get("header_implementation_level")
        .map(AttrValue::as_str)
    {
        s.clone_into(&mut header.implementation_level);
    }

    // Pass 1: decode every dataset row preserving raw (dataset_index, instance_index) handles.
    let mut table_rows: Vec<Vec<(u64, Vec<RawPartial>)>> =
        try_vec_with_capacity(dataset_names.len(), "dataset table rows")?;
    let mut seen_ids: BTreeSet<u64> = BTreeSet::new();
    let mut total_instances = 0_usize;

    for ds_name in &dataset_names {
        let obj_group_name = format!("{ds_name}_objects");
        let &obj_addr = pop_group.links.get(&obj_group_name).ok_or_else(|| {
            Part26Hdf5Error::MalformedContainer {
                detail: format!("missing object group {obj_group_name:?}"),
            }
        })?;
        let obj_group = read_ohdr_v2(bytes, obj_addr, &obj_group_name)?;
        let inst_ds_name = format!("{ds_name}_instances");
        let &ds_addr = obj_group.links.get(&inst_ds_name).ok_or_else(|| {
            Part26Hdf5Error::MalformedContainer {
                detail: format!("missing instance dataset {inst_ds_name:?}"),
            }
        })?;
        let ds_ohdr = read_ohdr_v2(bytes, ds_addr, &inst_ds_name)?;
        let (data_addr, data_len) =
            ds_ohdr
                .contiguous_layout
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("dataset {inst_ds_name:?} lacks contiguous layout"),
                })?;
        let data_start =
            usize::try_from(data_addr).map_err(|_| Part26Hdf5Error::MalformedContainer {
                detail: "dataset address overflow".to_owned(),
            })?;
        let data_size =
            usize::try_from(data_len).map_err(|_| Part26Hdf5Error::MalformedContainer {
                detail: "dataset size overflow".to_owned(),
            })?;
        let data_end = data_start.checked_add(data_size).ok_or_else(|| {
            Part26Hdf5Error::MalformedContainer {
                detail: "dataset extent overflow".to_owned(),
            }
        })?;
        if data_end > bytes.len() {
            return Err(Part26Hdf5Error::MalformedContainer {
                detail: format!("dataset {inst_ds_name:?} truncated"),
            });
        }
        let payload =
            bytes
                .get(data_start..data_end)
                .ok_or_else(|| Part26Hdf5Error::MalformedContainer {
                    detail: format!("dataset {inst_ds_name:?} truncated"),
                })?;
        let mut cur = ByteCursor {
            bytes: payload,
            pos: 0,
        };
        let mut rows = Vec::new();
        while cur.pos < payload.len() {
            if total_instances >= limits.max_instances {
                return Err(Part26Hdf5Error::InstanceLimitExceeded {
                    actual: total_instances
                        .checked_add(1)
                        .unwrap_or(limits.max_instances),
                    limit: limits.max_instances,
                });
            }
            let row = decode_raw_row(&mut cur, limits)?;
            if !seen_ids.insert(row.0) {
                return Err(Part26Hdf5Error::DuplicateEntityId { id: row.0 });
            }
            rows.push(row);
            total_instances =
                total_instances
                    .checked_add(1)
                    .ok_or(Part26Hdf5Error::InstanceLimitExceeded {
                        actual: usize::MAX,
                        limit: limits.max_instances,
                    })?;
        }
        table_rows.push(rows);
    }

    // Pass 2: resolve every _HDF_INSTANCE_REFERENCE_HANDLE_ strictly against table_rows!
    let mut records = try_vec_with_capacity(total_instances, "decoded records")?;
    for rows in &table_rows {
        for (entity_id, raw_partials) in rows {
            let mut partials = try_vec_with_capacity(raw_partials.len(), "entity partials")?;
            for rp in raw_partials {
                let mut args = try_vec_with_capacity(rp.args.len(), "partial args")?;
                for arg in &rp.args {
                    args.push(resolve_raw_value(arg, *entity_id, &table_rows)?);
                }
                partials.push(PopulationPartial {
                    name: rp.name.clone(),
                    args,
                });
            }
            records.push(PopulationRecord {
                id: *entity_id,
                partials,
            });
        }
    }
    records.sort_unstable_by_key(|r| r.id);

    if let Err((entity_id, depth)) = validate_reference_depth(&records, limits.max_ref_depth) {
        return Err(Part26Hdf5Error::ReferenceDepthExceeded {
            entity_id,
            actual: depth,
            limit: limits.max_ref_depth,
        });
    }

    Ok(Population { header, records })
}

struct RawPartial {
    name: String,
    args: Vec<RawValue>,
}

enum RawValue {
    Omitted,
    Derived,
    Integer(i64),
    Real(f64),
    String(String),
    Enumeration(String),
    Binary(Vec<u8>),
    Handle(u32, u32),
    List(Vec<RawValue>),
    Typed(String, Box<RawValue>),
    ExternalRef(u64),
    ConstEntity(String),
    ConstValue(String),
    Resource(String),
    RawStringBytes(Vec<u8>),
}

struct ByteCursor<'a> {
    bytes: &'a [u8],
    pos: usize,
}

impl<'a> ByteCursor<'a> {
    fn read_u8(&mut self, entity_id: u64) -> Result<u8, Part26Hdf5Error> {
        let v = *self
            .bytes
            .get(self.pos)
            .ok_or_else(|| Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: "unexpected EOF reading u8".to_owned(),
            })?;
        self.pos = self
            .pos
            .checked_add(1)
            .ok_or_else(|| Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: "cursor overflow".to_owned(),
            })?;
        Ok(v)
    }

    fn read_u32(&mut self, entity_id: u64) -> Result<u32, Part26Hdf5Error> {
        let s = self.read_slice(4, entity_id)?;
        View::u32_le_at(s, 0).ok_or_else(|| Part26Hdf5Error::InvalidValue {
            entity_id,
            detail: "truncated u32".to_owned(),
        })
    }

    fn read_u64(&mut self, entity_id: u64) -> Result<u64, Part26Hdf5Error> {
        let s = self.read_slice(8, entity_id)?;
        View::u64_le_at(s, 0).ok_or_else(|| Part26Hdf5Error::InvalidValue {
            entity_id,
            detail: "truncated u64".to_owned(),
        })
    }

    fn read_i64(&mut self, entity_id: u64) -> Result<i64, Part26Hdf5Error> {
        let s = self.read_slice(8, entity_id)?;
        View::i64_le_at(s, 0).ok_or_else(|| Part26Hdf5Error::InvalidValue {
            entity_id,
            detail: "truncated i64".to_owned(),
        })
    }

    fn read_f64(&mut self, entity_id: u64) -> Result<f64, Part26Hdf5Error> {
        let s = self.read_slice(8, entity_id)?;
        let v = View::f64_le_at(s, 0).ok_or_else(|| Part26Hdf5Error::InvalidValue {
            entity_id,
            detail: "truncated f64".to_owned(),
        })?;
        if !v.is_finite() {
            return Err(Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: "non-finite f64".to_owned(),
            });
        }
        Ok(v)
    }

    fn read_slice(&mut self, len: usize, entity_id: u64) -> Result<&'a [u8], Part26Hdf5Error> {
        take_at_checked(self.bytes, &mut self.pos, len).map_err(|error| {
            Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: match error {
                    RangeError::Truncated => "unexpected EOF reading slice",
                    RangeError::Overflow | RangeError::AddressSpace => "cursor overflow",
                }
                .to_owned(),
            }
        })
    }

    fn read_len_bytes(&mut self, entity_id: u64) -> Result<Vec<u8>, Part26Hdf5Error> {
        let len = usize::try_from(self.read_u32(entity_id)?).map_err(|_| {
            Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: "length exceeds usize".to_owned(),
            }
        })?;
        Ok(self.read_slice(len, entity_id)?.to_vec())
    }

    fn read_len_string(&mut self, entity_id: u64) -> Result<String, Part26Hdf5Error> {
        let bytes = self.read_len_bytes(entity_id)?;
        String::from_utf8(bytes).map_err(|e| Part26Hdf5Error::InvalidValue {
            entity_id,
            detail: format!("invalid UTF-8 string: {e}"),
        })
    }
}

fn decode_raw_row(
    cur: &mut ByteCursor<'_>,
    limits: &Part26Hdf5Limits,
) -> Result<(u64, Vec<RawPartial>), Part26Hdf5Error> {
    let entity_id = cur.read_u64(0)?;
    let partial_count_u32 = cur.read_u32(entity_id)?;
    let partial_count =
        usize::try_from(partial_count_u32).map_err(|_| Part26Hdf5Error::InvalidValue {
            entity_id,
            detail: "partial count exceeds usize".to_owned(),
        })?;
    if partial_count > limits.max_aggregate_len {
        return Err(Part26Hdf5Error::AggregateLimitExceeded {
            entity_id,
            actual: partial_count,
            limit: limits.max_aggregate_len,
        });
    }
    let remaining_for_partials =
        cur.bytes
            .len()
            .checked_sub(cur.pos)
            .ok_or_else(|| Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: "cursor past end of dataset".to_owned(),
            })?;
    let bounded_partials = bounded_len(u64::from(partial_count_u32), 8, remaining_for_partials)
        .ok_or_else(|| Part26Hdf5Error::InvalidValue {
            entity_id,
            detail: "partial count exceeds remaining dataset bytes".to_owned(),
        })?;
    let mut partials = try_vec_with_capacity(bounded_partials, "raw partials")?;
    for _ in 0..partial_count {
        let name = cur.read_len_string(entity_id)?;
        let arg_count_u32 = cur.read_u32(entity_id)?;
        let arg_count =
            usize::try_from(arg_count_u32).map_err(|_| Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: "arg count exceeds usize".to_owned(),
            })?;
        if arg_count > limits.max_aggregate_len {
            return Err(Part26Hdf5Error::AggregateLimitExceeded {
                entity_id,
                actual: arg_count,
                limit: limits.max_aggregate_len,
            });
        }
        let bitmap_len = arg_count.checked_add(7).map_or(0, |n| n / 8);
        let bitmap = cur.read_slice(bitmap_len, entity_id)?;
        let remaining_for_args =
            cur.bytes
                .len()
                .checked_sub(cur.pos)
                .ok_or_else(|| Part26Hdf5Error::InvalidValue {
                    entity_id,
                    detail: "cursor past end of dataset".to_owned(),
                })?;
        let bounded_args = bounded_len(u64::from(arg_count_u32), 1, remaining_for_args)
            .ok_or_else(|| Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: "arg count exceeds remaining dataset bytes".to_owned(),
            })?;
        let mut args = try_vec_with_capacity(bounded_args, "raw args")?;
        for arg_idx in 0..arg_count {
            let val = decode_raw_value(cur, entity_id, limits)?;
            let bit_shift = u32::try_from(arg_idx % 8).unwrap_or(0);
            let mask = 1_u8.checked_shl(bit_shift).unwrap_or(0);
            let bit_set = bitmap.get(arg_idx / 8).is_some_and(|b| (b & mask) != 0);
            let is_omitted = matches!(val, RawValue::Omitted);
            if bit_set == is_omitted {
                return Err(Part26Hdf5Error::InvalidOptionalBitmap {
                    entity_id,
                    arg_index: arg_idx,
                    detail: format!("bitmap bit is {bit_set} while value omitted={is_omitted}"),
                });
            }
            args.push(val);
        }
        partials.push(RawPartial { name, args });
    }
    Ok((entity_id, partials))
}

fn decode_raw_value(
    cur: &mut ByteCursor<'_>,
    entity_id: u64,
    limits: &Part26Hdf5Limits,
) -> Result<RawValue, Part26Hdf5Error> {
    let tag = cur.read_u8(entity_id)?;
    Ok(match tag {
        TAG_OMITTED => RawValue::Omitted,
        TAG_DERIVED => RawValue::Derived,
        TAG_INTEGER => RawValue::Integer(cur.read_i64(entity_id)?),
        TAG_REAL => RawValue::Real(cur.read_f64(entity_id)?),
        TAG_STRING => RawValue::String(cur.read_len_string(entity_id)?),
        TAG_ENUMERATION => RawValue::Enumeration(cur.read_len_string(entity_id)?),
        TAG_BINARY => RawValue::Binary(cur.read_len_bytes(entity_id)?),
        TAG_INSTANCE_REF_HANDLE => {
            let ds_idx = cur.read_u32(entity_id)?;
            let row_idx = cur.read_u32(entity_id)?;
            RawValue::Handle(ds_idx, row_idx)
        }
        TAG_LIST => {
            let count_u32 = cur.read_u32(entity_id)?;
            let count = usize::try_from(count_u32).map_err(|_| Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: "list length exceeds usize".to_owned(),
            })?;
            if count > limits.max_aggregate_len {
                return Err(Part26Hdf5Error::AggregateLimitExceeded {
                    entity_id,
                    actual: count,
                    limit: limits.max_aggregate_len,
                });
            }
            let remaining = cur.bytes.len().checked_sub(cur.pos).ok_or_else(|| {
                Part26Hdf5Error::InvalidValue {
                    entity_id,
                    detail: "cursor past end of dataset".to_owned(),
                }
            })?;
            let bounded = bounded_len(u64::from(count_u32), 1, remaining).ok_or_else(|| {
                Part26Hdf5Error::InvalidValue {
                    entity_id,
                    detail: "list length exceeds remaining dataset bytes".to_owned(),
                }
            })?;
            let mut items = try_vec_with_capacity(bounded, "raw list items")?;
            for _ in 0..count {
                items.push(decode_raw_value(cur, entity_id, limits)?);
            }
            RawValue::List(items)
        }
        TAG_TYPED => {
            let name = cur.read_len_string(entity_id)?;
            let inner = decode_raw_value(cur, entity_id, limits)?;
            RawValue::Typed(name, Box::new(inner))
        }
        TAG_EXTERNAL_REF => RawValue::ExternalRef(cur.read_u64(entity_id)?),
        TAG_CONST_ENTITY => RawValue::ConstEntity(cur.read_len_string(entity_id)?),
        TAG_CONST_VALUE => RawValue::ConstValue(cur.read_len_string(entity_id)?),
        TAG_RESOURCE => RawValue::Resource(cur.read_len_string(entity_id)?),
        TAG_RAW_STRING_BYTES => RawValue::RawStringBytes(cur.read_len_bytes(entity_id)?),
        other => {
            return Err(Part26Hdf5Error::InvalidValue {
                entity_id,
                detail: format!("unknown Part 26 value tag 0x{other:02x}"),
            });
        }
    })
}

fn resolve_raw_value(
    val: &RawValue,
    from_id: u64,
    table_rows: &[Vec<(u64, Vec<RawPartial>)>],
) -> Result<PopulationValue, Part26Hdf5Error> {
    Ok(match val {
        RawValue::Omitted => PopulationValue::Omitted,
        RawValue::Derived => PopulationValue::Derived,
        RawValue::Integer(v) => PopulationValue::Integer(*v),
        RawValue::Real(v) => PopulationValue::Real(*v),
        RawValue::String(s) => PopulationValue::String(s.clone()),
        RawValue::Enumeration(e) => PopulationValue::Enumeration(e.clone()),
        RawValue::Binary(b) => PopulationValue::Binary(b.clone()),
        RawValue::Handle(ds_idx, row_idx) => {
            let ds =
                usize::try_from(*ds_idx).map_err(|_| Part26Hdf5Error::MissingReferenceTarget {
                    from_id,
                    dataset_index: *ds_idx,
                    instance_index: *row_idx,
                })?;
            let row =
                usize::try_from(*row_idx).map_err(|_| Part26Hdf5Error::MissingReferenceTarget {
                    from_id,
                    dataset_index: *ds_idx,
                    instance_index: *row_idx,
                })?;
            let target = table_rows.get(ds).and_then(|rows| rows.get(row)).ok_or(
                Part26Hdf5Error::MissingReferenceTarget {
                    from_id,
                    dataset_index: *ds_idx,
                    instance_index: *row_idx,
                },
            )?;
            PopulationValue::Reference(target.0)
        }
        RawValue::List(items) => {
            let mut out = try_vec_with_capacity(items.len(), "resolved list items")?;
            for item in items {
                out.push(resolve_raw_value(item, from_id, table_rows)?);
            }
            PopulationValue::List(out)
        }
        RawValue::Typed(name, inner) => PopulationValue::Typed(
            name.clone(),
            Box::new(resolve_raw_value(inner, from_id, table_rows)?),
        ),
        RawValue::ExternalRef(id) => PopulationValue::ExternalReference(*id),
        RawValue::ConstEntity(s) => PopulationValue::ConstantEntity(s.clone()),
        RawValue::ConstValue(s) => PopulationValue::ExpressValueConstant(s.clone()),
        RawValue::Resource(s) => PopulationValue::Resource(s.clone()),
        RawValue::RawStringBytes(b) => PopulationValue::RawStringBytes(b.clone()),
    })
}

#[cfg(test)]
mod tests;
