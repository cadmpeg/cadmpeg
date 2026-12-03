// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use std::collections::BTreeMap;

use crate::examples::unit_cube;
use crate::features::extents::ExtrudeDirection;
use crate::math::{Point3, Vector3};
use crate::report::check::Check;
use crate::validate::validate_neutral;
use crate::CadIr;

#[test]
fn historical_vertex_selection_requires_input_state_membership() {
    use crate::features::datums::DatumPointConstruction;
    use crate::features::evaluation::FeatureInputTopology;
    use crate::features::selections::VertexSelection;
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use crate::ids::{FeatureInputTopologyId, HistoricalVertexId};
    use crate::schema::EntitySchema;

    let feature_id = FeatureId::mint("test:model:feature#datum-point").expect("identity grammar");
    let state_id = FeatureInputTopologyId::mint("test:model:feature-input#datum-point")
        .expect("valid identity");
    let historical_vertex =
        HistoricalVertexId::mint("test:model:historical-vertex#local").expect("valid identity");
    let mut ir = CadIr::empty();
    ir.model
        .feature_input_topologies
        .push(FeatureInputTopology {
            face_owners: Vec::new(),
            face_geometry: Vec::new(),
            body_writers: Vec::new(),
            id: state_id.clone(),
            input_of: feature_id.clone(),
            bodies: crate::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
            faces: crate::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
            edges: crate::features::selections::DistinctMembers::try_from(Vec::new()).unwrap(),
            vertices: crate::features::selections::DistinctMembers::try_from(vec![
                historical_vertex.clone(),
            ])
            .unwrap(),
            edge_geometry: Vec::new(),
            native_ref: None,
        });
    ir.model.features.push(Feature {
        product_definition: None,
        id: feature_id.clone(),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::DatumPoint {
                position: crate::features::geometry::FinitePoint3::new(crate::math::Point3::new(
                    1.0, 2.0, 3.0,
                ))
                .unwrap(),
                construction: Some(Box::new(DatumPointConstruction::Vertex {
                    vertex: VertexSelection::historical(
                        state_id.clone(),
                        historical_vertex,
                        "vertex:local".into(),
                    )
                    .unwrap(),
                })),
            }),
        ),
        native_ref: None,
    });

    let mut references = Vec::new();
    ir.model.features[0]
        .visit_references(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            &mut |reference| {
                references.push(reference.to_owned());
                Ok(())
            },
        )
        .expect("feature states its typed references");
    assert_eq!(references, vec![state_id.as_str()]);

    assert!(!validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::ReferentialIntegrity));

    let missing = "test:model:historical-vertex#missing";
    ir.model.features[0].evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(FeatureOperation::DatumPoint {
            construction: Some(construction),
            ..
        }) = definition
        else {
            unreachable!("test feature is a constructed datum point")
        };
        let DatumPointConstruction::Vertex {
            vertex: VertexSelection::Historical { vertex, .. },
        } = construction.as_mut()
        else {
            unreachable!("test datum point uses a historical vertex")
        };
        *vertex = HistoricalVertexId::mint(missing).expect("valid identity");
    });
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| {
            finding.check == Check::ReferentialIntegrity
                && finding.entity.as_deref() == Some(feature_id.as_str())
                && finding.message == format!("references missing historical vertex `{missing}`")
        }));
}

#[test]
fn neutral_features_resolve_sketch_profile_and_path_operands() {
    use crate::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
    use crate::features::operation_settings::BooleanOp;
    use crate::features::profiles::{PathRef, PlanarProfileRef, ProfileRef};
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use crate::sketches::SketchId;

    let sketch = SketchId::mint("synthetic:test:sketch#missing").unwrap();
    let definitions = [
        FeatureDefinition::Operation(FeatureOperation::Extrude {
            profile: ProfileRef::Planar(PlanarProfileRef::Sketch(sketch.clone())),
            direction: ExtrudeDirection::ProfileNormal {},
            start: crate::features::extents::ExtrudeStart::ProfilePlane {},
            extent: ExtrudeExtent::OneSided {
                side: ExtrudeSide {
                    termination: LinearTermination::Blind {
                        length: crate::scalar::NonZeroLength::new(10.0).unwrap(),
                    },
                    draft: None,
                },
            },
            op: BooleanOp::NewBody,
            solid: None,
            face_maker: None,
            inner_wire_taper: None,
            length_along_profile_normal: None,
            allow_multi_profile_faces: None,
        }),
        FeatureDefinition::Operation(FeatureOperation::Sweep {
            shape: crate::features::sweeps::SweepShape::sheet_sections(
                crate::features::sweeps::SweepMode::Solid {
                    op: crate::features::sweeps::SolidSweepOperation::NewBody,
                },
                crate::features::sweeps::SweepSection::Profile(PlanarProfileRef::Sketch(
                    sketch.clone(),
                )),
                Vec::new(),
            ),

            path: Some(PathRef::Sketch(sketch.clone())),

            orientation: None,
            transition: None,
            transformation: None,
            path_tangent: false,
            linearize: false,
            twist: None,
            path_extent: None,
            guide_rail: None,
            taper: None,
            scale: None,
            allow_multi_profile_faces: None,
        }),
    ];
    let json = json::to_string(&definitions).unwrap();
    assert_eq!(
        serde_json::from_str::<[FeatureDefinition; 2]>(&json).unwrap(),
        definitions
    );

    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.model.features.push(Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:feature#sketch-ref").expect("identity grammar"),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            definitions[1].clone(),
        ),
        native_ref: None,
    });
    ir.finalize();
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|finding| finding.message.contains("missing sketch"))
            .count(),
        2
    );
}

