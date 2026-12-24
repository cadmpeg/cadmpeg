// SPDX-License-Identifier: Apache-2.0
//! Appearance, material, texture, sub-segment colour, occurrence override, and
//! display-state colour transfer from a [`SegmentTree`] and optional
//! `materials.xml` into CADIR.
//!
//! Colour precedence is implemented once in [`resolve_appearance`]: the
//! colour, material, and texture nearest to the geometry win unless the node
//! sets the face colour lock (`R`), in which case the active display state and
//! node override the sub-segment and library body.
//!
//! `transmission` and `Transparency` use `0 = opaque, 1 = transparent`; CADIR
//! [`Color::a`] stores opacity (`1.0 - transmission`).

mod materials_xml;

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::fmt::Write as _;
use std::rc::Rc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{
    Appearance, AppearanceBinding, AppearancePrecedence, AppearanceTarget, BumpMap, TextureAssetId,
    TextureMap2d, TextureRef,
};
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::design::configuration::{ArrangementAppearance, InstanceAppearance};
use cadmpeg_ir::design::selection::{OccurrencePath, PathStep, StepRef};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, BodyId, FaceId, OccurrenceId, ProductDefinitionId,
};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Fraction, Length};
use cadmpeg_ir::topology::Color;

use super::emit::{NodeMatch, NodeMatcher};
use super::mesh_decode::{dequantize_code, read_quantized_code};
use super::structure::{is_numbered, Component, Structure};
use super::tree::{
    decode_colour_map, for_each_option, image_media_type, latin1, parse_rgb_floats,
    parse_unit_float, segment_path, ClaimedSide, RecordKind, SegmentId, SegmentTree, SlotKind,
    Span,
};
use super::walk::{Image, Material, MaterialValue, Record, RenderingOptions, Texture, Walker};
use crate::loss::EdrawingsLossCode;
use materials_xml::{MaterialsXml, XmlMaterial};

/// Operation name for charging emitted appearance records.
const ADMIT_APPEARANCE: &str = "edrawings_appearance";
/// Operation name for charging retained texture/mesh bytes.
const RETAIN_APPEARANCE: &str = "edrawings_appearance_bytes";
/// Face geometry colour mask bit.
const FACE_MASK: u32 = 0x1;
/// Colour-lock selector bit covering faces in `R` attribute locks.
const FACE_LOCK_BIT: u32 = 0x1;
/// Tolerance for treating a transmission RGB triple as greyscale.
const GREY_EPS: f64 = 1.0e-6;
/// Tolerance for orthogonality and 2D-only texture matrices.
const MATRIX_EPS: f64 = 1.0e-4;
/// Maximum parameter width accepted when parsing shell attribute opcodes.
// resource-cap: MAX_ATTR_WIDTH = 2
const MAX_ATTR_WIDTH: u8 = 128;

/// One emitted occurrence handed from the emitter.
pub(super) struct EmittedOccurrence {
    pub(super) node_index: usize,
    pub(super) occurrence_id: OccurrenceId,
    pub(super) parent_node: Option<usize>,
}

/// Resolved per-body and per-sub-segment appearances prepared before decoding
/// the body's shells, so one shell pass produces geometry, groups, colours,
/// normals, and texture UVs together.
pub(super) struct PreparedBody {
    /// Resolved body-level appearance (diffuse colour, channels, XML, textures).
    pub(super) body_app: ResolvedAppearance,
    /// Mapping from shell placeholder slot id to group id (`1..`) for
    /// sub-segments whose resolved appearance differs from the body.
    pub(super) slot_groups: BTreeMap<u32, u32>,
    /// Per-group resolved appearance (index `0` is `body_app`).
    pub(super) group_apps: Vec<ResolvedAppearance>,
    /// Per-group texture asset id (index `0` is the body's first texture).
    pub(super) group_textures: Vec<Option<AssetId>>,
    /// True when at least one sub-segment group differs in `base_color`.
    pub(super) has_diff_colours: bool,
    /// True when at least one sub-segment group differs from `body_app`.
    pub(super) has_diff_groups: bool,
    /// True when the body or any sub-segment carries a texture.
    pub(super) has_textures: bool,
}

type DisplayOverride = (Option<[f64; 3]>, Option<f64>);

/// Stateful appearance context shared across body emission and post-occurrence
/// override/display-state emission.
pub(super) struct AppearanceContext<'a> {
    xml: MaterialsXml,
    index: TreeIndex<'a>,
    active_state_entries: BTreeMap<usize, DisplayOverride>,
    body_by_path: BTreeMap<u32, usize>,
    body_resolved: BTreeMap<usize, ResolvedAppearance>,
    body_has_diff_subs: BTreeMap<usize, bool>,
    emitter: Emitter,
    dropped_overrides: usize,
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
    unsupported_channel_textures: Vec<&'static str>,
}

impl SegmentAppearance {
    fn has_override_input(&self) -> bool {
        self.face_colour.is_some()
            || self.material.diffuse_rgb.is_some()
            || self.material.specular_rgb.is_some()
            || self.material.mirror_rgb.is_some()
            || self.material.transmission_rgb.is_some()
            || self.material.emission_rgb.is_some()
            || self.material.gloss.is_some()
            || self.material.index.is_some()
            || self.default_colour.is_some()
            || self.default_transmission.is_some()
            || self.indexed_colour.is_some()
            || !self.texture_defs.is_empty()
            || !self.texture_uses.is_empty()
            || !self.unsupported_channel_textures.is_empty()
    }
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
pub(super) struct ResolvedAppearance {
    name: Option<String>,
    pub(super) base_color: Option<Color>,
    properties: BTreeMap<NonBlankString, FiniteReal>,
    textures: Vec<TextureRef>,
    locked: bool,
    /// True when the result came from a layer above `body` / `sub`.
    has_override_colour: bool,
    /// True when a transmission or transparency value was explicitly provided.
    has_transmission: bool,
}

fn appearances_differ(a: &ResolvedAppearance, b: &ResolvedAppearance) -> bool {
    a.base_color != b.base_color
        || a.name != b.name
        || a.properties != b.properties
        || a.textures != b.textures
}

struct SubSegmentInfo {
    segment: SegmentId,
    name: String,
    slots: Vec<u32>,
}

struct ParsedImage<'a> {
    offset: usize,
    name: String,
    compression: u8,
    data: &'a [u8],
    alpha: Option<(u8, &'a [u8])>,
    reopened_id: Option<u32>,
}

impl ParsedImage<'_> {
    fn same_content(&self, other: &Self) -> bool {
        self.compression == other.compression
            && self.data == other.data
            && self.alpha == other.alpha
    }
}

