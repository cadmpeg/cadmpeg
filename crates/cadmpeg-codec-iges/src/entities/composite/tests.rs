// SPDX-License-Identifier: Apache-2.0

mod nurbs;

use crate::test_support::{
    assert_lossless, code_count, decode, mentions, reports_text, GLOBAL_V4_0, GLOBAL_V5_0,
};

use cadmpeg_core::decode::DecodeArena;
use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::decode::DecodePolicy;
use cadmpeg_ir::codec::DecodeResult;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
use cadmpeg_ir::geometry::Curve;
use cadmpeg_ir::geometry::CurveGeometry;
use cadmpeg_ir::geometry::SolvedCurveGeometry;
use cadmpeg_ir::ids::CurveId;
use cadmpeg_ir::ids::EdgeId;
use cadmpeg_ir::ids::PointId;
use cadmpeg_ir::ids::VertexId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::topology::Edge;
use cadmpeg_ir::topology::Point;
use cadmpeg_ir::topology::Vertex;
use cadmpeg_ir::CadIr;

use crate::loss::IgesLossCode;
use crate::test_support::test_owned::owned_test_file;
use crate::test_support::test_owned::owned_test_file_with_global;
use crate::test_support::test_owned::owned_test_file_with_global_and_directory_fields;
use crate::test_support::test_owned::OwnedTestEntity;

use super::{
    bounded_nurbs_for_curve, bounded_nurbs_for_curve_with_tolerance, joining_senses, CompositeIndex,
};
use cadmpeg_ir::geometry::{CompositeCurveSegment, CompositeCurveTransition};

fn test_nurbs(
    degree: u32,
    knots: Vec<f64>,
    control_points: Vec<Point3>,
    weights: Option<Vec<f64>>,
) -> NurbsCurve {
    NurbsCurve::from_lanes(degree, knots, control_points, weights, false).expect("valid test NURBS")
}

fn point(label: &str, parameters: &str) -> OwnedTestEntity {
    OwnedTestEntity::new(116, 0, label, "00010000", parameters)
}

fn line(label: &str, parameters: &str) -> OwnedTestEntity {
    OwnedTestEntity::new(110, 0, label, "00010000", parameters)
}

fn joined_lines() -> [OwnedTestEntity; 2] {
    [
        line("CHILD1", "110,0,0,0,1,0,0;"),
        line("CHILD2", "110,1,0,0,2,0,0;"),
    ]
}

fn composite(parameters: &str) -> OwnedTestEntity {
    OwnedTestEntity::new(102, 0, "COMPOSIT", "00000000", parameters)
}

/// Decodes `entities` as version 4.0 with `font` as the Line Font of each.
fn decode_v4_with_line_fonts(entities: &[OwnedTestEntity], font: i64) -> DecodeResult {
    let line_fonts = (0..)
        .step_by(2)
        .take(entities.len())
        .map(|index: u32| (index + 1, font))
        .collect::<Vec<_>>();
    decode(owned_test_file_with_global_and_directory_fields(
        entities,
        GLOBAL_V4_0,
        &[],
        &line_fonts,
        &[],
        &[],
        &[],
    ))
}

#[track_caller]
fn compound_components(result: &DecodeResult, owner: &str) -> Vec<CurveId> {
    let owner = CurveId::mint(owner).expect("identity grammar");
    let composite = result
        .ir()
        .geometry
        .procedural_curves
        .iter()
        .find(|curve| result.ir().geometry.procedural_curve_owner(&curve.id) == Some(&owner))
        .expect("Type 102 neutral carrier");
    let ProceduralCurveDefinition::Compound(compound) = composite.definition() else {
        panic!("expected a compound neutral carrier");
    };
    compound
        .components()
        .iter()
        .map(|item| item.component.clone())
        .collect()
}

