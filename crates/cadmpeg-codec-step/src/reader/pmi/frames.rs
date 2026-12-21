// SPDX-License-Identifier: Apache-2.0
//! The frames in which a presentation states its two-dimensional members.

use std::collections::BTreeMap;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::drawings::{DrawingDefinition, DrawingId};
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::{CurveId, PmiId};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::pmi::{DimensionDisplay, Placement, PmiDefinition};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::FiniteVector;

use super::super::geometry::GeometryData;
use super::super::{named_parameter, representation, step_instance_id, RecordExt, ValueExt};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, RawRecord};

/// The difference of unit axis components, and of lengths in millimetres, that
/// stored decimal text makes between equal values.
const AGREEMENT: f64 = 1.0e-9;

/// A presentation whose text has a two-dimensional placement.
pub(in crate::reader) struct FlatPlacement {
    pub(super) annotation: PmiId,
    /// The callout and the occurrences of the presentation.
    pub(super) items: Vec<u64>,
    pub(super) transform: Transform,
    /// Whether the placement states its x axis.
    pub(super) turned: bool,
}

/// The `AXIS2_PLACEMENT_2D` `id` in the plane z = 0, in millimetres, and
/// whether it states its x axis.
pub(super) fn flat_placement(
    exchange: &Exchange,
    geometry: &GeometryData,
    id: u64,
) -> Option<(Transform, bool)> {
    let record = exchange.records().get(id)?;
    let point = named_parameter(record, "AXIS2_PLACEMENT_2D", 1)?.reference()?;
    let [x, y] = pair(exchange, point, "CARTESIAN_POINT")?;
    let scale = geometry.units.length([id, point]).get();
    let direction = named_parameter(record, "AXIS2_PLACEMENT_2D", 2).and_then(ValueExt::reference);
    let [cos, sin] = match direction {
        Some(direction) => {
            let [x, y] = pair(exchange, direction, "DIRECTION")?;
            let length = x.hypot(y);
            [x / length, y / length]
        }
        None => [1.0, 0.0],
    };
    let transform = Transform::affine([
        [cos, -sin, 0.0, x * scale],
        [sin, cos, 0.0, y * scale],
        [0.0, 0.0, 1.0, 0.0],
    ])?;
    Some((transform, direction.is_some()))
}

fn pair(exchange: &Exchange, id: u64, entity: &str) -> Option<[f64; 2]> {
    let record = exchange.records().get(id)?;
    let values = named_parameter(record, entity, 1)?.list()?;
    match values {
        [x, y] => Some([x.number()?, y.number()?]),
        _ => None,
    }
}

fn column(transform: Transform, index: usize) -> [f64; 3] {
    transform.affine_rows().map(|row| row[index])
}

fn dot(left: [f64; 3], right: [f64; 3]) -> f64 {
    left.into_iter().zip(right).map(|(a, b)| a * b).sum()
}

fn difference(left: [f64; 3], right: [f64; 3]) -> [f64; 3] {
    std::array::from_fn(|index| left[index] - right[index])
}

fn plane_coordinates(plane: Transform, point: [f64; 3]) -> Option<FiniteVector<2>> {
    let offset = difference(point, column(plane, 3));
    FiniteVector::new([dot(offset, column(plane, 0)), dot(offset, column(plane, 1))])
}

/// `carrier` as a point of `plane`, moved along its normal to the carrier, and
/// its rotation in the plane. `None` where their normals differ.
pub(super) fn in_plane(plane: Transform, carrier: Transform) -> Option<Placement> {
    let agree = |axis| {
        let difference = difference(column(plane, axis), column(carrier, axis));
        dot(difference, difference).sqrt() <= AGREEMENT
    };
    if !agree(2) {
        return None;
    }
    let rotation = if agree(0) {
        None
    } else {
        let x = column(carrier, 0);
        let sine = dot(x, column(plane, 1));
        Angle::new(sine.portable_atan2(dot(x, column(plane, 0))))
    };
    let normal = column(plane, 2);
    let point = column(carrier, 3);
    let height = dot(difference(point, column(plane, 3)), normal);
    let mut moved = plane;
    if height.abs() > AGREEMENT {
        let mut rows = plane.affine_rows();
        for (row, component) in rows.iter_mut().zip(normal) {
            row[3] += height * component;
        }
        moved = Transform::affine(rows)?;
    }
    Some(Placement::Plane {
        plane: moved,
        at: Some(plane_coordinates(moved, point)?),
        rotation,
    })
}

