// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::container;
use crate::feature::definitions::{
    definitions, FeatureSection3d, FeatureSectionOrientation, ReferencePlanes,
};
use crate::feature::rows::{FeatureGeometryTable, FeatureGeometryTableKind};
use crate::test_support::build_prt;

const IDENTITY: &[u8] = b"\x0f\x18\xe5\x0f\x18\xe5\x0f\x18\xe5";
const SHIFTED: &[u8] = b"\x0f\x18\xe5\x0f\x18\xe5\x0f\x2f\x24\x00\x18\xe4";
const EMPTY: PlacementSources<'static> = PlacementSources {
    feature_rows: &[],
    datums: &[],
    surface_rows: &[],
    model_planes: &[],
    outline_planes: &[],
    plane_envelopes: &[],
    surface_parameters: &[],
    geometry_tables: &[],
    affected_ids: &[],
};

fn section(body: &[u8]) -> FeatureDefinition {
    let payload = [
        b"feat_defs_40\0local_sys\0\xf9\x04\x03".as_slice(),
        body,
        b"\xe0\x00rigid_data\0",
    ]
    .concat();
    let mut definition = definitions(&payload)
        .expect("section fields")
        .pop()
        .expect("definition");
    definition.section_3d = Some(FeatureSection3d {
        sketch_plane_entity_id: Some(8),
        sketch_plane_flip: None,
        reference_planes: ReferencePlanes::Named(Vec::new()),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: 100,
    });
    definition
}

#[test]
fn stored_frame_replaces_derived_axes_but_refuses_competing_records() {
    let mut definition = section(SHIFTED);
    let derived = FeatureSectionTransform::new(
        40,
        Some(40),
        [99.0; 3],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        100,
    )
    .expect("derived frame");
    let mut transforms = vec![derived.clone()];
    let mut losses = Vec::new();
    reconcile(
        &mut transforms,
        &[definition.clone()],
        &EMPTY,
        &[],
        &mut losses,
    );
    assert_eq!(transforms.len(), 1);
    assert_eq!(
        transforms.first().map(FeatureSectionTransform::origin),
        Some([10.0, 0.0, 0.0])
    );
    assert!(losses.is_empty());
    definition
        .parameter_frames
        .extend(section(IDENTITY).parameter_frames);
    transforms = vec![derived];
    reconcile(&mut transforms, &[definition], &EMPTY, &[], &mut losses);
    assert!(transforms.is_empty());
    assert_eq!(
        losses.first().map(|loss| &loss.code),
        Some(&CreoLossCode::SectionFrameUnresolved.kind())
    );
}

#[test]
fn stored_datum_frame_places_section_and_conflicting_location_refuses_it() {
    let payload = [
        b"feat_defs_50\0\xe0\x01feat_id\0\x32\xe0\x00gsec2d_ptr\0local_sys\0\xf9\x04\x03"
            .as_slice(),
        IDENTITY,
        b"\xe0\x00end\0",
    ]
    .concat();
    let datum = definitions(&payload)
        .expect("datum fields")
        .pop()
        .expect("datum definition");
    let table = FeatureGeometryTable {
        feature_id: 50,
        kind: FeatureGeometryTableKind::DatumIds(Some(vec![8])),
        count: 1,
        entity_class: 1,
        offset: 0,
    };
    let tables = [table];
    let datums = [crate::datum::DatumPlaneRecord::new(
        8,
        50,
        crate::datum::DatumPlane::new(crate::axis::Axis::Z, 0.0).expect("datum plane"),
        0.0,
        [[None; 2]; 2],
        0,
    )
    .expect("datum record")];
    let sources = PlacementSources {
        datums: &datums,
        geometry_tables: &tables,
        ..EMPTY
    };
    let mut sketch = section(IDENTITY);
    sketch.parameter_frames.clear();
    let mut transforms = Vec::new();
    let mut losses = Vec::new();
    reconcile(
        &mut transforms,
        &[sketch, datum.clone()],
        &sources,
        &[],
        &mut losses,
    );
    assert_eq!(
        transforms.first().map(FeatureSectionTransform::origin),
        Some([0.0; 3])
    );
    assert!(losses.is_empty());
    reconcile(
        &mut transforms,
        &[section(SHIFTED), datum],
        &sources,
        &[],
        &mut losses,
    );
    assert!(transforms.is_empty());
    assert_eq!(
        losses.first().map(|loss| &loss.code),
        Some(&CreoLossCode::SectionFrameUnresolved.kind())
    );
}

