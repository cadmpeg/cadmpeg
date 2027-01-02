// SPDX-License-Identifier: Apache-2.0
//! Configuration-lane membership and inherited-state tests.

use crate::configuration::align_configuration_parameter_kinds;
use crate::configuration::configuration_surface_carriers;
use crate::configuration::unresolved_configuration_lanes;
use crate::history::bind::bind_unique_sketch_feature;
use crate::history::tests::feature;
use crate::history::tests::feature_input_lane;
use crate::records::FeatureContent;
use crate::records::FeatureHistory;
use crate::test_support::records::feature_node;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::scalar::Length;
use cadmpeg_test_support::ids::mint;
use std::collections::BTreeMap;

fn configuration(
    name: &str,
    ordinal: u32,
    slot: Option<u32>,
) -> crate::design_read::configurations::Configuration {
    crate::design_read::configurations::Configuration {
        id: cadmpeg_ir::design::ids::ConfigurationId::mint(format!(
            "synthetic:test:id#configuration-{name}"
        ))
        .unwrap(),
        ordinal,
        active: ordinal == 0,
        source_index: slot,
        name: Some(name.into()),
        material: None,
        properties: BTreeMap::new(),
        bodies: None,
        native_ref: None,
    }
}

fn node(
    id: cadmpeg_ir::design::ids::FeatureId,
    native: &str,
    role: crate::design_read::nodes::Role,
) -> crate::design_read::nodes::Node {
    feature_node(id, Some(native), native, role)
}

fn sketch_states(
    ctx: &DecodeContext<'_>,
    ir: &mut cadmpeg_ir::CadIr,
    read: &mut crate::design_read::DesignRead,
    histories: &[FeatureHistory],
    lanes: &[crate::records::FeatureInputLane],
    annotations: &mut cadmpeg_ir::Annotations,
) {
    super::project_configuration_sketch_states_with_cache(
        ctx,
        ir,
        super::ConfigurationSketchSources {
            read,
            histories,
            exact: &crate::resolved_features::profiles::ExactProfiles::default(),
            sweep_assumptions: &mut crate::resolved_features::sweeps::SweepAssumptions::default(),
        },
        crate::resolved_features::lane_cache::CachedLanes {
            lanes,
            context: crate::resolved_features::lane_cache::CachedLaneContext::default(),
        },
        annotations,
        &mut crate::resolved_features::compact_reference_planes::PlaneBindings::default(),
    )
    .unwrap();
}

#[test]
fn configuration_lane_loss_uses_stored_ids_not_partition_indices() {
    let mut configurations = vec![
        configuration("first", 0, Some(8)),
        configuration("second", 1, Some(9)),
    ];
    configurations[0]
        .properties
        .insert(cadmpeg_core::nonblank_literal!("id"), "1".into());
    configurations[1]
        .properties
        .insert(cadmpeg_core::nonblank_literal!("id"), "2".into());

    assert_eq!(
        unresolved_configuration_lanes(
            &configurations,
            &[
                feature_input_lane("first", Some("1")),
                feature_input_lane("second", Some("2")),
            ],
        ),
        0
    );
    assert_eq!(
        unresolved_configuration_lanes(
            &configurations,
            &[
                feature_input_lane("duplicate-first", Some("1")),
                feature_input_lane("duplicate-second", Some("1")),
                feature_input_lane("unmatched", Some("3")),
            ],
        ),
        3
    );
}

fn model_with_one_surface() -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::CadIr::empty();
    ir.geometry
        .surfaces
        .push(cadmpeg_ir::geometry::Surface::new(
            mint::<cadmpeg_ir::ids::SurfaceId>("test:model:entity#model-surface"),
            cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::try_new(
                    cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
                    cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
                    cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
                )
                .unwrap(),
            )),
        ));
    ir
}

#[test]
fn unresolved_configuration_body_membership_reuses_model_surface_carriers() {
    let ir = model_with_one_surface();

    assert_eq!(
        configuration_surface_carriers(&ir, None),
        ir.geometry.surfaces,
    );
}

#[test]
fn resolved_empty_configuration_body_membership_has_no_surface_carriers() {
    let ir = model_with_one_surface();

    assert!(configuration_surface_carriers(&ir, Some(&[])).is_empty());
}

