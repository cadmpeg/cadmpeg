// SPDX-License-Identifier: Apache-2.0
//! The freedom that the constraints of an assembly leave to each occurrence.
//!
//! No record of an `.AD_ASM` file states the remaining freedom of a part, and
//! the decoder states none. The tests compute it from the decoded joints and
//! compare it with the state that the file stores: an anchored inclusion has no
//! freedom, and an inclusion that no constraint holds has all six.
//!
//! A small motion of an occurrence is a turn `w` and a shift `v`: a point `p`
//! moves by `v + w x p`, a direction `d` by `w x d`. Each joint gives linear
//! conditions on the motions of its two occurrences, and the freedom is the
//! dimension of the motions that all conditions admit.

use std::collections::BTreeMap;

use cadmpeg_ir::design::construction::InputReference;
use cadmpeg_ir::design::container::Container;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::shared::{Joint, JointConnector, JointKind};
use cadmpeg_ir::design::refs::{EntityRef, Member};
use cadmpeg_ir::design::selection::{OrderedSelection, PickContext, PickTarget, Picks, StepRef};
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::array::cross;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::CadIr;

use super::assembly::{
    decode_with, root_scope, Files, ASM_ROTATED, ASM_TWO, M01A, M02A, M02B, M03A, M03B, M04A, M04B,
    M05A,
};

/// A row whose largest entry is below this share of its first largest entry
/// states nothing that the rows before it do not state.
const RANK_TOLERANCE: f64 = 1.0e-6;

type Row = Vec<f64>;

/// The element of a connector in the frame of the assembly, and the
/// occurrence of the root definition that carries it.
struct Element {
    body: OccurrenceId,
    origin: [f64; 3],
    direction: [f64; 3],
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn apart(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [b[0] - a[0], b[1] - a[1], b[2] - a[2]]
}

/// Two unit directions that are normal to `z` and to each other.
fn across(z: [f64; 3]) -> [[f64; 3]; 2] {
    let reference = if z[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let x = cross(z, reference);
    let length = dot(x, x).sqrt();
    let x = x.map(|value| value / length);
    [x, cross(z, x)]
}

/// The element that `connector` names. A face is read from the geometry that
/// the name of the pick names in the design, a datum from its stated value.
fn element(ir: &CadIr, connector: &JointConnector) -> Element {
    let (selection, local) = match connector {
        JointConnector::Entity(selection) => (selection, None),
        JointConnector::Axis(axis) => {
            let value = axis.resolved.as_ref().expect("the value of the axis");
            (
                picks(axis.inputs[0].reference.as_ref()),
                Some((value.origin.get(), *value.direction.as_raw())),
            )
        }
        JointConnector::Plane(plane) => {
            let value = plane.resolved.as_ref().expect("the value of the plane");
            (
                picks(plane.inputs[0].reference.as_ref()),
                Some((value.origin.get(), *value.normal.as_raw())),
            )
        }
        other => panic!("a connector on picks, found {other:?}"),
    };
    let Picks::Named(members) = &selection.picks else {
        panic!("named picks");
    };
    let pick = &members.as_slice()[0];
    let (origin, direction) = local.unwrap_or_else(|| {
        let PickTarget::Entity(name) = &pick.target else {
            panic!("the name of a face, found {:?}", pick.target);
        };
        face(ir, name)
    });
    let Some(PickContext::Occurrence(path)) = &pick.context else {
        panic!("a pick in an occurrence");
    };
    let steps = path
        .0
        .iter()
        .map(|step| match &step.occurrence {
            StepRef::Occurrence(id) => id.clone(),
            other @ StepRef::Native(_) => panic!("an occurrence of the document, found {other:?}"),
        })
        .collect::<Vec<_>>();
    let placement = steps
        .iter()
        .map(|id| {
            ir.model
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id == *id)
                .and_then(|occurrence| occurrence.transform)
                .expect("a placed occurrence")
        })
        .reduce(|outer, inner| outer.compose(inner).unwrap())
        .expect("a step");
    let origin = placement.apply_point(origin).unwrap().get();
    let direction = placement.apply_vector(direction).unwrap().get();
    Element {
        body: steps[0].clone(),
        origin: [origin.x, origin.y, origin.z],
        direction: [direction.x, direction.y, direction.z],
    }
}

fn picks(reference: Option<&InputReference>) -> &OrderedSelection {
    match reference {
        Some(InputReference::Picks(selection)) => selection,
        other => panic!("a construction on a selection, found {other:?}"),
    }
}

/// The plane or the axis of the face that `name` names. The sense of a
/// direction does not change the freedom.
fn face(ir: &CadIr, name: &TopoName) -> (Point3, Vector3) {
    let found = ir
        .design
        .names
        .entries()
        .iter()
        .filter_map(|(entity, entry)| match entity {
            EntityRef::Face(id) if entry.name.as_ref() == Some(name) => Some(id),
            _ => None,
        })
        .collect::<Vec<_>>();
    let [id] = found.as_slice() else {
        panic!("one face of the name {name:?}, found {found:?}");
    };
    let face = ir
        .geometry
        .faces
        .iter()
        .find(|face| face.id == **id)
        .expect("the named face");
    let surface = ir
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == face.surface)
        .and_then(|surface| surface.geometry.solved())
        .expect("a solved surface");
    match surface {
        SolvedSurfaceGeometry::Plane(plane) => {
            (plane.origin().get(), *plane.frame().axis().as_raw())
        }
        SolvedSurfaceGeometry::Cylinder(cylinder) => {
            (cylinder.origin().get(), *cylinder.frame().axis().as_raw())
        }
        other => panic!("a plane or a cylinder, found {other:?}"),
    }
}

