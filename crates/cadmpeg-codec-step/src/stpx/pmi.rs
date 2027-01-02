// SPDX-License-Identifier: Apache-2.0
//! Semantic PMI decoder for AP242 Domain Model XML (ISO/TS 10303-4442).
//!
//! Decodes `DiameterSize`, `PositionTolerance`, `Datum` / `DatumFeature`, and
//! `DatumSystem` (preserving exact primary/secondary/tertiary datum
//! precedence order), resolving cross-file shape/anchor/entity targets into
//! linked Part 21 members opened from the same package archive.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]

use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::num::NonZeroU32;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{FaceId, IdentityKey, PmiId, ProductDefinitionId, SurfaceId};
use cadmpeg_ir::pmi::modifiers::{DatumModifier, ToleranceModifier};
use cadmpeg_ir::pmi::stated::StatedTolerance;
use cadmpeg_ir::pmi::zones::{ToleranceZone, ToleranceZoneForm};
use cadmpeg_ir::pmi::{
    DatumReference, DimensionModifier, GeometricToleranceKind, PmiAnnotation, PmiDefinition,
    PmiDimension, PmiDimensionKind, PmiMagnitude, PmiQuantity, PmiTarget, PmiValue,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use roxmltree::Node;

use super::{xml, Package, XmlIndex};
use crate::archive;
use crate::ids::{self, key_word, kind};
use crate::loss::StepLossCode;
use crate::parse::{Exchange, Value};
use crate::pmi_words;

/// Root element names under `AP242DataContainer` recognized by this semantic
/// PMI decoder. Unsupported subtypes carried under generic wrapper elements
/// (`Dimension`, `DimensionalSize`, `GeometricTolerance`) still emit
/// `step/decode.opaque-record-preserved`.
pub(super) const SUPPORTED_PMI_ROOTS: &[&str] = &[
    "Datum",
    "DatumFeature",
    "DatumReference",
    "DatumReferenceFrame",
    "DatumSystem",
    "Datums",
    "DatumSystems",
    "DiameterSize",
    "Dimension",
    "DimensionalSize",
    "DimensionalTolerances",
    "ExternalElementReference",
    "ExternalReference",
    "GdtElements",
    "GeometricDimension",
    "GeometricTolerance",
    "GeometricTolerances",
    "PositionTolerance",
    "ShapeElement",
    "ShapeElements",
    "ToleranceZone",
    "ToleranceZoneDefinition",
];

/// Lightweight target hints extracted from a parsed Part 21 member before its
/// `Exchange` is consumed by `crate::reader::decode_exchange`.
#[derive(Default)]
pub(super) struct Part21MemberHints {
    anchors: HashMap<String, u64>,
    face_names: HashMap<String, Vec<u64>>,
}

impl Part21MemberHints {
    pub(super) fn from_exchange(exchange: &Exchange) -> Self {
        let mut anchors = HashMap::new();
        for anchor in exchange.anchors() {
            if let Value::Reference(entity_id) = anchor.value {
                let name = anchor.name.trim();
                if !name.is_empty() {
                    anchors.insert(name.to_owned(), entity_id);
                }
            }
        }
        let mut face_names: HashMap<String, Vec<u64>> = HashMap::new();
        for (entity_id, record) in exchange.entities_any(&["ADVANCED_FACE", "FACE_SURFACE"]) {
            if let Some(Value::String(raw)) = record.partials.first().parameters.first() {
                if let Ok(decoded) = exchange.decode_string(raw) {
                    let trimmed = decoded.trim();
                    if !trimmed.is_empty() {
                        face_names
                            .entry(trimmed.to_owned())
                            .or_default()
                            .push(entity_id);
                    }
                }
            }
        }
        Self {
            anchors,
            face_names,
        }
    }
}

/// Target lookup table for one resolved, rescoped Part 21 archive member.
pub(super) struct Part21TargetIndex {
    entry_name: String,
    view_def_id: ProductDefinitionId,
    entity_to_faces: HashMap<u64, Vec<FaceId>>,
    surface_to_id: HashMap<u64, SurfaceId>,
    anchors: HashMap<String, u64>,
    face_names: HashMap<String, Vec<u64>>,
}

/// Result of matching a target token within one Part 21 member (or across members).
enum TokenMatch {
    /// Uniquely matched target.
    Unique(PmiTarget),
    /// No matching entity, anchor, or face name.
    NotFound(String),
    /// Multiple matching faces or entities (must never be discarded as absent).
    Ambiguous(String),
}

impl Part21TargetIndex {
    pub(super) fn build(
        entry_name: String,
        view_def_id: ProductDefinitionId,
        hints: Part21MemberHints,
        ir: &CadIr,
    ) -> Self {
        let mut entity_to_faces: HashMap<u64, Vec<FaceId>> = HashMap::new();
        for face in &ir.geometry.faces {
            if let Some(entity_id) = trailing_step_entity_id(face.id.as_str(), "face#") {
                entity_to_faces
                    .entry(entity_id)
                    .or_default()
                    .push(face.id.clone());
            }
        }
        let mut surface_to_id: HashMap<u64, SurfaceId> = HashMap::new();
        for surface in &ir.geometry.surfaces {
            if let Some(entity_id) = trailing_step_entity_id(surface.id.as_str(), "surface#") {
                surface_to_id
                    .entry(entity_id)
                    .or_insert_with(|| surface.id.clone());
            }
        }
        Self {
            entry_name,
            view_def_id,
            entity_to_faces,
            surface_to_id,
            anchors: hints.anchors,
            face_names: hints.face_names,
        }
    }

    fn resolve_entity_id(&self, entity_id: u64) -> TokenMatch {
        if let Some(faces) = self.entity_to_faces.get(&entity_id) {
            return match faces.as_slice() {
                [sole] => TokenMatch::Unique(PmiTarget::Face { face: sole.clone() }),
                [] => TokenMatch::NotFound(format!(
                    "entity #{entity_id} in '{}' has no decoded face",
                    self.entry_name
                )),
                many => TokenMatch::Ambiguous(format!(
                    "entity #{entity_id} in '{}' maps ambiguously to {} decoded faces",
                    self.entry_name,
                    many.len()
                )),
            };
        }
        if let Some(surface) = self.surface_to_id.get(&entity_id) {
            return TokenMatch::Unique(PmiTarget::Surface {
                surface: surface.clone(),
            });
        }
        TokenMatch::NotFound(format!(
            "entity #{entity_id} in '{}' does not identify a decoded face or surface",
            self.entry_name
        ))
    }

    fn resolve_token(&self, raw_token: &str) -> TokenMatch {
        let token = raw_token.trim();
        if token.is_empty() {
            return TokenMatch::Unique(PmiTarget::Product {
                product: self.view_def_id.clone(),
            });
        }
        if let Some(after_hash) = token.strip_prefix('#') {
            if let Ok(entity_id) = after_hash.parse::<u64>() {
                return self.resolve_entity_id(entity_id);
            }
            if let Some(&entity_id) = self
                .anchors
                .get(token)
                .or_else(|| self.anchors.get(after_hash))
            {
                return self.resolve_entity_id(entity_id);
            }
            return TokenMatch::NotFound(format!(
                "entity/anchor '{token}' was not found in '{}'",
                self.entry_name
            ));
        }
        if let Some(&entity_id) = self.anchors.get(token) {
            return self.resolve_entity_id(entity_id);
        }
        if let Some(ids) = self.face_names.get(token) {
            return match ids.as_slice() {
                [sole] => self.resolve_entity_id(*sole),
                [] => TokenMatch::NotFound(format!(
                    "face name '{token}' in '{}' has no matching face",
                    self.entry_name
                )),
                many => TokenMatch::Ambiguous(format!(
                    "face name '{token}' in '{}' matches {} faces ambiguously",
                    self.entry_name,
                    many.len()
                )),
            };
        }
        if token.bytes().all(|b| b.is_ascii_digit()) {
            if let Ok(entity_id) = token.parse::<u64>() {
                return self.resolve_entity_id(entity_id);
            }
        }
        TokenMatch::NotFound(format!(
            "target token '{token}' was not found in '{}'",
            self.entry_name
        ))
    }
}

/// Extracts the leading numeric STEP entity label after `marker` (e.g. `"face#"`).
fn trailing_step_entity_id(id: &str, marker: &str) -> Option<u64> {
    let (_, after) = id.rsplit_once(marker)?;
    let digits_len = after.bytes().take_while(u8::is_ascii_digit).count();
    if digits_len == 0 {
        return None;
    }
    after[..digits_len].parse::<u64>().ok()
}

/// Registry of all resolved Part 21 archive members for cross-file PMI binding.
#[derive(Default)]
pub(super) struct Part21TargetRegistry {
    by_entry: BTreeMap<String, Part21TargetIndex>,
    entry_by_view_def: HashMap<ProductDefinitionId, String>,
}

impl Part21TargetRegistry {
    pub(super) fn insert(&mut self, index: Part21TargetIndex) {
        let entry = index.entry_name.clone();
        self.entry_by_view_def
            .insert(index.view_def_id.clone(), entry.clone());
        self.by_entry.insert(entry, index);
    }

    fn get_by_entry(&self, entry: &str) -> Option<&Part21TargetIndex> {
        self.by_entry.get(entry)
    }

    fn get_by_view_def(&self, def_id: &ProductDefinitionId) -> Option<&Part21TargetIndex> {
        let entry = self.entry_by_view_def.get(def_id)?;
        self.by_entry.get(entry)
    }

    /// Searches all resolved members deterministically in entry-name order,
    /// propagating per-member ambiguity so an ambiguous match in one member
    /// can never be discarded in favor of a unique match in another.
    fn resolve_token_across_members(&self, token: &str) -> TokenMatch {
        let mut sole: Option<PmiTarget> = None;
        let mut matched_members: Vec<&str> = Vec::new();
        let mut ambiguous_reasons: Vec<String> = Vec::new();

        for (entry, entry_index) in &self.by_entry {
            match entry_index.resolve_token(token) {
                TokenMatch::Unique(target) => {
                    matched_members.push(entry.as_str());
                    if sole.is_none() {
                        sole = Some(target);
                    }
                }
                TokenMatch::Ambiguous(reason) => {
                    ambiguous_reasons.push(reason);
                }
                TokenMatch::NotFound(_) => {}
            }
        }

        if !ambiguous_reasons.is_empty() {
            return TokenMatch::Ambiguous(ambiguous_reasons.join("; "));
        }
        match (matched_members.len(), sole) {
            (1, Some(target)) => TokenMatch::Unique(target),
            (0, _) => TokenMatch::NotFound(
                "cross-file target specifies no source file and matches no resolved Part 21 member"
                    .to_owned(),
            ),
            _ => TokenMatch::Ambiguous(format!(
                "cross-file target specifies no source file and matches multiple resolved Part 21 members: {}",
                matched_members.join(", ")
            )),
        }
    }
}

/// UID-keyed XML node table that fails closed on duplicate UIDs within the
/// same XML document scope rather than overwriting earlier definitions.
#[derive(Default)]
struct UidNodes<'a, 'input> {
    entries: HashMap<&'a str, Node<'a, 'input>>,
    duplicates: BTreeMap<&'a str, Vec<Node<'a, 'input>>>,
}

impl<'a, 'input> UidNodes<'a, 'input> {
    fn insert(&mut self, uid: &'a str, node: Node<'a, 'input>) {
        if let Some(nodes) = self.duplicates.get_mut(uid) {
            if !nodes.iter().any(|existing| existing.id() == node.id()) {
                nodes.push(node);
            }
            return;
        }
        if let Some(existing) = self.entries.get(uid).copied() {
            if existing.id() != node.id() {
                self.entries.remove(uid);
                self.duplicates.insert(uid, vec![existing, node]);
            }
            return;
        }
        self.entries.insert(uid, node);
    }

    fn get(&self, uid: &str) -> Option<&Node<'a, 'input>> {
        self.entries.get(uid)
    }

    fn is_duplicate(&self, uid: &str) -> bool {
        self.duplicates.contains_key(uid)
    }
}

fn describe_uid_node(node: Node<'_, '_>) -> String {
    let tag = node.tag_name().name();
    let nested = xml::child(node, "ExternalElementReference")
        .or_else(|| xml::child(node, "ExternalReference"));
    let ref_node = nested.unwrap_or(node);
    let mut parts = Vec::new();
    if let Some(nested_uid) = nested.and_then(xml::uid) {
        parts.push(nested_uid.to_owned());
    }
    if let Some(tok) = read_object_token(ref_node) {
        parts.push(tok);
    }
    if parts.is_empty() {
        if let Some(label) = read_datum_label(node) {
            parts.push(label);
        }
    }
    if parts.is_empty() {
        tag.to_owned()
    } else {
        format!("{tag}({})", parts.join(": "))
    }
}

/// Collected semantic PMI XML elements from an `AP242DataContainer`.
#[derive(Default)]
pub(super) struct PmiCollector<'a, 'input> {
    root_ns: Option<&'a str>,
    all_uids: UidNodes<'a, 'input>,
    shape_elements: UidNodes<'a, 'input>,
    external_refs: UidNodes<'a, 'input>,
    tolerance_zones: UidNodes<'a, 'input>,
    datums: Vec<Node<'a, 'input>>,
    datum_features: Vec<Node<'a, 'input>>,
    datum_systems: Vec<Node<'a, 'input>>,
    diameter_sizes: Vec<Node<'a, 'input>>,
    position_tolerances: Vec<Node<'a, 'input>>,
    unsupported: BTreeMap<String, usize>,
    foreign_types: Vec<String>,
}

impl<'a, 'input> PmiCollector<'a, 'input> {
    pub(super) fn set_root_namespace(&mut self, root_ns: Option<&'a str>) {
        self.root_ns = root_ns;
    }

    pub(super) fn is_empty(&self) -> bool {
        self.datums.is_empty()
            && self.datum_features.is_empty()
            && self.datum_systems.is_empty()
            && self.diameter_sizes.is_empty()
            && self.position_tolerances.is_empty()
            && self.unsupported.is_empty()
            && self.foreign_types.is_empty()
            && self.all_uids.duplicates.is_empty()
    }

    pub(super) fn visit_container_child(&mut self, el: Node<'a, 'input>) {
        self.visit_node(el);
    }

    fn visit_node(&mut self, el: Node<'a, 'input>) {
        let name = el.tag_name().name();
        let xtype = match xml::resolve_ap242_xsi_type(el, self.root_ns) {
            Ok(t) => t,
            Err(foreign) => {
                self.foreign_types.push(format!(
                    "AP242 XML element <{name}> '{}' has foreign or unbound xsi:type '{}' (namespace {:?}); refusing to decode as AP242 PMI",
                    xml::uid(el).unwrap_or("<unnamed>"),
                    foreign.raw,
                    foreign.namespace
                ));
                return;
            }
        };
        let effective = match name {
            "Dimension" | "DimensionalSize" | "GeometricDimension" | "GeometricTolerance"
            | "ShapeElement" => xtype.unwrap_or(name),
            _ => name,
        };

        // Register uid-addressable helpers before dispatching.
        if let Some(u) = xml::uid(el) {
            self.all_uids.insert(u, el);
            match name {
                "ShapeElement" | "DatumFeature" => {
                    self.shape_elements.insert(u, el);
                }
                "ExternalElementReference" | "ExternalReference" => {
                    self.external_refs.insert(u, el);
                }
                "ToleranceZone" | "ToleranceZoneDefinition" => {
                    self.tolerance_zones.insert(u, el);
                }
                _ => {}
            }
        }

        match effective {
            // Pure container wrappers: recurse into element children.
            "ShapeElements"
            | "GdtElements"
            | "GeometricTolerances"
            | "DimensionalTolerances"
            | "Datums"
            | "DatumSystems" => {
                for child in el.children().filter(Node::is_element) {
                    self.visit_node(child);
                }
            }
            "Datum" => self.datums.push(el),
            "DatumFeature" => self.datum_features.push(el),
            "DatumSystem" | "DatumReferenceFrame" => self.datum_systems.push(el),
            "DiameterSize" => self.diameter_sizes.push(el),
            "PositionTolerance" => self.position_tolerances.push(el),
            "ShapeElement" => {
                // Plain shape element already indexed above; check if it embeds
                // semantic PMI children inside it.
                for child in el.children().filter(Node::is_element) {
                    let cname = child.tag_name().name();
                    if matches!(
                        cname,
                        "Datum"
                            | "DatumFeature"
                            | "DatumSystem"
                            | "DatumReferenceFrame"
                            | "DiameterSize"
                            | "PositionTolerance"
                            | "Dimension"
                            | "DimensionalSize"
                            | "GeometricDimension"
                            | "GeometricTolerance"
                    ) {
                        self.visit_node(child);
                    }
                }
            }
            "ToleranceZone"
            | "ToleranceZoneDefinition"
            | "ExternalElementReference"
            | "ExternalReference"
            | "DatumReference" => {}
            _ if matches!(
                name,
                "Dimension" | "DimensionalSize" | "GeometricDimension" | "GeometricTolerance"
            ) =>
            {
                let entry = self.unsupported.entry(effective.to_owned()).or_default();
                if let Some(next) = (*entry).checked_add(1_usize) {
                    *entry = next;
                }
            }
            _ => {}
        }
    }

    /// Also indexes `ShapeElement` / `ExternalElementReference` / PMI nodes
    /// nested directly inside `PartView` or `RepresentationContext` elements.
    pub(super) fn scan_nested_pmi(&mut self, container: Node<'a, 'input>) {
        for el in container.children().filter(Node::is_element) {
            match el.tag_name().name() {
                "Part" => self.scan_part(el),
                "RepresentationContext" => self.scan_rep_context(el),
                _ => {}
            }
        }
    }

    fn scan_part(&mut self, part: Node<'a, 'input>) {
        if let Some(versions) = xml::child(part, "Versions") {
            for version in xml::children(versions, "PartVersion") {
                if let Some(views) = xml::child(version, "Views") {
                    for view in xml::children(views, "PartView") {
                        for child in view.children().filter(Node::is_element) {
                            let cname = child.tag_name().name();
                            if is_pmi_or_shape_element(cname) {
                                self.visit_node(child);
                            }
                        }
                    }
                }
            }
        }
    }

    fn scan_rep_context(&mut self, rc: Node<'a, 'input>) {
        if let Some(items) = xml::child(rc, "Items") {
            for item in items.children().filter(Node::is_element) {
                let cname = item.tag_name().name();
                if is_pmi_or_shape_element(cname) {
                    self.visit_node(item);
                }
            }
        }
    }
}

fn is_pmi_or_shape_element(name: &str) -> bool {
    SUPPORTED_PMI_ROOTS.contains(&name)
}

pub(super) struct PmiDecodeContext<'b, 'a, 'input> {
    pub(super) collector: &'b PmiCollector<'a, 'input>,
    pub(super) index: &'b XmlIndex<'a>,
    pub(super) package: &'b Package<'a>,
    pub(super) targets: &'b Part21TargetRegistry,
    pub(super) view_def_by_uid: &'b HashMap<&'a str, ProductDefinitionId>,
    pub(super) external_duplicate_uids: &'b BTreeSet<&'a str>,
    pub(super) default_scale_to_mm: f64,
    pub(super) default_unit_stated: bool,
}

