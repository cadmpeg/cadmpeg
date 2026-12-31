use crate::test_support::read_entity;
use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::ids::mint;
use std::collections::HashMap;

use crate::feature::maps::{ProfileRead, RegionRead};
use crate::sketch::read::{CurveUse, PlaneFrame, ReadCurve, ReadEntity, ReadSketch};
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::regions::TrimmedBoundaryUse;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::DirectedParameterRange;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::{Angle, PositiveLength};

use super::{edge_name, EdgeName, LoopCurve, ProfileBody, ProfileEdge, ProfileIndex, ProfileWire};
use crate::feature::{
    PmDcEntityStyleLinkPayload, PmDcKernelEntityLink, PmDcKernelEntityLinkPayload,
    ENTITY_STYLE_LINK_TYPE,
};
use crate::label::PmDcLinkedHeader;
use crate::pmdc::class_offsets::KERNEL_ENTITY_LINK_TYPE;
use crate::pmdc::PmDcReference;
use crate::record_identity::{Located, RecordTypeId};
use crate::sketch::PmDcSketchEntity;

const NAMING_TYPE: u32 = 38;
const SKETCH_ORDINAL: u32 = 2;
const BODY_ORDINAL: u32 = 30;

fn naming_values(
    naming_type: i64,
    associative_id: i64,
    topology: i64,
) -> Vec<Option<AttributeValue>> {
    let mut values = vec![
        Some(AttributeValue::Reference("sat:brep:entity#-1".into())),
        Some(AttributeValue::Integer(-1)),
        Some(AttributeValue::Reference("sat:brep:entity#-1".into())),
        Some(AttributeValue::Reference("sat:brep:entity#-1".into())),
        Some(AttributeValue::Reference("sat:brep:entity#9".into())),
    ];
    values.extend(
        [naming_type, 0, associative_id, 0, topology]
            .map(|value| Some(AttributeValue::Integer(value))),
    );
    values
}

fn sketch_id() -> SketchId {
    mint::<SketchId>("inventor:design:sketch#segment-2")
}

fn point(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).expect("point")
}

fn entity(ordinal: u32, curve: PlanarCurve) -> ReadEntity {
    ReadEntity {
        native_ref: Some(format!("inventor:pmdc:sketch-entity#segment-{ordinal}")),
        ..read_entity(
            format!("inventor:design:sketch-entity#segment-{ordinal}"),
            sketch_id(),
            ReadCurve::geometric(curve),
        )
    }
}

#[track_caller]
fn regions_of(profile: ProfileRead) -> Vec<RegionRead> {
    let ProfileRead::Regions { regions, .. } = profile else {
        panic!("profile regions");
    };
    regions
}

fn square_with_hole() -> (ReadSketch, Vec<ReadEntity>) {
    let corners = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)];
    let mut entities = (0..4)
        .map(|side| {
            let (start, end) = (corners[side], corners[(side + 1) % 4]);
            entity(
                11 + u32::try_from(side).expect("side fits"),
                PlanarCurve::Line {
                    start: point(start.0, start.1),
                    end: point(end.0, end.1),
                },
            )
        })
        .collect::<Vec<_>>();
    entities.push(entity(
        15,
        PlanarCurve::Circle {
            center: point(10.0, 10.0),
            radius: PositiveLength::new(3.0).expect("radius"),
        },
    ));
    let uses = |range: std::ops::Range<usize>| {
        entities[range]
            .iter()
            .map(|entity| CurveUse {
                entity: entity.id.clone(),
                reversed: false,
            })
            .collect::<Vec<_>>()
    };
    let axes = PlaneFrame::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("placement");
    let sketch = ReadSketch {
        id: sketch_id(),
        owner: mint::<cadmpeg_ir::design::ids::FeatureId>("inventor:design:feature#sketch-owner"),
        name: None,
        frame: cadmpeg_ir::design::construction::FrameValue::from_normal_and_u_axis(
            axes.origin,
            axes.normal.into(),
            axes.u_axis.into(),
        ),
        axes,
        profiles: vec![uses(0..4), uses(4..5)],
        native_ref: Some("inventor:pmdc:sketch#segment-2".into()),
    };
    (sketch, entities)
}

fn edge(associative_id: i64, start: (f64, f64), end: (f64, f64)) -> ProfileEdge {
    ProfileEdge {
        spline: None,
        name: Some(EdgeName {
            naming_type: i64::from(NAMING_TYPE),
            associative_id,
        }),
        start: Point3::new(start.0, start.1, 0.0),
        end: Point3::new(end.0, end.1, 0.0),
        middle: None,
    }
}

fn edge_through(
    associative_id: i64,
    start: (f64, f64),
    middle: (f64, f64),
    end: (f64, f64),
) -> ProfileEdge {
    ProfileEdge {
        spline: None,
        middle: Some(Point3::new(middle.0, middle.1, 0.0)),
        ..edge(associative_id, start, end)
    }
}

pub(super) fn kernel_link(ordinal: u32, entity_id: u32) -> PmDcKernelEntityLink {
    Located::new(
        PmDcKernelEntityLinkPayload {
            save_version_major: 22,
            header_value: 0,
            header_id: 0,
            selection_source: 0,
            state: 4,
            body: PmDcReference::new(BODY_ORDINAL + 1, true).expect("body reference"),
            entity_id,
            entity_type: NAMING_TYPE,
        },
        RecordTypeId::from_bytes(KERNEL_ENTITY_LINK_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        ordinal,
    )
}

fn profile_body(square_start: (f64, f64)) -> ProfileBody {
    ProfileBody {
        segment_token: cadmpeg_ir::identity_key!("segment"),
        record_ordinal: BODY_ORDINAL,
        wires: vec![
            ProfileWire {
                key: 7,
                edges: vec![
                    edge(1, square_start, (20.0, 0.0)),
                    edge(2, (20.0, 0.0), (20.0, 20.0)),
                    edge(3, (20.0, 20.0), (0.0, 20.0)),
                    edge(4, (0.0, 20.0), (0.0, 0.0)),
                ],
            },
            ProfileWire {
                key: 8,
                edges: vec![
                    edge(5, (13.0, 10.0), (7.0, 10.0)),
                    edge(5, (7.0, 10.0), (13.0, 10.0)),
                ],
            },
        ],
    }
}

fn index<'a>(
    bodies: &'a [ProfileBody],
    links: &'a [PmDcKernelEntityLink],
    entities: &'a [ReadEntity],
) -> ProfileIndex<'a> {
    let mut index = ProfileIndex::new(bodies, links, &[], &[], entities);
    index.curves = (1..=8)
        .map(|id| {
            (
                ("segment", SKETCH_ORDINAL, id),
                Some(format!("inventor:design:sketch-entity#segment-{}", 10 + id)),
            )
        })
        .collect::<HashMap<_, _>>();
    index
}

