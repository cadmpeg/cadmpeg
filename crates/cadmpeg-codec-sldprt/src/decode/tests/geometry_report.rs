// SPDX-License-Identifier: Apache-2.0
//! Geometry-report and native-relation design-loss tests.

use crate::classification::FeatureInputRelationFamily;
use crate::container::ContainerScan;
use crate::decode::append_design_losses;
use crate::decode::multiply_projected_sketch_relation_records;
use crate::decode::unbound_feature_input_operation_objects;
use crate::decode::unprojected_sketch_relation_records;
use crate::decode::Brep;
use crate::design_read::nodes::{Node, Role};
use crate::design_read::parameters::{Parameter, ParameterValue, Pmi, PmiDimensionSubtype};
use crate::design_read::sketches::{SketchEntity, SketchGeometry};
use crate::design_read::DesignRead;
use crate::native::SldprtNative;
use crate::records::FeatureSource;
use crate::records::ObjectId;
use crate::records::{
    Feature as NativeFeature, FeatureHistory, FeatureInputClass, FeatureInputLane,
    FeatureInputName, FeatureInputRelationBinding, FeatureInputRelationInstance, SketchInputEntity,
    SketchInputKind, SketchInputLink, SketchRelationKind,
};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::CadIr;
use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

#[test]
fn only_sketch_owned_relation_records_without_constraints_are_counted() {
    let mut read = DesignRead::default();
    read.nodes.push(Node {
        id: mint::<FeatureId>("synthetic:test:id#sketch-feature"),
        name: None,
        suppressed: false,
        native_ref: "feature".into(),
        role: Role::Sketch(Some(mint::<SketchId>("synthetic:test:id#sketch"))),
        references: Vec::new(),
        repeats: None,
    });
    read.sketch_entities.push(
        SketchEntity::new(
            mint::<SketchEntityId>("synthetic:test:id#represented-geometry"),
            mint::<SketchId>("synthetic:test:id#sketch"),
            SketchGeometry::native(
                cadmpeg_core::text::NonBlankString::new("UnknownGeometry")
                    .expect("nonempty source identity"),
            ),
        )
        .with_native_ref(Some("geometry-marker".into())),
    );
    let marker = |id: &str, ordinal, kind| {
        let marker_id: String = id.into();
        let marker_parent: String = "lane".into();
        let mut constructed_marker =
            SketchInputEntity::new(marker_id, marker_parent, ordinal, u64::from(ordinal), kind);
        constructed_marker.feature_ref = Some("feature".into());
        constructed_marker.state_value = None;
        constructed_marker.coordinates_m = None;
        constructed_marker.links = None;
        constructed_marker
    };
    let relation = FeatureInputRelationInstance {
        id: "relation-instance".into(),
        parent: "lane".into(),
        ordinal: 0,
        offset: 0,
        family: FeatureInputRelationFamily::PointPointDistance,
        class_ref: "class".into(),
        feature_ref: "feature".into(),
        scalars: crate::records::relation_scalars::RelationScalars::from_refs(
            vec!["scalar".into()],
            Some("scalar".into()),
            None,
        )
        .unwrap(),
        operands: Vec::new(),
    };
    let binding =
        |id: &str, class_ref: &str, scalar_ref: &str, ordinal| FeatureInputRelationBinding {
            id: id.into(),
            parent: "lane".into(),
            ordinal,
            offset: u64::from(ordinal),
            class_ref: class_ref.into(),
            family: FeatureInputRelationFamily::PointPointDistance,
            scalar_ref: scalar_ref.into(),
            feature_ref: Some("feature".into()),
        };
    let mut relation_marker = marker(
        "relation-marker",
        0,
        SketchInputKind::Relation(SketchRelationKind::Horizontal),
    );
    relation_marker.links = crate::records::SketchInputLinks::new(
        0,
        relation_marker
            .links()
            .iter()
            .cloned()
            .chain(std::iter::once(SketchInputLink {
                local_id: 1,
                entity_ref: "geometry-marker".into(),
            }))
            .collect(),
    );
    let native = SldprtNative {
        feature_input_lanes: vec![FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: Vec::new().into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: Vec::new(),
            relation_bindings: vec![
                binding("grouped-binding", "class", "scalar", 0),
                binding("orphan-binding", "other-class", "other-scalar", 1),
            ],
            relation_instances: vec![relation],
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: vec![
                relation_marker,
                marker(
                    "dimension-handle",
                    1,
                    SketchInputKind::Relation(SketchRelationKind::Distance),
                ),
                marker("geometry-marker", 2, SketchInputKind::from_native_code(99)),
                marker(
                    "operandless-relation-marker",
                    3,
                    SketchInputKind::Relation(SketchRelationKind::Vertical),
                ),
            ],
        }],
        ..SldprtNative::default()
    };

    assert_eq!(unprojected_sketch_relation_records(&read, &native), 3);

    read.nodes[0].role = Role::Other;
    assert_eq!(unprojected_sketch_relation_records(&read, &native), 0);
}

