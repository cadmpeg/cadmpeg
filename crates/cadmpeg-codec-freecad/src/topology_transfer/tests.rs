// SPDX-License-Identifier: Apache-2.0
use super::HashMap;
use super::{
    bounded_pcurve_range, close_radial_rings, edge_endpoint_uses, is_identity,
    normalize_occt_curve_range, normalize_pcurve_parameter_range, occurrence_label,
    pcurve_geometry, select_exact_curve_representation, select_pcurve_representation,
    source_topology_indices, unique_fallback_polygon_representation, IndexedPolygon, Located,
    Locations, OccurrenceKey, PcurveSelection, SourceOccurrenceKey, Tables,
};
use crate::brep::{
    surface_parameter_affine, TextCurve, TextCurve2d, TextEdgeRepresentation, TextLocation,
    TextOrientation, TextShapeKind, TextShapeUse, TextSurface, TextTShape, TextTShapeGeometry,
};
use crate::test_support::test_archive::{archive_entries, assert_valid_document};
use crate::FcstdCodec;
use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::{pcurve::PcurveGeometry, SolvedCurveGeometry, SolvedSurfaceGeometry};
use cadmpeg_ir::ids::{CoedgeId, EdgeId, LoopId};
use cadmpeg_ir::math::{Point3, Vector3};
use cadmpeg_ir::scalar::FiniteReal;
use cadmpeg_ir::topology::{Coedge, Sense};
use cadmpeg_ir::transform::Transform;
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;

const EPS_RANGE_PAD: f64 = 1.0e-11;

fn admitted_range(values: [f64; 2]) -> [FiniteReal; 2] {
    values.map(|value| FiniteReal::new(value).expect("finite test endpoint"))
}

fn raw_range(values: [FiniteReal; 2]) -> [f64; 2] {
    values.map(FiniteReal::get)
}

fn translation(x: f64, y: f64, z: f64) -> Transform {
    Transform::affine([[1.0, 0.0, 0.0, x], [0.0, 1.0, 0.0, y], [0.0, 0.0, 1.0, z]])
        .expect("translation is affine")
}

fn test_indexed_polygon(
    nodes: Vec<cadmpeg_ir::units::FinitePoint3>,
    parameters: Option<Vec<FiniteReal>>,
    deflection: cadmpeg_ir::scalar::NonNegativeReal,
) -> Result<IndexedPolygon, CodecError> {
    IndexedPolygon::try_new(nodes, parameters, deflection)
}

fn geometry_for_kind(kind: TextShapeKind) -> TextTShapeGeometry {
    match kind {
        TextShapeKind::Vertex => TextTShapeGeometry::Vertex {
            tolerance: cadmpeg_ir::scalar::FiniteReal::ZERO,
            point: cadmpeg_ir::units::FinitePoint3::ZERO,
            representations: Vec::new(),
        },
        TextShapeKind::Edge => TextTShapeGeometry::Edge {
            tolerance: cadmpeg_ir::scalar::FiniteReal::ZERO,
            same_parameter: false,
            same_range: false,
            degenerated: false,
            representations: Vec::new(),
        },
        TextShapeKind::Face => TextTShapeGeometry::Face {
            natural_restriction: false,
            tolerance: cadmpeg_ir::scalar::FiniteReal::ZERO,
            surface: None,
            location: crate::brep::LocationRef::Identity,
            triangulation: None,
        },
        TextShapeKind::Wire => TextTShapeGeometry::Wire,
        TextShapeKind::Shell => TextTShapeGeometry::Shell,
        TextShapeKind::Solid => TextTShapeGeometry::Solid,
        TextShapeKind::CompSolid => TextTShapeGeometry::CompSolid,
        TextShapeKind::Compound => TextTShapeGeometry::Compound,
    }
}

const EPS_COLOR_COMPONENT: f64 = 1.0e-6;

#[test]
fn indexed_polygon_admits_only_aligned_parameters() {
    let node = cadmpeg_ir::units::FinitePoint3::ZERO;
    let deflection = cadmpeg_ir::scalar::NonNegativeReal::ZERO;
    assert!(test_indexed_polygon(vec![node], Some(vec![]), deflection).is_err());
    let polygon = test_indexed_polygon(
        vec![node],
        Some(vec![
            cadmpeg_ir::scalar::FiniteReal::new(2.0).expect("finite")
        ]),
        deflection,
    )
    .unwrap();
    assert_eq!(
        polygon.samples.to_raw(),
        cadmpeg_ir::geometry::sampled::PolylineSamples::Parameterized {
            vertices: vec![cadmpeg_ir::geometry::sampled::PolylineVertex {
                parameter: 2.0,
                point: node.get()
            }]
            .try_into()
            .expect("nonempty polyline fixture")
        }
    );
    assert!(test_indexed_polygon(vec![node], None, deflection).is_ok());
}

#[test]
fn neutral_identity_keys_use_native_identity_independent_of_matrix_rounding() {
    let first = Located {
        transform: translation(258.75, 0.0, -1.4e-14),
        identity: 1,
    };
    let same_chain = Located {
        transform: translation(258.75, 0.0, 0.0),
        identity: 1,
    };
    let distinct_chain = Located {
        transform: first.transform,
        identity: 2,
    };
    assert_eq!(
        OccurrenceKey::new(7, first),
        OccurrenceKey::new(7, same_chain)
    );
    assert_eq!(
        SourceOccurrenceKey::new(7, first),
        SourceOccurrenceKey::new(7, same_chain)
    );
    assert_eq!(OccurrenceKey::new(7, first).0, occurrence_label(7, first));
    assert_ne!(
        OccurrenceKey::new(7, first),
        OccurrenceKey::new(7, distinct_chain)
    );
    assert_ne!(
        SourceOccurrenceKey::new(7, first),
        SourceOccurrenceKey::new(7, distinct_chain)
    );
    assert_ne!(
        OccurrenceKey::new(7, Located::identity()),
        OccurrenceKey::new(
            7,
            Located {
                transform: Transform::identity(),
                identity: 1
            }
        )
    );
    assert!(is_identity(Transform::identity()));
    assert!(!is_identity(translation(0.5e-12, 0.0, 0.0)));
}

fn test_source_topology_indices(
    tables: Tables<'_>,
) -> Result<HashMap<(TextShapeKind, SourceOccurrenceKey), usize>, super::LocationIdentityError> {
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy)?;
    let mut locations = Locations::new(&ctx, tables)?;
    source_topology_indices(&ctx, tables, &mut locations)
}

#[test]
fn source_indices_span_root_order_and_deduplicate_repeated_placements() {
    let translated = translation(10.0, 0.0, 0.0);
    let locations = [TextLocation {
        factors: Vec::new(),
        transform: translated,
    }];
    let tshapes = [TextTShape {
        geometry: geometry_for_kind(TextShapeKind::Edge),
        flags: [false; 7],
        children: Vec::new(),
    }];
    let roots = [
        TextShapeUse {
            shape: 1,
            orientation: TextOrientation::Forward,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 1,
            orientation: TextOrientation::Reversed,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 1,
            orientation: TextOrientation::Forward,
            location: 1.into(),
        },
    ];
    let tables = Tables {
        locations: &locations,
        curve2ds: &[],
        curves: &[],
        surfaces: &[],
        polygons3d: &[],
        polygons_on_triangulations: &[],
        tshapes: &crate::brep::TextTShapes::from(tshapes.to_vec()),
        triangulations: &[],
        roots: &roots,
    };

    let indices = test_source_topology_indices(tables).expect("valid locations");

    assert_eq!(
        indices.get(&(
            TextShapeKind::Edge,
            SourceOccurrenceKey::new(1, Located::identity()),
        )),
        Some(&1)
    );
    assert_eq!(
        indices.get(&(
            TextShapeKind::Edge,
            SourceOccurrenceKey::new(
                1,
                Located {
                    transform: translated,
                    identity: 1
                }
            ),
        )),
        Some(&2)
    );
}

