// SPDX-License-Identifier: Apache-2.0
//! Unified typed drawing database shared by all `AutoCAD` `.dwg` release
//! readers (legacy R1.4 through R12 and R13 through R2018+).
//!
//! All decoder slices inspect only [`DwgDatabase`] when mapping to neutral
//! CADIR. High-volume object storage uses a dense `Vec<ObjectRecord>` paired
//! with a handle-to-index map so large drawings avoid B-tree node overhead.

use std::any::Any;
use std::collections::{BTreeMap, HashMap};

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::UnitSystem;
use cadmpeg_ir::report::loss::LossNote;

use crate::bits::DwgColor;
use crate::dialect::DwgVersion;
use crate::ids::ObjectKey;
use crate::loss::DwgLossCode;
use crate::record::{ClassEntry, CommonData};
use crate::space::DrawingUnits;

/// Dense index into [`DwgDatabase::objects`].
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct ObjIdx(pub(crate) u32);

impl ObjIdx {
    pub(crate) fn from_usize(idx: usize) -> Option<Self> {
        u32::try_from(idx).ok().map(Self)
    }

    pub(crate) fn index(self) -> usize {
        cadmpeg_core::decode::index_from_u32(self.0)
    }
}

/// Compact object type label avoiding per-entity heap allocations.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum TypeTag {
    Fixed(&'static str),
    Unknown(u16),
}

impl TypeTag {
    pub(crate) fn name(&self) -> std::borrow::Cow<'static, str> {
        match *self {
            Self::Fixed(s) => std::borrow::Cow::Borrowed(s),
            Self::Unknown(code) => std::borrow::Cow::Owned(format!("UNKNOWN_{code}")),
        }
    }
}

/// Parsed `AcDb:Header` variables shared across all slices.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct HeaderVars {
    pub(crate) parsed: bool,
    pub(crate) required_versions: Option<u64>,
    pub(crate) insunits: Option<u16>,
    pub(crate) measurement: Option<i16>,
    pub(crate) lunits: Option<u16>,
    pub(crate) luprec: Option<u16>,
    pub(crate) aunits: Option<u16>,
    pub(crate) auprec: Option<u16>,
    pub(crate) ltscale: Option<f64>,
    pub(crate) celtscale: Option<f64>,
    pub(crate) textsize: Option<f64>,
    pub(crate) plinewid: Option<f64>,
    pub(crate) pdmode: Option<u16>,
    pub(crate) pdsize: Option<f64>,
    pub(crate) tilemode: Option<bool>,
    pub(crate) lwdisplay: Option<bool>,
    pub(crate) cecolor: Option<DwgColor>,
    pub(crate) handseed: Option<u64>,
    pub(crate) clayer: Option<u64>,
    pub(crate) textstyle: Option<u64>,
    pub(crate) celtype: Option<u64>,
    pub(crate) cmaterial: Option<u64>,
    pub(crate) dimstyle: Option<u64>,
    pub(crate) cmlstyle: Option<u64>,
    pub(crate) psvpscale: Option<f64>,
    pub(crate) pinsbase: Option<[f64; 3]>,
    pub(crate) pextmin: Option<[f64; 3]>,
    pub(crate) pextmax: Option<[f64; 3]>,
    pub(crate) plimmin: Option<[f64; 2]>,
    pub(crate) plimmax: Option<[f64; 2]>,
    pub(crate) pelevation: Option<f64>,
    pub(crate) pucsorg: Option<[f64; 3]>,
    pub(crate) pucsxdir: Option<[f64; 3]>,
    pub(crate) pucsydir: Option<[f64; 3]>,
    pub(crate) pucsname: Option<u64>,
    pub(crate) insbase: Option<[f64; 3]>,
    pub(crate) extmin: Option<[f64; 3]>,
    pub(crate) extmax: Option<[f64; 3]>,
    pub(crate) limmin: Option<[f64; 2]>,
    pub(crate) limmax: Option<[f64; 2]>,
    pub(crate) elevation: Option<f64>,
    pub(crate) ucsorg: Option<[f64; 3]>,
    pub(crate) ucsxdir: Option<[f64; 3]>,
    pub(crate) ucsydir: Option<[f64; 3]>,
    pub(crate) ucsname: Option<u64>,
    pub(crate) dimscale: Option<f64>,
    pub(crate) dimtxt: Option<f64>,
    pub(crate) dimasz: Option<f64>,
    pub(crate) block_control: Option<u64>,
    pub(crate) layer_control: Option<u64>,
    pub(crate) style_control: Option<u64>,
    pub(crate) ltype_control: Option<u64>,
    pub(crate) view_control: Option<u64>,
    pub(crate) ucs_control: Option<u64>,
    pub(crate) vport_control: Option<u64>,
    pub(crate) appid_control: Option<u64>,
    pub(crate) dimstyle_control: Option<u64>,
    pub(crate) vx_control: Option<u64>,
    pub(crate) dict_acad_group: Option<u64>,
    pub(crate) dict_acad_mlinestyle: Option<u64>,
    pub(crate) dict_named_object: Option<u64>,
    pub(crate) dict_layout: Option<u64>,
    pub(crate) dict_plotsettings: Option<u64>,
    pub(crate) dict_plotstylename: Option<u64>,
    pub(crate) dict_material: Option<u64>,
    pub(crate) dict_color: Option<u64>,
    pub(crate) dict_visualstyle: Option<u64>,
    pub(crate) block_record_pspace: Option<u64>,
    pub(crate) block_record_mspace: Option<u64>,
    pub(crate) ltype_bylayer: Option<u64>,
    pub(crate) ltype_byblock: Option<u64>,
    pub(crate) ltype_continuous: Option<u64>,
    pub(crate) menu: Option<String>,
    pub(crate) hyperlink_base: Option<String>,
    pub(crate) stylesheet: Option<String>,
    pub(crate) fingerprint_guid: Option<String>,
    pub(crate) version_guid: Option<String>,
    pub(crate) project_name: Option<String>,
}

