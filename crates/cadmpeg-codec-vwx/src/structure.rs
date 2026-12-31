// SPDX-License-Identifier: Apache-2.0
//! `Vectorworks` document structure: design layers, classes, colour palette,
//! textures, product definitions, symbol/group/plug-in/building occurrences,
//! record formats/attributes, and document metadata.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::{BTreeMap, BTreeSet, HashMap};

use cadmpeg_core::decode::{index_from_u32, u64_from_index, DecodeContext, View, WorkBudget};
use cadmpeg_core::text::NonBlankString;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{
    Appearance, AppearanceBinding, AppearanceTarget, TextureAssetId, TextureMap2d, TextureRef,
};
use cadmpeg_ir::assets::{Asset, AssetId};
use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue, SourceAttribute};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::ids::TessellationId;
use cadmpeg_ir::ids::{
    AppearanceBindingId, AppearanceId, AttributeId, BodyId, Identity, IdentityKey, LayerId,
    OccurrenceId, ProductDefinitionId,
};
use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Fraction};
use cadmpeg_ir::tessellation::Meshed;
use cadmpeg_ir::topology::Color;
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::CadIr;
use cadmpeg_ir::ExternalDocument;

use crate::loss::VwxLossCode;
use crate::records::{kind, Record, RecordHeaderLayout, RecordTree};
use crate::tables::{ClassEntry, DocHeader, DocumentTables, LayerKind, UserData, Visibility};

const REC_MATERIAL: u8 = 19;
const REC_ROOF: u8 = 83;
const REC_SYMBOL_FOLDER: u8 = 92;
const REC_BITMAP: u8 = 93;

const FORMAT_ENTRY_STRIDE: usize = 136;
const FORMAT_NAME_OFFSET: usize = 8;
const FORMAT_NAME_ROOM: usize = 128;
const FORMAT_NAME_END: usize = FORMAT_NAME_OFFSET + FORMAT_NAME_ROOM;

const BY_CLASS_PEN_COLOR: u8 = 0x10;
const BY_CLASS_FILL_COLOR: u8 = 0x40;
const BY_CLASS_FILL: u8 = 0x80;
const BY_CLASS2_FILL_OPACITY: u8 = 0x01;
const BY_CLASS2_PEN_OPACITY: u8 = 0x02;
const NONZERO_ELEVATION_TOL_MM: f64 = 1.0e-6;
const MIN_ELEVATION_MM: f64 = 1.0e-9;
const UNIT_SCALE_TOL: f64 = 1.0e-9;

use cadmpeg_ir::assets::{JPEG_MAGIC, PNG_MAGIC};
const IMAGE_TAG_OFFSET_IN_PAYLOAD: usize = 0x48;
const IMAGE_TAG_END_IN_PAYLOAD: usize = IMAGE_TAG_OFFSET_IN_PAYLOAD + 4;
const IMAGE_DATA_START_IN_PAYLOAD: usize = 0x9a;
const IMAGE_META_MARKER_OFFSET: usize = 0x98;
const IMAGE_META_MARKER_END: usize = IMAGE_META_MARKER_OFFSET + 2;
const IMAGE_META_CHUNK_LEN: usize = 16;

fn inc_u64(counter: &mut u64, label: &'static str) -> Result<(), CodecError> {
    *counter = counter
        .checked_add(1)
        .ok_or_else(|| CodecError::Malformed(format!("{label} counter overflow")))?;
    Ok(())
}

/// Payload-relative offsets for drawn/object records that shift across file versions.
#[derive(Debug, Clone, Copy)]
pub(crate) struct VersionOffsets {
    header_len: usize,
    /// Offset of the 4-byte extra region after the 32-byte 2D plan box (`0` for 195/203, `4` for 210+).
    extra_after_bbox: usize,
}

impl VersionOffsets {
    pub(crate) const fn for_format_version(format_version: u32) -> Option<Self> {
        match format_version {
            195 | 199 => Some(Self {
                header_len: 0x48,
                extra_after_bbox: 0,
            }),
            203 => Some(Self {
                header_len: 0x50,
                extra_after_bbox: 0,
            }),
            210..=232 => Some(Self {
                header_len: 0x50,
                extra_after_bbox: 4,
            }),
            _ => None,
        }
    }

    /// Payload offset immediately after the common drawn header and 2D plan box.
    fn after_bbox(self) -> Option<usize> {
        0x38_usize.checked_add(self.extra_after_bbox)
    }

    /// Converts a record-relative offset from the format-210 layout to a payload offset.
    fn payload_from_v210(self, v210_record_off: usize) -> Option<usize> {
        let shift = self
            .after_bbox()
            .and_then(|ab| self.header_len.checked_add(ab))
            .and_then(|sum| 0x8c_usize.checked_sub(sum))?;
        let abs = v210_record_off.checked_sub(shift)?;
        abs.checked_sub(self.header_len)
    }

    fn sym_def_ref(self) -> Option<usize> {
        self.payload_from_v210(0x8e)
    }

    fn sym_matrix(self) -> Option<usize> {
        self.payload_from_v210(0x96)
    }

    fn sym_scale(self) -> Option<usize> {
        self.payload_from_v210(0x100)
    }

    fn pio_texture_ref(self) -> Option<usize> {
        self.payload_from_v210(0xec)
    }

    fn pio_matrix(self) -> Option<usize> {
        self.payload_from_v210(0xf0)
    }

    fn pio_offset(self) -> Option<usize> {
        self.payload_from_v210(0x138)
    }

    fn csg_texture_ref(self) -> Option<usize> {
        self.payload_from_v210(0x17e)
    }

    fn mesh_or_poly3d_texture_ref(self) -> Option<usize> {
        self.payload_from_v210(0xcc)
    }

    const fn r48_fixed_offset() -> usize {
        0x06
    }
}

/// Target geometry owned by a source object record.
#[derive(Debug, Clone)]
pub(crate) enum OwnerHintTarget {
    Body(BodyId),
    Tessellation(TessellationId),
}

/// Geometry ownership mapping passed in by the solids and shapes decoders.
#[derive(Debug, Clone)]
pub(crate) struct SolidOwnerHint {
    pub(crate) record_index: u32,
    pub(crate) target: OwnerHintTarget,
}

/// Output returned by [`decode_structure`] for downstream resource deduplication.
#[derive(Debug, Default)]
pub(crate) struct StructureOutcome {
    pub(crate) embedded_119_records: BTreeSet<u32>,
}

#[derive(Debug, Clone)]
struct DrawnAttrs {
    pen_style: i32,
    fill_palette_idx: u16,
    pen_palette_idx: u16,
    fill_opacity_pct: u8,
    pen_opacity_pct: u8,
    fill_style: i32,
    by_class_0: u8,
    by_class_1: u8,
}

impl DrawnAttrs {
    fn parse(rec: Record<'_>) -> Option<Self> {
        let p = rec.payload();
        if p.len() < 0x18 {
            return None;
        }
        let [by_class_0, by_class_1] = rec.class_attr_flags().to_le_bytes();
        Some(Self {
            pen_style: View::i32_le_at(p, 0x00)?,
            fill_palette_idx: View::u16_le_at(p, 0x08)?,
            pen_palette_idx: View::u16_le_at(p, 0x0a)?,
            fill_opacity_pct: *p.get(0x0e)?,
            pen_opacity_pct: *p.get(0x0f)?,
            fill_style: View::i32_le_at(p, 0x14)?,
            by_class_0,
            by_class_1,
        })
    }
}

#[derive(Debug, Clone)]
pub(crate) struct RecordFormatField {
    pub(crate) kind: u16,
    pub(crate) offset: usize,
    pub(crate) name: String,
}

#[derive(Debug, Clone)]
pub(crate) struct RecordFormatDef {
    pub(crate) name: String,
    pub(crate) fields: Vec<RecordFormatField>,
    pub(crate) noncanonical: bool,
}

#[derive(Debug, Clone)]
pub(crate) enum FieldValue {
    Integer(i64),
    Float(f64),
    Boolean(bool),
    Text(String),
}

impl FieldValue {
    fn to_attribute_value(&self) -> Option<AttributeValue> {
        match self {
            Self::Integer(v) => Some(AttributeValue::Integer(*v)),
            Self::Float(v) => FiniteReal::new(*v).map(AttributeValue::Float),
            Self::Boolean(v) => Some(AttributeValue::Boolean(*v)),
            Self::Text(s) => Some(AttributeValue::String(s.clone())),
        }
    }
}

#[derive(Debug, Clone)]
pub(crate) struct ParsedRecord48 {
    pub(crate) format_name: String,
    pub(crate) values: Vec<(String, FieldValue)>,
    pub(crate) tiled_cleanly: bool,
    pub(crate) max_end: usize,
    pub(crate) saw_legacy_non_ascii: bool,
}

pub(crate) struct RecordFormatsScan {
    pub(crate) formats: HashMap<u32, RecordFormatDef>,
    pub(crate) noncanonical_count: u64,
    pub(crate) unread_materials: u64,
    pub(crate) capped: bool,
}

#[derive(Debug, Clone)]
struct TextureEntry {
    appearance_id: AppearanceId,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum CycleCheck {
    NoCycle,
    Cycle,
    BudgetExceeded,
}

#[derive(Debug, Clone)]
struct RwttAssignment {
    part_id: u32,
    texture_ref: u32,
}

/// Inputs to [`decode_structure`].
pub(crate) struct StructureInputs<'a, 'ctx> {
    pub(crate) ctx: &'a DecodeContext<'ctx>,
    pub(crate) tree: &'a RecordTree<'a>,
    pub(crate) doc_header: Option<&'a DocHeader>,
    pub(crate) tables: &'a DocumentTables,
    pub(crate) format_version: u32,
    pub(crate) solid_hints: &'a [SolidOwnerHint],
    pub(crate) work: &'a WorkBudget,
}

/// Decodes document structure (layers, classes, palette, textures, products,
/// occurrences, record attributes, and document metadata) into `ir`.
pub(crate) fn decode_structure(
    inputs: &StructureInputs<'_, '_>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) -> Result<StructureOutcome, CodecError> {
    let Some(offsets) = VersionOffsets::for_format_version(inputs.format_version) else {
        losses.push(VwxLossCode::LayoutUnsupported.note(format!(
            "structure decoding layout for format version {} is not verified",
            inputs.format_version
        )));
        ensure_root_body_ownership(ir);
        return Ok(StructureOutcome::default());
    };

    let mut builder = StructureBuilder::new(inputs, offsets, ir, losses);
    builder.emit_root_and_doc_info(inputs.doc_header)?;
    builder.parse_record_formats()?;
    builder.parse_textures()?;
    builder.build_layers_and_classes()?;
    builder.build_folder_paths();
    builder.build_definitions_and_occurrences(inputs.solid_hints)?;
    builder.report_unattached_leaf_records_48()?;
    builder.emit_layer_memberships_and_appearances()?;
    builder.report_deferred_summaries();
    builder.ensure_all_bodies_owned();
    Ok(StructureOutcome {
        embedded_119_records: builder.embedded_119_records,
    })
}

/// Builds the stable product definition ID for a `SYMBOL_DEFINITION` record key.
pub(crate) fn symdef_product_id(key: &str) -> ProductDefinitionId {
    ProductDefinitionId::from(Identity::compose(
        &cadmpeg_ir::identity_namespace!("vwx", "symdef", "product"),
        IdentityKey::encode_key_text(key),
    ))
}

/// Ensures every body in `ir.geometry.bodies` belongs to exactly one product
/// definition when `ir.model` is populated.
pub(crate) fn ensure_root_body_ownership(ir: &mut CadIr) {
    if ir.geometry.bodies.is_empty() {
        return;
    }
    let root_idx = if let Some(idx) = ir
        .model
        .product_definitions
        .iter()
        .position(ProductDefinition::is_root)
    {
        idx
    } else {
        let idx = ir.model.product_definitions.len();
        ir.model.product_definitions.push(ProductDefinition::root(
            crate::dialect::root_definition_id(),
            ExternalDocument::default(),
        ));
        idx
    };
    let mut owned = BTreeSet::new();
    for def in &ir.model.product_definitions {
        for body in def.listed_bodies() {
            owned.insert(body.clone());
        }
    }
    let unowned: Vec<BodyId> = ir
        .geometry
        .bodies
        .iter()
        .map(|b| b.id.clone())
        .filter(|id| !owned.contains(id))
        .collect();
    ir.model.product_definitions[root_idx]
        .bodies
        .extend(unowned);
}

struct StructureBuilder<'a, 'ctx> {
    ctx: &'a DecodeContext<'ctx>,
    tree: &'a RecordTree<'a>,
    tables: &'a DocumentTables,
    format_version: u32,
    offsets: VersionOffsets,
    work: &'a WorkBudget,
    ir: &'a mut CadIr,
    losses: &'a mut Vec<LossNote>,

    root_def_id: ProductDefinitionId,
    formats: HashMap<u32, RecordFormatDef>,
    textures_by_ref: HashMap<u32, TextureEntry>,
    class_by_ref: HashMap<u32, &'a ClassEntry>,
    class_layer_id: HashMap<u32, LayerId>,
    design_layer_id: HashMap<u32, LayerId>,
    layer_items: BTreeMap<LayerId, BTreeSet<PresentationItem>>,
    folder_paths: HashMap<u32, String>,
    def_by_record: BTreeMap<u32, ProductDefinitionId>,
    def_by_symref: HashMap<u32, ProductDefinitionId>,
    def_index_by_id: HashMap<ProductDefinitionId, usize>,
    edges: HashMap<ProductDefinitionId, BTreeSet<ProductDefinitionId>>,
    color_appearances: BTreeMap<AppearanceId, Color>,
    pending_occ_appearances: Vec<(OccurrenceId, AppearanceId, Option<bool>)>,
    pending_body_appearances: Vec<(BodyId, AppearanceId, Option<bool>)>,
    pending_tess_appearances: Vec<(TessellationId, AppearanceId, Option<bool>)>,
    pending_class_appearances: Vec<(LayerId, AppearanceId, Option<bool>)>,
    attr_seq: u64,
    binding_seq: u64,
    emitted_doc_project: bool,
    emitted_georef: bool,
    owned_bodies: BTreeSet<BodyId>,
    owned_tessellations: BTreeSet<TessellationId>,
    embedded_119_records: BTreeSet<u32>,
    body_index_by_id: HashMap<BodyId, usize>,
    tess_index_by_id: HashMap<TessellationId, usize>,
    incomplete_records: u64,
    first_incomplete_note: Option<String>,
    missing_format_records: u64,
    first_missing_format_note: Option<String>,
    unread_materials: u64,
    elevated_symbol_instances: u64,
    damaged_level_records: u64,
    invalid_transforms: u64,
    leaf_records_48: u64,
    unverified_elev_195_203: u64,
    unverified_elev_210_220: u64,
    unverified_elev_223_232: u64,
    unverified_sym_scale: u64,
    unverified_plain_transparency: u64,
    unverified_legacy_non_ascii: u64,
    unresolved_palette_colors: u64,
    unread_opacities: u64,
    unread_plain_transparency: u64,
}

impl<'a, 'ctx> StructureBuilder<'a, 'ctx> {
    fn new(
        inputs: &'a StructureInputs<'a, 'ctx>,
        offsets: VersionOffsets,
        ir: &'a mut CadIr,
        losses: &'a mut Vec<LossNote>,
    ) -> Self {
        let root_def_id = crate::dialect::root_definition_id();
        let class_by_ref = inputs
            .tables
            .classes
            .iter()
            .map(|c| (c.ref_num, c))
            .collect();
        Self {
            ctx: inputs.ctx,
            tree: inputs.tree,
            tables: inputs.tables,
            format_version: inputs.format_version,
            offsets,
            work: inputs.work,
            ir,
            losses,
            root_def_id,
            formats: HashMap::new(),
            textures_by_ref: HashMap::new(),
            class_by_ref,
            class_layer_id: HashMap::new(),
            design_layer_id: HashMap::new(),
            layer_items: BTreeMap::new(),
            folder_paths: HashMap::new(),
            def_by_record: BTreeMap::new(),
            def_by_symref: HashMap::new(),
            def_index_by_id: HashMap::new(),
            edges: HashMap::new(),
            color_appearances: BTreeMap::new(),
            pending_occ_appearances: Vec::new(),
            pending_body_appearances: Vec::new(),
            pending_tess_appearances: Vec::new(),
            pending_class_appearances: Vec::new(),
            attr_seq: 0,
            binding_seq: 0,
            emitted_doc_project: false,
            emitted_georef: false,
            owned_bodies: BTreeSet::new(),
            owned_tessellations: BTreeSet::new(),
            embedded_119_records: BTreeSet::new(),
            body_index_by_id: HashMap::new(),
            tess_index_by_id: HashMap::new(),
            incomplete_records: 0,
            first_incomplete_note: None,
            missing_format_records: 0,
            first_missing_format_note: None,
            unread_materials: 0,
            elevated_symbol_instances: 0,
            damaged_level_records: 0,
            invalid_transforms: 0,
            leaf_records_48: 0,
            unverified_elev_195_203: 0,
            unverified_elev_210_220: 0,
            unverified_elev_223_232: 0,
            unverified_sym_scale: 0,
            unverified_plain_transparency: 0,
            unverified_legacy_non_ascii: 0,
            unresolved_palette_colors: 0,
            unread_opacities: 0,
            unread_plain_transparency: 0,
        }
    }