#[test]
fn configuration_sketch_state_reuses_projected_neutral_sketch() {
    use crate::design_read::nodes::Role;
    use crate::design_read::relations::SketchConstraintDefinitionInput;
    use crate::design_read::sketches::{
        Sketch, SketchEntity, SketchGeometry, SketchGeometryDefinition,
    };
    use crate::design_read::spatial_sketches::SpatialSketch;
    use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchId};

    let native_feature = feature("sketch-native", Some("7"), 0);
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![native_feature],
    };
    let feature_id = mint::<cadmpeg_ir::design::ids::FeatureId>("synthetic:test:id#sketch");
    let mut ir = cadmpeg_ir::CadIr::empty();
    let spatial_feature_id =
        mint::<cadmpeg_ir::design::ids::FeatureId>("sldprt:model:feature#spatial");
    let spatial_sketch_id = mint::<SpatialSketchId>("sldprt:model:spatial-sketch#spatial");
    let sketch_id = mint::<SketchId>("synthetic:test:id#projected-sketch");
    let mut read = crate::design_read::DesignRead::default();
    read.sketches.push(Sketch {
        id: sketch_id.clone(),
        name: Some("sketch-native".into()),
        configuration: Some("0".into()),
        placement: crate::design_read::sketches::SketchPlacement::try_resolved(
            cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0),
            cadmpeg_ir::math::Vector3::new(0.0, 0.0, 1.0),
            cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0),
        )
        .unwrap(),
        profiles: crate::design_read::sketches::SketchProfiles::default(),
        native_ref: Some("lane".into()),
    });
    read.sketch_entities.push(
        SketchEntity::new(
            mint::<SketchEntityId>("synthetic:test:id#configuration-line"),
            sketch_id.clone(),
            SketchGeometry::try_from(SketchGeometryDefinition::Line {
                start: cadmpeg_ir::math::Point2::new(0.0, 0.0),
                end: cadmpeg_ir::math::Point2::new(1.0, 0.0),
            })
            .unwrap(),
        )
        .with_native_ref(Some("line-marker".into())),
    );
    read.spatial_sketches.push(SpatialSketch {
        id: spatial_sketch_id.clone(),
        name: Some("spatial-native".into()),
        configuration: Some("0".into()),
        native_ref: Some("lane".into()),
    });
    let configuration = configuration("default", 0, Some(0));
    read.nodes = vec![
        node(feature_id.clone(), "sketch-native", Role::Sketch(None)),
        node(
            spatial_feature_id.clone(),
            "spatial-native",
            Role::SpatialSketch(Some(spatial_sketch_id.clone())),
        ),
    ];
    read.configuration_nodes.insert(
        configuration.id.clone(),
        vec![
            node(feature_id.clone(), "sketch-native", Role::Sketch(None)),
            node(
                spatial_feature_id.clone(),
                "spatial-native",
                Role::SpatialSketch(None),
            ),
        ],
    );
    read.configurations.push(configuration);
    let mut lane = feature_input_lane("lane", Some("0"));
    lane.sketch_entities = vec![
        {
            let marker_id: String = "line-marker".into();
            let marker_parent: String = lane.id.clone();
            let mut constructed_marker = crate::records::SketchInputEntity::new(
                marker_id,
                marker_parent,
                0,
                10,
                crate::records::SketchInputKind::LineOrCircle,
            );
            constructed_marker.feature_ref = Some("sketch-native".into());
            constructed_marker = constructed_marker.with_test_identity(Some(1), Some(1));
            constructed_marker.state_value = None;
            constructed_marker.coordinates_m = None;
            constructed_marker.links = None;
            constructed_marker
        },
        {
            let marker_id: String = "relation-marker".into();
            let marker_parent: String = lane.id.clone();
            let mut constructed_marker = crate::records::SketchInputEntity::new(
                marker_id,
                marker_parent,
                1,
                20,
                crate::records::SketchInputKind::Relation(
                    crate::records::SketchRelationKind::Horizontal,
                ),
            );
            constructed_marker.feature_ref = Some("sketch-native".into());
            constructed_marker = constructed_marker.with_test_identity(Some(2), Some(2));
            constructed_marker.state_value = None;
            constructed_marker.coordinates_m = None;
            constructed_marker.links = crate::records::SketchInputLinks::new(
                0,
                vec![crate::records::SketchInputLink {
                    local_id: 1,
                    entity_ref: "line-marker".into(),
                }],
            );
            constructed_marker
        },
    ];

    let mut annotations = cadmpeg_ir::Annotations::default();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    sketch_states(
        &ctx,
        &mut ir,
        &mut read,
        &[history],
        &[lane],
        &mut annotations,
    );

    assert_eq!(read.sketches.len(), 1);
    let nodes = &read.configuration_nodes[&read.configurations[0].id];
    assert!(matches!(&nodes[0].role, Role::Sketch(Some(sketch)) if sketch == &sketch_id));
    assert!(
        matches!(&nodes[1].role, Role::SpatialSketch(Some(sketch)) if sketch == &spatial_sketch_id)
    );
    assert!(read.sketch_constraints.iter().any(|constraint| {
        constraint.native_ref.as_deref() == Some("relation-marker")
            && matches!(
                constraint.definition.kind(),
                SketchConstraintDefinitionInput::Horizontal { ref entity }
                    if entity.as_str() == "synthetic:test:id#configuration-line"
            )
    }));
}