#[test]
fn native_relation_records_have_at_most_one_neutral_owner() {
    let mut read = DesignRead::default();
    let entity = |id: &str, native_ref: &str| {
        SketchEntity::new(
            SketchEntityId::mint(id).unwrap(),
            mint::<SketchId>("synthetic:test:id#sketch"),
            SketchGeometry::native(
                cadmpeg_core::text::NonBlankString::new("UnknownGeometry")
                    .expect("nonempty source identity"),
            ),
        )
        .with_native_ref(Some(native_ref.into()))
    };
    read.sketch_entities = vec![
        entity("synthetic:test:id#first", "relation-marker"),
        entity("synthetic:test:id#second", "relation-marker"),
        entity("synthetic:test:id#profile", "profile-stream-record"),
    ];
    let native = SldprtNative {
        feature_input_lanes: vec![FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: Vec::new().into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: vec![
                {
                    let marker_id: String = "relation-marker".into();
                    let marker_parent: String = "lane".into();
                    let mut constructed_marker = SketchInputEntity::new(
                        marker_id,
                        marker_parent,
                        0,
                        0,
                        SketchInputKind::Relation(SketchRelationKind::Horizontal),
                    );
                    constructed_marker.feature_ref = Some("feature".into());
                    constructed_marker.state_value = None;
                    constructed_marker.coordinates_m = None;
                    constructed_marker.links = crate::records::SketchInputLinks::new(
                        0,
                        vec![SketchInputLink {
                            local_id: 1,
                            entity_ref: "geometry-marker".into(),
                        }],
                    );
                    constructed_marker
                },
                {
                    let marker_id: String = "geometry-marker".into();
                    let marker_parent: String = "lane".into();
                    let mut constructed_marker = SketchInputEntity::new(
                        marker_id,
                        marker_parent,
                        1,
                        1,
                        SketchInputKind::from_native_code(99),
                    );
                    constructed_marker.feature_ref = Some("feature".into());
                    constructed_marker = constructed_marker.with_test_identity(None, Some(1));
                    constructed_marker.state_value = None;
                    constructed_marker.coordinates_m = None;
                    constructed_marker.links = None;
                    constructed_marker
                },
            ],
        }],
        ..SldprtNative::default()
    };

    assert_eq!(
        multiply_projected_sketch_relation_records(&read, &native),
        1
    );
}