    fn next_attr_id(&mut self, scope: &str) -> Result<AttributeId, CodecError> {
        let seq = self.attr_seq;
        inc_u64(&mut self.attr_seq, "attr_seq")?;
        Ok(AttributeId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "model", "attribute"),
            IdentityKey::encode_key_text(&format!("{scope}-{seq}")),
        ))
    }

    fn next_binding_id(&mut self, scope: &str) -> Result<AppearanceBindingId, CodecError> {
        let seq = self.binding_seq;
        inc_u64(&mut self.binding_seq, "binding_seq")?;
        Ok(AppearanceBindingId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "model", "appearance-binding"),
            IdentityKey::encode_key_text(&format!("{scope}-{seq}")),
        ))
    }

    fn push_attr(
        &mut self,
        scope: &str,
        target: AttributeTarget,
        name: impl Into<String>,
        values: Vec<Option<AttributeValue>>,
    ) -> Result<(), CodecError> {
        self.ctx.charge_entities(1, "vwx.attribute")?;
        let id = self.next_attr_id(scope)?;
        self.ir.model.attributes.push(SourceAttribute {
            values,
            ..SourceAttribute::new(id, target.into(), name.into())
        });
        Ok(())
    }

    fn push_def(&mut self, def: ProductDefinition) -> Result<usize, CodecError> {
        self.ctx.charge_entities(1, "vwx.product-definition")?;
        let idx = self.ir.model.product_definitions.len();
        self.def_index_by_id.insert(def.id.clone(), idx);
        self.ir.model.product_definitions.push(def);
        Ok(idx)
    }

    fn emit_root_and_doc_info(&mut self, doc_header: Option<&DocHeader>) -> Result<(), CodecError> {
        let units = doc_header.and_then(|dh| {
            dh.primary_units
                .to_length_symbol()
                .map(|length| UnitSystem {
                    angle: dh.angle_unit.to_unit_symbol(),
                    ..UnitSystem::new(length)
                })
        });
        if let Some(existing_idx) = self
            .ir
            .model
            .product_definitions
            .iter()
            .position(ProductDefinition::is_root)
        {
            self.root_def_id = self.ir.model.product_definitions[existing_idx].id.clone();
            self.def_index_by_id
                .insert(self.root_def_id.clone(), existing_idx);
            if self.ir.model.product_definitions[existing_idx]
                .units
                .is_none()
            {
                self.ir.model.product_definitions[existing_idx].units = units;
            }
        } else {
            let mut root =
                ProductDefinition::root(self.root_def_id.clone(), ExternalDocument::default());
            root.units = units;
            self.push_def(root)?;
        }

        if let Some(dh) = doc_header {
            if let Some(vec) = AttributeValue::vector(dh.user_origin_mm) {
                self.push_attr(
                    "doc",
                    AttributeTarget::Document,
                    "vwx.user_origin_mm",
                    vec![Some(vec)],
                )?;
            }
            if !dh.secondary_units.name.is_empty() {
                self.push_attr(
                    "doc",
                    AttributeTarget::Document,
                    "vwx.secondary_units",
                    vec![Some(AttributeValue::String(
                        dh.secondary_units.name.clone(),
                    ))],
                )?;
            }
            if dh.page.columns > 0 || dh.page.rows > 0 {
                self.push_attr(
                    "doc",
                    AttributeTarget::Document,
                    "vwx.page_grid",
                    vec![
                        Some(AttributeValue::Integer(i64::from(dh.page.columns))),
                        Some(AttributeValue::Integer(i64::from(dh.page.rows))),
                    ],
                )?;
            }
            if dh.page.width_inches > 0.0 && dh.page.height_inches > 0.0 {
                if let Some(vec) =
                    AttributeValue::vector([dh.page.width_inches, dh.page.height_inches])
                {
                    self.push_attr(
                        "doc",
                        AttributeTarget::Document,
                        "vwx.page_size_inches",
                        vec![Some(vec)],
                    )?;
                }
            }
        }

        // Document-level user data: georeference (`feRG`) and nested level lists (`LTLL`/`LTLS`).
        let mut level_types = Vec::new();
        let mut level_templates = Vec::new();
        for root_idx in self.tree.roots() {
            if !self.work.charge() {
                break;
            }
            let Some(rec) = self.tree.get(root_idx) else {
                continue;
            };
            if rec.rec_type() == kind::USER_DATA {
                let payload = rec.payload();
                if payload.starts_with(b"feRG") && !self.emitted_georef {
                    if let Some(wkt) = extract_wkt_from_ferg(self.ctx, self.work, payload)? {
                        self.push_attr(
                            "doc",
                            AttributeTarget::Document,
                            "vwx.georeference.wkt",
                            vec![Some(AttributeValue::String(wkt))],
                        )?;
                        self.emitted_georef = true;
                    }
                }
            } else if rec.rec_type() == kind::CLASS_LIST {
                for container_idx in self.tree.children(root_idx) {
                    if !self.work.charge() {
                        break;
                    }
                    let Some(container) = self.tree.get(container_idx) else {
                        continue;
                    };
                    if container.rec_type() != kind::USER_DATA {
                        continue;
                    }
                    let ctag = container.payload();
                    if ctag.starts_with(b"LTLL") {
                        for item_idx in self.tree.children(container_idx) {
                            if !self.work.charge() {
                                break;
                            }
                            let Some(item) = self.tree.get(item_idx) else {
                                continue;
                            };
                            if item.rec_type() != kind::USER_DATA
                                || !item.payload().starts_with(b"PTLL")
                            {
                                continue;
                            }
                            match extract_bom_utf16_at(self.ctx, item.payload(), 0x14)? {
                                Some((name, _)) if !name.is_empty() => {
                                    level_types.push(Some(AttributeValue::String(name)));
                                }
                                Some(_) => {}
                                None => {
                                    inc_u64(
                                        &mut self.damaged_level_records,
                                        "damaged_level_records",
                                    )?;
                                }
                            }
                        }
                    } else if ctag.starts_with(b"LTLS") {
                        for item_idx in self.tree.children(container_idx) {
                            if !self.work.charge() {
                                break;
                            }
                            let Some(item) = self.tree.get(item_idx) else {
                                continue;
                            };
                            if item.rec_type() != kind::USER_DATA
                                || !item.payload().starts_with(b"TLTS")
                            {
                                continue;
                            }
                            match parse_tlts_entry(self.ctx, item.payload())? {
                                Some(label) if !label.is_empty() => {
                                    level_templates.push(Some(AttributeValue::String(label)));
                                }
                                Some(_) => {}
                                None => {
                                    inc_u64(
                                        &mut self.damaged_level_records,
                                        "damaged_level_records",
                                    )?;
                                }
                            }
                        }
                    }
                }
            }
        }
        if !level_types.is_empty() {
            self.push_attr(
                "doc",
                AttributeTarget::Document,
                "vwx.level_types",
                level_types,
            )?;
        }
        if !level_templates.is_empty() {
            self.push_attr(
                "doc",
                AttributeTarget::Document,
                "vwx.level_templates",
                level_templates,
            )?;
        }

        Ok(())
    }

    fn parse_record_formats(&mut self) -> Result<(), CodecError> {
        let scan = collect_record_formats(self.ctx, self.tree, self.tables, self.work, true)?;
        if scan.capped {
            self.losses.push(
                VwxLossCode::BodyScanCapped.note("record format parsing reached its work bound"),
            );
        }
        self.unread_materials = scan.unread_materials;
        self.formats = scan.formats;
        if scan.noncanonical_count > 0 {
            self.losses
                .push(VwxLossCode::RecordFieldsIncomplete.note(format!(
                    "{} record format definition(s) had unexpected table length",
                    scan.noncanonical_count
                )));
        }
        Ok(())
    }

    fn parse_record_48(&mut self, rec: Record<'_>) -> Result<Option<ParsedRecord48>, CodecError> {
        let Some(format_ref) = View::u32_le_at(rec.payload(), 0) else {
            return Ok(None);
        };
        let Some(fmt) = self.formats.get(&format_ref) else {
            inc_u64(&mut self.missing_format_records, "missing_format_records")?;
            if self.first_missing_format_note.is_none() {
                self.first_missing_format_note = Some(format!(
                    "record {} references missing format {format_ref}",
                    rec.index()
                ));
            }
            return Ok(None);
        };
        let Some(parsed) = parse_record_48_with_format(self.ctx, self.tree.layout(), rec, fmt)?
        else {
            return Ok(None);
        };
        if parsed.saw_legacy_non_ascii {
            inc_u64(
                &mut self.unverified_legacy_non_ascii,
                "unverified_legacy_non_ascii",
            )?;
        }
        if !parsed.tiled_cleanly {
            inc_u64(&mut self.incomplete_records, "incomplete_records")?;
            if self.first_incomplete_note.is_none() {
                self.first_incomplete_note = Some(format!(
                    "record {} (format `{}`) did not tile cleanly (parsed end {} vs payload {})",
                    rec.index(),
                    parsed.format_name,
                    parsed.max_end,
                    rec.payload().len()
                ));
            }
        }
        Ok(Some(parsed))
    }

    fn parse_textures(&mut self) -> Result<(), CodecError> {
        let mut wide_color_count = 0_u64;
        for rec in self.tree.iter() {
            if !self.work.charge() {
                self.losses.push(
                    VwxLossCode::BodyScanCapped.note("texture parsing reached its work bound"),
                );
                break;
            }
            if rec.rec_type() != kind::TEXTURE || rec.ref_num() == 0 {
                continue;
            }
            let key = record_key(rec);
            let appearance_id = AppearanceId::compose(
                &cadmpeg_ir::identity_namespace!("vwx", "model", "appearance"),
                IdentityKey::encode_key_text(&format!("tex-{key}")),
            );
            let name = self
                .tables
                .names
                .get(rec.ref_num())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            let mut appearance = Appearance::new(appearance_id.clone());
            appearance.name.clone_from(&name);
            appearance.schema = Some("vwx_texture".to_owned());

            let mut plain_rgb: Option<[f64; 3]> = None;
            let mut opacity: Option<f64> = None;
            let mut brightness: Option<f64> = None;
            let mut filter_rgb: Option<[f64; 3]> = None;
            let mut image_asset: Option<AssetId> = None;

            for child_idx in self.tree.children(rec.index()) {
                let Some(child) = self.tree.get(child_idx) else {
                    continue;
                };
                if child.rec_type() != kind::RECORD {
                    continue;
                }
                let Some(parsed) = self.parse_record_48(child)? else {
                    continue;
                };
                match parsed.format_name.as_str() {
                    "NNAMaxon Plain Color" => {
                        let r = find_int(&parsed.values, "Color");
                        let g = find_int(&parsed.values, "Color G");
                        let b = find_int(&parsed.values, "Color B");
                        if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                            plain_rgb = scale_texture_rgb(r, g, b, &mut wide_color_count)?;
                        }
                        if let Some(br) = find_float(&parsed.values, "Brightness (%)")
                            .or_else(|| find_float(&parsed.values, "Brightness"))
                        {
                            brightness = Some(br);
                        }
                    }
                    "NNAMaxon Plain Transparency" => {
                        if let Some(op) = find_float(&parsed.values, "Opacity") {
                            opacity = Some(op);
                            inc_u64(
                                &mut self.unverified_plain_transparency,
                                "unverified_plain_transparency",
                            )?;
                            if Fraction::new(op).is_none() {
                                inc_u64(
                                    &mut self.unread_plain_transparency,
                                    "unread_plain_transparency",
                                )?;
                            }
                        }
                    }
                    "NNAMaxon Image Color" => {
                        let r = find_int(&parsed.values, "Filter Color");
                        let g = find_int(&parsed.values, "Filter Color G");
                        let b = find_int(&parsed.values, "Filter Color B");
                        if let (Some(r), Some(g), Some(b)) = (r, g, b) {
                            filter_rgb = scale_texture_rgb(r, g, b, &mut wide_color_count)?;
                        }
                        if image_asset.is_none() {
                            image_asset = self.extract_shader_image_asset(
                                child.index(),
                                &key,
                                name.as_deref(),
                            )?;
                        }
                    }
                    _ => {}
                }
            }

            let alpha = opacity.and_then(Fraction::new).map_or(1.0, Fraction::get);
            let base_color = if let Some([r, g, b]) = plain_rgb {
                let br = brightness.unwrap_or(1.0).clamp(0.0, 1.0);
                Color::new(r * br, g * br, b * br, alpha)
            } else if let Some([r, g, b]) = filter_rgb {
                Color::new(r, g, b, alpha)
            } else {
                None
            };
            appearance.base_color = base_color;
            if let Some(op) = opacity.and_then(FiniteReal::new) {
                appearance
                    .properties
                    .insert(cadmpeg_core::nonblank_const!("opacity"), op);
            }
            if let Some(br) = brightness.and_then(FiniteReal::new) {
                appearance
                    .properties
                    .insert(cadmpeg_core::nonblank_const!("brightness"), br);
            }
            if let Some(asset_id) = image_asset {
                appearance.textures.push(TextureRef::new(
                    TextureAssetId::Asset(asset_id),
                    "diffuse".to_owned(),
                    "NNAMaxon Image Color".to_owned(),
                    TextureMap2d::new(),
                ));
            }

            self.ctx.charge_entities(1, "vwx.appearance")?;
            self.ir.model.appearances.push(appearance);
            self.textures_by_ref
                .insert(rec.ref_num(), TextureEntry { appearance_id });
        }
        if wide_color_count > 0 {
            self.losses.push(VwxLossCode::TextureFilterColorScaled.note(format!(
                "{wide_color_count} shader texture color(s) exceeded 8-bit range and were scaled by 65535"
            )));
        }
        Ok(())
    }

    fn extract_shader_image_asset(
        &mut self,
        shader_rec_idx: u32,
        tex_key: &str,
        tex_name: Option<&str>,
    ) -> Result<Option<AssetId>, CodecError> {
        for bmp_idx in self.tree.children(shader_rec_idx) {
            let Some(bmp) = self.tree.get(bmp_idx) else {
                continue;
            };
            if bmp.rec_type() != REC_BITMAP {
                continue;
            }
            for img_idx in self.tree.children(bmp.index()) {
                let Some(img) = self.tree.get(img_idx) else {
                    continue;
                };
                if img.rec_type() != kind::BITMAP_FILL {
                    continue;
                }
                if let Some((media_type, bytes)) = extract_image_119_payload(img.payload()) {
                    let asset_id = AssetId::compose(
                        &cadmpeg_ir::identity_namespace!("vwx", "model", "asset"),
                        IdentityKey::encode_key_text(&format!("teximg-{tex_key}")),
                    );
                    let nonblank_name = tex_name.filter(|s| !s.trim().is_empty());
                    if let Some(asset) = Asset::embed(
                        self.ctx,
                        "retain vwx texture image",
                        asset_id.clone(),
                        nonblank_name,
                        Some(media_type),
                        bytes,
                    )? {
                        self.ctx.charge_entities(1, "vwx.asset")?;
                        self.ir.model.assets.push(asset);
                        self.embedded_119_records.insert(img.index());
                        return Ok(Some(asset_id));
                    }
                }
            }
        }
        Ok(None)
    }

    fn build_layers_and_classes(&mut self) -> Result<(), CodecError> {
        let mut greyed_layers = 0_u64;
        for layer in &self.tables.layers {
            if layer.kind != LayerKind::Design || layer.is_private {
                continue;
            }
            let Some(rec) = self.tree.get(layer.record_index) else {
                continue;
            };
            let key = record_key(rec);
            let id = LayerId::from(Identity::compose(
                &cadmpeg_ir::identity_namespace!("vwx", "layer", "layer"),
                IdentityKey::encode_key_text(&key),
            ));
            let visible = match layer.visibility {
                Visibility::Visible => Some(true),
                Visibility::Invisible => Some(false),
                Visibility::Greyed => {
                    inc_u64(&mut greyed_layers, "greyed_layers")?;
                    Some(true)
                }
                Visibility::Unknown(_) => None,
            };
            let description = self.extract_csed_description(rec.index())?;
            let layer_name = if layer.name.trim().is_empty() {
                format!("layer-{}", layer.order)
            } else {
                layer.name.clone()
            };
            self.ctx.charge_entities(1, "vwx.layer")?;
            self.ir.model.presentation_layers.push(PresentationLayer {
                description,
                visible,
                ..PresentationLayer::new(id.clone(), layer_name)
            });
            self.design_layer_id.insert(layer.record_index, id.clone());

            let target = layer_record_target(&id);
            self.push_attr(
                &key,
                target.clone(),
                "vwx.layer.kind",
                vec![Some(AttributeValue::String("design".to_owned()))],
            )?;
            self.push_attr(
                &key,
                target.clone(),
                "vwx.layer.order",
                vec![Some(AttributeValue::Integer(
                    i64::try_from(layer.order).unwrap_or(0),
                ))],
            )?;
            if let Some(scale) = FiniteReal::new(layer.scale) {
                self.push_attr(
                    &key,
                    target.clone(),
                    "vwx.layer.scale",
                    vec![Some(AttributeValue::Float(scale))],
                )?;
            }
            if let Some(elev) = FiniteReal::new(layer.elevation_mm) {
                if layer.elevation_mm.abs() > MIN_ELEVATION_MM {
                    match self.format_version {
                        195 | 199 | 203 => {
                            inc_u64(&mut self.unverified_elev_195_203, "unverified_elev_195_203")?;
                        }
                        210..=220 => {
                            inc_u64(&mut self.unverified_elev_210_220, "unverified_elev_210_220")?;
                        }
                        223..=232 => {
                            inc_u64(&mut self.unverified_elev_223_232, "unverified_elev_223_232")?;
                        }
                        _ => {}
                    }
                }
                self.push_attr(
                    &key,
                    target.clone(),
                    "vwx.layer.elevation_mm",
                    vec![Some(AttributeValue::Float(elev))],
                )?;
            }
            if !layer.level.is_empty() {
                self.push_attr(
                    &key,
                    target,
                    "vwx.layer.level",
                    vec![Some(AttributeValue::String(layer.level.clone()))],
                )?;
            }
        }

        let mut greyed_classes = 0_u64;
        for class in &self.tables.classes {
            let Some(rec) = self.tree.get(class.record_index) else {
                continue;
            };
            let key = record_key(rec);
            let id = LayerId::from(Identity::compose(
                &cadmpeg_ir::identity_namespace!("vwx", "class", "layer"),
                IdentityKey::encode_key_text(&key),
            ));
            let visible = match class.visibility {
                Visibility::Visible => Some(true),
                Visibility::Invisible => Some(false),
                Visibility::Greyed => {
                    inc_u64(&mut greyed_classes, "greyed_classes")?;
                    Some(true)
                }
                Visibility::Unknown(_) => None,
            };
            let description = self.extract_csed_description(rec.index())?;
            let name = class
                .name
                .clone()
                .filter(|s| !s.trim().is_empty())
                .unwrap_or_else(|| format!("class-{}", class.ref_num));
            self.ctx.charge_entities(1, "vwx.class")?;
            self.ir.model.presentation_layers.push(PresentationLayer {
                description,
                visible,
                ..PresentationLayer::new(id.clone(), name)
            });
            self.class_layer_id.insert(class.ref_num, id.clone());

            let target = layer_record_target(&id);
            self.push_attr(
                &key,
                target.clone(),
                "vwx.layer.kind",
                vec![Some(AttributeValue::String("class".to_owned()))],
            )?;
            self.push_attr(
                &key,
                target.clone(),
                "vwx.class.use_class_attrs",
                vec![Some(AttributeValue::Boolean(class.use_class_attrs))],
            )?;
            self.push_attr(
                &key,
                target.clone(),
                "vwx.class.fill_style",
                vec![Some(AttributeValue::Integer(i64::from(class.fill)))],
            )?;
            self.push_attr(
                &key,
                target.clone(),
                "vwx.class.pen_style",
                vec![Some(AttributeValue::Integer(i64::from(class.pen)))],
            )?;
            self.push_attr(
                &key,
                target.clone(),
                "vwx.class.line_weight_mils",
                vec![Some(AttributeValue::Integer(i64::from(class.line_weight)))],
            )?;
            match self.tables.palette.color(class.fill_palette_idx) {
                Some(rgb) => {
                    if let Some(vec) = AttributeValue::vector(rgb.map(f64::from)) {
                        self.push_attr(
                            &key,
                            target.clone(),
                            "vwx.class.fill_rgb",
                            vec![Some(vec)],
                        )?;
                    }
                    let alpha = read_class_opacities(rec)
                        .map_or(1.0, |o| self.alpha(f64::from(o[0]) / 100.0));
                    if let Some(color) = Color::new(
                        f64::from(rgb[0]) / 255.0,
                        f64::from(rgb[1]) / 255.0,
                        f64::from(rgb[2]) / 255.0,
                        alpha,
                    ) {
                        let app_id = self.ensure_color_appearance(color);
                        self.pending_class_appearances
                            .push((id.clone(), app_id, visible));
                    }
                }
                None if class.fill != 0 => {
                    self.unresolved_palette_colors = self
                        .unresolved_palette_colors
                        .checked_add(1)
                        .ok_or_else(|| {
                            CodecError::malformed("VWX unresolved palette color count overflows")
                        })?;
                }
                None => {}
            }
            match self.tables.palette.color(class.pen_palette_idx) {
                Some(rgb) => {
                    if let Some(vec) = AttributeValue::vector(rgb.map(f64::from)) {
                        self.push_attr(&key, target.clone(), "vwx.class.pen_rgb", vec![Some(vec)])?;
                    }
                }
                None if class.pen != 0 => {
                    self.unresolved_palette_colors = self
                        .unresolved_palette_colors
                        .checked_add(1)
                        .ok_or_else(|| {
                            CodecError::malformed("VWX unresolved palette color count overflows")
                        })?;
                }
                None => {}
            }
            let class_tex_refs = read_class_texture_refs(rec);
            if let Some(tex_refs) = class_tex_refs {
                let nz: Vec<Option<AttributeValue>> = tex_refs
                    .into_iter()
                    .filter(|&v| v != 0)
                    .map(|v| Some(AttributeValue::Integer(i64::from(v))))
                    .collect();
                if !nz.is_empty() {
                    self.push_attr(&key, target, "vwx.class.texture_refs", nz)?;
                }
            }
        }

        if greyed_layers > 0 || greyed_classes > 0 {
            self.losses.push(VwxLossCode::VisibilityGreyedReduced.note(format!(
                "{greyed_layers} design layer(s) and {greyed_classes} class(es) use greyed visibility, emitted as visible"
            )));
        }
        Ok(())
    }

    fn extract_csed_description(&self, parent_idx: u32) -> Result<Option<String>, CodecError> {
        for child_idx in self.tree.children(parent_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() != kind::USER_DATA {
                continue;
            }
            let p = child.payload();
            if !p.starts_with(b"CSED") {
                continue;
            }
            if let Some((name, _)) = extract_bom_utf16_at(self.ctx, p, 0x14)? {
                if !name.is_empty() {
                    return Ok(Some(name));
                }
            }
        }
        Ok(None)
    }

    fn build_folder_paths(&mut self) {
        for rec in self.tree.iter() {
            if !self.work.charge() {
                break;
            }
            if rec.rec_type() != kind::SYMBOL_DEFINITION && rec.rec_type() != kind::RECORD_FORMAT {
                continue;
            }
            let mut segments = Vec::new();
            let mut seen_parents = BTreeSet::new();
            let mut cur = self.tree.parent(rec.index());
            while let Some(pidx) = cur {
                if !self.work.charge() || !seen_parents.insert(pidx) {
                    break;
                }
                let Some(parent) = self.tree.get(pidx) else {
                    break;
                };
                if parent.rec_type() == REC_SYMBOL_FOLDER {
                    if let Some(name) = self.tables.names.get(parent.ref_num()) {
                        if !name.is_empty() {
                            segments.push(name.to_owned());
                        }
                    }
                    cur = self.tree.parent(pidx);
                } else {
                    break;
                }
            }
            if !segments.is_empty() {
                segments.reverse();
                self.folder_paths.insert(rec.index(), segments.join("/"));
            }
        }
    }

    fn build_definitions_and_occurrences(
        &mut self,
        solid_hints: &[SolidOwnerHint],
    ) -> Result<(), CodecError> {
        // Pre-create product definitions for every symbol definition (type 16).
        let mut symdef_records = Vec::new();
        for rec in self.tree.iter() {
            if rec.rec_type() == kind::SYMBOL_DEFINITION {
                symdef_records.push(rec.index());
            }
        }
        for rec_idx in symdef_records {
            if !self.work.charge() {
                break;
            }
            let Some(rec) = self.tree.get(rec_idx) else {
                continue;
            };
            let key = record_key(rec);
            let def_id = symdef_product_id(&key);
            let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
            def.kind = Some(ProductDefinitionKind::Part);
            def.source_name = self
                .tables
                .names
                .get(rec.ref_num())
                .filter(|s| !s.trim().is_empty())
                .map(str::to_owned);
            self.push_def(def)?;
            self.def_by_record.insert(rec.index(), def_id.clone());
            if rec.ref_num() != 0 {
                self.def_by_symref.insert(rec.ref_num(), def_id.clone());
            }
            if let Some(folder) = self.folder_paths.get(&rec.index()).cloned() {
                self.push_attr(
                    &key,
                    AttributeTarget::ProductDefinition(def_id.clone()),
                    "vwx.folder_path",
                    vec![Some(AttributeValue::String(folder))],
                )?;
            }
            self.attach_object_records_48(
                rec.index(),
                &key,
                &AttributeTarget::ProductDefinition(def_id),
            )?;
        }

        // Pre-index existing geometry bodies and tessellations for O(1) hint attachment.
        self.body_index_by_id = self
            .ir
            .geometry
            .bodies
            .iter()
            .enumerate()
            .map(|(i, b)| (b.id.clone(), i))
            .collect();
        self.tess_index_by_id = self
            .ir
            .model
            .tessellations
            .iter()
            .enumerate()
            .map(|(i, t)| (t.id.clone(), i))
            .collect();

        // Pre-collect geometry hints by record index.
        let mut hints_by_rec: HashMap<u32, Vec<OwnerHintTarget>> = HashMap::new();
        for hint in solid_hints {
            hints_by_rec
                .entry(hint.record_index)
                .or_default()
                .push(hint.target.clone());
        }

        // Populate symbol definition contents iteratively.
        let symdef_entries: Vec<(u32, ProductDefinitionId)> = self
            .def_by_record
            .iter()
            .map(|(&k, v)| (k, v.clone()))
            .collect();
        for (sym_rec_idx, sym_def_id) in symdef_entries {
            self.walk_container_children(sym_rec_idx, &sym_def_id, None, 0.0, &hints_by_rec)?;
        }

        // Populate every design layer under the root product definition.
        let design_layers: Vec<(u32, f64)> = self
            .tables
            .layers
            .iter()
            .filter(|l| l.kind == LayerKind::Design && !l.is_private)
            .map(|l| (l.record_index, l.elevation_mm))
            .collect();
        for (layer_rec_idx, layer_elev_mm) in design_layers {
            let layer_id = self.design_layer_id.get(&layer_rec_idx).cloned();
            let root_id = self.root_def_id.clone();
            if let Some(layer_rec) = self.tree.get(layer_rec_idx) {
                self.attach_record_hints(
                    layer_rec,
                    &root_id,
                    layer_id.as_ref(),
                    &hints_by_rec,
                    None,
                );
            }
            self.walk_container_children(
                layer_rec_idx,
                &root_id,
                layer_id.as_ref(),
                layer_elev_mm,
                &hints_by_rec,
            )?;
        }

        // Mark non-group definitions with child occurrences as Assembly.
        for def in &mut self.ir.model.product_definitions {
            if !def.is_root()
                && def.kind != Some(ProductDefinitionKind::Group)
                && !def.occurrences.is_empty()
            {
                def.kind = Some(ProductDefinitionKind::Assembly);
            }
        }
        Ok(())
    }

    fn attach_record_hints(
        &mut self,
        rec: Record<'_>,
        owner_def_id: &ProductDefinitionId,
        layer_id: Option<&LayerId>,
        hints_by_rec: &HashMap<u32, Vec<OwnerHintTarget>>,
        name_override: Option<&str>,
    ) {
        let Some(targets) = hints_by_rec.get(&rec.index()) else {
            return;
        };
        let obj_app = self.resolve_object_appearance(rec);
        let obj_color = obj_app.as_ref().and_then(|(_, color, _)| *color);
        let resolved_name = name_override
            .or_else(|| self.tables.names.get(rec.ref_num()))
            .filter(|s| !s.trim().is_empty())
            .map(str::to_owned);
        let mut owned_body_ids = Vec::new();
        for target in targets {
            match target {
                OwnerHintTarget::Body(body_id) => {
                    if !self.owned_bodies.insert(body_id.clone()) {
                        continue;
                    }
                    owned_body_ids.push(body_id.clone());
                    if let Some(&b_idx) = self.body_index_by_id.get(body_id) {
                        let body = &mut self.ir.geometry.bodies[b_idx];
                        if body.name.is_none() {
                            body.name.clone_from(&resolved_name);
                        }
                        if body.color.is_none() {
                            body.color = obj_color;
                        }
                    }
                    self.record_layer_item(
                        layer_id,
                        rec.class_num(),
                        PresentationItem::Body {
                            body: body_id.clone(),
                        },
                    );
                    if let Some((ref app_id, _, vis)) = obj_app {
                        self.pending_body_appearances
                            .push((body_id.clone(), app_id.clone(), vis));
                    }
                }
                OwnerHintTarget::Tessellation(tess_id) => {
                    if !self.owned_tessellations.insert(tess_id.clone()) {
                        continue;
                    }
                    if let Some(&t_idx) = self.tess_index_by_id.get(tess_id) {
                        let name = resolved_name.as_deref().and_then(NonBlankString::new);
                        self.ir.model.tessellations[t_idx].of = Meshed::Definition {
                            definition: owner_def_id.clone(),
                            name,
                            color: obj_color,
                            visible: None,
                        };
                    }
                    self.record_layer_item(
                        layer_id,
                        rec.class_num(),
                        PresentationItem::Tessellation {
                            tessellation: tess_id.clone(),
                        },
                    );
                    if let Some((ref app_id, _, vis)) = obj_app {
                        self.pending_tess_appearances
                            .push((tess_id.clone(), app_id.clone(), vis));
                    }
                }
            }
        }
        if !owned_body_ids.is_empty() {
            if let Some(&owner_idx) = self.def_index_by_id.get(owner_def_id) {
                self.ir.model.product_definitions[owner_idx]
                    .bodies
                    .extend(owned_body_ids);
            }
        }
    }

    fn walk_container_children(
        &mut self,
        root_container_idx: u32,
        root_owner_def_id: &ProductDefinitionId,
        root_layer_id: Option<&LayerId>,
        root_layer_elev_mm: f64,
        hints_by_rec: &HashMap<u32, Vec<OwnerHintTarget>>,
    ) -> Result<(), CodecError> {
        struct Frame {
            container_idx: u32,
            parent_type: u8,
            owner_def_id: ProductDefinitionId,
            layer_id: Option<LayerId>,
            layer_elev_mm: f64,
            children: Vec<u32>,
            next: usize,
        }
        let make_frame = |tree: &RecordTree<'_>,
                          container_idx: u32,
                          owner_def_id: ProductDefinitionId,
                          layer_id: Option<LayerId>,
                          layer_elev_mm: f64| {
            let parent_type = tree.get(container_idx).map_or(0, Record::rec_type);
            let children: Vec<u32> = tree.children(container_idx).collect();
            Frame {
                container_idx,
                parent_type,
                owner_def_id,
                layer_id,
                layer_elev_mm,
                children,
                next: 0,
            }
        };
        let mut active = BTreeSet::new();
        active.insert(root_container_idx);
        let mut stack = vec![make_frame(
            self.tree,
            root_container_idx,
            root_owner_def_id.clone(),
            root_layer_id.cloned(),
            root_layer_elev_mm,
        )];

        while let Some(frame) = stack.last_mut() {
            if frame.next >= frame.children.len() {
                let done = frame.container_idx;
                stack.pop();
                active.remove(&done);
                continue;
            }
            let child_idx = frame.children[frame.next];
            frame.next = frame
                .next
                .checked_add(1)
                .ok_or_else(|| CodecError::Malformed("container child index overflow".into()))?;
            let parent_type = frame.parent_type;
            let owner_def_id = frame.owner_def_id.clone();
            let layer_id = frame.layer_id.clone();
            let layer_elev_mm = frame.layer_elev_mm;

            if !self.work.charge() {
                self.losses.push(
                    VwxLossCode::BodyScanCapped.note("structure traversal reached its work bound"),
                );
                return Ok(());
            }
            let Some(rec) = self.tree.get(child_idx) else {
                continue;
            };
            // Geometry directly owned by a PIO/wall/slab/roof attaches to that
            // object's own definition below so its occurrence transform applies once.
            if !matches!(
                rec.rec_type(),
                kind::PLUG_IN_OBJECT | kind::WALL | kind::SLAB | REC_ROOF
            ) {
                self.attach_record_hints(rec, &owner_def_id, layer_id.as_ref(), hints_by_rec, None);
            }

            match rec.rec_type() {
                kind::SYMBOL => {
                    self.handle_symbol_instance(
                        rec,
                        &owner_def_id,
                        layer_id.as_ref(),
                        layer_elev_mm,
                    )?;
                }
                kind::GROUP => {
                    if self.is_wall_cut_helper_group(child_idx)
                        || (parent_type == kind::WALL
                            && self.group_has_tdmd_key(child_idx, *b"TDcc"))
                    {
                        continue;
                    }
                    if !active.insert(child_idx) {
                        self.losses.push(
                            VwxLossCode::ProductCycle
                                .note(format!("container cycle detected at record {child_idx}")),
                        );
                        continue;
                    }
                    let key = record_key(rec);
                    let def_id = ProductDefinitionId::from(Identity::compose(
                        &cadmpeg_ir::identity_namespace!("vwx", "group", "product"),
                        IdentityKey::encode_key_text(&key),
                    ));
                    let name = self.tables.names.get(rec.ref_num()).map(str::to_owned);
                    let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
                    def.kind = Some(ProductDefinitionKind::Group);
                    def.source_name.clone_from(&name);
                    self.push_def(def)?;
                    self.attach_object_records_48(
                        child_idx,
                        &key,
                        &AttributeTarget::ProductDefinition(def_id.clone()),
                    )?;
                    // Record owner -> child edge before descending so a symbol
                    // inside this group cannot close a cycle back to an ancestor.
                    if let Some(occ_id) = self.push_occurrence(
                        &owner_def_id,
                        &def_id,
                        rec,
                        None,
                        name,
                        layer_id.as_ref(),
                    )? {
                        if let Some((app_id, _, vis)) = self.resolve_object_appearance(rec) {
                            self.pending_occ_appearances.push((occ_id, app_id, vis));
                        }
                    }
                    stack.push(make_frame(
                        self.tree,
                        child_idx,
                        def_id,
                        layer_id,
                        layer_elev_mm,
                    ));
                }
                kind::PLUG_IN_OBJECT | kind::WALL | kind::SLAB | REC_ROOF => {
                    if !active.insert(child_idx) {
                        self.losses.push(
                            VwxLossCode::ProductCycle
                                .note(format!("container cycle detected at record {child_idx}")),
                        );
                        continue;
                    }
                    let key = record_key(rec);
                    let ns_scope = match rec.rec_type() {
                        kind::WALL => "wall",
                        kind::SLAB => "slab",
                        REC_ROOF => "roof",
                        _ => "pio",
                    };
                    let def_id = ProductDefinitionId::from(Identity::compose(
                        &cadmpeg_ir::identity_namespace!("vwx", "object", "product"),
                        IdentityKey::encode_key_text(&format!("{ns_scope}-{key}")),
                    ));
                    let (name, transform) = match rec.rec_type() {
                        kind::PLUG_IN_OBJECT => {
                            let pio_name = self.last_record_48_format_name(child_idx);
                            let fallback = self.tables.names.get(rec.ref_num()).map(str::to_owned);
                            let xform = self.parse_pio_transform(rec)?;
                            (
                                pio_name
                                    .or(fallback)
                                    .or_else(|| Some("Plug-in Object".to_owned())),
                                xform,
                            )
                        }
                        kind::WALL => {
                            let nm = self
                                .tables
                                .names
                                .get(rec.ref_num())
                                .map_or_else(|| "Wall".to_owned(), str::to_owned);
                            (Some(nm), None)
                        }
                        REC_ROOF => {
                            let nm = self
                                .tables
                                .names
                                .get(rec.ref_num())
                                .map_or_else(|| "Roof".to_owned(), str::to_owned);
                            (Some(nm), None)
                        }
                        _ => {
                            let default_name = if parent_type == REC_ROOF {
                                "Roof Face"
                            } else {
                                "Slab"
                            };
                            let nm = self
                                .tables
                                .names
                                .get(rec.ref_num())
                                .filter(|s| !s.trim().is_empty())
                                .map_or_else(|| default_name.to_owned(), str::to_owned);
                            (Some(nm), None)
                        }
                    };
                    let mut def = ProductDefinition::new(def_id.clone(), Storage::Embedded);
                    def.kind = Some(ProductDefinitionKind::Object);
                    def.source_name.clone_from(&name);
                    self.push_def(def)?;
                    self.attach_object_records_48(
                        child_idx,
                        &key,
                        &AttributeTarget::ProductDefinition(def_id.clone()),
                    )?;
                    self.attach_record_hints(
                        rec,
                        &def_id,
                        layer_id.as_ref(),
                        hints_by_rec,
                        name.as_deref(),
                    );
                    if let Some(occ_id) = self.push_occurrence(
                        &owner_def_id,
                        &def_id,
                        rec,
                        transform,
                        name,
                        layer_id.as_ref(),
                    )? {
                        if let Some((app_id, _, vis)) = self.resolve_object_appearance(rec) {
                            self.pending_occ_appearances.push((occ_id, app_id, vis));
                        }
                    }
                    // Inside a PIO, descendant coordinates are local to the PIO transform.
                    let child_elev = if rec.rec_type() == kind::PLUG_IN_OBJECT {
                        0.0
                    } else {
                        layer_elev_mm
                    };
                    stack.push(make_frame(
                        self.tree, child_idx, def_id, layer_id, child_elev,
                    ));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn handle_symbol_instance(
        &mut self,
        rec: Record<'_>,
        owner_def_id: &ProductDefinitionId,
        layer_id: Option<&LayerId>,
        layer_elev_mm: f64,
    ) -> Result<(), CodecError> {
        let Some(def_ref_off) = self.offsets.sym_def_ref() else {
            return Ok(());
        };
        let Some(def_ref) = View::u32_le_at(rec.payload(), def_ref_off) else {
            self.losses
                .push(VwxLossCode::SymbolDefinitionMissing.note(format!(
                    "symbol instance {} is truncated before its definition reference",
                    rec.index()
                )));
            return Ok(());
        };
        let Some(proto_id) = self.def_by_symref.get(&def_ref).cloned() else {
            self.losses
                .push(VwxLossCode::SymbolDefinitionMissing.note(format!(
                    "symbol instance {} references missing symbol definition {def_ref}",
                    rec.index()
                )));
            return Ok(());
        };
        match self.would_create_cycle(owner_def_id, &proto_id) {
            CycleCheck::Cycle => {
                self.losses.push(VwxLossCode::ProductCycle.note(format!(
                    "symbol instance {} omitted because placing definition `{}` inside `{}` forms a cycle",
                    rec.index(),
                    proto_id.as_str(),
                    owner_def_id.as_str()
                )));
                return Ok(());
            }
            CycleCheck::BudgetExceeded => {
                self.losses.push(VwxLossCode::BodyScanCapped.note(format!(
                    "symbol instance {} omitted because cycle check reached the work bound",
                    rec.index()
                )));
                return Ok(());
            }
            CycleCheck::NoCycle => {}
        }
        if layer_elev_mm.abs() > NONZERO_ELEVATION_TOL_MM {
            inc_u64(
                &mut self.elevated_symbol_instances,
                "elevated_symbol_instances",
            )?;
        }
        let transform = self.parse_symbol_transform(rec)?;
        let name = self.tables.names.get(rec.ref_num()).map(str::to_owned);
        let key = record_key(rec);
        if let Some(occ_id) =
            self.push_occurrence(owner_def_id, &proto_id, rec, transform, name, layer_id)?
        {
            self.attach_object_records_48(
                rec.index(),
                &key,
                &AttributeTarget::Occurrence(occ_id.clone()),
            )?;
            if let Some((app_id, _, vis)) = self.resolve_object_appearance(rec) {
                self.pending_occ_appearances.push((occ_id, app_id, vis));
            }
        }
        Ok(())
    }

    fn push_occurrence(
        &mut self,
        owner_def_id: &ProductDefinitionId,
        prototype_id: &ProductDefinitionId,
        rec: Record<'_>,
        transform: Option<Transform>,
        name: Option<String>,
        layer_id: Option<&LayerId>,
    ) -> Result<Option<OccurrenceId>, CodecError> {
        let Some(&owner_idx) = self.def_index_by_id.get(owner_def_id) else {
            return Ok(None);
        };
        let key = record_key(rec);
        let occ_id = OccurrenceId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "model", "occurrence"),
            IdentityKey::encode_key_text(&key),
        ));
        let mut occ = Occurrence::new(occ_id.clone(), prototype_id.clone(), transform);
        occ.name = name;
        self.ctx.charge_entities(1, "vwx.occurrence")?;
        self.ir.model.occurrences.push(occ);
        self.ir.model.product_definitions[owner_idx]
            .occurrences
            .push(occ_id.clone());
        self.edges
            .entry(owner_def_id.clone())
            .or_default()
            .insert(prototype_id.clone());
        self.record_layer_item(
            layer_id,
            rec.class_num(),
            PresentationItem::Occurrence {
                occurrence: occ_id.clone(),
            },
        );
        Ok(Some(occ_id))
    }

    fn would_create_cycle(
        &self,
        owner: &ProductDefinitionId,
        prototype: &ProductDefinitionId,
    ) -> CycleCheck {
        if owner == prototype {
            return CycleCheck::Cycle;
        }
        if self
            .edges
            .get(owner)
            .is_some_and(|nexts| nexts.contains(prototype))
        {
            return CycleCheck::NoCycle;
        }
        if !self.edges.contains_key(prototype) {
            return CycleCheck::NoCycle;
        }
        let mut stack = vec![prototype];
        let mut visited = BTreeSet::new();
        while let Some(node) = stack.pop() {
            if !self.work.charge() {
                return CycleCheck::BudgetExceeded;
            }
            if node == owner {
                return CycleCheck::Cycle;
            }
            if !visited.insert(node) {
                continue;
            }
            if let Some(nexts) = self.edges.get(node) {
                for next in nexts {
                    if next == owner {
                        return CycleCheck::Cycle;
                    }
                    if self.edges.contains_key(next) {
                        stack.push(next);
                    }
                }
            }
        }
        CycleCheck::NoCycle
    }

    fn parse_symbol_transform(&mut self, rec: Record<'_>) -> Result<Option<Transform>, CodecError> {
        let (Some(mat_off), Some(scl_off)) = (self.offsets.sym_matrix(), self.offsets.sym_scale())
        else {
            inc_u64(&mut self.invalid_transforms, "invalid_transforms")?;
            return Ok(None);
        };
        let p = rec.payload();
        let Some(m) = View::finite_f64s_le_at::<12>(p, mat_off) else {
            inc_u64(&mut self.invalid_transforms, "invalid_transforms")?;
            return Ok(None);
        };
        let Some(scale) = View::finite_f64s_le_at::<3>(p, scl_off) else {
            inc_u64(&mut self.invalid_transforms, "invalid_transforms")?;
            return Ok(None);
        };
        if scale.iter().any(|&s| (s - 1.0).abs() > UNIT_SCALE_TOL) {
            inc_u64(&mut self.unverified_sym_scale, "unverified_sym_scale")?;
        }
        let xform = build_vwx_transform(&m, scale);
        if xform.is_none() {
            inc_u64(&mut self.invalid_transforms, "invalid_transforms")?;
        }
        Ok(xform)
    }

    fn parse_pio_transform(&mut self, rec: Record<'_>) -> Result<Option<Transform>, CodecError> {
        let xform = parse_pio_transform_with_offsets(rec, self.offsets);
        if xform.is_none() {
            inc_u64(&mut self.invalid_transforms, "invalid_transforms")?;
        }
        Ok(xform)
    }

    fn is_wall_cut_helper_group(&self, group_idx: u32) -> bool {
        for child_idx in self.tree.children(group_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() == kind::USER_DATA {
                let p = child.payload();
                if p.starts_with(b"gchw") || p.starts_with(b"ggcw") || p.starts_with(b"cotq") {
                    return true;
                }
            }
        }
        false
    }

    fn group_has_tdmd_key(&self, group_idx: u32, key: [u8; 4]) -> bool {
        for child_idx in self.tree.children(group_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() == kind::USER_DATA {
                if let Some(UserData::Tdmd(tdmd)) = UserData::parse(child.payload()) {
                    if tdmd.key == key {
                        return true;
                    }
                }
            }
        }
        false
    }

    fn last_record_48_format_name(&self, parent_idx: u32) -> Option<String> {
        let mut last = None;
        for child_idx in self.tree.children(parent_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() != kind::RECORD {
                continue;
            }
            if let Some(fref) = View::u32_le_at(child.payload(), 0) {
                if let Some(fmt) = self.formats.get(&fref) {
                    last = Some(fmt.name.clone());
                }
            }
        }
        last
    }

    fn attach_object_records_48(
        &mut self,
        parent_idx: u32,
        scope: &str,
        target: &AttributeTarget,
    ) -> Result<(), CodecError> {
        let child_indices: Vec<u32> = self.tree.children(parent_idx).collect();
        for child_idx in child_indices {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() != kind::RECORD {
                continue;
            }
            let Some(parsed) = self.parse_record_48(child)? else {
                continue;
            };
            let is_ifc = parsed.format_name.starts_with("NNA_Ifc")
                || parsed.format_name.starts_with("NNA_TIfc")
                || parsed.format_name.starts_with("NNA_4Ifc")
                || parsed.format_name.starts_with("NNA_Pset_");
            let is_project_data = parsed.format_name == "Title Block Project Data";

            if is_ifc {
                self.push_attr(
                    scope,
                    target.clone(),
                    "vwx.ifc.entity",
                    vec![Some(AttributeValue::String(parsed.format_name.clone()))],
                )?;
                let mut prm_names: BTreeMap<String, String> = BTreeMap::new();
                let mut prm_values: BTreeMap<String, FieldValue> = BTreeMap::new();
                for (fname, fval) in &parsed.values {
                    if let Some(prefix) = fname.strip_suffix("_name") {
                        if let FieldValue::Text(s) = fval {
                            if !s.is_empty() {
                                prm_names.insert(prefix.to_owned(), s.clone());
                            }
                        }
                    } else if let Some(prefix) = fname.strip_suffix("_value") {
                        prm_values.insert(prefix.to_owned(), fval.clone());
                    } else if !fname.ends_with("_type") {
                        if let Some(av) = fval.to_attribute_value() {
                            self.push_attr(
                                scope,
                                target.clone(),
                                format!("{}.{fname}", parsed.format_name),
                                vec![Some(av)],
                            )?;
                        }
                    }
                }
                for (prefix, pname) in prm_names {
                    if let Some(fval) = prm_values.get(&prefix) {
                        if let Some(av) = fval.to_attribute_value() {
                            self.push_attr(
                                scope,
                                target.clone(),
                                format!("{}.{pname}", parsed.format_name),
                                vec![Some(av)],
                            )?;
                        }
                    }
                }
            } else {
                for (fname, fval) in &parsed.values {
                    let Some(av) = fval.to_attribute_value() else {
                        continue;
                    };
                    self.push_attr(
                        scope,
                        target.clone(),
                        format!("{}.{fname}", parsed.format_name),
                        vec![Some(av.clone())],
                    )?;
                    if is_project_data && !self.emitted_doc_project {
                        self.push_attr(
                            "doc",
                            AttributeTarget::Document,
                            format!("vwx.project.{fname}"),
                            vec![Some(av)],
                        )?;
                    }
                }
                if is_project_data && parsed.tiled_cleanly && !parsed.values.is_empty() {
                    self.emitted_doc_project = true;
                }
            }
        }
        Ok(())
    }

    fn resolve_object_appearance(
        &mut self,
        rec: Record<'_>,
    ) -> Option<(AppearanceId, Option<Color>, Option<bool>)> {
        // 1. Direct `TDMD:rwtt` overall (part id 3) texture assignment.
        for rwtt in self.parse_rwtt_assignments(rec.index()) {
            if rwtt.part_id == 3 {
                if let Some(tex) = self.textures_by_ref.get(&rwtt.texture_ref) {
                    return Some((tex.appearance_id.clone(), None, None));
                }
            }
        }
        // 2. Direct object texture reference field.
        let direct_tex = match rec.rec_type() {
            kind::PLUG_IN_OBJECT => self
                .offsets
                .pio_texture_ref()
                .and_then(|o| View::u32_le_at(rec.payload(), o)),
            kind::CSG_SOLID => self
                .offsets
                .csg_texture_ref()
                .and_then(|o| View::u32_le_at(rec.payload(), o)),
            kind::MESH | kind::POLYGON_3D => self
                .offsets
                .mesh_or_poly3d_texture_ref()
                .and_then(|o| View::u32_le_at(rec.payload(), o)),
            _ => None,
        };
        if let Some(tref) = direct_tex.filter(|&v| v != 0 && v != u32::MAX) {
            if let Some(tex) = self.textures_by_ref.get(&tref) {
                return Some((tex.appearance_id.clone(), None, None));
            }
        }

        // 3. Common fill/pen attributes with by-class flags.
        let attrs = DrawnAttrs::parse(rec)?;
        let class = self.class_by_ref.get(&rec.class_num()).copied();
        let class_rec = class.and_then(|cls| self.tree.get(cls.record_index));
        let class_opacities = class_rec.and_then(read_class_opacities);
        let fill_by_class = (attrs.by_class_0 & BY_CLASS_FILL) != 0;
        let fill_color_by_class = (attrs.by_class_0 & BY_CLASS_FILL_COLOR) != 0;
        let pen_color_by_class = (attrs.by_class_0 & BY_CLASS_PEN_COLOR) != 0;
        let fill_opacity_by_class = (attrs.by_class_1 & BY_CLASS2_FILL_OPACITY) != 0;
        let pen_opacity_by_class = (attrs.by_class_1 & BY_CLASS2_PEN_OPACITY) != 0;

        if fill_by_class {
            if let Some(cls_rec) = class_rec {
                if let Some([tex_0, ..]) = read_class_texture_refs(cls_rec) {
                    if let Some(tex) = self.textures_by_ref.get(&tex_0) {
                        return Some((tex.appearance_id.clone(), None, None));
                    }
                }
            }
        }

        let fill_idx = if fill_color_by_class {
            class.map_or(attrs.fill_palette_idx, |c| c.fill_palette_idx)
        } else {
            attrs.fill_palette_idx
        };
        let pen_idx = if pen_color_by_class {
            class.map_or(attrs.pen_palette_idx, |c| c.pen_palette_idx)
        } else {
            attrs.pen_palette_idx
        };
        let fill_opacity = if fill_opacity_by_class {
            class_opacities.map_or(attrs.fill_opacity_pct, |o| o[0])
        } else {
            attrs.fill_opacity_pct
        };
        let pen_opacity = if pen_opacity_by_class {
            class_opacities.map_or(attrs.pen_opacity_pct, |o| o[1])
        } else {
            attrs.pen_opacity_pct
        };
        let use_fill = if fill_by_class {
            class.is_some_and(|c| c.fill != 0)
        } else {
            attrs.fill_style != 0
        };
        let (pal_idx, opacity_pct) = if use_fill {
            (fill_idx, fill_opacity)
        } else if attrs.pen_style != 0 {
            (pen_idx, pen_opacity)
        } else {
            return None;
        };
        let Some(rgb) = self.tables.palette.color(pal_idx) else {
            if let Some(next) = self.unresolved_palette_colors.checked_add(1) {
                self.unresolved_palette_colors = next;
            }
            return None;
        };
        let alpha = self.alpha(f64::from(opacity_pct) / 100.0);
        let color = Color::new(
            f64::from(rgb[0]) / 255.0,
            f64::from(rgb[1]) / 255.0,
            f64::from(rgb[2]) / 255.0,
            alpha,
        )?;
        let app_id = self.ensure_color_appearance(color);
        Some((app_id, Some(color), None))
    }

    fn parse_rwtt_assignments(&self, parent_idx: u32) -> Vec<RwttAssignment> {
        let mut out = Vec::new();
        for child_idx in self.tree.children(parent_idx) {
            let Some(child) = self.tree.get(child_idx) else {
                continue;
            };
            if child.rec_type() != kind::USER_DATA {
                continue;
            }
            let Some(UserData::Tdmd(tdmd)) = UserData::parse(child.payload()) else {
                continue;
            };
            if &tdmd.key != b"rwtt" {
                continue;
            }
            let (Some(f_parts), Some(f_tex)) = (tdmd.field(1), tdmd.field(3)) else {
                continue;
            };
            let n = index_from_u32(f_parts.count).min(index_from_u32(f_tex.count));
            for i in 0..n {
                let (Some(part_id), Some(raw_tex)) = (f_parts.u32_at(i), f_tex.u32_at(i)) else {
                    break;
                };
                // Signed i32 negative values are sentinel flags, not texture ref numbers.
                let signed = i32::from_ne_bytes(raw_tex.to_ne_bytes());
                if signed <= 0 {
                    continue;
                }
                out.push(RwttAssignment {
                    part_id,
                    texture_ref: raw_tex,
                });
            }
        }
        out
    }

    fn ensure_color_appearance(&mut self, color: Color) -> AppearanceId {
        let key = format!(
            "c-{:x}-{:x}-{:x}-{:x}",
            color.r().to_bits(),
            color.g().to_bits(),
            color.b().to_bits(),
            color.a().to_bits()
        );
        let id = AppearanceId::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "model", "appearance"),
            IdentityKey::encode_key_text(&key),
        );
        self.color_appearances.entry(id.clone()).or_insert(color);
        id
    }

    fn record_layer_item(
        &mut self,
        layer_id: Option<&LayerId>,
        class_num: u32,
        item: PresentationItem,
    ) {
        if let Some(lid) = layer_id {
            self.layer_items
                .entry(lid.clone())
                .or_default()
                .insert(item.clone());
        }
        if let Some(cid) = self.class_layer_id.get(&class_num) {
            self.layer_items
                .entry(cid.clone())
                .or_default()
                .insert(item);
        }
    }

    fn emit_layer_memberships_and_appearances(&mut self) -> Result<(), CodecError> {
        for layer in &mut self.ir.model.presentation_layers {
            if let Some(items) = self.layer_items.remove(&layer.id) {
                layer.items = items.into_iter().map(Into::into).collect();
            }
        }

        let colors: Vec<(AppearanceId, Color)> = self
            .color_appearances
            .iter()
            .map(|(k, v)| (k.clone(), *v))
            .collect();
        for (id, color) in colors {
            self.ctx.charge_entities(1, "vwx.appearance")?;
            self.ir
                .model
                .appearances
                .push(Appearance::of_color(id, "vwx_palette_color", color));
        }

        let occ_apps = std::mem::take(&mut self.pending_occ_appearances);
        for (occ_id, app_id, visible) in occ_apps {
            self.ctx.charge_entities(1, "vwx.appearance-binding")?;
            let id = self.next_binding_id("occ")?;
            let mut binding =
                AppearanceBinding::new(id, AppearanceTarget::Occurrence(occ_id), app_id);
            binding.visible = visible;
            binding.precedence = Some(AppearancePrecedence::Nearest);
            self.ir.model.appearance_bindings.push(binding);
        }

        let body_apps = std::mem::take(&mut self.pending_body_appearances);
        for (body_id, app_id, visible) in body_apps {
            self.ctx.charge_entities(1, "vwx.appearance-binding")?;
            let id = self.next_binding_id("body")?;
            let mut binding = AppearanceBinding::new(id, AppearanceTarget::Body(body_id), app_id);
            binding.visible = visible;
            self.ir.model.appearance_bindings.push(binding);
        }

        let tess_apps = std::mem::take(&mut self.pending_tess_appearances);
        for (tess_id, app_id, visible) in tess_apps {
            self.ctx.charge_entities(1, "vwx.appearance-binding")?;
            let id = self.next_binding_id("tess")?;
            let mut binding =
                AppearanceBinding::new(id, AppearanceTarget::Tessellation(tess_id), app_id);
            binding.visible = visible;
            self.ir.model.appearance_bindings.push(binding);
        }

        let cls_apps = std::mem::take(&mut self.pending_class_appearances);
        for (layer_id, app_id, visible) in cls_apps {
            self.ctx.charge_entities(1, "vwx.appearance-binding")?;
            let id = self.next_binding_id("cls")?;
            let mut binding = AppearanceBinding::new(
                id,
                AppearanceTarget::Record {
                    arena: cadmpeg_core::nonblank_const!("presentation_layers"),
                    id: Identity::from(layer_id),
                },
                app_id,
            );
            binding.visible = visible;
            self.ir.model.appearance_bindings.push(binding);
        }
        Ok(())
    }

    fn report_unattached_leaf_records_48(&mut self) -> Result<(), CodecError> {
        for rec in self.tree.iter() {
            if !self.work.charge() {
                break;
            }
            if rec.rec_type() != kind::RECORD {
                continue;
            }
            let Some(parent_idx) = self.tree.parent(rec.index()) else {
                continue;
            };
            let Some(parent) = self.tree.get(parent_idx) else {
                continue;
            };
            if matches!(
                parent.rec_type(),
                kind::LINE
                    | kind::RECTANGLE
                    | kind::OVAL
                    | kind::ROUNDED_RECTANGLE
                    | kind::POLYGON
                    | kind::ARC
                    | kind::LOCUS
                    | kind::POLYLINE
            ) {
                inc_u64(&mut self.leaf_records_48, "leaf_records_48")?;
            }
        }
        Ok(())
    }

    fn report_deferred_summaries(&mut self) {
        if self.missing_format_records > 0 {
            let first = self
                .first_missing_format_note
                .as_deref()
                .unwrap_or("missing record format");
            self.losses
                .push(VwxLossCode::RecordFieldsIncomplete.note(format!(
                    "{} record(s) skipped for missing format definition (first: {first})",
                    self.missing_format_records
                )));
        }
        if self.incomplete_records > 0 {
            let first = self
                .first_incomplete_note
                .as_deref()
                .unwrap_or("non-tiling record payload");
            self.losses
                .push(VwxLossCode::RecordFieldsIncomplete.note(format!(
                    "{} record(s) did not tile cleanly (first: {first})",
                    self.incomplete_records
                )));
        }
        if self.leaf_records_48 > 0 {
            self.losses
                .push(VwxLossCode::RecordFieldsIncomplete.note(format!(
                    "{} attached record(s) on 2D shape objects were not bound to shape entities",
                    self.leaf_records_48
                )));
        }
        if self.damaged_level_records > 0 {
            self.losses.push(VwxLossCode::RecordDamaged.note(format!(
                "{} level type or level template user-data record(s) could not be decoded",
                self.damaged_level_records
            )));
        }
        if self.invalid_transforms > 0 {
            self.losses.push(VwxLossCode::RecordDamaged.note(format!(
                "{} symbol or plug-in object transform(s) were invalid or truncated",
                self.invalid_transforms
            )));
        }
        if self.unverified_elev_195_203 > 0 {
            self.losses
                .push(VwxLossCode::LayoutUnsupported.note(format!(
                    "{} nonzero layer elevation(s) at offset 0x1a8 (versions 195-203) are not fully verified across 3 design groups",
                    self.unverified_elev_195_203
                )));
        }
        if self.unverified_elev_210_220 > 0 {
            self.losses
                .push(VwxLossCode::LayoutUnsupported.note(format!(
                    "{} nonzero layer elevation(s) at offset 0x1ac (versions 210-220) are not fully verified across 3 design groups",
                    self.unverified_elev_210_220
                )));
        }
        if self.unverified_elev_223_232 > 0 {
            self.losses
                .push(VwxLossCode::LayoutUnsupported.note(format!(
                    "{} nonzero layer elevation(s) at offset 0x1be (versions 223-232) are not fully verified across 3 design groups",
                    self.unverified_elev_223_232
                )));
        }
        if self.unverified_sym_scale > 0 {
            self.losses
                .push(VwxLossCode::LayoutUnsupported.note(format!(
                "{} non-unit symbol axis scale(s) are not fully verified across 3 design groups",
                self.unverified_sym_scale
            )));
        }
        if self.unverified_plain_transparency > 0 {
            self.losses
                .push(VwxLossCode::LayoutUnsupported.note(format!(
                    "{} NNAMaxon Plain Transparency opacity value(s) are not fully verified across 3 design groups; {} outside 0 to 1 were read as opaque",
                    self.unverified_plain_transparency, self.unread_plain_transparency
                )));
        }
        if self.unverified_legacy_non_ascii > 0 {
            self.losses
                .push(VwxLossCode::LayoutUnsupported.note(format!(
                    "{} legacy single-byte record(s) contain non-ASCII bytes with ambiguous platform codepage",
                    self.unverified_legacy_non_ascii
                )));
        }
        if self.unread_materials > 0 {
            self.losses
                .push(VwxLossCode::LayoutUnsupported.note(format!(
                    "{} material resource record(s) (type 19) are unread (VW-05)",
                    self.unread_materials
                )));
        }
        if self.elevated_symbol_instances > 0 {
            self.losses
                .push(VwxLossCode::LayoutUnsupported.note(format!(
                    "{} symbol instance(s) on elevated design layer(s) kept without layer elevation shift; height is unverified",
                    self.elevated_symbol_instances
                )));
        }
        if self.unread_opacities > 0 {
            self.losses
                .push(VwxLossCode::AppearanceOpacityUnread.note(format!(
                    "{} opacity value(s) outside 0 to 1 were read as opaque",
                    self.unread_opacities
                )));
        }
        if self.unresolved_palette_colors > 0 {
            self.losses
                .push(VwxLossCode::PaletteColorUnresolved.note(format!(
                    "{} class or object fill/pen palette color index lookup(s) had no entry in the document palette",
                    self.unresolved_palette_colors
                )));
        }
    }

    /// The alpha of a stored opacity fraction, opaque where the value is no
    /// fraction.
    fn alpha(&mut self, opacity: f64) -> f64 {
        if Fraction::new(opacity).is_some() {
            return opacity;
        }
        if let Some(next) = self.unread_opacities.checked_add(1) {
            self.unread_opacities = next;
        }
        1.0
    }

    fn ensure_all_bodies_owned(&mut self) {
        ensure_root_body_ownership(self.ir);
    }
}

