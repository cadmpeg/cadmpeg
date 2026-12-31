use cadmpeg_test_support::bytes::push_fields;
use cadmpeg_test_support::wire;

mod association;
mod local_frame;
mod named_envelopes;
mod plane_charts;
mod spline_rows;

use crate::test_support::visible_surface;
use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::geometry::{SolvedSurfaceGeometry, SurfaceGeometry};

use crate::test_support::{build_prt, push_named_analytic_prototype};
use crate::CreoCodec;

const EPS_PROTOTYPE_RADIUS_MM: f64 = 1.0e-8;

#[test]
fn first_instance_cone_prototype_transfers_its_complete_model_space_frame() {
    const EPS_CONE_FRAME: f64 = f64::EPSILON * 8192.0;

    // Directions (0, 0, -1), (0, 1, 0), (1, 0, 0) by column, and the apex (20, 20, 20).
    let local_system = [
        0x18, 0xe4, 0x0f, 0x18, 0x0f, 0x18, 0x10, 0x18, 0xe4, 0x2f, 0x34, 0x00, 0x2f, 0x34, 0x00,
        0x2f, 0x34, 0x00,
    ];
    let half_angle = [0x74, 0x21, 0xfb, 0x54, 0x44, 0x2d, 0x05];
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x25, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"srf_prim_ptr(cone)\0\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend_from_slice(&local_system);
    payload.extend_from_slice(b"\xe0\x01half_angle\0");
    payload.extend_from_slice(&half_angle);
    payload.extend_from_slice(b"\xe0\x00parent_feats\0\xf8\x01\x04");
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let data = build_prt("c", &[("ND:0:VisibGeom:0", payload)]);
    let scan = crate::container::scan_bytes_ok(data.clone());
    let [prototype] = scan.surfaces.prototype_records.as_slice() else {
        panic!("complete cone prototype");
    };
    assert_eq!(
        prototype.family,
        crate::surface::SurfacePrototypeFamily::Cone
    );
    assert!(crate::surface::prototype_cone_frame(prototype).is_some());
    assert_eq!(
        super::unique_surface_prototype_associations(&scan)
            .expect("prototype associations")
            .len(),
        1
    );

    let result = crate::test_support::decode_prt(&data);
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str().ends_with("#7"))
        .expect("first cone instance");
    assert!(
        matches!(surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cone(cone_surface))
                if {
                    let origin = cone_surface.origin();
        let axis = cone_surface.frame().axis().as_raw();
        let ref_direction = cone_surface.frame().reference().as_raw();
        let half_angle = cone_surface.half_angle().get();
                    (cone_surface.radius().get() == 0.0)
                        && (cone_surface.ratio().get() == 1.0)
                        && ((origin.x - 20.0).abs() < EPS_CONE_FRAME
                            && (origin.y - 20.0).abs() < EPS_CONE_FRAME
                            && (origin.z - 20.0).abs() < EPS_CONE_FRAME
                            && *axis == cadmpeg_ir::math::Vector3::new(1.0, 0.0, 0.0)
                            && *ref_direction == cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0)
                            && (half_angle - std::f64::consts::FRAC_PI_4).abs() < EPS_CONE_FRAME)
                })
    );
}

