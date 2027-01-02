// SPDX-License-Identifier: Apache-2.0
//! Typed ISO 32000-1 §13.6 3D view, camera, projection, background, render
//! mode, lighting scheme, cross-section, node override, animation style,
//! measurement, and comment parsers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::ids::SavedViewId;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::{FinitePoint3, InteriorAngle, PositiveLength, UnitVector3};
use cadmpeg_ir::views::{SavedView, SectionPlane, ViewCamera, ViewProjection, ViewSection};

use crate::document::PdfDoc;
use crate::lex::decode_pdf_text_string_checked;
use crate::object::{dict_has_name, PdfDict, PdfObj, PdfObjId};

/// Maximum `/Type /3DNode` overrides parsed per view.
// resource-cap: MAX_PDF_NODES_PER_VIEW = 2
pub(crate) const MAX_PDF_NODES_PER_VIEW: usize = 4_096;

/// Maximum `/Type /3DCrossSection` dictionaries parsed per view.
// resource-cap: MAX_PDF_SECTIONS_PER_VIEW = 2
pub(crate) const MAX_PDF_SECTIONS_PER_VIEW: usize = 1_024;

/// Maximum measurements parsed per view or document.
// resource-cap: MAX_PDF_MEASURES = 2
pub(crate) const MAX_PDF_MEASURES: usize = 4_096;

/// Scaling rule for `/PS` (perspective scale) and `/OB` (overall binding).
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PdfScaleBinding {
    /// Width binding (`/W`).
    Width,
    /// Height binding (`/H`).
    Height,
    /// Minimum of width and height (`/Min`).
    Min,
    /// Maximum of width and height (`/Max`).
    Max,
    /// Absolute binding (`/Absolute`).
    Absolute,
    /// Numeric perspective scale factor.
    Factor(f64),
}

/// Clipping style `/CS` in a 3D projection dictionary.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PdfClipStyle {
    /// Automatic near and far clipping planes (`/ANF`).
    AutoNearFar,
    /// Explicit near and far clipping planes (`/XNF`).
    ExplicitNearFar,
}

/// Projection dictionary from `/Type /3DView` `/P`.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Pdf3dProjection {
    /// Perspective projection with field-of-view angle in radians.
    Perspective {
        /// Vertical/binding field of view in radians.
        fov_radians: f64,
    },
    /// Orthographic projection with a positive scale.
    Orthographic {
        /// Orthographic scale (`/OS`).
        scale: f64,
    },
}

/// Extended projection details from ISO 32000-1 Table 306.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfProjectionDetails {
    /// Core projection kind and angle/scale.
    pub projection: Pdf3dProjection,
    /// `/FOV` as stored, in degrees.
    pub raw_fov: Option<f64>,
    /// Clipping style (`/CS`).
    pub clip_style: Option<PdfClipStyle>,
    /// Near clipping distance (`/N`).
    pub near_clip: Option<f64>,
    /// Far clipping distance (`/F`).
    pub far_clip: Option<f64>,
    /// Perspective scaling mode (`/PS`).
    pub perspective_scale: Option<PdfScaleBinding>,
    /// Overall binding mode (`/OB`).
    pub overall_binding: Option<PdfScaleBinding>,
}

/// Background dictionary from `/Type /3DView` `/BG` (ISO 32000-1 Table 305).
#[derive(Debug, Clone, PartialEq)]
pub struct PdfBackground {
    /// Background subtype (typically `"SC"` for solid color).
    pub subtype: String,
    /// Device RGB color `[r, g, b]` in `0.0..=1.0`.
    pub color: Option<[f64; 3]>,
    /// Optional color space name (`/CS`).
    pub color_space: Option<String>,
    /// Apply background to the entire annotation (`/EA`).
    pub apply_to_annotation: Option<bool>,
}

/// Render mode subtype from ISO 32000-1 Table 307.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfRenderModeKind {
    /// Solid shaded faces.
    Solid,
    /// Solid faces with wireframe overlay.
    SolidWireframe,
    /// Semi-transparent faces.
    Transparent,
    /// Semi-transparent faces with wireframe overlay.
    TransparentWireframe,
    /// Bounding box only.
    BoundingBox,
    /// Transparent bounding box.
    TransparentBoundingBox,
    /// Transparent bounding box with outline.
    TransparentBoundingBoxOutline,
    /// Wireframe edges only.
    Wireframe,
    /// Shaded wireframe edges.
    ShadedWireframe,
    /// Hidden-line wireframe.
    HiddenWireframe,
    /// Vertices only.
    Vertices,
    /// Shaded vertices.
    ShadedVertices,
    /// Technical illustration style.
    Illustration,
    /// Solid faces with crisp outline edges.
    SolidOutline,
    /// Shaded technical illustration style.
    ShadedIllustration,
    /// Unrecognized subtype preserved verbatim.
    Other(String),
}

/// Face color setting `/FC` inside a render mode dictionary.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum PdfFaceColor {
    /// Use the view's background color (`/BG`).
    Background,
    /// Explicit RGB color `[r, g, b]`.
    Rgb([f64; 3]),
}

