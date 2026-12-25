// SPDX-License-Identifier: Apache-2.0
//! The results of bodies over synthetic naming reports (`catia.md` §7.7).

use std::collections::HashSet;

use cadmpeg_core::decode::test_support::work_charged;
use cadmpeg_ir::examples::unit_cube;

use super::{body_tags, results, MAX_TAG_READS_PER_LISTED_ITEM};
use crate::assemble::cgm_source;
use crate::naming_report::{NamingReport, ReportKey, ReportMember, ReportResult};

/// A report whose results have one member for each listed tag.
fn report(listed: &[(u32, &[u32])]) -> NamingReport {
    let mut report = NamingReport {
        results: Vec::new(),
        members: std::collections::HashMap::new(),
    };
    for (id, (entity, tags)) in (1..).zip(listed) {
        let members = tags.iter().map(|tag| id * 100 + tag).collect::<Vec<_>>();
        for (member, tag) in members.iter().zip(*tags) {
            report.members.insert(
                *member,
                ReportMember {
                    result: id,
                    key: ReportKey::None,
                    sources: Vec::new(),
                    tags: vec![*tag],
                },
            );
        }
        report.results.push(ReportResult {
            id,
            entity: *entity,
            members,
            sources: Vec::new(),
            tags: Vec::new(),
        });
    }
    report
}

/// A body is the last result that lists all its tags. A result with a part of
/// them is another state.
#[test]
fn a_body_is_the_last_result_with_all_its_tags() {
    let bodies = [
        HashSet::from([1, 2, 3]),
        HashSet::from([7]),
        HashSet::from([8, 9]),
        HashSet::new(),
    ];
    let reports = [report(&[
        (40, &[1, 2, 3]),
        (41, &[1, 2, 3, 4]),
        (42, &[1, 2]),
        (43, &[7, 8]),
    ])];
    assert_eq!(results(&reports, &bodies), [Some(41), Some(43), None, None]);
}

/// The tag of a face is that of its carrier or its own. A body with an
/// untagged face has no tags.
#[test]
fn a_body_has_the_tags_of_all_its_faces() {
    let mut cube = unit_cube().expect("cube");
    for (tag, surface) in (0x10..).zip(&mut cube.geometry.surfaces) {
        let kind = if tag % 2 == 0 { "carrier" } else { "face" };
        surface.source_object = Some(cgm_source(kind, tag).expect("source object"));
    }
    assert_eq!(body_tags(&cube.geometry), [(0x10..0x16).collect()]);
    cube.geometry.surfaces[0].source_object = None;
    assert_eq!(body_tags(&cube.geometry), [HashSet::new()]);
}

/// A member that a result lists many times is read one time for it, and the
/// results that share a member have a common bound.
#[test]
fn shared_members_have_a_common_bound() {
    const TAGS: u32 = 1 << 12;
    let shared = |results: u32, listed: usize| {
        let mut report = report(&[(40, &[1])]);
        let tags = (1..=TAGS).collect::<Vec<_>>();
        report.members.get_mut(&101).expect("the member").tags = tags;
        report.results = (0..results)
            .map(|entity| ReportResult {
                id: entity + 1,
                entity: 40 + entity,
                members: vec![101; listed],
                sources: Vec::new(),
                tags: Vec::new(),
            })
            .collect();
        report
    };
    let whole = [(1..=TAGS).collect::<HashSet<_>>()];
    let (found, work) = work_charged(|| results(&[shared(2, 1 << 12)], &whole));
    assert_eq!(found, [Some(41)]);
    assert_eq!(work, u64::from(TAGS));

    // No result has the tag past the last one.
    let more = [(1..=TAGS + 1).collect::<HashSet<_>>()];
    let (found, work) = work_charged(|| results(&[shared(1 << 12, 1)], &more));
    assert_eq!(found, [None]);
    let items = usize::try_from(TAGS).expect("few tags") + (1 << 12);
    let limit = u64::try_from(items * MAX_TAG_READS_PER_LISTED_ITEM).expect("a small limit");
    assert!(work <= limit, "{work} tag reads");
}

