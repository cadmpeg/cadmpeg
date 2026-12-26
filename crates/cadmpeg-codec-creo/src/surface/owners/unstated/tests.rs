// SPDX-License-Identifier: Apache-2.0

use super::{infer, quilt_records};
use crate::surface::{owners::SurfaceOwner, rows};

fn geomlists() -> Vec<u8> {
    b"\xe0\x01frst_geom_ptr\0\x0a\xe0\x01first_quilt_ptr\0\x46".to_vec()
}

fn surfaces(entries: &[(u8, u8, u8, u8)]) -> Vec<u8> {
    let mut bytes = b"\xe0\x00srf_array\0\xf8".to_vec();
    bytes.push(u8::try_from(entries.len()).expect("small array"));
    for &(id, feature, boundary, next) in entries {
        bytes.extend_from_slice(&[0xe3, id, 0x22, feature, 1, boundary, next, 0xe3, 2, 0xe1]);
    }
    bytes
}

fn quilts(first_root: u8, used: u8, second_root: u8, second_feature: u8) -> Vec<u8> {
    let mut bytes = b"\xe0\x00qlt_array\0\xf3\xf8\x02\xf7\x33\xfb\xe3\
\xe0\x01quilt_id\0\x46\xe0\x01data_type\0\x39\xe0\x01attr\0\xf8\x02\x00\x00\
\xe0\x01feat_id\0\x05\xe0\x01first_geom_ptr\0"
        .to_vec();
    bytes.push(first_root);
    bytes.extend_from_slice(b"\xe0\x01used_by_feat_id\0");
    bytes.push(used);
    bytes
        .extend_from_slice(b"\xe0\x01next_quilt_ptr\0\x47\xe0\x00topol_ref_data\0\xe1\xf1\xf7\x33");
    bytes.extend_from_slice(&[
        0xe3,
        71,
        0x39,
        0xea,
        0x80,
        0,
        1,
        0,
        second_feature,
        second_root,
        0xf6,
        0,
        0xe1,
    ]);
    bytes
}

fn owners(bytes: &[u8]) -> Option<Vec<(u32, SurfaceOwner)>> {
    infer(&geomlists(), &[bytes], &rows(bytes), &[]).map(|owners| {
        owners
            .rows
            .into_iter()
            .map(|row| (row.surface_id, row.owner))
            .collect()
    })
}

#[test]
fn single_root_layout_separates_solid_quilt_and_construction_rows() {
    let mut bytes = surfaces(&[
        (10, 4, 0, 11),
        (11, 4, 0, 0),
        (20, 5, 0, 0),
        (30, 6, 1, 0),
        (40, 4, 6, 0),
        (41, 4, 0xf6, 0),
        (42, 4, 8, 0),
    ]);
    bytes.extend(quilts(20, 0xf6, 29, 6));
    assert_eq!(
        owners(&bytes),
        Some(vec![
            (10, SurfaceOwner::Body(10)),
            (11, SurfaceOwner::Body(10)),
            (20, SurfaceOwner::Quilt(70)),
            (30, SurfaceOwner::Quilt(71)),
            (40, SurfaceOwner::Unowned),
            (41, SurfaceOwner::Unowned),
            (42, SurfaceOwner::Unowned),
        ])
    );
    let found = infer(&geomlists(), &[&bytes], &rows(&bytes), &[]).expect("single root");
    assert_eq!(found.solid_root, 10);
    assert!(found.rows.iter().all(|owner| rows(&bytes)
        .iter()
        .any(|row| row.id == owner.surface_id && row.offset == owner.offset)));
    let mut absent_root = geomlists();
    let root_at = b"\xe0\x01frst_geom_ptr\0".len();
    *absent_root.get_mut(root_at).expect("root") = 0;
    assert!(infer(&absent_root, &[&bytes], &rows(&bytes), &[]).is_none());
    let mut stated = geomlists();
    stated.extend_from_slice(b"\xe0\x01n_bodies\0\x02");
    assert!(infer(&stated, &[&bytes], &rows(&bytes), &[]).is_none());
    bytes.extend_from_slice(b"\xe0\x01list_id\0\x46");
    assert_eq!(owners(&bytes), None);
}

