// SPDX-License-Identifier: Apache-2.0
//! The location, polygon, triangulation, and topology records that the text
//! and the binary form of a shape set store in one order.

use cadmpeg_core::CodecError;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::transform::Transform;

use super::geometry_records::read_range;
use super::record_source::RecordSource;
use super::triangulation::TextTriangulation;
use super::{
    admit_polygon_deflection, invert_affine, location_transform_error, transform_power,
    BinaryTopologyVersion, LocationFactor, TableRef, TextEdgeRepresentation, TextLocation,
    TextPointRepresentation, TextPolygon3d, TextPolygonOnTriangulation, TextShapeKind,
    TextShapeUse, TextTShape, TextTShapeGeometry, TextTopologyVersion,
};

/// The values that the records of a topology version store.
#[derive(Clone, Copy)]
pub(super) struct RecordLayout {
    /// The checked flag of a `TShape` states a value.
    checked_flag: bool,
    /// A parameter curve of an edge has its two end points.
    uv_endpoints: bool,
    /// A triangulation has a flag for its normals.
    normals: bool,
}

impl From<TextTopologyVersion> for RecordLayout {
    fn from(version: TextTopologyVersion) -> Self {
        Self {
            checked_flag: version != TextTopologyVersion::V1,
            uv_endpoints: version == TextTopologyVersion::V2,
            normals: version == TextTopologyVersion::V3,
        }
    }
}

impl From<BinaryTopologyVersion> for RecordLayout {
    fn from(version: BinaryTopologyVersion) -> Self {
        Self {
            checked_flag: version != BinaryTopologyVersion::V1,
            uv_endpoints: matches!(
                version,
                BinaryTopologyVersion::V2 | BinaryTopologyVersion::V3
            ),
            normals: version == BinaryTopologyVersion::V4,
        }
    }
}

/// The rows of each table that a topology record refers to.
#[derive(Clone, Copy, Default)]
pub(super) struct TableRows {
    pub(super) locations: usize,
    pub(super) curve2ds: usize,
    pub(super) curves: usize,
    pub(super) polygons3d: usize,
    pub(super) polygons_on_triangulations: usize,
    pub(super) surfaces: usize,
    pub(super) triangulations: usize,
    pub(super) tshapes: usize,
}

/// `count` values that `read` reads.
fn values<S: RecordSource, T>(
    source: &mut S,
    count: usize,
    mut read: impl FnMut(&mut S) -> Result<T, CodecError>,
) -> Result<Vec<T>, CodecError> {
    let mut values = Vec::new();
    for _ in 0..count {
        values.push(read(source)?);
    }
    Ok(values)
}

/// `count` values that `read` reads where they are `present`.
fn optional_values<S: RecordSource, T>(
    source: &mut S,
    present: bool,
    count: usize,
    read: impl FnMut(&mut S) -> Result<T, CodecError>,
) -> Result<Option<Vec<T>>, CodecError> {
    present.then(|| values(source, count, read)).transpose()
}

fn table_index(index: usize) -> Result<u32, CodecError> {
    u32::try_from(index).map_err(|_| CodecError::Malformed("B-rep integer exceeds u32".into()))
}

pub(super) fn read_locations(
    source: &mut impl RecordSource,
    count: usize,
) -> Result<Vec<TextLocation>, CodecError> {
    let mut locations = Vec::<TextLocation>::new();
    for index in 1..=count {
        let location = match source.code("location type")? {
            1 => {
                let mut rows = [[FiniteReal::ZERO; 4]; 3];
                for value in rows.iter_mut().flatten() {
                    *value = source.real("location transform value")?;
                }
                let transform = Transform::from_finite_rows(rows);
                invert_affine(transform)?;
                TextLocation {
                    factors: Vec::new(),
                    transform,
                }
            }
            2 => {
                let mut factors = Vec::new();
                let mut transform = Transform::identity();
                loop {
                    let referenced =
                        source.optional_index("location factor index", locations.len())?;
                    let Some(factor) = referenced
                        .checked_sub(1)
                        .and_then(|factor| locations.get(factor))
                    else {
                        break;
                    };
                    let power = source.location_power()?;
                    transform = transform_power(factor.transform, power)?
                        .compose(transform)
                        .map_err(location_transform_error)?;
                    factors.push(LocationFactor {
                        location: referenced,
                        power,
                    });
                }
                TextLocation { factors, transform }
            }
            other => {
                return Err(CodecError::malformed(format_args!(
                    "invalid location type {other} at table index {index}"
                )));
            }
        };
        locations.push(location);
    }
    Ok(locations)
}

