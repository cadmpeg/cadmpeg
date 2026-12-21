// SPDX-License-Identifier: Apache-2.0
//! Body-level visibility (`NoShow`), display naming, and container ownership
//! decoded from `CATPrtCont`, `MainDataStream`, and `CATSeeBodyCont`.
//!
//! In a nested `V5_CFV2` `.CATPart` container:
//! - The outer `CATPrtCont` stream stores a `7C05` entity table, a `7C08` object
//!   graph, a `7C0B` per-entity visualization property block, and a `7C02` UTF-8
//!   schema string catalog.
//! - Each `7C0B` entry corresponds positionally to one `7C05` entity record and
//!   encodes self-describing visualization properties keyed by catalog selectors.
//!   The `VPGlobal` inline property carries explicit `Show`/`NoShow` flags in
//!   byte 0: bit 0 (`0x01`) indicates an explicit show-attribute override, and
//!   bit 3 (`0x08`) marks `NoShow` (hidden) when set.
//! - The inner `MainDataStream` begins with a recursive `BagRep` (`0x62`) /
//!   `3DRep` (`0x95`) scene tree whose `BagRep` identifiers match `CATPrtCont`
//!   entity identities and whose `3DRep` identifiers match `CATSeeBodyCont`
//!   allocation ends in `CGMGeom`.

use std::borrow::Cow;
use std::collections::{HashMap, HashSet};
use std::ops::Range;

use cadmpeg_core::bytes::find_from;
use cadmpeg_core::decode::{
    index_from_u32, u64_from_index, DecodeArena, DecodeContext, DecodePolicy, View,
};
use cadmpeg_core::CodecError;

use super::body_selection;
use super::{
    contiguous_descriptor_range, outer_container_declarations, parse_outer_stream_directory,
    reconstruct_logical_stream, select_stream_directory, unique_largest_descriptor, ContainerScan,
    Descriptor, InnerDir, OuterContainerDeclaration, OUTER_MAGIC,
};
use crate::catalog;
use crate::entity_table::{self, EntityBody};
use crate::layout::{mds_bagrep_header as bagrep_hdr, mds_rep_allocation_header as rep_alloc_hdr};

/// Maximum recursive `BagRep` nesting depth admitted while parsing `MainDataStream`.
// resource-cap: MAX_BAGREP_DEPTH = 2
const MAX_BAGREP_DEPTH: usize = 64;

/// Maximum number of child entries processed in a single `BagRep` node.
// resource-cap: MAX_BAGREP_CHILDREN = 2
const MAX_BAGREP_CHILDREN: usize = 65_536;

/// Maximum number of `7C05` entity records parsed in a `CATPrtCont` stream.
// resource-cap: MAX_PRTCONT_ENTITIES = 2
const MAX_PRTCONT_ENTITIES: usize = 262_144;

/// `VPGlobal` byte-0 bit indicating an explicit `Show`/`NoShow` attribute override.
const VPGLOBAL_SHOW_PRESENT_BIT: u8 = 0x01;

/// `VPGlobal` byte-0 bit indicating `NoShow` (hidden) when [`VPGLOBAL_SHOW_PRESENT_BIT`] is set.
const VPGLOBAL_NOSHOW_BIT: u8 = 0x08;

/// Structural container kind owning a CATIA V5 body in `CATPrtCont`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CatiaBodyContainerKind {
    /// Part Design solid body container (`MechanicalTool`, e.g. `PartBody`, `Body.N`).
    PartBody,
    /// Hybrid body container (`HybridBody`).
    HybridBody,
    /// Wireframe/surface construction set (`GSMTool` / `Open_body`, e.g. `Geometrical Set.N`).
    GeometricalSet,
    /// Standalone or other feature container.
    Other,
}

/// Decoded container ownership, display name, and visibility metadata for one
/// body representation in a `V5_CFV2` `.CATPart`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatiaBodyMetadata {
    /// Decoded display name from `CATPrtCont` (`MMAlias` or feature definition name).
    pub name: Option<String>,
    /// Decoded body-level visibility (`Some(true)` = shown, `Some(false)` = `NoShow`/hidden,
    /// `None` = absent/unresolved).
    pub visible: Option<bool>,
    /// Structural container kind (`PartBody`, `HybridBody`, `GeometricalSet`, `Other`).
    pub container_kind: CatiaBodyContainerKind,
    /// Raw `CATPrtCont` container class name (e.g. `"MechanicalTool"`, `"HybridBody"`, `"GSMTool"`).
    pub container_class: Option<String>,
    /// Owning `CATPrtCont` container entity identity, when resolved.
    pub container_entity_id: Option<u32>,
    /// Owning result feature `CATPrtCont` entity identity, when resolved.
    pub feature_entity_id: Option<u32>,
    /// `CGMGeom` / `CATSeeBodyCont` allocation end referenced by the `3DRep` node.
    pub cgm_allocation_end: Option<u32>,
    /// Logical byte range of the enclosing representation inside `MainDataStream`.
    pub rep_range: Range<usize>,
}

/// Decoded declaration of a body container directly from `CATPrtCont`,
/// including `NoShow` containers whose visual representation may be omitted
/// from `MainDataStream`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CatiaPrtContBody {
    /// `CATPrtCont` entity identity.
    pub entity_id: u32,
    /// Structural container kind (`PartBody`, `HybridBody`, `GeometricalSet`).
    pub container_kind: CatiaBodyContainerKind,
    /// Raw `CATPrtCont` class name (`MechanicalTool`, `HybridBody`, `GSMTool`, `Open_body`).
    pub container_class: String,
    /// Decoded display name (`MMAlias` or non-generic subtype name), when present.
    pub name: Option<String>,
    /// Explicit `VPGlobal` visibility (`Some(true)` = `Show`, `Some(false)` = `NoShow`,
    /// `None` = no explicit `Show`/`NoShow` override in `VPGlobal`).
    pub explicit_visible: Option<bool>,
}

#[derive(Debug, Clone, Copy)]
struct PrtContEntity {
    entity_id: u32,
    class_idx: Option<usize>,
    subtype_idx: Option<usize>,
    alias_idx: Option<usize>,
    vp_global_visible: Option<bool>,
}

#[derive(Debug, Default)]
struct PrtContIndex {
    catalog_strings: Vec<String>,
    entities_by_id: HashMap<u32, usize>,
    entities_ordered: Vec<PrtContEntity>,
    value_block_complete: bool,
}

impl PrtContIndex {
    fn catalog_str(&self, idx: Option<usize>) -> Option<&str> {
        idx.and_then(|i| self.catalog_strings.get(i).map(String::as_str))
    }

    fn entity_by_id(&self, entity_id: u32) -> Option<&PrtContEntity> {
        self.entities_by_id
            .get(&entity_id)
            .and_then(|&idx| self.entities_ordered.get(idx))
    }
}

#[derive(Debug, Clone, Copy)]
struct BagRepAncestorNode {
    parent: Option<usize>,
    entity_id: u32,
    vis_byte: u8,
}

#[derive(Debug, Clone)]
struct MdsRepNode {
    rep_range: Range<usize>,
    cgm_allocation_end: Option<u32>,
    leaf_ancestor: Option<usize>,
}

/// Decode `VPGlobal` byte-0 visibility bits.
///
/// Returns `Some(false)` for `NoShow`, `Some(true)` for explicit `Show`, and
/// `None` when byte 0 does not carry an explicit show-attribute override.
#[must_use]
pub(crate) fn decode_vp_global_visibility(inline_bytes: &[u8]) -> Option<bool> {
    let flags = *inline_bytes.first()?;
    if flags & VPGLOBAL_SHOW_PRESENT_BIT == 0 {
        return None;
    }
    Some(flags & VPGLOBAL_NOSHOW_BIT == 0)
}

fn retain_owned_text(ctx: &DecodeContext<'_>, text: &str) -> Result<String, CodecError> {
    ctx.retain_bytes(u64_from_index(text.len()), "catia_body_metadata_text")?;
    Ok(text.to_owned())
}

