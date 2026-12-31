// SPDX-License-Identifier: Apache-2.0
//! The construction of a reference plane from its parents
//! (`docs/formats/solidedge.md` §8.2).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::f64::consts::PI;

use cadmpeg_ir::design::construction::{
    kinds, AnyConstruction, AxisValue, Construction, ConstructionInput, InputReference, InputRole,
    PlaneValue, PostStep, Relation, ScalarDimension, Subject,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sketch::{EntityDefinition, PlanarCurve, SketchPlane};
use cadmpeg_ir::design::selection::{Anchor, OrderedSelection, PickTarget, Picked, Picks, Witness};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::InlineSurface;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::numeric::planar::segment::on_circle;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length};
use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};

use super::{finite_point, REF_PLANE_CLASS};
use crate::feature_list::sketch_id;
use crate::feature_list::ListedIndex;
use crate::layout::reference_plane_parent_slots as slots;
use crate::proxy::{self, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};
use crate::slots::{double_object, is, named, scalar_object, typed_one_slot};
use crate::units::MM_PER_M;

const FUNCTION: &[u8] = b"JMCreateReferencePlane\0";
const PARALLEL: f64 = 11.0;
const ANGLED: f64 = 12.0;
const NORMAL_TO_CURVE: f64 = 13.0;
const THREE_POINTS: f64 = 18.0;
const CURVE_CLASS: &str = "CLSID_JProfile";
const CURVE_ENDS: [f64; 2] = [14.0, 15.0];
const AGAINST_NORMAL: f64 = 1.0;
const ALONG_NORMAL: f64 = 2.0;
const ALONG_EDGE: f64 = 3.0;
const AGAINST_EDGE: f64 = 4.0;
const EPS_PLACE_MM: f64 = 1e-4;
const EPS_DIRECTION: f64 = 1e-6;
const STORED_ORIGIN: &str =
    "the origin within the plane and any undirected x axis use the stored frame";
const STORED_CURVE_AXIS: &str =
    "the x axis uses the stored direction; the stored endpoint selects the curve position";

type ArcEnds = (SketchEntityId, [(f64, Vector3, Vector3); 2]);

pub(super) fn function_end(object: &Object<'_>) -> Option<usize> {
    proxy::counted_name_end(object.bytes, FUNCTION)
}

struct Parent {
    origin: Vector3,
    normal: Vector3,
    reference: InputReference,
    opposed: bool,
}

struct Built {
    inputs: Vec<ConstructionInput>,
    origin: Vector3,
    normal: Vector3,
}

struct Reader<'r, 'a> {
    cluster: &'r Cluster<'a>,
    types: &'r TypeTable,
    object: &'r Object<'a>,
    end: usize,
    listed: &'r ListedIndex<'r>,
    ir: &'r CadIr,
}

pub(super) fn inputs(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    placed: &PlaneValue,
    listed: &ListedIndex<'_>,
    ir: &CadIr,
) -> Result<Followed, String> {
    let reader = Reader {
        cluster,
        types,
        object,
        end: function_end(object).ok_or("the plane has no construction function")?,
        listed,
        ir,
    };
    let kind = reader.double(slots::KIND, "construction type")?;
    if is(kind, PARALLEL)
        && !matches!(reader.slot(slots::KEY_POINT), Ok(id) if id != 0)
        && reader.slot(slots::MEASURE)? != 0
        && reader.slot(slots::SECOND_PARENT)? == 0
        && reader.slot(slots::EDGE)? == 0
        && reader
            .operand(slots::FIRST_PARENT, REF_PLANE_CLASS, "first parent")
            .is_ok()
    {
        let construction = super::typed_parallel_offset(cluster, types, listed, object.id, placed)
            .ok_or("the offset operands do not give the stored plane")?;
        return Ok(Followed {
            inputs: construction.inputs,
            after: construction.after,
            assumed: Some(STORED_ORIGIN),
        });
    }
    let (mut built, assumed) = if is(kind, PARALLEL) {
        (reader.parallel()?, Some(STORED_ORIGIN))
    } else if is(kind, ANGLED) {
        (reader.angled(placed)?, Some(STORED_ORIGIN))
    } else if is(kind, NORMAL_TO_CURVE) {
        (reader.normal_to_curve(placed)?, Some(STORED_CURVE_AXIS))
    } else if is(kind, THREE_POINTS) {
        (reader.three_points(placed)?, None)
    } else {
        return Err(format!("the construction type {kind} is not read"));
    };
    let apart = sub_vec(vector(placed.origin), built.origin).dot(built.normal);
    if !apart.is_finite()
        || apart.abs() > EPS_PLACE_MM
        || !same(built.normal, Vector3::from(placed.normal))
    {
        return Err("the parents do not give the stored plane".to_owned());
    }
    if is(kind, PARALLEL) || (is(kind, ANGLED) && reader.slot(slots::EDGE)? != 0) {
        built.inputs.extend(reader.x_axis(placed)?);
    }
    let after = if is(kind, PARALLEL)
        && reader.slot(slots::KEY_POINT)? == 0
        && reader.parent(slots::FIRST_PARENT, "first parent")?.opposed
    {
        vec![PostStep::Flip(Dimension::Literal(true))]
    } else {
        Vec::new()
    };
    Ok(Followed {
        inputs: built.inputs,
        after,
        assumed,
    })
}