#[test]
fn repeated_source_roots_index_one_vertex_occurrence() {
    let tshapes = crate::brep::TextTShapes::from(vec![TextTShape {
        geometry: geometry_for_kind(TextShapeKind::Vertex),
        flags: [false; 7],
        children: Vec::new(),
    }]);
    let roots: Vec<_> = (0..128)
        .map(|_| TextShapeUse {
            shape: 1,
            orientation: TextOrientation::Forward,
            location: 0.into(),
        })
        .collect();
    let tables = Tables {
        locations: &[],
        curve2ds: &[],
        curves: &[],
        surfaces: &[],
        polygons3d: &[],
        polygons_on_triangulations: &[],
        tshapes: &tshapes,
        triangulations: &[],
        roots: &roots,
    };
    let indices = test_source_topology_indices(tables).expect("source topology indices");
    assert_eq!(indices.len(), 1);
    assert_eq!(
        indices.get(&(
            TextShapeKind::Vertex,
            SourceOccurrenceKey::new(1, Located::identity()),
        )),
        Some(&1)
    );
}

#[test]
fn source_indices_follow_depth_first_topology_order() {
    let use_shape = |shape: usize| TextShapeUse {
        shape,
        orientation: TextOrientation::Forward,
        location: 0.into(),
    };
    let empty = |kind: TextShapeKind, children: Vec<usize>| TextTShape {
        geometry: geometry_for_kind(kind),
        flags: [false; 7],
        children: children.into_iter().map(use_shape).collect(),
    };
    let tshapes = vec![
        empty(TextShapeKind::Compound, vec![2, 3]),
        empty(TextShapeKind::Solid, vec![4]),
        empty(TextShapeKind::Solid, vec![5]),
        empty(TextShapeKind::Shell, vec![6]),
        empty(TextShapeKind::Shell, vec![7]),
        empty(TextShapeKind::Face, vec![8]),
        empty(TextShapeKind::Face, vec![9]),
        empty(TextShapeKind::Wire, vec![10]),
        empty(TextShapeKind::Wire, vec![11]),
        empty(TextShapeKind::Edge, vec![12, 13]),
        empty(TextShapeKind::Edge, vec![14, 15]),
        empty(TextShapeKind::Vertex, Vec::new()),
        empty(TextShapeKind::Vertex, Vec::new()),
        empty(TextShapeKind::Vertex, Vec::new()),
        empty(TextShapeKind::Vertex, Vec::new()),
    ];
    let roots = [use_shape(1)];
    let tables = Tables {
        locations: &[],
        curve2ds: &[],
        curves: &[],
        surfaces: &[],
        polygons3d: &[],
        polygons_on_triangulations: &[],
        tshapes: &crate::brep::TextTShapes::from(tshapes),
        triangulations: &[],
        roots: &roots,
    };
    let indices = test_source_topology_indices(tables).expect("valid locations");
    let index =
        |kind, shape| indices.get(&(kind, SourceOccurrenceKey::new(shape, Located::identity())));

    assert_eq!(index(TextShapeKind::Compound, 1), Some(&1));
    assert_eq!(index(TextShapeKind::Solid, 2), Some(&1));
    assert_eq!(index(TextShapeKind::Solid, 3), Some(&2));
    assert_eq!(index(TextShapeKind::Shell, 4), Some(&1));
    assert_eq!(index(TextShapeKind::Shell, 5), Some(&2));
    assert_eq!(index(TextShapeKind::Face, 6), Some(&1));
    assert_eq!(index(TextShapeKind::Face, 7), Some(&2));
    assert_eq!(index(TextShapeKind::Wire, 8), Some(&1));
    assert_eq!(index(TextShapeKind::Wire, 9), Some(&2));
    assert_eq!(index(TextShapeKind::Edge, 10), Some(&1));
    assert_eq!(index(TextShapeKind::Edge, 11), Some(&2));
    assert_eq!(index(TextShapeKind::Vertex, 12), Some(&1));
    assert_eq!(index(TextShapeKind::Vertex, 13), Some(&2));
    assert_eq!(index(TextShapeKind::Vertex, 14), Some(&3));
    assert_eq!(index(TextShapeKind::Vertex, 15), Some(&4));
}

#[test]
fn source_indices_stop_at_nested_same_kind_shapes() {
    let use_shape = |shape: usize| TextShapeUse {
        shape,
        orientation: TextOrientation::Forward,
        location: 0.into(),
    };
    let empty = |kind: TextShapeKind, children: Vec<usize>| TextTShape {
        geometry: geometry_for_kind(kind),
        flags: [false; 7],
        children: children.into_iter().map(use_shape).collect(),
    };
    let tshapes = vec![
        empty(TextShapeKind::Compound, vec![2, 2, 4]),
        empty(TextShapeKind::Compound, vec![3]),
        empty(TextShapeKind::Solid, Vec::new()),
        empty(TextShapeKind::Compound, Vec::new()),
    ];
    let roots = [use_shape(1)];
    let tables = Tables {
        locations: &[],
        curve2ds: &[],
        curves: &[],
        surfaces: &[],
        polygons3d: &[],
        polygons_on_triangulations: &[],
        tshapes: &crate::brep::TextTShapes::from(tshapes),
        triangulations: &[],
        roots: &roots,
    };

    let indices = test_source_topology_indices(tables).expect("valid locations");

    assert_eq!(
        indices.get(&(
            TextShapeKind::Compound,
            SourceOccurrenceKey::new(1, Located::identity()),
        )),
        Some(&1)
    );
    assert_eq!(
        indices.get(&(
            TextShapeKind::Compound,
            SourceOccurrenceKey::new(2, Located::identity()),
        )),
        None
    );
    assert_eq!(
        indices.get(&(
            TextShapeKind::Compound,
            SourceOccurrenceKey::new(4, Located::identity()),
        )),
        None
    );
    assert_eq!(
        indices.get(&(
            TextShapeKind::Solid,
            SourceOccurrenceKey::new(3, Located::identity()),
        )),
        Some(&1)
    );
}

#[test]
fn endpoint_selection_requires_unique_oriented_direct_children() {
    let children = [
        TextShapeUse {
            shape: 1,
            orientation: TextOrientation::Forward,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 2,
            orientation: TextOrientation::Internal,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 4,
            orientation: TextOrientation::Reversed,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 5,
            orientation: TextOrientation::External,
            location: 0.into(),
        },
    ];
    let (start, end) = edge_endpoint_uses(9, &children).expect("endpoint uses");
    assert_eq!(start.shape, 1);
    assert_eq!(end.shape, 4);

    let closed = [
        TextShapeUse {
            shape: 7,
            orientation: TextOrientation::Forward,
            location: 0.into(),
        },
        TextShapeUse {
            shape: 7,
            orientation: TextOrientation::Reversed,
            location: 0.into(),
        },
    ];
    let (start, end) = edge_endpoint_uses(9, &closed).expect("closed edge endpoints");
    assert_eq!(start.shape, end.shape);

    assert!(matches!(
        edge_endpoint_uses(9, &children[..2]),
        Err(CodecError::Malformed(_))
    ));
    let duplicate_forward = [
        children[0].clone(),
        TextShapeUse {
            shape: 3,
            orientation: TextOrientation::Forward,
            location: 0.into(),
        },
        children[2].clone(),
    ];
    assert!(matches!(
        edge_endpoint_uses(9, &duplicate_forward),
        Err(CodecError::Malformed(_))
    ));
    let duplicate_reversed = [
        children[0].clone(),
        children[2].clone(),
        TextShapeUse {
            shape: 5,
            orientation: TextOrientation::Reversed,
            location: 0.into(),
        },
    ];
    assert!(matches!(
        edge_endpoint_uses(9, &duplicate_reversed),
        Err(CodecError::Malformed(_))
    ));
}

