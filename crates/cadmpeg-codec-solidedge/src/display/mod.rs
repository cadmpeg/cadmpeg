// SPDX-License-Identifier: Apache-2.0
//! Transfer of Solid Edge style libraries, body styles, face styles, and
//! stored display meshes (`docs/formats/solidedge.md` §16).

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compound::{CompoundEntry, CompoundSnapshot, CompoundStreamEntry};
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceBinding, AppearanceTarget};
use cadmpeg_ir::ids::{AppearanceBindingId, AppearanceId, BodyId, FaceId, ProductDefinitionId};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::tessellation::{
    Meshed, ShadedVertex, Strip, Strips, Tessellation, TessellationId, TessellationMesh,
    TessellationTriangleGroup, TextureCoordinateAddressing, TextureCoordinates,
};
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::units::FinitePoint2;
use cadmpeg_ir::CadIr;

use crate::body_records;
use crate::container::DocStreams;
use crate::loss::SolidEdgeLossCode;
use crate::packed;
use crate::psm::{Cluster, SpaceMap, TypeTable, SPACE_MAP_STREAM, TYPE_TABLE_STREAM};

pub(crate) mod cache;
pub(crate) mod library;

const LIBRARY_PREFIX: &str = "Display/Styles/Library";
const DEFAULT_STYLES_PATH: &str = "Display/Styles/DefaultStyles";
const CACHE_PREFIX: &str = "Display/Cache";
const MM_PER_METRE: f64 = 1000.0;

/// What the display pass transferred into the IR.
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Summary {
    pub(crate) styles_present: bool,
    pub(crate) body_styles_bound: usize,
    pub(crate) meshes_emitted: usize,
}

/// Transfer `Display/Styles/Library<n>`, `DefaultStyles`, `CLSID_JMPartOwner`
/// body styles, and `Display/Cache<n>` stored display meshes into `ir`.
#[allow(clippy::too_many_arguments)]
pub(crate) fn attach(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    cluster_view: Option<cadmpeg_core::decode::View<'_>>,
    body_keys: &BTreeMap<u32, BodyId>,
    face_node_ids: &BTreeMap<BodyId, BTreeMap<u32, FaceId>>,
    design_bodies: &[BodyId],
    root_definition: &ProductDefinitionId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<Summary, CodecError> {
    let mut summary = Summary::default();
    let mut style_map = read_libraries(ctx, member, ir, losses, &mut summary)?;
    let default_styles = read_default_styles(ctx, member, losses)?;
    let explicit_styles = read_owner_styles(ctx, member, cluster_view)?.unwrap_or_default();
    let design_set: BTreeSet<&BodyId> = design_bodies.iter().collect();
    let mut bound_bodies: BTreeSet<BodyId> = BTreeSet::new();

    for (owner_id, style_key) in explicit_styles {
        let Some(body_id) = body_keys.get(&owner_id) else {
            continue;
        };
        let Some(appearance_id) = style_map.get(&style_key) else {
            continue;
        };
        if bound_bodies.insert(body_id.clone()) {
            push_binding(
                ir,
                body_binding_id(body_id),
                AppearanceTarget::Body(body_id.clone()),
                appearance_id.clone(),
            );
            summary.body_styles_bound += 1;
        }
    }

    if let Some(defaults) = default_styles {
        let pending: Vec<(BodyId, AppearanceId, &str)> = ir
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
                if key == 0 {
                    return None;
                }
                let appearance_id = style_map.get(&key)?.clone();
                Some((body.id.clone(), appearance_id, label))
            })
            .collect();
        for (body_id, appearance_id, label) in pending {
            if bound_bodies.insert(body_id.clone()) {
                push_binding(
                    ir,
                    body_binding_id(&body_id),
                    AppearanceTarget::Body(body_id.clone()),
                    appearance_id,
                );
                summary.body_styles_bound += 1;
                losses.push(SolidEdgeLossCode::DisplayBodyStyleAssumed.note(format!(
                    "body {} carries no explicit owner style; bound the {label} style from \
                     DefaultStyles",
                    body_id.as_str()
                )));
            }
        }
    }

    let mut bound_targets: BTreeSet<AppearanceTarget> = BTreeSet::new();
    let mut inline_styles: BTreeMap<u32, AppearanceId> = BTreeMap::new();
    let mut assumed_inline_count = 0usize;
    let caches = collect_caches(member);
    for (cache_name, source) in caches {
        attach_cache(
            ctx,
            member,
            &cache_name,
            source,
            body_keys,
            face_node_ids,
            root_definition,
            &mut style_map,
            &mut inline_styles,
            &mut bound_targets,
            &mut assumed_inline_count,
            &mut summary,
            ir,
            losses,
        )?;
    }
    if assumed_inline_count > 0 {
        losses.push(SolidEdgeLossCode::DisplayFaceStyleAssumed.note(format!(
            "{assumed_inline_count} face style word(s) with prefix 0x4006 were decoded with \
             assumed 4-bit OBGR channel order and opacity nibble"
        )));
    }

    Ok(summary)
}

