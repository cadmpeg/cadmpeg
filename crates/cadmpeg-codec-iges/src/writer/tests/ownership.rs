// SPDX-License-Identifier: Apache-2.0
//! Exact domains and source dependencies at semantic export.
use crate::loss::IgesLossCode;
use crate::test_support::decode;
use crate::test_support::write_at;
use crate::{IgesCodec, IgesVersion};
use cadmpeg_ir::codec::write::{EncodeInput, Encoder};
use cadmpeg_ir::geometry::nurbs::{NurbsSurface, NurbsSurfaceAxis, NurbsSurfaceLanes};
use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
use cadmpeg_ir::geometry::surface_payloads::ExactSurfacePayload;
use cadmpeg_ir::geometry::{ProceduralSurface, SolvedSurfaceGeometry, Surface, SurfaceGeometry};
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::topology::IncreasingParameterInterval;
use cadmpeg_ir::{CadIr, SourceGeometryRole, SourceObjectAssociation};
use cadmpeg_test_support::losses::charged_kind;

fn rectangle() -> CadIr {
    let basis = NurbsSurface::from_lanes(
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 5.0, 5.0], false),
        NurbsSurfaceAxis::new(1, vec![0.0, 0.0, 5.0, 5.0], false),
        NurbsSurfaceLanes::new(
            vec![
                vec![Point3::new(0.0, 0.0, 0.0), Point3::new(0.0, 10.0, 0.0)],
                vec![Point3::new(10.0, 0.0, 0.0), Point3::new(10.0, 10.0, 0.0)],
            ],
            None,
        ),
        false,
    )
    .unwrap();
    let mut ir = CadIr::empty();
    let id = "test:model:surface#rectangle".try_into().unwrap();
    ir.geometry.surfaces.push(Surface::new(
        id,
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(basis)),
    ));
    ir
}

fn round_trip(ir: &CadIr) -> cadmpeg_ir::codec::DecodeResult {
    let (_, bytes) = write_at(ir, IgesVersion::V5_3);
    decode(bytes)
}

fn directory_cards<'a>(bytes: &'a [u8], entity_type: &[u8]) -> Vec<&'a [u8]> {
    bytes
        .chunks_exact(81)
        .filter(|card| card[72] == b'D' && card[..8].trim_ascii() == entity_type)
        .collect()
}

#[test]
fn exact_surface_export_keeps_its_active_rectangle() {
    let mut ir = rectangle();
    let owner = ir.geometry.surfaces[0].id.clone();
    ir.geometry
        .add_procedural_surface(
            &owner,
            ProceduralSurface::new(
                "test:model:procedure#active".try_into().unwrap(),
                ProceduralSurfaceDefinition::Exact(ExactSurfacePayload::from_intervals(
                    IncreasingParameterInterval::new([0.0, 3.0]).unwrap(),
                    IncreasingParameterInterval::new([1.0, 4.0]).unwrap(),
                )),
                None,
            ),
        )
        .unwrap();
    let result = round_trip(&ir);
    let Some(SolvedSurfaceGeometry::Nurbs(basis)) =
        result.ir().geometry.surfaces[0].geometry.solved_cache()
    else {
        panic!("exact NURBS basis")
    };
    assert_eq!(basis.u_knots().as_slice(), &[0.0, 0.0, 3.0, 3.0]);
    assert_eq!(basis.v_knots().as_slice(), &[1.0, 1.0, 4.0, 4.0]);
    assert_eq!(basis.pole(0, 0).unwrap(), Point3::new(0.0, 2.0, 0.0));
    assert_eq!(basis.pole(1, 1).unwrap(), Point3::new(6.0, 8.0, 0.0));
    let definition = &result.ir().geometry.procedural_surfaces[0];
    let ProceduralSurfaceDefinition::Exact(payload) = definition.definition() else {
        panic!("exact domain")
    };
    let ranges = payload.parameter_ranges().expect("exact domain");
    assert_eq!(
        ranges.map(|range| range.map(cadmpeg_ir::scalar::FiniteReal::get)),
        [[0.0, 3.0], [1.0, 4.0]]
    );
}

