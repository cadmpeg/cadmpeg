// SPDX-License-Identifier: Apache-2.0
//! A job's workpieces and its stock.

use std::collections::HashMap;

use cadmpeg_ir::design::selection::{NativeOwner, Picked};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::{SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::process::setup::WorkpieceSetup;
use cadmpeg_ir::process::stock::{BoxAlignment, BoxOffsets, StockPlacement, StockRule, StockShape};
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::SourceObjectAssociation;

use super::parameter::{Fields, Parameters};
use super::selection::{object_pick, set_selection};
use super::source;
use super::tool::positive;
use crate::native::ObjectRecord;

/// The distance within which two stored coordinates agree.
const COORDINATE: f64 = 1e-6;

/// The difference within which two terms of a stored rotation agree.
const ROTATION: f64 = 1e-9;

/// The properties of a clone that place or build its shape, whose result is
/// the stored placement and shape.
const CLONE: [&str; 14] = [
    "AttacherEngine",
    "AttacherType",
    "AttachmentOffset",
    "AttachmentSupport",
    "ForceCompound",
    "Fuse",
    "MapMode",
    "MapPathParameter",
    "MapReversed",
    "Objects",
    "PathResource",
    "Scale",
    "Support",
    "Base",
];

/// The workpieces of one setup, by the object a pick names.
#[derive(Default)]
pub(super) struct Workpieces<'a> {
    pub(super) setups: Vec<WorkpieceSetup>,
    places: HashMap<&'a str, Place>,
    clones: Vec<(&'a ObjectRecord, Option<Transform>)>,
}

/// The place of a model clone among the setup's workpieces, and the design
/// record it clones.
pub(super) struct Place {
    pub(super) index: u32,
    pub(super) source: Option<NativeOwner>,
    pub(super) pick: Picked,
}

impl Workpieces<'_> {
    pub(super) fn place(&self, object: &ObjectRecord) -> Option<&Place> {
        self.places.get(object.id().as_str())
    }
}

/// The clones that a job's `Model` group places.
pub(super) fn models<'a>(parameters: &Parameters<'a>, job: &ObjectRecord) -> Vec<&'a ObjectRecord> {
    parameters
        .graph
        .link(job, "Model")
        .map_or_else(Vec::new, |model| parameters.graph.links(model, "Group"))
}

/// Reads the clones a job places. `rest` reads the values of a clone that no
/// field of the setup takes.
pub(super) fn workpieces<'a>(
    parameters: &mut Parameters<'a>,
    models: &[&'a ObjectRecord],
    rest: &mut dyn FnMut(&mut Fields<'_, 'a>),
    unstated: &mut bool,
) -> Workpieces<'a> {
    let mut workpieces = Workpieces::default();
    for clone in models {
        let clone: &'a ObjectRecord = clone;
        let targets = parameters.graph.links(clone, "Objects");
        let picks = targets
            .iter()
            .filter_map(|target| object_pick(&parameters.graph, target))
            .collect::<Vec<_>>();
        let source = match targets.as_slice() {
            [target] => parameters.graph.design(target).cloned(),
            _ => None,
        };
        let mut fields = Fields::new(parameters, clone);
        let Some((selection, pick)) = picks
            .first()
            .cloned()
            .and_then(|pick| Some((set_selection(picks)?, pick)))
        else {
            fields.charge("the model names no object that the job machines");
            *unstated = true;
            continue;
        };
        let placement = fields.placement();
        if !unscaled(&fields) {
            fields.charge("a scaled clone is a workpiece no setup places");
        }
        for name in CLONE {
            fields.take(name);
        }
        rest(&mut fields);
        *unstated |= fields.unstated;
        let Ok(index) = u32::try_from(workpieces.setups.len()) else {
            continue;
        };
        workpieces.setups.push(WorkpieceSetup {
            workpiece: selection,
            placement,
        });
        workpieces.places.insert(
            clone.id(),
            Place {
                index,
                source,
                pick,
            },
        );
        workpieces.clones.push((clone, placement));
    }
    workpieces
}

fn unscaled(fields: &Fields<'_, '_>) -> bool {
    fields
        .property("Scale")
        .and_then(source::vector)
        .is_none_or(|scale| scale.iter().all(|factor| (factor - 1.0).abs() < COORDINATE))
}

/// The stock a job links.
pub(super) fn stock(
    ir: &CadIr,
    fields: &mut Fields<'_, '_>,
    workpieces: &Workpieces<'_>,
) -> Option<StockRule> {
    let class = fields.parameters.graph.class(fields.object);
    match class.map_or("", |class| class.name) {
        "StockFromBase" => {
            let mut side = |names: [&str; 3]| names.map(|name| fields.dimension(name, Length::new));
            let offsets = BoxOffsets {
                low: side(["ExtXneg", "ExtYneg", "ExtZneg"]),
                high: side(["ExtXpos", "ExtYpos", "ExtZpos"]),
            };
            fields.take("Base");
            let placement = fields.placement();
            if placement.is_some_and(|placement| moved(ir, workpieces, placement)) {
                fields.charge(
                    "the stock's placement moves it off the model's box, and the rule states no \
                     placement",
                );
            }
            Some(StockRule::Relative(offsets))
        }
        "StockCreateBox" => {
            let size = ["Length", "Width", "Height"].map(|name| fields.dimension(name, positive));
            Some(StockRule::Fixed {
                shape: StockShape::Box { size },
                placement: fixed(fields),
            })
        }
        "StockCreateCylinder" => {
            let diameter = fields.derived(
                &["Radius"],
                "2 * {0}",
                Quantity::LENGTH,
                |values| 2.0 * values[0],
                positive,
            );
            let length = fields.dimension("Height", positive);
            Some(StockRule::Fixed {
                shape: StockShape::Cylinder { diameter, length },
                placement: fixed(fields),
            })
        }
        _ => solid(fields),
    }
}