#[test]
fn section_location_uses_nd_names_and_hidden_entity_successor() {
    for successor in [
        b"\xe0\x00rigid_data\0".as_slice(),
        b"\xe0\x01entities_to_hide\0\xf8\x02\x01\x02\xe0\x00rigid_data\0",
    ] {
        let payload = [
            b"feat_defs_40\0\xe0\x00gsec3d_ptr\0\xe3\xe0\x01plane_id\0\x08local_sys\0\xf9\x04\x03"
                .as_slice(),
            SHIFTED,
            successor,
        ]
        .concat();
        let scan = container::scan_bytes_ok(build_prt("c", &[("ND:0:FeatDefs:0", payload)]));
        assert_eq!(
            scan.features
                .section_transforms
                .first()
                .map(FeatureSectionTransform::origin),
            Some([10.0, 0.0, 0.0])
        );
    }
    let payload = [
        b"feat_defs_40\0\xe0\x00gsec3d_ptr\0\xe3\xe0\x01plane_id\0\x08local_sys\0\xf9\x04\x03"
            .as_slice(),
        SHIFTED,
        b"\xe0\x01entities_to_hide\0\xf8\x02\x01\xe0\x00rigid_data\0",
    ]
    .concat();
    let scan = container::scan_bytes_ok(build_prt("c", &[("ND:0:FeatDefs:0", payload)]));
    assert!(scan.features.section_transforms.is_empty());
}

#[test]
fn plane_only_and_left_handed_locations_cannot_keep_a_derived_placement() {
    for bytes in [b"\x18\xe5".as_slice(), b"\x0f\x18\xe6\x0f\x18\x0f\x18\xe6"] {
        let definition = section(bytes);
        let mut transforms = vec![FeatureSectionTransform::new(
            40,
            Some(40),
            [0.0; 3],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            100,
        )
        .expect("derived")];
        let mut losses = Vec::new();
        reconcile(&mut transforms, &[definition], &EMPTY, &[], &mut losses);
        assert!(transforms.is_empty());
        assert_eq!(
            losses.first().map(|loss| &loss.code),
            Some(&CreoLossCode::SectionFrameUnresolved.kind())
        );
    }
}

/// The hidden plane that `section` names, with the chart `slots`.
fn hidden_plane(slots: [f64; 12]) -> PlaneLocalSystem {
    PlaneLocalSystem {
        surface_id: 8,
        body: SHIFTED.to_vec(),
        slots: slots.map(Some),
        layout: Some(crate::scalar::PlaneSupportFrameLayout::RotationColumns),
        classification: crate::surface::LocalSystemClassification::Simple,
        row_offset: 0,
        offset: 0,
    }
}

#[test]
fn hidden_plane_chart_must_confirm_the_section_origin_and_axes() {
    let mut hidden = hidden_plane(SHIFTED_LANES);
    let mut transforms = Vec::new();
    let mut losses = Vec::new();
    reconcile(
        &mut transforms,
        &[section(SHIFTED)],
        &EMPTY,
        &[hidden.clone()],
        &mut losses,
    );
    assert_eq!(transforms.len(), 1);
    assert!(losses.is_empty());
    hidden.slots = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 11.0, 0.0, 0.0].map(Some);
    reconcile(
        &mut transforms,
        &[section(SHIFTED)],
        &EMPTY,
        &[hidden],
        &mut losses,
    );
    assert!(transforms.is_empty());
    assert_eq!(
        losses.first().map(|loss| &loss.code),
        Some(&CreoLossCode::SectionFrameUnresolved.kind())
    );
}