/// Render mode dictionary from `/Type /3DView` `/RM`.
#[derive(Debug, Clone, PartialEq)]
pub struct PdfRenderMode {
    /// Render mode subtype.
    pub kind: PdfRenderModeKind,
    /// Auxiliary color (`/AC`).
    pub auxiliary_color: Option<[f64; 3]>,
    /// Face color (`/FC`).
    pub face_color: Option<PdfFaceColor>,
    /// Opacity (`/O`).
    pub opacity: Option<f64>,
    /// Crease angle threshold in degrees (`/CV`).
    pub crease_value_deg: Option<f64>,
}

/// Lighting scheme subtype from ISO 32000-1 Table 309.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum PdfLightingScheme {
    /// Use lights defined inside the 3D artwork (`/Artwork`).
    Artwork,
    /// Disable lighting (`/None`).
    None,
    /// White studio rig (`/White`).
    White,
    /// Daylight rig (`/Day`).
    Day,
    /// Night rig (`/Night`).
    Night,
    /// Hard contrast rig (`/Hard`).
    Hard,
    /// Primary RGB rig (`/Primary`).
    Primary,
    /// Blue rig (`/Blue`).
    Blue,
    /// Red rig (`/Red`).
    Red,
    /// Green rig (`/Green`).
    Green,
    /// Cube rig (`/Cube`).
    Cube,
    /// CAD lighting rig (`/CAD`).
    Cad,
    /// Camera-attached headlamp (`/Headlamp`).
    Headlamp,
    /// Unrecognized subtype preserved verbatim.
    Other(String),
}

/// Animation style dictionary from a 3D stream `/AN` entry (ISO 32000-1 Table 301).
#[derive(Debug, Clone, PartialEq)]
pub struct PdfAnimationStyle {
    /// Style subtype (`"None"`, `"Linear"`, `"Oscillating"`, or verbatim name).
    pub subtype: String,
    /// Play count (`/PC`; `-1` means loop indefinitely).
    pub play_count: Option<i64>,
    /// Time multiplier (`/TM`).
    pub time_multiplier: Option<f64>,
}

/// One `/Type /3DNode` override attached to a 3D view.
#[derive(Debug, Clone, PartialEq)]
pub struct Pdf3dNodeOverride {
    /// Indirect object id when referenced indirectly.
    pub object_id: Option<PdfObjId>,
    /// Target node name or path string (`/N`).
    pub node_name: Option<String>,
    /// Visibility override (`/V`).
    pub visible: Option<bool>,
    /// Opacity override (`/O`).
    pub opacity: Option<f64>,
    /// Row-major 4×3 transform override (`/M`).
    pub matrix: Option<[f64; 12]>,
    /// Optional per-node render mode (`/RM`).
    pub render_mode: Option<PdfRenderMode>,
}

/// One `/Type /3DCrossSection` plane attached to a 3D view.
#[derive(Debug, Clone, PartialEq)]
pub struct Pdf3dCrossSection {
    /// Indirect object id when referenced indirectly.
    pub object_id: Option<PdfObjId>,
    /// Center of rotation `[x, y, z]` (`/C`).
    pub center: Option<[f64; 3]>,
    /// Orientation (`/O`): rotation angles in degrees, `null` for the normal axis.
    pub orientation: Option<[Option<f64>; 3]>,
    /// Cutting plane opacity (`/PO`).
    pub plane_opacity: Option<f64>,
    /// Cutting plane RGB color (`/PC`).
    pub plane_color: Option<[f64; 3]>,
    /// Intersection contour visibility (`/IV`).
    pub intersection_visible: Option<bool>,
    /// Intersection contour RGB color (`/IC`).
    pub intersection_color: Option<[f64; 3]>,
}

impl Pdf3dCrossSection {
    /// Converts this PDF cross-section plane into a neutral [`SectionPlane`].
    ///
    /// The `null` element of `/O` names the axis the unrotated plane is normal
    /// to; the two numbers are rotations in degrees about the other axes,
    /// applied in X, Y, Z order. An absent `/O` is `[null 0 0]`.
    pub fn to_section_plane(&self) -> Option<SectionPlane> {
        let [cx, cy, cz] = self.center?;
        let origin = FinitePoint3::new(Point3::new(cx, cy, cz))?;
        let normal = section_normal(self.orientation.unwrap_or([None, Some(0.0), Some(0.0)]))?;
        Some(SectionPlane::new(origin, normal, true))
    }
}

/// One `/Type /3DMeasure` dictionary attached to a view or annotation.
#[derive(Debug, Clone, PartialEq)]
pub struct Pdf3dMeasure {
    /// Indirect object id when referenced indirectly.
    pub object_id: Option<PdfObjId>,
    /// Measurement subtype (e.g. `"PD3"`, `"AD3"`, `"LD3"`, `"RD3"`, `"3DC"`).
    pub subtype: String,
    /// Optional measurement display name (`/N`).
    pub name: Option<String>,
    /// Optional unit label (`/U`).
    pub units: Option<String>,
    /// Optional measured text (`/T` or `/TX`).
    pub text: Option<String>,
    /// Anchor points extracted from `/A1`, `/A2`, `/TP`, `/AP`.
    pub points: Vec<[f64; 3]>,
    /// Optional numeric measurement value (`/Value` or `/M`).
    pub value: Option<f64>,
}

