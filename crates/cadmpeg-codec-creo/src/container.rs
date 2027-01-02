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

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::container::ContainerRole;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};

use cadmpeg_core::bytes::find_from as find;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::ids::Identity;

use crate::assembly;
use crate::compress::{expand_lzw_section, SectionExpansionLoss, UNIX_COMPRESS_MAGIC};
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
use crate::reference::{
    self, ReferenceCircle, ReferenceConic, ReferenceEllipse, ReferenceLine, UnreadRow,
};
use crate::surface::{
    self, OutlinePlane, PlaneEnvelopeRecord, PlaneLocalSystem, PrototypeFieldRefusal,
    SurfaceContourRecord, SurfaceParameterRecord, SurfacePrototypeRecord, SurfaceRow,
    TabulatedCylinderCurveReplay,
};
use crate::topology::{
    self, FaceComponent, HalfEdge, HalfEdgeVertexIncidence, Loop, TopologicalVertex,
};

const MAGIC: &[u8] = b"#UGC:2";
const LEGACY_MAGIC: &[u8] = b"#UGC:1";

const UGC_HEADER_END: &[u8] = b"#-END_OF_UGC_HEADER";
const TOC_START: &[u8] = b"#UGC_TOC";
const TOC_END: &[u8] = b"#END_OF_TOC_HEADER";
const LEGACY_OBJECT_START: &[u8] = b"#P_OBJECT ";
const LEGACY_OBJECT_END: &[u8] = b"#END_OF_P_OBJECT";
const LEGACY_BANNER_START: &[u8] = b"#Pro/ENGINEER";
/// JPEG SOI magic, marking the `THMB_IMG_MAIN` preview payload (never geometry).
use cadmpeg_ir::assets::JPEG_MAGIC;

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

const VISIBGEOM: &str = "VisibGeom";
const PRINCIPAL_UNIT_ID: &[u8] = b"_principal_sys_units_id\0";
const EPS_UNIT_SCALE_AGREEMENT: f64 = 1.0e-12;
const EPS_UNIT_HEAP_NAME_SCALE: f64 = 1.0e-9;

/// The persistence layout families ([spec §1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)). Dispatched structurally, not per-file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Layout {
    Nd,
    Depdb,
    LegacyAscii(Box<LegacyAsciiFraming>),
    Unknown(UnknownLayout),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum UnknownLayout {
    DepdbRootMissing,
    NoDiscriminant,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LegacyAsciiFraming {
    pub(crate) schema: String,
    pub(crate) product_release: Option<String>,
    banner_offset: usize,
    object_offset: usize,
    pub(crate) persistence: legacy::Persistence,
}

impl Layout {
    pub(crate) fn legacy_ascii(&self) -> Option<&LegacyAsciiFraming> {
        match self {
            Self::LegacyAscii(framing) => Some(framing),
            Self::Nd | Self::Depdb | Self::Unknown(_) => None,
        }
    }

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
    pub(crate) raw_name: String,
    offset: usize,
    length: usize,
    expanded_length: Option<usize>,
    stored: Option<StoredRegion>,
}

#[derive(Debug, Clone)]
pub(crate) struct ScannedSection<'a> {
    pub(crate) section: Section,
    region: &'a [u8],
    scalars: std::sync::OnceLock<crate::scalar::ScalarCache>,
}

impl ScannedSection<'_> {
    fn scalars(&self) -> &crate::scalar::ScalarCache {
        self.scalars
            .get_or_init(|| crate::scalar::ScalarCache::from_section(self.region))
    }
}

impl Section {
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

    pub(crate) fn offset(&self) -> usize {
        self.offset
    }

    pub(crate) fn length(&self) -> usize {
        self.length
    }

    pub(crate) fn stored(&self) -> Option<StoredRegion> {
        self.stored
    }

    pub(crate) fn end(&self) -> usize {
        checked_offset_sum(self.offset, self.length)
    }

    pub(crate) fn contains(&self, offset: usize) -> bool {
        (self.offset()..self.end()).contains(&offset)
    }

    pub(crate) fn name(&self) -> &str {
        normalize_name(&self.raw_name)
    }

    pub(crate) fn role(&self) -> SectionRole {
        classify(self.name())
    }
}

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

#[derive(Debug, Clone)]
pub(crate) struct ExpandedSection {
    pub(crate) name: String,
    pub(crate) source_offset: usize,
    pub(crate) compressed_length: usize,
    pub(crate) data: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct ModelDoubleXarTable {
    pub(crate) section_name: String,
    pub(crate) section_source_offset: usize,
    pub(crate) expanded_offset: usize,
    pub(crate) body_offset: usize,
    pub(crate) logical_count: usize,
    pub(crate) entries: Vec<crate::double_xar::DoubleXarSlot>,
}

#[derive(Debug, Clone, Default)]
pub(crate) struct GeomCensus {
    pub(crate) srf_array_count: Option<u32>,
    pub(crate) crv_array_count: Option<u32>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FamilyTablePointer {
    /// Explicit `e1` null pointer.
    Null,
    /// Canonical `f7` entity reference to a driver table.
    Entity(u32),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FamilyTableRecord {
    pub(crate) pointer: FamilyTablePointer,
    pub(crate) offset: usize,
}

pub(crate) struct ContainerScan<'a> {
    pub(crate) framing: FramingScan<'a>,
    pub(crate) primitives: PrimitiveScan,
    pub(crate) references: ReferenceScan,
    pub(crate) assembly: Option<assembly::Components>,
    pub(crate) drawing: Option<crate::drawing::DrawingScan>,
    pub(crate) surfaces: SurfaceScan,
    pub(crate) planes: PlaneScan,
    pub(crate) curves: CurveScan,
    pub(crate) topology: TopologyScan,
    pub(crate) loop_arrays: LoopArrayScan,
    pub(crate) features: FeatureScan,
    pub(crate) plane_candidates: crate::plane::PlaneCandidateMemo,
    pub(crate) surface_arrays: crate::surface::SurfaceArrayMemo,
}

#[derive(Clone)]
pub(crate) struct ModelName {
    pub(crate) name: String,
    pub(crate) offset: usize,
}

pub(crate) struct SectionPartFailure {
    pub(crate) kind: &'static str,
    pub(crate) section_offset: usize,
    pub(crate) section_end: usize,
    pub(crate) cause: cadmpeg_ir::unknown::part::Cause,
    pub(crate) message: String,
}

fn first_section_span(
    sections: &[ScannedSection<'_>],
    names: &[&str],
    data_len: usize,
) -> (String, usize, usize) {
    sections
        .iter()
        .find(|section| names.contains(&section.section.name()))
        .map_or_else(
            || ("container".to_owned(), 0, data_len),
            |section| {
                (
                    section.section.name().to_owned(),
                    section.section.offset(),
                    section.section.end(),
                )
            },
        )
}

fn run_section_part<T>(
    ctx: &DecodeContext<'_>,
    kind: &'static str,
    (section_name, section_offset, section_end): (&str, usize, usize),
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    failures: &mut Vec<SectionPartFailure>,
    decode: impl FnOnce() -> Result<T, CodecError>,
) -> Result<Option<T>, CodecError> {
    match ctx.run_part(decode)? {
        Ok(value) => Ok(Some(value)),
        Err(error) => {
            let cause = match error {
                CodecError::ResourceLimit(_) => cadmpeg_ir::unknown::part::Cause::Undecoded,
                _ => cadmpeg_ir::unknown::part::Cause::Unreadable,
            };
            let message = format!(
                "section `{section_name}` at offset {section_offset} ({kind}): {error}; skipped"
            );
            losses.push(crate::loss::CreoLossCode::ContainerCensus.note(message.clone()));
            failures.push(SectionPartFailure {
                kind,
                section_offset,
                section_end,
                cause,
                message,
            });
            Ok(None)
        }
    }
}

pub(crate) struct FramingScan<'a> {
    pub(crate) data: Cow<'a, [u8]>,
    /// The magic/version header line, ASCII, trimmed.
    pub(crate) version_line: String,
    pub(crate) model_name: Option<ModelName>,
    pub(crate) common_name: Option<ModelName>,
    pub(crate) sections: Vec<Section>,
    pub(crate) expanded_sections: Vec<ExpandedSection>,
    pub(crate) expansion_losses: Vec<SectionExpansionLoss>,
    pub(crate) part_failures: Vec<SectionPartFailure>,
    pub(crate) local_work_cap_losses: Vec<cadmpeg_ir::report::loss::LossNote>,
    pub(crate) unowned_physical_geometry: BTreeSet<usize>,
    pub(crate) layout: Layout,
    pub(crate) census: GeomCensus,
    pub(crate) principal_unit: Option<legacy::PrincipalUnitSystem>,
    pub(crate) unit_heap_conflict: Option<UnitHeapConflict>,
    pub(crate) binary_unit_conflict: bool,
    pub(crate) family_table: Option<FamilyTableRecord>,
    pub(crate) legacy_family_table: Option<crate::legacy_family::FamilyTable>,
    pub(crate) general_tolerance: Option<Result<crate::general_tolerance::Record, &'static str>>,
    /// The stated accuracy of the stored geometry, in the source length unit.
    pub(crate) model_accuracy: Option<cadmpeg_ir::scalar::PositiveReal>,
    pub(crate) declared_body_count: Option<u32>,
    pub(crate) first_quilt_ptr: Option<u32>,
    pub(crate) solid_geometry_root: Option<u32>,
}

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
            self.scale_metres * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get()
        )
    }
}

pub(crate) struct PrimitiveScan {
    pub(crate) double_xar_tables: Vec<ModelDoubleXarTable>,
    pub(crate) scalar_arrays: Vec<PrimitiveScalarArray>,
    pub(crate) triangle_strips: Vec<PrimitiveTriangleStrip>,
    pub(crate) conflicting_triangle_strips: Vec<usize>,
    pub(crate) unread_triangle_strips: Vec<usize>,
}

#[derive(Default)]
pub(crate) struct ReferenceScan {
    /// Offsets of the sections with a row that does not read.
    pub(crate) unread_sections: BTreeSet<usize>,
    pub(crate) lines: Vec<ReferenceLine>,
    pub(crate) circles: Vec<ReferenceCircle>,
    pub(crate) conics: Vec<ReferenceConic>,
    pub(crate) ellipses: Vec<ReferenceEllipse>,
}

pub(crate) struct SurfaceScan {
    pub(crate) withheld_cone_origin_surface_ids: BTreeSet<u32>,
    pub(crate) withheld_cone_origin_curve_ids: BTreeSet<u32>,
    pub(crate) withheld_cap_surface_ids: BTreeSet<u32>,
    pub(crate) withheld_cap_curve_ids: BTreeSet<u32>,
    pub(crate) rows: Vec<SurfaceRow>,
    pub(crate) nonvisible_rows: Vec<SurfaceRow>,
    pub(crate) row_owners: Vec<crate::surface::owners::SurfaceRowOwner>,
    pub(crate) quilt_geometry_ids: BTreeSet<u32>,
    /// Face identifiers of each unused quilt beside a legacy solid root.
    pub(crate) quilt_bodies: Vec<BTreeSet<u32>>,
    pub(crate) cross_section_rows: Vec<SurfaceRow>,
    pub(crate) parameters: Vec<SurfaceParameterRecord>,
    pub(crate) nonvisible_parameters: Vec<SurfaceParameterRecord>,
    pub(crate) cross_section_parameters: Vec<SurfaceParameterRecord>,
    pub(crate) contours: Vec<SurfaceContourRecord>,
    pub(crate) nonvisible_contours: Vec<SurfaceContourRecord>,
    pub(crate) cross_section_contours: Vec<SurfaceContourRecord>,
    pub(crate) prototype_count: usize,
    pub(crate) prototype_records: Vec<SurfacePrototypeRecord>,
    pub(crate) nonvisible_prototype_records: Vec<SurfacePrototypeRecord>,
    pub(crate) prototype_field_refusals: Vec<PrototypeFieldRefusal>,
    pub(crate) nonvisible_prototype_field_refusals: Vec<PrototypeFieldRefusal>,
    pub(crate) legacy_carriers: Vec<crate::legacy_geometry::LegacySurfaceCarrier>,
    pub(crate) legacy_chart_signs: crate::legacy_geometry::LegacyChartSigns,
}

impl SurfaceScan {
    pub(crate) fn withholds_curve_charts(&self, curve_id: u32) -> bool {
        self.withheld_cap_curve_ids.contains(&curve_id)
            || self.withheld_cone_origin_curve_ids.contains(&curve_id)
    }
}

pub(crate) struct PlaneScan {
    pub(crate) nonvisible_frames: Vec<crate::datum::plane_frames::StoredPlane>,
    pub(crate) datum_boundary_planes: Vec<crate::datum::boundary_planes::BoundaryPlane>,
    pub(crate) local_systems: Vec<PlaneLocalSystem>,
    pub(crate) cross_section_local_systems: Vec<PlaneLocalSystem>,
    pub(crate) envelopes: Vec<PlaneEnvelopeRecord>,
    pub(crate) nonvisible_envelopes: Vec<PlaneEnvelopeRecord>,
    pub(crate) cross_section_envelopes: Vec<PlaneEnvelopeRecord>,
    pub(crate) outlines: Vec<OutlinePlane>,
    pub(crate) positional_frames: Vec<OutlinePlane>,
    pub(crate) cross_section_outlines: Vec<OutlinePlane>,
    pub(crate) datums: Vec<DatumPlaneRecord>,
    pub(crate) datum_frames: Vec<crate::datum::plane_frames::StoredPlane>,
    pub(crate) datum_cylinders: Vec<DatumCylinder>,
}

