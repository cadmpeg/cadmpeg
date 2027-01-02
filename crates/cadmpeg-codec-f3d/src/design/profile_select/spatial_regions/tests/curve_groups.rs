// SPDX-License-Identifier: Apache-2.0
//! Extrudes whose profile group selects curves of a spatial Sketch.

use crate::design::scope_histories::ScopeHistories;
use crate::design::scope_members::Operands;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::report::loss::LossNote;

use super::{fixture_of, lifted, OWNER, STREAM, TOLERANCE, UP};
use crate::design::extrude_travel::TravelSides;
use crate::design::profile_select::tests::selection_fixtures::loop_selection;
use crate::design::profile_select::{
    bind_extrude_profile_selections, EntitySelectionPathResolution, ExtrudeBindInputs,
    ExtrudeProfileResolution, ProfileGeometryWork, SketchCurveSelectionResolution,
};
use crate::design::profiles::{PlanarProfileRef, ProfileRef};
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::feature::scope::{DesignParameterScope, DesignScopePayload};
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandRole;
use cadmpeg_f3d_native::records::topology::entity_selection::DesignProfileCurveSelection;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

const SCOPE: u32 = 7;
const GROUP: u32 = 99;
const SQUARE: &[u64] = &[3, 1, 4, 2];
const CIRCLE: &[u64] = &[5];

/// One selection of one outer loop for each of `loops`.
fn selections(loops: &[&[u64]]) -> Vec<DesignProfileCurveSelection> {
    loops
        .iter()
        .zip(0_u32..)
        .map(|(primaries, ordinal)| {
            let mut selection = loop_selection(110 + ordinal, ordinal, primaries, true);
            selection.id = format!("{STREAM}:selection#{}", 110 + ordinal);
            selection.group_record_index = GROUP;
            selection
        })
        .collect()
}

/// The profile that an Extrude with a profile group of `role` and `selections`
/// binds, whether it is inferred, and its losses. The profiles of the fixture
/// Sketch have the normal `normal` and lie at `height` over its plane.
fn bound(
    role: DesignOperandRole,
    selections: &[DesignProfileCurveSelection],
    normal: Vector3,
    height: f64,
) -> (ProfileRef, bool, Vec<LossNote>) {
    let placements = [crate::test_support::region_selection::sketch_placement()];
    let (mut sketch, mut entities, identities) = fixture_of(
        &crate::record_ids::neutral_spatial_sketch_id(&placements[0]),
    );
    for profile in &mut sketch.profiles {
        profile.normal = cadmpeg_ir::scalar::UnitVector3::normalized(normal).unwrap();
        profile.origin =
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, height)).unwrap();
    }
    for entity in &mut entities {
        entity.geometry = lifted(&entity.geometry, height);
    }
    let spatial_sketches = [sketch];
    let members: Vec<_> = selections
        .iter()
        .map(|selection| selection.record_index)
        .collect();
    let groups = [crate::test_support::extrusion::group(
        SCOPE,
        GROUP,
        &members,
        DesignConstructionOperandRole::Other(role),
    )];
    let scope = DesignParameterScope::try_empty(
        &format!("{STREAM}:scope#{SCOPE}"),
        DesignScopePayload::Extrude(None),
        SCOPE,
    )
    .unwrap();
    let mut extrusion = crate::test_support::extrusion::new_body(
        &scope,
        ProfileRef::Planar(PlanarProfileRef::Native(groups[0].id.clone())),
    );
    extrusion.travel.sides = TravelSides::One(crate::test_support::extrusion::distance(1.0));
    let work = ProfileGeometryWork::new();
    let losses = crate::test_support::with_decode_context(|ctx| {
        bind_extrude_profile_selections(
            std::slice::from_mut(&mut extrusion),
            &ExtrudeBindInputs {
                groups: &[],
                members: &[],
                sketches: &[],
                curve_resolution: &SketchCurveSelectionResolution {
                    groups: &crate::design::scope_members::ScopeGroups::of(&groups),
                    paths: EntitySelectionPathResolution {
                        operands: Operands::held(&[]),
                        profile_curves: selections,
                        placements: &placements,
                        curve_identities: &identities,
                        sketches: &[],
                        sketch_entities: &[],
                        spatial_sketches: &spatial_sketches,
                        spatial_sketch_entities: &entities,
                    },
                },
                resolution: ExtrudeProfileResolution {
                    entities: &[],
                    spatial_sketches: &spatial_sketches,
                    spatial_entities: &entities,
                    histories: &[],
                    scope_histories: &ScopeHistories::default(),
                    linear_tolerance: TOLERANCE,
                    angular_tolerance: 1.0e-9,
                    profile_work: &work,
                    ctx,
                },
            },
            &cadmpeg_f3d_native::history_records::state_index::StateRowsStore::default(),
        )
        .unwrap()
    });
    (extrusion.profile, extrusion.inferred, losses)
}