/// One `/Type /3DComment` dictionary attached to a view or document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Pdf3dComment {
    /// Indirect object id when referenced indirectly.
    pub object_id: Option<PdfObjId>,
    /// Comment text (`/Contents` or `/T`).
    pub contents: Option<String>,
    /// Author or title (`/NM` or `/T`).
    pub title: Option<String>,
    /// Optional linked view object id (`/3DV`).
    pub view_ref: Option<PdfObjId>,
    /// Optional linked node object id (`/3DNode`).
    pub node_ref: Option<PdfObjId>,
}

/// One parsed `/Type /3DView` dictionary.
#[derive(Debug, Clone, PartialEq)]
pub struct Pdf3dView {
    /// Indirect object id of the view dictionary (synthetic `(0, 0)` only when inline).
    pub object_id: PdfObjId,
    /// External display name (`/XN`).
    pub external_name: Option<String>,
    /// Internal name (`/IN`).
    pub internal_name: Option<String>,
    /// U3D/artwork camera path (`/U3DPath`).
    pub u3d_path: Option<String>,
    /// Matrix scheme name (`/MS`, typically `"M"` or `"U3D"`).
    pub camera_mode: Option<String>,
    /// Row-major 4×3 camera-to-world transform (`/C2W`).
    pub camera_to_world: Option<[f64; 12]>,
    /// Center-of-orbit distance (`/CO`).
    pub center_of_orbit: Option<f64>,
    /// Projection parameters (`/P`).
    pub projection: Option<Pdf3dProjection>,
    /// Extended projection metadata (`/P`).
    pub projection_details: Option<PdfProjectionDetails>,
    /// Background settings (`/BG`).
    pub background: Option<PdfBackground>,
    /// Render mode settings (`/RM`).
    pub render_mode: Option<PdfRenderMode>,
    /// Lighting scheme (`/LS`).
    pub lighting_scheme: Option<PdfLightingScheme>,
    /// Animation style copied from the owning 3D stream's `/AN` dictionary when present.
    pub animation_style: Option<PdfAnimationStyle>,
    /// Node overrides (`/NA`).
    pub nodes: Vec<Pdf3dNodeOverride>,
    /// Whether unmentioned nodes return to their default state (`/NR`).
    pub return_node_overrides: bool,
    /// Cross-section planes (`/SA`).
    pub cross_sections: Vec<Pdf3dCrossSection>,
    /// Measurements linked via `/MA` or `/3DM`.
    pub measurements: Vec<Pdf3dMeasure>,
    /// Comments linked via `/3DComment` or `/C`.
    pub comments: Vec<Pdf3dComment>,
    /// Unresolved `/NA` indirect references.
    pub unresolved_node_refs: Vec<PdfObjId>,
    /// Unresolved `/SA` indirect references.
    pub unresolved_section_refs: Vec<PdfObjId>,
    /// True if selected as default view (`/3DV`).
    pub is_default: bool,
    /// Owning 3D stream object id when linked from an annotation or stream `/VA`.
    pub stream_object_id: Option<PdfObjId>,
    /// Width and height, in default user space units, of the first annotation
    /// that shows this view.
    pub viewport: Option<[f64; 2]>,
}

impl Pdf3dView {
    /// True when `dict` carries the names and camera of this view.
    pub(crate) fn same_as(&self, dict: &PdfDict) -> bool {
        let text = |key: &[u8]| {
            dict.get(key)
                .and_then(PdfObj::as_str_bytes)
                .map(|raw| decode_pdf_text_string_checked(raw).0)
        };
        let camera = dict.get(b"C2W".as_slice()).and_then(PdfObj::as_array);
        let same_camera = match (self.camera_to_world, camera) {
            (Some(own), Some(items)) => own
                .iter()
                .zip(items)
                .all(|(a, b)| b.as_f64().is_some_and(|b| a.to_bits() == b.to_bits())),
            (None, None) => true,
            _ => false,
        };
        same_camera && self.external_name == text(b"XN") && self.internal_name == text(b"IN")
    }

    /// Model-space height of an orthographic view. `/OS` maps model units onto
    /// the near plane and `/OB` says which annotation dimension that plane
    /// spans; without a binding the scale is in default user space units.
    fn orthographic_height(&self, scale: f64) -> f64 {
        let Some([width, height]) = self.viewport else {
            return scale.recip();
        };
        let binding = self
            .projection_details
            .as_ref()
            .and_then(|details| details.overall_binding);
        let bound = match binding {
            Some(PdfScaleBinding::Width) => width,
            Some(PdfScaleBinding::Height) => height,
            Some(PdfScaleBinding::Min) => width.min(height),
            Some(PdfScaleBinding::Max) => width.max(height),
            Some(PdfScaleBinding::Absolute | PdfScaleBinding::Factor(_)) | None => 1.0,
        };
        height / (bound * scale)
    }