#[test]
fn direct_feature_input_operations_require_unique_history_bindings() {
    let class_name = "moExtrusion_c";
    let mut lane = FeatureInputLane {
        id: "lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: vec![FeatureInputClass {
            id: "class".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 10,
            name: class_name.into(),
        }],
        names: vec![FeatureInputName {
            id: "name".into(),
            parent: "lane".into(),
            ordinal: 0,
            offset: 10 + 6 + cadmpeg_core::decode::u64_from_index(class_name.len()),
            object_id: ObjectId::from_value(42),
            value: "Boss".into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    };
    let mut native = SldprtNative {
        feature_input_lanes: vec![lane.clone()],
        ..SldprtNative::default()
    };
    assert_eq!(unbound_feature_input_operation_objects(&native), 1);

    native.feature_histories.push(FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![NativeFeature {
            id: "feature".into(),
            parent: "history".into(),
            xml_tag: "Extrusion".into(),
            tree_parent: None,
            source_id: FeatureSource::from_value(42),
            ordinal: 0,
            name: "Boss".into(),
            kind: "Extrusion".into(),
            input_class: Some(class_name.into()),
            suppressed: false,
            parameters: BTreeMap::new(),
            dimension_properties: BTreeMap::new(),
            properties: BTreeMap::new(),
            text: None,
            content: Vec::new(),
        }],
    });
    assert_eq!(unbound_feature_input_operation_objects(&native), 0);
    native.feature_histories[0].features[0].input_class = None;
    assert_eq!(unbound_feature_input_operation_objects(&native), 0);
    native.feature_histories[0].features[0].xml_tag = "Sketch".into();
    native.feature_histories[0].features[0].kind = "Sketch".into();
    native.feature_histories[0].features[0].name = "Profile".into();
    lane.classes[0].name = "moProfileFeature_c".into();
    lane.names[0].offset =
        10 + 6 + cadmpeg_core::decode::u64_from_index("moProfileFeature_c".len());
    lane.names[0].value = "Profile".into();
    native.feature_input_lanes = vec![lane.clone()];
    assert_eq!(unbound_feature_input_operation_objects(&native), 0);
    native.feature_histories[0].features[0].xml_tag = "Extrusion".into();
    native.feature_histories[0].features[0].kind = "Extrusion".into();
    native.feature_histories[0].features[0].name = "Boss".into();
    native.feature_histories[0].features[0].input_class = Some(class_name.into());
    lane.classes[0].name = class_name.into();
    lane.names[0].offset = 10 + 6 + cadmpeg_core::decode::u64_from_index(class_name.len());
    lane.names[0].value = "Boss".into();
    native.feature_input_lanes = vec![lane.clone()];
    native.feature_histories[0].features[0].input_class = Some("moSweep_c".into());
    assert_eq!(unbound_feature_input_operation_objects(&native), 1);
    native.feature_histories[0].features[0].input_class = Some(class_name.into());
    native.feature_histories[0].features[0].source_id = None;
    assert_eq!(unbound_feature_input_operation_objects(&native), 0);
    let mut duplicate = native.feature_histories[0].features[0].clone();
    duplicate.id = "duplicate-feature".into();
    native.feature_histories[0].features.push(duplicate);
    assert_eq!(unbound_feature_input_operation_objects(&native), 1);

    lane.names[0].offset += 1;
    native.feature_input_lanes = vec![lane];
    assert_eq!(unbound_feature_input_operation_objects(&native), 0);

    let origin = "moOriginProfileFeature_c";
    native.feature_histories.clear();
    native.feature_input_lanes = vec![FeatureInputLane {
        id: "origin-lane".into(),
        configuration: None,
        native_payload: Vec::new().into(),
        classes: vec![FeatureInputClass {
            id: "origin-class".into(),
            parent: "origin-lane".into(),
            ordinal: 0,
            offset: 10,
            name: origin.into(),
        }],
        names: vec![FeatureInputName {
            id: "origin-name".into(),
            parent: "origin-lane".into(),
            ordinal: 0,
            offset: 10 + 6 + cadmpeg_core::decode::u64_from_index(origin.len()),
            object_id: ObjectId::from_value(42),
            value: "Origin".into(),
        }],
        scalars: Vec::new(),
        relation_bindings: Vec::new(),
        relation_instances: Vec::new(),
        body_selections: Vec::new(),
        edge_selections: Vec::new(),
        surface_selections: Vec::new(),
        generated_surface_identities: Vec::new(),
        references: Vec::new(),
        sketch_entities: Vec::new(),
    }];
    assert_eq!(unbound_feature_input_operation_objects(&native), 0);
}

#[test]
fn native_dimension_subtypes_are_reported() {
    let ir = CadIr::empty();
    let mut read = DesignRead::default();
    let owner = mint::<FeatureId>("synthetic:test:id#owner");
    read.nodes.push(Node {
        id: owner.clone(),
        name: Some("Feature".into()),
        suppressed: false,
        native_ref: "feature".into(),
        role: Role::Other,
        references: Vec::new(),
        repeats: None,
    });
    read.parameters.push(Parameter {
        id: mint::<ParameterId>("synthetic:test:id#parameter"),
        owner: Some(owner),
        ordinal: 0,
        name: "D1".into(),
        expression: "1".into(),
        display: None,
        value: Some(ParameterValue::Real(
            cadmpeg_ir::scalar::FiniteReal::new(1.0).unwrap(),
        )),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: Some(Pmi {
            subtype: PmiDimensionSubtype::Native("Ordinate".into()),
            precision: 3,
            display_text: None,
            basic: false,
            inspection: false,
            reference_only: false,
            native_ref: "native:pmi".into(),
        }),
        native_ref: None,
    });
    let mut report = super::empty_report(true);

    append_design_losses(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &ir,
        &read,
        &mut report,
    )
    .unwrap();

    assert!(report.losses.iter().any(|loss| {
        loss.message
            == "0 semantic dimension record(s) are not bound to parameters; 1 parameter dimension(s) retain native subtypes."
    }));
}