pub(super) fn read_polygons3d(
    source: &mut impl RecordSource,
    count: usize,
) -> Result<Vec<TextPolygon3d>, CodecError> {
    values(source, count, |source| {
        let nodes = source.elements("3D polygon node count", 3, 0)?;
        let has_parameters = source.flag("3D polygon parameter flag")?;
        let deflection = source.real("3D polygon deflection")?;
        Ok(TextPolygon3d {
            deflection: admit_polygon_deflection(deflection)?,
            nodes: values(source, nodes, |source| source.point3("3D polygon node"))?,
            parameters: optional_values(source, has_parameters, nodes, |source| {
                source.real("3D polygon parameter")
            })?,
        })
    })
}

pub(super) fn read_polygons_on_triangulations(
    source: &mut impl RecordSource,
    count: usize,
) -> Result<Vec<TextPolygonOnTriangulation>, CodecError> {
    values(source, count, |source| {
        let count = source.elements("polygon-on-triangulation node count", 0, 1)?;
        let nodes = values(source, count, |source| {
            table_index(source.index("polygon-on-triangulation node", usize::MAX)?)
        })?;
        source.polygon_marker()?;
        let deflection = source.real("polygon-on-triangulation deflection")?;
        let has_parameters = source.flag("polygon-on-triangulation parameter flag")?;
        Ok(TextPolygonOnTriangulation {
            nodes,
            deflection: admit_polygon_deflection(deflection)?,
            parameters: optional_values(source, has_parameters, count, |source| {
                source.real("polygon-on-triangulation parameter")
            })?,
        })
    })
}

pub(super) fn read_triangulations(
    source: &mut impl RecordSource,
    count: usize,
    layout: RecordLayout,
) -> Result<Vec<TextTriangulation>, CodecError> {
    values(source, count, |source| {
        let node_count = source.elements("triangulation node count", 3, 0)?;
        let triangle_count = source.elements("triangulation triangle count", 0, 3)?;
        let has_uv = source.flag("triangulation UV flag")?;
        let has_normals = layout.normals && source.flag("triangulation normal flag")?;
        let deflection = source.real("triangulation deflection")?;
        let nodes = values(source, node_count, |source| {
            source.point3("triangulation node")
        })?;
        let uv_nodes = optional_values(source, has_uv, node_count, |source| {
            source.point2("triangulation UV node")
        })?;
        let triangles = values(source, triangle_count, |source| {
            let mut triangle = [0_u32; 3];
            for node in &mut triangle {
                *node = table_index(source.index("triangulation triangle node", node_count)?)?;
            }
            Ok(triangle)
        })?;
        let normals = optional_values(source, has_normals, node_count, |source| {
            source.normal("triangulation normal")
        })?;
        TextTriangulation::try_new(deflection, nodes, uv_nodes, triangles, normals)
            .map_err(CodecError::Malformed)
    })
}

pub(super) fn read_tshapes(
    source: &mut impl RecordSource,
    rows: &TableRows,
    layout: RecordLayout,
) -> Result<Vec<TextTShape>, CodecError> {
    let mut shapes = Vec::new();
    for index in 1..=rows.tshapes {
        shapes.push(read_tshape(source, index, rows, layout)?);
    }
    Ok(shapes)
}