/// One of the ten fixed table-control objects.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ControlTable {
    pub(crate) handle: u64,
    pub(crate) kind: ControlKind,
    pub(crate) entries: Vec<u64>,
    pub(crate) extra_handles: Vec<u64>,
}

/// Kind of fixed table-control object.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub(crate) enum ControlKind {
    Block,
    Layer,
    Style,
    Ltype,
    View,
    Ucs,
    Vport,
    AppId,
    DimStyle,
    Vx,
}

/// `BlockHeaderEntry::flags` bit indicating the block definition is loaded.
pub(crate) const BLOCK_FLAG_LOADED: u16 = 0x400;

/// Block header table record (`BLOCK_HEADER`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct BlockHeaderEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) flags: u16,
    pub(crate) base_point: [f64; 3],
    pub(crate) xref_path: Option<String>,
    pub(crate) description: Option<String>,
    pub(crate) layout_handle: Option<u64>,
    pub(crate) entities: Vec<ObjIdx>,
    pub(crate) insert_handles: Vec<u64>,
    pub(crate) block_entity: Option<u64>,
    pub(crate) endblk_entity: Option<u64>,
    pub(crate) first_entity: Option<u64>,
    pub(crate) last_entity: Option<u64>,
    pub(crate) insert_units: Option<u16>,
    pub(crate) explodable: Option<bool>,
    pub(crate) block_scaling: Option<u8>,
    pub(crate) preview_size: Option<usize>,
    pub(crate) xref_handle: Option<u64>,
}

impl BlockHeaderEntry {
    pub(crate) const fn is_anonymous(&self) -> bool {
        (self.flags & 0x01) != 0
    }

    pub(crate) const fn is_xref(&self) -> bool {
        (self.flags & 0x04) != 0
    }

    pub(crate) const fn is_xref_overlaid(&self) -> bool {
        (self.flags & 0x08) != 0
    }

    pub(crate) const fn is_loaded(&self) -> bool {
        (self.flags & BLOCK_FLAG_LOADED) != 0
    }
}

/// Layer table record (`LAYER`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct LayerEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) flags: u16,
    pub(crate) frozen: bool,
    pub(crate) off: bool,
    pub(crate) plottable: bool,
    pub(crate) linewt: Option<u8>,
    pub(crate) color: DwgColor,
    pub(crate) ltype_handle: Option<u64>,
    pub(crate) material_handle: Option<u64>,
    pub(crate) plotstyle_handle: Option<u64>,
}

impl LayerEntry {
    pub(crate) const fn is_locked(&self) -> bool {
        (self.flags & 0x04) != 0
    }
}

/// Single dash element inside an `LTYPE` record.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LtypeDash {
    pub(crate) length: f64,
    pub(crate) complex_shapecode: u16,
    pub(crate) style_handle: Option<u64>,
    pub(crate) text: Option<String>,
    pub(crate) x_offset: f64,
    pub(crate) y_offset: f64,
    pub(crate) scale: f64,
    pub(crate) rotation: f64,
    pub(crate) shape_flag: u16,
}

/// Line-type table record (`LTYPE`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LtypeEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) description: String,
    pub(crate) pattern_len: f64,
    pub(crate) alignment: u8,
    pub(crate) dashes: Vec<LtypeDash>,
}