fn read_libraries(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
    summary: &mut Summary,
) -> Result<BTreeMap<u32, AppearanceId>, CodecError> {
    let mut library_paths: Vec<_> = member
        .entries()
        .iter()
        .filter_map(|entry| match entry {
            CompoundEntry::Stream(stream) => {
                let rel = member.relative(stream.path())?;
                rel.starts_with(LIBRARY_PREFIX)
                    .then_some((rel.to_owned(), stream))
            }
            CompoundEntry::Storage(_) => None,
        })
        .collect();
    library_paths.sort_by(|a, b| a.0.cmp(&b.0));

    let mut style_map: BTreeMap<u32, AppearanceId> = BTreeMap::new();
    for (rel, entry) in library_paths {
        let Some(packed_stream) = read_packed_stream(ctx, member, entry, &rel, losses)? else {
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
            if style_map.contains_key(&key) {
                continue;
            }
            let appearance_id = library_appearance_id(&rel, key);
            if let Some(appearance) = build_appearance(appearance_id.clone(), &style) {
                ir.model.appearances.push(appearance);
                style_map.insert(key, appearance_id);
                summary.styles_present = true;
            }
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

enum CacheSource<'s> {
    Stream(&'s CompoundStreamEntry),
    Storage(BTreeMap<String, &'s CompoundStreamEntry>),
}

fn collect_caches<'s>(member: &DocStreams<'s, '_>) -> BTreeMap<String, CacheSource<'s>> {
    let mut streams: BTreeMap<String, &'s CompoundStreamEntry> = BTreeMap::new();
    let mut storages: BTreeMap<String, BTreeMap<String, &'s CompoundStreamEntry>> = BTreeMap::new();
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
            if !cache_id.is_empty() && !child.is_empty() {
                storages
                    .entry(format!("{CACHE_PREFIX}{cache_id}"))
                    .or_default()
                    .insert(child.to_owned(), stream);
            }
        } else if !rest.is_empty() {
            streams.insert(rel.to_owned(), stream);
        }
    }
    let mut out = BTreeMap::new();
    for (name, entry) in streams {
        out.insert(name, CacheSource::Stream(entry));
    }
    for (name, children) in storages {
        out.entry(name).or_insert(CacheSource::Storage(children));
    }
    out
}

#[allow(clippy::too_many_arguments)]
fn attach_cache(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    cache_name: &str,
    source: CacheSource<'_>,
    body_keys: &BTreeMap<u32, BodyId>,
    face_node_ids: &BTreeMap<BodyId, BTreeMap<u32, FaceId>>,
    root_definition: &ProductDefinitionId,
    style_map: &mut BTreeMap<u32, AppearanceId>,
    inline_styles: &mut BTreeMap<u32, AppearanceId>,
    bound_targets: &mut BTreeSet<AppearanceTarget>,
    assumed_inline_count: &mut usize,
    summary: &mut Summary,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let level_bytes = match source {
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
            let padded = pad_truncated_cfb(view.window());
            let inner_view = match &padded {
                Some(bytes) => cadmpeg_core::decode::View::over_retained(bytes),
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
            let packed_stream = match packed::decode_packed(ctx, lv_view)? {
                Ok(decoded) => decoded,
                Err(error) => {
                    losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                        "display cache level {label} could not be unpacked: {error}"
                    )));
                    return Ok(());
                }
            };
            if packed_stream.extra_trailer_bytes > 0 {
                losses.push(SolidEdgeLossCode::DisplayPackedTrailerExtra.note(format!(
                    "display cache level {label} ends with {} extra trailer byte(s)",
                    packed_stream.extra_trailer_bytes
                )));
            }
            (label, packed_stream.bytes)
        }
        CacheSource::Storage(children) => {
            if let Some(info_entry) = children.get("Info") {
                if let Some(packed_info) = read_packed_stream(
                    ctx,
                    member,
                    info_entry,
                    &format!("{cache_name}/Info"),
                    losses,
                )? {
                    if let Err(error) = cache::parse_info(&packed_info.bytes) {
                        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                            "display cache {cache_name}/Info did not parse: {error}"
                        )));
                    }
                }
            }
            let Some(level_name) =
                cache::finest_t1_level(children.keys().map(String::as_str)).map(str::to_owned)
            else {
                return Ok(());
            };
            let level_entry = children[&level_name];
            let label = format!("{cache_name}/{level_name}");
            let Some(packed_stream) = read_packed_stream(ctx, member, level_entry, &label, losses)?
            else {
                return Ok(());
            };
            (label, packed_stream.bytes)
        }
    };

    let (label, raw_level) = level_bytes;
    let level = match cache::parse_level(&raw_level) {
        Ok(level) => level,
        Err(error) => {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "display cache level {label} did not parse: {error}"
            )));
            return Ok(());
        }
    };

    let mut overstated_faces = 0usize;
    let mut color_lane_faces = 0usize;
    let mut owner_ids: BTreeSet<u32> = BTreeSet::new();
    let mut strips: Vec<Strip<ShadedVertex<Point3, Vector3>>> = Vec::new();
    let mut uvs: Vec<FinitePoint2> = Vec::new();
    let mut all_have_uv = true;
    let mut next_tri: u32 = 0;
    let mut grouped: BTreeMap<u32, (Vec<u32>, Option<u32>)> = BTreeMap::new();
    let mut skipped_strips = 0usize;

    for face in &level.faces {
        if let Some(owner_id) = face.owner_id {
            owner_ids.insert(owner_id);
        }
        if face.size_overstated {
            overstated_faces += 1;
        }
        if face.has_per_vertex_colors {
            color_lane_faces += 1;
        }
        let mut face_tris = Vec::new();
        for strip in &face.strips {
            let mut vertices = Vec::with_capacity(strip.positions.len());
            let mut valid = true;
            for (pos, norm) in strip.positions.iter().zip(strip.normals.iter()) {
                let p = Point3 {
                    x: pos[0] * MM_PER_METRE,
                    y: pos[1] * MM_PER_METRE,
                    z: pos[2] * MM_PER_METRE,
                };
                let n = Vector3 {
                    x: f64::from(norm[0]),
                    y: f64::from(norm[1]),
                    z: f64::from(norm[2]),
                };
                let norm_sq = n.x * n.x + n.y * n.y + n.z * n.z;
                if !p.x.is_finite()
                    || !p.y.is_finite()
                    || !p.z.is_finite()
                    || !n.x.is_finite()
                    || !n.y.is_finite()
                    || !n.z.is_finite()
                    || norm_sq == 0.0
                {
                    valid = false;
                    break;
                }
                vertices.push(ShadedVertex {
                    position: p,
                    normal: n,
                });
            }
            if !valid {
                skipped_strips += 1;
                continue;
            }
            let Some(built) = Strip::new(vertices) else {
                continue;
            };
            let Ok(tri_count) = u32::try_from(built.triangle_count()) else {
                skipped_strips += 1;
                continue;
            };
            let Some(tri_end) = next_tri.checked_add(tri_count) else {
                skipped_strips += 1;
                continue;
            };
            if all_have_uv {
                if let Some(strip_uvs) = &strip.uvs {
                    let mut converted = Vec::with_capacity(strip_uvs.len());
                    for uv in strip_uvs {
                        if let Some(pt) = FinitePoint2::new(Point2 {
                            u: f64::from(uv[0]),
                            v: f64::from(uv[1]),
                        }) {
                            converted.push(pt);
                        } else {
                            all_have_uv = false;
                            break;
                        }
                    }
                    if all_have_uv {
                        uvs.extend(converted);
                    }
                } else {
                    all_have_uv = false;
                }
            }
            strips.push(built);
            face_tris.extend(next_tri..tri_end);
            next_tri = tri_end;
        }
        if !face_tris.is_empty() {
            let entry = grouped
                .entry(face.face_num)
                .or_insert_with(|| (Vec::new(), None));
            entry.0.extend(face_tris);
            if entry.1.is_none() {
                entry.1 = face.style_word;
            }
        }
    }

    if overstated_faces > 0 {
        losses.push(SolidEdgeLossCode::DisplayMeshSizeOverstated.note(format!(
            "display cache level {label} has {overstated_faces} version-1 face mesh(es) whose \
             declared byte size includes an absent extra u32 lane"
        )));
    }
    if color_lane_faces > 0 {
        losses.push(
            SolidEdgeLossCode::DisplayMeshVertexColorUnread.note(format!(
                "display cache level {label} has {color_lane_faces} face mesh(es) with unread \
             per-vertex u32 colour lanes"
            )),
        );
    }
    if skipped_strips > 0 {
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
            "display cache level {label} skipped {skipped_strips} invalid triangle strip(s)"
        )));
    }

    let Some(strips) = Strips::new(strips) else {
        return Ok(());
    };
    let matched_body = if owner_ids.len() == 1 {
        owner_ids
            .iter()
            .next()
            .and_then(|only| body_keys.get(only).cloned())
    } else {
        None
    };

    let mut triangle_groups = Vec::with_capacity(grouped.len());
    let mut bound_faces = BTreeSet::new();
    let mut unbound_faces = 0usize;
    let mut group_links: Vec<(String, Option<FaceId>, Option<u32>)> = Vec::new();
    for (face_num, (tris, style_word)) in grouped {
        let source_id = format!("se-face-{face_num}");
        let mut group = TessellationTriangleGroup::new(Some(source_id.clone()), tris);
        let bound_face = matched_body
            .as_ref()
            .and_then(|body| face_node_ids.get(body))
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
            definition: root_definition.clone(),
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
    if all_have_uv && !uvs.is_empty() {
        if let Some(uv_name) = NonBlankString::new("uv") {
            let coords = TextureCoordinates {
                name: uv_name,
                addressing: TextureCoordinateAddressing::Vertex,
                values: uvs,
            };
            if let Ok(with_uv) = tess.clone().with_texture_coordinates(vec![coords]) {
                tess = with_uv;
            }
        }
    }
    ir.model.tessellations.push(tess);
    summary.meshes_emitted += 1;

    for (source_id, bound_face, style_word) in group_links {
        let Some(sw) = style_word else {
            continue;
        };
        let appearance_id = if (sw >> 24) == 0x80 {
            style_map.get(&sw).cloned()
        } else if (sw >> 16) == 0x4006 {
            *assumed_inline_count += 1;
            if let Some(existing) = inline_styles.get(&sw) {
                Some(existing.clone())
            } else if let Some(app_id) = build_inline_appearance(sw, ir) {
                inline_styles.insert(sw, app_id.clone());
                style_map.entry(sw).or_insert_with(|| app_id.clone());
                summary.styles_present = true;
                Some(app_id)
            } else {
                None
            }
        } else {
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
        if bound_targets.insert(target.clone()) {
            push_binding(
                ir,
                face_binding_id(cache_name, &source_id),
                target,
                appearance_id,
            );
            summary.styles_present = true;
        }
    }

    Ok(())
}

fn pad_truncated_cfb(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 32 {
        return None;
    }
    let shift = u16::from_le_bytes([bytes[30], bytes[31]]);
    let sector_size = match shift {
        9 => 512usize,
        12 => 4096usize,
        _ => return None,
    };
    let rem = bytes.len() % sector_size;
    if rem == 0 {
        return None;
    }
    let mut padded = Vec::with_capacity(bytes.len() + (sector_size - rem));
    padded.extend_from_slice(bytes);
    padded.resize(bytes.len() + (sector_size - rem), 0);
    Some(padded)
}

fn check_inner_info(
    ctx: &DecodeContext<'_>,
    inner: &CompoundSnapshot<'_>,
    entry: &CompoundStreamEntry,
    cache_name: &str,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let view = match inner.open(ctx, entry) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(error) => {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "display cache {cache_name}/Info did not open: {error}"
            )));
            return Ok(());
        }
    };
    let packed_stream = match packed::decode_packed(ctx, view)? {
        Ok(decoded) => decoded,
        Err(error) => {
            losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
                "display cache {cache_name}/Info could not be unpacked: {error}"
            )));
            return Ok(());
        }
    };
    if let Err(error) = cache::parse_info(&packed_stream.bytes) {
        losses.push(SolidEdgeLossCode::DisplayStreamUnread.note(format!(
            "display cache {cache_name}/Info did not parse: {error}"
        )));
    }
    Ok(())
}

