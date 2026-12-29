// SPDX-License-Identifier: Apache-2.0
//! Synthetic hem, contour flange, unfold, refold and close-corner documents
//! (`docs/formats/solidedge.md` §15.4 to §15.7).

use super::{
    feature_with_streams, number_profile_classes, part_body, profile_group, put_reals, put_words,
    slot_object, Member2d, Object, ProfileFrame, Slot, EXTENT_CLASSES, EXTENT_SET,
};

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
const SLOT_OBJECT: u32 = 400;
const PROXY_OBJECT: u32 = 380;
const AREA: usize = 324;
const OBJECT_AFTER_NAME: usize = 68;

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

pub(crate) enum Operand<'a> {
    None,
    /// A `CLSID_JMTopologyProxy` of 559 bytes that stores a straight edge.
    Edge(EdgeSpec),
    Profile(&'a ProfileFrame, &'a [Member2d]),
    Attached(&'a ProfileFrame, &'a [Member2d], Option<EdgeSpec>),
    /// A `CLSID_JMTopologyProxy` with the given body (the object bytes after
    /// its 8-byte frame) in the slot that many bytes after the function name.
    Proxy(&'a [u8], usize),
}

/// A bends proxy of an unfold that is not flat (§15.6), in metres.
#[derive(Clone, Copy)]
pub(crate) struct BendSpec {
    pub(crate) radii: [f64; 2],
    pub(crate) widths: [f64; 2],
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

const BENDS_BYTES: usize = 1410;
const BENDS_GROUPS: [usize; 2] = [237, 695];
const NUMBER_AT: usize = 90;
const DOCUMENT_AT: usize = 66;
const ARC_BYTES: usize = 97;
const LINE_BYTES: usize = 65;

pub(crate) fn bends_proxy(spec: &BendSpec) -> Vec<u8> {
    let mut proxy = vec![0_u8; BENDS_BYTES - 8];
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

/// A `CLSID_JMTopologyProxy` of 559 bytes that stores straight edges.
pub(crate) fn edges_proxy(edges: &[EdgeSpec]) -> Vec<u8> {
    let mut proxy = vec![0_u8; 559 - 8];
    let count = u32::try_from(edges.len()).unwrap();
    proxy[104 - 8 - 9..104 - 8 - 5].copy_from_slice(&count.to_le_bytes());
    for (index, edge) in edges.iter().enumerate() {
        // The geometry class identifier ends at the byte before the geometry
        // kind byte of a straight edge (§7.6).
        let at = 120 + 96 * index;
        proxy[at - 10 - 8..at - 8]
            .copy_from_slice(&[0xce, 0x11, 0x9a, 0x5e, 0x08, 0x00, 0x36, 0x9b, 0x41, 0x02]);
        proxy[at - 8] = 3;
        put_reals(&mut proxy, at + 1, &edge.start);
        put_reals(&mut proxy, at + 25, &edge.direction);
        put_reals(&mut proxy, at + 57, &[edge.length]);
    }
    proxy
}

pub(crate) fn kind_document(
    function: &str,
    operand: &Operand<'_>,
    slots: &[(usize, Slot)],
    streams: &[(&str, Vec<u8>)],
) -> Vec<u8> {
    kind_document_bound(function, operand, slots, streams, &[])
}

pub(crate) fn kind_document_bound(
    function: &str,
    operand: &Operand<'_>,
    slots: &[(usize, Slot)],
    streams: &[(&str, Vec<u8>)],
    bindings: &[(usize, u32)],
) -> Vec<u8> {
    kind_document_parameters(function, operand, slots, streams, bindings, &[])
}

pub(crate) fn kind_document_named(
    function: &str,
    operand: &Operand<'_>,
    slots: &[(usize, Slot)],
    names: &[(usize, &str, u16)],
) -> Vec<u8> {
    kind_document_parameters(function, operand, slots, &[], &[], names)
}

fn kind_document_parameters(
    function: &str,
    operand: &Operand<'_>,
    slots: &[(usize, Slot)],
    streams: &[(&str, Vec<u8>)],
    bindings: &[(usize, u32)],
    names: &[(usize, &str, u16)],
) -> Vec<u8> {
    let mut body = part_body(function);
    let end = body.len();
    let area = slots
        .iter()
        .map(|(after, _)| *after)
        .max()
        .unwrap_or(AREA)
        .max(AREA);
    body.resize(end + area + 4, 0);
    let mut extra = Vec::new();
    let mut classes = KIND_CLASSES.to_vec();
    match operand {
        Operand::None => {}
        Operand::Edge(edge) => {
            let proxy = edges_proxy(std::slice::from_ref(edge));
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
        Operand::Profile(frame, members) | Operand::Attached(frame, members, _) => {
            let mut group = profile_group(EXTENT_SET, frame, 1, 200, members);
            number_profile_classes(&mut group, &mut classes);
            extra.extend(group);
            body[end + OBJECT_AFTER_NAME..end + OBJECT_AFTER_NAME + 4]
                .copy_from_slice(&(EXTENT_SET + 1).to_le_bytes());
        }
    }
    if let Operand::Attached(_, _, Some(edge)) = operand {
        let proxy = edges_proxy(std::slice::from_ref(edge));
        extra.push(Object {
            id: PROXY_OBJECT,
            form: PROXY_FORM,
            flags: 0,
            body: proxy,
        });
        body[end + 96..end + 100].copy_from_slice(&PROXY_OBJECT.to_le_bytes());
    }
    for (index, (after, slot)) in slots.iter().enumerate() {
        let id = SLOT_OBJECT + u32::try_from(index).unwrap();
        if let Some(mut object) = slot_object(id, *slot) {
            if let Some((_, _, unit)) = names.iter().find(|(at, _, _)| at == after) {
                if matches!(slot, Slot::Double(_)) {
                    object.body.extend(unit.to_le_bytes());
                    object.body.extend(0_u16.to_le_bytes());
                }
            }
            body[end + after..end + after + 4].copy_from_slice(&id.to_le_bytes());
            extra.push(object);
        }
    }
    if !names.is_empty() {
        let form = u16::try_from(classes.len()).unwrap();
        classes.push("Name Manager object");
        let mut manager = u32::try_from(names.len()).unwrap().to_le_bytes().to_vec();
        for (after, name, _) in names {
            let index = slots.iter().position(|(at, _)| at == after).unwrap();
            let id = SLOT_OBJECT + u32::try_from(index).unwrap();
            manager.extend(id.to_le_bytes());
            manager.extend(
                u32::try_from(name.encode_utf16().count())
                    .unwrap()
                    .to_le_bytes(),
            );
            for unit in name.encode_utf16() {
                manager.extend(unit.to_le_bytes());
            }
            manager.extend(2_u32.to_le_bytes());
            manager.extend(1_u32.to_le_bytes());
            manager.extend(10_u32.to_le_bytes());
            manager.extend([0; 8]);
            manager.push(1);
        }
        extra.push(Object {
            id: 390,
            form,
            flags: 0,
            body: manager,
        });
    }
    if !bindings.is_empty() {
        let form = u16::try_from(classes.len()).unwrap();
        classes.push("Assoc subsystem Standard Relation implementation");
        for (index, (after, variable)) in bindings.iter().enumerate() {
            let Some(slot_index) = slots.iter().position(|(at, _)| at == after) else {
                continue;
            };
            let own = SLOT_OBJECT + u32::try_from(slot_index).unwrap();
            let mut relation = vec![0_u8; 161 - 8];
            put_words(&mut relation, 99, &[own]);
            put_words(&mut relation, 127, &[*variable]);
            extra.push(Object {
                id: 3000 + u32::try_from(index).unwrap(),
                form,
                flags: 0,
                body: relation,
            });
        }
    }
    feature_with_streams(body, extra, &classes, streams)
}
