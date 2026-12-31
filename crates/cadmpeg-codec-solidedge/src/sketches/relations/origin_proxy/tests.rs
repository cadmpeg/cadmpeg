// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::unwrap_used)]

use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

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
    use crate::feature_list::{Kind, Listed, ListedIndex};
    use cadmpeg_ir::design::ops::sketch::Operand;
    use cadmpeg_ir::design::selection::{PickTarget, Picks, PrincipalEntity};

    let empty_listed = ListedIndex::from_listed(&[]);
    let classes = [
        "CLSID_JMTopologyProxy",
        "CLSID_JMCoordinateSystem",
        "ReferencePlaneObject",
        "CLSID_JProfile",
    ];
    let csys_axis_proxy =
        |total_len: usize, extended: bool, header_target: u32, slot_target: u32| {
            let mut raw = vec![0_u8; total_len];
            let flags: u32 = if extended { 0x8000_0024 } else { 0x0000_0024 };
            raw[8..12].copy_from_slice(&flags.to_le_bytes());
            let hdr_off = if extended { 20 } else { 16 };
            raw[hdr_off..hdr_off + 5].copy_from_slice(&[0xC8, 0x02, 0x93, 0x43, 0x02]);
            raw[hdr_off + 5..hdr_off + 9].copy_from_slice(&header_target.to_le_bytes());
            for from_end in [176usize, 148usize] {
                let slot = total_len - from_end;
                raw[slot..slot + 4].copy_from_slice(&0x10_u32.to_le_bytes());
                raw[slot + 4..slot + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
                raw[slot + 8..slot + 12].copy_from_slice(&slot_target.to_le_bytes());
            }
            raw[8..].to_vec()
        };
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
        Object {
            id: 105,
            form: 0,
            flags: 0x2000,
            body: slotted_ref_plane_proxy(673, true, 20),
        },
        Object {
            id: 106,
            form: 0,
            flags: 0x2000,
            body: csys_axis_proxy(592, false, 10, 10),
        },
        Object {
            id: 107,
            form: 0,
            flags: 0x2000,
            body: csys_axis_proxy(729, true, 10, 10),
        },
        Object {
            id: 108,
            form: 0,
            flags: 0x2000,
            body: csys_axis_proxy(592, false, 10, 11),
        },
        Object {
            id: 109,
            form: 0,
            flags: 0x2000,
            body: csys_axis_proxy(592, false, 11, 11),
        },
    ];
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map_bytes).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();

    // Sketch on z = 100 mm, origin (0, 0, 100).
    let frame = xy_frame([0.0, 0.0, 100.0]);
    assert!(matches!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 100, 0x40),
        Some(p) if p.u == 0.0 && p.v == 0.0 && matches!(p.operand, Operand::Frame(PrincipalEntity::Origin))
    ));
    // Wrong selector rejected.
    assert!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 100, 0x20).is_none()
    );
    // Shifted CSys (x = 50 mm) does not project to sketch origin.
    assert!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 101, 0x40).is_none()
    );
    // Non-CSys source (CLSID_JProfile) rejected.
    assert!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 102, 0x40).is_none()
    );
    // Perpendicular RefPlane at origin resolves with selector 0x20.
    assert!(matches!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 103, 0x20),
        Some(p) if matches!(p.operand, Operand::Frame(PrincipalEntity::Origin))
    ));
    // Extended slotted RefPlane proxy at origin resolves with selector 0x20.
    assert!(matches!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 105, 0x20),
        Some(p) if matches!(p.operand, Operand::Frame(PrincipalEntity::Origin))
    ));
    // Parallel RefPlane rejected.
    assert!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 104, 0x20).is_none()
    );
    // Slotted CSys axis/origin proxy (0xC8 0x02 0x93 0x43 0x02, selector 0x1) at frame origin.
    assert!(matches!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 106, 0x1),
        Some(p) if p.u == 0.0 && p.v == 0.0 && matches!(p.operand, Operand::Frame(PrincipalEntity::Origin))
    ));
    // Mismatched header vs slot target rejected.
    assert!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 108, 0x1).is_none()
    );
    // Wrong selector for CSys axis/origin proxy rejected.
    assert!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &frame, 106, 0x40).is_none()
    );
    // Shifted sketch frame: unlisted world-origin CSys projects to Model(PrincipalEntity::Origin).
    let shifted_frame = xy_frame([20.0, -5.0, 100.0]);
    let projected =
        super::resolve_origin_point(&cluster, &types, &empty_listed, &shifted_frame, 107, 0x1)
            .unwrap();
    assert!((projected.u - (-20.0)).abs() < 1e-9);
    assert!((projected.v - 5.0).abs() < 1e-9);
    assert!(matches!(
        projected.operand,
        Operand::Model(sel)
            if matches!(
                &sel.picks,
                Picks::Named(picks)
                    if matches!(
                        picks.as_slice(),
                        [pick]
                            if matches!(
                                pick.target,
                                PickTarget::Principal {
                                    entity: PrincipalEntity::Origin,
                                    container: None,
                                }
                            )
                    )
            )
    ));
    // Listed CSys does not map to PrincipalEntity::Origin when off frame origin.
    let listed_csys = [Listed {
        object: 10,
        kind: Kind::Other("CLSID_JMCoordinateSystem".to_owned()),
        suppressed: None,
    }];
    let listed_index = ListedIndex::from_listed(&listed_csys);
    assert!(
        super::resolve_origin_point(&cluster, &types, &listed_index, &shifted_frame, 107, 0x1)
            .is_none()
    );
    // Non-origin CSys does not map to PrincipalEntity::Origin when off frame origin.
    assert!(
        super::resolve_origin_point(&cluster, &types, &empty_listed, &shifted_frame, 109, 0x1)
            .is_none()
    );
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

