// SPDX-License-Identifier: Apache-2.0
//! Appearance, material, texture, sub-segment colour, occurrence override, and
//! display-state colour transfer from a [`SegmentTree`] and optional
//! `materials.xml` into CADIR.
//!
//! Colour precedence from highest to lowest is implemented once in
//! [`resolve_appearance`]:
//!
//! 1. Textures (attached as [`TextureRef`] assets over the diffuse colour,
//!    which remains as the fallback `base_color`).
//! 2. Active display-state override (`color` / `transmission`).
//! 3. Node colour / material (`~`, `"`, `defaultcolor`, `defaulttransmission`,
//!    or `materials.xml` node entry) with `R` face-colour lock precedence.
//! 4. Sub-segment (`bodyNsubM`) colour / material / `materials.xml` entry.
//! 5. Library body (`bodyN`) colour / material / indexed colour / `materials.xml`.
//!
//! `transmission` and `Transparency` use `0 = opaque, 1 = transparent`; CADIR
//! [`Color::a`] stores opacity (`1.0 - transmission`).

mod materials_xml;

use std::collections::{BTreeMap, BTreeSet};
use std::fmt::Write as _;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{
    Appearance, AppearanceBinding, AppearancePrecedence, AppearanceTarget, BumpMap, TextureAssetId,
    TextureMap2d, TextureRef,
};
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::design::configuration::{
    Arrangement, ArrangementAppearance, ArrangementKind, InstanceAppearance, Overrides,
};
use cadmpeg_ir::design::ids::ArrangementId;
use cadmpeg_ir::design::scope::DesignScope;
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::SurfaceGeometry;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, FaceId, IdentityKey, OccurrenceId,
    ProductDefinitionId,
};
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Fraction, Length};
use cadmpeg_ir::tessellation::{
    ColorAddressing, MeshColors, Meshed, Tessellation, TessellationId, TessellationMesh,
    TessellationTextureAssignment, TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::{Color, LoopBoundary};
use cadmpeg_ir::units::FinitePoint2;

use super::shape::decode_shell_with_attrs;
use super::structure::{canonical_include_path, Structure};
use super::tree::{
    for_each_option, image_media_type, latin1, ClaimedSide, RecordKind, SegmentId, SegmentTree,
    SlotKind, Span,
};
use super::walk::{Image, Material, MaterialValue, Record, RenderingOptions, Texture, Walker};
use crate::loss::EdrawingsLossCode;
use crate::mesh_brep::{MAX_POSITIONS, MAX_TRIANGLES};
use materials_xml::{MaterialsXml, XmlMaterial};

/// Operation name for charging emitted appearance records.
const ADMIT_APPEARANCE: &str = "edrawings_appearance";
/// Operation name for charging retained texture/mesh bytes.
const RETAIN_APPEARANCE: &str = "edrawings_appearance_bytes";
/// Prefix of library segment paths.
const LIBRARY_PREFIX: &str = "/include library/";
/// Prefix of relative library segment paths.
const RELATIVE_PREFIX: &str = "../";
/// Infix of library body segment paths.
const BODY_INFIX: &str = "/shared/body";
/// Display states container segment name.
const DISPLAY_STATES_SEGMENT: &str = "displaystates";
/// Child segment skipped when listing display-state components.
const NAME_SEGMENT: &str = "name";
/// Face geometry colour mask bit.
const FACE_MASK: u32 = 0x1;
/// Colour-lock selector bit covering faces in `R` attribute locks.
const FACE_LOCK_BIT: u32 = 0x1;
/// Plane-distance tolerance when matching shell triangles to emitted faces (mm).
const FACE_PLANE_TOL_MM: f64 = 0.01;
/// Minimum absolute dot product between triangle normal and face normal.
const FACE_NORMAL_COS: f64 = 0.995;
/// Tolerance for treating a transmission RGB triple as greyscale.
const GREY_EPS: f64 = 1.0e-6;
/// Tolerance for orthogonality and 2D-only texture matrices.
const MATRIX_EPS: f64 = 1.0e-4;
/// Maximum parameter width accepted when parsing shell attribute opcodes.
// resource-cap: MAX_ATTR_WIDTH = 2
const MAX_ATTR_WIDTH: u8 = 128;

/// One built body handed from the emitter.
pub(super) struct BuiltBody {
    pub(super) library_index: usize,
    pub(super) body_id: BodyId,
    pub(super) scope: String,
    pub(super) world: Option<[f32; 12]>,
}

/// One emitted occurrence handed from the emitter.
pub(super) struct EmittedOccurrence {
    pub(super) node_index: usize,
    pub(super) occurrence_id: OccurrenceId,
    pub(super) parent_node: Option<usize>,
}

/// Inputs for applying appearances after bodies and occurrences exist.
pub(super) struct AppearanceInputs<'a, 't> {
    pub(super) tree: &'t SegmentTree<'a>,
    pub(super) structure: &'t Structure,
    pub(super) materials_xml: Option<View<'a>>,
    pub(super) builds: &'t [BuiltBody],
    pub(super) occurrences: &'t [EmittedOccurrence],
    pub(super) root_definition: Option<ProductDefinitionId>,
}

/// Channel data gathered from a HSF `"` record.
#[derive(Debug, Default, Clone)]
struct ChannelData {
    diffuse_rgb: Option<[f64; 3]>,
    diffuse_texture: Option<String>,
    specular_rgb: Option<[f64; 3]>,
    mirror_rgb: Option<[f64; 3]>,
    transmission_rgb: Option<[f64; 3]>,
    emission_rgb: Option<[f64; 3]>,
    gloss: Option<f64>,
    index: Option<f64>,
}

/// Appearance records collected directly on one segment.
#[derive(Debug, Default, Clone)]
struct SegmentAppearance {
    face_colour: Option<[f64; 3]>,
    indexed_colour: Option<[f64; 3]>,
    material: ChannelData,
    default_colour: Option<[f64; 3]>,
    default_transmission: Option<f64>,
    face_colour_locked: bool,
    texture_matrix: Option<[f32; 12]>,
    texture_defs: Vec<(String, String)>,
    texture_uses: Vec<String>,
    style_refs: Vec<String>,
}

/// Candidate layers fed into the single precedence function [`resolve_appearance`].
#[derive(Debug, Default, Clone, Copy)]
struct LayerInputs<'a> {
    display_state: Option<(Option<[f64; 3]>, Option<f64>)>,
    node: Option<&'a SegmentAppearance>,
    node_xml: Option<&'a XmlMaterial>,
    sub: Option<&'a SegmentAppearance>,
    sub_xml: Option<&'a XmlMaterial>,
    body: Option<&'a SegmentAppearance>,
    body_xml: Option<&'a XmlMaterial>,
    /// Diffuse RGB fallback from the resolved body below an occurrence when a
    /// transparency-only override states no colour of its own.
    fallback_rgb: Option<[f64; 3]>,
}

/// Resolved appearance produced by [`resolve_appearance`].
#[derive(Debug, Clone)]
struct ResolvedAppearance {
    name: Option<String>,
    base_color: Option<Color>,
    properties: BTreeMap<NonBlankString, FiniteReal>,
    textures: Vec<TextureRef>,
    locked: bool,
    /// True when the result came from a layer above `body` / `sub`.
    has_override_colour: bool,
    /// True when a transmission or transparency value was explicitly provided.
    has_transmission: bool,
}

struct SubSegmentInfo {
    segment: SegmentId,
    name: String,
    slots: Vec<u32>,
}

struct DisplayStateInfo {
    config: Option<SegmentId>,
    name: String,
    entries: Vec<DisplayStateEntry>,
}

struct DisplayStateEntry {
    path: String,
    colour: Option<[f64; 3]>,
    transmission: Option<f64>,
}

struct ParsedImage<'a> {
    name: String,
    compression: u8,
    data: &'a [u8],
    alpha: Option<(u8, &'a [u8])>,
    reopened_id: Option<u32>,
}

/// Indexed segment tree data for appearance resolution.
struct TreeIndex<'a> {
    full_paths: Vec<String>,
    path_to_segment: BTreeMap<String, SegmentId>,
    seg_app: Vec<SegmentAppearance>,
    body_segments: Vec<Option<SegmentId>>,
    body_subs: Vec<Vec<SubSegmentInfo>>,
    states: Vec<DisplayStateInfo>,
    images: BTreeMap<String, ParsedImage<'a>>,
    texscale_overrides: usize,
}

/// Emitted appearance state holding deduplication caches.
struct Emitter {
    appearance_cache: BTreeMap<String, AppearanceId>,
    asset_cache: BTreeMap<String, AssetId>,
    texture_notes: BTreeSet<String>,
    next_binding: usize,
    next_arrangement: usize,
    admitted: u64,
}

/// Decoded face plane, 3D bounding box, and boundary loops for matching shell triangles.
struct FaceGeom {
    ir_index: usize,
    id: FaceId,
    origin: [f64; 3],
    normal: [f64; 3],
    u_axis: [f64; 3],
    v_axis: [f64; 3],
    bbox_min: [f64; 3],
    bbox_max: [f64; 3],
    loops: Vec<Vec<[f64; 2]>>,
}

/// Precomputed topology index so multi-body face matching stays linear.
struct GeometryIndex {
    body_faces: BTreeMap<String, Vec<usize>>,
    face_loops: BTreeMap<String, Vec<usize>>,
    vertices: BTreeMap<String, [f64; 3]>,
    edges: BTreeMap<String, (String, String)>,
    coedges: BTreeMap<String, (String, cadmpeg_ir::topology::Sense)>,
    surfaces: BTreeMap<String, ([f64; 3], [f64; 3])>,
}

/// One texture reference ready to attach to an appearance.
struct ResolvedTexture {
    asset_id: AssetId,
    texture_ref: TextureRef,
}

