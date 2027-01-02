// SPDX-License-Identifier: Apache-2.0
//! Transfer of Solid Edge style libraries, body styles, face styles, and
//! stored display meshes (`docs/formats/solidedge.md` §16).
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot, CompoundStreamEntry};
use cadmpeg_core::collections::insert_consistent;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::{decimal_number, NonBlankString};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId, ProductDefinitionId};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::tessellation::{
    Meshed, Strips, Tessellation, TessellationMesh, TessellationTriangleGroup,
    TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::body_records::OwnedBody;
use crate::container::DocStreams;
use crate::loss::SolidEdgeLossCode;
use crate::packed;

pub(crate) mod cache;
pub(crate) mod library;
pub(crate) mod owners;

const LIBRARY_PREFIX: &str = "Display/Styles/Library";
const DEFAULT_STYLES_PATH: &str = "Display/Styles/DefaultStyles";
const CACHE_PREFIX: &str = "Display/Cache";

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, String> {
    View::u32_le_at(bytes, at).ok_or_else(|| format!("truncated u32 at {at}"))
}

fn read_f32(bytes: &[u8], at: usize) -> Result<f32, String> {
    Ok(f32::from_bits(read_u32(bytes, at)?))
}

#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) bound_bodies: usize,
    pub(crate) bindings_emitted: usize,
}

pub(crate) struct Targets<'a> {
    pub(crate) body_keys: &'a BTreeMap<u32, BodyId>,
    pub(crate) face_node_ids: &'a BTreeMap<BodyId, BTreeMap<u32, FaceId>>,
    pub(crate) design_bodies: &'a [BodyId],
    pub(crate) root_definition: &'a ProductDefinitionId,
    pub(crate) owned_bodies: &'a BTreeMap<u32, OwnedBody>,
    /// The face style that the material of the design bodies names.
    pub(crate) material_face_style: Option<&'a str>,
}

/// What [`attach`] binds, and the display meshes whose stated owner is no
/// decoded body.
#[derive(Debug, Default)]
pub(crate) struct Attached {
    pub(crate) summary: Summary,
    pub(crate) unowned: Vec<UnownedMesh>,
}

#[derive(Debug)]
pub(crate) struct UnownedMesh {
    pub(crate) tessellation: TessellationId,
    /// The cache level that stores the mesh.
    pub(crate) level: String,
    /// The one body identifier that every face of the mesh states.
    pub(crate) owner: Option<u32>,
}

/// A body bound to a style of `DefaultStyles`.
struct DefaultBinding {
    body: BodyId,
    label: &'static str,
    unresolved_key: Option<u32>,
    /// Whether the material of the body names another face style.
    disputed: bool,
}

struct StyleState {
    library: BTreeMap<u32, (String, library::StyleRecord)>,
    emitted: BTreeMap<u32, AppearanceId>,
    inline_styles: BTreeMap<u32, AppearanceId>,
    bound_targets: BTreeSet<AppearanceTarget>,
    assumed_inline_count: usize,
    missing_style_keys: BTreeSet<u32>,
    summary: Summary,
    /// The bodies with a display cache, and whether a cache states a style
    /// key that its faces inherit from the body.
    cached_bodies: BTreeMap<BodyId, bool>,
    unowned: Vec<UnownedMesh>,
}

impl StyleState {
    fn ensure_library_appearance(
        &mut self,
        ctx: &DecodeContext<'_>,
        key: u32,
        ir: &mut CadIr,
        losses: &mut Vec<LossNote>,
    ) -> Result<Option<AppearanceId>, CodecError> {
        if let Some(existing) = self.emitted.get(&key) {
            return Ok(Some(existing.clone()));
        }
        let Some((rel, style)) = self.library.get(&key) else {
            return Ok(None);
        };
        let appearance_id = library_appearance_id(rel, key);
        let (appearance, unread) = build_appearance(appearance_id.clone(), style);
        if !unread.is_empty() {
            losses.push(SolidEdgeLossCode::DisplayStyleFieldUnread.note(format!(
                "style {key:#010x} {:?} is transferred without: {}",
                style.name,
                unread.join(", ")
            )));
        }
        let Some(appearance) = appearance else {
            return Ok(None);
        };
        ctx.charge_entities(1, "admit Solid Edge display appearance")?;
        ir.model.appearances.push(appearance);
        self.emitted.insert(key, appearance_id.clone());
        Ok(Some(appearance_id))
    }

    fn ensure_inline_appearance(
        &mut self,
        ctx: &DecodeContext<'_>,
        style_word: u32,
        ir: &mut CadIr,
    ) -> Result<Option<AppearanceId>, CodecError> {
        if let Some(existing) = self.inline_styles.get(&style_word) {
            return Ok(Some(existing.clone()));
        }
        let Some(appearance_id) = build_inline_appearance(ctx, style_word, ir)? else {
            return Ok(None);
        };
        self.inline_styles.insert(style_word, appearance_id.clone());
        Ok(Some(appearance_id))
    }
}