#[test]
fn a_profile_face_loop_uses_its_body_key_and_custom_edge_names() {
    use cadmpeg_asm::brep::{records::BodyNativeKey, AsmBrep};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::attributes::{AttributeTarget, SourceAttribute};
    use cadmpeg_ir::topology::{
        Coedge, Edge, EdgeCarrier, Face, FaceLoops, Loop, LoopBoundary, LoopRing, Region, Sense,
        Shell, Vertex,
    };

    let id = |index| format!("inventor:brep:entity#{index}");
    let mut brep = AsmBrep::default();
    brep.regions.push(Region::new(
        id(2).try_into().expect("synthetic identity"),
        id(1).try_into().expect("synthetic identity"),
        vec![id(3).try_into().expect("synthetic identity")],
    ));
    brep.shells.push(Shell::new(
        id(3).try_into().expect("synthetic identity"),
        id(2).try_into().expect("synthetic identity"),
    ));
    brep.faces.push(Face::new(
        id(4).try_into().expect("synthetic identity"),
        id(3).try_into().expect("synthetic identity"),
        id(6).try_into().expect("synthetic identity"),
        Sense::Forward,
        FaceLoops::Classified {
            outer: id(5).try_into().expect("synthetic identity"),
            inner: vec![],
        },
    ));
    brep.loops.push(Loop {
        id: id(5).try_into().expect("synthetic identity"),
        face: id(4).try_into().expect("synthetic identity"),
        boundary: LoopBoundary::Ring(
            LoopRing::new(
                (21..25)
                    .map(|i| id(i).try_into().expect("synthetic identity"))
                    .collect(),
                vec![],
            )
            .expect("synthetic profile fixture"),
        ),
    });
    let points = [(0.0, 0.0), (20.0, 0.0), (20.0, 20.0), (0.0, 20.0)];
    for (i, (x, y)) in (0..4).zip(points) {
        brep.points.push(
            json::from_value(cadmpeg_core::json!({
                "id": id(41+i), "position": {"x": x, "y": y, "z": 0.0}
            }))
            .expect("synthetic profile fixture"),
        );
        brep.vertices.push(Vertex::new(
            id(31 + i).try_into().expect("synthetic identity"),
            id(41 + i).try_into().expect("synthetic identity"),
        ));
        brep.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                id(31 + i).try_into().expect("synthetic identity"),
                id(31 + (i + 1) % 4).try_into().expect("synthetic identity"),
            )),
            ..Edge::new(
                id(11 + i).try_into().expect("synthetic identity"),
                EdgeCarrier::unbounded(None),
            )
        });
        brep.coedges.push(Coedge::new(
            id(21 + i).try_into().expect("synthetic identity"),
            id(5).try_into().expect("synthetic identity"),
            id(11 + i).try_into().expect("synthetic identity"),
            id(21 + i).try_into().expect("synthetic identity"),
            Sense::Forward,
        ));
        let mut values = naming_values(i64::from(NAMING_TYPE), i64::from(i + 1), 2);
        values.splice(
            5..5,
            [
                Some(AttributeValue::String("INV_NMX_GEN_TAG".into())),
                Some(AttributeValue::Integer(1)),
            ],
        );
        brep.attributes.push(SourceAttribute {
            values,
            ..SourceAttribute::new(
                format!("inventor:brep:attribute#{}", 51 + i)
                    .try_into()
                    .expect("synthetic profile fixture"),
                AttributeTarget::Edge(id(11 + i).try_into().expect("synthetic identity")).into(),
                super::CUSTOM_NAMING_ATTRIBUTE.into(),
            )
        });
    }
    brep.attributes.push(SourceAttribute {
        values: vec![Some(AttributeValue::Integer(0)); 5]
            .into_iter()
            .chain([Some(AttributeValue::String("other_family".into()))])
            .collect(),
        ..SourceAttribute::new(
            "inventor:brep:attribute#60"
                .try_into()
                .expect("synthetic identity"),
            AttributeTarget::Edge(id(11).try_into().expect("synthetic identity")).into(),
            super::CUSTOM_NAMING_ATTRIBUTE.into(),
        )
    });
    brep.body_native_keys.push(BodyNativeKey {
        source_namespace: cadmpeg_asm::brep::records::identity::NativeRecordNamespace::new(
            cadmpeg_asm::asm_format!("inventor"),
        ),
        record_index: 1,
        body: id(1).try_into().expect("synthetic identity"),
        body_ordinal: 0,
        source_brep: None,
        asm_body_key: Some(7),
    });
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service())
        .expect("synthetic profile fixture");
    let (wires, incomplete) =
        super::profile_wires(&ctx, &brep, None).expect("synthetic profile fixture");
    assert_eq!(incomplete, super::IncompleteWires::default());
    assert_eq!(wires, vec![profile_body((0.0, 0.0)).wires.remove(0)]);
    let popped = brep.coedges.pop().expect("coedge");
    let (wires, incomplete) =
        super::profile_wires(&ctx, &brep, None).expect("synthetic profile fixture");
    assert_eq!(incomplete.missing_coedges, 1);
    assert_eq!(incomplete.missing_vertices, 0);
    assert_eq!(wires.len(), 1);
    assert_eq!(wires[0].key, 7);
    assert!(wires[0].edges.is_empty());

    brep.coedges.push(popped);
    brep.vertices.pop();
    let (wires, incomplete) =
        super::profile_wires(&ctx, &brep, None).expect("synthetic profile fixture");
    assert_eq!(incomplete.missing_coedges, 0);
    assert_eq!(incomplete.missing_vertices, 1);
    assert_eq!(wires.len(), 1);
    assert_eq!(wires[0].key, 7);
    assert!(wires[0].edges.is_empty());
}

