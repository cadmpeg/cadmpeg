// SPDX-License-Identifier: Apache-2.0
//! The dimensions of a written sketch as Fusion sketch dimensions (f3d.md
//! §3.1, "Sketch dimensions"), decoded back and read from the archive's
//! Design segment.

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::expr::{MulOp, Node};
use cadmpeg_ir::design::ops::sketch::{
    AngleOperands, AngleSector, DefiningRole, DistanceAxis, Planar, PlanarCurve, RadialMeasure,
    SketchRelation,
};
use cadmpeg_ir::design::parameter::{DesignParameter, ParameterDefinition, ParameterOwner};
use cadmpeg_ir::design::refs::Member;
use cadmpeg_ir::design::selection::PrincipalEntity;
use cadmpeg_ir::design::units::{Quantity, UnitSymbol, ValueKind};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::export::ExportReport;
use cadmpeg_ir::scalar::{Angle, PositiveLength};

use super::roster::{records_of, segment, Segment};
use super::sketch::{constraint_id, frame, picked, point2, principal, Source};
use super::{
    loss, neutral, number, parameter, parameter_id, reference, scoped_cube, u32_at, u64_at,
    utf16_at, write, write_bytes,
};
use crate::loss::F3dLossCode;

const TOLERANCE: f64 = 1e-9;
const SKETCH: &str = "dims";
const TILT: f64 = std::f64::consts::FRAC_PI_6;
fn diagonal() -> f64 {
    40.0_f64.hypot(20.0)
}
const DIMENSIONS: [(&str, &str); 7] = [
    ("side", "Side"),
    ("gap", "Gap"),
    ("across", "Across"),
    ("up", "Up"),
    ("hole", "Hole"),
    ("bend", "Bend"),
    ("tilt", "Tilt"),
];

fn omitted(report: &ExportReport) -> String {
    loss(
        report,
        &F3dLossCode::WriterSketchContentOmitted.kind().to_string(),
    )
    .join("\n")
}

fn length(key: &str, name: &str, millimetres: f64) -> DesignParameter {
    parameter(
        key,
        name,
        neutral(number(millimetres, Some(UnitSymbol::Mm))),
        Some(millimetres),
    )
}

fn bound<T>(key: &str) -> Dimension<T> {
    Dimension::Parameter(parameter_id(key))
}

fn dimensioned(plane: PrincipalEntity, x: [f64; 3], y: [f64; 3]) -> CadIr {
    let mut ir = scoped_cube();
    let mut source = Source::new(SKETCH, picked(principal(plane)), frame([0.0; 3], x, y));
    let corners = [(0.0, 0.0), (40.0, 0.0), (40.0, 20.0), (0.0, 20.0)];
    for (index, (u, v)) in corners.iter().enumerate() {
        let start_of = format!("l{}", index + 1);
        let end_of = format!("l{}", (index + 3) % 4 + 1);
        source.entity(
            &format!("p{}", index + 1),
            PlanarCurve::Point(point2(*u, *v)),
            &[
                (start_of.as_str(), DefiningRole::Start),
                (end_of.as_str(), DefiningRole::End),
            ],
        );
    }
    for (index, start) in corners.iter().enumerate() {
        let end = corners[(index + 1) % 4];
        source.entity(
            &format!("l{}", index + 1),
            PlanarCurve::Line {
                start: point2(start.0, start.1),
                end: point2(end.0, end.1),
            },
            &[],
        );
    }
    let (sin, cos) = TILT.sin_cos();
    let tip = (50.0 + 20.0 * cos, 20.0 * sin);
    source
        .entity(
            "cc",
            PlanarCurve::Point(point2(15.0, 10.0)),
            &[("c", DefiningRole::Center)],
        )
        .entity(
            "c",
            PlanarCurve::Circle {
                center: point2(15.0, 10.0),
                radius: PositiveLength::new(4.0).expect("a radius"),
            },
            &[],
        )
        .entity(
            "ac",
            PlanarCurve::Point(point2(30.0, 10.0)),
            &[("a", DefiningRole::Center)],
        )
        .entity(
            "a",
            PlanarCurve::Arc {
                center: point2(30.0, 10.0),
                radius: PositiveLength::new(3.0).expect("a radius"),
                start: Angle::ZERO,
                end: Angle::QUARTER_TURN,
            },
            &[],
        )
        .entity(
            "q1",
            PlanarCurve::Point(point2(50.0, 0.0)),
            &[("m", DefiningRole::Start)],
        )
        .entity(
            "q2",
            PlanarCurve::Point(point2(tip.0, tip.1)),
            &[("m", DefiningRole::End)],
        )
        .entity(
            "m",
            PlanarCurve::Line {
                start: point2(50.0, 0.0),
                end: point2(tip.0, tip.1),
            },
            &[],
        );
    let distance = |a: &str, b: &str, along, key: &str| SketchRelation::<Planar>::Distance {
        a: source.operand(a),
        b: source.operand(b),
        along: Some(along),
        doubled: None,
        value: bound(key),
    };
    let relations = [
        ("side", distance("p1", "p3", DistanceAxis::Aligned, "side")),
        ("gap", distance("l1", "l3", DistanceAxis::Aligned, "gap")),
        (
            "across",
            distance("p1", "cc", DistanceAxis::Horizontal, "across"),
        ),
        ("up", distance("p1", "cc", DistanceAxis::Vertical, "up")),
        (
            "hole",
            SketchRelation::Radial {
                of: super::sketch::entity_id(SKETCH, "c"),
                measure: RadialMeasure::Diameter,
                value: bound("hole"),
            },
        ),
        (
            "bend",
            SketchRelation::Radial {
                of: super::sketch::entity_id(SKETCH, "a"),
                measure: RadialMeasure::Radius,
                value: bound("bend"),
            },
        ),
        (
            "tilt",
            SketchRelation::Angle {
                between: AngleOperands::Between([source.operand("l1"), source.operand("m")]),
                sector: None,
                value: bound("tilt"),
            },
        ),
    ];
    for (name, relation) in relations {
        source.constraint(name, relation);
    }
    let id = source.add_to(&mut ir);
    let Some(Container::Ordered { members, .. }) = ir.design.containers.first_mut() else {
        panic!("the cube's timeline");
    };
    members.insert(0, Member::Feature(id));
    let mut tilt = parameter(
        "tilt",
        "Tilt",
        neutral(number(30.0, Some(UnitSymbol::Deg))),
        Some(TILT),
    );
    tilt.kind = Some(ValueKind::Quantity(Quantity::ANGLE));
    ir.design.parameters.extend([
        length("side", "Side", diagonal()),
        length("gap", "Gap", 20.0),
        length("across", "Across", 15.0),
        length("up", "Up", 10.0),
        length("hole", "Hole", 8.0),
        length("bend", "Bend", 3.0),
        tilt,
    ]);
    ir
}

