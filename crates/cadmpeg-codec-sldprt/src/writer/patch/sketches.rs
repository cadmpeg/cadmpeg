// SPDX-License-Identifier: Apache-2.0
//! The stored records that carry an edited sketch entity curve.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ops::sketch::{
    BoundedCurve, DefiningRole, EntityDefinition, PlanarCurve, SketchSpace, SpatialCurve,
};
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::geometry::InlineCurve;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::Angle;
use cadmpeg_ir::sketches::{SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId};

use super::{Edit, Patcher, Unwritable};
use crate::design_read::sketches::{EllipseRadii, SketchGeometry, SketchGeometryDefinition};
use crate::design_read::spatial_sketches::{
    SpatialSketchGeometry, SpatialSketchGeometryDefinition,
};
use crate::resolved_features::sketch_write::patch_line_profile;
use crate::resolved_features::write_prepare::patch_spatial_sketch;

/// The solved curve of an entity.
fn curve<S: SketchSpace>(definition: &EntityDefinition<S>) -> Option<&S::Curve> {
    match definition {
        EntityDefinition::Free(curve) => Some(curve),
        EntityDefinition::Defined { solved, .. } => solved.as_ref(),
    }
}

/// Replaces the solved curve of an entity.
fn set_curve<S: SketchSpace>(definition: &mut EntityDefinition<S>, value: S::Curve) {
    match definition {
        EntityDefinition::Free(curve) => *curve = value,
        EntityDefinition::Defined { solved, .. } => *solved = Some(value),
    }
}

impl Patcher<'_> {
    /// The curves that differ, sketch by sketch: a sketch's records carry
    /// all of its edited curves or none.
    pub(super) fn sketches(&mut self) -> Result<(), CodecError> {
        let (read, stored) = (&self.read.design, &self.stored.design);
        let mut planar = BTreeMap::<&SketchId, Vec<(usize, &PlanarCurve)>>::new();
        for (at, before) in stored.sketch_entities.iter().enumerate() {
            let edited = read
                .sketch_entities
                .iter()
                .find(|entity| entity.id == before.id)
                .and_then(|entity| curve(&entity.definition))
                .filter(|edited| curve(&before.definition) != Some(*edited));
            if let Some(edited) = edited {
                planar.entry(&before.sketch).or_default().push((at, edited));
            }
        }
        let mut spatial = BTreeMap::<&SpatialSketchId, Vec<(usize, &SpatialCurve)>>::new();
        for (at, before) in stored.spatial_sketch_entities.iter().enumerate() {
            let edited = read
                .spatial_sketch_entities
                .iter()
                .find(|entity| entity.id == before.id)
                .and_then(|entity| curve(&entity.definition))
                .filter(|edited| curve(&before.definition) != Some(*edited));
            if let Some(edited) = edited {
                spatial
                    .entry(&before.sketch)
                    .or_default()
                    .push((at, edited));
            }
        }
        for (sketch, edits) in planar {
            let curves = edits
                .iter()
                .map(|(at, curve)| (&stored.sketch_entities[*at].id, *curve))
                .collect::<Vec<_>>();
            let written = self.write_planar(sketch, &curves);
            for (at, curve) in edits {
                let id = &stored.sketch_entities[at].id;
                if written.is_ok() {
                    set_curve(
                        &mut self.replayed.design.sketch_entities[at].definition,
                        curve.clone(),
                    );
                    self.shaped.push((None, id.as_str().to_owned()));
                }
                self.settle(
                    Edit::EntityGeometry(id.clone()),
                    format!("design.sketch_entities[{id}].definition"),
                    written.clone(),
                )?;
            }
        }
        for (sketch, edits) in spatial {
            let curves = edits
                .iter()
                .map(|(at, curve)| (&stored.spatial_sketch_entities[*at].id, *curve))
                .collect::<Vec<_>>();
            let written = self.write_spatial(sketch, &curves);
            for (at, curve) in edits {
                let id = &stored.spatial_sketch_entities[at].id;
                if written.is_ok() {
                    set_curve(
                        &mut self.replayed.design.spatial_sketch_entities[at].definition,
                        curve.clone(),
                    );
                    self.shaped.push((None, id.as_str().to_owned()));
                }
                self.settle(
                    Edit::SpatialEntityGeometry(id.clone()),
                    format!("design.spatial_sketch_entities[{id}].definition"),
                    written.clone(),
                )?;
            }
        }
        Ok(())
    }

    /// Writes `curves` to the records of the planar sketch `sketch`.
    fn write_planar(
        &mut self,
        sketch: &SketchId,
        curves: &[(&SketchEntityId, &PlanarCurve)],
    ) -> Result<(), Unwritable> {
        let mut source = self.source.clone();
        for (id, curve) in curves {
            let Some(entity) = source
                .sketch_entities
                .iter_mut()
                .find(|entity| entity.id() == *id)
            else {
                if self.ends_curve(id, curve) {
                    continue;
                }
                return Err("no stored record holds the entity".into());
            };
            entity.geometry =
                planar_geometry(curve).ok_or("the stored records hold no such curve")?;
        }
        let mut native = self.native.clone();
        patch_line_profile(
            &source,
            sketch,
            &mut native,
            self.ctx,
            Some(&self.image.scan),
        )?;
        self.native = native;
        self.source = source;
        Ok(())
    }

    /// Whether `point`, the edited point `id`, is where the document has the
    /// end or the center of each curve it defines. A record that only curves
    /// name holds no entity, and moves with them.
    fn ends_curve(&self, id: &SketchEntityId, point: &PlanarCurve) -> bool {
        let PlanarCurve::Point(position) = point else {
            return false;
        };
        let entities = &self.read.design.sketch_entities;
        let Some(entity) = entities.iter().find(|entity| entity.id == *id) else {
            return false;
        };
        !entity.roles.is_empty()
            && entity.roles.iter().all(|role| {
                entities
                    .iter()
                    .find(|entity| entity.id == role.of)
                    .and_then(|entity| locus(curve(&entity.definition)?, &role.role))
                    .is_some_and(|at| near(at, position.get()))
            })
    }

    /// Writes `curves` to the records of the spatial sketch `sketch`.
    fn write_spatial(
        &mut self,
        sketch: &SpatialSketchId,
        curves: &[(&SpatialSketchEntityId, &SpatialCurve)],
    ) -> Result<(), Unwritable> {
        let mut source = self.source.clone();
        for (id, curve) in curves {
            let entity = source
                .spatial_sketch_entities
                .iter_mut()
                .find(|entity| entity.id() == *id)
                .ok_or("no stored record holds the entity")?;
            entity.geometry =
                spatial_geometry(curve).ok_or("the stored records hold no such curve")?;
        }
        let mut native = self.native.clone();
        patch_spatial_sketch(&source, sketch, &mut native)?;
        self.native = native;
        self.source = source;
        Ok(())
    }
}

