// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchRelation};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::scalar::{Angle, Length};

#[derive(Clone, Copy)]
enum Geometry {
    Point {
        position: Point2,
    },
    Line {
        start: Point2,
        end: Point2,
    },
    Circle {
        center: Point2,
        radius: Length,
    },
    Arc {
        center: Point2,
        radius: Length,
        start_angle: Angle,
        end_angle: Angle,
    },
}

struct Fixture {
    document: CadIr,
    node: crate::feature::node::Node,
    sketch: crate::sketch::read::ReadSketch,
    entities: Vec<crate::sketch::read::ReadEntity>,
}

impl std::ops::Deref for Fixture {
    type Target = CadIr;
    fn deref(&self) -> &Self::Target {
        &self.document
    }
}
impl std::ops::DerefMut for Fixture {
    fn deref_mut(&mut self) -> &mut Self::Target {
        &mut self.document
    }
}

fn sketch_id() -> SketchId {
    SketchId::mint("inventor:design:sketch#test").expect("id")
}
fn entity_id(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("inventor:design:entity#{name}")).expect("id")
}
fn fixture() -> Fixture {
    use crate::sketch::read::{ReadSketch, SketchAxes};
    let mut document = crate::test_support::root_part_ir();
    crate::test_support::hold_native_record(&mut document, "inventor:pmdc:sketch#test");
    let owner = FeatureId::mint("inventor:design:feature#sketch").expect("id");
    let axes = SketchAxes::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .unwrap();
    Fixture {
        document,
        node: crate::feature::node::Node {
            id: owner.clone(),
            record: "inventor:pmdc:sketch#test".into(),
            ordinal: 0,
            name: Some("sketch".into()),
            suppressed: None,
            placed: true,
            below_end: false,
            flat_pattern: false,
            holder: crate::feature::history::WorkGeometryHolder::User,
            inputs: Vec::new(),
            shown: None,
            kind: NodeKind::Sketch,
        },
        sketch: ReadSketch {
            id: sketch_id(),
            owner,
            name: Some("Profile".into()),
            frame: cadmpeg_ir::design::construction::FrameValue::from_normal_and_u_axis(
                axes.origin,
                axes.normal,
                axes.u_axis,
            ),
            axes,
            profiles: Vec::new(),
            native_ref: Some("inventor:pmdc:sketch#test".into()),
        },
        entities: Vec::new(),
    }
}
fn add_entity(ir: &mut Fixture, name: &str, geometry: Geometry, construction: bool) {
    use cadmpeg_ir::scalar::PositiveLength;
    let point = |p| FinitePoint2::new(p).unwrap();
    let curve = match geometry {
        Geometry::Point { position } => PlanarCurve::Point(point(position)),
        Geometry::Line { start, end } => PlanarCurve::Line {
            start: point(start),
            end: point(end),
        },
        Geometry::Circle { center, radius } => PlanarCurve::Circle {
            center: point(center),
            radius: PositiveLength::new(radius.get()).unwrap(),
        },
        Geometry::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => PlanarCurve::Arc {
            center: point(center),
            radius: PositiveLength::new(radius.get()).unwrap(),
            start: start_angle,
            end: end_angle,
        },
    };
    ir.entities.push(crate::sketch::read::ReadEntity {
        id: entity_id(name),
        sketch: sketch_id(),
        curve: crate::sketch::read::ReadCurve::geometric(curve),
        construction,
        native_ref: Some(format!("inventor:pmdc:entity#{name}")),
        endpoint_refs: Vec::new(),
    });
}
fn run(ir: &mut Fixture) {
    project_reads(ir, Vec::new(), |_| {});
}
fn project_reads(
    ir: &mut Fixture,
    constraints: Vec<crate::sketch::read::ReadConstraint>,
    change: impl FnOnce(&mut crate::sketch::read::SketchReads),
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let mut sketches = crate::sketch::read::SketchReads {
        sketches: vec![ir.sketch.clone()],
        partial_sketches: Vec::new(),
        entities: ir.entities.clone(),
        open_entities: Vec::new(),
        constraints,
        projected_edges: Vec::new(),
    };
    change(&mut sketches);
    let nodes = [ir.node.clone()];
    let operations = crate::feature::operation::Operations::new();
    let reads = crate::design_v11::Reads {
        sketches: &sketches,
        nodes: crate::feature::node::Nodes {
            nodes: &nodes,
            operations: &operations,
        },
        ..crate::design_v11::Reads::EMPTY
    };
    crate::design_v11::project_history(&ctx, &mut ir.document, reads, false, &mut Vec::new())
        .expect("history");
    let losses = project(&ctx, &mut ir.document, reads).expect("sketches");
    cadmpeg_ir::design::projection::name_sketch_owners(
        &mut ir.document.design,
        &cadmpeg_ir::codec_id!("inventor"),
    );
    assert_eq!(
        ir.design
            .features
            .iter()
            .find(|item| item.id == ir.node.id)
            .unwrap()
            .definition
            .operation,
        FeatureOperation::Sketch(sketch_id())
    );
    assert_eq!(ir.design.sketches[0].owner, ir.node.id);
    assert_eq!(
        ir.design.sketches[0].native_ref,
        ir.sketch
            .native_ref
            .clone()
            .and_then(cadmpeg_ir::native::native_record_id)
    );
    losses
}

