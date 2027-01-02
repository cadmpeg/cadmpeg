// SPDX-License-Identifier: Apache-2.0
//! The `Mesh` schema (spec §12) as a triangle list.
//!
//! Each face of three or more vertices becomes the triangles that cover it. A
//! `leftHanded` mesh reverses each triangle, so every triangle runs
//! counterclockwise about its front side.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::bytes::take_at;
use std::collections::BTreeSet;

use cadmpeg_ir::math::Point3;
use cadmpeg_ir::unknown::part::Cause;

use crate::schema::{choice, index, integers, read_attribute, token, vectors3, Issues};
use crate::stage::{Prim, Resolved, Stage};
use crate::text::syntax::{MetaValue, Value};

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Normals {
    None,
    Vertex(Vec<[f64; 3]>),
    Corner(Vec<[f64; 3]>),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextureCoordinates {
    pub(crate) name: String,
    pub(crate) per_vertex: bool,
    pub(crate) values: Vec<[f64; 2]>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Subset {
    pub(crate) path: String,
    pub(crate) family: Option<String>,
    pub(crate) triangles: Vec<u32>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MeshData {
    pub(crate) colors: Option<(cadmpeg_ir::tessellation::ColorAddressing, Vec<[f64; 4]>)>,
    pub(crate) color: Option<[f64; 4]>,
    pub(crate) dropped_colors: Vec<String>,
    pub(crate) points: Vec<[f64; 3]>,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) normals: Normals,
    pub(crate) subdivision: Option<String>,
    pub(crate) rejected_faces: usize,
    pub(crate) approximated_faces: usize,
    pub(crate) subsets: Vec<Subset>,
    pub(crate) dropped_subsets: Vec<String>,
    pub(crate) dropped_normals: bool,
    pub(crate) texture_coordinates: Vec<TextureCoordinates>,
    pub(crate) dropped_texture_coordinates: Vec<String>,
    pub(crate) unread_tokens: Vec<String>,
}

/// Interpolation of a primvar (§11.1).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Interpolation {
    Constant,
    Uniform,
    Vertex,
    FaceVarying,
}

/// The number of elements of a mesh for each interpolation.
struct Elements {
    points: usize,
    faces: usize,
    corners: usize,
}

impl Elements {
    const fn count(&self, interpolation: Interpolation) -> usize {
        match interpolation {
            Interpolation::Constant => 1,
            Interpolation::Uniform => self.faces,
            Interpolation::Vertex => self.points,
            Interpolation::FaceVarying => self.corners,
        }
    }
}

/// One corner of a triangle: its point, its face, and its face-vertex.
#[derive(Clone, Copy)]
struct Corner {
    point: usize,
    face: usize,
    face_vertex: usize,
}

/// A primvar with one value per element of its interpolation (§11.1).
struct Primvar<const N: usize> {
    interpolation: Interpolation,
    values: Vec<[f64; N]>,
}

impl<const N: usize> Primvar<N> {
    /// The primvar `name`, or `None` when it has no value, as an empty array
    /// with no indices has. A primvar whose
    /// values are not one finite tuple for each of the `expected` elements
    /// is an error.
    fn read(
        prim: &Prim<'_>,
        name: &str,
        unauthored: Interpolation,
        expected: impl FnOnce(Interpolation) -> usize,
        issues: &mut Issues,
    ) -> Result<Option<Self>, ()> {
        let stated = |name: &str| !matches!(prim.resolve(name), None | Some(Resolved::Blocked));
        if !stated(name) {
            return Ok(None);
        }
        let expected_type = format_args!("expected {N}-component reals");
        let read = |value: &crate::text::value::Typed| {
            let flat = value.reals().filter(|_| value.width() == N)?;
            Some(flat.as_chunks::<N>().0.to_vec())
        };
        let mut values: Vec<[f64; N]> =
            read_attribute(prim, name, issues, expected_type, read).ok_or(())?;
        let one = |item: &MetaValue| matches!(item, MetaValue::Value(Value::Number(size)) if size.integer == Some(1));
        let size = prim.attribute_metadata(name, "elementSize");
        if size.is_some_and(|item| !one(&item.value)) {
            return Err(());
        }
        let indices = format!("{name}:indices");
        if stated(&indices) {
            values = integers(prim, &indices, issues)
                .ok_or(())?
                .iter()
                .map(|at| values.get(index(*at)?).copied())
                .collect::<Option<_>>()
                .ok_or(())?;
        } else if values.is_empty() {
            return Ok(None);
        }
        let interpolation = if prim.attribute_metadata(name, "interpolation").is_none() {
            unauthored
        } else {
            match prim.attribute_metadata_text(name, "interpolation") {
                Some("constant") => Interpolation::Constant,
                Some("uniform") => Interpolation::Uniform,
                Some("vertex" | "varying") => Interpolation::Vertex,
                Some("faceVarying") => Interpolation::FaceVarying,
                _ => return Err(()),
            }
        };
        let finite = values.iter().flatten().all(|value| value.is_finite());
        (finite && values.len() == expected(interpolation))
            .then_some(Some(Self {
                interpolation,
                values,
            }))
            .ok_or(())
    }

    fn at(&self, corner: Corner) -> [f64; N] {
        self.values[match self.interpolation {
            Interpolation::Constant => 0,
            Interpolation::Uniform => corner.face,
            Interpolation::Vertex => corner.point,
            Interpolation::FaceVarying => corner.face_vertex,
        }]
    }

    /// The values per point, or else per corner, and whether per point.
    fn spread(self, corners: &[[Corner; 3]]) -> (bool, Vec<[f64; N]>) {
        if self.interpolation == Interpolation::Vertex {
            return (true, self.values);
        }
        let corners = corners.iter().flatten();
        (false, corners.map(|corner| self.at(*corner)).collect())
    }
}

pub(crate) fn read(
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    issues: &mut Issues,
) -> Result<MeshData, Cause> {
    let since = issues.malformed.len();
    let points = vectors3(prim, "points", issues).ok_or_else(|| issues.cause_since(since))?;
    let counts =
        integers(prim, "faceVertexCounts", issues).ok_or_else(|| issues.cause_since(since))?;
    let indices =
        integers(prim, "faceVertexIndices", issues).ok_or_else(|| issues.cause_since(since))?;
    let raw_holes = integers(prim, "holeIndices", issues).unwrap_or_default();
    let holes: BTreeSet<usize> = raw_holes
        .iter()
        .filter_map(|value| index(*value).filter(|face| *face < counts.len()))
        .collect();
    if raw_holes
        .iter()
        .any(|value| index(*value).is_none_or(|face| face >= counts.len()))
    {
        issues.malformed(
            prim,
            "holeIndices",
            "a hole index names no face of the mesh",
        );
    }
    let mut unread_tokens = Vec::new();
    let left_handed = choice(
        prim,
        "orientation",
        &[("rightHanded", false), ("leftHanded", true)],
        issues,
        &mut unread_tokens,
    )
    .unwrap_or(false);
    let subdivision = match token(prim, "subdivisionScheme", issues) {
        Some(scheme) if scheme == "none" => None,
        Some(scheme) => Some(scheme),
        None => Some("catmullClark".to_owned()),
    };
    let mut triangles = Vec::new();
    let mut corners = Vec::new();
    let mut rejected_faces = 0_usize;
    let mut approximated_faces = 0_usize;
    let mut ring = Vec::new();
    let mut cuts = Vec::new();
    let mut start = 0_usize;
    let mut face_triangles: Vec<Vec<u32>> = Vec::new();
    for (face, count) in counts.iter().enumerate() {
        face_triangles.push(Vec::new());
        let face_start = start;
        let Some(face_indices) =
            index(*count).and_then(|count| take_at(&indices, &mut start, count))
        else {
            if let Some(next) = counts
                .len()
                .checked_sub(face)
                .and_then(|skipped| rejected_faces.checked_add(skipped))
            {
                rejected_faces = next;
            }
            break;
        };
        let vertices: Option<Vec<(usize, u32)>> = face_indices
            .iter()
            .map(|value| {
                index(*value)
                    .filter(|vertex| *vertex < points.len())
                    .and_then(|vertex| Some((vertex, u32::try_from(vertex).ok()?)))
            })
            .collect();
        if holes.contains(&face) {
            continue;
        }
        let Some(vertices) = vertices.filter(|vertices| vertices.len() >= 3) else {
            if let Some(next) = rejected_faces.checked_add(1) {
                rejected_faces = next;
            }
            continue;
        };
        ring.clear();
        cuts.clear();
        ring.extend(
            vertices
                .iter()
                .filter_map(|(vertex, _)| points.get(*vertex))
                .map(|[x, y, z]| Point3::new(*x, *y, *z)),
        );
        if !cadmpeg_tessellate::polygon(&ring, cadmpeg_tessellate::POLYGON_EAR_LIMIT, &mut cuts) {
            if let Some(next) = approximated_faces.checked_add(1) {
                approximated_faces = next;
            }
        }
        for [first, second, third] in cuts.iter().copied() {
            let (second, third) = if left_handed {
                (third, second)
            } else {
                (second, third)
            };
            let Ok(ordinal) = u32::try_from(triangles.len()) else {
                if let Some(next) = rejected_faces.checked_add(1) {
                    rejected_faces = next;
                }
                continue;
            };
            if let Some(list) = face_triangles.last_mut() {
                list.push(ordinal);
            }
            let triangle = [first, second, third];
            triangles.push(triangle.map(|at| vertices[at].1));
            let Some(face_corners) = triangle
                .iter()
                .map(|at| {
                    Some(Corner {
                        point: vertices[*at].0,
                        face,
                        face_vertex: face_start.checked_add(*at)?,
                    })
                })
                .collect::<Option<Vec<_>>>()
                .and_then(|list| <[Corner; 3]>::try_from(list).ok())
            else {
                if let Some(next) = rejected_faces.checked_add(1) {
                    rejected_faces = next;
                }
                continue;
            };
            corners.push(face_corners);
        }
    }
    // A face that the mesh states is a face of a subset, also when the end of
    // the face-vertices cuts it off.
    if face_triangles.len() < counts.len() {
        let missing = counts.len().checked_sub(face_triangles.len()).unwrap_or(0);
        face_triangles.extend((0..missing).map(|_| Vec::new()));
    }
    if points.is_empty() || triangles.is_empty() {
        return Err(if rejected_faces > 0 {
            Cause::Unreadable
        } else {
            Cause::Undecoded
        });
    }
    let elements = Elements {
        points: points.len(),
        faces: counts.len(),
        corners: indices.len(),
    };
    let (normals, dropped_normals) = match normals(prim, &elements, issues) {
        Ok(None) => (Normals::None, false),
        Ok(Some(normals)) => match normals.spread(&corners) {
            (true, values) => (Normals::Vertex(values), false),
            (false, values) => (Normals::Corner(values), false),
        },
        Err(()) => (Normals::None, true),
    };
    let (subsets, dropped_subsets) = subsets(stage, prim, &face_triangles, issues);
    let mut texture_coordinates = Vec::new();
    let mut dropped_texture_coordinates = Vec::new();
    for name in texture_coordinate_primvars(prim) {
        let count = |interpolation| elements.count(interpolation);
        let primvar = Primvar::read(prim, name, Interpolation::Constant, count, issues);
        let short = name.strip_prefix("primvars:").unwrap_or(name).to_owned();
        match primvar {
            Ok(None) => {}
            Ok(Some(primvar)) => {
                let (per_vertex, values) = primvar.spread(&corners);
                texture_coordinates.push(TextureCoordinates {
                    name: short,
                    per_vertex,
                    values,
                });
            }
            Err(()) => dropped_texture_coordinates.push(short),
        }
    }
    let color_data = mesh_colors(prim, &elements, &corners, issues);
    Ok(MeshData {
        colors: color_data.colors,
        color: color_data.color,
        dropped_colors: color_data.dropped,
        points,
        triangles,
        normals,
        subdivision,
        rejected_faces,
        approximated_faces,
        subsets,
        dropped_subsets,
        dropped_normals,
        texture_coordinates,
        dropped_texture_coordinates,
        unread_tokens,
    })
}

/// The texture-coordinate primvars of `prim` (§11.1): the `texCoord2`
/// primvars, and the two-component real primvars named `st` or `st`
/// followed by digits.
pub(crate) fn texture_coordinate_primvars<'p>(prim: &Prim<'p>) -> Vec<&'p str> {
    prim.property_names()
        .into_iter()
        .filter(|name| {
            let Some(short) = name.strip_prefix("primvars:") else {
                return false;
            };
            if short.contains(':') {
                return false;
            }
            let Some(declared) = prim.attribute_type(name) else {
                return false;
            };
            declared.starts_with("texCoord2")
                || (matches!(declared, "float2" | "double2" | "half2")
                    && short
                        .strip_prefix("st")
                        .is_some_and(|digits| digits.chars().all(|c| c.is_ascii_digit())))
        })
        .collect()
}

