// SPDX-License-Identifier: Apache-2.0

use crate::validate::validate_neutral;
use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::ids::{CoedgeId, CurveId, EdgeId};
use cadmpeg_ir::report::check::Check;

#[test]
fn coedge_use_curve_requires_a_resolved_carrier() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.geometry.coedges[0].use_curve = Some(cadmpeg_ir::topology::CoedgeUseCurve {
        curve: CurveId::mint("missing:model:use-curve#0").expect("valid identity"),
        parameter_range: cadmpeg_ir::scalar::ParameterInterval::new([0.0, 1.0]).unwrap(),
    });
    let report = validate_neutral(&ir).expect("validate the neutral model");
    let missing: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| finding.message.contains("missing:model:use-curve#0"))
        .collect();
    assert_eq!(missing.len(), 1, "{missing:#?}");
    assert_eq!(missing[0].check, Check::ReferentialIntegrity);
    assert_eq!(missing[0].rule.as_str(), "topology.references-missing");
    assert!(missing[0].message.contains("curve"), "{missing:#?}");
}

#[test]
fn new_topology_references_are_validated() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.geometry.shells[0]
        .add_wire_edge(EdgeId::mint("test:model:entity#missing-wire").expect("valid identity"));
    ir.geometry.shells[0].add_free_vertex(
        cadmpeg_ir::ids::VertexId::mint("test:model:entity#missing-free").expect("valid identity"),
    );
    ir.geometry.coedges[0].radial_next =
        CoedgeId::mint("test:model:entity#missing-radial").expect("valid identity");

    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(report.findings.iter().any(|finding| {
        finding.rule.as_str() == "topology.references-missing"
            && finding.message.contains("wire edge")
    }));
    assert!(report.findings.iter().any(|finding| {
        finding.rule.as_str() == "topology.references-missing"
            && finding.message.contains("free vertex")
    }));
    assert!(report.findings.iter().any(|finding| {
        finding.rule.as_str() == "topology.references-missing" && finding.message.contains("coedge")
    }));
}

#[test]
fn coedge_backed_edge_cannot_be_a_wire_edge() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.geometry.shells[0].add_wire_edge(ir.geometry.coedges[0].edge.clone());
    assert!(validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| finding.check == Check::WireTopology));
}

#[test]
fn wire_and_free_topology_negative_cases_are_reported() {
    let mut ir = unit_cube().expect("valid unit cube fixture");

    let mut unowned_edge = ir.geometry.edges[0].clone();
    unowned_edge.id = "synthetic:test:edge#unowned"
        .try_into()
        .expect("valid identity");
    ir.geometry.edges.push(unowned_edge);

    let mut duplicate_edge = ir.geometry.edges[1].clone();
    duplicate_edge.id = "synthetic:test:edge#duplicate"
        .try_into()
        .expect("valid identity");
    {
        for member in [duplicate_edge.id.clone(), duplicate_edge.id.clone()] {
            ir.geometry.shells[0].add_wire_edge(member);
        }
    };
    ir.geometry.edges.push(duplicate_edge);

    let mut unowned_vertex = ir.geometry.vertices[0].clone();
    unowned_vertex.id = "synthetic:test:vertex#unowned"
        .try_into()
        .expect("valid identity");
    ir.geometry.vertices.push(unowned_vertex);

    ir.geometry.shells[0]
        .add_free_vertex(ir.geometry.edges[0].ends.as_ref().unwrap().start.clone());
    ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Wire;
    ir.finalize();

    let findings = validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings;
    for message in [
        "wire edge must belong to exactly one shell",
        "free vertex must belong to exactly one shell",
        "free vertex is also referenced by an edge",
        "wire body contains faces",
    ] {
        assert!(
            findings.iter().any(|finding| {
                finding.check == Check::WireTopology && finding.message == message
            }),
            "missing `{message}` in {findings:?}"
        );
    }
    assert!(
        findings
            .iter()
            .any(|finding| finding.message == "wire body contains faces"
                && finding.severity == cadmpeg_ir::report::Severity::Warning),
        "{findings:?}"
    );
}

#[test]
fn singular_loop_vertex_cannot_have_multiple_free_shell_owners() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let vertex = ir.geometry.vertices[0].id.clone();
    ir.geometry.loops[0].boundary = cadmpeg_ir::topology::LoopBoundary::Vertex {
        vertex: vertex.clone(),
        pcurves: Vec::new(),
    };
    ir.geometry.shells[0].add_free_vertex(vertex.clone());
    let mut second_shell = ir.geometry.shells[0].clone();
    second_shell.id = "synthetic:test:shell#second"
        .try_into()
        .expect("valid identity");
    second_shell.members = vec![cadmpeg_ir::topology::ShellMember::FreeVertex { id: vertex }];
    ir.geometry.regions[0].push_shell(second_shell.id.clone());
    ir.geometry.shells.push(second_shell);

    assert!(validate_neutral(&ir)
        .expect("validate the neutral model")
        .findings
        .iter()
        .any(|finding| {
            finding.check == Check::WireTopology
                && finding.message == "free vertex must belong to exactly one shell"
        }));
}

#[test]
fn carrierless_edge_range_requires_finite_values_but_not_ordering() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    ir.geometry.edges[0].set_curve(None).unwrap();
    ir.geometry.edges[0].carrier = cadmpeg_ir::topology::EdgeCarrier::new(
        ir.geometry.edges[0].curve().cloned(),
        Some([1.0, 0.0]),
    )
    .unwrap();
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(!report.findings.iter().any(|finding| {
        finding.check == Check::ParameterDomain
            && finding.entity.as_deref() == Some(ir.geometry.edges[0].id.as_str())
    }));

    assert!(cadmpeg_ir::topology::EdgeCarrier::new(
        ir.geometry.edges[0].curve().cloned(),
        Some([f64::NAN, 0.0])
    )
    .is_err());
}

