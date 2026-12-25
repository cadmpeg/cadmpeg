// SPDX-License-Identifier: Apache-2.0
#![allow(
    clippy::cloned_ref_to_slice_refs,
    clippy::default_trait_access,
    clippy::if_not_else,
    clippy::needless_pass_by_value,
    clippy::range_plus_one,
    clippy::semicolon_if_nothing_returned,
    clippy::trivially_copy_pass_by_ref
)]

use cadmpeg_test_support::EditableDecodeResult;

use cadmpeg_ir::codec::write::EncodeInput;
use std::io::Cursor;

use cadmpeg_asm::asm_header;
use cadmpeg_ir::codec::write::Encoder;
use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::native_fixture::{decode_full, f3d_native, update_f3d_native};
use crate::test_support::round_trip::{decode_smbh, into_source_less, write};
use crate::test_support::smbh_blends_fixture::synthetic_full_rolling_ball_smbh;
use crate::test_support::smbh_curves_fixture::synthetic_geometry_with_procedural_curve_smbh;
use crate::test_support::smbh_geometry_fixture::dangle_last_reference;
use crate::test_support::smbh_geometry_fixture::{
    synthetic_free_vertex_body_smbh, synthetic_geometry_smbh,
    synthetic_geometry_with_degenerate_curve_smbh, synthetic_geometry_with_face_attribute_smbh,
    synthetic_mixed_face_wire_body_smbh, synthetic_mixed_smbh, synthetic_wire_body_smbh,
};
use crate::test_support::smbh_pcurves_fixture::synthetic_geometry_with_pcurve_smbh;
use crate::test_support::smbh_surfaces_fixture::synthetic_exact_spl_sur_smbh;
use crate::test_support::zip_fixture::f3d_with_smbh;
use crate::F3dCodec;

/// The generated model of `smbh`, with no source image and its first wire on
/// the inward side.
#[track_caller]
fn inward_wire(smbh: &[u8]) -> cadmpeg_ir::CadIr {
    let mut source_less = into_source_less(decode_full(&f3d_with_smbh(smbh)));
    update_f3d_native(&mut source_less, |native| {
        native.wire_topologies[0].side = cadmpeg_asm::brep::records::WireSide::In;
    });
    source_less
}

#[track_caller]
fn assert_valid(ir: &cadmpeg_ir::CadIr, label: &str) {
    let validation =
        cadmpeg_ir::validate::validate_neutral(ir).expect("validate the neutral model");
    assert!(
        validation.is_ok(),
        "{label} findings: {:?}",
        validation.findings
    );
}