#[test]
fn edge_representation_selection_follows_family_rules() {
    let representation = |kind, primary| match kind {
        1 => TextEdgeRepresentation::Curve3d {
            curve: primary,
            location: 0,
            parameter_range: [cadmpeg_ir::scalar::FiniteReal::ZERO; 2],
        },
        2 => TextEdgeRepresentation::Pcurve {
            curve: primary,
            surface: 0,
            location: 0,
            parameter_range: [cadmpeg_ir::scalar::FiniteReal::ZERO; 2],
            uv_endpoints: None,
        },
        5 => TextEdgeRepresentation::Polygon3d {
            polygon: primary,
            location: 0,
        },
        6 => TextEdgeRepresentation::PolygonOnTriangulation {
            polygon: primary,
            triangulation: 0,
            location: 0,
        },
        _ => panic!("test helper kind {kind}"),
    };
    let point = |x, y, z| cadmpeg_ir::units::FinitePoint3::new(Point3::new(x, y, z)).unwrap();
    let vector = |x, y, z| cadmpeg_ir::units::FiniteVector3::new(Vector3::new(x, y, z)).unwrap();
    let curves = [
        TextCurve::Line {
            origin: point(0.0, 0.0, 0.0),
            direction: vector(1.0, 0.0, 0.0),
        },
        TextCurve::Line {
            origin: point(0.0, 0.0, 0.0),
            direction: vector(1.0, 0.0, 0.0),
        },
        TextCurve::Line {
            origin: point(0.0, 1.0, 0.0),
            direction: vector(1.0, 0.0, 0.0),
        },
    ];
    let tables = Tables {
        locations: &[],
        curve2ds: &[],
        curves: &curves,
        surfaces: &[],
        polygons3d: &[],
        polygons_on_triangulations: &[],
        tshapes: &crate::brep::TextTShapes::default(),
        triangulations: &[],
        roots: &[],
    };
    let equivalent_exact = [representation(1, 1), representation(1, 2)];
    let selected = select_exact_curve_representation(7, &equivalent_exact, &tables)
        .expect("equivalent exact curves")
        .expect("exact curve");
    assert_eq!(selected.0, 0);

    let distinct_exact = [representation(1, 1), representation(1, 3)];
    assert!(matches!(
        select_exact_curve_representation(7, &distinct_exact, &tables),
        Err(CodecError::Malformed(_))
    ));

    let fallback = [representation(5, 1), representation(6, 1)];
    assert!(matches!(
        unique_fallback_polygon_representation(7, &fallback),
        Err(CodecError::Malformed(_))
    ));

    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).unwrap();
    let locations = Locations::new(&ctx, tables).unwrap();
    let matching_pcurves = [representation(2, 1), representation(2, 1)];
    let selected = select_pcurve_representation(
        &matching_pcurves,
        &tables,
        &locations,
        Located::identity(),
        0,
        Located::identity(),
    )
    .unwrap();
    assert!(matches!(selected, PcurveSelection::Selected(1, _)));

    let exact_precedes_polygon = [representation(5, 1), representation(1, 1)];
    let selected = select_exact_curve_representation(7, &exact_precedes_polygon, &tables)
        .expect("exact curve after polygon")
        .expect("exact curve");
    assert_eq!(selected.0, 1);
}

#[test]
fn pcurve_selection_requires_exact_composed_location() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 2
1
1 0 0 0
0 1 0 0
0 0 1 0
1
1 0 0 0
0 1 0 0
0 0 1 5e-13
Curve2ds 2
1 0.25 0 1 0
1 0 0 1 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 5
Ve 1.0e-7
0 0 0
0 0
0101101
*
Ve 1.0e-7
1 0 0
0 0
0101101
*
Ed
1.0e-7 1 1 0
1 1 0 0 1
2 2 1 2 0 1
2 1 1 0 0 1
0
0101000
+5 0 -4 0 *
Wi
0101000
+3 0 *
Fa
0 1.0e-7 1 0
1101000
+2 0 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("exact pcurve location selection");
    let pcurve_id = &result.ir().geometry.coedges[0].pcurves[0].pcurve;
    let pcurve = result
        .ir()
        .geometry
        .pcurves
        .iter()
        .find(|pcurve| pcurve.id == *pcurve_id)
        .expect("selected pcurve");
    match &pcurve.geometry {
        PcurveGeometry::Line(line_pcurve) => {
            let origin = line_pcurve.origin().as_raw();
            assert_eq!(origin.v, 0.0);
        }
        geometry => panic!("unexpected pcurve geometry: {geometry:?}"),
    }
}

#[test]
fn nearby_composed_locations_remain_distinct_in_neutral_transfer() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 3
1
1.000000000000000 0.000000000000000 0.000000000000000 0.000000000000000
0.000000000000000 1.000000000000000 0.000000000000000 0.000000000000000
0.000000000000000 0.000000000000000 1.000000000000000 0.000000000000000
1
1.000000000000000 0.000000000000000 0.000000000000000 0.000000000002000
0.000000000000000 1.000000000000000 0.000000000000000 0.000000000000000
0.000000000000000 0.000000000000000 1.000000000000000 0.000000000000000
1
1.000000000000000 0.000000000000000 0.000000000000000 0.000000000004000
0.000000000000000 1.000000000000000 0.000000000000000 0.000000000000000
0.000000000000000 0.000000000000000 1.000000000000000 0.000000000000000
Curve2ds 0
Curves 1
1 0.00000000000000000 0.00000000000000000 0.00000000000000000 1.00000000000000000 0.00000000000000000 0.00000000000000000
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 4
Ve
0.000000100000000
0.000000000000000 0.000000000000000 0.000000000000000
0 0

0101101
*
Ve
0.000000100000000
1.000000000000000 0.000000000000000 0.000000000000000
0 0

0101101
*
Ed
 0.000000100000000 1 1 0
1  1 0 0.000000000000000 1.000000000000000
0

0101000
+4 0 -3 0 *
Co

1100000
+2 2 +2 3 *

+1 1";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("nearby location transfer");
    let geometry = &result.ir().geometry;
    assert_eq!(geometry.edges.len(), 2);
    assert_eq!(geometry.points.len(), 4);
    assert_eq!(geometry.vertices.len(), 4);
    assert_eq!(geometry.curves.len(), 3);
    assert_eq!(geometry.regions.len(), 2);
    assert_eq!(geometry.shells.len(), 2);
    assert_ne!(geometry.edges[0].id, geometry.edges[1].id);
    assert_ne!(geometry.regions[0].id, geometry.regions[1].id);
}

#[test]
fn non_manifold_incidence_does_not_invent_a_radial_order() {
    let edge = EdgeId::mint("fcstd:test:edge#1").expect("identity grammar");
    let mut coedges = (0..3)
        .map(|index| {
            let id =
                CoedgeId::mint(format!("fcstd:test:coedge#{index}")).expect("identity grammar");
            Coedge {
                id: id.clone(),
                owner_loop: LoopId::mint(format!("fcstd:test:loop#{index}"))
                    .expect("identity grammar"),
                edge: edge.clone(),
                radial_next: id,
                sense: Sense::Forward,
                use_curve: None,
                pcurves: Vec::new(),
            }
        })
        .collect::<Vec<_>>();
    close_radial_rings(&mut coedges);
    assert!(coedges.iter().all(|coedge| coedge.radial_next == coedge.id));

    let mut four = (0..4)
        .map(|index| {
            let id = CoedgeId::mint(format!("fcstd:test:coedge#four-{index}"))
                .expect("identity grammar");
            Coedge {
                id: id.clone(),
                owner_loop: LoopId::mint(format!("fcstd:test:loop#four-{index}"))
                    .expect("identity grammar"),
                edge: edge.clone(),
                radial_next: id,
                sense: Sense::Forward,
                use_curve: None,
                pcurves: Vec::new(),
            }
        })
        .collect::<Vec<_>>();
    let original_ids = four
        .iter()
        .map(|coedge| coedge.radial_next.clone())
        .collect::<Vec<_>>();
    close_radial_rings(&mut four);
    assert_eq!(
        four.iter()
            .map(|coedge| &coedge.radial_next)
            .collect::<Vec<_>>(),
        original_ids.iter().collect::<Vec<_>>()
    );

    let id = CoedgeId::mint("fcstd:test:coedge#single").expect("identity grammar");
    let mut singleton = vec![Coedge {
        id: id.clone(),
        owner_loop: LoopId::mint("fcstd:test:loop#single").expect("identity grammar"),
        edge,
        radial_next: id.clone(),
        sense: Sense::Forward,
        use_curve: None,
        pcurves: Vec::new(),
    }];
    close_radial_rings(&mut singleton);
    assert_eq!(singleton[0].radial_next, id);
}

