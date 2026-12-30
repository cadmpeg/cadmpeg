// SPDX-License-Identifier: Apache-2.0
//! The motion of a move or copy of bodies, from the transform block of its
//! object (`sldprt.md` §2).

use cadmpeg_ir::design::construction::{
    kinds, AxisValue, Construction, ConstructionInput, Relation,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::names::TopoName;
use cadmpeg_ir::design::ops::body::{BodyMate, TransformMode, TransformStep, Transformation};
use cadmpeg_ir::design::ops::shared::{Alignment, JointConnector, JointKind};
use cadmpeg_ir::design::selection::{PickTarget, Picked, Picks, PrincipalEntity, SetSelection};
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::scalar::UnitVector3;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::transform::Transform;

use super::picks;
use super::sizes::LENGTH;
use super::Reader;
use crate::carchive::reader::{BodyMotion, WalkedMate};
use crate::stored::{millimetres, NATIVE_TO_IR};

/// How far a stored transform can lie from the one that its angles and its
/// translation compose, in its rotation and in metres.
const EPS_MOTION: f64 = 1.0e-6;
/// How far a dimension of a move can lie from the distance that the block
/// stores, in millimetres.
const EPS_DISTANCE_MM: f64 = 1.0e-6;

type Rows = [[f64; 3]; 3];

/// The turns of a motion: a point of their axes, in metres, and the direction and
/// the angle of each.
struct Turns {
    center: [f64; 3],
    axes: Vec<(UnitVector3, f64)>,
}

/// The steps, the transform and the mode of the move or copy of `bodies` that `motion`
/// states.
pub(super) fn motion(
    reader: &mut Reader<'_>,
    motion: &BodyMotion,
    bodies: &SetSelection,
) -> (Transformation, TransformMode) {
    let resolved = transform(motion);
    let own = motion.angles.iter().any(|angle| angle.abs() > EPS_MOTION)
        || motion.delta_m.iter().any(|delta| *delta != 0.0);
    let at_rest = agree(&motion.rotation, &IDENTITY)
        && motion.shift_m.iter().all(|shift| shift.abs() <= EPS_MOTION);
    let steps = if !own && !at_rest {
        // The feature gives no motion of its own, so its mates place the bodies.
        vec![mates(reader, motion, bodies).map_or_else(
            || {
                reader.unread("the mates of a body move");
                TransformStep::Native(cadmpeg_core::nonblank_literal!("sldprt:move-body"))
            },
            |mates| TransformStep::Constrained { mates },
        )]
    } else if let Some(turns) = turns(motion) {
        let reference = motion.reference.as_ref().map(|reference| {
            let entity = reference.entity.as_ref();
            let entity = entity.and_then(|entity| reader.vertex_entity(entity, None));
            if entity.is_none() {
                reader.unread("the point or the line that a body move turns about");
            }
            (reference.line, entity)
        });
        let mut steps = Vec::new();
        for (direction, angle) in turns.axes {
            steps.push(turn(
                reader,
                reference.clone(),
                turns.center,
                direction,
                angle,
            ));
        }
        if steps.is_empty() || motion.delta_m.iter().any(|delta| *delta != 0.0) {
            steps.push(shift(reader, motion.delta_m));
        }
        steps
    } else {
        reader.out.body_move_angles.push(reader.feature.id.clone());
        resolved.map(TransformStep::Fixed).into_iter().collect()
    };
    let mode = match motion.copies {
        None => TransformMode::Move,
        Some(count) => {
            // One copy takes the whole motion.
            let divisions = (count == 1).then_some(Dimension::Literal(1));
            if divisions.is_none() {
                reader.unread("how the motion of a body move is divided over its copies");
            }
            TransformMode::Copy {
                count: Some(Dimension::Literal(count)),
                divisions,
            }
        }
    };
    (
        Transformation {
            steps,
            resolved,
            ..Transformation::new()
        },
        mode,
    )
}

/// The mates that place `bodies`, each with the connector on a moved body first. `None` where one
/// of them is not read.
fn mates(
    reader: &mut Reader<'_>,
    motion: &BodyMotion,
    bodies: &SetSelection,
) -> Option<Vec<BodyMate>> {
    let read = &reader.context.read;
    let active = |mate: &&WalkedMate| {
        let record = mate.number.and_then(|number| read.record_of_source(number));
        record.is_none_or(|record| !record.suppressed)
    };
    let active = motion.mates.iter().filter(active).collect::<Vec<_>>();
    if active.is_empty() {
        return None;
    }
    let mated = active.iter().map(|mate| {
        let [(first_class, first), (second_class, second)] = &mate.entities[..] else {
            return None;
        };
        let first = (first_class, reader.entity(first.as_ref()?)?);
        let second = (second_class, reader.entity(second.as_ref()?)?);
        let alignment = match mate.alignment? {
            0 => None,
            1 => Some(Alignment::Aligned),
            2 => Some(Alignment::Opposed),
            _ => return None,
        };
        Some(([first, second], kind(&mate.class)?, alignment))
    });
    let mated = mated.collect::<Option<Vec<_>>>()?;
    let moved = match &bodies.picks {
        Picks::Named(picks) => picks.as_slice().iter().filter_map(maker).collect(),
        _ => Vec::new(),
    };
    let on_moved = |pick: &Picked| maker(pick).is_some_and(|maker| moved.contains(&maker));
    let mut assumed = false;
    let mut mates = Vec::new();
    for ([first, second], kind, alignment) in mated {
        let sides = match (on_moved(&first.1), on_moved(&second.1)) {
            (true, false) => [first, second],
            (false, true) => [second, first],
            _ => {
                assumed = true;
                [first, second]
            }
        };
        let sides = sides.map(|(class, pick)| connector(reader, class, pick, &kind));
        let [Some(first), Some(second)] = sides else {
            return None;
        };
        mates.push(BodyMate {
            alignment,
            ..BodyMate::new([first, second], kind)
        });
    }
    if assumed {
        reader.out.body_mate_sides.push(reader.feature.id.clone());
    }
    Some(mates)
}

/// The feature that made the entity of `pick`.
fn maker(pick: &Picked) -> Option<&FeatureId> {
    match &pick.target {
        PickTarget::Entity(
            TopoName::Generated { feature, .. } | TopoName::Instance { feature, .. },
        ) => Some(feature),
        _ => None,
    }
}

/// The relation of the mates of a class. A mate with a dimension is unread.
fn kind(class: &str) -> Option<JointKind> {
    Some(match class {
        "moMateCoincident" => JointKind::Coincident { offset: None },
        "moMateConcentric" => JointKind::Concentric,
        "moMateParallel" => JointKind::Parallel,
        "moMatePerpendicular" => JointKind::Perpendicular,
        "moMateTangent" => JointKind::Tangent { contact: None },
        _ => return None,
    })
}

/// The connector on `pick`, which a reference of the class `class` names. A tangent mate relates
/// the faces themselves.
fn connector(
    reader: &mut Reader<'_>,
    class: &str,
    pick: Picked,
    kind: &JointKind,
) -> Option<JointConnector> {
    let selection = picks::named(std::iter::once(Some(pick)))?;
    let selection = reader.selection(selection);
    Some(match class {
        _ if matches!(kind, JointKind::Tangent { .. }) => JointConnector::Entity(selection),
        "moPlaneRef_w" => {
            let on = Construction::on_pick(Some(Relation::Coincident), selection, None);
            JointConnector::Plane(on)
        }
        "moCylinderRef_w" | "moConeRef_w" => {
            let on = Construction::on_pick(Some(Relation::AxisOf), selection, None);
            JointConnector::Axis(on)
        }
        _ => JointConnector::Entity(selection),
    })
}

/// The turn by `angle` about the line along `direction` through `center`: the line
/// that the feature names, or the line parallel to a model axis through the point
/// that it names or through the center of the bodies.
fn turn(
    reader: &mut Reader<'_>,
    reference: Option<(bool, Option<Picked>)>,
    center: [f64; 3],
    direction: UnitVector3,
    angle: f64,
) -> TransformStep {
    let origin = millimetres(center);
    let resolved = origin.map(|origin| AxisValue { origin, direction });
    let mut inputs = Vec::new();
    let named = |pick: Picked| picks::named(std::iter::once(Some(pick)));
    let line = matches!(reference, Some((true, _)));
    if let Some((_, Some(pick))) = reference {
        if let Some(pick) = named(pick) {
            inputs.push(ConstructionInput::coincident(reader.selection(pick)));
        }
    }
    if !line {
        let axes = [
            PrincipalEntity::XAxis,
            PrincipalEntity::YAxis,
            PrincipalEntity::ZAxis,
        ];
        let raw = direction.as_raw();
        let along = [raw.x, raw.y, raw.z].map(f64::abs);
        let entity = axes.into_iter().zip(along).find(|(_, along)| *along > 0.5);
        let pick = entity.and_then(|(entity, _)| {
            named(Picked::new(PickTarget::Principal {
                entity,
                container: None,
            }))
        });
        if let Some(pick) = pick {
            inputs.extend(
                picks::whole_through::<kinds::Direction>(
                    Relation::Parallel,
                    reader.selection(pick),
                )
                .inputs,
            );
        }
    }
    TransformStep::Rotate {
        axis: Construction::new(inputs, resolved),
        angle: Angle::new(angle).map(Dimension::Literal),
    }
}

/// The move by `delta_m` along the axes of the model. The dimensions `D1`, `D2`
/// and `D3` hold its distances without their signs.
fn shift(reader: &mut Reader<'_>, delta_m: [f64; 3]) -> TransformStep {
    let mut names = ["D1", "D2", "D3"].into_iter();
    let delta = delta_m.map(|delta| {
        let delta = delta * NATIVE_TO_IR;
        let name = names.next()?;
        let shown = reader.value(name, &LENGTH, Length::new);
        let shown = shown.and_then(|shown| shown.0).map(Length::get);
        let near = |value: f64| (value - delta).abs() <= EPS_DISTANCE_MM;
        let sign = shown.and_then(|shown| {
            let along = near(shown).then_some(false);
            along.or_else(|| near(-shown).then_some(true))
        });
        let stated = Length::new(delta);
        match sign {
            Some(against) => {
                let bound = reader.bind(
                    name,
                    &LENGTH,
                    stated
                        .map(Length::get)
                        .and_then(|value| Length::new(if against { -value } else { value })),
                )?;
                Some(if against {
                    bound.opposite(Length::negated)
                } else {
                    bound
                })
            }
            None => stated.map(Dimension::Literal),
        }
    });
    TransformStep::Components { frame: None, delta }
}

/// The stored transform, in millimetres.
fn transform(motion: &BodyMotion) -> Option<Transform> {
    let rows = [0, 1, 2].map(|row| {
        let [x, y, z] = motion.rotation;
        [x[row], y[row], z[row], motion.shift_m[row] * NATIVE_TO_IR]
    });
    Transform::affine(rows)
}

const IDENTITY: Rows = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// `vector` times `rows`, a row vector times a matrix.
fn times(vector: [f64; 3], rows: &Rows) -> [f64; 3] {
    [0, 1, 2].map(|column| (0..3).map(|row| vector[row] * rows[row][column]).sum())
}

/// Whether two rotations agree.
fn agree(one: &Rows, other: &Rows) -> bool {
    let mut pairs = one.iter().flatten().zip(other.iter().flatten());
    pairs.all(|(one, other)| (one - other).abs() <= EPS_MOTION)
}

/// The rotation, by rows, of a right-handed turn by `angle` about `axis`.
fn about(axis: Vector3, angle: f64) -> Rows {
    let (sine, cosine) = angle.sin_cos();
    IDENTITY.map(|row| {
        let row = Vector3::from(row);
        let a = row.scale(cosine);
        let b = axis.cross(row).scale(sine);
        let c = axis.scale(axis.dot(row) * (1.0 - cosine));
        let turned = Vector3::new(a.x + b.x + c.x, a.y + b.y + c.y, a.z + b.z + c.z);
        [turned.x, turned.y, turned.z]
    })
}

/// Whether the stored shift is that of a turn about axes through `center`, with
/// the stated translation after it.
fn holds(motion: &BodyMotion, center: [f64; 3]) -> bool {
    let turned = times(center, &motion.rotation);
    (0..3).all(|at| {
        let shift = center[at] - turned[at] + motion.delta_m[at];
        (shift - motion.shift_m[at]).abs() <= EPS_MOTION
    })
}

/// The axis of the stored rotation, as long as twice the sine of its angle.
fn spin(rows: &Rows) -> Vector3 {
    Vector3::new(
        rows[1][2] - rows[2][1],
        rows[2][0] - rows[0][2],
        rows[0][1] - rows[1][0],
    )
}

/// A point of the axis of the stored rotation about which the shift holds.
fn fixed_point(motion: &BodyMotion) -> Option<[f64; 3]> {
    let rows = &motion.rotation;
    let target = Vector3::new(
        motion.shift_m[0] - motion.delta_m[0],
        motion.shift_m[1] - motion.delta_m[1],
        motion.shift_m[2] - motion.delta_m[2],
    );
    let versine = 3.0 - (rows[0][0] + rows[1][1] + rows[2][2]);
    // Half the target, and the cotangent of half the angle across it.
    let half = target.scale(0.5);
    let perp = spin(rows).cross(target).scale(0.5 / versine);
    let point = Vector3::new(half.x + perp.x, half.y + perp.y, half.z + perp.z);
    let point = [point.x, point.y, point.z];
    (point.iter().all(|value| value.is_finite()) && holds(motion, point)).then_some(point)
}

/// The turns that the stored angles state, about the model axes in their order or
/// about the line that the feature names. `None` where they do not make the stored
/// transform.
fn turns(motion: &BodyMotion) -> Option<Turns> {
    let center = if holds(motion, motion.center_m) {
        motion.center_m
    } else {
        motion.reference.as_ref()?;
        fixed_point(motion)?
    };
    let line = motion.reference.as_ref().is_some_and(|named| named.line);
    let turned = IDENTITY.iter().zip(motion.angles);
    let turned = turned.filter(|(_, angle)| angle.abs() > EPS_MOTION);
    let axes = turned.map(|(axis, angle)| {
        // The stored rotation gives the direction of a line, in the sense of the angle.
        let axis = if line {
            spin(&motion.rotation).scale(angle.sin().signum())
        } else {
            Vector3::from(*axis)
        };
        Some((UnitVector3::normalized(axis)?, angle))
    });
    let axes = axes.collect::<Option<Vec<_>>>()?;
    let composed = axes.iter().fold(IDENTITY, |rows, (axis, angle)| {
        let turn = about(*axis.as_raw(), *angle);
        rows.map(|row| times(row, &turn))
    });
    agree(&composed, &motion.rotation).then_some(Turns { center, axes })
}