#[test]
fn decode_builds_valid_topology_and_geometry() {
    use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};
    use cadmpeg_ir::math::Point3;

    let f3d = f3d_with_smbh(&synthetic_geometry_smbh());
    let result = EditableDecodeResult::from(decode_full(&f3d));

    assert!(result.report().geometry_transferred());
    assert!(result
        .report()
        .notes
        .iter()
        .all(|note| !note.starts_with("container-level inspection only")));
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.loops.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 3);
    assert_eq!(result.ir().geometry.edges.len(), 3);
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    let ownerships = f3d_native(result.ir()).vertex_ownerships;
    assert_eq!(ownerships.len(), 3);
    assert_eq!(
        ownerships
            .iter()
            .map(|metadata| metadata.endpoint_index.code())
            .collect::<Vec<_>>(),
        [0, 1, 0]
    );
    assert_eq!(result.ir().geometry.points.len(), 3);
    assert_eq!(result.ir().geometry.surfaces.len(), 1);
    assert_eq!(f3d_native(result.ir()).face_sidedness.len(), 1);
    assert_eq!(f3d_native(result.ir()).face_sidedness[0].containment, None);
    let continuities = f3d_native(result.ir()).edge_continuities;
    assert_eq!(continuities.len(), 3);
    assert!(continuities
        .iter()
        .all(|metadata| metadata.continuity == "unknown"));
    assert!(continuities
        .iter()
        .all(|metadata| metadata.sense == cadmpeg_ir::topology::Sense::Forward));
    assert!(result
        .source_fidelity()
        .annotations
        .provenance
        .contains_key(result.ir().geometry.bodies[0].id.as_str()));

    // The plane decoded with its stored origin and complete parameter frame.
    match &result.ir().geometry.surfaces[0].geometry {
        SurfaceGeometry::Solved(SolvedSurfaceGeometry::Plane(plane_surface)) => {
            let origin = plane_surface.origin();
            let normal = plane_surface.frame().axis().as_raw();
            let u_axis = plane_surface.frame().reference().as_raw();
            assert_eq!(*origin, Point3::new(0.0, 0.0, 0.0));
            assert_eq!(normal.z, 1.0);
            assert_eq!(*u_axis, cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0));
        }
        other => panic!("expected plane, got {other:?}"),
    }
    // Point coordinates converted centimetre → millimetre (×10).
    let xs: Vec<f64> = result
        .ir()
        .geometry
        .points
        .iter()
        .map(|p| p.position().get().x)
        .collect();
    assert!(xs.contains(&10.0));

    // The decoded document is internally valid: refs resolve, the loop ring
    // closes, no bounds violations.
    let report =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "validation findings: {:?}", report.findings);

    // Edges carry no analytic curve (their carriers were null), which is legal.
    assert!(result
        .ir()
        .geometry
        .edges
        .iter()
        .all(|e| e.curve().is_none()));
    // The loop's coedge ring is the three coedges in order.
    assert_eq!(result.ir().geometry.loops[0].coedges().len(), 3);
}

#[test]
fn history_topology_decode_matches_full_brep_graph() {
    for (bytes, expected_tag_count) in [
        (synthetic_geometry_with_pcurve_smbh(), 0),
        (synthetic_geometry_with_face_attribute_smbh(), 3),
        (synthetic_full_rolling_ball_smbh("rb_blend_spl_sur"), 0),
    ] {
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(
            &bytes,
            &arena,
            &cadmpeg_core::decode::DecodePolicy::service(),
        )
        .expect("fixture is within the service input limit");
        let start = asm_header::record_stream_start(&bytes).expect("record stream start");
        let limit = asm_header::solved_record_limit(&bytes).expect("solved record limit");
        let records = cadmpeg_asm::test_support::sab::frame(
            &bytes,
            start,
            limit,
            cadmpeg_asm::kernel_header::RefWidth::Eight,
        )
        .expect("frame BREP");

        let full_brep = crate::brep::decode_with_workers(
            &ctx,
            &records,
            &bytes,
            "full",
            crate::ids::ID_FORMAT,
            1,
        )
        .expect("valid BREP tolerances");
        let mut full = crate::history::topology_rows::historical_topology_with_tags(&full_brep)
            .expect("topology budget")
            .expect("full topology");
        let history_brep =
            crate::brep::decode_history_topology(&ctx, &records, &bytes, crate::ids::ID_FORMAT)
                .expect("valid BREP tolerances");
        let history = crate::history::topology_rows::historical_topology_with_tags(&history_brep)
            .expect("topology budget")
            .expect("history topology");

        full.face_samples.retain(|sample| {
            !matches!(
                sample.surface,
                crate::history_records::HistoricalFaceSurface::Nurbs(_)
            )
        });
        assert_eq!(history, full);
        assert_eq!(history.persistent_subentity_tags.len(), expected_tag_count);
    }
}