pub(crate) fn attach(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    targets: &Targets<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Attached, CodecError> {
    let library = read_libraries(ctx, member, losses)?;
    let default_styles = read_default_styles(ctx, member, losses)?;
    let explicit_styles = targets
        .owned_bodies
        .iter()
        .filter(|(_, body)| body.style != 0)
        .map(|(id, body)| (*id, body.style));
    let design_set: BTreeSet<&BodyId> = targets.design_bodies.iter().collect();
    let mut state = StyleState {
        library,
        emitted: BTreeMap::new(),
        inline_styles: BTreeMap::new(),
        bound_targets: BTreeSet::new(),
        assumed_inline_count: 0,
        missing_style_keys: BTreeSet::new(),
        summary: Summary::default(),
        cached_bodies: BTreeMap::new(),
        unowned: Vec::new(),
    };
    let mut default_bindings: Vec<DefaultBinding> = Vec::new();
    let mut bound_bodies: BTreeSet<BodyId> = BTreeSet::new();
    let mut unresolved_explicit_bodies: BTreeMap<BodyId, u32> = BTreeMap::new();

    for (owner_id, style_key) in explicit_styles {
        let Some(body_id) = targets.body_keys.get(&owner_id) else {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "explicit body style {style_key:#010x} for owner body {owner_id} matches no \
                 decoded body; it is not transferred"
            )));
            continue;
        };
        if bound_bodies.contains(body_id) {
            continue;
        }
        let Some(appearance_id) = state.ensure_library_appearance(ctx, style_key, ir, losses)?
        else {
            state.missing_style_keys.insert(style_key);
            unresolved_explicit_bodies
                .entry(body_id.clone())
                .or_insert(style_key);
            continue;
        };
        if bound_bodies.insert(body_id.clone()) {
            push_binding(
                ctx,
                ir,
                body_binding_id(body_id),
                AppearanceTarget::Body(body_id.clone()),
                appearance_id,
            )?;
            state.summary.bound_bodies = state
                .summary
                .bound_bodies
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("bound body count overflow".into()))?;
            state.summary.bindings_emitted = state
                .summary
                .bindings_emitted
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("appearance binding count overflow".into()))?;
        }
    }

    if let Some(defaults) = default_styles {
        let pending: Vec<(BodyId, u32, &str)> = ir
            .geometry
            .bodies
            .iter()
            .filter(|body| !bound_bodies.contains(&body.id))
            .filter_map(|body| {
                let (key, label) = if design_set.contains(&body.id) {
                    (defaults.model_key, "model")
                } else {
                    (defaults.construction_key, "construction")
                };
                (key != 0).then_some((body.id.clone(), key, label))
            })
            .collect();
        for (body_id, key, label) in pending {
            let Some(appearance_id) = state.ensure_library_appearance(ctx, key, ir, losses)? else {
                state.missing_style_keys.insert(key);
                continue;
            };
            if bound_bodies.insert(body_id.clone()) {
                push_binding(
                    ctx,
                    ir,
                    body_binding_id(&body_id),
                    AppearanceTarget::Body(body_id.clone()),
                    appearance_id,
                )?;
                state.summary.bound_bodies = state
                    .summary
                    .bound_bodies
                    .checked_add(1)
                    .ok_or_else(|| CodecError::Malformed("bound body count overflow".into()))?;
                state.summary.bindings_emitted = state
                    .summary
                    .bindings_emitted
                    .checked_add(1)
                    .ok_or_else(|| {
                        CodecError::Malformed("appearance binding count overflow".into())
                    })?;
                default_bindings.push(DefaultBinding {
                    label,
                    unresolved_key: unresolved_explicit_bodies.get(&body_id).copied(),
                    disputed: design_set.contains(&body_id)
                        && targets.material_face_style.is_some_and(|stated| {
                            state
                                .library
                                .get(&key)
                                .is_none_or(|(_, style)| style.name != stated)
                        }),
                    body: body_id,
                });
            }
        }
    }

    let caches = collect_caches(member);
    for (_, (cache_name, source)) in caches {
        attach_cache(
            ctx,
            member,
            (&cache_name, source),
            targets,
            &mut state,
            ir,
            losses,
        )?;
    }
    let unstyled: BTreeSet<&BodyId> = targets
        .owned_bodies
        .iter()
        .filter(|(_, body)| body.style == 0)
        .filter_map(|(id, _)| targets.body_keys.get(id))
        .collect();
    for binding in default_bindings {
        let DefaultBinding {
            body,
            label,
            unresolved_key,
            disputed,
        } = binding;
        let reason = if let Some(key) = unresolved_key {
            format!("its explicit owner style {key:#010x} did not resolve to a library appearance")
        } else if !unstyled.contains(&body) {
            "no owner body record states its style".to_owned()
        } else if disputed {
            "its material names another face style".to_owned()
        } else {
            match state.cached_bodies.get(&body) {
                Some(false) => continue,
                Some(true) => "its display cache states an inherited body style".to_owned(),
                None => "no display cache confirms that it has no own style".to_owned(),
            }
        };
        losses.push(SolidEdgeLossCode::DisplayBodyStyleAssumed.note(format!(
            "body {} is bound to the {label} style of DefaultStyles: {reason}",
            body.as_str()
        )));
    }
    if state.assumed_inline_count > 0 {
        losses.push(SolidEdgeLossCode::DisplayFaceStyleAssumed.note(format!(
            "{} face style word(s) with prefix 0x4006 were absent from the style library and \
             decoded from 4-bit OBGR nibbles with assumed quantization",
            state.assumed_inline_count
        )));
    }
    if !state.missing_style_keys.is_empty() {
        let keys: Vec<String> = state
            .missing_style_keys
            .iter()
            .map(|key| format!("{key:#010x}"))
            .collect();
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
            "style keys {} name no record or conflicting records of the style library",
            keys.join(", ")
        )));
    }

    Ok(Attached {
        summary: state.summary,
        unowned: state.unowned,
    })
}

