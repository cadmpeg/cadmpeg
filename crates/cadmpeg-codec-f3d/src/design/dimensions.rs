// SPDX-License-Identifier: Apache-2.0
//! Project dimension constraint relations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::design::curve_offset::{
    curve_offset, line_or_arc_offset, offset_of_pairs, parallel_line_offset, CurveOffset, Round,
};
use crate::design::decode::dimension_frames::typed::is_outside_each_payload;
use crate::design::geometry::{point_on_sketch_curve, sketch_entity_endpoints};
use crate::design::index_by_stream_record;
use crate::design::parameters::{design_dimension_unit, design_length};
use crate::design::sketches::{
    AngleSweep, NativeOperandField, SketchAxis, SketchConstraintDefinition, SketchGeometry,
    SketchNativeOperand, SpatialSketchConstraint, SpatialSketchConstraintDefinition,
    SpatialSketchEntityPair, SpatialSketchGeometry,
};
use crate::design::solved_relation::{
    coordinate_resolution, midpoint_relation, points_close, spatial_points_close, spatial_relation,
    tangent, MidpointCarrier, SolvedCoordinates,
};
use crate::layout::sketch_item_dimension_frame_angular as angular_measurement;
use crate::layout::sketch_item_dimension_frame_linear as linear_measurement;
use crate::layout::sketch_item_dimension_frame_radial as radial_measurement;
use crate::layout::sketch_item_dimension_frame_tangent as tangent_measurement;
use crate::layout::sketch_item_dimension_frame_text as text_frame;
use cadmpeg_core::decode::exactly_one;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::property_block::PropertyBlock;
use cadmpeg_f3d_native::history_records::fast_map::FastMap;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::{
    dimensions::{
        DesignDimensionAnnotationFrame, DesignDimensionLocusGroup, DesignDimensionLocusPair,
        DesignDimensionRecipeRecord,
    },
    parameters::{
        DesignParameter, DesignParameterCompanion, DesignParameterKind, DesignParameterOwner,
    },
    sketch_geometry::{SketchCurveGeometry, SketchCurveIdentity, SketchPoint},
    sketch_placement::DesignSketchPlacement,
    sketch_relations::{SketchConstraintKind, SketchRelation, SketchRelationOperand},
};
use cadmpeg_ir::design::ids::{
    ParameterId, SketchEntityId, SketchId, SpatialSketchEntityId, SpatialSketchId,
};
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, RadialMeasure};
use cadmpeg_ir::design::sketch_measure::{Residual, Shape, Straight};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::scalar::scalar_close;
use cadmpeg_ir::scalar::FinitePoint3;
use cadmpeg_ir::topology::sameness::ParameterRelation;
use cadmpeg_ir::topology::Sense;

use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap, HashSet};
use std::sync::Arc;

pub(super) mod measure;

use measure::{
    angle_matches, angle_tolerance, linear_measurement_matches, separated_by, separation,
};

const ANGULAR_DIMENSION_KIND: &str = "Angular Dimension";

/// Native property that holds which side of a circular curve a dimension
/// measures to.
const TANGENT_SIDE: &str = "tangent_side";
const TANGENT_DIMENSION_KIND: &str = "Tangent Dimension";

const DRIVEN_TEXT_STYLE: u8 = 1;

pub(super) use crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE as MM_PER_CM;

const DIMENSION_INSTANCE_NAME: &str = "instance_name";

fn dimension_instance_properties(parameter: &DesignParameter) -> BTreeMap<String, String> {
    let instance_name = parameter.source_kind_str();
    if parameter.dimension_kind().as_str() == instance_name {
        return BTreeMap::new();
    }
    BTreeMap::from([(DIMENSION_INSTANCE_NAME.to_owned(), instance_name.to_owned())])
}

fn dimension_constraint(
    id: cadmpeg_ir::design::ids::SketchConstraintId,
    sketch: cadmpeg_ir::design::ids::SketchId,
    definition: crate::design::sketches::SketchConstraintDefinition,
    driving: Option<bool>,
    native_ref: String,
) -> crate::design::sketches::SketchConstraint {
    crate::design::sketches::SketchConstraint {
        id,
        sketch,
        definition,
        driving,
        native_ref: Some(native_ref),
    }
}

fn dimension_entity_ids_distinct(entities: &[&crate::design::sketches::SketchEntity]) -> bool {
    let mut unique = HashSet::new();
    for entity in entities {
        if unique.contains(entity.id()) {
            return false;
        }
        unique.insert(entity.id());
    }
    true
}

const EPS_DIMENSIONS_SPATIAL_COUNTED_OFFSET_DIMENSION_DEFINITION_E9: f64 = 1.0e-9;
const EPS_DIMENSIONS_ANNOTATION_OFFSET_DIMENSION_DEFINITION_E9: f64 = 1.0e-9;
const EPS_DIMENSIONS_RADIAL_LOCUS_DIMENSION_DEFINITION_E9: f64 = 1.0e-9;
const EPS_DIMENSIONS_RADIAL_EXTENSION_ANNOTATION_GROUP_E12: f64 = 1.0e-12;
const EPS_DIMENSIONS_RECIPE_EXTENSION_POINT_DIMENSION_E9: f64 = 1.0e-9;
const EPS_DIMENSIONS_COUNTED_ROLE_RELATION_AT_TOLERANCE_E12: f64 = 1.0e-12;
const EPS_DIMENSIONS_COUNTED_ROLE_RELATION_AT_TOLERANCE_E9: f64 = 1.0e-9;
const EPS_DIMENSIONS_EXACT_EQUAL_SIZE_E12: f64 = 1.0e-12;
const EPS_DIMENSIONS_EXACT_COUNTED_DIMENSION_RELATION_E9: f64 = 1.0e-9;
const EPS_DIMENSIONS_REFLECTED_GEOMETRY_MATCHES_E9: f64 = 1.0e-9;
const EPS_DIMENSIONS_SKETCH_NORMAL_SIGN_E9: f64 = 1.0e-9;

pub(crate) struct DimensionConstraintInputs<'a> {
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) parameters: &'a [DesignParameter],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) pairs: &'a [DesignDimensionLocusPair],
    pub(crate) groups: &'a [DesignDimensionLocusGroup],
    pub(crate) annotation_frames: &'a [DesignDimensionAnnotationFrame],
    pub(crate) null_pairs: &'a [DesignDimensionLocusPair],
    pub(crate) companions: &'a [DesignParameterCompanion],
    pub(crate) recipe_records: &'a [DesignDimensionRecipeRecord],
    pub(crate) points: &'a [SketchPoint],
    pub(crate) curves: &'a [SketchCurveIdentity],
    pub(crate) entities: &'a [crate::design::sketches::SketchEntity],
}

pub(crate) fn container_only_dimension_companions<'a>(
    pairs: &'a [DesignDimensionLocusPair],
    null_pairs: &'a [DesignDimensionLocusPair],
    annotation_frames: &'a [DesignDimensionAnnotationFrame],
    groups: &'a [DesignDimensionLocusGroup],
    recipe_records: &'a [DesignDimensionRecipeRecord],
) -> HashSet<(&'a str, u32)> {
    let physical_entries =
        pairs
            .iter()
            .filter_map(|pair| Some((native_stream(&pair.id)?, pair.companion_record_index)))
            .chain(
                null_pairs.iter().filter_map(|pair| {
                    Some((native_stream(&pair.id)?, pair.companion_record_index))
                }),
            )
            .chain(
                annotation_frames
                    .iter()
                    .filter(|frame| frame.typed_paired_flag().is_none())
                    .filter_map(|frame| {
                        Some((native_stream(&frame.id)?, frame.companion_record_index?))
                    }),
            )
            .chain(groups.iter().filter_map(|group| {
                Some((native_stream(&group.id)?, group.companion_record_index))
            }))
            .chain(recipe_records.iter().filter_map(|record| {
                Some((native_stream(&record.id)?, record.companion_record_index))
            }));
    let mut physical = HashSet::new();
    for entry in physical_entries {
        physical.insert(entry);
    }
    let governed_entries =
        pairs
            .iter()
            .filter_map(|pair| {
                Some((
                    native_stream(&pair.id)?,
                    pair.governing_companion_record_index,
                ))
            })
            .chain(null_pairs.iter().filter_map(|pair| {
                Some((
                    native_stream(&pair.id)?,
                    pair.governing_companion_record_index,
                ))
            }))
            .chain(annotation_frames.iter().filter_map(|frame| {
                Some((
                    native_stream(&frame.id)?,
                    frame.governing_companion_record_index,
                ))
            }))
            .chain(groups.iter().filter_map(|group| {
                Some((native_stream(&group.id)?, group.companion_record_index))
            }))
            .chain(recipe_records.iter().filter_map(|record| {
                Some((native_stream(&record.id)?, record.companion_record_index))
            }));
    let mut governed = HashSet::new();
    for entry in governed_entries {
        governed.insert(entry);
    }
    let mut container_only = HashSet::new();
    for entry in physical.difference(&governed) {
        container_only.insert(*entry);
    }
    container_only
}

pub(crate) fn project_dimension_constraints(
    inputs: &DimensionConstraintInputs<'_>,
    presentation_frames: &[cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame],
    spatial_sketches: &[crate::design::sketches::SpatialSketch],
    linear_tolerance: f64,
) -> (
    Vec<crate::design::sketches::SketchConstraint>,
    TypedFrameConflicts,
) {
    let spatial = planar_ids_of_spatial_sketches(inputs.placements, spatial_sketches);
    let mut found_by_size = BTreeSet::new();
    let (constraints, mut conflicts) = project_read_dimension_constraints(
        inputs,
        presentation_frames,
        &spatial,
        linear_tolerance,
        &mut found_by_size,
    );
    let constraints =
        retain_planar_dimension_constraints(inputs.placements, spatial_sketches, constraints);
    found_by_size.retain(|id| {
        constraints
            .iter()
            .any(|constraint| constraint.id.as_str() == id)
    });
    conflicts.found_by_size = found_by_size;
    (constraints, conflicts)
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct TypedFrameConflicts {
    pub(crate) kept: Vec<String>,
    pub(crate) replaced: Vec<ReplacedMeasures>,
    /// The frames whose measured value is not the value that the kept relation
    /// of their parameter measures.
    pub(crate) other_values: Vec<String>,
    /// The frames that state the sector of an angle whose kept relation has none.
    pub(crate) unused_sectors: Vec<String>,
    /// The constraints of dimensions that do not name every entity, whose entities were
    /// found by their measured size.
    pub(crate) found_by_size: BTreeSet<String>,
}

pub(crate) struct SpatialDimensions {
    pub(crate) constraints: Vec<SpatialSketchConstraint>,
    pub(crate) conflicts: TypedFrameConflicts,
    /// The typed frames whose relation is one of `constraints`.
    pub(crate) stated_frames: HashSet<String>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct ReplacedMeasures {
    pub(crate) frame: String,
    pub(crate) measures: Arc<[RepeatedMeasure]>,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RepeatedMeasure {
    pub(crate) constraint: String,
    pub(crate) members: MeasuredMembers,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum MeasuredMembers {
    Lines(usize),
    Pairs(usize),
    CarrierLines(usize),
}

impl std::fmt::Display for MeasuredMembers {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Lines(count) => write!(f, "{count} lines that are each as long as the value"),
            Self::Pairs(count) => write!(f, "{count} pairs that each measure the value"),
            Self::CarrierLines(count) => {
                write!(
                    f,
                    "{count} lines on two parallel carriers that are the value apart"
                )
            }
        }
    }
}

fn project_read_dimension_constraints(
    inputs: &DimensionConstraintInputs<'_>,
    presentation_frames: &[cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame],
    spatial: &HashSet<SketchId>,
    linear_tolerance: f64,
    found_by_size: &mut BTreeSet<String>,
) -> (
    Vec<crate::design::sketches::SketchConstraint>,
    TypedFrameConflicts,
) {
    if !inputs.annotation_frames.iter().any(is_outside_each_payload) {
        return project_with_payload_frames(
            inputs,
            presentation_frames,
            spatial,
            linear_tolerance,
            found_by_size,
        );
    }
    let held = frames_in_payloads(inputs.annotation_frames);
    let settled = project_with_payload_frames(
        &DimensionConstraintInputs {
            annotation_frames: &held,
            ..*inputs
        },
        presentation_frames,
        spatial,
        linear_tolerance,
        found_by_size,
    );
    let read = project_all_dimension_constraints(
        inputs,
        presentation_frames,
        linear_tolerance,
        found_by_size,
    );
    outside_frames::add_relations(inputs, settled, read, spatial, linear_tolerance)
}

/// `frames` without the typed frames outside the payloads of the dimension
/// companions.
fn frames_in_payloads(
    frames: &[DesignDimensionAnnotationFrame],
) -> Cow<'_, [DesignDimensionAnnotationFrame]> {
    if !frames.iter().any(is_outside_each_payload) {
        return Cow::Borrowed(frames);
    }
    let held = frames
        .iter()
        .filter(|frame| !is_outside_each_payload(frame));
    Cow::Owned(held.cloned().collect())
}

/// The dimensions of a document whose typed frames all lie in the payloads of
/// dimension companions.
fn project_with_payload_frames(
    inputs: &DimensionConstraintInputs<'_>,
    presentation_frames: &[cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame],
    spatial: &HashSet<SketchId>,
    linear_tolerance: f64,
    found_by_size: &mut BTreeSet<String>,
) -> (
    Vec<crate::design::sketches::SketchConstraint>,
    TypedFrameConflicts,
) {
    let typed = inputs
        .annotation_frames
        .iter()
        .filter(|frame| frame.typed_paired_flag().is_some())
        .map(|frame| frame.id.as_str())
        .collect::<HashSet<_>>();
    if typed.is_empty() {
        return (
            project_all_dimension_constraints(
                inputs,
                presentation_frames,
                linear_tolerance,
                found_by_size,
            ),
            TypedFrameConflicts::default(),
        );
    }
    let plain_frames = inputs
        .annotation_frames
        .iter()
        .filter(|frame| frame.typed_paired_flag().is_none())
        .cloned()
        .collect::<Vec<_>>();
    let constraints = project_all_dimension_constraints(
        &DimensionConstraintInputs {
            annotation_frames: &plain_frames,
            ..*inputs
        },
        presentation_frames,
        linear_tolerance,
        found_by_size,
    );
    let read = project_all_dimension_constraints(
        inputs,
        presentation_frames,
        linear_tolerance,
        found_by_size,
    );
    let searched = inputs
        .annotation_frames
        .iter()
        .filter(|frame| {
            frame
                .operands()
                .iter()
                .filter(|operand| operand.geometry_record_index.is_some())
                .count()
                < 2
        })
        .map(|frame| frame.id.as_str())
        .collect::<HashSet<_>>();
    merge_typed_frame_constraints(
        constraints,
        read,
        &TypedFrames {
            ids: typed,
            searched,
            foreign: frames_with_foreign_members(inputs),
        },
        spatial,
    )
}

/// The parameter of an angle, its two lines ordered by identity, and its sweep
/// from the first of these lines to the second. `None` for another definition.
fn angle_statement(
    definition: &SketchConstraintDefinition,
) -> Option<(&ParameterId, [&SketchEntityId; 2], Option<AngleSweep>)> {
    let SketchConstraintDefinition::Angle {
        first,
        second,
        sweep,
        parameter,
    } = definition
    else {
        return None;
    };
    if first.as_str() <= second.as_str() {
        return Some((parameter, [first, second], *sweep));
    }
    let exchanged = sweep.map(|sweep| AngleSweep {
        clockwise: !sweep.clockwise,
        ..sweep
    });
    Some((parameter, [second, first], exchanged))
}

/// `definition` with the two members of its distance exchanged. `None` for
/// another definition.
fn exchanged_distance(
    definition: &SketchConstraintDefinition,
) -> Option<SketchConstraintDefinition> {
    let mut exchanged = definition.clone();
    match &mut exchanged {
        SketchConstraintDefinition::Distance { entities, .. } if entities.len() == 2 => {
            entities.reverse();
        }
        SketchConstraintDefinition::DistanceLoci { first, second, .. }
        | SketchConstraintDefinition::HorizontalDistance { first, second, .. }
        | SketchConstraintDefinition::VerticalDistance { first, second, .. } => {
            std::mem::swap(first, second);
        }
        _ => return None,
    }
    Some(exchanged)
}

/// Whether two definitions are equal, or are one angle or one distance with its
/// members in either order.
fn same_statement(a: &SketchConstraintDefinition, b: &SketchConstraintDefinition) -> bool {
    a == b
        || angle_statement(a).is_some_and(|angle| angle_statement(b) == Some(angle))
        || exchanged_distance(a).is_some_and(|exchanged| exchanged == *b)
}

/// The definitions of the angles of `constraints`.
fn angle_definitions<'a>(
    constraints: impl IntoIterator<Item = &'a crate::design::sketches::SketchConstraint>,
) -> Vec<SketchConstraintDefinition> {
    constraints
        .into_iter()
        .map(|constraint| &constraint.definition)
        .filter(|definition| angle_statement(definition).is_some())
        .cloned()
        .collect()
}

/// Give each angle of `constraints` that has no sector the definition of the
/// angle in `stated` that has one, of the same parameter and the same lines.
/// Angles in `stated` that name different sectors give none.
fn settle_angle_sectors(
    constraints: &mut [crate::design::sketches::SketchConstraint],
    stated: &[SketchConstraintDefinition],
) {
    for constraint in constraints {
        let Some((parameter, lines, None)) = angle_statement(&constraint.definition) else {
            continue;
        };
        let mut sectors = stated.iter().filter(|definition| {
            angle_statement(definition).is_some_and(|(of, between, sweep)| {
                of == parameter && between == lines && sweep.is_some()
            })
        });
        let Some(sector) = sectors.next() else {
            continue;
        };
        if sectors.all(|other| same_statement(other, sector)) {
            constraint.definition = sector.clone();
        }
    }
}

/// Remove the sector of each angle of `constraints` for which another angle of
/// the same parameter and the same lines names a different sector.
fn withhold_opposed_sectors(constraints: &mut [crate::design::sketches::SketchConstraint]) {
    let mut sectors = HashMap::<_, Vec<AngleSweep>>::new();
    for constraint in constraints.iter() {
        if let Some((parameter, lines, Some(sweep))) = angle_statement(&constraint.definition) {
            sectors
                .entry((parameter.clone(), lines.map(Clone::clone)))
                .or_default()
                .push(sweep);
        }
    }
    sectors.retain(|_, sweeps| sweeps.iter().any(|sweep| Some(sweep) != sweeps.first()));
    for constraint in constraints {
        let opposed =
            angle_statement(&constraint.definition).is_some_and(|(parameter, lines, _)| {
                sectors.contains_key(&(parameter.clone(), lines.map(Clone::clone)))
            });
        if let (true, SketchConstraintDefinition::Angle { sweep, .. }) =
            (opposed, &mut constraint.definition)
        {
            *sweep = None;
        }
    }
}

/// The angular frames of `inputs` that a selection accepts.
struct AngleFrames<'a> {
    /// The parameters of the frames in the payloads.
    parameters: HashSet<ParameterId>,
    /// The frames outside the payloads. Such a frame measures only an angle
    /// that it states itself.
    outside: HashSet<&'a str>,
}

impl<'a> AngleFrames<'a> {
    fn of(
        inputs: &DimensionConstraintInputs<'a>,
        selects: impl Fn(&DesignDimensionAnnotationFrame) -> bool,
    ) -> Self {
        let outside = inputs
            .annotation_frames
            .iter()
            .filter(|frame| is_outside_each_payload(frame))
            .filter(|frame| frame.kind_mask() == Some(ANGLE_KIND) && selects(frame))
            .map(|frame| frame.id.as_str())
            .collect();
        Self {
            parameters: angle_frame_parameters(inputs, selects),
            outside,
        }
    }

    fn is_empty(&self) -> bool {
        self.parameters.is_empty() && self.outside.is_empty()
    }

    fn measure(
        &self,
        parameter: &ParameterId,
        constraint: &crate::design::sketches::SketchConstraint,
    ) -> bool {
        self.parameters.contains(parameter)
            || constraint
                .native_ref
                .as_deref()
                .is_some_and(|frame| self.outside.contains(frame))
    }
}

/// The parameters whose value an angular frame in a payload that `selects`
/// accepts measures.
fn angle_frame_parameters(
    inputs: &DimensionConstraintInputs<'_>,
    selects: impl Fn(&DesignDimensionAnnotationFrame) -> bool,
) -> HashSet<ParameterId> {
    let framed = inputs
        .annotation_frames
        .iter()
        .filter(|frame| !is_outside_each_payload(frame))
        .filter(|frame| frame.kind_mask() == Some(ANGLE_KIND) && selects(frame))
        .filter_map(|frame| {
            Some((
                native_stream(&frame.id)?,
                frame.governing_companion_record_index,
            ))
        })
        .collect::<HashSet<_>>();
    if framed.is_empty() {
        return HashSet::new();
    }
    let owned = inputs
        .owners
        .iter()
        .filter_map(|owner| {
            let scope = native_stream(owner.id())?;
            framed
                .contains(&(scope, owner.companion_record_index()))
                .then(|| (scope, owner.parameter_record_index()))
        })
        .collect::<HashSet<_>>();
    inputs
        .parameters
        .iter()
        .filter(|parameter| {
            native_stream(&parameter.id)
                .is_some_and(|scope| owned.contains(&(scope, parameter.record_index)))
        })
        .map(crate::record_ids::neutral_parameter_id)
        .collect()
}

/// The parameters whose angle in `constraints` has a sector and is measured by
/// a frame of `inputs` that stores the quadrant `3`, whose meaning is assumed.
pub(crate) fn angles_of_assumed_quadrant(
    inputs: &DimensionConstraintInputs<'_>,
    constraints: &[crate::design::sketches::SketchConstraint],
) -> BTreeSet<ParameterId> {
    let measured = AngleFrames::of(inputs, |frame| {
        View::u32_le_at(frame.annotation_bytes(), angular_measurement::QUADRANT)
            == Some(ASSUMED_QUADRANT)
    });
    constraints
        .iter()
        .filter_map(|constraint| {
            let (parameter, _, sweep) = angle_statement(&constraint.definition)?;
            (sweep.is_some() && measured.measure(parameter, constraint)).then(|| parameter.clone())
        })
        .collect()
}

/// The parameters that a frame of `inputs` measures as the angle of two lines
/// and whose angle in `constraints` has no sector. Two parallel lines have no
/// sector.
pub(crate) fn angles_without_sector(
    inputs: &DimensionConstraintInputs<'_>,
    constraints: &[crate::design::sketches::SketchConstraint],
) -> BTreeSet<ParameterId> {
    let measured = AngleFrames::of(inputs, |_| true);
    if measured.is_empty() {
        return BTreeSet::new();
    }
    let geometry = inputs
        .entities
        .iter()
        .map(|entity| (entity.id(), &entity.geometry))
        .collect::<HashMap<_, _>>();
    let parallel = |lines: [&SketchEntityId; 2]| {
        let [first, second] = lines.map(|line| geometry.get(line)?.straight());
        first
            .zip(second)
            .is_some_and(|(first, second)| first.sine(second) <= EPS_ANGULAR_FRAME_DIRECTION)
    };
    constraints
        .iter()
        .filter_map(|constraint| match angle_statement(&constraint.definition) {
            Some((parameter, lines, None))
                if measured.measure(parameter, constraint) && !parallel(lines) =>
            {
                Some(parameter.clone())
            }
            _ => None,
        })
        .collect()
}

#[derive(Default)]
struct TypedFrames<'a> {
    ids: HashSet<&'a str>,
    searched: HashSet<&'a str>,
    foreign: HashSet<&'a str>,
}

/// The relations of each parameter before its typed frames state one: repeated
/// measures, each in a sketch, and relations that a typed frame does not replace.
struct ParameterRelations<S, D> {
    repeated: HashMap<ParameterId, (HashSet<S>, Arc<[RepeatedMeasure]>)>,
    settled: HashMap<ParameterId, Vec<D>>,
}

impl<S: Eq + std::hash::Hash, D> ParameterRelations<S, D> {
    fn new(repeated: impl IntoIterator<Item = (ParameterId, S, RepeatedMeasure)>) -> Self {
        let mut measures = HashMap::<_, (HashSet<S>, Vec<_>)>::new();
        for (parameter, sketch, measure) in repeated {
            let (sketches, of_parameter) = measures.entry(parameter).or_default();
            sketches.insert(sketch);
            of_parameter.push(measure);
        }
        Self {
            repeated: measures
                .into_iter()
                .map(|(parameter, (sketches, measures))| (parameter, (sketches, measures.into())))
                .collect(),
            settled: HashMap::new(),
        }
    }

    fn settle(&mut self, parameter: &ParameterId, definition: D) {
        self.settled
            .entry(parameter.clone())
            .or_default()
            .push(definition);
    }

    /// Whether a settled relation of `parameters` is the same statement. `None`
    /// where they have no settled relation.
    fn settled_same<'a>(
        &self,
        parameters: impl Iterator<Item = &'a ParameterId>,
        same: impl Fn(&D) -> bool,
    ) -> Option<bool> {
        let mut settled = parameters
            .filter_map(|parameter| self.settled.get(parameter))
            .flatten()
            .peekable();
        settled.peek()?;
        Some(settled.any(same))
    }

    fn measures<'a>(
        &self,
        mut parameters: impl Iterator<Item = &'a ParameterId>,
    ) -> Option<Arc<[RepeatedMeasure]>> {
        parameters.find_map(|parameter| Some(Arc::clone(&self.repeated.get(parameter)?.1)))
    }

    /// Whether a relation of `parameters` in `sketch` can take the place of
    /// their repeated measures. `by_itself` is false for a relation that takes
    /// no such place without another one.
    fn yield_to<'a>(
        &self,
        parameters: impl Iterator<Item = &'a ParameterId>,
        sketch: &S,
        by_itself: bool,
    ) -> bool {
        parameters
            .filter_map(|parameter| self.repeated.get(parameter))
            .flat_map(|(sketches, _)| sketches)
            .all(|of_measure| by_itself && of_measure == sketch)
    }
}

/// The typed frames of `inputs` that name a member of a sketch other than their
/// container.
fn frames_with_foreign_members<'a>(inputs: &DimensionConstraintInputs<'a>) -> HashSet<&'a str> {
    let mut geometry_owners = HashMap::new();
    for point in inputs.points {
        geometry_owners.insert(
            (native_stream(&point.id), point.record_index),
            point.owner_reference,
        );
    }
    for curve in inputs.curves {
        geometry_owners.insert(
            (native_stream(&curve.id), curve.record_index),
            curve.owner_reference,
        );
    }
    inputs
        .annotation_frames
        .iter()
        .filter(|frame| {
            frame
                .operands()
                .iter()
                .filter_map(|operand| operand.geometry_record_index)
                .filter_map(|index| geometry_owners.get(&(native_stream(&frame.id), index.get())))
                .any(|owner| *owner != Some(frame.owner_reference))
        })
        .map(|frame| frame.id.as_str())
        .collect()
}

fn repeated_measure_members(
    definition: &crate::design::sketches::SketchConstraintDefinition,
) -> Option<MeasuredMembers> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    match definition {
        Definition::RepeatedLength { entities, .. } => Some(MeasuredMembers::Lines(entities.len())),
        Definition::RepeatedDistance { measurements, .. } => {
            Some(MeasuredMembers::Pairs(measurements.len()))
        }
        Definition::ParallelLineSetDistance { first, second, .. } => first
            .len()
            .checked_add(second.len())
            .map(MeasuredMembers::CarrierLines),
        _ => None,
    }
}

/// The parameter and the circles of a radius or a diameter, also a repeated
/// one.
fn radial_members(
    definition: &SketchConstraintDefinition,
) -> Option<(&ParameterId, &[SketchEntityId])> {
    use SketchConstraintDefinition as Definition;

    match definition {
        Definition::Radius { entity, parameter } | Definition::Diameter { entity, parameter } => {
            Some((parameter, std::slice::from_ref(entity)))
        }
        Definition::RepeatedRadius {
            entities,
            parameter,
        }
        | Definition::RepeatedDiameter {
            entities,
            parameter,
        } => Some((parameter, entities.as_slice())),
        _ => None,
    }
}

fn repeats_size(definition: &SketchConstraintDefinition) -> bool {
    radial_members(definition).is_some_and(|(_, circles)| circles.len() > 1)
}

/// The parameters with a repeated radius or diameter in `constraints` that the
/// constraints of typed frames, `stated`, can replace, each with the parameters
/// that size its circles in the sketch: these are two or more, and each has one
/// circle that no other of them has (DR-1285).
fn own_circle_groups(
    constraints: &[crate::design::sketches::SketchConstraint],
    stated: &[&crate::design::sketches::SketchConstraint],
) -> HashMap<ParameterId, HashSet<ParameterId>> {
    let radial = constraints
        .iter()
        .chain(stated.iter().copied())
        .filter_map(|constraint| {
            radial_members(&constraint.definition)
                .map(|(parameter, circles)| (&constraint.sketch, parameter, circles))
        })
        .collect::<Vec<_>>();
    let mut named = HashMap::<_, HashSet<_>>::new();
    for (sketch, parameter, circles) in &radial {
        if let [circle] = circles {
            named
                .entry((*sketch, *parameter))
                .or_default()
                .insert(circle);
        }
    }
    let mut groups = HashMap::<_, HashSet<_>>::new();
    let mut shared = HashSet::new();
    for repeated in constraints {
        let Some((parameter, circles)) = radial_members(&repeated.definition) else {
            continue;
        };
        if circles.len() < 2 {
            continue;
        }
        let peers = radial
            .iter()
            .filter(|(sketch, _, members)| {
                **sketch == repeated.sketch && members.iter().any(|member| circles.contains(member))
            })
            .map(|(_, peer, _)| *peer)
            .collect::<HashSet<_>>();
        if !each_names_its_own(peers.iter().map(|peer| {
            named
                .get(&(&repeated.sketch, *peer))
                .and_then(|members| exactly_one(members.iter()))
        })) {
            shared.insert(parameter);
        }
        groups
            .entry(parameter.clone())
            .or_default()
            .extend(peers.into_iter().cloned());
    }
    groups.retain(|parameter, _| !shared.contains(parameter));
    groups
}

