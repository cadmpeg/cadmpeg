// SPDX-License-Identifier: Apache-2.0
//! Synthetic hem, contour flange, unfold, refold and close-corner documents
//! (`docs/formats/solidedge.md` §15.4 to §15.7).

use super::{
    feature_with_streams, number_profile_classes, part_body, profile_2d_body, profile_group,
    put_reals, put_words, second_member_table, slot_object, Member2d, Object, ProfileFrame, Slot,
    EXTENT_CLASSES, EXTENT_SET,
};

/// The class names of a kind document, by form.
const KIND_CLASSES: [&str; 18] = [
    EXTENT_CLASSES[0],
    EXTENT_CLASSES[1],
    EXTENT_CLASSES[2],
    EXTENT_CLASSES[3],
    EXTENT_CLASSES[4],
    EXTENT_CLASSES[5],
    EXTENT_CLASSES[6],
    EXTENT_CLASSES[7],
    EXTENT_CLASSES[8],
    EXTENT_CLASSES[9],
    EXTENT_CLASSES[10],
    EXTENT_CLASSES[11],
    EXTENT_CLASSES[12],
    EXTENT_CLASSES[13],
    EXTENT_CLASSES[14],
    EXTENT_CLASSES[15],
    EXTENT_CLASSES[16],
    "CLSID_JMTopologyProxy",
];
const PROXY_FORM: u16 = 17;
/// The first slot object and the edge proxy of a kind document.
const SLOT_OBJECT: u32 = 400;
const PROXY_OBJECT: u32 = 380;
/// Bytes of the slot area after the function name.
const AREA: usize = 324;
/// Bytes after the function name of the edge and profile slots.
const OBJECT_AFTER_NAME: usize = 68;

/// The straight edge of a hem proxy, in metres.
#[derive(Clone, Copy)]
pub(crate) struct EdgeSpec {
    pub(crate) start: [f64; 3],
    pub(crate) direction: [f64; 3],
    pub(crate) length: f64,
}

impl Default for EdgeSpec {
    fn default() -> Self {
        Self {
            start: [0.05, 0.06, 0.022],
            direction: [-1.0, 0.0, 0.0],
            length: 0.05,
        }
    }
}

/// What the slot at 68 bytes after the function name names.
pub(crate) enum Operand<'a> {
    /// No object.
    None,
    /// A `CLSID_JMTopologyProxy` of 559 bytes that stores a straight edge.
    Edge(EdgeSpec),
    /// A `CLSID_JMTopologyProxy` of 559 bytes that stores no edge.
    BlankEdge,
    /// A profile group.
    Profile(&'a ProfileFrame, &'a [Member2d]),
    /// A profile group whose member list holds the members in reverse order.
    /// Each member keeps its identifier.
    ReversedProfile(&'a ProfileFrame, &'a [Member2d]),
    /// A `CLSID_JMTopologyProxy` with the given body (the object bytes after
    /// its 8-byte frame) in the slot that many bytes after the function name.
    Proxy(&'a [u8], usize),
}

/// A bends proxy of an unfold that is not flat (§15.6), in metres.
#[derive(Clone, Copy)]
pub(crate) struct BendSpec {
    /// The radius of the arcs of the first and of the second layer face.
    pub(crate) radii: [f64; 2],
    /// The length of the straight edges of the first and of the second layer
    /// face.
    pub(crate) widths: [f64; 2],
    /// The span of every arc, in radians.
    pub(crate) angle: f64,
    /// The number of the bend, at proxy offset 90.
    pub(crate) number: u32,
    /// The document identifier, at proxy offset 66.
    pub(crate) document: [u8; 16],
}

impl Default for BendSpec {
    fn default() -> Self {
        Self {
            radii: [0.003, 0.001],
            widths: [0.03, 0.03],
            angle: std::f64::consts::FRAC_PI_2,
            number: 5,
            document: [0; 16],
        }
    }
}

/// Bytes of a bends proxy and the object offsets of its two groups.
const BENDS_BYTES: usize = 1410;
const BENDS_GROUPS: [usize; 2] = [237, 695];
/// Proxy offsets of the number of the bend and of the document identifier.
const NUMBER_AT: usize = 90;
const DOCUMENT_AT: usize = 66;
const ARC_BYTES: usize = 97;
const LINE_BYTES: usize = 65;