pub(super) struct Followed {
    pub(super) inputs: Vec<ConstructionInput>,
    pub(super) after: Vec<PostStep>,
    pub(super) assumed: Option<&'static str>,
}

impl Reader<'_, '_> {
    fn double(&self, after: usize, what: &str) -> Result<f64, String> {
        double_object(self.cluster, self.types, self.slot(after)?)
            .ok_or_else(|| format!("the {what} is not a finite double value"))
    }

    fn slot(&self, after: usize) -> Result<u32, String> {
        self.end
            .checked_add(after)
            .and_then(|at| at.checked_sub(8))
            .and_then(|at| typed_one_slot(self.object.bytes, at))
            .ok_or_else(|| format!("the plane has no typed operand at name end + {after}"))
    }

    fn operand(&self, after: usize, class: &str, what: &str) -> Result<Object<'_>, String> {
        let (object, found) = named(self.cluster, self.types, self.slot(after)?, what)?;
        if found == class {
            Ok(object)
        } else {
            Err(format!("the {what} object is of class {found}"))
        }
    }

    fn empty(&self, after: usize, what: &str) -> Result<(), String> {
        if self.slot(after)? == 0 {
            Ok(())
        } else {
            Err(format!("the effect of its {what} is not read"))
        }
    }

    fn measure(&self) -> Result<f64, String> {
        scalar_object(self.cluster, self.types, self.slot(slots::MEASURE)?)
            .ok_or_else(|| "the distance or angle is not a readable scalar".to_owned())
    }

    fn parent(&self, after: usize, what: &str) -> Result<Parent, String> {
        let (object, class) = named(self.cluster, self.types, self.slot(after)?, what)?;
        match class {
            REF_PLANE_CLASS => self.plane_parent(&object, what),
            PROXY_CLASS => face_parent(&object, what),
            other => Err(format!("the {what} object is of class {other}")),
        }
    }

    fn plane_parent(&self, object: &Object<'_>, what: &str) -> Result<Parent, String> {
        let (target, value, opposed) = super::plane_pick_target(
            self.cluster,
            self.types,
            self.listed,
            self.object.id,
            object.id,
        )
        .ok_or_else(|| format!("the {what} is not an earlier datum or principal plane"))?;
        Ok(Parent {
            origin: vector(value.origin),
            normal: Vector3::from(value.normal),
            reference: picks(OrderedSelection::one(Anchor::Input, Picked::new(target))),
            opposed,
        })
    }

    fn parallel(&self) -> Result<Built, String> {
        let parent = self.parent(slots::FIRST_PARENT, "first parent")?;
        let key_point = self.slot(slots::KEY_POINT)?;
        let measured = self.slot(slots::MEASURE)? != 0;
        if key_point != 0 {
            if measured {
                return Err("the plane has a key point and a distance".to_owned());
            }
            return self.through_key_point(parent);
        }
        if !measured {
            return Ok(Built {
                inputs: vec![input(
                    Subject::Whole,
                    Relation::Coincident,
                    parent.reference,
                )],
                origin: parent.origin,
                normal: parent.normal,
            });
        }
        let distance = self.measure()? * MM_PER_M;
        let side = self.double(slots::SIDE, "side")?;
        let along = if side == ALONG_NORMAL {
            distance
        } else if side == AGAINST_NORMAL {
            -distance
        } else {
            return Err(format!("the side {side} is not read"));
        };
        let stated = if parent.opposed { -along } else { along };
        Ok(Built {
            inputs: vec![ConstructionInput {
                value: Some(ScalarDimension::Length(Dimension::Literal(
                    Length::new(stated).ok_or("the plane distance is not finite")?,
                ))),
                ..input(Subject::Whole, Relation::Offset, parent.reference)
            }],
            origin: add_vec(parent.origin, parent.normal.scale(along)),
            normal: parent.normal,
        })
    }

    fn through_key_point(&self, parent: Parent) -> Result<Built, String> {
        let (origin, point) = self.vertex(slots::KEY_POINT, "key point")?;
        Ok(Built {
            inputs: vec![
                ConstructionInput {
                    reversed: Some(parent.opposed),
                    ..input(Subject::Whole, Relation::Parallel, parent.reference)
                },
                input(Subject::Whole, Relation::Coincident, point),
            ],
            origin,
            normal: parent.normal,
        })
    }

    fn vertex(&self, after: usize, what: &str) -> Result<(Vector3, InputReference), String> {
        let vertex = self.operand(after, PROXY_CLASS, what)?;
        if !proxy::holds_one_record(vertex.bytes) {
            return Err(format!("the {what} selects several vertices"));
        }
        let point = proxy::key_point(vertex.bytes)
            .ok_or_else(|| format!("the {what} object has no vertex point"))?;
        let pick = picks(OrderedSelection::one(
            Anchor::Input,
            native_pick(
                vertex.id,
                Witness {
                    point: Some(finite_point(point)?),
                    ..Witness::new()
                },
            ),
        ));
        Ok((point, pick))
    }

    fn angled(&self, placed: &PlaneValue) -> Result<Built, String> {
        self.empty(slots::KEY_POINT, "key point")?;
        if self.slot(slots::EDGE)? != 0 {
            return self.angled_about_edge(placed);
        }
        self.operand(slots::FIRST_PARENT, REF_PLANE_CLASS, "first parent")?;
        self.operand(slots::SECOND_PARENT, REF_PLANE_CLASS, "second parent")?;
        let first = self.parent(slots::FIRST_PARENT, "first parent")?;
        let second = self.parent(slots::SECOND_PARENT, "second parent")?;
        let side = self.double(slots::SIDE, "side")?;
        let sense = self.double(slots::EDGE_SENSE, "edge sense")?;
        if side != ALONG_NORMAL || sense != ALONG_EDGE {
            return Err(format!(
                "the side {side} with the edge sense {sense} is not read"
            ));
        }
        let angle = self.measure()?;
        let axis = intersection(&first, &second)?;
        let origin = axis.origin;
        let line = axis.direction;
        let normal = add_vec(
            first.normal.scale(angle.portable_cos()),
            line.cross(first.normal).scale(angle.portable_sin()),
        );
        let stated = if first.opposed { angle + PI } else { angle };
        Ok(Built {
            inputs: vec![
                input(Subject::Whole, Relation::Coincident, axis.reference),
                ConstructionInput {
                    value: Some(ScalarDimension::Angle(Dimension::Literal(
                        Angle::new(half_turn(stated)).ok_or("the plane angle is not finite")?,
                    ))),
                    ..input(Subject::Whole, Relation::Angle, first.reference)
                },
            ],
            origin,
            normal,
        })
    }

    fn angled_about_edge(&self, placed: &PlaneValue) -> Result<Built, String> {
        self.empty(slots::SECOND_PARENT, "second parent")?;
        let face = self.operand(slots::FIRST_PARENT, PROXY_CLASS, "first parent")?;
        let parent = face_parent(&face, "first parent")?;
        let (line, edge) = self.edge()?;
        let along = line.direction;
        if along.dot(parent.normal).abs() > EPS_DIRECTION
            || sub_vec(line.start, parent.origin).dot(parent.normal).abs() > EPS_PLACE_MM
        {
            return Err("the edge does not lie in the face".to_owned());
        }
        let angle = self.measure()?;
        if !(angle > 0.0 && angle < PI) {
            return Err(format!("the plane angle {angle} is not read"));
        }
        let side = self.double(slots::SIDE, "side")?;
        let from = sub_vec(vector(placed.origin), line.start);
        let lift = sub_vec(from, along.scale(from.dot(along))).dot(parent.normal);
        if !(side == ALONG_NORMAL && lift > EPS_PLACE_MM
            || side == AGAINST_NORMAL && lift < -EPS_PLACE_MM)
        {
            return Err(format!(
                "the side {side} does not give the side of the stored plane"
            ));
        }
        let across = along.cross(parent.normal);
        let turn = if Vector3::from(placed.normal).dot(across) < 0.0 {
            -angle
        } else {
            angle
        };
        let axis = Construction::<kinds::Axis> {
            inputs: vec![input(Subject::Whole, Relation::Coincident, edge)],
            resolved: Some(AxisValue {
                origin: finite_point(line.start)?,
                direction: UnitVector3::normalized(along)
                    .ok_or("the edge of the plane has no direction")?,
            }),
            ..Construction::default()
        };
        Ok(Built {
            inputs: vec![
                input(
                    Subject::Whole,
                    Relation::Coincident,
                    InputReference::Built(Box::new(AnyConstruction::Axis(axis))),
                ),
                ConstructionInput {
                    value: Some(ScalarDimension::Angle(Dimension::Literal(
                        Angle::new(turn).ok_or("the plane angle is not finite")?,
                    ))),
                    ..input(Subject::Whole, Relation::Angle, parent.reference)
                },
            ],
            origin: line.start,
            normal: add_vec(
                parent.normal.scale(turn.portable_cos()),
                across.scale(turn.portable_sin()),
            ),
        })
    }

    fn three_points(&self, placed: &PlaneValue) -> Result<Built, String> {
        self.empty(slots::MEASURE, "distance or angle")?;
        self.empty(slots::EDGE_SENSE, "edge sense")?;
        self.empty(slots::KEY_POINT, "key point")?;
        let side = self.double(slots::SIDE, "side")?;
        if side != ALONG_NORMAL {
            return Err(format!("the side {side} of three points is not read"));
        }
        let (first, first_pick) = self.vertex(slots::FIRST_PARENT, "first point")?;
        let (second, second_pick) = self.vertex(slots::SECOND_PARENT, "second point")?;
        let (third, third_pick) = self.vertex(slots::EDGE, "third point")?;
        let ab = sub_vec(second, first);
        let x_axis = UnitVector3::normalized(ab).ok_or("two points coincide")?;
        let normal = UnitVector3::normalized(ab.cross(sub_vec(third, first)))
            .ok_or("the three points lie on one line")?;
        if sub_vec(vector(placed.origin), first).norm() > EPS_PLACE_MM
            || !same(Vector3::from(x_axis), Vector3::from(placed.x_axis))
        {
            return Err("the points do not give the stored origin and x axis".to_owned());
        }
        let line = Construction::<kinds::Axis> {
            inputs: [first_pick.clone(), second_pick.clone()]
                .into_iter()
                .map(|point| input(Subject::Whole, Relation::Coincident, point))
                .collect(),
            resolved: Some(AxisValue {
                origin: finite_point(first)?,
                direction: x_axis,
            }),
            ..Construction::default()
        };
        Ok(Built {
            inputs: vec![
                input(Subject::Whole, Relation::Coincident, first_pick.clone()),
                input(Subject::Whole, Relation::Coincident, second_pick),
                input(Subject::Whole, Relation::Coincident, third_pick),
                input(Subject::Origin, Relation::Coincident, first_pick),
                ConstructionInput {
                    reversed: Some(false),
                    ..input(
                        Subject::XAxis,
                        Relation::Parallel,
                        InputReference::Built(Box::new(AnyConstruction::Axis(line))),
                    )
                },
            ],
            origin: first,
            normal: Vector3::from(normal),
        })
    }

    fn normal_to_curve(&self, placed: &PlaneValue) -> Result<Built, String> {
        self.empty(slots::SIDE, "side")?;
        self.empty(slots::KEY_POINT, "key point")?;
        self.empty(slots::EDGE_SENSE, "edge sense")?;
        self.operand(slots::SECOND_PARENT, REF_PLANE_CLASS, "profile plane")?;
        let profile = self.slot(slots::FIRST_PARENT)?;
        if self.slot(slots::EDGE)? != profile {
            return Err("the plane names two curves".to_owned());
        }
        self.operand(slots::FIRST_PARENT, CURVE_CLASS, "curve")?;
        let end = self.double(slots::MEASURE, "curve end")?;
        if !CURVE_ENDS.contains(&end) {
            return Err(format!("the curve end {end} is not read"));
        }
        let (entity, ends) = self.arc_ends(profile)?;
        let stored = vector(placed.origin);
        let (ratio, origin, normal) = ends
            .into_iter()
            .find(|(_, point, _)| sub_vec(*point, stored).norm() <= EPS_PLACE_MM)
            .ok_or("the stored origin is not an end of the arc")?;
        let curve = picks(OrderedSelection::one(
            Anchor::Input,
            Picked::new(PickTarget::SketchEntity(entity)),
        ));
        let at = |subject| -> Result<ConstructionInput, String> {
            Ok(ConstructionInput {
                value: Some(ScalarDimension::Ratio(Dimension::Literal(
                    FiniteReal::new(ratio).ok_or("the curve ratio is not finite")?,
                ))),
                ..input(subject, Relation::AtParameter, curve.clone())
            })
        };
        Ok(Built {
            inputs: vec![
                at(Subject::Whole)?,
                ConstructionInput {
                    reversed: Some(ratio == 0.0),
                    ..input(Subject::Whole, Relation::Perpendicular, curve.clone())
                },
                at(Subject::Origin)?,
            ],
            origin,
            normal,
        })
    }

    fn arc_ends(&self, profile: u32) -> Result<ArcEnds, String> {
        if !self.listed.lists_before(profile, self.object.id) {
            return Err("the curve is not an earlier sketch".to_owned());
        }
        let id = sketch_id(profile);
        let design = &self.ir.design;
        let frame = design
            .sketches
            .iter()
            .find(|sketch| sketch.id == id)
            .and_then(|sketch| match &sketch.plane {
                SketchPlane::Placed(placed) => placed.resolved.as_ref(),
                SketchPlane::Block => None,
            })
            .ok_or("the curve is not in a stated sketch")?;
        let mut curves = design
            .sketch_entities
            .iter()
            .filter(|entity| entity.sketch == id);
        let (Some(entity), None) = (curves.next(), curves.next()) else {
            return Err("the curve profile does not hold one curve".to_owned());
        };
        let EntityDefinition::Free(PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        }) = &entity.definition
        else {
            return Err("the curve is not an arc".to_owned());
        };
        let (x, y) = (Vector3::from(frame.x_axis), Vector3::from(frame.y_axis));
        let origin = vector(frame.origin);
        let center = center.get();
        let at = |ratio: f64, angle: f64, away: f64| {
            let (sin, cos) = angle.portable_sin_cos();
            let point = on_circle(center, radius.get(), angle);
            let tangent = sub_vec(y.scale(cos), x.scale(sin));
            (
                ratio,
                add_vec(add_vec(origin, x.scale(point.u)), y.scale(point.v)),
                tangent.scale(away),
            )
        };
        Ok((
            entity.id.clone(),
            [at(0.0, start.get(), -1.0), at(1.0, end.get(), 1.0)],
        ))
    }

    fn x_axis(&self, placed: &PlaneValue) -> Result<Option<ConstructionInput>, String> {
        let (direction, reference) = if self.slot(slots::EDGE)? != 0 {
            if self.slot(slots::SECOND_PARENT)? != 0 {
                return Err("the plane has an edge and a second parent".to_owned());
            }
            let (line, reference) = self.edge()?;
            (line.direction, reference)
        } else if self.slot(slots::SECOND_PARENT)? != 0 {
            self.cross_direction()?
        } else {
            return Ok(None);
        };
        let sense = self.double(slots::EDGE_SENSE, "edge sense")?;
        let opposed = if sense == ALONG_EDGE {
            false
        } else if sense == AGAINST_EDGE {
            true
        } else {
            return Err(format!("the edge sense {sense} is not read"));
        };
        let axis = direction.scale(if opposed { -1.0 } else { 1.0 });
        if !same(axis, Vector3::from(placed.x_axis)) {
            return Err("the operands do not give the stored x axis".to_owned());
        }
        Ok(Some(ConstructionInput {
            reversed: Some(opposed),
            ..input(Subject::XAxis, Relation::Parallel, reference)
        }))
    }

    fn edge(&self) -> Result<(proxy::EdgeLine, InputReference), String> {
        let edge = self.operand(slots::EDGE, PROXY_CLASS, "edge")?;
        if !proxy::holds_one_record(edge.bytes) {
            return Err("the edge object does not select one edge".to_owned());
        }
        let line = proxy::edge_line(edge.bytes).ok_or("the edge is not a straight edge")?;
        let (edges, stated): (OrderedSelection, bool) = proxy::edge_selection(&edge);
        if !stated || !matches!(&edges.picks, Picks::Named(picks) if picks.as_slice().len() == 1) {
            return Err("the edge object does not select one edge".to_owned());
        }
        Ok((line, picks(edges)))
    }

    fn cross_direction(&self) -> Result<(Vector3, InputReference), String> {
        let first = self.parent(slots::FIRST_PARENT, "first parent")?;
        let second = self.parent(slots::SECOND_PARENT, "second parent")?;
        let axis = intersection(&first, &second)?;
        Ok((axis.direction, axis.reference))
    }
}