/// Resolve per-population body metadata for standard FBB populations whose face
/// runs start at `fbb_starts` within `scan.main_data_stream()`.
pub(crate) fn resolve_standard_populations(
    ctx: &DecodeContext<'_>,
    scan: &ContainerScan<'_>,
    fbb_starts: &[usize],
) -> Result<Vec<Option<CatiaBodyMetadata>>, CodecError> {
    if fbb_starts.is_empty() {
        return Ok(Vec::new());
    }
    let Some(mds) = scan.main_data_stream() else {
        return Ok(vec![None; fbb_starts.len()]);
    };
    let (reps, ancestor_arena) = parse_mds_rep_tree(mds);
    if reps.is_empty() {
        return Ok(vec![None; fbb_starts.len()]);
    }
    let prt_bytes = declared_outer_stream_bytes(
        ctx,
        &scan.data,
        scan.outer.as_ref(),
        &scan.outer_container_declarations,
        "CATPrtCont",
    )?;
    let prt_index = match prt_bytes.as_deref() {
        Some(bytes) => parse_prtcont_index(ctx, bytes)?.unwrap_or_default(),
        None => PrtContIndex::default(),
    };
    let see_body_bytes = declared_outer_stream_bytes(
        ctx,
        &scan.data,
        scan.outer.as_ref(),
        &scan.outer_container_declarations,
        "CATSeeBodyCont",
    )?;
    let see_body_slots = see_body_bytes
        .as_deref()
        .and_then(body_selection::slots_from_bytes)
        .map(|slots| slots.into_iter().collect::<HashSet<usize>>());

    let mut out = Vec::with_capacity(fbb_starts.len());
    for &fbb_start in fbb_starts {
        let mut matching = reps
            .iter()
            .filter(|rep| rep.rep_range.start <= fbb_start && fbb_start < rep.rep_range.end);
        let Some(rep) = matching.next() else {
            out.push(None);
            continue;
        };
        if matching.next().is_some() {
            out.push(None);
            continue;
        }
        out.push(Some(build_body_metadata(
            ctx,
            rep,
            &ancestor_arena,
            &prt_index,
            see_body_slots.as_ref(),
        )?));
    }
    Ok(out)
}

/// `BagRep` ancestor entity ids of each FBB population, root first.
pub(crate) fn population_ancestor_chains(
    scan: &ContainerScan<'_>,
    fbb_starts: &[usize],
) -> Vec<Option<Vec<u32>>> {
    if fbb_starts.is_empty() {
        return Vec::new();
    }
    let Some(mds) = scan.main_data_stream() else {
        return vec![None; fbb_starts.len()];
    };
    let (reps, ancestor_arena) = parse_mds_rep_tree(mds);
    if reps.is_empty() {
        return vec![None; fbb_starts.len()];
    }
    let mut out = Vec::with_capacity(fbb_starts.len());
    for &fbb_start in fbb_starts {
        let mut matching = reps
            .iter()
            .filter(|rep| rep.rep_range.start <= fbb_start && fbb_start < rep.rep_range.end);
        let Some(rep) = matching.next() else {
            out.push(None);
            continue;
        };
        if matching.next().is_some() {
            out.push(None);
            continue;
        }
        out.push(Some(
            collect_ancestors(&ancestor_arena, rep.leaf_ancestor)
                .into_iter()
                .map(|ancestor| ancestor.entity_id)
                .collect(),
        ));
    }
    out
}

/// Decode body metadata (`name`, `visible`, and `PartBody`/`Geometrical Set`
/// container ownership) for every FBB face population in a complete `V5_CFV2`
/// `.CATPart` image.
#[must_use]
pub fn decode_v5_body_metadata(data: &[u8]) -> Vec<CatiaBodyMetadata> {
    if !data.starts_with(OUTER_MAGIC) {
        return Vec::new();
    }
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let Ok(ctx) = DecodeContext::for_loaded_input(&arena, &policy, u64_from_index(data.len()))
    else {
        return Vec::new();
    };
    let outer = parse_outer_stream_directory(data);
    let declarations = outer
        .as_ref()
        .map(|dir| outer_container_declarations(data, dir))
        .unwrap_or_default();
    let Ok(Some(mds)) = extract_main_data_stream(&ctx, data) else {
        return Vec::new();
    };
    let (reps, ancestor_arena) = parse_mds_rep_tree(&mds);
    if reps.is_empty() {
        return Vec::new();
    }
    let Ok(prt_bytes) =
        declared_outer_stream_bytes(&ctx, data, outer.as_ref(), &declarations, "CATPrtCont")
    else {
        return Vec::new();
    };
    let prt_index = match prt_bytes.as_deref() {
        Some(bytes) => match parse_prtcont_index(&ctx, bytes) {
            Ok(index) => index.unwrap_or_default(),
            Err(_) => return Vec::new(),
        },
        None => PrtContIndex::default(),
    };
    let Ok(see_body_bytes) =
        declared_outer_stream_bytes(&ctx, data, outer.as_ref(), &declarations, "CATSeeBodyCont")
    else {
        return Vec::new();
    };
    let see_body_slots = see_body_bytes
        .as_deref()
        .and_then(body_selection::slots_from_bytes)
        .map(|slots| slots.into_iter().collect::<HashSet<usize>>());

    let mut out = Vec::new();
    for rep in &reps {
        if !rep_contains_fbb_run(&mds, &rep.rep_range) {
            continue;
        }
        let Ok(meta) = build_body_metadata(
            &ctx,
            rep,
            &ancestor_arena,
            &prt_index,
            see_body_slots.as_ref(),
        ) else {
            return Vec::new();
        };
        out.push(meta);
    }
    out
}

/// Decode all `PartBody` (`MechanicalTool`), `HybridBody`, and `Geometrical Set`
/// (`GSMTool`/`Open_body`) container declarations from `CATPrtCont`, including
/// hidden `NoShow` containers whose representations are absent from
/// `MainDataStream`.
#[must_use]
pub fn decode_v5_prtcont_bodies(data: &[u8]) -> Vec<CatiaPrtContBody> {
    if !data.starts_with(OUTER_MAGIC) {
        return Vec::new();
    }
    let arena = DecodeArena::new();
    let policy = DecodePolicy::desktop();
    let Ok(ctx) = DecodeContext::for_loaded_input(&arena, &policy, u64_from_index(data.len()))
    else {
        return Vec::new();
    };
    let outer = parse_outer_stream_directory(data);
    let declarations = outer
        .as_ref()
        .map(|dir| outer_container_declarations(data, dir))
        .unwrap_or_default();
    let Ok(Some(prt_bytes)) =
        declared_outer_stream_bytes(&ctx, data, outer.as_ref(), &declarations, "CATPrtCont")
    else {
        return Vec::new();
    };
    let Ok(Some(prt_index)) = parse_prtcont_index(&ctx, &prt_bytes) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for entity in &prt_index.entities_ordered {
        let Some(class_name) = prt_index.catalog_str(entity.class_idx) else {
            continue;
        };
        let container_kind = classify_container_class(class_name);
        if container_kind == CatiaBodyContainerKind::Other {
            continue;
        }
        let raw_name = prt_index
            .catalog_str(entity.alias_idx)
            .filter(|s| !s.is_empty())
            .or_else(|| {
                prt_index
                    .catalog_str(entity.subtype_idx)
                    .filter(|subtype| is_distinct_container_subtype(class_name, subtype))
            });
        let Ok(container_class) = retain_owned_text(&ctx, class_name) else {
            return Vec::new();
        };
        let name = match raw_name {
            Some(text) => match retain_owned_text(&ctx, text) {
                Ok(owned) => Some(owned),
                Err(_) => return Vec::new(),
            },
            None => None,
        };
        out.push(CatiaPrtContBody {
            entity_id: entity.entity_id,
            container_kind,
            container_class,
            name,
            explicit_visible: entity.vp_global_visible,
        });
    }
    out
}

fn classify_container_class(class_name: &str) -> CatiaBodyContainerKind {
    match class_name {
        "MechanicalTool" => CatiaBodyContainerKind::PartBody,
        "HybridBody" => CatiaBodyContainerKind::HybridBody,
        "GSMTool" | "Open_body" => CatiaBodyContainerKind::GeometricalSet,
        _ => CatiaBodyContainerKind::Other,
    }
}

fn is_distinct_container_subtype(class_name: &str, subtype_name: &str) -> bool {
    !subtype_name.is_empty()
        && subtype_name != class_name
        && !(class_name == "GSMTool" && subtype_name == "Open_body")
}