/// Text style table record (`STYLE`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct StyleEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) fixed_height: f64,
    pub(crate) width_factor: f64,
    pub(crate) oblique_angle: f64,
    pub(crate) font_file: String,
    pub(crate) bigfont_file: String,
    pub(crate) flags: u8,
    pub(crate) last_height: Option<f64>,
}

/// Optional extended dimension-style variables for tolerance and formatting.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DimStyleVars {
    pub(crate) dimapost: Option<String>,
    pub(crate) dimtol: Option<bool>,
    pub(crate) dimlim: Option<bool>,
    pub(crate) dimalt: Option<bool>,
    pub(crate) dimtp: Option<f64>,
    pub(crate) dimtm: Option<f64>,
    pub(crate) dimtfac: Option<f64>,
    pub(crate) dimrnd: Option<f64>,
    pub(crate) dimdec: Option<u16>,
    pub(crate) dimtdec: Option<u16>,
    pub(crate) dimadec: Option<u16>,
    pub(crate) dimzin: Option<u16>,
    pub(crate) dimtzin: Option<u16>,
    pub(crate) dimazin: Option<u16>,
    pub(crate) dimaunit: Option<u16>,
    pub(crate) dimlunit: Option<u16>,
}

/// Dimension style table record (`DIMSTYLE`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct DimStyleEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) dimscale: Option<f64>,
    pub(crate) dimasz: Option<f64>,
    pub(crate) dimtxt: Option<f64>,
    pub(crate) dimlfac: Option<f64>,
    pub(crate) dimgap: Option<f64>,
    pub(crate) dimpost: Option<String>,
    pub(crate) dimtxsty: Option<u64>,
    pub(crate) extra: Option<Box<DimStyleVars>>,
}

/// Saved view table record (`VIEW`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct ViewEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) height: f64,
    pub(crate) width: f64,
    pub(crate) center: [f64; 2],
    pub(crate) target: [f64; 3],
    pub(crate) direction: [f64; 3],
    pub(crate) twist: f64,
    pub(crate) lens_length: f64,
    pub(crate) view_mode: u16,
    pub(crate) is_pspace: bool,
}

/// User coordinate system table record (`UCS`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct UcsEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) origin: [f64; 3],
    pub(crate) x_dir: [f64; 3],
    pub(crate) y_dir: [f64; 3],
}

/// Tiled viewport table record (`VPORT`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct VportEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) height: f64,
    pub(crate) aspect_ratio: f64,
    pub(crate) center: [f64; 2],
    pub(crate) target: [f64; 3],
    pub(crate) direction: [f64; 3],
    pub(crate) twist: f64,
    pub(crate) lens_length: f64,
    pub(crate) view_mode: u16,
    pub(crate) lower_left: [f64; 2],
    pub(crate) upper_right: [f64; 2],
}

/// Legacy viewport extended-data table record (`VX`, pre-R13).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct VxEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) flags: u8,
    pub(crate) is_on: bool,
    pub(crate) viewport_handle: Option<u64>,
}

/// Paper-space or model-space layout record (`LAYOUT`).
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct LayoutEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
    pub(crate) tab_order: i32,
    pub(crate) flags: u16,
    pub(crate) paper_width: Option<f64>,
    pub(crate) paper_height: Option<f64>,
    pub(crate) plot_paper_units: Option<u16>,
    pub(crate) block_header_handle: Option<u64>,
    pub(crate) active_viewport_handle: Option<u64>,
    pub(crate) viewport_handles: Vec<u64>,
}

/// Dictionary object (`DICTIONARY` / `ACDBDICTIONARYWDFLT`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct DictionaryEntry {
    pub(crate) handle: u64,
    pub(crate) is_hard_owner: bool,
    pub(crate) cloning: u16,
    pub(crate) entries: Vec<(String, u64)>,
    pub(crate) default_handle: Option<u64>,
}

/// Registered application entry (`APPID`).
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct AppIdEntry {
    pub(crate) key: Option<ObjectKey>,
    pub(crate) name: String,
}

/// Retained `XRECORD` payload and object-ID handles.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct XRecordData {
    pub(crate) raw_bytes: Vec<u8>,
    pub(crate) cloning: Option<u16>,
    pub(crate) objid_handles: Vec<u64>,
}

