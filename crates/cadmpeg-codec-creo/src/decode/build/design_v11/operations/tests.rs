// SPDX-License-Identifier: Apache-2.0
use cadmpeg_core::serde_erase::json;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::{NameKind, TopoName};
use cadmpeg_ir::design::ops::dressup::{FilletSet, FilletSize, HoleHead, HolePositions, HoleShape};
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{BodyForm, Boolean, BooleanOp, SymmetricMeasure};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{
    Angle, Length, NonZeroLength, PositiveAngle, PositiveLength, PositiveReal,
};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector3};
use cadmpeg_test_support::ids::mint;

use super::*;
use crate::decode::operation::{
    Chamfer, CoordinateFrame, Effect, Extrude, ExtrudeExtent, Faces, Helix, HelixAxis, Hole,
    HoleForm, HolePlacement, Operand, PlaneFrame, Profile, RevolutionAxis, Revolve, Round, Thicken,
    ThickenSide, Travel,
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
        solid: Some(true),
    })
}

fn depth(value: f64) -> NonZeroLength {
    NonZeroLength::new(value).expect("depth")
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
fn an_extrude_measured_from_its_section_states_the_profile_plane() {
    let projected = project(extrude(
        [0.0, 0.0, -1.0],
        ExtrudeExtent::OneSided(depth(12.5)),
    ));
    assert!(!projected.partial);
    let FeatureOperation::Extrude(extrude) = projected.operation else {
        panic!("extrude");
    };
    assert!(matches!(
        extrude.profile.picks,
        Picks::Named(ref picks) if picks.as_slice()[0].target == PickTarget::Sketch(sketch())
    ));
    assert_eq!(
        extrude.direction,
        Some(ExtrudeDirection::ProfileNormal {
            reversed: Some(Dimension::Literal(true))
        })
    );
    assert_eq!(extrude.origin, Some(ExtrudeOrigin::ProfilePlane));
    assert_eq!(
        extrude.span,
        Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(length(12.5))),
        })
    );
    assert_eq!(extrude.output.body, Some(BodyForm::Solid));
    assert_eq!(
        extrude.output.boolean,
        Some(Boolean::Apply {
            op: BooleanOp::Join,
            targets: Some(cadmpeg_ir::design::options::Targets::unread(
                cadmpeg_ir::design::selection::Anchor::Input
            ))
        })
    );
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
fn a_symmetric_depth_is_the_total() {
    let operation = extrude([0.0, 0.0, 1.0], ExtrudeExtent::Symmetric(depth(6.0)));
    let FeatureOperation::Extrude(extrude) = project(operation).operation else {
        panic!("extrude");
    };
    assert_eq!(
        extrude.span,
        Some(Span::Symmetric {
            amount: Some(length(6.0)),
            measure: Some(SymmetricMeasure::Total),
            limit: None,
        })
    );
}

fn travel_along(vector: [f64; 3]) -> ExtrudeDirection {
    ExtrudeDirection::Along {
        direction: Box::new(selections::unread_construction(Some(unit(vector)))),
        lengths_along_normal: None,
    }
}

#[test]
fn a_travel_off_the_section_normal_is_unstated_and_marked() {
    let projected = project(extrude(
        [0.0, 1.0, 1.0],
        ExtrudeExtent::OneSided(depth(4.0)),
    ));
    assert!(projected.partial);
    let FeatureOperation::Extrude(extrude) = projected.operation else {
        panic!("extrude");
    };
    assert_eq!(extrude.direction, None);
}

#[test]
fn a_travel_whose_section_frame_is_not_read_is_its_vector() {
    let projected = project(Operation::Extrude(Extrude {
        measured_from_section: false,
        profile: Profile::Unread,
        travel: Travel::new([0.0, -2.0, 0.0]),
        extent: Some(ExtrudeExtent::OneSided(depth(8.0))),
        effect: Effect::Join,
        solid: Some(true),
    }));
    let FeatureOperation::Extrude(extrude) = projected.operation else {
        panic!("extrude");
    };
    assert!(matches!(extrude.profile.picks, Picks::Unread));
    assert_eq!(extrude.direction, Some(travel_along([0.0, -1.0, 0.0])));
    assert_eq!(extrude.origin, None);
}