#[test]
fn custom_edge_names_restore_a_selected_loop_that_the_sketch_table_lacks() {
    let (mut sketch, entities) = square_with_hole();
    sketch.profiles = Vec::new();
    let mut body = profile_body((0.0, 0.0));
    for (offset, edge) in body.wires[0].edges.iter_mut().enumerate() {
        let associative_id = i64::try_from(offset + 1).expect("fixture id");
        let mut values = naming_values(i64::from(NAMING_TYPE), associative_id, 2);
        values.splice(
            5..5,
            [
                Some(AttributeValue::String("INV_NMX_GEN_TAG".into())),
                Some(AttributeValue::Integer(1)),
            ],
        );
        edge.name = edge_name(super::CUSTOM_NAMING_ATTRIBUTE, &values);
    }
    let bodies = [body];
    let links = [kernel_link(20, 7)];
    let index = index(&bodies, &links, &entities);
    let profile = index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20],
            super::ProfileMode::Regions,
        )
        .expect("selected square resolves");
    let regions = regions_of(profile);
    let [RegionRead::Loops { outer, holes, .. }] = regions.as_slice() else {
        panic!("one loop")
    };
    assert!(holes.is_empty());
    assert_eq!(
        outer,
        &entities[..4]
            .iter()
            .map(|entity| entity.id.clone())
            .collect::<Vec<_>>()
    );
}

#[test]
fn a_region_selection_inside_another_region_is_a_face_of_its_own() {
    let (sketch, entities) = square_with_hole();
    let bodies = [profile_body((0.0, 0.0))];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let index = index(&bodies, &links, &entities);
    let profile = index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20, 21],
            super::ProfileMode::MaterialMarked(&[false, false]),
        )
        .expect("resolved profile");
    let regions = regions_of(profile);
    assert_eq!(
        regions.as_slice(),
        [loop_region(&sketch, 0, &[1]), loop_region(&sketch, 1, &[])]
    );
}

#[test]
fn a_region_selection_of_two_wires_keeps_the_inner_wire_as_a_hole() {
    let (sketch, entities) = square_with_hole();
    for hole_first in [false, true] {
        let mut body = profile_body((0.0, 0.0));
        body.wires[1].key = 7;
        if hole_first {
            body.wires.reverse();
        }
        let bodies = [body];
        let links = [kernel_link(20, 7)];
        let index = index(&bodies, &links, &entities);
        let profile = index.select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20],
            super::ProfileMode::MaterialMarked(&[false]),
        );
        assert_eq!(region_list(profile), [loop_region(&sketch, 0, &[1])]);
    }
}

#[test]
fn rings_of_one_region_selection_nest_among_themselves() {
    let circle = |x: f64, radius: f64| {
        vec![LoopCurve::Circle {
            center: Point2::new(x, 0.0),
            radius: PositiveLength::new(radius).expect("a radius"),
        }]
    };
    let rings = [
        circle(0.0, 8.0),
        circle(0.0, 4.0),
        circle(0.0, 1.0),
        circle(20.0, 1.0),
        circle(6.0, 1.0),
    ];
    let mark = |selection| super::RingMark {
        selection,
        inner: false,
    };
    let marks = [mark(0), mark(0), mark(0), mark(0), mark(1)];
    assert_eq!(
        super::inner_rings(&super::ring_nesting(&rings).expect("nesting"), &marks),
        [false, true, false, false, false]
    );
}

#[test]
fn an_inner_loop_selection_is_only_a_hole_of_the_region_before_it() {
    let (sketch, entities) = square_with_hole();
    let bodies = [profile_body((0.0, 0.0))];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let index = index(&bodies, &links, &entities);
    let profile = index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20, 21],
            super::ProfileMode::MaterialMarked(&[false, true]),
        )
        .expect("resolved profile");
    let regions = regions_of(profile);
    assert_eq!(regions.as_slice(), [loop_region(&sketch, 0, &[1])]);
    assert!(index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[21],
            super::ProfileMode::MaterialMarked(&[true]),
        )
        .is_none());
    assert!(index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20, 21],
            super::ProfileMode::MaterialMarked(&[false]),
        )
        .is_none());
}

#[test]
fn an_inner_loop_belongs_to_the_innermost_region_even_when_selected_later() {
    let square = |half: f64| {
        let points = [
            Point2::new(-half, -half),
            Point2::new(half, -half),
            Point2::new(half, half),
            Point2::new(-half, half),
        ];
        (0..4)
            .map(|i| LoopCurve::Line {
                start: points[i],
                end: points[(i + 1) % 4],
            })
            .collect::<Vec<_>>()
    };
    let rings = [
        square(10.0),
        vec![LoopCurve::Circle {
            center: Point2::new(0.0, 0.0),
            radius: PositiveLength::new(1.0).expect("a radius"),
        }],
        square(5.0),
    ];
    assert_eq!(
        super::nest_marked(
            &super::ring_nesting(&rings).expect("nesting"),
            &[false, true, false]
        ),
        Some(vec![(0, vec![2]), (2, vec![1])])
    );
}

#[test]
fn a_loop_inside_another_selected_loop_is_a_hole_of_its_region() {
    let (sketch, entities) = square_with_hole();
    let bodies = [profile_body((0.0, 0.0))];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let index = index(&bodies, &links, &entities);
    let profile = index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20, 21],
            super::ProfileMode::Regions,
        )
        .expect("resolved profile");
    let regions = regions_of(profile);
    assert_eq!(regions.as_slice(), [loop_region(&sketch, 0, &[1])]);
    let disc = index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[21],
            super::ProfileMode::Regions,
        )
        .expect("resolved disc");
    let regions = regions_of(disc);
    assert_eq!(regions.as_slice(), [loop_region(&sketch, 1, &[])]);
}

fn raw_entity(ordinal: u32, sketch: u32, kind: &serde_json::Value) -> PmDcSketchEntity {
    json::from_value(cadmpeg_core::json!({
        "id": format!("inventor:pmdc:sketch-entity#segment-{ordinal}"),
        "type_id": "3bdf52ced011d0d20008ccbc0663dc09",
        "segment_token": "segment",
        "record_ordinal": ordinal,
        "save_version_major": 22,
        "header": {
            "header_value": 0,
            "header_id": 0,
            "flags": 0,
            "source_index": 0,
            "next": {"index": 0, "qualified": false},
            "context": {"index": 0, "qualified": false},
        },
        "entity_flags": 0,
        "sketch": {"index": sketch, "qualified": true},
        "kind": kind,
    }))
    .expect("raw sketch entity")
}

