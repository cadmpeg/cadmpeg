// SPDX-License-Identifier: Apache-2.0
//! Wrap the format-independent ASM B-rep graph with Fusion-derived links,
//! blob-scoped id qualification, and Design body-map selector resolution.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_asm::brep::attributes::attribute_key;
#[cfg(test)]
use cadmpeg_asm::brep::decode_with_purpose;
use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_asm::brep::{append_vec, decode_with_header, AsmBrep, DecodePurpose};
use cadmpeg_asm::ids::IdFormat;
use cadmpeg_asm::sab::Record;
use cadmpeg_core::collections::FirstStated;
use cadmpeg_core::decode::{bounded_len, u64_from_index};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::records::{
    recipes::CreationTimestamp,
    sketch_links::{PersistentDesignLink, PersistentSubentityTag, SketchCurveLink},
};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::BodyId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeSet, HashMap, HashSet};

pub(crate) mod graph_ops;

pub(crate) fn brep_identity_namespace(entry: &str) -> Option<&str> {
    entry.rsplit('/').next()?.strip_prefix("BREP.")
}

/// The ASM B-rep graph plus links derived from Fusion attribute records.
///
/// Kernel arenas form the top-level structural projection.
#[derive(Default, Serialize, Deserialize)]
pub(crate) struct Brep {
    /// The format-independent ASM graph.
    #[serde(flatten)]
    pub(crate) asm: AsmBrep,
    /// Typed sketch-curve provenance links.
    pub(crate) sketch_curve_links: Vec<SketchCurveLink>,
    /// Persistent design identifiers attached to solved entities.
    pub(crate) persistent_design_links: Vec<PersistentDesignLink>,
    /// Variable-width persistent tag groups attached to solved faces and edges.
    pub(crate) persistent_subentity_tags: Vec<PersistentSubentityTag>,
    /// Face tag groups of the bodies outside the current model that carry a
    /// name of a current face.
    #[serde(skip)]
    pub(crate) replaced_subentity_tags: Vec<PersistentSubentityTag>,
    /// Original authoring times attached to solved entities.
    pub(crate) creation_timestamps: Vec<CreationTimestamp>,
    /// Sketch-region bodies removed from keyless blobs.
    #[serde(skip)]
    pub(crate) sketch_region_bodies_omitted: crate::loss::named_records::NamedRecords,
    /// Basenames of the blobs whose Design body maps name their bodies by
    /// ordinal.
    #[serde(skip)]
    pub(crate) ordinal_blobs: BTreeSet<String>,
    /// Body-map selectors that name two bodies of their blob.
    #[serde(skip)]
    pub(crate) contested_selectors: crate::loss::named_records::NamedRecords,
    /// Framing diagnostics or unread-tail losses reported while reading the
    /// underlying ASM/ACIS stream.
    #[serde(skip)]
    pub(crate) framing_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
}

impl Brep {
    pub(crate) fn from_asm(asm: AsmBrep) -> Result<Self, CodecError> {
        let mut sketch_curve_links = Vec::new();
        let mut persistent_design_links = Vec::new();
        let mut persistent_subentity_tags = Vec::new();
        let mut creation_timestamps = Vec::new();
        let mut omitted = OmittedTagGroups::default();
        for attribute in &asm.attributes {
            if let Some(link) = sketch_curve_link(attribute) {
                sketch_curve_links.push(link);
            }
            let (groups, malformed) = body_link_groups(attribute)?;
            omitted.malformed.add(attribute, u64::from(malformed))?;
            persistent_design_links.extend(groups.into_iter().map(|group| group.link));
            collect_persistent_subentity_tags(
                attribute,
                &mut persistent_subentity_tags,
                &mut omitted,
            )?;
            if let Some(timestamp) = creation_timestamp(attribute) {
                creation_timestamps.push(timestamp);
            }
        }
        Ok(Self {
            asm,
            sketch_curve_links,
            persistent_design_links,
            persistent_subentity_tags,
            replaced_subentity_tags: Vec::new(),
            creation_timestamps,
            sketch_region_bodies_omitted: crate::loss::named_records::NamedRecords::default(),
            ordinal_blobs: BTreeSet::new(),
            contested_selectors: crate::loss::named_records::NamedRecords::default(),
            framing_losses: omitted.losses(),
        })
    }