#[test]
fn used_quilt_can_name_the_solid_root_only() {
    let mut bytes = surfaces(&[(10, 4, 0, 0), (20, 6, 0, 0)]);
    bytes.extend(quilts(10, 4, 20, 6));
    assert_eq!(
        owners(&bytes),
        Some(vec![
            (10, SurfaceOwner::Body(10)),
            (20, SurfaceOwner::Quilt(71))
        ])
    );
    let mut unrelated = surfaces(&[(10, 4, 0, 0), (20, 6, 0, 0)]);
    unrelated.extend(quilts(19, 4, 20, 6));
    assert_eq!(owners(&unrelated), None);
}

#[test]
fn quilt_roster_requires_its_head_count_and_unique_acyclic_links() {
    let bytes = quilts(20, 0xf6, 30, 6);
    let records = quilt_records(&[&bytes], 70).expect("two linked quilts");
    assert_eq!(
        records
            .iter()
            .map(|quilt| (quilt.id, quilt.root))
            .collect::<Vec<_>>(),
        [(70, 20), (71, 30)]
    );
    assert!(quilt_records(&[&bytes], 71).is_none());
    let mut wrong_count = bytes.clone();
    let count = b"\xe0\x00qlt_array\0\xf3\xf8".len();
    *wrong_count.get_mut(count).expect("count byte") = 3;
    assert!(quilt_records(&[&wrong_count], 70).is_none());
    let mut cycle = bytes.clone();
    let next = cycle.len().checked_sub(2).expect("tail");
    *cycle.get_mut(next).expect("next pointer") = 70;
    assert!(quilt_records(&[&cycle], 70).is_none());
    let mut duplicate = bytes;
    duplicate.extend_from_slice(&[0xe3, 71, 57, 0, 0, 6, 30, 0xf6, 0, 0xe1]);
    assert!(quilt_records(&[&duplicate], 70).is_none());
}

#[test]
fn conflicting_lists_and_incomplete_surface_frames_refuse_inference() {
    let mut overlap = surfaces(&[(10, 4, 0, 0), (20, 5, 0, 21), (21, 6, 0, 0)]);
    overlap.extend(quilts(20, 0xf6, 21, 6));
    assert_eq!(owners(&overlap), None);
    let mut root_in_quilt = surfaces(&[(10, 4, 0, 0)]);
    root_in_quilt.extend(quilts(10, 0xf6, 20, 6));
    assert_eq!(owners(&root_in_quilt), None);
    let mut incomplete = surfaces(&[(10, 4, 0, 0)]);
    *incomplete
        .get_mut(b"\xe0\x00srf_array\0\xf8".len())
        .expect("count") = 2;
    incomplete.extend(quilts(20, 0xf6, 30, 6));
    assert_eq!(owners(&incomplete), None);
    let mut duplicate = surfaces(&[(10, 4, 0, 0), (10, 4, 0, 0)]);
    duplicate.extend(quilts(20, 0xf6, 30, 6));
    assert_eq!(owners(&duplicate), None);
}

#[test]
fn an_open_quilt_list_requires_one_feature_match_for_boundary_one() {
    let mut bytes = surfaces(&[(10, 4, 0, 0), (30, 6, 1, 0), (31, 7, 1, 0)]);
    bytes.extend(quilts(20, 0xf6, 29, 6));
    assert_eq!(
        owners(&bytes),
        Some(vec![
            (10, SurfaceOwner::Body(10)),
            (30, SurfaceOwner::Quilt(71))
        ])
    );
    let mut ambiguous = surfaces(&[(10, 4, 0, 0), (30, 5, 1, 0)]);
    ambiguous.extend(quilts(20, 0xf6, 29, 5));
    assert_eq!(owners(&ambiguous), Some(vec![(10, SurfaceOwner::Body(10))]));
    let mut conflicting = surfaces(&[(10, 4, 0, 0), (20, 5, 0xf6, 0)]);
    conflicting.extend(quilts(20, 0xf6, 29, 6));
    assert_eq!(owners(&conflicting), None);
}