/// Typed payload stored on an [`ObjectRecord`].
pub(crate) enum ObjectPayload {
    Control(ControlTable),
    BlockHeader(Box<BlockHeaderEntry>),
    Layer(Box<LayerEntry>),
    Ltype(Box<LtypeEntry>),
    Style(Box<StyleEntry>),
    DimStyle(Box<DimStyleEntry>),
    View(Box<ViewEntry>),
    Ucs(Box<UcsEntry>),
    Vport(Box<VportEntry>),
    Vx(Box<VxEntry>),
    Layout(Box<LayoutEntry>),
    Dictionary(Box<DictionaryEntry>),
    AppId(Box<AppIdEntry>),
    XRecord(Box<XRecordData>),
    Placeholder,
    DictionaryVar {
        schema: u8,
        value: String,
    },
    /// Custom slice-owned parsed object payload (for curves, solids, notes, looks, etc.).
    Slice(Box<dyn Any>),
    /// Recognized object whose body parser is not registered yet.
    Unparsed,
    /// Record header or body failed to parse cleanly; isolated to this object.
    Malformed,
}

/// One framed object record inside [`DwgDatabase::objects`].
pub(crate) struct ObjectRecord {
    pub(crate) key: ObjectKey,
    pub(crate) handle: u64,
    pub(crate) type_code: u16,
    pub(crate) is_entity: bool,
    pub(crate) common: CommonData,
    pub(crate) payload: ObjectPayload,
    /// Trailing unconsumed bits reported when a parser did not consume the record cleanly.
    pub(crate) unconsumed_bits: usize,
}

/// Handle-resolution and owner-hierarchy diagnostic summary.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub(crate) struct ReferenceStats {
    pub(crate) dangling_handles: usize,
    pub(crate) owner_cycles: usize,
    pub(crate) duplicate_handles: usize,
}

/// Complete typed drawing database read from any supported `.dwg` release.
pub(crate) struct DwgDatabase {
    pub(crate) version: Option<DwgVersion>,
    pub(crate) codepage: u16,
    pub(crate) header: HeaderVars,
    pub(crate) classes: Vec<ClassEntry>,
    pub(crate) class_index: HashMap<u16, usize>,
    pub(crate) handle_map_entries: usize,
    pub(crate) used_second_header_fallback: bool,
    pub(crate) objects: Vec<ObjectRecord>,
    pub(crate) handle_index: HashMap<u64, ObjIdx>,
    pub(crate) controls: BTreeMap<u64, usize>,
    pub(crate) blocks: Vec<ObjIdx>,
    pub(crate) layers: Vec<ObjIdx>,
    pub(crate) ltypes: Vec<ObjIdx>,
    pub(crate) styles: Vec<ObjIdx>,
    pub(crate) dimstyles: Vec<ObjIdx>,
    pub(crate) views: Vec<ObjIdx>,
    pub(crate) ucs: Vec<ObjIdx>,
    pub(crate) vports: Vec<ObjIdx>,
    pub(crate) vxs: Vec<ObjIdx>,
    pub(crate) layouts: Vec<ObjIdx>,
    pub(crate) dictionaries: Vec<ObjIdx>,
    pub(crate) appids: Vec<ObjIdx>,
    /// Count of unparsed object records grouped by type name.
    pub(crate) unparsed_types: BTreeMap<String, usize>,
    /// Count of malformed object records isolated during parsing.
    pub(crate) malformed_records: usize,
    /// Count of parsed records that left unexpected trailing bits.
    pub(crate) unconsumed_records: usize,
    /// Count of unconsumed records grouped by type name.
    pub(crate) unconsumed_types: BTreeMap<String, usize>,
    /// Resolved handle/cycle diagnostics.
    pub(crate) refs: ReferenceStats,
    /// Approximate heap bytes tracked against the session budget.
    pub(crate) retained_bytes: u64,
}

impl DwgDatabase {
    /// Creates an empty database for an R13–R2018+ drawing.
    pub(crate) fn new(version: DwgVersion, codepage: u16) -> Self {
        Self {
            version: Some(version),
            codepage,
            header: HeaderVars::default(),
            classes: Vec::new(),
            class_index: HashMap::new(),
            handle_map_entries: 0,
            used_second_header_fallback: false,
            objects: Vec::new(),
            handle_index: HashMap::new(),
            controls: BTreeMap::new(),
            blocks: Vec::new(),
            layers: Vec::new(),
            ltypes: Vec::new(),
            styles: Vec::new(),
            dimstyles: Vec::new(),
            views: Vec::new(),
            ucs: Vec::new(),
            vports: Vec::new(),
            vxs: Vec::new(),
            layouts: Vec::new(),
            dictionaries: Vec::new(),
            appids: Vec::new(),
            unparsed_types: BTreeMap::new(),
            malformed_records: 0,
            unconsumed_records: 0,
            unconsumed_types: BTreeMap::new(),
            refs: ReferenceStats::default(),
            retained_bytes: 0,
        }
    }

