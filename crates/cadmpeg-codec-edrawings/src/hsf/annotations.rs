// SPDX-License-Identifier: Apache-2.0
//! Projection of non-geometry, non-colour model data from a [`SegmentTree`]:
//!
//! - 3D annotations (`dim_annot` children) into neutral PMI dimensions and
//!   presentation notes;
//! - hole markers (`hole markers/axisN`) into diameter PMI dimensions and
//!   center-mark presentations;
//! - mass properties (`massprops`, SI units) into [`MassProperties`],
//!   [`PhysicalMaterial`], and [`DeclaredMeasure`];
//! - stream-level document properties (`documentproperties`) and node metadata
//!   options into [`SourceAttribute`] records;
//! - sketch picture carriers (`sketchbitmaps/sketchbitmap*`) into embedded
//!   [`Asset`]s and image presentations without creating geometry bodies;
//! - saved views, cameras, section planes, markups, exploded states,
//!   animations, unmapped texts, and remaining side geometry/image records as
//!   explicit per-kind loss notes.

mod attachments;

pub(crate) use attachments::apply_package_extras;

use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::{Asset, AssetContent, AssetData, AssetId};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{
    AttributeId, DeclaredMeasureId, IdentityKey, MassPropertiesId, OccurrenceId,
    PhysicalMaterialId, PmiId, ProductDefinitionId,
};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget, PrincipalInertia};
use cadmpeg_ir::pmi::{
    MeasuredAlong, MeasuredIn, Placement, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiQuantity, PmiTarget, PmiValue, Presentation, PresentationForm, TextStyle,
};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{
    FiniteReal, NonNegativeLength, NonNegativeReal, PositiveLength, PositiveReal,
};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::units::{FinitePoint3, NonzeroVector};

use super::shape::MILLIMETRES_PER_METRE;
use super::tree::{decode_text, latin1, utf16, RecordKind, SegmentId, SegmentTree, SlotKind};
use super::walk::{Image, Record, TextFont, Walker};
use crate::loss::EdrawingsLossCode;

/// Operation name for entity admission.
const ADMIT_ANNOTATIONS: &str = "edrawings_annotations";
/// Operation name for retained sketch image bytes.
const RETAIN_IMAGE: &str = "edrawings_sketch_image";
/// Conversion from SI square metres to neutral square millimetres.
const SQUARE_MM_PER_SQUARE_M: f64 = 1.0e6;
/// Conversion from SI cubic metres to neutral cubic millimetres.
const CUBIC_MM_PER_CUBIC_M: f64 = 1.0e9;
/// Conversion from SI `kg*m^2` to neutral `kg*mm^2`.
const KG_MM2_PER_KG_M2: f64 = 1.0e6;
/// Font `size_units` code for object-space metres in `F` records.
const FONT_UNITS_OBJECT_SPACE: u8 = 6;
/// Node segment prefixes matching `structure.rs` ordering.
const NODE_PREFIXES: [&str; 3] = ["assempart", "instance", "subassem"];
/// Instance user-option keys emitted as [`SourceAttribute`] metadata.
const PROPERTY_KEYS: &[&str] = &[
    "componentdescription",
    "componentreference",
    "refconfigname",
    "mbd_comp_name",
    "fulldescriptionname",
    "display name",
    "hx3d_type",
    "__step/productname",
    "__step/productid",
    "defaultdisplaymode",
];
/// `dim_annot` option keys stored in `native_options`.
const DIM_NATIVE_KEYS: &[&str] = &[
    "annot_view_id",
    "annotdimcategory",
    "entitytype",
    "faceids",
    "edgeendpts",
    "3dviewname",
    "mbvname",
];
/// `dim_annot` option keys stored in `source_settings`.
const DIM_SETTING_KEYS: &[&str] = &["annottextscalefactor"];
/// Batch size for entity admission during large hole-marker sweeps.
const ADMIT_BATCH: usize = 256;

/// Display units read from the root `U "length=...,angle=..."` option.
#[derive(Debug, Clone, Copy, Default)]
struct DisplayUnits {
    /// Millimetres per displayed length unit when known (`length=3` mm, `8` in).
    length_to_mm: Option<f64>,
    /// True when `angle=0` (degrees).
    angle_is_degrees: bool,
}

/// Counts of unsupported constructs and accounted side objects.
#[derive(Default)]
struct Counters {
    named_views: usize,
    annot_views: usize,
    pz_matrices: usize,
    cameras: usize,
    section_planes: usize,
    reviews: usize,
    sheet_reviews: usize,
    comments: usize,
    exploded_states: usize,
    animations: usize,
    extra_mass_configs: usize,
    assumed_encoding: usize,
    dropped_sketch_bitmaps: usize,
    other_config_dim_texts: usize,
    privacy_path_texts: usize,
    animation_texts: usize,
    config_name_texts: usize,
}

/// State accumulated across the tree projection pass.
struct Projector<'a, 'r> {
    ctx: &'r DecodeContext<'a>,
    tree: &'r SegmentTree<'a>,
    units: DisplayUnits,
    root_def: Option<ProductDefinitionId>,
    emitted_occurrences: BTreeSet<OccurrenceId>,
    axis_to_node: BTreeMap<u32, usize>,
    node_ids: BTreeMap<SegmentId, usize>,
    claimed_text_slots: BTreeSet<u32>,
    emitted_name_slots: BTreeSet<u32>,
    claimed_geo_objects: BTreeSet<u32>,
    images_by_name: BTreeMap<String, (u32, Image<'a>)>,
    next_pmi: usize,
    next_asset: usize,
    next_attr: usize,
    admitted: u64,
    pending_entities: usize,
    counters: Counters,
}

/// Projects annotations, hole markers, mass properties, stream properties,
/// sketch pictures, and unsupported-construct losses from `tree` into `ir`.
pub(super) fn apply<'a>(
    ctx: &DecodeContext<'a>,
    tree: &SegmentTree<'a>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ir.model.product_definitions.is_empty() {
        ir.state_root_definition(
            ctx,
            crate::ids::definition(0),
            cadmpeg_ir::products::ExternalDocument::default(),
        )?;
    }
    let root_def = ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .map(|def| def.id.clone());
    let emitted_occurrences = ir.model.occurrences.iter().map(|o| o.id.clone()).collect();
    let units = read_display_units(tree);
    let primary_config = find_primary_config(tree);
    let mut projector = Projector {
        ctx,
        tree,
        units,
        root_def,
        emitted_occurrences,
        axis_to_node: BTreeMap::new(),
        node_ids: BTreeMap::new(),
        claimed_text_slots: BTreeSet::new(),
        emitted_name_slots: BTreeSet::new(),
        claimed_geo_objects: BTreeSet::new(),
        images_by_name: collect_images(tree),
        next_pmi: ir.model.pmi.len(),
        next_asset: ir.model.assets.len(),
        next_attr: ir.model.attributes.len(),
        admitted: u64_from_index(ir.entity_count()),
        pending_entities: 0,
        counters: Counters::default(),
    };
    projector.index_nodes_and_names(tree.root(), None);
    projector.visit(ir, tree.root(), primary_config, false)?;
    projector.emit_losses(ir, losses);
    projector.ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        &mut projector.admitted,
        ADMIT_ANNOTATIONS,
    )?;
    Ok(())
}