#[test]
fn later_positional_spline_replay_transfers_as_a_nurbs_surface() {
    let mut payload = b"srf_array\0\xf8\x02".to_vec();
    payload.extend_from_slice(&[7, 0x28, 4, 0x01, 0, 8, 0xe3]);
    payload.extend_from_slice(b"srf_prim_ptr(splsrf)\0");
    payload.extend_from_slice(b"\xe0\x01tan_cond\0\xf8\x02\x03\xe4");
    let mut push_vectors = |name: &str, values: &[u8]| {
        payload.extend_from_slice(&[0xe0, 0x02]);
        payload.extend_from_slice(name.as_bytes());
        payload.extend_from_slice(b"\0\xf9\x04\x03");
        payload.extend_from_slice(values);
    };
    push_vectors(
        "i_points",
        &[
            0x18, 0x18, 0x18, 0x18, 0x0f, 0x18, 0x0f, 0x18, 0x18, 0x0f, 0x0f, 0x18,
        ],
    );
    push_vectors(
        "end_u_tangts",
        &[
            0x0f, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x0f, 0x18, 0x18,
        ],
    );
    push_vectors(
        "end_v_tangts",
        &[
            0x18, 0x0f, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x0f, 0x18, 0x18, 0x0f, 0x18,
        ],
    );
    push_vectors("end_uv_deriv", &[0x18; 12]);
    for name in ["u_params", "v_params"] {
        payload.extend_from_slice(&[0xe0, 0x01]);
        payload.extend_from_slice(name.as_bytes());
        payload.extend_from_slice(b"\0\xf8\x02\x18\x0f");
    }
    push_fields(
        &mut payload,
        "e3 08 28 04 01 00 00 e3 03 e4 18 18 18 18 0f 18 0f 18 18 0f 0f 18 0f 18 18 0f 18 18 \
             0f 18 18 0f 18 18 18 0f 18 18 0f 18 18 0f 18 18 0f 18 18*12 18 0f 18 0f e3",
    );
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let data = build_prt("spline-replay", &[("ND:0:VisibGeom:0", payload)]);
    let result = crate::test_support::decode_prt(&data);
    for surface_id in [7, 8] {
        let surface = result
            .ir()
            .geometry
            .surfaces
            .iter()
            .find(|surface| surface.id.as_str() == format!("creo:visibgeom:surface#{surface_id}"))
            .expect("spline surface");
        assert!(matches!(
            surface.geometry,
            SurfaceGeometry::Solved(SolvedSurfaceGeometry::Nurbs(_))
        ));
    }
}

#[test]
fn first_instance_type26_radius_override_replaces_prototype_radii() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    push_fields(
        &mut payload,
        "07 26 04 01 00 00 18 0d 41 cf ff ff ff e5 79 7b 0e 29 df ff e3",
    );
    push_named_analytic_prototype(&mut payload, "torus", &[("radius1", 1.0), ("radius2", 2.0)]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let data = build_prt("prototype-override", &[("ND:0:VisibGeom:0", payload)]);
    let result = crate::test_support::decode_prt(&data);
    let surface = visible_surface(&result.ir().geometry.surfaces, 7);
    let Some(SolvedSurfaceGeometry::Torus(torus_surface)) = surface.geometry.solved() else {
        panic!("first instance geometry: {:?}", surface.geometry);
    };
    let center = torus_surface.center().get();
    let axis = *torus_surface.frame().axis().as_raw();
    let ref_direction = *torus_surface.frame().reference().as_raw();
    let major_radius = torus_surface.major_radius().get();
    let minor_radius = torus_surface.minor_radius().get();
    assert_eq!(center, [0.0, 0.0, 0.0].into());
    assert_eq!(axis, [1.0, 0.0, 0.0].into());
    assert_eq!(ref_direction, [0.0, 1.0, 0.0].into());
    assert_eq!(major_radius, 0.499_999_999_999_999_94);
    assert_eq!(minor_radius, 0.249_999_999_951_747_04);
}

/// The close that leaves a named half-angle to the complete row grammar.
const COMPLETE_ROW_CLOSE: &[u8] = &[0xf1, 0xf7, 0x0f, 0xe3];
/// The close that leaves it to the named field alone.
const NAMED_FIELD_CLOSE: &[u8] = &[0xf1, 0xf7, 0x0f, 0xe1, 0xe3];

