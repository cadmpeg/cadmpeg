// SPDX-License-Identifier: Apache-2.0

use super::*;
use crate::sketch::read::{CurveUse, ReadCurve, ReadEntity, ReadSketch, SketchAxes};
use cadmpeg_ir::design::ids::{SketchEntityId, SketchId};
use cadmpeg_ir::math::{Point2, Vector3};
use cadmpeg_ir::units::FinitePoint2;

fn plane_sketch(id: &SketchId) -> ReadSketch {
    let axes = SketchAxes::new(
        Point3::new(0.0, 0.0, 0.0),
        Vector3::new(0.0, 0.0, 1.0),
        Vector3::new(1.0, 0.0, 0.0),
    )
    .expect("plane");
    ReadSketch {
        id: id.clone(),
        owner: cadmpeg_ir::design::ids::FeatureId::mint("test:design:feature#sketch")
            .expect("owner"),
        name: None,
        frame: cadmpeg_ir::design::construction::FrameValue::from_normal_and_u_axis(
            axes.origin,
            axes.normal,
            axes.u_axis,
        ),
        axes,
        profiles: Vec::new(),
        native_ref: None,
    }
}

fn line_entity(id: &SketchId, name: &str, start: Point2, end: Point2) -> ReadEntity {
    ReadEntity {
        id: SketchEntityId::mint(format!("test:design:sketch-entity#{name}")).expect("id"),
        sketch: id.clone(),
        curve: ReadCurve::geometric(PlanarCurve::Line {
            start: FinitePoint2::new(start).expect("start"),
            end: FinitePoint2::new(end).expect("end"),
        }),
        construction: false,
        native_ref: None,
        endpoint_refs: Vec::new(),
    }
}

fn edge(start: f64, end: f64) -> ProfileEdge {
    ProfileEdge {
        name: None,
        start: Point3::new(start, 0.0, 0.0),
        end: Point3::new(end, 0.0, 0.0),
        middle: None,
        spline: None,
    }
}

#[test]
fn complete_open_path_retains_its_endpoints_with_reversed_edge_carriers() {
    let endpoints = path_endpoints(&[edge(1.0, 0.0), edge(1.0, 2.0), edge(3.0, 2.0)])
        .expect("connected open path");
    assert_eq!(
        endpoints,
        [Point3::new(0.0, 0.0, 0.0), Point3::new(3.0, 0.0, 0.0)]
    );
    assert!(path_endpoints(&[]).is_none());
    assert!(path_endpoints(&[edge(0.0, 1.0), edge(2.0, 3.0)]).is_none());
    assert!(path_endpoints(&[edge(0.0, 1.0), edge(1.0, 0.0)]).is_none());
}

fn straight(start: [f64; 3], end: [f64; 3]) -> ProfileEdge {
    ProfileEdge {
        name: None,
        start: Point3::new(start[0], start[1], start[2]),
        end: Point3::new(end[0], end[1], end[2]),
        middle: Some(Point3::new(
            f64::midpoint(start[0], end[0]),
            f64::midpoint(start[1], end[1]),
            f64::midpoint(start[2], end[2]),
        )),
        spline: None,
    }
}

#[test]
fn straight_wire_edges_run_from_the_first_end_of_the_path() {
    let edges = [
        straight([0.0, 0.0, 0.0], [4.0, 0.0, 0.0]),
        straight([4.0, 6.0, 0.0], [4.0, 0.0, 0.0]),
    ];
    let first = Point3::new(0.0, 0.0, 0.0);
    let wire = straight_wire_edges(&edges, &[9, 4], first).expect("straight wire");
    assert_eq!(wire.len(), 2);
    assert_eq!(wire[0].name, 9);
    assert_eq!(wire[1].name, 4);
    let second = &wire[1].geometry;
    assert_eq!(*second.start.as_raw(), Point3::new(4.0, 0.0, 0.0));
    assert_eq!(*second.end.as_raw(), Point3::new(4.0, 6.0, 0.0));
    assert_eq!(*second.interior.as_raw(), Point3::new(4.0, 3.0, 0.0));
    assert_eq!(*second.tangent.as_raw(), Vector3::new(0.0, 1.0, 0.0));
    // The first edge must touch the stated first end.
    assert!(straight_wire_edges(&edges, &[9, 4], Point3::new(4.0, 6.0, 0.0)).is_none());
}