fn is_duplicate_uid(pctx: &PmiDecodeContext<'_, '_, '_>, uid: &str) -> bool {
    pctx.collector.all_uids.is_duplicate(uid)
        || pctx.collector.shape_elements.is_duplicate(uid)
        || pctx.collector.external_refs.is_duplicate(uid)
        || pctx.collector.tolerance_zones.is_duplicate(uid)
        || pctx.external_duplicate_uids.contains(uid)
        || matches!(
            (
                pctx.collector.all_uids.entries.get(uid),
                pctx.index.seen_uids.get(uid),
            ),
            (Some(pmi_node), Some(&idx_node_id)) if pmi_node.id() != idx_node_id
        )
}

fn duplicate_uid_description(pctx: &PmiDecodeContext<'_, '_, '_>, uid: &str) -> String {
    if let Some(nodes) = pctx.collector.all_uids.duplicates.get(uid) {
        let details: Vec<String> = nodes.iter().map(|&n| describe_uid_node(n)).collect();
        return format!(
            "duplicate uid '{uid}' is defined {} times in this XML document scope ({})",
            nodes.len(),
            details.join(", ")
        );
    }
    format!("duplicate uid '{uid}' is defined multiple times in this XML document scope")
}

/// Decodes all collected AP242 Domain Model XML semantic PMI elements into
/// `ir.model.pmi`.
pub(super) fn decode_pmi(
    _ctx: &DecodeContext<'_>,
    pctx: &PmiDecodeContext<'_, '_, '_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    if pctx.collector.is_empty() {
        return;
    }

    for msg in &pctx.collector.foreign_types {
        losses.push(StepLossCode::OpaqueRecordPreserved.note(msg.clone()));
    }

    for (&dup_uid, nodes) in &pctx.collector.all_uids.duplicates {
        let details: Vec<String> = nodes.iter().map(|&n| describe_uid_node(n)).collect();
        losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
            "AP242 XML PMI duplicate uid '{dup_uid}' is defined {} times in this XML document scope ({}); refusing to select any candidate",
            nodes.len(),
            details.join(", ")
        )));
    }

    let mut used_keys: HashSet<String> = HashSet::new();
    let mut counter = 0_usize;
    let mut next_pmi_id = |uid: Option<&str>, prefix: &'static str| -> PmiId {
        let candidate = uid
            .and_then(|u| {
                let cap = prefix.len().checked_add(1_usize)?.checked_add(u.len())?;
                let mut key = String::with_capacity(cap);
                key.push_str(prefix);
                key.push('-');
                key.push_str(u);
                IdentityKey::try_from(key.as_str()).ok()
            })
            .filter(|key| !used_keys.contains(key.as_str()));
        let key = match candidate {
            Some(key) => key,
            None => {
                if let Some(next) = counter.checked_add(1_usize) {
                    counter = next;
                }
                key_word!("stpx-pmi").dash(counter)
            }
        };
        used_keys.insert(key.as_str().to_owned());
        PmiId::from(ids::presentation(kind!("pmi"), key))
    };

    // Pass 1: group DatumFeature targets by referenced Datum uid.
    let mut features_for_datum: HashMap<&str, Vec<Node<'_, '_>>> = HashMap::new();
    let mut standalone_datum_features: Vec<Node<'_, '_>> = Vec::new();
    for &df in &pctx.collector.datum_features {
        if let Some(df_uid) = xml::uid(df) {
            if is_duplicate_uid(pctx, df_uid) {
                losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "AP242 XML DatumFeature '{df_uid}' skipped: {}",
                    duplicate_uid_description(pctx, df_uid)
                )));
                continue;
            }
        }
        if let Some(datum_ref) = xml::child(df, "OfDatum")
            .or_else(|| xml::child(df, "Datum"))
            .or_else(|| xml::child(df, "DefinesDatum"))
            .and_then(xml::uid_ref)
        {
            if is_duplicate_uid(pctx, datum_ref) {
                losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "AP242 XML DatumFeature '{}' references ambiguous datum '{datum_ref}': {}",
                    xml::uid(df).unwrap_or("<unnamed>"),
                    duplicate_uid_description(pctx, datum_ref)
                )));
                continue;
            }
            features_for_datum.entry(datum_ref).or_default().push(df);
        } else {
            standalone_datum_features.push(df);
        }
    }

    // Pass 2: decode Datums (and standalone DatumFeatures that declare a label).
    let mut datum_id_by_uid: HashMap<&str, PmiId> = HashMap::new();
    for &datum_el in &pctx.collector.datums {
        let d_uid = xml::uid(datum_el);
        let d_label = d_uid.unwrap_or("<unnamed>");
        let id = next_pmi_id(d_uid, "stpx-dat");
        let label = read_datum_label(datum_el);
        let name = xml::child(datum_el, "Name")
            .and_then(xml::read_text_select)
            .or_else(|| label.clone());
        let mut resolved_targets = resolve_element_targets(pctx, datum_el, d_label, losses);
        if let Some(u) = d_uid {
            if !is_duplicate_uid(pctx, u) {
                if let Some(linked_dfs) = features_for_datum.get(u) {
                    for &df in linked_dfs {
                        let df_label = xml::uid(df).unwrap_or(d_label);
                        resolved_targets
                            .extend(resolve_element_targets(pctx, df, df_label, losses));
                        if let Some(df_uid) = xml::uid(df) {
                            if !is_duplicate_uid(pctx, df_uid) {
                                datum_id_by_uid.insert(df_uid, id.clone());
                            }
                        }
                    }
                }
                datum_id_by_uid.insert(u, id.clone());
            }
        }
        let mut annotation = PmiAnnotation::new(
            id,
            dedup_targets(resolved_targets),
            PmiDefinition::Datum {
                identification: label.as_deref().and_then(NonBlankString::new),
            },
        );
        annotation.name = name;
        ir.model.pmi.push(annotation);
    }

    for df in standalone_datum_features {
        let df_uid = xml::uid(df);
        let df_label = df_uid.unwrap_or("<unnamed>");
        let label = read_datum_label(df);
        if label.is_none() {
            continue;
        }
        let id = next_pmi_id(df_uid, "stpx-dat");
        let name = xml::child(df, "Name")
            .and_then(xml::read_text_select)
            .or_else(|| label.clone());
        let resolved_targets = resolve_element_targets(pctx, df, df_label, losses);
        if let Some(u) = df_uid {
            if !is_duplicate_uid(pctx, u) {
                datum_id_by_uid.insert(u, id.clone());
            }
        }
        let mut annotation = PmiAnnotation::new(
            id,
            dedup_targets(resolved_targets),
            PmiDefinition::Datum {
                identification: label.as_deref().and_then(NonBlankString::new),
            },
        );
        annotation.name = name;
        ir.model.pmi.push(annotation);
    }

    // Pass 3: decode DatumSystems (preserving exact precedence order).
    let mut datum_system_id_by_uid: HashMap<&str, PmiId> = HashMap::new();
    for &ds_el in &pctx.collector.datum_systems {
        let ds_uid = xml::uid(ds_el);
        if let Some(id) = decode_datum_system(
            pctx,
            ds_el,
            ds_uid,
            &datum_id_by_uid,
            &mut next_pmi_id,
            ir,
            losses,
        ) {
            if let Some(u) = ds_uid {
                if !is_duplicate_uid(pctx, u) {
                    datum_system_id_by_uid.insert(u, id);
                }
            }
        }
    }

    // Pass 4: decode DiameterSize dimensions.
    let mut assumed_unit_charged = false;
    for &size_el in &pctx.collector.diameter_sizes {
        decode_diameter_size(
            pctx,
            size_el,
            &mut next_pmi_id,
            &mut assumed_unit_charged,
            ir,
            losses,
        );
    }

    // Pass 5: decode PositionTolerance geometric tolerances.
    let datum_maps = DatumMaps {
        datums: &datum_id_by_uid,
        systems: &datum_system_id_by_uid,
    };
    for &tol_el in &pctx.collector.position_tolerances {
        decode_position_tolerance(
            pctx,
            tol_el,
            &datum_maps,
            &mut next_pmi_id,
            &mut assumed_unit_charged,
            ir,
            losses,
        );
    }

    // Pass 6: report unsupported tolerance/size subtypes cleanly.
    for (name, count) in &pctx.collector.unsupported {
        losses.push(StepLossCode::OpaqueRecordPreserved.note(format!(
            "AP242 XML PMI element {name} ({count}) is not decoded by this semantic PMI reader"
        )));
    }
}

