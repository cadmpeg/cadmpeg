// SPDX-License-Identifier: Apache-2.0
//! Typed-reference frames that lie in no payload of a dimension companion.

use std::collections::{HashMap, HashSet};

use cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame;
use cadmpeg_f3d_native::records::parameters::{
    DesignParameter, DesignParameterCompanion, DesignParameterOwner, DesignParameterOwnerWire,
};
use cadmpeg_ir::design::ids::{ParameterId, SketchConstraintId, SketchEntityId, SketchId};
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::Length;

use super::frame_fixtures::{class_tag, placement, SKETCH_ENTITY, STREAM};
use super::{millimetre_parameter, EPS_DIMENSION_PROJECTION_LINEAR};
use crate::design::dimensions::{
    add_frames_outside_payloads, frame_readings, merge_typed_frame_constraints,
    DimensionConstraintInputs, MeasuredMembers, TypedFrameConflicts, TypedFrames,
};
use crate::design::sketches::{
    AngleSweep, SketchConstraint, SketchConstraintDefinition, SketchEntity, SketchGeometry,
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
                evaluated_value: value / 10.0,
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
        let placement = placement();
        let sketch = neutral_sketch_id(&placement);
        let curves = self
            .circles
            .iter()
            .map(|&(record, _)| {
                let id = format!("{STREAM}:sketch-curve#{record}");
                sketch_curve_identity(id, record, SKETCH_ENTITY, "262", u64::from(record), 0)
            })
            .collect::<Vec<_>>();
        let entities = curves
            .iter()
            .zip(&self.circles)
            .map(|(curve, &(record, diameter))| {
                let center = Point2::new(20.0 * f64::from(record), 0.0);
                let radius = Length::new(diameter / 2.0).unwrap();
                SketchEntity::new(
                    circle(record),
                    sketch.clone(),
                    SketchGeometry::circle(center, radius).unwrap(),
                )
                .with_native_ref(Some(curve.id.clone()))
            })
            .collect::<Vec<_>>();
        let (constraints, conflicts) = crate::design::dimensions::project_dimension_constraints(
            &DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: &self.parameters,
                owners: &self.owners,
                pairs: &[],
                groups: &[],
                annotation_frames: frames,
                null_pairs: &[],
                companions: &self.companions,
                recipe_records: &[],
                points: &[],
                curves: &curves,
                entities: &entities,
            },
            &[],
            &[],
            EPS_DIMENSION_PROJECTION_LINEAR,
        );
        let mut found = self
            .parameters
            .iter()
            .flat_map(|parameter| {
                let id = neutral_parameter_id(parameter);
                constraints.iter().filter_map(move |constraint| {
                    let (of, circles) = sized(&constraint.definition)?;
                    (*of == id).then(|| (parameter.record_index, (circles, constraint.driving)))
                })
            })
            .collect::<Vec<_>>();
        found.sort_by_key(|(record, _)| *record);
        (found, conflicts)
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
        assert_eq!(read[..2], settled, "{member}");
        assert_eq!(read[2..], [(40, sizes(&[member], Some(false)))], "{member}");
    }
}

#[test]
fn a_driven_dimension_outside_the_payloads_measures_the_circle_of_its_frame() {
    let sketch = Diameters::new(&[(20, 5.0)], &[(101, 5.0), (102, 5.0), (103, 8.0)]);
    // The circle `103` does not have the size, so its frame states no relation.
    for (style, member, held, expected) in [
        (1, 102, false, sizes(&[102], Some(false))),
        (0, 102, false, sizes(&[101, 102], None)),
        (1, 102, true, sizes(&[101, 102], Some(false))),
        (1, 103, false, sizes(&[101, 102], None)),
    ] {
        let frame = frame(20, member, held, annotation(style, 0.25));
        let (read, conflicts) = sketch.project_with_conflicts(std::slice::from_ref(&frame));
        let settles = expected == sizes(&[102], Some(false));
        assert_eq!(read, [(20, expected)], "{style} {member} {held}");
        let replaced = conflicts
            .replaced
            .iter()
            .map(|replaced| (replaced.frame.as_str(), replaced.measures[0].members))
            .collect::<Vec<_>>();
        let circles = (frame.id.as_str(), MeasuredMembers::Circles(2));
        assert_eq!(replaced, settles.then_some(circles).as_slice());
    }
}