pub(super) fn read_tshape(
    source: &mut impl RecordSource,
    index: usize,
    rows: &TableRows,
    layout: RecordLayout,
) -> Result<TextTShape, CodecError> {
    let geometry = match source.shape_kind()? {
        TextShapeKind::Vertex => read_vertex(source, rows)?,
        TextShapeKind::Edge => read_edge(source, rows, layout)?,
        TextShapeKind::Face => read_face(source, rows)?,
        TextShapeKind::Wire => TextTShapeGeometry::Wire,
        TextShapeKind::Shell => TextTShapeGeometry::Shell,
        TextShapeKind::Solid => TextTShapeGeometry::Solid,
        TextShapeKind::CompSolid => TextTShapeGeometry::CompSolid,
        TextShapeKind::Compound => TextTShapeGeometry::Compound,
    };
    let mut flags = source.shape_flags()?;
    flags[2] &= layout.checked_flag;
    let mut children = Vec::new();
    while let Some(child) = read_shape_use(source, rows)? {
        if child.shape >= index {
            return Err(CodecError::malformed(format_args!(
                "TShape {index} references non-prior child {}",
                child.shape
            )));
        }
        children.push(child);
    }
    Ok(TextTShape {
        geometry,
        flags,
        children,
    })
}

/// The next shape use of a list, or `None` at the end of the list.
pub(super) fn read_shape_use(
    source: &mut impl RecordSource,
    rows: &TableRows,
) -> Result<Option<TextShapeUse>, CodecError> {
    let Some((orientation, from_last)) = source.oriented_shape(rows.tshapes)? else {
        return Ok(None);
    };
    Ok(Some(TextShapeUse {
        shape: rows.tshapes - from_last + 1,
        orientation,
        location: source
            .optional_index("shape use location", rows.locations)?
            .into(),
    }))
}

fn read_vertex(
    source: &mut impl RecordSource,
    rows: &TableRows,
) -> Result<TextTShapeGeometry, CodecError> {
    let tolerance = source.real("vertex tolerance")?;
    let point = source.point3("vertex point")?;
    let mut representations = Vec::new();
    while let Some((kind, parameter)) = source.point_representation()? {
        representations.push(match kind {
            1 => TextPointRepresentation::Curve3d {
                parameter,
                curve: source.index("vertex curve", rows.curves)?,
                location: source.optional_index("vertex location", rows.locations)?,
            },
            2 => TextPointRepresentation::Pcurve {
                parameter,
                curve: source.index("vertex parameter curve", rows.curve2ds)?,
                surface: source.index("vertex surface", rows.surfaces)?,
                location: source.optional_index("vertex location", rows.locations)?,
            },
            3 => TextPointRepresentation::Surface {
                parameter,
                second_parameter: source.real("vertex second surface parameter")?,
                surface: source.index("vertex surface", rows.surfaces)?,
                location: source.optional_index("vertex location", rows.locations)?,
            },
            other => {
                return Err(CodecError::malformed(format_args!(
                    "invalid vertex representation kind {other}"
                )));
            }
        });
    }
    Ok(TextTShapeGeometry::Vertex {
        tolerance,
        point,
        representations,
    })
}

fn read_edge(
    source: &mut impl RecordSource,
    rows: &TableRows,
    layout: RecordLayout,
) -> Result<TextTShapeGeometry, CodecError> {
    let tolerance = source.real("edge tolerance")?;
    let same_parameter = source.flag("edge same-parameter flag")?;
    let same_range = source.flag("edge same-range flag")?;
    let degenerated = source.flag("edge degenerated flag")?;
    let mut representations = Vec::new();
    loop {
        let kind = source.code("edge representation kind")?;
        if kind == 0 {
            break;
        }
        representations.push(read_edge_representation(kind, source, rows, layout)?);
    }
    Ok(TextTShapeGeometry::Edge {
        tolerance,
        same_parameter,
        same_range,
        degenerated,
        representations,
    })
}