fn read_libraries(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    losses: &mut Vec<LossNote>,
) -> Result<BTreeMap<u32, (String, library::StyleRecord)>, CodecError> {
    let mut library_paths: Vec<_> = member
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            CompoundEntry::Stream(stream) => {
                let rel = member.relative(stream.path())?;
                let index = parse_numeric_suffix(rel, LIBRARY_PREFIX)?;
                Some((index, rel.to_owned(), stream))
            }
            CompoundEntry::Storage(_) => None,
        })
        .collect();
    library_paths.sort_by_key(|(index, _, _)| *index);

    let mut paths = BTreeMap::new();
    let mut styles = HashMap::new();
    for (_, rel, entry) in library_paths {
        let Some(packed_stream) = unpack_opened(ctx, member.open(ctx, entry), &rel, losses)? else {
            continue;
        };
        let (records, error, bad_utf16) = library::parse_library(&packed_stream.bytes);
        if bad_utf16 > 0 {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "style library stream {rel} contains {bad_utf16} malformed UTF-16LE string(s) replaced with U+FFFD"
            )));
        }
        if let Some(error) = error {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "style library stream {rel} reads up to the record that does not parse: {error}"
            )));
        }
        for style in records
            .into_iter()
            .filter(library::StyleRecord::is_face_style)
        {
            paths.entry(style.key).or_insert_with(|| rel.clone());
            insert_consistent(&mut styles, style.key, style);
        }
    }
    Ok(paths
        .into_iter()
        .filter_map(|(key, path)| Some((key, (path, styles.remove(&key)??))))
        .collect())
}

fn read_default_styles(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<library::DefaultStyles>, CodecError> {
    let Some(entry) = member.stream(DEFAULT_STYLES_PATH) else {
        return Ok(None);
    };
    let view = match member.open(ctx, entry) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                SolidEdgeLossCode::DisplayStreamUnread
                    .note(format!("DefaultStyles stream did not open: {error}")),
            );
            return Ok(None);
        }
    };
    let parsed = library::parse_default_styles(view.window());
    if parsed.is_none() {
        losses.push(
            SolidEdgeLossCode::DisplayStreamUnread
                .note("DefaultStyles stream did not match the 12-byte layout"),
        );
    }
    Ok(parsed)
}

fn parse_numeric_suffix(path: &str, prefix: &str) -> Option<u32> {
    decimal_number(path.strip_prefix(prefix)?)
}

enum CacheSource<'s> {
    Stream(&'s CompoundStreamEntry),
    Storage(BTreeMap<String, &'s CompoundStreamEntry>),
}

fn collect_caches<'s>(member: &DocStreams<'s, '_>) -> BTreeMap<u32, (String, CacheSource<'s>)> {
    let mut streams: BTreeMap<u32, (String, &'s CompoundStreamEntry)> = BTreeMap::new();
    let mut storages: BTreeMap<u32, (String, BTreeMap<String, &'s CompoundStreamEntry>)> =
        BTreeMap::new();
    for entry in member.entries() {
        let CompoundEntry::Stream(stream) = entry else {
            continue;
        };
        let Some(rel) = member.relative(stream.path()) else {
            continue;
        };
        let Some(rest) = rel.strip_prefix(CACHE_PREFIX) else {
            continue;
        };
        if let Some((cache_id, child)) = rest.split_once('/') {
            if !child.is_empty() && cache_id.bytes().all(|b| b.is_ascii_digit()) {
                if let Ok(index) = cache_id.parse::<u32>() {
                    storages
                        .entry(index)
                        .or_insert_with(|| (format!("{CACHE_PREFIX}{cache_id}"), BTreeMap::new()))
                        .1
                        .insert(child.to_owned(), stream);
                }
            }
        } else if let Some(index) = parse_numeric_suffix(rel, CACHE_PREFIX) {
            streams.insert(index, (rel.to_owned(), stream));
        }
    }
    let mut out = BTreeMap::new();
    for (index, (name, entry)) in streams {
        out.insert(index, (name, CacheSource::Stream(entry)));
    }
    for (index, (name, children)) in storages {
        out.entry(index)
            .or_insert_with(|| (name, CacheSource::Storage(children)));
    }
    out
}

/// The finest triangle-strip level of a cache that reads, and its label. Checks
/// the `Info` stream of the cache.
fn finest_level<'v>(
    ctx: &DecodeContext<'_>,
    cache_name: &str,
    children: &BTreeMap<String, &CompoundStreamEntry>,
    open: impl Fn(&CompoundStreamEntry) -> Result<View<'v>, CodecError>,
    losses: &mut Vec<LossNote>,
) -> Result<Option<(String, cache::ParsedLevel)>, CodecError> {
    if let Some(entry) = children.get("Info") {
        let label = format!("{cache_name}/Info");
        if let Some(info) = unpack_opened(ctx, open(entry), &label, losses)? {
            if let Err(error) = cache::parse_info(&info.bytes) {
                losses.push(
                    SolidEdgeLossCode::DisplayStreamUnread
                        .note(format!("display cache {label} did not parse: {error}")),
                );
            }
        }
    }
    let mut levels: Vec<_> = children
        .iter()
        .filter_map(|(name, entry)| Some((cache::t1_level_number(name)?, name, entry)))
        .collect();
    levels.sort_by_key(|(number, _, _)| *number);
    if levels.is_empty() {
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
            "display cache {cache_name} stores no L<k>-T1 triangle-strip level"
        )));
    }
    for (_, name, entry) in levels {
        let label = format!("{cache_name}/{name}");
        let Some(stream) = unpack_opened(ctx, open(entry), &label, losses)? else {
            continue;
        };
        match cache::parse_level(&stream.bytes) {
            Ok(level) => return Ok(Some((label, level))),
            Err(error) => losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "display cache level {label} did not parse: {error}"
            ))),
        }
    }
    Ok(None)
}

