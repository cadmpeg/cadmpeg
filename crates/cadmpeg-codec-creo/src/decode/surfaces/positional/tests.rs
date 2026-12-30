// SPDX-License-Identifier: Apache-2.0

use crate::test_support::feature_row;
use crate::test_support::resolved_surface_parameters;
use crate::test_support::run_transfer;
use crate::test_support::surface_row;
use cadmpeg_ir::geometry::SolvedSurfaceGeometry;
use cadmpeg_test_support::ids::mint;
use cadmpeg_test_support::wire;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::test_support::build_prt;
use crate::CreoCodec;

#[test]
fn unresolved_round_type26_frames_are_not_admitted_as_constant_tori() {
    let mut scan = crate::test_support::empty_container_scan();
    scan.features.rows.push(feature_row(
        913,
        Some(crate::feature::schema::SchemaClass::Round),
    ));
    scan.surfaces.rows.extend([
        surface_row(7, crate::surface::SurfaceKind::TorusOrSphere, 913, 7),
        surface_row(8, crate::surface::SurfaceKind::TorusOrSphere, 913, 8),
    ]);
    let parameter = |surface_id, minor_radius| {
        resolved_surface_parameters(
            surface_id,
            usize::try_from(surface_id).expect("fixture index fits usize"),
            crate::surface::InlineSurfaceCarrier::Torus(
                crate::surface::PositionalTorusFrame::new(
                    [0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0],
                    [1.0, 0.0, 0.0],
                    5.0,
                    minor_radius,
                )
                .expect("valid positional torus frame"),
            ),
        )
    };
    scan.surfaces
        .parameters
        .extend([parameter(7, 1.0), parameter(8, 2.0)]);
    let mut ir = cadmpeg_ir::document::CadIr::empty();

    assert_eq!(
        run_transfer(super::transfer_positional_tori, &scan, &mut ir)
            .expect("valid source object identity"),
        0
    );
    assert!(ir.geometry.surfaces.is_empty());
}

#[test]
fn transfers_an_exact_zero_major_inline_frame_as_a_sphere() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x26, 4, 0x01, 0, 0, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    let mut scan = crate::container::scan_bytes_ok(build_prt(
        "inline-sphere",
        &[("ND:0:VisibGeom:0", payload)],
    ));
    assert_eq!(scan.surfaces.rows.len(), 1);
    assert_eq!(scan.surfaces.parameters.len(), 1);
    scan.surfaces.parameters[0].carrier = crate::surface::SurfaceParameterCarrier::Resolved(
        crate::surface::InlineSurfaceCarrier::Torus(
            crate::surface::PositionalTorusFrame::new(
                [2.0, 2.0, 4.0],
                [0.0, 0.0, 1.0],
                [-1.0, 0.0, 0.0],
                0.0,
                2.0,
            )
            .expect("valid positional torus frame"),
        ),
    );
    let mut ir = cadmpeg_ir::document::CadIr::empty();

    assert_eq!(
        run_transfer(super::transfer_positional_tori, &scan, &mut ir)
            .expect("valid source object identity"),
        1
    );
    let Some(SolvedSurfaceGeometry::Sphere(sphere_surface)) =
        ir.geometry.surfaces[0].geometry.solved()
    else {
        panic!("zero-major positional frame must transfer as a sphere");
    };
    let radius = sphere_surface.radius().get();
    assert_eq!(radius, 2.0);
}

#[test]
fn positional_sphere_is_in_millimeters_at_ir_admission() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x26, 4, 0x01, 0, 0, 0xe3]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    let mut scan = crate::container::scan_bytes_ok(build_prt(
        "inline-sphere",
        &[("ND:0:VisibGeom:0", payload)],
    ));
    scan.surfaces.parameters[0].carrier = crate::surface::SurfaceParameterCarrier::Resolved(
        crate::surface::InlineSurfaceCarrier::Torus(
            crate::surface::PositionalTorusFrame::new(
                [1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                0.0,
                2.0,
            )
            .expect("valid positional sphere frame"),
        ),
    );
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::new(
        cadmpeg_ir::scalar::PositiveReal::new(25.4),
    );
    crate::decode::with_service_context(|ctx| {
        super::transfer_positional_tori(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut source_carriers,
        )
        .expect("positional sphere transfer");
    });
    let surface = ir.geometry.surfaces.first().expect("positional sphere");
    let Some(SolvedSurfaceGeometry::Sphere(sphere)) = surface.geometry.solved() else {
        panic!("positional sphere changed family");
    };
    assert_eq!(sphere.center().get(), [25.4, 0.0, 0.0].into());
    assert_eq!(sphere.radius().get(), 50.8);
    let cadmpeg_ir::geometry::SurfaceGeometry::Solved(SolvedSurfaceGeometry::Sphere(source)) =
        source_carriers.surface_geometry(surface)
    else {
        panic!("source positional sphere changed family");
    };
    assert_eq!(source.radius().get(), 2.0);
}