#[test]
fn unrelated_local_system_and_feature_transform_cannot_supply_section_location() {
    let mut sketch = section(IDENTITY);
    let Some(frame) = sketch.parameter_frames.first_mut() else {
        panic!("section field")
    };
    frame.owner = FeatureParameterFrameOwner::Other;
    assert!(matches!(
        candidate(&sketch, &[sketch.clone()], &EMPTY, &[]),
        Ok(None)
    ));
    let Some(frame) = sketch.parameter_frames.first_mut() else {
        panic!("section field")
    };
    frame.kind = FeatureParameterFrameKind::Transform;
    frame.owner = FeatureParameterFrameOwner::PlacementRecord;
    sketch.offset = 1;
    sketch.parameter_frames.first_mut().expect("frame").offset = 0;
    let mut transforms = Vec::new();
    let mut losses = Vec::new();
    reconcile(&mut transforms, &[sketch], &EMPTY, &[], &mut losses);
    assert!(transforms.is_empty());
    assert_eq!(
        losses.first().map(|loss| &loss.code),
        Some(&CreoLossCode::SectionFrameUnresolved.kind())
    );
}

#[test]
fn unrelated_feature_array_transforms_do_not_veto_a_section_location() {
    let mut sketch = section(SHIFTED);
    sketch.identity = crate::feature::definitions::DefinitionIdentity::Parsed {
        schema_id: std::num::NonZeroU32::new(40),
        owner_feature_id: Some(40),
    };
    sketch
        .parameter_frames
        .push(crate::feature::definitions::FeatureParameterFrame {
            kind: FeatureParameterFrameKind::Transform,
            owner: FeatureParameterFrameOwner::Other,
            body: IDENTITY.to_vec(),
            decoded_values: None,
            offset: 50,
        });
    let mut transforms = Vec::new();
    let mut losses = Vec::new();
    reconcile(&mut transforms, &[sketch.clone()], &EMPTY, &[], &mut losses);
    assert_eq!(
        transforms.first().map(FeatureSectionTransform::origin),
        Some([10.0, 0.0, 0.0])
    );
    assert!(losses.is_empty());
    let mut repeated = sketch.clone();
    repeated.section_3d.as_mut().expect("section").offset = 200;
    transforms.clear();
    reconcile(
        &mut transforms,
        &[sketch.clone(), repeated.clone()],
        &EMPTY,
        &[],
        &mut losses,
    );
    assert_eq!(transforms.len(), 2);
    assert!(losses.is_empty());
    let mut contradiction = section(IDENTITY);
    contradiction.identity = sketch.identity;
    contradiction.section_3d.as_mut().expect("section").offset = 200;
    reconcile(
        &mut transforms,
        &[sketch, contradiction],
        &EMPTY,
        &[],
        &mut losses,
    );
    assert!(transforms.is_empty());
    assert_eq!(losses.len(), 2);
    assert!(losses
        .iter()
        .all(|loss| loss.code == CreoLossCode::SectionFrameUnresolved.kind()));
}