    pub(crate) fn body_selectors(&self) -> HashMap<BodyId, u64> {
        let ordinal_mode = self
            .asm
            .body_native_keys
            .iter()
            .all(|body| body.asm_body_key.is_none());
        let mut selectors = HashMap::new();
        for body in &self.asm.body_native_keys {
            let selector = if ordinal_mode {
                Some(u64::from(body.body_ordinal))
            } else {
                body.asm_body_key
            };
            let Some(selector) = selector else {
                continue;
            };
            selectors.insert(body.body.clone(), selector);
        }
        selectors
    }

    /// The body that each selector names, and the selectors that name two
    /// bodies or a body that a lower selector names.
    pub(crate) fn body_selectors_for(
        &self,
        selectors: &HashSet<u64>,
        ordinals: bool,
    ) -> (HashMap<BodyId, u64>, BTreeSet<u64>) {
        let mut contested = BTreeSet::new();
        let mut resolved = HashMap::new();
        for selector in selectors.iter().copied().collect::<BTreeSet<_>>() {
            let keys = self.asm.body_native_keys.iter();
            let Some(found) = resolve_map_selector(keys, selector, ordinals) else {
                continue;
            };
            let body = found.value;
            if found.contested {
                contested.insert(selector);
            }
            if resolved.contains_key(body) {
                contested.insert(selector);
            } else {
                resolved.insert(body.clone(), selector);
            }
        }
        (resolved, contested)
    }

    pub(crate) fn append(&mut self, mut other: Self) {
        self.sketch_region_bodies_omitted
            .append(&other.sketch_region_bodies_omitted);
        self.ordinal_blobs.append(&mut other.ordinal_blobs);
        self.contested_selectors.append(&other.contested_selectors);
        self.framing_losses.append(&mut other.framing_losses);
        self.asm.append(other.asm);
        macro_rules! append_derived {
            ($($field:ident),+ $(,)?) => {
                $(append_vec(&mut self.$field, &mut other.$field);)+
            };
        }
        append_derived!(
            sketch_curve_links,
            persistent_design_links,
            persistent_subentity_tags,
            replaced_subentity_tags,
            creation_timestamps,
        );
    }
}

fn model_purpose(ctx: &cadmpeg_core::decode::DecodeContext<'_>) -> DecodePurpose {
    if ctx.wants_native("f3d") {
        DecodePurpose::Model
    } else {
        DecodePurpose::Neutral
    }
}

fn model_graph(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    asm: AsmBrep,
) -> Result<Brep, CodecError> {
    if ctx.wants_native("f3d") {
        return Brep::from_asm(asm);
    }
    let mut brep = Brep {
        asm,
        ..Brep::default()
    };
    if ctx.wants(cadmpeg_core::decode::Product::ModelingHistory) {
        let mut omitted = OmittedTagGroups::default();
        for attribute in &brep.asm.attributes {
            let (_, malformed) = body_link_groups(attribute)?;
            omitted.malformed.add(attribute, u64::from(malformed))?;
            collect_persistent_subentity_tags(
                attribute,
                &mut brep.persistent_subentity_tags,
                &mut omitted,
            )?;
        }
        brep.framing_losses.extend(omitted.losses());
    }
    Ok(brep)
}

pub(crate) fn decode_with_workers(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[Record],
    bytes: &[u8],
    stream: &str,
    format: IdFormat,
    workers: usize,
) -> Result<Brep, cadmpeg_core::CodecError> {
    model_graph(
        ctx,
        cadmpeg_asm::brep::decode_with_purpose_workers(
            ctx,
            records,
            bytes,
            stream,
            format,
            model_purpose(ctx),
            workers,
        )?,
    )
}

#[cfg(test)]
pub(crate) fn decode_state_as_model(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    header: &cadmpeg_asm::kernel_header::KernelHeader,
    carriers: &cadmpeg_asm::brep::carriers::StreamCarriers<'_>,
    stream: &str,
) -> Result<AsmBrep, CodecError> {
    let asm = cadmpeg_asm::brep::decode_model_with_carriers(
        ctx,
        records,
        bytes,
        Some(header),
        carriers,
        stream,
        cadmpeg_f3d_native::ids::ID_FORMAT,
    )?;
    check_links(&asm.attributes)?;
    Ok(asm)
}

pub(crate) fn decode_text(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    stream: &cadmpeg_asm::sat::TextStream,
    bytes: &[u8],
    entry: &str,
    format: IdFormat,
) -> Result<Brep, cadmpeg_core::CodecError> {
    model_graph(
        ctx,
        decode_with_header(
            ctx,
            &stream.records,
            bytes,
            Some(&stream.header.as_kernel_header()),
            entry,
            format,
            model_purpose(ctx),
        )?,
    )
}

