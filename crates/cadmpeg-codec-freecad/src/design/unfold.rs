// SPDX-License-Identifier: Apache-2.0
//! The flat pattern of the `SheetMetal` add-on: a Python feature of class
//! `SMUnfold` that unfolds a sheet about one of its faces
//! (`docs/formats/freecad_fcstd.md` §8).

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;

use super::bend::Bend;
use super::bend_wall::{self, holds, StoredShapes, EPS_PERPENDICULAR, EPS_VERTEX_MM};
use super::body::ReadBody;
use super::feature::ReadFeature;
use super::operand::{Links, ReadSelection, ReadTarget};
use super::{property, ObjectRecord, PropertyRecord};

/// A flat pattern, or why it stays native.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ReadUnfold {
    /// The scalar properties of the object, by name.
    pub(super) parameters: BTreeMap<NonBlankString, String>,
    pub(super) flat: Result<ReadFlat, &'static str>,
}

#[derive(Debug, Clone, PartialEq)]
pub(super) struct ReadFlat {
    /// The `baseObject` property: the face that stays in place.
    pub(super) face: ReadSelection,
    pub(super) k_factor: FiniteReal,
    /// Whether the object draws the flat pattern in sketches of the document.
    pub(super) sketches: bool,
}

impl ReadFlat {
    /// The feature whose result the flat pattern unfolds.
    pub(super) fn folded(&self) -> Option<&FeatureId> {
        match self.face.links.first()?.as_ref()?.target.as_ref()? {
            ReadTarget::Feature(feature) => Some(feature),
            ReadTarget::Sketch { .. } | ReadTarget::Datum(_) => None,
        }
    }
}

/// Whether `object` is a flat pattern of the `SheetMetal` add-on.
pub(super) fn is_unfold(object: &ObjectRecord, properties: &[&PropertyRecord]) -> bool {
    bend_wall::is_command(object, properties, "SheetMetalUnfoldCmd", "SMUnfold")
}

pub(super) fn read(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<ReadUnfold, CodecError> {
    Ok(ReadUnfold {
        parameters: super::native_parameters(ctx, owned)?,
        flat: read_flat(ctx, owned, links)?,
    })
}

fn read_flat(
    ctx: &DecodeContext<'_>,
    owned: &[&PropertyRecord],
    links: &Links<'_>,
) -> Result<Result<ReadFlat, &'static str>, CodecError> {
    const FLAG: &str = "a flag it stores is not readable";
    if stated!(
        super::bool_selector(ctx, owned, "GenerateBendCuts", false)?,
        FLAG
    ) {
        return Ok(Err("it cuts its bend lines"));
    }
    let sketches = stated!(
        super::bool_selector(ctx, owned, "GenerateSketch", false)?,
        FLAG
    );
    if property(owned, "MaterialSheet").is_some_and(|sheet| {
        !sheet
            .values()
            .iter()
            .any(|value| value.attributes.get("value").map(String::as_str) == Some("_manual"))
    }) {
        return Ok(Err("a material sheet gives its K-factor"));
    }
    match super::enumeration_label(ctx, owned, "KFactorStandard")?.as_deref() {
        Some("ansi") => {}
        Some("din") => return Ok(Err("its K-factor is of the DIN standard")),
        _ => return Ok(Err("the standard of its K-factor is not known")),
    }
    let k_factor = stated!(
        super::scalar_named(ctx, owned, "KFactor")?.filter(|value| value.get() >= 0.0),
        "its K-factor is not a number of zero or more"
    );
    let face = links.selection(stated!(property(owned, "baseObject"), "it names no face"));
    if bend_wall::element_numbers(&face, "Face").is_none_or(|(_, numbers)| numbers.len() != 1) {
        return Ok(Err("it does not name one face"));
    }
    Ok(Ok(ReadFlat {
        face,
        k_factor,
        sketches,
    }))
}

