// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::dressup::{ChamferSize, FilletSet, FilletSize};
use cadmpeg_ir::design::selection::Picks;
use cadmpeg_ir::features::edge_treatments::{ChamferGroup, ChamferSpec, FilletGroup, RadiusSpec};
use cadmpeg_ir::features::selections::{EdgeSelection, NonEmptyMembers};
use cadmpeg_ir::features::{FeatureDefinition, FeatureOperation as OldOperation};
use cadmpeg_ir::scalar::PositiveLength;

use super::{part_with_history, timeline_feature, typed_timeline};

#[test]
fn a_fillet_states_its_radius_and_native_edges() {
    let mut ir = part_with_history(
        br#"<Keywords Name="Part"><Fillet Name="Fillet1" id="9"><Dimension Name="Radius">2mm</Dimension></Fillet></Keywords>"#,
        &[("moFillet_c", "Fillet1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let feature = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Fillet1"))
        .unwrap();
    feature.evaluation.edit(|definition, _| {
        *definition = FeatureDefinition::Operation(OldOperation::Fillet {
            groups: NonEmptyMembers::one(FilletGroup {
                edges: EdgeSelection::Native("edge selection".into()),
                radius: RadiusSpec::Constant {
                    radius: PositiveLength::new(2.0).unwrap(),
                },
                tangency_weight: None,
            }),
        });
    });
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Fillet1");
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("expected fillet")
    };
    let [FilletSet::Edges { edges, section, .. }] = fillet.sets.as_slice() else {
        panic!("expected edge set")
    };
    assert!(matches!(edges.picks, Picks::Unread));
    assert!(edges.native.is_some());
    let parameter = entries.owned(&feature.id, "Radius").unwrap();
    assert_eq!(
        section.size,
        Some(FilletSize::Radius(Dimension::Parameter(parameter.clone())))
    );
    assert_eq!(
        typed.bound.get(parameter),
        Some(&cadmpeg_ir::design::units::Quantity::LENGTH)
    );
}

#[test]
fn a_variable_fillet_binds_each_explicit_station() {
    let mut ir = part_with_history(
        br#"<Keywords Name="Part"><Fillet Name="Fillet1" id="9"><Dimension Name="Radius0">2mm</Dimension><Dimension Name="Position0">0</Dimension><Dimension Name="Radius1">4mm</Dimension><Dimension Name="Position1">1</Dimension></Fillet></Keywords>"#,
        &[("moFillet_c", "Fillet1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let feature = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Fillet1"))
        .unwrap();
    feature.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(OldOperation::Fillet { groups }) = definition else {
            panic!("expected fillet")
        };
        groups[0].edges = EdgeSelection::Native("edges".into());
    });
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Fillet1");
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("expected typed fillet")
    };
    let [FilletSet::Edges { section, .. }] = fillet.sets.as_slice() else {
        panic!("expected edge set")
    };
    let Some(FilletSize::Variable(stations)) = &section.size else {
        panic!("expected stations")
    };
    assert_eq!(stations.points.len(), 2);
    for (index, point) in stations.points.iter().enumerate() {
        let radius = entries
            .owned(&feature.id, &format!("Radius{index}"))
            .unwrap();
        let position = entries
            .owned(&feature.id, &format!("Position{index}"))
            .unwrap();
        assert_eq!(point.value, Dimension::Parameter(radius.clone()));
        assert!(
            matches!(&point.at, cadmpeg_ir::design::ops::dressup::StationAt::Parameter { fraction: Dimension::Parameter(id), .. } if id == position)
        );
        assert_eq!(
            typed.bound.get(radius),
            Some(&cadmpeg_ir::design::units::Quantity::LENGTH)
        );
        assert_eq!(
            typed.bound.get(position),
            Some(&cadmpeg_ir::design::units::Quantity::REAL)
        );
    }
}

