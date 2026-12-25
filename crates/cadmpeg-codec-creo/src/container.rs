// SPDX-License-Identifier: Apache-2.0
//! PSB container framing and structural inspection.
//!
//! A `.prt` begins with an ASCII header block (`#UGC:2 …` through
//! `#-END_OF_UGC_HEADER`), an ASCII table of contents (`#UGC_TOC` …
//! `#END_OF_TOC_HEADER`), then a sequence of named binary sections. Earlier
//! files instead begin an ASCII `P_OBJECT` persistence record immediately after
//! the UGC header. A real body section header is `#\n#<name>\n`. The preceding
//! `#` terminator and printable name distinguish section boundaries from
//! similar bytes in feature data.
//!
//! [`scan_bytes`] reads the stream and returns a [`ContainerScan`] containing section
//! metadata, the persistence layout, namespace counts, typed structural rows,
//! native loops, units, feature identifiers, and datum planes. [`summarize`]
//! converts that scan into the codec-neutral container summary.

use cadmpeg_core::container::{CompressionMethod, ContainerRole, EntryStorage, VerbatimLabel};

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::bytes::find_from as find;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_core::ContainerEntry;
use cadmpeg_ir::unknown::part::Cause;
use cadmpeg_ir::ContainerSummary;

use crate::assembly;
use crate::curve::{
    self, BoundPrototypePcurve, CurveExpressionRecord, CurveExpressionValue, CurveParameterRecord,
    CurvePrototype, CurvePrototypeTopology, CurveTopologyRow, DepdbCurveRow,
    ExternalRelationSymbols, Fc05Circle, Fc05CylinderCapPair, FcCurveCoordinates, PcurveEndpoints,
    PrototypePcurveEndpoints, TwoChartPcurveSamples,
};
use crate::datum::{self, DatumCylinder, DatumPlaneRecord};
use crate::feature;
use crate::feature::definitions::FeatureDefinition;
use crate::feature::dimensions::ModelDimension;
use crate::feature::entity::{FeatureEntity, FeatureEntityReference, FeatureEntityTable};
use crate::feature::operations::{
    FeatureOperation, FeatureOperationState, FeatureRecipe, FeatureReferenceName,
};
use crate::feature::rows::{
    FeatureAffectedIds, FeatureChoice, FeatureChoiceField, FeatureGeometryTable,
    FeatureLoopHistoryEntry, FeatureLoopRestoreDirection, FeatureReplayAffectedIds,
    FeatureRevolutionExtent, FeatureRow,
};
use crate::layout::cmnm_model_name_record as cmnm;
use crate::legacy;
use crate::legacy::compressed::{DirectoryRow, StoredRegion};
use crate::legacy::type_code::LegacyTypeCode;
use crate::loop_array::{self, LoopArrayScan};
use crate::placement::{self, FeatureSectionTransform};
use crate::primdata::{self, PrimitiveScalarArray, PrimitiveTriangleStrip};
use crate::psb;
use crate::reference::{self, ReferenceCircle, ReferenceConic, ReferenceEllipse, ReferenceLine};
use crate::surface::{
    self, OutlinePlane, PlaneEnvelopeRecord, PlaneLocalSystem, SurfaceContourRecord,
    SurfaceParameterRecord, SurfacePrototypeRecord, SurfaceRow, TabulatedCylinderCurveReplay,
};
use crate::topology::{
    self, FaceComponent, HalfEdge, HalfEdgeVertexIncidence, Loop, TopologicalVertex,
};

/// Binary-generation UGC framing signature.
const MAGIC: &[u8] = b"#UGC:2";
/// Legacy UGC framing signature with the header-adjacent null line.
const LEGACY_MAGIC: &[u8] = b"#UGC:1";

/// End of the UGC header block.
const UGC_HEADER_END: &[u8] = b"#-END_OF_UGC_HEADER";
/// Start of the ASCII table of contents.
const TOC_START: &[u8] = b"#UGC_TOC";
/// End of the ASCII table of contents.
const TOC_END: &[u8] = b"#END_OF_TOC_HEADER";
/// Start of the legacy ASCII persistence object.
const LEGACY_OBJECT_START: &[u8] = b"#P_OBJECT ";
/// End of the legacy ASCII persistence object.
const LEGACY_OBJECT_END: &[u8] = b"#END_OF_P_OBJECT";
/// Banner following a complete legacy ASCII persistence object.
const LEGACY_BANNER_START: &[u8] = b"#Pro/ENGINEER";
/// JPEG SOI magic, marking the `THMB_IMG_MAIN` preview payload (never geometry).
pub(crate) const JPEG_MAGIC: &[u8] = &[0xff, 0xd8, 0xff];
/// Unix `compress` payload prefix.
pub(crate) const UNIX_COMPRESS_MAGIC: &[u8] = &crate::layout::unix_compress_header::MAGIC_VALUE;

/// ASCII names that appear in the header/TOC framing and look like section
/// headers but are structural markers, not body sections ([spec §2.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)).
const FRAMING_NAMES: &[&str] = &[
    "-END_OF_UGC_HEADER",
    "END_OF_P_OBJECT",
    "END_OF_UGC",
    "UGC_TOC",
    "END_OF_TOC_HEADER",
    "NEXT_TOC_ENTRY",
];

/// The visible-geometry section name whose `srf_array`/`crv_array` counts drive
/// the inspect census.
const VISIBGEOM: &str = "VisibGeom";
/// Named active-unit selector. Unit-definition tables can contain inactive
/// systems, so this selector, rather than another unit-name string, is
/// authoritative.
const PRINCIPAL_UNIT_ID: &[u8] = b"_principal_sys_units_id\0";
const EPS_UNIT_SCALE_AGREEMENT: f64 = 1.0e-12;
const EPS_UNIT_HEAP_NAME_SCALE: f64 = 1.0e-9;

/// The persistence layout families ([spec §1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)). Dispatched structurally, not per-file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Layout {
    /// Dense PSB rows in `VisibGeom` (~40+ sections; `ND:` name decoration).
    Nd,
    /// Sparse PSB views plus a persistence database (`DEPDB_DATA`, ~12 sections).
    Depdb,
    /// ASCII `P_OBJECT` persistence used before the ND and DEPDB byte grammars.
    LegacyAscii(Box<LegacyAsciiFraming>),
    /// No verified layout matched, with the failed discriminant retained.
    Unknown(UnknownLayout),
}

/// Why no verified Creo persistence layout matched.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnknownLayout {
    /// `DEPDB_DATA` was present but did not start with its required root record.
    DepdbRootMissing,
    /// No DEPDB root, ND decoration, or complete legacy object was present.
    NoDiscriminant,
}

/// Header metadata from a complete legacy ASCII `P_OBJECT` frame.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyAsciiFraming {
    /// Decimal persistence-schema token following `#P_OBJECT`.
    pub(crate) schema: String,
    /// Product release token in a `Version` or `Release` banner form.
    pub(crate) product_release: Option<String>,
    /// Byte offset of the `#Pro/ENGINEER` banner and legacy TOC offset base.
    banner_offset: usize,
    /// Byte offset of the header-adjacent `#P_OBJECT` line.
    object_offset: usize,
    /// Structurally resolved attribute declarations and value rows.
    pub(crate) persistence: legacy::Persistence,
}

impl Layout {
    pub(crate) fn legacy_ascii(&self) -> Option<&LegacyAsciiFraming> {
        match self {
            Self::LegacyAscii(framing) => Some(framing),
            Self::Nd | Self::Depdb | Self::Unknown(_) => None,
        }
    }

    /// A short, stable token for human reports.
    pub(crate) fn token(&self) -> &'static str {
        match self {
            Layout::Nd => "ND",
            Layout::Depdb => "DEPDB",
            Layout::LegacyAscii(_) => "LEGACY_ASCII",
            Layout::Unknown(_) => "unknown",
        }
    }
}

/// One enumerated binary section.
///
/// The extent is a fact of the type. [`Section::scan`] is the only constructor
/// and returns a section/payload pair only when `offset..end` is a region of the file the
/// scan read, so no reader re-derives the sum and none of them can overflow.
///
/// `offset` and `length` are private, so a struct literal outside this module
/// and its descendants does not compile and there is no spelling of a section
/// whose extent the file does not hold.
#[derive(Debug, Clone)]
pub(crate) struct Section {
    /// Raw name as it appeared in the header, when decorated.
    pub(crate) raw_name: String,
    /// Byte offset of the section header within the file.
    offset: usize,
    /// Payload length in bytes (header to the next section, or EOF).
    length: usize,
    /// Expanded payload length from the TOC, excluding the section header.
    expanded_length: Option<usize>,
    /// The compressed region of the stored file whose expansion the section
    /// is, in a legacy file with a compressed body.
    stored: Option<StoredRegion>,
}

/// One declared section together with the bytes it was admitted against.
///
/// [`Section::scan`] is the only constructor. It admits `offset..end` against
/// the file the scan is reading and keeps that region, so every reader inside
/// the scan reads the section's bytes with no second bound and no `Option`.
/// The scan's readers hold this type; [`FramingScan`] stores the owned
/// [`Section`] once the `Cow` takes the bytes.
#[derive(Debug, Clone)]
pub(crate) struct ScannedSection<'a> {
    /// The declared section.
    pub(crate) section: Section,
    /// The section's payload bytes in the file the scan read it from.
    region: &'a [u8],
    scalars: std::sync::OnceLock<crate::scalar::ScalarCache>,
}

impl ScannedSection<'_> {
    fn scalars(&self) -> &crate::scalar::ScalarCache {
        self.scalars
            .get_or_init(|| crate::scalar::ScalarCache::from_section_checked(self.region))
    }
}

impl Section {
    /// The section whose payload is `data[offset..end]`, with those bytes, or
    /// `None` when that is not a region of `data`: an end before the offset, or
    /// past the last byte of the file.
    pub(crate) fn scan(
        raw_name: String,
        offset: usize,
        end: usize,
        expanded_length: Option<usize>,
        data: &[u8],
    ) -> Option<ScannedSection<'_>> {
        let region = data.get(offset..end)?;
        Some(ScannedSection {
            section: Self {
                raw_name,
                offset,
                length: region.len(),
                expanded_length,
                stored: None,
            },
            region,
            scalars: std::sync::OnceLock::new(),
        })
    }

    /// Byte offset of the section header within the file.
    pub(crate) fn offset(&self) -> usize {
        self.offset
    }

    /// Payload length in bytes.
    pub(crate) fn length(&self) -> usize {
        self.length
    }

    /// Byte offset one past the section's last byte.
    ///
    /// Plain `+`: [`Section::scan`] admitted the sum, so it is a byte offset of
    /// the file the scan read.
    pub(crate) fn end(&self) -> usize {
        self.offset + self.length
    }

    /// Whether `offset` is a byte of the section: at or after its offset and
    /// before its end. This is the one range predicate over a section.
    pub(crate) fn contains(&self, offset: usize) -> bool {
        (self.offset()..self.end()).contains(&offset)
    }

    /// Normalized section name.
    pub(crate) fn name(&self) -> &str {
        normalize_name(&self.raw_name)
    }

    /// Payload role derived from the section name.
    pub(crate) fn role(&self) -> SectionRole {
        classify(self.name())
    }
}

/// The five payload roles admitted by a Creo section.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SectionRole {
    PsbGeometry,
    ModelData,
    Thumbnail,
    Metadata,
    Opaque,
}

impl From<SectionRole> for ContainerRole {
    fn from(role: SectionRole) -> Self {
        match role {
            SectionRole::PsbGeometry => Self::PsbGeometry,
            SectionRole::ModelData => Self::ModelData,
            SectionRole::Thumbnail => Self::Thumbnail,
            SectionRole::Metadata => Self::Metadata,
            SectionRole::Opaque => Self::Opaque,
        }
    }
}

/// A section payload decoded from Unix `compress` framing.
#[derive(Debug, Clone)]
pub(crate) struct ExpandedSection {
    /// Normalized owning section name.
    pub(crate) name: String,
    /// Offset of the compressed payload in the source file.
    pub(crate) source_offset: usize,
    /// Number of compressed source bytes.
    pub(crate) compressed_length: usize,
    /// Complete expanded PSB payload.
    pub(crate) data: Vec<u8>,
}

/// One owned scalar heap from an expanded model or unit section.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelDoubleXarTable {
    /// Normalized owning section name.
    pub(crate) section_name: String,
    /// Source-file offset of the compressed section payload.
    pub(crate) section_source_offset: usize,
    /// Offset of the table label in the expanded section.
    pub(crate) expanded_offset: usize,
    /// First physical scalar byte in the expanded section.
    pub(crate) body_offset: usize,
    pub(crate) logical_count: usize,
    pub(crate) entries: Vec<crate::double_xar::DoubleXarSlot>,
}

/// The byte-backed count headers read from the visible-geometry section.
#[derive(Debug, Clone, Default)]
pub(crate) struct GeomCensus {
    /// `srf_array\0 f8 <count>` surface-namespace count, when present.
    pub(crate) srf_array_count: Option<u32>,
    /// `crv_array\0 [f3] f8 <count>` curve-namespace count, when present.
    pub(crate) crv_array_count: Option<u32>,
}

/// Configuration family-table pointer carried by `FamilyInf`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FamilyTablePointer {
    /// Explicit `e1` null pointer.
    Null,
    /// Canonical `f7` entity reference to a driver table.
    Entity(u32),
}

/// Typed `drv_tbl_ptr` field from `FamilyInf`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FamilyTableRecord {
    /// Null or referenced driver table.
    pub(crate) pointer: FamilyTablePointer,
    /// Byte offset of the pointer value.
    pub(crate) offset: usize,
}

/// Structural data read from one `.prt` file. Decoded products are grouped
/// into per-domain sub-structs so each consumer names the domain it reads.
/// `ContainerScan` is never serialized; grouping and field naming are internal
/// and do not affect IR or JSON output.
pub(crate) struct ContainerScan<'a> {
    /// Container framing: raw bytes, header, TOC-enumerated sections, and
    /// model-level diagnostics.
    pub(crate) framing: FramingScan<'a>,
    /// Named scalar and triangle-strip products from expanded primitive data.
    pub(crate) primitives: PrimitiveScan,
    /// Model-space reference entities decoded from `MdlRefInfo`.
    pub(crate) references: ReferenceScan,
    /// The component records of an assembly, when the file holds them.
    pub(crate) assembly: Option<assembly::Components>,
    /// Typed surface rows, parameter bodies, and prototypes across the model,
    /// non-visible, and cross-section namespaces.
    pub(crate) surfaces: SurfaceScan,
    /// Plane support frames, envelopes, placed planes, and datum planes.
    pub(crate) planes: PlaneScan,
    /// Curve prototypes, parameter bodies, pcurves, and native curve rows.
    pub(crate) curves: CurveScan,
    /// Native half-edge adjacency graph resolved from curve topology rows.
    pub(crate) topology: TopologyScan,
    /// Native `lo_array` frame headers and complete positional roster rows.
    pub(crate) loop_arrays: LoopArrayScan,
    /// Feature rows, definitions, operations, and the implicit entity graph.
    pub(crate) features: FeatureScan,
    /// Plane candidates derived from the other fields.
    pub(crate) plane_candidates: crate::decode::analytic::planes::PlaneCandidateMemo,
}

/// Native model name and its source position.
#[derive(Clone)]
pub(crate) struct ModelName {
    pub(crate) name: String,
    pub(crate) offset: usize,
}

/// A failed expansion with its admitted source-section identity, diagnosis,
/// and give-up cause: a ceiling or allowance leaves the section undecoded,
/// and LZW framing that does not expand leaves it unreadable.
pub(crate) struct SectionExpansionLoss {
    pub(crate) section_offset: usize,
    pub(crate) message: String,
    pub(crate) cause: Cause,
}

/// Container framing: raw bytes, header, sections, and model-level diagnostics.
pub(crate) struct FramingScan<'a> {
    /// Complete source bytes.
    pub(crate) data: Cow<'a, [u8]>,
    /// The magic/version header line, ASCII, trimmed.
    pub(crate) version_line: String,
    /// Native root model name from a binary `model_name` field or `CMNM`.
    pub(crate) model_name: Option<ModelName>,
    /// Common name from a unique `CMNM` header record.
    pub(crate) common_name: Option<ModelName>,
    /// Enumerated sections in file order.
    pub(crate) sections: Vec<Section>,
    /// Successfully expanded Unix-compress section payloads.
    pub(crate) expanded_sections: Vec<ExpandedSection>,
    /// Bounded compressed sections whose payload could not be expanded.
    pub(crate) expansion_losses: Vec<SectionExpansionLoss>,
    /// Local work-cap skips recorded while framing and decoding plane support
    /// frames.
    pub(crate) local_work_cap_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    /// Readable physical sections whose labels do not establish a visible-geometry owner.
    pub(crate) unowned_physical_geometry: BTreeSet<usize>,
    /// Identified layout family.
    pub(crate) layout: Layout,
    /// Visible-geometry namespace census, when a `VisibGeom` section was found.
    pub(crate) census: GeomCensus,
    /// Active Creo principal coordinate unit system, when its selector is
    /// present and unambiguous.
    pub(crate) principal_unit: Option<legacy::PrincipalUnitSystem>,
    /// Conflicting length name and heap scale in an expanded `UnitSystemDef_L03`
    /// section, when both are present and disagree beyond tolerance.
    pub(crate) unit_heap_conflict: Option<UnitHeapConflict>,
    /// Configuration driver-table pointer from `FamilyInf`.
    pub(crate) family_table: Option<FamilyTableRecord>,
    /// Complete legacy ASCII family-table root and ordered rows, when joined.
    pub(crate) legacy_family_table: Option<crate::legacy_family::FamilyTable>,
    /// The model's general tolerance record, or why it does not read.
    pub(crate) general_tolerance: Option<Result<crate::general_tolerance::Record, &'static str>>,
    /// Declared `Geomlists.n_bodies` cardinality, when present.
    pub(crate) declared_body_count: Option<u32>,
    /// `Geomlists.first_quilt_ptr`: zero denotes the single-quilt form;
    /// nonzero is a multi-quilt discriminator rather than a body count.
    pub(crate) first_quilt_ptr: Option<u32>,
}

/// Conflicting length unit readings inside one expanded `UnitSystemDef_L03`
/// section: the `string_xar` name after `Offset` maps to `name_mm`
/// millimetres per unit while the first heap scalar states `scale_metres`
/// metres per unit.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct UnitHeapConflict {
    pub(crate) name: String,
    pub(crate) name_mm: f64,
    pub(crate) scale_metres: f64,
}

impl UnitHeapConflict {
    pub(crate) fn disagreement(&self) -> String {
        format!(
            "the UnitSystemDef_L03 length name `{}` states {} mm per unit while its stored scale is {} m ({} mm per unit)",
            self.name,
            self.name_mm,
            self.scale_metres,
            self.scale_metres * 1000.0
        )
    }
}

/// Named products from expanded primitive-data sections.
pub(crate) struct PrimitiveScan {
    /// Counted model-level scalar dictionaries from expanded sections.
    pub(crate) double_xar_tables: Vec<ModelDoubleXarTable>,
    /// Complete named model-space scalar arrays from expanded primitive data.
    pub(crate) scalar_arrays: Vec<PrimitiveScalarArray>,
    /// Complete named position-only triangle strips from expanded primitive data.
    pub(crate) triangle_strips: Vec<PrimitiveTriangleStrip>,
    /// Triangle-strip records whose complete position or normal representations disagree.
    pub(crate) conflicting_triangle_strip_representation_count: usize,
}