/// Whether the constraint of a typed frame replaces `constraint`.
fn yields_to_typed_frame(
    constraint: &crate::design::sketches::SketchConstraint,
    groups: &HashMap<ParameterId, HashSet<ParameterId>>,
) -> bool {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    matches!(constraint.definition, Definition::Native { .. })
        || repeated_measure_members(&constraint.definition).is_some()
        || radial_members(&constraint.definition)
            .is_some_and(|(parameter, circles)| circles.len() > 1 && groups.contains_key(parameter))
}

/// Drops each group of `groups` of which a parameter has no circle of its own in
/// `added` or `constraints`, with the constraints of its typed frames. Returns
/// those of `frames` that state a dropped parameter.
fn withhold_incomplete_groups(
    constraints: &[crate::design::sketches::SketchConstraint],
    frames: &HashMap<ParameterId, Vec<String>>,
    added: &mut Vec<crate::design::sketches::SketchConstraint>,
    groups: &mut HashMap<ParameterId, HashSet<ParameterId>>,
) -> BTreeSet<String> {
    let mut single = HashSet::new();
    let mut repeated = HashSet::new();
    for (parameter, circles) in constraints
        .iter()
        .filter_map(|constraint| radial_members(&constraint.definition))
    {
        if circles.len() == 1 {
            single.insert(parameter);
        } else {
            repeated.insert(parameter);
        }
    }
    let mut withheld = BTreeSet::new();
    loop {
        let stated = added
            .iter()
            .filter_map(|constraint| radial_members(&constraint.definition))
            .map(|(parameter, _)| parameter)
            .collect::<HashSet<_>>();
        let incomplete = groups
            .iter()
            .filter(|(parameter, peers)| {
                !stated.contains(parameter)
                    || peers.iter().any(|peer| {
                        !stated.contains(peer)
                            && (repeated.contains(peer) || !single.contains(peer))
                    })
            })
            .map(|(parameter, _)| parameter.clone())
            .collect::<HashSet<_>>();
        if incomplete.is_empty() {
            return withheld;
        }
        groups.retain(|parameter, _| !incomplete.contains(parameter));
        added.retain(|constraint| {
            radial_members(&constraint.definition)
                .is_none_or(|(parameter, _)| !incomplete.contains(parameter))
        });
        withheld.extend(
            incomplete
                .iter()
                .filter_map(|parameter| frames.get(parameter))
                .flatten()
                .cloned(),
        );
    }
}

fn merge_typed_frame_constraints(
    mut constraints: Vec<crate::design::sketches::SketchConstraint>,
    read: Vec<crate::design::sketches::SketchConstraint>,
    typed: &TypedFrames<'_>,
    spatial: &HashSet<SketchId>,
) -> (
    Vec<crate::design::sketches::SketchConstraint>,
    TypedFrameConflicts,
) {
    use crate::design::sketches::{SketchConstraint, SketchConstraintDefinition as Definition};

    let is_of = |constraint: &SketchConstraint, frames: &HashSet<&str>| {
        constraint
            .native_ref
            .as_deref()
            .is_some_and(|frame| frames.contains(frame))
    };
    let radial = read
        .iter()
        .filter(|constraint| {
            is_of(constraint, &typed.ids)
                && !is_of(constraint, &typed.foreign)
                && !spatial.contains(&constraint.sketch)
        })
        .collect::<Vec<_>>();
    let mut groups = own_circle_groups(&constraints, &radial);
    let mut relations = ParameterRelations::new(constraints.iter().flat_map(|constraint| {
        repeated_measure_members(&constraint.definition)
            .into_iter()
            .flat_map(move |members| {
                constraint_parameters(&constraint.definition).map(move |parameter| {
                    (
                        parameter.clone(),
                        constraint.sketch.clone(),
                        RepeatedMeasure {
                            constraint: constraint.id.as_str().to_owned(),
                            members,
                        },
                    )
                })
            })
    }));
    let stated = angle_definitions(read.iter().filter(|constraint| {
        constraint
            .native_ref
            .as_deref()
            .is_some_and(|native_ref| typed.ids.contains(native_ref))
    }));
    settle_angle_sectors(&mut constraints, &stated);
    for constraint in constraints
        .iter()
        .filter(|constraint| !yields_to_typed_frame(constraint, &groups))
    {
        for parameter in constraint_parameters(&constraint.definition) {
            relations.settle(parameter, constraint.definition.clone());
        }
    }
    let driving = read
        .iter()
        .filter_map(|constraint| Some((constraint, constraint.driving?)))
        .flat_map(|(constraint, driving)| {
            constraint_parameters(&constraint.definition)
                .map(move |parameter| (parameter.clone(), driving))
        })
        .collect::<HashMap<_, _>>();
    let mut added = Vec::new();
    let mut kept = BTreeSet::new();
    for constraint in read {
        let Some(frame) = constraint
            .native_ref
            .as_deref()
            .filter(|native_ref| typed.ids.contains(native_ref))
        else {
            continue;
        };
        if constraint_parameters(&constraint.definition)
            .next()
            .is_none()
        {
            continue;
        }
        match relations.settled_same(
            constraint_parameters(&constraint.definition),
            |definition| same_statement(definition, &constraint.definition),
        ) {
            None => added.push(constraint),
            Some(false) => {
                kept.insert(frame.to_owned());
            }
            Some(true) => {}
        }
    }
    withhold_opposed_sectors(&mut added);
    let stated = angle_definitions(&added);
    settle_angle_sectors(&mut added, &stated);
    let is_searched_offset = |constraint: &SketchConstraint| {
        matches!(constraint.definition, Definition::Offset { .. })
            && is_of(constraint, &typed.searched)
    };
    let replaces = |constraint: &SketchConstraint| {
        relations.yield_to(
            constraint_parameters(&constraint.definition),
            &constraint.sketch,
            !is_searched_offset(constraint)
                && !is_of(constraint, &typed.foreign)
                && !spatial.contains(&constraint.sketch),
        )
    };
    let replacing = added
        .iter()
        .filter(|constraint| replaces(constraint))
        .map(|constraint| constraint.id.clone())
        .collect::<HashSet<_>>();
    let mut definitions = HashMap::<_, Vec<_>>::new();
    for constraint in &added {
        definitions
            .entry(constraint.id.clone())
            .or_default()
            .push(constraint.definition.clone());
    }
    let mut radial_frames = HashMap::<_, Vec<_>>::new();
    for constraint in &added {
        if let (Some((parameter, _)), Some(frame)) = (
            radial_members(&constraint.definition),
            &constraint.native_ref,
        ) {
            radial_frames
                .entry(parameter.clone())
                .or_default()
                .push(frame.clone());
        }
    }
    let mut replaced = BTreeMap::new();
    let mut seen = HashSet::new();
    added.retain(|constraint| {
        let agrees = definitions.get(&constraint.id).is_some_and(|all| {
            all.iter()
                .all(|definition| same_statement(definition, &constraint.definition))
        });
        let holds = agrees && replacing.contains(&constraint.id);
        if let (Some(measures), Some(frame)) = (
            relations.measures(constraint_parameters(&constraint.definition)),
            constraint.native_ref.clone(),
        ) {
            if holds {
                replaced.insert(frame, measures);
            } else {
                kept.insert(frame);
            }
        }
        holds && replaces(constraint) && seen.insert(constraint.id.clone())
    });
    let withheld =
        withhold_incomplete_groups(&constraints, &radial_frames, &mut added, &mut groups);
    replaced.retain(|frame, _| !withheld.contains(frame));
    kept.extend(withheld);
    let stated = added
        .iter()
        .flat_map(|constraint| constraint_parameters(&constraint.definition))
        .cloned()
        .collect::<HashSet<_>>();
    constraints.retain(|constraint| {
        !yields_to_typed_frame(constraint, &groups)
            || constraint_parameters(&constraint.definition)
                .all(|parameter| !stated.contains(parameter))
    });
    for constraint in constraints
        .iter_mut()
        .filter(|constraint| constraint.driving.is_none())
    {
        constraint.driving = constraint_parameters(&constraint.definition)
            .find_map(|parameter| driving.get(parameter).copied());
    }
    constraints.extend(added);
    (
        constraints,
        TypedFrameConflicts {
            kept: kept.into_iter().collect(),
            replaced: replaced
                .into_iter()
                .map(|(frame, measures)| ReplacedMeasures { frame, measures })
                .collect(),
            other_values: Vec::new(),
            unused_sectors: Vec::new(),
            found_by_size: BTreeSet::new(),
        },
    )
}

fn retain_planar_dimension_constraints(
    placements: &[DesignSketchPlacement],
    spatial_sketches: &[crate::design::sketches::SpatialSketch],
    mut constraints: Vec<crate::design::sketches::SketchConstraint>,
) -> Vec<crate::design::sketches::SketchConstraint> {
    let spatial = planar_ids_of_spatial_sketches(placements, spatial_sketches);
    constraints.retain(|constraint| !spatial.contains(&constraint.sketch));
    constraints
}

fn planar_ids_of_spatial_sketches(
    placements: &[DesignSketchPlacement],
    spatial_sketches: &[crate::design::sketches::SpatialSketch],
) -> HashSet<SketchId> {
    let mut spatial_sketch_ids = HashSet::new();
    for sketch in spatial_sketches {
        spatial_sketch_ids.insert(&sketch.id);
    }
    if spatial_sketch_ids.is_empty() {
        return HashSet::new();
    }
    let mut spatial_by_planar = HashMap::new();
    for placement in placements {
        spatial_by_planar
            .entry(crate::record_ids::neutral_sketch_id(placement))
            .or_insert_with(|| {
                spatial_sketch_ids
                    .contains(&crate::record_ids::neutral_spatial_sketch_id(placement))
            });
    }
    spatial_by_planar
        .into_iter()
        .filter_map(|(planar, spatial)| spatial.then_some(planar))
        .collect()
}

