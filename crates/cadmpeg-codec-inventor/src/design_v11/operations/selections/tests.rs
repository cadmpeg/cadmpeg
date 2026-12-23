// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::feature::operation::operands::{GeneratedEdge, InputEdge, InputFace};
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::ids::{HistoricalEdgeId, HistoricalFaceId};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::units::FinitePoint3;
use cadmpeg_ir::units::UnitVector3;

const GROUP: &str = "inventor:pmdc:selection#synthetic";

fn point(x: f64) -> FinitePoint3 {
    FinitePoint3::new(Point3::new(x, 2.0, 3.0)).expect("point")
}

fn names<O: MemberOrder>(value: Selection<O>) -> Vec<NativeNameValue> {
    assert_eq!(value.at, Anchor::Input);
    assert_eq!(value.native.expect("group")[0], GROUP);
    let Picks::Named(picks) = value.picks else {
        panic!("named picks")
    };
    picks
        .into_vec()
        .into_iter()
        .map(|pick| pick.native.expect("name").value)
        .collect()
}

fn text(value: &str) -> NativeNameValue {
    NativeNameValue::Text(NonBlankString::new(value).expect("name"))
}

#[test]
fn input_edges_keep_their_selector_and_sample() {
    let sample = EdgeGeometry {
        start: point(0.0),
        end: point(2.0),
        interior: point(1.0),
        tangent: UnitVector3::X_AXIS,
    };
    let value = edges(&EdgeRead::Historical {
        edges: vec![InputEdge {
            id: HistoricalEdgeId::mint("inventor:input-edge#synthetic-7").expect("id"),
            selector: 7,
            sample,
        }],
        native: GROUP.to_owned(),
    })
    .expect("selection");
    let Picks::Named(picks) = &value.picks else {
        panic!("named picks")
    };
    let witness = picks.as_slice()[0].witness.clone().expect("witness");
    assert_eq!(witness.point, Some(point(1.0)));
    assert_eq!(witness.direction, Some(UnitVector3::X_AXIS));
    assert_eq!(witness.endpoints, Some([point(0.0), point(2.0)]));
    assert_eq!(names(value), [NativeNameValue::Integers(vec![7])]);
}

#[test]
fn generated_edges_keep_their_feature_and_local_name() {
    let feature = FeatureId::mint("inventor:design:feature#producer").expect("id");
    let value = edges(&EdgeRead::Generated {
        edges: vec![GeneratedEdge {
            feature: feature.clone(),
            local_id: cadmpeg_core::nonblank_literal!("named-edge"),
        }],
        native: GROUP.to_owned(),
    })
    .expect("selection");
    let Picks::Named(picks) = &value.picks else {
        panic!("named picks")
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::Native {
            within: Some(NativeOwner::Feature(feature))
        }
    );
    assert_eq!(names(value), [text("named-edge")]);
}

#[test]
fn selected_path_curves_keep_source_order_at_the_input_state() {
    let curves = ["last", "first", "middle"]
        .map(|name| SketchEntityId::mint(format!("test:design:entity#{name}")).expect("entity"));
    let read = crate::feature::operation::PathRead::Curves {
        curves: curves.to_vec(),
    };
    let selected = path_read(&read).expect("selected path");
    assert_eq!(selected.at, Anchor::Input);
    let Picks::Named(members) = selected.picks else {
        panic!("named path members");
    };
    assert_eq!(
        members
            .as_slice()
            .iter()
            .map(|member| member.target.clone())
            .collect::<Vec<_>>(),
        curves
            .iter()
            .cloned()
            .map(PickTarget::SketchEntity)
            .collect::<Vec<_>>()
    );
    assert!(selected.native.is_none());
}

#[test]
fn native_path_keeps_the_complete_operand_at_the_input_state() {
    let text = "inventor:pmdc:property#path";
    let read = crate::feature::operation::PathRead::Native(text.to_owned());
    let selected = path_read(&read).expect("native path");
    assert_eq!(selected.at, Anchor::Input);
    assert!(matches!(selected.picks, Picks::Unread));
    assert_eq!(
        selected.native.expect("native reference").as_slice(),
        [text]
    );
}

#[test]
fn wire_path_keeps_its_edges_in_chain_order_with_their_witnesses() {
    use crate::feature::operation::{PathRead, WireEdge};
    let edge = |name: i64, from: f64, to: f64| WireEdge {
        name,
        geometry: EdgeGeometry {
            start: point(from),
            end: point(to),
            interior: point(f64::midpoint(from, to)),
            tangent: UnitVector3::X_AXIS,
        },
    };
    let read = PathRead::Wire {
        native: GROUP.to_owned(),
        edges: vec![edge(9, 0.0, 4.0), edge(4, 4.0, 10.0)],
    };
    let selected = path_read(&read).expect("wire path");
    assert_eq!(selected.at, Anchor::Input);
    assert_eq!(selected.native.expect("group")[0], GROUP);
    let Picks::Named(members) = selected.picks else {
        panic!("named path members");
    };
    let members = members.into_vec();
    assert_eq!(
        members
            .iter()
            .map(|member| member.native.clone().expect("name").value)
            .collect::<Vec<_>>(),
        [
            NativeNameValue::Integers(vec![9]),
            NativeNameValue::Integers(vec![4])
        ]
    );
    let witness = members[1].witness.as_ref().expect("witness");
    assert_eq!(witness.point, Some(point(7.0)));
    assert_eq!(witness.endpoints, Some([point(4.0), point(10.0)]));
    assert_eq!(witness.direction, Some(UnitVector3::X_AXIS));
}

#[test]
fn input_faces_keep_their_selectors_and_the_items_that_did_not_join() {
    let value = faces(&FaceRead::Historical {
        faces: vec![InputFace {
            sample: None,
            id: HistoricalFaceId::mint("inventor:input-face#synthetic-9").expect("id"),
            selector: 9,
        }],
        unresolved: vec!["inventor:pmdc:item#other".to_owned()],
        native: GROUP.to_owned(),
    })
    .expect("selection");
    assert_eq!(
        names(value),
        [
            text("inventor:pmdc:item#other"),
            NativeNameValue::Integers(vec![9]),
        ]
    );
}

#[test]
fn a_joined_face_with_a_surface_states_only_that_surface_as_witness() {
    use cadmpeg_ir::geometry::{analytic::PlaneSurface, InlineSurface};
    use cadmpeg_ir::math::{Point3, Vector3};
    let surface = InlineSurface::Plane(
        PlaneSurface::try_new(
            Point3::new(0., 0., 0.),
            Vector3::new(0., 0., 1.),
            Vector3::new(1., 0., 0.),
        )
        .unwrap(),
    );
    let read = FaceRead::Historical {
        faces: vec![InputFace {
            id: HistoricalFaceId::mint("inventor:input-face#synthetic-7").unwrap(),
            selector: 7,
            sample: Some(surface.clone()),
        }],
        unresolved: vec![],
        native: "synthetic".into(),
    };
    let selection = faces(&read).unwrap();
    let Picks::Named(members) = selection.picks else {
        panic!("named");
    };
    let pick = &members.as_slice()[0];
    assert_eq!(
        pick.witness,
        Some(Witness {
            surface: Some(surface),
            ..Witness::default()
        })
    );
    assert!(pick.resolved.is_none());
    assert_eq!(pick.native, source_pick(7).native);
}