    /// Display name (`/XN` falling back to `/IN`). Never used for identity.
    pub fn display_name(&self) -> Option<&str> {
        self.external_name
            .as_deref()
            .or(self.internal_name.as_deref())
    }

    /// Converts camera parameters (`/C2W`, `/CO`, `/P`) into a neutral
    /// [`ViewCamera`].
    pub fn to_view_camera(&self) -> Option<ViewCamera> {
        let c2w = self.camera_to_world?;
        let co = self.center_of_orbit?;
        if !co.is_finite() || co <= 0.0 {
            return None;
        }
        let proj = self.projection?;
        let projection = match proj {
            Pdf3dProjection::Perspective { fov_radians } => ViewProjection::Perspective {
                field_of_view: InteriorAngle::new(fov_radians)?,
            },
            Pdf3dProjection::Orthographic { scale } => ViewProjection::Orthographic {
                height: PositiveLength::new(self.orthographic_height(scale))?,
            },
        };
        // ISO 32000-1 §13.6.4.1: row-vector 4x3 transform `[a b c d e f g h i tx ty tz]`
        // places camera +Y in row 1 `(d, e, f)`, viewing direction (+Z toward target)
        // in row 2 `(g, h, i)`, and eye position in row 3 `(tx, ty, tz)`.
        let up_raw = Vector3::new(c2w[3], c2w[4], c2w[5]);
        let forward_dir = UnitVector3::normalized(Vector3::new(c2w[6], c2w[7], c2w[8]))?;
        let fwd = forward_dir.as_raw();
        // Real exporters emit non-orthogonal row-1 `up` vectors; Gram-Schmidt project onto view plane.
        let up_dot_fwd = up_raw.x * fwd.x + up_raw.y * fwd.y + up_raw.z * fwd.z;
        let up_proj = Vector3::new(
            up_raw.x - fwd.x * up_dot_fwd,
            up_raw.y - fwd.y * up_dot_fwd,
            up_raw.z - fwd.z * up_dot_fwd,
        );
        let up = UnitVector3::normalized(up_proj).or_else(|| UnitVector3::normalized(up_raw))?;
        let eye = FinitePoint3::new(Point3::new(c2w[9], c2w[10], c2w[11]))?;
        let target = FinitePoint3::new(Point3::new(
            c2w[9] + fwd.x * co,
            c2w[10] + fwd.y * co,
            c2w[11] + fwd.z * co,
        ))?;
        Some(ViewCamera {
            eye,
            target,
            up,
            projection,
        })
    }

    /// Builds the neutral [`SavedView`] of this record, or `None` when it has
    /// neither a complete camera nor a cross-section.
    pub fn to_saved_view(&self, id: SavedViewId) -> Option<SavedView> {
        let camera = self.to_view_camera();
        let section = self.to_view_section();
        if camera.is_none() && section.is_none() {
            return None;
        }
        let mut saved = SavedView::new(id, self.is_default);
        saved.name = self.display_name().map(str::to_owned);
        saved.camera = camera;
        saved.section = section;
        Some(saved)
    }

    /// Converts resolved cross-sections into a neutral [`ViewSection`].
    pub fn to_view_section(&self) -> Option<ViewSection> {
        let planes: Vec<SectionPlane> = self
            .cross_sections
            .iter()
            .filter_map(Pdf3dCrossSection::to_section_plane)
            .collect();
        if planes.is_empty() {
            return None;
        }
        let mut section = ViewSection::new(false);
        section.planes = planes;
        Some(section)
    }
}

