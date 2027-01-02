// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::axis::Axis;
use crate::datum::DatumPlane;
use crate::decode::operation::Effect;
use crate::feature::definitions::{FeatureParameterFrame, FeatureParameterFrameKind};
use crate::surface::{PlaneEnvelope, PlaneEnvelopeRecord, PositionalFrame};
use crate::test_support::{blank_definition, empty_container_scan, surface_row};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteVector, PositiveReal};

const DATUM: u32 = 1;
const SOURCE: u32 = 7;
const COPY: u32 = 9;

/// `y -> 4 - y`.
const MIRROR: [f64; 12] = [1., 0., 0., 0., -1., 0., 0., 0., 1., 0., 4., 0.];

fn id(feature: u32) -> FeatureId {
    FeatureId::mint(format!("creo:model:feature#{feature}")).expect("identity grammar")
}

fn copy_row(feature_id: u32, source: Option<u32>, transform: [f64; 12]) -> FeatureCopy {
    FeatureCopy {
        feature_id,
        source,
        plane: source.map(|_| 4),
        transform: FiniteVector::new(transform),
    }
}

fn push_plane(scan: &mut ContainerScan<'_>, surface: u32, feature: u32, y: f64) {
    scan.surfaces
        .rows
        .push(surface_row(surface, SurfaceKind::Plane, feature, 0));
    scan.planes.envelopes.push(PlaneEnvelopeRecord {
        surface_id: surface,
        body: Vec::new(),
        envelope: PlaneEnvelope::Standard {
            bounds_2d: [[None; 2]; 2],
            corners_3d: [
                [Some(-2.0), Some(y), Some(-3.0)],
                [Some(2.0), Some(y), Some(6.0)],
            ],
        },
        corner_coordinate_equal: [Some(false), Some(true), Some(false)],
        scalar_tokens: Vec::new(),
        row_offset: 0,
        offset: 0,
    });
}

/// Feature 9 is a copy of feature 7 about the datum plane `y = 2` of feature
/// 1. The faces lie at `y = 7` and `y = -3`.
fn mirrored_scan() -> ContainerScan<'static> {
    let mut scan = empty_container_scan();
    push_plane(&mut scan, 11, SOURCE, 7.0);
    push_plane(&mut scan, 12, COPY, -3.0);
    scan.planes.datums.push(
        DatumPlaneRecord::new(
            4,
            DATUM,
            DatumPlane::new(Axis::Y, 2.0).expect("datum plane"),
            2.0,
            [[None; 2]; 2],
            0,
        )
        .expect("datum record"),
    );
    scan.features
        .copies
        .push(copy_row(COPY, Some(SOURCE), MIRROR));
    scan
}

fn own() -> Operation {
    Operation::Native {
        kind: "Protrusion".to_owned(),
    }
}

/// The operation of feature 9 and the losses, with the steps in `order`.
fn stated(
    scan: &ContainerScan<'_>,
    order: [u32; 3],
    copy: &Operation,
) -> (Operation, Vec<LossNote>) {
    let mut carriers = SourceUnitCarriers::new(PositiveReal::new(25.4));
    for feature in order {
        let operation = if feature == COPY { copy.clone() } else { own() };
        carriers.admit_feature(FeatureRecord::new(id(feature), operation));
    }
    state_mirror_copies(scan, &mut carriers);
    let losses = carriers.take_losses();
    let step = carriers
        .features()
        .iter()
        .find(|record| record.id == id(COPY))
        .expect("the copy");
    (step.operation.clone(), losses)
}

const ORDER: [u32; 3] = [DATUM, SOURCE, COPY];

fn mirror(operation: &Operation) -> &MirrorCopy {
    let Operation::MirrorCopy(step) = operation else {
        panic!("a mirror step: {operation:#?}");
    };
    step
}

fn assert_refused(scan: &ContainerScan<'_>, order: [u32; 3]) {
    let (operation, losses) = stated(scan, order, &own());
    assert_eq!(operation, own());
    let [loss] = losses.as_slice() else {
        panic!("one loss: {losses:#?}");
    };
    assert_eq!(loss.code, CreoLossCode::FeatureMirrorCopyUnread.kind());
    assert_eq!(loss.entity.as_deref(), Some(id(COPY).as_str()));
}

/// The codes of the losses, which all name the copy.
fn codes(losses: &[LossNote]) -> Vec<cadmpeg_ir::report::loss::LossKind> {
    for loss in losses {
        assert_eq!(loss.entity.as_deref(), Some(id(COPY).as_str()));
    }
    losses.iter().map(|loss| loss.code.clone()).collect()
}

fn assert_assumed(losses: &[LossNote]) {
    assert_eq!(
        codes(losses),
        [CreoLossCode::FeatureMirrorCopyAssumed.kind()]
    );
}