#[test]
fn resolves_projected_2d_line_and_circle_proxies_and_rejects_malformed() {
    use cadmpeg_ir::design::ops::sketch::Operand;

    let make_proxy = |header: super::ProxyHeader, extended: bool, marker: &[u8], values: &[f64]| {
        let flags: u32 = if extended { 0x8000_0025 } else { 0x0020_0025 };
        let hdr_off = if extended { 20 } else { 16 };
        let mut raw = vec![0_u8; 220];
        raw[8..12].copy_from_slice(&flags.to_le_bytes());
        let [kind, tag, layout] = header;
        raw[hdr_off..hdr_off + 5].copy_from_slice(&[0xC8, kind, 0x93, tag, layout]);
        raw[100..100 + marker.len()].copy_from_slice(marker);
        let mut at = 100 + marker.len();
        for &v in values {
            raw[at..at + 8].copy_from_slice(&v.to_le_bytes());
            at += 8;
        }
        raw[8..].to_vec()
    };

    let mut dup_line = make_proxy(
        super::EDGE_PROXY_HEADER,
        false,
        &super::G2D_LINE_MARKER,
        &[0.0, 0.0, 0.01, 0.0],
    );
    dup_line.extend_from_slice(&super::G2D_LINE_MARKER);
    dup_line.extend_from_slice(&[0_u8; 32]);

    let objects = [
        Object {
            id: 200,
            form: 0,
            flags: 0x2000,
            body: make_proxy(
                super::EDGE_PROXY_HEADER,
                false,
                &super::G2D_LINE_MARKER,
                &[0.01, -0.02, 0.01, 0.02],
            ),
        },
        Object {
            id: 201,
            form: 0,
            flags: 0x2000,
            body: make_proxy(
                super::EDGE_PROXY_HEADER,
                true,
                &super::G2D_CIRCLE_MARKER,
                &[0.03, -0.01, 0.005],
            ),
        },
        Object {
            id: 202,
            form: 0,
            flags: 0x2000,
            body: make_proxy(
                super::EDGE_PROXY_HEADER,
                false,
                &super::G2D_LINE_MARKER,
                &[0.01, 0.01, 0.01, 0.01],
            ),
        },
        Object {
            id: 203,
            form: 0,
            flags: 0x2000,
            body: make_proxy(
                super::EDGE_PROXY_HEADER,
                false,
                &super::G2D_CIRCLE_MARKER,
                &[0.01, 0.01, 0.0],
            ),
        },
        Object {
            id: 204,
            form: 0,
            flags: 0x2000,
            body: make_proxy(
                [0x04, 0x48, 0x00],
                false,
                &super::G2D_LINE_MARKER,
                &[0.01, -0.02, 0.01, 0.02],
            ),
        },
        Object {
            id: 205,
            form: 0,
            flags: 0x2000,
            body: dup_line,
        },
        Object {
            id: 206,
            form: 0,
            flags: 0x2000,
            body: make_proxy(
                super::PIERCE_PROXY_HEADER,
                false,
                &super::G2D_POINT_MARKER,
                &[0.0035, 0.0],
            ),
        },
    ];
    let classes = ["CLSID_JMTopologyProxy"];
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map_bytes).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();
    let frame = xy_frame([0.0, 0.0, 5.0]);

    // Line keypoints: start, end, midpoint.
    let mid =
        super::resolve_projected_point(&cluster, &types, &frame, 200, super::super::SEL_MIDPOINT)
            .expect("line midpoint");
    assert!((mid.u - 10.0).abs() < 1e-9 && mid.v.abs() < 1e-9);
    assert!(matches!(mid.operand, Operand::Model(_)));

    let start =
        super::resolve_projected_point(&cluster, &types, &frame, 200, super::super::SEL_START)
            .expect("line start");
    assert!((start.u - 10.0).abs() < 1e-9 && (start.v + 20.0).abs() < 1e-9);

    let end = super::resolve_projected_point(&cluster, &types, &frame, 200, super::super::SEL_END)
        .expect("line end");
    assert!((end.u - 10.0).abs() < 1e-9 && (end.v - 20.0).abs() < 1e-9);
    assert!(super::resolve_projected_point(
        &cluster,
        &types,
        &frame,
        200,
        super::super::SEL_CENTER
    )
    .is_none());

    // Line distance helper.
    let line = super::resolve_projected_line(&cluster, &types, &frame, 200).expect("line");
    assert!((line.signed_distance((20.0, 5.0)).abs() - 10.0).abs() < 1e-9);
    assert!(line.line_parallel((0.0, 0.0), (0.0, 10.0)));
    assert!(!line.line_parallel((0.0, 0.0), (10.0, 0.0)));

    // Circle center (extended header).
    let center =
        super::resolve_projected_point(&cluster, &types, &frame, 201, super::super::SEL_CENTER)
            .expect("circle center");
    assert!((center.u - 30.0).abs() < 1e-9 && (center.v + 10.0).abs() < 1e-9);
    assert!(super::resolve_projected_point(
        &cluster,
        &types,
        &frame,
        201,
        super::super::SEL_MIDPOINT
    )
    .is_none());
    assert!(super::resolve_projected_line(&cluster, &types, &frame, 201).is_none());

    // Degenerate line, zero radius circle, wrong header, duplicate marker rejected.
    for bad in [202, 203, 204, 205] {
        assert!(super::resolve_projected_point(
            &cluster,
            &types,
            &frame,
            bad,
            super::super::SEL_MIDPOINT
        )
        .is_none());
        assert!(super::resolve_projected_line(&cluster, &types, &frame, bad).is_none());
    }

    // Pierce-point proxy (selector 0x40).
    let pierce =
        super::resolve_projected_point(&cluster, &types, &frame, 206, super::SEL_CSYS_ORIGIN)
            .expect("pierce point");
    assert!((pierce.u - 3.5).abs() < 1e-9 && pierce.v.abs() < 1e-9);
    assert!(matches!(pierce.operand, Operand::Model(_)));
    assert!(super::resolve_projected_point(
        &cluster,
        &types,
        &frame,
        206,
        super::super::SEL_MIDPOINT
    )
    .is_none());
    assert!(super::resolve_projected_line(&cluster, &types, &frame, 206).is_none());
}