pub(super) fn on_xy() -> CadIr {
    dimensioned(PrincipalEntity::XyPlane, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0])
}

fn binding<'a>(
    decoded: &CadIr,
    relation: &'a SketchRelation<Planar>,
) -> Option<(&'static str, &'a cadmpeg_ir::design::ids::ParameterId)> {
    use cadmpeg_ir::design::ops::sketch::{EntityDefinition, Operand};
    let point = |operand: &Operand<Planar>| match operand {
        Operand::Entity(id) => decoded
            .design
            .sketch_entities
            .iter()
            .find(|entity| &entity.id == id)
            .is_some_and(|entity| {
                matches!(
                    entity.definition,
                    EntityDefinition::Free(PlanarCurve::Point(_))
                )
            }),
        Operand::Frame(_) => true,
        Operand::Model(_) => false,
    };
    Some(match relation {
        SketchRelation::Distance {
            a,
            b,
            along,
            value: Dimension::Parameter(id),
            ..
        } => {
            let kind = match along {
                Some(DistanceAxis::Horizontal) => "horizontal_distance",
                Some(DistanceAxis::Vertical) => "vertical_distance",
                _ if point(a) && point(b) => "distance_loci",
                _ => "distance",
            };
            (kind, id)
        }
        SketchRelation::Radial {
            measure,
            value: Dimension::Parameter(id),
            ..
        } => (
            match measure {
                RadialMeasure::Radius => "radius",
                RadialMeasure::Diameter => "diameter",
                _ => return None,
            },
            id,
        ),
        SketchRelation::Angle {
            value: Dimension::Parameter(id),
            ..
        } => ("angle", id),
        _ => return None,
    })
}

fn bound_kinds(decoded: &CadIr) -> BTreeMap<String, BTreeSet<&'static str>> {
    let mut out = BTreeMap::<String, BTreeSet<&'static str>>::new();
    for constraint in &decoded.design.sketch_constraints {
        let Some((kind, id)) = binding(decoded, &constraint.relation) else {
            continue;
        };
        let name = decoded
            .design
            .parameters
            .iter()
            .find(|parameter| &parameter.id == id)
            .and_then(|parameter| parameter.name.as_ref())
            .map_or_else(|| id.to_string(), |name| name.as_str().to_owned());
        out.entry(name).or_default().insert(kind);
    }
    out
}