impl Projector<'_, '_> {
    fn maybe_admit(&mut self, ir: &CadIr) -> Result<(), CodecError> {
        self.pending_entities += 1;
        if self.pending_entities >= ADMIT_BATCH {
            self.pending_entities = 0;
            self.ctx.admit_entities(
                u64_from_index(ir.entity_count()),
                &mut self.admitted,
                ADMIT_ANNOTATIONS,
            )?;
        }
        Ok(())
    }

    fn root_targets(&self) -> Vec<InstanceTarget<PmiTarget>> {
        self.root_def
            .iter()
            .cloned()
            .map(|product| PmiTarget::Product { product }.into())
            .collect()
    }

    fn next_pmi_id(&mut self, prefix: &str) -> PmiId {
        let key = format!("{prefix}-{}", self.next_pmi);
        self.next_pmi += 1;
        PmiId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "pmi"),
            IdentityKey::encode_segment(&key),
        )
    }

    fn next_attr_id(&mut self, prefix: &str) -> AttributeId {
        let key = format!("{prefix}-{}", self.next_attr);
        self.next_attr += 1;
        AttributeId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "attribute"),
            IdentityKey::encode_segment(&key),
        )
    }

    fn index_nodes_and_names(&mut self, seg_id: SegmentId, enclosing_node: Option<usize>) {
        let Some(segment) = self.tree.segment(seg_id) else {
            return;
        };
        let parent_name = segment
            .parent
            .and_then(|pid| self.tree.segment(pid))
            .map(|s| s.name.as_str());
        let is_node = seg_id != self.tree.root()
            && NODE_PREFIXES
                .iter()
                .any(|prefix| segment.name.starts_with(prefix));
        let node = if is_node {
            let idx = self.node_ids.len();
            self.node_ids.insert(seg_id, idx);
            Some(idx)
        } else {
            enclosing_node
        };
        for record in &segment.records {
            match record.kind {
                RecordKind::UserOption(bytes) if is_node => {
                    let (text, _) = decode_option_bytes(bytes, false);
                    for (key, value) in option_fields(&text) {
                        if key == "axislineseg" {
                            if let Ok(axis) = value.trim().parse::<u32>() {
                                if let Some(idx) = node {
                                    self.axis_to_node.entry(axis).or_insert(idx);
                                }
                            }
                        }
                    }
                }
                RecordKind::UserOptionWide(bytes) if is_node => {
                    let (text, _) = decode_option_bytes(bytes, true);
                    for (key, value) in option_fields(&text) {
                        if key == "axislineseg" {
                            if let Ok(axis) = value.trim().parse::<u32>() {
                                if let Some(idx) = node {
                                    self.axis_to_node.entry(axis).or_insert(idx);
                                }
                            }
                        }
                    }
                }
                RecordKind::Slot {
                    id,
                    kind: SlotKind::Text,
                    closed_segment,
                } => {
                    let closed_name = closed_segment
                        .and_then(|cid| self.tree.segment(cid))
                        .map(|s| s.name.as_str());
                    match closed_name {
                        Some("refname" | "name") => {
                            self.emitted_name_slots.insert(id);
                        }
                        Some("path") => {
                            self.claimed_text_slots.insert(id);
                            self.counters.privacy_path_texts += 1;
                        }
                        Some("config name") => {
                            self.claimed_text_slots.insert(id);
                            self.counters.config_name_texts += 1;
                        }
                        _ if parent_name == Some("animations")
                            || segment.name.starts_with("animation") =>
                        {
                            self.claimed_text_slots.insert(id);
                            self.counters.animation_texts += 1;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }
        for &child in &segment.children {
            self.index_nodes_and_names(child, node);
        }
    }

    fn visit(
        &mut self,
        ir: &mut CadIr,
        seg_id: SegmentId,
        primary_config: Option<SegmentId>,
        in_primary_or_root: bool,
    ) -> Result<(), CodecError> {
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(());
        };
        let parent_name = segment
            .parent
            .and_then(|pid| self.tree.segment(pid))
            .map(|s| s.name.as_str());
        let here_primary = if seg_id == self.tree.root() {
            primary_config.is_none()
        } else if is_config_segment(&segment.name) && segment.parent == Some(self.tree.root()) {
            primary_config == Some(seg_id)
        } else {
            in_primary_or_root
        };
        let name = segment.name.as_str();

        // Count global and segment cameras everywhere in the tree.
        for record in &segment.records {
            if matches!(record.kind, RecordKind::ViewCamera(_)) {
                self.counters.cameras += 1;
            }
        }

        // Unsupported construct counts.
        if parent_name == Some("namedviews") && name.starts_with("nmvw_") {
            self.counters.named_views += 1;
            if self.named_view_is_exploded(seg_id) {
                self.counters.exploded_states += 1;
            }
        } else if parent_name == Some("annotviews") && name.starts_with("anvw_") {
            self.counters.annot_views += 1;
        } else if name == "pzmatrix" {
            self.counters.pz_matrices += 1;
        } else if name == "sectionplanedata" {
            self.counters.section_planes += 1;
        } else if name == "reviews" {
            self.counters.reviews += 1;
        } else if name == "sheetreviews" {
            self.counters.sheet_reviews += 1;
        } else if name.starts_with("comment")
            && matches!(parent_name, Some("sheetreviews" | "reviews"))
        {
            self.counters.comments += 1;
        } else if parent_name == Some("animations") && name.starts_with("animation") {
            self.counters.animations += 1;
            if self.animation_has_explode(seg_id) {
                self.counters.exploded_states += 1;
            }
            self.mark_subtree_animation_texts(seg_id);
        }

        // Node metadata properties.
        if let Some(&node_idx) = self.node_ids.get(&seg_id) {
            self.emit_node_properties(ir, seg_id, node_idx)?;
        }

        // Document properties.
        if name == "documentproperties" {
            self.emit_document_properties(ir, seg_id)?;
        }

        // Mass properties.
        if name == "massprops" {
            if here_primary {
                self.emit_mass_properties(ir, seg_id)?;
            } else {
                self.counters.extra_mass_configs += 1;
            }
            return Ok(());
        }

        // 3D annotations.
        if name == "dim_annot" {
            if here_primary {
                for &child in &segment.children {
                    self.emit_dim_annotation(ir, child)?;
                }
            } else {
                self.count_other_config_dim_texts(seg_id);
            }
            return Ok(());
        }

        // Hole markers.
        if name == "hole markers" {
            if here_primary {
                let mut axis_line_slots: BTreeMap<SegmentId, u32> = BTreeMap::new();
                for record in &segment.records {
                    if let RecordKind::Slot {
                        id,
                        closed_segment: Some(closed),
                        ..
                    } = record.kind
                    {
                        axis_line_slots.entry(closed).or_insert(id);
                    }
                }
                for &child in &segment.children {
                    let line_slot = axis_line_slots.get(&child).copied();
                    self.emit_hole_marker(ir, child, line_slot)?;
                }
            }
            return Ok(());
        }

        // Sketch picture carriers.
        if name == "sketchbitmaps" {
            for &child in &segment.children {
                self.emit_sketch_bitmap(ir, child)?;
            }
            return Ok(());
        }

        for &child in &segment.children {
            self.visit(ir, child, primary_config, here_primary)?;
        }
        Ok(())
    }

    fn named_view_is_exploded(&self, seg_id: SegmentId) -> bool {
        let Some(segment) = self.tree.segment(seg_id) else {
            return false;
        };
        segment.records.iter().any(|record| {
            let (text, _) = match record.kind {
                RecordKind::UserOption(bytes) => decode_option_bytes(bytes, false),
                RecordKind::UserOptionWide(bytes) => decode_option_bytes(bytes, true),
                _ => return false,
            };
            option_fields(&text)
                .into_iter()
                .any(|(k, v)| k == "name" && v.to_ascii_lowercase().contains("exploded"))
        })
    }

    fn animation_has_explode(&self, seg_id: SegmentId) -> bool {
        let Some(segment) = self.tree.segment(seg_id) else {
            return false;
        };
        if segment.records.iter().any(|record| {
            let (text, _) = match record.kind {
                RecordKind::UserOption(bytes) => decode_option_bytes(bytes, false),
                RecordKind::UserOptionWide(bytes) => decode_option_bytes(bytes, true),
                _ => return false,
            };
            option_fields(&text)
                .into_iter()
                .any(|(k, v)| k == "explviewname" && !v.trim().is_empty())
        }) {
            return true;
        }
        if let Some(child) = self.tree.child_named(seg_id, "explviewname") {
            if segment.records.iter().any(|record| match record.kind {
                RecordKind::Slot {
                    id,
                    kind: SlotKind::Text,
                    closed_segment: Some(closed),
                } if closed == child => self.tree.text(id).is_some_and(|t| !t.trim().is_empty()),
                _ => false,
            }) {
                return true;
            }
            if let Some(child_seg) = self.tree.segment(child) {
                for record in &child_seg.records {
                    if let RecordKind::Slot {
                        id,
                        kind: SlotKind::Text,
                        ..
                    } = record.kind
                    {
                        if self.tree.text(id).is_some_and(|t| !t.trim().is_empty()) {
                            return true;
                        }
                    }
                }
            }
        }
        false
    }

    fn mark_subtree_animation_texts(&mut self, seg_id: SegmentId) {
        let Some(segment) = self.tree.segment(seg_id) else {
            return;
        };
        let children = segment.children.clone();
        for record in &segment.records {
            if let RecordKind::Slot {
                id,
                kind: SlotKind::Text,
                ..
            } = record.kind
            {
                if self.claimed_text_slots.insert(id) {
                    self.counters.animation_texts += 1;
                }
            }
        }
        for child in children {
            self.mark_subtree_animation_texts(child);
        }
    }

    fn count_other_config_dim_texts(&mut self, seg_id: SegmentId) {
        let Some(segment) = self.tree.segment(seg_id) else {
            return;
        };
        let children = segment.children.clone();
        for record in &segment.records {
            if let RecordKind::Slot {
                id,
                kind: SlotKind::Text,
                ..
            } = record.kind
            {
                if self.claimed_text_slots.insert(id) {
                    self.counters.other_config_dim_texts += 1;
                }
            }
        }
        for child in children {
            self.count_other_config_dim_texts(child);
        }
    }

    fn emit_document_properties(
        &mut self,
        ir: &mut CadIr,
        seg_id: SegmentId,
    ) -> Result<(), CodecError> {
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(());
        };
        for record in &segment.records {
            let (text, assumed) = match record.kind {
                RecordKind::UserOption(bytes) => decode_option_bytes(bytes, false),
                RecordKind::UserOptionWide(bytes) => decode_option_bytes(bytes, true),
                _ => continue,
            };
            if assumed {
                self.counters.assumed_encoding += 1;
            }
            for (key, value) in option_fields(&text) {
                let value = value.trim();
                if key.is_empty() || value.is_empty() {
                    continue;
                }
                ir.model.attributes.push(SourceAttribute {
                    id: self.next_attr_id("doc"),
                    target: AttributeTarget::Document.into(),
                    name: key.to_owned(),
                    values: vec![Some(AttributeValue::String(value.to_owned()))],
                });
                self.maybe_admit(ir)?;
            }
        }
        Ok(())
    }

    fn emit_node_properties(
        &mut self,
        ir: &mut CadIr,
        seg_id: SegmentId,
        node_idx: usize,
    ) -> Result<(), CodecError> {
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(());
        };
        let occ = crate::ids::occurrence(node_idx);
        let target = if self.emitted_occurrences.contains(&occ) {
            AttributeTarget::Occurrence(occ)
        } else if let Some(def) = &self.root_def {
            AttributeTarget::ProductDefinition(def.clone())
        } else {
            return Ok(());
        };
        let mut emitted_keys = BTreeSet::new();
        for record in &segment.records {
            let (text, assumed) = match record.kind {
                RecordKind::UserOption(bytes) => decode_option_bytes(bytes, false),
                RecordKind::UserOptionWide(bytes) => decode_option_bytes(bytes, true),
                _ => continue,
            };
            if assumed {
                self.counters.assumed_encoding += 1;
            }
            for (key, value) in option_fields(&text) {
                if !PROPERTY_KEYS.contains(&key) {
                    continue;
                }
                let trimmed = value.trim();
                if trimmed.is_empty() || !emitted_keys.insert(key.to_owned()) {
                    continue;
                }
                ir.model.attributes.push(SourceAttribute {
                    id: self.next_attr_id("node"),
                    target: target.clone().into(),
                    name: key.to_owned(),
                    values: vec![Some(AttributeValue::String(trimmed.to_owned()))],
                });
                self.maybe_admit(ir)?;
            }
        }
        Ok(())
    }

    fn emit_dim_annotation(&mut self, ir: &mut CadIr, seg_id: SegmentId) -> Result<(), CodecError> {
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(());
        };
        let mut native_options = NativeOptions::new();
        let mut source_settings = NativeOptions::new();
        let mut normal_opt: Option<[f64; 3]> = None;
        for record in &segment.records {
            let (text, assumed) = match record.kind {
                RecordKind::UserOption(bytes) => decode_option_bytes(bytes, false),
                RecordKind::UserOptionWide(bytes) => decode_option_bytes(bytes, true),
                _ => continue,
            };
            if assumed {
                self.counters.assumed_encoding += 1;
            }
            for (key, value) in option_fields(&text) {
                if key == "n" {
                    normal_opt = parse_vec3(value);
                } else if DIM_NATIVE_KEYS.contains(&key) && !value.trim().is_empty() {
                    if let (Ok(k), Some(v)) = (
                        CodecName::try_from(key.to_owned()),
                        NonBlankString::new(value.trim().to_owned()),
                    ) {
                        native_options.insert(k, NativeOption::Text(Dimension::Literal(v)));
                    }
                } else if DIM_SETTING_KEYS.contains(&key) && !value.trim().is_empty() {
                    if let (Ok(k), Some(v)) = (
                        CodecName::try_from(key.to_owned()),
                        NonBlankString::new(value.trim().to_owned()),
                    ) {
                        source_settings.insert(k, NativeOption::Text(Dimension::Literal(v)));
                    }
                }
            }
        }

        let mut collected = DimCollect::default();
        self.collect_dim_subtree(seg_id, None, &mut collected);
        let plane_normal = collected.r_normal.or(normal_opt);
        let text_lines: Vec<String> = collected
            .texts
            .iter()
            .map(|t| t.text.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let joined = (!text_lines.is_empty()).then(|| text_lines.join("\n"));
        let anchor_mm = collected.texts.first().and_then(|t| t.anchor_mm);
        let matrix_rot = collected
            .texts
            .first()
            .and_then(|t| t.rotation)
            .or(collected.fallback_rotation);
        let placement = build_placement(anchor_mm, collected.r_u, plane_normal, matrix_rot);

        if joined.is_none() && placement.is_none() {
            return Ok(());
        }

        let targets = self.root_targets();
        let line_refs: Vec<&str> = text_lines.iter().map(String::as_str).collect();
        let classified = classify_dimension_text(&line_refs, self.units);
        let mut semantics = Vec::new();

        if let Some((kind, value)) = classified {
            let dim_id = self.next_pmi_id("dim");
            let mut dim = PmiDimension::new(kind);
            dim.nominal = Some(Dimension::Literal(value));
            dim.measured = Some(MeasuredIn::Model);
            let mut dim_ann = PmiAnnotation::new(
                dim_id.clone(),
                targets.clone(),
                PmiDefinition::Dimension(dim),
            );
            dim_ann.name = Some(segment.name.clone());
            dim_ann.native_options = native_options.clone();
            dim_ann.source_settings = source_settings.clone();
            ir.model.pmi.push(dim_ann);
            semantics.push(dim_id);
            self.maybe_admit(ir)?;
        }

        let pres_id = self.next_pmi_id("pres");
        let form = if semantics.is_empty() {
            Some(PresentationForm::Note)
        } else {
            None
        };
        let mut presentation = Presentation::new(joined, placement, semantics);
        presentation.form = form;
        presentation.text_style = collected.text_style.filter(|s| !s.is_empty());
        let mut pres_ann =
            PmiAnnotation::new(pres_id, targets, PmiDefinition::Presentation(presentation));
        pres_ann.name = Some(segment.name.clone());
        pres_ann.native_options = native_options;
        pres_ann.source_settings = source_settings;
        ir.model.pmi.push(pres_ann);
        self.maybe_admit(ir)?;
        Ok(())
    }

    fn collect_dim_subtree(
        &mut self,
        seg_id: SegmentId,
        inherited_matrix: Option<[f32; 12]>,
        out: &mut DimCollect,
    ) {
        let Some(segment) = self.tree.segment(seg_id) else {
            return;
        };
        let name = segment.name.clone();
        let children = segment.children.clone();
        let mut local_matrix = inherited_matrix;
        let records = segment.records.clone();
        // Record modelling matrices of direct child segments so a trailing `q`
        // slot referencing `closed_segment` picks up the closed segment's matrix.
        let mut child_matrices: BTreeMap<SegmentId, [f32; 12]> = BTreeMap::new();
        for &child in &children {
            if let Some(child_seg) = self.tree.segment(child) {
                if let Some(m) = child_seg.records.iter().find_map(|r| match r.kind {
                    RecordKind::ModellingMatrix(m) => Some(m),
                    _ => None,
                }) {
                    child_matrices.insert(child, m);
                }
            }
        }
        for record in records {
            match record.kind {
                RecordKind::ModellingMatrix(m) => {
                    local_matrix = Some(m);
                    if name.starts_with("textseg") && out.fallback_rotation.is_none() {
                        out.fallback_rotation = Some(matrix_linear(m));
                    }
                }
                RecordKind::UserOption(bytes) if name == "r" => {
                    let (text, _) = decode_option_bytes(bytes, false);
                    for (k, v) in option_fields(&text) {
                        match k {
                            "n" => out.r_normal = parse_vec3(v).or(out.r_normal),
                            "u" => out.r_u = parse_vec3(v).or(out.r_u),
                            _ => {}
                        }
                    }
                }
                RecordKind::UserOptionWide(bytes) if name == "r" => {
                    let (text, _) = decode_option_bytes(bytes, true);
                    for (k, v) in option_fields(&text) {
                        match k {
                            "n" => out.r_normal = parse_vec3(v).or(out.r_normal),
                            "u" => out.r_u = parse_vec3(v).or(out.r_u),
                            _ => {}
                        }
                    }
                }
                RecordKind::TextFont(font) if out.text_style.is_none() => {
                    out.text_style = parse_text_font(font);
                }
                RecordKind::Slot {
                    id, closed_segment, ..
                } => {
                    let closed_is_text = closed_segment
                        .and_then(|cid| self.tree.segment(cid))
                        .is_some_and(|s| s.name.starts_with("textseg"));
                    if closed_is_text || name.starts_with("textseg") || name.starts_with("text") {
                        let mat = closed_segment
                            .and_then(|cid| child_matrices.get(&cid).copied())
                            .or(local_matrix);
                        if let Some(entry) = self.read_text_slot(id, mat) {
                            self.claimed_text_slots.insert(id);
                            out.texts.push(entry);
                        }
                    }
                }
                _ => {}
            }
        }
        for child in children {
            self.collect_dim_subtree(child, local_matrix, out);
        }
    }

    fn read_text_slot(&self, id: u32, matrix: Option<[f32; 12]>) -> Option<DimText> {
        if let Some(reopened) = self.tree.reopened_object(id) {
            for record in &reopened.records {
                if let RecordKind::Text {
                    encoding,
                    anchor,
                    text,
                    ..
                } = record.kind
                {
                    let anchor_mm = finite_point_mm(anchor);
                    return Some(DimText {
                        text: decode_text(encoding, text),
                        anchor_mm,
                        rotation: matrix.map(matrix_linear),
                    });
                }
            }
        }
        self.tree.text(id).map(|text| DimText {
            text: text.to_owned(),
            anchor_mm: None,
            rotation: matrix.map(matrix_linear),
        })
    }

    fn emit_hole_marker(
        &mut self,
        ir: &mut CadIr,
        seg_id: SegmentId,
        axis_line_slot: Option<u32>,
    ) -> Result<(), CodecError> {
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(());
        };
        let Some(axis_num_str) = segment.name.strip_prefix("axis") else {
            return Ok(());
        };
        let axis_num = axis_num_str.parse::<u32>().ok();
        let mut diameter_m: Option<f64> = None;
        let mut line_mm: Option<(Point3, Vector3)> = None;
        let mut star_mm: Option<Point3> = None;
        let records = segment.records.clone();
        let children = segment.children.clone();

        if let Some(slot_id) = axis_line_slot {
            if let Some(found) = self.read_line_object(slot_id) {
                self.claimed_geo_objects.insert(slot_id);
                line_mm = Some(found);
            }
        }

        for record in records {
            match record.kind {
                RecordKind::UserOption(bytes) => {
                    let (text, _) = decode_option_bytes(bytes, false);
                    for (k, v) in option_fields(&text) {
                        if k == "diameter" {
                            diameter_m = v.trim().parse::<f64>().ok().or(diameter_m);
                        }
                    }
                }
                RecordKind::UserOptionWide(bytes) => {
                    let (text, _) = decode_option_bytes(bytes, true);
                    for (k, v) in option_fields(&text) {
                        if k == "diameter" {
                            diameter_m = v.trim().parse::<f64>().ok().or(diameter_m);
                        }
                    }
                }
                RecordKind::Slot { id, .. } => {
                    if let Some(found) = self.read_line_object(id) {
                        self.claimed_geo_objects.insert(id);
                        if line_mm.is_none() {
                            line_mm = Some(found);
                        }
                    }
                    if let Some(pt) = self.read_marker_object(id) {
                        self.claimed_geo_objects.insert(id);
                        if star_mm.is_none() {
                            star_mm = Some(pt);
                        }
                    }
                }
                _ => {}
            }
        }
        for child in children {
            let Some(child_seg) = self.tree.segment(child) else {
                continue;
            };
            let child_records = child_seg.records.clone();
            for record in child_records {
                if let RecordKind::Slot { id, .. } = record.kind {
                    if let Some(pt) = self.read_marker_object(id) {
                        self.claimed_geo_objects.insert(id);
                        if star_mm.is_none() {
                            star_mm = Some(pt);
                        }
                    }
                }
            }
        }

        let pos_mm = line_mm.map(|(p, _)| p).or(star_mm);
        let dir = line_mm.and_then(|(_, d)| NonzeroVector::new([d.x, d.y, d.z]));
        let diameter_mm = diameter_m
            .map(|d| d * MILLIMETRES_PER_METRE)
            .filter(|d| d.is_finite() && *d > 0.0);
        if diameter_mm.is_none() && pos_mm.is_none() {
            return Ok(());
        }

        let targets = axis_num
            .and_then(|n| self.axis_to_node.get(&n).copied())
            .map(crate::ids::occurrence)
            .filter(|occ| self.emitted_occurrences.contains(occ))
            .map_or_else(
                || self.root_targets(),
                |occurrence| vec![PmiTarget::Occurrence { occurrence }.into()],
            );

        let mut semantics = Vec::new();
        if let Some(d_mm) = diameter_mm {
            if let Some(value) = PmiValue::new(d_mm, PmiQuantity::Length) {
                let dim_id = self.next_pmi_id("hole");
                let mut dim = PmiDimension::new(PmiDimensionKind::Diameter);
                dim.nominal = Some(Dimension::Literal(value));
                dim.measured = Some(MeasuredIn::Model);
                dim.along = dir.map(MeasuredAlong::Direction);
                let mut ann = PmiAnnotation::new(
                    dim_id.clone(),
                    targets.clone(),
                    PmiDefinition::Dimension(dim),
                );
                ann.name = Some(segment.name.clone());
                ir.model.pmi.push(ann);
                semantics.push(dim_id);
                self.maybe_admit(ir)?;
            }
        }

        let placement = pos_mm.and_then(FinitePoint3::new).map(Placement::Point);
        let radius = diameter_mm.and_then(|d| NonNegativeLength::new(d * 0.5));
        let pres_id = self.next_pmi_id("hole-mark");
        let mut presentation = Presentation::new(None, placement, semantics);
        presentation.form = Some(PresentationForm::CenterMark { radius });
        let mut ann =
            PmiAnnotation::new(pres_id, targets, PmiDefinition::Presentation(presentation));
        ann.name = Some(segment.name.clone());
        ir.model.pmi.push(ann);
        self.maybe_admit(ir)?;
        Ok(())
    }

    fn read_line_object(&self, id: u32) -> Option<(Point3, Vector3)> {
        let reopened = self.tree.reopened_object(id)?;
        for record in &reopened.records {
            if let RecordKind::Line { points } = record.kind {
                let x0 = f64::from(View::f32_le_at(points, 0)?) * MILLIMETRES_PER_METRE;
                let y0 = f64::from(View::f32_le_at(points, 4)?) * MILLIMETRES_PER_METRE;
                let z0 = f64::from(View::f32_le_at(points, 8)?) * MILLIMETRES_PER_METRE;
                let x1 = f64::from(View::f32_le_at(points, 12)?) * MILLIMETRES_PER_METRE;
                let y1 = f64::from(View::f32_le_at(points, 16)?) * MILLIMETRES_PER_METRE;
                let z1 = f64::from(View::f32_le_at(points, 20)?) * MILLIMETRES_PER_METRE;
                let start = Point3::new(x0, y0, z0);
                let delta = Vector3::new(x1 - x0, y1 - y0, z1 - z0);
                let len = (delta.x * delta.x + delta.y * delta.y + delta.z * delta.z).sqrt();
                let dir = if len.is_finite() && len > 0.0 {
                    Vector3::new(delta.x / len, delta.y / len, delta.z / len)
                } else {
                    Vector3::new(0.0, 0.0, 0.0)
                };
                if start.x.is_finite() && start.y.is_finite() && start.z.is_finite() {
                    return Some((start, dir));
                }
            }
        }
        None
    }

    fn read_marker_object(&self, id: u32) -> Option<Point3> {
        let reopened = self.tree.reopened_object(id)?;
        for record in &reopened.records {
            if let RecordKind::Marker([x, y, z]) = record.kind {
                let p = Point3::new(
                    f64::from(x) * MILLIMETRES_PER_METRE,
                    f64::from(y) * MILLIMETRES_PER_METRE,
                    f64::from(z) * MILLIMETRES_PER_METRE,
                );
                if p.x.is_finite() && p.y.is_finite() && p.z.is_finite() {
                    return Some(p);
                }
            }
        }
        None
    }

    fn emit_mass_properties(
        &mut self,
        ir: &mut CadIr,
        seg_id: SegmentId,
    ) -> Result<(), CodecError> {
        let Some(ref root_def) = self.root_def.clone() else {
            return Ok(());
        };
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(());
        };
        let mut fields: BTreeMap<String, String> = BTreeMap::new();
        for record in &segment.records {
            let (text, assumed) = match record.kind {
                RecordKind::UserOption(bytes) => decode_option_bytes(bytes, false),
                RecordKind::UserOptionWide(bytes) => decode_option_bytes(bytes, true),
                _ => continue,
            };
            if assumed {
                self.counters.assumed_encoding += 1;
            }
            for (k, v) in option_fields(&text) {
                fields.insert(k.to_owned(), v.trim().to_owned());
            }
        }
        let get_f64 = |k: &str| fields.get(k).and_then(|v| v.parse::<f64>().ok());

        let mass = get_f64("mass").and_then(PositiveReal::new);
        let center_of_mass = match (
            get_f64("grav_center_x"),
            get_f64("grav_center_y"),
            get_f64("grav_center_z"),
        ) {
            (Some(x), Some(y), Some(z)) => FinitePoint3::new(Point3::new(
                x * MILLIMETRES_PER_METRE,
                y * MILLIMETRES_PER_METRE,
                z * MILLIMETRES_PER_METRE,
            )),
            _ => None,
        };
        let inertia = match (get_f64("px"), get_f64("py"), get_f64("pz")) {
            (Some(px), Some(py), Some(pz)) => {
                let moments = [
                    NonNegativeReal::new(px * KG_MM2_PER_KG_M2),
                    NonNegativeReal::new(py * KG_MM2_PER_KG_M2),
                    NonNegativeReal::new(pz * KG_MM2_PER_KG_M2),
                ];
                if let [Some(mx), Some(my), Some(mz)] = moments {
                    // Rows of the rotation from target axes to principal axes.
                    let axes = match (
                        vec3_fields(&fields, "lx"),
                        vec3_fields(&fields, "ly"),
                        vec3_fields(&fields, "lz"),
                    ) {
                        (Some(lx), Some(ly), Some(lz)) => Transform::affine([
                            [lx[0], lx[1], lx[2], 0.0],
                            [ly[0], ly[1], ly[2], 0.0],
                            [lz[0], lz[1], lz[2], 0.0],
                        ])
                        .filter(Transform::is_proper_rigid),
                        _ => None,
                    };
                    Some(PrincipalInertia {
                        moments: [mx, my, mz],
                        axes,
                    })
                } else {
                    None
                }
            }
            _ => None,
        };

        let material = fields
            .get("material")
            .map(|raw| raw.trim_matches('"').trim().to_owned())
            .filter(|name| !name.is_empty())
            .map(|name| {
                let id = PhysicalMaterialId::compose(
                    &cadmpeg_ir::identity_namespace!("edrawings", "model", "physical_material"),
                    ir.model.physical_materials.len(),
                );
                ir.model.physical_materials.push(PhysicalMaterial {
                    id: id.clone(),
                    name: Some(name),
                    density: None,
                    static_friction: None,
                    dynamic_friction: None,
                    restitution: None,
                });
                id
            });

        if mass.is_some() || center_of_mass.is_some() || inertia.is_some() || material.is_some() {
            let id = MassPropertiesId::compose(
                &cadmpeg_ir::identity_namespace!("edrawings", "model", "mass_properties"),
                ir.model.mass_properties.len(),
            );
            ir.model.mass_properties.push(MassProperties {
                id,
                target: PhysicsTarget::Definition {
                    definition: root_def.clone(),
                }
                .into(),
                mass,
                density: None,
                center_of_mass,
                inertia,
                material,
            });
        }

        let target = DeclaredTarget::Definition {
            definition: root_def.clone(),
        };
        if let Some(volume) =
            get_f64("volume").and_then(|v| FiniteReal::new(v * CUBIC_MM_PER_CUBIC_M))
        {
            ir.model.declared_measures.push(
                DeclaredMeasure::new(
                    DeclaredMeasureId::compose(
                        &cadmpeg_ir::identity_namespace!("edrawings", "model", "declared_measure"),
                        IdentityKey::encode_segment("massprops-volume"),
                    ),
                    target.clone(),
                    DeclaredQuantity::Volume { value: volume },
                )
                .with_basis(MeasureBasis::Cache),
            );
        }
        if let Some(area) =
            get_f64("area").and_then(|a| FiniteReal::new(a * SQUARE_MM_PER_SQUARE_M))
        {
            ir.model.declared_measures.push(
                DeclaredMeasure::new(
                    DeclaredMeasureId::compose(
                        &cadmpeg_ir::identity_namespace!("edrawings", "model", "declared_measure"),
                        IdentityKey::encode_segment("massprops-area"),
                    ),
                    target.clone(),
                    DeclaredQuantity::SolidArea { value: area },
                )
                .with_basis(MeasureBasis::Cache),
            );
        }
        if let Some(centroid) = center_of_mass {
            ir.model.declared_measures.push(
                DeclaredMeasure::new(
                    DeclaredMeasureId::compose(
                        &cadmpeg_ir::identity_namespace!("edrawings", "model", "declared_measure"),
                        IdentityKey::encode_segment("massprops-centroid"),
                    ),
                    target,
                    DeclaredQuantity::SolidCentroid { value: centroid },
                )
                .with_basis(MeasureBasis::Cache),
            );
        }
        self.maybe_admit(ir)?;
        Ok(())
    }

    fn emit_sketch_bitmap(&mut self, ir: &mut CadIr, seg_id: SegmentId) -> Result<(), CodecError> {
        let Some(segment) = self.tree.segment(seg_id) else {
            return Ok(());
        };
        let mut matrix: Option<[f32; 12]> = None;
        for record in &segment.records {
            if let RecordKind::ModellingMatrix(m) = record.kind {
                matrix = Some(m);
            }
        }
        let image_name = self.find_texture_image_name(seg_id);
        let Some((reopened_id, image)) = image_name
            .as_deref()
            .and_then(|name| self.images_by_name.get(name).copied())
        else {
            self.counters.dropped_sketch_bitmaps += 1;
            return Ok(());
        };
        let Some(media_type) = image_media_type(image.data) else {
            self.counters.dropped_sketch_bitmaps += 1;
            return Ok(());
        };
        let Some(data) = AssetData::new(image.data.to_vec()) else {
            self.counters.dropped_sketch_bitmaps += 1;
            return Ok(());
        };
        self.ctx
            .retain_bytes(u64_from_index(data.as_bytes().len()), RETAIN_IMAGE)?;
        self.claimed_geo_objects.insert(reopened_id);
        let asset_id = AssetId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "asset"),
            IdentityKey::encode_segment(&format!("sketch-{}", self.next_asset)),
        );
        self.next_asset += 1;
        let name = latin1(image.name);
        if let Ok(asset) = Asset::try_new(
            asset_id.clone(),
            (!name.is_empty()).then_some(name),
            Some(media_type.to_owned()),
            AssetContent::Embedded { data },
            None,
        ) {
            ir.model.assets.push(asset);
            let placement = matrix.and_then(matrix_to_placement);
            let pres_id = self.next_pmi_id("sketch-image");
            let mut presentation = Presentation::new(None, placement, Vec::new());
            presentation.form = Some(PresentationForm::Image);
            presentation.assets.push(asset_id);
            let mut ann = PmiAnnotation::new(
                pres_id,
                self.root_targets(),
                PmiDefinition::Presentation(presentation),
            );
            ann.name = Some(segment.name.clone());
            ir.model.pmi.push(ann);
            self.maybe_admit(ir)?;
        } else {
            self.counters.dropped_sketch_bitmaps += 1;
        }
        Ok(())
    }

    fn find_texture_image_name(&self, seg_id: SegmentId) -> Option<String> {
        let segment = self.tree.segment(seg_id)?;
        for record in &segment.records {
            if let RecordKind::Texture(span) = record.kind {
                let mut walker = Walker::new(
                    View::over_retained(self.tree.slice(span)),
                    self.tree.grammar,
                );
                if let Ok(Record::Texture(tex)) = walker.next() {
                    if !tex.image.is_empty() {
                        return Some(latin1(tex.image));
                    }
                }
            }
        }
        for &child in &segment.children {
            if let Some(found) = self.find_texture_image_name(child) {
                return Some(found);
            }
        }
        None
    }

    fn emit_losses(&self, _ir: &CadIr, losses: &mut Vec<LossNote>) {
        let c = &self.counters;
        if c.assumed_encoding > 0 {
            losses.push(EdrawingsLossCode::PropertyEncodingAssumed.note(format!(
                "{} narrow user option strings contain non-ASCII bytes without a stated code page; Latin-1 decoding was assumed",
                c.assumed_encoding
            )));
        }
        if c.dropped_sketch_bitmaps > 0 {
            losses.push(EdrawingsLossCode::SketchBitmapNotTransferred.note(format!(
                "{} sketch picture carriers lacked a supported embedded image payload and were not transferred",
                c.dropped_sketch_bitmaps
            )));
        }
        if c.named_views + c.annot_views + c.pz_matrices > 0 {
            losses.push(EdrawingsLossCode::SavedViewsDropped.note(format!(
                "{} saved views ({} named views, {} annotation views, {} zoom matrices) have no neutral IR type and were not transferred",
                c.named_views + c.annot_views + c.pz_matrices,
                c.named_views,
                c.annot_views,
                c.pz_matrices
            )));
        }
        if c.cameras > 0 {
            losses.push(EdrawingsLossCode::CamerasDropped.note(format!(
                "{} cameras have no neutral IR type and were not transferred",
                c.cameras
            )));
        }
        if c.section_planes > 0 {
            losses.push(EdrawingsLossCode::SectionPlanesDropped.note(format!(
                "{} section planes have no neutral IR type and were not transferred",
                c.section_planes
            )));
        }
        if c.reviews + c.sheet_reviews + c.comments > 0 {
            losses.push(EdrawingsLossCode::MarkupsDropped.note(format!(
                "{} review records ({} reviews, {} sheet review segments, {} comments) have no neutral IR type and were not transferred",
                c.reviews + c.sheet_reviews + c.comments,
                c.reviews,
                c.sheet_reviews,
                c.comments
            )));
        }
        if c.exploded_states > 0 {
            losses.push(EdrawingsLossCode::ExplodedStatesDropped.note(format!(
                "{} exploded view states were not transferred",
                c.exploded_states
            )));
        }
        if c.animations > 0 {
            losses.push(EdrawingsLossCode::AnimationsDropped.note(format!(
                "{} animations have no neutral IR type and were not transferred",
                c.animations
            )));
        }
        if c.extra_mass_configs > 0 {
            losses.push(EdrawingsLossCode::MassPropertiesConfigDropped.note(format!(
                "{} mass property records for non-primary configurations have no separate target and were not transferred",
                c.extra_mass_configs
            )));
        }

        // Reconcile every text object in the stream.
        let mut unmapped_texts = 0usize;
        for &id in self.tree.texts.keys() {
            if !self.claimed_text_slots.contains(&id) && !self.emitted_name_slots.contains(&id) {
                unmapped_texts += 1;
            }
        }
        let total_dropped_texts = c.privacy_path_texts
            + c.config_name_texts
            + c.animation_texts
            + c.other_config_dim_texts
            + unmapped_texts;
        if total_dropped_texts > 0 {
            losses.push(EdrawingsLossCode::TextNotTransferred.note(format!(
                "{total_dropped_texts} text objects were not transferred ({} source paths omitted, {} configuration names, {} animation texts, {} non-primary configuration annotations, {} unlinked texts)",
                c.privacy_path_texts,
                c.config_name_texts,
                c.animation_texts,
                c.other_config_dim_texts,
                unmapped_texts
            )));
        }

        // Remaining geometry/image side objects (e.g. dimension arrows, plus
        // markers, and texture images not bound to sketch pictures).
        let remaining = self
            .tree
            .reopened
            .iter()
            .filter(|(id, object)| {
                !self.claimed_geo_objects.contains(id)
                    && object.records.iter().any(|record| {
                        matches!(
                            record.kind,
                            RecordKind::Image(_)
                                | RecordKind::Marker(_)
                                | RecordKind::Line { .. }
                                | RecordKind::Polyline(_)
                                | RecordKind::Polygon(_)
                                | RecordKind::Circle { .. }
                                | RecordKind::CircularArc { .. }
                                | RecordKind::Ellipse { .. }
                                | RecordKind::EllipticalArc { .. }
                                | RecordKind::PolyPolyline(_)
                                | RecordKind::Grid { .. }
                        )
                    })
            })
            .count();
        if remaining > 0 {
            losses.push(EdrawingsLossCode::AnnotationNotTransferred.note(format!(
                "{remaining} geometry and image side objects were read and not transferred (EDR-18)"
            )));
        }
    }
}

