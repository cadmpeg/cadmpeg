// SPDX-License-Identifier: Apache-2.0

use cadmpeg_f3d_native::records::dimensions::DesignDimensionAnnotationFrame;
use cadmpeg_f3d_native::records::parameters::{DesignCompanionPayload, DesignParameter};
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchCurveIdentity, SketchPoint, SketchPointDraft,
};
use cadmpeg_ir::design::ids::{ParameterId, SpatialSketchEntityId};
use cadmpeg_ir::design::ops::sketch::RadialMeasure;
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::PositiveLength;
use cadmpeg_ir::units::{FinitePoint3, UnitVector3};

use super::frame_fixtures::{
    class_tag, companion, owner, placement, COMPANION, OWNER, SKETCH_ENTITY, STREAM,
};
use super::{millimetre_parameter, EPS_DIMENSION_PROJECTION_LINEAR};
use crate::design::dimensions::{
    DimensionConstraintInputs, MeasuredMembers, RepeatedMeasure, TypedFrameConflicts,
};
use crate::design::sketches::{
    SpatialSketch, SpatialSketchConstraint, SpatialSketchConstraintDefinition as Definition,
    SpatialSketchEntity, SpatialSketchGeometry,
};
use crate::design::test_support::{annotation_frame_of, AnnotationFrameSpec};
use crate::record_ids::{neutral_parameter_id, neutral_spatial_sketch_id};

const CONTAINER: u32 = 30;
const FIRST: &str = "f3d:A:design-dimension-annotation-frame#100";
const SECOND: &str = "f3d:A:design-dimension-annotation-frame#200";

fn id(record: u32) -> SpatialSketchEntityId {
    SpatialSketchEntityId::mint(format!("synthetic:test:id#{record}")).unwrap()
}

fn frame(name: &str, members: &[u32]) -> DesignDimensionAnnotationFrame {
    let mut frame = annotation_frame_of(
        &AnnotationFrameSpec {
            stream: STREAM,
            typed: true,
            container: CONTAINER,
            governed_companion: COMPANION,
            governing_owner: OWNER,
            sketch: SKETCH_ENTITY,
            member: members[0],
        },
        members,
    );
    name.clone_into(&mut frame.id);
    frame
}

/// A spatial sketch with one dimension of 10 mm, whose points and curves have
/// the record indices of their entities.
struct Spatial {
    parameter: DesignParameter,
    points: Vec<SketchPoint>,
    curves: Vec<SketchCurveIdentity>,
    entities: Vec<SpatialSketchEntity>,
}

impl Spatial {
    fn new(kind: &str, points: &[(u32, [f64; 3])]) -> Self {
        let mut spatial = Self {
            parameter: millimetre_parameter(2, kind, "10 mm", "d2", 1.0),
            points: Vec::new(),
            curves: Vec::new(),
            entities: Vec::new(),
        };
        for &(record, [x, y, z]) in points {
            let point = SketchPoint::try_from(SketchPointDraft {
                owner_reference: Some(SKETCH_ENTITY),
                ..crate::design::test_support::sketch_point_draft(
                    format!("{STREAM}:sketch-point#{record}"),
                    record,
                )
            })
            .unwrap();
            spatial.push(
                record,
                SpatialSketchGeometry::point(Point3::new(x, y, z)).unwrap(),
                point.id.clone(),
            );
            spatial.points.push(point);
        }
        spatial
    }

    fn push(&mut self, record: u32, geometry: SpatialSketchGeometry, native: String) {
        self.entities.push(
            SpatialSketchEntity::new(
                id(record),
                neutral_spatial_sketch_id(&placement()),
                geometry,
            )
            .with_native_ref(Some(native)),
        );
    }

    fn with_curve(mut self, record: u32, geometry: SpatialSketchGeometry) -> Self {
        let curve = SketchCurveIdentity {
            id: format!("{STREAM}:sketch-curve#{record}"),
            record_index: record,
            owner_reference: Some(SKETCH_ENTITY),
            geometry_group: None,
            class_tag: class_tag("300"),
            byte_offset: 0,
            geometry_offset: 0,
            entity_genesis: None,
            primary_id: std::num::NonZeroU64::new(u64::from(record)).unwrap(),
            secondary_id: 0,
            geometry: None,
            planar_z_noise: None,
            tail_marker: None,
            construction: None,
            fixed: None,
        };
        self.push(record, geometry, curve.id.clone());
        self.curves.push(curve);
        self
    }