fn project_all_dimension_constraints(
    inputs: &DimensionConstraintInputs<'_>,
    presentation_frames: &[cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame],
    linear_tolerance: f64,
    found_by_size: &mut BTreeSet<String>,
) -> Vec<crate::design::sketches::SketchConstraint> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let &DimensionConstraintInputs {
        placements,
        parameters,
        owners,
        pairs,
        groups,
        annotation_frames,
        null_pairs,
        companions,
        recipe_records,
        points,
        curves,
        entities,
    } = inputs;

    let mut sketches = HashMap::new();
    let mut sketches_by_scope = HashMap::new();
    for placement in placements {
        let Some(scope) = native_stream(&placement.id) else {
            continue;
        };
        if let Some(owner) = placement.owner_key() {
            sketches.insert(owner, crate::record_ids::neutral_sketch_id(placement));
        }
        if let Some(scope_record_index) = placement.scope_record_index {
            sketches_by_scope.insert(
                (scope, scope_record_index),
                crate::record_ids::neutral_sketch_id(placement),
            );
        }
    }
    let parameters = parameters_by_record(parameters);
    let readings = frame_readings(presentation_frames, annotation_frames, owners, &parameters);
    let driving = |parameter: &DesignParameter| stored_driving(parameter, &readings);
    let effective_value = |scope: &str, parameter: &DesignParameter| {
        effective_parameter_value(scope, parameter, &readings)
    };
    let mut parameter_by_companion = HashMap::new();
    for owner in owners {
        if let Some(scope) = native_stream(owner.id()) {
            parameter_by_companion.insert(
                (scope, owner.companion_record_index()),
                owner.parameter_record_index(),
            );
        }
    }
    let mut native_geometry = HashMap::new();
    for point in points {
        if let Some(scope) = native_stream(&point.id) {
            native_geometry.insert(
                (scope, point.record_index),
                (
                    cadmpeg_core::nonblank_literal!("point"),
                    point.owner_reference,
                    point.id.as_str(),
                ),
            );
        }
    }
    for curve in curves {
        if let Some(scope) = native_stream(&curve.id) {
            native_geometry.insert(
                (scope, curve.record_index),
                (
                    cadmpeg_core::nonblank_literal!("curve"),
                    curve.owner_reference,
                    curve.id.as_str(),
                ),
            );
        }
    }
    let mut record_indices_by_native_ref = HashMap::new();
    for (key, (_, _, native_ref)) in &native_geometry {
        record_indices_by_native_ref.insert(*native_ref, *key);
    }
    let mut projected = HashMap::new();
    for entity in entities {
        if let Some(key) = entity
            .native_ref
            .as_deref()
            .and_then(|native_ref| record_indices_by_native_ref.get(native_ref).copied())
        {
            projected.insert(key, entity);
        }
    }
    let mut curve_secondary_ids = HashMap::new();
    for curve in curves {
        if let Some(scope) = native_stream(&curve.id) {
            curve_secondary_ids.insert((scope, curve.record_index), curve.secondary_id);
        }
    }

    let parameter_for = |scope: &str, companion_record_index: u32| {
        let record_index = *parameter_by_companion.get(&(scope, companion_record_index))?;
        let parameter = *parameters.get(&(scope, record_index))?;
        Some((
            parameter,
            crate::record_ids::neutral_parameter_id(parameter),
        ))
    };
    let owner_presentation_definition =
        |scope: &str,
         owner_record_index: u32,
         parameter: &DesignParameter,
         parameter_id: &cadmpeg_ir::design::ids::ParameterId| {
            governing_presentation_definition(
                presentation_frames.iter().filter(|frame| {
                    native_stream(&frame.id) == Some(scope)
                        && frame.governing_owner_record_index == owner_record_index
                }),
                scope,
                &projected,
                MeasuredParameter {
                    parameter,
                    id: parameter_id,
                    value: effective_value(scope, parameter),
                },
                linear_tolerance,
            )
        };
    let sketch_for_geometry =
        |scope: &str, indices: &[u32]| -> Option<cadmpeg_ir::design::ids::SketchId> {
            let projected_sketch = indices
                .iter()
                .filter_map(|record_index| projected.get(&(scope, *record_index)))
                .map(|entity| &entity.sketch)
                .next();
            if let Some(sketch) = projected_sketch.filter(|sketch| {
                indices.iter().all(|record_index| {
                    projected
                        .get(&(scope, *record_index))
                        .is_some_and(|entity| &entity.sketch == *sketch)
                })
            }) {
                return Some(sketch.clone());
            }
            let owner = indices
                .iter()
                .find_map(|record_index| native_geometry.get(&(scope, *record_index))?.1)?;
            if indices
                .iter()
                .filter_map(|record_index| native_geometry.get(&(scope, *record_index))?.1)
                .all(|candidate| candidate == owner)
            {
                sketches.get(&(scope, owner)).cloned()
            } else {
                None
            }
        };
    let sketch_for_owner_or_geometry =
        |scope: &str, owner: u32, indices: &[u32]| -> Option<cadmpeg_ir::design::ids::SketchId> {
            if let Some(sketch) = sketches.get(&(scope, owner)) {
                return Some(sketch.clone());
            }
            sketch_for_geometry(scope, indices)
        };
    let native_operand = |scope: &str,
                          field: cadmpeg_core::text::NonBlankString,
                          role: Option<u32>,
                          record_index: u32|
     -> SketchNativeOperand {
        let geometry = native_geometry.get(&(scope, record_index));
        SketchNativeOperand {
            native_kind: match geometry {
                Some((kind, _, _)) => kind.clone(),
                None => cadmpeg_core::nonblank_literal!("record"),
            },
            field: Some(NativeOperandField { name: field, role }),
            object_index: Some(record_index),
            native_ref: geometry.map(|(_, _, native_ref)| (*native_ref).to_owned()),
        }
    };
    let native_definition =
        |scope: &str,
         source: &DesignParameter,
         state: Option<u64>,
         operands: &[(cadmpeg_core::text::NonBlankString, Option<u32>, u32)],
         parameter|
         -> Definition {
            let mut entity_ids = Vec::new();
            let mut native_operands = Vec::new();
            for (field, role, record_index) in operands {
                if let Some(entity) = projected.get(&(scope, *record_index)) {
                    entity_ids.push(entity.id().clone());
                }
                let operand = native_operand(scope, field.clone(), *role, *record_index);
                native_operands.push(operand);
            }
            Definition::Native {
                native_kind: source.dimension_kind(),
                native_state: state,
                native_properties: dimension_instance_properties(source),
                entities: entity_ids,
                parameter: Some(parameter),
                operands: native_operands,
            }
        };
    // Definitions whose entities a search by size chose among several.
    let searched = std::cell::RefCell::new(Vec::new());
    let exact_definition = |scope: &str,
                            source_parameter: &DesignParameter,
                            indices: &[u32],
                            kind_mask: Option<u64>,
                            parameter: cadmpeg_ir::design::ids::ParameterId|
     -> Option<Definition> {
        if !design_dimension_unit(source_parameter) {
            return None;
        }
        let source_kind = source_parameter.source_kind_str();
        let evaluated_value = effective_value(scope, source_parameter);
        let mut entities = Vec::new();
        for record_index in indices {
            let entity = projected.get(&(scope, *record_index)).copied()?;
            entities.push(entity);
        }
        if let [entity] = entities.as_slice() {
            let copied = parameter.clone();
            if let Some(definition) = radial_dimension_definition_at_tolerance(
                entity,
                source_kind,
                evaluated_value,
                copied,
                linear_tolerance,
            ) {
                return Some(definition);
            }
        }
        if let [first, second] = entities.as_slice() {
            if first.id() == second.id() {
                return None;
            }
        }
        if source_kind.starts_with("Linear Dimension") && entities.len() == 2 {
            let evaluated_mm =
                evaluated_value * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE;
            if kind_mask == Some(LINEAR_DIAMETER_KIND) {
                return linear_diameter(
                    [entities[0], entities[1]],
                    evaluated_mm,
                    parameter,
                    linear_tolerance,
                );
            }
            return linear_dimension_definition(
                [entities[0], entities[1]],
                evaluated_mm,
                kind_mask,
                parameter,
                linear_tolerance,
            );
        }
        if source_kind.starts_with("Angular Dimension")
            && entities.len() == 2
            && entities.iter().all(|entity| {
                matches!(
                    entity.geometry,
                    SketchGeometry::Curve(PlanarCurve::Line { .. })
                )
            })
            && line_angle_matches(
                &entities[0].geometry,
                &entities[1].geometry,
                evaluated_value,
                linear_tolerance,
            )
        {
            return Some(Definition::Angle {
                first: entities[0].id().clone(),
                second: entities[1].id().clone(),
                sweep: None,
                parameter,
            });
        }
        if source_kind.starts_with("Angular Dimension") && entities.len() == 2 {
            let ((first, second), by_size) = indirect_angular_lines(
                scope,
                &entities,
                evaluated_value,
                &projected,
                linear_tolerance,
            )?;
            let definition = Definition::Angle {
                first,
                second,
                sweep: None,
                parameter,
            };
            if by_size {
                searched.borrow_mut().push(definition.clone());
            }
            return Some(definition);
        }
        None
    };
    let exact_group_definition = |scope: &str,
                                  group: &DesignDimensionLocusGroup,
                                  parameter: &DesignParameter,
                                  parameter_id: cadmpeg_ir::design::ids::ParameterId|
     -> Option<Definition> {
        if !design_dimension_unit(parameter) {
            return None;
        }
        let mut locus_entities = Vec::new();
        for locus in &group.loci {
            let entity = projected
                .get(&(scope, locus.geometry_record_index))
                .copied()?;
            locus_entities.push(entity);
        }
        if parameter.source_kind_str().starts_with("Angular Dimension") {
            let mut indices = Vec::new();
            for locus in &group.loci {
                indices.push(locus.geometry_record_index);
            }
            let copied = parameter_id.clone();
            if let Some(definition) = exact_definition(scope, parameter, &indices, None, copied) {
                return Some(definition);
            }
        }
        if group.state == 0 {
            if let Some(definition) =
                state_zero_group_relation(&locus_entities, group.owner_role, linear_tolerance)
            {
                let is_radial_extension = matches!(definition, Definition::Coincident { .. })
                    && radial_extension_annotation_group(
                        &locus_entities,
                        parameter,
                        linear_tolerance,
                    )
                    && !matches!(
                        locus_entities.as_slice(),
                        [first, second]
                            if matches!(
                                (&first.geometry, &second.geometry),
                                (SketchGeometry::Curve(PlanarCurve::Point(point)), _)
                                    if point_lies_on_sketch_geometry(
                                        point.get(),
                                        &second.geometry,
                                        linear_tolerance,
                                    )
                            ) || matches!(
                                (&second.geometry, &first.geometry),
                                (SketchGeometry::Curve(PlanarCurve::Point(point)), _)
                                    if point_lies_on_sketch_geometry(
                                        point.get(),
                                        &first.geometry,
                                        linear_tolerance,
                                    )
                            )
                    );
                if !is_radial_extension {
                    return Some(definition);
                }
            }
        }
        if let Some((definition, by_size)) = radial_locus_dimension_definition(
            &locus_entities,
            entities,
            parameter.source_kind_str(),
            effective_value(scope, parameter),
            &parameter_id,
            linear_tolerance,
        ) {
            if by_size {
                searched.borrow_mut().push(definition.clone());
            }
            return Some(definition);
        }
        if parameter.source_kind_str().starts_with("Linear Dimension") {
            let evaluated_mm = effective_value(scope, parameter) * MM_PER_CM;
            if group.state == 0x20 {
                let mut entities_by_record = HashMap::new();
                let mut secondary_ids = HashMap::new();
                for (locus, entity) in group.loci.iter().zip(&locus_entities) {
                    entities_by_record.insert(locus.geometry_record_index, *entity);
                    if let Some(secondary_id) = curve_secondary_ids
                        .get(&(scope, locus.geometry_record_index))
                        .copied()
                    {
                        secondary_ids.insert(locus.geometry_record_index, secondary_id);
                    }
                }
                let CurveOffset { pairs, distance } = exact_counted_offset(
                    &group.loci,
                    &entities_by_record,
                    &secondary_ids,
                    linear_tolerance,
                )?;
                let parameter = offset_parameter(
                    &parameter_id,
                    distance.get(),
                    evaluated_mm,
                    linear_tolerance,
                );
                return Some(Definition::Offset {
                    pairs,
                    distance,
                    parameter,
                });
            }
            let copied = parameter_id.clone();
            if let Some(definition) = directional_point_dimension(
                &locus_entities,
                evaluated_mm,
                copied,
                linear_tolerance,
                None,
            ) {
                return Some(definition);
            }
            if group.state == 0 {
                if let ([kind], 1..) = (group.owner_kinds().as_slice(), group.owner_role) {
                    return exact_atomic_constraint(*kind, &locus_entities, linear_tolerance);
                }
                let indices = group
                    .loci
                    .iter()
                    .map(|locus| locus.geometry_record_index)
                    .collect::<Vec<_>>();
                return exact_definition(scope, parameter, &indices, None, parameter_id);
            }
        }
        None
    };
    let mut radial_extension_annotation_groups = HashSet::new();
    for group in groups {
        let candidate = (|| {
            let scope = native_stream(&group.id)?;
            if group.state != 0 {
                return None;
            }
            let (parameter, parameter_id) = parameter_for(scope, group.companion_record_index)?;
            let copied = parameter_id.clone();
            if exact_group_definition(scope, group, parameter, copied).is_some() {
                return None;
            }
            let mut locus_entities = Vec::new();
            for locus in &group.loci {
                let entity = projected
                    .get(&(scope, locus.geometry_record_index))
                    .copied()?;
                locus_entities.push(entity);
            }
            if !radial_extension_annotation_group(&locus_entities, parameter, linear_tolerance) {
                return None;
            }
            let mut locus_indices = Vec::new();
            for locus in &group.loci {
                locus_indices.push(locus.geometry_record_index);
            }
            let sketch =
                sketch_for_owner_or_geometry(scope, group.owner_reference, &locus_indices)?;
            owner_scoped_radial_dimension_definition(
                entities,
                &sketch,
                parameter,
                effective_value(scope, parameter),
                &parameter_id,
                linear_tolerance,
            )?;
            Some((scope, group.record_index))
        })();
        if let Some(result) = candidate {
            radial_extension_annotation_groups.insert(result);
        }
    }
    let mut exact_pair_companions = HashSet::new();
    for pair in pairs {
        let Some(scope) = native_stream(&pair.id) else {
            continue;
        };
        let Some((parameter, parameter_id)) =
            parameter_for(scope, pair.governing_companion_record_index)
        else {
            continue;
        };
        let indices = [
            pair.loci()[0].geometry_index(),
            pair.loci()[1].geometry_index(),
        ];
        if exact_definition(scope, parameter, &indices, pair.kind_mask(), parameter_id).is_some() {
            exact_pair_companions.insert((scope, pair.governing_companion_record_index));
        }
    }
    let mut parameterized_offset_companions = HashSet::new();
    for group in groups {
        let Some(scope) = native_stream(&group.id) else {
            continue;
        };
        let Some((parameter, parameter_id)) = parameter_for(scope, group.companion_record_index)
        else {
            continue;
        };
        if let Some(Definition::Offset {
            parameter: Some(_), ..
        }) = exact_group_definition(scope, group, parameter, parameter_id)
        {
            parameterized_offset_companions.insert((scope, group.companion_record_index));
        }
    }
    let mut projected_dimension_companions = HashSet::new();
    for pair in pairs {
        if let Some(scope) = native_stream(&pair.id) {
            projected_dimension_companions.insert((scope, pair.governing_companion_record_index));
        }
    }
    for frame in annotation_frames {
        if let Some(scope) = native_stream(&frame.id) {
            projected_dimension_companions.insert((scope, frame.governing_companion_record_index));
        }
    }
    for pair in null_pairs {
        if let Some(scope) = native_stream(&pair.id) {
            projected_dimension_companions.insert((scope, pair.governing_companion_record_index));
        }
    }
    for group in groups {
        let Some(scope) = native_stream(&group.id) else {
            continue;
        };
        if radial_extension_annotation_groups.contains(&(scope, group.record_index)) {
            continue;
        }
        let Some((parameter, parameter_id)) = parameter_for(scope, group.companion_record_index)
        else {
            continue;
        };
        let copied = parameter_id.clone();
        let definition = exact_group_definition(scope, group, parameter, copied);
        if definition.as_ref().is_none_or(|definition| {
            constraint_parameters(definition).any(|id| id == &parameter_id)
        }) {
            projected_dimension_companions.insert((scope, group.companion_record_index));
        }
    }

    let mut group_constraints = Vec::new();
    let mut offset_group_companions = HashSet::new();
    let mut offset_group_entities =
        HashMap::<(&str, u32), HashSet<cadmpeg_ir::design::ids::SketchEntityId>>::new();
    for group in groups {
        let projected = (|| {
            let scope = native_stream(&group.id)?;
            if radial_extension_annotation_groups.contains(&(scope, group.record_index)) {
                return None;
            }
            if exact_pair_companions.contains(&(scope, group.companion_record_index)) {
                return None;
            }
            let (parameter, parameter_id) = parameter_for(scope, group.companion_record_index)?;
            let mut locus_indices = Vec::new();
            for locus in &group.loci {
                locus_indices.push(locus.geometry_record_index);
            }
            let sketch =
                sketch_for_owner_or_geometry(scope, group.owner_reference, &locus_indices)?;
            let copied = parameter_id.clone();
            let exact = exact_group_definition(scope, group, parameter, copied);
            let definition = if let Some(definition) = exact {
                definition
            } else {
                let mut operands = Vec::new();
                for locus in &group.loci {
                    operands.push((
                        cadmpeg_core::nonblank_literal!("locus"),
                        Some(locus.role),
                        locus.geometry_record_index,
                    ));
                }
                operands.push((
                    cadmpeg_core::nonblank_literal!("owner"),
                    Some(group.owner_role),
                    group.owner_reference,
                ));
                for locus in &group.loci {
                    operands.push((
                        cadmpeg_core::nonblank_literal!("return"),
                        None,
                        locus.returned.value,
                    ));
                }
                native_definition(
                    scope,
                    parameter,
                    Some(u64::from(group.state)),
                    &operands,
                    parameter_id,
                )
            };
            let definition = definition.consistent()?;
            let native_ref = group.id.clone();
            Some(dimension_constraint(
                cadmpeg_f3d_native::ids::neutral_sketch_constraint_id(
                    &group.id,
                    group.record_index,
                ),
                sketch,
                definition,
                driving(parameter),
                native_ref,
            ))
        })();
        if let Some(result) = projected {
            if let (
                Some(scope),
                Definition::Offset {
                    pairs, parameter, ..
                },
            ) = (native_stream(&group.id), &result.definition)
            {
                offset_group_companions.insert((scope, group.companion_record_index));
                if parameter.is_some() {
                    let covered = offset_group_entities
                        .entry((scope, group.companion_record_index))
                        .or_default();
                    for pair in pairs {
                        covered.insert(pair.source.clone());
                        covered.insert(pair.result.clone());
                    }
                }
            }
            group_constraints.push(result);
        }
    }
    let mut pair_constraints = Vec::new();
    for pair in pairs {
        let Some(scope) = native_stream(&pair.id) else {
            continue;
        };
        let Some((parameter, parameter_id)) =
            parameter_for(scope, pair.governing_companion_record_index)
        else {
            continue;
        };
        let indices = [
            pair.loci()[0].geometry_index(),
            pair.loci()[1].geometry_index(),
        ];
        let Some(sketch) = sketch_for_geometry(scope, &indices) else {
            continue;
        };
        let constraint_id =
            cadmpeg_f3d_native::ids::neutral_dimension_constraint_id(&parameter_id, "pair");
        let copied = parameter_id.clone();
        let definition = exact_definition(scope, parameter, &indices, pair.kind_mask(), copied);
        let definition = if let Some(definition) = definition {
            definition
        } else {
            native_definition(
                scope,
                parameter,
                None,
                &[
                    (
                        cadmpeg_core::nonblank_literal!("first_locus"),
                        Some(pair.loci()[0].role),
                        indices[0],
                    ),
                    (
                        cadmpeg_core::nonblank_literal!("second_locus"),
                        Some(pair.loci()[1].role),
                        indices[1],
                    ),
                ],
                parameter_id,
            )
        };
        let Some(definition) = definition.consistent() else {
            continue;
        };
        pair_constraints.push(dimension_constraint(
            constraint_id,
            sketch,
            definition,
            driving(parameter),
            pair.id.clone(),
        ));
    }
    let combined = pair_constraints
        .into_iter()
        .chain(group_constraints)
        .chain(annotation_frames.iter().filter_map(|frame| {
            let scope = native_stream(&frame.id)?;
            let (parameter, parameter_id) =
                parameter_for(scope, frame.governing_companion_record_index)?;
            let mut indices = Vec::new();
            for operand in frame.operands() {
                if let Some(index) = operand.geometry_record_index {
                    indices.push(index.get());
                }
            }
            let sketch = sketches.get(&(scope, frame.owner_reference))?.clone();
            let constraint_id = cadmpeg_f3d_native::ids::neutral_dimension_constraint_id(
                &parameter_id,
                "annotation",
            );
            let copied = parameter_id.clone();
            let measured = MeasuredParameter {
                parameter,
                id: &parameter_id,
                value: effective_value(scope, parameter),
            };
            let tangent = annotation_tangent_members(frame, scope, &projected, parameter);
            let side = tangent.and_then(|[first, second]| {
                tangent_side(
                    &first.geometry,
                    &second.geometry,
                    measured.value * MM_PER_CM,
                    linear_tolerance,
                )
            });
            let mut result_by_size = false;
            let exact = tangent
                .filter(|_| side == Some(TangentSide::Near))
                .and_then(|members| near_tangent_definition(members, &parameter_id))
                .or_else(|| {
                    annotation_angle_definition(
                        frame,
                        scope,
                        &projected,
                        measured,
                        linear_tolerance,
                    )
                })
                .or_else(|| exact_definition(scope, parameter, &indices, frame.kind_mask(), copied))
                .or_else(|| {
                    let definition = annotation_offset_dimension_definition(
                        frame,
                        measured,
                        scope,
                        curves,
                        &projected,
                        linear_tolerance,
                        offset_group_companions
                            .contains(&(scope, frame.governing_companion_record_index)),
                    );
                    // A frame that names one curve leaves its result to the search.
                    result_by_size = definition.is_some() && indices.len() == 1;
                    definition
                })
                .or_else(|| {
                    let [index] = indices.as_slice() else {
                        return None;
                    };
                    annotation_ellipse_radius_definition(
                        frame,
                        projected.get(&(scope, *index)).copied()?,
                        measured,
                        linear_tolerance,
                    )
                })
                .or_else(|| {
                    let [first, second] = indices.as_slice() else {
                        return None;
                    };
                    oriented_annotation_point_dimension(
                        frame,
                        [
                            projected.get(&(scope, *first)).copied()?,
                            projected.get(&(scope, *second)).copied()?,
                        ],
                        measured,
                        linear_tolerance,
                    )
                });
            if exact.is_none()
                && !indices.is_empty()
                && !matches!(
                    frame.kind_mask(),
                    Some(
                        LINEAR_DIAMETER_KIND
                            | ELLIPSE_MAJOR_RADIUS_KIND
                            | ELLIPSE_MINOR_RADIUS_KIND
                    )
                )
                && parameter.source_kind_str().starts_with("Linear Dimension")
                && offset_group_entities
                    .get(&(scope, frame.governing_companion_record_index))
                    .is_some_and(|covered| {
                        indices.iter().all(|record_index| {
                            projected
                                .get(&(scope, *record_index))
                                .is_some_and(|entity| {
                                    entity.sketch == sketch && covered.contains(entity.id())
                                })
                        })
                    })
            {
                return None;
            }
            let definition = if let Some(definition) = exact {
                definition
            } else if frame.typed_paired_flag().is_some() {
                return None;
            } else {
                let mut operands = Vec::new();
                for operand in frame.operands() {
                    let native = match operand.geometry_record_index {
                        None => SketchNativeOperand {
                            native_kind: cadmpeg_core::nonblank_literal!("null_locus"),
                            field: Some(NativeOperandField {
                                name: cadmpeg_core::nonblank_literal!("locus"),
                                role: Some(operand.role),
                            }),
                            object_index: None,
                            native_ref: None,
                        },
                        Some(index) => native_operand(
                            scope,
                            cadmpeg_core::nonblank_literal!("locus"),
                            Some(operand.role),
                            index.get(),
                        ),
                    };
                    operands.push(native);
                }
                let mut entity_ids = Vec::new();
                for record_index in &indices {
                    if let Some(entity) = projected.get(&(scope, *record_index)) {
                        entity_ids.push(entity.id().clone());
                    }
                }
                let mut native_properties = dimension_instance_properties(parameter);
                if side == Some(TangentSide::Far) {
                    native_properties.insert(TANGENT_SIDE.to_owned(), "far".to_owned());
                }
                Definition::Native {
                    native_kind: parameter.dimension_kind(),
                    native_state: None,
                    native_properties,
                    entities: entity_ids,
                    parameter: Some(parameter_id),
                    operands,
                }
            };
            let definition = definition.consistent()?;
            if result_by_size {
                found_by_size.insert(constraint_id.as_str().to_owned());
            }
            let native_ref = frame.id.clone();
            Some(dimension_constraint(
                constraint_id,
                sketch,
                definition,
                driving(parameter),
                native_ref,
            ))
        }))
        .chain(null_pairs.iter().filter_map(|pair| {
            let scope = native_stream(&pair.id)?;
            if parameterized_offset_companions
                .contains(&(scope, pair.governing_companion_record_index))
            {
                return None;
            }
            let (parameter, parameter_id) =
                parameter_for(scope, pair.governing_companion_record_index)?;
            let indices = [pair.loci()[1].geometry_index()];
            let sketch = sketch_for_geometry(scope, &indices)?;
            let constraint_id = cadmpeg_f3d_native::ids::neutral_dimension_constraint_id(
                &parameter_id,
                "null-pair",
            );
            if design_dimension_unit(parameter) {
                if let Some(entity) = projected.get(&(scope, pair.loci()[1].geometry_index())) {
                    let copied = parameter_id.clone();
                    if let Some(definition) = null_locus_dimension_definition(
                        pair,
                        entity,
                        parameter.source_kind_str(),
                        effective_value(scope, parameter),
                        copied,
                        linear_tolerance,
                    ) {
                        let definition = definition.consistent()?;
                        let native_ref = pair.id.clone();
                        return Some(dimension_constraint(
                            constraint_id,
                            sketch,
                            definition,
                            driving(parameter),
                            native_ref,
                        ));
                    }
                }
            }
            let mut operands = Vec::new();
            operands.push(SketchNativeOperand {
                native_kind: cadmpeg_core::nonblank_literal!("null_locus"),
                field: Some(NativeOperandField {
                    name: cadmpeg_core::nonblank_literal!("locus"),
                    role: Some(pair.loci()[0].role),
                }),
                object_index: None,
                native_ref: None,
            });
            let native = native_operand(
                scope,
                cadmpeg_core::nonblank_literal!("locus"),
                Some(pair.loci()[1].role),
                pair.loci()[1].geometry_index(),
            );
            operands.push(native);
            let mut entity_ids = Vec::new();
            for record_index in &indices {
                if let Some(entity) = projected.get(&(scope, *record_index)) {
                    entity_ids.push(entity.id().clone());
                }
            }
            let definition = Definition::Native {
                native_kind: parameter.dimension_kind(),
                native_state: None,
                native_properties: dimension_instance_properties(parameter),
                entities: entity_ids,
                parameter: Some(parameter_id),
                operands,
            }
            .consistent()?;
            Some(dimension_constraint(
                constraint_id,
                sketch,
                definition,
                driving(parameter),
                pair.id.clone(),
            ))
        }));
    let mut constraints = Vec::new();
    for projected in combined {
        constraints.push(projected);
    }
    let stated = angle_definitions(&constraints);
    settle_angle_sectors(&mut constraints, &stated);
    let mut companions_by_key = HashMap::new();
    for companion in companions {
        if let Some(scope) = native_stream(companion.id()) {
            companions_by_key.insert((scope, companion.record_index()), companion);
        }
    }
    let mut owners_by_companion = HashMap::new();
    for owner in owners {
        if let Some(scope) = native_stream(owner.id()) {
            owners_by_companion.insert((scope, owner.companion_record_index()), owner);
        }
    }
    let mut recipes_by_companion = BTreeMap::<(&str, u32), Vec<_>>::new();
    for record in recipe_records {
        let Some(scope) = native_stream(&record.id) else {
            continue;
        };
        if !projected_dimension_companions.contains(&(scope, record.companion_record_index)) {
            let key = (scope, record.companion_record_index);
            recipes_by_companion.entry(key).or_default().push(record);
        }
    }
    for records in recipes_by_companion.values_mut() {
        records.sort_by_key(|left| left.recipe_ordinal);
    }
    for ((scope, companion_record_index), records) in recipes_by_companion {
        let Some(companion) = companions_by_key.get(&(scope, companion_record_index)) else {
            continue;
        };
        let Some(owner) = owners_by_companion.get(&(scope, companion_record_index)) else {
            continue;
        };
        let Some((parameter, parameter_id)) = parameter_for(scope, companion_record_index) else {
            continue;
        };
        let constraint_id =
            cadmpeg_f3d_native::ids::neutral_dimension_constraint_id(&parameter_id, "recipe-group");
        let Some(sketch) = sketches_by_scope.get(&(scope, owner.scope_record_index())) else {
            continue;
        };
        let sketch = sketch.clone();
        let linear_candidates = if parameter.source_kind_str().starts_with("Linear Dimension")
            && design_dimension_unit(parameter)
        {
            recipe_linear_dimension_candidates(
                entities,
                &sketch,
                effective_value(scope, parameter) * MM_PER_CM,
                &parameter_id,
                linear_tolerance,
            )
        } else {
            Vec::default()
        };
        let copied = parameter_id.clone();
        let repeated = repeated_linear_dimension(&linear_candidates, copied);
        let extension = recipe_extension_point_dimension(
            &linear_candidates,
            entities,
            &sketch,
            linear_tolerance,
        );
        let value = effective_value(scope, parameter);
        let radial = owner_scoped_radial_dimension_definition(
            entities,
            &sketch,
            parameter,
            value,
            &parameter_id,
            linear_tolerance,
        );
        let concentric = concentric_circle_dimension_definition(
            entities,
            &sketch,
            parameter,
            value,
            &parameter_id,
            linear_tolerance,
        );
        let presentation =
            owner_presentation_definition(scope, owner.record_index(), parameter, &parameter_id);
        let single = match linear_candidates.as_slice() {
            [only] => Some(only.clone()),
            _ => None,
        };
        let found = radial.or(single).or(repeated).or(extension).or(concentric);
        let sized = presentation.is_none() && found.is_some();
        let definition = presentation.or(found).unwrap_or_else(|| {
            let mut operands = Vec::new();
            for record in records {
                let native_ref = record.id.clone();
                operands.push(SketchNativeOperand {
                    native_kind: cadmpeg_core::nonblank_literal!("construction_recipe"),
                    field: Some(NativeOperandField {
                        name: cadmpeg_core::nonblank_literal!("recipe"),
                        role: None,
                    }),
                    object_index: Some(record.record_index),
                    native_ref: Some(native_ref),
                });
            }
            Definition::Native {
                native_kind: parameter.dimension_kind(),
                native_state: None,
                native_properties: dimension_instance_properties(parameter),
                entities: recipe_dimension_candidate_entities(&linear_candidates),
                parameter: Some(parameter_id),
                operands,
            }
        });
        let Some(definition) = definition.consistent() else {
            continue;
        };
        let native_ref = companion.id().to_owned();
        if sized {
            found_by_size.insert(constraint_id.as_str().to_owned());
        }
        constraints.push(dimension_constraint(
            constraint_id,
            sketch,
            definition,
            driving(parameter),
            native_ref,
        ));
    }
    let mut projected_parameters = HashSet::new();
    for constraint in &constraints {
        for parameter in constraint_parameters(&constraint.definition) {
            if !projected_parameters.contains(parameter) {
                let id = parameter.clone();
                projected_parameters.insert(id);
            }
        }
    }
    let container_only_payload_companions = container_only_dimension_companions(
        pairs,
        null_pairs,
        annotation_frames,
        groups,
        recipe_records,
    );
    for companion in companions {
        let projected = (|| {
            let scope = native_stream(companion.id())?;
            let owner = owners_by_companion.get(&(scope, companion.record_index()))?;
            let (parameter, parameter_id) = parameter_for(scope, companion.record_index())?;
            if parameter.kind() != DesignParameterKind::Dimension
                || projected_parameters.contains(&parameter_id)
                || container_only_payload_companions.contains(&(scope, companion.record_index()))
            {
                return None;
            }
            let sketch = sketches_by_scope
                .get(&(scope, owner.scope_record_index()))?
                .clone();
            let mut parallel_axis_angle = None;
            let mut saw_parallel_axis_angle = false;
            let mut multiple_parallel_axis_angles = false;
            for group in groups.iter().filter(|group| {
                native_stream(&group.id) == Some(scope)
                    && group.companion_record_index == companion.record_index()
            }) {
                let copied = parameter_id.clone();
                let Some(Definition::Parallel { first, second }) =
                    exact_group_definition(scope, group, parameter, copied)
                else {
                    continue;
                };
                let members = [
                    entities.iter().find(|entity| entity.id() == &first),
                    entities.iter().find(|entity| entity.id() == &second),
                ];
                let [Some(first), Some(second)] = members else {
                    continue;
                };
                let Some(definition) = parallel_group_axis_angle_definition(
                    &[first, second],
                    parameter,
                    effective_value(scope, parameter),
                    &parameter_id,
                    linear_tolerance,
                ) else {
                    continue;
                };
                if saw_parallel_axis_angle {
                    multiple_parallel_axis_angles = true;
                    parallel_axis_angle = None;
                } else {
                    saw_parallel_axis_angle = true;
                    parallel_axis_angle = Some(definition);
                }
            }
            if multiple_parallel_axis_angles {
                parallel_axis_angle = None;
            }
            let value = effective_value(scope, parameter);
            let owner_scoped_definition = owner_scoped_radial_dimension_definition(
                entities,
                &sketch,
                parameter,
                value,
                &parameter_id,
                linear_tolerance,
            )
            .or_else(|| {
                preceding_incident_angular_dimension_definition(
                    scope,
                    points,
                    curves,
                    &projected,
                    &sketch,
                    (parameter, value, &parameter_id),
                    linear_tolerance,
                )
            })
            .or_else(|| {
                owner_scoped_angular_dimension_definition(
                    entities,
                    &sketch,
                    parameter,
                    value,
                    &parameter_id,
                    linear_tolerance,
                )
            })
            .or_else(|| {
                owner_scoped_line_length_dimension_definition(
                    entities,
                    &sketch,
                    parameter,
                    value,
                    &parameter_id,
                    linear_tolerance,
                )
            })
            .or_else(|| {
                unique_parallel_line_dimension_definition(
                    entities,
                    &sketch,
                    parameter,
                    value,
                    &parameter_id,
                    linear_tolerance,
                )
            })
            .or_else(|| {
                owner_scoped_parallel_line_set_dimension_definition(
                    entities,
                    &sketch,
                    parameter,
                    value,
                    &parameter_id,
                    linear_tolerance,
                )
            })
            .or_else(|| {
                unique_point_line_dimension_definition(
                    entities,
                    &sketch,
                    parameter,
                    value,
                    &parameter_id,
                    linear_tolerance,
                )
            })
            .or_else(|| {
                unique_point_class_dimension_definition(
                    entities,
                    &sketch,
                    parameter,
                    value,
                    &parameter_id,
                    linear_tolerance,
                )
            })
            .or_else(|| {
                concentric_circle_dimension_definition(
                    entities,
                    &sketch,
                    parameter,
                    value,
                    &parameter_id,
                    linear_tolerance,
                )
            });
            let presentation_definition = owner_presentation_definition(
                scope,
                owner.record_index(),
                parameter,
                &parameter_id,
            );
            let stated_definition = presentation_definition.or(parallel_axis_angle);
            let sized = stated_definition.is_none() && owner_scoped_definition.is_some();
            let exact_definition = stated_definition.or(owner_scoped_definition);
            if exact_definition.is_none()
                && companion
                    .payload()
                    .is_none_or(|payload| payload.byte_length() == 0)
            {
                return None;
            }
            let definition = if let Some(definition) = exact_definition {
                definition
            } else {
                let copied = parameter_id.clone();
                let native_ref = companion.id().to_owned();
                Definition::Native {
                    native_kind: parameter.dimension_kind(),
                    native_state: None,
                    native_properties: dimension_instance_properties(parameter),
                    entities: Vec::new(),
                    parameter: Some(copied),
                    operands: vec![SketchNativeOperand {
                        native_kind: cadmpeg_core::nonblank_literal!("dimension_companion"),
                        field: Some(NativeOperandField {
                            name: cadmpeg_core::nonblank_literal!("companion_payload"),
                            role: None,
                        }),
                        object_index: Some(companion.record_index()),
                        native_ref: Some(native_ref),
                    }],
                }
            };
            let definition = definition.consistent()?;
            let native_ref = companion.id().to_owned();
            let id = cadmpeg_f3d_native::ids::neutral_dimension_constraint_id(
                &parameter_id,
                "companion-payload",
            );
            if sized {
                found_by_size.insert(id.as_str().to_owned());
            }
            Some(dimension_constraint(
                id,
                sketch,
                definition,
                driving(parameter),
                native_ref,
            ))
        })();
        if let Some(result) = projected {
            constraints.push(result);
        }
    }
    let searched = searched.borrow();
    found_by_size.extend(
        constraints
            .iter()
            .filter(|constraint| searched.contains(&constraint.definition))
            .map(|constraint| constraint.id.as_str().to_owned()),
    );
    constraints.sort_by(|a, b| a.id.cmp(&b.id));
    constraints
}

#[derive(Clone, Copy)]
pub(super) struct MeasuredParameter<'a> {
    pub(super) parameter: &'a DesignParameter,
    pub(super) id: &'a cadmpeg_ir::design::ids::ParameterId,
    pub(super) value: f64,
}

/// What the frames of one parameter's dimension store (f3d.md §3.1, "Sketch
/// dimensions").
#[derive(Default)]
pub(crate) struct FrameReading {
    pub(crate) driven: bool,
    pub(crate) measured: Option<f64>,
}

fn effective_parameter_value(
    scope: &str,
    parameter: &DesignParameter,
    readings: &HashMap<(&str, u32), FrameReading>,
) -> f64 {
    if stored_driving(parameter, readings) == Some(false) {
        if let Some(measured) = readings
            .get(&(scope, parameter.record_index))
            .and_then(|reading| reading.measured)
        {
            return match parameter.dimension_kind().as_str() {
                "Linear Dimension" | "Radius Dimension" | "Radial Dimension"
                | "Diameter Dimension" | "Tangent Dimension" => measured / MM_PER_CM,
                "Angular Dimension" => measured,
                _ => parameter.evaluated_value().get(),
            };
        }
    }
    parameter.evaluated_value().get()
}

/// Whether `parameter` drives its dimension: its flag, else the driven style of
/// a frame.
fn stored_driving(
    parameter: &DesignParameter,
    readings: &HashMap<(&str, u32), FrameReading>,
) -> Option<bool> {
    parameter.driving().or_else(|| {
        native_stream(&parameter.id)
            .and_then(|scope| readings.get(&(scope, parameter.record_index)))
            .is_some_and(|reading| reading.driven)
            .then_some(false)
    })
}

/// The parameter record of each parameter owner.
fn owned_parameters(owners: &[DesignParameterOwner]) -> HashMap<(&str, u32), u32> {
    cadmpeg_core::decode::unique_entries(owners.iter().filter_map(|owner| {
        let scope = native_stream(owner.id())?;
        Some((
            (scope, owner.record_index()),
            owner.parameter_record_index(),
        ))
    }))
}

fn parameters_by_record(parameters: &[DesignParameter]) -> FastMap<(&str, u32), &DesignParameter> {
    index_by_stream_record(parameters, |parameter| {
        (&parameter.id, parameter.record_index)
    })
}

pub(crate) fn frame_readings<'a>(
    presentation_frames: &'a [cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame],
    annotation_frames: &'a [DesignDimensionAnnotationFrame],
    owners: &[DesignParameterOwner],
    parameters: &FastMap<(&'a str, u32), &DesignParameter>,
) -> HashMap<(&'a str, u32), FrameReading> {
    let owned = owned_parameters(owners);
    let presentations = presentation_frames.iter().filter_map(|frame| {
        Some((
            native_stream(&frame.id)?,
            frame.governing_parameter_record_index,
            after_properties(&frame.presentation_bytes)?,
            false,
        ))
    });
    let mut readings = HashMap::<_, FrameReading>::new();
    for (scope, record_index, bytes, needs_value) in presentations {
        record_frame_reading(
            &mut readings,
            parameters,
            scope,
            record_index,
            bytes,
            needs_value,
        );
    }
    collect_annotation_readings(
        &mut readings,
        annotation_frames,
        &owned,
        parameters,
        |frame| native_stream(&frame.id),
    );
    readings
}

pub(crate) fn annotation_frame_readings<'a, 'b>(
    stream: &'a str,
    annotation_frames: impl IntoIterator<Item = &'b DesignDimensionAnnotationFrame>,
    owners: &[DesignParameterOwner],
    parameters: &FastMap<(&'a str, u32), &DesignParameter>,
) -> HashMap<(&'a str, u32), FrameReading> {
    let owned = owned_parameters(owners);
    let mut readings = HashMap::<_, FrameReading>::new();
    collect_annotation_readings(
        &mut readings,
        annotation_frames,
        &owned,
        parameters,
        |frame| (native_stream(&frame.id) == Some(stream)).then_some(stream),
    );
    readings
}

fn collect_annotation_readings<'a, 'b>(
    readings: &mut HashMap<(&'a str, u32), FrameReading>,
    annotation_frames: impl IntoIterator<Item = &'b DesignDimensionAnnotationFrame>,
    owned: &HashMap<(&str, u32), u32>,
    parameters: &FastMap<(&'a str, u32), &DesignParameter>,
    scope_of: impl Fn(&'b DesignDimensionAnnotationFrame) -> Option<&'a str>,
) {
    for frame in annotation_frames {
        let Some(scope) = scope_of(frame) else {
            continue;
        };
        let Some(&record_index) = owned.get(&(scope, frame.governing_owner_record_index)) else {
            continue;
        };
        record_frame_reading(
            readings,
            parameters,
            scope,
            record_index,
            frame.annotation_bytes(),
            is_outside_each_payload(frame),
        );
    }
}

fn record_frame_reading<'a>(
    readings: &mut HashMap<(&'a str, u32), FrameReading>,
    parameters: &FastMap<(&'a str, u32), &DesignParameter>,
    scope: &'a str,
    record_index: u32,
    bytes: &[u8],
    needs_value: bool,
) {
    let Some(parameter) = parameters.get(&(scope, record_index)) else {
        return;
    };
    let Some(style) = text_style(bytes, parameter) else {
        return;
    };
    let measured = measured_value(bytes, parameter);
    if needs_value && measured.is_none() {
        return;
    }
    let reading = readings.entry((scope, record_index)).or_default();
    reading.driven |= style == DRIVEN_TEXT_STYLE;
    reading.measured = reading.measured.or(measured);
}

fn measured_value(bytes: &[u8], parameter: &DesignParameter) -> Option<f64> {
    let (at, scale) = match parameter.dimension_kind().as_str() {
        "Linear Dimension" => (linear_measurement::VALUE, MM_PER_CM),
        "Angular Dimension" => (angular_measurement::ANGLE, 1.0),
        "Radial Dimension" => (radial_measurement::RADIUS, MM_PER_CM),
        "Diameter Dimension" => (radial_measurement::RADIUS, 2.0 * MM_PER_CM),
        TANGENT_DIMENSION_KIND if is_tangent_measurement(bytes) => {
            (tangent_measurement::VALUE, MM_PER_CM)
        }
        _ => return None,
    };
    View::f64_le_at(bytes, at)
        .filter(|value| value.is_finite())
        .map(|value| value * scale)
}

/// A tangent dimension can also own a presentation frame of another type; the
/// fixed prefix values tell its own frame.
fn is_tangent_measurement(bytes: &[u8]) -> bool {
    View::u32_le_at(bytes, tangent_measurement::PREFIX_COUNT)
        == Some(tangent_measurement::PREFIX_COUNT_VALUE)
        && View::u32_le_at(bytes, tangent_measurement::PREFIX_COUNT_2)
            == Some(tangent_measurement::PREFIX_COUNT_2_VALUE)
        && bytes.get(tangent_measurement::ZERO) == Some(&tangent_measurement::ZERO_VALUE)
        && bytes.get(tangent_measurement::MARKER) == Some(&tangent_measurement::MARKER_VALUE)
}

fn after_properties(bytes: &[u8]) -> Option<&[u8]> {
    bytes.get(PropertyBlock::read(bytes, 0)?.end()..)
}

fn text_style(bytes: &[u8], parameter: &DesignParameter) -> Option<u8> {
    let at = match parameter.dimension_kind().as_str() {
        "Linear Dimension" => linear_measurement::LEN,
        "Angular Dimension" => angular_measurement::LEN,
        "Diameter Dimension" | "Radial Dimension" => radial_measurement::LEN,
        TANGENT_DIMENSION_KIND if is_tangent_measurement(bytes) => tangent_measurement::LEN,
        _ => return None,
    };
    let style = *bytes.get(at.checked_add(text_frame::STYLE_BYTE)?)?;
    (style <= DRIVEN_TEXT_STYLE
        && matches!(bytes.get(at.checked_add(text_frame::MARKER)?), Some(0 | 1))
        && bytes.get(at.checked_add(text_frame::ZERO_BYTE)?) == Some(&0))
    .then_some(style)
}

fn governing_presentation_definition<'a>(
    frames: impl Iterator<
        Item = &'a cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame,
    >,
    scope: &str,
    projected: &HashMap<(&str, u32), &crate::design::sketches::SketchEntity>,
    parameter: MeasuredParameter<'_>,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    let mut definitions = frames.filter_map(|frame| {
        presentation_dimension_definition(scope, frame, projected, parameter, linear_tolerance)
    });
    let definition = definitions.next()?;
    definitions.next().is_none().then_some(definition)
}

fn presentation_dimension_definition(
    scope: &str,
    frame: &cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame,
    projected: &HashMap<(&str, u32), &crate::design::sketches::SketchEntity>,
    MeasuredParameter {
        parameter,
        id: parameter_id,
        value,
    }: MeasuredParameter<'_>,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    if !design_dimension_unit(parameter) {
        return None;
    }
    let evaluated_mm = value * MM_PER_CM;
    let mut entities = Vec::new();
    for operand in &frame.operands {
        let entity = projected
            .get(&(scope, operand.geometry_record_index.get()))
            .copied()?;
        entities.push(entity);
    }
    if entities.is_empty()
        || entities
            .iter()
            .any(|entity| entity.sketch != entities[0].sketch)
    {
        return None;
    }
    match entities.as_slice() {
        [entity] if parameter.source_kind_str().starts_with("Tangent Dimension") => {
            tangent_radius_dimension_definition(
                entity,
                evaluated_mm,
                parameter_id,
                linear_tolerance,
            )
        }
        [entity] => radial_dimension_definition_at_tolerance(
            entity,
            parameter.source_kind_str(),
            value,
            parameter_id.clone(),
            linear_tolerance,
        )
        .or_else(|| {
            if !parameter.source_kind_str().starts_with("Linear Dimension") {
                return None;
            }
            let measured = entity.geometry.straight()?.length?;
            linear_measurement_matches(measured, evaluated_mm, linear_tolerance).then(|| {
                Definition::DistanceLoci {
                    first: cadmpeg_ir::design::stated_relation::SketchLocus::Start(
                        entity.id().clone(),
                    ),
                    second: cadmpeg_ir::design::stated_relation::SketchLocus::End(
                        entity.id().clone(),
                    ),
                    parameter: parameter_id.clone(),
                }
            })
        }),
        [first, second] if parameter.source_kind_str().starts_with("Tangent Dimension") => {
            match tangent_side(
                &first.geometry,
                &second.geometry,
                evaluated_mm,
                linear_tolerance,
            )? {
                TangentSide::Near => near_tangent_definition([*first, *second], parameter_id),
                TangentSide::Far => Some(far_tangent_definition(
                    &frame.operands,
                    [*first, *second],
                    parameter,
                    parameter_id,
                )),
            }
        }
        [first, second] if parameter.source_kind_str().starts_with("Linear Dimension") => {
            linear_dimension_definition(
                [*first, *second],
                evaluated_mm,
                None,
                parameter_id.clone(),
                linear_tolerance,
            )
        }
        [first, second] if parameter.source_kind_str().starts_with("Angular Dimension") => {
            line_angle_matches(&first.geometry, &second.geometry, value, linear_tolerance).then(
                || Definition::Angle {
                    first: first.id().clone(),
                    second: second.id().clone(),
                    sweep: None,
                    parameter: parameter_id.clone(),
                },
            )
        }
        _ => None,
    }
}

fn tangent_radius_dimension_definition(
    entity: &crate::design::sketches::SketchEntity,
    evaluated_mm: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let radius = match &entity.geometry {
        SketchGeometry::Curve(
            PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. },
        ) => radius.get(),
        _ => return None,
    };
    linear_measurement_matches(radius, evaluated_mm, linear_tolerance).then(|| Definition::Radius {
        entity: entity.id().clone(),
        parameter: parameter_id.clone(),
    })
}

