// SPDX-License-Identifier: Apache-2.0
//! Wrap the format-independent ASM B-rep graph with Fusion-derived links,
//! blob-scoped id qualification, and Design body-map selector resolution.

use crate::records::{
    recipes::CreationTimestamp,
    sketch_links::{PersistentDesignLink, PersistentSubentityTag, SketchCurveLink},
};
use cadmpeg_asm::brep::attributes::attribute_key;
use cadmpeg_asm::brep::records::BodyNativeKey;
use cadmpeg_asm::brep::{decode_with_header, decode_with_purpose, AsmBrep, DecodePurpose};
use cadmpeg_asm::ids::IdFormat;
use cadmpeg_asm::sab::Record;
use cadmpeg_core::decode::bounded_len;
use cadmpeg_core::CodecError;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::ids::BodyId;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};

pub(crate) mod graph_ops;

pub(crate) fn brep_identity_namespace(entry: &str) -> Option<&str> {
    entry.rsplit('/').next()?.strip_prefix("BREP.")
}

fn merge_brep_counts(target: &mut BTreeMap<String, usize>, source: BTreeMap<String, usize>) {
    for (kind, count) in source {
        *target.entry(kind).or_default() += count;
    }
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
    /// Original authoring times attached to solved entities.
    pub(crate) creation_timestamps: Vec<CreationTimestamp>,
    /// Sketch-region bodies removed from keyless blobs.
    #[serde(skip)]
    pub(crate) sketch_region_bodies_omitted: usize,
    /// Design body maps whose selectors name this graph's bodies by ordinal.
    #[serde(skip)]
    pub(crate) ordinal_body_maps: usize,
}

impl Brep {
    /// Wrap a decoded ASM graph and derive the Fusion attribute links.
    pub(crate) fn from_asm(asm: AsmBrep) -> Result<Self, CodecError> {
        let mut sketch_curve_links = Vec::new();
        let mut persistent_design_links = Vec::new();
        let mut persistent_subentity_tags = Vec::new();
        let mut creation_timestamps = Vec::new();
        for attribute in &asm.attributes {
            if let Some(link) = sketch_curve_link(attribute) {
                sketch_curve_links.push(link);
            }
            for link in self::persistent_design_links(attribute)? {
                persistent_design_links.push(link);
            }
            for tag in self::persistent_subentity_tags(attribute)? {
                persistent_subentity_tags.push(tag);
            }
            if let Some(timestamp) = creation_timestamp(attribute) {
                creation_timestamps.push(timestamp);
            }
        }
        Ok(Self {
            asm,
            sketch_curve_links,
            persistent_design_links,
            persistent_subentity_tags,
            creation_timestamps,
            sketch_region_bodies_omitted: 0,
            ordinal_body_maps: 0,
        })
    }

    /// Map solved bodies to the selector used by this blob's Design body map.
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

    /// Resolve the Design selectors present for this blob. An exact native
    /// body key has precedence. A selector absent from the native-key domain
    /// selects the body with the same zero-based ordinal. A blob whose body
    /// map reads as ordinals resolves each selector by ordinal alone.
    pub(crate) fn body_selectors_for(
        &self,
        selectors: &HashSet<u64>,
    ) -> Result<HashMap<BodyId, u64>, cadmpeg_core::CodecError> {
        let mut ordered: Vec<u64> = selectors.iter().copied().collect();
        ordered.sort_unstable();
        let mut resolved = HashMap::new();
        for selector in ordered {
            let Some(body) = resolve_map_selector(
                self.asm.body_native_keys.iter(),
                selector,
                self.ordinal_body_maps != 0,
            )?
            else {
                continue;
            };
            if let Some(previous) = resolved.insert(body.clone(), selector) {
                return Err(cadmpeg_core::CodecError::malformed(format_args!(
                    "F3D body {} is selected by both {previous} and {selector}",
                    body.as_str()
                )));
            }
        }
        Ok(resolved)
    }

