// SPDX-License-Identifier: Apache-2.0
//! Decode-coverage counters for transferred features and numeric carriers.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::report::decode::CoverageKey;

use crate::container::ContainerScan;
use crate::coverage as key;

use super::super::feature_history::round::replayed_torus_minor_radius;
use super::super::feature_record::FeatureRecord;
use super::super::feature_result::FeatureResult;
use super::super::operation::{
    Effect, FillBoundary, Helix, HelixAxis, HoleForm, HolePlacement, Operand, Operation, Profile,
};

/// The measures of [`Tally`]. A report states each of them, also where no
/// feature counts towards it.
const FEATURE_KEYS: [CoverageKey; 76] = [
    key::TRANSFERRED_CHAMFER_FEATURE_COUNT,
    key::TRANSFERRED_DRAFT_FEATURE_COUNT,
    key::TRANSFERRED_EXPLICITLY_UNRESOLVED_DRAFT_FEATURE_COUNT,
    key::TRANSFERRED_EXTRUDE_FEATURE_COUNT,
    key::TRANSFERRED_FILLED_SURFACE_FEATURE_COUNT,
    key::TRANSFERRED_FILLET_FEATURE_COUNT,
    key::TRANSFERRED_HOLE_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_CHAMFER_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_DRAFT_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_EXTRUDE_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_EXTRUDE_START_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_EXTRUDE_TERMINATION_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_FILLED_SURFACE_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_FILLET_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_HOLE_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_HOLE_TERMINATION_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_KNIT_SURFACE_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_PATTERN_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_REVOLVE_EXTENT_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_REVOLVE_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_SECTION_SHAPE_FEATURE_COUNT,
    key::TRANSFERRED_INCOMPLETE_THICKEN_FEATURE_COUNT,
    key::TRANSFERRED_KNIT_SURFACE_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_AXIS_HELIX_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_CHAMFER_EDGE_SELECTION_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_DRAFT_FACE_SELECTION_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_DRAFT_NEUTRAL_PLANE_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_EXTRUDE_PROFILE_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_FILLET_EDGE_SELECTION_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_HOLE_FACE_SELECTION_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_HOLE_PROFILE_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_KNIT_SURFACE_FACES_FEATURE_COUNT,
    key::TRANSFERRED_NATIVE_REVOLVE_PROFILE_FEATURE_COUNT,
    key::TRANSFERRED_PATTERN_FEATURE_COUNT,
    key::TRANSFERRED_REVOLVE_FEATURE_COUNT,
    key::TRANSFERRED_SECTION_SHAPE_FEATURE_COUNT,
    key::TRANSFERRED_THICKEN_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_BOUNDARY_SURFACE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_CHAMFER_EDGE_SELECTION_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_CHAMFER_SPEC_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_DATUM_COORDINATE_SYSTEM_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_DATUM_PLANE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_DRAFT_ANGLE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_DRAFT_DIRECTION_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_DRAFT_FACE_SELECTION_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_DRAFT_NEUTRAL_PLANE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_DRAFT_OUTWARD_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_EXTRUDE_BOOLEAN_OPERATION_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_EXTRUDE_PROFILE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_FILLED_SURFACE_BOUNDARY_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_FILLED_SURFACE_CONTINUITY_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_FILLED_SURFACE_MERGE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_FILLED_SURFACE_SUPPORT_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_FILLET_EDGE_SELECTION_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_WITHOUT_GENERATED_SURFACE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_WITH_GENERATED_SURFACE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_HOLE_DIAMETER_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_HOLE_DIRECTION_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_HOLE_FACE_SELECTION_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_HOLE_KIND_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_HOLE_LOCATION_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_HOLE_PROFILE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_KNIT_SURFACE_FACES_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_KNIT_SURFACE_MERGE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_KNIT_SURFACE_SOLID_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_PATTERN_SEED_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_PATTERN_TRANSFORM_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_REVOLVE_AXIS_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_REVOLVE_BOOLEAN_OPERATION_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_REVOLVE_PROFILE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_THICKEN_FACES_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_THICKEN_SIDE_FEATURE_COUNT,
    key::TRANSFERRED_UNRESOLVED_THICKEN_THICKNESS_FEATURE_COUNT,
    key::TRANSFERRED_VARIABLE_RADIUS_FILLET_FEATURE_COUNT,
];

/// The features that count towards each measure.
struct Tally(BTreeMap<CoverageKey, usize>);

