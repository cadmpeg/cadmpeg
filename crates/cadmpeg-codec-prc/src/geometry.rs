// SPDX-License-Identifier: Apache-2.0
//! Parser for ISO 14739-1 `FileStructureGeometry` (entity type `306`) and
//! `FileStructureExtraGeometry` (entity type `307`) bitstreams.
//!
//! Decodes topological contexts (`140`), exact B-rep bodies (`143` -> `144` ->
//! `145` -> `146` -> `147` -> `148` -> `149` -> `150`/`151`), single-wire bodies
//! (`141` -> `152`), analytic & NURBS surfaces (`101`, `102`, `103`, `109`,
//! `112`, `113`), 3D curves (`17`, `18`, `21`, `25`, `27`), and 2D UV pcurves.
//! Compressed B-rep (`142`), unsupported surface/curve entities, and non-empty
//! `FileStructureExtraGeometry` (`307`) are flagged honestly so the caller
//! continues emitting `prc/geometry.decode-pending`.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::WorkBudget;
use cadmpeg_core::CodecError;

use crate::bitstream::BitReader;
use crate::globals::PrcTransform3d;

/// Entity type identifier for `PRC_TYPE_ASM_FileStructureGeometry`.
pub(crate) const PRC_TYPE_ASM_FILE_STRUCTURE_GEOMETRY: u32 = 306;
/// Entity type identifier for `PRC_TYPE_ASM_FileStructureExtraGeometry`.
pub(crate) const PRC_TYPE_ASM_FILE_STRUCTURE_EXTRA_GEOMETRY: u32 = 307;

/// Topology entity type identifiers (ISO 14739-1).
pub(crate) const PRC_TYPE_TOPO_CONTEXT: u32 = 140;
pub(crate) const PRC_TYPE_TOPO_SINGLE_WIRE_BODY: u32 = 141;
pub(crate) const PRC_TYPE_TOPO_BREP_DATA_COMPRESS: u32 = 142;
pub(crate) const PRC_TYPE_TOPO_BREP_DATA: u32 = 143;
pub(crate) const PRC_TYPE_TOPO_CONNEX: u32 = 144;
pub(crate) const PRC_TYPE_TOPO_SHELL: u32 = 145;
pub(crate) const PRC_TYPE_TOPO_FACE: u32 = 146;
pub(crate) const PRC_TYPE_TOPO_LOOP: u32 = 147;
pub(crate) const PRC_TYPE_TOPO_COEDGE: u32 = 148;
pub(crate) const PRC_TYPE_TOPO_EDGE: u32 = 149;
pub(crate) const PRC_TYPE_TOPO_UNIQUE_VERTEX: u32 = 150;
pub(crate) const PRC_TYPE_TOPO_MULTIPLE_VERTEX: u32 = 151;
pub(crate) const PRC_TYPE_TOPO_WIRE_EDGE: u32 = 152;

/// Surface entity type identifiers (ISO 14739-1).
pub(crate) const PRC_TYPE_SURF_NURBS: u32 = 101;
pub(crate) const PRC_TYPE_SURF_CONE: u32 = 102;
pub(crate) const PRC_TYPE_SURF_CYLINDER: u32 = 103;
pub(crate) const PRC_TYPE_SURF_PLANE: u32 = 109;
pub(crate) const PRC_TYPE_SURF_SPHERE: u32 = 112;
pub(crate) const PRC_TYPE_SURF_TORUS: u32 = 113;

/// Curve entity type identifiers (ISO 14739-1).
pub(crate) const PRC_TYPE_CRV_NURBS: u32 = 17;
pub(crate) const PRC_TYPE_CRV_CIRCLE: u32 = 18;
pub(crate) const PRC_TYPE_CRV_ELLIPSE: u32 = 21;
pub(crate) const PRC_TYPE_CRV_LINE: u32 = 25;
pub(crate) const PRC_TYPE_CRV_POLY_LINE: u32 = 27;

/// Maximum topological contexts decoded from one geometry section.
// resource-cap: MAX_GEOM_CONTEXTS = 2
const MAX_GEOM_CONTEXTS: usize = 16_384;

/// Maximum exact bodies decoded inside one topological context.
// resource-cap: MAX_GEOM_BODIES = 2
const MAX_GEOM_BODIES: usize = 65_536;

/// Maximum topology children (connexes, shells, faces, loops, coedges, edges)
/// admitted inside one parent container.
// resource-cap: MAX_GEOM_TOPO_ITEMS = 2
const MAX_GEOM_TOPO_ITEMS: usize = 262_144;

/// Maximum NURBS control poles (or grid poles) admitted in one curve/surface.
// resource-cap: MAX_GEOM_NURBS_POLES = 2
const MAX_GEOM_NURBS_POLES: usize = 65_536;