    /// Append a disjoint, already-qualified BREP graph.
    pub(crate) fn append(&mut self, other: Self) {
        self.sketch_region_bodies_omitted += other.sketch_region_bodies_omitted;
        self.ordinal_body_maps += other.ordinal_body_maps;
        let mut asm = other.asm;
        macro_rules! append_vecs {
            ($($field:ident),+ $(,)?) => {
                $(append_vec(&mut self.asm.$field, &mut asm.$field);)+
            };
        }
        append_vecs!(
            bodies,
            regions,
            shells,
            faces,
            loops,
            coedges,
            edges,
            vertices,
            points,
            surfaces,
            curves,
            pcurves,
            procedural_surfaces,
            procedural_curves,
            edge_continuities,
            edge_ownerships,
            vertex_ownerships,
            face_sidedness,
            face_native_keys,
            tolerant_coedge_parameters,
            tolerant_edge_tails,
            tolerant_vertex_tails,
            mesh_surface_sentinels,
            transform_hints,
            body_native_keys,
            wire_topologies,
            attributes,
            unknowns,
            annotation_records,
            unbounded_faces,
            undecoded_procedural_curve_edges,
            approximated_procedural_curve_edges,
        );
        self.asm.stats.mesh_surface_faces += asm.stats.mesh_surface_faces;
        self.asm.stats.nurbs_surfaces += asm.stats.nurbs_surfaces;
        self.asm.stats.nurbs_curves += asm.stats.nurbs_curves;
        self.asm.stats.partial_procedural_supports += asm.stats.partial_procedural_supports;
        self.asm.stats.helix_axes_assumed += asm.stats.helix_axes_assumed;
        macro_rules! merge_count_maps {
            ($($field:ident),+ $(,)?) => {
                $(merge_brep_counts(&mut self.asm.stats.$field, std::mem::take(&mut asm.stats.$field));)+
            };
        }
        merge_count_maps!(
            missing_face_surface_kinds,
            unknown_surface_kinds,
            procedural_curve_kinds,
            undecoded_pcurve_kinds,
            other_record_kinds,
        );
        let mut other = Self { asm, ..other };
        macro_rules! append_derived {
            ($($field:ident),+ $(,)?) => {
                $(append_vec(&mut self.$field, &mut other.$field);)+
            };
        }
        append_derived!(
            sketch_curve_links,
            persistent_design_links,
            persistent_subentity_tags,
            creation_timestamps,
        );
    }
}

/// Moves the elements of `from` to the end of `to`, without a copy where
/// `to` is empty.
fn append_vec<T>(to: &mut Vec<T>, from: &mut Vec<T>) {
    if to.is_empty() {
        std::mem::swap(to, from);
    } else {
        to.append(from);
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
        for attribute in &brep.asm.attributes {
            brep.persistent_subentity_tags
                .extend(persistent_subentity_tags(attribute)?);
        }
    }
    Ok(brep)
}

/// Decode a framed active slice into the IR B-rep graph.
///
/// `stream` names the source ZIP entry for provenance. Ids are minted as
/// `<format>:brep:entity#<record-index>`, unique across the `RecordTable`.
pub(crate) fn decode(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[Record],
    bytes: &[u8],
    stream: &str,
    format: IdFormat,
) -> Result<Brep, cadmpeg_core::CodecError> {
    model_graph(
        ctx,
        decode_with_purpose(ctx, records, bytes, stream, format, model_purpose(ctx))?,
    )
}

/// Decode the record table of one stored history state of the ASM stream
/// `stream` into its ASM graph, as the model is decoded, with the
/// `carriers` that the stream's states share. Fails where
/// [`Brep::from_asm`] fails on the graph.
pub(crate) fn decode_state(
    ctx: &cadmpeg_core::decode::DecodeContext<'_>,
    records: &[impl AsRef<Record>],
    bytes: &[u8],
    header: &cadmpeg_asm::kernel_header::KernelHeader,
    carriers: &cadmpeg_asm::brep::carriers::StreamCarriers<'_>,
    stream: &str,
) -> Result<AsmBrep, CodecError> {
    let asm = cadmpeg_asm::brep::decode_with_carriers(
        ctx,
        records,
        bytes,
        Some(header),
        carriers,
        stream,
        crate::ids::ID_FORMAT,
    )?;
    check_links(&asm.attributes)?;
    Ok(asm)
}

/// [`decode_state`] as the model decode builds the graph.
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
        crate::ids::ID_FORMAT,
    )?;
    check_links(&asm.attributes)?;
    Ok(asm)
}

/// Decode a parsed text stream ([`cadmpeg_asm::sat`]) into the IR B-rep graph.
///
/// The text parser already typed the records and converted lengths into the
/// binary centimetre convention, so the shared decode path runs unchanged.
/// The header comes from the stream's ASCII header lines rather than a binary
/// header parse of `bytes`.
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

