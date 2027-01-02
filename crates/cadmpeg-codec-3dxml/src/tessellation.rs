// SPDX-License-Identifier: Apache-2.0
//! Clean-room parser and `CADIR` lowerer for `3DXML` 4.x `<XMLRepresentation>`
//! tessellated `.3DRep` payloads (`BagRepType`, `PolygonalRepType`,
//! `<VertexBuffer>`, `<Faces>`, `<PolygonalLOD>`, `<Edges>/<Polyline>`, and
//! `<SurfaceAttributes>` / `<LineAttributes>`).

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_ir::tessellation::{fan_indices, strip_indices, StripSwap};
use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::brep::wire_body::WireBodyIds;
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, CurveId, EdgeId, PointId, ProductDefinitionId,
    RegionId, ShellId, TessellationId, VertexId,
};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    FinitePoint2, FinitePoint3, FiniteReal, FiniteVector3, ParameterInterval,
};
use cadmpeg_ir::tessellation::{
    Meshed, ShadedVertex, Tessellation, TessellationMesh, TessellationTriangleGroup,
    TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::{Color, Edge, EdgeCarrier, EdgeEnds, Point, Vertex};
use cadmpeg_ir::CadIr;
use roxmltree::Node;

use crate::loss::ThreeDxmlLossCode;
use crate::materials::ResolvedMaterialSpec;
use crate::xml::{self, ColorParse, RgbaColor, WidthParse};

// resource-cap: MAX_REP_TREE_NODES = 4
const MAX_REP_TREE_NODES: usize = 65_536;

// resource-cap: MAX_REP_TREE_DEPTH = 1
const MAX_REP_TREE_DEPTH: usize = 128;

// resource-cap: MAX_VERTICES_PER_REP = 4
const MAX_VERTICES_PER_REP: usize = 2_000_000;

// resource-cap: MAX_TRIANGLES_PER_REP = 4
const MAX_TRIANGLES_PER_REP: usize = 4_000_000;

// resource-cap: MAX_POLYLINES_PER_REP = 4
const MAX_POLYLINES_PER_REP: usize = 65_536;

// resource-cap: MAX_XML_REPS = 4
const MAX_XML_REPS: usize = 16_384;

const XML_REP_ROOT_TAG: &str = "XMLRepresentation";
const BAG_REP_TYPE: &str = "BagRepType";
const POLYGONAL_REP_TYPE: &str = "PolygonalRepType";

#[derive(Debug, Clone)]
pub(crate) struct ParsedFaceGroup {
    pub(crate) source_id: String,
    pub(crate) triangles: Vec<u32>,
    pub(crate) color: Option<RgbaColor>,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedMesh {
    pub(crate) name: Option<String>,
    pub(crate) rep_color: Option<RgbaColor>,
    pub(crate) positions: Vec<FinitePoint3>,
    pub(crate) normals: Option<Vec<FiniteVector3>>,
    pub(crate) uvs: Option<Vec<FinitePoint2>>,
    pub(crate) uv_addressing: TextureCoordinateAddressing,
    pub(crate) triangles: Vec<[u32; 3]>,
    pub(crate) face_groups: Vec<ParsedFaceGroup>,
    pub(crate) has_face_colors: bool,
    pub(crate) accuracy: Option<f64>,
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedPolyline {
    pub(crate) name: Option<String>,
    pub(crate) color: Option<RgbaColor>,
    pub(crate) width: Option<f64>,
    pub(crate) points: Vec<FinitePoint3>,
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ParsedXmlRep {
    pub(crate) meshes: Vec<ParsedMesh>,
    pub(crate) polylines: Vec<ParsedPolyline>,
    pub(crate) had_errors: bool,
}

#[derive(Debug, Default)]
pub(crate) struct AppearanceCache {
    by_key: BTreeMap<String, AppearanceId>,
    /// Whether a colour lost a stored alpha outside the unit interval.
    pub(crate) alpha_refused: bool,
}

impl AppearanceCache {
    pub(crate) fn ensure_color(
        &mut self,
        ir: &mut CadIr,
        ctx: &DecodeContext<'_>,
        schema: &str,
        color: RgbaColor,
        name: Option<&str>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let Some((ir_color, refused)) = rgba_to_ir_color(color) else {
            return Ok(None);
        };
        self.alpha_refused |= refused;
        let key = format!(
            "color|{schema}|{:016x}|{:016x}|{:016x}|{:016x}|{}",
            color.r.to_bits(),
            color.g.to_bits(),
            color.b.to_bits(),
            color.a.to_bits(),
            name.unwrap_or("")
        );
        if let Some(existing) = self.by_key.get(&key) {
            return Ok(Some(existing.clone()));
        }
        let ordinal = self.by_key.len();
        let id = AppearanceId::mint(format!("3dxml:model:appearance#a{ordinal}"))
            .map_err(|err| CodecError::malformed(format!("invalid appearance id: {err}")))?;
        let mut app = Appearance::of_color(id.clone(), schema, ir_color);
        app.name = name.map(str::to_owned);
        ctx.charge_entities(1, "3DXML appearance")?;
        ir.model.appearances.push(app);
        self.by_key.insert(key, id.clone());
        Ok(Some(id))
    }

    pub(crate) fn ensure_line_style(
        &mut self,
        ir: &mut CadIr,
        ctx: &DecodeContext<'_>,
        schema: &str,
        color: Option<RgbaColor>,
        width: Option<f64>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        let ir_color = color.and_then(rgba_to_ir_color).map(|(ir_color, refused)| {
            self.alpha_refused |= refused;
            ir_color
        });
        let ir_width = width.and_then(FiniteReal::new);
        if ir_color.is_none() && ir_width.is_none() {
            return Ok(None);
        }
        let color_key = match color {
            Some(c) => format!(
                "{:016x}|{:016x}|{:016x}|{:016x}",
                c.r.to_bits(),
                c.g.to_bits(),
                c.b.to_bits(),
                c.a.to_bits()
            ),
            None => "none".to_owned(),
        };
        let width_key = match width {
            Some(w) => format!("{:016x}", w.to_bits()),
            None => "none".to_owned(),
        };
        let key = format!("line|{schema}|{color_key}|{width_key}");
        if let Some(existing) = self.by_key.get(&key) {
            return Ok(Some(existing.clone()));
        }
        let ordinal = self.by_key.len();
        let id = AppearanceId::mint(format!("3dxml:model:appearance#a{ordinal}"))
            .map_err(|err| CodecError::malformed(format!("invalid appearance id: {err}")))?;
        let mut app = match ir_color {
            Some(c) => Appearance::of_color(id.clone(), schema, c),
            None => {
                let mut bare = Appearance::new(id.clone());
                bare.schema = Some(schema.to_owned());
                bare
            }
        };
        if let Some(w) = ir_width {
            app.properties
                .insert(cadmpeg_core::nonblank_const!("line_width"), w);
        }
        ctx.charge_entities(1, "3DXML line appearance")?;
        ir.model.appearances.push(app);
        self.by_key.insert(key, id.clone());
        Ok(Some(id))
    }

    pub(crate) fn ensure_material(
        &mut self,
        ir: &mut CadIr,
        ctx: &DecodeContext<'_>,
        schema: &str,
        mat_key: &str,
        name: Option<&str>,
        spec: &ResolvedMaterialSpec,
    ) -> Result<AppearanceId, CodecError> {
        let ir_color = spec
            .color
            .and_then(rgba_to_ir_color)
            .map(|(ir_color, refused)| {
                self.alpha_refused |= refused;
                ir_color
            });
        let props_key = spec
            .properties
            .iter()
            .map(|(k, v)| format!("{k}={:016x}", v.get().to_bits()))
            .collect::<Vec<_>>()
            .join(",");
        let tex_key = spec
            .textures
            .iter()
            .map(|t| format!("{}@{}", t.slot, t.paths.join("/")))
            .collect::<Vec<_>>()
            .join(",");
        let key = match spec.color {
            Some(c) => format!(
                "mat|{schema}|{mat_key}|{:016x}|{:016x}|{:016x}|{:016x}|{}|{props_key}|{tex_key}",
                c.r.to_bits(),
                c.g.to_bits(),
                c.b.to_bits(),
                c.a.to_bits(),
                name.unwrap_or("")
            ),
            None => format!(
                "mat|{schema}|{mat_key}|none|{}|{props_key}|{tex_key}",
                name.unwrap_or("")
            ),
        };
        if let Some(existing) = self.by_key.get(&key) {
            return Ok(existing.clone());
        }
        let ordinal = self.by_key.len();
        let id = AppearanceId::mint(format!("3dxml:model:appearance#a{ordinal}"))
            .map_err(|err| CodecError::malformed(format!("invalid appearance id: {err}")))?;
        let mut app = match ir_color {
            Some(c) => Appearance::of_color(id.clone(), schema, c),
            None => {
                let mut bare = Appearance::new(id.clone());
                bare.schema = Some(schema.to_owned());
                bare
            }
        };
        app.name = name.map(str::to_owned);
        app.properties.clone_from(&spec.properties);
        app.textures.clone_from(&spec.textures);
        ctx.charge_entities(1, "3DXML material appearance")?;
        ir.model.appearances.push(app);
        self.by_key.insert(key, id.clone());
        Ok(id)
    }
}

/// The colour, and whether its alpha is refused.
pub(crate) fn rgba_to_ir_color(color: RgbaColor) -> Option<(Color, bool)> {
    Color::with_alpha_or_opaque(color.r, color.g, color.b, color.a)
}

/// Parses an `<XMLRepresentation>` `.3DRep` UTF-8 XML payload into clean-room
/// intermediate meshes and wireframe polylines.
pub(crate) fn parse_xml_rep_bytes(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ParsedXmlRep>, CodecError> {
    let Ok(text) = std::str::from_utf8(bytes) else {
        losses.push(
            ThreeDxmlLossCode::TessellationInvalid
                .note(format!("`{label}` is not valid UTF-8 XML tessellation")),
        );
        return Ok(None);
    };
    parse_xml_rep_str(ctx, text, label, losses)
}

pub(crate) fn parse_xml_rep_str(
    ctx: &DecodeContext<'_>,
    raw_text: &str,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<ParsedXmlRep>, CodecError> {
    #[derive(Clone, Copy)]
    struct Frame<'a, 'input> {
        node: Node<'a, 'input>,
        depth: usize,
        inherited_surface: Option<RgbaColor>,
        inherited_line: Option<RgbaColor>,
        inherited_line_width: Option<f64>,
    }

    let text = raw_text.strip_prefix('\u{feff}').unwrap_or(raw_text);
    let doc = match ctx.parse_xml(text, "3DXML XMLRepresentation") {
        Ok(doc) => doc,
        Err(error @ (CodecError::ResourceLimit(_) | CodecError::Io(_))) => return Err(error),
        Err(error) => {
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` XML representation could not be parsed: {error}"
            )));
            return Ok(None);
        }
    };

    let root = doc.root_element();
    let root_tag = root.tag_name().name();
    if root_tag != XML_REP_ROOT_TAG && !matches!(root_tag, "Root" | "BagRep" | "Rep") {
        losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
            "`{label}` root element `<{root_tag}>` is not `<XMLRepresentation>`"
        )));
        return Ok(None);
    }

    let mut out = ParsedXmlRep::default();
    let mut visited: usize = 0;

    let mut stack = vec![Frame {
        node: root,
        depth: 0,
        inherited_surface: None,
        inherited_line: None,
        inherited_line_width: None,
    }];

    while let Some(frame) = stack.pop() {
        let Some(next_visited) = visited.checked_add(1) else {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` representation node traversal counter overflowed"
            )));
            break;
        };
        if next_visited > MAX_REP_TREE_NODES {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` exceeded maximum representation node limit"
            )));
            break;
        }
        visited = next_visited;

        let node = frame.node;
        let tag = node.tag_name().name();
        let xsi_type = xml::attr_xsi_type(node);

        let mut surface_color = frame.inherited_surface;
        let mut line_color = frame.inherited_line;
        let mut line_width = frame.inherited_line_width;
        for child in node.children().filter(Node::is_element) {
            match child.tag_name().name() {
                "SurfaceAttributes" => match xml::parse_surface_color(child) {
                    ColorParse::Color(c) => surface_color = Some(c),
                    ColorParse::Invalid => {
                        out.had_errors = true;
                        losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                            "`{label}` contains an invalid `<SurfaceAttributes>` color"
                        )));
                    }
                    ColorParse::Absent => {}
                },
                "LineAttributes" => {
                    read_line_width(child, label, &mut line_width, &mut out, losses);
                    match xml::parse_line_color(child) {
                        ColorParse::Color(c) => line_color = Some(c),
                        ColorParse::Invalid => {
                            out.had_errors = true;
                            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                                "`{label}` contains an invalid `<LineAttributes>` color"
                            )));
                        }
                        ColorParse::Absent => {}
                    }
                }
                _ => {}
            }
        }

        if is_polygonal_rep(tag, xsi_type.as_deref()) {
            if out.meshes.len() >= MAX_XML_REPS {
                out.had_errors = true;
                losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                    "`{label}` exceeded maximum polygonal representation count"
                )));
                continue;
            }
            parse_polygonal_rep(
                node,
                label,
                surface_color,
                (line_color, line_width),
                &mut out,
                losses,
            );
            continue;
        }

        if tag == "Edges" {
            parse_edges_element(node, label, line_color, line_width, &mut out, losses);
            continue;
        }

        if tag == "Polyline" {
            parse_polyline_element(node, label, line_color, line_width, &mut out, losses);
            continue;
        }

        let descend = tag == XML_REP_ROOT_TAG
            || tag == "Root"
            || tag == "BagRep"
            || is_bag_rep(tag, xsi_type.as_deref());
        if descend {
            let Some(next_depth) = frame.depth.checked_add(1) else {
                out.had_errors = true;
                losses.push(
                    ThreeDxmlLossCode::TessellationInvalid
                        .note(format!("`{label}` representation nesting depth overflowed")),
                );
                continue;
            };
            if next_depth > MAX_REP_TREE_DEPTH {
                out.had_errors = true;
                losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                    "`{label}` exceeded maximum representation nesting depth"
                )));
                continue;
            }
            let mut children: Vec<Node<'_, '_>> =
                node.children().filter(Node::is_element).collect();
            children.reverse();
            for child in children {
                let child_tag = child.tag_name().name();
                if matches!(child_tag, "SurfaceAttributes" | "LineAttributes") {
                    continue;
                }
                stack.push(Frame {
                    node: child,
                    depth: next_depth,
                    inherited_surface: surface_color,
                    inherited_line: line_color,
                    inherited_line_width: line_width,
                });
            }
        }
    }

    Ok(Some(out))
}

fn is_bag_rep(tag: &str, xsi_type: Option<&str>) -> bool {
    tag == "BagRep"
        || xsi_type.is_some_and(|t| {
            local_type_name(t).eq_ignore_ascii_case(BAG_REP_TYPE)
                || local_type_name(t).eq_ignore_ascii_case("BagRep")
        })
}

fn is_polygonal_rep(tag: &str, xsi_type: Option<&str>) -> bool {
    tag == "PolygonalRep"
        || xsi_type.is_some_and(|t| {
            local_type_name(t).eq_ignore_ascii_case(POLYGONAL_REP_TYPE)
                || local_type_name(t).eq_ignore_ascii_case("PolygonalRep")
        })
}

fn local_type_name(xsi_type: &str) -> &str {
    xsi_type.rsplit(':').next().unwrap_or(xsi_type).trim()
}

struct VertexBufferData {
    positions: Vec<FinitePoint3>,
    normals: Option<Vec<FiniteVector3>>,
    uvs: Option<Vec<FinitePoint2>>,
    valid: bool,
}

fn parse_polygonal_rep(
    rep_node: Node<'_, '_>,
    label: &str,
    rep_surface_color: Option<RgbaColor>,
    rep_line_style: (Option<RgbaColor>, Option<f64>),
    out: &mut ParsedXmlRep,
    losses: &mut Vec<LossNote>,
) {
    let (rep_line_color, rep_line_width) = rep_line_style;
    let rep_name =
        xml::attr_non_empty(rep_node, "name").or_else(|| xml::attr_non_empty(rep_node, "id"));
    let mut parent_vb: Option<Node<'_, '_>> = None;
    let mut primary_faces_nodes: Vec<Node<'_, '_>> = Vec::new();
    let mut lod_nodes: Vec<Node<'_, '_>> = Vec::new();
    let mut accuracy = xml::attr_non_empty(rep_node, "accuracy")
        .and_then(|s| s.parse::<f64>().ok())
        .filter(|v| v.is_finite() && *v > 0.0);

    for child in rep_node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "VertexBuffer" => parent_vb = Some(child),
            "Faces" => primary_faces_nodes.push(child),
            "PolygonalLOD" => lod_nodes.push(child),
            "Edges" => {
                parse_edges_element(child, label, rep_line_color, rep_line_width, out, losses);
            }
            "Polyline" => {
                parse_polyline_element(child, label, rep_line_color, rep_line_width, out, losses);
            }
            _ => {}
        }
    }

    // Parse primary <Faces> first when present.
    if !primary_faces_nodes.is_empty() {
        let Some(vb_node) = parent_vb else {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` has `<Faces>` without a `<VertexBuffer>`"
            )));
            return;
        };
        let vb = parse_vertex_buffer(vb_node, label, out, losses);
        if !vb.valid {
            return;
        }
        let mut faces_acc = FacesAccum {
            triangles: Vec::new(),
            face_groups: Vec::new(),
            has_face_colors: false,
            out,
            losses,
        };
        let mut faces_color = rep_surface_color;
        for faces_node in &primary_faces_nodes {
            faces_color = parse_faces_container(
                *faces_node,
                label,
                vb.positions.len(),
                faces_color,
                &mut faces_acc,
            );
        }
        let FacesAccum {
            triangles,
            face_groups,
            has_face_colors,
            out,
            losses,
        } = faces_acc;
        if !triangles.is_empty() {
            if !lod_nodes.is_empty() {
                losses.push(ThreeDxmlLossCode::TessellationLodOmitted.note(format!(
                    "`{label}` preferred primary `<Faces>` and omitted {} coarser `<PolygonalLOD>` level(s)",
                    lod_nodes.len()
                )));
            }
            let (uvs, uv_addressing) = resolve_uv_addressing(
                vb.uvs,
                vb.positions.len(),
                triangles.len(),
                label,
                out,
                losses,
            );
            out.meshes.push(ParsedMesh {
                name: rep_name,
                rep_color: faces_color,
                positions: vb.positions,
                normals: vb.normals,
                uvs,
                uv_addressing,
                triangles,
                face_groups,
                has_face_colors,
                accuracy,
            });
            return;
        }
    }

    // No usable primary <Faces>: select finest <PolygonalLOD>.
    if lod_nodes.is_empty() {
        return;
    }

    let selected_idx = select_finest_lod(&lod_nodes);
    let Some(&selected_lod) = lod_nodes.get(selected_idx) else {
        return;
    };
    if let Some(omitted) = lod_nodes.len().checked_sub(1) {
        if omitted > 0 {
            losses.push(ThreeDxmlLossCode::TessellationLodOmitted.note(format!(
                "`{label}` selected finest `<PolygonalLOD>` level and omitted {omitted} coarser LOD level(s)"
            )));
        }
    }
    if accuracy.is_none() {
        accuracy = xml::attr_non_empty(selected_lod, "accuracy")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0);
    }

    let lod_vb = selected_lod
        .children()
        .find(|child| child.is_element() && child.tag_name().name() == "VertexBuffer")
        .or(parent_vb);
    let Some(vb_node) = lod_vb else {
        out.had_errors = true;
        losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
            "`{label}` selected `<PolygonalLOD>` without a `<VertexBuffer>`"
        )));
        return;
    };
    let vb = parse_vertex_buffer(vb_node, label, out, losses);
    if !vb.valid {
        return;
    }

    let mut lod_color = rep_surface_color;
    let mut found_faces_container = false;
    let mut lod_acc = FacesAccum {
        triangles: Vec::new(),
        face_groups: Vec::new(),
        has_face_colors: false,
        out,
        losses,
    };

    for child in selected_lod.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "SurfaceAttributes" => match xml::parse_surface_color(child) {
                ColorParse::Color(c) => lod_color = Some(c),
                ColorParse::Invalid => {
                    lod_acc.out.had_errors = true;
                    lod_acc
                        .losses
                        .push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                        "`{label}` contains an invalid `<PolygonalLOD>` `<SurfaceAttributes>` color"
                    )));
                }
                ColorParse::Absent => {}
            },
            "Faces" => {
                found_faces_container = true;
                lod_color = parse_faces_container(
                    child,
                    label,
                    vb.positions.len(),
                    lod_color,
                    &mut lod_acc,
                );
            }
            "Edges" => {
                parse_edges_element(
                    child,
                    label,
                    rep_line_color,
                    rep_line_width,
                    lod_acc.out,
                    lod_acc.losses,
                );
            }
            "Polyline" => {
                parse_polyline_element(
                    child,
                    label,
                    rep_line_color,
                    rep_line_width,
                    lod_acc.out,
                    lod_acc.losses,
                );
            }
            _ => {}
        }
    }

    if !found_faces_container {
        parse_face_children(selected_lod, label, vb.positions.len(), &mut lod_acc);
    }

    let FacesAccum {
        triangles,
        face_groups,
        has_face_colors,
        out,
        losses,
    } = lod_acc;
    if !triangles.is_empty() {
        let (uvs, uv_addressing) = resolve_uv_addressing(
            vb.uvs,
            vb.positions.len(),
            triangles.len(),
            label,
            out,
            losses,
        );
        out.meshes.push(ParsedMesh {
            name: rep_name,
            rep_color: lod_color,
            positions: vb.positions,
            normals: vb.normals,
            uvs,
            uv_addressing,
            triangles,
            face_groups,
            has_face_colors,
            accuracy,
        });
    }
}

