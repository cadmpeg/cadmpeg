// SPDX-License-Identifier: Apache-2.0
//! Transfer of Solid Edge style libraries, body styles, face styles, and
//! stored display meshes (`docs/formats/solidedge.md` §16).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot, CompoundStreamEntry};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId, ProductDefinitionId};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::tessellation::{
    Meshed, Strips, Tessellation, TessellationId, TessellationMesh, TessellationTriangleGroup,
    TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::CadIr;

use crate::body_records;
use crate::container::DocStreams;
use crate::loss::SolidEdgeLossCode;
use crate::packed;
use crate::psm::{Cluster, TypeTable};

pub(crate) mod cache;
pub(crate) mod library;

const LIBRARY_PREFIX: &str = "Display/Styles/Library";
const DEFAULT_STYLES_PATH: &str = "Display/Styles/DefaultStyles";
const CACHE_PREFIX: &str = "Display/Cache";

fn read_u32(bytes: &[u8], at: usize) -> Result<u32, String> {
    View::u32_le_at(bytes, at).ok_or_else(|| format!("truncated u32 at {at}"))
}

fn read_f32(bytes: &[u8], at: usize) -> Result<f32, String> {
    Ok(f32::from_bits(read_u32(bytes, at)?))
}

/// What the display pass transferred into the IR.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) bound_bodies: usize,
    pub(crate) bindings_emitted: usize,
}

/// Decoded B-rep target maps passed into [`attach`].
pub(crate) struct Targets<'a> {
    pub(crate) body_keys: &'a BTreeMap<u32, BodyId>,
    pub(crate) face_node_ids: &'a BTreeMap<BodyId, BTreeMap<u32, FaceId>>,
    pub(crate) design_bodies: &'a [BodyId],
    pub(crate) root_definition: &'a ProductDefinitionId,
}

struct StyleState {
    library: BTreeMap<u32, (String, library::StyleRecord)>,
    emitted: BTreeMap<u32, AppearanceId>,
    inline_styles: BTreeMap<u32, AppearanceId>,
    bound_targets: BTreeSet<AppearanceTarget>,
    assumed_inline_count: usize,
    missing_style_keys: usize,
    summary: Summary,
}