fn attach_cache(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    (cache_name, source): (&str, CacheSource<'_>),
    targets: &Targets<'_>,
    state: &mut StyleState,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let found = match source {
        CacheSource::Stream(entry) => {
            let view = match member.open(ctx, entry) {
                Ok(view) => view,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    losses.push(
                        SolidEdgeLossCode::DisplayStreamUnread
                            .note(format!("display cache {cache_name} did not open: {error}")),
                    );
                    return Ok(());
                }
            };
            let padded = pad_truncated_cfb(ctx, view.window())?;
            let inner_view = match &padded {
                Some(bytes) => View::over_retained(bytes),
                None => view,
            };
            let inner = match CompoundSnapshot::new(ctx, inner_view) {
                Ok(snapshot) => snapshot,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                        "display cache {cache_name} compound stream did not open: {error}"
                    )));
                    return Ok(());
                }
            };
            let children = inner.entries().iter().filter_map(|entry| match entry {
                CompoundEntry::Stream(stream) => Some((stream.path().to_owned(), stream)),
                CompoundEntry::Storage(_) => None,
            });
            let open = |entry: &CompoundStreamEntry| inner.open(ctx, entry);
            finest_level(ctx, cache_name, &children.collect(), open, losses)?
        }
        CacheSource::Storage(children) => {
            let open = |entry: &CompoundStreamEntry| member.open(ctx, entry);
            finest_level(ctx, cache_name, &children, open, losses)?
        }
    };
    let Some((label, level)) = found else {
        return Ok(());
    };

    if let Some((faces, error)) = &level.unread {
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(if *faces == 0 {
            format!(
                "display cache level {label} keeps its faces, but its end does not read: {error}"
            )
        } else {
            format!(
                "display cache level {label} has {faces} face record(s) that do not read: {error}"
            )
        }));
    }
    if level.computed_normals > 0 {
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
            "display cache level {label} stores {} vertex normal(s) without a direction; each one \
             comes from a triangle of its strip",
            level.computed_normals
        )));
    }
    if level.overstated_faces > 0 {
        losses.push(SolidEdgeLossCode::DisplayMeshSizeOverstated.note(format!(
            "display cache level {label} has {} version-1 face mesh(es) whose declared byte \
             size includes an absent extra u32 lane",
            level.overstated_faces
        )));
    }
    if level.color_lane_faces > 0 {
        losses.push(
            SolidEdgeLossCode::DisplayMeshVertexColorUnread.note(format!(
                "display cache level {label} has {} face mesh(es) with unread per-vertex u32 \
                 colour lanes",
                level.color_lane_faces
            )),
        );
    }
    if level.skipped_strips > 0 {
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
            "display cache level {label} skipped {} invalid triangle strip(s)",
            level.skipped_strips
        )));
    }

    let Some(strips) = Strips::new(level.strips) else {
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
            "display cache level {label} stores no valid triangle strips; it is not transferred"
        )));
        return Ok(());
    };
    let owner = (level.all_have_owner_id && level.owner_ids.len() == 1)
        .then(|| level.owner_ids.first().copied())
        .flatten();
    let matched_body = owner.and_then(|owner| targets.body_keys.get(&owner).cloned());
    if let Some(body) = &matched_body {
        *state.cached_bodies.entry(body.clone()).or_default() |= level.inherits_body_style;
    }

    let mut triangle_groups = Vec::new();
    let mut bound_faces = BTreeSet::new();
    let mut unbound_faces = 0usize;
    let mut group_links: Vec<(String, Option<FaceId>, Option<u32>)> = Vec::new();
    for (face_num, (tris, style_word)) in level.grouped {
        let source_id = format!("se-face-{face_num}");
        let mut group = TessellationTriangleGroup::new(Some(source_id.clone()), tris);
        let bound_face = matched_body
            .as_ref()
            .and_then(|body| targets.face_node_ids.get(body))
            .and_then(|map| map.get(&face_num))
            .cloned();
        if let Some(face_id) = &bound_face {
            group = group.with_face(face_id.clone());
            bound_faces.insert(face_id.clone());
        } else {
            unbound_faces = unbound_faces
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("unbound face count overflow".into()))?;
        }
        triangle_groups.push(group);
        group_links.push((source_id, bound_face, style_word));
    }

    let of = match &matched_body {
        Some(body) => Meshed::Body {
            body: body.clone(),
            faces: bound_faces.into_iter().collect(),
        },
        None => Meshed::Display {
            definition: targets.root_definition.clone(),
        },
    };
    if matched_body.is_some() && unbound_faces > 0 {
        losses.push(SolidEdgeLossCode::DisplayMeshFaceUnbound.note(format!(
            "display cache level {label} left {unbound_faces} face group(s) unbound to B-rep faces"
        )));
    }

    let tess_id = tessellation_id(cache_name);
    let mut tess = match Tessellation::new(
        tess_id.clone(),
        TessellationMesh::ShadedStrips { strips },
        Vec::new(),
    ) {
        Ok(tess) => tess,
        Err(error) => {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "display cache level {label} failed tessellation admission: {error}"
            )));
            return Ok(());
        }
    };
    tess = tess.with_of(of);
    tess = match tess.with_triangle_groups(triangle_groups) {
        Ok(tess) => tess,
        Err(error) => {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "display cache level {label} failed triangle group admission: {error}"
            )));
            return Ok(());
        }
    };
    if level.all_have_uv && !level.uvs.is_empty() {
        if let Some(uv_name) = NonBlankString::new("uv") {
            let coords = TextureCoordinates {
                values: level.uvs,
                ..TextureCoordinates::new(uv_name, TextureCoordinateAddressing::Vertex)
            };
            tess = match tess.with_texture_coordinates(vec![coords]) {
                Ok(with_uv) => with_uv,
                Err(error) => {
                    losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                        "display cache level {label} failed texture coordinate admission: {error}"
                    )));
                    return Ok(());
                }
            };
        }
    } else if level.uv_faces > 0 {
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
            "display cache level {label} omits texture coordinates because not all face meshes \
             carry valid per-vertex UVs ({} UV face(s))",
            level.uv_faces
        )));
    }
    ctx.charge_entities(1, "admit Solid Edge display tessellation")?;
    ir.model.tessellations.push(tess);
    if matched_body.is_none() {
        state.unowned.push(UnownedMesh {
            tessellation: tess_id.clone(),
            level: label.clone(),
            owner,
        });
    }

    for (source_id, bound_face, style_word) in group_links {
        let Some(sw) = style_word else {
            continue;
        };
        let appearance_id = if (sw >> 24) == 0x80 {
            let found = state.ensure_library_appearance(ctx, sw, ir, losses)?;
            if found.is_none() {
                state.missing_style_keys.insert(sw);
            }
            found
        } else if (sw >> 16) == 0x4006 {
            if let Some(from_lib) = state.ensure_library_appearance(ctx, sw, ir, losses)? {
                Some(from_lib)
            } else {
                state.assumed_inline_count =
                    state.assumed_inline_count.checked_add(1).ok_or_else(|| {
                        CodecError::Malformed("assumed inline style count overflow".into())
                    })?;
                state.ensure_inline_appearance(ctx, sw, ir)?
            }
        } else {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "display cache level {label} face {source_id} stores unsupported style word \
                 {sw:#010x}; no appearance is bound"
            )));
            None
        };
        let Some(appearance_id) = appearance_id else {
            continue;
        };
        let target = match bound_face {
            Some(face_id) => AppearanceTarget::Face(face_id),
            None => AppearanceTarget::TriangleGroup {
                tessellation: tess_id.clone(),
                group: source_id.clone(),
            },
        };
        if state.bound_targets.insert(target.clone()) {
            push_binding(
                ctx,
                ir,
                face_binding_id(cache_name, &source_id),
                target,
                appearance_id,
            )?;
            state.summary.bindings_emitted = state
                .summary
                .bindings_emitted
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("appearance binding count overflow".into()))?;
        }
    }

    Ok(())
}