/// Applies all appearance, material, texture, sub-segment, occurrence, and
/// display-state data from `inputs` to `ir`.
pub(super) fn apply(
    ctx: &DecodeContext<'_>,
    inputs: &AppearanceInputs<'_, '_>,
    ir: &mut CadIr,
    claimed: &mut ClaimedSide,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let xml = match inputs.materials_xml {
        Some(view) => {
            let (table, warning) = materials_xml::parse(ctx, view)?;
            if let Some(reason) = warning {
                losses.push(
                    EdrawingsLossCode::AppearanceMaterialsUnreadable.note(format!(
                        "materials.xml could not be read and was ignored: {reason}"
                    )),
                );
            }
            table
        }
        None => MaterialsXml::default(),
    };
    let index = index_tree(inputs.tree, inputs.structure);
    let mut emitter = Emitter {
        appearance_cache: BTreeMap::new(),
        asset_cache: BTreeMap::new(),
        texture_notes: BTreeSet::new(),
        next_binding: ir.model.appearance_bindings.len(),
        next_arrangement: ir.design.arrangements.len(),
        admitted: u64_from_index(ir.entity_count()),
    };

    // Map active display-state entries by path suffix for fast occurrence lookup.
    let active_state_entries = build_active_state_map(&index, inputs.structure);
    let body_by_path: BTreeMap<&str, usize> = inputs
        .structure
        .bodies
        .iter()
        .enumerate()
        .map(|(i, b)| (b.path.as_str(), i))
        .collect();

    // Track resolved body appearance per library body index so occurrence
    // bindings know whether an override actually differs from the body.
    let body_indices: BTreeMap<String, usize> = ir
        .geometry
        .bodies
        .iter()
        .enumerate()
        .map(|(i, b)| (b.id.as_str().to_owned(), i))
        .collect();
    let mut geom_index: Option<GeometryIndex> = None;
    let mut body_resolved: BTreeMap<usize, ResolvedAppearance> = BTreeMap::new();
    let mut body_has_diff_subs: BTreeMap<usize, bool> = BTreeMap::new();
    let mut reduced_sub_faces = 0_usize;
    let mut reduced_sub_bodies = 0_usize;
    let mut dropped_overrides = index.texscale_overrides;

    for build in inputs.builds {
        let Some(library) = inputs.structure.bodies.get(build.library_index) else {
            continue;
        };
        let body_seg = index
            .body_segments
            .get(build.library_index)
            .copied()
            .flatten();
        let body_app = body_seg.and_then(|seg| index.seg_app.get(seg.0));
        let body_xml = xml.body(&library.path);
        let body_tex =
            resolve_segment_textures(ctx, &index, body_seg, body_xml, ir, claimed, &mut emitter)?;
        let body_layers = LayerInputs {
            body: body_app,
            body_xml,
            // Single-part files have no occurrence record, so node overrides
            // fold straight into the lone body.
            display_state: if inputs.occurrences.is_empty() && inputs.builds.len() == 1 {
                single_node_display_state(&index, inputs.structure, &active_state_entries)
            } else {
                None
            },
            node: if inputs.occurrences.is_empty() && inputs.builds.len() == 1 {
                single_node_seg(&index, inputs.structure)
            } else {
                None
            },
            node_xml: if inputs.occurrences.is_empty() && inputs.builds.len() == 1 {
                single_node_xml(&index, inputs.structure, &xml)
            } else {
                None
            },
            ..LayerInputs::default()
        };
        let resolved_body = resolve_appearance(
            body_layers,
            body_tex.iter().map(|t| t.texture_ref.clone()).collect(),
        );
        if let Some(&bi) = body_indices.get(build.body_id.as_str()) {
            if let Some(body) = ir.geometry.bodies.get_mut(bi) {
                body.color = resolved_body.base_color;
            }
        }
        if resolved_body.base_color.is_some()
            || resolved_body.name.is_some()
            || !resolved_body.properties.is_empty()
            || !resolved_body.textures.is_empty()
        {
            let app_id = emitter.intern_appearance(ctx, ir, &resolved_body)?;
            emitter.bind(
                ctx,
                ir,
                AppearanceTarget::Body(build.body_id.clone()),
                app_id,
                None,
                None,
            )?;
        }

        // Resolve sub-segment colours and textures for this body.
        let subs = index
            .body_subs
            .get(build.library_index)
            .map_or(&[][..], Vec::as_slice);
        let mut sub_resolved: Vec<(&SubSegmentInfo, ResolvedAppearance, Vec<ResolvedTexture>)> =
            Vec::new();
        let mut any_diff_sub = false;
        for sub in subs {
            if sub.slots.is_empty() {
                continue;
            }
            let sub_app = index.seg_app.get(sub.segment.0);
            let sub_xml = xml.sub(&library.path, &sub.name);
            let sub_tex = resolve_segment_textures(
                ctx,
                &index,
                Some(sub.segment),
                sub_xml,
                ir,
                claimed,
                &mut emitter,
            )?;
            let layers = LayerInputs {
                sub: sub_app,
                sub_xml,
                body: body_app,
                body_xml,
                ..LayerInputs::default()
            };
            let resolved = resolve_appearance(
                layers,
                if sub_tex.is_empty() {
                    body_tex.iter().map(|t| t.texture_ref.clone()).collect()
                } else {
                    sub_tex.iter().map(|t| t.texture_ref.clone()).collect()
                },
            );
            let differs_colour = resolved.base_color != resolved_body.base_color;
            let differs_tex = !sub_tex.is_empty() && body_tex.is_empty();
            if differs_colour || differs_tex {
                any_diff_sub = true;
            }
            sub_resolved.push((sub, resolved, sub_tex));
        }

        body_has_diff_subs.insert(build.library_index, any_diff_sub);
        body_resolved.insert(build.library_index, resolved_body.clone());

        let needs_mesh_textures =
            !body_tex.is_empty() || sub_resolved.iter().any(|(_, _, tex)| !tex.is_empty());
        let needs_face_or_mesh_colours = sub_resolved
            .iter()
            .any(|(_, res, _)| res.base_color != resolved_body.base_color);

        if needs_face_or_mesh_colours || needs_mesh_textures {
            if needs_face_or_mesh_colours && geom_index.is_none() {
                geom_index = Some(GeometryIndex::build(ir));
            }
            let details = BodyDetails {
                tree: inputs.tree,
                unit_scale: inputs.structure.unit_scale,
                build,
                body_app: &resolved_body,
                body_tex: &body_tex,
                subs: &sub_resolved,
                assign_colours: needs_face_or_mesh_colours,
                assign_textures: needs_mesh_textures,
                geom_index: geom_index.as_ref(),
            };
            let (reduced, mesh) = apply_body_details(ctx, &details, ir, &mut emitter)?;
            if reduced > 0 {
                reduced_sub_bodies += 1;
                reduced_sub_faces += reduced;
            }
            if let Some(tessellation) = mesh {
                if let Some(existing) = ir
                    .model
                    .tessellations
                    .iter_mut()
                    .find(|t| t.id == tessellation.id)
                {
                    *existing = tessellation;
                } else {
                    ir.model.tessellations.push(tessellation);
                    ctx.admit_entities(
                        u64_from_index(ir.entity_count()),
                        &mut emitter.admitted,
                        ADMIT_APPEARANCE,
                    )?;
                }
            }
        }
    }

    if reduced_sub_faces > 0 {
        losses.push(EdrawingsLossCode::AppearanceFaceColourReduced.note(format!(
            "{reduced_sub_faces} face group colours in {reduced_sub_bodies} bodies could not be \
             mapped to faces or a display mesh"
        )));
    }

    // Occurrence-level colour and transparency overrides without copying geometry.
    let occ_by_node: BTreeMap<usize, &EmittedOccurrence> = inputs
        .occurrences
        .iter()
        .map(|occ| (occ.node_index, occ))
        .collect();
    for occ in inputs.occurrences {
        let Some(node) = inputs.structure.nodes.get(occ.node_index) else {
            continue;
        };
        let node_seg = Some(node.seg_id);
        let node_app = index.seg_app.get(node.seg_id.0);
        let node_xml = index
            .full_paths
            .get(node.seg_id.0)
            .and_then(|path| xml.node(path));
        let display_state = active_state_entries
            .get(node.includes_path.as_str())
            .or_else(|| active_state_entries.get(node.segment.as_str()))
            .copied()
            .filter(|(rgb, tr)| rgb.is_some() || tr.is_some());
        if display_state.is_none()
            && node_app.is_none_or(|a| {
                a.face_colour.is_none()
                    && a.material.diffuse_rgb.is_none()
                    && a.default_colour.is_none()
                    && a.default_transmission.is_none()
                    && a.material.transmission_rgb.is_none()
                    && a.indexed_colour.is_none()
            })
            && node_xml.is_none_or(|x| x.colour().is_none() && x.transparency.is_none())
        {
            continue;
        }
        let occ_body_indices: Vec<usize> = node
            .body_paths
            .iter()
            .filter_map(|path| body_by_path.get(path.as_str()).copied())
            .collect();
        let fallback_rgb = occ_body_indices
            .iter()
            .find_map(|&i| body_resolved.get(&i)?.base_color)
            .map(|c| [c.r(), c.g(), c.b()]);
        let node_tex =
            resolve_segment_textures(ctx, &index, node_seg, node_xml, ir, claimed, &mut emitter)?;
        let resolved = resolve_appearance(
            LayerInputs {
                display_state,
                node: node_app,
                node_xml,
                fallback_rgb,
                ..LayerInputs::default()
            },
            node_tex.iter().map(|t| t.texture_ref.clone()).collect(),
        );
        if !resolved.has_override_colour
            && !resolved.has_transmission
            && resolved.textures.is_empty()
        {
            continue;
        }
        let same_as_all_bodies = !occ_body_indices.is_empty()
            && occ_body_indices.iter().all(|&i| {
                let has_diff_subs = body_has_diff_subs.get(&i).copied().unwrap_or(false);
                body_resolved.get(&i).is_some_and(|body| {
                    body.base_color == resolved.base_color
                        && body.properties == resolved.properties
                        && resolved.textures.is_empty()
                        && !(resolved.locked && has_diff_subs)
                })
            });
        if same_as_all_bodies {
            continue;
        }
        let app_id = emitter.intern_appearance(ctx, ir, &resolved)?;
        let precedence = if resolved.locked {
            AppearancePrecedence::Outer
        } else {
            AppearancePrecedence::Nearest
        };
        emitter.bind(
            ctx,
            ir,
            AppearanceTarget::Occurrence(occ.occurrence_id.clone()),
            app_id,
            Some(precedence),
            Some(node.segment.clone()),
        )?;
    }

    // Non-current display states: emit into `ir.design.arrangements` when they
    // belong to the active configuration and have a valid occurrence path; count
    // the rest in one loss note.
    dropped_overrides += emit_non_current_states(
        ctx,
        inputs.structure,
        &index,
        &occ_by_node,
        inputs.root_definition.as_ref(),
        ir,
        &mut emitter,
    )?;
    if dropped_overrides > 0 {
        losses.push(EdrawingsLossCode::AppearanceOverrideDropped.note(format!(
            "{dropped_overrides} display-state appearance overrides could not be transferred"
        )));
    }
    if !emitter.texture_notes.is_empty() {
        let reasons: Vec<String> = emitter.texture_notes.iter().cloned().collect();
        losses.push(EdrawingsLossCode::AppearanceTextureReduced.note(reasons.join("; ")));
    }
    Ok(())
}