#[test]
fn occt_parabola_ranges_convert_to_step_parameters() {
    let geometry = SolvedCurveGeometry::Parabola(
        cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            4.0,
        )
        .unwrap(),
    );
    assert_eq!(
        normalize_occt_curve_range(&geometry, Some(admitted_range([-2.0, 4.0]))).map(raw_range),
        Some([-0.25, 0.5])
    );
    assert_eq!(normalize_occt_curve_range(&geometry, None), None);
}

#[test]
fn periodic_ranges_wrap_the_start_and_preserve_the_sweep() {
    let geometry = SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .unwrap(),
    );
    let [start, end] = normalize_occt_curve_range(
        &geometry,
        Some(admitted_range([-1.0e-15, std::f64::consts::FRAC_PI_2])),
    )
    .expect("periodic range");
    assert_eq!(start.get(), 0.0);
    assert!((end.get() - start.get() - (std::f64::consts::FRAC_PI_2 + 1.0e-15)).abs() < 1.0e-15);
}

#[test]
fn periodic_range_keeps_finite_endpoints_when_its_width_overflows() {
    let geometry = SolvedCurveGeometry::Circle(
        cadmpeg_ir::geometry::analytic::CircleCurve::try_new(
            Point3::new(0.0, 0.0, 0.0),
            Vector3::new(0.0, 0.0, 1.0),
            Vector3::new(1.0, 0.0, 0.0),
            1.0,
        )
        .expect("finite circle"),
    );
    assert_eq!(
        normalize_occt_curve_range(&geometry, Some(admitted_range([-f64::MAX, f64::MAX])))
            .map(raw_range),
        Some([-f64::MAX, f64::MAX])
    );
}

#[test]
fn collapsed_pcurve_ranges_are_unbounded() {
    assert_eq!(
        bounded_pcurve_range(false, Some(admitted_range([2.0, 2.0]))),
        None
    );
    assert_eq!(
        bounded_pcurve_range(true, Some(admitted_range([1.0, 3.0]))),
        None
    );
    assert_eq!(
        bounded_pcurve_range(false, Some(admitted_range([1.0, 3.0]))).map(raw_range),
        Some([1.0, 3.0])
    );
}

#[test]
fn adjacent_pcurve_domain_rounding_is_canonicalized() {
    let geometry = PcurveGeometry::Nurbs {
        nurbs: cadmpeg_ir::geometry::pcurve::PcurveNurbs::from_lanes(
            1,
            vec![2.0, 2.0, 4.0, 4.0],
            vec![
                cadmpeg_ir::math::Point2::new(0.0, 0.0),
                cadmpeg_ir::math::Point2::new(1.0, 0.0),
            ],
            None,
            false,
        )
        .unwrap(),
    };

    assert_eq!(
        normalize_pcurve_parameter_range(
            &geometry,
            Some(admitted_range([2.0 - EPS_RANGE_PAD, 4.0 + EPS_RANGE_PAD]))
        )
        .map(raw_range),
        Some([2.0, 4.0])
    );
    assert_eq!(
        normalize_pcurve_parameter_range(&geometry, Some(admitted_range([1.0, 5.0])))
            .map(raw_range),
        Some([1.0, 5.0])
    );
}

#[test]
fn indirect_analytic_frames_reverse_the_pcurve_u_parameter() {
    let origin = cadmpeg_ir::units::FinitePoint3::ZERO;
    let axis = cadmpeg_ir::units::FiniteVector3::new(Vector3::new(0.0, 0.0, 1.0)).unwrap();
    let reference = cadmpeg_ir::units::FiniteVector3::new(Vector3::new(1.0, 0.0, 0.0)).unwrap();
    let surface = TextSurface::Sphere {
        center: origin,
        axis,
        ref_direction: reference,
        radius: cadmpeg_ir::scalar::FiniteReal::ONE,
        u_reversed: true,
    };
    let affine = surface_parameter_affine(&surface);
    assert_eq!(affine.u_scale, -1.0);
    assert_eq!(affine.v_scale, 1.0);

    let cone = TextSurface::Cone {
        origin,
        axis,
        ref_direction: reference,
        radius: cadmpeg_ir::scalar::FiniteReal::ONE,
        half_angle: cadmpeg_ir::scalar::FiniteReal::new(std::f64::consts::FRAC_PI_3).unwrap(),
        u_reversed: true,
    };
    let affine = surface_parameter_affine(&cone);
    assert_eq!(affine.u_scale, -1.0);
    assert!((affine.v_scale - 0.5).abs() < 1.0e-15);

    let trimmed = TextSurface::Trimmed {
        parameter_ranges: [[2.0, 3.0], [4.0, 8.0]]
            .map(|range| range.map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).unwrap())),
        basis: crate::brep::NestedSurface::try_new(cone).expect("one inline basis is admitted"),
    };
    let affine = surface_parameter_affine(&trimmed);
    assert_eq!(affine.u_scale, 1.0);
    assert_eq!(affine.u_offset, -2.0);
    assert!((affine.v_scale - 0.5).abs() < 1.0e-15);
    assert!((affine.v_offset + 2.0).abs() < 1.0e-15);
}