    /// Creates an empty database for a pre-R13 legacy drawing.
    pub(crate) fn new_legacy() -> Self {
        Self {
            version: None,
            codepage: 30,
            header: HeaderVars::default(),
            classes: Vec::new(),
            class_index: HashMap::new(),
            handle_map_entries: 0,
            used_second_header_fallback: false,
            objects: Vec::new(),
            handle_index: HashMap::new(),
            controls: BTreeMap::new(),
            blocks: Vec::new(),
            layers: Vec::new(),
            ltypes: Vec::new(),
            styles: Vec::new(),
            dimstyles: Vec::new(),
            views: Vec::new(),
            ucs: Vec::new(),
            vports: Vec::new(),
            vxs: Vec::new(),
            layouts: Vec::new(),
            dictionaries: Vec::new(),
            appids: Vec::new(),
            unparsed_types: BTreeMap::new(),
            malformed_records: 0,
            unconsumed_records: 0,
            unconsumed_types: BTreeMap::new(),
            refs: ReferenceStats::default(),
            retained_bytes: 0,
        }
    }

    /// Stores `AcDb:Classes` and builds the O(1) class-number lookup index.
    pub(crate) fn set_classes(&mut self, classes: Vec<ClassEntry>) {
        self.class_index.clear();
        self.class_index.reserve(classes.len());
        for (idx, cls) in classes.iter().enumerate() {
            self.class_index.entry(cls.number).or_insert(idx);
        }
        self.classes = classes;
    }

    /// Looks up a class definition by class number in O(1).
    pub(crate) fn class_by_number(&self, number: u16) -> Option<&ClassEntry> {
        let &idx = self.class_index.get(&number)?;
        self.classes.get(idx)
    }

    /// Returns the canonical [`ObjectKey`] for `handle`, falling back to
    /// [`ObjectKey::Handle`] if `handle` is not indexed.
    pub(crate) fn object_key(&self, handle: u64) -> ObjectKey {
        self.resolve_handle(handle)
            .map_or(ObjectKey::Handle(handle), |rec| rec.key)
    }

    /// Inserts an object record, indexing its handle and table slot, and
    /// charging actual estimated retained heap bytes against `ctx`.
    pub(crate) fn push_object(
        &mut self,
        ctx: &DecodeContext<'_>,
        record: ObjectRecord,
    ) -> Result<ObjIdx, CodecError> {
        let Some(idx) = ObjIdx::from_usize(self.objects.len()) else {
            return Err(CodecError::Malformed(
                "DWG object count exceeds u32 index range".to_owned(),
            ));
        };
        let approx_bytes = estimate_record_bytes(&record)?;
        ctx.retain_bytes(approx_bytes, "dwg object record")?;
        ctx.charge_entities(1, "dwg object record")?;
        self.retained_bytes = self
            .retained_bytes
            .checked_add(approx_bytes)
            .ok_or_else(|| CodecError::Malformed("retained byte count overflow".to_owned()))?;

        if record.handle != 0 && self.handle_index.insert(record.handle, idx).is_some() {
            self.refs.duplicate_handles =
                self.refs.duplicate_handles.checked_add(1).ok_or_else(|| {
                    CodecError::Malformed("duplicate handle count overflow".to_owned())
                })?;
        }
        match &record.payload {
            ObjectPayload::Control(_) => {
                self.controls.insert(record.handle, idx.index());
            }
            ObjectPayload::BlockHeader(_) => self.blocks.push(idx),
            ObjectPayload::Layer(_) => self.layers.push(idx),
            ObjectPayload::Ltype(_) => self.ltypes.push(idx),
            ObjectPayload::Style(_) => self.styles.push(idx),
            ObjectPayload::DimStyle(_) => self.dimstyles.push(idx),
            ObjectPayload::View(_) => self.views.push(idx),
            ObjectPayload::Ucs(_) => self.ucs.push(idx),
            ObjectPayload::Vport(_) => self.vports.push(idx),
            ObjectPayload::Vx(_) => self.vxs.push(idx),
            ObjectPayload::Layout(_) => self.layouts.push(idx),
            ObjectPayload::Dictionary(_) => self.dictionaries.push(idx),
            ObjectPayload::AppId(_) => self.appids.push(idx),
            _ => {}
        }
        self.objects.push(record);
        Ok(idx)
    }

