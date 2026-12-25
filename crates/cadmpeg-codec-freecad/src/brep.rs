// SPDX-License-Identifier: Apache-2.0
//! Bounded framing for text and binary exact-shape side entries.

pub(crate) mod copies;
mod geometry_records;
pub(crate) mod location_identity;
mod record_source;
mod topology_records;
pub(crate) mod triangulation;

use geometry_records::{read_curve, read_curve2d, read_surface, read_table};
use record_source::{binary_index, binary_orientation, BinaryCursor, RecordSource, TextLexer};
use topology_records::{
    read_locations, read_polygons3d, read_polygons_on_triangulations, read_shape_use,
    read_triangulations, read_tshapes, RecordLayout, TableRows,
};
use triangulation::TextTriangulation;

use std::collections::BTreeMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::{NurbsCurve, NurbsSurface};
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::{
    Curve, CurveGeometry, ProceduralCurve, ProceduralSurface, SolvedCurveGeometry,
    SolvedSurfaceGeometry, Surface, SurfaceGeometry,
};
use cadmpeg_ir::ids::{CurveId, ProceduralCurveId, ProceduralSurfaceId, SurfaceId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, NonNegativeLength, NonNegativeReal, NonZeroLength, PositiveLength,
    PositiveReal,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint2, OrthonormalFrame3, UnitVector3};
use cadmpeg_ir::units::{FinitePoint3, FiniteVector3};
use cadmpeg_ir::SourceObjectAssociation;
use serde::{Deserialize, Serialize};

use crate::native::{self, EntryRecord, PropertyRecord};

/// Exact-shape side-entry form.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
enum ShapePayloadForm {
    /// Explicit zero-byte null shape.
    Empty,
    /// Compact text shape-set grammar.
    Text,
    /// Binary shape-set grammar.
    Binary,
}

/// One exact-shape property bound to its side entry.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShapePayloadRecord {
    /// Stable payload identity.
    pub(crate) id: String,
    /// Owning property identity.
    pub(crate) property: String,
    /// Side-entry identity.
    pub(crate) entry: String,
    /// Carrier payload.
    pub(crate) payload: ShapePayload,
}

/// What remains of a payload once its tables have transferred. A null
/// shape has no root count, distinct from a table with no roots.
#[derive(Clone, Debug)]
pub(crate) struct ShapePayloadMeta {
    pub(crate) id: String,
    pub(crate) property: String,
    pub(crate) entry: String,
    pub(crate) root_count: Option<usize>,
}

impl ShapePayloadRecord {
    pub(crate) fn into_meta(self) -> ShapePayloadMeta {
        ShapePayloadMeta {
            id: self.id,
            property: self.property,
            entry: self.entry,
            root_count: self.payload.shape_set().map(|set| set.roots.len()),
        }
    }
}

/// Supported text topology grammar versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TextTopologyVersion {
    /// Version 1.
    V1,
    /// Version 2.
    V2,
    /// Version 3.
    V3,
}

impl TextTopologyVersion {
    /// Returns the wire version number.
    const fn number(self) -> u8 {
        match self {
            Self::V1 => 1,
            Self::V2 => 2,
            Self::V3 => 3,
        }
    }
}

impl TryFrom<u8> for TextTopologyVersion {
    type Error = String;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::V1),
            2 => Ok(Self::V2),
            3 => Ok(Self::V3),
            _ => Err("text topology_version must be in 1..=3".to_owned()),
        }
    }
}

/// Supported binary topology grammar versions.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryTopologyVersion {
    /// Version 1.
    V1,
    /// Version 2.
    V2,
    /// Version 3.
    V3,
    /// Version 4.
    V4,
}

impl BinaryTopologyVersion {
    /// Returns the wire version number.
    const fn number(self) -> u8 {
        match self {
            Self::V1 => 1,
            Self::V2 => 2,
            Self::V3 => 3,
            Self::V4 => 4,
        }
    }
}

impl TryFrom<u8> for BinaryTopologyVersion {
    type Error = String;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        match value {
            1 => Ok(Self::V1),
            2 => Ok(Self::V2),
            3 => Ok(Self::V3),
            4 => Ok(Self::V4),
            _ => Err("binary topology_version must be in 1..=4".to_owned()),
        }
    }
}

/// Parsed exact-shape carrier.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum ShapePayload {
    /// Explicit zero-byte null shape.
    Empty,
    /// Compact text shape-set grammar.
    Text {
        /// Text grammar version.
        version: TextTopologyVersion,
        /// Shared table contents.
        facts: ShapeSet,
    },
    /// Binary shape-set grammar.
    Binary {
        /// Binary grammar version.
        version: BinaryTopologyVersion,
        /// Shared table contents.
        facts: ShapeSet,
    },
}

impl ShapePayload {
    /// Carrier form retained on the CADIR wire.
    const fn form(&self) -> ShapePayloadForm {
        match self {
            Self::Empty => ShapePayloadForm::Empty,
            Self::Text { .. } => ShapePayloadForm::Text,
            Self::Binary { .. } => ShapePayloadForm::Binary,
        }
    }

    /// Returns the grammar version for a nonempty carrier.
    pub(crate) const fn topology_version(&self) -> Option<u8> {
        match self {
            Self::Empty => None,
            Self::Text { version, .. } => Some(version.number()),
            Self::Binary { version, .. } => Some(version.number()),
        }
    }

    /// Shared table contents when the carrier is text or binary.
    pub(crate) const fn shape_set(&self) -> Option<&ShapeSet> {
        match self {
            Self::Empty => None,
            Self::Text { facts, .. } | Self::Binary { facts, .. } => Some(facts),
        }
    }
}

/// Versioned prefix tables shared by text and binary shape sets.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ShapeSet {
    /// Ordered location table with resolved transforms.
    locations: Vec<TextLocation>,
    /// Ordered parameter-space curve table.
    curve2ds: Vec<TextCurve2d>,
    /// Ordered 3D curve table.
    curves: Vec<TextCurve>,
    /// Ordered standalone 3D polygons.
    polygons3d: Vec<TextPolygon3d>,
    /// Ordered polygons indexing triangulation nodes.
    polygons_on_triangulations: Vec<TextPolygonOnTriangulation>,
    /// Ordered exact surface table.
    surfaces: Vec<TextSurface>,
    /// Ordered display triangulation table.
    triangulations: Vec<TextTriangulation>,
    /// Ordered subshape-first topology records.
    tshapes: TextTShapes,
    /// Root shape uses stored after the shape set.
    roots: Vec<TextShapeUse>,
}

/// Immutable tables from one validated shape set.
#[derive(Clone, Copy)]
pub(crate) struct Tables<'a> {
    pub(crate) locations: &'a [TextLocation],
    pub(crate) curve2ds: &'a [TextCurve2d],
    pub(crate) curves: &'a [TextCurve],
    pub(crate) surfaces: &'a [TextSurface],
    pub(crate) polygons3d: &'a [TextPolygon3d],
    pub(crate) polygons_on_triangulations: &'a [TextPolygonOnTriangulation],
    pub(crate) tshapes: &'a TextTShapes,
    pub(crate) triangulations: &'a [TextTriangulation],
    pub(crate) roots: &'a [TextShapeUse],
}

impl<'a> Tables<'a> {
    pub(crate) fn from_payload(payload: &'a ShapePayloadRecord) -> Option<Self> {
        Self::from_shape(&payload.payload)
    }

    pub(crate) fn from_shape(payload: &'a ShapePayload) -> Option<Self> {
        let set = payload.shape_set()?;
        Some(Self {
            locations: &set.locations,
            curve2ds: &set.curve2ds,
            curves: &set.curves,
            surfaces: &set.surfaces,
            polygons3d: &set.polygons3d,
            polygons_on_triangulations: &set.polygons_on_triangulations,
            tshapes: &set.tshapes,
            triangulations: &set.triangulations,
            roots: &set.roots,
        })
    }
}

impl ShapeSet {
    /// Refuses a polygon of an edge that names a node past those of its
    /// triangulation. The record readers check every other table reference.
    fn validate_indexed_polygons(&self) -> Result<(), String> {
        for shape in self.tshapes.iter() {
            let TextTShapeGeometry::Edge {
                representations, ..
            } = &shape.geometry
            else {
                continue;
            };
            for representation in representations {
                match representation {
                    TextEdgeRepresentation::PolygonOnTriangulation {
                        polygon,
                        triangulation,
                        ..
                    } => self.validate_indexed_polygon(*polygon, *triangulation)?,
                    TextEdgeRepresentation::PolygonPair {
                        polygons,
                        triangulation,
                        ..
                    } => {
                        for polygon in polygons {
                            self.validate_indexed_polygon(*polygon, *triangulation)?;
                        }
                    }
                    _ => {}
                }
            }
        }
        Ok(())
    }

    fn validate_indexed_polygon(&self, polygon: usize, triangulation: usize) -> Result<(), String> {
        fn row<T>(table: &[T], index: usize) -> Option<&T> {
            table.get(index.checked_sub(1)?)
        }
        let nodes = row(&self.polygons_on_triangulations, polygon).map(|polygon| &polygon.nodes);
        let node_count = row(&self.triangulations, triangulation).map(|mesh| mesh.nodes().len());
        let (Some(nodes), Some(node_count)) = (nodes, node_count) else {
            return Err(format!(
                "edge indexed polygon {polygon} or triangulation {triangulation} is out of range"
            ));
        };
        for node in nodes {
            if !usize::try_from(*node).is_ok_and(|node| (1..=node_count).contains(&node)) {
                return Err(format!(
                    "edge indexed polygon index {node} is out of range 1..={node_count}"
                ));
            }
        }
        Ok(())
    }
}

/// Topological shape family.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TextShapeKind {
    Vertex,
    Edge,
    Wire,
    Face,
    Shell,
    Solid,
    CompSolid,
    Compound,
}

/// Orientation of one shape use.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum TextOrientation {
    Forward,
    Reversed,
    Internal,
    External,
}

/// One oriented, located use of a topology record.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct TextShapeUse {
    /// One-based `tshapes` index.
    pub(crate) shape: usize,
    /// Use orientation.
    pub(crate) orientation: TextOrientation,
    /// One-based location index, or zero for identity.
    pub(crate) location: LocationRef,
}

/// One vertex point representation.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(
    try_from = "TextPointRepresentationWire",
    into = "TextPointRepresentationWire"
)]
pub(crate) enum TextPointRepresentation {
    /// Kind 1: point on a 3D curve.
    Curve3d {
        /// Curve parameter.
        parameter: FiniteReal,
        /// One-based 3D curve index.
        curve: usize,
        /// Location index, or zero for identity.
        location: usize,
    },
    /// Kind 2: point on a parameter-space curve of a surface.
    Pcurve {
        /// Parameter-curve parameter.
        parameter: FiniteReal,
        /// One-based 2D curve index.
        curve: usize,
        /// One-based surface index.
        surface: usize,
        /// Location index, or zero for identity.
        location: usize,
    },
    /// Kind 3: point on a surface.
    Surface {
        /// First surface parameter.
        parameter: FiniteReal,
        /// Second surface parameter.
        second_parameter: FiniteReal,
        /// One-based surface index.
        surface: usize,
        /// Location index, or zero for identity.
        location: usize,
    },
}

impl TextPointRepresentation {
    /// Representation family code 1 through 3 retained on the CADIR wire.
    const fn kind(&self) -> u8 {
        match self {
            Self::Curve3d { .. } => 1,
            Self::Pcurve { .. } => 2,
            Self::Surface { .. } => 3,
        }
    }
}