#[test]
pub(crate) fn transfers_connected_text_brep_topology() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let gui = br#"<Document SchemaVersion="1"><ViewProviderData Count="1">
<ViewProvider name="Shape" expanded="1"><Properties Count="8">
<Property name="ShapeColor" type="App::PropertyColor"><PropertyColor value="3368601600"/></Property>
<Property name="ShapeAppearance" type="App::PropertyMaterialList"><MaterialList file="ShapeAppearance" version="3"/></Property>
<Property name="LineColor" type="App::PropertyColor"><PropertyColor value="4278190335"/></Property>
<Property name="LineWidth" type="App::PropertyFloatConstraint"><Float value="2.5"/></Property>
<Property name="PointColor" type="App::PropertyColor"><PropertyColor value="16711935"/></Property>
<Property name="PointSize" type="App::PropertyFloatConstraint"><Float value="4"/></Property>
<Property name="Transparency" type="App::PropertyPercent"><Integer value="25"/></Property>
<Property name="Visibility" type="App::PropertyBool"><Bool value="false"/></Property>
</Properties></ViewProvider></ViewProviderData><Camera settings=""/></Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 3
1 0 0 1 0
1 1 0 -1 0
1 0 0 1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 9
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 2 3 1 0 0 1 0 1001000 +9 0 -8 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +8 0 -9 0 *
Wi 1001000 +7 0 +6 0 *
Fa 0 0.001 1 0 1001000 +5 0 *
Sh 1001000 +4 0 *
So 1001000 +3 0 *
Co 1001000 +2 0 *
+1 0 *";
    let mut shape_appearance = Vec::new();
    shape_appearance.extend_from_slice(&1_u32.to_le_bytes());
    shape_appearance.extend_from_slice(&0x3333_33ff_u32.to_le_bytes());
    shape_appearance.extend_from_slice(&0x3366_99ff_u32.to_le_bytes());
    shape_appearance.extend_from_slice(&0x1111_11ff_u32.to_le_bytes());
    shape_appearance.extend_from_slice(&0x0000_00ff_u32.to_le_bytes());
    shape_appearance.extend_from_slice(&0.75_f32.to_le_bytes());
    shape_appearance.extend_from_slice(&0.25_f32.to_le_bytes());
    for _ in 0..3 {
        shape_appearance.extend_from_slice(&0_u32.to_le_bytes());
    }
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("GuiDocument.xml", gui),
        ("ShapeAppearance", &shape_appearance),
        ("Shape.brp", brep),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("connected topology");
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 2);
    assert_eq!(result.ir().geometry.edges.len(), 2);
    assert_eq!(result.ir().geometry.vertices.len(), 2);
    assert_eq!(result.ir().geometry.pcurves.len(), 2);
    assert!(result
        .ir()
        .geometry
        .coedges
        .iter()
        .any(|coedge| { coedge.pcurves[0].pcurve.as_str().ends_with("3%3A3%3A1") }));
    assert_eq!(result.ir().model.appearances.len(), 3);
    assert_eq!(result.ir().model.appearance_bindings.len(), 5);
    assert_eq!(
        result
            .ir()
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| matches!(
                &binding.target.entity,
                cadmpeg_ir::appearance::AppearanceTarget::Edge(_)
            ))
            .count(),
        2
    );
    assert_eq!(
        result
            .ir()
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| matches!(
                &binding.target.entity,
                cadmpeg_ir::appearance::AppearanceTarget::Vertex(_)
            ))
            .count(),
        2
    );
    assert_eq!(
        result
            .ir()
            .model
            .appearances
            .iter()
            .find(|appearance| appearance.schema.as_deref()
                == Some("FCStd ViewProvider line style"))
            .and_then(|appearance| appearance.properties.get("line_width"))
            .map(|value| value.get()),
        Some(2.5)
    );
    assert_eq!(
        result
            .ir()
            .model
            .appearances
            .iter()
            .find(
                |appearance| appearance.schema.as_deref() == Some("FCStd ViewProvider point style")
            )
            .and_then(|appearance| appearance.properties.get("point_size"))
            .map(|value| value.get()),
        Some(4.0)
    );
    assert_eq!(result.ir().geometry.bodies[0].visible, Some(false));
    let color = result.ir().geometry.bodies[0].color.expect("shape color");
    assert!((color.r() - f64::from(0x33_u8) / 255.0).abs() < EPS_COLOR_COMPONENT);
    assert!((color.g() - f64::from(0x66_u8) / 255.0).abs() < EPS_COLOR_COMPONENT);
    assert!((color.b() - f64::from(0x99_u8) / 255.0).abs() < EPS_COLOR_COMPONENT);
    assert!((color.a() - 0.75).abs() < EPS_COLOR_COMPONENT);
    let shape_material = result
        .ir()
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.schema.as_deref() == Some("FCStd ShapeAppearance"))
        .expect("shape material");
    assert_eq!(
        shape_material
            .properties
            .get("shininess")
            .map(|value| value.get()),
        Some(0.75)
    );
    assert_eq!(
        shape_material
            .properties
            .get("transparency")
            .map(|value| value.get()),
        Some(0.25)
    );
    let namespace = result.ir().native.namespace_any("fcstd").expect("native");
    let census = crate::test_support::carrier_census(result.ir());
    assert_eq!(census.len(), 1);
    assert_eq!(census[0].topology_version, 1);
    assert_eq!(census[0].curves_2d["line"], 3);
    assert_eq!(census[0].curves_3d["line"], 2);
    assert_eq!(census[0].surfaces["plane"], 1);
    assert_eq!(census[0].topology["edge"], 2);
    assert_eq!(census[0].topology["vertex"], 2);
    let gui_providers = namespace
        .arena_as::<crate::native::GuiViewProviderRecord>("gui_view_providers")
        .expect("GUI providers");
    let gui_properties = namespace
        .arena_as::<crate::native::GuiPropertyRecord>("gui_properties")
        .expect("GUI properties");
    assert_eq!(gui_providers.len(), 1);
    assert_eq!(
        gui_providers[0]
            .object
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("fcstd:native:object#Shape")
    );
    assert_eq!(gui_properties.len(), 8);
    assert!(gui_properties
        .iter()
        .all(|property| property.xml.text().starts_with("<Property")));
    assert!(crate::test_support::validate_native(result.ir()).is_empty());
    assert_valid_document(result.ir());

    assert!(result
        .ir()
        .geometry
        .coedges
        .iter()
        .all(|coedge| !coedge.pcurves.is_empty()));
    let report = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(
        report
            .findings
            .iter()
            .all(|finding| finding.severity < cadmpeg_ir::report::Severity::Error),
        "{:#?}",
        report.findings
    );
}

#[test]
pub(crate) fn transfers_triangulation_only_face_and_indexed_edge_polygon() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="MeshShape" id="1"/></Objects>
<ObjectData Count="1"><Object name="MeshShape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V3, (c) Open Cascade
Locations 1
1 1 0 0 10 0 1 0 0 0 0 1 0
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 1
2 1 2 p 0.01 1 0 1
Surfaces 0
Triangulations 1
3 1 0 0 0.02 0 0 0 1 0 0 0 1 0 1 2 3
TShapes 7
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 6 1 1 0 0 1001000 +7 0 -6 0 *
Wi 1001000 +5 0 *
Fa 0 0.001 0 1 2 1 1001000 +4 0 *
Sh 1001000 +3 0 *
So 1001000 +2 0 *
+1 0 *";
    let result = FcstdCodec
        .decode(
            &mut Cursor::new(archive_entries(&[
                ("Document.xml", document.as_bytes()),
                ("Shape.brp", brep),
            ])),
            &DecodeOptions::default(),
        )
        .expect("triangulation-only topology");
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().model.tessellations.len(), 1);
    assert_eq!(result.ir().model.tessellations[0].vertices()[0].x, 0.0);
    assert!(matches!(
        result.ir().geometry.surfaces[0].geometry,
        cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Polygonal(ref surface))
            if surface.chordal_deflection().is_some_and(|value| (value.get() - 0.02).abs() < f64::EPSILON)
    ));
    assert!(matches!(
        result.ir().geometry.curves[0].geometry,
        cadmpeg_ir::geometry::CurveGeometry::Solved(SolvedCurveGeometry::Polyline(ref polyline))
            if polyline.chordal_deflection().is_some_and(|value| (value.get() - 0.01).abs() < f64::EPSILON)
    ));
    assert_eq!(
        result.ir().geometry.edges[0]
            .param_range()
            .map(cadmpeg_ir::units::FiniteVector::get),
        Some([0.0, 1.0])
    );
    assert!(result.report().losses.is_empty());
    let validation = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(
        validation.findings.iter().all(|finding| {
            finding.severity < cadmpeg_ir::report::Severity::Error
                || finding.check == cadmpeg_ir::report::check::Check::Identity
        }),
        "{:#?}",
        validation.findings
    );
}

#[test]
pub(crate) fn keeps_a_seam_face_whose_two_pcurves_coincide_with_a_loss() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 0 1
1 0 0 0 1
Curves 1
1 1 0 0 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 2
2 0 0 0 0 0 1 1 0 0 0 1 0 1
1 0 0 5 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 9
Ve 0.001 1 0 0 0 0 1001000 *
Ve 0.001 1 0 1 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 3 1 2 C0 1 0 0 1 0 1001000 +9 0 -8 0 *
Wi 1001000 +7 0 -7 0 *
Fa 0 0.001 1 0 1001000 +6 0 *
Fa 0 0.001 2 0 1001000 *
Sh 1001000 +5 0 +4 0 *
So 1001000 +3 0 *
Co 1001000 +2 0 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("zero-area seam face");
    assert_eq!(result.ir().geometry.faces.len(), 2);
    assert_eq!(result.ir().geometry.coedges.len(), 2);
    let code = crate::loss::FreecadLossCode::TopologyZeroAreaSeamFace
        .note("")
        .code;
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .collect();
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains("face shape 5 "));
}