#[test]
fn straight_wire_edges_refuse_an_edge_that_is_not_proved_straight() {
    let first = Point3::new(0.0, 0.0, 0.0);
    let mut curved = straight([0.0, 0.0, 0.0], [4.0, 0.0, 0.0]);
    curved.middle = Some(Point3::new(2.0, 1.0, 0.0));
    assert!(straight_wire_edges(&[curved], &[1], first).is_none());
    let mut unsampled = straight([0.0, 0.0, 0.0], [4.0, 0.0, 0.0]);
    unsampled.middle = None;
    assert!(straight_wire_edges(&[unsampled], &[1], first).is_none());
    let closed = straight([0.0, 0.0, 0.0], [0.0, 0.0, 0.0]);
    assert!(straight_wire_edges(&[closed], &[1], first).is_none());
    let apart = [
        straight([0.0, 0.0, 0.0], [4.0, 0.0, 0.0]),
        straight([5.0, 0.0, 0.0], [9.0, 0.0, 0.0]),
    ];
    assert!(straight_wire_edges(&apart, &[1, 2], first).is_none());
}

#[test]
fn spatial_corner_path_retains_its_connected_endpoints() {
    let start = Point3::new(0.0, 0.0, 0.0);
    let corner = Point3::new(20.0, 0.0, 0.0);
    for height in [10.0, 15.0] {
        let end = Point3::new(20.0, 20.0, height);
        let mut first = edge(0.0, 20.0);
        first.start = corner;
        first.end = start;
        let mut second = edge(0.0, 20.0);
        second.start = end;
        second.end = corner;
        assert_eq!(path_endpoints(&[first, second]), Some([start, end]));
    }
}

#[test]
fn whole_sketch_requires_one_complete_closed_profile_and_resolved_plane() {
    use crate::feature::maps::{ProfileRead, RegionRead};
    let id = SketchId::mint("test:design:sketch#wall").expect("id");
    let corners = [
        Point2::new(0.0, 0.0),
        Point2::new(6.0, 0.0),
        Point2::new(6.0, 4.0),
        Point2::new(0.0, 4.0),
    ];
    let entities = (0..4)
        .map(|side| {
            line_entity(
                &id,
                &side.to_string(),
                corners[side],
                corners[(side + 1) % 4],
            )
        })
        .collect::<Vec<_>>();
    let mut sketch = plane_sketch(&id);
    sketch.profiles = vec![entities
        .iter()
        .map(|entity| CurveUse {
            entity: entity.id.clone(),
            reversed: false,
        })
        .collect()];
    let index = ProfileIndex::new(&[], &[], &[], &[], &entities);
    assert_eq!(
        index.whole_sketch("test", 0, &sketch),
        Some(ProfileRead::Regions {
            sketch: id,
            regions: vec![RegionRead::Loops {
                outer: entities.iter().map(|entity| entity.id.clone()).collect(),
                holes: Vec::new(),
            }],
        })
    );
    let complete = sketch.clone();
    sketch.profiles[0].pop();
    assert!(index.whole_sketch("test", 0, &sketch).is_none());
    let mut open = entities.clone();
    open[3].curve = ReadCurve::geometric(PlanarCurve::Line {
        start: FinitePoint2::new(corners[3]).expect("start"),
        end: FinitePoint2::new(Point2::new(1.0, 0.0)).expect("end"),
    });
    assert!(ProfileIndex::new(&[], &[], &[], &[], &open)
        .whole_sketch("test", 0, &complete)
        .is_none());
}

mod whole_curve {
    use super::*;
    fn line(sketch: &SketchId, name: &str, start: (f64, f64), end: (f64, f64)) -> ReadEntity {
        line_entity(
            sketch,
            name,
            Point2::new(start.0, start.1),
            Point2::new(end.0, end.1),
        )
    }

    fn run(entities: &[ReadEntity], edge: &ProfileEdge) -> Option<SketchEntityId> {
        let id = SketchId::mint("test:design:sketch#path").expect("id");
        let sketch = plane_sketch(&id);
        let frame = SketchFrame::new(&sketch);
        ProfileIndex::new(&[], &[], &[], &[], entities)
            .whole_piece(&frame, &sketch, edge)
            .map(|piece| piece.entity.id.clone())
    }

    fn path_edge(start: (f64, f64, f64), end: (f64, f64, f64)) -> ProfileEdge {
        ProfileEdge {
            name: None,
            start: Point3::new(start.0, start.1, start.2),
            end: Point3::new(end.0, end.1, end.2),
            middle: None,
            spline: None,
        }
    }