#[test]
fn an_extrude_with_no_operand_read_is_an_extrude_with_no_operand_stated() {
    let projected = project(Operation::Extrude(Extrude {
        measured_from_section: false,
        profile: Profile::Unread,
        travel: Travel::Unread,
        extent: None,
        effect: Effect::Unread,
        solid: None,
    }));
    assert!(projected.partial);
    let FeatureOperation::Extrude(extrude) = projected.operation else {
        panic!("extrude");
    };
    assert!(matches!(extrude.profile.picks, Picks::Unread));
    assert_eq!(extrude.direction, None);
    assert_eq!(extrude.origin, None);
    assert_eq!(extrude.span, None);
    assert_eq!(extrude.output.body, None);
    assert_eq!(extrude.output.boolean, None);
}

#[test]
fn a_revolve_states_its_axis_and_angle() {
    let revolve = |angle: Option<f64>| {
        project(Operation::Revolve(Revolve {
            profile: Profile::Sketch(sketch()),
            axis: Some(RevolutionAxis {
                origin: FinitePoint3::ZERO,
                direction: along([0.0, 2.0, 0.0]),
            }),
            angle: angle.and_then(PositiveAngle::new),
            effect: Effect::NewBody,
            solid: Some(true),
        }))
    };
    let projected = revolve(Some(1.5));
    assert!(!projected.partial);
    let FeatureOperation::Revolve(stated) = projected.operation else {
        panic!("revolve");
    };
    let axis = stated.axis.expect("axis");
    assert_eq!(
        axis.resolved.map(|axis| axis.direction),
        Some(unit([0.0, 1.0, 0.0]))
    );
    assert_eq!(
        axis.inputs.len(),
        1,
        "the reference of the axis is not read"
    );
    assert_eq!(
        stated.span,
        Some(Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(Limit::Amount(Dimension::Literal(
                Angle::new(1.5).expect("angle")
            ))),
        })
    );
    assert_eq!(stated.output.boolean, Some(Boolean::NewBody));
    assert!(revolve(None).partial);
}

#[test]
fn a_round_picks_its_edges_by_their_producing_feature() {
    let current = Operand::Current {
        entities: vec![mint::<EdgeId>("creo:visibgeom:edge#9")],
        native: "creo:allfeatur:edgs_affected#50:9".to_owned(),
    };
    for edges in [current, generated(9)] {
        let projected = project(Operation::Round(Round {
            edges,
            radius: Some(positive(2.0)),
        }));
        assert!(!projected.partial);
        let FeatureOperation::Fillet(fillet) = projected.operation else {
            panic!("fillet");
        };
        let FilletSet::Edges { edges, section, .. } = &fillet.sets[0] else {
            panic!("edge set");
        };
        assert_eq!(
            section.size,
            Some(FilletSize::Radius(Dimension::Literal(positive(2.0))))
        );
        let Picks::Named(picks) = &edges.picks else {
            panic!("named edges");
        };
        let pick = &picks.as_slice()[0];
        assert_eq!(pick.target, from_feature_10(NameKind::Edge));
        assert_eq!(pick.native, Some(super::super::names::native(9)));
        assert!(edges.native.is_some());
    }
}

