// SPDX-License-Identifier: Apache-2.0
//! The stored records that carry an edited sketch entity curve.

#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::{BTreeMap, HashMap};
use std::hash::Hash;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, EntityDefinition, Planar, PlanarCurve, SketchEntity, SketchSpace, Spatial,
    SpatialCurve,
};
use cadmpeg_ir::document::Design;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::scalar::FinitePoint3;

use super::{Edit, Patcher, Unwritable};
use crate::design_read::sketches::{EllipseRadii, SketchGeometry, SketchGeometryDefinition};
use crate::design_read::spatial_sketches::{
    SpatialSketchGeometry, SpatialSketchGeometryDefinition,
};
use crate::design_read::DesignRead;
use crate::writer::patch::sketch_write::patch_line_profile;
use crate::writer::write_prepare::patch_spatial_sketch;

fn set_curve<S: SketchSpace>(definition: &mut EntityDefinition<S>, value: S::Curve) {
    match definition {
        EntityDefinition::Free(curve) => *curve = value,
        EntityDefinition::Defined { solved, .. } => *solved = Some(value),
    }
}

/// The entities of a design by their ids.
type Entities<'a, S> = HashMap<&'a <S as SketchSpace>::Entity, &'a SketchEntity<S>>;

/// What the patch of an edited entity needs of one kind of sketch.
trait PatchedSpace: SketchSpace<Sketch: Ord, Entity: Eq + Hash + AsRef<Identity>> + Sized {
    const ARENA: &'static str;
    /// The curve as the stored records hold it.
    type Geometry;

    fn entities(design: &Design) -> &[SketchEntity<Self>];
    fn entities_mut(design: &mut Design) -> &mut [SketchEntity<Self>];
    fn edit(id: Self::Entity) -> Edit;
    fn geometry(curve: &Self::Curve) -> Option<Self::Geometry>;
    /// The place in the read of the stored records of each entity.
    fn sources(read: &DesignRead) -> HashMap<Self::Entity, usize>;
    fn slot(read: &mut DesignRead, at: usize) -> &mut Self::Geometry;
    /// Whether an entity that no record holds follows from the entities it
    /// bounds.
    fn follows(id: &Self::Entity, curve: &Self::Curve, read: &Entities<'_, Self>) -> bool;
    fn write(
        patcher: &mut Patcher<'_>,
        sketch: &Self::Sketch,
        previous: &[(usize, Self::Geometry)],
    ) -> Result<(), CodecError>;
}

/// The parts of [`PatchedSpace`] that name the arena alone.
macro_rules! arena {
    ($arena:ident, $edit:ident, $geometry:ty) => {
        const ARENA: &'static str = stringify!($arena);
        type Geometry = $geometry;

        fn entities(design: &Design) -> &[SketchEntity<Self>] {
            &design.$arena
        }

        fn entities_mut(design: &mut Design) -> &mut [SketchEntity<Self>] {
            &mut design.$arena
        }

        fn edit(id: Self::Entity) -> Edit {
            Edit::$edit(id)
        }

        fn sources(read: &DesignRead) -> HashMap<Self::Entity, usize> {
            let entities = read.$arena.iter().enumerate().rev();
            entities
                .map(|(at, entity)| (entity.id().clone(), at))
                .collect()
        }

        fn slot(read: &mut DesignRead, at: usize) -> &mut Self::Geometry {
            &mut read.$arena[at].geometry
        }
    };
}

impl PatchedSpace for Planar {
    arena!(sketch_entities, EntityGeometry, SketchGeometry);

    fn geometry(curve: &PlanarCurve) -> Option<SketchGeometry> {
        planar_geometry(curve)
    }

    fn follows(id: &SketchEntityId, curve: &PlanarCurve, read: &Entities<'_, Self>) -> bool {
        let PlanarCurve::Point(position) = curve else {
            return false;
        };
        let Some(entity) = read.get(id) else {
            return false;
        };
        !entity.roles.is_empty()
            && entity.roles.iter().all(|role| {
                read.get(&role.of)
                    .and_then(|entity| entity.definition.solved_curve()?.role_point(&role.role))
                    .is_some_and(|at| near(at.get(), position.get()))
            })
    }

    fn write(
        patcher: &mut Patcher<'_>,
        sketch: &SketchId,
        previous: &[(usize, SketchGeometry)],
    ) -> Result<(), CodecError> {
        patch_line_profile(
            &patcher.source,
            previous,
            sketch,
            &mut patcher.native,
            patcher.ctx,
            Some(&patcher.image.scan),
        )
    }
}

impl PatchedSpace for Spatial {
    arena!(
        spatial_sketch_entities,
        SpatialEntityGeometry,
        SpatialSketchGeometry
    );

    fn geometry(curve: &SpatialCurve) -> Option<SpatialSketchGeometry> {
        spatial_geometry(curve)
    }

    fn follows(_: &SpatialSketchEntityId, _: &SpatialCurve, _: &Entities<'_, Self>) -> bool {
        false
    }

    fn write(
        patcher: &mut Patcher<'_>,
        sketch: &SpatialSketchId,
        _previous: &[(usize, SpatialSketchGeometry)],
    ) -> Result<(), CodecError> {
        patch_spatial_sketch(&patcher.source, sketch, &mut patcher.native)
    }
}

impl Patcher<'_> {
    pub(super) fn sketches(&mut self) -> Result<(), CodecError> {
        self.sketches_of::<Planar>()?;
        self.sketches_of::<Spatial>()
    }