/// Model-space reference entities decoded from `MdlRefInfo`.
pub(crate) struct ReferenceScan {
    pub(crate) unresolved_conic_sections: BTreeSet<usize>,
    /// Complete model-space line entities from `MdlRefInfo`.
    pub(crate) lines: Vec<ReferenceLine>,
    /// Complete model-Z circular entities from `MdlRefInfo` rows.
    pub(crate) circles: Vec<ReferenceCircle>,
    /// Named conic entities from `MdlRefInfo` with complete defining fields.
    pub(crate) conics: Vec<ReferenceConic>,
    /// Conic records whose complete fields independently define an ellipse.
    pub(crate) ellipses: Vec<ReferenceEllipse>,
}

/// Typed surface rows, parameter bodies, and prototypes.
pub(crate) struct SurfaceScan {
    pub(crate) withheld_cone_origin_surface_ids: BTreeSet<u32>,
    pub(crate) withheld_cone_origin_curve_ids: BTreeSet<u32>,
    /// Visible surface identities whose cap chart was explicitly withheld.
    pub(crate) withheld_cap_surface_ids: BTreeSet<u32>,
    /// Visible curve identities whose cap chart was explicitly withheld.
    pub(crate) withheld_cap_curve_ids: BTreeSet<u32>,
    /// Typed fixed-prefix surface rows from the selected material model
    /// geometry namespace. Parameter bodies are decoded separately.
    pub(crate) rows: Vec<SurfaceRow>,
    /// Typed fixed-prefix rows from the separate invisible and construction
    /// surface namespace.
    pub(crate) nonvisible_rows: Vec<SurfaceRow>,
    /// Owners named by the rows of complete counted frames in the selected
    /// material model geometry namespace.
    pub(crate) row_owners: Vec<crate::surface::owners::SurfaceRowOwner>,
    /// Visible surface rows reachable from the `qlt_array` quilt roots.
    pub(crate) quilt_geometry_ids: BTreeSet<u32>,
    /// Typed fixed-prefix surface rows from the DEPDB cross-section geometry
    /// namespace. These are kept separate from model-face surface rows.
    pub(crate) cross_section_rows: Vec<SurfaceRow>,
    /// Bounded scalar parameter bodies from positional surface rows.
    pub(crate) parameters: Vec<SurfaceParameterRecord>,
    /// Bounded scalar parameter bodies from the separate invisible and
    /// construction surface namespace.
    pub(crate) nonvisible_parameters: Vec<SurfaceParameterRecord>,
    /// Bounded scalar parameter bodies from DEPDB cross-section surface rows.
    pub(crate) cross_section_parameters: Vec<SurfaceParameterRecord>,
    /// Complete positional contour-chain entries from the selected material
    /// model geometry namespace.
    pub(crate) contours: Vec<SurfaceContourRecord>,
    /// Complete positional contour-chain entries from the separate invisible
    /// and construction surface namespace.
    pub(crate) nonvisible_contours: Vec<SurfaceContourRecord>,
    /// Complete positional contour-chain entries from DEPDB cross-section
    /// geometry.
    pub(crate) cross_section_contours: Vec<SurfaceContourRecord>,
    /// Count of labeled known-family prototypes plus unlabeled `geom_type` records.
    pub(crate) prototype_count: usize,
    /// Bounded named `srf_prim_ptr(<kind>)` parameter records.
    pub(crate) prototype_records: Vec<SurfacePrototypeRecord>,
    /// Bounded named surface-prototype records from the separate invisible
    /// and construction geometry namespace.
    pub(crate) nonvisible_prototype_records: Vec<SurfacePrototypeRecord>,
    /// Named prototype fields whose bounded scalar body the decoder refused,
    /// each stating its record, field, declared slot count and the slot and
    /// byte it refused at. The field bytes are retained opaque.
    pub(crate) prototype_field_refusals: Vec<String>,
    /// The same, for the separate invisible and construction geometry
    /// namespace.
    pub(crate) nonvisible_prototype_field_refusals: Vec<String>,
    /// Complete analytic carriers from legacy visible surface prototypes.
    pub(crate) legacy_carriers: Vec<crate::legacy_geometry::LegacySurfaceCarrier>,
    /// The pcurve parameter sign of each face of `legacy_carriers`.
    pub(crate) legacy_chart_signs: crate::legacy_geometry::LegacyChartSigns,
}

impl SurfaceScan {
    /// Whether a cap or cone-origin rule withheld this curve's chart paths.
    pub(crate) fn withholds_curve_charts(&self, curve_id: u32) -> bool {
        self.withheld_cap_curve_ids.contains(&curve_id)
            || self.withheld_cone_origin_curve_ids.contains(&curve_id)
    }
}

/// Plane support frames, envelopes, placed planes, and datum planes.
pub(crate) struct PlaneScan {
    pub(crate) datum_boundary_planes: Vec<crate::datum::boundary_planes::BoundaryPlane>,
    /// Inherited support frames following positional plane envelopes.
    pub(crate) local_systems: Vec<PlaneLocalSystem>,
    /// Plane support frames from the DEPDB cross-section namespace.
    pub(crate) cross_section_local_systems: Vec<PlaneLocalSystem>,
    /// Plane-specific standard and compact positional envelopes.
    pub(crate) envelopes: Vec<PlaneEnvelopeRecord>,
    /// Plane envelopes retained in the nonvisible surface namespace.
    pub(crate) nonvisible_envelopes: Vec<PlaneEnvelopeRecord>,
    /// Plane envelopes from the DEPDB cross-section namespace.
    pub(crate) cross_section_envelopes: Vec<PlaneEnvelopeRecord>,
    /// Axis-aligned placed planes derived from unambiguous outline corners.
    pub(crate) outlines: Vec<OutlinePlane>,
    /// Axis-aligned planes from marker-bound six-scalar positional frames.
    pub(crate) positional_frames: Vec<OutlinePlane>,
    /// Placed planes derived inside the DEPDB cross-section namespace.
    pub(crate) cross_section_outlines: Vec<OutlinePlane>,
    /// Model-space standard datum planes decoded from `ActDatums` outlines.
    pub(crate) datums: Vec<DatumPlaneRecord>,
    /// Complete model-space cylinder carriers decoded from active-datum
    /// surface rows.
    pub(crate) datum_cylinders: Vec<DatumCylinder>,
}

/// Curve prototypes, parameter bodies, pcurves, and native curve rows.
pub(crate) struct CurveScan {
    /// Cubic curve replay records bound to following tabulated-cylinder rows.
    pub(crate) tabulated_cylinder_replays: Vec<TabulatedCylinderCurveReplay>,
    /// Labeled curve prototypes from geometry sections. The curve body and
    /// its analytic interpretation are decoded separately.
    pub(crate) prototypes: Vec<CurvePrototype>,
    /// Labeled curve prototypes from the separate invisible and construction
    /// geometry namespace.
    pub(crate) nonvisible_prototypes: Vec<CurvePrototype>,
    /// Labeled first curve rows from DEPDB cross-section namespaces.
    pub(crate) cross_section_prototypes: Vec<CurvePrototype>,
    /// Source programs from curve-from-equation entity records.
    pub(crate) expressions: Vec<CurveExpressionRecord>,
    /// Bounded analytic parameter bodies from positional curve rows.
    pub(crate) parameters: Vec<CurveParameterRecord>,
    /// Bounded curve parameter bodies from the separate invisible and
    /// construction geometry namespace.
    pub(crate) nonvisible_parameters: Vec<CurveParameterRecord>,
    /// Complete eight-slot pcurve endpoints in both adjacent face frames.
    pub(crate) pcurves: Vec<PcurveEndpoints>,
    /// Ordered, pointwise-corresponding samples in both incident-face charts.
    pub(crate) two_chart_pcurves: Vec<TwoChartPcurveSamples>,
    pub(crate) angular_two_chart_curve_ids: BTreeSet<u32>,
    /// Angular-selected frames whose legacy production decodes the same slots,
    /// retained so one-sided legacy endpoint evidence can still be used when
    /// angular chart admission fails on legacy corpus geometry.
    pub(crate) legacy_compatible_angular_curve_ids: BTreeSet<u32>,
    pub(crate) ambiguous_two_chart_curve_ids: BTreeSet<u32>,
    /// Ordered world-coordinate lanes from FC-prefixed dense curve rows.
    pub(crate) fc_coordinates: Vec<FcCurveCoordinates>,
    /// FC05 records whose decoded points prove an exact circle.
    pub(crate) fc05_circles: Vec<Fc05Circle>,
    /// Cylinder cap groups joined through typed curve-face topology. Their
    /// model-space feature frame remains required before IR transfer.
    pub(crate) fc05_cylinder_cap_pairs: Vec<Fc05CylinderCapPair>,
    /// Complete pcurve UV endpoints from labeled curve prototypes.
    pub(crate) prototype_pcurves: Vec<PrototypePcurveEndpoints>,
    /// Labeled face and next-edge references from curve prototypes.
    pub(crate) prototype_topology: Vec<CurvePrototypeTopology>,
    /// Prototype pcurve endpoints bound to their adjacent face identifiers.
    pub(crate) bound_prototype_pcurves: Vec<BoundPrototypePcurve>,
    /// Curve rows with an unambiguous canonical four-reference topology
    /// suffix. These rows define the native half-edge adjacency graph.
    pub(crate) topology_rows: Vec<CurveTopologyRow>,
    /// Curve rows from the separate invisible and construction geometry
    /// namespace. These rows do not participate in model topology.
    pub(crate) nonvisible_topology_rows: Vec<CurveTopologyRow>,
    /// Non-visible curve rows joined as same-face successor targets of the
    /// visible topology graph.
    pub(crate) scoped_nonvisible_topology_rows: Vec<CurveTopologyRow>,
    /// Complete one-sided curve rows from the DEPDB cross-section namespace.
    pub(crate) cross_section_rows: Vec<DepdbCurveRow>,
}

impl CurveScan {
    /// Model topology rows, including the scoped non-visible successor rows.
    pub(crate) fn joined_topology_rows(&self) -> impl Iterator<Item = &CurveTopologyRow> {
        self.topology_rows
            .iter()
            .chain(&self.scoped_nonvisible_topology_rows)
    }

    /// Whether `curve_id` names only a scoped non-visible topology row.
    pub(crate) fn is_nonvisible_curve(&self, curve_id: u32) -> bool {
        self.scoped_nonvisible_topology_rows
            .iter()
            .any(|row| row.id == curve_id)
            && !self.topology_rows.iter().any(|row| row.id == curve_id)
    }

    /// The curve identity namespace and section name of `curve_id`.
    pub(crate) fn curve_namespace(
        &self,
        curve_id: u32,
    ) -> (&'static cadmpeg_ir::ids::IdentityNamespace, &'static str) {
        const VISIBLE: &cadmpeg_ir::ids::IdentityNamespace = &crate::identity::VISIBGEOM_CURVE;
        const NONVISIBLE: &cadmpeg_ir::ids::IdentityNamespace = &crate::identity::NOVISGEOM_CURVE;
        if self.is_nonvisible_curve(curve_id) {
            (NONVISIBLE, "NovisGeom")
        } else {
            (VISIBLE, "VisibGeom")
        }
    }

    /// The edge identity namespace of `curve_id`.
    pub(crate) fn edge_namespace(
        &self,
        curve_id: u32,
    ) -> &'static cadmpeg_ir::ids::IdentityNamespace {
        const VISIBLE: &cadmpeg_ir::ids::IdentityNamespace = &crate::identity::VISIBGEOM_EDGE;
        const NONVISIBLE: &cadmpeg_ir::ids::IdentityNamespace = &crate::identity::NOVISGEOM_EDGE;
        if self.is_nonvisible_curve(curve_id) {
            NONVISIBLE
        } else {
            VISIBLE
        }
    }

    /// Whether the file stores samples between the endpoints of `curve_id`. The
    /// chord between the endpoints of such a path is not the path.
    pub(crate) fn stores_interior_samples(&self, curve_id: u32) -> bool {
        self.two_chart_pcurves
            .iter()
            .any(|path| path.curve_id == curve_id && path.samples.len() > 2)
    }

    pub(crate) fn legacy_two_chart_paths(&self) -> impl Iterator<Item = &TwoChartPcurveSamples> {
        self.two_chart_pcurves
            .iter()
            .filter(|path| !self.angular_two_chart_curve_ids.contains(&path.curve_id))
    }
}

/// Native half-edge adjacency graph resolved from curve topology rows.
pub(crate) struct TopologyScan {
    /// Resolved native half-edges and closed loops built from curve rows.
    pub(crate) half_edges: Vec<HalfEdge>,
    /// Closed rings of half-edges, one per resolved face loop.
    pub(crate) loops: Vec<Loop>,
    /// Connected components of non-null face references in native curve
    /// topology. These are not emitted IR shells.
    pub(crate) face_components: Vec<FaceComponent>,
    /// Topological vertex identities derived from half-edge orbits.
    pub(crate) vertices: Vec<TopologicalVertex>,
    /// Start/end vertex binding for each decoded half-edge.
    pub(crate) half_edge_vertex_incidence: Vec<HalfEdgeVertexIncidence>,
    /// The seed half-edge of every orbit past the one-based `u32` vertex
    /// identifier space. Each names an orbit that states no topological
    /// vertex, so its half-edges carry no incidence.
    pub(crate) unstatable_vertex_orbits: Vec<crate::topology::HalfEdgeId>,
}

/// Feature rows, definitions, operations, and the implicit entity graph.
pub(crate) struct FeatureScan {
    /// Feature IDs that own decoded geometry rows.
    pub(crate) ids: Vec<u32>,
    /// Byte-bounded `AllFeatur` rows for known geometry-owning features.
    pub(crate) rows: Vec<FeatureRow>,
    /// Short-form radius candidates from bounded class-913 round replays.
    pub(crate) round_replay_scalars: Vec<crate::feature::rows::FeatureRoundReplayScalar>,
    /// Section-bounded procedural recipe rows synthesized from `DEPDB_DATA`.
    pub(crate) depdb_recipe_rows: Vec<FeatureRow>,
    /// Labeled procedural-choice spans inside decoded feature rows.
    pub(crate) choices: Vec<FeatureChoice>,
    /// Named fields and typed wrappers inside procedural-choice spans.
    pub(crate) choice_fields: Vec<FeatureChoiceField>,
    /// Generated-geometry namespace headers owned by decoded features.
    pub(crate) geometry_tables: Vec<FeatureGeometryTable>,
    /// Ordered feature-local loop identities from complete `lo_hist` rosters.
    pub(crate) loop_history_entries: Vec<FeatureLoopHistoryEntry>,
    /// Complete named affected-ID arrays owned by decoded features.
    pub(crate) affected_ids: Vec<FeatureAffectedIds>,
    /// Affected-ID runs from unlabeled positional replay feature rows.
    pub(crate) replay_affected_ids: Vec<FeatureReplayAffectedIds>,
    /// Affected geometry, edge, and quilt arrays from class-946 replay rows.
    pub(crate) surface_merge_replay_affected_ids:
        Vec<crate::feature::rows::FeatureSurfaceMergeAffectedIds>,
    /// Named compact direction values from loop-restoration records.
    pub(crate) loop_restore_directions: Vec<FeatureLoopRestoreDirection>,
    /// Resolved angular termination from rotational feature rows.
    pub(crate) revolution_extents: Vec<FeatureRevolutionExtent>,
    /// Byte-bounded `FeatDefs` records and definition-space parameter frames.
    pub(crate) definitions: Vec<FeatureDefinition>,
    /// Section-to-model frames resolved from perpendicular active datums.
    pub(crate) section_transforms: Vec<FeatureSectionTransform>,
    /// Every stored feature-operation state from `MdlStatus` and `DEPDB_DATA`, in byte order.
    pub(crate) operation_states: Vec<FeatureOperationState>,
    /// Unambiguous or consensus feature-operation projection for each identifier.
    pub(crate) operations: Vec<FeatureOperation>,
    /// Feature names joined to model feature identifiers by reference data.
    pub(crate) reference_names: Vec<FeatureReferenceName>,
    /// Named records in the implicit `AllFeatur` walker-order entity table.
    pub(crate) entities: Vec<FeatureEntity>,
    /// Canonical `f7` references between implicit `AllFeatur` entities.
    pub(crate) entity_references: Vec<FeatureEntityReference>,
    /// Mixed generated-entity tables from `AllFeatur`, with owner bindings
    /// retained only where their containing feature row is byte-bounded.
    pub(crate) entity_tables: Vec<FeatureEntityTable>,
    /// Legacy ASCII round features joined to their dimensions and result edges.
    pub(crate) legacy_rounds: Vec<crate::legacy_feature::LegacyRoundFeature>,
    /// Dimension elements of the binary `FullMData` and `BasFullData` `dim_array`.
    pub(crate) dimensions: Vec<ModelDimension>,
}

/// Whether a byte prefix is a Creo PSB `.prt`: `#UGC:1` and `#UGC:2` are
/// container signature ([spec §2.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)). Detection is magic-based, never
/// extension-based, because `.prt` is shared with Siemens NX ([spec §1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)).
pub(crate) fn looks_like_creo(prefix: &[u8]) -> bool {
    prefix.starts_with(MAGIC) || prefix.starts_with(LEGACY_MAGIC)
}

fn line_at(data: &[u8], start: usize) -> String {
    let end = find(data, b"\n", start).unwrap_or(data.len());
    let bytes = &data[start..end];
    let mut line = String::from_utf8_lossy(bytes).into_owned();
    let leading = line.len() - line.trim_start().len();
    let trimmed_len = line.trim().len();
    line.drain(..leading);
    line.truncate(trimmed_len);
    line
}

/// Normalize a decorated section name to its base ([spec §2.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)): strip a
/// `ModelView#N` suffix and an `ND:0:<Name>:N` decoration.
fn normalize_name(raw: &str) -> &str {
    let base = raw.split('#').next().unwrap_or(raw);
    base.strip_prefix("ND:")
        .and_then(|rest| rest.split(':').nth(1))
        .unwrap_or(base)
}

/// Classify a normalized section name by what it carries ([spec §2.2](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#12-section-map)).
fn classify(name: &str) -> SectionRole {
    match name {
        "VisibGeom" | "NovisGeom" | "ActDatums" => SectionRole::PsbGeometry,
        "AllFeatur" | "FeatDefs" | "FeatDefsIndex" | "FeatDefsDtm" | "Geomlists" | "GeomDepen"
        | "Model_L05_PX" | "Model_L05P" | "BasicData" | "BasBasData" | "BasFullData"
        | "FullMData" => SectionRole::ModelData,
        "THMB_IMG_MAIN" => SectionRole::Thumbnail,
        "NeuPrtSld" | "NeuAsmSld" | "SolidPersistTable" | "SolidPrimdata" | "DEPDB_DATA"
        | "UnitSystemDef_L03" | "PDMTrail_L03" | "ActEntity" | "MdlStatus" | "MdlRefInfo"
        | "DispCntrl" | "ColorSchemeInfo" | "LargeText" | "BasicText" | "IdsGenInfoDb" => {
            SectionRole::Metadata
        }
        _ => SectionRole::Opaque,
    }
}

