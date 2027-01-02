// SPDX-License-Identifier: Apache-2.0

use super::labeled;
use crate::native::attach::attach_sketch_graph;
use crate::native::attach::extrude_makes_new_body;
use crate::native::attach::feature_projection::hole_package_projection;
use crate::native::attach::feature_projection::native_feature_parameters;
use crate::native::attach::feature_projection::simple_hole_operations;
use crate::native::attach::feature_projection::HoleGeometry;
use crate::native::attach::feature_projection::HolePackageSources;
use crate::native::attach::feature_projection::{label_definition, LabelSources};
use crate::native::attach::feature_projection::{selected_hole_operations, HoleOperationKind};
use crate::native::attach::index_last_by_id;
use crate::native::attach::sketch_id;
use crate::native::attach::AnnotationBuilder;
use crate::native::attach::SketchSources;
use crate::native::history::BodyWriterHistory;
use crate::native::operation::{ChamferSize, Definition, SketchEntityKind};
use cadmpeg_ir::annotations::StreamHandle;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

#[test]
fn ungrouped_simple_holes_follow_authoritative_history_order() {
    use crate::native::features::holes::FeatureSimpleHoleConstructionGroup;
    use crate::native::features::holes::FeatureSimpleHoleTemplate;
    use crate::native::features::holes::SimpleHoleEndTreatment;
    use crate::native::features::holes::SimpleHoleExtent;
    use crate::native::features::holes::SimpleHoleFamily;
    use crate::native::features::holes::SimpleHoleForm;

    let template = |operation_label: &str| FeatureSimpleHoleTemplate {
        id: format!("template-{operation_label}"),
        operation_label: operation_label.to_string(),
        payload_string: format!("payload-{operation_label}"),
        family: SimpleHoleFamily::GeneralHole,
        form: SimpleHoleForm::Simple,
        extent: SimpleHoleExtent::Through,
        start_treatment: SimpleHoleEndTreatment::Chamfer,
        end_treatment: SimpleHoleEndTreatment::Chamfer,
    };
    let templates = vec![template("operation#newer"), template("operation#older")];
    let operation_positions =
        BTreeMap::from([("operation#older", 0usize), ("operation#newer", 1usize)]);
    assert_eq!(
        simple_hole_operations(&templates, &[], &operation_positions),
        Some(vec!["operation#older".into(), "operation#newer".into()])
    );

    let unordered_group = FeatureSimpleHoleConstructionGroup {
        id: "group".into(),
        first_data_blocks: ["a".into(), "b".into()],
        second_data_blocks: ["c".into(), "d".into()],
        members: crate::native::features::holes::SimpleHoleConstructionMembers::new(vec![
            crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                operation_label: "operation#newer".into(),
                scalar_lane: "lane-newer".into(),
                block_reference: "blocks-newer".into(),
            },
            crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                operation_label: "operation#older".into(),
                scalar_lane: "lane-older".into(),
                block_reference: "blocks-older".into(),
            },
        ])
        .unwrap(),
    };
    assert!(simple_hole_operations(&templates, &[unordered_group], &operation_positions).is_none());

    let mut blind_template = template("operation#blind");
    blind_template.extent = SimpleHoleExtent::Blind;
    blind_template.start_treatment = SimpleHoleEndTreatment::None;
    blind_template.end_treatment = SimpleHoleEndTreatment::None;
    let mixed_templates = vec![
        templates[0].clone(),
        blind_template.clone(),
        templates[1].clone(),
    ];
    let mixed_positions = BTreeMap::from([
        ("operation#older", 0usize),
        ("operation#newer", 1usize),
        ("operation#blind", 2usize),
    ]);
    assert_eq!(
        simple_hole_operations(&mixed_templates, &[], &mixed_positions),
        Some(vec!["operation#older".into(), "operation#newer".into()])
    );
    assert_eq!(
        selected_hole_operations(
            &mixed_templates,
            &mixed_positions,
            HoleOperationKind::SimpleBlind,
        ),
        Some(vec!["operation#blind".into()])
    );
    let duplicate_members =
        crate::native::features::holes::SimpleHoleConstructionMembers::new(vec![
            crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                operation_label: "operation#older".into(),
                scalar_lane: "lane-a".into(),
                block_reference: "refs-a".into(),
            },
            crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                operation_label: "operation#newer".into(),
                scalar_lane: "lane-b".into(),
                block_reference: "refs-b".into(),
            },
            crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                operation_label: "operation#older".into(),
                scalar_lane: "lane-a".into(),
                block_reference: "refs-a".into(),
            },
        ]);
    assert!(duplicate_members.is_err());
}