#[test]
fn decode_transfers_generated_wire_body_topology() {
    let result = decode_full(&f3d_with_smbh(&synthetic_wire_body_smbh()));
    let mut result = EditableDecodeResult::from(result);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(
        result.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Wire
    );
    assert_eq!(result.ir().geometry.shells.len(), 1);
    assert!(result.ir().geometry.faces.is_empty());
    assert_eq!(result.ir().geometry.shells[0].wire_edges().count(), 1);
    assert_eq!(result.ir().geometry.edges.len(), 1);
    assert_eq!(result.ir().geometry.vertices.len(), 2);
    assert_eq!(result.ir().geometry.points.len(), 2);
    assert_eq!(result.ir().geometry.curves.len(), 1);
    assert_eq!(f3d_native(result.ir()).wire_topologies.len(), 1);
    assert_eq!(
        f3d_native(result.ir()).wire_topologies[0].side,
        cadmpeg_asm::brep::records::WireSide::Out
    );
    assert_eq!(
        *result.ir().geometry.shells[0]
            .wire_edges()
            .next()
            .expect("wire edge"),
        result.ir().geometry.edges[0].id
    );
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| loss.message.contains("wire=")));
    update_f3d_native(&mut result.ir_mut(), |native| {
        native.wire_topologies[0].side = cadmpeg_asm::brep::records::WireSide::In;
    });
    let mut edited = Vec::new();
    crate::test_support::plan_inherited_write(result.ir(), result.source_fidelity(), &mut edited)
        .expect("wire-side retained edit");
    let edited = decode_full(&edited);
    assert_eq!(
        f3d_native(edited.ir()).wire_topologies[0].side,
        cadmpeg_asm::brep::records::WireSide::In
    );
    let validation =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(
        validation.is_ok(),
        "wire findings: {:?}",
        validation.findings
    );
}

/// The one wire body of `result` holds its one vertex, at the generated point,
/// as a free vertex of its shell.
#[track_caller]
fn assert_free_vertex_wire(result: &cadmpeg_ir::codec::DecodeResult) {
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(
        result.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Wire
    );
    assert!(result.ir().geometry.shells[0].wire_edges().next().is_none());
    assert_eq!(result.ir().geometry.shells[0].free_vertices().count(), 1);
    assert_eq!(result.ir().geometry.vertices.len(), 1);
    assert_eq!(
        result.ir().geometry.points[0].position().get(),
        cadmpeg_ir::math::Point3::new(10.0, 20.0, 30.0)
    );
    assert!(f3d_native(result.ir()).vertex_ownerships.is_empty());
    let wire = &f3d_native(result.ir()).wire_topologies[0];
    assert!(wire.members.edges().is_empty());
    assert_eq!(
        wire.members.free_vertex().cloned(),
        Some(result.ir().geometry.vertices[0].id.clone())
    );
}