impl Tally {
    fn new() -> Self {
        Self(FEATURE_KEYS.into_iter().map(|key| (key, 0)).collect())
    }

    fn count(&mut self, key: CoverageKey) {
        *self.0.entry(key).or_default() += 1;
    }

    /// Counts a feature of `kind`, which is incomplete where one of `open`
    /// holds.
    fn operation(
        &mut self,
        kind: CoverageKey,
        incomplete: CoverageKey,
        open: &[(CoverageKey, bool)],
    ) {
        self.count(kind);
        for (key, _) in open.iter().filter(|(_, holds)| *holds) {
            self.count(*key);
        }
        if open.iter().any(|(_, holds)| *holds) {
            self.count(incomplete);
        }
    }

    fn sum(&self, keys: &[CoverageKey]) -> usize {
        keys.iter().filter_map(|key| self.0.get(key)).sum()
    }
}

/// Counts the features of `records` by kind, and by whether the rows give
/// their operands, in `coverage`.
pub(super) fn collect_feature_coverage(
    scan: &ContainerScan,
    records: &[FeatureRecord],
    results: &[FeatureResult],
    geometry_generator_feature_count: usize,
    coverage: &mut cadmpeg_ir::report::decode::Coverage,
) {
    let mut tally = Tally::new();
    for record in records {
        tally_feature(&mut tally, scan, record);
    }
    let sweeps = tally.sum(&[
        key::TRANSFERRED_INCOMPLETE_EXTRUDE_FEATURE_COUNT,
        key::TRANSFERRED_INCOMPLETE_REVOLVE_FEATURE_COUNT,
    ]);
    let recognized = tally.sum(&[
        key::TRANSFERRED_INCOMPLETE_HOLE_FEATURE_COUNT,
        key::TRANSFERRED_INCOMPLETE_FILLET_FEATURE_COUNT,
        key::TRANSFERRED_INCOMPLETE_CHAMFER_FEATURE_COUNT,
        key::TRANSFERRED_INCOMPLETE_DRAFT_FEATURE_COUNT,
    ]);
    let surface_operations = tally.sum(&[
        key::TRANSFERRED_INCOMPLETE_FILLED_SURFACE_FEATURE_COUNT,
        key::TRANSFERRED_INCOMPLETE_KNIT_SURFACE_FEATURE_COUNT,
        key::TRANSFERRED_INCOMPLETE_THICKEN_FEATURE_COUNT,
    ]);
    let other_constructions = tally.sum(&[
        key::TRANSFERRED_INCOMPLETE_SECTION_SHAPE_FEATURE_COUNT,
        key::TRANSFERRED_INCOMPLETE_PATTERN_FEATURE_COUNT,
        key::TRANSFERRED_NATIVE_AXIS_HELIX_FEATURE_COUNT,
    ]);
    let explicitly_unresolved = tally.sum(&[
        key::TRANSFERRED_UNRESOLVED_DATUM_PLANE_FEATURE_COUNT,
        key::TRANSFERRED_UNRESOLVED_DATUM_COORDINATE_SYSTEM_FEATURE_COUNT,
        key::TRANSFERRED_UNRESOLVED_BOUNDARY_SURFACE_FEATURE_COUNT,
        key::TRANSFERRED_EXPLICITLY_UNRESOLVED_DRAFT_FEATURE_COUNT,
    ]);
    let typed = records.len() - tally.sum(&[key::TRANSFERRED_NATIVE_FEATURE_COUNT]);
    coverage.extend(tally.0);
    coverage.extend([
        (key::TRANSFERRED_FEATURE_COUNT, records.len()),
        (
            key::TRANSFERRED_FEATURE_RESULT_EDGE_COUNT,
            results.iter().map(|result| result.curves.len()).sum(),
        ),
        (
            key::TRANSFERRED_FEATURE_RESULT_TOPOLOGY_COUNT,
            results.len(),
        ),
        (key::TRANSFERRED_TYPED_FEATURE_COUNT, typed),
        (
            key::TRANSFERRED_GEOMETRY_GENERATOR_FEATURE_COUNT,
            geometry_generator_feature_count,
        ),
        (
            key::TRANSFERRED_EXPLICITLY_UNRESOLVED_FEATURE_COUNT,
            explicitly_unresolved,
        ),
        (key::TRANSFERRED_INCOMPLETE_SWEEP_FEATURE_COUNT, sweeps),
        (
            key::TRANSFERRED_INCOMPLETE_RECOGNIZED_FEATURE_COUNT,
            recognized,
        ),
        (
            key::TRANSFERRED_INCOMPLETE_SURFACE_OPERATION_FEATURE_COUNT,
            surface_operations,
        ),
        (
            key::TRANSFERRED_INCOMPLETE_OTHER_CONSTRUCTION_FEATURE_COUNT,
            other_constructions,
        ),
    ]);
}