pub(super) fn unstated_display() -> DimensionDisplay {
    DimensionDisplay {
        number_format: None,
        negated: None,
        line_directions: None,
        anchors: Vec::new(),
        line_at: None,
    }
}

/// The vertices of the one polyline `curves` holds, in the plane of
/// `placement`.
pub(super) fn leader_path(
    ir: &CadIr,
    placement: Option<&Placement>,
    curves: &[CurveId],
) -> Option<Vec<FiniteVector<2>>> {
    let Some(Placement::Plane { plane, .. }) = placement else {
        return None;
    };
    let [curve] = curves else {
        return None;
    };
    let curve = ir.geometry.curves.iter().find(|row| row.id == *curve)?;
    let points = match curve.geometry.solved()? {
        SolvedCurveGeometry::Nurbs(curve) if curve.degree() == 1 && curve.weights().is_none() => {
            curve.control_points()
        }
        SolvedCurveGeometry::Polyline(curve) => curve.points().collect(),
        _ => return None,
    };
    points
        .into_iter()
        .map(|point| {
            let point = point.get();
            let point = [point.x, point.y, point.z];
            let height = dot(difference(point, column(*plane, 3)), column(*plane, 2));
            (height.abs() <= AGREEMENT)
                .then(|| plane_coordinates(*plane, point))
                .flatten()
        })
        .collect()
}

/// Whether `target` lies at the last point of `path` and not at its first.
pub(super) fn nearer_to_end(
    path: &[FiniteVector<2>],
    placement: Option<&Placement>,
    target: Transform,
) -> bool {
    let Some(Placement::Plane { plane, .. }) = placement else {
        return false;
    };
    let Some(target) = plane_coordinates(*plane, column(target, 3)) else {
        return false;
    };
    let distance = |point: Option<&FiniteVector<2>>| {
        point.map_or(f64::INFINITY, |point| {
            let [x, y] = *point.as_raw();
            let [u, v] = *target.as_raw();
            (x - u).hypot(y - v)
        })
    };
    distance(path.last()) < distance(path.first())
}

/// The sheet or the view that lists an annotation.
struct Frame {
    id: DrawingId,
    axes: Option<Axes>,
}

/// The axes of the frame in the coordinates that the annotation is listed in.
#[derive(Clone, Copy)]
struct Axes {
    origin: [f64; 2],
    /// The turn from the listed coordinates to the frame.
    turn: f64,
}

/// The one turn at which sheets list each view.
fn turns(ir: &CadIr) -> BTreeMap<&DrawingId, Option<f64>> {
    let mut turns = BTreeMap::new();
    for drawing in &ir.model.drawings {
        let DrawingDefinition::Sheet(sheet) = &drawing.definition else {
            continue;
        };
        for placed in &sheet.items {
            let turn = placed.rotation.map_or(0.0, Angle::get);
            turns
                .entry(&placed.drawing)
                .and_modify(|known: &mut Option<f64>| {
                    *known = known.filter(|known| (known - turn).abs() <= AGREEMENT);
                })
                .or_insert(Some(turn));
        }
    }
    turns
}

