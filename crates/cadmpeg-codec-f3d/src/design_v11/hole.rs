// SPDX-License-Identifier: Apache-2.0
//! Holes in the v11 design layer (§6.4).

use std::collections::BTreeSet;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::construction::{
    kinds, Construction, ConstructionInput, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::ParameterId;
use cadmpeg_ir::design::ops::dressup::{
    Bore, Cone, DepthTo, Hole, HoleBottom, HoleHead, HolePositions, HoleShape, StandardSize,
};
use cadmpeg_ir::design::ops::shared::Limit;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions, Targets};
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{Picked, SetSelection, Witness};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::ids::FaceId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FiniteReal, Length};
use cadmpeg_ir::units::UnitVector3;
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};

use super::body::{input, names_bodies, Source, MM_PER_CM, TARGET_BODIES};
use super::pattern::has_role;
use super::{extrude, read, selections};
use crate::design::feature_project::hole::{
    hole_start_faces_only, start_face_form, HOLE_TAP_CLEARANCE, HOLE_TAP_SIMPLE,
};
use crate::design::feature_project::reverse_normal::{foreign_bodies, unverified_bodies};
use crate::history::body_closures::stable_ref;
use crate::loss::F3dLossCode;
use cadmpeg_f3d_native::records::dimensions::names_nothing;
use cadmpeg_f3d_native::records::feature::extrude::DesignExtrudeOperation;
use cadmpeg_f3d_native::records::feature::hole::{
    DesignHoleConstruction, DesignHoleScope, StartFaceEvidence, POINT_DATA_EDGE_CENTER,
};
use cadmpeg_f3d_native::records::feature::work_geometry::DesignWorkPointInputCarrier;
use cadmpeg_f3d_native::records::recipes::ConstructionRecipeKind;
use cadmpeg_f3d_native::records::topology::body_recipe::DesignBodyRecipeOperand;
use cadmpeg_f3d_native::records::topology::construction::DesignConstructionOperandGroup;
use cadmpeg_f3d_native::records::topology::extrude_selection::DesignOperandRole;

fn parameter(role: &str, quantity: Quantity, source: &Source<'_>) -> Option<ParameterId> {
    source
        .role(role, &ValueKind::Quantity(quantity))
        .map(|parameter| parameter.id.clone())
}