#[test]
fn feature_history_rejects_dangling_and_forward_dependencies() {
    use crate::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
    use crate::features::operation_settings::BooleanOp;
    use crate::features::profiles::{PlanarProfileRef, ProfileRef};
    use crate::features::selections::FaceSelection;
    use crate::features::{
        Feature, FeatureDefinition, FeatureId, FeatureOperation, FeatureSourceContent, ParameterId,
    };
    use crate::ids::{BodyId, FaceId};
    use std::collections::BTreeMap;

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let feature_id = FeatureId::mint("synthetic:test:feature#invalid").expect("identity grammar");
    ir.model.features.push(Feature {
        product_definition: None,
        id: feature_id.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::try_from(vec![
            feature_id.clone()
        ])
        .unwrap(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: (vec![
            FeatureSourceContent::Parameter(
                ParameterId::mint("synthetic:test:parameter#missing").expect("identity grammar"),
            ),
            FeatureSourceContent::Feature(feature_id.clone()),
        ])
        .try_into()
        .unwrap(),

        evaluation: crate::features::evaluation::FeatureEvaluation::new(
            FeatureDefinition::Operation(FeatureOperation::Extrude {
                profile: ProfileRef::Planar(PlanarProfileRef::Faces(vec![FaceId::mint(
                    "synthetic:test:face#profile-missing",
                )
                .expect("valid identity")])),
                direction: ExtrudeDirection::ProfileNormal {},
                start: crate::features::extents::ExtrudeStart::ProfilePlane {},
                extent: ExtrudeExtent::OneSided {
                    side: ExtrudeSide {
                        termination: LinearTermination::ToFace {
                            face: FaceSelection::Faces(vec![FaceId::mint(
                                "synthetic:test:face#termination-missing",
                            )
                            .expect("valid identity")]),
                            offset: None,
                        },
                        draft: None,
                    },
                },
                op: BooleanOp::NewBody,
                solid: None,
                face_maker: None,
                inner_wire_taper: None,
                length_along_profile_normal: None,
                allow_multi_profile_faces: None,
            }),
            crate::features::selections::DistinctMembers::try_from(vec![BodyId::mint(
                "synthetic:test:body#missing",
            )
            .expect("valid identity")])
            .unwrap(),
        ),
        native_ref: None,
    });
    ir.model.features.push(Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:feature#duplicate-order").expect("identity grammar"),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Native {
                kind: "Marker".into(),
                parameters: BTreeMap::new(),
            }),
        ),
        native_ref: None,
    });
    ir.finalize();
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    for fragment in [
        "does not precede",
        "missing output body",
        "missing profile face",
        "missing termination face",
        "repeats feature ordinal",
        "missing content parameter",
        "content child",
    ] {
        assert!(
            report.findings.iter().any(|finding| {
                finding.entity.as_deref() == Some(feature_id.as_str())
                    && finding.message.contains(fragment)
            }),
            "missing finding containing {fragment:?}"
        );
    }
}

#[test]
fn feature_parameters_require_unique_names_and_ordinals() {
    use crate::features::parameters::DesignParameter;
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation, ParameterId};
    use std::collections::BTreeMap;

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let owner = FeatureId::mint("synthetic:test:feature#parameters").expect("identity grammar");
    ir.model.features.push(Feature {
        product_definition: None,
        id: owner.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Native {
                kind: "Test".into(),
                parameters: BTreeMap::new(),
            }),
        ),
        native_ref: None,
    });
    for (index, name) in ["Width", "Width"].into_iter().enumerate() {
        ir.model.parameters.push(DesignParameter {
            product_definition: None,
            id: ParameterId::mint(format!("synthetic:test:parameter#{index}"))
                .expect("identity grammar"),
            owner: Some(owner.clone()),
            ordinal: 0,
            name: name.into(),
            expression: "1mm".into(),
            display: None,
            value: None,
            dependencies: crate::features::selections::DistinctMembers::default(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: None,
        });
    }
    ir.finalize();
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.message.contains("repeats parameter name")));
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.message.contains("repeats parameter ordinal")));
}

#[test]
fn parameter_dependencies_must_exist_and_precede_consumers() {
    use crate::features::parameters::DesignParameter;
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation, ParameterId};
    use std::collections::BTreeMap;

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let owner =
        FeatureId::mint("synthetic:test:feature#dependency-owner").expect("identity grammar");
    ir.model.features.push(Feature {
        product_definition: None,
        id: owner.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Native {
                kind: "Test".into(),
                parameters: BTreeMap::new(),
            }),
        ),
        native_ref: None,
    });
    let first = ParameterId::mint("synthetic:test:parameter#first").expect("identity grammar");
    let second = ParameterId::mint("synthetic:test:parameter#second").expect("identity grammar");
    for (id, ordinal, dependencies) in [
        (first.clone(), 0, vec![second.clone()]),
        (
            second,
            1,
            vec![ParameterId::mint("synthetic:test:parameter#missing").expect("identity grammar")],
        ),
    ] {
        ir.model.parameters.push(DesignParameter {
            product_definition: None,
            id,
            owner: Some(owner.clone()),
            ordinal,
            name: format!("P{ordinal}"),
            expression: String::new(),
            display: None,
            value: None,
            dependencies: crate::features::selections::DistinctMembers::try_from(dependencies)
                .unwrap(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: None,
        });
    }
    let findings = validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings;
    assert!(findings
        .iter()
        .any(|finding| finding.message.contains("does not precede its consumer")));
    let dependency_order = findings
        .iter()
        .find(|finding| finding.message.contains("does not precede its consumer"))
        .expect("dependency order finding");
    assert_eq!(dependency_order.entity.as_deref(), Some(first.as_str()));
    assert_eq!(
        dependency_order.related,
        vec!["synthetic:test:parameter#second"]
    );
    let missing = findings
        .iter()
        .find(|finding| {
            finding
                .message
                .contains("parameter dependency `synthetic:test:parameter#missing`")
        })
        .expect("missing dependency finding");
    assert!(missing.related.is_empty());
    assert!(findings.iter().any(|finding| {
        finding
            .message
            .contains("parameter dependency `synthetic:test:parameter#missing`")
    }));
}

