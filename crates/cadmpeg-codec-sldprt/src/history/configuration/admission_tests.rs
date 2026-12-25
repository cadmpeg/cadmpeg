// SPDX-License-Identifier: Apache-2.0

use crate::history::tests::feature_input_lane;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::sampled::PolygonalSurface;
use cadmpeg_ir::geometry::{PlacedSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::SourceObjectAssociation;
use cadmpeg_test_support::ids::mint;

fn read_configuration(
    name: &str,
    ordinal: u32,
) -> crate::design_read::configurations::Configuration {
    crate::design_read::configurations::Configuration {
        id: cadmpeg_ir::design::ids::ConfigurationId::mint(format!(
            "test:model:configuration#{name}"
        ))
        .unwrap(),
        ordinal,
        active: false,
        source_index: Some(ordinal),
        name: Some(name.to_owned()),
        material: None,
        properties: std::collections::BTreeMap::default(),
        bodies: None,
        native_ref: None,
    }
}

fn carrier_model() -> cadmpeg_ir::CadIr {
    let mut ir = cadmpeg_ir::CadIr::empty();
    let polygonal = PolygonalSurface::new(
        vec![
            Point3::new(0.0, 0.0, 0.0),
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        vec![[0, 1, 2]],
        0.01,
    )
    .unwrap();
    let mut placed = SolvedSurfaceGeometry::Polygonal(polygonal);
    for _ in 0..2 {
        placed = SolvedSurfaceGeometry::Transformed(
            PlacedSurface::try_new(
                Box::new(placed),
                cadmpeg_ir::transform::Transform::identity(),
            )
            .unwrap(),
        );
    }
    ir.geometry.surfaces.push(Surface {
        id: mint::<cadmpeg_ir::ids::SurfaceId>("synthetic:test:id#polygonal"),
        geometry: SurfaceGeometry::Solved(placed),
        source_object: Some(SourceObjectAssociation {
            geometry_role: None,
            format: cadmpeg_ir::codec_id!("sldprt"),
            object_id: cadmpeg_core::text::NonBlankString::new("carrier").unwrap(),
            instance_path: vec!["Outer".into(), "Inner".into()],
        }),
    });
    for rational in [false, true] {
        let axis = || NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 1.0, 1.0], false);
        let poles = vec![
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 1.0, 0.0)],
            vec![Point3::new(1.0, 0.0, 0.0), Point3::new(1.0, 1.0, 0.0)],
        ];
        let weights = rational.then(|| vec![vec![1.0, 2.0], vec![3.0, 4.0]]);
        let geometry = NurbsSurface::from_lanes(
            axis(),
            axis(),
            NurbsSurfaceLanes::new(poles, weights),
            false,
        )
        .unwrap();
        ir.geometry.surfaces.push(Surface {
            id: cadmpeg_ir::ids::SurfaceId::mint(format!("synthetic:test:id#nurbs-{rational}"))
                .unwrap(),
            geometry: SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(geometry)),
            source_object: None,
        });
    }
    ir.geometry.surfaces.push(Surface {
        id: mint::<cadmpeg_ir::ids::SurfaceId>("synthetic:test:id#procedural"),
        geometry: SurfaceGeometry::Procedural {
            construction: mint::<cadmpeg_ir::ids::ProceduralSurfaceId>(
                "synthetic:test:id#construction",
            ),
            cache: Some(SolvedSurfaceGeometry::Unknown {
                record: Some(mint::<cadmpeg_ir::ids::UnknownId>(
                    "synthetic:test:id#record",
                )),
            }),
        },
        source_object: None,
    });
    ir
}

fn run(policy: &DecodePolicy) -> Result<(), CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
    let mut ir = carrier_model();
    let expected = ir.clone();
    let mut read = crate::design_read::DesignRead {
        configurations: vec![read_configuration("carriers", 0)],
        ..Default::default()
    };
    let lanes = [feature_input_lane("lane", Some("0"))];
    let (losses, relation_points) = super::project_configuration_sketch_states_with_cache(
        &ctx,
        &mut ir,
        super::ConfigurationSketchSources {
            read: &mut read,
            histories: &[],
            exact: &crate::resolved_features::profiles::ExactProfiles::default(),
        },
        crate::resolved_features::lane_cache::CachedLanes {
            lanes: &lanes,
            context: crate::resolved_features::lane_cache::CachedLaneContext::default(),
        },
        &mut cadmpeg_ir::Annotations::default(),
        &mut crate::resolved_features::compact_reference_planes::PlaneBindings::default(),
    )?;
    assert!(losses.is_empty());
    assert_eq!(relation_points.into_notes().count(), 0);
    assert_eq!(ir, expected);
    Ok(())
}