pub(super) fn hole(stored: &DesignHoleScope, source: &mut Source<'_>) -> Option<FeatureOperation> {
    let diameter = parameter("HoleDiameter", Quantity::LENGTH, source);
    let threaded = !source.read.threads(source.scope).is_empty();
    if stored.point.is_none() && stored.extent.is_none() && diameter.is_none() && !threaded {
        return None;
    }
    let mut native_options = NativeOptions::new();
    let control = stored
        .extent
        .as_ref()
        .and_then(|extent| extent.direction_control.as_ref())
        .map(|control| control.value);
    let direction = stored.point.as_ref().and_then(|point| {
        let [x, y, z] = match control {
            Some(control) => point.drilling_direction(control)?,
            None => point.direction.map(FiniteReal::get),
        };
        Some(Vector3::new(x, y, z))
    });
    let direction = match control {
        Some(_) => direction.and_then(UnitVector3::normalized),
        None => {
            if let Some(axis) = direction.and_then(FiniteVector3::new) {
                native_options.insert(
                    cadmpeg_ir::codec_name!("f3d:hole_axis"),
                    NativeOption::Vector(axis),
                );
            }
            None
        }
    };
    if direction.is_none() {
        source.unstated("the drilling direction");
    } else if control == Some(1)
        && stored
            .extent
            .as_ref()
            .is_some_and(|extent| extent.leading_word.is_none())
    {
        source.assume(
            F3dLossCode::HoleDirectionControlAssumed,
            "its direction control 1 is read as in the later type versions, as travel along the normal of its carrier (DR-471)",
        );
    }
    let shape = HoleShape::Bore(bore(stored, diameter, source));
    let extent = extent(stored, source);
    let stored_tap = stored
        .extent
        .as_ref()
        .and_then(|extent| extent.leading_word.as_ref())
        .map(|word| word.value);
    let tap = stored_tap.unwrap_or(HOLE_TAP_SIMPLE);
    let sized = matches!(tap, HOLE_TAP_SIMPLE | HOLE_TAP_CLEARANCE);
    if !sized && !threaded {
        source.unstated("the thread");
    }
    tap_type(tap, source);
    let names = stored
        .extent
        .as_ref()
        .and_then(|extent| extent.standard.as_ref());
    if names.is_some() && tap != HOLE_TAP_CLEARANCE {
        source.assume(
            F3dLossCode::HoleStandardSizingAssumed,
            "its sizes are read independently of its standard sizing names (DR-470)",
        );
    }
    let standard = names.filter(|_| sized).and_then(|names| {
        let named = |name: &str| NonBlankString::new(name);
        Some(StandardSize {
            standard: named(&names.standard)?,
            kind: named(&names.fastener),
            size: named(&names.size).map(Dimension::Literal),
            class: named(&names.fit),
        })
    });
    let sizing = names.is_some_and(|names| {
        [&names.fastener, &names.size, &names.fit]
            .iter()
            .any(|name| !name.trim().is_empty())
    });
    if sized && sizing && standard.is_none() {
        source.unstated("the standard size");
    }
    let mut hole = Hole {
        positions: positions(stored.point.as_ref(), source),
        start: start(stored.point.as_ref(), source),
        direction: direction.map(|direction| Construction::new(Vec::new(), Some(direction))),
        shape,
        extent,
        standard,
        thread: None,
        targets: Some(targets(source)),
        series: Vec::new(),
        native_options,
        source_settings: NativeOptions::new(),
    };
    super::thread::of_hole(&mut hole, source);
    let stated = match (stored_tap, &hole.thread) {
        (None, _) => true,
        (Some(tap), Some(_)) => tap == HOLE_TAP_TAPPED,
        (Some(_), None) => sized,
    };
    if !stated {
        hole.native_options.insert(
            cadmpeg_ir::codec_name!("f3d:hole_tap_type"),
            NativeOption::Integer(Dimension::Literal(i64::from(tap))),
        );
    }
    if tap == HOLE_TAP_TAPPED {
        tapped_bore(&hole, source);
    }
    Some(FeatureOperation::Hole(Box::new(hole)))
}

fn targets(source: &mut Source<'_>) -> Targets {
    let held = source.holds_bodies();
    source.targets(DesignExtrudeOperation::Cut, held, |source| {
        let (read, scope) = (source.read, source.scope);
        let types = read.index.design_types;
        let mut groups = read
            .groups(scope)
            .iter()
            .copied()
            .filter(|group| names_bodies(group.role()));
        let group = groups.next().filter(|group| {
            groups.next().is_none()
                && !group.members().is_empty()
                && foreign_bodies(scope, group, types).is_empty()
        });
        let unverified = group.map(|group| unverified_bodies(scope, group, types));
        if let Some(unverified) = unverified.filter(|unverified| !unverified.is_empty()) {
            source.assume(
                F3dLossCode::HoleParticipantBodyUnverified,
                format_args!(
                    "the participant group members {unverified:?} are read as whole bodies, and the type table registers no record for them"
                ),
            );
        }
        source.members(group, TARGET_BODIES)
    })
}

const HOLE_TAP_TAPPED: u32 = 2;

const HOLE_TAP_TAPER_TAPPED: u32 = 3;

fn tap_type(tap: u32, source: &mut Source<'_>) {
    match tap {
        HOLE_TAP_SIMPLE | HOLE_TAP_CLEARANCE | HOLE_TAP_TAPPED => {}
        HOLE_TAP_TAPER_TAPPED => source.assume(
            F3dLossCode::HoleTaperTappedBoreCylindrical,
            "the taper-tapped hole keeps a cylindrical bore of its stored HoleDiameter; Fusion models the tapered bore that its thread size gives",
        ),
        other => source.assume(
            F3dLossCode::HoleExtentLeadingWordAssumed,
            format_args!("its sizes are read independently of its tap type {other} (DR-106)"),
        ),
    }
}