/// The decoded cone row 7 with `half_angle` as its last field, and `rows` after it.
fn decode_cone_with_a_last_half_angle(
    half_angle: &[u8],
    close: &[u8],
    rows: &[&[u8]],
) -> cadmpeg_ir::codec::DecodeResult {
    let count = u8::try_from(rows.len() + 1).expect("row count");
    let mut payload = [&b"srf_array\0\xf8"[..], &[count]].concat();
    payload.extend_from_slice(&[7, 0x25, 4, 0x01, 0, 0]);
    payload.extend_from_slice(b"srf_prim_ptr(cone)\0\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend_from_slice(b"\x18\xe4\x0f\x18\x0f\x18\x10\x18\xe4");
    payload.extend_from_slice(b"\x2f\x34\x00\x2f\x34\x00\x2f\x34\x00");
    payload.extend_from_slice(b"\xe0\x02half_angle\0");
    payload.extend_from_slice(half_angle);
    payload.extend_from_slice(close);
    payload.extend(rows.concat());
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    crate::test_support::decode_section("ND:0:VisibGeom:0", payload)
}

/// The signed half-angle of the cone with `half_angle` as its last field. A cone
/// without one is charged, and the row after the field is always a row.
#[track_caller]
fn signed_half_angle(half_angle: &[u8], close: &[u8]) -> Option<f64> {
    let two_rows = decode_cone_with_a_last_half_angle(
        half_angle,
        close,
        &[&[8, 0x22, 4, 0x01, 0, 0, 0x18, 0xe3]],
    );
    visible_surface(&two_rows.ir().geometry.surfaces, 8);
    let result = decode_cone_with_a_last_half_angle(half_angle, close, &[]);
    let surfaces = &result.ir().geometry.surfaces;
    let code = crate::loss::CreoLossCode::VisibGeomSurfaceUntransferred.kind();
    let charged = result.report().losses.iter().any(|loss| loss.code == code);
    let Some(SolvedSurfaceGeometry::Cone(cone)) = visible_surface(surfaces, 7).geometry.solved()
    else {
        crate::test_support::assert_unknown_visible_surface(surfaces, 7);
        assert!(charged, "{half_angle:02x?}");
        return None;
    };
    assert!(!charged, "{half_angle:02x?}");
    // The stored reference direction is (0, 0, -1). A negative angle turns it around.
    let direction = cone.frame().reference().as_raw();
    assert_eq!(
        [direction.x, direction.y, direction.z.abs()],
        [0.0, 0.0, 1.0]
    );
    Some(-direction.z * cone.half_angle().get())
}

#[test]
fn a_lattice_half_angle_defines_its_cone_and_keeps_the_rows_after_it() {
    let fifth = f64::from_bits(0x3fc9_4441_f8f7_260c);
    let cases: [(&[u8], f64); 10] = [
        // Without a width for the scalar, its byte `f8` reads as the head of an
        // array, and row 8 belongs to the field.
        (&[0x28, 0xc9, 0x44, 0x41, 0xf8, 0xf7, 0x26, 0x0c], fifth),
        (&[0x41, 0xc9, 0x44, 0x41, 0xf8, 0xf7, 0x26, 0x0c], -fifth),
        (&[0x29, 0xd0, 0x00], 0.25),
        (&[0x42, 0xd0, 0x00], -0.25),
        (&[0x2a, 0xd8, 0x00], 0.375),
        (&[0x43, 0xd8, 0x00], -0.375),
        (&[0x2b, 0xd8, 0x00, 0x00], 0.375),
        (&[0x44, 0xd8, 0x00, 0x00], -0.375),
        (&[0x2c, 0xd4, 0, 0, 0, 0, 0], 0.3125),
        (&[0x45, 0xd4, 0, 0, 0, 0, 0], -0.3125),
    ];
    for (bytes, angle) in cases {
        for close in [COMPLETE_ROW_CLOSE, NAMED_FIELD_CLOSE] {
            let read = signed_half_angle(bytes, close);
            assert_eq!(read, Some(angle), "{bytes:02x?} {close:02x?}");
        }
    }
}

#[test]
fn a_dict_half_angle_of_the_named_field_keeps_its_sign() {
    // The named field gives `b7` a positive value, and the frame-slot lane a
    // negative one.
    let cases = [
        (0x4b, 0.0625),
        (0x5b, 0.25),
        (0xb7, 0.625),
        (0xb3, -0.5),
        (0xb8, -0.65625),
    ];
    for (prefix, angle) in cases {
        let bytes = [prefix, 0, 0, 0, 0, 0, 0];
        let read = signed_half_angle(&bytes, NAMED_FIELD_CLOSE);
        assert_eq!(read, Some(angle), "{prefix:02x}");
    }
}

#[test]
fn a_lattice_value_that_is_no_half_angle_defines_no_cone_and_keeps_the_rows_after_it() {
    let cases: [&[u8]; 4] = [
        // A right angle.
        &[0x41, 0xf9, 0x21, 0xfb, 0x54, 0x44, 0x2d, 0x18],
        // The byte `f8` in these values would read as the head of an array.
        &[0x41, 0xfc, 0xf8, 0xf7, 0x26, 0x0c, 0x44, 0x41],
        &[0x28, 0xfc, 0xf8, 0xf7, 0x26, 0x0c, 0x44, 0x41],
        &[0x2d, 0x10, 0xf8, 0xf7, 0x26, 0x0c, 0x44, 0x41],
    ];
    for bytes in cases {
        for close in [COMPLETE_ROW_CLOSE, NAMED_FIELD_CLOSE] {
            let read = signed_half_angle(bytes, close);
            assert_eq!(read, None, "{bytes:02x?} {close:02x?}");
        }
    }
}

#[test]
fn an_empty_half_angle_defines_no_cone_and_keeps_the_rows_after_it() {
    for close in [COMPLETE_ROW_CLOSE, NAMED_FIELD_CLOSE] {
        assert_eq!(signed_half_angle(&[], close), None, "{close:02x?}");
    }
}

#[test]
fn first_instance_cone_takes_the_signs_that_its_row_envelope_proves() {
    let envelope = [
        24, 40, 189, 243, 182, 69, 161, 202, 165, 17, 80, 208, 229, 96, 65, 137, 40, 223, 150, 135,
        43, 2, 12, 74, 40, 182, 240, 6, 141, 184, 186, 203, 47, 10, 0, 222, 105, 120, 212, 253,
        243, 182, 40, 190, 158, 27, 8, 154, 2, 118, 150, 45, 14, 86, 4, 24, 148,
    ];
    let local_system = [
        16, 24, 230, 15, 24, 15, 24, 72, 17, 0, 65, 156, 14, 190, 223, 164, 63, 104, 47, 10, 0,
    ];
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    payload.extend_from_slice(&[7, 0x25, 4, 0x01, 0, 0]);
    payload.extend_from_slice(&envelope);
    payload.push(0xe3);
    payload.extend_from_slice(b"srf_prim_ptr(cone)\0\xe0\x02local_sys\0\xf9\x04\x03");
    payload.extend_from_slice(&local_system);
    payload.extend_from_slice(b"\xe0\x01half_angle\0");
    payload.extend_from_slice(&[116, 33, 251, 84, 68, 45, 40]);
    payload.extend_from_slice(b"\xe0\x00parent_feats\0\xf8\x01\x04");
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");

    let result = crate::test_support::decode_prt(&build_prt("c", &[("ND:0:VisibGeom:0", payload)]));
    let surface = visible_surface(&result.ir().geometry.surfaces, 7);
    let Some(SolvedSurfaceGeometry::Cone(cone)) = surface.geometry.solved() else {
        panic!("first cone instance: {:?}", surface.geometry);
    };
    let origin = cone.origin().get();
    assert_eq!([origin.x, origin.z], [-4.25, 3.25]);
    assert!((origin.y + 0.0274).abs() < 1.0e-9, "{}", origin.y);
}

#[test]
fn first_instance_torus_radii_are_in_millimeters_at_ir_admission() {
    let mut payload = b"srf_array\0\xf8\x01".to_vec();
    push_fields(
        &mut payload,
        "07 26 04 01 00 00 18 0d 41 cf ff ff ff e5 79 7b 0e 29 df ff e3",
    );
    push_named_analytic_prototype(&mut payload, "torus", &[("radius1", 1.0), ("radius2", 2.0)]);
    payload.extend_from_slice(b"crv_array\0\xf3\xf8\0");
    let mut scan = crate::container::scan_bytes_ok(build_prt(
        "prototype-override",
        &[("ND:0:VisibGeom:0", payload)],
    ));
    scan.framing.principal_unit = Some(crate::legacy::PrincipalUnitSystem::InchPoundMassSecond);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut annotations = cadmpeg_ir::AnnotationBuilder::new();
    let mut losses = Vec::new();
    let scale = cadmpeg_ir::scalar::PositiveReal::new(25.4).expect("inch scale");
    let mut source_carriers = crate::decode::source_carriers::SourceUnitCarriers::new(Some(scale));
    crate::decode::with_service_context(|ctx| {
        super::transfer_first_instance_prototype_surfaces(
            ctx,
            &scan,
            &mut ir,
            &mut annotations,
            &mut losses,
            &mut source_carriers,
        )
        .expect("torus prototype transfer");
    });
    let surface = ir.geometry.surfaces.first().expect("torus carrier");
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(torus)) = &surface.geometry else {
        panic!("torus carrier changed family");
    };
    let SurfaceGeometry::Solved(SolvedSurfaceGeometry::Torus(source_torus)) =
        source_carriers.surface_geometry(surface)
    else {
        panic!("source torus carrier changed family");
    };
    assert!((source_torus.major_radius().get() - 0.5).abs() <= EPS_PROTOTYPE_RADIUS_MM);
    assert!((source_torus.minor_radius().get() - 0.25).abs() <= EPS_PROTOTYPE_RADIUS_MM);
    assert!((torus.major_radius().get() - 12.7).abs() <= EPS_PROTOTYPE_RADIUS_MM);
    assert!((torus.minor_radius().get() - 6.35).abs() <= EPS_PROTOTYPE_RADIUS_MM);
}