fn support_association() -> SourceObjectAssociation {
    SourceObjectAssociation {
        geometry_role: Some(SourceGeometryRole::Support),
        ..SourceObjectAssociation::new(
            cadmpeg_ir::codec_id!("step"),
            cadmpeg_core::nonblank_literal!("support"),
        )
    }
}

#[test]
fn unowned_support_surface_and_point_are_withheld_with_loss() {
    let mut ir = rectangle();
    let mut support = ir.geometry.surfaces[0].clone();
    support.id = "test:model:surface#support".try_into().unwrap();
    support.source_object = Some(support_association());
    ir.geometry.surfaces.push(support);
    ir.geometry.points.push(cadmpeg_ir::topology::Point::new(
        "test:model:point#support".try_into().unwrap(),
        cadmpeg_ir::units::FinitePoint3::new(Point3::new(2.0, 3.0, 4.0)).unwrap(),
        Some(support_association()),
    ));
    let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).unwrap();
    assert_eq!(
        generated
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::WriterSupportGeometryNotRepresented.kind())
            .count(),
        2
    );
    let result = decode(generated.bytes);
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert!(result.ir().geometry.faces.is_empty());
    assert_eq!(
        result.ir().geometry.surfaces[0]
            .source_object
            .as_ref()
            .unwrap()
            .geometry_role,
        Some(SourceGeometryRole::Independent)
    );
    assert!(result.ir().geometry.points.is_empty());
    assert!(result.ir().geometry.vertices.is_empty());
}

#[test]
fn support_only_surface_export_writes_the_empty_file() {
    let mut ir = rectangle();
    ir.geometry.surfaces[0].source_object = Some(support_association());
    let synthesis = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).unwrap();
    assert!(synthesis.counts.is_empty());
    assert!(synthesis
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "export/output.empty"));
}

#[test]
fn face_owned_support_surface_remains_available_to_its_owner() {
    let decoded = decode(crate::test_support::test_surface_fixtures::trimmed_plane_file());
    let mut ir = decoded.ir().clone();
    assert_eq!(ir.geometry.surfaces.len(), 1);
    ir.geometry.surfaces[0].source_object = Some(support_association());
    ir.native = cadmpeg_ir::native::Native::default();
    let support = ir.geometry.surfaces[0].id.to_string();
    let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).unwrap();
    assert!(!generated.losses.iter().any(|loss| loss.code
        == crate::loss::IgesLossCode::WriterSupportGeometryNotRepresented.kind()
        && loss.message.contains(&support)));
    let result = decode(generated.bytes);
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(
        result.ir().geometry.surfaces[0]
            .source_object
            .as_ref()
            .unwrap()
            .geometry_role,
        Some(SourceGeometryRole::Support)
    );
    assert!(cadmpeg_check::validate::validate_neutral(result.ir())
        .unwrap()
        .is_ok());
}

#[test]
fn support_curve_without_topology_is_withheld_with_loss() {
    let mut ir = rectangle();
    let fixture = decode(crate::test_support::test_curves_and_surfaces::line_file(0));
    let mut curve = fixture.ir().geometry.curves[0].clone();
    assert!(curve.parameter_range.is_some());
    curve.source_object = Some(support_association());
    ir.geometry.curves.push(curve);
    let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).unwrap();
    assert!(generated
        .losses
        .iter()
        .any(|loss| loss.code == IgesLossCode::WriterSupportGeometryNotRepresented.kind()));
    let result = round_trip(&ir);
    assert!(result.ir().geometry.curves.is_empty());
    assert!(result.ir().geometry.edges.is_empty());
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
}

#[test]
fn dependent_iges_curve_is_withheld_and_the_empty_file_is_written() {
    let mut file = crate::test_support::test_curves_and_surfaces::line_file(0);
    let directory = file
        .chunks_exact_mut(81)
        .find(|card| card[72] == b'D')
        .unwrap();
    directory[64..72].copy_from_slice(b"00010000");
    let decoded = decode(file);
    assert_eq!(decoded.ir().geometry.curves.len(), 1);
    assert!(decoded.ir().geometry.edges.is_empty());
    let synthesis = crate::writer::tests::synthesize(decoded.ir(), IgesVersion::V5_3).unwrap();
    assert!(!synthesis.counts.contains_key("110_line"));
    assert!(synthesis
        .losses
        .iter()
        .any(|loss| loss.code.to_string() == "export/output.empty"));
}