    /// Summarizes parsed payload counts and database metadata for attributes.
    pub(crate) fn summary_stats(&self) -> (usize, usize, usize, usize, usize, usize) {
        let mut dict_vars = 0_usize;
        let mut xrecords = 0_usize;
        let mut total_unconsumed_bits = 0_usize;
        for rec in &self.objects {
            if let Some(next) = total_unconsumed_bits.checked_add(rec.unconsumed_bits) {
                total_unconsumed_bits = next;
            }
            match &rec.payload {
                ObjectPayload::DictionaryVar { .. } => {
                    if let Some(next) = dict_vars.checked_add(1) {
                        dict_vars = next;
                    }
                }
                ObjectPayload::XRecord(_) => {
                    if let Some(next) = xrecords.checked_add(1) {
                        xrecords = next;
                    }
                }
                _ => {}
            }
        }
        (
            self.controls.len(),
            self.dictionaries.len(),
            self.appids.len(),
            dict_vars,
            xrecords,
            total_unconsumed_bits,
        )
    }

    /// Resolves a 64-bit handle into its object record, if present.
    pub(crate) fn resolve_handle(&self, handle: u64) -> Option<&ObjectRecord> {
        if handle == 0 {
            return None;
        }
        let idx = *self.handle_index.get(&handle)?;
        self.objects.get(idx.index())
    }

    /// Resolves a 64-bit handle into its dense [`ObjIdx`], if present.
    pub(crate) fn resolve_index(&self, handle: u64) -> Option<ObjIdx> {
        if handle == 0 {
            return None;
        }
        self.handle_index.get(&handle).copied()
    }

    /// Resolves drawing units (`INSUNITS`, else `MEASUREMENT`, else unstated).
    pub(crate) fn resolved_units(&self) -> (DrawingUnits, Option<UnitSystem>, f64, bool) {
        DrawingUnits::resolve(self.header.insunits, self.header.measurement)
    }