/// Converts a row-vector `Vectorworks` frame (`row0, row1, row2, offset`) and
/// local axis scale `(sx, sy, sz)` into CADIR's column-vector 3x4 `Transform`.
fn build_vwx_transform(m: &[f64; 12], scale: [f64; 3]) -> Option<Transform> {
    let [sx, sy, sz] = scale;
    if !sx.is_finite() || !sy.is_finite() || !sz.is_finite() || sx == 0.0 || sy == 0.0 || sz == 0.0
    {
        return None;
    }
    Transform::affine([
        [m[0] * sx, m[3] * sy, m[6] * sz, m[9]],
        [m[1] * sx, m[4] * sy, m[7] * sz, m[10]],
        [m[2] * sx, m[5] * sy, m[8] * sz, m[11]],
    ])
}

fn layer_record_target(id: &LayerId) -> AttributeTarget {
    AttributeTarget::Record {
        arena: cadmpeg_core::nonblank_const!("presentation_layers"),
        id: Identity::from(id.clone()),
    }
}

fn read_class_opacities(rec: Record<'_>) -> Option<[u8; 2]> {
    let p = rec.payload();
    Some([*p.get(0x15)?, *p.get(0x16)?])
}

fn read_class_texture_refs(rec: Record<'_>) -> Option<[u32; 6]> {
    let p = rec.payload();
    if p.len() < 0x66 {
        return None;
    }
    let mut out = [0_u32; 6];
    for (i, slot) in out.iter_mut().enumerate() {
        let off = 0x4e_usize.checked_add(i.checked_mul(4)?)?;
        *slot = View::u32_le_at(p, off)?;
    }
    Some(out)
}