#[cfg(test)]
pub(crate) fn decode_history_topology(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[Record],
    bytes: &[u8],
    format: IdFormat,
) -> Result<Brep, cadmpeg_core::CodecError> {
    Brep::from_asm(decode_with_purpose(
        ctx,
        records,
        bytes,
        "history",
        format,
        DecodePurpose::History,
    )?)
}

pub(crate) fn decode_history_with_subtypes(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[&Record],
    bytes: &[u8],
    header: Option<&cadmpeg_asm::kernel_header::KernelHeader>,
    subtypes: &cadmpeg_asm::nurbs::toks::SubtypeTable,
) -> Result<Brep, CodecError> {
    Brep::from_asm(cadmpeg_asm::brep::decode_history_with_header_and_subtypes(
        ctx,
        records,
        bytes,
        header,
        cadmpeg_f3d_native::ids::ID_FORMAT,
        subtypes,
    )?)
}

pub(crate) fn body_map_reads_ordinals(
    body_keys: &[BodyNativeKey],
    live: &HashSet<u64>,
    all: &BTreeSet<u64>,
) -> bool {
    let mut ordinals = BTreeSet::new();
    for key in body_keys {
        if !ordinals.insert(u64::from(key.body_ordinal)) {
            return false;
        }
    }
    if ordinals != *all
        || !u64::try_from(ordinals.len()).is_ok_and(|len| ordinals.iter().copied().eq(0..len))
    {
        return false;
    }
    let mut named = HashSet::new();
    let mut twice = false;
    for selector in live {
        match resolve_map_selector(body_keys.iter(), *selector, false) {
            Some(found) if !found.contested => twice |= !named.insert(found.value),
            _ => return false,
        }
    }
    twice
}

/// The body that a body-map selector names: by its ASM body key where the map
/// does not read ordinals and a body stores that key, else by its ordinal. The
/// first body stands where two answer.
pub(crate) fn resolve_map_selector<'a>(
    body_keys: impl Iterator<Item = &'a BodyNativeKey> + Clone,
    selector: u64,
    ordinals: bool,
) -> Option<FirstStated<&'a BodyId>> {
    let first = |bodies: &mut dyn Iterator<Item = &'a BodyNativeKey>| {
        let value = &bodies.next()?.body;
        let contested = bodies.next().is_some();
        Some(FirstStated { value, contested })
    };
    (!ordinals)
        .then(|| {
            let keyed = body_keys.clone();
            first(&mut keyed.filter(|body| body.asm_body_key == Some(selector)))
        })
        .flatten()
        .or_else(|| first(&mut body_keys.filter(|body| u64::from(body.body_ordinal) == selector)))
}

struct SketchLinkPayload {
    sketch_curve_id: i64,
    ref_b: u64,
    sense: i64,
    role: i64,
    closure: i64,
}

fn sketch_link_payload(values: &[Option<AttributeValue>]) -> Option<SketchLinkPayload> {
    let [Some(AttributeValue::Integer(1)), Some(AttributeValue::Integer(1)), Some(AttributeValue::Integer(form)), payload @ ..] =
        values
    else {
        return None;
    };
    match (*form, payload) {
        (3, [Some(AttributeValue::String(field))]) => {
            let mut fields = field.split_ascii_whitespace();
            let (
                Some(sketch_curve_id),
                Some(ref_b),
                Some(sense),
                Some("0"),
                Some(role),
                Some(closure),
                None,
            ) = (
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
                fields.next(),
            )
            else {
                return None;
            };
            Some(SketchLinkPayload {
                sketch_curve_id: sketch_curve_id.parse().ok()?,
                ref_b: ref_b.parse().ok()?,
                sense: sense.parse().ok()?,
                role: role.parse().ok()?,
                closure: closure.parse().ok()?,
            })
        }
        (
            2,
            [Some(AttributeValue::Integer(sketch_curve_id)), Some(AttributeValue::Integer(ref_b)), Some(AttributeValue::Integer(sense)), Some(AttributeValue::Integer(role)), Some(AttributeValue::Integer(closure)), Some(AttributeValue::Integer(0))],
        )
        | (
            0,
            [Some(AttributeValue::Integer(sketch_curve_id)), Some(AttributeValue::Integer(ref_b)), Some(AttributeValue::Integer(sense)), Some(AttributeValue::Integer(role)), Some(AttributeValue::Integer(closure))],
        ) => Some(SketchLinkPayload {
            sketch_curve_id: *sketch_curve_id,
            ref_b: u64::try_from(*ref_b).ok()?,
            sense: *sense,
            role: *role,
            closure: *closure,
        }),
        _ => None,
    }
}

