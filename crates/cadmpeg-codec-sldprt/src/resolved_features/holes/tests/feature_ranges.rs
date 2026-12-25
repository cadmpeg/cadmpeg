//! Native feature-object range tests.

use super::{lane_with_position_reference, native_history};
use crate::records::{Feature, FeatureHistory, FeatureInputLane};
use crate::resolved_features::holes::{profile_interval, profile_objects};

const EPS_MARKER_FRAME: f64 = 1.0e-8;

fn interval(
    histories: &[FeatureHistory],
    lane: &FeatureInputLane,
    feature: &Feature,
) -> Option<[usize; 3]> {
    profile_interval(&profile_objects(histories, lane), feature)
}

/// Two features that one object name states both hold its bytes.
#[test]
fn features_at_one_offset_hold_one_object() {
    let mut history = native_history();
    let mut second = history.features[0].clone();
    second.id = "second-hole".into();
    history.features.push(second);
    let lane = lane_with_position_reference(7);
    let histories = [history];
    for feature in &histories[0].features {
        assert_eq!(
            interval(&histories, &lane, feature),
            Some([0, 0, lane.native_payload.len()])
        );
    }
}

/// A marker sketch whose own lane gives no frame takes the frame table's
/// principal Top frame, and reads its marker pairs as Top sketch coordinates
/// (`sldprt.md` §2, §3.3): the projected entities and the later readers
/// agree.
#[test]
fn table_top_frame_reads_marker_pairs_by_the_same_decision() {
    use crate::classification::PrincipalPlane;
    use crate::design_read::sketches::SketchGeometryDefinition;
    use crate::resolved_features::compact_reference_planes::principal_sketch_frame;
    use crate::resolved_features::grid::quantize;
    use crate::resolved_features::transforms::sketch_frame_marker_transform;
    use cadmpeg_ir::math::Point2;

    let (history, lanes, position) = super::table_top_position_sketch();
    let mut features = vec![position];
    let (sketches, entities) = super::project_marker_sketches(&mut features, &history, &lanes);

    let [sketch] = sketches.as_slice() else {
        panic!("one marker sketch: {sketches:?}");
    };
    let (origin, normal, u_axis) = principal_sketch_frame(PrincipalPlane::Top);
    assert_eq!(
        sketch.resolved_placement().map(|(origin, normal, u_axis)| (
            origin.get(),
            normal.get(),
            u_axis.get()
        )),
        Some((origin, normal, u_axis))
    );
    let [entity] = entities.as_slice() else {
        panic!("one point entity: {entities:?}");
    };
    assert!(matches!(
        *entity.geometry.definition(),
        SketchGeometryDefinition::Point { position } if position.get() == Point2::new(2.0, 3.0)
    ));
    let stored = quantize(Point2::new(2.0, 3.0), 1.0e-8);
    assert_eq!(
        sketch_frame_marker_transform(sketch, EPS_MARKER_FRAME)
            .and_then(|transform| transform.apply(stored)),
        stored.cells()
    );
}