#[test]
fn standalone_edge_with_support_curve_is_withheld_with_counted_export_loss() {
    let decoded = decode(crate::test_support::test_curves_and_surfaces::line_file(0));
    let mut ir = decoded.ir().clone();
    assert_eq!(ir.geometry.edges.len(), 1);
    ir.geometry.curves[0]
        .source_object
        .as_mut()
        .unwrap()
        .geometry_role = Some(SourceGeometryRole::Support);
    let plan = IgesCodec.plan(EncodeInput::new(&ir, None)).unwrap();
    assert_eq!(
        plan.report()
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::WriterSupportEdgeNotRepresented.kind())
            .count(),
        1
    );
    assert_eq!(
        plan.report()
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::WriterSupportGeometryNotRepresented.kind())
            .count(),
        1
    );
    let mut written = Vec::new();
    plan.write_to(&mut written).unwrap();
    let result = decode(written);
    assert!(result.ir().geometry.curves.is_empty());
    assert!(result.ir().geometry.edges.is_empty());
}

#[test]
fn topology_owned_curve_preserves_support_and_independent_roles() {
    let decoded =
        decode(crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file());
    for role in [SourceGeometryRole::Support, SourceGeometryRole::Independent] {
        let mut ir = decoded.ir().clone();
        ir.native = cadmpeg_ir::native::Native::default();
        for curve in &mut ir.geometry.curves {
            let mut source = support_association();
            source.geometry_role = Some(role);
            curve.source_object = Some(source);
        }
        let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).unwrap();
        let expected_status = match role {
            SourceGeometryRole::Support => b"00010000",
            SourceGeometryRole::Independent => b"00000000",
        };
        let curve_entries = directory_cards(&generated.bytes, b"110");
        assert_eq!(curve_entries.len(), ir.geometry.curves.len() * 2);
        assert!(curve_entries
            .chunks_exact(2)
            .all(|entry| &entry[0][64..72] == expected_status));
        let result = decode(generated.bytes);
        assert_eq!(result.ir().geometry.curves.len(), ir.geometry.curves.len());
        assert!(result.ir().geometry.curves.iter().all(|curve| curve
            .source_object
            .as_ref()
            .unwrap()
            .geometry_role
            == Some(SourceGeometryRole::Support)));
    }
}

#[test]
fn topology_owned_curve_without_a_role_is_support_of_its_edge() {
    let decoded =
        decode(crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file());
    let mut ir = decoded.ir().clone();
    ir.native = cadmpeg_ir::native::Native::default();
    for curve in &mut ir.geometry.curves {
        curve.source_object = None;
    }
    let ownership = crate::test_support::with_desktop_context(|ctx| {
        super::super::ownership::SourceOwnership::build(
            ctx,
            cadmpeg_ir::codec::Codec::native_token(&crate::IgesCodec),
            &ir,
        )
    })
    .unwrap();
    assert!(ownership.topology_status(None).is_physically_dependent());
    assert!(!ownership.status(None).is_physically_dependent());
    let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).unwrap();
    let curve_entries = directory_cards(&generated.bytes, b"110");
    assert_eq!(curve_entries.len(), ir.geometry.curves.len() * 2);
    assert!(curve_entries
        .chunks_exact(2)
        .all(|entry| &entry[0][64..72] == b"00010000"));
    let result = decode(generated.bytes);
    assert_eq!(result.ir().geometry.bodies.len(), ir.geometry.bodies.len());
    assert_eq!(result.ir().geometry.curves.len(), ir.geometry.curves.len());
}