#[test]
fn named_placement_array_and_section_location_have_separate_owners_at_decode_boundary() {
    // The placement record of a copy must state the moved section location.
    for (kind, placement, placed) in [
        (1, IDENTITY, true),
        (20, IDENTITY, false),
        (20, SHIFTED, true),
    ] {
        let mut payload =
            b"feat_defs_949\0\xe0\x00place_rec_ptr\0\xe3\xe0\x02local_sys\0\xf9\x04\x03".to_vec();
        payload.extend_from_slice(placement);
        payload.extend_from_slice(b"\xe0\x01own_ref_id\0\xf6\xe0\x01orient\0\x00\xe0\x00trf_arr\0\xf8\x01\xf7\x0b\xfb\xe3\xe0\x01type\0");
        payload.push(kind);
        payload
            .extend_from_slice(b"\xe0\x01key\0\xf6\xe0\x01idx\0\x00\xe0\x02transf\0\xf9\x04\x03");
        payload.extend_from_slice(IDENTITY);
        payload.extend_from_slice(b"\xe0\x00plcm_revnum\0\xf2\xe1\xe0\x00gsec3d_ptr\0\xe3\xe0\x01plane_id\0\x08\xe0\x02local_sys\0\xf9\x04\x03");
        payload.extend_from_slice(SHIFTED);
        payload.extend_from_slice(b"\xe0\x00rigid_data\0\xe1");
        let scan = container::scan_bytes_ok(build_prt("c", &[("ND:0:FeatDefs:0", payload)]));
        assert_eq!(!scan.features.section_transforms.is_empty(), placed);
        if placed {
            assert_eq!(
                scan.features
                    .section_transforms
                    .first()
                    .map(FeatureSectionTransform::origin),
                Some([10.0, 0.0, 0.0])
            );
        } else {
            assert!(scan
                .framing
                .local_work_cap_losses
                .iter()
                .any(|loss| loss.code == CreoLossCode::SectionFrameUnresolved.kind()));
        }
    }
}

/// `SHIFTED` as the lanes of a feature placement.
const SHIFTED_LANES: [f64; 12] = [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 0.0, 0.0];
/// A reflection of x and then a move by `[3, 4, 5]`.
const MIRROR: [f64; 12] = [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 3.0, 4.0, 5.0];
/// `SHIFTED_LANES` moved by `MIRROR`.
const MIRRORED: [f64; 12] = [-1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, -7.0, 4.0, 5.0];

/// A section at `SHIFTED` whose feature states `placement` and `copies`.
fn placed_section(placement: Option<[f64; 12]>, copies: &[Option<[f64; 12]>]) -> FeatureDefinition {
    let mut definition = section(SHIFTED);
    definition.offset = 1;
    let frame = |owner, lanes: Option<[f64; 12]>| FeatureParameterFrame {
        kind: FeatureParameterFrameKind::Transform,
        owner,
        body: Vec::new(),
        decoded_values: lanes
            .map(|lanes| cadmpeg_ir::scalar::FiniteVector::new(lanes).expect("finite frame")),
        offset: 0,
    };
    definition.parameter_frames.push(frame(
        FeatureParameterFrameOwner::PlacementRecord,
        placement,
    ));
    definition.parameter_frames.extend(
        copies
            .iter()
            .map(|copy| frame(FeatureParameterFrameOwner::CopyTransform, *copy)),
    );
    definition
}

fn reconciled(definition: FeatureDefinition) -> Result<FeatureSectionTransform, Vec<LossNote>> {
    let mut transforms = Vec::new();
    let mut losses = Vec::new();
    reconcile(&mut transforms, &[definition], &EMPTY, &[], &mut losses);
    transforms.pop().ok_or(losses)
}

#[test]
fn a_copied_section_is_placed_by_its_copy_transform() {
    let frame =
        reconciled(placed_section(Some(MIRRORED), &[Some(MIRROR)])).expect("copied section");
    assert_eq!(frame.origin(), [-7.0, 4.0, 5.0]);
    assert_eq!(frame.u_axis(), [-1.0, 0.0, 0.0]);
    assert_eq!(frame.v_axis(), [0.0, 1.0, 0.0]);
    // A feature that starts off the sketch plane does not move its sketch.
    let mut started = MIRRORED;
    started[11] = 45.0;
    let frame = reconciled(placed_section(Some(started), &[Some(MIRROR)])).expect("start offset");
    assert_eq!(frame.origin(), [-7.0, 4.0, 5.0]);
    let frame = reconciled(placed_section(Some(SHIFTED_LANES), &[])).expect("section in place");
    assert_eq!(frame.origin(), [10.0, 0.0, 0.0]);
}