#[test]
fn decode_rejects_a_nonzero_v4_composite_entity_use_flag() {
    let [first, second] = joined_lines();
    let mut flagged = composite("102,2,1,3;");
    flagged.status = "00000100";
    let result = decode(owned_test_file_with_global(
        &[first, second, flagged],
        GLOBAL_V4_0,
    ));

    assert!(!result
        .ir()
        .geometry
        .curves
        .iter()
        .any(|curve| curve.id.as_str() == "iges:model:curve#D5"));
    assert!(reports_text(
        result.report(),
        IgesLossCode::GeometryNotProjected,
        "Type 102 Entity Use Flag must be 00 in IGES 4.0"
    ));
}

#[test]
fn decode_rejects_a_v5_logical_connector_without_entity_use_flag_04() {
    let result = decode(owned_test_file_with_global(
        &[
            OwnedTestEntity::new(
                132,
                0,
                "CP1",
                "00010000",
                "132,0,0,0,0,1,1,2HP1,0,3HCP1,0,1,1,0,0;",
            ),
            OwnedTestEntity::new(
                132,
                0,
                "CP2",
                "00010000",
                "132,1,0,0,0,1,1,2HP2,0,3HCP2,0,1,1,0,0;",
            ),
            OwnedTestEntity::new(102, 0, "CONN", "00000000", "102,2,1,3;"),
        ],
        GLOBAL_V5_0,
    ));

    assert!(reports_text(result.report(), IgesLossCode::GeometryNotProjected,
                "Type 102 logical connectors made of exactly two Type 132 Connect Points require Entity Use Flag 04",
            ));
}

#[test]
fn decode_rejects_a_single_v4_composite_constituent() {
    const GLOBAL_V4: &[u8] = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let result = decode(owned_test_file_with_global_and_directory_fields(
        &[
            OwnedTestEntity::new(110, 0, "CHILD", "00010000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(102, 0, "COMPOSIT", "00000000", "102,1,1;"),
        ],
        GLOBAL_V4,
        &[],
        &[(1, 1), (3, 1)],
        &[],
        &[],
        &[],
    ));

    assert!(result.ir().geometry.procedural_curves.is_empty());
    assert_eq!(
        result
            .report()
            .losses
            .iter()
            .filter(|loss| crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected))
            .count(),
        1
    );
}

#[test]
fn degraded_composite_transitions_describe_the_next_joint() {
    let entities = [
        OwnedTestEntity::new(110, 0, "FIRST", "00010000", "110,0,0,0,1,0,0;"),
        OwnedTestEntity::new(110, 0, "SECOND", "00010000", "110,1,0,0,1,1,0;"),
        OwnedTestEntity::new(110, 0, "THIRD", "00010000", "110,2,1,0,0,0,0;"),
        OwnedTestEntity::new(102, 0, "COMPOSIT", "00000000", "102,3,1,3,5;"),
    ];
    let decoded = decode(owned_test_file(&entities));
    let transitions = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find_map(|curve| match &curve.geometry {
            CurveGeometry::Solved(SolvedCurveGeometry::Composite { segments, .. }) => Some(
                segments
                    .iter()
                    .map(|segment| segment.transition)
                    .collect::<Vec<_>>(),
            ),
            _ => None,
        })
        .expect("degraded composite carrier");
    assert_eq!(
        transitions,
        [
            CompositeCurveTransition::Continuous,
            CompositeCurveTransition::Discontinuous,
            CompositeCurveTransition::Continuous
        ]
    );
}

#[test]
fn decode_projects_a_single_v5_composite_constituent() {
    let result = decode(owned_test_file_with_global(
        &[line("CHILD", "110,0,0,0,1,0,0;"), composite("102,1,1;")],
        GLOBAL_V5_0,
    ));

    assert_eq!(result.ir().geometry.procedural_curves.len(), 1);
    assert_eq!(
        code_count(result.report(), IgesLossCode::GeometryNotProjected),
        0
    );
}

