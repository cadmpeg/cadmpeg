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
const NO_FURTHER_BEND: &str = "a bend beyond a wall of the folded part is not read";
const NO_MATCH: &str = "its stored shape does not agree with its properties";

/// How the flat state moves one planar face of the folded sheet.
#[derive(Clone, Copy)]
struct Motion {
    /// A point in the folded sheet, and the same point in the flat sheet.
    from: Point3,
    to: Point3,
    /// Three perpendicular unit directions in the folded sheet, each with its
    /// direction in the flat sheet.
    axes: [[Vector3; 2]; 3],
}

impl Motion {
    /// The motion of the face that stays in place.
    fn none(at: Point3) -> Self {
        Self {
            from: at,
            to: at,
            axes: [
                Vector3::new(1.0, 0.0, 0.0),
                Vector3::new(0.0, 1.0, 0.0),
                Vector3::new(0.0, 0.0, 1.0),
            ]
            .map(|axis| [axis; 2]),
        }
    }

    fn vector(&self, vector: Vector3) -> Vector3 {
        let [first, second, third] = self
            .axes
            .map(|[folded, flat]| flat.scale(vector.dot(folded)));
        first + second + third
    }

    fn point(&self, point: Point3) -> Point3 {
        self.to
            .translated(self.vector(point.vector_from(self.from)), 1.0)
    }

    /// The motion of the walls beyond `bend`, which starts on a face that this
    /// motion moves.
    fn beyond(&self, bend: &Bend<'_>) -> Option<Self> {
        let along = bend.line[1].vector_from(bend.line[0]).unit()?;
        let through = bend.through.unit()?;
        let turned = (bend.through + bend.across[1] - bend.across[0]).unit()?;
        let outward = self.vector(bend.outward);
        Some(Self {
            from: bend.line[0].translated(bend.across[0], 1.0),
            to: self.point(bend.line[0]).translated(outward, bend.developed),
            axes: [
                [along, self.vector(along)],
                [bend.beyond, outward],
                [turned, self.vector(through)],
            ],
        })
    }
}

/// A planar face of the folded sheet whose bends the comparison follows.
struct Followed<'a> {
    face: &'a str,
    /// The cylindrical face of the bend that leads to the face. `None` for the
    /// face that stays in place.
    from: Option<&'a str>,
    motion: Motion,
}

impl<'a> StoredShapes<'a> {
    /// Compares `flat` with the shape of `object`: the face it keeps in place,
    /// the one thickness of the flat sheet, and the free corners of each wall
    /// that a chain of bends joins to that face.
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

        let mut seen = BTreeSet::from([face]);
        let mut open = vec![Followed {
            face,
            from: None,
            motion: Motion::none(origin),
        }];
        while let Some(Followed { face, from, motion }) = open.pop() {
            let unread = if from.is_some() {
                NO_FURTHER_BEND
            } else {
                NO_BEND
            };
            for edge in self.bend_edges(face, from).ok_or(unread)? {
                let bend = self.bend(shape, edge, flat.k_factor.get()).ok_or(unread)?;
                if (motion.vector(bend.through) - through).norm() > EPS_VERTEX_MM {
                    return Err(NO_MATCH);
                }
                let motion = motion.beyond(&bend).ok_or(unread)?;
                let walls = self.walls(&bend);
                let mut shown = false;
                for wall in walls {
                    let corners = self.flat_vertices(wall);
                    shown |= !corners.is_empty()
                        || self
                            .bend_edges(wall, Some(bend.face))
                            .is_some_and(|edges| !edges.is_empty());
                    compared.extend(corners.into_iter().map(|corner| motion.point(corner)));
                    if seen.insert(wall) {
                        open.push(Followed {
                            face: wall,
                            from: Some(bend.face),
                            motion,
                        });
                    }
                }
                if !shown {
                    return Err(NO_MATCH);
                }
            }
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

    /// The edges of planar face `face` at which a bend starts, without the bend
    /// `from` that leads to the face. `None` where a surface that is neither a
    /// plane nor a cylinder, or that is oblique, joins the face that stays in
    /// place. Such a surface at another face starts no bend.
    fn bend_edges(&self, face: &str, from: Option<&str>) -> Option<Vec<&'a str>> {
        let normal = self.plane_normal(face)?;
        let mut edges = Vec::new();
        for edge in self.face_edges.get(face).into_iter().flatten().copied() {
            if from.is_some_and(|from| self.neighbours(edge).any(|face| face == from)) {
                continue;
            }
            match self.starts_bend(edge, normal) {
                Some(true) => edges.push(edge),
                Some(false) => {}
                None if from.is_some() => {}
                None => return None,
            }
        }
        Some(edges)
    }

    /// The planar faces that start where `bend` ends, on the face of its line.
    fn walls(&self, bend: &Bend<'_>) -> BTreeSet<&'a str> {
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
        self.face_edges
            .get(bend.face)
            .into_iter()
            .flatten()
            .flat_map(|edge| self.neighbours(edge))
            .filter(|face| is_wall(face))
            .collect()
    }
}

#[cfg(test)]
mod tests;
