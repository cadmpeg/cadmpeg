// SPDX-License-Identifier: Apache-2.0
//! A sketch read beside the arena copies of it.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::features::FeatureId;
use cadmpeg_ir::sketches::{Sketch, SketchConstraint, SketchEntity, SketchEntityUse};

use crate::arenas::sketch::{arena_constraint, arena_entity, arena_sketch};
use crate::design::ReadParameter;
use crate::sketch::read::{
    self, frame_value, CurveUse, ReadCurve, ReadEntity, ReadSketch, SketchAxes,
};
use crate::sketch::{SketchInventory, SketchProjection};

pub(crate) struct Projected {
    pub(crate) read: SketchProjection,
    pub(crate) sketches: Vec<Sketch>,
    pub(crate) entities: Vec<SketchEntity>,
    pub(crate) constraints: Vec<SketchConstraint>,
}

impl std::ops::Deref for Projected {
    type Target = SketchProjection;

    fn deref(&self) -> &SketchProjection {
        &self.read
    }
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    inventory: &SketchInventory,
    parameters: &[ReadParameter],
) -> Result<Projected, CodecError> {
    let read = crate::sketch::project(ctx, inventory, parameters)?;
    Ok(Projected {
        sketches: read
            .reads
            .sketches
            .iter()
            .map(|sketch| arena_sketch(sketch, &[]))
            .collect::<Result<_, _>>()?,
        entities: read
            .reads
            .entities
            .iter()
            .filter_map(arena_entity)
            .collect(),
        constraints: read.relations.iter().filter_map(arena_constraint).collect(),
        read,
    })
}

/// The reads that the arena entities copy.
pub(crate) fn entities(copies: &[SketchEntity]) -> &'static [read::ReadEntity] {
    Box::leak(copies.iter().map(entity_read).collect())
}

/// The read that the arena sketch copies.
pub(crate) fn sketch(copy: &Sketch) -> &'static read::ReadSketch {
    Box::leak(Box::new(sketch_read(copy)))
}

pub(crate) fn curve_use(of: &SketchEntityUse) -> CurveUse {
    CurveUse {
        entity: of.entity.clone(),
        reversed: of.reversed,
    }
}

/// The added loops of profiles as the arena sketch holds them.
pub(crate) fn loops(of: &[Vec<SketchEntityUse>]) -> Vec<Vec<CurveUse>> {
    of.iter()
        .map(|uses| uses.iter().map(curve_use).collect())
        .collect()
}

/// The record read of an arena entity a test already built.
pub(crate) fn entity_read(entity: &SketchEntity) -> ReadEntity {
    use cadmpeg_ir::sketches::SketchGeometryDefinition as Definition;
    let curve = match entity.geometry.definition() {
        Definition::Point { position } => ReadCurve::geometric(PlanarCurve::Point(*position)),
        Definition::Line { start, end } => ReadCurve::geometric(PlanarCurve::Line {
            start: *start,
            end: *end,
        }),
        Definition::Circle { center, radius } => ReadCurve::geometric(PlanarCurve::Circle {
            center: *center,
            radius: *radius,
        }),
        Definition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => ReadCurve::geometric(PlanarCurve::Arc {
            center: *center,
            radius: *radius,
            start: *start_angle,
            end: *end_angle,
        }),
        Definition::Ellipse { .. } => ReadCurve::native(cadmpeg_core::nonblank_literal!("ellipse")),
        Definition::Nurbs { curve } => ReadCurve::geometric(PlanarCurve::Nurbs(curve.clone())),
        Definition::Native { native_kind } => ReadCurve::native(native_kind.clone()),
        _ => panic!("test entity has no planar curve"),
    };
    ReadEntity {
        id: entity.id().clone(),
        sketch: entity.sketch.clone(),
        curve,
        construction: entity.construction,
        native_ref: entity.native_ref.clone(),
        endpoint_refs: entity.endpoint_refs.clone(),
    }
}

/// The record read of an arena sketch a test already built.
pub(crate) fn sketch_read(sketch: &Sketch) -> ReadSketch {
    let (origin, normal, u_axis) = sketch.resolved_placement().expect("placed sketch");
    ReadSketch {
        id: sketch.id.clone(),
        owner: FeatureId::mint("inventor:design:feature#sketch-owner").expect("feature id"),
        name: sketch.name.clone(),
        frame: frame_value(origin, normal, u_axis),
        axes: SketchAxes {
            origin,
            normal,
            u_axis,
        },
        profiles: sketch
            .profiles
            .iter()
            .map(|uses| uses.iter().map(curve_use).collect())
            .collect(),
        native_ref: sketch.native_ref.clone(),
    }
}