#[test]
fn incomplete_sketch_keeps_its_frame_and_marks_missing_members() {
    let mut ir = fixture();
    let losses = project_reads(&mut ir, Vec::new(), |reads| {
        reads.partial_sketches = std::mem::take(&mut reads.sketches);
    });
    assert_eq!(
        ir.design.features[0].unstated,
        Some(cadmpeg_ir::topology::Unstated::Members)
    );
    assert_eq!(ir.design.sketches.len(), 1);
    assert!(ir.design.sketch_entities.is_empty());
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code.local_code(),
        "feature.design-operation-native"
    );
}

#[test]
fn rectangle_on_principal_plane_keeps_frame_and_construction_line() {
    let mut ir = fixture();
    for (name, start, end) in [
        ("a", [0.0, 0.0], [4.0, 0.0]),
        ("b", [4.0, 0.0], [4.0, 3.0]),
        ("c", [4.0, 3.0], [0.0, 3.0]),
        ("d", [0.0, 3.0], [0.0, 0.0]),
    ] {
        add_entity(
            &mut ir,
            name,
            Geometry::Line {
                start: Point2::new(start[0], start[1]),
                end: Point2::new(end[0], end[1]),
            },
            name == "d",
        );
    }
    let constraint = crate::sketch::read::design_constraint(
        &crate::sketch::read::PendingConstraint {
            decision: crate::sketch::read::RelationDecision::Typed(
                cadmpeg_ir::design::ops::sketch::SketchRelation::Horizontal {
                    a: cadmpeg_ir::design::ops::sketch::Operand::Entity(entity_id("a")),
                    b: None,
                },
            ),
            orientation: None,
            id: cadmpeg_ir::design::ids::SketchConstraintId::mint(
                "inventor:design:sketch-constraint#horizontal",
            )
            .expect("id"),
            sketch: sketch_id(),
            native_ref: "inventor:pmdc:constraint#horizontal".into(),
        },
        &[],
        &BTreeMap::new(),
        &BTreeMap::new(),
    );
    let constraint_id = constraint.design.id.clone();
    project_reads(&mut ir, vec![constraint], |_| {});
    assert_eq!(ir.design.sketch_constraints.len(), 1);
    assert_eq!(ir.design.sketch_constraints[0].id, constraint_id);
    assert_eq!(ir.design.sketch_constraints[0].sketch, sketch_id());
    assert_eq!(
        ir.design.sketch_constraints[0].relation,
        SketchRelation::Horizontal {
            a: cadmpeg_ir::design::ops::sketch::Operand::Entity(entity_id("a")),
            b: None,
        }
    );
    assert_eq!(ir.design.sketch_entities.len(), 4);
    for (source, target) in ir.entities.iter().zip(&ir.design.sketch_entities) {
        assert_eq!(target.id, source.id);
        assert_eq!(target.sketch, sketch_id());
        let Some(PlanarCurve::Line { start, end }) = &source.curve.planar else {
            panic!("line")
        };
        assert_eq!(
            target.definition,
            EntityDefinition::Free(PlanarCurve::Line {
                start: *start,
                end: *end
            })
        );
        assert_eq!(target.construction, Some(source.construction));
    }
    let SketchPlane::Placed(frame) = &ir.design.sketches[0].plane else {
        panic!("placed")
    };
    let frame = frame.resolved.as_ref().expect("frame");
    assert_eq!(frame.origin.get(), Point3::new(0.0, 0.0, 0.0));
    assert_eq!(*frame.x_axis.as_raw(), Vector3::new(1.0, 0.0, 0.0));
    assert_eq!(*frame.y_axis.as_raw(), Vector3::new(0.0, 1.0, 0.0));
    assert_eq!(*frame.z_axis.as_raw(), Vector3::new(0.0, 0.0, 1.0));
    assert!(ir.design.sketches[0].solve.state.is_none());
}