#[test]
fn a_driven_dimension_outside_the_payloads_completes_no_group_of_own_circles() {
    let sketch = Diameters::new(&[(20, 5.0), (30, 5.0)], &[(101, 5.0), (102, 5.0)]);
    let read = sketch.project(&[
        frame(20, 101, true, annotation(0, 0.25)),
        frame(30, 102, false, annotation(1, 0.25)),
    ]);
    let expected = [
        (20, sizes(&[101, 102], None)),
        (30, sizes(&[102], Some(false))),
    ];
    assert_eq!(read, expected);
}

#[test]
fn a_frame_outside_the_payloads_completes_a_group_of_own_circles() {
    let sketch = Diameters::new(&[(20, 5.0), (30, 5.0)], &[(101, 5.0), (102, 5.0)]);
    let first = frame(20, 101, true, annotation(0, 0.25));
    let repeated = sizes(&[101, 102], None);
    assert_eq!(
        sketch.project(std::slice::from_ref(&first)),
        [(20, repeated.clone()), (30, repeated)]
    );
    let second = frame(30, 102, false, annotation(0, 0.25));
    assert_eq!(
        sketch.project(&[first, second]),
        [(20, sizes(&[101], None)), (30, sizes(&[102], None))]
    );
}

#[test]
fn a_driven_frame_outside_the_payloads_states_its_measured_value() {
    let sketch = Diameters::new(&[(20, 5.0)], &[]);
    let parameters = HashMap::from([((STREAM, 20), &sketch.parameters[0])]);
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

/// DR-1285: the decoder states no planar dimension of a sketch that also gives
/// a spatial sketch.
#[test]
fn a_frame_outside_the_payloads_leaves_a_dimension_of_a_spatial_sketch() {
    let frame = format!("{STREAM}:design-dimension-annotation-frame#20");
    let parameter = ParameterId::mint("synthetic:test:parameter#d20").unwrap();
    let constraint = |sketch: &str, native_ref: &str, definition, driving| SketchConstraint {
        id: SketchConstraintId::mint(format!("synthetic:test:constraint#{sketch}")).unwrap(),
        sketch: SketchId::mint(format!("synthetic:test:sketch#{sketch}")).unwrap(),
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
    let spatial = HashSet::from([SketchId::mint("synthetic:test:sketch#spatial").unwrap()]);
    let typed = TypedFrames {
        ids: HashSet::from([frame.as_str()]),
        outside: HashSet::from([frame.as_str()]),
        ..TypedFrames::default()
    };
    let add = |settled: &SketchConstraint, stated: &SketchConstraint| {
        let driven = SketchConstraint {
            driving: Some(false),
            ..settled.clone()
        };
        add_frames_outside_payloads(
            (vec![settled.clone()], TypedFrameConflicts::default()),
            vec![driven, stated.clone()],
            &typed,
            &spatial,
        )
    };
    let stated_in = |sketch| constraint(sketch, &frame, diameter(101), Some(false));

    for named in ["spatial", "planar"] {
        for (definition, reported) in [
            (native.clone(), false),
            (diameter(101), false),
            (diameter(102), true),
        ] {
            let settled = constraint("spatial", "companion", definition, None);
            let (constraints, conflicts) = add(&settled, &stated_in(named));
            assert_eq!(constraints, [settled], "{named}");
            assert_eq!(!conflicts.kept.is_empty(), reported, "{named}");
        }
    }
    let settled = constraint("planar", "companion", native.clone(), None);
    let (constraints, _) = add(&settled, &stated_in("spatial"));
    assert_eq!(constraints[0].definition, native);
    let stated = stated_in("planar");
    assert_eq!(add(&settled, &stated).0, [stated]);
}

fn constraint(native_ref: &str, definition: SketchConstraintDefinition) -> SketchConstraint {
    let id = native_ref.rsplit('#').next().unwrap();
    SketchConstraint {
        id: SketchConstraintId::mint(format!("synthetic:test:constraint#{id}")).unwrap(),
        sketch: SketchId::mint("synthetic:test:sketch#planar").unwrap(),
        definition,
        driving: None,
        native_ref: Some(native_ref.to_owned()),
    }
}

#[test]
fn a_frame_outside_the_payloads_reports_no_conflict_of_the_other_frames() {
    let frames = [1, 2, 3].map(|id| format!("{STREAM}:design-dimension-annotation-frame#{id}"));
    let angle = |frame: &str, clockwise| {
        let definition = SketchConstraintDefinition::Angle {
            first: circle(1),
            second: circle(2),
            sweep: Some(AngleSweep {
                second_reversed: false,
                clockwise,
            }),
            parameter: ParameterId::mint("synthetic:test:parameter#angle").unwrap(),
        };
        SketchConstraint {
            id: SketchConstraintId::mint("synthetic:test:constraint#angle").unwrap(),
            ..constraint(frame, definition)
        }
    };
    let held = [angle(&frames[0], false), angle(&frames[1], true)];
    let diameter = SketchConstraintDefinition::Diameter {
        entity: circle(101),
        parameter: ParameterId::mint("synthetic:test:parameter#d20").unwrap(),
    };
    let outside = constraint(&frames[2], diameter);
    let typed = |outside| TypedFrames {
        ids: frames.iter().map(String::as_str).collect(),
        outside,
        ..TypedFrames::default()
    };
    let no_sketch = HashSet::new();
    let settled = merge_typed_frame_constraints(
        Vec::new(),
        held.to_vec(),
        &typed(HashSet::new()),
        &no_sketch,
    );
    assert_eq!(settled.0.len(), 1);
    assert_eq!(settled.1, TypedFrameConflicts::default());
    let mut expected = settled.0.clone();
    expected.push(outside.clone());
    let read = [held.as_slice(), &[outside]].concat();
    let typed = typed(HashSet::from([frames[2].as_str()]));
    let (constraints, conflicts) = add_frames_outside_payloads(settled, read, &typed, &no_sketch);
    assert_eq!(constraints, expected);
    assert_eq!(conflicts, TypedFrameConflicts::default());
}

#[test]
fn a_frame_outside_the_payloads_leaves_the_native_constraint_of_a_locus_group() {
    let frame = format!("{STREAM}:design-dimension-annotation-frame#1");
    let group = format!("{STREAM}:design-dimension-locus-group#2");
    let companion = format!("{STREAM}:design-parameter-companion#3");
    let parameter = ParameterId::mint("synthetic:test:parameter#d20").unwrap();
    let native = |native_ref: &str| {
        let definition = SketchConstraintDefinition::Native {
            native_kind: cadmpeg_core::nonblank_literal!("Diameter Dimension"),
            native_state: None,
            native_properties: std::collections::BTreeMap::new(),
            entities: Vec::new(),
            parameter: Some(parameter.clone()),
            operands: Vec::new(),
        };
        constraint(native_ref, definition)
    };
    let stated = constraint(
        &frame,
        SketchConstraintDefinition::Diameter {
            entity: circle(101),
            parameter: parameter.clone(),
        },
    );
    let typed = TypedFrames {
        ids: HashSet::from([frame.as_str()]),
        outside: HashSet::from([frame.as_str()]),
        groups: HashSet::from([group.as_str()]),
        ..TypedFrames::default()
    };
    let (constraints, _) = add_frames_outside_payloads(
        (
            vec![native(&group), native(&companion)],
            TypedFrameConflicts::default(),
        ),
        vec![stated.clone()],
        &typed,
        &HashSet::new(),
    );
    assert_eq!(constraints, [native(&group), stated]);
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
