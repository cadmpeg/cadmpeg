// SPDX-License-Identifier: Apache-2.0
use super::*;
use cadmpeg_core::decode::{DecodeArena, DecodePolicy};
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ops::datum::DatumElement;
use cadmpeg_ir::design::ops::sketch::{PlanarCurve, SketchRelation};
use cadmpeg_ir::design::selection::{PickTarget, Picks};
use cadmpeg_ir::features::datums::{DatumPointConstruction, SketchPointSelection};
use cadmpeg_ir::features::evaluation::FeatureEvaluation;
use cadmpeg_ir::features::geometry::FinitePoint3;
use cadmpeg_ir::features::selections::DistinctMembers;
use cadmpeg_ir::features::{
    Feature, FeatureContent, FeatureDefinition, FeatureId, SketchFeatureBinding,
};
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::report::check::Check;
use cadmpeg_ir::scalar::{Angle, Length};
use cadmpeg_ir::sketches::{SketchEntityId, SketchId, SketchPlacement};

fn feature(operation: LegacyOperation, name: &str) -> Feature {
    Feature {
        product_definition: None,
        id: FeatureId::mint(format!("inventor:design:feature#{name}")).expect("id"),
        ordinal: 0,
        name: Some(name.into()),
        suppressed: None,
        dependencies: DistinctMembers::default(),
        source_properties: BTreeMap::default(),
        source_tag: None,
        source_text: None,
        source_content: FeatureContent::default(),
        evaluation: FeatureEvaluation::from_definition(FeatureDefinition::Operation(operation)),
        native_ref: Some(format!("inventor:pmdc:{name}#test")),
    }
}

fn sketch_id() -> SketchId {
    SketchId::mint("inventor:design:sketch#test").expect("id")
}

fn entity_id(name: &str) -> SketchEntityId {
    SketchEntityId::mint(format!("inventor:design:entity#{name}")).expect("id")
}

fn fixture() -> CadIr {
    let mut ir = crate::test_support::root_part_ir();
    ir.model.features.push(feature(
        LegacyOperation::Sketch {
            sketch: SketchFeatureBinding::Planar(Some(sketch_id())),
        },
        "sketch",
    ));
    ir.model.sketches.push(cadmpeg_ir::sketches::Sketch {
        id: sketch_id(),
        name: Some("Profile".into()),
        configuration: None,
        visible: None,
        placement: SketchPlacement::try_resolved(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
        )
        .expect("placement"),
        profiles: cadmpeg_ir::sketches::SketchProfiles::default(),
        native_ref: Some("inventor:pmdc:sketch#test".into()),
    });
    ir
}

fn add_entity(ir: &mut CadIr, name: &str, geometry: Geometry, construction: bool) {
    ir.model.sketch_entities.push(
        cadmpeg_ir::sketches::SketchEntity::new(
            entity_id(name),
            sketch_id(),
            geometry.try_into().expect("geometry"),
        )
        .with_construction(construction)
        .with_native_ref(Some(format!("inventor:pmdc:entity#{name}"))),
    );
}

fn read_entity(entity: &cadmpeg_ir::sketches::SketchEntity) -> crate::sketch::read::ReadEntity {
    use cadmpeg_ir::sketches::SketchGeometryDefinition as Definition;
    let curve = match entity.geometry.definition() {
        Definition::Point { position } => {
            crate::sketch::read::ReadCurve::geometric(PlanarCurve::Point(*position))
        }
        Definition::Line { start, end } => {
            crate::sketch::read::ReadCurve::geometric(PlanarCurve::Line {
                start: *start,
                end: *end,
            })
        }
        Definition::Circle { center, radius } => {
            crate::sketch::read::ReadCurve::geometric(PlanarCurve::Circle {
                center: *center,
                radius: *radius,
            })
        }
        Definition::Arc {
            center,
            radius,
            start_angle,
            end_angle,
        } => crate::sketch::read::ReadCurve::geometric(PlanarCurve::Arc {
            center: *center,
            radius: *radius,
            start: *start_angle,
            end: *end_angle,
        }),
        Definition::Nurbs { curve } => {
            crate::sketch::read::ReadCurve::geometric(PlanarCurve::Nurbs(curve.clone()))
        }
        Definition::Native { native_kind } => {
            crate::sketch::read::ReadCurve::native(native_kind.clone())
        }
        _ => panic!("fixture geometry has no planar curve"),
    };
    crate::sketch::read::ReadEntity {
        id: entity.id().clone(),
        sketch: entity.sketch.clone(),
        curve,
        construction: entity.construction,
        native_ref: entity.native_ref.clone(),
        endpoint_refs: entity.endpoint_refs.clone(),
    }
}