#[test]
fn vertex_loop_is_valid_and_exclusive_with_coedges() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let face_id = ir.geometry.faces[0].id.clone();
    let vertex_id = ir.geometry.vertices[0].id.clone();
    let loop_id =
        cadmpeg_ir::ids::LoopId::mint("synthetic:cube:vertex-loop#0").expect("valid identity");
    ir.geometry.loops.push(cadmpeg_ir::topology::Loop {
        id: loop_id.clone(),
        face: face_id,
        boundary: cadmpeg_ir::topology::LoopBoundary::Vertex {
            vertex: vertex_id,
            pcurves: Vec::new(),
        },
    });
    let face_loops = ir.geometry.faces[0]
        .loops
        .stated()
        .cloned()
        .chain(std::iter::once(loop_id.clone()))
        .collect();
    ir.geometry.faces[0].loops = cadmpeg_ir::topology::FaceLoops::unspecified(face_loops);
    ir.finalize();
    cadmpeg_ir::examples::add_document_root(&mut ir);
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(report.is_ok(), "{:#?}", report.findings);
}

#[test]
fn spring_support_reference_findings_name_the_construction() {
    use cadmpeg_ir::geometry::procedural_curves::ProceduralCurveDefinition;
    use cadmpeg_ir::geometry::surface_curves::{SpringLayout, SpringPcurve, SpringSupport};
    use cadmpeg_ir::geometry::ProceduralCurve;
    use cadmpeg_ir::ids::{ProceduralCurveId, SurfaceId};

    let mut ir = unit_cube().expect("valid unit cube fixture");
    let owner = ProceduralCurveId::mint("test:model:procedural-curve#spring").unwrap();
    let missing = SurfaceId::mint("test:model:surface#missing").unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        owner.clone(),
        ProceduralCurveDefinition::Spring(
            cadmpeg_ir::geometry::curve_payloads::SpringCurvePayload::try_new(
                SpringLayout::ContextFirst {
                    supports: [
                        SpringSupport::Surface(missing.clone()),
                        SpringSupport::Ranges([[0.0, 1.0]; 2]),
                    ],
                    first_pcurve: Box::new(SpringPcurve::Range([0.0, 1.0])),
                    second_pcurve: None,
                    parameter_range: [0.0, 1.0],
                    discontinuities: [Vec::new(), Vec::new(), Vec::new()],
                    discontinuity_flag: false,
                    cache: None,
                },
                1,
            )
            .unwrap(),
        ),
    ));
    let report = validate_neutral(&ir).expect("validate the neutral model");
    assert!(report.findings.iter().any(|finding| {
        finding.check == Check::ReferentialIntegrity
            && finding.entity.as_deref() == Some(owner.as_str())
            && finding.message == format!("references missing surface `{missing}`")
    }));
}

#[test]
fn a_solid_uses_each_curved_edge_at_least_twice() {
    const RULE: &str = "topology.edge-used-once-faces-solid-body";
    let warnings = |ir: &cadmpeg_ir::CadIr| {
        validate_neutral(ir)
            .expect("validate the neutral model")
            .findings
            .into_iter()
            .filter(|finding| finding.rule.as_str() == RULE)
            .map(|finding| (finding.severity, finding.entity))
            .collect::<Vec<_>>()
    };
    let cube = unit_cube().expect("valid unit cube fixture");
    assert!(warnings(&cube).is_empty());

    let mut ir = cube;
    let first = ir.geometry.coedges[0].clone();
    let partner = first.radial_next.clone();
    let mut copy = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == first.edge)
        .cloned()
        .unwrap();
    copy.id = EdgeId::mint("test:model:edge#copy").expect("valid identity");
    ir.geometry.edges.push(copy);
    for coedge in &mut ir.geometry.coedges {
        if coedge.id == first.id {
            coedge.edge = EdgeId::mint("test:model:edge#copy").unwrap();
            coedge.radial_next = first.id.clone();
        } else if coedge.id == partner {
            coedge.radial_next = partner.clone();
        }
    }
    ir.finalize();
    let found = warnings(&ir);
    assert_eq!(found.len(), 2, "{found:?}");
    for edge in [first.edge.as_str(), "test:model:edge#copy"] {
        assert!(
            found.contains(&(cadmpeg_ir::report::Severity::Warning, Some(edge.to_owned()))),
            "{found:?}"
        );
    }

    ir.geometry.bodies[0].kind = cadmpeg_ir::topology::BodyKind::Sheet;
    assert!(warnings(&ir).is_empty());
}

#[test]
fn two_faces_sharing_an_id_do_not_report_loop_listed_twice() {
    let mut ir = unit_cube().expect("valid unit cube fixture");
    let duplicate_face = ir.geometry.faces[0].clone();
    let face_id = duplicate_face.id.clone();
    ir.geometry.faces.insert(0, duplicate_face);

    let report = validate_neutral(&ir).expect("validate the neutral model");
    let twice: Vec<_> = report
        .findings
        .iter()
        .filter(|finding| {
            finding.rule.as_str() == "topology.face-lists-loop-more-once"
                && finding.entity.as_deref() == Some(face_id.as_str())
        })
        .collect();
    assert!(twice.is_empty(), "{twice:#?}");
}