fn tapped_bore(hole: &Hole, source: &mut Source<'_>) {
    if hole
        .thread
        .as_ref()
        .is_none_or(|thread| thread.minor_diameter.is_none())
    {
        source.assume(
            F3dLossCode::HoleTappedDiameterStored,
            "the tapped hole keeps its stored HoleDiameter; the minor diameter of its thread, which Fusion gives the bore, is unread",
        );
    }
}

fn positions(point: Option<&DesignHoleConstruction>, source: &mut Source<'_>) -> HolePositions {
    let sketch = point
        .filter(|point| point.placed_by_sketch_points())
        .and_then(|point| {
            point
                .locations
                .iter()
                .map(|location| {
                    let DesignWorkPointInputCarrier::SketchPoint { selection } =
                        location.vertex_input.as_ref()?.carrier()?
                    else {
                        return None;
                    };
                    let target = source.read.sketch_entity(&selection.point_native_id)?;
                    Some(read::named(target, location.record_index))
                })
                .collect::<Option<Vec<Picked>>>()
        })
        .and_then(|picks| selections::selection(picks).ok());
    if let Some(points) = sketch {
        return HolePositions::Points {
            points,
            centers: None,
        };
    }
    let placed = point
        .and_then(DesignHoleConstruction::entry_points)
        .and_then(|points| {
            points
                .into_iter()
                .map(|point| {
                    let [x, y, z] = point.map(|value| value.get() * MM_PER_CM);
                    Some(Construction::new(
                        Vec::new(),
                        Some(FinitePoint3::new(Point3::new(x, y, z))?),
                    ))
                })
                .collect::<Option<Vec<Construction<_>>>>()
        });
    let placed = placed.or_else(|| face_point(point?, source));
    let Some(mut placed) = placed else {
        return HolePositions::Points {
            points: source.unread("the positions"),
            centers: None,
        };
    };
    if point.is_some_and(DesignHoleConstruction::placed_by_sketch_points) {
        source.unstated("the sketch point of a position");
    }
    let references = references(source);
    match placed.as_mut_slice() {
        [entry] => {
            let places = edge_places(point, entry, source);
            entry.inputs = references;
            entry.inputs.extend(places);
        }
        _ if references.is_empty() => {}
        _ => source.unstated("the distances of a position"),
    }
    HolePositions::Placed(placed)
}

/// The entry point of a face-point Hole whose one point record lies on the
/// plane face that its sole input selects, away from the carrier position,
/// when the carrier direction is the normal of that face.
fn face_point(
    point: &DesignHoleConstruction,
    source: &Source<'_>,
) -> Option<Vec<Construction<kinds::Point>>> {
    let (location, face) = point.off_carrier_face_point()?;
    let plane = source.read.operand_face_plane(source.scope, face)?;
    let tolerances = source.read.tolerances;
    let [x, y, z] = location.position.map(|value| value.get() * MM_PER_CM);
    let entry = Point3::new(x, y, z);
    let normal = Vector3::from(plane.normal);
    let direction = Vector3::new(
        point.direction[0].get(),
        point.direction[1].get(),
        point.direction[2].get(),
    );
    let on_plane =
        entry.vector_from(plane.origin.get()).dot(normal).abs() <= tolerances.linear.get();
    let along_normal =
        direction.cross(normal).norm() <= tolerances.angular.get().sin() * direction.norm();
    if !(on_plane && along_normal) {
        return None;
    }
    let entry = if edge_distances(source) {
        offset_point(entry, normal, source)?
    } else {
        entry
    };
    Some(vec![Construction::new(
        Vec::new(),
        Some(FinitePoint3::new(entry)?),
    )])
}

/// Whether the Hole states any reference-edge distance: a role-`0x21` edge
/// group or a held `RefDim1` or `RefDim2` parameter.
fn edge_distances(source: &Source<'_>) -> bool {
    source
        .read
        .groups(source.scope)
        .iter()
        .any(|group| group.role() == DesignOperandRole::ROLE_0X21)
        || ["RefDim1", "RefDim2"]
            .iter()
            .any(|role| !source.held(role).is_empty())
}