pub(super) fn read_edge_representation(
    kind: u8,
    source: &mut impl RecordSource,
    rows: &TableRows,
    layout: RecordLayout,
) -> Result<TextEdgeRepresentation, CodecError> {
    Ok(match kind {
        1 => TextEdgeRepresentation::Curve3d {
            curve: source.index("edge 3D curve", rows.curves)?,
            location: source.optional_index("edge curve location", rows.locations)?,
            parameter_range: read_range(source, "edge curve")?,
        },
        2 | 3 => {
            let curve = source.index("edge parameter curve", rows.curve2ds)?;
            let seam = (kind == 3)
                .then(|| source.seam_curve("edge secondary parameter curve", rows.curve2ds))
                .transpose()?;
            let surface = source.index("edge surface", rows.surfaces)?;
            let location = source.optional_index("edge surface location", rows.locations)?;
            // A range that falls has no use on a face, but the curve has: the
            // transfer drops the range alone.
            let parameter_range = [
                source.real("edge parameter curve")?,
                source.real("edge parameter curve")?,
            ];
            let uv_endpoints = if layout.uv_endpoints {
                Some([
                    source.point2("edge first UV endpoint")?,
                    source.point2("edge last UV endpoint")?,
                ])
            } else {
                None
            };
            match seam {
                Some((secondary, continuity)) => TextEdgeRepresentation::PcurvePair {
                    curves: [curve, secondary],
                    continuity,
                    surface,
                    location,
                    parameter_range,
                    uv_endpoints,
                },
                None => TextEdgeRepresentation::Pcurve {
                    curve,
                    surface,
                    location,
                    parameter_range,
                    uv_endpoints,
                },
            }
        }
        4 => {
            let continuity = source.continuity()?;
            let mut side = || {
                Ok::<_, CodecError>((
                    source.index("edge regularity surface", rows.surfaces)?,
                    source.optional_index("edge regularity location", rows.locations)?,
                ))
            };
            let (first, second) = (side()?, side()?);
            TextEdgeRepresentation::Regularity {
                continuity,
                surfaces: [first.0, second.0],
                locations: [first.1, second.1],
            }
        }
        5 => TextEdgeRepresentation::Polygon3d {
            polygon: source.index("edge 3D polygon", rows.polygons3d)?,
            location: source.optional_index("edge polygon location", rows.locations)?,
        },
        6 | 7 => {
            let label = "edge polygon on triangulation";
            let polygon = source.index(label, rows.polygons_on_triangulations)?;
            let secondary = (kind == 7)
                .then(|| source.index(label, rows.polygons_on_triangulations))
                .transpose()?;
            let triangulation = source.index("edge triangulation", rows.triangulations)?;
            let location = source.optional_index("edge triangulation location", rows.locations)?;
            match secondary {
                Some(secondary) => TextEdgeRepresentation::PolygonPair {
                    polygons: [polygon, secondary],
                    triangulation,
                    location,
                },
                None => TextEdgeRepresentation::PolygonOnTriangulation {
                    polygon,
                    triangulation,
                    location,
                },
            }
        }
        other => {
            return Err(CodecError::malformed(format_args!(
                "invalid edge representation kind {other}"
            )));
        }
    })
}

fn read_face(
    source: &mut impl RecordSource,
    rows: &TableRows,
) -> Result<TextTShapeGeometry, CodecError> {
    let natural_restriction = source.flag("face natural-restriction flag")?;
    let tolerance = source.real("face tolerance")?;
    let surface = source.optional_index("face surface", rows.surfaces)?;
    let location = source.optional_index("face location", rows.locations)?;
    let triangulation = if source.face_triangulation()? {
        TableRef::optional(source.index("face triangulation", rows.triangulations)?)
    } else {
        None
    };
    Ok(TextTShapeGeometry::Face {
        natural_restriction,
        tolerance,
        surface: TableRef::optional(surface),
        location: location.into(),
        triangulation,
    })
}