#[test]
fn the_hidden_plane_of_a_copied_section_confirms_its_source_location() {
    let place = |slots| {
        let mut transforms = Vec::new();
        let mut losses = Vec::new();
        reconcile(
            &mut transforms,
            &[placed_section(Some(MIRRORED), &[Some(MIRROR)])],
            &EMPTY,
            &[hidden_plane(slots)],
            &mut losses,
        );
        transforms.pop().ok_or(losses)
    };
    let frame = place(SHIFTED_LANES).expect("chart of the source section");
    assert_eq!(frame.origin(), [-7.0, 4.0, 5.0]);
    assert_eq!(frame.u_axis(), [-1.0, 0.0, 0.0]);
    let mut moved = SHIFTED_LANES;
    moved[9] = -7.0;
    let losses = place(moved).expect_err("chart beside the source section");
    assert_eq!(
        losses.first().map(|loss| &loss.code),
        Some(&CreoLossCode::SectionFrameUnresolved.kind())
    );
}

#[test]
fn a_feature_placement_that_does_not_confirm_the_section_leaves_it_unplaced() {
    type Lanes = Option<[f64; 12]>;
    let mut beside = MIRRORED;
    beside[10] = 4.5;
    let cases: [(Lanes, &[Lanes]); 6] = [
        // The placement is the one of the source, or lies beside the sketch.
        (Some(SHIFTED_LANES), &[Some(MIRROR)]),
        (Some(beside), &[Some(MIRROR)]),
        (Some(MIRRORED), &[]),
        // A record of the join is missing, unread, or repeated.
        (None, &[Some(MIRROR)]),
        (Some(MIRRORED), &[None]),
        (Some(MIRRORED), &[Some(MIRROR), Some(MIRROR)]),
    ];
    for (placement, copies) in cases {
        let losses = reconciled(placed_section(placement, copies)).expect_err("refused placement");
        assert_eq!(
            losses.first().map(|loss| &loss.code),
            Some(&CreoLossCode::SectionFrameUnresolved.kind())
        );
    }
    let mut unlocated = placed_section(Some(MIRRORED), &[Some(MIRROR)]);
    unlocated
        .parameter_frames
        .retain(|frame| frame.owner != FeatureParameterFrameOwner::SectionLocation);
    assert!(reconciled(unlocated).is_err_and(|losses| losses.len() == 1));
}

/// `resolve` for one definition without surfaces or datums.
fn resolved(definition: FeatureDefinition) -> Vec<FeatureSectionTransform> {
    crate::placement::resolve(&[definition], &EMPTY, &[])
}

#[test]
fn only_the_confirmed_frame_of_a_copied_section_reaches_dependent_sections() {
    let frames = resolved(placed_section(Some(MIRRORED), &[Some(MIRROR)]));
    let [frame] = frames.as_slice() else {
        panic!("one copied section")
    };
    assert_eq!(frame.origin(), [-7.0, 4.0, 5.0]);
    assert_eq!(frame.u_axis(), [-1.0, 0.0, 0.0]);
    // The frame of the source section is not the frame of the copy.
    assert!(resolved(placed_section(Some(SHIFTED_LANES), &[Some(MIRROR)])).is_empty());
    assert!(resolved(placed_section(Some(MIRRORED), &[None])).is_empty());
}

