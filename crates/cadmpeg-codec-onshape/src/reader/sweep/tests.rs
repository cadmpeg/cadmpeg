// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_core::json;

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
fn clamped_spline_endpoints_use_the_end_poles() {
    use super::super::sketch::SolvedGeometry;
    use cadmpeg_ir::math::Point2;
    let entity = SolvedEntity {
        id: SketchEntityId::mint("synthetic:model:entity#spline").unwrap(),
        construction: false,
        endpoint_refs: Vec::new(),
        geometry: SolvedGeometry::Nurbs {
            degree: json!(1),
            knots: vec![json!(0.0), json!(0.0), json!(1.0), json!(1.0)],
            points: vec![Point2 { u: 2.0, v: 3.0 }, Point2 { u: 4.0, v: 5.0 }],
        },
    };
    assert_eq!(endpoints(&entity).unwrap(), [[2.0, 3.0], [4.0, 5.0]]);
}
