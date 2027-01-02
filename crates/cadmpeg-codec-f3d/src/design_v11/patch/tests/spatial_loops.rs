// SPDX-License-Identifier: Apache-2.0
//! The boundary loops that a patch picks in a spatial Sketch.

use super::*;
use crate::design_v11::body::tests::{picks, records, SCOPE, STREAM};
use cadmpeg_f3d_native::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};
use cadmpeg_f3d_native::records::topology::entity_selection::{
    DesignProfileCurveEntry, DesignProfileCurveLoop, DesignProfileCurveSelection,
    DesignProfileRegionGroup,
};
use cadmpeg_ir::design::evaluation::EvaluationStatus;
use cadmpeg_ir::design::ids::SpatialSketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, EntityDefinition, SketchEntity, SketchSolve, SpatialCurve, SpatialSketch,
};
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picked};
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{
    IncreasingParameterInterval, OrthonormalFrame3, PositiveLength, UnitVector3,
};

const SKETCH: u32 = 42;

/// The corners of two triangles that share the side between the second and the
/// third corner.
const CORNERS: [[f64; 3]; 4] = [
    [0.0, 0.0, 0.0],
    [6.0, 0.0, 1.0],
    [0.0, 5.0, 2.0],
    [7.0, 6.0, 9.0],
];

fn corner(index: usize) -> FinitePoint3 {
    let [x, y, z] = CORNERS[index];
    FinitePoint3::new(Point3::new(x, y, z)).unwrap()
}

fn side(start: usize, end: usize) -> BoundedCurve {
    BoundedCurve::segment(corner(start), corner(end)).unwrap()
}

fn circle(range: Option<[f64; 2]>) -> BoundedCurve {
    let frame = OrthonormalFrame3::from_units(
        UnitVector3::normalized(Vector3::new(0.0, 0.0, 1.0)).unwrap(),
        UnitVector3::normalized(Vector3::new(1.0, 0.0, 0.0)).unwrap(),
    )
    .unwrap();
    BoundedCurve {
        range: range.map(|range| IncreasingParameterInterval::new(range).unwrap()),
        ..BoundedCurve::new(InlineCurve::Circle(CircleCurve::new(
            corner(0),
            frame,
            PositiveLength::new(3.0).unwrap(),
        )))
    }
}

fn selection(record: u32, group: u32, curves: &[u64]) -> DesignProfileCurveSelection {
    let entries = (0_u64..)
        .zip(curves)
        .map(|(index, primary)| DesignProfileCurveEntry {
            primary_id: *primary,
            primary_id_offset: 588 + 40 * index,
            secondary_id: 0,
            entry_fields: [1, 1, 1],
            assumed_kind: None,
        });
    let mut selection = DesignProfileCurveSelection {
        id: format!("{STREAM}:design-profile-curve-selection#{record}"),
        scope_record_index: SCOPE,
        group_record_index: group,
        group_member_ordinal: 0,
        record_index: record,
        byte_offset: 100,
        owner_text: SKETCH.to_string(),
        owner_text_offset: 200,
        sketch_scope_record_index: 60,
        sketch_scope_offset: 300,
        scope_sketch_containers: Vec::new(),
        identity_record_offset: 500,
        identity_end_offset: 0,
        lost_reference_records: Vec::new(),
        groups: vec![DesignProfileRegionGroup {
            region: vec![DesignProfileCurveLoop {
                outer: true,
                entries: entries.collect(),
            }],
            further: Vec::new(),
        }],
    };
    selection.identity_end_offset = selection.lists_end().unwrap();
    selection
}

fn curve_id(primary: u64) -> SpatialSketchEntityId {
    SpatialSketchEntityId::mint(format!("synthetic:test:spatial-entity#{primary}")).unwrap()
}

/// A patch with one boundary group for each list of `loops`, in a spatial
/// Sketch of `curves`, whose identities count from 1.
fn document(curves: &[BoundedCurve], loops: &[&[u64]]) -> Document {
    let groups = (0_u32..).zip(loops).map(|(index, _)| 100 + 10 * index);
    let groups = groups.collect::<Vec<_>>();
    let mut references = groups
        .iter()
        .flat_map(|record| [*record, record + 1])
        .collect::<Vec<_>>();
    references.push(190);
    let mut document = Document::new([patch_scope(&references, 400)]).groups(
        (0_u32..).zip(&groups).map(|(index, record)| {
            group(
                2 * index,
                *record,
                &[record + 1],
                DesignOperandRole::PROFILE,
            )
        }),
    );
    let placement = DesignSketchPlacement {
        id: format!("{STREAM}:design-sketch-placement#100"),
        scope_record_index: None,
        entity_id: format!("Sketch_{SKETCH}").try_into().unwrap(),
        display_name: None,
        visibility: None,
        class_tag: "400".to_owned().try_into().unwrap(),
        record_index: SKETCH,
        paired_class_tag: "400".to_owned().try_into().unwrap(),
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
    };
    let sketch = crate::record_ids::neutral_spatial_sketch_id(&placement);
    document.sketches.spatial = vec![SpatialSketch::new(
        sketch.clone(),
        document.id(),
        SketchSolve::new(EvaluationStatus::Current),
    )];
    let records = &mut document.records;
    records.design_sketch_placements = vec![placement];
    records.design_profile_curve_selections = groups
        .iter()
        .zip(loops)
        .map(|(record, curves)| selection(record + 1, *record, curves))
        .collect();
    for (primary, curve) in (1_u64..).zip(curves) {
        let record = u32::try_from(primary).unwrap() + 700;
        let native = format!("{STREAM}:sketch-curve-identity#{record}");
        records
            .sketch_curve_identities
            .push(crate::test_support::sketch_curve_identity(
                native.clone(),
                record,
                SKETCH,
                "450",
                primary,
                0,
            ));
        document.sketches.spatial_entities.push(SketchEntity {
            native_ref: cadmpeg_ir::native::native_record_id(&native),
            ..SketchEntity::new(
                curve_id(primary),
                sketch.clone(),
                EntityDefinition::Free(SpatialCurve::Bounded(curve.clone())),
            )
        });
    }
    document
}

