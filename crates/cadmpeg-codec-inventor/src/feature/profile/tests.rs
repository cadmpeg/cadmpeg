use cadmpeg_core::serde_erase::json;
use std::collections::HashMap;

use crate::feature::maps::{BoundaryPiece, ProfileRead, RegionRead};
use crate::sketch::read::{frame_value, CurveUse, ReadCurve, ReadEntity, ReadSketch, SketchAxes};
use cadmpeg_ir::attributes::AttributeValue;
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::geometry::procedural_curves::DirectedParameterRange;
use cadmpeg_ir::math::{Point2, Point3, Vector3};
use cadmpeg_ir::scalar::{Angle, PositiveLength};
use cadmpeg_ir::units::FinitePoint2;

use super::{
    chord_turn, edge_name, encloses, EdgeName, LoopCurve, ProfileBody, ProfileEdge, ProfileIndex,
    ProfileWire,
};
use crate::feature::{
    PmDcEntityStyleLinkPayload, PmDcKernelEntityLink, PmDcKernelEntityLinkPayload,
    PmDcLinkedHeader, ENTITY_STYLE_LINK_TYPE, KERNEL_ENTITY_LINK_TYPE,
};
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

#[test]
fn edge_naming_attribute_yields_its_naming_type_and_associative_id() {
    assert_eq!(
        edge_name(super::NAMING_ATTRIBUTE, &naming_values(38, 14, 2)),
        Some(EdgeName {
            naming_type: 38,
            associative_id: 14,
        })
    );
    // A vertex name and a truncated attribute name no sketch curve.
    assert_eq!(
        edge_name(super::NAMING_ATTRIBUTE, &naming_values(38, 14, 1)),
        None
    );
    assert_eq!(
        edge_name(super::NAMING_ATTRIBUTE, &naming_values(38, 14, 2)[..9]),
        None
    );
}

#[test]
fn custom_edge_name_requires_its_family_version_and_exact_integer_layout() {
    let mut values = naming_values(44, 7, 2);
    values.splice(
        5..5,
        [
            Some(AttributeValue::String("INV_NMX_GEN_TAG".into())),
            Some(AttributeValue::Integer(1)),
        ],
    );
    assert_eq!(
        edge_name(super::CUSTOM_NAMING_ATTRIBUTE, &values),
        Some(EdgeName {
            naming_type: 44,
            associative_id: 7,
        })
    );
    assert_eq!(edge_name(super::NAMING_ATTRIBUTE, &values), None);
    assert_eq!(edge_name("other-attrib", &values), None);
    assert_eq!(
        edge_name(super::CUSTOM_NAMING_ATTRIBUTE, &values[..11]),
        None
    );
    values.push(Some(AttributeValue::Integer(0)));
    assert_eq!(edge_name(super::CUSTOM_NAMING_ATTRIBUTE, &values), None);
    values.pop();
    values[11] = Some(AttributeValue::Integer(1));
    assert_eq!(edge_name(super::CUSTOM_NAMING_ATTRIBUTE, &values), None);
    values[11] = Some(AttributeValue::Integer(2));
    values[6] = Some(AttributeValue::Integer(2));
    assert_eq!(edge_name(super::CUSTOM_NAMING_ATTRIBUTE, &values), None);
    values[6] = Some(AttributeValue::Integer(1));
    values[5] = Some(AttributeValue::String("other_family".into()));
    assert_eq!(edge_name(super::CUSTOM_NAMING_ATTRIBUTE, &values), None);
    assert_eq!(
        edge_name(super::CUSTOM_NAMING_ATTRIBUTE, &naming_values(44, 7, 2)),
        None
    );
}

fn sketch_id() -> SketchId {
    SketchId::mint("inventor:design:sketch#segment-2").expect("sketch id")
}

fn point(u: f64, v: f64) -> FinitePoint2 {
    FinitePoint2::new(Point2::new(u, v)).expect("point")
}

fn entity(ordinal: u32, curve: PlanarCurve) -> ReadEntity {
    ReadEntity {
        id: SketchEntityId::mint(format!("inventor:design:sketch-entity#segment-{ordinal}"))
            .expect("entity id"),
        sketch: sketch_id(),
        curve: ReadCurve::geometric(curve),
        construction: false,
        native_ref: Some(format!("inventor:pmdc:sketch-entity#segment-{ordinal}")),
        endpoint_refs: Vec::new(),
    }
}