fn tally_feature(tally: &mut Tally, scan: &ContainerScan, record: &FeatureRecord) {
    match &record.operation {
        Operation::DatumPlane(None) => {
            tally.count(key::TRANSFERRED_UNRESOLVED_DATUM_PLANE_FEATURE_COUNT);
        }
        Operation::CoordinateSystem(None) => {
            tally.count(key::TRANSFERRED_UNRESOLVED_DATUM_COORDINATE_SYSTEM_FEATURE_COUNT);
        }
        Operation::BoundaryBlend => {
            tally.count(key::TRANSFERRED_UNRESOLVED_BOUNDARY_SURFACE_FEATURE_COUNT);
        }
        Operation::Extrude(extrude) => tally.operation(
            key::TRANSFERRED_EXTRUDE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_EXTRUDE_FEATURE_COUNT,
            &[
                (
                    key::TRANSFERRED_UNRESOLVED_EXTRUDE_PROFILE_FEATURE_COUNT,
                    extrude.profile == Profile::Unread,
                ),
                (
                    key::TRANSFERRED_NATIVE_EXTRUDE_PROFILE_FEATURE_COUNT,
                    matches!(extrude.profile, Profile::Native(_)),
                ),
                (
                    key::TRANSFERRED_INCOMPLETE_EXTRUDE_TERMINATION_FEATURE_COUNT,
                    extrude.extent.is_none(),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_EXTRUDE_BOOLEAN_OPERATION_FEATURE_COUNT,
                    extrude.effect == Effect::Unread,
                ),
            ],
        ),
        Operation::Revolve(revolve) => tally.operation(
            key::TRANSFERRED_REVOLVE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_REVOLVE_FEATURE_COUNT,
            &[
                (
                    key::TRANSFERRED_UNRESOLVED_REVOLVE_PROFILE_FEATURE_COUNT,
                    revolve.profile == Profile::Unread,
                ),
                (
                    key::TRANSFERRED_NATIVE_REVOLVE_PROFILE_FEATURE_COUNT,
                    matches!(revolve.profile, Profile::Native(_)),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_REVOLVE_AXIS_FEATURE_COUNT,
                    revolve.axis.is_none(),
                ),
                (
                    key::TRANSFERRED_INCOMPLETE_REVOLVE_EXTENT_FEATURE_COUNT,
                    revolve.angle.is_none(),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_REVOLVE_BOOLEAN_OPERATION_FEATURE_COUNT,
                    revolve.effect == Effect::Unread,
                ),
            ],
        ),
        Operation::Hole(hole) => tally.operation(
            key::TRANSFERRED_HOLE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_HOLE_FEATURE_COUNT,
            &[
                (
                    key::TRANSFERRED_UNRESOLVED_HOLE_LOCATION_FEATURE_COUNT,
                    hole.placements.is_empty(),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_HOLE_FACE_SELECTION_FEATURE_COUNT,
                    hole.entry == Some(Operand::Unread),
                ),
                (
                    key::TRANSFERRED_NATIVE_HOLE_FACE_SELECTION_FEATURE_COUNT,
                    matches!(hole.entry, Some(Operand::Native(_))),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_HOLE_DIRECTION_FEATURE_COUNT,
                    !hole
                        .placements
                        .iter()
                        .any(|placement| matches!(placement, HolePlacement::Directed { .. })),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_HOLE_KIND_FEATURE_COUNT,
                    match hole.form {
                        HoleForm::Simple | HoleForm::Drilled { .. } => false,
                        HoleForm::Counterbore { diameter, depth } => {
                            diameter.is_none() || depth.is_none()
                        }
                        HoleForm::Unread => true,
                    },
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_HOLE_DIAMETER_FEATURE_COUNT,
                    hole.diameter.is_none(),
                ),
                (
                    key::TRANSFERRED_INCOMPLETE_HOLE_TERMINATION_FEATURE_COUNT,
                    hole.depth.is_none(),
                ),
            ],
        ),
        Operation::Round(round) => {
            let generates_surface =
                crate::identity::numbered_identity(record.id.as_str(), "creo:model:feature#")
                    .is_some_and(|feature_id| {
                        scan.surfaces
                            .rows
                            .iter()
                            .any(|row| row.feature_id == feature_id)
                    });
            let unread_radius = round.radius.is_none();
            tally.operation(
                key::TRANSFERRED_FILLET_FEATURE_COUNT,
                key::TRANSFERRED_INCOMPLETE_FILLET_FEATURE_COUNT,
                &[
                    (
                        key::TRANSFERRED_UNRESOLVED_FILLET_EDGE_SELECTION_FEATURE_COUNT,
                        round.edges == Operand::Unread,
                    ),
                    (
                        key::TRANSFERRED_NATIVE_FILLET_EDGE_SELECTION_FEATURE_COUNT,
                        matches!(round.edges, Operand::Native(_)),
                    ),
                    (
                        key::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_FEATURE_COUNT,
                        unread_radius,
                    ),
                    (
                        key::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_WITHOUT_GENERATED_SURFACE_FEATURE_COUNT,
                        unread_radius && !generates_surface,
                    ),
                    (
                        key::TRANSFERRED_UNRESOLVED_FILLET_RADIUS_WITH_GENERATED_SURFACE_FEATURE_COUNT,
                        unread_radius && generates_surface,
                    ),
                ],
            );
        }
        Operation::Chamfer(chamfer) => tally.operation(
            key::TRANSFERRED_CHAMFER_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_CHAMFER_FEATURE_COUNT,
            &[
                (
                    key::TRANSFERRED_UNRESOLVED_CHAMFER_EDGE_SELECTION_FEATURE_COUNT,
                    chamfer.edges == Operand::Unread,
                ),
                (
                    key::TRANSFERRED_NATIVE_CHAMFER_EDGE_SELECTION_FEATURE_COUNT,
                    matches!(chamfer.edges, Operand::Native(_)),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_CHAMFER_SPEC_FEATURE_COUNT,
                    chamfer.distance.is_none(),
                ),
            ],
        ),
        // The decoder reads no faces, pull direction, angle or sense of a
        // draft.
        Operation::Draft { neutral } => tally.operation(
            key::TRANSFERRED_DRAFT_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_DRAFT_FEATURE_COUNT,
            &[
                (
                    key::TRANSFERRED_UNRESOLVED_DRAFT_FACE_SELECTION_FEATURE_COUNT,
                    true,
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_DRAFT_NEUTRAL_PLANE_FEATURE_COUNT,
                    *neutral == Operand::Unread,
                ),
                (
                    key::TRANSFERRED_NATIVE_DRAFT_NEUTRAL_PLANE_FEATURE_COUNT,
                    matches!(neutral, Operand::Native(_)),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_DRAFT_DIRECTION_FEATURE_COUNT,
                    true,
                ),
                (key::TRANSFERRED_UNRESOLVED_DRAFT_ANGLE_FEATURE_COUNT, true),
                (
                    key::TRANSFERRED_UNRESOLVED_DRAFT_OUTWARD_FEATURE_COUNT,
                    true,
                ),
            ],
        ),
        Operation::Fill(boundary) => tally.operation(
            key::TRANSFERRED_FILLED_SURFACE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_FILLED_SURFACE_FEATURE_COUNT,
            &[(
                key::TRANSFERRED_UNRESOLVED_FILLED_SURFACE_BOUNDARY_FEATURE_COUNT,
                *boundary == FillBoundary::Unread,
            )],
        ),
        Operation::Merge { faces } => tally.operation(
            key::TRANSFERRED_KNIT_SURFACE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_KNIT_SURFACE_FEATURE_COUNT,
            &[
                (
                    key::TRANSFERRED_UNRESOLVED_KNIT_SURFACE_FACES_FEATURE_COUNT,
                    *faces == Operand::Unread,
                ),
                (
                    key::TRANSFERRED_NATIVE_KNIT_SURFACE_FACES_FEATURE_COUNT,
                    matches!(faces, Operand::Native(_)),
                ),
            ],
        ),
        Operation::Thicken(thicken) => tally.operation(
            key::TRANSFERRED_THICKEN_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_THICKEN_FEATURE_COUNT,
            &[
                (
                    key::TRANSFERRED_UNRESOLVED_THICKEN_FACES_FEATURE_COUNT,
                    matches!(thicken.faces, Operand::Unread | Operand::Native(_)),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_THICKEN_THICKNESS_FEATURE_COUNT,
                    thicken.offset.is_none(),
                ),
                (
                    key::TRANSFERRED_UNRESOLVED_THICKEN_SIDE_FEATURE_COUNT,
                    thicken.offset.is_none(),
                ),
            ],
        ),
        // The decoder reads no operand of an intersection or a mirror.
        Operation::Intersect => {
            tally.count(key::TRANSFERRED_SECTION_SHAPE_FEATURE_COUNT);
            tally.count(key::TRANSFERRED_INCOMPLETE_SECTION_SHAPE_FEATURE_COUNT);
        }
        Operation::Mirror => tally.operation(
            key::TRANSFERRED_PATTERN_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_PATTERN_FEATURE_COUNT,
            &[
                (key::TRANSFERRED_UNRESOLVED_PATTERN_SEED_FEATURE_COUNT, true),
                (
                    key::TRANSFERRED_UNRESOLVED_PATTERN_TRANSFORM_FEATURE_COUNT,
                    true,
                ),
            ],
        ),
        Operation::Helix(Helix {
            axis: HelixAxis::Native { .. },
            ..
        }) => tally.count(key::TRANSFERRED_NATIVE_AXIS_HELIX_FEATURE_COUNT),
        Operation::CurveEquation { .. } | Operation::Native { .. } => {
            tally.count(key::TRANSFERRED_NATIVE_FEATURE_COUNT);
        }
        Operation::Sketch(_)
        | Operation::Section(_)
        | Operation::DatumPlane(Some(_))
        | Operation::CoordinateSystem(Some(_))
        | Operation::StoredGeometry
        | Operation::TreeNode(_)
        | Operation::Helix(Helix {
            axis: HelixAxis::Placed { .. },
            ..
        }) => {}
    }
}

