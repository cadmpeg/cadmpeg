// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

use super::project_dimension_constraints;
use crate::design::dimensions::DimensionConstraintInputs;
use crate::design::sketches::SketchConstraint;
use crate::design::sketches::{SketchConstraintDefinition, SketchEntity, SketchGeometry};
use crate::design::test_support::{annotation_frame, AnnotationFrameSpec};
use crate::record_ids::neutral_sketch_id;
use crate::records::dimensions::DesignDimensionAnnotationFrame;
use crate::records::identity::Located;
use crate::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterDiscriminator, DesignParameterDraft,
    DesignParameterOwner, DesignParameterOwnerWire, DesignParameterSource,
};
use crate::records::references::DesignClassTag;
use crate::records::sketch_geometry::{
    SketchPoint, SketchPointClosure, SketchPointCompanion, SketchPointDraft, SketchPointRecordForm,
};
use crate::records::sketch_placement::{
    DesignSketchFrame, DesignSketchFrameForm, DesignSketchPlacement,
};

const STREAM: &str = "f3d:A";
const SKETCH_ENTITY: u32 = 100;
const PARAMETER: u32 = 20;
const OWNER: u32 = 21;
const COMPANION: u32 = 22;
const CONTAINER: u32 = 30;
const POINT: u32 = 40;
/// A companion with no parameter.
const OTHER_COMPANION: u32 = 99;

fn class_tag(tag: &str) -> DesignClassTag {
    DesignClassTag::try_from(tag.to_owned()).unwrap()
}

fn placement() -> DesignSketchPlacement {
    DesignSketchPlacement {
        display_name: None,
        frame: DesignSketchFrame::new(0, DesignSketchFrameForm::ScopeCompact).unwrap(),
        id: format!("{STREAM}:design-sketch-placement#0"),
        scope_record_index: Some(10),
        entity_id: crate::records::identity::DesignEntityId::try_from(format!("0_{SKETCH_ENTITY}"))
            .unwrap(),
        visibility: None,
        class_tag: class_tag("356"),
        record_index: 11,
        paired_class_tag: class_tag("259"),
    }
}

/// A 10 mm diameter dimension `d2`.
fn parameter() -> DesignParameter {
    DesignParameter::try_from(DesignParameterDraft {
        id: format!("{STREAM}:design-parameter#{PARAMETER}"),
        byte_offset: 0,
        class_tag: class_tag("305"),
        record_index: PARAMETER,
        source_ordinal: 2,
        source: DesignParameterSource::new(
            "Diameter Dimension-2".into(),
            Some(21),
            Some(Located {
                value: DesignParameterDiscriminator::Code0,
                offset: 22,
            }),
        )
        .unwrap(),
        expression: "10 mm".into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: Some(crate::records::identity::RecordedValue {
            value: "mm".into(),
            offset: 70,
        }),
        name: "d2".into(),
        name_offset: 80,
        evaluated_value: 1.0,
        evaluated_value_offset: 90,
    })
    .unwrap()
}

fn owner() -> DesignParameterOwner {
    DesignParameterOwner::try_from(DesignParameterOwnerWire {
        id: format!("{STREAM}:design-parameter-owner#{OWNER}"),
        byte_offset: 0,
        frame_length: 104,
        class_tag: class_tag("292"),
        record_index: OWNER,
        scope_record_index: 10,
        local_ordinal: 0,
        evaluated_value: 1.0,
        evaluated_value_offset: 40,
        parameter_record_index: PARAMETER,
        owned_ordinal: 0,
        variant: Some(0),
        companion_record_index: COMPANION,
    })
    .unwrap()
}

fn companion() -> DesignParameterCompanion {
    DesignParameterCompanion::unbound(
        format!("{STREAM}:design-parameter-companion#{COMPANION}"),
        0,
        class_tag("408"),
        COMPANION,
        OWNER,
        std::num::NonZeroU64::new(1).unwrap(),
        42,
    )
}