#[test]
fn a_quilt_list_continues_across_active_datum_rows() {
    let mut bytes = surfaces(&[
        (10, 4, 0, 0),
        (20, 5, 0, 111),
        (109, 5, 0, 0),
        (30, 5, 1, 0),
    ]);
    bytes.extend(quilts(20, 0xf6, 109, 6));
    let listed = |datum_next: u8| {
        let datums = rows(&surfaces(&[(111, 5, 1, datum_next)]));
        assert_eq!(datums.len(), 1);
        infer(&geomlists(), &[&bytes], &rows(&bytes), &datums).map(|owners| {
            owners
                .rows
                .into_iter()
                .map(|row| (row.surface_id, row.owner))
                .collect::<Vec<_>>()
        })
    };
    // The second quilt names row 109 too, so a complete bridge is a repeated claim.
    assert_eq!(listed(109), None);
    // A bridge to the solid root contradicts the solid.
    assert_eq!(listed(10), None);
    // A bridge to itself is a cycle.
    assert_eq!(listed(111), None);
    // A datum row that ends the list leaves it open.
    assert_eq!(
        listed(0),
        Some(vec![
            (10, SurfaceOwner::Body(10)),
            (20, SurfaceOwner::Quilt(70)),
            (109, SurfaceOwner::Quilt(71)),
            (30, SurfaceOwner::Quilt(70)),
        ])
    );

    let mut bytes = surfaces(&[
        (10, 4, 0, 0),
        (20, 5, 0, 111),
        (109, 5, 0, 0),
        (30, 5, 1, 0),
    ]);
    bytes.extend(quilts(20, 0xf6, 29, 6));
    let datums = rows(&surfaces(&[(111, 5, 1, 109)]));
    let found = infer(&geomlists(), &[&bytes], &rows(&bytes), &datums).expect("bridged quilt");
    assert_eq!(
        found
            .rows
            .iter()
            .map(|row| (row.surface_id, row.owner))
            .collect::<Vec<_>>(),
        [
            (10, SurfaceOwner::Body(10)),
            (20, SurfaceOwner::Quilt(70)),
            (109, SurfaceOwner::Quilt(70)),
        ]
    );
}

#[test]
fn every_surface_frame_must_be_complete_with_unique_rows() {
    let complete = {
        let mut bytes = surfaces(&[(10, 4, 0, 0), (20, 5, 0, 0)]);
        bytes.extend(quilts(20, 0xf6, 29, 6));
        bytes
    };
    assert!(owners(&complete).is_some());
    let with_second = |frame: &[u8]| {
        let mut bytes = complete.clone();
        bytes.extend_from_slice(frame);
        owners(&bytes)
    };
    assert!(with_second(&surfaces(&[(30, 6, 1, 0)])).is_some());
    // A row that does not parse, a repeated identity, and an uncounted header.
    let mut unread = surfaces(&[(30, 6, 1, 0)]);
    let family = b"\xe0\x00srf_array\0\xf8\x01\xe3\x1e".len();
    *unread.get_mut(family).expect("family byte") = 0x2b;
    assert!(rows(&unread).is_empty());
    assert_eq!(with_second(&unread), None);
    assert_eq!(
        with_second(&surfaces(&[(31, 6, 1, 0), (31, 6, 1, 0)])),
        None
    );
    assert_eq!(with_second(b"\xe0\x00srf_array\0\xe1"), None);
}