fn read_packed_stream(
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

fn build_inline_appearance(style_word: u32, ir: &mut CadIr) -> Option<AppearanceId> {
    let a = f64::from((style_word >> 12) & 0x0f) / 15.0;
    let b = f64::from((style_word >> 8) & 0x0f) / 15.0;
    let g = f64::from((style_word >> 4) & 0x0f) / 15.0;
    let r = f64::from(style_word & 0x0f) / 15.0;
    let base_color = Color::new(r, g, b, a)?;
    let id = inline_appearance_id(style_word);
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
    Some(id)
}

fn push_binding(
    ir: &mut CadIr,
    id: AppearanceBindingId,
    target: AppearanceTarget,
    appearance: AppearanceId,
) {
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

fn read_owner_styles(
    ctx: &DecodeContext<'_>,
    member: &DocStreams<'_, '_>,
    cluster_view: Option<cadmpeg_core::decode::View<'_>>,
) -> Result<Option<BTreeMap<u32, u32>>, CodecError> {
    let (Some(cluster_view), Some(map_entry), Some(types_entry)) = (
        cluster_view,
        member.stream(SPACE_MAP_STREAM),
        member.stream(TYPE_TABLE_STREAM),
    ) else {
        return Ok(None);
    };
    let map_view = match member.open(ctx, map_entry) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    let types_view = match member.open(ctx, types_entry) {
        Ok(view) => view,
        Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
        Err(_) => return Ok(None),
    };
    let (Some(map), Some(types)) = (
        SpaceMap::parse(map_view.window()),
        TypeTable::parse(types_view.window()),
    ) else {
        return Ok(None);
    };
    let Some(cluster) = Cluster::parse(cluster_view.window(), &map) else {
        return Ok(None);
    };
    Ok(Some(body_records::body_styles(&cluster, &types)))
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
    fn emits_library_appearances_and_charges_default_body_style() {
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
        assert_eq!(ir.model.appearances.len(), 2);
        let steel = ir
            .model
            .appearances
            .iter()
            .find(|a| a.name.as_deref() == Some("Steel"))
            .unwrap();
        let color = steel.base_color.unwrap();
        assert!((color.a.get() - 0.8).abs() < 1e-6);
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
        ]);
        let lib_plain =
            library::synthetic_face_style(0x8000_0007, "Paint", [0.8, 0.2, 0.1, 1.0], 0.0);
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
        assert_eq!(ir.model.tessellations[0].triangle_groups().len(), 2);
        assert_eq!(ir.model.appearance_bindings.len(), 2);
        let losses = &decoded.report().losses;
        for code in [
            SolidEdgeLossCode::DisplayFaceStyleAssumed,
            SolidEdgeLossCode::DisplayMeshVertexColorUnread,
            SolidEdgeLossCode::DisplayMeshFaceUnbound,
            SolidEdgeLossCode::DisplayMeshSizeOverstated,
        ] {
            assert!(
                losses.iter().any(|l| l.code == code.note("").code),
                "missing loss {code:?}"
            );
        }
        let report = cadmpeg_ir::validate::validate_neutral(ir).unwrap();
        assert!(report.is_ok(), "{:?}", report.findings);
    }
}