fn profile(stated: &Stated) -> &[Picked] {
    let PatchBounds::Profile(profile) = &patch(stated).bounds else {
        panic!("expected a profile")
    };
    picks(profile)
}

fn targets(stated: &Stated) -> Vec<&PickTarget> {
    profile(stated).iter().map(|pick| &pick.target).collect()
}

fn is_within_the_sketch(target: &PickTarget) -> bool {
    matches!(
        target,
        PickTarget::Native {
            within: Some(NativeOwner::SpatialSketch(_))
        }
    )
}

fn two_triangles() -> [BoundedCurve; 5] {
    [side(0, 1), side(1, 2), side(2, 0), side(2, 3), side(3, 1)]
}

#[test]
fn one_loop_is_the_curves_of_the_sketch_in_the_order_of_the_loop() {
    let cases: [(Vec<BoundedCurve>, &[u64], &[u64]); 3] = [
        (two_triangles().to_vec(), &[3, 2, 1], &[3, 1, 2]),
        (vec![circle(None)], &[1], &[1]),
        (
            vec![
                circle(Some([0.0, 1.0])),
                circle(Some([1.0, std::f64::consts::TAU])),
            ],
            &[1, 2],
            &[1, 2],
        ),
    ];
    for (curves, stored, expected) in cases {
        let stated = document(&curves, &[stored]).stated();
        let expected = expected
            .iter()
            .map(|primary| PickTarget::SpatialSketchEntity(curve_id(*primary)))
            .collect::<Vec<_>>();
        assert_eq!(targets(&stated), expected.iter().collect::<Vec<_>>());
        assert!(!stated.native("bounds"));
    }
}

#[test]
fn loops_with_a_common_curve_are_native_picks_with_the_carriers_of_their_curves() {
    let curves = two_triangles();
    let loops: [&[u64]; 2] = [&[1, 2, 3], &[4, 5, 2]];
    let stated = document(&curves, &loops).stated();
    let picks = profile(&stated);
    assert_eq!(records(picks), [101, 111]);
    for (pick, stored) in picks.iter().zip(loops) {
        assert!(is_within_the_sketch(&pick.target), "{pick:?}");
        let expected = stored
            .iter()
            .map(|primary| {
                curves[usize::try_from(*primary).unwrap() - 1]
                    .carrier
                    .clone()
            })
            .collect::<Vec<_>>();
        let witness = pick.witness.as_ref().unwrap();
        assert_eq!(witness.curves, expected);
        assert_eq!(pick.resolved, None);
    }
    assert!(!stated.native("bounds"));
}

#[test]
fn a_selection_that_is_no_closed_loop_of_whole_curves_states_no_geometry() {
    type Spoil = fn(&mut DesignProfileCurveSelection);
    let spoil: [(&str, Spoil); 6] = [
        ("an open chain", |held| *held = selection(101, 100, &[1, 2])),
        ("a curve that branches the loop", |held| {
            *held = selection(101, 100, &[1, 2, 3, 4]);
        }),
        ("a curve that the Sketch lacks", |held| {
            *held = selection(101, 100, &[1, 2, 9]);
        }),
        ("a curve that stands twice", |held| {
            *held = selection(101, 100, &[1, 1]);
        }),
        ("a piece of a curve", |held| {
            held.groups[0].region[0].entries[0].entry_fields = [1, 1, 2];
        }),
        ("a lost reference", |held| {
            held.lost_reference_records = vec![150];
        }),
    ];
    let cases: [&[&[u64]]; 2] = [&[&[1, 2, 3]], &[&[1, 2, 3], &[4, 5, 2]]];
    for (case, change) in spoil {
        for loops in cases {
            let mut document = document(&two_triangles(), loops);
            change(&mut document.records.design_profile_curve_selections[0]);
            let stated = document.stated();
            let picks = profile(&stated);
            assert_eq!(picks.len(), loops.len(), "{case}");
            assert!(is_within_the_sketch(&picks[0].target), "{case}");
            assert_eq!(picks[0].witness, None, "{case}");
            assert!(
                picks[1..].iter().all(|pick| pick.witness.is_some()),
                "{case}"
            );
            assert!(stated.native("bounds"), "{case}");
        }
    }
}

#[test]
fn a_loop_of_another_component_states_no_geometry() {
    let component =
        |key: &str| Some(ProductDefinitionId::mint(format!("f3d:model:component#{key}")).unwrap());
    for (key, same) in [("patch", true), ("other", false)] {
        let mut document = document(&two_triangles(), &[&[1, 2, 3]]);
        document.component = component("patch");
        document.spatial_sketch_component = component(key);
        let stated = document.stated();
        assert_eq!(stated.native("bounds"), !same, "{key}");
        assert_eq!(profile(&stated).len(), if same { 3 } else { 1 }, "{key}");
        assert_eq!(profile(&stated)[0].witness, None, "{key}");
    }
}