#[derive(Serialize, Deserialize)]
struct TextPointRepresentationWire {
    parameter: FiniteReal,
    second_parameter: Option<FiniteReal>,
    kind: u8,
    curve: Option<usize>,
    surface: Option<usize>,
    location: usize,
}

impl From<TextPointRepresentation> for TextPointRepresentationWire {
    fn from(value: TextPointRepresentation) -> Self {
        let kind = value.kind();
        match value {
            TextPointRepresentation::Curve3d {
                parameter,
                curve,
                location,
            } => Self {
                parameter,
                second_parameter: None,
                kind,
                curve: Some(curve),
                surface: None,
                location,
            },
            TextPointRepresentation::Pcurve {
                parameter,
                curve,
                surface,
                location,
            } => Self {
                parameter,
                second_parameter: None,
                kind,
                curve: Some(curve),
                surface: Some(surface),
                location,
            },
            TextPointRepresentation::Surface {
                parameter,
                second_parameter,
                surface,
                location,
            } => Self {
                parameter,
                second_parameter: Some(second_parameter),
                kind,
                curve: None,
                surface: Some(surface),
                location,
            },
        }
    }
}

impl TryFrom<TextPointRepresentationWire> for TextPointRepresentation {
    type Error = String;

    fn try_from(wire: TextPointRepresentationWire) -> Result<Self, Self::Error> {
        match (
            wire.kind,
            wire.parameter,
            wire.second_parameter,
            wire.curve,
            wire.surface,
            wire.location,
        ) {
            (1, parameter, None, Some(curve), None, location) => Ok(Self::Curve3d {
                parameter,
                curve,
                location,
            }),
            (2, parameter, None, Some(curve), Some(surface), location) => Ok(Self::Pcurve {
                parameter,
                curve,
                surface,
                location,
            }),
            (3, parameter, Some(second_parameter), None, Some(surface), location) => {
                Ok(Self::Surface {
                    parameter,
                    second_parameter,
                    surface,
                    location,
                })
            }
            _ => Err("vertex representation kind disagrees with payload fields".to_owned()),
        }
    }
}

/// One edge representation record.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "TextEdgeRepresentationWire")]
pub(crate) enum TextEdgeRepresentation {
    /// Kind 1: exact 3D curve.
    Curve3d {
        /// One-based 3D curve index.
        curve: usize,
        /// Location index, or zero for identity.
        location: usize,
        /// Curve parameter range.
        parameter_range: [FiniteReal; 2],
    },
    /// Kind 2: one parameter-space curve on a surface.
    Pcurve {
        /// One-based 2D curve index.
        curve: usize,
        /// One-based surface index.
        surface: usize,
        /// Surface location index, or zero for identity.
        location: usize,
        /// Parameter-curve range.
        parameter_range: [FiniteReal; 2],
        /// Optional V2 cached UV endpoints.
        uv_endpoints: Option<[FinitePoint2; 2]>,
    },
    /// Kind 3: a pair of parameter-space curves on one surface.
    PcurvePair {
        /// One-based primary and secondary 2D curve indices.
        curves: [usize; 2],
        /// Continuity token joining the pair.
        continuity: String,
        /// One-based surface index.
        surface: usize,
        /// Surface location index, or zero for identity.
        location: usize,
        /// Parameter-curve range.
        parameter_range: [FiniteReal; 2],
        /// Optional V2 cached UV endpoints.
        uv_endpoints: Option<[FinitePoint2; 2]>,
    },
    /// Kind 4: regularity between two surfaces.
    Regularity {
        /// Continuity token.
        continuity: String,
        /// One-based first and second surface indices.
        surfaces: [usize; 2],
        /// First and second location indices.
        locations: [usize; 2],
    },
    /// Kind 5: standalone 3D polygon.
    Polygon3d {
        /// One-based 3D polygon index.
        polygon: usize,
        /// Location index, or zero for identity.
        location: usize,
    },
    /// Kind 6: polygon on one triangulation.
    PolygonOnTriangulation {
        /// One-based polygon-on-triangulation index.
        polygon: usize,
        /// One-based triangulation index.
        triangulation: usize,
        /// Location index, or zero for identity.
        location: usize,
    },
    /// Kind 7: a pair of polygons on one triangulation.
    PolygonPair {
        /// One-based primary and secondary polygon-on-triangulation indices.
        polygons: [usize; 2],
        /// One-based triangulation index.
        triangulation: usize,
        /// Location index, or zero for identity.
        location: usize,
    },
}

impl TextEdgeRepresentation {
    /// Representation code 1 through 7 retained on the CADIR wire.
    const fn kind(&self) -> u8 {
        match self {
            Self::Curve3d { .. } => 1,
            Self::Pcurve { .. } => 2,
            Self::PcurvePair { .. } => 3,
            Self::Regularity { .. } => 4,
            Self::Polygon3d { .. } => 5,
            Self::PolygonOnTriangulation { .. } => 6,
            Self::PolygonPair { .. } => 7,
        }
    }

    /// Primary location index, or zero for identity.
    pub(crate) const fn location(&self) -> usize {
        match *self {
            Self::Curve3d { location, .. }
            | Self::Pcurve { location, .. }
            | Self::PcurvePair { location, .. }
            | Self::Regularity {
                locations: [location, _],
                ..
            }
            | Self::Polygon3d { location, .. }
            | Self::PolygonOnTriangulation { location, .. }
            | Self::PolygonPair { location, .. } => location,
        }
    }

    /// Parameter range when the representation carries one.
    pub(crate) const fn parameter_range(&self) -> Option<[FiniteReal; 2]> {
        match *self {
            Self::Curve3d {
                parameter_range, ..
            }
            | Self::Pcurve {
                parameter_range, ..
            }
            | Self::PcurvePair {
                parameter_range, ..
            } => Some(parameter_range),
            _ => None,
        }
    }
}

#[derive(Deserialize)]
struct TextEdgeRepresentationWire {
    kind: u8,
    primary: usize,
    secondary: Option<usize>,
    surface: Option<usize>,
    second_surface: Option<usize>,
    location: usize,
    second_location: Option<usize>,
    parameter_range: Option<[FiniteReal; 2]>,
    continuity: Option<String>,
    uv_endpoints: Option<[FinitePoint2; 2]>,
}

/// The retained wire shape, borrowed from the representation it states.
///
/// Every other member is a scalar; the continuity token is the one value the
/// record owns, and writing it needs no copy.
#[derive(Serialize)]
struct TextEdgeRepresentationOut<'a> {
    kind: u8,
    primary: usize,
    secondary: Option<usize>,
    surface: Option<usize>,
    second_surface: Option<usize>,
    location: usize,
    second_location: Option<usize>,
    parameter_range: Option<[f64; 2]>,
    continuity: Option<&'a str>,
    uv_endpoints: Option<[Point2; 2]>,
}

impl Serialize for TextEdgeRepresentation {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        TextEdgeRepresentationOut::new(self).serialize(serializer)
    }
}

impl<'a> TextEdgeRepresentationOut<'a> {
    fn new(value: &'a TextEdgeRepresentation) -> Self {
        let kind = value.kind();
        match *value {
            TextEdgeRepresentation::Curve3d {
                curve,
                location,
                parameter_range,
            } => Self {
                kind,
                primary: curve,
                secondary: None,
                surface: None,
                second_surface: None,
                location,
                second_location: None,
                parameter_range: Some(parameter_range.map(FiniteReal::get)),
                continuity: None,
                uv_endpoints: None,
            },
            TextEdgeRepresentation::Pcurve {
                curve,
                surface,
                location,
                parameter_range,
                uv_endpoints,
            } => Self {
                kind,
                primary: curve,
                secondary: None,
                surface: Some(surface),
                second_surface: None,
                location,
                second_location: None,
                parameter_range: Some(parameter_range.map(FiniteReal::get)),
                continuity: None,
                uv_endpoints: uv_endpoints.map(|points| points.map(FinitePoint2::get)),
            },
            TextEdgeRepresentation::PcurvePair {
                curves,
                ref continuity,
                surface,
                location,
                parameter_range,
                uv_endpoints,
            } => Self {
                kind,
                primary: curves[0],
                secondary: Some(curves[1]),
                surface: Some(surface),
                second_surface: None,
                location,
                second_location: None,
                parameter_range: Some(parameter_range.map(FiniteReal::get)),
                continuity: Some(continuity),
                uv_endpoints: uv_endpoints.map(|points| points.map(FinitePoint2::get)),
            },
            TextEdgeRepresentation::Regularity {
                ref continuity,
                surfaces,
                locations,
            } => Self {
                kind,
                primary: 0,
                secondary: None,
                surface: Some(surfaces[0]),
                second_surface: Some(surfaces[1]),
                location: locations[0],
                second_location: Some(locations[1]),
                parameter_range: None,
                continuity: Some(continuity),
                uv_endpoints: None,
            },
            TextEdgeRepresentation::Polygon3d { polygon, location } => Self {
                kind,
                primary: polygon,
                secondary: None,
                surface: None,
                second_surface: None,
                location,
                second_location: None,
                parameter_range: None,
                continuity: None,
                uv_endpoints: None,
            },
            TextEdgeRepresentation::PolygonOnTriangulation {
                polygon,
                triangulation,
                location,
            } => Self {
                kind,
                primary: polygon,
                secondary: None,
                surface: Some(triangulation),
                second_surface: None,
                location,
                second_location: None,
                parameter_range: None,
                continuity: None,
                uv_endpoints: None,
            },
            TextEdgeRepresentation::PolygonPair {
                polygons,
                triangulation,
                location,
            } => Self {
                kind,
                primary: polygons[0],
                secondary: Some(polygons[1]),
                surface: Some(triangulation),
                second_surface: None,
                location,
                second_location: None,
                parameter_range: None,
                continuity: None,
                uv_endpoints: None,
            },
        }
    }
}

impl TryFrom<TextEdgeRepresentationWire> for TextEdgeRepresentation {
    type Error = String;

    fn try_from(wire: TextEdgeRepresentationWire) -> Result<Self, Self::Error> {
        match (
            wire.kind,
            wire.primary,
            wire.secondary,
            wire.surface,
            wire.second_surface,
            wire.location,
            wire.second_location,
            wire.parameter_range,
            wire.continuity,
            wire.uv_endpoints,
        ) {
            (1, curve, None, None, None, location, None, Some(parameter_range), None, None) => {
                Ok(Self::Curve3d {
                    curve,
                    location,
                    parameter_range,
                })
            }
            (
                2,
                curve,
                None,
                Some(surface),
                None,
                location,
                None,
                Some(parameter_range),
                None,
                uv_endpoints,
            ) => Ok(Self::Pcurve {
                curve,
                surface,
                location,
                parameter_range,
                uv_endpoints,
            }),
            (
                3,
                primary,
                Some(secondary),
                Some(surface),
                None,
                location,
                None,
                Some(parameter_range),
                Some(continuity),
                uv_endpoints,
            ) => Ok(Self::PcurvePair {
                curves: [primary, secondary],
                continuity,
                surface,
                location,
                parameter_range,
                uv_endpoints,
            }),
            (
                4,
                0,
                None,
                Some(first_surface),
                Some(second_surface),
                location,
                Some(second_location),
                None,
                Some(continuity),
                None,
            ) => Ok(Self::Regularity {
                continuity,
                surfaces: [first_surface, second_surface],
                locations: [location, second_location],
            }),
            (5, polygon, None, None, None, location, None, None, None, None) => {
                Ok(Self::Polygon3d { polygon, location })
            }
            (6, polygon, None, Some(triangulation), None, location, None, None, None, None) => {
                Ok(Self::PolygonOnTriangulation {
                    polygon,
                    triangulation,
                    location,
                })
            }
            (
                7,
                primary,
                Some(secondary),
                Some(triangulation),
                None,
                location,
                None,
                None,
                None,
                None,
            ) => Ok(Self::PolygonPair {
                polygons: [primary, secondary],
                triangulation,
                location,
            }),
            _ => Err("edge representation kind disagrees with payload fields".to_owned()),
        }
    }
}