#[test]
fn a_variable_fillet_binds_unique_control_radii() {
    use cadmpeg_ir::features::edge_treatments::{VariableRadii, VariableRadius};
    use cadmpeg_ir::scalar::Length;
    let mut ir = part_with_history(
        br#"<Keywords Name="Part"><Fillet Name="Fillet1" Type="VarFillet" id="9"><Dimension Name="D0">2mm</Dimension><Dimension Name="D1">4mm</Dimension></Fillet></Keywords>"#,
        &[("VarFillet_c", "Fillet1", 9)],
    );
    let mut native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let source = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Fillet1"))
        .unwrap();
    source.evaluation.edit(|definition, _| {
        *definition = FeatureDefinition::Operation(OldOperation::Fillet {
            groups: NonEmptyMembers::one(FilletGroup {
                edges: EdgeSelection::Native("edges".into()),
                radius: RadiusSpec::Variable {
                    points: VariableRadii::new(vec![
                        VariableRadius {
                            parameter: 0.0,
                            radius: Length::new(2.0).unwrap(),
                        },
                        VariableRadius {
                            parameter: 1.0,
                            radius: Length::new(4.0).unwrap(),
                        },
                    ])
                    .unwrap(),
                },
                tangency_weight: None,
            }),
        });
    });
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Fillet1");
    let FeatureOperation::Fillet(fillet) = &feature.definition.operation else {
        panic!("expected typed fillet")
    };
    let [FilletSet::Edges { section, .. }] = fillet.sets.as_slice() else {
        panic!("expected edges")
    };
    let Some(FilletSize::Variable(stations)) = &section.size else {
        panic!("expected stations")
    };
    for (point, name) in stations.points.iter().zip(["D0", "D1"]) {
        let id = entries.owned(&feature.id, name).unwrap();
        assert_eq!(point.value, Dimension::Parameter(id.clone()));
        assert_eq!(
            typed.bound.get(id),
            Some(&cadmpeg_ir::design::units::Quantity::LENGTH)
        );
    }
    let record = native
        .feature_histories
        .iter_mut()
        .flat_map(|history| &mut history.features)
        .find(|feature| feature.name == "Fillet1")
        .unwrap();
    *record.parameters.get_mut("D1").unwrap() = "2mm".to_owned();
    let source = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Fillet1"))
        .unwrap();
    source.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(OldOperation::Fillet { groups }) = definition else {
            panic!("expected fillet")
        };
        groups[0].radius = RadiusSpec::Variable {
            points: VariableRadii::new(vec![
                VariableRadius {
                    parameter: 0.0,
                    radius: Length::new(2.0).unwrap(),
                },
                VariableRadius {
                    parameter: 1.0,
                    radius: Length::new(2.0).unwrap(),
                },
            ])
            .unwrap(),
        };
    });
    let (timeline, _, _) = typed_timeline(&ir, &native);
    assert!(matches!(
        timeline_feature(&timeline, "Fillet1").definition.operation,
        FeatureOperation::Unresolved {
            family: cadmpeg_ir::design::feature::OperationFamily::Fillet
        }
    ));
}

#[test]
fn a_chamfer_states_its_distance_and_edges() {
    let mut ir = part_with_history(
        br#"<Keywords Name="Part"><Chamfer Name="Chamfer1" id="9"><Dimension Name="Distance">2mm</Dimension></Chamfer></Keywords>"#,
        &[("moChamfer_c", "Chamfer1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let feature = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Chamfer1"))
        .unwrap();
    feature.evaluation.edit(|definition, _| {
        *definition = FeatureDefinition::Operation(OldOperation::Chamfer {
            groups: NonEmptyMembers::one(ChamferGroup {
                edges: EdgeSelection::Native("edge selection".into()),
                spec: ChamferSpec::Distance {
                    distance: PositiveLength::new(2.0).unwrap(),
                },
            }),
            flip_direction: false,
        });
    });
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Chamfer1");
    let FeatureOperation::Chamfer(chamfer) = &feature.definition.operation else {
        panic!("expected chamfer")
    };
    let [set] = chamfer.sets.as_slice() else {
        panic!("expected one set")
    };
    assert!(matches!(set.edges.picks, Picks::Unread));
    assert!(set.edges.native.is_some());
    let parameter = entries.owned(&feature.id, "Distance").unwrap();
    assert_eq!(
        set.size,
        Some(ChamferSize::Distance(Dimension::Parameter(
            parameter.clone()
        )))
    );
    assert_eq!(set.flip, None);
    assert_eq!(
        typed.bound.get(parameter),
        Some(&cadmpeg_ir::design::units::Quantity::LENGTH)
    );
}

#[test]
fn a_chamfer_with_two_distances_retains_dimensions_when_its_reference_is_unread() {
    use cadmpeg_ir::design::options::NativeOption;
    let mut ir = part_with_history(
        br#"<Keywords Name="Part"><Chamfer Name="Chamfer1" id="9"><Dimension Name="Distance1">2mm</Dimension><Dimension Name="Distance2">3mm</Dimension></Chamfer></Keywords>"#,
        &[("moChamfer_c", "Chamfer1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let source = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Chamfer1"))
        .unwrap();
    source.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(OldOperation::Chamfer { groups, .. }) = definition else {
            panic!("expected chamfer")
        };
        groups[0].edges = EdgeSelection::Native("edges".into());
    });
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Chamfer1");
    let FeatureOperation::Chamfer(chamfer) = &feature.definition.operation else {
        panic!("expected typed chamfer")
    };
    assert_eq!(chamfer.sets[0].size, None);
    assert_eq!(chamfer.sets[0].flip, None);
    for (name, key) in [
        ("Distance1", cadmpeg_ir::codec_name!("sldprt:chamfer_first")),
        (
            "Distance2",
            cadmpeg_ir::codec_name!("sldprt:chamfer_second"),
        ),
    ] {
        let id = entries.owned(&feature.id, name).unwrap();
        assert_eq!(
            chamfer.native_options.get(&key),
            Some(&NativeOption::Length(Dimension::Parameter(id.clone())))
        );
    }
    let loss = typed.chamfer_reference_unread.unwrap();
    assert!(loss.message.contains("flip"));
    assert_eq!(
        loss.code,
        crate::loss::SldprtLossCode::DesignChamferReferenceUnread.kind()
    );
}