    #[test]
    fn edge_running_along_exactly_one_whole_curve_selects_it() {
        let id = SketchId::mint("test:design:sketch#path").expect("id");
        let entities = [
            line(&id, "first", (0.0, 0.0), (30.0, 0.0)),
            line(&id, "second", (30.0, 0.0), (30.0, 20.0)),
        ];
        let selected = run(&entities, &path_edge((30.0, 20.0, 0.0), (30.0, 0.0, 0.0)));
        assert_eq!(selected.as_ref(), Some(&entities[1].id));
    }

    #[test]
    fn partial_ambiguous_construction_and_off_plane_edges_select_nothing() {
        let id = SketchId::mint("test:design:sketch#path").expect("id");
        let long = line(&id, "long", (0.0, 0.0), (30.0, 0.0));
        let edge = path_edge((0.0, 0.0, 0.0), (30.0, 0.0, 0.0));
        assert!(run(std::slice::from_ref(&long), &edge).is_some());
        // The edge covers only part of the curve.
        assert!(run(
            std::slice::from_ref(&long),
            &path_edge((0.0, 0.0, 0.0), (20.0, 0.0, 0.0))
        )
        .is_none());
        // Two curves with the same extent leave the selection ambiguous.
        let twin = line(&id, "twin", (30.0, 0.0), (0.0, 0.0));
        assert!(run(&[long.clone(), twin], &edge).is_none());
        // A construction curve is not a path member.
        let mut construction = long.clone();
        construction.construction = true;
        assert!(run(&[construction], &edge).is_none());
        // An edge off the sketch plane has no sketch coordinates.
        assert!(run(
            std::slice::from_ref(&long),
            &path_edge((0.0, 0.0, 5.0), (30.0, 0.0, 5.0))
        )
        .is_none());
        // A curve of another sketch is ignored.
        let other = SketchId::mint("test:design:sketch#other").expect("id");
        assert!(run(&[line(&other, "far", (0.0, 0.0), (30.0, 0.0))], &edge).is_none());
    }
}

mod selected_path {
    use super::*;
    use crate::feature::profile::{EdgeName, ProfileBody, ProfileWire};
    use crate::feature::{
        PmDcKernelEntityLink, PmDcKernelEntityLinkPayload, KERNEL_ENTITY_LINK_TYPE,
    };
    use crate::pmdc::PmDcReference;
    use crate::record_identity::{Located, RecordTypeId};
    const NAMING_TYPE: u32 = 38;
    const BODY_ORDINAL: u32 = 30;
    const LINK_ORDINAL: u32 = 31;
    const WIRE_KEY: u32 = 7;
    const SKETCH_ORDINAL: u32 = 2;
    const TOKEN: &str = "segment";

    fn link() -> PmDcKernelEntityLink {
        Located::new(
            PmDcKernelEntityLinkPayload {
                save_version_major: 22,
                header_value: 0,
                header_id: 0,
                selection_source: 0,
                state: 4,
                body: PmDcReference::new(BODY_ORDINAL + 1, true).expect("body reference"),
                entity_id: WIRE_KEY,
                entity_type: NAMING_TYPE,
            },
            RecordTypeId::from_bytes(KERNEL_ENTITY_LINK_TYPE),
            cadmpeg_ir::identity_key!("segment"),
            LINK_ORDINAL,
        )
    }

    fn line(sketch: &SketchId, name: &str) -> ReadEntity {
        line_entity(sketch, name, Point2::new(0.0, 0.0), Point2::new(30.0, 0.0))
    }

    /// Resolves a one-edge path wire against the line `named` and, when
    /// `twin` holds, a coincident line `unnamed`. The edge name joins to
    /// `named` when `join_names` holds.
    fn resolve(join_names: bool, twin: bool) -> Option<SelectedPath> {
        resolve_with_tail(join_names, twin, None)
    }