/// Parses a `/Type /3DView` dictionary and resolves its child indirect objects.
pub(crate) fn parse_3d_view(
    doc: &PdfDoc<'_, '_>,
    object_id: PdfObjId,
    dict: &PdfDict,
    unresolved_link_count: &mut usize,
    on_unresolved: &mut impl FnMut(String),
) -> Pdf3dView {
    let external_name = doc
        .resolve_dict_entry(dict, b"XN")
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let internal_name = doc
        .resolve_dict_entry(dict, b"IN")
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let u3d_path = doc
        .resolve_dict_entry(dict, b"U3DPath")
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let camera_mode = doc
        .resolve_dict_entry(dict, b"MS")
        .and_then(|o| o.as_name().map(|n| String::from_utf8_lossy(n).into_owned()));
    let camera_to_world = doc
        .resolve_dict_entry(dict, b"C2W")
        .and_then(|o| parse_f64_array::<12>(doc, &o));
    let center_of_orbit = doc.resolve_dict_entry(dict, b"CO").and_then(|o| o.as_f64());

    let mut projection_details = None;
    if let Some(p_raw) = dict.get(b"P".as_slice()) {
        match doc.resolve_dict(p_raw) {
            Some((_, p_dict)) => {
                projection_details = parse_projection_dict(doc, &p_dict);
            }
            None => {
                if let Some(target) = p_raw.as_ref() {
                    bump(unresolved_link_count);
                    on_unresolved(format!(
                        "PDF /Type /3DView obj {} {} has unresolved /P reference to obj {} {}",
                        object_id.0, object_id.1, target.0, target.1
                    ));
                }
            }
        }
    }
    let projection = projection_details.as_ref().map(|d| d.projection);

    let background = dict
        .get(b"BG".as_slice())
        .and_then(|v| doc.resolve_dict(v))
        .map(|(_, d)| parse_background_dict(doc, &d));

    let render_mode = dict
        .get(b"RM".as_slice())
        .and_then(|v| doc.resolve_dict(v))
        .and_then(|(_, d)| parse_render_mode_dict(doc, &d));

    let lighting_scheme = dict
        .get(b"LS".as_slice())
        .and_then(|v| doc.resolve_dict(v))
        .and_then(|(_, d)| parse_lighting_scheme_dict(&d));

    let return_node_overrides = doc
        .resolve_dict_entry(dict, b"NR")
        .and_then(|o| o.as_bool())
        .unwrap_or(false);

    let mut nodes = Vec::new();
    let mut unresolved_node_refs = Vec::new();
    if let Some(PdfObj::Array(na_items)) = doc.resolve_dict_entry(dict, b"NA") {
        for item in na_items.into_iter().take(MAX_PDF_NODES_PER_VIEW) {
            match item {
                PdfObj::Ref(target) => match doc.get_object(target.0) {
                    Some(resolved) => {
                        if let Some(nd) = resolved.as_dict() {
                            if dict_has_name(nd, b"Type", b"3DNode")
                                || nd.contains_key(b"N".as_slice())
                            {
                                nodes.push(parse_node_dict(doc, Some(target), nd));
                            } else {
                                unresolved_node_refs.push(target);
                                bump(unresolved_link_count);
                                on_unresolved(format!(
                                    "PDF /Type /3DView obj {} {} /NA target obj {} {} is not a /Type /3DNode dictionary",
                                    object_id.0, object_id.1, target.0, target.1
                                ));
                            }
                        } else {
                            unresolved_node_refs.push(target);
                            bump(unresolved_link_count);
                            on_unresolved(format!(
                                "PDF /Type /3DView obj {} {} /NA target obj {} {} is not a dictionary",
                                object_id.0, object_id.1, target.0, target.1
                            ));
                        }
                    }
                    None => {
                        unresolved_node_refs.push(target);
                        bump(unresolved_link_count);
                        on_unresolved(format!(
                            "PDF /Type /3DView obj {} {} has unresolved /NA reference to obj {} {}",
                            object_id.0, object_id.1, target.0, target.1
                        ));
                    }
                },
                PdfObj::Dict(nd) => {
                    nodes.push(parse_node_dict(doc, None, &nd));
                }
                _ => {}
            }
        }
    }

    let mut cross_sections = Vec::new();
    let mut unresolved_section_refs = Vec::new();
    if let Some(PdfObj::Array(sa_items)) = doc.resolve_dict_entry(dict, b"SA") {
        for item in sa_items.into_iter().take(MAX_PDF_SECTIONS_PER_VIEW) {
            match item {
                PdfObj::Ref(target) => match doc.get_object(target.0) {
                    Some(resolved) => {
                        if let Some(sd) = resolved.as_dict() {
                            if dict_has_name(sd, b"Type", b"3DCrossSection")
                                || sd.contains_key(b"C".as_slice())
                            {
                                cross_sections.push(parse_cross_section_dict(
                                    doc,
                                    Some(target),
                                    sd,
                                ));
                            } else {
                                unresolved_section_refs.push(target);
                                bump(unresolved_link_count);
                                on_unresolved(format!(
                                    "PDF /Type /3DView obj {} {} /SA target obj {} {} is not a /Type /3DCrossSection dictionary",
                                    object_id.0, object_id.1, target.0, target.1
                                ));
                            }
                        } else {
                            unresolved_section_refs.push(target);
                            bump(unresolved_link_count);
                            on_unresolved(format!(
                                "PDF /Type /3DView obj {} {} /SA target obj {} {} is not a dictionary",
                                object_id.0, object_id.1, target.0, target.1
                            ));
                        }
                    }
                    None => {
                        unresolved_section_refs.push(target);
                        bump(unresolved_link_count);
                        on_unresolved(format!(
                            "PDF /Type /3DView obj {} {} has unresolved /SA reference to obj {} {}",
                            object_id.0, object_id.1, target.0, target.1
                        ));
                    }
                },
                PdfObj::Dict(sd) => {
                    cross_sections.push(parse_cross_section_dict(doc, None, &sd));
                }
                _ => {}
            }
        }
    }

    let mut measurements = Vec::new();
    for key in [b"MA".as_slice(), b"3DM".as_slice()] {
        if let Some(PdfObj::Array(items)) = doc.resolve_dict_entry(dict, key) {
            for item in items.into_iter().take(MAX_PDF_MEASURES) {
                if let Some((oid, md)) = doc.resolve_dict(&item) {
                    if let Some(m) = parse_measure_dict(doc, oid, &md) {
                        measurements.push(m);
                    }
                }
            }
        }
    }

    let mut comments = Vec::new();
    if let Some(PdfObj::Array(items)) = doc.resolve_dict_entry(dict, b"3DComment") {
        for item in items.into_iter().take(MAX_PDF_MEASURES) {
            if let Some((oid, cd)) = doc.resolve_dict(&item) {
                comments.push(parse_comment_dict(doc, oid, &cd));
            }
        }
    }

    Pdf3dView {
        object_id,
        external_name,
        internal_name,
        u3d_path,
        camera_mode,
        camera_to_world,
        center_of_orbit,
        projection,
        projection_details,
        background,
        render_mode,
        lighting_scheme,
        animation_style: None,
        nodes,
        return_node_overrides,
        cross_sections,
        measurements,
        comments,
        unresolved_node_refs,
        unresolved_section_refs,
        is_default: false,
        stream_object_id: None,
        viewport: None,
    }
}