/// The conditions that `joint` puts on the motions of the occurrences, whose
/// six columns each start at the offset that `columns` states.
fn conditions(ir: &CadIr, joint: &Joint, columns: &BTreeMap<OccurrenceId, usize>) -> Vec<Row> {
    let [first, second] = &joint.connectors;
    let first = element(ir, first);
    let second = element(ir, second);
    let separation = apart(first.origin, second.origin);
    // The change of `a . b`, where `a` is a direction of the first occurrence
    // and `b` a direction of the second.
    let turned = |a: [f64; 3], b: [f64; 3]| {
        let mut row = vec![0.0; columns.len() * 6];
        put(&mut row, columns[&first.body], cross(a, b), [0.0; 3]);
        put(&mut row, columns[&second.body], cross(b, a), [0.0; 3]);
        row
    };
    // The change of `(origin2 - origin1) . a`, where `a` is a direction of the
    // first occurrence.
    let shifted = |a: [f64; 3]| {
        let mut row = vec![0.0; columns.len() * 6];
        let own = cross(a, separation);
        let lever = cross(first.origin, a);
        put(
            &mut row,
            columns[&first.body],
            [own[0] - lever[0], own[1] - lever[1], own[2] - lever[2]],
            a.map(|value| -value),
        );
        put(&mut row, columns[&second.body], cross(second.origin, a), a);
        row
    };
    let [x, y] = across(first.direction);
    match &joint.kind {
        JointKind::Coincident { .. } => vec![
            turned(x, second.direction),
            turned(y, second.direction),
            shifted(first.direction),
        ],
        JointKind::Concentric => vec![
            turned(x, second.direction),
            turned(y, second.direction),
            shifted(x),
            shifted(y),
        ],
        JointKind::Angle { .. } => vec![turned(first.direction, second.direction)],
        other => panic!("a joint of an Alibre mate, found {other:?}"),
    }
}

/// Adds the coefficients of the turn and of the shift of one occurrence.
fn put(row: &mut [f64], at: usize, turn: [f64; 3], shift: [f64; 3]) {
    for (value, added) in row[at..at + 6]
        .iter_mut()
        .zip(turn.into_iter().chain(shift))
    {
        *value += added;
    }
}

/// The number of independent conditions of `rows` on the columns that `free`
/// admits.
fn rank(rows: &[Row], free: impl Fn(usize) -> bool) -> usize {
    let mut rows = rows
        .iter()
        .map(|row| {
            row.iter()
                .enumerate()
                .filter(|(column, _)| free(*column))
                .map(|(_, value)| *value)
                .collect::<Row>()
        })
        .collect::<Vec<_>>();
    // Each row is scaled once, so that a row that the rows before it state is
    // small against 1 when they are taken from it.
    for row in &mut rows {
        let largest = row
            .iter()
            .fold(0.0_f64, |most, value| most.max(value.abs()));
        if largest > 0.0 {
            for value in row.iter_mut() {
                *value /= largest;
            }
        }
    }
    let mut found = 0;
    while let Some((at, column, pivot)) = rows
        .iter()
        .enumerate()
        .flat_map(|(at, row)| {
            row.iter()
                .enumerate()
                .map(move |(column, value)| (at, column, *value))
        })
        .max_by(|a, b| a.2.abs().total_cmp(&b.2.abs()))
        .filter(|(_, _, value)| value.abs() > RANK_TOLERANCE)
    {
        let taken = rows.swap_remove(at);
        for row in &mut rows {
            let factor = row[column] / pivot;
            for (value, stated) in row.iter_mut().zip(&taken) {
                *value -= factor * stated;
            }
        }
        found += 1;
    }
    found
}