/// Maximum NURBS polynomial degree admitted in one curve or surface axis.
// resource-cap: MAX_GEOM_NURBS_DEGREE = 2
const MAX_GEOM_NURBS_DEGREE: u32 = 32;

/// Maximum sample points admitted in one polyline curve.
// resource-cap: MAX_GEOM_POLYLINE_POINTS = 2
const MAX_GEOM_POLYLINE_POINTS: usize = 262_144;

/// Cumulative parser work budget across one `FileStructureGeometry` section.
// resource-cap: MAX_GEOM_WORK = 4
const MAX_GEOM_WORK: usize = 4_000_000;

/// Parsed ISO 14739-1 `FileStructureGeometry` (`306`) section.
#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct PrcGeometrySection {
    pub(crate) schema_entry_count: u32,
    pub(crate) contexts: Vec<PrcTopoContext>,
    pub(crate) unsupported_count: usize,
    pub(crate) compressed_brep_count: usize,
}

impl PrcGeometrySection {
    /// Returns `true` when every record decoded cleanly with no compressed
    /// B-rep bodies and no unsupported entity types.
    pub(crate) const fn is_fully_supported(&self) -> bool {
        self.unsupported_count == 0 && self.compressed_brep_count == 0
    }
}

/// Result of parsing `FileStructureExtraGeometry` (`307`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct PrcExtraGeometryHeader {
    pub(crate) schema_entry_count: u32,
    pub(crate) is_empty: bool,
}

/// Parsed ISO 14739-1 `PRC_TYPE_TOPO_Context` (`140`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcTopoContext {
    pub(crate) tolerance: f64,
    pub(crate) scale: f64,
    pub(crate) bodies: Vec<PrcTopoBody>,
}

/// Top-level topological body inside a [`PrcTopoContext`].
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PrcTopoBody {
    BrepData { connexes: Vec<PrcConnex> },
    SingleWireBody { wire_edges: Vec<PrcWireEdge> },
}

/// Parsed `PRC_TYPE_TOPO_Connex` (`144`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcConnex {
    pub(crate) shells: Vec<PrcShell>,
}

/// Parsed `PRC_TYPE_TOPO_Shell` (`145`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcShell {
    pub(crate) shell_is_closed: bool,
    pub(crate) faces: Vec<PrcFace>,
}

/// Parsed `PRC_TYPE_TOPO_Face` (`146`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcFace {
    pub(crate) base_surface: PrcSurface,
    pub(crate) orientation_surface_with_shell: bool,
    pub(crate) outer_loop_index: Option<u32>,
    pub(crate) loops: Vec<PrcLoop>,
}

/// Parsed `PRC_TYPE_TOPO_Loop` (`147`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcLoop {
    pub(crate) orientation_with_surface: bool,
    pub(crate) co_edges: Vec<PrcCoEdge>,
}

/// Parsed `PRC_TYPE_TOPO_CoEdge` (`148`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcCoEdge {
    pub(crate) edge: PrcEdge,
    pub(crate) uv_curve: Option<PrcCurve2d>,
    pub(crate) orientation_with_loop: bool,
    pub(crate) orientation_uv_with_loop: bool,
}

/// Parsed `PRC_TYPE_TOPO_Edge` (`149`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcEdge {
    pub(crate) curve_3d: Option<PrcCurve3d>,
    pub(crate) vertex_start: Option<PrcVertex>,
    pub(crate) vertex_end: Option<PrcVertex>,
    pub(crate) tolerance: Option<f64>,
}

/// Parsed `PRC_TYPE_TOPO_UniqueVertex` (`150`) or
/// `PRC_TYPE_TOPO_MultipleVertex` (`151`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcVertex {
    pub(crate) point: [f64; 3],
    pub(crate) tolerance: Option<f64>,
}

/// Parsed `PRC_TYPE_TOPO_WireEdge` (`152`).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcWireEdge {
    pub(crate) curve_3d: PrcCurve3d,
    pub(crate) trim_interval: Option<[f64; 2]>,
}

/// Parsed exact surface base header + variant payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcSurface {
    pub(crate) transform: Option<PrcTransform3d>,
    pub(crate) data: PrcSurfaceData,
}

/// Supported ISO 14739-1 surface definitions.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PrcSurfaceData {
    Plane,
    Cylinder {
        radius: f64,
    },
    Cone {
        semi_angle: f64,
        radius: f64,
    },
    Sphere {
        radius: f64,
    },
    Torus {
        major_radius: f64,
        minor_radius: f64,
    },
    Nurbs {
        u_degree: u32,
        v_degree: u32,
        u_knots: Vec<f64>,
        v_knots: Vec<f64>,
        control_points: Vec<Vec<[f64; 3]>>,
        weights: Option<Vec<Vec<f64>>>,
    },
}