#[test]
fn exact_hole_package_owns_common_internal_simple_holes() {
    use crate::native::features::holes::FeatureHolePackageConstructionGroupUse;
    use crate::native::features::holes::FeatureSimpleHoleConstructionGroup;
    use crate::native::features::holes::FeatureSimpleHoleTemplate;
    use crate::native::features::holes::SimpleHoleEndTreatment;
    use crate::native::features::holes::SimpleHoleExtent;
    use crate::native::features::holes::SimpleHoleFamily;
    use crate::native::features::holes::SimpleHoleForm;
    use cadmpeg_ir::ids::BodyId;
    use cadmpeg_ir::scalar::Length;

    let operations = ["simple-a".to_string(), "simple-b".to_string()];
    let templates = operations
        .iter()
        .map(|operation| FeatureSimpleHoleTemplate {
            id: format!("template-{operation}"),
            operation_label: operation.clone(),
            payload_string: format!("string-{operation}"),
            family: SimpleHoleFamily::GeneralHole,
            form: SimpleHoleForm::Simple,
            extent: SimpleHoleExtent::Through,
            start_treatment: SimpleHoleEndTreatment::Chamfer,
            end_treatment: SimpleHoleEndTreatment::Chamfer,
        })
        .collect::<Vec<_>>();
    let group = FeatureSimpleHoleConstructionGroup {
        id: "group".into(),
        first_data_blocks: ["a".into(), "b".into()],
        second_data_blocks: ["c".into(), "d".into()],
        members: crate::native::features::holes::SimpleHoleConstructionMembers::new(vec![
            crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                operation_label: operations[0].clone(),
                scalar_lane: "lane-a".into(),
                block_reference: "blocks-a".into(),
            },
            crate::native::features::holes::FeatureSimpleHoleConstructionMember {
                operation_label: operations[1].clone(),
                scalar_lane: "lane-b".into(),
                block_reference: "blocks-b".into(),
            },
        ])
        .unwrap(),
    };
    let use_ = FeatureHolePackageConstructionGroupUse {
        id: "use".into(),
        operation_label: "package".into(),
        construction_group_lane: "package-lane".into(),
        simple_hole_construction_group: group.id.clone(),
        source_offset: 0,
    };
    let body = mint::<BodyId>("test:model:entity#body");
    let outputs = operations
        .iter()
        .map(|operation| (operation.clone(), vec![body.clone()]))
        .collect();
    let diameters = operations
        .iter()
        .map(|operation| (operation.clone(), Length::new(5.1).unwrap()))
        .collect();
    let chamfer = ChamferSize {
        diameter: cadmpeg_ir::scalar::PositiveLength::new(7.1).unwrap(),
        angle: cadmpeg_ir::scalar::InteriorAngle::new(std::f64::consts::FRAC_PI_2).unwrap(),
    };
    let chamfers = operations
        .iter()
        .map(|operation| (operation.clone(), chamfer))
        .collect();

    ({
        let projection = hole_package_projection(
            &HoleGeometry::new(&cadmpeg_ir::document::CadIr::empty()),
            &templates,
            std::slice::from_ref(&group),
            std::slice::from_ref(&use_),
            HolePackageSources {
                outputs: &outputs,
                diameters: &diameters,
                chamfers: &chamfers,
            },
        );
        assert_eq!(
            projection.internal_operations,
            operations
                .iter()
                .map(|op| (op.clone(), "package".to_owned()))
                .collect()
        );
        assert_eq!(projection.outputs["package"], std::slice::from_ref(&body));
        assert_eq!(projection.diameters["package"], Length::new(5.1).unwrap());
        assert_eq!(projection.chamfers["package"], chamfer);

        let untreated_templates = templates
            .iter()
            .cloned()
            .map(|mut template| {
                template.start_treatment = SimpleHoleEndTreatment::None;
                template.end_treatment = SimpleHoleEndTreatment::None;
                template
            })
            .collect::<Vec<_>>();
        let projection = hole_package_projection(
            &HoleGeometry::new(&cadmpeg_ir::document::CadIr::empty()),
            &untreated_templates,
            std::slice::from_ref(&group),
            std::slice::from_ref(&use_),
            HolePackageSources {
                outputs: &outputs,
                diameters: &diameters,
                chamfers: &BTreeMap::new(),
            },
        );
        assert!(projection.internal_operations.is_empty());
        assert!(projection.outputs.is_empty());

        let mut mixed_templates = untreated_templates.clone();
        mixed_templates[0].start_treatment = SimpleHoleEndTreatment::Chamfer;
        let projection = hole_package_projection(
            &HoleGeometry::new(&cadmpeg_ir::document::CadIr::empty()),
            &mixed_templates,
            std::slice::from_ref(&group),
            std::slice::from_ref(&use_),
            HolePackageSources {
                outputs: &outputs,
                diameters: &diameters,
                chamfers: &BTreeMap::new(),
            },
        );
        assert!(projection.internal_operations.is_empty());
        assert!(projection.outputs.is_empty());

        let mut mismatched_outputs = outputs;
        mismatched_outputs.insert(
            "simple-b".into(),
            vec![mint::<BodyId>("test:model:entity#other-body")],
        );
        let projection = hole_package_projection(
            &HoleGeometry::new(&cadmpeg_ir::document::CadIr::empty()),
            &templates,
            std::slice::from_ref(&group),
            std::slice::from_ref(&use_),
            HolePackageSources {
                outputs: &mismatched_outputs,
                diameters: &diameters,
                chamfers: &chamfers,
            },
        );
        assert!(projection.internal_operations.is_empty());
        assert!(projection.outputs.is_empty());
    });
}