#[test]
fn ref_plane_origin_proxies_resolve_for_every_variant_with_the_high_bit() {
    use crate::feature_list::ListedIndex;

    let plane = Object {
        id: 20,
        form: 1,
        flags: 0x2000,
        body: ref_plane_body([0.0, 0.0, 0.0], [0.0, -1.0, 0.0]),
    };
    let variants = [
        (100, 0x80, true),
        (101, 0x8F, true),
        (102, 0x93, true),
        (103, 0x02, false),
    ];
    let mut objects = vec![plane];
    objects.extend(variants.map(|(id, variant, _)| Object {
        id,
        form: 0,
        flags: 0x2000,
        body: proxy_body([0xC8, 0x04, variant, 0x48, 0x00], 368, 396, 20),
    }));
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let classes = ["CLSID_JMTopologyProxy", "ReferencePlaneObject"];
    let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();
    let listed = ListedIndex::from_listed(&[]);
    let frame = xy_frame([0.0, 0.0, 100.0]);
    for (id, variant, resolves) in variants {
        assert_eq!(
            super::resolve_origin_point(&cluster, &types, &listed, &frame, id, 0x20).is_some(),
            resolves,
            "variant {variant:#04x}"
        );
    }
}

#[test]
fn source_slots_are_found_at_each_tail_length() {
    let whole = [vec![0_u8; 8], slotted_ref_plane_proxy(536, false, 20)].concat();
    for (tail, source) in [
        (176, Some(20)),
        (172, Some(20)),
        (164, Some(20)),
        (160, Some(20)),
        (150, None),
    ] {
        let bytes = &whole[..whole.len() - (176 - tail)];
        assert_eq!(super::ref_plane_source_id(bytes), source, "tail {tail}");
    }
    let mut unequal = whole;
    unequal[536 - 148 + 8] = 21;
    assert_eq!(super::ref_plane_source_id(&unequal), None);
}