fn point() -> SketchPoint {
    SketchPoint::try_from(SketchPointDraft {
        id: format!("{STREAM}:sketch-point#{POINT}"),
        record_index: POINT,
        owner_reference: Some(SKETCH_ENTITY),
        geometry_group: None,
        class_tag: class_tag("300"),
        byte_offset: 0,
        coordinate_offset: 0,
        companion: SketchPointCompanion {
            incident_curves: Vec::new(),
        },
        record_form: SketchPointRecordForm::version11(
            u64::from(POINT),
            SketchPointClosure::Selector0State0,
            None,
            0.0,
        ),
        paired_reference: 0,
        coordinates: Point2::new(0.0, 0.0),
    })
    .unwrap()
}

/// The diameter frame in the payload of companion `container` that governs
/// `governed` and names the point `POINT`, which no diameter measures.
fn frame(typed: bool, container: u32, governed: u32) -> DesignDimensionAnnotationFrame {
    annotation_frame(&AnnotationFrameSpec {
        stream: STREAM,
        typed,
        container,
        governed_companion: governed,
        governing_owner: OWNER,
        sketch: SKETCH_ENTITY,
        member: POINT,
    })
}

/// The dimension `d2`, the point `POINT`, and a circle of radius `radius` mm
/// in one sketch.
struct Sketch {
    placement: DesignSketchPlacement,
    parameter: DesignParameter,
    owner: DesignParameterOwner,
    companion: DesignParameterCompanion,
    points: [SketchPoint; 1],
    circle: SketchEntity,
    entities: Vec<SketchEntity>,
}

impl Sketch {
    fn new(radius: f64) -> Self {
        let placement = placement();
        let points = [point()];
        let sketch = neutral_sketch_id(&placement);
        let circle = SketchEntity::new(
            SketchEntityId::mint("synthetic:test:id#circle").unwrap(),
            sketch.clone(),
            SketchGeometry::circle(Point2::new(3.0, 0.0), Length::new(radius).unwrap()).unwrap(),
        );
        let entities = vec![
            SketchEntity::new(
                SketchEntityId::mint("synthetic:test:id#point").unwrap(),
                sketch,
                SketchGeometry::point(points[0].coordinates()).unwrap(),
            )
            .with_native_ref(Some(points[0].id.clone())),
            circle.clone(),
        ];
        Self {
            placement,
            parameter: parameter(),
            owner: owner(),
            companion: companion(),
            points,
            circle,
            entities,
        }
    }

    fn project(
        &self,
        annotation_frames: &[DesignDimensionAnnotationFrame],
    ) -> Vec<SketchConstraint> {
        project_dimension_constraints(
            &DimensionConstraintInputs {
                placements: std::slice::from_ref(&self.placement),
                parameters: std::slice::from_ref(&self.parameter),
                owners: std::slice::from_ref(&self.owner),
                pairs: &[],
                groups: &[],
                annotation_frames,
                null_pairs: &[],
                companions: std::slice::from_ref(&self.companion),
                recipe_records: &[],
                points: &self.points,
                curves: &[],
                entities: &self.entities,
            },
            &[],
        )
    }
}

#[test]
fn a_typed_frame_without_an_exact_definition_keeps_the_companion_relation() {
    let sketch = Sketch::new(5.0);
    let unread = sketch.project(&[]);
    let [constraint] = unread.as_slice() else {
        panic!("one companion relation: {unread:?}");
    };
    assert!(matches!(
        &constraint.definition,
        SketchConstraintDefinition::Diameter { entity, .. } if entity == sketch.circle.id()
    ));
    assert_eq!(sketch.project(&[frame(true, CONTAINER, COMPANION)]), unread);
}

#[test]
fn a_typed_frame_without_any_relation_projects_as_an_unread_frame() {
    let sketch = Sketch::new(6.0);
    assert_eq!(
        sketch.project(&[frame(true, CONTAINER, COMPANION)]),
        sketch.project(&[])
    );
}