#[test]
fn dimensions_decode_back_by_kind() {
    let planes = [
        (
            "XY",
            PrincipalEntity::XyPlane,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            true,
        ),
        (
            "XZ",
            PrincipalEntity::XzPlane,
            [0.0, 0.0, 1.0],
            [1.0, 0.0, 0.0],
            false,
        ),
        (
            "YZ",
            PrincipalEntity::YzPlane,
            [0.0, 1.0, 0.0],
            [0.0, 0.0, 1.0],
            true,
        ),
        (
            "-Y",
            PrincipalEntity::XzPlane,
            [1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0],
            true,
        ),
    ];
    for (name, plane, x, y, x_along_u) in planes {
        let (report, decoded) = write(&dimensioned(plane, x, y));
        let kinds = bound_kinds(&decoded);
        let (across, up) = if x_along_u {
            ("horizontal_distance", "vertical_distance")
        } else {
            ("vertical_distance", "horizontal_distance")
        };
        for (parameter, kind) in [
            ("Side", "distance_loci"),
            ("Gap", "distance"),
            ("Across", across),
            ("Up", up),
            ("Hole", "diameter"),
            ("Bend", "radius"),
            ("Tilt", "angle"),
        ] {
            assert_eq!(
                kinds.get(parameter),
                Some(&BTreeSet::from([kind])),
                "{name} {parameter}: {kinds:#?}"
            );
        }
        let omitted = omitted(&report);
        for (constraint, _) in DIMENSIONS {
            assert!(
                !omitted.contains(constraint_id(SKETCH, constraint).as_str()),
                "{name}: {omitted}"
            );
        }
    }
}

fn sectors(ir: &CadIr) -> Vec<Option<AngleSector>> {
    ir.design
        .sketch_constraints
        .iter()
        .filter_map(|constraint| match &constraint.relation {
            SketchRelation::Angle { sector, .. } => Some(sector.clone()),
            _ => None,
        })
        .collect()
}

/// The fixture on `plane` whose `tilt` states `sector`.
fn with_sector((plane, x, y): (PrincipalEntity, [f64; 3], [f64; 3]), stated: AngleSector) -> CadIr {
    let mut ir = dimensioned(plane, x, y);
    let SketchRelation::Angle { sector, .. } = tilt_relation(&mut ir) else {
        panic!("the tilt angle");
    };
    *sector = Some(stated);
    ir
}

/// The relation of the `tilt` dimension of the fixture.
fn tilt_relation(ir: &mut CadIr) -> &mut SketchRelation<Planar> {
    let tilt = constraint_id(SKETCH, "tilt");
    ir.design
        .sketch_constraints
        .iter_mut()
        .find(|constraint| constraint.id == tilt)
        .map(|constraint| &mut constraint.relation)
        .expect("the tilt dimension")
}

/// Bind the `tilt` angle of the fixture to `stated`.
fn set_tilt(ir: &mut CadIr, stated: Dimension<Angle>) {
    let SketchRelation::Angle { value, .. } = tilt_relation(ir) else {
        panic!("the tilt angle");
    };
    *value = stated;
}