/// Enumerate binary sections from `body_start` to EOF by the `\n#<name>\n`
/// header rule ([spec §2.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)). A candidate header is accepted only when its name is
/// a printable run and is not one of the header/TOC framing markers.
fn scan_sections(data: &[u8], body_start: usize) -> Result<Vec<ScannedSection<'_>>, CodecError> {
    // Collect header hits as (offset_of_section_hash, raw_name).
    let mut hits: Vec<(usize, String)> = Vec::new();
    let mut directory_names: Option<(usize, BTreeSet<&[u8]>)> = None;
    let mut i = body_start;
    if let Some(preceding_byte) = body_start.checked_sub(1) {
        i = preceding_byte;
    }
    while i + 1 < data.len() {
        let toc_delimited = data[i] == 0xf1 && data[i + 1] == b'#';
        if !toc_delimited && (data[i] != b'\n' || data[i + 1] != b'#') {
            i += 1;
            continue;
        }
        let hash_off = i + 1; // offset of the section-header '#'
        let name_start = i + 2;
        let Some(nl) = find(data, b"\n", name_start) else {
            break;
        };
        let name_bytes = &data[name_start..nl];
        i = nl; // continue scanning after this line regardless of acceptance
                // A real section name is a printable run with at least one alphanumeric
                // character; this rejects TOC/EOF padding lines made only of `#`.
        if !name_bytes.iter().all(|&b| is_name_byte(b))
            || name_bytes.len() < 2
            || !name_bytes.iter().any(u8::is_ascii_alphanumeric)
        {
            continue;
        }
        let name = std::str::from_utf8(name_bytes)
            .map_err(|_| CodecError::malformed("non-ASCII Creo section name"))?;
        if FRAMING_NAMES.contains(&name) {
            continue;
        }
        if toc_delimited {
            let directory_end = hits.first().map_or(body_start, |(offset, _)| *offset);
            let Some(directory) = data.get(..directory_end) else {
                return Err(CodecError::malformed(format!(
                    "creo section `{name}` is TOC-delimited and its directory window ends at \
                 {directory_end}, past the file length {}",
                    data.len(),
                )));
            };
            if directory_names
                .as_ref()
                .is_none_or(|(end, _)| *end != directory_end)
            {
                directory_names = Some((directory_end, toc_listed_names(directory)));
            }
            if !directory_names
                .as_ref()
                .is_some_and(|(_, names)| names.contains(name_bytes))
            {
                continue;
            }
        }
        let raw = name.to_owned();
        hits.push((hash_off, raw));
    }

    let mut sections = Vec::new();
    for (idx, (hdr_off, raw)) in hits.iter().enumerate() {
        let end = hits.get(idx + 1).map_or(data.len(), |(next, _)| *next);
        let name = raw.to_owned();
        sections.extend(Section::scan(name, *hdr_off, end, None, data));
    }
    Ok(sections)
}

/// Sections listed by the `#UGC_TOC` tables of `data`.
///
/// Real TOC header lines and row tables do not overlap, so the bytes they
/// span fit in the input. Headers past that many visited bytes are not read
/// and the skip goes to `losses`.
fn toc_sections<'a>(
    data: &'a [u8],
    header_base: usize,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<ScannedSection<'a>> {
    let mut sections = Vec::new();
    let visited = cadmpeg_core::decode::WorkBudget::new(data.len());
    let mut toc_from = 0;
    while let Some(toc_offset) = find(data, TOC_START, toc_from) {
        toc_from = toc_offset + TOC_START.len();
        let Some(line_end) = find(data, b"\n", toc_offset) else {
            break;
        };
        if !visited.charge_by(line_end - toc_offset) {
            losses.push(toc_scan_capped_loss(data.len(), toc_offset));
            break;
        }
        let Ok(header) = std::str::from_utf8(&data[toc_offset..line_end]) else {
            continue;
        };
        let header = header.trim_end_matches('#');
        let mut fields = header.split_whitespace();
        let (Some(count), Some(row_width)) = (
            fields.nth(2).and_then(|value| value.parse::<usize>().ok()),
            fields.next().and_then(|value| value.parse::<usize>().ok()),
        ) else {
            continue;
        };
        if row_width == 0 {
            continue;
        }
        let rows_start = line_end + 1;
        let available = data.len() - rows_start;
        let row_bytes = count
            .checked_mul(row_width)
            .map_or(available, |bytes| bytes.min(available));
        if !visited.charge_by(row_bytes) {
            losses.push(toc_scan_capped_loss(data.len(), toc_offset));
            break;
        }
        for index in 0..count {
            let Some(start) = index
                .checked_mul(row_width)
                .and_then(|relative| rows_start.checked_add(relative))
            else {
                break;
            };
            let Some(end) = start.checked_add(row_width) else {
                break;
            };
            let Some(row) = data.get(start..end) else {
                break;
            };
            let Ok(row) = std::str::from_utf8(row) else {
                continue;
            };
            let mut fields = row
                .trim_end_matches(['#', '\n', '\r', ' '])
                .split_whitespace();
            let Some(name) = fields.next() else {
                continue;
            };
            if name == "NEXT_TOC_ENTRY" {
                continue;
            }
            let (raw_name, offset_field, length_field, expanded_field) = if name == "ModelView" {
                let (Some(id), Some(offset), Some(length), Some(expanded)) =
                    (fields.next(), fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                let mut raw_name = String::new();
                raw_name.push_str("ModelView#");
                raw_name.push_str(id);
                (raw_name, offset, length, expanded)
            } else {
                let (Some(offset), Some(length), Some(expanded)) =
                    (fields.next(), fields.next(), fields.next())
                else {
                    continue;
                };
                (name.to_owned(), offset, length, expanded)
            };
            let (Ok(relative_offset), Ok(length), Ok(expanded_length)) = (
                usize::from_str_radix(offset_field, 16),
                usize::from_str_radix(length_field, 16),
                usize::from_str_radix(expanded_field, 16),
            ) else {
                continue;
            };
            sections.extend(directory_row_section(
                data,
                raw_name,
                header_base,
                relative_offset,
                length,
                Some(expanded_length),
            ));
        }
    }
    sorted_by_offset(sections)
}

/// The section a directory row names: `length` bytes at `base +
/// relative_offset`, which start with the `#name` line of the row.
fn directory_row_section(
    data: &[u8],
    raw_name: String,
    base: usize,
    relative_offset: usize,
    length: usize,
    expanded_length: Option<usize>,
) -> Option<ScannedSection<'_>> {
    let offset = base.checked_add(relative_offset)?;
    let marker_len = raw_name.len().checked_add(2)?;
    let marker = data.get(offset..offset.checked_add(marker_len)?)?;
    let end = offset.checked_add(length)?;
    if length < marker_len
        || marker.first() != Some(&b'#')
        || marker.get(1..1 + raw_name.len()) != Some(raw_name.as_bytes())
        || marker.last() != Some(&b'\n')
    {
        return None;
    }
    Section::scan(raw_name, offset, end, expanded_length, data)
}

/// Sections in file order, one for each offset.
fn sorted_by_offset(mut sections: Vec<ScannedSection<'_>>) -> Vec<ScannedSection<'_>> {
    sections.sort_by_key(|left| left.section.offset());
    sections.dedup_by_key(|section| section.section.offset());
    sections
}

fn toc_scan_capped_loss(
    input_length: usize,
    toc_offset: usize,
) -> cadmpeg_ir::report::loss::LossNote {
    crate::loss::CreoLossCode::TocScanCapped.note(format!(
        "TOC header and row bytes visited reached the input length ({input_length} bytes); \
         the TOC header at offset {toc_offset} and later headers were not read"
    ))
}

fn legacy_directory_rows(data: &[u8], banner_offset: usize) -> Vec<DirectoryRow> {
    let Some(toc_offset) = find(data, b"\n@Toc ", banner_offset).map(|offset| offset + 1) else {
        return Vec::new();
    };
    let Some((toc_declaration, after_toc_declaration)) = legacy::line(data, toc_offset) else {
        return Vec::new();
    };
    let Some((toc_id, _, _)) =
        legacy::parse_declaration(toc_declaration).filter(|(_, name, type_code)| {
            *name == "Toc" && matches!(type_code, LegacyTypeCode::Object)
        })
    else {
        return Vec::new();
    };
    let Some((toc_value, after_toc_value)) = legacy::line(data, after_toc_declaration) else {
        return Vec::new();
    };
    let Ok(toc_value) = std::str::from_utf8(toc_value) else {
        return Vec::new();
    };
    let mut toc_fields = toc_value.split_ascii_whitespace();
    if toc_fields.next() != Some("0")
        || toc_fields.next().and_then(|id| id.parse::<u32>().ok()) != Some(toc_id)
        || toc_fields.next() != Some("->")
        || toc_fields.next().is_some()
    {
        return Vec::new();
    }

    let Some((entry_declaration, after_entry_declaration)) = legacy::line(data, after_toc_value)
    else {
        return Vec::new();
    };
    let Some((entry_id, _, _)) =
        legacy::parse_declaration(entry_declaration).filter(|(_, name, type_code)| {
            *name == "entry" && matches!(type_code, LegacyTypeCode::String)
        })
    else {
        return Vec::new();
    };
    let Some((entry_array, mut next)) = legacy::line(data, after_entry_declaration) else {
        return Vec::new();
    };
    let Ok(entry_array) = std::str::from_utf8(entry_array) else {
        return Vec::new();
    };
    let mut array_fields = entry_array.split_ascii_whitespace();
    if array_fields.next() != Some("1")
        || array_fields.next().and_then(|id| id.parse::<u32>().ok()) != Some(entry_id)
    {
        return Vec::new();
    }
    let Some(count) = array_fields
        .next()
        .and_then(|count| count.strip_prefix('['))
        .and_then(|count| count.strip_suffix(']'))
        .and_then(|count| count.parse::<usize>().ok())
    else {
        return Vec::new();
    };
    if array_fields.next().is_some() {
        return Vec::new();
    }

    let Some(remaining) = data.len().checked_sub(next) else {
        return Vec::new();
    };
    if cadmpeg_core::decode::bounded_len(cadmpeg_core::decode::u64_from_index(count), 1, remaining)
        .is_none()
    {
        return Vec::new();
    }
    let mut rows = Vec::new();
    for _ in 0..count {
        let Some((entry, after_entry)) = legacy::line(data, next) else {
            break;
        };
        next = after_entry;
        let Ok(entry) = std::str::from_utf8(entry) else {
            continue;
        };
        let entry = entry.trim_end_matches('#').trim_end();
        let mut fields = entry.split_ascii_whitespace();
        let [Some(kind), Some(id), Some(raw_name), Some(offset_field), Some(length_field), Some(zero), Some(revision), None] =
            std::array::from_fn(|_| fields.next())
        else {
            continue;
        };
        if kind != "2"
            || id.parse::<u32>().ok() != Some(entry_id)
            || zero != "0"
            || revision.parse::<u32>().is_err()
        {
            continue;
        }
        if raw_name.len() < 2
            || !raw_name.bytes().all(is_name_byte)
            || !raw_name.bytes().any(|byte| byte.is_ascii_alphanumeric())
        {
            continue;
        }
        let (Ok(relative_offset), Ok(length)) = (
            usize::from_str_radix(offset_field, 16),
            usize::from_str_radix(length_field, 16),
        ) else {
            continue;
        };
        let Some(offset) = banner_offset.checked_add(relative_offset) else {
            continue;
        };
        rows.push(DirectoryRow {
            raw_name: raw_name.to_owned(),
            offset,
            length,
            stored: None,
        });
    }
    rows
}

/// The sections that `rows` bound. A row whose region is still compressed
/// after expansion states no section header.
fn legacy_sections(data: &[u8], rows: Vec<DirectoryRow>) -> Vec<ScannedSection<'_>> {
    let mut sections = Vec::new();
    for DirectoryRow {
        raw_name,
        offset,
        length,
        stored,
    } in rows
    {
        let section = if legacy::compressed::is_compressed(data, offset) {
            offset
                .checked_add(length)
                .and_then(|end| Section::scan(raw_name, offset, end, None, data))
        } else {
            directory_row_section(data, raw_name, 0, offset, length, None)
        };
        sections.extend(section.map(|mut section| {
            section.section.stored = stored;
            section
        }));
    }
    sorted_by_offset(sections)
}

fn expanded_sections(
    ctx: &DecodeContext<'_>,
    data: &[u8],
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<SectionExpansionLoss>,
) -> Result<Vec<ExpandedSection>, CodecError> {
    // resource-cap: MAX_EXPANDED_SECTION = 2
    const MAX_EXPANDED_SECTION: usize = 256 * 1024 * 1024;
    let mut expanded_sections = Vec::new();
    for section in sections {
        let Some(expected_length) = section.section.expanded_length else {
            continue;
        };
        let Some(header_length) = section.section.raw_name.len().checked_add(2) else {
            continue;
        };
        let Some(source_offset) = section.section.offset().checked_add(header_length) else {
            continue;
        };
        let Some(payload) = data.get(source_offset..section.section.end()) else {
            continue;
        };
        if !payload.starts_with(UNIX_COMPRESS_MAGIC) {
            continue;
        }
        // A section above the expansion ceiling or the per-expansion
        // allowance is left compressed.
        let per_expand_allowance = ctx.per_expand_allowance();
        let over_ceiling = expected_length > MAX_EXPANDED_SECTION;
        let over_allowance =
            cadmpeg_core::decode::u64_from_index(expected_length) > per_expand_allowance;
        let expansion = if over_ceiling {
            Err((
                Cause::Undecoded,
                "declared expansion exceeds the 256 MiB section ceiling".into(),
            ))
        } else if over_allowance {
            Err((
                Cause::Undecoded,
                format!(
                    "declared expansion of {expected_length} bytes exceeds the \
                     {per_expand_allowance}-byte per-expansion allowance"
                ),
            ))
        } else {
            match crate::compress::decode(ctx, payload, Some(expected_length)) {
                Ok(Some(expanded)) => Ok(expanded),
                Ok(None) => Err((
                    Cause::Unreadable,
                    "invalid or incomplete LZW framing".into(),
                )),
                Err(CodecError::Malformed(reason)) => Err((Cause::Unreadable, reason)),
                Err(error) => return Err(error),
            }
        };
        let expanded = match expansion {
            Ok(expanded) => expanded,
            Err((cause, reason)) => {
                let message = format!(
                    "section `{}` at offset {source_offset}, {} stored bytes: {reason}; \
                 expansion omitted; source bytes retained",
                    section.section.name(),
                    payload.len()
                );
                losses.push(SectionExpansionLoss {
                    section_offset: section.section.offset(),
                    message,
                    cause,
                });
                continue;
            }
        };
        let name = section.section.name().to_owned();
        expanded_sections.push(ExpandedSection {
            name,
            source_offset,
            compressed_length: payload.len(),
            data: expanded,
        });
    }
    Ok(expanded_sections)
}

/// Find the expanded payload owned by one section.
pub(crate) fn expanded_section_for<'a>(
    scan: &'a ContainerScan<'_>,
    section: &Section,
) -> Option<&'a ExpandedSection> {
    scan.framing.expanded_sections.iter().find(|expanded| {
        // An expanded payload begins after its section's `#<name>\n` header, so
        // its source offset is inside the section but never its first byte.
        expanded.name == section.name()
            && section.contains(expanded.source_offset)
            && expanded.source_offset != section.offset()
    })
}

/// The payload bytes of one declared section, in the file the scan read it
/// from.
///
/// The `None` is `data`'s own bound. `data` is a free parameter, so the type
/// cannot state that it is the file the section was scanned from. Inside the
/// scan no caller states that bound: [`ScannedSection`] carries the region
/// [`Section::scan`] admitted. The callers left are the four that hold an owned
/// [`Section`] after the scan and pass `scan.framing.data` beside it
/// ([`has_thumbnail`], `decode::build::passthrough`, and the two in
/// `decode::surfaces::prototypes`); for them the pairing is the free
/// parameter's own bound and this `None` states it.
pub(crate) fn section_region<'a>(data: &'a [u8], section: &Section) -> Option<&'a [u8]> {
    data.get(section.offset()..section.end())
}

/// The names `toc` lists as `\n<name> `: on each line after the first, the
/// bytes before the line's first space.
fn toc_listed_names(toc: &[u8]) -> BTreeSet<&[u8]> {
    let mut names = BTreeSet::new();
    for line in toc.split(|&byte| byte == b'\n').skip(1) {
        if let Some(space) = line.iter().position(|&byte| byte == b' ') {
            names.insert(&line[..space]);
        }
    }
    names
}

/// Section-name bytes: printable ASCII minus space, plus the `ND:` decoration
/// punctuation and the `ModelView#N` separator.
fn is_name_byte(b: u8) -> bool {
    b.is_ascii_alphanumeric() || matches!(b, b'_' | b':' | b'.' | b'-' | b'#')
}

const DEPDB_ROOT_RECORD: &[u8] = b"\xe0\x00p_dep_db\0\xe3";

/// Major product release in the binary-generation `#Creo  TM  <release>` banner.
pub(crate) fn banner_release_major(data: &[u8]) -> Option<u32> {
    let toc = find(data, TOC_START, 0)?;
    let header = data.get(..toc)?;
    let header_end = find(header, UGC_HEADER_END, 0)?;
    let banner = header
        .get(header_end + UGC_HEADER_END.len()..)?
        .strip_prefix(
            b"
",
        )?
        .strip_prefix(b"#Creo  TM  ")?;
    let release = banner.split(u8::is_ascii_whitespace).next()?;
    let major = release.split(|byte| *byte == b'.').next()?;
    if major.is_empty() || !major.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(major).ok()?.parse().ok()
}

fn legacy_product_release(banner: &[u8]) -> Result<Option<String>, CodecError> {
    let mut words = banner
        .split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty());
    while let Some(word) = words.next() {
        if word == b"Version" || word == b"Release" {
            let Some(release) = words.next() else {
                return Ok(None);
            };
            if release.iter().all(u8::is_ascii_graphic) {
                let release = std::str::from_utf8(release)
                    .map_err(|_| CodecError::malformed("non-ASCII Creo release"))?;
                return Ok(Some(release.to_owned()));
            }
            return Ok(None);
        }
        if let Some(release) = word.strip_prefix(b"Release") {
            if !release.is_empty() && release.iter().all(u8::is_ascii_graphic) {
                let release = std::str::from_utf8(release)
                    .map_err(|_| CodecError::malformed("non-ASCII Creo release"))?;
                return Ok(Some(release.to_owned()));
            }
        }
    }
    Ok(None)
}

