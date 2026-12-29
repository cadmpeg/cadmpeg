// SPDX-License-Identifier: Apache-2.0
//! `FeatDefs` / DEPDB feature definitions and owner binding.

use std::collections::{BTreeMap, BTreeSet};
use std::num::NonZeroU32;

use cadmpeg_core::decode::{bounded_len, index_from_u32, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FinitePoint2;

use crate::psb::{self, array_count_and_entity_ref, expand_compact_slot_code};
use crate::scalar;
use crate::uniqueness::{all_equal, exactly_one};

use super::corner::{corner, Carrier};
use super::entity::{generated_class_200_source_entity_ids, FeatureEntityTable};
use super::helpers::find_bytes;
use super::operations::FeatureOperation;
use super::rows::FeatureGeometryTable;
use super::segment_rows::{SegmentRow, SegmentRows};

mod section_frames;
pub(crate) mod section_owners;
mod table_header;

use table_header::TableHeader;

const EPS_PARAMETER_AGREEMENT: f64 = 1.0e-9;

fn preceding_byte(payload: &[u8], offset: usize) -> Option<u8> {
    payload.get(offset.checked_sub(1)?).copied()
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureParameterFrameKind {
    LocalSystem,
    Transform,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureParameterFrameOwner {
    PlacementRecord,
    SectionLocation,
    Other,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureParameterFrame {
    pub(crate) kind: FeatureParameterFrameKind,
    pub(crate) owner: FeatureParameterFrameOwner,
    pub(crate) body: Vec<u8>,
    pub(crate) decoded_values: Option<cadmpeg_ir::scalar::FiniteVector<12>>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, serde::Serialize)]
#[serde(tag = "kind", content = "value", rename_all = "snake_case")]
pub(crate) enum PlacementInstructionOffset {
    Zero,
    Value(f64),
    Unread,
}

impl PlacementInstructionOffset {
    pub(crate) fn is_zero(self) -> bool {
        matches!(self, Self::Zero)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeaturePlacementInstruction {
    pub(crate) kind: u32,
    pub(crate) offset_value: PlacementInstructionOffset,
    pub(crate) dimension_id: Option<u32>,
    pub(crate) reference_id: Option<u32>,
    pub(crate) geometry1_id: Option<u32>,
    pub(crate) geometry2_id: Option<u32>,
    pub(crate) member1: u32,
    pub(crate) member2: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PlacementInstructionScan {
    pub(crate) instructions: Vec<FeaturePlacementInstruction>,
    pub(crate) missing_rows: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum OutlinePhase {
    PreRollback,
    PostRollback,
    PostRegen,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureOutline {
    pub(crate) phase: OutlinePhase,
    pub(crate) local_scalars: [DecodedField<Option<f64>>; 6],
    pub(crate) offset: usize,
}

fn outline_scalars(payload: &[u8], cache: &scalar::ScalarCache) -> [DecodedField<Option<f64>>; 6] {
    let mut cursor = 0;
    let mut fields = std::array::from_fn(|_| DecodedField {
        value: None,
        body: Vec::new(),
    });
    for field in &mut fields {
        if cursor >= payload.len() || payload.get(cursor) == Some(&psb::token::NAMED_RECORD) {
            break;
        }
        let start = cursor;
        let value = if let Some((value, next)) = scalar::decode_in_lane(payload, cursor, cache) {
            cursor = next;
            Some(value)
        } else {
            cursor += 1;
            None
        };
        *field = DecodedField {
            value,
            body: payload[start..cursor].to_vec(),
        };
    }
    fields
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum ScalarLane {
    Value(f64),
    OpaqueFullWidth,
    Undefined,
}

impl ScalarLane {
    pub(crate) fn value(self) -> Option<f64> {
        match self {
            Self::Value(value) => Some(value),
            Self::OpaqueFullWidth | Self::Undefined => None,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) enum VariableType {
    Dimension,
    U,
    V,
    Radius,
    Parameter,
    Selector,
    Result,
    Auxiliary,
    Unknown(UnknownVariableType),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct UnknownVariableType(u32);

impl From<u32> for VariableType {
    fn from(code: u32) -> Self {
        match code {
            0 => Self::Dimension,
            1 => Self::U,
            2 => Self::V,
            3 => Self::Radius,
            4 => Self::Parameter,
            5 => Self::Selector,
            6 => Self::Result,
            7 => Self::Auxiliary,
            _ => Self::Unknown(UnknownVariableType(code)),
        }
    }
}

impl VariableType {
    pub(crate) fn code(self) -> u32 {
        match self {
            Self::Dimension => 0,
            Self::U => 1,
            Self::V => 2,
            Self::Radius => 3,
            Self::Parameter => 4,
            Self::Selector => 5,
            Self::Result => 6,
            Self::Auxiliary => 7,
            Self::Unknown(UnknownVariableType(code)) => code,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureVariableRow {
    pub(crate) variable_type: VariableType,
    pub(crate) key: u32,
    pub(crate) value: ScalarLane,
    pub(crate) value_body: Vec<u8>,
    pub(crate) guess: ScalarLane,
    pub(crate) guess_body: Vec<u8>,
    pub(crate) known: Option<u32>,
    pub(crate) homogeneity: Option<u32>,
    pub(crate) uvar_id: Option<u32>,
    pub(crate) offset: usize,
}

#[cfg(test)]
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureSectionPoint {
    pub(crate) point_id: u32,
    pub(crate) u: Option<f64>,
    pub(crate) v: Option<f64>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureVariableTable {
    pub(crate) declared_count: u32,
    pub(crate) entity_ref: Option<u32>,
    pub(crate) rows: Vec<FeatureVariableRow>,
    pub(crate) rows_end: usize,
    pub(crate) offset: usize,
}

#[derive(Debug)]
pub(crate) struct ReconciledPoints<T> {
    pub(crate) points: BTreeMap<u32, T>,
    pub(crate) ambiguous: BTreeSet<u32>,
}

impl FeatureVariableTable {
    pub(crate) fn is_complete(&self) -> bool {
        usize::try_from(self.declared_count).ok() == Some(self.rows.len())
    }

    #[cfg(test)]
    pub(crate) fn points(&self) -> Vec<FeatureSectionPoint> {
        let mut coordinates = BTreeMap::<u32, (Option<f64>, Option<f64>)>::new();
        for row in self
            .rows
            .iter()
            .filter(|row| matches!(row.variable_type, VariableType::U | VariableType::V))
        {
            coordinates.entry(row.key).or_insert((None, None));
        }
        for (&point_id, point) in &mut coordinates {
            let mut u_rows = self
                .rows
                .iter()
                .filter(|row| row.key == point_id && row.variable_type == VariableType::U);
            let u = u_rows.next();
            if u_rows.next().is_none() {
                point.0 = u.and_then(|row| row.value.value());
            }
            let mut v_rows = self
                .rows
                .iter()
                .filter(|row| row.key == point_id && row.variable_type == VariableType::V);
            let v = v_rows.next();
            if v_rows.next().is_none() {
                point.1 = v.and_then(|row| row.value.value());
            }
        }
        coordinates
            .into_iter()
            .map(|(point_id, (u, v))| FeatureSectionPoint { point_id, u, v })
            .collect()
    }

    pub(crate) fn reconciled_points(&self) -> ReconciledPoints<[Option<f64>; 2]> {
        let mut by_point = BTreeMap::new();
        for row in self
            .rows
            .iter()
            .filter(|row| matches!(row.variable_type, VariableType::U | VariableType::V))
        {
            by_point.entry(row.key).or_insert_with(Vec::new).push(row);
        }
        let mut points = BTreeMap::new();
        let mut ambiguous = BTreeSet::new();
        for (point_id, rows) in by_point {
            let mut point = [None; 2];
            let mut conflict = false;
            for coordinate in 0..2 {
                let variable_type = [VariableType::U, VariableType::V][coordinate];
                match reconcile_scalar_rows(
                    rows.iter()
                        .filter(|row| row.variable_type == variable_type)
                        .map(|row| row.value),
                ) {
                    Ok(value) => point[coordinate] = value.map(cadmpeg_ir::scalar::FiniteReal::get),
                    Err(()) => conflict = true,
                }
            }
            if conflict {
                ambiguous.insert(point_id);
            } else {
                points.insert(point_id, point);
            }
        }
        ReconciledPoints { points, ambiguous }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEquation {
    pub(crate) equation_id: u32,
    pub(crate) function_id: u32,
    pub(crate) explicit_argument_count: Option<u32>,
    pub(crate) arguments: Vec<Option<u32>>,
    pub(crate) arguments_body: Vec<u8>,
    pub(crate) auxiliary_body: Vec<u8>,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureEquationTable {
    pub(crate) declared_count: u32,
    pub(crate) entity_ref: Option<u32>,
    pub(super) prototype_body: Vec<u8>,
    pub(crate) rows: Vec<FeatureEquation>,
    pub(crate) offset: usize,
}

impl FeatureVariableTable {
    pub(crate) fn opaque_value_keys(&self) -> BTreeSet<(VariableType, u32)> {
        self.rows
            .iter()
            .filter(|row| row.value == ScalarLane::OpaqueFullWidth)
            .map(|row| (row.variable_type, row.key))
            .collect()
    }
}

impl FeatureEquationTable {
    pub(crate) fn rows_without_opaque_values<'a>(
        &'a self,
        variables: &'a FeatureVariableTable,
    ) -> impl Iterator<Item = &'a FeatureEquation> {
        let opaque = variables.opaque_value_keys();
        self.rows.iter().filter(move |equation| {
            equation.arguments.iter().flatten().all(|ordinal| {
                variables
                    .rows
                    .get(index_from_u32(*ordinal))
                    .is_none_or(|row| !opaque.contains(&(row.variable_type, row.key)))
            })
        })
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum FeatureSegmentKind {
    Line([u32; 2]),
    Arc([u32; 2]),
    Point(u32),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSegment {
    pub(crate) kind: FeatureSegmentKind,
    pub(crate) directions: [Option<u32>; 3],
    pub(crate) center_id: Option<u32>,
    pub(crate) arc_orientation: Option<u32>,
    pub(crate) vertical_horizontal: Option<u32>,
    pub(crate) radius_ref: Option<u32>,
    pub(crate) radius2_ref: Option<u32>,
    pub(crate) external_id: u32,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

impl FeatureSegment {
    pub(crate) fn point_ids(&self) -> [u32; 2] {
        match self.kind {
            FeatureSegmentKind::Line(points) | FeatureSegmentKind::Arc(points) => points,
            FeatureSegmentKind::Point(point) => [point; 2],
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureCircleSegment {
    pub(crate) center_id: u32,
    pub(crate) radius_ref: u32,
    pub(crate) external_id: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeaturePointSegment {
    pub(crate) point_id: u32,
    pub(crate) external_id: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureCenteredLineSegment {
    pub(crate) center_id: u32,
    pub(crate) external_id: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureReferenceLineSegment {
    pub(crate) directions: [Option<u32>; 3],
    pub(crate) point_ids: [Option<u32>; 2],
    pub(crate) vertical_horizontal: Option<u32>,
    pub(crate) external_id: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureBoundedCurveSegment {
    pub(crate) directions: [Option<u32>; 3],
    pub(crate) point_ids: [u32; 2],
    pub(crate) center_id: Option<u32>,
    pub(crate) arc_orientation: Option<u32>,
    pub(crate) vertical_horizontal: Option<u32>,
    pub(crate) radius_ref: Option<u32>,
    pub(crate) radius2_ref: Option<u32>,
    pub(crate) external_id: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureConicSegment {
    pub(crate) center_id: u32,
    pub(crate) first_coefficient_ref: u32,
    pub(crate) second_coefficient_ref: u32,
    pub(crate) external_id: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureOpaqueSegment {
    pub(crate) kind: u32,
    pub(crate) directions: [Option<u32>; 3],
    pub(crate) point_ids: [Option<u32>; 2],
    pub(crate) center_id: Option<u32>,
    pub(crate) arc_orientation: Option<u32>,
    pub(crate) vertical_horizontal: Option<u32>,
    pub(crate) radius_ref: Option<u32>,
    pub(crate) radius2_ref: Option<u32>,
    pub(crate) external_id: u32,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSegmentTable {
    pub(crate) declared_count: u32,
    pub(crate) has_elided_prototype: bool,
    pub(crate) entity_ref: Option<u32>,
    pub(crate) rows: SegmentRows,
    pub(crate) offset: usize,
}

impl FeatureSegmentTable {
    pub(crate) fn is_complete(&self) -> bool {
        !self.rows.has_skipped_bytes()
            && usize::try_from(self.declared_count).ok()
                == Some(usize::from(self.has_elided_prototype) + self.rows.len())
    }

    pub(crate) fn unique_segment(&self, external_id: u32) -> Option<&FeatureSegment> {
        match self.rows.get(external_id)? {
            SegmentRow::Ordinary(row) => Some(row),
            _ => None,
        }
    }

    pub(crate) fn segment(&self, external_id: u32) -> Option<&FeatureSegment> {
        self.is_complete().then_some(())?;
        self.unique_segment(external_id)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TrimEntityKind {
    Line,
    Arc { center_vertex: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureTrimEntity {
    pub(crate) external_id: u32,
    pub(crate) mode: Option<u32>,
    pub(crate) vertices: [u32; 2],
    pub(crate) kind: TrimEntityKind,
    pub(crate) offset: usize,
}

impl FeatureTrimEntity {
    pub(crate) fn center_vertex(&self) -> Option<u32> {
        match self.kind {
            TrimEntityKind::Line => None,
            TrimEntityKind::Arc { center_vertex } => Some(center_vertex),
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureTrimBucket {
    pub(crate) index: u32,
    pub(crate) declared_entry_count: u32,
    pub(crate) decoded_entry_count: Option<u32>,
    pub(crate) offset: usize,
}

impl FeatureTrimBucket {
    fn is_complete(&self) -> bool {
        self.decoded_entry_count == Some(self.declared_entry_count)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureTrimEntityTable {
    pub(crate) declared_count: Option<u32>,
    pub(crate) entity_ref: Option<u32>,
    pub(crate) entry_ref: Option<u32>,
    pub(crate) buckets: Vec<FeatureTrimBucket>,
    pub(crate) rows: Vec<FeatureTrimEntity>,
    pub(crate) solved_external_ids: Vec<u32>,
    pub(crate) offset: usize,
}

impl FeatureTrimEntityTable {
    fn has_complete_bucket_index_sequence(&self) -> bool {
        complete_bucket_index_sequence(self.declared_count, &self.buckets)
    }

    pub(crate) fn has_complete_bucket_frame(&self) -> bool {
        self.has_complete_bucket_index_sequence()
            && self.buckets.iter().all(FeatureTrimBucket::is_complete)
    }

    pub(crate) fn has_unique_external_ids(&self) -> bool {
        self.unique_external_ids().is_some()
    }

    pub(crate) fn unique_external_ids(&self) -> Option<std::collections::BTreeSet<u32>> {
        let mut ids = std::collections::BTreeSet::new();
        self.rows
            .iter()
            .all(|row| ids.insert(row.external_id))
            .then_some(ids)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureTrimVertex {
    pub(crate) vertex_id: u32,
    pub(crate) entities: Vec<u32>,
    pub(crate) section_coordinates: Option<cadmpeg_ir::scalar::FinitePoint2>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureTrimVertexTable {
    pub(crate) declared_count: Option<u32>,
    pub(crate) entity_ref: Option<u32>,
    pub(crate) entry_ref: Option<u32>,
    pub(crate) buckets: Vec<FeatureTrimBucket>,
    pub(crate) rows: Vec<FeatureTrimVertex>,
    pub(crate) offset: usize,
}

impl FeatureTrimVertexTable {
    fn has_complete_bucket_index_sequence(&self) -> bool {
        complete_bucket_index_sequence(self.declared_count, &self.buckets)
    }

    pub(crate) fn has_complete_bucket_frame(&self) -> bool {
        self.has_complete_bucket_index_sequence()
            && self.buckets.iter().all(FeatureTrimBucket::is_complete)
    }
}

fn complete_bucket_index_sequence(
    declared_count: Option<u32>,
    buckets: &[FeatureTrimBucket],
) -> bool {
    declared_count.is_none_or(|count| {
        usize::try_from(count).ok() == Some(buckets.len())
            && buckets.iter().map(|bucket| bucket.index).eq(0..count)
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureOrderRow {
    pub(crate) external_id: u32,
    pub(crate) internal_id: u32,
    pub(crate) bitmask: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureOrderTable {
    pub(crate) declared_count: u32,
    pub(crate) has_prototype: bool,
    pub(crate) entity_ref: Option<u32>,
    pub(crate) rows: Vec<FeatureOrderRow>,
    pub(crate) offset: usize,
}

impl FeatureOrderTable {
    pub(crate) fn is_complete(&self) -> bool {
        usize::try_from(self.declared_count).ok()
            == Some(usize::from(self.has_prototype) + self.rows.len())
    }

    pub(crate) fn external_id(&self, internal_id: u32) -> Option<u32> {
        self.bijective_partner(internal_id, |row| (row.internal_id, row.external_id))
    }

    pub(crate) fn internal_id(&self, external_id: u32) -> Option<u32> {
        self.bijective_partner(external_id, |row| (row.external_id, row.internal_id))
    }

    fn bijective_partner(
        &self,
        key: u32,
        pair: impl Fn(&FeatureOrderRow) -> (u32, u32),
    ) -> Option<u32> {
        let partner = self.only_partner(key, &pair)?;
        let inverse = self.only_partner(partner, |row| {
            let (first, second) = pair(row);
            (second, first)
        })?;
        (inverse == key).then_some(partner)
    }

    fn only_partner(&self, key: u32, pair: impl Fn(&FeatureOrderRow) -> (u32, u32)) -> Option<u32> {
        self.is_complete().then_some(())?;
        all_equal(
            self.rows
                .iter()
                .map(pair)
                .filter(|&(candidate, _)| candidate == key)
                .map(|(_, partner)| partner),
        )
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum BinaryFlag {
    Clear,
    Set,
}

impl BinaryFlag {
    fn decode(value: u8) -> Option<Self> {
        match value {
            0 => Some(Self::Clear),
            1 => Some(Self::Set),
            _ => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Default)]
pub(crate) struct FeatureSectionOrientation {
    pub(crate) section_flip: Option<BinaryFlag>,
    pub(crate) reference_type: Option<u32>,
    pub(crate) segment_id: Option<u32>,
    pub(crate) reference_flip: Option<BinaryFlag>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSectionReferencePlane {
    pub(crate) plane_entity_id: u32,
    pub(crate) reference_type: Option<u32>,
    pub(crate) external_reference_id: Option<u32>,
    pub(crate) segment_id: Option<u32>,
    pub(crate) sub_index: Option<u32>,
    pub(crate) reference_flip: Option<BinaryFlag>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSection3d {
    pub(crate) sketch_plane_entity_id: Option<u32>,
    pub(crate) sketch_plane_flip: Option<BinaryFlag>,
    pub(crate) reference_planes: ReferencePlanes,
    pub(crate) reference_plane_datum_geometry_id: Option<u32>,
    pub(crate) orientation: FeatureSectionOrientation,
    pub(crate) dimension_ids: Vec<u32>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum ReferencePlanes {
    Named(Vec<u32>),
    Positional(Vec<FeatureSectionReferencePlane>),
}

impl ReferencePlanes {
    pub(crate) fn entity_ids(&self) -> impl Iterator<Item = u32> + '_ {
        let (named, positional): (&[u32], &[FeatureSectionReferencePlane]) = match self {
            Self::Named(ids) => (ids, &[]),
            Self::Positional(rows) => (&[], rows),
        };
        named
            .iter()
            .copied()
            .chain(positional.iter().map(|row| row.plane_entity_id))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DimensionUnit {
    /// Type `0x0a` angle value stored in radians.
    Radians,
    Millimeters,
    SchemaDefined,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureDimensionReference {
    pub(crate) item_id: Option<u32>,
    pub(crate) sense: Option<u32>,
    pub(crate) point: [Option<u32>; 2],
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureDimensionReferenceTable {
    pub(crate) declared_count: u32,
    pub(crate) entity_ref: Option<u32>,
    pub(crate) rows: Vec<FeatureDimensionReference>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum DimensionValue {
    Resolved(f64),
    UnresolvedToken(Vec<u8>),
    Undefined,
}

impl DimensionValue {
    fn decoded(value: Option<f64>, body: &[u8]) -> Self {
        match value {
            Some(value) => Self::Resolved(value),
            None => match body {
                [0x00, _, _] | [0x01, _, _, _] => Self::UnresolvedToken(body.to_vec()),
                _ => Self::Undefined,
            },
        }
    }

    pub(crate) fn resolved(&self) -> Option<f64> {
        match self {
            Self::Resolved(value) => Some(*value),
            Self::UnresolvedToken(_) | Self::Undefined => None,
        }
    }

    pub(crate) fn unresolved_token(&self) -> Option<&[u8]> {
        match self {
            Self::UnresolvedToken(token) => Some(token),
            Self::Resolved(_) | Self::Undefined => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureDimension {
    pub(crate) dimension_type: u32,
    pub(crate) value: DimensionValue,
    pub(crate) value_body: Vec<u8>,
    pub(crate) direction_byte: u8,
    pub(crate) auxiliary_value: Option<f64>,
    pub(crate) auxiliary_body: Vec<u8>,
    pub(crate) external_id: u32,
    pub(crate) references: Option<FeatureDimensionReferenceTable>,
    pub(crate) offset: usize,
}

impl FeatureDimension {
    pub(crate) fn unit(&self) -> DimensionUnit {
        dimension_unit(self.dimension_type)
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureDimensionTable {
    pub(crate) declared_count: u32,
    pub(crate) entity_ref: Option<u32>,
    pub(crate) rows: Vec<FeatureDimension>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureRelation {
    pub(crate) relation_id: u32,
    pub(crate) used: u32,
    pub(crate) operands: Vec<u8>,
    pub(crate) operand_vectors: Option<[[Option<u32>; 4]; 3]>,
    /// The stored token `f6` is minus one.
    pub(crate) sign: i64,
    pub(crate) dimension_id: Option<u32>,
    pub(crate) relation_type: u32,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

impl FeatureRelation {
    /// The index of the relation's dimension in the section's dimension table.
    pub(crate) fn dimension_ordinal(&self) -> Option<usize> {
        usize::try_from(self.dimension_id?).ok()
    }

    pub(crate) fn bound_radius(&self) -> Option<u32> {
        if self.relation_type != 14 || self.sign != 1 {
            return None;
        }
        let vectors = self.operand_vectors?;
        let [Some(radius), Some(0), Some(0), Some(0)] = vectors[0] else {
            return None;
        };
        (vectors[1] == [Some(0); 4] && vectors[2] == [Some(15), Some(0), Some(0), Some(0)])
            .then_some(radius)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureRelationTable {
    pub(crate) declared_count: u32,
    pub(crate) entity_ref: Option<u32>,
    pub(crate) rows: Vec<FeatureRelation>,
    pub(crate) skamps: Option<SolverSubtable<FeatureSkamp>>,
    pub(crate) triples: Option<SolverSubtable<FeatureRelationTriple>>,
    pub(crate) rows_end: Option<usize>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum SolverSubtable<T> {
    Declared {
        header: FeatureSolverTableHeader,
        rows: Vec<T>,
        rows_end: Option<usize>,
    },
    Unframed(NonEmptySolverRows<T>),
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct NonEmptySolverRows<T>(Vec<T>);

impl<T> SolverSubtable<T> {
    fn from_parts(
        header: Option<FeatureSolverTableHeader>,
        (rows, rows_end): (Vec<T>, Option<usize>),
    ) -> Option<Self> {
        match header {
            Some(header) => Some(Self::Declared {
                header,
                rows,
                rows_end,
            }),
            None if rows.is_empty() => None,
            None => Some(Self::Unframed(NonEmptySolverRows(rows))),
        }
    }

    pub(crate) fn header(&self) -> Option<&FeatureSolverTableHeader> {
        match self {
            Self::Declared { header, .. } => Some(header),
            Self::Unframed(_) => None,
        }
    }

    #[cfg(test)]
    pub(crate) fn header_mut(&mut self) -> Option<&mut FeatureSolverTableHeader> {
        match self {
            Self::Declared { header, .. } => Some(header),
            Self::Unframed(_) => None,
        }
    }

    fn rows(&self) -> &[T] {
        match self {
            Self::Declared { rows, .. } => rows,
            Self::Unframed(rows) => &rows.0,
        }
    }

    #[cfg(test)]
    pub(crate) fn rows_mut(&mut self) -> &mut [T] {
        match self {
            Self::Declared { rows, .. } => rows,
            Self::Unframed(rows) => &mut rows.0,
        }
    }

    pub(crate) fn is_complete(&self) -> bool {
        match self {
            Self::Declared { header, rows, .. } => {
                cadmpeg_core::decode::index_from_u32(header.declared_count) == rows.len()
            }
            Self::Unframed(_) => false,
        }
    }

    pub(crate) fn missing_rows(&self) -> usize {
        match self {
            Self::Declared { header, rows, .. } => {
                let declared = cadmpeg_core::decode::index_from_u32(header.declared_count);
                if declared > rows.len() {
                    declared - rows.len()
                } else {
                    0
                }
            }
            Self::Unframed(_) => 0,
        }
    }
}

pub(crate) trait HasOffset {
    fn offset_mut(&mut self) -> &mut usize;
}

impl HasOffset for FeatureSkamp {
    fn offset_mut(&mut self) -> &mut usize {
        &mut self.offset
    }
}

impl HasOffset for FeatureRelationTriple {
    fn offset_mut(&mut self) -> &mut usize {
        &mut self.offset
    }
}

impl<T: HasOffset> SolverSubtable<T> {
    pub(crate) fn shift_offsets(&mut self, delta: usize) {
        let rows = match self {
            Self::Declared {
                header,
                rows,
                rows_end,
            } => {
                header.offset += delta;
                if let Some(end) = rows_end {
                    *end += delta;
                }
                rows
            }
            Self::Unframed(rows) => &mut rows.0,
        };
        for row in rows {
            *row.offset_mut() += delta;
        }
    }
}

impl FeatureRelationTable {
    pub(crate) fn skamps(&self) -> &[FeatureSkamp] {
        self.skamps.as_ref().map_or(&[], SolverSubtable::rows)
    }

    pub(crate) fn triples(&self) -> &[FeatureRelationTriple] {
        self.triples.as_ref().map_or(&[], SolverSubtable::rows)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSolverTableHeader {
    pub(crate) declared_count: u32,
    pub(crate) entity_ref: u32,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSkampItem {
    pub(crate) entity_id: u32,
    pub(crate) sense: u32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSkamp {
    pub(crate) id: u32,
    pub(crate) kind: u32,
    pub(crate) flags: u32,
    pub(crate) status: u32,
    pub(crate) items: Vec<FeatureSkampItem>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureRelationTriple {
    pub(crate) relation_id: Option<u32>,
    pub(crate) equation_id: Option<u32>,
    pub(crate) skamp_id: Option<u32>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureSavedLine {
    pub(crate) entity_id: u32,
    pub(crate) references: Vec<u32>,
    pub(crate) attributes: Vec<cadmpeg_ir::native::bytes::NativeBytes<[u8; 5]>>,
    pub(crate) endpoints: [[Option<f64>; 3]; 2],
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureSavedArc {
    pub(crate) entity_id: u32,
    pub(crate) center: [Option<f64>; 3],
    pub(crate) radius: Option<f64>,
    pub(crate) endpoints: [[Option<f64>; 3]; 2],
    pub(crate) parameters: [Option<f64>; 2],
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureSavedCircle {
    pub(crate) entity_id: u32,
    pub(crate) center: [Option<f64>; 3],
    pub(crate) radius: Option<f64>,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureSavedConic {
    pub(crate) entity_id: u32,
    pub(crate) endpoints: [[Option<f64>; 3]; 2],
    pub(crate) parameters: [Option<f64>; 2],
    pub(crate) coefficients: [Option<f64>; 2],
    pub(crate) local_system: Option<cadmpeg_ir::scalar::FiniteVector<12>>,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct DecodedField<T> {
    pub(crate) value: T,
    pub(crate) body: Vec<u8>,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureSavedSpline {
    pub(crate) entity_id: Option<u32>,
    pub(crate) declared_point_count: Option<u32>,
    pub(crate) interpolation_points: Vec<[f64; 3]>,
    pub(crate) interpolation_points_body: Vec<u8>,
    pub(crate) endpoint_tangents: Option<DecodedField<[[f64; 3]; 2]>>,
    pub(crate) parameters: Option<DecodedField<Vec<f64>>>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct FeatureSavedDummy {
    pub(crate) entity_id: Option<u32>,
    pub(crate) body: Vec<u8>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum FeatureSavedEntity {
    Line(FeatureSavedLine),
    Arc(FeatureSavedArc),
    Circle(FeatureSavedCircle),
    Conic(FeatureSavedConic),
    Spline(FeatureSavedSpline),
    Dummy(FeatureSavedDummy),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureSavedSection {
    pub(crate) entities: Vec<FeatureSavedEntity>,
    pub(crate) offset: usize,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FeatureDefinition {
    pub(crate) identity: DefinitionIdentity,
    pub(crate) body: Vec<u8>,
    pub(crate) parameter_frames: Vec<FeatureParameterFrame>,
    pub(crate) outlines: Vec<FeatureOutline>,
    pub(crate) variables: Option<FeatureVariableTable>,
    pub(crate) segments: Option<FeatureSegmentTable>,
    pub(crate) trim_entities: Option<FeatureTrimEntityTable>,
    pub(crate) trim_vertices: Option<FeatureTrimVertexTable>,
    pub(crate) order_table: Option<FeatureOrderTable>,
    pub(crate) section_3d: Option<FeatureSection3d>,
    pub(crate) dimensions: Option<FeatureDimensionTable>,
    pub(crate) relations: Option<FeatureRelationTable>,
    pub(crate) saved_section: Option<FeatureSavedSection>,
    pub(crate) offset: usize,
}

pub(crate) struct DefinitionBodyPosition<'a> {
    definition: &'a FeatureDefinition,
    relative: usize,
}

pub(crate) struct SourcePosition(usize);

impl FeatureDefinition {
    pub(crate) fn body_position(
        &self,
        relative: usize,
    ) -> Result<DefinitionBodyPosition<'_>, CodecError> {
        if relative >= self.body.len() {
            return Err(CodecError::malformed(
                "Creo definition body position is outside its body",
            ));
        }
        Ok(DefinitionBodyPosition {
            definition: self,
            relative,
        })
    }
}

impl DefinitionBodyPosition<'_> {
    pub(crate) fn source(self) -> Result<SourcePosition, CodecError> {
        self.definition
            .offset
            .checked_add(self.relative)
            .map(SourcePosition)
            .ok_or_else(|| CodecError::malformed("Creo definition source position overflows"))
    }
}

impl SourcePosition {
    pub(crate) fn get(self) -> usize {
        self.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum DefinitionIdentity {
    Parsed {
        schema_id: Option<NonZeroU32>,
        owner_feature_id: Option<u32>,
    },
    BoundOwner {
        schema_id: Option<NonZeroU32>,
        owner_feature_id: u32,
    },
}

impl DefinitionIdentity {
    pub(crate) fn id(self) -> u32 {
        match self {
            Self::Parsed { schema_id, .. } => schema_id.map_or(0, NonZeroU32::get),
            Self::BoundOwner {
                owner_feature_id, ..
            } => owner_feature_id,
        }
    }

    pub(crate) fn schema_id(self) -> Option<NonZeroU32> {
        match self {
            Self::Parsed { schema_id, .. } | Self::BoundOwner { schema_id, .. } => schema_id,
        }
    }

    pub(crate) fn owner_feature_id(self) -> Option<u32> {
        match self {
            Self::Parsed {
                owner_feature_id, ..
            } => owner_feature_id,
            Self::BoundOwner {
                owner_feature_id, ..
            } => Some(owner_feature_id),
        }
    }
}

fn decode_parameter_scalar(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<(f64, usize)> {
    const DICT_PREFIXES: &[u8] = &[
        0x5e, 0x60, 0x68, 0x6f, 0x71, 0x74, 0x81, 0x85, 0x8b, 0x90, 0x91, 0x99, 0xa1, 0xa2, 0xb7,
    ];
    let prefix = *payload.get(offset)?;
    if DICT_PREFIXES.contains(&prefix) && offset + 7 <= end {
        let (first, second) = if prefix == 0xb7 {
            (0x3f, 0xe4)
        } else {
            // wrapping-exception: DICT prefix remapping reconstructs the low IEEE byte modulo 256
            let second = prefix.wrapping_sub(0x8b);
            (if second >= 0x80 { 0x3f } else { 0x40 }, second)
        };
        return scalar::ieee7_with_prefix(payload, offset, first, second);
    }
    if let Some((value, next)) =
        scalar::decode_in_lane(payload, offset, cache).filter(|(_, next)| *next <= end)
    {
        return Some((value, next));
    }
    None
}

fn variable_row_trailing_fields(payload: &[u8], mut cursor: usize, end: usize) -> Option<[u32; 3]> {
    let mut fields = [0; 3];
    for field in &mut fields {
        let (value, next) = psb::compact_int(payload, cursor)?;
        (next <= end).then_some(())?;
        *field = value;
        cursor = next;
    }
    (cursor == end).then_some(fields)
}

fn unresolved_variable_guess_end(payload: &[u8], offset: usize, end: usize) -> Option<usize> {
    let delimiter = payload
        .get(offset + 1..end)?
        .iter()
        .position(|&byte| byte == 0xe2)
        .map(|relative| offset + 1 + relative)?;
    let mut suffixes = (offset + 1..delimiter).filter(|&trailing_start| {
        variable_row_trailing_fields(payload, trailing_start, delimiter).is_some()
    });
    let suffix = suffixes.next()?;
    suffixes.next().is_none().then_some(suffix)
}

fn decode_variable_scalar(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> (ScalarLane, usize) {
    let Some(&prefix) = payload.get(offset).filter(|_| offset < end) else {
        return (ScalarLane::Undefined, offset);
    };
    if matches!(prefix, 0x90 | 0xd7) && offset + 7 <= end {
        let mut raw = [0; 8];
        raw[..2].copy_from_slice(if prefix == 0x90 {
            &[0x40, 0x05]
        } else {
            &[0xc0, 0x05]
        });
        raw[2..].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (ScalarLane::Value(f64::from_be_bytes(raw)), offset + 7);
    }
    if prefix == 0xd5 && offset + 7 <= end {
        let mut raw = [0; 8];
        raw[0] = 0xbf;
        raw[1..7].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (ScalarLane::Value(f64::from_be_bytes(raw)), offset + 7);
    }
    if prefix == 0x4f && offset + 7 <= end {
        let mut raw = [0; 8];
        raw[0] = 0x3f;
        raw[1..7].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (ScalarLane::Value(f64::from_be_bytes(raw)), offset + 7);
    }
    if matches!(prefix, 0x19 | 0x28 | 0x32 | 0x37 | 0x41) && offset + 8 <= end {
        let mut raw = [0; 8];
        raw[0] = 0x3f;
        raw[1..].copy_from_slice(&payload[offset + 1..offset + 8]);
        // endian-exception: reconstructed-scalar
        return (ScalarLane::Value(f64::from_be_bytes(raw)), offset + 8);
    }
    if prefix == 0x31 && offset + 7 <= end {
        let mut raw = [0; 8];
        raw[0] = 0x40;
        raw[1..7].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (ScalarLane::Value(f64::from_be_bytes(raw)), offset + 7);
    }
    let variable_dict = match prefix {
        0xad => Some([0x3f, 0xd9]),
        0x51
        | 0x53..=0xa3
        | 0xa7..=0xae
        | 0xb3
        | 0xbd
        | 0xc3
        | 0xc6..=0xce
        | 0xd0
        | 0xd2
        | 0xd4
        | 0xd6
        | 0xd8
        | 0xda
        | 0xdd => scalar::dict_head(prefix).map(u16::to_be_bytes),
        _ => None,
    };
    if let (Some(head), Some(tail), true) = (
        variable_dict,
        payload.get(offset + 1..offset + 7),
        offset + 7 <= end,
    ) {
        let mut raw = [0; 8];
        raw[..2].copy_from_slice(&head);
        raw[2..].copy_from_slice(tail);
        // endian-exception: reconstructed-scalar
        return (ScalarLane::Value(f64::from_be_bytes(raw)), offset + 7);
    }
    if prefix == 0x18
        && payload
            .get(offset + 1)
            .is_some_and(|next| matches!(next, 0x18 | 0xe0 | 0xe2 | 0xe3 | 0x10 | 0xe4 | 0xe6))
    {
        return (ScalarLane::Value(0.0), offset + 1);
    }
    if prefix == 0x18 && unresolved_variable_guess_end(payload, offset + 1, end).is_some() {
        return (ScalarLane::Value(0.0), offset + 1);
    }
    if prefix == 0xed && offset + 9 <= end {
        return (ScalarLane::OpaqueFullWidth, offset + 9);
    }
    decode_parameter_scalar(payload, offset, end, cache)
        .map_or((ScalarLane::Undefined, offset + 1), |(value, next)| {
            (ScalarLane::Value(value), next)
        })
}

fn decode_section_coordinate_scalar(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> (ScalarLane, usize) {
    match payload.get(offset) {
        Some(0x00 | 0x34) if offset + 3 <= end => return (ScalarLane::Undefined, offset + 3),
        Some(0x01) if offset + 4 <= end => return (ScalarLane::Undefined, offset + 4),
        _ => {}
    }
    let world_lead = match payload.get(offset) {
        Some(0x2d) => Some(0x40),
        Some(0x46) => Some(0xc0),
        _ => None,
    };
    if let Some(lead) = world_lead.filter(|_| offset + 8 <= end) {
        let mut raw = [0; 8];
        raw[0] = lead;
        raw[1..].copy_from_slice(&payload[offset + 1..offset + 8]);
        // endian-exception: reconstructed-scalar
        return (ScalarLane::Value(f64::from_be_bytes(raw)), offset + 8);
    }
    if payload.get(offset) == Some(&0xde) && offset + 7 <= end {
        let mut raw = [0; 8];
        raw[..2].copy_from_slice(&[0xc0, 0x10]);
        raw[2..].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (ScalarLane::Value(f64::from_be_bytes(raw)), offset + 7);
    }
    decode_variable_scalar(payload, offset, end, cache)
}

fn decode_typed_variable_field(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
    variable_type: VariableType,
) -> (ScalarLane, usize) {
    if payload.get(offset) == Some(&0xed) {
        return payload
            .get(..end)
            .and_then(|bounded| scalar::decode_section_full_width_scalar(bounded, offset))
            .map_or((ScalarLane::Undefined, offset), |(value, next)| {
                (
                    if matches!(variable_type, VariableType::U | VariableType::V)
                        && value.is_finite()
                    {
                        ScalarLane::Value(value)
                    } else {
                        ScalarLane::OpaqueFullWidth
                    },
                    next,
                )
            });
    }
    decode_section_coordinate_scalar(payload, offset, end, cache)
}

fn decode_variable_guess(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
    variable_type: VariableType,
) -> (ScalarLane, usize) {
    if payload.get(offset) == Some(&0x18) {
        let suffix = (0..3).try_fold(offset + 1, |at, _| {
            let (_, next) = psb::compact_int(payload, at).filter(|_| at < end)?;
            Some(next)
        });
        let ends = |at| at == end || matches!(payload.get(at), Some(0xe0..=0xe3 | 0xf1..=0xf3));
        if suffix.is_some_and(ends) {
            return (ScalarLane::Value(0.0), offset + 1);
        }
    }
    let decoded = decode_typed_variable_field(payload, offset, end, cache, variable_type);
    // A full-width opener owns exactly nine bytes. A short image cannot use
    // the legacy opaque-guess suffix search to borrow its delimiter bytes.
    if payload.get(offset) == Some(&0xed) {
        return decoded;
    }
    if decoded.0 == ScalarLane::Undefined {
        if let Some(next) = unresolved_variable_guess_end(payload, offset, end) {
            return (ScalarLane::Undefined, next);
        }
    }
    decoded
}

fn variable_named_field(payload: &[u8], cursor: usize, name: &[u8]) -> Option<usize> {
    let field = psb::token_at(payload, cursor)?;
    let end = cursor.checked_add(field.length)?;
    (field.kind == psb::TokenKind::NamedRecord && payload.get(cursor + 2..end) == Some(name))
        .then_some(end)
}

fn named_variable_prototype(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<(Option<FeatureVariableRow>, usize)> {
    let payload = payload.get(..end)?;
    if payload.get(start..start.checked_add(2)?) != Some(&[0xfb, 0xe2]) {
        return None;
    }
    let mut cursor = start + 2;
    if payload.get(cursor..cursor + 2) == Some(&[0xf1, psb::token::ENTITY_REF]) {
        return Some((None, cursor));
    }
    let offset = cursor;
    cursor = variable_named_field(payload, cursor, b"type\0")?;
    let (variable_type, next) = psb::compact_int(payload, cursor)?;
    cursor = variable_named_field(payload, next, b"key\0")?;
    let (key, next) = psb::compact_int(payload, cursor)?;
    let value_start = variable_named_field(payload, next, b"value\0")?;
    let (value, value_end) =
        decode_typed_variable_field(payload, value_start, end, cache, variable_type.into());
    if value_end <= value_start {
        return None;
    }
    let guess_start = variable_named_field(payload, value_end, b"guess\0")?;
    let (guess, guess_end) =
        decode_typed_variable_field(payload, guess_start, end, cache, variable_type.into());
    if guess_end <= guess_start {
        return None;
    }
    cursor = guess_end;
    let mut states = [None; 3];
    for (state, name) in
        states
            .iter_mut()
            .zip([b"known\0".as_slice(), b"homogeneity\0", b"uvar_id\0"])
    {
        cursor = variable_named_field(payload, cursor, name)?;
        let (value, next) = psb::compact_int(payload, cursor)?;
        *state = Some(value);
        cursor = next;
    }
    if payload.get(cursor..cursor + 2) != Some(&[0xf1, psb::token::ENTITY_REF]) {
        return None;
    }
    Some((
        Some(FeatureVariableRow {
            variable_type: variable_type.into(),
            key,
            value,
            value_body: payload[value_start..value_end].to_vec(),
            guess,
            guess_body: payload[guess_start..guess_end].to_vec(),
            known: states[0],
            homogeneity: states[1],
            uvar_id: states[2],
            offset,
        }),
        cursor,
    ))
}

fn variable_row(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<(FeatureVariableRow, usize)> {
    let (variable_type, key_start) = psb::compact_int(payload, offset)?;
    let (key, value_start) = psb::compact_int(payload, key_start).filter(|_| key_start < end)?;
    let variable_type = variable_type.into();
    let (value, value_end) =
        decode_typed_variable_field(payload, value_start, end, cache, variable_type);
    (value_end > value_start).then_some(())?;
    let (guess, guess_end) = decode_variable_guess(payload, value_end, end, cache, variable_type);
    (guess_end > value_end).then_some(())?;
    let mut next = guess_end;
    let mut states = [None; 3];
    for state in &mut states {
        let Some((value, after)) = psb::compact_int(payload, next).filter(|_| next < end) else {
            break;
        };
        *state = Some(value);
        next = after;
    }
    let [known, homogeneity, uvar_id] = states;
    let row = FeatureVariableRow {
        variable_type,
        key,
        value,
        value_body: payload.get(value_start..value_end)?.to_vec(),
        guess,
        guess_body: payload.get(value_end..guess_end)?.to_vec(),
        known,
        homogeneity,
        uvar_id,
        offset,
    };
    Some((row, next))
}

fn variable_table(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<FeatureVariableTable> {
    let payload = payload.get(..end)?;
    let table = find_bytes(payload, b"var_arr\0", start, end)?;
    let cursor = table + b"var_arr\0".len();
    let (declared_count, Some((row_class, _)), mut cursor) =
        array_count_and_entity_ref(payload, cursor)?
    else {
        return None;
    };
    let entity_ref = Some(row_class);
    let (named_row, close) = named_variable_prototype(payload, cursor, end, cache)?;
    let (closed_class, after_close_ref) = psb::reference_id(payload, close + 2).ok()?;
    if closed_class != row_class {
        return None;
    }
    cursor = after_close_ref;
    if payload.get(cursor) == Some(&0xe2) {
        cursor += 1;
    }
    let window = payload.get(cursor..end).map_or(0, <[u8]>::len);
    let max_rows = bounded_len(u64::from(declared_count), 1, window).unwrap_or(window);
    let (rows, rows_end) = variable_table_rows(
        payload,
        cursor,
        end,
        max_rows,
        named_row,
        VariableTableMode::Named,
        cache,
    );
    Some(FeatureVariableTable {
        rows_end,
        declared_count,
        entity_ref,
        rows,
        offset: table,
    })
}

#[derive(Clone, Copy)]
enum VariableTableMode<'a> {
    Named,
    Positional(&'a [u8]),
}

fn variable_table_rows(
    payload: &[u8],
    mut cursor: usize,
    end: usize,
    row_limit: usize,
    prototype: Option<FeatureVariableRow>,
    mode: VariableTableMode<'_>,
    cache: &scalar::ScalarCache,
) -> (Vec<FeatureVariableRow>, usize) {
    let mut rows = Vec::new();
    if let Some(row) = prototype {
        rows.push(row);
    }
    let mut rows_end = cursor;
    while cursor < end && rows.len() < row_limit {
        if matches!(mode, VariableTableMode::Named) && payload[cursor] == 0xe2 {
            cursor += 1;
            continue;
        }
        let Some((row, next)) = variable_row(payload, cursor, end, cache) else {
            break;
        };
        match mode {
            VariableTableMode::Named => {
                let Some(separator) = cadmpeg_core::bytes::find_in(payload, &[0xe2], next, end)
                else {
                    break;
                };
                cursor = separator + 1;
            }
            VariableTableMode::Positional(class_bytes) => {
                if row.uvar_id.is_none() && next < end && payload[next] != 0xe2 {
                    break;
                }
                cursor = next;
                if rows.len() + 1 < row_limit {
                    if rows.is_empty() {
                        if !class_close_at(payload, cursor, 0xf1, class_bytes) {
                            break;
                        }
                        cursor += class_bytes.len() + 2;
                    } else {
                        if payload.get(cursor) != Some(&0xe2) {
                            break;
                        }
                        cursor += 1;
                    }
                }
            }
        }
        rows.push(row);
        rows_end = cursor;
    }
    (rows, rows_end)
}

fn positional_variable_table(
    payload: &[u8],
    start: usize,
    end: usize,
    table_class: u32,
    cache: &scalar::ScalarCache,
) -> Option<FeatureVariableTable> {
    let (header, cursor) = TableHeader::sole_positional(payload, start, end, table_class)?;
    let (rows, rows_end) = variable_table_rows(
        payload,
        cursor,
        end,
        index_from_u32(header.declared_count),
        None,
        VariableTableMode::Positional(header.class_bytes),
        cache,
    );
    Some(FeatureVariableTable {
        rows_end,
        declared_count: header.declared_count,
        entity_ref: Some(table_class),
        rows,
        offset: header.offset,
    })
}

fn segment_int(payload: &[u8], offset: usize) -> (Option<u32>, usize) {
    if offset >= payload.len() {
        return (None, offset);
    }
    match psb::compact_int(payload, offset) {
        Some((value, next)) => (Some(value), next),
        None => (None, offset + 1),
    }
}

fn next_segment_int(payload: &[u8], offset: &mut usize) -> Option<u32> {
    let (value, next) = segment_int(payload, *offset);
    *offset = next;
    value
}

fn next_solver_int(payload: &[u8], offset: &mut usize) -> Option<u32> {
    let &head = payload.get(*offset)?;
    if head == 0xea {
        let low = *payload.get(*offset + 1)?;
        let middle = *payload.get(*offset + 2)?;
        let high = *payload.get(*offset + 3)?;
        *offset += 4;
        return Some(u32::from(low) | (u32::from(middle) << 8) | (u32::from(high) << 16));
    }
    if (0xc0..=0xdf).contains(&head) {
        let (value, next) = psb::packed_compact_int(payload, *offset)?;
        *offset = next;
        return Some(value);
    }
    next_segment_int(payload, offset)
}

fn next_nullable_solver_int(payload: &[u8], offset: &mut usize) -> Result<Option<u32>, ()> {
    if payload.get(*offset) == Some(&0xf6) {
        *offset += 1;
        return Ok(None);
    }
    next_solver_int(payload, offset).map(Some).ok_or(())
}

fn next_nullable_segment_int(payload: &[u8], offset: &mut usize) -> Result<Option<u32>, ()> {
    if payload.get(*offset) == Some(&0xf6) {
        *offset += 1;
        return Ok(None);
    }
    next_segment_int(payload, offset).map(Some).ok_or(())
}

fn segment_slots(payload: &[u8], offset: &mut usize, count: usize) -> Option<[Option<u32>; 7]> {
    (count <= 7).then_some(())?;
    let mut values = [None; 7];
    let mut filled = 0;
    while filled < count {
        let &byte = payload.get(*offset)?;
        if let Some(expanded) = expand_compact_slot_code(byte) {
            let width = expanded.len();
            (filled + width <= count).then_some(())?;
            values[filled..filled + width].copy_from_slice(expanded);
            filled += width;
            *offset += 1;
        } else if byte >= 0xc0 {
            filled += 1;
            *offset += 1;
        } else {
            values[filled] = Some(next_segment_int(payload, offset)?);
            filled += 1;
        }
    }
    Some(values)
}

fn equation_argument_slots(
    payload: &[u8],
    offset: &mut usize,
) -> Option<([Option<u32>; 3], usize)> {
    if let Some(expanded) = expand_compact_slot_code(*payload.get(*offset)?) {
        let mut slots = [None; 3];
        slots[..expanded.len()].copy_from_slice(expanded);
        *offset += 1;
        Some((slots, expanded.len()))
    } else {
        Some(([Some(next_solver_int(payload, offset)?), None, None], 1))
    }
}

fn equation_arguments(
    payload: &[u8],
    offset: &mut usize,
    end: usize,
    explicit_count: Option<usize>,
) -> Option<Vec<Option<u32>>> {
    let mut arguments = Vec::new();
    while match explicit_count {
        Some(count) => arguments.len() < count,
        None => *offset < end && payload.get(*offset) != Some(&0xf6),
    } {
        let before = *offset;
        let (slots, slot_count) = equation_argument_slots(payload, offset)?;
        if *offset <= before
            || *offset > end
            || explicit_count.is_some_and(|count| arguments.len() + slot_count > count)
        {
            return None;
        }
        arguments.extend_from_slice(&slots[..slot_count]);
    }
    explicit_count
        .is_none_or(|count| arguments.len() == count)
        .then_some(arguments)
}

pub(crate) fn equation_table(
    payload: &[u8],
    start: usize,
    end: usize,
) -> Option<FeatureEquationTable> {
    if start > end || end > payload.len() {
        return None;
    }
    let table = find_bytes(payload, b"eqtn_arr\0", start, end)?;
    let mut cursor = table + b"eqtn_arr\0".len();
    if payload.get(cursor) == Some(&0xf2) {
        cursor += 1;
    }
    let (declared_count, entity_ref, mut cursor) = array_count_and_entity_ref(payload, cursor)?;
    let entity_ref = entity_ref.map(|(value, _)| value);
    if payload.get(cursor..cursor + 2) != Some(&[psb::token::ARRAY_CLOSE, 0xe2]) {
        return None;
    }
    cursor += 2;

    let rows_end = [
        b"\xe0\x02scale\0".as_slice(),
        b"\xe0\x02scales\0",
        b"\xe0\x02guesses\0",
    ]
    .into_iter()
    .filter_map(|label| find_bytes(payload, label, cursor, end))
    .min()
    .unwrap_or(end);
    let prototype_start = cursor;
    let prototype_reference = find_bytes(
        payload,
        &[0xf1, psb::token::ENTITY_REF],
        prototype_start,
        rows_end,
    )?;
    let Ok((_, after_prototype_reference)) = psb::reference_id(payload, prototype_reference + 2)
    else {
        return None;
    };
    if payload.get(after_prototype_reference) != Some(&0xe2) {
        return None;
    }
    let prototype_end = after_prototype_reference + 1;
    let prototype_body = payload[prototype_start..prototype_end].to_vec();
    cursor = prototype_end;

    let mut rows = Vec::new();
    while cursor < rows_end {
        let row_start = cursor;
        let Some(equation_id) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let Some(function_id) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let explicit_argument_count = if payload.get(cursor) == Some(&psb::token::ARRAY_OPEN) {
            let Some((count, next)) = psb::compact_int(payload, cursor + 1) else {
                break;
            };
            cursor = next;
            Some(count)
        } else {
            None
        };
        let arguments_start = cursor;
        let explicit_argument_count_usize = match explicit_argument_count {
            Some(count) => {
                let Ok(count) = usize::try_from(count) else {
                    break;
                };
                Some(count)
            }
            None => None,
        };
        let Some(arguments) = equation_arguments(
            payload,
            &mut cursor,
            rows_end,
            explicit_argument_count_usize,
        ) else {
            break;
        };
        let arguments_body_end = cursor;
        let auxiliary_start = cursor;
        if payload.get(cursor) != Some(&0xf6) {
            break;
        }
        cursor += 1;
        let row_end = if payload.get(cursor) == Some(&0xe2) {
            cursor += 1;
            cursor
        } else if cursor == rows_end
            || payload.get(cursor..cursor + 2) == Some(&[0xf2, psb::token::ENTITY_REF])
        {
            cursor
        } else {
            break;
        };
        let arguments_body = payload[arguments_start..arguments_body_end].to_vec();
        let auxiliary_body = payload[auxiliary_start..=auxiliary_start].to_vec();
        let body = payload[row_start..row_end].to_vec();
        rows.push(FeatureEquation {
            equation_id,
            function_id,
            explicit_argument_count,
            arguments,
            arguments_body,
            auxiliary_body,
            body,
            offset: row_start,
        });
    }

    Some(FeatureEquationTable {
        declared_count,
        entity_ref,
        prototype_body,
        rows,
        offset: table,
    })
}

pub(crate) fn placement_instructions(
    definition: &FeatureDefinition,
) -> impl Iterator<Item = FeaturePlacementInstruction> + '_ {
    placement_instruction_scan(definition)
        .instructions
        .into_iter()
}

pub(crate) fn placement_instruction_scan(
    definition: &FeatureDefinition,
) -> PlacementInstructionScan {
    placement_instruction_rows(&definition.body, definition.offset)
}

fn placement_instruction_offset(
    payload: &[u8],
    cursor: usize,
    cache: &scalar::ScalarCache,
) -> Option<(PlacementInstructionOffset, usize)> {
    // `place_instruction_ptrs` uses the unit-token table (§3.3/§3.4/§9.1):
    // 0x18 = 0.0, 0x0d = 0.25, 0x0e = 0.5, 0x0f = 1.0, 0x10 = -1.0.
    // Repeat tokens 0xe4..=0xe6 have no preceding offset scalar in this
    // single-column field, so they are marked unread rather than falling
    // through to row-lane constants in `scalar::decode`.
    match payload.get(cursor)? {
        0x18 => Some((PlacementInstructionOffset::Zero, cursor + 1)),
        0x0d => Some((PlacementInstructionOffset::Value(0.25), cursor + 1)),
        0x0e => Some((PlacementInstructionOffset::Value(0.5), cursor + 1)),
        0x0f => Some((PlacementInstructionOffset::Value(1.0), cursor + 1)),
        0x10 => Some((PlacementInstructionOffset::Value(-1.0), cursor + 1)),
        0xe4..=0xe6 => Some((PlacementInstructionOffset::Unread, cursor + 1)),
        _ => {
            let (value, next) = decode_variable_scalar(payload, cursor, payload.len(), cache);
            match value {
                ScalarLane::Value(scalar) if next > cursor => {
                    let offset = if scalar == 0.0 {
                        PlacementInstructionOffset::Zero
                    } else {
                        PlacementInstructionOffset::Value(scalar)
                    };
                    Some((offset, next))
                }
                ScalarLane::OpaqueFullWidth if next > cursor => {
                    Some((PlacementInstructionOffset::Unread, next))
                }
                _ => None,
            }
        }
    }
}

fn parse_placement_instruction_fields(
    payload: &[u8],
    marker: usize,
    mut cursor: usize,
    definition_offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(FeaturePlacementInstruction, Option<usize>)> {
    let kind = next_solver_int(payload, &mut cursor)?;
    let Some((offset_value, after_offset)) = placement_instruction_offset(payload, cursor, cache)
    else {
        return Some((
            FeaturePlacementInstruction {
                kind,
                offset_value: PlacementInstructionOffset::Unread,
                dimension_id: None,
                reference_id: None,
                geometry1_id: None,
                geometry2_id: None,
                member1: 0,
                member2: 0,
                offset: definition_offset + marker,
            },
            None,
        ));
    };
    cursor = after_offset;
    let dimension_id = next_nullable_segment_int(payload, &mut cursor).ok()?;
    let reference_id = next_nullable_segment_int(payload, &mut cursor).ok()?;
    let geometry1_id = next_nullable_segment_int(payload, &mut cursor).ok()?;
    let geometry2_id = next_nullable_segment_int(payload, &mut cursor).ok()?;
    let member1 = next_segment_int(payload, &mut cursor)?;
    let member2 = next_segment_int(payload, &mut cursor)?;
    Some((
        FeaturePlacementInstruction {
            kind,
            offset_value,
            dimension_id,
            reference_id,
            geometry1_id,
            geometry2_id,
            member1,
            member2,
            offset: definition_offset + marker,
        },
        Some(cursor),
    ))
}

fn parse_placement_instruction_row(
    payload: &[u8],
    marker: usize,
    table_class: u32,
    definition_offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(FeaturePlacementInstruction, Option<usize>)> {
    if payload.get(marker..marker + 2) != Some(&[0xf1, psb::token::ENTITY_REF]) {
        return None;
    }
    let (class, after_class) = psb::reference_id(payload, marker + 2).ok()?;
    if class != table_class || payload.get(after_class) != Some(&psb::token::COMPOUND_CLOSE) {
        return None;
    }
    parse_placement_instruction_fields(payload, marker, after_class + 1, definition_offset, cache)
}

fn is_f2_f7_class(payload: &[u8], pos: usize, table_class: u32) -> bool {
    payload.get(pos..pos + 2) == Some(&[0xf2, psb::token::ENTITY_REF])
        && psb::reference_id(payload, pos + 2).is_ok_and(|(class, _)| class == table_class)
}

fn match_fb_e3_header(payload: &[u8], pos: usize, table_class: u32) -> Option<(usize, usize)> {
    if payload.get(pos) != Some(&psb::token::ARRAY_OPEN) {
        return None;
    }
    let (count, Some((class, _)), after_ref) = array_count_and_entity_ref(payload, pos)? else {
        return None;
    };
    if class != table_class
        || payload.get(after_ref..after_ref + 2)
            != Some(&[psb::token::ARRAY_CLOSE, psb::token::COMPOUND_CLOSE])
    {
        return None;
    }
    let count = usize::try_from(count).ok()?;
    Some((after_ref + 2, count))
}

fn next_fb_e3_block_start(
    payload: &[u8],
    after_prev: usize,
    table_class: u32,
) -> Option<(usize, usize)> {
    if let Some(header) = match_fb_e3_header(payload, after_prev, table_class) {
        return Some(header);
    }
    // In multi-record definitions (`def=917`, `def=923`, `def=1234`), each
    // subsequent `place_instruction_ptrs` sub-array follows the parent
    // record's `[0xf6, 0x00]` or `[0xf6, 0x01]` field tail.
    let mut pos = after_prev;
    while pos + 2 < payload.len() {
        if payload[pos] == psb::token::ARRAY_OPEN {
            if let Some((_, Some((class, _)), after_ref)) = array_count_and_entity_ref(payload, pos)
            {
                if class == table_class
                    && payload.get(after_ref..after_ref + 2)
                        == Some(&[psb::token::ARRAY_CLOSE, 0xe2])
                {
                    return None;
                }
            }
        }
        if matches!(payload.get(pos..pos + 2), Some([0xf6, 0x00] | [0xf6, 0x01])) {
            if let Some(header) = match_fb_e3_header(payload, pos + 2, table_class) {
                return Some(header);
            }
        }
        pos += 1;
    }
    None
}

fn walk_uv_pair(payload: &[u8], cursor: usize, cache: &scalar::ScalarCache) -> Option<usize> {
    if payload.get(cursor..cursor + 2) == Some(&[0x18, 0xe4]) {
        return Some(cursor + 2);
    }
    let (first, after_first) = placement_instruction_offset(payload, cursor, cache)?;
    if matches!(first, PlacementInstructionOffset::Unread) || after_first <= cursor {
        return None;
    }
    if payload.get(after_first) == Some(&0xe4) {
        return Some(after_first + 1);
    }
    let (second, after_second) = placement_instruction_offset(payload, after_first, cache)?;
    if matches!(second, PlacementInstructionOffset::Unread) || after_second <= after_first {
        return None;
    }
    Some(after_second)
}

fn walk_compact_int_list(payload: &[u8], mut cursor: usize) -> Option<usize> {
    match payload.get(cursor)? {
        &psb::token::ARRAY_OPEN => {
            let (count, next) = psb::compact_int(payload, cursor + 1)?;
            cursor = next;
            for _ in 0..count {
                let (_, next) = psb::compact_int(payload, cursor)?;
                cursor = next;
            }
            Some(cursor)
        }
        0xf5 => payload.get(cursor + 1).map(|_| cursor + 2),
        _ => next_nullable_segment_int(payload, &mut cursor)
            .ok()
            .map(|_| cursor),
    }
}

fn walk_plin_info_item(
    payload: &[u8],
    mut cursor: usize,
    cache: &scalar::ScalarCache,
) -> Option<usize> {
    // First item may open with `f7 <slot>`; subsequent items open with `e3`.
    match payload.get(cursor)? {
        &psb::token::ENTITY_REF => {
            let (_, next) = psb::reference_id(payload, cursor + 1).ok()?;
            cursor = next;
        }
        &psb::token::COMPOUND_CLOSE => cursor += 1,
        _ => {}
    }
    let (item_type, after_type) = psb::compact_int(payload, cursor)?;
    cursor = after_type;
    // Inline named sub-schema (`e0 ...`) ends with `f2 f7 <plin_class>`.
    if payload.get(cursor) == Some(&0xe0) {
        while cursor < payload.len() {
            if payload.get(cursor..cursor + 2) == Some(&[0xf2, psb::token::ENTITY_REF]) {
                let (_, after_ref) = psb::reference_id(payload, cursor + 2).ok()?;
                return Some(after_ref);
            }
            cursor += 1;
        }
        return None;
    }
    // Optional inner struct tag `f7 <slot> e3` or bare `e3`.
    match payload.get(cursor) {
        Some(&psb::token::ENTITY_REF) => {
            let (_, after_ref) = psb::reference_id(payload, cursor + 1).ok()?;
            if payload.get(after_ref) == Some(&psb::token::COMPOUND_CLOSE) {
                cursor = after_ref + 1;
            }
        }
        Some(&psb::token::COMPOUND_CLOSE) => cursor += 1,
        _ => {}
    }
    let next = match item_type {
        0x01 => {
            next_nullable_segment_int(payload, &mut cursor).ok()?;
            next_nullable_segment_int(payload, &mut cursor).ok()?;
            let (off, next) = placement_instruction_offset(payload, cursor, cache)?;
            if matches!(off, PlacementInstructionOffset::Unread) || next <= cursor {
                return None;
            }
            next
        }
        0x02 | 0x3f | 0x7c => {
            next_nullable_segment_int(payload, &mut cursor).ok()?;
            cursor
        }
        0x06 => {
            if matches!(payload.get(cursor), Some(0xf5 | 0xf8)) {
                walk_compact_int_list(payload, cursor)?
            } else {
                cursor
            }
        }
        0x35 => {
            if payload.get(cursor) == Some(&psb::token::ARRAY_OPEN) {
                let (count, next) = psb::compact_int(payload, cursor + 1)?;
                if count != 2 {
                    return None;
                }
                walk_uv_pair(payload, next, cache)?
            } else {
                walk_uv_pair(payload, cursor, cache)?
            }
        }
        _ => return None,
    };
    if payload.get(next..next + 2) == Some(&[0xf2, psb::token::ENTITY_REF]) {
        if let Ok((_, after_ref)) = psb::reference_id(payload, next + 2) {
            return Some(after_ref);
        }
    }
    Some(next)
}

fn walk_placement_row_tail(
    payload: &[u8],
    mut cursor: usize,
    table_class: u32,
    cache: &scalar::ScalarCache,
) -> Option<usize> {
    // 1. `attr`: up to 4 solver ints or repeat tokens ending at `f8`.
    for _ in 0..4 {
        if payload.get(cursor) == Some(&psb::token::ARRAY_OPEN) {
            break;
        }
        match payload.get(cursor)? {
            0xe4..=0xe6 => cursor += 1,
            _ => {
                next_solver_int(payload, &mut cursor)?;
            }
        }
    }
    // 2. `plin_info_arr`: `f8 <count> f7 <plin_class> fb e3` followed by `<count>` items.
    let (plin_count, Some(_), after_ref) = array_count_and_entity_ref(payload, cursor)? else {
        return None;
    };
    if payload.get(after_ref..after_ref + 2)
        != Some(&[psb::token::ARRAY_CLOSE, psb::token::COMPOUND_CLOSE])
    {
        return None;
    }
    cursor = after_ref + 2;
    for _ in 0..plin_count {
        cursor = walk_plin_info_item(payload, cursor, cache)?;
    }
    // 3. Trailing single `attr` byte (`0x00`/`0x01`), optional `f3 f7 <slot>`, and `uv` pair.
    if matches!(payload.get(cursor), Some(0x00 | 0x01)) {
        cursor += 1;
    }
    if payload.get(cursor..cursor + 2) == Some(&[0xf3, psb::token::ENTITY_REF]) {
        let (_, after_ref) = psb::reference_id(payload, cursor + 2).ok()?;
        cursor = after_ref;
    }
    cursor = walk_uv_pair(payload, cursor, cache)?;
    // 4. `e3` (next row), `f1 f7 <table_class> e3` (row 1 after row 0), or `f2 f7 <table_class>`.
    let is_row1 = payload.get(cursor..cursor + 2) == Some(&[0xf1, psb::token::ENTITY_REF])
        && psb::reference_id(payload, cursor + 2).is_ok_and(|(class, _)| class == table_class);
    if payload.get(cursor) == Some(&psb::token::COMPOUND_CLOSE)
        || is_row1
        || is_f2_f7_class(payload, cursor, table_class)
    {
        Some(cursor)
    } else {
        None
    }
}

fn skip_named_prototype(payload: &[u8], mut cursor: usize, table_class: u32) -> Option<usize> {
    while cursor < payload.len() {
        if is_f2_f7_class(payload, cursor, table_class) {
            return Some(cursor);
        }
        if payload.get(cursor..cursor + 2) == Some(&[0xf1, psb::token::ENTITY_REF])
            && psb::reference_id(payload, cursor + 2).is_ok_and(|(class, _)| class == table_class)
        {
            return Some(cursor);
        }
        cursor += 1;
    }
    None
}

fn walk_fb_e3_block(
    payload: &[u8],
    mut cursor: usize,
    block_count: usize,
    table_class: u32,
    definition_offset: usize,
    cache: &scalar::ScalarCache,
    instructions: &mut Vec<FeaturePlacementInstruction>,
) -> (usize, usize) {
    if block_count <= 1 {
        return (0, cursor);
    }
    let mut remaining = block_count - 1;

    // Row 0 is either a named prototype (`e0 ...`) or a positional row (`f7 <slot>`).
    if payload.get(cursor) == Some(&0xe0) {
        let Some(after_proto) = skip_named_prototype(payload, cursor, table_class) else {
            return (remaining, cursor);
        };
        cursor = after_proto;
    } else if payload.get(cursor) == Some(&psb::token::ENTITY_REF) {
        let Ok((_, after_slot)) = psb::reference_id(payload, cursor + 1) else {
            return (remaining, cursor);
        };
        let Some((_, Some(after_row0))) = parse_placement_instruction_fields(
            payload,
            cursor,
            after_slot,
            definition_offset,
            cache,
        ) else {
            return (remaining, cursor);
        };
        let Some(after_tail0) = walk_placement_row_tail(payload, after_row0, table_class, cache)
        else {
            return (remaining, after_row0);
        };
        cursor = after_tail0;
    }

    if is_f2_f7_class(payload, cursor, table_class) {
        let end = psb::reference_id(payload, cursor + 2).map_or(cursor, |(_, next)| next);
        return (remaining, end);
    }

    // Row 1 begins `f1 f7 <table_class> e3`.
    let Some((row1, next_cursor)) =
        parse_placement_instruction_row(payload, cursor, table_class, definition_offset, cache)
    else {
        return (remaining, cursor);
    };
    instructions.push(row1);
    remaining -= 1;
    let Some(mut row_end) = next_cursor else {
        return (remaining, cursor);
    };

    // Continuation rows `2..count-1` omit `f1 f7 <table_class>` and begin with bare `e3`.
    while remaining > 0 {
        let next_pos = if payload.get(row_end) == Some(&psb::token::COMPOUND_CLOSE) {
            row_end
        } else if is_f2_f7_class(payload, row_end, table_class) {
            row_end = psb::reference_id(payload, row_end + 2).map_or(row_end, |(_, next)| next);
            break;
        } else {
            let Some(pos) = walk_placement_row_tail(payload, row_end, table_class, cache) else {
                break;
            };
            if is_f2_f7_class(payload, pos, table_class) {
                row_end = psb::reference_id(payload, pos + 2).map_or(pos, |(_, next)| next);
                break;
            }
            pos
        };
        if payload.get(next_pos) != Some(&psb::token::COMPOUND_CLOSE) {
            break;
        }
        let Some((row, next_after_row)) = parse_placement_instruction_fields(
            payload,
            next_pos,
            next_pos + 1,
            definition_offset,
            cache,
        ) else {
            break;
        };
        instructions.push(row);
        remaining -= 1;
        let Some(next) = next_after_row else {
            break;
        };
        row_end = next;
    }

    // Advance over an explicit closing tail (or `f2 f7 <table_class>`) when
    // the final row carries one.
    if remaining == 0 {
        if is_f2_f7_class(payload, row_end, table_class) {
            row_end = psb::reference_id(payload, row_end + 2).map_or(row_end, |(_, next)| next);
        } else if let Some(end_pos) = walk_placement_row_tail(payload, row_end, table_class, cache)
        {
            row_end = if is_f2_f7_class(payload, end_pos, table_class) {
                psb::reference_id(payload, end_pos + 2).map_or(end_pos, |(_, next)| next)
            } else {
                end_pos
            };
        }
    }
    (remaining, row_end)
}

fn placement_instruction_rows(
    payload: &[u8],
    definition_offset: usize,
) -> PlacementInstructionScan {
    let Some((array_offset, count, table_class, after_ref)) =
        named_array_header(payload, b"place_instruction_ptrs\0", 0, payload.len())
    else {
        return PlacementInstructionScan {
            instructions: Vec::new(),
            missing_rows: 0,
        };
    };
    let Ok(table_count) = usize::try_from(count) else {
        return PlacementInstructionScan {
            instructions: Vec::new(),
            missing_rows: 0,
        };
    };
    let cache = scalar::ScalarCache::default();
    let mut instructions = Vec::new();
    let mut missing_rows = 0usize;

    // Flat positional tables open with `fb e2` and hold `table_count` contiguous
    // `f1 f7 <class> e3` rows immediately after the header.
    if payload.get(after_ref..after_ref + 2) == Some(&[psb::token::ARRAY_CLOSE, 0xe2]) {
        let mut cursor = after_ref + 2;
        let mut remaining = table_count;
        while remaining > 0 && cursor < payload.len() {
            let Some((row, next_cursor)) = parse_placement_instruction_row(
                payload,
                cursor,
                table_class,
                definition_offset,
                &cache,
            ) else {
                break;
            };
            instructions.push(row);
            remaining -= 1;
            let Some(next) = next_cursor else {
                break;
            };
            cursor = next;
        }
        return PlacementInstructionScan {
            instructions,
            missing_rows: remaining,
        };
    }

    // Real definitions open each `place_instruction_ptrs` sub-array with
    // `f8 <count> f7 <class> fb e3`. Walk the first block from its header,
    // then accept subsequent blocks only back-to-back or after `[0xf6, 0x00|0x01]`.
    if payload.get(after_ref..after_ref + 2)
        != Some(&[psb::token::ARRAY_CLOSE, psb::token::COMPOUND_CLOSE])
    {
        return PlacementInstructionScan {
            instructions,
            missing_rows: 0,
        };
    }
    let mut next_block = Some((after_ref + 2, table_count));
    while let Some((body_start, block_count)) = next_block {
        let (missing, block_end) = walk_fb_e3_block(
            payload,
            body_start,
            block_count,
            table_class,
            definition_offset,
            &cache,
            &mut instructions,
        );
        if let Some(next_missing) = missing_rows.checked_add(missing) {
            missing_rows = next_missing;
        }
        let search_from = block_end.max(array_offset + 1);
        next_block = next_fb_e3_block_start(payload, search_from, table_class);
    }
    PlacementInstructionScan {
        instructions,
        missing_rows,
    }
}

fn segment_table(payload: &[u8], start: usize, end: usize) -> Option<FeatureSegmentTable> {
    let table = find_bytes(payload, b"segtab_ptr\0", start, end)?;
    let mut cursor = table + b"segtab_ptr\0".len();
    while payload
        .get(cursor)
        .is_some_and(|byte| matches!(byte, 0xf1..=0xf3))
    {
        cursor += 1;
    }
    segment_table_body(payload, table, cursor, end, PrototypeRow::Present)
}

fn positional_segment_table(
    payload: &[u8],
    start: usize,
    end: usize,
) -> Option<FeatureSegmentTable> {
    const NAME_WINDOW: usize = 256;
    let name_search_end = start
        .checked_add(NAME_WINDOW)
        .map_or(end, |window_end| window_end.min(end));
    let name_end = find_bytes(payload, b"S2D", start, name_search_end)?;
    let nul = payload[name_end..end].iter().position(|&byte| byte == 0)?;
    let cursor = nul + name_end + 1;
    segment_table_body(payload, cursor, cursor, end, PrototypeRow::Elided)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum PrototypeRow {
    Elided,
    Present,
}

/// Whether the bytes between two segment rows are a separator and not a
/// damaged row: nothing, one compound close, or a structural trailer that ends
/// in `e3 e2 <values> e2`.
fn is_segment_row_separator(gap: &[u8]) -> bool {
    if matches!(gap, [] | [0xe3]) {
        return true;
    }
    let mut parts = gap.split(|byte| *byte == 0xe2);
    let (Some(head), Some(values), Some([]), None) =
        (parts.next(), parts.next(), parts.next(), parts.next())
    else {
        return false;
    };
    head.last() == Some(&0xe3) && !values.is_empty()
}

fn segment_table_body(
    payload: &[u8],
    table: usize,
    cursor: usize,
    end: usize,
    prototype_row: PrototypeRow,
) -> Option<FeatureSegmentTable> {
    let has_elided_prototype = prototype_row == PrototypeRow::Elided;
    let (declared_count, entity_ref, mut cursor) = array_count_and_entity_ref(payload, cursor)?;
    let entity_ref = entity_ref.map(|(value, _)| value);
    let (close, after_close_ref) = (cursor..end).find_map(|offset| {
        (payload.get(offset..offset + 2) == Some(&[0xf2, psb::token::ENTITY_REF])).then_some(())?;
        let (class, after_reference) = psb::reference_id(payload, offset + 2).ok()?;
        (entity_ref.is_none_or(|expected| class == expected)
            && payload.get(after_reference) == Some(&0xe2))
        .then_some((offset, after_reference))
    })?;
    let named_values = |label: &[u8], count: usize| -> Option<(usize, [Option<u32>; 7])> {
        let offset = find_bytes(payload, label, cursor, close)?;
        let mut p = offset + label.len();
        if payload.get(p) == Some(&psb::token::ARRAY_OPEN) {
            let (declared, next) = psb::compact_int(payload, p + 1)?;
            (usize::try_from(declared).ok()? == count).then_some(())?;
            p = next;
        }
        if label == b"type\0" && payload.get(p..p + 2) == Some(&[0xc0, 0x80]) {
            p += 2;
        }
        let values = segment_slots(payload, &mut p, count)?;
        Some((offset, values))
    };
    let named_row = (|| {
        let (offset, kind) = named_values(b"type\0", 1)?;
        let (_, directions) = named_values(b"dir\0", 3)?;
        let (_, point_ids) = named_values(b"pointid\0", 2)?;
        let (_, center_id) = named_values(b"cntrid\0", 1)?;
        let (_, arc_orientation) = named_values(b"arcorient\0", 1)?;
        let (_, vertical_horizontal) = named_values(b"verhor\0", 1)?;
        let (_, radius_ref) = named_values(b"radius\0", 1)?;
        let (_, radius2_ref) = named_values(b"radius2\0", 1)?;
        let (_, external_id) = named_values(b"ext_id\0", 1)?;
        Some(FeatureOpaqueSegment {
            kind: kind[0]?,
            directions: [directions[0], directions[1], directions[2]],
            point_ids: [point_ids[0], point_ids[1]],
            center_id: center_id[0],
            arc_orientation: arc_orientation[0],
            vertical_horizontal: vertical_horizontal[0],
            radius_ref: radius_ref[0],
            radius2_ref: radius2_ref[0],
            external_id: external_id[0]?,
            body: Vec::new(),
            offset,
        })
    })();
    cursor = after_close_ref + 1;
    let region_end = [
        b"order_table".as_slice(),
        b"dimtab_ptr\0",
        b"relat_ptr\0",
        b"var_arr\0",
        b"gsec3d_ptr\0",
        b"order_ptr\0",
        b"p_saved_result\0",
        b"S2D",
    ]
    .into_iter()
    .filter_map(|label| find_bytes(payload, label, cursor, end))
    .min()
    .unwrap_or(end);
    let mut rows = Vec::new();
    if let Some(row) = named_row.and_then(typed_segment_row) {
        rows.push(row);
    }
    let first_row = cursor;
    // The declared count of an elided-prototype table counts the prototype row
    // that the body does not carry. A declared count below that one row states
    // a body-row count the table cannot hold, and refuses the table.
    let declared_body_rows = match prototype_row {
        PrototypeRow::Elided => declared_count.checked_sub(1)?,
        PrototypeRow::Present => declared_count,
    };
    let Ok(row_limit) = usize::try_from(declared_body_rows) else {
        return None;
    };
    let mut next_row = first_row;
    let mut first_unread = None;
    while cursor < region_end && rows.len() < row_limit {
        let row_start = cursor;
        let kind_offset = if matches!(
            payload.get(cursor..cursor + 2),
            Some([0xc0, 0x80] | [0xc1, 0x00])
        ) {
            cursor + 2
        } else {
            cursor
        };
        if payload.get(kind_offset).is_none_or(|kind| *kind > 0x7f)
            || (row_start != first_row
                && !matches!(preceding_byte(payload, row_start), Some(0xe2 | 0xe3)))
        {
            cursor += 1;
            continue;
        }
        let mut p = kind_offset;
        let (kind_raw, next) = segment_int(payload, p);
        p = next;
        let Some(kind) = kind_raw else {
            cursor += 1;
            continue;
        };
        let Some(prefix) = segment_slots(payload, &mut p, 7) else {
            cursor += 1;
            continue;
        };
        let directions = [prefix[0], prefix[1], prefix[2]];
        let point0 = prefix[3];
        let point1 = prefix[4];
        let center_id = prefix[5];
        let arc_orientation = prefix[6];
        let verhor_flag = payload.get(p) == Some(&0xf5);
        let vertical_horizontal = if verhor_flag {
            p += 1;
            if segment_slots(payload, &mut p, 1).is_none() {
                cursor += 1;
                continue;
            }
            None
        } else {
            let Some(values) = segment_slots(payload, &mut p, 1) else {
                cursor += 1;
                continue;
            };
            values[0]
        };
        let Some(suffix) = segment_slots(payload, &mut p, 3) else {
            cursor += 1;
            continue;
        };
        let radius_ref = suffix[0];
        let radius2_ref = suffix[1];
        let Some(external_id) = suffix[2] else {
            cursor += 1;
            continue;
        };
        if payload.get(p) == Some(&0xe2) {
            if let Some(mut row) = typed_segment_row(FeatureOpaqueSegment {
                kind,
                directions,
                point_ids: [point0, point1],
                center_id,
                arc_orientation,
                vertical_horizontal,
                radius_ref,
                radius2_ref,
                external_id,
                body: Vec::new(),
                offset: row_start,
            }) {
                match &mut row {
                    SegmentRow::Opaque(opaque) => {
                        opaque.body = payload[row_start..=p].to_vec();
                    }
                    SegmentRow::Ordinary(segment) => {
                        segment.body = payload[row_start..=p].to_vec();
                    }
                    _ => {}
                }
                rows.push(row);
                if !payload
                    .get(next_row..row_start)
                    .is_some_and(is_segment_row_separator)
                {
                    first_unread.get_or_insert(next_row);
                }
                next_row = p + 1;
            }
            cursor = p + 1;
        } else {
            cursor += 1;
        }
    }
    Some(FeatureSegmentTable {
        declared_count,
        has_elided_prototype,
        entity_ref,
        rows: SegmentRows::from_parsed_rows(rows, first_unread.unwrap_or(next_row))
            .with_skipped_bytes(first_unread.is_some()),
        offset: table,
    })
}

fn typed_segment_row(row: FeatureOpaqueSegment) -> Option<SegmentRow> {
    if row.kind == 10
        && row.directions == [Some(0); 3]
        && row.point_ids == [None, Some(1)]
        && row.arc_orientation == Some(0)
        && row.vertical_horizontal == Some(0)
        && row.radius2_ref.is_none()
    {
        if let (Some(center_id), Some(radius_ref)) = (row.center_id, row.radius_ref) {
            return Some(SegmentRow::Circle(FeatureCircleSegment {
                center_id,
                radius_ref,
                external_id: row.external_id,
                offset: row.offset,
            }));
        }
    }
    if row.kind == 1
        && row.directions == [Some(0); 3]
        && row.point_ids == [None, Some(1)]
        && row.arc_orientation == Some(0)
        && row.vertical_horizontal == Some(0)
        && row.radius_ref.is_none()
        && row.radius2_ref.is_none()
    {
        if let Some(point_id) = row.center_id {
            return Some(SegmentRow::Point(FeaturePointSegment {
                point_id,
                external_id: row.external_id,
                offset: row.offset,
            }));
        }
    }
    if row.kind == 47
        && row.directions == [Some(0); 3]
        && row.point_ids == [None, Some(1)]
        && row.arc_orientation == Some(0)
        && row.vertical_horizontal == Some(0)
        && row.radius_ref == Some(1)
        && row.radius2_ref.is_none()
    {
        if let Some(center_id) = row.center_id {
            return Some(SegmentRow::CenteredLine(FeatureCenteredLineSegment {
                center_id,
                external_id: row.external_id,
                offset: row.offset,
            }));
        }
    }
    if row.kind == 25
        && row.center_id.is_none()
        && row.arc_orientation == Some(0)
        && row.radius_ref.is_none()
        && row.radius2_ref.is_none()
    {
        return Some(SegmentRow::ReferenceLine(FeatureReferenceLineSegment {
            directions: row.directions,
            point_ids: row.point_ids,
            vertical_horizontal: row.vertical_horizontal,
            external_id: row.external_id,
            offset: row.offset,
        }));
    }
    if row.kind == 12 {
        if let [Some(first), Some(second)] = row.point_ids {
            return Some(SegmentRow::BoundedCurve(FeatureBoundedCurveSegment {
                directions: row.directions,
                point_ids: [first, second],
                center_id: row.center_id,
                arc_orientation: row.arc_orientation,
                vertical_horizontal: row.vertical_horizontal,
                radius_ref: row.radius_ref,
                radius2_ref: row.radius2_ref,
                external_id: row.external_id,
                offset: row.offset,
            }));
        }
    }
    if row.kind == 58
        && row.directions == [Some(0); 3]
        && row.point_ids == [None, Some(1)]
        && row.arc_orientation == Some(0)
        && row.vertical_horizontal == Some(2)
    {
        if let (Some(center_id), Some(first_coefficient_ref), Some(second_coefficient_ref)) =
            (row.center_id, row.radius_ref, row.radius2_ref)
        {
            return Some(SegmentRow::Conic(FeatureConicSegment {
                center_id,
                first_coefficient_ref,
                second_coefficient_ref,
                external_id: row.external_id,
                offset: row.offset,
            }));
        }
    }
    if !matches!(row.kind, 2 | 3 | 5) {
        return Some(SegmentRow::Opaque(row));
    }
    let point0 = row.point_ids[0]?;
    let kind = if row.kind == 5 {
        FeatureSegmentKind::Point(point0)
    } else {
        let point1 = row.point_ids[1]?;
        if row.kind == 2 {
            FeatureSegmentKind::Line([point0, point1])
        } else {
            FeatureSegmentKind::Arc([point0, point1])
        }
    };
    Some(SegmentRow::Ordinary(FeatureSegment {
        kind,
        directions: row.directions,
        center_id: row.center_id,
        arc_orientation: row.arc_orientation,
        vertical_horizontal: row.vertical_horizontal,
        radius_ref: row.radius_ref,
        radius2_ref: row.radius2_ref,
        external_id: row.external_id,
        body: row.body,
        offset: row.offset,
    }))
}

fn trim_entity_table(payload: &[u8], start: usize, end: usize) -> Option<FeatureTrimEntityTable> {
    let table = find_bytes(payload, b"ent_tab\0", start, end)?;
    let header = trim_table_header(payload, b"ent_tab\0", start, end);
    let prototype = find_bytes(payload, b"entry_ptr(entity_entry)", table, end)?;
    let mut cursor = find_bytes(payload, &[0xf2, psb::token::ENTITY_REF], prototype, end)
        .and_then(|close| {
            psb::reference_id(payload, close + 2)
                .ok()
                .map(|(_, next)| next)
        })
        .or_else(|| {
            let header = header?;
            (prototype..end).find_map(|offset| {
                (payload.get(offset..offset + 3) == Some(&[0xf4, 0x04, psb::token::ENTITY_REF]))
                    .then_some(())?;
                let (class, next) = psb::reference_id(payload, offset + 3).ok()?;
                (class == header.classes.table && payload.get(next) == Some(&0xe2))
                    .then_some(next + 1)
            })
        })?;
    if payload.get(cursor) == Some(&0xe3) {
        cursor += 1;
    }
    let first_row = cursor;
    let region_end = find_bytes(payload, b"vert_tab", first_row, end).unwrap_or(end);
    let buckets = match header {
        Some(header) => trim_buckets(payload, table, region_end, header, TrimEntryKind::Entity),
        None => Vec::new(),
    };
    let starts = (first_row..region_end)
        .filter(|&offset| offset == first_row || preceding_byte(payload, offset) == Some(0xe3));
    let (mut rows, mut solved_external_ids) = trim_entity_rows(payload, starts, region_end);
    if let Some(header) = header {
        if named_trim_entity_prototype_complete(payload, table, region_end, header.classes) {
            if let Some(row) = named_trim_entity_row(payload, prototype, first_row) {
                if !solved_external_ids.contains(&row.external_id) {
                    solved_external_ids.push(row.external_id);
                    solved_external_ids.sort_unstable();
                }
                rows.insert(0, row);
            }
        }
    }
    Some(FeatureTrimEntityTable {
        declared_count: header.map(|header| header.declared_count),
        entity_ref: header.map(|header| header.classes.table),
        entry_ref: header.map(|header| header.classes.entry),
        buckets,
        solved_external_ids,
        rows,
        offset: table,
    })
}

fn trim_entity_row(payload: &[u8], offset: usize, end: usize) -> Option<FeatureTrimEntity> {
    let mut cursor = offset;
    let fields: [_; 5] = std::array::from_fn(|_| next_segment_int(payload, &mut cursor));
    let [Some(external_id), mode, Some(start_vertex), Some(end_vertex), center_vertex] = fields
    else {
        return None;
    };
    if external_id == 0 || cursor >= end || payload.get(cursor) != Some(&0) {
        return None;
    }
    Some(FeatureTrimEntity {
        external_id,
        mode,
        vertices: [start_vertex, end_vertex],
        kind: center_vertex.map_or(TrimEntityKind::Line, |center_vertex| TrimEntityKind::Arc {
            center_vertex,
        }),
        offset,
    })
}

fn trim_entity_rows(
    payload: &[u8],
    starts: impl Iterator<Item = usize>,
    end: usize,
) -> (Vec<FeatureTrimEntity>, Vec<u32>) {
    let mut rows = Vec::new();
    let mut external_ids = BTreeSet::new();
    for offset in starts {
        let Some(row) = trim_entity_row(payload, offset, end) else {
            continue;
        };
        external_ids.insert(row.external_id);
        rows.push(row);
    }
    let mut solved_external_ids = Vec::new();
    solved_external_ids.extend(external_ids);
    (rows, solved_external_ids)
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrimTableClasses {
    pub(super) table: u32,
    pub(super) bucket: u32,
    pub(super) entry: u32,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrimTableHeader {
    pub(super) declared_count: u32,
    pub(super) classes: TrimTableClasses,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TrimEntryKind {
    Entity,
    Vertex,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct TrimBucketStart {
    index: u32,
    declared_entry_count: u32,
    offset: usize,
    body_start: usize,
}

fn trim_buckets(
    payload: &[u8],
    table: usize,
    end: usize,
    header: TrimTableHeader,
    kind: TrimEntryKind,
) -> Vec<FeatureTrimBucket> {
    if header.declared_count == 0 {
        return Vec::new();
    }
    let Some(label) = find_bytes(payload, b"bucket_index\0", table, end) else {
        return Vec::new();
    };
    let first_offset = label + b"bucket_index\0".len();
    let (Some(first), mut cursor) = segment_int(payload, first_offset) else {
        return Vec::new();
    };
    if first != 0 {
        return Vec::new();
    }
    let Some((first_count, first_body)) =
        named_trim_bucket_count(payload, cursor, end, header.classes.bucket)
    else {
        return Vec::new();
    };
    let mut starts = Vec::new();
    starts.push(TrimBucketStart {
        index: first,
        declared_entry_count: first_count,
        offset: first_offset,
        body_start: first_body,
    });
    while starts.len() < index_from_u32(header.declared_count) {
        let Some((offset, index, next)) = (cursor..end).find_map(|offset| {
            (preceding_byte(payload, offset) == Some(0xe2)).then_some(())?;
            let (Some(index), next) = segment_int(payload, offset) else {
                return None;
            };
            (index_from_u32(index) == starts.len()).then_some((offset, index, next))
        }) else {
            break;
        };
        let Some((declared_entry_count, body_start)) =
            positional_trim_bucket_count(payload, next, end, header.classes)
        else {
            break;
        };
        starts.push(TrimBucketStart {
            index,
            declared_entry_count,
            offset,
            body_start,
        });
        cursor = next;
    }
    let mut buckets = Vec::new();
    for (position, start) in starts.iter().enumerate() {
        let body_end = starts
            .get(position + 1)
            .and_then(|next| next.offset.checked_sub(1))
            .unwrap_or(end);
        buckets.push(FeatureTrimBucket {
            index: start.index,
            declared_entry_count: start.declared_entry_count,
            decoded_entry_count: trim_bucket_entry_count(
                payload,
                start.body_start,
                body_end,
                header.classes,
                kind,
                position == 0,
            ),
            offset: start.offset,
        });
    }
    buckets
}

fn named_trim_bucket_count(
    payload: &[u8],
    start: usize,
    end: usize,
    bucket_class: u32,
) -> Option<(u32, usize)> {
    let label = find_bytes(payload, b"bucket_xar\0", start, end)? + b"bucket_xar\0".len();
    let opener = (label..end).find(|&offset| payload[offset] == psb::token::ARRAY_OPEN)?;
    trim_bucket_array_count(payload, opener, bucket_class)
}

fn positional_trim_bucket_count(
    payload: &[u8],
    mut cursor: usize,
    end: usize,
    classes: TrimTableClasses,
) -> Option<(u32, usize)> {
    match payload.get(cursor)? {
        &psb::token::ARRAY_OPEN => trim_bucket_array_count(payload, cursor, classes.bucket),
        0xf0 => {
            let (class, next) = psb::entity_ref(payload, cursor + 1)?;
            (class == classes.bucket).then_some(())?;
            cursor = next;
            (payload.get(cursor) == Some(&psb::token::ARRAY_OPEN)).then_some(())?;
            trim_bucket_array_count(payload, cursor, classes.bucket)
        }
        0xf1 => {
            let (class, next) = psb::entity_ref(payload, cursor + 1)?;
            (class == classes.table && payload.get(next) == Some(&0xe2)).then_some((0, next + 1))
        }
        0xe2 | 0xe0 if cursor < end => Some((0, cursor + 1)),
        _ => None,
    }
}

fn trim_bucket_array_count(
    payload: &[u8],
    opener: usize,
    bucket_class: u32,
) -> Option<(u32, usize)> {
    let (count, Some((class, _)), after_reference) = array_count_and_entity_ref(payload, opener)?
    else {
        return None;
    };
    (class == bucket_class
        && payload.get(after_reference..after_reference + 2) == Some(&[0xfb, 0xe3]))
    .then_some((count, after_reference + 2))
}

fn trim_bucket_entry_count(
    payload: &[u8],
    start: usize,
    end: usize,
    classes: TrimTableClasses,
    kind: TrimEntryKind,
    named_first: bool,
) -> Option<u32> {
    match kind {
        TrimEntryKind::Entity => {
            let mut rows = 0usize;
            for offset in start..end {
                if preceding_byte(payload, offset) == Some(0xe3)
                    && complete_trim_entity_entry(payload, offset, end)
                {
                    rows += 1;
                }
            }
            let prototype = usize::from(
                named_first && named_trim_entity_prototype_complete(payload, start, end, classes),
            );
            u32::try_from(rows + prototype).ok()
        }
        TrimEntryKind::Vertex => {
            let mut rows = BTreeSet::new();
            for offset in start..end {
                if payload.get(offset) == Some(&psb::token::ENTITY_REF) {
                    if let Ok((class, row)) = psb::reference_id(payload, offset + 1) {
                        if class == classes.entry
                            && trim_vertex_entry_bounds(payload, row, end).is_some()
                        {
                            rows.insert(row);
                        }
                    }
                }
                if preceding_byte(payload, offset) == Some(0xe3)
                    && trim_vertex_entry_bounds(payload, offset, end).is_some()
                {
                    rows.insert(offset);
                }
            }
            let prototype = usize::from(
                named_first && named_trim_vertex_prototype_complete(payload, start, end, classes),
            );
            u32::try_from(rows.len() + prototype).ok()
        }
    }
}

fn complete_trim_entity_entry(payload: &[u8], offset: usize, end: usize) -> bool {
    let mut cursor = offset;
    // Required ID/vertex lanes allow 0 and 0xf6 (as in main) so incomplete
    // bucket entries stay framed while rejecting structural tokens >= 0xc0;
    // nullable mode/center lanes accept any c0..ff null sentinel.
    for nullable in [false, true, false, false, true] {
        let next = if nullable {
            trim_entry_field(payload, cursor, end)
        } else {
            psb::nullable_compact_int(payload, cursor)
                .map(|(_, next)| next)
                .filter(|&next| next <= end)
        };
        let Some(next) = next else {
            return false;
        };
        cursor = next;
    }
    cursor < end && payload.get(cursor) == Some(&0)
}

fn trim_vertex_entry_bounds(
    payload: &[u8],
    offset: usize,
    end: usize,
) -> Option<(usize, u32, usize, usize)> {
    let mut cursor = offset;
    if payload.get(cursor) == Some(&psb::token::ARRAY_OPEN) {
        let (count, next) = psb::compact_int(payload, cursor + 1)?;
        cursor = next;
        let entities_start = cursor;
        for _ in 0..count {
            let (value, next) = segment_int(payload, cursor);
            value?;
            (next <= end).then_some(())?;
            cursor = next;
        }
        let (vertex_id, next) = segment_int(payload, cursor);
        let vertex_id = vertex_id?;
        return (next < end && payload.get(next) == Some(&0)).then_some((
            usize::try_from(count).ok()?,
            vertex_id,
            next + 1,
            entities_start,
        ));
    }
    let entities_start = cursor;
    let mut value_count = 0usize;
    let mut vertex_id = None;
    // A zero attribute byte ends the row, and only a structural byte can follow
    // it. Of two zeros after the entities, the first is therefore vertex
    // identifier zero and the second ends the row.
    while cursor < end {
        if payload.get(cursor) == Some(&0) {
            let zero_pair = cursor
                .checked_add(1)
                .filter(|&next| next < end)
                .and_then(|next| payload.get(next))
                == Some(&0);
            if zero_pair && value_count >= 2 {
                vertex_id = Some(0);
                cursor += 1;
                value_count += 1;
            }
            break;
        }
        let (value, next) = segment_int(payload, cursor);
        vertex_id = Some(value?);
        (next <= end).then_some(())?;
        cursor = next;
        value_count += 1;
        if value_count > 64 {
            return None;
        }
    }
    if value_count < 3 || cursor >= end {
        return None;
    }
    let follower = cursor.checked_add(1).and_then(|next| payload.get(next));
    if follower.is_some_and(|&byte| byte < psb::token::NAMED_RECORD) {
        return None;
    }
    Some((value_count - 1, vertex_id?, cursor + 1, entities_start))
}

fn trim_vertex_entry(payload: &[u8], offset: usize, end: usize) -> Option<(Vec<u32>, u32, usize)> {
    let (entity_count, vertex_id, next, mut cursor) =
        trim_vertex_entry_bounds(payload, offset, end)?;
    let mut entities = Vec::new();
    for _ in 0..entity_count {
        let (value, after_value) = segment_int(payload, cursor);
        let value = value?;
        entities.push(value);
        cursor = after_value;
    }
    Some((entities, vertex_id, next))
}

fn named_trim_entity_row(payload: &[u8], start: usize, end: usize) -> Option<FeatureTrimEntity> {
    let field = |label: &[u8]| {
        let mut cursor = find_bytes(payload, label, start, end)? + label.len();
        let value = next_segment_int(payload, &mut cursor);
        (cursor <= end).then_some(value)
    };
    let external_id = field(b"xid\0")??;
    (external_id != 0).then_some(())?;
    let mode = field(b"ent_mode\0")?;
    let start_vertex = field(b"start_vtx\0")??;
    let end_vertex = field(b"end_vtx\0")??;
    let center_vertex = field(b"center_vtx\0")?;
    Some(FeatureTrimEntity {
        external_id,
        mode,
        vertices: [start_vertex, end_vertex],
        kind: center_vertex.map_or(TrimEntityKind::Line, |center_vertex| TrimEntityKind::Arc {
            center_vertex,
        }),
        offset: start,
    })
}

fn trim_entry_field(payload: &[u8], offset: usize, end: usize) -> Option<usize> {
    let &head = payload.get(offset)?;
    let is_structural = matches!(
        head,
        0xe0 | 0xe2 | 0xe3 | 0xf0..=0xf5 | 0xf7 | 0xf8 | 0xf9 | 0xfb
    );
    let next = if head >= 0xc0 && !is_structural {
        offset + 1
    } else {
        psb::nullable_compact_int(payload, offset)?.1
    };
    (next <= end).then_some(next)
}

fn named_trim_entity_prototype_complete(
    payload: &[u8],
    start: usize,
    end: usize,
    classes: TrimTableClasses,
) -> bool {
    let entry_label = b"entry_ptr(entity_entry)\0";
    let Some(entry) = find_bytes(payload, entry_label, start, end) else {
        return false;
    };
    let mut cursor = entry + entry_label.len();
    if payload.get(cursor) != Some(&0xe3) {
        return false;
    }
    cursor += 1;
    let labels = [
        b"xid\0".as_slice(),
        b"ent_mode\0",
        b"start_vtx\0",
        b"end_vtx\0",
        b"center_vtx\0",
        b"pers_attribs\0",
    ];
    for label in labels {
        let Some(offset) = find_bytes(payload, label, cursor, end) else {
            return false;
        };
        let Some(next) = trim_entry_field(payload, offset + label.len(), end) else {
            return false;
        };
        cursor = next;
    }
    (cursor..end).any(|offset| {
        if payload.get(offset..offset + 3) != Some(&[0xf4, 0x04, psb::token::ENTITY_REF]) {
            return false;
        }
        psb::reference_id(payload, offset + 3)
            .is_ok_and(|(class, next)| class == classes.table && payload.get(next) == Some(&0xe2))
    })
}

fn named_trim_vertex_prototype_complete(
    payload: &[u8],
    start: usize,
    end: usize,
    classes: TrimTableClasses,
) -> bool {
    let Some(entity_ids) = find_bytes(payload, b"ent_ids\0", start, end) else {
        return false;
    };
    let array = entity_ids + b"ent_ids\0".len();
    if payload.get(array) != Some(&psb::token::ARRAY_OPEN) {
        return false;
    }
    let Some((count @ 2.., mut cursor)) = psb::compact_int(payload, array + 1) else {
        return false;
    };
    for _ in 0..count {
        let (value, next) = segment_int(payload, cursor);
        if value.is_none() || next > end {
            return false;
        }
        cursor = next;
    }
    let Some(vertex_id) = find_bytes(payload, b"vertex_id\0", cursor, end) else {
        return false;
    };
    let (vertex, next) = segment_int(payload, vertex_id + b"vertex_id\0".len());
    if vertex.is_none() || next > end {
        return false;
    }
    let Some(attributes) = find_bytes(payload, b"attribs\0", next, end) else {
        return false;
    };
    let Some(next) = trim_entry_field(payload, attributes + b"attribs\0".len(), end) else {
        return false;
    };
    (next..end).any(|offset| {
        if payload.get(offset..offset + 2) != Some(&[0xf3, psb::token::ENTITY_REF]) {
            return false;
        }
        psb::reference_id(payload, offset + 2)
            .is_ok_and(|(class, next)| class == classes.table && payload.get(next) == Some(&0xe2))
    })
}

fn trim_table_header(
    payload: &[u8],
    label: &[u8],
    start: usize,
    end: usize,
) -> Option<TrimTableHeader> {
    let table = find_bytes(payload, label, start, end)? + label.len();
    let opener = (table..end).find(|&offset| payload[offset] == psb::token::ARRAY_OPEN)?;
    let (declared_count, Some((table_class, _)), after_count) =
        array_count_and_entity_ref(payload, opener)?
    else {
        return None;
    };
    let bucket_label = find_bytes(payload, b"bucket_xar\0", table, end)? + b"bucket_xar\0".len();
    let bucket_opener =
        (bucket_label..end).find(|&offset| payload[offset] == psb::token::ARRAY_OPEN)?;
    let (_, Some((bucket_class, _)), _) = array_count_and_entity_ref(payload, bucket_opener)?
    else {
        return None;
    };
    let entry_class = (after_count..end).find_map(|offset| {
        let (class, after_reference) = psb::entity_ref(payload, offset)?;
        if label == b"vert_tab\0" {
            let (first, next) = segment_int(payload, after_reference);
            let (second, next) = segment_int(payload, next);
            let (third, next) = segment_int(payload, next);
            return (class != table_class
                && first.is_some()
                && second.is_some()
                && third.is_some()
                && payload.get(next) == Some(&0))
            .then_some(class);
        }
        (payload.get(after_reference..after_reference + 2) == Some(&[0, 0xe3])).then_some(class)
    })?;
    Some(TrimTableHeader {
        declared_count,
        classes: TrimTableClasses {
            table: table_class,
            bucket: bucket_class,
            entry: entry_class,
        },
    })
}

fn positional_table_region(
    payload: &[u8],
    start: usize,
    end: usize,
    table_class: u32,
    next_table_class: Option<u32>,
) -> Option<(TableHeader<'_>, usize)> {
    let header = TableHeader::sole(payload, start, end, table_class)?;
    let region_end = next_table_class
        .and_then(|class| TableHeader::first(payload, header.rows_start, end, class))
        .map_or(end, |next| next.offset);
    Some((header, region_end))
}

fn positional_trim_entity_table(
    payload: &[u8],
    start: usize,
    end: usize,
    classes: TrimTableClasses,
    next_table_class: Option<u32>,
) -> Option<FeatureTrimEntityTable> {
    let TrimTableClasses {
        table: table_class,
        entry: entry_class,
        ..
    } = classes;
    let (header, region_end) =
        positional_table_region(payload, start, end, table_class, next_table_class)?;
    let has_entry_class = (header.rows_start..region_end).any(|offset| {
        if payload.get(offset) != Some(&psb::token::ENTITY_REF) {
            return false;
        }
        psb::reference_id(payload, offset + 1).is_ok_and(|(class, after_reference)| {
            class == entry_class
                && payload.get(after_reference..after_reference + 2) == Some(&[0, 0xe3])
        })
    });
    let starts = if header.declared_count == 0 || has_entry_class {
        header.rows_start + 1..region_end
    } else {
        region_end..region_end
    };
    let starts = starts.filter(|&offset| preceding_byte(payload, offset) == Some(0xe3));
    let (rows, solved_external_ids) = trim_entity_rows(payload, starts, region_end);
    let buckets = trim_buckets(
        payload,
        header.offset,
        region_end,
        TrimTableHeader {
            declared_count: header.declared_count,
            classes,
        },
        TrimEntryKind::Entity,
    );
    Some(FeatureTrimEntityTable {
        declared_count: Some(header.declared_count),
        entity_ref: Some(table_class),
        entry_ref: Some(entry_class),
        buckets,
        solved_external_ids,
        rows,
        offset: header.offset,
    })
}

fn trim_vertex_table(
    payload: &[u8],
    start: usize,
    end: usize,
    segments: Option<&FeatureSegmentTable>,
    variables: Option<&FeatureVariableTable>,
) -> Option<FeatureTrimVertexTable> {
    const CHAINS_WINDOW: usize = 120;
    let table = find_bytes(payload, b"vert_tab\0", start, end)?;
    let header = trim_table_header(payload, b"vert_tab\0", start, end);
    let region_end = [
        b"skamp_ptr\0".as_slice(),
        b"triples_ptr\0",
        b"order_table\0",
        b"dimtab_ptr\0",
        b"relat_ptr\0",
        b"p_saved_result\0",
        b"S2D",
    ]
    .into_iter()
    .filter_map(|label| find_bytes(payload, label, table + b"vert_tab\0".len(), end))
    .min()
    .unwrap_or(end);
    let chains_end = table
        .checked_add(b"vert_tab\0".len())
        .and_then(|after_label| after_label.checked_add(CHAINS_WINDOW))
        .map_or(end, |window_end| window_end.min(end));
    let chains = find_bytes(payload, b"chains\0", table, chains_end)?;
    let (_, Some((_, reference_bytes)), reference_end) =
        array_count_and_entity_ref(payload, chains + b"chains\0".len())?
    else {
        return None;
    };
    let reference = reference_bytes.get(1..)?;
    let marker_len = reference.len().checked_add(3)?;
    let is_block_marker = |offset: usize| {
        payload.get(offset..region_end).is_some_and(|tail| {
            tail.starts_with(&[0xf3, psb::token::ENTITY_REF])
                && tail.get(2..).is_some_and(|tail| {
                    tail.starts_with(reference) && tail.get(reference.len()) == Some(&0xe2)
                })
        })
    };
    let first_marker = (reference_end..region_end).find(|&offset| is_block_marker(offset))?;
    let mut cursor = first_marker;

    let mut rows = Vec::new();
    let reconciled = variables.map(FeatureVariableTable::reconciled_points);
    if let Some(header) = header {
        if named_trim_vertex_prototype_complete(
            payload,
            table,
            first_marker + marker_len,
            header.classes,
        ) {
            let label = find_bytes(payload, b"ent_ids\0", table, first_marker)?;
            let array = label + b"ent_ids\0".len();
            let (count, mut position) = psb::compact_int(payload, array + 1)?;
            let mut entities = Vec::new();
            for _ in 0..count {
                entities.push(next_segment_int(payload, &mut position)?);
            }
            let label = find_bytes(payload, b"vertex_id\0", position, first_marker)?;
            let mut position = label + b"vertex_id\0".len();
            let vertex_id = next_segment_int(payload, &mut position)?;
            rows.push(FeatureTrimVertex {
                section_coordinates: trim_vertex_corner_with(
                    &entities,
                    segments,
                    variables,
                    reconciled.as_ref(),
                ),
                vertex_id,
                entities,
                offset: array,
            });
        }
    }
    while cursor < region_end {
        if is_block_marker(cursor) {
            cursor += marker_len;
            let (_, next) = segment_int(payload, cursor);
            cursor = next;
            continue;
        }
        match payload[cursor] {
            psb::token::ARRAY_OPEN => {
                if let Some((entities, vertex_id, next)) =
                    trim_vertex_entry(payload, cursor, region_end)
                {
                    rows.push(FeatureTrimVertex {
                        section_coordinates: trim_vertex_corner_with(
                            &entities,
                            segments,
                            variables,
                            reconciled.as_ref(),
                        ),
                        vertex_id,
                        entities,
                        offset: cursor,
                    });
                    cursor = next;
                } else {
                    cursor =
                        psb::compact_int(payload, cursor + 1).map_or(cursor + 1, |(_, next)| next);
                }
                continue;
            }
            psb::token::ENTITY_REF => {
                let Ok((class, next)) = psb::reference_id(payload, cursor + 1) else {
                    cursor += 1;
                    continue;
                };
                if header.is_some_and(|header| class == header.classes.entry) {
                    if let Some((entities, vertex_id, after_entry)) =
                        trim_vertex_entry(payload, next, region_end)
                    {
                        rows.push(FeatureTrimVertex {
                            section_coordinates: trim_vertex_corner_with(
                                &entities,
                                segments,
                                variables,
                                reconciled.as_ref(),
                            ),
                            vertex_id,
                            entities,
                            offset: next,
                        });
                        cursor = after_entry;
                        continue;
                    }
                }
                cursor = next;
                continue;
            }
            0x00 | 0xf1 | 0xe2 | 0xe3 | 0xfb => {
                cursor += 1;
                continue;
            }
            _ => {}
        }
        let row_offset = cursor;
        let Some((entities, vertex_id, next)) = trim_vertex_entry(payload, cursor, region_end)
        else {
            cursor += 1;
            continue;
        };
        rows.push(FeatureTrimVertex {
            section_coordinates: trim_vertex_corner_with(
                &entities,
                segments,
                variables,
                reconciled.as_ref(),
            ),
            vertex_id,
            entities,
            offset: row_offset,
        });
        cursor = next;
    }
    let buckets = match header {
        Some(header) => trim_buckets(payload, table, region_end, header, TrimEntryKind::Vertex),
        None => Vec::new(),
    };
    Some(FeatureTrimVertexTable {
        declared_count: header.map(|header| header.declared_count),
        entity_ref: header.map(|header| header.classes.table),
        entry_ref: header.map(|header| header.classes.entry),
        buckets,
        rows,
        offset: table,
    })
}

fn positional_trim_vertex_table(
    payload: &[u8],
    start: usize,
    end: usize,
    classes: TrimTableClasses,
    segments: Option<&FeatureSegmentTable>,
    variables: Option<&FeatureVariableTable>,
) -> Option<FeatureTrimVertexTable> {
    let TrimTableClasses {
        table: table_class,
        entry: entry_class,
        ..
    } = classes;
    let (header, region_end) = positional_table_region(payload, start, end, table_class, None)?;
    let reconciled = variables.map(FeatureVariableTable::reconciled_points);
    let mut rows = Vec::new();
    let mut cursor = header.rows_start;
    while cursor < region_end {
        if payload.get(cursor) != Some(&psb::token::ENTITY_REF) {
            cursor += 1;
            continue;
        }
        let Ok((class, after_reference)) = psb::reference_id(payload, cursor + 1) else {
            cursor += 1;
            continue;
        };
        if class != entry_class {
            cursor += 1;
            continue;
        }
        let row_offset = after_reference;
        let Some((entities, vertex_id, next)) = trim_vertex_entry(payload, row_offset, region_end)
        else {
            cursor += 1;
            continue;
        };
        rows.push(FeatureTrimVertex {
            section_coordinates: trim_vertex_corner_with(
                &entities,
                segments,
                variables,
                reconciled.as_ref(),
            ),
            vertex_id,
            entities,
            offset: row_offset,
        });
        cursor = next.max(cursor + 1);
    }
    let buckets = trim_buckets(
        payload,
        header.offset,
        region_end,
        TrimTableHeader {
            declared_count: header.declared_count,
            classes,
        },
        TrimEntryKind::Vertex,
    );
    Some(FeatureTrimVertexTable {
        declared_count: Some(header.declared_count),
        entity_ref: Some(table_class),
        entry_ref: Some(entry_class),
        buckets,
        rows,
        offset: header.offset,
    })
}

const TRIM_COORDINATE_EPS: f64 = 1.0e-9;
const TRIM_INTERSECTION_EPS: f64 = 1.0e-12;

fn reconcile_scalar_rows(
    rows: impl Iterator<Item = ScalarLane>,
) -> Result<Option<cadmpeg_ir::scalar::FiniteReal>, ()> {
    let mut first: Option<cadmpeg_ir::scalar::FiniteReal> = None;
    let mut missing = false;
    for lane in rows {
        let value = match lane {
            ScalarLane::Value(value) => value,
            ScalarLane::Undefined => {
                missing = true;
                continue;
            }
            ScalarLane::OpaqueFullWidth => return Err(()),
        };
        let value = cadmpeg_ir::scalar::FiniteReal::new(value).ok_or(())?;
        if let Some(first) = first {
            let scale = first.get().abs().max(value.get().abs()).max(1.0);
            ((value.get() - first.get()).abs() <= EPS_PARAMETER_AGREEMENT * scale)
                .then_some(())
                .ok_or(())?;
        } else {
            first = Some(value);
        }
    }
    if missing && first.is_some() {
        Err(())
    } else {
        Ok(first)
    }
}

fn resolved_trim_scalar(
    variables: &FeatureVariableTable,
    variable_type: VariableType,
    key: u32,
) -> Result<Option<cadmpeg_ir::scalar::FiniteReal>, ()> {
    reconcile_scalar_rows(
        variables
            .rows
            .iter()
            .filter(|row| row.variable_type == variable_type && row.key == key)
            .map(|row| row.value),
    )
}

fn trim_endpoint_radius(
    segment: &FeatureSegment,
    center: [f64; 2],
    points: &BTreeMap<u32, [Option<f64>; 2]>,
) -> Result<Option<cadmpeg_ir::scalar::PositiveReal>, ()> {
    let mut first: Option<cadmpeg_ir::scalar::PositiveReal> = None;
    for point_id in segment.point_ids() {
        let Some([Some(u), Some(v)]) = points.get(&point_id).copied() else {
            continue;
        };
        let radius = (u - center[0]).hypot(v - center[1]);
        let radius = cadmpeg_ir::scalar::PositiveReal::new(radius).ok_or(())?;
        if radius.get() <= TRIM_INTERSECTION_EPS {
            return Err(());
        }
        if let Some(first) = first {
            let scale = first.get().max(radius.get()).max(1.0);
            ((radius.get() - first.get()).abs() <= TRIM_COORDINATE_EPS * scale)
                .then_some(())
                .ok_or(())?;
        } else {
            first = Some(radius);
        }
    }
    Ok(first)
}

fn trim_radius(
    segment: &FeatureSegment,
    center: [f64; 2],
    points: &BTreeMap<u32, [Option<f64>; 2]>,
    variables: &FeatureVariableTable,
) -> Option<cadmpeg_ir::scalar::PositiveReal> {
    let stored = resolved_trim_scalar(variables, VariableType::Radius, segment.radius_ref?).ok()?;
    let endpoint = trim_endpoint_radius(segment, center, points).ok()?;
    let radius = match (stored, endpoint) {
        (Some(stored), Some(endpoint)) => {
            let scale = stored.get().abs().max(endpoint.get()).max(1.0);
            ((stored.get() - endpoint.get()).abs() <= TRIM_COORDINATE_EPS * scale)
                .then_some(stored.get())?
        }
        (Some(stored), None) => stored.get(),
        (None, Some(endpoint)) => endpoint.get(),
        (None, None) => return None,
    };
    cadmpeg_ir::scalar::PositiveReal::new(radius)
}

fn trim_carrier(
    segment: &FeatureSegment,
    points: &BTreeMap<u32, [Option<f64>; 2]>,
    variables: &FeatureVariableTable,
) -> Option<Carrier> {
    let point = |point_id| finite_point(points.get(&point_id).copied()?);
    match segment.kind {
        FeatureSegmentKind::Line(_) => {
            let [start, end] = segment.point_ids().map(point);
            let (start, end) = (start?, end?);
            let scale = [start.u, start.v, end.u, end.v]
                .map(f64::abs)
                .into_iter()
                .fold(1.0, f64::max);
            ((end.u - start.u).hypot(end.v - start.v) > TRIM_INTERSECTION_EPS * scale)
                .then_some(Carrier::Segment([start, end]))
        }
        FeatureSegmentKind::Arc(_) => {
            let center = point(segment.center_id?)?;
            let radius = trim_radius(segment, [center.u, center.v], points, variables)?.get();
            Some(Carrier::Circle { center, radius })
        }
        FeatureSegmentKind::Point(_) => None,
    }
}

fn finite_point([u, v]: [Option<f64>; 2]) -> Option<FinitePoint2> {
    FinitePoint2::new(Point2::new(u?, v?))
}

#[cfg(test)]
fn trim_vertex_corner(
    entity_ids: &[u32],
    segments: Option<&FeatureSegmentTable>,
    variables: Option<&FeatureVariableTable>,
) -> Option<FinitePoint2> {
    let reconciled = variables.map(FeatureVariableTable::reconciled_points);
    trim_vertex_corner_with(entity_ids, segments, variables, reconciled.as_ref())
}

fn trim_vertex_corner_with(
    entity_ids: &[u32],
    segments: Option<&FeatureSegmentTable>,
    variables: Option<&FeatureVariableTable>,
    reconciled: Option<&ReconciledPoints<[Option<f64>; 2]>>,
) -> Option<FinitePoint2> {
    let (Some(segments), Some(variables), Some(reconciled)) = (segments, variables, reconciled)
    else {
        return None;
    };
    if !variables.is_complete() || entity_ids.len() < 2 {
        return None;
    }
    let mut unique_entities = BTreeSet::new();
    for entity_id in entity_ids {
        if unique_entities.contains(entity_id) {
            return None;
        }
        unique_entities.insert(*entity_id);
    }
    let ReconciledPoints {
        points,
        ambiguous: ambiguous_points,
    } = reconciled;
    let mut incident = Vec::new();
    for entity_id in entity_ids {
        let segment = segments.unique_segment(*entity_id)?;
        incident.push(segment);
    }
    if let [first, second] = incident.as_slice() {
        let (first_ids, second_ids) = (first.point_ids(), second.point_ids());
        let mut common = first_ids.into_iter().filter(|id| second_ids.contains(id));
        let point_id = common.next();
        let stored = point_id
            .filter(|id| common.all(|other| other == *id) && !ambiguous_points.contains(id))
            .and_then(|id| finite_point(points.get(&id).copied()?));
        if let Some(stored) = stored {
            let contradicted = [first, second].into_iter().any(|segment| {
                let FeatureSegmentKind::Arc(_) = segment.kind else {
                    return false;
                };
                let Some(center) = segment
                    .center_id
                    .and_then(|id| finite_point(points.get(&id).copied()?))
                else {
                    return false;
                };
                let stored_radius = segment.radius_ref.and_then(|radius_ref| {
                    resolved_trim_scalar(variables, VariableType::Radius, radius_ref).ok()?
                });
                let Some(radius) = stored_radius else {
                    return trim_endpoint_radius(segment, [center.u, center.v], points).is_err();
                };
                let distance = (stored.u - center.u).hypot(stored.v - center.v);
                let scale = radius.get().abs().max(distance).max(1.0);
                (radius.get() - distance).abs() > TRIM_COORDINATE_EPS * scale
            });
            if !contradicted {
                return Some(stored);
            }
        }
    }
    let mut carriers = Vec::new();
    for segment in incident {
        let carrier = trim_carrier(segment, points, variables)?;
        carriers.push(carrier);
    }
    corner(&carriers)
}

#[derive(Default)]
struct OrderPairs {
    internal_by_external: BTreeMap<u32, u32>,
    external_by_internal: BTreeMap<u32, u32>,
    rows: BTreeSet<(u32, u32, u32)>,
}

impl OrderPairs {
    fn admit(&mut self, external_id: u32, internal_id: u32, bitmask: u32) -> bool {
        *self
            .internal_by_external
            .entry(external_id)
            .or_insert(internal_id)
            == internal_id
            && *self
                .external_by_internal
                .entry(internal_id)
                .or_insert(external_id)
                == external_id
            && self.rows.insert((external_id, internal_id, bitmask))
    }
}

/// Read up to `row_limit` rows `<ext_id> <int_id> <bitmask>`, with `f6` after each
/// when the prototype has a null `rg_ref_id`. `e2` closes a row, and the end of
/// the table can close the last one. A row that `end` cuts refuses the table.
fn order_rows(
    payload: &[u8],
    mut cursor: usize,
    end: usize,
    null_reference: bool,
    row_limit: usize,
) -> Option<Vec<FeatureOrderRow>> {
    let view = View::over_retained(payload).child(cursor.min(end), end)?;
    let mut rows = Vec::new();
    let mut pairs = OrderPairs::default();
    while cursor < end && rows.len() < row_limit {
        if payload.get(cursor) == Some(&0xe2) {
            cursor += 1;
            continue;
        }
        let offset = cursor;
        let (external_id, next) = segment_int(payload, offset);
        let (internal_id, next) = segment_int(payload, next);
        let (bitmask, next) = segment_int(payload, next);
        let (Some(external_id), Some(internal_id), Some(bitmask)) =
            (external_id, internal_id, bitmask)
        else {
            break;
        };
        let mut tail = view.child(next, end)?;
        if null_reference && tail.u8() != Some(0xf6) {
            break;
        }
        let row_separator = tail.unread().first() == Some(&0xe2);
        let table_boundary = matches!(
            tail.unread(),
            [] | [0xe0 | 0xf1 | 0xf3, ..] | [0xf2, psb::token::ENTITY_REF, ..]
        );
        if !(row_separator || table_boundary) || !pairs.admit(external_id, internal_id, bitmask) {
            break;
        }
        rows.push(FeatureOrderRow {
            external_id,
            internal_id,
            bitmask,
            offset,
        });
        if !row_separator {
            break;
        }
        cursor = tail.position() + 1;
    }
    Some(rows)
}

fn order_table(payload: &[u8], start: usize, end: usize) -> Option<FeatureOrderTable> {
    let view = View::over_retained(payload).child(start, end)?;
    let table = find_bytes(payload, b"order_table\0", start, end)?;
    let (declared_count, entity_ref, mut cursor) =
        array_count_and_entity_ref(payload, table + b"order_table\0".len())?;
    let entity_ref = entity_ref.map(|(value, _)| value);
    let close = find_bytes(payload, &[0xf1, psb::token::ENTITY_REF], cursor, end)?;
    let prototype = (|| {
        let mut field = cursor;
        for label in [b"ext_id\0".as_slice(), b"int_id\0", b"bitmask\0"] {
            let offset = find_bytes(payload, label, field, close)?;
            let (_, next) = segment_int(payload, offset + label.len());
            (next > offset + label.len() && next <= close).then_some(())?;
            field = next;
        }
        match view.child(field, close)?.window() {
            [] => Some(false),
            b"\xe0\x01rg_ref_id\0\xf6" => Some(true),
            _ => None,
        }
    })();
    let Ok((_, next)) = psb::reference_id(payload, close + 2) else {
        return None;
    };
    cursor = next;
    if payload.get(cursor) == Some(&0xe2) {
        cursor += 1;
    }
    let declared_body_rows = if prototype.is_some() {
        declared_count.checked_sub(1)?
    } else {
        declared_count
    };
    let row_limit = usize::try_from(declared_body_rows).ok()?;
    let rows = order_rows(payload, cursor, end, prototype == Some(true), row_limit)?;
    Some(FeatureOrderTable {
        declared_count,
        has_prototype: prototype.is_some(),
        entity_ref,
        rows,
        offset: table,
    })
}

fn positional_order_table(
    payload: &[u8],
    start: usize,
    end: usize,
    table_class: u32,
) -> Option<FeatureOrderTable> {
    let view = View::over_retained(payload).child(start, end)?;
    let header = TableHeader::sole(payload, start, end, table_class)?;
    let cursor = header.rows_start;
    let prototype = (|| {
        let (_, mut prototype) = psb::entity_ref(payload, cursor)?;
        for _ in 0..3 {
            let (_, next) = segment_int(payload, prototype);
            (next > prototype).then_some(())?;
            prototype = next;
        }
        let mut tail = view.child(prototype, end)?;
        let null_reference = tail.u8() == Some(0xf6);
        if null_reference {
            prototype = tail.position();
        }
        (payload.get(prototype..prototype + 2) == Some(&[0xf1, psb::token::ENTITY_REF]))
            .then_some(())?;
        let (class, after_reference) = psb::reference_id(payload, prototype + 2).ok()?;
        (class == table_class && payload.get(after_reference) == Some(&0xe2)).then_some(())?;
        Some((after_reference + 1, null_reference))
    })();
    let rows = match prototype.filter(|&(rows_start, _)| rows_start < end) {
        Some((rows_start, null_reference)) => {
            let row_limit = index_from_u32(header.declared_count.checked_sub(1)?);
            order_rows(payload, rows_start, end, null_reference, row_limit)?
        }
        None => Vec::new(),
    };
    Some(FeatureOrderTable {
        declared_count: header.declared_count,
        has_prototype: prototype.is_some(),
        entity_ref: Some(table_class),
        rows,
        offset: header.offset,
    })
}

fn named_compact_int(payload: &[u8], label: &[u8], start: usize, end: usize) -> Option<u32> {
    let at = find_bytes(payload, label, start, end)? + label.len();
    let (value, next) = segment_int(payload, at);
    value.filter(|_| next <= end)
}

fn gsec3d_plane_id(payload: &[u8], start: usize, end: usize) -> Option<u32> {
    let label = b"plane_id\0";
    let reference_planes = find_bytes(payload, b"\xe0\x00ref_planes\0", start, end).unwrap_or(end);
    let mut cursor = start;
    while let Some(at) = find_bytes(payload, label, cursor, reference_planes) {
        cursor = at + label.len();
        let (value, next) = segment_int(payload, cursor);
        if next <= reference_planes && value.is_some() {
            return value;
        }
    }
    cursor = reference_planes;
    while let Some(at) = find_bytes(payload, label, cursor, end) {
        cursor = at + label.len();
        if at
            .checked_sub(2)
            .and_then(|header| payload.get(header..at))
            .is_some_and(|header| header == [psb::token::NAMED_RECORD, 1].as_slice())
        {
            continue;
        }
        let (value, next) = segment_int(payload, cursor);
        if next <= end && value.is_some() {
            return value;
        }
    }
    None
}

fn section_3d(payload: &[u8], start: usize, end: usize) -> Option<FeatureSection3d> {
    const GSEC3D: &[u8] = b"\xe0\x00gsec3d_ptr\0";
    const SAVED_RESULT: &[u8] = b"\xe0\x00p_saved_result\0";
    let section = find_bytes(payload, GSEC3D, start, end)?;
    let record_end = find_bytes(payload, GSEC3D, section + GSEC3D.len(), end).unwrap_or(end);
    let placement_end =
        find_bytes(payload, SAVED_RESULT, section, record_end).unwrap_or(record_end);
    let sketch_plane_entity_id = gsec3d_plane_id(payload, section, placement_end);
    let sketch_plane_flip = find_bytes(payload, b"plane_flip\0", section, placement_end)
        .and_then(|at| payload.get(at + b"plane_flip\0".len()).copied())
        .and_then(BinaryFlag::decode);

    let mut reference_plane_entity_ids = Vec::new();
    let mut reference_plane_datum_geometry_id = None;
    if let Some(references) = find_bytes(payload, b"\xe0\x00ref_planes\0", section, placement_end) {
        let mut cursor = references + b"\xe0\x00ref_planes\0".len();
        let array = (payload.get(cursor) == Some(&psb::token::ARRAY_OPEN))
            .then(|| psb::compact_int(payload, cursor + 1))
            .flatten();
        if let Some((count, next)) = array {
            cursor = next;
            for _ in 0..count {
                if payload.get(cursor) != Some(&psb::token::ENTITY_REF) {
                    break;
                }
                let Ok((entity_id, next)) = psb::reference_id(payload, cursor + 1) else {
                    break;
                };
                reference_plane_entity_ids.push(entity_id);
                cursor = next;
            }
            let nested_end = placement_end;
            reference_plane_datum_geometry_id =
                named_compact_int(payload, b"\xe0\x01plane_id\0", cursor, nested_end);
        }
    }

    let named_flag = |label: &[u8]| {
        find_bytes(payload, label, section, placement_end)
            .and_then(|at| payload.get(at + label.len()).copied())
            .and_then(BinaryFlag::decode)
    };
    let orientation = FeatureSectionOrientation {
        section_flip: named_flag(b"\xe0\x01flip\0"),
        reference_type: named_compact_int(payload, b"\xe0\x01ref_type\0", section, placement_end),
        segment_id: named_compact_int(payload, b"\xe0\x01seg_id\0", section, placement_end),
        reference_flip: named_flag(b"\xe0\x01flip_flag\0"),
    };

    let mut dimension_ids = Vec::new();
    if let Some(table) = find_bytes(payload, b"dim_id_tab\0", section, record_end) {
        let mut cursor = table + b"dim_id_tab\0".len();
        while payload
            .get(cursor)
            .is_some_and(|byte| matches!(byte, 0xf1..=0xf3))
        {
            cursor += 1;
        }
        let array = (payload.get(cursor) == Some(&psb::token::ARRAY_OPEN))
            .then(|| psb::compact_int(payload, cursor + 1))
            .flatten();
        if let Some((count, next)) = array {
            cursor = next;
            for _ in 0..count {
                let (Some(value), next) = segment_int(payload, cursor) else {
                    break;
                };
                dimension_ids.push(value);
                cursor = next;
            }
        }
    }
    Some(FeatureSection3d {
        sketch_plane_entity_id,
        sketch_plane_flip,
        reference_planes: ReferencePlanes::Named(reference_plane_entity_ids),
        reference_plane_datum_geometry_id,
        orientation,
        dimension_ids,
        offset: section,
    })
}

const NAMELESS_PLACEMENT_HEADER: &[u8] = b"\x07NONAME\0";

pub(crate) fn positional_section_3d(
    payload: &[u8],
    start: usize,
    end: usize,
) -> Option<FeatureSection3d> {
    let (section, name_end) = (start..end)
        .filter(|&offset| {
            let header = &payload[offset..end];
            header.starts_with(b"\x07S2D") || header.starts_with(NAMELESS_PLACEMENT_HEADER)
        })
        .find_map(|section| {
            let name_end = payload[section + 1..end]
                .iter()
                .position(|&byte| byte == 0)?
                + section
                + 1;
            Some((section, name_end))
        })?;
    let mut result = FeatureSection3d {
        sketch_plane_entity_id: None,
        sketch_plane_flip: None,
        reference_planes: ReferencePlanes::Positional(Vec::new()),
        reference_plane_datum_geometry_id: None,
        orientation: FeatureSectionOrientation::default(),
        dimension_ids: Vec::new(),
        offset: section,
    };
    let mut cursor = name_end + 1;
    let Some(section_flip) = payload.get(cursor).copied() else {
        return Some(result);
    };
    result.orientation.section_flip = BinaryFlag::decode(section_flip);
    cursor += 1;
    if next_nullable_segment_int(payload, &mut cursor).is_err()
        || payload.get(cursor) != Some(&0xe1)
    {
        return Some(result);
    }
    cursor += 1;
    if next_nullable_segment_int(payload, &mut cursor).is_err() {
        return Some(result);
    }
    let (sketch_plane_entity_id, next) = section_frames::plane_id(payload, cursor);
    if next <= cursor {
        return Some(result);
    }
    result.sketch_plane_entity_id = sketch_plane_entity_id;
    cursor = next;
    let Some(sketch_plane_flip) = payload.get(cursor).copied() else {
        return Some(result);
    };
    result.sketch_plane_flip = BinaryFlag::decode(sketch_plane_flip);
    cursor += 1;
    let Some((reference_count, Some((_, table_reference)), mut cursor)) =
        array_count_and_entity_ref(payload, cursor)
    else {
        return Some(result);
    };
    if payload.get(cursor..cursor + 2) != Some(&[0xfb, 0xe2]) {
        return Some(result);
    }
    cursor += 2;
    if payload.get(cursor) != Some(&psb::token::ENTITY_REF) {
        return Some(result);
    }
    let Ok((_, next)) = psb::reference_id(payload, cursor + 1) else {
        return Some(result);
    };
    cursor = next;

    let row_count = index_from_u32(reference_count);
    let mut reference_plane_rows = Vec::new();
    for row in 0..row_count {
        let (Some(plane_id), next) = segment_int(payload, cursor) else {
            break;
        };
        cursor = next;
        let (reference_type, next) = segment_int(payload, cursor);
        if next <= cursor {
            break;
        }
        cursor = next;
        let (external_reference_id, next) = segment_int(payload, cursor);
        if next <= cursor {
            break;
        }
        cursor = next;
        let (segment_id, next) = segment_int(payload, cursor);
        if next <= cursor {
            break;
        }
        cursor = next;
        let (sub_index, next) = segment_int(payload, cursor);
        if next <= cursor {
            break;
        }
        cursor = next;
        let reference_flip = payload.get(cursor).copied().and_then(BinaryFlag::decode);
        let (_, next) = segment_int(payload, cursor);
        if next <= cursor {
            break;
        }
        cursor = next;
        reference_plane_rows.push(FeatureSectionReferencePlane {
            plane_entity_id: plane_id,
            reference_type,
            external_reference_id,
            segment_id,
            sub_index,
            reference_flip,
        });
        if row + 1 < row_count {
            let Some(separator_at) = find_class_close(payload, cursor, end, 0xf2, table_reference)
            else {
                break;
            };
            cursor = separator_at + table_reference.len() + 2;
        }
    }
    result.reference_planes = ReferencePlanes::Positional(reference_plane_rows);
    Some(result)
}

pub(super) fn dimension_unit(dimension_type: u32) -> DimensionUnit {
    match dimension_type {
        0x0a => DimensionUnit::Radians,
        0x01..=0x05 => DimensionUnit::Millimeters,
        _ => DimensionUnit::SchemaDefined,
    }
}

fn named_dimension_reference(
    payload: &[u8],
    start: usize,
    end: usize,
) -> Option<(FeatureDimensionReference, usize)> {
    let item_label = find_bytes(payload, b"item_id\0", start, end)?;
    let mut cursor = item_label + b"item_id\0".len();
    let item_id = next_nullable_segment_int(payload, &mut cursor).ok()?;
    let sense_label = find_bytes(payload, b"sense\0", cursor, end)?;
    cursor = sense_label + b"sense\0".len();
    let sense = next_nullable_segment_int(payload, &mut cursor).ok()?;
    let point_label = find_bytes(payload, b"point\0", cursor, end)?;
    cursor = point_label + b"point\0".len();
    (payload.get(cursor) == Some(&psb::token::ARRAY_OPEN)).then_some(())?;
    let (declared_count, after_count) = psb::compact_int(payload, cursor + 1)?;
    (declared_count == 2).then_some(())?;
    cursor = after_count;
    let point = segment_slots(payload, &mut cursor, 2)?;
    let [first, second] = [point[0], point[1]];
    Some((
        FeatureDimensionReference {
            item_id,
            sense,
            point: [first, second],
            offset: item_label,
        },
        cursor,
    ))
}

fn dimension_reference_table(
    payload: &[u8],
    start: usize,
    end: usize,
) -> Option<FeatureDimensionReferenceTable> {
    let table = find_bytes(payload, b"dim_ref\0", start, end)?;
    let mut cursor = table + b"dim_ref\0".len();
    while payload
        .get(cursor)
        .is_some_and(|byte| matches!(byte, 0xf1..=0xf3))
    {
        cursor += 1;
    }
    let (declared_count, entity_ref_info, mut cursor) =
        array_count_and_entity_ref(payload, cursor)?;
    let (entity_ref, reference_bytes) = match entity_ref_info {
        Some((value, bytes)) => (Some(value), bytes.get(1..)),
        None => (None, None),
    };
    if payload.get(cursor..cursor + 2) == Some(&[psb::token::ARRAY_CLOSE, 0xe2]) {
        cursor += 2;
    } else {
        return Some(FeatureDimensionReferenceTable {
            declared_count,
            entity_ref,
            rows: Vec::new(),
            offset: table,
        });
    }
    if declared_count == 0 {
        return Some(FeatureDimensionReferenceTable {
            declared_count,
            entity_ref,
            rows: Vec::new(),
            offset: table,
        });
    }

    let mut rows = Vec::new();
    let Some((prototype, prototype_end)) = named_dimension_reference(payload, cursor, end) else {
        return Some(FeatureDimensionReferenceTable {
            declared_count,
            entity_ref,
            rows,
            offset: table,
        });
    };
    rows.push(prototype);
    let Some(reference_bytes) = reference_bytes else {
        return Some(FeatureDimensionReferenceTable {
            declared_count,
            entity_ref,
            rows,
            offset: table,
        });
    };
    let separator_len = reference_bytes.len() + 3;
    let separator_matches = |offset, prefix| {
        payload.get(offset..offset + 2) == Some(&[prefix, psb::token::ENTITY_REF])
            && payload.get(offset + 2..offset + 2 + reference_bytes.len()) == Some(reference_bytes)
            && payload.get(offset + separator_len - 1) == Some(&0xe2)
    };
    if !separator_matches(prototype_end, 0xf1) {
        return Some(FeatureDimensionReferenceTable {
            declared_count,
            entity_ref,
            rows,
            offset: table,
        });
    }
    cursor = prototype_end + separator_len;

    let row_limit = index_from_u32(declared_count);
    while rows.len() < row_limit && cursor < end {
        let row_offset = cursor;
        let Ok(item_id) = next_nullable_segment_int(payload, &mut cursor) else {
            break;
        };
        let Ok(sense) = next_nullable_segment_int(payload, &mut cursor) else {
            break;
        };
        let Some(point) = segment_slots(payload, &mut cursor, 2) else {
            break;
        };
        let [first, second] = [point[0], point[1]];
        rows.push(FeatureDimensionReference {
            item_id,
            sense,
            point: [first, second],
            offset: row_offset,
        });
        if rows.len() == row_limit {
            break;
        }
        if !separator_matches(cursor, 0xf3) {
            break;
        }
        cursor += separator_len;
    }
    Some(FeatureDimensionReferenceTable {
        declared_count,
        entity_ref,
        rows,
        offset: table,
    })
}

fn dimension_value_scalar(
    payload: &[u8],
    cursor: usize,
    end: usize,
    dimension_type: u32,
    cache: &scalar::ScalarCache,
) -> (ScalarLane, usize) {
    match payload.get(cursor) {
        Some(0x00) if cursor + 3 <= end => (ScalarLane::Undefined, cursor + 3),
        Some(0x01) if cursor + 4 <= end => (ScalarLane::Undefined, cursor + 4),
        Some(0x0e) => (ScalarLane::Value(-0.5), cursor + 1),
        Some(0x12) if dimension_type == 0x0a => {
            (ScalarLane::Value(std::f64::consts::FRAC_PI_2), cursor + 1)
        }
        Some(0x18) => (ScalarLane::Value(0.0), cursor + 1),
        _ => decode_variable_scalar(payload, cursor, end, cache),
    }
}

fn labeled_dimension(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<FeatureDimension> {
    let type_label = find_bytes(payload, b"type\0", start, end)?;
    let (dimension_type, after_type) = segment_int(payload, type_label + b"type\0".len());
    let dimension_type = dimension_type?;
    let value_label = find_bytes(payload, b"value\0", after_type, end)?;
    let value_start = value_label + b"value\0".len();
    let (value, after_value) =
        dimension_value_scalar(payload, value_start, end, dimension_type, cache);
    let value_bytes = payload.get(value_start..after_value)?;
    let value_body = value_bytes.to_vec();
    let value = DimensionValue::decoded(value.value(), &value_body);
    let direction_label = find_bytes(payload, b"direct\0", after_value, end)?;
    let &direction_byte = payload.get(direction_label + b"direct\0".len())?;
    let auxiliary_label = find_bytes(payload, b"aux_value\0", direction_label, end)?;
    let auxiliary_start = auxiliary_label + b"aux_value\0".len();
    let (auxiliary_value, after_auxiliary) =
        decode_variable_scalar(payload, auxiliary_start, end, cache);
    let auxiliary_bytes = payload.get(auxiliary_start..after_auxiliary)?;
    let auxiliary_body = auxiliary_bytes.to_vec();
    let external_label = find_bytes(payload, b"ext_id\0", after_auxiliary, end)?;
    let (external_id, after_external) = segment_int(payload, external_label + b"ext_id\0".len());
    let external_id = external_id?;
    let references = dimension_reference_table(payload, after_external, end);
    Some(FeatureDimension {
        dimension_type,
        value,
        value_body,
        direction_byte,
        auxiliary_value: auxiliary_value.value(),
        auxiliary_body,
        external_id,
        references,
        offset: type_label,
    })
}

fn positional_dimension(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<FeatureDimension> {
    let (dimension_type, cursor) = segment_int(payload, start);
    let dimension_type = dimension_type?;
    let value_start = cursor;
    let (value, cursor) = dimension_value_scalar(payload, cursor, end, dimension_type, cache);
    let value_bytes = payload.get(value_start..cursor)?;
    let value_body = value_bytes.to_vec();
    let value = DimensionValue::decoded(value.value(), &value_body);
    let &direction_byte = payload.get(cursor).filter(|_| cursor < end)?;
    let auxiliary_start = cursor + 1;
    let (auxiliary_value, cursor) = if payload.get(auxiliary_start) == Some(&0x18) {
        (Some(0.0), auxiliary_start + 1)
    } else {
        let (value, next) = decode_variable_scalar(payload, auxiliary_start, end, cache);
        (value.value(), next)
    };
    let auxiliary_bytes = payload.get(auxiliary_start..cursor)?;
    let auxiliary_body = auxiliary_bytes.to_vec();
    let (external_id, _) = segment_int(payload, cursor);
    let external_id = external_id?;
    Some(FeatureDimension {
        dimension_type,
        value,
        value_body,
        direction_byte,
        auxiliary_value,
        auxiliary_body,
        external_id,
        references: None,
        offset: start,
    })
}

fn dimension_table(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<FeatureDimensionTable> {
    let table = find_bytes(payload, b"dimtab_ptr\0", start, end)?;
    let mut cursor = table + b"dimtab_ptr\0".len();
    while payload
        .get(cursor)
        .is_some_and(|byte| matches!(byte, 0xf1..=0xf3))
    {
        cursor += 1;
    }
    let (declared_count, entity_ref_info, cursor) = array_count_and_entity_ref(payload, cursor)?;
    let (entity_ref, reference_bytes) = match entity_ref_info {
        Some((value, bytes)) => (Some(value), Some(bytes)),
        None => (None, None),
    };
    let region_end = find_bytes(payload, b"\xe0\x00relat_ptr\0", cursor, end).unwrap_or(end);
    let first_end = if let Some(class) = reference_bytes {
        find_class_close(payload, cursor, region_end, 0xf3, class).unwrap_or(region_end)
    } else {
        region_end
    };
    let mut rows = Vec::new();
    if let Some(row) = labeled_dimension(payload, cursor, first_end, cache) {
        rows.push(row);
    }
    if let Some(class) = reference_bytes {
        let separator_len = class.len() + 2;
        if class_close_at(payload, first_end, 0xf3, class) {
            positional_dimension_rows(
                payload,
                first_end + separator_len,
                region_end,
                class,
                index_from_u32(declared_count),
                &mut rows,
                cache,
            );
        }
    }
    Some(FeatureDimensionTable {
        declared_count,
        entity_ref,
        rows,
        offset: table,
    })
}

fn positional_dimension_rows(
    payload: &[u8],
    mut cursor: usize,
    end: usize,
    class_bytes: &[u8],
    row_limit: usize,
    rows: &mut Vec<FeatureDimension>,
    cache: &scalar::ScalarCache,
) {
    let separator_len = class_bytes.len() + 2;
    while cursor < end && rows.len() < row_limit {
        let row_end = find_class_close(payload, cursor, end, 0xf3, class_bytes).unwrap_or(end);
        let Some(row) = positional_dimension(payload, cursor, row_end, cache) else {
            break;
        };
        rows.push(row);
        if rows.len() == row_limit || !class_close_at(payload, row_end, 0xf3, class_bytes) {
            break;
        }
        cursor = row_end + separator_len;
    }
}

fn positional_dimension_table(
    payload: &[u8],
    start: usize,
    end: usize,
    table_class: u32,
    cache: &scalar::ScalarCache,
) -> Option<FeatureDimensionTable> {
    let header = TableHeader::sole(payload, start, end, table_class)?;
    positional_dimensions(payload, header, end, cache)
}

fn positional_dimensions(
    payload: &[u8],
    header: TableHeader<'_>,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<FeatureDimensionTable> {
    let mut cursor = header.rows_start;
    if payload.get(cursor) != Some(&psb::token::ENTITY_REF) {
        return None;
    }
    let Ok((_, after_row_class)) = psb::reference_id(payload, cursor + 1) else {
        return None;
    };
    cursor = after_row_class;

    let mut rows = Vec::new();
    positional_dimension_rows(
        payload,
        cursor,
        end,
        header.class_bytes,
        index_from_u32(header.declared_count),
        &mut rows,
        cache,
    );
    Some(FeatureDimensionTable {
        declared_count: header.declared_count,
        entity_ref: Some(header.class),
        rows,
        offset: header.offset,
    })
}

fn self_described_positional_dimension_table(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<FeatureDimensionTable> {
    exactly_one(
        TableHeader::all(payload, start, end)
            .filter(|header| header.declared_count > 1)
            .filter_map(|header| positional_dimensions(payload, header, end, cache))
            .filter(|table| {
                usize::try_from(table.declared_count).ok() == Some(table.rows.len())
                    && table
                        .rows
                        .iter()
                        .all(|row| matches!(row.dimension_type, 0x01..=0x05 | 0x0a))
            }),
    )
}

fn feature_skamps(payload: &[u8], start: usize, end: usize) -> (Vec<FeatureSkamp>, Option<usize>) {
    let Some(table) = find_bytes(payload, b"skamp_ptr\0", start, end) else {
        return (Vec::new(), None);
    };
    let mut cursor = table + b"skamp_ptr\0".len();
    if payload
        .get(cursor)
        .is_some_and(|byte| matches!(byte, 0xf1 | 0xf3))
    {
        cursor += 1;
    } else if payload.get(cursor..cursor + 2) == Some(&[0xf4, 0x05]) {
        cursor += 2;
    }
    let Some((declared_count, Some((_, class_encoding)), mut cursor)) =
        array_count_and_entity_ref(payload, cursor)
    else {
        return (Vec::new(), None);
    };
    if payload.get(cursor..cursor + 2) != Some(&[psb::token::ARRAY_CLOSE, 0xe2]) {
        return (Vec::new(), None);
    }
    cursor += 2;
    let Some(prototype_end) = find_class_close(payload, cursor, end, 0xf3, class_encoding) else {
        return (Vec::new(), None);
    };
    let named_item = (|| {
        Some(FeatureSkampItem {
            entity_id: named_compact_int(payload, b"ent_id\0", cursor, prototype_end)?,
            sense: named_compact_int(payload, b"sense\0", cursor, prototype_end)?,
        })
    })();
    let Some(items_label) = find_bytes(payload, b"items\0", cursor, prototype_end) else {
        return (Vec::new(), None);
    };
    let Some((prototype_item_count, Some((_, item_class_encoding)), after_item_class)) =
        array_count_and_entity_ref(payload, items_label + b"items\0".len())
    else {
        return (Vec::new(), None);
    };
    let named_item_end = find_class_close(
        payload,
        after_item_class,
        prototype_end,
        0xf1,
        item_class_encoding,
    );
    let (named_item_end, named_item_close_len) = match named_item_end {
        Some(offset) => (offset, item_class_encoding.len() + 2),
        None if prototype_item_count == 1 && named_item.is_some() => {
            // Some named prototypes store the one named item directly in the
            // array body. The outer table trailer closes both the prototype
            // and its one-item schema; there is no inner item trailer.
            (prototype_end, 0)
        }
        None => return (Vec::new(), None),
    };
    let mut item_cursor = named_item_end + named_item_close_len;
    let mut prototype_items = Vec::new();
    if let Some(item) = named_item {
        prototype_items.push(item);
    }
    while prototype_items.len() < index_from_u32(prototype_item_count) {
        let (Some(entity_id), next) = segment_int(payload, item_cursor) else {
            return (Vec::new(), None);
        };
        item_cursor = next;
        let (Some(sense), next) = segment_int(payload, item_cursor) else {
            return (Vec::new(), None);
        };
        item_cursor = next;
        prototype_items.push(FeatureSkampItem { entity_id, sense });
    }
    if item_cursor != prototype_end {
        return (Vec::new(), None);
    }
    let Some(prototype) = (|| {
        Some(FeatureSkamp {
            id: named_compact_int(payload, b"id\0", cursor, prototype_end)?,
            kind: named_compact_int(payload, b"type\0", cursor, prototype_end)?,
            flags: named_compact_int(payload, b"flags\0", cursor, prototype_end)?,
            status: named_compact_int(payload, b"status\0", cursor, prototype_end)?,
            items: prototype_items,
            offset: cursor,
        })
    })() else {
        return (Vec::new(), None);
    };
    let mut rows = Vec::new();
    rows.push(prototype);
    cursor = prototype_end + class_encoding.len() + 2;
    let mut rows_end = cursor;
    'rows: while rows.len() < index_from_u32(declared_count) {
        let row_offset = cursor;
        let Some(id) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let Some(kind) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let Some(flags) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let Some(status) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let Some((item_count, Some(_), next)) = array_count_and_entity_ref(payload, cursor) else {
            break;
        };
        cursor = next;
        if payload.get(cursor..cursor + 2) != Some(&[psb::token::ARRAY_CLOSE, 0xe2]) {
            break;
        }
        cursor += 2;
        let mut items = Vec::new();
        while items.len() < index_from_u32(item_count) {
            if !items.is_empty() && payload.get(cursor) == Some(&0xe2) {
                cursor += 1;
            }
            if payload.get(cursor) == Some(&psb::token::ENTITY_REF) {
                let Ok((_, next)) = psb::reference_id(payload, cursor + 1) else {
                    break 'rows;
                };
                cursor = next;
            }
            let Some(entity_id) = next_solver_int(payload, &mut cursor) else {
                break 'rows;
            };
            let Some(sense) = next_solver_int(payload, &mut cursor) else {
                break 'rows;
            };
            items.push(FeatureSkampItem { entity_id, sense });
            if payload.get(cursor) == Some(&0xf1) {
                let Ok((_, next)) = psb::reference_id(payload, cursor + 2) else {
                    break 'rows;
                };
                cursor = next;
                if payload.get(cursor) != Some(&0xe2) {
                    break 'rows;
                }
                cursor += 1;
            }
        }
        if class_close_at(payload, cursor, 0xf3, class_encoding) {
            cursor += class_encoding.len() + 2;
        } else if payload.get(cursor) == Some(&0xe2) {
            cursor += 1;
        } else if payload.get(cursor) == Some(&0xe0) {
        } else {
            break;
        }
        rows.push(FeatureSkamp {
            id,
            kind,
            flags,
            status,
            items,
            offset: row_offset,
        });
        rows_end = cursor;
    }
    (rows, Some(rows_end))
}

fn named_array_header(
    payload: &[u8],
    label: &[u8],
    start: usize,
    end: usize,
) -> Option<(usize, u32, u32, usize)> {
    let label = find_bytes(payload, label, start, end)? + label.len();
    let array =
        (label..end).find(|offset| payload.get(*offset) == Some(&psb::token::ARRAY_OPEN))?;
    let (count, Some((class, _)), after_ref) = array_count_and_entity_ref(payload, array)? else {
        return None;
    };
    Some((array, count, class, after_ref))
}

fn named_array_class(payload: &[u8], label: &[u8], start: usize, end: usize) -> Option<u32> {
    named_array_header(payload, label, start, end).map(|(_, _, class, _)| class)
}

fn named_solver_table_header(
    payload: &[u8],
    label: &[u8],
    start: usize,
    end: usize,
) -> Option<FeatureSolverTableHeader> {
    let offset = find_bytes(payload, label, start, end)?;
    let mut cursor = offset + label.len();
    if payload
        .get(cursor)
        .is_some_and(|byte| matches!(byte, 0xf1 | 0xf3))
    {
        cursor += 1;
    } else if payload
        .get(cursor..cursor + 2)
        .is_some_and(|wrapper| matches!(wrapper, [0xf4, 0x04 | 0x05]))
    {
        cursor += 2;
    }
    let (declared_count, Some((entity_ref, _)), _) = array_count_and_entity_ref(payload, cursor)?
    else {
        return None;
    };
    Some(FeatureSolverTableHeader {
        declared_count,
        entity_ref,
        offset,
    })
}

fn positional_solver_table_header(
    payload: &[u8],
    start: usize,
    end: usize,
    table_class: u32,
) -> Option<FeatureSolverTableHeader> {
    let header = TableHeader::sole(payload, start, end, table_class)?;
    Some(FeatureSolverTableHeader {
        declared_count: header.declared_count,
        entity_ref: table_class,
        offset: header.offset,
    })
}

fn class_close_at(payload: &[u8], offset: usize, prefix: u8, class: &[u8]) -> bool {
    let Some(length) = class.len().checked_add(2) else {
        return false;
    };
    let Some(close) = offset.checked_add(length) else {
        return false;
    };
    payload.get(offset..close).is_some_and(|window| {
        window.first() == Some(&prefix)
            && window.get(1..length - 1) == Some(class)
            && window.last() == Some(&0xe2)
    })
}

fn find_class_close(
    payload: &[u8],
    start: usize,
    end: usize,
    prefix: u8,
    class: &[u8],
) -> Option<usize> {
    let length = class.len().checked_add(2)?;
    if length <= 64 {
        let mut stack = [0u8; 64];
        stack[0] = prefix;
        stack[1..=class.len()].copy_from_slice(class);
        stack[1 + class.len()] = 0xe2;
        return cadmpeg_core::bytes::find_in(payload, &stack[..length], start, end);
    }
    let mut needle = Vec::new();
    needle.push(prefix);
    needle.extend_from_slice(class);
    needle.push(0xe2);
    cadmpeg_core::bytes::find_in(payload, &needle, start, end)
}

fn consume_positional_separator(
    payload: &[u8],
    cursor: usize,
    end: usize,
    class_encoding: &[u8],
    class_prefixes: &[u8],
) -> Option<usize> {
    if payload.get(cursor) == Some(&0xe2) {
        return Some(cursor + 1);
    }
    let length = class_encoding.len() + 2;
    (cursor + length <= end
        && payload
            .get(cursor)
            .is_some_and(|prefix| class_prefixes.contains(prefix))
        && payload.get(cursor + 1..cursor + 1 + class_encoding.len()) == Some(class_encoding)
        && payload.get(cursor + length - 1) == Some(&0xe2))
    .then_some(cursor + length)
}

fn positional_feature_skamps(
    payload: &[u8],
    start: usize,
    end: usize,
    table_class: u32,
) -> (Vec<FeatureSkamp>, Option<usize>) {
    let Some((header, mut cursor)) = TableHeader::sole_positional(payload, start, end, table_class)
    else {
        return (Vec::new(), None);
    };
    let (count, table_class_encoding) = (header.declared_count, header.class_bytes);
    let mut rows = Vec::new();
    let mut item_classes = None::<(&[u8], &[u8])>;
    let mut rows_end = cursor;
    'rows: while rows.len() < index_from_u32(count) {
        let row_offset = cursor;
        let Some(id) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let Some(kind) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let Some(flags) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let Some(status) = next_solver_int(payload, &mut cursor) else {
            break;
        };
        let Some((item_count, after_item_row_class, item_table_class, item_row_class)) =
            positional_skamp_item_array(
                payload,
                cursor,
                end,
                table_class_encoding,
                item_classes.as_ref().map(|classes| classes.0),
                item_classes.as_ref().map(|classes| classes.1),
            )
        else {
            break;
        };
        let classes = item_classes.get_or_insert((item_table_class, item_row_class));
        cursor = after_item_row_class;
        let mut items = Vec::new();
        while items.len() < index_from_u32(item_count) {
            let Some(entity_id) = next_solver_int(payload, &mut cursor) else {
                break 'rows;
            };
            let Some(sense) = next_solver_int(payload, &mut cursor) else {
                break 'rows;
            };
            items.push(FeatureSkampItem { entity_id, sense });
            if items.len() < index_from_u32(item_count) {
                let Some(next) =
                    consume_positional_separator(payload, cursor, end, classes.0, &[0xf1])
                else {
                    break 'rows;
                };
                cursor = next;
            }
        }
        let row = FeatureSkamp {
            id,
            kind,
            flags,
            status,
            items,
            offset: row_offset,
        };
        if rows.len() + 1 < index_from_u32(count) {
            let Some(next) =
                consume_positional_separator(payload, cursor, end, table_class_encoding, &[0xf3])
            else {
                break;
            };
            cursor = next;
        }
        rows.push(row);
        rows_end = cursor;
    }
    (rows, Some(rows_end))
}

fn positional_skamp_item_array<'a>(
    payload: &'a [u8],
    start: usize,
    end: usize,
    outer_table_class: &[u8],
    expected_table_class: Option<&[u8]>,
    expected_row_class: Option<&[u8]>,
) -> Option<(u32, usize, &'a [u8], &'a [u8])> {
    let row_end = find_class_close(payload, start, end, 0xf3, outer_table_class).unwrap_or(end);
    let candidate = (start..row_end).find_map(|array| {
        positional_skamp_item_array_candidate(
            payload,
            array,
            row_end,
            expected_table_class,
            expected_row_class,
        )
    })?;
    let item_end =
        positional_skamp_item_array_body_end(payload, candidate.1, candidate.0, candidate.2, end)?;
    if payload.get(item_end) == Some(&psb::token::ARRAY_OPEN)
        && positional_skamp_item_array_candidate(
            payload,
            item_end,
            row_end,
            expected_table_class,
            expected_row_class,
        )
        .is_some_and(|second| {
            positional_skamp_item_array_body_end(payload, second.1, second.0, second.2, end)
                .is_some()
        })
    {
        return None;
    }
    positional_skamp_item_array_has_valid_boundary(
        payload,
        candidate.1,
        candidate.0,
        candidate.2,
        outer_table_class,
        end,
    )?;
    Some(candidate)
}

fn positional_skamp_item_array_candidate<'a>(
    payload: &'a [u8],
    array: usize,
    end: usize,
    expected_table_class: Option<&[u8]>,
    expected_row_class: Option<&[u8]>,
) -> Option<(u32, usize, &'a [u8], &'a [u8])> {
    let header = TableHeader::at(payload, array)?;
    let table_class = header.class_bytes;
    expected_table_class
        .is_none_or(|expected| expected == table_class)
        .then_some(())?;
    let row_class_start = header.rows_start;
    let (_, after_row_class) = psb::entity_ref(payload, row_class_start)?;
    (after_row_class <= end).then_some(())?;
    let row_class = payload.get(row_class_start..after_row_class)?;
    expected_row_class
        .is_none_or(|expected| expected == row_class)
        .then_some(())?;
    Some((
        header.declared_count,
        after_row_class,
        table_class,
        row_class,
    ))
}

fn positional_skamp_item_array_body_end(
    payload: &[u8],
    mut cursor: usize,
    item_count: u32,
    item_table_class: &[u8],
    end: usize,
) -> Option<usize> {
    let item_limit = index_from_u32(item_count);
    let mut items = 0;
    while items < item_limit {
        next_solver_int(payload, &mut cursor)?;
        next_solver_int(payload, &mut cursor)?;
        items += 1;
        if items < item_limit {
            cursor = consume_positional_separator(payload, cursor, end, item_table_class, &[0xf1])?;
        }
    }
    Some(cursor)
}

fn positional_skamp_item_array_has_valid_boundary(
    payload: &[u8],
    mut cursor: usize,
    item_count: u32,
    item_table_class: &[u8],
    outer_table_class: &[u8],
    end: usize,
) -> Option<()> {
    cursor =
        positional_skamp_item_array_body_end(payload, cursor, item_count, item_table_class, end)?;

    if cursor == end {
        return Some(());
    }
    if class_close_at(payload, cursor, 0xf3, outer_table_class) {
        return Some(());
    }
    if payload.get(cursor) == Some(&0xe2) {
        return Some(());
    }
    if positional_skamp_following_table_header(payload, cursor, end, item_table_class).is_some() {
        return Some(());
    }
    payload
        .get(cursor)
        .is_some_and(|byte| *byte == 0xe0)
        .then_some(())
        .or_else(|| {
            let Some([0xf4, 0x04 | 0x05]) = payload.get(cursor..cursor + 2) else {
                return None;
            };
            (payload.get(cursor + 2) == Some(&psb::token::ENTITY_REF)).then_some(())?;
            let (_, after_table_class) = psb::reference_id(payload, cursor + 3).ok()?;
            (after_table_class <= end).then_some(())?;
            if payload.get(after_table_class) == Some(&psb::token::ARRAY_OPEN) {
                let header = TableHeader::at(payload, after_table_class)?;
                (header.rows_start <= end).then_some(())
            } else {
                payload
                    .get(after_table_class)
                    .is_some_and(|byte| matches!(byte, 0xe0..=0xe3))
                    .then_some(())
            }
        })
}

fn positional_skamp_following_table_header(
    payload: &[u8],
    cursor: usize,
    end: usize,
    item_table_class: &[u8],
) -> Option<()> {
    let header = TableHeader::at(payload, cursor)?;
    (header.class_bytes != item_table_class && header.rows_start <= end).then_some(())?;
    let (_, after_row_class) = psb::reference_id(payload, header.rows_start + 1).ok()?;
    (after_row_class <= end).then_some(())
}

fn feature_relation_triples(
    payload: &[u8],
    start: usize,
    end: usize,
) -> (Vec<FeatureRelationTriple>, Option<usize>) {
    let Some(table) = find_bytes(payload, b"triples_ptr\0", start, end) else {
        return (Vec::new(), None);
    };
    let mut cursor = table + b"triples_ptr\0".len();
    if payload.get(cursor..cursor + 2) == Some(&[0xf4, 0x04]) {
        cursor += 2;
    }
    let Some((declared_count, Some(_), mut cursor)) = array_count_and_entity_ref(payload, cursor)
    else {
        return (Vec::new(), None);
    };
    if payload.get(cursor..cursor + 2) != Some(&[psb::token::ARRAY_CLOSE, 0xe2]) {
        return (Vec::new(), None);
    }
    cursor += 2;
    let Some(close) = find_bytes(payload, &[0xf1, psb::token::ENTITY_REF], cursor, end) else {
        return (Vec::new(), None);
    };
    let prototype = FeatureRelationTriple {
        relation_id: named_compact_int(payload, b"rel_id\0", cursor, close),
        equation_id: named_compact_int(payload, b"eqn_id\0", cursor, close),
        skamp_id: named_compact_int(payload, b"skamp_id\0", cursor, close),
        offset: cursor,
    };
    let Ok((_, next)) = psb::reference_id(payload, close + 2) else {
        return (Vec::new(), None);
    };
    cursor = next;
    if payload.get(cursor) != Some(&0xe2) {
        return (Vec::new(), None);
    }
    cursor += 1;
    let mut rows = Vec::new();
    rows.push(prototype);
    let mut rows_end = cursor;
    while rows.len() < index_from_u32(declared_count) {
        let row_offset = cursor;
        let relation_id = next_solver_int(payload, &mut cursor);
        let equation_id = next_solver_int(payload, &mut cursor);
        let skamp_id = next_solver_int(payload, &mut cursor);
        let terminal_named_boundary = rows.len() + 1 == index_from_u32(declared_count)
            && payload.get(cursor).is_some_and(|byte| *byte >= 0xe0);
        if payload.get(cursor) != Some(&0xe2) && !terminal_named_boundary {
            break;
        }
        if !terminal_named_boundary {
            cursor += 1;
        }
        rows.push(FeatureRelationTriple {
            relation_id,
            equation_id,
            skamp_id,
            offset: row_offset,
        });
        rows_end = cursor;
    }
    (rows, Some(rows_end))
}

fn positional_relation_triples(
    payload: &[u8],
    start: usize,
    end: usize,
    table_class: u32,
) -> (Vec<FeatureRelationTriple>, Option<usize>) {
    let Some((header, mut cursor)) = TableHeader::sole_positional(payload, start, end, table_class)
    else {
        return (Vec::new(), None);
    };
    let (count, class_encoding) = (header.declared_count, header.class_bytes);
    let mut rows = Vec::new();
    let mut rows_end = cursor;
    while rows.len() < index_from_u32(count) {
        let offset = cursor;
        let before_relation = cursor;
        let relation_id = next_solver_int(payload, &mut cursor);
        if cursor <= before_relation {
            break;
        }
        let before_equation = cursor;
        let equation_id = next_solver_int(payload, &mut cursor);
        if cursor <= before_equation {
            break;
        }
        let before_skamp = cursor;
        let skamp_id = next_solver_int(payload, &mut cursor);
        if cursor <= before_skamp {
            break;
        }
        let row = FeatureRelationTriple {
            relation_id,
            equation_id,
            skamp_id,
            offset,
        };
        if rows.len() + 1 < index_from_u32(count) {
            let Some(next) =
                consume_positional_separator(payload, cursor, end, class_encoding, &[0xf1])
            else {
                break;
            };
            cursor = next;
        }
        rows.push(row);
        rows_end = cursor;
    }
    (rows, Some(rows_end))
}

fn owned_relation_operand_vectors(
    bytes: &[u8],
    relation_type: u32,
) -> Option<[[Option<u32>; 4]; 3]> {
    if let Some(vectors) = relation_operand_vectors(bytes) {
        return Some(vectors);
    }
    if !matches!(relation_type, 9 | 21) {
        return None;
    }
    let vectors = relation_operand_vectors(bytes.strip_suffix(&[0xf5])?)?;
    let [a, b, c] = vectors;
    (a[0] == a[2]
        && a[1] == a[3]
        && a[0].is_some()
        && a[1].is_some()
        && b == [Some(0), Some(1), Some(1), Some(1)]
        && c == [Some(15), Some(16), Some(1), Some(15)])
    .then_some(vectors)
}

fn relation_operand_vectors(bytes: &[u8]) -> Option<[[Option<u32>; 4]; 3]> {
    let mut values = [None; 12];
    let mut filled = 0;
    let mut cursor = 0;
    while cursor < bytes.len() && filled < 12 {
        if let Some(expanded) = expand_compact_slot_code(bytes[cursor]) {
            let width = expanded.len();
            (filled + width <= 12).then_some(())?;
            values[filled..filled + width].copy_from_slice(expanded);
            filled += width;
            cursor += 1;
        } else {
            let value = next_solver_int(bytes, &mut cursor)?;
            values[filled] = Some(value);
            filled += 1;
        }
    }
    if cursor != bytes.len() || filled != 12 {
        return None;
    }
    Some([
        [values[0], values[1], values[2], values[3]],
        [values[4], values[5], values[6], values[7]],
        [values[8], values[9], values[10], values[11]],
    ])
}

fn relation_table(payload: &[u8], start: usize, end: usize) -> Option<FeatureRelationTable> {
    let table = find_bytes(payload, b"relat_ptr\0", start, end)?;
    let mut cursor = table + b"relat_ptr\0".len();
    if payload.get(cursor..cursor + 2) == Some(&[0xf4, 0x04]) {
        cursor += 2;
    }
    let (declared_count, entity_ref, mut cursor) = array_count_and_entity_ref(payload, cursor)?;
    let entity_ref = entity_ref.map(|(value, _)| value);
    if payload.get(cursor) == Some(&psb::token::ARRAY_CLOSE) {
        cursor += 1;
    }
    if payload.get(cursor) == Some(&0xe2) {
        cursor += 1;
    }
    let rows_end = [b"skamp_ptr\0".as_slice(), b"triples_ptr\0"]
        .into_iter()
        .filter_map(|label| find_bytes(payload, label, cursor, end))
        .min()
        .unwrap_or(end);
    let rows_start = (|| {
        let close = find_bytes(payload, &[0xf1, psb::token::ENTITY_REF], cursor, rows_end)?;
        let (_, after_ref) = psb::reference_id(payload, close + 2).ok()?;
        (payload.get(after_ref) == Some(&0xe2)).then_some(after_ref + 1)
    })();
    let (rows, read_end) = match rows_start {
        Some(rows_start) => {
            let (rows, stop) = positional_relation_rows(
                payload,
                rows_start,
                rows_end,
                RelationBodyRows::from_declared(declared_count),
            );
            (rows, Some(stop))
        }
        None => (Vec::new(), None),
    };
    Some(FeatureRelationTable {
        rows_end: read_end,
        declared_count,
        entity_ref,
        rows,
        skamps: SolverSubtable::from_parts(
            named_solver_table_header(payload, b"skamp_ptr\0", start, end),
            feature_skamps(payload, start, end),
        ),
        triples: SolverSubtable::from_parts(
            named_solver_table_header(payload, b"triples_ptr\0", start, end),
            feature_relation_triples(payload, start, end),
        ),
        offset: table,
    })
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum RelationBodyRows {
    InvalidZero,
    Count(u32),
}

impl RelationBodyRows {
    const STRUCTURAL_ENTRIES: u32 = 2;

    fn from_declared(declared_count: u32) -> Self {
        match declared_count {
            0 => Self::InvalidZero,
            1 | 2 => Self::Count(0),
            declared_count => Self::Count(declared_count - Self::STRUCTURAL_ENTRIES),
        }
    }

    fn get(self) -> Option<u32> {
        match self {
            Self::InvalidZero => None,
            Self::Count(count) => Some(count),
        }
    }
}

fn positional_relation_rows(
    payload: &[u8],
    mut cursor: usize,
    end: usize,
    row_count: RelationBodyRows,
) -> (Vec<FeatureRelation>, usize) {
    if cursor > end || end > payload.len() {
        return (Vec::new(), cursor);
    }
    let Some(row_count) = row_count.get() else {
        return (Vec::new(), cursor);
    };
    let mut rows = Vec::new();
    for _ in 0..row_count {
        let Some(row_end) = payload[cursor..end]
            .iter()
            .position(|byte| *byte == 0xe2)
            .map(|relative| relative + cursor)
        else {
            break;
        };
        let row = &payload[..row_end];
        let mut id_cursor = cursor;
        let Some(relation_id) = next_solver_int(row, &mut id_cursor) else {
            break;
        };
        let Some(used) = next_solver_int(row, &mut id_cursor) else {
            break;
        };
        let after_used = id_cursor;
        let mut suffixes = (after_used..row_end).filter_map(|start| {
            let mut at = start;
            let sign = next_nullable_solver_int(row, &mut at).ok()?;
            let dimension_id = next_nullable_solver_int(row, &mut at).ok()?;
            let relation_type = next_solver_int(row, &mut at)?;
            let sign = sign.map_or(-1, i64::from);
            (at == row_end).then_some((start, sign, dimension_id, relation_type))
        });
        let (Some((suffix_start, sign, dimension_id, relation_type)), None) =
            (suffixes.next(), suffixes.next())
        else {
            break;
        };
        let operands = payload[after_used..suffix_start].to_vec();
        let body = payload[cursor..row_end].to_vec();
        rows.push(FeatureRelation {
            relation_id,
            used,
            operand_vectors: owned_relation_operand_vectors(&operands, relation_type),
            operands,
            sign,
            dimension_id,
            relation_type,
            body,
            offset: cursor,
        });
        cursor = row_end + 1;
    }
    (rows, cursor)
}

fn positional_relation_table(
    payload: &[u8],
    start: usize,
    end: usize,
    table_class: u32,
) -> Option<FeatureRelationTable> {
    let header = TableHeader::sole(payload, start, end, table_class)?;
    let cursor = header.rows_start;
    let rows_start = (|| {
        let (_, prototype) = psb::entity_ref(payload, cursor)?;
        let prototype_end = find_class_close(payload, prototype, end, 0xf1, header.class_bytes)?;
        Some(prototype_end + header.class_bytes.len() + 2)
    })();
    let (rows, rows_end) = match rows_start {
        Some(rows_start) => {
            let (rows, stop) = positional_relation_rows(
                payload,
                rows_start,
                end,
                RelationBodyRows::from_declared(header.declared_count),
            );
            (rows, Some(stop))
        }
        None => (Vec::new(), None),
    };
    Some(FeatureRelationTable {
        rows_end,
        declared_count: header.declared_count,
        entity_ref: Some(table_class),
        rows,
        skamps: None,
        triples: None,
        offset: header.offset,
    })
}

fn saved_section_scalar(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> (Option<f64>, usize) {
    let Some(&prefix) = payload.get(offset).filter(|_| offset < end) else {
        return (None, offset);
    };
    if prefix == 0x18
        && payload
            .get(offset + 1)
            .is_some_and(|next| matches!(next, 0x18 | 0x81 | 0xe0 | 0xe3 | 0xf0 | 0xf1))
    {
        return (Some(0.0), offset + 1);
    }
    if matches!(prefix, 0x90 | 0xd7) && offset + 7 <= end {
        return (None, offset + 7);
    }
    if prefix == 0x41 && offset + 8 <= end {
        let mut raw = [0; 8];
        raw[0] = 0x3f;
        raw[1..].copy_from_slice(&payload[offset + 1..offset + 8]);
        // endian-exception: reconstructed-scalar
        return (Some(f64::from_be_bytes(raw)), offset + 8);
    }
    if matches!(prefix, 0x2d | 0x46) && offset + 8 <= end {
        let mut raw = [0; 8];
        raw[0] = if prefix == 0x2d { 0x40 } else { 0xc0 };
        raw[1..].copy_from_slice(&payload[offset + 1..offset + 8]);
        // endian-exception: reconstructed-scalar
        return (Some(f64::from_be_bytes(raw)), offset + 8);
    }
    if matches!(prefix, 0x74 | 0x75) && offset + 7 <= end {
        let mut raw = [0; 8];
        raw[0] = 0x3f;
        // wrapping-exception: DICT prefix remapping reconstructs the low IEEE byte modulo 256
        raw[1] = prefix.wrapping_sub(0x8b);
        raw[2..].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (Some(f64::from_be_bytes(raw)), offset + 7);
    }
    if prefix == 0x99 && offset + 7 <= end {
        let mut raw = [0; 8];
        raw[..2].copy_from_slice(&[0xc0, 0x0e]);
        raw[2..].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (Some(f64::from_be_bytes(raw)), offset + 7);
    }
    if prefix == 0xdd && offset + 7 <= end {
        let mut raw = [0; 8];
        raw[..2].copy_from_slice(&[0x40, 0x0c]);
        raw[2..].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (Some(f64::from_be_bytes(raw)), offset + 7);
    }
    let supplied_head = match prefix {
        0xb3 => Some([0xbf, 0xe0]),
        0xcb => Some([0xbf, 0xf8]),
        0xd6 => Some([0xc0, 0x04]),
        _ => None,
    };
    if let Some(head) = supplied_head.filter(|_| offset + 7 <= end) {
        let mut raw = [0; 8];
        raw[..2].copy_from_slice(&head);
        raw[2..].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (Some(f64::from_be_bytes(raw)), offset + 7);
    }
    if prefix == 0xd5 && offset + 7 <= end {
        let mut raw = [0; 8];
        raw[0] = 0xbf;
        raw[1..7].copy_from_slice(&payload[offset + 1..offset + 7]);
        // endian-exception: reconstructed-scalar
        return (Some(f64::from_be_bytes(raw)), offset + 7);
    }
    scalar::decode_in_lane(payload, offset, cache)
        .filter(|(_, next)| *next <= end)
        .map_or((None, offset + 1), |(value, next)| (Some(value), next))
}

fn saved_radius_scalar(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> (Option<f64>, usize) {
    if let Some((value, next)) =
        scalar::decode_positive_dict(payload, offset).filter(|&(_, next)| next <= end)
    {
        return (Some(value), next);
    }
    saved_section_scalar(payload, offset, end, cache)
}

const SAVED_LINE_GEN_INFO: u8 = 0x08;

fn saved_line_block(
    payload: &[u8],
    mut cursor: usize,
    segment_end: usize,
    cache: &scalar::ScalarCache,
) -> Vec<FeatureSavedEntity> {
    if payload.get(cursor) == Some(&0xf1) {
        cursor = payload[cursor..segment_end]
            .iter()
            .position(|byte| *byte == 0xe3)
            .map_or(segment_end, |relative| cursor + relative + 1);
    }
    let mut entities = Vec::new();
    while cursor < segment_end {
        if payload.get(cursor) == Some(&0xe3) {
            cursor += 1;
        }
        let point_label = b"\xe0\x00entity(point)\0";
        if payload.get(cursor..cursor + point_label.len()) == Some(point_label) {
            let Some(close) = find_bytes(
                payload,
                &[0xf1, psb::token::ENTITY_REF],
                cursor + point_label.len(),
                segment_end,
            ) else {
                break;
            };
            let Ok((_, after_reference)) = psb::reference_id(payload, close + 2) else {
                break;
            };
            if payload.get(after_reference) != Some(&0xe3) {
                break;
            }
            cursor = after_reference + 1;
            continue;
        }
        if payload.get(cursor) == Some(&psb::token::NAMED_RECORD)
            || payload.get(cursor..cursor + 2) == Some(&[0xf1, 0xe1])
        {
            break;
        }
        let record_offset = cursor;
        let mut references = Vec::new();
        let mut attributes = Vec::new();
        loop {
            if payload.get(cursor) == Some(&psb::token::ENTITY_REF) {
                let Ok((reference, next)) = psb::reference_id(payload, cursor + 1) else {
                    break;
                };
                references.push(reference);
                cursor = next;
            } else if payload
                .get(cursor..cursor + 2)
                .is_some_and(|bytes| matches!(bytes, [0xf0 | 0xf1, 0xf7]))
            {
                let Ok((reference, next)) = psb::reference_id(payload, cursor + 2) else {
                    break;
                };
                references.push(reference);
                cursor = next;
            } else if payload.get(cursor) == Some(&0xeb) {
                let Some(bytes) = payload.get(cursor + 1..cursor + 6) else {
                    break;
                };
                let mut attribute = [0; 5];
                attribute.copy_from_slice(bytes);
                attributes.push(attribute.into());
                cursor += 6;
            } else {
                break;
            }
        }
        let (Some(entity_id), next) = segment_int(payload, cursor) else {
            cursor += 1;
            continue;
        };
        if payload.get(next) != Some(&0xe2) {
            cursor += 1;
            continue;
        }
        cursor = next + 1;
        let mut values = [None; 8];
        let mut filled: usize = 0;
        while cursor < segment_end && filled < 6 {
            if payload.get(cursor) == Some(&0xe3)
                || payload.get(cursor) == Some(&psb::token::NAMED_RECORD)
            {
                break;
            }
            if let Some((value, copies, width)) = saved_repeat(payload, cursor, &values[..filled]) {
                values[filled..filled + copies].fill(value);
                filled += copies;
                cursor += width;
                continue;
            }
            if payload.get(cursor) == Some(&psb::token::ENTITY_REF) {
                let Ok((reference, next)) = psb::reference_id(payload, cursor + 1) else {
                    break;
                };
                references.push(reference);
                cursor = next;
                continue;
            }
            if payload
                .get(cursor..cursor + 2)
                .is_some_and(|bytes| matches!(bytes, [0xf0 | 0xf1, 0xf7]))
            {
                let Ok((reference, next)) = psb::reference_id(payload, cursor + 2) else {
                    break;
                };
                references.push(reference);
                cursor = next;
                continue;
            }
            if payload.get(cursor) == Some(&0xeb) {
                let Some(bytes) = payload.get(cursor + 1..cursor + 6) else {
                    break;
                };
                let mut attribute = [0; 5];
                attribute.copy_from_slice(bytes);
                attributes.push(attribute.into());
                cursor += 6;
                continue;
            }
            if payload.get(cursor) == Some(&0xe2)
                || (filled == 0 && payload.get(cursor) == Some(&SAVED_LINE_GEN_INFO))
            {
                cursor += 1;
                continue;
            }
            let (value, next) = saved_section_scalar(payload, cursor, segment_end, cache);
            if next <= cursor {
                break;
            }
            values[filled] = value;
            filled += 1;
            cursor = next;
        }
        loop {
            if payload
                .get(cursor)
                .is_some_and(|prefix| matches!(prefix, 0x0f | 0x18 | 0xe6))
            {
                cursor += 1;
                continue;
            }
            if payload
                .get(cursor)
                .is_some_and(|prefix| matches!(prefix, 0x82..=0x8f))
                && cursor + 6 <= segment_end
            {
                cursor += 6;
                continue;
            }
            let reference_start = match payload.get(cursor..cursor + 2) {
                Some([0xf0 | 0xf1, 0xf7]) => Some(cursor + 2),
                _ if payload.get(cursor) == Some(&psb::token::ENTITY_REF) => Some(cursor + 1),
                _ => None,
            };
            let Some(reference_start) = reference_start else {
                break;
            };
            let Ok((reference, next)) = psb::reference_id(payload, reference_start) else {
                break;
            };
            references.push(reference);
            cursor = next;
        }
        let row_separator = payload.get(cursor) == Some(&0xe3);
        let named_boundary = payload.get(cursor) == Some(&psb::token::NAMED_RECORD);
        let section_boundary = cursor == segment_end;
        if !row_separator && !named_boundary && !section_boundary {
            cursor = record_offset + 1;
            continue;
        }
        let record_end = cursor;
        if row_separator {
            cursor += 1;
        }
        let body = payload[record_offset..record_end].to_vec();
        entities.push(FeatureSavedEntity::Line(FeatureSavedLine {
            entity_id,
            references,
            attributes,
            endpoints: [
                [values[0], values[1], values[2]],
                [values[3], values[4], values[5]],
            ],
            body,
            offset: record_offset,
        }));
    }
    entities
}

fn saved_line_entities(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Vec<FeatureSavedEntity> {
    let label = b"\xe0\x00entity(line)\0";
    let mut entities = Vec::new();
    let mut search = start;
    while let Some(label_offset) = find_bytes(payload, label, search, end) {
        let body_start = label_offset + label.len();
        let body_end = [
            b"\xe0\x00entity(arc)\0".as_slice(),
            b"\xe0\x00entity(circle)\0".as_slice(),
            b"\xe0\x00entity(dummy_ent)\0".as_slice(),
        ]
        .into_iter()
        .filter_map(|next_label| find_bytes(payload, next_label, body_start, end))
        .min()
        .unwrap_or(end);
        let mut replay_start = body_start;
        if let Some((line, next)) = named_saved_line(payload, body_start, body_end, cache) {
            entities.push(FeatureSavedEntity::Line(line));
            replay_start = next;
        }
        let block = saved_line_block(payload, replay_start, body_end, cache);
        entities.extend(block);
        search = body_end;
    }
    entities
}

fn named_saved_line(
    payload: &[u8],
    body_start: usize,
    body_end: usize,
    cache: &scalar::ScalarCache,
) -> Option<(FeatureSavedLine, usize)> {
    let named_end =
        find_bytes(payload, b"\xe0\x00entity(", body_start, body_end).unwrap_or(body_end);
    let (second, after_second) = saved_named_scalars_span::<3>(
        payload,
        b"end2",
        (body_start, named_end),
        cache,
        saved_section_scalar,
    )?;
    let close = find_bytes(
        payload,
        &[0xf1, psb::token::ENTITY_REF],
        after_second,
        named_end,
    )?;
    let entity_id = saved_entity_id(payload, body_start, close)?;
    let first = saved_named_scalars::<3>(payload, b"end1", body_start, close, cache)?;
    let (reference, next) = psb::reference_id(payload, close + 2).ok()?;
    if next >= named_end || payload.get(next) != Some(&0xe3) {
        return None;
    }
    let line = FeatureSavedLine {
        entity_id,
        references: vec![reference],
        attributes: Vec::new(),
        endpoints: [first, second],
        body: payload.get(body_start..next)?.to_vec(),
        offset: body_start,
    };
    Some((line, next + 1))
}

type SavedScalarReader = fn(&[u8], usize, usize, &scalar::ScalarCache) -> (Option<f64>, usize);

fn saved_named_scalars<const N: usize>(
    payload: &[u8],
    field: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Option<[Option<f64>; N]> {
    saved_named_scalars_span(payload, field, (start, end), cache, saved_section_scalar)
        .map(|(values, _)| values)
}

fn saved_endpoints_and_parameters(
    payload: &[u8],
    body_start: usize,
    body_end: usize,
    cache: &scalar::ScalarCache,
) -> ([[Option<f64>; 3]; 2], [Option<f64>; 2]) {
    let first = saved_named_scalars::<3>(payload, b"end1", body_start, body_end, cache)
        .unwrap_or([None; 3]);
    let second = saved_named_scalars::<3>(payload, b"end2", body_start, body_end, cache)
        .unwrap_or([None; 3]);
    let start_parameter =
        saved_named_scalars::<1>(payload, b"t0", body_start, body_end, cache).unwrap_or([None])[0];
    let end_parameter =
        saved_named_scalars::<1>(payload, b"t1", body_start, body_end, cache).unwrap_or([None])[0];
    ([first, second], [start_parameter, end_parameter])
}

fn saved_named_scalars_span<const N: usize>(
    payload: &[u8],
    field: &[u8],
    (start, end): (usize, usize),
    cache: &scalar::ScalarCache,
    read: SavedScalarReader,
) -> Option<([Option<f64>; N], usize)> {
    let window = payload.get(start..end)?;
    let label_start = (0..window.len()).find(|&offset| {
        window.get(offset..offset + 2) == Some(&[0xe0, 0x02])
            && window.get(offset + 2..offset + 2 + field.len()) == Some(field)
            && window.get(offset + 2 + field.len()) == Some(&0)
    })?;
    let mut cursor = start + label_start + field.len() + 3;
    while payload
        .get(cursor)
        .is_some_and(|byte| matches!(byte, 0xf1..=0xf3))
    {
        cursor += 1;
    }
    if payload.get(cursor) == Some(&psb::token::ARRAY_OPEN) {
        let (count, next) = psb::compact_int(payload, cursor + 1)?;
        (usize::try_from(count).ok()? == N).then_some(())?;
        cursor = next;
    }
    let mut values = [None; N];
    let mut filled = 0;
    while filled < N {
        if let Some((value, copies, width)) =
            saved_repeat(payload, cursor, &values[..filled]).filter(|_| N == 3)
        {
            values.get_mut(filled..filled + copies)?.fill(value);
            filled += copies;
            cursor += width;
            continue;
        }
        let (decoded, next) = read(payload, cursor, end, cache);
        (next > cursor).then_some(())?;
        values[filled] = decoded;
        filled += 1;
        cursor = next;
    }
    Some((values, cursor))
}

/// One saved-section coordinate repeat step: the value it fills, the slots it
/// fills, and the bytes it consumes.
///
/// `e4` and `e5` copy the last `filled` slot once and twice. A standalone `18`
/// before them is one zero slot.
fn saved_repeat(
    payload: &[u8],
    cursor: usize,
    filled: &[Option<f64>],
) -> Option<(Option<f64>, usize, usize)> {
    let copies = |byte: u8| match byte {
        0xe4 | 0xe5 => {
            psb::repeat_run(std::slice::from_ref(&byte), 0, |_, _| None).map(|(count, _)| count)
        }
        _ => None,
    };
    if let Some(&previous) = filled.last() {
        if let Some(count) = payload.get(cursor).copied().and_then(copies) {
            return Some((previous, count, 1));
        }
    }
    match payload.get(cursor..cursor + 2)? {
        [0x18, next] if copies(*next).is_some() => Some((Some(0.0), 1, 1)),
        _ => None,
    }
}

fn saved_entity_id(payload: &[u8], start: usize, end: usize) -> Option<u32> {
    named_compact_int(payload, b"\xe0\x01id\0", start, end)
}

fn saved_arc_scalar(
    payload: &[u8],
    offset: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> (Option<f64>, usize) {
    if payload.get(offset) == Some(&0x18)
        && payload.get(offset + 1).is_some_and(|next| {
            matches!(
                next,
                0x28 | 0x5e | 0x60 | 0x64 | 0x9b
                    ..=0xa0 | 0xad | 0xcc | 0xd0 | 0xd2 | 0xd5 | 0xde | 0xdf
            )
        })
    {
        return (Some(0.0), offset + 1);
    }
    if payload.get(offset) == Some(&0x28) && offset + 8 <= end {
        let mut raw = [0; 8];
        raw[0] = 0x3f;
        raw[1..].copy_from_slice(&payload[offset + 1..offset + 8]);
        // endian-exception: reconstructed-scalar
        return (Some(f64::from_be_bytes(raw)), offset + 8);
    }
    let arc_dict = match payload.get(offset).copied() {
        Some(0x9b) => Some([0x40, 0x10]),
        Some(0x9c) => Some([0x40, 0x11]),
        Some(0x9d) => Some([0x40, 0x12]),
        Some(0x9e) => Some([0x40, 0x13]),
        Some(0x9f) => Some([0x40, 0x14]),
        Some(0xa0) => Some([0x40, 0x15]),
        Some(0x5e) => Some([0x3f, 0xd3]),
        Some(0x60) => Some([0x3f, 0xd5]),
        Some(0x64) => Some([0x3f, 0xd9]),
        Some(0xad) => Some([0x3f, 0xd9]),
        Some(0xcc) => Some([0xbf, 0xf9]),
        Some(0xd0) => Some([0xbf, 0xfe]),
        Some(0xd2) => Some([0xc0, 0x00]),
        Some(0xd5) => Some([0xc0, 0x03]),
        Some(0xde) => Some([0xc0, 0x10]),
        Some(0xdf) => Some([0xc0, 0x11]),
        _ => None,
    };
    if let (Some(head), Some(tail)) = (arc_dict, payload.get(offset + 1..offset + 7)) {
        let mut raw = [0; 8];
        raw[..2].copy_from_slice(&head);
        raw[2..].copy_from_slice(tail);
        // endian-exception: reconstructed-scalar
        return (Some(f64::from_be_bytes(raw)), offset + 7);
    }
    let decoded = saved_section_scalar(payload, offset, end, cache);
    if decoded.1 > offset + 1 || decoded.0.is_some() {
        return decoded;
    }
    if payload
        .get(offset)
        .is_some_and(|prefix| matches!(prefix, 0x80..=0xdf))
        && offset + 7 <= end
    {
        return (None, offset + 7);
    }
    decoded
}

fn saved_generated_scalar_start(payload: &[u8], start: usize, end: usize) -> Option<usize> {
    let payload = payload.get(..end)?;
    match payload.get(start)? {
        0xe2 => start.checked_add(1),
        0xf7 => {
            let (_, after_reference) = psb::reference_id(payload, start.checked_add(1)?).ok()?;
            (payload.get(after_reference) == Some(&0xe2)).then_some(after_reference.checked_add(1)?)
        }
        _ => None,
    }
}

fn saved_positional_generated_entities(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
    order_table: Option<&FeatureOrderTable>,
    segments: Option<&FeatureSegmentTable>,
) -> Vec<FeatureSavedEntity> {
    const HEADER_WINDOW: usize = 24;
    let (Some(order_table), Some(segments)) = (order_table, segments) else {
        return Vec::new();
    };
    let mut generated_segments = BTreeMap::new();
    for row in &order_table.rows {
        if order_table.internal_id(row.external_id) != Some(row.internal_id)
            || order_table.external_id(row.internal_id) != Some(row.external_id)
        {
            continue;
        }
        let Some(segment) = segments.unique_segment(row.external_id) else {
            continue;
        };
        generated_segments.insert(row.internal_id, segment);
    }
    let mut starts = Vec::new();
    for separator in start..end {
        if payload.get(separator) != Some(&0xe3) {
            continue;
        }
        let row_start = separator + 1;
        let (Some(entity_id), after_id) = segment_int(payload, row_start) else {
            continue;
        };
        if !generated_segments.contains_key(&entity_id) {
            continue;
        }
        let Some(header_end) = after_id
            .checked_add(HEADER_WINDOW)
            .map(|window_end| window_end.min(end))
        else {
            continue;
        };
        if after_id > header_end {
            continue;
        }
        if payload[after_id..header_end].contains(&0xe2) {
            starts.push(row_start);
        }
    }
    starts.sort_unstable_by(Ord::cmp);
    starts.dedup();

    let mut entities = Vec::new();
    for (index, row_start) in starts.iter().copied().enumerate() {
        let row_end = starts
            .get(index + 1)
            .and_then(|next| next.checked_sub(1))
            .unwrap_or(end);
        let (Some(entity_id), after_id) = segment_int(payload, row_start) else {
            continue;
        };
        let segment = generated_segments[&entity_id];
        let value_count = match segment.kind {
            FeatureSegmentKind::Line(_) => 6,
            FeatureSegmentKind::Arc(_) => 12,
            FeatureSegmentKind::Point(_) => continue,
        };
        if after_id > row_end {
            continue;
        }
        let Some(mut cursor) = saved_generated_scalar_start(payload, after_id, row_end) else {
            continue;
        };
        let mut values = [None; 14];
        let mut filled: usize = 0;
        while cursor < row_end && filled < value_count {
            if payload.get(cursor) == Some(&0xe3) {
                break;
            }
            if let Some((value, copies, width)) = saved_repeat(payload, cursor, &values[..filled]) {
                values[filled..filled + copies].fill(value);
                filled += copies;
                cursor += width;
                continue;
            }
            if payload.get(cursor) == Some(&psb::token::ENTITY_REF) {
                let Ok((_, next)) = psb::reference_id(payload, cursor + 1) else {
                    break;
                };
                cursor = next;
                continue;
            }
            if payload
                .get(cursor..cursor + 2)
                .is_some_and(|bytes| matches!(bytes, [0xf0 | 0xf1, 0xf7]))
            {
                let Ok((_, next)) = psb::reference_id(payload, cursor + 2) else {
                    break;
                };
                cursor = next;
                continue;
            }
            if payload.get(cursor) == Some(&0xeb) {
                cursor += 6;
                continue;
            }
            if matches!(payload.get(cursor), Some(0xf6)) {
                cursor += 1;
                continue;
            }
            let (value, next) = saved_arc_scalar(payload, cursor, row_end, cache);
            if next <= cursor {
                break;
            }
            values[filled] = value;
            filled += 1;
            cursor = next;
        }
        if filled != value_count
            && (!matches!(segment.kind, FeatureSegmentKind::Arc(_))
                || filled > value_count
                || (cursor != row_end && payload.get(cursor) != Some(&0xe3)))
        {
            continue;
        }
        match segment.kind {
            FeatureSegmentKind::Line(_) => {
                let endpoints = [
                    [values[0], values[1], values[2]],
                    [values[3], values[4], values[5]],
                ];
                let orientation_matches = match (
                    segment.vertical_horizontal,
                    endpoints[0][0],
                    endpoints[0][1],
                    endpoints[1][0],
                    endpoints[1][1],
                ) {
                    (Some(0), Some(first), _, Some(second), _) => {
                        let scale = first.abs().max(second.abs()).max(1.0);
                        (first - second).abs() <= EPS_PARAMETER_AGREEMENT * scale
                    }
                    (Some(1), _, Some(first), _, Some(second)) => {
                        let scale = first.abs().max(second.abs()).max(1.0);
                        (first - second).abs() <= EPS_PARAMETER_AGREEMENT * scale
                    }
                    _ => false,
                };
                if orientation_matches {
                    let body_end = saved_positional_body_end(payload, row_end);
                    let body = payload[row_start..body_end].to_vec();
                    entities.push(FeatureSavedEntity::Line(FeatureSavedLine {
                        entity_id,
                        references: Vec::new(),
                        attributes: Vec::new(),
                        endpoints,
                        body,
                        offset: row_start,
                    }));
                }
            }
            FeatureSegmentKind::Arc(_) => {
                let body_end = saved_positional_body_end(payload, row_end);
                let body = payload[row_start..body_end].to_vec();
                entities.push(FeatureSavedEntity::Arc(FeatureSavedArc {
                    entity_id,
                    center: [values[0], values[1], values[2]],
                    radius: values[3],
                    endpoints: [
                        [values[4], values[5], values[6]],
                        [values[7], values[8], values[9]],
                    ],
                    parameters: [values[10], values[11]],
                    body,
                    offset: row_start,
                }));
            }
            FeatureSegmentKind::Point(_) => {}
        }
    }
    entities
}

fn saved_positional_body_end(payload: &[u8], row_end: usize) -> usize {
    row_end
        .checked_sub(1)
        .filter(|&before| payload.get(before) == Some(&0xe3))
        .unwrap_or(row_end)
}

fn saved_circular_entities(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
    order_table: Option<&FeatureOrderTable>,
    segments: Option<&FeatureSegmentTable>,
) -> Vec<FeatureSavedEntity> {
    let mut entities = Vec::new();
    for (kind, label) in [
        ("arc", b"\xe0\x00entity(arc)\0".as_slice()),
        ("circle", b"\xe0\x00entity(circle)\0".as_slice()),
    ] {
        let mut search = start;
        while let Some(entity_offset) = find_bytes(payload, label, search, end) {
            let body_start = entity_offset + label.len();
            let body_end = find_bytes(payload, b"\xe0\x00entity(", body_start, end).unwrap_or(end);
            let Some(entity_id) = saved_entity_id(payload, body_start, body_end) else {
                search = body_end;
                continue;
            };
            let center = saved_named_scalars::<3>(payload, b"center", body_start, body_end, cache)
                .unwrap_or([None; 3]);
            let radius = saved_named_scalars_span::<1>(
                payload,
                b"radius",
                (body_start, body_end),
                cache,
                saved_radius_scalar,
            )
            .map_or([None], |(values, _)| values)[0];
            if kind == "arc" {
                let positional = saved_positional_generated_entities(
                    payload,
                    body_start,
                    body_end,
                    cache,
                    order_table,
                    segments,
                );
                let named_body_end = positional
                    .iter()
                    .map(saved_entity_offset)
                    .min()
                    .map_or(body_end, |row_start| {
                        saved_positional_body_end(payload, row_start)
                    });
                let (endpoints, parameters) =
                    saved_endpoints_and_parameters(payload, body_start, body_end, cache);
                let body = payload[body_start..named_body_end].to_vec();
                entities.push(FeatureSavedEntity::Arc(FeatureSavedArc {
                    entity_id,
                    center,
                    radius,
                    endpoints,
                    parameters,
                    body,
                    offset: entity_offset,
                }));
                entities.extend(positional);
            } else {
                let body = payload[body_start..body_end].to_vec();
                entities.push(FeatureSavedEntity::Circle(FeatureSavedCircle {
                    entity_id,
                    center,
                    radius,
                    body,
                    offset: entity_offset,
                }));
            }
            search = body_end;
        }
    }
    entities
}

fn saved_conic_entities(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Vec<FeatureSavedEntity> {
    let label = b"\xe0\x00entity(conic)\0";
    let local_system_label = b"\xe0\x02local_sys\0";
    let mut entities = Vec::new();
    let mut search = start;
    while let Some(entity_offset) = find_bytes(payload, label, search, end) {
        let body_start = entity_offset + label.len();
        let body_end = find_bytes(payload, b"\xe0\x00entity(", body_start, end).unwrap_or(end);
        let Some(entity_id) = saved_entity_id(payload, body_start, body_end) else {
            search = body_end;
            continue;
        };
        if named_compact_int(payload, b"\xe0\x01type\0", body_start, body_end) != Some(58) {
            search = body_end;
            continue;
        }
        let (endpoints, parameters) =
            saved_endpoints_and_parameters(payload, body_start, body_end, cache);
        let [first, second] = endpoints;
        let [start_parameter, end_parameter] = parameters;
        let first_coefficient =
            saved_named_scalars::<1>(payload, b"c1", body_start, body_end, cache).unwrap_or([None])
                [0];
        let second_coefficient =
            saved_named_scalars::<1>(payload, b"c2", body_start, body_end, cache).unwrap_or([None])
                [0];
        let local_system =
            find_bytes(payload, local_system_label, body_start, body_end).and_then(|offset| {
                let frame_start = offset + local_system_label.len();
                scalar::decode_saved_conic_local_system_prefix(
                    &payload[frame_start..body_end],
                    cache,
                )
                .map(|(frame, _)| frame)
            });
        let body = payload[body_start..body_end].to_vec();
        entities.push(FeatureSavedEntity::Conic(FeatureSavedConic {
            entity_id,
            endpoints: [first, second],
            parameters: [start_parameter, end_parameter],
            coefficients: [first_coefficient, second_coefficient],
            local_system,
            body,
            offset: entity_offset,
        }));
        search = body_end;
    }
    entities
}

fn saved_dummy_entities(payload: &[u8], start: usize, end: usize) -> Vec<FeatureSavedEntity> {
    let label = b"\xe0\x00entity(dummy_ent)\0";
    let mut entities = Vec::new();
    let mut search = start;
    while let Some(entity_offset) = find_bytes(payload, label, search, end) {
        let body_start = entity_offset + label.len();
        let body_end = find_bytes(payload, b"\xe0\x00entity(", body_start, end).unwrap_or(end);
        let body = payload[body_start..body_end].to_vec();
        entities.push(FeatureSavedEntity::Dummy(FeatureSavedDummy {
            entity_id: saved_entity_id(payload, body_start, body_end),
            body,
            offset: entity_offset,
        }));
        search = body_end;
    }
    entities
}

fn admitted_interpolation_point_count(declared: u32, remaining: usize) -> Option<usize> {
    let declared = usize::try_from(declared).ok()?;
    (declared.checked_mul(3)? <= remaining).then_some(declared)
}

fn saved_spline_entities(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
) -> Result<Vec<FeatureSavedEntity>, CodecError> {
    const LABEL: &[u8] = b"\xe0\x00save_entity_ptr(spline)\0";
    const POINTS_LABEL: &[u8] = b"\xe0\x02i_pnts\0";
    const POINTS: &[u8] = b"\xe0\x02i_pnts\0\xf9";
    const TANGENTS_LABEL: &[u8] = b"\xe0\x02end_tangts\0";
    const TANGENTS: &[u8] = b"\xe0\x02end_tangts\0\xf9\x02\x03";
    let mut entities = Vec::new();
    let mut search = start;
    while let Some(entity_offset) = find_bytes(payload, LABEL, search, end) {
        let body_start = entity_offset + LABEL.len();
        let body_end = find_bytes(payload, LABEL, body_start, end).unwrap_or(end);
        let points_label = find_bytes(payload, POINTS, body_start, body_end);
        let entity_id_end = points_label.unwrap_or(body_end);
        let mut declared_point_count = None;
        let mut point_count = None;
        let mut points = Vec::new();
        let mut interpolation_body_range = None;
        let mut fields_start = body_start;
        if let Some(points_label) = points_label {
            let value_start = points_label + POINTS_LABEL.len();
            let extents_start = points_label + POINTS.len();
            let extents = psb::compact_int(payload, extents_start)
                .and_then(|(declared, next)| Some((declared, psb::compact_int(payload, next)?)));
            if let Some((declared, (3, mut cursor))) = extents {
                declared_point_count = Some(declared);
                interpolation_body_range = Some((value_start, cursor));
                point_count = payload.get(cursor..body_end).and_then(|remaining| {
                    admitted_interpolation_point_count(declared, remaining.len())
                });
                if let Some(point_count) = point_count {
                    for _ in 0..point_count {
                        let mut point = [0.0; 3];
                        let mut next_cursor = cursor;
                        let mut complete = true;
                        for coordinate in &mut point {
                            let Some((value, next)) =
                                scalar::decode_in_lane(payload, next_cursor, cache)
                                    .filter(|(_, next)| *next <= body_end)
                            else {
                                complete = false;
                                break;
                            };
                            *coordinate = value;
                            next_cursor = next;
                        }
                        if !complete {
                            break;
                        }
                        points.push(point);
                        cursor = next_cursor;
                    }
                    fields_start = cursor;
                    interpolation_body_range = Some((value_start, cursor));
                }
            }
        }
        let interpolation_points_body = match interpolation_body_range {
            Some((body_start, body_end)) => payload[body_start..body_end].to_vec(),
            None => Vec::new(),
        };
        let endpoint_tangents =
            find_bytes(payload, TANGENTS, fields_start, body_end).and_then(|label| {
                let value_start = label + TANGENTS_LABEL.len();
                let mut at = label + TANGENTS.len();
                let mut tangents = [[0.0; 3]; 2];
                for tangent in &mut tangents {
                    for coordinate in tangent {
                        let (value, next) = scalar::decode_in_lane(payload, at, cache)?;
                        (next <= body_end).then_some(())?;
                        *coordinate = value;
                        at = next;
                    }
                }
                Some((tangents, value_start, at))
            });
        let endpoint_tangents = endpoint_tangents
            .map(|(value, body_start, body_end)| -> Result<_, CodecError> {
                Ok(DecodedField {
                    value,
                    body: payload[body_start..body_end].to_vec(),
                })
            })
            .transpose()?;
        let parameters = match point_count {
            Some(point_count) => {
                saved_spline_parameters(payload, fields_start, body_end, point_count, cache)
            }
            None => None,
        };
        entities.push(FeatureSavedEntity::Spline(FeatureSavedSpline {
            entity_id: saved_entity_id(payload, body_start, entity_id_end),
            declared_point_count,
            interpolation_points: points,
            interpolation_points_body,
            endpoint_tangents,
            parameters,
            offset: entity_offset,
        }));
        search = body_start;
    }
    Ok(entities)
}

fn saved_spline_parameters(
    payload: &[u8],
    start: usize,
    end: usize,
    point_count: usize,
    cache: &scalar::ScalarCache,
) -> Option<DecodedField<Vec<f64>>> {
    const PARAMETERS_LABEL: &[u8] = b"\xe0\x02params\0";
    const PARAMETERS: &[u8] = b"\xe0\x02params\0\xf8";
    let label = find_bytes(payload, PARAMETERS, start, end)?;
    let value_start = label + PARAMETERS_LABEL.len();
    let count_at = label + PARAMETERS.len();
    let (count, mut cursor) = psb::compact_int(payload, count_at)?;
    if usize::try_from(count).ok() != Some(point_count) {
        return None;
    }
    let mut values = Vec::new();
    for _ in 0..count {
        let (value, next) = saved_spline_parameter(payload, cursor, cache)?;
        if next > end {
            return None;
        }
        values.push(value);
        cursor = next;
    }
    Some(DecodedField {
        value: values,
        body: payload[value_start..cursor].to_vec(),
    })
}

fn saved_spline_parameter(
    payload: &[u8],
    offset: usize,
    cache: &scalar::ScalarCache,
) -> Option<(f64, usize)> {
    let prefix = *payload.get(offset)?;
    if prefix == 0x18
        && payload
            .get(offset + 1)
            .is_some_and(|next| matches!(next, 0x2d | 0x6d | 0x85 | 0x93 | 0x9e))
    {
        return Some((0.0, offset + 1));
    }
    if matches!(prefix, 0x6d | 0x85 | 0x93 | 0x9e) {
        // wrapping-exception: DICT prefix remapping reconstructs the low IEEE byte modulo 256
        let second = prefix.wrapping_sub(0x8b);
        return scalar::ieee7_with_prefix(
            payload,
            offset,
            if second >= 0x80 { 0x3f } else { 0x40 },
            second,
        );
    }
    if prefix == 0x2d {
        return scalar::ieee8(payload, offset, 0x40);
    }
    scalar::decode_in_lane(payload, offset, cache)
}

pub(crate) fn saved_entity_offset(entity: &FeatureSavedEntity) -> usize {
    match entity {
        FeatureSavedEntity::Line(entity) => entity.offset,
        FeatureSavedEntity::Arc(entity) => entity.offset,
        FeatureSavedEntity::Circle(entity) => entity.offset,
        FeatureSavedEntity::Conic(entity) => entity.offset,
        FeatureSavedEntity::Spline(entity) => entity.offset,
        FeatureSavedEntity::Dummy(entity) => entity.offset,
    }
}

fn saved_section(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
    order_table: Option<&FeatureOrderTable>,
    segments: Option<&FeatureSegmentTable>,
) -> Result<Option<FeatureSavedSection>, CodecError> {
    let Some(table) = find_bytes(payload, b"\xe0\x00p_saved_result\0", start, end) else {
        return Ok(None);
    };
    let table_end = find_bytes(payload, b"\xe0\x02local_sys\0", table, end)
        .or_else(|| find_bytes(payload, b"\xe0\x00rigid_data\0", table, end))
        .unwrap_or(end);
    let mut entities = saved_line_entities(payload, table, table_end, cache);
    let circular = saved_circular_entities(payload, table, table_end, cache, order_table, segments);
    entities.extend(circular);
    let conic = saved_conic_entities(payload, table, end, cache);
    entities.extend(conic);
    let dummy = saved_dummy_entities(payload, table, table_end);
    entities.extend(dummy);
    let spline = saved_spline_entities(payload, start, end, cache)?;
    entities.extend(spline);
    entities.as_mut_slice().sort_by_key(saved_entity_offset);
    Ok(Some(FeatureSavedSection {
        entities,
        offset: table,
    }))
}

fn positional_saved_section(
    payload: &[u8],
    start: usize,
    end: usize,
    cache: &scalar::ScalarCache,
    order_table: Option<&FeatureOrderTable>,
    segments: Option<&FeatureSegmentTable>,
) -> Option<FeatureSavedSection> {
    let mut entities =
        saved_positional_generated_entities(payload, start, end, cache, order_table, segments);
    let conic = saved_conic_entities(payload, start, end, cache);
    entities.extend(conic);
    entities.as_mut_slice().sort_by_key(saved_entity_offset);
    let offset = entities.first().map(saved_entity_offset)?;
    Some(FeatureSavedSection { entities, offset })
}

fn parameter_frame_owner(
    payload: &[u8],
    label: usize,
    body_end: usize,
) -> FeatureParameterFrameOwner {
    const PLACEMENT_RECORD_OPEN: &[u8] = b"\xe0\x00place_rec_ptr\0\xe3\xe0\x02";
    const SECTION_LOCATION_SUCCESSOR: &[u8] = b"\xe0\x00rigid_data\0";
    if payload
        .get(..label)
        .is_some_and(|head| head.ends_with(PLACEMENT_RECORD_OPEN))
    {
        FeatureParameterFrameOwner::PlacementRecord
    } else if payload
        .get(body_end..)
        .is_some_and(|tail| tail.starts_with(SECTION_LOCATION_SUCCESSOR))
        || section_frames::labelled_successors(payload, body_end)
    {
        FeatureParameterFrameOwner::SectionLocation
    } else {
        FeatureParameterFrameOwner::Other
    }
}

/// The section-location frame a compact signed rotation states, as the two
/// in-plane directions, the plane normal, and the origin.
///
/// The compact rotation body (spec §3.4) decodes to the first and second
/// support directions and the origin; the normal is their cross product.
fn compact_section_location_frame(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<cadmpeg_ir::scalar::FiniteVector<12>> {
    let supports = scalar::decode_compact_plane_rotation(body, cache)?
        .ok()?
        .get();
    let [ux, uy, uz, _, _, _, vx, vy, vz, x, y, z] = supports;
    let [nx, ny, nz] = crate::vecmath::cross([ux, uy, uz], [vx, vy, vz]);
    cadmpeg_ir::scalar::FiniteVector::new([ux, uy, uz, vx, vy, vz, nx, ny, nz, x, y, z])
}

fn section_location_values(
    body: &[u8],
    cache: &scalar::ScalarCache,
) -> Option<cadmpeg_ir::scalar::FiniteVector<12>> {
    match scalar::decode_compact_plane_rotation(body, cache) {
        Some(Ok(_)) => compact_section_location_frame(body, cache),
        Some(Err(_)) => None,
        None => scalar::decode_feature_local_system_slots(body, cache),
    }
}

fn definitions_in_ranges(
    payload: &[u8],
    starts: &[DefinitionStart],
) -> Result<Vec<FeatureDefinition>, CodecError> {
    let cache = scalar::ScalarCache::from_section(payload);
    let mut result = Vec::new();
    let mut replay_dimension_class = None;
    let mut replay_variable_class = None;
    let mut replay_relation_class = None;
    let mut replay_skamp_class = None;
    let mut replay_triples_class = None;
    let mut replay_trim_entity_classes: Option<TrimTableClasses> = None;
    let mut replay_trim_vertex_classes: Option<TrimTableClasses> = None;
    let mut replay_order_class = None;
    let mut enclosing_placement = None;
    let mut previous_start = 0;
    let mut next_schema_start = vec![payload.len(); starts.len()];
    let mut next_non_positional = payload.len();
    for i in (0..starts.len()).rev() {
        next_schema_start[i] = next_non_positional;
        if !starts[i].positional {
            next_non_positional = starts[i].offset;
        }
    }
    for (
        index,
        &DefinitionStart {
            offset: start,
            id,
            owner_override,
            positional,
        },
    ) in starts.iter().enumerate()
    {
        let end = starts
            .get(index + 1)
            .map_or(payload.len(), |entry| entry.offset);
        let schema_end = next_schema_start[index];
        enclosing_placement = if positional {
            // A labelled feature opens its own record. Only the section replays
            // that follow a feature share its placement.
            match section_frames::enclosing_placement(payload, previous_start, start, &cache) {
                section_frames::EnclosingFeature::Placed(placement) => Some(placement),
                section_frames::EnclosingFeature::Unplaced => None,
                section_frames::EnclosingFeature::Absent => {
                    enclosing_placement.filter(|_| owner_override.is_none())
                }
            }
        } else {
            None
        };
        previous_start = start;
        let named_copy = section_frames::named_copy(payload, start, end, &cache);
        let mut parameter_frames = Vec::new();
        for &(needle, kind) in &[
            (
                b"local_sys\0\xf9\x04\x03".as_slice(),
                FeatureParameterFrameKind::LocalSystem,
            ),
            (
                b"transf\0\xf9\x04\x03".as_slice(),
                FeatureParameterFrameKind::Transform,
            ),
        ] {
            let mut from = start;
            while let Some(field_offset) = find_bytes(payload, needle, from, end) {
                let body_start = field_offset + needle.len();
                let body_end = cadmpeg_core::bytes::find_byte_in(
                    payload,
                    psb::token::NAMED_RECORD,
                    body_start,
                    end,
                )
                .unwrap_or(end);
                let body = payload[body_start..body_end].to_vec();
                let owner = if named_copy.is_some() && kind == FeatureParameterFrameKind::Transform
                {
                    FeatureParameterFrameOwner::PlacementRecord
                } else {
                    parameter_frame_owner(payload, field_offset, body_end)
                };
                let decoded_values = if kind == FeatureParameterFrameKind::LocalSystem
                    && owner == FeatureParameterFrameOwner::SectionLocation
                {
                    section_location_values(&body, &cache)
                } else if kind == FeatureParameterFrameKind::LocalSystem {
                    compact_section_location_frame(&body, &cache)
                        .or_else(|| scalar::decode_feature_local_system_slots(&body, &cache))
                } else {
                    scalar::decode_feature_local_system_slots(&body, &cache)
                };
                parameter_frames.push(FeatureParameterFrame {
                    kind,
                    owner,
                    decoded_values,
                    body,
                    offset: field_offset,
                });
                from = body_start;
            }
        }
        if let Some(array) = named_copy.filter(|_| {
            parameter_frames
                .iter()
                .all(|frame| frame.kind != FeatureParameterFrameKind::Transform)
        }) {
            let body_end =
                cadmpeg_core::bytes::find_byte_in(payload, psb::token::NAMED_RECORD, array, end)
                    .unwrap_or(end);
            parameter_frames.push(FeatureParameterFrame {
                kind: FeatureParameterFrameKind::Transform,
                owner: FeatureParameterFrameOwner::PlacementRecord,
                decoded_values: None,
                body: payload[array..body_end].to_vec(),
                offset: array,
            });
        }
        let labelled_location = parameter_frames
            .iter()
            .any(|frame| frame.owner == FeatureParameterFrameOwner::SectionLocation);
        if !labelled_location {
            parameter_frames.extend(section_frames::unlabelled(payload, start, end, &cache));
        }
        let own_placement = labelled_location
            || find_bytes(payload, NAMELESS_PLACEMENT_HEADER, start, end).is_some()
            || find_bytes(payload, b"\x07S2D", start, end).is_some();
        if let Some((frame, copied)) = &enclosing_placement {
            if *copied || !own_placement {
                parameter_frames.push(frame.clone());
            }
        }
        parameter_frames
            .as_mut_slice()
            .sort_by_key(|left| left.offset);
        let mut outlines = Vec::new();
        if let Some(info) = find_bytes(payload, b"\xe0\x00feat_outl_info\0", start, end) {
            if let Some(label) = find_bytes(payload, b"outline\0\xf9\x02\x03", info, end) {
                let scalar_start = label + b"outline\0\xf9\x02\x03".len();
                let local_scalars = outline_scalars(&payload[scalar_start..end], &cache);
                outlines.push(FeatureOutline {
                    phase: OutlinePhase::PreRollback,
                    local_scalars,
                    offset: label,
                });
            }
            for &(label, phase) in &[
                (
                    b"\xe0\x00post_roll_back\0".as_slice(),
                    OutlinePhase::PostRollback,
                ),
                (b"\xe0\x00post_regen\0".as_slice(), OutlinePhase::PostRegen),
            ] {
                let Some(label_offset) = find_bytes(payload, label, info, end) else {
                    continue;
                };
                let framing = label_offset + label.len();
                if payload.get(framing..framing + 2) != Some(&[0xe3, psb::token::ENTITY_REF]) {
                    continue;
                }
                let Ok((_, after_ref)) = psb::reference_id(payload, framing + 2) else {
                    continue;
                };
                if payload.get(after_ref..after_ref + 3) != Some(&[0xf5, 0x96, 0x92])
                    || after_ref + 4 > end
                {
                    continue;
                }
                let local_scalars = outline_scalars(&payload[after_ref + 4..end], &cache);
                outlines.push(FeatureOutline {
                    phase,
                    local_scalars,
                    offset: label_offset,
                });
            }
        }
        outlines.as_mut_slice().sort_by_key(|left| left.offset);
        // A labelled record without a section, such as a placement template,
        // declares no table classes and keeps those of the section before it.
        let declares_section =
            !positional && find_bytes(payload, b"gsec2d_ptr\0", start, end).is_some();
        let variables = named_or_positional(
            positional,
            declares_section,
            &mut replay_variable_class,
            variable_table(payload, start, end, &cache),
            |table| table.entity_ref,
            |table_class| positional_variable_table(payload, start, end, table_class, &cache),
        );
        let segments = segment_table(payload, start, end).or_else(|| {
            positional
                .then(|| positional_segment_table(payload, start, end))
                .flatten()
        });
        let trim_entities = match trim_entity_table(payload, start, end) {
            Some(table) => Some(table),
            None if positional => replay_trim_entity_classes.and_then(|classes| {
                positional_trim_entity_table(
                    payload,
                    start,
                    end,
                    classes,
                    replay_trim_vertex_classes.map(|classes| classes.table),
                )
            }),
            None => None,
        };
        if !positional {
            let header = trim_table_header(payload, b"ent_tab\0", start, end);
            if declares_section || header.is_some() {
                replay_trim_entity_classes = header.map(|header| header.classes);
            }
        }
        let trim_vertices =
            match trim_vertex_table(payload, start, end, segments.as_ref(), variables.as_ref()) {
                Some(table) => Some(table),
                None if positional => replay_trim_vertex_classes.and_then(|classes| {
                    positional_trim_vertex_table(
                        payload,
                        start,
                        end,
                        classes,
                        segments.as_ref(),
                        variables.as_ref(),
                    )
                }),
                None => None,
            };
        if !positional {
            let header = trim_table_header(payload, b"vert_tab\0", start, end);
            if declares_section || header.is_some() {
                replay_trim_vertex_classes = header.map(|header| header.classes);
            }
        }
        let order_table = named_or_positional(
            positional,
            declares_section,
            &mut replay_order_class,
            order_table(payload, start, end),
            |table| table.entity_ref,
            |class| positional_order_table(payload, start, end, class),
        );
        let section_3d = section_3d(payload, start, end).or_else(|| {
            positional
                .then(|| positional_section_3d(payload, start, end))
                .flatten()
        });
        let dimensions = match named_or_positional(
            positional,
            declares_section,
            &mut replay_dimension_class,
            dimension_table(payload, start, end, &cache),
            |table| table.entity_ref,
            |table_class| positional_dimension_table(payload, start, end, table_class, &cache),
        ) {
            Some(table) => Some(table),
            None if positional => {
                self_described_positional_dimension_table(payload, start, end, &cache)
            }
            None => None,
        };
        let mut relations = named_or_positional(
            positional,
            declares_section,
            &mut replay_relation_class,
            relation_table(payload, start, end),
            |table| table.entity_ref,
            |table_class| positional_relation_table(payload, start, end, table_class),
        );
        if declares_section || (!positional && relations.is_some()) {
            replay_skamp_class = named_array_class(payload, b"skamp_ptr\0", start, schema_end);
            replay_triples_class = named_array_class(payload, b"triples_ptr\0", start, schema_end);
        } else if let Some(table) = relations.as_mut().filter(|_| positional) {
            if table
                .skamps
                .as_ref()
                .and_then(SolverSubtable::header)
                .is_none()
            {
                if let Some(header) = named_solver_table_header(payload, b"skamp_ptr\0", start, end)
                {
                    let (rows, rows_end) = feature_skamps(payload, start, end);
                    table.skamps = Some(SolverSubtable::Declared {
                        rows_end,
                        header,
                        rows,
                    });
                } else {
                    table.skamps = replay_skamp_class.and_then(|table_class| {
                        SolverSubtable::from_parts(
                            positional_solver_table_header(payload, start, end, table_class),
                            positional_feature_skamps(payload, start, end, table_class),
                        )
                    });
                }
            }
            if table
                .triples
                .as_ref()
                .and_then(SolverSubtable::header)
                .is_none()
            {
                if let Some(header) =
                    named_solver_table_header(payload, b"triples_ptr\0", start, end)
                {
                    let (rows, rows_end) = feature_relation_triples(payload, start, end);
                    table.triples = Some(SolverSubtable::Declared {
                        rows_end,
                        header,
                        rows,
                    });
                } else {
                    table.triples = replay_triples_class.and_then(|table_class| {
                        SolverSubtable::from_parts(
                            positional_solver_table_header(payload, start, end, table_class),
                            positional_relation_triples(payload, start, end, table_class),
                        )
                    });
                }
            }
        }
        let saved_section = saved_section(
            payload,
            start,
            end,
            &cache,
            order_table.as_ref(),
            segments.as_ref(),
        )?
        .or_else(|| {
            positional
                .then(|| {
                    positional_saved_section(
                        payload,
                        start,
                        end,
                        &cache,
                        order_table.as_ref(),
                        segments.as_ref(),
                    )
                })
                .flatten()
        });
        let owner_feature_id = owner_override.or_else(|| {
            all_equal(
                contextual_references(payload, start, end, b"feat_id", b"gsec2d_ptr")
                    .map(|(_, id)| id),
            )
        });
        let body = payload[start..end].to_vec();
        result.push(FeatureDefinition {
            identity: DefinitionIdentity::Parsed {
                schema_id: id,
                owner_feature_id,
            },
            body,
            parameter_frames,
            outlines,
            variables,
            segments,
            trim_entities,
            trim_vertices,
            order_table,
            section_3d,
            dimensions,
            relations,
            saved_section,
            offset: start,
        });
    }
    Ok(result)
}

fn contextual_references<'a>(
    payload: &'a [u8],
    start: usize,
    end: usize,
    field: &'a [u8],
    following_record: &'a [u8],
) -> impl Iterator<Item = (usize, u32)> + 'a {
    let needle_len = 2 + field.len() + 1;
    let mut needle = Vec::new();
    needle.push(psb::token::NAMED_RECORD);
    needle.push(1);
    needle.extend_from_slice(field);
    needle.push(0);
    let region = payload.get(start..end).unwrap_or(&[]);
    let offsets: Vec<usize> = cadmpeg_core::bytes::find_iter(region, &needle)
        .map(|relative| start + relative)
        .collect();
    offsets.into_iter().filter_map(move |record_start| {
        let value_start = record_start + needle_len;
        let (value, after_value) = psb::reference_id(payload, value_start).ok()?;
        let following_end = after_value.checked_add(3 + following_record.len())?;
        (following_end <= end
            && payload.get(after_value..after_value + 2) == Some(&[psb::token::NAMED_RECORD, 0])
            && payload.get(after_value + 2..following_end - 1) == Some(following_record)
            && payload.get(following_end - 1) == Some(&0))
        .then_some((record_start, value))
    })
}

#[derive(Debug, Clone, Copy)]
struct DefinitionStart {
    offset: usize,
    id: Option<NonZeroU32>,
    owner_override: Option<u32>,
    positional: bool,
}

fn definition_starts(payload: &[u8]) -> Vec<DefinitionStart> {
    const PREFIX: &[u8] = b"feat_defs_";
    let mut starts = Vec::new();
    for offset in cadmpeg_core::bytes::find_iter(payload, PREFIX) {
        let digits_start = offset + PREFIX.len();
        let Some(nul_relative) = cadmpeg_core::bytes::find_byte(&payload[digits_start..], 0) else {
            continue;
        };
        let digits = &payload[digits_start..digits_start + nul_relative];
        if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
            continue;
        }
        let Ok(digits) = std::str::from_utf8(digits) else {
            continue;
        };
        let Ok(id) = digits.parse::<u32>() else {
            continue;
        };
        starts.push(DefinitionStart {
            offset,
            id: NonZeroU32::new(id),
            owner_override: None,
            positional: false,
        });
    }
    starts.sort_unstable_by_key(|left| left.offset);
    let labeled_count = starts.len();
    for index in 0..labeled_count {
        let start = starts[index].offset;
        let end = if index + 1 < labeled_count {
            starts[index + 1].offset
        } else {
            payload.len()
        };
        for (offset, owner) in
            contextual_references(payload, start, end, b"feat_id", b"ref_model_info")
        {
            starts.push(DefinitionStart {
                offset,
                id: NonZeroU32::new(owner),
                owner_override: Some(owner),
                positional: true,
            });
        }
    }
    starts.sort_unstable_by_key(|left| left.offset);
    starts.dedup_by_key(|entry| entry.offset);
    starts
}

fn named_or_positional<T, C: Copy>(
    positional: bool,
    declares_section: bool,
    saved: &mut Option<C>,
    named: Option<T>,
    save: impl FnOnce(&T) -> Option<C>,
    decode_positional: impl FnOnce(C) -> Option<T>,
) -> Option<T> {
    let table = match named {
        Some(table) => Some(table),
        None if positional => (*saved).and_then(decode_positional),
        None => None,
    };
    if declares_section || (!positional && table.is_some()) {
        *saved = table.as_ref().and_then(save);
    }
    table
}

fn depdb_s2d_section_id(payload: &[u8], start: usize) -> Option<u32> {
    const NAME: &[u8] = b"name\0S2D";
    const NAME_WINDOW: usize = 128;
    let search_end = start
        .checked_add(NAME_WINDOW)
        .map_or(payload.len(), |window_end| window_end.min(payload.len()));
    let digits_start = find_bytes(payload, NAME, start, search_end)? + NAME.len();
    let digits_end = cadmpeg_core::bytes::find_byte_in(payload, 0, digits_start, search_end)?;
    let digits = payload.get(digits_start..digits_end)?;
    if digits.is_empty() || !digits.iter().all(u8::is_ascii_digit) {
        return None;
    }
    std::str::from_utf8(digits).ok()?.parse::<u32>().ok()
}

fn depdb_gsec2d_starts(payload: &[u8]) -> Vec<DefinitionStart> {
    const GSEC: &[u8] = b"gsec2d_ptr\0";
    cadmpeg_core::bytes::find_iter(payload, GSEC)
        .filter_map(|start| {
            let id = depdb_s2d_section_id(payload, start)?;
            Some(DefinitionStart {
                offset: start,
                id: NonZeroU32::new(id),
                owner_override: None,
                positional: false,
            })
        })
        .collect()
}

#[cfg(test)]
pub(crate) fn definitions(payload: &[u8]) -> Result<Vec<FeatureDefinition>, CodecError> {
    Ok(definitions_and_positional_replays(payload)?.0)
}

pub(crate) fn definitions_and_positional_replays(
    payload: &[u8],
) -> Result<(Vec<FeatureDefinition>, Vec<FeatureDefinition>), CodecError> {
    let mut starts = definition_starts(payload);
    let mut retained_offsets = BTreeSet::new();
    for DefinitionStart { offset, .. } in &starts {
        retained_offsets.insert(*offset);
    }
    let replay_markers = s2d_replay_starts(payload);
    let claimed_markers = claimed_s2d_replay_markers(payload, &starts, &replay_markers);
    let mut pending_offsets = BTreeSet::new();
    for offset in replay_markers {
        if !claimed_markers.contains(&offset) {
            pending_offsets.insert(offset);
            let id = inherited_definition_id(&starts, offset);
            starts.push(DefinitionStart {
                offset,
                id,
                owner_override: None,
                positional: true,
            });
        }
    }
    starts.sort_unstable_by_key(|left| left.offset);
    starts.dedup_by_key(|entry| entry.offset);
    let all = definitions_in_ranges(payload, &starts)?;
    let mut retained = Vec::new();
    let mut pending = Vec::new();
    for definition in all {
        let keep_retained = retained_offsets.contains(&definition.offset);
        let keep_pending = pending_offsets.contains(&definition.offset);
        match (keep_retained, keep_pending) {
            (true, true) => {
                retained.push(definition.clone());
                pending.push(definition);
            }
            (true, false) => retained.push(definition),
            (false, true) => pending.push(definition),
            (false, false) => {}
        }
    }
    Ok((retained, pending))
}

pub(crate) fn depdb_definitions(payload: &[u8]) -> Result<Vec<FeatureDefinition>, CodecError> {
    let mut starts = definition_starts(payload);
    let depdb_starts = depdb_gsec2d_starts(payload);
    starts.extend(depdb_starts);
    starts.sort_unstable_by_key(|left| left.offset);
    starts.dedup_by_key(|entry| entry.offset);
    let replay_markers = s2d_replay_starts(payload);
    let claimed_markers = claimed_s2d_replay_markers(payload, &starts, &replay_markers);
    for offset in replay_markers {
        if !claimed_markers.contains(&offset) {
            let id = inherited_definition_id(&starts, offset);
            starts.push(DefinitionStart {
                offset,
                id,
                owner_override: None,
                positional: true,
            });
        }
    }
    starts.sort_unstable_by_key(|left| left.offset);
    starts.dedup_by_key(|entry| entry.offset);
    definitions_in_ranges(payload, &starts)
}

fn s2d_replay_starts(payload: &[u8]) -> Vec<usize> {
    const PREFIX: &[u8] = b"\xe3S2D";
    let candidates = cadmpeg_core::bytes::find_iter(payload, PREFIX).filter(|&offset| {
        let Some(suffix) = payload.get(offset + PREFIX.len()..) else {
            return false;
        };
        let Some(nul) = suffix.iter().take(12).position(|byte| *byte == 0) else {
            return false;
        };
        nul > 0 && suffix[..nul].iter().all(u8::is_ascii_digit)
    });
    let mut starts = Vec::new();
    for offset in candidates {
        starts.push(offset);
    }
    starts
}

fn inherited_definition_id(starts: &[DefinitionStart], replay_offset: usize) -> Option<NonZeroU32> {
    starts
        .iter()
        .filter(|entry| !entry.positional && entry.offset < replay_offset)
        .max_by_key(|entry| entry.offset)
        .and_then(|entry| entry.id)
}

fn claimed_s2d_replay_markers(
    payload: &[u8],
    starts: &[DefinitionStart],
    replay_markers: &[usize],
) -> BTreeSet<usize> {
    let candidates = starts
        .iter()
        .enumerate()
        .filter(|(_, entry)| entry.positional)
        .filter_map(|(index, DefinitionStart { offset: start, .. })| {
            let end = starts
                .get(index + 1)
                .map_or(payload.len(), |entry| entry.offset);
            replay_markers
                .iter()
                .copied()
                .find(|marker| marker >= start && *marker < end)
        });
    let mut markers = BTreeSet::new();
    for marker in candidates {
        markers.insert(marker);
    }
    markers
}

pub(crate) fn depdb_section_definition(
    payload: &[u8],
    owner_feature_id: Option<u32>,
) -> Result<Option<FeatureDefinition>, CodecError> {
    const GSEC: &[u8] = b"gsec2d_ptr\0";
    const PREFIX: &[u8] = b"feat_defs_";
    let mut starts = cadmpeg_core::bytes::find_iter(payload, GSEC);
    let Some((start, section_id, end)) = (|| {
        let (Some(start), None) = (starts.next(), starts.next()) else {
            return None;
        };
        let section_id = depdb_s2d_section_id(payload, start)?;
        let end =
            find_bytes(payload, PREFIX, start + GSEC.len(), payload.len()).unwrap_or(payload.len());
        Some((start, section_id, end))
    })() else {
        return Ok(None);
    };
    Ok(definitions_in_ranges(
        &payload[..end],
        &[DefinitionStart {
            offset: start,
            id: NonZeroU32::new(section_id),
            owner_override: owner_feature_id,
            positional: true,
        }],
    )?
    .pop())
}

/// The feature whose datum table alone names the plane of a section without an
/// owner.
fn datum_table_owner(
    definition: &FeatureDefinition,
    geometry_tables: &[FeatureGeometryTable],
) -> Option<u32> {
    if definition.identity.owner_feature_id().is_some() {
        return None;
    }
    let sketch_plane = definition.section_3d.as_ref()?.sketch_plane_entity_id?;
    let owners = geometry_tables
        .iter()
        .filter(|table| {
            table
                .kind
                .datum_ids()
                .is_some_and(|ids| ids.contains(&sketch_plane))
        })
        .map(|table| table.feature_id);
    all_equal(owners)
}

/// The features that a repeated section cannot take: those that own a section
/// here, and those that a section without an owner still points to.
pub(crate) fn section_claims(
    definitions: &[FeatureDefinition],
    geometry_tables: &[FeatureGeometryTable],
) -> BTreeSet<u32> {
    definitions
        .iter()
        .filter(|definition| definition.section_3d.is_some())
        .filter_map(|definition| {
            definition
                .identity
                .owner_feature_id()
                .or_else(|| datum_table_owner(definition, geometry_tables))
        })
        .collect()
}

/// Bind each section without an owner to the feature whose datum table names its
/// plane. A feature that a definition already names as its owner, here or in
/// `external_claimed`, takes no other one. Two sections that name the same feature
/// leave it unbound.
pub(crate) fn bind_definition_owners(
    mut definitions: Vec<FeatureDefinition>,
    geometry_tables: &[FeatureGeometryTable],
    external_claimed: &BTreeSet<u32>,
) -> Vec<FeatureDefinition> {
    let mut claimed_owner_ids = external_claimed.clone();
    claimed_owner_ids.extend(
        definitions
            .iter()
            .filter_map(|definition| definition.identity.owner_feature_id()),
    );
    let candidates = definitions
        .iter()
        .map(|definition| {
            if definition.identity.owner_feature_id().is_some() {
                return None;
            }
            let sketch_plane = definition
                .section_3d
                .as_ref()
                .and_then(|section| section.sketch_plane_entity_id)?;
            let owners = geometry_tables
                .iter()
                .filter(|table| {
                    !claimed_owner_ids.contains(&table.feature_id)
                        && table
                            .kind
                            .datum_ids()
                            .is_some_and(|ids| ids.contains(&sketch_plane))
                })
                .map(|table| table.feature_id);
            all_equal(owners)
        })
        .collect::<Vec<_>>();
    let unique_owners = cadmpeg_core::decode::unique_keys(candidates.iter().flatten().copied());
    for (definition, owner) in definitions.iter_mut().zip(candidates) {
        if let Some(owner) = owner.filter(|owner| unique_owners.contains(owner)) {
            definition.identity = DefinitionIdentity::Parsed {
                schema_id: definition.identity.schema_id(),
                owner_feature_id: Some(owner),
            };
        }
    }
    definitions
}

fn matched_section_owners(
    definitions: &[FeatureDefinition],
    entity_tables: &[FeatureEntityTable],
    claimed_owner_ids: &BTreeSet<u32>,
    match_order: bool,
) -> Vec<Option<u32>> {
    let candidates =
        section_owner_candidates(definitions, entity_tables, claimed_owner_ids, match_order);
    let unique_owners = cadmpeg_core::decode::unique_keys(candidates.iter().flatten().copied());
    candidates
        .iter()
        .map(|owners| {
            exactly_one(owners.iter().copied()).filter(|owner| unique_owners.contains(owner))
        })
        .collect()
}

/// Features whose generated entities match each section without an owner.
fn section_owner_candidates(
    definitions: &[FeatureDefinition],
    entity_tables: &[FeatureEntityTable],
    claimed_owner_ids: &BTreeSet<u32>,
    match_order: bool,
) -> Vec<BTreeSet<u32>> {
    let sources: Vec<_> = entity_tables
        .iter()
        .filter(|table| !claimed_owner_ids.contains(&table.feature_id))
        .map(|table| {
            (
                table.feature_id,
                generated_class_200_source_entity_ids(table),
            )
        })
        .filter(|(_, ids)| !ids.is_empty())
        .collect();
    let owners_where = |matches: &dyn Fn(&BTreeSet<u32>) -> bool| -> BTreeSet<u32> {
        sources
            .iter()
            .filter(|(_, ids)| matches(ids))
            .map(|(owner, _)| *owner)
            .collect()
    };
    let mut candidates = Vec::new();
    for definition in definitions {
        if definition.identity.owner_feature_id().is_some() {
            candidates.push(BTreeSet::new());
            continue;
        }
        let trimmed = unique_trimmed_external_ids(definition);
        let mut owners = owners_where(&|ids| ids.iter().eq(trimmed));
        if let Some(table) = definition
            .order_table
            .as_ref()
            .filter(|_| match_order && owners.is_empty())
        {
            let ordered: BTreeSet<_> = table.rows.iter().map(|row| row.external_id).collect();
            owners = owners_where(&|ids| ids.is_subset(&ordered));
        }
        candidates.push(owners);
    }
    candidates
}

pub(crate) fn bind_trimmed_definition_owners(
    mut definitions: Vec<FeatureDefinition>,
    entity_tables: &[FeatureEntityTable],
) -> Vec<FeatureDefinition> {
    let claimed = definitions
        .iter()
        .filter_map(|definition| definition.identity.owner_feature_id())
        .collect();
    let owners = matched_section_owners(&definitions, entity_tables, &claimed, false);
    for (definition, owner) in definitions.iter_mut().zip(owners) {
        if owner.is_some() {
            definition.identity = DefinitionIdentity::Parsed {
                schema_id: definition.identity.schema_id(),
                owner_feature_id: owner,
            };
        }
    }
    definitions
}

/// Bind the positional sections to features that no definition in `bound` owns.
///
/// A sketch feature and the feature that uses the sketch can each store the
/// section. Both copies have the same curves, so equal curves do not say which
/// copy a feature owns. When its datum table names the plane of exactly one
/// positional section, that section has the feature.
pub(crate) fn bind_replay_sections(
    definitions: Vec<FeatureDefinition>,
    bound: &[FeatureDefinition],
    entity_tables: &[FeatureEntityTable],
    geometry_tables: &[FeatureGeometryTable],
) -> Vec<FeatureDefinition> {
    let section_claims = section_claims(bound, geometry_tables);
    let mut claimed_owner_ids: BTreeSet<_> = bound
        .iter()
        .filter_map(|definition| definition.identity.owner_feature_id())
        .collect();
    // The owner names its section in the entity join. A feature whose entities
    // match several copies, or another copy, names its own copy the same way.
    let named: BTreeSet<_> =
        section_owner_candidates(&definitions, entity_tables, &claimed_owner_ids, true)
            .into_iter()
            .flatten()
            .collect();
    let listed = cadmpeg_core::decode::unique_keys(
        definitions
            .iter()
            .filter_map(|definition| datum_table_owner(definition, geometry_tables)),
    );
    claimed_owner_ids.extend(
        listed
            .into_iter()
            .filter(|owner| !section_claims.contains(owner)),
    );
    let definitions = bind_replay_definition_owners(definitions, entity_tables, &claimed_owner_ids);
    let mut definitions = bind_definition_owners(definitions, geometry_tables, &section_claims);
    for definition in &mut definitions {
        let owner = definition.identity.owner_feature_id();
        if let Some(owner_feature_id) = owner.filter(|owner| named.contains(owner)) {
            definition.identity = DefinitionIdentity::BoundOwner {
                schema_id: definition.identity.schema_id(),
                owner_feature_id,
            };
        }
    }
    definitions
}

pub(crate) fn bind_replay_definition_owners(
    mut definitions: Vec<FeatureDefinition>,
    entity_tables: &[FeatureEntityTable],
    claimed_owner_ids: &BTreeSet<u32>,
) -> Vec<FeatureDefinition> {
    let owners = matched_section_owners(&definitions, entity_tables, claimed_owner_ids, true);
    for (definition, owner) in definitions.iter_mut().zip(owners) {
        if let Some(owner_feature_id) = owner {
            definition.identity = DefinitionIdentity::BoundOwner {
                schema_id: definition.identity.schema_id(),
                owner_feature_id,
            };
        }
    }
    definitions
}

fn unique_trimmed_external_ids(definition: &FeatureDefinition) -> &[u32] {
    definition
        .trim_entities
        .as_ref()
        .filter(|table| table.has_unique_external_ids())
        .map(|table| table.solved_external_ids.as_slice())
        .unwrap_or_default()
}

pub(crate) fn bind_section_owners(
    mut definitions: Vec<FeatureDefinition>,
    operations: &[FeatureOperation],
    section_ranges: &[(usize, usize)],
) -> Vec<FeatureDefinition> {
    let in_section_range = |offset: usize| {
        section_ranges
            .iter()
            .any(|(start, end)| offset >= *start && offset < *end)
    };
    let mut claimed_owner_ids = BTreeSet::new();
    for owner in definitions
        .iter()
        .filter_map(|definition| definition.identity.owner_feature_id())
    {
        claimed_owner_ids.insert(owner);
    }
    let unique_planes =
        cadmpeg_core::decode::unique_keys(definitions.iter().filter_map(|definition| {
            (definition.identity.owner_feature_id().is_none()
                && in_section_range(definition.offset))
            .then_some(definition.section_3d.as_ref()?.sketch_plane_entity_id?)
        }));
    let mut ordered_operations = operations.iter().collect::<Vec<_>>();
    ordered_operations
        .as_mut_slice()
        .sort_by_key(|left| left.offset);
    for definition in &mut definitions {
        if definition.identity.owner_feature_id().is_some() || !in_section_range(definition.offset)
        {
            continue;
        }
        let Some(plane_id) = definition
            .section_3d
            .as_ref()
            .and_then(|section| section.sketch_plane_entity_id)
            .filter(|plane_id| *plane_id >= 2)
        else {
            continue;
        };
        if !unique_planes.contains(&plane_id) {
            continue;
        }
        let owner_id = plane_id - 2;
        let datum_id = plane_id - 1;
        if claimed_owner_ids.contains(&owner_id) {
            continue;
        }
        let matches = ordered_operations
            .windows(2)
            .filter(|pair| {
                pair[0].feature_id == owner_id
                    && pair[0].recipe.resolved().is_some()
                    && pair[1].feature_id == datum_id
                    && pair[1].recipe.resolved().is_none()
            })
            .count();
        if matches != 1 {
            continue;
        }
        let identity = match definition.identity.schema_id() {
            Some(schema_id) => DefinitionIdentity::Parsed {
                schema_id: Some(schema_id),
                owner_feature_id: Some(owner_id),
            },
            None => DefinitionIdentity::BoundOwner {
                schema_id: None,
                owner_feature_id: owner_id,
            },
        };
        definition.identity = identity;
    }
    definitions
}

pub(crate) fn name_definitions_by_owner(
    mut definitions: Vec<FeatureDefinition>,
) -> Vec<FeatureDefinition> {
    let unnamed_owner = |identity: DefinitionIdentity| match identity {
        DefinitionIdentity::Parsed {
            schema_id: None,
            owner_feature_id,
        } => owner_feature_id,
        DefinitionIdentity::Parsed { .. } | DefinitionIdentity::BoundOwner { .. } => None,
    };
    let used_once = cadmpeg_core::decode::unique_keys(definitions.iter().flat_map(|definition| {
        let identity = definition.identity;
        std::iter::once(identity.id()).chain(identity.owner_feature_id())
    }));
    for definition in &mut definitions {
        let Some(owner) = unnamed_owner(definition.identity) else {
            continue;
        };
        if used_once.contains(&owner) {
            definition.identity = DefinitionIdentity::BoundOwner {
                schema_id: None,
                owner_feature_id: owner,
            };
        }
    }
    definitions
}

#[cfg(test)]
pub(crate) mod test_support;

#[cfg(test)]
mod owners_tests;

#[cfg(test)]
mod saved_tests;

#[cfg(test)]
mod tables_tests;

#[cfg(test)]
mod tests {

    use super::order_table;

    #[test]
    fn order_table_keeps_a_pair_repeated_under_another_bitmask() {
        let table = |rows: &[u8]| {
            let mut payload = b"order_table\0\xf8\x04\xf7\x42\xfb\xe2\
                \xe0\x01ext_id\0\x07\xe0\x01int_id\0\x01\xe0\x01bitmask\0\x22\
                \xf1\xf7\x42\xe2"
                .to_vec();
            payload.extend_from_slice(rows);
            payload.extend_from_slice(b"\xe0\x01next\0");
            order_table(&payload, 0, payload.len()).expect("order table")
        };

        let repeated = table(b"\x07\x01\x04\xe2\x09\x02\x22\xe2\x09\x02\x04\xe2");
        assert!(repeated.is_complete());
        assert_eq!(repeated.internal_id(9), Some(2));
        assert_eq!(repeated.external_id(2), Some(9));

        for rows in [
            b"\x07\x01\x04\xe2\x09\x02\x22\xe2\x09\x03\x04\xe2",
            b"\x07\x01\x04\xe2\x09\x02\x22\xe2\x08\x02\x04\xe2",
            b"\x07\x01\x04\xe2\x09\x02\x22\xe2\x09\x02\x22\xe2",
        ] {
            let conflicting = table(rows);
            assert!(!conflicting.is_complete());
            assert_eq!(conflicting.internal_id(9), None);
        }
    }

    #[test]
    fn a_labelled_record_without_a_section_keeps_the_table_classes() {
        const SECTION: &[u8] = b"feat_defs_40\0\xe0\0gsec2d_ptr\0\xe0\0order_table\0\
            \xf8\x02\xf7\x42\xfb\xe2\xe0\x01ext_id\0\x07\xe0\x01int_id\0\x01\
            \xe0\x01bitmask\0\x00\xf1\xf7\x42\xe2\x09\x02\x00\xe2";
        const REPLAY: &[u8] = b"\xe3S2D0001\0\xf8\x02\xf7\x42\xfb\xe2\xf7\x43\
            \x07\x01\x00\xf1\xf7\x42\xe2\x0b\x03\x00\xe2";
        const TEMPLATE: &[u8] = b"feat_defs_41\0\xe0\0plc_template\0\xf6";
        const EMPTY_SECTION: &[u8] = b"feat_defs_42\0\xe0\0gsec2d_ptr\0\xf6";

        let last_order = |records: &[&[u8]]| {
            let (_, replays) =
                super::definitions_and_positional_replays(&records.concat()).expect("definitions");
            let replay = replays.last().expect("unlabelled section").clone();
            replay.order_table.and_then(|table| table.internal_id(11))
        };

        assert_eq!(last_order(&[SECTION, REPLAY]), Some(3));
        assert_eq!(last_order(&[SECTION, TEMPLATE, REPLAY]), Some(3));
        assert_eq!(last_order(&[SECTION, EMPTY_SECTION, REPLAY]), None);
        assert_eq!(last_order(&[TEMPLATE, REPLAY]), None);
    }

    #[test]
    fn a_saved_spline_admits_only_the_points_the_remaining_bytes_can_state() {
        use super::admitted_interpolation_point_count as admitted;

        assert_eq!(admitted(1, 0), None);
        assert_eq!(admitted(1, 2), None);
        assert_eq!(admitted(1, 3), Some(1));
        assert_eq!(admitted(2, 5), None);
        assert_eq!(admitted(2, 6), Some(2));

        assert_eq!(admitted(0, 0), Some(0));
        assert_eq!(admitted(4, 0), None);
        assert_eq!(admitted(u32::MAX, 0), None);
    }

    #[test]
    fn trim_vertex_entry_bounds_rejects_short_uncounted_entries_without_underflow() {
        assert_eq!(super::trim_vertex_entry_bounds(&[0], 0, 1), None);
        assert_eq!(super::trim_vertex_entry_bounds(&[1, 0], 0, 2), None);
        assert_eq!(super::trim_vertex_entry_bounds(&[1, 2, 0], 0, 3), None);
        assert_eq!(super::trim_vertex_entry_bounds(&[1, 2, 3], 0, 3), None);
        assert_eq!(
            super::trim_vertex_entry_bounds(&[1, 2, 3, 0], 0, 4),
            Some((2, 3, 4, 0))
        );
    }

    #[test]
    fn a_trim_vertex_row_can_state_vertex_zero() {
        // Two zeros after two entities are the vertex and the row end.
        assert_eq!(
            super::trim_vertex_entry(&[12, 11, 0, 0, 0xe2], 0, 5),
            Some((vec![12, 11], 0, 4))
        );
        // The same holds for a junction of three entities.
        assert_eq!(
            super::trim_vertex_entry(&[3, 7, 17, 0, 0, 0xe2], 0, 6),
            Some((vec![3, 7, 17], 0, 5))
        );
        // Only a structural byte can follow the row end.
        assert_eq!(super::trim_vertex_entry(&[3, 7, 0, 0, 0, 0xe2], 0, 6), None);
        assert_eq!(super::trim_vertex_entry(&[3, 7, 17, 0, 5], 0, 5), None);
        assert_eq!(super::trim_vertex_entry(&[3, 7, 0, 0, 5], 0, 5), None);
        // One zero ends a row that names another vertex.
        assert_eq!(
            super::trim_vertex_entry(&[3, 7, 17, 0, 0xe2], 0, 5),
            Some((vec![3, 7], 17, 4))
        );
        // A counted row states the same corner.
        assert_eq!(
            super::trim_vertex_entry(&[0xf8, 3, 3, 7, 17, 0, 0, 0xe2], 0, 8),
            Some((vec![3, 7, 17], 0, 7))
        );
    }
}