fn decode_datum_system(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    ds_el: Node<'_, '_>,
    ds_uid: Option<&str>,
    datum_id_by_uid: &HashMap<&str, PmiId>,
    next_pmi_id: &mut impl FnMut(Option<&str>, &'static str) -> PmiId,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Option<PmiId> {
    let mut ref_nodes: Vec<Node<'_, '_>> = Vec::new();
    for child in ds_el.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Constituents" | "DatumReferences" | "Compartments" => {
                for inner in child.children().filter(Node::is_element) {
                    if matches!(
                        inner.tag_name().name(),
                        "DatumSystemElement"
                            | "DatumReference"
                            | "DatumReferenceCompartment"
                            | "ReferencedDatum"
                            | "Datum"
                    ) {
                        ref_nodes.push(inner);
                    }
                }
            }
            "DatumSystemElement"
            | "DatumReference"
            | "DatumReferenceCompartment"
            | "ReferencedDatum" => {
                ref_nodes.push(child);
            }
            _ => {}
        }
    }

    // One entry for each compartment: its stated precedence and its datums.
    let mut entries: Vec<(Option<NonZeroU32>, DatumCompartment)> = Vec::new();
    let mut any_unresolved = false;
    let name = ds_uid.unwrap_or("<unnamed>");

    for ref_node in ref_nodes {
        let listed = ref_node
            .children()
            .filter(|child| child.is_element() && child.tag_name().name() == "Datum")
            .collect::<Vec<_>>();
        // A compartment of a common datum lists each of its datums.
        let datum_nodes = if listed.len() > 1 {
            listed
                .into_iter()
                .map(|datum| (xml::uid_ref(datum), Some(datum)))
                .collect::<Vec<_>>()
        } else {
            let uid = xml::child(ref_node, "Datum")
                .or_else(|| xml::child(ref_node, "ReferencedDatum"))
                .or_else(|| xml::child(ref_node, "DatumFeature"))
                .and_then(xml::uid_ref)
                .or_else(|| xml::uid_ref(ref_node));
            vec![(uid, None)]
        };

        let mut datums = Vec::new();
        for (datum_uid, element) in datum_nodes {
            let Some(datum_uid) = datum_uid else {
                any_unresolved = true;
                losses.push(StepLossCode::PmiDatumSystemUnresolved.note(format!(
                    "AP242 XML DatumSystem '{name}' contains a datum reference with no uidRef"
                )));
                continue;
            };
            let Some(datum_id) = datum_id_by_uid.get(datum_uid).cloned() else {
                any_unresolved = true;
                if is_duplicate_uid(pctx, datum_uid) {
                    losses.push(StepLossCode::PmiDatumSystemUnresolved.note(format!(
                        "AP242 XML DatumSystem '{name}' references ambiguous datum '{datum_uid}': {}",
                        duplicate_uid_description(pctx, datum_uid)
                    )));
                } else {
                    losses.push(StepLossCode::PmiDatumSystemUnresolved.note(format!(
                        "AP242 XML DatumSystem '{name}' references unknown datum '{datum_uid}'"
                    )));
                }
                continue;
            };
            datums.push((datum_uid, datum_id, element));
        }
        let Some(&(datum_uid, ..)) = datums.first() else {
            continue;
        };

        let precedence = match parse_precedence(ref_node) {
            Precedence::Explicit(p) => Some(p),
            Precedence::Omitted => None,
            Precedence::Invalid(raw) => {
                any_unresolved = true;
                losses.push(StepLossCode::PmiDatumSystemUnresolved.note(format!(
                    "AP242 XML DatumSystem '{name}' has invalid precedence '{raw}' for datum '{datum_uid}'"
                )));
                continue;
            }
        };

        let modifiers = read_datum_modifiers(ref_node, losses);
        let compartment = datums
            .into_iter()
            .map(|(_, datum_id, element)| {
                let mut modifiers = modifiers.clone();
                if let Some(element) = element {
                    modifiers.extend(read_datum_modifiers(element, losses));
                }
                (datum_id, modifiers)
            })
            .collect();
        entries.push((precedence, compartment));
    }

    if any_unresolved {
        return None;
    }
    if entries.is_empty() {
        losses.push(StepLossCode::PmiDatumSystemUnresolved.note(format!(
            "AP242 XML DatumSystem '{name}' declares no datum references"
        )));
        return None;
    }
    let references = match datum_compartments(entries) {
        Ok(references) => references,
        Err(why) => {
            losses.push(
                StepLossCode::PmiDatumSystemUnresolved
                    .note(format!("AP242 XML DatumSystem '{name}' {why}")),
            );
            return None;
        }
    };

    let id = next_pmi_id(ds_uid, "stpx-ds");
    let mut annotation = PmiAnnotation::new(
        id.clone(),
        Vec::new(),
        PmiDefinition::DatumSystem { references },
    );
    annotation.name = xml::child(ds_el, "Name")
        .and_then(xml::read_text_select)
        .or_else(|| xml::read_id(ds_el).map(str::to_owned));
    ir.model.pmi.push(annotation);
    Some(id)
}

