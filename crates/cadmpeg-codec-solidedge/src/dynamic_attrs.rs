// SPDX-License-Identifier: Apache-2.0
//! Dynamic attribute clusters declared by `PSMclustertable`
//! (`docs/formats/solidedge.md` §3.4).
//!
//! Parses `Dynamic Attributes Metadata`, `Unclustered Dynamic Attributes`,
//! `JAsmRefAttr`, and `JAsmPhysicalPropertiesAttr` strictly against the
//! schema declared in `AttrSetTable` and `AttrSetDef`. Only streams whose
//! entire object set and space map(s) validate are accounted for.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_container::compound::CompoundStreamId;
use cadmpeg_core::decode::{utf16le, DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::physics::{PhysicsTarget, KG_PER_M3_TO_KG_PER_MM3};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, PositiveReal};
use cadmpeg_ir::CadIr;

use crate::assembly::occurrence_id;
use crate::container::DocStreams;
use crate::feature_list::{feature_id, sketch_id};
use crate::loss::SolidEdgeLossCode;
use crate::psm::{cluster_entries, space_map_stream, Cluster, SpaceMap, TypeTable};
use crate::units::MM_PER_M;

const CLUSTER_TABLE_STREAM: &str = "PSMclustertable";
const METADATA_STREAM: &str = "Dynamic Attributes Metadata";
const UNCLUSTERED_STREAM: &str = "Unclustered Dynamic Attributes";
const REF_ATTR_STREAM: &str = "JAsmRefAttr";
const PHYS_ATTR_STREAM: &str = "JAsmPhysicalPropertiesAttr";

const FRAME_LEN: usize = 8;
const ATTR_HEADER_LEN: usize = 18;
const ATTR_OWNER_OFF: usize = 8;
const ATTR_SET_INDEX_OFF: usize = 12;
const ATTR_PAYLOAD_LEN_OFF: usize = 14;
const FREEFORM_SET_INDEX: u16 = 0xFFFF;

const TYPE_LIB_CLASS: &str = "TypeLibLocater";
const ATTR_TABLE_CLASS: &str = "AttrSetTable";
const ATTR_DEF_CLASS: &str = "AttrSetDef";
const ATTR_VALUES_CLASS: &str = "AttrSetValues";
const FREEFORM_CLASS: &str = "CLSID_FreeFormAttrSet";

const TAG_U32: u8 = 0x03;
const TAG_ASCII: u8 = 0x10;
const TAG_UTF16: u8 = 0x12;
const TAG_FLAGS: u8 = 0x13;

/// Canonical attribute-set GUIDs (little-endian stored first three fields).
const GUID_NAME_ASCII: [u8; 16] = [
    0x60, 0x11, 0xd3, 0x42, 0xa9, 0xe2, 0xce, 0x11, 0x95, 0x1b, 0x08, 0x00, 0x36, 0x89, 0x2c, 0x02,
];
const GUID_NAME_UTF16: [u8; 16] = [
    0x30, 0x3e, 0xd2, 0x79, 0xc4, 0x2b, 0xac, 0x4f, 0xb8, 0xf1, 0x86, 0xf1, 0x94, 0xe5, 0x34, 0x22,
];
const GUID_ASM_REF: [u8; 16] = [
    0xef, 0xb1, 0x52, 0x04, 0xc5, 0x80, 0x77, 0x4b, 0xa4, 0x19, 0x3b, 0xbb, 0x7a, 0x47, 0x71, 0x6e,
];
const GUID_ASM_PHYS: [u8; 16] = [
    0x90, 0x09, 0xf2, 0x1d, 0x09, 0xc1, 0xce, 0x11, 0xad, 0xdf, 0x08, 0x00, 0x36, 0x01, 0xec, 0x0e,
];
const GUID_PART_PHY_PROPS: [u8; 16] = [
    0xb0, 0xb2, 0xcc, 0xc7, 0x96, 0x96, 0xce, 0x11, 0x99, 0x46, 0x08, 0x00, 0x36, 0x8f, 0x17, 0x02,
];

const REL_EPS: f64 = 1e-6;

/// Parsed schema from `Dynamic Attributes Metadata`.
struct AttrSchema {
    defs: BTreeMap<u16, Vec<u8>>,
    by_guid: BTreeMap<[u8; 16], u16>,
}