/// Geometry and flags specific to a topology record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum TextTShapeGeometry {
    Vertex {
        tolerance: FiniteReal,
        point: FinitePoint3,
        representations: Vec<TextPointRepresentation>,
    },
    Edge {
        tolerance: FiniteReal,
        same_parameter: bool,
        same_range: bool,
        degenerated: bool,
        representations: Vec<TextEdgeRepresentation>,
    },
    Face {
        natural_restriction: bool,
        tolerance: FiniteReal,
        surface: Option<TableRef<TextSurface>>,
        location: LocationRef,
        triangulation: Option<TableRef<TextTriangulation>>,
    },
    Wire,
    Shell,
    Solid,
    CompSolid,
    Compound,
}

impl TextTShapeGeometry {
    /// Shape family retained as `kind` on the CADIR wire.
    const fn kind(&self) -> TextShapeKind {
        match self {
            Self::Vertex { .. } => TextShapeKind::Vertex,
            Self::Edge { .. } => TextShapeKind::Edge,
            Self::Face { .. } => TextShapeKind::Face,
            Self::Wire => TextShapeKind::Wire,
            Self::Shell => TextShapeKind::Shell,
            Self::Solid => TextShapeKind::Solid,
            Self::CompSolid => TextShapeKind::CompSolid,
            Self::Compound => TextShapeKind::Compound,
        }
    }
}

/// An identity placement or a nonzero location-table reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(from = "usize", into = "usize")]
pub(crate) enum LocationRef {
    /// The identity placement.
    Identity,
    /// A stored placement.
    Table(TableRef<TextLocation>),
}

impl From<usize> for LocationRef {
    fn from(index: usize) -> Self {
        TableRef::optional(index).map_or(Self::Identity, Self::Table)
    }
}

impl From<LocationRef> for usize {
    fn from(value: LocationRef) -> Self {
        value.index()
    }
}

impl LocationRef {
    /// Returns the location wire index.
    fn index(self) -> usize {
        match self {
            Self::Identity => 0,
            Self::Table(index) => index.index(),
        }
    }

    /// Resolves a placement against the location table.
    pub(crate) fn resolve(self, table: &[TextLocation]) -> Result<Transform, CodecError> {
        match self {
            Self::Identity => Ok(Transform::identity()),
            Self::Table(index) => Ok(index.resolve(table)?.transform),
        }
    }
}

/// A nonzero one-based reference to an owned table.
#[derive(Debug)]
pub(crate) struct TableRef<T> {
    index: std::num::NonZeroUsize,
    table: std::marker::PhantomData<fn() -> T>,
}

impl<T> PartialEq for TableRef<T> {
    fn eq(&self, other: &Self) -> bool {
        self.index == other.index
    }
}

impl<T> Eq for TableRef<T> {}

impl<T> Copy for TableRef<T> {}

impl<T> Clone for TableRef<T> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T> TableRef<T> {
    /// Admits a nonzero table index.
    fn new(index: usize) -> Result<Self, String> {
        Self::optional(index).ok_or_else(|| "table reference must be nonzero".to_owned())
    }

    /// Admits an optional one-based table index.
    fn optional(index: usize) -> Option<Self> {
        std::num::NonZeroUsize::new(index).map(|index| Self {
            index,
            table: std::marker::PhantomData,
        })
    }

    /// Returns the one-based wire index.
    pub(crate) fn index(self) -> usize {
        self.index.get()
    }

    /// Resolves the reference against its table.
    pub(crate) fn resolve(self, table: &[T]) -> Result<&T, CodecError> {
        table.get(self.index.get() - 1).ok_or_else(|| {
            CodecError::malformed(format_args!(
                "table reference {} is out of range",
                self.index
            ))
        })
    }
}

/// One subshape-first topology record.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct TextTShape {
    /// Family-specific geometry, including geometry-less families.
    pub(crate) geometry: TextTShapeGeometry,
    /// Free, modified, checked, orientable, closed, infinite, convex flags.
    pub(crate) flags: [bool; 7],
    /// Ordered child uses.
    pub(crate) children: Vec<TextShapeUse>,
}

impl TextTShape {
    /// Shape family retained as `kind` on the CADIR wire.
    pub(crate) const fn kind(&self) -> TextShapeKind {
        self.geometry.kind()
    }
}

#[derive(Deserialize)]
struct TextTShapeWire {
    index: usize,
    kind: TextShapeKind,
    geometry: TextTShapeGeometryWire,
    flags: [bool; 7],
    children: Vec<TextShapeUse>,
}

#[derive(cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum TextTShapeGeometryWire {
    Vertex {
        tolerance: FiniteReal,
        point: FinitePoint3,
        representations: Vec<TextPointRepresentation>,
    },
    Edge {
        tolerance: FiniteReal,
        same_parameter: bool,
        same_range: bool,
        degenerated: bool,
        representations: Vec<TextEdgeRepresentation>,
    },
    Face {
        natural_restriction: bool,
        tolerance: FiniteReal,
        surface: usize,
        location: usize,
        triangulation: Option<usize>,
    },
    Empty,
}

/// The retained wire shape of one topology record, borrowed from the record.
///
/// Reading owns the tables it builds; writing states the one-based position and
/// the family, which are derived, and borrows everything else.
#[derive(Serialize)]
struct TextTShapeOut<'a> {
    index: usize,
    kind: TextShapeKind,
    geometry: TextTShapeGeometryOut<'a>,
    flags: [bool; 7],
    children: &'a [TextShapeUse],
}

#[derive(Serialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
enum TextTShapeGeometryOut<'a> {
    Vertex {
        tolerance: f64,
        point: FinitePoint3,
        representations: &'a [TextPointRepresentation],
    },
    Edge {
        tolerance: f64,
        same_parameter: bool,
        same_range: bool,
        degenerated: bool,
        representations: &'a [TextEdgeRepresentation],
    },
    Face {
        natural_restriction: bool,
        tolerance: f64,
        surface: usize,
        location: usize,
        triangulation: Option<usize>,
    },
    Empty,
}

impl<'a> TextTShapeOut<'a> {
    fn new(position: usize, value: &'a TextTShape) -> Self {
        let geometry = match &value.geometry {
            TextTShapeGeometry::Vertex {
                tolerance,
                point,
                representations,
            } => TextTShapeGeometryOut::Vertex {
                tolerance: tolerance.get(),
                point: *point,
                representations,
            },
            TextTShapeGeometry::Edge {
                tolerance,
                same_parameter,
                same_range,
                degenerated,
                representations,
            } => TextTShapeGeometryOut::Edge {
                tolerance: tolerance.get(),
                same_parameter: *same_parameter,
                same_range: *same_range,
                degenerated: *degenerated,
                representations,
            },
            TextTShapeGeometry::Face {
                natural_restriction,
                tolerance,
                surface,
                location,
                triangulation,
            } => TextTShapeGeometryOut::Face {
                natural_restriction: *natural_restriction,
                tolerance: tolerance.get(),
                surface: surface.map_or(0, TableRef::index),
                location: location.index(),
                triangulation: triangulation.map(TableRef::index),
            },
            TextTShapeGeometry::Wire
            | TextTShapeGeometry::Shell
            | TextTShapeGeometry::Solid
            | TextTShapeGeometry::CompSolid
            | TextTShapeGeometry::Compound => TextTShapeGeometryOut::Empty,
        };
        Self {
            index: position + 1,
            kind: value.kind(),
            geometry,
            flags: value.flags,
            children: &value.children,
        }
    }
}

/// Topology records whose one-based identity is their collection position.
#[derive(Debug, Clone, Default, PartialEq, Deserialize)]
#[serde(try_from = "Vec<TextTShapeWire>")]
pub(crate) struct TextTShapes(Vec<TextTShape>);

impl Serialize for TextTShapes {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(
            self.0
                .iter()
                .enumerate()
                .map(|(position, value)| TextTShapeOut::new(position, value)),
        )
    }
}

impl TextTShapes {
    /// Resolve a one-based topology identity without unchecked subtraction.
    pub(crate) fn resolve(&self, index: usize) -> Result<&TextTShape, CodecError> {
        index
            .checked_sub(1)
            .and_then(|position| self.0.get(position))
            .ok_or_else(|| CodecError::malformed(format_args!("missing TShape {index}")))
    }
}

impl std::ops::Deref for TextTShapes {
    type Target = [TextTShape];

    fn deref(&self) -> &Self::Target {
        &self.0
    }
}

impl From<Vec<TextTShape>> for TextTShapes {
    fn from(shapes: Vec<TextTShape>) -> Self {
        // Native records have no independent index; position defines identity.
        Self(shapes)
    }
}

impl TryFrom<Vec<TextTShapeWire>> for TextTShapes {
    type Error = String;

    fn try_from(shapes: Vec<TextTShapeWire>) -> Result<Self, Self::Error> {
        shapes
            .into_iter()
            .enumerate()
            .map(|(position, wire)| {
                if wire.index != position + 1 {
                    return Err(format!(
                        "tshapes[{position}].index must equal {}",
                        position + 1
                    ));
                }
                wire.try_into()
            })
            .collect::<Result<Vec<_>, _>>()
            .map(Self)
    }
}

impl TryFrom<TextTShapeWire> for TextTShape {
    type Error = String;

    fn try_from(wire: TextTShapeWire) -> Result<Self, Self::Error> {
        let geometry = match (wire.kind, wire.geometry) {
            (
                TextShapeKind::Vertex,
                TextTShapeGeometryWire::Vertex {
                    tolerance,
                    point,
                    representations,
                },
            ) => TextTShapeGeometry::Vertex {
                tolerance,
                point,
                representations,
            },
            (
                TextShapeKind::Edge,
                TextTShapeGeometryWire::Edge {
                    tolerance,
                    same_parameter,
                    same_range,
                    degenerated,
                    representations,
                },
            ) => TextTShapeGeometry::Edge {
                tolerance,
                same_parameter,
                same_range,
                degenerated,
                representations,
            },
            (
                TextShapeKind::Face,
                TextTShapeGeometryWire::Face {
                    natural_restriction,
                    tolerance,
                    surface,
                    location,
                    triangulation,
                },
            ) => TextTShapeGeometry::Face {
                natural_restriction,
                tolerance,
                surface: TableRef::optional(surface),
                location: location.into(),
                triangulation: triangulation
                    .map(TableRef::new)
                    .transpose()
                    .map_err(|error| format!("triangulation: {error}"))?,
            },
            (TextShapeKind::Wire, TextTShapeGeometryWire::Empty) => TextTShapeGeometry::Wire,
            (TextShapeKind::Shell, TextTShapeGeometryWire::Empty) => TextTShapeGeometry::Shell,
            (TextShapeKind::Solid, TextTShapeGeometryWire::Empty) => TextTShapeGeometry::Solid,
            (TextShapeKind::CompSolid, TextTShapeGeometryWire::Empty) => {
                TextTShapeGeometry::CompSolid
            }
            (TextShapeKind::Compound, TextTShapeGeometryWire::Empty) => {
                TextTShapeGeometry::Compound
            }
            _ => return Err("TShape kind disagrees with geometry".to_owned()),
        };
        Ok(Self {
            geometry,
            flags: wire.flags,
            children: wire.children,
        })
    }
}

