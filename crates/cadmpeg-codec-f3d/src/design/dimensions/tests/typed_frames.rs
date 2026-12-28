// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

use super::frame_fixtures::{
    class_tag, companion, owner, placement, COMPANION, OWNER, SKETCH_ENTITY, STREAM,
};
use super::millimetre_parameter;
use super::project_dimension_constraints;
use crate::design::dimensions::DimensionConstraintInputs;
use crate::design::sketches::SketchConstraint;
use crate::design::sketches::{SketchConstraintDefinition, SketchEntity, SketchGeometry};
use crate::design::test_support::{annotation_frame, AnnotationFrameSpec};
use crate::record_ids::neutral_sketch_id;
use cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame;
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner,
};
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchPoint, SketchPointClosure, SketchPointDraft, SketchPointRecordForm,
};
use cadmpeg_f3d_native::records::sketch_placement::DesignSketchPlacement;

const CONTAINER: u32 = 30;
const POINT: u32 = 40;
const OTHER_COMPANION: u32 = 99;

fn parameter() -> DesignParameter {
    millimetre_parameter(2, "Diameter Dimension-2", "10 mm", "d2", 1.0)
}

fn point() -> SketchPoint {
    SketchPoint::try_from(SketchPointDraft {
        owner_reference: Some(SKETCH_ENTITY),
        class_tag: class_tag("300"),
        coordinate_offset: 0,
        record_form: SketchPointRecordForm::version11(
            std::num::NonZeroU64::new(u64::from(POINT)).unwrap(),
            SketchPointClosure::Selector0State0,
            None,
            0.0,
        ),
        ..crate::design::test_support::sketch_point_draft(
            format!("{STREAM}:sketch-point#{POINT}"),
            POINT,
        )
    })
    .unwrap()
}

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
            owner: owner(1.0),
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
        AngleSweep, OffsetParameter, SketchConstraint, SketchConstraintDefinition,
        SketchDistanceMeasurement, SketchOffsetPair,
    };
    use cadmpeg_ir::design::stated_relation::SketchLocus;

    const TYPED: &str = "f3d:A:design-dimension-annotation-frame#100";
    const OTHER_TYPED: &str = "f3d:A:design-dimension-annotation-frame#200";
    const THIRD_TYPED: &str = "f3d:A:design-dimension-annotation-frame#300";
    const FOURTH_TYPED: &str = "f3d:A:design-dimension-annotation-frame#400";
    const COMPANION: &str = "f3d:A:design-parameter-companion#22";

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

    fn replaced(frames: &[&str], members: MeasuredMembers) -> TypedFrameConflicts {
        replaced_each(frames, &[("companion", members)])
    }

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

    /// Repeated diameters of `first`, `second` and `third`, one for each of
    /// `parameters`.
    fn repeated_diameters(parameters: &[&str]) -> Vec<SketchConstraint> {
        parameters
            .iter()
            .map(|of| {
                let definition = SketchConstraintDefinition::RepeatedDiameter {
                    entities: ["first", "second", "third"].map(entity).to_vec(),
                    parameter: parameter(of),
                };
                constraint(&format!("companion-{of}"), COMPANION, definition)
            })
            .collect()
    }

    #[test]
    fn typed_frames_that_each_name_a_circle_of_their_own_replace_repeated_diameters() {
        let typed = [
            constraint("typed-d2", TYPED, diameter("first", "d2")),
            constraint("typed-d3", OTHER_TYPED, diameter("second", "d3")),
        ];
        let (constraints, conflicts) = merge(repeated_diameters(&["d2", "d3"]), typed.to_vec());
        assert_eq!(constraints, typed);
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn typed_frames_without_a_circle_for_each_parameter_keep_repeated_diameters() {
        let typed = |second: &str| {
            vec![
                constraint("typed-d2", TYPED, diameter("first", "d2")),
                constraint("typed-d3", OTHER_TYPED, diameter(second, "d3")),
            ]
        };
        for (parameters, second) in [
            (&["d2", "d3"][..], "first"),
            (&["d2", "d3", "d4"][..], "second"),
        ] {
            let companions = repeated_diameters(parameters);
            let (constraints, conflicts) = merge(companions.clone(), typed(second));
            assert_eq!(constraints, companions);
            assert_eq!(conflicts, kept(&[TYPED, OTHER_TYPED]));
        }
    }

    #[test]
    fn a_parameter_with_contradicting_typed_frames_keeps_its_group_of_repeated_diameters() {
        let repeated = |of: &str, circles: &[&str]| {
            let definition = SketchConstraintDefinition::RepeatedDiameter {
                entities: circles.iter().copied().map(entity).collect(),
                parameter: parameter(of),
            };
            constraint(&format!("companion-{of}"), COMPANION, definition)
        };
        let of_both = [
            repeated("d2", &["first", "second"]),
            repeated("d3", &["first", "second"]),
        ];
        // The tolerance of `d3` reaches a circle that the one of `d2` does not.
        let split = [
            repeated("d2", &["first", "second"]),
            repeated("d3", &["first", "second", "third"]),
        ];
        // `d4` has the contradicting frames, and `d2` shares no circle with it.
        let chain = [
            repeated("d2", &["first", "second"]),
            repeated("d3", &["second", "third"]),
            repeated("d4", &["third", "fourth"]),
        ];
        let agreeing = [
            constraint("typed-d2", TYPED, diameter("first", "d2")),
            constraint("typed-d3", OTHER_TYPED, diameter("second", "d3")),
        ];
        let conflicting = constraint("typed-d3", THIRD_TYPED, diameter("third", "d3"));
        let of_other_sketch = SketchConstraint {
            sketch: SketchId::mint("synthetic:test:sketch#2").unwrap(),
            ..conflicting.clone()
        };
        let merge = |companions: &[SketchConstraint], read, foreign: &[&'static str]| {
            let typed = TypedFrames {
                ids: HashSet::from([TYPED, OTHER_TYPED, THIRD_TYPED, FOURTH_TYPED]),
                foreign: foreign.iter().copied().collect(),
                ..TypedFrames::default()
            };
            merge_typed_frame_constraints(companions.to_vec(), read, &typed, &HashSet::new())
        };
        for (companions, third, foreign) in [
            (&of_both, conflicting.clone(), &[THIRD_TYPED][..]),
            (&of_both, of_other_sketch, &[][..]),
            (&split, conflicting, &[][..]),
        ] {
            let mut read = agreeing.to_vec();
            read.push(third);
            let (constraints, conflicts) = merge(companions, read, foreign);
            assert_eq!(constraints, companions);
            assert_eq!(conflicts, kept(&[TYPED, OTHER_TYPED, THIRD_TYPED]));
        }
        let mut read = agreeing.to_vec();
        read.push(constraint("typed-d4", THIRD_TYPED, diameter("third", "d4")));
        let whole = read.clone();
        let (constraints, conflicts) = merge(&chain, read.clone(), &[]);
        assert_eq!(constraints, whole);
        assert_eq!(conflicts, TypedFrameConflicts::default());
        read.push(SketchConstraint {
            sketch: SketchId::mint("synthetic:test:sketch#2").unwrap(),
            ..constraint("typed-d4", FOURTH_TYPED, diameter("fifth", "d4"))
        });
        let (constraints, conflicts) = merge(&chain, read, &[]);
        assert_eq!(constraints, chain);
        assert_eq!(
            conflicts,
            kept(&[TYPED, OTHER_TYPED, THIRD_TYPED, FOURTH_TYPED])
        );
    }

    /// DR-1285: a frame outside the payloads takes part in the case of own circles
    /// only for a parameter that repeats the size.
    #[test]
    fn a_frame_outside_the_payloads_leaves_the_own_circles_of_the_other_frames() {
        let repeated = |of: &str| {
            let definition = SketchConstraintDefinition::RepeatedDiameter {
                entities: vec![entity("first"), entity("second")],
                parameter: parameter(of),
            };
            constraint(&format!("companion-{of}"), COMPANION, definition)
        };
        let own = [
            constraint("typed-d2", TYPED, diameter("first", "d2")),
            constraint("typed-d3", OTHER_TYPED, diameter("second", "d3")),
        ];
        let merge = |companions: &[SketchConstraint], third: &SketchConstraint, outside| {
            let typed = TypedFrames {
                ids: HashSet::from([TYPED, OTHER_TYPED, THIRD_TYPED]),
                outside: HashSet::from([outside]),
                ..TypedFrames::default()
            };
            let mut read = own.to_vec();
            read.push(third.clone());
            merge_typed_frame_constraints(companions.to_vec(), read, &typed, &HashSet::new())
        };
        let group = [repeated("d2"), repeated("d3")];
        let third = constraint("typed-d4", THIRD_TYPED, diameter("first", "d4"));
        let whole = [own[0].clone(), own[1].clone(), third.clone()];
        assert_eq!(
            merge(&group, &third, THIRD_TYPED),
            (whole.to_vec(), TypedFrameConflicts::default())
        );
        // The frame of `d2` lies outside, and `d4` has a payload frame.
        assert_eq!(merge(&group, &third, TYPED).0[..2], group);

        let stated = constraint("companion-d4", COMPANION, diameter("second", "d4"));
        let mut companions = group.to_vec();
        companions.push(stated.clone());
        let (constraints, conflicts) = merge(&companions, &third, THIRD_TYPED);
        assert_eq!(constraints, companions);
        assert_eq!(conflicts, kept(&[TYPED, OTHER_TYPED, THIRD_TYPED]));

        let mut sized = group.to_vec();
        sized.push(repeated("d4"));
        let (constraints, conflicts) = merge(&sized, &third, THIRD_TYPED);
        assert_eq!(constraints, sized);
        assert_eq!(conflicts, kept(&[TYPED, OTHER_TYPED, THIRD_TYPED]));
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

    /// The angle `d2` from the line `first` to the line `second`.
    fn angle(first: &str, second: &str, sweep: Option<AngleSweep>) -> SketchConstraintDefinition {
        SketchConstraintDefinition::Angle {
            first: entity(first),
            second: entity(second),
            sweep,
            parameter: parameter("d2"),
        }
    }

    fn sweep(second_reversed: bool, clockwise: bool) -> AngleSweep {
        AngleSweep {
            second_reversed,
            clockwise,
        }
    }

    #[test]
    fn a_kept_angle_takes_the_sector_of_its_typed_frame() {
        let companion = constraint("companion", COMPANION, angle("first", "second", None));
        for stated in [
            angle("first", "second", Some(sweep(true, true))),
            angle("second", "first", Some(sweep(false, true))),
        ] {
            let (constraints, conflicts) = merge(
                vec![companion.clone()],
                vec![constraint("typed", TYPED, stated.clone())],
            );
            assert_eq!(
                constraints,
                [SketchConstraint {
                    definition: stated,
                    ..companion.clone()
                }]
            );
            assert_eq!(conflicts, TypedFrameConflicts::default());
        }
    }

    #[test]
    fn an_angle_with_its_lines_exchanged_is_the_same_relation() {
        for (kept_sweep, typed_sweep) in [
            (None, None),
            (Some(sweep(true, false)), Some(sweep(true, true))),
            (Some(sweep(false, true)), Some(sweep(false, false))),
        ] {
            let companion =
                constraint("companion", COMPANION, angle("first", "second", kept_sweep));
            let typed = constraint("typed", TYPED, angle("second", "first", typed_sweep));
            let (constraints, conflicts) = merge(vec![companion.clone()], vec![typed]);
            assert_eq!(constraints, [companion]);
            assert_eq!(conflicts, TypedFrameConflicts::default());
        }
    }

    #[test]
    fn a_typed_frame_with_another_sector_or_line_is_reported() {
        for (stated, typed) in [
            (
                angle("first", "second", Some(sweep(false, false))),
                angle("first", "second", Some(sweep(false, true))),
            ),
            (
                angle("first", "second", None),
                angle("first", "third", Some(sweep(false, false))),
            ),
        ] {
            let companion = constraint("companion", COMPANION, stated);
            let (constraints, conflicts) = merge(
                vec![companion.clone()],
                vec![constraint("typed", TYPED, typed)],
            );
            assert_eq!(constraints, [companion]);
            assert_eq!(conflicts, kept(&[TYPED]));
        }
    }

    #[test]
    fn typed_frames_with_different_sectors_give_a_kept_angle_none() {
        let companion = constraint("companion", COMPANION, angle("first", "second", None));
        let left = angle("first", "second", Some(sweep(false, false)));
        let right = angle("first", "second", Some(sweep(false, true)));
        let (constraints, conflicts) = merge(
            vec![companion.clone()],
            vec![
                constraint("typed", TYPED, left),
                constraint("typed", OTHER_TYPED, right),
            ],
        );
        assert_eq!(constraints, [companion]);
        assert_eq!(conflicts, kept(&[TYPED, OTHER_TYPED]));
    }

    #[test]
    fn typed_frames_that_exchange_the_lines_of_one_sector_add_one_angle() {
        let typed = constraint(
            "typed",
            TYPED,
            angle("first", "second", Some(sweep(true, true))),
        );
        let exchanged = angle("second", "first", Some(sweep(true, false)));
        let (constraints, conflicts) = merge(
            Vec::new(),
            vec![typed.clone(), constraint("typed", OTHER_TYPED, exchanged)],
        );
        assert_eq!(constraints, [typed]);
        assert_eq!(conflicts, TypedFrameConflicts::default());
    }

    #[test]
    fn typed_frames_with_different_sectors_add_one_angle_without_a_sector() {
        let opposed = [
            angle("first", "second", Some(sweep(false, false))),
            angle("second", "first", Some(sweep(true, true))),
        ];
        let read = [
            constraint("typed", TYPED, opposed[0].clone()),
            constraint("typed", OTHER_TYPED, opposed[1].clone()),
        ];
        let added = constraint("typed", TYPED, angle("first", "second", None));
        for companion in [None, Some(constraint("native", COMPANION, native("d2")))] {
            let (constraints, conflicts) = merge(companion.into_iter().collect(), read.to_vec());
            assert_eq!(constraints, std::slice::from_ref(&added));
            assert_eq!(conflicts, TypedFrameConflicts::default());
        }
    }

    #[test]
    fn a_typed_frame_without_a_sector_takes_the_sector_of_the_other() {
        let sector = angle("first", "second", Some(sweep(true, true)));
        let open = angle("second", "first", None);
        for [earlier, later] in [[&sector, &open], [&open, &sector]] {
            for companion in [None, Some(constraint("native", COMPANION, native("d2")))] {
                let (constraints, conflicts) = merge(
                    companion.into_iter().collect(),
                    vec![
                        constraint("typed", TYPED, earlier.clone()),
                        constraint("typed", OTHER_TYPED, later.clone()),
                    ],
                );
                assert_eq!(constraints, [constraint("typed", TYPED, sector.clone())]);
                assert_eq!(conflicts, TypedFrameConflicts::default());
            }
        }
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
                owners: &[owner(1.0)],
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