fn select_finest_lod(lod_nodes: &[Node<'_, '_>]) -> usize {
    let mut best_idx = 0_usize;
    let mut best_acc: Option<f64> = None;
    for (idx, node) in lod_nodes.iter().enumerate() {
        let acc = xml::attr_non_empty(*node, "accuracy")
            .and_then(|s| s.parse::<f64>().ok())
            .filter(|v| v.is_finite() && *v > 0.0);
        let better = match (best_acc, acc) {
            (None, Some(_)) => true,
            (Some(curr), Some(candidate)) => candidate < curr,
            _ => false,
        };
        if better {
            best_idx = idx;
            best_acc = acc;
        }
    }
    best_idx
}

fn parse_vertex_buffer(
    vb_node: Node<'_, '_>,
    label: &str,
    out: &mut ParsedXmlRep,
    losses: &mut Vec<LossNote>,
) -> VertexBufferData {
    let mut positions: Vec<FinitePoint3> = Vec::new();
    let mut normals: Option<Vec<FiniteVector3>> = None;
    let mut uvs: Option<Vec<FinitePoint2>> = None;
    let mut valid_positions = false;

    for child in vb_node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Positions" => {
                if let Some(parsed) = parse_positions(child, label, out, losses) {
                    positions = parsed;
                    valid_positions = true;
                } else {
                    return VertexBufferData {
                        positions: Vec::new(),
                        normals: None,
                        uvs: None,
                        valid: false,
                    };
                }
            }
            "Normals" => {
                normals = parse_normals(child, label, out, losses);
            }
            "TextureCoordinates" => {
                let dim = xml::attr_non_empty(child, "dimension");
                if dim.as_deref().is_none_or(|d| d == "2") {
                    if uvs.is_none() {
                        uvs = parse_uvs_2d(child, label, out, losses);
                    }
                } else {
                    losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                        "`{label}` ignored `<TextureCoordinates>` with unsupported dimension `{}`",
                        dim.as_deref().unwrap_or("")
                    )));
                }
            }
            _ => {}
        }
    }

    if !valid_positions {
        return VertexBufferData {
            positions: Vec::new(),
            normals: None,
            uvs: None,
            valid: false,
        };
    }

    if let Some(ref norm_vec) = normals {
        if norm_vec.len() != positions.len() {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Normals>` count ({}) does not match `<Positions>` count ({}); dropped normals",
                norm_vec.len(),
                positions.len()
            )));
            normals = None;
        }
    }

    let valid = !positions.is_empty();
    VertexBufferData {
        positions,
        normals,
        uvs,
        valid,
    }
}

fn resolve_uv_addressing(
    uvs: Option<Vec<FinitePoint2>>,
    vertex_count: usize,
    triangle_count: usize,
    label: &str,
    out: &mut ParsedXmlRep,
    losses: &mut Vec<LossNote>,
) -> (Option<Vec<FinitePoint2>>, TextureCoordinateAddressing) {
    let Some(uv_vec) = uvs else {
        return (None, TextureCoordinateAddressing::Vertex);
    };
    if uv_vec.len() == vertex_count {
        return (Some(uv_vec), TextureCoordinateAddressing::Vertex);
    }
    if triangle_count.checked_mul(3) == Some(uv_vec.len()) {
        return (Some(uv_vec), TextureCoordinateAddressing::Corner);
    }
    out.had_errors = true;
    losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
        "`{label}` `<TextureCoordinates>` count ({}) does not match `<Positions>` count ({vertex_count}) or triangle corners ({}); dropped UVs",
        uv_vec.len(),
        triangle_count.checked_mul(3).unwrap_or(0)
    )));
    (None, TextureCoordinateAddressing::Vertex)
}

fn parse_positions(
    node: Node<'_, '_>,
    label: &str,
    out: &mut ParsedXmlRep,
    losses: &mut Vec<LossNote>,
) -> Option<Vec<FinitePoint3>> {
    let text = node.text()?;
    let mut values = Vec::new();
    let max_scalars = MAX_VERTICES_PER_REP.checked_mul(3)?;
    for token in split_scalar_tokens(text) {
        if values.len() >= max_scalars {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Positions>` exceeded maximum vertex limit"
            )));
            return None;
        }
        let Ok(val) = token.parse::<f64>() else {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Positions>` contains non-numeric coordinate `{token}`"
            )));
            return None;
        };
        if !val.is_finite() {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Positions>` contains non-finite coordinate `{token}`"
            )));
            return None;
        }
        values.push(val);
    }

    if !values.len().is_multiple_of(3) {
        out.had_errors = true;
        losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
            "`{label}` `<Positions>` scalar count ({}) is not a multiple of 3",
            values.len()
        )));
        return None;
    }

    let mut positions = Vec::new();
    if positions.try_reserve_exact(values.len() / 3).is_err() {
        out.had_errors = true;
        return None;
    }
    for chunk in values.chunks_exact(3) {
        let &[x, y, z] = chunk else {
            continue;
        };
        let Some(point) = FinitePoint3::new(Point3::new(x, y, z)) else {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Positions>` contains non-finite vertex position"
            )));
            return None;
        };
        positions.push(point);
    }
    Some(positions)
}

fn parse_normals(
    node: Node<'_, '_>,
    label: &str,
    out: &mut ParsedXmlRep,
    losses: &mut Vec<LossNote>,
) -> Option<Vec<FiniteVector3>> {
    let text = node.text()?;
    let mut values = Vec::new();
    let max_scalars = MAX_VERTICES_PER_REP.checked_mul(3)?;
    for token in split_scalar_tokens(text) {
        if values.len() >= max_scalars {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Normals>` exceeded maximum vertex limit"
            )));
            return None;
        }
        let Ok(val) = token.parse::<f64>() else {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Normals>` contains non-numeric component `{token}`"
            )));
            return None;
        };
        if !val.is_finite() {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Normals>` contains non-finite component `{token}`"
            )));
            return None;
        }
        values.push(val);
    }

    if !values.len().is_multiple_of(3) {
        out.had_errors = true;
        losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
            "`{label}` `<Normals>` scalar count ({}) is not a multiple of 3",
            values.len()
        )));
        return None;
    }

    let mut normals = Vec::new();
    if normals.try_reserve_exact(values.len() / 3).is_err() {
        out.had_errors = true;
        return None;
    }
    for chunk in values.chunks_exact(3) {
        let &[nx, ny, nz] = chunk else {
            continue;
        };
        let len_sq = nx * nx + ny * ny + nz * nz;
        if !len_sq.is_finite() || len_sq == 0.0 {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Normals>` contains zero-length or non-finite normal; dropped normals"
            )));
            return None;
        }
        let len = len_sq.sqrt();
        let Some(vec) =
            FiniteVector3::new(cadmpeg_ir::math::Vector3::new(nx / len, ny / len, nz / len))
        else {
            out.had_errors = true;
            return None;
        };
        normals.push(vec);
    }
    Some(normals)
}

fn parse_uvs_2d(
    node: Node<'_, '_>,
    label: &str,
    out: &mut ParsedXmlRep,
    losses: &mut Vec<LossNote>,
) -> Option<Vec<FinitePoint2>> {
    let text = node.text()?;
    let mut values = Vec::new();
    let max_scalars = MAX_VERTICES_PER_REP.checked_mul(2)?;
    for token in split_scalar_tokens(text) {
        if values.len() >= max_scalars {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<TextureCoordinates>` exceeded maximum vertex limit"
            )));
            return None;
        }
        let Ok(val) = token.parse::<f64>() else {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<TextureCoordinates>` contains non-numeric component `{token}`"
            )));
            return None;
        };
        if !val.is_finite() {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<TextureCoordinates>` contains non-finite component `{token}`"
            )));
            return None;
        }
        values.push(val);
    }

    if !values.len().is_multiple_of(2) {
        out.had_errors = true;
        losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
            "`{label}` `<TextureCoordinates>` scalar count ({}) is not a multiple of 2",
            values.len()
        )));
        return None;
    }

    let mut uvs = Vec::new();
    if uvs.try_reserve_exact(values.len() / 2).is_err() {
        out.had_errors = true;
        return None;
    }
    for chunk in values.chunks_exact(2) {
        let &[u, v] = chunk else {
            continue;
        };
        let Some(uv) = FinitePoint2::new(cadmpeg_ir::math::Point2::new(u, v)) else {
            out.had_errors = true;
            return None;
        };
        uvs.push(uv);
    }
    Some(uvs)
}