#[derive(Default)]
struct DimCollect {
    r_normal: Option<[f64; 3]>,
    r_u: Option<[f64; 3]>,
    text_style: Option<TextStyle>,
    fallback_rotation: Option<[[f64; 3]; 3]>,
    texts: Vec<DimText>,
}

struct DimText {
    text: String,
    anchor_mm: Option<Point3>,
    rotation: Option<[[f64; 3]; 3]>,
}

fn is_config_segment(name: &str) -> bool {
    name.strip_prefix("config")
        .is_some_and(|rest| !rest.is_empty() && rest.bytes().all(|b| b.is_ascii_digit()))
}

fn find_primary_config(tree: &SegmentTree<'_>) -> Option<SegmentId> {
    let root = tree.root();
    let mut best: Option<(u32, SegmentId)> = None;
    for &child in tree.children(root) {
        let Some(seg) = tree.segment(child) else {
            continue;
        };
        if let Some(num) = seg
            .name
            .strip_prefix("config")
            .and_then(|s| s.parse::<u32>().ok())
        {
            if best.is_none_or(|(b, _)| num < b) {
                best = Some((num, child));
            }
        }
    }
    best.map(|(_, id)| id)
}

fn read_display_units(tree: &SegmentTree<'_>) -> DisplayUnits {
    let mut units = DisplayUnits::default();
    let Some(root) = tree.segment(tree.root()) else {
        return units;
    };
    for record in &root.records {
        let text = match record.kind {
            RecordKind::UserOption(bytes) => latin1(bytes),
            RecordKind::UserOptionWide(bytes) => utf16(bytes),
            _ => continue,
        };
        for (key, value) in option_fields(&text) {
            match key {
                "length" => {
                    units.length_to_mm = match value.trim() {
                        "3" => Some(1.0),
                        "8" => Some(25.4),
                        _ => None,
                    };
                }
                "angle" => {
                    units.angle_is_degrees = value.trim() == "0";
                }
                _ => {}
            }
        }
    }
    units
}