/// One standalone 3D polygon carrier.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct TextPolygon3d {
    /// Chordal deflection.
    pub(crate) deflection: NonNegativeReal,
    /// Ordered model-space nodes.
    pub(crate) nodes: Vec<FinitePoint3>,
    /// Optional per-node curve parameters.
    pub(crate) parameters: Option<Vec<FiniteReal>>,
}

/// One polygon whose indices address a triangulation node table.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct TextPolygonOnTriangulation {
    /// One-based source node indices.
    pub(crate) nodes: Vec<u32>,
    /// Chordal deflection.
    pub(crate) deflection: NonNegativeReal,
    /// Optional per-node curve parameters.
    pub(crate) parameters: Option<Vec<FiniteReal>>,
}

fn admit_polygon_deflection(value: FiniteReal) -> Result<NonNegativeReal, CodecError> {
    NonNegativeReal::from_finite(value).ok_or_else(|| {
        CodecError::Malformed("polygon deflection must be finite and non-negative".into())
    })
}

/// A rational or non-rational 2D B-spline curve.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct NurbsCurve2d {
    /// Curve degree.
    pub(crate) degree: u32,
    /// Full knot vector.
    pub(crate) knots: Vec<FiniteReal>,
    /// Ordered parameter-space poles.
    pub(crate) control_points: Vec<FinitePoint2>,
    /// Optional rational weights.
    pub(crate) weights: Option<Vec<FiniteReal>>,
    /// Periodicity flag.
    pub(crate) periodic: bool,
}

/// Admitted count of inline geometry records over one leaf record.
///
/// A geometry record states its basis or directrix inline, so one input token
/// or byte adds a record and an input of ordinary size can nest deeper than the
/// stack holds. `NestedCurve2d`, `NestedCurve` and `NestedSurface` own this
/// count: every recursive field of `TextCurve2d`, `TextCurve` and `TextSurface`
/// is one of them, and each refuses a record whose own count is already the
/// bound. No deeper tree exists to parse, deserialize or walk, so
/// `census_surface`, `append_text_surface`, `append_text_curve`,
/// `surface_parameter_affine` and `pcurve_geometry` hold no budget of their
/// own. An extrusion or revolution directrix spends the same count as its
/// surface, so the count is the records in one table entry, not per type.
///
/// The three readers restate the number because their recursion descends before
/// any record is constructed: the reader guard bounds the parse stack, these
/// carriers bound the value. One table entry therefore costs at most
/// `MAX_GEOMETRY_NESTING_DEPTH + 1` parse frames on either route.
///
/// The native trees are not neutral carriers. `MAX_GEOMETRY_NESTING` bounds the
/// neutral chain separately, in the carrier constructors `topology_transfer`
/// calls.
// resource-cap: MAX_GEOMETRY_NESTING_DEPTH = 2
const MAX_GEOMETRY_NESTING_DEPTH: usize = 64;

/// One exact parameter-space curve record.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum TextCurve2d {
    /// Infinite line.
    Line {
        origin: FinitePoint2,
        direction: FinitePoint2,
    },
    /// Full circle with its oriented parameter frame.
    Circle {
        center: FinitePoint2,
        x_axis: FinitePoint2,
        y_axis: FinitePoint2,
        radius: FiniteReal,
    },
    /// Full ellipse.
    Ellipse {
        center: FinitePoint2,
        x_axis: FinitePoint2,
        y_axis: FinitePoint2,
        major_radius: FiniteReal,
        minor_radius: FiniteReal,
    },
    /// Parabola.
    Parabola {
        vertex: FinitePoint2,
        x_axis: FinitePoint2,
        y_axis: FinitePoint2,
        focal_distance: FiniteReal,
    },
    /// Hyperbola.
    Hyperbola {
        center: FinitePoint2,
        x_axis: FinitePoint2,
        y_axis: FinitePoint2,
        major_radius: FiniteReal,
        minor_radius: FiniteReal,
    },
    /// Rational or non-rational B-spline.
    Nurbs(NurbsCurve2d),
    /// Parameter restriction of an inline basis curve.
    Trimmed {
        parameter_range: [FiniteReal; 2],
        basis: NestedCurve2d,
    },
    /// Signed planar offset of an inline basis curve.
    Offset {
        distance: FiniteReal,
        basis: NestedCurve2d,
    },
}

/// The depth of one more inline record over a basis of depth `inner`.
fn nested_depth(inner: usize, kind: &str) -> Result<usize, String> {
    let depth = inner + 1;
    if depth > MAX_GEOMETRY_NESTING_DEPTH {
        return Err(format!(
            "{kind} nesting exceeds {MAX_GEOMETRY_NESTING_DEPTH}"
        ));
    }
    Ok(depth)
}

impl TextCurve2d {
    /// Inline records this curve carries over its leaf record.
    const fn nesting_depth(&self) -> usize {
        match self {
            Self::Line { .. }
            | Self::Circle { .. }
            | Self::Ellipse { .. }
            | Self::Parabola { .. }
            | Self::Hyperbola { .. }
            | Self::Nurbs(_) => 0,
            Self::Trimmed { basis, .. } | Self::Offset { basis, .. } => basis.depth,
        }
    }
}

/// One inline parameter-space basis curve, with the records it carries.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "Box<TextCurve2d>")]
pub(crate) struct NestedCurve2d {
    curve: Box<TextCurve2d>,
    depth: usize,
}

impl NestedCurve2d {
    /// Admits `curve` as the basis of one more inline record.
    pub(crate) fn try_new(curve: TextCurve2d) -> Result<Self, String> {
        let depth = nested_depth(curve.nesting_depth(), "parameter-curve")?;
        Ok(Self {
            curve: Box::new(curve),
            depth,
        })
    }

    /// The carried record.
    pub(crate) fn curve(&self) -> &TextCurve2d {
        &self.curve
    }
}

impl TryFrom<Box<TextCurve2d>> for NestedCurve2d {
    type Error = String;

    fn try_from(curve: Box<TextCurve2d>) -> Result<Self, Self::Error> {
        Self::try_new(*curve)
    }
}

impl Serialize for NestedCurve2d {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.curve.serialize(serializer)
    }
}

/// One factor in a compound location.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct LocationFactor {
    /// One-based index of an earlier location.
    location: usize,
    /// Signed composition power.
    power: i64,
}

/// One text B-rep location record.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct TextLocation {
    /// Ordered source factors; empty for an elementary transform.
    pub(crate) factors: Vec<LocationFactor>,
    /// Fully composed affine transform.
    pub(crate) transform: Transform,
}

/// Supported byte-exact 3D curve records from the text carrier table.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum TextCurve {
    /// Infinite line.
    Line {
        origin: FinitePoint3,
        direction: FiniteVector3,
    },
    /// Full circle.
    Circle {
        center: FinitePoint3,
        axis: FiniteVector3,
        ref_direction: FiniteVector3,
        radius: FiniteReal,
    },
    /// Full ellipse.
    Ellipse {
        center: FinitePoint3,
        axis: FiniteVector3,
        major_direction: FiniteVector3,
        major_radius: FiniteReal,
        minor_radius: FiniteReal,
    },
    /// Parabola.
    Parabola {
        vertex: FinitePoint3,
        axis: FiniteVector3,
        major_direction: FiniteVector3,
        focal_distance: FiniteReal,
    },
    /// Hyperbola.
    Hyperbola {
        center: FinitePoint3,
        axis: FiniteVector3,
        major_direction: FiniteVector3,
        major_radius: FiniteReal,
        minor_radius: FiniteReal,
    },
    /// Rational or non-rational B-spline curve.
    Nurbs(NurbsCurve),
    /// A parameter sub-range of an inline basis curve.
    Trimmed {
        parameter_range: [FiniteReal; 2],
        basis: NestedCurve,
    },
    /// A signed offset from an inline basis curve in a fixed direction.
    Offset {
        distance: FiniteReal,
        direction: FiniteVector3,
        basis: NestedCurve,
    },
}

impl TextCurve {
    /// Inline records this curve carries over its leaf record.
    const fn nesting_depth(&self) -> usize {
        match self {
            Self::Line { .. }
            | Self::Circle { .. }
            | Self::Ellipse { .. }
            | Self::Parabola { .. }
            | Self::Hyperbola { .. }
            | Self::Nurbs(_) => 0,
            Self::Trimmed { basis, .. } | Self::Offset { basis, .. } => basis.depth,
        }
    }
}

/// One inline 3D basis or directrix curve, with the records it carries.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "Box<TextCurve>")]
pub(crate) struct NestedCurve {
    curve: Box<TextCurve>,
    depth: usize,
}

impl NestedCurve {
    /// Admits `curve` as the basis or directrix of one more inline record.
    pub(crate) fn try_new(curve: TextCurve) -> Result<Self, String> {
        let depth = nested_depth(curve.nesting_depth(), "3D curve")?;
        Ok(Self {
            curve: Box::new(curve),
            depth,
        })
    }

    /// The carried record.
    pub(crate) fn curve(&self) -> &TextCurve {
        &self.curve
    }
}

impl TryFrom<Box<TextCurve>> for NestedCurve {
    type Error = String;

    fn try_from(curve: Box<TextCurve>) -> Result<Self, Self::Error> {
        Self::try_new(*curve)
    }
}

impl Serialize for NestedCurve {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.curve.serialize(serializer)
    }
}

/// Supported byte-exact surface records from the text carrier table.
#[derive(Debug, Clone, PartialEq, Serialize, cadmpeg_derive::DeserializeTagged)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum TextSurface {
    /// Infinite plane.
    Plane {
        origin: FinitePoint3,
        axis: FiniteVector3,
        u_axis: FiniteVector3,
        v_reversed: bool,
    },
    /// Circular cylinder.
    Cylinder {
        origin: FinitePoint3,
        axis: FiniteVector3,
        ref_direction: FiniteVector3,
        radius: FiniteReal,
        u_reversed: bool,
    },
    /// Circular cone.
    Cone {
        origin: FinitePoint3,
        axis: FiniteVector3,
        ref_direction: FiniteVector3,
        radius: FiniteReal,
        half_angle: FiniteReal,
        u_reversed: bool,
    },
    /// Sphere.
    Sphere {
        center: FinitePoint3,
        axis: FiniteVector3,
        ref_direction: FiniteVector3,
        radius: FiniteReal,
        u_reversed: bool,
    },
    /// Torus.
    Torus {
        center: FinitePoint3,
        axis: FiniteVector3,
        ref_direction: FiniteVector3,
        major_radius: FiniteReal,
        minor_radius: FiniteReal,
        u_reversed: bool,
    },
    /// Rational or non-rational tensor-product B-spline surface.
    Nurbs(NurbsSurface),
    /// Translation of an inline directrix curve.
    Extrusion {
        direction: FiniteVector3,
        directrix: NestedCurve,
    },
    /// Revolution of an inline directrix around an axis.
    Revolution {
        axis_origin: FinitePoint3,
        axis_direction: FiniteVector3,
        directrix: NestedCurve,
    },
    /// Rectangular parameter sub-range of an inline basis surface.
    Trimmed {
        parameter_ranges: [[FiniteReal; 2]; 2],
        basis: NestedSurface,
    },
    /// Signed normal offset from an inline basis surface.
    Offset {
        distance: FiniteReal,
        basis: NestedSurface,
    },
}