#[test]
fn document_parameters_can_feed_feature_parameters() {
    use crate::features::parameters::DesignParameter;
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation, ParameterId};
    use std::collections::BTreeMap;

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let owner = FeatureId::mint("synthetic:test:feature#consumer").expect("identity grammar");
    ir.model.features.push(Feature {
        product_definition: None,
        id: owner.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Native {
                kind: "Test".into(),
                parameters: BTreeMap::new(),
            }),
        ),
        native_ref: None,
    });
    let document =
        ParameterId::mint("synthetic:test:parameter#document").expect("identity grammar");
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: document.clone(),
        owner: None,
        ordinal: 0,
        name: "Width".into(),
        expression: "60 mm".into(),
        display: None,
        value: None,
        dependencies: crate::features::selections::DistinctMembers::default(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.model.parameters.push(DesignParameter {
        product_definition: None,
        id: ParameterId::mint("synthetic:test:parameter#owned").expect("identity grammar"),
        owner: Some(owner),
        ordinal: 0,
        name: "Distance".into(),
        expression: "Width / 2".into(),
        display: None,
        value: None,
        dependencies: crate::features::selections::DistinctMembers::try_from(vec![document])
            .unwrap(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    ir.finalize();
    crate::examples::add_document_root(&mut ir);
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .is_empty());
}

#[test]
fn offset_plane_references_form_an_acyclic_graph_independent_of_list_order() {
    use crate::features::datums::DatumPlaneReference;
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use crate::scalar::Length;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, ResourceDimension};
    use cadmpeg_core::CodecError;

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let principal = FeatureId::mint("synthetic:test:feature#principal").expect("identity grammar");
    let feature = |id: &str, ordinal: u64, definition: FeatureDefinition| Feature {
        product_definition: None,
        id: FeatureId::mint(id).expect("identity grammar"),
        ordinal,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(definition),
        native_ref: None,
    };
    ir.model.features.push(feature(
        "synthetic:test:feature#offset",
        0,
        FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
            reference: Some(DatumPlaneReference::Feature {
                feature: principal.clone(),
            }),
            distance: Length::new(5.0).unwrap(),
        }),
    ));
    ir.model.features.push(feature(
        principal.as_str(),
        1,
        FeatureDefinition::Operation(FeatureOperation::DatumPlane {
            frame: crate::features::geometry::FeatureDatumPlaneFrame::new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        }),
    ));
    ir.finalize();

    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert!(!report
        .findings
        .iter()
        .any(|finding| finding.message.contains("datum-plane reference cycle")));

    let offset = ir.model.features[0].id.clone();
    ir.model.features[1]
        .evaluation
        .set_definition(FeatureDefinition::Operation(
            FeatureOperation::DatumOffsetPlane {
                reference: Some(DatumPlaneReference::Feature { feature: offset }),
                distance: Length::new(5.0).unwrap(),
            },
        ));
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.message.contains("datum-plane reference cycle")));

    let cycle = report
        .findings
        .iter()
        .find(|finding| finding.message.contains("datum-plane reference cycle"))
        .expect("datum-plane cycle finding");
    assert_eq!(
        cycle.entity.as_deref(),
        Some("synthetic:test:feature#offset")
    );
    assert_eq!(cycle.related, vec![principal.as_str()]);

    let index = crate::index::ModelIndex::build(&ir);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::service();
    policy.limits.max_recursion_depth = 0;
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).unwrap();
    let error =
        super::super::check_feature_references(&ctx, &ir, &index, &mut Vec::new()).unwrap_err();
    assert!(
        matches!(&error, CodecError::ResourceLimit(limit) if limit.dimension == ResourceDimension::RecursionDepth)
    );
    assert_eq!(
        ctx.finish_session().unwrap_err().to_string(),
        error.to_string()
    );
}

#[test]
fn generated_termination_vertices_require_declared_feature_dependencies() {
    use crate::features::extents::{ExtrudeExtent, ExtrudeSide, LinearTermination};
    use crate::features::operation_settings::BooleanOp;
    use crate::features::parameters::{ConfigurationFeatureState, DesignConfiguration};
    use crate::features::profiles::{PlanarProfileRef, ProfileRef};
    use crate::features::selections::{GeneratedVertexRef, VertexSelection};
    use crate::features::{
        ConfigurationId, Feature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use std::collections::BTreeMap;

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let source =
        FeatureId::mint("synthetic:test:feature#0-vertex-source").expect("identity grammar");
    ir.model.features.push(Feature {
        product_definition: None,
        id: source.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::DatumPoint {
                position: crate::features::geometry::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .unwrap(),
                construction: None,
            }),
        ),
        native_ref: None,
    });
    ir.model.features.push(Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:feature#1-extrude").expect("identity grammar"),
        ordinal: 1,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Extrude {
                profile: ProfileRef::Planar(PlanarProfileRef::Native("test:profile".into())),
                direction: ExtrudeDirection::ProfileNormal {},
                start: crate::features::extents::ExtrudeStart::ProfilePlane {},
                extent: ExtrudeExtent::OneSided {
                    side: ExtrudeSide {
                        termination: LinearTermination::ToVertex {
                            vertex: VertexSelection::generated(
                                GeneratedVertexRef::new(source.clone(), "vertex-0".into()).unwrap(),
                                "test:vertex-selection".into(),
                            )
                            .unwrap(),
                        },
                        draft: None,
                    },
                },
                op: BooleanOp::NewBody,
                solid: None,
                face_maker: None,
                inner_wire_taper: None,
                length_along_profile_normal: None,
                allow_multi_profile_faces: None,
            }),
        ),
        native_ref: None,
    });

    let message = "generated termination vertex is invalid";
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.message == message));
    let extrude = ir.model.features[1].id.clone();
    ir.model.configurations.push(DesignConfiguration {
        id: ConfigurationId::mint("synthetic:test:configuration#vertex").expect("identity grammar"),
        ordinal: 0,
        active: false,
        source_index: None,
        name: Some("Vertex".to_string()),
        material: None,
        properties: BTreeMap::new(),
        parameter_overrides: BTreeMap::new(),
        bodies: None,
        parameter_values: BTreeMap::new(),
        feature_states: BTreeMap::from([(
            extrude.clone(),
            ConfigurationFeatureState {
                evaluation: crate::features::parameters::ConfigurationEvaluation::Active {
                    outputs: crate::features::selections::DistinctMembers::default(),
                },
                dependencies: crate::features::selections::DistinctMembers::default(),
                definition: ir.model.features[1].evaluation.definition().clone(),
            },
        )]),
        native_ref: None,
    });
    ir.model.features[1].dependencies.insert(source.clone());
    assert!(!validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.message == message));
    let configuration_message = format!(
        "configuration feature state `{}` omits referenced feature `{}` from its dependencies",
        extrude.as_str(),
        source.as_str()
    );
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.message == configuration_message));

    let state = ir.model.configurations[0]
        .feature_states
        .get_mut(&extrude)
        .expect("configured extrude");
    state.dependencies.insert(source);
    crate::examples::add_document_root(&mut ir);
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn pattern_feature_seeds_must_be_declared_dependencies() {
    use crate::features::{
        patterns::{PatternKind, PatternSeed, PatternTransform},
        Feature, FeatureDefinition, FeatureId, FeatureOperation,
    };

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let seed = FeatureId::mint("synthetic:test:feature#pattern-seed").expect("identity grammar");
    ir.model.features.push(Feature {
        product_definition: None,
        id: seed.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::DatumPoint {
                position: crate::features::geometry::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .unwrap(),
                construction: None,
            }),
        ),
        native_ref: None,
    });
    ir.model.features.push(Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:feature#pattern").expect("identity grammar"),
        ordinal: 1,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Pattern {
                seeds: vec![PatternSeed::Feature(seed.clone())],
                pattern: PatternKind::new(PatternTransform::Mirror {
                    plane_origin: crate::features::geometry::FinitePoint3::new(Point3::new(
                        0.0, 0.0, 0.0,
                    ))
                    .unwrap(),
                    plane_normal: crate::features::geometry::FeatureDirection3::new(Vector3::new(
                        1.0, 0.0, 0.0,
                    ))
                    .unwrap(),
                })
                .unwrap(),
            }),
        ),
        native_ref: None,
    });
    let message = format!(
        "pattern omits seed feature `{}` from its dependencies",
        seed.as_str()
    );
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.message == message));

    ir.model.features[1].dependencies.insert(seed);
    assert!(!validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.message == message));
}