#[test]
fn a_labelled_section_location_with_oblique_axes_is_placed_only_as_a_rotation() {
    // The axes are `[0, 1, 0]`, `[-h, 0, -h]`, and `[-h, 0, h]`, `h = sqrt(1/2)`.
    const ROTATION: &[u8] = b"\x18\xb9\xa0\x9e\x66\x7f\x3b\xcd\xb9\xa0\x9e\x66\x7f\x3b\xcd\x0f\x18\xe5\xb9\xa0\x9e\x66\x7f\x3b\xcd\x71\xa0\x9e\x66\x7f\x3b\xcd\x18\xe5";
    const REFLECTION: &[u8] = b"\x18\xb9\xa0\x9e\x66\x7f\x3b\xcd\x71\xa0\x9e\x66\x7f\x3b\xcd\x0f\x18\xe5\xb9\xa0\x9e\x66\x7f\x3b\xcd\xb9\xa0\x9e\x66\x7f\x3b\xcd\x18\xe5";
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let frame = reconciled(section(ROTATION)).expect("oblique section");
    assert!(vectors_close_placement(frame.origin(), [0.0; 3]));
    assert!(vectors_close_placement(frame.u_axis(), [0.0, 1.0, 0.0]));
    assert!(vectors_close_placement(frame.v_axis(), [-half, 0.0, -half]));
    assert!(vectors_close_placement(frame.normal(), [-half, 0.0, half]));
    let losses = reconciled(section(REFLECTION)).expect_err("reflected section");
    assert_eq!(
        losses.first().map(|loss| &loss.code),
        Some(&CreoLossCode::SectionFrameUnresolved.kind())
    );
}

#[test]
fn a_labelled_copy_needs_one_copy_row_and_one_placement_record() {
    // A reflection of x. It moves `SHIFTED` to x = -10.
    const REFLECT_X: &[u8] = b"\x10\x18\xe5\x0f\x18\xe5\x0f\x18\xe5";
    const MOVED: &[u8] = b"\x10\x18\xe5\x0f\x18\xe5\x0f\x48\x24\x00\x18\xe4";
    let placement = |body: &[u8]| {
        [
            b"\xe0\x00place_rec_ptr\0\xe3\xe0\x02local_sys\0\xf9\x04\x03".as_slice(),
            body,
        ]
        .concat()
    };
    let array = |body: &[u8]| {
        [
            b"\xe0\x00trf_arr\0\xf8\x01\xf7\x0b\xfb\xe3\xe0\x01type\0\x14\xe0\x01key\0\xf6\xe0\x01idx\0\x00\xe0\x02transf\0\xf9\x04\x03".as_slice(),
            body,
        ]
        .concat()
    };
    let place = |records: &[Vec<u8>]| {
        let payload = [
            b"feat_defs_40\0".as_slice(),
            &records.concat(),
            b"\xe0\x02local_sys\0\xf9\x04\x03",
            SHIFTED,
            b"\xe0\x00rigid_data\0",
        ]
        .concat();
        let mut definition = section(SHIFTED);
        let read = definitions(&payload)
            .expect("labelled copy")
            .pop()
            .expect("definition");
        definition.offset = read.offset;
        definition.parameter_frames = read.parameter_frames;
        reconciled(definition)
    };
    let frame = place(&[placement(MOVED), array(REFLECT_X)]).expect("labelled copy");
    assert_eq!(frame.origin(), [-10.0, 0.0, 0.0]);
    assert_eq!(frame.u_axis(), [-1.0, 0.0, 0.0]);
    assert_eq!(frame.v_axis(), [0.0, 1.0, 0.0]);
    for records in [
        // The placement is the one of the source, absent, or repeated.
        vec![placement(SHIFTED), array(REFLECT_X)],
        vec![array(REFLECT_X)],
        vec![placement(MOVED), placement(MOVED), array(REFLECT_X)],
        // A second array states a copy or cannot be read.
        vec![placement(MOVED), array(REFLECT_X), array(REFLECT_X)],
        vec![placement(MOVED), array(REFLECT_X), array(b"\x18")],
    ] {
        let losses = place(&records).expect_err("refused labelled copy");
        assert_eq!(
            losses.first().map(|loss| &loss.code),
            Some(&CreoLossCode::SectionFrameUnresolved.kind())
        );
    }
}