#[test]
fn a_free_point_beside_faces_is_written_as_a_point() {
    for file in [
        crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file(),
        crate::test_support::test_surface_fixtures::trimmed_plane_file(),
    ] {
        let decoded = decode(file);
        let mut ir = decoded.ir().clone();
        ir.native = cadmpeg_ir::native::Native::default();
        let free = decode(crate::test_support::test_curves_and_surfaces::point_file());
        let mut point = free.ir().geometry.points[0].clone();
        point.id = "test:model:point#free".try_into().unwrap();
        let mut vertex = free.ir().geometry.vertices[0].clone();
        vertex.id = "test:model:vertex#free".try_into().unwrap();
        vertex.point = point.id.clone();
        ir.geometry.points.push(point);
        ir.geometry.vertices.push(vertex.clone());
        if let Some(body) = ir
            .geometry
            .bodies
            .iter()
            .find(|body| super::super::is_decoder_free_geometry_body(body))
        {
            let region = ir
                .geometry
                .regions
                .iter()
                .find(|region| region.body == body.id)
                .unwrap();
            let shell = ir
                .geometry
                .shells
                .iter_mut()
                .find(|shell| shell.id == region.stated_shells().cloned().collect::<Vec<_>>()[0])
                .unwrap();
            let mut vertices = shell.free_vertices().cloned().collect::<Vec<_>>();
            vertices.push(vertex.id);
            *shell = cadmpeg_ir::topology::Shell::with_members(
                shell.id.clone(),
                shell.region.clone(),
                shell.wire_edges().cloned().collect::<Vec<_>>(),
                vertices,
            );
        } else {
            ir.geometry.bodies.extend(free.ir().geometry.bodies.clone());
            ir.geometry
                .regions
                .extend(free.ir().geometry.regions.clone());
            let shell = &free.ir().geometry.shells[0];
            ir.geometry
                .shells
                .push(cadmpeg_ir::topology::Shell::with_members(
                    shell.id.clone(),
                    shell.region.clone(),
                    Vec::new(),
                    vec![vertex.id],
                ));
        }
        let expected = ir.geometry.points.last().unwrap().position();
        let (report, bytes) = write_at(&ir, IgesVersion::V5_3);
        assert!(
            charged_kind(
                &report.losses,
                &IgesLossCode::WriterFreeGeometryOmitted.kind()
            )
            .is_empty(),
            "{:#?}",
            report.losses
        );
        assert!(
            charged_kind(
                &report.losses,
                &IgesLossCode::WriterUnownedTopologyOmitted.kind()
            )
            .is_empty(),
            "{:#?}",
            report.losses
        );
        assert!(!directory_cards(&bytes, b"116").is_empty());
        let read = decode(bytes);
        assert!(read
            .ir()
            .geometry
            .points
            .iter()
            .any(|point| point.position() == expected));
    }
}

#[test]
fn a_free_vertex_of_a_shell_with_faces_is_reported() {
    for file in [
        crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file(),
        crate::test_support::test_surface_fixtures::trimmed_plane_file(),
    ] {
        for own_shell in [true, false] {
            let mut ir = decode(file.clone()).ir().clone();
            ir.native = cadmpeg_ir::native::Native::default();
            let free = decode(crate::test_support::test_curves_and_surfaces::point_file());
            let mut point = free.ir().geometry.points[0].clone();
            point.id = "test:model:point#free".try_into().unwrap();
            let mut vertex = free.ir().geometry.vertices[0].clone();
            vertex.id = "test:model:vertex#free".try_into().unwrap();
            vertex.point = point.id.clone();
            ir.geometry.points.push(point);
            let faced = ir.geometry.faces[0].shell.clone();
            let shell = ir
                .geometry
                .shells
                .iter_mut()
                .find(|shell| shell.id == faced)
                .unwrap();
            let mut holding = cadmpeg_ir::topology::Shell::with_members(
                shell.id.clone(),
                shell.region.clone(),
                Vec::new(),
                vec![vertex.id.clone()],
            );
            if own_shell {
                *shell = holding;
            } else {
                holding.id = "test:model:shell#beside".try_into().unwrap();
                ir.geometry.shells.push(holding);
            }
            ir.geometry.vertices.push(vertex);
            let (report, _) = write_at(&ir, IgesVersion::V5_3);
            let reported = |kind, name: &str| {
                charged_kind(&report.losses, &kind)
                    .iter()
                    .any(|message| message.contains(name))
            };
            assert!(
                reported(
                    IgesLossCode::WriterUnownedTopologyOmitted.kind(),
                    "vertex#free"
                ) || reported(IgesLossCode::WriterBodyOmitted.kind(), "body"),
                "{own_shell} {:#?}",
                report.losses
            );
        }
    }
}