#[test]
fn arc_circle_and_point_keep_geometry() {
    let mut ir = fixture();
    add_entity(
        &mut ir,
        "arc",
        Geometry::Arc {
            center: Point2::new(1.0, 2.0),
            radius: Length::new(3.0).expect("length"),
            start_angle: Angle::new(0.0).expect("angle"),
            end_angle: Angle::new(std::f64::consts::PI).expect("angle"),
        },
        false,
    );
    add_entity(
        &mut ir,
        "circle",
        Geometry::Circle {
            center: Point2::new(4.0, 5.0),
            radius: Length::new(2.0).expect("length"),
        },
        false,
    );
    add_entity(
        &mut ir,
        "point",
        Geometry::Point {
            position: Point2::new(2.0, 3.0),
        },
        false,
    );
    run(&mut ir);
    let EntityDefinition::Free(PlanarCurve::Arc {
        center,
        radius,
        start,
        end,
    }) = &ir.design.sketch_entities[0].definition
    else {
        panic!("arc")
    };
    assert_eq!(center.get(), Point2::new(1.0, 2.0));
    assert_eq!(radius.get(), 3.0);
    assert_eq!(start.get(), 0.0);
    assert_eq!(end.get(), std::f64::consts::PI);
    let EntityDefinition::Free(PlanarCurve::Circle { center, radius }) =
        &ir.design.sketch_entities[1].definition
    else {
        panic!("circle")
    };
    assert_eq!(center.get(), Point2::new(4.0, 5.0));
    assert_eq!(radius.get(), 2.0);
    assert!(ir
        .design
        .sketch_entities
        .iter()
        .all(|entity| entity.construction.is_none()));
}

#[test]
fn spline_keeps_knots_poles_weights_and_periodicity() {
    let mut ir = fixture();
    let curve = json::from_value(cadmpeg_core::json!({"degree":1, "knots":[0.0,0.0,1.0,1.0],
        "poles":{"kind":"rational", "points":[{"point":{"u":2.0,"v":3.0},"weight":1.0}, {"point":{"u":4.0,"v":5.0},"weight":0.5}]}, "periodic":false})).expect("spline");
    ir.entities.push(crate::sketch::read::ReadEntity {
        id: entity_id("spline"),
        sketch: sketch_id(),
        curve: crate::sketch::read::ReadCurve::geometric(PlanarCurve::Nurbs(curve)),
        construction: false,
        native_ref: None,
        endpoint_refs: Vec::new(),
    });
    run(&mut ir);
    let EntityDefinition::Free(PlanarCurve::Nurbs(curve)) =
        &ir.design.sketch_entities[0].definition
    else {
        panic!("spline")
    };
    let wire = json::to_value(curve).expect("wire");
    assert_eq!(
        wire,
        cadmpeg_core::json!({"degree":1, "knots":[0.0,0.0,1.0,1.0],
        "poles":{"kind":"rational", "points":[
            {"point":{"u":2.0,"v":3.0},"weight":1.0},
            {"point":{"u":4.0,"v":5.0},"weight":0.5}]}, "periodic":false})
    );
}