fn one_parameter_record(
    family: crate::surface::SurfacePrototypeFamily,
    name: &str,
    value: crate::surface::SurfaceNamedValue,
) -> crate::surface::SurfacePrototypeRecord {
    crate::surface::SurfacePrototypeRecord {
        family,
        parameters: vec![crate::surface::SurfaceNamedParameter {
            name: name.to_string(),
            value,
            body: Vec::new(),
            offset: 0,
            value_offset: 0,
        }],
        offset: 0,
    }
}

fn local_sys_value(values: Vec<Option<f64>>) -> crate::surface::SurfaceNamedValue {
    let mut array =
        crate::surface::arrays::DimensionedScalars::empty(4, 3).expect("valid scalar array");
    array.fill_values(values).expect("matching scalar extent");
    crate::surface::SurfaceNamedValue::ScalarArray(array)
}

fn legacy_surface_part(body: &str) -> String {
    format!(
        r"#UGC:2 PART 1
#-END_OF_UGC_HEADER
#P_OBJECT 6
@Sld_VisGeom 1 0
@active_geom 2 0
@srf_array 3 0
@geom_type 4 1
@geom_id 5 1
@feat_id 6 1
@boundary_type 7 1
@next_geom_ptr 8 1
@orient 9 1
{body}#END_OF_P_OBJECT
#Pro/ENGINEER  TM  Version H-01-21
"
    )
}