fn legacy_ascii_framing(data: &[u8]) -> Result<Option<LegacyAsciiFraming>, CodecError> {
    let object_offset = if data.starts_with(LEGACY_MAGIC) {
        let Some((_, after_header)) = legacy::line(data, 0) else {
            return Ok(None);
        };
        let Some((b"NULL", after_null)) = legacy::line(data, after_header) else {
            return Ok(None);
        };
        after_null
    } else {
        let Some(offset) = find(data, UGC_HEADER_END, 0)
            .and_then(|offset| offset.checked_add(UGC_HEADER_END.len() + 1))
            .filter(|offset| data.get(offset - 1) == Some(&b'\n'))
        else {
            return Ok(None);
        };
        offset
    };
    let Some(body) = data.get(object_offset..) else {
        return Ok(None);
    };
    if !body.starts_with(LEGACY_OBJECT_START) {
        return Ok(None);
    }
    let Some(object_header_end) = find(body, b"\n", LEGACY_OBJECT_START.len()) else {
        return Ok(None);
    };
    let schema = &body[LEGACY_OBJECT_START.len()..object_header_end];
    if schema.is_empty() || !schema.iter().all(u8::is_ascii_digit) {
        return Ok(None);
    }
    let schema =
        std::str::from_utf8(schema).map_err(|_| CodecError::malformed("non-ASCII Creo schema"))?;
    let schema = schema.to_owned();
    let mut from = object_header_end + 1;
    while let Some(object_end) = find(body, LEGACY_OBJECT_END, from) {
        if let Some(banner) = object_end
            .checked_add(LEGACY_OBJECT_END.len())
            .and_then(|banner| body.get(banner..))
            .and_then(|tail| tail.strip_prefix(b"\n"))
            .filter(|tail| tail.starts_with(LEGACY_BANNER_START))
        {
            let banner_end = find(banner, b"\n", 0).unwrap_or(banner.len());
            let banner_offset = data.len() - banner.len();
            return Ok(Some(LegacyAsciiFraming {
                schema,
                product_release: legacy_product_release(&banner[..banner_end])?,
                banner_offset,
                object_offset,
                persistence: legacy::Persistence::default(),
            }));
        }
        from = object_end + 1;
    }
    Ok(None)
}

fn legacy_scope_ranges(
    data: &[u8],
    framing: &LegacyAsciiFraming,
    sections: &[ScannedSection<'_>],
) -> Vec<std::ops::Range<usize>> {
    let mut scopes = Vec::new();
    let initial_end = sections
        .first()
        .map_or(data.len(), |section| section.section.offset());
    scopes.push(framing.object_offset..initial_end);
    for section in sections {
        let region = section.region;
        let Some(payload_start) = section
            .section
            .offset()
            .checked_add(section.section.raw_name.len())
            .and_then(|start| start.checked_add(2))
        else {
            continue;
        };
        if legacy::starts_with_declaration(data, payload_start) {
            scopes.push(section.section.offset()..section.section.offset() + region.len());
        }
    }
    scopes
}

/// Identify the layout family structurally ([spec §1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)). The
/// `DEPDB_DATA` root record is authoritative because a persistence payload can
/// contain embedded names with the `ND:` decoration. An undecorated file with
/// neither a valid root record, an outer `ND:` name, nor a complete legacy
/// ASCII object remains unknown.
fn identify_layout(
    data: &[u8],
    sections: &[ScannedSection<'_>],
    legacy_ascii: Option<LegacyAsciiFraming>,
) -> Layout {
    let has_depdb_root = sections.iter().any(|section| {
        if section.section.name() != "DEPDB_DATA" {
            return false;
        }
        let Some(header_end) = section
            .section
            .offset()
            .checked_add(section.section.raw_name.len() + 2)
        else {
            return false;
        };
        data.get(header_end..section.section.end())
            .is_some_and(|payload| payload.starts_with(DEPDB_ROOT_RECORD))
    });
    let has_depdb_section = sections
        .iter()
        .any(|section| section.section.name() == "DEPDB_DATA");
    let has_nd_decoration = sections
        .iter()
        .any(|s| s.section.raw_name.starts_with("ND:"));
    if has_depdb_section {
        if has_depdb_root {
            Layout::Depdb
        } else {
            Layout::Unknown(UnknownLayout::DepdbRootMissing)
        }
    } else if has_nd_decoration {
        Layout::Nd
    } else if let Some(framing) = legacy_ascii {
        Layout::LegacyAscii(Box::new(framing))
    } else {
        Layout::Unknown(UnknownLayout::NoDiscriminant)
    }
}

/// Sum every valid `<label>\0 [skip] f8 <count>` header in `region`.
/// After the label's NUL terminator, up to two optional non-`f8` framing bytes
/// (e.g. the `f3`/`f2` `crv_array` discriminators) are skipped before the
/// required `f8` opener, whose compact-integer count is then decoded ([spec §4](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#4-curve-namespace-crv_array),
/// [§5](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#5-topology-and-section-records)).
fn read_array_count(region: &[u8], label: &[u8]) -> Result<Option<u32>, CodecError> {
    let mut from = 0;
    let mut total = 0u32;
    let mut found = false;
    while let Some(pos) = find(region, label, from) {
        let mut p = pos + label.len();
        // Require the NUL that terminates the namespace label.
        if region.get(p) == Some(&0) {
            p += 1;
            // Skip up to two framing bytes before the array opener.
            for _ in 0..3 {
                match region.get(p) {
                    Some(&psb::token::ARRAY_OPEN) => {
                        let (count, _) =
                            psb::complete_compact_int(region, p + 1).ok_or_else(|| {
                                CodecError::malformed("incomplete geometry census count")
                            })?;
                        let Some(sum) = total.checked_add(count) else {
                            return Err(CodecError::malformed(format!(
                                "creo `{}` namespace array at offset {pos} declares {count} \
                             entries, which added to the {total} already declared exceeds \
                             the 32-bit census",
                                String::from_utf8_lossy(label),
                            )));
                        };
                        total = sum;
                        found = true;
                        break;
                    }
                    Some(_) => p += 1,
                    None => break,
                }
            }
        }
        from = pos + 1;
    }
    Ok(found.then_some(total))
}

/// Read the visible-geometry namespace census from the `VisibGeom` section body.
fn geom_census(sections: &[ScannedSection<'_>]) -> Result<GeomCensus, CodecError> {
    let Some(vg) = sections.iter().find(|s| s.section.name() == VISIBGEOM) else {
        return Ok(GeomCensus::default());
    };
    let region = vg.region;
    Ok(GeomCensus {
        srf_array_count: read_array_count(region, b"srf_array")?,
        crv_array_count: read_array_count(region, b"crv_array")?,
    })
}

/// Agreement of all binary unit declarations in the image.
#[derive(Debug, Clone, Copy, PartialEq)]
enum BinaryUnitSelection {
    Absent,
    Selected(legacy::PrincipalUnitSystem),
    Unsupported,
    Conflicting,
}

fn unit_length_name_mm(name: &str) -> Option<f64> {
    Some(match name.to_ascii_lowercase().as_str() {
        "mm" => 1.0,
        "cm" => 10.0,
        "m" => 1000.0,
        "in" | "inch" => 25.4,
        "ft" | "foot" => 304.8,
        "um" | "micron" => 0.001,
        _ => return None,
    })
}

fn unit_system_from_length_scale_mm(
    scale: cadmpeg_ir::scalar::PositiveReal,
) -> legacy::PrincipalUnitSystem {
    let millimetres = scale.get();
    if (millimetres - 1.0).abs() <= EPS_UNIT_SCALE_AGREEMENT {
        legacy::PrincipalUnitSystem::MillimeterNewtonSecond
    } else if (millimetres - 10.0).abs() <= EPS_UNIT_SCALE_AGREEMENT {
        legacy::PrincipalUnitSystem::CentimeterGramSecond
    } else if (millimetres - 25.4).abs() <= EPS_UNIT_SCALE_AGREEMENT {
        legacy::PrincipalUnitSystem::InchPoundMassSecond
    } else {
        legacy::PrincipalUnitSystem::LegacyLengthScale(scale)
    }
}

fn binary_principal_unit(data: &[u8]) -> BinaryUnitSelection {
    let mut selector = None;
    let mut conflicting = false;
    let mut from = 0;
    while let Some(found) = find(data, PRINCIPAL_UNIT_ID, from) {
        let start = found + PRINCIPAL_UNIT_ID.len();
        let Some((value, end)) = psb::complete_compact_int(data, start) else {
            return BinaryUnitSelection::Unsupported;
        };
        if let Some(previous) = selector {
            conflicting |= previous != value;
        } else {
            selector = Some(value);
        }
        from = end;
    }
    if conflicting {
        BinaryUnitSelection::Conflicting
    } else {
        match selector {
            None => BinaryUnitSelection::Absent,
            Some(50) => {
                BinaryUnitSelection::Selected(legacy::PrincipalUnitSystem::CentimeterGramSecond)
            }
            Some(51) => {
                BinaryUnitSelection::Selected(legacy::PrincipalUnitSystem::MillimeterNewtonSecond)
            }
            Some(54) => {
                BinaryUnitSelection::Selected(legacy::PrincipalUnitSystem::InchPoundMassSecond)
            }
            Some(55) => {
                BinaryUnitSelection::Selected(legacy::PrincipalUnitSystem::MillimeterKilogramSecond)
            }
            Some(_) => BinaryUnitSelection::Unsupported,
        }
    }
}

fn cmnm_model_name(data: &[u8]) -> Option<(String, usize)> {
    const PREFIX: &[u8] = &cmnm::PREFIX_VALUE;
    let marker = find(data, PREFIX, 0)?;
    let start = marker + cmnm::NAME_LENGTH_HEX;
    find(data, PREFIX, start).is_none().then_some(())?;
    let length_bytes = data.get(start..marker + cmnm::LEN)?;
    let length = usize::from_str_radix(std::str::from_utf8(length_bytes).ok()?, 16).ok()?;
    let name = data.get(marker + cmnm::LEN..marker + cmnm::LEN + length)?;
    (!name.is_empty() && !name.iter().any(|byte| matches!(byte, 0 | b'\n' | b'\r')))
        .then_some(())?;
    let name = std::str::from_utf8(name).ok()?;
    Some((name.to_owned(), marker + cmnm::LEN))
}

/// Find the root model name stored by binary sections that do not carry a
/// `CMNM` header record.
fn native_model_name(sections: &[ScannedSection<'_>]) -> Option<(String, usize)> {
    const FIELD: &[u8] = b"model_name\0";

    for section in sections {
        if section.section.role() == SectionRole::Thumbnail {
            continue;
        }
        let region = section.region;
        let mut from = 0;
        while let Some(field) = find(region, FIELD, from) {
            let value_start = field + FIELD.len();
            if region.get(value_start) == Some(&0xe1) {
                from = value_start + 1;
                continue;
            }
            let Some(value_end) = find(region, b"\0", value_start) else {
                break;
            };
            let mut name_start = value_start;
            if region.get(name_start) == Some(&0xf1) {
                name_start += 1;
            }
            let value = &region[name_start..value_end];
            if let Ok(name) = std::str::from_utf8(value) {
                if !name.is_empty() && name.chars().all(|character| !character.is_control()) {
                    return Some((name.to_owned(), section.section.offset() + name_start));
                }
            }
            from = value_end + 1;
        }
    }
    None
}

fn relation_model_name(filename: &str) -> Option<&str> {
    let filename = filename.trim_end_matches(' ');
    let name = if filename.len() >= 4
        && filename.as_bytes()[filename.len() - 4..].eq_ignore_ascii_case(b".prt")
    {
        &filename[..filename.len() - 4]
    } else if !filename.contains('.') {
        filename
    } else {
        return None;
    };
    (!name.is_empty()).then_some(name)
}

fn family_table(data: &[u8], sections: &[ScannedSection<'_>]) -> Option<FamilyTableRecord> {
    let section = sections
        .iter()
        .find(|section| section.section.name() == "FamilyInf")?;
    let end = section.section.end();
    let label = b"drv_tbl_ptr\0";
    let offset = find(data, label, section.section.offset())? + label.len();
    if offset >= end {
        return None;
    }
    let pointer = match data[offset] {
        0xe1 => FamilyTablePointer::Null,
        psb::token::ENTITY_REF => {
            let Ok((id, after)) = psb::reference_id(data, offset + 1) else {
                return None;
            };
            if after > end {
                return None;
            }
            FamilyTablePointer::Entity(id)
        }
        _ => return None,
    };
    Some(FamilyTableRecord { pointer, offset })
}

fn model_geometry_sections<'a>(
    sections: &[ScannedSection<'a>],
    unowned_physical_geometry: &mut BTreeSet<usize>,
) -> Vec<ScannedSection<'a>> {
    let mut visible_namespace_present = false;
    for candidate in sections
        .iter()
        .filter(|candidate| candidate.section.name() == VISIBGEOM)
    {
        let payload = candidate.region;
        if find(payload, b"srf_array\0", 0).is_some() || find(payload, b"crv_array\0", 0).is_some()
        {
            visible_namespace_present = true;
            break;
        }
    }
    let mut selected = Vec::new();
    for section in sections {
        let keep = if visible_namespace_present {
            section.section.name() == VISIBGEOM
        } else {
            if section.section.name() == "DEPDB_DATA" {
                let payload = section.region;
                if find(payload, b"srf_array\0", 0).is_some()
                    || find(payload, b"crv_array\0", 0).is_some()
                {
                    unowned_physical_geometry.insert(section.section.offset());
                }
            }
            false
        };
        if keep {
            selected.push(section.clone());
        }
    }
    selected
}

fn nonvisible_geometry_sections<'a>(sections: &[ScannedSection<'a>]) -> Vec<ScannedSection<'a>> {
    let mut selected = Vec::new();
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "NovisGeom")
    {
        selected.push(section.clone());
    }
    selected
}

fn loop_array_sections<'a>(
    model: &[ScannedSection<'a>],
    nonvisible: &[ScannedSection<'a>],
    sections: &[ScannedSection<'a>],
) -> Vec<ScannedSection<'a>> {
    let mut selected = Vec::new();
    for section in model.iter().chain(nonvisible) {
        selected.push(section.clone());
    }
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "Xsections")
    {
        if find(section.region, b"Sld_Xsections\0", 0).is_some() {
            selected.push(section.clone());
        }
    }
    selected
        .as_mut_slice()
        .sort_by_key(|left| left.section.offset());
    selected.dedup_by_key(|section| section.section.offset());
    selected
}

type RowsWithPackedReadings = (Vec<SurfaceRow>, Vec<surface::PackedRowReading>);

/// Charge the passed-over surface-row reading of the section at `base`.
pub(crate) fn charge_packed_row_readings(
    base: usize,
    readings: Vec<surface::PackedRowReading>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for reading in readings {
        let place = match reading.frame_start {
            Some(start) => format!("srf_array frame at byte {}", base + start),
            None => format!("surface rows outside counted frames in the section at byte {base}"),
        };
        losses.push(match reading.kept {
            surface::KeptRowReading::Packed => {
                crate::loss::CreoLossCode::SurfaceRowPackedReading.note(format!(
                    "{place} read packed c0..df XX YY row fields in place of {} one- and two-byte row readings",
                    reading.replaced
                ))
            }
            surface::KeptRowReading::Compact => {
                crate::loss::CreoLossCode::SurfaceRowCompactReading.note(format!(
                    "{place} read one- and two-byte row fields and dropped {} rows of the packed c0..df XX YY reading",
                    reading.replaced
                ))
            }
        });
    }
}

fn charged_surface_rows_per_section<'a, 'data: 'a>(
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    read: impl Fn(&[u8]) -> RowsWithPackedReadings,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> (Vec<Vec<SurfaceRow>>, Vec<SurfaceRow>) {
    let mut per_section = Vec::new();
    let mut rows = Vec::new();
    for section in sections {
        let base = section.section.offset();
        let (section_rows, readings) = read(section.region);
        charge_packed_row_readings(base, readings, losses);
        rows.extend(section_rows.iter().cloned().map(|mut row| {
            row.offset += base;
            row
        }));
        per_section.push(section_rows);
    }
    rows.as_mut_slice().sort_by_key(|left| left.offset);
    (per_section, rows)
}