impl TextSurface {
    /// Whether the surface's OCCT frame is left-handed. The neutral carrier
    /// keeps the right-handed frame and a reversed parameter, so its normal is
    /// opposite the OCCT normal; a trimmed or offset surface inherits it from
    /// its basis.
    pub(crate) fn normal_reversed(&self) -> bool {
        match self {
            Self::Plane { v_reversed, .. } => *v_reversed,
            Self::Cylinder { u_reversed, .. }
            | Self::Cone { u_reversed, .. }
            | Self::Sphere { u_reversed, .. }
            | Self::Torus { u_reversed, .. } => *u_reversed,
            Self::Trimmed { basis, .. } | Self::Offset { basis, .. } => {
                basis.surface().normal_reversed()
            }
            Self::Nurbs(_) | Self::Extrusion { .. } | Self::Revolution { .. } => false,
        }
    }

    /// Inline records this surface carries over its leaf record.
    const fn nesting_depth(&self) -> usize {
        match self {
            Self::Plane { .. }
            | Self::Cylinder { .. }
            | Self::Cone { .. }
            | Self::Sphere { .. }
            | Self::Torus { .. }
            | Self::Nurbs(_) => 0,
            Self::Extrusion { directrix, .. } | Self::Revolution { directrix, .. } => {
                directrix.depth
            }
            Self::Trimmed { basis, .. } | Self::Offset { basis, .. } => basis.depth,
        }
    }
}

/// One inline basis surface, with the records it carries.
#[derive(Debug, Clone, PartialEq, Deserialize)]
#[serde(try_from = "Box<TextSurface>")]
pub(crate) struct NestedSurface {
    surface: Box<TextSurface>,
    depth: usize,
}

impl NestedSurface {
    /// Admits `surface` as the basis of one more inline record.
    pub(crate) fn try_new(surface: TextSurface) -> Result<Self, String> {
        let depth = nested_depth(surface.nesting_depth(), "surface")?;
        Ok(Self {
            surface: Box::new(surface),
            depth,
        })
    }

    /// The carried record.
    pub(crate) fn surface(&self) -> &TextSurface {
        &self.surface
    }
}

impl TryFrom<Box<TextSurface>> for NestedSurface {
    type Error = String;

    fn try_from(surface: Box<TextSurface>) -> Result<Self, Self::Error> {
        Self::try_new(*surface)
    }
}

impl Serialize for NestedSurface {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        self.surface.serialize(serializer)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct SurfaceParameterAffine {
    pub(crate) u_scale: f64,
    pub(crate) u_offset: f64,
    pub(crate) v_scale: f64,
    pub(crate) v_offset: f64,
}

pub(crate) fn surface_parameter_affine(surface: &TextSurface) -> SurfaceParameterAffine {
    let identity = SurfaceParameterAffine {
        u_scale: 1.0,
        u_offset: 0.0,
        v_scale: 1.0,
        v_offset: 0.0,
    };
    match surface {
        TextSurface::Plane {
            v_reversed: true, ..
        } => SurfaceParameterAffine {
            v_scale: -1.0,
            ..identity
        },
        TextSurface::Cylinder {
            u_reversed: true, ..
        }
        | TextSurface::Sphere {
            u_reversed: true, ..
        }
        | TextSurface::Torus {
            u_reversed: true, ..
        } => SurfaceParameterAffine {
            u_scale: -1.0,
            ..identity
        },
        TextSurface::Cone {
            half_angle,
            u_reversed,
            ..
        } => SurfaceParameterAffine {
            u_scale: if *u_reversed { -1.0 } else { 1.0 },
            v_scale: half_angle.get().cos(),
            ..identity
        },
        TextSurface::Trimmed {
            parameter_ranges,
            basis,
        } => {
            let basis = surface_parameter_affine(basis.surface());
            let u_scale = basis.u_scale.abs();
            let v_scale = basis.v_scale.abs();
            SurfaceParameterAffine {
                u_scale,
                u_offset: -parameter_ranges[0][0].get() * u_scale,
                v_scale,
                v_offset: -parameter_ranges[1][0].get() * v_scale,
            }
        }
        TextSurface::Offset { basis, .. } => surface_parameter_affine(basis.surface()),
        _ => identity,
    }
}

/// Parse one stored shape without adding model geometry.
pub(crate) fn parse_shape_payload(name: &str, data: &[u8]) -> Result<ShapePayload, CodecError> {
    if data.is_empty() {
        Ok(ShapePayload::Empty)
    } else if name
        .rsplit_once('.')
        .is_some_and(|(_, extension)| extension.eq_ignore_ascii_case("bin"))
    {
        let (facts, version) = parse_binary_prefix(data)?;
        Ok(ShapePayload::Binary { facts, version })
    } else {
        let (facts, version) = parse_text(data)?;
        Ok(ShapePayload::Text { facts, version })
    }
}

#[cfg(test)]
pub(crate) fn parse_payloads(
    ctx: &DecodeContext<'_>,
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
) -> Result<Vec<ShapePayloadRecord>, CodecError> {
    let jobs = PayloadJobs::of(ctx, properties, entries, |_| true);
    let payloads = jobs
        .jobs
        .iter()
        .map(|job| Ok(job.record(job.parse()?)))
        .collect::<Result<Vec<_>, CodecError>>()?;
    let refused = jobs.refused.into_iter().next().map(|(_, error)| error);
    if let Some(error) = jobs.stop.or(refused) {
        return Err(error);
    }
    Ok(payloads)
}

pub(crate) mod pipeline;

/// The carrier census of every exact-shape payload, each payload parsed and
/// dropped on a fork of `ctx` ([`DecodeContext::map_ordered`]). An `Ok` holds
/// the census of the parsed payloads, an `Err` in it the refusal of the
/// census; the outer `Err` is a refusal while parsing a payload.
pub(crate) fn parsed_carrier_census(
    ctx: &DecodeContext<'_>,
    properties: &[PropertyRecord],
    entries: &[EntryRecord],
) -> Result<Result<Vec<CarrierCensusRecord>, CodecError>, CodecError> {
    let jobs = PayloadJobs::of(ctx, properties, entries, |_| true);
    let counted = ctx.map_ordered(&jobs.jobs, |ctx, job| {
        job.parse()
            .map(|payload| census_of(ctx, &job.record(payload)))
    });
    let mut census = Vec::with_capacity(counted.len());
    let mut refused = None;
    for counted in counted {
        match counted? {
            Ok(Some(record)) => census.push(record),
            Ok(None) => {}
            Err(error) => {
                refused.get_or_insert(error);
            }
        }
    }
    let unbound = jobs.refused.into_iter().next().map(|(_, error)| error);
    if let Some(error) = jobs.stop.or(unbound) {
        return Err(error);
    }
    if let Some(error) = refused {
        return Ok(Err(error));
    }
    census.sort_by(|left, right| left.id.cmp(&right.id));
    Ok(Ok(census))
}

/// One selected exact-shape property and the entry that holds its payload.
struct PayloadJob<'p, 'e> {
    property: &'p PropertyRecord,
    name: String,
    entry: &'e EntryRecord<'e>,
}

impl PayloadJob<'_, '_> {
    fn parse(&self) -> Result<ShapePayload, CodecError> {
        parse_shape_payload(&self.name, self.entry.data())
    }

    fn payload_id(&self) -> String {
        crate::native::native_child_id("shape-payload", &self.property.id, &self.name)
    }

    fn record(&self, payload: ShapePayload) -> ShapePayloadRecord {
        ShapePayloadRecord {
            id: self.payload_id(),
            property: self.property.id.clone(),
            entry: self.entry.id().to_owned(),
            payload,
        }
    }
}

/// The exact-shape properties in property order.
struct PayloadJobs<'p, 'e> {
    /// The selected properties with their entries.
    jobs: Vec<PayloadJob<'p, 'e>>,
    /// The properties with a side entry the selection passes over.
    passed: Vec<&'p PropertyRecord>,
    /// The properties whose carrier does not read, each with its refusal.
    refused: Vec<(&'p PropertyRecord, CodecError)>,
    /// The refusal that ends the decode while binding entries.
    stop: Option<CodecError>,
}

impl<'p, 'e> PayloadJobs<'p, 'e> {
    fn of(
        ctx: &DecodeContext<'_>,
        properties: &'p [PropertyRecord],
        entries: &'e [EntryRecord],
        parse: impl Fn(&PropertyRecord) -> bool,
    ) -> Self {
        let mut entries_by_name = BTreeMap::new();
        for entry in entries {
            entries_by_name.insert(entry.name(), entry);
        }
        let mut jobs = Self {
            jobs: Vec::new(),
            passed: Vec::new(),
            refused: Vec::new(),
            stop: None,
        };
        for property in properties
            .iter()
            .filter(|property| property.type_name == "Part::PropertyPartShape")
        {
            let name = match direct_shape_entry(ctx, property) {
                Ok(Some(name)) => name,
                Ok(None) => continue,
                Err(error) if pipeline::costs_one_shape(&error) => {
                    jobs.refused.push((property, error));
                    continue;
                }
                Err(error) => {
                    jobs.stop = Some(error);
                    break;
                }
            };
            let Some(&entry) = entries_by_name.get(name.as_str()) else {
                continue;
            };
            if parse(property) {
                jobs.jobs.push(PayloadJob {
                    property,
                    name,
                    entry,
                });
            } else {
                jobs.passed.push(property);
            }
        }
        jobs
    }
}

/// The payload of shape property `property`, and `None` where it names no
/// stored entry.
fn stored_payload(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
    entries: &[EntryRecord],
) -> Result<Option<ShapePayload>, CodecError> {
    let jobs = PayloadJobs::of(ctx, std::slice::from_ref(property), entries, |_| true);
    if let Some(error) = jobs
        .stop
        .or_else(|| jobs.refused.into_iter().next().map(|(_, error)| error))
    {
        return Err(error);
    }
    jobs.jobs.first().map(PayloadJob::parse).transpose()
}

pub(crate) fn direct_shape_entry(
    ctx: &DecodeContext<'_>,
    property: &PropertyRecord,
) -> Result<Option<String>, CodecError> {
    let document = ctx
        .parse_xml(property.xml.text(), "FreeCAD XML tree")
        .map_err(|error| {
            let CodecError::Malformed(error) = error else {
                return error;
            };
            CodecError::malformed(format_args!(
                "invalid exact-shape property XML {}: {error}",
                property.id
            ))
        })?;
    let root = document.root_element();
    if !matches!(root.tag_name().name(), "Property" | "_Property") {
        return Err(CodecError::malformed(format_args!(
            "exact-shape property {} has no property record root",
            property.id
        )));
    }
    let mut parts = root.children().filter(|node| node.has_tag_name("Part"));
    let Some(part) = parts.next() else {
        return Ok(None);
    };
    if parts.next().is_some() {
        return Err(CodecError::malformed(format_args!(
            "exact-shape property {} has multiple direct Part carriers",
            property.id
        )));
    }
    Ok(part
        .attribute("file")
        .filter(|file| !file.is_empty())
        .map(str::to_owned))
}

/// Carrier grammar counted by a census record. Empty payloads have no census.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum CarrierCensusForm {
    /// Compact text shape-set grammar.
    Text,
    /// Binary shape-set grammar.
    Binary,
}

/// Machine-derived carrier and topology-family census for one exact shape payload.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub(crate) struct CarrierCensusRecord {
    /// Stable census identity derived from the shape payload.
    pub(crate) id: String,
    /// Shape payload being counted.
    pub(crate) payload: String,
    /// `text` or `binary` carrier grammar.
    pub(crate) form: CarrierCensusForm,
    /// Grammar version declared by the shape-set header.
    pub(crate) topology_version: u8,
    /// Recursive 2D-curve family counts.
    pub(crate) curves_2d: BTreeMap<String, u64>,
    /// Recursive 3D-curve family counts.
    pub(crate) curves_3d: BTreeMap<String, u64>,
    /// Recursive surface-family counts.
    pub(crate) surfaces: BTreeMap<String, u64>,
    /// Topological shape-family counts.
    pub(crate) topology: BTreeMap<String, u64>,
    /// Standalone polygon carrier count.
    pub(crate) polygons_3d: u64,
    /// Polygon-on-triangulation carrier count.
    pub(crate) polygons_on_triangulations: u64,
    /// Triangulation carrier count.
    pub(crate) triangulations: u64,
}