/// A 20 mm square from the origin with a 3 mm circle at its center, on the
/// model XY plane. Square sides are entities 11 through 14; the circle is 15.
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
    let axes = SketchAxes::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("placement");
    let sketch = ReadSketch {
        id: sketch_id(),
        owner: cadmpeg_ir::design::ids::FeatureId::mint("inventor:design:feature#sketch-owner")
            .expect("owner"),
        name: None,
        frame: frame_value(axes.origin, axes.normal, axes.u_axis),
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

/// An edge whose carrier passes through `middle` halfway along it.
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

fn kernel_link(ordinal: u32, entity_id: u32) -> PmDcKernelEntityLink {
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

/// Profile wires for the square (key 7) and the circle (key 8). The square
/// wire starts its sides at `square_start`.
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
                // The circle runs through two half edges.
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
    brep.faces.push(Face {
        id: id(4).try_into().expect("synthetic identity"),
        shell: id(3).try_into().expect("synthetic identity"),
        surface: id(6).try_into().expect("synthetic identity"),
        sense: Sense::Forward,
        loops: FaceLoops::Classified {
            outer: id(5).try_into().expect("synthetic identity"),
            inner: vec![],
        },
        name: None,
        color: None,
        tolerance: None,
    });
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
        brep.vertices.push(Vertex {
            id: id(31 + i).try_into().expect("synthetic identity"),
            point: id(41 + i).try_into().expect("synthetic identity"),
            tolerance: None,
        });
        brep.edges.push(Edge {
            id: id(11 + i).try_into().expect("synthetic identity"),
            carrier: EdgeCarrier::unbounded(None),
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                id(31 + i).try_into().expect("synthetic identity"),
                id(31 + (i + 1) % 4).try_into().expect("synthetic identity"),
            )),
            tolerance: None,
        });
        brep.coedges.push(Coedge {
            id: id(21 + i).try_into().expect("synthetic identity"),
            owner_loop: id(5).try_into().expect("synthetic identity"),
            edge: id(11 + i).try_into().expect("synthetic identity"),
            radial_next: id(21 + i).try_into().expect("synthetic identity"),
            sense: Sense::Forward,
            pcurves: vec![],
            use_curve: None,
        });
        let mut values = naming_values(i64::from(NAMING_TYPE), i64::from(i + 1), 2);
        values.splice(
            5..5,
            [
                Some(AttributeValue::String("INV_NMX_GEN_TAG".into())),
                Some(AttributeValue::Integer(1)),
            ],
        );
        brep.attributes.push(SourceAttribute {
            id: format!("inventor:brep:attribute#{}", 51 + i)
                .try_into()
                .expect("synthetic profile fixture"),
            target: AttributeTarget::Edge(id(11 + i).try_into().expect("synthetic identity"))
                .into(),
            name: super::CUSTOM_NAMING_ATTRIBUTE.into(),
            values,
        });
    }
    brep.attributes.push(SourceAttribute {
        id: "inventor:brep:attribute#60"
            .try_into()
            .expect("synthetic identity"),
        target: AttributeTarget::Edge(id(11).try_into().expect("synthetic identity")).into(),
        name: super::CUSTOM_NAMING_ATTRIBUTE.into(),
        values: vec![Some(AttributeValue::Integer(0)); 5]
            .into_iter()
            .chain([Some(AttributeValue::String("other_family".into()))])
            .collect(),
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
    let wires = super::profile_wires(&ctx, &brep, None).expect("synthetic profile fixture");
    assert_eq!(wires, vec![profile_body((0.0, 0.0)).wires.remove(0)]);
    brep.coedges.pop();
    let wires = super::profile_wires(&ctx, &brep, None).expect("synthetic profile fixture");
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
        .regions("segment", SKETCH_ORDINAL, &sketch, &[20])
        .expect("selected square resolves");
    let ProfileRead::Regions { regions, .. } = profile else {
        panic!("profile regions");
    };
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
        .material_marked(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20, 21],
            &[false, false],
        )
        .expect("resolved profile");
    let ProfileRead::Regions { regions, .. } = profile else {
        panic!("profile regions");
    };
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
        let profile = index.material_marked("segment", SKETCH_ORDINAL, &sketch, &[20], &[false]);
        assert_eq!(region_list(profile), [loop_region(&sketch, 0, &[1])]);
    }
}