/// Single precedence rule resolving layers into a neutral appearance.
///
/// Order: `display_state` -> `node` (`~`, `"`, `defaultcolor`, indexed,
/// `materials.xml`) -> `sub` -> `body`. Textures are passed in separately and
/// always remain attached over the diffuse colour. Transparency is inverted to
/// opacity (`Color.a = 1.0 - transmission`).
fn resolve_appearance(layers: LayerInputs<'_>, textures: Vec<TextureRef>) -> ResolvedAppearance {
    let locked = layers.node.is_some_and(|n| n.face_colour_locked);

    let (rgb, scope_transmission, has_override_colour) =
        if let Some((Some(c), tr)) = layers.display_state {
            let fallback_tr = tr
                .or_else(|| layer_transmission(layers.node, layers.node_xml, true))
                .or(Some(0.0));
            (Some(c), fallback_tr, true)
        } else if let Some((None, Some(tr))) = layers.display_state {
            let rgb = layer_rgb(layers.node, layers.node_xml, true)
                .or_else(|| layer_rgb(layers.sub, layers.sub_xml, false))
                .or_else(|| layer_rgb(layers.body, layers.body_xml, false))
                .or(layers.fallback_rgb);
            (rgb, Some(tr), true)
        } else if let Some(c) = layer_rgb(layers.node, layers.node_xml, true) {
            let tr = layer_transmission(layers.node, layers.node_xml, true).or(Some(0.0));
            (Some(c), tr, true)
        } else if let Some(tr) = layer_transmission(layers.node, layers.node_xml, true) {
            let rgb = layer_rgb(layers.sub, layers.sub_xml, false)
                .or_else(|| layer_rgb(layers.body, layers.body_xml, false))
                .or(layers.fallback_rgb);
            (rgb, Some(tr), false)
        } else if let Some(c) = layer_rgb(layers.sub, layers.sub_xml, false) {
            let tr = layer_transmission(layers.sub, layers.sub_xml, false).or(Some(0.0));
            (Some(c), tr, false)
        } else if let Some(c) = layer_rgb(layers.body, layers.body_xml, false) {
            let tr = layer_transmission(layers.body, layers.body_xml, false).or(Some(0.0));
            (Some(c), tr, false)
        } else {
            let tr = layer_transmission(layers.sub, layers.sub_xml, false)
                .or_else(|| layer_transmission(layers.body, layers.body_xml, false));
            (tr.and(layers.fallback_rgb), tr, false)
        };

    let has_transmission = layers.display_state.is_some_and(|(_, tr)| tr.is_some())
        || layer_transmission(layers.node, layers.node_xml, true).is_some()
        || layer_transmission(layers.sub, layers.sub_xml, false).is_some()
        || layer_transmission(layers.body, layers.body_xml, false).is_some();

    let opacity = (1.0 - scope_transmission.unwrap_or(0.0)).clamp(0.0, 1.0);
    let base_color = rgb.and_then(|[r, g, b]| {
        Color::new(
            r.clamp(0.0, 1.0),
            g.clamp(0.0, 1.0),
            b.clamp(0.0, 1.0),
            opacity,
        )
    });

    let mut properties = BTreeMap::new();
    let channels = [layers.node, layers.sub, layers.body]
        .into_iter()
        .flatten()
        .map(|s| &s.material);
    for ch in channels {
        insert_rgb_props(&mut properties, "specular", ch.specular_rgb);
        insert_rgb_props(&mut properties, "mirror", ch.mirror_rgb);
        insert_rgb_props(&mut properties, "emission", ch.emission_rgb);
        if let Some(tr) = ch.transmission_rgb {
            let grey = (tr[0] - tr[1]).abs() < GREY_EPS && (tr[1] - tr[2]).abs() < GREY_EPS;
            if !grey || base_color.is_none() {
                insert_rgb_props(&mut properties, "transmission", Some(tr));
            }
        }
        insert_prop(&mut properties, "gloss", ch.gloss);
        insert_prop(&mut properties, "index_of_refraction", ch.index);
    }

    let xml_source = layers.node_xml.or(layers.sub_xml).or(layers.body_xml);
    let name = [layers.node_xml, layers.sub_xml, layers.body_xml]
        .into_iter()
        .flatten()
        .find_map(|x| x.material_name.clone());
    if let Some(xml) = xml_source {
        insert_prop(&mut properties, "ambient", xml.ambient);
        insert_prop(&mut properties, "diffuse", xml.diffuse);
        insert_prop(&mut properties, "emission", xml.emission);
        insert_prop(&mut properties, "shininess", xml.shininess);
        insert_prop(&mut properties, "specular", xml.specular);
        insert_prop(&mut properties, "transparency", xml.transparency);
        insert_prop(&mut properties, "reflectivity", xml.reflectivity);
        insert_prop(&mut properties, "color_mix", xml.color_mix);
        insert_prop(&mut properties, "face_width", xml.face_width);
        insert_prop(
            &mut properties,
            "bump_strength_mm",
            xml.bump_strength
                .map(|m| m * super::shape::MILLIMETRES_PER_METRE),
        );
        insert_prop(
            &mut properties,
            "displacement_distance_mm",
            xml.displacement_distance
                .map(|m| m * super::shape::MILLIMETRES_PER_METRE),
        );
    }

    ResolvedAppearance {
        name,
        base_color,
        properties,
        textures,
        locked,
        has_override_colour,
        has_transmission,
    }
}

fn layer_rgb(
    seg: Option<&SegmentAppearance>,
    xml: Option<&XmlMaterial>,
    include_default: bool,
) -> Option<[f64; 3]> {
    seg.and_then(|s| {
        s.face_colour
            .or(s.material.diffuse_rgb)
            .or_else(|| include_default.then_some(s.default_colour).flatten())
            .or(s.indexed_colour)
    })
    .or_else(|| xml.and_then(XmlMaterial::colour))
}

fn layer_transmission(
    seg: Option<&SegmentAppearance>,
    xml: Option<&XmlMaterial>,
    include_default: bool,
) -> Option<f64> {
    seg.and_then(|s| {
        transmission_scalar(s.material.transmission_rgb)
            .or_else(|| include_default.then_some(s.default_transmission).flatten())
    })
    .or_else(|| xml.and_then(|x| x.transparency))
}

fn transmission_scalar(rgb: Option<[f64; 3]>) -> Option<f64> {
    let [r, g, b] = rgb?;
    Some(((r + g + b) / 3.0).clamp(0.0, 1.0))
}

fn insert_prop(map: &mut BTreeMap<NonBlankString, FiniteReal>, key: &str, value: Option<f64>) {
    let Some(value) = value.and_then(FiniteReal::new) else {
        return;
    };
    let Some(name) = NonBlankString::new(key.to_owned()) else {
        return;
    };
    map.entry(name).or_insert(value);
}

fn insert_rgb_props(
    map: &mut BTreeMap<NonBlankString, FiniteReal>,
    prefix: &str,
    rgb: Option<[f64; 3]>,
) {
    let Some([r, g, b]) = rgb else {
        return;
    };
    insert_prop(map, &format!("{prefix}.r"), Some(r));
    insert_prop(map, &format!("{prefix}.g"), Some(g));
    insert_prop(map, &format!("{prefix}.b"), Some(b));
}

fn index_tree<'a>(tree: &'a SegmentTree<'a>, structure: &Structure) -> TreeIndex<'a> {
    let mut index = TreeIndex {
        full_paths: vec![String::new(); tree.segments.len()],
        path_to_segment: BTreeMap::new(),
        seg_app: vec![SegmentAppearance::default(); tree.segments.len()],
        body_segments: vec![None; structure.bodies.len()],
        body_subs: (0..structure.bodies.len()).map(|_| Vec::new()).collect(),
        states: Vec::new(),
        images: BTreeMap::new(),
        texscale_overrides: 0,
    };
    let mut body_by_path: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, body) in structure.bodies.iter().enumerate() {
        body_by_path.entry(body.path.as_str()).or_insert(i);
    }
    let mut visit = VisitState {
        tree,
        header_include_path: structure.header_include_path.as_deref(),
        body_by_path: &body_by_path,
        path_stack: Vec::new(),
        palette: Vec::new(),
        index: &mut index,
    };
    visit_index(&mut visit, tree.root(), "", VisitScope::default());

    // Collect images stored in reopened side-object scopes (`s`).
    for object in tree.reopened.values() {
        for record in &object.records {
            if let RecordKind::Image(span) = record.kind {
                if let Some(image) = parse_image(tree, span, Some(object.id)) {
                    index.images.entry(image.name.clone()).or_insert(image);
                }
            }
        }
    }
    index
}

struct VisitState<'a, 't, 'b> {
    tree: &'a SegmentTree<'a>,
    header_include_path: Option<&'b str>,
    body_by_path: &'b BTreeMap<&'b str, usize>,
    path_stack: Vec<&'a str>,
    palette: Vec<[u8; 3]>,
    index: &'t mut TreeIndex<'a>,
}

#[derive(Default, Clone, Copy)]
struct VisitScope {
    enclosing_body: Option<usize>,
    enclosing_sub: Option<usize>,
    enclosing_config: Option<SegmentId>,
    enclosing_ds: Option<SegmentId>,
    enclosing_state: Option<usize>,
    is_display_state_comp: bool,
}