#[test]
fn a_block_instance_orders_curves_by_definition_link_and_bases_on_max_sketch_id() {
    let style_link = |owner_one_based: u32, associative_id: u32, entity_type: u32, at: u32| {
        Located::new(
            PmDcEntityStyleLinkPayload {
                save_version_major: 22,
                header: PmDcLinkedHeader {
                    header_value: 0,
                    header_id: 0,
                    values: [0; 2],
                    flags_extension: None,
                    owner: PmDcReference::new(owner_one_based, true).expect("owner reference"),
                    parent: PmDcReference::new(0, false).expect("null reference"),
                    next: PmDcReference::new(0, false).expect("null reference"),
                },
                value: 0,
                associative_id,
                entity_type,
            },
            RecordTypeId::from_bytes(ENTITY_STYLE_LINK_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            at,
        )
    };
    let (mut sketch, mut entities) = square_with_hole();
    let instance = raw_entity(
        16,
        SKETCH_ORDINAL + 1,
        &cadmpeg_core::json!({
            "form": "block_instance",
            "definition": {"index": 41, "qualified": true},
            "group": {"index": 0, "qualified": false},
            "masks": [0x0111, 0x00ca],
            "placement": [[1.0, 0.0, 1.0], [0.0, 1.0, 1.0], [0.0, 0.0, 1.0]],
            "value": 1,
        }),
    );
    let sketch_line = raw_entity(
        17,
        SKETCH_ORDINAL + 1,
        &cadmpeg_core::json!({
            "form": "line",
            "points": {
                "marker": 2,
                "metadata": {"values": [2, 0], "width": "u32"},
                "references": [
                    {"index": 0, "qualified": false},
                    {"index": 0, "qualified": false},
                ],
            },
            "auxiliary": [],
            "origin": [0.0, 0.0],
            "direction": [1.0, 0.0],
        }),
    );
    let circle_json = cadmpeg_core::json!({
        "form": "circle",
        "points": {
            "marker": 2,
            "metadata": {"values": [2, 0], "width": "u32"},
            "references": [
                {"index": 0, "qualified": false},
                {"index": 0, "qualified": false},
            ],
        },
        "auxiliary": [],
        "center": {"index": 41, "qualified": true},
        "radius": 0.3,
        "state": 1,
    });
    let circle_later_id = raw_entity(40, 41, &circle_json);
    let circle_earlier_id = raw_entity(41, 41, &circle_json);
    let mut placed_first = entities[4].clone();
    placed_first.id =
        crate::sketch::block_curve_id(&instance, &circle_earlier_id).expect("placed curve id");
    placed_first.native_ref = Some(circle_earlier_id.id());
    entities[4] = placed_first.clone();
    sketch.profiles = vec![
        entities[..4]
            .iter()
            .map(|entity| CurveUse {
                entity: entity.id.clone(),
                reversed: false,
            })
            .collect(),
        vec![CurveUse {
            entity: placed_first.id.clone(),
            reversed: false,
        }],
    ];
    let mut body = profile_body((0.0, 0.0));
    for edge in &mut body.wires[1].edges {
        edge.name = Some(EdgeName {
            naming_type: i64::from(NAMING_TYPE),
            associative_id: 6,
        });
    }
    let bodies = [body];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let raw = [instance, sketch_line, circle_later_id, circle_earlier_id];
    let style_links = [
        style_link(17, 2, super::BLOCK_INSTANCE_LINK_ENTITY_TYPE, 60),
        style_link(18, 5, super::CURVE_LINK_ENTITY_TYPE, 61),
        style_link(41, 20, super::CURVE_LINK_ENTITY_TYPE, 62),
        style_link(42, 10, super::CURVE_LINK_ENTITY_TYPE, 63),
    ];
    let mut index = ProfileIndex::new(&bodies, &links, &style_links, &raw, &entities);
    for id in 1..=4 {
        index.curves.insert(
            ("segment", SKETCH_ORDINAL, id),
            Some(format!("inventor:design:sketch-entity#segment-{}", 10 + id)),
        );
    }
    let profile = index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20, 21],
            super::ProfileMode::Regions,
        )
        .expect("resolved profile");
    let regions = regions_of(profile);
    assert_eq!(regions.as_slice(), [loop_region(&sketch, 0, &[1])]);
}

#[test]
fn swapped_or_shared_edge_names_fall_back_to_unique_sketch_curve_geometry() {
    let (sketch, mut entities) = square_with_hole();
    let mut body = profile_body((0.0, 0.0));
    body.wires[0].edges[0]
        .name
        .as_mut()
        .expect("name")
        .associative_id = 3;
    body.wires[0].edges[2]
        .name
        .as_mut()
        .expect("name")
        .associative_id = 1;
    body.wires[0].edges[1]
        .name
        .as_mut()
        .expect("name")
        .associative_id = 1;
    body.wires[0].edges[3]
        .name
        .as_mut()
        .expect("name")
        .associative_id = 1;
    let bodies = [body];
    let links = [kernel_link(20, 7)];
    let index_unique = index(&bodies, &links, &entities);
    assert_eq!(
        region_list(index_unique.select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20],
            super::ProfileMode::Material,
        )),
        [loop_region(&sketch, 0, &[1]), loop_region(&sketch, 1, &[])]
    );
    entities.push(entity(
        16,
        PlanarCurve::Line {
            start: point(0.0, 0.0),
            end: point(20.0, 0.0),
        },
    ));
    let index_ambiguous = index(&bodies, &links, &entities);
    assert!(index_ambiguous
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20],
            super::ProfileMode::Material,
        )
        .is_none());
}

#[test]
fn a_ring_along_parts_of_curves_is_a_trimmed_region() {
    let (sketch, mut entities) = square_with_hole();
    entities.push(entity(
        16,
        PlanarCurve::Line {
            start: point(10.0, 0.0),
            end: point(10.0, 20.0),
        },
    ));
    let bodies = [ProfileBody {
        segment_token: cadmpeg_ir::identity_key!("segment"),
        record_ordinal: BODY_ORDINAL,
        wires: vec![ProfileWire {
            key: 9,
            edges: vec![
                edge(1, (0.0, 0.0), (10.0, 0.0)),
                edge(6, (10.0, 0.0), (10.0, 20.0)),
                edge(3, (10.0, 20.0), (0.0, 20.0)),
                edge(4, (0.0, 20.0), (0.0, 0.0)),
            ],
        }],
    }];
    let links = [kernel_link(20, 9)];
    let index = index(&bodies, &links, &entities);
    let profile = index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20],
            super::ProfileMode::Regions,
        )
        .expect("resolved profile");
    let regions = regions_of(profile);
    let boundary_use = |ordinal: u32, range: [f64; 2]| TrimmedBoundaryUse {
        entity: SketchEntityId::mint(format!("inventor:design:sketch-entity#segment-{ordinal}"))
            .expect("entity id"),
        parameter_range: DirectedParameterRange::new(range).expect("range"),
        reversed: false,
    };
    assert_eq!(
        regions.as_slice(),
        [RegionRead::Trimmed {
            outer: vec![
                boundary_use(11, [0.0, 0.5]),
                boundary_use(16, [0.0, 1.0]),
                boundary_use(13, [0.5, 1.0]),
                boundary_use(14, [0.0, 1.0]),
            ],
            holes: Vec::new(),
        }]
    );
}

