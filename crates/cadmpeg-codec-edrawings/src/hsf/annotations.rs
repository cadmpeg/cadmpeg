// SPDX-License-Identifier: Apache-2.0
//! Projection of non-geometry, non-colour model data from a [`SegmentTree`]:
//!
//! - 3D annotations (`dim_annot` children) into neutral PMI dimensions,
//!   presentation notes, and (for `l`/`L`/`G`/`0x10`/`C` strokes and `X`
//!   markers inside `layer*` sub-segments) model-space `Polyline`, `Circle`,
//!   and `Point` records referenced from [`Presentation::curves`] and
//!   [`PresentationLayer`];
//! - hole markers (`hole markers/axisN`) into diameter PMI dimensions and
//!   center-mark presentations;
//! - mass properties (`massprops`, SI units) into [`MassProperties`],
//!   [`PhysicalMaterial`], and [`DeclaredMeasure`];
//! - stream-level document properties (`documentproperties`) and node metadata
//!   options into [`SourceAttribute`] records;
//! - sketch picture carriers (`sketchbitmaps/sketchbitmap*`) into embedded
//!   [`cadmpeg_ir::assets::Asset`]s and image presentations without creating geometry bodies;
//! - saved views, cameras, section planes, markups, exploded states,
//!   animations, unmapped texts, and remaining side geometry/image records as
//!   explicit per-kind loss notes.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

mod attachments;
mod views;

pub(crate) use attachments::apply_package_extras;

use std::collections::{BTreeMap, BTreeSet};
use std::rc::Rc;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::assets::AssetId;
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::design::construction::FrameValue;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::geometry::analytic::CircleCurve;
use cadmpeg_ir::geometry::sampled::{PolylineCurve, PolylineSamples};
use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::ids::{
    AttributeId, CurveId, DeclaredMeasureId, IdentityKey, LayerId, MassPropertiesId, OccurrenceId,
    PhysicalMaterialId, PmiId, PointId, ProductDefinitionId,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::members::NonEmptyMembers;
use cadmpeg_ir::numeric::planar::circle;
use cadmpeg_ir::physics::{MassProperties, PhysicalMaterial, PhysicsTarget, PrincipalInertia};
use cadmpeg_ir::pmi::{
    MeasuredAlong, MeasuredIn, Placement, PmiAnnotation, PmiDefinition, PmiDimension,
    PmiDimensionKind, PmiQuantity, PmiTarget, PmiValue, Presentation, PresentationForm, TextAnchor,
};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector3, NonzeroVector, UnitVector3};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, NonNegativeReal, PositiveReal};
use cadmpeg_ir::topology::Point as IrPoint;
use cadmpeg_ir::transform::ProperRigidTransform;
use cadmpeg_ir::transform::Transform;

use super::drawings::{
    apply_colour, decode_alignment, decode_poly_polyline_points_3d, ATTR_TEXT_COLOUR,
};
use super::images::ImageTable;
use super::shape::MILLIMETRES_PER_METRE;
use super::structure::{
    column_transform, first_segment_matrix, is_numbered, unit_to_mm, NodeMatrix, Structure,
    RIGID_MATRIX_TOL,
};
use super::tree::{
    apply_text_font, decode_colour_map, decode_text, for_each_option, latin1, layer_display_name,
    slot_segment, ClaimedSide, DecodedFont, RecordKind, Segment, SegmentId, SegmentTree, SlotKind,
};
use super::walk::Record;
use crate::loss::EdrawingsLossCode;

const SEG_PERIMETER: &str = "a_perim";
const ADMIT_ANNOTATIONS: &str = "edrawings_annotations";
const RETAIN_IMAGE: &str = "edrawings_sketch_image";
const RETAIN_ANNOT_CURVE: &str = "edrawings_annotation_curve";
const CURVE_OVERHEAD_BYTES: u64 = 64;
const CURVE_POINT_BYTES: u64 = 24;
const CURVE_CIRCLE_BYTES: u64 = 96;
use cadmpeg_ir::physics::{CUBIC_MM_PER_CUBIC_M, KG_MM2_PER_KG_M2, SQUARE_MM_PER_SQUARE_M};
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
const DIM_NATIVE_KEYS: &[&str] = &[
    "annot_view_id",
    "annotdimcategory",
    "entitytype",
    "faceids",
    "edgeendpts",
    "3dviewname",
    "mbvname",
];
const DIM_SETTING_KEYS: &[&str] = &["annottextscalefactor"];
const ADMIT_BATCH: usize = 256;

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
    duplicate_massprops: usize,
    assumed_encoding: usize,
    unattached_node_properties: usize,
    dropped_sketch_bitmaps: usize,
    inactive_sketch_bitmaps: usize,
    inactive_hole_markers: usize,
    empty_annotations: usize,
    ambiguous_axis_links: usize,
    duplicate_images: usize,
    non_rigid_text_matrices: usize,
    non_rigid_picture_matrices: usize,
    extra_matrices: usize,
    palette_drops: usize,
    undecoded_texts: usize,
    other_config_dim_texts: usize,
    other_config_node_texts: usize,
    privacy_path_texts: usize,
    animation_texts: usize,
    config_name_texts: usize,
    unread_mass_values: usize,
    /// Instances whose non-finite matrix places no body perimeter curve.
    unplaced_perimeters: usize,
}

struct Projector<'a, 'r> {
    ctx: &'r DecodeContext<'a>,
    active_config: Option<SegmentId>,
    /// Millimetres per unit of the model coordinates of the stream.
    unit_scale: f64,
    length_to_mm: Option<f64>,
    angle_is_degrees: bool,
    root_def: Option<ProductDefinitionId>,
    single_part_node: Option<usize>,
    emitted_occurrences: BTreeSet<OccurrenceId>,
    axis_to_node: BTreeMap<u32, Option<usize>>,
    node_ids: BTreeMap<SegmentId, usize>,
    images: ImageTable<'a>,
    emitted_massprops: bool,
    next_pmi: usize,
    next_asset: usize,
    next_attr: usize,
    next_curve: usize,
    next_point: usize,
    next_camera: usize,
    next_annot_view: usize,
    pending_annot_views: Vec<(usize, String)>,
    absorbed_pz: BTreeSet<SegmentId>,
    admitted: u64,
    pending_entities: usize,
    counters: Counters,
}