fn visit_index(
    visit: &mut VisitState<'_, '_, '_>,
    seg_id: SegmentId,
    parent_path: &str,
    scope: VisitScope,
) {
    let VisitScope {
        enclosing_body,
        enclosing_sub,
        enclosing_config,
        enclosing_ds,
        enclosing_state,
        is_display_state_comp,
    } = scope;
    let tree = visit.tree;
    let Some(segment) = tree.segment(seg_id) else {
        return;
    };
    let is_root = seg_id == tree.root();
    let full_path = if is_root {
        String::new()
    } else if parent_path.is_empty() {
        segment.name.clone()
    } else {
        format!("{parent_path}/{}", segment.name)
    };
    if !is_root {
        if let Some(slot) = visit.index.full_paths.get_mut(seg_id.0) {
            slot.clone_from(&full_path);
        }
        visit
            .index
            .path_to_segment
            .entry(full_path.clone())
            .or_insert(seg_id);
    }

    let config = if !is_root && segment.name.starts_with("config") && enclosing_config.is_none() {
        Some(seg_id)
    } else {
        enclosing_config
    };

    let body = if !is_root
        && (segment.name.starts_with(LIBRARY_PREFIX) || segment.name.starts_with(RELATIVE_PREFIX))
        && segment.name.contains(BODY_INFIX)
        && enclosing_body.is_none()
    {
        let canonical =
            canonical_include_path(&segment.name, &visit.path_stack, visit.header_include_path);
        if let Some(&b_idx) = visit.body_by_path.get(canonical.as_str()) {
            if let Some(slot) = visit.index.body_segments.get_mut(b_idx) {
                *slot = slot.or(Some(seg_id));
            }
            Some(b_idx)
        } else {
            enclosing_body
        }
    } else {
        enclosing_body
    };

    let sub = if let (Some(b_idx), true) = (enclosing_body, enclosing_sub.is_none()) {
        if segment.name.ends_with("texturedefs") {
            None
        } else if let Some(subs) = visit.index.body_subs.get_mut(b_idx) {
            let s_idx = subs.len();
            subs.push(SubSegmentInfo {
                segment: seg_id,
                name: segment.name.clone(),
                slots: Vec::new(),
            });
            Some(s_idx)
        } else {
            None
        }
    } else {
        enclosing_sub
    };

    let ds = if !is_root && segment.name == DISPLAY_STATES_SEGMENT {
        Some(seg_id)
    } else {
        enclosing_ds
    };
    let state = if !is_root && enclosing_ds.is_some() && enclosing_state.is_none() {
        let s_idx = visit.index.states.len();
        visit.index.states.push(DisplayStateInfo {
            config,
            name: segment.name.clone(),
            entries: Vec::new(),
        });
        Some(s_idx)
    } else {
        enclosing_state
    };
    let is_comp = is_display_state_comp
        || (!is_root && enclosing_state.is_some() && segment.name != NAME_SEGMENT);

    for record in &segment.records {
        match record.kind {
            RecordKind::ColourMap { count, colours, .. } => {
                visit.palette.clear();
                let mut view = View::over_retained(colours);
                for _ in 0..count {
                    if let (Some(r), Some(g), Some(b)) = (view.u8(), view.u8(), view.u8()) {
                        visit.palette.push([r, g, b]);
                    }
                }
            }
            RecordKind::Colour { mask, rgb } => {
                if mask & FACE_MASK != 0 {
                    if let Some(app) = visit.index.seg_app.get_mut(seg_id.0) {
                        app.face_colour = app.face_colour.or(Some(rgb_u8_to_f64(rgb)));
                    }
                }
            }
            RecordKind::ColourByIndex { mask, index: ci } => {
                if mask & FACE_MASK != 0 {
                    if let Some(&rgb) = visit.palette.get(usize::from(ci)) {
                        if let Some(app) = visit.index.seg_app.get_mut(seg_id.0) {
                            app.indexed_colour = app.indexed_colour.or(Some(rgb_u8_to_f64(rgb)));
                        }
                    }
                }
            }
            RecordKind::Material(mat) => {
                if let Some(app) = visit.index.seg_app.get_mut(seg_id.0) {
                    apply_material_record(&mat, app);
                }
            }
            RecordKind::RenderingOptions(ro) => {
                if rendering_locks_face_colour(&ro) {
                    if let Some(app) = visit.index.seg_app.get_mut(seg_id.0) {
                        app.face_colour_locked = true;
                    }
                }
            }
            RecordKind::TextureMatrix(m) => {
                if let Some(app) = visit.index.seg_app.get_mut(seg_id.0) {
                    app.texture_matrix = app.texture_matrix.or(Some(m));
                }
            }
            RecordKind::Texture(span) => {
                if let Some(tex) = parse_texture(tree, span) {
                    if let Some(app) = visit.index.seg_app.get_mut(seg_id.0) {
                        app.texture_defs.push(tex);
                    }
                }
            }
            RecordKind::Image(span) => {
                if let Some(img) = parse_image(tree, span, None) {
                    visit.index.images.entry(img.name.clone()).or_insert(img);
                }
            }
            RecordKind::Style { path, .. } => {
                if let Some(app) = visit.index.seg_app.get_mut(seg_id.0) {
                    app.style_refs.push(latin1(path));
                }
            }
            RecordKind::UserOption(_) | RecordKind::UserOptionWide(_) => {
                handle_user_option(record.kind, seg_id, is_comp, state, visit.index);
            }
            RecordKind::Slot {
                id,
                kind: SlotKind::Shell,
                ..
            } => {
                if let (Some(b_idx), Some(s_idx)) = (body, sub) {
                    if let Some(sub_info) = visit
                        .index
                        .body_subs
                        .get_mut(b_idx)
                        .and_then(|v| v.get_mut(s_idx))
                    {
                        sub_info.slots.push(id);
                    }
                }
            }
            _ => {}
        }
    }

    let next_scope = VisitScope {
        enclosing_body: body,
        enclosing_sub: sub,
        enclosing_config: config,
        enclosing_ds: ds,
        enclosing_state: state,
        is_display_state_comp: is_comp,
    };
    if !is_root {
        visit.path_stack.push(segment.name.as_str());
    }
    for &child in &segment.children {
        visit_index(visit, child, &full_path, next_scope);
    }
    if !is_root {
        visit.path_stack.pop();
    }
}

fn handle_user_option(
    kind: RecordKind<'_>,
    seg_id: SegmentId,
    is_comp: bool,
    state: Option<usize>,
    index: &mut TreeIndex<'_>,
) {
    if is_comp {
        if let Some(s_idx) = state {
            let mut path = String::new();
            let mut colour = None;
            let mut transmission = None;
            let mut has_texscale = false;
            for_each_option(kind, |key, value, _| match key {
                "path" => value.clone_into(&mut path),
                "color" => colour = parse_rgb_floats(value),
                "transmission" => transmission = parse_unit_float(value),
                "texscaleu" | "texscalev" => has_texscale = true,
                _ => {}
            });
            if has_texscale {
                index.texscale_overrides += 1;
            }
            if !path.is_empty() && (colour.is_some() || transmission.is_some()) {
                if let Some(st) = index.states.get_mut(s_idx) {
                    st.entries.push(DisplayStateEntry {
                        path,
                        colour,
                        transmission,
                    });
                }
            }
        }
        return;
    }
    if let Some(app) = index.seg_app.get_mut(seg_id.0) {
        for_each_option(kind, |key, value, _| match key {
            "defaultcolor" => {
                app.default_colour = app.default_colour.or(parse_rgb_floats(value));
            }
            "defaulttransmission" => {
                app.default_transmission = app.default_transmission.or(parse_unit_float(value));
            }
            _ => {}
        });
    }
}

fn apply_material_record(mat: &Material<'_>, app: &mut SegmentAppearance) {
    if mat.mask & FACE_MASK == 0 {
        return;
    }
    if let Some(diffuse) = mat.diffuse {
        match diffuse {
            MaterialValue::Rgb(rgb) => {
                app.material.diffuse_rgb = app.material.diffuse_rgb.or(Some(rgb_u8_to_f64(rgb)));
            }
            MaterialValue::Text(bytes) => {
                let text = latin1(bytes);
                if let Some(rgb) = parse_diffuse_text_colour(&text) {
                    app.material.diffuse_rgb = app.material.diffuse_rgb.or(Some(rgb));
                }
                if let Some(tex) = parse_diffuse_texture_name(&text) {
                    if !app.texture_uses.contains(&tex) {
                        app.texture_uses.push(tex.clone());
                    }
                    if app.material.diffuse_texture.is_none() {
                        app.material.diffuse_texture = Some(tex);
                    }
                }
            }
        }
    }
    if let Some(MaterialValue::Rgb(rgb)) = mat.specular {
        app.material.specular_rgb = app.material.specular_rgb.or(Some(rgb_u8_to_f64(rgb)));
    }
    if let Some(MaterialValue::Rgb(rgb)) = mat.mirror {
        app.material.mirror_rgb = app.material.mirror_rgb.or(Some(rgb_u8_to_f64(rgb)));
    }
    if let Some(MaterialValue::Rgb(rgb)) = mat.transmission {
        app.material.transmission_rgb = app.material.transmission_rgb.or(Some(rgb_u8_to_f64(rgb)));
    }
    if let Some(MaterialValue::Rgb(rgb)) = mat.emission {
        app.material.emission_rgb = app.material.emission_rgb.or(Some(rgb_u8_to_f64(rgb)));
    }
    if let Some(gloss) = mat.gloss {
        if gloss.is_finite() {
            app.material.gloss = app.material.gloss.or(Some(f64::from(gloss)));
        }
    }
    if let Some(index) = mat.index {
        if index.is_finite() {
            app.material.index = app.material.index.or(Some(f64::from(index)));
        }
    }
}

/// Parses `diffuse color=(r=.. g=.. b=..)` or backtick form in `0..=1`.
fn parse_diffuse_text_colour(text: &str) -> Option<[f64; 3]> {
    let (_, rest) = text.split_once("diffuse color=")?;
    let mut channels = [None; 3];
    for token in rest.split(|c: char| c.is_whitespace() || matches!(c, '(' | ')' | '`' | ',')) {
        for (slot, key) in channels.iter_mut().zip(["r=", "g=", "b="]) {
            if let Some(number) = token.strip_prefix(key) {
                *slot = number.parse::<f64>().ok().filter(|v| v.is_finite());
            }
        }
        if token.starts_with("diffuse") && !token.starts_with("diffuse color") {
            break;
        }
    }
    let [Some(r), Some(g), Some(b)] = channels else {
        return None;
    };
    Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)])
}

/// Parses `diffuse texture=(name)` or `texturename_<name>`.
fn parse_diffuse_texture_name(text: &str) -> Option<String> {
    if let Some((_, rest)) = text.split_once("diffuse texture=") {
        let rest = rest.trim_start();
        let raw = if let Some(inner) = rest.strip_prefix('(') {
            inner.split(')').next()?
        } else {
            rest.split(',').next()?
        };
        let name = raw.trim();
        if !name.is_empty() {
            return Some(name.to_owned());
        }
    }
    text.strip_prefix("texturename_")
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(str::to_owned)
}

/// Reads the colour-lock bitmask from `RenderingOptions.operands`.
fn rendering_locks_face_colour(ro: &RenderingOptions<'_>) -> bool {
    let mask = u32::try_from(ro.mask & 0xffff_ffff).unwrap_or(0);
    let value = u32::try_from(ro.value & 0xffff_ffff).unwrap_or(0);
    let active = mask & value;
    if active & 0x10_0000 == 0 {
        return false;
    }
    let mut view = View::over_retained(ro.operands);
    for bits in [0x3000_u32, 0xc_0000] {
        if mask & bits != 0 && view.take(1).is_none() {
            return false;
        }
    }
    if active & 0x20_0000 != 0 && view.take(4).is_none() {
        return false;
    }
    let (Some(locks), Some(locked)) = (view.u32_le(), view.u32_le()) else {
        return false;
    };
    if locks & locked & 4 == 0 {
        return false;
    }
    let (Some(cm), Some(cv)) = (view.u32_le(), view.u32_le()) else {
        return false;
    };
    (cm & cv & FACE_LOCK_BIT) != 0
}

fn parse_texture(tree: &SegmentTree<'_>, span: Span) -> Option<(String, String)> {
    let mut walker = Walker::new(View::over_retained(tree.slice(span)), tree.grammar);
    let Ok(Record::Texture(Texture { name, image, .. })) = walker.next() else {
        return None;
    };
    Some((latin1(name), latin1(image)))
}

fn parse_image<'a>(
    tree: &'a SegmentTree<'a>,
    span: Span,
    reopened_id: Option<u32>,
) -> Option<ParsedImage<'a>> {
    let mut walker = Walker::new(View::over_retained(tree.slice(span)), tree.grammar);
    let Ok(Record::Image(Image {
        name,
        compression,
        data,
        alpha,
        ..
    })) = walker.next()
    else {
        return None;
    };
    Some(ParsedImage {
        name: latin1(name),
        compression,
        data,
        alpha,
        reopened_id,
    })
}