#[test]
fn a_directed_angle_of_at_most_a_half_turn_is_written_with_its_sector() {
    let xy = (PrincipalEntity::XyPlane, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let counter_clockwise = AngleSector::Directed {
        second_reversed: false,
        clockwise: false,
    };
    let (report, decoded) = write(&with_sector(xy, counter_clockwise.clone()));
    assert_eq!(sectors(&decoded), [Some(counter_clockwise)]);
    let tilt = constraint_id(SKETCH, "tilt");
    assert!(!omitted(&report).contains(tilt.as_str()));
    let supplement = AngleSector::Directed {
        second_reversed: true,
        clockwise: true,
    };
    let mut ir = with_sector(xy, supplement.clone());
    set_tilt(
        &mut ir,
        Dimension::Literal(Angle::new(std::f64::consts::PI - TILT).expect("an angle")),
    );
    let (report, decoded) = write(&ir);
    assert_eq!(sectors(&decoded), [Some(supplement)]);
    assert!(!omitted(&report).contains(tilt.as_str()));
    for (second_reversed, clockwise) in [(false, true), (true, true), (true, false)] {
        let (report, _) = write(&with_sector(
            xy,
            AngleSector::Directed {
                second_reversed,
                clockwise,
            },
        ));
        assert!(
            omitted(&report).contains(tilt.as_str()),
            "{second_reversed} {clockwise}"
        );
    }
}

#[test]
fn the_arc_point_and_the_text_lie_between_the_rays_of_the_quadrant() {
    use std::f64::consts::PI;
    let xy = (PrincipalEntity::XyPlane, [1.0, 0.0, 0.0], [0.0, 1.0, 0.0]);
    let mut supplement = with_sector(
        xy,
        AngleSector::Directed {
            second_reversed: true,
            clockwise: true,
        },
    );
    set_tilt(
        &mut supplement,
        Dimension::Literal(Angle::new(PI - TILT).expect("an angle")),
    );
    for (ir, quadrant, first_sign, value) in
        [(on_xy(), 0, 1.0, TILT), (supplement, 1, -1.0, PI - TILT)]
    {
        let (_, _, bytes) = write_bytes(&ir);
        let frame = written_frames(&segment(&bytes, "FusionDesignSegmentType1"))
            .into_iter()
            .find(|frame| frame.mask == 0x8000)
            .expect("the angular frame");
        let stored = &frame.measurement;
        assert_eq!(u32_at(stored, 8), quadrant);
        let point = |at: usize| [f64_at(stored, at), f64_at(stored, at + 8)];
        let less = |a: [f64; 2], b: [f64; 2]| [a[0] - b[0], a[1] - b[1]];
        let between = |a: [f64; 2], b: [f64; 2]| {
            (a[0] * b[1] - a[1] * b[0])
                .atan2(a[0] * b[0] + a[1] * b[1])
                .abs()
        };
        let first = less(point(18), point(42)).map(|component| first_sign * component);
        let second = less(point(66), point(90));
        // The tilted line starts where the two carriers meet.
        let vertex = point(90);
        for at in [point(114), frame.text_position] {
            let arm = less(at, vertex);
            assert!((arm[0].hypot(arm[1]) - f64_at(stored, 138)).abs() <= TOLERANCE);
            assert!((between(first, arm) - value / 2.0).abs() <= TOLERANCE);
            assert!((between(second, arm) - value / 2.0).abs() <= TOLERANCE);
        }
    }
}

#[test]
fn a_dimension_parameter_is_owned_by_its_sketch() {
    let (_, decoded) = write(&on_xy());
    let sketch = decoded
        .design
        .features
        .iter()
        .find(|feature| {
            matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Sketch(_)
            )
        })
        .expect("the decoded sketch");
    for (_, name) in DIMENSIONS {
        let parameter = decoded
            .design
            .parameters
            .iter()
            .find(|parameter| parameter.name.as_ref().is_some_and(|n| n.as_str() == name))
            .unwrap_or_else(|| panic!("{name}: {:#?}", decoded.design.parameters));
        assert_eq!(
            parameter.owner,
            Some(ParameterOwner::Feature(sketch.id.clone())),
            "{name}"
        );
    }
    let hole = decoded
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Hole")
        })
        .expect("Hole");
    assert_eq!(hole.display, None);
    assert!(decoded.design.sketch_constraints.iter().any(|constraint| matches!(&constraint.relation,
        SketchRelation::Radial { measure: RadialMeasure::Diameter, value: Dimension::Parameter(parameter), .. } if parameter == &hole.id)));
    assert_cadir_carries_parameter_field(&decoded, hole.id.as_str(), "display");
    let tilt = decoded
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Tilt")
        })
        .expect("Tilt");
    assert!(
        matches!(&tilt.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(angle)) if (angle.get() - TILT).abs() <= TOLERANCE),
        "{tilt:#?}"
    );
    assert!(decoded.design.parameters.iter().any(|parameter| parameter
        .name
        .as_ref()
        .is_some_and(|name| name.as_str() == "Width")
        && parameter.owner.is_none()));
}

struct WrittenFrame {
    mask: u64,
    prefix: String,
    text: String,
    measurement: Vec<u8>,
    /// The text position in the sketch, in centimetres.
    text_position: [f64; 2],
    /// The text frame's style byte and four style values.
    style: (u8, [f32; 4]),
}

fn utf16(bytes: &[u8], at: &mut usize) -> String {
    let (text, end) = utf16_at(bytes, *at);
    *at = end;
    text
}

fn f64_at(bytes: &[u8], at: usize) -> f64 {
    f64::from_le_bytes(bytes[at..at + 8].try_into().expect("eight bytes"))
}