fn decode_part(
    data: String,
) -> Result<cadmpeg_ir::codec::DecodeResult, cadmpeg_ir::codec::DecodeFailure> {
    CreoCodec.decode(
        &mut Cursor::new(data.into_bytes()),
        &DecodeOptions::default(),
    )
}

fn surface_42(result: &cadmpeg_ir::codec::DecodeResult) -> Option<&cadmpeg_ir::geometry::Surface> {
    result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:visibgeom:surface#42")
}

#[test]
fn legacy_ascii_cylinder_carrier_transfers_with_canonical_units() {
    let data = legacy_surface_part(
        r"@srf_prim_ptr(cylinder) 10 0
@local_sys 11 2
@radius 12 2
@principal_sys_units 13 10
0 13 Inch lbm Second (Pro/E Default)
0 1 ->
1 2 ->
2 3 [1]
3 3 ->
4 4 36
4 5 42
4 6 7
4 7 0
4 8 0
4 9 1
4 10 ->
5 11 [4][3]
$3FF,0,0,0,3FF,0,0,0,3FF,0,0,0
5 12 4000000000000000
",
    );
    let nonvisible_data = data
        .replace("Sld_VisGeom", "Sld_NonVisGeom")
        .replace("active_geom", "inactive_geom");
    let result = decode_part(data).expect("legacy analytic surface decode");
    let surface = surface_42(&result).expect("legacy cylinder surface");
    let Some(SolvedSurfaceGeometry::Cylinder(cylinder_surface)) = surface.geometry.solved() else {
        panic!("legacy surface geometry: {:?}", surface.geometry);
    };
    let origin = cylinder_surface.origin().get();
    let axis = *cylinder_surface.frame().axis().as_raw();
    let ref_direction = *cylinder_surface.frame().reference().as_raw();
    let radius = cylinder_surface.radius().get();
    assert_eq!(origin, [0.0, 0.0, 0.0].into());
    assert_eq!(axis, [0.0, 0.0, 1.0].into());
    assert_eq!(ref_direction, [1.0, 0.0, 0.0].into());
    assert_eq!(radius, 50.8);
    assert_eq!(
        wire::coverage(result.report())["transferred_legacy_ascii_surface_carrier_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["untransferred_visible_surface_row_count"],
        0
    );

    let nonvisible_result =
        decode_part(nonvisible_data).expect("non-visible legacy analytic surface decode");
    let nonvisible_surface = nonvisible_result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "creo:novisgeom:surface#42")
        .expect("non-visible legacy cylinder surface");
    assert!(
        matches!(nonvisible_surface.geometry, SurfaceGeometry::Solved(SolvedSurfaceGeometry::Cylinder(cylinder_surface))
        if {
            let radius = cylinder_surface.radius().get();
            radius == 50.8
        })
    );
    assert_eq!(
        nonvisible_surface
            .source_object
            .as_ref()
            .map(|source| source.object_id.as_str()),
        Some("NovisGeom:42")
    );
}