fn rgb_u8_to_f64([r, g, b]: [u8; 3]) -> [f64; 3] {
    [
        f64::from(r) / 255.0,
        f64::from(g) / 255.0,
        f64::from(b) / 255.0,
    ]
}

fn parse_rgb_floats(value: &str) -> Option<[f64; 3]> {
    let mut iter = value
        .split_whitespace()
        .map(|part| part.parse::<f64>().ok().filter(|v| v.is_finite()));
    let (r, g, b) = (iter.next()??, iter.next()??, iter.next()??);
    Some([r.clamp(0.0, 1.0), g.clamp(0.0, 1.0), b.clamp(0.0, 1.0)])
}

fn parse_unit_float(value: &str) -> Option<f64> {
    value
        .trim()
        .parse::<f64>()
        .ok()
        .filter(|v| v.is_finite())
        .map(|v| v.clamp(0.0, 1.0))
}

fn build_active_state_map<'a>(
    index: &'a TreeIndex<'a>,
    structure: &Structure,
) -> BTreeMap<&'a str, (Option<[f64; 3]>, Option<f64>)> {
    let mut map = BTreeMap::new();
    for state in &index.states {
        if Some(&state.name) != structure.current_state.as_ref() {
            continue;
        }
        if structure.active_config.is_some()
            && state.config.is_some()
            && state.config != structure.active_config
        {
            continue;
        }
        for entry in &state.entries {
            let mut path = entry.path.as_str();
            loop {
                map.entry(path)
                    .or_insert((entry.colour, entry.transmission));
                let Some((_, suffix)) = path.split_once('/') else {
                    break;
                };
                path = suffix;
            }
        }
    }
    map
}

fn single_node_display_state(
    index: &TreeIndex<'_>,
    structure: &Structure,
    active_state: &BTreeMap<&str, (Option<[f64; 3]>, Option<f64>)>,
) -> Option<(Option<[f64; 3]>, Option<f64>)> {
    let node = structure.nodes.first()?;
    if let Some(&entry) = active_state.get(node.includes_path.as_str()) {
        return Some(entry);
    }
    let path = index.full_paths.get(node.seg_id.0)?;
    let leaf = path.rsplit('/').next().unwrap_or(path.as_str());
    active_state.get(leaf).copied()
}

fn single_node_seg<'a>(
    index: &'a TreeIndex<'a>,
    structure: &Structure,
) -> Option<&'a SegmentAppearance> {
    let node = structure.nodes.first()?;
    index.seg_app.get(node.seg_id.0)
}

fn single_node_xml<'a>(
    index: &TreeIndex<'_>,
    structure: &Structure,
    xml: &'a MaterialsXml,
) -> Option<&'a XmlMaterial> {
    let node = structure.nodes.first()?;
    let path = index.full_paths.get(node.seg_id.0)?;
    xml.node(path)
}

/// Returns whether `path` equals `suffix` or ends with `/{suffix}` on a whole
/// `/`-delimited path component boundary.
fn path_has_component_suffix(path: &str, suffix: &str) -> bool {
    let suffix = suffix.trim_matches('/');
    if suffix.is_empty() {
        return false;
    }
    path.strip_suffix(suffix)
        .is_some_and(|head| head.is_empty() || head.ends_with('/'))
}

/// Resolves a style path relative to `owner_path` inside the segment tree.
/// Matches exact normalized paths first, then whole-component relative suffixes
/// across the mounted include-library root (never partial name suffixes).
fn resolve_style_segment(
    index: &TreeIndex<'_>,
    owner_path: &str,
    style_path: &str,
) -> Option<SegmentId> {
    if !style_path.starts_with('/') {
        let direct = format!("{owner_path}/{style_path}");
        if let Some(&seg) = index.path_to_segment.get(&direct) {
            return Some(seg);
        }
    }
    let normalized = if style_path.starts_with('/') {
        style_path.trim_matches('/').to_owned()
    } else {
        let mut parts: Vec<&str> = owner_path.split('/').filter(|s| !s.is_empty()).collect();
        let mut leading_ups = 0_usize;
        for piece in style_path.split('/') {
            match piece {
                "" | "." => {}
                ".." => {
                    if parts.pop().is_none() {
                        leading_ups += 1;
                    }
                }
                name => parts.push(name),
            }
        }
        if leading_ups == 0 {
            parts.join("/")
        } else {
            let mut rel = Vec::with_capacity(leading_ups + parts.len());
            rel.resize(leading_ups, "..");
            rel.extend(parts);
            rel.join("/")
        }
    };
    if let Some(&seg) = index.path_to_segment.get(&normalized) {
        return Some(seg);
    }
    // Literal relative segments stored under an ancestor segment match by
    // whole `/`-delimited path components only.
    let mut clean_style = style_path;
    while let Some(rest) = clean_style.strip_prefix("../") {
        clean_style = rest;
    }
    let clean_style = clean_style.trim_matches('/');
    let mut clean_norm = normalized.as_str();
    while let Some(rest) = clean_norm.strip_prefix("../") {
        clean_norm = rest;
    }
    for candidate in [clean_style, clean_norm] {
        if let Some(&seg) = index
            .path_to_segment
            .iter()
            .find(|(path, _)| path_has_component_suffix(path, candidate))
            .map(|(_, seg)| seg)
        {
            return Some(seg);
        }
    }
    None
}

fn find_image_for_texture(
    index: &TreeIndex<'_>,
    seg_id: SegmentId,
    tex_name: &str,
) -> Option<String> {
    let app = index.seg_app.get(seg_id.0)?;
    for (name, img) in &app.texture_defs {
        if name == tex_name {
            return Some(img.clone());
        }
    }
    let owner_path = index.full_paths.get(seg_id.0).map_or("", String::as_str);
    for style in &app.style_refs {
        if let Some(target) = resolve_style_segment(index, owner_path, style) {
            if let Some(target_app) = index.seg_app.get(target.0) {
                for (name, img) in &target_app.texture_defs {
                    if name == tex_name {
                        return Some(img.clone());
                    }
                }
            }
        }
    }
    index
        .images
        .contains_key(tex_name)
        .then(|| tex_name.to_owned())
}

fn resolve_segment_textures(
    ctx: &DecodeContext<'_>,
    index: &TreeIndex<'_>,
    seg: Option<SegmentId>,
    xml: Option<&XmlMaterial>,
    ir: &mut CadIr,
    claimed: &mut ClaimedSide,
    emitter: &mut Emitter,
) -> Result<Vec<ResolvedTexture>, CodecError> {
    let Some(seg_id) = seg else {
        return Ok(Vec::new());
    };
    let Some(app) = index.seg_app.get(seg_id.0) else {
        return Ok(Vec::new());
    };
    let mut names = app.texture_uses.clone();
    if names.is_empty() {
        for (name, _) in &app.texture_defs {
            if !names.contains(name) {
                names.push(name.clone());
            }
        }
    }
    let mut out = Vec::new();
    for tex_name in names {
        let Some(img_name) = find_image_for_texture(index, seg_id, &tex_name) else {
            emitter
                .texture_notes
                .insert("referenced texture image is not embedded".to_owned());
            continue;
        };
        let Some(image) = index.images.get(&img_name) else {
            emitter
                .texture_notes
                .insert("referenced texture image is not embedded".to_owned());
            continue;
        };
        let asset_id = emitter.intern_image_asset(ctx, ir, image, claimed)?;
        let mapping = build_texture_mapping(
            app.texture_matrix.as_ref(),
            xml.and_then(|x| x.texture.as_ref()),
            &mut emitter.texture_notes,
        );
        let bump = build_bump(xml, &mut emitter.texture_notes);
        if xml.is_some_and(XmlMaterial::has_unmapped_texture_controls) {
            emitter.texture_notes.insert(
                "3D planar projection, stencil, displacement, or mirror texture metadata has no \
                 neutral field"
                    .to_owned(),
            );
        }
        out.push(ResolvedTexture {
            asset_id: asset_id.clone(),
            texture_ref: TextureRef {
                asset_guid: TextureAssetId::Asset(asset_id),
                slot: "generic_diffuse".to_owned(),
                schema: "UnifiedBitmapSchema".to_owned(),
                paths: vec![tex_name],
                urn: None,
                mapping,
                bump,
            },
        });
    }
    if out.is_empty() {
        if let Some(xml_tex) = xml.and_then(|x| x.texture.as_ref()) {
            if xml_tex.file_name.is_some() {
                emitter.texture_notes.insert(
                    "materials.xml names an external texture image that is not embedded".to_owned(),
                );
            }
        }
        if xml.is_some_and(|x| x.bump_texture_name.is_some()) {
            emitter.texture_notes.insert(
                "materials.xml names an external bump texture that is not embedded".to_owned(),
            );
        }
    }
    Ok(out)
}

fn build_texture_mapping(
    matrix: Option<&[f32; 12]>,
    xml_tex: Option<&materials_xml::XmlTexture>,
    notes: &mut BTreeSet<String>,
) -> TextureMap2d {
    let mut mapping = TextureMap2d {
        map_channel: None,
        uvw_source: None,
        u_offset: None,
        v_offset: None,
        u_scale: None,
        v_scale: None,
        rotation: None,
        repeat_u: None,
        repeat_v: None,
        real_world_offset_x: None,
        real_world_offset_y: None,
        real_world_scale_x: None,
        real_world_scale_y: None,
        coordinates: Some(cadmpeg_core::nonblank_const!("uv")),
    };
    if let Some(m) = matrix {
        let [r0, r1, r2, r3, r4, r5, r6, r7, _, tx, ty, _] = m.map(f64::from);
        let planar = r2.abs() <= MATRIX_EPS
            && r5.abs() <= MATRIX_EPS
            && r6.abs() <= MATRIX_EPS
            && r7.abs() <= MATRIX_EPS;
        let dot = r0 * r3 + r1 * r4;
        let u_scale = (r0 * r0 + r1 * r1).sqrt();
        let v_mag = (r3 * r3 + r4 * r4).sqrt();
        let det = r0 * r4 - r1 * r3;
        let v_scale = if det < 0.0 { -v_mag } else { v_mag };
        let rotation = r1.atan2(r0);
        if !planar || (u_scale > 0.0 && v_mag > 0.0 && dot.abs() > MATRIX_EPS * u_scale * v_mag) {
            notes.insert(
                "non-planar or sheared texture matrix cannot be represented exactly in 2D mapping"
                    .to_owned(),
            );
        }
        mapping.u_scale = FiniteReal::new(u_scale);
        mapping.v_scale = FiniteReal::new(v_scale);
        mapping.u_offset = FiniteReal::new(tx);
        mapping.v_offset = FiniteReal::new(ty);
        if rotation.abs() > MATRIX_EPS {
            mapping.rotation = Angle::new(rotation);
        }
        return mapping;
    }
    if let Some(tex) = xml_tex {
        if let Some([u, v]) = tex.scale {
            mapping.u_scale = FiniteReal::new(u);
            mapping.v_scale = FiniteReal::new(v);
        }
        if let Some([x, y]) = tex.trans {
            mapping.u_offset = FiniteReal::new(x);
            mapping.v_offset = FiniteReal::new(y);
        }
        if let Some(deg) = tex.angle_deg {
            if deg.abs() > MATRIX_EPS {
                mapping.rotation = Angle::new(deg.to_radians());
            }
        }
    }
    mapping
}