#[test]
fn generated_degenerate_curve_decodes_regenerates_and_writes_source_less() {
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
    use cadmpeg_ir::math::Point3;

    let source = f3d_with_smbh(&synthetic_geometry_with_degenerate_curve_smbh());
    let decoded = EditableDecodeResult::from(
        F3dCodec
            .decode(&mut Cursor::new(&source), &DecodeOptions::default())
            .expect("generated degenerate curve decode"),
    );
    let curve = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| {
            matches!(
                curve.geometry,
                CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(_))
            )
        })
        .expect("degenerate curve carrier");
    assert_eq!(
        curve.geometry,
        CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
            cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(Point3::new(0.0, 0.0, 0.0))
                .unwrap()
        ))
    );
    let curve_id = curve.id.clone();

    let mut edited = decoded.ir().clone();
    let edited_curve = edited
        .geometry
        .curves
        .iter_mut()
        .find(|curve| curve.id == curve_id)
        .expect("editable degenerate curve");
    edited_curve.geometry = CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
        cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(Point3::new(2.0, 3.0, 4.0))
            .unwrap(),
    ));
    let mut regenerated = Vec::new();
    crate::test_support::plan_inherited_write(&edited, decoded.source_fidelity(), &mut regenerated)
        .expect("degenerate curve regeneration");
    let regenerated = F3dCodec
        .decode(&mut Cursor::new(regenerated), &DecodeOptions::default())
        .expect("regenerated degenerate curve decode");
    assert!(regenerated.ir().geometry.curves.iter().any(|curve| {
        curve.geometry
            == CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
                cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(Point3::new(
                    2.0, 3.0, 4.0,
                ))
                .unwrap(),
            ))
    }));

    let (mut source_less, _, _) = decoded.into_parts();
    source_less.source = None;
    source_less
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "f3d",
            &[],
        )
        .unwrap();
    let expected = CurveGeometry::Solved(SolvedCurveGeometry::Degenerate(
        cadmpeg_ir::geometry::analytic::DegenerateCurve::try_new(Point3::new(0.0, 0.0, 0.0))
            .unwrap(),
    ));
    let mut encoded = Vec::new();
    F3dCodec
        .plan(EncodeInput::new(&source_less, None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .expect("source-less degenerate curve encode");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .expect("source-less degenerate curve round trip");
    assert!(round_trip
        .ir()
        .geometry
        .curves
        .iter()
        .any(|curve| curve.geometry == expected));
    let validation = cadmpeg_ir::validate::validate_neutral(round_trip.ir())
        .expect("validate the neutral model");
    assert!(
        validation.is_ok(),
        "degenerate-curve findings: {:?}",
        validation.findings
    );
}

#[test]
fn generated_source_less_writes_general_face_wire_body() {
    let decoded = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&synthetic_mixed_face_wire_body_smbh())),
            &DecodeOptions::default(),
        )
        .expect("generated mixed body decode");
    let (mut source_less, _, _) = decoded.into_parts();
    source_less.source = None;
    source_less
        .set_native_unknowns(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            "f3d",
            &[],
        )
        .unwrap();

    let mut encoded = Vec::new();
    F3dCodec
        .plan(EncodeInput::new(&source_less, None))
        .and_then(|plan| plan.write_to(&mut encoded))
        .expect("source-less general body encode");
    let round_trip = F3dCodec
        .decode(&mut Cursor::new(encoded), &DecodeOptions::default())
        .expect("source-less general body round trip");
    assert_eq!(round_trip.ir().geometry.bodies.len(), 1);
    assert_eq!(
        round_trip.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::General
    );
    assert_eq!(round_trip.ir().geometry.faces.len(), 1);
    assert_eq!(round_trip.ir().geometry.shells[0].wire_edges().count(), 1);
    assert_eq!(round_trip.ir().geometry.edges.len(), 4);
    let validation = cadmpeg_ir::validate::validate_neutral(round_trip.ir())
        .expect("validate the neutral model");
    assert!(
        validation.is_ok(),
        "mixed-body findings: {:?}",
        validation.findings
    );
}

#[test]
fn generated_source_less_writes_wire_body_topology() {
    let source_less = inward_wire(&synthetic_wire_body_smbh());
    let expected_curve = source_less.geometry.curves[0].geometry.clone();
    let expected_points = source_less
        .geometry
        .points
        .iter()
        .map(|point| point.position().get())
        .collect::<Vec<_>>();

    let round_trip = decode_full(&write(&source_less, "source-less wire body encode"));
    assert_eq!(round_trip.ir().geometry.bodies.len(), 1);
    assert_eq!(
        round_trip.ir().geometry.bodies[0].kind,
        cadmpeg_ir::topology::BodyKind::Wire
    );
    assert_eq!(round_trip.ir().geometry.shells[0].wire_edges().count(), 1);
    assert_eq!(
        f3d_native(round_trip.ir()).wire_topologies[0].side,
        cadmpeg_asm::brep::records::WireSide::In
    );
    assert_eq!(round_trip.ir().geometry.edges.len(), 1);
    assert_eq!(
        round_trip
            .ir()
            .geometry
            .points
            .iter()
            .map(|point| point.position().get())
            .collect::<Vec<_>>(),
        expected_points
    );
    assert_eq!(round_trip.ir().geometry.curves[0].geometry, expected_curve);
    assert_valid(round_trip.ir(), "wire");
}