#[test]
fn sketch_placement_keeps_the_frame_and_an_unread_support() {
    for (has_frame, placed) in [(true, true), (false, true), (true, false), (false, false)] {
        let mut ir = fixture();
        ir.node.placed = placed;
        project_reads(&mut ir, Vec::new(), |reads| {
            if !has_frame {
                reads.sketches[0].frame = None;
            }
        });
        let SketchPlane::Placed(frame) = &ir.design.sketches[0].plane else {
            panic!("placed")
        };
        assert_eq!(frame.resolved.is_some(), has_frame);
        if let Some(resolved) = &frame.resolved {
            assert_eq!(resolved.origin.get(), Point3::new(0.0, 0.0, 0.0));
            assert_eq!(*resolved.x_axis.as_raw(), Vector3::new(1.0, 0.0, 0.0));
            assert_eq!(*resolved.z_axis.as_raw(), Vector3::new(0.0, 0.0, 1.0));
        }
        assert!(frame.after.is_empty());
        let [input] = frame.inputs.as_slice() else {
            panic!("one support input");
        };
        assert_eq!(input.role, None);
        assert_eq!(input.value, None);
        let Some(InputReference::Picks(selection)) = &input.reference else {
            panic!("support");
        };
        assert_eq!(
            selection.at,
            if placed {
                Anchor::Input
            } else {
                Anchor::Current
            }
        );
        assert!(matches!(selection.picks, Picks::Unread));
        assert!(selection.native.is_none());
        let findings = cadmpeg_ir::validate::validate_neutral(&ir)
            .expect("validation")
            .findings
            .into_iter()
            .filter(|finding| finding.check == Check::Design)
            .map(|finding| finding.message)
            .collect::<Vec<_>>();
        assert!(findings.is_empty(), "{findings:?}");
    }
}

#[test]
fn read_endpoint_references_bind_points_to_curve_roles() {
    let mut ir = fixture();
    add_entity(
        &mut ir,
        "start",
        Geometry::Point {
            position: Point2::new(0.0, 0.0),
        },
        false,
    );
    add_entity(
        &mut ir,
        "end",
        Geometry::Point {
            position: Point2::new(4.0, 0.0),
        },
        false,
    );
    add_entity(
        &mut ir,
        "line",
        Geometry::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(4.0, 0.0),
        },
        false,
    );
    ir.entities[2].endpoint_refs = vec![
        "inventor:pmdc:entity#start".into(),
        "inventor:pmdc:entity#end".into(),
    ];
    run(&mut ir);
    for (name, role) in [("start", DefiningRole::Start), ("end", DefiningRole::End)] {
        let point = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.id == entity_id(name))
            .expect("point");
        assert_eq!(
            point.roles,
            vec![EntityRole {
                of: entity_id("line"),
                role
            }]
        );
    }
    let line = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id == entity_id("line"))
        .expect("line");
    assert!(line.roles.is_empty());
}

#[test]
fn shared_endpoint_roles_survive_legacy_arena_sorting() {
    let mut ir = fixture();
    add_entity(
        &mut ir,
        "joint",
        Geometry::Point {
            position: Point2::new(0.0, 0.0),
        },
        false,
    );
    for (name, start, end, refs) in [
        ("z", [-1.0, 0.0], [0.0, 0.0], ["other_z", "joint"]),
        ("a", [0.0, 0.0], [1.0, 0.0], ["joint", "other_a"]),
    ] {
        add_entity(
            &mut ir,
            name,
            Geometry::Line {
                start: Point2::new(start[0], start[1]),
                end: Point2::new(end[0], end[1]),
            },
            false,
        );
        ir.entities.last_mut().expect("line").endpoint_refs =
            Vec::from(refs.map(|name| format!("inventor:pmdc:entity#{name}")));
    }
    run(&mut ir);
    let joint = ir
        .design
        .sketch_entities
        .iter()
        .find(|entity| entity.id == entity_id("joint"))
        .expect("joint");
    assert_eq!(
        joint.roles,
        vec![
            EntityRole {
                of: entity_id("a"),
                role: DefiningRole::Start
            },
            EntityRole {
                of: entity_id("z"),
                role: DefiningRole::End
            },
        ]
    );
}