/// Every dimension frame: the measurement of its type (f3d.md §3.1: 129
/// bytes linear, 153 radial or diameter, 146 angular), the 91-byte text
/// frame, the prefix, the text, and the kind block (52 bytes linear, else
/// 32) whose last eight bytes are the mask.
fn written_frames(design: &Segment) -> Vec<WrittenFrame> {
    let mut frames = Vec::new();
    for (prefix, measurement, kind) in [
        ("8C780195", 129, 52),
        ("6EEAFDE5", 146, 32),
        ("664AD49F", 153, 32),
        ("8EDAC24D", 153, 32),
    ] {
        for index in records_of(design, prefix) {
            let bytes = design.record(index);
            let operands = usize::try_from(u32_at(bytes, 20)).expect("count");
            let mut at = 24 + 15 * operands;
            assert_eq!(bytes[at], 0, "record {index}: no property block");
            at += 1;
            let measured = bytes[at..at + measurement].to_vec();
            at += measurement;
            let style = (
                bytes[at],
                [0, 1, 2, 3].map(|value| {
                    let from = at + 1 + 4 * value;
                    f32::from_le_bytes(bytes[from..from + 4].try_into().expect("four bytes"))
                }),
            );
            at += 91;
            let prefix = utf16(bytes, &mut at);
            let text = utf16(bytes, &mut at);
            frames.push(WrittenFrame {
                mask: u64_at(bytes, at + kind - 8),
                text_position: [f64_at(bytes, at), f64_at(bytes, at + 8)],
                prefix,
                text,
                measurement: measured,
                style,
            });
        }
    }
    frames
}

#[test]
fn a_frame_stores_its_text_and_prefix() {
    let (_, decoded, bytes) = write_bytes(&on_xy());
    let design = segment(&bytes, "FusionDesignSegmentType1");
    let frames = written_frames(&design);
    let masks = frames
        .iter()
        .map(|frame| frame.mask)
        .collect::<BTreeSet<_>>();
    assert_eq!(
        masks,
        BTreeSet::from([0x4000, 0x40_0000, 0x80_0000, 0x1_0000, 0x2_0000, 0x8000])
    );
    let native = super::f3d_native(&decoded);
    let expressions = native
        .design_parameters
        .iter()
        .map(cadmpeg_f3d_native::records::parameters::DesignParameter::expression)
        .collect::<BTreeSet<_>>();
    for frame in &frames {
        assert!(
            expressions.contains(frame.text.as_str()),
            "{} among {expressions:?}",
            frame.text
        );
        let expected = match frame.mask {
            0x1_0000 => "\u{d8}",
            0x2_0000 => "R",
            _ => "",
        };
        assert_eq!(frame.prefix, expected, "mask {:#x}", frame.mask);
    }
    let aligned = frames
        .iter()
        .filter(|frame| frame.mask == 0x4000)
        .map(|frame| f64_at(&frame.measurement, 97))
        .collect::<Vec<_>>();
    assert_eq!(aligned.len(), 2);
    for expected in [diagonal() / 10.0, 2.0] {
        assert!(
            aligned
                .iter()
                .any(|value| (value - expected).abs() <= TOLERANCE),
            "{aligned:?}"
        );
    }
    let radius = |mask| {
        frames
            .iter()
            .find(|frame| frame.mask == mask)
            .map(|frame| f64_at(&frame.measurement, 145))
            .expect("a radial frame")
    };
    assert!((radius(0x1_0000) - 0.4).abs() <= TOLERANCE);
    assert!((radius(0x2_0000) - 0.3).abs() <= TOLERANCE);
    let angle = frames
        .iter()
        .find(|frame| frame.mask == 0x8000)
        .map(|frame| f64_at(&frame.measurement, 0))
        .expect("the angular frame");
    assert!((angle - TILT).abs() <= TOLERANCE, "{angle}");
}

#[test]
fn a_referenced_parameter_stays_a_user_parameter() {
    let mut ir = on_xy();
    ir.design.parameters.push(parameter(
        "twice",
        "Twice",
        neutral(Node::mul(
            reference("gap"),
            MulOp::Multiply,
            number(2.0, None),
        )),
        Some(40.0),
    ));
    let operand = |name: &str| {
        cadmpeg_ir::design::ops::sketch::Operand::Entity(super::sketch::entity_id(SKETCH, name))
    };
    ir.design
        .sketch_constraints
        .push(cadmpeg_ir::design::ops::sketch::SketchConstraint {
            id: constraint_id(SKETCH, "twice"),
            sketch: super::sketch::sketch_id(SKETCH),
            relation: SketchRelation::Distance {
                a: operand("l2"),
                b: operand("l4"),
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: bound("twice"),
            },
            name: None,
            active: None,
            native_options: cadmpeg_ir::design::options::NativeOptions::new(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
            native_ref: None,
        });
    let (_, decoded, bytes) = write_bytes(&ir);
    let gap = decoded
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Gap")
        })
        .expect("Gap");
    assert!(gap.owner.is_none(), "{gap:#?}");
    let kinds = bound_kinds(&decoded);
    for name in ["d2", "Twice"] {
        assert_eq!(
            kinds.get(name),
            Some(&BTreeSet::from(["distance"])),
            "{name}: {kinds:#?}"
        );
    }
    let native = super::f3d_native(&decoded);
    let owned = native
        .design_parameters
        .iter()
        .find(|parameter| parameter.name() == "d2")
        .expect("d2");
    assert_eq!(owned.expression(), "Gap");
    let frames = written_frames(&segment(&bytes, "FusionDesignSegmentType1"));
    let formula = frames
        .iter()
        .filter(|frame| frame.prefix == "fx: ")
        .map(|frame| frame.text.as_str())
        .collect::<BTreeSet<_>>();
    assert!(formula.contains("Gap"), "{formula:?}");
    assert_eq!(formula.len(), 2, "{formula:?}");
}