struct Line {
    origin: Vector3,
    direction: Vector3,
    reference: InputReference,
}

fn intersection(first: &Parent, second: &Parent) -> Result<Line, String> {
    let cross = first.normal.cross(second.normal);
    let square = cross.dot(cross);
    if square.sqrt() <= EPS_DIRECTION {
        return Err("the two parents are parallel".to_owned());
    }
    let origin = add_vec(
        second
            .normal
            .cross(cross)
            .scale(first.origin.dot(first.normal)),
        cross
            .cross(first.normal)
            .scale(second.origin.dot(second.normal)),
    )
    .scale(1.0 / square);
    let direction = cross.scale(1.0 / square.sqrt());
    let axis = Construction::<kinds::Axis> {
        inputs: [&first.reference, &second.reference]
            .into_iter()
            .map(|reference| input(Subject::Whole, Relation::Coincident, reference.clone()))
            .collect(),
        resolved: Some(AxisValue {
            origin: finite_point(origin)?,
            direction: UnitVector3::normalized(direction)
                .ok_or("the line of the two parents has no direction")?,
        }),
        ..Construction::default()
    };
    Ok(Line {
        origin,
        direction,
        reference: InputReference::Built(Box::new(AnyConstruction::Axis(axis))),
    })
}

fn face_parent(object: &Object<'_>, what: &str) -> Result<Parent, String> {
    if !proxy::holds_one_record(object.bytes) {
        return Err(format!("the {what} does not select one face"));
    }
    let witness = proxy::face_witness(object.bytes)
        .ok_or_else(|| format!("the {what} does not select one readable face"))?;
    let Some(InlineSurface::Plane(surface)) = &witness.surface else {
        return Err(format!("the {what} is not a planar face"));
    };
    let at = surface.origin().get();
    Ok(Parent {
        origin: Vector3::new(at.x, at.y, at.z),
        normal: Vector3::from(*surface.frame().axis()),
        reference: picks(OrderedSelection::one(
            Anchor::Input,
            native_pick(object.id, witness.clone()),
        )),
        opposed: false,
    })
}