/// The normals of a mesh. `primvars:normals` overrides `normals` (§11.3).
fn normals(
    prim: &Prim<'_>,
    elements: &Elements,
    issues: &mut Issues,
) -> Result<Option<Primvar<3>>, ()> {
    let (name, unauthored) = if prim.has_attribute("primvars:normals") {
        ("primvars:normals", Interpolation::Constant)
    } else {
        ("normals", Interpolation::Vertex)
    };
    let count = |interpolation| elements.count(interpolation);
    Primvar::read(prim, name, unauthored, count, issues)
}

/// The face subsets of a mesh in triangle terms, and the subsets that could
/// not be kept (§12.1).
fn subsets(
    stage: &Stage<'_>,
    prim: &Prim<'_>,
    face_triangles: &[Vec<u32>],
    issues: &mut Issues,
) -> (Vec<Subset>, Vec<String>) {
    let mut kept = Vec::new();
    let mut dropped = Vec::new();
    let mut claimed = BTreeSet::new();
    for child in &prim.children {
        let Some(subset) = stage.prims.get(*child) else {
            continue;
        };
        if subset.type_name() != Some("GeomSubset") {
            continue;
        }
        let element = token(subset, "elementType", issues).unwrap_or_else(|| "face".to_owned());
        if element != "face" {
            dropped.push(subset.path.clone());
            continue;
        }
        let faces = integers(subset, "indices", issues).unwrap_or_default();
        let named = |face: &i128| face_triangles.get(index(*face)?);
        if faces.iter().any(|face| named(face).is_none()) {
            issues.malformed(subset, "indices", "an index names no face of the mesh");
        }
        let mut triangles: Vec<u32> = faces.iter().filter_map(named).flatten().copied().collect();
        triangles.sort_unstable();
        triangles.dedup();
        if triangles.is_empty() || triangles.iter().any(|triangle| claimed.contains(triangle)) {
            dropped.push(subset.path.clone());
            continue;
        }
        claimed.extend(triangles.iter().copied());
        kept.push(Subset {
            path: subset.path.clone(),
            family: token(subset, "familyName", issues),
            triangles,
        });
    }
    (kept, dropped)
}