    fn resolve_with_tail(
        join_names: bool,
        twin: bool,
        tail: Option<ProfileEdge>,
    ) -> Option<SelectedPath> {
        let id = SketchId::mint("test:design:sketch#path").expect("id");
        let sketch = plane_sketch(&id);
        let mut entities = vec![line(&id, "named")];
        if twin {
            entities.push(line(&id, "unnamed"));
        }
        let mut body = ProfileBody {
            segment_token: cadmpeg_ir::identity_key!("segment"),
            record_ordinal: BODY_ORDINAL,
            wires: vec![ProfileWire {
                key: u64::from(WIRE_KEY),
                edges: vec![ProfileEdge {
                    name: Some(EdgeName {
                        naming_type: i64::from(NAMING_TYPE),
                        associative_id: 5,
                    }),
                    start: Point3::new(0.0, 0.0, 0.0),
                    end: Point3::new(30.0, 0.0, 0.0),
                    middle: None,
                    spline: None,
                }],
            }],
        };
        if let Some(tail) = tail {
            body.wires[0].edges.push(tail);
        }
        let links = [link()];
        let bodies = [body];
        let mut index = ProfileIndex::new(&bodies, &links, &[], &[], &entities);
        if join_names {
            index.curves.insert(
                (TOKEN, SKETCH_ORDINAL, 5),
                Some(entities[0].id.as_str().to_owned()),
            );
        }
        index.selected_path(
            TOKEN,
            LINK_ORDINAL,
            "native".to_owned(),
            &[(SKETCH_ORDINAL, &sketch)],
        )
    }

    fn selected(path: &SelectedPath) -> Option<&[SketchEntityId]> {
        match &path.reference {
            PathRead::Curves { curves, .. } => Some(curves.as_slice()),
            PathRead::Native(_) | PathRead::Wire { .. } => None,
        }
    }

    #[test]
    fn a_named_wire_joins_by_name_beside_a_coincident_unnamed_curve() {
        let path = resolve(true, true).expect("path");
        let named = SketchEntityId::mint("test:design:sketch-entity#named").expect("id");
        assert_eq!(selected(&path), Some([named].as_slice()));
        assert_eq!(path.names, [5]);
        assert_eq!(
            path.curves,
            [PathCurve::Line {
                start: Point3::new(0.0, 0.0, 0.0),
                end: Point3::new(30.0, 0.0, 0.0),
            }]
        );
    }

    #[test]
    fn a_planar_prefix_keeps_the_complete_spatial_path_native() {
        for height in [10.0, 15.0] {
            let end = Point3::new(30.0, 20.0, height);
            let path = resolve_with_tail(
                true,
                false,
                Some(ProfileEdge {
                    name: Some(EdgeName {
                        naming_type: i64::from(NAMING_TYPE),
                        associative_id: 6,
                    }),
                    start: Point3::new(30.0, 0.0, 0.0),
                    end,
                    middle: None,
                    spline: None,
                }),
            )
            .expect("complete selected wire");
            assert!(matches!(&path.reference, PathRead::Native(value) if value == "native"));
            assert_eq!(path.names, [5, 6]);
            assert_eq!(path.endpoints, [Point3::new(0.0, 0.0, 0.0), end]);
            assert!(path.curves.is_empty());
            // A native path has no spans, so only a circular new body is typed
            // along it.
            assert!(path.spans.is_empty());
            assert!(!path.tangent);
        }
    }

    #[test]
    fn a_wire_without_curve_names_joins_by_geometry() {
        let path = resolve(false, false).expect("path");
        let named = SketchEntityId::mint("test:design:sketch-entity#named").expect("id");
        assert_eq!(selected(&path), Some([named].as_slice()));
        // Two curves with the extent of the edge leave the join without a
        // unique curve.
        let ambiguous = resolve(false, true).expect("path");
        assert!(selected(&ambiguous).is_none());
        assert!(ambiguous.curves.is_empty());
    }