/// Which side of a circular curve a tangent dimension measures to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum TangentSide {
    /// The smallest boundary distance of the two members.
    Near,
    /// Another boundary distance.
    Far,
}

/// The side whose boundary distance between two solved members is `value_mm`:
/// a line and a circular curve, or two circular curves. Members of which two
/// boundary distances equal the value have no side.
fn tangent_side(
    first: &SketchGeometry,
    second: &SketchGeometry,
    value_mm: f64,
    linear_tolerance: f64,
) -> Option<TangentSide> {
    let shape = |geometry: &SketchGeometry| Shape::of_planar(geometry.curve()?);
    let (near, far) = match (shape(first)?, shape(second)?) {
        (Shape::Line(line), Shape::Circle { center, radius, .. })
        | (Shape::Circle { center, radius, .. }, Shape::Line(line)) => {
            let to_center = separation(Shape::Line(line), Shape::Point(center))?;
            ((to_center - radius).abs(), vec![to_center + radius])
        }
        (
            Shape::Circle {
                center: first_center,
                radius: first_radius,
                ..
            },
            Shape::Circle {
                center: second_center,
                radius: second_radius,
                ..
            },
        ) => {
            let distance = Vector3::new(
                first_center.x - second_center.x,
                first_center.y - second_center.y,
                first_center.z - second_center.z,
            )
            .norm();
            let sum = first_radius + second_radius;
            let difference = (first_radius - second_radius).abs();
            if distance <= difference {
                (
                    difference - distance,
                    vec![distance + sum, sum - distance, distance + difference],
                )
            } else {
                (
                    (distance - sum).abs(),
                    vec![distance + sum, distance + difference, distance - difference],
                )
            }
        }
        _ => return None,
    };
    let matches =
        |candidate: f64| linear_measurement_matches(candidate, value_mm, linear_tolerance);
    match (
        matches(near),
        far.into_iter().filter(|far| matches(*far)).count(),
    ) {
        (true, 0) => Some(TangentSide::Near),
        (false, 1) => Some(TangentSide::Far),
        _ => None,
    }
}

fn near_tangent_definition(
    [first, second]: [&crate::design::sketches::SketchEntity; 2],
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    (first.id() != second.id()).then(|| {
        crate::design::sketches::SketchConstraintDefinition::Distance {
            entities: vec![first.id().clone(), second.id().clone()],
            parameter: parameter_id.clone(),
        }
    })
}

/// The native form of a tangent dimension that measures to the far side of a
/// circular curve.
fn far_tangent_definition(
    operands: &[cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationOperand],
    [first, second]: [&crate::design::sketches::SketchEntity; 2],
    parameter: &DesignParameter,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
) -> crate::design::sketches::SketchConstraintDefinition {
    let mut native_properties = dimension_instance_properties(parameter);
    native_properties.insert(TANGENT_SIDE.to_owned(), "far".to_owned());
    crate::design::sketches::SketchConstraintDefinition::Native {
        native_kind: parameter.dimension_kind(),
        native_state: None,
        native_properties,
        entities: vec![first.id().clone(), second.id().clone()],
        parameter: Some(parameter_id.clone()),
        operands: operands
            .iter()
            .zip([first, second])
            .map(|(operand, entity)| SketchNativeOperand {
                native_kind: cadmpeg_core::nonblank_literal!("curve"),
                field: Some(NativeOperandField {
                    name: cadmpeg_core::nonblank_literal!("locus"),
                    role: Some(operand.role),
                }),
                object_index: Some(operand.geometry_record_index.get()),
                native_ref: entity.native_ref.clone(),
            })
            .collect(),
    }
}

/// The measured members of a tangent annotation frame, in semantic order.
fn annotation_tangent_members<'a>(
    frame: &DesignDimensionAnnotationFrame,
    scope: &str,
    projected: &HashMap<(&str, u32), &'a crate::design::sketches::SketchEntity>,
    parameter: &DesignParameter,
) -> Option<[&'a crate::design::sketches::SketchEntity; 2]> {
    if frame.kind_mask() != Some(TANGENT_KIND)
        || parameter.dimension_kind().as_str() != TANGENT_DIMENSION_KIND
        || !design_dimension_unit(parameter)
    {
        return None;
    }
    let [first, second] = frame.return_members() else {
        return None;
    };
    let first = projected.get(&(scope, first.get())).copied()?;
    let second = projected.get(&(scope, second.get())).copied()?;
    (first.sketch == second.sketch).then_some([first, second])
}

fn linear_dimension_definition(
    entities: [&crate::design::sketches::SketchEntity; 2],
    evaluated_mm: f64,
    kind_mask: Option<u64>,
    parameter: cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    if let Some(definition) = directional_point_dimension(
        &entities,
        evaluated_mm,
        parameter.clone(),
        linear_tolerance,
        kind_mask,
    ) {
        return Some(definition);
    }
    let [first, second] = entities;
    let shapes = (
        first.geometry.point_or_line(),
        second.geometry.point_or_line(),
    );
    let fits = match shapes {
        (Some(first), Some(second)) => separated_by(first, second, evaluated_mm, linear_tolerance),
        _ => concentric_circle_separation(first, second, evaluated_mm, linear_tolerance),
    };
    fits.then(|| match shapes {
        (Some(Shape::Point(_)), Some(Shape::Point(_))) => Definition::DistanceLoci {
            first: SketchLocus::Entity(first.id().clone()),
            second: SketchLocus::Entity(second.id().clone()),
            parameter,
        },
        _ => Definition::Distance {
            entities: vec![first.id().clone(), second.id().clone()],
            parameter,
        },
    })
}

fn preceding_incident_angular_dimension_definition(
    scope: &str,
    points: &[SketchPoint],
    curves: &[SketchCurveIdentity],
    projected: &HashMap<(&str, u32), &crate::design::sketches::SketchEntity>,
    sketch: &cadmpeg_ir::design::ids::SketchId,
    parameter: (&DesignParameter, f64, &cadmpeg_ir::design::ids::ParameterId),
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let (parameter, value, parameter_id) = parameter;

    if !parameter.source_kind_str().starts_with("Angular Dimension")
        || !design_dimension_unit(parameter)
    {
        return None;
    }
    let preceding_curve = |record| {
        curves.iter().any(|curve| {
            native_stream(&curve.id) == Some(scope)
                && curve.byte_offset < parameter.byte_offset()
                && curve.record_index == record
        })
    };
    let mut matched = None::<(
        u32,
        u32,
        &crate::design::sketches::SketchEntity,
        &crate::design::sketches::SketchEntity,
    )>;
    for point in points.iter().filter(|point| {
        native_stream(&point.id) == Some(scope) && point.byte_offset < parameter.byte_offset()
    }) {
        let companion = point.companion();
        let [first_record, second_record] = companion.incident_curves else {
            continue;
        };
        if !preceding_curve(*first_record) || !preceding_curve(*second_record) {
            continue;
        }
        let (Some(first), Some(second)) = (
            projected.get(&(scope, *first_record)).copied(),
            projected.get(&(scope, *second_record)).copied(),
        ) else {
            continue;
        };
        if &first.sketch != sketch
            || &second.sketch != sketch
            || !matches!(
                first.geometry,
                SketchGeometry::Curve(PlanarCurve::Line { .. })
            )
            || !matches!(
                second.geometry,
                SketchGeometry::Curve(PlanarCurve::Line { .. })
            )
            || !line_angle_matches(&first.geometry, &second.geometry, value, linear_tolerance)
        {
            continue;
        }
        let key = if first_record < second_record {
            (*first_record, *second_record)
        } else {
            (*second_record, *first_record)
        };
        if matched
            .as_ref()
            .is_some_and(|(left, right, _, _)| (*left, *right) != key)
        {
            return None;
        }
        matched = Some((key.0, key.1, first, second));
    }
    let (_, _, first, second) = matched?;
    Some(Definition::Angle {
        first: first.id().clone(),
        second: second.id().clone(),
        sweep: None,
        parameter: parameter_id.clone(),
    })
}

fn owner_scoped_angular_dimension_definition(
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    parameter: &DesignParameter,
    expected: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    if !parameter.source_kind_str().starts_with("Angular Dimension")
        || !design_dimension_unit(parameter)
    {
        return None;
    }
    let [first, second] =
        measure::only_line_pair(&sketch_shapes(entities, sketch).lines, |first, second| {
            angle_matches(first, second, expected, linear_tolerance)
        })?
        .map(Clone::clone);
    Some(Definition::Angle {
        first,
        second,
        sweep: None,
        parameter: parameter_id.clone(),
    })
}

fn parallel_group_axis_angle_definition(
    entities: &[&crate::design::sketches::SketchEntity],
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let [first, second] = entities else {
        return None;
    };
    if parameter.dimension_kind().as_str() != ANGULAR_DIMENSION_KIND
        || !design_dimension_unit(parameter)
        || separation(
            Shape::Line(first.geometry.straight()?),
            Shape::Line(second.geometry.straight()?),
        )
        .is_none()
    {
        return None;
    }
    let horizontal_axis = SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0))?;
    (line_angle_matches(&first.geometry, &horizontal_axis, value, linear_tolerance)
        && line_angle_matches(&second.geometry, &horizontal_axis, value, linear_tolerance))
    .then(|| Definition::AngleToAxis {
        entity: first.id().clone(),
        axis: SketchAxis::Horizontal,
        parameter: parameter_id.clone(),
    })
}

fn concentric_circle_dimension_definition(
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::{
        SketchConstraintDefinition as Definition, SketchDistanceMeasurement as Measurement,
    };

    let evaluated_mm = linear_dimension_length(parameter, value)?;
    let circles = entities
        .iter()
        .filter(|entity| {
            &entity.sketch == sketch
                && matches!(
                    entity.geometry,
                    SketchGeometry::Curve(PlanarCurve::Circle { .. })
                )
        })
        .collect::<Vec<_>>();
    let mut pairs = Vec::new();
    let mut paired_entities = HashSet::new();
    for (first, second) in measure::unordered_pairs(circles.iter().copied()) {
        if !concentric_circle_separation(first, second, evaluated_mm, linear_tolerance) {
            continue;
        }
        let first_id = first.id();
        let second_id = second.id();
        if paired_entities.contains(first_id) || paired_entities.contains(second_id) {
            return None;
        }
        paired_entities.insert(first_id);
        paired_entities.insert(second_id);
        pairs.push((first, second));
    }
    match pairs.as_slice() {
        [] => None,
        [(first, second)] => Some(Definition::Distance {
            entities: vec![first.id().clone(), second.id().clone()],
            parameter: parameter_id.clone(),
        }),
        _ => {
            let mut measurements = Vec::new();
            for (first, second) in pairs {
                let measurement = Measurement::Distance {
                    first: SketchLocus::Entity(first.id().clone()),
                    second: SketchLocus::Entity(second.id().clone()),
                };
                measurements.push(measurement);
            }
            Some(Definition::RepeatedDistance {
                measurements,
                parameter: parameter_id.clone(),
            })
        }
    }
}

fn linear_dimension_length(parameter: &DesignParameter, value: f64) -> Option<f64> {
    if !parameter.source_kind_str().starts_with("Linear Dimension")
        || !design_dimension_unit(parameter)
    {
        return None;
    }
    let millimetres = value * crate::design::parameters::DESIGN_LENGTH_TO_MILLIMETRE;
    millimetres.is_finite().then_some(millimetres)
}

trait SketchShapeEntity {
    type SketchId: PartialEq;
    type Id;

    fn sketch(&self) -> &Self::SketchId;
    fn id(&self) -> &Self::Id;
    fn point_or_line(&self) -> Option<Shape>;
}

impl SketchShapeEntity for crate::design::sketches::SketchEntity {
    type SketchId = SketchId;
    type Id = SketchEntityId;

    fn sketch(&self) -> &Self::SketchId {
        &self.sketch
    }

    fn id(&self) -> &Self::Id {
        Self::id(self)
    }

    fn point_or_line(&self) -> Option<Shape> {
        self.geometry.point_or_line()
    }
}

impl SketchShapeEntity for crate::design::sketches::SpatialSketchEntity {
    type SketchId = SpatialSketchId;
    type Id = SpatialSketchEntityId;

    fn sketch(&self) -> &Self::SketchId {
        &self.sketch
    }

    fn id(&self) -> &Self::Id {
        Self::id(self)
    }

    fn point_or_line(&self) -> Option<Shape> {
        self.geometry.point_or_line()
    }
}

fn sketch_shapes<'a, E: SketchShapeEntity>(
    entities: &'a [E],
    sketch: &E::SketchId,
) -> measure::SketchShapes<&'a E::Id> {
    let mut points = Vec::new();
    let mut lines = Vec::new();
    for entity in entities.iter().filter(|entity| entity.sketch() == sketch) {
        match entity.point_or_line() {
            Some(Shape::Point(point)) => points.push((entity.id(), point)),
            Some(Shape::Line(line)) => lines.push((entity.id(), line)),
            _ => {}
        }
    }
    measure::SketchShapes { points, lines }
}

fn unique_point_line_dimension_definition(
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let expected = linear_dimension_length(parameter, value)?;
    let [point, line] =
        sketch_shapes(entities, sketch).only_point_and_line(expected, linear_tolerance)?;
    Some(Definition::Distance {
        entities: vec![point.clone(), line.clone()],
        parameter: parameter_id.clone(),
    })
}

fn unique_parallel_line_dimension_definition(
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let expected = linear_dimension_length(parameter, value)?;
    let pair = sketch_shapes(entities, sketch).only_parallel_lines(expected, linear_tolerance)?;
    Some(Definition::Distance {
        entities: pair.map(Clone::clone).to_vec(),
        parameter: parameter_id.clone(),
    })
}

fn owner_scoped_parallel_line_set_dimension_definition(
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let expected = linear_dimension_length(parameter, value)?;
    let [first, second] =
        sketch_shapes(entities, sketch).only_line_carrier_pair(expected, linear_tolerance)?;
    Some(Definition::ParallelLineSetDistance {
        first: first.into_iter().cloned().collect(),
        second: second.into_iter().cloned().collect(),
        parameter: parameter_id.clone(),
    })
}

fn owner_scoped_line_length_dimension_definition(
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let expected = linear_dimension_length(parameter, value)?;
    let matches = sketch_shapes(entities, sketch).lines_of_length(expected, linear_tolerance);
    match matches.as_slice() {
        [] => None,
        [entity] => Some(Definition::DistanceLoci {
            first: SketchLocus::Start((*entity).clone()),
            second: SketchLocus::End((*entity).clone()),
            parameter: parameter_id.clone(),
        }),
        _ => Some(Definition::RepeatedLength {
            entities: matches.into_iter().cloned().collect(),
            parameter: parameter_id.clone(),
        }),
    }
}

fn unique_point_class_dimension_definition(
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let expected = linear_dimension_length(parameter, value)?;
    let places = measure::places(sketch_shapes(entities, sketch).points, linear_tolerance);
    let (first, second) = exactly_one(measure::unordered_pairs(places.iter()).filter(
        |(first, second)| {
            let across = Vector3::new(
                second.1.x - first.1.x,
                second.1.y - first.1.y,
                second.1.z - first.1.z,
            );
            linear_measurement_matches(across.norm(), expected, linear_tolerance)
        },
    ))?;
    let across = Vector3::new(
        second.1.x - first.1.x,
        second.1.y - first.1.y,
        second.1.z - first.1.z,
    );
    let tolerance = measure::length_tolerance(across.norm().max(expected.abs()), linear_tolerance);
    let first = SketchLocus::Entity(first.0.clone());
    let second = SketchLocus::Entity(second.0.clone());
    Some(if across.x.abs() <= tolerance {
        Definition::VerticalDistance {
            first,
            second,
            parameter: parameter_id.clone(),
        }
    } else if across.y.abs() <= tolerance {
        Definition::HorizontalDistance {
            first,
            second,
            parameter: parameter_id.clone(),
        }
    } else {
        Definition::DistanceLoci {
            first,
            second,
            parameter: parameter_id.clone(),
        }
    })
}

fn owner_scoped_radial_dimension_definition(
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    if !design_dimension_unit(parameter) {
        return None;
    }

    let mut definitions = Vec::new();
    for entity in entities.iter().filter(|entity| &entity.sketch == sketch) {
        if let Some(result) = radial_dimension_definition_at_tolerance(
            entity,
            parameter.source_kind_str(),
            value,
            parameter_id.clone(),
            linear_tolerance,
        ) {
            definitions.push(result);
        }
    }
    if definitions.len() < 2 {
        return definitions.pop();
    }
    let radius = definitions
        .iter()
        .all(|definition| matches!(definition, Definition::Radius { .. }));
    let diameter = definitions
        .iter()
        .all(|definition| matches!(definition, Definition::Diameter { .. }));
    if !radius && !diameter {
        return None;
    }
    let mut members = Vec::new();
    for definition in definitions {
        let (Definition::Radius { entity, .. } | Definition::Diameter { entity, .. }) = definition
        else {
            return None;
        };
        members.push(entity);
    }
    let parameter = parameter_id.clone();
    Some(if radius {
        Definition::RepeatedRadius {
            entities: members,
            parameter,
        }
    } else {
        Definition::RepeatedDiameter {
            entities: members,
            parameter,
        }
    })
}

pub(crate) fn constraint_parameters(
    definition: &crate::design::sketches::SketchConstraintDefinition,
) -> impl Iterator<Item = &cadmpeg_ir::design::ids::ParameterId> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let parameters = match definition {
        Definition::Offset { parameter, .. } => [
            parameter.as_ref().map(|parameter| &parameter.id),
            None,
            None,
            None,
        ],
        Definition::Native { parameter, .. } => [parameter.as_ref(), None, None, None],
        Definition::Distance { parameter, .. }
        | Definition::LinearDiameter { parameter, .. }
        | Definition::DistanceLoci { parameter, .. }
        | Definition::HorizontalDistance { parameter, .. }
        | Definition::VerticalDistance { parameter, .. }
        | Definition::RepeatedDistance { parameter, .. }
        | Definition::RepeatedLength { parameter, .. }
        | Definition::ParallelLineSetDistance { parameter, .. }
        | Definition::Angle { parameter, .. }
        | Definition::AngleToAxis { parameter, .. }
        | Definition::Radius { parameter, .. }
        | Definition::RepeatedRadius { parameter, .. }
        | Definition::Diameter { parameter, .. }
        | Definition::MajorRadius { parameter, .. }
        | Definition::MinorRadius { parameter, .. }
        | Definition::RepeatedDiameter { parameter, .. } => [Some(parameter), None, None, None],
        Definition::RectangularPattern { pattern } => {
            let [first, second] = &pattern.directions;
            [
                first
                    .distance
                    .as_ref()
                    .map(crate::design::sketches::SketchPatternDistance::parameter),
                first.count_parameter.as_ref(),
                second
                    .distance
                    .as_ref()
                    .map(crate::design::sketches::SketchPatternDistance::parameter),
                second.count_parameter.as_ref(),
            ]
        }
        Definition::CircularPattern { pattern } => [
            pattern.angle_parameter.as_ref(),
            pattern.count_parameter.as_ref(),
            None,
            None,
        ],
        Definition::Coincident { .. }
        | Definition::Polygon { .. }
        | Definition::SplineGroup { .. }
        | Definition::TextFrame { .. }
        | Definition::TextPath { .. }
        | Definition::CoincidentLoci { .. }
        | Definition::SameCoordinate { .. }
        | Definition::Midpoint { .. }
        | Definition::Concentric { .. }
        | Definition::Coradial { .. }
        | Definition::Collinear { .. }
        | Definition::Fixed { .. }
        | Definition::Symmetric { .. }
        | Definition::Horizontal { .. }
        | Definition::Vertical { .. }
        | Definition::Parallel { .. }
        | Definition::Perpendicular { .. }
        | Definition::Tangent { .. }
        | Definition::Curvature { .. }
        | Definition::Equal { .. } => [None; 4],
    };
    parameters.into_iter().flatten()
}

pub(crate) fn bind_offset_dimension_parameters(
    constraints: &mut Vec<crate::design::sketches::SketchConstraint>,
    inputs: &DimensionConstraintInputs<'_>,
    presentation_frames: &[cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame],
    linear_tolerance: f64,
) {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let by_record = parameters_by_record(inputs.parameters);
    let readings = frame_readings(
        presentation_frames,
        inputs.annotation_frames,
        inputs.owners,
        &by_record,
    );
    let mut parameter_values = HashMap::new();
    for (&(scope, _), &parameter) in &by_record {
        if design_length(parameter).is_some() {
            parameter_values.insert(
                crate::record_ids::neutral_parameter_id(parameter),
                effective_parameter_value(scope, parameter, &readings) * MM_PER_CM,
            );
        }
    }
    let mut bindings = Vec::new();
    for (dimension_index, dimension) in constraints.iter().enumerate() {
        let Definition::Native {
            native_kind,
            entities,
            parameter: Some(parameter),
            operands,
            ..
        } = &dimension.definition
        else {
            continue;
        };
        let [entity] = entities.as_slice() else {
            continue;
        };
        if !native_kind.as_str().starts_with("Linear Dimension")
            || operands.len() != 2
            || operands[0].native_kind != "null_locus"
            || operands[1].native_kind != "curve"
        {
            continue;
        }
        let Some(parameter_value) = parameter_values.get(parameter).copied() else {
            continue;
        };
        let mut candidate = None;
        let mut ambiguous = false;
        for (offset_index, constraint) in constraints.iter().enumerate() {
            if constraint.sketch != dimension.sketch {
                continue;
            }
            let Definition::Offset {
                pairs,
                distance,
                parameter: None,
            } = &constraint.definition
            else {
                continue;
            };
            if !pairs.iter().any(|pair| &pair.source == entity) {
                continue;
            }
            let Some(bound) =
                offset_parameter(parameter, distance.get(), parameter_value, linear_tolerance)
            else {
                continue;
            };
            if candidate.replace((offset_index, bound)).is_some() {
                ambiguous = true;
                break;
            }
        }
        if let Some((offset_index, bound)) = candidate.filter(|_| !ambiguous) {
            bindings.push((dimension_index, offset_index, bound));
        }
    }
    let unique_offsets =
        cadmpeg_core::decode::unique_keys(bindings.iter().map(|binding| binding.1));
    bindings.retain(|binding| unique_offsets.contains(&binding.1));
    let mut removed = HashSet::new();
    for (dimension_index, offset_index, bound) in bindings {
        if let Definition::Offset {
            parameter: slot, ..
        } = &mut constraints[offset_index].definition
        {
            *slot = Some(bound);
            removed.insert(dimension_index);
        }
    }
    let mut indices = 0..constraints.len();
    constraints.retain(|_| {
        indices
            .next()
            .is_some_and(|index| !removed.contains(&index))
    });
}

fn spatial_constraint_parameter(
    definition: &SpatialSketchConstraintDefinition,
) -> Option<&ParameterId> {
    match definition {
        SpatialSketchConstraintDefinition::Native {
            parameter: Some(parameter),
            ..
        }
        | SpatialSketchConstraintDefinition::PointDistance { parameter, .. }
        | SpatialSketchConstraintDefinition::PointLineDistance { parameter, .. }
        | SpatialSketchConstraintDefinition::LineLength { parameter, .. }
        | SpatialSketchConstraintDefinition::Radial { parameter, .. }
        | SpatialSketchConstraintDefinition::RepeatedLineLength { parameter, .. }
        | SpatialSketchConstraintDefinition::ParallelLineDistance { parameter, .. }
        | SpatialSketchConstraintDefinition::RepeatedParallelLineDistance { parameter, .. }
        | SpatialSketchConstraintDefinition::ParallelLineSetDistance { parameter, .. } => {
            Some(parameter)
        }
        SpatialSketchConstraintDefinition::Offset {
            parameter: Some(parameter),
            ..
        } => Some(&parameter.id),
        _ => None,
    }
}

/// The owner records of the `parameters` that a constraint other than a native
/// one states, with their stream.
pub(crate) fn owners_of_stated_parameters<'a>(
    owners: &'a [DesignParameterOwner],
    parameters: &[DesignParameter],
    planar: &[crate::design::sketches::SketchConstraint],
    spatial: &[SpatialSketchConstraint],
) -> HashSet<(&'a str, u32)> {
    let planar = planar
        .iter()
        .map(|constraint| &constraint.definition)
        .filter(|definition| !matches!(definition, SketchConstraintDefinition::Native { .. }))
        .flat_map(constraint_parameters);
    let spatial = spatial
        .iter()
        .map(|constraint| &constraint.definition)
        .filter(|definition| {
            !matches!(definition, SpatialSketchConstraintDefinition::Native { .. })
        })
        .filter_map(spatial_constraint_parameter);
    let stated = planar.chain(spatial).collect::<HashSet<_>>();
    let records = parameters
        .iter()
        .filter(|parameter| stated.contains(&crate::record_ids::neutral_parameter_id(parameter)))
        .filter_map(|parameter| Some((native_stream(&parameter.id)?, parameter.record_index)))
        .collect::<HashSet<_>>();
    owners
        .iter()
        .filter_map(|owner| {
            let stream = native_stream(owner.id())?;
            records
                .contains(&(stream, owner.parameter_record_index()))
                .then(|| (stream, owner.record_index()))
        })
        .collect()
}

