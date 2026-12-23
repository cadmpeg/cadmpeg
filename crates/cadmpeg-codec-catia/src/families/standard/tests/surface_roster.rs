use crate::families::standard::records::{StandardCurveGeometry, StandardSurfaceRecord};
use crate::test_support::test_bytes::le_f32;

fn freeform_core(tag: u32, mid: [u8; 2]) -> Vec<u8> {
    let mut bytes = tag.to_le_bytes().to_vec();
    bytes.extend_from_slice(&mid);
    for value in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0, 0.0, 0.0, 0.0, 2.0] {
        bytes.extend_from_slice(&le_f32(value));
    }
    bytes.push(0x01);
    bytes
}

fn cylinder_record(tag: u32) -> Vec<u8> {
    let mut record = tag.to_le_bytes().to_vec();
    record.extend_from_slice(&[0x1a, 0, 0x33, 0x33]);
    record.resize(73, 0);
    record[72] = 0xff;
    record
}

fn spline_support_row(tag: u32, disc: [u8; 2], face0: u8, face1: u8) -> Vec<u8> {
    let mut row = vec![0x60];
    row.extend_from_slice(&tag.to_le_bytes());
    row.extend_from_slice(&disc);
    row.push(face0);
    row.push(face1);
    row
}

#[test]
fn standard_surface_roster_admits_ffff_freeform_cores() {
    let mut bytes = freeform_core(0x1234, [0xff, 0xff]);
    bytes.extend(cylinder_record(0x5678));
    bytes.push(0x60);

    let records = crate::families::standard::records::standard_surface_records(&bytes, 2)
        .expect("ffff freeform roster");
    assert!(matches!(
        records[0],
        StandardSurfaceRecord::Freeform {
            pos: 0,
            tag: 0x1234,
            forward: true,
            ..
        }
    ));
    assert!(crate::families::standard::records::roster_uses_ffff_freeform(&bytes, &records));
}

#[test]
fn sequential_surface_walk_takes_the_first_of_two_chains() {
    let mut first = cylinder_record(0x5678);
    first.extend(cylinder_record(0x5679));
    first.push(0x60);
    let mut bytes = first.clone();
    bytes.extend(cylinder_record(0x567a));
    bytes.extend(cylinder_record(0x567b));
    bytes.push(0x60);

    assert!(crate::families::standard::records::standard_surface_records(&bytes, 2).is_none());
    let records = crate::families::standard::records::sequential_surface_records(&bytes, &bytes, 2)
        .expect("first sequential chain");
    assert_eq!(records.len(), 2);
    assert!(matches!(
        records[0],
        StandardSurfaceRecord::Analytic(prefix) if prefix.target == 0x5678
    ));
    assert!(matches!(
        records[1],
        StandardSurfaceRecord::Analytic(prefix) if prefix.target == 0x5679
    ));
}

#[test]
fn sequential_surface_walk_starts_at_surfacic_reps_byte_14() {
    let mut surfaces = vec![0; 9];
    surfaces.extend_from_slice(&[0xa5, 0xd4, 0x68, 0x53, 0x00]);
    surfaces.extend(cylinder_record(0x5678));
    surfaces.push(0x60);
    let mut brep = vec![0x11, 0x22];
    brep.extend_from_slice(&surfaces);

    assert!(
        crate::families::standard::records::sequential_surface_records(&brep, &surfaces, 1)
            .is_some()
    );
    surfaces[13] = 0x02;
    brep.truncate(2);
    brep.extend_from_slice(&surfaces);
    assert!(
        crate::families::standard::records::sequential_surface_records(&brep, &surfaces, 1)
            .is_none()
    );
}

#[test]
fn sequential_surface_walk_keeps_the_unique_chain() {
    let mut bytes = cylinder_record(0x5678);
    bytes.extend(cylinder_record(0x5679));
    bytes.push(0x60);
    let unique = crate::families::standard::records::standard_surface_records(&bytes, 2)
        .expect("unique chain");
    let sequential =
        crate::families::standard::records::sequential_surface_records(&bytes, &bytes, 2)
            .expect("sequential chain");
    assert!(matches!(
        (unique[0], sequential[0]),
        (
            StandardSurfaceRecord::Analytic(left),
            StandardSurfaceRecord::Analytic(right)
        ) if left.pos == right.pos && left.target == right.target
    ));
    assert!(matches!(
        (unique[1], sequential[1]),
        (
            StandardSurfaceRecord::Analytic(left),
            StandardSurfaceRecord::Analytic(right)
        ) if left.pos == right.pos && left.target == right.target
    ));
}

