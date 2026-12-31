// SPDX-License-Identifier: Apache-2.0
//! Structured DXF table, block, and entity records parsed from group pairs.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

/// Common attributes shared by DXF entity records.
#[derive(Debug, Clone)]
pub(crate) struct EntityCommon {
    pub(crate) handle: Option<String>,
    pub(crate) layer: String,
    pub(crate) aci_color: Option<i64>,
    pub(crate) true_color: Option<i64>,
    pub(crate) ltype: Option<String>,
    pub(crate) lineweight: Option<i64>,
    pub(crate) paper_space: bool,
    pub(crate) invisible: bool,
}

impl Default for EntityCommon {
    fn default() -> Self {
        Self {
            handle: None,
            layer: "0".to_owned(),
            aci_color: None,
            true_color: None,
            ltype: None,
            lineweight: None,
            paper_space: false,
            invisible: false,
        }
    }
}

/// Parsed `TABLES` -> `LAYER` record.
#[derive(Debug, Clone)]
pub(crate) struct LayerRecord {
    pub(crate) name: String,
    pub(crate) flags: i64,
    pub(crate) aci_color: Option<i64>,
    pub(crate) true_color: Option<i64>,
    pub(crate) ltype: Option<String>,
    pub(crate) lineweight: Option<i64>,
}

impl LayerRecord {
    pub(crate) fn new() -> Self {
        Self {
            name: String::new(),
            flags: 0,
            aci_color: Some(7),
            true_color: None,
            ltype: None,
            lineweight: None,
        }
    }

    pub(crate) const fn is_frozen(&self) -> bool {
        (self.flags & 1) != 0
    }

    pub(crate) fn is_off(&self) -> bool {
        self.aci_color.is_some_and(|c| c < 0)
    }

    pub(crate) fn is_visible(&self) -> bool {
        !self.is_frozen() && !self.is_off()
    }
}

/// Parsed `TABLES` -> `LTYPE` record.
#[derive(Debug, Clone, Default)]
pub(crate) struct LtypeRecord {
    pub(crate) name: String,
    pub(crate) description: Option<String>,
    pub(crate) flags: i64,
    pub(crate) pattern_length: f64,
    pub(crate) dashes: Vec<f64>,
}

/// Parsed `BLOCKS` definition (`BLOCK` .. `ENDBLK`).
#[derive(Debug, Clone)]
pub(crate) struct BlockRecord {
    pub(crate) handle: Option<String>,
    pub(crate) name: String,
    pub(crate) base_point: [f64; 3],
    pub(crate) flags: i64,
    pub(crate) entities: Vec<DxfEntity>,
}

impl BlockRecord {
    pub(crate) fn new() -> Self {
        Self {
            handle: None,
            name: String::new(),
            base_point: [0.0, 0.0, 0.0],
            flags: 0,
            entities: Vec::new(),
        }
    }
}

/// One vertex in an `LWPOLYLINE` record.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct LwVertex {
    pub(crate) x: f64,
    pub(crate) y: f64,
    pub(crate) bulge: f64,
}

/// One `VERTEX` child inside a legacy `POLYLINE` .. `SEQEND` sequence.
#[derive(Debug, Clone, Copy)]
pub(crate) struct PolyVertex {
    pub(crate) pos: [f64; 3],
    pub(crate) bulge: f64,
    pub(crate) flags: i64,
    /// Polyface face indices (`71`, `72`, `73`, `74`); negative means invisible edge.
    pub(crate) face_indices: [i64; 4],
}

impl Default for PolyVertex {
    fn default() -> Self {
        Self {
            pos: [0.0, 0.0, 0.0],
            bulge: 0.0,
            flags: 0,
            face_indices: [0, 0, 0, 0],
        }
    }
}

/// Embedded ACIS/ASM payload kind carried by `3DSOLID`, `BODY`, `REGION`, and `SURFACE`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum AcisEntityKind {
    Solid3d,
    Body,
    Region,
    Surface,
}