pub(crate) fn project_spatial_dimension_constraints(
    inputs: &DimensionConstraintInputs<'_>,
    presentation_frames: &[cadmpeg_f3d_native::records::dimensions::DesignDimensionPresentationFrame],
    spatial_sketches: &[crate::design::sketches::SpatialSketch],
    spatial_entities: &[crate::design::sketches::SpatialSketchEntity],
    linear_tolerance: f64,
) -> SpatialDimensions {
    let &DimensionConstraintInputs {
        placements,
        parameters,
        owners,
        annotation_frames,
        companions,
        points,
        curves,
        ..
    } = inputs;

    let spatial_ids: HashSet<_> = spatial_sketches.iter().map(|sketch| &sketch.id).collect();
    let mut spatial_by_planar_id = HashMap::new();
    for placement in placements {
        let spatial_id = crate::record_ids::neutral_spatial_sketch_id(placement);
        if spatial_ids.contains(&spatial_id) {
            spatial_by_planar_id
                .insert(crate::record_ids::neutral_sketch_id(placement), spatial_id);
        }
    }
    let mut spatial_by_scope = HashMap::new();
    for placement in placements {
        let (Some(scope), Some(scope_record_index)) =
            (native_stream(&placement.id), placement.scope_record_index)
        else {
            continue;
        };
        if let Some(sketch) =
            spatial_by_planar_id.get(&crate::record_ids::neutral_sketch_id(placement))
        {
            let sketch = sketch.clone();
            spatial_by_scope.insert((scope, scope_record_index), sketch);
        }
    }
    let native_records = points
        .iter()
        .filter_map(|point| {
            Some((
                point.id.as_str(),
                (native_stream(&point.id)?, point.record_index),
            ))
        })
        .chain(curves.iter().filter_map(|curve| {
            Some((
                curve.id.as_str(),
                (native_stream(&curve.id)?, curve.record_index),
            ))
        }));
    let mut native_record_indices = HashMap::new();
    for (native_ref, record) in native_records {
        native_record_indices.insert(native_ref, record);
    }
    let spatial_by_record: HashMap<_, _> =
        cadmpeg_core::decode::unique_entries(spatial_entities.iter().filter_map(|entity| {
            let key = native_record_indices.get(entity.native_ref.as_deref()?)?;
            Some((*key, entity))
        }));
    let payload_frames = frames_in_payloads(annotation_frames);
    let parameters_by_record = parameters_by_record(parameters);
    let readings = frame_readings(
        presentation_frames,
        &payload_frames,
        owners,
        &parameters_by_record,
    );
    let effective_value = |parameter: &DesignParameter| {
        native_stream(&parameter.id).map_or_else(
            || parameter.evaluated_value().get(),
            |scope| effective_parameter_value(scope, parameter, &readings),
        )
    };
    let mut parameter_lengths = HashMap::new();
    let mut parameters_by_id = HashMap::new();
    for parameter in parameters {
        if design_length(parameter).is_some() {
            parameter_lengths.insert(
                crate::record_ids::neutral_parameter_id(parameter),
                effective_value(parameter) * MM_PER_CM,
            );
        }
        parameters_by_id.insert(
            crate::record_ids::neutral_parameter_id(parameter),
            parameter,
        );
    }
    let (source_constraints, _) = project_read_dimension_constraints(
        inputs,
        presentation_frames,
        &planar_ids_of_spatial_sketches(placements, spatial_sketches),
        linear_tolerance,
        &mut BTreeSet::new(),
    );
    let source_driving = source_constraints
        .iter()
        .filter_map(|constraint| {
            let driving = constraint.driving?;
            Some((constraint_parameters(&constraint.definition), driving))
        })
        .flat_map(|(params, driving)| params.map(move |id| (id.clone(), driving)))
        .collect::<HashMap<_, _>>();
    let once_constrained = cadmpeg_core::decode::unique_keys(
        source_constraints
            .iter()
            .flat_map(|constraint| constraint_parameters(&constraint.definition))
            .cloned(),
    );
    let typed_frames = payload_frames
        .iter()
        .filter(|frame| frame.typed_paired_flag().is_some())
        .map(|frame| frame.id.as_str())
        .collect::<HashSet<_>>();
    let mut planar = PlanarRelations::default();
    for constraint in &source_constraints {
        let sketch = spatial_by_planar_id.get(&constraint.sketch);
        let native = matches!(
            constraint.definition,
            SketchConstraintDefinition::Native { .. }
        );
        let of_typed_frame = constraint
            .native_ref
            .as_deref()
            .is_some_and(|frame| typed_frames.contains(frame));
        if sketch.is_some() && (native || of_typed_frame) {
            continue;
        }
        let members = repeated_measure_members(&constraint.definition);
        for parameter in constraint_parameters(&constraint.definition) {
            if let Some(members) = members {
                planar.repeated.push((
                    parameter.clone(),
                    sketch.map_or_else(
                        || constraint.sketch.as_str().to_owned(),
                        |sketch| sketch.as_str().to_owned(),
                    ),
                    RepeatedMeasure {
                        constraint: constraint.id.as_str().to_owned(),
                        members,
                    },
                ));
            } else if sketch.is_some() {
                planar.unprojected.insert(parameter.clone());
            } else {
                planar.elsewhere.insert(parameter.clone());
            }
        }
    }
    let mut source_parameters = HashSet::new();
    let mut projected = Vec::new();
    let mut found_by_size = BTreeSet::new();
    for constraint in source_constraints {
        let projected_constraint = (|| -> Option<SpatialSketchConstraint> {
            let sketch = spatial_by_planar_id.get(&constraint.sketch)?;
            let sketch = sketch.clone();
            for parameter in constraint_parameters(&constraint.definition) {
                let id = parameter.clone();
                source_parameters.insert(id);
            }
            let definition = match constraint.definition {
                SketchConstraintDefinition::Native {
                    native_kind,
                    native_state,
                    parameter,
                    operands,
                    ..
                } => {
                    let symmetry = spatial_reflection_symmetry(
                        native_kind.as_str(),
                        native_state,
                        &operands,
                        constraint.native_ref.as_deref(),
                        &sketch,
                        &spatial_by_record,
                    );
                    let offset = parameter.as_ref().and_then(|parameter_id| {
                        let value = *parameter_lengths.get(parameter_id)?;
                        spatial_counted_offset_dimension_definition(
                            (native_kind.as_str(), native_state, &operands),
                            (parameter_id, value),
                            &sketch,
                            spatial_sketches,
                            &spatial_by_record,
                            linear_tolerance,
                        )
                    });
                    let distance = parameter.as_ref().and_then(|parameter| {
                        let expected = parameter_lengths.get(parameter)?.abs();
                        let scope = native_stream(constraint.native_ref.as_deref()?)?;
                        let mut measured = Vec::new();
                        for operand in operands.iter().filter(|operand| {
                            operand_field(operand)
                                .is_some_and(|field| field == "locus" || field.ends_with("_locus"))
                                && operand.object_index.is_some()
                        }) {
                            let entity = spatial_by_record
                                .get(&(scope, operand.object_index?))
                                .copied()?;
                            measured.push(entity);
                        }
                        spatial_distance_dimension_definition(
                            &measured,
                            &sketch,
                            native_kind.as_str(),
                            expected,
                            parameter,
                            linear_tolerance,
                        )
                    });
                    let radial = parameter.as_ref().and_then(|parameter| {
                        let expected = parameter_lengths.get(parameter)?.abs();
                        let scope = native_stream(constraint.native_ref.as_deref()?)?;
                        let mut measured = operands.iter().filter_map(|operand| {
                            operand_field(operand)
                                .is_some_and(|field| field == "locus")
                                .then(|| spatial_by_record.get(&(scope, operand.object_index?)))
                                .flatten()
                                .copied()
                        });
                        let entity = measured.next()?;
                        if measured.next().is_some() || entity.sketch != sketch {
                            return None;
                        }
                        spatial_radial_dimension_definition(
                            entity,
                            native_kind.as_str(),
                            expected,
                            parameter,
                            linear_tolerance,
                        )
                    });
                    let owner_scoped = (|| -> Option<SpatialSketchConstraintDefinition> {
                        if operands.len() != 1
                            || operands[0].native_kind != "dimension_companion"
                            || !operand_field(&operands[0]).is_some_and(|field| {
                                field == "companion" || field == "companion_payload"
                            })
                        {
                            return None;
                        }
                        let parameter_id = parameter.as_ref()?;
                        if !once_constrained.contains(parameter_id) {
                            return None;
                        }
                        let parameter = parameters_by_id.get(parameter_id)?;
                        let value = effective_value(parameter);
                        let line_length = owner_scoped_spatial_line_length_dimension_definition(
                            spatial_entities,
                            &sketch,
                            parameter,
                            value,
                            parameter_id,
                            linear_tolerance,
                        );
                        line_length
                            .or_else(|| {
                                unique_spatial_parallel_line_dimension_definition(
                                    spatial_entities,
                                    &sketch,
                                    parameter,
                                    value,
                                    parameter_id,
                                    linear_tolerance,
                                )
                            })
                            .or_else(|| {
                                owner_scoped_spatial_repeated_profile_line_distance_definition(
                                    spatial_entities,
                                    spatial_sketches,
                                    &sketch,
                                    parameter,
                                    value,
                                    parameter_id,
                                    linear_tolerance,
                                )
                            })
                            .or_else(|| {
                                owner_scoped_spatial_parallel_line_set_dimension_definition(
                                    spatial_entities,
                                    &sketch,
                                    parameter,
                                    value,
                                    parameter_id,
                                    linear_tolerance,
                                )
                            })
                    })();
                    let state_zero = (|| -> Option<SpatialSketchConstraintDefinition> {
                        if native_state != Some(0) {
                            return None;
                        }
                        let scope = native_stream(constraint.native_ref.as_deref()?)?;
                        let mut owner_roles = operands
                            .iter()
                            .filter(|operand| operand_field(operand) == Some("owner"));
                        let owner_role = owner_roles.next()?.field.as_ref()?.role?;
                        if owner_roles.next().is_some() {
                            return None;
                        }
                        let mut locus_entities = Vec::new();
                        for operand in operands
                            .iter()
                            .filter(|operand| operand_field(operand) == Some("locus"))
                        {
                            let entity = spatial_by_record
                                .get(&(scope, operand.object_index?))
                                .copied()?;
                            if entity.sketch != sketch {
                                return None;
                            }
                            locus_entities.push(entity);
                        }
                        let [first, second] = locus_entities.as_slice() else {
                            return None;
                        };
                        if first.id() == second.id() {
                            return None;
                        }
                        spatial_state_zero_group_relation(
                            first,
                            second,
                            owner_role,
                            linear_tolerance,
                        )
                    })();
                    let stated = symmetry.or(offset).or(state_zero).or(distance).or(radial);
                    if stated.is_none() && owner_scoped.is_some() {
                        found_by_size.insert(constraint.id.as_str().to_owned());
                    }
                    stated
                        .or(owner_scoped)
                        .unwrap_or(SpatialSketchConstraintDefinition::Native {
                            native_kind,
                            native_state,
                            parameter,
                            operands,
                        })
                }
                _ => return None,
            };
            let definition = definition.consistent()?;
            Some(SpatialSketchConstraint {
                id: constraint.id,
                sketch,
                definition,
                driving: constraint.driving,
                native_ref: constraint.native_ref,
            })
        })();
        if let Some(projected_constraint) = projected_constraint {
            projected.push(projected_constraint);
        }
    }

    let retained_parameter_ids = projected
        .iter()
        .filter_map(|constraint| spatial_constraint_parameter(&constraint.definition));
    let mut retained_parameters = HashSet::new();
    for parameter in retained_parameter_ids {
        let id = parameter.clone();
        retained_parameters.insert(id);
    }
    let mut owners_by_record = HashMap::new();
    for owner in owners {
        if let Some(scope) = native_stream(owner.id()) {
            owners_by_record.insert((scope, owner.record_index()), owner);
        }
    }
    let mut companions_by_record = HashMap::new();
    for companion in companions {
        if let Some(scope) = native_stream(companion.id()) {
            companions_by_record.insert((scope, companion.record_index()), companion);
        }
    }
    let mut missing = Vec::new();
    for parameter_id in source_parameters.difference(&retained_parameters) {
        missing.push(parameter_id);
    }
    missing.sort_by(|first, second| first.as_str().cmp(second.as_str()));
    for parameter_id in missing {
        let Some(parameter) = parameters_by_id.get(parameter_id) else {
            continue;
        };
        let Some(scope) = native_stream(&parameter.id) else {
            continue;
        };
        let Some(owner_record_index) = parameter.owner_record_index() else {
            continue;
        };
        let Some(owner) = owners_by_record.get(&(scope, owner_record_index)) else {
            continue;
        };
        let Some(companion) = companions_by_record.get(&(scope, owner.companion_record_index()))
        else {
            continue;
        };
        let Some(sketch) = spatial_by_scope.get(&(scope, owner.scope_record_index())) else {
            continue;
        };
        let sketch = (*sketch).clone();
        let native_ref = companion.id().to_owned();
        let constraint_native_ref = companion.id().to_owned();
        let definition = SpatialSketchConstraintDefinition::Native {
            native_kind: parameter.dimension_kind(),
            native_state: None,
            parameter: Some(parameter_id.clone()),
            operands: vec![SketchNativeOperand {
                native_kind: cadmpeg_core::nonblank_literal!("dimension_companion"),
                field: Some(NativeOperandField {
                    name: if companion
                        .payload()
                        .is_none_or(|payload| payload.byte_length() == 0)
                    {
                        cadmpeg_core::nonblank_literal!("companion")
                    } else {
                        cadmpeg_core::nonblank_literal!("companion_payload")
                    },
                    role: None,
                }),
                object_index: Some(companion.record_index()),
                native_ref: Some(native_ref),
            }],
        }
        .consistent();
        let Some(definition) = definition else {
            continue;
        };
        projected.push(SpatialSketchConstraint {
            id: cadmpeg_f3d_native::ids::neutral_dimension_constraint_id(
                parameter_id,
                "companion-payload",
            ),
            sketch,
            definition,
            driving: stored_driving(parameter, &readings)
                .or_else(|| source_driving.get(parameter_id).copied()),
            native_ref: Some(constraint_native_ref),
        });
    }
    let mut spatial_by_container = HashMap::new();
    for placement in placements {
        if let (Some(container), Some(sketch)) = (
            placement.owner_key(),
            spatial_by_planar_id.get(&crate::record_ids::neutral_sketch_id(placement)),
        ) {
            spatial_by_container.insert(container, sketch);
        }
    }
    let mut read = Vec::new();
    for frame in payload_frames
        .iter()
        .filter(|frame| typed_frames.contains(frame.id.as_str()))
    {
        let relation = (|| {
            let scope = native_stream(&frame.id)?;
            let sketch = *spatial_by_container.get(&(scope, frame.owner_reference))?;
            let owner = owners_by_record.get(&(scope, frame.governing_owner_record_index))?;
            let parameter = *parameters_by_record.get(&(scope, owner.parameter_record_index()))?;
            let parameter_id = crate::record_ids::neutral_parameter_id(parameter);
            let driving = stored_driving(parameter, &readings);
            let expected = parameter_lengths.get(&parameter_id)?.abs();
            let measured = frame
                .return_members()
                .iter()
                .map(|member| spatial_by_record.get(&(scope, member.get())).copied())
                .collect::<Option<Vec<_>>>()?;
            let kind = parameter.dimension_kind();
            let definition = match measured.as_slice() {
                [circle] if circle.sketch == *sketch => spatial_radial_dimension_definition(
                    circle,
                    kind.as_str(),
                    expected,
                    &parameter_id,
                    linear_tolerance,
                ),
                _ if states_aligned_distance(frame.kind_mask(), &measured) => {
                    spatial_distance_dimension_definition(
                        &measured,
                        sketch,
                        kind.as_str(),
                        expected,
                        &parameter_id,
                        linear_tolerance,
                    )
                }
                [first, second] if first.sketch == *sketch && second.sketch == *sketch => {
                    planar.other_kinds.insert(parameter_id.clone());
                    None
                }
                _ => None,
            }?
            .consistent()?;
            Some((
                parameter_id.clone(),
                SpatialSketchConstraint {
                    id: cadmpeg_f3d_native::ids::neutral_dimension_constraint_id(
                        &parameter_id,
                        "annotation",
                    ),
                    sketch: sketch.clone(),
                    definition,
                    driving,
                    native_ref: Some(frame.id.clone()),
                },
            ))
        })();
        read.extend(relation);
    }
    let entities = spatial_entities
        .iter()
        .map(|entity| (entity.id(), &entity.geometry))
        .collect();
    let mut spatial = merge_spatial_typed_frames(
        projected,
        read,
        planar,
        &frames_with_foreign_members(inputs),
        |a, b| same_spatial_statement(a, b, &entities, linear_tolerance),
    );
    found_by_size.retain(|id| {
        spatial
            .constraints
            .iter()
            .any(|constraint| constraint.id.as_str() == id)
    });
    spatial.conflicts.found_by_size = found_by_size;
    spatial
}

/// The relations of the planar reading that no spatial relation states.
#[derive(Default)]
struct PlanarRelations {
    /// Repeated measures, each with its planar or spatial sketch.
    repeated: Vec<(ParameterId, String, RepeatedMeasure)>,
    /// The parameters with another relation in a planar sketch.
    elsewhere: BTreeSet<ParameterId>,
    /// The parameters with another relation of the plane of a spatial sketch,
    /// which the planar pass compares with their typed frames.
    unprojected: HashSet<ParameterId>,
    /// The parameters with a typed frame of a kind that has no spatial relation.
    other_kinds: HashSet<ParameterId>,
}

/// Whether a linear dimension of `kind_mask` measures the shortest distance of
/// the `measured` entities, and not a component of it or a diameter.
fn states_aligned_distance(
    kind_mask: Option<u64>,
    measured: &[&crate::design::sketches::SpatialSketchEntity],
) -> bool {
    if measured
        .iter()
        .all(|entity| matches!(entity.geometry, SpatialSketchGeometry::Point { .. }))
    {
        kind_mask == Some(ALIGNED_KIND)
    } else {
        kind_mask != Some(LINEAR_DIAMETER_KIND)
    }
}

/// The members of a relation that a search of the solved geometry for the value
/// of its parameter finds.
fn repeated_spatial_measure_members(
    definition: &SpatialSketchConstraintDefinition,
) -> Option<MeasuredMembers> {
    use SpatialSketchConstraintDefinition as Definition;

    match definition {
        Definition::RepeatedLineLength { entities, .. } => {
            Some(MeasuredMembers::Lines(entities.len()))
        }
        Definition::RepeatedParallelLineDistance { pairs, .. } => {
            Some(MeasuredMembers::Pairs(pairs.len()))
        }
        Definition::ParallelLineSetDistance { first, second, .. } => first
            .len()
            .checked_add(second.len())
            .map(MeasuredMembers::CarrierLines),
        _ => None,
    }
}

/// Whether two definitions are equal, name one pair in either order, or are the
/// length of a line and the distance of its ends.
fn same_spatial_statement(
    a: &SpatialSketchConstraintDefinition,
    b: &SpatialSketchConstraintDefinition,
    entities: &HashMap<&SpatialSketchEntityId, &SpatialSketchGeometry>,
    linear_tolerance: f64,
) -> bool {
    use SpatialSketchConstraintDefinition as Definition;

    let exchanged = match b.clone() {
        Definition::PointDistance {
            first,
            second,
            parameter,
        } => Some(Definition::PointDistance {
            first: second,
            second: first,
            parameter,
        }),
        Definition::ParallelLineDistance {
            first,
            second,
            parameter,
        } => Some(Definition::ParallelLineDistance {
            first: second,
            second: first,
            parameter,
        }),
        _ => None,
    };
    if a == b || exchanged.is_some_and(|exchanged| *a == exchanged) {
        return true;
    }
    let (Definition::LineLength { entity, .. }, Definition::PointDistance { first, second, .. }) =
        (a, b)
    else {
        return false;
    };
    let [Some(SpatialSketchGeometry::Line { start, end }), Some(SpatialSketchGeometry::Point { position: first }), Some(SpatialSketchGeometry::Point { position: second })] =
        [entity, first, second].map(|id| entities.get(id).copied())
    else {
        return false;
    };
    let ends = |a: &FinitePoint3, b: &FinitePoint3| {
        spatial_points_close(start.get(), a.get(), linear_tolerance)
            && spatial_points_close(end.get(), b.get(), linear_tolerance)
    };
    ends(first, second) || ends(second, first)
}

/// Give a parameter that has only native relations and repeated measures the
/// relation that its typed frames `read`, under the conditions of the planar
/// form (DR-1285).
fn merge_spatial_typed_frames(
    mut projected: Vec<SpatialSketchConstraint>,
    read: Vec<(ParameterId, SpatialSketchConstraint)>,
    planar: PlanarRelations,
    foreign: &HashSet<&str>,
    same: impl Fn(&SpatialSketchConstraintDefinition, &SpatialSketchConstraintDefinition) -> bool,
) -> SpatialDimensions {
    let stated = |constraint: &SpatialSketchConstraint| {
        spatial_constraint_parameter(&constraint.definition).cloned()
    };
    let mut relations = ParameterRelations::new(
        projected
            .iter()
            .filter_map(|constraint| {
                Some((
                    stated(constraint)?,
                    constraint.sketch.as_str().to_owned(),
                    RepeatedMeasure {
                        constraint: constraint.id.as_str().to_owned(),
                        members: repeated_spatial_measure_members(&constraint.definition)?,
                    },
                ))
            })
            .chain(planar.repeated),
    );
    for constraint in projected.iter().filter(|constraint| {
        !matches!(
            constraint.definition,
            SpatialSketchConstraintDefinition::Native { .. }
        ) && repeated_spatial_measure_members(&constraint.definition).is_none()
    }) {
        if let Some(parameter) = stated(constraint) {
            relations.settle(&parameter, Some(constraint.definition.clone()));
        }
    }
    for parameter in &planar.elsewhere {
        relations.settle(parameter, None);
    }
    let mut kept = BTreeSet::new();
    let mut added = Vec::new();
    for (parameter, relation) in read {
        let Some(frame) = relation
            .native_ref
            .clone()
            .filter(|_| !planar.unprojected.contains(&parameter))
        else {
            continue;
        };
        let settled = relations.settled_same(std::iter::once(&parameter), |settled| {
            settled
                .as_ref()
                .is_some_and(|settled| same(settled, &relation.definition))
        });
        match settled {
            None => added.push((parameter, frame, relation)),
            Some(false) => {
                kept.insert(frame);
            }
            Some(true) => {}
        }
    }
    let takes_place = |parameter: &ParameterId, frame: &str, relation: &SpatialSketchConstraint| {
        relations.yield_to(
            std::iter::once(parameter),
            &relation.sketch.as_str().to_owned(),
            !foreign.contains(frame),
        )
    };
    let mut first = HashMap::new();
    let mut contradicted = planar.other_kinds;
    let mut placed = HashSet::new();
    for (parameter, frame, relation) in &added {
        let first: &SpatialSketchConstraint = first.entry(parameter).or_insert(relation);
        if first.sketch != relation.sketch || !same(&first.definition, &relation.definition) {
            contradicted.insert(parameter.clone());
        }
        if takes_place(parameter, frame, relation) {
            placed.insert(parameter.clone());
        }
    }
    let mut replaced = Vec::new();
    let mut stated_frames = HashSet::new();
    let mut of_parameter = BTreeMap::new();
    for (parameter, frame, relation) in added {
        let measures = relations.measures(std::iter::once(&parameter));
        if contradicted.contains(&parameter) || !placed.contains(&parameter) {
            if measures.is_some() {
                kept.insert(frame);
            }
            continue;
        }
        let takes_place = takes_place(&parameter, &frame, &relation);
        stated_frames.insert(frame.clone());
        if let Some(measures) = measures {
            replaced.push(ReplacedMeasures { frame, measures });
        }
        if takes_place {
            of_parameter.entry(parameter).or_insert(relation);
        }
    }
    projected.retain(|constraint| {
        let Some(parameter) = stated(constraint) else {
            return true;
        };
        let Some(relation) = of_parameter.get_mut(&parameter) else {
            return true;
        };
        relation.driving = relation.driving.or(constraint.driving);
        false
    });
    projected.extend(of_parameter.into_values());
    SpatialDimensions {
        constraints: projected,
        conflicts: TypedFrameConflicts {
            kept: kept.into_iter().collect(),
            replaced,
            ..TypedFrameConflicts::default()
        },
        stated_frames,
    }
}