fn build_bump(xml: Option<&XmlMaterial>, notes: &mut BTreeSet<String>) -> Option<BumpMap> {
    let xml = xml?;
    xml.bump_texture_name.as_ref()?;
    notes.insert("materials.xml bump texture is not embedded".to_owned());
    Some(BumpMap {
        normal_map: xml.bump_is_normal_map,
        depth: xml
            .bump_strength
            .and_then(|m| Length::new(m * super::shape::MILLIMETRES_PER_METRE)),
        normal_scale: None,
    })
}

struct BodyDetails<'a, 't> {
    tree: &'t SegmentTree<'a>,
    unit_scale: f64,
    build: &'t BuiltBody,
    body_app: &'t ResolvedAppearance,
    body_tex: &'t [ResolvedTexture],
    subs: &'t [(&'t SubSegmentInfo, ResolvedAppearance, Vec<ResolvedTexture>)],
    assign_colours: bool,
    assign_textures: bool,
    geom_index: Option<&'t GeometryIndex>,
}

/// Applies sub-segment colours (to faces when unambiguous, else to a display
/// mesh) and texture UVs/assignments to one body.
fn apply_body_details(
    ctx: &DecodeContext<'_>,
    details: &BodyDetails<'_, '_>,
    ir: &mut CadIr,
    emitter: &mut Emitter,
) -> Result<(usize, Option<Tessellation>), CodecError> {
    let BodyDetails {
        tree,
        unit_scale,
        build,
        body_app,
        body_tex,
        subs,
        assign_colours,
        assign_textures,
        geom_index,
    } = *details;
    let default_tex = body_tex.first().map(|t| t.asset_id.clone());

    let mut positions: Vec<Point3> = Vec::new();
    let mut triangles: Vec<[u32; 3]> = Vec::new();
    let mut tri_colours: Vec<Option<Color>> = Vec::new();
    let mut tri_textures: Vec<Option<AssetId>> = Vec::new();
    let mut uvs: Vec<FinitePoint2> = Vec::new();
    let mut any_uv = false;
    let mut failed_sub_slots = 0_usize;

    for (sub, res, tex) in subs {
        let tex_id = tex
            .first()
            .map(|t| t.asset_id.clone())
            .or_else(|| default_tex.clone());
        let differs = res.base_color != body_app.base_color;
        for &slot in &sub.slots {
            let Ok(decoded) = decode_shell_with_attrs(
                tree,
                slot,
                build.world.as_ref(),
                unit_scale,
                (MAX_POSITIONS, MAX_TRIANGLES),
            ) else {
                if differs {
                    failed_sub_slots += 1;
                }
                continue;
            };
            let Ok(base) = u32::try_from(positions.len()) else {
                if differs {
                    failed_sub_slots += 1;
                }
                continue;
            };
            let shell_uvs = parse_shell_uvs(
                decoded.attributes,
                u32::try_from(decoded.positions.len()).unwrap_or(0),
                tree.grammar.version(),
            );
            if shell_uvs.is_some() {
                any_uv = true;
            }
            for (vi, p) in decoded.positions.iter().enumerate() {
                positions.push(Point3::new(p[0], p[1], p[2]));
                let uv = shell_uvs
                    .as_ref()
                    .and_then(|v| v.get(vi).copied())
                    .and_then(|[u, v]| FinitePoint2::new(Point2 { u, v }))
                    .unwrap_or(FinitePoint2::ZERO);
                uvs.push(uv);
            }
            for [a, b, c] in decoded.triangles {
                triangles.push([base + a, base + b, base + c]);
                tri_colours.push(res.base_color);
                tri_textures.push(tex_id.clone());
            }
        }
    }

    let mut use_mesh_colours = false;
    if assign_colours {
        if triangles.is_empty() {
            return Ok((failed_sub_slots.max(1), None));
        }
        let faces = match geom_index {
            Some(gidx) => collect_body_faces(ir, gidx, &build.body_id),
            None => Vec::new(),
        };
        match match_colours_to_faces(&faces, &positions, &triangles, &tri_colours) {
            Some(face_colours) if failed_sub_slots == 0 => {
                // Bind matched faces directly to their sub-segment appearance.
                let mut by_sub_colour: BTreeMap<String, &ResolvedAppearance> = BTreeMap::new();
                for (_, res, _) in subs {
                    if let Some(c) = res.base_color {
                        by_sub_colour.entry(colour_key(c)).or_insert(res);
                    }
                }
                for (ir_index, face_id, colour) in face_colours {
                    if Some(colour) == body_app.base_color {
                        continue;
                    }
                    if let Some(face) = ir.geometry.faces.get_mut(ir_index) {
                        face.color = Some(colour);
                    }
                    if let Some(resolved) = by_sub_colour.get(&colour_key(colour)) {
                        let app_id = emitter.intern_appearance(ctx, ir, resolved)?;
                        emitter.bind(
                            ctx,
                            ir,
                            AppearanceTarget::Face(face_id),
                            app_id,
                            None,
                            None,
                        )?;
                    }
                }
            }
            _ => {
                use_mesh_colours = failed_sub_slots == 0;
            }
        }
    }

    let need_tessellation = (use_mesh_colours && !triangles.is_empty())
        || (assign_textures && any_uv && !triangles.is_empty());
    if !need_tessellation {
        let reduced = if assign_colours && failed_sub_slots > 0 {
            failed_sub_slots
        } else {
            0
        };
        return Ok((reduced, None));
    }

    ctx.retain_bytes(
        u64_from_index(positions.len()) * 40 + u64_from_index(triangles.len()) * 20,
        RETAIN_APPEARANCE,
    )?;
    let tess_id = TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("edrawings", "model", "tessellation"),
        IdentityKey::encode_segment(&build.scope),
    );
    let mut tess = Tessellation::new(
        tess_id,
        TessellationMesh::List {
            vertices: positions,
            triangles: triangles.clone(),
        },
        Vec::new(),
    )
    .map_err(|e| CodecError::malformed(e.to_string()))?
    .with_of(Meshed::Body {
        body: build.body_id.clone(),
        faces: Vec::new(),
    });
    if use_mesh_colours {
        let fallback = body_app
            .base_color
            .unwrap_or_else(|| Color::from_rgba8(200, 200, 200, u8::MAX));
        let values: Vec<Color> = tri_colours
            .into_iter()
            .map(|c| c.unwrap_or(fallback))
            .collect();
        tess = tess
            .with_colors(Some(MeshColors {
                addressing: ColorAddressing::Triangle,
                values,
            }))
            .map_err(|e| CodecError::malformed(e.to_string()))?;
    }
    if assign_textures && any_uv {
        let uv_set = TextureCoordinates {
            name: cadmpeg_core::nonblank_const!("uv"),
            addressing: TextureCoordinateAddressing::Vertex,
            values: uvs,
        };
        tess = tess
            .with_texture_coordinates(vec![uv_set])
            .map_err(|e| CodecError::malformed(e.to_string()))?;
        let mut by_asset: BTreeMap<AssetId, Vec<u32>> = BTreeMap::new();
        for (ti, asset) in tri_textures.into_iter().enumerate() {
            if let (Some(asset), Ok(ord)) = (asset, u32::try_from(ti)) {
                by_asset.entry(asset).or_default().push(ord);
            }
        }
        let assignments: Vec<TessellationTextureAssignment> = by_asset
            .into_iter()
            .filter(|(_, tris)| !tris.is_empty())
            .map(|(texture, tris)| TessellationTextureAssignment {
                source_id: None,
                texture,
                triangles: tris,
            })
            .collect();
        if !assignments.is_empty() {
            tess = tess
                .with_texture_assignments(assignments)
                .map_err(|e| CodecError::malformed(e.to_string()))?;
        }
    }
    let reduced = if assign_colours && !use_mesh_colours && failed_sub_slots > 0 {
        failed_sub_slots
    } else {
        0
    };
    Ok((reduced, Some(tess)))
}

impl GeometryIndex {
    fn build(ir: &CadIr) -> Self {
        let region_to_body: BTreeMap<&str, &str> = ir
            .geometry
            .regions
            .iter()
            .map(|r| (r.id.as_str(), r.body.as_str()))
            .collect();
        let shell_to_body: BTreeMap<&str, &str> = ir
            .geometry
            .shells
            .iter()
            .filter_map(|s| Some((s.id.as_str(), *region_to_body.get(s.region.as_str())?)))
            .collect();
        let mut body_faces: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (fi, face) in ir.geometry.faces.iter().enumerate() {
            if let Some(&body_id) = shell_to_body.get(face.shell.as_str()) {
                body_faces.entry(body_id.to_owned()).or_default().push(fi);
            }
        }
        let mut face_loops: BTreeMap<String, Vec<usize>> = BTreeMap::new();
        for (li, loop_rec) in ir.geometry.loops.iter().enumerate() {
            face_loops
                .entry(loop_rec.face.as_str().to_owned())
                .or_default()
                .push(li);
        }
        let points: BTreeMap<String, [f64; 3]> = ir
            .geometry
            .points
            .iter()
            .map(|p| {
                let v = p.position().get();
                (p.id.as_str().to_owned(), [v.x, v.y, v.z])
            })
            .collect();
        let vertices: BTreeMap<String, [f64; 3]> = ir
            .geometry
            .vertices
            .iter()
            .filter_map(|v| Some((v.id.as_str().to_owned(), *points.get(v.point.as_str())?)))
            .collect();
        let edges: BTreeMap<String, (String, String)> = ir
            .geometry
            .edges
            .iter()
            .filter_map(|e| {
                let ends = e.ends.as_ref()?;
                Some((
                    e.id.as_str().to_owned(),
                    (ends.start.as_str().to_owned(), ends.end.as_str().to_owned()),
                ))
            })
            .collect();
        let coedges: BTreeMap<String, (String, cadmpeg_ir::topology::Sense)> = ir
            .geometry
            .coedges
            .iter()
            .map(|c| {
                (
                    c.id.as_str().to_owned(),
                    (c.edge.as_str().to_owned(), c.sense),
                )
            })
            .collect();
        let surfaces: BTreeMap<String, ([f64; 3], [f64; 3])> = ir
            .geometry
            .surfaces
            .iter()
            .filter_map(|s| match &s.geometry {
                SurfaceGeometry::Solved(cadmpeg_ir::geometry::SolvedSurfaceGeometry::Plane(
                    plane,
                )) => {
                    let o = plane.origin().get();
                    let n = *plane.frame().axis().as_raw();
                    Some((s.id.as_str().to_owned(), ([o.x, o.y, o.z], [n.x, n.y, n.z])))
                }
                _ => None,
            })
            .collect();
        Self {
            body_faces,
            face_loops,
            vertices,
            edges,
            coedges,
            surfaces,
        }
    }
}