/// Result of resolving a style segment reference.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum StyleMatch {
    Unique(SegmentId),
    Ambiguous,
    None,
}

/// Indexed segment tree data for appearance resolution.
struct TreeIndex<'a> {
    tree: &'a SegmentTree<'a>,
    seg_app: HashMap<SegmentId, SegmentAppearance>,
    body_segments: Vec<Option<SegmentId>>,
    body_subs: Vec<Vec<SubSegmentInfo>>,
    images: Vec<ParsedImage<'a>>,
    seg_images: BTreeMap<SegmentId, Vec<usize>>,
    global_images: BTreeMap<String, (usize, bool)>,
    style_by_child: HashMap<(SegmentId, &'a str), StyleMatch>,
}

/// Emitted appearance state holding deduplication caches.
struct Emitter {
    appearance_cache: BTreeMap<String, AppearanceId>,
    asset_cache: BTreeMap<usize, AssetId>,
    style_cache: HashMap<SegmentId, HashMap<String, StyleMatch>>,
    texture_notes: BTreeMap<String, usize>,
    next_binding: usize,
    next_asset: usize,
    admitted: u64,
}

/// One texture reference ready to attach to an appearance.
struct ResolvedTexture {
    asset_id: AssetId,
    texture_ref: TextureRef,
}

/// Target model references passed to [`AppearanceContext::finish`].
#[derive(Clone, Copy)]
pub(super) struct FinishInputs<'a> {
    pub(super) structure: &'a Structure,
    pub(super) matcher: &'a NodeMatcher<'a>,
    pub(super) occurrences: &'a [EmittedOccurrence],
    pub(super) single_node: Option<usize>,
    pub(super) root_definition: Option<&'a ProductDefinitionId>,
}