fn pad_truncated_cfb(ctx: &DecodeContext<'_>, bytes: &[u8]) -> Result<Option<Vec<u8>>, CodecError> {
    let Some(shift) = View::u16_le_at(bytes, 30) else {
        return Ok(None);
    };
    let sector_size = match shift {
        9 => 512usize,
        12 => 4096usize,
        _ => return Ok(None),
    };
    let Some(rem) = bytes.len().checked_rem(sector_size) else {
        return Ok(None);
    };
    if rem == 0 {
        return Ok(None);
    }
    let pad = sector_size
        .checked_sub(rem)
        .ok_or_else(|| CodecError::Malformed("padded cache size overflow".into()))?;
    let padded_len = bytes
        .len()
        .checked_add(pad)
        .ok_or_else(|| CodecError::Malformed("padded cache size overflow".into()))?;
    let mut padded = ctx.alloc_filled(padded_len, 0u8, "pad truncated Solid Edge display cache")?;
    if let Some(prefix) = padded.get_mut(..bytes.len()) {
        prefix.copy_from_slice(bytes);
    }
    Ok(Some(padded))
}

fn unpack_opened(
    ctx: &DecodeContext<'_>,
    opened: Result<View<'_>, CodecError>,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<packed::PackedStream>, CodecError> {
    let view = match opened {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                SolidEdgeLossCode::DisplayStreamUnread
                    .note(format!("{label} did not open: {error}")),
            );
            return Ok(None);
        }
    };
    let packed_stream = match packed::decode_packed(ctx, view)? {
        Ok(decoded) => decoded,
        Err(error) => {
            losses.push(
                SolidEdgeLossCode::DisplayStreamUnread
                    .note(format!("{label} could not be unpacked: {error}")),
            );
            return Ok(None);
        }
    };
    if packed_stream.extra_trailer_bytes > 0 {
        losses.push(SolidEdgeLossCode::DisplayPackedTrailerExtra.note(format!(
            "{label} ends with {} extra trailer byte(s)",
            packed_stream.extra_trailer_bytes
        )));
    }
    Ok(Some(packed_stream))
}

/// The appearance of a library style, and its fields that are not transferred.
fn build_appearance(
    id: AppearanceId,
    style: &library::StyleRecord,
) -> (Option<Appearance>, Vec<String>) {
    let mut unread = Vec::new();
    let transparency = style.transparency();
    let base_color = style.diffuse();
    if base_color.is_none() {
        unread.push("diffuse colour".to_owned());
    }
    if transparency.is_none() {
        unread.push("transparency".to_owned());
    }
    let scalars = [
        ("shininess".to_owned(), f64::from(style.scalars[0])),
        ("reflectivity".to_owned(), f64::from(style.scalars[2])),
        ("refraction".to_owned(), f64::from(style.scalars[3])),
    ];
    let channels = [
        ("ambient", style.colors[0]),
        ("specular", style.colors[2]),
        ("secondary", style.colors[3]),
        ("emission", style.colors[4]),
    ];
    let mut properties = BTreeMap::new();
    for (name, value) in scalars
        .into_iter()
        .chain(transparency.map(|value| ("transparency".to_owned(), value)))
    {
        match (NonBlankString::new(name.as_str()), FiniteReal::new(value)) {
            (Some(key), Some(real)) => {
                properties.insert(key, real);
            }
            _ => unread.push(name),
        }
    }
    for (channel, rgba) in channels {
        let components = rgba.map(|value| Some(f64::from(value)));
        if !Appearance::set_channel(&mut properties, channel, &components) {
            unread.push(channel.to_owned());
        }
    }
    unread.extend(style.images.iter().map(|path| format!("image {path:?}")));
    let name = (!style.name.is_empty()).then(|| style.name.clone());
    if base_color.is_none() && name.is_none() && properties.is_empty() {
        return (None, unread);
    }
    let appearance = Appearance {
        name,
        base_color,
        properties,
        ..Appearance::new(id)
    };
    (Some(appearance), unread)
}