#[test]
fn rings_of_one_region_selection_nest_among_themselves() {
    let circle = |x: f64, radius: f64| {
        vec![LoopCurve::Circle {
            center: Point2::new(x, 0.0),
            radius,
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
    // The last ring is a region selection of its own.
    let marks = [mark(0), mark(0), mark(0), mark(0), mark(1)];
    assert_eq!(
        super::inner_rings(&rings, &marks),
        Some(vec![false, true, false, false, false])
    );
}

#[test]
fn an_inner_loop_selection_is_only_a_hole_of_the_region_before_it() {
    let (sketch, entities) = square_with_hole();
    let bodies = [profile_body((0.0, 0.0))];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let index = index(&bodies, &links, &entities);
    let profile = index
        .material_marked(
            "segment",
            SKETCH_ORDINAL,
            &sketch,
            &[20, 21],
            &[false, true],
        )
        .expect("resolved profile");
    let ProfileRead::Regions { regions, .. } = profile else {
        panic!("profile regions");
    };
    assert_eq!(regions.as_slice(), [loop_region(&sketch, 0, &[1])]);
    // An inner loop that no region selection encloses has no region.
    assert!(index
        .material_marked("segment", SKETCH_ORDINAL, &sketch, &[21], &[true])
        .is_none());
    assert!(index
        .material_marked("segment", SKETCH_ORDINAL, &sketch, &[20, 21], &[false])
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
            radius: 1.0,
        }],
        square(5.0),
    ];
    assert_eq!(
        super::nest_marked(&rings, &[false, true, false]),
        Some(vec![(0, vec![2]), (2, vec![1])])
    );
}

#[test]
fn a_disjoint_inner_loop_requires_unmarked_containment() {
    let rings = [
        vec![LoopCurve::Circle {
            center: Point2::new(0.0, 0.0),
            radius: 1.0,
        }],
        vec![LoopCurve::Circle {
            center: Point2::new(4.0, 0.0),
            radius: 1.0,
        }],
    ];
    assert_eq!(super::nest_marked(&rings, &[false, true]), None);
    assert_eq!(super::nest(&rings), Some(vec![(0, vec![]), (1, vec![])]));
}

#[test]
fn a_loop_inside_another_selected_loop_is_a_hole_of_its_region() {
    let (sketch, entities) = square_with_hole();
    let bodies = [profile_body((0.0, 0.0))];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let index = index(&bodies, &links, &entities);
    let profile = index
        .regions("segment", SKETCH_ORDINAL, &sketch, &[20, 21])
        .expect("resolved profile");
    let ProfileRead::Regions { regions, .. } = profile else {
        panic!("profile regions");
    };
    assert_eq!(regions.as_slice(), [loop_region(&sketch, 0, &[1])]);
    // The circle alone selects the disc.
    let disc = index
        .regions("segment", SKETCH_ORDINAL, &sketch, &[21])
        .expect("resolved disc");
    let ProfileRead::Regions { regions, .. } = disc else {
        panic!("profile regions");
    };
    assert_eq!(regions.as_slice(), [loop_region(&sketch, 1, &[])]);
}

/// A raw sketch entity record of `kind` at `ordinal`, in the sketch or block
/// definition at one-based `sketch`.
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
fn a_curve_that_a_block_instance_places_resolves_through_the_instance_identifiers() {
    let (mut sketch, mut entities) = square_with_hole();
    // Block instance 16 places definition record 40, whose circle 41 has
    // radius 0.3 cm about the definition origin, at (1, 1) cm.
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
    let circle = raw_entity(
        41,
        41,
        &cadmpeg_core::json!({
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
        }),
    );
    let mut placed = entities[4].clone();
    placed.id = crate::sketch::block_curve_id(&instance, &circle).expect("placed curve id");
    placed.native_ref = Some(circle.id());
    entities[4] = placed.clone();
    sketch.profiles = vec![
        entities[..4]
            .iter()
            .map(|entity| CurveUse {
                entity: entity.id.clone(),
                reversed: false,
            })
            .collect(),
        vec![CurveUse {
            entity: placed.id.clone(),
            reversed: false,
        }],
    ];
    // The instance's associative identifier is 10, so its first placed
    // curve, the circle, is 11.
    let instance_link = Located::new(
        PmDcEntityStyleLinkPayload {
            save_version_major: 22,
            header: PmDcLinkedHeader {
                header_value: 0,
                header_id: 0,
                values: [0; 2],
                flags_extension: None,
                owner: PmDcReference::new(17, true).expect("owner reference"),
                parent: PmDcReference::new(0, false).expect("null reference"),
                next: PmDcReference::new(0, false).expect("null reference"),
            },
            value: 0,
            associative_id: 10,
            entity_type: 0x0800_0000,
        },
        RecordTypeId::from_bytes(ENTITY_STYLE_LINK_TYPE),
        cadmpeg_ir::identity_key!("segment"),
        60,
    );
    let mut body = profile_body((0.0, 0.0));
    for edge in &mut body.wires[1].edges {
        edge.name = Some(EdgeName {
            naming_type: i64::from(NAMING_TYPE),
            associative_id: 11,
        });
    }
    let bodies = [body];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let raw = [instance, circle];
    let style_links = [instance_link];
    let mut index = ProfileIndex::new(&bodies, &links, &style_links, &raw, &entities);
    for id in 1..=4 {
        index.curves.insert(
            ("segment", SKETCH_ORDINAL, id),
            Some(format!("inventor:design:sketch-entity#segment-{}", 10 + id)),
        );
    }
    let profile = index
        .regions("segment", SKETCH_ORDINAL, &sketch, &[20, 21])
        .expect("resolved profile");
    let ProfileRead::Regions { regions, .. } = profile else {
        panic!("profile regions");
    };
    assert_eq!(regions.as_slice(), [loop_region(&sketch, 0, &[1])]);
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
    // Record 41 has a lower entity-style associative id (10) than record 40 (20),
    // so placed ids number record 41 before record 40, starting at 5 + 1 = 6.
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
        .regions("segment", SKETCH_ORDINAL, &sketch, &[20, 21])
        .expect("resolved profile");
    let ProfileRead::Regions { regions, .. } = profile else {
        panic!("profile regions");
    };
    assert_eq!(regions.as_slice(), [loop_region(&sketch, 0, &[1])]);
}

#[test]
fn a_wire_that_does_not_close_leaves_the_selection_unresolved() {
    let (sketch, entities) = square_with_hole();
    let bodies = [profile_body((5.0, 0.0))];
    let links = [kernel_link(20, 7)];
    let index = index(&bodies, &links, &entities);
    assert!(index
        .regions("segment", SKETCH_ORDINAL, &sketch, &[20])
        .is_none());
}

#[test]
fn swapped_or_shared_edge_names_fall_back_to_unique_sketch_curve_geometry() {
    let (sketch, mut entities) = square_with_hole();
    let mut body = profile_body((0.0, 0.0));
    // Swap associative ids between opposite sides of the square and repeat id 1
    // on the other pair of sides.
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
        region_list(index_unique.material("segment", SKETCH_ORDINAL, &sketch, &[20])),
        [loop_region(&sketch, 0, &[1]), loop_region(&sketch, 1, &[])]
    );
    // An identical non-construction duplicate curve makes the fallback ambiguous.
    entities.push(entity(
        16,
        PlanarCurve::Line {
            start: point(0.0, 0.0),
            end: point(20.0, 0.0),
        },
    ));
    let index_ambiguous = index(&bodies, &links, &entities);
    assert!(index_ambiguous
        .material("segment", SKETCH_ORDINAL, &sketch, &[20])
        .is_none());
}