/// Parses a `/Type /3DAnimationStyle` dictionary (from stream `/AN`).
pub(crate) fn parse_animation_style(
    doc: &PdfDoc<'_, '_>,
    obj: &PdfObj,
) -> Option<PdfAnimationStyle> {
    let (_, dict) = doc.resolve_dict(obj)?;
    let subtype = dict
        .get(b"Subtype".as_slice())
        .and_then(PdfObj::as_name)
        .map(|n| String::from_utf8_lossy(n).into_owned())?;
    let play_count = doc
        .resolve_dict_entry(&dict, b"PC")
        .and_then(|o| o.as_int());
    let time_multiplier = doc
        .resolve_dict_entry(&dict, b"TM")
        .and_then(|o| o.as_f64());
    Some(PdfAnimationStyle {
        subtype,
        play_count,
        time_multiplier,
    })
}

/// Parses a `/Type /3DNode` override dictionary.
pub(crate) fn parse_node_dict(
    doc: &PdfDoc<'_, '_>,
    object_id: Option<PdfObjId>,
    dict: &PdfDict,
) -> Pdf3dNodeOverride {
    let node_name = doc
        .resolve_dict_entry(dict, b"N")
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let visible = doc.resolve_dict_entry(dict, b"V").and_then(|o| o.as_bool());
    let opacity = doc.resolve_dict_entry(dict, b"O").and_then(|o| o.as_f64());
    let matrix = doc
        .resolve_dict_entry(dict, b"M")
        .and_then(|o| parse_f64_array::<12>(doc, &o));
    let render_mode = dict
        .get(b"RM".as_slice())
        .and_then(|v| doc.resolve_dict(v))
        .and_then(|(_, d)| parse_render_mode_dict(doc, &d));
    Pdf3dNodeOverride {
        object_id,
        node_name,
        visible,
        opacity,
        matrix,
        render_mode,
    }
}

/// Parses a `/Type /3DMeasure` dictionary.
pub(crate) fn parse_measure_dict(
    doc: &PdfDoc<'_, '_>,
    object_id: Option<PdfObjId>,
    dict: &PdfDict,
) -> Option<Pdf3dMeasure> {
    let subtype = dict
        .get(b"Subtype".as_slice())
        .and_then(PdfObj::as_name)
        .map(|n| String::from_utf8_lossy(n).into_owned())?;
    let name = doc
        .resolve_dict_entry(dict, b"N")
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let units = doc
        .resolve_dict_entry(dict, b"U")
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let text = doc
        .resolve_dict_entry(dict, b"TX")
        .or_else(|| doc.resolve_dict_entry(dict, b"T"))
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let value = doc
        .resolve_dict_entry(dict, b"Value")
        .or_else(|| doc.resolve_dict_entry(dict, b"M"))
        .and_then(|o| o.as_f64());
    let mut points = Vec::new();
    for key in [
        b"A1".as_slice(),
        b"A2".as_slice(),
        b"TP".as_slice(),
        b"AP".as_slice(),
    ] {
        if let Some(arr) = doc.resolve_dict_entry(dict, key) {
            if let Some(pt) = parse_f64_array::<3>(doc, &arr) {
                points.push(pt);
            }
        }
    }
    Some(Pdf3dMeasure {
        object_id,
        subtype,
        name,
        units,
        text,
        points,
        value,
    })
}

/// Parses a `/Type /3DComment` dictionary.
pub(crate) fn parse_comment_dict(
    doc: &PdfDoc<'_, '_>,
    object_id: Option<PdfObjId>,
    dict: &PdfDict,
) -> Pdf3dComment {
    let contents = doc
        .resolve_dict_entry(dict, b"Contents")
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let title = doc
        .resolve_dict_entry(dict, b"NM")
        .or_else(|| doc.resolve_dict_entry(dict, b"T"))
        .and_then(|o| o.as_str_bytes().map(|raw| doc.decode_text_string(raw)));
    let view_ref = dict.get(b"3DV".as_slice()).and_then(PdfObj::as_ref);
    let node_ref = dict.get(b"3DNode".as_slice()).and_then(PdfObj::as_ref);
    Pdf3dComment {
        object_id,
        contents,
        title,
        view_ref,
        node_ref,
    }
}