/// The family census of one parsed exact-shape payload; an empty payload has
/// none.
fn census_of(
    ctx: &DecodeContext<'_>,
    payload: &ShapePayloadRecord,
) -> Result<Option<CarrierCensusRecord>, CodecError> {
    let Some(facts) = payload.payload.shape_set() else {
        return Ok(None);
    };
    let Some(version) = payload.payload.topology_version() else {
        return Ok(None);
    };
    let curve2ds = &facts.curve2ds;
    let curves = &facts.curves;
    let surfaces = &facts.surfaces;
    let polygons3d = facts.polygons3d.len();
    let indexed = facts.polygons_on_triangulations.len();
    let triangulations = facts.triangulations.len();
    let tshapes = &facts.tshapes;
    let mut record = CarrierCensusRecord {
        id: crate::native::native_child_id("carrier-census", &payload.id, "families"),
        payload: payload.id.clone(),
        form: match payload.payload.form() {
            ShapePayloadForm::Text => CarrierCensusForm::Text,
            ShapePayloadForm::Binary => CarrierCensusForm::Binary,
            ShapePayloadForm::Empty => return Ok(None),
        },
        topology_version: version,
        curves_2d: BTreeMap::new(),
        curves_3d: BTreeMap::new(),
        surfaces: BTreeMap::new(),
        topology: BTreeMap::new(),
        polygons_3d: cadmpeg_core::decode::u64_from_index(polygons3d),
        polygons_on_triangulations: cadmpeg_core::decode::u64_from_index(indexed),
        triangulations: cadmpeg_core::decode::u64_from_index(triangulations),
    };
    for curve in curve2ds {
        census_curve(CensusCurve::Parameter(curve), &mut record.curves_2d)?;
    }
    for curve in curves {
        census_curve(CensusCurve::Model(curve), &mut record.curves_3d)?;
    }
    for surface in surfaces {
        census_surface(ctx, surface, &mut record.surfaces, &mut record.curves_3d)?;
    }
    for shape in tshapes.iter() {
        increment(
            &mut record.topology,
            match shape.kind() {
                TextShapeKind::Vertex => "vertex",
                TextShapeKind::Edge => "edge",
                TextShapeKind::Wire => "wire",
                TextShapeKind::Face => "face",
                TextShapeKind::Shell => "shell",
                TextShapeKind::Solid => "solid",
                TextShapeKind::CompSolid => "compsolid",
                TextShapeKind::Compound => "compound",
            },
        );
    }
    Ok(Some(record))
}

fn increment(counts: &mut BTreeMap<String, u64>, family: &str) {
    if let Some(count) = counts.get_mut(family) {
        *count += 1;
    } else {
        counts.insert(family.to_owned(), 1);
    }
}

