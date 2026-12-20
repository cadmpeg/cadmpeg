// SPDX-License-Identifier: Apache-2.0
//! Embedded carrier-form transmit streams built from the emitter field order.
//!
//! The typed node field sequences mirror
//! [`crate::xt::encode::body::write_body`]: a BODY carries six header
//! references, two resolutions, three body links, its state, owner, body kind,
//! nominal state, seven ownership references, and four index-map cells; a SHELL
//! carries eight references; a REGION five references and its kind byte; a FACE
//! its attribute reference, tolerance, five references, and sense. The emission
//! writes the `ff` first-use byte before every typed node, and the body states
//! no terminator.

/// The token a scope of solid bodies declares.
pub const TOKEN_SOLID: &str = "SCH_SW_33103_11000";

/// The token a scope with a sheet body declares.
pub const TOKEN_SHEET: &str = "SCH_SW_32001_11000";

/// The solid token with the base-11004 suffix, for wrong-base refusals.
pub const TOKEN_WRONG_BASE: &str = "SCH_SW_33103_11004";

/// The carrier description the emitter writes for a partition stream.
const DESCRIPTION: &str = "partition body";

/// The base-11000 null-real tolerance sentinel.
const NULL_REAL: [u8; 8] = [0xc2, 0xbc, 0x92, 0x8f, 0x99, 0x6e, 0x00, 0x00];

/// The body resolution values the emitter writes.
const RESOLUTION_SIZE: f64 = 1000.0;
/// The linear resolution the emitter writes.
const RESOLUTION_LINEAR: f64 = 1.0e-8;

/// The stream-local attribute of each typed node the fixtures write.
const BODY_ATTR: u16 = 2;
/// Second BODY attribute, for a repeated type.
const SECOND_BODY_ATTR: u16 = 5;
/// The SHELL attribute.
const SHELL_ATTR: u16 = 3;
/// The REGION attribute.
const REGION_ATTR: u16 = 4;
/// The FACE attribute.
const FACE_ATTR: u16 = 6;
/// The surface attribute a FACE names.
const SURFACE_ATTR: u16 = 7;

/// The optional first-use byte the emission writes before a typed node.
fn first_use_byte(out: &mut Vec<u8>, marker: bool) {
    if marker {
        out.push(0xff);
    }
}

/// One encoded small pointer: the two big-endian bytes of its value.
fn pointer(out: &mut Vec<u8>, value: u16) {
    out.extend_from_slice(&value.to_be_bytes());
}

/// One BODY node in the emitter's field order.
fn body(
    out: &mut Vec<u8>,
    marker: bool,
    attr: u16,
    node_id: u32,
    shell: u16,
    region: u16,
    region_in_ownership: bool,
) {
    out.extend_from_slice(&[0x00, 0x0c]);
    first_use_byte(out, marker);
    out.extend_from_slice(&attr.to_be_bytes());
    out.extend_from_slice(&node_id.to_be_bytes());
    for value in [5_u16, 6, 1, 1, 1, 1] {
        pointer(out, value);
    }
    out.extend_from_slice(&RESOLUTION_SIZE.to_be_bytes());
    out.extend_from_slice(&RESOLUTION_LINEAR.to_be_bytes());
    for value in [1_u16, 1, 1] {
        pointer(out, value);
    }
    out.push(1);
    pointer(out, 2);
    out.push(1);
    out.push(1);
    let ownership_region = if region_in_ownership { region } else { 1 };
    for value in [shell, 1, 1, 1, ownership_region, 1, 1] {
        pointer(out, value);
    }
    let index_map_region = if region_in_ownership { 1 } else { region };
    for value in [index_map_region, 1, 1, 1] {
        pointer(out, value);
    }
}

/// One SHELL node in the emitter's field order.
fn shell(out: &mut Vec<u8>, marker: bool, attr: u16, node_id: u32, body_attr: u16) {
    out.extend_from_slice(&[0x00, 0x0d]);
    first_use_byte(out, marker);
    out.extend_from_slice(&attr.to_be_bytes());
    out.extend_from_slice(&node_id.to_be_bytes());
    for value in [1_u16, body_attr, 1, 1, 1, 1, REGION_ATTR, 1] {
        pointer(out, value);
    }
}

/// One REGION node in the emitter's field order.
fn region(out: &mut Vec<u8>, marker: bool, attr: u16, node_id: u32, body_attr: u16) {
    out.extend_from_slice(&[0x00, 0x13]);
    first_use_byte(out, marker);
    out.extend_from_slice(&attr.to_be_bytes());
    out.extend_from_slice(&node_id.to_be_bytes());
    for value in [1_u16, body_attr, 1, 1, SHELL_ATTR] {
        pointer(out, value);
    }
    out.push(b'S');
}