#[test]
fn resolves_projected_2d_arc_and_offset_headers_and_rejects_invalid() {
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;
    use std::f64::consts::{FRAC_PI_2, PI};

    let make_arc_proxy = |header: super::ProxyHeader,
                          extended: bool,
                          center_r: [f64; 3],
                          dir: u8,
                          start: f64,
                          end: f64| {
        let flags: u32 = if extended { 0x8000_0025 } else { 0x0020_0025 };
        let hdr_off = if extended { 20 } else { 16 };
        let mut raw = vec![0_u8; 220];
        raw[8..12].copy_from_slice(&flags.to_le_bytes());
        raw[hdr_off..hdr_off + 5].copy_from_slice(&header_bytes(header, 0x93));
        raw[100..100 + super::G2D_ARC_MARKER.len()].copy_from_slice(&super::G2D_ARC_MARKER);
        let mut at = 100 + super::G2D_ARC_MARKER.len();
        for v in center_r {
            raw[at..at + 8].copy_from_slice(&v.to_le_bytes());
            at += 8;
        }
        raw[at] = dir;
        at += 1;
        for v in [start, end] {
            raw[at..at + 8].copy_from_slice(&v.to_le_bytes());
            at += 8;
        }
        raw[8..].to_vec()
    };

    let make_line_proxy = |header: super::ProxyHeader, vals: [f64; 4]| {
        let mut raw = vec![0_u8; 220];
        raw[16..21].copy_from_slice(&header_bytes(header, 0x93));
        raw[100..100 + super::G2D_LINE_MARKER.len()].copy_from_slice(&super::G2D_LINE_MARKER);
        let mut at = 100 + super::G2D_LINE_MARKER.len();
        for v in vals {
            raw[at..at + 8].copy_from_slice(&v.to_le_bytes());
            at += 8;
        }
        raw[8..].to_vec()
    };

    let mut dup_arc = make_arc_proxy(
        super::PROFILE_PROXY_HEADER,
        false,
        [0.0, 0.0, 0.005],
        0,
        3.0 * FRAC_PI_2,
        FRAC_PI_2,
    );
    dup_arc.extend_from_slice(&super::G2D_ARC_MARKER);
    dup_arc.extend_from_slice(&[0_u8; 41]);

    let objects = [
        // CW arc on profile proxy header (0xC8 0x04 0x93 0x49 0x02).
        Object {
            id: 300,
            form: 0,
            flags: 0x2000,
            body: make_arc_proxy(
                super::PROFILE_PROXY_HEADER,
                false,
                [0.01, 0.02, 0.005],
                0,
                3.0 * FRAC_PI_2,
                FRAC_PI_2,
            ),
        },
        // Alt edge proxy header (0xC8 0x02 0x93 0x47 0x02) carrying a line.
        Object {
            id: 301,
            form: 0,
            flags: 0x2000,
            body: make_line_proxy(super::EDGE_PROXY_ALT_HEADER, [0.0, 0.0, 0.02, 0.0]),
        },
        // Invalid direction byte (2).
        Object {
            id: 302,
            form: 0,
            flags: 0x2000,
            body: make_arc_proxy(
                super::PROFILE_PROXY_HEADER,
                false,
                [0.0, 0.0, 0.005],
                2,
                0.0,
                PI,
            ),
        },
        // Zero radius.
        Object {
            id: 303,
            form: 0,
            flags: 0x2000,
            body: make_arc_proxy(
                super::PROFILE_PROXY_HEADER,
                false,
                [0.0, 0.0, 0.0],
                1,
                0.0,
                PI,
            ),
        },
        // Duplicate arc marker.
        Object {
            id: 304,
            form: 0,
            flags: 0x2000,
            body: dup_arc,
        },
        // Reference-plane header carrying a line marker.
        Object {
            id: 305,
            form: 0,
            flags: 0x2000,
            body: make_line_proxy(super::REF_PLANE_PROXY_HEADER, [0.0, 0.0, 0.02, 0.0]),
        },
    ];
    let classes = ["CLSID_JMTopologyProxy"];
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
    let map = SpaceMap::parse(&map_bytes).unwrap();
    let maps = [(0, map)];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();
    let frame = xy_frame([0.0, 0.0, 0.0]);

    let arc = super::resolve_projected_curve(&cluster, &types, &frame, 300).expect("arc curve");
    match arc.curve {
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => {
            assert!((center.get().u - 10.0).abs() < 1e-9);
            assert!((center.get().v - 20.0).abs() < 1e-9);
            assert!((radius.get() - 5.0).abs() < 1e-9);
            assert!((start.get() - FRAC_PI_2).abs() < 1e-9);
            assert!((end.get() - 3.0 * FRAC_PI_2).abs() < 1e-9);
        }
        other => panic!("expected arc, got {other:?}"),
    }

    for id in [301, 305] {
        let line = super::resolve_projected_curve(&cluster, &types, &frame, id).expect("line");
        assert!(matches!(line.curve, PlanarCurve::Line { .. }));
        assert!(super::resolve_projected_line(&cluster, &types, &frame, id).is_none());
    }

    // Negative controls.
    for bad in [302, 303, 304] {
        assert!(
            super::resolve_projected_curve(&cluster, &types, &frame, bad).is_none(),
            "expected proxy {bad} to be rejected"
        );
    }
}

