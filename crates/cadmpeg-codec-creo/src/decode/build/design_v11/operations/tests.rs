// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::dressup::FilletSet;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::ExtrudeDirection;
use cadmpeg_ir::design::selection::{NativeOwner, PickTarget, Picks};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::{Angle, Length, NonZeroLength, PositiveLength, PositiveReal};
use cadmpeg_ir::scalar::{FinitePoint3, NonzeroVector3, UnitVector3};
use cadmpeg_test_support::ids::mint;

use super::*;
use crate::decode::operation::{
    Effect, Extrude, ExtrudeExtent, Helix, HelixAxis, Hole, HoleForm, HolePlacement, Operand,
    Profile, Round, Travel,
};

fn feature(key: u32) -> FeatureId {
    FeatureId::mint(format!("creo:model:feature#{key}")).expect("feature id")
}

fn sketch() -> SketchId {
    mint::<SketchId>("creo:model:sketch#40")
}

fn unit(value: [f64; 3]) -> UnitVector3 {
    UnitVector3::normalized(cadmpeg_ir::math::Vector3::new(value[0], value[1], value[2]))
        .expect("unit")
}

fn frame() -> FrameValue {
    FrameValue {
        origin: FinitePoint3::ZERO,
        x_axis: unit([1.0, 0.0, 0.0]),
        y_axis: unit([0.0, 1.0, 0.0]),
        z_axis: unit([0.0, 0.0, 1.0]),
    }
}

fn names() -> Names {
    let mut scan = crate::test_support::empty_container_scan();
    let surface = |id, feature_id| {
        crate::test_support::surface_row(id, crate::surface::SurfaceKind::Plane, feature_id, 0)
    };
    scan.surfaces.rows.extend([surface(7, 10), surface(8, 50)]);
    scan.curves
        .topology_rows
        .push(crate::curve::CurveTopologyRow {
            type_byte: 8,
            directions: [1, 0xf6],
            ..crate::test_support::curve_topology_row(9, 10, [7, 8])
        });
    let order = [feature(10), sketch_feature(), feature(50)];
    Names::new(&scan, order.iter())
}

fn sketch_feature() -> FeatureId {
    feature(40)
}

fn project(operation: Operation) -> Projected {
    let names = names();
    let frame = frame();
    let record = FeatureRecord {
        native_ref: Some("creo:depdb:curve_expression#active-7-1".to_owned()),
        ..FeatureRecord::new(feature(50), operation)
    };
    let sections = [crate::decode::section::test_support::section(
        &sketch(),
        Vec::new(),
        Vec::new(),
    )];
    let scan = crate::test_support::empty_container_scan();
    let owners = Owners::new(&scan, &[&record], &sections).expect("owners");
    let stated = Stated {
        frames: BTreeMap::from([(&sections[0].id, Some(&frame))]),
        owners: &owners,
        names: &names,
    };
    let projected = super::operation(&record, &stated).expect("operation");
    let wire = json::to_value(&projected.operation).expect("v11 wire");
    let read: FeatureOperation = json::from_value(wire).expect("v11 read");
    assert_eq!(projected.operation, read);
    projected
}

fn extrude(direction: [f64; 3], extent: ExtrudeExtent) -> Operation {
    Operation::Extrude(Extrude {
        measured_from_section: true,
        profile: Profile::Sketch(sketch()),
        travel: Travel::new(direction),
        extent: Some(extent),
        effect: Effect::Join,
        solid: Some(cadmpeg_ir::design::options::BodyForm::Solid),
    })
}

fn depth(value: f64) -> NonZeroLength {
    NonZeroLength::new(value).expect("depth")
}

#[test]
fn a_through_all_extrusion_keeps_its_limit_after_unit_conversion() {
    let operation = extrude([0.0, 0.0, 1.0], ExtrudeExtent::ThroughAll);
    let (operation, dropped) = Operation::read(operation, PositiveReal::new(25.4));
    assert!(dropped.is_empty());
    let projected = project(operation);
    let FeatureOperation::Extrude(value) = projected.operation else {
        panic!("extrusion");
    };
    assert_eq!(value.span, Some(Span::one_side(Limit::ThroughAll)));
}