/// Whether the witness of an edge from `start` along `along` shows a straight
/// edge: every curve it carries is a line, its direction and point lie along
/// the chord, and it carries a curve or a point.
fn straight(witness: &Witness, start: Point3, along: Vector3, linear: f64, angular: f64) -> bool {
    let lines = witness.curves.iter().all(|curve| match curve {
        InlineCurve::Line(_) => true,
        InlineCurve::Transformed { basis, .. } => matches!(**basis, InlineCurve::Line(_)),
        _ => false,
    });
    let direction = witness
        .direction
        .is_none_or(|direction| along.cross(Vector3::from(direction)).norm() <= angular);
    let point = witness
        .point
        .is_none_or(|point| point.get().vector_from(start).cross(along).norm() <= linear);
    let evidence = !witness.curves.is_empty() || witness.point.is_some();
    lines && direction && point && evidence
}

/// The point on the plane through `record` with normal `normal` that lies at
/// the two edge distances of the Hole, on the side of each edge that `record`
/// lies on. Each edge is shown straight by its witness and lies on that plane, the two edges are not
/// parallel, and `record` lies off both of them.
fn offset_point(record: Point3, normal: Vector3, source: &Source<'_>) -> Option<Point3> {
    let tolerances = source.read.tolerances;
    let (linear, angular) = (tolerances.linear.get(), tolerances.angular.get().sin());
    let groups = source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X21)
        .collect::<Vec<_>>();
    let [first, second] = groups.as_slice() else {
        return None;
    };
    let distance = |role: &str| match source
        .role(role, &ValueKind::Quantity(Quantity::LENGTH))?
        .value
    {
        Some(ParameterValue::Number(value)) => Some(value.get()),
        _ => None,
    };
    let origin = Point3::new(0.0, 0.0, 0.0);
    let offset = |group: &DesignConstructionOperandGroup, distance: f64| {
        let [member] = group.members() else {
            return None;
        };
        let witness = source.read.pick(source.scope, member.value).witness?;
        let [start, end] = witness.endpoints?.map(FinitePoint3::get);
        let along = end.vector_from(start).unit()?;
        let straight = straight(&witness, start, along, linear, angular);
        let on_plane = along.dot(normal).abs() <= angular
            && start.vector_from(record).dot(normal).abs() <= linear;
        let across = normal.cross(along).unit()?;
        let side = record.vector_from(start).dot(across);
        if !straight || !on_plane || side.abs() <= linear {
            return None;
        }
        let across = across.scale(side.signum());
        Some((across, start.vector_from(origin).dot(across) + distance))
    };
    let (first, first_at) = offset(first, distance("RefDim1")?)?;
    let (second, second_at) = offset(second, distance("RefDim2")?)?;
    let determinant = first.dot(second.cross(normal));
    if determinant.abs() <= angular {
        return None;
    }
    let plane_at = record.vector_from(origin).dot(normal);
    let solved = (second.cross(normal).scale(first_at)
        + normal.cross(first).scale(second_at)
        + first.cross(second).scale(plane_at))
    .scale(determinant.recip());
    Some(origin + solved)
}