    /// Resolves owner links, detects owner cycles, populates block entity lists
    /// in database order, and counts dangling handles.
    pub(crate) fn finalize_references(
        &mut self,
        ctx: &DecodeContext<'_>,
        losses: &mut Vec<LossNote>,
    ) -> Result<(), CodecError> {
        let mut dangling = 0_usize;

        let check_opt = |opt: Option<u64>, index: &HashMap<u64, ObjIdx>, cnt: &mut usize| {
            if let Some(h) = opt {
                if h != 0 && !index.contains_key(&h) {
                    if let Some(next) = cnt.checked_add(1) {
                        *cnt = next;
                    }
                }
            }
        };

        // Check header handle references.
        for h in [
            self.header.clayer,
            self.header.textstyle,
            self.header.celtype,
            self.header.cmaterial,
            self.header.dimstyle,
            self.header.block_control,
            self.header.layer_control,
            self.header.style_control,
            self.header.ltype_control,
            self.header.view_control,
            self.header.ucs_control,
            self.header.vport_control,
            self.header.appid_control,
            self.header.dimstyle_control,
            self.header.dict_named_object,
            self.header.block_record_pspace,
            self.header.block_record_mspace,
        ] {
            check_opt(h, &self.handle_index, &mut dangling);
        }

        // Resolve entmode 1 (paper space) and 2 (model space) entity owners from header block records.
        let mspace = self.header.block_record_mspace.filter(|&h| h != 0);
        let pspace = self.header.block_record_pspace.filter(|&h| h != 0);
        for rec in &mut self.objects {
            if let CommonData::Entity(ref mut ent) = rec.common {
                if ent.owner.is_none() {
                    ent.owner = match ent.entmode {
                        1 => pspace,
                        2 => mspace,
                        _ => None,
                    };
                }
            }
        }

        // Gather entity ownership into block headers and count dangling common handles.
        let mut block_children: HashMap<u64, Vec<ObjIdx>> = HashMap::new();
        for (raw_i, rec) in self.objects.iter().enumerate() {
            if let Some(owner) = rec.common.owner() {
                if owner != 0 {
                    if !self.handle_index.contains_key(&owner) {
                        if let Some(next) = dangling.checked_add(1) {
                            dangling = next;
                        }
                    } else if rec.is_entity {
                        if let Some(oi) = ObjIdx::from_usize(raw_i) {
                            block_children.entry(owner).or_default().push(oi);
                        }
                    }
                }
            }
            if let Some(layer) = rec.common.layer() {
                check_opt(Some(layer), &self.handle_index, &mut dangling);
            }
            if let Some(xdic) = rec.common.xdic() {
                check_opt(Some(xdic), &self.handle_index, &mut dangling);
            }
            for &r in rec.common.reactors() {
                check_opt(Some(r), &self.handle_index, &mut dangling);
            }
        }

        for &blk_idx in &self.blocks {
            let blk_handle = self.objects[blk_idx.index()].handle;
            if let Some(children) = block_children.remove(&blk_handle) {
                if let ObjectPayload::BlockHeader(ref mut entry) =
                    self.objects[blk_idx.index()].payload
                {
                    if entry.entities.is_empty() {
                        entry.entities = children;
                    }
                }
            }
        }

        // Count dangling references inside control tables, dictionaries, and XRECORDs.
        for rec in &self.objects {
            match &rec.payload {
                ObjectPayload::Control(tbl) => {
                    for &h in tbl.entries.iter().chain(tbl.extra_handles.iter()) {
                        check_opt(Some(h), &self.handle_index, &mut dangling);
                    }
                }
                ObjectPayload::Dictionary(dict) => {
                    for (_, h) in &dict.entries {
                        check_opt(Some(*h), &self.handle_index, &mut dangling);
                    }
                    check_opt(dict.default_handle, &self.handle_index, &mut dangling);
                }
                ObjectPayload::XRecord(xr) => {
                    for &h in &xr.objid_handles {
                        check_opt(Some(h), &self.handle_index, &mut dangling);
                    }
                }
                _ => {}
            }
        }

        // Detect cycles in owner chains using iterative coloring (0 unvisited, 1 active, 2 done).
        let n = self.objects.len();
        let mut color = ctx.alloc_filled(n, 0_u8, "dwg owner cycle color")?;
        let mut cycles = 0_usize;
        for start in 0..n {
            if color[start] != 0 {
                continue;
            }
            let mut path = Vec::new();
            let mut cur = Some(start);
            while let Some(i) = cur {
                if color[i] == 1 {
                    if let Some(next) = cycles.checked_add(1) {
                        cycles = next;
                    }
                    break;
                }
                if color[i] == 2 {
                    break;
                }
                color[i] = 1;
                path.push(i);
                cur = self.objects[i]
                    .common
                    .owner()
                    .and_then(|oh| self.handle_index.get(&oh).copied())
                    .map(ObjIdx::index);
            }
            for i in path {
                color[i] = 2;
            }
        }

        self.refs.dangling_handles = dangling;
        self.refs.owner_cycles = cycles;

        if dangling > 0 {
            losses.push(DwgLossCode::HandleDangling.note(format!(
                "{dangling} handle reference(s) do not resolve to a database object"
            )));
        }
        if cycles > 0 {
            losses.push(
                DwgLossCode::OwnerCycle
                    .note(format!("{cycles} cycle(s) detected in object owner chains")),
            );
        }
        if self.malformed_records > 0 {
            losses.push(DwgLossCode::ObjectRecordMalformed.note(format!(
                "{} object record(s) were malformed and isolated",
                self.malformed_records
            )));
        }
        if self.unconsumed_records > 0 {
            let summary = self
                .unconsumed_types
                .iter()
                .map(|(name, count)| format!("{name}:{count}"))
                .collect::<Vec<_>>()
                .join(", ");
            losses.push(DwgLossCode::ObjectRecordUnconsumed.note(format!(
                "{} object record(s) left unexpected trailing bits after parsing ({summary})",
                self.unconsumed_records
            )));
        }
        if !self.unparsed_types.is_empty() {
            for (name, count) in &self.unparsed_types {
                losses.push(DwgLossCode::ObjectTypeUnparsed.note(format!(
                    "{count} object record(s) of type {name} have no parser registered"
                )));
            }
        }
        if self.refs.duplicate_handles > 0 {
            losses.push(DwgLossCode::ContainerNoncanonical.note(format!(
                "{} duplicate object handle(s) overwrote earlier index entries",
                self.refs.duplicate_handles
            )));
        }
        Ok(())
    }
}

fn add_u64(acc: &mut u64, delta: u64) -> Result<(), CodecError> {
    *acc = acc
        .checked_add(delta)
        .ok_or_else(|| CodecError::Malformed("DWG retained byte estimate overflow".to_owned()))?;
    Ok(())
}

fn mul_u64(a: usize, b: u64) -> Result<u64, CodecError> {
    cadmpeg_core::decode::u64_from_index(a)
        .checked_mul(b)
        .ok_or_else(|| CodecError::Malformed("DWG retained byte estimate overflow".to_owned()))
}