const LOWER_SPHERE_BODY: [u8; 33] = [
    0x18, 0x18, 0x01, 0x11, 0x2e, 0xb0, 0x12, 0x47, 0x05, 0x33, 0x2d, 0x2d, 0xff, 0xff, 0xff, 0xff,
    0xff, 0x29, 0x47, 0x05, 0x33, 0x2e, 0x05, 0x33, 0x2d, 0x31, 0xa6, 0x66, 0x66, 0x66, 0x66, 0x66,
    0x18,
];
const UPPER_SPHERE_BODY: [u8; 33] = [
    0x18, 0x18, 0x01, 0x11, 0x2e, 0xb8, 0x12, 0x47, 0x05, 0x33, 0x2d, 0x28, 0xb3, 0x33, 0x33, 0x33,
    0x33, 0x33, 0x47, 0x05, 0x33, 0x2e, 0x05, 0x33, 0x2d, 0x2e, 0x00, 0x00, 0x00, 0x00, 0x00, 0xd7,
    0x18,
];

fn push_envelope_sphere_row(payload: &mut Vec<u8>, id: u8, body: &[u8]) {
    payload.extend_from_slice(&[id, 0x26, 4, 0x01, 0, 0]);
    payload.extend_from_slice(body);
    payload.push(0xe3);
    payload.extend_from_slice(
        b"srf_prim_ptr(torus)\0\xe0\x01radius1\0\x18\xe0\x01radius2\0\x2e\x05\x33\xe3",
    );
}

#[test]
fn paired_envelope_spheres_do_not_join_rows_from_neighboring_surface_frames() {
    let mut payload = Vec::new();
    payload.extend_from_slice(b"srf_array\0\xf8\x01");
    push_envelope_sphere_row(&mut payload, 7, &LOWER_SPHERE_BODY);
    payload.extend_from_slice(b"srf_array\0\xf8\x01");
    push_envelope_sphere_row(&mut payload, 8, &UPPER_SPHERE_BODY);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let result = CreoCodec
        .decode(
            &mut Cursor::new(build_prt(
                "neighboring-frames",
                &[("ND:0:VisibGeom:0", payload)],
            )),
            &DecodeOptions::default(),
        )
        .expect("decode neighboring surface frames");

    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_PAIRED_ENVELOPE_SPHERE_COUNT.as_str()
        ),
        0
    );
}

#[test]
fn paired_envelope_spheres_do_not_join_rows_from_two_prototypes_in_one_frame() {
    let mut payload = Vec::new();
    payload.extend_from_slice(b"srf_array\0\xf8\x02");
    push_envelope_sphere_row(&mut payload, 7, &LOWER_SPHERE_BODY);
    push_envelope_sphere_row(&mut payload, 8, &UPPER_SPHERE_BODY);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let data = build_prt("two-prototypes-one-frame", &[("ND:0:VisibGeom:0", payload)]);
    let scan = crate::container::scan_bytes_ok(data.clone());
    assert_eq!(scan.surfaces.rows.len(), 2);
    assert_eq!(scan.surfaces.parameters.len(), 2);
    assert_eq!(scan.surfaces.prototype_records.len(), 2);
    assert_eq!(
        super::super::prototypes::unique_surface_prototype_associations(&scan)
            .expect("prototype associations")
            .len(),
        2
    );

    let result = CreoCodec
        .decode(&mut Cursor::new(data), &DecodeOptions::default())
        .expect("decode two prototypes in one surface frame");

    assert_eq!(
        wire::coverage_count(
            result.report(),
            crate::coverage::TRANSFERRED_PAIRED_ENVELOPE_SPHERE_COUNT.as_str()
        ),
        0
    );
}

fn append_arc_z_rail_bytes(
    out: &mut Vec<u8>,
    center: [f64; 3],
    radius: f64,
    end1: [f64; 3],
    end2: [f64; 3],
) {
    let push_scalar = |buf: &mut Vec<u8>, val: f64| {
        if val == 0.0 {
            buf.push(0x18);
        } else {
            buf.push(0xed);
            buf.extend_from_slice(&val.to_be_bytes());
        }
    };
    out.extend_from_slice(&[0xf6, 0x0f, 0xe2, 0x01]);
    for c in center {
        push_scalar(out, c);
    }
    push_scalar(out, radius);
    for c in end1 {
        push_scalar(out, c);
    }
    for c in end2 {
        push_scalar(out, c);
    }
    out.extend_from_slice(&[0x18, 0x12, 0x18, 0x18, 0x0f]);
}

