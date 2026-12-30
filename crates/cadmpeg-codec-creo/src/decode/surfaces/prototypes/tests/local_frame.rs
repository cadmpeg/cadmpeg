use super::{local_sys_value, one_parameter_record};
use crate::decode::surfaces::prototypes::prototype_local_frame;
use crate::surface::{SurfaceNamedValue, SurfacePrototypeFamily, SurfacePrototypeRecord};

fn record(values: [f64; 12]) -> SurfacePrototypeRecord {
    one_parameter_record(
        SurfacePrototypeFamily::Torus(crate::surface::TorusLabel::Torus),
        "local_sys",
        local_sys_value(values.into_iter().map(Some).collect()),
    )
}

fn tabulated_cylinder_record(values: Vec<Option<f64>>) -> SurfacePrototypeRecord {
    one_parameter_record(
        SurfacePrototypeFamily::Extrusion(crate::surface::ExtrusionLabel::TabulatedCylinder),
        "local_sys",
        local_sys_value(values),
    )
}

#[track_caller]
fn assert_analytic_frame(
    record: &SurfacePrototypeRecord,
    expected: ([f64; 3], [f64; 3], [f64; 3]),
) {
    let mut losses = Vec::new();
    let frame = crate::decode::with_service_context(|ctx| {
        super::super::prototype_analytic_local_frame(ctx, record, 7, &mut losses)
    })
    .expect("bounded prototype frame");
    assert_eq!(frame, Some(expected));
    assert!(losses.is_empty());
}

#[test]
fn selects_the_unique_orthogonal_equal_scale_support_candidate() {
    let record = record([
        0.8, 0.6, 0.0, 1.0, 0.0, 0.0, -0.6, 0.8, 0.0, -180.0, -3.0, 40.0,
    ]);

    assert_eq!(
        prototype_local_frame(&record),
        Some(([-180.0, -3.0, 40.0], [0.0, -0.0, 1.0], [0.8, 0.6, 0.0]))
    );
}

#[test]
fn rejects_ambiguous_support_candidates() {
    let record = record([1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, -1.0, 0.0, 0.0, 0.0, 0.0]);

    assert_eq!(prototype_local_frame(&record), None);
}

#[test]
fn tabulated_cylinder_uses_complete_local_system_origin() {
    let mut values = vec![Some(0.0); 12];
    values[9..12].copy_from_slice(&[Some(-4.0), Some(2.5), Some(8.0)]);

    assert_eq!(
        tabulated_cylinder_record(values).tabulated_cylinder_chart_origin(),
        Some([-4.0, 2.5, 8.0])
    );
}

#[test]
fn tabulated_cylinder_uses_compact_local_system_chart_origin() {
    let mut values = vec![Some(0.0); 7];
    values.extend([Some(-12.25), Some(-7.5), Some(0.0), None, None]);

    assert_eq!(
        tabulated_cylinder_record(values).tabulated_cylinder_chart_origin(),
        Some([-12.25, -7.5, 0.0])
    );
}

#[test]
fn tabulated_cylinder_chart_origin_rejects_other_local_system_shapes() {
    let mut values = vec![Some(0.0); 7];
    values.extend([Some(-12.25), Some(-7.5), None, None, None]);

    assert_eq!(
        tabulated_cylinder_record(values).tabulated_cylinder_chart_origin(),
        None
    );
}