impl StyleState {
    fn ensure_library_appearance(
        &mut self,
        ctx: &DecodeContext<'_>,
        key: u32,
        ir: &mut CadIr,
    ) -> Result<Option<AppearanceId>, CodecError> {
        if let Some(existing) = self.emitted.get(&key) {
            return Ok(Some(existing.clone()));
        }
        let Some((rel, style)) = self.library.get(&key) else {
            return Ok(None);
        };
        let appearance_id = library_appearance_id(rel, key);
        let Some(appearance) = build_appearance(appearance_id.clone(), style) else {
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

/// Transfer used styles from `Display/Styles/Library<n>`, `DefaultStyles`,
/// `CLSID_JMPartOwner` body styles, and `Display/Cache<n>` stored display
/// meshes into `ir`.
pub(crate) fn attach(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    psm: Option<(&Cluster<'_>, &TypeTable)>,
    targets: &Targets<'_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Summary, CodecError> {
    let library = read_libraries(ctx, member, losses)?;
    let default_styles = read_default_styles(ctx, member, losses)?;
    let explicit_styles = psm
        .map(|(cluster, types)| body_records::body_styles(cluster, types))
        .unwrap_or_default();
    let design_set: BTreeSet<&BodyId> = targets.design_bodies.iter().collect();
    let mut state = StyleState {
        library,
        emitted: BTreeMap::new(),
        inline_styles: BTreeMap::new(),
        bound_targets: BTreeSet::new(),
        assumed_inline_count: 0,
        missing_style_keys: 0,
        summary: Summary::default(),
    };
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
        let Some(appearance_id) = state.ensure_library_appearance(ctx, style_key, ir)? else {
            state.missing_style_keys += 1;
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
            state.summary.bound_bodies += 1;
            state.summary.bindings_emitted += 1;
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
            let Some(appearance_id) = state.ensure_library_appearance(ctx, key, ir)? else {
                state.missing_style_keys += 1;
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
                state.summary.bound_bodies += 1;
                state.summary.bindings_emitted += 1;
                let message = match unresolved_explicit_bodies.get(&body_id) {
                    Some(style_key) => format!(
                        "body {} stores explicit owner style {style_key:#010x}, which did not \
                         resolve to a library appearance; bound the {label} style from \
                         DefaultStyles",
                        body_id.as_str()
                    ),
                    None => format!(
                        "body {} stores no explicit owner style (style word 0 or no parsed owner \
                         body record); bound the {label} style from DefaultStyles, which may \
                         differ if an appearance override lives in an unread record",
                        body_id.as_str()
                    ),
                };
                losses.push(SolidEdgeLossCode::DisplayBodyStyleAssumed.note(message));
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
    if state.assumed_inline_count > 0 {
        losses.push(SolidEdgeLossCode::DisplayFaceStyleAssumed.note(format!(
            "{} face style word(s) with prefix 0x4006 were absent from the style library and \
             decoded from 4-bit OBGR nibbles with assumed quantization",
            state.assumed_inline_count
        )));
    }
    if state.missing_style_keys > 0 {
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
            "{} style key reference(s) did not resolve in the style library",
            state.missing_style_keys
        )));
    }

    Ok(state.summary)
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

    let mut style_map: BTreeMap<u32, (String, library::StyleRecord)> = BTreeMap::new();
    for (_, rel, entry) in library_paths {
        let Some(packed_stream) = open_and_unpack(ctx, member, entry, &rel, losses)? else {
            continue;
        };
        let records = match library::parse_library(&packed_stream.bytes) {
            Ok(records) => records,
            Err(error) => {
                losses.push(
                    SolidEdgeLossCode::DisplayStreamUnread
                        .note(format!("style library stream {rel} did not parse: {error}")),
                );
                continue;
            }
        };
        for (key, style) in library::index_face_styles(records) {
            style_map.entry(key).or_insert_with(|| (rel.clone(), style));
        }
    }
    Ok(style_map)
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
    let rest = path.strip_prefix(prefix)?;
    if rest.is_empty() || !rest.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    rest.parse().ok()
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

fn attach_cache(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    (cache_name, source): (&str, CacheSource<'_>),
    targets: &Targets<'_>,
    state: &mut StyleState,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let (label, raw_level) = match source {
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
            if let Some(info_entry) = inner.stream("Info") {
                check_inner_info(ctx, &inner, info_entry, cache_name, losses)?;
            }
            let level_names: Vec<&str> = inner
                .entries()
                .iter()
                .filter_map(|e| match e {
                    CompoundEntry::Stream(s) => Some(s.path()),
                    CompoundEntry::Storage(_) => None,
                })
                .collect();
            let Some(level_name) = cache::finest_t1_level(level_names).map(str::to_owned) else {
                losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                    "display cache {cache_name} stores no L<k>-T1 triangle-strip level"
                )));
                return Ok(());
            };
            let Some(level_entry) = inner.stream(&level_name) else {
                return Ok(());
            };
            let label = format!("{cache_name}/{level_name}");
            let lv_view = match inner.open(ctx, level_entry) {
                Ok(view) => view,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(error) => {
                    losses.push(
                        SolidEdgeLossCode::DisplayStreamUnread
                            .note(format!("display cache level {label} did not open: {error}")),
                    );
                    return Ok(());
                }
            };
            let Some(packed_stream) = unpack_stream(ctx, lv_view, &label, losses)? else {
                return Ok(());
            };
            (label, packed_stream.bytes)
        }
        CacheSource::Storage(children) => {
            if let Some(info_entry) = children.get("Info") {
                let info_label = format!("{cache_name}/Info");
                if let Some(packed_info) =
                    open_and_unpack(ctx, member, info_entry, &info_label, losses)?
                {
                    if let Err(error) = cache::parse_info(&packed_info.bytes) {
                        losses
                            .push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                                "display cache {info_label} did not parse: {error}"
                            )));
                    }
                }
            }
            let Some(level_name) =
                cache::finest_t1_level(children.keys().map(String::as_str)).map(str::to_owned)
            else {
                losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                    "display cache {cache_name} stores no L<k>-T1 triangle-strip level"
                )));
                return Ok(());
            };
            let level_entry = children[&level_name];
            let label = format!("{cache_name}/{level_name}");
            let Some(packed_stream) = open_and_unpack(ctx, member, level_entry, &label, losses)?
            else {
                return Ok(());
            };
            (label, packed_stream.bytes)
        }
    };

    let level = match cache::parse_level(&raw_level) {
        Ok(level) => level,
        Err(error) => {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "display cache level {label} did not parse: {error}"
            )));
            return Ok(());
        }
    };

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
    let matched_body = if level.all_have_owner_id && level.owner_ids.len() == 1 {
        level
            .owner_ids
            .iter()
            .next()
            .and_then(|only| targets.body_keys.get(only).cloned())
    } else {
        None
    };

    let mut triangle_groups = Vec::with_capacity(level.grouped.len());
    let mut bound_faces = BTreeSet::new();
    let mut unbound_faces = 0usize;
    let mut group_links: Vec<(String, Option<FaceId>, Option<u32>)> =
        Vec::with_capacity(level.grouped.len());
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
            unbound_faces += 1;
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
    if matched_body.is_none() {
        losses.push(SolidEdgeLossCode::DisplayMeshFaceUnbound.note(format!(
            "display cache level {label} could not be bound to a decoded B-rep body; emitted as \
             a display mesh"
        )));
    } else if unbound_faces > 0 {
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
                name: uv_name,
                addressing: TextureCoordinateAddressing::Vertex,
                values: level.uvs,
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

    for (source_id, bound_face, style_word) in group_links {
        let Some(sw) = style_word else {
            continue;
        };
        let appearance_id = if (sw >> 24) == 0x80 {
            let found = state.ensure_library_appearance(ctx, sw, ir)?;
            if found.is_none() {
                state.missing_style_keys += 1;
            }
            found
        } else if (sw >> 16) == 0x4006 {
            if let Some(from_lib) = state.ensure_library_appearance(ctx, sw, ir)? {
                Some(from_lib)
            } else {
                state.assumed_inline_count += 1;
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
            state.summary.bindings_emitted += 1;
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
    let rem = bytes.len() % sector_size;
    if rem == 0 {
        return Ok(None);
    }
    let padded_len = bytes
        .len()
        .checked_add(sector_size - rem)
        .ok_or_else(|| CodecError::Malformed("padded cache size overflow".into()))?;
    let mut padded = ctx.alloc_filled(padded_len, 0u8, "pad truncated Solid Edge display cache")?;
    padded[..bytes.len()].copy_from_slice(bytes);
    Ok(Some(padded))
}

fn check_inner_info(
    ctx: &DecodeContext<'_>,
    inner: &CompoundSnapshot<'_>,
    entry: &CompoundStreamEntry,
    cache_name: &str,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let label = format!("{cache_name}/Info");
    let view = match inner.open(ctx, entry) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(
                SolidEdgeLossCode::DisplayStreamUnread
                    .note(format!("display cache {label} did not open: {error}")),
            );
            return Ok(());
        }
    };
    let Some(packed_stream) = unpack_stream(ctx, view, &label, losses)? else {
        return Ok(());
    };
    if let Err(error) = cache::parse_info(&packed_stream.bytes) {
        losses.push(
            SolidEdgeLossCode::DisplayStreamUnread
                .note(format!("display cache {label} did not parse: {error}")),
        );
    }
    Ok(())
}

fn open_and_unpack(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    entry: &CompoundStreamEntry,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<packed::PackedStream>, CodecError> {
    let view = match member.open(ctx, entry) {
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
    unpack_stream(ctx, view, label, losses)
}

fn unpack_stream(
    ctx: &DecodeContext<'_>,
    view: View<'_>,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Result<Option<packed::PackedStream>, CodecError> {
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

fn build_appearance(id: AppearanceId, style: &library::StyleRecord) -> Option<Appearance> {
    let base_color = style
        .diffuse_rgba()
        .and_then(|[r, g, b, a]| Color::new(r, g, b, a));
    let mut properties = BTreeMap::new();
    for (name, value) in [
        ("shininess", style.scalars[0]),
        ("transparency", style.scalars[1]),
        ("reflectivity", style.scalars[2]),
        ("refraction", style.scalars[3]),
    ] {
        if let Some(real) = FiniteReal::new(f64::from(value)) {
            if let Some(key) = NonBlankString::new(name) {
                properties.insert(key, real);
            }
        }
    }
    let name = (!style.name.is_empty()).then(|| style.name.clone());
    if base_color.is_none() && name.is_none() && properties.is_empty() {
        return None;
    }
    Some(Appearance {
        id,
        name,
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color,
        properties,
        textures: Vec::new(),
    })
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
        id: id.clone(),
        name: None,
        asset_guid: None,
        library_id: None,
        visual_guid: None,
        physical_token: None,
        schema: None,
        category: None,
        base_color: Some(base_color),
        properties: BTreeMap::new(),
        textures: Vec::new(),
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
    ir.model.appearance_bindings.push(AppearanceBinding {
        id,
        target: InstanceTarget::new(target),
        appearance,
        precedence: None,
        source_entity_id: None,
        visible: None,
        channels: BTreeMap::new(),
        native_ref: None,
    });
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
        // sphere_partition() carries no role attribute, so it takes the construction default;
        // the unused model style is omitted.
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
    fn charges_display_stream_unread_on_bad_library_and_defaults() {
        let bad = b"not-packed".to_vec();
        let streams = vec![
            ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
            ("Display/Styles/Library0", bad.clone()),
            ("Display/Styles/DefaultStyles", bad),
        ];
        let decoded = test_support::decode(test_support::document(&streams));
        let unread_code = SolidEdgeLossCode::DisplayStreamUnread.note("").code;
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .filter(|l| l.code == unread_code)
                .count()
                >= 2
        );
    }

    #[test]
    fn emits_storage_cache_display_mesh_when_no_brep_and_charges_losses() {
        let level_plain = cache::synthetic_level(&[
            cache::SyntheticFace {
                face_num: 10,
                owner_id: Some(1),
                style_word: Some(0x4006_f887),
                format: cache::VERTEX_FORMAT_UV,
                overstate: true,
            },
            cache::SyntheticFace {
                face_num: 20,
                owner_id: Some(1),
                style_word: Some(0x8000_0007),
                format: cache::VERTEX_FORMAT_COLOR,
                overstate: false,
            },
            cache::SyntheticFace {
                face_num: 30,
                owner_id: Some(1),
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
        let report = cadmpeg_ir::validate::validate_neutral(ir).unwrap();
        assert!(report.is_ok(), "{:?}", report.findings);
    }

    #[test]
    fn unsupported_face_style_word_and_zero_style_word_behave_distinctly() {
        let level_plain = cache::synthetic_level(&[
            cache::SyntheticFace {
                face_num: 10,
                owner_id: Some(1),
                style_word: Some(0),
                format: cache::VERTEX_FORMAT_UV,
                overstate: false,
            },
            cache::SyntheticFace {
                face_num: 20,
                owner_id: Some(1),
                style_word: Some(0x1234_5678),
                format: cache::VERTEX_FORMAT_UV,
                overstate: false,
            },
        ]);
        let streams = vec![(
            "Display/Cache0/L0-T1",
            packed::encode_packed_stored(&level_plain),
        )];
        let decoded = test_support::decode(test_support::document(&streams));
        let ir = decoded.ir();
        assert!(ir.model.appearances.is_empty());
        assert!(ir.model.appearance_bindings.is_empty());
        let unread_code = SolidEdgeLossCode::DisplayStreamUnread.note("").code;
        let sw_losses: Vec<_> = decoded
            .report()
            .losses
            .iter()
            .filter(|l| l.code == unread_code && l.message.contains("style word"))
            .collect();
        assert_eq!(sw_losses.len(), 1);
        assert!(sw_losses[0].message.contains("0x12345678"));
    }

    #[test]
    fn empty_strip_cache_and_partial_uv_cache_charge_display_stream_unread() {
        // One face with a 2-vertex strip produces no valid strips.
        let mut short_level = vec![0x04, 0x00, 1, 2];
        short_level.extend_from_slice(&[0x03, 0x00, 1, 2]);
        short_level.extend_from_slice(&57u32.to_le_bytes());
        short_level.extend_from_slice(&0x46u32.to_le_bytes());
        short_level.extend_from_slice(&10u32.to_le_bytes());
        for _ in 0..6 {
            short_level.extend_from_slice(&0.0f64.to_le_bytes());
        }
        let n = 2u32;
        let actual_size = 12 + n * 45 + 1;
        short_level.extend_from_slice(&[0x02, 0x00, 0, 2]);
        short_level.extend_from_slice(&actual_size.to_le_bytes());
        short_level.extend_from_slice(&n.to_le_bytes());
        short_level.extend_from_slice(&0u32.to_le_bytes());
        short_level.extend_from_slice(&[cache::VERTEX_FORMAT_UV, 0, 0, 0]);
        for p in [[0.0f64, 0.0, 0.0], [0.01, 0.0, 0.0]] {
            for c in p {
                short_level.extend_from_slice(&c.to_le_bytes());
            }
        }
        for _ in 0..2 {
            for c in [0.0f32, 0.0, 1.0] {
                short_level.extend_from_slice(&c.to_le_bytes());
            }
        }
        for _ in 0..2 {
            short_level.extend_from_slice(&0.25f32.to_le_bytes());
            short_level.extend_from_slice(&0.75f32.to_le_bytes());
        }
        short_level.extend_from_slice(&[0u8; 2]);
        short_level.extend_from_slice(&[0xED, 0xED, 0xED]);
        let decoded = test_support::decode(test_support::document(&[(
            "Display/Cache0/L0-T1",
            packed::encode_packed_stored(&short_level),
        )]));
        assert!(decoded.ir().model.tessellations.is_empty());
        let unread_code = SolidEdgeLossCode::DisplayStreamUnread.note("").code;
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|l| l.code == unread_code && l.message.contains("no valid triangle strips")));

        // One UV face with a non-finite UV drops texture coordinates and charges a loss.
        let mut nan_uv = cache::synthetic_level(&[cache::SyntheticFace {
            face_num: 10,
            owner_id: Some(1),
            style_word: None,
            format: cache::VERTEX_FORMAT_UV,
            overstate: false,
        }]);
        let uv_at = 4 + 8 + 60 + 20 + 4 * 24 + 4 * 12;
        nan_uv[uv_at..uv_at + 4].copy_from_slice(&f32::NAN.to_le_bytes());
        let decoded = test_support::decode(test_support::document(&[(
            "Display/Cache0/L0-T1",
            packed::encode_packed_stored(&nan_uv),
        )]));
        assert_eq!(decoded.ir().model.tessellations.len(), 1);
        assert!(decoded.ir().model.tessellations[0]
            .texture_coordinates()
            .is_empty());
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|l| l.code == unread_code && l.message.contains("omits texture coordinates")));
    }

    #[test]
    fn explicit_body_style_unbound_and_missing_library_report_accurate_losses() {
        let mut rec_bound = test_support::body_record(1, 0x0c, 10, &[10], "");
        rec_bound[8..12].copy_from_slice(&7u32.to_le_bytes());
        rec_bound[12..16].copy_from_slice(&0x8000_0055u32.to_le_bytes());
        let mut rec_unbound = test_support::body_record(1, 0x0c, 11, &[11], "");
        rec_unbound[8..12].copy_from_slice(&99u32.to_le_bytes());
        rec_unbound[12..16].copy_from_slice(&0x8000_0066u32.to_le_bytes());
        let owner_body = test_support::part_owner_bodies(1, &[rec_bound, rec_unbound]);
        let (cluster_bytes, map_bytes) = test_support::cluster_and_map(&[test_support::Object {
            id: 1,
            form: 0,
            flags: 0,
            body: owner_body[8..].to_vec(),
        }]);
        let tt_bytes = test_support::type_table(&["CLSID_JMPartOwner"], &[0xffff]);
        let maps = [(0, crate::psm::SpaceMap::parse(&map_bytes).unwrap())];
        let types = crate::psm::TypeTable::parse(&tt_bytes).unwrap();
        let cluster = crate::psm::Cluster::parse_many(&cluster_bytes, &maps).unwrap();

        let lib_plain =
            library::synthetic_face_style(0x8000_0007, "Steel", [0.5, 0.5, 0.6, 1.0], 0.0);
        let doc = test_support::document(&[
            ("PARASOLID/STREAM0.P_B", test_support::sphere_partition()),
            (
                "Display/Styles/Library0",
                packed::encode_packed_stored(&lib_plain),
            ),
            (
                "Display/Styles/DefaultStyles",
                default_styles_bytes(0x8000_0007, 0x8000_0007),
            ),
        ]);
        let mut ir = test_support::decode(test_support::document(&[(
            "PARASOLID/STREAM0.P_B",
            test_support::sphere_partition(),
        )]))
        .ir()
        .clone();
        let body_id = ir.geometry.bodies[0].id.clone();
        let root_id = ir
            .model
            .product_definitions
            .iter()
            .find(|def| def.is_root())
            .unwrap()
            .id
            .clone();
        let mut body_keys = BTreeMap::new();
        body_keys.insert(7u32, body_id.clone());
        let targets = Targets {
            body_keys: &body_keys,
            face_node_ids: &BTreeMap::new(),
            design_bodies: &[body_id],
            root_definition: &root_id,
        };
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, root) =
            cadmpeg_core::decode::DecodeContext::from_root_bytes(&doc, &arena, &policy).unwrap();
        let snapshot = CompoundSnapshot::new(&ctx, root).unwrap();
        let mut losses = Vec::new();
        let member = DocStreams::select(&ctx, &snapshot, &mut losses).unwrap();
        let summary = attach(
            &ctx,
            &member,
            Some((&cluster, &types)),
            &targets,
            &mut ir,
            &mut losses,
        )
        .unwrap();
        ctx.finish_session().unwrap();
        assert_eq!(summary.bound_bodies, 1);
        let unread_code = SolidEdgeLossCode::DisplayStreamUnread.note("").code;
        let assumed_code = SolidEdgeLossCode::DisplayBodyStyleAssumed.note("").code;
        assert!(losses.iter().any(|l| {
            l.code == unread_code
                && l.message.contains("0x80000066")
                && l.message.contains("owner body 99")
        }));
        let assumed: Vec<_> = losses.iter().filter(|l| l.code == assumed_code).collect();
        assert_eq!(assumed.len(), 1);
        assert!(
            assumed[0].message.contains("0x80000055"),
            "unexpected message: {}",
            assumed[0].message
        );
        assert!(
            !assumed[0]
                .message
                .contains("stores no explicit owner style"),
            "misleading message: {}",
            assumed[0].message
        );
    }

    #[test]
    fn prefers_library_record_for_0x4006_style_without_loss() {
        let level_plain = cache::synthetic_level(&[cache::SyntheticFace {
            face_num: 10,
            owner_id: Some(1),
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
}