/// Wire and point bodies resolve their naming-report results by their
/// `cgm-edge:` and `cgm-vertex:` tags, the same way solid bodies resolve by
/// face tags.
#[test]
fn a_wire_or_point_body_links_by_its_edge_or_vertex_tags() {
    use cadmpeg_ir::geometry::analytic::LineCurve;
    use cadmpeg_ir::geometry::{Curve, CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::ids::{BodyId, CurveId, EdgeId, PointId, RegionId, ShellId, VertexId};
    use cadmpeg_ir::topology::{Body, BodyKind, Edge, EdgeCarrier, Point, Region, Shell, Vertex};

    use crate::test_support::test_b5::{point as finite_point, unit as unit_vector};

    let mut cube = unit_cube().expect("cube");
    let wire_body = BodyId::mint("catia:test:wire-body#0").unwrap();
    let wire_region = RegionId::mint("catia:test:wire-region#0").unwrap();
    let wire_shell = ShellId::mint("catia:test:wire-shell#0").unwrap();
    let curve_id = CurveId::mint("catia:test:wire-curve#0").unwrap();
    let edge_id = EdgeId::mint("catia:test:wire-edge#0").unwrap();
    let point_body = BodyId::mint("catia:test:point-body#0").unwrap();
    let point_region = RegionId::mint("catia:test:point-region#0").unwrap();
    let point_shell = ShellId::mint("catia:test:point-shell#0").unwrap();
    let point_id = PointId::mint("catia:test:free-point#0").unwrap();
    let vertex_id = VertexId::mint("catia:test:free-vertex#0").unwrap();

    cube.geometry.bodies.push(Body {
        id: wire_body.clone(),
        kind: BodyKind::Wire,
        ..cube.geometry.bodies[0].clone()
    });
    cube.geometry.regions.push(Region::new(
        wire_region.clone(),
        wire_body,
        vec![wire_shell.clone()],
    ));
    cube.geometry.curves.push(Curve {
        id: curve_id.clone(),
        parameter_range: None,
        geometry: CurveGeometry::Solved(SolvedCurveGeometry::Line(LineCurve::new(
            finite_point([0.0, 0.0, 0.0]),
            unit_vector([1.0, 0.0, 0.0]),
        ))),
        source_object: Some(cgm_source("edge", 0x51).unwrap()),
    });
    cube.geometry.edges.push(Edge {
        id: edge_id.clone(),
        carrier: EdgeCarrier::new(Some(curve_id), None).unwrap(),
        ends: None,
        tolerance: None,
    });
    cube.geometry
        .shells
        .push(Shell::with_wire_edge(wire_shell, wire_region, edge_id));

    cube.geometry.bodies.push(Body {
        id: point_body.clone(),
        kind: BodyKind::Wire,
        ..cube.geometry.bodies[0].clone()
    });
    cube.geometry.regions.push(Region::new(
        point_region.clone(),
        point_body,
        vec![point_shell.clone()],
    ));
    cube.geometry.points.push(Point::new(
        point_id.clone(),
        finite_point([1.0, 2.0, 3.0]),
        Some(cgm_source("vertex", 0x61).unwrap()),
    ));
    cube.geometry.vertices.push(Vertex {
        id: vertex_id.clone(),
        point: point_id,
        tolerance: None,
    });
    cube.geometry.shells.push(Shell::with_free_vertex(
        point_shell,
        point_region,
        vertex_id,
    ));

    // Tag all cube faces so body 0 stays valid alongside wire and point bodies.
    for (tag, surface) in (0x10..).zip(&mut cube.geometry.surfaces) {
        surface.source_object = Some(cgm_source("carrier", tag).unwrap());
    }
    let tags = body_tags(&cube.geometry);
    assert_eq!(
        tags,
        [
            (0x10..0x16).collect(),
            HashSet::from([0x51]),
            HashSet::from([0x61]),
        ]
    );
    let reports = [report(&[
        (40, &[0x10, 0x11, 0x12, 0x13, 0x14, 0x15]),
        (41, &[0x51]),
        (42, &[0x61]),
    ])];
    assert_eq!(results(&reports, &tags), [Some(40), Some(41), Some(42)]);

    // A wire edge with an `edge-support` tag does not match an edge allocation tag.
    cube.geometry.curves.last_mut().unwrap().source_object =
        Some(cgm_source("edge-support", 0x51).unwrap());
    let tags = body_tags(&cube.geometry);
    assert_eq!(tags[1], HashSet::new());
}

/// A wire body of free vertices tagged by `cgm-vertex:` links to its
/// `GSMZeroDim` stored feature through the public decode path.
#[test]
fn a_wire_result_links_through_decode() {
    use cadmpeg_ir::codec::DecodeOptions;
    use cadmpeg_ir::design::feature::FeatureOperation;

    use crate::design_v11::tests::{decode, has_loss};
    use crate::loss::CatiaLossCode;
    use crate::test_support::test_container::{
        main_stream, outer_container_with_streams, surf_stream,
    };
    use crate::test_support::test_feature_tree::{named_part, NamedEntity};
    use crate::test_support::test_naming_report::{self as synthetic, MemberRow, ResultRow};

    let mut surf = surf_stream();
    let vertex_tags = [0x01_0203_u32, 0x01_0206, 0x01_0209];
    for tag in vertex_tags {
        surf.push(0x54);
        surf.extend_from_slice(&tag.to_le_bytes()[..3]);
        surf.extend_from_slice(&[0, 0, 0]);
    }
    let mut stream = named_part(&[20], vec![NamedEntity::new(20, "GSMZeroDim")]);
    let report = synthetic::report(
        12,
        &[ResultRow {
            id: 1,
            entity: 20,
            members: vec![2, 3, 4],
            sources: Vec::new(),
            tags: Vec::new(),
        }],
        &[
            MemberRow {
                id: 2,
                result: 1,
                key: "*1",
                sources: Vec::new(),
                tags: vec![vertex_tags[0]],
            },
            MemberRow {
                id: 3,
                result: 1,
                key: "*2",
                sources: Vec::new(),
                tags: vec![vertex_tags[1]],
            },
            MemberRow {
                id: 4,
                result: 1,
                key: "*3",
                sources: Vec::new(),
                tags: vec![vertex_tags[2]],
            },
        ],
    );
    stream.extend(synthetic::segment(&report));
    let file = outer_container_with_streams(&stream, &main_stream(), &surf);
    let result = decode(file, &DecodeOptions::default());
    let ir = result.ir();
    assert_eq!(ir.geometry.bodies.len(), 1);
    assert_eq!(
        ir.geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Wire
    );
    let wire_id = ir.geometry.bodies[0].id.clone();
    let stored = ir
        .design
        .features
        .iter()
        .find_map(|feature| match &feature.definition.operation {
            FeatureOperation::Stored { bodies, .. } => Some(bodies.clone()),
            _ => None,
        })
        .expect("GSMZeroDim stored feature");
    assert_eq!(stored, Some(vec![wire_id]));
    assert!(!has_loss(
        &result,
        CatiaLossCode::DesignStoredResultUnlinked,
        ""
    ));
}