fn parse_projection_dict(doc: &PdfDoc<'_, '_>, dict: &PdfDict) -> Option<PdfProjectionDetails> {
    let subtype = dict.get(b"Subtype".as_slice()).and_then(PdfObj::as_name)?;
    let raw_fov = doc
        .resolve_dict_entry(dict, b"FOV")
        .and_then(|o| o.as_f64());
    let projection = match subtype {
        b"P" => Pdf3dProjection::Perspective {
            fov_radians: raw_fov?.to_radians(),
        },
        b"O" => {
            let scale = doc
                .resolve_dict_entry(dict, b"OS")
                .and_then(|o| o.as_f64())?;
            Pdf3dProjection::Orthographic { scale }
        }
        _ => return None,
    };
    let clip_style = dict
        .get(b"CS".as_slice())
        .and_then(PdfObj::as_name)
        .and_then(|n| match n {
            b"ANF" => Some(PdfClipStyle::AutoNearFar),
            b"XNF" => Some(PdfClipStyle::ExplicitNearFar),
            _ => None,
        });
    let near_clip = doc.resolve_dict_entry(dict, b"N").and_then(|o| o.as_f64());
    let far_clip = doc.resolve_dict_entry(dict, b"F").and_then(|o| o.as_f64());
    let perspective_scale = doc
        .resolve_dict_entry(dict, b"PS")
        .and_then(|o| parse_scale_binding(&o));
    let overall_binding = doc
        .resolve_dict_entry(dict, b"OB")
        .and_then(|o| parse_scale_binding(&o));
    Some(PdfProjectionDetails {
        projection,
        raw_fov,
        clip_style,
        near_clip,
        far_clip,
        perspective_scale,
        overall_binding,
    })
}

fn parse_scale_binding(obj: &PdfObj) -> Option<PdfScaleBinding> {
    match obj {
        PdfObj::Name(n) => match n.as_slice() {
            b"W" => Some(PdfScaleBinding::Width),
            b"H" => Some(PdfScaleBinding::Height),
            b"Min" => Some(PdfScaleBinding::Min),
            b"Max" => Some(PdfScaleBinding::Max),
            b"Absolute" => Some(PdfScaleBinding::Absolute),
            _ => None,
        },
        other => other.as_f64().map(PdfScaleBinding::Factor),
    }
}

fn parse_background_dict(doc: &PdfDoc<'_, '_>, dict: &PdfDict) -> PdfBackground {
    let subtype = dict
        .get(b"Subtype".as_slice())
        .and_then(PdfObj::as_name)
        .map_or_else(
            || "SC".to_owned(),
            |n| String::from_utf8_lossy(n).into_owned(),
        );
    let color = doc
        .resolve_dict_entry(dict, b"C")
        .and_then(|o| parse_f64_array::<3>(doc, &o));
    let color_space = dict
        .get(b"CS".as_slice())
        .and_then(PdfObj::as_name)
        .map(|n| String::from_utf8_lossy(n).into_owned());
    let apply_to_annotation = doc
        .resolve_dict_entry(dict, b"EA")
        .and_then(|o| o.as_bool());
    PdfBackground {
        subtype,
        color,
        color_space,
        apply_to_annotation,
    }
}

fn parse_render_mode_dict(doc: &PdfDoc<'_, '_>, dict: &PdfDict) -> Option<PdfRenderMode> {
    let subtype_bytes = dict.get(b"Subtype".as_slice()).and_then(PdfObj::as_name)?;
    let kind = match subtype_bytes {
        b"Solid" => PdfRenderModeKind::Solid,
        b"SolidWireframe" => PdfRenderModeKind::SolidWireframe,
        b"Transparent" => PdfRenderModeKind::Transparent,
        b"TransparentWireframe" => PdfRenderModeKind::TransparentWireframe,
        b"BoundingBox" => PdfRenderModeKind::BoundingBox,
        b"TransparentBoundingBox" => PdfRenderModeKind::TransparentBoundingBox,
        b"TransparentBoundingBoxOutline" => PdfRenderModeKind::TransparentBoundingBoxOutline,
        b"Wireframe" => PdfRenderModeKind::Wireframe,
        b"ShadedWireframe" => PdfRenderModeKind::ShadedWireframe,
        b"HiddenWireframe" => PdfRenderModeKind::HiddenWireframe,
        b"Vertices" => PdfRenderModeKind::Vertices,
        b"ShadedVertices" => PdfRenderModeKind::ShadedVertices,
        b"Illustration" => PdfRenderModeKind::Illustration,
        b"SolidOutline" => PdfRenderModeKind::SolidOutline,
        b"ShadedIllustration" => PdfRenderModeKind::ShadedIllustration,
        other => PdfRenderModeKind::Other(String::from_utf8_lossy(other).into_owned()),
    };
    let auxiliary_color = doc
        .resolve_dict_entry(dict, b"AC")
        .and_then(|o| parse_f64_array::<3>(doc, &o));
    let face_color = doc
        .resolve_dict_entry(dict, b"FC")
        .and_then(|obj| match obj {
            PdfObj::Name(ref n) if n == b"BG" => Some(PdfFaceColor::Background),
            other => parse_f64_array::<3>(doc, &other).map(PdfFaceColor::Rgb),
        });
    let opacity = doc.resolve_dict_entry(dict, b"O").and_then(|o| o.as_f64());
    let crease_value_deg = doc.resolve_dict_entry(dict, b"CV").and_then(|o| o.as_f64());
    Some(PdfRenderMode {
        kind,
        auxiliary_color,
        face_color,
        opacity,
        crease_value_deg,
    })
}

