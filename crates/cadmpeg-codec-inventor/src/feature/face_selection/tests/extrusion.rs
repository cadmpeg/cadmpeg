// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn extrusion_face_items_join_only_admitted_sampled_naming_faces() {
    use crate::feature::maps::{BodyOperand, ProfileRead};
    use crate::feature::operation::{
        BodyBoolean, Extent, ExtrudeOrigin, FaceSelection, Side, Termination,
    };
    use cadmpeg_ir::math::{Point3, Vector3};

    for (solid, two_sides) in [(true, false), (false, false), (true, true), (false, true)] {
        for case in 0..6 {
            let ctx = context();
            let (mut inventory, mut feature) = fixture(&ctx, [&[41], &[43]]);
            let native = inventory.properties[1].id();
            let end = Side {
                termination: Termination::ToFace {
                    native: native.clone(),
                    source: FaceSelection::Item,
                },
                draft: None,
            };
            let extent = if two_sides {
                Extent::Two {
                    first: Side {
                        termination: Termination::ThroughAll,
                        draft: None,
                    },
                    second: end,
                }
            } else {
                Extent::One(end)
            };
            feature.operation = Operation::Extrude {
                profile_normal: None,
                profile: ProfileRead::Native("profile".into()),
                direction: cadmpeg_ir::scalar::UnitVector3::Z_AXIS,
                origin: ExtrudeOrigin::ProfilePlane,
                extent: Box::new(extent),
                op: BodyBoolean::Cut,
                solid,
                bodies: BodyOperand::set(Vec::new()),
            };
            let token = inventory.features[0]
                .identity
                .segment_token
                .as_str()
                .to_owned();
            let face = inventory
                .edge_inputs
                .faces
                .get_mut(&(token, 41))
                .expect("face");
            face.sample = Some(InlineSurface::Plane(
                PlaneSurface::try_new(
                    Point3::new(0.0, 0.0, 10.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .expect("plane"),
            ));
            match case {
                0 => {}
                1 => face.state = 2,
                2 => {
                    face.state = 2;
                    face.owners.push(6);
                }
                3 => face.form = SelectorForm::Direct,
                4 => face.item = 22,
                5 => {
                    face.surface = Surface::Other;
                    face.sample = None;
                }
                _ => panic!("unknown case {case}"),
            }
            project(&ctx, std::slice::from_mut(&mut feature), &inventory).expect("project");
            let joined = feature.operation.all_faces();
            assert_eq!(!joined.is_empty(), case < 2, "case {case}, solid {solid}");
            if case < 2 {
                let FaceRead::Historical {
                    faces,
                    native: actual,
                    ..
                } = joined[0]
                else {
                    panic!("joined face")
                };
                assert_eq!(actual, &native);
                assert_eq!(faces[0].selector, 41);
                assert!(faces[0].sample.is_some());
                assert!(native_losses(std::slice::from_ref(&feature)).is_empty());
                let notes = assumption_losses(std::slice::from_ref(&feature), &inventory);
                assert!(notes.iter().any(
                    |note| note.code.local_code() == "feature.face-join-input-revision-assumed"
                ));
                assert_eq!(
                    notes
                        .iter()
                        .any(|note| note.code.local_code() == "feature.face-join-state-assumed"),
                    case == 1
                );
            } else {
                assert!(native_losses(std::slice::from_ref(&feature))
                    .iter()
                    .any(|note| note.code.local_code() == "feature.extrusion-target-face-native"));
            }
        }
    }
}