#[test]
fn a_feature_without_a_name_takes_the_name_of_its_sketch() {
    let mut ir = fixture();
    ir.node.name = None;
    run(&mut ir);
    assert_eq!(ir.design.features[0].name.as_deref(), Some("Profile"));
    assert_eq!(ir.design.sketches[0].name, None);
}

#[test]
fn endpoint_roles_keep_reference_names_in_their_own_sketch() {
    let sketches = [
        sketch_id(),
        SketchId::mint("inventor:design:sketch#other").expect("id"),
    ];
    let reads = sketches
        .iter()
        .enumerate()
        .map(|(index, sketch)| crate::sketch::read::ReadEntity {
            id: entity_id(&format!("curve-{index}")),
            sketch: sketch.clone(),
            curve: crate::sketch::read::ReadCurve::geometric(PlanarCurve::Line {
                start: FinitePoint2::new(Point2::new(0.0, 0.0)).unwrap(),
                end: FinitePoint2::new(Point2::new(1.0, 0.0)).unwrap(),
            }),
            construction: false,
            native_ref: None,
            endpoint_refs: vec!["shared-start".into(), "shared-end".into()],
        })
        .collect::<Vec<_>>();
    let roles = endpoint_roles(&reads);
    for (index, sketch) in sketches.iter().enumerate() {
        assert_eq!(
            roles_at(
                &roles,
                (sketch, "shared-start"),
                FinitePoint2::new(Point2::new(0.0, 0.0)).expect("start"),
                0.0
            ),
            vec![EntityRole {
                of: entity_id(&format!("curve-{index}")),
                role: DefiningRole::Start
            }]
        );
        assert_eq!(
            roles_at(
                &roles,
                (sketch, "shared-end"),
                FinitePoint2::new(Point2::new(1.0, 0.0)).expect("end"),
                0.0
            ),
            vec![EntityRole {
                of: entity_id(&format!("curve-{index}")),
                role: DefiningRole::End
            }]
        );
    }
}

/// Two lines whose endpoint records no point entity of the sketch carries,
/// as a block instance's placed curves name the points of the block
/// definition, end at points the design states: one point for the shared
/// record, the end of each line that names it, and a CADIR write carries
/// each line's endpoint records.
#[test]
fn endpoint_records_without_point_entities_are_stated_as_points() {
    let mut ir = fixture();
    for (name, start, end, refs) in [
        ("p", [0.0, 0.0], [2.0, 0.0], ["first", "corner"]),
        ("q", [2.0, 0.0], [2.0, 1.0], ["corner", "last"]),
    ] {
        add_entity(
            &mut ir,
            name,
            Geometry::Line {
                start: Point2::new(start[0], start[1]),
                end: Point2::new(end[0], end[1]),
            },
            false,
        );
        ir.entities.last_mut().expect("line").endpoint_refs =
            Vec::from(refs.map(|name| format!("inventor:pmdc:point#{name}")));
    }
    run(&mut ir);
    let corner = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| {
            entity
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("inventor:pmdc:point#corner")
        })
        .collect::<Vec<_>>();
    let [corner] = corner.as_slice() else {
        panic!("one point carries the shared record: {corner:#?}");
    };
    assert_eq!(
        corner.definition,
        EntityDefinition::Free(PlanarCurve::Point(
            FinitePoint2::new(Point2::new(2.0, 0.0)).expect("point")
        ))
    );
    assert_eq!(
        corner.roles,
        vec![
            EntityRole {
                of: entity_id("p"),
                role: DefiningRole::End
            },
            EntityRole {
                of: entity_id("q"),
                role: DefiningRole::Start
            },
        ]
    );
    assert_eq!(ir.design.sketch_entities.len(), 5);
}

