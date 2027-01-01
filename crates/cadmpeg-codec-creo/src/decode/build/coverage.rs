// SPDX-License-Identifier: Apache-2.0
//! Decode-coverage counters for transferred features and numeric carriers.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::decode::CoverageKey;
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::coverage as key;
use crate::loss::CreoLossCode;

use super::super::feature_history::round::replayed_torus_minor_radius;
use super::super::feature_record::FeatureRecord;
use super::super::operation::{
    Edges, Effect, Extrude, Faces, FillBoundary, Helix, HelixAxis, HoleExtent, HoleForm,
    HolePlacement, Operand, Operation, Profile, Revolve, Travel,
};

const FEATURE_KEYS: [CoverageKey; 77] = [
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
    key::TRANSFERRED_INCOMPLETE_PATH_SWEEP_FEATURE_COUNT,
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

/// The losses of each feature counter that stands for unread source semantics.
const FEATURE_LOSSES: [(CreoLossCode, &str, &[CoverageKey]); 7] = [
    (
        CreoLossCode::FeatureSweepIncomplete,
        "Profile sweep features retain incomplete required construction operands",
        &[
            key::TRANSFERRED_INCOMPLETE_EXTRUDE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_REVOLVE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_PATH_SWEEP_FEATURE_COUNT,
        ],
    ),
    (
        CreoLossCode::FeatureDatumPlaneUnplaced,
        "Datum plane features state no placed plane: no unique owned plane row, active datum \
         outline, or complete local system fixes their origin and normal, so their parent \
         references stay unread",
        &[key::TRANSFERRED_UNRESOLVED_DATUM_PLANE_FEATURE_COUNT],
    ),
    (
        CreoLossCode::FeatureSurfaceOperationIncomplete,
        "Surface construction features retain incomplete required operands",
        &[
            key::TRANSFERRED_INCOMPLETE_FILLED_SURFACE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_KNIT_SURFACE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_THICKEN_FEATURE_COUNT,
        ],
    ),
    (
        CreoLossCode::FeatureConstructionIncomplete,
        "Construction features retain unresolved neutral operands",
        &[
            key::TRANSFERRED_INCOMPLETE_SECTION_SHAPE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_PATTERN_FEATURE_COUNT,
            key::TRANSFERRED_NATIVE_AXIS_HELIX_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_OTHER_CONSTRUCTION_FEATURE_COUNT,
        ],
    ),
    (
        CreoLossCode::FeatureRecognizedIncomplete,
        "Recognized non-sweep features retain incomplete required construction operands",
        &[
            key::TRANSFERRED_INCOMPLETE_HOLE_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_FILLET_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_CHAMFER_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_DRAFT_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_RECOGNIZED_FEATURE_COUNT,
        ],
    ),
    (
        CreoLossCode::FeatureNativeSemantics,
        "Features retain only source-native semantics",
        &[key::TRANSFERRED_NATIVE_FEATURE_COUNT],
    ),
    (
        CreoLossCode::FeatureConstructionUnresolved,
        "Typed features retain an explicitly unresolved model-space construction",
        &[
            key::TRANSFERRED_UNRESOLVED_DATUM_PLANE_FEATURE_COUNT,
            key::TRANSFERRED_UNRESOLVED_DATUM_COORDINATE_SYSTEM_FEATURE_COUNT,
            key::TRANSFERRED_UNRESOLVED_BOUNDARY_SURFACE_FEATURE_COUNT,
            key::TRANSFERRED_EXPLICITLY_UNRESOLVED_DRAFT_FEATURE_COUNT,
        ],
    ),
];

struct Tally {
    feature: String,
    named: BTreeMap<CoverageKey, Vec<String>>,
}

impl Tally {
    fn new() -> Self {
        Self {
            feature: String::new(),
            named: FEATURE_KEYS
                .into_iter()
                .map(|key| (key, Vec::new()))
                .collect(),
        }
    }

    fn count(&mut self, key: CoverageKey) {
        self.named
            .entry(key)
            .or_default()
            .push(self.feature.clone());
    }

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

    fn mark_incomplete(&mut self, key: CoverageKey, holds: bool) {
        if holds
            && self
                .named
                .get(&key)
                .is_none_or(|names| names.last() != Some(&self.feature))
        {
            self.count(key);
        }
    }

    fn names(&self, keys: &[CoverageKey]) -> Vec<String> {
        keys.iter()
            .filter_map(|key| self.named.get(key))
            .flatten()
            .cloned()
            .collect()
    }
}

pub(super) fn collect_feature_coverage(
    scan: &ContainerScan,
    ir: &CadIr,
    records: &[FeatureRecord],
    geometry_generator_feature_count: usize,
    coverage: &mut cadmpeg_ir::report::decode::Coverage,
    losses: &mut Vec<LossNote>,
) {
    let mut tally = Tally::new();
    let projected = ir
        .design
        .features
        .iter()
        .map(|f| (&f.id, &f.definition.operation))
        .collect::<BTreeMap<_, _>>();
    for record in records {
        tally.feature = record.id.to_string();
        match projected.get(&record.id) {
            Some(FeatureOperation::Datum(datum)) => match &datum.element {
                DatumElement::Plane(plane) if plane.resolved.is_none() => {
                    tally.count(key::TRANSFERRED_UNRESOLVED_DATUM_PLANE_FEATURE_COUNT);
                }
                DatumElement::Frame(frame) if frame.resolved.is_none() => {
                    tally.count(key::TRANSFERRED_UNRESOLVED_DATUM_COORDINATE_SYSTEM_FEATURE_COUNT);
                }
                _ => {}
            },
            Some(FeatureOperation::Sketch(_)) => {}
            _ => tally_feature(&mut tally, scan, record),
        }
    }
    let [sweeps, _, surface_operations, other_constructions, recognized, _, unresolved] =
        FEATURE_LOSSES.map(|(code, text, keys)| {
            let names = tally.names(keys);
            losses.extend(code.notes_about(text, &names));
            names.len()
        });
    let typed = records
        .iter()
        .filter(|record| {
            matches!(
                projected.get(&record.id),
                Some(FeatureOperation::Datum(_) | FeatureOperation::Sketch(_))
            ) || !matches!(
                record.operation,
                Operation::CurveEquation { .. } | Operation::Native { .. }
            )
        })
        .count();
    coverage.extend(
        tally
            .named
            .into_iter()
            .map(|(key, names)| (key, names.len())),
    );
    coverage.extend([
        (key::TRANSFERRED_FEATURE_COUNT, records.len()),
        (key::TRANSFERRED_TYPED_FEATURE_COUNT, typed),
        (
            key::TRANSFERRED_GEOMETRY_GENERATOR_FEATURE_COUNT,
            geometry_generator_feature_count,
        ),
        (
            key::TRANSFERRED_EXPLICITLY_UNRESOLVED_FEATURE_COUNT,
            unresolved,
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

pub(in crate::decode::build) fn extrude_incomplete(extrude: &Extrude) -> bool {
    !matches!(
        extrude.travel,
        Travel::Vector(vector)
            if cadmpeg_ir::scalar::UnitVector3::normalized_nonzero(vector.into()).is_some()
    ) || !extrude.measured_from_section
        || extrude.extent.is_none()
        || extrude.effect == Effect::Unread
        || extrude.solid.is_none()
}

pub(in crate::decode::build) fn revolve_incomplete(revolve: &Revolve) -> bool {
    revolve.axis.is_none()
        || revolve.angle.is_none()
        || revolve.effect == Effect::Unread
        || revolve.solid.is_none()
}

pub(in crate::decode::build) fn edge_dressup_incomplete(
    edges: &Edges,
    length: Option<cadmpeg_ir::scalar::PositiveLength>,
) -> bool {
    *edges == Edges::Unread || edges.is_native() || length.is_none()
}

pub(in crate::decode::build) fn shell_incomplete(
    removed: &Faces,
    thickness: Option<cadmpeg_ir::scalar::PositiveLength>,
    side: Option<&cadmpeg_ir::design::options::WallSide>,
) -> bool {
    *removed == Faces::Unread || removed.is_native() || thickness.is_none() || side.is_none()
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
        Operation::Extrude(extrude) => {
            tally.operation(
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
                        key::TRANSFERRED_INCOMPLETE_EXTRUDE_START_FEATURE_COUNT,
                        !extrude.measured_from_section,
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
            );
            tally.mark_incomplete(
                key::TRANSFERRED_INCOMPLETE_EXTRUDE_FEATURE_COUNT,
                extrude_incomplete(extrude),
            );
        }
        Operation::Revolve(revolve) => {
            tally.operation(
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
            );
            tally.mark_incomplete(
                key::TRANSFERRED_INCOMPLETE_REVOLVE_FEATURE_COUNT,
                revolve_incomplete(revolve),
            );
        }
        // The orientation of the section along the path is unread in each sweep.
        Operation::Sweep(_) => {
            tally.count(key::TRANSFERRED_INCOMPLETE_PATH_SWEEP_FEATURE_COUNT);
        }
        Operation::Hole(hole) => {
            tally.operation(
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
                        hole.depth.is_none() && hole.extent != HoleExtent::ThroughAll,
                    ),
                ],
            );
            tally.mark_incomplete(key::TRANSFERRED_INCOMPLETE_HOLE_FEATURE_COUNT, true);
        }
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
                        round.edges.is_native(),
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
            tally.mark_incomplete(
                key::TRANSFERRED_INCOMPLETE_FILLET_FEATURE_COUNT,
                edge_dressup_incomplete(&round.edges, round.radius),
            );
        }
        Operation::Chamfer(chamfer) => {
            tally.operation(
                key::TRANSFERRED_CHAMFER_FEATURE_COUNT,
                key::TRANSFERRED_INCOMPLETE_CHAMFER_FEATURE_COUNT,
                &[
                    (
                        key::TRANSFERRED_UNRESOLVED_CHAMFER_EDGE_SELECTION_FEATURE_COUNT,
                        chamfer.edges == Operand::Unread,
                    ),
                    (
                        key::TRANSFERRED_NATIVE_CHAMFER_EDGE_SELECTION_FEATURE_COUNT,
                        chamfer.edges.is_native(),
                    ),
                    (
                        key::TRANSFERRED_UNRESOLVED_CHAMFER_SPEC_FEATURE_COUNT,
                        chamfer.distance.is_none(),
                    ),
                ],
            );
            tally.mark_incomplete(
                key::TRANSFERRED_INCOMPLETE_CHAMFER_FEATURE_COUNT,
                edge_dressup_incomplete(&chamfer.edges, chamfer.distance),
            );
        }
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
                    faces.is_native(),
                ),
            ],
        ),
        Operation::Thicken(thicken) => {
            tally.operation(
                key::TRANSFERRED_THICKEN_FEATURE_COUNT,
                key::TRANSFERRED_INCOMPLETE_THICKEN_FEATURE_COUNT,
                &[
                    (
                        key::TRANSFERRED_UNRESOLVED_THICKEN_FACES_FEATURE_COUNT,
                        thicken.faces == Operand::Unread || thicken.faces.is_native(),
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
            );
            tally.mark_incomplete(key::TRANSFERRED_INCOMPLETE_THICKEN_FEATURE_COUNT, true);
        }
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
        Operation::MirrorCopy(copy) => tally.operation(
            key::TRANSFERRED_PATTERN_FEATURE_COUNT,
            key::TRANSFERRED_INCOMPLETE_PATTERN_FEATURE_COUNT,
            &[(
                key::TRANSFERRED_UNRESOLVED_PATTERN_TRANSFORM_FEATURE_COUNT,
                copy.plane.is_none(),
            )],
        ),
        Operation::Helix(Helix {
            axis: HelixAxis::Native { .. },
            ..
        }) => tally.count(key::TRANSFERRED_NATIVE_AXIS_HELIX_FEATURE_COUNT),
        Operation::CurveEquation { .. } | Operation::Native { .. } => {
            tally.count(key::TRANSFERRED_NATIVE_FEATURE_COUNT);
        }
        Operation::Shell {
            removed,
            thickness,
            side,
            ..
        } => {
            if shell_incomplete(removed, *thickness, side.as_ref()) {
                tally.count(key::TRANSFERRED_INCOMPLETE_RECOGNIZED_FEATURE_COUNT);
            }
        }
        Operation::Flange { .. } | Operation::Wall { .. } => {
            tally.count(key::TRANSFERRED_INCOMPLETE_OTHER_CONSTRUCTION_FEATURE_COUNT);
        }
        Operation::Sketch(_)
        | Operation::DatumPlane(Some(_))
        | Operation::CoordinateSystem(Some(_))
        | Operation::StoredGeometry
        | Operation::ClassStep(_)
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
    let unique_rows = crate::uniqueness::UniqueById::new(&scan.surfaces.rows, |row| row.id);
    let rows = scan
        .surfaces
        .parameters
        .iter()
        .filter_map(|record| Some((record, unique_rows.get(record.surface_id)?)));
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
            crate::legacy::NumericPayload::Scalar { .. } => {
                counts.scalars = counts.scalars.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("Creo legacy numeric scalar count overflows")
                })?;
            }
            crate::legacy::NumericPayload::Array(_)
            | crate::legacy::NumericPayload::Empty { .. } => {
                counts.arrays = counts.arrays.checked_add(1_usize).ok_or_else(|| {
                    CodecError::malformed("Creo legacy numeric array count overflows")
                })?;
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
mod tests {
    use super::{collect_feature_coverage, CadIr, FeatureRecord, Operation};
    use crate::loss::CreoLossCode;

    #[test]
    fn projected_datums_define_coverage_and_unplaced_losses() {
        use cadmpeg_ir::design::construction::{Construction, PlaneValue};
        use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
        use cadmpeg_ir::design::ops::datum::{Datum, DatumElement};
        use cadmpeg_ir::math::Point3;
        use cadmpeg_ir::report::decode::Coverage;
        use cadmpeg_ir::scalar::{FinitePoint3, UnitVector3};
        for placed in [false, true] {
            for operation in [
                Operation::DatumPlane(None),
                Operation::Native {
                    kind: "datum".into(),
                },
            ] {
                let record = FeatureRecord::new(
                    cadmpeg_ir::design::ids::FeatureId::mint("creo:model:feature#4").unwrap(),
                    operation,
                );
                let resolved = placed.then_some(PlaneValue {
                    origin: FinitePoint3::new(Point3::new(0., 0., 0.)).unwrap(),
                    normal: UnitVector3::Z_AXIS,
                    x_axis: UnitVector3::X_AXIS,
                });
                let mut ir = CadIr::empty();
                ir.design.features.push(Feature::new(
                    record.id.clone(),
                    FeatureDefinition::new(FeatureOperation::Datum(Box::new(Datum::new(
                        DatumElement::Plane(Construction::new(Vec::new(), resolved)),
                    )))),
                ));
                let mut coverage = Coverage::default();
                let mut losses = Vec::new();
                collect_feature_coverage(
                    &crate::test_support::empty_container_scan(),
                    &ir,
                    &[record],
                    0,
                    &mut coverage,
                    &mut losses,
                );
                for key in [
                    crate::coverage::TRANSFERRED_UNRESOLVED_DATUM_PLANE_FEATURE_COUNT,
                    crate::coverage::TRANSFERRED_EXPLICITLY_UNRESOLVED_FEATURE_COUNT,
                ] {
                    assert_eq!(coverage.get(key.as_str()), Some(&usize::from(!placed)));
                }
                assert_eq!(
                    coverage.get(crate::coverage::TRANSFERRED_NATIVE_FEATURE_COUNT.as_str()),
                    Some(&0)
                );
                assert_eq!(
                    coverage.get(crate::coverage::TRANSFERRED_TYPED_FEATURE_COUNT.as_str()),
                    Some(&1)
                );
                assert_eq!(
                    losses
                        .iter()
                        .any(|l| l.code == CreoLossCode::FeatureDatumPlaneUnplaced.kind()),
                    !placed
                );
                assert_eq!(
                    losses
                        .iter()
                        .any(|l| l.code == CreoLossCode::FeatureConstructionUnresolved.kind()),
                    !placed
                );
                assert!(!losses
                    .iter()
                    .any(|l| l.code == CreoLossCode::FeatureNativeSemantics.kind()));
            }
        }
    }

    #[test]
    fn a_native_record_projected_as_a_sketch_counts_as_typed() {
        use cadmpeg_ir::design::feature::{Feature, FeatureDefinition, FeatureOperation};
        let record = FeatureRecord::new(
            cadmpeg_ir::design::ids::FeatureId::mint("creo:model:feature#4").unwrap(),
            Operation::Native {
                kind: "Native Feature".into(),
            },
        );
        for sketched in [false, true] {
            let mut ir = CadIr::empty();
            if sketched {
                ir.design.features.push(Feature::new(
                    record.id.clone(),
                    FeatureDefinition::new(FeatureOperation::Sketch(
                        cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#917").unwrap(),
                    )),
                ));
            }
            let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
            let mut losses = Vec::new();
            collect_feature_coverage(
                &crate::test_support::empty_container_scan(),
                &ir,
                std::slice::from_ref(&record),
                0,
                &mut coverage,
                &mut losses,
            );
            assert_eq!(
                coverage.get(crate::coverage::TRANSFERRED_NATIVE_FEATURE_COUNT.as_str()),
                Some(&usize::from(!sketched))
            );
            assert_eq!(
                coverage.get(crate::coverage::TRANSFERRED_TYPED_FEATURE_COUNT.as_str()),
                Some(&usize::from(sketched))
            );
            assert_eq!(
                losses
                    .iter()
                    .any(|l| l.code == CreoLossCode::FeatureNativeSemantics.kind()),
                !sketched
            );
        }
    }

    #[test]
    fn a_feature_loss_names_its_features() {
        let records = [
            ("creo:model:feature#4", Operation::DatumPlane(None)),
            ("creo:model:feature#6", Operation::Intersect),
            ("creo:model:feature#7", Operation::StoredGeometry),
        ]
        .map(|(id, operation)| {
            FeatureRecord::new(
                cadmpeg_ir::design::ids::FeatureId::mint(id).expect("feature id"),
                operation,
            )
        });
        let mut losses = Vec::new();
        collect_feature_coverage(
            &crate::test_support::empty_container_scan(),
            &CadIr::empty(),
            &records,
            0,
            &mut cadmpeg_ir::report::decode::Coverage::default(),
            &mut losses,
        );
        let named = losses
            .iter()
            .map(|loss| {
                let (_, names) = loss.message.rsplit_once(": ").expect("names");
                (loss.code.clone(), names)
            })
            .collect::<Vec<_>>();
        assert_eq!(
            named,
            [
                (
                    CreoLossCode::FeatureDatumPlaneUnplaced.kind(),
                    "creo:model:feature#4"
                ),
                (
                    CreoLossCode::FeatureConstructionIncomplete.kind(),
                    "creo:model:feature#6"
                ),
                (
                    CreoLossCode::FeatureConstructionUnresolved.kind(),
                    "creo:model:feature#4"
                ),
            ]
        );
    }

    #[test]
    fn incomplete_shell_wall_and_flange_increment_incomplete_feature_coverage() {
        let records = [
            (
                "creo:model:feature#10",
                Operation::Shell {
                    removed: crate::decode::operation::Faces::Unread,
                    removed_from_reference: false,
                    thickness: None,
                    side: None,
                },
            ),
            (
                "creo:model:feature#11",
                Operation::Wall {
                    profile: crate::decode::operation::Profile::Unread,
                    thickness: None,
                },
            ),
            ("creo:model:feature#12", Operation::Flange { angle: None }),
        ]
        .map(|(id, operation)| {
            FeatureRecord::new(
                cadmpeg_ir::design::ids::FeatureId::mint(id).expect("feature id"),
                operation,
            )
        });
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        let mut losses = Vec::new();
        collect_feature_coverage(
            &crate::test_support::empty_container_scan(),
            &CadIr::empty(),
            &records,
            0,
            &mut coverage,
            &mut losses,
        );
        let incomplete_total = coverage
            .get(crate::coverage::TRANSFERRED_INCOMPLETE_RECOGNIZED_FEATURE_COUNT.as_str())
            .copied()
            .unwrap_or(0)
            + coverage
                .get(
                    crate::coverage::TRANSFERRED_INCOMPLETE_SURFACE_OPERATION_FEATURE_COUNT
                        .as_str(),
                )
                .copied()
                .unwrap_or(0)
            + coverage
                .get(
                    crate::coverage::TRANSFERRED_INCOMPLETE_OTHER_CONSTRUCTION_FEATURE_COUNT
                        .as_str(),
                )
                .copied()
                .unwrap_or(0);
        assert_eq!(incomplete_total, 3);
    }

    #[test]
    fn a_through_all_hole_without_a_depth_states_its_termination() {
        use crate::decode::operation::{Hole, HoleExtent, HoleForm};
        let termination = |extent| {
            let record = FeatureRecord::new(
                cadmpeg_ir::design::ids::FeatureId::mint("creo:model:feature#10")
                    .expect("feature id"),
                Operation::Hole(Hole {
                    entry: None,
                    placements: Vec::new(),
                    direction_from_axis: false,
                    form: HoleForm::Simple,
                    diameter: None,
                    depth: None,
                    flat_bottom: false,
                    extent,
                }),
            );
            let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
            collect_feature_coverage(
                &crate::test_support::empty_container_scan(),
                &CadIr::empty(),
                &[record],
                0,
                &mut coverage,
                &mut Vec::new(),
            );
            coverage
                .get(
                    crate::coverage::TRANSFERRED_INCOMPLETE_HOLE_TERMINATION_FEATURE_COUNT.as_str(),
                )
                .copied()
                .unwrap_or(0)
        };
        assert_eq!(termination(HoleExtent::ThroughAll), 0);
        assert_eq!(termination(HoleExtent::Stored), 1);
    }

    #[test]
    fn extrude_without_direction_and_thicken_count_as_incomplete() {
        use crate::decode::operation::{
            Effect, Extrude, ExtrudeExtent, Faces, Profile, Thicken, Travel,
        };
        let records = [
            (
                "creo:model:feature#20",
                Operation::Extrude(Extrude {
                    measured_from_section: true,
                    profile: Profile::Sketch(
                        cadmpeg_ir::design::ids::SketchId::mint("creo:model:sketch#1".to_owned())
                            .expect("sketch id"),
                    ),
                    travel: Travel::Unread,
                    extent: Some(ExtrudeExtent::ThroughAll),
                    effect: Effect::NewBody,
                    solid: Some(cadmpeg_ir::design::options::BodyForm::Solid),
                }),
            ),
            (
                "creo:model:feature#21",
                Operation::Thicken(Thicken {
                    faces: Faces::Generated {
                        entities: vec![(
                            cadmpeg_ir::design::ids::FeatureId::mint(
                                "creo:model:feature#1".to_owned(),
                            )
                            .expect("feature id"),
                            2,
                        )],
                        native: cadmpeg_core::text::NonBlankString::new(
                            "creo:allfeatur:srf#2".to_owned(),
                        )
                        .expect("native"),
                    },
                    offset: Some((
                        cadmpeg_ir::scalar::PositiveLength::new(1.0).expect("offset"),
                        crate::decode::operation::ThickenSide::Forward,
                    )),
                }),
            ),
        ]
        .map(|(id, operation)| {
            FeatureRecord::new(
                cadmpeg_ir::design::ids::FeatureId::mint(id).expect("feature id"),
                operation,
            )
        });
        let mut coverage = cadmpeg_ir::report::decode::Coverage::default();
        let mut losses = Vec::new();
        collect_feature_coverage(
            &crate::test_support::empty_container_scan(),
            &CadIr::empty(),
            &records,
            0,
            &mut coverage,
            &mut losses,
        );
        assert_eq!(
            coverage
                .get(crate::coverage::TRANSFERRED_INCOMPLETE_EXTRUDE_FEATURE_COUNT.as_str())
                .copied()
                .unwrap_or(0),
            1
        );
        assert_eq!(
            coverage
                .get(crate::coverage::TRANSFERRED_INCOMPLETE_THICKEN_FEATURE_COUNT.as_str())
                .copied()
                .unwrap_or(0),
            1
        );
    }
}