fn v200_field_width(field_kind: u16) -> Option<usize> {
    match field_kind {
        1 | 16 | 23 | 24 | 25 | 26 | 29 | 30 => Some(4),
        2 | 28 => Some(2),
        3 | 7 | 10 | 11 | 20 | 21 | 22 => Some(10),
        4 | 8 | 9 | 14 | 18 | 19 => Some(8),
        27 => Some(1),
        _ => None,
    }
}

fn v195_field_width(field_kind: u16) -> Option<usize> {
    match field_kind {
        4 | 8 | 9 | 14 | 18 | 19 => Some(4),
        other => v200_field_width(other),
    }
}

const fn is_string_or_choice_kind(field_kind: u16) -> bool {
    matches!(field_kind, 4 | 8 | 9 | 14 | 18 | 19)
}

const fn is_choice_kind(field_kind: u16) -> bool {
    matches!(field_kind, 8 | 9 | 14 | 18 | 19)
}

fn decode_fixed_field(payload: &[u8], pos: usize, field_kind: u16) -> Option<FieldValue> {
    match field_kind {
        1 | 16 | 23 | 24 | 25 | 26 | 29 | 30 => {
            View::i32_le_at(payload, pos).map(|v| FieldValue::Integer(i64::from(v)))
        }
        2 => View::u16_le_at(payload, pos).map(|v| FieldValue::Boolean(v != 0)),
        27 => payload.get(pos).map(|&v| FieldValue::Integer(i64::from(v))),
        28 => View::u16_le_at(payload, pos).map(|v| FieldValue::Integer(i64::from(v))),
        3 | 7 | 10 | 11 | 20 | 21 | 22 => View::f64_le_at(payload, pos)
            .filter(|v| v.is_finite())
            .map(FieldValue::Float),
        _ => None,
    }
}