#[test]
fn a_copy_whose_faces_are_the_image_of_its_source_is_a_mirror_step() {
    let (operation, losses) = stated(&mirrored_scan(), ORDER, &own());
    let step = mirror(&operation);
    assert_eq!(step.source, id(SOURCE));
    assert_eq!(step.plane_feature, Some(id(DATUM)));
    let origin = step.plane.expect("mirror plane").origin.get();
    assert!(points_agree_within(
        [origin.x, origin.y, origin.z],
        [0.0, 50.8, 0.0],
        EPS_REFLECTION
    ));
    assert_assumed(&losses);
}

#[test]
fn a_mirrored_sweep_keeps_its_profile() {
    let sweep = Operation::Sweep(Sweep {
        profile: Profile::Native("section".to_owned()),
        path: None,
        effect: Effect::Join,
        solid: None,
        form_only: false,
    });
    let (operation, _) = stated(&mirrored_scan(), ORDER, &sweep);
    assert_eq!(
        mirror(&operation).profile,
        Profile::Native("section".to_owned())
    );
}

#[test]
fn a_face_without_a_compared_box_does_not_refuse_the_mirror() {
    let mut scan = mirrored_scan();
    for (surface, feature) in [(13, SOURCE), (14, COPY)] {
        scan.surfaces
            .rows
            .push(surface_row(surface, SurfaceKind::Cylinder, feature, 0));
    }
    let (operation, losses) = stated(&scan, ORDER, &own());
    assert_eq!(mirror(&operation).source, id(SOURCE));
    assert_assumed(&losses);
}

#[test]
fn a_mirrored_copy_that_its_records_do_not_confirm_keeps_its_own_operation() {
    assert_refused(&mirrored_scan(), [DATUM, COPY, SOURCE]);

    let mut moved = mirrored_scan();
    moved.surfaces.rows.retain(|row| row.feature_id != COPY);
    push_plane(&mut moved, 15, COPY, -4.0);
    assert_refused(&moved, ORDER);

    let mut other_plane = mirrored_scan();
    other_plane.features.copies = vec![copy_row(
        COPY,
        Some(SOURCE),
        [1., 0., 0., 0., -1., 0., 0., 0., 1., 0., 6., 0.],
    )];
    assert_refused(&other_plane, ORDER);

    let mut unnamed = mirrored_scan();
    unnamed.features.copies = vec![FeatureCopy {
        source: None,
        ..copy_row(COPY, Some(SOURCE), MIRROR)
    }];
    assert_refused(&unnamed, ORDER);

    let mut unread = mirrored_scan();
    unread.features.copies = vec![FeatureCopy {
        transform: None,
        ..copy_row(COPY, Some(SOURCE), MIRROR)
    }];
    assert_refused(&unread, ORDER);

    let mut labelled_source = mirrored_scan();
    let mut definition = blank_definition(1, Some(SOURCE));
    definition.parameter_frames.push(FeatureParameterFrame {
        kind: FeatureParameterFrameKind::Transform,
        owner: FeatureParameterFrameOwner::CopyTransform,
        body: Vec::new(),
        decoded_values: FiniteVector::new(MIRROR),
        offset: 0,
    });
    labelled_source.features.definitions.push(definition);
    assert_refused(&labelled_source, ORDER);
}

#[test]
fn a_moved_or_turned_copy_is_no_mirror() {
    for transform in [
        [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 4., 0.],
        [-1., 0., 0., 0., -1., 0., 0., 0., 1., 0., 4., 0.],
        [1., 0., 0., 0., -1., 0., 0., 0., 1., 5., 4., 0.],
        [-1., 0., 0., 0., -1., 0., 0., 0., -1., 0., 4., 0.],
    ] {
        let mut scan = mirrored_scan();
        scan.features.copies = vec![copy_row(COPY, Some(SOURCE), transform)];
        assert_eq!(stated(&scan, ORDER, &own()), (own(), Vec::new()));
    }
}

#[test]
fn a_mirrored_pattern_member_is_the_mirror_of_the_member_it_names() {
    let mut scan = mirrored_scan();
    scan.features.copies = vec![
        copy_row(
            SOURCE,
            None,
            [1., 0., 0., 0., 1., 0., 0., 0., 1., 5., 3., 0.],
        ),
        copy_row(
            COPY,
            Some(SOURCE),
            [1., 0., 0., 0., -1., 0., 0., 0., 1., 5., 1., 0.],
        ),
    ];
    let (operation, losses) = stated(&scan, ORDER, &own());
    assert_eq!(mirror(&operation).source, id(SOURCE));
    assert_eq!(mirror(&operation).plane_feature, Some(id(DATUM)));
    assert_assumed(&losses);
}

/// The source is turned by a quarter turn about z, `(x, y) -> (-y, x)`, and
/// moved by `(5, 3)`. The copy is its image under `y -> 4 - y`. The row states
/// the images of the x, y, and z axes, then the origin.
#[test]
fn the_mirror_of_a_turned_pattern_member_has_the_plane_between_the_two() {
    let mut scan = mirrored_scan();
    scan.features.copies = vec![
        copy_row(
            SOURCE,
            None,
            [0., 1., 0., -1., 0., 0., 0., 0., 1., 5., 3., 0.],
        ),
        copy_row(
            COPY,
            Some(SOURCE),
            [0., -1., 0., -1., 0., 0., 0., 0., 1., 5., 1., 0.],
        ),
    ];
    let (operation, losses) = stated(&scan, ORDER, &own());
    assert_eq!(mirror(&operation).plane_feature, Some(id(DATUM)));
    assert_assumed(&losses);
}