/// The `primvars:displayColor` and `primvars:displayOpacity` of a prim
/// (§11.1).
struct DisplayColor {
    color: Option<Primvar<3>>,
    opacity: Option<Primvar<1>>,
    dropped: Vec<String>,
}

impl DisplayColor {
    fn read(
        prim: &Prim<'_>,
        expected: impl Fn(Interpolation) -> usize,
        issues: &mut Issues,
    ) -> Self {
        fn primvar<const N: usize>(
            prim: &Prim<'_>,
            name: &str,
            expected: impl Fn(Interpolation) -> usize,
            issues: &mut Issues,
            dropped: &mut Vec<String>,
        ) -> Option<Primvar<N>> {
            let attribute = format!("primvars:{name}");
            let unauthored = Interpolation::Constant;
            let read = Primvar::read(prim, &attribute, unauthored, expected, issues);
            read.unwrap_or_else(|()| {
                dropped.push(name.to_owned());
                None
            })
        }
        let mut dropped = Vec::new();
        Self {
            color: primvar(prim, "displayColor", &expected, issues, &mut dropped),
            opacity: primvar(prim, "displayOpacity", &expected, issues, &mut dropped),
            dropped,
        }
    }

    fn at(&self, corner: Corner) -> [f64; 4] {
        let color = self.color.as_ref();
        let [r, g, b] = color.map_or(crate::color::UNSTATED, |color| color.at(corner));
        let [a] = (self.opacity.as_ref()).map_or([1.0], |opacity| opacity.at(corner));
        [r, g, b, a]
    }