impl<'a> AppearanceContext<'a> {
    /// Indexes `tree` and parses optional `materials.xml` once.
    pub(super) fn new(
        ctx: &DecodeContext<'_>,
        tree: &'a SegmentTree<'a>,
        structure: &Structure,
        matcher: &NodeMatcher<'_>,
        materials_xml: Option<View<'a>>,
        ir: &CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<Self, CodecError> {
        let xml = match materials_xml {
            Some(view) => {
                let (table, warning) = materials_xml::parse(ctx, view)?;
                if let Some(reason) = warning {
                    losses.push(
                        EdrawingsLossCode::AppearanceMaterialsUnreadable.note(format!(
                            "materials.xml could not be read and was ignored: {reason}"
                        )),
                    );
                }
                if table.duplicate_entities > 0 {
                    losses.push(EdrawingsLossCode::AppearanceOverrideDropped.note(format!(
                        "{} duplicate Entity entries in materials.xml differed from the first and were ignored",
                        table.duplicate_entities
                    )));
                }
                table
            }
            None => MaterialsXml::default(),
        };
        let index = index_tree(tree, structure);
        let (active_state_entries, ambiguous_active) = build_active_state_map(structure, matcher);
        let body_by_path: BTreeMap<u32, usize> = structure
            .bodies
            .iter()
            .enumerate()
            .map(|(i, b)| (b.path_id, i))
            .collect();
        let dropped_overrides =
            structure.texscale_overrides + structure.inactive_config_overrides + ambiguous_active;
        Ok(Self {
            xml,
            index,
            active_state_entries,
            body_by_path,
            body_resolved: BTreeMap::new(),
            body_has_diff_subs: BTreeMap::new(),
            emitter: Emitter {
                appearance_cache: BTreeMap::new(),
                asset_cache: BTreeMap::new(),
                style_cache: HashMap::new(),
                texture_notes: BTreeMap::new(),
                next_binding: ir.model.appearance_bindings.len(),
                next_asset: ir.model.assets.len(),
                admitted: u64_from_index(ir.entity_count()),
            },
            dropped_overrides,
        })
    }

    /// Records `count` occurrences of a texture note reason.
    pub(super) fn record_texture_note(&mut self, reason: &str, count: usize) {
        self.emitter.record_texture_note(reason, count);
    }

    /// Drops assets appended since `prev_assets` when body building fails.
    pub(super) fn rollback_assets_since(&mut self, prev_assets: usize, ir: &mut CadIr) {
        if ir.model.assets.len() <= prev_assets {
            return;
        }
        let removed: BTreeSet<AssetId> = ir
            .model
            .assets
            .drain(prev_assets..)
            .map(|asset| asset.id)
            .collect();
        self.emitter
            .asset_cache
            .retain(|_, id| !removed.contains(id));
        self.emitter.admitted = u64_from_index(ir.entity_count());
    }

    /// Resolves body-level and sub-segment appearances and textures for library
    /// body `library_index`, assigning a group id (`1..`) to each sub-segment
    /// whose resolved appearance differs from the body.
    pub(super) fn prepare_body(
        &mut self,
        ctx: &DecodeContext<'_>,
        structure: &Structure,
        library_index: usize,
        single_node: Option<usize>,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
    ) -> Result<PreparedBody, CodecError> {
        let Some(library) = structure.bodies.get(library_index) else {
            return Ok(PreparedBody {
                body_app: ResolvedAppearance {
                    name: None,
                    base_color: None,
                    properties: BTreeMap::new(),
                    textures: Vec::new(),
                    locked: false,
                    has_override_colour: false,
                    has_transmission: false,
                },
                slot_groups: BTreeMap::new(),
                group_apps: Vec::new(),
                group_textures: Vec::new(),
                has_diff_colours: false,
                has_diff_groups: false,
                has_textures: false,
            });
        };
        let body_seg = self
            .index
            .body_segments
            .get(library_index)
            .copied()
            .flatten();
        let body_app_rec = body_seg.and_then(|seg| self.index.seg_app.get(&seg));
        if let Some(app) = body_app_rec {
            record_channel_texture_notes(app, &mut self.emitter);
        }
        let body_path = (!self.xml.entities.is_empty())
            .then(|| structure.paths.format_path(library.path_id, true));
        let body_xml = body_path.as_deref().and_then(|p| self.xml.body(p));
        let body_tex = resolve_segment_textures(
            ctx,
            &self.index,
            (body_seg, None),
            body_xml,
            ir,
            claimed,
            &mut self.emitter,
        )?;
        let single_node_ref = single_node.and_then(|idx| structure.nodes.get(idx));
        let display_state =
            single_node.and_then(|idx| self.active_state_entries.get(&idx).copied());
        let node_app = single_node_ref.and_then(|n| self.index.seg_app.get(&n.seg_id));
        let node_locked = node_app.is_some_and(|n| n.face_colour_locked);
        let node_xml = single_node_ref.and_then(|n| {
            (!self.xml.entities.is_empty())
                .then(|| self.xml.node(&segment_path(self.index.tree, n.seg_id)))
                .flatten()
        });
        let node_tex = if let Some(n) = single_node_ref {
            resolve_segment_textures(
                ctx,
                &self.index,
                (Some(n.seg_id), None),
                node_xml,
                ir,
                claimed,
                &mut self.emitter,
            )?
        } else {
            Vec::new()
        };
        let effective_body_tex = if node_locked && !node_tex.is_empty() {
            &node_tex
        } else if !body_tex.is_empty() {
            &body_tex
        } else {
            &node_tex
        };
        let body_layers = LayerInputs {
            body: body_app_rec,
            body_xml,
            display_state,
            node: node_app,
            node_xml,
            ..LayerInputs::default()
        };
        let body_app = resolve_appearance(
            body_layers,
            effective_body_tex
                .iter()
                .map(|t| t.texture_ref.clone())
                .collect(),
        );
        let default_texture = effective_body_tex.first().map(|t| t.asset_id.clone());
        let mut group_apps = vec![body_app.clone()];
        let mut group_textures = vec![default_texture.clone()];
        let mut slot_groups = BTreeMap::new();
        let mut has_diff_colours = false;
        let mut has_textures = !effective_body_tex.is_empty();
        let mut any_diff_sub = false;

        let subs = self
            .index
            .body_subs
            .get(library_index)
            .map_or(&[][..], Vec::as_slice);
        for sub in subs {
            if sub.slots.is_empty() {
                continue;
            }
            let sub_app = self.index.seg_app.get(&sub.segment);
            if let Some(app) = sub_app {
                record_channel_texture_notes(app, &mut self.emitter);
            }
            let sub_xml = body_path
                .as_deref()
                .and_then(|p| self.xml.sub(p, &sub.name));
            let sub_tex = resolve_segment_textures(
                ctx,
                &self.index,
                (Some(sub.segment), body_seg),
                sub_xml,
                ir,
                claimed,
                &mut self.emitter,
            )?;
            let layers = LayerInputs {
                display_state,
                node: node_app,
                node_xml,
                sub: sub_app,
                sub_xml,
                body: body_app_rec,
                body_xml,
                ..LayerInputs::default()
            };
            let effective_sub_tex = if node_locked && !node_tex.is_empty() {
                &node_tex
            } else if !sub_tex.is_empty() {
                &sub_tex
            } else if !body_tex.is_empty() {
                &body_tex
            } else {
                &node_tex
            };
            let resolved = resolve_appearance(
                layers,
                effective_sub_tex
                    .iter()
                    .map(|t| t.texture_ref.clone())
                    .collect(),
            );
            let differs_colour = resolved.base_color != body_app.base_color;
            let differs = appearances_differ(&resolved, &body_app);
            if differs_colour {
                has_diff_colours = true;
            }
            if !effective_sub_tex.is_empty() {
                has_textures = true;
            }
            if differs {
                any_diff_sub = true;
                let Ok(group_id) = u32::try_from(group_apps.len()) else {
                    continue;
                };
                let tex_id = effective_sub_tex
                    .first()
                    .map(|t| t.asset_id.clone())
                    .or_else(|| default_texture.clone());
                group_apps.push(resolved);
                group_textures.push(tex_id);
                for &slot in &sub.slots {
                    slot_groups.insert(slot, group_id);
                }
            }
        }
        self.body_has_diff_subs.insert(library_index, any_diff_sub);
        self.body_resolved.insert(library_index, body_app.clone());
        Ok(PreparedBody {
            body_app,
            slot_groups,
            group_apps,
            group_textures,
            has_diff_colours,
            has_diff_groups: any_diff_sub,
            has_textures,
        })
    }

    /// Binds `body_id`'s appearance and sets colours and face bindings on the
    /// faces emitted at `face_start..face_start + face_groups.len()` directly
    /// from the triangle group returned by `mesh_brep`.
    pub(super) fn bind_body_and_faces(
        &mut self,
        ctx: &DecodeContext<'_>,
        body_id: &BodyId,
        prepared: &PreparedBody,
        face_start: usize,
        face_groups: &[u32],
        ir: &mut CadIr,
    ) -> Result<(), CodecError> {
        let body_app = &prepared.body_app;
        if body_app.base_color.is_some()
            || body_app.name.is_some()
            || !body_app.properties.is_empty()
            || !body_app.textures.is_empty()
        {
            let app_id = self.emitter.intern_appearance(ctx, ir, body_app)?;
            self.emitter.bind(
                ctx,
                ir,
                AppearanceTarget::Body(body_id.clone()),
                app_id,
                None,
                None,
            )?;
        }
        if !prepared.has_diff_groups {
            return Ok(());
        }
        let mut group_app_ids: Vec<Option<AppearanceId>> = vec![None; prepared.group_apps.len()];
        for (offset, &group_id) in face_groups.iter().enumerate() {
            if group_id == 0 {
                continue;
            }
            let Ok(g_idx) = usize::try_from(group_id) else {
                continue;
            };
            let Some(group_app) = prepared.group_apps.get(g_idx) else {
                continue;
            };
            if !appearances_differ(group_app, body_app) {
                continue;
            }
            let face_id: FaceId = match ir.geometry.faces.get_mut(face_start + offset) {
                Some(face) => {
                    if group_app.base_color != body_app.base_color {
                        face.color = group_app.base_color;
                    }
                    face.id.clone()
                }
                None => continue,
            };
            let app_id = match group_app_ids.get(g_idx).and_then(Option::as_ref) {
                Some(id) => id.clone(),
                None => {
                    let id = self.emitter.intern_appearance(ctx, ir, group_app)?;
                    if let Some(slot) = group_app_ids.get_mut(g_idx) {
                        *slot = Some(id.clone());
                    }
                    id
                }
            };
            self.emitter
                .bind(ctx, ir, AppearanceTarget::Face(face_id), app_id, None, None)?;
        }
        Ok(())
    }

    /// Emits occurrence-level overrides, non-current display-state overrides,
    /// and appearance loss notes.
    pub(super) fn finish(
        &mut self,
        ctx: &DecodeContext<'_>,
        targets: FinishInputs<'_>,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let FinishInputs {
            structure,
            matcher: _,
            occurrences,
            single_node,
            root_definition: _,
        } = targets;
        if let Some(node_idx) = single_node {
            if let Some(app) = structure
                .nodes
                .get(node_idx)
                .and_then(|n| self.index.seg_app.get(&n.seg_id))
            {
                record_channel_texture_notes(app, &mut self.emitter);
            }
        }
        let occ_by_node: BTreeMap<usize, &EmittedOccurrence> = occurrences
            .iter()
            .map(|occ| (occ.node_index, occ))
            .collect();
        for occ in occurrences {
            let Some(node) = structure.nodes.get(occ.node_index) else {
                continue;
            };
            let node_seg = Some(node.seg_id);
            let node_app = self.index.seg_app.get(&node.seg_id);
            if let Some(app) = node_app {
                record_channel_texture_notes(app, &mut self.emitter);
            }
            let node_xml = (!self.xml.entities.is_empty())
                .then(|| self.xml.node(&segment_path(self.index.tree, node.seg_id)))
                .flatten();
            let display_state = self
                .active_state_entries
                .get(&occ.node_index)
                .copied()
                .filter(|(rgb, tr)| rgb.is_some() || tr.is_some());
            if display_state.is_none()
                && node_app.is_none_or(|a| !a.has_override_input())
                && node_xml.is_none_or(|x| {
                    x.colour().is_none()
                        && x.transparency.is_none()
                        && x.material_name.is_none()
                        && x.texture.is_none()
                        && x.bump_texture_name.is_none()
                })
            {
                continue;
            }
            let occ_body_indices: Vec<usize> = node
                .body_path_ids
                .iter()
                .filter_map(|id| self.body_by_path.get(id).copied())
                .collect();
            let fallback_rgb = occ_body_indices
                .iter()
                .find_map(|&i| self.body_resolved.get(&i)?.base_color)
                .map(|c| [c.r(), c.g(), c.b()]);
            let node_tex = resolve_segment_textures(
                ctx,
                &self.index,
                (node_seg, None),
                node_xml,
                ir,
                claimed,
                &mut self.emitter,
            )?;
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
                    let has_diff_subs = self.body_has_diff_subs.get(&i).copied().unwrap_or(false);
                    self.body_resolved.get(&i).is_some_and(|body| {
                        body.base_color == resolved.base_color
                            && body.name == resolved.name
                            && body.properties == resolved.properties
                            && resolved.textures.is_empty()
                            && !(resolved.locked && has_diff_subs)
                    })
                });
            if same_as_all_bodies {
                continue;
            }
            let app_id = self.emitter.intern_appearance(ctx, ir, &resolved)?;
            // An Outer binding with no base_color clears effective_display_color
            // to None; lock overrides only when a colour is stated.
            let precedence = if resolved.locked && resolved.base_color.is_some() {
                AppearancePrecedence::Outer
            } else {
                AppearancePrecedence::Nearest
            };
            self.emitter.bind(
                ctx,
                ir,
                AppearanceTarget::Occurrence(occ.occurrence_id.clone()),
                app_id,
                Some(precedence),
                Some(node.segment.clone()),
            )?;
        }

        self.dropped_overrides += self.emit_non_current_states(ctx, &targets, &occ_by_node, ir)?;
        if self.dropped_overrides > 0 {
            losses.push(EdrawingsLossCode::AppearanceOverrideDropped.note(format!(
                "{} display-state appearance overrides could not be transferred",
                self.dropped_overrides
            )));
        }
        if !self.emitter.texture_notes.is_empty() {
            let reasons: Vec<String> = self
                .emitter
                .texture_notes
                .iter()
                .map(|(reason, count)| format!("{count} {reason}"))
                .collect();
            losses.push(EdrawingsLossCode::AppearanceTextureReduced.note(reasons.join("; ")));
        }
        Ok(())
    }
}