#[test]
fn an_edge_on_a_point_does_not_leave_a_closed_shell_open() {
    use cadmpeg_ir::geometry::analytic::DegenerateCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::topology::{EdgeCarrier, EdgeEnds};

    let cube = cadmpeg_test_support::solids::source_less_cube().geometry;
    let mut brep = Brep {
        faces: cube.faces,
        loops: cube.loops,
        coedges: cube.coedges,
        edges: cube.edges,
        curves: cube.curves,
        ..Brep::default()
    };
    let unpaired = |brep: &Brep| {
        super::super::brep_losses(&mut brep.clone())
            .iter()
            .any(|loss| loss.code == crate::loss::SldprtLossCode::TopologyShellEdgeUnpaired.kind())
    };
    assert!(!unpaired(&brep));

    let curve = "test:model:curve#pole";
    brep.curves.push(Curve::new(
        curve.try_into().unwrap(),
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
            DegenerateCurve::try_new(cube.points[0].position().get()).unwrap(),
        )),
    ));
    let mut edge = brep.edges[0].clone();
    let vertex = edge.start().unwrap().clone();
    edge.id = "test:model:edge#pole".try_into().unwrap();
    edge.carrier = EdgeCarrier::unbounded(Some(curve.try_into().unwrap()));
    edge.ends = Some(EdgeEnds::new(vertex.clone(), vertex));
    let mut coedge = brep.coedges[0].clone();
    coedge.id = "test:model:coedge#pole".try_into().unwrap();
    coedge.radial_next = coedge.id.clone();
    coedge.edge = edge.id.clone();
    brep.edges.push(edge);
    brep.coedges.push(coedge);
    assert!(!unpaired(&brep));

    brep.coedges.remove(0);
    assert!(unpaired(&brep));
}

#[test]
fn geometry_report_surfaces_ambiguous_pcurve_loss() {
    let scan = ContainerScan {
        source_image: &[],
        version: None,
        blocks: Vec::new(),
        directory: Vec::new(),
        cache_cells: Vec::new(),
        compound_streams: Vec::new(),
        solidworks: crate::container::SolidWorksEnvelopeScan::default(),
        given_up: Vec::new(),
        noncanonical: Vec::new(),
        configuration_bodies: false,
    };
    let mut decoded = Brep::default();
    decoded.stats.ambiguous_pcurve_parameters = 2;

    let classification = crate::dialect::classify_layers(&scan).unwrap();
    let report = super::super::build_geometry_report(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &scan,
        &mut decoded,
        &classification,
        crate::container::notes(&scan),
    )
    .unwrap();
    assert!(report.losses.iter().any(|loss| {
        loss.code == crate::loss::SldprtLossCode::GeometryPcurveAmbiguous.kind()
            && loss.message.contains("2 pcurve(s)")
    }));
}

#[test]
fn an_open_sheet_body_does_not_report_unpaired_shell_edges() {
    use cadmpeg_ir::topology::BodyKind;

    let cube = cadmpeg_test_support::solids::source_less_cube().geometry;
    let face = cube.faces[0].clone();
    let loops: Vec<_> = cube
        .loops
        .into_iter()
        .filter(|ring| ring.face == face.id)
        .collect();
    let loop_ids: std::collections::HashSet<_> = loops.iter().map(|ring| &ring.id).collect();
    let coedges: Vec<_> = cube
        .coedges
        .into_iter()
        .filter(|coedge| loop_ids.contains(&coedge.owner_loop))
        .collect();
    let edge_ids: std::collections::HashSet<_> =
        coedges.iter().map(|coedge| &coedge.edge).collect();
    let edges: Vec<_> = cube
        .edges
        .into_iter()
        .filter(|edge| edge_ids.contains(&edge.id))
        .collect();
    let mut bodies = cube.bodies;
    bodies[0].kind = BodyKind::Sheet;
    let mut brep = Brep {
        bodies,
        regions: cube.regions,
        shells: cube.shells,
        faces: vec![face],
        loops,
        coedges,
        edges,
        curves: cube.curves,
        ..Brep::default()
    };

    let losses = super::super::brep_losses(&mut brep);
    assert!(
        !losses
            .iter()
            .any(|loss| loss.code == crate::loss::SldprtLossCode::TopologyShellEdgeUnpaired.kind()),
        "unexpected unpaired shell edge loss: {losses:?}"
    );
}