pub(crate) fn parse_pio_transform_for_version(
    rec: Record<'_>,
    format_version: u32,
) -> Option<Transform> {
    let offsets = VersionOffsets::for_format_version(format_version)?;
    parse_pio_transform_with_offsets(rec, offsets)
}

fn parse_pio_transform_with_offsets(rec: Record<'_>, offsets: VersionOffsets) -> Option<Transform> {
    let mat_off = offsets.pio_matrix()?;
    let off_off = offsets.pio_offset()?;
    let p = rec.payload();
    let axes = View::finite_f64s_le_at::<9>(p, mat_off)?;
    let t = View::finite_f64s_le_at::<3>(p, off_off)?;
    let m = [
        axes[0], axes[1], axes[2], axes[3], axes[4], axes[5], axes[6], axes[7], axes[8], t[0],
        t[1], t[2],
    ];
    build_vwx_transform(&m, [1.0, 1.0, 1.0])
}

pub(crate) fn collect_record_formats(
    ctx: &DecodeContext<'_>,
    tree: &RecordTree<'_>,
    tables: &DocumentTables,
    work: &WorkBudget,
    charge_retention: bool,
) -> Result<RecordFormatsScan, CodecError> {
    let mut formats = HashMap::new();
    let mut noncanonical_count = 0_u64;
    let mut unread_materials = 0_u64;
    let mut capped = false;
    for rec in tree.iter() {
        if !work.charge() {
            capped = true;
            break;
        }
        if rec.rec_type() == REC_MATERIAL {
            inc_u64(&mut unread_materials, "unread_materials")?;
            continue;
        }
        if rec.rec_type() != kind::RECORD_FORMAT || rec.ref_num() == 0 {
            continue;
        }
        let p = rec.payload();
        // Lower u16 is the field count; upper u16 carries format flags.
        let Some(raw_fc) = View::u16_le_at(p, 0) else {
            continue;
        };
        let fc = usize::from(raw_fc);
        let expected_len = fc
            .checked_mul(FORMAT_ENTRY_STRIDE)
            .and_then(|bytes| 0x10_usize.checked_add(bytes));
        let noncanonical = expected_len != Some(p.len());
        if noncanonical {
            inc_u64(&mut noncanonical_count, "noncanonical_count")?;
        }
        let max_entries = if p.len() >= 0x10 {
            p.len().abs_diff(0x10) / FORMAT_ENTRY_STRIDE
        } else {
            0
        };
        let entry_count = fc.min(max_entries);
        let mut fields = Vec::with_capacity(entry_count);
        let mut field_name_bytes = 0_u64;
        for i in 0..entry_count {
            let Some(rel) = i.checked_mul(FORMAT_ENTRY_STRIDE) else {
                break;
            };
            let Some(entry_off) = 0x10_usize.checked_add(rel) else {
                break;
            };
            let Some(entry_end) = entry_off.checked_add(FORMAT_ENTRY_STRIDE) else {
                break;
            };
            let Some(entry) = p.get(entry_off..entry_end) else {
                break;
            };
            let (Some(field_kind), Some(field_offset)) =
                (View::u16_le_at(entry, 0), View::u16_le_at(entry, 2))
            else {
                break;
            };
            let Some(name_buf) = entry.get(FORMAT_NAME_OFFSET..FORMAT_NAME_END) else {
                break;
            };
            let name =
                cadmpeg_core::decode::utf16le_lossy_text(name_buf, name_buf.len() / 2, true)?;
            field_name_bytes = field_name_bytes
                .checked_add(u64_from_index(name.len()))
                .ok_or_else(|| {
                    CodecError::Malformed("record format field name byte count overflow".into())
                })?;
            fields.push(RecordFormatField {
                kind: field_kind,
                offset: usize::from(field_offset),
                name,
            });
        }
        let fmt_name = tables
            .names
            .get(rec.ref_num())
            .filter(|s| !s.trim().is_empty())
            .map_or_else(|| format!("format-{}", rec.ref_num()), str::to_owned);
        let def_bytes = u64::try_from(std::mem::size_of::<RecordFormatDef>())
            .ok()
            .and_then(|base| base.checked_add(u64::try_from(fmt_name.len()).ok()?))
            .and_then(|sum| {
                let field_struct = u64::try_from(std::mem::size_of::<RecordFormatField>()).ok()?;
                let fields_size = u64::try_from(fields.len())
                    .ok()?
                    .checked_mul(field_struct)?;
                sum.checked_add(fields_size)
            })
            .and_then(|sum| sum.checked_add(field_name_bytes))
            .ok_or_else(|| CodecError::Malformed("record format retention overflow".into()))?;
        if charge_retention {
            ctx.retain_bytes(def_bytes, "vwx.record-format")?;
        }
        formats.insert(
            rec.ref_num(),
            RecordFormatDef {
                name: fmt_name,
                fields,
                noncanonical,
            },
        );
    }
    Ok(RecordFormatsScan {
        formats,
        noncanonical_count,
        unread_materials,
        capped,
    })
}

pub(crate) fn parse_record_48_with_format(
    ctx: &DecodeContext<'_>,
    layout: RecordHeaderLayout,
    rec: Record<'_>,
    fmt: &RecordFormatDef,
) -> Result<Option<ParsedRecord48>, CodecError> {
    let p = rec.payload();
    let Some(raw_skip) = View::u16_le_at(p, 4) else {
        return Ok(None);
    };
    let is_v195 = layout == RecordHeaderLayout::V195;
    let fixed_start = if is_v195 {
        // In format 195, payload bytes 4..6 do not carry a byte skip.
        VersionOffsets::r48_fixed_offset()
    } else {
        let Some(start) = VersionOffsets::r48_fixed_offset().checked_add(usize::from(raw_skip))
        else {
            return Ok(None);
        };
        start
    };
    if fixed_start > p.len() {
        return Ok(None);
    }
    let (values, tiled_cleanly, max_end, saw_legacy_non_ascii) = if is_v195 {
        let v200_res = parse_r48_v200(ctx, p, fixed_start, fmt)?;
        if v200_res.1 {
            (v200_res.0, v200_res.1, v200_res.2, false)
        } else {
            let v195_res = parse_r48_v195_legacy(p, fixed_start, fmt);
            if v195_res.1 || v195_res.0.len() > v200_res.0.len() {
                v195_res
            } else {
                (v200_res.0, v200_res.1, v200_res.2, false)
            }
        }
    } else {
        let v200_res = parse_r48_v200(ctx, p, fixed_start, fmt)?;
        (v200_res.0, v200_res.1, v200_res.2, false)
    };
    Ok(Some(ParsedRecord48 {
        format_name: fmt.name.clone(),
        values,
        tiled_cleanly,
        max_end,
        saw_legacy_non_ascii,
    }))
}

fn decode_single_byte_text(bytes: &[u8]) -> (String, bool) {
    let slice = bytes.split(|&b| b == 0).next().unwrap_or(bytes);
    let saw_non_ascii = slice.iter().any(|&b| b >= 0x80);
    (
        slice.iter().map(|&b| char::from(b)).collect(),
        saw_non_ascii,
    )
}

fn record_key(rec: Record<'_>) -> String {
    let uuid = rec.uuid();
    if uuid.iter().any(|&b| b != 0) {
        let mut hex = String::with_capacity(33);
        hex.push('u');
        cadmpeg_core::text::push_lower_hex(&mut hex, &uuid);
        return hex;
    }
    if rec.ref_num() != 0 {
        return format!("r{}", rec.ref_num());
    }
    format!("o{}", rec.index())
}

fn extract_bom_utf16_at(
    _ctx: &DecodeContext<'_>,
    payload: &[u8],
    len_offset: usize,
) -> Result<Option<(String, usize)>, CodecError> {
    let Some(raw_len) = View::u32_le_at(payload, len_offset) else {
        return Ok(None);
    };
    let len = index_from_u32(raw_len);
    let Some(start) = len_offset.checked_add(4) else {
        return Ok(None);
    };
    let Some(end) = start.checked_add(len) else {
        return Ok(None);
    };
    let Some(slice) = payload.get(start..end) else {
        return Ok(None);
    };
    if slice.len() < 2 || slice[0] != 0xff || slice[1] != 0xfe || !slice.len().is_multiple_of(2) {
        return Ok(None);
    }
    let body = &slice[2..];
    let text = cadmpeg_core::decode::utf16le_lossy_text(body, body.len() / 2, false)?;
    Ok(Some((text.trim_end_matches('\0').to_owned(), end)))
}

fn parse_tlts_entry(ctx: &DecodeContext<'_>, payload: &[u8]) -> Result<Option<String>, CodecError> {
    let Some((template_name, pos)) = extract_bom_utf16_at(ctx, payload, 0x14)? else {
        return Ok(None);
    };
    let Some(tag) = View::u32_le_at(payload, pos) else {
        return Ok(None);
    };
    if tag != 8 {
        return Ok(None);
    }
    let Some(type_off) = pos.checked_add(12) else {
        return Ok(None);
    };
    let Some((level_type, _)) = extract_bom_utf16_at(ctx, payload, type_off)? else {
        return Ok(None);
    };
    let label = if template_name.is_empty() {
        level_type
    } else if level_type.is_empty() {
        template_name
    } else {
        format!("{template_name}: {level_type}")
    };
    Ok(Some(label))
}

type Record48Parse = (Vec<(String, FieldValue)>, bool, usize);
type LegacyRecord48Parse = (Vec<(String, FieldValue)>, bool, usize, bool);

fn parse_r48_v200(
    _ctx: &DecodeContext<'_>,
    p: &[u8],
    fixed_start: usize,
    fmt: &RecordFormatDef,
) -> Result<Record48Parse, CodecError> {
    let mut values = Vec::with_capacity(fmt.fields.len());
    let mut incomplete = fmt.noncanonical;
    let mut fixed_end = fixed_start;
    for field in &fmt.fields {
        let Some(width) = v200_field_width(field.kind) else {
            incomplete = true;
            continue;
        };
        if let Some(end) = fixed_start
            .checked_add(field.offset)
            .and_then(|pos| pos.checked_add(width))
        {
            if end <= p.len() {
                fixed_end = fixed_end.max(end);
            }
        }
    }
    let mut max_end = fixed_end;
    for field in &fmt.fields {
        let Some(width) = v200_field_width(field.kind) else {
            incomplete = true;
            continue;
        };
        let Some(pos) = fixed_start.checked_add(field.offset) else {
            incomplete = true;
            continue;
        };
        let Some(end) = pos.checked_add(width) else {
            incomplete = true;
            continue;
        };
        if end > p.len() {
            incomplete = true;
            continue;
        }
        if is_string_or_choice_kind(field.kind) {
            let Some(off_pos) = pos.checked_add(4) else {
                incomplete = true;
                continue;
            };
            let (Some(raw_len), Some(raw_off)) =
                (View::u32_le_at(p, pos), View::u32_le_at(p, off_pos))
            else {
                incomplete = true;
                continue;
            };
            let len = index_from_u32(raw_len);
            if len == 0 {
                values.push((field.name.clone(), FieldValue::Text(String::new())));
            } else if len.is_multiple_of(2) {
                let Some(s_start) = fixed_start.checked_add(index_from_u32(raw_off)) else {
                    incomplete = true;
                    continue;
                };
                if s_start < fixed_end {
                    incomplete = true;
                    continue;
                }
                let Some(s_end) = s_start.checked_add(len) else {
                    incomplete = true;
                    continue;
                };
                let Some(slice) = p.get(s_start..s_end) else {
                    incomplete = true;
                    continue;
                };
                max_end = max_end.max(s_end);
                let raw_text = cadmpeg_core::decode::utf16le_lossy_text(slice, len / 2, false)?;
                let text = if is_choice_kind(field.kind) {
                    raw_text.split('\0').next().unwrap_or("").to_owned()
                } else {
                    raw_text.trim_end_matches('\0').to_owned()
                };
                values.push((field.name.clone(), FieldValue::Text(text)));
            } else {
                incomplete = true;
            }
        } else if let Some(val) = decode_fixed_field(p, pos, field.kind) {
            values.push((field.name.clone(), val));
        } else {
            incomplete = true;
        }
    }
    Ok((values, !incomplete && max_end == p.len(), max_end))
}

