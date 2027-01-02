// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::decode::feature_record::FeatureRecord;
use crate::decode::operation::ChamferSize;
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::report::decode::{Coverage, CoverageKey};
use cadmpeg_ir::scalar::PositiveLength;

fn feature(id: u32) -> FeatureId {
    FeatureId::mint(format!("{FEATURE}{id}")).expect("feature")
}

fn order() -> Order {
    Order::from([(feature(4), 0), (feature(7), 1)])
}

fn named(id: u32) -> Edges {
    Edges::Input {
        entities: vec![(feature(4), id)],
    }
}

fn length(value: f64) -> Option<PositiveLength> {
    PositiveLength::new(value)
}

/// Settles a blend 7 after a feature 4, with an earlier edge and size.
fn settled(scan: &ContainerScan<'_>, chamfer: bool) -> (Vec<FeatureRecord>, Vec<LossNote>) {
    settled_in(scan, &CadIr::empty(), chamfer)
}

fn settled_in(
    scan: &ContainerScan<'_>,
    ir: &CadIr,
    chamfer: bool,
) -> (Vec<FeatureRecord>, Vec<LossNote>) {
    let edges = Edges::Current {
        entities: vec![EdgeId::mint("creo:visibgeom:edge#99").expect("edge")],
        native: "creo:allfeatur:edgs_affected#7:99".to_owned(),
    };
    let operation = if chamfer {
        Operation::Chamfer(Chamfer {
            edges,
            size: length(99.0).map(ChamferSize::Distance),
            reference: Faces::Unread,
        })
    } else {
        Operation::Round(Round {
            edges,
            radius: length(99.0),
        })
    };
    let mut carriers = SourceUnitCarriers::new(None);
    carriers.admit_feature(FeatureRecord::new(feature(4), Operation::StoredGeometry));
    carriers.admit_feature(FeatureRecord::new(feature(7), operation));
    let losses = settle(scan, ir, &mut carriers).expect("settle");
    (carriers.features().to_vec(), losses)
}

fn parts(records: &[FeatureRecord]) -> (&Edges, Option<PositiveLength>) {
    match &records.last().expect("blend").operation {
        Operation::Round(round) => (&round.edges, round.radius),
        Operation::Chamfer(chamfer) => (
            &chamfer.edges,
            chamfer.size.map(|size| match size {
                ChamferSize::Distance(distance) => distance,
                size => panic!("one distance: {size:?}"),
            }),
        ),
        _ => panic!("blend"),
    }
}

fn codes(losses: &[LossNote]) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    losses.iter().map(|loss| loss.code.clone()).collect()
}

fn counts<const N: usize>(
    scan: &ContainerScan<'_>,
    records: &[FeatureRecord],
    keys: [CoverageKey; N],
) -> [usize; N] {
    let mut coverage = Coverage::default();
    crate::decode::build::coverage::collect_feature_coverage(
        scan,
        &cadmpeg_ir::document::CadIr::empty(),
        records,
        0,
        &mut coverage,
        &mut Vec::new(),
    );
    keys.map(|key| coverage.get(key.as_str()).copied().unwrap_or(0))
}

#[test]
fn input_reference_requires_one_topology_row_and_an_earlier_owner() {
    let mut scan = crate::test_support::empty_container_scan();
    let row = crate::test_support::curve_topology_row(12, 4, [20, 21]);
    scan.curves.topology_rows.push(row.clone());
    let edges = |scan: &ContainerScan<'_>, holder, id| input_edges(scan, &order(), &holder, &[id]);
    assert_eq!(edges(&scan, feature(7), 12), Some(named(12)));
    assert_eq!(edges(&scan, feature(4), 12), None);
    assert_eq!(edges(&scan, feature(7), 13), None);
    scan.curves.topology_rows.clear();
    scan.curves.nonvisible_topology_rows.push(row.clone());
    assert_eq!(edges(&scan, feature(7), 12), Some(named(12)));
    scan.curves.topology_rows.push(row);
    assert_eq!(edges(&scan, feature(7), 12), None);
}