#[test]
fn definition_references_must_be_declared_dependencies_in_every_configuration() {
    use crate::features::datums::DatumPlaneReference;
    use crate::features::extents::{
        ExtrudeDirection, ExtrudeExtent, ExtrudeSide, ExtrudeStart, LinearTermination,
    };
    use crate::features::operation_settings::BooleanOp;
    use crate::features::parameters::{ConfigurationFeatureState, DesignConfiguration};
    use crate::features::patterns::{PatternKind, PatternSeed, PatternTransform};
    use crate::features::profiles::{GeneratedCurveRef, PlanarProfileRef, ProfileRef};
    use crate::features::{
        ConfigurationId, Feature, FeatureDefinition, FeatureId, FeatureOperation,
    };
    use crate::scalar::Length;
    use std::collections::{BTreeMap, HashSet};

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let source = FeatureId::mint("synthetic:test:feature#0-source").expect("identity grammar");
    let offset = FeatureId::mint("synthetic:test:feature#1-offset").expect("identity grammar");
    let derived = FeatureId::mint("synthetic:test:feature#2-derived").expect("identity grammar");
    let pattern = FeatureId::mint("synthetic:test:feature#3-pattern").expect("identity grammar");
    let block = FeatureId::mint("synthetic:test:feature#4-block").expect("identity grammar");
    let instance = FeatureId::mint("synthetic:test:feature#5-instance").expect("identity grammar");
    let profile =
        FeatureId::mint("synthetic:test:feature#6-profile-consumer").expect("identity grammar");
    let feature = |id, ordinal, definition| Feature {
        product_definition: None,
        id,
        ordinal,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(definition),
        native_ref: None,
    };
    ir.model.features = vec![
        feature(
            source.clone(),
            0,
            FeatureDefinition::Operation(FeatureOperation::DatumPlane {
                frame: crate::features::geometry::FeatureDatumPlaneFrame::new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 0.0, 1.0),
                    Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            }),
        ),
        feature(
            offset.clone(),
            1,
            FeatureDefinition::Operation(FeatureOperation::DatumOffsetPlane {
                reference: Some(DatumPlaneReference::Feature {
                    feature: source.clone(),
                }),
                distance: Length::new(5.0).unwrap(),
            }),
        ),
        feature(
            derived.clone(),
            2,
            FeatureDefinition::Operation(FeatureOperation::DerivedGeometry {
                source: source.clone(),
            }),
        ),
        feature(
            pattern.clone(),
            3,
            FeatureDefinition::Operation(FeatureOperation::Pattern {
                seeds: vec![PatternSeed::Feature(source.clone())],
                pattern: PatternKind::new(PatternTransform::Mirror {
                    plane_origin: crate::features::geometry::FinitePoint3::new(Point3::new(
                        0.0, 0.0, 0.0,
                    ))
                    .unwrap(),
                    plane_normal: crate::features::geometry::FeatureDirection3::new(Vector3::new(
                        1.0, 0.0, 0.0,
                    ))
                    .unwrap(),
                })
                .unwrap(),
            }),
        ),
        feature(
            block.clone(),
            4,
            FeatureDefinition::Operation(FeatureOperation::SketchBlockDefinition { sketch: None }),
        ),
        feature(
            instance.clone(),
            5,
            FeatureDefinition::Operation(FeatureOperation::SketchBlockInstance {
                block: Some(block.clone()),
                placement: Some(crate::transform::Transform::identity()),
            }),
        ),
        feature(
            profile.clone(),
            6,
            FeatureDefinition::Operation(FeatureOperation::Extrude {
                profile: ProfileRef::Planar(
                    PlanarProfileRef::generated(
                        vec![GeneratedCurveRef::new(source.clone(), "curve-0".into()).unwrap()],
                        "synthetic:test:profile-selection".into(),
                    )
                    .unwrap(),
                ),
                direction: ExtrudeDirection::ProfileNormal {},
                start: ExtrudeStart::ProfilePlane {},
                extent: ExtrudeExtent::OneSided {
                    side: ExtrudeSide {
                        termination: LinearTermination::Blind {
                            length: crate::scalar::NonZeroLength::new(5.0).unwrap(),
                        },
                        draft: None,
                    },
                },
                op: BooleanOp::NewBody,
                solid: Some(true),
                face_maker: None,
                inner_wire_taper: None,
                length_along_profile_normal: None,
                allow_multi_profile_faces: None,
            }),
        ),
    ];
    ir.model.features[2].dependencies.insert(source.clone());
    ir.model.features[3].dependencies.insert(source.clone());
    ir.model.features[6].dependencies.insert(source.clone());
    ir.model.configurations.push(DesignConfiguration {
        id: ConfigurationId::mint("synthetic:test:configuration#offset-plane")
            .expect("identity grammar"),
        ordinal: 0,
        active: false,
        source_index: None,
        name: Some("Offset".to_string()),
        material: None,
        properties: BTreeMap::new(),
        parameter_overrides: BTreeMap::new(),
        bodies: None,
        parameter_values: BTreeMap::new(),
        feature_states: [
            (offset.clone(), 1),
            (derived.clone(), 2),
            (pattern.clone(), 3),
            (instance.clone(), 5),
            (profile.clone(), 6),
        ]
        .into_iter()
        .map(|(feature, index)| {
            (
                feature,
                ConfigurationFeatureState {
                    evaluation: crate::features::parameters::ConfigurationEvaluation::Active {
                        outputs: crate::features::selections::DistinctMembers::default(),
                    },
                    dependencies: crate::features::selections::DistinctMembers::default(),
                    definition: ir.model.features[index].evaluation.definition().clone(),
                },
            )
        })
        .collect(),
        native_ref: None,
    });

    let findings = validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .map(|finding| finding.message)
        .collect::<HashSet<_>>();
    assert!(findings.contains(&format!(
        "offset plane omits reference feature `{}` from its dependencies",
        source.as_str()
    )));
    assert!(findings.contains(&format!(
        "sketch block instance omits block feature `{}` from its dependencies",
        block.as_str()
    )));
    for feature in [&offset, &derived, &pattern, &profile] {
        assert!(findings.contains(&format!(
            "configuration feature state `{}` omits referenced feature `{}` from its dependencies",
            feature.as_str(),
            source.as_str()
        )));
    }
    assert!(findings.contains(&format!(
        "configuration feature state `{}` omits referenced feature `{}` from its dependencies",
        instance.as_str(),
        block.as_str()
    )));

    ir.model.features[1].dependencies.insert(source.clone());
    ir.model.features[5].dependencies.insert(block.clone());
    for feature in [&offset, &derived, &pattern, &profile] {
        ir.model.configurations[0]
            .feature_states
            .get_mut(feature)
            .expect("configuration feature state")
            .dependencies
            .insert(source.clone());
    }
    ir.model.configurations[0]
        .feature_states
        .get_mut(&instance)
        .expect("block-instance state")
        .dependencies
        .insert(block);
    crate::examples::add_document_root(&mut ir);
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert!(report.is_ok(), "{:#?}", report.findings);
}