#[test]
fn compact_plane_prototype_uses_the_complete_plane_frame_gate() {
    let mut plane = record([0.0; 12]);
    plane.family = SurfacePrototypeFamily::Plane;
    plane.parameters[0].value = SurfaceNamedValue::Opaque(Vec::new());
    plane.parameters[0].body = vec![
        0xf9, 4, 3, 0x0f, 0x18, 0xe6, 0x0f, 0x18, 0x10, 0x18, 0x2f, 0, 0, 0x2f, 8, 0, 0x2f, 0x10, 0,
    ];
    let mut losses = Vec::new();
    let decoded = crate::decode::with_service_context(|ctx| {
        super::super::prototype_analytic_local_frame(ctx, &plane, 7, &mut losses)
    })
    .expect("bounded plane frame");
    assert_eq!(
        decoded,
        Some(([2.0, 3.0, 4.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]))
    );
    assert!(losses.is_empty());
    plane.parameters[0].body.push(0x18);
    let refused = crate::decode::with_service_context(|ctx| {
        super::super::prototype_analytic_local_frame(ctx, &plane, 7, &mut losses)
    })
    .expect("bounded refused plane frame");
    assert!(refused.is_none());
    assert!(losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::PrototypeLocalSystemUnresolved.kind()));
}

#[test]
fn compact_cylinder_matrix_columns_override_generic_support_slot_guesses() {
    let mut cylinder = record([0.0, 1.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 1.0, 2.0, 3.0, 4.0]);
    cylinder.family = SurfacePrototypeFamily::Cylinder;
    cylinder.parameters[0].body = vec![
        0xf9, 4, 3, 0x18, 0x10, 0x18, 0x0f, 0x18, 0xe6, 0x0f, 0x2f, 0, 0, 0x2f, 8, 0, 0x2f, 0x10, 0,
    ];
    assert_analytic_frame(
        &cylinder,
        ([2.0, 3.0, 4.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]),
    );
}

#[test]
fn torus_general_rotation_matrix_uses_column_frame() {
    let mut torus = record([0.0; 12]);
    torus.parameters[0].value = SurfaceNamedValue::Opaque(Vec::new());
    torus.parameters[0].body = vec![
        0xf9, 4, 3, 0x0f, 0x18, 0xe4, 0x18, 0x18, 0x10, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x18,
    ];
    assert_analytic_frame(&torus, ([0.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]));
}