/// The datums of one compartment, each with its modifiers.
type DatumCompartment = Vec<(PmiId, Vec<DatumModifier>)>;

/// The references of the compartments `entries`. Where no compartment states a
/// precedence, the place of each in the list is its precedence.
fn datum_compartments(
    entries: Vec<(Option<NonZeroU32>, DatumCompartment)>,
) -> Result<Vec<DatumReference>, &'static str> {
    let gap = "states no compartment at one of its precedences";
    if entries.iter().all(|(precedence, _)| precedence.is_none()) {
        let cells = entries.into_iter().map(|(_, cell)| Some(cell));
        return DatumReference::compartments(cells).ok_or(gap);
    }
    let mut cells = BTreeMap::new();
    for (precedence, cell) in entries {
        let precedence =
            precedence.ok_or("states a precedence for some compartments and not for others")?;
        if cells.insert(precedence.get(), cell).is_some() {
            return Err("states one precedence for two compartments");
        }
    }
    let last = cells
        .last_key_value()
        .map_or(0, |(precedence, _)| *precedence);
    DatumReference::compartments((1..=last).map(|precedence| cells.remove(&precedence))).ok_or(gap)
}

/// Tri-state datum precedence rank distinguishing omitted input from invalid
/// explicit values.
enum Precedence {
    Omitted,
    Explicit(NonZeroU32),
    Invalid(String),
}

fn parse_precedence(node: Node<'_, '_>) -> Precedence {
    let raw = if let Some(v) = node
        .attribute("precedence")
        .or_else(|| node.attribute("order"))
    {
        v
    } else if let Some(child) = xml::child(node, "Precedence")
        .or_else(|| xml::child(node, "Order"))
        .or_else(|| xml::child(node, "Level"))
    {
        child.text().unwrap_or("")
    } else {
        return Precedence::Omitted;
    };
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return Precedence::Invalid(String::new());
    }
    if let Ok(n) = trimmed.parse::<u32>() {
        return match NonZeroU32::new(n) {
            Some(nz) => Precedence::Explicit(nz),
            None => Precedence::Invalid(trimmed.to_owned()),
        };
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "primary" | "1st" | "first" => Precedence::Explicit(NonZeroU32::MIN),
        "secondary" | "2nd" | "second" => match NonZeroU32::new(2) {
            Some(nz) => Precedence::Explicit(nz),
            None => Precedence::Invalid(trimmed.to_owned()),
        },
        "tertiary" | "3rd" | "third" => match NonZeroU32::new(3) {
            Some(nz) => Precedence::Explicit(nz),
            None => Precedence::Invalid(trimmed.to_owned()),
        },
        _ => Precedence::Invalid(trimmed.to_owned()),
    }
}

fn decode_diameter_size<'a, 'input>(
    pctx: &PmiDecodeContext<'_, 'a, 'input>,
    size_el: Node<'a, 'input>,
    next_pmi_id: &mut impl FnMut(Option<&str>, &'static str) -> PmiId,
    assumed_unit_charged: &mut bool,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let s_uid = xml::uid(size_el);
    let label = s_uid.unwrap_or("<unnamed>");

    let nominal_read = read_named_length_mm(
        pctx,
        size_el,
        &["NominalValue", "Nominal", "Value", "ValueComponent"],
        &["nominal", "value"],
        assumed_unit_charged,
        losses,
        label,
    );

    let (stated, midpoint_nominal) = read_size_tolerance_mm(
        pctx,
        size_el,
        nominal_read.resolved(),
        assumed_unit_charged,
        losses,
        label,
    );

    let final_nominal = match nominal_read {
        LengthRead::Resolved(val) => Some(val),
        LengthRead::Unresolved => None,
        LengthRead::Absent => midpoint_nominal,
    };
    let nominal = final_nominal.and_then(|val| PmiValue::new(val, PmiQuantity::Length));
    let mut dim =
        PmiDimension::admit(PmiDimensionKind::Diameter, nominal, stated).unwrap_or_else(|_| {
            let mut unstated = PmiDimension::new(PmiDimensionKind::Diameter);
            unstated.nominal = nominal.map(Dimension::Literal);
            unstated
        });
    let kept = stated.filter(|_| dim.tolerance.is_none());
    if kept.is_some() {
        losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
            "AP242 XML DiameterSize '{label}' tolerance collapses to zero band"
        )));
    }
    dim.modifiers = read_dimension_modifiers(size_el, losses);

    let resolved_targets = resolve_element_targets(pctx, size_el, label, losses);
    let id = next_pmi_id(s_uid, "stpx-dim");
    let mut annotation = PmiAnnotation::new(
        id,
        dedup_targets(resolved_targets),
        PmiDefinition::Dimension(dim),
    );
    if let Some(kept) = kept {
        annotation
            .native_options
            .extend(kept.options(&cadmpeg_ir::codec_id!("step")));
    }
    annotation.name = xml::child(size_el, "Name")
        .and_then(xml::read_text_select)
        .or_else(|| xml::read_id(size_el).map(str::to_owned));
    ir.model.pmi.push(annotation);
}

struct DatumMaps<'a> {
    datums: &'a HashMap<&'a str, PmiId>,
    systems: &'a HashMap<&'a str, PmiId>,
}

fn decode_position_tolerance<'a, 'input>(
    pctx: &PmiDecodeContext<'_, 'a, 'input>,
    tol_el: Node<'a, 'input>,
    datum_maps: &DatumMaps<'_>,
    next_pmi_id: &mut impl FnMut(Option<&str>, &'static str) -> PmiId,
    assumed_unit_charged: &mut bool,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let t_uid = xml::uid(tol_el);
    let label = t_uid.unwrap_or("<unnamed>");

    // Magnitude from the tolerance element or its nested ToleranceZone.
    let mut magnitude_read = read_named_length_mm(
        pctx,
        tol_el,
        &[
            "Magnitude",
            "ToleranceValue",
            "Value",
            "ValueComponent",
            "ZoneSize",
            "Diameter",
        ],
        &["magnitude", "value", "zoneSize"],
        assumed_unit_charged,
        losses,
        label,
    );

    let (zones, zone_mag_read) =
        read_tolerance_zones(pctx, tol_el, assumed_unit_charged, losses, label);
    if matches!(magnitude_read, LengthRead::Absent) {
        magnitude_read = zone_mag_read;
    }

    let magnitude = match magnitude_read {
        LengthRead::Resolved(v) if v >= 0.0 && v.is_finite() => {
            PmiValue::new(v, PmiQuantity::Length).and_then(PmiMagnitude::new)
        }
        LengthRead::Resolved(v) => {
            losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                "AP242 XML PositionTolerance '{label}' has invalid magnitude {v}"
            )));
            None
        }
        LengthRead::Unresolved => None,
        LengthRead::Absent => {
            losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                "AP242 XML PositionTolerance '{label}' states no readable tolerance magnitude"
            )));
            None
        }
    };

    // Datum system: referenced by uidRef OR declared inline.
    let datum_system = if let Some(ds_node) =
        xml::child(tol_el, "DatumSystem").or_else(|| xml::child(tol_el, "DatumReferenceFrame"))
    {
        if let Some(ds_ref) = xml::uid_ref(ds_node) {
            match datum_maps.systems.get(ds_ref).cloned() {
                Some(id) => Some(id),
                None if is_duplicate_uid(pctx, ds_ref) => {
                    losses.push(StepLossCode::PmiDatumSystemUnresolved.note(format!(
                        "AP242 XML PositionTolerance '{label}' references ambiguous DatumSystem '{ds_ref}': {}",
                        duplicate_uid_description(pctx, ds_ref)
                    )));
                    None
                }
                None => {
                    losses.push(StepLossCode::PmiDatumSystemUnresolved.note(format!(
                        "AP242 XML PositionTolerance '{label}' references unresolved DatumSystem '{ds_ref}'"
                    )));
                    None
                }
            }
        } else {
            decode_datum_system(
                pctx,
                ds_node,
                xml::uid(ds_node),
                datum_maps.datums,
                next_pmi_id,
                ir,
                losses,
            )
        }
    } else if xml::child(tol_el, "DatumReferences").is_some()
        || xml::child(tol_el, "Constituents").is_some()
    {
        decode_datum_system(
            pctx,
            tol_el,
            None,
            datum_maps.datums,
            next_pmi_id,
            ir,
            losses,
        )
    } else {
        None
    };

    let modifiers = read_tolerance_modifiers(tol_el, losses);
    let resolved_targets = resolve_element_targets(pctx, tol_el, label, losses);

    let id = next_pmi_id(t_uid, "stpx-gt");
    let mut annotation = PmiAnnotation::new(
        id,
        dedup_targets(resolved_targets),
        PmiDefinition::geometric_tolerance(
            GeometricToleranceKind::Position,
            magnitude,
            datum_system,
            None,
            modifiers,
            zones,
        ),
    );
    annotation.name = xml::child(tol_el, "Name")
        .and_then(xml::read_text_select)
        .or_else(|| xml::read_id(tol_el).map(str::to_owned));
    ir.model.pmi.push(annotation);
}