#[test]
fn generated_body_selection_must_name_a_declared_producer_result() {
    use crate::features::evaluation::FeatureResultTopology;
    use crate::features::selections::{BodySelection, GeneratedBodyRef};
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use crate::ids::FeatureResultTopologyId;

    let mut ir = CadIr::empty();
    let producer = FeatureId::mint("synthetic:test:feature#0-producer").expect("identity grammar");
    ir.model.features.push(Feature {
        product_definition: None,
        id: producer.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Native {
                kind: "producer".into(),
                parameters: BTreeMap::default(),
            }),
        ),
        native_ref: None,
    });
    ir.model.feature_result_topologies.push(
        crate::features::evaluation::FeatureResultMembers::new(
            vec![cadmpeg_core::nonblank_literal!("body#declared")],
            Vec::new(),
            Vec::new(),
            Vec::new(),
        )
        .map(|members| {
            FeatureResultTopology::new(
                FeatureResultTopologyId::mint("synthetic:test:feature-result-topology#producer")
                    .expect("valid identity"),
                producer.clone(),
                members,
                None,
            )
        })
        .unwrap(),
    );
    ir.model.features.push(Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:feature#1-consumer").expect("identity grammar"),
        ordinal: 1,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::try_from(
            vec![producer.clone()],
        )
        .unwrap(),
        source_properties: BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::BaseFeature {
                bodies: BodySelection::generated(
                    vec![GeneratedBodyRef {
                        feature: producer,
                        local_id: "body#declared".to_owned().try_into().unwrap(),
                    }],
                    "synthetic:native-selection#0".into(),
                )
                .unwrap(),
            }),
        ),
        native_ref: None,
    });

    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert!(report.findings.is_empty(), "{:?}", report.findings);
    ir.model.features[1].evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(FeatureOperation::BaseFeature {
            bodies: BodySelection::Generated { bodies, .. },
        }) = definition
        else {
            panic!("test consumer must retain its generated body selection");
        };
        *bodies = vec![
            GeneratedBodyRef::new(bodies[0].feature.clone(), "body#undeclared".into()).unwrap(),
        ]
        .try_into()
        .unwrap();
    });
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.message == "generated body selection is invalid"));

    let producer_id =
        || FeatureId::mint("synthetic:test:feature#0-producer").expect("identity grammar");
    let row = |local_id: &str, native: &str| {
        crate::features::selections::BodyMember::new(
            GeneratedBodyRef::new(producer_id(), local_id.into()).unwrap(),
            cadmpeg_core::text::NonBlankString::new(native.to_owned()).unwrap(),
        )
    };
    for (rows, valid) in [
        (vec![row("body#declared", "native#0")], true),
        (
            vec![
                row("body#declared", "native#0"),
                row("body#undeclared", "native#1"),
            ],
            false,
        ),
    ] {
        ir.model.features[1].evaluation.edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::BaseFeature { bodies }) = definition
            else {
                panic!("test consumer must retain its body selection");
            };
            *bodies = BodySelection::GeneratedSet {
                members: crate::features::selections::BodyMembers::try_from_rows(rows).unwrap(),
            };
        });
        let invalid = validate_neutral(&ir, Vec::new())
            .expect("validate the neutral model")
            .findings
            .iter()
            .any(|finding| finding.message == "generated body selection is invalid");
        assert_eq!(invalid, !valid);
    }
}

#[test]
fn reference_images_require_valid_assets_and_plane_placements() {
    use crate::assets::{Asset, AssetContent, AssetId};
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use crate::math::Point2;

    let asset_id = AssetId::mint("synthetic:test:asset#reference-image").expect("identity grammar");
    let feature_id =
        FeatureId::mint("synthetic:test:feature#reference-image").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.model.assets.push(
        Asset::try_new(
            asset_id.clone(),
            Some("reference.png".into()),
            Some("image/png".into()),
            AssetContent::Embedded {
                data: crate::assets::AssetData::new(vec![1, 2, 3]).expect("nonempty asset data"),
            },
            None,
        )
        .expect("valid asset"),
    );
    ir.model.features.push(Feature {
        product_definition: None,
        id: feature_id.clone(),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::ReferenceImage {
                asset: asset_id,
                visible: true,
                mirror_u: false,
                mirror_v: false,
                frame: crate::features::geometry::FeatureUnitPlaneFrame::new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(1.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                )
                .unwrap(),
                bounds: crate::features::geometry::FeatureImageBounds::new([
                    Point2::new(-10.0, -5.0),
                    Point2::new(10.0, 5.0),
                ])
                .unwrap(),
                opacity: Some(crate::scalar::Fraction::new(0.75).unwrap()),
            }),
        ),
        native_ref: None,
    });
    ir.finalize();
    crate::examples::add_document_root(&mut ir);
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .is_ok());
    assert_eq!(
        json::to_value(&ir.model.assets[0]).unwrap()["content"]["data"],
        "AQID"
    );

    ir.model.assets.clear();
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert!(report.findings.iter().any(|finding| {
        finding.entity.as_deref() == Some(feature_id.as_str())
            && finding.message.contains("reference-image asset")
    }));
}

#[test]
fn decals_require_valid_assets_faces_and_opacity() {
    use crate::assets::{Asset, AssetContent, AssetId};
    use crate::features::datums::DecalMapping;
    use crate::features::selections::FaceSelection;
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};

    let asset_id = AssetId::mint("synthetic:test:asset#decal").expect("identity grammar");
    let feature_id = FeatureId::mint("synthetic:test:feature#decal").expect("identity grammar");
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let face_id = ir.geometry.faces[0].id.clone();
    ir.model.assets.push(
        Asset::try_new(
            asset_id.clone(),
            Some("decal.png".into()),
            Some("image/png".into()),
            AssetContent::Embedded {
                data: crate::assets::AssetData::new(vec![1, 2, 3]).expect("nonempty asset data"),
            },
            None,
        )
        .expect("valid asset"),
    );
    ir.model.features.push(Feature {
        product_definition: None,
        id: feature_id.clone(),
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::Decal {
                asset: asset_id,
                faces: FaceSelection::Faces(vec![face_id]),
                mapping: DecalMapping::FitToFaces,
                opacity: Some(crate::scalar::Fraction::new(0.75).unwrap()),
            }),
        ),
        native_ref: None,
    });
    ir.finalize();
    crate::examples::add_document_root(&mut ir);
    assert!(validate_neutral(&ir, Vec::new())
        .expect("validate the neutral model")
        .is_ok());
}

