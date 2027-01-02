// SPDX-License-Identifier: Apache-2.0
//! Extrudes whose lost target the end face that they make shows.

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::scalar::{FinitePoint2, PositiveLength};

use super::*;
use cadmpeg_f3d_native::records::feature::extrude::cap_profile::{
    DesignExtrudeCapCurve, DesignExtrudeCapProfile, DesignExtrudeCapRegion,
};
use cadmpeg_f3d_native::records::feature::extrude::limit_face::DesignExtrudeShownEnd;
use cadmpeg_f3d_native::records::feature::extrude::opposed_normal::DesignExtrudeOpposedNormal;
use cadmpeg_f3d_native::records::feature::owner::DesignScopeOwner;

const SHOWN: F3dLossCode = F3dLossCode::FeatureExtrudeEndFromStoredFaceAssumed;
const DIRECTION: F3dLossCode = F3dLossCode::FeatureExtrudeTargetDirectionAssumed;
const WORD: F3dLossCode = F3dLossCode::FeatureExtrudeTargetWordAssumed;
const EXTEND: F3dLossCode = F3dLossCode::FeatureExtrudeFaceExtendAssumed;

/// An Extrude to the target 131, which has no face. The end face of its step
/// lies at the height 12 or -12 mm, in the direction that `back` gives.
fn shown(back: bool) -> Document {
    let form = Form {
        reversed: back,
        ..to(DesignExtrudeExtent::OneSidedToFace)
    };
    let mut document = over_face(form, UP, false).groups([end(1, 130, 131)]);
    let height = if back { -12.0 } else { 12.0 };
    let scope = &mut document.records.design_parameter_scopes[0];
    scope.extrude_mut().unwrap().extrude_shown_end = Some(DesignExtrudeShownEnd {
        group_record_index: 130,
        record_index: 131,
        height: FiniteReal::new(height).unwrap(),
    });
    document
}

#[test]
fn a_lost_target_is_the_plane_of_the_end_face() {
    for back in [false, true] {
        let stated = shown(back).stated();
        let Limit::ToPlane(plane) = limits(&stated).1 else {
            panic!("a plane: {:?}", limits(&stated).1)
        };
        let resolved = plane.resolved.as_ref().unwrap();
        let height = if back { -12.0 } else { 12.0 };
        assert_eq!(resolved.origin.get(), Point3::new(0.0, 0.0, height));
        assert_eq!(Vector3::from(resolved.normal), UP);
        let [ConstructionInput {
            role: Some(role),
            reference: Some(InputReference::Picks(selection)),
            value: None,
            ..
        }] = plane.inputs.as_slice()
        else {
            panic!("one picked face: {plane:?}")
        };
        assert_eq!(role.relation, Relation::Coincident);
        assert_eq!(names(selection), [131]);
        assert_eq!(reversed(&stated), Some(back));
        assert!(stated.noted(SHOWN));
        for code in [DIRECTION, WORD, EXTEND] {
            assert!(!stated.noted(code), "{code:?}");
        }
    }
}

/// The profile plane that the states show is at the height 5.
#[test]
fn a_lost_target_is_the_plane_of_the_face_that_the_extrude_moves() {
    for (back, height) in [(false, 3.0), (true, -3.0)] {
        let form = Form {
            operation: if back {
                DesignExtrudeOperation::Cut
            } else {
                DesignExtrudeOperation::Join
            },
            reversed: back,
            ..to(DesignExtrudeExtent::OneSidedToFace)
        };
        let mut document = document(form).groups([end(1, 130, 131)]);
        let scope = &mut document.records.design_parameter_scopes[0];
        let extrude = scope.extrude_mut().unwrap();
        extrude.extrude_cap_profile = Some(DesignExtrudeCapProfile {
            origin: Point3::new(0.0, 0.0, 5.0),
            normal: UP,
            u_axis: Vector3::new(1.0, 0.0, 0.0),
            regions: vec![DesignExtrudeCapRegion {
                outer: vec![DesignExtrudeCapCurve {
                    curve: PlanarCurve::Circle {
                        center: FinitePoint2::ZERO,
                        radius: PositiveLength::try_from(2.0).unwrap(),
                    },
                    reversed: false,
                }],
                holes: Vec::new(),
            }],
        });
        extrude.extrude_shown_end = Some(DesignExtrudeShownEnd {
            group_record_index: 130,
            record_index: 131,
            height: FiniteReal::new(height).unwrap(),
        });
        let stated = document.stated();
        let Limit::ToPlane(plane) = limits(&stated).1 else {
            panic!("a plane: {:?}", limits(&stated).1)
        };
        let resolved = plane.resolved.as_ref().unwrap();
        assert_eq!(resolved.origin.get(), Point3::new(0.0, 0.0, 5.0 + height));
        assert_eq!(Vector3::from(resolved.normal), UP);
        assert_eq!(plane.inputs.len(), 1);
        assert_eq!(reversed(&stated), Some(back));
        assert!(stated.noted(SHOWN) && !stated.noted(DIRECTION));
    }
}

#[test]
fn an_end_face_that_does_not_show_the_target_leaves_it_a_pick() {
    type Change = fn(&mut Document);
    let changes: [(&str, Change); 3] = [
        ("another group", |document| {
            let scope = &mut document.records.design_parameter_scopes[0];
            let end = &mut scope.extrude_mut().unwrap().extrude_shown_end;
            end.as_mut().unwrap().group_record_index = 140;
        }),
        ("a profile normal against the Sketch", |document| {
            let scope = &mut document.records.design_parameter_scopes[0];
            scope.extrude_mut().unwrap().extrude_opposed_normal =
                Some(DesignExtrudeOpposedNormal {
                    normal: Vector3::new(0.0, 0.0, -1.0),
                    normal_offset: 18,
                    caps: None,
                });
        }),
        ("a Sketch of another component", |document| {
            use crate::design_v11::body::tests::scope_at;
            use cadmpeg_f3d_native::records::feature::scope::DesignFeatureKind;
            let records = &mut document.records;
            let mut sketch = scope_at(DesignFeatureKind::Sketch, 60);
            sketch.product_owner = Some(DesignScopeOwner::Document);
            records.design_parameter_scopes.push(sketch);
            records.design_sketch_placements[0].scope_record_index = Some(60);
        }),
    ];
    for (name, change) in changes {
        let mut document = shown(false);
        change(&mut document);
        let stated = document.stated();
        assert_eq!(names(target(limits(&stated).1).0), [131], "{name}");
        assert!(!stated.noted(SHOWN), "{name}");
        assert!(stated.noted(DIRECTION), "{name}");
    }

    let stated = length(shown(false), "Side1Offset", 2.0).stated();
    assert_eq!(names(target(limits(&stated).1).0), [131]);
    assert!(!stated.noted(SHOWN) && stated.noted(DIRECTION));
}