fn read_tolerance_zones(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    tol_el: Node<'_, '_>,
    assumed_unit_charged: &mut bool,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> (Vec<ToleranceZone>, LengthRead) {
    let mut zones = Vec::new();
    let mut zone_mag = LengthRead::Absent;

    if let Some(attr) = tol_el
        .attribute("zoneForm")
        .or_else(|| tol_el.attribute("zoneShape"))
    {
        push_zone_form(&mut zones, losses, label, attr);
    }
    if zones.is_empty()
        && tol_el
            .attribute("isDiameterZone")
            .or_else(|| tol_el.attribute("cylindrical"))
            .is_some_and(|v| v.eq_ignore_ascii_case("true") || v == "1")
    {
        zones.push(ToleranceZone::new(ToleranceZoneForm::CylindricalOrCircular));
    }

    for child in tol_el.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "ToleranceZone" | "Zone" | "ToleranceZoneDefinition" => {
                let resolved_node = if let Some(u) = xml::uid_ref(child) {
                    if is_duplicate_uid(pctx, u) {
                        losses.push(StepLossCode::PmiZoneUnresolved.note(format!(
                            "AP242 XML PositionTolerance '{label}' references ambiguous tolerance zone '{u}': {}",
                            duplicate_uid_description(pctx, u)
                        )));
                        continue;
                    }
                    pctx.collector
                        .tolerance_zones
                        .get(u)
                        .copied()
                        .unwrap_or(child)
                } else {
                    child
                };
                if let Some(raw_form) = xml::child(resolved_node, "Form")
                    .or_else(|| xml::child(resolved_node, "ZoneForm"))
                    .or_else(|| xml::child(resolved_node, "Shape"))
                    .or_else(|| xml::child(resolved_node, "ZoneShape"))
                    .and_then(xml::read_text_select)
                    .or_else(|| {
                        resolved_node
                            .attribute("form")
                            .or_else(|| resolved_node.attribute("zoneForm"))
                            .map(str::to_owned)
                    })
                {
                    push_zone_form(&mut zones, losses, label, &raw_form);
                } else if xml::child(resolved_node, "DiameterZone").is_some()
                    || xml::child(resolved_node, "CylindricalZone").is_some()
                {
                    zones.push(ToleranceZone::new(ToleranceZoneForm::CylindricalOrCircular));
                }
                if matches!(zone_mag, LengthRead::Absent) {
                    zone_mag = read_named_length_mm(
                        pctx,
                        resolved_node,
                        &["Size", "Diameter", "Magnitude", "Value", "ValueComponent"],
                        &["size", "diameter", "value"],
                        assumed_unit_charged,
                        losses,
                        label,
                    );
                }
            }
            "ZoneForm" | "ToleranceZoneForm" | "ZoneShape" => {
                if let Some(raw) = xml::read_text_select(child) {
                    push_zone_form(&mut zones, losses, label, &raw);
                }
            }
            "DiameterZone" | "CylindricalZone" => {
                zones.push(ToleranceZone::new(ToleranceZoneForm::CylindricalOrCircular));
                if matches!(zone_mag, LengthRead::Absent) {
                    zone_mag =
                        read_length_value_mm(pctx, child, assumed_unit_charged, losses, label);
                }
            }
            _ => {}
        }
    }

    (zones, zone_mag)
}

fn push_zone_form(
    zones: &mut Vec<ToleranceZone>,
    losses: &mut Vec<LossNote>,
    label: &str,
    raw: &str,
) {
    if let Some(form) = parse_zone_form(raw) {
        zones.push(ToleranceZone::new(form));
    } else if let Some(trimmed) = xml::meaningful(raw) {
        losses.push(StepLossCode::PmiZoneUnresolved.note(format!(
            "AP242 XML PositionTolerance '{label}' has unrecognized zone form '{trimmed}'"
        )));
        if let Some(native) = pmi_words::native(trimmed) {
            zones.push(ToleranceZone::new(ToleranceZoneForm::Native(native)));
        }
    }
}

fn parse_zone_form(raw: &str) -> Option<ToleranceZoneForm> {
    let lower = raw.trim().to_lowercase();
    match lower.as_str() {
        "cylindrical"
        | "circular"
        | "cylindrical or circular"
        | "cylindrical_or_circular"
        | "diameter"
        | "ø" => Some(ToleranceZoneForm::CylindricalOrCircular),
        "spherical" | "sphere" => Some(ToleranceZoneForm::Spherical),
        _ => None,
    }
}

fn read_size_tolerance_mm(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    size_el: Node<'_, '_>,
    nominal_mm: Option<f64>,
    assumed_unit_charged: &mut bool,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> (Option<StatedTolerance>, Option<f64>) {
    // 1. Plus/minus bounds (either direct children or wrapped in PlusMinusTolerance).
    let pm_container = xml::child(size_el, "PlusMinusTolerance")
        .or_else(|| xml::child(size_el, "Tolerance"))
        .unwrap_or(size_el);

    let upper_dev = read_named_length_mm(
        pctx,
        pm_container,
        &[
            "UpperDeviation",
            "UpperBound",
            "UpperTolerance",
            "PlusValue",
        ],
        &["upperDeviation", "upper"],
        assumed_unit_charged,
        losses,
        label,
    );
    let lower_dev = read_named_length_mm(
        pctx,
        pm_container,
        &[
            "LowerDeviation",
            "LowerBound",
            "LowerTolerance",
            "MinusValue",
        ],
        &["lowerDeviation", "lower"],
        assumed_unit_charged,
        losses,
        label,
    );

    match (lower_dev, upper_dev) {
        (LengthRead::Resolved(lo), LengthRead::Resolved(hi)) => {
            return (stated_deviations(lo, hi, label, losses), None);
        }
        (LengthRead::Resolved(lo), LengthRead::Absent) => {
            losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                "AP242 XML DiameterSize '{label}' supplies lower deviation ({lo} mm) but is missing its upper deviation bound; partial deviation pair is not represented"
            )));
            return (None, None);
        }
        (LengthRead::Absent, LengthRead::Resolved(hi)) => {
            losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                "AP242 XML DiameterSize '{label}' supplies upper deviation ({hi} mm) but is missing its lower deviation bound; partial deviation pair is not represented"
            )));
            return (None, None);
        }
        (LengthRead::Unresolved, _) | (_, LengthRead::Unresolved) => {
            return (None, None);
        }
        (LengthRead::Absent, LengthRead::Absent) => {}
    }

    // 2. Symmetric ± value.
    match read_named_length_mm(
        pctx,
        pm_container,
        &["ToleranceValue", "SymmetricTolerance", "PlusMinus"],
        &["plusMinus", "tolerance"],
        assumed_unit_charged,
        losses,
        label,
    ) {
        LengthRead::Resolved(sym) if sym > 0.0 && sym.is_finite() => {
            return (stated_deviations(-sym, sym, label, losses), None);
        }
        LengthRead::Resolved(sym) => {
            losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                "AP242 XML DiameterSize '{label}' has non-positive symmetric tolerance {sym}"
            )));
            return (None, None);
        }
        LengthRead::Unresolved => return (None, None),
        LengthRead::Absent => {}
    }

    // 3. Absolute range limits [LowerLimit, UpperLimit].
    let range_container = xml::child(size_el, "Range")
        .or_else(|| xml::child(size_el, "Limits"))
        .unwrap_or(size_el);
    let upper_lim = read_named_length_mm(
        pctx,
        range_container,
        &["UpperLimit", "Upper", "Maximum"],
        &["upperLimit", "max"],
        assumed_unit_charged,
        losses,
        label,
    );
    let lower_lim = read_named_length_mm(
        pctx,
        range_container,
        &["LowerLimit", "Lower", "Minimum"],
        &["lowerLimit", "min"],
        assumed_unit_charged,
        losses,
        label,
    );
    match (lower_lim, upper_lim) {
        (LengthRead::Resolved(lo_lim), LengthRead::Resolved(hi_lim)) => {
            let mid = 0.5 * (lo_lim + hi_lim);
            let (Some(lower), Some(upper)) = (
                PmiValue::new(lo_lim.min(hi_lim), PmiQuantity::Length),
                PmiValue::new(lo_lim.max(hi_lim), PmiQuantity::Length),
            ) else {
                losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                    "AP242 XML DiameterSize '{label}' has non-finite range limits"
                )));
                return (None, None);
            };
            if lo_lim > hi_lim {
                losses.push(StepLossCode::DecodeWarning.note(format!(
                    "AP242 XML DiameterSize '{label}' had reversed range limits; ordered low-to-high"
                )));
            }
            let stated = StatedTolerance::Limits { lower, upper };
            return (Some(stated), nominal_mm.is_none().then_some(mid));
        }
        (LengthRead::Resolved(lo_lim), LengthRead::Absent) => {
            losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                "AP242 XML DiameterSize '{label}' supplies lower limit ({lo_lim} mm) but is missing its upper limit bound; partial range is not represented"
            )));
            return (None, None);
        }
        (LengthRead::Absent, LengthRead::Resolved(hi_lim)) => {
            losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                "AP242 XML DiameterSize '{label}' supplies upper limit ({hi_lim} mm) but is missing its lower limit bound; partial range is not represented"
            )));
            return (None, None);
        }
        (LengthRead::Unresolved, _) | (_, LengthRead::Unresolved) => return (None, None),
        (LengthRead::Absent, LengthRead::Absent) => {}
    }

    (None, None)
}