#[test]
fn decode_projects_a_v5_type_142_constituent_through_its_model_curve() {
    let result = decode(owned_test_file(&[
        OwnedTestEntity::new(108, 0, "PLANE", "00010000", "108,0,0,1,0,0,0,0,0,0;"),
        OwnedTestEntity::new(
            106,
            63,
            "MODEL",
            "00010000",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(
            106,
            63,
            "PCURVE",
            "00010500",
            "106,1,5,0,0,0,1,0,1,1,0,1,0,0;",
        ),
        OwnedTestEntity::new(142, 0, "CURVSRF", "00010000", "142,0,1,5,3,3;"),
        composite("102,1,7;"),
    ]));

    assert_eq!(
        compound_components(&result, "iges:model:curve#D9"),
        [CurveId::mint("iges:model:curve#D3").expect("identity grammar")]
    );
    assert_lossless(&result);
}

#[test]
fn decode_projects_a_v5_type_130_constituent_after_its_offset_carrier() {
    let result = decode(owned_test_file_with_global(
        &[
            line("BASE", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(
                130,
                0,
                "OFFSET",
                "00010000",
                "130,1,1,0,,,0.5,,,,0,0,1,0,1;",
            ),
            composite("102,1,3;"),
        ],
        GLOBAL_V5_0,
    ));

    assert_eq!(
        compound_components(&result, "iges:model:curve#D5"),
        [CurveId::mint("iges:model:curve#D3").expect("identity grammar")]
    );
    assert_lossless(&result);
}

#[test]
fn decode_projects_v4_composites_with_canonical_and_noncanonical_line_fonts() {
    for font in [0, 1] {
        let [first, second] = joined_lines();
        let result = decode_v4_with_line_fonts(&[first, second, composite("102,2,1,3;")], font);

        assert_eq!(result.ir().geometry.procedural_curves.len(), 1);
        assert_eq!(
            mentions(
                result.report(),
                "Type 102 Line Font must be nonzero in IGES 4.0"
            ),
            font == 0
        );
    }
}

#[test]
fn bounded_line_carrier_excludes_an_endpoint_at_the_resolution_boundary() {
    use crate::test_support::test_neutral_topology::{
        add_curve, add_edge, add_point, add_vertex, x_axis_line,
    };
    crate::test_support::with_service_context(&[], |decode_ctx| {
        let curve_id = CurveId::mint("test:model:curve#line").expect("identity grammar");
        let mut ir = CadIr::empty();
        add_curve(&mut ir, &curve_id, x_axis_line());
        add_point(&mut ir, "start-point", Point3::new(0.001, 0.0, 0.0));
        add_point(&mut ir, "end-point", Point3::new(1.0, 0.0, 0.0));
        add_vertex(&mut ir, "start", "start-point");
        add_vertex(&mut ir, "end", "end-point");
        add_edge(&mut ir, "edge", &curve_id, [0.0, 1.0], ["start", "end"]);

        assert!(bounded_nurbs_for_curve_with_tolerance(
            &ir,
            &curve_id,
            Some(0.001),
            decode_ctx,
            None
        )
        .expect("carrier lanes pair")
        .is_none());

        ir.geometry.points[0].set_position(
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.000_999, 0.0, 0.0))
                .expect("a finite position is a point"),
        );
        assert!(bounded_nurbs_for_curve_with_tolerance(
            &ir,
            &curve_id,
            Some(0.001),
            decode_ctx,
            None
        )
        .expect("carrier lanes pair")
        .is_some());
    });
}

#[test]
fn decode_skips_a_composite_child_count_over_its_projection_limit() {
    let decoded = decode(owned_test_file(&[OwnedTestEntity::new(
        102,
        0,
        "COMPOSIT",
        "00000000",
        "102,100001;",
    )]));

    assert!(decoded.ir().geometry.curves.is_empty());
    assert!(decoded.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::GeometryNotProjected)
            && loss.message.contains("child count is outside")
            && loss.message.contains("..=100000")
    }));
}