/// Verified mass properties extracted from `CLSID_JMPhyProps` (`GUID_PART_PHY_PROPS`).
struct PartPhyProps {
    mass_kg: f64,
    density_kg_m3: f64,
    com_m: [f64; 3],
}

/// Opened cluster stream and its space map(s), not yet marked accounted for.
struct LoadedCluster<'a> {
    stream_id: CompoundStreamId,
    map_ids: Vec<CompoundStreamId>,
    bytes: View<'a>,
    maps: Vec<(u32, SpaceMap)>,
}

impl LoadedCluster<'_> {
    fn account_for(&self, member: &DocStreams<'_, '_>) {
        member.account_for(self.stream_id);
        for &id in &self.map_ids {
            member.account_for(id);
        }
    }
}

fn load_cluster<'a>(
    ctx: &DecodeContext<'a>,
    member: &DocStreams<'_, 'a>,
    name: &str,
    cids: &[u32],
) -> Result<Option<LoadedCluster<'a>>, CodecError> {
    if cids.is_empty() {
        return Ok(None);
    }
    let Some((stream_id, bytes)) = member.read_unaccounted(ctx, name)? else {
        return Ok(None);
    };
    let mut map_ids = Vec::new();
    let mut maps = Vec::new();
    for &cid in cids {
        let Some(path) = space_map_stream(cid) else {
            return Ok(None);
        };
        let Some((map_id, view)) = member.read_unaccounted(ctx, &path)? else {
            return Ok(None);
        };
        let Some(map) = SpaceMap::parse(view.window()) else {
            return Ok(None);
        };
        map_ids.push(map_id);
        maps.push((cid, map));
    }
    Ok(Some(LoadedCluster {
        stream_id,
        map_ids,
        bytes,
        maps,
    }))
}

fn parse_metadata(cluster: &Cluster<'_>, types: &TypeTable) -> Option<AttrSchema> {
    let mut defs_by_id = BTreeMap::new();
    let mut defs_by_index = BTreeMap::new();
    let mut table_entries = None;
    let mut seen = 0usize;
    for object in cluster.objects() {
        seen = seen.checked_add(1)?;
        match types.class_name(object.form, object.flags)? {
            TYPE_LIB_CLASS => {
                let (text, end) = crate::counted_span(object.bytes, FRAME_LEN, 2)?;
                if end != object.bytes.len() || text.len() < 2 {
                    return None;
                }
                let unit_end = text.len().checked_sub(2)?;
                let (body, nul) = text.split_at_checked(unit_end)?;
                if nul != [0, 0] || utf16le(body).is_none() {
                    return None;
                }
            }
            ATTR_TABLE_CLASS => {
                if table_entries.is_some() {
                    return None;
                }
                let count = usize::from(View::u16_le_at(object.bytes, FRAME_LEN)?);
                let start = FRAME_LEN.checked_add(2)?;
                let needed = count.checked_mul(20)?;
                let end = start.checked_add(needed)?;
                if end != object.bytes.len() {
                    return None;
                }
                let mut entries = Vec::new();
                for i in 0..count {
                    let at = start.checked_add(i.checked_mul(20)?)?;
                    let guid: [u8; 16] =
                        object.bytes.get(at..at.checked_add(16)?)?.try_into().ok()?;
                    let def_id = View::u32_le_at(object.bytes, at.checked_add(16)?)?;
                    entries.push((guid, def_id));
                }
                table_entries = Some(entries);
            }
            ATTR_DEF_CLASS => {
                let set_index = u16::try_from(View::u32_le_at(object.bytes, FRAME_LEN)?).ok()?;
                let reserved = View::u16_le_at(object.bytes, FRAME_LEN.checked_add(4)?)?;
                let version = View::u32_le_at(object.bytes, FRAME_LEN.checked_add(6)?)?;
                let field_count =
                    usize::try_from(View::u32_le_at(object.bytes, FRAME_LEN.checked_add(10)?)?)
                        .ok()?;
                if reserved != 0 || version != 2 {
                    return None;
                }
                let start = FRAME_LEN.checked_add(14)?;
                let end = start.checked_add(field_count.checked_mul(5)?)?;
                if end != object.bytes.len() {
                    return None;
                }
                let mut tags = Vec::new();
                for i in 0..field_count {
                    let at = start.checked_add(i.checked_mul(5)?)?;
                    tags.push(*object.bytes.get(at)?);
                }
                if defs_by_id.insert(object.id, set_index).is_some()
                    || defs_by_index.insert(set_index, tags).is_some()
                {
                    return None;
                }
            }
            _ => return None,
        }
    }
    if seen != cluster.item_count() {
        return None;
    }
    let mut by_guid = BTreeMap::new();
    for (guid, def_id) in table_entries? {
        let index = *defs_by_id.get(&def_id)?;
        if by_guid.insert(guid, index).is_some() {
            return None;
        }
    }
    Some(AttrSchema {
        defs: defs_by_index,
        by_guid,
    })
}