fn parse_r48_v195_legacy(
    p: &[u8],
    fixed_start: usize,
    fmt: &RecordFormatDef,
) -> LegacyRecord48Parse {
    let mut sorted: Vec<&RecordFormatField> = fmt.fields.iter().collect();
    sorted.sort_by_key(|f| f.offset);
    let mut values = Vec::with_capacity(sorted.len());
    let mut incomplete = fmt.noncanonical;
    let mut saw_non_ascii = false;
    let mut fixed_end = fixed_start;
    for field in &sorted {
        let Some(width) = v195_field_width(field.kind) else {
            break;
        };
        let Some(end) = fixed_end.checked_add(width) else {
            break;
        };
        if end > p.len() {
            break;
        }
        fixed_end = end;
    }
    let mut cursor = fixed_start;
    let mut max_end = fixed_start;
    for field in sorted {
        let Some(width) = v195_field_width(field.kind) else {
            incomplete = true;
            break;
        };
        let Some(end) = cursor.checked_add(width) else {
            incomplete = true;
            break;
        };
        if end > p.len() {
            incomplete = true;
            break;
        }
        if is_string_or_choice_kind(field.kind) {
            let Some(off_pos) = cursor.checked_add(2) else {
                incomplete = true;
                cursor = end;
                continue;
            };
            let (Some(blen), Some(rel_off)) =
                (View::u16_le_at(p, cursor), View::u16_le_at(p, off_pos))
            else {
                incomplete = true;
                cursor = end;
                continue;
            };
            let len = usize::from(blen);
            if len == 0 {
                values.push((field.name.clone(), FieldValue::Text(String::new())));
            } else if let Some(s_start) = fixed_start.checked_add(usize::from(rel_off)) {
                if s_start < fixed_end {
                    incomplete = true;
                } else if let Some(s_end) = s_start.checked_add(len) {
                    if let Some(slice) = p.get(s_start..s_end) {
                        max_end = max_end.max(s_end);
                        let (text, non_ascii) = decode_single_byte_text(slice);
                        saw_non_ascii |= non_ascii;
                        values.push((field.name.clone(), FieldValue::Text(text)));
                    } else {
                        incomplete = true;
                    }
                } else {
                    incomplete = true;
                }
            } else {
                incomplete = true;
            }
        } else if let Some(val) = decode_fixed_field(p, cursor, field.kind) {
            values.push((field.name.clone(), val));
        } else {
            incomplete = true;
        }
        cursor = end;
        max_end = max_end.max(cursor);
    }
    let aligned_pad_ok = !max_end.is_multiple_of(2)
        && max_end.checked_add(1) == Some(p.len())
        && p.last() == Some(&0);
    (
        values,
        !incomplete && (max_end == p.len() || aligned_pad_ok),
        max_end,
        saw_non_ascii,
    )
}

fn extract_wkt_from_ferg(
    _ctx: &DecodeContext<'_>,
    work: &WorkBudget,
    payload: &[u8],
) -> Result<Option<String>, CodecError> {
    let mut cursor = 0_usize;
    let mut saw_wkt_key = false;
    while cursor
        .checked_add(6)
        .is_some_and(|end| end <= payload.len())
    {
        if !work.charge() {
            break;
        }
        let next_pos = cursor
            .checked_add(1)
            .ok_or_else(|| CodecError::Malformed("georeference cursor overflow".into()))?;
        let body_start = cursor
            .checked_add(2)
            .ok_or_else(|| CodecError::Malformed("georeference cursor overflow".into()))?;
        if let Some(len_off) = cursor.checked_sub(4) {
            if payload.get(cursor) == Some(&0xff) && payload.get(next_pos) == Some(&0xfe) {
                let blen = index_from_u32(View::u32_le_at(payload, len_off).unwrap_or(0));
                if (2..=65_536).contains(&blen) && blen.is_multiple_of(2) {
                    if let Some(end) = cursor.checked_add(blen) {
                        if let Some(slice) = payload.get(body_start..end) {
                            let text = cadmpeg_core::decode::utf16le_lossy_text(
                                slice,
                                slice.len() / 2,
                                false,
                            )?;
                            let trimmed = text.trim_end_matches('\0');
                            if saw_wkt_key
                                && (trimmed.starts_with("PROJCS[")
                                    || trimmed.starts_with("GEOGCS[")
                                    || trimmed.starts_with("PROJCRS[")
                                    || trimmed.starts_with("GEOGCRS["))
                            {
                                return Ok(Some(trimmed.to_owned()));
                            }
                            saw_wkt_key = trimmed == "WKT";
                            cursor = end;
                            continue;
                        }
                    }
                }
            }
        }
        cursor = next_pos;
    }
    Ok(None)
}

pub(crate) fn extract_image_119_payload(payload: &[u8]) -> Option<(&'static str, &[u8])> {
    let tag = payload.get(IMAGE_TAG_OFFSET_IN_PAYLOAD..IMAGE_TAG_END_IN_PAYLOAD)?;
    let (media_type, magic): (&'static str, &[u8]) = match tag {
        b" gnp" => ("image/png", PNG_MAGIC.as_slice()),
        b"gepj" => ("image/jpeg", JPEG_MAGIC.as_slice()),
        _ => return None,
    };
    let tail = payload.get(IMAGE_DATA_START_IN_PAYLOAD..)?;
    if tail.starts_with(magic) {
        let trimmed = crate::records::trim_image_tail(tail, media_type);
        return (!trimmed.is_empty()).then_some((media_type, trimmed));
    }
    // Optional 16-byte metadata header flagged by `0xffff` at payload offset 0x98..0x9a.
    if payload.get(IMAGE_META_MARKER_OFFSET..IMAGE_META_MARKER_END) == Some(&[0xff, 0xff]) {
        if let Some(candidate) = tail.get(IMAGE_META_CHUNK_LEN..) {
            if candidate.starts_with(magic) {
                let trimmed = crate::records::trim_image_tail(candidate, media_type);
                return (!trimmed.is_empty()).then_some((media_type, trimmed));
            }
        }
    }
    None
}

fn find_int(values: &[(String, FieldValue)], name: &str) -> Option<i64> {
    values.iter().find_map(|(k, v)| match (k.as_str(), v) {
        (n, FieldValue::Integer(i)) if n == name => Some(*i),
        _ => None,
    })
}

fn find_float(values: &[(String, FieldValue)], name: &str) -> Option<f64> {
    values.iter().find_map(|(k, v)| match (k.as_str(), v) {
        (n, FieldValue::Float(f)) if n == name => Some(*f),
        _ => None,
    })
}

fn scale_texture_rgb(
    r: i64,
    g: i64,
    b: i64,
    wide_count: &mut u64,
) -> Result<Option<[f64; 3]>, CodecError> {
    let (Ok(r), Ok(g), Ok(b)) = (i32::try_from(r), i32::try_from(g), i32::try_from(b)) else {
        return Ok(None);
    };
    let scale = if r.max(g).max(b) > 255 {
        inc_u64(wide_count, "wide_color_count")?;
        65_535.0
    } else {
        255.0
    };
    Ok(Some([
        (f64::from(r) / scale).clamp(0.0, 1.0),
        (f64::from(g) / scale).clamp(0.0, 1.0),
        (f64::from(b) / scale).clamp(0.0, 1.0),
    ]))
}

#[cfg(test)]
mod tests {
    use std::io::Cursor;