#[derive(Default)]
pub(in crate::decode::build) struct TorusParameterCoverage {
    pub(super) radius_overrides: usize,
    pub(super) replayed_minor_radii: usize,
    pub(super) outline_extents: usize,
    pub(super) five_coordinate_envelopes: usize,
    pub(super) split_coordinate_envelopes: usize,
}

pub(super) fn torus_parameter_coverage(scan: &ContainerScan) -> TorusParameterCoverage {
    let rows = scan.surfaces.parameters.iter().filter_map(|record| {
        crate::surface::unique_surface_row(&scan.surfaces.rows, record.surface_id)
            .map(|row| (record, row))
    });
    TorusParameterCoverage {
        radius_overrides: rows
            .clone()
            .filter(|(record, _)| record.torus_radius_overrides().is_some())
            .count(),
        replayed_minor_radii: rows
            .clone()
            .filter(|(record, row)| replayed_torus_minor_radius(scan, row, record).is_some())
            .count(),
        outline_extents: rows
            .clone()
            .filter(|(record, _)| record.torus_outline_frame().is_some())
            .count(),
        five_coordinate_envelopes: rows
            .clone()
            .filter(|(record, _)| record.type26_five_coordinate_envelope().is_some())
            .count(),
        split_coordinate_envelopes: rows
            .filter(|(record, _)| record.type26_split_coordinate_envelope().is_some())
            .count(),
    }
}

#[derive(Default)]
pub(super) struct LegacyNumericCoverage {
    pub(super) scalars: usize,
    pub(super) arrays: usize,
    pub(super) elements: usize,
}

pub(super) fn legacy_numeric_coverage<K, T>(
    records: &[crate::legacy::ValueRecord<K>],
) -> Result<LegacyNumericCoverage, CodecError>
where
    K: crate::legacy::LegacyCode<Payload = crate::legacy::NumericPayload<T>>,
{
    let mut counts = LegacyNumericCoverage::default();
    for record in records {
        match record.payload {
            crate::legacy::NumericPayload::Scalar { .. } => counts.scalars += 1,
            crate::legacy::NumericPayload::Array(_)
            | crate::legacy::NumericPayload::Empty { .. } => {
                counts.arrays += 1;
            }
        }
        counts.elements = counts
            .elements
            .checked_add(record.payload.element_count())
            .ok_or_else(|| CodecError::malformed("Creo legacy numeric element count overflows"))?;
    }
    Ok(counts)
}

#[cfg(test)]
mod tests;
