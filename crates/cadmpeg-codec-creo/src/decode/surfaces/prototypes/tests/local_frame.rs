use crate::decode::surfaces::prototypes::prototype_local_frame;
use crate::surface::{
    SurfaceNamedParameter, SurfaceNamedValue, SurfacePrototypeFamily, SurfacePrototypeRecord,
};

fn record(values: [f64; 12]) -> SurfacePrototypeRecord {
    SurfacePrototypeRecord {
        family: SurfacePrototypeFamily::Torus(crate::surface::TorusLabel::Torus),
        parameters: vec![SurfaceNamedParameter {
            name: "local_sys".to_string(),
            value: SurfaceNamedValue::ScalarArray({
                let mut array = crate::surface::arrays::DimensionedScalars::empty(4, 3)
                    .expect("valid scalar array");
                array
                    .fill_values(values.into_iter().map(Some).collect())
                    .expect("matching scalar extent");
                array
            }),
            body: Vec::new(),
            offset: 0,
            value_offset: 0,
        }],
        offset: 0,
    }
}

fn tabulated_cylinder_record(values: Vec<Option<f64>>) -> SurfacePrototypeRecord {
    SurfacePrototypeRecord {
        family: SurfacePrototypeFamily::Extrusion(
            crate::surface::ExtrusionLabel::TabulatedCylinder,
        ),
        parameters: vec![SurfaceNamedParameter {
            name: "local_sys".to_string(),
            value: SurfaceNamedValue::ScalarArray({
                let mut array = crate::surface::arrays::DimensionedScalars::empty(4, 3)
                    .expect("valid scalar array");
                array.fill_values(values).expect("matching scalar extent");
                array
            }),
            body: Vec::new(),
            offset: 0,
            value_offset: 0,
        }],
        offset: 0,
    }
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
    let mut losses = Vec::new();
    let frame = crate::decode::with_service_context(|ctx| {
        super::super::prototype_analytic_local_frame(ctx, &cylinder, 7, &mut losses)
    })
    .expect("bounded cylinder matrix");
    assert_eq!(
        frame,
        Some(([2.0, 3.0, 4.0], [0.0, 0.0, 1.0], [0.0, 1.0, 0.0]))
    );
    assert!(losses.is_empty());
}

#[test]
fn torus_general_rotation_matrix_uses_column_frame() {
    let mut torus = record([0.0; 12]);
    torus.parameters[0].value = SurfaceNamedValue::Opaque(Vec::new());
    torus.parameters[0].body = vec![
        0xf9, 4, 3, 0x0f, 0x18, 0xe4, 0x18, 0x18, 0x10, 0x18, 0x0f, 0x18, 0x18, 0x18, 0x18,
    ];
    let mut losses = Vec::new();
    let frame = crate::decode::with_service_context(|ctx| {
        super::super::prototype_analytic_local_frame(ctx, &torus, 7, &mut losses)
    })
    .expect("bounded torus matrix");
    assert_eq!(
        frame,
        Some(([0.0, 0.0, 0.0], [0.0, -1.0, 0.0], [1.0, 0.0, 0.0]))
    );
    assert!(losses.is_empty());
}