#[test]
fn a_dimension_that_disagrees_with_its_geometry_is_omitted() {
    let mut ir = on_xy();
    let side = ir
        .design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == parameter_id("side"))
        .expect("Side");
    *side = length("side", "Side", diagonal() + 1.0);
    let (report, decoded) = write(&ir);
    let omitted = omitted(&report);
    assert!(
        omitted.contains(&format!(
            "{}: its value disagrees with its written geometry",
            constraint_id(SKETCH, "side")
        )),
        "{omitted}"
    );
    let side = decoded
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Side")
        })
        .expect("Side");
    assert!(side.owner.is_none());
    assert_eq!(decoded.design.sketches.len(), 1);
    assert!(bound_kinds(&decoded).contains_key("Gap"));
}

fn driving(decoded: &CadIr) -> BTreeMap<String, Option<bool>> {
    decoded
        .design
        .sketch_constraints
        .iter()
        .filter_map(|constraint| {
            let (_, id) = binding(decoded, &constraint.relation)?;
            let parameter = decoded
                .design
                .parameters
                .iter()
                .find(|parameter| &parameter.id == id)?;
            let name = parameter.name.as_ref()?.as_str().to_owned();
            Some((
                name,
                matches!(parameter.definition, ParameterDefinition::Driven).then_some(false),
            ))
        })
        .collect()
}

/// The ten-byte expression trailer of each written dimension parameter, by
/// the parameter's name, read in the eleven-byte discriminated form of the
/// parameter type's version 8 (f3d.md §3.1).
fn dimension_trailers(design: &Segment) -> BTreeMap<String, Vec<u8>> {
    let mut trailers = BTreeMap::new();
    for index in records_of(design, "7A6A3D31") {
        let bytes = design.record(index);
        let mut at = 27;
        utf16(bytes, &mut at);
        at += 4;
        at += if bytes[at] == 1 { 11 } else { 1 };
        utf16(bytes, &mut at);
        let trailer = bytes[at..at + 10].to_vec();
        at += 10;
        if !utf16(bytes, &mut at).contains("Dimension") {
            continue;
        }
        at += 4;
        utf16(bytes, &mut at);
        trailers.insert(utf16(bytes, &mut at), trailer);
    }
    trailers
}

fn parameter_mut<'a>(ir: &'a mut CadIr, key: &str) -> &'a mut DesignParameter {
    ir.design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == parameter_id(key))
        .expect("the parameter")
}