pub(crate) struct CurveScan {
    pub(crate) tabulated_cylinder_replays: Vec<TabulatedCylinderCurveReplay>,
    pub(crate) prototypes: Vec<CurvePrototype>,
    pub(crate) nonvisible_prototypes: Vec<CurvePrototype>,
    pub(crate) cross_section_prototypes: Vec<CurvePrototype>,
    pub(crate) expressions: Vec<CurveExpressionRecord>,
    pub(crate) parameters: Vec<CurveParameterRecord>,
    pub(crate) nonvisible_parameters: Vec<CurveParameterRecord>,
    pub(crate) pcurves: Vec<PcurveEndpoints>,
    pub(crate) two_chart_pcurves: Vec<TwoChartPcurveSamples>,
    pub(crate) cap_chart_pcurves: Vec<TwoChartPcurveSamples>,
    pub(crate) angular_two_chart_curve_ids: BTreeSet<u32>,
    pub(crate) legacy_compatible_angular_curve_ids: BTreeSet<u32>,
    pub(crate) ambiguous_two_chart_curve_ids: BTreeSet<u32>,
    pub(crate) fc_coordinates: Vec<FcCurveCoordinates>,
    pub(crate) fc05_circles: Vec<Fc05Circle>,
    pub(crate) fc05_cylinder_cap_pairs: Vec<Fc05CylinderCapPair>,
    pub(crate) prototype_pcurves: Vec<PrototypePcurveEndpoints>,
    pub(crate) prototype_topology: Vec<CurvePrototypeTopology>,
    pub(crate) bound_prototype_pcurves: Vec<BoundPrototypePcurve>,
    pub(crate) topology_rows: Vec<CurveTopologyRow>,
    pub(crate) nonvisible_topology_rows: Vec<CurveTopologyRow>,
    pub(crate) scoped_nonvisible_topology_rows: Vec<CurveTopologyRow>,
    pub(crate) cross_section_rows: Vec<DepdbCurveRow>,
}

pub(crate) struct CurveVisibility {
    pub(crate) curve: &'static cadmpeg_ir::ids::IdentityNamespace,
    pub(crate) edge: &'static cadmpeg_ir::ids::IdentityNamespace,
    pub(crate) section: &'static str,
}

impl CurveScan {
    /// The only visible topology row with `id`; an id on two rows names neither.
    pub(crate) fn topology_row(&self, id: u32) -> Option<&CurveTopologyRow> {
        cadmpeg_core::decode::exactly_one(self.topology_rows.iter().filter(|row| row.id == id))
    }

    pub(crate) fn joined_topology_rows(&self) -> impl Iterator<Item = &CurveTopologyRow> {
        self.topology_rows
            .iter()
            .chain(&self.scoped_nonvisible_topology_rows)
    }

    pub(crate) fn is_nonvisible_curve(&self, curve_id: u32) -> bool {
        self.scoped_nonvisible_topology_rows
            .iter()
            .any(|row| row.id == curve_id)
            && !self.topology_rows.iter().any(|row| row.id == curve_id)
    }
    pub(crate) fn visibility(&self, curve_id: u32) -> &'static CurveVisibility {
        const VISIBGEOM: CurveVisibility = CurveVisibility {
            curve: &crate::identity::VISIBGEOM_CURVE,
            edge: &crate::identity::VISIBGEOM_EDGE,
            section: "VisibGeom",
        };
        const NOVISGEOM: CurveVisibility = CurveVisibility {
            curve: &crate::identity::NOVISGEOM_CURVE,
            edge: &crate::identity::NOVISGEOM_EDGE,
            section: "NovisGeom",
        };
        if self.is_nonvisible_curve(curve_id) {
            &NOVISGEOM
        } else {
            &VISIBGEOM
        }
    }

    pub(crate) fn legacy_two_chart_paths(&self) -> impl Iterator<Item = &TwoChartPcurveSamples> {
        self.two_chart_pcurves
            .iter()
            .filter(|path| !self.angular_two_chart_curve_ids.contains(&path.curve_id))
    }
}

pub(crate) struct TopologyScan {
    pub(crate) half_edges: Vec<HalfEdge>,
    pub(crate) loops: Vec<Loop>,
    pub(crate) face_components: Vec<FaceComponent>,
    pub(crate) vertices: Vec<TopologicalVertex>,
    pub(crate) half_edge_vertex_incidence: Vec<HalfEdgeVertexIncidence>,
    pub(crate) unstatable_vertex_orbits: Vec<crate::topology::HalfEdgeId>,
    curve_end_faces: std::cell::OnceCell<crate::topology::CurveEndFaces>,
}

impl TopologyScan {
    pub(crate) fn curve_end_faces(&self) -> &crate::topology::CurveEndFaces {
        self.curve_end_faces.get_or_init(|| {
            crate::topology::CurveEndFaces::new(
                &self.vertices,
                &self.half_edges,
                &self.half_edge_vertex_incidence,
            )
        })
    }
}

pub(crate) struct FeatureScan {
    pub(crate) ids: Vec<u32>,
    pub(crate) rows: Vec<FeatureRow>,
    pub(crate) round_replay_scalars: Vec<crate::feature::rows::FeatureRoundReplayScalar>,
    pub(crate) depdb_recipe_rows: Vec<FeatureRow>,
    pub(crate) choices: Vec<FeatureChoice>,
    pub(crate) choice_fields: Vec<FeatureChoiceField>,
    pub(crate) geometry_tables: Vec<FeatureGeometryTable>,
    pub(crate) loop_history_entries: Vec<FeatureLoopHistoryEntry>,
    pub(crate) affected_ids: Vec<FeatureAffectedIds>,
    pub(crate) replay_affected_ids: Vec<FeatureReplayAffectedIds>,
    pub(crate) surface_merge_replay_affected_ids:
        Vec<crate::feature::rows::FeatureSurfaceMergeAffectedIds>,
    pub(crate) loop_restore_directions: Vec<FeatureLoopRestoreDirection>,
    pub(crate) revolution_extents: Vec<FeatureRevolutionExtent>,
    pub(crate) definitions: Vec<FeatureDefinition>,
    pub(crate) section_transforms: Vec<FeatureSectionTransform>,
    pub(crate) operation_states: Vec<FeatureOperationState>,
    pub(crate) operations: Vec<FeatureOperation>,
    pub(crate) reference_names: Vec<FeatureReferenceName>,
    pub(crate) entities: Vec<FeatureEntity>,
    pub(crate) entity_references: Vec<FeatureEntityReference>,
    pub(crate) entity_tables: Vec<FeatureEntityTable>,
    pub(crate) legacy_rounds: Vec<crate::legacy_feature::LegacyRoundFeature>,
    pub(crate) dimensions: Vec<ModelDimension>,
    pub(crate) hole_places: Vec<crate::feature::hole_places::HolePlace>,
    pub(crate) copies: Vec<crate::feature::definitions::copies::FeatureCopy>,
}

/// Whether a byte prefix is a Creo PSB `.prt`: `#UGC:1` and `#UGC:2` are
/// container signature ([spec §2.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)). Detection is magic-based, never
/// extension-based, because `.prt` is shared with Siemens NX ([spec §1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)).
pub(crate) fn looks_like_creo(prefix: &[u8]) -> bool {
    prefix.starts_with(MAGIC) || prefix.starts_with(LEGACY_MAGIC)
}

fn checked_offset_sum(offset: usize, base: usize) -> usize {
    let shifted = offset.checked_add(base);
    assert!(shifted.is_some(), "Creo section offset overflow");
    if let Some(shifted) = shifted {
        shifted
    } else {
        offset
    }
}

fn add_offset(offset: &mut usize, base: usize) {
    *offset = checked_offset_sum(*offset, base);
}

fn line_at(data: &[u8], start: usize) -> String {
    let end = find(data, b"\n", start).unwrap_or(data.len());
    let bytes = &data[start..end];
    let mut line = String::from_utf8_lossy(bytes).into_owned();
    let Some(leading) = line.len().checked_sub(line.trim_start().len()) else {
        return line;
    };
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
        | "FullMData" | "Dwg_Drawing" => SectionRole::ModelData,
        "THMB_IMG_MAIN" => SectionRole::Thumbnail,
        "NeuPrtSld"
        | "NeuAsmSld"
        | "SolidPersistTable"
        | "SolidPrimdata"
        | "DEPDB_DATA"
        | "UnitSystemDef_L03"
        | "PDMTrail_L03"
        | "ActEntity"
        | "MdlStatus"
        | "MdlRefInfo"
        | "DispCntrl"
        | "ColorSchemeInfo"
        | "LargeText"
        | "BasicText"
        | "IdsGenInfoDb"
        | "Dwg_Models"
        | "Dwg_Objects"
        | "Dwg_MasterRep"
        | "DwgData"
        | "DrawingPersistTable"
        | "SldIntPrtMap" => SectionRole::Metadata,
        _ => SectionRole::Opaque,
    }
}

/// Enumerate binary sections from `body_start` to EOF by the `\n#<name>\n`
/// header rule ([spec §2.1](https://github.com/cadmpeg/cadmpeg/blob/main/docs/formats/creo_prt.md#1-container)). A candidate header is accepted only when its name is
/// a printable run and is not one of the header/TOC framing markers.
struct SectionPartLog<'a> {
    losses: &'a mut Vec<cadmpeg_ir::report::loss::LossNote>,
    failures: &'a mut Vec<SectionPartFailure>,
}

fn scan_sections(data: &[u8], body_start: usize) -> Vec<ScannedSection<'_>> {
    let mut hits: Vec<(usize, String)> = Vec::new();
    let mut directory_names: Option<(usize, BTreeSet<&[u8]>)> = None;
    let mut i = body_start;
    if let Some(preceding_byte) = body_start.checked_sub(1) {
        i = preceding_byte;
    }
    while let Some(next_i) = i.checked_add(1).filter(|&n| n < data.len()) {
        let toc_delimited = data[i] == 0xf1 && data[next_i] == b'#';
        if !toc_delimited && (data[i] != b'\n' || data[next_i] != b'#') {
            i = next_i;
            continue;
        }
        let hash_off = next_i;
        let Some(name_start) = next_i.checked_add(1) else {
            break;
        };
        let Some(nl) = find(data, b"\n", name_start) else {
            break;
        };
        let name_bytes = &data[name_start..nl];
        i = nl;
        if !is_section_name(name_bytes) {
            continue;
        }
        let Ok(name) = std::str::from_utf8(name_bytes) else {
            continue;
        };
        if FRAMING_NAMES.contains(&name) {
            continue;
        }
        if toc_delimited {
            let directory_end = hits.first().map_or(body_start, |(offset, _)| *offset);
            let Some(directory) = data.get(..directory_end) else {
                continue;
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
        let end = idx
            .checked_add(1)
            .and_then(|next| hits.get(next))
            .map_or(data.len(), |(next, _)| *next);
        let name = raw.to_owned();
        sections.extend(Section::scan(name, *hdr_off, end, None, data));
    }
    sections
}

fn toc_sections<'a>(
    data: &'a [u8],
    header_base: usize,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<ScannedSection<'a>> {
    let mut sections = Vec::new();
    let visited = cadmpeg_core::decode::WorkBudget::new(data.len());
    let mut toc_from = 0;
    while let Some(toc_offset) = find(data, TOC_START, toc_from) {
        let Some(next_from) = toc_offset.checked_add(TOC_START.len()) else {
            break;
        };
        toc_from = next_from;
        let Some(line_end) = find(data, b"\n", toc_offset) else {
            break;
        };
        if line_end
            .checked_sub(toc_offset)
            .is_none_or(|len| !visited.charge_by(len))
        {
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
        let Some(rows_start) = line_end.checked_add(1) else {
            break;
        };
        let Some(available) = data.len().checked_sub(rows_start) else {
            break;
        };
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
                &raw_name,
                header_base,
                relative_offset,
                length,
                Some(expanded_length),
                losses,
            ));
        }
    }
    sorted_by_offset(sections)
}