#[test]
fn an_input_reference_can_name_the_labelled_first_row_of_a_curve_array() {
    let mut scan = crate::test_support::empty_container_scan();
    let labelled = |feature_id| crate::curve::CurvePrototype {
        id: 12,
        type_byte: 0,
        feature_id,
        directions: None,
        offset: 0,
    };
    let edges = |scan: &ContainerScan<'_>| input_edges(scan, &order(), &feature(7), &[12]);
    scan.curves.nonvisible_prototypes.push(labelled(Some(4)));
    assert_eq!(edges(&scan), Some(named(12)));

    scan.curves
        .topology_rows
        .push(crate::test_support::curve_topology_row(12, 4, [20, 21]));
    assert_eq!(edges(&scan), None);

    scan.curves.topology_rows.clear();
    scan.curves.nonvisible_prototypes = vec![labelled(None)];
    assert_eq!(edges(&scan), None);
}

fn sized(chamfer: bool, conflict: bool, scan: &mut ContainerScan<'_>) {
    let prototype = b"\xe3\xe0\x01type\0\x08\xe0\x01dim_type\0\x03\xe0\x01feat_id\0\x07\xe0\x01attr_arr\0\xf8\x00\xe0\x00dim_dat_ptr\0\xe3\xe0\x02value\0\x2f\x14\x00";
    let tail = if conflict {
        b"\x2f\x18\x00"
    } else {
        b"\x2f\x14\x00"
    };
    let mut prototype = prototype.to_vec();
    let kind = if chamfer { 9 } else { 3 };
    let label = b"\xe0\x01dim_type\0";
    let at = cadmpeg_core::bytes::find(&prototype, label).expect("kind");
    *prototype.get_mut(at + label.len()).expect("kind slot") = kind;
    let later = [b"\xe3\x08".as_slice(), &[kind, 7, 0xe3], tail].concat();
    let bytes = crate::test_support::dim_array(
        b"",
        &[
            crate::test_support::DimSlot::Prototype(&prototype),
            crate::test_support::DimSlot::Later(&later),
        ],
    )
    .0;
    scan.features.dimensions = dimensions::dimensions(&bytes);
}

#[test]
fn a_blend_with_input_edges_and_a_size_counts_as_complete() {
    use crate::coverage as key;
    let mut scan = blend_scan(None, BOUNDARIES);
    sized(false, false, &mut scan);
    let (records, losses) = settled(&scan, false);
    assert_eq!(parts(&records), (&named(12), length(99.0)));
    assert_eq!(
        codes(&losses),
        [CreoLossCode::FeatureBlendEdgesInferred.kind()]
    );
    assert_eq!(
        counts(
            &scan,
            &records,
            [
                key::TRANSFERRED_FILLET_FEATURE_COUNT,
                key::TRANSFERRED_UNRESOLVED_FILLET_EDGE_SELECTION_FEATURE_COUNT,
                key::TRANSFERRED_INCOMPLETE_FILLET_FEATURE_COUNT,
            ]
        ),
        [1, 0, 0]
    );
}

#[test]
fn a_conflicting_stored_size_clears_the_measured_size_before_coverage() {
    use crate::coverage as key;
    let mut scan = blend_scan(Some(12), BOUNDARIES);
    sized(true, true, &mut scan);
    let third = scan.features.dimensions[0];
    scan.features.dimensions.push(third);
    let (records, losses) = settled(&scan, true);
    assert_eq!(parts(&records), (&named(12), None));
    assert_eq!(
        codes(&losses),
        [CreoLossCode::FeatureBlendSizeUnresolved.kind()]
    );
    assert_eq!(losses[0].entity.as_deref(), Some("creo:model:feature#7"));
    assert_eq!(
        counts(
            &scan,
            &records,
            [
                key::TRANSFERRED_UNRESOLVED_CHAMFER_EDGE_SELECTION_FEATURE_COUNT,
                key::TRANSFERRED_UNRESOLVED_CHAMFER_SPEC_FEATURE_COUNT,
                key::TRANSFERRED_INCOMPLETE_CHAMFER_FEATURE_COUNT,
            ]
        ),
        [0, 1, 1]
    );

    let mut scan = blend_scan(Some(12), BOUNDARIES);
    sized(false, true, &mut scan);
    let (records, losses) = settled(&scan, false);
    assert_eq!(parts(&records), (&named(12), None));
    assert_eq!(
        codes(&losses),
        [CreoLossCode::FeatureBlendSizeUnresolved.kind()]
    );
    assert_eq!(losses[0].entity.as_deref(), Some("creo:model:feature#7"));
}