#[test]
fn legacy_ascii_cone_carrier_transfers_signed_apex_frame() {
    let data = legacy_surface_part(
        r"@srf_prim_ptr(cone) 10 0
@local_sys 11 2
@half_angle 12 2
@principal_sys_units 13 10
0 13 millimeter Newton Second (mmNs)
0 1 ->
1 2 ->
2 3 [1]
3 3 ->
4 4 37
4 5 42
4 6 7
4 7 0
4 8 0
4 9 1
4 10 ->
5 11 [4][3]
$3FF,0,0,0,3FF,0,0,0,3FF,3FF0000000000000,4000000000000000,4008000000000000
5 12 BFE921FB54442D18
",
    );
    let result = decode_part(data).expect("legacy cone decode");
    let surface = surface_42(&result).expect("legacy cone surface");
    let Some(SolvedSurfaceGeometry::Cone(cone_surface)) = surface.geometry.solved() else {
        panic!("legacy surface geometry: {:?}", surface.geometry);
    };
    let origin = cone_surface.origin().get();
    let axis = *cone_surface.frame().axis().as_raw();
    let ref_direction = *cone_surface.frame().reference().as_raw();
    let radius = cone_surface.radius().get();
    let ratio = cone_surface.ratio().get();
    let half_angle = cone_surface.half_angle().get();
    assert_eq!(origin, [1.0, 2.0, 3.0].into());
    assert_eq!(axis, [0.0, 0.0, -1.0].into());
    assert_eq!(ref_direction, [1.0, 0.0, 0.0].into());
    assert_eq!(radius, 0.0);
    assert_eq!(ratio, 1.0);
    assert_eq!(half_angle, std::f64::consts::FRAC_PI_4);
    assert_eq!(
        wire::coverage(result.report())["transferred_legacy_ascii_surface_carrier_count"],
        1
    );
}

#[test]
fn legacy_ascii_plane_carrier_transfers_row_major_origin_and_axes() {
    let data = legacy_surface_part(
        r"@srf_prim_ptr(plane) 10 0
@local_sys 11 2
@principal_sys_units 12 10
0 12 millimeter Newton Second (mmNs)
0 1 ->
1 2 ->
2 3 [1]
3 3 ->
4 4 34
4 5 42
4 6 7
4 7 0
4 8 0
4 9 1
4 10 ->
5 11 [4][3]
$3FF,0,0,0,3FF,0,0,0,3FF,3FF0000000000000,4000000000000000,4008000000000000
",
    );
    let result = decode_part(data).expect("legacy analytic plane decode");
    let surface = surface_42(&result).expect("legacy plane surface");
    let Some(SolvedSurfaceGeometry::Plane(plane_surface)) = surface.geometry.solved() else {
        panic!("legacy surface geometry: {:?}", surface.geometry);
    };
    let origin = plane_surface.origin().get();
    let normal = *plane_surface.frame().axis().as_raw();
    let u_axis = *plane_surface.frame().reference().as_raw();
    assert_eq!(origin, [1.0, 2.0, 3.0].into());
    assert_eq!(normal, [0.0, 0.0, 1.0].into());
    assert_eq!(u_axis, [1.0, 0.0, 0.0].into());
    assert_eq!(
        wire::coverage(result.report())["transferred_legacy_ascii_surface_carrier_count"],
        1
    );
}