#[test]
fn dissected_sketch_alias_inherits_an_omitted_class_without_solved_geometry() {
    use crate::design_read::nodes::{Node, Role};
    use cadmpeg_ir::design::ids::FeatureId;

    let mut owner = feature("owner-native", Some("63"), 0);
    owner.xml_tag = "Sketch".into();
    owner.name = "Sketch1".into();
    owner.kind = "Sketch".into();
    owner.input_class = Some("moProfileFeature_c".into());
    owner
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("D1"), "10".into());
    owner.content.push(FeatureContent::Dimension("D1".into()));
    let mut alias = feature("alias-native", Some("85"), 1);
    alias.xml_tag = "Sketch".into();
    alias.name = "Sketch1<3>".into();
    alias.kind = alias.name.clone();
    alias.properties.insert(
        cadmpeg_core::nonblank_literal!("Description"),
        alias.name.clone(),
    );
    alias.parameters = owner.parameters.clone();
    alias.content = owner.content.clone();
    let history = FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![owner, alias],
    };
    let node = |id: &str, name: &str, native_ref: &str| Node {
        id: FeatureId::mint(id).unwrap(),
        name: Some(name.into()),
        suppressed: false,
        native_ref: native_ref.into(),
        role: Role::Sketch(None),
        references: Vec::new(),
        repeats: None,
    };
    let mut nodes = vec![
        node("synthetic:test:id#owner", "Sketch1", "owner-native"),
        node("synthetic:test:id#alias", "Sketch1<3>", "alias-native"),
    ];
    bind_unique_sketch_feature(&mut nodes, &[], std::slice::from_ref(&history), |_| None);
    assert!(matches!(nodes[0].role, Role::Sketch(None)));
    assert_eq!(nodes[1].references, [nodes[0].id.clone()]);
    crate::resolved_features::component_paths::project_dissected_sketches(&mut nodes, &[history]);
    assert_eq!(nodes[1].role, Role::Dissected(nodes[0].id.clone()));
}