#[test]
fn duplicate_carriers_on_brep_and_trimmed_sheet_paths_have_export_losses() {
    test_ctx!(ctx);
    for (file, path) in [
        (
            crate::test_support::test_solids_and_structure::explicit_tetrahedron_solid_file(),
            "B-rep",
        ),
        (
            crate::test_support::test_surface_fixtures::trimmed_plane_file(),
            "trimmed-sheet",
        ),
    ] {
        let decoded = decode(file);
        let mut ir = decoded.ir().clone();
        ir.native = cadmpeg_ir::native::Native::default();
        let topology_edge = ir.geometry.coedges[0].edge.clone();
        let mut duplicate = ir
            .geometry
            .edges
            .iter()
            .find(|edge| edge.id == topology_edge)
            .unwrap()
            .clone();
        duplicate.id = "test:model:edge#duplicate".try_into().unwrap();
        ir.geometry.edges.push(duplicate);
        let index = crate::writer::records::TopologyIndex::new(&ir);
        let ignored = super::super::ignored_carrier_geometry(&ctx, &index).unwrap();
        assert!(ignored.edges.contains("test:model:edge#duplicate"));

        let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).unwrap();
        let notes: Vec<_> = generated
            .losses
            .iter()
            .filter(|loss| loss.code == IgesLossCode::WriterDuplicateCarrierOmitted.kind())
            .map(|loss| loss.message.as_str())
            .collect();
        assert_eq!(notes.len(), 1, "{path}: {notes:#?}");
        assert!(
            notes[0].contains(&format!("{} ", ignored.edges.len()))
                && notes[0].contains("edge")
                && notes[0].contains(path),
            "{path}: {notes:#?}"
        );
    }
}

#[test]
fn free_curve_duplicating_a_written_parameter_curve_has_an_export_loss() {
    test_ctx!(ctx);
    let decoded = decode(crate::test_support::test_surface_fixtures::trimmed_plane_file());
    let mut ir = decoded.ir().clone();
    ir.native = cadmpeg_ir::native::Native::default();
    let pcurve = &ir.geometry.pcurves[0];
    let cadmpeg_ir::geometry::pcurve::PcurveGeometry::Nurbs { nurbs } = &pcurve.geometry else {
        panic!("the boundary pcurve is NURBS");
    };
    let range = pcurve.parameter_range().unwrap().get();
    let carrier = cadmpeg_ir::geometry::nurbs::NurbsCurve::from_lanes(
        nurbs.degree(),
        nurbs.knots().to_vec(),
        nurbs
            .control_points()
            .iter()
            .map(|point| Point3::new(point.u, point.v, 0.0))
            .collect(),
        nurbs
            .weights()
            .map(|weights| weights.iter().map(|weight| weight.get()).collect()),
        nurbs.periodic(),
    )
    .unwrap();
    let curve_id: cadmpeg_ir::ids::CurveId = "test:model:curve#duplicate".try_into().unwrap();
    ir.geometry.curves.push(cadmpeg_ir::geometry::Curve::new(
        curve_id.clone(),
        cadmpeg_ir::geometry::CurveGeometry::Solved(
            cadmpeg_ir::geometry::SolvedCurveGeometry::Nurbs(carrier),
        ),
    ));
    let topology_edge = ir.geometry.coedges[0].edge.clone();
    let mut duplicate = ir
        .geometry
        .edges
        .iter()
        .find(|edge| edge.id == topology_edge)
        .unwrap()
        .clone();
    duplicate.id = "test:model:edge#duplicate".try_into().unwrap();
    duplicate.carrier =
        cadmpeg_ir::topology::EdgeCarrier::new(Some(curve_id), Some(range)).unwrap();
    ir.geometry.edges.push(duplicate);
    let index = crate::writer::records::TopologyIndex::new(&ir);
    let ignored = super::super::ignored_carrier_geometry(&ctx, &index).unwrap();
    assert!(ignored.curves.contains("test:model:curve#duplicate"));

    let generated = crate::writer::tests::synthesize(&ir, IgesVersion::V5_3).unwrap();
    let notes: Vec<_> = generated
        .losses
        .iter()
        .filter(|loss| loss.code == IgesLossCode::WriterDuplicateCarrierOmitted.kind())
        .map(|loss| loss.message.as_str())
        .collect();
    assert_eq!(notes.len(), 2, "{notes:#?}");
    assert!(
        notes[0].contains("edge") && notes[0].contains("trimmed-sheet"),
        "{notes:#?}"
    );
    assert!(
        notes[1].contains("curve") && notes[1].contains("trimmed-sheet"),
        "{notes:#?}"
    );
}