fn positive(value: f64) -> PositiveLength {
    PositiveLength::new(value).expect("length")
}

fn along(value: [f64; 3]) -> NonzeroVector3 {
    NonzeroVector3::new(Vector3::from(value)).expect("direction")
}

fn generated<I>(id: u32) -> Operand<I> {
    Operand::Generated {
        entities: vec![(feature(10), id)],
        native: NonBlankString::new("creo:allfeatur:edgs_affected#50:9".to_owned())
            .expect("record"),
    }
}

fn from_feature_10(kind: NameKind) -> PickTarget {
    PickTarget::Entity(TopoName::Generated {
        kind,
        feature: feature(10),
        role: None,
        generator: None,
        index: None,
    })
}

fn length(value: f64) -> Dimension<Length> {
    Dimension::Literal(Length::new(value).expect("length"))
}

#[test]
fn a_second_side_is_measured_against_the_travel() {
    let operation = extrude(
        [0.0, 0.0, 2.0],
        ExtrudeExtent::TwoSided {
            first: depth(8.0),
            second: depth(3.0),
        },
    );
    let FeatureOperation::Extrude(extrude) = project(operation).operation else {
        panic!("extrude");
    };
    assert_eq!(
        extrude.span,
        Some(Span::Between {
            start: Box::new(Limit::Amount(length(3.0))),
            end: Box::new(Limit::Amount(length(8.0))),
        })
    );
    assert_eq!(
        extrude.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(false))
        })
    );
}

#[test]
fn a_travel_off_the_section_normal_is_along_its_vector() {
    let projected = project(extrude(
        [0.0, 1.0, 1.0],
        ExtrudeExtent::OneSided(depth(4.0)),
    ));
    assert!(!projected.partial);
    let FeatureOperation::Extrude(extrude) = projected.operation else {
        panic!("extrude");
    };
    assert!(matches!(
        extrude.direction,
        Some(ExtrudeDirection::Along { .. })
    ));
}

#[test]
fn stored_round_input_edges_keep_names_and_native_identifiers() {
    let projected = project(Operation::Round(Round {
        edges: Operand::Partial {
            ids: vec![9, 12],
            native: NonBlankString::new("creo:allfeatur:edge_refs#50:9,12".to_owned())
                .expect("record"),
        },
        radius: Some(positive(2.0)),
    }));
    let FeatureOperation::Fillet(fillet) = projected.operation else {
        panic!("fillet");
    };
    let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
        panic!("edge set");
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("named edges");
    };
    let picks = picks.as_slice();
    assert_eq!(picks.len(), 2);
    assert_eq!(picks[0].target, from_feature_10(NameKind::Edge));
    assert_eq!(picks[0].native, Some(super::super::names::native(9)));
    assert_eq!(picks[1].target, PickTarget::Native { within: None });
    assert_eq!(picks[1].native, Some(super::super::names::native(12)));
    assert!(edges.native.is_some());
}

#[test]
fn settled_input_edges_name_their_feature_and_leave_the_round_complete() {
    let projected = project(Operation::Round(Round {
        edges: Operand::Input {
            entities: vec![(feature(10), 9), (feature(40), 12)],
        },
        radius: Some(positive(2.0)),
    }));
    assert!(!projected.partial);
    let FeatureOperation::Fillet(fillet) = projected.operation else {
        panic!("fillet");
    };
    let FilletSet::Edges { edges, .. } = &fillet.sets[0] else {
        panic!("edge set");
    };
    let Picks::Named(picks) = &edges.picks else {
        panic!("named edges");
    };
    let [named, native] = picks.as_slice() else {
        panic!("two edges");
    };
    assert_eq!(named.target, from_feature_10(NameKind::Edge));
    assert_eq!(named.native, Some(super::super::names::native(9)));
    assert_eq!(
        native.target,
        PickTarget::Native {
            within: Some(NativeOwner::Feature(feature(40)))
        }
    );
    assert_eq!(native.native, Some(super::super::names::native(12)));
}

