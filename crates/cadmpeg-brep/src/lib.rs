// SPDX-License-Identifier: Apache-2.0
//! Shared Open CASCADE B-rep text and binary framing, table parsing, and CADIR transfer.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod geometry_records;
/// Canonical OCCT location-chain identity normalization and bounded composition.
pub mod location_identity;
mod record_source;
/// Restriction of a parsed shape to numbered subelements.
pub mod selection;
mod topology_records;
/// Occurrence-aware transfer of parsed OCCT B-rep topology into neutral CADIR.
pub mod topology_transfer;
/// Face triangulation carrier data parsed from OCCT B-rep streams.
pub mod triangulation;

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
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    Angle, FiniteReal, NonNegativeLength, NonNegativeReal, NonZeroLength, PositiveLength,
    PositiveReal,
};
use cadmpeg_ir::scalar::{
    FinitePoint2, FinitePoint3, FiniteVector3, OrthonormalFrame3, UnitVector3,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::SourceObjectAssociation;
use geometry_records::{read_curve, read_curve2d, read_surface};
use record_source::{binary_index, binary_orientation, BinaryCursor, RecordSource, TextLexer};
use topology_records::{
    read_locations, read_polygons3d, read_polygons_on_triangulations, read_shape_use,
    read_triangulations, read_tshapes, RecordLayout, TableRows,
};
use triangulation::TextTriangulation;

/// Carrier encoding form of an Open CASCADE B-rep stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum BrepForm {
    /// ASCII `CASCADE Topology V1..V3` stream.
    Text,
    /// Binary `Open CASCADE Topology V1..V4` stream.
    Binary,
}

/// Detected header facts for an Open CASCADE B-rep stream.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct BrepHeader {
    /// Text or binary encoding form.
    pub form: BrepForm,
    /// Declared topology version (`1..=3` for text, `1..=4` for binary).
    pub topology_version: u8,
}

/// Table row counts reported for a parsed B-rep shape set.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SectionCounts {
    /// Number of location entries.
    pub locations: usize,
    /// Number of 2D parameter-space curve entries.
    pub curve2ds: usize,
    /// Number of 3D curve entries.
    pub curves: usize,
    /// Number of standalone 3D polygon entries.
    pub polygons3d: usize,
    /// Number of polygon-on-triangulation entries.
    pub polygons_on_triangulations: usize,
    /// Number of surface entries.
    pub surfaces: usize,
    /// Number of triangulation entries.
    pub triangulations: usize,
    /// Number of `TShape` entries.
    pub tshapes: usize,
    /// Number of root shape uses.
    pub roots: usize,
}

/// Recursive family counts across one parsed B-rep shape set.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct FamilyCounts {
    /// Recursive 2D-curve family counts.
    pub curves_2d: BTreeMap<String, u64>,
    /// Recursive 3D-curve family counts.
    pub curves_3d: BTreeMap<String, u64>,
    /// Recursive surface family counts.
    pub surfaces: BTreeMap<String, u64>,
    /// Topological shape-family counts.
    pub topology: BTreeMap<String, u64>,
}

/// Reference to one parsed B-rep shape payload being transferred to CADIR.
#[derive(Clone, Copy)]
pub struct BrepPayloadRef<'a> {
    /// Stable payload identifier used to derive neutral entity IDs.
    pub id: &'a str,
    /// Optional owning property identifier (used for occurrence bindings).
    pub property: &'a str,
    /// Parsed B-rep payload.
    pub payload: &'a ShapePayload,
}

/// Codec-neutral loss events emitted during B-rep topology transfer.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum BrepLoss {
    /// Location identity expansion hit its local work bound.
    LocationIdentityBounded {
        /// Human-readable loss description.
        message: String,
    },
    /// A shape was listed more than once at the same location.
    RecordRepeated {
        /// Human-readable loss description.
        message: String,
    },
    /// A face had neither surface nor triangulation.
    FaceSurfaceUnstated {
        /// Human-readable loss description.
        message: String,
    },
    /// Non-boundary edge uses were retained natively on a wire.
    NonBoundaryIncidenceRetained {
        /// Human-readable loss description.
        message: String,
    },
    /// A face on a non-closed surface stated no boundary wire.
    FaceBoundaryUnstated {
        /// Human-readable loss description.
        message: String,
    },
    /// A face ran its boundary wire along one seam edge with zero `(u, v)` area.
    ZeroAreaSeamFace {
        /// Human-readable loss description.
        message: String,
    },
    /// Multiple equal-matrix pcurves existed without a matching native location chain.
    PcurveLocationAmbiguous {
        /// Human-readable loss description.
        message: String,
    },
    /// A 2D parameter-space curve could not enter neutral geometry.
    PcurveNotTransferred {
        /// Human-readable loss description.
        message: String,
    },
    /// A free vertex incidence duplicated an edge endpoint.
    FreeVertexIncidenceRetained {
        /// Human-readable loss description.
        message: String,
    },
    /// A wire edge already had boundary ownership or an earlier wire owner.
    WireOwnershipRetained {
        /// Human-readable loss description.
        message: String,
    },
}

/// Codec-supplied identity, association, and loss mapping hooks for transfer.
pub struct TransferProfile<'a> {
    /// Builds deterministic neutral entity IDs from `(kind, parent, child)`.
    pub model_id: fn(&str, &str, &str) -> String,
    /// Builds the `SourceObjectAssociation` attached to emitted records.
    pub association: fn(&str) -> Result<SourceObjectAssociation, CodecError>,
    /// Error text emitted when a shell states no faces and no wire edges.
    pub empty_shell_message: &'static str,
    /// Nesting context label for curve transfer.
    pub curve_nesting_label: &'static str,
    /// Nesting context label for surface transfer.
    pub surface_nesting_label: &'static str,
    /// Converts a codec-neutral transfer loss into the owning codec's `LossNote`.
    pub make_loss: &'a dyn Fn(BrepLoss) -> LossNote,
}

fn model_identity<I>(
    make_id: fn(&str, &str, &str) -> String,
    kind: &str,
    parent: &str,
    child: &str,
) -> Result<I, CodecError>
where
    I: TryFrom<String>,
    I::Error: std::fmt::Display,
{
    I::try_from(make_id(kind, parent, child)).map_err(CodecError::malformed)
}