/// Each feature that builds on the result of another object, with that object.
/// A `PartDesign` feature names it in `BaseFeature`, and a feature of the
/// `SheetMetal` add-on in `baseObject` too.
pub(super) fn bases<'a>(
    properties: &'a [PropertyRecord],
    features: &[ReadFeature],
) -> Vec<(FeatureId, &'a str)> {
    let ids = features
        .iter()
        .map(|feature| (feature.object.as_str(), &feature.id))
        .collect::<HashMap<_, _>>();
    let mut bases = Vec::new();
    for property in properties {
        if !matches!(property.name.as_str(), "BaseFeature" | "baseObject") {
            continue;
        }
        let Some(feature) = ids.get(property.owner.as_str()) else {
            continue;
        };
        for link in property.links().iter().flatten() {
            if let Some(base) = link.object() {
                bases.push(((*feature).clone(), base));
            }
        }
    }
    bases
}

/// Whether the flat pattern `feature` of `object` is beside the folded history
/// of a Body of `bodies`, which holds the feature it unfolds. It is a step of
/// that history where another feature of the Body builds on it (`bases`).
pub(super) fn placed(
    feature: &FeatureId,
    object: &str,
    flat: &ReadFlat,
    bodies: &[ReadBody],
    bases: &[(FeatureId, &str)],
) -> Result<(), &'static str> {
    let body = bodies
        .iter()
        .find(|body| body.children.contains(feature))
        .ok_or("no Body holds it")?;
    if body.tip.as_ref() == Some(feature) {
        return Err("it is the Tip of its Body");
    }
    if bases
        .iter()
        .any(|(member, base)| *base == object && body.children.contains(member))
    {
        return Err("another feature of its Body builds on it");
    }
    flat.folded()
        .filter(|folded| body.children.contains(folded))
        .map(|_| ())
        .ok_or("it does not unfold a feature of its Body")
}

const NO_SHAPE: &str = "its shape or that of the folded part is not decoded";
const NO_FACE: &str = "the face it keeps in place is not planar";
const NO_BEND: &str = "a bend at the face it keeps in place is not read";
const NO_MATCH: &str = "its stored shape does not agree with its properties";

impl<'a> StoredShapes<'a> {
    /// Compares `flat` with the shape of `object`: the face it keeps in place,
    /// the one thickness of the flat sheet, and the free corners of each wall
    /// that a bend joins to that face.
    pub(super) fn settle_flat(&self, object: &str, flat: &ReadFlat) -> Result<(), &'static str> {
        let (part, numbers) = bend_wall::element_numbers(&flat.face, "Face").ok_or(NO_FACE)?;
        let (shape, _) = self.shape(part).ok_or(NO_SHAPE)?;
        let (_, vertices) = self.shape(object).ok_or(NO_SHAPE)?;
        let face = numbers
            .first()
            .and_then(|number| self.element(shape, "Face", *number))
            .ok_or(NO_SHAPE)?;
        let normal = self.plane_normal(face).ok_or(NO_FACE)?;
        let origin = *self.face_vertices(face).first().ok_or(NO_FACE)?;
        let mut compared = self.flat_vertices(face);
        let mut depth = None;
        for vertex in vertices {
            let found = vertex.vector_from(origin).dot(normal);
            if found.abs() <= EPS_VERTEX_MM {
                continue;
            }
            if depth.is_some_and(|depth: f64| (depth - found).abs() > EPS_VERTEX_MM) {
                return Err(NO_MATCH);
            }
            depth = Some(found);
        }
        let through = normal.scale(depth.ok_or(NO_MATCH)?);