#[test]
fn a_helix_states_its_rise_and_its_hand() {
    use cadmpeg_ir::design::ops::surface::CurveDefinition;
    use cadmpeg_ir::design::ops::swept::{HelixLaw, HelixShape};
    use cadmpeg_ir::design::options::Hand;
    for (pitch, clockwise, hand) in [
        (5.0, false, Hand::Right),
        (5.0, true, Hand::Left),
        (-5.0, false, Hand::Left),
        (-5.0, true, Hand::Right),
    ] {
        let projected = project(Operation::Helix(Helix {
            axis: HelixAxis::Placed {
                origin: FinitePoint3::ZERO,
                direction: along([0.0, 0.0, 1.0]),
                reference: along([1.0, 0.0, 0.0]),
                radius: positive(4.0),
                pitch: depth(pitch),
            },
            revolutions: PositiveReal::new(2.0).expect("turns"),
            start_angle: Angle::ZERO,
            clockwise,
        }));
        assert!(!projected.partial);
        let FeatureOperation::Curve(curve) = projected.operation else {
            panic!("curve");
        };
        let CurveDefinition::Helix(helix) = curve.definition else {
            panic!("helix");
        };
        let frame = helix.placement.resolved.expect("frame");
        assert_eq!(frame.z_axis, unit([0.0, 0.0, pitch.signum()]));
        assert_eq!(frame.x_axis, unit([1.0, 0.0, 0.0]));
        assert_eq!(helix.hand, Some(Dimension::Literal(hand)));
        assert!(matches!(
            helix.shape,
            HelixShape::Helix {
                law: Some(HelixLaw::HeightTurns { height: Some(Dimension::Literal(height)), .. }),
                ..
            } if height == positive(10.0)
        ));
    }
}

#[test]
fn hole_direction_requires_agreement_of_all_placements() {
    let directed = |z| HolePlacement::Directed {
        position: FinitePoint3::ZERO,
        direction: along([0.0, 0.0, z]),
    };
    let axis = HolePlacement::Axis {
        origin: FinitePoint3::ZERO,
        axis: along([0.0, 0.0, 1.0]),
    };
    for (placements, expected) in [
        (vec![directed(1.0)], Some(unit([0.0, 0.0, 1.0]))),
        (
            vec![directed(1.0), directed(2.0)],
            Some(unit([0.0, 0.0, 1.0])),
        ),
        (vec![directed(1.0), directed(-1.0)], None),
        (vec![axis], None),
        (vec![directed(1.0), axis], None),
        (vec![], None),
    ] {
        let projected = project(Operation::Hole(Hole {
            entry: Some(generated(7)),
            placements,
            direction_from_axis: false,
            form: HoleForm::Simple,
            diameter: Some(positive(5.0)),
            depth: Some(depth(10.0)),
            flat_bottom: true,
            extent: crate::decode::operation::HoleExtent::Stored,
        }));
        assert!(projected.partial);
        let FeatureOperation::Hole(hole) = projected.operation else {
            panic!("hole");
        };
        assert_eq!(
            hole.direction.as_ref().and_then(|value| value.resolved),
            expected
        );
        assert_eq!(
            hole.targets,
            Some(cadmpeg_ir::design::options::Targets::unread(
                cadmpeg_ir::design::selection::Anchor::Input,
            ))
        );
    }
}

#[test]
fn round_and_chamfer_with_unread_or_native_edges_are_partial() {
    use crate::decode::operation::{Chamfer, ChamferSize, Operand};
    let round = project(Operation::Round(Round {
        edges: Operand::Unread,
        radius: Some(positive(2.0)),
    }));
    assert!(round.partial);
    let chamfer = project(Operation::Chamfer(Chamfer {
        edges: Operand::Native("creo:allfeatur:edgs#1".to_owned()),
        size: Some(ChamferSize::Distance(positive(2.0))),
        reference: Operand::Unread,
    }));
    assert!(chamfer.partial);
}