fn boundary_use(ordinal: u32, range: [f64; 2], reversed: bool) -> TrimmedBoundaryUse {
    TrimmedBoundaryUse {
        entity: SketchEntityId::mint(format!("inventor:design:sketch-entity#segment-{ordinal}"))
            .expect("entity id"),
        parameter_range: DirectedParameterRange::new(range).expect("range"),
        reversed,
    }
}

fn trimmed_boundary(
    sketch: &ReadSketch,
    entities: &[ReadEntity],
    edges: Vec<ProfileEdge>,
) -> Vec<TrimmedBoundaryUse> {
    let bodies = [ProfileBody {
        segment_token: cadmpeg_ir::identity_key!("segment"),
        record_ordinal: BODY_ORDINAL,
        wires: vec![ProfileWire { key: 9, edges }],
    }];
    let links = [kernel_link(20, 9)];
    let index = index(&bodies, &links, entities);
    let profile = index
        .select(
            "segment",
            SKETCH_ORDINAL,
            sketch,
            &[20],
            super::ProfileMode::Regions,
        )
        .expect("resolved profile");
    let regions = regions_of(profile);
    let [region] = regions.as_slice() else {
        panic!("one region");
    };
    let RegionRead::Trimmed {
        outer: outer_boundary,
        holes: hole_boundaries,
    } = region
    else {
        panic!("trimmed region");
    };
    assert!(hole_boundaries.is_empty());
    outer_boundary.clone()
}

#[test]
fn an_arc_piece_entered_at_its_start_angle_runs_forward() {
    use std::f64::consts::FRAC_PI_2;
    let (sketch, mut entities) = square_with_hole();
    entities.extend([
        entity(
            16,
            PlanarCurve::Arc {
                center: point(10.0, 10.0),
                radius: PositiveLength::new(10.0).expect("radius"),
                start: Angle::new(-FRAC_PI_2).expect("angle"),
                end: Angle::new(FRAC_PI_2).expect("angle"),
            },
        ),
        entity(
            17,
            PlanarCurve::Line {
                start: point(10.0, 10.0),
                end: point(20.0, 10.0),
            },
        ),
        entity(
            18,
            PlanarCurve::Line {
                start: point(10.0, 0.0),
                end: point(10.0, 20.0),
            },
        ),
    ]);
    let boundary = trimmed_boundary(
        &sketch,
        &entities,
        vec![
            edge(6, (10.0 - 1.0e-12, 0.0), (20.0, 10.0)),
            edge(7, (20.0, 10.0), (10.0, 10.0)),
            edge(8, (10.0, 10.0), (10.0, 0.0)),
        ],
    );
    assert_eq!(
        boundary,
        [
            boundary_use(16, [-FRAC_PI_2, 0.0], false),
            boundary_use(17, [0.0, 1.0], true),
            boundary_use(18, [0.0, 0.5], true),
        ]
    );
}

#[test]
fn a_ring_along_part_of_a_circle_runs_through_the_edge_middle() {
    use std::f64::consts::{FRAC_PI_2, PI};
    let (sketch, mut entities) = square_with_hole();
    entities.push(entity(
        16,
        PlanarCurve::Line {
            start: point(10.0, 7.0),
            end: point(10.0, 13.0),
        },
    ));
    let boundary = trimmed_boundary(
        &sketch,
        &entities,
        vec![
            edge_through(5, (10.0, 7.0), (13.0, 10.0), (10.0, 13.0)),
            edge(6, (10.0, 13.0), (10.0, 7.0)),
        ],
    );
    assert_eq!(boundary.len(), 2);
    let range = boundary[0].parameter_range.endpoints();
    assert!((range[0] - 3.0 * FRAC_PI_2).abs() < 1.0e-12, "{range:?}");
    assert!((range[1] - range[0] - PI).abs() < 1.0e-12, "{range:?}");
    assert!(!boundary[0].reversed);
    assert_eq!(boundary[1], boundary_use(16, [0.0, 1.0], true));
}

#[test]
fn a_named_closed_spline_binds_one_profile_and_rejects_other_selections() {
    use cadmpeg_ir::geometry::{nurbs::NurbsCurve, pcurve::PcurveNurbs};
    let knots = vec![0., 0., 1., 2., 3., 4., 4.];
    let points = vec![
        Point2::new(0., 0.),
        Point2::new(2., 0.),
        Point2::new(2., 2.),
        Point2::new(0., 2.),
        Point2::new(0., 0.),
    ];
    let curve = PcurveNurbs::from_lanes(1, knots.clone(), points.clone(), None, true)
        .expect("synthetic spline profile");
    let carrier = NurbsCurve::from_lanes(
        1,
        knots,
        points.iter().map(|p| Point3::new(p.u, p.v, 0.)).collect(),
        None,
        true,
    )
    .expect("synthetic spline profile");
    let entities = [entity(11, PlanarCurve::Nurbs(curve))];
    let (mut sketch, _) = square_with_hole();
    sketch.profiles = vec![vec![CurveUse {
        entity: entities[0].id.clone(),
        reversed: false,
    }]];
    let mut profile_edge = edge(1, (0., 0.), (0., 0.));
    profile_edge.spline = Some(Box::new((carrier, [0., 4.])));
    let mut body = profile_body((0., 0.));
    body.wires = vec![ProfileWire {
        key: 7,
        edges: vec![profile_edge],
    }];
    let bodies = [body.clone()];
    let links = [kernel_link(20, 7)];
    let selected = index(&bodies, &links, &entities)
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20],
            super::ProfileMode::Regions,
        )
        .expect("exact spline profile");
    assert_eq!(
        selected,
        ProfileRead::Regions {
            sketch: sketch.id.clone(),
            regions: vec![loop_region(&sketch, 0, &[])]
        }
    );
    for change in 0..5 {
        let mut changed = body.clone();
        match change {
            0 => {
                changed.wires[0].edges[0]
                    .name
                    .as_mut()
                    .expect("synthetic spline profile")
                    .associative_id = 2;
            }
            1 => {
                changed.wires[0].edges[0]
                    .spline
                    .as_mut()
                    .expect("synthetic spline profile")
                    .1 = [0., 3.];
            }
            2 => changed.wires[0].key = 8,
            3 => changed.wires[0].edges[0].end = Point3::new(1., 0., 0.),
            _ => changed.wires.push(changed.wires[0].clone()),
        }
        let bodies = [changed];
        assert!(index(&bodies, &links, &entities)
            .select(
                "segment",
                SKETCH_ORDINAL,
                &sketch,
                &[20],
                super::ProfileMode::Regions,
            )
            .is_none());
    }
}