impl AcisEntityKind {
    pub(crate) fn from_marker(name: &str) -> Option<Self> {
        match name {
            "3DSOLID" => Some(Self::Solid3d),
            "BODY" => Some(Self::Body),
            "REGION" => Some(Self::Region),
            "SURFACE" => Some(Self::Surface),
            _ => None,
        }
    }

    pub(crate) const fn label(self) -> &'static str {
        match self {
            Self::Solid3d => "3DSOLID",
            Self::Body => "BODY",
            Self::Region => "REGION",
            Self::Surface => "SURFACE",
        }
    }

    pub(crate) const fn is_region(self) -> bool {
        matches!(self, Self::Region)
    }
}

/// One `ACDSDATA` -> `ACDSRECORD` carrying an entity handle binding and optional
/// `ASM_Data` binary SAB byte stream.
#[derive(Debug, Clone, Default)]
pub(crate) struct AcdsRecord {
    pub(crate) schema_index: Option<i64>,
    pub(crate) entity_handle: Option<String>,
    pub(crate) asm_data: Vec<u8>,
    pub(crate) capped: bool,
}

/// One vertex inside a `HATCH` polyline boundary loop.
#[derive(Debug, Clone, Copy, Default)]
pub(crate) struct HatchPolylineVertex {
    pub(crate) point: [f64; 2],
    pub(crate) bulge: f64,
}

/// One edge segment inside a `HATCH` edge-loop boundary path.
#[derive(Debug, Clone)]
pub(crate) enum HatchEdge {
    Line {
        start: [f64; 2],
        end: [f64; 2],
    },
    CircularArc {
        center: [f64; 2],
        radius: f64,
        start_angle_deg: f64,
        end_angle_deg: f64,
        ccw: bool,
    },
    EllipticArc {
        center: [f64; 2],
        major_endpoint: [f64; 2],
        ratio: f64,
        start_angle_deg: f64,
        end_angle_deg: f64,
        ccw: bool,
    },
    Spline {
        degree: i64,
        rational: bool,
        periodic: bool,
        knots: Vec<f64>,
        control_points: Vec<[f64; 2]>,
        weights: Vec<f64>,
        fit_points: Vec<[f64; 2]>,
    },
}

/// Geometry representation of one `HATCH` boundary path loop.
#[derive(Debug, Clone)]
pub(crate) enum HatchPathKind {
    Polyline {
        closed: bool,
        vertices: Vec<HatchPolylineVertex>,
    },
    Edges(Vec<HatchEdge>),
}

/// One boundary loop inside a `HATCH` entity.
#[derive(Debug, Clone)]
pub(crate) struct HatchPath {
    pub(crate) flags: i64,
    pub(crate) kind: HatchPathKind,
}