#[test]
fn input_edge_geometry_names_its_own_state_members_once() {
    use crate::features::evaluation::{FeatureInputTopology, HistoricalEdgeGeometry};
    use crate::features::geometry::FinitePoint3;
    use crate::features::selections::DistinctMembers;
    use crate::features::{Feature, FeatureDefinition, FeatureId};
    use crate::ids::{FeatureInputTopologyId, HistoricalEdgeId, HistoricalFaceId};

    let feature_id = FeatureId::mint("test:model:feature#fillet").expect("identity grammar");
    let edge = HistoricalEdgeId::mint("test:model:historical-edge#1").expect("valid identity");
    let face = HistoricalFaceId::mint("test:model:historical-face#1").expect("valid identity");
    let geometry = |edge: &str, face: &str| HistoricalEdgeGeometry {
        edge: HistoricalEdgeId::mint(edge).unwrap(),
        interior: FinitePoint3::new(Point3::new(0.0, 0.0, 5.0)).unwrap(),
        tangent: Some(crate::units::UnitVector3::Z_AXIS),
        start: FinitePoint3::new(Point3::new(0.0, 0.0, 0.0)),
        end: FinitePoint3::new(Point3::new(0.0, 0.0, 10.0)),
        faces: DistinctMembers::try_from(vec![HistoricalFaceId::mint(face).unwrap()]).unwrap(),
        carrier: None,
        supports: Vec::new(),
    };
    let mut ir = CadIr::empty();
    ir.model
        .feature_input_topologies
        .push(FeatureInputTopology {
            face_owners: Vec::new(),
            face_geometry: Vec::new(),
            body_writers: Vec::new(),
            id: FeatureInputTopologyId::mint("test:model:feature-input#fillet").unwrap(),
            input_of: feature_id.clone(),
            bodies: DistinctMembers::default(),
            faces: DistinctMembers::try_from(vec![face.clone()]).unwrap(),
            edges: DistinctMembers::try_from(vec![edge.clone()]).unwrap(),
            vertices: DistinctMembers::default(),
            edge_geometry: vec![geometry(edge.as_str(), face.as_str())],
            native_ref: None,
        });
    ir.model.features.push(Feature {
        product_definition: None,
        id: feature_id,
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(crate::features::FeatureOperation::Native {
                kind: "Fillet".into(),
                parameters: BTreeMap::new(),
            }),
        ),
        native_ref: None,
    });
    let state_findings = |ir: &CadIr| {
        validate_neutral(ir, Vec::new())
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| finding.entity.as_deref() == Some("test:model:feature-input#fillet"))
            .count()
    };
    assert_eq!(state_findings(&ir), 0);

    ir.model.feature_input_topologies[0]
        .edge_geometry
        .push(geometry(edge.as_str(), face.as_str()));
    assert_eq!(state_findings(&ir), 1);

    ir.model.feature_input_topologies[0].edge_geometry = vec![geometry(
        "test:model:historical-edge#missing",
        "test:model:historical-face#missing",
    )];
    assert_eq!(state_findings(&ir), 2);
}

#[test]
fn input_face_owners_name_their_own_state_members_once() {
    use crate::features::evaluation::{FeatureInputTopology, HistoricalFaceOwner};
    use crate::features::selections::DistinctMembers;
    use crate::features::{Feature, FeatureDefinition, FeatureId};
    use crate::ids::{FeatureInputTopologyId, HistoricalBodyId, HistoricalFaceId};

    let feature_id = FeatureId::mint("test:model:feature#offset").expect("identity grammar");
    let face = HistoricalFaceId::mint("test:model:historical-face#1").expect("valid identity");
    let body = HistoricalBodyId::mint("test:model:historical-body#1").expect("valid identity");
    let other = HistoricalBodyId::mint("test:model:historical-body#2").expect("valid identity");
    let owner = |face: &HistoricalFaceId, body: &HistoricalBodyId| HistoricalFaceOwner {
        face: face.clone(),
        body: body.clone(),
    };
    let mut ir = CadIr::empty();
    ir.model
        .feature_input_topologies
        .push(FeatureInputTopology {
            face_owners: vec![owner(&face, &body)],
            face_geometry: Vec::new(),
            body_writers: Vec::new(),
            id: FeatureInputTopologyId::mint("test:model:feature-input#offset").unwrap(),
            input_of: feature_id.clone(),
            bodies: DistinctMembers::try_from(vec![body.clone(), other.clone()]).unwrap(),
            faces: DistinctMembers::try_from(vec![face.clone()]).unwrap(),
            edges: DistinctMembers::default(),
            vertices: DistinctMembers::default(),
            edge_geometry: Vec::new(),
            native_ref: None,
        });
    ir.model.features.push(Feature {
        product_definition: None,
        id: feature_id,
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(crate::features::FeatureOperation::Native {
                kind: "OffsetFaces".into(),
                parameters: BTreeMap::new(),
            }),
        ),
        native_ref: None,
    });
    let state_findings = |ir: &CadIr| {
        validate_neutral(ir, Vec::new())
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| finding.entity.as_deref() == Some("test:model:feature-input#offset"))
            .count()
    };
    assert_eq!(state_findings(&ir), 0);

    ir.model.feature_input_topologies[0]
        .face_owners
        .push(owner(&face, &other));
    assert_eq!(state_findings(&ir), 1);

    let missing_body =
        HistoricalBodyId::mint("test:model:historical-body#missing").expect("valid identity");
    let missing_face =
        HistoricalFaceId::mint("test:model:historical-face#missing").expect("valid identity");
    ir.model.feature_input_topologies[0].face_owners = vec![owner(&missing_face, &missing_body)];
    assert_eq!(state_findings(&ir), 2);
}

#[test]
fn input_face_geometry_names_its_own_state_faces_once() {
    use crate::features::evaluation::{
        FeatureInputTopology, HistoricalFaceGeometry, HistoricalFaceSurface,
    };
    use crate::features::selections::DistinctMembers;
    use crate::features::{Feature, FeatureDefinition, FeatureId};
    use crate::ids::{FeatureInputTopologyId, HistoricalFaceId};

    let feature_id = FeatureId::mint("test:model:feature#offset").expect("identity grammar");
    let face = HistoricalFaceId::mint("test:model:historical-face#1").expect("valid identity");
    let geometry = |face: &HistoricalFaceId| HistoricalFaceGeometry {
        face: face.clone(),
        surface: HistoricalFaceSurface::Plane(
            crate::geometry::analytic::PlaneSurface::try_new(
                Point3::new(0.0, 0.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
                Vector3::new(1.0, 0.0, 0.0),
            )
            .unwrap(),
        ),
        reversed: true,
    };
    let mut ir = CadIr::empty();
    ir.model
        .feature_input_topologies
        .push(FeatureInputTopology {
            face_owners: Vec::new(),
            face_geometry: vec![geometry(&face)],
            body_writers: Vec::new(),
            id: FeatureInputTopologyId::mint("test:model:feature-input#offset").unwrap(),
            input_of: feature_id.clone(),
            bodies: DistinctMembers::default(),
            faces: DistinctMembers::try_from(vec![face.clone()]).unwrap(),
            edges: DistinctMembers::default(),
            vertices: DistinctMembers::default(),
            edge_geometry: Vec::new(),
            native_ref: None,
        });
    ir.model.features.push(Feature {
        product_definition: None,
        id: feature_id,
        ordinal: 0,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(crate::features::FeatureOperation::Native {
                kind: "OffsetFaces".into(),
                parameters: BTreeMap::new(),
            }),
        ),
        native_ref: None,
    });
    let state_findings = |ir: &CadIr| {
        validate_neutral(ir, Vec::new())
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| finding.entity.as_deref() == Some("test:model:feature-input#offset"))
            .count()
    };
    assert_eq!(state_findings(&ir), 0);

    ir.model.feature_input_topologies[0]
        .face_geometry
        .push(geometry(&face));
    assert_eq!(state_findings(&ir), 1);

    let missing =
        HistoricalFaceId::mint("test:model:historical-face#missing").expect("valid identity");
    ir.model.feature_input_topologies[0].face_geometry = vec![geometry(&missing)];
    assert_eq!(state_findings(&ir), 1);
}