        for edge in self.face_edges.get(face).into_iter().flatten() {
            if !self.starts_bend(edge, normal).ok_or(NO_BEND)? {
                continue;
            }
            let bend = self.bend(shape, edge, flat.k_factor.get()).ok_or(NO_BEND)?;
            let corners = self.free_corners(&bend);
            if (bend.through - through).norm() > EPS_VERTEX_MM || corners.is_empty() {
                return Err(NO_MATCH);
            }
            compared.extend(corners);
        }
        (!compared.is_empty() && compared.iter().all(|vertex| holds(vertices, *vertex)))
            .then_some(())
            .ok_or(NO_MATCH)
    }

    /// The faces that edge `edge` bounds.
    fn neighbours(&self, edge: &str) -> impl Iterator<Item = &'a str> + '_ {
        self.edge_faces.get(edge).into_iter().flatten().copied()
    }

    /// The vertices of planar face `face` that are on no curved face. The flat
    /// state joins the planes on both sides of a bend, so a vertex on a bend is
    /// no vertex of it.
    fn flat_vertices(&self, face: &str) -> Vec<Point3> {
        let curved = self
            .face_edges
            .get(face)
            .into_iter()
            .flatten()
            .filter(|edge| {
                self.neighbours(edge)
                    .any(|face| self.plane_normal(face).is_none())
            })
            .filter_map(|edge| self.ends(edge))
            .flatten()
            .collect::<Vec<_>>();
        self.face_vertices(face)
            .into_iter()
            .filter(|vertex| !holds(&curved, *vertex))
            .collect()
    }

    /// Whether a bend starts at edge `edge` of a planar face with `normal`. A
    /// closed edge and an edge of a face perpendicular to the planar face, a
    /// side or the wall of a hole, start none. `None` where another surface
    /// joins the edge.
    fn starts_bend(&self, edge: &str, normal: Vector3) -> Option<bool> {
        let Some([start, end]) = self.ends(edge) else {
            return Some(false);
        };
        if start.distance(end) <= EPS_VERTEX_MM {
            return Some(false);
        }
        let mut starts = false;
        for face in self.edge_faces.get(edge)? {
            match self.surface(face)?.as_ref() {
                SolvedSurfaceGeometry::Plane(plane) => {
                    let other = *plane.frame().axis().as_raw();
                    if other.dot(normal).abs() > EPS_PERPENDICULAR
                        && other.cross(normal).norm() > EPS_PERPENDICULAR
                    {
                        return None;
                    }
                }
                SolvedSurfaceGeometry::Cylinder(cylinder) => {
                    let axis = *cylinder.frame().axis().as_raw();
                    if axis.dot(normal).abs() <= EPS_PERPENDICULAR {
                        starts = true;
                    } else if axis.cross(normal).norm() > EPS_PERPENDICULAR {
                        return None;
                    }
                }
                _ => return None,
            }
        }
        Some(starts)
    }

    /// Where the flat state puts the vertices of the wall beyond `bend`, on the
    /// face of its line.
    fn free_corners(&self, bend: &Bend<'_>) -> Vec<Point3> {
        let end = bend.line[0].translated(bend.across[0], 1.0);
        let along = bend.line[1].vector_from(bend.line[0]);
        let is_wall = |face: &str| {
            self.plane_normal(face).is_some_and(|normal| {
                normal.dot(bend.beyond).abs() <= EPS_PERPENDICULAR
                    && normal.dot(along).abs() <= EPS_VERTEX_MM
                    && self
                        .face_vertices(face)
                        .iter()
                        .all(|vertex| vertex.vector_from(end).dot(normal).abs() <= EPS_VERTEX_MM)
            })
        };
        let walls = self
            .face_edges
            .get(bend.face)
            .into_iter()
            .flatten()
            .flat_map(|edge| self.neighbours(edge))
            .filter(|face| is_wall(face))
            .collect::<BTreeSet<_>>();
        walls
            .into_iter()
            .flat_map(|wall| self.flat_vertices(wall))
            .map(|vertex| {
                let offset = vertex.vector_from(end);
                let height = offset.dot(bend.beyond);
                bend.line[0]
                    .translated(offset - bend.beyond.scale(height), 1.0)
                    .translated(bend.outward, bend.developed + height)
            })
            .collect()
    }
}