/// The distance of two points or lines of `sketch` that a linear dimension of
/// `expected` millimetres states.
fn spatial_distance_dimension_definition(
    measured: &[&crate::design::sketches::SpatialSketchEntity],
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    source_kind: &str,
    expected: f64,
    parameter: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<SpatialSketchConstraintDefinition> {
    let [first, second] = measured else {
        return None;
    };
    if !source_kind.starts_with("Linear Dimension")
        || first.sketch != *sketch
        || second.sketch != *sketch
        || first.id() == second.id()
    {
        return None;
    }
    let shapes = [first, second].map(|entity| entity.geometry.point_or_line());
    let [Some(first_shape), Some(second_shape)] = shapes else {
        return None;
    };
    if !separated_by(first_shape, second_shape, expected, linear_tolerance) {
        return None;
    }
    let [first, second] = [first, second].map(|entity| entity.id().clone());
    let parameter = parameter.clone();
    Some(match (first_shape, second_shape) {
        (Shape::Point(_), Shape::Point(_)) => SpatialSketchConstraintDefinition::PointDistance {
            first,
            second,
            parameter,
        },
        (Shape::Point(_), _) => SpatialSketchConstraintDefinition::PointLineDistance {
            point: first,
            line: second,
            parameter,
        },
        (_, Shape::Point(_)) => SpatialSketchConstraintDefinition::PointLineDistance {
            point: second,
            line: first,
            parameter,
        },
        _ => SpatialSketchConstraintDefinition::ParallelLineDistance {
            first,
            second,
            parameter,
        },
    })
}

fn owner_scoped_spatial_line_length_dimension_definition(
    entities: &[crate::design::sketches::SpatialSketchEntity],
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SpatialSketchConstraintDefinition> {
    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;

    let expected = linear_dimension_length(parameter, value)?;
    let matches = sketch_shapes(entities, sketch).lines_of_length(expected, linear_tolerance);
    match matches.as_slice() {
        [] => None,
        [entity] => Some(Definition::LineLength {
            entity: (*entity).clone(),
            parameter: parameter_id.clone(),
        }),
        _ => Some(Definition::RepeatedLineLength {
            entities: matches.into_iter().cloned().collect(),
            parameter: parameter_id.clone(),
        }),
    }
}

fn unique_spatial_parallel_line_dimension_definition(
    entities: &[crate::design::sketches::SpatialSketchEntity],
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SpatialSketchConstraintDefinition> {
    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;

    let expected = linear_dimension_length(parameter, value)?;
    let [first, second] = sketch_shapes(entities, sketch)
        .only_parallel_lines(expected, linear_tolerance)?
        .map(Clone::clone);
    Some(Definition::ParallelLineDistance {
        first,
        second,
        parameter: parameter_id.clone(),
    })
}

fn owner_scoped_spatial_repeated_profile_line_distance_definition(
    entities: &[crate::design::sketches::SpatialSketchEntity],
    sketches: &[crate::design::sketches::SpatialSketch],
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SpatialSketchConstraintDefinition> {
    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;

    let expected = linear_dimension_length(parameter, value)?.abs();
    let mut entities_by_id = HashMap::new();
    for entity in entities.iter().filter(|entity| &entity.sketch == sketch) {
        entities_by_id.insert(entity.id(), entity);
    }
    let sketch = sketches.iter().find(|candidate| &candidate.id == sketch)?;
    let mut seen_pairs = HashSet::new();
    let mut used_entities = HashSet::new();
    let mut pairs = Vec::new();
    for profile in &sketch.profiles {
        if profile.boundary.len() < 4 {
            continue;
        }
        for (first_member, second_member) in profile
            .boundary
            .iter()
            .zip(profile.boundary.iter().cycle().skip(2))
        {
            let first_id = &first_member.entity;
            let second_id = &second_member.entity;
            let key = if first_id < second_id {
                (first_id, second_id)
            } else {
                (second_id, first_id)
            };
            if seen_pairs.contains(&key) {
                continue;
            }
            seen_pairs.insert(key);
            let first = entities_by_id.get(first_id)?.geometry.straight();
            let second = entities_by_id.get(second_id)?.geometry.straight();
            let (Some(first), Some(second)) = (first, second) else {
                continue;
            };
            if !separated_by(
                Shape::Line(first),
                Shape::Line(second),
                expected,
                linear_tolerance,
            ) {
                continue;
            }
            if used_entities.contains(first_id) || used_entities.contains(second_id) {
                return None;
            }
            used_entities.insert(first_id);
            used_entities.insert(second_id);
            pairs.push(SpatialSketchEntityPair {
                first: first_id.clone(),
                second: second_id.clone(),
            });
        }
    }
    (pairs.len() >= 2).then(|| Definition::RepeatedParallelLineDistance {
        pairs,
        parameter: parameter_id.clone(),
    })
}

fn owner_scoped_spatial_parallel_line_set_dimension_definition(
    entities: &[crate::design::sketches::SpatialSketchEntity],
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    parameter: &DesignParameter,
    value: f64,
    parameter_id: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SpatialSketchConstraintDefinition> {
    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;

    let expected = linear_dimension_length(parameter, value)?;
    let [first, second] =
        sketch_shapes(entities, sketch).only_line_carrier_pair(expected, linear_tolerance)?;
    Some(Definition::ParallelLineSetDistance {
        first: first.into_iter().cloned().collect(),
        second: second.into_iter().cloned().collect(),
        parameter: parameter_id.clone(),
    })
}

fn operand_field(operand: &crate::design::sketches::SketchNativeOperand) -> Option<&str> {
    operand.field.as_ref().map(|field| field.name.as_str())
}

fn operand_role(operand: &crate::design::sketches::SketchNativeOperand) -> Option<u32> {
    operand.field.as_ref().and_then(|field| field.role)
}

fn spatial_reflection_symmetry(
    native_kind: &str,
    native_state: Option<u64>,
    operands: &[crate::design::sketches::SketchNativeOperand],
    native_ref: Option<&str>,
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    spatial_by_record: &HashMap<(&str, u32), &crate::design::sketches::SpatialSketchEntity>,
) -> Option<crate::design::sketches::SpatialSketchConstraintDefinition> {
    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;

    if !native_kind.starts_with("Linear Dimension") || native_state != Some(0) {
        return None;
    }
    let mut owners = operands
        .iter()
        .filter(|operand| operand_field(operand) == Some("owner"));
    let owner = owners.next()?;
    if owners.next().is_some() {
        return None;
    }
    if operand_role(owner).is_none_or(|role| {
        cadmpeg_f3d_native::records::sketch_relations::constraint_kinds_iter(u64::from(role))
            .all(|kind| kind != SketchConstraintKind::Symmetry)
    }) {
        return None;
    }
    let scope = native_stream(native_ref?)?;
    let mut loci = operands
        .iter()
        .filter(|operand| operand_field(operand) == Some("locus"));
    let mut entity_for = || {
        let operand = loci.next()?;
        spatial_by_record
            .get(&(scope, operand.object_index?))
            .copied()
    };
    let entities = [entity_for()?, entity_for()?, entity_for()?];
    if loci.next().is_some() {
        return None;
    }
    let [first, second, third] = entities;
    if entities.iter().any(|entity| &entity.sketch != sketch)
        || first.id() == second.id()
        || first.id() == third.id()
        || second.id() == third.id()
    {
        return None;
    }
    let mut points = [None; 2];
    let mut point_slots = points.iter_mut();
    let mut axis = None;
    for entity in entities {
        match entity.geometry {
            SpatialSketchGeometry::Point { position } => {
                let slot = point_slots.next()?;
                *slot = Some((entity, position.get()));
            }
            SpatialSketchGeometry::Line { start, end } if axis.is_none() => {
                axis = Some((entity, start.get(), end.get()));
            }
            _ => return None,
        }
    }
    let [Some((first, first_position)), Some((second, second_position))] = points else {
        return None;
    };
    let (axis, axis_start, axis_end) = axis?;
    cadmpeg_ir::eval::spatial_points_are_reflections(
        first_position,
        second_position,
        axis_start,
        axis_end,
    )
    .then(|| Definition::Symmetric {
        first: first.id().clone(),
        second: second.id().clone(),
        axis: axis.id().clone(),
    })
}

fn spatial_counted_offset_dimension_definition(
    native: (
        &str,
        Option<u64>,
        &[crate::design::sketches::SketchNativeOperand],
    ),
    measurement: (&cadmpeg_ir::design::ids::ParameterId, f64),
    sketch: &cadmpeg_ir::design::ids::SpatialSketchId,
    spatial_sketches: &[crate::design::sketches::SpatialSketch],
    spatial_by_record: &HashMap<(&str, u32), &crate::design::sketches::SpatialSketchEntity>,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SpatialSketchConstraintDefinition> {
    use cadmpeg_ir::scalar::Length;

    use crate::design::sketches::SpatialSketchConstraintDefinition as Definition;

    let (native_kind, native_state, operands) = native;
    let (parameter, value) = measurement;
    let distance = value.abs();

    if !native_kind.starts_with("Linear Dimension")
        || native_state != Some(0x20)
        || !distance.is_finite()
        || distance <= EPS_DIMENSIONS_SPATIAL_COUNTED_OFFSET_DIMENSION_DEFINITION_E9
    {
        return None;
    }
    let scope = operands
        .iter()
        .find_map(|operand| native_stream(operand.native_ref.as_deref()?))?;
    let owner_position = operands
        .iter()
        .take_while(|operand| operand_field(operand) == Some("locus"))
        .count();
    let loci = &operands[..owner_position];
    let (owner, returns) = operands.get(owner_position..)?.split_first()?;
    if operand_field(owner) != Some("owner")
        || owner.native_kind != "record"
        || operand_role(owner) != Some(0)
        || loci.iter().any(|operand| operand.native_kind != "curve")
        || returns.iter().any(|operand| {
            operand.native_kind != "curve"
                || operand_field(operand) != Some("return")
                || operand_role(operand).is_some()
        })
        || loci.len() < 2
        || !loci.len().is_multiple_of(2)
        || returns.len() != loci.len()
    {
        return None;
    }
    let source_count = loci
        .iter()
        .position(|operand| operand_role(operand) == Some(0))?;
    if source_count == 0
        || source_count.checked_mul(2_usize) != Some(loci.len())
        || loci[..source_count]
            .iter()
            .any(|operand| operand_role(operand) == Some(0))
        || loci[source_count..]
            .iter()
            .any(|operand| operand_role(operand) != Some(0))
    {
        return None;
    }
    let mut roles = HashMap::new();
    for operand in loci {
        roles.insert(operand.object_index?, operand_role(operand)?);
    }
    if roles.len() != loci.len() {
        return None;
    }
    let mut result_records = HashSet::new();
    for pair in returns.chunks_exact(2) {
        result_records.insert(pair[1].object_index?);
    }
    let mut result_ids = HashSet::new();
    for record in &result_records {
        if let Some(entity) = spatial_by_record.get(&(scope, *record)) {
            result_ids.insert(entity.id());
        }
    }
    if result_ids.len() != result_records.len() {
        return None;
    }
    let spatial = spatial_sketches
        .iter()
        .find(|candidate| &candidate.id == sketch)?;
    let mut matching_profiles = spatial.profiles.iter().filter(|profile| {
        profile
            .boundary
            .iter()
            .all(|use_| result_ids.contains(&use_.entity))
            && result_ids
                .iter()
                .all(|id| profile.boundary.iter().any(|use_| &use_.entity == *id))
    });
    let profile = matching_profiles.next()?;
    let normal = profile.normal;
    if matching_profiles.next().is_some() {
        return None;
    }
    let mut sources = Vec::new();
    let mut results = Vec::new();
    let mut used = HashSet::new();
    for operands in returns.chunks_exact(2) {
        let source_record = operands[0].object_index?;
        let result_record = operands[1].object_index?;
        if !matches!(roles.get(&source_record), Some(role) if *role != 0)
            || roles.get(&result_record) != Some(&0)
            || !used.insert(source_record)
            || !used.insert(result_record)
        {
            return None;
        }
        let source = *spatial_by_record.get(&(scope, source_record))?;
        let result = *spatial_by_record.get(&(scope, result_record))?;
        if source.sketch != *sketch
            || result.sketch != *sketch
            || !source.geometry.is_curve()
            || !result.geometry.is_curve()
        {
            return None;
        }
        let measured = crate::design::curve_offset::spatial_curve_offset(
            &source.geometry,
            &result.geometry,
            profile,
            linear_tolerance,
        )?;
        if measured <= EPS_DIMENSIONS_SPATIAL_COUNTED_OFFSET_DIMENSION_DEFINITION_E9
            || !linear_measurement_matches(measured, distance, linear_tolerance)
        {
            return None;
        }
        sources.push(source);
        results.push(result);
    }
    let parameter = offset_parameter(parameter, distance, value, linear_tolerance)?;
    Some(Definition::Offset {
        sources: sources.iter().map(|source| source.id().clone()).collect(),
        results: results.iter().map(|result| result.id().clone()).collect(),
        normal,
        distance: Length::new(distance)?.try_into().ok()?,
        parameter: Some(parameter),
    })
}

fn spatial_radial_dimension_definition(
    entity: &crate::design::sketches::SpatialSketchEntity,
    source_kind: &str,
    expected: f64,
    parameter: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<SpatialSketchConstraintDefinition> {
    let radius = match &entity.geometry {
        SpatialSketchGeometry::Circle { radius, .. }
        | SpatialSketchGeometry::Arc { radius, .. } => radius.get(),
        _ => return None,
    };
    Some(SpatialSketchConstraintDefinition::Radial {
        entity: entity.id().clone(),
        measure: radial_measure(source_kind, radius, expected, linear_tolerance)?,
        parameter: parameter.clone(),
    })
}

fn radial_measure(
    source_kind: &str,
    radius: f64,
    expected: f64,
    linear_tolerance: f64,
) -> Option<RadialMeasure> {
    let (measure, measured) = if source_kind.starts_with("Radius Dimension")
        || source_kind.starts_with("Radial Dimension")
    {
        (RadialMeasure::Radius, radius)
    } else if source_kind.starts_with("Diameter Dimension") {
        (RadialMeasure::Diameter, 2.0 * radius)
    } else {
        return None;
    };
    (expected > 0.0 && linear_measurement_matches(measured, expected, linear_tolerance))
        .then_some(measure)
}

/// The largest difference of two sizes that one dimension can state, in
/// millimetres.
const SAME_SIZE: f64 = 1e-3;

/// Whether a radial `parameter` states `size`, in millimetres, for `circle`.
fn sizes_circle(
    parameter: &DesignParameter,
    circle: &SketchCurveIdentity,
    size: f64,
    linear_tolerance: f64,
) -> bool {
    let Some(SketchCurveGeometry::Arc { radius, .. }) = &circle.geometry else {
        return false;
    };
    radial_measure(
        parameter.source_kind_str(),
        radius.get(),
        size,
        linear_tolerance,
    )
    .is_some()
}

/// Whether the value of a radial `parameter` is the size of `circle`.
pub(crate) fn states_size_of_circle(
    scope: &str,
    parameter: &DesignParameter,
    circle: &SketchCurveIdentity,
    readings: &HashMap<(&str, u32), FrameReading>,
) -> bool {
    let size = effective_parameter_value(scope, parameter, readings) * MM_PER_CM;
    sizes_circle(parameter, circle, size, SAME_SIZE)
}

/// Whether the radius that `frame` stores and the value of its `parameter`
/// are both the size of `circle`. The value takes no tolerance, so the
/// projection states the dimension at each linear tolerance.
pub(crate) fn frame_measures_circle(
    scope: &str,
    frame: &DesignDimensionAnnotationFrame,
    parameter: &DesignParameter,
    circle: &SketchCurveIdentity,
    readings: &HashMap<(&str, u32), FrameReading>,
) -> bool {
    let size = effective_parameter_value(scope, parameter, readings) * MM_PER_CM;
    design_dimension_unit(parameter)
        && sizes_circle(parameter, circle, size, 0.0)
        && measured_value(frame.annotation_bytes(), parameter)
            .is_some_and(|measured| sizes_circle(parameter, circle, measured, SAME_SIZE))
}

/// Whether two or more members are `named`, none is absent, and none occurs
/// twice.
pub(crate) fn each_names_its_own<T: Eq + std::hash::Hash>(
    named: impl IntoIterator<Item = Option<T>>,
) -> bool {
    let mut members = HashSet::new();
    named
        .into_iter()
        .all(|member| member.is_some_and(|member| members.insert(member)))
        && members.len() >= 2
}

/// Whether two or more circles or arcs of `curves`, those of one sketch, have
/// the size that a radial `parameter` states. The companion reading then
/// relates all of them, unless each parameter of that size has a frame that
/// names a circle of its own (DR-1285).
pub(crate) fn repeats_a_radial_size<'a>(
    scope: &str,
    parameter: &DesignParameter,
    curves: impl Iterator<Item = &'a SketchCurveIdentity>,
    readings: &HashMap<(&str, u32), FrameReading>,
) -> bool {
    curves
        .filter(|curve| states_size_of_circle(scope, parameter, curve, readings))
        .nth(1)
        .is_some()
}

fn repeated_linear_dimension(
    candidates: &[crate::design::sketches::SketchConstraintDefinition],
    parameter: cadmpeg_ir::design::ids::ParameterId,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::{
        SketchConstraintDefinition as Definition, SketchDistanceMeasurement as Measurement,
    };

    if candidates.len() < 2 {
        return None;
    }
    let mut entities = HashSet::new();
    let mut measurements = Vec::new();
    for candidate in candidates {
        let (first, second, measurement) = match candidate {
            Definition::Distance { entities: pair, .. } => {
                let [first, second] = pair.as_slice() else {
                    return None;
                };
                (
                    first,
                    second,
                    Measurement::Distance {
                        first: SketchLocus::Entity(first.clone()),
                        second: SketchLocus::Entity(second.clone()),
                    },
                )
            }
            Definition::HorizontalDistance { first, second, .. } => (
                locus_entity_id(first),
                locus_entity_id(second),
                Measurement::Horizontal {
                    first: first.clone(),
                    second: second.clone(),
                },
            ),
            Definition::VerticalDistance { first, second, .. } => (
                locus_entity_id(first),
                locus_entity_id(second),
                Measurement::Vertical {
                    first: first.clone(),
                    second: second.clone(),
                },
            ),
            _ => return None,
        };
        if first == second || entities.contains(first) || entities.contains(second) {
            return None;
        }
        entities.insert(first);
        entities.insert(second);
        measurements.push(measurement);
    }
    Some(Definition::RepeatedDistance {
        measurements,
        parameter,
    })
}

fn locus_entity_id(
    locus: &cadmpeg_ir::design::stated_relation::SketchLocus,
) -> &cadmpeg_ir::design::ids::SketchEntityId {
    match locus {
        SketchLocus::Entity(entity)
        | SketchLocus::Start(entity)
        | SketchLocus::End(entity)
        | SketchLocus::Center(entity) => entity,
    }
}

pub(super) fn null_locus_dimension_definition(
    pair: &DesignDimensionLocusPair,
    entity: &crate::design::sketches::SketchEntity,
    source_kind: &str,
    evaluated_value: f64,
    parameter: cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    if let Some(definition) = radial_dimension_definition_at_tolerance(
        entity,
        source_kind,
        evaluated_value,
        parameter.clone(),
        linear_tolerance,
    ) {
        return Some(definition);
    }
    if cadmpeg_f3d_native::records::parameters::dimension_kind_stem(source_kind)
        != ANGULAR_DIMENSION_KIND
        || pair.loci()[0].role != 14
        || pair.loci()[1].role != 3
        || !matches!(
            entity.geometry,
            SketchGeometry::Curve(PlanarCurve::Line { .. })
        )
    {
        return None;
    }
    let horizontal_axis = SketchGeometry::line(Point2::new(0.0, 0.0), Point2::new(1.0, 0.0))?;
    line_angle_matches(
        &entity.geometry,
        &horizontal_axis,
        evaluated_value,
        linear_tolerance,
    )
    .then(|| Definition::AngleToAxis {
        entity: entity.id().clone(),
        axis: SketchAxis::Horizontal,
        parameter,
    })
}

fn radial_dimension_definition_at_tolerance(
    entity: &crate::design::sketches::SketchEntity,
    source_kind: &str,
    evaluated_value: f64,
    parameter: cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let radius = match &entity.geometry {
        SketchGeometry::Curve(
            PlanarCurve::Circle { radius, .. } | PlanarCurve::Arc { radius, .. },
        ) => radius.get(),
        _ => return None,
    };
    let measure = radial_measure(
        source_kind,
        radius,
        evaluated_value * MM_PER_CM,
        linear_tolerance,
    )?;
    let entity = entity.id().clone();
    Some(if measure == RadialMeasure::Radius {
        Definition::Radius { entity, parameter }
    } else {
        Definition::Diameter { entity, parameter }
    })
}

/// The major or minor radius of an ellipse that a linear annotation with kind
/// mask `0x1000000` or `0x2000000` measures from its null locus, where the
/// evaluated parameter equals that radius of the solved ellipse.
fn annotation_ellipse_radius_definition(
    frame: &DesignDimensionAnnotationFrame,
    entity: &crate::design::sketches::SketchEntity,
    MeasuredParameter {
        parameter,
        id: parameter_id,
        value,
    }: MeasuredParameter<'_>,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let major = match frame.kind_mask()? {
        ELLIPSE_MAJOR_RADIUS_KIND => true,
        ELLIPSE_MINOR_RADIUS_KIND => false,
        _ => return None,
    };
    let [first, second] = frame.operands() else {
        return None;
    };
    if first.geometry_record_index.is_some()
        || second.geometry_record_index.is_none()
        || !parameter.source_kind_str().starts_with("Linear Dimension")
        || !design_dimension_unit(parameter)
    {
        return None;
    }
    let SketchGeometry::Curve(PlanarCurve::Ellipse {
        radii: [major_radius, minor_radius],
        ..
    }) = &entity.geometry
    else {
        return None;
    };
    let measured = if major { major_radius } else { minor_radius }.get();
    if value <= 0.0 || !linear_measurement_matches(measured, value * MM_PER_CM, linear_tolerance) {
        return None;
    }
    let entity = entity.id().clone();
    let parameter = parameter_id.clone();
    Some(if major {
        Definition::MajorRadius { entity, parameter }
    } else {
        Definition::MinorRadius { entity, parameter }
    })
}

/// Resolve a parameterized linear annotation that governs an offset pair.
///
/// Fusion stores this form without a generic sketch-relation record. The
/// explicit form returns both curves; the single-source form returns the
/// source and requires a unique generated result. A frame with one curve
/// operand of role `1`, `2`, or `6` and no null locus is read as the
/// single-source form when no locus group of its parameter projects as an
/// offset, no length, chord, or radius of the source equals the parameter,
/// and every candidate result is projected. In all forms, the source
/// curve has a null secondary identity, the generated result has a non-null
/// secondary identity, and the annotation's evaluated parameter selects the
/// parallel or concentric offset. Requiring all three facts avoids assigning
/// an arbitrary offset when the sketch contains several generated curves.
/// The offset distance is the size of the dimension: the value of the
/// parameter, or the measured value of the frame where the dimension is driven.
fn annotation_offset_dimension_definition(
    frame: &DesignDimensionAnnotationFrame,
    measured: MeasuredParameter<'_>,
    scope: &str,
    curves: &[SketchCurveIdentity],
    projected: &HashMap<(&str, u32), &crate::design::sketches::SketchEntity>,
    linear_tolerance: f64,
    governed_by_offset_group: bool,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let MeasuredParameter {
        parameter,
        id: parameter_id,
        value,
    } = measured;

    if frame.kind_mask() == Some(LINEAR_DIAMETER_KIND) {
        return None;
    }
    if !parameter.source_kind_str().starts_with("Linear Dimension")
        || !design_dimension_unit(parameter)
        || !linear_tolerance.is_finite()
        || linear_tolerance < 0.0
    {
        return None;
    }

    let curve_for_index = |record_index| {
        let mut matches = curves.iter().filter(|curve| {
            native_stream(&curve.id) == Some(scope)
                && curve.record_index == record_index
                && curve.owner_reference == Some(frame.owner_reference)
        });
        let curve = matches.next()?;
        matches.next().is_none().then_some(curve)
    };
    let non_null_indices = frame
        .operands()
        .iter()
        .filter_map(|operand| operand.geometry_record_index.map(std::num::NonZeroU32::get))
        .collect::<Vec<_>>();
    let null_locus_count = frame
        .operands()
        .iter()
        .filter(|operand| operand.geometry_record_index.is_none())
        .count();
    let one_operand = match frame.operands() {
        [operand] => {
            operand.geometry_record_index.is_some()
                && ONE_OPERAND_OFFSET_ROLES.contains(&operand.role)
                && !governed_by_offset_group
        }
        _ => false,
    };

    let explicit_pair = match non_null_indices.as_slice() {
        [first_index, second_index]
            if frame.operands().len() == 3
                && null_locus_count == 1
                && first_index != second_index =>
        {
            let first_curve = curve_for_index(*first_index)?;
            let second_curve = curve_for_index(*second_index)?;
            let (source_curve, result_curve) = match (
                first_curve.secondary_id == 0,
                second_curve.secondary_id == 0,
            ) {
                (true, false) => (first_curve, second_curve),
                (false, true) => (second_curve, first_curve),
                _ => return None,
            };
            Some((source_curve.record_index, Some(result_curve.record_index)))
        }
        _ => None,
    };
    let (source_record_index, explicit_result_record_index) = if let Some(pair) = explicit_pair {
        pair
    } else {
        match non_null_indices.as_slice() {
            [source_record_index]
                if (frame.operands().len() == 2 && null_locus_count == 1) || one_operand =>
            {
                let source_curve = curve_for_index(*source_record_index)?;
                (source_curve.secondary_id == 0).then_some((*source_record_index, None))?
            }
            _ => return None,
        }
    };

    let source = projected.get(&(scope, source_record_index))?;
    let expected = value * MM_PER_CM;
    if !expected.is_finite() {
        return None;
    }
    if one_operand
        && curve_measures(&source.geometry)
            .into_iter()
            .any(|measure| linear_measurement_matches(measure, expected, linear_tolerance))
    {
        return None;
    }

    let is_offset = |distance: f64| {
        distance.abs() > EPS_DIMENSIONS_ANNOTATION_OFFSET_DIMENSION_DEFINITION_E9
            && offset_parameter(parameter_id, distance.abs(), expected, linear_tolerance).is_some()
    };
    let (result, distance) = if let Some(result_record_index) = explicit_result_record_index {
        let result_curve = curve_for_index(result_record_index)?;
        if result_curve.secondary_id == 0 {
            return None;
        }
        let result = projected.get(&(scope, result_record_index))?;
        let distance = line_or_arc_offset(&source.geometry, &result.geometry)?;
        is_offset(distance).then_some((result, distance))?
    } else {
        let is_candidate = |curve: &SketchCurveIdentity| {
            native_stream(&curve.id) == Some(scope)
                && curve.record_index != source_record_index
                && curve.owner_reference == Some(frame.owner_reference)
                && curve.secondary_id != 0
        };
        if one_operand
            && curves.iter().any(|curve| {
                is_candidate(curve) && !projected.contains_key(&(scope, curve.record_index))
            })
        {
            return None;
        }
        let mut matches = curves
            .iter()
            .filter(|curve| is_candidate(curve))
            .filter_map(|curve| {
                let result = projected.get(&(scope, curve.record_index))?;
                let distance = line_or_arc_offset(&source.geometry, &result.geometry)?;
                is_offset(distance).then_some((result, distance))
            });
        let result = matches.next()?;
        if matches.next().is_some() {
            return None;
        }
        result
    };
    let parameter = offset_parameter(parameter_id, distance.abs(), expected, linear_tolerance)?;
    let CurveOffset { pairs, distance } =
        offset_of_pairs([[*source, *result]], |_, _| Some(distance))?;
    Some(Definition::Offset {
        pairs,
        distance,
        parameter: Some(parameter),
    })
}

const ONE_OPERAND_OFFSET_ROLES: [u32; 3] = [1, 2, 6];

fn curve_measures(geometry: &SketchGeometry) -> Vec<f64> {
    use std::f64::consts::TAU;

    match geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            vec![(end.u - start.u).hypot(end.v - start.v)]
        }
        SketchGeometry::Curve(PlanarCurve::Circle { radius, .. }) => {
            vec![radius.get(), TAU * radius.get()]
        }
        SketchGeometry::Curve(PlanarCurve::Arc {
            radius, start, end, ..
        }) => {
            let radius = radius.get();
            let sweep = f64::rem_euclid(end.get() - start.get(), TAU);
            vec![
                radius,
                2.0 * radius * (sweep / 2.0).sin().abs(),
                radius * sweep,
                radius * (TAU - sweep),
            ]
        }
        _ => Vec::new(),
    }
}

fn radial_locus_dimension_definition(
    loci: &[&crate::design::sketches::SketchEntity],
    all_entities: &[crate::design::sketches::SketchEntity],
    source_kind: &str,
    evaluated_value: f64,
    parameter: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<(crate::design::sketches::SketchConstraintDefinition, bool)> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let mut direct = Vec::new();
    for entity in loci {
        if let Some(result) = radial_dimension_definition_at_tolerance(
            entity,
            source_kind,
            evaluated_value,
            parameter.clone(),
            linear_tolerance,
        ) {
            direct.push(result);
        }
    }
    if direct.len() == 1 {
        return direct.pop().map(|definition| (definition, false));
    }
    if !direct.is_empty() {
        let radius = direct
            .iter()
            .all(|definition| matches!(definition, Definition::Radius { .. }));
        let diameter = direct
            .iter()
            .all(|definition| matches!(definition, Definition::Diameter { .. }));
        if !radius && !diameter {
            return None;
        }
        let mut ids = Vec::new();
        for definition in direct {
            let (Definition::Radius { entity, .. } | Definition::Diameter { entity, .. }) =
                definition
            else {
                return None;
            };
            ids.push(entity);
        }
        let mut unique = HashSet::new();
        for id in &ids {
            if unique.contains(id) {
                return None;
            }
            unique.insert(id);
        }
        let parameter = parameter.clone();
        let definition = if radius {
            Definition::RepeatedRadius {
                entities: ids,
                parameter,
            }
        } else {
            Definition::RepeatedDiameter {
                entities: ids,
                parameter,
            }
        };
        return Some((definition, false));
    }

    let sketch = &loci.first()?.sketch;
    if loci.iter().any(|entity| &entity.sketch != sketch) {
        return None;
    }
    let centers = || {
        loci.iter().filter_map(|entity| match &entity.geometry {
            SketchGeometry::Curve(PlanarCurve::Point(position)) => Some(*position),
            _ => None,
        })
    };
    centers().next()?;
    let candidates = all_entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
        .filter(|entity| {
            let center = match &entity.geometry {
                SketchGeometry::Curve(
                    PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. },
                ) => *center,
                _ => return false,
            };
            centers().any(|witness| {
                let scale = 1.0
                    + center
                        .u
                        .abs()
                        .max(center.v.abs())
                        .max(witness.u.abs())
                        .max(witness.v.abs());
                let tolerance = linear_tolerance
                    .max(EPS_DIMENSIONS_RADIAL_LOCUS_DIMENSION_DEFINITION_E9 * scale);
                (center.u - witness.u).hypot(center.v - witness.v) <= tolerance
            })
        });
    let mut matched = None;
    let mut multiple = false;
    let mut seen = false;
    let mut concentric = false;
    for entity in candidates {
        concentric |= seen;
        seen = true;
        if let Some(result) = radial_dimension_definition_at_tolerance(
            entity,
            source_kind,
            evaluated_value,
            parameter.clone(),
            linear_tolerance,
        ) {
            let definition = result;
            if matched.is_some() {
                multiple = true;
            }
            matched = Some(definition);
        }
    }
    if multiple {
        None
    } else {
        // Where several circles share the centre, the size alone chose one.
        matched.map(|definition| (definition, concentric))
    }
}

/// Whether `point` lies on the line through `start` and `end`, which differ.
fn on_carrier(point: Point2, [start, end]: [Point2; 2], linear_tolerance: f64) -> bool {
    let du = end.u - start.u;
    let dv = end.v - start.v;
    let length = du.hypot(dv);
    if length <= EPS_DIMENSIONS_RADIAL_EXTENSION_ANNOTATION_GROUP_E12 {
        return false;
    }
    let along =
        ((point.u - start.u) * (du / length) + (point.v - start.v) * (dv / length)) / length;
    let foot = Point2::new(start.u + along * du, start.v + along * dv);
    points_close(point, foot, linear_tolerance)
}

fn radial_extension_annotation_group(
    loci: &[&crate::design::sketches::SketchEntity],
    parameter: &DesignParameter,
    linear_tolerance: f64,
) -> bool {
    if !design_dimension_unit(parameter)
        || !(parameter.source_kind_str().starts_with("Radius Dimension")
            || parameter.source_kind_str().starts_with("Radial Dimension")
            || parameter
                .source_kind_str()
                .starts_with("Diameter Dimension"))
    {
        return false;
    }
    let [first, second] = loci else {
        return false;
    };
    let (point, start, end) = match (&first.geometry, &second.geometry) {
        (
            SketchGeometry::Curve(PlanarCurve::Point(position)),
            SketchGeometry::Curve(PlanarCurve::Line { start, end }),
        )
        | (
            SketchGeometry::Curve(PlanarCurve::Line { start, end }),
            SketchGeometry::Curve(PlanarCurve::Point(position)),
        ) => (*position, *start, *end),
        _ => return false,
    };
    on_carrier(point.get(), [start.get(), end.get()], linear_tolerance)
}

pub(crate) fn remove_dimension_frame_relations(
    relations: &mut Vec<SketchRelation>,
    pairs: &[DesignDimensionLocusPair],
    groups: &[DesignDimensionLocusGroup],
    null_pairs: &[DesignDimensionLocusPair],
) {
    let mut dimension_frames = HashSet::new();
    let frames = pairs
        .iter()
        .filter_map(|pair| Some((native_stream(&pair.id)?, pair.byte_offset())))
        .chain(
            groups
                .iter()
                .filter_map(|group| Some((native_stream(&group.id)?, group.byte_offset))),
        )
        .chain(
            null_pairs
                .iter()
                .filter_map(|pair| Some((native_stream(&pair.id)?, pair.byte_offset()))),
        );
    for frame in frames {
        dimension_frames.insert(frame);
    }
    relations.retain(|relation| {
        native_stream(&relation.id)
            .is_none_or(|scope| !dimension_frames.contains(&(scope, relation.byte_offset)))
    });
}

#[derive(Clone, Copy)]
pub(crate) struct DimensionLocusInputs<'a> {
    pub(crate) placements: &'a [DesignSketchPlacement],
    pub(crate) owners: &'a [DesignParameterOwner],
    pub(crate) pairs: &'a [DesignDimensionLocusPair],
    pub(crate) groups: &'a [DesignDimensionLocusGroup],
    pub(crate) annotation_frames: &'a [DesignDimensionAnnotationFrame],
    pub(crate) null_pairs: &'a [DesignDimensionLocusPair],
}

pub(crate) fn bind_dimension_loci(
    input: DimensionLocusInputs<'_>,
    points: &mut [SketchPoint],
    curves: &mut [SketchCurveIdentity],
    losses: &mut Vec<cadmpeg_ir::report::loss::LossNote>,
) {
    let DimensionLocusInputs {
        placements,
        owners,
        pairs,
        groups,
        annotation_frames,
        null_pairs,
    } = input;
    let mut placements_by_scope = HashMap::new();
    for placement in placements {
        if let Some(((scope, owner), record_index)) =
            placement.owner_key().zip(placement.scope_record_index)
        {
            placements_by_scope.insert((scope, record_index), owner);
        }
    }
    let mut scopes_by_companion = HashMap::new();
    for owner in owners {
        if let Some(scope) = native_stream(owner.id()) {
            scopes_by_companion.insert(
                (scope, owner.companion_record_index()),
                owner.scope_record_index(),
            );
        }
    }
    let mut bindings = HashMap::<&str, HashMap<u32, u32>>::new();
    let mut conflicts = HashSet::<(&str, u32)>::new();
    for pair in pairs {
        let Some(scope) = native_stream(&pair.id) else {
            continue;
        };
        let Some(parameter_scope) = scopes_by_companion
            .get(&(scope, pair.governing_companion_record_index))
            .copied()
        else {
            continue;
        };
        let Some(owner) = placements_by_scope.get(&(scope, parameter_scope)).copied() else {
            continue;
        };
        insert_dimension_binding(
            &mut bindings,
            &mut conflicts,
            scope,
            pair.loci()[0].geometry_index(),
            owner,
        );
        insert_dimension_binding(
            &mut bindings,
            &mut conflicts,
            scope,
            pair.loci()[1].geometry_index(),
            owner,
        );
    }
    for group in groups {
        let Some(scope) = native_stream(&group.id) else {
            continue;
        };
        for locus in &group.loci {
            insert_dimension_binding(
                &mut bindings,
                &mut conflicts,
                scope,
                locus.geometry_record_index,
                group.owner_reference,
            );
        }
    }
    for frame in annotation_frames
        .iter()
        .filter(|frame| frame.typed_paired_flag().is_none())
    {
        let Some(scope) = native_stream(&frame.id) else {
            continue;
        };
        for record_index in frame
            .operands()
            .iter()
            .filter_map(|operand| operand.geometry_record_index.map(std::num::NonZeroU32::get))
        {
            insert_dimension_binding(
                &mut bindings,
                &mut conflicts,
                scope,
                record_index,
                frame.owner_reference,
            );
        }
    }
    for pair in null_pairs {
        let Some(scope) = native_stream(&pair.id) else {
            continue;
        };
        let Some(parameter_scope) = scopes_by_companion
            .get(&(scope, pair.governing_companion_record_index))
            .copied()
        else {
            continue;
        };
        let Some(owner) = placements_by_scope.get(&(scope, parameter_scope)).copied() else {
            continue;
        };
        insert_dimension_binding(
            &mut bindings,
            &mut conflicts,
            scope,
            pair.loci()[1].geometry_index(),
            owner,
        );
    }
    for point in points {
        let Some(scope) = native_stream(&point.id) else {
            continue;
        };
        if conflicts.contains(&(scope, point.record_index)) {
            point.owner_reference = None;
            continue;
        }
        let Some(owner) = bindings
            .get(scope)
            .and_then(|records| records.get(&point.record_index))
            .copied()
        else {
            continue;
        };
        if point
            .owner_reference
            .replace(owner)
            .is_some_and(|existing| existing != owner)
        {
            point.owner_reference = None;
            conflicts.insert((scope, point.record_index));
        }
    }
    for curve in curves {
        let Some(scope) = native_stream(&curve.id) else {
            continue;
        };
        if conflicts.contains(&(scope, curve.record_index)) {
            curve.owner_reference = None;
            continue;
        }
        let Some(owner) = bindings
            .get(scope)
            .and_then(|records| records.get(&curve.record_index))
            .copied()
        else {
            continue;
        };
        if curve
            .owner_reference
            .replace(owner)
            .is_some_and(|existing| existing != owner)
        {
            curve.owner_reference = None;
            conflicts.insert((scope, curve.record_index));
        }
    }
    let mut conflicts = conflicts.into_iter().collect::<Vec<_>>();
    conflicts.sort_unstable();
    for (scope, record_index) in conflicts {
        losses.push(crate::loss::F3dLossCode::SketchOwnerConflict.note(format!(
            "Sketch record {record_index} in {scope} retains its geometry with an unresolved owner because multiple sketches claim it"
        )));
    }
}

fn insert_dimension_binding<'a>(
    bindings: &mut HashMap<&'a str, HashMap<u32, u32>>,
    conflicts: &mut HashSet<(&'a str, u32)>,
    scope: &'a str,
    record_index: u32,
    owner: u32,
) {
    if conflicts.contains(&(scope, record_index)) {
        return;
    }
    let records = bindings.entry(scope).or_default();
    if records
        .insert(record_index, owner)
        .is_some_and(|existing| existing != owner)
    {
        records.remove(&record_index);
        conflicts.insert((scope, record_index));
    }
}

pub(super) fn exact_atomic_constraint(
    kind: SketchConstraintKind,
    entities: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let lines = || -> Option<_> {
        if entities.len() == 2
            && entities[0].id() != entities[1].id()
            && entities.iter().all(|entity| {
                matches!(
                    entity.geometry,
                    SketchGeometry::Curve(PlanarCurve::Line { .. })
                )
            })
        {
            Some((entities[0].id().clone(), entities[1].id().clone()))
        } else {
            None
        }
    };
    let curves = || -> Option<_> {
        if entities.len() == 2
            && entities[0].id() != entities[1].id()
            && entities.iter().all(|entity| {
                matches!(
                    entity.geometry,
                    SketchGeometry::Curve(
                        PlanarCurve::Line { .. }
                            | PlanarCurve::Circle { .. }
                            | PlanarCurve::Arc { .. }
                            | PlanarCurve::Nurbs(_)
                    )
                )
            })
        {
            Some((entities[0].id().clone(), entities[1].id().clone()))
        } else {
            None
        }
    };
    let equal_size_entities = || -> Option<_> {
        let [first, second] = entities else {
            return None;
        };
        if first.id() != second.id()
            && matches!(
                (&first.geometry, &second.geometry),
                (
                    SketchGeometry::Curve(PlanarCurve::Line { .. }),
                    SketchGeometry::Curve(PlanarCurve::Line { .. })
                ) | (
                    SketchGeometry::Curve(PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. }),
                    SketchGeometry::Curve(PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. })
                )
            )
        {
            Some((first.id().clone(), second.id().clone()))
        } else {
            None
        }
    };
    match kind {
        SketchConstraintKind::Coincident
            if entities.len() >= 2 && dimension_entity_ids_distinct(entities) =>
        {
            Some(Definition::Coincident {
                entities: entities.iter().map(|entity| entity.id().clone()).collect(),
            })
        }
        SketchConstraintKind::Colinear => {
            lines().map(|(first, second)| Definition::Collinear { first, second })
        }
        SketchConstraintKind::Concentric => {
            if entities.len() == 2
                && entities[0].id() != entities[1].id()
                && entities.iter().all(|entity| {
                    matches!(
                        entity.geometry,
                        SketchGeometry::Curve(
                            PlanarCurve::Circle { .. }
                                | PlanarCurve::Arc { .. }
                                | PlanarCurve::Ellipse { .. }
                        )
                    )
                })
            {
                let (first, second) = (entities[0].id().clone(), entities[1].id().clone());
                return Some(Definition::Concentric { first, second });
            }
            reflected_symmetry_at_tolerance(entities, linear_tolerance)
        }
        SketchConstraintKind::Symmetry => {
            reflected_symmetry_at_tolerance(entities, linear_tolerance)
        }
        SketchConstraintKind::EqualLength => {
            lines().map(|(first, second)| Definition::Equal { first, second })
        }
        SketchConstraintKind::Parallel => match lines() {
            Some((first, second)) => Some(Definition::Parallel { first, second }),
            None => midpoint_relation(entities, MidpointCarrier::Line, linear_tolerance),
        },
        SketchConstraintKind::Perpendicular => {
            lines().map(|(first, second)| Definition::Perpendicular { first, second })
        }
        kind @ (SketchConstraintKind::Horizontal | SketchConstraintKind::Vertical) => {
            let axis = if kind == SketchConstraintKind::Horizontal {
                SketchAxis::Horizontal
            } else {
                SketchAxis::Vertical
            };
            match entities {
                [entity]
                    if matches!(
                        entity.geometry,
                        SketchGeometry::Curve(PlanarCurve::Line { .. })
                    ) =>
                {
                    let entity = entity.id().clone();
                    Some(if axis == SketchAxis::Horizontal {
                        Definition::Horizontal { entity }
                    } else {
                        Definition::Vertical { entity }
                    })
                }
                [first, second]
                    if first.id() != second.id()
                        && matches!(
                            (&first.geometry, &second.geometry),
                            (
                                SketchGeometry::Curve(PlanarCurve::Point(_)),
                                SketchGeometry::Curve(PlanarCurve::Point(_))
                            )
                        ) =>
                {
                    Definition::SameCoordinate {
                        first: SketchLocus::Entity(first.id().clone()),
                        second: SketchLocus::Entity(second.id().clone()),
                        axis,
                    }
                    .consistent()
                }
                _ => None,
            }
        }
        SketchConstraintKind::Tangent => {
            curves().map(|(first, second)| Definition::Tangent { first, second })
        }
        SketchConstraintKind::Curvature => {
            curves().map(|(first, second)| Definition::Curvature { first, second })
        }
        SketchConstraintKind::Midpoint => {
            midpoint_relation(entities, MidpointCarrier::LineOrArc, linear_tolerance)
        }
        SketchConstraintKind::Equal => {
            equal_size_entities().map(|(first, second)| Definition::Equal { first, second })
        }
        SketchConstraintKind::Polygon
            if entities.len() >= 3 && dimension_entity_ids_distinct(entities) =>
        {
            Definition::Polygon {
                entities: entities.iter().map(|entity| entity.id().clone()).collect(),
            }
            .consistent()
        }
        SketchConstraintKind::SplineGroup
            if entities.len() >= 2 && dimension_entity_ids_distinct(entities) =>
        {
            Some(Definition::SplineGroup {
                entities: entities.iter().map(|entity| entity.id().clone()).collect(),
            })
        }
        _ => None,
    }
}