/// Parsed exact 3D curve base header + variant payload.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcCurve3d {
    pub(crate) interval: [f64; 2],
    pub(crate) transform: Option<PrcTransform3d>,
    pub(crate) data: PrcCurve3dData,
}

/// Supported ISO 14739-1 3D curve definitions.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PrcCurve3dData {
    Line,
    Circle {
        radius: f64,
    },
    Ellipse {
        major_radius: f64,
        minor_radius: f64,
    },
    Nurbs {
        degree: u32,
        knots: Vec<f64>,
        control_points: Vec<[f64; 3]>,
        weights: Option<Vec<f64>>,
    },
    PolyLine {
        points: Vec<[f64; 3]>,
    },
}

/// Parsed exact 2D UV parameter-space curve.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PrcCurve2d {
    pub(crate) interval: [f64; 2],
    pub(crate) data: PrcCurve2dData,
}

/// Supported ISO 14739-1 2D UV curve definitions.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PrcCurve2dData {
    Line {
        origin: [f64; 2],
        direction: [f64; 2],
    },
    Circle {
        center: [f64; 2],
        x_axis: [f64; 2],
        y_axis: [f64; 2],
        radius: f64,
    },
    Nurbs {
        degree: u32,
        knots: Vec<f64>,
        control_points: Vec<[f64; 2]>,
        weights: Option<Vec<f64>>,
    },
    PolyLine {
        points: Vec<[f64; 2]>,
    },
}

/// Internal outcome allowing unsupported entity tags to stop parsing cleanly
/// without surfacing a malformed-stream error.
enum ReadOutcome<T> {
    Parsed(T),
    Unsupported,
    CompressedBrep,
}

/// Parses an inflated `FileStructureExtraGeometry` (`307`) bitstream and
/// reports whether any supplemental geometry payload follows the header.
pub(crate) fn parse_extra_geometry_section(
    bytes: &[u8],
) -> Result<PrcExtraGeometryHeader, CodecError> {
    let mut reader = BitReader::new(bytes);
    let schema_entry_count =
        read_section_header(&mut reader, PRC_TYPE_ASM_FILE_STRUCTURE_EXTRA_GEOMETRY)?;
    Ok(PrcExtraGeometryHeader {
        schema_entry_count,
        is_empty: reader.is_only_zero_padding(),
    })
}

/// Parses an inflated `FileStructureGeometry` (`306`) bitstream under bounded
/// entity caps and a [`WorkBudget`].
pub(crate) fn parse_geometry_section(bytes: &[u8]) -> Result<PrcGeometrySection, CodecError> {
    let mut reader = BitReader::new(bytes);
    let budget = WorkBudget::new(MAX_GEOM_WORK);
    let schema_entry_count =
        read_section_header(&mut reader, PRC_TYPE_ASM_FILE_STRUCTURE_GEOMETRY)?;

    let mut section = PrcGeometrySection {
        schema_entry_count,
        ..PrcGeometrySection::default()
    };

    if reader.is_only_zero_padding() {
        return Ok(section);
    }

    let context_count = bounded_count(reader.read_u32()?, MAX_GEOM_CONTEXTS, "contexts")?;
    for _ in 0..context_count {
        charge(&budget, 1, "PRC geometry context")?;
        let tag = reader.read_u32()?;
        if tag != PRC_TYPE_TOPO_CONTEXT {
            section.unsupported_count = inc(section.unsupported_count)?;
            break;
        }
        match read_topo_context(&mut reader, &budget)? {
            ReadOutcome::Parsed(ctx) => section.contexts.push(ctx),
            ReadOutcome::CompressedBrep => {
                section.compressed_brep_count = inc(section.compressed_brep_count)?;
                break;
            }
            ReadOutcome::Unsupported => {
                section.unsupported_count = inc(section.unsupported_count)?;
                break;
            }
        }
    }

    Ok(section)
}

/// Accepts either an ISO 14739-1 schema-prefixed section (`schema_count`,
/// optional delta entries, `expected_entity`) or a bare section opening
/// directly with `expected_entity` (`306` / `307`).
fn read_section_header(
    reader: &mut BitReader<'_>,
    expected_entity: u32,
) -> Result<u32, CodecError> {
    let first = reader.read_u32()?;
    if first == expected_entity {
        return Ok(0);
    }
    if first > 0 {
        reader.skip_schema_entries(first)?;
    }
    let entity_type = reader.read_u32()?;
    if entity_type != expected_entity {
        return Err(CodecError::Malformed(format!(
            "PRC geometry section starts with entity type {entity_type}, expected {expected_entity}"
        )));
    }
    Ok(first)
}