fn assert_codes(losses: &[LossNote], expected: &[F3dLossCode], name: &str) {
    assert!(
        losses
            .iter()
            .map(|loss| loss.code.clone())
            .eq(expected.iter().map(|code| code.kind())),
        "{name}: {losses:?}"
    );
}

#[test]
fn the_curve_selections_of_a_profile_group_name_the_profiles_of_a_spatial_sketch() {
    let sketch = crate::record_ids::neutral_spatial_sketch_id(
        &crate::test_support::region_selection::sketch_placement(),
    );
    for (name, loops, expected) in [
        ("a square", &[SQUARE][..], vec![0]),
        ("a circle", &[CIRCLE][..], vec![1]),
        ("two loops", &[CIRCLE, SQUARE][..], vec![1, 0]),
        ("one loop twice", &[SQUARE, SQUARE][..], vec![0]),
    ] {
        let (profile, inferred, losses) =
            bound(DesignOperandRole::PROFILE, &selections(loops), UP, 0.0);
        assert_eq!(
            profile,
            ProfileRef::spatial_sketch_profiles(sketch.clone(), expected).unwrap(),
            "{name}"
        );
        assert!(inferred, "{name}: no transition certifies the profiles");
        assert_codes(
            &losses,
            &[F3dLossCode::FeatureSpatialProfileTransitionAssumed],
            name,
        );
    }
}

#[test]
fn a_profile_group_off_the_sketch_plane_binds_as_one_on_it() {
    let (profile, _, losses) = bound(DesignOperandRole::PROFILE, &selections(&[SQUARE]), UP, 12.0);
    assert!(matches!(profile, ProfileRef::SpatialSketchProfiles { .. }));
    assert_codes(
        &losses,
        &[F3dLossCode::FeatureSpatialProfileTransitionAssumed],
        "off the plane",
    );
}

#[test]
fn a_profile_group_that_names_no_whole_profiles_stays_native() {
    let square = || selections(&[SQUARE]);
    let edited = |edit: fn(&mut DesignProfileCurveSelection)| {
        let mut edited = square();
        edit(&mut edited[0]);
        edited[0].identity_end_offset = edited[0].lists_end().unwrap();
        edited
    };
    let solid = DesignOperandRole::PROFILE;
    for (name, role, selected, normal) in [
        ("an open run", solid, selections(&[&[1, 2, 3]]), UP),
        ("an absent curve", solid, selections(&[&[1, 2, 3, 99]]), UP),
        (
            "a piece of a curve",
            solid,
            edited(|selection| {
                selection.groups[0].region[0].entries[1].entry_fields = [0, 1, 2];
            }),
            UP,
        ),
        (
            "a region with a hole",
            solid,
            edited(|selection| {
                let mut hole = loop_selection(110, 0, CIRCLE, false).groups[0].region[0].clone();
                hole.entries[0].primary_id_offset = 588 + 4 * 40 + 5;
                selection.groups[0].region.push(hole);
            }),
            UP,
        ),
        (
            "another Sketch",
            solid,
            edited(|selection| selection.owner_text = (OWNER + 1).to_string()),
            UP,
        ),
        (
            "a surface profile",
            DesignOperandRole::ROLE_0X43,
            square(),
            UP,
        ),
        (
            "a turned plane",
            solid,
            square(),
            Vector3::new(1.0, 0.0, 0.0),
        ),
    ] {
        let (profile, inferred, losses) = bound(role, &selected, normal, 0.0);
        assert!(
            matches!(profile, ProfileRef::Planar(PlanarProfileRef::Native(_))),
            "{name}: {profile:?}"
        );
        assert!(!inferred, "{name}");
        assert_codes(
            &losses,
            &[F3dLossCode::FeatureProfileRegionUnresolved],
            name,
        );
    }
}
