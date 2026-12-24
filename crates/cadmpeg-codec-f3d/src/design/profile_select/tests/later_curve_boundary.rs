// SPDX-License-Identifier: Apache-2.0

use super::super::region_members::resolve_later_curve_boundary;
use super::super::ScopedExtrudeProfileResolution;
use super::{placement, profile_region_member, stream_sketch_curve};
use crate::design::geometry::ProfileGeometryWork;
use crate::design::profiles::PlanarProfileRef;
use crate::design::sketch_curves::SketchCurveIndex;
use crate::design::sketches::{Sketch, SketchEntity, SketchGeometry};
use crate::ids::neutral_sketch_curve_id;
use crate::record_ids::neutral_sketch_id;
use crate::records::topology::sketch_profile::{
    DesignSketchProfileOperand, DesignSketchProfileOperandDraft, DesignSketchProfileRegion,
    DesignSketchProfileRegionSelection,
};
use cadmpeg_ir::design::construction::AxisValue;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

const STREAM: &str = "stream";

/// What the later curve of the fixture looks like to the resolver.
#[derive(Clone, Copy)]
struct Later {
    primary_id: u64,
    owner: u32,
    tail_marker: Option<u8>,
}

impl Default for Later {
    fn default() -> Self {
        Self {
            primary_id: 30,
            owner: 42,
            tail_marker: None,
        }
    }
}

fn operand(rings: &[&[u32]]) -> DesignSketchProfileOperand {
    let tag =
        |text: &str| crate::records::references::DesignClassTag::try_from(text.to_owned()).unwrap();
    DesignSketchProfileOperand::try_new(DesignSketchProfileOperandDraft {
        sketch_absent: false,
        text_record_index: None,
        selection_unread: false,
        scope_reference_ordinal: 0,
        record_index: 10,
        byte_offset: 0,
        class_tag: tag("300"),
        asset_id: crate::records::mesh::DesignRelaxedGuidText::try_from(
            "0a1b2c3d-4e5f-4a6b-8c7d-9e0f1a2b3c4d".to_owned(),
        )
        .unwrap(),
        asset_id_offset: 32,
        entity_id: placement().entity_id.clone(),
        entity_reference_offset: 80,
        compact_tail_flags: None,
        region_selection: Some(DesignSketchProfileRegionSelection {
            atomic_regions: Vec::new(),
            record_index: 13,
            byte_offset: 0,
            class_tag: tag("303"),
            region_count_offset: 0,
            regions: rings
                .iter()
                .enumerate()
                .map(|(ordinal, named)| DesignSketchProfileRegion {
                    member_count_offset: 0,
                    region_ordinal: u32::try_from(ordinal).unwrap(),
                    hole: false,
                    members: named
                        .iter()
                        .map(|primary| profile_region_member(*primary))
                        .collect(),
                })
                .collect(),
            companion_class_tag: tag("304"),
            companion_byte_offset: 0,
        }),
        paired_class_tag: tag("301"),
        paired_byte_offset: 160,
    })
    .unwrap()
}

/// A square of curves 21 to 24 whose right side stops at height one,
/// closed by the later curve, resolved for a member list naming `named`.
fn resolve(named: &[u32], later: Later) -> (Option<PlanarProfileRef>, Vec<String>) {
    let specs = [
        (21u64, (0.0, 0.0), (2.0, 0.0)),
        (22, (2.0, 0.0), (2.0, 1.0)),
        (23, (2.0, 2.0), (0.0, 2.0)),
        (24, (0.0, 2.0), (0.0, 0.0)),
        (later.primary_id, (2.0, 1.0), (2.0, 2.0)),
    ];
    resolve_lines(&specs, &[named], later, None)
}

type Line = (u64, (f64, f64), (f64, f64));