/// The body of a bends proxy of an unfold that is not flat: two groups, each
/// of an arc, a straight edge, an arc and a straight edge.
pub(crate) fn bends_proxy(spec: &BendSpec) -> Vec<u8> {
    let mut proxy = vec![0_u8; BENDS_BYTES - 8];
    // The proxy frame is 8 bytes, so a proxy offset `o` is body index `o - 8`.
    proxy[NUMBER_AT - 8..NUMBER_AT - 4].copy_from_slice(&spec.number.to_le_bytes());
    proxy[DOCUMENT_AT - 8..DOCUMENT_AT + 8].copy_from_slice(&spec.document);
    for (group, at) in BENDS_GROUPS.iter().enumerate() {
        put_words(&mut proxy, *at, &[1, 4]);
        proxy[*at..*at + 2].copy_from_slice(&2_u16.to_le_bytes());
        let mut next = at + 10;
        for _ in 0..2 {
            proxy[next - 8] = 16;
            put_reals(&mut proxy, next + 1, &[0.0, 0.0, 0.0]);
            put_reals(&mut proxy, next + 25, &[0.0, 1.0, 0.0]);
            put_reals(&mut proxy, next + 49, &[0.0, 0.0, spec.radii[group]]);
            put_reals(&mut proxy, next + 73, &[1.0, 0.0, spec.angle]);
            next += ARC_BYTES;
            proxy[next - 8] = 3;
            put_reals(&mut proxy, next + 1, &[0.0, 0.0, 0.0]);
            put_reals(&mut proxy, next + 25, &[0.0, 1.0, 0.0]);
            put_reals(&mut proxy, next + 57, &[spec.widths[group]]);
            next += LINE_BYTES;
        }
    }
    proxy
}

/// A document with one feature, object 10, of `function`. `operand` fills the
/// slot at 68 bytes after the name, and `slots` give the parameter slots as
/// (bytes after the name, object). The streams `streams` stand beside the
/// cluster.
pub(crate) fn kind_document(
    function: &str,
    operand: &Operand<'_>,
    slots: &[(usize, Slot)],
    streams: &[(&str, Vec<u8>)],
) -> Vec<u8> {
    let mut body = part_body(function);
    let end = body.len();
    body.resize(end + AREA + 4, 0);
    let mut extra = Vec::new();
    let mut classes = KIND_CLASSES.to_vec();
    match operand {
        Operand::None => {}
        Operand::Edge(_) | Operand::BlankEdge => {
            let mut proxy = vec![0_u8; 559 - 8];
            if let Operand::Edge(edge) = operand {
                // The geometry class identifier ends at object offset 119 and
                // the geometry kind byte of a straight edge is at offset 120
                // (§7.6).
                proxy[110 - 8..120 - 8]
                    .copy_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
                proxy[120 - 8] = 3;
                put_reals(&mut proxy, 121, &edge.start);
                put_reals(&mut proxy, 145, &edge.direction);
                put_reals(&mut proxy, 177, &[edge.length]);
            }
            extra.push(Object {
                id: PROXY_OBJECT,
                form: PROXY_FORM,
                flags: 0,
                body: proxy,
            });
            body[end + OBJECT_AFTER_NAME..end + OBJECT_AFTER_NAME + 4]
                .copy_from_slice(&PROXY_OBJECT.to_le_bytes());
        }
        Operand::Proxy(proxy, after) => {
            extra.push(Object {
                id: PROXY_OBJECT,
                form: PROXY_FORM,
                flags: 0,
                body: proxy.to_vec(),
            });
            body[end + after..end + after + 4].copy_from_slice(&PROXY_OBJECT.to_le_bytes());
        }
        Operand::Profile(frame, members) | Operand::ReversedProfile(frame, members) => {
            let mut group = profile_group(EXTENT_SET, frame, 1, 200, members);
            if matches!(operand, Operand::ReversedProfile(..)) {
                let last = 199 + u32::try_from(members.len()).unwrap();
                let ids: Vec<u32> = (200..=last).rev().collect();
                let mut list_body = profile_2d_body(&ids);
                list_body.extend(second_member_table(&ids, 1));
                group
                    .iter_mut()
                    .find(|object| object.id == EXTENT_SET + 2)
                    .unwrap()
                    .body = list_body;
            }
            number_profile_classes(&mut group, &mut classes);
            extra.extend(group);
            body[end + OBJECT_AFTER_NAME..end + OBJECT_AFTER_NAME + 4]
                .copy_from_slice(&(EXTENT_SET + 1).to_le_bytes());
        }
    }
    for (index, (after, slot)) in slots.iter().enumerate() {
        let id = SLOT_OBJECT + u32::try_from(index).unwrap();
        if let Some(object) = slot_object(id, *slot) {
            body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(object);
        }
    }
    feature_with_streams(body, extra, &classes, streams)
}