#[test]
fn a_stored_chamfer_distance_charges_its_scheme_assumption() {
    let mut scan = blend_scan(Some(12), BOUNDARIES);
    sized(true, false, &mut scan);
    let (records, losses) = settled(&scan, true);
    assert_eq!(parts(&records), (&named(12), length(99.0)));
    assert_eq!(
        codes(&losses),
        [CreoLossCode::FeatureChamferDistanceAssumed.kind()]
    );
}

/// Face 10 is z = 0, face 11 is x = 0, and the edge 12 between them runs
/// along y. The chamfer face 30 cuts 1 off face 10 and 2 off face 11.
fn cut_edge(faces: &[u32]) -> (ContainerScan<'static>, CadIr) {
    use crate::test_support::{model_surface, plane_geometry, surface_row};
    let mut scan = blend_scan(Some(12), BOUNDARIES);
    let mut ir = CadIr::empty();
    for (id, owner, origin, normal) in [
        (10, 4, [0.0; 3], [0.0, 0.0, 1.0]),
        (11, 4, [0.0; 3], [1.0, 0.0, 0.0]),
        (
            30,
            7,
            [1.0, 5.0, 0.0],
            [0.8_f64.sqrt(), 0.0, 0.2_f64.sqrt()],
        ),
    ] {
        let kind = crate::surface::SurfaceKind::Plane;
        scan.surfaces.rows.push(surface_row(id, kind, owner, 0));
        if faces.contains(&id) {
            let plane = plane_geometry(origin, normal, [0.0, 1.0, 0.0]);
            ir.geometry.surfaces.push(model_surface(id, plane));
        }
    }
    (scan, ir)
}

fn stored(scan: &mut ContainerScan<'_>, values: [(u32, f64); 2]) {
    scan.features.dimensions = values
        .map(|(dim_type, value)| dimensions::ModelDimension {
            offset: 0,
            dim_type,
            feature_id: Some(7),
            value: Some(value),
        })
        .to_vec();
}

fn reference(records: &[FeatureRecord]) -> (&Faces, bool) {
    match &records.last().expect("chamfer").operation {
        Operation::Chamfer(chamfer) => (&chamfer.reference, chamfer.size.is_some()),
        _ => panic!("chamfer"),
    }
}

#[test]
fn the_finished_planes_name_the_face_of_the_first_chamfer_value() {
    let on = |face| Faces::Input {
        entities: vec![(feature(4), face)],
    };
    let steep = 2.0_f64.atan().to_degrees();
    for (values, face) in [
        ([(9, 1.0), (9, 2.0)], 10),
        ([(9, 2.0), (9, 1.0)], 11),
        ([(9, 1.0), (21, steep)], 10),
        ([(9, 2.0), (21, 90.0 - steep)], 11),
    ] {
        let (mut scan, ir) = cut_edge(&[10, 11, 30]);
        stored(&mut scan, values);
        let (records, losses) = settled_in(&scan, &ir, true);
        assert_eq!(reference(&records), (&on(face), true), "{values:?}");
        assert_eq!(
            codes(&losses),
            [CreoLossCode::FeatureChamferReferenceInferred.kind()]
        );
        assert_eq!(losses[0].entity.as_deref(), Some("creo:model:feature#7"));
    }
}

