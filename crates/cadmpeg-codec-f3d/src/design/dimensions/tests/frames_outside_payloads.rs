// SPDX-License-Identifier: Apache-2.0
//! Typed-reference frames that lie in no payload of a dimension companion.

use std::collections::{HashMap, HashSet};

use cadmpeg_f3d_native::records::dimensions::{
    DesignDimensionAnnotationFrame, DesignDimensionLocusGroup,
};
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use cadmpeg_ir::design::ids::{ParameterId, SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::design::stated_relation::SketchLocus;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::{FiniteReal, Length};

use super::frame_fixtures::{class_tag, placement, SKETCH_ENTITY, STREAM};
use super::{millimetre_parameter, EPS_DIMENSION_PROJECTION_LINEAR};
use crate::design::dimensions::outside_frames::add_relations;
use crate::design::dimensions::{frame_readings, DimensionConstraintInputs, TypedFrameConflicts};
use crate::design::sketches::{
    AngleSweep, OffsetParameter, SketchConstraint, SketchConstraintDefinition, SketchEntity,
    SketchGeometry, SketchOffsetPair,
};
use crate::design::test_support::{annotation_frame_of, parameter_owner_wire, AnnotationFrameSpec};
use crate::layout::sketch_item_dimension_frame_radial as radial;
use crate::record_ids::{neutral_parameter_id, neutral_sketch_id};
use crate::test_support::sketch_curve_identity;

const COMPANION: u32 = 2;

/// Diameter dimensions of one sketch and its circles.
struct Diameters {
    parameters: Vec<DesignParameter>,
    owners: Vec<DesignParameterOwner>,
    companions: Vec<DesignParameterCompanion>,
    circles: Vec<(u32, f64)>,
    /// The circles that lie in another sketch.
    elsewhere: Vec<u32>,
    groups: Vec<DesignDimensionLocusGroup>,
}

impl Diameters {
    /// Each dimension has a record index and a stored value in millimetres, and
    /// each circle a record index and a diameter in millimetres.
    fn new(dimensions: &[(u32, f64)], circles: &[(u32, f64)]) -> Self {
        let parameters = dimensions.iter().map(|&(record, value)| {
            let name = format!("d{record}");
            let kind = format!("Diameter Dimension-{record}");
            let expression = format!("{value} mm");
            let mut parameter =
                millimetre_parameter(record, &kind, &expression, &name, value / 10.0);
            parameter.id = format!("{STREAM}:design-parameter#{record}");
            parameter.record_index = record;
            parameter
        });
        let owners = dimensions.iter().map(|&(record, value)| {
            DesignParameterOwner::try_from(DesignParameterOwnerWire {
                evaluated_value: FiniteReal::new(value / 10.0).unwrap(),
                parameter_record_index: record,
                companion_record_index: record + COMPANION,
                ..parameter_owner_wire(STREAM, 10, record + 1)
            })
            .unwrap()
        });
        let companions = dimensions.iter().map(|&(record, _)| {
            DesignParameterCompanion::unbound(
                format!("{STREAM}:design-parameter-companion#{}", record + COMPANION),
                0,
                class_tag("408"),
                record + COMPANION,
                record + 1,
                std::num::NonZeroU64::new(1).unwrap(),
                42,
            )
        });
        Self {
            parameters: parameters.collect(),
            owners: owners.collect(),
            companions: companions.collect(),
            circles: circles.to_vec(),
            elsewhere: Vec::new(),
            groups: Vec::new(),
        }
    }

    /// The circles that each constraint of each dimension sizes, with the
    /// driving state of the constraint.
    fn project(&self, frames: &[DesignDimensionAnnotationFrame]) -> Vec<(u32, SizedCircles)> {
        self.project_with_conflicts(frames).0
    }

    fn project_with_conflicts(
        &self,
        frames: &[DesignDimensionAnnotationFrame],
    ) -> (Vec<(u32, SizedCircles)>, TypedFrameConflicts) {
        let (constraints, conflicts) = self.constraints(frames);
        let mut found = self
            .parameters
            .iter()
            .flat_map(|parameter| {
                let id = neutral_parameter_id(parameter);
                constraints.iter().filter_map(move |constraint| {
                    let (of, circles) = sized(&constraint.definition)?;
                    (*of == id).then_some((parameter.record_index, (circles, constraint.driving)))
                })
            })
            .collect::<Vec<_>>();
        found.sort_by_key(|(record, _)| *record);
        (found, conflicts)
    }

    fn constraints(
        &self,
        frames: &[DesignDimensionAnnotationFrame],
    ) -> (Vec<SketchConstraint>, TypedFrameConflicts) {
        self.with_inputs(frames, |inputs| {
            crate::design::dimensions::project_dimension_constraints(
                inputs,
                &[],
                &[],
                EPS_DIMENSION_PROJECTION_LINEAR,
            )
        })
    }

    fn with_inputs<T>(
        &self,
        frames: &[DesignDimensionAnnotationFrame],
        read: impl FnOnce(&DimensionConstraintInputs<'_>) -> T,
    ) -> T {
        let placement = placement();
        let sketch = neutral_sketch_id(&placement);
        let curves = self
            .circles
            .iter()
            .map(|&(record, _)| {
                let id = format!("{STREAM}:sketch-curve#{record}");
                let owner = if self.elsewhere.contains(&record) {
                    SKETCH_ENTITY + 1
                } else {
                    SKETCH_ENTITY
                };
                sketch_curve_identity(id, record, owner, "262", u64::from(record), 0)
            })
            .collect::<Vec<_>>();
        let entities = curves
            .iter()
            .zip(&self.circles)
            .map(|(curve, &(record, diameter))| {
                let center = Point2::new(20.0 * f64::from(record), 0.0);
                let radius = Length::new(diameter / 2.0).unwrap();
                let sketch = if self.elsewhere.contains(&record) {
                    SketchId::mint("synthetic:test:sketch#elsewhere").unwrap()
                } else {
                    sketch.clone()
                };
                SketchEntity::new(
                    circle(record),
                    sketch,
                    SketchGeometry::circle(center, radius).unwrap(),
                )
                .with_native_ref(Some(curve.id.clone()))
            })
            .collect::<Vec<_>>();
        read(&DimensionConstraintInputs {
            placements: std::slice::from_ref(&placement),
            parameters: &self.parameters,
            owners: &self.owners,
            pairs: &[],
            groups: &self.groups,
            annotation_frames: frames,
            null_pairs: &[],
            companions: &self.companions,
            recipe_records: &[],
            points: &[],
            curves: &curves,
            entities: &entities,
        })
    }
}

type SizedCircles = (Vec<SketchEntityId>, Option<bool>);

fn circle(record: u32) -> SketchEntityId {
    SketchEntityId::mint(format!("synthetic:test:id#circle-{record}")).unwrap()
}

fn sizes(circles: &[u32], driving: Option<bool>) -> SizedCircles {
    (circles.iter().copied().map(circle).collect(), driving)
}

fn sized(definition: &SketchConstraintDefinition) -> Option<(&ParameterId, Vec<SketchEntityId>)> {
    match definition {
        SketchConstraintDefinition::Diameter { entity, parameter } => {
            Some((parameter, vec![entity.clone()]))
        }
        SketchConstraintDefinition::RepeatedDiameter {
            entities,
            parameter,
        } => Some((parameter, entities.clone())),
        _ => None,
    }
}

/// The annotation bytes of a radial frame with a stored radius in centimetres.
fn annotation(style: u8, radius: f64) -> Vec<u8> {
    let mut bytes = vec![0; radial::LEN];
    bytes[radial::RADIUS..].copy_from_slice(&radius.to_le_bytes());
    bytes.push(style);
    bytes.extend([0; 16]);
    bytes.extend([1, 0]);
    bytes
}

/// A typed frame of the dimension `record` that names `member`. `held` puts it
/// in the payload of a dimension companion.
fn frame(record: u32, member: u32, held: bool, bytes: Vec<u8>) -> DesignDimensionAnnotationFrame {
    let mut frame = annotation_frame_of(
        &AnnotationFrameSpec {
            stream: STREAM,
            typed: true,
            container: record + COMPANION,
            governed_companion: record + COMPANION,
            governing_owner: record + 1,
            sketch: SKETCH_ENTITY,
            member,
        },
        &[member],
        bytes,
    );
    frame.id = format!("{STREAM}:design-dimension-annotation-frame#{record}");
    if !held {
        frame.companion_record_index = None;
    }
    frame
}

#[test]
fn a_frame_outside_the_payloads_takes_no_own_circle_from_another_dimension() {
    let sketch = Diameters::new(
        &[(20, 5.0), (30, 5.0), (40, 3.0)],
        &[(101, 5.0), (102, 5.0), (107, 5.0), (105, 3.0), (106, 3.0)],
    );
    let own = [
        frame(20, 101, true, annotation(0, 0.25)),
        frame(30, 102, true, annotation(0, 0.25)),
    ];
    let unread = sketch.project(&own);
    let settled = [(20, sizes(&[101], None)), (30, sizes(&[102], None))];
    assert_eq!(unread[..2], settled);
    assert_eq!(unread[2], (40, sizes(&[105, 106], None)));
    for member in [101, 107] {
        let mut frames = own.to_vec();
        frames.push(frame(40, member, false, annotation(1, 0.25)));
        let read = sketch.project(&frames);
        assert_eq!(read, unread, "{member}");
    }
}

/// The repeated diameter of the companion, whose circles are found by size.
const SIZED: &str = "f3d:model:sketch-constraint#dimension:11:7:f3d%3AA2017:companion-payload";

#[test]
fn a_frame_outside_the_payloads_leaves_a_repeated_diameter_as_it_is() {
    let sketch = Diameters::new(&[(20, 5.0)], &[(101, 5.0), (102, 5.0), (103, 8.0)]);
    // The circle `103` does not have the size, so its frame states no relation.
    for (style, member, held, driving, reported) in [
        (1, 102, false, None, true),
        (0, 102, false, None, true),
        (1, 102, true, Some(false), true),
        (1, 103, false, None, false),
    ] {
        let frame = frame(20, member, held, annotation(style, 0.25));
        let (read, conflicts) = sketch.project_with_conflicts(std::slice::from_ref(&frame));
        let expected = [(20, sizes(&[101, 102], driving))];
        assert_eq!(read, expected, "{style} {member} {held}");
        let expected = TypedFrameConflicts {
            kept: reported.then_some(frame.id).into_iter().collect(),
            found_by_size: [SIZED.to_owned()].into(),
            ..TypedFrameConflicts::default()
        };
        assert_eq!(conflicts, expected, "{style} {member} {held}");
    }
}

#[test]
fn a_frame_outside_the_payloads_reports_a_value_that_the_kept_relation_does_not_measure() {
    let sketch = Diameters::new(&[(20, 5.0)], &[(101, 5.0), (103, 8.0)]);
    // The circle `103` has neither measured value, so its frame states no relation.
    for (style, radius, reported) in [(1, 0.3, true), (1, 0.25, false), (0, 0.3, false)] {
        let frame = frame(20, 103, false, annotation(style, radius));
        let (read, conflicts) = sketch.project_with_conflicts(std::slice::from_ref(&frame));
        assert_eq!(read.len(), 1);
        assert_eq!(read[0].1 .0, [circle(101)], "{style} {radius}");
        let expected = TypedFrameConflicts {
            other_values: reported.then_some(frame.id).into_iter().collect(),
            found_by_size: [SIZED.to_owned()].into(),
            ..TypedFrameConflicts::default()
        };
        assert_eq!(conflicts, expected, "{style} {radius}");
    }
}

#[test]
fn a_frame_outside_the_payloads_gives_no_relation_to_a_circle_of_another_sketch() {
    let mut sketch = Diameters::new(&[(20, 5.0)], &[(101, 5.0)]);
    let frame = frame(20, 101, false, annotation(0, 0.25));
    let read = sketch.project(std::slice::from_ref(&frame));
    assert_eq!(read, [(20, sizes(&[101], None))]);
    sketch.elsewhere.push(101);
    let unread = sketch.constraints(&[]);
    assert_eq!(sketch.constraints(&[frame]), unread);
}

#[test]
fn a_frame_outside_the_payloads_leaves_the_repeated_diameter_of_a_locus_group() {
    let mut sketch = Diameters::new(&[(20, 5.0), (30, 5.0)], &[(101, 5.0), (102, 5.0)]);
    let group = locus_group(20, [101, 102]);
    let id = group.id.clone();
    sketch.groups.push(group);
    let (unread, _) = sketch.constraints(&[]);
    assert!(unread.iter().any(|constraint| {
        constraint.native_ref.as_ref() == Some(&id)
            && matches!(
                constraint.definition,
                SketchConstraintDefinition::RepeatedDiameter { .. }
            )
    }));
    let frames = [
        frame(20, 101, false, annotation(0, 0.25)),
        frame(30, 102, false, annotation(0, 0.25)),
    ];
    let (read, conflicts) = sketch.constraints(&frames);
    assert_eq!(read, unread);
    assert_eq!(conflicts.kept, frames.map(|frame| frame.id));
}

#[test]
fn two_frames_outside_the_payloads_that_state_one_parameter_give_no_relation() {
    let mut sketch = Diameters::new(&[(20, 5.0), (30, 5.0)], &[(101, 5.0), (102, 5.0)]);
    sketch.companions.clear();
    sketch.owners[1] = DesignParameterOwner::try_from(DesignParameterOwnerWire {
        evaluated_value: FiniteReal::new(0.5).unwrap(),
        parameter_record_index: 20,
        companion_record_index: 19,
        ..parameter_owner_wire(STREAM, 10, 18)
    })
    .unwrap();
    let mut other = annotation_frame_of(
        &AnnotationFrameSpec {
            stream: STREAM,
            typed: true,
            container: 19,
            governed_companion: 19,
            governing_owner: 18,
            sketch: SKETCH_ENTITY,
            member: 102,
        },
        &[102],
        annotation(0, 0.25),
    );
    other.companion_record_index = None;
    let frames = [frame(20, 101, false, annotation(0, 0.25)), other];
    assert_eq!(sketch.project(&frames[..1]), [(20, sizes(&[101], None))]);
    assert_eq!(sketch.project(&frames), []);
}

#[test]
fn a_frame_outside_the_payloads_completes_no_group_of_own_circles() {
    let sketch = Diameters::new(&[(20, 5.0), (30, 5.0)], &[(101, 5.0), (102, 5.0)]);
    let repeated = sizes(&[101, 102], None);
    let repeated = [(20, repeated.clone()), (30, repeated)];
    for style in [0, 1] {
        let frames = [
            frame(20, 101, true, annotation(0, 0.25)),
            frame(30, 102, false, annotation(style, 0.25)),
        ];
        let (read, conflicts) = sketch.project_with_conflicts(&frames);
        assert_eq!(read, repeated, "{style}");
        assert_eq!(conflicts.kept, frames.map(|frame| frame.id), "{style}");
    }
}

#[test]
fn a_driven_frame_outside_the_payloads_states_its_measured_value() {
    let sketch = Diameters::new(&[(20, 5.0)], &[]);
    let parameters = [((STREAM, 20), &sketch.parameters[0])]
        .into_iter()
        .collect::<cadmpeg_f3d_native::history_records::fast_map::FastMap<_, _>>();
    for (held, radius, expected) in [
        (false, 0.3, Some((true, Some(6.0)))),
        (false, f64::NAN, None),
        (true, f64::NAN, Some((true, None))),
    ] {
        let frames = [frame(20, 101, held, annotation(1, radius))];
        let readings = frame_readings(&[], &frames, &sketch.owners, &parameters);
        let found = readings
            .get(&(STREAM, 20))
            .map(|reading| (reading.driven, reading.measured));
        assert_eq!(found, expected, "{held} {radius}");
    }
}

/// DR-1285: a frame outside the payloads states no relation of a spatial sketch.
#[test]
fn a_frame_outside_the_payloads_leaves_a_dimension_of_a_spatial_sketch() {
    let document = Diameters::new(&[(20, 5.0)], &[(101, 5.0)]);
    let frame = frame(20, 101, false, annotation(1, 0.25));
    let parameter = neutral_parameter_id(&document.parameters[0]);
    let own = neutral_sketch_id(&placement());
    let other = SketchId::mint("synthetic:test:sketch#other").unwrap();
    let constraint = |sketch: &SketchId, native_ref: &str, definition, driving| SketchConstraint {
        id: SketchConstraintId::mint(format!("synthetic:test:constraint#{native_ref}")).unwrap(),
        sketch: sketch.clone(),
        definition,
        driving,
        native_ref: Some(native_ref.to_owned()),
    };
    let native = SketchConstraintDefinition::Native {
        native_kind: cadmpeg_core::nonblank_literal!("Diameter Dimension"),
        native_state: None,
        native_properties: std::collections::BTreeMap::new(),
        entities: Vec::new(),
        parameter: Some(parameter.clone()),
        operands: Vec::new(),
    };
    let diameter = |record| SketchConstraintDefinition::Diameter {
        entity: circle(record),
        parameter: parameter.clone(),
    };
    let stated = SketchConstraint {
        native_ref: Some(frame.id.clone()),
        ..constraint(&own, "typed", diameter(101), Some(false))
    };
    let add = |settled: &[SketchConstraint], spatial: HashSet<SketchId>| {
        document.with_inputs(std::slice::from_ref(&frame), |inputs| {
            add_relations(
                inputs,
                (settled.to_vec(), TypedFrameConflicts::default()),
                vec![stated.clone()],
                &spatial,
                EPS_DIMENSION_PROJECTION_LINEAR,
            )
        })
    };
    for sketch in [&own, &other] {
        for (definition, reported) in [
            (native.clone(), true),
            (diameter(101), false),
            (diameter(102), true),
        ] {
            let settled = constraint(sketch, "companion", definition, None);
            let (constraints, conflicts) = add(
                std::slice::from_ref(&settled),
                HashSet::from([sketch.clone()]),
            );
            assert_eq!(constraints, [settled]);
            assert_eq!(!conflicts.kept.is_empty(), reported);
        }
    }
    let settled = constraint(&own, "companion", native, None);
    for settled in [&[settled][..], &[]] {
        assert_eq!(add(settled, HashSet::new()).0, [stated.clone()]);
    }
    let (constraints, conflicts) = add(&[], HashSet::from([own.clone()]));
    assert!(constraints.is_empty());
    assert_eq!(conflicts, TypedFrameConflicts::default());
}

#[test]
fn each_other_record_of_a_dimension_states_its_companion() {
    let mut annotation = frame(20, 101, true, annotation(0, 0.25));
    annotation.governing_companion_record_index = 22;
    let mut presentation = super::presentation_frame(
        format!("{STREAM}:design-dimension-presentation-frame#60"),
        [40, 41],
    );
    presentation.governing_companion_record_index = 32;
    let mut pair = super::linear::exact_pair().pair;
    pair.governing_companion_record_index = 42;
    let mut null_pair = pair.clone();
    null_pair.governing_companion_record_index = 52;
    let stream = cadmpeg_f3d_native::ids::native_stream(&pair.id).unwrap();
    assert_eq!(stream, STREAM);
    let stated = crate::design::decode::dimension_frames::typed::companions_of_other_records(
        std::slice::from_ref(&annotation),
        std::slice::from_ref(&presentation),
        [
            std::slice::from_ref(&pair),
            std::slice::from_ref(&null_pair),
        ],
    );
    assert_eq!(stated, [22, 32, 42, 52].map(|of| (STREAM, of)).into());
}

/// A locus group in the payload of the companion of the dimension `record`.
fn locus_group(record: u32, circles: [u32; 2]) -> DesignDimensionLocusGroup {
    let mut group = super::linear::exact_pair().group;
    group.id = format!("{STREAM}:design-dimension-locus-group#60");
    group.companion_record_index = record + COMPANION;
    group.owner_reference = SKETCH_ENTITY;
    group.state = 0x20;
    let locus = group.loci[0].clone();
    group.loci = circles
        .map(|record| {
            let mut locus = locus.clone();
            locus.geometry_record_index = record;
            locus.returned.value = record;
            locus
        })
        .to_vec();
    group
}

/// The dimensions of a document stay when it stores one more frame outside the
/// payloads; only a native constraint that no locus group states can yield.
#[test]
fn a_frame_outside_the_payloads_keeps_each_dimension_of_the_document() {
    let equal = [(101, 5.0), (102, 5.0), (103, 8.0)];
    let two = [(20, 5.0), (30, 5.0)];
    let held = |record, member| frame(record, member, true, annotation(0, 0.25));
    let documents = [
        (Diameters::new(&two[..1], &equal[..1]), vec![]),
        (Diameters::new(&two[..1], &equal), vec![]),
        (Diameters::new(&two[..1], &equal[2..]), vec![]),
        (Diameters::new(&two, &equal), vec![]),
        (Diameters::new(&two, &equal), vec![held(20, 101)]),
        (
            Diameters::new(&two, &equal),
            vec![held(20, 101), held(30, 102)],
        ),
        (
            Diameters::new(&[(20, 5.0), (30, 8.0)], &equal),
            vec![held(20, 102)],
        ),
    ];
    let mut read = 0;
    for (document, held) in documents {
        for group in [None, Some([101, 102]), Some([101, 103])] {
            for elsewhere in [None, Some(101), Some(103)] {
                let mut document = Diameters {
                    parameters: document.parameters.clone(),
                    owners: document.owners.clone(),
                    companions: document.companions.clone(),
                    circles: document.circles.clone(),
                    elsewhere: elsewhere.into_iter().collect(),
                    groups: Vec::new(),
                };
                document
                    .groups
                    .extend(group.map(|circles| locus_group(20, circles)));
                read += keeps_each_dimension(&document, &held);
            }
        }
    }
    assert!(read > 0);
}

/// Checks `document` with each frame outside the payloads that names one of its
/// circles. Returns how many of these frames gave a relation.
fn keeps_each_dimension(document: &Diameters, held: &[DesignDimensionAnnotationFrame]) -> usize {
    let own = neutral_sketch_id(&placement());
    let (settled, _) = document.constraints(held);
    let mut read = 0;
    for parameter in &document.parameters {
        let record = parameter.record_index;
        if held
            .iter()
            .any(|frame| frame.governing_companion_record_index == record + COMPANION)
        {
            continue;
        }
        for &(member, _) in &document.circles {
            for (style, radius) in [(0, 0.25), (1, 0.25), (1, 0.4), (0, f64::NAN)] {
                let extra = frame(record, member, false, annotation(style, radius));
                let frames = [held, std::slice::from_ref(&extra)].concat();
                let (found, conflicts) = document.constraints(&frames);
                for constraint in &settled {
                    let is_kept = found.iter().any(|other| {
                        let driving = constraint.driving.or(other.driving);
                        *other
                            == SketchConstraint {
                                driving,
                                ..constraint.clone()
                            }
                    });
                    let is_of_group = document
                        .groups
                        .iter()
                        .any(|group| constraint.native_ref.as_ref() == Some(&group.id));
                    let yields = !is_of_group
                        && matches!(
                            constraint.definition,
                            SketchConstraintDefinition::Native { .. }
                        );
                    assert!(is_kept || yields, "{extra:#?} {constraint:#?} {found:#?}");
                }
                for constraint in &found {
                    if constraint.native_ref.as_ref() != Some(&extra.id) {
                        assert!(settled.iter().any(|other| other.id == constraint.id));
                        continue;
                    }
                    read += 1;
                    assert!(!document.elsewhere.contains(&member), "{extra:#?}");
                    assert_eq!(constraint.sketch, own);
                    assert!(!conflicts.kept.contains(&extra.id));
                }
            }
        }
    }
    read
}

#[test]
fn a_distance_with_its_members_in_either_order_is_one_relation() {
    let document = Diameters::new(&[(20, 5.0)], &[(101, 5.0)]);
    let frame = frame(20, 101, false, annotation(0, 0.25));
    let parameter = neutral_parameter_id(&document.parameters[0]);
    let constraint = |id: &str, native_ref: &str, definition| SketchConstraint {
        id: SketchConstraintId::mint(format!("synthetic:test:constraint#{id}")).unwrap(),
        sketch: neutral_sketch_id(&placement()),
        definition,
        driving: None,
        native_ref: Some(native_ref.to_owned()),
    };
    let is_reported = |settled: SketchConstraintDefinition, stated| {
        let settled = constraint("settled", "companion", settled);
        let (constraints, conflicts) =
            document.with_inputs(std::slice::from_ref(&frame), |inputs| {
                add_relations(
                    inputs,
                    (vec![settled.clone()], TypedFrameConflicts::default()),
                    vec![constraint("stated", &frame.id, stated)],
                    &HashSet::new(),
                    EPS_DIMENSION_PROJECTION_LINEAR,
                )
            });
        assert_eq!(constraints, [settled]);
        !conflicts.kept.is_empty()
    };
    let distances: [fn([u32; 2], ParameterId) -> SketchConstraintDefinition; 4] = [
        |members, parameter| SketchConstraintDefinition::Distance {
            entities: members.map(circle).to_vec(),
            parameter,
        },
        |[first, second], parameter| SketchConstraintDefinition::DistanceLoci {
            first: SketchLocus::Center(circle(first)),
            second: SketchLocus::Center(circle(second)),
            parameter,
        },
        |[first, second], parameter| SketchConstraintDefinition::HorizontalDistance {
            first: SketchLocus::Center(circle(first)),
            second: SketchLocus::Center(circle(second)),
            parameter,
        },
        |[first, second], parameter| SketchConstraintDefinition::VerticalDistance {
            first: SketchLocus::Center(circle(first)),
            second: SketchLocus::Center(circle(second)),
            parameter,
        },
    ];
    for (kind, distance) in distances.iter().enumerate() {
        for (members, reported) in [
            ([101, 102], false),
            ([102, 101], false),
            ([101, 103], true),
            ([103, 101], true),
        ] {
            assert_eq!(
                is_reported(
                    distance([101, 102], parameter.clone()),
                    distance(members, parameter.clone())
                ),
                reported,
                "{kind} {members:?}"
            );
        }
    }
    assert!(is_reported(
        distances[2]([101, 102], parameter.clone()),
        distances[3]([102, 101], parameter)
    ));
}

/// DR-1285: the relations of one distance that a frame and the document state in
/// two forms, and relations that differ.
#[test]
fn a_frame_outside_the_payloads_reports_only_a_relation_that_differs() {
    let document = Diameters::new(&[(20, 5.0)], &[(101, 5.0)]);
    let of_other_value = frame(20, 101, false, annotation(1, 0.3));
    let frame = frame(20, 101, false, annotation(0, 0.25));
    let parameter = neutral_parameter_id(&document.parameters[0]);
    let own = neutral_sketch_id(&placement());
    let id = |name: &str| SketchEntityId::mint(format!("synthetic:test:id#{name}")).unwrap();
    let entity = |name: &str, geometry: Option<SketchGeometry>| {
        SketchEntity::new(id(name), own.clone(), geometry.unwrap())
    };
    let at = |u, v| SketchGeometry::point(Point2::new(u, v));
    let line = |start: [f64; 2], end: [f64; 2]| {
        SketchGeometry::line(Point2::new(start[0], start[1]), Point2::new(end[0], end[1]))
    };
    let entities = [
        entity("line", line([0.0, 0.0], [3.0, 4.0])),
        entity("beside", line([10.0, 0.0], [13.0, 4.0])),
        entity("third", line([20.0, 0.0], [23.0, 4.0])),
        entity("start", at(0.0, 0.0)),
        entity("twin", at(0.0, 0.0)),
        entity("end", at(3.0, 4.0)),
        entity("other", at(5.0, 0.0)),
    ];
    let point = |name: &str| SketchLocus::Entity(id(name));
    let between = |[first, second]: [&str; 2]| SketchConstraintDefinition::DistanceLoci {
        first: point(first),
        second: point(second),
        parameter: parameter.clone(),
    };
    let distance = |members: [&str; 2]| SketchConstraintDefinition::Distance {
        entities: members.map(id).to_vec(),
        parameter: parameter.clone(),
    };
    let offset = |pairs: &[[&str; 2]]| SketchConstraintDefinition::Offset {
        pairs: pairs
            .iter()
            .map(|[source, result]| SketchOffsetPair {
                source: id(source),
                result: id(result),
                source_reversed: false,
            })
            .collect(),
        distance: Length::new(8.0).unwrap(),
        parameter: Some(OffsetParameter {
            id: parameter.clone(),
            negated: false,
        }),
    };
    let angle = |first: &str, second: &str, sweep| SketchConstraintDefinition::Angle {
        first: id(first),
        second: id(second),
        sweep,
        parameter: parameter.clone(),
    };
    let sector = Some(AngleSweep {
        second_reversed: false,
        clockwise: false,
    });
    let length = SketchConstraintDefinition::DistanceLoci {
        first: SketchLocus::Start(id("line")),
        second: SketchLocus::End(id("line")),
        parameter: parameter.clone(),
    };
    let horizontal = |[first, second]: [&str; 2]| SketchConstraintDefinition::HorizontalDistance {
        first: point(first),
        second: point(second),
        parameter: parameter.clone(),
    };
    let vertical = |[first, second]: [&str; 2]| SketchConstraintDefinition::VerticalDistance {
        first: point(first),
        second: point(second),
        parameter: parameter.clone(),
    };
    let group = offset(&[["line", "beside"], ["beside", "third"]]);
    let open = angle("line", "beside", None);
    let add = |frame: &DesignDimensionAnnotationFrame, sketch: &SketchId, settled, stated| {
        let constraint =
            |id: &str, sketch: &SketchId, native_ref: &str, definition| SketchConstraint {
                id: SketchConstraintId::mint(format!("synthetic:test:constraint#{id}")).unwrap(),
                sketch: sketch.clone(),
                definition,
                driving: None,
                native_ref: Some(native_ref.to_owned()),
            };
        let settled = constraint("settled", sketch, "companion", settled);
        let (constraints, found) = document.with_inputs(std::slice::from_ref(frame), |inputs| {
            add_relations(
                &DimensionConstraintInputs {
                    entities: &entities,
                    ..*inputs
                },
                (vec![settled.clone()], TypedFrameConflicts::default()),
                vec![constraint("stated", &own, &frame.id, stated)],
                &HashSet::new(),
                EPS_DIMENSION_PROJECTION_LINEAR,
            )
        });
        assert_eq!(constraints, [settled]);
        found
    };
    let conflicts = |kept: bool, sector: bool| TypedFrameConflicts {
        kept: kept.then(|| frame.id.clone()).into_iter().collect(),
        unused_sectors: sector.then(|| frame.id.clone()).into_iter().collect(),
        ..TypedFrameConflicts::default()
    };
    for (settled, stated, expected) in [
        (&length, between(["start", "end"]), conflicts(false, false)),
        (&length, between(["end", "start"]), conflicts(false, false)),
        (&length, between(["start", "other"]), conflicts(true, false)),
        (&length, between(["other", "end"]), conflicts(true, false)),
        (
            &length,
            horizontal(["start", "end"]),
            conflicts(true, false),
        ),
        (
            &horizontal(["start", "other"]),
            horizontal(["other", "twin"]),
            conflicts(false, false),
        ),
        (
            &vertical(["start", "end"]),
            vertical(["end", "twin"]),
            conflicts(false, false),
        ),
        (
            &vertical(["start", "end"]),
            horizontal(["end", "twin"]),
            conflicts(true, false),
        ),
        (
            &between(["start", "other"]),
            between(["other", "twin"]),
            conflicts(false, false),
        ),
        (
            &distance(["start", "beside"]),
            distance(["beside", "twin"]),
            conflicts(false, false),
        ),
        (
            &distance(["start", "beside"]),
            distance(["beside", "end"]),
            conflicts(true, false),
        ),
        (
            &group,
            distance(["beside", "line"]),
            conflicts(false, false),
        ),
        (
            &group,
            offset(&[["beside", "third"]]),
            conflicts(false, false),
        ),
        (&group, distance(["line", "third"]), conflicts(true, false)),
        (
            &offset(&[["line", "beside"]]),
            group.clone(),
            conflicts(true, false),
        ),
        (
            &open,
            angle("line", "beside", sector),
            conflicts(false, true),
        ),
        (
            &open,
            angle("beside", "line", sector),
            conflicts(false, true),
        ),
        (&open, open.clone(), conflicts(false, false)),
        (
            &open,
            angle("line", "third", sector),
            conflicts(true, false),
        ),
    ] {
        let found = add(&frame, &own, settled.clone(), stated.clone());
        assert_eq!(found, expected, "{settled:?} {stated:?}");
        let has_loss = found != TypedFrameConflicts::default();
        let expected = TypedFrameConflicts {
            other_values: (!has_loss).then(|| frame.id.clone()).into_iter().collect(),
            ..expected
        };
        let found = add(&of_other_value, &own, settled.clone(), stated.clone());
        assert_eq!(found, expected, "{settled:?} {stated:?}");
    }
    let elsewhere = SketchId::mint("synthetic:test:sketch#elsewhere").unwrap();
    let stated = between(["start", "end"]);
    let found = add(&frame, &elsewhere, length, stated);
    assert_eq!(found, conflicts(true, false));
}