fn collect_ancestors(
    ancestor_arena: &[BagRepAncestorNode],
    leaf: Option<usize>,
) -> Vec<BagRepAncestorNode> {
    let mut chain = Vec::new();
    let mut cursor = leaf;
    while let Some(idx) = cursor {
        let Some(&node) = ancestor_arena.get(idx) else {
            break;
        };
        chain.push(node);
        cursor = node.parent;
    }
    chain.reverse();
    chain
}

fn build_body_metadata(
    ctx: &DecodeContext<'_>,
    rep: &MdsRepNode,
    ancestor_arena: &[BagRepAncestorNode],
    prt_index: &PrtContIndex,
    see_body_slots: Option<&HashSet<usize>>,
) -> Result<CatiaBodyMetadata, CodecError> {
    let ancestors = collect_ancestors(ancestor_arena, rep.leaf_ancestor);
    let mut container_kind = CatiaBodyContainerKind::Other;
    let mut container_class: Option<&str> = None;
    let mut container_entity_id: Option<u32> = None;
    let mut feature_entity_id: Option<u32> = None;
    let mut body_name: Option<&str> = None;
    let mut explicit_vp_visible: Option<bool> = None;
    let mut any_mds_hidden = false;
    let mut all_mds_shown = !ancestors.is_empty();

    for ancestor in &ancestors {
        if ancestor.vis_byte == 0 {
            any_mds_hidden = true;
            all_mds_shown = false;
        } else if ancestor.vis_byte != 1 {
            all_mds_shown = false;
        }
        let Some(entity) = prt_index.entity_by_id(ancestor.entity_id) else {
            continue;
        };
        if let Some(vis) = entity.vp_global_visible {
            if !vis {
                explicit_vp_visible = Some(false);
            } else if explicit_vp_visible.is_none() {
                explicit_vp_visible = Some(true);
            }
        }
        let Some(class_name) = prt_index.catalog_str(entity.class_idx) else {
            continue;
        };
        let kind = classify_container_class(class_name);
        if kind != CatiaBodyContainerKind::Other {
            container_kind = kind;
            container_class = Some(class_name);
            container_entity_id = Some(entity.entity_id);
            body_name = prt_index
                .catalog_str(entity.alias_idx)
                .filter(|s| !s.is_empty())
                .or_else(|| {
                    prt_index
                        .catalog_str(entity.subtype_idx)
                        .filter(|s| is_distinct_container_subtype(class_name, s))
                });
        } else if class_name != "MechanicalPart" {
            feature_entity_id = Some(entity.entity_id);
            if class_name == "Solid" {
                if let Some(solid_name) = prt_index
                    .catalog_str(entity.subtype_idx)
                    .filter(|s| !s.is_empty() && *s != "Solid")
                {
                    let prefer_clean_solid = match body_name {
                        None => true,
                        Some(existing) => existing
                            .strip_prefix(solid_name)
                            .is_some_and(|suffix| suffix.starts_with("__CADM")),
                    };
                    if prefer_clean_solid {
                        body_name = Some(solid_name);
                    }
                }
            } else if body_name.is_none() {
                if let Some(alias) = prt_index
                    .catalog_str(entity.alias_idx)
                    .filter(|s| !s.is_empty())
                {
                    body_name = Some(alias);
                }
            }
        }
    }

    let excluded_by_see_body = match (see_body_slots, rep.cgm_allocation_end) {
        (Some(slots), Some(slot)) => usize::try_from(slot)
            .ok()
            .is_some_and(|slot_usize| !slots.contains(&slot_usize)),
        _ => false,
    };

    let visible = if any_mds_hidden || explicit_vp_visible == Some(false) || excluded_by_see_body {
        Some(false)
    } else if explicit_vp_visible == Some(true)
        || (container_kind != CatiaBodyContainerKind::Other
            && prt_index.value_block_complete
            && all_mds_shown)
    {
        Some(true)
    } else {
        None
    };

    let name = match body_name {
        Some(text) => Some(retain_owned_text(ctx, text)?),
        None => None,
    };
    let container_class = match container_class {
        Some(text) => Some(retain_owned_text(ctx, text)?),
        None => None,
    };

    Ok(CatiaBodyMetadata {
        name,
        visible,
        container_kind,
        container_class,
        container_entity_id,
        feature_entity_id,
        cgm_allocation_end: rep.cgm_allocation_end,
        rep_range: rep.rep_range.clone(),
    })
}

fn declared_outer_stream_bytes<'a>(
    ctx: &DecodeContext<'_>,
    data: &'a [u8],
    outer: Option<&InnerDir>,
    declarations: &[OuterContainerDeclaration],
    class_name: &str,
) -> Result<Option<Cow<'a, [u8]>>, CodecError> {
    let Some(directory) = outer else {
        return Ok(None);
    };
    let mut matching = declarations
        .iter()
        .filter(|declaration| declaration.class_name == class_name);
    let Some(declaration) = matching.next() else {
        return Ok(None);
    };
    if matching.next().is_some() {
        return Ok(None);
    }
    let Some(descriptor) = unique_descriptor_by_name(directory, &declaration.stream_name) else {
        return Ok(None);
    };
    if let Some(range) = contiguous_descriptor_range(descriptor, directory.inner, data.len()) {
        return Ok(Some(Cow::Borrowed(&data[range])));
    }
    let bytes = reconstruct_logical_stream(data, descriptor, directory.inner);
    if bytes.is_empty() {
        return Ok(None);
    }
    ctx.retain_bytes(u64_from_index(bytes.len()), "catia_outer_stream_bytes")?;
    Ok(Some(Cow::Owned(bytes)))
}

fn unique_descriptor_by_name<'a>(directory: &'a InnerDir, name: &str) -> Option<&'a Descriptor> {
    let mut descriptors = directory
        .descriptors
        .iter()
        .filter(|descriptor| descriptor.name == name);
    let descriptor = descriptors.next()?;
    descriptors.next().is_none().then_some(descriptor)
}

fn extract_main_data_stream(
    ctx: &DecodeContext<'_>,
    data: &[u8],
) -> Result<Option<Vec<u8>>, CodecError> {
    let Some(inner_dir) = select_stream_directory(ctx, data)? else {
        return Ok(None);
    };
    let Some(descriptor) = unique_largest_descriptor(
        inner_dir
            .descriptors
            .iter()
            .filter(|descriptor| descriptor.name == "MainDataStream"),
    ) else {
        return Ok(None);
    };
    let bytes = reconstruct_logical_stream(data, descriptor, inner_dir.inner);
    if bytes.is_empty() {
        return Ok(None);
    }
    ctx.retain_bytes(u64_from_index(bytes.len()), "catia_mds_stream_bytes")?;
    Ok(Some(bytes))
}

fn rep_contains_fbb_run(mds: &[u8], range: &Range<usize>) -> bool {
    let Some(segment) = mds.get(range.clone()) else {
        return false;
    };
    segment
        .windows(4)
        .any(|slice| matches!(slice[0], 0x30 | 0xb0) && slice[1..4] == [0x04, 0x04, 0xff])
}

/// Read a compact `7C05`/`7C06` class or subtype selector:
/// `0x32 <one_based:u32le>` (per spec §7.3) or compact `tag >= 0x34` (zero-based `tag - 0x34`).
fn read_compact_class_selector(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    let lead = *bytes.get(pos)?;
    if lead == 0x32 {
        let one_based = View::u32_le_at(bytes, pos.checked_add(1)?)?;
        let zero_based = one_based.checked_sub(1)?;
        let next = pos.checked_add(5)?;
        return (next <= bytes.len()).then_some((index_from_u32(zero_based), next));
    }
    if lead >= 0x34 && lead != 0xfe {
        return Some((usize::from(lead - 0x34), pos.checked_add(1)?));
    }
    None
}

/// Read a `7C07`/`7C0B` value-block catalog selector:
/// `0x32 <zero_based:u32le>` (per spec §7.4) or compact `0x34..=0x7F` (`byte - 0x34`).
fn read_value_selector(bytes: &[u8], pos: usize) -> Option<(usize, usize)> {
    let lead = *bytes.get(pos)?;
    if lead == 0x32 {
        let zero_based = View::u32_le_at(bytes, pos.checked_add(1)?)?;
        let next = pos.checked_add(5)?;
        return (next <= bytes.len()).then_some((index_from_u32(zero_based), next));
    }
    if (0x34..=0x7f).contains(&lead) {
        return Some((usize::from(lead - 0x34), pos.checked_add(1)?));
    }
    None
}