fn collect_body_faces(ir: &CadIr, gidx: &GeometryIndex, body_id: &BodyId) -> Vec<FaceGeom> {
    let Some(indices) = gidx.body_faces.get(body_id.as_str()) else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(indices.len());
    for &ir_index in indices {
        let Some(face) = ir.geometry.faces.get(ir_index) else {
            continue;
        };
        let Some(&(origin, normal)) = gidx.surfaces.get(face.surface.as_str()) else {
            continue;
        };
        let (u_axis, v_axis) = plane_basis(normal);
        let mut bbox_min = [f64::INFINITY; 3];
        let mut bbox_max = [f64::NEG_INFINITY; 3];
        let mut loops = Vec::new();
        if let Some(loop_indices) = gidx.face_loops.get(face.id.as_str()) {
            for &li in loop_indices {
                let Some(loop_rec) = ir.geometry.loops.get(li) else {
                    continue;
                };
                let LoopBoundary::Ring(ring) = &loop_rec.boundary else {
                    continue;
                };
                let mut poly = Vec::new();
                for coedge_id in ring.coedges() {
                    let Some((edge_id, sense)) = gidx.coedges.get(coedge_id.as_str()) else {
                        continue;
                    };
                    let Some((start_v, end_v)) = gidx.edges.get(edge_id.as_str()) else {
                        continue;
                    };
                    let vid = match sense {
                        cadmpeg_ir::topology::Sense::Forward => start_v,
                        cadmpeg_ir::topology::Sense::Reversed => end_v,
                    };
                    if let Some(&pt) = gidx.vertices.get(vid.as_str()) {
                        for k in 0..3 {
                            bbox_min[k] = bbox_min[k].min(pt[k]);
                            bbox_max[k] = bbox_max[k].max(pt[k]);
                        }
                        let rel = [pt[0] - origin[0], pt[1] - origin[1], pt[2] - origin[2]];
                        poly.push([dot(rel, u_axis), dot(rel, v_axis)]);
                    }
                }
                if poly.len() >= 3 {
                    loops.push(poly);
                }
            }
        }
        if loops.is_empty() {
            continue;
        }
        out.push(FaceGeom {
            ir_index,
            id: face.id.clone(),
            origin,
            normal,
            u_axis,
            v_axis,
            bbox_min: bbox_min.map(|v| v - FACE_PLANE_TOL_MM),
            bbox_max: bbox_max.map(|v| v + FACE_PLANE_TOL_MM),
            loops,
        });
    }
    out.sort_by(|a, b| a.bbox_min[0].total_cmp(&b.bbox_min[0]));
    out
}

/// Returns `Some(matches)` when every coloured triangle matches a face and no
/// face receives conflicting colours; `None` when a display mesh is required.
fn match_colours_to_faces(
    faces: &[FaceGeom],
    positions: &[Point3],
    triangles: &[[u32; 3]],
    tri_colours: &[Option<Color>],
) -> Option<Vec<(usize, FaceId, Color)>> {
    let mut prefix_max_x = Vec::with_capacity(faces.len());
    let mut running = f64::NEG_INFINITY;
    for face in faces {
        running = running.max(face.bbox_max[0]);
        prefix_max_x.push(running);
    }
    let mut assigned: Vec<Option<Color>> = vec![None; faces.len()];
    for (tri, colour) in triangles.iter().zip(tri_colours) {
        let Some(colour) = *colour else {
            continue;
        };
        let (Some(p0), Some(p1), Some(p2)) = (
            positions.get(usize::try_from(tri[0]).ok()?),
            positions.get(usize::try_from(tri[1]).ok()?),
            positions.get(usize::try_from(tri[2]).ok()?),
        ) else {
            return None;
        };
        let c = [
            (p0.x + p1.x + p2.x) / 3.0,
            (p0.y + p1.y + p2.y) / 3.0,
            (p0.z + p1.z + p2.z) / 3.0,
        ];
        let e1 = [p1.x - p0.x, p1.y - p0.y, p1.z - p0.z];
        let e2 = [p2.x - p0.x, p2.y - p0.y, p2.z - p0.z];
        let n_raw = cross(e1, e2);
        let n_len = dot(n_raw, n_raw).sqrt();
        if n_len <= 0.0 {
            continue;
        }
        let tri_n = [n_raw[0] / n_len, n_raw[1] / n_len, n_raw[2] / n_len];
        let upper = faces.partition_point(|f| f.bbox_min[0] <= c[0]);
        let mut matched = None;
        for fi in (0..upper).rev() {
            if prefix_max_x[fi] < c[0] {
                break;
            }
            let face = &faces[fi];
            if c[0] > face.bbox_max[0]
                || c[1] < face.bbox_min[1]
                || c[1] > face.bbox_max[1]
                || c[2] < face.bbox_min[2]
                || c[2] > face.bbox_max[2]
            {
                continue;
            }
            if dot(tri_n, face.normal).abs() < FACE_NORMAL_COS {
                continue;
            }
            let rel = [
                c[0] - face.origin[0],
                c[1] - face.origin[1],
                c[2] - face.origin[2],
            ];
            if dot(rel, face.normal).abs() > FACE_PLANE_TOL_MM {
                continue;
            }
            let pt = [dot(rel, face.u_axis), dot(rel, face.v_axis)];
            let inside = face
                .loops
                .iter()
                .filter(|poly| point_in_polygon(pt, poly))
                .count();
            if inside % 2 == 1 {
                matched = Some(fi);
                break;
            }
        }
        let fi = matched?;
        match assigned[fi] {
            None => assigned[fi] = Some(colour),
            Some(existing) if existing == colour => {}
            Some(_) => return None,
        }
    }
    Some(
        faces
            .iter()
            .zip(assigned)
            .filter_map(|(f, c)| Some((f.ir_index, f.id.clone(), c?)))
            .collect(),
    )
}

fn plane_basis(normal: [f64; 3]) -> ([f64; 3], [f64; 3]) {
    let seed = if normal[0].abs() < 0.9 {
        [1.0, 0.0, 0.0]
    } else {
        [0.0, 1.0, 0.0]
    };
    let u = normalize(cross(normal, seed));
    let v = cross(normal, u);
    (u, v)
}

fn point_in_polygon(pt: [f64; 2], poly: &[[f64; 2]]) -> bool {
    let mut inside = false;
    let mut j = poly.len() - 1;
    for (i, pi) in poly.iter().enumerate() {
        let pj = poly[j];
        let crosses = (pi[1] > pt[1]) != (pj[1] > pt[1]);
        if crosses {
            let x = (pj[0] - pi[0]) * (pt[1] - pi[1]) / (pj[1] - pi[1]) + pi[0];
            if pt[0] < x {
                inside = !inside;
            }
        }
        j = i;
    }
    inside
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f64; 3]) -> [f64; 3] {
    let len = dot(v, v).sqrt();
    if len > 0.0 {
        [v[0] / len, v[1] / len, v[2] / len]
    } else {
        [1.0, 0.0, 0.0]
    }
}

/// Decodes per-vertex `(u, v)` texture coordinates from shell attribute bytes.
///
/// Supports opcode `3` (compressed parameters, quantized within `[min, max]`)
/// and opcodes `27`/`28` (raw `f32` parameters).
pub(super) fn parse_shell_uvs(
    attributes: &[u8],
    vertex_count: u32,
    version: (u16, u16),
) -> Option<Vec<[f64; 2]>> {
    let mut view = View::over_retained(attributes);
    let count = usize::try_from(vertex_count).ok()?;
    while let Some(opcode) = view.u8() {
        match opcode {
            0 => break,
            99 => skip_entity_attrs(&mut view)?,
            5 | 7 | 9 => {
                let _scheme = view.u8()?;
                let _bits = view.u8()?;
                let len = usize::try_from(view.u32_le()?).ok()?;
                view.take(len)?;
            }
            17 => {
                view.take(count.checked_mul(12)?)?;
            }
            1 => {
                let _scheme = view.u8()?;
                let _bits = view.u8()?;
                let len = usize::try_from(view.u32_le()?).ok()?;
                view.take(len)?;
            }
            3 => {
                let scheme = view.u8()?;
                if scheme != 1 {
                    return None;
                }
                let width = if version < (11, 75) { 3_u8 } else { view.u8()? };
                if !(1..=MAX_ATTR_WIDTH).contains(&width) {
                    return None;
                }
                let w = usize::from(width);
                let mut bounds = Vec::with_capacity(w * 2);
                for _ in 0..w * 2 {
                    bounds.push(f64::from(view.f32_le()?));
                }
                let bits = view.u8()?;
                let len = usize::try_from(view.u32_le()?).ok()?;
                let codes = view.take(len)?;
                if w < 2 {
                    continue;
                }
                return dequantize_uv(count, w, &bounds, bits, codes);
            }
            27 | 28 => {
                let width = view.u8()?;
                if !(1..=MAX_ATTR_WIDTH).contains(&width) {
                    return None;
                }
                let w = usize::from(width);
                let bytes = view.take(count.checked_mul(w.checked_mul(4)?)?)?;
                if w < 2 {
                    continue;
                }
                let mut pv = View::over_retained(bytes);
                let mut out = Vec::with_capacity(count);
                for _ in 0..count {
                    let u = f64::from(pv.f32_le()?);
                    let v = f64::from(pv.f32_le()?);
                    for _ in 2..w {
                        pv.f32_le()?;
                    }
                    if !u.is_finite() || !v.is_finite() {
                        return None;
                    }
                    out.push([u, v]);
                }
                return Some(out);
            }
            _ => return None,
        }
    }
    None
}