fn reads_of(
    sketches: &[cadmpeg_ir::sketches::Sketch],
    entities: &[cadmpeg_ir::sketches::SketchEntity],
    constraints: &[cadmpeg_ir::sketches::SketchConstraint],
) -> crate::sketch::read::SketchReads {
    let kinds = BTreeMap::new();
    crate::sketch::read::SketchReads {
        sketches: sketches
            .iter()
            .map(|sketch| crate::sketch::read::ReadSketch {
                id: sketch.id.clone(),
                name: sketch.name.clone(),
                frame: sketch
                    .placement
                    .resolved()
                    .and_then(|(origin, normal, u_axis)| {
                        crate::sketch::read::frame_value(origin, normal, u_axis)
                    }),
                native_ref: sketch.native_ref.clone(),
            })
            .collect(),
        entities: entities.iter().map(read_entity).collect(),
        constraints: constraints
            .iter()
            .map(|constraint| crate::sketch::read::ReadConstraint {
                design: super::constraints::project(constraint, &kinds, entities),
                loss: super::constraints::loss(constraint, &kinds),
            })
            .collect(),
    }
}

fn run(ir: &mut CadIr) {
    let model = ir.model.clone();
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    let reads = reads_of(
        &model.sketches,
        &model.sketch_entities,
        &model.sketch_constraints,
    );
    crate::design_v11::project_history(&ctx, ir, &BTreeMap::default(), false).expect("history");
    project(&ctx, ir, &reads).expect("sketches");
    cadmpeg_ir::design::projection::name_sketch_owners(&mut ir.design, "inventor");
    crate::design_v11::datums::project(&ctx, ir).expect("datums");
    assert_eq!(ir.model, model);
    assert_eq!(
        ir.design
            .features
            .iter()
            .find(|item| item.id == model.features[0].id)
            .expect("feature")
            .definition
            .operation,
        FeatureOperation::Sketch(sketch_id())
    );
    assert_eq!(ir.design.sketches[0].owner, model.features[0].id);
    assert_eq!(
        ir.design.sketches[0].native_ref,
        model.sketches[0].native_ref
    );
}