#[test]
pub(crate) fn binds_both_seam_pcurves_and_closes_the_radial_pair() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 2
1 0 0 0 1
1 6.283185307179586 0 0 1
Curves 1
1 1 0 0 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
2 0 0 0 0 0 1 1 0 0 0 1 0 1
Triangulations 0
TShapes 8
Ve 0.001 1 0 0 0 0 1001000 *
Ve 0.001 1 0 1 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 3 1 2 C0 1 0 0 1 0 1001000 +8 0 -7 0 *
Wi 1001000 +6 0 -6 0 *
Fa 0 0.001 1 0 1001000 +5 0 *
Sh 1001000 +4 0 *
So 1001000 +3 0 *
Co 1001000 +2 0 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("cylindrical seam");
    assert_eq!(result.ir().geometry.edges.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 2);
    let first = &result.ir().geometry.coedges[0];
    let second = &result.ir().geometry.coedges[1];
    assert_eq!(first.radial_next, second.id);
    assert_eq!(second.radial_next, first.id);
    assert_ne!(first.pcurves, second.pcurves);
    assert!(!first.pcurves.is_empty() && !second.pcurves.is_empty());
    let errors = cadmpeg_ir::validate_neutral(result.ir())
        .expect("validate the neutral model")
        .findings
        .into_iter()
        .filter(|finding| finding.severity == cadmpeg_ir::report::Severity::Error)
        .filter(|finding| finding.check != cadmpeg_ir::report::check::Check::Identity)
        .collect::<Vec<_>>();
    assert!(errors.is_empty(), "{errors:#?}");
}

#[test]
fn preserves_a_free_edge_as_a_wire_body() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +3 0 -2 0 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("free edge");
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(
        result.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Wire
    );
    assert_eq!(result.ir().geometry.shells.len(), 1);
    assert_eq!(result.ir().geometry.shells[0].wire_edges().count(), 1);
    assert!(result.ir().geometry.faces.is_empty());
}

#[test]
fn states_a_wireless_planar_face_partial() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 2
Fa 0 0.001 1 0 1001000 *
Sh 1001000 +2 0 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("wireless planar face");
    let faces = &result.ir().geometry.faces;
    assert_eq!(faces.len(), 1);
    assert!(matches!(
        &faces[0].loops,
        cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops } if loops.is_empty()
    ));
    let code = crate::loss::FreecadLossCode::TopologyFaceBoundaryUnstated
        .note("")
        .code;
    let losses: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .collect();
    assert_eq!(losses.len(), 1);
    assert!(losses[0].message.contains(faces[0].id.as_str()));
    assert!(losses[0].message.contains("plane"));
}

#[test]
fn names_the_wire_of_a_planar_face_that_bounds_nothing() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    // The face's one wire holds its edge as an internal use.
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 6
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +6 0 -5 0 *
Wi 1001000 i4 0 *
Fa 0 0.001 1 0 1001000 +3 0 *
Sh 1001000 +2 0 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("planar face with an internal wire");
    let faces = &result.ir().geometry.faces;
    assert_eq!(faces.len(), 1);
    assert!(matches!(
        &faces[0].loops,
        cadmpeg_ir::topology::FaceLoops::PartialUnspecified { loops } if loops.is_empty()
    ));
    let code = crate::loss::FreecadLossCode::TopologyFaceBoundaryUnstated
        .note("")
        .code;
    let messages: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == code)
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(messages.len(), 1, "{messages:?}");
    assert!(
        messages[0].contains(
            "states no boundary wire (wire shape 4 holds no boundary edge use) on a plane"
        ),
        "{}",
        messages[0]
    );
    assert!(messages[0].contains(faces[0].id.as_str()));
}

#[test]
fn accepts_equivalent_repeated_exact_curve_records() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 2
1 0 0 0 1 0 0
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 1 2 0 0 1 0 1001000 +3 0 -2 0 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("equivalent repeated exact curve");
    assert_eq!(result.ir().geometry.edges.len(), 1);
    assert_eq!(result.ir().geometry.curves.len(), 2);
    assert!(result.ir().geometry.edges[0]
        .curve()
        .is_some_and(|curve| curve.as_str().ends_with(":1")));
}

#[test]
fn repeated_shape_roots_have_distinct_occurrence_identity() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape">
<Part ElementMap="1.0" file="Shape.brp"/>
<ElementMap new="1" count="1"><Element key="compat" value="compat"/></ElementMap>
<ElementMap2 count="4">
1 PostfixCount 0 MapCount 1
ElementMap 1 1 2
Edge ChildCount 0 NameCount 3
0
;EdgeStable.0.a 0
;DeletedEdgeStable.0.a 0
Vertex ChildCount 0 NameCount 3
0
;VertexStable1.0.a 0
;VertexStable2.0.a 0
EndMap
</ElementMap2>
</Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +3 0 -2 0 *
+1 0 +1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("repeated roots");

    assert_eq!(result.ir().geometry.bodies.len(), 2);
    assert_eq!(result.ir().geometry.edges.len(), 2);
    assert_eq!(result.ir().geometry.vertices.len(), 4);
    assert_ne!(
        result.ir().geometry.bodies[0].id,
        result.ir().geometry.bodies[1].id
    );
    let maps = result
        .ir()
        .native
        .namespace_any("fcstd")
        .expect("namespace")
        .arena_as::<crate::native::element_map::ElementMapRecord>("element_maps")
        .expect("element maps");
    let groups = &maps[0].maps[0].groups;
    assert_eq!(groups[0].names[1][0].topology_ids.len(), 2);
    assert_eq!(groups[1].names[1][0].topology_ids.len(), 2);
    assert_eq!(groups[1].names[2][0].topology_ids.len(), 2);
    assert_valid_document(result.ir());
}

#[test]
fn preserves_an_unbounded_edge_as_a_free_exact_curve() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Axis" id="1"/></Objects>
<ObjectData Count="1"><Object name="Axis"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Axis.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 0 0 1
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 1
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Axis.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("unbounded datum axis");
    assert!(result.ir().geometry.bodies.is_empty());
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert!(result.ir().geometry.curves[0].source_object.is_some());
    assert_valid_document(result.ir());
}