fn read_topo_context(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<PrcTopoContext>, CodecError> {
    let _behaviour = reader.read_u32()?;
    let _granularity = read_non_negative_double(reader, "context granularity")?;
    let tolerance = read_non_negative_double(reader, "context tolerance")?;
    let have_smallest_face_thickness = reader.read_bit()?;
    if have_smallest_face_thickness {
        let _smallest_face_thickness =
            read_non_negative_double(reader, "context smallest face thickness")?;
    }
    let scale = read_positive_double(reader, "context scale")?;
    let body_count = bounded_count(reader.read_u32()?, MAX_GEOM_BODIES, "context bodies")?;
    let mut bodies = Vec::with_capacity(body_count);
    for _ in 0..body_count {
        charge(budget, 1, "PRC geometry body")?;
        let tag = reader.read_u32()?;
        match tag {
            PRC_TYPE_TOPO_BREP_DATA => match read_brep_data(reader, budget)? {
                ReadOutcome::Parsed(connexes) => bodies.push(PrcTopoBody::BrepData { connexes }),
                ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
                ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
            },
            PRC_TYPE_TOPO_SINGLE_WIRE_BODY => match read_single_wire_body(reader, budget)? {
                ReadOutcome::Parsed(wire_edges) => {
                    bodies.push(PrcTopoBody::SingleWireBody { wire_edges });
                }
                ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
                ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
            },
            PRC_TYPE_TOPO_BREP_DATA_COMPRESS => return Ok(ReadOutcome::CompressedBrep),
            _ => return Ok(ReadOutcome::Unsupported),
        }
    }
    Ok(ReadOutcome::Parsed(PrcTopoContext {
        tolerance,
        scale,
        bodies,
    }))
}

fn read_brep_data(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<Vec<PrcConnex>>, CodecError> {
    let connex_count = bounded_count(reader.read_u32()?, MAX_GEOM_TOPO_ITEMS, "connexes")?;
    let mut connexes = Vec::with_capacity(connex_count);
    for _ in 0..connex_count {
        charge(budget, 1, "PRC connex")?;
        if reader.read_u32()? != PRC_TYPE_TOPO_CONNEX {
            return Ok(ReadOutcome::Unsupported);
        }
        let shell_count = bounded_count(reader.read_u32()?, MAX_GEOM_TOPO_ITEMS, "shells")?;
        let mut shells = Vec::with_capacity(shell_count);
        for _ in 0..shell_count {
            charge(budget, 1, "PRC shell")?;
            if reader.read_u32()? != PRC_TYPE_TOPO_SHELL {
                return Ok(ReadOutcome::Unsupported);
            }
            let shell_is_closed = reader.read_bit()?;
            let face_count = bounded_count(reader.read_u32()?, MAX_GEOM_TOPO_ITEMS, "faces")?;
            let mut faces = Vec::with_capacity(face_count);
            for _ in 0..face_count {
                match read_face(reader, budget)? {
                    ReadOutcome::Parsed(face) => faces.push(face),
                    ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
                    ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
                }
            }
            shells.push(PrcShell {
                shell_is_closed,
                faces,
            });
        }
        connexes.push(PrcConnex { shells });
    }
    Ok(ReadOutcome::Parsed(connexes))
}

fn read_face(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<PrcFace>, CodecError> {
    charge(budget, 1, "PRC face")?;
    if reader.read_u32()? != PRC_TYPE_TOPO_FACE {
        return Ok(ReadOutcome::Unsupported);
    }
    let base_surface = match read_surface(reader, budget)? {
        ReadOutcome::Parsed(s) => s,
        ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
        ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
    };
    let have_surface_trim_domain = reader.read_bit()?;
    if have_surface_trim_domain {
        validate_uv_domain(reader)?;
    }
    let orientation_surface_with_shell = reader.read_bit()?;
    let outer_loop_index = reader.read_optional_u32()?;
    let loop_count = bounded_count(reader.read_u32()?, MAX_GEOM_TOPO_ITEMS, "loops")?;
    let mut loops = Vec::with_capacity(loop_count);
    for _ in 0..loop_count {
        charge(budget, 1, "PRC loop")?;
        if reader.read_u32()? != PRC_TYPE_TOPO_LOOP {
            return Ok(ReadOutcome::Unsupported);
        }
        let orientation_with_surface = reader.read_bit()?;
        let co_edge_count = bounded_count(reader.read_u32()?, MAX_GEOM_TOPO_ITEMS, "coedges")?;
        let mut co_edges = Vec::with_capacity(co_edge_count);
        for _ in 0..co_edge_count {
            match read_coedge(reader, budget)? {
                ReadOutcome::Parsed(ce) => co_edges.push(ce),
                ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
                ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
            }
        }
        loops.push(PrcLoop {
            orientation_with_surface,
            co_edges,
        });
    }
    Ok(ReadOutcome::Parsed(PrcFace {
        base_surface,
        orientation_surface_with_shell,
        outer_loop_index,
        loops,
    }))
}

fn read_coedge(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<PrcCoEdge>, CodecError> {
    charge(budget, 1, "PRC coedge")?;
    if reader.read_u32()? != PRC_TYPE_TOPO_COEDGE {
        return Ok(ReadOutcome::Unsupported);
    }
    let edge = match read_edge(reader, budget)? {
        ReadOutcome::Parsed(e) => e,
        ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
        ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
    };
    let uv_curve = if reader.read_bit()? {
        match read_curve_2d(reader, budget)? {
            ReadOutcome::Parsed(c) => Some(c),
            ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
            ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
        }
    } else {
        None
    };
    let orientation_with_loop = reader.read_bit()?;
    let orientation_uv_with_loop = reader.read_bit()?;
    Ok(ReadOutcome::Parsed(PrcCoEdge {
        edge,
        uv_curve,
        orientation_with_loop,
        orientation_uv_with_loop,
    }))
}

fn read_edge(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<PrcEdge>, CodecError> {
    charge(budget, 1, "PRC edge")?;
    if reader.read_u32()? != PRC_TYPE_TOPO_EDGE {
        return Ok(ReadOutcome::Unsupported);
    }
    let curve_3d = if reader.read_bit()? {
        match read_curve_3d(reader, budget)? {
            ReadOutcome::Parsed(c) => Some(c),
            ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
            ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
        }
    } else {
        None
    };
    let vertex_start = if reader.read_bit()? {
        match read_vertex(reader, budget)? {
            ReadOutcome::Parsed(v) => Some(v),
            ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
            ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
        }
    } else {
        None
    };
    let vertex_end = if reader.read_bit()? {
        match read_vertex(reader, budget)? {
            ReadOutcome::Parsed(v) => Some(v),
            ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
            ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
        }
    } else {
        None
    };
    let tolerance = if reader.read_bit()? {
        Some(read_non_negative_double(reader, "edge tolerance")?)
    } else {
        None
    };
    Ok(ReadOutcome::Parsed(PrcEdge {
        curve_3d,
        vertex_start,
        vertex_end,
        tolerance,
    }))
}

fn read_vertex(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<PrcVertex>, CodecError> {
    charge(budget, 1, "PRC vertex")?;
    let tag = reader.read_u32()?;
    match tag {
        PRC_TYPE_TOPO_UNIQUE_VERTEX => {
            let point = reader.read_vec3()?;
            let tolerance = if reader.read_bit()? {
                Some(read_non_negative_double(reader, "vertex tolerance")?)
            } else {
                None
            };
            Ok(ReadOutcome::Parsed(PrcVertex { point, tolerance }))
        }
        PRC_TYPE_TOPO_MULTIPLE_VERTEX => {
            let point_count = bounded_count(
                reader.read_u32()?,
                MAX_GEOM_TOPO_ITEMS,
                "multiple vertex points",
            )?;
            let mut multiple_points = Vec::with_capacity(point_count);
            for _ in 0..point_count {
                charge(budget, 1, "PRC multiple vertex point")?;
                multiple_points.push(reader.read_vec3()?);
            }
            let point = multiple_points
                .first()
                .copied()
                .ok_or_else(|| CodecError::Malformed("PRC MultipleVertex has no points".into()))?;
            let tolerance = if reader.read_bit()? {
                Some(read_non_negative_double(reader, "vertex tolerance")?)
            } else {
                None
            };
            Ok(ReadOutcome::Parsed(PrcVertex { point, tolerance }))
        }
        _ => Ok(ReadOutcome::Unsupported),
    }
}

fn read_single_wire_body(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<Vec<PrcWireEdge>>, CodecError> {
    let edge_count = bounded_count(reader.read_u32()?, MAX_GEOM_TOPO_ITEMS, "wire edges")?;
    let mut wire_edges = Vec::with_capacity(edge_count);
    for _ in 0..edge_count {
        charge(budget, 1, "PRC wire edge")?;
        if reader.read_u32()? != PRC_TYPE_TOPO_WIRE_EDGE {
            return Ok(ReadOutcome::Unsupported);
        }
        let curve_3d = match read_curve_3d(reader, budget)? {
            ReadOutcome::Parsed(c) => c,
            ReadOutcome::Unsupported => return Ok(ReadOutcome::Unsupported),
            ReadOutcome::CompressedBrep => return Ok(ReadOutcome::CompressedBrep),
        };
        let trim_interval = if reader.read_bit()? {
            Some(read_interval(reader, "wire edge trim")?)
        } else {
            None
        };
        wire_edges.push(PrcWireEdge {
            curve_3d,
            trim_interval,
        });
    }
    Ok(ReadOutcome::Parsed(wire_edges))
}

fn read_surface(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<PrcSurface>, CodecError> {
    charge(budget, 1, "PRC surface")?;
    let tag = reader.read_u32()?;
    match tag {
        PRC_TYPE_SURF_PLANE
        | PRC_TYPE_SURF_CYLINDER
        | PRC_TYPE_SURF_CONE
        | PRC_TYPE_SURF_SPHERE
        | PRC_TYPE_SURF_TORUS
        | PRC_TYPE_SURF_NURBS => {}
        _ => return Ok(ReadOutcome::Unsupported),
    }
    validate_uv_domain(reader)?;
    let transform = if reader.read_bit()? {
        Some(PrcTransform3d::read(reader)?)
    } else {
        None
    };
    let data = match tag {
        PRC_TYPE_SURF_PLANE => PrcSurfaceData::Plane,
        PRC_TYPE_SURF_CYLINDER => PrcSurfaceData::Cylinder {
            radius: read_positive_double(reader, "cylinder radius")?,
        },
        PRC_TYPE_SURF_CONE => {
            let semi_angle = reader.read_double()?;
            let radius = read_non_negative_double(reader, "cone radius")?;
            PrcSurfaceData::Cone { semi_angle, radius }
        }
        PRC_TYPE_SURF_SPHERE => PrcSurfaceData::Sphere {
            radius: read_nonzero_double(reader, "sphere radius")?,
        },
        PRC_TYPE_SURF_TORUS => {
            let major_radius = read_positive_double(reader, "torus major radius")?;
            let minor_radius = read_nonzero_double(reader, "torus minor radius")?;
            PrcSurfaceData::Torus {
                major_radius,
                minor_radius,
            }
        }
        PRC_TYPE_SURF_NURBS => read_nurbs_surface(reader, budget)?,
        _ => return Ok(ReadOutcome::Unsupported),
    };
    Ok(ReadOutcome::Parsed(PrcSurface { transform, data }))
}

fn read_nurbs_surface(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<PrcSurfaceData, CodecError> {
    let is_rational = reader.read_bit()?;
    let u_degree = reader.read_u32()?;
    let v_degree = reader.read_u32()?;
    if u_degree > MAX_GEOM_NURBS_DEGREE || v_degree > MAX_GEOM_NURBS_DEGREE {
        return Err(CodecError::Malformed(format!(
            "PRC NURBS surface degree ({u_degree}, {v_degree}) exceeds {MAX_GEOM_NURBS_DEGREE}"
        )));
    }
    let u_count = bounded_count(
        reader.read_u32()?,
        MAX_GEOM_NURBS_POLES,
        "NURBS surface u poles",
    )?;
    let v_count = bounded_count(
        reader.read_u32()?,
        MAX_GEOM_NURBS_POLES,
        "NURBS surface v poles",
    )?;
    let total_poles = u_count
        .checked_mul(v_count)
        .ok_or_else(|| CodecError::Malformed("PRC NURBS surface pole count overflow".into()))?;
    if total_poles > MAX_GEOM_NURBS_POLES {
        return Err(CodecError::Malformed(format!(
            "PRC NURBS surface declares {total_poles} poles, exceeding {MAX_GEOM_NURBS_POLES}"
        )));
    }
    let u_knots = read_knot_vector(reader, budget, u_degree, u_count, "surface u knots")?;
    let v_knots = read_knot_vector(reader, budget, v_degree, v_count, "surface v knots")?;

    let mut control_points = Vec::with_capacity(u_count);
    let mut weights = is_rational.then(|| Vec::with_capacity(u_count));
    for _ in 0..u_count {
        let mut row = Vec::with_capacity(v_count);
        let mut w_row = is_rational.then(|| Vec::with_capacity(v_count));
        for _ in 0..v_count {
            charge(budget, 1, "PRC NURBS surface pole")?;
            row.push(reader.read_vec3()?);
            if let Some(wr) = &mut w_row {
                wr.push(read_nonzero_double(reader, "NURBS surface weight")?);
            }
        }
        control_points.push(row);
        if let (Some(ws), Some(wr)) = (&mut weights, w_row) {
            ws.push(wr);
        }
    }
    Ok(PrcSurfaceData::Nurbs {
        u_degree,
        v_degree,
        u_knots,
        v_knots,
        control_points,
        weights,
    })
}

fn read_curve_3d(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<PrcCurve3d>, CodecError> {
    charge(budget, 1, "PRC 3D curve")?;
    let tag = reader.read_u32()?;
    match tag {
        PRC_TYPE_CRV_LINE
        | PRC_TYPE_CRV_CIRCLE
        | PRC_TYPE_CRV_ELLIPSE
        | PRC_TYPE_CRV_NURBS
        | PRC_TYPE_CRV_POLY_LINE => {}
        _ => return Ok(ReadOutcome::Unsupported),
    }
    let interval = read_interval(reader, "3D curve interval")?;
    let transform = if reader.read_bit()? {
        Some(PrcTransform3d::read(reader)?)
    } else {
        None
    };
    let data = match tag {
        PRC_TYPE_CRV_LINE => PrcCurve3dData::Line,
        PRC_TYPE_CRV_CIRCLE => PrcCurve3dData::Circle {
            radius: read_positive_double(reader, "circle radius")?,
        },
        PRC_TYPE_CRV_ELLIPSE => {
            let major_radius = read_positive_double(reader, "ellipse major radius")?;
            let minor_radius = read_positive_double(reader, "ellipse minor radius")?;
            PrcCurve3dData::Ellipse {
                major_radius,
                minor_radius,
            }
        }
        PRC_TYPE_CRV_NURBS => {
            let is_rational = reader.read_bit()?;
            let degree = reader.read_u32()?;
            if degree > MAX_GEOM_NURBS_DEGREE {
                return Err(CodecError::Malformed(format!(
                    "PRC NURBS curve degree {degree} exceeds {MAX_GEOM_NURBS_DEGREE}"
                )));
            }
            let pole_count =
                bounded_count(reader.read_u32()?, MAX_GEOM_NURBS_POLES, "NURBS 3D poles")?;
            let knots = read_knot_vector(reader, budget, degree, pole_count, "3D curve knots")?;
            let mut control_points = Vec::with_capacity(pole_count);
            let mut weights = is_rational.then(|| Vec::with_capacity(pole_count));
            for _ in 0..pole_count {
                charge(budget, 1, "PRC NURBS 3D pole")?;
                control_points.push(reader.read_vec3()?);
                if let Some(ws) = &mut weights {
                    ws.push(read_nonzero_double(reader, "NURBS 3D weight")?);
                }
            }
            PrcCurve3dData::Nurbs {
                degree,
                knots,
                control_points,
                weights,
            }
        }
        PRC_TYPE_CRV_POLY_LINE => {
            let point_count = bounded_count(
                reader.read_u32()?,
                MAX_GEOM_POLYLINE_POINTS,
                "3D polyline points",
            )?;
            if point_count < 2 {
                return Err(CodecError::Malformed(
                    "PRC 3D polyline must have at least 2 points".into(),
                ));
            }
            let mut points = Vec::with_capacity(point_count);
            for _ in 0..point_count {
                charge(budget, 1, "PRC 3D polyline point")?;
                points.push(reader.read_vec3()?);
            }
            PrcCurve3dData::PolyLine { points }
        }
        _ => return Ok(ReadOutcome::Unsupported),
    };
    Ok(ReadOutcome::Parsed(PrcCurve3d {
        interval,
        transform,
        data,
    }))
}

fn read_curve_2d(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
) -> Result<ReadOutcome<PrcCurve2d>, CodecError> {
    charge(budget, 1, "PRC 2D pcurve")?;
    let tag = reader.read_u32()?;
    match tag {
        PRC_TYPE_CRV_LINE | PRC_TYPE_CRV_CIRCLE | PRC_TYPE_CRV_NURBS | PRC_TYPE_CRV_POLY_LINE => {}
        _ => return Ok(ReadOutcome::Unsupported),
    }
    let interval = read_interval(reader, "2D pcurve interval")?;
    let data = match tag {
        PRC_TYPE_CRV_LINE => PrcCurve2dData::Line {
            origin: [reader.read_double()?, reader.read_double()?],
            direction: [reader.read_double()?, reader.read_double()?],
        },
        PRC_TYPE_CRV_CIRCLE => PrcCurve2dData::Circle {
            center: [reader.read_double()?, reader.read_double()?],
            x_axis: [reader.read_double()?, reader.read_double()?],
            y_axis: [reader.read_double()?, reader.read_double()?],
            radius: read_positive_double(reader, "2D circle radius")?,
        },
        PRC_TYPE_CRV_NURBS => {
            let is_rational = reader.read_bit()?;
            let degree = reader.read_u32()?;
            if degree > MAX_GEOM_NURBS_DEGREE {
                return Err(CodecError::Malformed(format!(
                    "PRC 2D NURBS curve degree {degree} exceeds {MAX_GEOM_NURBS_DEGREE}"
                )));
            }
            let pole_count =
                bounded_count(reader.read_u32()?, MAX_GEOM_NURBS_POLES, "NURBS 2D poles")?;
            let knots = read_knot_vector(reader, budget, degree, pole_count, "2D curve knots")?;
            let mut control_points = Vec::with_capacity(pole_count);
            let mut weights = is_rational.then(|| Vec::with_capacity(pole_count));
            for _ in 0..pole_count {
                charge(budget, 1, "PRC NURBS 2D pole")?;
                control_points.push([reader.read_double()?, reader.read_double()?]);
                if let Some(ws) = &mut weights {
                    ws.push(read_nonzero_double(reader, "NURBS 2D weight")?);
                }
            }
            PrcCurve2dData::Nurbs {
                degree,
                knots,
                control_points,
                weights,
            }
        }
        PRC_TYPE_CRV_POLY_LINE => {
            let point_count = bounded_count(
                reader.read_u32()?,
                MAX_GEOM_POLYLINE_POINTS,
                "2D polyline points",
            )?;
            if point_count < 2 {
                return Err(CodecError::Malformed(
                    "PRC 2D polyline must have at least 2 points".into(),
                ));
            }
            let mut points = Vec::with_capacity(point_count);
            for _ in 0..point_count {
                charge(budget, 1, "PRC 2D polyline point")?;
                points.push([reader.read_double()?, reader.read_double()?]);
            }
            PrcCurve2dData::PolyLine { points }
        }
        _ => return Ok(ReadOutcome::Unsupported),
    };
    Ok(ReadOutcome::Parsed(PrcCurve2d { interval, data }))
}

fn read_knot_vector(
    reader: &mut BitReader<'_>,
    budget: &WorkBudget,
    degree: u32,
    pole_count: usize,
    label: &str,
) -> Result<Vec<f64>, CodecError> {
    let degree_usize = usize::try_from(degree)
        .map_err(|_| CodecError::Malformed(format!("PRC {label} degree overflows usize")))?;
    let expected = pole_count
        .checked_add(degree_usize)
        .and_then(|v| v.checked_add(1))
        .ok_or_else(|| CodecError::Malformed(format!("PRC {label} count overflow")))?;
    let count = bounded_count(reader.read_u32()?, MAX_GEOM_NURBS_POLES, label)?;
    if count != expected {
        return Err(CodecError::Malformed(format!(
            "PRC {label} has {count} knots, expected {expected} (poles={pole_count}, degree={degree})"
        )));
    }
    let mut knots = Vec::with_capacity(count);
    for _ in 0..count {
        charge(budget, 1, "PRC NURBS knot")?;
        knots.push(reader.read_double()?);
    }
    Ok(knots)
}

fn validate_uv_domain(reader: &mut BitReader<'_>) -> Result<(), CodecError> {
    let u_min = reader.read_double()?;
    let u_max = reader.read_double()?;
    let v_min = reader.read_double()?;
    let v_max = reader.read_double()?;
    if u_max < u_min || v_max < v_min {
        return Err(CodecError::Malformed(
            "PRC UV domain endpoints must be non-decreasing".into(),
        ));
    }
    Ok(())
}

fn read_interval(reader: &mut BitReader<'_>, label: &str) -> Result<[f64; 2], CodecError> {
    let t0 = reader.read_double()?;
    let t1 = reader.read_double()?;
    if t1 < t0 {
        return Err(CodecError::Malformed(format!(
            "PRC {label} endpoints [{t0}, {t1}] must be non-decreasing"
        )));
    }
    Ok([t0, t1])
}

fn read_non_negative_double(reader: &mut BitReader<'_>, label: &str) -> Result<f64, CodecError> {
    let value = reader.read_double()?;
    if !value.is_finite() || value < 0.0 {
        return Err(CodecError::Malformed(format!(
            "PRC {label} value {value} must be finite and non-negative"
        )));
    }
    Ok(value)
}

fn read_positive_double(reader: &mut BitReader<'_>, label: &str) -> Result<f64, CodecError> {
    let value = reader.read_double()?;
    if !value.is_finite() || value <= 0.0 {
        return Err(CodecError::Malformed(format!(
            "PRC {label} value {value} must be finite and positive"
        )));
    }
    Ok(value)
}

fn read_nonzero_double(reader: &mut BitReader<'_>, label: &str) -> Result<f64, CodecError> {
    let value = reader.read_double()?;
    if !value.is_finite() || value == 0.0 {
        return Err(CodecError::Malformed(format!(
            "PRC {label} value {value} must be finite and nonzero"
        )));
    }
    Ok(value)
}

fn bounded_count(raw: u32, limit: usize, label: &str) -> Result<usize, CodecError> {
    let count = usize::try_from(raw)
        .map_err(|_| CodecError::Malformed(format!("PRC {label} count overflows usize")))?;
    if count > limit {
        return Err(CodecError::Malformed(format!(
            "PRC declares {count} {label}, exceeding {limit}"
        )));
    }
    Ok(count)
}

fn charge(budget: &WorkBudget, amount: usize, label: &str) -> Result<(), CodecError> {
    if budget.charge_by(amount) {
        Ok(())
    } else {
        Err(CodecError::Malformed(format!(
            "{label} exceeded geometry work budget"
        )))
    }
}

fn inc(value: usize) -> Result<usize, CodecError> {
    value
        .checked_add(1)
        .ok_or_else(|| CodecError::malformed("PRC geometry count overflow"))
}