#[test]
fn decoded_open_spline_carries_both_endpoint_records() {
    let entities = crate::test_support::sketch_curves::open_cubic_entities();
    let sources = cadmpeg_core::decode::unique_index(entities.iter().map(|entity| {
        (
            (
                entity.identity.segment_token.as_str(),
                entity.identity.record_ordinal,
            ),
            entity,
        )
    }));
    let geometry =
        crate::sketch::read_geometry(&entities[2], &sources).expect("decoded spline geometry");
    let refs = crate::sketch::entity_endpoint_refs(&entities[2], &sources);
    let [start, end] = refs.as_slice() else {
        panic!("the spline record names both ends");
    };
    let curve = entity_id("spline");
    let mut ir = fixture();
    ir.entities.push(crate::sketch::read::ReadEntity {
        id: curve.clone(),
        sketch: sketch_id(),
        curve: geometry,
        construction: false,
        native_ref: None,
        endpoint_refs: refs.clone(),
    });
    run(&mut ir);
    for (reference, role, position) in [
        (start, DefiningRole::Start, Point2::new(0.0, 0.0)),
        (end, DefiningRole::End, Point2::new(20.0, 0.0)),
    ] {
        let point = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| {
                entity
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str)
                    == Some(reference.as_str())
            })
            .expect("point for the decoded record");
        assert_eq!(
            point.definition,
            EntityDefinition::Free(PlanarCurve::Point(
                FinitePoint2::new(position).expect("finite endpoint")
            ))
        );
        assert_eq!(
            point.roles,
            [EntityRole {
                of: curve.clone(),
                role
            }]
        );
    }
}

#[test]
fn conflicting_endpoint_positions_keep_the_unstated_role_charged() {
    let mut ir = fixture();
    for (name, start, end, refs) in [
        ("a", 0.0, 2.0, ["first", "shared"]),
        ("b", 3.0, 4.0, ["shared", "last"]),
    ] {
        add_entity(
            &mut ir,
            name,
            Geometry::Line {
                start: Point2::new(start, 0.0),
                end: Point2::new(end, 0.0),
            },
            false,
        );
        ir.entities.last_mut().expect("line").endpoint_refs =
            Vec::from(refs.map(|name| format!("inventor:pmdc:point#{name}")));
    }
    run(&mut ir);
    let shared = ir
        .design
        .sketch_entities
        .iter()
        .find(|point| {
            point
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some("inventor:pmdc:point#shared")
        })
        .expect("shared point");
    assert_eq!(
        shared.roles,
        [EntityRole {
            of: entity_id("a"),
            role: DefiningRole::End
        }]
    );
    assert!(!shared.roles.iter().any(|role| role.of == entity_id("b")));
}

#[test]
fn repeated_block_placements_restate_both_pairs_of_ends() {
    let mut ir = fixture();
    ir.entities = crate::sketch::tests::repeated_blocks::repeated_block_lines(&sketch_id());
    assert_eq!(ir.entities.len(), 2);
    assert_eq!(ir.entities[0].endpoint_refs, ir.entities[1].endpoint_refs);
    run(&mut ir);
    assert_eq!(ir.design.sketch_entities.len(), 6);
    for (curve, start) in ir.entities.iter().zip([0.0, 10.0]) {
        for ((role, u), record) in [
            (DefiningRole::Start, start),
            (DefiningRole::End, start + 5.0),
        ]
        .into_iter()
        .zip(&curve.endpoint_refs)
        {
            let point = ir
                .design
                .sketch_entities
                .iter()
                .find(|point| {
                    point
                        .roles
                        .iter()
                        .any(|held| held.of == curve.id && held.role == role)
                })
                .expect("placed endpoint");
            assert_eq!(point.roles.len(), 1);
            assert_eq!(
                point
                    .native_ref
                    .as_ref()
                    .map(cadmpeg_ir::ids::Identity::as_str),
                Some(record.as_str())
            );
            assert!(
                matches!(&point.definition, EntityDefinition::Free(PlanarCurve::Point(at)) if at.u == u && at.v == 0.0)
            );
        }
    }
}