/// The lines `specs` as one Sketch, resolved for a member list naming
/// the rings `rings`. The curve at the last position has the identity of `later`, and
/// `axis` is the Revolve axis in the Sketch plane.
fn resolve_lines(
    specs: &[Line],
    rings: &[&[u32]],
    later: Later,
    axis: Option<&AxisValue>,
) -> (Option<PlanarProfileRef>, Vec<String>) {
    let placement = placement();
    let sketch = Sketch {
        id: neutral_sketch_id(&placement),
        name: None,
        visible: None,
        frame: crate::design::test_support::sketch_frame(),
        origin: None,
        profiles: Vec::new(),
        native_ref: None,
    };
    let mut curves = Vec::new();
    for (index, (primary, ..)) in specs.iter().enumerate() {
        let mut identity = stream_sketch_curve(u32::try_from(index).unwrap() + 100, *primary, 0);
        if index == specs.len() - 1 {
            identity.owner_reference = Some(later.owner);
            identity.tail_marker = later.tail_marker;
        }
        curves.push(identity);
    }
    let index = SketchCurveIndex::new(&curves);
    let entities = specs
        .iter()
        .zip(&curves)
        .map(|((_, start, end), identity)| {
            SketchEntity::new(
                index.entity_id(&sketch.id, identity),
                sketch.id.clone(),
                SketchGeometry::line(Point2::new(start.0, start.1), Point2::new(end.0, end.1))
                    .unwrap(),
            )
            .with_native_ref(Some(identity.id.clone()))
        })
        .collect::<Vec<_>>();
    let profile = operand(rings);
    crate::test_support::with_decode_context(|ctx| {
        let work = ProfileGeometryWork::new();
        let resolution = ScopedExtrudeProfileResolution {
            entities: &entities,
            spatial_entities: &[],
            histories: &[],
            linear_tolerance: 1.0e-7,
            angular_tolerance: 1.0e-9,
            profile_work: &work,
            ctx,
        };
        let (selected, inferred) = work.assuming(|| {
            let selected = resolve_later_curve_boundary(
                STREAM, &profile, &sketch, &curves, &entities, resolution, axis,
            )
            .unwrap();
            assert_eq!(work.assumed_flags()[12], selected.is_some());
            work.finish_selection();
            selected
        });
        assert_eq!(inferred, selected.is_some());
        assert_eq!(work.assumptions(), usize::from(selected.is_some()));
        let losses = work
            .losses()
            .into_iter()
            .map(|loss| loss.code.to_string())
            .collect();
        (selected, losses)
    })
}

fn assumed_loss() -> String {
    crate::loss::F3dLossCode::FeatureProfileLaterCurveBoundaryAssumed
        .kind()
        .to_string()
}

#[test]
fn the_face_with_a_later_curve_is_selected_and_reports_the_assumption() {
    let (selected, losses) = resolve(&[21, 22, 23, 24], Later::default());
    let Some(PlanarProfileRef::SketchRegions { regions, .. }) = selected else {
        panic!("sketch regions");
    };
    assert_eq!(regions.len(), 1);
    assert_eq!(losses, vec![assumed_loss()]);
}

#[test]
fn the_pieces_of_a_later_curve_are_later() {
    let specs = [
        (21, (0.0, 0.0), (2.0, 0.0)),
        (22, (2.0, 0.0), (2.0, 1.0)),
        (23, (2.0, 2.0), (0.0, 2.0)),
        (24, (0.0, 2.0), (0.0, 0.0)),
        (30, (2.0, 1.0), (2.0, 1.5)),
        (30, (2.0, 1.5), (2.0, 2.0)),
    ];
    let (selected, losses) = resolve_lines(&specs, &[&[21, 22, 23, 24]], Later::default(), None);
    let Some(PlanarProfileRef::SketchRegions { regions, .. }) = selected else {
        panic!("sketch regions");
    };
    assert_eq!(regions.len(), 1);
    assert_eq!(losses, vec![assumed_loss()]);
}

#[test]
fn a_curve_with_an_identity_below_a_named_identity_is_not_later() {
    let (selected, losses) = resolve(
        &[21, 22, 23, 24],
        Later {
            primary_id: 5,
            ..Later::default()
        },
    );
    assert!(selected.is_none());
    assert!(losses.is_empty());
}

#[test]
fn a_curve_of_another_owner_is_not_later() {
    let (selected, losses) = resolve(
        &[21, 22, 23, 24],
        Later {
            owner: 7,
            ..Later::default()
        },
    );
    assert!(selected.is_none());
    assert!(losses.is_empty());
}

#[test]
fn a_tail_marker_one_curve_is_not_later() {
    let (selected, losses) = resolve(
        &[21, 22, 23, 24],
        Later {
            tail_marker: Some(1),
            ..Later::default()
        },
    );
    assert!(selected.is_none());
    assert!(losses.is_empty());
}

#[test]
fn a_member_with_no_curve_identity_leaves_the_selection_native() {
    let (selected, losses) = resolve(&[21, 22, 23, 99], Later::default());
    assert!(selected.is_none());
    assert!(losses.is_empty());
}

#[test]
fn a_list_naming_the_later_curve_has_nothing_unnamed_to_assume() {
    let (selected, losses) = resolve(&[21, 22, 23, 24, 30], Later::default());
    assert!(selected.is_none());
    assert!(losses.is_empty());
}

fn assumed_axis_side() -> String {
    crate::loss::F3dLossCode::FeatureProfileRevolveAxisSideAssumed
        .kind()
        .to_string()
}

/// A line along `direction` through `(u, v)` in the Sketch plane.
fn axis(origin: (f64, f64), direction: (f64, f64)) -> AxisValue {
    AxisValue {
        origin: FinitePoint3::new(Point3::new(origin.0, origin.1, 0.0)).unwrap(),
        direction: UnitVector3::new(Vector3::new(direction.0, direction.1, 0.0)).unwrap(),
    }
}