fn parse_lighting_scheme_dict(dict: &PdfDict) -> Option<PdfLightingScheme> {
    let subtype = dict.get(b"Subtype".as_slice()).and_then(PdfObj::as_name)?;
    Some(match subtype {
        b"Artwork" => PdfLightingScheme::Artwork,
        b"None" => PdfLightingScheme::None,
        b"White" => PdfLightingScheme::White,
        b"Day" => PdfLightingScheme::Day,
        b"Night" => PdfLightingScheme::Night,
        b"Hard" => PdfLightingScheme::Hard,
        b"Primary" => PdfLightingScheme::Primary,
        b"Blue" => PdfLightingScheme::Blue,
        b"Red" => PdfLightingScheme::Red,
        b"Green" => PdfLightingScheme::Green,
        b"Cube" => PdfLightingScheme::Cube,
        b"CAD" => PdfLightingScheme::Cad,
        b"Headlamp" => PdfLightingScheme::Headlamp,
        other => PdfLightingScheme::Other(String::from_utf8_lossy(other).into_owned()),
    })
}

fn parse_cross_section_dict(
    doc: &PdfDoc<'_, '_>,
    object_id: Option<PdfObjId>,
    dict: &PdfDict,
) -> Pdf3dCrossSection {
    let center = doc
        .resolve_dict_entry(dict, b"C")
        .and_then(|o| parse_f64_array::<3>(doc, &o));
    let orientation = doc
        .resolve_dict_entry(dict, b"O")
        .and_then(|o| parse_opt_f64_array::<3>(doc, &o));
    let plane_opacity = doc.resolve_dict_entry(dict, b"PO").and_then(|o| o.as_f64());
    let plane_color = doc
        .resolve_dict_entry(dict, b"PC")
        .and_then(|o| parse_f64_array::<3>(doc, &o));
    let intersection_visible = doc
        .resolve_dict_entry(dict, b"IV")
        .and_then(|o| o.as_bool());
    let intersection_color = doc
        .resolve_dict_entry(dict, b"IC")
        .and_then(|o| parse_f64_array::<3>(doc, &o));
    Pdf3dCrossSection {
        object_id,
        center,
        orientation,
        plane_opacity,
        plane_color,
        intersection_visible,
        intersection_color,
    }
}

pub(crate) fn parse_f64_array<const N: usize>(
    doc: &PdfDoc<'_, '_>,
    obj: &PdfObj,
) -> Option<[f64; N]> {
    let arr = obj.as_array()?;
    if arr.len() != N {
        return None;
    }
    let mut out = [0.0_f64; N];
    for (slot, item) in out.iter_mut().zip(arr) {
        let resolved = doc.resolve(item)?;
        *slot = resolved.as_f64()?;
    }
    Some(out)
}

fn parse_opt_f64_array<const N: usize>(
    doc: &PdfDoc<'_, '_>,
    obj: &PdfObj,
) -> Option<[Option<f64>; N]> {
    let arr = obj.as_array()?;
    if arr.len() != N {
        return None;
    }
    let mut out = [None; N];
    for (slot, item) in out.iter_mut().zip(arr) {
        let resolved = doc.resolve(item)?;
        if resolved.is_null() {
            *slot = None;
        } else {
            *slot = Some(resolved.as_f64()?);
        }
    }
    Some(out)
}

/// Unit normal of a cross-section orientation; `None` when more than one
/// element of `orientation` is `null`.
fn section_normal(orientation: [Option<f64>; 3]) -> Option<UnitVector3> {
    let mut normal = match orientation {
        [None, Some(_), Some(_)] => [1.0, 0.0, 0.0],
        [Some(_), None, Some(_)] => [0.0, 1.0, 0.0],
        // Three numbers break the one-`null` rule; read them as rotations of
        // the Z axis, as the two-rotation form of a Z-normal plane does.
        [Some(_), Some(_), None | Some(_)] => [0.0, 0.0, 1.0],
        _ => return None,
    };
    for (axis, degrees) in orientation.into_iter().enumerate() {
        let Some(degrees) = degrees else {
            continue;
        };
        let (sin, cos) = degrees.to_radians().sin_cos();
        let [x, y, z] = normal;
        normal = match axis {
            0 => [x, y * cos - z * sin, y * sin + z * cos],
            1 => [x * cos + z * sin, y, z * cos - x * sin],
            _ => [x * cos - y * sin, x * sin + y * cos, z],
        };
    }
    let [x, y, z] = normal;
    UnitVector3::normalized(Vector3::new(x, y, z))
}

pub(crate) fn bump(count: &mut usize) {
    *count = count.checked_add(1).unwrap_or(*count);
}