fn edge_places(
    point: Option<&DesignHoleConstruction>,
    entry: &Construction<kinds::Point>,
    source: &mut Source<'_>,
) -> Vec<ConstructionInput> {
    const EDGE: &str = "the edge of a position";
    let locations = point.map_or(&[][..], |point| point.locations.as_slice());
    let edges = locations
        .iter()
        .filter_map(|location| Some((location.reference_type, location.edge.as_ref()?)));
    let mut inputs = Vec::new();
    for (reference_type, edge) in edges {
        let pick = source.read.pick(source.scope, edge.record_index);
        let ends = pick.witness.as_ref().and_then(|witness| witness.endpoints);
        let picks = source.selection(vec![pick], EDGE);
        if reference_type == POINT_DATA_EDGE_CENTER {
            inputs.push(input(picks, Some((Subject::Whole, Relation::Center))));
            continue;
        }
        let fraction = edge
            .fraction
            .map(|fraction| fraction.value)
            .filter(|fraction| (0.0..=1.0).contains(&fraction.get()));
        let Some(fraction) = fraction else {
            source.unstated("the place of a position on its edge");
            inputs.push(ConstructionInput::coincident(picks));
            continue;
        };
        let place = edge_place(fraction.get(), ends, entry.resolved, source);
        let assumed = match place {
            EdgePlace::FromStart => None,
            EdgePlace::FromEnd => Some(
                "measured from the end of the edge, because its position lies there and not at that place from the start",
            ),
            EdgePlace::Open => Some("a fraction of the length of the edge from its start"),
        };
        if let Some(reading) = assumed {
            source.assume(
                F3dLossCode::HoleEdgeFractionAssumed,
                format_args!(
                    "the stored place {} of its position on an edge is read as {reading} (DR-220)",
                    fraction.get()
                ),
            );
        }
        inputs.push(ConstructionInput {
            value: Some(ScalarDimension::Ratio(Dimension::Literal(fraction))),
            reversed: (place == EdgePlace::FromEnd).then_some(true),
            ..input(picks, Some((Subject::Whole, Relation::AtParameter)))
        });
    }
    inputs
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum EdgePlace {
    FromStart,
    FromEnd,
    Open,
}

fn edge_place(
    fraction: f64,
    ends: Option<[FinitePoint3; 2]>,
    entry: Option<FinitePoint3>,
    source: &Source<'_>,
) -> EdgePlace {
    let (Some([start, end]), Some(entry)) = (ends, entry) else {
        return if fraction == 0.0 || fraction == 1.0 {
            EdgePlace::FromStart
        } else {
            EdgePlace::Open
        };
    };
    let (start, end, entry) = (start.get(), end.get(), entry.get());
    let lies_from = |from: Point3, to: Point3| {
        from.translated(to.vector_from(from), fraction)
            .distance(entry)
            <= source.read.tolerances.linear.get()
    };
    if lies_from(start, end) {
        EdgePlace::FromStart
    } else if lies_from(end, start) {
        EdgePlace::FromEnd
    } else {
        EdgePlace::Open
    }
}

fn references(source: &mut Source<'_>) -> Vec<ConstructionInput> {
    let edges = source
        .read
        .groups(source.scope)
        .iter()
        .copied()
        .filter(|group| group.role() == DesignOperandRole::ROLE_0X21)
        .collect::<Vec<_>>();
    let distances = match (
        edges.len(),
        parameter("RefDim1", Quantity::LENGTH, source),
        parameter("RefDim2", Quantity::LENGTH, source),
    ) {
        (1, Some(first), None) => vec![first],
        (2, Some(first), Some(second)) => vec![first, second],
        _ => Vec::new(),
    };
    let held = ["RefDim1", "RefDim2"]
        .iter()
        .any(|role| !source.held(role).is_empty());
    if distances.is_empty() && (held || !edges.is_empty()) {
        source.unstated("the distances of a position");
    }
    edges
        .into_iter()
        .enumerate()
        .map(|(index, edge)| {
            let selection = source.members(Some(edge), "an edge of a position");
            match distances.get(index) {
                Some(distance) => ConstructionInput {
                    value: Some(ScalarDimension::Length(Dimension::Parameter(
                        distance.clone(),
                    ))),
                    ..input(selection, Some((Subject::Whole, Relation::Offset)))
                },
                None => input(selection, None),
            }
        })
        .collect()
}

fn start(point: Option<&DesignHoleConstruction>, source: &mut Source<'_>) -> Option<SetSelection> {
    let face = source
        .read
        .direct_faces(source.scope)
        .first()
        .map(|operand| operand.record_index());
    let plane = face
        .is_none()
        .then(|| point?.plane_selection.as_ref())
        .flatten()
        .and_then(|selection| source.read.selected_plane(source.scope, selection));
    if let Some(plane) = plane {
        return Some(source.selection(vec![plane], "the start face"));
    }
    let unproven_face = face.is_none_or(|record| {
        let pick = source.read.pick(source.scope, record);
        pick.witness.is_none()
            && pick.resolved.is_none()
            && source.read.hole_start_face(source.scope, record).is_none()
            && source
                .read
                .face(source.scope, record)
                .is_some_and(|operand| {
                    operand.resolved_face_slots.is_empty() && operand.resolved_active_face.is_none()
                })
    });
    let sketch_plane = unproven_face
        .then(|| point?.face_selection.as_ref())
        .flatten()
        .and_then(|selection| source.read.selected_sketch_plane(source.scope, selection));
    if let Some(plane) = sketch_plane {
        return Some(source.selection(vec![plane], "the start face"));
    }
    let record = face.or_else(|| Some(point?.face_selection.as_ref()?.record_index));
    match record {
        Some(record) => {
            first_start_face(source);
            let evidence = source
                .read
                .hole_start_face(source.scope, record)
                .map(|(_, evidence)| evidence);
            let note = match evidence {
                None | Some(StartFaceEvidence::Stated) => None,
                Some(StartFaceEvidence::Placement) => Some("its start face is the one plane face of its input state that holds its positions and faces against its drilling direction; its face selection has no resolved historical face, and its transition does not state the face"),
                Some(StartFaceEvidence::ReplacedFace) => Some("its start face is the one plane face of its input state that holds its positions, faces against its drilling direction, and is replaced by its transition with a face on the same surface; its face selection has no resolved historical face"),
            };
            if let Some(note) = note {
                source.assume(F3dLossCode::HoleStartFaceAssumed, note);
            }
            Some(source.records([record], "the start face"))
        }
        None if point.is_some_and(DesignHoleConstruction::placed_by_sketch_points) => None,
        None => Some(source.unread("the start face")),
    }
}

/// Charge the reading of the first direct face operand as the start face where
/// the operands do not have a form of start-face operands. The operand that
/// follows the role-0x5 body is no start-face operand, and a sole operand
/// leaves no choice.
fn first_start_face(source: &mut Source<'_>) {
    let follower = body_follower(source).map(|follower| follower.record);
    let faces = source.read.direct_faces(source.scope);
    let starts = faces
        .iter()
        .copied()
        .filter(|operand| Some(operand.record_index()) != follower)
        .collect::<Vec<_>>();
    let first_starts = faces.first().map(|operand| operand.record_index())
        == starts.first().map(|operand| operand.record_index());
    let known = start_face_form(source.scope, faces)
        || first_starts && (starts.len() < 2 || start_face_form(source.scope, &starts));
    let count = faces.len();
    if !known {
        source.assume(
            F3dLossCode::HoleStartFaceAssumed,
            format_args!(
                "its start face is the first of its {count} direct face operand(s), which do not have a known form of start-face operands"
            ),
        );
    }
}

const THREAD_ROLES: [&str; 2] = ["ThreadOffset", "ThreadDepth"];

const SIZE_ROLES: [&str; 9] = [
    "HoleDepth",
    "HoleDiameter",
    "TipAngle",
    "CBDiameter",
    "CBDepth",
    "CSDiameter",
    "CSAngle",
    "RefDim1",
    "RefDim2",
];

fn bore(stored: &DesignHoleScope, diameter: Option<ParameterId>, source: &mut Source<'_>) -> Bore {
    const EPS_FLAT_TIP: f64 = 1e-9;
    if diameter.is_none() && source.read.threads(source.scope).is_empty() {
        source.unstated("the diameter");
    }
    let [counterbore, depth, countersink] = ["CBDiameter", "CBDepth", "CSDiameter"]
        .map(|role| parameter(role, Quantity::LENGTH, source).map(Dimension::Parameter));
    let angle = parameter("CSAngle", Quantity::ANGLE, source).map(Dimension::Parameter);
    let hole_type = stored
        .extent
        .as_ref()
        .and_then(|extent| extent.hole_type.as_ref())
        .map(|hole_type| hole_type.value);
    let held = |roles: [&str; 2], source: &Source<'_>| {
        roles.iter().any(|role| !source.held(role).is_empty())
    };
    let bored = held(["CBDiameter", "CBDepth"], source);
    let sunk = held(["CSDiameter", "CSAngle"], source);
    let associated = match hole_type {
        Some(0) => !bored && !sunk,
        Some(1) => !sunk,
        Some(2) => !bored,
        _ => stored
            .extent
            .as_ref()
            .is_none_or(|extent| extent.leading_word.is_none()),
    };
    let repeated = SIZE_ROLES.iter().any(|role| source.held(role).len() > 1);
    let others = source.own_parameters().any(|parameter| {
        let thread = !source.is_listed_here(parameter)
            && THREAD_ROLES.iter().any(|role| has_role(parameter, role));
        !thread && !SIZE_ROLES.iter().any(|role| has_role(parameter, role))
    });
    if !associated || repeated || others {
        source.assume(
            F3dLossCode::HoleParametersIndependentAssumed,
            "its sizes are read by their roles; its entry type or its other parameters do not confirm them (DR-470)",
        );
    }
    let head = match (hole_type, bored, sunk) {
        (Some(0), ..) | (None, false, false) => Some(HoleHead::Plain),
        (Some(1), ..) | (None, true, false) => {
            if counterbore.is_none() || depth.is_none() {
                source.unstated("a size of the counterbore");
            }
            Some(HoleHead::Counterbore {
                diameter: counterbore,
                depth,
            })
        }
        (Some(2), ..) | (None, false, true) => {
            if countersink.is_none() || angle.is_none() {
                source.unstated("a size of the countersink");
            }
            Some(HoleHead::Countersink(Cone {
                diameter: countersink,
                depth: None,
                angle,
            }))
        }
        _ => {
            source.unstated("the head");
            None
        }
    };
    let bottom = source
        .role("TipAngle", &ValueKind::Quantity(Quantity::ANGLE))
        .and_then(|tip| {
            let Some(ParameterValue::Number(angle)) = &tip.value else {
                return None;
            };
            let flat = std::f64::consts::PI - angle.get();
            if flat.abs() <= EPS_FLAT_TIP {
                Some(HoleBottom::Flat)
            } else {
                (angle.get() > 0.0 && flat > 0.0).then(|| HoleBottom::DrillPoint {
                    angle: Some(Dimension::Parameter(tip.id.clone())),
                    depth_to: Some(DepthTo::Shoulder),
                })
            }
        });
    if bottom.is_none() {
        source.unstated("the bottom");
    }
    Bore {
        diameter: diameter.map(Dimension::Parameter),
        head,
        taper: None,
        bottom,
        near_chamfer: None,
        neck_chamfer: None,
        far_chamfer: None,
    }
}