fn attribute_family(attribute: &SourceAttribute, family: &str) -> Option<usize> {
    for (index, value) in attribute.values.iter().enumerate() {
        if let Some(AttributeValue::String(name)) = value {
            if name == family {
                return Some(index);
            }
        }
    }
    None
}

pub(crate) fn stores_sketch_curve_link(attribute: &SourceAttribute) -> bool {
    attribute_family(attribute, "sketch_attrib_def")
        .and_then(|family| family.checked_add(1))
        .and_then(|start| attribute.values.get(start..))
        .and_then(sketch_link_payload)
        .is_some()
}

/// Checks fatal link/tag overflows on `attributes`. Non-fatal malformed tag
/// groups are reported via `Brep::framing_losses` in `Brep::from_asm` and
/// `model_graph`.
pub(crate) fn check_links<'a>(
    attributes: impl IntoIterator<Item = &'a SourceAttribute>,
) -> Result<(), CodecError> {
    for attribute in attributes {
        body_link_groups(attribute)?;
        parse_persistent_subentity_tags(attribute)?;
    }
    Ok(())
}

fn sketch_curve_link(attribute: &SourceAttribute) -> Option<SketchCurveLink> {
    let family = attribute_family(attribute, "sketch_attrib_def")?;
    let payload = sketch_link_payload(attribute.values.get(family.checked_add(1)?..)?)?;
    Some(SketchCurveLink {
        id: format!("f3d:design:sketch-curve-link#{}", attribute_key(attribute)),
        target: attribute.target.entity.clone(),
        sketch_curve_id: payload.sketch_curve_id,
        ref_b: payload.ref_b,
        sense: cadmpeg_f3d_native::records::sketch_links::SketchLinkSense::try_from(payload.sense)
            .ok(),
        role: payload.role,
        closure: payload.closure,
    })
}

pub(crate) struct BodyLinkGroup {
    pub(crate) link: PersistentDesignLink,
    pub(crate) states_length: bool,
}

/// How many tag groups or attributes a B-rep omits, and the first attribute.
#[derive(Default)]
struct Omitted {
    count: u64,
    first: String,
}

impl Omitted {
    fn add(&mut self, attribute: &SourceAttribute, count: u64) -> Result<(), CodecError> {
        if self.count == 0 && count > 0 {
            self.first = attribute_key(attribute).to_string();
        }
        self.count = self
            .count
            .checked_add(count)
            .ok_or_else(|| CodecError::Malformed("F3D omitted tag group count overflows".into()))?;
        Ok(())
    }
}

#[derive(Default)]
struct OmittedTagGroups {
    /// Attributes whose payload does not read.
    malformed: Omitted,
    /// Face and edge groups with an empty token.
    unnamed: Omitted,
}

impl OmittedTagGroups {
    fn losses(&self) -> Vec<cadmpeg_ir::report::loss::LossNote> {
        use crate::loss::F3dLossCode::{
            PersistentSubentityTagUnnamed, PersistentSubentityTagUnreadable,
        };
        let Self { malformed, unnamed } = self;
        [
            (malformed, PersistentSubentityTagUnreadable, "attribute(s) have a malformed tag group payload, and their tags are omitted"),
            (unnamed, PersistentSubentityTagUnnamed, "tag group(s) have an empty token, and the Design references of these groups are omitted"),
        ]
        .into_iter()
        .filter(|(omitted, _, _)| omitted.count > 0)
        .map(|(omitted, code, reason)| {
            code.note(format!(
                "{} generic_tag_attrib_def {reason}. The first attribute is {}.",
                omitted.count, omitted.first
            ))
            .with_count(omitted.count)
        })
        .collect()
    }
}