#[test]
fn configuration_sketch_projection_carrier_runs_under_service_policy() {
    run(&DecodePolicy::service()).unwrap();
}

fn run_design(policy: &DecodePolicy) -> Result<(), CodecError> {
    use crate::design_read::parameters::ParameterValue;
    use cadmpeg_ir::design::ids::ParameterId;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
    let mut feature = crate::history::tests::feature("feature", None, 0);
    feature
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("Length"), "12mm".into());
    let histories = [crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: std::collections::BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature],
    }];
    let configurations = [read_configuration("design", 0)];
    let parameters = super::project_parameters(&ctx, &histories)?;
    let projection = super::project_configuration_design_states(
        &ctx,
        &parameters,
        crate::history::configuration::ConfigurationSources {
            configurations: &configurations,
            histories: &histories,
            lanes: &[feature_input_lane("lane", Some("0"))],
            pmi_dimensions: &[],
            part: crate::history::configuration::PartStatement::default(),
            nodes: &[],
            walked_starts: &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
        },
    )?;
    let configuration = &configurations[0];
    assert_eq!(
        projection.values[&configuration.id],
        std::collections::BTreeMap::from([(
            mint::<ParameterId>("sldprt:model:parameter#feature:0"),
            ParameterValue::Length(cadmpeg_ir::scalar::Length::new(12.0).unwrap()),
        )])
    );
    Ok(())
}

fn run_parameter_overlay(policy: &DecodePolicy) -> Result<(), CodecError> {
    use crate::design_read::parameters::{Parameter, ParameterValue, Pmi, PmiDimensionSubtype};
    use cadmpeg_ir::design::ids::ParameterId;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, policy)?;
    let mut ir = cadmpeg_ir::CadIr::empty();
    let mut read = crate::design_read::DesignRead::default();
    for index in 0..7 {
        read.parameters.push(Parameter {
            id: ParameterId::mint(format!("synthetic:test:id#parameter-{index}")).unwrap(),
            owner: None,
            ordinal: index,
            name: format!("Parameter {index}"),
            expression: format!("original expression {index}"),
            display: None,
            value: (index != 1).then(|| ParameterValue::String(format!("original value {index}"))),
            dependencies: if index == 0 {
                Vec::new()
            } else {
                vec![mint::<ParameterId>("synthetic:test:id#parameter-0")]
            },
            properties: std::collections::BTreeMap::from([(
                cadmpeg_core::nonblank_literal!("property"),
                "retained property text".into(),
            )]),
            pmi: Some(Pmi {
                subtype: PmiDimensionSubtype::Linear,
                precision: 3,
                display_text: Some("retained PMI text".into()),
                basic: false,
                inspection: true,
                reference_only: false,
                native_ref: "retained PMI reference".into(),
            }),
            native_ref: Some(format!("retained parameter reference {index}")),
        });
    }
    for (index, values) in [
        (
            0,
            [
                ParameterValue::Length(cadmpeg_ir::scalar::Length::new(2.0).unwrap()),
                ParameterValue::Angle(cadmpeg_ir::scalar::Angle::new(1.0).unwrap()),
                ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(1.5).unwrap()),
                ParameterValue::Integer(7),
                ParameterValue::Boolean(true),
                ParameterValue::String("first lane text".into()),
            ],
        ),
        (
            1,
            [
                ParameterValue::Length(cadmpeg_ir::scalar::Length::new(3.0).unwrap()),
                ParameterValue::Angle(cadmpeg_ir::scalar::Angle::new(2.0).unwrap()),
                ParameterValue::Real(cadmpeg_ir::scalar::FiniteReal::new(2.5).unwrap()),
                ParameterValue::Integer(9),
                ParameterValue::Boolean(false),
                ParameterValue::String("second lane text".into()),
            ],
        ),
    ] {
        let configuration = read_configuration(&format!("overlay-{index}"), index);
        read.values.insert(
            configuration.id.clone(),
            read.parameters
                .iter()
                .zip(values)
                .map(|(parameter, value)| (parameter.id.clone(), value))
                .collect(),
        );
        read.configurations.push(configuration);
    }
    let expected = ir.clone();
    let lanes = [
        feature_input_lane("first", Some("0")),
        feature_input_lane("second", Some("1")),
    ];
    let before = read.parameters.clone();
    let result = super::project_configuration_sketch_states_with_cache(
        &ctx,
        &mut ir,
        super::ConfigurationSketchSources {
            read: &mut read,
            histories: &[],
            exact: &crate::resolved_features::profiles::ExactProfiles::default(),
        },
        crate::resolved_features::lane_cache::CachedLanes {
            lanes: &lanes,
            context: crate::resolved_features::lane_cache::CachedLaneContext::default(),
        },
        &mut cadmpeg_ir::Annotations::default(),
        &mut crate::resolved_features::compact_reference_planes::PlaneBindings::default(),
    );
    let (losses, relation_points) = result?;
    assert!(losses.is_empty());
    assert_eq!(relation_points.into_notes().count(), 0);
    assert_eq!(ir, expected);
    assert_eq!(read.parameters, before);
    Ok(())
}