fn validate_attr_values<'a>(payload: &'a [u8], tags: &[u8]) -> Option<Vec<Option<&'a [u8]>>> {
    let field_count = tags.len();
    let table_len = field_count.checked_mul(2)?;
    if payload.len() < table_len {
        return None;
    }
    let mut offs = Vec::new();
    let mut prev = None;
    for i in 0..field_count {
        let off = usize::from(View::u16_le_at(payload, i.checked_mul(2)?)?);
        if off != 0 {
            if off < table_len || off > payload.len() {
                return None;
            }
            if prev.is_some_and(|p| off < p) {
                return None;
            }
            prev = Some(off);
        }
        offs.push(off);
    }
    let mut fields = Vec::new();
    for (i, &off) in offs.iter().enumerate() {
        if off == 0 {
            fields.push(None);
            continue;
        }
        let end = offs
            .iter()
            .copied()
            .filter(|&other| other > off)
            .min()
            .unwrap_or(payload.len());
        let seg = payload.get(off..end)?;
        match tags.get(i).copied()? {
            TAG_U32 | TAG_FLAGS if seg.len() != 4 => return None,
            TAG_ASCII if seg.last() != Some(&0) => return None,
            TAG_UTF16 if seg.len() < 2 || (seg.len() & 1 != 0) || !seg.ends_with(&[0, 0]) => {
                return None;
            }
            _ => {}
        }
        fields.push(Some(seg));
    }
    Some(fields)
}

fn validate_freeform(payload: &[u8]) -> Option<()> {
    let entry_count = usize::from(View::u16_le_at(payload, 0)?);
    let total_lo = usize::from(View::u16_le_at(payload, 2)?);
    if total_lo != payload.len() {
        return None;
    }
    let mut at = 4usize;
    for _ in 0..entry_count {
        let _entry_type = View::u16_le_at(payload, at)?;
        let entry_len = usize::from(View::u16_le_at(payload, at.checked_add(2)?)?);
        if entry_len < 4 {
            return None;
        }
        at = at.checked_add(entry_len)?;
        if at > payload.len() {
            return None;
        }
    }
    (at == payload.len()).then_some(())
}

fn clean_name(raw: &str) -> Option<String> {
    let trimmed = raw.trim();
    if trimmed.is_empty() || trimmed.chars().any(char::is_control) {
        return None;
    }
    Some(trimmed.to_owned())
}

fn decode_ascii_field(seg: &[u8]) -> Option<String> {
    let body = seg.strip_suffix(&[0])?;
    let text = std::str::from_utf8(body).ok()?;
    if !text.is_ascii() {
        return None;
    }
    clean_name(text)
}

fn decode_utf16_field(seg: &[u8]) -> Option<String> {
    let body = seg.strip_suffix(&[0, 0])?;
    let text = utf16le(body)?;
    clean_name(&text)
}

fn read_f64_array<const N: usize>(seg: &[u8]) -> Option<[f64; N]> {
    if seg.len() != N.checked_mul(8)? {
        return None;
    }
    let mut out = [0.0; N];
    for (i, slot) in out.iter_mut().enumerate() {
        *slot = View::f64_le_at(seg, i.checked_mul(8)?)?;
        if !slot.is_finite() {
            return None;
        }
    }
    Some(out)
}