pub(super) fn exact_coincident_loci(
    entities: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
    ctx: &DecodeContext<'_>,
) -> Result<Option<crate::design::sketches::SketchConstraintDefinition>, CodecError> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let loci = |entity: &crate::design::sketches::SketchEntity| {
        let mut loci = Vec::new();
        if let Some([start, end]) = sketch_entity_endpoints(entity, ctx)? {
            loci.push((SketchLocus::Start(entity.id().clone()), start));
            loci.push((SketchLocus::End(entity.id().clone()), end));
        }
        match &entity.geometry {
            SketchGeometry::Curve(PlanarCurve::Point(position)) => {
                loci.push((SketchLocus::Entity(entity.id().clone()), position.get()));
            }
            SketchGeometry::Curve(curve) => loci.extend(
                curve
                    .center()
                    .map(|center| (SketchLocus::Center(entity.id().clone()), center.get())),
            ),
            SketchGeometry::Text(_) => {}
        }
        Ok::<_, CodecError>(loci)
    };

    if entities.len() < 2 {
        return Ok(None);
    }
    let mut unique = HashSet::new();
    let mut loci_by_entity = Vec::new();
    for entity in entities {
        if unique.contains(entity.id()) {
            return Ok(None);
        }
        unique.insert(entity.id());
        loci_by_entity.push(loci(entity)?);
    }
    let mut unique_solution: Option<Vec<SketchLocus>> = None;
    for (first_locus, position) in &loci_by_entity[0] {
        let mut solution = Vec::new();
        solution.push(first_locus.clone());
        for member_loci in loci_by_entity.iter().skip(1) {
            {}
            let mut matches = member_loci
                .iter()
                .filter(|(_, candidate)| points_close(*position, *candidate, linear_tolerance));
            let Some(matched) = matches.next() else {
                solution.clear();
                break;
            };
            if matches.next().is_some() {
                solution.clear();
                break;
            }
            solution.push(matched.0.clone());
        }
        if solution.len() == entities.len() {
            if let Some(existing) = &unique_solution {
                if existing != &solution {
                    return Ok(None);
                }
            } else {
                unique_solution = Some(solution);
            }
        }
    }
    Ok(unique_solution.map(|loci| Definition::CoincidentLoci { loci }))
}

fn indirect_angular_lines(
    scope: &str,
    operands: &[&crate::design::sketches::SketchEntity],
    evaluated_value: f64,
    projected: &HashMap<(&str, u32), &crate::design::sketches::SketchEntity>,
    linear_tolerance: f64,
) -> Option<(
    (
        cadmpeg_ir::design::ids::SketchEntityId,
        cadmpeg_ir::design::ids::SketchEntityId,
    ),
    bool,
)> {
    let pair = (|| {
        let [first, second] = operands else {
            return None;
        };
        let (point_ordinal, position, explicit_line) = match (&first.geometry, &second.geometry) {
            (
                SketchGeometry::Curve(PlanarCurve::Point(position)),
                SketchGeometry::Curve(PlanarCurve::Line { .. }),
            ) => (0, position, *second),
            (
                SketchGeometry::Curve(PlanarCurve::Line { .. }),
                SketchGeometry::Curve(PlanarCurve::Point(position)),
            ) => (1, position, *first),
            _ => return None,
        };
        if !evaluated_value.is_finite() || !(0.0..=std::f64::consts::PI).contains(&evaluated_value)
        {
            return None;
        }
        let meeting = projected
            .iter()
            .filter(|((candidate_scope, _), candidate)| {
                *candidate_scope == scope
                    && candidate.sketch == explicit_line.sketch
                    && candidate.id() != explicit_line.id()
            })
            .filter_map(|(_, candidate)| {
                let SketchGeometry::Curve(PlanarCurve::Line { start, end }) = &candidate.geometry
                else {
                    return None;
                };
                (points_close(position.get(), start.get(), linear_tolerance)
                    || points_close(position.get(), end.get(), linear_tolerance))
                .then_some(*candidate)
            })
            .collect::<Vec<_>>();
        // Where several lines meet the point, the angle alone chooses one.
        let by_size = meeting.iter().any(|line| line.id() != meeting[0].id());
        let candidates = meeting.into_iter().filter(|candidate| {
            line_angle_matches(
                &explicit_line.geometry,
                &candidate.geometry,
                evaluated_value,
                linear_tolerance,
            )
        });
        let mut candidate = None;
        for next in candidates {
            match candidate {
                None => candidate = Some(next),
                Some(first) if first.id() == next.id() => {}
                Some(_) => return None,
            }
        }
        let candidate = candidate?;
        let lines = if point_ordinal == 0 {
            (candidate.id(), explicit_line.id())
        } else {
            (explicit_line.id(), candidate.id())
        };
        Some((lines, by_size))
    })();
    let ((first, second), by_size) = pair?;
    Some(((first.clone(), second.clone()), by_size))
}

/// The angle an angular annotation frame measures between its two lines, in
/// the semantic order of its members, with the sector its quadrant names.
fn annotation_angle_definition(
    frame: &DesignDimensionAnnotationFrame,
    scope: &str,
    projected: &HashMap<(&str, u32), &crate::design::sketches::SketchEntity>,
    MeasuredParameter {
        parameter,
        id: parameter_id,
        value,
    }: MeasuredParameter<'_>,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    if frame.kind_mask() != Some(ANGLE_KIND)
        || parameter.dimension_kind().as_str() != ANGULAR_DIMENSION_KIND
        || !design_dimension_unit(parameter)
    {
        return None;
    }
    let [first, second] = frame.return_members() else {
        return None;
    };
    let first = projected.get(&(scope, first.get())).copied()?;
    let second = projected.get(&(scope, second.get())).copied()?;
    if first.id() == second.id() || first.sketch != second.sketch {
        return None;
    }
    let sweep = angular_frame_sweep(
        frame.annotation_bytes(),
        [&first.geometry, &second.geometry],
        value,
        linear_tolerance,
    )?;
    Some(crate::design::sketches::SketchConstraintDefinition::Angle {
        first: first.id().clone(),
        second: second.id().clone(),
        sweep: Some(sweep),
        parameter: parameter_id.clone(),
    })
}

/// Largest sine of the angle between a line and the line its two positions in
/// an angular frame give, and smallest sine of an angle that has a sense.
const EPS_ANGULAR_FRAME_DIRECTION: f64 = 1.0e-3;

/// The quadrant of an angular frame whose rays follow from the order of the
/// other three (DR-917).
const ASSUMED_QUADRANT: u32 = 3;

/// The sweep of the angle that the measurement `bytes` of an angular frame
/// names between `lines`. The quadrant gives the ray of each line relative to
/// the direction from its second stored position to its first. The sweep has
/// a value only when the angle between the two rays is `value`.
fn angular_frame_sweep(
    bytes: &[u8],
    lines: [&SketchGeometry; 2],
    value: f64,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::AngleSweep> {
    let [first, second] = [lines[0].straight()?, lines[1].straight()?];
    let position = |at: usize| {
        let position = Point2::new(
            View::f64_le_at(bytes, at)?,
            View::f64_le_at(bytes, at.checked_add(8_usize)?)?,
        );
        position
            .is_finite()
            .then(|| Vector3::new(position.u, position.v, 0.0))
    };
    let runs_along = |line: Straight, end: usize, start: usize| {
        let stored = Straight::segment(position(start)?, position(end)?)?;
        (stored.sine(line) <= EPS_ANGULAR_FRAME_DIRECTION)
            .then(|| stored.direction.dot(line.direction) > 0.0)
    };
    let first_along = runs_along(
        first,
        angular_measurement::FIRST_LINE_END,
        angular_measurement::FIRST_LINE_START,
    )?;
    let second_along = runs_along(
        second,
        angular_measurement::SECOND_LINE_END,
        angular_measurement::SECOND_LINE_START,
    )?;
    let (first_ray, second_ray) = match View::u32_le_at(bytes, angular_measurement::QUADRANT)? {
        0 => (true, true),
        1 => (false, true),
        2 => (false, false),
        ASSUMED_QUADRANT => (true, false),
        _ => return None,
    };
    let second_reversed = (first_along == first_ray) != (second_along == second_ray);
    let swept = Straight {
        direction: second
            .direction
            .scale(if second_reversed { -1.0 } else { 1.0 }),
        ..second
    };
    if first.sine(swept) <= EPS_ANGULAR_FRAME_DIRECTION
        || (first.angle(swept) - value).abs()
            > angle_tolerance(first, second, value, linear_tolerance)
    {
        return None;
    }
    Some(crate::design::sketches::AngleSweep {
        second_reversed,
        clockwise: first.direction.cross(swept.direction).z < 0.0,
    })
}

fn oriented_annotation_point_dimension(
    frame: &DesignDimensionAnnotationFrame,
    [first, second]: [&crate::design::sketches::SketchEntity; 2],
    MeasuredParameter {
        parameter,
        id: parameter_id,
        value,
    }: MeasuredParameter<'_>,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;
    use crate::layout::dimension_annotation_payload_points as payload_points;

    if frame.kind_mask() == Some(LINEAR_DIAMETER_KIND) {
        return None;
    }
    if !parameter.source_kind_str().starts_with("Linear Dimension")
        || !design_dimension_unit(parameter)
        || first.id() == second.id()
    {
        return None;
    }
    let (
        SketchGeometry::Curve(PlanarCurve::Point(first_position)),
        SketchGeometry::Curve(PlanarCurve::Point(second_position)),
    ) = (&first.geometry, &second.geometry)
    else {
        return None;
    };
    let expected = value * MM_PER_CM;
    if !linear_measurement_matches(
        first_position.u - second_position.u,
        expected,
        linear_tolerance,
    ) || !linear_measurement_matches(
        first_position.v - second_position.v,
        expected,
        linear_tolerance,
    ) {
        return None;
    }
    let payload = frame.annotation_bytes().get(..payload_points::LEN)?;
    let first_point =
        cadmpeg_f3d_native::bytes::f64s_at::<3>(payload, payload_points::FIRST_POINT)?;
    let second_point =
        cadmpeg_f3d_native::bytes::f64s_at::<3>(payload, payload_points::SECOND_POINT)?;
    if !first_point
        .iter()
        .chain(&second_point)
        .all(|value| value.is_finite())
    {
        return None;
    }
    let [first_u, first_v, _] = first_point;
    let [second_u, second_v, _] = second_point;
    let first_locus = SketchLocus::Entity(first.id().clone());
    let second_locus = SketchLocus::Entity(second.id().clone());
    let parameter = parameter_id.clone();
    match (first_u == second_u, first_v == second_v) {
        (false, true) => Some(Definition::HorizontalDistance {
            first: first_locus,
            second: second_locus,
            parameter,
        }),
        (true, false) => Some(Definition::VerticalDistance {
            first: first_locus,
            second: second_locus,
            parameter,
        }),
        (true, true) | (false, false) => None,
    }
}

fn directional_point_dimension(
    entities: &[&crate::design::sketches::SketchEntity],
    evaluated_mm: f64,
    parameter: cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
    kind_mask: Option<u64>,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let [first, second] = entities else {
        return None;
    };
    let SketchGeometry::Curve(PlanarCurve::Point(first_position)) = &first.geometry else {
        return None;
    };
    let SketchGeometry::Curve(PlanarCurve::Point(second_position)) = &second.geometry else {
        return None;
    };
    if kind_mask == Some(ALIGNED_KIND)
        && linear_measurement_matches(
            (first_position.u - second_position.u).hypot(first_position.v - second_position.v),
            evaluated_mm,
            linear_tolerance,
        )
    {
        return None;
    }
    let first_locus = SketchLocus::Entity(first.id().clone());
    let second_locus = SketchLocus::Entity(second.id().clone());
    let horizontal = linear_measurement_matches(
        first_position.u - second_position.u,
        evaluated_mm,
        linear_tolerance,
    );
    let vertical = linear_measurement_matches(
        first_position.v - second_position.v,
        evaluated_mm,
        linear_tolerance,
    );
    let (horizontal, vertical) = match (horizontal, vertical, kind_mask) {
        (true, true, Some(HORIZONTAL_KIND)) => (true, false),
        (true, true, Some(VERTICAL_KIND)) => (false, true),
        measured => (measured.0, measured.1),
    };
    match (horizontal, vertical) {
        (true, false) => Some(Definition::HorizontalDistance {
            first: first_locus,
            second: second_locus,
            parameter,
        }),
        (false, true) => Some(Definition::VerticalDistance {
            first: first_locus,
            second: second_locus,
            parameter,
        }),
        (false, false) | (true, true) => None,
    }
}

fn recipe_linear_dimension_candidates(
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    evaluated_mm: f64,
    parameter: &cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Vec<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let sketch_entities = entities
        .iter()
        .filter(|entity| &entity.sketch == sketch)
        .collect::<Vec<_>>();
    let points = sketch_entities
        .iter()
        .copied()
        .filter_map(|entity| match entity.geometry {
            SketchGeometry::Curve(PlanarCurve::Point(position)) => Some((entity, position.get())),
            _ => None,
        })
        .collect::<Vec<_>>();
    let lines = sketch_entities
        .iter()
        .filter_map(|entity| {
            let line = Shape::Line(entity.geometry.straight()?);
            Some((*entity, line, line_segment(entity)?))
        })
        .collect::<Vec<_>>();
    let line_pairs = measure::unordered_pairs(lines.iter())
        .filter(|(first, second)| separated_by(first.1, second.1, evaluated_mm, linear_tolerance))
        .map(|(first, second)| ((first.0, first.2), (second.0, second.2)))
        .collect::<Vec<_>>();
    let at_an_end = |position: Point2, ends: [Point2; 2]| {
        ends.into_iter()
            .any(|end| points_close(position, end, linear_tolerance))
    };
    let mut candidates = Vec::new();
    for (first, second) in measure::unordered_pairs(points.iter().copied()) {
        let subsumed_by_line_pair = line_pairs
            .iter()
            .any(|((_, first_line), (_, second_line))| {
                (at_an_end(first.1, *first_line) && at_an_end(second.1, *second_line))
                    || (at_an_end(first.1, *second_line) && at_an_end(second.1, *first_line))
            });
        if subsumed_by_line_pair {
            continue;
        }
        if let Some(definition) = directional_point_dimension(
            &[first.0, second.0],
            evaluated_mm,
            parameter.clone(),
            linear_tolerance,
            None,
        ) {
            candidates.push(definition);
        }
    }
    for ((first, _), (second, _)) in line_pairs {
        let definition = Definition::Distance {
            entities: vec![first.id().clone(), second.id().clone()],
            parameter: parameter.clone(),
        };
        candidates.push(definition);
    }
    candidates
}

fn recipe_dimension_candidate_entities(
    candidates: &[crate::design::sketches::SketchConstraintDefinition],
) -> Vec<cadmpeg_ir::design::ids::SketchEntityId> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let mut entities = Vec::new();
    let mut add = |entity: &cadmpeg_ir::design::ids::SketchEntityId| {
        if !entities.contains(entity) {
            entities.push(entity.clone());
        }
    };
    for candidate in candidates {
        match candidate {
            Definition::Distance {
                entities: candidate_entities,
                ..
            } => {
                for entity in candidate_entities {
                    add(entity);
                }
            }
            Definition::HorizontalDistance { first, second, .. }
            | Definition::VerticalDistance { first, second, .. } => {
                add(locus_entity_id(first));
                add(locus_entity_id(second));
            }
            _ => {}
        }
    }
    entities
}

fn recipe_extension_point_dimension(
    candidates: &[crate::design::sketches::SketchConstraintDefinition],
    entities: &[crate::design::sketches::SketchEntity],
    sketch: &cadmpeg_ir::design::ids::SketchId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let sketch_entities = || entities.iter().filter(|entity| &entity.sketch == sketch);
    let lines = || sketch_entities().filter_map(|entity| Some((entity, line_segment(entity)?)));
    let point = |id: &cadmpeg_ir::design::ids::SketchEntityId| {
        sketch_entities().find_map(|entity| match entity.geometry {
            SketchGeometry::Curve(PlanarCurve::Point(position)) if entity.id() == id => {
                Some(position.get())
            }
            _ => None,
        })
    };
    let is_any_line_endpoint = |position: Point2| {
        lines().any(|(_, [start, end])| {
            points_close(position, start, linear_tolerance)
                || points_close(position, end, linear_tolerance)
        })
    };
    let mut matched = None;
    for candidate in candidates {
        let (first_id, second_id, horizontal) = match candidate {
            Definition::HorizontalDistance { first, second, .. } => {
                (locus_entity_id(first), locus_entity_id(second), true)
            }
            Definition::VerticalDistance { first, second, .. } => {
                (locus_entity_id(first), locus_entity_id(second), false)
            }
            _ => continue,
        };
        let first_position = point(first_id)?;
        let second_position = point(second_id)?;
        let qualifies = [
            (first_position, second_position),
            (second_position, first_position),
        ]
        .into_iter()
        .any(|(detached, endpoint)| {
            !is_any_line_endpoint(detached)
                && lines().any(|(_, [start, end])| {
                    let du = end.u - start.u;
                    let dv = end.v - start.v;
                    let length = du.hypot(dv);
                    let axis_aligned = if horizontal {
                        dv.abs()
                            <= EPS_DIMENSIONS_RECIPE_EXTENSION_POINT_DIMENSION_E9 * (1.0 + du.abs())
                    } else {
                        du.abs()
                            <= EPS_DIMENSIONS_RECIPE_EXTENSION_POINT_DIMENSION_E9 * (1.0 + dv.abs())
                    };
                    if !length.is_finite()
                        || length <= EPS_DIMENSIONS_RECIPE_EXTENSION_POINT_DIMENSION_E9
                        || !axis_aligned
                    {
                        return false;
                    }
                    if !points_close(endpoint, start, linear_tolerance)
                        && !points_close(endpoint, end, linear_tolerance)
                    {
                        return false;
                    }
                    let relative_u = detached.u - start.u;
                    let relative_v = detached.v - start.v;
                    let projection =
                        (relative_u * (du / length) + relative_v * (dv / length)) / length;
                    on_carrier(detached, [start, end], linear_tolerance)
                        && !(-EPS_DIMENSIONS_RECIPE_EXTENSION_POINT_DIMENSION_E9
                            ..=1.0 + EPS_DIMENSIONS_RECIPE_EXTENSION_POINT_DIMENSION_E9)
                            .contains(&projection)
                })
        });
        if qualifies {
            if matched.is_some() {
                return None;
            }
            matched = Some(candidate);
        }
    }
    let (first, second, parameter, horizontal) = match matched? {
        Definition::HorizontalDistance {
            first,
            second,
            parameter,
        } => (first, second, parameter, true),
        Definition::VerticalDistance {
            first,
            second,
            parameter,
        } => (first, second, parameter, false),
        _ => return None,
    };
    let (first, second, parameter) = (first.clone(), second.clone(), parameter.clone());
    Some(if horizontal {
        Definition::HorizontalDistance {
            first,
            second,
            parameter,
        }
    } else {
        Definition::VerticalDistance {
            first,
            second,
            parameter,
        }
    })
}

fn linear_diameter(
    [first, second]: [&crate::design::sketches::SketchEntity; 2],
    expected_mm: f64,
    parameter: cadmpeg_ir::design::ids::ParameterId,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    let shapes = [first, second].map(|entity| entity.geometry.point_or_line());
    let distance = match shapes {
        [Some(Shape::Point(_)), Some(Shape::Point(_))] => return None,
        [Some(first), Some(second)] => separation(first, second)?,
        _ => return None,
    };
    linear_measurement_matches(2.0 * distance, expected_mm, linear_tolerance).then(|| {
        crate::design::sketches::SketchConstraintDefinition::LinearDiameter {
            entities: [first.id().clone(), second.id().clone()],
            parameter,
        }
    })
}

fn line_segment(geometry: &crate::design::sketches::SketchEntity) -> Option<[Point2; 2]> {
    match &geometry.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => Some([start.get(), end.get()]),
        _ => None,
    }
}

fn concentric_circle_separation(
    first: &crate::design::sketches::SketchEntity,
    second: &crate::design::sketches::SketchEntity,
    evaluated_mm: f64,
    linear_tolerance: f64,
) -> bool {
    let (Some(first), Some(second)) = (Round::of(&first.geometry), Round::of(&second.geometry))
    else {
        return false;
    };
    if !evaluated_mm.is_finite() || !first.shares_an_angle(second) {
        return false;
    }
    let center_separation =
        (first.center.u - second.center.u).hypot(first.center.v - second.center.v);
    if !linear_measurement_matches(center_separation, 0.0, linear_tolerance) {
        return false;
    }
    let measured = (first.radius - second.radius).abs();
    measured > 0.0 && linear_measurement_matches(measured, evaluated_mm, linear_tolerance)
}