/// Decodes user-option bytes, returning whether a narrow `U` record contained
/// non-ASCII bytes whose ANSI code page is unstated.
fn decode_option_bytes(bytes: &[u8], wide: bool) -> (String, bool) {
    if wide {
        (utf16(bytes), false)
    } else {
        (latin1(bytes), bytes.iter().any(|&b| b >= 0x80))
    }
}

/// Parses `key=value` fields separated by commas, handling both single- and
/// double-backtick quoted values.
fn option_fields(text: &str) -> Vec<(&str, &str)> {
    let mut fields = Vec::new();
    let mut rest = text;
    while !rest.is_empty() {
        let Some((key, after)) = rest.split_once('=') else {
            break;
        };
        let (value, remainder) = if let Some(double) = after.strip_prefix("``") {
            match double.split_once("``") {
                Some((value, tail)) => (value, tail.strip_prefix(',').unwrap_or(tail)),
                None => (double, ""),
            }
        } else if let Some(quoted) = after.strip_prefix('`') {
            match quoted.split_once('`') {
                Some((value, tail)) => (value, tail.strip_prefix(',').unwrap_or(tail)),
                None => (quoted, ""),
            }
        } else {
            match after.split_once(',') {
                Some((value, tail)) => (value, tail),
                None => (after, ""),
            }
        };
        fields.push((key.trim(), value));
        rest = remainder;
    }
    fields
}