#[test]
fn a_failed_unique_and_sequential_walk_takes_signature_order() {
    let mut bytes = cylinder_record(0x5678);
    bytes.extend(cylinder_record(0x5679));
    assert!(crate::families::standard::records::standard_surface_records(&bytes, 1).is_none());
    assert!(
        crate::families::standard::records::sequential_surface_records(&bytes, &bytes, 1).is_none()
    );
    assert!(
        crate::families::standard::records::standard_roster_records(&bytes, &bytes, 1).is_none()
    );
    let (records, assumption) =
        crate::families::standard::records::standard_roster_with_fallback(&bytes, &bytes, 1);
    assert_eq!(
        assumption,
        crate::families::standard::records::StandardRosterAssumption::Signature
    );
    assert_eq!(records.len(), 2);
    assert!(matches!(
        records[0],
        StandardSurfaceRecord::Analytic(prefix) if prefix.target == 0x5678
    ));
    assert!(matches!(
        records[1],
        StandardSurfaceRecord::Analytic(prefix) if prefix.target == 0x5679
    ));
}

#[test]
fn sequential_surface_walk_rejects_invalid_bounds() {
    let mut bytes = cylinder_record(0x5678);
    bytes[32..36].copy_from_slice(&f32::NAN.to_le_bytes());
    bytes.push(0x60);
    assert!(
        crate::families::standard::records::sequential_surface_records(&bytes, &bytes, 1).is_none()
    );
}

#[test]
fn sequential_surface_walk_admits_five_ulp_containment_error() {
    let mut bytes = cylinder_record(0x5678);
    for (index, value) in [0.0f32, 0.0, 0.0, 1.0, 1.0, 1.0, 5.2e-7, 0.0, 0.0, 1.0]
        .into_iter()
        .enumerate()
    {
        let at = 32 + 4 * index;
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }
    bytes.push(0x60);
    let records = crate::families::standard::records::sequential_surface_records(&bytes, &bytes, 1)
        .expect("five-ulp containment");
    assert_eq!(records.len(), 1);

    let mut excess = bytes.clone();
    excess[32 + 24..32 + 28].copy_from_slice(&8.0e-7f32.to_le_bytes());
    assert!(
        crate::families::standard::records::sequential_surface_records(&excess, &excess, 1)
            .is_none()
    );
}

#[test]
fn standard_curve_supports_admit_ffff_spline_rows() {
    let mut bytes = cylinder_record(0x5678);
    bytes.extend(cylinder_record(0x5679));
    bytes.extend(spline_support_row(7, [0xff, 0xff], 0, 1));
    let rows = crate::test_support::with_service_context(|ctx| {
        crate::families::standard::records::standard_curve_supports(ctx, &bytes, &bytes, 2, Some(1))
    })
    .expect("ffff spline supports");
    assert_eq!(rows.len(), 1);
    assert_eq!(rows[0].tag, 7);
    assert_eq!(rows[0].faces, [0, 1]);
    assert!(matches!(rows[0].geometry, StandardCurveGeometry::Bspline));
    assert!(crate::families::standard::records::supports_use_ffff_spline(&bytes, &rows));
}

/// A header that counts the surface records puts another section between the
/// records and the support rows.
#[test]
fn a_counted_surfacic_reps_header_separates_the_roster_from_the_supports() {
    let mut surfaces = vec![0; 9];
    surfaces.extend_from_slice(&[0xa5, 0xd4, 0x68, 0x53, 0x02]);
    surfaces.extend(cylinder_record(0x5678));
    surfaces.extend(freeform_core(0x1234, [0, 0]));
    surfaces.extend_from_slice(&[0x02, 0x10, 0x04, 0x04, 0xfc, 0xff]);
    for tag in 0..3 {
        surfaces.extend(spline_support_row(tag, [0, 0], 0, 1));
    }

    let (records, assumption) =
        crate::families::standard::records::standard_roster_with_fallback(&surfaces, &surfaces, 2);
    assert_eq!(
        assumption,
        crate::families::standard::records::StandardRosterAssumption::Sequential
    );
    assert!(matches!(
        records[..],
        [
            StandardSurfaceRecord::Analytic(_),
            StandardSurfaceRecord::Freeform { tag: 0x1234, .. }
        ]
    ));
    let supports = crate::families::standard::records::standard_curve_supports(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surfaces,
        &surfaces,
        2,
        Some(3),
    )
    .expect("support rows");
    assert_eq!(supports.len(), 3);
}

/// Null cores fill the surface slots of face rows outside the run.
#[test]
fn null_surface_cores_separate_the_roster_from_the_supports() {
    let mut null_core = vec![0; 46];
    null_core.push(0x01);
    let mut surfaces = vec![0; 9];
    surfaces.extend_from_slice(&[0xa5, 0xd4, 0x68, 0x53, 0x00]);
    surfaces.extend(cylinder_record(0x5678));
    surfaces.extend(freeform_core(0x1234, [0, 0]));
    surfaces.extend(null_core.repeat(2));
    for tag in 0..3 {
        surfaces.extend(spline_support_row(tag, [0, 0], 0, 1));
    }

    let (records, assumption) =
        crate::families::standard::records::standard_roster_with_fallback(&surfaces, &surfaces, 2);
    assert_eq!(
        assumption,
        crate::families::standard::records::StandardRosterAssumption::Sequential
    );
    assert_eq!(records.len(), 2);
    let supports = crate::families::standard::records::standard_curve_supports(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &surfaces,
        &surfaces,
        2,
        Some(3),
    )
    .expect("support rows");
    assert_eq!(supports.len(), 3);
}