    fn with_line(self, record: u32, [start, end]: [[f64; 3]; 2]) -> Self {
        let at = |[x, y, z]: [f64; 3]| Point3::new(x, y, z);
        self.with_curve(
            record,
            SpatialSketchGeometry::line(at(start), at(end)).unwrap(),
        )
    }

    fn project(
        &self,
        annotation_frames: &[DesignDimensionAnnotationFrame],
    ) -> (SpatialSketchConstraint, TypedFrameConflicts) {
        let placement = placement();
        let sketch = SpatialSketch {
            id: neutral_spatial_sketch_id(&placement),
            name: None,
            visible: None,
            profiles: Vec::new(),
            native_ref: Some(placement.id.clone()),
        };
        let mut read = crate::design::dimensions::project_spatial_dimension_constraints(
            &DimensionConstraintInputs {
                placements: std::slice::from_ref(&placement),
                parameters: std::slice::from_ref(&self.parameter),
                owners: &[owner(1.0)],
                pairs: &[],
                groups: &[],
                annotation_frames,
                null_pairs: &[],
                companions: &[companion().bound(DesignCompanionPayload::new(58, 200, Vec::new()))],
                recipe_records: &[],
                points: &self.points,
                curves: &self.curves,
                entities: &[],
            },
            &[sketch],
            &self.entities,
            EPS_DIMENSION_PROJECTION_LINEAR,
        );
        let constraint = read
            .constraints
            .pop()
            .expect("one relation of the parameter");
        assert!(read.constraints.is_empty(), "{:#?}", read.constraints);
        (constraint, read.conflicts)
    }

    fn parameter(&self) -> ParameterId {
        neutral_parameter_id(&self.parameter)
    }

    fn points(&self, [first, second]: [u32; 2]) -> Definition {
        Definition::PointDistance {
            first: id(first),
            second: id(second),
            parameter: self.parameter(),
        }
    }
}

/// Two lines of 10 mm that are 10 mm apart, with the points at their ends.
fn square() -> Spatial {
    let corners = [
        [0.0, 0.0, 5.0],
        [10.0, 0.0, 5.0],
        [0.0, 10.0, 5.0],
        [10.0, 10.0, 5.0],
    ];
    Spatial::new(
        "Linear Dimension-2",
        &[
            (40, corners[0]),
            (41, corners[1]),
            (42, corners[2]),
            (43, corners[3]),
        ],
    )
    .with_line(50, [corners[0], corners[1]])
    .with_line(51, [corners[2], corners[3]])
}

#[test]
fn a_typed_frame_replaces_the_repeated_length_of_a_spatial_sketch() {
    let square = square();
    let (searched, conflicts) = square.project(&[]);
    assert_eq!(
        searched.definition,
        Definition::RepeatedLineLength {
            entities: vec![id(50), id(51)],
            parameter: square.parameter(),
        }
    );
    assert_eq!(conflicts, TypedFrameConflicts::default());

    let lines = Definition::ParallelLineDistance {
        first: id(50),
        second: id(51),
        parameter: square.parameter(),
    };
    for (members, stated) in [([40, 41], square.points([40, 41])), ([50, 51], lines)] {
        let (relation, conflicts) = square.project(&[frame(FIRST, &members)]);
        assert_eq!(relation.definition, stated);
        assert_eq!(relation.native_ref.as_deref(), Some(FIRST));
        assert!(conflicts.kept.is_empty());
        let [replaced] = conflicts.replaced.as_slice() else {
            panic!("one replaced relation: {conflicts:#?}");
        };
        assert_eq!(replaced.frame, FIRST);
        assert_eq!(
            replaced.measures.as_ref(),
            [RepeatedMeasure {
                constraint: searched.id.as_str().to_owned(),
                members: MeasuredMembers::Lines(2),
            }]
        );
    }
}