#[test]
fn configuration_sketch_states_reuse_shared_geometry_across_lanes() {
    use crate::design_read::nodes::Role;
    use crate::design_read::spatial_sketches::SpatialSketch;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::ids::SpatialSketchId;

    let feature_id = mint::<FeatureId>("sldprt:model:feature#spatial");
    let sketch_id = mint::<SpatialSketchId>("sldprt:model:spatial-sketch#spatial");
    let planar_state_id = mint::<FeatureId>("sldprt:model:feature#planar-state");
    let planar_sketch_id = mint::<SpatialSketchId>("sldprt:model:spatial-sketch#planar-state");
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut read = crate::design_read::DesignRead::default();
    read.spatial_sketches.push(SpatialSketch {
        id: sketch_id.clone(),
        name: Some("spatial".into()),
        configuration: None,
        native_ref: Some("first-lane".into()),
    });
    read.spatial_sketches.push(SpatialSketch {
        id: planar_sketch_id.clone(),
        name: Some("planar-state".into()),
        configuration: None,
        native_ref: Some("first-lane".into()),
    });
    read.nodes = vec![
        node(
            feature_id.clone(),
            "spatial-native",
            Role::SpatialSketch(Some(sketch_id.clone())),
        ),
        node(
            planar_state_id.clone(),
            "planar-state-native",
            Role::SpatialSketch(Some(planar_sketch_id.clone())),
        ),
    ];
    for ordinal in 0..2 {
        let config = configuration(&format!("{ordinal}"), ordinal, Some(ordinal));
        read.configuration_nodes.insert(
            config.id.clone(),
            vec![
                node(
                    feature_id.clone(),
                    "spatial-native",
                    Role::SpatialSketch(None),
                ),
                node(
                    planar_state_id.clone(),
                    "planar-state-native",
                    Role::Sketch(None),
                ),
            ],
        );
        read.configurations.push(config);
    }
    let lanes = [
        feature_input_lane("first-lane", Some("0")),
        feature_input_lane("second-lane", Some("1")),
    ];

    let mut annotations = cadmpeg_ir::Annotations::default();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    sketch_states(&ctx, &mut ir, &mut read, &[], &lanes, &mut annotations);
    for configuration in &read.configurations {
        let nodes = &read.configuration_nodes[&configuration.id];
        assert!(
            matches!(&nodes[0].role, Role::SpatialSketch(Some(projected)) if projected == &sketch_id)
        );
        assert!(
            matches!(&nodes[1].role, Role::SpatialSketch(Some(projected)) if projected == &planar_sketch_id)
        );
    }
}

#[test]
fn configuration_sketch_state_reuses_scoped_spatial_sketch() {
    use crate::design_read::nodes::Role;
    use crate::design_read::spatial_sketches::SpatialSketch;
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::design::ids::SpatialSketchId;

    let feature_id = mint::<FeatureId>("sldprt:model:feature#scoped-spatial");
    let sketch_id = mint::<SpatialSketchId>("sldprt:model:spatial-sketch#scoped-spatial");
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut read = crate::design_read::DesignRead::default();
    read.spatial_sketches.push(SpatialSketch {
        id: sketch_id.clone(),
        name: Some("scoped-spatial".into()),
        configuration: Some("1".into()),
        native_ref: Some("supplemental-lane".into()),
    });
    let mut config = configuration("configuration", 0, Some(1));
    config
        .properties
        .insert(cadmpeg_core::nonblank_literal!("id"), "1".into());
    read.nodes.push(node(
        feature_id.clone(),
        "scoped-spatial-native",
        Role::SpatialSketch(Some(sketch_id.clone())),
    ));
    read.configuration_nodes.insert(
        config.id.clone(),
        vec![node(
            feature_id.clone(),
            "scoped-spatial-native",
            Role::SpatialSketch(None),
        )],
    );
    read.configurations.push(config);
    let lanes = [feature_input_lane("resolved-lane", Some("1"))];
    let mut annotations = cadmpeg_ir::Annotations::default();
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    sketch_states(&ctx, &mut ir, &mut read, &[], &lanes, &mut annotations);
    let nodes = &read.configuration_nodes[&read.configurations[0].id];
    assert!(
        matches!(&nodes[0].role, Role::SpatialSketch(Some(projected)) if projected == &sketch_id)
    );
}

#[test]
fn a_length_is_kept_where_its_parameter_is_still_a_bare_number() {
    use crate::design_read::parameters::{Parameter, ParameterValue};
    use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};

    let bare = [
        (
            "metres",
            ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(0.0115).unwrap()),
            11.5,
        ),
        ("inches", ParameterValue::Integer(8), 203.2),
    ];
    let mut read = crate::design_read::DesignRead::default();
    let configuration = mint::<ConfigurationId>("test:model:configuration#default");
    let mut stated = BTreeMap::new();
    for (name, value, length) in bare {
        let id = mint::<ParameterId>(&format!("test:model:parameter#{name}"));
        read.parameters.push(Parameter {
            id: id.clone(),
            owner: Some(mint::<FeatureId>("test:model:feature#extrude")),
            ordinal: 0,
            name: name.into(),
            expression: name.into(),
            display: None,
            value: Some(value),
            dependencies: Vec::new(),
            properties: BTreeMap::new(),
            pmi: None,
            native_ref: None,
        });
        stated.insert(id, ParameterValue::Length(Length::new(length).unwrap()));
    }
    read.values.insert(configuration.clone(), stated.clone());

    let dropped = align_configuration_parameter_kinds(&mut read);

    assert_eq!(dropped.count(), 0);
    assert_eq!(read.values[&configuration], stated);
}