#[cfg(test)]
fn counted_role_relation(
    entities: &[&crate::design::sketches::SketchEntity],
    owner_role: u64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    counted_role_relation_at_tolerance(
        entities,
        &cadmpeg_f3d_native::records::sketch_relations::constraint_kinds_from_state(owner_role).0,
        0.0,
    )
}

fn counted_role_relation_at_tolerance(
    entities: &[&crate::design::sketches::SketchEntity],
    owner_kinds: &[SketchConstraintKind],
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;
    owner_kinds.iter().find_map(|kind| match (kind, entities) {
        (SketchConstraintKind::Horizontal | SketchConstraintKind::Vertical, [entity]) => {
            let SketchGeometry::Curve(PlanarCurve::Line { start, end }) = &entity.geometry else {
                return None;
            };
            let du = end.u - start.u;
            let dv = end.v - start.v;
            let length = du.hypot(dv);
            if length <= EPS_DIMENSIONS_COUNTED_ROLE_RELATION_AT_TOLERANCE_E12 {
                return None;
            }
            let tolerance =
                linear_tolerance.max(EPS_DIMENSIONS_COUNTED_ROLE_RELATION_AT_TOLERANCE_E9 * length);
            match kind {
                SketchConstraintKind::Horizontal if dv.abs() <= tolerance => {
                    Some(Definition::Horizontal {
                        entity: entity.id().clone(),
                    })
                }
                SketchConstraintKind::Vertical if du.abs() <= tolerance => {
                    Some(Definition::Vertical {
                        entity: entity.id().clone(),
                    })
                }
                _ => None,
            }
        }
        (SketchConstraintKind::Horizontal | SketchConstraintKind::Vertical, [first, second])
            if first.id() != second.id() =>
        {
            let (
                SketchGeometry::Curve(PlanarCurve::Point(first_position)),
                SketchGeometry::Curve(PlanarCurve::Point(second_position)),
            ) = (&first.geometry, &second.geometry)
            else {
                return None;
            };
            let scale = 1.0
                + first_position
                    .u
                    .abs()
                    .max(first_position.v.abs())
                    .max(second_position.u.abs())
                    .max(second_position.v.abs());
            let tolerance =
                linear_tolerance.max(EPS_DIMENSIONS_COUNTED_ROLE_RELATION_AT_TOLERANCE_E9 * scale);
            let axis = match kind {
                SketchConstraintKind::Horizontal
                    if (first_position.v - second_position.v).abs() <= tolerance =>
                {
                    SketchAxis::Horizontal
                }
                SketchConstraintKind::Vertical
                    if (first_position.u - second_position.u).abs() <= tolerance =>
                {
                    SketchAxis::Vertical
                }
                _ => return None,
            };
            Definition::SameCoordinate {
                first: SketchLocus::Entity(first.id().clone()),
                second: SketchLocus::Entity(second.id().clone()),
                axis,
            }
            .consistent()
        }
        (SketchConstraintKind::Coincident, [first, second])
            if first.id() != second.id()
                && (point_on_curve_carrier(first, second, linear_tolerance)
                    || point_on_curve_carrier(second, first, linear_tolerance)) =>
        {
            Some(Definition::Coincident {
                entities: vec![first.id().clone(), second.id().clone()],
            })
        }
        (SketchConstraintKind::Tangent, [first, second])
            if tangent(first, second, linear_tolerance) =>
        {
            Some(Definition::Tangent {
                first: first.id().clone(),
                second: second.id().clone(),
            })
        }
        (SketchConstraintKind::Midpoint, _) => {
            midpoint_relation(entities, MidpointCarrier::LineOrArc, linear_tolerance)
        }
        (SketchConstraintKind::Equal, [first, second]) if exact_equal_size(entities) => {
            Some(Definition::Equal {
                first: first.id().clone(),
                second: second.id().clone(),
            })
        }
        _ => None,
    })
}

fn point_on_curve_carrier(
    point: &crate::design::sketches::SketchEntity,
    curve: &crate::design::sketches::SketchEntity,
    linear_tolerance: f64,
) -> bool {
    let SketchGeometry::Curve(PlanarCurve::Point(position)) = point.geometry else {
        return false;
    };
    let position = position.get();
    let tolerance = |scale: f64| linear_tolerance.max(EPS_CIRCULAR_TANGENCY * scale.max(1.0));
    match &curve.geometry {
        SketchGeometry::Curve(PlanarCurve::Line { start, end }) => {
            let direction = Point2::new(end.u - start.u, end.v - start.v);
            let length = direction.u.hypot(direction.v);
            if !length.is_finite() || length <= EPS_CIRCULAR_TANGENCY_LENGTH {
                return false;
            }
            let relative = Point2::new(position.u - start.u, position.v - start.v);
            let perpendicular =
                (relative.u * direction.v - relative.v * direction.u).abs() / length;
            let scale = 1.0
                + position
                    .u
                    .abs()
                    .max(position.v.abs())
                    .max(start.u.abs())
                    .max(start.v.abs())
                    .max(end.u.abs())
                    .max(end.v.abs());
            perpendicular.is_finite() && perpendicular <= tolerance(scale)
        }
        geometry @ SketchGeometry::Curve(
            PlanarCurve::Point(_) | PlanarCurve::Circle { .. } | PlanarCurve::Arc { .. },
        ) => point_on_sketch_curve(
            position,
            geometry,
            linear_tolerance.max(coordinate_resolution(position, geometry)),
        ),
        _ => false,
    }
}

/// The kind mask of a linear diameter (f3d.md §3.1, Sketch dimensions).
const LINEAR_DIAMETER_KIND: u64 = 0x2_0000_0000;
const ELLIPSE_MAJOR_RADIUS_KIND: u64 = 0x100_0000;
const ELLIPSE_MINOR_RADIUS_KIND: u64 = 0x200_0000;

/// The kind masks of an aligned, a horizontal and a vertical linear dimension
/// (f3d.md §3.1, Sketch dimensions).
const ALIGNED_KIND: u64 = 0x4000;
const HORIZONTAL_KIND: u64 = 0x40_0000;
const VERTICAL_KIND: u64 = 0x80_0000;
/// The kind mask of a distance to the boundary of a circular curve (f3d.md
/// §3.1, Sketch dimensions).
const TANGENT_KIND: u64 = 0x40_0000_0000;
/// The kind mask of an angle between two lines (f3d.md §3.1, Sketch
/// dimensions).
const ANGLE_KIND: u64 = 0x8000;

const EPS_CIRCULAR_TANGENCY: f64 = 1.0e-9;
const EPS_CIRCULAR_TANGENCY_LENGTH: f64 = 1.0e-12;

fn exact_equal_size(entities: &[&crate::design::sketches::SketchEntity]) -> bool {
    let [first, second] = entities else {
        return false;
    };
    if first.id() == second.id() {
        return false;
    }
    match (&first.geometry, &second.geometry) {
        (
            SketchGeometry::Curve(PlanarCurve::Line {
                start: first_start,
                end: first_end,
            }),
            SketchGeometry::Curve(PlanarCurve::Line {
                start: second_start,
                end: second_end,
            }),
        ) => {
            let first_length = (first_end.u - first_start.u).hypot(first_end.v - first_start.v);
            let second_length =
                (second_end.u - second_start.u).hypot(second_end.v - second_start.v);
            first_length > EPS_DIMENSIONS_EXACT_EQUAL_SIZE_E12
                && second_length > EPS_DIMENSIONS_EXACT_EQUAL_SIZE_E12
                && scalar_close(first_length, second_length)
        }
        (
            SketchGeometry::Curve(
                PlanarCurve::Circle { radius: first, .. } | PlanarCurve::Arc { radius: first, .. },
            ),
            SketchGeometry::Curve(
                PlanarCurve::Circle { radius: second, .. }
                | PlanarCurve::Arc { radius: second, .. },
            ),
        ) => scalar_close(first.get(), second.get()),
        _ => false,
    }
}

fn exact_centered_entity_relation(
    entities: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    let [first, second] = entities else {
        return None;
    };
    if first.id() == second.id() {
        return None;
    }
    let centered_geometry = |entity: &crate::design::sketches::SketchEntity| match &entity.geometry
    {
        SketchGeometry::Curve(
            PlanarCurve::Circle { center, radius } | PlanarCurve::Arc { center, radius, .. },
        ) => Some((center.get(), Some(radius.get()))),
        SketchGeometry::Curve(PlanarCurve::Ellipse { center, .. }) => Some((center.get(), None)),
        _ => None,
    };
    let (first_center, first_radius) = centered_geometry(first)?;
    let (second_center, second_radius) = centered_geometry(second)?;
    if !points_close(first_center, second_center, linear_tolerance) {
        return None;
    }
    if let (Some(first_radius), Some(second_radius)) = (first_radius, second_radius) {
        if scalar_close(first_radius, second_radius) {
            return Some(Definition::Coradial {
                first: first.id().clone(),
                second: second.id().clone(),
            });
        }
    }
    Some(Definition::Concentric {
        first: first.id().clone(),
        second: second.id().clone(),
    })
}

fn state_zero_group_relation(
    entities: &[&crate::design::sketches::SketchEntity],
    owner_role: u32,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    let kinds = cadmpeg_f3d_native::records::sketch_relations::constraint_kinds_from_state(
        u64::from(owner_role),
    )
    .0;
    counted_role_relation_at_tolerance(entities, &kinds, linear_tolerance)
        .or_else(|| exact_counted_dimension_relation_at_tolerance(entities, linear_tolerance))
}

#[cfg(test)]
fn exact_counted_dimension_relation(
    entities: &[&crate::design::sketches::SketchEntity],
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    exact_counted_dimension_relation_at_tolerance(entities, 0.0)
}

fn exact_counted_dimension_relation_at_tolerance(
    entities: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    use crate::design::sketches::SketchConstraintDefinition as Definition;

    if let Some(definition) = exact_centered_entity_relation(entities, linear_tolerance) {
        return Some(definition);
    }
    if let Some(definition) = reflected_symmetry_at_tolerance(entities, linear_tolerance) {
        return Some(definition);
    }
    let [first, second] = entities else {
        return None;
    };
    if first.id() == second.id() {
        return None;
    }
    let point_on_geometry = |point: &crate::design::sketches::SketchEntity,
                             geometry: &crate::design::sketches::SketchEntity|
     -> bool {
        let SketchGeometry::Curve(PlanarCurve::Point(position)) = point.geometry else {
            return false;
        };
        point_lies_on_sketch_geometry(position.get(), &geometry.geometry, linear_tolerance)
    };
    if point_on_geometry(first, second) || point_on_geometry(second, first) {
        return Some(Definition::Coincident {
            entities: vec![first.id().clone(), second.id().clone()],
        });
    }
    let (first_line, second_line) = (first.geometry.straight()?, second.geometry.straight()?);
    let (first_length, second_length) = (first_line.length?, second_line.length?);
    if first_length <= EPS_DIMENSIONS_EXACT_COUNTED_DIMENSION_RELATION_E9
        || second_length <= EPS_DIMENSIONS_EXACT_COUNTED_DIMENSION_RELATION_E9
    {
        return None;
    }
    let (first_id, second_id) = (first.id().clone(), second.id().clone());
    if first_line.sine(second_line) <= EPS_DIMENSIONS_EXACT_COUNTED_DIMENSION_RELATION_E9 {
        let offset = parallel_line_offset(&first.geometry, &second.geometry)?;
        let on_one_carrier = offset.abs()
            <= EPS_DIMENSIONS_EXACT_COUNTED_DIMENSION_RELATION_E9 * (1.0 + first_length);
        return Some(if on_one_carrier {
            Definition::Collinear {
                first: first_id,
                second: second_id,
            }
        } else {
            Definition::Parallel {
                first: first_id,
                second: second_id,
            }
        });
    }
    let cosine = first_line.direction.dot(second_line.direction);
    (cosine.abs() <= EPS_DIMENSIONS_EXACT_COUNTED_DIMENSION_RELATION_E9).then_some(
        Definition::Perpendicular {
            first: first_id,
            second: second_id,
        },
    )
}

pub(super) fn point_lies_on_sketch_geometry(
    point: Point2,
    geometry: &SketchGeometry,
    linear_tolerance: f64,
) -> bool {
    let tolerance = linear_tolerance.max(coordinate_resolution(point, geometry));
    point_on_sketch_curve(point, geometry, tolerance)
}

fn spatial_state_zero_group_relation(
    first: &crate::design::sketches::SpatialSketchEntity,
    second: &crate::design::sketches::SpatialSketchEntity,
    owner_role: u32,
    linear_tolerance: f64,
) -> Option<SpatialSketchConstraintDefinition> {
    if !linear_tolerance.is_finite() || linear_tolerance < 0.0 {
        return None;
    }
    let (kinds, unknown) =
        cadmpeg_f3d_native::records::sketch_relations::constraint_kinds_from_state(u64::from(
            owner_role,
        ));
    if unknown != 0 {
        return None;
    }
    let [kind] = kinds.as_slice() else {
        return None;
    };
    spatial_relation(*kind, first, second, linear_tolerance)
}

fn exact_counted_offset(
    loci: &[cadmpeg_f3d_native::records::dimensions::DesignDimensionLocus],
    entities: &HashMap<u32, &crate::design::sketches::SketchEntity>,
    secondary_ids: &HashMap<u32, u64>,
    linear_tolerance: f64,
) -> Option<CurveOffset> {
    if loci.len() != entities.len() || loci.len() < 2 || !loci.len().is_multiple_of(2) {
        return None;
    }
    let source_count = loci.len().checked_div(2_usize)?;
    let role_partition = loci[..source_count].iter().all(|locus| locus.role != 0)
        && loci[source_count..].iter().all(|locus| locus.role == 0);
    let identity_partition = loci.iter().all(|locus| locus.role != 0)
        && loci[..source_count]
            .iter()
            .all(|locus| secondary_ids.get(&locus.geometry_record_index).copied() == Some(0))
        && loci[source_count..].iter().all(|locus| {
            secondary_ids
                .get(&locus.geometry_record_index)
                .is_some_and(|secondary_id| *secondary_id != 0)
        });
    if !role_partition && !identity_partition {
        return None;
    }
    let mut source_records = HashSet::new();
    let mut result_records = HashSet::new();
    for locus in &loci[..source_count] {
        source_records.insert(locus.geometry_record_index);
    }
    for locus in &loci[source_count..] {
        result_records.insert(locus.geometry_record_index);
    }
    if source_records.len() != source_count || result_records.len() != source_count {
        return None;
    }
    let pairs = loci
        .as_chunks::<2>()
        .0
        .iter()
        .map(|[source, result]| {
            let [source, result] = [source.returned.value, result.returned.value];
            (source_records.contains(&source) && result_records.contains(&result)).then_some(())?;
            Some([*entities.get(&source)?, *entities.get(&result)?])
        })
        .collect::<Option<Vec<_>>>()?;
    offset_of_pairs(pairs, |source, result| {
        curve_offset(source, result, linear_tolerance)
    })
}

/// The binding of an offset to the parameter whose size is its distance.
/// `value` is the value of the parameter, which is the measured value of a
/// driven dimension; a negative value is negated.
fn offset_parameter(
    id: &cadmpeg_ir::design::ids::ParameterId,
    distance: f64,
    value: f64,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::OffsetParameter> {
    linear_measurement_matches(distance, value, linear_tolerance).then(|| {
        crate::design::sketches::OffsetParameter {
            id: id.clone(),
            negated: value.is_sign_negative(),
        }
    })
}

fn line_angle_matches(
    first: &crate::design::sketches::SketchGeometry,
    second: &crate::design::sketches::SketchGeometry,
    expected: f64,
    linear_tolerance: f64,
) -> bool {
    let (Some(first), Some(second)) = (first.straight(), second.straight()) else {
        return false;
    };
    angle_matches(first, second, expected, linear_tolerance)
}

pub(super) fn exact_offset_constraint(
    relation: &SketchRelation,
    scope: &str,
    projected: &HashMap<(&str, u32), &crate::design::sketches::SketchEntity>,
    linear_tolerance: f64,
) -> Option<crate::design::sketches::SketchConstraintDefinition> {
    // The second reference run carries the bijection in order. A stored offset
    // relation's sources can be another offset relation's results, so their
    // secondary identities can be nonzero, and then only the run order
    // separates the two sides.
    let ordered_pairs = crate::design::relation_kinds::sole_constraint_kind(relation)
        == Some(SketchConstraintKind::Offset);
    let minimum_return_members = if ordered_pairs { 2 } else { 4 };
    if crate::design::relation_kinds::unknown_constraint_bits(relation.definition.state()) != 0
        || !matches!(
            crate::design::relation_kinds::sole_constraint_kind(relation),
            Some(SketchConstraintKind::Perpendicular | SketchConstraintKind::Offset)
        )
        || relation.return_members().len() < minimum_return_members
        || !relation.return_members().len().is_multiple_of(2)
        || relation.return_members().len() != relation.members().len()
        || relation
            .return_members()
            .iter()
            .any(|member| member.reference.resolved().is_none())
    {
        return None;
    }
    let members = relation
        .return_members()
        .iter()
        .map(|member| {
            let cadmpeg_f3d_native::records::sketch_relations::SketchRelationReference::Resolved(
                SketchRelationOperand::Curve {
                    record_index,
                    secondary_id,
                    ..
                },
            ) = &member.reference
            else {
                return None;
            };
            Some((*secondary_id, *projected.get(&(scope, *record_index))?))
        })
        .collect::<Option<Vec<_>>>()?;
    let consecutive = members.as_chunks::<2>().0;
    if !ordered_pairs
        && consecutive
            .iter()
            .any(|[(source, _), (result, _)]| *source != 0 || *result == 0)
    {
        return None;
    }
    let offset = |pairs: Vec<[&crate::design::sketches::SketchEntity; 2]>| {
        offset_of_pairs(pairs, |source, result| {
            if ordered_pairs {
                curve_offset(source, result, linear_tolerance)
            } else {
                parallel_line_offset(source, result)
            }
        })
    };
    let CurveOffset { pairs, distance } = grouped_offset_pairs(&members)
        .filter(|_| ordered_pairs)
        .and_then(offset)
        .or_else(|| {
            offset(
                consecutive
                    .iter()
                    .map(|[(_, source), (_, result)]| [*source, *result])
                    .collect(),
            )
        })?;
    Some(
        crate::design::sketches::SketchConstraintDefinition::Offset {
            pairs,
            distance,
            parameter: None,
        },
    )
}

/// The pairs of a run of more than one pair that holds the sources and then the
/// results, in the same order: the secondary identities, which stand beside the
/// curves of `members`, are null in the first half and nonzero in the second.
fn grouped_offset_pairs<'a>(
    members: &[(u64, &'a crate::design::sketches::SketchEntity)],
) -> Option<Vec<[&'a crate::design::sketches::SketchEntity; 2]>> {
    let (sources, results) = members.split_at(members.len().checked_div(2_usize)?);
    (sources.len() > 1
        && sources.iter().all(|(secondary, _)| *secondary == 0)
        && results.iter().all(|(secondary, _)| *secondary != 0))
    .then(|| {
        sources
            .iter()
            .zip(results)
            .map(|((_, source), (_, result))| [*source, *result])
            .collect()
    })
}

/// The symmetry of the carriers of the first two entities in the third, where
/// the third is the only axis of the three.
pub(super) fn exact_carrier_symmetry(
    entities: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Option<SketchConstraintDefinition> {
    let [_, _, third] = entities else {
        return None;
    };
    sole_axis_symmetry(entities, |first, second, start, end| {
        reflected_carriers_match(first, second, start, end, linear_tolerance)
    })
    .filter(|definition| {
        matches!(definition, SketchConstraintDefinition::Symmetric { axis, .. } if axis == third.id())
    })
}

fn reflected_carriers_match(
    first: &SketchGeometry,
    second: &SketchGeometry,
    axis_start: &Point2,
    axis_end: &Point2,
    linear_tolerance: f64,
) -> bool {
    match (first, second) {
        (
            SketchGeometry::Curve(PlanarCurve::Line { start, end }),
            SketchGeometry::Curve(PlanarCurve::Line { .. }),
        ) => {
            let (Some(start), Some(end), Some(target)) = (
                reflect_point(start.get(), *axis_start, *axis_end),
                reflect_point(end.get(), *axis_start, *axis_end),
                second.straight(),
            ) else {
                return false;
            };
            let reflected_ends = [start, end].map(|point| Vector3::new(point.u, point.v, 0.0));
            let [start, end] = reflected_ends;
            let Some(reflected) = Straight::segment(start, end) else {
                return false;
            };
            angle_matches(reflected, target, 0.0, linear_tolerance)
                && reflected_ends.into_iter().all(|point| {
                    let offset = target.direction.scale(target.along(point));
                    let projected = Vector3::new(
                        target.through.x + offset.x,
                        target.through.y + offset.y,
                        target.through.z + offset.z,
                    );
                    let projected = Point2::new(projected.x, projected.y);
                    projected.is_finite()
                        && points_close(Point2::new(point.x, point.y), projected, linear_tolerance)
                })
        }
        (
            SketchGeometry::Curve(
                PlanarCurve::Circle {
                    center: first_center,
                    radius: first_radius,
                }
                | PlanarCurve::Arc {
                    center: first_center,
                    radius: first_radius,
                    ..
                },
            ),
            SketchGeometry::Curve(
                PlanarCurve::Circle {
                    center: second_center,
                    radius: second_radius,
                }
                | PlanarCurve::Arc {
                    center: second_center,
                    radius: second_radius,
                    ..
                },
            ),
        ) => {
            linear_measurement_matches(first_radius.get(), second_radius.get(), linear_tolerance)
                && reflect_point(first_center.get(), *axis_start, *axis_end).is_some_and(
                    |reflected| points_close(reflected, second_center.get(), linear_tolerance),
                )
        }
        _ => false,
    }
}

/// The symmetry of two of the three entities in the line that is the third.
/// `None` when no line or more than one line is such an axis.
fn reflected_symmetry_at_tolerance(
    entities: &[&crate::design::sketches::SketchEntity],
    linear_tolerance: f64,
) -> Option<SketchConstraintDefinition> {
    sole_axis_symmetry(entities, |first, second, start, end| {
        reflected_geometry_matches_at_tolerance(first, second, start, end, linear_tolerance)
    })
}

/// The symmetry of two of the three entities in the line that is the third,
/// where `mirrored` tells whether two geometries mirror in an axis.
fn sole_axis_symmetry(
    entities: &[&crate::design::sketches::SketchEntity],
    mirrored: impl Fn(&SketchGeometry, &SketchGeometry, &Point2, &Point2) -> bool,
) -> Option<SketchConstraintDefinition> {
    let [first, second, third] = entities else {
        return None;
    };
    if first.id() == second.id() || first.id() == third.id() || second.id() == third.id() {
        return None;
    }
    let mut candidate = None;
    for (axis_ordinal, axis) in entities.iter().enumerate() {
        let axis = *axis;
        let SketchGeometry::Curve(PlanarCurve::Line {
            start: axis_start,
            end: axis_end,
        }) = &axis.geometry
        else {
            continue;
        };
        let others = match axis_ordinal {
            0 => [*second, *third],
            1 => [*first, *third],
            _ => [*first, *second],
        };
        if mirrored(
            &others[0].geometry,
            &others[1].geometry,
            axis_start,
            axis_end,
        ) && candidate
            .replace(SketchConstraintDefinition::Symmetric {
                first: SketchLocus::Entity(others[0].id().clone()),
                second: SketchLocus::Entity(others[1].id().clone()),
                axis: axis.id().clone(),
            })
            .is_some()
        {
            return None;
        }
    }
    candidate
}

fn reflected_geometry_matches_at_tolerance(
    first: &crate::design::sketches::SketchGeometry,
    second: &crate::design::sketches::SketchGeometry,
    axis_start: &Point2,
    axis_end: &Point2,
    linear_tolerance: f64,
) -> bool {
    let mirrors = |first: Point2, second: Point2| {
        reflect_point(first, *axis_start, *axis_end)
            .is_some_and(|reflected| points_close(reflected, second, linear_tolerance))
    };
    match (first, second) {
        (
            SketchGeometry::Curve(PlanarCurve::Nurbs(first)),
            SketchGeometry::Curve(PlanarCurve::Nurbs(second)),
        ) => [Sense::Forward, Sense::Reversed].into_iter().any(|sense| {
            first.is_same_curve(
                second,
                sense,
                ParameterRelation::Affine,
                EPS_DIMENSIONS_REFLECTED_GEOMETRY_MATCHES_E9,
                mirrors,
            )
        }),
        (first, second) => {
            let shape = |geometry: &SketchGeometry| match geometry {
                SketchGeometry::Curve(curve) => Shape::of_planar(curve),
                SketchGeometry::Text(_) => None,
            };
            // The axis is unbounded: its direction is exact, so its length
            // does not widen the tolerance.
            let along = Vector3::new(axis_end.u - axis_start.u, axis_end.v - axis_start.v, 0.0);
            let length = along.norm();
            let through = Vector3::new(axis_start.u, axis_start.v, 0.0);
            let axis = (length > EPS_REFLECTION_AXIS_LENGTH && length.is_finite())
                .then(|| Shape::Line(Straight::new(through, along.scale(1.0 / length))));
            shape(first)
                .zip(shape(second))
                .zip(axis)
                .and_then(|((first, second), axis)| {
                    let tolerance = SolvedCoordinates { linear_tolerance };
                    first.mirrors(second, axis, &tolerance)
                })
                .is_some_and(Residual::holds)
        }
    }
}

const EPS_REFLECTION_AXIS_LENGTH: f64 = 1.0e-9;

fn reflect_point(point: Point2, axis_start: Point2, axis_end: Point2) -> Option<Point2> {
    let direction =
        cadmpeg_ir::math::Vector3::new(axis_end.u - axis_start.u, axis_end.v - axis_start.v, 0.0);
    if direction.norm() <= EPS_REFLECTION_AXIS_LENGTH {
        return None;
    }
    let unit = cadmpeg_ir::scalar::FiniteVector3::new(direction)?.unit_nonzero()?;
    let normal = Point2::new(-unit.y, unit.x);
    let distance = normal
        .u
        .mul_add(point.u - axis_start.u, normal.v * (point.v - axis_start.v));
    if !distance.is_finite() {
        return None;
    }
    let reflected = Point2::new(
        (-2.0 * normal.u).mul_add(distance, point.u),
        (-2.0 * normal.v).mul_add(distance, point.v),
    );
    reflected.is_finite().then_some(reflected)
}

pub(super) fn relation_kind_name(relation: &SketchRelation) -> String {
    struct Names([Option<&'static str>; 21]);
    impl std::fmt::Display for Names {
        fn fmt(&self, formatter: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
            let mut separator = "";
            for name in self.0.iter().flatten() {
                formatter.write_str(separator)?;
                formatter.write_str(name)?;
                separator = "+";
            }
            Ok(())
        }
    }
    let mut names = [None; 21];
    for (slot, kind) in names.iter_mut().zip(
        cadmpeg_f3d_native::records::sketch_relations::constraint_kinds_iter(
            relation.definition.state(),
        ),
    ) {
        *slot = Some(match kind {
            SketchConstraintKind::Coincident => "coincident",
            SketchConstraintKind::Colinear => "collinear",
            SketchConstraintKind::Concentric => "concentric",
            SketchConstraintKind::EqualLength => "equal_length",
            SketchConstraintKind::Parallel => "parallel",
            SketchConstraintKind::Perpendicular => "perpendicular",
            SketchConstraintKind::Horizontal => "horizontal",
            SketchConstraintKind::Vertical => "vertical",
            SketchConstraintKind::Tangent => "tangent",
            SketchConstraintKind::Curvature => "curvature",
            SketchConstraintKind::Symmetry => "symmetry",
            SketchConstraintKind::Equal => "equal",
            SketchConstraintKind::Midpoint => "midpoint",
            SketchConstraintKind::Polygon => "polygon",
            SketchConstraintKind::Offset => "offset",
            SketchConstraintKind::SplineGroup => "spline_group",
            SketchConstraintKind::CircularPattern => "circular_pattern",
            SketchConstraintKind::RectangularPattern => "rectangular_pattern",
            SketchConstraintKind::TextFrame => "text_frame",
            SketchConstraintKind::TextPath => "text_path",
        });
    }
    if crate::design::relation_kinds::unknown_constraint_bits(relation.definition.state()) != 0 {
        names[20] = Some("unknown_bits");
    }
    Names(names).to_string()
}

pub(super) fn sketch_normal_sign(normal: &Vector3) -> Option<f64> {
    (normal.x.abs() <= EPS_DIMENSIONS_SKETCH_NORMAL_SIGN_E9
        && normal.y.abs() <= EPS_DIMENSIONS_SKETCH_NORMAL_SIGN_E9
        && (normal.z.abs() - 1.0).abs() <= EPS_DIMENSIONS_SKETCH_NORMAL_SIGN_E9)
        .then_some(normal.z.signum())
}

mod outside_frames;

#[cfg(test)]
mod tests;

#[cfg(test)]
mod numerical_range_tests;