#[test]
fn generated_source_less_writes_isolated_vertex_wire() {
    let source_less = inward_wire(&synthetic_free_vertex_body_smbh());
    let round_trip = decode_full(&write(&source_less, "source-less free-vertex wire encode"));
    assert_free_vertex_wire(&round_trip);
    assert!(round_trip.ir().geometry.edges.is_empty());
    let wire = &f3d_native(round_trip.ir()).wire_topologies[0];
    assert_eq!(wire.side, cadmpeg_asm::brep::records::WireSide::In);
    assert_valid(round_trip.ir(), "free-vertex");
}

#[test]
fn decode_keeps_face_on_unknown_surface() {
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    // Rename the plane so the face rests on an undecoded carrier.
    let mut smbh = synthetic_geometry_smbh();
    let needle = b"\x0e\x05plane";
    let pos = smbh
        .windows(needle.len())
        .position(|w| w == needle)
        .expect("plane subident present");
    smbh[pos + 2..pos + 7].copy_from_slice(b"splne");

    let f3d = f3d_with_smbh(&smbh);
    let mut cur = Cursor::new(f3d);
    let result = F3dCodec
        .decode(&mut cur, &DecodeOptions::default())
        .unwrap();

    assert!(result.report().geometry_transferred());
    assert_eq!(result.ir().geometry.faces.len(), 1);
    assert_eq!(result.ir().geometry.coedges.len(), 3);
    assert_eq!(result.ir().geometry.vertices.len(), 3);
    assert_eq!(result.ir().geometry.surfaces.len(), 1);

    let Some(SolvedSurfaceGeometry::Unknown { record }) =
        result.ir().geometry.surfaces[0].geometry.solved()
    else {
        panic!("expected unknown surface geometry");
    };
    let link = record.as_ref().expect("unknown surface links to a record");
    assert!(
        result
            .ir()
            .native_unknowns("f3d")
            .unwrap()
            .iter()
            .any(|u| u.id == *link),
        "the linked unknown record is present in the arena"
    );

    let note = result
        .report()
        .losses
        .iter()
        .find(|l| l.message.contains("unknown-geometry surface"))
        .expect("unknown-surface loss note present");
    assert_eq!(note.severity, cadmpeg_ir::report::Severity::Warning);
    assert!(note.message.contains("Native kinds: splne=1."));

    // The decoded document still validates.
    let report =
        cadmpeg_ir::validate::validate_neutral(result.ir()).expect("validate the neutral model");
    assert!(report.is_ok(), "findings: {:?}", report.findings);
}

#[test]
fn cached_unmodeled_spline_families_retain_exact_shape_and_opaque_construction() {
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::SolvedSurfaceGeometry;

    for family in ["VBL_OFFSURF", "offsetvbsur", "skin_spl_sur2"] {
        let result = F3dCodec
            .decode(
                &mut Cursor::new(f3d_with_smbh(&synthetic_exact_spl_sur_smbh(family))),
                &DecodeOptions::default(),
            )
            .unwrap_or_else(|error| panic!("{family} cached decode: {error}"));
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| {
                matches!(
                    surface.geometry.solved_cache(),
                    Some(SolvedSurfaceGeometry::Nurbs(_))
                )
            })
            .unwrap_or_else(|| panic!("{family} must retain its solved NURBS carrier"));
        let procedural = result
            .ir()
            .geometry
            .procedural_surfaces
            .iter()
            .find(|procedural| {
                result
                    .ir()
                    .geometry
                    .procedural_surface_owner(&procedural.id)
                    == Some(&surface.id)
            })
            .unwrap_or_else(|| panic!("{family} must retain its construction identity"));
        let ProceduralSurfaceDefinition::Unknown {
            record: Some(record),
            ..
        } = procedural.definition()
        else {
            panic!("{family} must retain its opaque construction")
        };
        assert!(result
            .ir()
            .native_unknowns("f3d")
            .unwrap()
            .iter()
            .any(|unknown| unknown.id == *record));
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("unknown-geometry surface")));
    }
}