fn add_gap_dimension(ir: &mut CadIr, key: &str, bound_to: &str) {
    let operand = |name: &str| {
        cadmpeg_ir::design::ops::sketch::Operand::Entity(super::sketch::entity_id(SKETCH, name))
    };
    ir.design
        .sketch_constraints
        .push(cadmpeg_ir::design::ops::sketch::SketchConstraint {
            id: constraint_id(SKETCH, key),
            sketch: super::sketch::sketch_id(SKETCH),
            relation: SketchRelation::Distance {
                a: operand("l1"),
                b: operand("l3"),
                along: Some(DistanceAxis::Aligned),
                doubled: None,
                value: bound(bound_to),
            },
            name: None,
            active: None,
            native_options: cadmpeg_ir::design::options::NativeOptions::new(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
            native_ref: None,
        });
}

fn drive(ir: &mut CadIr, key: &str) {
    ir.design
        .parameters
        .iter_mut()
        .find(|parameter| parameter.id == parameter_id(key))
        .expect("the parameter")
        .definition = ParameterDefinition::Driven;
}

#[test]
fn driven_and_driving_dimensions_read_back_with_their_state() {
    let mut ir = on_xy();
    drive(&mut ir, "gap");
    drive(&mut ir, "hole");
    let (report, decoded, bytes) = write_bytes(&ir);
    let omitted = omitted(&report);
    for (constraint, _) in DIMENSIONS {
        assert!(
            !omitted.contains(constraint_id(SKETCH, constraint).as_str()),
            "{omitted}"
        );
    }
    assert!(
        loss(
            &report,
            &F3dLossCode::WriterParameterOmitted.kind().to_string()
        )
        .is_empty(),
        "{:#?}",
        report.losses
    );
    let states = driving(&decoded);
    for (_, name) in DIMENSIONS {
        let expected = matches!(name, "Gap" | "Hole").then_some(false);
        assert_eq!(states.get(name), Some(&expected), "{name}: {states:#?}");
    }
    for (name, millimetres) in [("Gap", 20.0), ("Hole", 8.0)] {
        let native = super::f3d_native(&decoded);
        let parameter = native
            .design_parameters
            .iter()
            .find(|parameter| parameter.name() == name)
            .unwrap_or_else(|| panic!("{name}"));
        assert_eq!(
            Some(parameter.expression()),
            super::super::expression::quantity_literal(millimetres, Some(UnitSymbol::Mm))
                .as_deref(),
            "{name}"
        );
    }
    let frames = written_frames(&segment(&bytes, "FusionDesignSegmentType1"));
    let driven = frames
        .iter()
        .filter(|frame| frame.style.0 == 1)
        .map(|frame| (frame.mask, frame.prefix.as_str(), frame.text.as_str()))
        .collect::<BTreeSet<_>>();
    assert_eq!(
        driven,
        BTreeSet::from([(0x4000, "", "20.00 mm"), (0x1_0000, "\u{d8}", "8.00 mm")])
    );
    for frame in &frames {
        let values = if frame.style.0 == 1 {
            [0.25, 0.25, 0.25, 1.0]
        } else {
            [0.0, 0.0, 0.0, 1.0]
        };
        assert_eq!(frame.style.1, values, "mask {:#x}", frame.mask);
    }
    assert_eq!(frames.len(), DIMENSIONS.len());
    let trailers = dimension_trailers(&segment(&bytes, "FusionDesignSegmentType1"));
    for (_, name) in DIMENSIONS {
        let mut expected = vec![0; 10];
        expected[6] = u8::from(matches!(name, "Gap" | "Hole"));
        assert_eq!(trailers.get(name), Some(&expected), "{name}");
    }
}

#[test]
fn a_driven_parameter_shared_by_two_dimensions_is_written_with_the_first() {
    let mut ir = on_xy();
    drive(&mut ir, "gap");
    add_gap_dimension(&mut ir, "gap_again", "gap");
    let (report, decoded) = write(&ir);
    let omitted = omitted(&report);
    assert!(
        omitted.contains(&format!(
            "{}: an earlier dimension owns its driven parameter",
            constraint_id(SKETCH, "gap_again")
        )),
        "{omitted}"
    );
    assert!(
        !omitted.contains(&format!("{}:", constraint_id(SKETCH, "gap"))),
        "{omitted}"
    );
    assert_eq!(driving(&decoded).get("Gap"), Some(&Some(false)));
}

#[test]
fn a_driven_parameter_keeps_the_literal_its_source_record_stores() {
    use cadmpeg_ir::design::options::NativeOption;
    let literal = || {
        NativeOption::Text(Dimension::Literal(
            cadmpeg_core::text::NonBlankString::new("21 mm".to_owned()).expect("nonblank"),
        ))
    };
    let mut ir = on_xy();
    drive(&mut ir, "gap");
    parameter_mut(&mut ir, "gap")
        .source_settings
        .insert(cadmpeg_ir::codec_name!("f3d:literal"), literal());
    let (_, decoded, bytes) = write_bytes(&ir);
    let native = super::f3d_native(&decoded);
    let gap = native
        .design_parameters
        .iter()
        .find(|parameter| parameter.name() == "Gap")
        .expect("Gap");
    assert_eq!(gap.expression(), "21 mm");
    assert!(
        (gap.evaluated_value().get() * 10.0 - 21.0).abs() < TOLERANCE,
        "{:?}",
        gap.evaluated_value()
    );
    let frames = written_frames(&segment(&bytes, "FusionDesignSegmentType1"));
    let driven = frames
        .iter()
        .filter(|frame| frame.style.0 == 1)
        .collect::<Vec<_>>();
    let [frame] = driven.as_slice() else {
        panic!("one driven frame")
    };
    assert_eq!(frame.text, "20.00 mm");
    assert!((f64_at(&frame.measurement, 97) - 2.0).abs() < TOLERANCE);
    let gap = decoded
        .design
        .parameters
        .iter()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("Gap")
        })
        .expect("Gap in the design");
    assert!(matches!(gap.definition, ParameterDefinition::Driven));
    assert!(
        matches!(gap.value, Some(cadmpeg_ir::design::parameter::ParameterValue::Number(value))
            if (value.get() - 20.0).abs() < TOLERANCE),
        "{:?}",
        gap.value
    );
    assert_eq!(
        gap.source_settings
            .get(crate::design_v11::parameters::LITERAL)
            .cloned(),
        Some(literal())
    );
    assert_cadir_carries_parameter_field(&decoded, gap.id.as_str(), "value");
}