#[test]
fn a_typed_frame_that_does_not_measure_the_parameter_leaves_the_searched_relation() {
    let square = square();
    let (searched, none) = square.project(&[]);
    let mut elsewhere = frame(FIRST, &[40, 41]);
    elsewhere.owner_reference = SKETCH_ENTITY + 1;
    for unusable in [
        frame(FIRST, &[40, 43]),
        frame(FIRST, &[40, 99]),
        frame(FIRST, &[40]),
        elsewhere,
    ] {
        let (relation, conflicts) = square.project(&[unusable]);
        assert_eq!(relation, searched);
        assert_eq!(conflicts, none);
    }
}

#[test]
fn typed_frames_of_one_spatial_parameter_state_a_relation_only_where_they_agree() {
    let square = square();
    let (searched, _) = square.project(&[]);
    let (relation, conflicts) =
        square.project(&[frame(FIRST, &[40, 41]), frame(SECOND, &[40, 42])]);
    assert_eq!(relation, searched);
    assert_eq!(conflicts.kept, [FIRST, SECOND]);
    assert!(conflicts.replaced.is_empty());

    let (relation, conflicts) =
        square.project(&[frame(FIRST, &[40, 41]), frame(SECOND, &[41, 40])]);
    assert_eq!(relation.definition, square.points([40, 41]));
    assert!(conflicts.kept.is_empty());
    assert_eq!(
        conflicts
            .replaced
            .iter()
            .map(|replaced| replaced.frame.as_str())
            .collect::<Vec<_>>(),
        [FIRST, SECOND]
    );
}

#[test]
fn a_typed_frame_keeps_the_length_of_the_one_line_of_a_spatial_sketch() {
    let ends = [[0.0, 0.0, 5.0], [10.0, 0.0, 5.0]];
    let sketch = Spatial::new(
        "Linear Dimension-2",
        &[(40, ends[0]), (41, ends[1]), (42, [0.0, 10.0, 5.0])],
    )
    .with_line(50, ends);
    let (length, none) = sketch.project(&[]);
    assert_eq!(
        length.definition,
        Definition::LineLength {
            entity: id(50),
            parameter: sketch.parameter(),
        }
    );
    for ends in [[40, 41], [41, 40]] {
        let (relation, conflicts) = sketch.project(&[frame(FIRST, &ends)]);
        assert_eq!(relation, length);
        assert_eq!(conflicts, none);
    }
    let (relation, conflicts) = sketch.project(&[frame(FIRST, &[40, 42])]);
    assert_eq!(relation, length);
    assert_eq!(conflicts.kept, [FIRST]);
    assert!(conflicts.replaced.is_empty());
}

#[test]
fn a_typed_frame_types_a_native_dimension_of_a_spatial_sketch() {
    let points = Spatial::new(
        "Linear Dimension-2",
        &[(40, [0.0, 0.0, 0.0]), (41, [0.0, 6.0, 8.0])],
    );
    let (native, none) = points.project(&[]);
    assert!(matches!(native.definition, Definition::Native { .. }));
    let (relation, conflicts) = points.project(&[frame(FIRST, &[40, 41])]);
    assert_eq!(relation.definition, points.points([40, 41]));
    assert_eq!(conflicts, none);

    let circle = Spatial::new("Diameter Dimension-2", &[]).with_curve(
        60,
        SpatialSketchGeometry::Circle {
            center: FinitePoint3::ZERO,
            normal: UnitVector3::X_AXIS,
            reference_direction: UnitVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap(),
            radius: PositiveLength::new(5.0).unwrap(),
        },
    );
    assert!(matches!(
        circle.project(&[]).0.definition,
        Definition::Native { .. }
    ));
    let (relation, conflicts) = circle.project(&[frame(FIRST, &[60])]);
    assert_eq!(
        relation.definition,
        Definition::Radial {
            entity: id(60),
            measure: RadialMeasure::Diameter,
            parameter: circle.parameter(),
        }
    );
    assert_eq!(conflicts, none);
}