/// Detects an Open CASCADE B-rep header in `prefix` without parsing table bodies.
///
/// Accepts binary headers (`Open CASCADE Topology V1..V4`) and text headers
/// (`CASCADE Topology V1..V3`, optionally preceded by `DBRep_DrawableShape`).
pub fn detect_header(prefix: &[u8]) -> Option<BrepHeader> {
    if let Some(version) = detect_binary_header(prefix) {
        return Some(BrepHeader {
            form: BrepForm::Binary,
            topology_version: version,
        });
    }
    detect_text_header(prefix).map(|version| BrepHeader {
        form: BrepForm::Text,
        topology_version: version,
    })
}

fn detect_binary_header(prefix: &[u8]) -> Option<u8> {
    let mut rest = prefix;
    loop {
        let (line, tail) = match rest.iter().position(|&byte| byte == b'\n') {
            Some(end) => {
                let (line, rest) = rest.split_at_checked(end)?;
                (line, rest.split_first().map(|(_, tail)| tail))
            }
            None => (rest, None),
        };
        let trimmed = line.trim_ascii();
        if !trimmed.is_empty() {
            let tail = trimmed.strip_prefix(b"Open CASCADE Topology V")?;
            let &digit = tail.first()?;
            let version = digit.checked_sub(b'0')?;
            if !(1..=4).contains(&version) {
                return None;
            }
            let valid_boundary = tail
                .get(1)
                .is_none_or(|&byte| byte == b' ' || byte == b'(' || byte == b'\r' || byte == b'\t');
            return valid_boundary.then_some(version);
        }
        rest = tail?;
    }
}

fn detect_text_header(prefix: &[u8]) -> Option<u8> {
    let mut rest = prefix.trim_ascii_start();
    if let Some(after_marker) = rest.strip_prefix(b"DBRep_DrawableShape") {
        let next = after_marker.first()?;
        if !next.is_ascii_whitespace() {
            return None;
        }
        rest = after_marker.trim_ascii_start();
    }
    for (header, version) in [
        (b"CASCADE Topology V1, (c) Matra-Datavision".as_slice(), 1),
        (b"CASCADE Topology V2, (c) Matra-Datavision".as_slice(), 2),
        (b"CASCADE Topology V3, (c) Open Cascade".as_slice(), 3),
    ] {
        if let Some(tail) = rest.strip_prefix(header) {
            if tail.is_empty() || tail[0].is_ascii_whitespace() {
                return Some(version);
            }
        }
    }
    None
}

/// Parses a standalone OCCT B-rep byte stream by inspecting its header.
pub fn parse_bytes(bytes: &[u8]) -> Result<ShapePayload, CodecError> {
    if bytes.is_empty() {
        return Ok(ShapePayload::Empty);
    }
    match detect_header(bytes) {
        Some(BrepHeader {
            form: BrepForm::Binary,
            ..
        }) => {
            let (facts, version) = parse_binary(bytes)?;
            Ok(ShapePayload::Binary { facts, version })
        }
        Some(BrepHeader {
            form: BrepForm::Text,
            ..
        }) => {
            let (facts, version) = parse_text(bytes)?;
            Ok(ShapePayload::Text { facts, version })
        }
        None => Err(CodecError::Malformed(
            "unsupported Open CASCADE B-rep header".into(),
        )),
    }
}

/// ASCII OCCT topology format version.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TextTopologyVersion {
    /// Text topology format V1 (`Matra-Datavision`).
    V1,
    /// Text topology format V2 (`Matra-Datavision`).
    V2,
    /// Text topology format V3 (`Open Cascade`).
    V3,
}

impl TextTopologyVersion {
    /// Numeric topology format version (`1..=3` for text, `1..=4` for binary).
    pub const fn number(self) -> u8 {
        match self {
            Self::V1 => 1,
            Self::V2 => 2,
            Self::V3 => 3,
        }
    }
}

fn parse_topology_version<T: Copy>(value: u8, versions: &[T], kind: &str) -> Result<T, String> {
    value
        .checked_sub(1)
        .and_then(|index| versions.get(usize::from(index)).copied())
        .ok_or_else(|| format!("{kind} topology_version must be in 1..={}", versions.len()))
}