struct FacesAccum<'a> {
    triangles: Vec<[u32; 3]>,
    face_groups: Vec<ParsedFaceGroup>,
    has_face_colors: bool,
    out: &'a mut ParsedXmlRep,
    losses: &'a mut Vec<LossNote>,
}

fn parse_faces_container(
    faces_node: Node<'_, '_>,
    label: &str,
    vertex_count: usize,
    inherited_color: Option<RgbaColor>,
    acc: &mut FacesAccum<'_>,
) -> Option<RgbaColor> {
    let mut faces_color = inherited_color;
    for child in faces_node.children().filter(Node::is_element) {
        if child.tag_name().name() == "SurfaceAttributes" {
            match xml::parse_surface_color(child) {
                ColorParse::Color(c) => faces_color = Some(c),
                ColorParse::Invalid => {
                    acc.out.had_errors = true;
                    acc.losses
                        .push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                            "`{label}` contains an invalid `<Faces>` `<SurfaceAttributes>` color"
                        )));
                }
                ColorParse::Absent => {}
            }
        }
    }
    parse_face_children(faces_node, label, vertex_count, acc);
    faces_color
}

fn parse_face_children(
    parent: Node<'_, '_>,
    label: &str,
    vertex_count: usize,
    acc: &mut FacesAccum<'_>,
) {
    let mut invalid_index_count: u64 = 0;
    let mut malformed_run_count: u64 = 0;

    for child in parent.children().filter(Node::is_element) {
        if child.tag_name().name() != "Face" {
            continue;
        }
        let start_tri = acc.triangles.len();
        let mut face_color = None;
        for fchild in child.children().filter(Node::is_element) {
            if fchild.tag_name().name() == "SurfaceAttributes" {
                match xml::parse_surface_color(fchild) {
                    ColorParse::Color(c) => face_color = Some(c),
                    ColorParse::Invalid => {
                        acc.out.had_errors = true;
                        acc.losses
                            .push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                            "`{label}` contains an invalid `<Face>` `<SurfaceAttributes>` color"
                        )));
                    }
                    ColorParse::Absent => {}
                }
            }
        }

        if let Some(raw_tris) = child.attribute("triangles") {
            decode_triangles_attr(
                raw_tris,
                vertex_count,
                &mut acc.triangles,
                &mut invalid_index_count,
                &mut malformed_run_count,
            );
        }
        if let Some(raw_strips) = child.attribute("strips") {
            decode_strips_attr(
                raw_strips,
                vertex_count,
                &mut acc.triangles,
                &mut invalid_index_count,
                &mut malformed_run_count,
            );
        }
        if let Some(raw_fans) = child.attribute("fans") {
            decode_fans_attr(
                raw_fans,
                vertex_count,
                &mut acc.triangles,
                &mut invalid_index_count,
                &mut malformed_run_count,
            );
        }

        let end_tri = acc.triangles.len();
        if end_tri > start_tri {
            if face_color.is_some() {
                acc.has_face_colors = true;
            }
            let mut group_tris = Vec::new();
            if let Some(cap) = end_tri.checked_sub(start_tri) {
                if group_tris.try_reserve_exact(cap).is_err() {
                    return;
                }
            }
            for ord in start_tri..end_tri {
                if let Ok(ord_u32) = u32::try_from(ord) {
                    group_tris.push(ord_u32);
                }
            }
            if !group_tris.is_empty() {
                let source_id = format!("face_{}", acc.face_groups.len());
                acc.face_groups.push(ParsedFaceGroup {
                    source_id,
                    triangles: group_tris,
                    color: face_color,
                });
            }
        }
    }

    if invalid_index_count > 0 || malformed_run_count > 0 {
        acc.out.had_errors = true;
        acc.losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
            "`{label}` skipped {invalid_index_count} invalid/out-of-range vertex index reference(s) and {malformed_run_count} malformed primitive run(s)"
        )));
    }
}