fn parse_text_font(font: TextFont<'_>) -> Option<TextStyle> {
    let enabled = font.mask & font.value;
    let mut view = View::over_retained(font.operands);
    let mut style = TextStyle::default();
    if enabled & 1 != 0 {
        let len = usize::from(view.u8()?);
        let bytes = view.take(len)?;
        let raw = latin1(bytes);
        let cleaned = raw.trim().trim_matches('`').trim();
        if !cleaned.is_empty() {
            style.font_family = Some(cleaned.to_owned());
        }
    }
    if enabled & 2 != 0 {
        let size = f64::from(view.f32_le()?);
        let units = view.u8()?;
        if units == FONT_UNITS_OBJECT_SPACE && size.is_finite() && size > 0.0 {
            style.height = PositiveLength::new(size * MILLIMETRES_PER_METRE);
        }
    }
    (!style.is_empty()).then_some(style)
}

fn parse_vec3(text: &str) -> Option<[f64; 3]> {
    let mut it = text.split_whitespace().map(|part| part.parse::<f64>().ok());
    let (Some(x), Some(y), Some(z)) = (it.next()?, it.next()?, it.next()?) else {
        return None;
    };
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn vec3_fields(fields: &BTreeMap<String, String>, prefix: &str) -> Option<[f64; 3]> {
    let x = fields.get(&format!("{prefix}_x"))?.parse::<f64>().ok()?;
    let y = fields.get(&format!("{prefix}_y"))?.parse::<f64>().ok()?;
    let z = fields.get(&format!("{prefix}_z"))?.parse::<f64>().ok()?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn finite_point_mm(anchor: [f32; 3]) -> Option<Point3> {
    let p = Point3::new(
        f64::from(anchor[0]) * MILLIMETRES_PER_METRE,
        f64::from(anchor[1]) * MILLIMETRES_PER_METRE,
        f64::from(anchor[2]) * MILLIMETRES_PER_METRE,
    );
    (p.x.is_finite() && p.y.is_finite() && p.z.is_finite()).then_some(p)
}

fn matrix_linear(matrix: [f32; 12]) -> [[f64; 3]; 3] {
    let m = matrix.map(f64::from);
    // Column-vector rotation from row-vector HSF matrix.
    [[m[0], m[3], m[6]], [m[1], m[4], m[7]], [m[2], m[5], m[8]]]
}

fn matrix_to_placement(matrix: [f32; 12]) -> Option<Placement> {
    let m = matrix.map(f64::from);
    let tx = m[9] * MILLIMETRES_PER_METRE;
    let ty = m[10] * MILLIMETRES_PER_METRE;
    let tz = m[11] * MILLIMETRES_PER_METRE;
    let transform = Transform::affine([
        [m[0], m[3], m[6], tx],
        [m[1], m[4], m[7], ty],
        [m[2], m[5], m[8], tz],
    ]);
    if let Some(plane) = transform.filter(Transform::is_proper_rigid) {
        return Some(Placement::plane(plane));
    }
    FinitePoint3::new(Point3::new(tx, ty, tz)).map(Placement::Point)
}

/// Minimum vector length accepted during frame orthonormalization.
const NORMALIZE_EPS: f64 = 1.0e-12;

fn normalize(v: [f64; 3]) -> Option<[f64; 3]> {
    let len = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2]).sqrt();
    (len.is_finite() && len > NORMALIZE_EPS).then_some([v[0] / len, v[1] / len, v[2] / len])
}