#[test]
fn composite_flattening_over_its_depth_limit_is_refused_without_fusing_the_session() {
    let base_id = CurveId::mint("test:model:curve#base").expect("identity grammar");
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        base_id.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(test_nurbs(
            1,
            vec![0.0, 0.0, 1.0, 1.0],
            vec![Point3::new(0.0, 0.0, 0.0), Point3::new(1.0, 0.0, 0.0)],
            None,
        ))),
    ));
    ir.geometry.points.extend([
        Point::new(
            PointId::mint("test:model:point#base-start-point").expect("identity grammar"),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
        Point::new(
            PointId::mint("test:model:point#base-end-point").expect("identity grammar"),
            cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(1.0, 0.0, 0.0))
                .expect("a finite position is a point"),
            None,
        ),
    ]);
    ir.geometry.vertices.extend([
        Vertex::new(
            VertexId::mint("test:model:vertex#base-start").expect("identity grammar"),
            PointId::mint("test:model:point#base-start-point").expect("identity grammar"),
        ),
        Vertex::new(
            VertexId::mint("test:model:vertex#base-end").expect("identity grammar"),
            PointId::mint("test:model:point#base-end-point").expect("identity grammar"),
        ),
    ]);
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
            VertexId::mint("test:model:vertex#base-start").expect("identity grammar"),
            VertexId::mint("test:model:vertex#base-end").expect("identity grammar"),
        )),
        ..Edge::new(
            EdgeId::mint("test:model:edge#base-edge").expect("identity grammar"),
            cadmpeg_ir::topology::EdgeCarrier::new(Some(base_id.clone()), Some([0.0, 1.0]))
                .unwrap(),
        )
    });

    let mut child_id = base_id;
    for level in 0..65 {
        let composite_id =
            CurveId::mint(format!("test:model:curve#composite-{level}")).expect("identity grammar");
        ir.geometry.curves.push(Curve::new(
            composite_id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments: cadmpeg_ir::geometry::CompositeCurveSegments::try_from(vec![
                    CompositeCurveSegment {
                        curve: child_id,
                        same_sense: true,
                        transition: CompositeCurveTransition::Continuous,
                    },
                ])
                .unwrap(),
                self_intersect: None,
            }),
        ));
        child_id = composite_id;
    }

    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &DecodePolicy::default()).unwrap();
    let error = bounded_nurbs_for_curve(&ir, &child_id, &ctx, None)
        .expect_err("a composite deeper than the limit is refused");
    assert!(matches!(
        error,
        super::CompositeCurveError::NestingLimit { limit: 64 }
    ));
    ctx.finish_session().unwrap();
}