    /// A named sketch line from its start to its end.
    type Segment<'a> = (&'a str, (f64, f64), (f64, f64));

    fn segment(name: &str, sketch: &SketchId, start: (f64, f64), end: (f64, f64)) -> ReadEntity {
        line_entity(
            sketch,
            name,
            Point2::new(start.0, start.1),
            Point2::new(end.0, end.1),
        )
    }

    fn edge(name: Option<i64>, start: (f64, f64), end: (f64, f64)) -> ProfileEdge {
        ProfileEdge {
            name: name.map(|associative_id| EdgeName {
                naming_type: i64::from(NAMING_TYPE),
                associative_id,
            }),
            start: Point3::new(start.0, start.1, 0.0),
            end: Point3::new(end.0, end.1, 0.0),
            middle: None,
            spline: None,
        }
    }

    /// Resolves an offset construction wire whose named edges `5` and `6`
    /// run along the sketch lines `floor` and `wall`, with an unnamed edge
    /// between them, against the sketch curves `curves`.
    fn open_path(edges: Vec<ProfileEdge>, curves: &[Segment<'_>]) -> Option<Vec<SketchEntityId>> {
        let id = SketchId::mint("test:design:sketch#open").expect("id");
        let sketch = plane_sketch(&id);
        let entities: Vec<_> = curves
            .iter()
            .map(|(name, start, end)| segment(name, &id, *start, *end))
            .collect();
        let body = ProfileBody {
            segment_token: cadmpeg_ir::identity_key!("segment"),
            record_ordinal: BODY_ORDINAL,
            wires: vec![ProfileWire {
                key: u64::from(WIRE_KEY),
                edges,
            }],
        };
        let links = [link()];
        let bodies = [body];
        let mut index = ProfileIndex::new(&bodies, &links, &[], &[], &entities);
        for (name, entity) in [5, 6].into_iter().zip(&entities) {
            index.curves.insert(
                (TOKEN, SKETCH_ORDINAL, name),
                Some(entity.id.as_str().to_owned()),
            );
        }
        index.named_open_path(TOKEN, LINK_ORDINAL, SKETCH_ORDINAL, &sketch)
    }

    fn offset_wire() -> Vec<ProfileEdge> {
        vec![
            edge(Some(5), (0.0, 2.0), (47.0, 2.0)),
            edge(None, (47.0, 2.0), (48.0, 3.0)),
            edge(Some(6), (48.0, 3.0), (48.0, 30.0)),
        ]
    }

    #[test]
    fn named_wire_edges_select_an_open_chain_of_sketch_curves_in_wire_order() {
        let l_shape = [
            ("floor", (0.0, 0.0), (50.0, 0.0)),
            ("wall", (50.0, 0.0), (50.0, 30.0)),
        ];
        let ids = open_path(offset_wire(), &l_shape).expect("open path");
        let expected: Vec<_> = ["floor", "wall"]
            .iter()
            .map(|name| {
                SketchEntityId::mint(format!("test:design:sketch-entity#{name}")).expect("id")
            })
            .collect();
        assert_eq!(ids, expected);
        // An unnamed first or last edge, or curves that do not chain, select
        // no path.
        let mut unnamed_end = offset_wire();
        unnamed_end.push(edge(None, (48.0, 30.0), (48.0, 31.0)));
        assert!(open_path(unnamed_end, &l_shape).is_none());
        let apart = [
            ("floor", (0.0, 0.0), (50.0, 0.0)),
            ("wall", (60.0, 0.0), (60.0, 30.0)),
        ];
        assert!(open_path(offset_wire(), &apart).is_none());
        let closed = [
            ("floor", (0.0, 0.0), (50.0, 0.0)),
            ("wall", (50.0, 0.0), (0.0, 0.0)),
        ];
        assert!(open_path(offset_wire(), &closed).is_none());
    }

    /// The edge count of the wire whose edges carry `names` of the given
    /// naming type.
    fn numbered(names: &[i64], naming_type: i64) -> Option<usize> {
        let edges = names
            .iter()
            .enumerate()
            .map(|(at, name)| {
                let x = f64::from(u32::try_from(at).expect("edge"));
                let mut edge = edge(Some(*name), (x, 0.0), (x + 1.0, 0.0));
                edge.name = Some(EdgeName {
                    naming_type,
                    associative_id: *name,
                });
                edge
            })
            .collect();
        let body = ProfileBody {
            segment_token: cadmpeg_ir::identity_key!("segment"),
            record_ordinal: BODY_ORDINAL,
            wires: vec![ProfileWire {
                key: u64::from(WIRE_KEY),
                edges,
            }],
        };
        let links = [link()];
        let bodies = [body];
        let index = ProfileIndex::new(&bodies, &links, &[], &[], &[]);
        index.numbered_edge_count(TOKEN, LINK_ORDINAL)
    }

    #[test]
    fn a_numbered_wire_names_its_edges_one_to_n_with_the_link_naming_type() {
        let naming = i64::from(NAMING_TYPE);
        let face_loop = |names: &[i64]| numbered(names, naming);
        assert_eq!(face_loop(&[1, 2, 3]), Some(3));
        assert_eq!(face_loop(&[3, 1, 2]), Some(3));
        // Missing, repeated, or offset names are not the loop form.
        assert_eq!(face_loop(&[1, 2, 4]), None);
        assert_eq!(face_loop(&[1, 1, 2]), None);
        assert_eq!(face_loop(&[2, 3]), None);
        // Names of another naming type are not the numbering of the link.
        assert_eq!(numbered(&[1, 2, 3], naming + 1), None);
    }

    #[test]
    fn named_wire_curves_resolve_whole_curves_and_deduplicate_full_circles() {
        let id = SketchId::mint("test:design:sketch#split").expect("id");
        let sketch = plane_sketch(&id);
        let top = line_entity(&id, "top", Point2::new(0.0, 0.0), Point2::new(20.0, 0.0));
        let side = line_entity(&id, "side", Point2::new(20.0, 0.0), Point2::new(20.0, 10.0));
        let partial = line_entity(
            &id,
            "partial",
            Point2::new(20.0, 10.0),
            Point2::new(0.0, 10.0),
        );
        let circle = ReadEntity {
            id: SketchEntityId::mint("test:design:sketch-entity#circle").expect("id"),
            sketch: id.clone(),
            curve: ReadCurve::geometric(PlanarCurve::Circle {
                center: FinitePoint2::new(Point2::new(10.0, 5.0)).expect("center"),
                radius: cadmpeg_ir::scalar::PositiveLength::new(3.0).expect("radius"),
            }),
            construction: false,
            native_ref: None,
            endpoint_refs: Vec::new(),
        };
        let entities = vec![top, side, partial, circle];
        let body = ProfileBody {
            segment_token: cadmpeg_ir::identity_key!("segment"),
            record_ordinal: BODY_ORDINAL,
            wires: vec![ProfileWire {
                key: u64::from(WIRE_KEY),
                edges: vec![
                    edge(Some(5), (0.0, 0.0), (20.0, 0.0)),
                    edge(Some(6), (20.0, 0.0), (20.0, 10.0)),
                ],
            }],
        };
        let links = [link()];
        let bodies = [body];
        let mut index = ProfileIndex::new(&bodies, &links, &[], &[], &entities);
        index.curves.insert(
            (TOKEN, SKETCH_ORDINAL, 5),
            Some(entities[0].id.as_str().to_owned()),
        );
        index.curves.insert(
            (TOKEN, SKETCH_ORDINAL, 6),
            Some(entities[1].id.as_str().to_owned()),
        );
        index.curves.insert(
            (TOKEN, SKETCH_ORDINAL, 7),
            Some(entities[2].id.as_str().to_owned()),
        );
        index.curves.insert(
            (TOKEN, SKETCH_ORDINAL, 8),
            Some(entities[3].id.as_str().to_owned()),
        );
        assert_eq!(
            index.named_wire_curves(TOKEN, SKETCH_ORDINAL, &sketch, &[LINK_ORDINAL]),
            Some(vec![entities[0].id.clone(), entities[1].id.clone()])
        );

        // Partial edges are refused.
        let mut partial_body = ProfileBody {
            segment_token: cadmpeg_ir::identity_key!("segment"),
            record_ordinal: BODY_ORDINAL,
            wires: vec![ProfileWire {
                key: u64::from(WIRE_KEY),
                edges: vec![edge(Some(7), (20.0, 10.0), (10.0, 10.0))],
            }],
        };
        let partial_bodies = [partial_body.clone()];
        let mut partial_index = ProfileIndex::new(&partial_bodies, &links, &[], &[], &entities);
        partial_index.curves = index.curves.clone();
        assert!(partial_index
            .named_wire_curves(TOKEN, SKETCH_ORDINAL, &sketch, &[LINK_ORDINAL])
            .is_none());

        // Full circles split across two edges deduplicate to one entity id.
        partial_body.wires[0].edges = vec![
            edge(Some(8), (13.0, 5.0), (7.0, 5.0)),
            edge(Some(8), (7.0, 5.0), (13.0, 5.0)),
        ];
        let circle_bodies = [partial_body];
        let mut circle_index = ProfileIndex::new(&circle_bodies, &links, &[], &[], &entities);
        circle_index.curves = index.curves.clone();
        assert_eq!(
            circle_index.named_wire_curves(TOKEN, SKETCH_ORDINAL, &sketch, &[LINK_ORDINAL]),
            Some(vec![entities[3].id.clone()])
        );

        // Incomplete sketches and construction curves are refused.
        circle_index
            .incomplete_sketches
            .insert((TOKEN, SKETCH_ORDINAL), Vec::new());
        assert!(circle_index
            .named_wire_curves(TOKEN, SKETCH_ORDINAL, &sketch, &[LINK_ORDINAL])
            .is_none());
    }
}