#[test]
fn native_relation_states_each_record_once_in_stored_order() {
    let mut ir = fixture();
    for name in ["first", "second"] {
        add_entity(
            &mut ir,
            name,
            Geometry::Point {
                position: Point2::new(0.0, 0.0),
            },
            false,
        );
    }
    ir.model.sketch_constraints.push(
        json::from_value(cadmpeg_core::json!({
            "id":"inventor:design:constraint#native", "sketch":sketch_id(),
            "definition":{"kind":"native", "native_kind":"spline_point", "native_properties":{},
                "entities":[entity_id("first"),entity_id("second")],
                "operands":[
                    {"native_kind":"record_reference", "native_ref":"inventor:pmdc:entity#second"},
                    {"native_kind":"record_reference", "native_ref":"inventor:pmdc:entity#first"}
                ]}
        }))
        .expect("constraint"),
    );
    run(&mut ir);
    let SketchRelation::Native { operands, .. } = &ir.design.sketch_constraints[0].relation else {
        panic!("native relation");
    };
    assert_eq!(
        operands,
        &vec![
            cadmpeg_ir::design::ops::sketch::Operand::Entity(entity_id("second")),
            cadmpeg_ir::design::ops::sketch::Operand::Entity(entity_id("first")),
        ]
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
    ir.model.sketch_constraints.push(
        json::from_value(cadmpeg_core::json!({
            "id":"inventor:design:constraint#horizontal", "sketch":sketch_id(),
            "definition":{"kind":"horizontal", "entity":entity_id("a")}
        }))
        .expect("constraint"),
    );
    run(&mut ir);
    assert_eq!(ir.design.sketch_constraints.len(), 1);
    assert_eq!(
        ir.design.sketch_constraints[0].id,
        ir.model.sketch_constraints[0].id
    );
    assert_eq!(ir.design.sketch_constraints[0].sketch, sketch_id());
    assert_eq!(
        ir.design.sketch_constraints[0].relation,
        SketchRelation::Horizontal {
            a: cadmpeg_ir::design::ops::sketch::Operand::Entity(entity_id("a")),
            b: None,
        }
    );
    assert_eq!(ir.design.sketch_entities.len(), 4);
    for (source, target) in ir
        .model
        .sketch_entities
        .iter()
        .zip(&ir.design.sketch_entities)
    {
        assert_eq!(&target.id, source.id());
        assert_eq!(target.sketch, sketch_id());
        let Geometry::Line { start, end } = source.geometry.definition() else {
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
fn arc_circle_and_point_keep_geometry_and_sketch_point_datum() {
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
    ir.model.features.push(feature(
        LegacyOperation::DatumPoint {
            position: FinitePoint3::new(Point3::new(2.0, 3.0, 0.0)).expect("point"),
            construction: Some(Box::new(DatumPointConstruction::SketchPoint {
                point: SketchPointSelection::Planar {
                    sketch: sketch_id(),
                    point: entity_id("point"),
                    native: "inventor:pmdc:entity#point".into(),
                },
            })),
        },
        "datum",
    ));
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
    let FeatureOperation::Datum(datum) = &ir
        .design
        .features
        .iter()
        .find(|item| item.id == ir.model.features[1].id)
        .expect("datum")
        .definition
        .operation
    else {
        panic!("datum")
    };
    let DatumElement::Points(points) = &datum.element else {
        panic!("points")
    };
    let cadmpeg_ir::design::construction::InputReference::Picks(selection) =
        points[0].inputs[0].reference.as_ref().expect("reference")
    else {
        panic!("picks")
    };
    let Picks::Named(picks) = &selection.picks else {
        panic!("named")
    };
    assert_eq!(
        picks.as_slice()[0].target,
        PickTarget::SketchEntity(entity_id("point"))
    );
}

#[test]
fn spline_keeps_knots_poles_weights_and_periodicity() {
    let mut ir = fixture();
    let geometry: cadmpeg_ir::sketches::SketchGeometry = json::from_value(cadmpeg_core::json!({
        "kind":"nurbs", "curve": {"degree":1, "knots":[0.0,0.0,1.0,1.0],
        "poles":{"kind":"rational", "points":[
            {"point":{"u":2.0,"v":3.0},"weight":1.0},
            {"point":{"u":4.0,"v":5.0},"weight":0.5}]}, "periodic":false}
    }))
    .expect("spline");
    ir.model
        .sketch_entities
        .push(cadmpeg_ir::sketches::SketchEntity::new(
            entity_id("spline"),
            sketch_id(),
            geometry,
        ));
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
fn unread_placement_states_one_unread_support_input() {
    let mut ir = fixture();
    ir.model.sketches[0].placement = SketchPlacement::Unresolved {};
    run(&mut ir);
    let SketchPlane::Placed(frame) = &ir.design.sketches[0].plane else {
        panic!("placed")
    };
    assert!(frame.resolved.is_none());
    assert!(frame.after.is_empty());
    let [input] = frame.inputs.as_slice() else {
        panic!("one support input");
    };
    assert_eq!(input.role, None);
    assert_eq!(input.value, None);
    assert!(matches!(
        &input.reference,
        Some(InputReference::Picks(Selection {
            at: Anchor::Input,
            picks: Picks::Unread,
            native: None,
        }))
    ));
    let findings = cadmpeg_ir::validate::validate_neutral(&ir, Vec::new())
        .expect("validation")
        .findings
        .into_iter()
        .filter(|finding| finding.check == Check::Design)
        .map(|finding| finding.message)
        .collect::<Vec<_>>();
    assert!(findings.is_empty(), "{findings:?}");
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
    ir.model.sketch_entities[2].endpoint_refs = vec![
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
        ir.model
            .sketch_entities
            .last_mut()
            .expect("line")
            .endpoint_refs = Vec::from(refs.map(|name| format!("inventor:pmdc:entity#{name}")));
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
    ir.model.finalize();
    assert_check_accepts(&mut ir);
}

/// Asserts that the check finds the design of `ir` to be the projection of
/// its records.
fn assert_check_accepts(ir: &mut CadIr) {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::service();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &policy).expect("context");
    ir.native
        .namespace_mut(cadmpeg_ir::codec_id!("inventor"))
        .set_arena(
            &ctx,
            "pm_dc_features",
            Vec::<crate::feature::PmDcFeature>::new().as_slice(),
        )
        .expect("native arena");
    assert!(crate::design_v11::tests::validate_from_native(&ctx, ir)
        .expect("validation")
        .is_empty());
}

#[test]
fn the_check_accepts_a_feature_that_took_the_name_of_its_sketch() {
    let mut ir = fixture();
    ir.model.features[0].name = None;
    run(&mut ir);
    assert_eq!(ir.design.features[0].name.as_deref(), Some("Profile"));
    assert_eq!(ir.design.sketches[0].name, None);
    assert_check_accepts(&mut ir);
}

#[test]
fn endpoint_roles_keep_reference_names_in_their_own_sketch() {
    let sketches = [
        sketch_id(),
        SketchId::mint("inventor:design:sketch#other").expect("id"),
    ];
    let entities = sketches
        .iter()
        .enumerate()
        .map(|(index, sketch)| {
            cadmpeg_ir::sketches::SketchEntity::new(
                entity_id(&format!("curve-{index}")),
                sketch.clone(),
                Geometry::Line {
                    start: Point2::new(0.0, 0.0),
                    end: Point2::new(1.0, 0.0),
                }
                .try_into()
                .expect("geometry"),
            )
            .with_endpoint_refs(vec!["shared-start".into(), "shared-end".into()])
        })
        .collect::<Vec<_>>();
    let reads = entities.iter().map(read_entity).collect::<Vec<_>>();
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

/// The fields a CADIR write of `ir` names for the model sketch entity `id`:
/// none where it carries the record whole.
fn entity_charge(ir: &CadIr, id: &str) -> Vec<String> {
    use cadmpeg_ir::codec::write::{CadirEncoder, EncodeInput, Encoder};

    let plan = CadirEncoder
        .plan(EncodeInput::new(ir, None))
        .expect("the CADIR writer drops what it cannot write");
    let Some(loss) = plan.report().losses.iter().find(|loss| {
        loss.code.local_code() == "arena.omitted"
            && loss.message.contains("model arena `sketch_entities`")
    }) else {
        return Vec::new();
    };
    let (omitted, part) = loss
        .message
        .split_once(" stated in part: ")
        .unwrap_or((loss.message.as_str(), ""));
    assert!(!omitted.contains(id), "{}", loss.message);
    part.split_once(&format!("{id} ("))
        .and_then(|(_, fields)| fields.split_once(')'))
        .map(|(fields, _)| fields.split(", ").map(str::to_owned).collect())
        .unwrap_or_default()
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
        ir.model
            .sketch_entities
            .last_mut()
            .expect("line")
            .endpoint_refs = Vec::from(refs.map(|name| format!("inventor:pmdc:point#{name}")));
    }
    run(&mut ir);
    let corner = ir
        .design
        .sketch_entities
        .iter()
        .filter(|entity| entity.native_ref.as_deref() == Some("inventor:pmdc:point#corner"))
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
    for line in ["p", "q"] {
        let fields = entity_charge(&ir, entity_id(line).as_str());
        assert!(
            !fields.iter().any(|field| field == "endpoint_refs"),
            "{fields:?}"
        );
    }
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
        crate::sketch::project_geometry(&entities[2], &sources).expect("decoded spline geometry");
    let refs = crate::sketch::entity_endpoint_refs(&entities[2], &sources);
    let [start, end] = refs.as_slice() else {
        panic!("the spline record names both ends");
    };
    let curve = entity_id("spline");
    let mut ir = fixture();
    ir.model.sketch_entities.push(
        LegacyEntity::new(curve.clone(), sketch_id(), geometry).with_endpoint_refs(refs.clone()),
    );
    run(&mut ir);
    for (reference, role, position) in [
        (start, DefiningRole::Start, Point2::new(0.0, 0.0)),
        (end, DefiningRole::End, Point2::new(20.0, 0.0)),
    ] {
        let point = ir
            .design
            .sketch_entities
            .iter()
            .find(|entity| entity.native_ref.as_ref() == Some(reference))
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
    assert!(!entity_charge(&ir, curve.as_str())
        .iter()
        .any(|field| field == "endpoint_refs"));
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
        ir.model
            .sketch_entities
            .last_mut()
            .expect("line")
            .endpoint_refs = Vec::from(refs.map(|name| format!("inventor:pmdc:point#{name}")));
    }
    run(&mut ir);
    let shared = ir
        .design
        .sketch_entities
        .iter()
        .find(|point| point.native_ref.as_deref() == Some("inventor:pmdc:point#shared"))
        .expect("shared point");
    assert_eq!(
        shared.roles,
        [EntityRole {
            of: entity_id("a"),
            role: DefiningRole::End
        }]
    );
    assert!(!entity_charge(&ir, entity_id("a").as_str())
        .iter()
        .any(|field| field == "endpoint_refs"));
    assert!(entity_charge(&ir, entity_id("b").as_str())
        .iter()
        .any(|field| field == "endpoint_refs"));
}

#[test]
fn repeated_block_placements_restate_both_pairs_of_ends() {
    let mut ir = fixture();
    ir.model.sketch_entities =
        crate::sketch::tests::repeated_blocks::repeated_block_lines(&sketch_id());
    assert_eq!(ir.model.sketch_entities.len(), 2);
    assert_eq!(
        ir.model.sketch_entities[0].endpoint_refs,
        ir.model.sketch_entities[1].endpoint_refs
    );
    run(&mut ir);
    assert_eq!(ir.design.sketch_entities.len(), 6);
    for (curve, start) in ir.model.sketch_entities.iter().zip([0.0, 10.0]) {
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
                        .any(|held| &held.of == curve.id() && held.role == role)
                })
                .expect("placed endpoint");
            assert_eq!(point.roles.len(), 1);
            assert_eq!(point.native_ref.as_ref(), Some(record));
            assert!(
                matches!(&point.definition, EntityDefinition::Free(PlanarCurve::Point(at)) if at.u == u && at.v == 0.0)
            );
        }
        assert!(!entity_charge(&ir, curve.id().as_str())
            .iter()
            .any(|field| field == "endpoint_refs"));
    }
}