#[test]
fn faces_with_missing_surface_references_are_given_up() {
    for (surface, cause) in [
        (-1i64, "the face record states no surface"),
        (999, "the face record's surface reference names no record"),
    ] {
        let mut smbh = synthetic_mixed_smbh();
        let start = asm_header::record_stream_start(&smbh).unwrap();
        let limit = asm_header::solved_record_limit(&smbh).unwrap();
        let records = cadmpeg_asm::test_support::sab::frame(
            &smbh,
            start,
            limit,
            cadmpeg_asm::kernel_header::RefWidth::Eight,
        )
        .unwrap();
        let face = records
            .iter()
            .filter(|record| record.head() == "face")
            .nth(1)
            .expect("second generated face");
        // The face, its loop and coedges, and the edges, vertex and point
        // that only its coedges reach, in their sort order. The shell that
        // keeps the other face states unstated members.
        let dropped = [13, 14, 15, 19, 20, 24, 28, 5, 7]
            .map(|index| format!("f3d:brep:entity#{index}"))
            .join(", ");
        assert_eq!(face.index, 5);
        let head = format!(
            "part face stream=\"FusionAssetName[Active]/Breps.BlobParts/Body1.smbh\" offset={} length={} ",
            face.offset, face.len
        );
        let record = &mut smbh[face.offset..face.offset + face.len];
        let surface_ref = record.iter().rposition(|byte| *byte == 0x0c).unwrap();
        record[surface_ref + 1..surface_ref + 9].copy_from_slice(&surface.to_le_bytes());
        let bytes = f3d_with_smbh(&smbh);

        let result = F3dCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("a permissive decode gives the face up and goes on");
        assert_eq!(result.ir().geometry.faces.len(), 1);
        let charge = crate::test_support::charged_part(
            result.ir(),
            &result.report().losses,
            (cadmpeg_ir::unknown::part::Cause::Unreadable, &head),
            &dropped,
        );
        assert!(charge.message.contains(cause), "{}", charge.message);
        assert!(
            charge.message.contains("; marked=[f3d:brep:entity#3]"),
            "{}",
            charge.message
        );
        let shells = &result.ir().geometry.shells;
        assert_eq!(shells.len(), 1);
        assert_eq!(shells[0].id.as_str(), "f3d:brep:entity#3");
        assert_eq!(
            shells[0].unstated,
            Some(cadmpeg_ir::topology::Unstated::Members)
        );
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("required surface reference")));
        crate::test_support::assert_pinned_refusal(bytes, &head);
    }
}

#[test]
fn decode_reports_undecoded_edge_curve_kinds() {
    let mut smbh = synthetic_geometry_with_procedural_curve_smbh();
    let needle = b"nubs";
    let position = smbh
        .windows(needle.len())
        .position(|window| window == needle)
        .expect("procedural NURBS cache present");
    smbh[position] = b'x';

    let result = F3dCodec
        .decode(
            &mut Cursor::new(f3d_with_smbh(&smbh)),
            &DecodeOptions::default(),
        )
        .expect("undecoded edge-curve carrier remains a successful topology decode");

    let note = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.message.contains("no decodable inline B-spline cache"))
        .expect("undecoded edge-curve loss note");
    assert!(
        note.message.contains("Native kinds: intcurve=1."),
        "{}",
        note.message
    );
}

#[test]
fn decode_reports_dangling_edge_curve_references() {
    let mut smbh = synthetic_geometry_smbh();
    dangle_last_reference(&mut smbh, 10);

    let result = decode_smbh(
        &smbh,
        "dangling curve reference remains a successful topology decode",
    );
    let note = result
        .report()
        .losses
        .iter()
        .find(|loss| loss.message.contains("no decodable inline B-spline cache"))
        .expect("dangling edge-curve loss note");
    assert!(note.message.contains("Native kinds: dangling-reference=1."));
}
