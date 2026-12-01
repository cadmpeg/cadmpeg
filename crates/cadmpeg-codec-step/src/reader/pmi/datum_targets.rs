// SPDX-License-Identifier: Apache-2.0
//! The parameters that place and size a datum target.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{CurveId, PointId, ProductDefinitionId, SurfaceId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::pmi::{DatumTargetForm, PmiDefinition, PmiQuantity, PmiTarget};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{NonzeroVector, UnitVector3};

use super::super::geometry::{placement_transform, GeometryData};
use super::super::{decode_text, named_parameter, representation, RecordExt, ValueExt};
use super::{is_datum_target_name, measure, measure_context, shape_aspect_parameter, Annotations};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, Value};

const EPS_DATUM_TARGET_LENGTH: f64 = 1.0e-3;
const EPS_DATUM_TARGET_DIRECTION: f64 = 1.0e-6;

/// What the representations of one datum target state.
#[derive(Default)]
pub(super) struct Parameters {
    /// Whether the target moves.
    pub(super) movable: bool,
    lengths: BTreeMap<String, PositiveLength>,
    placement: Coordinates<Transform>,
    direction: Coordinates<NonzeroVector<3>>,
    /// The records that link the items to the target.
    links: BTreeSet<u64>,
}

/// A value in the coordinates of the part, and the items that state it.
struct Coordinates<T> {
    value: Option<T>,
    items: Vec<u64>,
}

impl<T> Default for Coordinates<T> {
    fn default() -> Self {
        Self {
            value: None,
            items: Vec::new(),
        }
    }
}

impl<T: PartialEq> Coordinates<T> {
    fn read(&mut self, item: u64, value: Option<T>) -> Result<(), &'static str> {
        hold(&mut self.value, value)?;
        self.items.push(item);
        Ok(())
    }
}

impl Parameters {
    /// The form that `description` names, with the sizes it has.
    pub(super) fn form(&mut self, description: &str) -> Option<DatumTargetForm> {
        let mut size = |name: &str| self.lengths.remove(name);
        let name = description.trim().to_ascii_lowercase();
        Some(match name.as_str() {
            "point" => DatumTargetForm::Point,
            "line" => DatumTargetForm::Line {
                length: size("target length"),
            },
            "rectangle" => DatumTargetForm::Rectangle {
                length: size("target length"),
                width: size("target width"),
            },
            "circle" => DatumTargetForm::Circle {
                diameter: size("target diameter"),
            },
            "circular curve" => DatumTargetForm::CircularCurve {
                diameter: size("target diameter"),
            },
            "area" => DatumTargetForm::Area,
            "curve" => DatumTargetForm::Curve,
            _ => DatumTargetForm::Other(NonBlankString::new(description)?),
        })
    }

    /// Charges each size that the form of target `id` does not have.
    pub(super) fn charge_unplaced(&self, id: u64, losses: &mut Vec<LossNote>) {
        for name in self.lengths.keys() {
            losses.push(StepLossCode::PmiDatumTargetParameterUnread.note(format!(
                "datum target #{id} states a {name:?}, which its form does not have"
            )));
        }
    }
}