#[test]
fn a_round_with_edges_the_geometry_lacks_picks_each_edge_it_can() {
    let projected = project(Operation::Round(Round {
        edges: Operand::Partial {
            ids: vec![9, 12],
            native: NonBlankString::new("creo:allfeatur:edgs_affected#50:9,12".to_owned())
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
fn a_shell_whose_list_holds_an_unknown_face_picks_each_face_it_can() {
    let projected = project(Operation::Shell {
        removed: Operand::Partial {
            ids: vec![7, 12],
            native: NonBlankString::new("creo:allfeatur:geoms_affected#50:7,12".to_owned())
                .expect("record"),
        },
        removed_from_reference: false,
        thickness: Some(positive(2.0)),
        side: Some(cadmpeg_ir::design::options::WallSide::Inside),
    });
    assert!(projected.partial);
    let FeatureOperation::Shell(shell) = projected.operation else {
        panic!("shell");
    };
    let Picks::Named(picks) = &shell.removed.picks else {
        panic!("named faces");
    };
    let picks = picks.as_slice();
    assert_eq!(picks.len(), 2);
    assert_eq!(picks[0].target, from_feature_10(NameKind::Face));
    assert_eq!(picks[0].native, Some(super::super::names::native(7)));
    assert_eq!(picks[1].target, PickTarget::Native { within: None });
    assert_eq!(picks[1].native, Some(super::super::names::native(12)));
    assert!(shell.removed.native.is_some());
}

#[test]
fn an_edge_treatment_whose_size_is_not_read_is_marked() {
    let round = project(Operation::Round(Round {
        edges: Operand::Unread,
        radius: None,
    }));
    assert!(round.partial);
    let FeatureOperation::Fillet(fillet) = round.operation else {
        panic!("fillet");
    };
    assert!(matches!(
        &fillet.sets[..],
        [FilletSet::Edges { edges, section, .. }]
            if matches!(edges.picks, Picks::Unread) && section.size.is_none()
    ));
    let chamfer = |distance| {
        project(Operation::Chamfer(Chamfer {
            edges: generated(9),
            distance,
            distance_from_dimension: false,
        }))
        .partial
    };
    assert!(chamfer(None));
    assert!(!chamfer(Some(positive(1.0))));
}

#[test]
fn a_merge_is_not_typed_while_its_role_codes_are_unread() {
    let merge = |faces: Faces| match project(Operation::Merge { faces }).operation {
        FeatureOperation::Native {
            kind,
            native_options,
            ..
        } => {
            assert_eq!(kind.as_str(), "creo:merge");
            native_options
        }
        other => panic!("no native operation: {other:?}"),
    };
    for (faces, picks) in [
        (generated(7), true),
        (
            Faces::Native("creo:allfeatur:quilts#50:3".to_owned()),
            false,
        ),
    ] {
        let options = merge(faces);
        let [NativeOption::Selection(faces)] = options.values().collect::<Vec<_>>()[..] else {
            panic!("one selection: {options:?}");
        };
        assert_eq!(matches!(faces.picks, Picks::Named(_)), picks);
        assert!(faces.native.is_some());
    }
    assert!(merge(Faces::Unread).is_empty());
}

#[test]
fn a_hole_starts_on_a_face_its_own_feature_makes_by_native_name() {
    let projected = project(Operation::Hole(Hole {
        entry: Some(Faces::Native("creo:visibgeom:surface#8".to_owned())),
        placements: vec![
            HolePlacement::Directed {
                position: FinitePoint3::ZERO,
                direction: along([0.0, 0.0, 1.0]),
            },
            HolePlacement::Axis {
                origin: FinitePoint3::ZERO,
                axis: along([0.0, 0.0, 1.0]),
            },
        ],
        direction_from_axis: false,
        form: HoleForm::Simple,
        diameter: Some(positive(5.0)),
        depth: Some(depth(10.0)),
        flat_bottom: true,
    }));
    assert!(projected.partial, "the drilling sense is not established");
    let FeatureOperation::Hole(hole) = projected.operation else {
        panic!("hole");
    };
    let start = hole.start.as_ref().expect("start face");
    let Picks::Named(picks) = &start.picks else {
        panic!("named start");
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Native { within: None }
    );
    let HolePositions::Placed(points) = &hole.positions else {
        panic!("placed points");
    };
    assert_eq!(
        points
            .iter()
            .map(|point| point.resolved)
            .collect::<Vec<_>>(),
        [Some(FinitePoint3::ZERO), None],
        "a point of the axis is not the position"
    );
    assert!(matches!(
        hole.native_options.values().collect::<Vec<_>>()[..],
        [NativeOption::List(axes)] if axes.len() == 2
    ));
    assert_eq!(hole.direction, None);
    let HoleShape::Bore(bore) = &hole.shape else {
        panic!("bore");
    };
    assert_eq!(bore.head, Some(HoleHead::Plain));
    assert_eq!(hole.extent, Some(Limit::Amount(length(10.0))));
}

#[test]
fn a_datum_plane_states_its_frame() {
    let projected = project(Operation::DatumPlane(PlaneFrame::new(
        Point3::new(0.0, 0.0, 5.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )));
    assert!(!projected.partial);
    let FeatureOperation::Datum(datum) = projected.operation else {
        panic!("datum");
    };
    let cadmpeg_ir::design::ops::datum::DatumElement::Plane(plane) = &datum.element else {
        panic!("plane");
    };
    assert_eq!(plane.inputs.len(), 1);
    assert!(matches!(
        plane.inputs[0].reference,
        Some(cadmpeg_ir::design::construction::InputReference::Picks(ref sel))
            if matches!(sel.picks, Picks::Unread)
    ));
    assert_eq!(
        plane.resolved.as_ref().map(|plane| plane.normal),
        Some(unit([0.0, 0.0, 1.0]))
    );
}

#[test]
fn a_draft_states_its_neutral_face() {
    let projected = project(Operation::Draft {
        neutral: generated(7),
    });
    assert!(projected.partial);
    let FeatureOperation::Draft(draft) = projected.operation else {
        panic!("draft");
    };
    let neutral = draft.neutral.expect("neutral plane");
    let [input] = neutral.inputs.as_slice() else {
        panic!("one input");
    };
    let Some(cadmpeg_ir::design::construction::InputReference::Picks(face)) = &input.reference
    else {
        panic!("a picked face");
    };
    assert!(matches!(
        &face.picks,
        Picks::Named(picks) if picks.as_slice()[0].target == from_feature_10(NameKind::Face)
    ));
}

#[test]
fn a_thicken_goes_to_the_side_the_record_states() {
    use cadmpeg_ir::design::options::{Thickness, WallSide};
    for (stored, side) in [
        (ThickenSide::Forward, WallSide::Outside),
        (ThickenSide::Reverse, WallSide::Inside),
    ] {
        let projected = project(Operation::Thicken(Thicken {
            faces: generated(7),
            offset: Some((positive(3.0), stored)),
        }));
        assert!(projected.partial);
        let FeatureOperation::Thicken(thicken) = projected.operation else {
            panic!("thicken");
        };
        assert_eq!(
            thicken.thickness,
            Some(Thickness::OneSide {
                value: Some(Dimension::Literal(positive(3.0))),
                side: Some(side),
            })
        );
    }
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
fn a_curve_equation_states_the_frame_of_its_coordinates() {
    use cadmpeg_ir::design::ops::surface::{CurveDefinition, EquationCoordinates};
    let frame = CoordinateFrame::new(
        Point3::new(1.0, 2.0, 3.0),
        Vector3::new(1.0, 0.0, 0.0),
        Vector3::new(0.0, 1.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
    )
    .expect("frame");
    let projected = project(Operation::CurveEquation { frame: Some(frame) });
    assert!(!projected.partial);
    let FeatureOperation::Curve(curve) = projected.operation else {
        panic!("curve");
    };
    let CurveDefinition::Equation { frame, coordinates } = curve.definition else {
        panic!("equation");
    };
    assert_eq!(
        frame.resolved.map(|frame| frame.origin),
        FinitePoint3::new(Point3::new(1.0, 2.0, 3.0))
    );
    assert!(matches!(coordinates, EquationCoordinates::Native(_)));
}

#[test]
fn a_flat_wall_keeps_a_named_profile_and_unsigned_thickness() {
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    let projected = project(Operation::Wall {
        profile: Profile::Sketch(sketch()),
        thickness: Some(depth(-4.0)),
    });
    assert!(projected.partial);
    let FeatureOperation::SheetMetal(wall) = projected.operation else {
        panic!("sheet metal wall")
    };
    let SheetMetalKind::Wall {
        profile,
        thickness,
        side,
        ..
    } = wall.kind
    else {
        panic!("flat wall")
    };
    assert!(matches!(profile.picks, Picks::Named(_)));
    assert_eq!(thickness, Some(Dimension::Literal(positive(4.0))));
    assert_eq!(side, None);
    assert_eq!(
        wall.native_options
            .get(&options::key("signed_thickness").expect("key")),
        Some(&NativeOption::Length(length(-4.0)))
    );
}

#[test]
fn a_flat_wall_keeps_unread_thickness() {
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    let projected = project(Operation::Wall {
        profile: Profile::Unread,
        thickness: None,
    });
    assert!(projected.partial);
    let FeatureOperation::SheetMetal(wall) = projected.operation else {
        panic!("sheet metal wall")
    };
    assert!(matches!(
        wall.kind,
        SheetMetalKind::Wall {
            thickness: None,
            side: None,
            ..
        }
    ));
}

#[test]
fn flange_projects_angle_with_unread_attachment_and_dimensions() {
    use cadmpeg_ir::design::ops::sheet_metal::SheetMetalKind;
    let angle = cadmpeg_ir::scalar::Angle::new(std::f64::consts::FRAC_PI_2).expect("angle");
    let projected = project(Operation::Flange { angle: Some(angle) });
    assert!(projected.partial);
    let FeatureOperation::SheetMetal(sheet) = projected.operation else {
        panic!("sheet metal")
    };
    let SheetMetalKind::Flange(flange) = sheet.kind else {
        panic!("flange")
    };
    assert_eq!(
        flange.angle,
        Some(cadmpeg_ir::design::dimension::Dimension::Literal(angle))
    );
    assert!(flange.height.is_none());
    assert!(flange.bend.radius.is_none());
    assert!(flange.bend.relief.is_none());
    assert!(flange.height_datum.is_none());
}

#[test]
fn shell_projects_named_removed_faces_and_wall_side() {
    use cadmpeg_ir::design::options::{Thickness, WallSide};
    for side in [WallSide::Inside, WallSide::Outside] {
        let projected = project(Operation::Shell {
            removed: generated(7),
            removed_from_reference: false,
            thickness: Some(positive(3.0)),
            side: Some(side.clone()),
        });
        assert!(!projected.partial);
        let FeatureOperation::Shell(shell) = projected.operation else {
            panic!("shell operation");
        };
        assert_eq!(
            shell.thickness,
            Some(Thickness::OneSide {
                value: Some(Dimension::Literal(positive(3.0))),
                side: Some(side),
            })
        );
        assert!(matches!(&shell.removed.picks, Picks::Named(picks)
            if picks.as_slice().len() == 1 && picks.as_slice()[0].target == from_feature_10(NameKind::Face)));
    }
    let projected = project(Operation::Shell {
        removed: Faces::Unread,
        removed_from_reference: false,
        thickness: None,
        side: None,
    });
    assert!(projected.partial);
}

#[test]
fn shell_preserves_thickness_when_direction_is_unread() {
    use cadmpeg_ir::design::options::Thickness;
    let projected = project(Operation::Shell {
        removed: generated(7),
        removed_from_reference: false,
        thickness: Some(positive(3.0)),
        side: None,
    });
    assert!(projected.partial);
    let FeatureOperation::Shell(shell) = projected.operation else {
        panic!("shell");
    };
    assert_eq!(
        shell.thickness,
        Some(Thickness::OneSide {
            value: Some(Dimension::Literal(positive(3.0))),
            side: None
        })
    );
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