fn build_inline_appearance(
    ctx: &DecodeContext<'_>,
    style_word: u32,
    ir: &mut CadIr,
) -> Result<Option<AppearanceId>, CodecError> {
    let a = f64::from((style_word >> 12) & 0x0f) / 15.0;
    let b = f64::from((style_word >> 8) & 0x0f) / 15.0;
    let g = f64::from((style_word >> 4) & 0x0f) / 15.0;
    let r = f64::from(style_word & 0x0f) / 15.0;
    let Some(base_color) = Color::new(r, g, b, a) else {
        return Ok(None);
    };
    let id = inline_appearance_id(style_word);
    ctx.charge_entities(1, "admit Solid Edge inline display appearance")?;
    ir.model.appearances.push(Appearance {
        base_color: Some(base_color),
        ..Appearance::new(id.clone())
    });
    Ok(Some(id))
}

fn push_binding(
    ctx: &DecodeContext<'_>,
    ir: &mut CadIr,
    id: AppearanceBindingId,
    target: AppearanceTarget,
    appearance: AppearanceId,
) -> Result<(), CodecError> {
    ctx.charge_entities(1, "admit Solid Edge appearance binding")?;
    ir.model.appearance_bindings.push(AppearanceBinding::new(
        id,
        InstanceTarget::new(target),
        appearance,
    ));
    Ok(())
}

fn library_appearance_id(stream: &str, key: u32) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "display", "appearance"),
        cadmpeg_ir::ids::IdentityKey::encode_key_text(&format!("{stream}:{key:#010x}")),
    )
}

fn inline_appearance_id(style_word: u32) -> AppearanceId {
    AppearanceId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "display", "appearance-inline"),
        cadmpeg_ir::ids::IdentityKey::encode_key_text(&format!("{style_word:#010x}")),
    )
}

fn body_binding_id(body: &BodyId) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "display", "binding-body"),
        cadmpeg_ir::ids::IdentityKey::encode_key_text(body.as_str()),
    )
}

fn face_binding_id(cache_name: &str, source_id: &str) -> AppearanceBindingId {
    AppearanceBindingId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "display", "binding-face"),
        cadmpeg_ir::ids::IdentityKey::encode_key_text(&format!("{cache_name}:{source_id}")),
    )
}