#[test]
fn revolve_validator_limits_fixed_angles_and_two_side_sum() {
    use crate::features::evaluation::FeatureEvaluation;
    use crate::features::extents::AngularTermination;
    use crate::features::operation_settings::BooleanOp;
    use crate::features::revolve::{
        PartialRevolveConstruction, RevolveConstruction, RevolveExtent,
    };
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use crate::scalar::PositiveAngle;
    use std::f64::consts::{PI, TAU};

    let angle = |value| AngularTermination::Angle {
        angle: PositiveAngle::new(value).unwrap(),
    };
    for (extent, valid) in [
        (
            RevolveExtent::OneSided {
                termination: angle(TAU),
            },
            true,
        ),
        (
            RevolveExtent::OneSided {
                termination: angle(TAU + PI),
            },
            false,
        ),
        (
            RevolveExtent::Symmetric {
                termination: angle(TAU),
            },
            true,
        ),
        (
            RevolveExtent::Symmetric {
                termination: angle(TAU + PI),
            },
            false,
        ),
        (
            RevolveExtent::TwoSided {
                first: angle(PI),
                second: angle(PI),
            },
            true,
        ),
        (
            RevolveExtent::TwoSided {
                first: angle(TAU),
                second: angle(PI),
            },
            false,
        ),
    ] {
        let mut ir = CadIr::empty();
        let mut construction: RevolveConstruction = json::from_value(cadmpeg_core::json!({
            "kind": "unresolved", "value": {"kind": "profile"}
        }))
        .unwrap();
        if let RevolveConstruction::Unresolved(PartialRevolveConstruction::Profile {
            extent: target,
            ..
        }) = &mut construction
        {
            *target = Some(extent);
        } else {
            panic!("default revolution must lack its profile");
        }
        ir.model.features.push(Feature {
            id: FeatureId::mint("test:model:feature#revolve").unwrap(),
            ordinal: 0,
            name: None,
            suppressed: None,
            dependencies: crate::features::selections::DistinctMembers::default(),
            source_properties: BTreeMap::new(),
            source_tag: None,
            source_text: None,
            source_content: crate::features::FeatureContent::default(),
            evaluation: FeatureEvaluation::from_definition(FeatureDefinition::Operation(
                FeatureOperation::Revolve {
                    construction,
                    op: BooleanOp::NewBody,
                },
            )),
            native_ref: None,
            product_definition: None,
        });
        let report = validate_neutral(&ir, Vec::new()).unwrap();
        assert_eq!(
            report.findings.iter().any(|finding| finding
                .message
                .contains("revolution angular travel must not exceed one turn")),
            !valid
        );
    }
}

#[test]
fn input_body_writers_name_state_bodies_once_and_model_features() {
    use crate::features::evaluation::{FeatureInputTopology, HistoricalBodyWriter};
    use crate::features::selections::DistinctMembers;
    use crate::features::{Feature, FeatureDefinition, FeatureId};
    use crate::ids::{FeatureInputTopologyId, HistoricalBodyId};

    let feature = |id: &str, ordinal| Feature {
        product_definition: None,
        id: FeatureId::mint(id).expect("identity grammar"),
        ordinal,
        name: None,
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(crate::features::FeatureOperation::Native {
                kind: "Shell".into(),
                parameters: BTreeMap::new(),
            }),
        ),
        native_ref: None,
    };
    let body = HistoricalBodyId::mint("test:model:historical-body#1").expect("valid identity");
    let writer = |body: &HistoricalBodyId, feature: &str| HistoricalBodyWriter {
        body: body.clone(),
        writer: FeatureId::mint(feature).expect("identity grammar"),
    };
    let mut ir = CadIr::empty();
    ir.model
        .features
        .push(feature("test:model:feature#extrude", 0));
    ir.model
        .features
        .push(feature("test:model:feature#shell", 1));
    ir.model
        .feature_input_topologies
        .push(FeatureInputTopology {
            face_owners: Vec::new(),
            face_geometry: Vec::new(),
            body_writers: vec![writer(&body, "test:model:feature#extrude")],
            id: FeatureInputTopologyId::mint("test:model:feature-input#shell").unwrap(),
            input_of: FeatureId::mint("test:model:feature#shell").unwrap(),
            bodies: DistinctMembers::try_from(vec![body.clone()]).unwrap(),
            faces: DistinctMembers::default(),
            edges: DistinctMembers::default(),
            vertices: DistinctMembers::default(),
            edge_geometry: Vec::new(),
            native_ref: None,
        });
    let state_findings = |ir: &CadIr| {
        validate_neutral(ir, Vec::new())
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| finding.entity.as_deref() == Some("test:model:feature-input#shell"))
            .count()
    };
    assert_eq!(state_findings(&ir), 0);

    ir.model.feature_input_topologies[0]
        .body_writers
        .push(writer(&body, "test:model:feature#extrude"));
    assert_eq!(state_findings(&ir), 1);

    ir.model.feature_input_topologies[0].body_writers =
        vec![writer(&body, "test:model:feature#absent")];
    assert_eq!(state_findings(&ir), 1);

    let missing = HistoricalBodyId::mint("test:model:historical-body#missing").unwrap();
    ir.model.feature_input_topologies[0].body_writers =
        vec![writer(&missing, "test:model:feature#extrude")];
    assert_eq!(state_findings(&ir), 1);
}