/// Decode the topology, bounded curve caches, analytic measurements, and exact
/// cacheless helix constructions used to bind ASM history. Free-form surface
/// shapes remain unmaterialized.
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

/// Decode a History subset against the complete state's subtype table.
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
        crate::ids::ID_FORMAT,
        subtypes,
    )?)
}

/// Whether the selectors of a blob's Design body maps name its bodies by
/// ordinal: the key-first reading names one body twice, and the selectors are
/// exactly the zero-based ordinals of the blob's bodies.
pub(crate) fn body_map_reads_ordinals<'a>(
    body_keys: impl Iterator<Item = &'a BodyNativeKey> + Clone,
    selectors: &BTreeSet<u64>,
) -> Result<bool, CodecError> {
    let mut named = HashSet::new();
    let mut twice = false;
    for selector in selectors {
        if let Some(body) = resolve_body_selector(body_keys.clone(), *selector)? {
            twice |= !named.insert(body);
        }
    }
    if !twice {
        return Ok(false);
    }
    let mut ordinals = BTreeSet::new();
    for key in body_keys {
        if !ordinals.insert(u64::from(key.body_ordinal)) {
            return Ok(false);
        }
    }
    Ok(ordinals == *selectors
        && u64::try_from(ordinals.len()).is_ok_and(|len| ordinals.iter().copied().eq(0..len)))
}

/// Resolve one Design body selector of a body map that reads either key first
/// or, when `ordinals`, by zero-based body ordinal alone.
pub(crate) fn resolve_map_selector<'a>(
    body_keys: impl Iterator<Item = &'a BodyNativeKey> + Clone,
    selector: u64,
    ordinals: bool,
) -> Result<Option<&'a BodyId>, CodecError> {
    if !ordinals {
        return resolve_body_selector(body_keys, selector);
    }
    let mut matched = None;
    for body in body_keys {
        if u64::from(body.body_ordinal) == selector {
            if matched.is_some() {
                return Err(CodecError::malformed(format_args!(
                    "F3D body selector {selector} matches multiple body ordinals"
                )));
            }
            matched = Some(&body.body);
        }
    }
    Ok(matched)
}

/// The ids of the history-only Design body bindings whose blob's body maps in
/// their Design stream read their selectors as ordinals.
pub(crate) fn ordinal_history_only_bindings(
    bindings: &[crate::records::bodies::DesignBodyBinding],
    body_keys: &[BodyNativeKey],
) -> Result<HashSet<String>, CodecError> {
    let mut selectors = BTreeMap::<(&str, &str), BTreeSet<u64>>::new();
    for binding in bindings {
        selectors
            .entry((binding.stream(), binding.blob_name()))
            .or_default()
            .insert(binding.asm_body_key);
    }
    let mut decided = HashMap::new();
    let mut ordinal = HashSet::new();
    for binding in bindings.iter().filter(|binding| binding.history_only) {
        let map = (binding.stream(), binding.blob_name());
        let reads_ordinals = if let Some(reads_ordinals) = decided.get(&map) {
            *reads_ordinals
        } else {
            let keys = body_keys.iter().filter(|key| {
                crate::ids::same_native_occurrence(key.source_namespace.as_str(), binding.id())
                    && key.source_brep.as_deref() == Some(binding.blob_name())
            });
            let reads_ordinals = match body_map_reads_ordinals(keys, &selectors[&map]) {
                Ok(reads_ordinals) => reads_ordinals,
                Err(error @ CodecError::ResourceLimit(_)) => return Err(error),
                Err(_) => false,
            };
            decided.insert(map, reads_ordinals);
            reads_ordinals
        };
        if reads_ordinals {
            ordinal.insert(binding.id().clone());
        }
    }
    Ok(ordinal)
}

/// Resolve one Design body selector within one BREP blob. Exact native keys
/// take precedence; an absent key falls back to the zero-based body ordinal.
pub(crate) fn resolve_body_selector<'a>(
    body_keys: impl Iterator<Item = &'a BodyNativeKey> + Clone,
    selector: u64,
) -> Result<Option<&'a BodyId>, cadmpeg_core::CodecError> {
    let mut direct = None;
    for body in body_keys.clone() {
        if body.asm_body_key == Some(selector) {
            if direct.is_some() {
                return Err(CodecError::malformed(format_args!(
                    "F3D body selector {selector} matches multiple native body keys"
                )));
            }
            direct = Some(&body.body);
        }
    }
    if direct.is_some() {
        return Ok(direct);
    }
    let Ok(ordinal) = u32::try_from(selector) else {
        return Ok(None);
    };
    let mut matched = None;
    for body in body_keys {
        if body.body_ordinal == ordinal {
            if matched.is_some() {
                return Err(CodecError::malformed(format_args!(
                    "F3D body selector {selector} matches multiple body ordinals"
                )));
            }
            matched = Some(&body.body);
        }
    }
    Ok(matched)
}