/// Single precedence rule resolving layers into a neutral appearance.
///
/// Geometry-nearest layers (`sub`, then `body`, then `display_state`, then
/// `node`) win for colour, material channels, and `materials.xml` fields unless
/// the node sets the face colour lock (`R`), in which case `display_state` and
/// `node` take precedence over `sub` and `body`. Transparency is inverted to
/// opacity (`Color.a = 1.0 - transmission`).
fn resolve_appearance(layers: LayerInputs<'_>, textures: Vec<TextureRef>) -> ResolvedAppearance {
    let locked = layers.node.is_some_and(|n| n.face_colour_locked);

    let (rgb, scope_transmission, has_override_colour) = if locked {
        resolve_locked_colour(layers)
    } else {
        resolve_nearest_colour(layers)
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
    let ordered_segs = if locked {
        [layers.node, layers.sub, layers.body]
    } else {
        [layers.sub, layers.body, layers.node]
    };
    for ch in ordered_segs.into_iter().flatten().map(|s| &s.material) {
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

    let ordered_xml = if locked {
        [layers.node_xml, layers.sub_xml, layers.body_xml]
    } else {
        [layers.sub_xml, layers.body_xml, layers.node_xml]
    };
    let xml_source = ordered_xml.into_iter().flatten().next();
    let name = ordered_xml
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

fn resolve_locked_colour(layers: LayerInputs<'_>) -> (Option<[f64; 3]>, Option<f64>, bool) {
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
    }
}

fn resolve_nearest_colour(layers: LayerInputs<'_>) -> (Option<[f64; 3]>, Option<f64>, bool) {
    if let Some(c) = layer_rgb(layers.sub, layers.sub_xml, false) {
        let tr = layer_transmission(layers.sub, layers.sub_xml, false).or(Some(0.0));
        (Some(c), tr, false)
    } else if let Some(tr) = layer_transmission(layers.sub, layers.sub_xml, false) {
        let rgb = layer_rgb(layers.body, layers.body_xml, false)
            .or_else(|| layers.display_state.and_then(|(c, _)| c))
            .or_else(|| layer_rgb(layers.node, layers.node_xml, true))
            .or(layers.fallback_rgb);
        (rgb, Some(tr), false)
    } else if let Some(c) = layer_rgb(layers.body, layers.body_xml, false) {
        let tr = layer_transmission(layers.body, layers.body_xml, false).or(Some(0.0));
        (Some(c), tr, false)
    } else if let Some(tr) = layer_transmission(layers.body, layers.body_xml, false) {
        let rgb = layers
            .display_state
            .and_then(|(c, _)| c)
            .or_else(|| layer_rgb(layers.node, layers.node_xml, true))
            .or(layers.fallback_rgb);
        (rgb, Some(tr), false)
    } else if let Some((Some(c), tr)) = layers.display_state {
        let fallback_tr = tr
            .or_else(|| layer_transmission(layers.node, layers.node_xml, true))
            .or(Some(0.0));
        (Some(c), fallback_tr, true)
    } else if let Some((None, Some(tr))) = layers.display_state {
        let rgb = layer_rgb(layers.node, layers.node_xml, true).or(layers.fallback_rgb);
        (rgb, Some(tr), true)
    } else if let Some(c) = layer_rgb(layers.node, layers.node_xml, true) {
        let tr = layer_transmission(layers.node, layers.node_xml, true).or(Some(0.0));
        (Some(c), tr, true)
    } else if let Some(tr) = layer_transmission(layers.node, layers.node_xml, true) {
        (layers.fallback_rgb, Some(tr), false)
    } else {
        (None, None, false)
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
        tree,
        seg_app: HashMap::new(),
        body_segments: vec![None; structure.bodies.len()],
        body_subs: (0..structure.bodies.len()).map(|_| Vec::new()).collect(),
        images: Vec::new(),
        seg_images: BTreeMap::new(),
        global_images: BTreeMap::new(),
        style_by_child: HashMap::new(),
    };
    let mut body_by_seg: BTreeMap<SegmentId, usize> = BTreeMap::new();
    for (i, body) in structure.bodies.iter().enumerate() {
        body_by_seg.entry(body.seg_id).or_insert(i);
    }
    let mut visit = VisitState {
        tree,
        active_config: structure.active_config,
        body_by_seg: &body_by_seg,
        palette: None,
        index: &mut index,
    };
    visit_index(&mut visit, tree.root(), VisitScope::default());

    for object in tree.reopened.values() {
        for record in &object.records {
            if let RecordKind::Image(span) = record.kind {
                if let Some(image) = parse_image(tree, span, Some(object.id)) {
                    index.insert_image(None, image);
                }
            }
        }
    }

    let mut needed_names: HashSet<&str> = HashSet::new();
    for app in index.seg_app.values() {
        for style in &app.style_refs {
            if style.contains('/') {
                needed_names.insert(style.as_str());
            }
            for piece in style.split('/') {
                if !piece.is_empty() && piece != "." && piece != ".." {
                    needed_names.insert(piece);
                }
            }
        }
    }
    if !needed_names.is_empty() {
        let mut style_by_child: HashMap<(SegmentId, &'a str), StyleMatch> = HashMap::new();
        collect_style_index(
            tree,
            structure.active_config,
            tree.root(),
            &needed_names,
            &mut style_by_child,
        );
        index.style_by_child = style_by_child;
    }
    index
}

impl<'a> TreeIndex<'a> {
    fn insert_image(&mut self, seg: Option<SegmentId>, image: ParsedImage<'a>) {
        let idx = self.images.len();
        let name = image.name.clone();
        match self.global_images.get_mut(&name) {
            Some((first_idx, conflict)) => {
                if !self.images[*first_idx].same_content(&image) {
                    *conflict = true;
                }
            }
            None => {
                self.global_images.insert(name, (idx, false));
            }
        }
        self.images.push(image);
        if let Some(seg_id) = seg {
            self.seg_images.entry(seg_id).or_default().push(idx);
        }
    }
}

fn collect_style_index<'a>(
    tree: &'a SegmentTree<'a>,
    active_config: Option<SegmentId>,
    seg_id: SegmentId,
    needed: &HashSet<&str>,
    out: &mut HashMap<(SegmentId, &'a str), StyleMatch>,
) {
    let Some(segment) = tree.segment(seg_id) else {
        return;
    };
    let is_root = seg_id == tree.root();
    if !is_root
        && segment.parent == Some(tree.root())
        && is_numbered(&segment.name, "config")
        && active_config != Some(seg_id)
    {
        return;
    }
    if let Some(parent) = segment.parent {
        if !is_root && needed.contains(segment.name.as_str()) {
            out.entry((parent, segment.name.as_str()))
                .and_modify(|slot| *slot = StyleMatch::Ambiguous)
                .or_insert(StyleMatch::Unique(seg_id));
        }
    }
    for &child in &segment.children {
        collect_style_index(tree, active_config, child, needed, out);
    }
}

struct VisitState<'a, 't, 'b> {
    tree: &'a SegmentTree<'a>,
    active_config: Option<SegmentId>,
    body_by_seg: &'b BTreeMap<SegmentId, usize>,
    palette: Option<Rc<[[u8; 3]]>>,
    index: &'t mut TreeIndex<'a>,
}

#[derive(Default, Clone, Copy)]
struct VisitScope {
    enclosing_body: Option<usize>,
    enclosing_sub: Option<usize>,
}

fn visit_index(visit: &mut VisitState<'_, '_, '_>, seg_id: SegmentId, scope: VisitScope) {
    let VisitScope {
        enclosing_body,
        enclosing_sub,
    } = scope;
    let tree = visit.tree;
    let Some(segment) = tree.segment(seg_id) else {
        return;
    };
    let is_root = seg_id == tree.root();
    if !is_root
        && segment.parent == Some(tree.root())
        && is_numbered(&segment.name, "config")
        && visit.active_config != Some(seg_id)
    {
        return;
    }

    let body = if !is_root && enclosing_body.is_none() {
        if let Some(&b_idx) = visit.body_by_seg.get(&seg_id) {
            if let Some(slot) = visit.index.body_segments.get_mut(b_idx) {
                *slot = slot.or(Some(seg_id));
            }
            Some(b_idx)
        } else {
            None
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

    let mut saved_palette: Option<Option<Rc<[[u8; 3]]>>> = None;
    for record in &segment.records {
        match record.kind {
            RecordKind::ColourMap(span) => {
                if saved_palette.is_none() {
                    saved_palette = Some(visit.palette.clone());
                }
                visit.palette = match tree.parse_record(span) {
                    Some(Record::ColourMap {
                        format,
                        count,
                        colours,
                    }) => decode_colour_map(format, count, colours).map(Rc::from),
                    _ => None,
                };
            }
            RecordKind::Colour { mask, rgb } => {
                if mask & FACE_MASK != 0 {
                    let app = visit.index.seg_app.entry(seg_id).or_default();
                    app.face_colour = app.face_colour.or(Some(rgb_u8_to_f64(rgb)));
                }
            }
            RecordKind::ColourByIndex { mask, index: ci } => {
                if mask & FACE_MASK != 0 {
                    if let Some(palette) = visit.palette.as_deref() {
                        if let Some(&rgb) = palette.get(usize::from(ci)) {
                            let app = visit.index.seg_app.entry(seg_id).or_default();
                            app.indexed_colour = app.indexed_colour.or(Some(rgb_u8_to_f64(rgb)));
                        }
                    }
                }
            }
            RecordKind::Material(span) => {
                if let Some(Record::Material(mat)) = tree.parse_record(span) {
                    if mat.mask & FACE_MASK != 0 && material_has_transfer_field(&mat) {
                        apply_material_record(&mat, visit.index.seg_app.entry(seg_id).or_default());
                    }
                }
            }
            RecordKind::RenderingOptions(span) => {
                if let Some(Record::RenderingOptions(ro)) = tree.parse_record(span) {
                    if rendering_locks_face_colour(&ro) {
                        visit
                            .index
                            .seg_app
                            .entry(seg_id)
                            .or_default()
                            .face_colour_locked = true;
                    }
                }
            }
            RecordKind::TextureMatrix(span) => {
                if let Some(Record::TextureMatrix(m)) = tree.parse_record(span) {
                    let app = visit.index.seg_app.entry(seg_id).or_default();
                    app.texture_matrix = app.texture_matrix.or(Some(m));
                }
            }
            }
            RecordKind::Texture(span) => {
                if let Some(tex) = parse_texture(tree, span) {
                    visit
                        .index
                        .seg_app
                        .entry(seg_id)
                        .or_default()
                        .texture_defs
                        .push(tex);
                }
            }
            RecordKind::Image(span) => {
                if let Some(img) = parse_image(tree, span, None) {
                    visit.index.insert_image(Some(seg_id), img);
                }
            }
            RecordKind::Style { path, .. } => {
                visit
                    .index
                    .seg_app
                    .entry(seg_id)
                    .or_default()
                    .style_refs
                    .push(latin1(path));
            }
            RecordKind::UserOption(_) | RecordKind::UserOptionWide(_) => {
                let mut default_colour = None;
                let mut default_transmission = None;
                for_each_option(record.kind, |key, value, _| match key {
                    "defaultcolor" => {
                        default_colour = default_colour.or(parse_rgb_floats(value));
                    }
                    "defaulttransmission" => {
                        default_transmission = default_transmission.or(parse_unit_float(value));
                    }
                    _ => {}
                });
                if default_colour.is_some() || default_transmission.is_some() {
                    let app = visit.index.seg_app.entry(seg_id).or_default();
                    app.default_colour = app.default_colour.or(default_colour);
                    app.default_transmission = app.default_transmission.or(default_transmission);
                }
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
    };
    for &child in &segment.children {
        visit_index(visit, child, next_scope);
    }
    if let Some(prev) = saved_palette {
        visit.palette = prev;
    }
}

fn record_channel_texture_notes(app: &SegmentAppearance, emitter: &mut Emitter) {
    for &channel in &app.unsupported_channel_textures {
        emitter.record_texture_note(
            &format!("material {channel} channel texture or text values were not transferred"),
            1,
        );
    }
}

fn material_has_transfer_field(mat: &Material<'_>) -> bool {
    let diffuse_has_data = match mat.diffuse {
        Some(MaterialValue::Rgb(_)) => true,
        Some(MaterialValue::Text(bytes)) => {
            let text = latin1(bytes);
            parse_diffuse_text_colour(&text).is_some()
                || parse_diffuse_texture_name(&text).is_some()
        }
        None => false,
    };
    let other_has_data = [mat.specular, mat.mirror, mat.transmission, mat.emission]
        .into_iter()
        .any(|value| match value {
            Some(MaterialValue::Rgb(_)) => true,
            Some(MaterialValue::Text(bytes)) => !bytes.is_empty(),
            None => false,
        });
    diffuse_has_data
        || other_has_data
        || mat.gloss.is_some_and(f32::is_finite)
        || mat.index.is_some_and(f32::is_finite)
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
    for (channel, value, slot) in [
        ("specular", mat.specular, &mut app.material.specular_rgb),
        ("mirror", mat.mirror, &mut app.material.mirror_rgb),
        (
            "transmission",
            mat.transmission,
            &mut app.material.transmission_rgb,
        ),
        ("emission", mat.emission, &mut app.material.emission_rgb),
    ] {
        match value {
            Some(MaterialValue::Rgb(rgb)) => *slot = slot.or(Some(rgb_u8_to_f64(rgb))),
            Some(MaterialValue::Text(bytes)) if !bytes.is_empty() => {
                app.unsupported_channel_textures.push(channel);
            }
            Some(MaterialValue::Text(_)) | None => {}
        }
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
        offset: span.start,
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

fn build_active_state_map(
    structure: &Structure,
    matcher: &NodeMatcher<'_>,
) -> (BTreeMap<usize, DisplayOverride>, usize) {
    let mut map = BTreeMap::new();
    let mut ambiguous = 0_usize;
    let Some(current) = structure.current_state.as_deref() else {
        return (map, ambiguous);
    };
    let Some(current_idx) = structure.states.iter().position(|s| s.segment == current) else {
        return (map, ambiguous);
    };
    for component in &structure.components {
        if component.state != current_idx {
            continue;
        }
        if component.colour.is_none() && component.transmission.is_none() {
            continue;
        }
        match matcher.resolve(&component.path) {
            NodeMatch::Unique(node_index) => {
                map.entry(node_index)
                    .or_insert((component.colour, component.transmission));
            }
            NodeMatch::Ambiguous => ambiguous += 1,
            NodeMatch::None => {}
        }
    }
    (map, ambiguous)
}

/// Resolves a style path relative to `owner` through the single parent/child
/// index, checking a literal slash-containing child name first when present
/// and accepting only a unique exact-path match.
fn resolve_style_segment(index: &TreeIndex<'_>, owner: SegmentId, style_path: &str) -> StyleMatch {
    if style_path.is_empty() {
        return StyleMatch::None;
    }
    if style_path.contains('/') {
        if let Some(&hit) = index.style_by_child.get(&(owner, style_path)) {
            return hit;
        }
    }
    let is_abs = style_path.starts_with('/');
    let mut cursor = if is_abs { index.tree.root() } else { owner };
    let mut any = false;
    for piece in style_path.split('/') {
        match piece {
            "" | "." => {}
            ".." if !is_abs => {
                any = true;
                let Some(parent) = index.tree.segment(cursor).and_then(|s| s.parent) else {
                    return StyleMatch::None;
                };
                cursor = parent;
            }
            ".." => return StyleMatch::None,
            name => {
                any = true;
                match index.style_by_child.get(&(cursor, name)).copied() {
                    Some(StyleMatch::Unique(next)) => cursor = next,
                    Some(StyleMatch::Ambiguous) => return StyleMatch::Ambiguous,
                    Some(StyleMatch::None) | None => return StyleMatch::None,
                }
            }
        }
    }
    if any {
        StyleMatch::Unique(cursor)
    } else {
        StyleMatch::None
    }
}

fn find_image_in_segment(
    index: &TreeIndex<'_>,
    seg_id: SegmentId,
    img_name: &str,
    emitter: &mut Emitter,
) -> Option<usize> {
    let list = index.seg_images.get(&seg_id)?;
    let mut found: Option<usize> = None;
    let mut conflicted = false;
    for &idx in list {
        if index.images[idx].name == img_name {
            if let Some(first) = found {
                if !index.images[first].same_content(&index.images[idx]) {
                    conflicted = true;
                }
            } else {
                found = Some(idx);
            }
        }
    }
    if conflicted {
        emitter.record_texture_note(
            "duplicate embedded images shared a name in one segment; the first was kept",
            1,
        );
    }
    found
}

fn find_image_global(
    index: &TreeIndex<'_>,
    img_name: &str,
    emitter: &mut Emitter,
) -> Option<usize> {
    let &(idx, conflict) = index.global_images.get(img_name)?;
    if conflict {
        emitter.record_texture_note(
            "duplicate embedded images shared a name; the first was kept",
            1,
        );
    }
    Some(idx)
}

fn find_image_for_texture(
    index: &TreeIndex<'_>,
    seg_id: SegmentId,
    fallback_seg: Option<SegmentId>,
    tex_name: &str,
    emitter: &mut Emitter,
) -> Option<usize> {
    if let Some(app) = index.seg_app.get(&seg_id) {
        for (name, img) in &app.texture_defs {
            if name == tex_name {
                return find_image_in_segment(index, seg_id, img, emitter)
                    .or_else(|| {
                        fallback_seg
                            .and_then(|parent| find_image_in_segment(index, parent, img, emitter))
                    })
                    .or_else(|| find_image_global(index, img, emitter));
            }
        }
        for style in &app.style_refs {
            match emitter.resolve_style(index, seg_id, style) {
                StyleMatch::Unique(target) => {
                    if let Some(target_app) = index.seg_app.get(&target) {
                        for (name, img) in &target_app.texture_defs {
                            if name == tex_name {
                                return find_image_in_segment(index, target, img, emitter)
                                    .or_else(|| find_image_in_segment(index, seg_id, img, emitter))
                                    .or_else(|| find_image_global(index, img, emitter));
                            }
                        }
                    }
                }
                StyleMatch::Ambiguous => {
                    emitter.record_texture_note(
                        "style references matched more than one segment and were ignored",
                        1,
                    );
                }
                StyleMatch::None => {}
            }
        }
    }
    if let Some(parent_seg) = fallback_seg {
        if let Some(idx) = find_image_for_texture(index, parent_seg, None, tex_name, emitter) {
            return Some(idx);
        }
    }
    find_image_in_segment(index, seg_id, tex_name, emitter)
        .or_else(|| find_image_global(index, tex_name, emitter))
}

fn resolve_segment_textures(
    ctx: &DecodeContext<'_>,
    index: &TreeIndex<'_>,
    (seg, fallback_seg): (Option<SegmentId>, Option<SegmentId>),
    xml: Option<&XmlMaterial>,
    ir: &mut CadIr,
    claimed: &mut ClaimedSide,
    emitter: &mut Emitter,
) -> Result<Vec<ResolvedTexture>, CodecError> {
    let Some(seg_id) = seg else {
        return Ok(Vec::new());
    };
    let Some(app) = index.seg_app.get(&seg_id) else {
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
        let Some(img_idx) = find_image_for_texture(index, seg_id, fallback_seg, &tex_name, emitter)
        else {
            emitter.record_texture_note("referenced texture images are not embedded", 1);
            continue;
        };
        let Some(image) = index.images.get(img_idx) else {
            emitter.record_texture_note("referenced texture images are not embedded", 1);
            continue;
        };
        let Some(asset_id) = emitter.intern_image_asset(ctx, ir, image, claimed)? else {
            continue;
        };
        let mapping = build_texture_mapping(
            app.texture_matrix.as_ref(),
            xml.and_then(|x| x.texture.as_ref()),
            &mut emitter.texture_notes,
        );
        let bump = build_bump(xml, &mut emitter.texture_notes);
        if xml.is_some_and(XmlMaterial::has_unmapped_texture_controls) {
            emitter.record_texture_note(
                "textures use 3D planar projection, stencil, displacement, or mirror metadata without a neutral field",
                1,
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
                emitter.record_texture_note(
                    "materials.xml external texture images are not embedded",
                    1,
                );
            }
        }
        if xml.is_some_and(|x| x.bump_texture_name.is_some()) {
            emitter.record_texture_note("materials.xml external bump textures are not embedded", 1);
        }
    }
    Ok(out)
}

fn build_texture_mapping(
    matrix: Option<&[f32; 12]>,
    xml_tex: Option<&materials_xml::XmlTexture>,
    notes: &mut BTreeMap<String, usize>,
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
            *notes
                .entry(
                    "non-planar or sheared texture matrices cannot be represented exactly in 2D mapping"
                        .to_owned(),
                )
                .or_insert(0) += 1;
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

fn build_bump(xml: Option<&XmlMaterial>, notes: &mut BTreeMap<String, usize>) -> Option<BumpMap> {
    let xml = xml?;
    xml.bump_texture_name.as_ref()?;
    *notes
        .entry("materials.xml bump textures are not embedded".to_owned())
        .or_insert(0) += 1;
    Some(BumpMap {
        normal_map: xml.bump_is_normal_map,
        depth: xml
            .bump_strength
            .and_then(|m| Length::new(m * super::shape::MILLIMETRES_PER_METRE)),
        normal_scale: None,
    })
}

/// Decodes per-vertex `(u, v)` texture coordinates from shell attribute bytes.
///
/// Supports opcode `3` (compressed parameters, quantized within `[min, max]`)
/// and opcodes `27`/`28` (raw `f32` parameters), preferring `3` and `27` over
/// opaque attribute `28`.
pub(super) fn parse_shell_uvs(
    attributes: &[u8],
    vertex_count: u32,
    version: (u16, u16),
) -> Option<Vec<[f64; 2]>> {
    let mut view = View::over_retained(attributes);
    let count = usize::try_from(vertex_count).ok()?;
    let mut fallback_28: Option<Vec<[f64; 2]>> = None;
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
                    return fallback_28;
                }
                let width = if version < (11, 75) { 3_u8 } else { view.u8()? };
                if !(1..=MAX_ATTR_WIDTH).contains(&width) {
                    return fallback_28;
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
                return dequantize_uv(count, w, &bounds, bits, codes).or(fallback_28);
            }
            27 | 28 => {
                let width = view.u8()?;
                if !(1..=MAX_ATTR_WIDTH).contains(&width) {
                    return fallback_28;
                }
                let w = usize::from(width);
                let bytes = view.take(count.checked_mul(w.checked_mul(4)?)?)?;
                if w < 2 {
                    continue;
                }
                let parsed = decode_raw_uvs(count, w, bytes);
                if opcode == 27 {
                    return parsed.or(fallback_28);
                }
                if fallback_28.is_none() {
                    fallback_28 = parsed;
                }
            }
            _ => return fallback_28,
        }
    }
    fallback_28
}

fn decode_raw_uvs(count: usize, width: usize, bytes: &[u8]) -> Option<Vec<[f64; 2]>> {
    let mut pv = View::over_retained(bytes);
    let mut out = Vec::with_capacity(count);
    for _ in 0..count {
        let u = f64::from(pv.f32_le()?);
        let v = f64::from(pv.f32_le()?);
        for _ in 2..width {
            pv.f32_le()?;
        }
        if !u.is_finite() || !v.is_finite() {
            return None;
        }
        out.push([u, v]);
    }
    Some(out)
}

fn dequantize_uv(
    vertex_count: usize,
    width: usize,
    bounds: &[f64],
    bits: u8,
    codes: &[u8],
) -> Option<Vec<[f64; 2]>> {
    let u0 = *bounds.first()?;
    let v0 = *bounds.get(1)?;
    let u1 = *bounds.get(width)?;
    let v1 = *bounds.get(width + 1)?;
    let byte_packed = width == 2;
    let mut out = Vec::with_capacity(vertex_count);
    for i in 0..vertex_count {
        let base = u64_from_index(i).checked_mul(u64_from_index(width))?;
        let cu = read_quantized_code(codes, base, bits, byte_packed)?;
        let cv = read_quantized_code(codes, base.checked_add(1)?, bits, byte_packed)?;
        out.push([
            dequantize_code(cu, bits, u0, u1),
            dequantize_code(cv, bits, v0, v1),
        ]);
    }
    Some(out)
}

fn skip_entity_attrs(view: &mut View<'_>) -> Option<()> {
    while let Some(op) = view.u8() {
        let width = match op {
            0 => return Some(()),
            b'U' => 1_usize,
            0x16 => 2_usize,
            _ => return None,
        };
        let count = match view.u16_le()? {
            u16::MAX => {
                let raw = view.u32_le()?;
                if raw > i32::MAX.cast_unsigned() {
                    return None;
                }
                usize::try_from(raw).ok()?
            }
            n => usize::from(n),
        };
        view.take(count.checked_mul(width)?)?;
    }
    None
}

impl AppearanceContext<'_> {
    fn emit_non_current_states(
        &mut self,
        ctx: &DecodeContext<'_>,
        targets: &FinishInputs<'_>,
        occ_by_node: &BTreeMap<usize, &EmittedOccurrence>,
        ir: &mut CadIr,
    ) -> Result<usize, CodecError> {
        let structure = targets.structure;
        let matcher = targets.matcher;
        let root_definition = targets.root_definition;
        let seg_app = &self.index.seg_app;
        let emitter = &mut self.emitter;
        let mut dropped = 0_usize;
        let mut by_state: BTreeMap<usize, Vec<&Component>> = BTreeMap::new();
        for component in &structure.components {
            if component.colour.is_none() && component.transmission.is_none() {
                continue;
            }
            by_state.entry(component.state).or_default().push(component);
        }
        for (state_idx, state) in structure.states.iter().enumerate() {
            if structure.current_state_idx == Some(state_idx) {
                continue;
            }
            let Some(entries) = by_state.get(&state_idx) else {
                continue;
            };
            let Some(root_def) = root_definition else {
                dropped += entries.len();
                continue;
            };
            let mut appearances = Vec::new();
            for entry in entries {
                let NodeMatch::Unique(node_index) = matcher.resolve(&entry.path) else {
                    dropped += 1;
                    continue;
                };
                let Some(path) = occurrence_path(node_index, occ_by_node) else {
                    dropped += 1;
                    continue;
                };
                let locked = structure
                    .nodes
                    .get(node_index)
                    .and_then(|n| seg_app.get(&n.seg_id))
                    .is_some_and(|a| a.face_colour_locked);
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
                        precedence: if locked {
                            AppearancePrecedence::Outer
                        } else {
                            AppearancePrecedence::Nearest
                        },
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
            let arr_id = crate::ids::arrangement(&state.key)?;
            if let Some(existing) = ir
                .design
                .arrangements
                .iter_mut()
                .find(|a| a.id == arr_id && &a.scope == root_def)
            {
                existing.appearances.extend(appearances);
                ctx.admit_entities(
                    u64_from_index(ir.entity_count()),
                    &mut emitter.admitted,
                    ADMIT_APPEARANCE,
                )?;
            } else {
                dropped += appearances.len();
            }
        }
        Ok(dropped)
    }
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
    fn record_texture_note(&mut self, reason: &str, count: usize) {
        if count > 0 {
            *self.texture_notes.entry(reason.to_owned()).or_insert(0) += count;
        }
    }

    fn resolve_style(
        &mut self,
        index: &TreeIndex<'_>,
        owner: SegmentId,
        style_path: &str,
    ) -> StyleMatch {
        if let Some(&cached) = self.style_cache.get(&owner).and_then(|m| m.get(style_path)) {
            return cached;
        }
        let resolved = resolve_style_segment(index, owner, style_path);
        self.style_cache
            .entry(owner)
            .or_default()
            .insert(style_path.to_owned(), resolved);
        resolved
    }

    fn intern_image_asset(
        &mut self,
        ctx: &DecodeContext<'_>,
        ir: &mut CadIr,
        image: &ParsedImage<'_>,
        claimed: &mut ClaimedSide,
    ) -> Result<Option<AssetId>, CodecError> {
        if let Some(reopened_id) = image.reopened_id {
            claimed.objects.insert(reopened_id);
        }
        if let Some(id) = self.asset_cache.get(&image.offset) {
            return Ok(Some(id.clone()));
        }
        if image.data.is_empty() {
            self.record_texture_note("embedded texture images have an empty payload", 1);
            return Ok(None);
        }
        ctx.retain_bytes(u64_from_index(image.data.len()), RETAIN_APPEARANCE)?;
        let Some(data) = AssetData::new(image.data.to_vec()) else {
            self.record_texture_note("embedded texture images have an empty payload", 1);
            return Ok(None);
        };
        let media_type = match image_media_type(image.data) {
            Some("image/jpeg") => {
                match image.alpha {
                    None | Some((0, &[255])) => {}
                    Some((0, &[_])) => {
                        self.record_texture_note(
                            "JPEG textures carry a separate constant alpha plane",
                            1,
                        );
                    }
                    Some(_) => {
                        self.record_texture_note(
                            "JPEG textures carry a separate RLE alpha plane that is not merged",
                            1,
                        );
                    }
                }
                "image/jpeg"
            }
            Some(other) => other,
            None => {
                self.record_texture_note(
                    "uncompressed raw texture pixel buffers are stored without image encoding",
                    1,
                );
                "application/octet-stream"
            }
        };
        let id = AssetId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "asset"),
            self.next_asset,
        );
        self.next_asset += 1;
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
        self.asset_cache.insert(image.offset, id.clone());
        Ok(Some(id))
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