    fn sketches_of<S: PatchedSpace>(&mut self) -> Result<(), CodecError> {
        let stored = S::entities(&self.stored.design);
        let read = S::entities(&self.read.design).iter().rev();
        let read = read.map(|entity| (&entity.id, entity));
        let read = read.collect::<Entities<'_, S>>();
        let mut sketches = BTreeMap::<&S::Sketch, Vec<(usize, &S::Curve)>>::new();
        for (at, before) in stored.iter().enumerate() {
            let edited = read
                .get(&before.id)
                .and_then(|entity| entity.definition.solved_curve())
                .filter(|edited| before.definition.solved_curve() != Some(*edited));
            if let Some(edited) = edited {
                sketches
                    .entry(&before.sketch)
                    .or_default()
                    .push((at, edited));
            }
        }
        if sketches.is_empty() {
            return Ok(());
        }
        let sources = S::sources(&self.source);
        for (sketch, edits) in sketches {
            let curves = edits
                .iter()
                .map(|(at, curve)| (&stored[*at].id, *curve))
                .collect::<Vec<_>>();
            let written = self.write_sketch::<S>(sketch, &curves, &sources, &read);
            for (at, curve) in edits {
                let id = &stored[at].id;
                if written.is_ok() {
                    let replayed = &mut S::entities_mut(&mut self.replayed.design)[at];
                    set_curve(&mut replayed.definition, curve.clone());
                    self.shaped.push((None, id.as_ref().as_str().to_owned()));
                }
                self.settle(
                    S::edit(id.clone()),
                    (S::ARENA, id.as_ref().as_str(), ".definition"),
                    written.clone(),
                )?;
            }
        }
        Ok(())
    }

    fn write_sketch<S: PatchedSpace>(
        &mut self,
        sketch: &S::Sketch,
        curves: &[(&S::Entity, &S::Curve)],
        sources: &HashMap<S::Entity, usize>,
        read: &Entities<'_, S>,
    ) -> Result<(), Unwritable> {
        let mut changes = Vec::new();
        for (id, curve) in curves {
            let Some(&at) = sources.get(*id) else {
                if S::follows(id, curve, read) {
                    continue;
                }
                return Err("no stored record holds the entity".into());
            };
            let geometry = S::geometry(curve).ok_or("the stored records hold no such curve")?;
            changes.push((at, geometry));
        }
        for (at, geometry) in &mut changes {
            std::mem::swap(S::slot(&mut self.source, *at), geometry);
        }
        let result = S::write(self, sketch, &changes);
        for (at, geometry) in changes.into_iter().rev() {
            *S::slot(&mut self.source, at) = geometry;
        }
        Ok(result?)
    }
}

const COINCIDENT: f64 = 1.0e-9;

fn near(left: Point2, right: Point2) -> bool {
    let scale = [left.u, left.v, right.u, right.v]
        .into_iter()
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    (left.u - right.u).abs() <= COINCIDENT * scale && (left.v - right.v).abs() <= COINCIDENT * scale
}

fn planar_geometry(curve: &PlanarCurve) -> Option<SketchGeometry> {
    use SketchGeometryDefinition as Definition;
    let definition = match curve {
        PlanarCurve::Point(position) => Definition::Point {
            position: *position,
        },
        PlanarCurve::Line { start, end } => Definition::Line {
            start: *start,
            end: *end,
        },
        PlanarCurve::Circle { center, radius } => Definition::Circle {
            center: *center,
            radius: *radius,
        },
        PlanarCurve::Arc {
            center,
            radius,
            start,
            end,
        } => Definition::Arc {
            center: *center,
            radius: *radius,
            start_angle: *start,
            end_angle: *end,
        },
        PlanarCurve::Ellipse {
            center,
            major,
            radii: [major_radius, minor_radius],
            range,
        } => {
            let [u, v] = major.get();
            Definition::Ellipse {
                center: *center,
                major_angle: Angle::new(v.portable_atan2(u))?,
                radii: EllipseRadii {
                    major_radius: *major_radius,
                    minor_radius: *minor_radius,
                },
                bounds: *range,
            }
        }
        PlanarCurve::Nurbs(curve) => Definition::Nurbs {
            curve: curve.clone(),
        },
        _ => return None,
    };
    SketchGeometry::from_parts(definition).ok()
}

fn spatial_geometry(curve: &SpatialCurve) -> Option<SpatialSketchGeometry> {
    match curve {
        SpatialCurve::Point(position) => {
            SpatialSketchGeometry::try_from(SpatialSketchGeometryDefinition::Point {
                position: position.get(),
            })
            .ok()
        }
        SpatialCurve::Bounded(BoundedCurve {
            carrier: InlineCurve::Line(line),
            range: Some(range),
        }) => {
            let (origin, direction) = (line.origin().get(), *line.direction().as_raw());
            let at = |parameter: f64| {
                FinitePoint3::new(Point3::new(
                    origin.x + direction.x * parameter,
                    origin.y + direction.y * parameter,
                    origin.z + direction.z * parameter,
                ))
            };
            let [start, end] = range.endpoints();
            SpatialSketchGeometry::try_line_from_parts(at(start)?, at(end)?).ok()
        }
        SpatialCurve::Bounded(_) => None,
    }
}