#[test]
fn named_torus_prototype_decodes_positive_dict_head_local_system() {
    let small = f64::from_be_bytes([0x3f, 0xc4, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    let cos_s = (1.0 - small * small).sqrt();
    let mut body = vec![0xf9, 4, 3];
    let push_f64 = |out: &mut Vec<u8>, value: f64| {
        if value == 1.0 {
            out.push(0x0f);
        } else {
            let bytes = value.to_be_bytes();
            let prefix = match bytes[0] {
                0x3f => 0x28,
                0x40 => 0x2d,
                0xbf => 0x41,
                other => panic!("unexpected test float high byte {other:#x}"),
            };
            out.push(prefix);
            out.extend_from_slice(&bytes[1..]);
        }
    };
    push_f64(&mut body, cos_s);
    push_f64(&mut body, -small);
    body.push(0x18);
    body.extend_from_slice(&[0x52, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]);
    push_f64(&mut body, cos_s);
    body.extend_from_slice(&[0x18, 0x18, 0x18, 0x0f]);
    push_f64(&mut body, 1.0);
    push_f64(&mut body, 2.0);
    push_f64(&mut body, 3.0);

    let mut torus = record([0.0; 12]);
    torus.parameters[0].value = SurfaceNamedValue::Opaque(Vec::new());
    torus.parameters[0].body = body;
    assert_analytic_frame(
        &torus,
        ([1.0, 2.0, 3.0], [0.0, 0.0, 1.0], [cos_s, small, 0.0]),
    );
}

#[test]
fn named_torus_prototype_decodes_0x52_slot_zero_and_18_e5_0f_tail() {
    let s = f64::from_be_bytes([0x3f, 0xc4, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00]);
    let c = (1.0 - s * s).sqrt();
    let c_bytes = c.to_be_bytes();
    assert_eq!(c_bytes[0..2], [0x3f, 0xef]);

    let mut body = vec![0xf9, 4, 3];
    // slot 0: 0x52 (0x3fc4) = s
    body.extend_from_slice(&[0x52, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00]);
    // slot 1: 0x7a (0x3fef) = c
    body.push(0x7a);
    body.extend_from_slice(&c_bytes[2..]);
    // slot 2: 0.0
    body.push(0x18);
    // slot 3: 0xc2 (0xbfef) = -c
    body.push(0xc2);
    body.extend_from_slice(&c_bytes[2..]);
    // slot 4: 0x52 (0x3fc4) = s
    body.extend_from_slice(&[0x52, 0x20, 0x00, 0x00, 0x00, 0x00, 0x00]);
    // slots 5..8: 0.0, 0.0, 0.0, 1.0
    body.extend_from_slice(&[0x18, 0xe5, 0x0f]);
    // slots 9..11: origin [4.0, 5.0, 6.0] via 0x2d (ieee8 0x40)
    for value in [4.0_f64, 5.0, 6.0] {
        let bytes = value.to_be_bytes();
        body.push(0x2d);
        body.extend_from_slice(&bytes[1..]);
    }

    let mut torus = record([0.0; 12]);
    torus.parameters[0].value = SurfaceNamedValue::Opaque(Vec::new());
    torus.parameters[0].body = body;
    assert_analytic_frame(&torus, ([4.0, 5.0, 6.0], [0.0, 0.0, 1.0], [s, -c, 0.0]));

    // Truncated 0x52 payload must be refused without emitting a frame.
    let cache = crate::scalar::ScalarCache::default();
    assert_eq!(
        crate::scalar::decode_named_local_system_coordinate(&[0x52, 0x20, 0x00], 0, 0, &cache),
        None
    );
    let mut truncated = record([0.0; 12]);
    truncated.parameters[0].value = SurfaceNamedValue::Opaque(Vec::new());
    truncated.parameters[0].body = vec![0xf9, 4, 3, 0x52, 0x20, 0x00];
    let mut losses = Vec::new();
    let frame = crate::decode::with_service_context(|ctx| {
        super::super::prototype_analytic_local_frame(ctx, &truncated, 9, &mut losses)
    })
    .expect("bounded truncated frame");
    assert_eq!(frame, None);
    assert!(losses.is_empty());
}

#[test]
fn grouped_lattice_plane_prototype_uses_column_major_frame() {
    // Column-major 90-degree Z rotation with 0x19 (+~0):
    // col 0 = [~0, 1, 0], col 1 = [-1, ~0, 0], col 2 = [0, 0, 1], origin = [-3.0, 2.0, 0.0].
    let mut body = vec![0xf9, 4, 3];
    body.extend_from_slice(&[0x19, 0x91, 0xa6, 0x26, 0x33, 0x14, 0x5c, 0x07]); // ~0
    body.extend_from_slice(&[0x10, 0x18, 0x0f]); // -1, 0, 1
    body.extend_from_slice(&[0x19, 0x91, 0xa6, 0x26, 0x33, 0x14, 0x5c, 0x07]); // ~0
    body.extend_from_slice(&[0x18, 0xe5, 0x0f]); // 0, 0, 1
    body.extend_from_slice(&[0x4a, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00]); // -3.0
    body.extend_from_slice(&[0x2d, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00]); // +2.0
    body.push(0x18); // 0.0
    let mut plane = record([0.0; 12]);
    plane.family = SurfacePrototypeFamily::Plane;
    plane.parameters[0].value = SurfaceNamedValue::Opaque(Vec::new());
    plane.parameters[0].body = body;
    let mut losses = Vec::new();
    let (origin, axis, reference) = crate::decode::with_service_context(|ctx| {
        super::super::prototype_analytic_local_frame(ctx, &plane, 7, &mut losses)
    })
    .expect("bounded grouped plane frame")
    .expect("decoded grouped plane frame");
    assert!(losses.is_empty());
    assert_eq!(origin, [-3.0, 2.0, 0.0]);
    assert_eq!(axis, [0.0, 0.0, 1.0]);
    assert!((reference[0] - 6.123_233_995_736_766e-17).abs() < 1e-30);
    assert_eq!(reference[1], 1.0);
    assert_eq!(reference[2], 0.0);
}