fn decode_triangles_attr(
    raw: &str,
    vertex_count: usize,
    triangles: &mut Vec<[u32; 3]>,
    invalid_index_count: &mut u64,
    malformed_run_count: &mut u64,
) {
    let mut triplet = [0_u32; 3];
    let mut valid_triplet = true;
    let mut count: usize = 0;
    for token in split_scalar_tokens(raw) {
        if triangles.len() >= MAX_TRIANGLES_PER_REP {
            xml::increment_u64(malformed_run_count);
            return;
        }
        let Ok(idx) = token.parse::<u32>() else {
            xml::increment_u64(invalid_index_count);
            count = 0;
            valid_triplet = true;
            continue;
        };
        if usize::try_from(idx).map_or(true, |v| v >= vertex_count) {
            xml::increment_u64(invalid_index_count);
            valid_triplet = false;
        } else if let Some(slot) = triplet.get_mut(count) {
            *slot = idx;
        }
        let Some(next) = count.checked_add(1) else {
            count = 0;
            valid_triplet = true;
            continue;
        };
        if next == 3 {
            if valid_triplet {
                triangles.push(triplet);
            }
            count = 0;
            valid_triplet = true;
        } else {
            count = next;
        }
    }
    if count != 0 {
        xml::increment_u64(malformed_run_count);
    }
}