/// The body groups of `attribute`, and whether its payload is malformed.
pub(crate) fn body_link_groups(
    attribute: &SourceAttribute,
) -> Result<(Vec<BodyLinkGroup>, bool), CodecError> {
    let AttributeTarget::Body(_) = &attribute.target.entity else {
        return Ok((Vec::new(), false));
    };
    let Some(GenericTagPayload {
        version,
        group_count,
        rest,
    }) = generic_tag_payload(attribute)
    else {
        return Ok((Vec::new(), false));
    };
    let Ok(group_count) = usize::try_from(group_count) else {
        return Ok((Vec::new(), true));
    };
    let group_width = match version {
        GenericTagVersion::V2 => 4,
        GenericTagVersion::V3 => 5,
    };
    if group_count.checked_mul(group_width) != Some(rest.len()) {
        return Ok((Vec::new(), true));
    }
    let mut groups = Vec::new();
    for values in rest.chunks_exact(group_width) {
        let (id_length, design_id, design_reference) = match values {
            [Some(AttributeValue::Integer(id_length)), Some(AttributeValue::String(design_id)), Some(AttributeValue::Integer(design_reference)), Some(AttributeValue::Integer(0))]
            | [Some(AttributeValue::Integer(id_length)), Some(AttributeValue::String(design_id)), Some(AttributeValue::Integer(design_reference)), Some(AttributeValue::Integer(0)), Some(AttributeValue::Integer(0))] => {
                (*id_length, design_id, *design_reference)
            }
            _ => return Ok((Vec::new(), true)),
        };
        let design_id_text = design_id.to_owned();
        let Ok(design_id) =
            cadmpeg_f3d_native::records::sketch_links::DesignPersistentIdText::try_from(
                design_id_text,
            )
        else {
            return Ok((Vec::new(), true));
        };
        let states_length = i64::try_from(design_id.as_str().len()).ok() == Some(id_length);
        let ordinal = u32::try_from(groups.len()).map_err(|_| {
            CodecError::Malformed("F3D persistent design link ordinal overflows".into())
        })?;
        let link = PersistentDesignLink {
            id: format!(
                "f3d:design:persistent-design-link#{}:{ordinal}",
                attribute_key(attribute)
            ),
            target: attribute.target.entity.clone(),
            design_id,
            design_reference,
            ordinal,
        };
        groups.push(BodyLinkGroup {
            link,
            states_length,
        });
    }
    Ok((groups, false))
}

fn collect_persistent_subentity_tags(
    attribute: &SourceAttribute,
    out: &mut Vec<PersistentSubentityTag>,
    omitted: &mut OmittedTagGroups,
) -> Result<(), CodecError> {
    match parse_persistent_subentity_tags(attribute)? {
        Some(read) => {
            out.extend(read.tags);
            omitted.unnamed.add(attribute, read.unnamed)?;
        }
        None => omitted.malformed.add(attribute, 1)?,
    }
    Ok(())
}

#[cfg(test)]
fn persistent_subentity_tags(
    attribute: &SourceAttribute,
) -> Result<Vec<PersistentSubentityTag>, CodecError> {
    Ok(parse_persistent_subentity_tags(attribute)?
        .map(|read| read.tags)
        .unwrap_or_default())
}

#[derive(Default)]
struct SubentityTags {
    tags: Vec<PersistentSubentityTag>,
    /// The number of groups with an empty token.
    unnamed: u64,
}