#[test]
fn positional_0x2a_ruled_srf_arc_z_decodes_and_evaluates_as_ruled_surface() {
    use cadmpeg_ir::eval::admission::EvaluationAdmission;
    use cadmpeg_ir::eval::model_surface_point_by_id;
    use cadmpeg_ir::geometry::procedural_surfaces::ProceduralSurfaceDefinition;
    use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry, SurfaceGeometry};
    use cadmpeg_ir::ids::SurfaceId;
    use cadmpeg_ir::index::ModelIndex;

    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x2a, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&[0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5, 0x0f, 0x18, 0xe5]);
    payload.extend_from_slice(&[0x2f, 0x24, 0x00]);
    append_arc_z_rail_bytes(
        &mut payload,
        [0.0, 0.0, 0.0],
        5.0,
        [5.0, 0.0, 0.0],
        [0.0, 5.0, 0.0],
    );
    payload.push(0xe3);
    append_arc_z_rail_bytes(
        &mut payload,
        [0.0, 0.0, 10.0],
        5.0,
        [5.0, 0.0, 10.0],
        [0.0, 5.0, 10.0],
    );
    payload.push(0xe3);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let prt = build_prt("c", &[("VisibGeom", payload)]);
    let decoded = CreoCodec
        .decode(&mut Cursor::new(&prt), &DecodeOptions::default())
        .expect("decode synthetic 0x2a ruled_srf part");

    assert!(!decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .any(|proc_srf| {
            matches!(
                proc_srf.definition(),
                ProceduralSurfaceDefinition::Extrusion(_)
            )
        }));

    let surface_id = mint::<SurfaceId>("creo:visibgeom:surface#7");
    let surface = decoded
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id == surface_id)
        .expect("transferred surface");
    let SurfaceGeometry::Procedural {
        construction,
        cache: None,
    } = &surface.geometry
    else {
        panic!("expected ProceduralSurface without linear extrusion cache");
    };
    let procedural = decoded
        .ir()
        .geometry
        .procedural_surfaces
        .iter()
        .find(|proc_srf| proc_srf.id == *construction)
        .expect("ruled procedural surface");
    let ProceduralSurfaceDefinition::Ruled {
        first,
        second,
        cache: None,
    } = procedural.definition()
    else {
        panic!("expected ProceduralSurfaceDefinition::Ruled");
    };

    let rail_one = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *first)
        .expect("first arc_z rail");
    let rail_two = decoded
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id == *second)
        .expect("second arc_z rail");
    for (curve, expected_z) in [(rail_one, 0.0), (rail_two, 10.0)] {
        assert_eq!(
            curve
                .parameter_range
                .map(cadmpeg_ir::scalar::IncreasingParameterInterval::endpoints),
            Some([0.0, std::f64::consts::FRAC_PI_2])
        );
        let CurveGeometry::Solved(SolvedCurveGeometry::Circle(circle)) = &curve.geometry else {
            panic!("expected CircleCurve rail");
        };
        assert!((circle.radius().get() - 5.0).abs() < 1.0e-12);
        assert_eq!(
            <[f64; 3]>::from(circle.center().get()),
            [0.0, 0.0, expected_z]
        );
    }

    let index = ModelIndex::build(decoded.ir());
    let p_start =
        model_surface_point_by_id(EvaluationAdmission::Standard, &index, &surface_id, 0.0, 0.0)
            .expect("evaluate u=0, v=0")
            .get();
    assert!((p_start.x - 5.0).abs() < 1.0e-12);
    assert!(p_start.y.abs() < 1.0e-12);
    assert!(p_start.z.abs() < 1.0e-12);

    let p_mid = model_surface_point_by_id(
        EvaluationAdmission::Standard,
        &index,
        &surface_id,
        std::f64::consts::FRAC_PI_4,
        0.5,
    )
    .expect("evaluate u=pi/4, v=0.5")
    .get();
    let expected_xy = 5.0 * std::f64::consts::FRAC_1_SQRT_2;
    assert!((p_mid.x - expected_xy).abs() < 1.0e-12);
    assert!((p_mid.y - expected_xy).abs() < 1.0e-12);
    assert!((p_mid.z - 5.0).abs() < 1.0e-12);
}