fn header_bytes([kind, tag, layout]: super::ProxyHeader, variant: u8) -> [u8; 5] {
    [0xC8, kind, variant, tag, layout]
}

#[test]
fn an_older_variant_gives_only_the_embedded_curve_of_a_known_tag() {
    let headers = [
        super::EDGE_PROXY_HEADER,
        super::EDGE_PROXY_ALT_HEADER,
        super::CSYS_AXIS_PROXY_HEADER,
        super::PROFILE_PROXY_HEADER,
        super::PROFILE_SET_PROXY_HEADER,
    ];
    let headers = headers.into_iter().chain([
        [0x02, 0x46, 0x02],
        [0x02, 0x42, 0x00],
        [0x02, 0x42, 0xFF],
        [0x04, 0x49, 0x00],
        [0x04, 0x48, 0x00],
        [0x04, 0x48, 0x01],
        [0x04, 0x48, 0x02],
        [0x04, 0x48, 0x03],
        [0x0B, 0x07, 0x00],
    ]);
    let variants = [(0x80, true), (0x8F, true), (0x93, true), (0x02, false)];
    let cases: Vec<_> = headers
        .flat_map(|header| variants.map(|(variant, resolves)| (header, variant, resolves)))
        .zip(400_u32..)
        .collect();
    let objects: Vec<_> = cases
        .iter()
        .map(|&((header, variant, _), id)| {
            let mut raw = vec![0_u8; 220];
            raw[16..21].copy_from_slice(&header_bytes(header, variant));
            let marker = 100..100 + super::G2D_LINE_MARKER.len();
            let end = marker.end + 16;
            raw[marker].copy_from_slice(&super::G2D_LINE_MARKER);
            raw[end..end + 8].copy_from_slice(&0.02_f64.to_le_bytes());
            Object {
                id,
                form: 0,
                flags: 0x2000,
                body: raw[8..].to_vec(),
            }
        })
        .collect();
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&["CLSID_JMTopologyProxy"], &[])).unwrap();
    let frame = xy_frame([0.0, 0.0, 0.0]);
    for ((header, variant, resolves), id) in cases {
        assert_eq!(
            super::resolve_projected_curve(&cluster, &types, &frame, id).is_some(),
            resolves || header != [0x02, 0x42, 0x00],
            "header {header:?}, variant {variant:#04x}"
        );
        if header == super::PROFILE_SET_PROXY_HEADER {
            assert_eq!(
                super::resolve_projected_point(
                    &cluster,
                    &types,
                    &frame,
                    id,
                    super::super::SEL_START
                )
                .is_some(),
                resolves,
                "projected point header {header:?}, variant {variant:#04x}"
            );
            assert_eq!(
                super::resolve_projected_line(&cluster, &types, &frame, id).is_some(),
                resolves,
                "projected line header {header:?}, variant {variant:#04x}"
            );
        }
    }
}