/// Places each presentation with a two-dimensional text on the one sheet or
/// view that lists it. `corners` are the lower-left corners of the sheets.
pub(in crate::reader) fn place_on_drawings(
    exchange: &Exchange,
    corners: &BTreeMap<u64, [f64; 2]>,
    flat: &[FlatPlacement],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    if flat.is_empty() {
        return;
    }
    let drawings = ir
        .model
        .drawings
        .iter()
        .filter_map(|drawing| Some((step_instance_id(drawing.id.as_str())?, drawing.id.clone())))
        .collect::<BTreeMap<_, _>>();
    let frames = frames(exchange, corners, &drawings, &turns(ir));
    let annotations = ir
        .model
        .pmi
        .iter()
        .enumerate()
        .map(|(i, row)| (row.id.clone(), i))
        .collect::<BTreeMap<_, _>>();
    for presentation in flat {
        let mut listed = presentation
            .items
            .iter()
            .flat_map(|item| frames.get(item).into_iter().flatten());
        let frame = match (listed.next(), listed.next()) {
            (Some(frame), None) => frame,
            (frame, _) => {
                losses.push(StepLossCode::PmiDrawingFrameUnstated.note(format!(
                    "presentation {} has a two-dimensional placement and {} sheet or view lists it; it states no placement",
                    presentation.annotation,
                    if frame.is_some() { "more than one" } else { "no" },
                )));
                continue;
            }
        };
        if frame.axes.is_none() {
            losses.push(StepLossCode::PmiDrawingFrameUnstated.note(format!(
                "presentation {} is in coordinates whose axes on {} are not read, or are not the same for each listing; it states no point there",
                presentation.annotation, frame.id,
            )));
        }
        let at = frame.axes.and_then(|Axes { origin, turn }| {
            let [x, y, _] = column(presentation.transform, 3);
            let [x, y] = [x - origin[0], y - origin[1]];
            let (sin, cos) = turn.portable_sin_cos();
            FiniteVector::new([cos * x - sin * y, sin * x + cos * y])
        });
        let [cos, sin, _] = column(presentation.transform, 0);
        let turned = |turn: f64| presentation.turned || turn != 0.0;
        let rotation = frame
            .axes
            .filter(|axes| turned(axes.turn))
            .and_then(|axes| {
                let (turn_sin, turn_cos) = axes.turn.portable_sin_cos();
                let (sin, cos) = (
                    sin * turn_cos + cos * turn_sin,
                    cos * turn_cos - sin * turn_sin,
                );
                Angle::new(sin.portable_atan2(cos))
            });
        let annotation = annotations
            .get(&presentation.annotation)
            .and_then(|&i| ir.model.pmi.get_mut(i));
        if let Some(PmiDefinition::Presentation(definition)) =
            annotation.map(|annotation| &mut annotation.definition)
        {
            definition.placement = Some(Placement::Drawing {
                on: frame.id.clone(),
                at,
                rotation,
            });
        }
    }
}

fn is_sheet(record: &RawRecord) -> bool {
    record.partial("DRAWING_SHEET_REVISION").is_some()
        || record.partial("PRESENTATION_AREA").is_some()
}

/// The frames that list each annotation: a sheet or a view by its own items,
/// and a view by the two-dimensional draughting model its camera images.
fn frames(
    exchange: &Exchange,
    corners: &BTreeMap<u64, [f64; 2]>,
    drawings: &BTreeMap<u64, DrawingId>,
    turns: &BTreeMap<&DrawingId, Option<f64>>,
) -> BTreeMap<u64, Vec<Frame>> {
    let mut frames = BTreeMap::<u64, Vec<Frame>>::new();
    for (&id, record) in exchange.records() {
        let sheet = is_sheet(record);
        if !sheet && record.partial("PRESENTATION_VIEW").is_none() {
            continue;
        }
        let (Some(drawing), Some(items)) = (drawings.get(&id), items_of(record)) else {
            continue;
        };
        let axes = if sheet {
            corners.get(&id).map(|&origin| Axes { origin, turn: 0.0 })
        } else {
            turns
                .get(drawing)
                .copied()
                .unwrap_or(Some(0.0))
                .map(|turn| Axes {
                    origin: [0.0; 2],
                    turn,
                })
        };
        for item in items {
            let rows = frames.entry(item).or_default();
            rows.push(Frame {
                id: drawing.clone(),
                axes,
            });
            for item in imaged_items(exchange, item) {
                let rows = frames.entry(item).or_default();
                rows.push(Frame {
                    id: drawing.clone(),
                    axes: None,
                });
            }
        }
    }
    frames
}

fn items_of(record: &RawRecord) -> Option<Vec<u64>> {
    let items = representation::item_values(record)
        .or_else(|| record.parameter(1).and_then(ValueExt::list))?;
    Some(items.iter().filter_map(ValueExt::reference).collect())
}

/// The items of the draughting model that the mapped item `item` images.
fn imaged_items(exchange: &Exchange, item: u64) -> Vec<u64> {
    let mapped = exchange.records().get(item).and_then(|record| {
        let source = match record.simple_name() {
            Some("MAPPED_ITEM" | "CAMERA_IMAGE" | "CAMERA_IMAGE_2D_WITH_SCALE") => {
                record.parameter(1)
            }
            Some(_) => None,
            None => named_parameter(record, "MAPPED_ITEM", 0),
        };
        let map = exchange.records().get(source?.reference()?)?;
        let representation = match map.partial("REPRESENTATION_MAP") {
            Some(partial) => partial.parameters.get(1),
            None => map.parameter(1),
        };
        let model = exchange.records().get(representation?.reference()?)?;
        model.partial("DRAUGHTING_MODEL")?;
        items_of(model)
    });
    mapped.unwrap_or_default()
}