enum CensusCurve<'a> {
    Model(&'a TextCurve),
    Parameter(&'a TextCurve2d),
}

fn census_curve(
    mut curve: CensusCurve<'_>,
    counts: &mut BTreeMap<String, u64>,
) -> Result<(), CodecError> {
    use CensusCurve::{Model, Parameter};
    loop {
        let (family, basis) = match curve {
            Model(TextCurve::Line { .. }) | Parameter(TextCurve2d::Line { .. }) => ("line", None),
            Model(TextCurve::Circle { .. }) | Parameter(TextCurve2d::Circle { .. }) => {
                ("circle", None)
            }
            Model(TextCurve::Ellipse { .. }) | Parameter(TextCurve2d::Ellipse { .. }) => {
                ("ellipse", None)
            }
            Model(TextCurve::Parabola { .. }) | Parameter(TextCurve2d::Parabola { .. }) => {
                ("parabola", None)
            }
            Model(TextCurve::Hyperbola { .. }) | Parameter(TextCurve2d::Hyperbola { .. }) => {
                ("hyperbola", None)
            }
            Model(TextCurve::Nurbs(_)) | Parameter(TextCurve2d::Nurbs(_)) => ("nurbs", None),
            Model(TextCurve::Trimmed { basis, .. }) => ("trimmed", Some(Model(basis.curve()))),
            Parameter(TextCurve2d::Trimmed { basis, .. }) => {
                ("trimmed", Some(Parameter(basis.curve())))
            }
            Model(TextCurve::Offset { basis, .. }) => ("offset", Some(Model(basis.curve()))),
            Parameter(TextCurve2d::Offset { basis, .. }) => {
                ("offset", Some(Parameter(basis.curve())))
            }
        };
        increment(counts, family);
        let Some(basis) = basis else { return Ok(()) };
        curve = basis;
    }
}

fn census_surface(
    ctx: &DecodeContext<'_>,
    surface: &TextSurface,
    counts: &mut BTreeMap<String, u64>,
    curves: &mut BTreeMap<String, u64>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested("FreeCAD carrier surface census")?;
    let family = match surface {
        TextSurface::Plane { .. } => "plane",
        TextSurface::Cylinder { .. } => "cylinder",
        TextSurface::Cone { .. } => "cone",
        TextSurface::Sphere { .. } => "sphere",
        TextSurface::Torus { .. } => "torus",
        TextSurface::Nurbs(_) => "nurbs",
        TextSurface::Extrusion { directrix, .. } => {
            increment(counts, "extrusion");
            census_curve(CensusCurve::Model(directrix.curve()), curves)?;
            return Ok(());
        }
        TextSurface::Revolution { directrix, .. } => {
            increment(counts, "revolution");
            census_curve(CensusCurve::Model(directrix.curve()), curves)?;
            return Ok(());
        }
        TextSurface::Trimmed { basis, .. } => {
            increment(counts, "trimmed");
            return census_surface(ctx, basis.surface(), counts, curves);
        }
        TextSurface::Offset { basis, .. } => {
            increment(counts, "offset");
            return census_surface(ctx, basis.surface(), counts, curves);
        }
    };
    increment(counts, family);
    Ok(())
}

fn parse_text(bytes: &[u8]) -> Result<(ShapeSet, TextTopologyVersion), CodecError> {
    let text = std::str::from_utf8(bytes)
        .map_err(|_| CodecError::Malformed("text B-rep is not UTF-8".into()))?;
    let mut cursor = TextLexer::new(text);
    let version = TextTopologyVersion::try_from(cursor.header()?).map_err(CodecError::Malformed)?;
    let layout = RecordLayout::from(version);
    let mut rows = TableRows {
        locations: cursor.section("Locations")?,
        ..TableRows::default()
    };
    let locations = read_locations(&mut cursor, rows.locations)?;
    rows.curve2ds = cursor.section("Curve2ds")?;
    let curve2ds = read_table(&mut cursor, rows.curve2ds, read_curve2d)?;
    rows.curves = cursor.section("Curves")?;
    let curves = read_table(&mut cursor, rows.curves, read_curve)?;
    rows.polygons3d = cursor.section("Polygon3D")?;
    let polygons3d = read_polygons3d(&mut cursor, rows.polygons3d)?;
    rows.polygons_on_triangulations = cursor.section("PolygonOnTriangulations")?;
    let polygons_on_triangulations =
        read_polygons_on_triangulations(&mut cursor, rows.polygons_on_triangulations)?;
    rows.surfaces = cursor.section("Surfaces")?;
    let surfaces = read_table(&mut cursor, rows.surfaces, read_surface)?;
    rows.triangulations = cursor.section("Triangulations")?;
    let triangulations = read_triangulations(&mut cursor, rows.triangulations, layout)?;
    rows.tshapes = cursor.section("TShapes")?;
    let tshapes = read_tshapes(&mut cursor, &rows, layout)?;
    let mut roots = Vec::new();
    while !cursor.is_empty() {
        let Some(root) = read_shape_use(&mut cursor, &rows)? else {
            break;
        };
        roots.push(root);
    }
    if !cursor.is_empty() {
        return Err(CodecError::Malformed(
            "text B-rep contains tokens after root shape terminator".into(),
        ));
    }
    let facts = ShapeSet {
        locations,
        curve2ds,
        curves,
        polygons3d,
        polygons_on_triangulations,
        surfaces,
        triangulations,
        tshapes: tshapes.into(),
        roots,
    };
    facts
        .validate_indexed_polygons()
        .map_err(CodecError::Malformed)?;
    Ok((facts, version))
}

fn parse_binary_prefix(bytes: &[u8]) -> Result<(ShapeSet, BinaryTopologyVersion), CodecError> {
    let mut cursor = BinaryCursor::new(bytes);
    let version = loop {
        let line = cursor.line("binary B-rep version")?;
        let line = line.trim();
        if line.is_empty() {
            continue;
        }
        let version = line
            .strip_prefix("Open CASCADE Topology V")
            .and_then(|tail| tail.as_bytes().first())
            .and_then(|byte| byte.checked_sub(b'0'))
            .filter(|version| (1..=4).contains(version))
            .ok_or_else(|| CodecError::Malformed("unsupported binary B-rep header".into()))?;
        break version;
    };
    let version = BinaryTopologyVersion::try_from(version).map_err(CodecError::Malformed)?;
    let layout = RecordLayout::from(version);
    let mut rows = TableRows {
        locations: cursor.section_count("Locations")?,
        ..TableRows::default()
    };
    let locations = read_locations(&mut cursor, rows.locations)?;
    rows.curve2ds = cursor.section_count("Curve2ds")?;
    let curve2ds = read_table(&mut cursor, rows.curve2ds, read_curve2d)?;
    rows.curves = cursor.section_count("Curves")?;
    let curves = read_table(&mut cursor, rows.curves, read_curve)?;
    rows.polygons3d = cursor.section_count("Polygon3D")?;
    let polygons3d = read_polygons3d(&mut cursor, rows.polygons3d)?;
    rows.polygons_on_triangulations = cursor.section_count("PolygonOnTriangulations")?;
    let polygons_on_triangulations =
        read_polygons_on_triangulations(&mut cursor, rows.polygons_on_triangulations)?;
    rows.surfaces = cursor.section_count("Surfaces")?;
    let surfaces = read_table(&mut cursor, rows.surfaces, read_surface)?;
    rows.triangulations = cursor.section_count("Triangulations")?;
    let triangulations = read_triangulations(&mut cursor, rows.triangulations, layout)?;
    rows.tshapes = cursor.section_count("TShapes")?;
    let tshapes = read_tshapes(&mut cursor, &rows, layout)?;
    let roots = binary_root(&mut cursor, &rows)?.into_iter().collect();
    let facts = ShapeSet {
        locations,
        curve2ds,
        curves,
        polygons3d,
        polygons_on_triangulations,
        surfaces,
        triangulations,
        tshapes: tshapes.into(),
        roots,
    };
    facts
        .validate_indexed_polygons()
        .map_err(CodecError::Malformed)?;
    Ok((facts, version))
}

/// The one root that a binary shape set stores after its records. Its index is
/// not counted from the last shape, and its orientation comes last.
fn binary_root(
    cursor: &mut BinaryCursor<'_>,
    rows: &TableRows,
) -> Result<Option<TextShapeUse>, CodecError> {
    match cursor.remaining() {
        0 => return Ok(None),
        12 => {}
        _ => {
            return Err(CodecError::Malformed(
                "binary B-rep root record has invalid length".into(),
            ));
        }
    }
    if cursor.view.unread().iter().all(|byte| *byte == 0xff) {
        return Ok(None);
    }
    Ok(Some(TextShapeUse {
        shape: cursor.index("root shape", rows.tshapes)?,
        location: binary_index(cursor, "binary root location", rows.locations)?.into(),
        orientation: binary_orientation(cursor.i32("binary root orientation")?)?,
    }))
}

fn transform_power(transform: Transform, power: i64) -> Result<Transform, CodecError> {
    let mut base = if power < 0 {
        invert_affine(transform)?
    } else {
        transform
    };
    let mut exponent = power.unsigned_abs();
    let mut result = Transform::identity();
    while exponent > 0 {
        if exponent & 1 == 1 {
            result = result.compose(base).map_err(location_transform_error)?;
        }
        exponent >>= 1;
        if exponent > 0 {
            base = base.compose(base).map_err(location_transform_error)?;
        }
    }
    Ok(result)
}

/// Converts location arithmetic failure to the shape decoder error.
pub(crate) fn location_transform_error(error: cadmpeg_ir::transform::TransformError) -> CodecError {
    CodecError::malformed(format_args!("invalid location transform: {error}"))
}

fn invert_affine(transform: Transform) -> Result<Transform, CodecError> {
    transform
        .try_inverse_affine()
        .map_err(location_transform_error)
}

pub(super) fn periodic_knot_padding(
    knots: &[FiniteReal],
    degree: u32,
) -> Result<usize, CodecError> {
    let degree = usize::try_from(degree)
        .map_err(|_| CodecError::Malformed("periodic B-spline degree exceeds usize".into()))?;
    let Some(&first) = knots.first() else {
        return Err(CodecError::Malformed(
            "periodic B-spline has no knots".into(),
        ));
    };
    let Some(&last) = knots.last() else {
        return Err(CodecError::Malformed(
            "periodic B-spline has no knots".into(),
        ));
    };
    let first_multiplicity = knots.iter().take_while(|knot| **knot == first).count();
    let last_multiplicity = knots.iter().rev().take_while(|knot| **knot == last).count();
    if first_multiplicity == 0
        || first_multiplicity > degree
        || last_multiplicity != first_multiplicity
        || first >= last
    {
        return Err(CodecError::Malformed(
            "periodic B-spline endpoint knots are invalid".into(),
        ));
    }
    Ok(degree + 1 - first_multiplicity)
}

pub(super) fn extend_periodic_knots(
    knots: &[FiniteReal],
    padding: usize,
) -> Option<Vec<FiniteReal>> {
    let first = *knots.first()?;
    let last = *knots.last()?;
    let multiplicity = knots.iter().take_while(|knot| **knot == first).count();
    let before_last = knots.len().checked_sub(multiplicity)?;
    let before = knots.get(before_last.checked_sub(padding)?..before_last)?;
    let after = knots.get(multiplicity..multiplicity.checked_add(padding)?)?;
    knots.len().checked_add(padding.checked_mul(2)?)?;
    let mut normalized = Vec::new();
    for knot in before {
        normalized.push(FiniteReal::new(first.get() - (last.get() - knot.get()))?);
    }
    normalized.extend_from_slice(knots);
    for knot in after {
        normalized.push(FiniteReal::new(last.get() + (knot.get() - first.get()))?);
    }
    Some(normalized)
}

#[derive(Default)]
pub(crate) struct CurveTransfer {
    pub(crate) curves: Vec<Curve>,
    pub(crate) procedural: Vec<(CurveId, ProceduralCurve)>,
}

fn model_identity<I>(kind: &str, parent: &str, child: &str) -> Result<I, CodecError>
where
    I: TryFrom<String>,
    I::Error: std::fmt::Display,
{
    I::try_from(native::model_id(kind, parent, child)).map_err(CodecError::malformed)
}

fn source_association(object_id: &str) -> Result<SourceObjectAssociation, CodecError> {
    Ok(SourceObjectAssociation {
        geometry_role: None,
        format: cadmpeg_ir::codec_id!("fcstd"),
        object_id: cadmpeg_core::text::NonBlankString::new(object_id.to_owned())
            .ok_or_else(|| CodecError::malformed("source object_id must not be empty"))?,
        instance_path: Vec::new(),
    })
}

fn transfer_text_curves(
    ctx: &DecodeContext<'_>,
    payload: &ShapePayloadRecord,
    object_id: &str,
) -> Result<CurveTransfer, CodecError> {
    let mut transfer = CurveTransfer::default();
    let Some(curves) = payload.payload.shape_set().map(|set| &set.curves) else {
        return Ok(transfer);
    };
    let association = source_association(object_id)?;
    for (index, curve) in curves.iter().enumerate() {
        let id: CurveId = model_identity("curve", &payload.id, &(index + 1).to_string())?;
        append_text_curve(ctx, curve, id, &association, &mut transfer)?;
    }
    Ok(transfer)
}

fn append_text_curve(
    ctx: &DecodeContext<'_>,
    curve: &TextCurve,
    id: CurveId,
    association: &SourceObjectAssociation,
    transfer: &mut CurveTransfer,
) -> Result<usize, CodecError> {
    let _depth = ctx.enter_nested("FreeCAD curve transfer nesting")?;
    let geometry = match curve {
        TextCurve::Line { origin, direction } => {
            let direction = UnitVector3::new(direction.get()).ok_or_else(|| {
                CodecError::malformed("LineCurve.direction must have unit length")
            })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::new(*origin, direction),
            ))
        }
        TextCurve::Circle {
            center,
            axis: _,
            ref_direction: _,
            radius,
        } if radius.get() == 0.0 => CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
            cadmpeg_ir::geometry::analytic::DegenerateCurve::new(*center),
        )),
        TextCurve::Circle {
            center,
            axis,
            ref_direction,
            radius,
        } => {
            let frame =
                OrthonormalFrame3::new(axis.get(), ref_direction.get()).ok_or_else(|| {
                    CodecError::malformed(
                        "CircleCurve.axis/ref_direction must form an orthonormal frame",
                    )
                })?;
            let radius = PositiveLength::from_assigned_real(*radius).ok_or_else(|| {
                CodecError::malformed("CircleCurve.radius must be positive and finite")
            })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Circle(
                cadmpeg_ir::geometry::analytic::CircleCurve::new(*center, frame, radius),
            ))
        }
        TextCurve::Ellipse {
            center,
            axis,
            major_direction,
            major_radius,
            minor_radius,
        } => {
            let frame =
                OrthonormalFrame3::new(axis.get(), major_direction.get()).ok_or_else(|| {
                    CodecError::malformed(
                        "EllipseCurve.axis/major_direction must form an orthonormal frame",
                    )
                })?;
            let major_radius =
                PositiveLength::from_assigned_real(*major_radius).ok_or_else(|| {
                    CodecError::malformed("EllipseCurve.major_radius must be positive and finite")
                })?;
            let minor_radius =
                PositiveLength::from_assigned_real(*minor_radius).ok_or_else(|| {
                    CodecError::malformed("EllipseCurve.minor_radius must be positive and finite")
                })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Ellipse(
                cadmpeg_ir::geometry::analytic::EllipseCurve::try_from_parts(
                    *center,
                    frame,
                    major_radius,
                    minor_radius,
                )
                .map_err(CodecError::malformed)?,
            ))
        }
        TextCurve::Parabola {
            vertex,
            axis,
            major_direction,
            focal_distance,
        } => {
            let frame =
                OrthonormalFrame3::new(axis.get(), major_direction.get()).ok_or_else(|| {
                    CodecError::malformed(
                        "ParabolaCurve.axis/major_direction must form an orthonormal frame",
                    )
                })?;
            let focal_distance =
                PositiveLength::from_assigned_real(*focal_distance).ok_or_else(|| {
                    CodecError::malformed(
                        "ParabolaCurve.focal_distance must be positive and finite",
                    )
                })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Parabola(
                cadmpeg_ir::geometry::analytic::ParabolaCurve::new(*vertex, frame, focal_distance),
            ))
        }
        TextCurve::Hyperbola {
            center,
            axis,
            major_direction,
            major_radius,
            minor_radius,
        } => {
            let frame =
                OrthonormalFrame3::new(axis.get(), major_direction.get()).ok_or_else(|| {
                    CodecError::malformed(
                        "HyperbolaCurve.axis/major_direction must form an orthonormal frame",
                    )
                })?;
            let major_radius =
                PositiveLength::from_assigned_real(*major_radius).ok_or_else(|| {
                    CodecError::malformed("HyperbolaCurve.major_radius must be positive and finite")
                })?;
            let minor_radius =
                PositiveLength::from_assigned_real(*minor_radius).ok_or_else(|| {
                    CodecError::malformed("HyperbolaCurve.minor_radius must be positive and finite")
                })?;
            CurveGeometry::Solved(SolvedCurveGeometry::Hyperbola(
                cadmpeg_ir::geometry::analytic::HyperbolaCurve::new(
                    *center,
                    frame,
                    major_radius,
                    minor_radius,
                ),
            ))
        }
        TextCurve::Nurbs(nurbs) => CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(nurbs.clone())),
        TextCurve::Trimmed {
            parameter_range,
            basis,
        } => {
            let basis_id: CurveId = model_identity("curve", id.as_str(), "basis")?;
            // A trimmed curve keeps its basis's parameter, so a trim of a trim is a trim of
            // the curve under both.
            let mut basis = basis.curve();
            while let TextCurve::Trimmed { basis: inner, .. } = basis {
                basis = inner.curve();
            }
            let basis_index =
                append_text_curve(ctx, basis, basis_id.clone(), association, transfer)?;
            let parameter_range = transfer.curves[basis_index]
                .geometry
                .solved()
                .and_then(|basis| {
                    crate::topology_transfer::normalize_occt_curve_range(
                        basis,
                        Some(*parameter_range),
                    )
                })
                .unwrap_or(*parameter_range);
            let procedural_id: CurveId = id.clone();
            let admitted_payload =
                cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction::from_finite_parts(
                    basis_id,
                    parameter_range,
                    true,
                    None,
                )
                .map_err(cadmpeg_core::CodecError::malformed)?;
            let construction_id: ProceduralCurveId =
                model_identity("curve", id.as_str(), "construction")?;
            let local_cache = transfer.curves[basis_index]
                .geometry
                .solved()
                .and_then(|basis| admitted_payload.local_cache(basis));
            let geometry = match local_cache {
                Some(cache) => CurveGeometry::Solved(cache),
                None => CurveGeometry::Procedural {
                    construction: construction_id.clone(),
                    cache: None,
                },
            };
            transfer.procedural.push((
                procedural_id,
                ProceduralCurve::new(
                    construction_id,
                    ProceduralCurveDefinition::Subset(admitted_payload),
                ),
            ));
            geometry
        }
        TextCurve::Offset {
            distance,
            direction,
            basis,
        } => {
            let basis_id: CurveId = model_identity("curve", id.as_str(), "basis")?;
            append_text_curve(ctx, basis.curve(), basis_id.clone(), association, transfer)?;
            let procedural_id: CurveId = id.clone();
            let admitted_payload = cadmpeg_ir::geometry::curve_payloads::OffsetCurveConstruction::from_admitted_direction(
                basis_id, *distance, *direction,
            ).map_err(cadmpeg_core::CodecError::malformed)?;
            let construction_id: ProceduralCurveId =
                model_identity("curve", id.as_str(), "construction")?;
            transfer.procedural.push((
                procedural_id,
                ProceduralCurve::new(
                    construction_id,
                    ProceduralCurveDefinition::Offset(admitted_payload),
                ),
            ));
            CurveGeometry::Solved(SolvedCurveGeometry::Unknown { record: None })
        }
    };
    let index = transfer.curves.len();
    transfer.curves.push(Curve {
        parameter_range: None,
        id,
        geometry,
        source_object: Some((association).clone()),
    });
    Ok(index)
}