/// Read an unsigned integer atom used inside `7C0B` value blocks
/// (`0x80 <u32le>`, `0x81..=0xD0`, or `0xD1..=0xE4 <lo>`).
fn read_vb_int(bytes: &[u8], pos: usize) -> Option<(u32, usize)> {
    let lead = *bytes.get(pos)?;
    if lead == 0x80 {
        let value = View::u32_le_at(bytes, pos.checked_add(1)?)?;
        let next = pos.checked_add(5)?;
        return (next <= bytes.len()).then_some((value, next));
    }
    if (0x81..=0xd0).contains(&lead) {
        return Some((u32::from(lead - 0x80), pos.checked_add(1)?));
    }
    if (0xd1..=0xe4).contains(&lead) {
        let low = *bytes.get(pos.checked_add(1)?)?;
        let high = u32::from(lead - 0xd1);
        let value = high
            .checked_mul(256)?
            .checked_add(u32::from(low))?
            .checked_add(1)?;
        return Some((value, pos.checked_add(2)?));
    }
    None
}

struct PrtContGraphCandidate<'a> {
    entities: Vec<entity_table::EntityRecord>,
    vb_payload: Option<&'a [u8]>,
    cat_pos: usize,
}

fn find_unique_prtcont_graph<'a>(
    ctx: &DecodeContext<'_>,
    prt: &'a [u8],
) -> Result<Option<PrtContGraphCandidate<'a>>, CodecError> {
    let runs = entity_table::parse_runs(ctx, prt)?;
    let mut matched: Option<PrtContGraphCandidate<'a>> = None;
    for entities in runs {
        if entities.is_empty() || entities.len() > MAX_PRTCONT_ENTITIES {
            continue;
        }
        let Some(last) = entities.last() else {
            continue;
        };
        let Some(end_7c05) = last.pos.checked_add(last.total_len()) else {
            continue;
        };
        if prt.get(end_7c05) != Some(&0xde) {
            continue;
        }
        let Some(pos_7c08) = end_7c05.checked_add(1) else {
            continue;
        };
        let Some(pos_7c08_tag_end) = pos_7c08.checked_add(2) else {
            continue;
        };
        if prt.get(pos_7c08..pos_7c08_tag_end) != Some(&[0x7c, 0x08]) {
            continue;
        }
        let Some(len_7c08) = View::u32_le_at(prt, pos_7c08_tag_end).map(index_from_u32) else {
            continue;
        };
        if len_7c08 < 6 {
            continue;
        }
        let Some(pos_after_7c08) = pos_7c08.checked_add(len_7c08) else {
            continue;
        };
        if pos_after_7c08 > prt.len() {
            continue;
        }
        let (vb_payload, cat_pos) = if pos_after_7c08
            .checked_add(2)
            .is_some_and(|tag_end| prt.get(pos_after_7c08..tag_end) == Some(&[0x7c, 0x0b]))
        {
            let Some(declared_len) = View::u32_le_at(prt, pos_after_7c08 + 2).map(index_from_u32)
            else {
                continue;
            };
            if declared_len < 6 {
                continue;
            }
            let Some(term_pos) = pos_after_7c08.checked_add(declared_len) else {
                continue;
            };
            if prt.get(term_pos) != Some(&0xfe) {
                continue;
            }
            let Some(payload) = prt.get(pos_after_7c08 + 6..term_pos) else {
                continue;
            };
            let Some(cat_pos) = term_pos.checked_add(1) else {
                continue;
            };
            (Some(payload), cat_pos)
        } else {
            (None, pos_after_7c08)
        };

        if matched.is_some() {
            return Ok(None);
        }
        matched = Some(PrtContGraphCandidate {
            entities,
            vb_payload,
            cat_pos,
        });
    }
    Ok(matched)
}

fn parse_prtcont_index(
    ctx: &DecodeContext<'_>,
    prt: &[u8],
) -> Result<Option<PrtContIndex>, CodecError> {
    let Some(candidate) = find_unique_prtcont_graph(ctx, prt)? else {
        return Ok(None);
    };
    let Some(catalog_slice) = prt.get(candidate.cat_pos..) else {
        return Ok(None);
    };
    let Some(parsed_catalog) = catalog::parse(catalog_slice)
        .catalogs
        .into_iter()
        .find(|cat| cat.pos == 0)
    else {
        return Ok(None);
    };
    let mut catalog_strings = Vec::with_capacity(parsed_catalog.entries.len());
    for entry in parsed_catalog.entries {
        ctx.retain_bytes(
            u64_from_index(entry.value.len()),
            "catia_prtcont_catalog_bytes",
        )?;
        catalog_strings.push(entry.value);
    }

    let vp_global_index = catalog_strings.iter().position(|value| value == "VPGlobal");
    let mm_alias_index = catalog_strings.iter().position(|value| value == "MMAlias");

    let parsed_vis = candidate.vb_payload.and_then(|payload| {
        let entries = parse_7c0b_visibility(payload, vp_global_index)?;
        (entries.len() == candidate.entities.len()).then_some(entries)
    });
    let value_block_complete = parsed_vis.is_some();

    let mut index = PrtContIndex {
        catalog_strings,
        entities_by_id: HashMap::with_capacity(candidate.entities.len()),
        entities_ordered: Vec::with_capacity(candidate.entities.len()),
        value_block_complete,
    };
    let catalog_len = index.catalog_strings.len();

    for (ordinal, raw) in candidate.entities.iter().enumerate() {
        let (class_idx, subtype_idx, alias_idx) = match &raw.body {
            EntityBody::Nested {
                prefix,
                value_payload,
                ..
            } => {
                let (class_idx, subtype_idx) = decode_entity_class_pair(prefix, catalog_len);
                let alias_idx = mm_alias_index
                    .and_then(|mm_idx| extract_mm_alias(value_payload, mm_idx, catalog_len));
                (class_idx, subtype_idx, alias_idx)
            }
            EntityBody::Inline(_) => (None, None, None),
        };
        let vp_global_visible = parsed_vis
            .as_ref()
            .and_then(|entries| entries.get(ordinal).copied().flatten());
        let entity = PrtContEntity {
            entity_id: raw.entity_id,
            class_idx,
            subtype_idx,
            alias_idx,
            vp_global_visible,
        };
        index
            .entities_by_id
            .entry(entity.entity_id)
            .or_insert(ordinal);
        index.entities_ordered.push(entity);
    }

    Ok(Some(index))
}