fn parse_part_phy_props(fields: &[Option<&[u8]>]) -> Option<PartPhyProps> {
    let [vol, cov, area, tensor, principal, axes, acc0, rog, computed, density, mass, com, acc1] =
        fields
    else {
        return None;
    };
    let [vol] = read_f64_array::<1>((*vol)?)?;
    read_f64_array::<3>((*cov)?)?;
    read_f64_array::<1>((*area)?)?;
    read_f64_array::<9>((*tensor)?)?;
    read_f64_array::<3>((*principal)?)?;
    read_f64_array::<9>((*axes)?)?;
    read_f64_array::<1>((*acc0)?)?;
    read_f64_array::<3>((*rog)?)?;
    let computed = View::u32_le_at((*computed)?, 0)?;
    let [density] = read_f64_array::<1>((*density)?)?;
    let [mass] = read_f64_array::<1>((*mass)?)?;
    let com = read_f64_array::<3>((*com)?)?;
    read_f64_array::<1>((*acc1)?)?;
    if computed != 1 || vol <= 0.0 || density <= 0.0 || mass <= 0.0 {
        return None;
    }
    let expected = vol * density;
    if (expected - mass).abs() / mass > REL_EPS {
        return None;
    }
    Some(PartPhyProps {
        mass_kg: mass,
        density_kg_m3: density,
        com_m: com,
    })
}

fn is_unset_asm_phys(fields: &[Option<&[u8]>]) -> bool {
    if fields.len() != 14 {
        return false;
    }
    let zeros_f64 = |idx: usize, count: usize| {
        count.checked_mul(8).is_some_and(|needed| {
            fields
                .get(idx)
                .copied()
                .flatten()
                .is_some_and(|seg| seg.len() == needed && seg.iter().all(|&b| b == 0))
        })
    };
    let is_axis = |idx: usize, expected: [f64; 3]| {
        fields
            .get(idx)
            .copied()
            .flatten()
            .and_then(read_f64_array::<3>)
            .is_some_and(|v| v == expected)
    };
    zeros_f64(0, 1)
        && zeros_f64(1, 1)
        && zeros_f64(2, 1)
        && zeros_f64(3, 3)
        && zeros_f64(4, 3)
        && zeros_f64(5, 6)
        && is_axis(6, [1.0, 0.0, 0.0])
        && is_axis(7, [0.0, 1.0, 0.0])
        && is_axis(8, [0.0, 0.0, 1.0])
        && zeros_f64(9, 3)
        && zeros_f64(10, 3)
        && zeros_f64(11, 1)
        && fields
            .get(12)
            .copied()
            .flatten()
            .is_some_and(|seg| seg == [0, 0])
        && fields
            .get(13)
            .copied()
            .flatten()
            .is_some_and(|seg| seg.iter().all(|&b| b == 0))
}

fn parse_attr_header(bytes: &[u8]) -> Option<(u32, u16, &[u8])> {
    if bytes.len() < ATTR_HEADER_LEN {
        return None;
    }
    let owner_id = View::u32_le_at(bytes, ATTR_OWNER_OFF)?;
    let set_index = View::u16_le_at(bytes, ATTR_SET_INDEX_OFF)?;
    let payload_len = usize::try_from(View::u32_le_at(bytes, ATTR_PAYLOAD_LEN_OFF)?).ok()?;
    let end = ATTR_HEADER_LEN.checked_add(payload_len)?;
    if end != bytes.len() {
        return None;
    }
    let payload = bytes.get(ATTR_HEADER_LEN..end)?;
    Some((owner_id, set_index, payload))
}

#[derive(Default)]
struct Extracted {
    object_names: BTreeMap<u32, String>,
    occurrence_names: BTreeMap<u32, String>,
    part_phy_props: Option<PartPhyProps>,
    phy_props_conflict: bool,
}

fn insert_unique_name(
    map: &mut BTreeMap<u32, String>,
    conflicted: &mut BTreeSet<u32>,
    owner: u32,
    name: String,
) {
    if conflicted.contains(&owner) {
        return;
    }
    match map.get(&owner) {
        Some(existing) if existing != &name => {
            map.remove(&owner);
            conflicted.insert(owner);
        }
        Some(_) => {}
        None => {
            map.insert(owner, name);
        }
    }
}