#[test]
fn legacy_ascii_spline_carrier_transfers_complete_interpolation_arrays() {
    let real_array = |values: &[f64]| {
        values
            .iter()
            .map(|value| format!("{:016X}", value.to_bits()))
            .collect::<Vec<_>>()
            .join(",")
    };
    let data = format!(
        r"#UGC:2 PART 1
#-END_OF_UGC_HEADER
#P_OBJECT 6
@Sld_VisGeom 1 0
@active_geom 2 0
@srf_array 3 0
@geom_type 4 1
@geom_id 5 1
@feat_id 6 1
@boundary_type 7 1
@next_geom_ptr 8 1
@orient 9 1
@srf_prim_ptr(splsrf) 10 0
@tan_cond 11 1
@i_points 12 2
@u_params 13 2
@v_params 14 2
@u_tangts 15 2
@v_tangts 16 2
@uv_deriv 17 2
@principal_sys_units 18 10
0 18 millimeter Newton Second (mmNs)
0 1 ->
1 2 ->
2 3 [1]
3 3 ->
4 4 40
4 5 42
4 6 7
4 7 0
4 8 0
4 9 1
4 10 ->
5 11 [2]
0 0
5 12 [4][3]
${}
5 13 [2]
${}
5 14 [2]
${}
5 15 [4][3]
${}
5 16 [4][3]
${}
5 17 [4][3]
${}
#END_OF_P_OBJECT
#Pro/ENGINEER  TM  Version H-01-21
",
        real_array(&[0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 1.0, 1.0, 0.0,]),
        real_array(&[0.0, 1.0]),
        real_array(&[0.0, 1.0]),
        real_array(&[1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0,]),
        real_array(&[0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0, 0.0, 1.0, 0.0,]),
        real_array(&[0.0; 12]),
    );
    let result = CreoCodec
        .decode(
            &mut Cursor::new(data.into_bytes()),
            &DecodeOptions::default(),
        )
        .expect("legacy spline surface decode");
    let surface = visible_surface(&result.ir().geometry.surfaces, 42);
    let Some(SolvedSurfaceGeometry::Nurbs(surface)) = surface.geometry.solved() else {
        panic!("legacy spline geometry: {:?}", surface.geometry);
    };
    assert_eq!(surface.poles().len(), 16);
    assert_eq!(surface.u_count(), 4);
    assert_eq!(surface.v_count(), 4);
    assert_eq!(
        wire::coverage(result.report())["transferred_legacy_ascii_surface_carrier_count"],
        1
    );
    assert_eq!(
        wire::coverage(result.report())["transferred_visible_spline_surface_row_count"],
        1
    );
}

fn legacy_spline_grid_part(n: u32, x_step: f64, x_tangent: f64) -> Vec<u8> {
    let real_array = |values: &[f64]| {
        values
            .iter()
            .map(|value| format!("{:016X}", value.to_bits()))
            .collect::<Vec<_>>()
            .join(",")
    };
    let count = usize::try_from(n * n).expect("grid size");
    let parameters: Vec<f64> = (0..n).map(f64::from).collect();
    let points: Vec<f64> = (0..n)
        .flat_map(|i| (0..n).flat_map(move |j| [f64::from(i) * x_step, f64::from(j), 0.0]))
        .collect();
    let u_tangents: Vec<f64> = (0..count).flat_map(|_| [x_tangent, 0.0, 0.0]).collect();
    let v_tangents: Vec<f64> = (0..count).flat_map(|_| [0.0, 1.0, 0.0]).collect();
    let mixed = vec![0.0; count * 3];
    format!(
        r"#UGC:2 PART 1
#-END_OF_UGC_HEADER
#P_OBJECT 6
@Sld_VisGeom 1 0
@active_geom 2 0
@srf_array 3 0
@geom_type 4 1
@geom_id 5 1
@feat_id 6 1
@boundary_type 7 1
@next_geom_ptr 8 1
@orient 9 1
@srf_prim_ptr(splsrf) 10 0
@tan_cond 11 1
@i_points 12 2
@u_params 13 2
@v_params 14 2
@u_tangts 15 2
@v_tangts 16 2
@uv_deriv 17 2
@principal_sys_units 18 10
0 18 millimeter Newton Second (mmNs)
0 1 ->
1 2 ->
2 3 [1]
3 3 ->
4 4 40
4 5 42
4 6 7
4 7 0
4 8 0
4 9 1
4 10 ->
5 11 [2]
0 0
5 12 [{count}][3]
${}
5 13 [{n}]
${}
5 14 [{n}]
${}
5 15 [{count}][3]
${}
5 16 [{count}][3]
${}
5 17 [{count}][3]
${}
#END_OF_P_OBJECT
#Pro/ENGINEER  TM  Version H-01-21
",
        real_array(&points),
        real_array(&parameters),
        real_array(&parameters),
        real_array(&u_tangents),
        real_array(&v_tangents),
        real_array(&mixed),
    )
    .into_bytes()
}