#[test]
fn native_sketch_groups_require_unique_exact_ownership_atomically() {
    let label = crate::native::features::FeatureOperationLabel {
        id: "nx:feature-history:operation-label#section-7".to_string(),
        section_link: "section".to_string(),
        ordinal: 7,
        value: "SKETCH".to_string(),
        objects: crate::om::header_references::HeaderReferences([None; 4]),
        stable_identity: None,
        chain_place: None,
        source_offset: 40,
    };
    let group = crate::native::features::FeatureSketchPointGroup {
        id: "point-group".to_string(),
        operation_label: label.id.clone(),
        name: "Point1".to_string(),
        points: vec!["payload-point".to_string()],
        coordinates: cadmpeg_ir::scalar::FiniteVector::new([12.5, -3.0])
            .expect("finite coordinates"),
    };
    let point_use = crate::native::features::FeatureSketchPointUse {
        id: "nx:feature-history:sketch-point-use#section-7-0".to_string(),
        operation_label: label.id.clone(),
        references: vec![crate::native::features::FeatureSketchPointUseReference {
            sketch_reference: "reference".to_string(),
            block_use: "block-use".to_string(),
            source_offset: 52,
        }],
        sketch_point_group: group.id.clone(),
        named_point: "named-point".to_string(),
    };
    let mut annotations = AnnotationBuilder::new();
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));

    crate::test_support::with_decode_context(|_ctx| {
        let mut losses = Vec::new();
        let sketch = attach_sketch_graph(
            &sketch_id(&label).unwrap(),
            &label,
            (None, None),
            &SketchSources {
                point_uses: &[&point_use],
                point_groups: std::slice::from_ref(&group),
                points: &[],
                payload_scalars: &[],
                fixed_points: &[],
                coordinate_pairs: &[],
            },
            &mut annotations,
            &stream,
            &mut losses,
        )
        .unwrap();
        assert_eq!(
            sketch.entities[0].content,
            crate::native::operation::SketchEntityContent::Native(SketchEntityKind::PointGroup)
        );
        assert!(losses.is_empty());

        let mut rejected_annotations = AnnotationBuilder::new();
        let rejected_stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
        let mut rejected_losses = Vec::new();
        assert!(attach_sketch_graph(
            &sketch_id(&label).unwrap(),
            &label,
            (None, None),
            &SketchSources {
                point_uses: &[&point_use, &point_use],
                point_groups: std::slice::from_ref(&group),
                points: &[],
                payload_scalars: &[],
                fixed_points: &[],
                coordinate_pairs: &[],
            },
            &mut rejected_annotations,
            &rejected_stream,
            &mut rejected_losses,
        )
        .is_none());
        assert_eq!(rejected_losses.len(), 1);
        assert_eq!(
            rejected_losses[0].code,
            crate::loss::NxLossCode::SketchDesignUnprojected.kind()
        );

        let fixed_a = crate::native::features::FeatureSketchFixedPoint {
            id: "nx:feature-history:fixed-point#a".to_string(),
            operation_label: label.id.clone(),
            named_record: "rec-a".to_string(),
            name: "Point1".to_string(),
            fixed_pair: "fp-a".to_string(),
            values: [
                cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
                cadmpeg_ir::scalar::FiniteReal::new(2.0).unwrap(),
            ],
            source_offset: 60,
        };
        let fixed_b = crate::native::features::FeatureSketchFixedPoint {
            id: "nx:feature-history:fixed-point#b".to_string(),
            operation_label: label.id.clone(),
            named_record: "rec-b".to_string(),
            name: "Point2".to_string(),
            fixed_pair: "fp-b".to_string(),
            values: [
                cadmpeg_ir::scalar::FiniteReal::new(3.0).unwrap(),
                cadmpeg_ir::scalar::FiniteReal::new(4.0).unwrap(),
            ],
            source_offset: 70,
        };
        let mut fp_annotations = AnnotationBuilder::new();
        let fp_stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
        let mut fp_losses = Vec::new();
        let sketch = attach_sketch_graph(
            &sketch_id(&label).unwrap(),
            &label,
            (None, None),
            &SketchSources {
                point_uses: &[&point_use],
                point_groups: std::slice::from_ref(&group),
                points: &[],
                payload_scalars: &[],
                fixed_points: &[&fixed_a, &fixed_a, &fixed_b],
                coordinate_pairs: &[],
            },
            &mut fp_annotations,
            &fp_stream,
            &mut fp_losses,
        )
        .expect("duplicate fixed point must not discard valid sibling entities");
        assert!(sketch.entities.len() >= 2, "{:?}", sketch.entities);
        assert_eq!(fp_losses.len(), 1);
        assert_eq!(
            fp_losses[0].code,
            crate::loss::NxLossCode::SketchDesignUnprojected.kind()
        );
    });
}