#[test]
fn a_typed_frame_without_an_exact_definition_keeps_a_container_only_companion() {
    let sketch = Sketch::new(5.0);
    let container = frame(false, COMPANION, OTHER_COMPANION);
    assert_eq!(
        sketch.project(&[container.clone(), frame(true, CONTAINER, COMPANION)]),
        sketch.project(&[container])
    );
}

mod merge {
    use std::collections::{BTreeMap, HashSet};

    use cadmpeg_ir::design::ids::{ParameterId, SketchConstraintId, SketchEntityId, SketchId};
    use cadmpeg_ir::scalar::Length;

    use crate::design::dimensions::{
        merge_typed_frame_constraints, MeasuredMembers, RepeatedMeasure, ReplacedMeasures,
        TypedFrameConflicts, TypedFrames,
    };
    use crate::design::sketches::{
        OffsetParameter, SketchConstraint, SketchConstraintDefinition, SketchDistanceMeasurement,
        SketchLocus, SketchOffsetPair,
    };

    const TYPED: &str = "f3d:A:design-dimension-annotation-frame#100";
    const OTHER_TYPED: &str = "f3d:A:design-dimension-annotation-frame#200";
    const COMPANION: &str = "f3d:A:design-parameter-companion#22";

    /// The frames `TYPED` and `OTHER_TYPED`, of which `searched` name one member.
    fn frames<'a>(searched: &[&'a str]) -> TypedFrames<'a> {
        TypedFrames {
            ids: HashSet::from([TYPED, OTHER_TYPED]),
            searched: searched.iter().copied().collect(),
            ..TypedFrames::default()
        }
    }

    fn entity(name: &str) -> SketchEntityId {
        SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap()
    }

    fn parameter(name: &str) -> ParameterId {
        ParameterId::mint(format!("synthetic:test:parameter#{name}")).unwrap()
    }

    fn diameter(circle: &str, of: &str) -> SketchConstraintDefinition {
        SketchConstraintDefinition::Diameter {
            entity: entity(circle),
            parameter: parameter(of),
        }
    }

    fn native(of: &str) -> SketchConstraintDefinition {
        native_of(Some(parameter(of)))
    }

    fn native_of(parameter: Option<ParameterId>) -> SketchConstraintDefinition {
        SketchConstraintDefinition::Native {
            native_kind: cadmpeg_core::text::NonBlankString::new("Diameter Dimension").unwrap(),
            native_state: None,
            native_properties: BTreeMap::new(),
            entities: Vec::new(),
            parameter,
            operands: Vec::new(),
        }
    }

    fn constraint(
        id: &str,
        native_ref: &str,
        definition: SketchConstraintDefinition,
    ) -> SketchConstraint {
        SketchConstraint {
            id: SketchConstraintId::mint(format!("synthetic:test:constraint#{id}")).unwrap(),
            sketch: SketchId::mint("synthetic:test:sketch#1").unwrap(),
            definition,
            driving: None,
            native_ref: Some(native_ref.to_owned()),
        }
    }

    fn kept(frames: &[&str]) -> TypedFrameConflicts {
        TypedFrameConflicts {
            kept: frames.iter().map(ToString::to_string).collect(),
            replaced: Vec::new(),
        }
    }

    /// The repeated measure `companion` with `members`, which each of `frames`
    /// replaces.
    fn replaced(frames: &[&str], members: MeasuredMembers) -> TypedFrameConflicts {
        replaced_each(frames, &[("companion", members)])
    }

    /// The repeated measures `measures`, which each of `frames` replaces.
    fn replaced_each(frames: &[&str], measures: &[(&str, MeasuredMembers)]) -> TypedFrameConflicts {
        TypedFrameConflicts {
            kept: Vec::new(),
            replaced: frames
                .iter()
                .map(|frame| ReplacedMeasures {
                    frame: (*frame).to_owned(),
                    measures: measures
                        .iter()
                        .map(|(id, members)| RepeatedMeasure {
                            constraint: format!("synthetic:test:constraint#{id}"),
                            members: *members,
                        })
                        .collect(),
                })
                .collect(),
        }
    }

    /// The offset of `result` from `first` by the parameter `d2`.
    fn offset(result: &str) -> SketchConstraintDefinition {
        SketchConstraintDefinition::Offset {
            pairs: vec![SketchOffsetPair {
                source: entity("first"),
                result: entity(result),
                source_reversed: false,
            }],
            distance: Length::new(10.0).unwrap(),
            parameter: Some(OffsetParameter {
                id: parameter("d2"),
                negated: false,
            }),
        }
    }

    /// The two measures of `d2` that equal its value.
    fn repeated_length() -> SketchConstraintDefinition {
        SketchConstraintDefinition::RepeatedLength {
            entities: vec![entity("first"), entity("second")],
            parameter: parameter("d2"),
        }
    }

    fn merge(
        kept: Vec<SketchConstraint>,
        read: Vec<SketchConstraint>,
    ) -> (Vec<SketchConstraint>, TypedFrameConflicts) {
        merge_typed_frame_constraints(kept, read, &frames(&[]), &HashSet::new())
    }

    #[test]
    fn a_typed_frame_that_names_another_member_keeps_the_relation_and_is_reported() {
        let companion = constraint("companion", COMPANION, diameter("first", "d2"));
        let (constraints, conflicts) = merge(
            vec![companion.clone()],
            vec![constraint("typed", TYPED, diameter("second", "d2"))],
        );
        assert_eq!(constraints, [companion]);
        assert_eq!(conflicts, kept(&[TYPED]));
    }

    #[test]
    fn a_typed_frame_that_states_the_kept_relation_is_not_reported() {
        let companion = constraint("companion", COMPANION, diameter("first", "d2"));
        let (constraints, conflicts) = merge(
            vec![companion.clone()],
            vec![constraint("typed", TYPED, diameter("first", "d2"))],
        );
        assert_eq!(constraints, [companion]);
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn a_typed_frame_replaces_the_native_constraints_of_its_parameter() {
        let typed = constraint("typed", TYPED, diameter("second", "d2"));
        let other = constraint("other", COMPANION, native("d3"));
        let (constraints, conflicts) = merge(
            vec![constraint("native", COMPANION, native("d2")), other.clone()],
            vec![typed.clone()],
        );
        assert_eq!(constraints, [other, typed]);
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn a_typed_frame_adds_the_relation_of_a_parameter_with_none() {
        let typed = constraint("typed", TYPED, diameter("second", "d2"));
        let (constraints, conflicts) = merge(Vec::new(), vec![typed.clone()]);
        assert_eq!(constraints, [typed]);
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn a_constraint_of_another_source_in_the_read_projection_is_not_added() {
        let (constraints, conflicts) = merge(
            Vec::new(),
            vec![constraint("companion", COMPANION, diameter("first", "d2"))],
        );
        assert!(constraints.is_empty());
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn a_typed_constraint_without_a_parameter_is_not_added() {
        let (constraints, conflicts) = merge(
            Vec::new(),
            vec![constraint("typed", TYPED, native_of(None))],
        );
        assert!(constraints.is_empty());
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn typed_constraints_that_share_an_identity_and_differ_are_not_added() {
        let native = constraint("native", COMPANION, native("d2"));
        let (constraints, conflicts) = merge(
            vec![native.clone()],
            vec![
                constraint("typed", TYPED, diameter("first", "d2")),
                constraint("typed", OTHER_TYPED, diameter("second", "d2")),
            ],
        );
        assert_eq!(constraints, [native]);
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn typed_constraints_that_share_an_identity_and_agree_are_added_once() {
        let typed = constraint("typed", TYPED, diameter("first", "d2"));
        let (constraints, _) = merge(
            Vec::new(),
            vec![
                typed.clone(),
                constraint("typed", OTHER_TYPED, diameter("first", "d2")),
            ],
        );
        assert_eq!(constraints, [typed]);
    }

    #[test]
    fn a_typed_frame_replaces_each_repeated_measure_of_a_companion() {
        let typed = constraint("typed", TYPED, diameter("second", "d2"));
        let locus = |name: &str| SketchLocus::Entity(entity(name));
        let measurement = |first: &str, second: &str| SketchDistanceMeasurement::Distance {
            first: locus(first),
            second: locus(second),
        };
        for (repeated, members) in [
            (repeated_length(), MeasuredMembers::Lines(2)),
            (
                SketchConstraintDefinition::RepeatedDistance {
                    measurements: vec![
                        measurement("first", "second"),
                        measurement("third", "fourth"),
                    ],
                    parameter: parameter("d2"),
                },
                MeasuredMembers::Pairs(2),
            ),
            (
                SketchConstraintDefinition::ParallelLineSetDistance {
                    first: vec![entity("first")],
                    second: vec![entity("second"), entity("third")],
                    parameter: parameter("d2"),
                },
                MeasuredMembers::CarrierLines(3),
            ),
        ] {
            let (constraints, conflicts) = merge(
                vec![constraint("companion", COMPANION, repeated)],
                vec![typed.clone()],
            );
            assert_eq!(constraints, std::slice::from_ref(&typed));
            assert_eq!(conflicts, replaced(&[TYPED], members));
        }
    }

    #[test]
    fn a_repeated_radius_or_diameter_of_a_companion_is_kept() {
        let entities = vec![entity("first"), entity("second")];
        for repeated in [
            SketchConstraintDefinition::RepeatedRadius {
                entities: entities.clone(),
                parameter: parameter("d2"),
            },
            SketchConstraintDefinition::RepeatedDiameter {
                entities,
                parameter: parameter("d2"),
            },
        ] {
            let companion = constraint("companion", COMPANION, repeated);
            let (constraints, conflicts) = merge(
                vec![companion.clone()],
                vec![constraint("typed", TYPED, diameter("second", "d2"))],
            );
            assert_eq!(constraints, [companion]);
            assert_eq!(conflicts, kept(&[TYPED]));
        }
    }

    #[test]
    fn a_typed_constraint_of_another_sketch_replaces_no_repeated_measure() {
        let companion = constraint("companion", COMPANION, repeated_length());
        let typed = SketchConstraint {
            sketch: SketchId::mint("synthetic:test:sketch#2").unwrap(),
            ..constraint("typed", TYPED, diameter("second", "d2"))
        };
        let (constraints, conflicts) = merge(vec![companion.clone()], vec![typed]);
        assert_eq!(constraints, [companion]);
        assert_eq!(conflicts, kept(&[TYPED]));
    }

    #[test]
    fn a_typed_constraint_of_one_of_two_sketches_replaces_no_repeated_measure() {
        let companion = constraint("companion", COMPANION, repeated_length());
        let other = SketchConstraint {
            sketch: SketchId::mint("synthetic:test:sketch#2").unwrap(),
            ..constraint("other", COMPANION, repeated_length())
        };
        for repeated in [
            [companion.clone(), other.clone()],
            [other.clone(), companion.clone()],
        ] {
            let (constraints, conflicts) = merge(
                repeated.to_vec(),
                vec![constraint("typed", TYPED, diameter("second", "d2"))],
            );
            assert_eq!(constraints, repeated);
            assert_eq!(conflicts, kept(&[TYPED]));
        }
    }

    /// No search gives the diameter of the one member that the frame names.
    #[test]
    fn a_frame_of_one_member_that_gives_no_offset_replaces_the_repeated_measure() {
        let typed = constraint("typed", TYPED, diameter("second", "d2"));
        assert_eq!(
            merge_typed_frame_constraints(
                vec![constraint("companion", COMPANION, repeated_length())],
                vec![typed.clone()],
                &frames(&[TYPED]),
                &HashSet::new(),
            ),
            (vec![typed], replaced(&[TYPED], MeasuredMembers::Lines(2)))
        );
    }

    #[test]
    fn an_offset_of_a_frame_that_names_one_curve_replaces_no_repeated_measure() {
        let companion = constraint("companion", COMPANION, repeated_length());
        let native = constraint("native", COMPANION, native("d2"));
        let typed = constraint("typed", TYPED, offset("third"));
        let merge = |stated: &SketchConstraint, searched: &[&str]| {
            merge_typed_frame_constraints(
                vec![stated.clone()],
                vec![typed.clone()],
                &frames(searched),
                &HashSet::new(),
            )
        };
        assert_eq!(
            merge(&companion, &[TYPED]),
            (vec![companion.clone()], kept(&[TYPED]))
        );
        assert_eq!(
            merge(&companion, &[]),
            (
                vec![typed.clone()],
                replaced(&[TYPED], MeasuredMembers::Lines(2))
            )
        );
        assert_eq!(
            merge(&native, &[TYPED]),
            (vec![typed.clone()], TypedFrameConflicts::default())
        );
    }

    /// The other frame names one curve, and its offset comes from a search.
    #[test]
    fn a_searched_offset_that_differs_from_a_typed_constraint_keeps_the_repeated_measure() {
        let companion = constraint("companion", COMPANION, repeated_length());
        let named = constraint("typed", TYPED, diameter("second", "d2"));
        let searched = constraint("typed", OTHER_TYPED, offset("third"));
        for read in [vec![named.clone(), searched.clone()], vec![searched, named]] {
            assert_eq!(
                merge_typed_frame_constraints(
                    vec![companion.clone()],
                    read,
                    &frames(&[OTHER_TYPED]),
                    &HashSet::new(),
                ),
                (vec![companion.clone()], kept(&[TYPED, OTHER_TYPED]))
            );
        }
    }

    #[test]
    fn a_searched_offset_that_agrees_with_a_typed_constraint_replaces_the_repeated_measure() {
        let companion = constraint("companion", COMPANION, repeated_length());
        let named = constraint("typed", TYPED, offset("third"));
        let searched = constraint("typed", OTHER_TYPED, offset("third"));
        for read in [
            vec![named.clone(), searched.clone()],
            vec![searched, named.clone()],
        ] {
            assert_eq!(
                merge_typed_frame_constraints(
                    vec![companion.clone()],
                    read,
                    &frames(&[OTHER_TYPED]),
                    &HashSet::new(),
                ),
                (
                    vec![named.clone()],
                    replaced(&[TYPED, OTHER_TYPED], MeasuredMembers::Lines(2))
                )
            );
        }
    }

    #[test]
    fn a_searched_offset_that_states_a_kept_relation_is_not_reported() {
        let companion = constraint("companion", COMPANION, repeated_length());
        let other = constraint("other", COMPANION, offset("third"));
        let (constraints, conflicts) = merge_typed_frame_constraints(
            vec![companion.clone(), other.clone()],
            vec![constraint("typed", TYPED, offset("third"))],
            &frames(&[TYPED]),
            &HashSet::new(),
        );
        assert_eq!(constraints, [companion, other]);
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn a_typed_frame_names_each_repeated_measure_that_it_replaces() {
        let typed = constraint("typed", TYPED, diameter("second", "d2"));
        let lines = SketchConstraintDefinition::ParallelLineSetDistance {
            first: vec![entity("first")],
            second: vec![entity("second"), entity("third")],
            parameter: parameter("d2"),
        };
        let (constraints, conflicts) = merge(
            vec![
                constraint("lengths", COMPANION, repeated_length()),
                constraint("lines", COMPANION, lines),
            ],
            vec![typed.clone()],
        );
        assert_eq!(constraints, [typed]);
        assert_eq!(
            conflicts,
            replaced_each(
                &[TYPED],
                &[
                    ("lengths", MeasuredMembers::Lines(2)),
                    ("lines", MeasuredMembers::CarrierLines(3)),
                ]
            )
        );
    }

    #[test]
    fn a_repeated_measure_beside_another_relation_of_its_parameter_is_kept() {
        let companion = constraint("companion", COMPANION, repeated_length());
        let other = constraint("other", COMPANION, diameter("third", "d2"));
        let (constraints, conflicts) = merge(
            vec![companion.clone(), other.clone()],
            vec![constraint("typed", TYPED, diameter("second", "d2"))],
        );
        assert_eq!(constraints, [companion, other]);
        assert_eq!(conflicts, kept(&[TYPED]));
    }

    #[test]
    fn a_repeated_measure_of_another_parameter_is_kept() {
        let companion = constraint("companion", COMPANION, repeated_length());
        let typed = constraint("typed", TYPED, diameter("second", "d3"));
        let (constraints, conflicts) = merge(vec![companion.clone()], vec![typed.clone()]);
        assert_eq!(constraints, [companion, typed]);
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn differing_typed_constraints_keep_the_repeated_measure_and_are_reported() {
        let companion = constraint("companion", COMPANION, repeated_length());
        let (constraints, conflicts) = merge(
            vec![companion.clone()],
            vec![
                constraint("typed", TYPED, diameter("first", "d2")),
                constraint("typed", OTHER_TYPED, diameter("second", "d2")),
            ],
        );
        assert_eq!(constraints, [companion]);
        assert_eq!(conflicts, kept(&[TYPED, OTHER_TYPED]));
    }

    #[test]
    fn agreeing_typed_constraints_replace_the_repeated_measure_and_are_reported() {
        let typed = constraint("typed", TYPED, diameter("first", "d2"));
        let (constraints, conflicts) = merge(
            vec![constraint("companion", COMPANION, repeated_length())],
            vec![
                typed.clone(),
                constraint("typed", OTHER_TYPED, diameter("first", "d2")),
            ],
        );
        assert_eq!(constraints, [typed]);
        assert_eq!(
            conflicts,
            replaced(&[TYPED, OTHER_TYPED], MeasuredMembers::Lines(2))
        );
    }

    #[test]
    fn a_kept_constraint_takes_the_driving_state_of_its_parameter() {
        let companion = constraint("companion", COMPANION, diameter("first", "d2"));
        let other = constraint("other", COMPANION, diameter("third", "d3"));
        let mut typed = constraint("typed", TYPED, diameter("second", "d2"));
        typed.driving = Some(false);
        let (constraints, _) = merge(vec![companion.clone(), other.clone()], vec![typed]);
        assert_eq!(
            constraints,
            [
                SketchConstraint {
                    driving: Some(false),
                    ..companion
                },
                other
            ]
        );
    }
}

#[test]
fn a_typed_frame_binds_no_sketch_owner() {
    use crate::design::dimensions::{bind_dimension_loci, DimensionLocusInputs};

    let bind = |frame: DesignDimensionAnnotationFrame| {
        let mut points = [point()];
        let mut losses = Vec::new();
        bind_dimension_loci(
            DimensionLocusInputs {
                placements: &[placement()],
                owners: &[owner()],
                pairs: &[],
                groups: &[],
                annotation_frames: &[frame],
                null_pairs: &[],
            },
            &mut points,
            &mut [],
            &mut losses,
        );
        let [point] = points;
        (point.owner_reference, losses)
    };
    let other_sketch = |typed| {
        annotation_frame(&AnnotationFrameSpec {
            stream: STREAM,
            typed,
            container: CONTAINER,
            governed_companion: COMPANION,
            governing_owner: OWNER,
            sketch: SKETCH_ENTITY + 1,
            member: POINT,
        })
    };
    let (owner, losses) = bind(other_sketch(true));
    assert_eq!(owner, Some(SKETCH_ENTITY));
    assert!(losses.is_empty());
    let (owner, _) = bind(other_sketch(false));
    assert_eq!(owner, None);
}