pub(super) fn apply<'a>(
    ctx: &DecodeContext<'a>,
    tree: &SegmentTree<'a>,
    structure: &Structure,
    ir: &mut CadIr,
    claimed: &mut ClaimedSide,
    losses: &mut Vec<LossNote>,
) -> Result<(), CodecError> {
    if ir.model.product_definitions.is_empty() {
        ir.state_root_definition(
            ctx,
            crate::ids::definition(0),
            cadmpeg_ir::ExternalDocument::default(),
        )?;
    }
    let root_def = ir
        .model
        .product_definitions
        .iter()
        .find(|def| def.is_root())
        .map(|def| def.id.clone());
    let emitted_occurrences: BTreeSet<OccurrenceId> =
        ir.model.occurrences.iter().map(|o| o.id.clone()).collect();
    let single_part_node = (structure.nodes.len() == 1
        && structure.nodes[0].is_instance
        && emitted_occurrences.is_empty())
    .then_some(0);
    let mut node_ids = BTreeMap::new();
    let mut axis_to_node: BTreeMap<u32, Option<usize>> = BTreeMap::new();
    for (idx, node) in structure.nodes.iter().enumerate() {
        node_ids.insert(node.seg_id, idx);
        if let Some(axis) = node.axis_line_seg {
            cadmpeg_core::decode::insert_unique(&mut axis_to_node, axis, idx);
        }
    }
    let mut images = ImageTable::default();
    images.insert_reopened(tree);
    let mut projector = Projector {
        ctx,
        active_config: structure.active_config,
        unit_scale: structure.unit_scale,
        length_to_mm: structure.display_length_unit.and_then(unit_to_mm),
        angle_is_degrees: structure.display_angle_degrees,
        root_def,
        single_part_node,
        emitted_occurrences,
        axis_to_node,
        node_ids,
        images,
        emitted_massprops: false,
        next_pmi: ir.model.pmi.len(),
        next_asset: ir.model.assets.len(),
        next_attr: ir.model.attributes.len(),
        next_curve: ir.geometry.curves.len(),
        next_point: ir.geometry.points.len(),
        next_camera: 0,
        next_annot_view: 0,
        pending_annot_views: Vec::new(),
        absorbed_pz: BTreeSet::new(),
        admitted: u64_from_index(ir.entity_count()),
        pending_entities: 0,
        counters: Counters {
            assumed_encoding: structure.assumed_option_encodings,
            ..Counters::default()
        },
    };
    projector.visit(tree, structure, ir, claimed, tree.root(), VisitScope::Other)?;
    projector.emit_body_perimeter_curves(tree, structure, ir, claimed)?;
    views::link_annot_view_pmi(ir, &projector.pending_annot_views);
    projector.emit_losses(tree, claimed, losses)?;
    projector.ctx.admit_entities(
        u64_from_index(ir.entity_count()),
        &mut projector.admitted,
        ADMIT_ANNOTATIONS,
    )?;
    Ok(())
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum VisitScope {
    Other,
    Root,
    ActiveConfig,
}

impl VisitScope {
    const fn is_primary(self) -> bool {
        !matches!(self, Self::Other)
    }

    const fn is_active_config(self) -> bool {
        matches!(self, Self::ActiveConfig)
    }
}

fn bump_by(count: &mut usize, delta: usize, what: &'static str) -> Result<(), CodecError> {
    *count = count
        .checked_add(delta)
        .ok_or_else(|| CodecError::malformed(what))?;
    Ok(())
}

fn bump(count: &mut usize, what: &'static str) -> Result<(), CodecError> {
    bump_by(count, 1, what)
}

impl Projector<'_, '_> {
    fn maybe_admit(&mut self, ir: &CadIr) -> Result<(), CodecError> {
        bump(&mut self.pending_entities, "pending entity count overflow")?;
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

    fn next_pmi_id(&mut self, prefix: &str) -> Result<PmiId, CodecError> {
        Ok(PmiId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "pmi"),
            next_key(&mut self.next_pmi, prefix)?,
        ))
    }

    fn next_attr_id(&mut self, prefix: &str) -> Result<AttributeId, CodecError> {
        Ok(AttributeId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "attribute"),
            next_key(&mut self.next_attr, prefix)?,
        ))
    }

    fn next_curve_id(&mut self) -> Result<CurveId, CodecError> {
        Ok(CurveId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "curve"),
            next_key(&mut self.next_curve, "annot-curve")?,
        ))
    }

    fn next_point_id(&mut self) -> Result<PointId, CodecError> {
        Ok(PointId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "point"),
            next_key(&mut self.next_point, "annot-point")?,
        ))
    }

    fn visit(
        &mut self,
        tree: &SegmentTree<'_>,
        structure: &Structure,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
        seg_id: SegmentId,
        parent_scope: VisitScope,
    ) -> Result<(), CodecError> {
        let Some(segment) = tree.segment(seg_id) else {
            return Ok(());
        };
        let parent_name = segment
            .parent
            .and_then(|pid| tree.segment(pid))
            .map(|s| s.name.as_str());
        let scope = if seg_id == tree.root() {
            if self.active_config.is_none() {
                VisitScope::Root
            } else {
                VisitScope::Other
            }
        } else if is_numbered(&segment.name, "config") && segment.parent == Some(tree.root()) {
            if self.active_config == Some(seg_id) {
                VisitScope::ActiveConfig
            } else {
                VisitScope::Other
            }
        } else {
            parent_scope
        };
        let here_primary = scope.is_primary();
        let here_active_config = scope.is_active_config();
        let name = segment.name.as_str();

        for record in &segment.records {
            match record.kind {
                RecordKind::ViewCamera(span) => {
                    let in_scope = seg_id == tree.root() || here_primary;
                    if in_scope {
                        if let Some(projected) =
                            views::camera_from_record(tree, span).and_then(|cam| {
                                views::project_camera(&cam, self.unit_scale, self.next_camera)
                            })
                        {
                            bump(&mut self.next_camera, "camera index overflow")?;
                            bump_by(
                                &mut self.counters.assumed_encoding,
                                projected.assumed_encoding,
                                "assumed encoding count overflow",
                            )?;
                            ir.model.drawings.push(projected.drawing);
                            self.maybe_admit(ir)?;
                            continue;
                        }
                    }
                    bump(&mut self.counters.cameras, "camera count overflow")?;
                }
                RecordKind::Slot {
                    id,
                    kind: SlotKind::Text,
                    closed_segment,
                } => {
                    let closed_name = slot_segment(closed_segment)
                        .and_then(|cid| tree.segment(cid))
                        .map(|s| s.name.as_str());
                    match closed_name {
                        Some("path") => {
                            if claimed.texts.insert(id) {
                                bump(
                                    &mut self.counters.privacy_path_texts,
                                    "privacy path text count overflow",
                                )?;
                            }
                        }
                        Some("config name") => {
                            if claimed.texts.insert(id) {
                                bump(
                                    &mut self.counters.config_name_texts,
                                    "config name text count overflow",
                                )?;
                            }
                        }
                        _ if (parent_name == Some("animations")
                            || name.starts_with("animation"))
                            && claimed.texts.insert(id) =>
                        {
                            bump(
                                &mut self.counters.animation_texts,
                                "animation text count overflow",
                            )?;
                        }
                        _ => {}
                    }
                }
                _ => {}
            }
        }

        if parent_name == Some("namedviews") && name.starts_with("nmvw_") {
            bump(&mut self.counters.named_views, "named view count overflow")?;
        } else if parent_name == Some("annotviews") && name.starts_with("anvw_") {
            let root_annot_views = segment
                .parent
                .and_then(|pid| tree.segment(pid))
                .is_some_and(|p| p.parent == Some(tree.root()));
            if here_primary || root_annot_views {
                if let Some(projected) =
                    views::project_annot_view(tree, segment, self.unit_scale, self.next_annot_view)
                {
                    bump(&mut self.next_annot_view, "annotation view index overflow")?;
                    bump_by(
                        &mut self.counters.assumed_encoding,
                        projected.assumed_encoding,
                        "assumed encoding count overflow",
                    )?;
                    bump_by(
                        &mut self.counters.extra_matrices,
                        projected.extra_matrices,
                        "extra matrix count overflow",
                    )?;
                    if let Some(pz) = projected.absorbed_pz {
                        self.absorbed_pz.insert(pz);
                    }
                    let idx = ir.model.drawings.len();
                    ir.model.drawings.push(projected.drawing);
                    if let Some(id) = projected.annot_view_id {
                        self.pending_annot_views.push((idx, id));
                    }
                    self.maybe_admit(ir)?;
                } else {
                    bump(
                        &mut self.counters.annot_views,
                        "annotation view count overflow",
                    )?;
                }
            } else {
                bump(
                    &mut self.counters.annot_views,
                    "annotation view count overflow",
                )?;
            }
        } else if name == "pzmatrix" {
            if !self.absorbed_pz.contains(&seg_id) {
                bump(&mut self.counters.pz_matrices, "pzmatrix count overflow")?;
            }
        } else if name == "sectionplanedata" {
            bump(
                &mut self.counters.section_planes,
                "section plane count overflow",
            )?;
        } else if name == "reviews" {
            if segment_has_markup_content(segment) {
                bump(&mut self.counters.reviews, "review count overflow")?;
            }
        } else if name == "sheetreviews" {
            if segment_has_markup_content(segment) {
                bump(
                    &mut self.counters.sheet_reviews,
                    "sheet review count overflow",
                )?;
            }
        } else if name.starts_with("comment")
            && matches!(parent_name, Some("sheetreviews" | "reviews"))
        {
            bump(&mut self.counters.comments, "comment count overflow")?;
        } else if parent_name == Some("animations") && name.starts_with("animation") {
            bump(&mut self.counters.animations, "animation count overflow")?;
            if animation_has_explode(tree, seg_id) {
                bump(
                    &mut self.counters.exploded_states,
                    "exploded state count overflow",
                )?;
            }
            let claimed_texts =
                claim_subtree_slots(tree, &mut claimed.texts, seg_id, Some(SlotKind::Text))?;
            bump_by(
                &mut self.counters.animation_texts,
                claimed_texts,
                "animation text count overflow",
            )?;
        }

        if let Some(&node_idx) = self.node_ids.get(&seg_id) {
            self.emit_node_properties(tree, structure, ir, claimed, seg_id, node_idx)?;
        }

        if matches!(name, "includes" | "displaystates") && !here_primary {
            let (paths, texts) = claim_inactive_includes_texts(tree, claimed, seg_id)?;
            bump_by(
                &mut self.counters.privacy_path_texts,
                paths,
                "privacy path text count overflow",
            )?;
            bump_by(
                &mut self.counters.other_config_node_texts,
                texts,
                "inactive config node text count overflow",
            )?;
            return Ok(());
        }

        if name == "documentproperties" {
            self.emit_document_properties(tree, ir, seg_id)?;
        }

        if name == "massprops" {
            if here_primary {
                if self.emitted_massprops {
                    bump(
                        &mut self.counters.duplicate_massprops,
                        "duplicate massprops count overflow",
                    )?;
                } else {
                    self.emitted_massprops = true;
                    self.emit_mass_properties(tree, ir, seg_id)?;
                }
            } else {
                bump(
                    &mut self.counters.extra_mass_configs,
                    "extra mass config count overflow",
                )?;
            }
            return Ok(());
        }

        if name == "dim_annot" {
            if here_primary {
                for &child in &segment.children {
                    self.emit_dim_annotation(tree, ir, claimed, child)?;
                }
            } else {
                let claimed_texts =
                    claim_subtree_slots(tree, &mut claimed.texts, seg_id, Some(SlotKind::Text))?;
                bump_by(
                    &mut self.counters.other_config_dim_texts,
                    claimed_texts,
                    "inactive config dim text count overflow",
                )?;
            }
            return Ok(());
        }

        if name == "hole markers" {
            if here_primary {
                let mut axis_line_slots: BTreeMap<SegmentId, u32> = BTreeMap::new();
                for record in &segment.records {
                    if let RecordKind::Slot {
                        id, closed_segment, ..
                    } = record.kind
                    {
                        if let Some(closed) = slot_segment(closed_segment) {
                            axis_line_slots.entry(closed).or_insert(id);
                        }
                    }
                }
                for &child in &segment.children {
                    let line_slot = axis_line_slots.get(&child).copied();
                    self.emit_hole_marker(tree, ir, claimed, child, line_slot)?;
                }
            } else {
                for &child in &segment.children {
                    if tree
                        .segment(child)
                        .is_some_and(|s| s.name.starts_with("axis"))
                    {
                        bump(
                            &mut self.counters.inactive_hole_markers,
                            "inactive hole marker count overflow",
                        )?;
                    }
                }
                claim_hole_marker_objects(tree, claimed, seg_id)?;
            }
            return Ok(());
        }

        if name == "sketchbitmaps" {
            if here_primary {
                for &child in &segment.children {
                    self.emit_sketch_bitmap(tree, ir, claimed, child)?;
                }
            } else {
                bump_by(
                    &mut self.counters.inactive_sketch_bitmaps,
                    segment.children.len(),
                    "inactive sketch bitmap count overflow",
                )?;
            }
            return Ok(());
        }

        if name == "2dmodel" && here_active_config {
            let layer_children: Vec<SegmentId> = segment
                .children
                .iter()
                .copied()
                .filter(|&child| {
                    tree.segment(child)
                        .is_some_and(|s| s.name.starts_with("layer"))
                })
                .collect();
            if !layer_children.is_empty() {
                let (root_matrix, extra_mats) = first_segment_matrix(tree, segment)?;
                bump_by(
                    &mut self.counters.extra_matrices,
                    extra_mats,
                    "extra matrix count overflow",
                )?;
                for child in layer_children {
                    self.emit_view_layer_curves(tree, ir, claimed, child, root_matrix)?;
                }
            }
        }

        for &child in &segment.children {
            self.visit(tree, structure, ir, claimed, child, scope)?;
        }
        Ok(())
    }

    fn emit_document_properties(
        &mut self,
        tree: &SegmentTree<'_>,
        ir: &mut CadIr,
        seg_id: SegmentId,
    ) -> Result<(), CodecError> {
        let Some(segment) = tree.segment(seg_id) else {
            return Ok(());
        };
        for record in &segment.records {
            let mut record_assumed = false;
            let mut pairs = Vec::new();
            for_each_option(record.kind, |key, value, assumed| {
                let value = value.trim();
                if !key.is_empty() && !value.is_empty() {
                    record_assumed |= assumed && (!key.is_ascii() || !value.is_ascii());
                    pairs.push((key.to_owned(), value.to_owned()));
                }
            });
            if record_assumed {
                bump(
                    &mut self.counters.assumed_encoding,
                    "assumed encoding count overflow",
                )?;
            }
            for (key, value) in pairs {
                ir.model.attributes.push(SourceAttribute {
                    values: vec![Some(AttributeValue::String(value))],
                    ..SourceAttribute::new(
                        self.next_attr_id("doc")?,
                        AttributeTarget::Document.into(),
                        key,
                    )
                });
                self.maybe_admit(ir)?;
            }
        }
        Ok(())
    }

    fn emit_node_properties(
        &mut self,
        tree: &SegmentTree<'_>,
        structure: &Structure,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
        seg_id: SegmentId,
        node_idx: usize,
    ) -> Result<(), CodecError> {
        let Some(segment) = tree.segment(seg_id) else {
            return Ok(());
        };
        let occ = crate::ids::occurrence(node_idx);
        let target = if self.emitted_occurrences.contains(&occ) {
            Some(AttributeTarget::Occurrence(occ))
        } else if self.single_part_node == Some(node_idx) {
            self.root_def
                .clone()
                .map(AttributeTarget::ProductDefinition)
        } else {
            None
        };
        let mut emitted_keys = BTreeSet::new();
        for record in &segment.records {
            let mut record_assumed = false;
            let mut pairs = Vec::new();
            for_each_option(record.kind, |key, value, assumed| {
                if !PROPERTY_KEYS.contains(&key) {
                    return;
                }
                let trimmed = value.trim();
                if !trimmed.is_empty() && emitted_keys.insert(key.to_owned()) {
                    record_assumed |= assumed && (!key.is_ascii() || !trimmed.is_ascii());
                    pairs.push((key.to_owned(), trimmed.to_owned()));
                }
            });
            let Some(ref target) = target else {
                bump_by(
                    &mut self.counters.unattached_node_properties,
                    pairs.len(),
                    "unattached node property count overflow",
                )?;
                continue;
            };
            if record_assumed {
                bump(
                    &mut self.counters.assumed_encoding,
                    "assumed encoding count overflow",
                )?;
            }
            for (key, value) in pairs {
                ir.model.attributes.push(SourceAttribute {
                    values: vec![Some(AttributeValue::String(value))],
                    ..SourceAttribute::new(self.next_attr_id("node")?, target.clone().into(), key)
                });
                self.maybe_admit(ir)?;
            }
        }
        if let Some(node) = structure.nodes.get(node_idx) {
            for (slot_opt, attr_name) in [
                (node.config_name_slot, "refconfigname"),
                (node.full_description_slot, "fulldescriptionname"),
                (node.component_description_slot, "componentdescription"),
            ] {
                let Some(slot_id) = slot_opt else {
                    continue;
                };
                let Some(value) = tree.text(slot_id).map(str::trim).filter(|s| !s.is_empty())
                else {
                    continue;
                };
                if let Some(ref target) = target {
                    claimed.texts.insert(slot_id);
                    if emitted_keys.insert(attr_name.to_owned()) {
                        ir.model.attributes.push(SourceAttribute {
                            values: vec![Some(AttributeValue::String(value.to_owned()))],
                            ..SourceAttribute::new(
                                self.next_attr_id("node")?,
                                target.clone().into(),
                                attr_name.to_owned(),
                            )
                        });
                        self.maybe_admit(ir)?;
                    }
                } else {
                    claimed.texts.insert(slot_id);
                    bump(
                        &mut self.counters.unattached_node_properties,
                        "unattached node property count overflow",
                    )?;
                }
            }
            if let Some(name_slot) = node.name_slot {
                if !claimed.texts.contains(&name_slot) {
                    if let Some(name_text) = tree
                        .text(name_slot)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                    {
                        let refname_text = node
                            .refname_slot
                            .and_then(|s| tree.text(s))
                            .map(str::trim)
                            .filter(|s| !s.is_empty());
                        if let Some(ref target) = target {
                            if refname_text == Some(name_text) {
                                claimed.texts.insert(name_slot);
                            } else if emitted_keys.insert("display name".to_owned()) {
                                claimed.texts.insert(name_slot);
                                ir.model.attributes.push(SourceAttribute {
                                    values: vec![Some(AttributeValue::String(
                                        name_text.to_owned(),
                                    ))],
                                    ..SourceAttribute::new(
                                        self.next_attr_id("node")?,
                                        target.clone().into(),
                                        "display name".to_owned(),
                                    )
                                });
                                self.maybe_admit(ir)?;
                            }
                        }
                    }
                }
            }
        }
        Ok(())
    }

    fn emit_dim_annotation(
        &mut self,
        tree: &SegmentTree<'_>,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
        seg_id: SegmentId,
    ) -> Result<(), CodecError> {
        let Some(segment) = tree.segment(seg_id) else {
            return Ok(());
        };
        let mut native_options = NativeOptions::new();
        let mut source_settings = NativeOptions::new();
        let mut normal_opt: Option<Vector3> = None;
        let mut entity_type: Option<String> = None;
        let mut dim_category: Option<String> = None;
        for record in &segment.records {
            let mut record_assumed = false;
            for_each_option(record.kind, |key, value, assumed| {
                let trimmed = value.trim();
                if key == "n" {
                    normal_opt = parse_vec3(value);
                } else if DIM_NATIVE_KEYS.contains(&key) && !trimmed.is_empty() {
                    record_assumed |= assumed && !trimmed.is_ascii();
                    if key == "entitytype" {
                        entity_type = Some(trimmed.to_owned());
                    } else if key == "annotdimcategory" {
                        dim_category = Some(trimmed.to_owned());
                    }
                    if let (Ok(k), Some(v)) = (
                        CodecName::try_from(format!("edrawings:{key}")),
                        NonBlankString::new(trimmed.to_owned()),
                    ) {
                        native_options.insert(k, NativeOption::Text(Dimension::Literal(v)));
                    }
                } else if DIM_SETTING_KEYS.contains(&key) && !trimmed.is_empty() {
                    record_assumed |= assumed && !trimmed.is_ascii();
                    if let (Ok(k), Some(v)) = (
                        CodecName::try_from(format!("edrawings:{key}")),
                        NonBlankString::new(trimmed.to_owned()),
                    ) {
                        source_settings.insert(k, NativeOption::Text(Dimension::Literal(v)));
                    }
                }
            });
            if record_assumed {
                bump(
                    &mut self.counters.assumed_encoding,
                    "assumed encoding count overflow",
                )?;
            }
        }

        let mut collected = DimCollect::default();
        collect_dim_subtree(
            self.ctx,
            tree,
            claimed,
            seg_id,
            DimInherit {
                matrix: None,
                layer: None,
                text_align: None,
                text_rgb: None,
                colour_map: None,
                collect_texts: true,
            },
            self.unit_scale,
            &mut collected,
        )?;
        bump_by(
            &mut self.counters.undecoded_texts,
            collected.undecoded_texts,
            "undecoded text count overflow",
        )?;
        bump_by(
            &mut self.counters.non_rigid_text_matrices,
            collected.non_rigid_matrices,
            "non-rigid text matrix count overflow",
        )?;
        bump_by(
            &mut self.counters.extra_matrices,
            collected.extra_matrices,
            "extra matrix count overflow",
        )?;
        bump_by(
            &mut self.counters.assumed_encoding,
            collected.assumed_encoding,
            "assumed encoding count overflow",
        )?;
        bump_by(
            &mut self.counters.palette_drops,
            collected.palette_drops,
            "annotation palette drop count overflow",
        )?;
        let plane_normal = collected.r_normal.or(normal_opt);
        let text_lines: Vec<String> = collected
            .texts
            .iter()
            .map(|t| t.text.trim().to_owned())
            .filter(|s| !s.is_empty())
            .collect();
        let joined = (!text_lines.is_empty()).then(|| text_lines.join("\n"));
        let first_text = collected.texts.first();
        let anchor_mm = first_text.and_then(|t| t.anchor_mm);
        let matrix = first_text
            .and_then(|t| t.matrix)
            .or(collected.fallback_matrix);
        let placement =
            anchor_mm.map(|anchor| build_placement(anchor, collected.r_u, plane_normal, matrix));
        let text_anchor = joined
            .is_some()
            .then(|| first_text.and_then(|t| t.anchor))
            .flatten();
        let text_rgb = joined
            .is_some()
            .then(|| first_text.and_then(|t| t.rgb))
            .flatten();

        if joined.is_none()
            && placement.is_none()
            && collected.curves.is_empty()
            && collected.points.is_empty()
        {
            bump(
                &mut self.counters.empty_annotations,
                "empty annotation count overflow",
            )?;
            return Ok(());
        }

        let curve_ids = self.push_layer_curves(ir, claimed, collected.curves)?;
        self.push_layer_points(ir, claimed, collected.points)?;
        if joined.is_none() && placement.is_none() && curve_ids.is_empty() {
            return Ok(());
        }

        let targets = self.root_targets();
        let is_stated_dimension = is_numbered(&segment.name, "dim")
            && entity_type.as_deref() == Some("0:")
            && matches!(dim_category.as_deref(), Some("1:" | "2:"));
        let line_refs: Vec<&str> = text_lines.iter().map(String::as_str).collect();
        let classified = if is_stated_dimension {
            classify_dimension_text(&line_refs, self.length_to_mm, self.angle_is_degrees)
        } else {
            None
        };
        let mut semantics = Vec::new();

        if let Some((kind, value)) = classified {
            let dim_id = self.next_pmi_id("dim")?;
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

        let pres_id = self.next_pmi_id("pres")?;
        let form = if semantics.is_empty() {
            Some(PresentationForm::Note)
        } else {
            None
        };
        let mut presentation = Presentation::new(joined, placement, semantics);
        presentation.form = form;
        presentation.anchor = text_anchor;
        presentation.text_style = collected.text_font.to_text_style();
        presentation.curves = curve_ids;
        let mut pres_ann = PmiAnnotation::new(
            pres_id.clone(),
            targets,
            PmiDefinition::Presentation(presentation),
        );
        pres_ann.name = Some(segment.name.clone());
        pres_ann.native_options = native_options;
        pres_ann.source_settings = source_settings;
        ir.model.pmi.push(pres_ann);
        if let Some([r, g, b]) = text_rgb {
            ir.model.attributes.push(SourceAttribute {
                values: vec![Some(AttributeValue::String(format!(
                    "#{r:02x}{g:02x}{b:02x}"
                )))],
                ..SourceAttribute::new(
                    self.next_attr_id("pmi-colour")?,
                    AttributeTarget::Pmi(pres_id).into(),
                    ATTR_TEXT_COLOUR.to_owned(),
                )
            });
        }
        self.maybe_admit(ir)?;
        Ok(())
    }

    fn emit_view_layer_curves(
        &mut self,
        tree: &SegmentTree<'_>,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
        layer_seg: SegmentId,
        root_matrix: Option<[f32; 12]>,
    ) -> Result<(), CodecError> {
        let mut collected = DimCollect::default();
        let root_matrix = match root_matrix {
            Some(m) => collected.composed(m, None)?,
            None => None,
        };
        collect_dim_subtree(
            self.ctx,
            tree,
            claimed,
            layer_seg,
            DimInherit {
                matrix: root_matrix,
                layer: None,
                text_align: None,
                text_rgb: None,
                colour_map: None,
                collect_texts: false,
            },
            self.unit_scale,
            &mut collected,
        )?;
        bump_by(
            &mut self.counters.extra_matrices,
            collected.extra_matrices,
            "extra matrix count overflow",
        )?;
        bump_by(
            &mut self.counters.assumed_encoding,
            collected.assumed_encoding,
            "assumed encoding count overflow",
        )?;
        if !collected.curves.is_empty() {
            // discarded-value: standalone active-view layer strokes belong to PresentationLayer with no owning PMI presentation.
            let _ = self.push_layer_curves(ir, claimed, collected.curves)?;
        }
        if !collected.points.is_empty() {
            self.push_layer_points(ir, claimed, collected.points)?;
        }
        Ok(())
    }

    fn emit_body_perimeter_curves(
        &mut self,
        tree: &SegmentTree<'_>,
        structure: &Structure,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
    ) -> Result<(), CodecError> {
        let mut body_transforms: BTreeMap<u32, Vec<Transform>> = BTreeMap::new();
        // The instances of each body that no transform places.
        let mut unplaced: BTreeMap<u32, BTreeSet<usize>> = BTreeMap::new();
        let mut uncurved = BTreeSet::new();
        if let Some(node_idx) = self.single_part_node {
            let Some(node) = structure.nodes.get(node_idx) else {
                return Ok(());
            };
            let world_mm = match node.matrix {
                None | Some(NodeMatrix::NotFinite) => Some(Transform::identity()),
                Some(NodeMatrix::Finite(matrix)) => PositiveReal::new(self.unit_scale)
                    .and_then(|scale| matrix.scaled_translation(scale))
                    .map(|stored| {
                        stored
                            .nearest_rigid(RIGID_MATRIX_TOL)
                            .map_or(stored, Transform::from)
                    }),
            };
            if let Some(transform) = world_mm {
                let mut seen_bodies = BTreeSet::new();
                for &path_id in &node.body_path_ids {
                    if seen_bodies.insert(path_id) {
                        body_transforms.entry(path_id).or_default().push(transform);
                    }
                }
            }
        } else if !self.emitted_occurrences.is_empty() {
            let occ_transforms: BTreeMap<&OccurrenceId, Transform> = ir
                .model
                .occurrences
                .iter()
                .map(|occ| (&occ.id, occ.transform.unwrap_or_else(Transform::identity)))
                .collect();
            for (node_idx, node) in structure.nodes.iter().enumerate() {
                if !node.is_instance {
                    continue;
                }
                let occ_id = crate::ids::occurrence(node_idx);
                let Some(&transform) = occ_transforms.get(&occ_id) else {
                    continue;
                };
                let not_finite = matches!(node.matrix, Some(NodeMatrix::NotFinite));
                let mut seen_bodies = BTreeSet::new();
                for &path_id in &node.body_path_ids {
                    if !seen_bodies.insert(path_id) {
                        continue;
                    }
                    if not_finite {
                        unplaced.entry(path_id).or_default().insert(node_idx);
                    } else {
                        body_transforms.entry(path_id).or_default().push(transform);
                    }
                }
            }
        }
        if body_transforms.is_empty() && unplaced.is_empty() {
            return Ok(());
        }
        let mut batch = Vec::new();
        for body in &structure.bodies {
            let transforms = body_transforms.get(&body.path_id);
            let skipped = unplaced.get(&body.path_id);
            if transforms.is_none() && skipped.is_none() {
                continue;
            }
            let mut slots = Vec::new();
            collect_perimeter_slots(tree, body.seg_id, claimed, &mut slots);
            for slot_id in slots {
                if !has_dim_curve_record(tree, slot_id) {
                    continue;
                }
                uncurved.extend(skipped.into_iter().flatten().copied());
                let mut slot_geoms = Vec::new();
                let mut all_ok = true;
                for &transform in transforms.into_iter().flatten() {
                    match read_dim_curves(
                        self.ctx,
                        tree,
                        slot_id,
                        CurveFrame::WorldMm(transform),
                        self.unit_scale,
                    )? {
                        Some(geoms) => slot_geoms.extend(geoms),
                        None => {
                            all_ok = false;
                            break;
                        }
                    }
                }
                if all_ok && !slot_geoms.is_empty() {
                    batch.push((slot_id, SEG_PERIMETER.to_owned(), slot_geoms));
                }
            }
        }
        self.counters.unplaced_perimeters = uncurved.len();
        if !batch.is_empty() {
            // discarded-value: body perimeter curves belong to PresentationLayer("a_perim").
            let _ = self.push_layer_curves(ir, claimed, batch)?;
        }
        Ok(())
    }

    fn ensure_layer(&mut self, ir: &mut CadIr, layer_name: &str) -> Result<usize, CodecError> {
        if let Some(pos) = ir
            .model
            .presentation_layers
            .iter()
            .position(|layer| layer.name == layer_name)
        {
            return Ok(pos);
        }
        let bytes = u64_from_index(layer_name.len())
            .checked_add(CURVE_OVERHEAD_BYTES)
            .ok_or_else(|| CodecError::malformed("annotation layer size overflow"))?;
        self.ctx.retain_bytes(bytes, RETAIN_ANNOT_CURVE)?;
        let pos = ir.model.presentation_layers.len();
        let id = LayerId::from(cadmpeg_ir::ids::Identity::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "layer"),
            pos,
        ));
        ir.model
            .presentation_layers
            .push(PresentationLayer::new(id, layer_name.to_owned()));
        Ok(pos)
    }

    fn push_layer_curves(
        &mut self,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
        curves: Vec<(u32, String, Vec<SolvedCurveGeometry>)>,
    ) -> Result<Vec<CurveId>, CodecError> {
        let mut curve_ids = Vec::new();
        for (slot_id, layer_name, geoms) in curves {
            let layer_pos = self.ensure_layer(ir, &layer_name)?;
            for geom in geoms {
                let bytes = match &geom {
                    SolvedCurveGeometry::Polyline(polyline) => {
                        u64_from_index(polyline.point_count())
                            .checked_mul(CURVE_POINT_BYTES)
                            .and_then(|n| n.checked_add(CURVE_OVERHEAD_BYTES))
                    }
                    _ => CURVE_OVERHEAD_BYTES.checked_add(CURVE_CIRCLE_BYTES),
                }
                .ok_or_else(|| CodecError::malformed("annotation curve size overflow"))?;
                self.ctx.retain_bytes(bytes, RETAIN_ANNOT_CURVE)?;
                let curve_id = self.next_curve_id()?;
                ir.geometry
                    .curves
                    .push(Curve::new(curve_id.clone(), CurveGeometry::Solved(geom)));
                if let Some(layer) = ir.model.presentation_layers.get_mut(layer_pos) {
                    layer.items.insert(
                        PresentationItem::Curve {
                            curve: curve_id.clone(),
                        }
                        .into(),
                    );
                }
                curve_ids.push(curve_id);
                self.maybe_admit(ir)?;
            }
            claimed.objects.insert(slot_id);
        }
        Ok(curve_ids)
    }

    fn push_layer_points(
        &mut self,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
        points: Vec<(u32, String, Vec<FinitePoint3>)>,
    ) -> Result<(), CodecError> {
        let point_bytes = CURVE_OVERHEAD_BYTES
            .checked_add(CURVE_POINT_BYTES)
            .ok_or_else(|| CodecError::malformed("annotation point size overflow"))?;
        for (slot_id, layer_name, positions) in points {
            let layer_pos = self.ensure_layer(ir, &layer_name)?;
            for pos in positions {
                self.ctx.retain_bytes(point_bytes, RETAIN_ANNOT_CURVE)?;
                let point_id = self.next_point_id()?;
                ir.geometry
                    .points
                    .push(IrPoint::new(point_id.clone(), pos, None));
                if let Some(layer) = ir.model.presentation_layers.get_mut(layer_pos) {
                    layer
                        .items
                        .insert(PresentationItem::Point { point: point_id }.into());
                }
                self.maybe_admit(ir)?;
            }
            claimed.objects.insert(slot_id);
        }
        Ok(())
    }

    fn emit_hole_marker(
        &mut self,
        tree: &SegmentTree<'_>,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
        seg_id: SegmentId,
        axis_line_slot: Option<u32>,
    ) -> Result<(), CodecError> {
        let Some(segment) = tree.segment(seg_id) else {
            return Ok(());
        };
        let Some(axis_num_str) = segment.name.strip_prefix("axis") else {
            return Ok(());
        };
        let axis_num = axis_num_str.parse::<u32>().ok();
        let mut diameter: Option<f64> = None;
        let mut line_mm: Option<(FinitePoint3, Option<NonzeroVector<3>>)> = None;
        let mut star_mm: Option<FinitePoint3> = None;

        if let Some(slot_id) = axis_line_slot {
            if let Some(found) = read_line_object(tree, slot_id, self.unit_scale) {
                claimed.objects.insert(slot_id);
                line_mm = Some(found);
            }
        }

        for record in &segment.records {
            if for_each_option(record.kind, |k, v, _| {
                if k == "diameter" {
                    diameter = v.trim().parse::<f64>().ok().or(diameter);
                }
            }) {
                continue;
            }
            if let RecordKind::Slot { id, .. } = record.kind {
                if let Some(found) = read_line_object(tree, id, self.unit_scale) {
                    claimed.objects.insert(id);
                    if line_mm.is_none() {
                        line_mm = Some(found);
                    }
                }
                if let Some(pt) = read_marker_object(tree, id, self.unit_scale) {
                    claimed.objects.insert(id);
                    if star_mm.is_none() {
                        star_mm = Some(pt);
                    }
                }
            }
        }
        for &child in &segment.children {
            let Some(child_seg) = tree.segment(child) else {
                continue;
            };
            for record in &child_seg.records {
                if let RecordKind::Slot { id, .. } = record.kind {
                    if let Some(pt) = read_marker_object(tree, id, self.unit_scale) {
                        claimed.objects.insert(id);
                        if star_mm.is_none() {
                            star_mm = Some(pt);
                        }
                    }
                }
            }
        }

        let pos_mm = line_mm.map(|(p, _)| p).or(star_mm);
        let dir = line_mm.and_then(|(_, direction)| direction);
        let diameter_mm = diameter
            .map(|d| d * self.unit_scale)
            .filter(|d| d.is_finite() && *d > 0.0);
        if diameter_mm.is_none() && pos_mm.is_none() {
            bump(
                &mut self.counters.empty_annotations,
                "empty annotation count overflow",
            )?;
            return Ok(());
        }

        let targets = match axis_num.and_then(|n| self.axis_to_node.get(&n).copied()) {
            Some(Some(node_idx)) => {
                let occ = crate::ids::occurrence(node_idx);
                if self.emitted_occurrences.contains(&occ) {
                    vec![PmiTarget::Occurrence { occurrence: occ }.into()]
                } else {
                    self.root_targets()
                }
            }
            Some(None) => {
                bump(
                    &mut self.counters.ambiguous_axis_links,
                    "ambiguous axis link count overflow",
                )?;
                self.root_targets()
            }
            None => self.root_targets(),
        };

        let mut semantics = Vec::new();
        if let Some(d_mm) = diameter_mm {
            if let Some(value) = PmiValue::new(d_mm, PmiQuantity::Length) {
                let dim_id = self.next_pmi_id("hole")?;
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

        let placement = pos_mm.map(Placement::Point);
        let radius = diameter_mm.and_then(|d| NonNegativeLength::new(d * 0.5));
        let pres_id = self.next_pmi_id("hole-mark")?;
        let mut presentation = Presentation::new(None, placement, semantics);
        presentation.form = Some(PresentationForm::CenterMark { radius });
        let mut ann =
            PmiAnnotation::new(pres_id, targets, PmiDefinition::Presentation(presentation));
        ann.name = Some(segment.name.clone());
        ir.model.pmi.push(ann);
        self.maybe_admit(ir)?;
        Ok(())
    }

    fn emit_mass_properties(
        &mut self,
        tree: &SegmentTree<'_>,
        ir: &mut CadIr,
        seg_id: SegmentId,
    ) -> Result<(), CodecError> {
        let Some(ref root_def) = self.root_def.clone() else {
            return Ok(());
        };
        let Some(segment) = tree.segment(seg_id) else {
            return Ok(());
        };
        let mut fields: BTreeMap<String, String> = BTreeMap::new();
        let mut material_assumed = false;
        for record in &segment.records {
            for_each_option(record.kind, |k, v, assumed| {
                let trimmed = v.trim();
                if k == "material" {
                    material_assumed = assumed && !trimmed.is_ascii();
                }
                fields.insert(k.to_owned(), trimmed.to_owned());
            });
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
                    let axes = match (
                        vec3_fields(&fields, "lx"),
                        vec3_fields(&fields, "ly"),
                        vec3_fields(&fields, "lz"),
                    ) {
                        // Each stated vector is the image of one local
                        // axis, so it is a column.
                        (Some(lx), Some(ly), Some(lz)) => Transform::affine([
                            [lx[0], ly[0], lz[0], 0.0],
                            [lx[1], ly[1], lz[1], 0.0],
                            [lx[2], ly[2], lz[2], 0.0],
                        ])
                        .filter(Transform::is_proper_rigid),
                        _ => None,
                    };
                    Some(PrincipalInertia {
                        axes,
                        ..PrincipalInertia::new([mx, my, mz])
                    })
                } else {
                    None
                }
            }
            _ => None,
        };

        let volume = get_f64("volume").and_then(|v| FiniteReal::new(v * CUBIC_MM_PER_CUBIC_M));
        let area = get_f64("area").and_then(|a| FiniteReal::new(a * SQUARE_MM_PER_SQUARE_M));
        let stated = |keys: &[&str]| keys.iter().any(|key| fields.contains_key(*key));
        let unread = [
            mass.is_none() && stated(&["mass"]),
            center_of_mass.is_none()
                && stated(&["grav_center_x", "grav_center_y", "grav_center_z"]),
            inertia.is_none() && stated(&["px", "py", "pz"]),
            volume.is_none() && stated(&["volume"]),
            area.is_none() && stated(&["area"]),
        ];
        bump_by(
            &mut self.counters.unread_mass_values,
            unread.into_iter().filter(|&unread| unread).count(),
            "unread mass property count overflow",
        )?;

        let material = match fields
            .get("material")
            .map(|raw| raw.trim_matches('"').trim().to_owned())
            .filter(|name| !name.is_empty())
        {
            Some(name) => {
                if material_assumed {
                    bump(
                        &mut self.counters.assumed_encoding,
                        "assumed encoding count overflow",
                    )?;
                }
                let id = PhysicalMaterialId::compose(
                    &cadmpeg_ir::identity_namespace!("edrawings", "model", "physical_material"),
                    ir.model.physical_materials.len(),
                );
                ir.model.physical_materials.push(PhysicalMaterial {
                    name: Some(name),
                    ..PhysicalMaterial::new(id.clone())
                });
                Some(id)
            }
            None => None,
        };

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
        if let Some(volume) = volume {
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
        if let Some(area) = area {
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

    fn emit_sketch_bitmap(
        &mut self,
        tree: &SegmentTree<'_>,
        ir: &mut CadIr,
        claimed: &mut ClaimedSide,
        seg_id: SegmentId,
    ) -> Result<(), CodecError> {
        let Some(segment) = tree.segment(seg_id) else {
            return Ok(());
        };
        let (matrix, extra_mats) = first_segment_matrix(tree, segment)?;
        bump_by(
            &mut self.counters.extra_matrices,
            extra_mats,
            "extra matrix count overflow",
        )?;
        let image_name = find_texture_image_name(tree, seg_id);
        let Some(found) = image_name
            .as_deref()
            .and_then(|name| self.images.in_stream(name))
        else {
            bump(
                &mut self.counters.dropped_sketch_bitmaps,
                "dropped sketch bitmap count overflow",
            )?;
            return Ok(());
        };
        let image = found.value.image;
        let asset_id = AssetId::compose(
            &cadmpeg_ir::identity_namespace!("edrawings", "model", "asset"),
            IdentityKey::encode_segment(&format!("sketch-{}", self.next_asset)),
        );
        if let Some((asset, _)) =
            super::images::image_asset(self.ctx, RETAIN_IMAGE, asset_id.clone(), &image, None)?
        {
            bump_by(
                &mut self.counters.duplicate_images,
                usize::from(found.contested),
                "duplicate image count overflow",
            )?;
            claimed.objects.extend(found.value.reopened_id);
            bump(&mut self.next_asset, "sketch asset index overflow")?;
            ir.model.assets.push(asset);
            let placement = matrix.and_then(|matrix| {
                let [.., x, y, z] = matrix.map(|value| f64::from(value) * self.unit_scale);
                let origin = FinitePoint3::new(Point3::new(x, y, z))?;
                let matrix = column_transform(&matrix, 1.0);
                Some(build_placement(origin, None, None, matrix))
            });
            if matrix.is_some() && !matches!(placement, Some(Placement::Plane { .. })) {
                bump(
                    &mut self.counters.non_rigid_picture_matrices,
                    "non-rigid picture matrix count overflow",
                )?;
            }
            let pres_id = self.next_pmi_id("sketch-image")?;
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
            bump(
                &mut self.counters.dropped_sketch_bitmaps,
                "dropped sketch bitmap count overflow",
            )?;
        }
        Ok(())
    }

    fn emit_losses(
        &self,
        tree: &SegmentTree<'_>,
        claimed: &ClaimedSide,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let c = &self.counters;
        if c.assumed_encoding > 0 {
            losses.push(EdrawingsLossCode::PropertyEncodingAssumed.note(format!(
                "{} user option strings contain non-ASCII bytes without a stated code page or \
                 malformed UTF-16LE; Latin-1 or lossy UTF-16 decoding was assumed",
                c.assumed_encoding
            )));
        }
        if c.palette_drops > 0 {
            losses.push(EdrawingsLossCode::AnnotationColourUnresolved.note(format!(
                "{} indexed annotation text colour records referenced a missing or out-of-range colour map and were dropped",
                c.palette_drops
            )));
        }
        if c.unread_mass_values > 0 {
            losses.push(EdrawingsLossCode::PropertyNotTransferred.note(format!(
                "{} stated mass properties were not numbers in the range of the document and were not transferred",
                c.unread_mass_values
            )));
        }
        if c.unattached_node_properties > 0 {
            losses.push(EdrawingsLossCode::PropertyNotTransferred.note(format!(
                "{} node metadata properties had no emitted occurrence and were not attached to the root product",
                c.unattached_node_properties
            )));
        }
        if c.dropped_sketch_bitmaps > 0 || c.inactive_sketch_bitmaps > 0 {
            let mut parts = Vec::new();
            if c.dropped_sketch_bitmaps > 0 {
                parts.push(format!(
                    "{} sketch picture carriers lacked a unique supported embedded image payload",
                    c.dropped_sketch_bitmaps
                ));
            }
            if c.inactive_sketch_bitmaps > 0 {
                parts.push(format!(
                    "{} sketch picture carriers in non-active configurations were skipped",
                    c.inactive_sketch_bitmaps
                ));
            }
            losses.push(EdrawingsLossCode::SketchBitmapNotTransferred.note(parts.join("; ")));
        }
        if c.inactive_hole_markers > 0
            || c.empty_annotations > 0
            || c.ambiguous_axis_links > 0
            || c.duplicate_images > 0
            || c.non_rigid_text_matrices > 0
            || c.non_rigid_picture_matrices > 0
        {
            let mut parts = Vec::new();
            if c.inactive_hole_markers > 0 {
                parts.push(format!(
                    "{} hole markers in non-active configurations",
                    c.inactive_hole_markers
                ));
            }
            if c.empty_annotations > 0 {
                parts.push(format!(
                    "{} annotations without text or position",
                    c.empty_annotations
                ));
            }
            if c.ambiguous_axis_links > 0 {
                parts.push(format!(
                    "{} hole markers with ambiguous shared axislineseg links attached to root",
                    c.ambiguous_axis_links
                ));
            }
            if c.duplicate_images > 0 {
                parts.push(format!(
                    "{} sketch pictures whose image name has differing payloads (the first was used)",
                    c.duplicate_images
                ));
            }
            if c.non_rigid_text_matrices > 0 {
                parts.push(format!(
                    "{} annotation text matrices with non-unit scale or reflection",
                    c.non_rigid_text_matrices
                ));
            }
            if c.non_rigid_picture_matrices > 0 {
                parts.push(format!(
                    "{} sketch picture matrices with non-unit scale or reflection",
                    c.non_rigid_picture_matrices
                ));
            }
            losses.push(
                EdrawingsLossCode::AnnotationNotTransferred
                    .note(format!("{}; not transferred as stated", parts.join(", "))),
            );
        }
        if c.named_views > 0 || c.annot_views > 0 || c.pz_matrices > 0 {
            let mut parts = Vec::new();
            if c.named_views > 0 {
                parts.push(format!("{} named views", c.named_views));
            }
            if c.annot_views > 0 {
                parts.push(format!("{} annotation views", c.annot_views));
            }
            if c.pz_matrices > 0 {
                parts.push(format!("{} zoom matrices", c.pz_matrices));
            }
            losses.push(EdrawingsLossCode::SavedViewsDropped.note(format!(
                "{} could not be projected to a neutral view and were not transferred",
                parts.join(", ")
            )));
        }
        if c.cameras > 0 {
            losses.push(EdrawingsLossCode::CamerasDropped.note(format!(
                "{} cameras could not be projected to a neutral view and were not transferred",
                c.cameras
            )));
        }
        if c.section_planes > 0 {
            losses.push(EdrawingsLossCode::SectionPlanesDropped.note(format!(
                "{} section planes have no neutral IR type and were not transferred",
                c.section_planes
            )));
        }
        if c.reviews > 0 || c.sheet_reviews > 0 || c.comments > 0 {
            let mut parts = Vec::new();
            if c.reviews > 0 {
                parts.push(format!("{} review segments", c.reviews));
            }
            if c.sheet_reviews > 0 {
                parts.push(format!("{} sheet review segments", c.sheet_reviews));
            }
            if c.comments > 0 {
                parts.push(format!("{} comments", c.comments));
            }
            losses.push(EdrawingsLossCode::MarkupsDropped.note(format!(
                "{} have no neutral IR type and were not transferred",
                parts.join(", ")
            )));
        }
        if c.exploded_states > 0 {
            losses.push(EdrawingsLossCode::ExplodedStatesDropped.note(format!(
                "{} exploded view references were not transferred",
                c.exploded_states
            )));
        }
        if c.animations > 0 {
            losses.push(EdrawingsLossCode::AnimationsDropped.note(format!(
                "{} animations have no neutral IR type and were not transferred",
                c.animations
            )));
        }
        if c.extra_matrices > 0 {
            losses.push(EdrawingsLossCode::StructurePlacementIgnored.note(format!(
                "{} extra non-identity modelling matrix(es) in annotation segment(s) were not applied",
                c.extra_matrices
            )));
        }
        if c.unplaced_perimeters > 0 {
            losses.push(EdrawingsLossCode::StructurePlacementInvalid.note(format!(
                "{} body instance(s) hold a non-finite placement; their a_perim curves are not \
                 projected",
                c.unplaced_perimeters
            )));
        }
        if c.extra_mass_configs > 0 || c.duplicate_massprops > 0 {
            let mut parts = Vec::new();
            if c.extra_mass_configs > 0 {
                parts.push(format!(
                    "{} mass property records for non-active configurations",
                    c.extra_mass_configs
                ));
            }
            if c.duplicate_massprops > 0 {
                parts.push(format!(
                    "{} duplicate mass property records in the active scope",
                    c.duplicate_massprops
                ));
            }
            losses.push(EdrawingsLossCode::MassPropertiesConfigDropped.note(format!(
                "{} have no separate target and were not transferred",
                parts.join(", ")
            )));
        }

        let unmapped_texts = tree
            .texts
            .keys()
            .filter(|id| !claimed.texts.contains(id))
            .count();
        let unclaimed_undecoded = tree
            .reopened
            .values()
            .filter(|obj| !claimed.texts.contains(&obj.id))
            .flat_map(|obj| obj.records.iter())
            .filter(|rec| match rec.kind {
                RecordKind::Text(span) => matches!(
                    tree.parse_record(span),
                    Some(Record::Text { encoding, text, .. }) if decode_text(encoding, text).is_none()
                ),
                _ => false,
            })
            .count();
        let undecoded_texts = c
            .undecoded_texts
            .checked_add(unclaimed_undecoded)
            .ok_or_else(|| CodecError::malformed("undecoded text count overflow"))?;
        let total_dropped_texts = c
            .privacy_path_texts
            .checked_add(c.config_name_texts)
            .and_then(|n| n.checked_add(c.animation_texts))
            .and_then(|n| n.checked_add(c.other_config_dim_texts))
            .and_then(|n| n.checked_add(c.other_config_node_texts))
            .and_then(|n| n.checked_add(undecoded_texts))
            .and_then(|n| n.checked_add(unmapped_texts))
            .ok_or_else(|| CodecError::malformed("dropped text count overflow"))?;
        if total_dropped_texts > 0 {
            let other_cfg_nodes_clause = if c.other_config_node_texts > 0 {
                format!(
                    ", {} non-active configuration texts",
                    c.other_config_node_texts
                )
            } else {
                String::new()
            };
            let undecoded_clause = if undecoded_texts > 0 {
                format!(", {undecoded_texts} undecodable texts")
            } else {
                String::new()
            };
            losses.push(EdrawingsLossCode::TextNotTransferred.note(format!(
                "{total_dropped_texts} text objects were not transferred ({} source paths omitted, {} configuration names, {} animation texts, {} non-active configuration annotations{other_cfg_nodes_clause}{undecoded_clause}, {} unlinked texts)",
                c.privacy_path_texts,
                c.config_name_texts,
                c.animation_texts,
                c.other_config_dim_texts,
                unmapped_texts
            )));
        }
        Ok(())
    }
}

fn next_key(next: &mut usize, prefix: &str) -> Result<IdentityKey, CodecError> {
    let key = IdentityKey::encode_segment(&format!("{prefix}-{next}"));
    bump(next, "annotation identity index overflow")?;
    Ok(key)
}

fn segment_has_markup_content(segment: &Segment<'_>) -> bool {
    !segment.children.is_empty()
        || segment.records.iter().any(|record| {
            matches!(
                record.kind,
                RecordKind::Slot { .. }
                    | RecordKind::UserOption(_)
                    | RecordKind::UserOptionWide(_)
                    | RecordKind::UserIndexData(_)
                    | RecordKind::Include { .. }
                    | RecordKind::Text(_)
                    | RecordKind::Image(_)
                    | RecordKind::Marker(_)
                    | RecordKind::Line { .. }
                    | RecordKind::Polyline(_)
                    | RecordKind::Polygon(_)
                    | RecordKind::Circle { .. }
                    | RecordKind::CircularArc { .. }
                    | RecordKind::Ellipse { .. }
                    | RecordKind::EllipticalArc(_)
                    | RecordKind::PolyPolyline(_)
                    | RecordKind::NurbsCurve(_)
                    | RecordKind::Grid
            )
        })
}

fn claim_hole_marker_objects(
    tree: &SegmentTree<'_>,
    claimed: &mut ClaimedSide,
    seg_id: SegmentId,
) -> Result<(), CodecError> {
    let Some(segment) = tree.segment(seg_id) else {
        return Ok(());
    };
    for record in &segment.records {
        if let RecordKind::Slot {
            id, closed_segment, ..
        } = record.kind
        {
            if slot_segment(closed_segment)
                .and_then(|cid| tree.segment(cid))
                .is_some_and(|s| s.name.starts_with("axis"))
            {
                claimed.objects.insert(id);
            }
        }
    }
    for &child in &segment.children {
        let Some(child_seg) = tree.segment(child) else {
            continue;
        };
        if !child_seg.name.starts_with("axis") {
            continue;
        }
        claim_subtree_slots(tree, &mut claimed.objects, child, None)?;
    }
    Ok(())
}

/// Claims the slots of a segment subtree, all or those of one kind, and
/// returns how many of them no earlier reader claimed.
fn claim_subtree_slots(
    tree: &SegmentTree<'_>,
    claimed: &mut BTreeSet<u32>,
    seg_id: SegmentId,
    only: Option<SlotKind>,
) -> Result<usize, CodecError> {
    let Some(segment) = tree.segment(seg_id) else {
        return Ok(0);
    };
    let mut count = 0_usize;
    for record in &segment.records {
        if let RecordKind::Slot { id, kind, .. } = record.kind {
            if only.is_none_or(|only| only == kind) {
                bump_by(
                    &mut count,
                    usize::from(claimed.insert(id)),
                    "claimed slot count overflow",
                )?;
            }
        }
    }
    for &child in &segment.children {
        let child_count = claim_subtree_slots(tree, claimed, child, only)?;
        bump_by(&mut count, child_count, "claimed slot count overflow")?;
    }
    Ok(count)
}

fn claim_inactive_includes_texts(
    tree: &SegmentTree<'_>,
    claimed: &mut ClaimedSide,
    seg_id: SegmentId,
) -> Result<(usize, usize), CodecError> {
    let Some(segment) = tree.segment(seg_id) else {
        return Ok((0, 0));
    };
    let mut paths = 0_usize;
    let mut others = 0_usize;
    for record in &segment.records {
        if let RecordKind::Slot {
            id,
            kind: SlotKind::Text,
            closed_segment,
        } = record.kind
        {
            let closed_name = slot_segment(closed_segment)
                .and_then(|cid| tree.segment(cid))
                .map(|s| s.name.as_str());
            if tree.texts.contains_key(&id) && claimed.texts.insert(id) {
                if closed_name == Some("path") {
                    bump(&mut paths, "privacy path text count overflow")?;
                } else {
                    bump(&mut others, "inactive config node text count overflow")?;
                }
            }
        }
    }
    for &child in &segment.children {
        let (p, o) = claim_inactive_includes_texts(tree, claimed, child)?;
        bump_by(&mut paths, p, "privacy path text count overflow")?;
        bump_by(&mut others, o, "inactive config node text count overflow")?;
    }
    Ok((paths, others))
}

fn animation_has_explode(tree: &SegmentTree<'_>, seg_id: SegmentId) -> bool {
    let Some(segment) = tree.segment(seg_id) else {
        return false;
    };
    let mut found = false;
    for record in &segment.records {
        for_each_option(record.kind, |k, v, _| {
            if k == "explviewname" && !v.trim().is_empty() {
                found = true;
            }
        });
        if found {
            return true;
        }
    }
    if let Some(child) = tree.child_named(seg_id, "explviewname") {
        if segment.records.iter().any(|record| match record.kind {
            RecordKind::Slot {
                id,
                kind: SlotKind::Text,
                closed_segment,
            } if slot_segment(closed_segment) == Some(child) => {
                tree.text(id).is_some_and(|t| !t.trim().is_empty())
            }
            _ => false,
        }) {
            return true;
        }
        if let Some(child_seg) = tree.segment(child) {
            for record in &child_seg.records {
                if let RecordKind::Slot {
                    id,
                    kind: SlotKind::Text,
                    ..
                } = record.kind
                {
                    if tree.text(id).is_some_and(|t| !t.trim().is_empty()) {
                        return true;
                    }
                }
            }
        }
    }
    false
}

#[derive(Clone)]
struct DimInherit {
    matrix: Option<Transform>,
    layer: Option<(SegmentId, String, bool)>,
    text_align: Option<TextAnchor>,
    text_rgb: Option<[u8; 3]>,
    colour_map: Option<Rc<[[u8; 3]]>>,
    collect_texts: bool,
}

fn apply_dim_style(
    tree: &SegmentTree<'_>,
    kind: RecordKind<'_>,
    version: (u16, u16),
    unit_scale: f64,
    state: &mut DimInherit,
    text_font: &mut DecodedFont,
    palette_drops: &mut usize,
) -> Result<bool, CodecError> {
    let mut dummy_line_rgb = None;
    match kind {
        RecordKind::TextFont(span) => {
            if let Some(Record::TextFont(font)) = tree.parse_record(span) {
                apply_text_font(&font, version, unit_scale, text_font);
            }
            Ok(true)
        }
        RecordKind::TextAlignment(byte) => {
            state.text_align = decode_alignment(byte);
            Ok(true)
        }
        RecordKind::Colour { mask, rgb } => {
            apply_colour(mask, rgb, &mut dummy_line_rgb, &mut state.text_rgb);
            Ok(true)
        }
        RecordKind::ColourMap(span) => {
            if let Some(Record::ColourMap {
                format,
                count,
                colours,
            }) = tree.parse_record(span)
            {
                if let Some(table) = decode_colour_map(format, count, colours) {
                    state.colour_map = Some(Rc::from(table));
                }
            }
            Ok(true)
        }
        RecordKind::ColourByIndex { mask, index } => {
            match state
                .colour_map
                .as_deref()
                .and_then(|table| table.get(usize::from(index)))
            {
                Some(&rgb) => apply_colour(mask, rgb, &mut dummy_line_rgb, &mut state.text_rgb),
                None if super::drawings::colour_targets(mask).1 => {
                    bump(palette_drops, "annotation palette drop count overflow")?;
                }
                None => {}
            }
            Ok(true)
        }
        _ => Ok(false),
    }
}

fn collect_dim_subtree(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    claimed: &mut ClaimedSide,
    seg_id: SegmentId,
    mut state: DimInherit,
    unit_scale: f64,
    out: &mut DimCollect,
) -> Result<(), CodecError> {
    let Some(segment) = tree.segment(seg_id) else {
        return Ok(());
    };
    let name = segment.name.as_str();
    if !state.collect_texts && name == "dim_annot" {
        return Ok(());
    }
    let parent_matrix = state.matrix;
    if name.starts_with("layer") {
        let (layer_name, layer_assumed) = layer_display_name(tree, seg_id);
        state.layer = Some((seg_id, layer_name, layer_assumed));
    }
    let (first_matrix, extra_mats) = first_segment_matrix(tree, segment)?;
    bump_by(
        &mut out.extra_matrices,
        extra_mats,
        "extra matrix count overflow",
    )?;
    if let Some(m) = first_matrix {
        state.matrix = out.composed(m, parent_matrix)?;
        if name.starts_with("textseg") && out.fallback_matrix.is_none() {
            out.fallback_matrix = state.matrix;
        }
    }
    let version = tree.grammar.version();
    for record in &segment.records {
        if name == "r"
            && for_each_option(record.kind, |k, v, _| match k {
                "n" => out.r_normal = parse_vec3(v).or(out.r_normal),
                "u" => out.r_u = parse_vec3(v).or(out.r_u),
                _ => {}
            })
        {
            continue;
        }
        if state.collect_texts
            && apply_dim_style(
                tree,
                record.kind,
                version,
                unit_scale,
                &mut state,
                &mut out.text_font,
                &mut out.palette_drops,
            )?
        {
            continue;
        }
        if let RecordKind::Slot {
            id, closed_segment, ..
        } = record.kind
        {
            let closed_seg = slot_segment(closed_segment).and_then(|cid| tree.segment(cid));
            let closed_is_text = closed_seg.is_some_and(|s| s.name.starts_with("textseg"));
            if state.collect_texts
                && (closed_is_text || name.starts_with("textseg") || name.starts_with("text"))
            {
                let child_matrix = match closed_seg {
                    Some(child_seg) => first_segment_matrix(tree, child_seg)?.0,
                    None => None,
                };
                let mat = match child_matrix {
                    Some(inner) => out.composed(inner, state.matrix)?,
                    None => state.matrix,
                };
                if mat.is_some_and(|m| rigid_matrix(m).is_none()) {
                    bump(
                        &mut out.non_rigid_matrices,
                        "non-rigid text matrix count overflow",
                    )?;
                }
                let (entry, undecoded) =
                    read_text_slot(tree, id, mat, state.text_align, state.text_rgb, unit_scale)?;
                bump_by(
                    &mut out.undecoded_texts,
                    undecoded,
                    "undecoded text count overflow",
                )?;
                if let Some(entry) = entry {
                    claimed.texts.insert(id);
                    out.texts.push(entry);
                } else if undecoded > 0 {
                    claimed.texts.insert(id);
                }
            }
            if !claimed.objects.contains(&id) && has_dim_layer_record(tree, id, true) {
                let slot_layer = state.layer.clone().or_else(|| {
                    let cid = slot_segment(closed_segment)?;
                    let seg = tree.segment(cid)?;
                    if !seg.name.starts_with("layer") {
                        return None;
                    }
                    let (layer_name, layer_assumed) = layer_display_name(tree, cid);
                    Some((cid, layer_name, layer_assumed))
                });
                if let Some((layer_seg_id, layer_name, layer_assumed)) = slot_layer {
                    if out.seen_curve_slots.insert(id) {
                        let child_matrix = match closed_seg {
                            Some(child_seg) => first_segment_matrix(tree, child_seg)?.0,
                            None => None,
                        };
                        let mat = match child_matrix {
                            Some(inner) => out.composed(inner, state.matrix)?,
                            None => state.matrix,
                        };
                        if let Some(geom) = read_dim_geometry(
                            ctx,
                            tree,
                            id,
                            CurveFrame::StreamUnits(mat.unwrap_or_else(Transform::identity)),
                            unit_scale,
                            true,
                        )? {
                            if (!geom.curves.is_empty() || !geom.points.is_empty())
                                && layer_assumed
                                && out.seen_assumed_layers.insert(layer_seg_id)
                            {
                                bump(&mut out.assumed_encoding, "assumed encoding count overflow")?;
                            }
                            if !geom.curves.is_empty() {
                                out.curves.push((id, layer_name.clone(), geom.curves));
                            }
                            if !geom.points.is_empty() {
                                out.points.push((id, layer_name, geom.points));
                            }
                        }
                    }
                }
            }
        }
    }
    for &child in &segment.children {
        collect_dim_subtree(ctx, tree, claimed, child, state.clone(), unit_scale, out)?;
    }
    Ok(())
}

fn read_text_slot(
    tree: &SegmentTree<'_>,
    id: u32,
    matrix: Option<Transform>,
    anchor: Option<TextAnchor>,
    rgb: Option<[u8; 3]>,
    unit_scale: f64,
) -> Result<(Option<DimText>, usize), CodecError> {
    let mut undecoded = 0_usize;
    if let Some(reopened) = tree.reopened_object(id) {
        for record in &reopened.records {
            if let RecordKind::Text(span) = record.kind {
                let Some(Record::Text {
                    encoding,
                    anchor: anchor_pt,
                    text,
                    ..
                }) = tree.parse_record(span)
                else {
                    continue;
                };
                let Some(decoded) = decode_text(encoding, text) else {
                    bump(&mut undecoded, "undecoded text count overflow")?;
                    continue;
                };
                let anchor_mm = transform_point_mm(
                    anchor_pt,
                    matrix.unwrap_or_else(Transform::identity),
                    unit_scale,
                );
                return Ok((
                    Some(DimText {
                        text: decoded,
                        anchor_mm,
                        matrix,
                        anchor,
                        rgb,
                    }),
                    undecoded,
                ));
            }
        }
    }
    let fallback = tree.text(id).map(|text| DimText {
        text: text.to_owned(),
        anchor_mm: None,
        matrix,
        anchor,
        rgb,
    });
    Ok((fallback, undecoded))
}

/// The start of a line object, in millimetres, and its direction, which a
/// line without length does not have.
fn read_line_object(
    tree: &SegmentTree<'_>,
    id: u32,
    unit_scale: f64,
) -> Option<(FinitePoint3, Option<NonzeroVector<3>>)> {
    let reopened = tree.reopened_object(id)?;
    reopened.records.iter().find_map(|record| {
        let RecordKind::Line { points } = record.kind else {
            return None;
        };
        let mut view = View::over_retained(points);
        let mut end = || {
            let point = [view.f32_le()?, view.f32_le()?, view.f32_le()?];
            transform_point_mm(point, Transform::identity(), unit_scale)
        };
        let start = end()?;
        let direction = end()
            .and_then(|stop| UnitVector3::normalized(stop.get().vector_from(start.get())))
            .and_then(|direction| NonzeroVector::new((*direction.as_raw()).into()));
        Some((start, direction))
    })
}

fn read_marker_object(tree: &SegmentTree<'_>, id: u32, unit_scale: f64) -> Option<FinitePoint3> {
    let reopened = tree.reopened_object(id)?;
    reopened
        .records
        .iter()
        .find_map(|record| match record.kind {
            RecordKind::Marker(point) => {
                transform_point_mm(point, Transform::identity(), unit_scale)
            }
            _ => None,
        })
}

fn find_texture_image_name(tree: &SegmentTree<'_>, seg_id: SegmentId) -> Option<String> {
    let segment = tree.segment(seg_id)?;
    for record in &segment.records {
        if let RecordKind::Texture(span) = record.kind {
            if let Some(Record::Texture(tex)) = tree.parse_record(span) {
                if !tex.image.is_empty() {
                    return Some(latin1(tex.image));
                }
            }
        }
    }
    for &child in &segment.children {
        if let Some(found) = find_texture_image_name(tree, child) {
            return Some(found);
        }
    }
    None
}

fn has_dim_layer_record(tree: &SegmentTree<'_>, id: u32, allow_markers: bool) -> bool {
    tree.reopened_object(id).is_some_and(|reopened| {
        reopened.records.iter().any(|record| {
            matches!(
                record.kind,
                RecordKind::Line { .. }
                    | RecordKind::Polyline(_)
                    | RecordKind::Polygon(_)
                    | RecordKind::PolyPolyline(_)
                    | RecordKind::Circle { .. }
            ) || (allow_markers && matches!(record.kind, RecordKind::Marker(_)))
        })
    })
}

fn has_dim_curve_record(tree: &SegmentTree<'_>, id: u32) -> bool {
    has_dim_layer_record(tree, id, false)
}

fn collect_perimeter_slots(
    tree: &SegmentTree<'_>,
    seg_id: SegmentId,
    claimed: &ClaimedSide,
    out: &mut Vec<u32>,
) {
    let Some(segment) = tree.segment(seg_id) else {
        return;
    };
    for record in &segment.records {
        if let RecordKind::Slot {
            id, closed_segment, ..
        } = record.kind
        {
            if !claimed.objects.contains(&id)
                && slot_segment(closed_segment)
                    .and_then(|cid| tree.segment(cid))
                    .is_some_and(|s| s.name == SEG_PERIMETER)
            {
                out.push(id);
            }
        }
    }
    for &child in &segment.children {
        collect_perimeter_slots(tree, child, claimed, out);
    }
}

#[derive(Clone, Copy)]
enum CurveFrame {
    StreamUnits(Transform),
    WorldMm(Transform),
}

impl CurveFrame {
    const fn transform(self) -> Transform {
        match self {
            Self::StreamUnits(matrix) | Self::WorldMm(matrix) => matrix,
        }
    }
}

fn transform_points_mm(
    bytes: &[u8],
    frame: CurveFrame,
    unit_scale: f64,
) -> Option<Vec<FinitePoint3>> {
    if !bytes.len().is_multiple_of(12) {
        return None;
    }
    let mut pts = Vec::with_capacity(bytes.len() / 12);
    for chunk in bytes.chunks_exact(12) {
        let p = [
            View::f32_le_at(chunk, 0)?,
            View::f32_le_at(chunk, 4)?,
            View::f32_le_at(chunk, 8)?,
        ];
        pts.push(transform_point_frame_mm(
            p.map(f64::from),
            frame,
            unit_scale,
        )?);
    }
    Some(pts)
}

fn build_dim_polyline(pts: Vec<FinitePoint3>) -> Option<PolylineCurve> {
    let points = NonEmptyMembers::try_from(pts).ok()?;
    PolylineCurve::from_checked_samples(PolylineSamples::Unparameterized { points }, None).ok()
}

fn build_dim_circle(pts: &[FinitePoint3]) -> Option<CircleCurve> {
    let [p0, p1, p2] = [pts.first()?.get(), pts.get(1)?.get(), pts.get(2)?.get()];
    let e1 = p1.vector_from(p0);
    let e2 = p2.vector_from(p0);
    let axis = *UnitVector3::normalized(e1.cross(e2))?.as_raw();
    let u_dir = *UnitVector3::normalized(e1)?.as_raw();
    let v_dir = *UnitVector3::normalized(axis.cross(u_dir))?.as_raw();
    let pa = Point2::new(0.0, 0.0);
    let pb = Point2::new(e1.dot(u_dir), e1.dot(v_dir));
    let pc = Point2::new(e2.dot(u_dir), e2.dot(v_dir));
    let (center_2d, radius) = circle::through(pa, pb, pc)?;
    let cu = center_2d.get().u;
    let cv = center_2d.get().v;
    let center_3d = Point3::new(
        p0.x + u_dir.x * cu + v_dir.x * cv,
        p0.y + u_dir.y * cu + v_dir.y * cv,
        p0.z + u_dir.z * cu + v_dir.z * cv,
    );
    CircleCurve::try_new(center_3d, axis, u_dir, radius).ok()
}

struct DimLayerGeometry {
    curves: Vec<SolvedCurveGeometry>,
    points: Vec<FinitePoint3>,
}

fn read_dim_curves(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    id: u32,
    frame: CurveFrame,
    unit_scale: f64,
) -> Result<Option<Vec<SolvedCurveGeometry>>, CodecError> {
    Ok(read_dim_geometry(ctx, tree, id, frame, unit_scale, false)?
        .filter(|geom| !geom.curves.is_empty())
        .map(|geom| geom.curves))
}

fn read_dim_geometry(
    ctx: &DecodeContext<'_>,
    tree: &SegmentTree<'_>,
    id: u32,
    frame: CurveFrame,
    unit_scale: f64,
    allow_markers: bool,
) -> Result<Option<DimLayerGeometry>, CodecError> {
    let Some(reopened) = tree.reopened_object(id) else {
        return Ok(None);
    };
    let mut curves = Vec::new();
    let mut points = Vec::new();
    for record in &reopened.records {
        match record.kind {
            RecordKind::Line { points } => {
                if points.len() != 24 {
                    return Ok(None);
                }
                let Some(pts) = transform_points_mm(points, frame, unit_scale) else {
                    return Ok(None);
                };
                if pts.len() != 2 {
                    return Ok(None);
                }
                let Some(poly) = build_dim_polyline(pts) else {
                    return Ok(None);
                };
                curves.push(SolvedCurveGeometry::Polyline(poly));
            }
            RecordKind::Polyline(span) => {
                let Some(Record::Polyline { points }) = tree.parse_record(span) else {
                    return Ok(None);
                };
                let Some(pts) = transform_points_mm(points, frame, unit_scale) else {
                    return Ok(None);
                };
                if pts.len() < 2 {
                    return Ok(None);
                }
                let Some(poly) = build_dim_polyline(pts) else {
                    return Ok(None);
                };
                curves.push(SolvedCurveGeometry::Polyline(poly));
            }
            RecordKind::Polygon(span) => {
                let Some(Record::Polygon { points }) = tree.parse_record(span) else {
                    return Ok(None);
                };
                let Some(mut pts) = transform_points_mm(points, frame, unit_scale) else {
                    return Ok(None);
                };
                if pts.len() < 3 {
                    return Ok(None);
                }
                if pts.last() != pts.first() {
                    if let Some(&first) = pts.first() {
                        pts.push(first);
                    }
                }
                let Some(poly) = build_dim_polyline(pts) else {
                    return Ok(None);
                };
                curves.push(SolvedCurveGeometry::Polyline(poly));
            }
            RecordKind::PolyPolyline(span) => {
                let Some(Record::PolyPolyline(batch)) = tree.parse_record(span) else {
                    return Ok(None);
                };
                let Some((polylines, _)) = decode_poly_polyline_points_3d(ctx, &batch)? else {
                    return Ok(None);
                };
                for raw_pts in polylines {
                    if raw_pts.len() < 2 {
                        return Ok(None);
                    }
                    let mut pts = Vec::with_capacity(raw_pts.len());
                    for p in raw_pts {
                        let Some(pt) = transform_point_frame_mm(p, frame, unit_scale) else {
                            return Ok(None);
                        };
                        pts.push(pt);
                    }
                    let Some(poly) = build_dim_polyline(pts) else {
                        return Ok(None);
                    };
                    curves.push(SolvedCurveGeometry::Polyline(poly));
                }
            }
            RecordKind::Circle { points } => {
                if points.len() != 36 || frame.transform().similarity(RIGID_MATRIX_TOL).is_none() {
                    return Ok(None);
                }
                let Some(pts) = transform_points_mm(points, frame, unit_scale) else {
                    return Ok(None);
                };
                if pts.len() != 3 {
                    return Ok(None);
                }
                let Some(circle) = build_dim_circle(&pts) else {
                    return Ok(None);
                };
                curves.push(SolvedCurveGeometry::Circle(circle));
            }
            RecordKind::Marker(point) => {
                if !allow_markers {
                    return Ok(None);
                }
                let Some(pt) = transform_point_frame_mm(point.map(f64::from), frame, unit_scale)
                else {
                    return Ok(None);
                };
                points.push(pt);
            }
            RecordKind::Image(_)
            | RecordKind::CircularArc { .. }
            | RecordKind::Ellipse { .. }
            | RecordKind::EllipticalArc(_)
            | RecordKind::Grid => return Ok(None),
            _ => {}
        }
    }
    Ok((!curves.is_empty() || !points.is_empty()).then_some(DimLayerGeometry { curves, points }))
}

#[derive(Default)]
struct DimCollect {
    r_normal: Option<Vector3>,
    r_u: Option<Vector3>,
    text_font: DecodedFont,
    fallback_matrix: Option<Transform>,
    texts: Vec<DimText>,
    curves: Vec<(u32, String, Vec<SolvedCurveGeometry>)>,
    points: Vec<(u32, String, Vec<FinitePoint3>)>,
    seen_curve_slots: BTreeSet<u32>,
    seen_assumed_layers: BTreeSet<SegmentId>,
    assumed_encoding: usize,
    undecoded_texts: usize,
    non_rigid_matrices: usize,
    extra_matrices: usize,
    palette_drops: usize,
}

impl DimCollect {
    /// `inner` placed in `outer`. An `inner` whose product overflows is not
    /// applied.
    fn composed(
        &mut self,
        inner: [f32; 12],
        outer: Option<Transform>,
    ) -> Result<Option<Transform>, CodecError> {
        let Some(inner) = column_transform(&inner, 1.0) else {
            bump(&mut self.extra_matrices, "extra matrix count overflow")?;
            return Ok(outer);
        };
        let Some(outer) = outer else {
            return Ok(Some(inner));
        };
        match outer.compose(inner) {
            Ok(composed) => Ok(Some(composed)),
            Err(_) => {
                bump(&mut self.extra_matrices, "extra matrix count overflow")?;
                Ok(Some(outer))
            }
        }
    }
}

struct DimText {
    text: String,
    anchor_mm: Option<FinitePoint3>,
    matrix: Option<Transform>,
    anchor: Option<TextAnchor>,
    rgb: Option<[u8; 3]>,
}

fn parse_vec3(text: &str) -> Option<Vector3> {
    let mut it = text.split_whitespace().map(|part| part.parse::<f64>().ok());
    let (Some(x), Some(y), Some(z)) = (it.next()?, it.next()?, it.next()?) else {
        return None;
    };
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some(Vector3::new(x, y, z))
}

fn vec3_fields(fields: &BTreeMap<String, String>, prefix: &str) -> Option<[f64; 3]> {
    let x = fields.get(&format!("{prefix}_x"))?.parse::<f64>().ok()?;
    let y = fields.get(&format!("{prefix}_y"))?.parse::<f64>().ok()?;
    let z = fields.get(&format!("{prefix}_z"))?.parse::<f64>().ok()?;
    (x.is_finite() && y.is_finite() && z.is_finite()).then_some([x, y, z])
}

fn transform_point_frame_mm(
    point: [f64; 3],
    frame: CurveFrame,
    unit_scale: f64,
) -> Option<FinitePoint3> {
    let [x, y, z] = point;
    match frame {
        CurveFrame::StreamUnits(matrix) => {
            let p = matrix.apply_point(Point3::new(x, y, z))?.get();
            FinitePoint3::new(Point3::new(
                p.x * unit_scale,
                p.y * unit_scale,
                p.z * unit_scale,
            ))
        }
        CurveFrame::WorldMm(world_mm) => {
            let p = Point3::new(x * unit_scale, y * unit_scale, z * unit_scale);
            FinitePoint3::new(world_mm.apply_point(p)?.get())
        }
    }
}

fn transform_point_mm(
    anchor: [f32; 3],
    matrix: Transform,
    unit_scale: f64,
) -> Option<FinitePoint3> {
    transform_point_frame_mm(
        anchor.map(f64::from),
        CurveFrame::StreamUnits(matrix),
        unit_scale,
    )
}

/// The rigid transform, in stream units, that a stream matrix states.
fn rigid_matrix(matrix: Transform) -> Option<ProperRigidTransform> {
    matrix.nearest_rigid(RIGID_MATRIX_TOL)
}

/// The plane through `anchor` that the normal and the u axis state, or else
/// the rotation of `matrix`. Without either it is the point.
fn build_placement(
    anchor: FinitePoint3,
    u_axis: Option<Vector3>,
    normal: Option<Vector3>,
    matrix: Option<Transform>,
) -> Placement {
    let stated = u_axis.zip(normal).and_then(|(u_axis, normal)| {
        let normal = UnitVector3::normalized(normal)?;
        let u_axis = normal.perpendicular_direction(u_axis)?;
        FrameValue::from_axes(anchor, normal, u_axis)
    });
    stated
        .map(|frame| frame.to_transform())
        .or_else(|| {
            let [x, y, z] = anchor.coordinates();
            let anchor = FiniteVector3::from_components(x, y, z);
            Some(rigid_matrix(matrix?)?.with_translation(anchor).into())
        })
        .map_or(Placement::Point(anchor), Placement::plane)
}

fn parse_strict_decimal(text: &str) -> Option<f64> {
    if text.is_empty() {
        return None;
    }
    let mut digits = 0_usize;
    let mut dots = 0_usize;
    for b in text.bytes() {
        if b.is_ascii_digit() {
            digits = digits.checked_add(1)?;
        } else if b == b'.' {
            dots = dots.checked_add(1)?;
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
    length_to_mm: Option<f64>,
    angle_is_degrees: bool,
) -> Option<(PmiDimensionKind, PmiValue)> {
    let [only] = lines else {
        return None;
    };
    let s = only.trim();
    if let Some(num) = s.strip_suffix('°') {
        if angle_is_degrees {
            let deg = parse_strict_decimal(num.trim())?;
            return PmiValue::new(deg.to_radians(), PmiQuantity::Angle)
                .map(|value| (PmiDimensionKind::Angular, value));
        }
        return None;
    }
    let scale = length_to_mm?;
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

#[cfg(test)]
mod tests;