/// The face or edge groups of `attribute`, or `None` for a malformed payload.
fn parse_persistent_subentity_tags(
    attribute: &SourceAttribute,
) -> Result<Option<SubentityTags>, CodecError> {
    if !matches!(
        attribute.target.entity,
        AttributeTarget::Face(_) | AttributeTarget::Edge(_)
    ) {
        return Ok(Some(SubentityTags::default()));
    }
    let Some(GenericTagPayload {
        version,
        group_count,
        rest,
    }) = generic_tag_payload(attribute)
    else {
        return Ok(Some(SubentityTags::default()));
    };
    let Ok(group_count) = u64::try_from(group_count) else {
        return Ok(None);
    };
    let Some(group_count) = bounded_len(group_count, 4, rest.len()) else {
        return Ok(None);
    };
    let mut position: usize = 0;
    let mut groups = Vec::new();
    for ordinal in 0..group_count {
        let Some(reference_start) = position.checked_add(4) else {
            return Ok(None);
        };
        let Some(
            [Some(AttributeValue::Integer(selector)), Some(AttributeValue::String(token)), Some(AttributeValue::Integer(token_integer)), Some(AttributeValue::Integer(reference_count))],
        ) = rest.get(position..reference_start)
        else {
            return Ok(None);
        };
        let is_unnamed = token.is_empty() && *selector == 0;
        let token = cadmpeg_core::text::NonBlankString::new(token.to_owned());
        if token.is_none() && !is_unnamed {
            return Ok(None);
        }
        let Ok(token_integer) = u32::try_from(*token_integer) else {
            return Ok(None);
        };
        if *reference_count < 0 {
            return Ok(None);
        }
        let Ok(reference_count) = usize::try_from(*reference_count) else {
            return Ok(None);
        };
        let Some(reference_end) = reference_start.checked_add(reference_count) else {
            return Ok(None);
        };
        let Some(reference_values) = rest.get(reference_start..reference_end) else {
            return Ok(None);
        };
        let mut design_references = Vec::new();
        for value in reference_values {
            let Some(AttributeValue::Integer(value)) = value else {
                return Ok(None);
            };
            design_references.push(*value);
        }
        let discriminator = if matches!(version, GenericTagVersion::V3) {
            let Some(Some(AttributeValue::Integer(word))) = rest.get(reference_end) else {
                return Ok(None);
            };
            let Ok(word) = u32::try_from(*word) else {
                return Ok(None);
            };
            let Some(next_position) = reference_end.checked_add(1) else {
                return Ok(None);
            };
            position = next_position;
            word
        } else {
            position = reference_end;
            0
        };
        let Some(token) = token else {
            continue;
        };
        let ordinal = u32::try_from(ordinal).map_err(|_| {
            CodecError::Malformed("F3D persistent subentity ordinal overflows".into())
        })?;
        let group = PersistentSubentityTag {
            id: format!(
                "f3d:design:persistent-subentity-tag#{}:{ordinal}",
                attribute_key(attribute)
            ),
            target: attribute.target.entity.clone(),
            selector: *selector,
            token,
            token_integer,
            discriminator,
            design_references,
            ordinal,
        };
        groups.push(group);
    }
    if position != rest.len() {
        return Ok(None);
    }
    let Some(unnamed) = group_count.checked_sub(groups.len()) else {
        return Ok(None);
    };
    Ok(Some(SubentityTags {
        tags: groups,
        unnamed: u64_from_index(unnamed),
    }))
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GenericTagVersion {
    V2,
    V3,
}

struct GenericTagPayload<'a> {
    version: GenericTagVersion,
    group_count: i64,
    rest: &'a [Option<AttributeValue>],
}

fn generic_tag_payload(attribute: &SourceAttribute) -> Option<GenericTagPayload<'_>> {
    let family = attribute_family(attribute, "generic_tag_attrib_def")?;
    let values = attribute.values.get(family.checked_add(1)?..)?;
    let [Some(AttributeValue::Integer(left_version)), Some(AttributeValue::Integer(right_version)), Some(AttributeValue::Integer(-1)), Some(AttributeValue::String(marker)), Some(AttributeValue::Integer(group_count)), rest @ ..] =
        values
    else {
        return None;
    };

    if left_version != right_version || marker != "generic_tag_attrib_def " {
        return None;
    }
    let version = match *left_version {
        2 => GenericTagVersion::V2,
        3 => GenericTagVersion::V3,
        _ => return None,
    };
    Some(GenericTagPayload {
        version,
        group_count: *group_count,
        rest,
    })
}

/// The Design record index of the pick that a tracking attribute stores.
pub(crate) fn tracked_pick(attribute: &SourceAttribute) -> Option<u32> {
    let family = attribute_family(attribute, "FPM_tracked_attrib_def")?;
    let [Some(AttributeValue::Integer(1)), Some(AttributeValue::Integer(record))] =
        attribute.values.get(family.checked_add(1)?..)?
    else {
        return None;
    };
    u32::try_from(*record).ok()
}

fn creation_timestamp(attribute: &SourceAttribute) -> Option<CreationTimestamp> {
    let family = attribute_family(attribute, "Timestamp_attrib_def")?;
    let marker = attribute.values.get(family.checked_add(1)?)?;
    if !matches!(marker, Some(AttributeValue::Integer(1))) {
        return None;
    }
    let Some(Some(AttributeValue::Float(unix_microseconds))) = family
        .checked_add(2)
        .and_then(|idx| attribute.values.get(idx))
    else {
        return None;
    };
    let record_index = attribute_key(attribute).parse().ok()?;
    Some(CreationTimestamp {
        id: format!("f3d:design:creation-timestamp#{}", attribute_key(attribute)),
        target: attribute.target.entity.clone(),
        record_index,
        unix_microseconds: *unix_microseconds,
    })
}

#[cfg(test)]
mod tests;