impl TryFrom<u8> for TextTopologyVersion {
    type Error = String;
    fn try_from(value: u8) -> Result<Self, Self::Error> {
        parse_topology_version(value, &[Self::V1, Self::V2, Self::V3], "text")
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Binary OCCT topology format version (`1..=4`).
pub enum BinaryTopologyVersion {
    /// V1 variant.
    V1,
    /// V2 variant.
    V2,
    /// V3 variant.
    V3,
    /// V4 variant.
    V4,
}

impl BinaryTopologyVersion {
    /// Numeric topology format version (`1..=3` for text, `1..=4` for binary).
    pub const fn number(self) -> u8 {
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
        parse_topology_version(value, &[Self::V1, Self::V2, Self::V3, Self::V4], "binary")
    }
}

#[derive(Debug, Clone, PartialEq)]
/// Parsed OCCT B-rep shape payload.
pub enum ShapePayload {
    /// Empty variant.
    Empty,
    /// Text variant.
    Text {
        /// Version field value.
        version: TextTopologyVersion,
        /// Facts field value.
        facts: ShapeSet,
    },
    /// Binary variant.
    Binary {
        /// Version field value.
        version: BinaryTopologyVersion,
        /// Facts field value.
        facts: ShapeSet,
    },
}

impl ShapePayload {
    /// Returns the numeric topology version of this payload, if non-empty.
    pub const fn topology_version(&self) -> Option<u8> {
        match self {
            Self::Empty => None,
            Self::Text { version, .. } => Some(version.number()),
            Self::Binary { version, .. } => Some(version.number()),
        }
    }

    /// Returns whether this payload used text or binary framing, if non-empty.
    pub const fn form(&self) -> Option<BrepForm> {
        match self {
            Self::Empty => None,
            Self::Text { .. } => Some(BrepForm::Text),
            Self::Binary { .. } => Some(BrepForm::Binary),
        }
    }

    /// Returns the parsed section tables of this payload, if non-empty.
    pub const fn shape_set(&self) -> Option<&ShapeSet> {
        match self {
            Self::Empty => None,
            Self::Text { facts, .. } | Self::Binary { facts, .. } => Some(facts),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
/// Parsed section tables and root uses from one OCCT B-rep stream.
pub struct ShapeSet {
    /// Locations field value.
    pub locations: Vec<TextLocation>,
    /// Curve2ds field value.
    pub curve2ds: Vec<TextCurve2d>,
    /// Curves field value.
    pub curves: Vec<TextCurve>,
    /// Polygons3d field value.
    pub polygons3d: Vec<TextPolygon3d>,
    /// Polygons on triangulations field value.
    pub polygons_on_triangulations: Vec<TextPolygonOnTriangulation>,
    /// Surfaces field value.
    pub surfaces: Vec<TextSurface>,
    /// Triangulations field value.
    pub triangulations: Vec<TextTriangulation>,
    /// Tshapes field value.
    pub tshapes: TextTShapes,
    /// Roots field value.
    pub roots: Vec<TextShapeUse>,
}

#[derive(Clone, Copy)]
/// Borrowed slices over a parsed OCCT B-rep shape set.
pub struct Tables<'a> {
    /// Locations field value.
    pub locations: &'a [TextLocation],
    /// Curve2ds field value.
    pub curve2ds: &'a [TextCurve2d],
    /// Curves field value.
    pub curves: &'a [TextCurve],
    /// Surfaces field value.
    pub surfaces: &'a [TextSurface],
    /// Polygons3d field value.
    pub polygons3d: &'a [TextPolygon3d],
    /// Polygons on triangulations field value.
    pub polygons_on_triangulations: &'a [TextPolygonOnTriangulation],
    /// Tshapes field value.
    pub tshapes: &'a TextTShapes,
    /// Triangulations field value.
    pub triangulations: &'a [TextTriangulation],
    /// Roots field value.
    pub roots: &'a [TextShapeUse],
}

impl<'a> Tables<'a> {
    /// Builds borrowed table slices from a parsed shape payload.
    pub fn from_shape(payload: &'a ShapePayload) -> Option<Self> {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
/// Topological kind of an OCCT `TShape` record.
pub enum TextShapeKind {
    /// Vertex variant.
    Vertex,
    /// Edge variant.
    Edge,
    /// Wire variant.
    Wire,
    /// Face variant.
    Face,
    /// Shell variant.
    Shell,
    /// Solid variant.
    Solid,
    /// Comp solid variant.
    CompSolid,
    /// Compound variant.
    Compound,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Topological orientation of an OCCT shape use.
pub enum TextOrientation {
    /// Forward variant.
    Forward,
    /// Reversed variant.
    Reversed,
    /// Internal variant.
    Internal,
    /// External variant.
    External,
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// Oriented, located reference to a `TShape` row.
pub struct TextShapeUse {
    /// Shape field value.
    pub shape: usize,
    /// Orientation field value.
    pub orientation: TextOrientation,
    /// Location field value.
    pub location: LocationRef,
}

#[derive(Debug, Clone, PartialEq)]
/// Additional curve or surface location stored on a vertex.
pub enum TextPointRepresentation {
    /// Curve3d variant.
    Curve3d {
        /// Parameter field value.
        parameter: FiniteReal,
        /// Curve field value.
        curve: usize,
        /// Location field value.
        location: usize,
    },
    /// Kind 2: point on a parameter-space curve of a surface.
    Pcurve {
        /// Parameter field value.
        parameter: FiniteReal,
        /// Curve field value.
        curve: usize,
        /// Surface field value.
        surface: usize,
        /// Location field value.
        location: usize,
    },
    /// Surface variant.
    Surface {
        /// Parameter field value.
        parameter: FiniteReal,
        /// Second parameter field value.
        second_parameter: FiniteReal,
        /// Surface field value.
        surface: usize,
        /// Location field value.
        location: usize,
    },
}

#[derive(Debug, Clone, PartialEq)]
/// Curve, pcurve, regularity, or polygon representation stored on an edge.
pub enum TextEdgeRepresentation {
    /// Curve3d variant.
    Curve3d {
        /// Curve field value.
        curve: usize,
        /// Location field value.
        location: usize,
        /// Parameter range field value.
        parameter_range: [FiniteReal; 2],
    },
    /// Kind 2: one parameter-space curve on a surface.
    Pcurve {
        /// Curve field value.
        curve: usize,
        /// Surface field value.
        surface: usize,
        /// Location field value.
        location: usize,
        /// Parameter range field value.
        parameter_range: [FiniteReal; 2],
        /// Uv endpoints field value.
        uv_endpoints: Option<[FinitePoint2; 2]>,
    },
    /// Kind 3: a pair of parameter-space curves on one surface.
    PcurvePair {
        /// Curves field value.
        curves: [usize; 2],
        /// Continuity field value.
        continuity: String,
        /// Surface field value.
        surface: usize,
        /// Location field value.
        location: usize,
        /// Parameter range field value.
        parameter_range: [FiniteReal; 2],
        /// Uv endpoints field value.
        uv_endpoints: Option<[FinitePoint2; 2]>,
    },
    /// Kind 4: regularity between two surfaces.
    Regularity {
        /// Continuity field value.
        continuity: String,
        /// Surfaces field value.
        surfaces: [usize; 2],
        /// Locations field value.
        locations: [usize; 2],
    },
    /// Kind 5: standalone 3D polygon.
    Polygon3d {
        /// One-based `Polygon3D` table index.
        polygon: usize,
        /// Optional one-based `Locations` table index.
        location: usize,
    },
    /// Polygon on triangulation variant.
    PolygonOnTriangulation {
        /// Polygon field value.
        polygon: usize,
        /// Triangulation field value.
        triangulation: usize,
        /// Location field value.
        location: usize,
    },
    /// Kind 7: a pair of polygons on one triangulation.
    PolygonPair {
        /// Polygons field value.
        polygons: [usize; 2],
        /// Triangulation field value.
        triangulation: usize,
        /// Location field value.
        location: usize,
    },
}

impl TextEdgeRepresentation {
    /// Returns or computes `location`.
    pub const fn location(&self) -> usize {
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

    /// Returns or computes `parameter_range`.
    pub const fn parameter_range(&self) -> Option<[FiniteReal; 2]> {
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

#[derive(Debug, Clone, PartialEq)]
/// Kind-specific geometry and flags stored on a `TShape`.
pub enum TextTShapeGeometry {
    /// Vertex variant.
    Vertex {
        /// Tolerance field value.
        tolerance: FiniteReal,
        /// Point field value.
        point: FinitePoint3,
        /// Representations field value.
        representations: Vec<TextPointRepresentation>,
    },
    /// Edge variant.
    Edge {
        /// Tolerance field value.
        tolerance: FiniteReal,
        /// Same parameter field value.
        same_parameter: bool,
        /// Same range field value.
        same_range: bool,
        /// Degenerated field value.
        degenerated: bool,
        /// Representations field value.
        representations: Vec<TextEdgeRepresentation>,
    },
    /// Face variant.
    Face {
        /// Natural restriction field value.
        natural_restriction: bool,
        /// Tolerance field value.
        tolerance: FiniteReal,
        /// Surface field value.
        surface: Option<TableRef<TextSurface>>,
        /// Location field value.
        location: LocationRef,
        /// Triangulation field value.
        triangulation: Option<TableRef<TextTriangulation>>,
    },
    /// Wire variant.
    Wire,
    /// Shell variant.
    Shell,
    /// Solid variant.
    Solid,
    /// Comp solid variant.
    CompSolid,
    /// Compound variant.
    Compound,
}

impl TextTShapeGeometry {
    /// Topology kind of this shape geometry.
    pub const fn kind(&self) -> TextShapeKind {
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

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
/// Optional 1-based reference into the `Locations` table.
pub enum LocationRef {
    /// Identity variant.
    Identity,
    /// Table variant.
    Table(TableRef<TextLocation>),
}

impl From<usize> for LocationRef {
    fn from(index: usize) -> Self {
        TableRef::optional(index).map_or(Self::Identity, Self::Table)
    }
}

impl LocationRef {
    /// Returns or computes `index`.
    pub fn index(self) -> usize {
        match self {
            Self::Identity => 0,
            Self::Table(index) => index.index(),
        }
    }

    /// Returns or computes `resolve`.
    pub fn resolve(self, table: &[TextLocation]) -> Result<Transform, CodecError> {
        match self {
            Self::Identity => Ok(Transform::identity()),
            Self::Table(index) => Ok(index.resolve(table)?.transform),
        }
    }
}

#[derive(Debug)]
/// Typed 1-based reference into an OCCT B-rep section table.
pub struct TableRef<T> {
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
    fn optional(index: usize) -> Option<Self> {
        std::num::NonZeroUsize::new(index).map(|index| Self {
            index,
            table: std::marker::PhantomData,
        })
    }

    /// Returns or computes `index`.
    pub fn index(self) -> usize {
        self.index.get()
    }

    /// Returns or computes `resolve`.
    pub fn resolve(self, table: &[T]) -> Result<&T, CodecError> {
        self.index
            .get()
            .checked_sub(1)
            .and_then(|position| table.get(position))
            .ok_or_else(|| {
                CodecError::malformed(format_args!(
                    "table reference {} is out of range",
                    self.index
                ))
            })
    }
}

#[derive(Debug, Clone, PartialEq)]
/// One parsed OCCT `TShape` node with geometry, flags, and children.
pub struct TextTShape {
    /// Geometry field value.
    pub geometry: TextTShapeGeometry,
    /// Flags field value.
    pub flags: [bool; 7],
    /// Children field value.
    pub children: Vec<TextShapeUse>,
}

impl TextTShape {
    /// Returns or computes `kind`.
    pub const fn kind(&self) -> TextShapeKind {
        self.geometry.kind()
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
/// Sequence of parsed OCCT `TShape` nodes indexed 1-based.
pub struct TextTShapes(Vec<TextTShape>);

impl TextTShapes {
    /// Returns or computes `resolve`.
    pub fn resolve(&self, index: usize) -> Result<&TextTShape, CodecError> {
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
        Self(shapes)
    }
}

#[derive(Debug, Clone, PartialEq)]
/// Standalone 3D polyline polygon carrier.
pub struct TextPolygon3d {
    /// Deflection field value.
    pub deflection: NonNegativeReal,
    /// Nodes field value.
    pub nodes: Vec<FinitePoint3>,
    /// Parameters field value.
    pub parameters: Option<Vec<FiniteReal>>,
}

#[derive(Debug, Clone, PartialEq)]
/// Edge polygon indexed against a face triangulation.
pub struct TextPolygonOnTriangulation {
    /// Nodes field value.
    pub nodes: Vec<u32>,
    /// Deflection field value.
    pub deflection: NonNegativeReal,
    /// Parameters field value.
    pub parameters: Option<Vec<FiniteReal>>,
}

fn admit_polygon_deflection(value: FiniteReal) -> Result<NonNegativeReal, CodecError> {
    NonNegativeReal::from_finite(value).ok_or_else(|| {
        CodecError::Malformed("polygon deflection must be finite and non-negative".into())
    })
}

#[derive(Debug, Clone, PartialEq)]
/// Parsed 2D B-spline / NURBS parameter-space curve.
pub struct NurbsCurve2d {
    /// Degree field value.
    pub degree: u32,
    /// Knots field value.
    pub knots: Vec<FiniteReal>,
    /// Control points field value.
    pub control_points: Vec<FinitePoint2>,
    /// Weights field value.
    pub weights: Option<Vec<FiniteReal>>,
    /// Periodic field value.
    pub periodic: bool,
}

// resource-cap: MAX_GEOMETRY_NESTING_DEPTH = 2
const MAX_GEOMETRY_NESTING_DEPTH: usize = 64;

#[derive(Debug, Clone, PartialEq)]
/// Parsed 2D parameter-space curve record from `Curve2ds`.
pub enum TextCurve2d {
    /// Line variant.
    Line {
        /// Origin field value.
        origin: FinitePoint2,
        /// Direction field value.
        direction: FinitePoint2,
    },
    /// Circle variant.
    Circle {
        /// Center field value.
        center: FinitePoint2,
        /// X axis field value.
        x_axis: FinitePoint2,
        /// Y axis field value.
        y_axis: FinitePoint2,
        /// Radius field value.
        radius: FiniteReal,
    },
    /// Ellipse variant.
    Ellipse {
        /// Center field value.
        center: FinitePoint2,
        /// X axis field value.
        x_axis: FinitePoint2,
        /// Y axis field value.
        y_axis: FinitePoint2,
        /// Major radius field value.
        major_radius: FiniteReal,
        /// Minor radius field value.
        minor_radius: FiniteReal,
    },
    /// Parabola variant.
    Parabola {
        /// Vertex field value.
        vertex: FinitePoint2,
        /// X axis field value.
        x_axis: FinitePoint2,
        /// Y axis field value.
        y_axis: FinitePoint2,
        /// Focal distance field value.
        focal_distance: FiniteReal,
    },
    /// Hyperbola variant.
    Hyperbola {
        /// Center field value.
        center: FinitePoint2,
        /// X axis field value.
        x_axis: FinitePoint2,
        /// Y axis field value.
        y_axis: FinitePoint2,
        /// Major radius field value.
        major_radius: FiniteReal,
        /// Minor radius field value.
        minor_radius: FiniteReal,
    },
    /// Nurbs variant.
    Nurbs(NurbsCurve2d),
    /// Trimmed variant.
    Trimmed {
        /// Parameter range field value.
        parameter_range: [FiniteReal; 2],
        /// Basis field value.
        basis: NestedCurve2d,
    },
    /// Offset variant.
    Offset {
        /// Distance field value.
        distance: FiniteReal,
        /// Basis field value.
        basis: NestedCurve2d,
    },
}

fn nested_depth(inner: usize, kind: &str) -> Result<usize, String> {
    let depth = inner
        .checked_add(1)
        .filter(|&depth| depth <= MAX_GEOMETRY_NESTING_DEPTH)
        .ok_or_else(|| format!("{kind} nesting exceeds {MAX_GEOMETRY_NESTING_DEPTH}"))?;
    Ok(depth)
}

impl TextCurve2d {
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

#[derive(Debug, Clone, PartialEq)]
/// Depth-bounded recursive 2D parameter-space curve.
pub struct NestedCurve2d {
    curve: Box<TextCurve2d>,
    depth: usize,
}

impl NestedCurve2d {
    /// Returns or computes `try_new`.
    pub fn try_new(curve: TextCurve2d) -> Result<Self, String> {
        let depth = nested_depth(curve.nesting_depth(), "parameter-curve")?;
        Ok(Self {
            curve: Box::new(curve),
            depth,
        })
    }

    /// Returns or computes `curve`.
    pub fn curve(&self) -> &TextCurve2d {
        &self.curve
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
/// One elementary `(location_index, exponent)` factor in a composed location.
pub struct LocationFactor {
    /// Location field value.
    pub location: usize,
    /// Power field value.
    pub power: i64,
}

#[derive(Debug, Clone, PartialEq)]
/// Parsed OCCT location row with factor chain and affine transform.
pub struct TextLocation {
    /// Factors field value.
    pub factors: Vec<LocationFactor>,
    /// Transform field value.
    pub transform: Transform,
}

#[derive(Debug, Clone, PartialEq)]
/// Parsed 3D curve record from `Curves`.
pub enum TextCurve {
    /// Line variant.
    Line {
        /// Origin field value.
        origin: FinitePoint3,
        /// Direction field value.
        direction: FiniteVector3,
    },
    /// Circle variant.
    Circle {
        /// Center field value.
        center: FinitePoint3,
        /// Axis field value.
        axis: FiniteVector3,
        /// Ref direction field value.
        ref_direction: FiniteVector3,
        /// Radius field value.
        radius: FiniteReal,
    },
    /// Ellipse variant.
    Ellipse {
        /// Center field value.
        center: FinitePoint3,
        /// Axis field value.
        axis: FiniteVector3,
        /// Major direction field value.
        major_direction: FiniteVector3,
        /// Major radius field value.
        major_radius: FiniteReal,
        /// Minor radius field value.
        minor_radius: FiniteReal,
    },
    /// Parabola variant.
    Parabola {
        /// Vertex field value.
        vertex: FinitePoint3,
        /// Axis field value.
        axis: FiniteVector3,
        /// Major direction field value.
        major_direction: FiniteVector3,
        /// Focal distance field value.
        focal_distance: FiniteReal,
    },
    /// Hyperbola variant.
    Hyperbola {
        /// Center field value.
        center: FinitePoint3,
        /// Axis field value.
        axis: FiniteVector3,
        /// Major direction field value.
        major_direction: FiniteVector3,
        /// Major radius field value.
        major_radius: FiniteReal,
        /// Minor radius field value.
        minor_radius: FiniteReal,
    },
    /// Nurbs variant.
    Nurbs(NurbsCurve),
    /// Trimmed variant.
    Trimmed {
        /// Parameter range field value.
        parameter_range: [FiniteReal; 2],
        /// Basis field value.
        basis: NestedCurve,
    },
    /// Offset variant.
    Offset {
        /// Distance field value.
        distance: FiniteReal,
        /// Direction field value.
        direction: FiniteVector3,
        /// Basis field value.
        basis: NestedCurve,
    },
}

impl TextCurve {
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

#[derive(Debug, Clone, PartialEq)]
/// Depth-bounded recursive 3D curve.
pub struct NestedCurve {
    curve: Box<TextCurve>,
    depth: usize,
}

impl NestedCurve {
    /// Returns or computes `try_new`.
    pub fn try_new(curve: TextCurve) -> Result<Self, String> {
        let depth = nested_depth(curve.nesting_depth(), "3D curve")?;
        Ok(Self {
            curve: Box::new(curve),
            depth,
        })
    }

    /// Returns or computes `curve`.
    pub fn curve(&self) -> &TextCurve {
        &self.curve
    }
}

#[derive(Debug, Clone, PartialEq)]
/// Parsed 3D surface record from `Surfaces`.
pub enum TextSurface {
    /// Plane variant.
    Plane {
        /// Origin field value.
        origin: FinitePoint3,
        /// Axis field value.
        axis: FiniteVector3,
        /// U axis field value.
        u_axis: FiniteVector3,
        /// V reversed field value.
        v_reversed: bool,
    },
    /// Cylinder variant.
    Cylinder {
        /// Origin field value.
        origin: FinitePoint3,
        /// Axis field value.
        axis: FiniteVector3,
        /// Ref direction field value.
        ref_direction: FiniteVector3,
        /// Radius field value.
        radius: FiniteReal,
        /// U reversed field value.
        u_reversed: bool,
    },
    /// Cone variant.
    Cone {
        /// Origin field value.
        origin: FinitePoint3,
        /// Axis field value.
        axis: FiniteVector3,
        /// Ref direction field value.
        ref_direction: FiniteVector3,
        /// Radius field value.
        radius: FiniteReal,
        /// Half angle field value.
        half_angle: FiniteReal,
        /// U reversed field value.
        u_reversed: bool,
    },
    /// Sphere variant.
    Sphere {
        /// Center field value.
        center: FinitePoint3,
        /// Axis field value.
        axis: FiniteVector3,
        /// Ref direction field value.
        ref_direction: FiniteVector3,
        /// Radius field value.
        radius: FiniteReal,
        /// U reversed field value.
        u_reversed: bool,
    },
    /// Torus variant.
    Torus {
        /// Center field value.
        center: FinitePoint3,
        /// Axis field value.
        axis: FiniteVector3,
        /// Ref direction field value.
        ref_direction: FiniteVector3,
        /// Major radius field value.
        major_radius: FiniteReal,
        /// Minor radius field value.
        minor_radius: FiniteReal,
        /// U reversed field value.
        u_reversed: bool,
    },
    /// Nurbs variant.
    Nurbs(NurbsSurface),
    /// Extrusion variant.
    Extrusion {
        /// Direction field value.
        direction: FiniteVector3,
        /// Directrix field value.
        directrix: NestedCurve,
    },
    /// Revolution variant.
    Revolution {
        /// Axis origin field value.
        axis_origin: FinitePoint3,
        /// Axis direction field value.
        axis_direction: FiniteVector3,
        /// Directrix field value.
        directrix: NestedCurve,
    },
    /// Trimmed variant.
    Trimmed {
        /// Parameter ranges field value.
        parameter_ranges: [[FiniteReal; 2]; 2],
        /// Basis field value.
        basis: NestedSurface,
    },
    /// Offset variant.
    Offset {
        /// Distance field value.
        distance: FiniteReal,
        /// Basis field value.
        basis: NestedSurface,
    },
}

impl TextSurface {
    /// Whether the surface's OCCT frame is left-handed. The neutral carrier
    /// keeps the right-handed frame and a reversed parameter, so its normal is
    /// opposite the OCCT normal; a trimmed or offset surface inherits it from
    /// its basis.
    pub fn normal_reversed(&self) -> bool {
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

#[derive(Debug, Clone, PartialEq)]
/// Depth-bounded recursive 3D surface.
pub struct NestedSurface {
    surface: Box<TextSurface>,
    depth: usize,
}

impl NestedSurface {
    /// Returns or computes `try_new`.
    pub fn try_new(surface: TextSurface) -> Result<Self, String> {
        let depth = nested_depth(surface.nesting_depth(), "surface")?;
        Ok(Self {
            surface: Box::new(surface),
            depth,
        })
    }

    /// Returns or computes `surface`.
    pub fn surface(&self) -> &TextSurface {
        &self.surface
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
/// Affine mapping between OCCT and neutral surface parameters.
pub struct SurfaceParameterAffine {
    /// U scale field value.
    pub u_scale: f64,
    /// U offset field value.
    pub u_offset: f64,
    /// V scale field value.
    pub v_scale: f64,
    /// V offset field value.
    pub v_offset: f64,
}

/// Maps an OCCT surface's parameter domain to its right-handed neutral carrier.
pub fn surface_parameter_affine(surface: &TextSurface) -> SurfaceParameterAffine {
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

impl ShapeSet {
    /// Returns the row counts of each B-rep section table.
    pub fn section_counts(&self) -> SectionCounts {
        SectionCounts {
            locations: self.locations.len(),
            curve2ds: self.curve2ds.len(),
            curves: self.curves.len(),
            polygons3d: self.polygons3d.len(),
            polygons_on_triangulations: self.polygons_on_triangulations.len(),
            surfaces: self.surfaces.len(),
            triangulations: self.triangulations.len(),
            tshapes: self.tshapes.len(),
            roots: self.roots.len(),
        }
    }

    /// Returns recursive 2D-curve, 3D-curve, surface, and topology counts.
    pub fn family_counts(
        &self,
        ctx: &DecodeContext<'_>,
        depth_label: &'static str,
    ) -> Result<FamilyCounts, CodecError> {
        let mut curves_2d = BTreeMap::new();
        let mut curves_3d = BTreeMap::new();
        let mut surfaces = BTreeMap::new();
        let mut topology = BTreeMap::new();
        for curve in &self.curve2ds {
            count_curve(CensusCurve::Parameter(curve), &mut curves_2d)?;
        }
        for curve in &self.curves {
            count_curve(CensusCurve::Model(curve), &mut curves_3d)?;
        }
        for surface in &self.surfaces {
            count_surface(ctx, surface, depth_label, &mut surfaces, &mut curves_3d)?;
        }
        for shape in self.tshapes.iter() {
            increment(
                &mut topology,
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
            )?;
        }
        Ok(FamilyCounts {
            curves_2d,
            curves_3d,
            surfaces,
            topology,
        })
    }
}

fn increment(counts: &mut BTreeMap<String, u64>, family: &str) -> Result<(), CodecError> {
    if let Some(count) = counts.get_mut(family) {
        *count = count
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("B-rep family count overflow".into()))?;
    } else {
        counts.insert(family.to_owned(), 1);
    }
    Ok(())
}

enum CensusCurve<'a> {
    Model(&'a TextCurve),
    Parameter(&'a TextCurve2d),
}

fn count_curve(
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
        increment(counts, family)?;
        let Some(basis) = basis else { return Ok(()) };
        curve = basis;
    }
}

fn count_surface(
    ctx: &DecodeContext<'_>,
    surface: &TextSurface,
    depth_label: &'static str,
    counts: &mut BTreeMap<String, u64>,
    curves: &mut BTreeMap<String, u64>,
) -> Result<(), CodecError> {
    let _depth = ctx.enter_nested(depth_label)?;
    let family = match surface {
        TextSurface::Plane { .. } => "plane",
        TextSurface::Cylinder { .. } => "cylinder",
        TextSurface::Cone { .. } => "cone",
        TextSurface::Sphere { .. } => "sphere",
        TextSurface::Torus { .. } => "torus",
        TextSurface::Nurbs(_) => "nurbs",
        TextSurface::Extrusion { directrix, .. } => {
            increment(counts, "extrusion")?;
            return count_curve(CensusCurve::Model(directrix.curve()), curves);
        }
        TextSurface::Revolution { directrix, .. } => {
            increment(counts, "revolution")?;
            return count_curve(CensusCurve::Model(directrix.curve()), curves);
        }
        TextSurface::Trimmed { basis, .. } => {
            increment(counts, "trimmed")?;
            return count_surface(ctx, basis.surface(), depth_label, counts, curves);
        }
        TextSurface::Offset { basis, .. } => {
            increment(counts, "offset")?;
            return count_surface(ctx, basis.surface(), depth_label, counts, curves);
        }
    };
    increment(counts, family)
}

/// Parses a text OCCT B-rep stream (`CASCADE Topology V1..V3`).
pub fn parse_text(bytes: &[u8]) -> Result<(ShapeSet, TextTopologyVersion), CodecError> {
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
    let curve2ds = cursor.read_indexed(rows.curve2ds, |s, i| read_curve2d(s, 0, i))?;
    rows.curves = cursor.section("Curves")?;
    let curves = cursor.read_indexed(rows.curves, |s, i| read_curve(s, 0, i))?;
    rows.polygons3d = cursor.section("Polygon3D")?;
    let polygons3d = read_polygons3d(&mut cursor, rows.polygons3d)?;
    rows.polygons_on_triangulations = cursor.section("PolygonOnTriangulations")?;
    let polygons_on_triangulations =
        read_polygons_on_triangulations(&mut cursor, rows.polygons_on_triangulations)?;
    rows.surfaces = cursor.section("Surfaces")?;
    let surfaces = cursor.read_indexed(rows.surfaces, |s, i| read_surface(s, 0, i))?;
    rows.triangulations = cursor.section("Triangulations")?;
    let triangulations = read_triangulations(&mut cursor, rows.triangulations, layout)?;
    rows.tshapes = cursor.section("TShapes")?;
    let tshapes = read_tshapes(&mut cursor, &rows, layout)?;
    let mut roots = Vec::new();
    while !cursor.is_empty() {
        cursor.skip_nul_padding();
        if cursor.is_empty() || cursor.take_root_terminator() {
            break;
        }
        let Some(root) = read_shape_use(&mut cursor, &rows)? else {
            break;
        };
        roots.push(root);
    }
    cursor.skip_nul_padding();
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

/// Parses a binary OCCT B-rep stream (`Open CASCADE Topology V1..V4`).
pub fn parse_binary(bytes: &[u8]) -> Result<(ShapeSet, BinaryTopologyVersion), CodecError> {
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
    let curve2ds = cursor.read_indexed(rows.curve2ds, |s, i| read_curve2d(s, 0, i))?;
    rows.curves = cursor.section_count("Curves")?;
    let curves = cursor.read_indexed(rows.curves, |s, i| read_curve(s, 0, i))?;
    rows.polygons3d = cursor.section_count("Polygon3D")?;
    let polygons3d = read_polygons3d(&mut cursor, rows.polygons3d)?;
    rows.polygons_on_triangulations = cursor.section_count("PolygonOnTriangulations")?;
    let polygons_on_triangulations =
        read_polygons_on_triangulations(&mut cursor, rows.polygons_on_triangulations)?;
    rows.surfaces = cursor.section_count("Surfaces")?;
    let surfaces = cursor.read_indexed(rows.surfaces, |s, i| read_surface(s, 0, i))?;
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

fn binary_root(
    cursor: &mut BinaryCursor<'_>,
    rows: &TableRows,
) -> Result<Option<TextShapeUse>, CodecError> {
    match cursor.remaining() {
        0 => return Ok(None),
        9 => return read_shape_use(cursor, rows),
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

/// Raises an affine location transform to a signed integer power.
pub fn transform_power(transform: Transform, power: i64) -> Result<Transform, CodecError> {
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

/// Converts a location transform error into a malformed codec error.
pub fn location_transform_error(error: cadmpeg_ir::transform::TransformError) -> CodecError {
    CodecError::malformed(format_args!("invalid location transform: {error}"))
}

fn invert_affine(transform: Transform) -> Result<Transform, CodecError> {
    transform
        .try_inverse_affine()
        .map_err(location_transform_error)
}

/// Computes how many exterior knots a periodic B-spline needs on each side.
pub fn periodic_knot_padding(knots: &[FiniteReal], degree: u32) -> Result<usize, CodecError> {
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
    degree
        .checked_sub(first_multiplicity)
        .and_then(|remaining| remaining.checked_add(1))
        .ok_or_else(|| CodecError::Malformed("periodic B-spline knot padding overflows".into()))
}

/// Extends a periodic B-spline knot vector, control points, and optional weights by `padding`.
pub fn periodic_to_full<T: Clone, W: Clone>(
    knots: Vec<FiniteReal>,
    control_points: &mut Vec<T>,
    weights: Option<&mut Vec<W>>,
    padding: usize,
) -> Result<Vec<FiniteReal>, CodecError> {
    geometry_records::periodic_to_full(knots, control_points, weights, padding)
}

/// Extends a periodic B-spline knot vector by `padding` wrapped knots on each side.
pub fn extend_periodic_knots(knots: &[FiniteReal], padding: usize) -> Option<Vec<FiniteReal>> {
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
/// Neutral curves and procedural curve constructions emitted from `Curves`.
pub struct CurveTransfer {
    /// Curves field value.
    pub curves: Vec<Curve>,
    /// Procedural field value.
    pub procedural: Vec<(CurveId, ProceduralCurve)>,
}

fn transfer_items<'a, Item: 'a, Id, Out: Default>(
    payload: BrepPayloadRef<'a>,
    object_id: &str,
    kind: &str,
    profile: &TransferProfile<'_>,
    select: impl FnOnce(&'a ShapeSet) -> &'a [Item],
    mut append: impl FnMut(&'a Item, Id, &SourceObjectAssociation, &mut Out) -> Result<(), CodecError>,
) -> Result<Out, CodecError>
where
    Id: TryFrom<String>,
    Id::Error: std::fmt::Display,
{
    let mut transfer = Out::default();
    let Some(items) = payload.payload.shape_set().map(select) else {
        return Ok(transfer);
    };
    let association = (profile.association)(object_id)?;
    for (index, item) in items.iter().enumerate() {
        let ordinal = index
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("B-rep item index overflow".into()))?;
        let id = model_identity(profile.model_id, kind, payload.id, &ordinal.to_string())?;
        append(item, id, &association, &mut transfer)?;
    }
    Ok(transfer)
}

/// Converts 3D curve rows from an OCCT B-rep payload into neutral curves.
pub fn transfer_curves(
    ctx: &DecodeContext<'_>,
    payload: BrepPayloadRef<'_>,
    object_id: &str,
    profile: &TransferProfile<'_>,
) -> Result<CurveTransfer, CodecError> {
    transfer_items(
        payload,
        object_id,
        "curve",
        profile,
        |set| &set.curves,
        |curve, id, association, transfer| {
            append_text_curve(ctx, curve, id, association, profile, transfer).map(|_| ())
        },
    )
}

fn append_text_curve(
    ctx: &DecodeContext<'_>,
    curve: &TextCurve,
    id: CurveId,
    association: &SourceObjectAssociation,
    profile: &TransferProfile<'_>,
    transfer: &mut CurveTransfer,
) -> Result<usize, CodecError> {
    let _depth = ctx.enter_nested(profile.curve_nesting_label)?;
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
            let basis_id: CurveId =
                model_identity(profile.model_id, "curve", id.as_str(), "basis")?;
            let mut basis = basis.curve();
            while let TextCurve::Trimmed { basis: inner, .. } = basis {
                basis = inner.curve();
            }
            let basis_index =
                append_text_curve(ctx, basis, basis_id.clone(), association, profile, transfer)?;
            let parameter_range = transfer.curves[basis_index]
                .geometry
                .solved()
                .and_then(|basis| {
                    topology_transfer::normalize_occt_curve_range(basis, Some(*parameter_range))
                })
                .unwrap_or(*parameter_range);
            let procedural_id: CurveId = id.clone();
            let admitted_payload =
                cadmpeg_ir::geometry::curve_payloads::SubsetCurveConstruction::try_new(
                    basis_id,
                    parameter_range.map(FiniteReal::get),
                    true,
                    None,
                )
                .map_err(cadmpeg_core::CodecError::malformed)?;
            let construction_id: ProceduralCurveId =
                model_identity(profile.model_id, "curve", id.as_str(), "construction")?;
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
            let basis_id: CurveId =
                model_identity(profile.model_id, "curve", id.as_str(), "basis")?;
            append_text_curve(
                ctx,
                basis.curve(),
                basis_id.clone(),
                association,
                profile,
                transfer,
            )?;
            let procedural_id: CurveId = id.clone();
            let admitted_payload = cadmpeg_ir::geometry::curve_payloads::OffsetCurveConstruction::from_admitted_direction(
                basis_id, *distance, *direction,
            ).map_err(cadmpeg_core::CodecError::malformed)?;
            let construction_id: ProceduralCurveId =
                model_identity(profile.model_id, "curve", id.as_str(), "construction")?;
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
        source_object: Some((association).clone()),
        ..Curve::new(id, geometry)
    });
    Ok(index)
}

#[derive(Default)]
/// Neutral surfaces and procedural surface constructions emitted from `Surfaces`.
pub struct SurfaceTransfer {
    /// Surfaces field value.
    pub surfaces: Vec<Surface>,
    /// Procedural field value.
    pub procedural: Vec<(SurfaceId, ProceduralSurface)>,
}

/// Converts surface rows from an OCCT B-rep payload into neutral surfaces.
pub fn transfer_surfaces(
    ctx: &DecodeContext<'_>,
    payload: BrepPayloadRef<'_>,
    object_id: &str,
    profile: &TransferProfile<'_>,
    curve_transfer: &mut CurveTransfer,
) -> Result<SurfaceTransfer, CodecError> {
    transfer_items(
        payload,
        object_id,
        "surface",
        profile,
        |set| &set.surfaces,
        |surface, id, association, transfer| {
            append_text_surface(
                ctx,
                surface,
                id,
                association,
                profile,
                curve_transfer,
                transfer,
            )
            .map(|_| ())
        },
    )
}

fn append_text_surface(
    ctx: &DecodeContext<'_>,
    surface: &TextSurface,
    id: SurfaceId,
    association: &SourceObjectAssociation,
    profile: &TransferProfile<'_>,
    curve_transfer: &mut CurveTransfer,
    transfer: &mut SurfaceTransfer,
) -> Result<usize, CodecError> {
    let _depth = ctx.enter_nested(profile.surface_nesting_label)?;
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
            let directrix_id: CurveId =
                model_identity(profile.model_id, "surface", id.as_str(), "directrix")?;
            append_text_curve(
                ctx,
                directrix.curve(),
                directrix_id.clone(),
                association,
                profile,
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
                model_identity(profile.model_id, "surface", id.as_str(), "construction")?;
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
            let directrix_id: CurveId =
                model_identity(profile.model_id, "surface", id.as_str(), "directrix")?;
            append_text_curve(
                ctx,
                directrix.curve(),
                directrix_id.clone(),
                association,
                profile,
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
                model_identity(profile.model_id, "surface", id.as_str(), "construction")?;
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
            let basis_id: SurfaceId =
                model_identity(profile.model_id, "surface", id.as_str(), "basis")?;
            let basis_index = append_text_surface(
                ctx,
                basis.surface(),
                basis_id.clone(),
                association,
                profile,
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
                model_identity(profile.model_id, "surface", id.as_str(), "construction")?;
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
            let basis_id: SurfaceId =
                model_identity(profile.model_id, "surface", id.as_str(), "basis")?;
            append_text_surface(
                ctx,
                basis.surface(),
                basis_id.clone(),
                association,
                profile,
                curve_transfer,
                transfer,
            )?;
            let admitted_payload =
                cadmpeg_ir::geometry::surface_payloads::OffsetSurfaceConstruction::neutral(
                    basis_id, *distance,
                );
            let procedural_id: SurfaceId = id.clone();
            let construction_id: ProceduralSurfaceId =
                model_identity(profile.model_id, "surface", id.as_str(), "construction")?;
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
        source_object: Some((association).clone()),
        ..Surface::new(id, geometry)
    });
    Ok(index)
}

#[cfg(test)]
#[cfg(test)]
mod tests;