#[test]
fn geometry_report_aggregates_surface_solver_caps_across_partitions() {
    let scan = ContainerScan {
        source_image: &[],
        version: None,
        blocks: Vec::new(),
        directory: Vec::new(),
        cache_cells: Vec::new(),
        compound_streams: Vec::new(),
        solidworks: crate::container::SolidWorksEnvelopeScan::default(),
        given_up: Vec::new(),
        noncanonical: Vec::new(),
        configuration_bodies: false,
    };
    let mut decoded = Brep::default();
    decoded.stats.surface_solver_capped.push("coedge#1");
    decoded.stats.surface_solver_capped.push("coedge#2");
    let mut partition = Brep::default();
    partition.stats.surface_solver_capped.push("coedge#3");
    super::super::merge_brep(&mut decoded, partition).unwrap();

    let classification = crate::dialect::classify_layers(&scan).unwrap();
    let report = super::super::build_geometry_report(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &scan,
        &mut decoded,
        &classification,
        crate::container::notes(&scan),
    )
    .unwrap();
    let capped = report
        .losses
        .iter()
        .filter(|loss| {
            loss.code == crate::loss::SldprtLossCode::GeometrySurfaceSolverWorkCapped.kind()
        })
        .collect::<Vec<_>>();
    assert_eq!(capped.len(), 1);
    assert_eq!(
        capped[0].message,
        "3 coedge pcurve(s) were skipped because a NURBS surface solve exceeded the local work \
         cap SURFACE_SOLVER_LOCAL_WORK (1000000): coedge#1, coedge#2, coedge#3."
    );
}

fn relation_row_payload() -> (Vec<u8>, usize) {
    let mut payload = Vec::new();
    payload.extend_from_slice(&1u32.to_le_bytes());
    payload.extend_from_slice(&[0; 10]);
    let marker = payload.len();
    push_fields(&mut payload, "ff ff 1f 00 03 ff*8 00 00 80 bf");
    payload.resize(marker + 48, 0);
    payload.extend_from_slice(&1.0f64.to_le_bytes());
    payload.resize(marker + 64, 0);
    push_fields(&mut payload, "1e 00 f64:0.0 f64:0.0 00*4");
    payload.resize(marker + 104, 0);
    let row = payload.len();
    push_fields(&mut payload, "u32:4 02 00 u16:0 00 00 fe ff 00 00");
    payload.resize(row + 64, 0);
    (payload, row)
}

#[test]
fn a_relation_row_without_a_constraint_raises_the_unprojected_count() {
    let (payload, _) = relation_row_payload();
    let mut native = SldprtNative {
        feature_input_lanes: vec![FeatureInputLane {
            id: "lane".into(),
            configuration: None,
            native_payload: payload.into(),
            classes: Vec::new(),
            names: Vec::new(),
            scalars: Vec::new(),
            relation_bindings: Vec::new(),
            relation_instances: Vec::new(),
            body_selections: Vec::new(),
            edge_selections: Vec::new(),
            surface_selections: Vec::new(),
            generated_surface_identities: Vec::new(),
            references: Vec::new(),
            sketch_entities: Vec::new(),
        }],
        ..SldprtNative::default()
    };
    assert_eq!(
        unprojected_sketch_relation_records(&DesignRead::default(), &native),
        1
    );

    let mut point = SketchInputEntity::new("point", "lane", 0, 14, SketchInputKind::Point);
    point.feature_ref = Some("feature".into());
    native.feature_input_lanes[0].sketch_entities.push(point);
    assert_eq!(
        unprojected_sketch_relation_records(&DesignRead::default(), &native),
        0
    );
}