#[test]
fn the_boundary_comparison_names_the_faces_of_a_labelled_first_edge() {
    let (mut scan, ir) = cut_edge(&[10, 11, 30]);
    stored(&mut scan, [(9, 2.0), (9, 1.0)]);
    scan.curves.topology_rows.clear();
    scan.curves
        .nonvisible_prototypes
        .push(crate::curve::CurvePrototype {
            id: 12,
            type_byte: 0,
            feature_id: Some(4),
            directions: None,
            offset: 0,
        });
    let on_eleven = Faces::Input {
        entities: vec![(feature(4), 11)],
    };
    let (records, _) = settled_in(&scan, &ir, true);
    assert_eq!(reference(&records), (&on_eleven, true));

    // The row of the edge names another face than the comparison.
    scan.curves.nonvisible_prototypes.clear();
    scan.curves
        .topology_rows
        .push(crate::test_support::curve_topology_row(12, 4, [10, 15]));
    let (records, losses) = settled_in(&scan, &ir, true);
    assert_eq!(reference(&records), (&Faces::Unread, true));
    assert_eq!(
        codes(&losses),
        [CreoLossCode::FeatureChamferReferenceUnread.kind()]
    );
}

#[test]
fn an_unread_plane_keeps_the_chamfer_values_without_a_face() {
    for faces in [[10, 11].as_slice(), &[10, 30], &[]] {
        let (mut scan, ir) = cut_edge(faces);
        stored(&mut scan, [(9, 1.0), (9, 2.0)]);
        let (records, losses) = settled_in(&scan, &ir, true);
        assert_eq!(reference(&records), (&Faces::Unread, true));
        assert_eq!(
            codes(&losses),
            [CreoLossCode::FeatureChamferReferenceUnread.kind()]
        );
        assert_eq!(losses[0].entity.as_deref(), Some("creo:model:feature#7"));
    }
}