fn decode_strips_attr(
    raw: &str,
    vertex_count: usize,
    triangles: &mut Vec<[u32; 3]>,
    invalid_index_count: &mut u64,
    malformed_run_count: &mut u64,
) {
    for run_str in raw.split(',') {
        let trimmed = run_str.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(run) = parse_index_run(trimmed, vertex_count, invalid_index_count) else {
            continue;
        };
        if run.len() < 3 {
            xml::increment_u64(malformed_run_count);
            continue;
        }
        for triangle in strip_indices(run, StripSwap::Trailing) {
            if triangles.len() >= MAX_TRIANGLES_PER_REP {
                xml::increment_u64(malformed_run_count);
                return;
            }
            triangles.push(triangle);
        }
    }
}

fn decode_fans_attr(
    raw: &str,
    vertex_count: usize,
    triangles: &mut Vec<[u32; 3]>,
    invalid_index_count: &mut u64,
    malformed_run_count: &mut u64,
) {
    for run_str in raw.split(',') {
        let trimmed = run_str.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Some(run) = parse_index_run(trimmed, vertex_count, invalid_index_count) else {
            continue;
        };
        if run.len() < 3 {
            xml::increment_u64(malformed_run_count);
            continue;
        }
        for triangle in fan_indices(run) {
            if triangles.len() >= MAX_TRIANGLES_PER_REP {
                xml::increment_u64(malformed_run_count);
                return;
            }
            triangles.push(triangle);
        }
    }
}

