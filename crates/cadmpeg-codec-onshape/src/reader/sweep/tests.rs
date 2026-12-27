// SPDX-License-Identifier: Apache-2.0
use super::*;

#[test]
fn connectivity_budget_refuses_work_before_curve_lookup() {
    let count = 1_001;
    let entities = (0..count)
        .map(|index| SketchEntityId::mint(format!("synthetic:model:entity#curve-{index}")).unwrap())
        .collect::<Vec<_>>();
    assert_eq!(
        order_path(&entities, &[]).unwrap_err().cause,
        Cause::PathBudget
    );
}

#[test]
fn order_path_chains_two_sketch_curves_meeting_within_modelling_tolerance() {
    use super::super::id;
    use super::super::sketch::{SketchFrame, SolvedEntity, SolvedGeometry, SolvedSketch};
    use cadmpeg_ir::design::ids::SketchId;

    let first_id = SketchEntityId::mint(id("entity", "s1/l1")).unwrap();
    let second_id = SketchEntityId::mint(id("entity", "s2/l2")).unwrap();
    let s1 = SolvedSketch {
        id: SketchId::mint(id("sketch", "s1")).unwrap(),
        owner: id("feature", "s1"),
        name: None,
        frame: SketchFrame {
            origin: [0.0, 0.0, 0.0],
            normal: [0.0, 0.0, 1.0],
            u_axis: [1.0, 0.0, 0.0],
        },
        entities: vec![SolvedEntity {
            id: first_id.clone(),
            construction: false,
            endpoint_refs: Vec::new(),
            conic: None,
            geometry: SolvedGeometry::Line {
                start: Point2 { u: 0.0, v: 0.0 },
                end: Point2 { u: 10.0, v: 0.0 },
            },
        }],
        carriers: Vec::new(),
        relations: Vec::new(),
        unread: false,
    };
    let s2 = SolvedSketch {
        id: SketchId::mint(id("sketch", "s2")).unwrap(),
        owner: id("feature", "s2"),
        name: None,
        frame: SketchFrame {
            origin: [10.0, 1e-7, 0.0],
            normal: [0.0, -1.0, 0.0],
            u_axis: [1.0, 0.0, 0.0],
        },
        entities: vec![SolvedEntity {
            id: second_id.clone(),
            construction: false,
            endpoint_refs: Vec::new(),
            conic: None,
            geometry: SolvedGeometry::Line {
                start: Point2 { u: 0.0, v: 0.0 },
                end: Point2 { u: 0.0, v: 10.0 },
            },
        }],
        carriers: Vec::new(),
        relations: Vec::new(),
        unread: false,
    };
    let (ordered, _) = order_path(&[first_id.clone(), second_id.clone()], &[s1, s2]).unwrap();
    assert_eq!(ordered, vec![first_id, second_id]);
}