/// The five members every `sketch_attrib_def` payload form writes.
struct SketchLinkPayload {
    sketch_curve_id: i64,
    ref_b: u64,
    sense: i64,
    role: i64,
    closure: i64,
}

/// Read the payload following a `sketch_attrib_def` family name.
///
/// The three header integers are `1`, `1`, and a form selector. Form `3` writes
/// the members as one tagged ASCII field with a `0` between the sense and the
/// role, form `2` as six integers with a trailing `0`, and form `0` as the five
/// members alone. All three write the same five members in the same order, so
/// each yields one link.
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
            // `ref_b` reaches the full unsigned 64-bit range, so it is read
            // unsigned; every other member is signed.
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

/// Locate a Fusion family marker under the caller's scan and comparison allowance.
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

/// Whether `attribute` stores the sketch-curve link that
/// [`Brep::from_asm`] derives from it.
fn stores_sketch_curve_link(attribute: &SourceAttribute) -> bool {
    attribute_family(attribute, "sketch_attrib_def")
        .and_then(|family| sketch_link_payload(&attribute.values[family + 1..]))
        .is_some()
}

/// Fails where [`Brep::from_asm`] fails on a graph that holds
/// `attributes`.
pub(crate) fn check_links<'a>(
    attributes: impl IntoIterator<Item = &'a SourceAttribute>,
) -> Result<(), CodecError> {
    for attribute in attributes {
        persistent_design_links(attribute)?;
        persistent_subentity_tags(attribute)?;
    }
    Ok(())
}

fn sketch_curve_link(attribute: &SourceAttribute) -> Option<SketchCurveLink> {
    let family = attribute_family(attribute, "sketch_attrib_def")?;
    let payload = sketch_link_payload(&attribute.values[family + 1..])?;
    Some(SketchCurveLink {
        id: format!("f3d:design:sketch-curve-link#{}", attribute_key(attribute)),
        target: attribute.target.entity.clone(),
        sketch_curve_id: payload.sketch_curve_id,
        ref_b: payload.ref_b,
        sense: crate::records::sketch_links::SketchLinkSense::try_from(payload.sense).ok(),
        role: payload.role,
        closure: payload.closure,
    })
}