#[test]
fn configuration_numeric_override_inherits_parameter_dimension() {
    use crate::design_read::parameters::{Parameter, ParameterValue};
    use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};

    let mut read = crate::design_read::DesignRead::default();
    let parameter_id = mint::<ParameterId>("test:model:parameter#depth");
    let count_id = mint::<ParameterId>("test:model:parameter#count");
    read.parameters.push(Parameter {
        id: parameter_id.clone(),
        owner: Some(mint::<FeatureId>("test:model:feature#extrude")),
        ordinal: 0,
        name: "Depth".into(),
        expression: "7mm".into(),
        display: None,
        value: Some(ParameterValue::Length(Length::new(7.0).unwrap())),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    read.parameters.push(Parameter {
        id: count_id.clone(),
        owner: Some(mint::<FeatureId>("test:model:feature#pattern")),
        ordinal: 0,
        name: "Count".into(),
        expression: "7".into(),
        display: None,
        value: Some(ParameterValue::Integer(7)),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    let configuration = mint::<ConfigurationId>("test:model:configuration#default");
    read.values.insert(
        configuration.clone(),
        BTreeMap::from([
            (parameter_id.clone(), ParameterValue::Integer(7)),
            (
                count_id.clone(),
                ParameterValue::Length(Length::new(0.007).unwrap()),
            ),
        ]),
    );

    align_configuration_parameter_kinds(&mut read);

    assert_eq!(
        read.values[&configuration][&parameter_id],
        ParameterValue::Length(Length::new(7.0).unwrap())
    );
    assert_eq!(
        read.values[&configuration][&count_id],
        ParameterValue::Length(Length::new(0.007).unwrap())
    );

    read.values.get_mut(&configuration).unwrap().insert(
        count_id.clone(),
        ParameterValue::Length(Length::new(7.0).unwrap()),
    );
    align_configuration_parameter_kinds(&mut read);
    assert_eq!(
        read.values[&configuration][&count_id],
        ParameterValue::Integer(7)
    );

    read.values.get_mut(&configuration).unwrap().insert(
        count_id.clone(),
        ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(7.0).unwrap()),
    );
    align_configuration_parameter_kinds(&mut read);
    assert_eq!(
        read.values[&configuration][&count_id],
        ParameterValue::Integer(7)
    );

    read.values.get_mut(&configuration).unwrap().insert(
        count_id.clone(),
        ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(7.5).unwrap()),
    );
    let dropped = align_configuration_parameter_kinds(&mut read);
    assert_eq!(dropped.count(), 1);
    assert!(!read.values[&configuration].contains_key(&count_id));
    for (real, expected) in [
        (
            -cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap(),
            None,
        ),
        (
            cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap(),
            Some(i64::MIN),
        ),
        (
            f64::from_bits((-cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap()).to_bits() - 1),
            Some(i64::MAX - 1023),
        ),
    ] {
        read.values.get_mut(&configuration).unwrap().insert(
            count_id.clone(),
            ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(real).unwrap()),
        );
        align_configuration_parameter_kinds(&mut read);
        assert_eq!(
            read.values[&configuration].get(&count_id),
            expected.map(ParameterValue::Integer).as_ref()
        );
    }
}