#[test]
fn attach_sketch_graph_duplicate_point_use_preserves_other_group() {
    let label = crate::native::features::FeatureOperationLabel {
        id: "nx:feature-history:operation-label#section-8".to_string(),
        section_link: "section".to_string(),
        ordinal: 8,
        value: "SKETCH".to_string(),
        objects: crate::om::header_references::HeaderReferences([None; 4]),
        stable_identity: None,
        chain_place: None,
        source_offset: 40,
    };
    let group_a = crate::native::features::FeatureSketchPointGroup {
        id: "nx:feature-history:sketch-point-group#a".to_string(),
        operation_label: label.id.clone(),
        name: "PointA".to_string(),
        points: vec!["payload-point-a".to_string()],
        coordinates: cadmpeg_ir::scalar::FiniteVector::new([1.0, 2.0]).unwrap(),
    };
    let group_b = crate::native::features::FeatureSketchPointGroup {
        id: "nx:feature-history:sketch-point-group#b".to_string(),
        operation_label: label.id.clone(),
        name: "PointB".to_string(),
        points: vec!["payload-point-b".to_string()],
        coordinates: cadmpeg_ir::scalar::FiniteVector::new([3.0, 4.0]).unwrap(),
    };
    let use_a = crate::native::features::FeatureSketchPointUse {
        id: "nx:feature-history:sketch-point-use#section-8-0".to_string(),
        operation_label: label.id.clone(),
        references: vec![crate::native::features::FeatureSketchPointUseReference {
            sketch_reference: "ref-a".to_string(),
            block_use: "block-a".to_string(),
            source_offset: 52,
        }],
        sketch_point_group: group_a.id.clone(),
        named_point: "named-a".to_string(),
    };
    let use_b = crate::native::features::FeatureSketchPointUse {
        id: "nx:feature-history:sketch-point-use#section-8-1".to_string(),
        operation_label: label.id.clone(),
        references: vec![crate::native::features::FeatureSketchPointUseReference {
            sketch_reference: "ref-b".to_string(),
            block_use: "block-b".to_string(),
            source_offset: 60,
        }],
        sketch_point_group: group_b.id.clone(),
        named_point: "named-b".to_string(),
    };
    let mut annotations = AnnotationBuilder::new();
    let stream = StreamHandle::new(cadmpeg_ir::stream_name!("nx:container"));
    let mut losses = Vec::new();
    let sketch = attach_sketch_graph(
        &sketch_id(&label).unwrap(),
        &label,
        (None, None),
        &SketchSources {
            point_uses: &[&use_a, &use_a, &use_b],
            point_groups: &[group_a, group_b],
            points: &[],
            payload_scalars: &[],
            fixed_points: &[],
            coordinate_pairs: &[],
        },
        &mut annotations,
        &stream,
        &mut losses,
    )
    .expect("duplicate point_use for group A must not discard unambiguous group B");
    assert_eq!(sketch.entities.len(), 1);
    assert_eq!(
        sketch.entities[0].native_ref.as_deref(),
        Some(use_b.id.as_str())
    );
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::NxLossCode::SketchDesignUnprojected.kind()
    );
}