/// A dense polyline through each curve of a closed loop.
fn loop_polylines(curves: &[LoopCurve]) -> Vec<Vec<Point2>> {
    // The 256 chords of each arc in these tests stay within 4e-5 of it, far
    // inside the 0.01 band that the test skips.
    curves
        .iter()
        .map(|curve| match *curve {
            LoopCurve::Arc {
                center,
                radius,
                start_angle,
                sweep,
            } => (0..=256)
                .map(|step| {
                    let angle = sweep.mul_add(f64::from(step) / 256.0, start_angle);
                    Point2::new(
                        radius.mul_add(angle.cos(), center.u),
                        radius.mul_add(angle.sin(), center.v),
                    )
                })
                .collect::<Vec<_>>(),
            _ => {
                let (start, end) = curve.ends();
                vec![start, end]
            }
        })
        .collect()
}

/// The winding number of a closed loop about `point`, from its polylines.
fn polyline_winding(polylines: &[Vec<Point2>], point: Point2) -> f64 {
    let mut turns = 0.0;
    for pair in polylines.iter().flat_map(|polyline| polyline.windows(2)) {
        turns += chord_turn(pair[0], pair[1], point);
    }
    turns / std::f64::consts::TAU
}

#[test]
fn an_arc_turns_by_its_chord_and_the_segment_it_bounds() {
    use std::f64::consts::{FRAC_PI_2, FRAC_PI_4, PI};
    let arc = |center: (f64, f64), radius: f64, start_angle: f64, sweep: f64| LoopCurve::Arc {
        center: Point2::new(center.0, center.1),
        radius,
        start_angle,
        sweep,
    };
    let radius = 0.5_f64.sqrt();
    // From (1, 0) over the top to (0, 0), on the circle about (0.5, -0.5).
    let upper = arc((0.5, -0.5), radius, FRAC_PI_4, FRAC_PI_2);
    let loops = [
        // A lens: back along the circle about (0.5, 0.5).
        vec![upper, arc((0.5, 0.5), radius, -3.0 * FRAC_PI_4, FRAC_PI_2)],
        // A crescent: back the long way around that circle.
        vec![upper, arc((0.5, 0.5), radius, -3.0 * FRAC_PI_4, -1.5 * PI)],
    ];
    for curves in &loops {
        let polylines = loop_polylines(curves);
        for i in 0..=40 {
            for j in 0..=40 {
                let point = Point2::new(
                    f64::from(i).mul_add(0.05, -0.5),
                    f64::from(j).mul_add(0.05, -1.0),
                );
                let near_curve = [(0.5, -0.5), (0.5, 0.5)].iter().any(|center| {
                    ((point.u - center.0).hypot(point.v - center.1) - radius).abs() < 1.0e-2
                });
                if near_curve {
                    continue;
                }
                assert_eq!(
                    encloses(curves, point),
                    Some(polyline_winding(&polylines, point).round() != 0.0),
                    "{point:?}"
                );
            }
        }
    }
    // A point inside the circle of an arc but on the far side of its chord.
    let crescent = [
        arc((0.5, 0.726), 0.882, -2.174, 1.206),
        arc((0.5, -0.417), 0.651, 0.695, -4.531),
    ];
    assert_eq!(encloses(&crescent, Point2::new(0.898, 0.053)), Some(false));
}