fn fixed(fields: &mut Fields<'_, '_>) -> StockPlacement {
    let Some(placement) = fields.placement() else {
        fields.charge("the stock stores no placement");
        let side = || BoxAlignment {
            side: None,
            offset: None,
        };
        return StockPlacement::Aligned([side(), side(), side()]);
    };
    StockPlacement::Transform(placement)
}

/// A stock that clones a solid of the document.
fn solid(fields: &mut Fields<'_, '_>) -> Option<StockRule> {
    let graph = &fields.parameters.graph;
    let targets = graph.links(fields.object, "Objects");
    let picks = targets
        .iter()
        .filter_map(|target| object_pick(graph, target))
        .collect::<Vec<_>>();
    let at = |object: &ObjectRecord| {
        graph
            .property(object, "Placement")
            .and_then(source::placement)
    };
    let follows = targets.iter().all(|target| at(target) == at(fields.object));
    let selection = (!picks.is_empty())
        .then(|| set_selection(picks))
        .flatten()
        .filter(|_| fields.text("PathResource") == Some("Stock"));
    let Some(selection) = selection else {
        fields.charge("the stock is of no kind that the reader reads");
        return None;
    };
    for name in CLONE {
        fields.take(name);
    }
    fields.placement();
    if !follows || !unscaled(fields) {
        fields.charge(
            "the stock's clone moves or scales its solid, and the rule states no placement",
        );
    }
    Some(StockRule::Solid(selection))
}

/// Whether `placement` sets the corner of a box stock off the low corner of
/// the models' bounds, or turns the box. Where the stored geometry does not
/// decide, the stock is the models' box.
fn moved(ir: &CadIr, workpieces: &Workpieces<'_>, placement: Transform) -> bool {
    let rows = placement.affine_rows();
    let identity = Transform::identity().affine_rows();
    let turned = (0..3).any(|row| {
        (0..3).any(|column| (rows[row][column] - identity[row][column]).abs() > ROTATION)
    });
    if turned {
        return true;
    }
    let Some((inner, outer)) = low_corner(ir, workpieces) else {
        return false;
    };
    (0..3).any(|axis| {
        let at = rows[axis][3];
        at > inner[axis] + COORDINATE || at < outer[axis] - COORDINATE
    })
}

/// The low corner of the models' bounds lies at or below the first corner on
/// each axis, and at or above the second.
fn low_corner(ir: &CadIr, workpieces: &Workpieces<'_>) -> Option<([f64; 3], [f64; 3])> {
    let mut inner = [f64::INFINITY; 3];
    let mut outer = [f64::INFINITY; 3];
    for (clone, placement) in &workpieces.clones {
        let of = |source: &Option<SourceObjectAssociation>| {
            source
                .as_ref()
                .is_some_and(|source| source.object_id.as_str() == clone.id())
        };
        let place = |point: Point3| placement.unwrap_or_default().apply_point(point);
        for point in &ir.geometry.points {
            if of(&point.source_object) {
                let point = place(*point.position())?;
                for (axis, at) in [point.x, point.y, point.z].into_iter().enumerate() {
                    inner[axis] = inner[axis].min(at);
                    outer[axis] = outer[axis].min(at);
                }
            }
        }
        for curve in &ir.geometry.curves {
            if of(&curve.source_object) {
                match curve.geometry.solved() {
                    Some(SolvedCurveGeometry::Line(_)) => {}
                    Some(SolvedCurveGeometry::Circle(circle)) => {
                        let center = place(*circle.center())?;
                        for (axis, at) in [center.x, center.y, center.z].into_iter().enumerate() {
                            outer[axis] = outer[axis].min(at - circle.radius().get());
                        }
                    }
                    _ => outer = [f64::NEG_INFINITY; 3],
                }
            }
        }
        for surface in &ir.geometry.surfaces {
            let flat = matches!(
                surface.geometry.solved(),
                Some(
                    SolvedSurfaceGeometry::Plane(_)
                        | SolvedSurfaceGeometry::Cylinder(_)
                        | SolvedSurfaceGeometry::Cone(_)
                )
            );
            if of(&surface.source_object) && !flat {
                outer = [f64::NEG_INFINITY; 3];
            }
        }
    }
    inner
        .iter()
        .all(|at| at.is_finite())
        .then_some((inner, outer))
}