#[test]
fn nx_native_feature_parameters_require_unique_resolved_names() {
    let expression = |id: &str, name: &str, text: &str| crate::native::om::ParameterFormula {
        id: id.to_string(),
        owner: None,
        declaration: None,
        name: crate::om::parameter_name::ParameterName::new(name.to_string()),
        unit: crate::native::om::ExpressionUnit::Millimeter,
        expression: text.to_string(),
        value: None,
        cached_value: None,
        source_entry: "entry".to_string(),
        source_table: cadmpeg_core::text::NonBlankString::new("nx:test:expression-table#table")
            .unwrap(),
        source_offset: 0,
    };
    let parameter_use = |id: &str, expression: &str| crate::native::features::FeatureParameterUse {
        id: id.to_string(),
        operation_label: "operation".to_string(),
        expression: expression.to_string(),
        bindings: vec![crate::native::features::FeatureParameterUseBinding {
            binding: format!("binding-{id}"),
            source_offset: 0,
        }],
    };
    let expressions = vec![
        expression("expression-a", "p1_length", "p2_length * 2"),
        expression("expression-b", "p2_length", "12.5"),
    ];
    let uses = [
        parameter_use("use-a", "expression-a"),
        parameter_use("use-b", "expression-b"),
    ];
    let use_refs = uses.iter().collect::<Vec<_>>();
    let parameters = native_feature_parameters(
        &use_refs,
        &index_last_by_id(&expressions, |e| e.id.as_str()),
    );
    assert_eq!(
        parameters,
        std::collections::BTreeMap::from([
            ("p1_length".to_string(), "p2_length * 2".to_string()),
            ("p2_length".to_string(), "12.5".to_string()),
        ])
    );
    let parameters = cadmpeg_core::text::named_entries("UNKNOWN OPERATION", parameters)
        .expect("the fixture states named parameters");
    let sources = LabelSources {
        native_parameters: parameters.clone(),
        ..LabelSources::default()
    };
    assert_eq!(
        label_definition("UNKNOWN OPERATION", sources),
        Definition::Native { parameters }
    );
    for label in ["DELETE", "SWP104"] {
        assert_eq!(
            labeled(label),
            Definition::Native {
                parameters: BTreeMap::new(),
            }
        );
    }
    assert_eq!(labeled("THRU_CURVE"), Definition::Loft);
    let duplicate_expressions = vec![
        expression("expression-a", "p1_length", "1"),
        expression("expression-b", "p1_length", "2"),
    ];
    assert!(native_feature_parameters(
        &use_refs,
        &index_last_by_id(&duplicate_expressions, |e| e.id.as_str()),
    )
    .is_empty());
    let unresolved = [parameter_use("use-c", "missing")];
    assert!(native_feature_parameters(
        &unresolved.iter().collect::<Vec<_>>(),
        &index_last_by_id(&expressions, |e| e.id.as_str()),
    )
    .is_empty());
}