/// The freedom that the joints and the grounding of the root scope leave to
/// each occurrence of the root definition, by occurrence name.
pub(super) fn remaining(ir: &CadIr) -> BTreeMap<String, usize> {
    let scope = root_scope(ir);
    let columns = scope
        .occurrences
        .keys()
        .enumerate()
        .map(|(at, id)| (id.clone(), at * 6))
        .collect::<BTreeMap<_, _>>();
    let held = scope
        .occurrences
        .iter()
        .filter(|(_, design)| design.grounded == Some(true))
        .map(|(id, _)| columns[id])
        .collect::<Vec<_>>();
    let own = scope
        .roots
        .iter()
        .filter_map(|root| ir.design.containers.iter().find(|row| row.id() == root))
        .flat_map(|container| match container {
            Container::Unordered { members, .. } => members.iter(),
            other @ (Container::Ordered { .. } | Container::Unstated { .. }) => {
                panic!("a group of joints, found {other:?}")
            }
        })
        .filter_map(|member| match member {
            Member::Feature(id) => ir.design.features.iter().find(|row| row.id == *id),
            Member::Container(_) => None,
        })
        .filter_map(|feature| match &feature.definition.operation {
            FeatureOperation::Joint(joint) => Some(&**joint),
            _ => None,
        });
    let rows = own
        .flat_map(|joint| conditions(ir, joint, &columns))
        .collect::<Vec<_>>();
    let ungrounded = |column: usize| !held.iter().any(|at| (*at..at + 6).contains(&column));
    let freedom = |free: &dyn Fn(usize) -> bool| {
        (0..columns.len() * 6)
            .filter(|column| free(*column))
            .count()
            - rank(&rows, free)
    };
    let all = freedom(&ungrounded);
    columns
        .iter()
        .map(|(id, at)| {
            // The motions left when this occurrence too is held are the ones
            // that do not move it.
            let others = freedom(&|column| ungrounded(column) && !(*at..at + 6).contains(&column));
            let name = ir
                .model
                .occurrences
                .iter()
                .find(|occurrence| occurrence.id == *id)
                .and_then(|occurrence| occurrence.name.clone())
                .expect("a named occurrence");
            (name, all - others)
        })
        .collect()
}

#[test]
fn the_constraints_leave_the_freedom_of_their_class() {
    for (bytes, file, expected) in [
        // A plane on a plane: two shifts and a turn.
        (M01A, "M01a", [("P01a<1>", 0), ("P01a<2>", 3)]),
        (M03A, "M03a", [("P01a<1>", 0), ("P01a<2>", 3)]),
        (M03B, "M03b", [("P01a<1>", 0), ("P01a<2>", 3)]),
        (M05A, "M05a", [("P01a<1>", 0), ("P01a<2>", 3)]),
        // An axis on an axis: a shift along it and a turn about it.
        (M02A, "M02a", [("P03a<1>", 0), ("P16a<1>", 2)]),
        // An insert holds the pin twice across its axis and leaves the turn.
        (M02B, "M02b", [("P03a<1>", 0), ("P16a<1>", 1)]),
        // An angle between two normals: one condition.
        (M04A, "M04a", [("P01a<1>", 0), ("P01a<2>", 5)]),
        (M04B, "M04b", [("P01a<1>", 0), ("P01a<2>", 5)]),
    ] {
        let result = decode_with(bytes, &Files::corpus());
        let expected = expected
            .into_iter()
            .map(|(name, freedom)| (name.to_owned(), freedom))
            .collect::<BTreeMap<_, _>>();
        assert_eq!(remaining(result.ir()), expected, "{file}");
    }
}

#[test]
fn an_assembly_without_a_constraint_holds_its_anchored_part_only() {
    for (bytes, file) in [(ASM_TWO, "asm_two"), (ASM_ROTATED, "asm_rotated")] {
        let result = decode_with(bytes, &Files::corpus());
        for (name, freedom) in remaining(result.ir()) {
            let expected = if name == "asm_box<1>" { 0 } else { 6 };
            assert_eq!(freedom, expected, "{file}: {name}");
        }
    }
}