/// The parameters by datum target, from the
/// `SHAPE_REPRESENTATION_WITH_PARAMETERS` that represent it.
pub(super) fn parameters(
    exchange: &Exchange,
    geometry: &GeometryData,
    typed: &mut HashSet<u64>,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<BTreeMap<u64, Parameters>, CodecError> {
    let mut all = BTreeMap::<u64, Parameters>::new();
    let links = [
        "SHAPE_DEFINITION_REPRESENTATION",
        "PROPERTY_DEFINITION_REPRESENTATION",
    ]
    .into_iter()
    .flat_map(|name| exchange.entities(name))
    .filter_map(|(id, link)| {
        let property = link.parameter(0)?.reference()?;
        let used = link.parameter(1)?.reference()?;
        let record = exchange.records().get(&property)?;
        let target = named_parameter(record, "PROPERTY_DEFINITION", 2)?.reference()?;
        let mut partials = exchange.records().get(&target)?.partials.iter();
        let represents = partials.any(|partial| is_datum_target_name(&partial.name));
        let parametric = exchange
            .records()
            .get(&used)?
            .partial("SHAPE_REPRESENTATION_WITH_PARAMETERS")
            .is_some();
        (represents && parametric).then_some((id, property, target, used))
    })
    .collect::<BTreeSet<_>>();
    for (link, property, target, used) in links {
        let items = exchange
            .records()
            .get(&used)
            .and_then(representation::items);
        let mut complete = true;
        for item in items.into_iter().flatten() {
            let parameters = all.entry(target).or_default();
            match parameter(item, used, parameters, exchange, geometry, losses, ctx)? {
                Ok(Settled::Read) => {
                    typed.insert(item);
                }
                Ok(Settled::Later) => {}
                Err(why) => {
                    complete = false;
                    losses.push(
                        StepLossCode::PmiDatumTargetParameterUnread
                            .note(format!("datum target #{target}: item #{item} {why}")),
                    );
                }
            }
        }
        if complete {
            let parameters = all.entry(target).or_default();
            parameters.links.extend([link, property, used]);
        }
    }
    Ok(all)
}

enum Settled {
    Read,
    /// [`state_coordinates`] states the item or charges it.
    Later,
}

/// Reads one item of the representation `used`, or says why it is not read.
fn parameter(
    item: u64,
    used: u64,
    parameters: &mut Parameters,
    exchange: &Exchange,
    geometry: &GeometryData,
    losses: &mut Vec<LossNote>,
    ctx: &DecodeContext<'_>,
) -> Result<Result<Settled, String>, CodecError> {
    let Some(record) = exchange.records().get(&item) else {
        return Ok(Err("is no record".into()));
    };
    let name = named_parameter(record, "REPRESENTATION_ITEM", 0)
        .or_else(|| record.simple_name().and_then(|_| record.parameter(0)))
        .and_then(|name| {
            decode_text(
                exchange,
                name,
                losses,
                item,
                "datum target parameter name",
                StepLossCode::MetadataStringInvalid,
            )
        });
    let name = name.unwrap_or_default().trim().to_ascii_lowercase();
    let read = match name.as_str() {
        "orientation" => {
            let placement = geometry.placements.get(&item).copied();
            let placement = placement.and_then(placement_transform);
            let read = parameters.placement.read(item, placement);
            read.map(|()| Settled::Later)
        }
        "movable direction" => {
            let direction = geometry.directions.get(&item).map(UnitVector3::as_raw);
            let direction = direction.and_then(|axis| NonzeroVector::new([axis.x, axis.y, axis.z]));
            parameters.movable = true;
            let read = parameters.direction.read(item, direction);
            read.map(|()| Settled::Later)
        }
        "target diameter" | "target length" | "target width" => {
            let mut measurements = measure_context(geometry, used, losses);
            let length = measure(&Value::Reference(item), exchange, &mut measurements, ctx)?
                .filter(|value| value.quantity == PmiQuantity::Length)
                .and_then(|value| PositiveLength::new(value.value.get()));
            let mut held = parameters.lengths.get(&name).copied();
            let read = hold(&mut held, length);
            parameters
                .lengths
                .extend(held.map(|length| (name.clone(), length)));
            read.map(|()| Settled::Read)
        }
        _ => Err("has a name that states no parameter of a datum target"),
    };
    Ok(read.map_err(|why| format!("{name:?} {why}")))
}

fn hold<T: PartialEq>(slot: &mut Option<T>, value: Option<T>) -> Result<(), &'static str> {
    let Some(value) = value else {
        return Err("does not decode");
    };
    if slot.as_ref().is_some_and(|held| *held != value) {
        return Err("differs from another item of the same name, which is kept");
    }
    *slot = Some(value);
    Ok(())
}

/// States the placement and the direction of each datum target in `all` where
/// the document holds their frame and the geometry of the target agrees with
/// them, and charges the others.
pub(super) fn state_coordinates(
    all: BTreeMap<u64, Parameters>,
    products: &BTreeMap<u64, ProductDefinitionId>,
    ir: &mut CadIr,
    annotations: &Annotations,
    exchange: &Exchange,
    typed: &mut HashSet<u64>,
    losses: &mut Vec<LossNote>,
) {
    let mut stated = Vec::new();
    let states_coordinates = |parameters: &Parameters| {
        !parameters.placement.items.is_empty() || !parameters.direction.items.is_empty()
    };
    let contexts = all
        .values()
        .any(states_coordinates)
        .then(|| cadmpeg_ir::validate::PmiContexts::new(ir));
    for (id, parameters) in all {
        let Some(index) = annotations.get(id) else {
            continue;
        };
        let annotation = &ir.model.pmi[index.get()];
        let PmiDefinition::DatumTarget { form, basis, .. } = &annotation.definition else {
            continue;
        };
        let shape = exchange.records().get(&id);
        let shape = shape.and_then(|record| shape_aspect_parameter(record, 2));
        let owner = shape
            .and_then(ValueExt::reference)
            .and_then(|shape| products.get(&shape));
        let framed = contexts
            .as_ref()
            .and_then(|contexts| contexts.of_datum_target(annotation))
            .is_some_and(|context| owner.is_none_or(|owner| owner.as_str() == context));
        let mut complete = true;
        let mut settle = |name: &str, items: Vec<u64>, refused: Option<&str>| match refused {
            None => typed.extend(items),
            Some(_) if items.is_empty() => {}
            Some(why) => {
                complete = false;
                losses.push(
                    StepLossCode::PmiDatumTargetParameterUnread
                        .note(format!("datum target #{id}: {name:?} {why}")),
                );
            }
        };
        let frameless = (!framed).then_some("is in the coordinates of no one definition");
        let disagrees = parameters.placement.value.as_ref().and_then(|placement| {
            agrees(placement, form.as_ref(), &annotation.targets, basis, ir).err()
        });
        let refused = frameless.or(disagrees);
        settle("orientation", parameters.placement.items, refused);
        settle("movable direction", parameters.direction.items, frameless);
        if complete {
            typed.extend(parameters.links);
        }
        stated.push((
            index,
            parameters.placement.value.filter(|_| refused.is_none()),
            parameters.direction.value.filter(|_| framed),
        ));
    }
    for (index, at, direction) in stated {
        if let PmiDefinition::DatumTarget {
            placement, movable, ..
        } = &mut ir.model.pmi[index.get()].definition
        {
            *placement = at;
            if let Some(movable) = movable {
                movable.direction = direction;
            }
        }
    }
}