#[test]
fn parameter_space_carriers_are_not_exported_as_unowned_model_curves() {
    for (file, expected_pcurves) in [
        (
            crate::test_support::test_surface_fixtures::trimmed_plane_file(),
            1,
        ),
        (
            crate::test_support::test_drawing_and_trimming::multi_pcurve_boundary_file(),
            2,
        ),
    ] {
        let decoded = decode(file);
        let generated = crate::writer::tests::synthesize(decoded.ir(), IgesVersion::V5_3).unwrap();
        let curve_entries = directory_cards(&generated.bytes, b"126");
        assert_eq!(curve_entries.len(), (1 + expected_pcurves) * 2);
        assert_eq!(
            generated
                .losses
                .iter()
                .filter(|loss| loss.code
                    == crate::loss::IgesLossCode::WriterSupportGeometryNotRepresented.kind())
                .count(),
            expected_pcurves
        );
        let result = decode(generated.bytes);
        assert_eq!(result.ir().geometry.faces.len(), 1);
        assert_eq!(result.ir().geometry.pcurves.len(), expected_pcurves);
        assert_eq!(result.ir().geometry.edges.len(), 1);
    }
}

#[test]
fn unowned_parameter_curve_is_withheld_on_the_free_geometry_path() {
    use crate::test_support::test_owned::{owned_test_file, OwnedTestEntity};
    let file = owned_test_file(&[
        OwnedTestEntity::new(110, 0, "PCURVE", "00010500", "110,0,0,0,1,1,0;"),
        OwnedTestEntity::new(116, 0, "POINT", "00000000", "116,2,3,4,0;"),
    ]);
    let decoded = decode(file);
    let generated = crate::writer::tests::synthesize(decoded.ir(), IgesVersion::V5_3).unwrap();
    assert!(generated.losses.iter().any(|loss| loss.code
        == crate::loss::IgesLossCode::WriterSupportGeometryNotRepresented.kind()
        && loss.message.contains("parameter-space carrier")));
    let result = decode(generated.bytes);
    assert!(result.ir().geometry.curves.is_empty());
    assert_eq!(result.ir().geometry.points.len(), 1);
}

#[test]
fn a_curve_that_only_an_unwritten_construction_names_is_no_free_curve() {
    let line = |name: &str, x: f64| cadmpeg_ir::geometry::Curve {
        parameter_range: IncreasingParameterInterval::new([0.0, 10.0]),
        ..cadmpeg_ir::geometry::Curve::new(
            format!("test:model:curve#{name}").try_into().unwrap(),
            cadmpeg_ir::geometry::CurveGeometry::Solved(
                cadmpeg_ir::geometry::SolvedCurveGeometry::Line(
                    cadmpeg_ir::geometry::analytic::LineCurve::try_new(
                        Point3::new(x, 0.0, 0.0),
                        cadmpeg_ir::math::Vector3::new(0.0, 1.0, 0.0),
                    )
                    .unwrap(),
                ),
            ),
        )
    };
    let mut ir = rectangle();
    ir.geometry.curves = vec![
        line("first-rail", 0.0),
        line("second-rail", 10.0),
        line("alone", 20.0),
    ];
    let lines = |ir: &CadIr| directory_cards(&write_at(ir, IgesVersion::V5_3).1, b"110").len();
    assert_eq!(lines(&ir), 2 * 3);

    let [first, second] = [0, 1].map(|index: usize| ir.geometry.curves[index].id.clone());
    let owner = ir.geometry.surfaces[0].id.clone();
    ir.geometry
        .add_procedural_surface(
            &owner,
            ProceduralSurface::new(
                "test:model:procedure#ruled".try_into().unwrap(),
                ProceduralSurfaceDefinition::Ruled {
                    first,
                    second,
                    cache: None,
                },
                None,
            ),
        )
        .unwrap();
    assert_eq!(lines(&ir), 2);
}