/// One FACE node in the emitter's field order.
///
/// The `loop` reference is the wire-zero cell the emitter writes.
fn face(out: &mut Vec<u8>, marker: bool, attr: u16, node_id: u32, shell: u16) {
    out.extend_from_slice(&[0x00, 0x0e]);
    first_use_byte(out, marker);
    out.extend_from_slice(&attr.to_be_bytes());
    out.extend_from_slice(&node_id.to_be_bytes());
    pointer(out, 1);
    out.extend_from_slice(&NULL_REAL);
    for value in [1_u16, 1, 0, shell, SURFACE_ATTR] {
        pointer(out, value);
    }
    out.push(0x2b);
}

/// The typed-node sequence the emitter writes, with the region in the index-map
/// cell the emitter places it in and its first-use byte on every node.
fn emitter_typed_nodes(region_in_ownership: bool) -> Vec<u8> {
    let mut out = Vec::new();
    body(
        &mut out,
        true,
        BODY_ATTR,
        0x1000_0000,
        SHELL_ATTR,
        REGION_ATTR,
        region_in_ownership,
    );
    body(
        &mut out,
        true,
        SECOND_BODY_ATTR,
        0x1000_0001,
        SHELL_ATTR,
        REGION_ATTR,
        region_in_ownership,
    );
    shell(&mut out, true, SHELL_ATTR, 0x2000_0000, BODY_ATTR);
    region(&mut out, true, REGION_ATTR, 0x3000_0000, BODY_ATTR);
    face(&mut out, true, FACE_ATTR, 0x4000_0000, SHELL_ATTR);
    out
}

/// The typed-node sequence with the first-use byte on the first instance of
/// each type only, as `parasolid.md` §2 defines it.
fn first_use_once_nodes(region_in_ownership: bool) -> Vec<u8> {
    let mut out = Vec::new();
    body(
        &mut out,
        true,
        BODY_ATTR,
        0x1000_0000,
        SHELL_ATTR,
        REGION_ATTR,
        region_in_ownership,
    );
    body(
        &mut out,
        false,
        SECOND_BODY_ATTR,
        0x1000_0001,
        SHELL_ATTR,
        REGION_ATTR,
        region_in_ownership,
    );
    shell(&mut out, true, SHELL_ATTR, 0x2000_0000, BODY_ATTR);
    region(&mut out, true, REGION_ATTR, 0x3000_0000, BODY_ATTR);
    face(&mut out, true, FACE_ATTR, 0x4000_0000, SHELL_ATTR);
    out
}

/// Wrap `body` in the embedded carrier header.
#[must_use]
pub fn stream(token: &str, body: &[u8]) -> Vec<u8> {
    let mut out = b"PS\0\0".to_vec();
    let description_length = u16::try_from(DESCRIPTION.len())
        .unwrap_or_else(|error| panic!("the carrier description fits u16: {error:?}"));
    out.extend_from_slice(&description_length.to_be_bytes());
    out.extend_from_slice(DESCRIPTION.as_bytes());
    out.extend_from_slice(&[0, 0]);
    let token_length = u8::try_from(token.len())
        .unwrap_or_else(|error| panic!("the carrier token fits u8: {error:?}"));
    out.push(token_length);
    out.extend_from_slice(token.as_bytes());
    out.extend_from_slice(body);
    out
}

/// The typed-node sequence with the emitter's region placement and a
/// terminator.
#[must_use]
pub fn terminated_typed_nodes() -> Vec<u8> {
    let mut out = typed_nodes();
    out.extend_from_slice(&[0, 1, 0, 1]);
    out
}

/// The typed-node sequence with the emitter's region placement.
#[must_use]
pub fn typed_nodes() -> Vec<u8> {
    emitter_typed_nodes(false)
}

/// The typed-node sequence with the region written in its ownership cell.
#[must_use]
pub fn region_linked_typed_nodes() -> Vec<u8> {
    emitter_typed_nodes(true)
}

/// The typed-node sequence that carries the first-use byte only on the first
/// instance of each type.
#[must_use]
pub fn first_use_once_typed_nodes() -> Vec<u8> {
    first_use_once_nodes(false)
}

/// A typed-node sequence whose first BODY first-use byte declares an invalid
/// edit program instead of `ff`.
#[must_use]
pub fn corrupt_first_use_nodes() -> Vec<u8> {
    let mut out = vec![0x00, 0x0c, 22, 0x00];
    let tail = typed_nodes();
    out.extend_from_slice(&tail[2..]);
    out
}

/// A compact analytic LINE record followed by the typed nodes.
///
/// The record is the emitter's `compact` form: tag, attribute, ordinal, five
/// pointer cells, orientation marker, then the six payload reals.
#[must_use]
pub fn compact_carrier_then_typed_nodes() -> Vec<u8> {
    let mut out = Vec::new();
    out.extend_from_slice(&[0x00, 0x1e]);
    pointer(&mut out, 8);
    out.extend_from_slice(&0_u32.to_be_bytes());
    out.extend_from_slice(&[0; 10]);
    out.push(0x2b);
    for value in [0.0_f64, 0.0, 0.0, 1.0, 0.0, 0.0] {
        out.extend_from_slice(&value.to_be_bytes());
    }
    out.extend_from_slice(&typed_nodes());
    out
}