/// Whether `placement` gives the region that the geometry in `targets` and
/// `basis` also gives.
fn agrees(
    placement: &Transform,
    form: Option<&DatumTargetForm>,
    targets: &[InstanceTarget<PmiTarget>],
    basis: &[InstanceTarget<PmiTarget>],
    ir: &CadIr,
) -> Result<(), &'static str> {
    let Some(frame) = placement.proper_rigid_frame() else {
        return Err("is not a rigid placement");
    };
    let rows = placement.rows();
    let center = Point3::new(rows[0][3], rows[1][3], rows[2][3]);
    let along = |axis: &Vector3, direction: Vector3| {
        axis.cross(direction).norm() <= EPS_DATUM_TARGET_DIRECTION
    };
    let (x, z) = (frame.reference().as_raw(), frame.axis().as_raw());
    let has_axes = !matches!(form, Some(DatumTargetForm::Point));
    for target in targets.iter().chain(basis) {
        if matches!(target.entity, PmiTarget::Unresolved { .. }) {
            continue;
        }
        let (offset, parallel) = match shape(target, ir) {
            Some(Shape::Point(point)) => (center.distance(point), true),
            Some(Shape::Line(origin, direction)) => (
                center.vector_from(origin).cross(direction).norm(),
                along(x, direction),
            ),
            Some(Shape::Circle(middle, axis)) => (center.distance(middle), along(z, axis)),
            Some(Shape::Plane(origin, normal)) => (
                center.vector_from(origin).dot(normal).abs(),
                along(z, normal),
            ),
            Some(Shape::Cylinder(origin, axis, radius)) => {
                let from = center.vector_from(origin);
                let radial = from - axis.scale(from.dot(axis));
                let normal = radial.unit().unwrap_or(axis);
                ((radial.norm() - radius).abs(), along(z, normal))
            }
            None => return Err("cannot be compared with the geometry of the target"),
        };
        if offset > EPS_DATUM_TARGET_LENGTH || has_axes && !parallel {
            return Err("disagrees with the geometry of the target");
        }
    }
    Ok(())
}

/// The geometry of a target that a placement can be compared with.
enum Shape {
    Point(Point3),
    Line(Point3, Vector3),
    Circle(Point3, Vector3),
    Plane(Point3, Vector3),
    Cylinder(Point3, Vector3, f64),
}

fn shape(target: &InstanceTarget<PmiTarget>, ir: &CadIr) -> Option<Shape> {
    if target.path.is_some() {
        return None;
    }
    let geometry = &ir.geometry;
    let point_shape = |id: &PointId| {
        let point = geometry.points.iter().find(|point| point.id == *id)?;
        Some(Shape::Point(point.position().get()))
    };
    let curve_shape = |id: &CurveId| {
        let curve = geometry.curves.iter().find(|curve| curve.id == *id)?;
        match curve.geometry.solved()? {
            SolvedCurveGeometry::Line(line) => {
                Some(Shape::Line(line.origin().get(), *line.direction().as_raw()))
            }
            SolvedCurveGeometry::Circle(circle) => Some(Shape::Circle(
                circle.center().get(),
                *circle.frame().axis().as_raw(),
            )),
            _ => None,
        }
    };
    let surface_shape = |id: &SurfaceId| {
        let surface = geometry.surfaces.iter().find(|surface| surface.id == *id)?;
        match surface.geometry.solved()? {
            SolvedSurfaceGeometry::Plane(plane) => Some(Shape::Plane(
                plane.origin().get(),
                *plane.frame().axis().as_raw(),
            )),
            SolvedSurfaceGeometry::Cylinder(cylinder) => Some(Shape::Cylinder(
                cylinder.origin().get(),
                *cylinder.frame().axis().as_raw(),
                cylinder.radius().get(),
            )),
            _ => None,
        }
    };
    match &target.entity {
        PmiTarget::Point { point } => point_shape(point),
        PmiTarget::Vertex { vertex } => {
            let vertex = geometry.vertices.iter().find(|held| held.id == *vertex)?;
            point_shape(&vertex.point)
        }
        PmiTarget::Curve { curve } => curve_shape(curve),
        PmiTarget::Edge { edge } => {
            let edge = geometry.edges.iter().find(|held| held.id == *edge)?;
            curve_shape(edge.curve()?)
        }
        PmiTarget::Surface { surface } => surface_shape(surface),
        PmiTarget::Face { face } => {
            let face = geometry.faces.iter().find(|held| held.id == *face)?;
            surface_shape(&face.surface)
        }
        _ => None,
    }
}
