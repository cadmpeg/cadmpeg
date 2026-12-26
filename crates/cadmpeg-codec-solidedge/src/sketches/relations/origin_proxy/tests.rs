// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use crate::psm::{Cluster, SpaceMap, TypeTable};
use crate::test_support::{cluster_and_map, type_table, Object};

fn xy_frame(origin_mm: [f64; 3]) -> FrameValue {
    FrameValue::from_axes(
        FinitePoint3::new(Point3::new(origin_mm[0], origin_mm[1], origin_mm[2])).unwrap(),
        UnitVector3::Z_AXIS,
        UnitVector3::X_AXIS,
    )
    .unwrap()
}

fn csys_body(total_len: usize, origin_m: [f64; 3]) -> Vec<u8> {
    let mut raw = vec![0_u8; total_len];
    let base = total_len - 111;
    let rot: [f64; 9] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0];
    for (idx, val) in rot.into_iter().enumerate() {
        raw[base + idx * 8..base + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    for (idx, val) in origin_m.into_iter().enumerate() {
        raw[base + 72 + idx * 8..base + 72 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    raw[base + 96..base + 104].copy_from_slice(&1.0_f64.to_le_bytes());
    raw[8..].to_vec()
}

fn ref_plane_body(origin_m: [f64; 3], normal: [f64; 3]) -> Vec<u8> {
    let mut raw = [0_u8; 100];
    for (idx, val) in origin_m.into_iter().enumerate() {
        raw[13 + idx * 8..13 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    for (idx, val) in normal.into_iter().enumerate() {
        raw[37 + idx * 8..37 + (idx + 1) * 8].copy_from_slice(&val.to_le_bytes());
    }
    raw[8..].to_vec()
}

fn proxy_body(header: [u8; 5], first_at: usize, second_at: usize, target: u32) -> Vec<u8> {
    let mut raw = [0_u8; 500];
    raw[16..21].copy_from_slice(&header);
    raw[first_at..first_at + 4].copy_from_slice(&target.to_le_bytes());
    raw[second_at..second_at + 4].copy_from_slice(&target.to_le_bytes());
    raw[8..].to_vec()
}

#[test]
fn resolves_csys_and_perpendicular_ref_plane_origin_proxies_and_rejects_mismatches() {
    let classes = [
        "CLSID_JMTopologyProxy",
        "CLSID_JMCoordinateSystem",
        "ReferencePlaneObject",
        "CLSID_JProfile",
    ];
    let objects = [
        Object {
            id: 10,
            form: 1,
            flags: 0x2000,
            body: csys_body(1034, [0.0, 0.0, 0.0]),
        },
        Object {
            id: 11,
            form: 1,
            flags: 0x2000,
            body: csys_body(1838, [0.05, 0.0, 0.0]),
        },
        Object {
            id: 20,
            form: 2,
            flags: 0x2000,
            body: ref_plane_body([0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        },
        Object {
            id: 21,
            form: 2,
            flags: 0x2000,
            body: ref_plane_body([0.0, 0.0, 0.0], [0.0, 0.0, 1.0]),
        },
        Object {
            id: 30,
            form: 3,
            flags: 0x2000,
            body: vec![0; 16],
        },
        Object {
            id: 100,
            form: 0,
            flags: 0x2000,
            body: proxy_body([0xC8, 0x06, 0x93, 0xC0, 0x02], 384, 412, 10),
        },
        Object {
            id: 101,
            form: 0,
            flags: 0x2000,
            body: proxy_body([0xC8, 0x06, 0x93, 0xC0, 0x02], 384, 412, 11),
        },
        Object {
            id: 102,
            form: 0,
            flags: 0x2000,
            body: proxy_body([0xC8, 0x06, 0x93, 0xC0, 0x02], 384, 412, 30),
        },
        Object {
            id: 103,
            form: 0,
            flags: 0x2000,
            body: proxy_body([0xC8, 0x04, 0x93, 0x48, 0x00], 368, 396, 20),
        },
        Object {
            id: 104,
            form: 0,
            flags: 0x2000,
            body: proxy_body([0xC8, 0x04, 0x93, 0x48, 0x00], 368, 396, 21),
        },
    ];
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map_bytes).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();

    // Sketch on z = 100 mm, origin (0, 0, 100).
    let frame = xy_frame([0.0, 0.0, 100.0]);
    assert!(super::resolves_to_frame_origin(
        &cluster, &types, &frame, 100, 0x40
    ));
    // Wrong selector rejected.
    assert!(!super::resolves_to_frame_origin(
        &cluster, &types, &frame, 100, 0x20
    ));
    // Shifted CSys (x = 50 mm) does not project to sketch origin.
    assert!(!super::resolves_to_frame_origin(
        &cluster, &types, &frame, 101, 0x40
    ));
    // Non-CSys source (CLSID_JProfile) rejected.
    assert!(!super::resolves_to_frame_origin(
        &cluster, &types, &frame, 102, 0x40
    ));
    // Perpendicular RefPlane at origin resolves with selector 0x20.
    assert!(super::resolves_to_frame_origin(
        &cluster, &types, &frame, 103, 0x20
    ));
    // Parallel RefPlane rejected.
    assert!(!super::resolves_to_frame_origin(
        &cluster, &types, &frame, 104, 0x20
    ));
}

fn slotted_ref_plane_proxy(total_len: usize, extended: bool, target: u32) -> Vec<u8> {
    let mut raw = vec![0_u8; total_len];
    let flags: u32 = if extended { 0x8000_0025 } else { 0x0000_0025 };
    raw[8..12].copy_from_slice(&flags.to_le_bytes());
    let hdr_off = if extended { 20 } else { 16 };
    raw[hdr_off..hdr_off + 5].copy_from_slice(&[0xC8, 0x04, 0x93, 0x48, 0x00]);
    for from_end in [176usize, 148usize] {
        let slot = total_len - from_end;
        raw[slot..slot + 4].copy_from_slice(&0x10_u32.to_le_bytes());
        raw[slot + 4..slot + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
        raw[slot + 8..slot + 12].copy_from_slice(&target.to_le_bytes());
    }
    raw[8..].to_vec()
}

#[test]
fn resolves_ref_plane_line_for_axes_and_listed_datums_and_rejects_invalid() {
    use crate::feature_list::{Kind, Listed, ListedIndex};
    use cadmpeg_ir::design::ops::sketch::Operand;
    use cadmpeg_ir::design::selection::PrincipalEntity;

    let classes = ["CLSID_JMTopologyProxy", "ReferencePlaneObject"];
    let objects = [
        // Base XZ plane (y = 0, normal (0, -1, 0)) -> sketch XAxis on XY frame.
        Object {
            id: 20,
            form: 1,
            flags: 0x2000,
            body: ref_plane_body([0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
        },
        // Listed offset datum plane at x = 40 mm -> Model(Datum).
        Object {
            id: 21,
            form: 1,
            flags: 0x2000,
            body: ref_plane_body([0.04, 0.0, 0.0], [1.0, 0.0, 0.0]),
        },
        // Parallel plane (z = 10 mm) -> rejected.
        Object {
            id: 22,
            form: 1,
            flags: 0x2000,
            body: ref_plane_body([0.0, 0.0, 0.01], [0.0, 0.0, 1.0]),
        },
        // 536-byte proxy (non-extended) to base XZ plane.
        Object {
            id: 100,
            form: 0,
            flags: 0x2000,
            body: slotted_ref_plane_proxy(536, false, 20),
        },
        // 673-byte proxy (extended, bit 31 set) to listed datum 21.
        Object {
            id: 101,
            form: 0,
            flags: 0x2000,
            body: slotted_ref_plane_proxy(673, true, 21),
        },
        // Proxy to parallel plane 22.
        Object {
            id: 102,
            form: 0,
            flags: 0x2000,
            body: slotted_ref_plane_proxy(673, true, 22),
        },
    ];
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map_bytes).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();

    let listed = [
        Listed {
            object: 21,
            kind: Kind::Other("ReferencePlaneObject".to_owned()),
            suppressed: Some(false),
        },
        Listed {
            object: 50,
            kind: Kind::Function(Some("JMProtrusionFunction".to_owned())),
            suppressed: Some(false),
        },
    ];
    let listed_index = ListedIndex::from_listed(&listed);
    let frame = xy_frame([0.0, 0.0, 10.0]);

    let axis_line = super::resolve_ref_plane_line(&cluster, &types, &listed_index, 50, &frame, 100)
        .expect("base XZ plane resolves to XAxis");
    assert_eq!(axis_line.operand, Operand::Frame(PrincipalEntity::XAxis));
    assert!(axis_line.d.abs() < 1e-6);

    let datum_line =
        super::resolve_ref_plane_line(&cluster, &types, &listed_index, 50, &frame, 101)
            .expect("earlier listed datum resolves");
    assert!(matches!(datum_line.operand, Operand::Model(_)));
    assert!((datum_line.d - 40.0).abs() < 1e-6);

    // Parallel plane rejected.
    assert!(
        super::resolve_ref_plane_line(&cluster, &types, &listed_index, 50, &frame, 102).is_none()
    );
    // Datum listed at or after owner rejected.
    assert!(
        super::resolve_ref_plane_line(&cluster, &types, &listed_index, 21, &frame, 101).is_none()
    );
}