/// Two faces that mirror one another about the line at height one. Both
/// hold the named line 21 and curves with higher identities.
fn divided_strip() -> Vec<Line> {
    vec![
        (21, (0.0, 1.0), (4.0, 1.0)),
        (31, (0.0, 1.0), (0.0, 2.0)),
        (32, (0.0, 2.0), (4.0, 2.0)),
        (33, (4.0, 2.0), (4.0, 1.0)),
        (34, (0.0, 1.0), (0.0, 0.0)),
        (35, (0.0, 0.0), (4.0, 0.0)),
        (30, (4.0, 0.0), (4.0, 1.0)),
    ]
}

/// Two faces that mirror one another about the line at height zero. Both
/// hold the named line 21 and the later curve 31 on the line, so each is a
/// neighbour of the other across a later curve.
fn mirrored_halves() -> Vec<Line> {
    vec![
        (21, (0.0, 0.0), (2.0, 0.0)),
        (31, (2.0, 0.0), (4.0, 0.0)),
        (32, (4.0, 0.0), (4.0, 2.0)),
        (33, (4.0, 2.0), (0.0, 2.0)),
        (34, (0.0, 2.0), (0.0, 0.0)),
        (35, (4.0, 0.0), (4.0, -2.0)),
        (36, (4.0, -2.0), (0.0, -2.0)),
        (30, (0.0, -2.0), (0.0, 0.0)),
    ]
}

/// A triangle of the named curves 22 to 24 at height `v`, which no other
/// curve of `mirrored_halves` bounds.
fn triangle(v: f64) -> Vec<Line> {
    vec![
        (22, (6.0, v), (8.0, v)),
        (23, (8.0, v), (7.0, 3.0 * v)),
        (24, (7.0, 3.0 * v), (6.0, v)),
    ]
}

fn bounds(region: &crate::design::profiles::SketchProfileRegion, primary: u64) -> bool {
    let crate::design::profiles::SketchProfileRegion::Trimmed { outer_boundary, .. } = region
    else {
        panic!("trimmed region");
    };
    let id = neutral_sketch_curve_id(&neutral_sketch_id(&placement()), primary, 0);
    outer_boundary.iter().any(|use_| use_.entity == id)
}

fn mirrored(specs: &[Line], rings: &[&[u32]], axis: Option<&AxisValue>) -> Vec<Vec<u64>> {
    let (selected, losses) = resolve_lines(specs, rings, Later::default(), axis);
    let Some(PlanarProfileRef::SketchRegions { regions, .. }) = selected else {
        assert!(losses.is_empty());
        return Vec::new();
    };
    assert_eq!(losses, vec![assumed_loss(), assumed_axis_side()]);
    regions
        .iter()
        .map(|region| {
            specs
                .iter()
                .map(|spec| spec.0)
                .filter(|primary| bounds(region, *primary))
                .collect()
        })
        .collect()
}

#[test]
fn faces_that_mirror_about_the_axis_resolve_to_the_face_on_one_side() {
    let regions = mirrored(
        &divided_strip(),
        &[&[21]],
        Some(&axis((0.0, 1.0), (1.0, 0.0))),
    );
    assert_eq!(regions.len(), 1);
}

#[test]
fn a_neighbour_across_a_later_curve_on_the_other_side_of_the_axis_stays_out() {
    let regions = mirrored(
        &mirrored_halves(),
        &[&[21]],
        Some(&axis((0.0, 0.0), (1.0, 0.0))),
    );
    assert_eq!(regions.len(), 1);
}

#[test]
fn a_ring_with_one_face_fixes_the_side_of_the_others() {
    for (v, upper) in [(1.0, true), (-1.0, false)] {
        let mut specs = mirrored_halves();
        let last = specs.pop().unwrap();
        specs.splice(0..0, triangle(v));
        specs.push(last);
        let regions = mirrored(
            &specs,
            &[&[21], &[22, 23, 24]],
            Some(&axis((0.0, 0.0), (1.0, 0.0))),
        );
        assert_eq!(regions.len(), 2);
        assert_eq!(regions.iter().any(|curves| curves.contains(&32)), upper);
        assert_eq!(regions.iter().any(|curves| curves.contains(&35)), !upper);
    }
}

#[test]
fn faces_on_the_same_side_of_the_axis_leave_the_selection_native() {
    let regions = mirrored(
        &divided_strip(),
        &[&[21]],
        Some(&axis((0.0, 5.0), (1.0, 0.0))),
    );
    assert!(regions.is_empty());
}

#[test]
fn faces_that_the_axis_crosses_leave_the_selection_native() {
    let regions = mirrored(
        &divided_strip(),
        &[&[21]],
        Some(&axis((2.0, 0.0), (0.0, 1.0))),
    );
    assert!(regions.is_empty());
}

#[test]
fn faces_that_mirror_about_no_known_axis_leave_the_selection_native() {
    let regions = mirrored(&divided_strip(), &[&[21]], None);
    assert!(regions.is_empty());
}