#[test]
fn configuration_design_projection_runs_under_service_policy() {
    run_design(&DecodePolicy::service()).unwrap();
}

#[test]
fn configuration_sketch_projection_parameter_overlay_runs_under_service_policy() {
    run_parameter_overlay(&DecodePolicy::service()).unwrap();
}

#[test]
fn configuration_projection_cap_leaves_later_configurations_empty() -> Result<(), CodecError> {
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())?;
    let mut feature = crate::history::tests::feature("feature", None, 0);
    feature
        .parameters
        .insert(cadmpeg_core::nonblank_literal!("Length"), "12mm".into());
    let histories = [crate::records::FeatureHistory {
        id: "history".into(),
        part_name: None,
        properties: std::collections::BTreeMap::new(),
        content: Vec::new(),
        configurations: Vec::new(),
        features: vec![feature],
    }];
    let lanes = [
        feature_input_lane("lane", Some("0")),
        feature_input_lane("lane-1", Some("1")),
    ];
    let configurations = [
        read_configuration("first", 0),
        read_configuration("second", 1),
    ];
    let parameters = super::project_parameters(&ctx, &histories)?;
    let sources = super::ConfigurationSources {
        configurations: &configurations,
        histories: &histories,
        lanes: &lanes,
        pmi_dimensions: &[],
        part: crate::history::configuration::PartStatement::default(),
        nodes: &[],
        walked_starts: &crate::resolved_features::extrusion_start::WalkedStartTags::default(),
    };

    let uncapped = super::project_configuration_design_states_within(
        &ctx,
        &parameters,
        sources,
        super::CONFIGURATION_PROJECTION_WORK,
    )?;
    assert_eq!(uncapped.unprojected, 0);
    assert!(configurations
        .iter()
        .all(|configuration| uncapped.values[&configuration.id].len() == 1));

    let one_pass = super::configuration_history_units(&histories).unwrap();
    let projection =
        super::project_configuration_design_states_within(&ctx, &parameters, sources, one_pass)?;
    assert_eq!(projection.unprojected, 1);
    assert_eq!(
        projection.values[&configurations[0].id],
        uncapped.values[&configurations[0].id]
    );
    assert!(!projection.values.contains_key(&configurations[1].id));
    let loss = super::configuration_projection_capped_loss(
        projection.unprojected,
        super::CONFIGURATION_PROJECTION_WORK,
    );
    assert_eq!(
        loss.code,
        crate::loss::SldprtLossCode::ConfigProjectionWorkCapped.kind()
    );
    assert_eq!(
        loss.message,
        "1 configuration(s) were left without lane parameter values and datum readings \
         because the configuration pass exceeded the local work cap \
         CONFIGURATION_PROJECTION_WORK (67108864)."
    );
    Ok(())
}

#[test]
fn configuration_projection_work_scales_with_rows_above_the_floor() {
    use super::{
        projection_work_limit, CONFIGURATION_PROJECTION_WORK, CONFIGURATION_PROJECTION_WORK_PER_ROW,
    };
    let past_floor = CONFIGURATION_PROJECTION_WORK / CONFIGURATION_PROJECTION_WORK_PER_ROW * 4;
    assert_eq!(
        projection_work_limit(Some(10)),
        CONFIGURATION_PROJECTION_WORK
    );
    assert_eq!(
        projection_work_limit(Some(past_floor)),
        past_floor * CONFIGURATION_PROJECTION_WORK_PER_ROW
    );
    assert_eq!(
        projection_work_limit(Some(usize::MAX)),
        CONFIGURATION_PROJECTION_WORK
    );
    assert_eq!(projection_work_limit(None), CONFIGURATION_PROJECTION_WORK);
}