#[test]
fn resolves_profile_set_point_proxies_under_csys_header() {
    use cadmpeg_ir::design::ops::sketch::Operand;
    use cadmpeg_ir::design::selection::{PickTarget, Picks};

    let build_proxy = |total_len: usize,
                       extended: bool,
                       set_id: u32,
                       profile_a: u32,
                       profile_b: u32,
                       extra_line: bool| {
        let mut raw = vec![0_u8; total_len];
        let flags: u32 = if extended { 0x8000_4085 } else { 0x0000_4085 };
        raw[8..12].copy_from_slice(&flags.to_le_bytes());
        let hdr_off = if extended { 20 } else { 16 };
        raw[hdr_off..hdr_off + 5].copy_from_slice(&[0xC8, 0x06, 0x93, 0xC0, 0x02]);
        raw[hdr_off + 5..hdr_off + 9].copy_from_slice(&set_id.to_le_bytes());
        let marker = 95..95 + super::G2D_POINT_MARKER.len();
        raw[marker.clone()].copy_from_slice(&super::G2D_POINT_MARKER);
        raw[marker.end..marker.end + 8].copy_from_slice(&0.0425_f64.to_le_bytes());
        raw[marker.end + 8..marker.end + 16].copy_from_slice(&0.085_f64.to_le_bytes());
        if extra_line {
            let line_at = 160..160 + super::G2D_LINE_MARKER.len();
            raw[line_at].copy_from_slice(&super::G2D_LINE_MARKER);
        }
        for (from_end, profile_id) in [(176usize, profile_a), (148usize, profile_b)] {
            let slot = total_len - from_end;
            raw[slot..slot + 4].copy_from_slice(&0x10_u32.to_le_bytes());
            raw[slot + 4..slot + 8].copy_from_slice(&0x8000_0000_u32.to_le_bytes());
            raw[slot + 8..slot + 12].copy_from_slice(&profile_id.to_le_bytes());
        }
        raw[8..].to_vec()
    };

    let classes = [
        "CLSID_JMTopologyProxy",
        "CLSID_JProfileSet",
        "CLSID_JProfile",
    ];
    let objects = [
        Object {
            id: 50,
            form: 1,
            flags: 0x2000,
            body: vec![0; 16],
        },
        Object {
            id: 60,
            form: 2,
            flags: 0x2000,
            body: vec![0; 16],
        },
        Object {
            id: 61,
            form: 2,
            flags: 0x2000,
            body: vec![0; 16],
        },
        Object {
            id: 500,
            form: 0,
            flags: 0x2000,
            body: build_proxy(552, false, 50, 60, 60, false),
        },
        Object {
            id: 501,
            form: 0,
            flags: 0x2000,
            body: build_proxy(689, true, 50, 60, 60, false),
        },
        // Wrong header target (profile instead of profile set).
        Object {
            id: 502,
            form: 0,
            flags: 0x2000,
            body: build_proxy(552, false, 60, 60, 60, false),
        },
        // Mismatched duplicated profile slots.
        Object {
            id: 503,
            form: 0,
            flags: 0x2000,
            body: build_proxy(552, false, 50, 60, 61, false),
        },
        // Conflicting line marker alongside point marker.
        Object {
            id: 504,
            form: 0,
            flags: 0x2000,
            body: build_proxy(552, false, 50, 60, 60, true),
        },
    ];
    let (cluster_bytes, map_bytes) = cluster_and_map(&objects);
    let maps = [(0, SpaceMap::parse(&map_bytes).unwrap())];
    let cluster = Cluster::parse_many(&cluster_bytes, &maps).unwrap();
    let types = TypeTable::parse(&type_table(&classes, &[])).unwrap();
    let frame = xy_frame([0.0, 0.0, 0.0]);

    for id in [500, 501] {
        let resolved =
            super::resolve_projected_point(&cluster, &types, &frame, id, super::SEL_CSYS_ORIGIN)
                .expect("profile-set point proxy should resolve");
        assert!((resolved.u - 42.5).abs() < 1e-9);
        assert!((resolved.v - 85.0).abs() < 1e-9);
        let Operand::Model(sel) = resolved.operand else {
            panic!("expected Model operand");
        };
        let Picks::Named(members) = sel.picks else {
            panic!("expected Named picks");
        };
        let pick = members.as_slice().iter().next().unwrap();
        assert!(matches!(pick.target, PickTarget::Native { .. }));
        let pt = pick.witness.as_ref().unwrap().point.unwrap().get();
        assert!((pt.x - 42.5).abs() < 1e-9);
        assert!((pt.y - 85.0).abs() < 1e-9);
        assert!(pt.z.abs() < 1e-9);
    }

    assert!(
        super::resolve_projected_point(&cluster, &types, &frame, 500, super::super::SEL_START)
            .is_none()
    );
    for id in [502, 503, 504] {
        assert!(
            super::resolve_projected_point(&cluster, &types, &frame, id, super::SEL_CSYS_ORIGIN)
                .is_none(),
            "proxy {id} should be rejected"
        );
    }
}