#[test]
fn a_legacy_spline_carrier_decodes_whatever_the_size_of_its_grid() {
    for n in [2, 81] {
        let result = CreoCodec
            .decode(
                &mut Cursor::new(legacy_spline_grid_part(n, 1.0, 1.0)),
                &DecodeOptions::default(),
            )
            .expect("grid decodes");
        assert!(
            result.ir().geometry.surfaces.iter().any(|surface| {
                surface.id.as_str() == "creo:visibgeom:surface#42"
                    && matches!(
                        surface.geometry.solved(),
                        Some(SolvedSurfaceGeometry::Nurbs(_))
                    )
            }),
            "{n} by {n} grid"
        );
        let kind = crate::loss::CreoLossCode::LegacySurfaceCarrierUnresolved.kind();
        assert!(result.report().losses.iter().all(|loss| loss.code != kind));
    }
}

#[test]
fn a_legacy_spline_carrier_whose_poles_overflow_stays_native_and_charges_its_code() {
    let result = CreoCodec
        .decode(
            &mut Cursor::new(legacy_spline_grid_part(3, 0.8e308, -0.8e308)),
            &DecodeOptions::default(),
        )
        .expect("grid decodes");
    let kind = crate::loss::CreoLossCode::LegacySurfaceCarrierUnresolved.kind();
    let charged: Vec<_> = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == kind)
        .collect();
    assert_eq!(charged.len(), 1);
    assert!(charged[0].message.contains("42"));
}

#[test]
fn legacy_carriers_of_the_two_sections_may_share_an_id() {
    use crate::legacy_geometry::{
        LegacySurfaceCarrier, LegacySurfaceGeometry, LegacySurfaceNamespace,
    };
    let mut scan = crate::test_support::empty_container_scan();
    scan.framing.layout = crate::test_support::legacy_layout();
    let row = crate::test_support::surface_row(5, crate::surface::SurfaceKind::Plane, 1, 0);
    scan.surfaces.rows.push(row.clone());
    scan.surfaces.nonvisible_rows.push(row);
    let carrier = |namespace, height| LegacySurfaceCarrier {
        namespace,
        surface_id: 5,
        geometry: LegacySurfaceGeometry::Plane {
            frame: *crate::test_support::positional_cylinder_frame(
                [0.0, 0.0, height],
                [0.0, 0.0, 1.0],
                [1.0, 0.0, 0.0],
                1.0,
                None,
            )
            .frame(),
        },
        offset: 0,
    };
    scan.surfaces.legacy_carriers.extend([
        carrier(LegacySurfaceNamespace::Visible, 1.0),
        carrier(LegacySurfaceNamespace::NonVisible, 2.0),
    ]);
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    let mut losses = Vec::new();
    crate::decode::with_service_context(|ctx| {
        super::transfer_legacy_ascii_surface_carriers(
            ctx,
            &scan,
            &mut ir,
            &mut cadmpeg_ir::AnnotationBuilder::new(),
            &mut losses,
            &mut crate::decode::source_carriers::SourceUnitCarriers::default(),
        )
    })
    .expect("transfer legacy carriers");
    let ids: Vec<_> = ir
        .geometry
        .surfaces
        .iter()
        .map(|surface| surface.id.as_str())
        .collect();
    assert_eq!(
        ids,
        ["creo:visibgeom:surface#5", "creo:novisgeom:surface#5"]
    );
}
