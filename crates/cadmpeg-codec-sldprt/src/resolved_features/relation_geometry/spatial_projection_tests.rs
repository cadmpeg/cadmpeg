use super::ownership_tests::relation_lane;
use super::project_spatial_relation_bindings;
use crate::design_read::spatial_sketches::SpatialSketch;
use crate::records::relation_scalars::RelationScalars;
use crate::records::{FeatureInputOperand, FeatureInputOperandKind};
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{
    Feature, FeatureContent, FeatureDefinition, FeatureId, FeatureOperation,
};
use cadmpeg_ir::sketches::SpatialSketchId;
use std::collections::BTreeMap;

fn project_with_policy() {
    let sketch = SpatialSketch {
        id: SpatialSketchId::mint("synthetic:test:id#spatial-sketch").unwrap(),
        name: None,
        configuration: None,
        native_ref: Some("lane".into()),
    };
    let feature = Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:id#feature").unwrap(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: FeatureEvaluation::from_definition(FeatureDefinition::Operation(
            FeatureOperation::SpatialSketch {
                sketch: Some(sketch.id.clone()),
            },
        )),
        native_ref: Some("feature".into()),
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
        &crate::test_support::design_read::nodes(&[feature]),
        &[],
        &[lane],
    );
    assert_eq!(constraints.len(), 1);
}

#[test]
fn spatial_relation_projection_emits_one_constraint() {
    project_with_policy();
}
