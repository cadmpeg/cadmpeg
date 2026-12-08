use super::ownership_tests::relation_lane;
use super::project_spatial_relation_bindings;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::spatial_sketches::SpatialSketch;
use crate::records::relation_scalars::RelationScalars;
use crate::records::{FeatureInputOperand, FeatureInputOperandKind};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SpatialSketchId;

fn project_with_policy() {
    let sketch = SpatialSketch {
        id: SpatialSketchId::mint("synthetic:test:id#spatial-sketch").unwrap(),
        name: None,
        configuration: None,
        native_ref: Some("lane".into()),
    };
    let feature = Node {
        id: FeatureId::mint("synthetic:test:id#feature").unwrap(),
        name: None,
        suppressed: false,
        native_ref: "feature".into(),
        role: Role::SpatialSketch(Some(sketch.id.clone())),
        component: None,
        references: Vec::new(),
        repeats: None,
    };
    let mut lane = relation_lane();
    lane.relation_instances[0].scalars =
        RelationScalars::from_refs(vec!["scalar".into()], None, None).unwrap();
    lane.relation_instances[0].operands = vec![FeatureInputOperand {
        offset: 0,
        reference_ref: "reference".into(),
        kind: FeatureInputOperandKind::D6,
        entity_index: 0,
        entity_ref: None,
    }];
    let mut constraints = Vec::new();
    let mut entities = Vec::new();
    project_spatial_relation_bindings(
        &mut constraints,
        &mut entities,
        &[sketch],
        &[feature],
        &[],
        &[lane],
    );
    assert_eq!(constraints.len(), 1);
}

#[test]
fn spatial_relation_projection_emits_one_constraint() {
    project_with_policy();
}