fn stated_deviations(
    lo: f64,
    hi: f64,
    label: &str,
    losses: &mut Vec<LossNote>,
) -> Option<StatedTolerance> {
    let (Some(lower), Some(upper)) = (
        PmiValue::new(lo, PmiQuantity::Length),
        PmiValue::new(hi, PmiQuantity::Length),
    ) else {
        losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
            "AP242 XML DiameterSize '{label}' has non-finite deviation bounds"
        )));
        return None;
    };
    if lo > hi {
        losses.push(StepLossCode::DecodeWarning.note(format!(
            "AP242 XML DiameterSize '{label}' had reversed deviations; ordered low-to-high"
        )));
    }
    Some(StatedTolerance::Deviations { lower, upper })
}

/// Tri-state result of reading a length measure so an explicitly stated but
/// invalid/unresolved value or unit never falls back to an enclosing unit,
/// sibling field, or document default.
#[derive(Debug, Clone, Copy)]
enum LengthRead {
    Resolved(f64),
    Absent,
    Unresolved,
}

impl LengthRead {
    fn resolved(self) -> Option<f64> {
        match self {
            Self::Resolved(v) => Some(v),
            Self::Absent | Self::Unresolved => None,
        }
    }
}

/// Tri-state result of inspecting a single XML node for an explicit length unit.
enum UnitLookup {
    Resolved(f64),
    Absent,
    Unresolved,
}

fn read_named_length_mm(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    parent: Node<'_, '_>,
    child_names: &[&str],
    attr_names: &[&str],
    assumed_unit_charged: &mut bool,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> LengthRead {
    for &name in child_names {
        if let Some(el) = xml::child(parent, name) {
            return read_length_value_mm(pctx, el, assumed_unit_charged, losses, label);
        }
    }
    for &attr in attr_names {
        if let Some(raw) = parent.attribute(attr) {
            let trimmed = raw.trim();
            if trimmed.is_empty() {
                continue;
            }
            let Ok(num) = trimmed.parse::<f64>() else {
                losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                    "AP242 XML PMI '{label}' attribute '{attr}' has non-numeric value '{trimmed}'"
                )));
                return LengthRead::Unresolved;
            };
            if !num.is_finite() {
                losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
                    "AP242 XML PMI '{label}' attribute '{attr}' is non-finite"
                )));
                return LengthRead::Unresolved;
            }
            let scale = match lookup_length_unit(pctx, parent, losses, label) {
                UnitLookup::Resolved(s) => s,
                UnitLookup::Absent => default_length_scale(pctx, assumed_unit_charged, losses),
                UnitLookup::Unresolved => return LengthRead::Unresolved,
            };
            return LengthRead::Resolved(num * scale);
        }
    }
    LengthRead::Absent
}

fn read_length_value_mm(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    el: Node<'_, '_>,
    assumed_unit_charged: &mut bool,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> LengthRead {
    let inner = xml::child(el, "MeasureWithUnit")
        .or_else(|| xml::child(el, "LengthMeasure"))
        .or_else(|| xml::child(el, "Measure"))
        .unwrap_or(el);

    let value_node = xml::child(inner, "ValueComponent")
        .or_else(|| xml::child(inner, "Value"))
        .unwrap_or(inner);
    let Some(raw_text) = xml::non_empty_text(value_node)
        .or_else(|| value_node.attribute("value"))
        .or_else(|| inner.attribute("value"))
    else {
        return match lookup_length_unit(pctx, inner, losses, label) {
            UnitLookup::Unresolved => LengthRead::Unresolved,
            UnitLookup::Resolved(_) => LengthRead::Absent,
            UnitLookup::Absent if inner != el => {
                match lookup_length_unit(pctx, el, losses, label) {
                    UnitLookup::Unresolved => LengthRead::Unresolved,
                    UnitLookup::Resolved(_) | UnitLookup::Absent => LengthRead::Absent,
                }
            }
            UnitLookup::Absent => LengthRead::Absent,
        };
    };
    let trimmed = raw_text.trim();
    let Ok(num) = trimmed.parse::<f64>() else {
        losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
            "AP242 XML PMI '{label}' has non-numeric length value '{trimmed}'"
        )));
        return LengthRead::Unresolved;
    };
    if !num.is_finite() {
        losses.push(StepLossCode::PmiToleranceMagnitudeUnread.note(format!(
            "AP242 XML PMI '{label}' has non-finite length value"
        )));
        return LengthRead::Unresolved;
    }

    let scale = if inner == el {
        match lookup_length_unit(pctx, inner, losses, label) {
            UnitLookup::Resolved(s) => s,
            UnitLookup::Absent => default_length_scale(pctx, assumed_unit_charged, losses),
            UnitLookup::Unresolved => return LengthRead::Unresolved,
        }
    } else {
        match lookup_length_unit(pctx, inner, losses, label) {
            UnitLookup::Resolved(s) => s,
            UnitLookup::Unresolved => return LengthRead::Unresolved,
            UnitLookup::Absent => match lookup_length_unit(pctx, el, losses, label) {
                UnitLookup::Resolved(s) => s,
                UnitLookup::Unresolved => return LengthRead::Unresolved,
                UnitLookup::Absent => default_length_scale(pctx, assumed_unit_charged, losses),
            },
        }
    };
    LengthRead::Resolved(num * scale)
}

fn lookup_length_unit(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    node: Node<'_, '_>,
    losses: &mut Vec<LossNote>,
    label: &str,
) -> UnitLookup {
    let Some(unit_el) = xml::child(node, "Unit").or_else(|| xml::child(node, "UnitComponent"))
    else {
        return UnitLookup::Absent;
    };
    if let Some(u_ref) = xml::uid_ref(unit_el) {
        return match pctx.index.units.get(u_ref).copied() {
            Some(xml::ParsedUnit::Length { scale_to_mm, .. }) => UnitLookup::Resolved(scale_to_mm),
            Some(xml::ParsedUnit::Angle(_)) => {
                losses.push(StepLossCode::PmiLengthUnitUnresolved.note(format!(
                    "AP242 XML PMI '{label}' references angle unit '{u_ref}' for a length value"
                )));
                UnitLookup::Unresolved
            }
            None => {
                losses.push(StepLossCode::PmiLengthUnitUnresolved.note(format!(
                    "AP242 XML PMI '{label}' references unknown length unit '{u_ref}'"
                )));
                UnitLookup::Unresolved
            }
        };
    }
    match xml::parse_unit(unit_el) {
        Some(xml::ParsedUnit::Length { scale_to_mm, .. }) => UnitLookup::Resolved(scale_to_mm),
        Some(xml::ParsedUnit::Angle(_)) => {
            losses.push(StepLossCode::PmiLengthUnitUnresolved.note(format!(
                "AP242 XML PMI '{label}' declares an angle unit for a length value"
            )));
            UnitLookup::Unresolved
        }
        None => {
            losses.push(StepLossCode::PmiLengthUnitUnresolved.note(format!(
                "AP242 XML PMI '{label}' declares an unrecognized inline length unit"
            )));
            UnitLookup::Unresolved
        }
    }
}

fn default_length_scale(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    assumed_unit_charged: &mut bool,
    losses: &mut Vec<LossNote>,
) -> f64 {
    if !pctx.default_unit_stated && !*assumed_unit_charged {
        *assumed_unit_charged = true;
        losses.push(StepLossCode::DocumentLengthUnitAssumed.note(
            "AP242 XML declares no ExchangeContext.DefaultUnit; PMI lengths assumed to be millimetres",
        ));
    }
    pctx.default_scale_to_mm
}

fn read_datum_label(node: Node<'_, '_>) -> Option<String> {
    for child_name in [
        "Identification",
        "DatumIdentification",
        "DatumLabel",
        "Label",
    ] {
        if let Some(text) = xml::child(node, child_name).and_then(xml::read_text_select) {
            return Some(text);
        }
    }
    if let Some(id) = xml::read_id(node) {
        return Some(id.to_owned());
    }
    for attr in ["identification", "label"] {
        if let Some(v) = node.attribute(attr).and_then(xml::meaningful) {
            return Some(v.to_owned());
        }
    }
    xml::child(node, "Name").and_then(xml::read_text_select)
}

fn read_modifier_words(node: Node<'_, '_>) -> Vec<String> {
    let mut out = Vec::new();
    for child in node.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Modifiers" => {
                for m in child.children().filter(Node::is_element) {
                    if let Some(text) = xml::read_text_select(m) {
                        out.push(text);
                    }
                }
            }
            "Modifier" => {
                if let Some(text) = xml::read_text_select(child) {
                    out.push(text);
                }
            }
            _ => {}
        }
    }
    out
}

fn read_dimension_modifiers(
    node: Node<'_, '_>,
    losses: &mut Vec<LossNote>,
) -> std::collections::BTreeSet<DimensionModifier> {
    let mut set = std::collections::BTreeSet::new();
    for word in read_modifier_words(node) {
        let lower = word.trim().to_ascii_lowercase();
        let parsed = match lower.as_str() {
            "reference" | "ref" => Some(DimensionModifier::Reference),
            "statistical" | "stat" => Some(DimensionModifier::Statistical),
            "controlled radius" | "cr" => Some(DimensionModifier::ControlledRadius),
            "envelope" | "e" => Some(DimensionModifier::Envelope),
            "independency" | "i" => Some(DimensionModifier::Independency),
            "theoretically exact" | "basic" | "ted" => Some(DimensionModifier::TheoreticallyExact),
            _ => None,
        };
        if let Some(m) = parsed {
            set.insert(m);
        } else {
            losses.push(StepLossCode::PmiDimensionModifierUnresolved.note(format!(
                "AP242 XML DiameterSize modifier '{word}' is not mapped"
            )));
        }
    }
    set
}