/// The relative distance up to which two points are one.
const COINCIDENT: f64 = 1.0e-9;

fn near(left: Point2, right: Point2) -> bool {
    let scale = [left.u, left.v, right.u, right.v]
        .into_iter()
        .fold(1.0_f64, |scale, value| scale.max(value.abs()));
    (left.u - right.u).abs() <= COINCIDENT * scale && (left.v - right.v).abs() <= COINCIDENT * scale
}

/// The point of `curve` that `role` names.
fn locus(curve: &PlanarCurve, role: &DefiningRole) -> Option<Point2> {
    match (curve, role) {
        (PlanarCurve::Line { start, .. }, DefiningRole::Start) => Some(start.get()),
        (PlanarCurve::Line { end, .. }, DefiningRole::End) => Some(end.get()),
        (
            PlanarCurve::Circle { center, .. }
            | PlanarCurve::Arc { center, .. }
            | PlanarCurve::Ellipse { center, .. },
            DefiningRole::Center,
        ) => Some(center.get()),
        (
            PlanarCurve::Arc {
                center,
                radius,
                start,
                end,
            },
            DefiningRole::Start | DefiningRole::End,
        ) => {
            let angle = match role {
                DefiningRole::Start => start.get(),
                _ => end.get(),
            };
            let center = center.get();
            Some(Point2 {
                u: center.u + radius.get() * angle.portable_cos(),
                v: center.v + radius.get() * angle.portable_sin(),
            })
        }
        _ => None,
    }
}

/// The decoder's form of a planar curve the stored records hold.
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

/// The decoder's form of a spatial curve the stored records hold.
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