#[test]
fn a_ring_along_parts_of_curves_is_a_trimmed_region() {
    // A divider from (10, 0) to (10, 20) splits the square; the selection is
    // its left half.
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
        .regions("segment", SKETCH_ORDINAL, &sketch, &[20])
        .expect("resolved profile");
    let ProfileRead::Regions { regions, .. } = profile else {
        panic!("profile regions");
    };
    let boundary_use = |ordinal: u32, range: [f64; 2]| BoundaryPiece {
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

fn boundary_use(ordinal: u32, range: [f64; 2], reversed: bool) -> BoundaryPiece {
    BoundaryPiece {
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
) -> Vec<BoundaryPiece> {
    let bodies = [ProfileBody {
        segment_token: cadmpeg_ir::identity_key!("segment"),
        record_ordinal: BODY_ORDINAL,
        wires: vec![ProfileWire { key: 9, edges }],
    }];
    let links = [kernel_link(20, 9)];
    let index = index(&bodies, &links, entities);
    let profile = index
        .regions("segment", SKETCH_ORDINAL, sketch, &[20])
        .expect("resolved profile");
    let ProfileRead::Regions { regions, .. } = profile else {
        panic!("profile regions");
    };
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
    // The right half of a circle about (10, 10) from (10, 0) to (10, 20),
    // closed below the middle by a radius along v = 10 and the lower half of
    // the diameter. The wire enters the arc a hair below its start angle.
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
    // The right half of the 3 mm circle, closed by its vertical diameter.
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
fn a_closed_spline_profile_requires_the_full_named_carrier() {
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
    let frame = super::SketchFrame {
        origin: Point3::new(0., 0., 0.),
        normal: Vector3::new(0., 0., 1.),
        u_axis: Vector3::new(1., 0., 0.),
        v_axis: Vector3::new(0., 1., 0.),
    };
    assert!(super::closed_spline_matches(
        &frame,
        &curve,
        &carrier,
        [0., 4.]
    ));
    assert!(!super::closed_spline_matches(
        &frame,
        &curve,
        &carrier,
        [0., 3.]
    ));
    let mut changed = carrier.clone();
    changed
        .try_map_control_points(|i, p| {
            let p = *p.as_raw();
            cadmpeg_ir::units::FinitePoint3::new(Point3::new(
                p.x + if i == 1 { 1. } else { 0. },
                p.y,
                p.z,
            ))
            .ok_or(())
        })
        .expect("synthetic spline profile");
    assert!(!super::closed_spline_matches(
        &frame,
        &curve,
        &changed,
        [0., 4.]
    ));
    let tilted = super::SketchFrame {
        origin: Point3::new(0., 0., 1.),
        ..frame
    };
    assert!(!super::closed_spline_matches(
        &tilted,
        &curve,
        &carrier,
        [0., 4.]
    ));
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
        .regions("segment", SKETCH_ORDINAL, &sketch, &[20])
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
            .regions("segment", SKETCH_ORDINAL, &sketch, &[20])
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
    // The square alone bounds the material, which covers the circle in it.
    assert_eq!(
        region_list(index.material("segment", SKETCH_ORDINAL, &sketch, &[20])),
        [region(0, &[1]), region(1, &[])]
    );
    // The section reading keeps the selected rings alone.
    assert_eq!(
        region_list(index.regions("segment", SKETCH_ORDINAL, &sketch, &[20])),
        [region(0, &[])]
    );
    // A selected circle is a hole, and no unselected loop remains.
    assert_eq!(
        region_list(index.material("segment", SKETCH_ORDINAL, &sketch, &[20, 21])),
        [region(0, &[1])]
    );
    assert_eq!(
        region_list(index.material("segment", SKETCH_ORDINAL, &sketch, &[21])),
        [region(1, &[])]
    );
}

#[test]
fn material_lists_the_selected_rings_alone_when_a_sketch_curve_lies_outside_the_loops() {
    let (sketch, mut entities) = square_with_hole();
    entities.push(entity(
        30,
        PlanarCurve::Line {
            start: point(2.0, 2.0),
            end: point(6.0, 2.0),
        },
    ));
    let bodies = [profile_body((0.0, 0.0))];
    let links = [kernel_link(20, 7), kernel_link(21, 8)];
    let index = index(&bodies, &links, &entities);
    // The unselected circle lies in the material, and the open line can cut it.
    assert_eq!(
        region_list(index.material("segment", SKETCH_ORDINAL, &sketch, &[20])),
        [loop_region(&sketch, 0, &[])]
    );
    assert_eq!(
        region_list(index.regions("segment", SKETCH_ORDINAL, &sketch, &[20])),
        [loop_region(&sketch, 0, &[])]
    );
    // With no unselected loop in the material, the open line changes nothing.
    assert_eq!(
        region_list(index.material("segment", SKETCH_ORDINAL, &sketch, &[20, 21])),
        [loop_region(&sketch, 0, &[1])]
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
        index.regions("segment", SKETCH_ORDINAL, &sketch, &[60]),
        Some(ProfileRead::Regions {
            sketch: sketch.id.clone(),
            regions: vec![loop_region(&sketch, 0, &[])],
        })
    );
    assert!(index
        .regions("segment", SKETCH_ORDINAL + 1, &sketch, &[60])
        .is_none());
    assert!(index
        .regions("segment", SKETCH_ORDINAL, &sketch, &[61])
        .is_none());
    let mut other = sketch.clone();
    other.id = SketchId::mint("test:design:sketch#other").expect("sketch");
    assert!(index
        .regions("segment", SKETCH_ORDINAL, &other, &[60])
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
        .regions("segment", SKETCH_ORDINAL, &sketch, &[60])
        .is_some());
    let mut open = entities.clone();
    open[0].curve = ReadCurve::geometric(PlanarCurve::Line {
        start: point(0., 0.),
        end: point(1., 0.),
    });
    assert!(ProfileIndex::new(&[], &[], &links, &raw, &open)
        .regions("segment", SKETCH_ORDINAL, &sketch, &[60])
        .is_none());
    let mut two = entities.to_vec();
    two.push(all[0].clone());
    assert!(ProfileIndex::new(&[], &[], &links, &raw, &two)
        .regions("segment", SKETCH_ORDINAL, &sketch, &[60])
        .is_none());
}