#[test]
fn tabulated_cylinder_dum_array_directrix_decodes_and_rejects_mismatched_records() {
    use crate::surface::{
        ExtrusionLabel, SurfaceNamedParameter, SurfaceNamedValue, SurfacePrototypeFamily,
        SurfacePrototypeRecord,
    };

    let f64_tok = |value: f64| {
        let mut out = vec![0xed];
        out.extend_from_slice(&value.to_be_bytes());
        out
    };
    let build_dum = |controls: [[f64; 3]; 4], first_id: u8, extra_tail: &[u8]| {
        let mut body = vec![0xf8, 3];
        for c in controls[0] {
            body.extend(f64_tok(c));
        }
        body.extend([0xf1, 0xf7, first_id]);
        for point in &controls[1..] {
            body.push(0xe2);
            for c in *point {
                body.extend(f64_tok(c));
            }
        }
        body.extend_from_slice(extra_tail);
        body
    };
    let make_proto = |dum_body: Vec<u8>, local_sys: [f64; 12]| {
        let param = |name: &str, value: SurfaceNamedValue, body: Vec<u8>| SurfaceNamedParameter {
            name: name.to_owned(),
            value,
            body,
            offset: 0,
            value_offset: 0,
        };
        let mut lsys =
            crate::surface::arrays::DimensionedScalars::empty(4, 3).expect("dimensioned local_sys");
        lsys.fill_values(local_sys.into_iter().map(Some).collect())
            .expect("fill local_sys");
        SurfacePrototypeRecord {
            family: SurfacePrototypeFamily::Extrusion(ExtrusionLabel::TabulatedCylinder),
            parameters: vec![
                param(
                    "local_sys",
                    SurfaceNamedValue::ScalarArray(lsys),
                    Vec::new(),
                ),
                param("type", SurfaceNamedValue::CompactInt(19), Vec::new()),
                param("degree", SurfaceNamedValue::CompactInt(3), Vec::new()),
                param(
                    "params",
                    SurfaceNamedValue::Empty,
                    vec![0xf8, 8, 0x18, 0xe6, 0x0f, 0xe6],
                ),
                param(
                    "c_pnts",
                    SurfaceNamedValue::ContiguousEntityReferences(vec![12, 13, 14, 15]),
                    Vec::new(),
                ),
                param(
                    "dum_array",
                    SurfaceNamedValue::Opaque(dum_body.clone()),
                    dum_body,
                ),
            ],
            offset: 0,
        }
    };

    // Row-major matrix rotating local +Z to world +Y, local +Y to world -Z,
    // translated by (-10, 2, 0).
    let local_sys = [
        1.0, 0.0, 0.0, 0.0, 0.0, 1.0, 0.0, -1.0, 0.0, -10.0, 2.0, 0.0,
    ];
    let local_controls = [
        [1.0, 3.0, 0.0],
        [2.0, 4.0, 0.0],
        [3.0, 2.0, 0.0],
        [4.0, 1.0, 0.0],
    ];
    let valid = make_proto(build_dum(local_controls, 12, &[]), local_sys);
    let decoded = valid
        .tabulated_cylinder_dum_array_directrix()
        .expect("valid dum_array directrix");
    assert_eq!(decoded.control_point_ids, [12, 13, 14, 15]);
    assert_eq!(decoded.knots, [0.0, 0.0, 0.0, 0.0, 1.0, 1.0, 1.0, 1.0]);
    assert_eq!(decoded.sweep_axis, [0.0, 1.0, 0.0]);
    assert_eq!(decoded.world_controls[0], [-9.0, 2.0, -3.0]);
    assert_eq!(decoded.world_controls[3], [-6.0, 2.0, -1.0]);

    // Mismatched reference id must be refused.
    let wrong_ref = make_proto(build_dum(local_controls, 13, &[]), local_sys);
    assert!(wrong_ref.tabulated_cylinder_dum_array_directrix().is_none());

    // Trailing bytes must be refused.
    let trailing = make_proto(build_dum(local_controls, 12, &[0x18]), local_sys);
    assert!(trailing.tabulated_cylinder_dum_array_directrix().is_none());

    // Non-orthonormal local_sys must be refused.
    let mut bad_lsys = local_sys;
    bad_lsys[0] = 2.0;
    let bad_frame = make_proto(build_dum(local_controls, 12, &[]), bad_lsys);
    assert!(bad_frame.tabulated_cylinder_dum_array_directrix().is_none());
}