fn extent(stored: &DesignHoleScope, source: &mut Source<'_>) -> Option<Limit<Length>> {
    let Some(extent) = &stored.extent else {
        source.unstated("the extent");
        return None;
    };
    let depth = parameter("HoleDepth", Quantity::LENGTH, source);
    let saved = extent.saved_non_distance_depth.is_some();
    Some(match (extent.extent_control, depth) {
        (Some(0), None) if saved => {
            const TARGET: &str = "the target of the extent";
            let group = source.group(DesignOperandRole::ROLE_0X5);
            match group.and_then(|group| extrude::travel_plane(group, TARGET, source)) {
                Some(plane) => Limit::ToPlane(plane),
                None => Limit::ToGeometry {
                    target: source.members(group, TARGET),
                    offset: None,
                    extend: None,
                    far: None,
                },
            }
        }
        (Some(0) | None, Some(depth)) => Limit::Amount(Dimension::Parameter(depth)),
        (Some(1), None) if saved && end_face(source) => Limit::ToGeometry {
            target: source.members(
                source.group(DesignOperandRole::ROLE_0X5),
                "the face of the extent",
            ),
            offset: None,
            extend: None,
            far: None,
        },
        (Some(1), depth) if saved != depth.is_some() && through_all(source) => Limit::ThroughAll,
        (Some(1), depth)
            if saved != depth.is_some()
                && sole_body(source, DesignOperandRole::ROLE_0X5).is_some() =>
        {
            source.assume(
                F3dLossCode::HoleThroughAllAssumed,
                "its face operands are not only start faces, and it is read as Through All because extent control 1 is a non-distance extent, its role-0x5 group holds one whole body, and Extents To stores control 0 and an end face (DR-470)",
            );
            Limit::ThroughAll
        }
        _ => {
            source.assume(
                F3dLossCode::HoleTerminationUnresolved,
                "its extent control, saved depth, HoleDepth and face operands do not establish its termination (DR-470)",
            );
            source.unread.push("the extent");
            Limit::Unread
        }
    })
}