#[test]
fn a_distance_angle_chamfer_retains_both_bindings() {
    use cadmpeg_ir::design::options::NativeOption;
    let mut ir = part_with_history(
        br#"<Keywords Name="Part"><Chamfer Name="Chamfer1" id="9"><Dimension Name="Distance">2mm</Dimension><Dimension Name="Angle">45deg</Dimension></Chamfer></Keywords>"#,
        &[("moChamfer_c", "Chamfer1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let source = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Chamfer1"))
        .unwrap();
    source.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(OldOperation::Chamfer { groups, .. }) = definition else {
            panic!("expected chamfer")
        };
        groups[0].edges = EdgeSelection::Native("edges".into());
    });
    let (timeline, entries, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Chamfer1");
    let FeatureOperation::Chamfer(chamfer) = &feature.definition.operation else {
        panic!("expected typed chamfer")
    };
    assert_eq!(chamfer.sets[0].flip, None);
    let distance = entries.owned(&feature.id, "Distance").unwrap();
    let angle = entries.owned(&feature.id, "Angle").unwrap();
    assert_eq!(
        chamfer
            .native_options
            .get(&cadmpeg_ir::codec_name!("sldprt:chamfer_distance")),
        Some(&NativeOption::Length(Dimension::Parameter(
            distance.clone()
        )))
    );
    assert_eq!(
        chamfer
            .native_options
            .get(&cadmpeg_ir::codec_name!("sldprt:chamfer_angle")),
        Some(&NativeOption::Angle(Dimension::Parameter(angle.clone())))
    );
    assert_eq!(
        typed.chamfer_reference_unread.unwrap().code,
        crate::loss::SldprtLossCode::DesignChamferReferenceUnread.kind()
    );
}

#[test]
fn a_distance_angle_chamfer_keeps_stored_values_its_display_text_rounds() {
    use cadmpeg_ir::design::options::NativeOption;
    use cadmpeg_ir::scalar::{Angle, InteriorAngle, Length};
    // The display text states the distance in another unit to two places and
    // the angle to whole degrees; the stored operands are 0.79375 mm and an
    // angle a rounding step away from 45 degrees.
    let mut ir = part_with_history(
        br#"<Keywords Name="Part"><Chamfer Name="Chamfer1" id="9"><Dimension Name="D1">0.03</Dimension><Dimension Name="D2">45deg</Dimension></Chamfer></Keywords>"#,
        &[("moChamfer_c", "Chamfer1", 9)],
    );
    let native = crate::test_support::native::load_under(
        ir.native.namespace("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let stored_distance = PositiveLength::new(0.79375).unwrap();
    let stored_angle =
        InteriorAngle::try_from(Angle::new(std::f64::consts::FRAC_PI_4 - 1.0e-14).unwrap())
            .unwrap();
    let source = ir
        .model
        .features
        .iter_mut()
        .find(|feature| feature.name.as_deref() == Some("Chamfer1"))
        .unwrap();
    source.evaluation.edit(|definition, _| {
        let FeatureDefinition::Operation(OldOperation::Chamfer { groups, .. }) = definition else {
            panic!("expected chamfer")
        };
        groups[0].edges = EdgeSelection::Native("edges".into());
        groups[0].spec = ChamferSpec::DistanceAngle {
            distance: stored_distance,
            angle: stored_angle,
        };
    });
    let (timeline, _, typed) = typed_timeline(&ir, &native);
    let feature = timeline_feature(&timeline, "Chamfer1");
    let FeatureOperation::Chamfer(chamfer) = &feature.definition.operation else {
        panic!("expected typed chamfer")
    };
    assert_eq!(
        chamfer
            .native_options
            .get(&cadmpeg_ir::codec_name!("sldprt:chamfer_distance")),
        Some(&NativeOption::Length(Dimension::Literal(Length::from(
            stored_distance
        ))))
    );
    assert_eq!(
        chamfer
            .native_options
            .get(&cadmpeg_ir::codec_name!("sldprt:chamfer_angle")),
        Some(&NativeOption::Angle(Dimension::Literal(
            Angle::new(stored_angle.get()).unwrap()
        )))
    );
    assert_eq!(
        typed.chamfer_reference_unread.unwrap().code,
        crate::loss::SldprtLossCode::DesignChamferReferenceUnread.kind()
    );
}