fn decode_entity_class_pair(prefix: &[u8], catalog_len: usize) -> (Option<usize>, Option<usize>) {
    let Some(&lead) = prefix.first() else {
        return (None, None);
    };
    let Some(&flags) = prefix.get(1) else {
        return (None, None);
    };
    if !matches!(lead, 0x00 | 0x01 | 0x08 | 0x10) || flags & !0x0c != 0 {
        return (None, None);
    }
    let Some((sel0, next)) = read_compact_class_selector(prefix, 2) else {
        return (None, None);
    };
    let class_idx = (sel0 < catalog_len).then_some(sel0);
    let subtype_idx = read_compact_class_selector(prefix, next)
        .and_then(|(sel1, _)| (sel1 < catalog_len).then_some(sel1));
    (class_idx, subtype_idx)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum ValueToken {
    Selector(usize),
    Separator,
    Terminator,
    Other,
}

fn next_7c07_token(bytes: &[u8], at: usize) -> Option<(ValueToken, usize)> {
    let lead = *bytes.get(at)?;
    if lead == 0x87 {
        if bytes.get(at + 1) == Some(&0xe6) && at + 10 <= bytes.len() {
            return Some((ValueToken::Other, at + 10));
        }
        if bytes
            .get(at + 1)
            .is_some_and(|code| matches!(code, 0xe7..=0xe9))
        {
            return Some((ValueToken::Other, at + 2));
        }
    }
    if lead == 0x8e {
        if let Some(&code) = bytes.get(at + 1) {
            if (0xe8..=0xef).contains(&code) && bytes.get(at + 2) == Some(&0x84) {
                let end = at + 3 + usize::from(code - 0xe7);
                if end <= bytes.len() {
                    return Some((ValueToken::Other, end));
                }
            }
            if code == 0xee && at + 10 <= bytes.len() {
                return Some((ValueToken::Other, at + 10));
            }
            if code == 0xe5 {
                if let Some(len) = View::u32_le_at(bytes, at + 2).map(index_from_u32) {
                    if let Some(end) = at.checked_add(6).and_then(|s| s.checked_add(len)) {
                        if end <= bytes.len() {
                            return Some((ValueToken::Other, end));
                        }
                    }
                }
            }
        }
    }
    if lead == 0xe5 {
        if let Some(len) = View::u32_le_at(bytes, at + 1).map(index_from_u32) {
            if let Some(end) = at.checked_add(5).and_then(|s| s.checked_add(len)) {
                if end <= bytes.len() {
                    return Some((ValueToken::Other, end));
                }
            }
        }
    }
    if lead == 0x37 {
        return Some((ValueToken::Separator, at + 1));
    }
    if lead == 0xfe {
        return Some((ValueToken::Terminator, at + 1));
    }
    if (0xd1..=0xe4).contains(&lead) && at + 2 <= bytes.len() {
        return Some((ValueToken::Other, at + 2));
    }
    if let Some((idx, next)) = read_value_selector(bytes, at) {
        return Some((ValueToken::Selector(idx), next));
    }
    Some((ValueToken::Other, at + 1))
}

fn extract_mm_alias(value_body: &[u8], mm_alias_index: usize, catalog_len: usize) -> Option<usize> {
    let mut at = 0;
    while at < value_body.len() {
        let (tok0, next0) = next_7c07_token(value_body, at)?;
        if tok0 == ValueToken::Selector(mm_alias_index) {
            if let Some((ValueToken::Separator, next1)) = next_7c07_token(value_body, next0) {
                if let Some((ValueToken::Selector(alias_idx), _)) =
                    next_7c07_token(value_body, next1)
                {
                    if alias_idx < catalog_len {
                        return Some(alias_idx);
                    }
                }
                return None;
            }
        }
        at = next0;
    }
    None
}

/// Parse the complete `7C0B` visualization block into one `Option<bool>`
/// (`VPGlobal` explicit visibility) per `7C05` entity record.
///
/// Returns `None` if any byte fails to match the self-describing `7C0B` grammar.
fn parse_7c0b_visibility(
    payload: &[u8],
    vp_global_index: Option<usize>,
) -> Option<Vec<Option<bool>>> {
    let mut at = 0;
    let mut entities = Vec::new();
    while at < payload.len() {
        let (count_plus_1, next) = read_vb_int(payload, at)?;
        let prop_count = usize::try_from(count_plus_1.checked_sub(1)?).ok()?;
        at = next;
        let mut entity_vis: Option<bool> = None;
        for _ in 0..prop_count {
            let (key_idx, after_key) = read_value_selector(payload, at)?;
            at = after_key;
            let (inline_slice, after_val) = skip_7c0b_value(payload, at)?;
            at = after_val;
            if vp_global_index == Some(key_idx) {
                if let Some(inline) = inline_slice {
                    if let Some(vis) = decode_vp_global_visibility(inline) {
                        entity_vis = Some(vis);
                    }
                }
            }
        }
        entities.push(entity_vis);
    }
    (at == payload.len()).then_some(entities)
}

/// Advance over one self-describing property value in a `7C0B` visualization block.
///
/// Returns `(Some(inline_bytes), next_offset)` for an `8E <E8..=EF> 84 <bytes>`
/// inline packet, and `(None, next_offset)` for all other value forms.
fn skip_7c0b_value(payload: &[u8], pos: usize) -> Option<(Option<&[u8]>, usize)> {
    let lead = *payload.get(pos)?;
    match lead {
        0x81 => Some((None, pos.checked_add(1)?)),
        0x83..=0x86 => {
            let (_, next) = read_vb_int(payload, pos.checked_add(1)?)?;
            Some((None, next))
        }
        0x87 => {
            let sub = *payload.get(pos.checked_add(1)?)?;
            match sub {
                0xe6 => {
                    let next = pos.checked_add(10)?;
                    (next <= payload.len()).then_some((None, next))
                }
                0xe7..=0xe9 => Some((None, pos.checked_add(2)?)),
                _ => None,
            }
        }
        0x8c | 0x8f => {
            let (_, next) = read_value_selector(payload, pos.checked_add(1)?)?;
            Some((None, next))
        }
        0x8e => {
            let code = *payload.get(pos.checked_add(1)?)?;
            if (0xe8..=0xef).contains(&code) && payload.get(pos.checked_add(2)?) == Some(&0x84) {
                let len = usize::from(code - 0xe7);
                let start = pos.checked_add(3)?;
                let end = start.checked_add(len)?;
                let slice = payload.get(start..end)?;
                return Some((Some(slice), end));
            }
            if code == 0xee {
                let next = pos.checked_add(10)?;
                return (next <= payload.len()).then_some((None, next));
            }
            if code == 0xe5 {
                let len = index_from_u32(View::u32_le_at(payload, pos.checked_add(2)?)?);
                let next = pos.checked_add(6)?.checked_add(len)?;
                return (next <= payload.len()).then_some((None, next));
            }
            None
        }
        0xe5 => {
            let len = index_from_u32(View::u32_le_at(payload, pos.checked_add(1)?)?);
            let next = pos.checked_add(5)?.checked_add(len)?;
            (next <= payload.len()).then_some((None, next))
        }
        _ => None,
    }
}

/// Alternate `BagRep` marker. The 42-byte field layout is the same as `04 FD FF`.
const BAGREP_MARKER_ALT: [u8; 3] = [0x04, 0xff, 0xff];

fn bagrep_marker(window: &[u8]) -> Option<(usize, bool)> {
    let primary = find_from(window, &bagrep_hdr::MARKER_VALUE, 0);
    let alternate = find_from(window, &BAGREP_MARKER_ALT, 0);
    match (primary, alternate) {
        (Some(primary), Some(alternate)) if alternate < primary => Some((alternate, true)),
        (Some(primary), _) => Some((primary, false)),
        (None, Some(alternate)) => Some((alternate, true)),
        (None, None) => None,
    }
}

/// Parse the recursive `BagRep` (`0x62`) / `3DRep` (`0x95`) / auxiliary (`0x64`/`0x78`)
/// scene tree at the start of `MainDataStream`.
fn parse_mds_rep_tree(mds: &[u8]) -> (Vec<MdsRepNode>, Vec<BagRepAncestorNode>) {
    if mds.len() < 20 || mds.get(0..2) != Some(&[0xa3, 0xff]) {
        return (Vec::new(), Vec::new());
    }
    let mut reps = Vec::new();
    let mut ancestors = Vec::new();
    if parse_bagrep_node(mds, 6, 0, None, &mut ancestors, &mut reps).is_none() {
        return (Vec::new(), Vec::new());
    }
    (reps, ancestors)
}

fn parse_bagrep_node(
    mds: &[u8],
    at: usize,
    depth: usize,
    parent_ancestor: Option<usize>,
    ancestors: &mut Vec<BagRepAncestorNode>,
    reps: &mut Vec<MdsRepNode>,
) -> Option<usize> {
    if depth >= MAX_BAGREP_DEPTH {
        return None;
    }
    let search_end = at.checked_add(8)?.min(mds.len());
    let window = mds.get(at..search_end)?;
    let (rel, alternate_marker) = bagrep_marker(window)?;
    let marker_pos = at.checked_add(rel)?;
    if marker_pos < 2 || marker_pos.checked_add(bagrep_hdr::LEN)? > mds.len() {
        return None;
    }
    let has_sphere = View::u32_be_at(mds, marker_pos + bagrep_hdr::HAS_SPHERE)?;
    if !alternate_marker && has_sphere > 1 {
        return None;
    }
    let ident = View::u32_le_at(mds, marker_pos + bagrep_hdr::ENTITY_ID)?;
    let kind = mds.get(marker_pos + bagrep_hdr::KIND..marker_pos + bagrep_hdr::KIND + 2)?;
    if kind != [0xff, 0x03] && kind != [0xff, 0xff] {
        return None;
    }
    let vis_byte = *mds.get(marker_pos + bagrep_hdr::VIS_BYTE)?;
    let child_count = index_from_u32(View::u32_le_at(mds, marker_pos + bagrep_hdr::CHILD_COUNT)?);
    if child_count > MAX_BAGREP_CHILDREN {
        return None;
    }
    let mut cur = marker_pos + bagrep_hdr::LEN;
    let node_idx = ancestors.len();
    ancestors.push(BagRepAncestorNode {
        parent: parent_ancestor,
        entity_id: ident,
        vis_byte,
    });
    for _ in 0..child_count {
        if mds.get(cur) == Some(&0x01)
            && matches!(mds.get(cur.checked_add(1)?), Some(&0x00 | &0x01))
        {
            cur = cur.checked_add(1)?;
        }
        let lead = *mds.get(cur)?;
        if lead != 0x00 && lead != 0x01 {
            return None;
        }
        let op = *mds.get(cur.checked_add(1)?)?;
        match op {
            0x62 => {
                cur = parse_bagrep_node(
                    mds,
                    cur.checked_add(2)?,
                    depth + 1,
                    Some(node_idx),
                    ancestors,
                    reps,
                )?;
            }
            0x73 | 0x95 => {
                let (rstart, rend) = parse_rep95_span(mds, cur)?;
                let cgm_allocation_end = extract_rep_allocation_end(mds, rstart, rend);
                reps.push(MdsRepNode {
                    rep_range: rstart..rend,
                    cgm_allocation_end,
                    leaf_ancestor: Some(node_idx),
                });
                cur = rend;
            }
            0x64 | 0x78 => {
                if mds.get(cur.checked_add(2)?) != Some(&0xff) {
                    return None;
                }
                let raw_len = View::u32_le_at(mds, cur.checked_add(3)?)?;
                let abs_u32 = if raw_len >= 0x8000_0000 {
                    u32::try_from(0x1_0000_0000_u64.checked_sub(u64::from(raw_len))?).ok()?
                } else {
                    raw_len
                };
                let abs_len = index_from_u32(abs_u32);
                let rstart = cur.checked_add(7)?;
                let rend = cur.checked_add(1)?.checked_add(abs_len)?;
                if rend > mds.len() || rend < rstart {
                    return None;
                }
                let cgm_allocation_end = extract_rep_allocation_end(mds, rstart, rend);
                if cgm_allocation_end.is_some() {
                    reps.push(MdsRepNode {
                        rep_range: rstart..rend,
                        cgm_allocation_end,
                        leaf_ancestor: Some(node_idx),
                    });
                }
                cur = rend;
            }
            _ => return None,
        }
    }
    Some(cur)
}

fn parse_rep95_span(mds: &[u8], cur: usize) -> Option<(usize, usize)> {
    let size_lead = *mds.get(cur.checked_add(2)?)?;
    let (rstart, mut rend) = if size_lead == 0xff {
        let len = index_from_u32(View::u32_le_at(mds, cur.checked_add(3)?)?);
        let rstart = cur.checked_add(7)?;
        let rend = cur.checked_add(3)?.checked_add(len)?;
        (rstart, rend)
    } else {
        let len = usize::from(size_lead);
        let rstart = cur.checked_add(3)?;
        let rend = rstart.checked_add(len)?;
        (rstart, rend)
    };
    if rend > mds.len() || rend < rstart {
        return None;
    }
    if size_lead == 0xff && rend > rstart && mds.get(rend.checked_sub(1)?) == Some(&0xff) {
        rend = rend.checked_add(4)?;
        if rend > mds.len() {
            return None;
        }
    }
    Some((rstart, rend))
}

fn extract_rep_allocation_end(mds: &[u8], rstart: usize, rend: usize) -> Option<u32> {
    let search_end = rstart.checked_add(10)?.min(rend);
    let window = mds.get(rstart..search_end)?;
    let rel = find_from(window, &rep_alloc_hdr::MARKER_VALUE, 0)?;
    let marker_pos = rstart.checked_add(rel)?;
    if marker_pos.checked_add(rep_alloc_hdr::LEN)? > rend {
        return None;
    }
    let has_sphere = View::u32_be_at(mds, marker_pos + rep_alloc_hdr::HAS_SPHERE)?;
    if has_sphere > 1 {
        return None;
    }
    View::u32_le_at(mds, marker_pos + rep_alloc_hdr::CGM_ALLOCATION_END)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn test_ctx<'a>(
        arena: &'a DecodeArena,
        policy: &DecodePolicy,
        len: usize,
    ) -> DecodeContext<'a> {
        DecodeContext::for_loaded_input(arena, policy, u64_from_index(len)).expect("test context")
    }

    fn push_catalog_entry(buf: &mut Vec<u8>, text: &str) {
        let bytes = text.as_bytes();
        if bytes.len() < 255 {
            buf.push(u8::try_from(bytes.len() + 1).expect("short entry"));
        } else {
            buf.push(0);
            buf.extend(u32::try_from(bytes.len()).expect("u32").to_le_bytes());
        }
        buf.extend_from_slice(bytes);
    }

    fn build_7c02_catalog(entries: &[&str]) -> Vec<u8> {
        let mut body = Vec::new();
        let count_plus_1 = entries.len() + 1;
        assert!(count_plus_1 <= 0x50);
        body.push(u8::try_from(0x80 + count_plus_1).expect("compact count"));
        for entry in entries {
            push_catalog_entry(&mut body, entry);
        }
        let total_len = u32::try_from(6 + body.len()).expect("u32");
        let mut out = vec![0x7c, 0x02];
        out.extend(total_len.to_le_bytes());
        out.extend(body);
        out
    }

    fn build_7c05_entity_raw(def_body: &[u8], val_body: &[u8]) -> Vec<u8> {
        let def_len = u32::try_from(6 + def_body.len()).expect("u32");
        let mut def_frame = vec![0x7c, 0x06];
        def_frame.extend(def_len.to_le_bytes());
        def_frame.extend_from_slice(def_body);

        let val_len = u32::try_from(6 + val_body.len()).expect("u32");
        let mut val_frame = vec![0x7c, 0x07];
        val_frame.extend(val_len.to_le_bytes());
        val_frame.extend_from_slice(val_body);

        let total_len = u32::try_from(7 + def_frame.len() + val_frame.len()).expect("u32");
        let mut rec = vec![0x7c, 0x05];
        rec.extend(total_len.to_le_bytes());
        rec.push(0x00);
        rec.extend(def_frame);
        rec.extend(val_frame);
        rec
    }

    fn build_7c05_entity(
        entity_id: u32,
        class_idx: usize,
        subtype_idx: usize,
        mm_alias: Option<(usize, usize)>,
    ) -> Vec<u8> {
        let mut def_body = vec![0x00, 0x00];
        def_body.push(u8::try_from(class_idx + 0x34).expect("compact selector"));
        def_body.push(u8::try_from(subtype_idx + 0x34).expect("compact selector"));
        def_body.push(0xea);
        def_body.extend(entity_id.to_le_bytes());

        let mut val_body = Vec::new();
        if let Some((mm_idx, alias_idx)) = mm_alias {
            val_body.push(u8::try_from(mm_idx + 0x34).expect("compact selector"));
            val_body.push(0x37);
            val_body.push(u8::try_from(alias_idx + 0x34).expect("compact selector"));
            val_body.extend([0xfe, 0xfe]);
        } else {
            val_body.extend([0xfe, 0xfe]);
        }
        build_7c05_entity_raw(&def_body, &val_body)
    }

    fn build_bagrep_header(ident: u32, flag: u8, vis_byte: u8, child_count: u32) -> Vec<u8> {
        let mut out = vec![0x00, flag, 0x04, 0x04, 0xfd, 0xff];
        out.extend(1_u32.to_be_bytes());
        out.extend([0_u8; 21]);
        out.extend(ident.to_le_bytes());
        out.extend([0xff, 0x03]);
        out.extend([vis_byte, 0x00, 0x00, 0xff]);
        out.extend(child_count.to_le_bytes());
        out
    }

    fn build_rep95_leaf(cgm_slot: u32, fbb_count: usize) -> Vec<u8> {
        let mut inner = vec![0x00, 0x30, 0x04, 0x04, 0xfd, 0xff];
        inner.extend(1_u32.to_be_bytes());
        inner.extend([0_u8; 21]);
        inner.extend(cgm_slot.to_le_bytes());
        inner.extend([0xff, 0xff, 0x02, 0x00]);
        for _ in 0..fbb_count {
            inner.extend([0x30, 0x04, 0x04, 0xff, 0xff, 0x80, 0x80, 0x80]);
        }
        inner.push(0x00);
        let rlen = u32::try_from(4 + inner.len()).expect("u32");
        let mut out = vec![0x00, 0x95, 0xff];
        out.extend(rlen.to_le_bytes());
        out.extend(inner);
        out
    }

    #[test]
    fn vp_global_visibility_bits_distinguish_show_noshow_and_unset() {
        assert_eq!(decode_vp_global_visibility(&[0x01, 0x00]), Some(true));
        assert_eq!(decode_vp_global_visibility(&[0x09, 0x00]), Some(false));
        assert_eq!(decode_vp_global_visibility(&[0xc5, 0xff, 0x04]), Some(true));
        assert_eq!(
            decode_vp_global_visibility(&[0xcd, 0xff, 0x00]),
            Some(false)
        );
        assert_eq!(decode_vp_global_visibility(&[0xc4, 0xff, 0x00]), None);
        assert_eq!(decode_vp_global_visibility(&[]), None);
    }

    #[test]
    fn synthetic_prtcont_and_mds_decode_names_visibility_and_container_kinds() {
        let catalog_entries = [
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "MechanicalPart",
            "Part1",
            "MechanicalTool",
            "HybridBody",
            "GSMTool",
            "Open_body",
            "Solid",
            "MMAlias",
            "VPGlobal",
            "CutterBody",
            "ConstructionSet",
            "MainPartBody",
            "MainPartBody__CADM1",
        ];
        let mut prt = Vec::new();
        prt.extend(build_7c05_entity(1, 4, 5, None));
        prt.extend(build_7c05_entity(2, 7, 7, Some((11, 16))));
        prt.extend(build_7c05_entity(3, 10, 15, None));
        prt.extend(build_7c05_entity(4, 6, 6, Some((11, 13))));
        prt.extend(build_7c05_entity(5, 8, 9, Some((11, 14))));
        prt.push(0xde);
        prt.extend([0x7c, 0x08, 6, 0, 0, 0]);
        let mut vb_payload = vec![0x81, 0x81, 0x81];
        vb_payload.extend([0x82, 0x40, 0x8e, 0xe9, 0x84, 0x09, 0x00]);
        vb_payload.extend([0x82, 0x40, 0x8e, 0xea, 0x84, 0xcd, 0xff, 0x00]);
        let vb_decl_len = u32::try_from(6 + vb_payload.len()).expect("u32");
        prt.extend([0x7c, 0x0b]);
        prt.extend(vb_decl_len.to_le_bytes());
        prt.extend(vb_payload);
        prt.push(0xfe);
        prt.extend(build_7c02_catalog(&catalog_entries));

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = test_ctx(&arena, &policy, prt.len() + 4096);

        let prt_index = parse_prtcont_index(&ctx, &prt)
            .expect("no resource error")
            .expect("parse synthetic CATPrtCont");
        assert!(prt_index.value_block_complete);
        assert_eq!(prt_index.entities_ordered.len(), 5);
        assert_eq!(
            prt_index.entity_by_id(4).and_then(|e| e.vp_global_visible),
            Some(false)
        );
        assert_eq!(
            prt_index.entity_by_id(5).and_then(|e| e.vp_global_visible),
            Some(false)
        );

        let mut body = Vec::new();
        body.extend(build_bagrep_header(1, 0x00, 1, 3));
        body.extend([0x00, 0x62]);
        body.extend(build_bagrep_header(2, 0x30, 1, 1));
        body.extend([0x00, 0x62]);
        body.extend(build_bagrep_header(3, 0x30, 1, 1));
        body.extend(build_rep95_leaf(100, 2));
        body.extend([0x00, 0x62]);
        body.extend(build_bagrep_header(4, 0x30, 1, 1));
        body.extend(build_rep95_leaf(200, 1));
        body.extend([0x00, 0x62]);
        body.extend(build_bagrep_header(5, 0x20, 1, 1));
        body.extend(build_rep95_leaf(300, 1));
        body.extend(1.0_f32.to_le_bytes());

        let mut mds = vec![0xa3, 0xff];
        let total = u32::try_from(4 + body.len()).expect("u32");
        mds.extend(total.to_le_bytes());
        mds.extend(body);

        let (reps, ancestor_arena) = parse_mds_rep_tree(&mds);
        assert_eq!(reps.len(), 3);
        let see_slots: HashSet<usize> = [100, 200, 300].into_iter().collect();
        let meta: Vec<CatiaBodyMetadata> = reps
            .iter()
            .map(|rep| {
                build_body_metadata(&ctx, rep, &ancestor_arena, &prt_index, Some(&see_slots))
            })
            .collect::<Result<Vec<_>, _>>()
            .expect("build metadata");

        assert_eq!(meta[0].name.as_deref(), Some("MainPartBody"));
        assert_eq!(meta[0].visible, Some(true));
        assert_eq!(meta[0].container_kind, CatiaBodyContainerKind::HybridBody);

        assert_eq!(meta[1].name.as_deref(), Some("CutterBody"));
        assert_eq!(meta[1].visible, Some(false));
        assert_eq!(meta[1].container_kind, CatiaBodyContainerKind::PartBody);

        assert_eq!(meta[2].name.as_deref(), Some("ConstructionSet"));
        assert_eq!(meta[2].visible, Some(false));
        assert_eq!(
            meta[2].container_kind,
            CatiaBodyContainerKind::GeometricalSet
        );
    }

    #[test]
    fn wide_7c0b_selector_uses_zero_based_index_and_detects_noshow() {
        let catalog_entries = [
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "VPGlobal",
            "MechanicalTool",
            "MMAlias",
            "HiddenBody",
        ];
        let mut prt = Vec::new();
        prt.extend(build_7c05_entity(1, 5, 5, Some((6, 7))));
        prt.push(0xde);
        prt.extend([0x7c, 0x08, 6, 0, 0, 0]);
        // Wide selector 0x32 04 00 00 00 selects zero-based entry 4 ("VPGlobal")
        let vb_payload = [
            0x82, 0x32, 0x04, 0x00, 0x00, 0x00, 0x8e, 0xe9, 0x84, 0x09, 0x00,
        ];
        let vb_decl_len = u32::try_from(6 + vb_payload.len()).expect("u32");
        prt.extend([0x7c, 0x0b]);
        prt.extend(vb_decl_len.to_le_bytes());
        prt.extend(vb_payload);
        prt.push(0xfe);
        prt.extend(build_7c02_catalog(&catalog_entries));

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = test_ctx(&arena, &policy, prt.len() + 1024);
        let prt_index = parse_prtcont_index(&ctx, &prt)
            .expect("ok")
            .expect("parsed");

        let ancestors = vec![BagRepAncestorNode {
            parent: None,
            entity_id: 1,
            vis_byte: 1,
        }];
        let rep = MdsRepNode {
            rep_range: 10..40,
            cgm_allocation_end: None,
            leaf_ancestor: Some(0),
        };
        let meta = build_body_metadata(&ctx, &rep, &ancestors, &prt_index, None).expect("ok");
        assert_eq!(meta.name.as_deref(), Some("HiddenBody"));
        assert_eq!(meta.visible, Some(false));
    }

    #[test]
    fn compact_7c05_wide_selector_is_one_based_while_7c07_wide_selector_is_zero_based() {
        let catalog_entries = [
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "MechanicalTool",
            "MMAlias",
            "WideNamedBody",
        ];
        // Compact 7C06 definition uses one-based wide selector: 5 = MechanicalTool (idx 4)
        let mut def_body = vec![0x00, 0x00, 0x32];
        def_body.extend(5_u32.to_le_bytes());
        def_body.extend([0x32]);
        def_body.extend(5_u32.to_le_bytes());
        def_body.push(0xea);
        def_body.extend(1_u32.to_le_bytes());

        // 7C07 value payload uses zero-based wide selector: 5 = MMAlias (idx 5), 6 = WideNamedBody (idx 6)
        let mut val_body = vec![0x32];
        val_body.extend(5_u32.to_le_bytes());
        val_body.push(0x37);
        val_body.push(0x32);
        val_body.extend(6_u32.to_le_bytes());
        val_body.extend([0xfe, 0xfe]);

        let mut prt = build_7c05_entity_raw(&def_body, &val_body);
        prt.push(0xde);
        prt.extend([0x7c, 0x08, 6, 0, 0, 0]);
        prt.extend(build_7c02_catalog(&catalog_entries));

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = test_ctx(&arena, &policy, prt.len() + 1024);
        let prt_index = parse_prtcont_index(&ctx, &prt)
            .expect("ok")
            .expect("parsed");
        let entity = prt_index.entity_by_id(1).expect("entity 1");
        assert_eq!(
            prt_index.catalog_str(entity.class_idx),
            Some("MechanicalTool")
        );
        assert_eq!(
            prt_index.catalog_str(entity.alias_idx),
            Some("WideNamedBody")
        );
    }

    #[test]
    fn entity_table_identity_resolution_handles_non_selector_prefix_without_invented_fallback() {
        let catalog_entries = [
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "MechanicalTool",
            "SecondBody",
        ];
        // Record 0 has non-selector tag 0x10 before EA 02 00 00 00 (real id 2).
        // Record 1 has normal compact selectors and real id 5.
        let mut def0 = vec![0x00, 0x00, 0x10, 0xea];
        def0.extend(2_u32.to_le_bytes());
        let mut prt = Vec::new();
        prt.extend(build_7c05_entity_raw(&def0, &[0xfe, 0xfe]));
        prt.extend(build_7c05_entity(5, 4, 4, None));
        prt.push(0xde);
        prt.extend([0x7c, 0x08, 6, 0, 0, 0]);
        prt.extend(build_7c02_catalog(&catalog_entries));

        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = test_ctx(&arena, &policy, prt.len() + 1024);
        let prt_index = parse_prtcont_index(&ctx, &prt)
            .expect("ok")
            .expect("parsed");

        // Record 0 must be indexed under its real id 2, NOT invented fallback id 1.
        assert!(prt_index.entity_by_id(1).is_none());
        assert!(prt_index.entity_by_id(2).is_some());
        assert_eq!(
            prt_index
                .entity_by_id(5)
                .and_then(|e| prt_index.catalog_str(e.class_idx)),
            Some("MechanicalTool")
        );
    }

    #[test]
    fn extract_mm_alias_walks_token_boundaries_ignoring_e5_payload_bytes() {
        // MMAlias at catalog index 11 (compact 0x3f), false alias at 13 (0x41), real alias at 14 (0x42).
        let mut val_body = vec![0xe5];
        val_body.extend(3_u32.to_le_bytes());
        val_body.extend([0x3f, 0x37, 0x41]);
        // Real alias encoded with wide selector even though compact fits:
        val_body.push(0x32);
        val_body.extend(11_u32.to_le_bytes());
        val_body.push(0x37);
        val_body.push(0x42);
        val_body.extend([0xfe, 0xfe]);

        assert_eq!(extract_mm_alias(&val_body, 11, 20), Some(14));
    }

    #[test]
    fn bounded_catalog_text_copies_reject_unbounded_expansion_under_tight_context() {
        let big_alias = "A".repeat(4096);
        let cat = build_7c02_catalog(&[
            "CATCatalogManager",
            "catalogManager",
            "catalogLinks",
            "",
            "MechanicalTool",
            "MMAlias",
            big_alias.as_str(),
        ]);

        let mut prt = Vec::new();
        for id in 1..=20_u32 {
            prt.extend(build_7c05_entity(id, 4, 4, Some((5, 6))));
        }
        prt.push(0xde);
        prt.extend([0x7c, 0x08, 6, 0, 0, 0]);
        prt.extend(cat);

        // First verify PrtContIndex itself does not multiply-copy big_alias per entity.
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = 64 * 1024;
        let ctx = test_ctx(&arena, &policy, prt.len());
        let prt_index = parse_prtcont_index(&ctx, &prt)
            .expect("ok")
            .expect("parsed");
        assert_eq!(prt_index.entities_ordered.len(), 20);

        // Now verify materializing owned metadata strings is bounded by ctx.retain_bytes.
        policy.limits.max_retained_bytes = 6000;
        let tight_ctx = test_ctx(&arena, &policy, 100);
        assert!(parse_prtcont_index(&tight_ctx, &prt).is_ok());
        // Retaining 20 * 4096 bytes of metadata text must fail with ResourceLimit.
        let err = prt_index
            .entities_ordered
            .iter()
            .try_for_each(|e| {
                let text = prt_index.catalog_str(e.alias_idx).unwrap_or("");
                retain_owned_text(&tight_ctx, text).map(|_| ())
            })
            .expect_err("must charge retained bytes");
        assert!(matches!(err, CodecError::ResourceLimit(_)));
    }

    #[test]
    fn see_body_exclusion_and_mds_vis_zero_mark_body_hidden() {
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let ctx = test_ctx(&arena, &policy, 4096);
        let see_slots: HashSet<usize> = [100, 200].into_iter().collect();

        let ancestors_shown = vec![BagRepAncestorNode {
            parent: None,
            entity_id: 2,
            vis_byte: 1,
        }];
        let rep_excluded = MdsRepNode {
            rep_range: 10..40,
            cgm_allocation_end: Some(999),
            leaf_ancestor: Some(0),
        };
        let meta = build_body_metadata(
            &ctx,
            &rep_excluded,
            &ancestors_shown,
            &PrtContIndex::default(),
            Some(&see_slots),
        )
        .expect("ok");
        assert_eq!(meta.visible, Some(false));

        let ancestors_hidden = vec![BagRepAncestorNode {
            parent: None,
            entity_id: 2,
            vis_byte: 0,
        }];
        let rep_mds_hidden = MdsRepNode {
            rep_range: 10..40,
            cgm_allocation_end: Some(100),
            leaf_ancestor: Some(0),
        };
        let meta_hidden = build_body_metadata(
            &ctx,
            &rep_mds_hidden,
            &ancestors_hidden,
            &PrtContIndex::default(),
            Some(&see_slots),
        )
        .expect("ok");
        assert_eq!(meta_hidden.visible, Some(false));

        let meta_unknown = build_body_metadata(
            &ctx,
            &MdsRepNode {
                rep_range: 10..40,
                cgm_allocation_end: Some(100),
                leaf_ancestor: Some(0),
            },
            &ancestors_shown,
            &PrtContIndex::default(),
            Some(&see_slots),
        )
        .expect("ok");
        assert_eq!(meta_unknown.visible, None);
    }

    #[test]
    fn value_block_parser_handles_all_self_describing_forms_and_rejects_truncation() {
        // Entity 0: 0 props (0x81)
        // Entity 1: 6 props (0x87):
        //   - wide selector 0x32 (0 -> idx 0), flag 0x81
        //   - compact selector 0x35 (idx 1), escaped int 0x83 0x80 ff ff ff ff
        //   - compact selector 0x36 (idx 2), f64 zero 0x87 0xe8
        //   - compact selector 0x37 (idx 3), string ref 0x8f 0x34
        //   - compact selector 0x38 (idx 4), raw 8-byte 0x8e 0xee <8B>
        //   - wide selector 0x32 (9 -> idx 9 = VPGlobal), inline 0x8e 0xe9 0x84 0x09 0x00
        let mut payload = vec![0x81, 0x87];
        payload.extend([0x32, 0, 0, 0, 0, 0x81]);
        payload.extend([0x35, 0x83, 0x80, 0xff, 0xff, 0xff, 0xff]);
        payload.extend([0x36, 0x87, 0xe8]);
        payload.extend([0x37, 0x8f, 0x34]);
        payload.extend([0x38, 0x8e, 0xee, 1, 2, 3, 4, 5, 6, 7, 8]);
        payload.extend([0x32, 9, 0, 0, 0, 0x8e, 0xe9, 0x84, 0x09, 0x00]);

        let parsed = parse_7c0b_visibility(&payload, Some(9)).expect("parse all value forms");
        assert_eq!(parsed, vec![None, Some(false)]);

        // Zero-based wide selector 0x32 00 00 00 00 inside 0x8f value must also succeed.
        let zero_sel = [0x82, 0x34, 0x8f, 0x32, 0, 0, 0, 0];
        assert_eq!(parse_7c0b_visibility(&zero_sel, Some(9)), Some(vec![None]));

        assert!(parse_7c0b_visibility(&payload[..payload.len() - 1], Some(9)).is_none());
    }
}