fn end_face(source: &Source<'_>) -> bool {
    let Some(group) = source.group(DesignOperandRole::ROLE_0X5) else {
        return false;
    };
    let [member] = group.members() else {
        return false;
    };
    source.read.face(source.scope, member.value).is_some()
}

fn through_all(source: &mut Source<'_>) -> bool {
    let faces = source.read.index.face_operands;
    if hole_start_faces_only(source.scope, faces, None) == Some(true) {
        return true;
    }
    let Some(follower) = body_follower(source) else {
        return false;
    };
    if hole_start_faces_only(source.scope, faces, Some(follower.record)) != Some(true) {
        return false;
    }
    if follower.names_body {
        source.assume(
            F3dLossCode::HoleThroughAllBodyFaceAssumed,
            "the face operand after its role-0x5 body names a face of its role-0x4 body that its lanes do not identify, and is read as no start face and no extent face (DR-467)",
        );
    }
    true
}

struct BodyFollower {
    record: u32,
    names_body: bool,
}

fn body_follower(source: &Source<'_>) -> Option<BodyFollower> {
    let body = sole_body(source, DesignOperandRole::ROLE_0X5)?;
    let follower = source.read.face(source.scope, body.next_record_index())?;
    if follower.group_record_index().is_some()
        || follower.recipe_kind != ConstructionRecipeKind::BoundedFace
        || !names_nothing(&follower.recipe_references)
        || !follower.alternate_selector_candidate_faces.is_empty()
        || !follower.resolved_face_slots.is_empty()
        || follower.resolved_active_face.is_some()
        || !follower.first_reference_support_contexts.is_empty()
    {
        return None;
    }
    let record = follower.record_index();
    let lanes = [
        &follower.candidate_faces,
        &follower.unreferenced_candidate_faces,
        &follower.preceding_candidate_faces,
        &follower.changed_candidate_faces,
    ];
    if lanes.iter().all(|lane| lane.is_empty()) && follower.historical_support_contexts.is_empty() {
        return Some(BodyFollower {
            record,
            names_body: false,
        });
    }
    let references = sole_body(source, DesignOperandRole::BODIES_A)?.references();
    if references
        .iter()
        .any(|reference| reference.preceding_candidate_faces.is_empty())
    {
        return None;
    }
    let faces = references
        .iter()
        .flat_map(|reference| &reference.preceding_candidate_faces)
        .collect::<BTreeSet<_>>();
    let slots = faces
        .iter()
        .map(|face| stable_ref(face.as_str()))
        .collect::<Option<BTreeSet<_>>>()?;
    let named = |lane: &[FaceId]| lane.iter().collect::<BTreeSet<_>>() == faces;
    let within = |lane: &[FaceId]| lane.iter().all(|face| faces.contains(face));
    (faces.len() > 1
        && named(&follower.candidate_faces)
        && named(&follower.unreferenced_candidate_faces)
        && named(&follower.preceding_candidate_faces)
        && within(&follower.changed_candidate_faces)
        && follower.historical_support_contexts.iter().all(|context| {
            std::iter::once(&context.active_face_slot)
                .chain(&context.preceding_face_slots)
                .chain(&context.changed_preceding_face_slots)
                .all(|slot| slots.contains(slot))
        }))
    .then_some(BodyFollower {
        record,
        names_body: true,
    })
}

fn sole_body<'a>(
    source: &Source<'a>,
    role: DesignOperandRole,
) -> Option<&'a DesignBodyRecipeOperand> {
    let group = source.group(role)?;
    let [member] = group.members() else {
        return None;
    };
    source.read.body_recipe(source.scope, member.value)
}

#[cfg(test)]
pub(in crate::design_v11) mod tests;