fn loop_region(sketch: &ReadSketch, outer: usize, holes: &[usize]) -> RegionRead {
    let ring = |index: usize| {
        sketch.profiles[index]
            .iter()
            .map(|item| item.entity.clone())
            .collect()
    };
    RegionRead::Loops {
        outer: ring(outer),
        holes: holes.iter().map(|index| ring(*index)).collect(),
    }
}

fn region_list(profile: Option<ProfileRead>) -> Vec<RegionRead> {
    let Some(ProfileRead::Regions { regions, .. }) = profile else {
        panic!("profile regions")
    };
    regions
}

#[test]
fn material_covers_an_unselected_loop_with_a_face_of_its_own() {
    let (sketch, entities) = square_with_hole();
    let bodies = [profile_body((0.0, 0.0))];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let index = index(&bodies, &links, &entities);
    let region = |outer, holes: &[usize]| loop_region(&sketch, outer, holes);
    assert_eq!(
        region_list(index.select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20],
            super::ProfileMode::Material,
        )),
        [region(0, &[1]), region(1, &[])]
    );
    assert_eq!(
        region_list(index.select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20],
            super::ProfileMode::Regions,
        )),
        [region(0, &[])]
    );
    assert_eq!(
        region_list(index.select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20, 21],
            super::ProfileMode::Material,
        )),
        [region(0, &[1])]
    );
    assert_eq!(
        region_list(index.select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[21],
            super::ProfileMode::Material,
        )),
        [region(1, &[])]
    );
}

mod native_curves;

#[test]
fn older_profile_edge_names_take_the_naming_type_from_the_carrier() {
    let mut values = naming_values(38, 7, 2);
    values.remove(5);
    for naming_type in [17, 30] {
        assert_eq!(
            super::profile_edge_name(super::NAMING_ATTRIBUTE, &values, Some(naming_type)),
            Some(EdgeName {
                naming_type,
                associative_id: 7
            })
        );
    }
    assert_eq!(
        super::profile_edge_name(super::NAMING_ATTRIBUTE, &values, None),
        None
    );
    let modern = naming_values(38, 7, 2);
    assert_eq!(
        super::profile_edge_name(super::NAMING_ATTRIBUTE, &modern, Some(17)),
        Some(EdgeName {
            naming_type: 38,
            associative_id: 7
        })
    );
    values[8] = Some(AttributeValue::Integer(1));
    assert_eq!(
        super::profile_edge_name(super::NAMING_ATTRIBUTE, &values, Some(17)),
        None
    );
}

#[test]
fn an_entity_link_selects_only_the_single_closed_curve_of_its_sketch() {
    let (mut sketch, all) = square_with_hole();
    let entities = [all[4].clone()];
    sketch.profiles = vec![vec![CurveUse {
        entity: entities[0].id.clone(),
        reversed: false,
    }]];
    let raw = [raw_entity(
        15,
        SKETCH_ORDINAL + 1,
        &cadmpeg_core::json!({
            "form": "circle",
            "points": {
                "marker": 2,
                "metadata": {"values": [2, 0], "width": "u32"},
                "references": [
                    {"index": 0, "qualified": false},
                    {"index": 0, "qualified": false}
                ]
            },
            "auxiliary": [],
            "center": {"index": 1, "qualified": true},
            "radius": 0.3,
            "state": 1
        }),
    )];
    let links = [Located::new(
        PmDcEntityStyleLinkPayload {
            save_version_major: 22,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 0,
                values: [0; 2],
                flags_extension: None,
                owner: PmDcReference::new(16, true).expect("owner"),
                parent: PmDcReference::new(0, false).expect("null"),
                next: PmDcReference::new(0, false).expect("null"),
            },
            value: 0,
            associative_id: 1,
            entity_type: super::CURVE_LINK_ENTITY_TYPE,
        },
        RecordTypeId::from_bytes(ENTITY_STYLE_LINK_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        60,
    )];
    let index = ProfileIndex::new(&[], &[], &links, &raw, &entities);
    assert_eq!(
        index.select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[60],
            super::ProfileMode::Regions,
        ),
        Some(ProfileRead::Regions {
            sketch: sketch.id.clone(),
            regions: vec![loop_region(&sketch, 0, &[])],
        })
    );
    assert!(index
        .select(
            "segment",
            SKETCH_ORDINAL + 1,
            &sketch,
            &[60],
            super::ProfileMode::Regions,
        )
        .is_none());
    assert!(index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[61],
            super::ProfileMode::Regions,
        )
        .is_none());
    let mut other = sketch.clone();
    other.id = mint::<SketchId>("test:design:sketch#other");
    assert!(index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &other,
            &[60],
            super::ProfileMode::Regions,
        )
        .is_none());
    let mut spline = entities.clone();
    spline[0].curve = ReadCurve::geometric(PlanarCurve::Nurbs(
        cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![0., 0., 1., 2., 3., 4., 4.],
            vec![
                Point2::new(0., 0.),
                Point2::new(2., 0.),
                Point2::new(2., 2.),
                Point2::new(0., 2.),
                Point2::new(0., 0.),
            ],
            None,
            true,
        )
        .expect("closed spline"),
    ));
    assert!(ProfileIndex::new(&[], &[], &links, &raw, &spline)
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[60],
            super::ProfileMode::Regions,
        )
        .is_some());
    let mut open = entities.clone();
    open[0].curve = ReadCurve::geometric(PlanarCurve::Line {
        start: point(0., 0.),
        end: point(1., 0.),
    });
    assert!(ProfileIndex::new(&[], &[], &links, &raw, &open)
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[60],
            super::ProfileMode::Regions,
        )
        .is_none());
    let mut two = entities.to_vec();
    two.push(all[0].clone());
    assert!(ProfileIndex::new(&[], &[], &links, &raw, &two)
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[60],
            super::ProfileMode::Regions,
        )
        .is_none());
}