#[test]
fn integer_parameter_refuses_real_override_outside_i64_or_fractional() {
    use crate::design_read::parameters::{Parameter, ParameterValue};
    use cadmpeg_ir::design::ids::ParameterId;
    use cadmpeg_ir::scalar::FiniteReal;

    let mut read = crate::design_read::DesignRead::default();
    let count_id = mint::<ParameterId>("test:model:parameter#count");
    read.parameters.push(Parameter {
        id: count_id.clone(),
        owner: None,
        ordinal: 0,
        name: "Count".into(),
        expression: "7".into(),
        display: None,
        value: Some(ParameterValue::Integer(7)),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    let configuration = configuration("default", 0, Some(0)).id;
    read.values.insert(configuration.clone(), BTreeMap::new());
    let below_minimum =
        f64::from_bits((cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap()).to_bits() + 1);
    assert!(below_minimum < cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap());
    for (real, expected) in [
        (below_minimum, None),
        (
            cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap(),
            Some(i64::MIN),
        ),
        (
            -cadmpeg_core::convert::f64_from_i64(i64::MIN).unwrap(),
            None,
        ),
        (-2.5, None),
        (2.5, None),
        (-2.0, Some(-2)),
    ] {
        read.values.get_mut(&configuration).unwrap().insert(
            count_id.clone(),
            ParameterValue::Real(FiniteReal::new(real).unwrap()),
        );
        align_configuration_parameter_kinds(&mut read);
        assert_eq!(
            read.values[&configuration].get(&count_id),
            expected.map(ParameterValue::Integer).as_ref(),
            "real override {real:e}"
        );
    }
}

#[test]
fn an_offset_plane_inherits_a_reference_through_other_offset_planes() {
    use super::SharedPlanes;
    use crate::classification::PrincipalPlane;
    use crate::design_read::nodes::{Node, Plane, PlaneReference, Role};
    use cadmpeg_ir::design::ids::FeatureId;
    use cadmpeg_ir::scalar::Length;

    let feature = |key: &str| FeatureId::mint(format!("synthetic:test:id#{key}")).unwrap();
    let node = |key: &str, plane| Node {
        id: feature(key),
        name: None,
        suppressed: false,
        native_ref: key.to_owned(),
        role: Role::Plane(plane),
        references: Vec::new(),
        repeats: None,
    };
    let offset = |key: &str, reference: Option<PlaneReference>| {
        let distance = Length::new(5.0).unwrap();
        let plane = Plane::Offset {
            reference,
            distance,
            stored: None,
        };
        node(key, plane)
    };
    let of = |key: &str| Some(PlaneReference::Feature(feature(key)));
    let base = [
        node("top", Plane::Principal(PrincipalPlane::Top)),
        offset("first", of("top")),
        offset("second", of("first")),
        offset("third", of("second")),
        offset("round", of("back")),
        offset("back", of("round")),
    ];
    let mut own = ["third", "second", "round", "back"].map(|key| offset(key, None));
    SharedPlanes::new(&base).inherit(&mut own);
    let references = own.map(|node| match node.role {
        Role::Plane(Plane::Offset { reference, .. }) => reference,
        role => panic!("an offset plane: {role:?}"),
    });
    assert_eq!(references, [of("second"), of("first"), None, None]);
}

/// A configuration writes an angle as a bare number of degrees.
#[test]
fn a_bare_configuration_angle_is_in_degrees() {
    use crate::design_read::parameters::{Parameter, ParameterValue};
    use cadmpeg_ir::design::ids::{ConfigurationId, FeatureId, ParameterId};

    let mut read = crate::design_read::DesignRead::default();
    let id = mint::<ParameterId>("test:model:parameter#angle");
    read.parameters.push(Parameter {
        id: id.clone(),
        owner: Some(mint::<FeatureId>("test:model:feature#chamfer")),
        ordinal: 0,
        name: "Angle".into(),
        expression: "45deg".into(),
        display: None,
        value: Some(ParameterValue::Angle(
            cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_4).unwrap(),
        )),
        dependencies: Vec::new(),
        properties: BTreeMap::new(),
        pmi: None,
        native_ref: None,
    });
    let configuration = mint::<ConfigurationId>("test:model:configuration#default");
    read.values.insert(
        configuration.clone(),
        BTreeMap::from([(id.clone(), ParameterValue::Integer(90))]),
    );

    align_configuration_parameter_kinds(&mut read);

    let ParameterValue::Angle(angle) = read.values[&configuration][&id] else {
        panic!("an angle");
    };
    assert!((angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1.0e-12);
}
