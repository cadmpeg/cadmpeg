// SPDX-License-Identifier: Apache-2.0
//! The helix axes that the decode of a stored state states.

use super::*;

/// A topology that holds one helix procedural curve named `name`.
fn helix(name: &str) -> Topology {
    use cadmpeg_ir::geometry::helix::{HelixCurveConstruction, HelixFrame};
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, ProceduralCurve};
    use cadmpeg_ir::ids::{CurveId, ProceduralCurveId};
    use cadmpeg_ir::math::Vector3;
    let definition = HelixCurveConstruction::try_new(
        [0.0, 1.0],
        HelixFrame {
            center: Point3::new(0.0, 0.0, 0.0),
            major: Vector3::new(1.0, 0.0, 0.0),
            minor: Vector3::new(0.0, 1.0, 0.0),
            pitch: Vector3::new(0.0, 0.0, -1.0e-9),
            axis: Vector3::new(0.0, 0.0, 1.0),
        },
        0.0,
        None,
    )
    .expect("a helix");
    let construction = ProceduralCurveId::mint(format!("f3d:brep:procedural_curve#{name}"))
        .expect("identity grammar");
    Topology {
        curves: vec![Curve {
            id: CurveId::mint(format!("f3d:brep:entity#{name}")).expect("identity grammar"),
            geometry: CurveGeometry::Procedural {
                construction: construction.clone(),
                cache: None,
            },
            parameter_range: None,
            source_object: None,
        }],
        procedural_curves: vec![ProceduralCurve::new(
            construction,
            ProceduralCurveDefinition::Helix(definition),
        )],
        ..Topology::default()
    }
}

#[test]
fn a_stored_state_that_states_a_helix_with_an_assumed_axis_charges_a_loss_keyed_by_its_evaluation()
{
    let design = design(&["a", "b", "c"], "c", Vec::new());
    for (head, charged) in [(Topology::default(), true), (helix("own"), false)] {
        let state = StateRecords {
            helix_axes_assumed: 2,
            ..records(helix("own"))
        };
        let outcome = run(
            &design,
            vec![
                bound(0, 1, None),
                bound(0, 2, Some(1)),
                bound(0, 3, Some(2)),
            ],
            &[Stored {
                name: "BREP.x",
                states: &[1, 2, 3],
            }],
            &[Ok(read(
                3,
                head,
                vec![
                    (want(2, &[]), Ok(state)),
                    (want(1, &[]), Ok(records(Topology::default()))),
                ],
            ))],
            &[Consumed::default()],
            &no_fidelity(),
        );
        let [b, _] = outcome.evaluations.as_slice() else {
            panic!("two evaluations: {:#?}", outcome.evaluations);
        };
        let charges = outcome
            .losses
            .iter()
            .filter(|loss| loss.code == F3dLossCode::HelixAxisAssumed.kind())
            .collect::<Vec<_>>();
        if charged {
            let [loss] = charges.as_slice() else {
                panic!("one loss: {:#?}", outcome.losses);
            };
            assert!(
                loss.message
                    .starts_with(&format!("{}: 2 helix curve record(s) ", b.id)),
                "{}",
                loss.message
            );
        } else {
            assert!(charges.is_empty(), "{charges:#?}");
        }
    }
}