#[test]
fn occurrence_body_selection_must_name_an_occurrence_and_bodies() {
    use crate::features::selections::BodySelection;
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use crate::ids::{BodyId, OccurrenceId};

    const OCCURRENCE: &str = "synthetic:test:occurrence#placed";
    const MISSING_BODY: &str = "synthetic:test:body#missing";
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let body = ir.geometry.bodies[0].id.clone();
    let selection = |bodies: Vec<BodyId>| BodySelection::Occurrence {
        occurrence: OccurrenceId::mint(OCCURRENCE).expect("identity grammar"),
        occurrence_path: Vec::new(),
        bodies: bodies.try_into().unwrap(),
        native: "synthetic:native-selection#0".into(),
    };
    ir.model.features.push(Feature {
        product_definition: None,
        id: FeatureId::mint("synthetic:test:feature#consumer").expect("identity grammar"),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),
        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::BaseFeature {
                bodies: selection(vec![body.clone()]),
            }),
        ),
        native_ref: None,
    });
    let messages = |ir: &CadIr| {
        validate_neutral(ir, Vec::new())
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .map(|finding| finding.message)
            .collect::<Vec<_>>()
    };
    let missing_occurrence = format!("references missing body-selection occurrence `{OCCURRENCE}`");
    let missing_body = format!("references missing selected body `{MISSING_BODY}`");
    assert!(messages(&ir).contains(&missing_occurrence));

    let mut placed = crate::products::Occurrence::new(
        OccurrenceId::mint(OCCURRENCE).expect("identity grammar"),
        ir.model.product_definitions[0].id.clone(),
        None,
    );
    placed.native_ref = None;
    ir.model.occurrences.push(placed);
    let found = messages(&ir);
    assert!(!found.contains(&missing_occurrence), "{found:?}");
    assert!(!found.contains(&missing_body), "{found:?}");

    ir.model.features[0].evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(FeatureOperation::BaseFeature { bodies }) = definition
        else {
            panic!("test consumer must retain its body selection");
        };
        *bodies = selection(vec![
            body.clone(),
            BodyId::mint(MISSING_BODY).expect("identity grammar"),
        ]);
    });
    assert!(messages(&ir).contains(&missing_body));

    let outside = |ir: &CadIr| {
        messages(ir)
            .iter()
            .any(|message| message.contains("outside its prototype"))
    };
    ir.model.features[0].evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(FeatureOperation::BaseFeature { bodies }) = definition
        else {
            panic!("test consumer must retain its body selection");
        };
        *bodies = selection(vec![body.clone()]);
    });
    assert!(ir.model.product_definitions[0].bodies.contains(&body));
    assert!(!outside(&ir));

    let mut empty = ir.model.product_definitions[0].clone();
    empty.id = crate::ids::ProductDefinitionId::mint("synthetic:test:definition#empty")
        .expect("identity grammar");
    empty.bodies.clear();
    empty.occurrences.clear();
    ir.model.occurrences[0].prototype = empty.id.clone();
    ir.model.product_definitions.push(empty);
    assert!(outside(&ir));

    ir.model.occurrences[0].prototype = ir.model.product_definitions[0].id.clone();
    ir.model.features[0].evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(FeatureOperation::BaseFeature {
            bodies: BodySelection::Occurrence {
                occurrence_path, ..
            },
        }) = definition
        else {
            panic!("test consumer must retain its occurrence selection");
        };
        occurrence_path.push("nested".into());
    });
    assert!(outside(&ir));
}

#[test]
fn split_body_path_requires_sketch_and_curve() {
    use crate::features::profiles::PathRef;
    use crate::features::{Feature, FeatureDefinition, FeatureId, FeatureOperation};
    use crate::sketches::SketchId;

    let sketch = SketchId::mint("synthetic:test:sketch#missing").unwrap();
    let definition = FeatureDefinition::Operation(FeatureOperation::SplitBody {
        targets: crate::features::selections::BodySelection::Native("synthetic:targets".into()),
        tool: crate::features::direct_edit::SplitBodyTool::Path(PathRef::SketchCurves {
            sketch,
            curves: vec![crate::sketches::SketchEntityId::mint(
                "synthetic:test:sketch-entity#missing",
            )
            .unwrap()]
            .try_into()
            .unwrap(),
        }),
        extend_tool: None,
    });
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let split_id = FeatureId::mint("synthetic:test:feature#sketch-ref").unwrap();
    ir.model.features.push(Feature {
        product_definition: None,
        id: split_id.clone(),
        ordinal: 0,
        name: None,
        suppressed: Some(false),
        dependencies: crate::features::selections::DistinctMembers::default(),
        source_properties: std::collections::BTreeMap::new(),
        source_tag: None,
        source_text: None,
        source_content: crate::features::FeatureContent::default(),

        evaluation: crate::features::evaluation::FeatureEvaluation::from_definition(definition),
        native_ref: None,
    });
    ir.finalize();
    let report = validate_neutral(&ir, Vec::new()).expect("validate the neutral model");
    assert_eq!(
        report
            .findings
            .iter()
            .filter(|finding| finding.message.contains("missing sketch curve path"))
            .count(),
        1
    );
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.message.contains("sketch path curve")));
    let sketch = SketchId::mint("synthetic:test:sketch#present").unwrap();
    ir.model.sketches.push(crate::sketches::Sketch {
        id: sketch.clone(),
        name: None,
        configuration: None,
        visible: None,
        placement: crate::sketches::SketchPlacement::Unresolved {},
        profiles: crate::sketches::SketchProfiles::default(),
        native_ref: None,
    });
    let split_index = ir
        .model
        .features
        .iter()
        .position(|feature| feature.id == split_id)
        .unwrap();
    let mut owner = ir.model.features[split_index].clone();
    owner.id = FeatureId::mint("synthetic:test:feature#sketch-owner").unwrap();
    owner.evaluation = crate::features::evaluation::FeatureEvaluation::from_definition(
        FeatureDefinition::Operation(FeatureOperation::Sketch {
            sketch: crate::features::SketchFeatureBinding::Planar(Some(sketch.clone())),
        }),
    );
    let owner_id = owner.id.clone();
    ir.model.features[split_index].ordinal = 1;
    ir.model.features[split_index].evaluation =
        crate::features::evaluation::FeatureEvaluation::from_definition(
            FeatureDefinition::Operation(FeatureOperation::SplitBody {
                targets: crate::features::selections::BodySelection::Native(
                    "synthetic:targets".into(),
                ),
                tool: crate::features::direct_edit::SplitBodyTool::Path(PathRef::Sketch(sketch)),
                extend_tool: None,
            }),
        );
    ir.model.features.insert(0, owner);
    ir.finalize();
    let report = validate_neutral(&ir, Vec::new()).unwrap();
    assert!(report
        .findings
        .iter()
        .any(|finding| finding.message.contains("omits sketch path dependency")));
    let split = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.id == split_id)
        .unwrap();
    split.dependencies = vec![owner_id].try_into().unwrap();
    let report = validate_neutral(&ir, Vec::new()).unwrap();
    assert!(!report
        .findings
        .iter()
        .any(|finding| finding.message.contains("omits sketch path dependency")));
}