#[test]
fn composite_index_lookups_match_the_unindexed_scan() {
    crate::test_support::with_service_context(&[], |decode_ctx| {
        let bounded = CurveId::mint("test:model:curve#bounded").expect("identity grammar");
        let edgeless = CurveId::mint("test:model:curve#edgeless").expect("identity grammar");
        let absent = CurveId::mint("test:model:curve#absent").expect("identity grammar");
        let mut ir = CadIr::empty();
        for id in [bounded.clone(), edgeless.clone()] {
            ir.geometry.curves.push(Curve::new(
                id,
                CurveGeometry::Solved(SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(0.0, 0.0, 0.0),
                        Vector3::new(1.0, 0.0, 0.0),
                    )
                    .unwrap(),
                )),
            ));
        }
        ir.geometry.points.extend([
            Point::new(
                PointId::mint("test:model:point#start-point").expect("identity grammar"),
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(0.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
            Point::new(
                PointId::mint("test:model:point#end-point").expect("identity grammar"),
                cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(2.0, 0.0, 0.0))
                    .expect("a finite position is a point"),
                None,
            ),
        ]);
        ir.geometry.vertices.extend([
            Vertex::new(
                VertexId::mint("test:model:vertex#start").expect("identity grammar"),
                PointId::mint("test:model:point#start-point").expect("identity grammar"),
            ),
            Vertex::new(
                VertexId::mint("test:model:vertex#end").expect("identity grammar"),
                PointId::mint("test:model:point#end-point").expect("identity grammar"),
            ),
        ]);
        ir.geometry.edges.push(Edge {
            ends: Some(cadmpeg_ir::topology::EdgeEnds::new(
                VertexId::mint("test:model:vertex#start").expect("identity grammar"),
                VertexId::mint("test:model:vertex#end").expect("identity grammar"),
            )),
            ..Edge::new(
                EdgeId::mint("test:model:edge#edge").expect("identity grammar"),
                cadmpeg_ir::topology::EdgeCarrier::new(Some(bounded.clone()), Some([0.0, 2.0]))
                    .unwrap(),
            )
        });
        ir.geometry.curves.push(Curve::new(
            bounded.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Line(
                cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                    Point3::new(0.0, 0.0, 0.0),
                    Vector3::new(0.0, 1.0, 0.0),
                )
                .unwrap(),
            )),
        ));

        let index = CompositeIndex::from_ir(&ir);
        assert_eq!(
            index
                .curve_by_id(&ir, &bounded)
                .map(|curve| curve.geometry.clone()),
            ir.geometry
                .curves
                .iter()
                .find(|curve| curve.id == bounded)
                .map(|curve| curve.geometry.clone()),
        );
        for curve_id in [bounded, edgeless, absent] {
            let scanned = bounded_nurbs_for_curve(&ir, &curve_id, decode_ctx, None)
                .expect("carrier lanes pair");
            let indexed = bounded_nurbs_for_curve(&ir, &curve_id, decode_ctx, Some(&index))
                .expect("carrier lanes pair");
            assert_eq!(
                scanned.as_ref().map(|(carrier, range)| (
                    carrier.degree(),
                    carrier.control_points(),
                    *range
                )),
                indexed.as_ref().map(|(carrier, range)| (
                    carrier.degree(),
                    carrier.control_points(),
                    *range
                )),
            );
        }

        assert!(bounded_nurbs_for_curve(
            &ir,
            &CurveId::mint("test:model:curve#bounded").expect("identity grammar"),
            decode_ctx,
            Some(&index)
        )
        .expect("carrier lanes pair")
        .is_some());
        assert!(bounded_nurbs_for_curve(
            &ir,
            &CurveId::mint("test:model:curve#edgeless").expect("identity grammar"),
            decode_ctx,
            Some(&index)
        )
        .expect("carrier lanes pair")
        .is_none());
        assert!(bounded_nurbs_for_curve(
            &ir,
            &CurveId::mint("test:model:curve#absent").expect("identity grammar"),
            decode_ctx,
            Some(&index)
        )
        .expect("carrier lanes pair")
        .is_none());
    });
}

mod attachments;
mod carrier_projection;

#[test]
fn repeated_nested_composites_flatten_up_to_the_composite_pole_limit() {
    use super::{CompositeCurveError, MAX_COMPOSITE_POLES};

    let base = CurveId::mint("test:model:curve#base").expect("identity grammar");
    let vertex = VertexId::mint("test:model:vertex#base").expect("identity grammar");
    let point = PointId::mint("test:model:point#base").expect("identity grammar");
    let corner = Point3::new(0.0, 0.0, 0.0);
    let mut ir = CadIr::empty();
    ir.geometry.curves.push(Curve::new(
        base.clone(),
        CurveGeometry::Solved(SolvedCurveGeometry::Nurbs(test_nurbs(
            1,
            vec![0.0, 0.0, 1.0, 2.0, 2.0],
            vec![corner, Point3::new(1.0, 0.0, 0.0), corner],
            None,
        ))),
    ));
    ir.geometry.points.push(Point::new(
        point.clone(),
        cadmpeg_ir::scalar::FinitePoint3::new(corner).expect("a finite position is a point"),
        None,
    ));
    ir.geometry
        .vertices
        .push(Vertex::new(vertex.clone(), point));
    ir.geometry.edges.push(Edge {
        ends: Some(cadmpeg_ir::topology::EdgeEnds::new(vertex.clone(), vertex)),
        ..Edge::new(
            EdgeId::mint("test:model:edge#base").expect("identity grammar"),
            cadmpeg_ir::topology::EdgeCarrier::new(Some(base.clone()), Some([0.0, 2.0])).unwrap(),
        )
    });
    let mut levels = vec![base];
    for level in 1..=50 {
        let id =
            CurveId::mint(format!("test:model:curve#level-{level}")).expect("identity grammar");
        let segment = CompositeCurveSegment {
            curve: levels[level - 1].clone(),
            same_sense: true,
            transition: CompositeCurveTransition::Continuous,
        };
        ir.geometry.curves.push(Curve::new(
            id.clone(),
            CurveGeometry::Solved(SolvedCurveGeometry::Composite {
                segments: cadmpeg_ir::geometry::CompositeCurveSegments::try_from(vec![
                    segment.clone(),
                    segment,
                ])
                .unwrap(),
                self_intersect: None,
            }),
        ));
        levels.push(id);
    }

    let mut policy = DecodePolicy::service();
    policy.limits.max_entities = 64;
    let arena = DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[0], &arena, &policy).unwrap();
    let (nurbs, range) = bounded_nurbs_for_curve(&ir, &levels[6], &ctx, None)
        .unwrap()
        .expect("the composite flattens");
    assert_eq!(nurbs.pole_count(), 2 * 64 + 1);
    assert_eq!(range, [0.0, 128.0]);

    let refusal = bounded_nurbs_for_curve(&ir, &levels[50], &ctx, None)
        .expect_err("the children hold more poles than one composite admits")
        .non_resource()
        .expect("the limit refuses this composite alone");
    assert!(matches!(
        refusal,
        CompositeCurveError::PoleLimit {
            limit: MAX_COMPOSITE_POLES
        }
    ));
    ctx.charge_entities(64, "later entities of the file")
        .expect("poles are not entities");
}

