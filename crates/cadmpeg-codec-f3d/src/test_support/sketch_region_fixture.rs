// SPDX-License-Identifier: Apache-2.0
//! Keyless BREP blobs that mix sketch-region and model bodies, and the snapshot
//! Design body map that selects from them.

use cadmpeg_asm::kernel_header::RefWidth;
use cadmpeg_core::decode::u64_from_index;

use super::smbh_geometry_fixture::{push_triangle_body, TriangleBodySpec};
use super::smbh_header_fixture::smbh_header_prefix;
use super::streams_fixture::design_metastream_with_records;
use super::tokens_fixture::{push_u8_string, t_dbl, t_end, t_ident, t_long, t_ref, t_subident};
use super::{indexed_header, lp_utf16};

#[derive(Clone, Copy)]
pub(crate) struct TriangleBody {
    pub(crate) key: i64,
    pub(crate) linked_edges: usize,
    pub(crate) face_attribute: bool,
}

pub(crate) const SKETCH_REGION: TriangleBody = TriangleBody {
    key: -1,
    linked_edges: 3,
    face_attribute: false,
};

pub(crate) const MODEL_BODY: TriangleBody = TriangleBody {
    key: -1,
    linked_edges: 0,
    face_attribute: true,
};

pub(crate) const SKETCH_SURFACE: TriangleBody = TriangleBody {
    key: -1,
    linked_edges: 3,
    face_attribute: true,
};

const RECORDS_PER_BODY: i64 = 18;

pub(crate) fn triangle_bodies_smbh(bodies: &[TriangleBody]) -> Vec<u8> {
    let mut r = Vec::new();
    t_ident(&mut r, "asmheader");
    push_u8_string(&mut r, "231.6.3.65535");
    t_end(&mut r);
    let mut next_attribute = 1 + i64::try_from(bodies.len()).unwrap() * RECORDS_PER_BODY;
    let mut attributes = Vec::new();
    for (ordinal, body) in bodies.iter().enumerate() {
        let ordinal = i64::try_from(ordinal).unwrap();
        let height = f64::from(u32::try_from(ordinal).unwrap());
        let face_attr = if body.face_attribute {
            let attr = next_attribute;
            next_attribute += 1;
            let mut record = Vec::new();
            t_subident(&mut record, "ATTRIB_CUSTOM");
            t_ident(&mut record, "attrib");
            t_ref(&mut record, -1);
            push_u8_string(&mut record, "Timestamp_attrib_def");
            t_long(&mut record, 1);
            t_dbl(&mut record, 1_579_392_000_000_007.0);
            t_end(&mut record);
            attributes.push(record);
            attr
        } else {
            -1
        };
        let mut edge_attrs = [-1; 3];
        for (edge, slot) in edge_attrs.iter_mut().enumerate() {
            if edge < body.linked_edges {
                *slot = next_attribute;
                next_attribute += 1;
                let mut record = Vec::new();
                t_subident(&mut record, "ATTRIB_CUSTOM");
                t_ident(&mut record, "attrib");
                t_ref(&mut record, -1);
                push_u8_string(&mut record, "sketch_attrib_def");
                for value in [1, 1, 0, i64::try_from(edge).unwrap() + 1, 0, 1, 0, 0] {
                    t_long(&mut record, value);
                }
                t_end(&mut record);
                attributes.push(record);
            }
        }
        push_triangle_body(
            &mut r,
            ordinal * RECORDS_PER_BODY + 1,
            RefWidth::Eight,
            &TriangleBodySpec {
                key: body.key,
                face_attr,
                points: [[0.0, 0.0, height], [1.0, 0.0, height], [0.0, 1.0, height]],
                edge_attrs,
                ..Default::default()
            },
        );
    }
    for record in attributes {
        r.extend_from_slice(&record);
    }
    t_ident(&mut r, "delta_state");
    let mut out = smbh_header_prefix();
    out.extend_from_slice(&r);
    out
}

pub(crate) fn snapshot_map_design(blob: &str, pairs: &[(u64, u64)]) -> (Vec<u8>, Vec<u8>) {
    const CARRIER: u64 = 900;
    const CONTAINER: u64 = 700;
    let reference = |out: &mut Vec<u8>, target: u64| {
        out.push(1);
        out.extend_from_slice(&target.to_le_bytes());
        out.extend_from_slice(&[0, 0]);
    };
    let mut bulk = Vec::new();
    bulk.extend_from_slice(&3_u32.to_le_bytes());
    bulk.extend_from_slice(b"256");
    bulk.extend_from_slice(&CARRIER.to_le_bytes());
    bulk.extend_from_slice(&[0; 6]);
    reference(&mut bulk, CARRIER + 1);
    bulk.extend_from_slice(&u32::try_from(pairs.len()).unwrap().to_le_bytes());
    for (selector, entity) in pairs {
        bulk.extend_from_slice(&selector.to_le_bytes());
        bulk.extend_from_slice(&entity.to_le_bytes());
    }
    reference(&mut bulk, CONTAINER);
    bulk.push(0);
    lp_utf16(&mut bulk, blob);
    let mut records = vec![(CARRIER, 0)];
    let entities = pairs.iter().map(|(_, entity)| *entity).collect::<Vec<_>>();
    for entity in &entities {
        records.push((*entity, u64_from_index(bulk.len())));
        indexed_header(&mut bulk, *b"258", u32::try_from(*entity).unwrap());
    }
    let base = crate::design::body::BODY_MAP_CARRIER_BASE_TYPE_GUID;
    let types: [(&str, &str, u32, &str, &[u64]); 4] = [
        (
            crate::design::body::SNAPSHOT_BODY_MAP_CARRIER_TYPE_GUID,
            base,
            1,
            "Body",
            &[CARRIER],
        ),
        (
            crate::design::body::SNAPSHOT_BODY_LIST_TYPE_GUID,
            base,
            0,
            "Body",
            &[CARRIER + 1],
        ),
        (
            cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_TYPE_GUID,
            cadmpeg_f3d_native::records::presentation::BODY_PRESENTATION_BASE_TYPE_GUID,
            15,
            "Body",
            &entities,
        ),
        (
            cadmpeg_f3d_native::records::presentation::BREP_CONTAINER_TYPE_GUID,
            base,
            0,
            "Body",
            &[CONTAINER],
        ),
    ];
    let meta = design_metastream_with_records(&types, &records);
    (bulk, meta)
}