fn dequantize_uv(
    vertex_count: usize,
    width: usize,
    bounds: &[f64],
    bits: u8,
    codes: &[u8],
) -> Option<Vec<[f64; 2]>> {
    if !(2..=31).contains(&bits) {
        return None;
    }
    let u0 = *bounds.first()?;
    let v0 = *bounds.get(1)?;
    let u1 = *bounds.get(width)?;
    let v1 = *bounds.get(width + 1)?;
    let max_code = (1_u32 << u32::from(bits)) - 1;
    let max_f = f64::from(max_code);
    let mut out = Vec::with_capacity(vertex_count);
    if bits == 8 && width == 2 {
        if codes.len() < vertex_count.checked_mul(2)? {
            return None;
        }
        for i in 0..vertex_count {
            let cu = f64::from(*codes.get(i * 2)?);
            let cv = f64::from(*codes.get(i * 2 + 1)?);
            out.push([u0 + (u1 - u0) * (cu / max_f), v0 + (v1 - v0) * (cv / max_f)]);
        }
        return Some(out);
    }
    let mut wv = View::over_retained(codes);
    let words: Vec<u32> = std::iter::from_fn(|| wv.u32_le()).collect();
    let bits_u32 = u32::from(bits);
    let read_code = |sample: usize| -> Option<u32> {
        let bit_pos = u64_from_index(sample).checked_mul(u64::from(bits_u32))?;
        let word_idx = usize::try_from(bit_pos / 32).ok()?;
        let offset = u32::try_from(bit_pos % 32).ok()?;
        let word = *words.get(word_idx)?;
        if offset + bits_u32 <= 32 {
            Some((word >> (32 - offset - bits_u32)) & max_code)
        } else {
            let tail = offset + bits_u32 - 32;
            let next = *words.get(word_idx + 1)?;
            Some(((word << tail) | (next >> (32 - tail))) & max_code)
        }
    };
    for i in 0..vertex_count {
        let cu = f64::from(read_code(i * width)?);
        let cv = f64::from(read_code(i * width + 1)?);
        out.push([u0 + (u1 - u0) * (cu / max_f), v0 + (v1 - v0) * (cv / max_f)]);
    }
    Some(out)
}

fn skip_entity_attrs(view: &mut View<'_>) -> Option<()> {
    while let Some(op) = view.u8() {
        match op {
            0 => return Some(()),
            b'U' => {
                let len = usize::from(view.u16_le()?);
                view.take(len)?;
            }
            0x16 => {
                let count = usize::from(view.u16_le()?);
                view.take(count.checked_mul(2)?)?;
            }
            _ => return None,
        }
    }
    None
}

fn emit_non_current_states(
    ctx: &DecodeContext<'_>,
    structure: &Structure,
    index: &TreeIndex<'_>,
    occ_by_node: &BTreeMap<usize, &EmittedOccurrence>,
    root_definition: Option<&ProductDefinitionId>,
    ir: &mut CadIr,
    emitter: &mut Emitter,
) -> Result<usize, CodecError> {
    let mut dropped = 0_usize;
    let mut node_by_segment: BTreeMap<&str, usize> = BTreeMap::new();
    for (i, node) in structure.nodes.iter().enumerate() {
        node_by_segment.entry(node.segment.as_str()).or_insert(i);
    }
    for state in &index.states {
        if state.entries.is_empty() || Some(&state.name) == structure.current_state.as_ref() {
            continue;
        }
        let Some(root_def) = root_definition.filter(|_| {
            structure.active_config.is_none()
                || state.config.is_none()
                || state.config == structure.active_config
        }) else {
            dropped += state.entries.len();
            continue;
        };
        let mut appearances = Vec::new();
        for entry in &state.entries {
            let leaf = entry.path.rsplit('/').next().unwrap_or(entry.path.as_str());
            let Some(&node_index) = node_by_segment.get(leaf) else {
                dropped += 1;
                continue;
            };
            let Some(path) = occurrence_path(node_index, occ_by_node) else {
                dropped += 1;
                continue;
            };
            let instance_appearance = if let Some(rgb) = entry.colour {
                let resolved = resolve_appearance(
                    LayerInputs {
                        display_state: Some((Some(rgb), entry.transmission)),
                        ..LayerInputs::default()
                    },
                    Vec::new(),
                );
                let app_id = emitter.intern_appearance(ctx, ir, &resolved)?;
                Some(InstanceAppearance {
                    appearance: app_id,
                    precedence: AppearancePrecedence::Outer,
                })
            } else {
                None
            };
            let transparency = entry.transmission.and_then(Fraction::new);
            if instance_appearance.is_none() && transparency.is_none() {
                dropped += 1;
                continue;
            }
            appearances.push(ArrangementAppearance {
                path,
                appearance: instance_appearance,
                transparency,
            });
        }
        if appearances.is_empty() {
            continue;
        }
        let arr_id = crate::ids::arrangement(&state.name)?;
        if let Some(existing) = ir
            .design
            .arrangements
            .iter_mut()
            .find(|a| a.id == arr_id && &a.scope == root_def)
        {
            existing.appearances.extend(appearances);
            continue;
        }
        if !ir.design.scopes.iter().any(|s| &s.definition == root_def) {
            let spanned = ir.spanned_definitions(root_def);
            let unproduced: BTreeSet<BodyId> = ir
                .model
                .product_definitions
                .iter()
                .filter(|definition| spanned.contains(definition.id.as_str()))
                .flat_map(|definition| definition.bodies.iter().cloned())
                .collect();
            ir.design.scopes.push(DesignScope {
                definition: root_def.clone(),
                roots: Vec::new(),
                active_configuration: None,
                active_arrangements: BTreeSet::new(),
                occurrences: BTreeMap::new(),
                current: Vec::new(),
                unproduced,
                unstated: None,
            });
        }
        let arr_id = ArrangementId::mint(format!(
            "edrawings:model:arrangement#{}",
            emitter.next_arrangement
        ))
        .map_err(CodecError::malformed)?;
        emitter.next_arrangement += 1;
        ir.design.arrangements.push(Arrangement {
            id: arr_id,
            scope: root_def.clone(),
            name: NonBlankString::new(state.name.clone()),
            kind: Some(ArrangementKind::Display),
            configuration: None,
            overrides: Overrides::default(),
            appearances,
            moves: Vec::new(),
            nested: Vec::new(),
            unstated: None,
            native_ref: None,
        });
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut emitter.admitted,
            ADMIT_APPEARANCE,
        )?;
    }
    Ok(dropped)
}

fn occurrence_path(
    node_index: usize,
    occ_by_node: &BTreeMap<usize, &EmittedOccurrence>,
) -> Option<OccurrencePath> {
    let mut steps = Vec::new();
    let mut cursor = Some(node_index);
    while let Some(idx) = cursor {
        let occ = occ_by_node.get(&idx)?;
        steps.push(PathStep {
            occurrence: StepRef::Occurrence(occ.occurrence_id.clone()),
            configuration: None,
        });
        cursor = occ.parent_node;
    }
    if steps.is_empty() {
        return None;
    }
    steps.reverse();
    Some(OccurrencePath(steps))
}

fn colour_key(c: Color) -> String {
    format!("{:.6},{:.6},{:.6},{:.6}", c.r(), c.g(), c.b(), c.a())
}

impl Emitter {
    fn intern_image_asset(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        image: &ParsedImage<'_>,
        claimed: &mut ClaimedSide,
    ) -> Result<AssetId, CodecError> {
        let key = format!("{}:{}:{}", image.name, image.compression, image.data.len());
        if let Some(reopened_id) = image.reopened_id {
            claimed.objects.insert(reopened_id);
        }
        if let Some(id) = self.asset_cache.get(&key) {
            return Ok(id.clone());
        }
        let media_type = match image_media_type(image.data) {
            Some("image/jpeg") => {
                match image.alpha {
                    None | Some((0, &[255])) => {}
                    Some((0, &[_])) => {
                        self.texture_notes.insert(
                            "JPEG texture carries a separate constant alpha plane".to_owned(),
                        );
                    }
                    Some(_) => {
                        self.texture_notes.insert(
                            "JPEG texture carries a separate RLE alpha plane that is not merged"
                                .to_owned(),
                        );
                    }
                }
                "image/jpeg"
            }
            Some(other) => other,
            None => {
                self.texture_notes.insert(
                    "uncompressed raw texture pixel buffer is stored without image encoding"
                        .to_owned(),
                );
                "application/octet-stream"
            }
        };
        let Some(data) = AssetData::new(image.data.to_vec()) else {
            return Err(CodecError::malformed("image asset payload is empty"));
        };
        ctx.retain_bytes(u64_from_index(image.data.len()), RETAIN_APPEARANCE)?;
        let id = AssetId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "asset"),
            self.asset_cache.len(),
        );
        let asset = Asset::try_new(
            id.clone(),
            (!image.name.is_empty()).then(|| image.name.clone()),
            Some(media_type.to_owned()),
            AssetContent::Embedded { data },
            None,
        )
        .map_err(CodecError::malformed)?;
        ir.model.assets.push(asset);
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut self.admitted,
            ADMIT_APPEARANCE,
        )?;
        self.asset_cache.insert(key, id.clone());
        Ok(id)
    }

    fn intern_appearance(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        resolved: &ResolvedAppearance,
    ) -> Result<AppearanceId, CodecError> {
        let mut key = String::new();
        if let Some(name) = &resolved.name {
            key.push_str(name);
        }
        key.push('|');
        if let Some(c) = resolved.base_color {
            key.push_str(&colour_key(c));
        }
        key.push('|');
        for (k, v) in &resolved.properties {
            key.push_str(k.as_str());
            key.push('=');
            write!(key, "{:.6};", v.get()).unwrap_or(());
        }
        key.push('|');
        for t in &resolved.textures {
            key.push_str(&t.slot);
            key.push(':');
            key.push_str(match &t.asset_guid {
                TextureAssetId::Asset(id) => id.as_str(),
                TextureAssetId::Guid(g) => g.as_str(),
            });
            for val in [
                t.mapping.u_scale,
                t.mapping.v_scale,
                t.mapping.u_offset,
                t.mapping.v_offset,
            ] {
                if let Some(v) = val {
                    write!(key, ",{:.6}", v.get()).unwrap_or(());
                } else {
                    key.push_str(",-");
                }
            }
            if let Some(rot) = t.mapping.rotation {
                write!(key, ",r{:.6}", rot.get()).unwrap_or(());
            }
            key.push(';');
        }
        if let Some(id) = self.appearance_cache.get(&key) {
            return Ok(id.clone());
        }
        let id = AppearanceId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "appearance"),
            self.appearance_cache.len(),
        );
        ir.model.appearances.push(Appearance {
            id: id.clone(),
            name: resolved.name.clone(),
            asset_guid: None,
            library_id: None,
            visual_guid: None,
            physical_token: None,
            schema: Some("eDrawings material".to_owned()),
            category: None,
            base_color: resolved.base_color,
            properties: resolved.properties.clone(),
            textures: resolved.textures.clone(),
        });
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut self.admitted,
            ADMIT_APPEARANCE,
        )?;
        self.appearance_cache.insert(key, id.clone());
        Ok(id)
    }

    fn bind(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        target: AppearanceTarget,
        appearance: AppearanceId,
        precedence: Option<AppearancePrecedence>,
        source_entity_id: Option<String>,
    ) -> Result<(), CodecError> {
        let id = AppearanceBindingId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "appearance-binding"),
            self.next_binding,
        );
        self.next_binding += 1;
        ir.model.appearance_bindings.push(AppearanceBinding {
            id,
            target: target.into(),
            appearance,
            precedence,
            source_entity_id,
            visible: None,
            channels: BTreeMap::new(),
            native_ref: None,
        });
        ctx.admit_entities(
            u64_from_index(ir.entity_count()),
            &mut self.admitted,
            ADMIT_APPEARANCE,
        )?;
        Ok(())
    }
}

#[cfg(test)]
mod tests;