fn children(ends: &[[f64; 4]]) -> Vec<super::ChildEnds> {
    let point = |x, y| cadmpeg_ir::scalar::FinitePoint3::new(Point3::new(x, y, 0.0)).unwrap();
    ends.iter()
        .map(|&[x0, y0, x1, y1]| (point(x0, y0), point(x1, y1)))
        .collect()
}

#[test]
fn child_senses_join_the_children_with_the_fewest_reversals() {
    use cadmpeg_ir::topology::Sense::{Forward, Reversed};
    let senses = |ends: &[[f64; 4]]| joining_senses(&children(ends), 1.0e-3);

    assert_eq!(
        senses(&[
            [0.0, 0.0, 1.0, 0.0],
            [1.0, 1.0, 1.0, 0.0],
            [1.0, 1.0, 0.0, 1.0]
        ]),
        Some(vec![Forward, Reversed, Forward])
    );
    // Both readings of a two-sided ring reverse one child; the first is kept.
    assert_eq!(
        senses(&[[0.0, 0.0, 1.0, 0.0], [0.0, 0.0, 1.0, 0.0]]),
        Some(vec![Forward, Reversed])
    );
    assert_eq!(
        senses(&[[1.0, 0.0, 0.0, 0.0], [1.0, 0.0, 2.0, 0.0]]),
        Some(vec![Reversed, Forward])
    );
}

#[test]
fn child_senses_need_a_join_within_the_tolerance_and_open_children() {
    let senses = |ends: &[[f64; 4]]| joining_senses(&children(ends), 1.0e-3);

    assert_eq!(senses(&[[0.0, 0.0, 1.0, 0.0]]), None);
    assert_eq!(
        senses(&[[0.0, 0.0, 1.0, 0.0], [2.0, 0.0, 1.002, 0.0]]),
        None
    );
    assert_eq!(
        senses(&[[0.0, 0.0, 1.0, 0.0], [1.0, 0.0, 1.0, 0.0]]),
        None,
        "a closed child has no sense"
    );
}