#[test]
fn a_face_on_both_sides_of_the_chamfered_edges_is_no_reference() {
    use crate::test_support::{model_surface, plane_geometry, surface_row};
    let (mut scan, mut ir) = cut_edge(&[10, 11, 30]);
    stored(&mut scan, [(9, 1.0), (9, 2.0)]);
    // Edge 14 lies between face 15, x = 20, and face 10, with 2 off face 10.
    let kind = crate::surface::SurfaceKind::Plane;
    for (id, owner, origin, normal) in [
        (15, 4, [20.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        (
            31,
            7,
            [18.0, 0.0, 0.0],
            [0.2_f64.sqrt(), 0.0, -0.8_f64.sqrt()],
        ),
    ] {
        scan.surfaces.rows.push(surface_row(id, kind, owner, 0));
        let plane = plane_geometry(origin, normal, [0.0, 1.0, 0.0]);
        ir.geometry.surfaces.push(model_surface(id, plane));
    }
    scan.curves
        .topology_rows
        .push(crate::test_support::curve_topology_row(14, 4, [15, 10]));
    let edges = Edges::Input {
        entities: vec![(feature(4), 12), (feature(4), 14)],
    };
    let size = dimensions::chamfer_size(&scan.features.dimensions, 7);
    let carriers = SourceUnitCarriers::new(None);
    let side = |edges| {
        let planes = std::collections::BTreeMap::new();
        chamfer::Finished {
            scan: &scan,
            ir: &ir,
            carriers: &carriers,
            local_planes: &planes,
        }
        .reference_side(7, edges, &ReplacedEdges::new(), size)
    };
    assert_eq!(side(&edges), ReferenceSide::Unread);
    let only = Edges::Input {
        entities: vec![(feature(4), 14)],
    };
    assert_eq!(
        side(&only),
        ReferenceSide::Faces(Faces::Input {
            entities: vec![(feature(4), 15)]
        })
    );
}

#[test]
fn an_edge_that_the_chamfer_does_not_cut_keeps_the_values_without_a_face() {
    use crate::test_support::{curve_topology_row, model_surface, plane_geometry, surface_row};
    // Against face 10, the plane y = 0 meets the chamfer across its run, x = 1
    // meets it on its rim, and x = -4 meets it at another setback.
    for (origin, normal, u_axis) in [
        ([0.0; 3], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ([1.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
        ([-4.0, 0.0, 0.0], [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]),
    ] {
        let (mut scan, mut ir) = cut_edge(&[10, 11, 30]);
        let kind = crate::surface::SurfaceKind::Plane;
        scan.surfaces.rows.push(surface_row(15, kind, 4, 0));
        let plane = plane_geometry(origin, normal, u_axis);
        ir.geometry.surfaces.push(model_surface(15, plane));
        scan.curves
            .topology_rows
            .push(curve_topology_row(14, 4, [10, 15]));
        stored(&mut scan, [(9, 1.0), (9, 2.0)]);
        let size = dimensions::chamfer_size(&scan.features.dimensions, 7);
        let side = chamfer::Finished {
            scan: &scan,
            ir: &ir,
            carriers: &SourceUnitCarriers::new(None),
            local_planes: &std::collections::BTreeMap::new(),
        }
        .reference_side(
            7,
            &Edges::Input {
                entities: vec![(feature(4), 12), (feature(4), 14)],
            },
            &ReplacedEdges::new(),
            size,
        );
        assert_eq!(side, ReferenceSide::Unread, "{origin:?}");
    }
}

#[test]
fn finished_planes_that_contradict_both_chamfer_values_withhold_the_size() {
    let (mut scan, ir) = cut_edge(&[10, 11, 30]);
    stored(&mut scan, [(9, 1.0), (9, 3.0)]);
    let (records, losses) = settled_in(&scan, &ir, true);
    assert_eq!(reference(&records), (&Faces::Unread, false));
    assert_eq!(
        codes(&losses),
        [CreoLossCode::FeatureBlendSizeUnresolved.kind()]
    );
}

#[test]
fn stored_reference_walk_uses_normalized_nd_section_names() {
    let labelled = b"\xe0\x00edge_refs\0\xf8\x01\xf7\x44\xfb\xe2\xf7\x45\x0c\x01\xe1";
    let payload = [b"\x07\x90\x01\xe3\xf6\x83\x91\xe1".as_slice(), labelled].concat();
    let bytes = crate::test_support::build_prt("test", &[("ND:0:AllFeatur:1", payload)]);
    let mut scan = crate::container::scan_bytes_ok(bytes);
    let section = scan
        .framing
        .sections
        .iter()
        .find(|section| section.name() == "AllFeatur")
        .expect("normalized section");
    let region = section_region(&scan.framing.data, section).expect("section bytes");
    scan.features.rows = crate::feature::rows::rows(
        region,
        &std::collections::BTreeSet::from([7]),
        section.offset(),
    );
    assert_eq!(stored_edges(&scan, 7), Some((Some(vec![12]), None)));
    assert_eq!(stored_edges(&scan, 8), None);
    let (records, losses) = settled(&scan, false);
    assert_eq!(parts(&records).0, &Edges::Unread);
    assert_eq!(
        codes(&losses),
        [CreoLossCode::FeatureBlendEdgesUnresolved.kind()]
    );
    assert_eq!(losses[0].entity.as_deref(), Some("creo:model:feature#7"));
}

const BOUNDARIES: &[u8] = b"\xe0\x00contours\0\xf8\x02\xf7\x44\xfb\xe2\
    \xe0\x01p_srf\0\x0a\xe0\x01srf_id\0\x0a\
    \xe0\x00removed\0\xf8\x01\xf7\x46\xfb\xe2\
    \xe0\x01edges\0\xf8\x01\x0c\xe0\x01first_edge_id\0\x0c\
    \xe0\x01trv\0\x01\xe0\x01prev_cntr_id\0\xf6\
    \xe0\x02envlp\0\xf9\x02\x02\x18\xe6\
    \xe0\x00inserted\0\xf2\xf8\x01\xf7\x47\xfb\xe2\xf7\x48\
    \x14\x14\x01\xf6\x18\xe6\
    \xf3\xf7\x44\xe2\x0b\x0b\xf8\x01\xf7\x46\xfb\xe2\xf7\x48\
    \x0c\x0c\x01\xf6\x18\xe6\
    \xf2\xf7\x47\xf8\x01\xf7\x47\xfb\xe2\xf7\x48\
    \x15\x15\x01\xf6\x18\xe6\xf4\x04\xf7\x49\xe1";

fn blend_scan(stored: Option<u8>, boundaries: &[u8]) -> ContainerScan<'static> {
    let mut payload = b"\x07\x90\x01\xe3\xf6\x83\x91\xe1".to_vec();
    payload.extend_from_slice(boundaries);
    if let Some(id) = stored {
        payload.extend_from_slice(b"\xe0\x00edge_refs\0\xf8\x01\xf7\x50\xfb\xe2\xf7\x51");
        payload.extend_from_slice(&[id, 1, 0xe1]);
    }
    let bytes = crate::test_support::build_prt("test", &[("AllFeatur", payload)]);
    let mut scan = crate::container::scan_bytes_ok(bytes);
    let section = scan
        .framing
        .sections
        .iter()
        .find(|section| section.name() == "AllFeatur")
        .expect("section");
    scan.features.rows = crate::feature::rows::rows(
        section_region(&scan.framing.data, section).expect("payload"),
        &std::collections::BTreeSet::from([7]),
        section.offset(),
    );
    scan.curves.topology_rows.extend([
        crate::test_support::curve_topology_row(12, 4, [10, 11]),
        crate::test_support::curve_topology_row(13, 4, [10, 11]),
    ]);
    scan
}

#[test]
fn boundary_selection_charges_one_assumption_and_stored_selection_charges_none() {
    let (inferred, losses) = settled(&blend_scan(None, BOUNDARIES), false);
    assert_eq!(parts(&inferred).0, &named(12));
    assert_eq!(
        codes(&losses),
        [CreoLossCode::FeatureBlendEdgesInferred.kind()]
    );
    let (stored, losses) = settled(&blend_scan(Some(12), BOUNDARIES), false);
    assert_eq!(parts(&stored).0, &named(12));
    assert!(losses.is_empty());
}

#[test]
fn contradictory_boundaries_keep_the_stored_input_edge_and_charge_a_conflict() {
    let (records, losses) = settled(&blend_scan(Some(13), BOUNDARIES), false);
    assert_eq!(parts(&records).0, &named(13));
    assert_eq!(
        codes(&losses),
        [CreoLossCode::FeatureBlendEdgesConflict.kind()]
    );
    assert_eq!(losses[0].entity.as_deref(), Some("creo:model:feature#7"));
    let (records, losses) = settled(&blend_scan(Some(13), b""), false);
    assert_eq!(parts(&records).0, &named(13));
    assert!(losses.is_empty());
}

#[test]
fn no_readable_source_clears_the_old_selection_and_charges_unresolved() {
    for bytes in [
        b"".as_slice(),
        BOUNDARIES
            .get(..BOUNDARIES.len().checked_sub(8).expect("cutoff"))
            .expect("prefix"),
    ] {
        let (records, losses) = settled(&blend_scan(None, bytes), false);
        assert_eq!(parts(&records).0, &Edges::Unread);
        assert_eq!(
            codes(&losses),
            [CreoLossCode::FeatureBlendEdgesUnresolved.kind()]
        );
        assert_eq!(losses[0].entity.as_deref(), Some("creo:model:feature#7"));
    }
}

#[test]
fn a_blend_whose_size_the_sources_do_not_settle_is_charged() {
    let scan = blend_scan(Some(12), BOUNDARIES);
    let round = Operation::Round(Round {
        edges: named(12),
        radius: None,
    });
    let chamfer = Operation::Chamfer(Chamfer {
        edges: named(12),
        size: None,
        reference: Faces::Unread,
    });
    for operation in [round, chamfer] {
        let mut carriers = SourceUnitCarriers::new(None);
        carriers.admit_feature(FeatureRecord::new(feature(4), Operation::StoredGeometry));
        carriers.admit_feature(FeatureRecord::new(feature(7), operation));
        let losses = settle(&scan, &CadIr::empty(), &mut carriers).expect("settle");
        assert!(codes(&losses).contains(&CreoLossCode::FeatureBlendSizeUnresolved.kind()));
    }
}