fn read_datum_modifiers(node: Node<'_, '_>, losses: &mut Vec<LossNote>) -> Vec<DatumModifier> {
    let mut out = Vec::new();
    for word in read_modifier_words(node) {
        let upper = word.trim().to_ascii_uppercase();
        let normalized = match upper.as_str() {
            "MMC" | "M" | "MAXIMUM MATERIAL CONDITION" | "MAXIMUM MATERIAL REQUIREMENT" => {
                "MAXIMUM_MATERIAL_REQUIREMENT"
            }
            "LMC" | "L" | "LEAST MATERIAL CONDITION" | "LEAST MATERIAL REQUIREMENT" => {
                "LEAST_MATERIAL_REQUIREMENT"
            }
            "FREE STATE" | "F" => "FREE_STATE",
            "BASIC" => "BASIC",
            "TRANSLATION" => "TRANSLATION",
            "ORIENTATION" => "ORIENTATION",
            other => other,
        };
        if let Some(modifier) = pmi_words::datum_modifier(normalized) {
            if matches!(modifier, DatumModifier::Native(_)) {
                losses.push(StepLossCode::PmiDatumModifierUnread.note(format!(
                    "AP242 XML datum modifier '{word}' retained as native name"
                )));
            }
            out.push(modifier);
        } else {
            losses.push(
                StepLossCode::PmiDatumModifierUnread
                    .note(format!("AP242 XML datum modifier '{word}' is not mapped")),
            );
        }
    }
    out
}

fn read_tolerance_modifiers(
    node: Node<'_, '_>,
    losses: &mut Vec<LossNote>,
) -> Vec<ToleranceModifier> {
    let mut out = Vec::new();
    for word in read_modifier_words(node) {
        let upper = word.trim().to_ascii_uppercase();
        let normalized = match upper.as_str() {
            "MMC" | "M" | "MAXIMUM MATERIAL CONDITION" | "MAXIMUM MATERIAL REQUIREMENT" => {
                "MAXIMUM_MATERIAL_REQUIREMENT"
            }
            "LMC" | "L" | "LEAST MATERIAL CONDITION" | "LEAST MATERIAL REQUIREMENT" => {
                "LEAST_MATERIAL_REQUIREMENT"
            }
            "FREE STATE" | "F" => "FREE_STATE",
            "COMMON ZONE" | "CZ" => "COMMON_ZONE",
            "SEPARATE ZONES" | "SZ" => "SEPARATE_ZONES",
            "TANGENT PLANE" | "T" => "TANGENT_PLANE",
            "ALL AROUND" => {
                out.push(ToleranceModifier::AllAround);
                continue;
            }
            "PROJECTED ZONE" | "P" => {
                out.push(ToleranceModifier::ProjectedZone { length: None });
                continue;
            }
            other => other,
        };
        if let Some(modifier) = pmi_words::tolerance_modifier(normalized) {
            if matches!(modifier, ToleranceModifier::Native(_)) {
                losses.push(StepLossCode::OpaqueRecordPreserved.note(format!(
                    "AP242 XML tolerance modifier '{word}' retained as native name"
                )));
            }
            out.push(modifier);
        }
    }
    out
}

fn resolve_element_targets<'a, 'input>(
    pctx: &PmiDecodeContext<'_, 'a, 'input>,
    el: Node<'a, 'input>,
    owner_label: &str,
    losses: &mut Vec<LossNote>,
) -> Vec<InstanceTarget<PmiTarget>> {
    let mut out = Vec::new();
    let mut visited: HashSet<&str> = HashSet::new();
    for child in el.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "Target"
            | "Targets"
            | "AppliedTo"
            | "TargetElement"
            | "ShapeElement"
            | "OfShape"
            | "TolerancedElement"
            | "AssociatedGeometry"
            | "DatumFeature"
            | "Feature"
            | "ExternalElementReference"
            | "ExternalReference" => {
                resolve_target_node(pctx, child, owner_label, &mut visited, &mut out, losses);
            }
            _ => {}
        }
    }
    out
}

fn resolve_target_node<'a, 'input>(
    pctx: &PmiDecodeContext<'_, 'a, 'input>,
    node: Node<'a, 'input>,
    owner_label: &str,
    visited: &mut HashSet<&'a str>,
    out: &mut Vec<InstanceTarget<PmiTarget>>,
    losses: &mut Vec<LossNote>,
) {
    // Follow uidRef indirection (cycle-guarded).
    if let Some(u_ref) = xml::uid_ref(node) {
        if !visited.insert(u_ref) {
            return;
        }
        if is_duplicate_uid(pctx, u_ref) {
            let reason = duplicate_uid_description(pctx, u_ref);
            out.push(unresolved_target_for(owner_label, u_ref, &reason, losses));
            return;
        }
        if let Some(&shape_el) = pctx.collector.shape_elements.get(u_ref) {
            let before = out.len();
            resolve_shape_element(pctx, shape_el, owner_label, visited, out, losses);
            if out.len() == before {
                out.push(unresolved_target_for(
                    owner_label,
                    u_ref,
                    "shape element has no resolvable target",
                    losses,
                ));
            }
            return;
        }
        if let Some(&ext_ref) = pctx.collector.external_refs.get(u_ref) {
            resolve_external_element_ref(pctx, ext_ref, out, losses);
            return;
        }
        if let Some(def_id) = pctx.view_def_by_uid.get(u_ref) {
            out.push(InstanceTarget::new(PmiTarget::Product {
                product: def_id.clone(),
            }));
            return;
        }
        if let Some(model) = pctx.index.external_models.get(u_ref) {
            match resolve_model_file_qualifier(pctx, u_ref, model) {
                FileQualifier::Path(raw_path) => {
                    push_cross_file_target(pctx, &raw_path, None, out, losses);
                }
                FileQualifier::Broken { file_key, reason } => {
                    losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                        "AP242 XML PMI target in file reference '{file_key}' is unresolved: {reason}"
                    )));
                    out.push(InstanceTarget::new(make_external_or_unresolved(
                        &file_key, None,
                    )));
                }
                FileQualifier::Absent => {}
            }
            return;
        }
        if let Some(file) = pctx.index.files.get(u_ref) {
            if let Some(raw_path) = file.path.as_deref() {
                push_cross_file_target(pctx, raw_path, None, out, losses);
                return;
            }
        }
        out.push(unresolved_target_for(
            owner_label,
            u_ref,
            "target uidRef does not match any known shape element, external reference, or part",
            losses,
        ));
        return;
    }

    let name = node.tag_name().name();
    if matches!(name, "ExternalElementReference" | "ExternalReference") {
        resolve_external_element_ref(pctx, node, out, losses);
        return;
    }

    // Inline children inside <Target> / <Targets> / <AppliedTo> / <ShapeElement>.
    let mut saw_child = false;
    for child in node.children().filter(Node::is_element) {
        let cname = child.tag_name().name();
        if matches!(
            cname,
            "ExternalElementReference"
                | "ExternalReference"
                | "Target"
                | "ShapeElement"
                | "OfShape"
                | "AssociatedGeometry"
                | "Elements"
                | "Element"
                | "ExternalGeometricModel"
                | "File"
                | "PartView"
                | "Item"
        ) {
            saw_child = true;
            resolve_target_node(pctx, child, owner_label, visited, out, losses);
        }
    }
    if !saw_child && has_inline_external_ref_fields(node) {
        resolve_external_element_ref(pctx, node, out, losses);
    }
}

fn resolve_shape_element<'a, 'input>(
    pctx: &PmiDecodeContext<'_, 'a, 'input>,
    shape_el: Node<'a, 'input>,
    owner_label: &str,
    visited: &mut HashSet<&'a str>,
    out: &mut Vec<InstanceTarget<PmiTarget>>,
    losses: &mut Vec<LossNote>,
) {
    let mut saw_child = false;
    for child in shape_el.children().filter(Node::is_element) {
        match child.tag_name().name() {
            "ExternalElementReference"
            | "ExternalReference"
            | "Target"
            | "Targets"
            | "AssociatedGeometry"
            | "Elements"
            | "Element"
            | "OfShape"
            | "Base"
            | "DefiningGeometry"
            | "ExternalGeometricModel"
            | "PartView"
            | "AppliedTo" => {
                saw_child = true;
                resolve_target_node(pctx, child, owner_label, visited, out, losses);
            }
            _ => {}
        }
    }
    if !saw_child && has_inline_external_ref_fields(shape_el) {
        resolve_external_element_ref(pctx, shape_el, out, losses);
    }
}

fn has_inline_external_ref_fields(node: Node<'_, '_>) -> bool {
    node.attribute("file").is_some()
        || node.attribute("anchor").is_some()
        || node.attribute("entity").is_some()
        || xml::child(node, "EntityLabel").is_some()
        || xml::child(node, "Anchor").is_some()
        || xml::child(node, "AnchorName").is_some()
        || xml::child(node, "ExternalFile").is_some()
        || xml::child(node, "SourceId").is_some()
        || xml::child(node, "SourceFile").is_some()
}

/// Tri-state file qualifier on an external element reference so an explicit
/// broken file reference never falls back to searching other loaded members.
enum FileQualifier {
    Absent,
    Path(String),
    Broken { file_key: String, reason: String },
}

fn resolve_model_file_qualifier(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    model_ref: &str,
    model: &super::ExternalModelInfo<'_>,
) -> FileQualifier {
    if let Some(f_uid) = model.external_file_uid {
        return match pctx.index.files.get(f_uid).and_then(|f| f.path.as_deref()) {
            Some(path) => FileQualifier::Path(path.to_owned()),
            None => FileQualifier::Broken {
                file_key: f_uid.to_owned(),
                reason:
                    "ExternalFile uidRef on ExternalGeometricModel does not resolve to a file path"
                        .to_owned(),
            },
        };
    }
    if let Some(path) = model.inline_item_path.as_deref().or(model.id.as_deref()) {
        return FileQualifier::Path(path.to_owned());
    }
    FileQualifier::Broken {
        file_key: model_ref.to_owned(),
        reason: "ExternalGeometricModel declares no file path".to_owned(),
    }
}