#[test]
fn a_two_value_chamfer_is_complete_only_with_its_reference_face() {
    use crate::decode::operation::{Chamfer, ChamferSize, Operand};
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::ops::dressup::ChamferSize as Stated;
    let angle = cadmpeg_ir::scalar::InteriorAngle::new(0.5).expect("angle");
    let literal = |value| Some(Dimension::Literal(positive(value)));
    for (size, expected) in [
        (
            ChamferSize::Distances(positive(2.0), positive(3.0)),
            Stated::Distances {
                first: literal(2.0),
                second: literal(3.0),
            },
        ),
        (
            ChamferSize::DistanceAngle(positive(2.0), angle),
            Stated::DistanceAngle {
                distance: literal(2.0),
                angle: Some(Dimension::Literal(angle)),
            },
        ),
    ] {
        for (reference, known) in [(generated(7), true), (Operand::Unread, false)] {
            let projected = project(Operation::Chamfer(Chamfer {
                edges: Operand::Input {
                    entities: vec![(
                        cadmpeg_ir::design::ids::FeatureId::mint("creo:model:feature#4")
                            .expect("feature"),
                        12,
                    )],
                },
                size: Some(size),
                reference,
            }));
            assert_eq!(projected.partial, !known);
            let FeatureOperation::Chamfer(chamfer) = projected.operation else {
                panic!("chamfer");
            };
            assert_eq!(chamfer.sets[0].size.as_ref(), Some(&expected));
            assert_eq!(chamfer.sets[0].reference.is_some(), known);
        }
    }
}

#[test]
fn hole_direction_tolerates_tiny_normalization_drift() {
    let placements = vec![
        HolePlacement::Directed {
            position: FinitePoint3::ZERO,
            direction: along([0.0, 0.0, 1.0]),
        },
        HolePlacement::Directed {
            position: FinitePoint3::ZERO,
            direction: along([1e-15, 0.0, 1.0]),
        },
    ];
    let projected = project(Operation::Hole(Hole {
        entry: Some(generated(7)),
        placements,
        direction_from_axis: false,
        form: HoleForm::Simple,
        diameter: Some(positive(5.0)),
        depth: Some(depth(10.0)),
        flat_bottom: true,
        extent: crate::decode::operation::HoleExtent::Stored,
    }));
    let FeatureOperation::Hole(hole) = projected.operation else {
        panic!("hole");
    };
    assert!(
        hole.direction
            .as_ref()
            .and_then(|value| value.resolved)
            .is_some(),
        "parallel hole axes differing by 1e-15 should keep their direction"
    );
}

#[test]
fn through_all_hole_has_no_blind_extent_or_bottom() {
    for through_all in [true, false] {
        let projected = project(Operation::Hole(Hole {
            entry: None,
            placements: Vec::new(),
            direction_from_axis: false,
            form: HoleForm::Simple,
            diameter: Some(positive(5.0)),
            depth: Some(depth(10.0)),
            flat_bottom: true,
            extent: if through_all {
                crate::decode::operation::HoleExtent::ThroughAll
            } else {
                crate::decode::operation::HoleExtent::Stored
            },
        }));
        let FeatureOperation::Hole(hole) = projected.operation else {
            panic!("hole");
        };
        assert_eq!(
            hole.extent,
            Some(if through_all {
                Limit::ThroughAll
            } else {
                Limit::Amount(Dimension::Literal(Length::new(10.0).expect("length")))
            })
        );
        let cadmpeg_ir::design::ops::dressup::HoleShape::Bore(bore) = hole.shape else {
            panic!("bore");
        };
        assert_eq!(
            bore.bottom,
            (!through_all).then_some(cadmpeg_ir::design::ops::dressup::HoleBottom::Flat)
        );
    }
}

mod class_steps;