#[test]
fn extrusion_is_new_body_only_for_one_first_written_surface_or_solid_output() {
    use cadmpeg_ir::topology::BodyKind;

    let body = mint::<cadmpeg_ir::ids::BodyId>("nx:s0:body#1");
    let other_body = mint::<cadmpeg_ir::ids::BodyId>("nx:s0:body#2");
    let one = std::slice::from_ref(&body);
    let two = [body.clone(), other_body];

    ({
        let history = BodyWriterHistory::default();
        assert!(extrude_makes_new_body(
            &history,
            Some(7),
            None,
            one,
            &[BodyKind::Solid]
        ));
        assert!(!extrude_makes_new_body(
            &BodyWriterHistory::default(),
            None,
            None,
            one,
            &[BodyKind::Solid],
        ));
        assert!(extrude_makes_new_body(
            &history,
            Some(7),
            None,
            one,
            &[BodyKind::Sheet]
        ));
        assert!(!extrude_makes_new_body(
            &history,
            Some(7),
            None,
            one,
            &[BodyKind::Wire]
        ));
        assert!(!extrude_makes_new_body(
            &history,
            Some(7),
            None,
            one,
            &[BodyKind::General]
        ));
        assert!(!extrude_makes_new_body(
            &history,
            Some(7),
            None,
            &two,
            &[BodyKind::Solid, BodyKind::Solid],
        ));
        assert!(!extrude_makes_new_body(&history, Some(7), None, &[], &[]));

        let prior = mint::<cadmpeg_ir::design::ids::FeatureId>("nx:test:feature#prior");
        let offset_body = "store:block#7";
        let mut offset_history = BodyWriterHistory::default();
        offset_history.record_writer(None, Some(offset_body), &[], &prior);
        assert!(!extrude_makes_new_body(
            &offset_history,
            None,
            Some(offset_body),
            one,
            &[BodyKind::Solid]
        ));
        assert!(extrude_makes_new_body(
            &offset_history,
            None,
            Some("store:block#8"),
            one,
            &[BodyKind::Solid],
        ));

        let mut output_history = BodyWriterHistory::default();
        output_history.record_writer(None, None, one, &prior);
        assert!(!extrude_makes_new_body(
            &output_history,
            Some(9),
            None,
            one,
            &[BodyKind::Solid],
        ));
    });
}