fn line_edge(start: [f64; 3], end: [f64; 3]) -> (ProfileEdge, SweepCurve) {
    let (start, end) = (
        Point3::new(start[0], start[1], start[2]),
        Point3::new(end[0], end[1], end[2]),
    );
    (
        ProfileEdge {
            name: None,
            start,
            end,
            middle: None,
            spline: None,
        },
        SweepCurve::Line { start, end },
    )
}

/// A quarter circle of radius 10 about the origin of the XY plane, from the
/// point (10, 0, 0) to the point (0, 10, 0).
fn quarter_arc() -> (ProfileEdge, SweepCurve) {
    let half = 10.0 * std::f64::consts::FRAC_1_SQRT_2;
    (
        ProfileEdge {
            name: None,
            start: Point3::new(10.0, 0.0, 0.0),
            end: Point3::new(0.0, 10.0, 0.0),
            middle: Some(Point3::new(half, half, 0.0)),
            spline: None,
        },
        SweepCurve::Arc {
            center: Point3::new(0.0, 0.0, 0.0),
            radius: 10.0,
            normal: Vector3::new(0.0, 0.0, 1.0),
        },
    )
}

#[test]
fn a_line_tangent_to_the_end_of_an_arc_continues_the_path() {
    // The tangent of the quarter circle at (0, 10, 0) is the -x direction, so
    // a line from there toward -x continues it, in either edge direction.
    let (arc, arc_curve) = quarter_arc();
    for (from, to) in [
        ([0.0, 10.0, 0.0], [-5.0, 10.0, 0.0]),
        ([-5.0, 10.0, 0.0], [0.0, 10.0, 0.0]),
    ] {
        let (line, line_curve) = line_edge(from, to);
        assert!(tangent_continuous(
            &[arc.clone(), line],
            &[arc_curve, line_curve]
        ));
    }
}