fn add_vec(first: Vector3, second: Vector3) -> Vector3 {
    Vector3::new(first.x + second.x, first.y + second.y, first.z + second.z)
}

fn sub_vec(first: Vector3, second: Vector3) -> Vector3 {
    Vector3::new(first.x - second.x, first.y - second.y, first.z - second.z)
}

fn same(first: Vector3, second: Vector3) -> bool {
    sub_vec(first, second).norm() <= EPS_DIRECTION
}

fn vector(point: FinitePoint3) -> Vector3 {
    let point = point.get();
    Vector3::new(point.x, point.y, point.z)
}

fn half_turn(angle: f64) -> f64 {
    let turn = f64::rem_euclid(angle, 2.0 * PI);
    if turn > PI {
        turn - 2.0 * PI
    } else {
        turn
    }
}

fn input(subject: Subject, relation: Relation, reference: InputReference) -> ConstructionInput {
    ConstructionInput {
        role: Some(InputRole { subject, relation }),
        reference: Some(reference),
        ..ConstructionInput::new()
    }
}

fn picks(selection: OrderedSelection) -> InputReference {
    InputReference::Picks(selection)
}

fn native_pick(id: u32, witness: Witness) -> Picked {
    Picked {
        native: Some(NativeName {
            codec: cadmpeg_ir::codec_id!("solidedge"),
            value: NativeNameValue::Integers(vec![i64::from(id)]),
        }),
        witness: Some(witness),
        ..Picked::new(PickTarget::Native { within: None })
    }
}