    use cadmpeg_check::validate::validate_neutral;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, WorkBudget};
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_ir::ids::{BodyId, Identity, IdentityKey};
    use cadmpeg_ir::presentation::PresentationItem;
    use cadmpeg_ir::products::ProductDefinitionKind;
    use cadmpeg_ir::CadIr;

    use super::{
        decode_fixed_field, decode_structure, parse_r48_v195_legacy, symdef_product_id, CycleCheck,
        FieldValue, OwnerHintTarget, RecordFormatDef, RecordFormatField, SolidOwnerHint,
        StructureBuilder, StructureInputs, VersionOffsets,
    };
    use crate::loss::VwxLossCode;
    use crate::records::{kind, RecordHeaderLayout, RecordTree};
    use crate::tables::{parse_doc_header, DocumentTables};
    use crate::test_support::{
        build_class_record, build_dcdn_palette, build_doc_header, build_layer_record,
        build_name_list_v195, build_name_list_v200, build_record, build_ref_table, build_vwx,
        VwxFixtureSpec,
    };
    use crate::VwxCodec;

    const ROOT_ADDR: u64 = 0x1000;

    fn uuid_byte(tag: u8) -> [u8; 16] {
        let mut out = [0_u8; 16];
        out[0] = 0x51;
        out[15] = tag;
        out
    }

    fn utf16le(text: &str) -> Vec<u8> {
        text.encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    fn bom_utf16_lp(text: &str) -> Vec<u8> {
        let mut body = vec![0xff, 0xfe];
        body.extend_from_slice(&utf16le(text));
        body.extend_from_slice(&[0, 0]);
        let mut out = u32::try_from(body.len()).unwrap().to_le_bytes().to_vec();
        out.extend_from_slice(&body);
        out
    }

    fn build_rec_with_attrs(
        layout: RecordHeaderLayout,
        rec_type: u8,
        class_num: u32,
        by_class: [u8; 2],
        parent_addr: u64,
        uuid: [u8; 16],
        payload: &[u8],
    ) -> Vec<u8> {
        let mut rec = build_record(layout, rec_type, 0, class_num, parent_addr, uuid, payload);
        rec[0x24] = by_class[0];
        rec[0x25] = by_class[1];
        rec
    }

    fn build_csed(layout: RecordHeaderLayout, parent_addr: u64, text: &str) -> Vec<u8> {
        let lp = bom_utf16_lp(text);
        let outer = u32::try_from(lp.len() + 14).unwrap();
        let inner = u32::try_from(lp.len() + 4).unwrap();
        let mut payload = b"CSED".to_vec();
        payload.extend_from_slice(&0_u16.to_le_bytes());
        payload.extend_from_slice(&outer.to_le_bytes());
        payload.extend_from_slice(&0_u32.to_le_bytes());
        payload.extend_from_slice(&0x1100_u16.to_le_bytes());
        payload.extend_from_slice(&inner.to_le_bytes());
        payload.extend_from_slice(&lp);
        payload.extend_from_slice(&[0; 4]);
        build_record(
            layout,
            kind::USER_DATA,
            0,
            0,
            parent_addr,
            [0; 16],
            &payload,
        )
    }

    fn build_ptll(layout: RecordHeaderLayout, parent_addr: u64, name: &str) -> Vec<u8> {
        let lp = bom_utf16_lp(name);
        let inner = u32::try_from(lp.len() + 4).unwrap();
        let outer = inner + 10;
        let mut payload = b"PTLL".to_vec();
        payload.extend_from_slice(&0_u16.to_le_bytes());
        payload.extend_from_slice(&outer.to_le_bytes());
        payload.extend_from_slice(&0_u32.to_le_bytes());
        payload.extend_from_slice(&0x1100_u16.to_le_bytes());
        payload.extend_from_slice(&inner.to_le_bytes());
        payload.extend_from_slice(&lp);
        payload.extend_from_slice(&[0; 4]);
        build_record(
            layout,
            kind::USER_DATA,
            0,
            0,
            parent_addr,
            [0; 16],
            &payload,
        )
    }

    fn build_tlts(
        layout: RecordHeaderLayout,
        parent_addr: u64,
        template: &str,
        elev: f64,
        level_type: &str,
    ) -> Vec<u8> {
        let t_lp = bom_utf16_lp(template);
        let l_lp = bom_utf16_lp(level_type);
        let mut body = Vec::new();
        body.extend_from_slice(&t_lp);
        body.extend_from_slice(&8_u32.to_le_bytes());
        body.extend_from_slice(&elev.to_le_bytes());
        body.extend_from_slice(&l_lp);
        let inner = u32::try_from(body.len() + 4).unwrap();
        let outer = inner + 10;
        let mut payload = b"TLTS".to_vec();
        payload.extend_from_slice(&0_u16.to_le_bytes());
        payload.extend_from_slice(&outer.to_le_bytes());
        payload.extend_from_slice(&0_u32.to_le_bytes());
        payload.extend_from_slice(&0x1100_u16.to_le_bytes());
        payload.extend_from_slice(&inner.to_le_bytes());
        payload.extend_from_slice(&body);
        build_record(
            layout,
            kind::USER_DATA,
            0,
            0,
            parent_addr,
            [0; 16],
            &payload,
        )
    }

    fn build_tdmd(logical_key: [u8; 4], fields: &[(u16, u16, u32, Vec<u8>)]) -> Vec<u8> {
        let rev = [
            logical_key[3],
            logical_key[2],
            logical_key[1],
            logical_key[0],
        ];
        let dir_len = fields.len() * 6;
        let mut dir = Vec::with_capacity(dir_len);
        let mut data = Vec::new();
        for (fnum, fkind, count, bytes) in fields {
            dir.extend_from_slice(&fnum.to_le_bytes());
            dir.extend_from_slice(&u32::try_from(dir_len + data.len()).unwrap().to_le_bytes());
            data.extend_from_slice(&fkind.to_le_bytes());
            data.extend_from_slice(&count.to_le_bytes());
            data.extend_from_slice(bytes);
        }
        let mut payload = b"TDMD".to_vec();
        payload.extend_from_slice(&5_u16.to_le_bytes());
        payload.extend_from_slice(&rev);
        payload.extend_from_slice(&u16::try_from(fields.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(&u32::try_from(dir.len() + data.len()).unwrap().to_le_bytes());
        payload.extend_from_slice(&dir);
        payload.extend_from_slice(&data);
        payload
    }

    fn build_format_47(
        layout: RecordHeaderLayout,
        ref_num: u32,
        parent_addr: u64,
        flags_hi: u16,
        fields: &[(u16, u16, &str)],
    ) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&u16::try_from(fields.len()).unwrap().to_le_bytes());
        p.extend_from_slice(&flags_hi.to_le_bytes());
        p.resize(0x10, 0);
        for &(fkind, foff, name) in fields {
            let mut entry = [0_u8; 136];
            entry[0..2].copy_from_slice(&fkind.to_le_bytes());
            entry[2..4].copy_from_slice(&foff.to_le_bytes());
            let name_bytes = utf16le(name);
            entry[8..8 + name_bytes.len()].copy_from_slice(&name_bytes);
            p.extend_from_slice(&entry);
        }
        build_record(
            layout,
            kind::RECORD_FORMAT,
            ref_num,
            0,
            parent_addr,
            uuid_byte(u8::try_from(ref_num & 0xff).unwrap()),
            &p,
        )
    }

    fn build_r48_v200(
        layout: RecordHeaderLayout,
        parent_addr: u64,
        fmt_ref: u32,
        skip: u16,
        fixed_bytes: &[u8],
        tail_bytes: &[u8],
        uuid: [u8; 16],
    ) -> Vec<u8> {
        let mut p = Vec::new();
        p.extend_from_slice(&fmt_ref.to_le_bytes());
        p.extend_from_slice(&skip.to_le_bytes());
        p.resize(6 + usize::from(skip), 0);
        p.extend_from_slice(fixed_bytes);
        p.extend_from_slice(tail_bytes);
        build_record(layout, kind::RECORD, 0, 0, parent_addr, uuid, &p)
    }

    fn build_sym15_payload(ver: u32, def_ref: u32, matrix: [f64; 12], scale: [f64; 3]) -> Vec<u8> {
        let vo = VersionOffsets::for_format_version(ver).unwrap();
        let mut p = vec![0_u8; vo.sym_scale().unwrap() + 24];
        p[0x0e] = 100;
        p[0x0f] = 100;
        p[0x14..0x18].copy_from_slice(&1_i32.to_le_bytes());
        p[0x08..0x0a].copy_from_slice(&2_u16.to_le_bytes());
        let d_off = vo.sym_def_ref().unwrap();
        let m_off = vo.sym_matrix().unwrap();
        let s_off = vo.sym_scale().unwrap();
        p[d_off..d_off + 4].copy_from_slice(&def_ref.to_le_bytes());
        for (i, v) in matrix.iter().enumerate() {
            p[m_off + i * 8..m_off + i * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in scale.iter().enumerate() {
            p[s_off + i * 8..s_off + i * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        p
    }

    fn build_pio86_payload(ver: u32, tex_ref: u32, axes: [f64; 9], t: [f64; 3]) -> Vec<u8> {
        let vo = VersionOffsets::for_format_version(ver).unwrap();
        let mut p = vec![0_u8; vo.pio_offset().unwrap() + 24];
        let t_off = vo.pio_texture_ref().unwrap();
        let m_off = vo.pio_matrix().unwrap();
        let o_off = vo.pio_offset().unwrap();
        p[t_off..t_off + 4].copy_from_slice(&tex_ref.to_le_bytes());
        for (i, v) in axes.iter().enumerate() {
            p[m_off + i * 8..m_off + i * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        for (i, v) in t.iter().enumerate() {
            p[o_off + i * 8..o_off + i * 8 + 8].copy_from_slice(&v.to_le_bytes());
        }
        p
    }

    fn build_img119(
        layout: RecordHeaderLayout,
        parent_addr: u64,
        tag: [u8; 4],
        with_meta: bool,
        bytes: &[u8],
    ) -> Vec<u8> {
        let mut p = vec![0_u8; 0x9a];
        p[0x48..0x4c].copy_from_slice(&tag);
        if with_meta {
            p[0x98..0x9a].copy_from_slice(&[0xff, 0xff]);
            p.extend_from_slice(b"stale-header-16b");
        }
        p.extend_from_slice(bytes);
        build_record(layout, kind::BITMAP_FILL, 0, 0, parent_addr, [0; 16], &p)
    }

    #[test]
    fn an_opacity_outside_the_unit_range_stays_stated() {
        let layout = RecordHeaderLayout::V200;
        let ver = 217_u32;
        let mut body = Vec::new();
        body.extend_from_slice(&build_ref_table(layout, ver, &[(0, 0); 35]));
        body.extend_from_slice(&build_name_list_v200(&[
            (21, "NNAMaxon Plain Transparency"),
            (23, "Glass"),
        ]));
        body.extend_from_slice(&build_format_47(
            layout,
            21,
            ROOT_ADDR,
            0,
            &[(3, 0, "Opacity")],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::TEXTURE,
            23,
            0,
            ROOT_ADDR,
            uuid_byte(23),
            &[],
        ));
        let mut stored = 2.0_f64.to_le_bytes().to_vec();
        stored.extend_from_slice(&0_u16.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            0x3000,
            21,
            0,
            &stored,
            &[],
            uuid_byte(25),
        ));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x3000, [0; 16], &[]));
        let doc = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
        let mut vwx = build_vwx(&VwxFixtureSpec {
            version_banner: "VW24.0.0 VW32.1.0",
            format_version: ver,
            doc_header_len: 0x9e0,
            body_bytes: &body,
            ..VwxFixtureSpec::default()
        });
        vwx[0x94..0x94 + 0x9e0].copy_from_slice(&doc);
        let decoded = VwxCodec
            .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
            .unwrap();
        let glass = decoded
            .ir()
            .model
            .appearances
            .iter()
            .find(|appearance| appearance.name.as_deref() == Some("Glass"))
            .expect("texture appearance");
        let opacity = glass
            .properties
            .iter()
            .find(|(name, _)| name.as_str() == "opacity")
            .map(|(_, value)| value.get());
        assert_eq!(opacity, Some(2.0));
        let losses = &decoded.report().losses;
        assert!(losses
            .iter()
            .any(|l| l.message.ends_with("1 outside 0 to 1 were read as opaque")));
        assert!(!losses
            .iter()
            .any(|l| VwxLossCode::AppearanceOpacityUnread.matches(l)));
    }

    #[test]
    fn decodes_layers_classes_symbols_pios_records_textures_and_georef() {
        let layout = RecordHeaderLayout::V200;
        let ver = 217_u32;
        let mut body = Vec::new();

        let names: &[(u32, &str)] = &[
            (2, "None"),
            (3, "WallClass"),
            (10, "SymA"),
            (11, "SymB"),
            (12, "Doors"),
            (20, "NNAMaxon Plain Color"),
            (21, "NNAMaxon Plain Transparency"),
            (22, "NNAMaxon Image Color"),
            (23, "Brick"),
            (30, "NNA_IfcWallStandardCase"),
            (31, "Door"),
            (32, "Title Block Project Data"),
        ];
        body.extend_from_slice(&build_ref_table(layout, ver, &[(0, 0); 35]));
        body.extend_from_slice(&build_name_list_v200(names));
        body.extend_from_slice(&build_dcdn_palette(layout, ROOT_ADDR));

        // Document georeference user data (`feRG`).
        let mut ferg = b"feRG".to_vec();
        ferg.resize(0x20, 0);
        ferg.extend_from_slice(&bom_utf16_lp("WKT"));
        ferg.extend_from_slice(&[0; 8]);
        ferg.extend_from_slice(&bom_utf16_lp("PROJCS[\"Test\"]"));
        body.extend_from_slice(&build_record(
            layout,
            kind::USER_DATA,
            0,
            0,
            ROOT_ADDR,
            [0; 16],
            &ferg,
        ));

        // Level type (`LTLL -> PTLL`) and template (`LTLS -> TLTS`) nested under class/list root (type 57).
        let class_list_addr = 0x1800_u64;
        let ltll_addr = 0x1810_u64;
        let ltls_addr = 0x1820_u64;
        body.extend_from_slice(&build_record(
            layout,
            kind::CLASS_LIST,
            0,
            0,
            ROOT_ADDR,
            [0; 16],
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::USER_DATA,
            0,
            0,
            class_list_addr,
            [0; 16],
            b"LTLL",
        ));
        body.extend_from_slice(&build_ptll(layout, ltll_addr, "Top of Slab"));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            ltll_addr,
            [0; 16],
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::USER_DATA,
            0,
            0,
            class_list_addr,
            [0; 16],
            b"LTLS",
        ));
        body.extend_from_slice(&build_tlts(
            layout,
            ltls_addr,
            "Footing",
            50.0,
            "Top of Footing",
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            ltls_addr,
            [0; 16],
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            class_list_addr,
            [0; 16],
            &[],
        ));

        // Classes (ref 2 visible, ref 3 greyed with texture ref 23 and opacity 70/30).
        body.extend_from_slice(&build_class_record(layout, 2, ROOT_ADDR, 0x80, 0));
        let mut cls3 = build_class_record(layout, 3, ROOT_ADDR, 0x80, 2);
        let cls3_p = 0x50;
        cls3[cls3_p + 0x15] = 70;
        cls3[cls3_p + 0x16] = 30;
        cls3[cls3_p + 0x4e..cls3_p + 0x52].copy_from_slice(&23_u32.to_le_bytes());
        body.extend_from_slice(&cls3);
        body.extend_from_slice(&build_csed(layout, 0x2001, "Class desc"));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x2001, [0; 16], &[]));

        // Record formats (with upper u16 flags = 3 on format 31 to test u16 field count).
        body.extend_from_slice(&build_format_47(
            layout,
            20,
            ROOT_ADDR,
            0,
            &[
                (1, 0, "Color"),
                (1, 4, "Color G"),
                (1, 8, "Color B"),
                (3, 12, "Brightness (%)"),
            ],
        ));
        body.extend_from_slice(&build_format_47(
            layout,
            21,
            ROOT_ADDR,
            0,
            &[(3, 0, "Opacity")],
        ));
        body.extend_from_slice(&build_format_47(
            layout,
            22,
            ROOT_ADDR,
            0,
            &[
                (1, 0, "Filter Color"),
                (1, 4, "Filter Color G"),
                (1, 8, "Filter Color B"),
            ],
        ));
        body.extend_from_slice(&build_format_47(
            layout,
            30,
            ROOT_ADDR,
            0,
            &[
                (4, 0, "IFC_UUID"),
                (4, 8, "prm1_name"),
                (4, 16, "prm1_value"),
            ],
        ));
        body.extend_from_slice(&build_format_47(
            layout,
            31,
            ROOT_ADDR,
            3,
            &[(4, 0, "Label")],
        ));
        body.extend_from_slice(&build_format_47(
            layout,
            32,
            ROOT_ADDR,
            0,
            &[(4, 0, "Project Name")],
        ));

        // Texture (ref 23) with plain color, transparency, and JPEG image behind 0xffff meta chunk.
        let tex_parent = 0x3000;
        body.extend_from_slice(&build_record(
            layout,
            kind::TEXTURE,
            23,
            0,
            ROOT_ADDR,
            uuid_byte(23),
            &[],
        ));
        let mut fc = Vec::new();
        fc.extend_from_slice(&255_i32.to_le_bytes());
        fc.extend_from_slice(&128_i32.to_le_bytes());
        fc.extend_from_slice(&0_i32.to_le_bytes());
        fc.extend_from_slice(&0.5_f64.to_le_bytes());
        fc.extend_from_slice(&0_u16.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            tex_parent,
            20,
            0,
            &fc,
            &[],
            uuid_byte(24),
        ));
        let mut tr = Vec::new();
        tr.extend_from_slice(&0.8_f64.to_le_bytes());
        tr.extend_from_slice(&0_u16.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            tex_parent,
            21,
            0,
            &tr,
            &[],
            uuid_byte(25),
        ));
        let mut ic = Vec::new();
        ic.extend_from_slice(&100_i32.to_le_bytes());
        ic.extend_from_slice(&100_i32.to_le_bytes());
        ic.extend_from_slice(&100_i32.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            tex_parent,
            22,
            0,
            &ic,
            &[],
            uuid_byte(26),
        ));
        body.extend_from_slice(&build_record(layout, 93, 0, 0, 0x3010, [0; 16], &[]));
        body.extend_from_slice(&build_img119(
            layout,
            0x3020,
            *b"gepj",
            true,
            b"\xff\xd8\xff\xe0jpg",
        ));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x3020, [0; 16], &[]));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x3010, [0; 16], &[]));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            tex_parent,
            [0; 16],
            &[],
        ));

        // Symbol folder (ref 12) holding symbol definition SymA (ref 10) and SymB (ref 11) with cycle.
        let folder_parent = 0x4000;
        body.extend_from_slice(&build_record(
            layout,
            92,
            12,
            0,
            ROOT_ADDR,
            uuid_byte(12),
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::SYMBOL_DEFINITION,
            10,
            0,
            folder_parent,
            uuid_byte(10),
            &[],
        ));
        let sym_ab = build_sym15_payload(
            ver,
            11,
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
        );
        body.extend_from_slice(&build_record(
            layout,
            kind::SYMBOL,
            0,
            2,
            0x4010,
            uuid_byte(41),
            &sym_ab,
        ));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x4010, [0; 16], &[]));
        body.extend_from_slice(&build_record(
            layout,
            kind::SYMBOL_DEFINITION,
            11,
            0,
            folder_parent,
            uuid_byte(11),
            &[],
        ));
        let sym_ba = build_sym15_payload(
            ver,
            10,
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
        );
        body.extend_from_slice(&build_record(
            layout,
            kind::SYMBOL,
            0,
            2,
            0x4020,
            uuid_byte(42),
            &sym_ba,
        ));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x4020, [0; 16], &[]));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            folder_parent,
            [0; 16],
            &[],
        ));

        // Design layer with elevated elevation (1250.5) and scale (50.0).
        let layer_parent = 0x5000;
        body.extend_from_slice(&build_layer_record(
            layout, ver, 1, ROOT_ADDR, 1, 0, 1250.5, 50.0, "Floor-1", "", "Story 1",
        ));
        body.extend_from_slice(&build_csed(layout, layer_parent, "Main floor"));

        // Mirrored, rotated, scaled symbol instance (row0=(0,1,0), row1=(-1,0,0), row2=(0,0,1), scale=(-2,3,4)).
        let sym_mir = build_sym15_payload(
            ver,
            10,
            [
                0.0, 1.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 10.0, 20.0, 30.0,
            ],
            [-2.0, 3.0, 4.0],
        );
        body.extend_from_slice(&build_rec_with_attrs(
            layout,
            kind::SYMBOL,
            2,
            [0, 0],
            layer_parent,
            uuid_byte(50),
            &sym_mir,
        ));
        // Missing symbol definition instance (isolated loss).
        let sym_missing = build_sym15_payload(
            ver,
            999,
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
        );
        body.extend_from_slice(&build_record(
            layout,
            kind::SYMBOL,
            0,
            2,
            layer_parent,
            uuid_byte(51),
            &sym_missing,
        ));

        // PIO (86) named by last child 48 (`Door`), with rwtt negative sentinel + valid texture ref.
        let pio_parent = 0x5100;
        let pio_p = build_pio86_payload(
            ver,
            0,
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0],
            [5.0, 6.0, 7.0],
        );
        body.extend_from_slice(&build_record(
            layout,
            kind::PLUG_IN_OBJECT,
            0,
            3,
            layer_parent,
            uuid_byte(60),
            &pio_p,
        ));
        let rwtt = build_tdmd(
            *b"rwtt",
            &[
                (
                    1,
                    8,
                    2,
                    [3_u32, 3].iter().flat_map(|v| v.to_le_bytes()).collect(),
                ),
                (
                    3,
                    8,
                    2,
                    [-1_i32, 23].iter().flat_map(|v| v.to_le_bytes()).collect(),
                ),
            ],
        );
        body.extend_from_slice(&build_record(
            layout,
            kind::USER_DATA,
            0,
            0,
            pio_parent,
            [0; 16],
            &rwtt,
        ));
        let lbl = utf16le("Entry");
        let mut lbl_fix = Vec::new();
        lbl_fix.extend_from_slice(&u32::try_from(lbl.len()).unwrap().to_le_bytes());
        lbl_fix.extend_from_slice(&8_u32.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            pio_parent,
            31,
            0,
            &lbl_fix,
            &lbl,
            uuid_byte(61),
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            pio_parent,
            [0; 16],
            &[],
        ));

        // Wall (68) with wall-cut helper group (skipped), IFC record, and Title Block Project Data.
        let wall_parent = 0x5200;
        let cut_group_parent = 0x5210;
        body.extend_from_slice(&build_record(
            layout,
            kind::WALL,
            0,
            2,
            layer_parent,
            uuid_byte(70),
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::GROUP,
            0,
            2,
            wall_parent,
            uuid_byte(71),
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::USER_DATA,
            0,
            0,
            cut_group_parent,
            [0; 16],
            b"gchw",
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            cut_group_parent,
            [0; 16],
            &[],
        ));
        let s_uid = utf16le("abc-123");
        let s_pn = utf16le("FireRating");
        let s_pv = utf16le("60m");
        let mut ifc_fix = Vec::new();
        let mut ifc_tail = Vec::new();
        for s in [&s_uid, &s_pn, &s_pv] {
            let off = u32::try_from(24 + ifc_tail.len()).unwrap();
            ifc_fix.extend_from_slice(&u32::try_from(s.len()).unwrap().to_le_bytes());
            ifc_fix.extend_from_slice(&off.to_le_bytes());
            ifc_tail.extend_from_slice(s);
        }
        body.extend_from_slice(&build_r48_v200(
            layout,
            wall_parent,
            30,
            0,
            &ifc_fix,
            &ifc_tail,
            uuid_byte(72),
        ));
        let proj = utf16le("Tower");
        let mut proj_fix = Vec::new();
        proj_fix.extend_from_slice(&u32::try_from(proj.len()).unwrap().to_le_bytes());
        proj_fix.extend_from_slice(&8_u32.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            wall_parent,
            32,
            0,
            &proj_fix,
            &proj,
            uuid_byte(73),
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            wall_parent,
            [0; 16],
            &[],
        ));

        // Unread material resource (type 19) -> loss note.
        body.extend_from_slice(&build_record(
            layout,
            19,
            0,
            0,
            layer_parent,
            uuid_byte(80),
            &[],
        ));

        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            layer_parent,
            [0; 16],
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            ROOT_ADDR,
            [0; 16],
            &[],
        ));

        let doc = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [10.0, -20.0]);
        let mut vwx = build_vwx(&VwxFixtureSpec {
            version_banner: "VW28.0.0 VW28.0.0",
            format_version: ver,
            doc_header_len: 0x9e0,
            body_bytes: &body,
            ..VwxFixtureSpec::default()
        });
        vwx[0x94..0x94 + 0x9e0].copy_from_slice(&doc);

        let decoded = VwxCodec
            .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
            .unwrap();
        let ir = decoded.ir();
        let report = validate_neutral(ir).unwrap();
        assert!(report.is_ok(), "validation findings: {:?}", report.findings);

        let losses = &decoded.report().losses;
        assert!(losses.iter().any(|l| VwxLossCode::ProductCycle.matches(l)));
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::SymbolDefinitionMissing.matches(l)));
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::VisibilityGreyedReduced.matches(l)));
        assert!(losses.iter().any(|l| l.message.contains("VW-05")));

        // Verify layers & CSED description & elevation.
        let floor = ir
            .model
            .presentation_layers
            .iter()
            .find(|l| l.name == "Floor-1")
            .unwrap();
        assert_eq!(floor.description.as_deref(), Some("Main floor"));
        assert_eq!(floor.visible, Some(true));
        let elev_attr = ir
            .model
            .attributes
            .iter()
            .find(|a| a.name == "vwx.layer.elevation_mm")
            .unwrap();
        assert!(
            matches!(elev_attr.values.first(), Some(Some(AttributeValue::Float(v))) if (v.get() - 1250.5).abs() < 1e-6)
        );

        // Verify document georeference, level type, level template, and project data.
        assert!(ir
            .model
            .attributes
            .iter()
            .any(|a| a.target.entity == AttributeTarget::Document
                && a.name == "vwx.georeference.wkt"));
        assert!(ir.model.attributes.iter().any(|a| {
            a.target.entity == AttributeTarget::Document
                && a.name == "vwx.level_types"
                && matches!(a.values.first(), Some(Some(AttributeValue::String(s))) if s == "Top of Slab")
        }));
        assert!(ir.model.attributes.iter().any(|a| {
            a.target.entity == AttributeTarget::Document
                && a.name == "vwx.level_templates"
                && matches!(a.values.first(), Some(Some(AttributeValue::String(s))) if s == "Footing: Top of Footing")
        }));
        assert!(ir
            .model
            .attributes
            .iter()
            .any(|a| a.target.entity == AttributeTarget::Document
                && a.name == "vwx.project.Project Name"));
        // Non-unit symbol scale, plain transparency, and v217 elevation report unverified-reading losses.
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::LayoutUnsupported.matches(l)
                && l.message.contains("symbol axis scale")));
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::LayoutUnsupported.matches(l)
                && l.message.contains("Plain Transparency")));
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::LayoutUnsupported.matches(l) && l.message.contains("0x1ac")));

        // Verify folder path on SymA and row-vector transposed/scaled/mirrored transform.
        assert!(ir.model.attributes.iter().any(|a| a.name == "vwx.folder_path" && matches!(a.values.first(), Some(Some(AttributeValue::String(s))) if s == "Doors")));
        let mir_occ = ir
            .model
            .occurrences
            .iter()
            .find(|o| {
                o.transform
                    .is_some_and(|t| (t.affine_rows()[0][3] - 10.0).abs() < 1e-6)
            })
            .unwrap();
        let rows = mir_occ.transform.unwrap().affine_rows();
        assert!((rows[0][0] - 0.0).abs() < 1e-6 && (rows[1][0] - (-2.0)).abs() < 1e-6);
        assert!((rows[0][1] - (-3.0)).abs() < 1e-6 && (rows[1][1] - 0.0).abs() < 1e-6);
        assert!((rows[2][2] - 4.0).abs() < 1e-6);

        // Verify Door PIO naming, rwtt appearance binding, embedded JPEG asset, and IFC record.
        assert!(ir
            .model
            .occurrences
            .iter()
            .any(|o| o.name.as_deref() == Some("Door")));
        // Shader image deduplication across structure and sheets is handled separately.
        assert!(ir.model.assets.iter().any(|a| {
            a.media_type
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some("image/jpeg")
        }));
        assert!(ir
            .model
            .attributes
            .iter()
            .any(|a| a.name == "NNA_IfcWallStandardCase.FireRating"));
        assert!(ir
            .model
            .attributes
            .iter()
            .any(|a| a.name == "NNA_IfcWallStandardCase.IFC_UUID"));
        // Wall-cut helper group (`gchw`) must not create a Group definition.
        assert!(!ir
            .model
            .product_definitions
            .iter()
            .any(|d| d.kind == Some(ProductDefinitionKind::Group)));
    }

    #[test]
    fn attaches_solid_owner_hints_and_handles_v195_legacy_r48() {
        let layout = RecordHeaderLayout::V195;
        let ver = 195_u32;
        let mut body = Vec::new();
        let layer_addr = 0x2000;
        body.extend_from_slice(&build_ref_table(layout, ver, &[(0, 0), (layer_addr, 0)]));
        body.extend_from_slice(&build_name_list_v195(&[(0, ""), (5, "TagFmt")]));
        // Format 5 with one string field (kind 4) sits at document root before the layer.
        body.extend_from_slice(&build_format_47(layout, 5, ROOT_ADDR, 0, &[(4, 0, "Note")]));
        body.extend_from_slice(&build_layer_record(
            layout, ver, 1, ROOT_ADDR, 1, 0, 250.0, 10.0, "L1", "", "",
        ));
        // Group holding a v195 legacy 4B string record with 1-byte even-alignment pad.
        let grp_addr = 0x2100;
        body.extend_from_slice(&build_record(
            layout,
            kind::GROUP,
            0,
            0,
            layer_addr,
            uuid_byte(90),
            &[],
        ));
        // p[4..6] = 0x07fb (ignored in v195!), fixed=4B (len=3, off=4), str="abc", pad=0x00.
        let mut r48_p = Vec::new();
        r48_p.extend_from_slice(&5_u32.to_le_bytes());
        r48_p.extend_from_slice(&0x07fb_u16.to_le_bytes());
        r48_p.extend_from_slice(&3_u16.to_le_bytes());
        r48_p.extend_from_slice(&4_u16.to_le_bytes());
        r48_p.extend_from_slice(b"abc\0");
        body.extend_from_slice(&build_record(
            layout,
            kind::RECORD,
            0,
            0,
            grp_addr,
            uuid_byte(91),
            &r48_p,
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            grp_addr,
            [0; 16],
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            layer_addr,
            [0; 16],
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            ROOT_ADDR,
            [0; 16],
            &[],
        ));

        let doc = build_doc_header(0x9c0, -12, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
        let arena = DecodeArena::new();
        let (ctx, body_view) =
            DecodeContext::from_root_bytes(&body, &arena, &DecodePolicy::default()).unwrap();
        let (_, doc_view) =
            DecodeContext::from_root_bytes(&doc, &arena, &DecodePolicy::default()).unwrap();
        let doc_hdr = parse_doc_header(&ctx, doc_view).unwrap().unwrap();
        let work = WorkBudget::new(10_000);
        let tree = RecordTree::parse(&ctx, body_view, layout, &work).unwrap();
        let tables = DocumentTables::parse(&ctx, &tree, ver, &work).unwrap();

        let body_id = BodyId::from(Identity::compose(
            &cadmpeg_ir::identity_namespace!("vwx", "test", "body"),
            IdentityKey::encode_key_text("b1"),
        ));
        let mut ir = CadIr::empty();
        let grp_idx = tree
            .iter()
            .find(|r| r.rec_type() == kind::GROUP)
            .unwrap()
            .index();
        let mut losses = Vec::new();
        decode_structure(
            &StructureInputs {
                ctx: &ctx,
                tree: &tree,
                doc_header: Some(&doc_hdr),
                tables: &tables,
                format_version: ver,
                solid_hints: &[SolidOwnerHint {
                    record_index: grp_idx,
                    target: OwnerHintTarget::Body(body_id.clone()),
                }],
                work: &work,
            },
            &mut ir,
            &mut losses,
        )
        .unwrap();
        assert!(
            !losses
                .iter()
                .any(|l| VwxLossCode::RecordFieldsIncomplete.matches(l)),
            "unexpected losses: {losses:?}"
        );
        assert!(ir.model.attributes.iter().any(|a| {
            a.name == "TagFmt.Note"
                && matches!(a.values.first(), Some(Some(AttributeValue::String(s))) if s == "abc")
        }));
        let l1 = ir
            .model
            .presentation_layers
            .iter()
            .find(|l| l.name == "L1")
            .unwrap();
        assert!(l1
            .items
            .iter()
            .any(|it| matches!(&it.entity, PresentationItem::Body { body } if body == &body_id)));
        assert!(ir.model.appearance_bindings.iter().all(|b| {
            !matches!(&b.target.entity, AppearanceTarget::Record { .. }) || b.precedence.is_none()
        }));
        ctx.finish_session().unwrap();
    }

    #[test]
    fn handles_wide_plain_color_class_opacity_fill_by_class_and_r48_edge_cases() {
        let layout = RecordHeaderLayout::V200;
        let ver = 232_u32;
        let mut body = Vec::new();
        let names: &[(u32, &str)] = &[
            (2, "NoFill"),
            (3, "HalfOpacity"),
            (10, "SymA"),
            (20, "NNAMaxon Plain Color"),
            (21, "RedTex"),
            (30, "Title Block Project Data"),
            (31, "NoteFmt"),
        ];
        body.extend_from_slice(&build_ref_table(layout, ver, &[(0, 0); 35]));
        body.extend_from_slice(&build_name_list_v200(names));
        body.extend_from_slice(&build_dcdn_palette(layout, ROOT_ADDR));

        // Class 2 has fill == 0 (no fill), class 3 has fill == 1 and fill opacity 70%.
        let mut cls2 = build_class_record(layout, 2, ROOT_ADDR, 0x00, 0);
        cls2[0x50 + 0x10..0x50 + 0x14].copy_from_slice(&0_i32.to_le_bytes());
        body.extend_from_slice(&cls2);
        let mut cls3 = build_class_record(layout, 3, ROOT_ADDR, 0x80, 0);
        cls3[0x50 + 0x04..0x50 + 0x06].copy_from_slice(&1_u16.to_le_bytes());
        cls3[0x50 + 0x15] = 70;
        cls3[0x50 + 0x16] = 30;
        body.extend_from_slice(&cls3);

        body.extend_from_slice(&build_format_47(
            layout,
            20,
            ROOT_ADDR,
            0,
            &[
                (1, 0, "Color"),
                (1, 4, "Color G"),
                (1, 8, "Color B"),
                (3, 12, "Brightness"),
            ],
        ));
        body.extend_from_slice(&build_format_47(
            layout,
            30,
            ROOT_ADDR,
            0,
            &[(4, 0, "Project Name")],
        ));
        body.extend_from_slice(&build_format_47(layout, 31, ROOT_ADDR, 0, &[(4, 0, "Val")]));

        // Texture 21 with 16-bit deep red (62965, 1542, 1542).
        body.extend_from_slice(&build_record(
            layout,
            kind::TEXTURE,
            21,
            0,
            ROOT_ADDR,
            uuid_byte(21),
            &[],
        ));
        let mut pc = Vec::new();
        pc.extend_from_slice(&62_965_i32.to_le_bytes());
        pc.extend_from_slice(&1_542_i32.to_le_bytes());
        pc.extend_from_slice(&1_542_i32.to_le_bytes());
        pc.extend_from_slice(&1.0_f64.to_le_bytes());
        pc.extend_from_slice(&0_u16.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            0x2000,
            20,
            0,
            &pc,
            &[],
            uuid_byte(22),
        ));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x2000, [0; 16], &[]));

        // Symbol definition SymA.
        body.extend_from_slice(&build_record(
            layout,
            kind::SYMBOL_DEFINITION,
            10,
            0,
            ROOT_ADDR,
            uuid_byte(10),
            &[],
        ));
        body.extend_from_slice(&build_record(layout, kind::END, 0, 0, 0x3000, [0; 16], &[]));

        // Layer holding test objects.
        let layer_addr = 0x4000;
        body.extend_from_slice(&build_layer_record(
            layout, ver, 1, ROOT_ADDR, 1, 0, 0.0, 1.0, "L1", "", "",
        ));
        // Symbol instance with BY_CLASS_FILL (0x80), nonzero object fill_style (1), zero pen_style (0)
        // on class 2 (fill == 0) -> must not emit fill appearance. Also truncated scale -> invalid transform loss.
        let mut sym_p = build_sym15_payload(
            ver,
            10,
            [1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0],
            [1.0, 1.0, 1.0],
        );
        sym_p.truncate(sym_p.len() - 8);
        body.extend_from_slice(&build_rec_with_attrs(
            layout,
            kind::SYMBOL,
            2,
            [0x80, 0],
            layer_addr,
            uuid_byte(40),
            &sym_p,
        ));
        // Group with one incomplete Project Data record followed by a clean Project Data record.
        let grp_addr = 0x4100;
        body.extend_from_slice(&build_record(
            layout,
            kind::GROUP,
            0,
            3,
            layer_addr,
            uuid_byte(41),
            &[],
        ));
        // First record has trailing garbage so tiled_cleanly == false.
        let p_bad = utf16le("Bad");
        let mut fix_bad = Vec::new();
        fix_bad.extend_from_slice(&u32::try_from(p_bad.len()).unwrap().to_le_bytes());
        fix_bad.extend_from_slice(&8_u32.to_le_bytes());
        let mut tail_bad = p_bad;
        tail_bad.extend_from_slice(&[0xaa, 0xbb]);
        body.extend_from_slice(&build_r48_v200(
            layout,
            grp_addr,
            30,
            0,
            &fix_bad,
            &tail_bad,
            uuid_byte(42),
        ));
        // Second record is clean and must populate vwx.project.Project Name.
        let p_ok = utf16le("Good");
        let mut fix_ok = Vec::new();
        fix_ok.extend_from_slice(&u32::try_from(p_ok.len()).unwrap().to_le_bytes());
        fix_ok.extend_from_slice(&8_u32.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            grp_addr,
            30,
            0,
            &fix_ok,
            &p_ok,
            uuid_byte(43),
        ));
        // Overlapping string offset (s_start < fixed_end) -> incomplete loss.
        let mut fix_ov = Vec::new();
        fix_ov.extend_from_slice(&2_u32.to_le_bytes());
        fix_ov.extend_from_slice(&0_u32.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            grp_addr,
            31,
            0,
            &fix_ov,
            &[],
            uuid_byte(44),
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            grp_addr,
            [0; 16],
            &[],
        ));
        // 2D rectangle carrying a child type 48 record -> leaf-record loss.
        let rect_addr = 0x4200;
        body.extend_from_slice(&build_record(
            layout,
            kind::RECTANGLE,
            0,
            3,
            layer_addr,
            uuid_byte(45),
            &[0_u8; 0x6c],
        ));
        let mut fix_r = Vec::new();
        fix_r.extend_from_slice(&0_u32.to_le_bytes());
        fix_r.extend_from_slice(&8_u32.to_le_bytes());
        body.extend_from_slice(&build_r48_v200(
            layout,
            rect_addr,
            31,
            0,
            &fix_r,
            &[],
            uuid_byte(46),
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            rect_addr,
            [0; 16],
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            layer_addr,
            [0; 16],
            &[],
        ));
        body.extend_from_slice(&build_record(
            layout,
            kind::END,
            0,
            0,
            ROOT_ADDR,
            [0; 16],
            &[],
        ));

        let doc = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
        let mut vwx = build_vwx(&VwxFixtureSpec {
            version_banner: "VW24.0.0 VW32.1.0",
            format_version: ver,
            doc_header_len: 0x9e0,
            body_bytes: &body,
            ..VwxFixtureSpec::default()
        });
        vwx[0x94..0x94 + 0x9e0].copy_from_slice(&doc);
        let decoded = VwxCodec
            .decode(&mut Cursor::new(&vwx), &DecodeOptions::default())
            .unwrap();
        let ir = decoded.ir();
        let losses = &decoded.report().losses;

        // Wide plain color scales by 65535 (deep red, not pure white).
        let tex = ir
            .model
            .appearances
            .iter()
            .find(|a| a.name.as_deref() == Some("RedTex"))
            .unwrap();
        let c = tex.base_color.unwrap();
        assert!((c.r() - (62_965.0 / 65_535.0)).abs() < 1e-6);
        assert!((c.g() - (1_542.0 / 65_535.0)).abs() < 1e-6);
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::TextureFilterColorScaled.matches(l)));

        // Class 3 appearance keeps 70% fill opacity.
        let cls3_layer = ir
            .model
            .presentation_layers
            .iter()
            .find(|l| l.name == "HalfOpacity")
            .unwrap();
        let cls3_bind = ir
            .model
            .appearance_bindings
            .iter()
            .find(|b| matches!(&b.target.entity, AppearanceTarget::Record { id, .. } if id.as_str() == cls3_layer.id.as_str()))
            .unwrap();
        let cls3_app = ir
            .model
            .appearances
            .iter()
            .find(|a| a.id == cls3_bind.appearance)
            .unwrap();
        assert!((cls3_app.base_color.unwrap().a() - 0.7).abs() < 1e-6);

        // Symbol on NoFill class with BY_CLASS_FILL gets no appearance binding.
        let sym_occ = ir
            .model
            .occurrences
            .iter()
            .find(|o| {
                o.name.is_none()
                    && o.prototype
                        .as_str()
                        .contains("5100000000000000000000000000000a")
            })
            .unwrap();
        assert!(!ir.model.appearance_bindings.iter().any(
            |b| matches!(&b.target.entity, AppearanceTarget::Occurrence(id) if id == &sym_occ.id)
        ));

        // Clean second Project Data record still emits document attribute.
        assert!(ir.model.attributes.iter().any(|a| {
            a.target.entity == AttributeTarget::Document
                && a.name == "vwx.project.Project Name"
                && matches!(a.values.first(), Some(Some(AttributeValue::String(s))) if s == "Good")
        }));

        // Losses for truncated transform, overlapping r48 string, and 2D leaf type 48.
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::RecordDamaged.matches(l) && l.message.contains("transform")));
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::RecordFieldsIncomplete.matches(l)
                && l.message.contains("2D shape")));
        assert!(losses
            .iter()
            .any(|l| VwxLossCode::RecordFieldsIncomplete.matches(l)
                && l.message.contains("did not tile cleanly")));
    }

    #[test]
    fn v228_nonzero_layer_elevation_warns_and_zero_does_not() {
        let layout = RecordHeaderLayout::V200;
        let run = |elev: f64| {
            let mut body = Vec::new();
            body.extend_from_slice(&build_layer_record(
                layout, 228, 1, 0x1000, 1, 0, elev, 1.0, "Design", "", "",
            ));
            body.extend_from_slice(&build_record(
                layout,
                kind::END,
                0,
                0,
                0x2000,
                [0; 16],
                &[0; 8],
            ));
            body.extend_from_slice(&build_record(
                layout,
                kind::END,
                0,
                0,
                0x1000,
                [0; 16],
                &[0; 8],
            ));
            let doc_hdr = build_doc_header(0x9e0, 0, 25.4, "Millimeters", "mm", 0, [0.0, 0.0]);
            let file = build_vwx(&VwxFixtureSpec {
                version_banner: "VW24.0.0 VW31.5.0",
                format_version: 228,
                doc_header_override: Some(&doc_hdr),
                body_bytes: &body,
                ..VwxFixtureSpec::default()
            });
            let decoded = cadmpeg_ir::codec::Codec::decode(
                &crate::VwxCodec,
                &mut std::io::Cursor::new(&file),
                &cadmpeg_ir::codec::DecodeOptions::default(),
            )
            .unwrap();
            decoded.report().losses.clone()
        };
        let nonzero = run(500.0);
        assert!(nonzero
            .iter()
            .any(|l| VwxLossCode::LayoutUnsupported.matches(l) && l.message.contains("0x1be")));
        let zero = run(0.0);
        assert!(!zero
            .iter()
            .any(|l| VwxLossCode::LayoutUnsupported.matches(l) && l.message.contains("0x1be")));
    }

    #[test]
    fn legacy_r48_rejects_string_inside_fixed_area_and_nonfinite_floats() {
        let fmt = RecordFormatDef {
            name: "Legacy".to_owned(),
            fields: vec![
                RecordFormatField {
                    kind: 4,
                    offset: 0,
                    name: "s".to_owned(),
                },
                RecordFormatField {
                    kind: 3,
                    offset: 4,
                    name: "x".to_owned(),
                },
            ],
            noncanonical: false,
        };
        // fixed_start=6, fixed_end=6+4+10=20; rel_off=2 points inside fixed area (s_start=8 < 20).
        let mut p = vec![0_u8; 24];
        p[6..8].copy_from_slice(&4_u16.to_le_bytes());
        p[8..10].copy_from_slice(&2_u16.to_le_bytes());
        p[10..18].copy_from_slice(&f64::NAN.to_le_bytes());
        let (vals, complete, _max_end, _non_ascii) = parse_r48_v195_legacy(&p, 6, &fmt);
        assert!(!complete);
        assert!(vals.is_empty());
        assert!(decode_fixed_field(&f64::INFINITY.to_le_bytes(), 0, 3).is_none());
        assert!(decode_fixed_field(&f64::NAN.to_le_bytes(), 0, 3).is_none());
        assert!(matches!(
            decode_fixed_field(&1.5_f64.to_le_bytes(), 0, 3),
            Some(FieldValue::Float(v)) if (v - 1.5).abs() < 1e-12
        ));
    }

    #[test]
    fn symbol_edges_deduplicate_and_detect_indirect_cycles_fast() {
        let layout = RecordHeaderLayout::V200;
        let sym_a = symdef_product_id("A");
        let sym_b = symdef_product_id("B");
        let sym_c = symdef_product_id("C");
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(20_000);
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        let tables = DocumentTables::default();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let inputs = StructureInputs {
            ctx: &ctx,
            tree: &tree,
            doc_header: None,
            tables: &tables,
            format_version: 210,
            solid_hints: &[],
            work: &work,
        };
        let offsets = VersionOffsets::for_format_version(210).unwrap();
        let mut builder = StructureBuilder::new(&inputs, offsets, &mut ir, &mut losses);

        // Chain B -> d0 -> d1 -> ... -> d399 -> C.
        let mut prev = sym_b.clone();
        for i in 0..400 {
            let next = symdef_product_id(&format!("D{i}"));
            builder.edges.entry(prev).or_default().insert(next.clone());
            prev = next;
        }
        builder.edges.entry(prev).or_default().insert(sym_c.clone());
        builder
            .edges
            .entry(sym_a.clone())
            .or_default()
            .insert(sym_b.clone());
        // 2,000 repeated checks for the already-present A -> B edge stay O(1) each.
        for _ in 0..2_000 {
            assert_eq!(
                builder.would_create_cycle(&sym_a, &sym_b),
                CycleCheck::NoCycle
            );
            builder
                .edges
                .entry(sym_a.clone())
                .or_default()
                .insert(sym_b.clone());
        }
        assert_eq!(builder.edges[&sym_a].len(), 1);
        // Indirect cycle C -> A is still caught.
        assert_eq!(
            builder.would_create_cycle(&sym_c, &sym_a),
            CycleCheck::Cycle
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn class_unresolved_palette_color_reports_loss_only_when_active() {
        let layout = RecordHeaderLayout::V200;
        let mut body = Vec::new();
        body.extend_from_slice(&build_doc_header(
            0x9e0,
            0,
            25.4,
            "Millimeters",
            "mm",
            0,
            [0.0, 0.0],
        ));
        // Inactive class: fill == 0, pen == 0 with OOB palette indices -> no loss.
        let mut inactive = build_class_record(layout, 2, ROOT_ADDR, 0x80, 0);
        let p = 0x50;
        inactive[p + 0x08..p + 0x0a].copy_from_slice(&999_u16.to_le_bytes());
        inactive[p + 0x0a..p + 0x0c].copy_from_slice(&999_u16.to_le_bytes());
        body.extend_from_slice(&inactive);
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&body, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(20_000);
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        let mut tables = DocumentTables::default();
        tables.classes.push(crate::tables::ClassEntry {
            record_index: 1,
            ref_num: 2,
            name: Some("Inactive".to_owned()),
            flags_50: 0,
            use_class_attrs: false,
            fill_palette_idx: 999,
            pen_palette_idx: 999,
            pen: 0,
            line_weight: 0,
            fill: 0,
            visibility: crate::tables::Visibility::Visible,
        });
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        decode_structure(
            &StructureInputs {
                ctx: &ctx,
                tree: &tree,
                doc_header: None,
                tables: &tables,
                format_version: 210,
                solid_hints: &[],
                work: &work,
            },
            &mut ir,
            &mut losses,
        )
        .unwrap();
        assert!(losses.iter().all(|l| {
            !(l.code.namespace() == "vwx"
                && l.code.local_code() == "appearance.palette-color-unresolved")
        }));

        // Active class: fill == 1 with OOB palette index -> charges loss.
        tables.classes[0].fill = 1;
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        decode_structure(
            &StructureInputs {
                ctx: &ctx,
                tree: &tree,
                doc_header: None,
                tables: &tables,
                format_version: 210,
                solid_hints: &[],
                work: &work,
            },
            &mut ir,
            &mut losses,
        )
        .unwrap();
        let code = VwxLossCode::PaletteColorUnresolved.note("").code;
        assert!(
            losses.iter().any(|l| l.code == code),
            "expected appearance.palette-color-unresolved, got: {losses:?}"
        );
        ctx.finish_session().unwrap();
    }

    #[test]
    fn object_unresolved_palette_color_reports_loss() {
        let layout = RecordHeaderLayout::V200;
        let mut payload = vec![0_u8; 0x20];
        payload[0x08..0x0a].copy_from_slice(&999_u16.to_le_bytes()); // fill_palette_idx (OOB)
        payload[0x14..0x18].copy_from_slice(&1_i32.to_le_bytes()); // fill_style != 0
        let body = build_record(layout, kind::LINE, 0, 0, ROOT_ADDR, [1; 16], &payload);
        let arena = DecodeArena::new();
        let (ctx, view) =
            DecodeContext::from_root_bytes(&body, &arena, &DecodePolicy::default()).unwrap();
        let work = WorkBudget::new(20_000);
        let tree = RecordTree::parse(&ctx, view, layout, &work).unwrap();
        let tables = DocumentTables::default();
        let inputs = StructureInputs {
            ctx: &ctx,
            tree: &tree,
            doc_header: None,
            tables: &tables,
            format_version: 210,
            solid_hints: &[],
            work: &work,
        };
        let offsets = VersionOffsets::for_format_version(210).unwrap();
        let mut ir = CadIr::empty();
        let mut losses = Vec::new();
        let mut builder = StructureBuilder::new(&inputs, offsets, &mut ir, &mut losses);
        assert!(builder
            .resolve_object_appearance(tree.get(0).unwrap())
            .is_none());
        assert_eq!(builder.unresolved_palette_colors, 1);
        builder.report_deferred_summaries();
        assert!(
            losses.iter().any(|l| {
                l.code.namespace() == "vwx"
                    && l.code.local_code() == "appearance.palette-color-unresolved"
            }),
            "expected appearance.palette-color-unresolved from object path, got: {losses:?}"
        );
        ctx.finish_session().unwrap();
    }
}