fn tessellation_id(cache_name: &str) -> TessellationId {
    TessellationId::compose(
        &cadmpeg_ir::identity_namespace!("solidedge", "display", "tessellation"),
        cadmpeg_ir::ids::IdentityKey::encode_key_text(cache_name),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support;

    fn default_styles_bytes(model: u32, construction: u32) -> Vec<u8> {
        let mut out = Vec::new();
        out.extend_from_slice(&1u32.to_le_bytes());
        out.extend_from_slice(&model.to_le_bytes());
        out.extend_from_slice(&construction.to_le_bytes());
        out
    }

    #[test]
    fn emits_only_used_appearances_and_charges_default_body_style() {
        let mut lib_plain =
            library::synthetic_face_style(0x8000_0007, "Steel", [0.5, 0.5, 0.6, 1.0], 0.2);
        lib_plain.extend_from_slice(&library::synthetic_face_style(
            0x8000_0009,
            "Ghost",
            [0.1, 0.8, 0.2, 1.0],
            0.5,
        ));
        let mut lib_packed = packed::encode_packed_stored(&lib_plain);
        lib_packed.push(0xED);

        let streams = vec![
            ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
            ("Display/Styles/Library0", lib_packed),
            (
                "Display/Styles/DefaultStyles",
                default_styles_bytes(0x8000_0007, 0x8000_0009),
            ),
        ];
        let decoded = test_support::decode(test_support::document(&streams));
        let ir = decoded.ir();
        assert_eq!(ir.model.appearances.len(), 1);
        assert_eq!(ir.model.appearances[0].name.as_deref(), Some("Ghost"));
        let color = ir.model.appearances[0].base_color.unwrap();
        assert!((color.a.get() - 0.5).abs() < 1e-6);
        assert_eq!(ir.model.appearance_bindings.len(), 1);
        let losses = &decoded.report().losses;
        assert!(losses
            .iter()
            .any(|l| l.code == SolidEdgeLossCode::DisplayPackedTrailerExtra.note("").code));
        assert!(losses
            .iter()
            .any(|l| l.code == SolidEdgeLossCode::DisplayBodyStyleAssumed.note("").code));
        assert!(!losses
            .iter()
            .any(|l| l.code == SolidEdgeLossCode::AttributesPending.note("").code));
    }

    #[test]
    fn keeps_attributes_pending_when_no_style_binds() {
        let lib_plain =
            library::synthetic_face_style(0x8000_0007, "Steel", [0.5, 0.5, 0.6, 1.0], 0.0);
        let streams = vec![
            ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
            (
                "Display/Styles/Library0",
                packed::encode_packed_stored(&lib_plain),
            ),
            ("Display/Styles/DefaultStyles", default_styles_bytes(0, 0)),
        ];
        let decoded = test_support::decode(test_support::document(&streams));
        assert!(decoded.ir().model.appearances.is_empty());
        assert!(decoded.ir().model.appearance_bindings.is_empty());
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|l| l.code == SolidEdgeLossCode::AttributesPending.note("").code));
    }

    #[test]
    fn emits_storage_cache_display_mesh_when_no_brep_and_charges_losses() {
        let level_plain = cache::synthetic_level(&[
            cache::SyntheticFace {
                face_num: 10,
                owner_id: Some(1),
                inherited: None,
                style_word: Some(0x4006_f887),
                format: cache::VERTEX_FORMAT_UV,
                overstate: true,
            },
            cache::SyntheticFace {
                face_num: 20,
                owner_id: Some(1),
                inherited: None,
                style_word: Some(0x8000_0007),
                format: cache::VERTEX_FORMAT_COLOR,
                overstate: false,
            },
            cache::SyntheticFace {
                face_num: 30,
                owner_id: Some(1),
                inherited: None,
                style_word: Some(0x8000_0099),
                format: cache::VERTEX_FORMAT_COLOR,
                overstate: false,
            },
        ]);
        let mut lib_plain =
            library::synthetic_face_style(0x8000_0007, "Paint", [0.8, 0.2, 0.1, 1.0], 0.0);
        lib_plain.extend_from_slice(&library::synthetic_face_style(
            0x8000_0008,
            "Unused",
            [0.1, 0.1, 0.1, 1.0],
            0.0,
        ));
        let streams = vec![
            (
                "Display/Styles/Library0",
                packed::encode_packed_stored(&lib_plain),
            ),
            (
                "Display/Cache0/L0-T1",
                packed::encode_packed_stored(&level_plain),
            ),
        ];
        let decoded = test_support::decode(test_support::document(&streams));
        let ir = decoded.ir();
        assert!(ir.geometry.bodies.is_empty());
        assert_eq!(ir.model.tessellations.len(), 1);
        assert!(matches!(
            ir.model.tessellations[0].of,
            Meshed::Display { .. }
        ));
        assert_eq!(ir.model.tessellations[0].triangle_groups().len(), 3);
        assert_eq!(ir.model.appearances.len(), 2);
        assert_eq!(ir.model.appearance_bindings.len(), 2);
        let losses = &decoded.report().losses;
        for code in [
            SolidEdgeLossCode::DisplayFaceStyleAssumed,
            SolidEdgeLossCode::DisplayMeshVertexColorUnread,
            SolidEdgeLossCode::DisplayMeshFaceUnbound,
            SolidEdgeLossCode::DisplayMeshSizeOverstated,
            SolidEdgeLossCode::DisplayStreamUnread,
        ] {
            assert!(
                losses.iter().any(|l| l.code == code.note("").code),
                "missing loss {code:?}"
            );
        }
        assert!(losses.iter().any(|l| {
            l.code == SolidEdgeLossCode::DisplayStreamUnread.note("").code
                && l.message.contains("omits texture coordinates")
        }));
        let report = cadmpeg_check::validate::validate_neutral(ir).unwrap();
        assert!(report.is_ok(), "{:?}", report.findings);
    }

    #[test]
    fn prefers_library_record_for_0x4006_style_without_loss() {
        let level_plain = cache::synthetic_level(&[cache::SyntheticFace {
            face_num: 10,
            owner_id: Some(1),
            inherited: None,
            style_word: Some(0x4006_2887),
            format: cache::VERTEX_FORMAT_UV,
            overstate: false,
        }]);
        let lib_plain = library::synthetic_face_style(
            0x4006_2887,
            "0x40062887",
            [0.439, 0.502, 0.502, 1.0],
            0.8667,
        );
        let streams = vec![
            (
                "Display/Styles/Library0",
                packed::encode_packed_stored(&lib_plain),
            ),
            (
                "Display/Cache0/L0-T1",
                packed::encode_packed_stored(&level_plain),
            ),
        ];
        let decoded = test_support::decode(test_support::document(&streams));
        let ir = decoded.ir();
        assert_eq!(ir.model.appearances.len(), 1);
        assert_eq!(ir.model.appearances[0].name.as_deref(), Some("0x40062887"));
        let color = ir.model.appearances[0].base_color.unwrap();
        assert!((color.r.get() - 0.439).abs() < 1e-3);
        assert!((color.a.get() - (1.0 - 0.8667)).abs() < 1e-3);
        assert!(!ir.model.tessellations[0].texture_coordinates().is_empty());
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|l| l.code == SolidEdgeLossCode::DisplayFaceStyleAssumed.note("").code));
    }

    #[test]
    fn non_diffuse_style_colors_are_transferred_to_appearance_properties() {
        let lib_plain =
            library::synthetic_face_style(0x8000_0007, "Paint", [0.8, 0.2, 0.1, 1.0], 0.0);
        let streams = vec![
            ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
            (
                "Display/Styles/Library0",
                packed::encode_packed_stored(&lib_plain),
            ),
            (
                "Display/Styles/DefaultStyles",
                default_styles_bytes(0x8000_0007, 0x8000_0007),
            ),
        ];
        let decoded = test_support::decode(test_support::document(&streams));
        let props = &decoded.ir().model.appearances[0].properties;
        for (key, expected) in [
            ("ambient.r", 0.1_f64),
            ("specular.r", 0.9_f64),
            ("secondary.r", 0.4_f64),
            ("emission.r", 0.0_f64),
        ] {
            let value = props.iter().find(|(k, _)| k.as_str() == key).map_or_else(
                || panic!("missing appearance property {key}"),
                |(_, v)| v.get(),
            );
            assert!((value - expected).abs() < 1e-5, "{key}: {value}");
        }
    }

    fn face(face_num: u32) -> cache::SyntheticFace {
        cache::SyntheticFace {
            face_num,
            owner_id: Some(1),
            inherited: None,
            style_word: None,
            format: cache::VERTEX_FORMAT_UV,
            overstate: false,
        }
    }

    /// The bytes of one [`face`] in a level, without the level header.
    fn face_length() -> usize {
        cache::synthetic_level(&[face(10)]).len() - 5
    }

    fn decode_levels(levels: &[(&'static str, &[u8])]) -> cadmpeg_ir::codec::DecodeResult {
        let streams: Vec<_> = levels
            .iter()
            .map(|(name, level)| (*name, packed::encode_packed_stored(level)))
            .collect();
        test_support::decode(test_support::document(&streams))
    }

    fn triangles(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<usize> {
        let meshes = result.ir().model.tessellations.iter();
        meshes
            .map(cadmpeg_ir::tessellation::Tessellation::triangle_count)
            .collect()
    }

    fn unread(result: &cadmpeg_ir::codec::DecodeResult) -> usize {
        test_support::messages(result, "display.stream-unread").len()
    }

    #[test]
    fn a_face_that_does_not_read_costs_only_itself() {
        let mut level = cache::synthetic_level(&[face(10), face(20), face(30)]);
        assert_eq!(
            triangles(&decode_levels(&[("Display/Cache0/L0-T1", &level)])),
            [3]
        );
        let mesh_version = 4 + face_length() + 8 + 60 + 2;
        assert_eq!(level[mesh_version - 2..=mesh_version], [2, 0, 0]);
        level[mesh_version] = 9;
        let result = decode_levels(&[("Display/Cache0/L0-T1", &level)]);
        assert_eq!(triangles(&result), [2]);
        assert_eq!(unread(&result), 1);

        level[4 + face_length() + crate::layout::display_cache_face_header::HDR_SIZE] = 0xff;
        let result = decode_levels(&[("Display/Cache0/L0-T1", &level)]);
        assert_eq!(triangles(&result), [1]);
        assert_eq!(unread(&result), 1);
    }

    #[test]
    fn a_coarser_level_replaces_a_finer_one_that_does_not_read() {
        let coarse = cache::synthetic_level(&[face(10)]);
        let fine = &cache::synthetic_level(&[face(10), face(20)])[..40];
        let result = decode_levels(&[
            ("Display/Cache0/L0-T1", fine),
            ("Display/Cache0/L1-T1", &coarse),
        ]);
        assert_eq!(triangles(&result), [1]);
        assert_eq!(unread(&result), 1);
    }

    #[test]
    fn a_zero_normal_takes_the_normal_of_its_triangle() {
        let mut level = cache::synthetic_level(&[face(10)]);
        let normals = 4 + 8 + 60 + 20 + 4 * 24;
        assert_eq!(level[normals + 8..normals + 12], 1.0_f32.to_le_bytes());
        level[normals..normals + 12].fill(0);
        let result = decode_levels(&[("Display/Cache0/L0-T1", &level)]);
        assert_eq!(triangles(&result), [1]);
        let normal = result.ir().model.tessellations[0].vertex_normals()[0].get();
        assert!((normal.z - 1.0).abs() < 1e-12);
        assert_eq!(unread(&result), 1);
    }

    fn styled(library: &[u8]) -> cadmpeg_ir::codec::DecodeResult {
        test_support::decode(test_support::document(&[
            ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
            (
                "Display/Styles/Library0",
                packed::encode_packed_stored(library),
            ),
            (
                "Display/Styles/DefaultStyles",
                default_styles_bytes(0x8000_0007, 0x8000_0007),
            ),
        ]))
    }

    #[test]
    fn a_library_keeps_the_styles_before_a_record_that_does_not_read() {
        let mut library =
            library::synthetic_face_style(0x8000_0007, "Paint", [0.8, 0.2, 0.1, 1.0], 0.0);
        library.extend_from_slice(&[9; 4]);
        let result = styled(&library);
        assert_eq!(result.ir().model.appearances.len(), 1);
        assert_eq!(unread(&result), 1);
    }

    #[test]
    fn a_wrong_transparency_keeps_the_colour_and_is_charged() {
        let library =
            library::synthetic_face_style(0x8000_0007, "Paint", [0.8, 0.2, 0.1, 1.0], 1.2);
        let result = styled(&library);
        let color = result.ir().model.appearances[0].base_color.unwrap();
        assert!((color.r.get() - 0.8).abs() < 1e-6);
        assert!((color.a.get() - 1.0).abs() < 1e-12);
        let lost = test_support::messages(&result, "display.style-field-unread");
        assert_eq!(lost.len(), 1);
    }

    #[test]
    fn the_image_of_a_used_style_is_charged() {
        let mut library =
            library::synthetic_face_style(0x8000_0007, "Paint", [0.8, 0.2, 0.1, 1.0], 0.0);
        let empty_slot: Vec<u8> = [&24_u32.to_le_bytes()[..], &[0; 24]].concat();
        let slot = library
            .windows(empty_slot.len())
            .position(|window| window == empty_slot)
            .unwrap();
        let path: Vec<u16> = "wood.jpg\0".encode_utf16().collect();
        let mut image = 1_u32.to_le_bytes().to_vec();
        image.extend_from_slice(&[0; 72]);
        image.extend_from_slice(&u32::try_from(path.len()).unwrap().to_le_bytes());
        image.extend(path.into_iter().flat_map(u16::to_le_bytes));
        image.extend_from_slice(&[0; 4]);
        library.splice(slot..slot + empty_slot.len(), image);
        let result = styled(&library);
        assert!(result.ir().model.appearances[0].base_color.is_some());
        let lost = test_support::messages(&result, "display.style-field-unread");
        assert_eq!(lost.len(), 1);
        assert!(lost[0].contains("wood.jpg"));
    }

    #[test]
    fn a_style_key_with_conflicting_records_binds_no_appearance() {
        let style = |name, color| library::synthetic_face_style(0x8000_0007, name, color, 0.0);
        let red = style("Red", [0.9, 0.1, 0.1, 1.0]);
        let blue = style("Blue", [0.1, 0.1, 0.9, 1.0]);
        for (first, second) in [
            ([red.clone(), blue.clone()].concat(), red.clone()),
            (red, blue),
        ] {
            let decoded = test_support::decode(test_support::document(&[
                ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
                (
                    "Display/Styles/Library0",
                    packed::encode_packed_stored(&first),
                ),
                (
                    "Display/Styles/Library1",
                    packed::encode_packed_stored(&second),
                ),
                (
                    "Display/Styles/DefaultStyles",
                    default_styles_bytes(0x8000_0007, 0x8000_0007),
                ),
            ]));
            assert!(decoded.ir().model.appearances.is_empty());
            let unread = test_support::messages(&decoded, "display.stream-unread");
            assert!(unread.iter().any(|message| message.contains("0x80000007")));
        }
    }
}
