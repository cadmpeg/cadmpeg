// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn a_resolved_point_reference_with_unread_origin_passes_the_design_check() {
    use cadmpeg_ir::design::construction::ConstructionInput;
    use cadmpeg_ir::design::ops::shared::Locus;
    use cadmpeg_ir::design::selection::{Anchor, Selection};
    let mut ir = part_with_history(
        br#"<Keywords Name="Part"><Sketch Name="Sketch1" id="8"/><Feature Name="Pattern1" id="30"/></Keywords>"#,
        &[("moProfileFeature_c", "Sketch1", 8), ("moSketchPattern_c", "Pattern1", 30)],
    );
    let unread = Selection {
        at: Anchor::Input,
        picks: Picks::Unread,
        native: None,
    };
    let resolved = point(2.0, 3.0, 4.0);
    let reference = Construction::<kinds::Point> {
        inputs: vec![ConstructionInput {
            role: None,
            reference: Some(InputReference::Picks(unread.clone())),
            value: None,
            reversed: None,
        }],
        after: Vec::new(),
        solution: None,
        mode: None,
        resolved: Some(resolved),
        resolved_in: std::collections::BTreeMap::default(),
    };
    assert!(reference_unread(&reference));
    let feature = ir
        .design
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Pattern1"))
        .unwrap();
    let FeatureOperation::Pattern(pattern) = &mut feature.definition.operation else {
        panic!("pattern")
    };
    pattern.layout = PatternLayout::Points {
        points: unread,
        reference: Some(Locus::Point(Box::new(reference))),
    };
    assert_no_design_findings(&ir);
}

#[test]
fn a_sketch_pattern_projects_stated_point_picks_and_a_resolved_reference() {
    use crate::design_read::nodes::Role;
    use crate::design_read::sketches::{
        Helper, Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition, SketchPlacement,
    };
    use crate::resolved_features::patterns::SketchPattern;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
    use cadmpeg_ir::design::ops::shared::Locus;
    use cadmpeg_ir::math::Point2;

    let ir = part_with_history(
        br#"<Keywords Name="Part"><Sketch Name="Sketch1" id="8"/><Feature Name="Pattern1" id="30" Seeds="8"/></Keywords>"#,
        &[("moProfileFeature_c", "Sketch1", 8), ("moSketchPattern_c", "Pattern1", 30)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let datums = crate::resolved_features::datums::Datums::default();
    let mut nodes = crate::design_read::nodes::read(
        &native.feature_histories,
        &datums,
        &native.feature_input_lanes,
    )
    .unwrap();
    let sketch_id = SketchId::mint("synthetic:test:sketch#pattern").unwrap();
    let sketch_record = &native.feature_histories[0].features[0];
    nodes
        .iter_mut()
        .find(|node| node.native_ref == sketch_record.id)
        .unwrap()
        .role = Role::Sketch(Some(sketch_id.clone()));
    let entity_id = SketchEntityId::mint("synthetic:test:entity#point").unwrap();
    let mut helper = SketchEntity::new(
        SketchEntityId::mint("synthetic:test:entity#helper").unwrap(),
        sketch_id.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Point {
            position: Point2::new(9.0, 1.0),
        })
        .unwrap(),
    );
    helper.helper = Some(Helper::Stated);
    let line_id = SketchEntityId::mint("synthetic:test:entity#line").unwrap();
    let line = SketchEntity::new(
        line_id.clone(),
        sketch_id.clone(),
        SketchGeometry::try_from(SketchGeometryDefinition::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(3.0, 0.0),
        })
        .unwrap(),
    )
    .with_read_construction(true)
    .with_endpoint_refs(vec!["start".to_owned(), "end".to_owned()]);
    let read = crate::design_read::DesignRead {
        nodes,
        sketches: vec![Sketch {
            id: sketch_id.clone(),
            name: None,
            configuration: None,
            placement: SketchPlacement::try_resolved(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
            profiles: crate::design_read::sketches::SketchProfiles::default(),
            native_ref: None,
        }],
        sketch_entities: vec![
            SketchEntity::new(
                entity_id.clone(),
                sketch_id,
                SketchGeometry::try_from(SketchGeometryDefinition::Point {
                    position: Point2::new(5.0, 7.0),
                })
                .unwrap(),
            )
            .with_read_construction(false),
            helper,
            line,
        ],
        ..Default::default()
    };
    let resolved = point(1.0, 2.0, 3.0);
    let mut objects = objects(&native.feature_histories, &native.feature_input_lanes);
    objects
        .patterns
        .entry(native.feature_histories[0].features[1].id.clone())
        .or_default()
        .point_layouts
        .push(SketchPattern {
            at: 40,
            sketch: sketch_record,
            reference: resolved,
            stored_instances: Some(2),
        });
    let (timeline, _, typed) =
        super::super::typed_timeline_with_read(&ir, &native, None, objects, &read);
    let feature = timeline_feature(&timeline, "Pattern1");
    let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
        panic!("pattern")
    };
    let PatternLayout::Points {
        points,
        reference: Some(Locus::Point(reference)),
    } = &pattern.layout
    else {
        panic!("points")
    };
    assert_eq!(reference.resolved, Some(resolved));
    assert!(reference_unread(reference));
    assert!(
        matches!(&points.picks, Picks::Named(named) if named.as_slice()[0].target == PickTarget::SketchEntity(entity_id))
    );
    assert!(matches!(&points.picks, Picks::Named(named) if named.as_slice().len() == 1));
    let end = format!("{line_id}/end-point");
    assert!(typed
        .sketches
        .entities
        .iter()
        .any(|entity| entity.id.as_str() == end));
    assert!(typed.operations.iter().any(|note| note
        .message
        .contains("stored sketch points: 1; stored instances including seed: 2")));
    let mut checked = ir;
    checked.design.features = timeline.features;
    checked.design.sketches = typed.sketches.records;
    checked.design.sketch_entities = typed.sketches.entities;
    assert_no_design_findings(&checked);
}

#[test]
fn a_sketch_driven_pattern_names_each_unread_operand() {
    use super::super::dressup::{dressed, unread};

    dressed(
        ("Feature", "moSketchPattern_c"),
        &[],
        |_| Vec::new(),
        |feature, _, typed| {
            let message = unread(feature, typed);
            for operand in [
                "the sketch and ordered points of a sketch-driven pattern",
                "the way the reference point of a sketch-driven pattern was picked",
                "the skipped instances of a sketch-driven pattern",
                "the geometry-pattern switch of a sketch-driven pattern",
                "the seeds of a pattern",
            ] {
                assert!(message.contains(operand), "{operand}");
            }
            let FeatureOperation::Pattern(pattern) = &feature.definition.operation else {
                panic!("expected pattern")
            };
            assert!(matches!(pattern.layout, PatternLayout::Native(_)));
        },
    );
}