fn surface_rows_per_section(
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> (Vec<Vec<SurfaceRow>>, Vec<SurfaceRow>) {
    charged_surface_rows_per_section(sections.iter(), surface::rows_with_packed_readings, losses)
}

fn cross_section_surface_rows_per_section(
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> (Vec<Vec<SurfaceRow>>, Vec<SurfaceRow>) {
    charged_surface_rows_per_section(
        cross_sections(sections),
        surface::cross_section_rows_with_packed_readings,
        losses,
    )
}

fn surface_prototype_count(sections: &[ScannedSection<'_>]) -> usize {
    let mut total = 0usize;
    for section in sections {
        let section_bytes = section.region;
        total += surface::prototype_count(section_bytes);
    }
    total
}

fn surface_prototype_records(
    ctx: &DecodeContext<'_>,
    sections: &[ScannedSection<'_>],
    refusals: &mut crate::lane_refusal::LaneRefusals,
) -> Result<Vec<SurfacePrototypeRecord>, CodecError> {
    collect_section_records_result(
        sections.iter(),
        |bytes| surface::named_prototype_records(ctx, bytes, refusals),
        |record, base| {
            record.offset += base;
            for parameter in &mut record.parameters {
                parameter.offset += base;
                parameter.value_offset += base;
            }
        },
        |record| record.offset,
    )
}

type SectionSurfaceParameters = (
    Vec<SurfaceParameterRecord>,
    Vec<cadmpeg_ir::report::loss::LossNote>,
);

fn surface_parameters_for_section_rows<'a, 'data: 'a>(
    ctx: &DecodeContext<'_>,
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    section_rows: &[Vec<SurfaceRow>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(Vec<SectionSurfaceParameters>, Vec<SurfaceParameterRecord>), CodecError> {
    let mut per_section = Vec::new();
    let mut all_records = Vec::new();
    for (section, rows) in sections.zip(section_rows) {
        let base = section.section.offset();
        let mut section_losses = Vec::new();
        let records = surface::parameter_records_for_rows_cached(
            ctx,
            section.scalars(),
            section.region,
            rows,
            &mut section_losses,
        )?;
        losses.extend(section_losses.iter().cloned());
        all_records.extend(records.iter().cloned().map(|mut record| {
            record.offset += base;
            record.body_offset += base;
            record
        }));
        per_section.push((records, section_losses));
    }
    all_records.as_mut_slice().sort_by_key(|left| left.offset);
    Ok((per_section, all_records))
}

fn surface_contours_for_section_rows<'a, 'data: 'a>(
    ctx: &DecodeContext<'_>,
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    section_rows: &[Vec<SurfaceRow>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<SurfaceContourRecord>, CodecError> {
    let mut records = Vec::new();
    for (section, rows) in sections.zip(section_rows) {
        let base = section.section.offset();
        let decoded = surface::contour_records_for_rows_cached(
            ctx,
            section.scalars(),
            section.region,
            rows,
            losses,
        )?;
        records.extend(decoded.into_iter().map(|mut record| {
            record.offset += base;
            record.envelope_offset += base;
            record.surface_row_offset += base;
            record
        }));
    }
    records.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(records)
}

fn loop_array_scan(sections: &[ScannedSection<'_>]) -> LoopArrayScan {
    let mut frames = Vec::new();
    let mut records = Vec::new();
    for section in sections {
        let payload = section.region;
        let scan = loop_array::scan(payload);
        frames.extend(scan.frames.into_iter().map(|mut frame| {
            frame.offset += section.section.offset();
            frame.prototype_end += section.section.offset();
            frame.end += section.section.offset();
            frame
        }));
        records.extend(scan.records.into_iter().map(|mut record| {
            record.frame_offset += section.section.offset();
            record.offset += section.section.offset();
            record.body_offset += section.section.offset();
            record
        }));
    }
    frames.as_mut_slice().sort_by_key(|left| left.offset);
    records.as_mut_slice().sort_by_key(|left| left.offset);
    LoopArrayScan { frames, records }
}

fn tabulated_cylinder_curve_replays(
    sections: &[ScannedSection<'_>],
) -> Result<Vec<TabulatedCylinderCurveReplay>, CodecError> {
    collect_section_records_result(
        sections.iter(),
        |bytes| Ok(surface::tabulated_cylinder_curve_replays(bytes)),
        |record, base| {
            record.offset += base;
            record.surface_row_offset += base;
        },
        |record| record.offset,
    )
}

fn plane_local_systems_for_section_data<'a, 'data: 'a>(
    ctx: &DecodeContext<'_>,
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    section_rows: &[Vec<SurfaceRow>],
    section_parameters: &[SectionSurfaceParameters],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneLocalSystem>, CodecError> {
    let mut systems = Vec::new();
    for ((section, rows), (parameters, param_losses)) in
        sections.zip(section_rows).zip(section_parameters)
    {
        let base = section.section.offset();
        losses.extend(param_losses.iter().cloned());
        let decoded = surface::plane_local_systems_for_rows_with_parameters_cached(
            ctx,
            section.scalars(),
            section.region,
            rows,
            parameters,
            losses,
        )?;
        systems.extend(decoded.into_iter().map(|mut record| {
            record.offset += base;
            record.row_offset += base;
            record
        }));
    }
    systems.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(systems)
}

fn plane_envelopes_for_section_rows<'a, 'data: 'a>(
    ctx: &DecodeContext<'_>,
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    section_rows: &[Vec<SurfaceRow>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    frames: &[PlaneLocalSystem],
    offset_row: bool,
    include: impl Fn(&SurfaceRow) -> bool,
) -> Result<Vec<PlaneEnvelopeRecord>, CodecError> {
    let mut envelopes = Vec::new();
    for (section, rows) in sections.zip(section_rows) {
        let base = section.section.offset();
        let mut records = surface::plane_envelopes_for_rows_cached(
            ctx,
            section.scalars(),
            section.region,
            rows,
            losses,
            &include,
        )?;
        surface::reconcile_plane_envelope_literals(&mut records, frames, section.scalars());
        envelopes.extend(records.into_iter().map(|mut record| {
            record.offset += base;
            if offset_row {
                record.row_offset += base;
            }
            record
        }));
    }
    envelopes.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(envelopes)
}

fn curve_prototypes(sections: &[ScannedSection<'_>]) -> Result<Vec<CurvePrototype>, CodecError> {
    collect_section_records_result(
        sections.iter(),
        |bytes| Ok(curve::prototypes(bytes)),
        |prototype, base| prototype.offset += base,
        |prototype| prototype.offset,
    )
}

fn curve_expressions(
    ctx: &DecodeContext<'_>,
    sections: &[ScannedSection<'_>],
    model_name: Option<&str>,
) -> Result<Vec<CurveExpressionRecord>, CodecError> {
    collect_section_records_result(
        sections.iter(),
        |bytes| curve::expression_records_with_model_name(ctx, bytes, model_name),
        |record, base| {
            record.offset += base;
            record.expression_offset += base;
            for line in &mut record.lines {
                line.offset += base;
            }
            for assignment in &mut record.assignments {
                assignment.offset += base;
            }
            for block in &mut record.solve_blocks {
                block.offset += base;
                block.for_offset += base;
                for equation in &mut block.equations {
                    equation.offset += base;
                }
                for assignment in &mut block.assignments {
                    assignment.offset += base;
                }
            }
        },
        |record| record.offset,
    )
}

/// The framed curve rows of each section with the section's file offset.
fn curve_sections<'a>(
    sections: &'a [ScannedSection<'_>],
    face_ids: &BTreeSet<u32>,
) -> Vec<(usize, curve::CurveSection<'a>)> {
    sections
        .iter()
        .map(|section| {
            (
                section.section.offset(),
                curve::CurveSection::new(section.region, section.scalars(), Some(face_ids)),
            )
        })
        .collect()
}

fn curve_parameters(
    ctx: &DecodeContext<'_>,
    sections: &[(usize, curve::CurveSection<'_>)],
) -> Result<Vec<CurveParameterRecord>, CodecError> {
    collect_relocated_records(
        sections.iter().map(|(offset, section)| (*offset, section)),
        |section| curve::parameter_records_from_section(ctx, section),
        |record, base| {
            record.offset += base;
            record.body_offset += base;
            record.suffix_offset += base;
        },
        |record| record.offset,
    )
}

#[cfg(test)]
fn two_chart_pcurves(
    ctx: &DecodeContext<'_>,
    sections: &[ScannedSection<'_>],
    face_ids: &BTreeSet<u32>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<TwoChartPcurveSamples>, CodecError> {
    two_chart_pcurves_with_modes(ctx, &curve_sections(sections, face_ids), losses)
        .map(|scan| scan.samples)
}

struct TwoChartPcurveScan {
    samples: Vec<TwoChartPcurveSamples>,
    angular_ids: BTreeSet<u32>,
    legacy_compatible_ids: BTreeSet<u32>,
    ambiguous_ids: BTreeSet<u32>,
}

fn two_chart_pcurves_with_modes(
    ctx: &DecodeContext<'_>,
    sections: &[(usize, curve::CurveSection<'_>)],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<TwoChartPcurveScan, CodecError> {
    let mut angular_ids = BTreeSet::new();
    let mut legacy_compatible_ids = BTreeSet::new();
    let mut records = collect_relocated_records(
        sections.iter().map(|(offset, section)| (*offset, section)),
        |section| {
            let (records, angular, legacy_compatible) =
                curve::two_chart_pcurve_samples_from_section(ctx, section, losses)?;
            angular_ids.extend(angular);
            legacy_compatible_ids.extend(legacy_compatible);
            Ok(records)
        },
        |record, base| record.offset += base,
        |record| record.offset,
    )?;
    let mut counts = BTreeMap::new();
    for record in &records {
        let count = match counts.entry(record.curve_id) {
            std::collections::btree_map::Entry::Vacant(entry) => entry.insert(0usize),
            std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
        };
        *count += 1;
    }
    let ambiguous = counts
        .iter()
        .filter_map(|(&id, &count)| (count > 1).then_some(id))
        .collect();
    records.retain(|record| counts.get(&record.curve_id) == Some(&1));
    angular_ids.retain(|id| counts.get(id) == Some(&1));
    legacy_compatible_ids.retain(|id| counts.get(id) == Some(&1));
    Ok(TwoChartPcurveScan {
        samples: records,
        angular_ids,
        legacy_compatible_ids,
        ambiguous_ids: ambiguous,
    })
}

fn prototype_pcurves(
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PrototypePcurveEndpoints>, CodecError> {
    collect_section_records_result(
        sections.iter(),
        |bytes| Ok(curve::prototype_pcurve_endpoints(bytes, losses)),
        |record, base| record.offset += base,
        |record| record.offset,
    )
}

fn curve_prototype_topology(
    sections: &[ScannedSection<'_>],
) -> Result<Vec<CurvePrototypeTopology>, CodecError> {
    collect_section_records_result(
        sections.iter(),
        |bytes| Ok(curve::prototype_topology(bytes)),
        |record, base| record.offset += base,
        |record| record.offset,
    )
}

fn curve_topology_rows(
    sections: &[(usize, curve::CurveSection<'_>)],
) -> Result<Vec<CurveTopologyRow>, CodecError> {
    collect_relocated_records(
        sections.iter().map(|(offset, section)| (*offset, section)),
        |section| Ok(curve::topology_rows_from_section(section)),
        |row, base| row.offset += base,
        |row| row.offset,
    )
}

fn cross_section_curve_rows(
    ctx: &DecodeContext<'_>,
    sections: &[ScannedSection<'_>],
) -> Result<Vec<DepdbCurveRow>, CodecError> {
    collect_section_records_result(
        cross_sections(sections),
        |bytes| curve::depdb_cross_section_rows(ctx, bytes),
        |record, base| record.offset += base,
        |record| record.offset,
    )
}

fn cross_section_curve_prototypes(
    sections: &[ScannedSection<'_>],
) -> Result<Vec<CurvePrototype>, CodecError> {
    collect_section_records_result(
        cross_sections(sections),
        |bytes| Ok(curve::prototypes(bytes)),
        |record, base| record.offset += base,
        |record| record.offset,
    )
}

fn datum_planes(
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<DatumPlaneRecord>, CodecError> {
    let datum_sections = || {
        sections
            .iter()
            .filter(|section| section.section.name() == "ActDatums")
    };
    for section in datum_sections() {
        let (_, readings) = surface::rows_with_packed_readings(section.region);
        charge_packed_row_readings(section.section.offset(), readings, losses);
    }
    collect_section_records_result(
        datum_sections(),
        |bytes| {
            let mut planes = datum::planes(bytes);
            if let Some(plane) = datum::named_plane(bytes) {
                planes.push(plane);
            }
            Ok(planes)
        },
        |plane, base| plane.offset_in_payload += base,
        |plane| plane.offset_in_payload,
    )
}

fn datum_boundary_planes(
    ctx: &DecodeContext<'_>,
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<crate::datum::boundary_planes::BoundaryPlane>, CodecError> {
    collect_section_records_result(
        sections
            .iter()
            .filter(|section| section.section.name() == "ActDatums"),
        |bytes| crate::datum::boundary_planes::scan(ctx, bytes, losses),
        crate::datum::boundary_planes::BoundaryPlane::shift_offsets,
        |plane| plane.row.offset,
    )
}

fn datum_cylinders(
    ctx: &DecodeContext<'_>,
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<DatumCylinder>, CodecError> {
    collect_section_records_result(
        sections
            .iter()
            .filter(|section| section.section.name() == "ActDatums"),
        |bytes| datum::cylinders(ctx, bytes, losses),
        |cylinder, base| cylinder.offset_in_payload += base,
        |cylinder| cylinder.offset_in_payload,
    )
}

fn structural_feature_ids(
    sections: &[ScannedSection<'_>],
    surface_rows: &[SurfaceRow],
    curve_rows: &[CurveTopologyRow],
) -> Result<std::collections::BTreeSet<u32>, CodecError> {
    let mut ids = std::collections::BTreeSet::new();
    for id in surface_rows
        .iter()
        .map(|row| row.feature_id)
        .chain(curve_rows.iter().map(|row| row.feature_id))
        .filter(|id| *id != 0)
    {
        ids.insert(id);
    }
    for section in sections
        .iter()
        .filter(|section| section.section.role() == SectionRole::PsbGeometry)
    {
        let payload = section.region;
        let mut from = 0;
        while let Some(found) = find(payload, b"parent_feats\0", from) {
            let start = found + b"parent_feats\0".len();
            let Some(&psb::token::ARRAY_OPEN) = payload.get(start) else {
                from = start;
                continue;
            };
            let (count, mut cursor) = psb::complete_compact_int(payload, start + 1)
                .ok_or_else(|| CodecError::malformed("incomplete parent-feature count"))?;
            for _ in 0..count {
                let (id, next) = psb::packed_compact_int(payload, cursor)
                    .ok_or_else(|| CodecError::malformed("incomplete parent-feature entry"))?;
                if id != 0 {
                    ids.insert(id);
                }
                cursor = next;
            }
            from = start;
        }
    }
    Ok(ids)
}

fn topology_face_ids(ids: impl IntoIterator<Item = u32>) -> BTreeSet<u32> {
    let mut faces = BTreeSet::new();
    for id in ids {
        faces.insert(id);
    }
    faces
}

fn candidate_feature_ids(
    structural: &BTreeSet<u32>,
    additions: impl IntoIterator<Item = u32>,
) -> BTreeSet<u32> {
    let mut ids = BTreeSet::new();
    for id in structural {
        ids.insert(*id);
    }
    for id in additions {
        ids.insert(id);
    }
    ids
}

fn complete_feature_ids(
    mut structural: BTreeSet<u32>,
    additions: impl IntoIterator<Item = u32>,
) -> Vec<u32> {
    for id in additions {
        structural.insert(id);
    }
    let mut ordered = Vec::new();
    ordered.extend(structural);
    ordered
}

fn stored_operation_schema_class(
    operation: &FeatureOperation,
) -> Option<crate::feature::schema::SchemaClass> {
    use crate::feature::schema::SchemaClass;
    operation
        .root_schema_class()
        .or_else(|| match operation.kind.as_str() {
            "Hole" => Some(SchemaClass::Hole),
            "Round" | "Rundung" => Some(SchemaClass::Round),
            "Chamfer" => Some(SchemaClass::Chamfer),
            "Cut" => Some(SchemaClass::Cut),
            "Protrusion" => Some(SchemaClass::Protrusion),
            "Datum Plane" | "Bezugsebene" => Some(SchemaClass::DatumPlane),
            "Section" => Some(SchemaClass::Section),
            "Draft" | "Schräge" => Some(SchemaClass::Draft),
            "Surface Merge" => Some(SchemaClass::SurfaceMerge),
            _ => operation
                .recipe
                .resolved()
                .map(|recipe| match recipe.effect() {
                    feature::operations::FeatureRecipeEffect::Cut => SchemaClass::Cut,
                    feature::operations::FeatureRecipeEffect::Protrude => SchemaClass::Protrusion,
                }),
        })
}

fn registered_feature_schema_class(schema_class: crate::feature::schema::SchemaClass) -> bool {
    use crate::feature::schema::SchemaClass;
    matches!(
        schema_class,
        SchemaClass::Hole
            | SchemaClass::Round
            | SchemaClass::Chamfer
            | SchemaClass::Cut
            | SchemaClass::Protrusion
            | SchemaClass::DatumPlane
            | SchemaClass::Section
            | SchemaClass::Draft
            | SchemaClass::SurfaceMerge
            | SchemaClass::CoordinateSystem
    )
}

fn feature_row_has_model_identity(
    row: &FeatureRow,
    structural_ids: &std::collections::BTreeSet<u32>,
    operations: &[FeatureOperation],
    reference_names: &[FeatureReferenceName],
) -> bool {
    use crate::feature::schema::SchemaClass;
    structural_ids.contains(&row.feature_id)
        || operations.iter().any(|operation| {
            operation.feature_id == row.feature_id
                && (stored_operation_schema_class(operation) == row.root_schema_class
                    || (stored_operation_schema_class(operation).is_some()
                        && row.root_schema_class.is_some_and(|schema_class| {
                            !registered_feature_schema_class(schema_class)
                        })))
        })
        || reference_names.iter().any(|reference| {
            let Some(name) = std::str::from_utf8(&reference.name_bytes).ok() else {
                return false;
            };
            let numbered_family = |family: &str| {
                [" id ", " ID "].into_iter().any(|separator| {
                    name.strip_prefix(family)
                        .and_then(|suffix| suffix.strip_prefix(separator))
                        .and_then(|ordinal| ordinal.parse::<u32>().ok())
                        == Some(reference.feature_id)
                })
            };
            let named_datum = matches!(name, "Datum Plane" | "Bezugsebene")
                || numbered_family("Datum Plane")
                || numbered_family("Bezugsebene")
                || name.strip_prefix("DTM").is_some_and(|ordinal| {
                    !ordinal.is_empty() && ordinal.bytes().all(|byte| byte.is_ascii_digit())
                });
            reference.feature_id == row.feature_id
                && (row.root_schema_class == Some(SchemaClass::Section)
                    || (row.root_schema_class == Some(SchemaClass::DatumPlane) && named_datum)
                    || (row.root_schema_class == Some(SchemaClass::CoordinateSystem)
                        && name == "PRT_CSYS_DEF"))
        })
}

fn feature_entity_tables(
    sections: &[ScannedSection<'_>],
    feature_ids: &[u32],
    rows: &[SurfaceRow],
) -> Result<Vec<FeatureEntityTable>, CodecError> {
    let mut feature_ids_set = BTreeSet::new();
    for &feature_id in feature_ids {
        feature_ids_set.insert(feature_id);
    }
    let mut surface_ids = BTreeSet::new();
    for row in rows {
        surface_ids.insert(row.id);
    }
    collect_section_records_result(
        sections
            .iter()
            .filter(|section| section.section.name() == "AllFeatur"),
        |bytes| {
            Ok(feature::entity::entity_tables(
                bytes,
                &feature_ids_set,
                &surface_ids,
            ))
        },
        |table, base| {
            table.offset += base;
            for entry in &mut table.entries {
                entry.offset += base;
                entry.end_offset += base;
            }
        },
        |table| table.offset,
    )
}

fn feature_rows(sections: &[ScannedSection<'_>], feature_ids: &BTreeSet<u32>) -> Vec<FeatureRow> {
    let mut rows = Vec::new();
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "AllFeatur")
    {
        let section_bytes = section.region;
        let decoded = feature::rows::rows(section_bytes, feature_ids, section.section.offset());
        rows.extend(decoded);
    }
    rows.as_mut_slice().sort_by_key(|left| left.offset);
    rows
}

fn feature_entity_graph(
    sections: &[ScannedSection<'_>],
) -> Result<(Vec<FeatureEntity>, Vec<FeatureEntityReference>), CodecError> {
    let Some(section) = sections
        .iter()
        .find(|section| section.section.name() == "AllFeatur")
    else {
        return Ok((Vec::new(), Vec::new()));
    };
    let section_bytes = section.region;
    // The payload follows the `#<name>\n` section header. A section without
    // that newline carries no header, so the whole region is the payload.
    let header_length = find(section_bytes, b"\n", 0).map_or(0, |newline| newline + 1);
    let payload_start = section.section.offset() + header_length;
    let (mut entities, mut references) =
        feature::entity::entity_graph(&section_bytes[header_length..])?;
    for entity in &mut entities {
        entity.offset += payload_start;
    }
    for reference in &mut references {
        reference.offset += payload_start;
    }
    Ok((entities, references))
}

fn offset_feature_definition(definition: &mut FeatureDefinition, section_offset: usize) {
    definition.offset += section_offset;
    for frame in &mut definition.parameter_frames {
        frame.offset += section_offset;
    }
    for outline in &mut definition.outlines {
        outline.offset += section_offset;
    }
    if let Some(variables) = &mut definition.variables {
        variables.offset += section_offset;
        for row in &mut variables.rows {
            row.offset += section_offset;
        }
        variables.rows_end += section_offset;
    }
    if let Some(segments) = &mut definition.segments {
        segments.offset += section_offset;
        segments.rows.add_offset(section_offset);
    }
    if let Some(entities) = &mut definition.trim_entities {
        entities.offset += section_offset;
        for row in &mut entities.rows {
            row.offset += section_offset;
        }
    }
    if let Some(vertices) = &mut definition.trim_vertices {
        vertices.offset += section_offset;
        for row in &mut vertices.rows {
            row.offset += section_offset;
        }
    }
    if let Some(order) = &mut definition.order_table {
        order.offset += section_offset;
        for row in &mut order.rows {
            row.offset += section_offset;
        }
    }
    if let Some(section_3d) = &mut definition.section_3d {
        section_3d.offset += section_offset;
    }
    if let Some(dimensions) = &mut definition.dimensions {
        dimensions.offset += section_offset;
        for row in &mut dimensions.rows {
            row.offset += section_offset;
            if let Some(references) = &mut row.references {
                references.offset += section_offset;
                for reference in &mut references.rows {
                    reference.offset += section_offset;
                }
            }
        }
    }
    if let Some(relations) = &mut definition.relations {
        relations.offset += section_offset;
        for row in &mut relations.rows {
            row.offset += section_offset;
        }
        if let Some(end) = &mut relations.rows_end {
            *end += section_offset;
        }
        if let Some(table) = &mut relations.skamps {
            table.shift_offsets(section_offset);
        }
        if let Some(table) = &mut relations.triples {
            table.shift_offsets(section_offset);
        }
    }
    if let Some(saved) = &mut definition.saved_section {
        saved.offset += section_offset;
        for entity in &mut saved.entities {
            match entity {
                feature::definitions::FeatureSavedEntity::Line(line) => {
                    line.offset += section_offset;
                }
                feature::definitions::FeatureSavedEntity::Arc(arc) => arc.offset += section_offset,
                feature::definitions::FeatureSavedEntity::Circle(circle) => {
                    circle.offset += section_offset;
                }
                feature::definitions::FeatureSavedEntity::Conic(conic) => {
                    conic.offset += section_offset;
                }
                feature::definitions::FeatureSavedEntity::Spline(spline) => {
                    spline.offset += section_offset;
                }
                feature::definitions::FeatureSavedEntity::Dummy(dummy) => {
                    dummy.offset += section_offset;
                }
            }
        }
    }
}

fn feature_definitions_and_replays(
    sections: &[ScannedSection<'_>],
) -> Result<(Vec<FeatureDefinition>, Vec<FeatureDefinition>), CodecError> {
    let mut definitions = Vec::new();
    let mut replay_definitions = Vec::new();
    for section in sections.iter().filter(|section| {
        section.section.name() == "FeatDefs" || section.section.name() == "DEPDB_DATA"
    }) {
        let payload = section.region;
        let (decoded, replays) = if section.section.name() == "DEPDB_DATA" {
            (
                feature::definitions::depdb_definitions(payload)?,
                Vec::new(),
            )
        } else {
            feature::definitions::definitions_and_positional_replays(payload)?
        };
        definitions.extend(decoded.into_iter().map(|mut definition| {
            offset_feature_definition(&mut definition, section.section.offset());
            definition
        }));
        replay_definitions.extend(replays.into_iter().map(|mut definition| {
            offset_feature_definition(&mut definition, section.section.offset());
            definition
        }));
        if section.section.name() == "DEPDB_DATA" {
            let mut recipe_operations = feature::operations::operations(payload)
                .into_iter()
                .filter(|operation| operation.recipe.resolved().is_some());
            if let Some(operation) = recipe_operations
                .next()
                .filter(|_| recipe_operations.next().is_none())
            {
                if let Some(mut definition) = feature::definitions::depdb_section_definition(
                    payload,
                    Some(operation.feature_id),
                )? {
                    offset_feature_definition(&mut definition, section.section.offset());
                    if let Some(existing) = definitions
                        .iter_mut()
                        .find(|existing| existing.offset == definition.offset)
                    {
                        *existing = definition;
                    } else {
                        definitions.push(definition);
                    }
                }
            }
        }
    }
    definitions.as_mut_slice().sort_by_key(|left| left.offset);
    replay_definitions
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    Ok((definitions, replay_definitions))
}

#[cfg(test)]
fn feature_definitions(
    sections: &[ScannedSection<'_>],
) -> Result<Vec<FeatureDefinition>, CodecError> {
    Ok(feature_definitions_and_replays(sections)?.0)
}

fn feature_row_definitions(rows: &[FeatureRow]) -> Result<Vec<FeatureDefinition>, CodecError> {
    let mut definitions = Vec::new();
    for row in rows {
        let Some(mut definition) = feature::definitions::depdb_section_definition(&row.body, None)?
        else {
            continue;
        };
        offset_feature_definition(&mut definition, row.body_offset);
        definitions.push(definition);
    }
    definitions.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(definitions)
}

fn append_feature_definitions(
    definitions: &mut Vec<FeatureDefinition>,
    additions: Vec<FeatureDefinition>,
) {
    definitions.extend(additions);
}

fn claimed_definition_owners(definitions: &[FeatureDefinition]) -> BTreeSet<u32> {
    let mut owners = BTreeSet::new();
    for id in definitions
        .iter()
        .filter_map(|definition| definition.identity.owner_feature_id())
    {
        owners.insert(id);
    }
    owners
}

fn feature_geometry_tables(
    rows: &[FeatureRow],
    depdb_rows: &[FeatureRow],
) -> Result<Vec<FeatureGeometryTable>, CodecError> {
    let mut tables = feature::rows::geometry_tables(rows)?;
    let depdb_tables = feature::rows::geometry_tables(depdb_rows)?;
    tables.extend(depdb_tables);
    tables.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(tables)
}

fn feature_affected_ids(
    rows: &[FeatureRow],
    depdb_rows: &[FeatureRow],
    entity_tables: &[FeatureEntityTable],
) -> Vec<FeatureAffectedIds> {
    let mut records = feature::rows::affected_ids(rows, entity_tables);
    let depdb_records = feature::rows::affected_ids(depdb_rows, entity_tables);
    records.extend(depdb_records);
    records.as_mut_slice().sort_by_key(|left| left.offset);
    records
}

fn section_owner_ranges(
    sections: &[ScannedSection<'_>],
    feature_rows: &[FeatureRow],
) -> Result<Vec<(usize, usize)>, CodecError> {
    let mut ranges = Vec::new();
    ranges.extend(
        sections
            .iter()
            .filter(|section| section.section.name() == "DEPDB_DATA")
            .map(|section| (section.section.offset(), section.section.end())),
    );
    for row in feature_rows {
        let end = row
            .body_offset
            .checked_add(row.body.len())
            .ok_or_else(|| CodecError::malformed("feature owner range end exceeds usize"))?;
        ranges.push((row.body_offset, end));
    }
    Ok(ranges)
}

fn feature_reference_names(sections: &[ScannedSection<'_>]) -> Vec<FeatureReferenceName> {
    let mut records = Vec::new();
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "MdlRefInfo")
    {
        let section_bytes = section.region;
        let decoded = feature::operations::reference_names(section_bytes);
        records.extend(decoded.into_iter().map(|mut record| {
            record.offset += section.section.offset();
            record
        }));
    }
    records
}

fn feature_operation_states(
    sections: &[ScannedSection<'_>],
) -> Result<Vec<FeatureOperationState>, CodecError> {
    collect_section_records_result(
        sections.iter().filter(|section| {
            section.section.name() == "MdlStatus" || section.section.name() == "DEPDB_DATA"
        }),
        |bytes| Ok(feature::operations::operation_states(bytes)),
        |record, base| {
            record.offset += base;
        },
        |record| record.offset,
    )
}

fn model_dimensions(sections: &[ScannedSection<'_>]) -> Result<Vec<ModelDimension>, CodecError> {
    collect_section_records_result(
        sections
            .iter()
            .filter(|section| matches!(section.section.name(), "FullMData" | "BasFullData")),
        |bytes| Ok(feature::dimensions::dimensions(bytes)),
        |row, base| row.offset += base,
        |row| row.offset,
    )
}

fn depdb_recipe_rows(sections: &[ScannedSection<'_>]) -> Result<Vec<FeatureRow>, CodecError> {
    fn recipe_end(payload: &[u8], search_start: usize, recipe: FeatureRecipe) -> Option<usize> {
        let name = match recipe {
            FeatureRecipe::ProtrudeExtrude => b"protextrude\0".as_slice(),
            FeatureRecipe::CutExtrude => b"cutextrude\0",
            FeatureRecipe::ProtrudeRevolve => b"protrevolve\0",
            FeatureRecipe::CutRevolve => b"cutrevolve\0",
        };
        find(payload, name, search_start)?.checked_add(name.len())
    }

    let mut rows = Vec::new();
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "DEPDB_DATA")
    {
        let payload = section.region;
        let recipe_operations = feature::operations::operation_states(payload)
            .into_iter()
            .filter_map(|operation| {
                operation
                    .recipe
                    .candidate()
                    .map(|recipe| (operation, recipe))
            });
        let mut body_start = 0;
        for (operation, recipe) in recipe_operations {
            let Some(body_end) = recipe_end(payload, operation.offset, recipe) else {
                continue;
            };
            let Some(body_bytes) = payload
                .get(body_start..body_end)
                .filter(|bytes| bytes.len() >= 2)
            else {
                continue;
            };
            let body = body_bytes
                .to_vec()
                .try_into()
                .map_err(CodecError::malformed)?;
            rows.push(FeatureRow {
                feature_id: operation.feature_id,
                root_schema_class: operation.root_schema_class(),
                stream_offset: section.section.offset(),
                body,
                body_offset: section.section.offset() + body_start,
                offset: section.section.offset() + operation.offset,
            });
            body_start = body_end;
        }
    }
    rows.as_mut_slice().sort_by_key(|left| left.offset);
    Ok(rows)
}

fn geomlists_value(sections: &[ScannedSection<'_>], label: &[u8]) -> Option<u32> {
    let section = sections
        .iter()
        .find(|section| section.section.name() == "Geomlists")?;
    let payload = section.region;
    let value_offset = find(payload, label, 0)? + label.len();
    let (count, after) = psb::compact_int(payload, value_offset);
    (after > value_offset).then_some(count)
}

/// Read one scalar integer owned by the unique legacy `Sld_GeomDepend` root.
///
/// Legacy ASCII stores this metadata in the persistence object tree rather
/// than in a binary `Geomlists` section. Distinct complete values remain
/// unresolved; equal duplicate records are one value witness.
fn legacy_geom_depend_value(persistence: &legacy::Persistence, field_name: &str) -> Option<u32> {
    let mut values = persistence
        .integer_values
        .rows
        .iter()
        .filter(|record| record.name == field_name)
        .filter_map(|record| {
            let parent_id = record.parent?;
            let parent = persistence
                .objects
                .iter()
                .find(|object| object.offset == parent_id)?;
            (parent.name == "Sld_GeomDepend").then_some(())?;
            let legacy::NumericPayload::Scalar { value } = &record.payload else {
                return None;
            };
            u32::try_from(*value).ok()
        });
    let value = values.next()?;
    values.all(|other| other == value).then_some(value)
}

fn reference_scan(
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<ReferenceScan, CodecError> {
    let mut lines = Vec::new();
    let mut circles = Vec::new();
    let mut conics = Vec::new();
    let mut unresolved_conic_sections = BTreeSet::new();
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "MdlRefInfo")
    {
        let payload = section.region;
        for mut line in reference::lines(payload)
            .into_iter()
            .chain(reference::line3d_lines(payload))
        {
            line.offset += section.section.offset();
            lines.push(line);
        }
        for mut circle in reference::arc_z_circles(payload) {
            circle.offset += section.section.offset();
            circles.push(circle);
        }
        let mut unresolved_flip_prefix = false;
        let positional = reference::positional_conics(payload, &mut unresolved_flip_prefix)?;
        if unresolved_flip_prefix {
            unresolved_conic_sections.insert(section.section.offset());
            losses.push(crate::loss::CreoLossCode::ReferenceConicPrefixUnresolved.note(format!(
                "MdlRefInfo section at offset {} has an unresolved positional ellipse flip prefix; complete source section retained opaque",
                section.section.offset(),
            )));
        }
        for mut conic in reference::named_conics(payload)
            .into_iter()
            .chain(positional)
        {
            conic.offset += section.section.offset();
            conics.push(conic);
        }
    }
    let ellipses = reference::ellipse_carriers(&conics);
    Ok(ReferenceScan {
        unresolved_conic_sections,
        lines,
        circles,
        conics,
        ellipses,
    })
}

/// The unique component table across `NeuAsmSld` sections, or the component
/// features of a legacy ASCII file.
fn assembly_scan(
    sections: &[ScannedSection<'_>],
    legacy_ascii: Option<&LegacyAsciiFraming>,
) -> Option<assembly::Components> {
    if let Some(framing) = legacy_ascii {
        return assembly::features::component_features(&framing.persistence)
            .map(assembly::Components::Features);
    }
    let mut tables = sections
        .iter()
        .filter(|section| section.section.name() == "NeuAsmSld")
        .filter_map(|section| assembly::member_table(section.region)?.at(section.section.offset()));
    let table = tables.next()?;
    tables
        .next()
        .is_none()
        .then_some(assembly::Components::Table(table))
}

/// Copy outline planes and append positional planes without a matching outline.
fn placement_outline_planes(
    outline_planes: &[surface::OutlinePlane],
    positional_frame_planes: &[surface::OutlinePlane],
) -> Vec<surface::OutlinePlane> {
    let mut result = Vec::new();
    result.extend(outline_planes.iter().cloned());
    for plane in positional_frame_planes {
        if !outline_planes
            .iter()
            .any(|outline| outline.surface_id == plane.surface_id)
        {
            result.push(plane.clone());
        }
    }
    result
}

fn append_topology_rows(
    rows: &mut Vec<curve::CurveTopologyRow>,
    additional: impl ExactSizeIterator<Item = curve::CurveTopologyRow>,
) {
    rows.extend(additional);
    rows.as_mut_slice().sort_by_key(|left| left.offset);
    rows.dedup_by_key(|row| row.offset);
}

fn append_legacy_curve_witnesses(
    topology_rows: &mut Vec<curve::CurveTopologyRow>,
    pcurves: &mut Vec<curve::PcurveEndpoints>,
    legacy_topology_rows: &[curve::CurveTopologyRow],
    legacy_pcurves: &[curve::PcurveEndpoints],
) {
    append_topology_rows(topology_rows, legacy_topology_rows.iter().cloned());
    pcurves.extend(legacy_pcurves.iter().cloned());
    pcurves.as_mut_slice().sort_by_key(|left| left.offset);
    pcurves.dedup_by_key(|pcurve| pcurve.offset);
}

/// Parse a whole `.prt` byte image.
pub(crate) fn scan_bytes<'a>(
    ctx: &DecodeContext<'_>,
    data: impl Into<Cow<'a, [u8]>>,
) -> Result<ContainerScan<'a>, CodecError> {
    let mut data = data.into();
    if !looks_like_creo(&data) {
        return Err(CodecError::WrongFormat(
            "missing Creo #UGC:1 or #UGC:2 signature".into(),
        ));
    }

    let mut legacy_ascii = legacy_ascii_framing(&data)?;
    let mut expansion_losses = Vec::new();
    let mut directory_rows = Vec::new();
    if let Some(framing) = &legacy_ascii {
        directory_rows = legacy_directory_rows(&data, framing.banner_offset);
        if let Some(file) =
            legacy::compressed::expand(ctx, &data, framing.banner_offset, directory_rows.clone())?
        {
            directory_rows = file.rows;
            expansion_losses = file.losses;
            data = Cow::Owned(file.bytes);
        }
    }

    let version_line = line_at(&data, 0);
    let common_name = cmnm_model_name(&data).map(|(name, offset)| ModelName { name, offset });

    // The binary body begins after the ASCII header and TOC. Prefer the TOC end
    // marker; fall back to the header end; fall back to the magic line.
    let header_end = find(&data, UGC_HEADER_END, 0)
        .and_then(|p| find(&data, b"\n", p))
        .map(|nl| nl + 1);
    let toc_end = find(&data, TOC_START, 0)
        .and_then(|toc| find(&data, TOC_END, toc))
        .and_then(|p| find(&data, b"\n", p))
        .map(|nl| nl + 1);
    let body_start = toc_end.or(header_end).unwrap_or(0);

    let mut local_work_cap_losses = Vec::new();
    let sections = if legacy_ascii.is_some() {
        legacy_sections(&data, directory_rows)
    } else {
        toc_sections(&data, header_end.unwrap_or(0), &mut local_work_cap_losses)
    };
    let sections = if sections.is_empty() {
        scan_sections(&data, body_start)?
    } else {
        sections
    };
    if let Some(framing) = &mut legacy_ascii {
        let scopes = legacy_scope_ranges(&data, framing, &sections);
        framing.persistence = legacy::scan(&data, scopes)?;
    }
    let mut model_name = legacy_ascii
        .is_some()
        .then(|| common_name.clone())
        .flatten();
    if model_name.is_none() {
        if let Some((name, offset)) = legacy_ascii
            .as_ref()
            .and_then(|framing| framing.persistence.model_name())
        {
            model_name = Some(ModelName { name, offset });
        }
    }
    if model_name.is_none() {
        if let Some((name, offset)) = legacy_ascii.as_ref().and_then(|framing| {
            let manufacturing = version_line
                .split_ascii_whitespace()
                .nth(1)
                .is_some_and(|kind| kind.split('/').next() == Some("MFG_ASSEM"));
            framing.persistence.first_source_model_name().or_else(|| {
                manufacturing
                    .then(|| framing.persistence.sole_dependency_name())
                    .flatten()
            })
        }) {
            model_name = Some(ModelName { name, offset });
        }
    }
    let expanded_sections = expanded_sections(ctx, &data, &sections, &mut expansion_losses)?;
    let all_sections = sections;
    let mut readable_sections = Vec::new();
    if !expansion_losses.is_empty() {
        for section in &all_sections {
            if !expansion_losses
                .iter()
                .any(|loss| loss.section_offset == section.section.offset())
            {
                readable_sections.push(section.clone());
            }
        }
    }
    let sections = if expansion_losses.is_empty() {
        all_sections.as_slice()
    } else {
        readable_sections.as_slice()
    };
    let primitives = scan_primitives(ctx, &expanded_sections)?;
    let references = reference_scan(sections, &mut local_work_cap_losses)?;
    let assembly = assembly_scan(sections, legacy_ascii.as_ref());
    let layout = identify_layout(&data, &all_sections, legacy_ascii);
    if model_name.is_none() && !matches!(layout, Layout::LegacyAscii(_)) {
        if let Some((name, offset)) = native_model_name(sections) {
            model_name = Some(ModelName { name, offset });
        }
    }
    if model_name.is_none() {
        model_name.clone_from(&common_name);
    }
    let legacy_ascii = layout.legacy_ascii();
    let legacy_geometry = legacy_ascii
        .map(|framing| crate::legacy_geometry::scan(&framing.persistence))
        .transpose()?
        .unwrap_or_default();
    let legacy_rounds = legacy_ascii
        .map(|framing| {
            crate::legacy_feature::scan(&framing.persistence, &legacy_geometry.topology_rows)
        })
        .unwrap_or_default();
    let mut unowned_physical_geometry = BTreeSet::new();
    let model_geometry_sections = model_geometry_sections(sections, &mut unowned_physical_geometry);
    let census = geom_census(sections)?;
    let unit_heap_name = expanded_sections
        .iter()
        .find(|section| section.name.contains("UnitSystemDef_L03"))
        .and_then(|section| crate::double_xar::unit_length_name(&section.data));
    let unit_heap_name_mm = unit_heap_name.as_deref().and_then(unit_length_name_mm);
    let unit_heap_scale_metres = primitives
        .double_xar_tables
        .iter()
        .find(|table| table.section_name.contains("UnitSystemDef_L03"))
        .and_then(|table| table.entries.first())
        .and_then(crate::double_xar::DoubleXarSlot::value)
        .filter(|metres| metres.is_finite() && *metres > 0.0);
    let unit_heap_scale_mm = unit_heap_scale_metres
        .map(|metres| metres * 1000.0)
        .filter(|millimetres| millimetres.is_finite() && *millimetres > 0.0);
    let mut heap_conflict = None;
    let unit_heap_scale = match (unit_heap_name_mm, unit_heap_scale_mm) {
        (Some(name_mm), Some(scale_mm)) => {
            let largest = name_mm.abs().max(scale_mm.abs()).max(1.0);
            if (name_mm - scale_mm).abs() > EPS_UNIT_HEAP_NAME_SCALE * largest {
                heap_conflict = Some(UnitHeapConflict {
                    name: unit_heap_name.unwrap_or_default(),
                    name_mm,
                    scale_metres: unit_heap_scale_metres.unwrap_or(scale_mm / 1000.0),
                });
            }
            Some(scale_mm)
        }
        (Some(name_mm), None) => Some(name_mm),
        (None, Some(scale_mm)) => Some(scale_mm),
        (None, None) => None,
    }
    .filter(|millimetres| millimetres.is_finite() && *millimetres > 0.0)
    .and_then(cadmpeg_ir::scalar::PositiveReal::new);
    let mut unit_heap_conflict = None;
    let principal_unit = match binary_principal_unit(&data) {
        BinaryUnitSelection::Selected(unit) => Some(unit),
        BinaryUnitSelection::Absent | BinaryUnitSelection::Unsupported => {
            if let Some(unit) =
                legacy_ascii.and_then(|framing| framing.persistence.principal_unit_system())
            {
                Some(unit)
            } else if let Some(scale) = unit_heap_scale {
                unit_heap_conflict = heap_conflict;
                Some(unit_system_from_length_scale_mm(scale))
            } else {
                None
            }
        }
        BinaryUnitSelection::Conflicting => None,
    };
    let family_table = family_table(&data, sections);
    let legacy_family_table =
        legacy_ascii.and_then(|framing| crate::legacy_family::parse(&framing.persistence));
    let general_tolerance = match legacy_ascii {
        Some(framing) => crate::general_tolerance::from_text(&framing.persistence),
        None => crate::general_tolerance::from_binary(
            sections
                .iter()
                .filter(|section| section.section.name() == "BasicData")
                .map(|section| section.region),
        ),
    };
    let nonvisible_geometry_sections = nonvisible_geometry_sections(sections);
    let loop_array_sections = loop_array_sections(
        &model_geometry_sections,
        &nonvisible_geometry_sections,
        sections,
    );
    let loop_arrays = loop_array_scan(&loop_array_sections);
    let (nonvisible_rows_per_section, mut nonvisible_surface_rows) =
        surface_rows_per_section(&nonvisible_geometry_sections, &mut local_work_cap_losses);
    nonvisible_surface_rows.extend(legacy_geometry.nonvisible_rows);
    nonvisible_surface_rows
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    let (model_rows_per_section, mut surface_rows) =
        surface_rows_per_section(&model_geometry_sections, &mut local_work_cap_losses);
    surface_rows.extend(legacy_geometry.rows);
    let surface_row_owners = collect_section_records_result(
        model_geometry_sections.iter(),
        |bytes| Ok(crate::surface::owners::row_owners(bytes)),
        |record, base| record.offset += base,
        |record| record.offset,
    )?;
    surface_rows.as_mut_slice().sort_by_key(|left| left.offset);
    let quilt_roots: Vec<u32> = model_geometry_sections
        .iter()
        .flat_map(|section| crate::surface::owners::quilt_geometry_roots(section.region))
        .collect();
    // A quilt's next-surface chain can cross an active-datum row before returning to visible rows.
    let active_datum_rows: Vec<SurfaceRow> = sections
        .iter()
        .filter(|section| section.section.name() == "ActDatums")
        .flat_map(|section| {
            let base = section.section.offset();
            surface::rows(section.region)
                .into_iter()
                .map(move |mut row| {
                    row.offset += base;
                    row
                })
        })
        .collect();
    let quilt_geometry_ids =
        crate::surface::owners::quilt_geometry_ids(&quilt_roots, &surface_rows, &active_datum_rows);
    let (cross_rows_per_section, cross_section_surface_rows) =
        cross_section_surface_rows_per_section(sections, &mut local_work_cap_losses);
    let (_, nonvisible_surface_parameters) = surface_parameters_for_section_rows(
        ctx,
        nonvisible_geometry_sections.iter(),
        &nonvisible_rows_per_section,
        &mut local_work_cap_losses,
    )?;
    let (model_params_per_section, surface_parameters) = surface_parameters_for_section_rows(
        ctx,
        model_geometry_sections.iter(),
        &model_rows_per_section,
        &mut local_work_cap_losses,
    )?;
    let (cross_params_per_section, cross_section_surface_parameters) =
        surface_parameters_for_section_rows(
            ctx,
            cross_sections(sections),
            &cross_rows_per_section,
            &mut local_work_cap_losses,
        )?;
    let nonvisible_surface_contours = surface_contours_for_section_rows(
        ctx,
        nonvisible_geometry_sections.iter(),
        &nonvisible_rows_per_section,
        &mut local_work_cap_losses,
    )?;
    let surface_contours = surface_contours_for_section_rows(
        ctx,
        model_geometry_sections.iter(),
        &model_rows_per_section,
        &mut local_work_cap_losses,
    )?;
    let cross_section_surface_contours = surface_contours_for_section_rows(
        ctx,
        cross_sections(sections),
        &cross_rows_per_section,
        &mut local_work_cap_losses,
    )?;
    let tabulated_cylinder_curve_replays =
        tabulated_cylinder_curve_replays(&model_geometry_sections)?;
    let plane_local_systems = plane_local_systems_for_section_data(
        ctx,
        model_geometry_sections.iter(),
        &model_rows_per_section,
        &model_params_per_section,
        &mut local_work_cap_losses,
    )?;
    let cross_section_plane_local_systems = plane_local_systems_for_section_data(
        ctx,
        cross_sections(sections),
        &cross_rows_per_section,
        &cross_params_per_section,
        &mut local_work_cap_losses,
    )?;
    let plane_envelopes = plane_envelopes_for_section_rows(
        ctx,
        model_geometry_sections.iter(),
        &model_rows_per_section,
        &mut local_work_cap_losses,
        &plane_local_systems,
        true,
        |_| true,
    )?;
    let cross_section_plane_envelopes = plane_envelopes_for_section_rows(
        ctx,
        cross_sections(sections),
        &cross_rows_per_section,
        &mut local_work_cap_losses,
        &cross_section_plane_local_systems,
        false,
        |_| true,
    )?;
    let outline_planes = surface::placed_outline_planes(&plane_envelopes, &plane_local_systems);
    let positional_frame_planes =
        surface::positional_frame_planes(&surface_parameters, &surface_rows);
    let placement_outline_planes =
        placement_outline_planes(&outline_planes, &positional_frame_planes);
    let cross_section_outline_planes = surface::placed_outline_planes(
        &cross_section_plane_envelopes,
        &cross_section_plane_local_systems,
    );
    let surface_prototype_count = surface_prototype_count(&model_geometry_sections);
    let mut nonvisible_prototype_refusals = crate::lane_refusal::LaneRefusals::new();
    let nonvisible_surface_prototype_records = surface_prototype_records(
        ctx,
        &nonvisible_geometry_sections,
        &mut nonvisible_prototype_refusals,
    )?;
    let mut prototype_refusals = crate::lane_refusal::LaneRefusals::new();
    let surface_prototype_records =
        surface_prototype_records(ctx, &model_geometry_sections, &mut prototype_refusals)?;
    let nonvisible_curve_prototypes = curve_prototypes(&nonvisible_geometry_sections)?;
    let curve_prototypes = curve_prototypes(&model_geometry_sections)?;
    let cross_section_curve_prototypes = cross_section_curve_prototypes(sections)?;
    let mut curve_expressions = curve_expressions(
        ctx,
        sections,
        model_name
            .as_ref()
            .and_then(|model| relation_model_name(&model.name)),
    )?;
    let datum_boundary_planes = datum_boundary_planes(ctx, sections, &mut local_work_cap_losses)?;
    let datum_cylinders = datum_cylinders(ctx, sections, &mut local_work_cap_losses)?;
    let unique_datum_cylinders =
        crate::decode::uniqueness::UniqueById::new(&datum_cylinders, |cylinder| cylinder.id);
    let topology_face_ids = topology_face_ids(
        nonvisible_surface_rows
            .iter()
            .chain(surface_rows.iter())
            .map(|row| row.id)
            .chain(
                datum_boundary_planes
                    .iter()
                    .filter(|plane| {
                        plane.admitted(
                            &datum_boundary_planes,
                            &surface_rows,
                            &nonvisible_surface_rows,
                            &datum_cylinders,
                        )
                    })
                    .map(|plane| plane.row.id)
                    .chain(
                        datum_cylinders
                            .iter()
                            .filter(|cylinder| unique_datum_cylinders.get(cylinder.id).is_some())
                            .map(|cylinder| cylinder.id),
                    ),
            ),
    );
    let nonvisible_curve_sections =
        curve_sections(&nonvisible_geometry_sections, &topology_face_ids);
    let model_curve_sections = curve_sections(&model_geometry_sections, &topology_face_ids);
    let nonvisible_curve_parameters = curve_parameters(ctx, &nonvisible_curve_sections)?;
    let curve_parameters = curve_parameters(ctx, &model_curve_sections)?;
    let nonvisible_curve_topology_rows = curve_topology_rows(&nonvisible_curve_sections)?;
    let mut curve_topology_rows = curve_topology_rows(&model_curve_sections)?;
    let curve_prototype_topology = curve_prototype_topology(&model_geometry_sections)?;
    let prototype_topology_rows = curve::prototype_topology_rows(
        &curve_prototypes,
        &curve_prototype_topology,
        &curve_topology_rows,
        &topology_face_ids,
    );
    append_topology_rows(
        &mut curve_topology_rows,
        prototype_topology_rows.into_iter(),
    );
    let cross_section_curve_rows = cross_section_curve_rows(ctx, sections)?;
    let mut pcurves = curve::pcurve_endpoints(
        &curve_parameters,
        &curve_topology_rows,
        &mut local_work_cap_losses,
    );
    let mut two_chart_scan =
        two_chart_pcurves_with_modes(ctx, &model_curve_sections, &mut local_work_cap_losses)?;
    if matches!(layout, Layout::LegacyAscii(_)) {
        append_legacy_curve_witnesses(
            &mut curve_topology_rows,
            &mut pcurves,
            &legacy_geometry.topology_rows,
            &legacy_geometry.pcurves,
        );
        two_chart_scan.samples = legacy_geometry.two_chart_pcurves;
    }
    let fc_curve_coordinates = curve::fc_coordinates(&curve_parameters);
    let fc05_circles = curve::fc05_circles(&curve_parameters);
    let fc05_cylinder_cap_pairs =
        curve::fc05_cylinder_cap_pairs(&fc05_circles, &curve_topology_rows, &surface_rows);
    let prototype_pcurves =
        prototype_pcurves(&model_geometry_sections, &mut local_work_cap_losses)?;
    let bound_prototype_pcurves =
        curve::bind_prototype_pcurves(&prototype_pcurves, &curve_prototype_topology);
    let scoped_nonvisible_topology_rows = topology::scoped_nonvisible_successors(
        &curve_topology_rows,
        &nonvisible_curve_topology_rows,
        &curve_parameters,
        &nonvisible_curve_parameters,
    );
    let joined_topology_rows: Vec<_> = curve_topology_rows
        .iter()
        .chain(&scoped_nonvisible_topology_rows)
        .cloned()
        .collect();
    let (half_edges, loops) = topology::build(&joined_topology_rows)?;
    let vertex_orbits = topology::vertex_orbits(&half_edges)?;
    let mut face_components = topology::face_components(&curve_topology_rows)?;
    topology::extend_component_curves(&mut face_components, &joined_topology_rows);
    let datum_planes = datum_planes(sections, &mut local_work_cap_losses)?;
    let feature_operation_states = feature_operation_states(sections)?;
    let model_dimensions = model_dimensions(sections)?;
    let feature_operations = feature::operations::project_states(&feature_operation_states);
    let feature_reference_names = feature_reference_names(sections);
    let structural_feature_ids =
        structural_feature_ids(sections, &surface_rows, &curve_topology_rows)?;
    let candidate_feature_ids = candidate_feature_ids(
        &structural_feature_ids,
        feature_operations
            .iter()
            .map(|operation| operation.feature_id)
            .chain(
                feature_reference_names
                    .iter()
                    .map(|reference| reference.feature_id),
            ),
    );
    let mut feature_rows = feature_rows(sections, &candidate_feature_ids);
    feature_rows.retain(|row| {
        feature_row_has_model_identity(
            row,
            &structural_feature_ids,
            &feature_operations,
            &feature_reference_names,
        )
    });
    let feature_ids = complete_feature_ids(
        structural_feature_ids,
        feature_rows.iter().map(|row| row.feature_id),
    );
    let feature_round_replay_scalars = feature::rows::round_replay_scalars(&feature_rows);
    let feature_choices = feature::rows::choices(&feature_rows)?;
    let feature_choice_fields = feature::rows::choice_fields(&feature_choices)?;
    let depdb_recipe_rows = depdb_recipe_rows(sections)?;
    let feature_geometry_tables = feature_geometry_tables(&feature_rows, &depdb_recipe_rows)?;
    let feature_loop_history_entries =
        feature::rows::loop_history_entries(&feature_rows, &feature_geometry_tables)?;
    let feature_entity_tables = feature_entity_tables(sections, &feature_ids, &surface_rows)?;
    let feature_affected_ids =
        feature_affected_ids(&feature_rows, &depdb_recipe_rows, &feature_entity_tables);
    let feature_replay_affected_ids = feature::rows::replay_affected_ids(&feature_rows)?;
    let surface_merge_replay_affected_ids =
        feature::rows::surface_merge_replay_affected_ids(&feature_rows, &feature_affected_ids)?;
    let feature_loop_restore_directions = feature::rows::loop_restore_directions(&feature_rows);
    let nonvisible_plane_envelopes = plane_envelopes_for_section_rows(
        ctx,
        nonvisible_geometry_sections.iter(),
        &nonvisible_rows_per_section,
        &mut local_work_cap_losses,
        &[],
        true,
        |_| true,
    )?;
    let (feature_definitions, raw_replay_definitions) = feature_definitions_and_replays(sections)?;
    let feature_definitions =
        feature::definitions::bind_definition_owners(feature_definitions, &feature_geometry_tables);
    let mut feature_definitions = feature::definitions::bind_trimmed_definition_owners(
        feature_definitions,
        &feature_entity_tables,
    );
    append_feature_definitions(
        &mut feature_definitions,
        feature_row_definitions(&feature_rows)?,
    );
    feature_definitions
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    let claimed_definition_owners = claimed_definition_owners(&feature_definitions);
    let replay_definitions = feature::definitions::bind_replay_definition_owners(
        raw_replay_definitions,
        &feature_entity_tables,
        &claimed_definition_owners,
    );
    let replay_definitions =
        feature::definitions::bind_definition_owners(replay_definitions, &feature_geometry_tables);
    append_feature_definitions(&mut feature_definitions, replay_definitions);
    feature_definitions
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    let section_owner_ranges = section_owner_ranges(sections, &feature_rows)?;
    let feature_definitions =
        feature::definitions::name_definitions_by_owner(feature::definitions::bind_section_owners(
            feature_definitions,
            &feature_operations,
            &section_owner_ranges,
        ));
    let mut relation_dimension_symbols = ExternalRelationSymbols::default();
    for dimension in feature_definitions
        .iter()
        .filter_map(|definition| definition.dimensions.as_ref())
        .flat_map(|table| table.rows.iter())
    {
        let value = dimension
            .value
            .resolved()
            .and_then(|value| match dimension.unit() {
                feature::definitions::DimensionUnit::Radians => {
                    cadmpeg_ir::scalar::FiniteReal::new(value.to_degrees())
                        .map(CurveExpressionValue::Angle)
                }
                feature::definitions::DimensionUnit::Millimeters => {
                    cadmpeg_ir::scalar::FiniteReal::new(value).map(CurveExpressionValue::Length)
                }
                feature::definitions::DimensionUnit::SchemaDefined => {
                    cadmpeg_ir::scalar::FiniteReal::new(value).map(CurveExpressionValue::Number)
                }
            });
        let name = format!("d{}", dimension.external_id);
        relation_dimension_symbols.observe(name, value);
    }
    curve::reevaluate_expression_records(
        ctx,
        &mut curve_expressions,
        model_name
            .as_ref()
            .and_then(|model| relation_model_name(&model.name)),
        &relation_dimension_symbols,
    )?;
    let feature_revolution_extents =
        feature::rows::revolution_extents(&feature_rows, &model_dimensions);
    let feature_section_transforms = placement::resolve(
        &feature_definitions,
        &placement::PlacementSources {
            datums: &datum_planes,
            surface_rows: &surface_rows,
            model_planes: &plane_local_systems,
            outline_planes: &placement_outline_planes,
            plane_envelopes: &plane_envelopes,
            surface_parameters: &surface_parameters,
            geometry_tables: &feature_geometry_tables,
            affected_ids: &feature_affected_ids,
        },
        &feature_entity_tables,
    );
    let (feature_entities, feature_entity_references) = feature_entity_graph(sections)?;
    let declared_body_count = geomlists_value(sections, b"n_bodies\0");
    let first_quilt_ptr = geomlists_value(sections, b"first_quilt_ptr\0").or_else(|| {
        legacy_ascii
            .and_then(|framing| legacy_geom_depend_value(&framing.persistence, "first_quilt_ptr"))
    });

    // The `Cow` takes the bytes here, so the scan's borrowed regions end and
    // the framing keeps the owned sections.
    let mut retained_sections = Vec::new();
    for section in all_sections {
        retained_sections.push(section.section);
    }

    Ok(ContainerScan {
        framing: FramingScan {
            data,
            version_line,
            model_name,
            common_name,
            sections: retained_sections,
            expanded_sections,
            expansion_losses,
            local_work_cap_losses,
            unowned_physical_geometry,
            layout,
            census,
            principal_unit,
            unit_heap_conflict,
            family_table,
            legacy_family_table,
            general_tolerance,
            declared_body_count,
            first_quilt_ptr,
        },
        primitives,
        references,
        assembly,
        surfaces: SurfaceScan {
            withheld_cone_origin_surface_ids: BTreeSet::new(),
            withheld_cone_origin_curve_ids: BTreeSet::new(),
            withheld_cap_surface_ids: BTreeSet::new(),
            withheld_cap_curve_ids: BTreeSet::new(),
            rows: surface_rows,
            nonvisible_rows: nonvisible_surface_rows,
            row_owners: surface_row_owners,
            quilt_geometry_ids,
            cross_section_rows: cross_section_surface_rows,
            parameters: surface_parameters,
            nonvisible_parameters: nonvisible_surface_parameters,
            cross_section_parameters: cross_section_surface_parameters,
            contours: surface_contours,
            nonvisible_contours: nonvisible_surface_contours,
            cross_section_contours: cross_section_surface_contours,
            prototype_count: surface_prototype_count,
            prototype_records: surface_prototype_records,
            nonvisible_prototype_records: nonvisible_surface_prototype_records,
            prototype_field_refusals: prototype_refusals.take_records(),
            nonvisible_prototype_field_refusals: nonvisible_prototype_refusals.take_records(),
            legacy_chart_signs: crate::legacy_geometry::LegacyChartSigns::new(
                &legacy_geometry.carriers,
            ),
            legacy_carriers: legacy_geometry.carriers,
        },
        planes: PlaneScan {
            datum_boundary_planes,
            local_systems: plane_local_systems,
            cross_section_local_systems: cross_section_plane_local_systems,
            envelopes: plane_envelopes,
            nonvisible_envelopes: nonvisible_plane_envelopes,
            cross_section_envelopes: cross_section_plane_envelopes,
            outlines: outline_planes,
            positional_frames: positional_frame_planes,
            cross_section_outlines: cross_section_outline_planes,
            datums: datum_planes,
            datum_cylinders,
        },
        curves: CurveScan {
            tabulated_cylinder_replays: tabulated_cylinder_curve_replays,
            prototypes: curve_prototypes,
            nonvisible_prototypes: nonvisible_curve_prototypes,
            cross_section_prototypes: cross_section_curve_prototypes,
            expressions: curve_expressions,
            parameters: curve_parameters,
            nonvisible_parameters: nonvisible_curve_parameters,
            pcurves,
            two_chart_pcurves: two_chart_scan.samples,
            angular_two_chart_curve_ids: two_chart_scan.angular_ids,
            legacy_compatible_angular_curve_ids: two_chart_scan.legacy_compatible_ids,
            ambiguous_two_chart_curve_ids: two_chart_scan.ambiguous_ids,
            fc_coordinates: fc_curve_coordinates,
            fc05_circles,
            fc05_cylinder_cap_pairs,
            prototype_pcurves,
            prototype_topology: curve_prototype_topology,
            bound_prototype_pcurves,
            topology_rows: curve_topology_rows,
            nonvisible_topology_rows: nonvisible_curve_topology_rows,
            scoped_nonvisible_topology_rows,
            cross_section_rows: cross_section_curve_rows,
        },
        topology: TopologyScan {
            half_edges,
            loops,
            face_components,
            vertices: vertex_orbits.vertices,
            half_edge_vertex_incidence: vertex_orbits.incidence,
            unstatable_vertex_orbits: vertex_orbits.unstatable_orbits,
        },
        loop_arrays,
        features: FeatureScan {
            ids: feature_ids,
            rows: feature_rows,
            round_replay_scalars: feature_round_replay_scalars,
            depdb_recipe_rows,
            choices: feature_choices,
            choice_fields: feature_choice_fields,
            geometry_tables: feature_geometry_tables,
            loop_history_entries: feature_loop_history_entries,
            affected_ids: feature_affected_ids,
            replay_affected_ids: feature_replay_affected_ids,
            surface_merge_replay_affected_ids,
            loop_restore_directions: feature_loop_restore_directions,
            revolution_extents: feature_revolution_extents,
            definitions: feature_definitions,
            section_transforms: feature_section_transforms,
            operation_states: feature_operation_states,
            operations: feature_operations,
            reference_names: feature_reference_names,
            entities: feature_entities,
            entity_references: feature_entity_references,
            entity_tables: feature_entity_tables,
            legacy_rounds: legacy_rounds.rounds,
            dimensions: model_dimensions,
        },
        plane_candidates: crate::decode::analytic::planes::PlaneCandidateMemo::default(),
    })
}

fn scan_primitives(
    ctx: &DecodeContext<'_>,
    expanded_sections: &[ExpandedSection],
) -> Result<PrimitiveScan, CodecError> {
    let mut double_xar_tables = Vec::new();
    let mut primitive_scalar_arrays = Vec::new();
    let mut primitive_triangle_strips = Vec::new();
    let mut conflicting_triangle_strip_representation_count = 0usize;
    let mut primitive_namespace_seen = false;
    for section in expanded_sections {
        let tables = crate::double_xar::tables(ctx, &section.name, &section.data)?;
        for table in tables {
            double_xar_tables.push(ModelDoubleXarTable {
                section_name: section.name.clone(),
                section_source_offset: section.source_offset,
                expanded_offset: table.offset,
                body_offset: table.body_offset,
                logical_count: table.logical_count,
                entries: table.entries,
            });
        }
        if section.name == "SolidPrimdata" {
            if primitive_namespace_seen {
                return Err(CodecError::malformed(
                    "duplicate SolidPrimdata identity namespace",
                ));
            }
            primitive_namespace_seen = true;
            let arrays = primdata::scalar_arrays(&section.data);
            primitive_scalar_arrays.extend(arrays);
            let scan = primdata::triangle_strips(&section.data);
            primitive_triangle_strips.extend(scan.strips);
            conflicting_triangle_strip_representation_count +=
                scan.conflicting_representation_count;
        }
    }
    Ok(PrimitiveScan {
        double_xar_tables,
        scalar_arrays: primitive_scalar_arrays,
        triangle_strips: primitive_triangle_strips,
        conflicting_triangle_strip_representation_count,
    })
}

fn cross_sections<'a, 'data>(
    sections: &'a [ScannedSection<'data>],
) -> impl Iterator<Item = &'a ScannedSection<'data>> {
    sections.iter().filter(|section| {
        section.section.name() == "Xsections"
            && find(section.region, b"Sld_Xsections\0", 0).is_some()
    })
}

fn collect_section_records_result<'a, 'data: 'a, T>(
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    decode: impl FnMut(&'a [u8]) -> Result<Vec<T>, CodecError>,
    relocate: impl Fn(&mut T, usize),
    offset: impl Fn(&T) -> usize,
) -> Result<Vec<T>, CodecError> {
    collect_relocated_records(
        sections.map(|section| (section.section.offset(), section.region)),
        decode,
        relocate,
        offset,
    )
}

/// Decode each section and move its records from section to file offsets.
fn collect_relocated_records<S, T>(
    sections: impl Iterator<Item = (usize, S)>,
    mut decode: impl FnMut(S) -> Result<Vec<T>, CodecError>,
    relocate: impl Fn(&mut T, usize),
    offset: impl Fn(&T) -> usize,
) -> Result<Vec<T>, CodecError> {
    let mut records = Vec::new();
    for (base, section) in sections {
        let decoded = decode(section)?;
        records.extend(decoded.into_iter().map(|mut record| {
            relocate(&mut record, base);
            record
        }));
    }
    records.as_mut_slice().sort_by_key(|left| offset(left));
    Ok(records)
}

/// The container scan of an in-tree fixture that states its own extents.
///
/// Only tests use it. A refusal is a defect in the fixture, so it fails the
/// test rather than returning a shortened scan.
#[cfg(test)]
pub(crate) fn scan_bytes_ok<'a>(data: impl Into<Cow<'a, [u8]>>) -> ContainerScan<'a> {
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let data = data.into();
    let (ctx, _) =
        cadmpeg_core::decode::DecodeContext::from_root_bytes(data.as_ref(), &arena, &policy)
            .expect("the fixture fits the test decode context");
    match scan_bytes(&ctx, data.clone()) {
        Ok(scan) => scan,
        Err(refusal) => panic!("the fixture states a section past its own end: {refusal}"),
    }
}

/// Return whether a thumbnail section contains a JPEG start marker.
pub(crate) fn has_thumbnail(scan: &ContainerScan) -> bool {
    for section in scan
        .framing
        .sections
        .iter()
        .filter(|s| s.role() == SectionRole::Thumbnail)
    {
        let Some(raw) = section_region(&scan.framing.data, section) else {
            continue;
        };
        // The `#<name>\n` header precedes the payload.
        let payload_start = section.raw_name.len() + 2;
        let raw_is_compressed = raw
            .get(payload_start..)
            .is_some_and(|payload| payload.starts_with(UNIX_COMPRESS_MAGIC));
        let expanded_carries_jpeg = expanded_section_for(scan, section)
            .is_some_and(|expanded| find(&expanded.data, JPEG_MAGIC, 0).is_some());
        let carries_jpeg = if raw_is_compressed {
            expanded_carries_jpeg
        } else {
            find(raw, JPEG_MAGIC, 0).is_some() || expanded_carries_jpeg
        };
        if carries_jpeg {
            return true;
        }
    }
    false
}

/// Build a codec-neutral summary of the sections, layout, and namespace census.
pub(crate) fn summarize(
    scan: &ContainerScan,
    classification: crate::dialect::DialectClassification,
) -> ContainerSummary {
    let mut entries = Vec::new();
    for s in &scan.framing.sections {
        let mut attributes = BTreeMap::new();
        let offset = s.stored.map_or(s.offset(), |stored| stored.offset);
        attributes.insert("offset".to_owned(), format!("{offset}"));
        if s.raw_name != s.name() {
            attributes.insert("raw_name".to_owned(), s.raw_name.clone());
        }
        let expanded = expanded_section_for(scan, s);
        let compressed = section_region(&scan.framing.data, s)
            .and_then(|region| region.get(s.raw_name.len() + 2..))
            .is_some_and(|payload| payload.starts_with(UNIX_COMPRESS_MAGIC));
        if let Some(expanded) = expanded {
            attributes.insert(
                "expanded_payload_size".to_owned(),
                format!("{}", expanded.data.len()),
            );
        }
        let name = s.name().to_owned();
        entries.push(ContainerEntry {
            name,
            role: s.role().into(),
            storage: if let Some(stored) = s.stored {
                EntryStorage::Compressed {
                    method: CompressionMethod::UnixCompress,
                    stored: Some(cadmpeg_core::decode::u64_from_index(stored.length)),
                    expanded: Some(cadmpeg_core::decode::u64_from_index(s.length())),
                }
            } else if compressed {
                EntryStorage::Compressed {
                    method: CompressionMethod::UnixCompress,
                    stored: Some(cadmpeg_core::decode::u64_from_index(s.length())),
                    expanded: expanded.map(|expanded| {
                        cadmpeg_core::decode::u64_from_index(
                            expanded.data.len() + s.raw_name.len() + 2,
                        )
                    }),
                }
            } else {
                EntryStorage::verbatim(
                    VerbatimLabel::None,
                    cadmpeg_core::decode::u64_from_index(s.length()),
                )
            },
            attributes,
        });
    }

    let notes = notes(scan);
    let mut losses = Vec::new();
    for message in &scan.framing.expansion_losses {
        let message = message.message.clone();
        losses.push(crate::loss::CreoLossCode::CompressedSectionUnexpanded.note(message));
    }
    if let Some(loss) = classification.loss() {
        losses.push(loss);
    }

    ContainerSummary::classified(
        cadmpeg_core::dialect::DialectLayers::of(classification.into_matched()),
        cadmpeg_ir::ContainerKind::Psb,
        entries,
        losses,
        notes,
    )
}

/// Build the diagnostic notes shared by inspection and decode reports.
pub(crate) fn notes(scan: &ContainerScan) -> Vec<String> {
    fn push_note(notes: &mut Vec<String>, value: impl std::fmt::Display) {
        let value = format!("{value}");
        notes.push(value);
    }
    struct OptionalCount<T>(Option<T>);
    impl<T: std::fmt::Display> std::fmt::Display for OptionalCount<T> {
        fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            match &self.0 {
                Some(value) => write!(f, "{value}"),
                None => f.write_str("n/a"),
            }
        }
    }
    let mut notes = Vec::new();
    push_note(
        &mut notes,
        format_args!("PSB container: {}", scan.framing.version_line),
    );
    push_note(
        &mut notes,
        format_args!(
            "layout: {}; {} section(s) enumerated",
            scan.framing.layout.token(),
            scan.framing.sections.len()
        ),
    );
    if let Some(name) = &scan.framing.model_name {
        push_note(&mut notes, format_args!("native model name: {}", name.name));
    }
    if let Some(legacy) = scan.framing.layout.legacy_ascii() {
        let release = legacy.product_release.as_deref().unwrap_or("unspecified");
        let continuation_count = legacy.persistence.continuation_count();
        push_note(
            &mut notes,
            format_args!(
                "legacy ASCII persistence: schema {}; product release {release}; {} attribute \
             declarations, {} resolved values, {continuation_count} continuation rows in {} scopes",
                legacy.schema,
                legacy.persistence.declaration_count(),
                legacy.persistence.value_count(),
                legacy.persistence.scopes.len(),
            ),
        );
        if legacy.persistence.unresolved_value_count() != 0
            || legacy.persistence.conflicting_declaration_count() != 0
        {
            push_note(
                &mut notes,
                format_args!(
                "legacy ASCII structural gaps: {} unresolved values, {} conflicting declarations",
                legacy.persistence.unresolved_value_count(),
                legacy.persistence.conflicting_declaration_count(),
            ),
            );
        }
    }

    match (
        scan.framing.census.srf_array_count,
        scan.framing.census.crv_array_count,
    ) {
        (None, None) => {
            push_note(
                &mut notes,
                "no VisibGeom srf_array/crv_array count header was located",
            );
        }
        (srf, crv) => {
            push_note(
                &mut notes,
                format_args!(
                    "VisibGeom namespace census: srf_array={}, crv_array={} (byte-backed count \
                 headers; per-instance row geometry is not decoded)",
                    OptionalCount(srf),
                    OptionalCount(crv),
                ),
            );
        }
    }

    if has_thumbnail(scan) {
        push_note(
            &mut notes,
            "THMB_IMG_MAIN carries a JPEG preview (excluded from geometry)",
        );
    }
    if !scan.framing.expanded_sections.is_empty() {
        push_note(
            &mut notes,
            format_args!(
                "expanded {} Unix-compress section payload(s) with TOC-validated output lengths",
                scan.framing.expanded_sections.len()
            ),
        );
    }

    push_note(
        &mut notes,
        "container-level enumeration; `decode` preserves PSB geometry sections as unknown records \
         and transfers only carriers whose model-space placement is complete",
    );

    notes
}

#[cfg(test)]
mod feature_row_definition_tests {
    use super::{feature_row_has_model_identity, structural_feature_ids, toc_sections};
    use crate::curve::CurveTopologyRow;
    use crate::feature;
    use crate::feature::operations::{FeatureOperation, FeatureRecipe, FeatureReferenceName};
    use crate::feature::rows::FeatureRow;
    use crate::test_support::surface_row;

    fn feature_row_definitions(rows: &[FeatureRow]) -> Vec<super::FeatureDefinition> {
        super::feature_row_definitions(rows).expect("feature row definitions admitted")
    }

    fn section_owner_ranges(
        sections: &[super::ScannedSection<'_>],
        rows: &[FeatureRow],
    ) -> Vec<(usize, usize)> {
        super::section_owner_ranges(sections, rows).expect("section owner ranges admitted")
    }

    #[test]
    fn surface_and_curve_generators_are_structural_feature_identities() {
        let surface = surface_row(12, crate::surface::SurfaceKind::Plane, 40, 0);
        let curve = CurveTopologyRow {
            id: 45,
            type_byte: 8,
            feature_id: 41,
            directions: [1, 0xf6],
            faces: [std::num::NonZeroU32::new(12), std::num::NonZeroU32::new(13)],
            next_edges: [45, 45],
            offset: 0,
        };

        assert_eq!(
            structural_feature_ids(&[], &[surface], &[curve])
                .expect("structural feature ids admitted"),
            std::collections::BTreeSet::from([40, 41])
        );
    }

    #[test]
    fn zero_width_toc_has_no_rows() {
        let data = b"#UGC_TOC 2 18446744073709551615 0#\n";

        assert!(toc_sections(data, 0, &mut Vec::new()).is_empty());
    }

    #[test]
    fn stored_feature_identities_require_compatible_allfeatur_rows() {
        let operation = FeatureOperation {
            feature_id: 42,
            kind: crate::feature::operations::OperationKind::Stored("Round".to_string()),
            name: crate::feature::operations::OperationName::Stored {
                bytes: b"Round id 42".to_vec(),
                keyword: crate::feature::operations::IdKeyword::Id,
            },
            recipe: crate::feature::operations::RecipeResolution::None,
            display_state_conflict: false,
            depdb: None,
            offset: 0,
        };
        let reference = FeatureReferenceName {
            feature_id: 73,
            name_bytes: b"SKETCH_1".to_vec(),
            own_reference_id: 9,
            reference_type: 1,
            offset: 0,
        };
        let datum_reference = FeatureReferenceName {
            feature_id: 87,
            name_bytes: b"Datum Plane id 87".to_vec(),
            own_reference_id: 10,
            reference_type: 1,
            offset: 0,
        };

        let row = |feature_id, root_schema_class| FeatureRow {
            feature_id,
            root_schema_class: Some(crate::feature::schema::SchemaClass::from(root_schema_class)),
            stream_offset: 0,
            body: vec![0; 2].try_into().expect("row body"),
            body_offset: 0,
            offset: 0,
        };
        let structural = std::collections::BTreeSet::new();

        assert!(feature_row_has_model_identity(
            &row(42, 913),
            &structural,
            std::slice::from_ref(&operation),
            std::slice::from_ref(&reference),
        ));
        assert!(!feature_row_has_model_identity(
            &row(42, 923),
            &structural,
            std::slice::from_ref(&operation),
            std::slice::from_ref(&reference),
        ));
        assert!(feature_row_has_model_identity(
            &row(73, 926),
            &structural,
            &[operation],
            &[reference],
        ));
        assert!(feature_row_has_model_identity(
            &row(87, 923),
            &structural,
            &[],
            std::slice::from_ref(&datum_reference),
        ));
        assert!(!feature_row_has_model_identity(
            &row(87, 911),
            &structural,
            &[],
            &[datum_reference],
        ));
    }

    #[test]
    fn embedded_section_definition_retains_separate_history_feature_owner() {
        let row = FeatureRow {
            feature_id: 42,
            root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
            stream_offset: 100,
            body: b"prefix gsec2d_ptr\0\xe0\x0aname\0S2D0002\0"
                .to_vec()
                .try_into()
                .expect("row body"),
            body_offset: 120,
            offset: 118,
        };

        let definitions = feature_row_definitions(&[row]);

        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0].identity.id(), 2);
        assert_eq!(definitions[0].identity.owner_feature_id(), None);
        assert_eq!(definitions[0].offset, 127);
    }

    #[test]
    fn embedded_section_definition_uses_the_bounded_feature_row_for_chain_binding() {
        let row = FeatureRow {
            feature_id: 247,
            root_schema_class: Some(crate::feature::schema::SchemaClass::Protrusion),
            stream_offset: 100,
            body: b"prefix gsec2d_ptr\0\xe0\x0aname\0S2D0002\0\
                    \xe0\x00gsec3d_ptr\0\xf1\xe3\
                    \xe0\x01plane_id\0\x80\xf9\
                    \xe0\x00p_saved_result\0"
                .to_vec()
                .try_into()
                .expect("row body"),
            body_offset: 120,
            offset: 118,
        };
        let definitions = feature_row_definitions(std::slice::from_ref(&row));
        let operation = |feature_id, recipe, offset| FeatureOperation {
            feature_id,
            kind: crate::feature::operations::OperationKind::Stored(String::new()),
            name: crate::feature::operations::OperationName::Derived,
            recipe: crate::feature::operations::RecipeResolution::from(recipe),
            display_state_conflict: false,
            depdb: None,
            offset,
        };

        assert_eq!(definitions.len(), 1);
        assert_eq!(definitions[0].identity.owner_feature_id(), None);
        assert_eq!(
            definitions[0]
                .section_3d
                .as_ref()
                .and_then(|section| section.sketch_plane_entity_id),
            Some(249)
        );

        let definitions = {
            feature::definitions::bind_section_owners(
                definitions,
                &[
                    operation(247, Some(FeatureRecipe::ProtrudeRevolve), 10),
                    operation(248, None, 20),
                ],
                &section_owner_ranges(&[], &[row]),
            )
        };

        assert_eq!(definitions[0].identity.id(), 2);
        assert_eq!(definitions[0].identity.owner_feature_id(), Some(247));
    }
}

#[cfg(test)]
mod tests;