fn resolve_external_element_ref(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    node: Node<'_, '_>,
    out: &mut Vec<InstanceTarget<PmiTarget>>,
    losses: &mut Vec<LossNote>,
) {
    // 1. Identify referenced file path (if any), keeping broken explicit
    //    qualifiers distinct from an absent qualifier.
    let file_qualifier = classify_file_qualifier(pctx, node);

    // 2. Identify object/anchor/entity token inside that file (if any).
    let object_token = read_object_token(node);

    match (file_qualifier, object_token.as_deref()) {
        (FileQualifier::Path(raw_path), token) => {
            push_cross_file_target(pctx, &raw_path, token, out, losses);
        }
        (FileQualifier::Broken { file_key, reason }, token) => {
            let msg = match token {
                Some(tok) => format!(
                    "AP242 XML PMI target '{tok}' in file reference '{file_key}' is unresolved: {reason}"
                ),
                None => format!(
                    "AP242 XML PMI target in file reference '{file_key}' is unresolved: {reason}"
                ),
            };
            losses.push(StepLossCode::ContainerReferenceUnresolved.note(msg));
            out.push(InstanceTarget::new(make_external_or_unresolved(
                &file_key, token,
            )));
        }
        (FileQualifier::Absent, Some(token)) => {
            // Only attempt an unambiguous match across all resolved Part 21 members.
            match pctx.targets.resolve_token_across_members(token) {
                TokenMatch::Unique(target) => out.push(InstanceTarget::new(target)),
                TokenMatch::NotFound(reason) | TokenMatch::Ambiguous(reason) => {
                    out.push(unresolved_target(token, &reason, losses));
                }
            }
        }
        (FileQualifier::Absent, None) => {
            let label = xml::uid(node).unwrap_or("ExternalElementReference");
            out.push(unresolved_target(
                label,
                "external element reference names neither a file nor an object token",
                losses,
            ));
        }
    }
}

fn classify_file_qualifier(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    node: Node<'_, '_>,
) -> FileQualifier {
    if let Some(model_el) =
        xml::child(node, "ExternalGeometricModel").or_else(|| xml::child(node, "Model"))
    {
        let Some(model_ref) = xml::uid_ref(model_el) else {
            return FileQualifier::Broken {
                file_key: model_el.tag_name().name().to_owned(),
                reason: "element has no uidRef".to_owned(),
            };
        };
        return match pctx.index.external_models.get(model_ref) {
            Some(model) => resolve_model_file_qualifier(pctx, model_ref, model),
            None => FileQualifier::Broken {
                file_key: model_ref.to_owned(),
                reason: "ExternalGeometricModel uidRef does not resolve".to_owned(),
            },
        };
    }
    if let Some(file_el) = xml::child(node, "ExternalFile")
        .or_else(|| xml::child(node, "File"))
        .or_else(|| xml::child(node, "Document"))
    {
        if let Some(file_ref) = xml::uid_ref(file_el) {
            if let Some(path) = pctx
                .index
                .files
                .get(file_ref)
                .and_then(|f| f.path.as_deref())
            {
                return FileQualifier::Path(path.to_owned());
            }
            if let Some(path) = pctx
                .index
                .documents
                .get(file_ref)
                .and_then(|d| d.path.as_deref())
            {
                return FileQualifier::Path(path.to_owned());
            }
            return FileQualifier::Broken {
                file_key: file_ref.to_owned(),
                reason: "file/document uidRef does not resolve to a file path".to_owned(),
            };
        }
        if let Some(text) = xml::read_text_select(file_el) {
            return FileQualifier::Path(text);
        }
        return FileQualifier::Broken {
            file_key: file_el.tag_name().name().to_owned(),
            reason: "element declares no uidRef or file path".to_owned(),
        };
    }
    if let Some(view_el) = xml::child(node, "PartView") {
        let Some(view_ref) = xml::uid_ref(view_el) else {
            return FileQualifier::Broken {
                file_key: "PartView".to_owned(),
                reason: "element has no uidRef".to_owned(),
            };
        };
        return match pctx.view_def_by_uid.get(view_ref) {
            Some(def_id) => match pctx.targets.get_by_view_def(def_id) {
                Some(entry_index) => FileQualifier::Path(entry_index.entry_name.clone()),
                None => FileQualifier::Broken {
                    file_key: view_ref.to_owned(),
                    reason: "PartView has no decoded Part 21 member".to_owned(),
                },
            },
            None => FileQualifier::Broken {
                file_key: view_ref.to_owned(),
                reason: "PartView uidRef does not resolve".to_owned(),
            },
        };
    }
    for name in ["SourceFile", "SourceId", "FilePath"] {
        if let Some(el) = xml::child(node, name) {
            return match xml::read_text_select(el) {
                Some(text) => FileQualifier::Path(text),
                None => FileQualifier::Broken {
                    file_key: name.to_owned(),
                    reason: "element has no file path text".to_owned(),
                },
            };
        }
    }
    if let Some(raw) = node.attribute("file").or_else(|| node.attribute("source")) {
        return match xml::meaningful(raw) {
            Some(val) => FileQualifier::Path(val.to_owned()),
            None => FileQualifier::Broken {
                file_key: raw.to_owned(),
                reason: "file attribute is empty or placeholder".to_owned(),
            },
        };
    }
    FileQualifier::Absent
}

fn read_object_token(node: Node<'_, '_>) -> Option<String> {
    for name in [
        "EntityLabel",
        "Anchor",
        "AnchorName",
        "ExternalId",
        "ItemId",
        "ElementId",
        "TargetId",
        "ObjectId",
        "Reference",
    ] {
        if let Some(text) = xml::child(node, name).and_then(xml::read_text_select) {
            return Some(text);
        }
    }
    if let Some(id) = xml::read_id(node) {
        return Some(id.to_owned());
    }
    for attr in ["anchor", "entity", "item", "label", "ref"] {
        if let Some(v) = node.attribute(attr).and_then(xml::meaningful) {
            return Some(v.to_owned());
        }
    }
    None
}

fn push_cross_file_target(
    pctx: &PmiDecodeContext<'_, '_, '_>,
    raw_path: &str,
    object_token: Option<&str>,
    out: &mut Vec<InstanceTarget<PmiTarget>>,
    losses: &mut Vec<LossNote>,
) {
    let entry_name = match pctx.package {
        Package::Zip(zip) => match archive::resolve_package_member(zip, raw_path) {
            Ok(name) => Some(name),
            Err(_) => pctx
                .targets
                .get_by_entry(raw_path)
                .map(|idx| idx.entry_name.as_str()),
        },
        Package::Bare | Package::Gzip => None,
    };

    let Some(entry_name) = entry_name else {
        losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
            "AP242 XML PMI target in '{raw_path}' is unresolved: linked Part 21 member is unavailable"
        )));
        out.push(InstanceTarget::new(make_external_or_unresolved(
            raw_path,
            object_token,
        )));
        return;
    };

    let Some(target_index) = pctx.targets.get_by_entry(entry_name) else {
        losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
            "AP242 XML PMI target in '{entry_name}' is unresolved: Part 21 member was not decoded"
        )));
        out.push(InstanceTarget::new(make_external_or_unresolved(
            raw_path,
            object_token,
        )));
        return;
    };

    match object_token {
        None => {
            out.push(InstanceTarget::new(PmiTarget::Product {
                product: target_index.view_def_id.clone(),
            }));
        }
        Some(token) => match target_index.resolve_token(token) {
            TokenMatch::Unique(target) => out.push(InstanceTarget::new(target)),
            TokenMatch::NotFound(reason) | TokenMatch::Ambiguous(reason) => {
                losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
                    "AP242 XML PMI target '{token}' in '{entry_name}' is unresolved: {reason}"
                )));
                out.push(InstanceTarget::new(make_external_or_unresolved(
                    raw_path,
                    Some(token),
                )));
            }
        },
    }
}

fn make_external_or_unresolved(raw_path: &str, object_token: Option<&str>) -> PmiTarget {
    if let (Some(doc), Some(obj)) = (
        NonBlankString::new(raw_path),
        object_token.and_then(NonBlankString::new),
    ) {
        return PmiTarget::External {
            document: doc,
            object: obj,
        };
    }
    let fallback = object_token
        .filter(|s| !s.trim().is_empty())
        .unwrap_or(raw_path);
    let name = NonBlankString::new(fallback)
        .unwrap_or_else(|| cadmpeg_core::nonblank_literal!("unresolved"));
    PmiTarget::unresolved(cadmpeg_ir::codec_id!("step"), name)
}

fn unresolved_target_for(
    owner_label: &str,
    token: &str,
    reason: &str,
    losses: &mut Vec<LossNote>,
) -> InstanceTarget<PmiTarget> {
    losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
        "AP242 XML PMI '{owner_label}' target '{token}' is unresolved: {reason}"
    )));
    let name =
        NonBlankString::new(token).unwrap_or_else(|| cadmpeg_core::nonblank_literal!("unresolved"));
    InstanceTarget::new(PmiTarget::unresolved(cadmpeg_ir::codec_id!("step"), name))
}

fn unresolved_target(
    token: &str,
    reason: &str,
    losses: &mut Vec<LossNote>,
) -> InstanceTarget<PmiTarget> {
    losses.push(StepLossCode::ContainerReferenceUnresolved.note(format!(
        "AP242 XML PMI target '{token}' is unresolved: {reason}"
    )));
    let name =
        NonBlankString::new(token).unwrap_or_else(|| cadmpeg_core::nonblank_literal!("unresolved"));
    InstanceTarget::new(PmiTarget::unresolved(cadmpeg_ir::codec_id!("step"), name))
}

fn dedup_targets(targets: Vec<InstanceTarget<PmiTarget>>) -> Vec<InstanceTarget<PmiTarget>> {
    let mut out: Vec<InstanceTarget<PmiTarget>> = Vec::new();
    for target in targets {
        if !out.contains(&target) {
            out.push(target);
        }
    }
    out
}