#[test]
fn absorbed_hole_members_and_writers_credit_the_owning_hole_package() {
    use crate::native::attach::lineage::WriterFamily;
    use crate::native::features::FeatureBodyWriteGroupPartitionUse;
    use crate::native::operation::{CombinedResults, Definition, Operation};
    use crate::native::parasolid::group_member::{GroupMemberTarget, GroupNodeFamily};
    use crate::native::parasolid::ParasolidGroupMember;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::names::{NameKind, TopoName};
    use cadmpeg_ir::design::refs::EntityRef;
    use cadmpeg_ir::document::Design;
    use cadmpeg_ir::ids::FaceId;

    let pkg_id = FeatureId::mint("nx:feature-history:feature#0-6").unwrap();
    let other_id = FeatureId::mint("nx:feature-history:feature#0-9").unwrap();
    let mut internal_operations = BTreeMap::new();
    internal_operations.insert(
        "nx:feature-history:operation-label#0-2".to_owned(),
        "nx:feature-history:operation-label#0-6".to_owned(),
    );
    internal_operations.insert(
        "nx:feature-history:operation-label#0-3".to_owned(),
        "nx:feature-history:operation-label#0-6".to_owned(),
    );
    let mut feature_ids = BTreeMap::new();
    feature_ids.insert("nx:feature-history:operation-label#0-6", pkg_id.clone());
    feature_ids.insert("nx:feature-history:operation-label#0-9", other_id.clone());
    let operations = vec![
        Operation {
            id: pkg_id.clone(),
            label: "HOLE PACKAGE".to_owned(),
            native_ref: "nx:feature-history:operation-label#0-6".to_owned(),
            definition: Definition::StoredBrep,
            state: None,
            outputs: Vec::new(),
            parents: Vec::new(),
            uses: Vec::new(),
            combined: CombinedResults::default(),
        },
        Operation {
            id: other_id.clone(),
            label: "EXTRUDE".to_owned(),
            native_ref: "nx:feature-history:operation-label#0-9".to_owned(),
            definition: Definition::StoredBrep,
            state: None,
            outputs: Vec::new(),
            parents: Vec::new(),
            uses: Vec::new(),
            combined: CombinedResults::default(),
        },
    ];
    let writers =
        super::super::build_writers_by_operation(&operations, &internal_operations, &feature_ids);
    for op in [
        "nx:feature-history:operation-label#0-2",
        "nx:feature-history:operation-label#0-3",
    ] {
        let writer = &writers[op];
        assert_eq!(writer.feature, pkg_id);
        assert_eq!(writer.family, WriterFamily::Hole);
    }
    assert_eq!(
        writers["nx:feature-history:operation-label#0-6"].family,
        WriterFamily::HolePackage
    );
    assert_eq!(
        writers["nx:feature-history:operation-label#0-9"].feature,
        other_id
    );

    let member = |id: &str, node: u32, xmt: u32| ParasolidGroupMember {
        id: id.to_owned(),
        primary_stream_ordinal: 0,
        group_xmt: 1,
        group_node_id: node,
        ordinal: 0,
        list_record_xmt: node + 100,
        member_xmt: xmt,
        target: GroupMemberTarget {
            family: GroupNodeFamily::Face,
            node_id: node,
            current_xmt: Some(xmt),
        },
    };
    let m1 = member("m1", 10, 100);
    let m2 = member("m2", 11, 101);
    let m3 = member("m3", 12, 102);
    let mut group_members = std::collections::HashMap::new();
    group_members.insert("m1", Some(&m1));
    group_members.insert("m2", Some(&m2));
    group_members.insert("m3", Some(&m3));
    let group_use = |write: &str, node: u32, mem: &str| FeatureBodyWriteGroupPartitionUse {
        id: format!("use-{write}"),
        body_write: write.to_owned(),
        body_identity: 1,
        group_node: node,
        partition_stream_ordinal: 0,
        parasolid_group_records: vec![format!("group-{node}")],
        parasolid_group_members: vec![mem.to_owned()],
    };
    let group_uses = vec![
        group_use("write-2", 10, "m1"),
        group_use("write-3", 11, "m2"),
        group_use("write-9", 12, "m3"),
    ];
    let mut losses = Vec::new();
    let (pkg_result, other_result) = crate::test_support::with_decode_context(|ctx| {
        let pkg = super::super::collect_feature_result_state(
            ctx,
            (&pkg_id, "nx:feature-history:operation-label#0-6"),
            ["write-2", "write-3"],
            (&[], &group_uses, &group_members),
            &mut losses,
        )
        .unwrap()
        .expect("package result");
        let other = super::super::collect_feature_result_state(
            ctx,
            (&other_id, "nx:feature-history:operation-label#0-9"),
            ["write-9"],
            (&[], &group_uses, &group_members),
            &mut losses,
        )
        .unwrap()
        .expect("other result");
        (pkg, other)
    });
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    let mut ir = cadmpeg_test_support::polyhedron::polyhedron(
        &[
            [0.0, 0.0, 0.0],
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
        ],
        &[&[0, 2, 1], &[0, 1, 3], &[0, 3, 2], &[1, 2, 3]],
    )
    .unwrap();
    for (index, xmt) in [(0, 100), (1, 101), (2, 102)] {
        ir.geometry.faces[index].id = FaceId::mint(format!("nx:s0:face#{xmt}")).unwrap();
    }
    let mut design = Design::default();
    let mut history = crate::native::operation::History::default();
    history.results.push(pkg_result);
    history.results.push(other_result);
    crate::decode::design_v11::results::state(
        &ir,
        &history,
        &mut design,
        &std::collections::BTreeSet::new(),
        &mut losses,
    )
    .unwrap();
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    for xmt in [100, 101] {
        let key = EntityRef::Face(FaceId::mint(format!("nx:s0:face#{xmt}")).unwrap());
        assert_eq!(
            design.names.entries()[&key].name,
            Some(TopoName::Generated {
                kind: NameKind::Face,
                feature: pkg_id.clone(),
                role: None,
                generator: None,
                index: None,
            }),
            "absorbed hole face #{xmt} must be named under owning HOLE PACKAGE"
        );
    }
    let other_key = EntityRef::Face(FaceId::mint("nx:s0:face#102").unwrap());
    assert_eq!(
        design.names.entries()[&other_key].name,
        Some(TopoName::Generated {
            kind: NameKind::Face,
            feature: other_id,
            role: None,
            generator: None,
            index: None,
        })
    );

    let duplicate_uses = vec![FeatureBodyWriteGroupPartitionUse {
        id: "use-dup".to_owned(),
        body_write: "write-dup".to_owned(),
        body_identity: 1,
        group_node: 20,
        partition_stream_ordinal: 0,
        parasolid_group_records: vec!["group-20".to_owned()],
        parasolid_group_members: vec!["m1".to_owned(), "m1".to_owned()],
    }];
    let mut dup_losses = Vec::new();
    let dup_result = crate::test_support::with_decode_context(|ctx| {
        super::super::collect_feature_result_state(
            ctx,
            (&pkg_id, "nx:feature-history:operation-label#0-6"),
            ["write-dup"],
            (&[], &duplicate_uses, &group_members),
            &mut dup_losses,
        )
        .unwrap()
    });
    assert!(dup_result.is_none());
    assert_eq!(dup_losses.len(), 1);
    assert_eq!(
        dup_losses[0].code,
        crate::loss::NxLossCode::FeatureOutputLineageIncomplete.kind()
    );
}

mod colors;

mod body_selection;