fn parse_index_run(
    run_str: &str,
    vertex_count: usize,
    invalid_index_count: &mut u64,
) -> Option<Vec<u32>> {
    let mut run = Vec::new();
    let mut valid = true;
    for token in run_str.split_whitespace() {
        let Ok(idx) = token.parse::<u32>() else {
            xml::increment_u64(invalid_index_count);
            valid = false;
            continue;
        };
        if usize::try_from(idx).map_or(true, |v| v >= vertex_count) {
            xml::increment_u64(invalid_index_count);
            valid = false;
            continue;
        }
        run.push(idx);
    }
    valid.then_some(run)
}

/// Takes the width that `line_attrs` states. One that is no width keeps the
/// inherited width and is reported.
fn read_line_width(
    line_attrs: Node<'_, '_>,
    label: &str,
    width: &mut Option<f64>,
    out: &mut ParsedXmlRep,
    losses: &mut Vec<LossNote>,
) {
    match xml::parse_line_width(line_attrs) {
        WidthParse::Width(stated) => *width = Some(stated),
        WidthParse::Invalid => {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` contains an invalid `<LineAttributes>` width"
            )));
        }
        WidthParse::Absent => {}
    }
}

fn parse_edges_element(
    edges_node: Node<'_, '_>,
    label: &str,
    inherited_line: Option<RgbaColor>,
    inherited_width: Option<f64>,
    out: &mut ParsedXmlRep,
    losses: &mut Vec<LossNote>,
) {
    let mut line_color = inherited_line;
    let mut line_width = inherited_width;
    for child in edges_node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "LineAttributes" => {
                read_line_width(child, label, &mut line_width, out, losses);
                match xml::parse_line_color(child) {
                    ColorParse::Color(c) => line_color = Some(c),
                    ColorParse::Invalid => {
                        out.had_errors = true;
                        losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                            "`{label}` contains an invalid `<Edges>` `<LineAttributes>` color"
                        )));
                    }
                    ColorParse::Absent => {}
                }
            }
            "Polyline" => {
                parse_polyline_element(child, label, line_color, line_width, out, losses);
            }
            _ => {}
        }
    }
}

fn parse_polyline_element(
    node: Node<'_, '_>,
    label: &str,
    inherited_line: Option<RgbaColor>,
    inherited_width: Option<f64>,
    out: &mut ParsedXmlRep,
    losses: &mut Vec<LossNote>,
) {
    if out.polylines.len() >= MAX_POLYLINES_PER_REP {
        out.had_errors = true;
        losses.push(
            ThreeDxmlLossCode::TessellationInvalid
                .note(format!("`{label}` exceeded maximum polyline count")),
        );
        return;
    }
    let mut color = inherited_line;
    let mut width = inherited_width;
    for child in node.children().filter(Node::is_element) {
        if child.tag_name().name() == "LineAttributes" {
            read_line_width(child, label, &mut width, out, losses);
            match xml::parse_line_color(child) {
                ColorParse::Color(c) => color = Some(c),
                ColorParse::Invalid => {
                    out.had_errors = true;
                    losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                        "`{label}` contains an invalid `<Polyline>` `<LineAttributes>` color"
                    )));
                }
                ColorParse::Absent => {}
            }
        }
    }

    let Some(raw_vertices) = node.attribute("vertices") else {
        return;
    };
    let mut scalars = Vec::new();
    let Some(max_scalars) = MAX_VERTICES_PER_REP.checked_mul(3) else {
        out.had_errors = true;
        losses.push(
            ThreeDxmlLossCode::TessellationInvalid
                .note(format!("`{label}` `<Polyline>` vertex bound overflowed")),
        );
        return;
    };
    for token in split_scalar_tokens(raw_vertices) {
        if scalars.len() >= max_scalars {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Polyline>` exceeded maximum vertex limit"
            )));
            return;
        }
        let Ok(val) = token.parse::<f64>() else {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Polyline>` contains non-numeric coordinate `{token}`"
            )));
            return;
        };
        if !val.is_finite() {
            out.had_errors = true;
            losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
                "`{label}` `<Polyline>` contains non-finite coordinate `{token}`"
            )));
            return;
        }
        scalars.push(val);
    }
    if !scalars.len().is_multiple_of(3) {
        out.had_errors = true;
        losses.push(ThreeDxmlLossCode::TessellationInvalid.note(format!(
            "`{label}` `<Polyline>` scalar count ({}) is not a multiple of 3",
            scalars.len()
        )));
        return;
    }
    let mut points = Vec::new();
    if points.try_reserve_exact(scalars.len() / 3).is_err() {
        out.had_errors = true;
        return;
    }
    for chunk in scalars.chunks_exact(3) {
        let &[x, y, z] = chunk else {
            continue;
        };
        let Some(point) = FinitePoint3::new(Point3::new(x, y, z)) else {
            out.had_errors = true;
            return;
        };
        points.push(point);
    }
    if points.len() >= 2 {
        out.polylines.push(ParsedPolyline {
            name: xml::attr_non_empty(node, "name").or_else(|| xml::attr_non_empty(node, "id")),
            color,
            width,
            points,
        });
    }
}

fn split_scalar_tokens(text: &str) -> impl Iterator<Item = &str> {
    text.split(|ch: char| ch.is_ascii_whitespace() || ch == ',')
        .filter(|tok| !tok.is_empty())
}

pub(crate) struct RepLowerSink<'a> {
    pub(crate) appearances: &'a mut AppearanceCache,
    pub(crate) ir: &'a mut CadIr,
    pub(crate) losses: &'a mut Vec<LossNote>,
}

/// Lowers parsed XML representation meshes and polylines into `CadIr`,
/// attaching them to `owner_def`.
pub(crate) fn lower_parsed_rep(
    ctx: &DecodeContext<'_>,
    parsed: &ParsedXmlRep,
    owner_def: &cadmpeg_ir::ids::ProductDefinitionId,
    owner_def_bodies: &mut Vec<BodyId>,
    rep_key: &str,
    sink: &mut RepLowerSink<'_>,
) -> Result<(), CodecError> {
    for (mesh_idx, mesh) in parsed.meshes.iter().enumerate() {
        lower_mesh(
            ctx,
            mesh,
            owner_def,
            &format!("{rep_key}_m{mesh_idx}"),
            sink,
        )?;
    }

    for (poly_idx, polyline) in parsed.polylines.iter().enumerate() {
        if let Some(body_id) = lower_polyline(
            ctx,
            polyline,
            &format!("{rep_key}_w{poly_idx}"),
            sink.appearances,
            sink.ir,
            sink.losses,
        )? {
            owner_def_bodies.push(body_id);
        }
    }

    Ok(())
}

fn lower_mesh(
    ctx: &DecodeContext<'_>,
    mesh: &ParsedMesh,
    owner_def: &ProductDefinitionId,
    key: &str,
    sink: &mut RepLowerSink<'_>,
) -> Result<(), CodecError> {
    let appearances = &mut *sink.appearances;
    let ir = &mut *sink.ir;
    let losses = &mut *sink.losses;
    let v_bytes = u64_from_index(mesh.positions.len())
        .checked_mul(u64_from_index(std::mem::size_of::<FinitePoint3>()));
    let t_bytes = u64_from_index(mesh.triangles.len())
        .checked_mul(u64_from_index(std::mem::size_of::<[u32; 3]>()));
    let n_bytes = mesh.normals.as_ref().map_or(Some(0_u64), |n| {
        u64_from_index(n.len()).checked_mul(u64_from_index(std::mem::size_of::<FiniteVector3>()))
    });
    let uv_bytes = mesh.uvs.as_ref().map_or(Some(0_u64), |uvs| {
        u64_from_index(uvs.len()).checked_mul(u64_from_index(std::mem::size_of::<FinitePoint2>()))
    });
    let Some(total_bytes) = v_bytes
        .and_then(|v| t_bytes.and_then(|t| v.checked_add(t)))
        .and_then(|vt| n_bytes.and_then(|n| vt.checked_add(n)))
        .and_then(|vtn| uv_bytes.and_then(|u| vtn.checked_add(u)))
    else {
        losses.push(
            ThreeDxmlLossCode::TessellationInvalid.note(format!("{key}: mesh byte size overflow")),
        );
        return Ok(());
    };
    ctx.retain_bytes(total_bytes, "retain 3DXML tessellation")?;

    let tess_id = TessellationId::mint(format!("3dxml:model:tessellation#{key}"))
        .map_err(|err| CodecError::malformed(format!("invalid tessellation id: {err}")))?;

    let tess_mesh = match &mesh.normals {
        Some(normals) if normals.len() == mesh.positions.len() => {
            let vertices = mesh
                .positions
                .iter()
                .copied()
                .zip(normals.iter().copied())
                .map(|(position, normal)| ShadedVertex { position, normal })
                .collect();
            TessellationMesh::ShadedList {
                vertices,
                triangles: mesh.triangles.clone(),
            }
        }
        _ => TessellationMesh::List {
            vertices: mesh.positions.clone(),
            triangles: mesh.triangles.clone(),
        },
    };

    let mut tess = match Tessellation::from_parts(tess_id.clone(), tess_mesh, Vec::new()) {
        Ok(t) => t,
        Err(err) => {
            losses.push(
                ThreeDxmlLossCode::TessellationInvalid
                    .note(format!("{key}: tessellation rejected: {err}")),
            );
            return Ok(());
        }
    };

    tess = tess.with_of(Meshed::Definition {
        definition: owner_def.clone(),
        name: mesh
            .name
            .as_deref()
            .and_then(|s| NonBlankString::new(s.to_owned())),
        color: None,
        visible: None,
    });

    if let Some(acc) = mesh.accuracy {
        if let Err(err) = tess.set_chordal_deflection(Some(acc)) {
            losses.push(
                ThreeDxmlLossCode::TessellationInvalid
                    .note(format!("{key}: invalid chordal deflection: {err}")),
            );
        }
    }

    if let Some(uvs) = &mesh.uvs {
        let tc = TextureCoordinates {
            values: uvs.clone(),
            ..TextureCoordinates::new(cadmpeg_core::nonblank_const!("UV0"), mesh.uv_addressing)
        };
        match tess.with_texture_coordinates(vec![tc]) {
            Ok(updated) => tess = updated,
            Err(err) => {
                losses.push(
                    ThreeDxmlLossCode::TessellationInvalid
                        .note(format!("{key}: texture coordinates rejected: {err}")),
                );
                return Ok(());
            }
        }
    }

    if mesh.has_face_colors && !mesh.face_groups.is_empty() {
        let groups: Vec<TessellationTriangleGroup> = mesh
            .face_groups
            .iter()
            .map(|fg| {
                TessellationTriangleGroup::new(Some(fg.source_id.clone()), fg.triangles.clone())
            })
            .collect();
        match tess.clone().with_triangle_groups(groups) {
            Ok(updated) => tess = updated,
            Err(err) => {
                losses.push(
                    ThreeDxmlLossCode::TessellationInvalid
                        .note(format!("{key}: triangle groups rejected: {err}")),
                );
                return Ok(());
            }
        }
    }

    ctx.charge_entities(1, "3DXML tessellation")?;
    ir.model.tessellations.push(tess);

    // Emit rep-level appearance binding if specified.
    if let Some(rep_color) = mesh.rep_color {
        if let Some(app_id) =
            appearances.ensure_color(ir, ctx, "3DXMLRGBAColorType", rep_color, None)?
        {
            let bind_id =
                AppearanceBindingId::mint(format!("3dxml:model:appearance_binding#{key}"))
                    .map_err(|err| {
                        CodecError::malformed(format!("invalid appearance binding id: {err}"))
                    })?;
            ctx.charge_entities(1, "3DXML appearance binding")?;
            ir.model.appearance_bindings.push(AppearanceBinding::new(
                bind_id,
                AppearanceTarget::Tessellation(tess_id.clone()),
                app_id,
            ));
        }
    }

    // Emit per-face appearance bindings overriding rep-level color.
    if mesh.has_face_colors {
        for (fg_idx, fg) in mesh.face_groups.iter().enumerate() {
            let Some(face_color) = fg.color else {
                continue;
            };
            if let Some(app_id) =
                appearances.ensure_color(ir, ctx, "3DXMLRGBAColorType", face_color, None)?
            {
                let bind_id = AppearanceBindingId::mint(format!(
                    "3dxml:model:appearance_binding#{key}_f{fg_idx}"
                ))
                .map_err(|err| {
                    CodecError::malformed(format!("invalid appearance binding id: {err}"))
                })?;
                ctx.charge_entities(1, "3DXML face appearance binding")?;
                ir.model.appearance_bindings.push(AppearanceBinding::new(
                    bind_id,
                    AppearanceTarget::TriangleGroup {
                        tessellation: tess_id.clone(),
                        group: fg.source_id.clone(),
                    },
                    app_id,
                ));
            }
        }
    }

    Ok(())
}

fn lower_polyline(
    ctx: &DecodeContext<'_>,
    polyline: &ParsedPolyline,
    key: &str,
    appearances: &mut AppearanceCache,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Option<BodyId>, CodecError> {
    let raw_points: Vec<Point3> = polyline.points.iter().map(|p| p.get()).collect();
    let Ok(members) = NonEmptyMembers::try_from(raw_points) else {
        return Ok(None);
    };
    let poly_curve =
        match PolylineCurve::new(PolylineSamples::Unparameterized { points: members }, 0.0) {
            Ok(c) => c,
            Err(err) => {
                losses.push(
                    ThreeDxmlLossCode::TessellationInvalid
                        .note(format!("{key}: polyline rejected: {err}")),
                );
                return Ok(None);
            }
        };

    let Some(first) = polyline.points.first().copied() else {
        return Ok(None);
    };
    let Some(last) = polyline.points.last().copied() else {
        return Ok(None);
    };
    let Some(max_param_u32) = polyline.points.len().checked_sub(1) else {
        return Ok(None);
    };
    let max_param = f64::from(u32::try_from(max_param_u32).unwrap_or(1));
    let Ok(range) = ParameterInterval::new([0.0, max_param]) else {
        return Ok(None);
    };

    let cid = CurveId::mint(format!("3dxml:geometry:curve#{key}"))
        .map_err(|err| CodecError::malformed(format!("invalid curve id: {err}")))?;
    let eid = EdgeId::mint(format!("3dxml:geometry:edge#{key}"))
        .map_err(|err| CodecError::malformed(format!("invalid edge id: {err}")))?;
    let p0_id = PointId::mint(format!("3dxml:geometry:point#{key}_0"))
        .map_err(|err| CodecError::malformed(format!("invalid point id: {err}")))?;
    let v0_id = VertexId::mint(format!("3dxml:geometry:vertex#{key}_0"))
        .map_err(|err| CodecError::malformed(format!("invalid vertex id: {err}")))?;

    let is_closed = first == last && polyline.points.len() >= 3;
    let ends = if is_closed {
        ctx.charge_entities(4, "3DXML closed polyline")?;
        ir.geometry
            .points
            .push(Point::new(p0_id.clone(), first, None));
        ir.geometry.vertices.push(Vertex::new(v0_id.clone(), p0_id));
        EdgeEnds::new(v0_id.clone(), v0_id)
    } else {
        let p1_id = PointId::mint(format!("3dxml:geometry:point#{key}_1"))
            .map_err(|err| CodecError::malformed(format!("invalid point id: {err}")))?;
        let v1_id = VertexId::mint(format!("3dxml:geometry:vertex#{key}_1"))
            .map_err(|err| CodecError::malformed(format!("invalid vertex id: {err}")))?;
        ctx.charge_entities(6, "3DXML open polyline")?;
        ir.geometry
            .points
            .push(Point::new(p0_id.clone(), first, None));
        ir.geometry
            .points
            .push(Point::new(p1_id.clone(), last, None));
        ir.geometry.vertices.push(Vertex::new(v0_id.clone(), p0_id));
        ir.geometry.vertices.push(Vertex::new(v1_id.clone(), p1_id));
        EdgeEnds::new(v0_id, v1_id)
    };

    ir.geometry.curves.push(Curve::new(
        cid.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Polyline(poly_curve)),
    ));
    let mut edge = Edge::new(eid.clone(), EdgeCarrier::Bounded(cid, range));
    edge.ends = Some(ends);
    ir.geometry.edges.push(edge);

    let body_id = BodyId::mint(format!("3dxml:geometry:body#{key}"))
        .map_err(|err| CodecError::malformed(format!("invalid body id: {err}")))?;
    let region_id = RegionId::mint(format!("3dxml:geometry:region#{key}"))
        .map_err(|err| CodecError::malformed(format!("invalid region id: {err}")))?;
    let shell_id = ShellId::mint(format!("3dxml:geometry:shell#{key}"))
        .map_err(|err| CodecError::malformed(format!("invalid shell id: {err}")))?;
    let ids = WireBodyIds {
        body: body_id.clone(),
        region: region_id,
        shell: shell_id,
    };

    ctx.charge_entities(3, "3DXML polyline wire body")?;
    if let Some(body) = ir.geometry.push_wire_body(ids, vec![eid], Vec::new()) {
        body.name.clone_from(&polyline.name);
        if let Some(color) = polyline.color {
            // The line style below records a refused alpha of this colour.
            body.color = rgba_to_ir_color(color).map(|(ir_color, _)| ir_color);
        }
    }
    if let Some(app_id) = appearances.ensure_line_style(
        ir,
        ctx,
        "3DXMLLineAttributes",
        polyline.color,
        polyline.width,
    )? {
        let bind_id = AppearanceBindingId::mint(format!("3dxml:model:appearance_binding#{key}"))
            .map_err(|err| {
                CodecError::malformed(format!("invalid appearance binding id: {err}"))
            })?;
        ctx.charge_entities(1, "3DXML polyline appearance binding")?;
        ir.model.appearance_bindings.push(AppearanceBinding::new(
            bind_id,
            AppearanceTarget::Body(body_id.clone()),
            app_id,
        ));
    }
    Ok(Some(body_id))
}