fn estimate_record_bytes(record: &ObjectRecord) -> Result<u64, CodecError> {
    let mut bytes = 128_u64;
    // `e.preview` is charged against `ctx` in `record::frame_object_record` before allocation.
    let (eed, reactors_len) = match &record.common {
        CommonData::Entity(e) => (e.eed.as_slice(), e.reactors.len()),
        CommonData::Object(o) => (o.eed.as_slice(), o.reactors.len()),
    };
    add_u64(&mut bytes, mul_u64(reactors_len, 8)?)?;
    for chunk in eed {
        add_u64(&mut bytes, 24)?;
        add_u64(
            &mut bytes,
            cadmpeg_core::decode::u64_from_index(chunk.bytes.len()),
        )?;
    }
    match &record.payload {
        ObjectPayload::Dictionary(d) => {
            for (k, _) in &d.entries {
                add_u64(&mut bytes, 32)?;
                add_u64(&mut bytes, cadmpeg_core::decode::u64_from_index(k.len()))?;
            }
        }
        ObjectPayload::Control(c) => {
            add_u64(&mut bytes, mul_u64(c.entries.len(), 8)?)?;
            add_u64(&mut bytes, mul_u64(c.extra_handles.len(), 8)?)?;
        }
        ObjectPayload::DictionaryVar { value, .. } => {
            add_u64(
                &mut bytes,
                cadmpeg_core::decode::u64_from_index(value.len()),
            )?;
        }
        ObjectPayload::Layout(l) => {
            add_u64(&mut bytes, mul_u64(l.viewport_handles.len(), 8)?)?;
        }
        ObjectPayload::XRecord(xr) => {
            add_u64(
                &mut bytes,
                cadmpeg_core::decode::u64_from_index(xr.raw_bytes.len()),
            )?;
            add_u64(&mut bytes, mul_u64(xr.objid_handles.len(), 8)?)?;
        }
        _ => {}
    }
    Ok(bytes)
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use super::*;
    use crate::record::CommonObjectData;

    fn make_record(handle: u64, payload: ObjectPayload) -> ObjectRecord {
        ObjectRecord {
            key: ObjectKey::Handle(handle),
            handle,
            type_code: 0,
            is_entity: false,
            common: CommonData::Object(Box::new(CommonObjectData {
                handle,
                ..CommonObjectData::default()
            })),
            payload,
            unconsumed_bits: 0,
        }
    }

    #[test]
    fn routes_table_records_and_resolves_handles() {
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::default()).unwrap();

        let legacy = DwgDatabase::new_legacy();
        assert!(legacy.version.is_none());

        let mut db = DwgDatabase::new(DwgVersion::Ac1032, 30);
        assert_eq!(TypeTag::Fixed("LINE").name(), "LINE");
        assert_eq!(TypeTag::Unknown(99).name(), "UNKNOWN_99");

        let payloads = [
            ObjectPayload::BlockHeader(Box::default()),
            ObjectPayload::Layer(Box::default()),
            ObjectPayload::Ltype(Box::default()),
            ObjectPayload::Style(Box::default()),
            ObjectPayload::DimStyle(Box::default()),
            ObjectPayload::View(Box::default()),
            ObjectPayload::Ucs(Box::default()),
            ObjectPayload::Vport(Box::default()),
            ObjectPayload::Layout(Box::default()),
            ObjectPayload::Slice(Box::new(42_u32)),
        ];
        for (i, p) in payloads.into_iter().enumerate() {
            let h = u64::try_from(i + 1).unwrap();
            db.push_object(&ctx, make_record(h, p)).unwrap();
        }
        assert_eq!(db.blocks.len(), 1);
        assert_eq!(db.layers.len(), 1);
        assert_eq!(db.ltypes.len(), 1);
        assert_eq!(db.styles.len(), 1);
        assert_eq!(db.dimstyles.len(), 1);
        assert_eq!(db.views.len(), 1);
        assert_eq!(db.ucs.len(), 1);
        assert_eq!(db.vports.len(), 1);
        assert_eq!(db.layouts.len(), 1);
        assert!(db.resolve_handle(1).is_some());
        assert_eq!(db.resolve_index(1), Some(ObjIdx(0)));
        assert!(db.resolve_handle(0).is_none());
        let mut saw_slice = false;
        for rec in &db.objects {
            match &rec.payload {
                ObjectPayload::Layer(v) => assert!(v.name.is_empty()),
                ObjectPayload::Ltype(v) => assert!(v.dashes.is_empty()),
                ObjectPayload::Style(v) => assert!(v.font_file.is_empty()),
                ObjectPayload::DimStyle(v) => assert!(v.dimpost.is_none()),
                ObjectPayload::View(v) => assert_eq!(v.height, 0.0),
                ObjectPayload::Ucs(v) => assert_eq!(v.origin, [0.0, 0.0, 0.0]),
                ObjectPayload::Vport(v) => assert_eq!(v.height, 0.0),
                ObjectPayload::Layout(v) => assert_eq!(v.tab_order, 0),
                ObjectPayload::Slice(v) => {
                    assert_eq!(v.downcast_ref::<u32>().copied(), Some(42));
                    saw_slice = true;
                }
                _ => {}
            }
        }
        assert!(saw_slice);
        ctx.finish_session().unwrap();
    }
}