fn parse_value_cluster(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    schema: &AttrSchema,
    stream_name: &str,
    out: &mut Extracted,
) -> Option<bool> {
    let mut seen = 0usize;
    let mut all_accountable = true;
    let mut conflicted_obj = BTreeSet::new();
    let mut conflicted_occ = BTreeSet::new();
    let name_ascii_idx = schema.by_guid.get(&GUID_NAME_ASCII).copied();
    let name_utf16_idx = schema.by_guid.get(&GUID_NAME_UTF16).copied();
    let asm_ref_idx = schema.by_guid.get(&GUID_ASM_REF).copied();
    let asm_phys_idx = schema.by_guid.get(&GUID_ASM_PHYS).copied();
    let part_phy_idx = schema.by_guid.get(&GUID_PART_PHY_PROPS).copied();

    for object in cluster.objects() {
        seen = seen.checked_add(1)?;
        let class = types.class_name(object.form, object.flags)?;
        let (owner_id, set_index, payload) = parse_attr_header(object.bytes)?;
        match class {
            FREEFORM_CLASS => {
                if set_index != FREEFORM_SET_INDEX {
                    return None;
                }
                validate_freeform(payload)?;
            }
            ATTR_VALUES_CLASS => {
                let tags = schema.defs.get(&set_index)?;
                let fields = validate_attr_values(payload, tags)?;
                if Some(set_index) == name_ascii_idx {
                    if let Some(name) = fields.first().and_then(|f| *f).and_then(decode_ascii_field)
                    {
                        insert_unique_name(
                            &mut out.object_names,
                            &mut conflicted_obj,
                            owner_id,
                            name,
                        );
                    }
                } else if Some(set_index) == name_utf16_idx {
                    if let Some(name) = fields.first().and_then(|f| *f).and_then(decode_utf16_field)
                    {
                        insert_unique_name(
                            &mut out.object_names,
                            &mut conflicted_obj,
                            owner_id,
                            name,
                        );
                    }
                } else if Some(set_index) == asm_ref_idx && stream_name == REF_ATTR_STREAM {
                    if let Some(name) = fields.get(4).and_then(|f| *f).and_then(decode_utf16_field)
                    {
                        insert_unique_name(
                            &mut out.occurrence_names,
                            &mut conflicted_occ,
                            owner_id,
                            name,
                        );
                    }
                } else if Some(set_index) == asm_phys_idx && stream_name == PHYS_ATTR_STREAM {
                    if !is_unset_asm_phys(&fields) {
                        all_accountable = false;
                    }
                } else if Some(set_index) == part_phy_idx {
                    if let Some(props) = parse_part_phy_props(&fields) {
                        if out.part_phy_props.is_some() {
                            out.part_phy_props = None;
                            out.phy_props_conflict = true;
                        } else if !out.phy_props_conflict {
                            out.part_phy_props = Some(props);
                        }
                    } else {
                        all_accountable = false;
                    }
                } else {
                    all_accountable = false;
                }
            }
            _ => return None,
        }
    }
    (seen == cluster.item_count()).then_some(all_accountable)
}