#[test]
fn ring_nesting_refuses_crossing_loops() {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
        let corners = [
            Point2::new(x0, y0),
            Point2::new(x1, y0),
            Point2::new(x1, y1),
            Point2::new(x0, y1),
        ];
        (0..4)
            .map(|i| LoopCurve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect::<Vec<_>>()
    };
    assert!(
        super::ring_nesting(&[rect(0.0, 0.0, 10.0, 10.0), rect(5.0, 5.0, 15.0, 15.0)]).is_none()
    );
}

#[test]
fn ring_nesting_refuses_bowtie_self_intersecting_loop() {
    let bowtie = vec![
        LoopCurve::Line {
            start: point(0.0, 0.0).get(),
            end: point(10.0, 10.0).get(),
        },
        LoopCurve::Line {
            start: point(10.0, 10.0).get(),
            end: point(10.0, 0.0).get(),
        },
        LoopCurve::Line {
            start: point(10.0, 0.0).get(),
            end: point(0.0, 10.0).get(),
        },
        LoopCurve::Line {
            start: point(0.0, 10.0).get(),
            end: point(0.0, 0.0).get(),
        },
    ];
    assert!(super::ring_nesting(&[bowtie]).is_none());
}

#[test]
fn ring_nesting_refuses_crossing_loop_with_interior_samples() {
    let outer = vec![
        LoopCurve::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(10.0, 0.0),
        },
        LoopCurve::Line {
            start: Point2::new(10.0, 0.0),
            end: Point2::new(10.0, 10.0),
        },
        LoopCurve::Line {
            start: Point2::new(10.0, 10.0),
            end: Point2::new(0.0, 10.0),
        },
        LoopCurve::Line {
            start: Point2::new(0.0, 10.0),
            end: Point2::new(0.0, 0.0),
        },
    ];
    let inner_vertices = [
        Point2::new(1.0, 1.0),
        Point2::new(9.0, 1.0),
        Point2::new(9.0, 9.0),
        Point2::new(10.2, 9.5),
        Point2::new(1.0, 9.0),
    ];
    let inner = (0..inner_vertices.len())
        .map(|i| LoopCurve::Line {
            start: inner_vertices[i],
            end: inner_vertices[(i + 1) % inner_vertices.len()],
        })
        .collect::<Vec<_>>();
    assert!(super::ring_nesting(&[outer, inner]).is_none());
}

#[test]
fn ring_nesting_allows_adjacent_loops_sharing_an_edge() {
    let rect = |x0: f64, y0: f64, x1: f64, y1: f64| {
        let corners = [
            Point2::new(x0, y0),
            Point2::new(x1, y0),
            Point2::new(x1, y1),
            Point2::new(x0, y1),
        ];
        (0..4)
            .map(|i| LoopCurve::Line {
                start: corners[i],
                end: corners[(i + 1) % 4],
            })
            .collect::<Vec<_>>()
    };
    let nesting = super::ring_nesting(&[rect(0.0, 0.0, 10.0, 10.0), rect(10.0, 0.0, 20.0, 10.0)])
        .expect("adjacent loops share an edge without crossing");
    assert_eq!(nesting.parent(0), None);
    assert_eq!(nesting.parent(1), None);
}

#[test]
fn ring_nesting_refuses_two_curve_self_intersection_and_between_probe_crossing() {
    let two_arcs = vec![
        LoopCurve::Arc {
            center: Point2::new(0.0, 0.0),
            radius: PositiveLength::new(5.0).expect("radius"),
            start_angle: 0.0,
            sweep: std::f64::consts::PI,
        },
        LoopCurve::Arc {
            center: Point2::new(0.0, 4.0),
            radius: PositiveLength::new(5.0).expect("radius"),
            start_angle: std::f64::consts::PI,
            sweep: std::f64::consts::PI,
        },
    ];
    assert!(super::ring_nesting(&[two_arcs]).is_none());

    // A square whose top edge is crossed twice strictly between t=0.25 and t=0.5
    // by a long line of an inner loop (endpoints and probes at 0, 0.25, 0.5, 0.75, 1.0 stay inside).
    let outer = vec![
        LoopCurve::Line {
            start: Point2::new(0.0, 0.0),
            end: Point2::new(10.0, 0.0),
        },
        LoopCurve::Line {
            start: Point2::new(10.0, 0.0),
            end: Point2::new(10.0, 10.0),
        },
        LoopCurve::Line {
            start: Point2::new(10.0, 10.0),
            end: Point2::new(3.8, 10.0),
        },
        LoopCurve::Line {
            start: Point2::new(3.8, 10.0),
            end: Point2::new(3.5, 7.0),
        },
        LoopCurve::Line {
            start: Point2::new(3.5, 7.0),
            end: Point2::new(3.2, 10.0),
        },
        LoopCurve::Line {
            start: Point2::new(3.2, 10.0),
            end: Point2::new(0.0, 10.0),
        },
        LoopCurve::Line {
            start: Point2::new(0.0, 10.0),
            end: Point2::new(0.0, 0.0),
        },
    ];
    let inner = vec![
        LoopCurve::Line {
            start: Point2::new(1.0, 8.5),
            end: Point2::new(9.0, 8.5),
        },
        LoopCurve::Line {
            start: Point2::new(9.0, 8.5),
            end: Point2::new(9.0, 1.0),
        },
        LoopCurve::Line {
            start: Point2::new(9.0, 1.0),
            end: Point2::new(1.0, 1.0),
        },
        LoopCurve::Line {
            start: Point2::new(1.0, 1.0),
            end: Point2::new(1.0, 8.5),
        },
    ];
    assert!(super::ring_nesting(&[outer, inner]).is_none());
}