/// Structured DXF entity record parsed inside `ENTITIES` or `BLOCKS`.
#[derive(Debug, Clone)]
pub(crate) enum DxfEntity {
    Line {
        common: EntityCommon,
        start: [f64; 3],
        end: [f64; 3],
    },
    Point {
        common: EntityCommon,
        pos: [f64; 3],
    },
    Ray {
        common: EntityCommon,
        origin: [f64; 3],
        direction: [f64; 3],
    },
    Xline {
        common: EntityCommon,
        origin: [f64; 3],
        direction: [f64; 3],
    },
    Circle {
        common: EntityCommon,
        center: [f64; 3],
        radius: f64,
        extrusion: [f64; 3],
    },
    Arc {
        common: EntityCommon,
        center: [f64; 3],
        radius: f64,
        start_angle_deg: f64,
        end_angle_deg: f64,
        extrusion: [f64; 3],
    },
    Ellipse {
        common: EntityCommon,
        center: [f64; 3],
        major_axis: [f64; 3],
        ratio: f64,
        start_param: f64,
        end_param: f64,
        extrusion: [f64; 3],
    },
    LwPolyline {
        common: EntityCommon,
        elevation: f64,
        flags: i64,
        extrusion: [f64; 3],
        vertices: Vec<LwVertex>,
    },
    Polyline {
        common: EntityCommon,
        flags: i64,
        elevation: f64,
        mesh_m: usize,
        mesh_n: usize,
        extrusion: [f64; 3],
        vertices: Vec<PolyVertex>,
    },
    Spline {
        common: EntityCommon,
        flags: i64,
        degree: i64,
        knots: Vec<f64>,
        control_points: Vec<[f64; 3]>,
        weights: Vec<f64>,
        fit_points: Vec<[f64; 3]>,
    },
    Hatch {
        common: EntityCommon,
        elevation: f64,
        extrusion: [f64; 3],
        pattern_name: Option<String>,
        solid_fill: bool,
        paths: Vec<HatchPath>,
    },
    Dimension {
        common: EntityCommon,
        block_name: Option<String>,
        dim_style: Option<String>,
        dim_overrides: Option<crate::dimstyle::DimStyleOverrides>,
        dim_type: i64,
        override_text: String,
        measurement: Option<f64>,
        def_pt: [f64; 3],
        text_midpt: [f64; 3],
        pt13: [f64; 3],
        pt14: [f64; 3],
        pt15: [f64; 3],
        pt16: [f64; 3],
        rotation_deg: f64,
        text_rotation_deg: f64,
        extrusion: [f64; 3],
    },
    Tolerance {
        common: EntityCommon,
        dim_style: Option<String>,
        ins_pt: [f64; 3],
        text: String,
        x_axis_dir: Option<[f64; 3]>,
        extrusion: [f64; 3],
    },
    MultiLeader {
        common: EntityCommon,
        data: crate::mleader::MleaderData,
    },
    Viewport {
        common: EntityCommon,
        data: crate::viewport::ViewportData,
    },
    Leader {
        common: EntityCommon,
        dim_style: Option<String>,
        arrowhead_on: bool,
        path_type: i64,
        creation_flag: i64,
        vertices: Vec<[f64; 3]>,
        extrusion: [f64; 3],
    },
    Face3d {
        common: EntityCommon,
        corners: [[f64; 3]; 4],
        invis_flags: i64,
    },
    SolidTrace {
        common: EntityCommon,
        corners: [[f64; 2]; 4],
        elevation: f64,
        extrusion: [f64; 3],
        is_trace: bool,
    },
    Text {
        common: EntityCommon,
        ins_pt: [f64; 2],
        align_pt: Option<[f64; 2]>,
        elevation: f64,
        height: f64,
        rotation_deg: f64,
        text: String,
        horiz_align: i64,
        vert_align: i64,
        extrusion: [f64; 3],
    },
    Mtext {
        common: EntityCommon,
        ins_pt: [f64; 3],
        text_height: f64,
        text: String,
        x_axis_dir: Option<[f64; 3]>,
        rotation_deg: Option<f64>,
        extrusion: [f64; 3],
    },
    Insert {
        common: EntityCommon,
        block_name: String,
        ins_pt: [f64; 3],
        scale: [f64; 3],
        rotation_deg: f64,
        extrusion: [f64; 3],
        cols: u16,
        rows: u16,
        col_spacing: f64,
        row_spacing: f64,
    },
    /// ACIS/ASM solid-body entity decoded through `cadmpeg-asm`.
    Acis {
        common: EntityCommon,
        kind: AcisEntityKind,
        sat_bytes: Vec<u8>,
        history_handle: Option<String>,
    },
}

/// Returns `true` for DXF entity markers that carry ACIS/ASM payloads.
pub(crate) fn is_acis_entity(name: &str) -> bool {
    AcisEntityKind::from_marker(name).is_some()
}

/// Returns `true` for DXF entity markers lowered by this decoder.
pub(crate) fn is_supported_entity(name: &str) -> bool {
    matches!(
        name,
        "LINE"
            | "POINT"
            | "RAY"
            | "XLINE"
            | "CIRCLE"
            | "ARC"
            | "ELLIPSE"
            | "LWPOLYLINE"
            | "POLYLINE"
            | "SPLINE"
            | "HATCH"
            | "DIMENSION"
            | "TOLERANCE"
            | "LEADER"
            | "MULTILEADER"
            | "VIEWPORT"
            | "3DFACE"
            | "SOLID"
            | "TRACE"
            | "TEXT"
            | "MTEXT"
            | "INSERT"
    )
}