#[test]
fn a_composite_whose_child_runs_backward_states_the_reversed_child() {
    let composite = |third: &str| {
        decode(owned_test_file(&[
            OwnedTestEntity::new(110, 0, "A", "00010000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "B", "00010000", "110,1,1,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "C", "00010000", third),
            OwnedTestEntity::new(102, 0, "LOOP", "00000000", "102,3,1,3,5;"),
        ]))
    };
    let segments = |result: &DecodeResult| {
        let curve =
            crate::test_support::test_lookups::curve_by_id(result.ir(), "iges:model:curve#D7");
        let Some(SolvedCurveGeometry::Composite { segments, .. }) = curve.geometry.solved() else {
            panic!("expected the native composite carrier");
        };
        segments
            .iter()
            .map(|segment| (segment.same_sense, segment.transition))
            .collect::<Vec<_>>()
    };
    let (joined, open) = (
        CompositeCurveTransition::Continuous,
        CompositeCurveTransition::Discontinuous,
    );

    let result = composite("110,1,1,0,0,1,0;");
    crate::test_support::assert_single_loss(&result, IgesLossCode::CompositeChildSenseAssumed);
    assert_eq!(
        segments(&result),
        [(true, joined), (false, joined), (true, open)]
    );
    crate::test_support::assert_valid_model(result.ir());

    let apart = composite("110,1,1.002,0,0,1,0;");
    crate::test_support::assert_single_loss(&apart, IgesLossCode::CompositeCarrierDegraded);
    assert!(segments(&apart).iter().all(|(same_sense, _)| *same_sense));
}

#[test]
fn placed_degraded_composite_keeps_and_places_its_segments() {
    let build = |transform: bool| {
        let mut entities = vec![
            OwnedTestEntity::new(110, 0, "A", "00010000", "110,0,0,0,1,0,0;"),
            OwnedTestEntity::new(110, 0, "B", "00010000", "110,1,0.5,0,2,0.5,0;"),
        ];
        if transform {
            entities.push(OwnedTestEntity::new(
                124,
                0,
                "XFORM",
                "00010000",
                "124,1,0,0,5,0,1,0,0,0,0,1,0;",
            ));
            entities.push(OwnedTestEntity::new(
                102,
                0,
                "LOOP",
                "00000000",
                "102,2,1,3;",
            ));
            crate::test_support::test_owned::owned_test_file_with_fields(
                &entities,
                crate::test_support::GLOBAL_V5_0,
                crate::test_support::test_owned::DirectoryFields {
                    transforms: &[(7, 5)],
                    ..crate::test_support::test_owned::DirectoryFields::default()
                },
            )
        } else {
            entities.push(OwnedTestEntity::new(
                102,
                0,
                "LOOP",
                "00000000",
                "102,2,1,3;",
            ));
            owned_test_file(&entities)
        }
    };

    let unplaced = decode(build(false));
    assert!(
        unplaced
            .ir()
            .geometry
            .edges
            .iter()
            .any(|edge| edge.id.as_str() == "iges:model:edge#D5"),
        "losses={:#?}",
        unplaced.report().losses
    );

    let placed = decode(build(true));
    let edge = placed
        .ir()
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id.as_str() == "iges:model:edge#D7")
        .unwrap_or_else(|| panic!("losses={:#?}", placed.report().losses));
    let curve_id = edge.curve().expect("placed composite edge curve");
    let curve = placed
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *curve_id)
        .expect("placed composite curve");
    let Some(cadmpeg_ir::geometry::SolvedCurveGeometry::Transformed(placed_curve)) =
        curve.geometry.solved()
    else {
        panic!(
            "expected Transformed composite curve, got {:?}",
            curve.geometry
        );
    };
    let placed_transform = placed_curve.transform();
    let ends = edge.ends.as_ref().expect("placed composite ends");
    let point_pos = |vertex_id: &cadmpeg_ir::ids::VertexId| {
        let vertex = placed
            .ir()
            .geometry
            .vertices
            .iter()
            .find(|v| v.id == *vertex_id)
            .unwrap();
        placed
            .ir()
            .geometry
            .points
            .iter()
            .find(|p| p.id == vertex.point)
            .unwrap()
            .position()
            .get()
    };
    assert_eq!(
        placed_transform
            .apply_point(cadmpeg_ir::math::Point3::new(0.0, 0.0, 0.0))
            .map(cadmpeg_ir::scalar::FinitePoint3::get),
        Some(cadmpeg_ir::math::Point3::new(5.0, 0.0, 0.0))
    );
    assert_eq!(
        point_pos(&ends.start),
        cadmpeg_ir::math::Point3::new(5.0, 0.0, 0.0)
    );
    assert_eq!(
        point_pos(&ends.end),
        cadmpeg_ir::math::Point3::new(7.0, 0.5, 0.0)
    );
}