#[test]
fn a_corner_a_cusp_and_an_arc_without_a_middle_do_not_continue_the_path() {
    let (arc, arc_curve) = quarter_arc();
    // A line from (0, 10, 0) along +y leaves the arc at a right angle.
    let (corner, corner_curve) = line_edge([0.0, 10.0, 0.0], [0.0, 15.0, 0.0]);
    assert!(!tangent_continuous(
        &[arc.clone(), corner],
        &[arc_curve, corner_curve]
    ));
    // A line from (0, 10, 0) along +x doubles back over the arc tangent.
    let (cusp, cusp_curve) = line_edge([0.0, 10.0, 0.0], [5.0, 10.0, 0.0]);
    assert!(!tangent_continuous(
        &[arc.clone(), cusp],
        &[arc_curve, cusp_curve]
    ));
    let (line, line_curve) = line_edge([0.0, 10.0, 0.0], [-5.0, 10.0, 0.0]);
    let mut open = arc;
    open.middle = None;
    assert!(!tangent_continuous(&[open, line], &[arc_curve, line_curve]));
    // Edges that share no point are not a chain.
    let (apart, apart_curve) = line_edge([1.0, 1.0, 1.0], [2.0, 2.0, 2.0]);
    let (first, first_curve) = line_edge([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    assert!(!tangent_continuous(
        &[first, apart],
        &[first_curve, apart_curve]
    ));
}

#[test]
fn collinear_lines_continue_the_path_and_a_closed_chain_closes() {
    let (first, first_curve) = line_edge([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]);
    let (second, second_curve) = line_edge([1.0, 0.0, 0.0], [3.0, 0.0, 0.0]);
    assert!(tangent_continuous(
        &[first.clone(), second],
        &[first_curve, second_curve]
    ));
    let sides = [
        ([0.0, 0.0, 0.0], [1.0, 0.0, 0.0]),
        ([1.0, 1.0, 0.0], [1.0, 0.0, 0.0]),
        ([1.0, 1.0, 0.0], [0.0, 0.0, 0.0]),
    ]
    .map(|(from, to)| line_edge(from, to).0);
    assert!(closed_chain(&sides));
    assert!(!closed_chain(&sides[..2]));
    assert!(!closed_chain(&[]));
}