fn assert_cadir_carries_parameter_field(decoded: &CadIr, id: &str, field: &str) {
    use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};
    let mut bytes = Vec::new();
    CadirEncoder
        .plan(EncodeInput::new(decoded, None))
        .expect("CADIR write plan")
        .write_to(&mut bytes)
        .expect("CADIR write");
    let read =
        CadIr::from_json(std::str::from_utf8(&bytes).expect("CADIR UTF-8")).expect("CADIR read");
    let original = decoded
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == id)
        .expect("parameter");
    let carried = read
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id.as_str() == id)
        .expect("written parameter");
    match field {
        "value" => {
            assert_eq!(carried.value, original.value);
            assert_eq!(carried.source_settings, original.source_settings);
        }
        "display" => {
            let diameter = |ir: &CadIr| {
                ir.design.sketch_constraints.iter().any(|constraint| matches!(&constraint.relation,
                SketchRelation::Radial { measure: RadialMeasure::Diameter, value: Dimension::Parameter(parameter), .. } if parameter.as_str() == id))
            };
            assert!(diameter(decoded) && diameter(&read));
        }
        _ => panic!("unexpected field {field}"),
    }
}

#[test]
fn a_failure_in_one_dimension_drops_that_dimension_alone() {
    let gap = constraint_id(SKETCH, "gap");
    let _failing = super::fail_records([gap.as_str()]);
    let (report, decoded) = write(&on_xy());
    assert_eq!(decoded.design.sketches.len(), 1);
    let bound = bound_kinds(&decoded);
    for (_, name) in DIMENSIONS {
        assert_eq!(
            bound.contains_key(name),
            name != "Gap",
            "{name}: {bound:#?}"
        );
    }
    let omitted = omitted(&report);
    assert!(
        omitted.contains(&format!(
            "without {gap}: the writer cannot write its records (not implemented yet: a test failure of the records of {gap})"
        )),
        "{omitted}"
    );
    for (constraint, _) in DIMENSIONS
        .iter()
        .filter(|(constraint, _)| *constraint != "gap")
    {
        assert!(
            !omitted.contains(constraint_id(SKETCH, constraint).as_str()),
            "{omitted}"
        );
    }
    assert!(decoded.design.parameters.iter().any(|parameter| parameter
        .name
        .as_ref()
        .is_some_and(|name| name.as_str() == "Gap")
        && parameter.owner.is_none()));
}

#[test]
fn a_driven_parameter_patch_retains_the_dimension_measurement() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::design::parameter::ParameterValue as DesignValue;
    use cadmpeg_ir::scalar::FiniteReal;

    let mut source = on_xy();
    drive(&mut source, "gap");
    let (_, _, original_bytes) = write_bytes(&source);
    let decode = |bytes: Vec<u8>| {
        crate::F3dCodec
            .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
            .unwrap()
    };
    let original = decode(original_bytes);
    let mut requested = CadIr::from_json(&original.ir().to_canonical_json().unwrap()).unwrap();
    let gap = requested
        .design
        .parameters
        .iter_mut()
        .find(|parameter| {
            parameter
                .name
                .as_ref()
                .is_some_and(|name| name.as_str() == "Gap")
        })
        .unwrap();
    assert!(matches!(gap.definition, ParameterDefinition::Driven));
    assert_eq!(
        gap.value,
        Some(DesignValue::Number(FiniteReal::new(20.0).unwrap()))
    );
    gap.value = Some(DesignValue::Number(FiniteReal::new(21.0).unwrap()));
    let id = gap.id.clone();
    let (report, bytes) = crate::test_support::configuration_table::written_on(
        &requested,
        Some(original.source_fidelity()),
        &["patched"],
    );
    let output = decode(bytes);
    let gap = output
        .ir()
        .design
        .parameters
        .iter()
        .find(|parameter| parameter.id == id)
        .unwrap();
    assert!(matches!(gap.definition, ParameterDefinition::Driven));
    assert_eq!(
        gap.value,
        Some(DesignValue::Number(FiniteReal::new(20.0).unwrap()))
    );
    let native = crate::test_support::native_fixture::f3d_native(output.ir());
    let record = native
        .design_parameters
        .iter()
        .find(|record| crate::record_ids::neutral_parameter_id(record) == id)
        .unwrap();
    assert_eq!(record.evaluated_value().get(), 2.1);
    let charges = loss(&report, "export/value.unwritable");
    assert!(
        charges.iter().any(|loss| loss.contains(id.as_str())),
        "{:#?}",
        report.losses
    );
}