    fn constant(&self) -> Option<[f64; 4]> {
        let first = Corner {
            point: 0,
            face: 0,
            face_vertex: 0,
        };
        (self.color.is_some() || self.opacity.is_some()).then(|| self.at(first))
    }
}

struct MeshColorData {
    color: Option<[f64; 4]>,
    colors: Option<(cadmpeg_ir::tessellation::ColorAddressing, Vec<[f64; 4]>)>,
    dropped: Vec<String>,
}

fn mesh_colors(
    prim: &Prim<'_>,
    elements: &Elements,
    corners: &[[Corner; 3]],
    issues: &mut Issues,
) -> MeshColorData {
    use cadmpeg_ir::tessellation::ColorAddressing;
    let display = DisplayColor::read(prim, |interpolation| elements.count(interpolation), issues);
    let color = display.color.as_ref().map(|color| color.interpolation);
    let opacity = display
        .opacity
        .as_ref()
        .map(|opacity| opacity.interpolation);
    let varies = |by| color == Some(by) || opacity == Some(by);
    let (point, face) = (
        varies(Interpolation::Vertex),
        varies(Interpolation::Uniform),
    );
    let colors = if varies(Interpolation::FaceVarying) || (point && face) {
        let corners = corners.iter().flatten();
        let values = corners.map(|corner| display.at(*corner)).collect();
        Some((ColorAddressing::Corner, values))
    } else if point {
        let at = |point| {
            display.at(Corner {
                point,
                face: 0,
                face_vertex: 0,
            })
        };
        let values = (0..elements.points).map(at).collect();
        Some((ColorAddressing::Vertex, values))
    } else if face {
        let values = corners.iter().map(|[first, ..]| display.at(*first));
        Some((ColorAddressing::Triangle, values.collect()))
    } else {
        None
    };
    MeshColorData {
        color: display.constant().filter(|_| colors.is_none()),
        colors,
        dropped: display.dropped,
    }
}

/// The display color of a prim that is no mesh, which holds one color, and
/// whether a stated color or opacity was dropped.
pub(crate) fn display_color(prim: &Prim<'_>, issues: &mut Issues) -> (Option<[f64; 4]>, bool) {
    let display = DisplayColor::read(prim, |_| 1, issues);
    (display.constant(), !display.dropped.is_empty())
}

#[cfg(test)]
mod tests;
