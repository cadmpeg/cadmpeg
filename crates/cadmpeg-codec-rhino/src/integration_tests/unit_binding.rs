// SPDX-License-Identifier: Apache-2.0
use super::{assert_valid, decode};
use crate::chunks::ArchiveVersion;
use cadmpeg_ir::math::Point3;

fn unit_binding_document(unit: Option<i32>) -> (Vec<u8>, Vec<u8>) {
    let archive = ArchiveVersion::V8;
    let object = crate::test_support::test_dump::object_record_with_payload(
        archive,
        1,
        crate::test_support::test_dump::POINT_CLASS,
        &crate::test_support::test_dump::point_payload([1.0, 2.0, 3.0]),
    );
    let settings = unit
        .map(|value| vec![crate::test_support::test_dump::units_record(archive, value)])
        .unwrap_or_default();
    let bytes = crate::test_support::test_dump::minimal_document(
        "80",
        &[
            crate::test_support::test_dump::table(archive, 0x1000_0014, &[]),
            crate::test_support::test_dump::table(archive, 0x1000_0015, &settings),
            crate::test_support::test_dump::table(
                archive,
                0x1000_0013,
                std::slice::from_ref(&object),
            ),
        ],
    );
    (bytes, object)
}

#[test]
fn full_document_unit_binding_admits_only_scaled_geometry() {
    for (unit, transferred, assumed) in [
        (Some(2), true, false),
        (Some(0), true, true),
        (Some(255), false, false),
        (None, false, false),
    ] {
        let (bytes, object) = unit_binding_document(unit);
        let result = decode(bytes);
        assert_eq!(
            result.ir().geometry.points.len(),
            usize::from(transferred),
            "{unit:?}"
        );
        if let Some(point) = result.ir().geometry.points.first() {
            assert_eq!(
                point.position().get(),
                Point3::new(1.0, 2.0, 3.0),
                "{unit:?}"
            );
        }
        assert_eq!(
            result
                .report()
                .losses
                .iter()
                .filter(|loss| {
                    loss.code == crate::loss::RhinoLossCode::GeometryLengthUnitAssumed.kind()
                })
                .count(),
            usize::from(assumed),
            "{unit:?}"
        );
        let retained = result
            .source_fidelity()
            .retained_record("rhino:object:record#000000")
            .unwrap_or_else(|| panic!("{unit:?} object source was not retained"));
        assert_eq!(retained.data(), Some(object.as_slice()), "{unit:?}");
        if transferred {
            assert!(!result
                .report()
                .losses
                .iter()
                .any(|loss| { loss.message.contains("no physical millimetre binding") }));
        } else {
            assert!(result.report().losses.iter().any(|loss| {
                loss.code == crate::loss::RhinoLossCode::ObjectDecodeDiagnostic.kind()
                    && loss
                        .message
                        .contains("no physical millimetre binding (unavailable)")
            }));
        }
        assert_valid(&result);
    }
}

#[test]
fn presentation_tables_retain_unit_dependent_records_without_binding() {
    let archive = ArchiveVersion::V8;
    for unit in [Some(255), None] {
        let settings = unit
            .map(|value| vec![crate::test_support::test_dump::units_record(archive, value)])
            .unwrap_or_default();
        let table_specs = [
            (0x1000_0023, 0x2000_8078),
            (0x1000_0020, 0x2000_8075),
            (0x1000_0012, 0x2000_8060),
            (0x1000_0022, 0x2000_8077),
        ];
        let records = table_specs
            .iter()
            .map(|(_, typecode)| {
                crate::test_support::test_dump::crc_chunk(archive, *typecode, &[0xde, 0xad])
            })
            .collect::<Vec<_>>();
        let bytes = crate::test_support::test_dump::minimal_document(
            "80",
            &[
                crate::test_support::test_dump::table(archive, 0x1000_0014, &[]),
                crate::test_support::test_dump::table(archive, 0x1000_0015, &settings),
                crate::test_support::test_dump::table(
                    archive,
                    table_specs[0].0,
                    std::slice::from_ref(&records[0]),
                ),
                crate::test_support::test_dump::table(
                    archive,
                    table_specs[1].0,
                    std::slice::from_ref(&records[1]),
                ),
                crate::test_support::test_dump::table(
                    archive,
                    table_specs[2].0,
                    std::slice::from_ref(&records[2]),
                ),
                crate::test_support::test_dump::table(
                    archive,
                    table_specs[3].0,
                    std::slice::from_ref(&records[3]),
                ),
                crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
            ],
        );
        let result = decode(bytes);
        let namespace = result.ir().native.namespace_any("rhino").unwrap();
        for arena in ["lights", "linetypes", "hatch_patterns", "dimension_styles"] {
            assert!(
                namespace.arenas()[arena].is_empty(),
                "unit={unit:?} arena={arena}"
            );
        }
        for record in &records {
            assert!(
                result
                    .source_fidelity()
                    .retained_records()
                    .values()
                    .any(|retained| retained.data() == Some(record.as_slice())),
                "unit={unit:?} presentation source was not retained"
            );
        }
        assert!(result.report().losses.iter().any(|loss| {
            loss.code == cadmpeg_ir::unknown::part::record_undecoded_kind()
                && loss.message.contains("no physical millimetre binding")
        }));
        assert_valid(&result);
    }
}

#[test]
fn document_declares_only_a_representable_length_unit() {
    use cadmpeg_ir::design::units::UnitSymbol;
    for (code, expected) in [
        (Some(8), Some(UnitSymbol::In)),
        (Some(2), Some(UnitSymbol::Mm)),
        (Some(0), None),
        (Some(255), None),
        (None, None),
    ] {
        let (bytes, _) = unit_binding_document(code);
        let result = decode(bytes);
        let units = result
            .ir()
            .model
            .product_definitions
            .iter()
            .find_map(|definition| definition.units.as_ref());
        assert_eq!(units.map(|units| units.length), expected);
        assert!(units.is_none_or(|units| units.angle.is_none()));
    }
}