fn apply_names(
    root_psm: Option<(&Cluster<'_>, &TypeTable)>,
    extracted: &Extracted,
    design_bodies: &[BodyId],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let mut profile_names: BTreeMap<u32, String> = BTreeMap::new();
    if let Some((cluster, types)) = root_psm {
        for (&owner_id, name) in &extracted.object_names {
            let Some(object) = cluster.object_of_class(types, owner_id, "CLSID_JProfileSet") else {
                continue;
            };
            let Some(members) = crate::sketches::profile_set_members(cluster, types, &object)
            else {
                continue;
            };
            if let [sole] = members.as_slice() {
                profile_names.entry(*sole).or_insert_with(|| name.clone());
            }
        }
    }
    let feature_names: BTreeMap<_, _> = extracted
        .object_names
        .iter()
        .map(|(&id, name)| (feature_id(id), name))
        .collect();
    for feature in &mut ir.design.features {
        if feature.name.is_some() {
            continue;
        }
        feature.name = feature_names.get(&feature.id).copied().cloned();
    }
    let sketch_owners: BTreeSet<_> = ir
        .design
        .features
        .iter()
        .filter(|feature| {
            matches!(
                feature.definition.operation,
                cadmpeg_ir::design::feature::FeatureOperation::Sketch(_)
                    | cadmpeg_ir::design::feature::FeatureOperation::SpatialSketch(_)
            )
        })
        .map(|feature| feature.id.clone())
        .collect();
    let sketch_names: BTreeMap<_, _> = extracted
        .object_names
        .iter()
        .map(|(&id, name)| (sketch_id(id), name))
        .collect();
    let via_set_names: BTreeMap<_, _> = profile_names
        .iter()
        .map(|(&id, name)| (sketch_id(id), name))
        .collect();
    let mut owner_feature_names: BTreeMap<_, String> = BTreeMap::new();
    for sketch in &mut ir.design.sketches {
        if sketch.name.is_some() {
            continue;
        }
        let Some(name) = sketch_names
            .get(&sketch.id)
            .or_else(|| via_set_names.get(&sketch.id))
            .copied()
        else {
            continue;
        };
        if sketch_owners.contains(&sketch.owner) {
            owner_feature_names
                .entry(sketch.owner.clone())
                .or_insert_with(|| name.clone());
        } else {
            sketch.name = Some(name.clone());
        }
    }
    for feature in &mut ir.design.features {
        if feature.name.is_some() {
            continue;
        }
        feature.name = owner_feature_names.remove(&feature.id);
    }
    let occurrence_names: BTreeMap<_, _> = extracted
        .occurrence_names
        .iter()
        .map(|(&id, name)| (occurrence_id(id), name))
        .collect();
    for occurrence in &mut ir.model.occurrences {
        if occurrence.name.is_some() {
            continue;
        }
        occurrence.name = occurrence_names.get(&occurrence.id).copied().cloned();
    }
    if let (Some(props), [sole_body]) = (&extracted.part_phy_props, design_bodies) {
        let target = InstanceTarget::new(PhysicsTarget::Body {
            body: sole_body.clone(),
        });
        let stored_density = props.density_kg_m3 * KG_PER_M3_TO_KG_PER_MM3;
        let mass = PositiveReal::new(props.mass_kg);
        let center_of_mass = FinitePoint3::new(Point3 {
            x: props.com_m[0] * MM_PER_M,
            y: props.com_m[1] * MM_PER_M,
            z: props.com_m[2] * MM_PER_M,
        });
        if mass.is_none() || center_of_mass.is_none() || PositiveReal::new(stored_density).is_none()
        {
            losses.push(SolidEdgeLossCode::MaterialPropertyUnread.note(
                "the part mass properties state a density, a mass or a centre of mass that is not \
                 a positive finite number in the document units; it is not transferred",
            ));
        }
        if let Some(mp) = ir
            .model
            .mass_properties
            .iter_mut()
            .find(|mp| mp.target == target)
        {
            let density_ok = mp
                .density
                .is_none_or(|d| (d.get() - stored_density).abs() / stored_density <= REL_EPS);
            if density_ok {
                if mp.mass.is_none() {
                    mp.mass = mass;
                }
                if mp.center_of_mass.is_none() {
                    mp.center_of_mass = center_of_mass;
                }
            }
        }
    }
}

/// Decode and validate dynamic attribute clusters declared by `PSMclustertable`,
/// applying recovered object/occurrence names and verified part mass properties.
pub(crate) fn project<'a>(
    ctx: &DecodeContext<'a>,
    member: &DocStreams<'_, 'a>,
    root_psm: Option<(&Cluster<'_>, &TypeTable)>,
    design_bodies: &[BodyId],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    let Some((_, types)) = root_psm else {
        return Ok(());
    };
    let Some((_, table_view)) = member.read_unaccounted(ctx, CLUSTER_TABLE_STREAM)? else {
        return Ok(());
    };
    let Some(entries) = cluster_entries(table_view.window()) else {
        return Ok(());
    };
    let Some(meta_cids) = entries
        .iter()
        .find(|(name, _)| name == METADATA_STREAM)
        .map(|(_, cids)| cids.as_slice())
    else {
        return Ok(());
    };
    let Some(meta_loaded) = load_cluster(ctx, member, METADATA_STREAM, meta_cids)? else {
        return Ok(());
    };
    let Some(meta_cluster) = Cluster::parse_many(meta_loaded.bytes.window(), &meta_loaded.maps)
    else {
        return Ok(());
    };
    let Some(schema) = parse_metadata(&meta_cluster, types) else {
        return Ok(());
    };
    meta_loaded.account_for(member);

    let mut extracted = Extracted::default();
    for target_name in [UNCLUSTERED_STREAM, REF_ATTR_STREAM, PHYS_ATTR_STREAM] {
        let Some(cids) = entries
            .iter()
            .find(|(name, _)| name == target_name)
            .map(|(_, cids)| cids.as_slice())
        else {
            continue;
        };
        let Some(loaded) = load_cluster(ctx, member, target_name, cids)? else {
            continue;
        };
        let Some(cluster) = Cluster::parse_many(loaded.bytes.window(), &loaded.maps) else {
            continue;
        };
        if parse_value_cluster(&cluster, types, &schema, target_name, &mut extracted) == Some(true)
        {
            loaded.account_for(member);
        }
    }
    apply_names(root_psm, &extracted, design_bodies, ir, losses);
    Ok(())
}

#[cfg(test)]
mod tests;
