// SPDX-License-Identifier: Apache-2.0
//! The wall side of a thin Extrude whose profile group lists other members
//! beside its sketch-profile operand.

use super::*;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeWall;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use DesignExtrudeWallLocation::{Center, Side1, Side2};

const ASSUMED: F3dLossCode = F3dLossCode::FeatureExtrudeProfileMemberAssumed;
const OWNER: u32 = 20;

/// A thin extrusion whose profile group lists `members`, with a wall at
/// `location`, and the sketch of its operand at 101. The member at 121 is a
/// body face.
fn thin(members: &[u32], location: DesignExtrudeWallLocation) -> (Document, SketchId) {
    let mut document = length(over_face(DISTANCE, UP, false), "AlongDistance", 8.0);
    let sketch = add_sketch(&mut document);
    let side = |location, owner| DesignExtrudeWall {
        location,
        location_offset: 0,
        owner,
    };
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.extrude_mut().unwrap().extrude_walls = Some(DesignExtrudeWalls {
        thin: true,
        thin_offset: 0,
        sides: [side(location, Some(OWNER)), side(Side1, None)],
    });
    document.records.design_construction_operand_groups =
        vec![group(0, 100, members, DesignOperandRole::PROFILE)];
    (wall(document, "Side1WallThickness", OWNER, 1.0), sketch)
}

/// [`thin`], where the operand selects one region. The region comes from the
/// states of the design where `shown`, and from the operand record otherwise.
fn thin_region(members: &[u32], location: DesignExtrudeWallLocation, shown: bool) -> Stated {
    let (mut document, sketch) = thin(members, location);
    let selected = cadmpeg_core::json!({"sketch": sketch, "regions": [{
        "outer": [{"entity": "f3d:model:sketch-entity#rim"}], "holes": []
    }]});
    let selection = cadmpeg_core::json!({
        "record_index": 11, "byte_offset": 0, "class_tag": "301", "region_count_offset": 0,
        "regions": [], "companion_class_tag": "302", "companion_byte_offset": 0
    });
    let scope = &mut document.records.design_parameter_scopes[0];
    let operand = scope.extrude_mut().unwrap().extrude_profile.as_mut();
    operand.unwrap().region_selection = Some(json::from_value(selection).unwrap());
    if shown {
        scope.swept_selection = Some(DesignSweptSelection {
            profile: Some(DesignSelectedProfile::Regions(
                json::from_value(selected).unwrap(),
            )),
            axis: None,
            axis_sense: None,
            axis_stored: false,
            inferred: false,
        });
    } else {
        scope.profile_regions = json::from_value(cadmpeg_core::json!([{
            "record_index": 101, "selected": selected
        }]))
        .unwrap();
    }
    document.stated()
}

/// The thickness of the wall of `stated`.
fn thickness(stated: &Stated) -> &Thickness {
    let Some(BodyForm::Thin(wall)) = body(stated) else {
        panic!("expected a thin wall, got {:?}", body(stated))
    };
    &wall.thickness
}

/// Whether `stated` keeps the wall location as a native option.
fn has_native_location(stated: &Stated) -> bool {
    extrude(stated)
        .native_options
        .contains_key(&cadmpeg_ir::codec_name!("f3d:side1_wall_location"))
}

fn one_side(side: WallSide) -> Thickness {
    Thickness::OneSide {
        value: Some(parameter(1)),
        side: Some(side),
    }
}

/// A body face is a closed profile, as a sketch region is.
#[test]
fn a_face_beside_a_region_keeps_the_side_of_the_wall() {
    for shown in [false, true] {
        for members in [&[101][..], &[101, 121], &[121, 101]] {
            for (location, side) in [(Side1, WallSide::Inside), (Side2, WallSide::Outside)] {
                let stated = thin_region(members, location, shown);
                assert_eq!(picks(&extrude(&stated).profile).len(), members.len());
                assert_eq!(*thickness(&stated), one_side(side));
                assert!(!has_native_location(&stated));
                assert!(!stated.noted(ASSUMED), "{members:?}");
                assert!(stated.complete(), "{:?}", stated.losses);
            }
        }
    }
}

/// Whether a member whose record is not read is a closed profile is not known.
/// A centered wall has no side.
#[test]
fn an_unread_member_beside_a_region_makes_the_side_of_the_wall_an_assumption() {
    for shown in [false, true] {
        for (location, side) in [(Side1, WallSide::Inside), (Side2, WallSide::Outside)] {
            let stated = thin_region(&[101, 141], location, shown);
            assert_eq!(*thickness(&stated), one_side(side));
            assert!(noted_with(&stated, ASSUMED, "[141]"));
            assert!(!has_native_location(&stated));
        }
        let centered = thin_region(&[101, 141], Center, shown);
        assert_eq!(*thickness(&centered), Thickness::Symmetric(parameter(1)));
        assert!(!centered.noted(ASSUMED));
    }
}

/// The wall of an open chain keeps its side beside a face, which is no curve
/// of the chain.
#[test]
fn a_face_beside_a_chain_of_curves_keeps_the_side_of_the_wall() {
    for (members, assumed) in [(&[101][..], false), (&[121, 101], true)] {
        for (location, side) in [(Side1, WallSide::Left), (Side2, WallSide::Right)] {
            let (mut document, _) = thin(members, location);
            let line: PlanarCurve = cadmpeg_test_support::design::line([0.0, 0.0], [4.0, 0.0]);
            let entity = &mut document.sketches.entities[0];
            entity.definition = EntityDefinition::Free(line);
            let curve = entity.id.clone();
            document.records.design_parameter_scopes[0].swept_selection =
                Some(DesignSweptSelection {
                    profile: Some(DesignSelectedProfile::Entities(vec![curve])),
                    axis: None,
                    axis_sense: None,
                    axis_stored: false,
                    inferred: false,
                });
            let stated = document.stated();
            assert_eq!(*thickness(&stated), one_side(side));
            assert_eq!(noted_with(&stated, ASSUMED, "[121]"), assumed);
        }
    }
}