#[test]
pub(crate) fn preserves_compound_ownership_and_composes_nested_mirrored_locations_once() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 3
1 1 0 0 10 0 1 0 0 0 0 1 0
1 -2 0 0 0 0 2 0 5 0 0 2 0
1 1 0 0 20 0 1 0 0 0 0 1 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 9
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 0 1001000 +9 0 -8 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +8 0 -9 0 *
Wi 1001000 +7 0 +6 0 *
Fa 0 0.001 1 0 1001000 +5 0 *
Sh 1001000 +4 2 *
So 1001000 +3 0 *
Co 1001000 +2 1 +2 3 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("located topology");
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(
        result.ir().geometry.bodies[0].kind,
        // Two uses of a solid whose one shell is open: a sheet.
        cadmpeg_ir::topology::BodyKind::Sheet
    );
    assert_eq!(
        result
            .ir()
            .geometry
            .stated_body_regions(&result.ir().geometry.bodies[0].id)
            .count(),
        2
    );
    // OCCT's closed flag does not close a shell whose edges are used once.
    let flagged = String::from_utf8_lossy(brep).replacen("Sh 1001000", "Sh 1001100", 1);
    let flagged = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Shape.brp", flagged.as_bytes()),
    ]);
    let flagged = FcstdCodec
        .decode(&mut Cursor::new(flagged), &DecodeOptions::default())
        .expect("flagged compound");
    assert_eq!(
        flagged.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Sheet
    );
    assert!(result.ir().geometry.bodies[0].transform.is_none());
    assert_eq!(result.ir().geometry.edges.len(), 4);
    assert_eq!(result.ir().geometry.vertices.len(), 4);
    let mut positions = result
        .ir()
        .geometry
        .edges
        .iter()
        .flat_map(cadmpeg_ir::topology::Edge::vertices)
        .map(|vertex| {
            let vertex = result
                .ir()
                .geometry
                .vertices
                .iter()
                .find(|candidate| &candidate.id == vertex)
                .expect("required invariant");
            result
                .ir()
                .geometry
                .points
                .iter()
                .find(|point| point.id == vertex.point)
                .expect("required invariant")
                .position()
                .get()
        })
        .collect::<Vec<_>>();
    positions.sort_by(|left, right| left.x.total_cmp(&right.x));
    positions.dedup();
    assert_eq!(positions.len(), 4);
    assert_eq!([positions[0].x, positions[0].y], [8.0, 5.0]);
    assert_eq!([positions[1].x, positions[1].y], [10.0, 5.0]);
    assert_eq!([positions[2].x, positions[2].y], [18.0, 5.0]);
    assert_eq!([positions[3].x, positions[3].y], [20.0, 5.0]);
    let mut origins = Vec::new();
    for face in &result.ir().geometry.faces {
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id == face.surface)
            .expect("required invariant");
        let Some(SolvedSurfaceGeometry::Transformed(placed)) = surface.geometry.solved() else {
            panic!("located face must retain its exact transformed basis");
        };
        assert!(matches!(placed.basis(), SolvedSurfaceGeometry::Plane(_)));
        assert_eq!(placed.transform().rows()[0][0], -2.0);
        assert_eq!(placed.transform().rows()[1][1], 2.0);
        let origin = cadmpeg_ir::eval::decode::surface_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &surface.geometry,
            0.0,
            0.0,
        )
        .expect("required invariant");
        origins.push([origin.x, origin.y]);
    }
    origins.sort_by(|left, right| left[0].total_cmp(&right[0]));
    assert_eq!(origins, [[10.0, 5.0], [20.0, 5.0]]);
    for edge in &result.ir().geometry.edges {
        let curve = result
            .ir()
            .geometry
            .curves
            .iter()
            .find(|curve| Some(&curve.id) == edge.curve())
            .expect("required invariant");
        let range = edge.param_range().expect("located edge parameter range");
        let start = cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve.geometry,
            range[0],
        )
        .expect("required invariant");
        let end = cadmpeg_ir::eval::decode::curve_point(
            cadmpeg_ir::eval::admission::EvaluationAdmission::Standard,
            &curve.geometry,
            range[1],
        )
        .expect("required invariant");
        assert_eq!((start.x - end.x).abs(), 2.0);
    }
    let report = cadmpeg_ir::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(
        report.findings.iter().all(|finding| finding.severity
            < cadmpeg_ir::report::Severity::Error
            || finding.check == cadmpeg_ir::report::check::Check::Identity),
        "{:#?}",
        report.findings
    );
}

#[test]
fn refuses_a_pcurve_weight_lane_shorter_than_its_pole_lane() {
    let record = TextCurve2d::Nurbs(crate::brep::NurbsCurve2d {
        degree: 1,
        knots: [0.0, 0.0, 1.0, 1.0]
            .map(|value| cadmpeg_ir::scalar::FiniteReal::new(value).unwrap())
            .to_vec(),
        control_points: vec![
            cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(0.0, 0.0)).unwrap(),
            cadmpeg_ir::units::FinitePoint2::new(cadmpeg_ir::math::Point2::new(1.0, 0.0)).unwrap(),
        ],
        weights: Some(vec![cadmpeg_ir::scalar::FiniteReal::ONE]),
        periodic: false,
    });
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let policy = cadmpeg_core::decode::DecodePolicy::default();
    let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
        .expect("test decode context");
    let error = pcurve_geometry(&ctx, &record).expect_err("a short weight lane is refused");
    let reported = cadmpeg_core::CodecError::from(error);
    let cadmpeg_core::CodecError::Malformed(message) = &reported else {
        panic!("expected a malformed refusal, got {reported:?}");
    };
    assert!(
        message.contains("pole(s) against"),
        "refusal states both lane counts: {message}"
    );
}

#[test]
fn gives_up_a_shape_whose_placed_vertex_position_overflows_to_non_finite() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    // The location and both vertex points are finite; their sum is not.
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 1
1 1 0 0 1.7e308 0 1 0 0 0 0 1 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 1.7e308 0 0 0 0 1001000 *
Ve 0.001 1.7e308 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +3 1 -2 1 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("the shape is given up, not the document");

    let given_up = given_up_shapes(&decoded);
    assert!(
        matches!(
            given_up.as_slice(),
            [message] if message.contains("position contains a non-finite coordinate")
        ),
        "the loss names the placed vertex position: {given_up:?}"
    );
    assert!(decoded.ir().geometry.bodies.is_empty());
    assert!(decoded.ir().geometry.curves.is_empty());
}

/// The messages of the losses that give up one shape record.
fn given_up_shapes(result: &cadmpeg_ir::DecodeResult) -> Vec<String> {
    result
        .report()
        .losses
        .iter()
        .filter(|loss| {
            matches!(
                loss.code.to_string().as_str(),
                "decode/record.unreadable" | "decode/record.undecoded"
            )
        })
        .map(|loss| loss.message.clone())
        .collect()
}

#[test]
fn an_untransferable_shape_costs_only_itself() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="4"><Object type="Part::Feature" name="Overflow" id="1"/><Object type="Part::Feature" name="Good" id="2"/><Object type="Part::Feature" name="Garbled" id="3"/><Object type="Part::Feature" name="Twice" id="4"/></Objects>
<ObjectData Count="4"><Object name="Overflow"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Overflow.brp"/></Property></Properties></Object><Object name="Good"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Good.brp"/></Property></Properties></Object><Object name="Garbled"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Garbled.brp"/></Property></Properties></Object><Object name="Twice"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Twice.brp"/><Part file="Twice.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    // The location and both vertex points are finite; their sum is not.
    let overflow = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 1
1 1 0 0 1.7e308 0 1 0 0 0 0 1 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 1.7e308 0 0 0 0 1001000 *
Ve 0.001 1.7e308 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +3 1 -2 1 *
+1 0 *";
    let good = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 0
Curve2ds 0
Curves 1
1 0 0 0 1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 0
Triangulations 0
TShapes 3
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 0 1001000 +3 0 -2 0 *
+1 0 *";
    let garbled = b"CASCADE Topology V1, (c) Matra-Datavision
Locations many";
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Overflow.brp", overflow),
        ("Good.brp", good),
        ("Garbled.brp", garbled),
        ("Twice.brp", good),
    ]);
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("one bad shape does not refuse the document");

    // The element-map read also states its own loss for the two carriers.
    let mut given_up = given_up_shapes(&decoded);
    given_up.retain(|message| message.contains("states no shape"));
    assert_eq!(given_up.len(), 3, "{given_up:?}");
    for owner in ["Overflow", "Garbled", "Twice"] {
        let property = format!("property fcstd:native:property#{owner}:Shape states no shape");
        assert!(
            given_up.iter().any(|message| message.contains(&property)),
            "{owner}: {given_up:?}"
        );
    }
    let geometry = &decoded.ir().geometry;
    assert_eq!(geometry.bodies.len(), 1);
    assert_eq!(geometry.edges.len(), 1);
    assert_eq!(geometry.vertices.len(), 2);
    assert_eq!(geometry.curves.len(), 1);
    let findings = crate::test_support::validate_native(decoded.ir());
    assert!(findings.is_empty(), "{findings:?}");
}

#[test]
fn numerical_followup_similarity_and_normalization_are_scale_independent() {
    for a in [1.0, 1e-6, 1e-200, 1e200] {
        let shear = Transform::affine([
            [a, 0.5 * a, 0., 0.],
            [0., 0.75_f64.sqrt() * a, 0., 0.],
            [0., 0., a, 0.],
        ])
        .unwrap();
        assert!(super::uniform_scale(shear).is_err());
        let similarity =
            Transform::affine([[a, 0., 0., 0.], [0., a, 0., 0.], [0., 0., a, 0.]]).unwrap();
        assert_eq!(super::uniform_scale(similarity).unwrap().get(), a);
        assert_eq!(
            super::transform_normalized_vector(similarity, Vector3::new(1., 0., 0.))
                .map(cadmpeg_ir::units::FiniteVector3::get),
            Some(Vector3::new(1., 0., 0.))
        );
        assert_eq!(
            super::transform_normalized_vector(similarity, Vector3::new(0., 0., 0.)),
            None
        );
    }
}