#[test]
fn a_circle_center_record_states_the_center_role_of_its_point() {
    let mut ir = fixture();
    let length = |value| Length::new(value).unwrap();
    let angle = |value| Angle::new(value).unwrap();
    add_entity(
        &mut ir,
        "circle",
        Geometry::Circle {
            center: Point2::new(2.0, 1.0),
            radius: length(1.0),
        },
        false,
    );
    add_entity(
        &mut ir,
        "arc",
        Geometry::Arc {
            center: Point2::new(5.0, 0.0),
            radius: length(1.0),
            start_angle: angle(0.0),
            end_angle: angle(1.0),
        },
        false,
    );
    add_entity(
        &mut ir,
        "center",
        Geometry::Point {
            position: Point2::new(2.0, 1.0),
        },
        false,
    );
    add_entity(
        &mut ir,
        "beside",
        Geometry::Point {
            position: Point2::new(5.5, 0.0),
        },
        false,
    );
    let entities = ir.entities.clone();
    let center = |name: &str, curve: &str, point: &str| {
        crate::sketch::read::design_constraint(
            &crate::sketch::read::PendingConstraint {
                decision: crate::sketch::read::RelationDecision::Native {
                    native_kind: cadmpeg_core::text::NonBlankString::new(
                        crate::sketch::read::CIRCLE_CENTER_KIND,
                    )
                    .expect("kind"),
                    native_state: None,
                    native_flags: None,
                    entities: vec![entity_id(curve), entity_id(point)],
                    parameter: None,
                    operands: Vec::new(),
                },
                orientation: None,
                id: cadmpeg_ir::design::ids::SketchConstraintId::mint(format!(
                    "inventor:design:sketch-constraint#{name}"
                ))
                .expect("id"),
                sketch: sketch_id(),
                native_ref: format!("inventor:pmdc:constraint#{name}"),
            },
            &entities,
            &BTreeMap::new(),
            &BTreeMap::new(),
        )
    };
    let constraints = vec![
        center("bound", "circle", "center"),
        center("beside", "arc", "beside"),
        center("concentric", "circle", "arc"),
    ];
    let held = ["arc", "beside", "center", "circle"]
        .map(|name| format!("inventor:pmdc:entity#{name}"))
        .into_iter()
        .chain(
            ["bound", "beside", "concentric"]
                .map(|name| format!("inventor:pmdc:constraint#{name}")),
        )
        .chain(["inventor:pmdc:sketch#test".to_owned()])
        .map(|native| {
            cadmpeg_ir::native::NativeRecord::new(
                cadmpeg_ir::ids::Identity::new(&native).expect("native id"),
                serde_json::Map::new(),
            )
            .expect("native record")
        })
        .collect::<Vec<_>>();
    ir.document
        .native
        .namespace_any_mut(cadmpeg_ir::codec_id!("inventor"))
        .arenas_mut()
        .insert(cadmpeg_core::nonblank_literal!("records"), held);
    let losses = project_reads(&mut ir, constraints, |_| {});

    let point = |name: &str| {
        ir.design
            .sketch_entities
            .iter()
            .find(|entity| entity.id == entity_id(name))
            .expect("point entity")
    };
    assert_eq!(
        point("center").roles,
        [EntityRole {
            of: entity_id("circle"),
            role: DefiningRole::Center,
        }]
    );
    assert!(point("beside").roles.is_empty());
    let kept = ir
        .design
        .sketch_constraints
        .iter()
        .map(|constraint| {
            constraint
                .id
                .as_str()
                .rsplit('#')
                .next()
                .unwrap()
                .to_owned()
        })
        .collect::<Vec<_>>();
    assert_eq!(kept, ["beside", "concentric"]);
    assert!(ir
        .design
        .sketch_constraints
        .iter()
        .all(|constraint| matches!(constraint.relation, SketchRelation::Native { .. })));
    assert_eq!(
        losses
            .iter()
            .filter(|loss| loss.code.local_code() == "sketch.design-constraint-native")
            .count(),
        2
    );
    let findings = cadmpeg_ir::validate::validate_neutral(&ir)
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "{findings:?}");
}
