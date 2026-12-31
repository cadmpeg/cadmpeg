// SPDX-License-Identifier: Apache-2.0
//! A generated design whose one timeline item is a `Mesh` scope with its
//! triangles in the Design stream.

use super::smbh_geometry_fixture::synthetic_geometry_smbh;
use super::streams_fixture::{
    design_metastream_with_records, generated_design_bulkstream, generated_design_types,
    GeneratedDesignMetastreamVariant,
};
use super::zip_fixture::f3d_with_smbh_and_instance_properties_and_design_with_metastream;
use super::{lp_utf16, push_reference_u64};
use cadmpeg_f3d_native::records::DATA_MODEL_BASE_TYPE_GUID;
use cadmpeg_test_support::bytes::push_lp;

const SCOPE: u32 = 1400;
const MESH: u32 = 1410;
const TIMELINE: u64 = 35;

pub(crate) const POSITIONS: [[f32; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [1.5, 0.0, 0.0],
    [0.0, 2.0, 0.0],
    [0.0, 0.0, 0.5],
];
pub(crate) const TRIANGLES: [[u32; 3]; 4] = [[0, 2, 1], [0, 1, 3], [1, 2, 3], [2, 0, 3]];
pub(crate) const EDGES: [[u32; 2]; 6] = [[0, 2], [2, 1], [1, 0], [1, 3], [3, 0], [2, 3]];

fn header(tag: &[u8; 3], record: u32) -> Vec<u8> {
    let mut bytes = 3_u32.to_le_bytes().to_vec();
    bytes.extend(tag);
    bytes.extend(record.to_le_bytes());
    bytes.extend([0; 10]);
    bytes
}

pub(crate) fn mesh_scope(tag: &[u8; 3], record: u32, count: u32, mesh: u32) -> Vec<u8> {
    let mut bytes = header(tag, record);
    bytes.extend(count.to_le_bytes());
    push_reference_u64(&mut bytes, u64::from(mesh));
    bytes.extend([0; 27]);
    lp_utf16(&mut bytes, "00000000-0000-0000-0000-000000000000");
    bytes.extend([0; 4]);
    bytes.extend(1_u32.to_le_bytes());
    push_reference_u64(&mut bytes, u64::from(mesh));
    bytes.extend(0_u32.to_le_bytes());
    lp_utf16(&mut bytes, "Mesh");
    bytes.extend(1_u32.to_le_bytes());
    bytes.extend([0; 78]);
    bytes.extend(3_u32.to_le_bytes());
    bytes.extend(b"261");
    bytes.extend(record.to_le_bytes());
    bytes
}

pub(crate) fn mesh_record(
    tag: &[u8; 3],
    record: u32,
    scope: u32,
    positions: &[[f32; 3]],
    triangles: &[[u32; 3]],
    edges: &[[u32; 2]],
    placement: Option<[[f64; 4]; 4]>,
) -> Vec<u8> {
    let count = |len: usize| u32::try_from(len).unwrap().to_le_bytes();
    let mut bytes = header(tag, record);
    let corner = |pick: fn(f32, f32) -> f32| {
        [0, 1, 2].map(|axis| {
            positions
                .iter()
                .map(|point| point[axis])
                .reduce(pick)
                .unwrap_or(0.0)
        })
    };
    for value in [corner(f32::max), corner(f32::min)].into_iter().flatten() {
        bytes.extend(f64::from(value).to_le_bytes());
    }
    bytes.resize(77, 0);
    push_reference_u64(&mut bytes, u64::from(scope));
    match placement {
        None => bytes.push(1),
        Some(rows) => {
            bytes.push(0);
            for element in rows.iter().flatten() {
                bytes.extend(element.to_le_bytes());
            }
        }
    }
    bytes.extend(1.0_f32.to_le_bytes());
    bytes.extend([0; 16]);
    bytes.extend(count(3 * positions.len()));
    for value in positions.iter().flatten() {
        bytes.extend(value.to_le_bytes());
    }
    bytes.extend(count(3 * positions.len()));
    bytes.extend(2_u32.to_le_bytes());
    bytes.extend(count(triangles.len()));
    for word in [0_u32, 2, 0, 0] {
        bytes.extend(word.to_le_bytes());
    }
    bytes.extend(count(3 * triangles.len()));
    bytes.extend([0; 8]);
    bytes.extend(count(3 * triangles.len()));
    for index in triangles.iter().flatten() {
        bytes.extend(index.to_le_bytes());
    }
    bytes.extend(count(2 * edges.len()));
    for index in edges.iter().flatten() {
        bytes.extend(index.to_le_bytes());
    }
    bytes.extend([1, 1, 0, 0]);
    bytes
}

fn timeline(tag: &str, item: u64) -> Vec<u8> {
    let mut bytes = Vec::new();
    push_lp(&mut bytes, tag);
    bytes.extend(TIMELINE.to_le_bytes());
    push_lp(&mut bytes, "Timeline");
    bytes.extend([0, 0]);
    push_reference_u64(&mut bytes, item);
    bytes.extend(1_u32.to_le_bytes());
    push_reference_u64(&mut bytes, item);
    bytes
}

pub(crate) fn f3d_with_inline_mesh(count: u32, named: Option<u32>) -> Vec<u8> {
    f3d_with_inline_mesh_versions(count, named, [1, 9])
}

pub(crate) fn f3d_with_inline_mesh_versions(
    count: u32,
    named: Option<u32>,
    [scope_version, mesh_version]: [u32; 2],
) -> Vec<u8> {
    let (mut bulk, mut records) = generated_design_bulkstream();
    let mut types = generated_design_types(GeneratedDesignMetastreamVariant::Base);
    let mut append = |row, record: u32, frame: &dyn Fn(&[u8; 3]) -> Vec<u8>| {
        let tag = (256 + types.len()).to_string();
        let offset = u64::try_from(bulk.len()).expect("record offset");
        records.push((u64::from(record), offset));
        bulk.extend(frame(
            tag.as_bytes().try_into().expect("a three-digit class tag"),
        ));
        types.push(row);
    };
    append(
        (
            "6050B41C-C7D0-49DF-B5B9-DEC19A6682D2",
            "2FCB0587-233E-449B-9724-9AAE5AA23647",
            scope_version,
            "Fusion",
            &[1400],
        ),
        SCOPE,
        &|tag| mesh_scope(tag, SCOPE, count, named.unwrap_or(MESH)),
    );
    append(
        (
            "A8D4060F-FDFA-4149-B877-5D651339221E",
            DATA_MODEL_BASE_TYPE_GUID,
            mesh_version,
            "Fusion",
            &[1410],
        ),
        MESH,
        &|tag| mesh_record(tag, MESH, SCOPE, &POSITIONS, &TRIANGLES, &EDGES, None),
    );
    records.push((TIMELINE, u64::try_from(bulk.len()).expect("record offset")));
    bulk.extend(timeline(&(256 + types.len()).to_string(), u64::from(SCOPE)));
    types.push((
        "2F4C1849-1A5A-4F6C-A086-8DD445CBF94B",
        "98542EB9-A4F2-4137-A808-DBB5B3CD6159",
        2,
        "Fusion",
        &[TIMELINE],
    ));
    let metastream = design_metastream_with_records(&types, &records);
    f3d_with_smbh_and_instance_properties_and_design_with_metastream(
        &synthetic_geometry_smbh(),
        &[],
        &bulk,
        &metastream,
    )
}
