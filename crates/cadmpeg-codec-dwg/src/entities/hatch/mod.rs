// SPDX-License-Identifier: Apache-2.0
//! `HATCH` (`0x4E`) and `MPOLYGON` boundary paths, patterns, and gradients.

pub(crate) mod map;
pub(crate) mod parse;

use crate::bits::DwgColor;

/// Gradient fill color stop on a `HATCH` or `MPOLYGON` (R2004+).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HatchGradientColor {
    pub(crate) shift_value: f64,
    pub(crate) color: DwgColor,
}

/// Gradient fill definition on a `HATCH` or `MPOLYGON` (R2004+).
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HatchGradient {
    pub(crate) is_gradient_fill: bool,
    pub(crate) angle: f64,
    pub(crate) shift: f64,
    pub(crate) single_color: bool,
    pub(crate) tint: f64,
    pub(crate) colors: Vec<HatchGradientColor>,
    pub(crate) name: String,
}

/// One hatch pattern definition line.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HatchDefLine {
    pub(crate) angle: f64,
    pub(crate) base_point: [f64; 2],
    pub(crate) offset: [f64; 2],
    pub(crate) dashes: Vec<f64>,
}

/// One edge segment in a non-polyline `HATCH` boundary path.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HatchEdge {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    CircularArc {
        center: [f64; 2],
        radius: f64,
        start_angle: f64,
        end_angle: f64,
        ccw: bool,
    },
    EllipticalArc {
        center: [f64; 2],
        major_endpoint: [f64; 2],
        minor_major_ratio: f64,
        start_param: f64,
        end_param: f64,
        ccw: bool,
    },
    Spline {
        degree: u32,
        rational: bool,
        periodic: bool,
        knots: Vec<f64>,
        ctrl_pts: Vec<[f64; 2]>,
        weights: Option<Vec<f64>>,
        fit_pts: Vec<[f64; 2]>,
        start_tangent: Option<[f64; 2]>,
        end_tangent: Option<[f64; 2]>,
    },
}

/// One vertex in a polyline hatch or `MPOLYGON` boundary loop.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct HatchPolylineVertex {
    pub(crate) point: [f64; 2],
    pub(crate) bulge: f64,
}

/// One boundary path of a `HATCH` entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum HatchPathKind {
    Edges(Vec<HatchEdge>),
    Polyline {
        has_bulges: bool,
        closed: bool,
        vertices: Vec<HatchPolylineVertex>,
    },
}

/// Complete boundary path record on a `HATCH` entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HatchPath {
    pub(crate) flags: u32,
    pub(crate) kind: HatchPathKind,
    pub(crate) boundary_handles: Vec<u64>,
}

/// Parsed `HATCH` (`0x4E`) entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct HatchEntity {
    pub(crate) gradient: Option<HatchGradient>,
    pub(crate) elevation: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) name: String,
    pub(crate) is_solid_fill: bool,
    pub(crate) is_associative: bool,
    pub(crate) paths: Vec<HatchPath>,
    pub(crate) style: u16,
    pub(crate) pattern_type: u16,
    pub(crate) angle: f64,
    pub(crate) scale_spacing: f64,
    pub(crate) double_flag: bool,
    pub(crate) def_lines: Vec<HatchDefLine>,
    pub(crate) pixel_size: Option<f64>,
    pub(crate) seeds: Vec<[f64; 2]>,
}

/// One polyline loop on an `MPOLYGON` entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MPolygonLoop {
    pub(crate) closed: bool,
    pub(crate) has_bulges: bool,
    pub(crate) vertices: Vec<HatchPolylineVertex>,
}

/// Parsed `MPOLYGON` entity.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct MPolygonEntity {
    pub(crate) class_version: u16,
    pub(crate) gradient: Option<HatchGradient>,
    pub(crate) elevation: f64,
    pub(crate) extrusion: [f64; 3],
    pub(crate) name: String,
    pub(crate) is_solid_fill: bool,
    pub(crate) loops: Vec<MPolygonLoop>,
    pub(crate) pattern_type: u16,
    pub(crate) angle: f64,
    pub(crate) scale_spacing: f64,
    pub(crate) double_flag: bool,
    pub(crate) def_lines: Vec<HatchDefLine>,
    pub(crate) pattern_color: DwgColor,
    pub(crate) offset_vector: [f64; 2],
    pub(crate) degenerate_loops: Vec<MPolygonLoop>,
}