#[test]
fn equal_records_of_a_copy_count_once_and_different_ones_are_refused() {
    let mut scan = mirrored_scan();
    let repeated = copy_row(COPY, Some(SOURCE), MIRROR);
    scan.features.copies.push(repeated.clone());
    let (operation, losses) = stated(&scan, ORDER, &own());
    assert_eq!(mirror(&operation).source, id(SOURCE));
    assert_assumed(&losses);

    scan.features.copies.push(FeatureCopy {
        source: Some(DATUM),
        ..repeated
    });
    assert_refused(&scan, ORDER);
}

const UNNAMED_PLANE: [CreoLossCode; 2] = [
    CreoLossCode::FeatureMirrorCopyAssumed,
    CreoLossCode::FeatureMirrorPlaneReferenceUnread,
];

/// Feature 9 is a copy of feature 7 about the plane `x - y = 2`, and datum
/// plane 4 of feature 1 is the plane `x - y = offset`.
fn tilted_scan(offset: f64) -> ContainerScan<'static> {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let mut scan = mirrored_scan();
    scan.features.copies = vec![copy_row(
        COPY,
        Some(SOURCE),
        [0., 1., 0., 1., 0., 0., 0., 0., 1., 2., -2., 0.],
    )];
    scan.planes.datums.clear();
    scan.planes.datum_frames.push(StoredPlane {
        row: surface_row(4, SurfaceKind::Plane, DATUM, 0),
        frame: PositionalFrame::new([offset, 0.0, 3.0], [-half, half, 0.0], [0.0, 0.0, 1.0])
            .expect("a frame"),
    });
    scan
}

#[test]
fn a_tilted_datum_plane_is_named_and_compared() {
    let (operation, losses) = stated(&tilted_scan(2.0), ORDER, &own());
    let step = mirror(&operation);
    assert_eq!(step.plane_feature, Some(id(DATUM)));
    let origin = step.plane.expect("mirror plane").origin.get();
    assert!(points_agree_within(
        [origin.x, origin.y, origin.z],
        [50.8, 0.0, 76.2],
        EPS_REFLECTION
    ));
    assert_assumed(&losses);

    assert_refused(&tilted_scan(3.0), ORDER);
}

#[test]
fn a_geometry_identifier_of_two_datum_planes_names_none() {
    let mut scan = tilted_scan(2.0);
    scan.planes.datums = mirrored_scan().planes.datums;
    let (operation, losses) = stated(&scan, ORDER, &own());
    assert_eq!(mirror(&operation).plane_feature, None);
    assert_eq!(codes(&losses), UNNAMED_PLANE.map(CreoLossCode::kind));
}

#[test]
fn a_mirror_without_a_read_datum_keeps_the_plane_of_its_transform() {
    let mut scan = mirrored_scan();
    scan.planes.datums.clear();
    let (operation, losses) = stated(&scan, ORDER, &own());
    assert_eq!(codes(&losses), UNNAMED_PLANE.map(CreoLossCode::kind));
    let step = mirror(&operation);
    assert_eq!(step.plane_feature, None);
    let plane = step.plane.expect("mirror plane");
    let origin = plane.origin.get();
    assert!(points_agree_within(
        [origin.x, origin.y, origin.z],
        [0.0, 50.8, 0.0],
        EPS_REFLECTION
    ));
}

#[test]
fn a_copied_sketch_or_a_copy_without_faces_stays_as_it_is() {
    let scan = mirrored_scan();
    let sketch = Operation::Sketch(None);
    assert_eq!(stated(&scan, ORDER, &sketch), (sketch.clone(), Vec::new()));
    let mut bare = mirrored_scan();
    bare.surfaces.rows.retain(|row| row.feature_id != COPY);
    assert_eq!(stated(&bare, ORDER, &own()), (own(), Vec::new()));
}

#[test]
fn an_oblique_reflection_gives_its_plane() {
    let half = std::f64::consts::FRAC_1_SQRT_2;
    let swap = [
        [0.0, 1.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [2.0, -2.0, 0.0],
    ];
    let mirror = Mirror::between(IDENTITY, swap).expect("a reflection");
    assert!(points_agree_within(
        mirror.normal,
        [half, -half, 0.0],
        EPS_REFLECTION
    ));
    assert!(points_agree_within(
        mirror.origin,
        [1.0, -1.0, 0.0],
        EPS_REFLECTION
    ));
    assert!(points_agree_within(
        mirror.image([5.0, 1.0, 3.0]),
        [3.0, 3.0, 3.0],
        EPS_REFLECTION
    ));
    assert!(!mirror.keeps_boxes());
}