#[test]
fn numerical_ranges_parabola_range_avoids_doubled_focal_overflow() {
    for focal in [1e-200, 1.0, 1e308] {
        let geometry = SolvedCurveGeometry::Parabola(
            cadmpeg_ir::geometry::analytic::ParabolaCurve::try_new(
                Point3::new(0., 0., 0.),
                Vector3::new(0., 0., 1.),
                Vector3::new(1., 0., 0.),
                focal,
            )
            .unwrap(),
        );
        assert_eq!(
            normalize_occt_curve_range(&geometry, Some(admitted_range([-focal, focal])))
                .map(raw_range),
            Some([-0.5, 0.5])
        );
    }
}

const SMALL_PCURVE_DOMAIN: f64 = 1.0e-10;
#[test]
fn numerical_seventh_pcurve_snapping_preserves_distinct_endpoints() {
    use cadmpeg_ir::geometry::pcurve::{PcurveGeometry, PcurveNurbs, PcurveNurbsPoles};
    use cadmpeg_ir::math::Point2;
    for domain in [[0.0, SMALL_PCURVE_DOMAIN], [1.0e8, 1.0e8 + 0.01]] {
        let nurbs = PcurveNurbs::new(
            1,
            vec![domain[0], domain[0], domain[1], domain[1]],
            PcurveNurbsPoles::from_lanes(vec![Point2::new(0.0, 0.0), Point2::new(1.0, 0.0)], None)
                .unwrap(),
            false,
        )
        .unwrap();
        let geometry = PcurveGeometry::Nurbs { nurbs };
        assert_eq!(
            normalize_pcurve_parameter_range(&geometry, Some(admitted_range(domain)))
                .map(raw_range),
            Some(domain)
        );
        let reversed = [domain[1], domain[0]];
        assert_eq!(
            normalize_pcurve_parameter_range(&geometry, Some(admitted_range(reversed)))
                .map(raw_range),
            Some(reversed)
        );
    }
}

/// The kind of the one body in a shell of the two-edge face pair of
/// `a_shell_whose_edges_are_each_used_twice_is_closed_without_the_closed_flag`,
/// with the face uses `shell_faces`.
fn body_kind_of_shell(shell_faces: &str) -> cadmpeg_ir::topology::BodyKind {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = format!(
        "CASCADE Topology V1, (c) Matra-Datavision
Locations 3
1 1 0 0 10 0 1 0 0 0 0 1 0
1 -2 0 0 0 0 2 0 5 0 0 2 0
1 1 0 0 20 0 1 0 0 0 0 1 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 10
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 0 1001000 +10 0 -9 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +9 0 -10 0 *
Wi 1001000 +8 0 +7 0 *
Fa 0 0.001 1 0 1001000 +6 0 *
Fa 0 0.001 1 0 1001000 -6 0 *
Sh 1001000 {shell_faces} *
So 1001000 +3 0 *
Co 1001000 +2 1 +2 3 *
+1 0 *"
    );
    let bytes = archive_entries(&[
        ("Document.xml", document.as_bytes()),
        ("Shape.brp", brep.as_bytes()),
    ]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("shell topology");
    result.ir().geometry.bodies[0].kind
}

/// An edge where two parts of a closed boundary touch bounds four faces,
/// two that use it forward and two reversed; the shell is still closed. An
/// edge used more often one way than the other leaves it open, also when its
/// use count is even.
#[test]
fn a_shell_whose_edges_are_each_used_as_often_forward_as_reversed_is_closed() {
    use cadmpeg_ir::topology::BodyKind;
    assert_eq!(body_kind_of_shell("+5 2 +4 2"), BodyKind::Solid);
    assert_eq!(body_kind_of_shell("+5 2 +4 2 +5 2 +4 2"), BodyKind::Solid);
    assert_eq!(body_kind_of_shell("+5 2 +4 2 +5 2"), BodyKind::Sheet);
    assert_eq!(body_kind_of_shell("+5 2"), BodyKind::Sheet);
    assert_eq!(body_kind_of_shell("+5 2 +5 2"), BodyKind::Sheet);
    assert_eq!(body_kind_of_shell("+5 2 +5 2 +5 2 +4 2"), BodyKind::Sheet);
    assert_eq!(body_kind_of_shell("+5 2 +5 2 +5 2 +5 2"), BodyKind::Sheet);
}

#[test]
fn a_solid_with_a_non_shell_child_is_a_general_body() {
    let document = r#"<Document SchemaVersion="4" FileVersion="1">
<Objects Count="1"><Object type="Part::Feature" name="Shape" id="1"/></Objects>
<ObjectData Count="1"><Object name="Shape"><Properties Count="1"><Property name="Shape" type="Part::PropertyPartShape"><Part file="Shape.brp"/></Property></Properties></Object></ObjectData>
</Document>"#;
    let brep = b"CASCADE Topology V1, (c) Matra-Datavision
Locations 3
1 1 0 0 10 0 1 0 0 0 0 1 0
1 -2 0 0 0 0 2 0 5 0 0 2 0
1 1 0 0 20 0 1 0 0 0 0 1 0
Curve2ds 2
1 0 0 1 0
1 1 0 -1 0
Curves 2
1 0 0 0 1 0 0
1 1 0 0 -1 0 0
Polygon3D 0
PolygonOnTriangulations 0
Surfaces 1
1 0 0 0 0 0 1 1 0 0 0 1 0
Triangulations 0
TShapes 8
Ve 0.001 0 0 0 0 0 1001000 *
Ve 0.001 1 0 0 0 0 1001000 *
Ed 0.001 1 1 0 1 1 0 0 1 2 1 1 0 0 1 0 1001000 +8 0 -7 0 *
Ed 0.001 1 1 0 1 2 0 0 1 2 2 1 0 0 1 0 1001000 +7 0 -8 0 *
Wi 1001000 +6 0 +5 0 *
Fa 0 0.001 1 0 1001000 +4 0 *
Sh 1001000 +3 2 *
So 1001000 +2 0 +6 0 *
+1 0 *";
    let bytes = archive_entries(&[("Document.xml", document.as_bytes()), ("Shape.brp", brep)]);
    let result = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .expect("solid with an edge child");
    assert_eq!(
        result.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::General
    );
}

#[test]
fn non_boundary_edges_use_boundary_incidence_from_other_shells() {
    use cadmpeg_ir::ids::{RegionId, ShellId};
    use cadmpeg_ir::topology::Shell;

    let edge = EdgeId::mint("fcstd:test:edge#shared").unwrap();
    let coedge = CoedgeId::mint("fcstd:test:coedge#boundary").unwrap();
    let mut shells = vec![Shell::with_members(
        ShellId::mint("fcstd:test:shell#wire-owner").unwrap(),
        RegionId::mint("fcstd:test:region#region").unwrap(),
        vec![edge.clone()],
        Vec::new(),
    )];
    let coedges = vec![Coedge {
        id: coedge.clone(),
        owner_loop: LoopId::mint("fcstd:test:loop#other-shell").unwrap(),
        edge,
        radial_next: coedge,
        sense: Sense::Forward,
        use_curve: None,
        pcurves: Vec::new(),
    }];
    let mut losses = Vec::new();
    super::retain_wire_owners(&mut shells, &coedges, &mut losses);
    assert_eq!(shells[0].wire_edges().count(), 0);
    assert_eq!(losses.len(), 1);
    assert_eq!(
        losses[0].code,
        crate::loss::FreecadLossCode::TopologyWireOwnershipRetained
            .note("")
            .code
    );
}