#[test]
fn ring_nesting_allows_hole_sharing_arc_with_outer_circle() {
    let outer = vec![LoopCurve::Circle {
        center: Point2::new(0.0, 0.0),
        radius: PositiveLength::new(10.0).expect("radius"),
    }];
    // Upper half-circle arc of radius 10 joined by a horizontal chord along y = 6.
    // The chord endpoints lie on the outer circle (not its seam at angle 0), and
    // the arc lies on the outer circle itself.
    let angle = (0.6_f64).asin();
    let end_angle = std::f64::consts::PI - angle;
    let x = 10.0 * angle.cos();
    let shared_hole = vec![
        LoopCurve::Arc {
            center: Point2::new(0.0, 0.0),
            radius: PositiveLength::new(10.0).expect("radius"),
            start_angle: angle,
            sweep: end_angle - angle,
        },
        LoopCurve::Line {
            start: Point2::new(-x, 6.0),
            end: Point2::new(x, 6.0),
        },
    ];
    let nesting = super::ring_nesting(&[outer.clone(), shared_hole])
        .expect("hole sharing an arc with a full circle must remain valid");
    assert_eq!(nesting.parent(1), Some(0));

    let tangent_circle = vec![LoopCurve::Circle {
        center: Point2::new(0.0, 5.0),
        radius: PositiveLength::new(5.0).expect("radius"),
    }];
    let nesting = super::ring_nesting(&[outer.clone(), tangent_circle])
        .expect("internally tangent circle must remain valid");
    assert_eq!(nesting.parent(1), Some(0));

    // A chord that continues strictly past the outer circle crosses properly and is refused.
    let crossing_loop = vec![
        LoopCurve::Line {
            start: Point2::new(-12.0, 6.0),
            end: Point2::new(12.0, 6.0),
        },
        LoopCurve::Line {
            start: Point2::new(12.0, 6.0),
            end: Point2::new(12.0, 12.0),
        },
        LoopCurve::Line {
            start: Point2::new(12.0, 12.0),
            end: Point2::new(-12.0, 12.0),
        },
        LoopCurve::Line {
            start: Point2::new(-12.0, 12.0),
            end: Point2::new(-12.0, 6.0),
        },
    ];
    assert!(super::ring_nesting(&[outer, crossing_loop]).is_none());
}

#[test]
fn trimmed_marked_regions_honor_explicit_inner_marks() {
    let (sketch, mut entities) = square_with_hole();
    entities.push(entity(
        16,
        PlanarCurve::Line {
            start: point(15.0, 0.0),
            end: point(15.0, 20.0),
        },
    ));
    let mut body = profile_body((0.0, 0.0));
    body.wires[0] = ProfileWire {
        key: 7,
        edges: vec![
            edge(1, (0.0, 0.0), (15.0, 0.0)),
            edge(6, (15.0, 0.0), (15.0, 20.0)),
            edge(3, (15.0, 20.0), (0.0, 20.0)),
            edge(4, (0.0, 20.0), (0.0, 0.0)),
        ],
    };
    let bodies = [body];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let index = index(&bodies, &links, &entities);
    let profile = index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20, 21],
            super::ProfileMode::MaterialMarked(&[false, false]),
        )
        .expect("trimmed marked profile");
    let regions = regions_of(profile);
    assert_eq!(regions.len(), 2, "{regions:?}");
    let mut found = regions
        .into_iter()
        .map(|region| {
            let crate::feature::maps::RegionRead::Trimmed { outer, holes } = region else {
                panic!("trimmed region");
            };
            let mut ids = outer
                .into_iter()
                .map(|piece| piece.entity.as_str().to_owned())
                .collect::<Vec<_>>();
            ids.sort();
            let holes = holes
                .into_iter()
                .map(|hole| {
                    let mut ids = hole
                        .into_iter()
                        .map(|piece| piece.entity.as_str().to_owned())
                        .collect::<Vec<_>>();
                    ids.sort();
                    ids
                })
                .collect::<Vec<_>>();
            (ids, holes)
        })
        .collect::<Vec<_>>();
    found.sort();
    let id = |ordinal| format!("inventor:design:sketch-entity#segment-{ordinal}");
    assert_eq!(
        found,
        [
            (vec![id(11), id(13), id(14), id(16)], vec![vec![id(15)]]),
            (vec![id(15)], vec![]),
        ]
    );
}

#[test]
fn malformed_profile_body_records_token_ordinal_and_detail() {
    use crate::container::InventorContainer;
    use crate::test_support::test_fixtures::primary_envelope_fixture_with_design_version;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    let bytes = primary_envelope_fixture_with_design_version(
        &[],
        &[(crate::kernel::KERNEL_RECORD_TYPE_ID, vec![0_u8; 4])],
        22,
    );
    let arena = DecodeArena::new();
    let (ctx, source) =
        DecodeContext::from_root_bytes(&bytes, &arena, &DecodePolicy::service()).expect("context");
    let container = InventorContainer::open(&ctx, source).expect("container");
    let decoded = super::decode_profile_bodies(&ctx, &container.rse).expect("decode profiles");
    assert_eq!(decoded.undecoded, 1);
    assert_eq!(
        decoded.bounded.len(),
        1,
        "expected LossNote with segment token, ordinal, and parse error detail"
    );
    assert!(decoded.bounded[0].message.contains(":0:"));
}

#[test]
fn a_point_of_a_circle_is_the_same_on_every_platform() {
    let center = Point2::new(3.0, -7.0);
    let circle = LoopCurve::Circle {
        center,
        radius: PositiveLength::new(1.5).unwrap(),
    };
    for step in 0..4096 {
        let angle = f64::from(step) * 0.01;
        assert_eq!(
            super::polar_point(circle, angle),
            cadmpeg_ir::numeric::planar::segment::on_circle(center, 1.5, angle),
            "{angle}"
        );
    }
}

#[test]
fn trimmed_material_over_an_unselected_circle_is_a_reported_refusal() {
    let (sketch, mut entities) = square_with_hole();
    entities.push(entity(
        16,
        PlanarCurve::Line {
            start: point(10.0, 0.0),
            end: point(10.0, 20.0),
        },
    ));
    let bodies = [ProfileBody {
        segment_token: cadmpeg_ir::identity_key!("segment"),
        record_ordinal: BODY_ORDINAL,
        wires: vec![ProfileWire {
            key: 9,
            edges: vec![
                edge(1, (0.0, 0.0), (10.0, 0.0)),
                edge(6, (10.0, 0.0), (10.0, 20.0)),
                edge(3, (10.0, 20.0), (0.0, 20.0)),
                edge(4, (0.0, 20.0), (0.0, 0.0)),
            ],
        }],
    }];
    let links = [kernel_link(20, 9)];
    let index = index(&bodies, &links, &entities);
    index
        .select(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20],
            super::ProfileMode::Material,
        )
        .expect("resolved profile");
    assert_eq!(
        index
            .split_losses()
            .iter()
            .map(|loss| loss.code.local_code())
            .collect::<Vec<_>>(),
        ["feature.profile-split-refused"]
    );
}