fn directory_row_section<'a>(
    data: &'a [u8],
    raw_name: &str,
    base: usize,
    relative_offset: usize,
    length: usize,
    expanded_length: Option<usize>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Option<ScannedSection<'a>> {
    let offset = base.checked_add(relative_offset);
    let section = (|| {
        let offset = offset?;
        let marker_len = raw_name.len().checked_add(2)?;
        let marker = data.get(offset..offset.checked_add(marker_len)?)?;
        let end = offset.checked_add(length)?;
        (length >= marker_len
            && marker.first() == Some(&b'#')
            && 1_usize
                .checked_add(raw_name.len())
                .and_then(|end| marker.get(1..end))
                == Some(raw_name.as_bytes())
            && marker.last() == Some(&b'\n'))
        .then_some(())?;
        Section::scan(raw_name.to_owned(), offset, end, expanded_length, data)
    })();
    if section.is_none() {
        let at = offset.map_or_else(|| "overflow".to_owned(), |off| off.to_string());
        losses.push(crate::loss::CreoLossCode::ContainerCensus.note(format!(
            "directory row `{raw_name}` at offset {at} (length {length}) did not match its section header and was skipped"
        )));
    }
    section
}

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
    let Some(toc_offset) = find(data, b"\n@Toc ", banner_offset).and_then(|o| o.checked_add(1))
    else {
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
        if !is_section_name(raw_name.as_bytes()) {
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

fn legacy_sections<'a>(
    data: &'a [u8],
    rows: Vec<DirectoryRow>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<ScannedSection<'a>> {
    let mut sections = Vec::new();
    for DirectoryRow {
        raw_name,
        offset,
        length,
        stored,
    } in rows
    {
        let section = if legacy::compressed::is_compressed(data, offset) {
            let section = offset
                .checked_add(length)
                .and_then(|end| Section::scan(raw_name.clone(), offset, end, None, data));
            if section.is_none() {
                losses.push(crate::loss::CreoLossCode::ContainerCensus.note(format!(
                    "compressed legacy directory row `{raw_name}` at offset {offset} (length {length}) exceeded the file bounds and was skipped"
                )));
            }
            section
        } else {
            directory_row_section(data, &raw_name, 0, offset, length, None, losses)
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
        let expanded = match expand_lzw_section(ctx, payload, Some(expected_length))? {
            Ok(expanded) => expanded,
            Err(refusal) => {
                losses.push(SectionExpansionLoss::omitted(
                    section.section.name(),
                    section.section.offset(),
                    source_offset,
                    payload,
                    refusal,
                ));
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

pub(crate) fn expanded_section_for<'a>(
    scan: &'a ContainerScan<'_>,
    section: &Section,
) -> Option<&'a ExpandedSection> {
    scan.framing.expanded_sections.iter().find(|expanded| {
        expanded.name == section.name()
            && section.contains(expanded.source_offset)
            && expanded.source_offset != section.offset()
    })
}

pub(crate) fn section_region<'a>(data: &'a [u8], section: &Section) -> Option<&'a [u8]> {
    data.get(section.offset()..section.end())
}

fn toc_listed_names(toc: &[u8]) -> BTreeSet<&[u8]> {
    let mut names = BTreeSet::new();
    for line in toc.split(|&byte| byte == b'\n').skip(1) {
        if let Some(space) = line.iter().position(|&byte| byte == b' ') {
            names.insert(&line[..space]);
        }
    }
    names
}

fn is_section_name(name: &[u8]) -> bool {
    name.len() >= 2
        && name.iter().any(u8::is_ascii_alphanumeric)
        && name.iter().all(|byte| {
            byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b':' | b'.' | b'-' | b'#')
        })
}

const DEPDB_ROOT_RECORD: &[u8] = b"\xe0\x00p_dep_db\0\xe3";

pub(crate) fn banner_release_major(data: &[u8]) -> Option<u32> {
    let toc = find(data, TOC_START, 0)?;
    let header = data.get(..toc)?;
    let header_end = find(header, UGC_HEADER_END, 0)?;
    let banner = header_end
        .checked_add(UGC_HEADER_END.len())
        .and_then(|start| header.get(start..))?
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

fn legacy_product_release(banner: &[u8]) -> Option<String> {
    let mut words = banner
        .split(u8::is_ascii_whitespace)
        .filter(|word| !word.is_empty());
    while let Some(word) = words.next() {
        if word == b"Version" || word == b"Release" {
            let release = words.next()?;
            if release.iter().all(u8::is_ascii_graphic) {
                let release = std::str::from_utf8(release).ok()?;
                return Some(release.to_owned());
            }
            return None;
        }
        if let Some(release) = word.strip_prefix(b"Release") {
            if !release.is_empty() && release.iter().all(u8::is_ascii_graphic) {
                if let Ok(release) = std::str::from_utf8(release) {
                    return Some(release.to_owned());
                }
            }
        }
    }
    None
}

fn legacy_ascii_framing(data: &[u8]) -> Option<LegacyAsciiFraming> {
    let object_offset = if data.starts_with(LEGACY_MAGIC) {
        let (_, after_header) = legacy::line(data, 0)?;
        let Some((b"NULL", after_null)) = legacy::line(data, after_header) else {
            return None;
        };
        after_null
    } else {
        find(data, UGC_HEADER_END, 0)
            .and_then(|offset| offset.checked_add(UGC_HEADER_END.len()))
            .and_then(|offset| offset.checked_add(1))
            .filter(|offset| {
                offset.checked_sub(1).and_then(|prev| data.get(prev)) == Some(&b'\n')
            })?
    };
    let body = data.get(object_offset..)?;
    if !body.starts_with(LEGACY_OBJECT_START) {
        return None;
    }
    let object_header_end = find(body, b"\n", LEGACY_OBJECT_START.len())?;
    let schema = &body[LEGACY_OBJECT_START.len()..object_header_end];
    if schema.is_empty() || !schema.iter().all(u8::is_ascii_digit) {
        return None;
    }
    let schema = std::str::from_utf8(schema).ok()?;
    let schema = schema.to_owned();
    let mut from = object_header_end.checked_add(1)?;
    while let Some(object_end) = find(body, LEGACY_OBJECT_END, from) {
        if let Some(banner) = object_end
            .checked_add(LEGACY_OBJECT_END.len())
            .and_then(|banner| body.get(banner..))
            .and_then(|tail| tail.strip_prefix(b"\n"))
            .filter(|tail| tail.starts_with(LEGACY_BANNER_START))
        {
            let banner_end = find(banner, b"\n", 0).unwrap_or(banner.len());
            let banner_offset = data.len().checked_sub(banner.len())?;
            return Some(LegacyAsciiFraming {
                schema,
                product_release: legacy_product_release(&banner[..banner_end]),
                banner_offset,
                object_offset,
                persistence: legacy::Persistence::default(),
            });
        }
        let Some(next_from) = object_end.checked_add(1) else {
            break;
        };
        from = next_from;
    }
    None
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
            if let Some(scope_end) = section.section.offset().checked_add(region.len()) {
                scopes.push(section.section.offset()..scope_end);
            }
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
            .checked_add(section.section.raw_name.len())
            .and_then(|end| end.checked_add(2))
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
        if let Some(mut p) = pos.checked_add(label.len()) {
            if region.get(p) == Some(&0) {
                p = p
                    .checked_add(1)
                    .ok_or_else(|| CodecError::malformed("geometry census offset overflow"))?;
                for _ in 0..3 {
                    match region.get(p) {
                        Some(&psb::token::ARRAY_OPEN) => {
                            let (count, _) = psb::array_count_at(region, p).ok_or_else(|| {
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
                        Some(_) => {
                            p = p.checked_add(1).ok_or_else(|| {
                                CodecError::malformed("geometry census offset overflow")
                            })?;
                        }
                        None => break,
                    }
                }
            }
        }
        let Some(next_from) = pos.checked_add(1) else {
            break;
        };
        from = next_from;
    }
    Ok(found.then_some(total))
}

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

#[derive(Debug, Clone, Copy, PartialEq)]
enum BinaryUnitSelection {
    Absent,
    Selected(legacy::PrincipalUnitSystem),
    Unsupported,
    Conflicting,
}

fn unit_system_from_length_scale_mm(
    scale: cadmpeg_ir::scalar::PositiveReal,
) -> legacy::PrincipalUnitSystem {
    let millimetres = scale.get();
    if (millimetres - 1.0).abs() <= EPS_UNIT_SCALE_AGREEMENT {
        legacy::PrincipalUnitSystem::MillimeterNewtonSecond
    } else if (millimetres - cadmpeg_ir::design::units::UnitSymbol::Cm.canonical().0).abs()
        <= EPS_UNIT_SCALE_AGREEMENT
    {
        legacy::PrincipalUnitSystem::CentimeterGramSecond
    } else if (millimetres - cadmpeg_ir::design::units::UnitSymbol::In.canonical().0).abs()
        <= EPS_UNIT_SCALE_AGREEMENT
    {
        legacy::PrincipalUnitSystem::InchPoundMassSecond
    } else {
        legacy::PrincipalUnitSystem::LegacyLengthScale(scale)
    }
}

fn binary_principal_unit_in_sections(sections: &[ScannedSection<'_>]) -> BinaryUnitSelection {
    let mut known = (None, false, false);
    let mut opaque = (None, false, false);
    for section in sections {
        let state = match section.section.role() {
            SectionRole::Thumbnail => continue,
            SectionRole::Opaque => &mut opaque,
            _ => &mut known,
        };
        let body_start = section
            .section
            .raw_name
            .len()
            .checked_add(2)
            .unwrap_or(section.region.len());
        let Some(body) = section
            .region
            .get(body_start..)
            .filter(|payload| !payload.starts_with(UNIX_COMPRESS_MAGIC))
        else {
            continue;
        };
        let mut from = 0;
        while let Some(found) = find(body, PRINCIPAL_UNIT_ID, from) {
            let Some((value, end)) = found
                .checked_add(PRINCIPAL_UNIT_ID.len())
                .and_then(|start| psb::compact_int(body, start))
            else {
                state.2 = true;
                break;
            };
            if let Some(previous) = state.0 {
                state.1 |= previous != value;
            } else {
                state.0 = Some(value);
            }
            from = end;
        }
    }
    let (selector, conflicting, incomplete) = if known.0.is_some() || known.1 || known.2 {
        known
    } else {
        opaque
    };
    if incomplete {
        return BinaryUnitSelection::Unsupported;
    }
    if conflicting {
        return BinaryUnitSelection::Conflicting;
    }
    match selector {
        None => BinaryUnitSelection::Absent,
        Some(50) => {
            BinaryUnitSelection::Selected(legacy::PrincipalUnitSystem::CentimeterGramSecond)
        }
        Some(51) => {
            BinaryUnitSelection::Selected(legacy::PrincipalUnitSystem::MillimeterNewtonSecond)
        }
        Some(54) => BinaryUnitSelection::Selected(legacy::PrincipalUnitSystem::InchPoundMassSecond),
        Some(55) => {
            BinaryUnitSelection::Selected(legacy::PrincipalUnitSystem::MillimeterKilogramSecond)
        }
        Some(_) => BinaryUnitSelection::Unsupported,
    }
}

fn cmnm_model_name(data: &[u8]) -> Option<(String, usize)> {
    const PREFIX: &[u8] = &cmnm::PREFIX_VALUE;
    let marker = find(data, PREFIX, 0)?;
    let start = marker.checked_add(cmnm::NAME_LENGTH_HEX)?;
    find(data, PREFIX, start).is_none().then_some(())?;
    let name_start = marker.checked_add(cmnm::LEN)?;
    let length_bytes = data.get(start..name_start)?;
    let length = usize::from_str_radix(std::str::from_utf8(length_bytes).ok()?, 16).ok()?;
    let name = data.get(name_start..name_start.checked_add(length)?)?;
    (!name.is_empty() && !name.iter().any(|byte| matches!(byte, 0 | b'\n' | b'\r')))
        .then_some(())?;
    let name = std::str::from_utf8(name).ok()?;
    Some((name.to_owned(), name_start))
}

fn native_model_name(sections: &[ScannedSection<'_>]) -> Option<(String, usize)> {
    const FIELD: &[u8] = b"model_name\0";

    for section in sections {
        if section.section.role() == SectionRole::Thumbnail {
            continue;
        }
        let region = section.region;
        let mut from = 0;
        while let Some(field) = find(region, FIELD, from) {
            let Some(value_start) = field.checked_add(FIELD.len()) else {
                break;
            };
            if region.get(value_start) == Some(&0xe1) {
                let Some(next_from) = value_start.checked_add(1) else {
                    break;
                };
                from = next_from;
                continue;
            }
            let Some(value_end) = find(region, b"\0", value_start) else {
                break;
            };
            let mut name_start = value_start;
            if region.get(name_start) == Some(&0xf1) {
                let Some(next_name) = name_start.checked_add(1) else {
                    break;
                };
                name_start = next_name;
            }
            let value = &region[name_start..value_end];
            if let Ok(name) = std::str::from_utf8(value) {
                if !name.is_empty() && name.chars().all(|character| !character.is_control()) {
                    return Some((
                        name.to_owned(),
                        checked_offset_sum(section.section.offset(), name_start),
                    ));
                }
            }
            let Some(next_from) = value_end.checked_add(1) else {
                break;
            };
            from = next_from;
        }
    }
    None
}

fn relation_model_name(filename: &str) -> Option<&str> {
    let filename = filename.trim_end_matches(' ');
    let name = if let Some(stem_len) = filename.len().checked_sub(4) {
        if filename.as_bytes()[stem_len..].eq_ignore_ascii_case(b".prt") {
            &filename[..stem_len]
        } else if !filename.contains('.') {
            filename
        } else {
            return None;
        }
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
    let offset = find(data, label, section.section.offset())?.checked_add(label.len())?;
    if offset >= end {
        return None;
    }
    let pointer = match data[offset] {
        0xe1 => FamilyTablePointer::Null,
        psb::token::ENTITY_REF => {
            let Ok((id, after)) = psb::reference_id(data, offset.checked_add(1)?) else {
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

pub(crate) fn charge_packed_row_readings(
    base: usize,
    readings: Vec<surface::PackedRowReading>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    for reading in readings {
        let place = match reading.frame_start {
            Some(start) => format!(
                "srf_array frame at byte {}",
                checked_offset_sum(base, start)
            ),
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
            surface::KeptRowReading::Neither => {
                crate::loss::CreoLossCode::SurfaceRowRepeated.note(format!(
                    "{place} has {} rows that repeat the surface identifier of another row; none of them is kept",
                    reading.replaced
                ))
            }
            surface::KeptRowReading::RowStarts => {
                crate::loss::CreoLossCode::SurfaceRowStartReading.note(format!(
                    "{place} has more row headers than its count; it keeps those at row starts, which its edges name, and reads {} as bytes of row bodies",
                    reading.replaced
                ))
            }
            surface::KeptRowReading::Overfull { declared } => {
                crate::loss::CreoLossCode::SurfaceArrayOverfull.note(format!(
                    "{place} holds {} candidate rows, more than its declared count {declared}; all rows of the frame are withheld",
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
            add_offset(&mut row.offset, base);
            row
        }));
        per_section.push(section_rows);
    }
    rows.as_mut_slice().sort_by_key(|left| left.offset);
    (per_section, rows)
}

fn surface_prototype_count(sections: &[ScannedSection<'_>]) -> usize {
    let mut total = 0_usize;
    for section in sections {
        let section_bytes = section.region;
        add_offset(&mut total, surface::prototype_count(section_bytes));
    }
    total
}

/// The named surface prototypes of each section, at offsets from its start.
fn surface_prototypes_per_section<'a, 'data: 'a>(
    ctx: &DecodeContext<'_>,
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    refusals: &mut Vec<PrototypeFieldRefusal>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    failures: &mut Vec<SectionPartFailure>,
) -> Result<Vec<Vec<SurfacePrototypeRecord>>, CodecError> {
    sections
        .map(|section| {
            let mut section_refusals = Vec::new();
            let decoded = run_section_part(
                ctx,
                "section-surface-prototypes",
                (
                    section.section.name(),
                    section.section.offset(),
                    section.section.end(),
                ),
                losses,
                failures,
                || surface::named_prototype_records(ctx, section.region, &mut section_refusals),
            )?;
            if let Some(records) = decoded {
                refusals.extend(section_refusals);
                Ok(records)
            } else {
                Ok(Vec::new())
            }
        })
        .collect()
}

fn surface_prototype_records(
    sections: &[ScannedSection<'_>],
    per_section: Vec<Vec<SurfacePrototypeRecord>>,
) -> Vec<SurfacePrototypeRecord> {
    let mut records = Vec::new();
    for (section, prototypes) in sections.iter().zip(per_section) {
        let base = section.section.offset();
        records.extend(prototypes.into_iter().map(|mut record| {
            add_offset(&mut record.offset, base);
            for parameter in &mut record.parameters {
                add_offset(&mut parameter.offset, base);
                add_offset(&mut parameter.value_offset, base);
            }
            record
        }));
    }
    records.sort_by_key(|record| record.offset);
    records
}

fn surface_parameters_and_contours_for_section_rows<'a, 'data: 'a>(
    ctx: &DecodeContext<'_>,
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    section_rows: &[Vec<SurfaceRow>],
    section_prototypes: &[Vec<SurfacePrototypeRecord>],
    all_contours: &mut Vec<SurfaceContourRecord>,
    unresolved_contours: &mut surface::UnresolvedContourChains,
    log: &mut SectionPartLog<'_>,
) -> Result<
    (
        Vec<Vec<SurfaceParameterRecord>>,
        Vec<SurfaceParameterRecord>,
    ),
    CodecError,
> {
    let mut per_section = Vec::new();
    let mut all_records = Vec::new();
    for ((section, rows), prototypes) in sections.zip(section_rows).zip(section_prototypes) {
        let base = section.section.offset();
        let mut section_contours = Vec::new();
        let mut section_losses = Vec::new();
        let decoded = run_section_part(
            ctx,
            "section-surface-parameters",
            (
                section.section.name(),
                section.section.offset(),
                section.section.end(),
            ),
            log.losses,
            log.failures,
            || {
                surface::parameter_records_for_rows_cached(
                    ctx,
                    section.scalars(),
                    section.region,
                    rows,
                    prototypes,
                    Some((&mut section_contours, unresolved_contours)),
                    &mut section_losses,
                )
            },
        )?
        .unwrap_or_default();
        log.losses.extend(section_losses);
        all_records.extend(decoded.iter().cloned().map(|mut record| {
            add_offset(&mut record.offset, base);
            add_offset(&mut record.body_offset, base);
            record
        }));
        all_contours.extend(section_contours.into_iter().map(|mut contour| {
            add_offset(&mut contour.offset, base);
            add_offset(&mut contour.envelope_offset, base);
            add_offset(&mut contour.surface_row_offset, base);
            contour
        }));
        per_section.push(decoded);
    }
    all_records
        .as_mut_slice()
        .sort_by_key(|record| record.offset);
    all_contours
        .as_mut_slice()
        .sort_by_key(|contour| contour.offset);
    Ok((per_section, all_records))
}

/// Charges each ruled rail whose end bound is assumed. `holder` gives the record that holds rail 1
/// or 2 of a row, which depends on the table of `records`.
fn charge_assumed_arc_bounds(
    records: &[SurfaceParameterRecord],
    holder: impl Fn(u32, usize) -> Result<Identity, CodecError>,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<(), CodecError> {
    for record in records {
        let Some(frame) = record.ruled_arc_z_frame() else {
            continue;
        };
        for (rail, index) in [frame.first, frame.second].iter().zip([1, 2]) {
            if rail.arc_z().is_some_and(|arc| arc.end_bound_assumed) {
                let id = holder(record.surface_id, index)?;
                losses.push(
                    crate::loss::CreoLossCode::RuledArcEndBoundAssumed
                        .note(format!(
                            "Rail {index} of surface {} assumes t1 = t0 + pi from opposite \
                             endpoints and token 11: {id}",
                            record.surface_id
                        ))
                        .with_entity(id.as_str()),
                );
            }
        }
    }
    Ok(())
}

fn loop_array_scan(sections: &[ScannedSection<'_>]) -> LoopArrayScan {
    let mut frames = Vec::new();
    let mut records = Vec::new();
    for section in sections {
        let payload = section.region;
        let scan = loop_array::scan(payload);
        let base = section.section.offset();
        frames.extend(scan.frames.into_iter().map(|mut frame| {
            add_offset(&mut frame.offset, base);
            add_offset(&mut frame.prototype_end, base);
            add_offset(&mut frame.end, base);
            frame
        }));
        records.extend(scan.records.into_iter().map(|mut record| {
            add_offset(&mut record.frame_offset, base);
            add_offset(&mut record.offset, base);
            add_offset(&mut record.body_offset, base);
            record
        }));
    }
    frames.as_mut_slice().sort_by_key(|left| left.offset);
    records.as_mut_slice().sort_by_key(|left| left.offset);
    LoopArrayScan { frames, records }
}

fn plane_local_systems_for_section_data<'a, 'data: 'a>(
    ctx: &DecodeContext<'_>,
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    section_rows: &[Vec<SurfaceRow>],
    section_parameters: &[Vec<SurfaceParameterRecord>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<PlaneLocalSystem>, CodecError> {
    collect_relocated_records(
        sections
            .zip(section_rows)
            .zip(section_parameters)
            .map(|((section, rows), parameters)| {
                (section.section.offset(), (section, rows, parameters))
            }),
        |(section, rows, parameters)| {
            surface::plane_local_systems_for_rows_with_parameters_cached(
                ctx,
                section.scalars(),
                section.region,
                rows,
                parameters,
                losses,
            )
        },
        |r| r.offset,
        |r, b| {
            add_offset(&mut r.offset, b);
            add_offset(&mut r.row_offset, b);
        },
    )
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
    collect_relocated_records(
        sections
            .zip(section_rows)
            .map(|(section, rows)| (section.section.offset(), (section, rows))),
        |(section, rows)| {
            let mut records = surface::plane_envelopes_for_rows_cached(
                ctx,
                section.scalars(),
                section.region,
                rows,
                losses,
                &include,
                !matches!(
                    normalize_name(&section.section.raw_name),
                    "NovisGeom" | "ActDatums"
                ),
            )?;
            surface::reconcile_plane_envelope_literals(
                &mut records,
                frames,
                section.scalars(),
                losses,
            );
            Ok(records)
        },
        |r| r.offset,
        |r, b| {
            add_offset(&mut r.offset, b);
            if offset_row {
                add_offset(&mut r.row_offset, b);
            }
        },
    )
}

fn curve_expressions(
    ctx: &DecodeContext<'_>,
    sections: &[ScannedSection<'_>],
    model_name: Option<&str>,
) -> Result<Vec<CurveExpressionRecord>, CodecError> {
    collect_relocated_records(
        sections.iter().map(|s| (s.section.offset(), s.region)),
        |bytes| curve::expression_records_with_model_name(ctx, bytes, model_name),
        |r| r.offset,
        |r, base| {
            add_offset(&mut r.offset, base);
            add_offset(&mut r.expression_offset, base);
            for line in &mut r.lines {
                add_offset(&mut line.offset, base);
            }
            for assignment in &mut r.assignments {
                add_offset(&mut assignment.offset, base);
            }
            for block in &mut r.solve_blocks {
                add_offset(&mut block.offset, base);
                add_offset(&mut block.for_offset, base);
                for equation in &mut block.equations {
                    add_offset(&mut equation.offset, base);
                }
                for assignment in &mut block.assignments {
                    add_offset(&mut assignment.offset, base);
                }
            }
        },
    )
}

fn curve_sections<'a>(
    sections: &'a [ScannedSection<'_>],
    face_ids: &BTreeSet<u32>,
    loss_code: crate::loss::CreoLossCode,
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<(usize, curve::CurveSection<'a>)> {
    sections
        .iter()
        .map(|section| {
            let base = section.section.offset();
            let mut parsed =
                curve::CurveSection::new(section.region, section.scalars(), Some(face_ids));
            losses.extend(parsed.take_framing_losses(base, loss_code));
            (base, parsed)
        })
        .collect()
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
            Ok::<_, CodecError>(records)
        },
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
    )?;
    let ambiguous_ids =
        cadmpeg_core::decode::repeated_keys(records.iter().map(|record| record.curve_id));
    records.retain(|record| !ambiguous_ids.contains(&record.curve_id));
    let read = records
        .iter()
        .map(|record| record.curve_id)
        .collect::<BTreeSet<_>>();
    angular_ids.retain(|id| read.contains(id));
    legacy_compatible_ids.retain(|id| read.contains(id));
    Ok(TwoChartPcurveScan {
        samples: records,
        angular_ids,
        legacy_compatible_ids,
        ambiguous_ids,
    })
}

fn datum_planes(
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> (
    Vec<DatumPlaneRecord>,
    Vec<crate::datum::plane_frames::StoredPlane>,
) {
    let datum_sections = || {
        sections
            .iter()
            .filter(|section| section.section.name() == "ActDatums")
    };
    for section in datum_sections() {
        let (_, readings) = surface::rows_with_packed_readings(section.region);
        charge_packed_row_readings(section.section.offset(), readings, losses);
    }
    let collected = collect_section_records(
        datum_sections(),
        |bytes| {
            let mut planes = datum::planes_and_frames(bytes, losses);
            if let Some(plane) = datum::named_plane(bytes, losses) {
                planes.push(datum::ActiveDatumPlane::AxisAligned(plane));
            }
            planes
        },
        |plane| match plane {
            datum::ActiveDatumPlane::AxisAligned(record) => record.offset_in_payload,
            datum::ActiveDatumPlane::Tilted(stored) => stored.row.offset,
        },
        |plane, base| match plane {
            datum::ActiveDatumPlane::AxisAligned(record) => {
                add_offset(&mut record.offset_in_payload, base);
            }
            datum::ActiveDatumPlane::Tilted(stored) => {
                add_offset(&mut stored.row.offset, base);
            }
        },
    );
    let mut datums = Vec::new();
    let mut datum_frames = Vec::new();
    for plane in collected {
        match plane {
            datum::ActiveDatumPlane::AxisAligned(record) => datums.push(record),
            datum::ActiveDatumPlane::Tilted(stored) => datum_frames.push(stored),
        }
    }
    (datums, datum_frames)
}

fn datum_boundary_planes(
    ctx: &DecodeContext<'_>,
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<crate::datum::boundary_planes::BoundaryPlane>, CodecError> {
    collect_relocated_records(
        sections
            .iter()
            .filter(|section| section.section.name() == "ActDatums")
            .map(|s| (s.section.offset(), s.region)),
        |bytes| crate::datum::boundary_planes::scan(ctx, bytes, losses),
        |r| r.row.offset,
        crate::datum::boundary_planes::BoundaryPlane::shift_offsets,
    )
}

fn datum_cylinders(
    ctx: &DecodeContext<'_>,
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Result<Vec<DatumCylinder>, CodecError> {
    collect_relocated_records(
        sections
            .iter()
            .filter(|section| section.section.name() == "ActDatums")
            .map(|s| (s.section.offset(), s.region)),
        |bytes| datum::cylinders(ctx, bytes, losses),
        |r| r.offset_in_payload,
        |r, b| add_offset(&mut r.offset_in_payload, b),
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
    let list_owners = sections
        .iter()
        .filter(|section| section.section.name() == "MdlRefInfo")
        .flat_map(|section| feature::operations::lists::owners(section.region))
        .collect::<BTreeSet<_>>();
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "AllFeatur")
    {
        for row in feature::rows::rows(section.region, &list_owners, section.section.offset()) {
            if row
                .root_schema_class
                .is_some_and(|class| matches!(class.code(), 1234 | 1242))
            {
                ids.insert(row.feature_id);
            }
        }
    }
    for section in sections
        .iter()
        .filter(|section| section.section.role() == SectionRole::PsbGeometry)
    {
        let payload = section.region;
        let mut from = 0;
        while let Some(found) = find(payload, b"parent_feats\0", from) {
            let Some(start) = found.checked_add(b"parent_feats\0".len()) else {
                break;
            };
            let Some(&psb::token::ARRAY_OPEN) = payload.get(start) else {
                from = start;
                continue;
            };
            let (count, mut cursor) = psb::array_count_at(payload, start)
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
        || reference_names
            .iter()
            .filter(|reference| reference.selects_operation())
            .any(|reference| {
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

/// The features that a datum definition row or an active-entity group names,
/// each with the schema class of its feature row.
fn datum_feature_owners(
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> BTreeSet<(u32, crate::feature::schema::SchemaClass)> {
    use crate::feature::schema::SchemaClass;
    let regions = |name: &'static str| {
        sections
            .iter()
            .filter(move |section| section.section.name() == name)
            .map(|section| section.region)
    };
    let mut owners = BTreeSet::new();
    for region in regions("FeatDefsDtm") {
        for (feature, class) in datum::definitions::owners(region, losses) {
            owners.insert((feature, SchemaClass::from(class)));
        }
    }
    for group in regions("ActEntity").flat_map(datum::entities::groups) {
        for class in group.classes() {
            owners.insert((group.feature, SchemaClass::from(*class)));
        }
    }
    owners
}

fn feature_entity_tables(
    sections: &[ScannedSection<'_>],
    feature_ids: &[u32],
    rows: &[SurfaceRow],
) -> Vec<FeatureEntityTable> {
    let mut feature_ids_set = BTreeSet::new();
    for &feature_id in feature_ids {
        feature_ids_set.insert(feature_id);
    }
    let mut surface_ids = BTreeSet::new();
    for row in rows {
        surface_ids.insert(row.id);
    }
    collect_section_records(
        sections
            .iter()
            .filter(|section| section.section.name() == "AllFeatur"),
        |bytes| feature::entity::entity_tables(bytes, &feature_ids_set, &surface_ids),
        |r| r.offset,
        |r, base| {
            add_offset(&mut r.offset, base);
            for entry in &mut r.entries {
                add_offset(&mut entry.offset, base);
                add_offset(&mut entry.end_offset, base);
            }
        },
    )
}

fn feature_rows(sections: &[ScannedSection<'_>], feature_ids: &BTreeSet<u32>) -> Vec<FeatureRow> {
    rows_of_streams(sections, feature_ids, feature::rows::rows)
}

fn rows_of_streams(
    sections: &[ScannedSection<'_>],
    feature_ids: &BTreeSet<u32>,
    decode: impl Fn(&[u8], &BTreeSet<u32>, usize) -> Vec<FeatureRow>,
) -> Vec<FeatureRow> {
    let mut rows = Vec::new();
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "AllFeatur")
    {
        let section_bytes = section.region;
        let decoded = decode(section_bytes, feature_ids, section.section.offset());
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
    let header_length = find(section_bytes, b"\n", 0).map_or(0, |nl| checked_offset_sum(nl, 1));
    let payload_start = checked_offset_sum(section.section.offset(), header_length);
    let (mut entities, mut references) =
        feature::entity::entity_graph(&section_bytes[header_length..])?;
    for entity in &mut entities {
        add_offset(&mut entity.offset, payload_start);
    }
    for reference in &mut references {
        add_offset(&mut reference.offset, payload_start);
    }
    Ok((entities, references))
}

fn offset_feature_definition(definition: &mut FeatureDefinition, section_offset: usize) {
    add_offset(&mut definition.offset, section_offset);
    for frame in &mut definition.parameter_frames {
        add_offset(&mut frame.offset, section_offset);
    }
    for outline in &mut definition.outlines {
        add_offset(&mut outline.offset, section_offset);
    }
    if let Some(variables) = &mut definition.variables {
        add_offset(&mut variables.offset, section_offset);
        for row in &mut variables.rows {
            add_offset(&mut row.offset, section_offset);
        }
        add_offset(&mut variables.rows_end, section_offset);
    }
    if let Some(segments) = &mut definition.segments {
        add_offset(&mut segments.offset, section_offset);
        segments.rows.add_offset(section_offset);
    }
    if let Some(entities) = &mut definition.trim_entities {
        add_offset(&mut entities.offset, section_offset);
        for row in &mut entities.rows {
            add_offset(&mut row.offset, section_offset);
        }
    }
    if let Some(vertices) = &mut definition.trim_vertices {
        add_offset(&mut vertices.offset, section_offset);
        for row in &mut vertices.rows {
            add_offset(&mut row.offset, section_offset);
        }
    }
    if let Some(order) = &mut definition.order_table {
        add_offset(&mut order.offset, section_offset);
        for row in &mut order.rows {
            add_offset(&mut row.offset, section_offset);
        }
    }
    if let Some(section_3d) = &mut definition.section_3d {
        add_offset(&mut section_3d.offset, section_offset);
    }
    if let Some(dimensions) = &mut definition.dimensions {
        add_offset(&mut dimensions.offset, section_offset);
        for row in &mut dimensions.rows {
            add_offset(&mut row.offset, section_offset);
            if let Some(references) = &mut row.references {
                add_offset(&mut references.offset, section_offset);
                for reference in &mut references.rows {
                    add_offset(&mut reference.offset, section_offset);
                }
            }
        }
    }
    if let Some(relations) = &mut definition.relations {
        add_offset(&mut relations.offset, section_offset);
        for row in &mut relations.rows {
            add_offset(&mut row.offset, section_offset);
        }
        if let Some(end) = &mut relations.rows_end {
            add_offset(end, section_offset);
        }
        if let Some(table) = &mut relations.skamps {
            table.shift_offsets(section_offset);
        }
        if let Some(table) = &mut relations.triples {
            table.shift_offsets(section_offset);
        }
    }
    if let Some(saved) = &mut definition.saved_section {
        add_offset(&mut saved.offset, section_offset);
        for entity in &mut saved.entities {
            match entity {
                feature::definitions::FeatureSavedEntity::Line(line) => {
                    add_offset(&mut line.offset, section_offset);
                }
                feature::definitions::FeatureSavedEntity::Arc(arc) => {
                    add_offset(&mut arc.offset, section_offset);
                }
                feature::definitions::FeatureSavedEntity::Circle(circle) => {
                    add_offset(&mut circle.offset, section_offset);
                }
                feature::definitions::FeatureSavedEntity::Conic(conic) => {
                    add_offset(&mut conic.offset, section_offset);
                }
                feature::definitions::FeatureSavedEntity::Spline(spline) => {
                    add_offset(&mut spline.offset, section_offset);
                }
                feature::definitions::FeatureSavedEntity::Dummy(dummy) => {
                    add_offset(&mut dummy.offset, section_offset);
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
            let recipe_operations = feature::operations::operations(payload)
                .into_iter()
                .filter(|operation| operation.recipe.resolved().is_some());
            if let Some(operation) = cadmpeg_core::decode::exactly_one(recipe_operations) {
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

fn section_owner_ranges<'a>(
    sections: &[ScannedSection<'_>],
    feature_rows: impl Iterator<Item = &'a FeatureRow>,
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

fn feature_reference_names(
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> Vec<FeatureReferenceName> {
    let mut records = Vec::new();
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "MdlRefInfo")
    {
        let section_bytes = section.region;
        let decoded = feature::operations::reference_names(section_bytes);
        let incomplete = feature::operations::lists::incomplete(section_bytes);
        if incomplete != 0 {
            losses.push(crate::loss::CreoLossCode::ReferenceListIncomplete.note(format!(
                "MdlRefInfo section at offset {} has {incomplete} feature reference list(s) that break off before their stored count; the later entries are unread",
                section.section.offset()
            )));
        }
        records.extend(decoded.into_iter().map(|mut record| {
            add_offset(&mut record.offset, section.section.offset());
            record
        }));
    }
    records
}

fn feature_operation_states(sections: &[ScannedSection<'_>]) -> Vec<FeatureOperationState> {
    collect_section_records(
        sections.iter().filter(|section| {
            section.section.name() == "MdlStatus" || section.section.name() == "DEPDB_DATA"
        }),
        feature::operations::operation_states,
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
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
                body_offset: checked_offset_sum(section.section.offset(), body_start),
                offset: checked_offset_sum(section.section.offset(), operation.offset),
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
    let value_offset = find(payload, label, 0)?.checked_add(label.len())?;
    psb::compact_int(payload, value_offset).map(|(count, _)| count)
}

fn legacy_geom_depend_value(persistence: &legacy::Persistence, field_name: &str) -> Option<u32> {
    let values = persistence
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
    crate::uniqueness::all_equal(values)
}

fn reference_scan(
    sections: &[ScannedSection<'_>],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) -> ReferenceScan {
    let mut scan = ReferenceScan::default();
    for section in sections
        .iter()
        .filter(|section| section.section.name() == "MdlRefInfo")
    {
        let payload = section.region;
        let base = section.section.offset();
        let mut unread = Vec::new();
        for line in reference::lines(payload)
            .into_iter()
            .chain(reference::line3d_lines(payload))
        {
            match line {
                Ok(mut line) => {
                    add_offset(&mut line.offset, base);
                    scan.lines.push(line);
                }
                Err(why) => unread.push(why),
            }
        }
        for circle in reference::arc_z_circles(payload) {
            match circle {
                Ok(mut circle) => {
                    add_offset(&mut circle.offset, base);
                    scan.circles.push(circle);
                }
                Err(why) => unread.push(why),
            }
        }
        for conic in reference::named_conics(payload)
            .into_iter()
            .chain(reference::positional_conics(payload))
        {
            match conic {
                Ok(mut conic) => {
                    add_offset(&mut conic.offset, base);
                    scan.conics.push(conic);
                }
                Err(why) => unread.push(why),
            }
        }
        if unread.is_empty() {
            continue;
        }
        scan.unread_sections.insert(base);
        if unread.contains(&UnreadRow::EllipseFlipPrefix) {
            losses.push(crate::loss::CreoLossCode::ReferenceConicPrefixUnresolved.note(format!(
                "MdlRefInfo section at offset {base} has an unresolved positional ellipse flip prefix; complete source section retained opaque"
            )));
        }
        let rows = unread
            .iter()
            .filter(|why| **why == UnreadRow::Fields)
            .count();
        if rows != 0 {
            losses.push(crate::loss::CreoLossCode::ReferenceRowUnread.note(format!(
                "MdlRefInfo section at offset {base} has {rows} reference curve row(s) whose fields state no curve; complete source section retained opaque"
            )));
        }
    }
    for conic in &scan.conics {
        scan.ellipses.extend(reference::ellipse_carrier(conic));
    }
    scan.ellipses.sort_by_key(|ellipse| ellipse.offset);
    scan
}

fn drawing_scan(
    sections: &[ScannedSection<'_>],
    expanded: &[ExpandedSection],
) -> Option<crate::drawing::DrawingScan> {
    crate::drawing::scan(sections.iter().map(|scanned| {
        let name = scanned.section.name();
        let base = scanned.section.offset();
        let payload = expanded
            .iter()
            .find(|item| {
                item.name == name
                    && scanned.section.contains(item.source_offset)
                    && item.source_offset != base
            })
            .map_or_else(
                || {
                    let header = scanned.section.raw_name.len().checked_add(2);
                    header
                        .and_then(|start| scanned.region.get(start..))
                        .unwrap_or(scanned.region)
                },
                |item| item.data.as_slice(),
            );
        (name, base, payload)
    }))
}

fn assembly_scan(
    sections: &[ScannedSection<'_>],
    legacy_ascii: Option<&LegacyAsciiFraming>,
) -> Option<assembly::Components> {
    if let Some(framing) = legacy_ascii {
        return assembly::features::component_features(&framing.persistence)
            .map(assembly::Components::Features);
    }
    let tables = sections
        .iter()
        .filter(|section| section.section.name() == "NeuAsmSld")
        .filter_map(|section| assembly::member_table(section.region)?.at(section.section.offset()));
    cadmpeg_core::decode::exactly_one(tables).map(assembly::Components::Table)
}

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

    let mut legacy_ascii = legacy_ascii_framing(&data);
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

    let header_end = find(&data, UGC_HEADER_END, 0)
        .and_then(|p| find(&data, b"\n", p))
        .and_then(|nl| nl.checked_add(1));
    let toc_end = find(&data, TOC_START, 0)
        .and_then(|toc| find(&data, TOC_END, toc))
        .and_then(|p| find(&data, b"\n", p))
        .and_then(|nl| nl.checked_add(1));
    let body_start = toc_end.or(header_end).unwrap_or(0);

    let mut local_work_cap_losses = Vec::new();
    let mut part_failures = Vec::new();
    let sections = if legacy_ascii.is_some() {
        legacy_sections(&data, directory_rows, &mut local_work_cap_losses)
    } else {
        toc_sections(&data, header_end.unwrap_or(0), &mut local_work_cap_losses)
    };
    let sections = if sections.is_empty() {
        scan_sections(&data, body_start)
    } else {
        sections
    };
    if let Some(framing) = &mut legacy_ascii {
        let scopes = legacy_scope_ranges(&data, framing, &sections);
        if let Some(persistence) = run_section_part(
            ctx,
            "legacy-persistence",
            ("legacy_ascii", framing.object_offset, data.len()),
            &mut local_work_cap_losses,
            &mut part_failures,
            || legacy::scan(&data, scopes),
        )? {
            framing.persistence = persistence;
        }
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
    let primitives = scan_primitives_isolated(
        ctx,
        &expanded_sections,
        &mut local_work_cap_losses,
        &mut part_failures,
    )?;
    let references = reference_scan(sections, &mut local_work_cap_losses);
    let assembly = assembly_scan(sections, legacy_ascii.as_ref());
    let drawing = drawing_scan(sections, &expanded_sections);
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
    let legacy_geometry = match legacy_ascii {
        Some(framing) => run_section_part(
            ctx,
            "legacy-geometry",
            ("legacy_ascii", framing.object_offset, data.len()),
            &mut local_work_cap_losses,
            &mut part_failures,
            || crate::legacy_geometry::scan(ctx, &framing.persistence),
        )?
        .unwrap_or_default(),
        None => crate::legacy_geometry::LegacyGeometryScan::default(),
    };
    let legacy_rounds = legacy_ascii
        .map(|framing| {
            crate::legacy_feature::scan(&framing.persistence, &legacy_geometry.topology_rows)
        })
        .unwrap_or_default();
    local_work_cap_losses.extend(
        crate::loss::CreoLossCode::LegacyGeometryUnread.notes_naming(
            "Legacy surface or curve rows whose fields do not read",
            &legacy_geometry
                .unread
                .iter()
                .map(|offset| format!("offset {offset}"))
                .collect::<Vec<_>>(),
        ),
    );
    local_work_cap_losses.extend(
        crate::loss::CreoLossCode::LegacyRoundRepeated.notes_naming(
            "Legacy round features that share one identity, so no radius or edge joins to it",
            &legacy_rounds
                .repeated_ids
                .iter()
                .map(|id| format!("feature {id}"))
                .collect::<Vec<_>>(),
        ),
    );
    let shared_legacy_offsets: Vec<usize> = legacy_ascii
        .map(|framing| {
            let mut offsets: Vec<usize> =
                crate::legacy::ObjectTree::new(&framing.persistence.objects)
                    .shared_offsets()
                    .collect();
            offsets.sort_unstable();
            offsets
        })
        .unwrap_or_default();
    local_work_cap_losses.extend(
        crate::loss::CreoLossCode::LegacyGeometryUnread.notes_naming(
            "Legacy object offsets shared by more than one record, so only those objects are withheld",
            &shared_legacy_offsets
                .iter()
                .map(|offset| format!("offset {offset}"))
                .collect::<Vec<_>>(),
        ),
    );
    let mut unowned_physical_geometry = BTreeSet::new();
    let model_geometry_sections = model_geometry_sections(sections, &mut unowned_physical_geometry);
    let census_span = first_section_span(sections, &[VISIBGEOM], data.len());
    let census = run_section_part(
        ctx,
        "section-census",
        (&census_span.0, census_span.1, census_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || geom_census(sections),
    )?
    .unwrap_or_default();
    let unit_heap_name = expanded_sections
        .iter()
        .find(|section| section.name.contains("UnitSystemDef_L03"))
        .and_then(|section| crate::double_xar::unit_length_name(&section.data));
    let unit_heap_name_mm = unit_heap_name.as_deref().and_then(|name| {
        let (millimetres, quantity) = curve::neutral_unit(name)?.canonical();
        (quantity == Quantity::LENGTH).then_some(millimetres)
    });
    let unit_heap_scale_metres = primitives
        .double_xar_tables
        .iter()
        .find(|table| table.section_name.contains("UnitSystemDef_L03"))
        .and_then(|table| table.entries.first())
        .and_then(crate::double_xar::DoubleXarSlot::value)
        .filter(|metres| metres.is_finite() && *metres > 0.0);
    let unit_heap_scale_mm = unit_heap_scale_metres
        .map(|metres| metres * cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get())
        .filter(|millimetres| millimetres.is_finite() && *millimetres > 0.0);
    let mut heap_conflict = None;
    let unit_heap_scale = match (unit_heap_name_mm, unit_heap_scale_mm) {
        (Some(name_mm), Some(scale_mm)) => {
            let largest = name_mm.abs().max(scale_mm.abs()).max(1.0);
            if (name_mm - scale_mm).abs() > EPS_UNIT_HEAP_NAME_SCALE * largest {
                heap_conflict = Some(UnitHeapConflict {
                    name: unit_heap_name.unwrap_or_default(),
                    name_mm,
                    scale_metres: unit_heap_scale_metres.unwrap_or(
                        scale_mm / cadmpeg_ir::scalar::Magnification::MILLIMETERS_PER_METER.get(),
                    ),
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
    let mut binary_unit_conflict = false;
    let principal_unit = match binary_principal_unit_in_sections(sections) {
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
        BinaryUnitSelection::Conflicting => {
            binary_unit_conflict = true;
            None
        }
    };
    let family_table = family_table(&data, sections);
    let legacy_family_table = legacy_ascii
        .map_or(Ok(None), |framing| {
            crate::legacy_family::parse(&framing.persistence)
        })
        .unwrap_or_else(|why| {
            local_work_cap_losses.push(
                crate::loss::CreoLossCode::ConfigurationDriverUnresolved
                    .note(format!("the stored family table does not read: {why}")),
            );
            None
        });
    let general_tolerance = match legacy_ascii {
        Some(framing) => crate::general_tolerance::from_text(&framing.persistence),
        None => crate::general_tolerance::from_binary(
            sections
                .iter()
                .filter(|section| section.section.name() == "BasicData")
                .map(|section| section.region),
        ),
    };
    let model_accuracy = match legacy_ascii {
        Some(framing) => crate::model_accuracy::from_text(&framing.persistence),
        None => crate::model_accuracy::from_binary(
            sections
                .iter()
                .filter(|section| section.section.name() == "BasBasData")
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
    for frame in loop_arrays.frames.iter().filter(|frame| frame.overfull) {
        local_work_cap_losses.push(crate::loss::CreoLossCode::LoopArrayOverfull.note(format!(
            "lo_array frame at byte {} holds more rows than its declared count {}; its rows are withheld",
            frame.offset, frame.declared_count
        )));
    }
    let (nonvisible_rows_per_section, mut nonvisible_surface_rows) =
        charged_surface_rows_per_section(
            nonvisible_geometry_sections.iter(),
            surface::rows_with_packed_readings,
            &mut local_work_cap_losses,
        );
    nonvisible_surface_rows.extend(legacy_geometry.nonvisible_rows);
    nonvisible_surface_rows
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    let (model_rows_per_section, mut surface_rows) = charged_surface_rows_per_section(
        model_geometry_sections.iter(),
        surface::rows_with_packed_readings,
        &mut local_work_cap_losses,
    );
    surface_rows.extend(legacy_geometry.rows);
    let mut surface_row_owners = collect_section_records(
        model_geometry_sections.iter(),
        crate::surface::owners::row_owners,
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
    );
    surface_rows.as_mut_slice().sort_by_key(|left| left.offset);
    let mut quilt_roots: Vec<u32> = model_geometry_sections
        .iter()
        .flat_map(|section| crate::surface::owners::quilt_geometry_roots(section.region))
        .collect();
    let active_datum_rows: Vec<SurfaceRow> = sections
        .iter()
        .filter(|section| section.section.name() == "ActDatums")
        .flat_map(|section| {
            let base = section.section.offset();
            surface::rows(section.region)
                .into_iter()
                .map(move |mut row| {
                    row.offset = checked_offset_sum(row.offset, base);
                    row
                })
        })
        .collect();
    let mut quilt_bodies = Vec::new();
    if matches!(layout, Layout::LegacyAscii(_)) {
        let frst_geom_ptr = legacy_ascii
            .and_then(|framing| legacy_geom_depend_value(&framing.persistence, "frst_geom_ptr"));
        let offsets: BTreeMap<u32, usize> = surface_rows
            .iter()
            .map(|row| (row.id, row.offset))
            .collect();
        if let Some(solid_root) = frst_geom_ptr.filter(|root| *root != 0) {
            let solid_body_ids = crate::surface::owners::quilt_geometry_ids(
                &[solid_root],
                &surface_rows,
                &active_datum_rows,
            );
            if !solid_body_ids.is_empty() {
                quilt_bodies = crate::surface::owners::separate_quilts(
                    &legacy_geometry.quilt_roots,
                    &solid_body_ids,
                    &surface_rows,
                    &active_datum_rows,
                );
                for surface_id in solid_body_ids {
                    surface_row_owners.push(crate::surface::owners::SurfaceRowOwner {
                        surface_id,
                        owner: crate::surface::owners::SurfaceOwner::Body(1),
                        offset: offsets.get(&surface_id).copied().unwrap_or_default(),
                    });
                }
                quilt_roots.extend(legacy_geometry.quilt_roots);
                quilt_roots.sort_unstable();
                quilt_roots.dedup();
            }
        } else if frst_geom_ptr == Some(0) {
            if let Some(quilt_head) = legacy_ascii
                .and_then(|framing| {
                    legacy_geom_depend_value(&framing.persistence, "first_quilt_ptr")
                })
                .filter(|root| *root != 0)
            {
                let mut by_id =
                    BTreeMap::<u32, Option<crate::legacy_geometry::LegacyQuiltEntry>>::new();
                for entry in &legacy_geometry.quilt_entries {
                    cadmpeg_core::decode::insert_unique(&mut by_id, entry.quilt_id, *entry);
                }
                let mut visited_quilts = BTreeSet::new();
                let mut quilt_chains = Vec::new();
                let mut claimed_surfaces = BTreeSet::new();
                let mut cursor = quilt_head;
                let mut complete = true;
                while cursor != 0 {
                    if !visited_quilts.insert(cursor) {
                        complete = false;
                        break;
                    }
                    let Some(Some(entry)) = by_id.get(&cursor).copied() else {
                        complete = false;
                        break;
                    };
                    let surface_ids = crate::surface::owners::quilt_geometry_ids(
                        &[entry.first_geom_ptr],
                        &surface_rows,
                        &active_datum_rows,
                    );
                    if surface_ids.is_empty()
                        || surface_ids
                            .iter()
                            .any(|surface_id| !claimed_surfaces.insert(*surface_id))
                    {
                        complete = false;
                        break;
                    }
                    quilt_chains.push((entry.quilt_id, surface_ids));
                    cursor = entry.next_quilt_ptr;
                }
                if complete && !quilt_chains.is_empty() {
                    for (quilt_id, surface_ids) in quilt_chains {
                        for surface_id in surface_ids {
                            surface_row_owners.push(crate::surface::owners::SurfaceRowOwner {
                                surface_id,
                                owner: crate::surface::owners::SurfaceOwner::Body(quilt_id),
                                offset: offsets.get(&surface_id).copied().unwrap_or_default(),
                            });
                        }
                    }
                    for row in &surface_rows {
                        if !claimed_surfaces.contains(&row.id) {
                            surface_row_owners.push(crate::surface::owners::SurfaceRowOwner {
                                surface_id: row.id,
                                owner: crate::surface::owners::SurfaceOwner::Unowned,
                                offset: row.offset,
                            });
                        }
                    }
                }
            }
        }
    }
    let inferred = if matches!(layout, Layout::Nd) && surface_row_owners.is_empty() {
        sections
            .iter()
            .find(|section| section.section.name() == "Geomlists")
            .and_then(|geomlists| {
                let payloads: Vec<_> = model_geometry_sections
                    .iter()
                    .map(|section| section.region)
                    .collect();
                surface::owners::unstated::infer(
                    geomlists.region,
                    &payloads,
                    &surface_rows,
                    &active_datum_rows,
                )
            })
    } else {
        None
    };
    let solid_geometry_root = inferred.as_ref().map(|owners| owners.solid_root);
    if let Some(inferred) = inferred {
        surface_row_owners = inferred.rows;
    }
    let mut quilt_geometry_ids =
        crate::surface::owners::quilt_geometry_ids(&quilt_roots, &surface_rows, &active_datum_rows);
    if solid_geometry_root.is_some() {
        quilt_geometry_ids.extend(surface_row_owners.iter().filter_map(|row| {
            matches!(row.owner, surface::owners::SurfaceOwner::Quilt(_)).then_some(row.surface_id)
        }));
    }
    let (cross_rows_per_section, cross_section_surface_rows) = charged_surface_rows_per_section(
        cross_sections(sections),
        surface::cross_section_rows_with_packed_readings,
        &mut local_work_cap_losses,
    );
    let mut nonvisible_prototype_refusals = Vec::new();
    let nonvisible_prototypes_per_section = surface_prototypes_per_section(
        ctx,
        nonvisible_geometry_sections.iter(),
        &mut nonvisible_prototype_refusals,
        &mut local_work_cap_losses,
        &mut part_failures,
    )?;
    let mut prototype_refusals = Vec::new();
    let model_prototypes_per_section = surface_prototypes_per_section(
        ctx,
        model_geometry_sections.iter(),
        &mut prototype_refusals,
        &mut local_work_cap_losses,
        &mut part_failures,
    )?;
    let cross_prototypes_per_section = surface_prototypes_per_section(
        ctx,
        cross_sections(sections),
        &mut prototype_refusals,
        &mut local_work_cap_losses,
        &mut part_failures,
    )?;
    let mut unresolved_contour_chains = surface::UnresolvedContourChains::default();
    let mut nonvisible_surface_contours = Vec::new();
    let (nonvisible_params_per_section, nonvisible_surface_parameters) =
        surface_parameters_and_contours_for_section_rows(
            ctx,
            nonvisible_geometry_sections.iter(),
            &nonvisible_rows_per_section,
            &nonvisible_prototypes_per_section,
            &mut nonvisible_surface_contours,
            &mut unresolved_contour_chains,
            &mut SectionPartLog {
                losses: &mut local_work_cap_losses,
                failures: &mut part_failures,
            },
        )?;
    let novis_span = first_section_span(sections, &["NovisGeom"], data.len());
    run_section_part(
        ctx,
        "section-arc-bounds",
        (&novis_span.0, novis_span.1, novis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            charge_assumed_arc_bounds(
                &nonvisible_surface_parameters,
                |surface_id, _| {
                    crate::identity::compose_checked(
                        &crate::identity::NOVISGEOM_SURFACE,
                        surface_id,
                    )
                },
                &mut section_losses,
            )?;
            Ok(section_losses)
        },
    )?
    .into_iter()
    .for_each(|notes| local_work_cap_losses.extend(notes));
    let mut surface_contours = Vec::new();
    let (model_params_per_section, surface_parameters) =
        surface_parameters_and_contours_for_section_rows(
            ctx,
            model_geometry_sections.iter(),
            &model_rows_per_section,
            &model_prototypes_per_section,
            &mut surface_contours,
            &mut unresolved_contour_chains,
            &mut SectionPartLog {
                losses: &mut local_work_cap_losses,
                failures: &mut part_failures,
            },
        )?;
    let vis_span = first_section_span(sections, &[VISIBGEOM], data.len());
    run_section_part(
        ctx,
        "section-arc-bounds",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            charge_assumed_arc_bounds(
                &surface_parameters,
                |surface_id, rail| Ok(crate::identity::ruled_rail(surface_id, rail)?.into()),
                &mut section_losses,
            )?;
            Ok(section_losses)
        },
    )?
    .into_iter()
    .for_each(|notes| local_work_cap_losses.extend(notes));
    let mut cross_section_surface_contours = Vec::new();
    let (cross_params_per_section, cross_section_surface_parameters) =
        surface_parameters_and_contours_for_section_rows(
            ctx,
            cross_sections(sections),
            &cross_rows_per_section,
            &cross_prototypes_per_section,
            &mut cross_section_surface_contours,
            &mut unresolved_contour_chains,
            &mut SectionPartLog {
                losses: &mut local_work_cap_losses,
                failures: &mut part_failures,
            },
        )?;
    let xsec_span = first_section_span(sections, &["Xsections"], data.len());
    run_section_part(
        ctx,
        "section-arc-bounds",
        (&xsec_span.0, xsec_span.1, xsec_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            charge_assumed_arc_bounds(
                &cross_section_surface_parameters,
                |surface_id, _| {
                    crate::identity::compose_checked(
                        &cadmpeg_ir::identity_namespace!(
                            "creo",
                            "cross_section_geometry",
                            "surface_row"
                        ),
                        surface_id,
                    )
                },
                &mut section_losses,
            )?;
            Ok(section_losses)
        },
    )?
    .into_iter()
    .for_each(|notes| local_work_cap_losses.extend(notes));
    unresolved_contour_chains.finish(&mut local_work_cap_losses);
    let tabulated_cylinder_curve_replays = collect_section_records(
        model_geometry_sections.iter(),
        |bytes| surface::tabulated_cylinder_curve_replays(bytes, &mut local_work_cap_losses),
        |r| r.offset,
        |r, b| {
            add_offset(&mut r.offset, b);
            add_offset(&mut r.surface_row_offset, b);
        },
    );
    let plane_local_systems = run_section_part(
        ctx,
        "section-planes",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let systems = plane_local_systems_for_section_data(
                ctx,
                model_geometry_sections.iter(),
                &model_rows_per_section,
                &model_params_per_section,
                &mut section_losses,
            )?;
            Ok((systems, section_losses))
        },
    )?
    .map_or_else(Vec::new, |(systems, notes)| {
        local_work_cap_losses.extend(notes);
        systems
    });
    let cross_section_plane_local_systems = run_section_part(
        ctx,
        "section-planes",
        (&xsec_span.0, xsec_span.1, xsec_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let systems = plane_local_systems_for_section_data(
                ctx,
                cross_sections(sections),
                &cross_rows_per_section,
                &cross_params_per_section,
                &mut section_losses,
            )?;
            Ok((systems, section_losses))
        },
    )?
    .map_or_else(Vec::new, |(systems, notes)| {
        local_work_cap_losses.extend(notes);
        systems
    });
    let plane_envelopes = run_section_part(
        ctx,
        "section-plane-envelopes",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let envelopes = plane_envelopes_for_section_rows(
                ctx,
                model_geometry_sections.iter(),
                &model_rows_per_section,
                &mut section_losses,
                &plane_local_systems,
                true,
                |_| true,
            )?;
            Ok((envelopes, section_losses))
        },
    )?
    .map_or_else(Vec::new, |(envelopes, notes)| {
        local_work_cap_losses.extend(notes);
        envelopes
    });
    let cross_section_plane_envelopes = run_section_part(
        ctx,
        "section-plane-envelopes",
        (&xsec_span.0, xsec_span.1, xsec_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let envelopes = plane_envelopes_for_section_rows(
                ctx,
                cross_sections(sections),
                &cross_rows_per_section,
                &mut section_losses,
                &cross_section_plane_local_systems,
                false,
                |_| true,
            )?;
            Ok((envelopes, section_losses))
        },
    )?
    .map_or_else(Vec::new, |(envelopes, notes)| {
        local_work_cap_losses.extend(notes);
        envelopes
    });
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
    let nonvisible_surface_prototype_records = surface_prototype_records(
        &nonvisible_geometry_sections,
        nonvisible_prototypes_per_section,
    );
    let surface_prototype_records =
        surface_prototype_records(&model_geometry_sections, model_prototypes_per_section);
    let nonvisible_curve_prototypes = collect_section_records(
        nonvisible_geometry_sections.iter(),
        curve::prototypes,
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
    );
    let curve_prototypes = collect_section_records(
        model_geometry_sections.iter(),
        curve::prototypes,
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
    );
    let cross_section_curve_prototypes = collect_section_records(
        cross_sections(sections),
        curve::prototypes,
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
    );
    let mut curve_expressions = run_section_part(
        ctx,
        "section-curve-expressions",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            curve_expressions(
                ctx,
                sections,
                model_name
                    .as_ref()
                    .and_then(|model| relation_model_name(&model.name)),
            )
        },
    )?
    .unwrap_or_default();
    let datum_span = first_section_span(sections, &["ActDatums"], data.len());
    let mut datum_boundary_planes = run_section_part(
        ctx,
        "section-datum-planes",
        (&datum_span.0, datum_span.1, datum_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let planes = datum_boundary_planes(ctx, sections, &mut section_losses)?;
            Ok((planes, section_losses))
        },
    )?
    .map_or_else(Vec::new, |(planes, notes)| {
        local_work_cap_losses.extend(notes);
        planes
    });
    let datum_cylinders = run_section_part(
        ctx,
        "section-datum-cylinders",
        (&datum_span.0, datum_span.1, datum_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let cylinders = datum_cylinders(ctx, sections, &mut section_losses)?;
            Ok((cylinders, section_losses))
        },
    )?
    .map_or_else(Vec::new, |(cylinders, notes)| {
        local_work_cap_losses.extend(notes);
        cylinders
    });
    crate::datum::boundary_planes::BoundaryPlane::mark_admitted(
        &mut datum_boundary_planes,
        &surface_rows,
        &nonvisible_surface_rows,
        &datum_cylinders,
    );
    let unique_datum_cylinders =
        crate::uniqueness::UniqueById::new(&datum_cylinders, |cylinder| cylinder.id);
    let topology_face_ids = topology_face_ids(
        nonvisible_surface_rows
            .iter()
            .chain(surface_rows.iter())
            .map(|row| row.id)
            .chain(
                datum_boundary_planes
                    .iter()
                    .filter(|plane| plane.admitted)
                    .map(|plane| plane.row.id)
                    .chain(
                        datum_cylinders
                            .iter()
                            .filter(|cylinder| unique_datum_cylinders.get(cylinder.id).is_some())
                            .map(|cylinder| cylinder.id),
                    ),
            ),
    );
    let nonvisible_curve_sections = curve_sections(
        &nonvisible_geometry_sections,
        &topology_face_ids,
        crate::loss::CreoLossCode::NovisGeomCurveUntransferred,
        &mut local_work_cap_losses,
    );
    let model_curve_sections = curve_sections(
        &model_geometry_sections,
        &topology_face_ids,
        crate::loss::CreoLossCode::VisibGeomCurveUntransferred,
        &mut local_work_cap_losses,
    );
    for (sections, namespace) in [
        (&model_curve_sections, "visible"),
        (&nonvisible_curve_sections, "non-visible"),
    ] {
        let sections = sections.iter().map(|(_, section)| section);
        local_work_cap_losses.extend(curve::face_contradiction_loss(sections, namespace));
    }
    let nonvisible_curve_parameters = run_section_part(
        ctx,
        "section-curve-parameters",
        (&novis_span.0, novis_span.1, novis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            collect_relocated_records(
                nonvisible_curve_sections.iter().map(|(o, s)| (*o, s)),
                |section| curve::parameter_records_from_section(ctx, section),
                |r| r.offset,
                |r, b| {
                    add_offset(&mut r.offset, b);
                    add_offset(&mut r.body_offset, b);
                    add_offset(&mut r.suffix_offset, b);
                },
            )
        },
    )?
    .unwrap_or_default();
    let curve_parameters = run_section_part(
        ctx,
        "section-curve-parameters",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            collect_relocated_records(
                model_curve_sections.iter().map(|(o, s)| (*o, s)),
                |section| curve::parameter_records_from_section(ctx, section),
                |r| r.offset,
                |r, b| {
                    add_offset(&mut r.offset, b);
                    add_offset(&mut r.body_offset, b);
                    add_offset(&mut r.suffix_offset, b);
                },
            )
        },
    )?
    .unwrap_or_default();
    let Ok(nonvisible_curve_topology_rows) = collect_relocated_records(
        nonvisible_curve_sections.iter().map(|(o, s)| (*o, s)),
        |section| Ok::<_, std::convert::Infallible>(curve::topology_rows_from_section(section)),
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
    );
    let Ok(mut curve_topology_rows) = collect_relocated_records(
        model_curve_sections.iter().map(|(o, s)| (*o, s)),
        |section| Ok::<_, std::convert::Infallible>(curve::topology_rows_from_section(section)),
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
    );
    let curve_prototype_topology = collect_section_records(
        model_geometry_sections.iter(),
        curve::prototype_topology,
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
    );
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
    let cross_section_curve_rows = run_section_part(
        ctx,
        "section-cross-curves",
        (&xsec_span.0, xsec_span.1, xsec_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let rows = collect_relocated_records(
                cross_sections(sections).map(|s| (s.section.offset(), s.region)),
                |bytes| curve::depdb_cross_section_rows(ctx, bytes, &mut section_losses),
                |r| r.offset,
                |r, b| add_offset(&mut r.offset, b),
            )?;
            Ok((rows, section_losses))
        },
    )?
    .map_or_else(Vec::new, |(rows, notes)| {
        local_work_cap_losses.extend(notes);
        rows
    });
    let mut pcurves = curve::pcurve_endpoints(
        &curve_parameters,
        &curve_topology_rows,
        &mut local_work_cap_losses,
    );
    let mut two_chart_scan = run_section_part(
        ctx,
        "section-two-chart-pcurves",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let scan =
                two_chart_pcurves_with_modes(ctx, &model_curve_sections, &mut section_losses)?;
            Ok((scan, section_losses))
        },
    )?
    .map_or_else(
        || TwoChartPcurveScan {
            samples: Vec::new(),
            angular_ids: BTreeSet::new(),
            legacy_compatible_ids: BTreeSet::new(),
            ambiguous_ids: BTreeSet::new(),
        },
        |(scan, notes)| {
            local_work_cap_losses.extend(notes);
            scan
        },
    );
    if matches!(layout, Layout::LegacyAscii(_)) {
        append_legacy_curve_witnesses(
            &mut curve_topology_rows,
            &mut pcurves,
            &legacy_geometry.topology_rows,
            &legacy_geometry.pcurves,
        );
        two_chart_scan.samples = legacy_geometry.two_chart_pcurves;
    }
    let cap_chart_pcurves = run_section_part(
        ctx,
        "section-cap-chart-pcurves",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            collect_relocated_records(
                model_curve_sections
                    .iter()
                    .map(|(offset, section)| (*offset, section)),
                |section| curve::cap_chart_pcurve_samples_from_section(ctx, section),
                |record| record.offset,
                |record, base| add_offset(&mut record.offset, base),
            )
        },
    )?
    .unwrap_or_default();
    let fc_curve_coordinates = curve::fc_coordinates(&curve_parameters);
    let fc05_circles = curve::fc05_circles(&curve_parameters);
    let fc05_cylinder_cap_pairs =
        curve::fc05_cylinder_cap_pairs(&fc05_circles, &curve_topology_rows, &surface_rows);
    let prototype_pcurves = collect_section_records(
        model_geometry_sections.iter(),
        |bytes| curve::prototype_pcurve_endpoints(bytes, &mut local_work_cap_losses),
        |r| r.offset,
        |r, b| add_offset(&mut r.offset, b),
    );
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
    let (half_edges, loops) = topology::build(&joined_topology_rows);
    let vertex_orbits = run_section_part(
        ctx,
        "section-vertex-orbits",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || topology::vertex_orbits(&half_edges),
    )?
    .unwrap_or_else(|| topology::VertexOrbits {
        vertices: Vec::new(),
        incidence: Vec::new(),
        unstatable_orbits: Vec::new(),
    });
    let mut face_components = run_section_part(
        ctx,
        "section-face-components",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || topology::face_components(&curve_topology_rows),
    )?
    .unwrap_or_default();
    topology::extend_component_curves(&mut face_components, &joined_topology_rows);
    let (mut datum_planes, mut datum_frames) = datum_planes(sections, &mut local_work_cap_losses);
    let feature_operation_states = feature_operation_states(sections);
    let mut model_dimensions = sections
        .iter()
        .filter(|section| matches!(section.section.name(), "FullMData" | "BasFullData"))
        .flat_map(|section| {
            let base = section.section.offset();
            let mut rows = feature::dimensions::dimensions_with_losses(
                section.region,
                base,
                &mut local_work_cap_losses,
            );
            for row in &mut rows {
                add_offset(&mut row.offset, base);
            }
            rows
        })
        .collect::<Vec<_>>();
    model_dimensions.sort_by_key(|row| row.offset);
    let feature_operations = feature::operations::project_states(&feature_operation_states);
    let feature_reference_names = feature_reference_names(sections, &mut local_work_cap_losses);
    let feature_span = first_section_span(
        sections,
        &["AllFeatur", "FeatDefs", "DEPDB_DATA"],
        data.len(),
    );
    let structural_feature_ids = run_section_part(
        ctx,
        "section-parent-features",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || structural_feature_ids(sections, &surface_rows, &curve_topology_rows),
    )?
    .unwrap_or_default();
    let datum_feature_owners = datum_feature_owners(sections, &mut local_work_cap_losses);
    let candidate_feature_ids = candidate_feature_ids(
        &structural_feature_ids,
        feature_operations
            .iter()
            .map(|operation| operation.feature_id)
            .chain(
                feature_reference_names
                    .iter()
                    .filter(|reference| reference.selects_operation())
                    .map(|reference| reference.feature_id),
            )
            .chain(
                datum_feature_owners
                    .iter()
                    .map(|(feature_id, _)| *feature_id),
            ),
    );
    let unlisted_feature_rows = rows_of_streams(
        sections,
        &candidate_feature_ids,
        feature::rows::unlisted_rows,
    );
    let mut feature_rows = feature_rows(sections, &candidate_feature_ids);
    feature_rows.retain(|row| {
        row.root_schema_class
            .is_some_and(|class| datum_feature_owners.contains(&(row.feature_id, class)))
            || feature_row_has_model_identity(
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
    let feature_choices = run_section_part(
        ctx,
        "section-feature-choices",
        (&feature_span.0, feature_span.1, feature_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || feature::rows::choices(&feature_rows),
    )?
    .unwrap_or_default();
    let feature_choice_fields = run_section_part(
        ctx,
        "section-feature-choice-fields",
        (&feature_span.0, feature_span.1, feature_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || feature::rows::choice_fields(&feature_choices),
    )?
    .unwrap_or_default();
    let depdb_span = first_section_span(sections, &["DEPDB_DATA"], data.len());
    let depdb_recipe_rows = run_section_part(
        ctx,
        "section-depdb-recipes",
        (&depdb_span.0, depdb_span.1, depdb_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || depdb_recipe_rows(sections),
    )?
    .unwrap_or_default();
    let section_owner_rows = sections
        .iter()
        .filter(|section| section.section.name() == "AllFeatur")
        .flat_map(|section| {
            feature::rows::section_owner_rows(section.region, section.section.offset())
        })
        .collect::<Vec<_>>();
    let mut feature_geometry_tables = run_section_part(
        ctx,
        "section-feature-geometry-tables",
        (&feature_span.0, feature_span.1, feature_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || feature_geometry_tables(&feature_rows, &depdb_recipe_rows),
    )?
    .unwrap_or_default();
    for table in run_section_part(
        ctx,
        "section-owner-geometry-tables",
        (&feature_span.0, feature_span.1, feature_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || feature::rows::geometry_tables(&section_owner_rows),
    )?
    .unwrap_or_default()
    {
        if table.kind.datum_ids().is_some() {
            feature_geometry_tables.retain(|existing| existing.offset != table.offset);
            feature_geometry_tables.push(table);
        }
    }
    feature_geometry_tables.sort_by_key(|table| table.offset);
    let feature_loop_history_entries = run_section_part(
        ctx,
        "section-loop-history",
        (&feature_span.0, feature_span.1, feature_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || feature::rows::loop_history_entries(&feature_rows, &feature_geometry_tables),
    )?
    .unwrap_or_default();
    let feature_entity_tables = feature_entity_tables(sections, &feature_ids, &surface_rows);
    let feature_affected_ids =
        feature_affected_ids(&feature_rows, &depdb_recipe_rows, &feature_entity_tables);
    let feature_replay_affected_ids = feature::rows::replay_affected_ids(&feature_rows);
    let surface_merge_replay_affected_ids =
        feature::rows::surface_merge_replay_affected_ids(&feature_rows, &feature_affected_ids);
    let feature_loop_restore_directions = feature::rows::loop_restore_directions(&feature_rows);
    let mut nonvisible_plane_frames = collect_section_records(
        nonvisible_geometry_sections.iter(),
        |bytes| datum::plane_frames::scan(bytes, &mut local_work_cap_losses),
        |r| r.row.offset,
        |r, b| add_offset(&mut r.row.offset, b),
    );
    let nonvisible_plane_envelopes = run_section_part(
        ctx,
        "section-plane-envelopes",
        (&novis_span.0, novis_span.1, novis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let envelopes = plane_envelopes_for_section_rows(
                ctx,
                nonvisible_geometry_sections.iter(),
                &nonvisible_rows_per_section,
                &mut section_losses,
                &[],
                true,
                |_| true,
            )?;
            Ok((envelopes, section_losses))
        },
    )?
    .map_or_else(Vec::new, |(envelopes, notes)| {
        local_work_cap_losses.extend(notes);
        envelopes
    });
    let (feature_definitions, raw_replay_definitions) = run_section_part(
        ctx,
        "section-feature-definitions",
        (&feature_span.0, feature_span.1, feature_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || feature_definitions_and_replays(sections),
    )?
    .unwrap_or_default();
    let feature_definitions = feature::definitions::section_owners::reconcile(
        feature_definitions,
        &raw_replay_definitions,
        &feature_geometry_tables,
        &section_owner_rows,
        &mut local_work_cap_losses,
    );
    let feature_definitions = feature::definitions::bind_definition_owners(
        feature_definitions,
        &feature_geometry_tables,
        &BTreeSet::new(),
    );
    let mut feature_definitions = feature::definitions::bind_trimmed_definition_owners(
        feature_definitions,
        &feature_entity_tables,
    );
    append_feature_definitions(
        &mut feature_definitions,
        run_section_part(
            ctx,
            "section-feature-row-definitions",
            (&feature_span.0, feature_span.1, feature_span.2),
            &mut local_work_cap_losses,
            &mut part_failures,
            || feature_row_definitions(&feature_rows),
        )?
        .unwrap_or_default(),
    );
    append_feature_definitions(
        &mut feature_definitions,
        run_section_part(
            ctx,
            "section-feature-row-definitions",
            (&feature_span.0, feature_span.1, feature_span.2),
            &mut local_work_cap_losses,
            &mut part_failures,
            || feature_row_definitions(&unlisted_feature_rows),
        )?
        .unwrap_or_default(),
    );
    feature_definitions
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    let replay_definitions = feature::definitions::bind_replay_sections(
        raw_replay_definitions,
        &feature_definitions,
        &feature_entity_tables,
        &feature_geometry_tables,
    );
    append_feature_definitions(&mut feature_definitions, replay_definitions);
    feature_definitions
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    let section_owner_ranges = run_section_part(
        ctx,
        "section-owner-ranges",
        (&feature_span.0, feature_span.1, feature_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || section_owner_ranges(sections, feature_rows.iter().chain(&unlisted_feature_rows)),
    )?
    .unwrap_or_default();
    let feature_definitions =
        feature::definitions::name_definitions_by_owner(feature::definitions::bind_section_owners(
            feature_definitions,
            &feature_operations,
            &section_owner_ranges,
        ));
    let mut agrees = |feature_id, id, offset, frame| {
        if !feature_rows.iter().any(|row| {
            row.feature_id == feature_id
                && row.root_schema_class == Some(feature::schema::SchemaClass::DatumPlane)
        }) {
            return true;
        }
        let agrees = feature_definitions
            .iter()
            .filter(|definition| definition.identity.owner_feature_id() == Some(feature_id))
            .filter_map(placement::unique_complete_local_system)
            .all(|values| datum::plane_frames::definition_agrees(frame, values.get()));
        if !agrees {
            datum::plane_frames::note(
                &mut local_work_cap_losses,
                id,
                offset,
                datum::plane_frames::Refusal::FrameDefinition,
            );
        }
        agrees
    };
    datum_planes.retain(|plane| {
        plane
            .stored_frame()
            .is_some_and(|frame| agrees(plane.feature_id, plane.id, plane.offset_in_payload, frame))
    });
    datum_frames.retain(|plane| {
        agrees(
            plane.row.feature_id,
            plane.row.id,
            plane.row.offset,
            plane.frame,
        )
    });
    nonvisible_plane_frames.retain(|plane| {
        agrees(
            plane.row.feature_id,
            plane.row.id,
            plane.row.offset,
            plane.frame,
        )
    });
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
    let model_type = match version_line.split_ascii_whitespace().nth(1) {
        Some("PART") => Some("part"),
        Some("ASSEMBLY") => Some("assembly"),
        _ => None,
    };
    // discarded-value: failed expression re-evaluation preserves previously decoded curve expressions
    let _ = run_section_part(
        ctx,
        "section-curve-expressions",
        (&vis_span.0, vis_span.1, vis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            curve::reevaluate_expression_records(
                ctx,
                &mut curve_expressions,
                model_name
                    .as_ref()
                    .and_then(|model| relation_model_name(&model.name)),
                model_type,
                &relation_dimension_symbols,
            )
        },
    )?;
    let feature_revolution_extents =
        feature::rows::revolution_extents(&feature_rows, &model_dimensions);
    let placement_sources = placement::PlacementSources {
        feature_rows: &feature_rows,
        datums: &datum_planes,
        surface_rows: &surface_rows,
        model_planes: &plane_local_systems,
        outline_planes: &placement_outline_planes,
        plane_envelopes: &plane_envelopes,
        surface_parameters: &surface_parameters,
        geometry_tables: &feature_geometry_tables,
        affected_ids: &feature_affected_ids,
    };
    let mut feature_section_transforms = placement::resolve(
        &feature_definitions,
        &placement_sources,
        &feature_entity_tables,
    );
    let hidden_planes = run_section_part(
        ctx,
        "section-planes",
        (&novis_span.0, novis_span.1, novis_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || {
            let mut section_losses = Vec::new();
            let planes = plane_local_systems_for_section_data(
                ctx,
                nonvisible_geometry_sections.iter(),
                &nonvisible_rows_per_section,
                &nonvisible_params_per_section,
                &mut section_losses,
            )?;
            Ok((planes, section_losses))
        },
    )?
    .map_or_else(Vec::new, |(planes, notes)| {
        local_work_cap_losses.extend(notes);
        planes
    });
    placement::stored::reconcile(
        &mut feature_section_transforms,
        &feature_definitions,
        &placement_sources,
        &hidden_planes,
        &mut local_work_cap_losses,
    );
    let (feature_entities, feature_entity_references) = run_section_part(
        ctx,
        "section-feature-entities",
        (&feature_span.0, feature_span.1, feature_span.2),
        &mut local_work_cap_losses,
        &mut part_failures,
        || feature_entity_graph(sections),
    )?
    .unwrap_or_default();
    let declared_body_count = geomlists_value(sections, b"n_bodies\0");
    let first_quilt_ptr = geomlists_value(sections, b"first_quilt_ptr\0").or_else(|| {
        legacy_ascii
            .and_then(|framing| legacy_geom_depend_value(&framing.persistence, "first_quilt_ptr"))
    });

    let hole_places = cadmpeg_core::decode::exactly_one(
        sections
            .iter()
            .filter(|section| section.section.name() == "FeatDefs"),
    )
    .map(|section| crate::feature::hole_places::hole_places(section.region))
    .unwrap_or_default();
    let copies = sections
        .iter()
        .filter(|section| section.section.name() == "FeatDefs")
        .flat_map(|section| {
            crate::feature::definitions::copies::copies(section.region, section.scalars())
        })
        .collect();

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
            part_failures,
            local_work_cap_losses,
            unowned_physical_geometry,
            layout,
            census,
            principal_unit,
            unit_heap_conflict,
            binary_unit_conflict,
            family_table,
            legacy_family_table,
            general_tolerance,
            model_accuracy,
            declared_body_count,
            first_quilt_ptr,
            solid_geometry_root,
        },
        primitives,
        references,
        assembly,
        drawing,
        surfaces: SurfaceScan {
            withheld_cone_origin_surface_ids: BTreeSet::new(),
            withheld_cone_origin_curve_ids: BTreeSet::new(),
            withheld_cap_surface_ids: BTreeSet::new(),
            withheld_cap_curve_ids: BTreeSet::new(),
            rows: surface_rows,
            nonvisible_rows: nonvisible_surface_rows,
            row_owners: surface_row_owners,
            quilt_geometry_ids,
            quilt_bodies,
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
            prototype_field_refusals: prototype_refusals,
            nonvisible_prototype_field_refusals: nonvisible_prototype_refusals,
            legacy_chart_signs: crate::legacy_geometry::LegacyChartSigns::new(
                &legacy_geometry.carriers,
            ),
            legacy_carriers: legacy_geometry.carriers,
        },
        planes: PlaneScan {
            nonvisible_frames: nonvisible_plane_frames,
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
            datum_frames,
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
            cap_chart_pcurves,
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
            curve_end_faces: std::cell::OnceCell::new(),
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
            hole_places,
            copies,
        },
        plane_candidates: crate::plane::PlaneCandidateMemo::default(),
        surface_arrays: crate::surface::SurfaceArrayMemo::default(),
    })
}

fn scan_primitives_isolated(
    ctx: &DecodeContext<'_>,
    expanded_sections: &[ExpandedSection],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
    failures: &mut Vec<SectionPartFailure>,
) -> Result<PrimitiveScan, CodecError> {
    let mut double_xar_tables = Vec::new();
    let mut primitive_scalar_arrays = Vec::new();
    let mut primitive_triangle_strips = Vec::new();
    let mut conflicting_triangle_strips = Vec::new();
    let mut unread_triangle_strips = Vec::new();
    let mut primitive_namespace_seen = false;
    for section in expanded_sections {
        let end = section
            .source_offset
            .checked_add(section.compressed_length)
            .unwrap_or(section.source_offset);
        if let Some(tables) = run_section_part(
            ctx,
            "section-double-xar",
            (&section.name, section.source_offset, end),
            losses,
            failures,
            || crate::double_xar::tables(ctx, &section.name, &section.data),
        )? {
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
        }
        if section.name == "SolidPrimdata" {
            if primitive_namespace_seen {
                let message = format!(
                    "section `{}` at offset {} (section-primitives): duplicate SolidPrimdata identity namespace; skipped",
                    section.name, section.source_offset
                );
                losses.push(crate::loss::CreoLossCode::ContainerCensus.note(message.clone()));
                failures.push(SectionPartFailure {
                    kind: "section-primitives",
                    section_offset: section.source_offset,
                    section_end: end,
                    cause: cadmpeg_ir::unknown::part::Cause::Unreadable,
                    message,
                });
                continue;
            }
            primitive_namespace_seen = true;
            let arrays = primdata::scalar_arrays(&section.data);
            primitive_scalar_arrays.extend(arrays);
            let scan = primdata::triangle_strips(&section.data);
            primitive_triangle_strips.extend(scan.strips);
            conflicting_triangle_strips.extend(scan.conflicting);
            unread_triangle_strips.extend(scan.unread);
        }
    }
    Ok(PrimitiveScan {
        double_xar_tables,
        scalar_arrays: primitive_scalar_arrays,
        triangle_strips: primitive_triangle_strips,
        conflicting_triangle_strips,
        unread_triangle_strips,
    })
}

#[cfg(test)]
fn scan_primitives(
    ctx: &DecodeContext<'_>,
    expanded_sections: &[ExpandedSection],
) -> Result<PrimitiveScan, CodecError> {
    let mut double_xar_tables = Vec::new();
    let mut primitive_scalar_arrays = Vec::new();
    let mut primitive_triangle_strips = Vec::new();
    let mut conflicting_triangle_strips = Vec::new();
    let mut unread_triangle_strips = Vec::new();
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
            conflicting_triangle_strips.extend(scan.conflicting);
            unread_triangle_strips.extend(scan.unread);
        }
    }
    Ok(PrimitiveScan {
        double_xar_tables,
        scalar_arrays: primitive_scalar_arrays,
        triangle_strips: primitive_triangle_strips,
        conflicting_triangle_strips,
        unread_triangle_strips,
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

fn collect_section_records<'a, 'data: 'a, T>(
    sections: impl Iterator<Item = &'a ScannedSection<'data>>,
    mut decode: impl FnMut(&'a [u8]) -> Vec<T>,
    offset: impl FnMut(&T) -> usize,
    relocate: impl FnMut(&mut T, usize),
) -> Vec<T> {
    let Ok(records) = collect_relocated_records::<_, _, std::convert::Infallible>(
        sections.map(|s| (s.section.offset(), s.region)),
        |bytes| Ok(decode(bytes)),
        offset,
        relocate,
    );
    records
}

fn collect_relocated_records<S, T, E>(
    sections: impl Iterator<Item = (usize, S)>,
    mut decode: impl FnMut(S) -> Result<Vec<T>, E>,
    offset: impl FnMut(&T) -> usize,
    mut relocate: impl FnMut(&mut T, usize),
) -> Result<Vec<T>, E> {
    let mut records = Vec::new();
    for (base, section) in sections {
        records.extend(decode(section)?.into_iter().map(|mut record| {
            relocate(&mut record, base);
            record
        }));
    }
    records.as_mut_slice().sort_by_key(offset);
    Ok(records)
}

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
        let raw_is_compressed = section
            .raw_name
            .len()
            .checked_add(2_usize)
            .and_then(|payload_start| raw.get(payload_start..))
            .is_some_and(|payload| payload.starts_with(UNIX_COMPRESS_MAGIC));
        let expanded_carries_jpeg = expanded_section_for(scan, section)
            .is_some_and(|expanded| find(&expanded.data, &JPEG_MAGIC, 0).is_some());
        let carries_jpeg = if raw_is_compressed {
            expanded_carries_jpeg
        } else {
            find(raw, &JPEG_MAGIC, 0).is_some() || expanded_carries_jpeg
        };
        if carries_jpeg {
            return true;
        }
    }
    false
}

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

    if let Some(drawing) = &scan.drawing {
        let views = drawing
            .total_declared_views()
            .map_or_else(|| "overflow".to_owned(), |count| count.to_string());
        push_note(
            &mut notes,
            format_args!(
                "drawing metadata: {} sheet(s), {views} declared view(s), {} referenced model(s)",
                drawing.sheets.len(),
                drawing.referenced_models.len(),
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
mod tests;