pub(crate) fn persistent_design_links(
    attribute: &SourceAttribute,
) -> Result<Vec<PersistentDesignLink>, CodecError> {
    let AttributeTarget::Body(_) = &attribute.target.entity else {
        return Ok(Vec::new());
    };
    let Some(GenericTagPayload {
        version,
        group_count,
        rest,
    }) = generic_tag_payload(attribute)
    else {
        return Ok(Vec::new());
    };
    let group_width = match version {
        GenericTagVersion::V2 => 4,
        GenericTagVersion::V3 => 5,
    };
    if group_count.checked_mul(group_width) != Some(rest.len()) {
        return Ok(Vec::new());
    }
    let mut links = Vec::new();
    for values in rest.chunks_exact(group_width) {
        let (entity_kind, design_id, design_reference) = match values {
            [Some(AttributeValue::Integer(entity_kind)), Some(AttributeValue::String(design_id)), Some(AttributeValue::Integer(design_reference)), Some(AttributeValue::Integer(0))]
            | [Some(AttributeValue::Integer(entity_kind)), Some(AttributeValue::String(design_id)), Some(AttributeValue::Integer(design_reference)), Some(AttributeValue::Integer(0)), Some(AttributeValue::Integer(0))] => {
                (*entity_kind, design_id, *design_reference)
            }
            _ => return Ok(Vec::new()),
        };
        let design_id_text = design_id.to_owned();
        let Ok(design_id) =
            crate::records::sketch_links::DesignPersistentIdText::try_from(design_id_text)
        else {
            return Ok(Vec::new());
        };
        if entity_kind != 3 {
            continue;
        }
        let ordinal = u32::try_from(links.len()).map_err(|_| {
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
        links.push(link);
    }
    Ok(links)
}

fn persistent_subentity_tags(
    attribute: &SourceAttribute,
) -> Result<Vec<PersistentSubentityTag>, CodecError> {
    if !matches!(
        attribute.target.entity,
        AttributeTarget::Face(_) | AttributeTarget::Edge(_)
    ) {
        return Ok(Vec::new());
    }
    let Some(GenericTagPayload {
        version,
        group_count,
        rest,
    }) = generic_tag_payload(attribute)
    else {
        return Ok(Vec::new());
    };
    // Each group consumes at least four leading attribute values from `rest`.
    let Ok(group_count) = u64::try_from(group_count) else {
        return Ok(Vec::new());
    };
    let Some(group_count) = bounded_len(group_count, 4, rest.len()) else {
        return Ok(Vec::new());
    };
    let mut position: usize = 0;
    let mut groups = Vec::new();
    for ordinal in 0..group_count {
        let Some(
            [Some(AttributeValue::Integer(selector)), Some(AttributeValue::String(token)), Some(AttributeValue::Integer(token_integer)), Some(AttributeValue::Integer(reference_count))],
        ) = rest.get(position..position + 4)
        else {
            return Ok(Vec::new());
        };
        let Some(token) = cadmpeg_core::text::NonBlankString::new(token.to_owned()) else {
            return Ok(Vec::new());
        };
        let Ok(token_integer) = u32::try_from(*token_integer) else {
            return Ok(Vec::new());
        };
        if *reference_count < 0 {
            return Ok(Vec::new());
        }
        let Ok(reference_count) = usize::try_from(*reference_count) else {
            return Ok(Vec::new());
        };
        let reference_start = position + 4;
        let Some(reference_end) = reference_start.checked_add(reference_count) else {
            return Ok(Vec::new());
        };
        let Some(reference_values) = rest.get(reference_start..reference_end) else {
            return Ok(Vec::new());
        };
        let mut design_references = Vec::new();
        for value in reference_values {
            let Some(AttributeValue::Integer(value)) = value else {
                return Ok(Vec::new());
            };
            design_references.push(*value);
        }
        if matches!(version, GenericTagVersion::V3) {
            if !matches!(
                rest.get(reference_end),
                Some(Some(AttributeValue::Integer(0)))
            ) {
                return Ok(Vec::new());
            }
            position = reference_end + 1;
        } else {
            position = reference_end;
        }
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
            design_references,
            ordinal,
        };
        groups.push(group);
    }
    if position != rest.len() {
        return Ok(Vec::new());
    }
    Ok(groups)
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum GenericTagVersion {
    V2,
    V3,
}

/// Generic-tag fields after the equal supported envelope versions are checked.
struct GenericTagPayload<'a> {
    version: GenericTagVersion,
    group_count: usize,
    rest: &'a [Option<AttributeValue>],
}

/// Return the common generic-tag version, group count, and payload.
///
/// The two leading integers are an equal envelope version. Versions two and
/// three select distinct, bounded group envelopes; a mixed or unsupported
/// pair is not a generic-tag envelope.
fn generic_tag_payload(attribute: &SourceAttribute) -> Option<GenericTagPayload<'_>> {
    let family = attribute_family(attribute, "generic_tag_attrib_def")?;
    let values = attribute.values.get(family + 1..)?;
    let [Some(AttributeValue::Integer(left_version)), Some(AttributeValue::Integer(right_version)), Some(AttributeValue::Integer(-1)), Some(AttributeValue::String(marker)), Some(AttributeValue::Integer(group_count)), rest @ ..] =
        values
    else {
        return None;
    };

    if left_version != right_version || marker != "generic_tag_attrib_def " || *group_count < 0 {
        return None;
    }
    let version = match *left_version {
        2 => GenericTagVersion::V2,
        3 => GenericTagVersion::V3,
        _ => return None,
    };
    let Ok(group_count) = usize::try_from(*group_count) else {
        return None;
    };
    Some(GenericTagPayload {
        version,
        group_count,
        rest,
    })
}

fn creation_timestamp(attribute: &SourceAttribute) -> Option<CreationTimestamp> {
    let family = attribute_family(attribute, "Timestamp_attrib_def")?;
    let marker = attribute.values.get(family + 1)?;
    if !matches!(marker, Some(AttributeValue::Integer(1))) {
        return None;
    }
    let Some(Some(AttributeValue::Float(unix_microseconds))) = attribute.values.get(family + 2)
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