fn cross(a: [f64; 3], b: [f64; 3]) -> [f64; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn dot(a: [f64; 3], b: [f64; 3]) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn build_placement(
    anchor_mm: Option<Point3>,
    u_opt: Option<[f64; 3]>,
    n_opt: Option<[f64; 3]>,
    rot_opt: Option<[[f64; 3]; 3]>,
) -> Option<Placement> {
    let origin = anchor_mm?;
    if let (Some(u_raw), Some(n_raw)) = (u_opt, n_opt) {
        if let Some(z) = normalize(n_raw) {
            let d = dot(u_raw, z);
            let u_orth = [
                u_raw[0] - d * z[0],
                u_raw[1] - d * z[1],
                u_raw[2] - d * z[2],
            ];
            if let Some(x) = normalize(u_orth) {
                if let Some(y) = normalize(cross(z, x)) {
                    let plane = Transform::affine([
                        [x[0], y[0], z[0], origin.x],
                        [x[1], y[1], z[1], origin.y],
                        [x[2], y[2], z[2], origin.z],
                    ]);
                    if let Some(plane) = plane.filter(Transform::is_proper_rigid) {
                        return Some(Placement::plane(plane));
                    }
                }
            }
        }
    }
    if let Some(r) = rot_opt {
        let plane = Transform::affine([
            [r[0][0], r[0][1], r[0][2], origin.x],
            [r[1][0], r[1][1], r[1][2], origin.y],
            [r[2][0], r[2][1], r[2][2], origin.z],
        ]);
        if let Some(plane) = plane.filter(Transform::is_proper_rigid) {
            return Some(Placement::plane(plane));
        }
    }
    FinitePoint3::new(origin).map(Placement::Point)
}

fn parse_strict_decimal(text: &str) -> Option<f64> {
    if text.is_empty() {
        return None;
    }
    let mut digits = 0usize;
    let mut dots = 0usize;
    for b in text.bytes() {
        if b.is_ascii_digit() {
            digits += 1;
        } else if b == b'.' {
            dots += 1;
            if dots > 1 {
                return None;
            }
        } else {
            return None;
        }
    }
    if digits == 0 {
        return None;
    }
    text.parse::<f64>().ok().filter(|v| v.is_finite())
}

fn classify_dimension_text(
    lines: &[&str],
    units: DisplayUnits,
) -> Option<(PmiDimensionKind, PmiValue)> {
    let [only] = lines else {
        return None;
    };
    let s = only.trim();
    if let Some(num) = s.strip_suffix('°') {
        if units.angle_is_degrees {
            let deg = parse_strict_decimal(num.trim())?;
            return PmiValue::new(deg.to_radians(), PmiQuantity::Angle)
                .map(|value| (PmiDimensionKind::Angular, value));
        }
        return None;
    }
    let scale = units.length_to_mm?;
    if let Some(num) = s.strip_prefix(['Ø', 'ø', 'Φ', 'φ']) {
        let val = parse_strict_decimal(num.trim())?;
        return PmiValue::new(val * scale, PmiQuantity::Length)
            .map(|value| (PmiDimensionKind::Diameter, value));
    }
    if let Some(num) = s.strip_prefix('R') {
        let val = parse_strict_decimal(num.trim())?;
        return PmiValue::new(val * scale, PmiQuantity::Length)
            .map(|value| (PmiDimensionKind::Radius, value));
    }
    let val = parse_strict_decimal(s)?;
    PmiValue::new(val * scale, PmiQuantity::Length).map(|value| (PmiDimensionKind::Linear, value))
}

fn collect_images<'a>(tree: &SegmentTree<'a>) -> BTreeMap<String, (u32, Image<'a>)> {
    let mut map = BTreeMap::new();
    for (&id, reopened) in &tree.reopened {
        for record in &reopened.records {
            if let RecordKind::Image(span) = record.kind {
                let mut walker = Walker::new(View::over_retained(tree.slice(span)), tree.grammar);
                if let Ok(Record::Image(image)) = walker.next() {
                    let name = latin1(image.name);
                    if !name.is_empty() {
                        map.entry(name).or_insert((id, image));
                    }
                }
            }
        }
    }
    map
}

fn image_media_type(bytes: &[u8]) -> Option<&'static str> {
    if bytes.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("image/png")
    } else {
        None
    }
}

#[cfg(test)]
mod tests;