#[derive(Default)]
pub(crate) struct SurfaceTransfer {
    pub(crate) surfaces: Vec<Surface>,
    pub(crate) procedural: Vec<(SurfaceId, ProceduralSurface)>,
}

fn transfer_text_surfaces(
    ctx: &DecodeContext<'_>,
    payload: &ShapePayloadRecord,
    object_id: &str,
    curve_transfer: &mut CurveTransfer,
) -> Result<SurfaceTransfer, CodecError> {
    let mut transfer = SurfaceTransfer::default();
    let Some(surfaces) = payload.payload.shape_set().map(|set| &set.surfaces) else {
        return Ok(transfer);
    };
    let association = source_association(object_id)?;
    for (index, surface) in surfaces.iter().enumerate() {
        let id: SurfaceId = model_identity("surface", &payload.id, &(index + 1).to_string())?;
        append_text_surface(
            ctx,
            surface,
            id,
            &association,
            curve_transfer,
            &mut transfer,
        )?;
    }
    Ok(transfer)
}

fn append_text_surface(
    ctx: &DecodeContext<'_>,
    surface: &TextSurface,
    id: SurfaceId,
    association: &SourceObjectAssociation,
    curve_transfer: &mut CurveTransfer,
    transfer: &mut SurfaceTransfer,
) -> Result<usize, CodecError> {
    let _depth = ctx.enter_nested("FreeCAD surface transfer nesting")?;
    let geometry = match surface {
        TextSurface::Plane {
            origin,
            axis,
            u_axis,
            ..
        } => {
            let frame = OrthonormalFrame3::new(axis.get(), u_axis.get()).ok_or_else(|| {
                CodecError::malformed("PlaneSurface.normal/u_axis must form an orthonormal frame")
            })?;
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(
                cadmpeg_ir::geometry::analytic::PlaneSurface::new(*origin, frame),
            ))
        }
        TextSurface::Cylinder {
            origin,
            axis,
            ref_direction,
            radius,
            ..
        } => {
            let frame =
                OrthonormalFrame3::new(axis.get(), ref_direction.get()).ok_or_else(|| {
                    CodecError::malformed(
                        "CylinderSurface.axis/ref_direction must form an orthonormal frame",
                    )
                })?;
            let radius = PositiveLength::from_assigned_real(*radius).ok_or_else(|| {
                CodecError::malformed("CylinderSurface.radius must be positive and finite")
            })?;
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(
                cadmpeg_ir::geometry::analytic::CylinderSurface::new(*origin, frame, radius),
            ))
        }
        // The persisted b-rep cone holds a signed half angle in
        // `0 < |half_angle| < pi/2`, and the sign selects the direction the
        // cross-section grows along the frame axis. The reader keeps it: the
        // slant-to-axial conversion `surface_parameter_affine` applies to the
        // cone's pcurves is `cos(half_angle)`, which is even, so a negative
        // angle converts as consistently as a positive one. Both decode goldens
        // that hold cones hold negative half angles, so a positive interval here
        // would fail those decodes. Each arm of this match refuses what its IR
        // carrier refuses and nothing more.
        TextSurface::Cone {
            origin,
            axis,
            ref_direction,
            radius,
            half_angle,
            ..
        } => {
            let frame =
                OrthonormalFrame3::new(axis.get(), ref_direction.get()).ok_or_else(|| {
                    CodecError::malformed(
                        "ConeSurface.axis/ref_direction must form an orthonormal frame",
                    )
                })?;
            let radius =
                NonNegativeLength::from_finite_assigned_real(*radius).ok_or_else(|| {
                    CodecError::malformed("ConeSurface.radius must be nonnegative and finite")
                })?;
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(
                cadmpeg_ir::geometry::analytic::ConeSurface::new(
                    *origin,
                    frame,
                    radius,
                    PositiveReal::ONE,
                    Angle::from_assigned_real(*half_angle),
                ),
            ))
        }
        TextSurface::Sphere {
            center,
            axis,
            ref_direction,
            radius,
            ..
        } => {
            let frame =
                OrthonormalFrame3::new(axis.get(), ref_direction.get()).ok_or_else(|| {
                    CodecError::malformed(
                        "SphereSurface.axis/ref_direction must form an orthonormal frame",
                    )
                })?;
            let radius = NonZeroLength::from_assigned_real(*radius).ok_or_else(|| {
                CodecError::malformed("SphereSurface.radius must be finite and nonzero")
            })?;
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(
                cadmpeg_ir::geometry::analytic::SphereSurface::new(*center, frame, radius),
            ))
        }
        TextSurface::Torus {
            center,
            axis,
            ref_direction,
            major_radius,
            minor_radius,
            ..
        } => {
            let frame =
                OrthonormalFrame3::new(axis.get(), ref_direction.get()).ok_or_else(|| {
                    CodecError::malformed(
                        "TorusSurface.axis/ref_direction must form an orthonormal frame",
                    )
                })?;
            let major_radius =
                PositiveLength::from_assigned_real(*major_radius).ok_or_else(|| {
                    CodecError::malformed("TorusSurface.major_radius must be positive and finite")
                })?;
            let minor_radius =
                NonZeroLength::from_assigned_real(*minor_radius).ok_or_else(|| {
                    CodecError::malformed("TorusSurface.minor_radius must be finite and nonzero")
                })?;
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(
                cadmpeg_ir::geometry::analytic::TorusSurface::new(
                    *center,
                    frame,
                    major_radius,
                    minor_radius,
                ),
            ))
        }
        TextSurface::Nurbs(nurbs) => {
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(nurbs.clone()))
        }
        TextSurface::Extrusion {
            direction,
            directrix,
        } => {
            let directrix_id: CurveId = model_identity("surface", id.as_str(), "directrix")?;
            append_text_curve(
                ctx,
                directrix.curve(),
                directrix_id.clone(),
                association,
                curve_transfer,
            )?;
            let admitted_payload =
                cadmpeg_ir::geometry::surface_payloads::ExtrusionSurfaceConstruction::legacy(
                    directrix_id,
                    None,
                    *direction,
                    None,
                    None,
                );
            let procedural_id: SurfaceId = id.clone();
            let construction_id: ProceduralSurfaceId =
                model_identity("surface", id.as_str(), "construction")?;
            transfer.procedural.push((
                procedural_id,
                ProceduralSurface::new(
                    construction_id,
                    ProceduralSurfaceDefinition::Extrusion(admitted_payload),
                    None,
                ),
            ));
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        }
        TextSurface::Revolution {
            axis_origin,
            axis_direction,
            directrix,
        } => {
            let directrix_id: CurveId = model_identity("surface", id.as_str(), "directrix")?;
            append_text_curve(
                ctx,
                directrix.curve(),
                directrix_id.clone(),
                association,
                curve_transfer,
            )?;
            let procedural_id: SurfaceId = id.clone();
            let admitted_payload =
                cadmpeg_ir::geometry::surface_payloads::admit_revolution_axis_from_parts(
                    *axis_origin,
                    *axis_direction,
                )
                .and_then(|axis| {
                    cadmpeg_ir::geometry::surface_payloads::RevolutionSurfaceConstruction::try_new(
                        directrix_id,
                        axis,
                        [0.0, std::f64::consts::TAU],
                        None,
                        None,
                        true,
                        None,
                    )
                })
                .map_err(cadmpeg_core::CodecError::malformed)?;
            let construction_id: ProceduralSurfaceId =
                model_identity("surface", id.as_str(), "construction")?;
            transfer.procedural.push((
                procedural_id,
                ProceduralSurface::new(
                    construction_id,
                    ProceduralSurfaceDefinition::Revolution(admitted_payload),
                    None,
                ),
            ));
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        }
        TextSurface::Trimmed {
            parameter_ranges,
            basis,
        } => {
            let basis_parameters = surface_parameter_affine(basis.surface());
            let parameter_ranges = [
                parameter_ranges[0].map(|value| {
                    value
                        .get()
                        .mul_add(basis_parameters.u_scale, basis_parameters.u_offset)
                }),
                parameter_ranges[1].map(|value| {
                    value
                        .get()
                        .mul_add(basis_parameters.v_scale, basis_parameters.v_offset)
                }),
            ];
            let basis_id: SurfaceId = model_identity("surface", id.as_str(), "basis")?;
            let basis_index = append_text_surface(
                ctx,
                basis.surface(),
                basis_id.clone(),
                association,
                curve_transfer,
                transfer,
            )?;
            let procedural_id: SurfaceId = id.clone();
            let admitted_payload =
                cadmpeg_ir::geometry::surface_payloads::SubsetSurfaceConstruction::try_new(
                    basis_id,
                    parameter_ranges,
                    None,
                    None,
                    None,
                )
                .map_err(cadmpeg_core::CodecError::malformed)?;
            let construction_id: ProceduralSurfaceId =
                model_identity("surface", id.as_str(), "construction")?;
            transfer.procedural.push((
                procedural_id,
                ProceduralSurface::new(
                    construction_id,
                    ProceduralSurfaceDefinition::Subset(admitted_payload),
                    None,
                ),
            ));
            transfer.surfaces[basis_index].geometry.clone()
        }
        TextSurface::Offset { distance, basis } => {
            let basis_id: SurfaceId = model_identity("surface", id.as_str(), "basis")?;
            append_text_surface(
                ctx,
                basis.surface(),
                basis_id.clone(),
                association,
                curve_transfer,
                transfer,
            )?;
            let admitted_payload =
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                    basis_id, *distance,
                );
            let procedural_id: SurfaceId = id.clone();
            let construction_id: ProceduralSurfaceId =
                model_identity("surface", id.as_str(), "construction")?;
            transfer.procedural.push((
                procedural_id,
                ProceduralSurface::new(
                    construction_id,
                    ProceduralSurfaceDefinition::Offset(admitted_payload),
                    None,
                ),
            ));
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Unknown { record: None })
        }
    };
    let index = transfer.surfaces.len();
    transfer.surfaces.push(Surface {
        id,
        geometry,
        source_object: Some((association).clone()),
    });
    Ok(index)
}

#[cfg(test)]
pub(crate) mod tests;
