// SPDX-License-Identifier: Apache-2.0

use super::{assert_valid, decode};
use crate::test_support::{build_prt, push_generated_plane_row, unix_compress_literals};
use cadmpeg_core::serde_erase::json;

#[test]
fn binary_units_cgs_lengths_scale_exactly_once() {
    for (selector, expected, unit, scale) in [
        (51_u8, [1.0, 2.0, 4.0], "mmNs", None),
        (50_u8, [10.0, 20.0, 40.0], "CGS", Some("10")),
    ] {
        let mut visible = b"srf_array\0\xf8\x01".to_vec();
        push_generated_plane_row(
            &mut visible,
            7,
            false,
            [1.0, 0.0, 0.0],
            [0.0, 1.0, 0.0],
            [1.0, 2.0, 4.0],
        );
        let mut basic = b"_principal_sys_units_id\0".to_vec();
        basic.push(selector);
        let decoded = decode(build_prt(
            "unit-control",
            &[("BasicData", basic), ("VisibGeom", visible)],
        ));
        assert_valid(&decoded);
        let units = decoded
            .ir()
            .model
            .product_definitions
            .iter()
            .find_map(|d| d.units.as_ref())
            .expect("root units");
        assert_eq!(
            units.length,
            if selector == 50 {
                cadmpeg_ir::design::units::UnitSymbol::Cm
            } else {
                cadmpeg_ir::design::units::UnitSymbol::Mm
            }
        );
        assert_eq!(units.angle, None);
        let value = json::to_value(decoded.ir()).expect("CADIR serializes");
        let surface = value["geometry"]["surfaces"]
            .as_array()
            .expect("surfaces")
            .iter()
            .find(|row| row["id"] == "creo:visibgeom:surface#7")
            .expect("plane");
        assert_eq!(surface["geometry"]["value"]["kind"], "plane");
        assert_eq!(
            surface["geometry"]["value"]["origin"],
            cadmpeg_core::json!({"x":expected[0], "y":expected[1], "z":expected[2]})
        );
        assert_eq!(
            surface["geometry"]["value"]["normal"],
            cadmpeg_core::json!({"x":0.0,"y":0.0,"z":1.0})
        );
        assert_eq!(
            surface["geometry"]["value"]["u_axis"],
            cadmpeg_core::json!({"x":1.0,"y":0.0,"z":0.0})
        );
        let attributes = &decoded.ir().source.as_ref().expect("Source").attributes;
        assert_eq!(
            attributes.get("principal_unit").map(String::as_str),
            Some(unit)
        );
        assert_eq!(
            attributes.get("source_length_scale_mm").map(String::as_str),
            scale
        );
    }
}

#[test]
fn unread_length_unit_reports_geometry_assumption() {
    let mut visible = b"srf_array\0\xf8\x01".to_vec();
    push_generated_plane_row(
        &mut visible,
        7,
        false,
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 2.0, 4.0],
    );
    let decoded = decode(build_prt("unit-control", &[("VisibGeom", visible)]));
    assert!(!decoded.ir().geometry.surfaces.is_empty());
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::CreoLossCode::GeometryLengthUnitAssumed.kind()));
}

/// Container with the TOC layout of [`build_toc_section_prt`] for several
/// sections, so a compressed unit section sits beside an uncompressed
/// `VisibGeom` section.
fn build_toc_sections_prt(sections: &[(&str, &[u8], usize)]) -> Vec<u8> {
    let mut data = b"#UGC:2 P test\n#-END_OF_UGC_HEADER\n".to_vec();
    data.extend_from_slice(
        format!("{:<80}\n", format!("#UGC_TOC 2 {} 81 17", sections.len())).as_bytes(),
    );
    let mut offset = (1 + sections.len()) * 81;
    let mut bodies = Vec::new();
    for (name, payload, expanded_length) in sections {
        let section_header = format!("#{name}\n");
        let section_length = section_header.len() + payload.len();
        data.extend_from_slice(
            format!(
                "{:<80}\n",
                format!("{name} {offset:x} {section_length:x} {expanded_length:x}")
            )
            .as_bytes(),
        );
        bodies.extend_from_slice(section_header.as_bytes());
        bodies.extend_from_slice(payload);
        offset += section_length;
    }
    data.extend(bodies);
    data
}

/// A ten-scalar unit-system heap whose first scale is metres per unit and whose
/// `string_xar` table names the length unit after `Offset`.
fn unit_section(metres_per_unit: f64, name: &str) -> Vec<u8> {
    const TYPES: &[u8] = b"\xe0\x04type_har\0\xf8";
    const TABLE: &[u8] = b"\xe0\x02double_xar\0\xf8";
    const STRINGS: &[u8] = b"\xe0\x03string_xar\0";
    let mut body = if metres_per_unit == 0.001 {
        vec![0x07]
    } else {
        let mut raw = vec![0x28];
        raw.extend_from_slice(&metres_per_unit.to_be_bytes()[1..]);
        raw
    };
    body.extend_from_slice(&[
        0x18, 0x0f, 0x18, 0x2f, 0x8f, 0x40, 0x18, 0x0f, 0x2d, 0x71, 0x12, 0x66, 0x66, 0x66, 0x66,
        0x66, 0x0f, 0x18,
    ]);
    let mut unit = Vec::new();
    unit.extend_from_slice(TYPES);
    unit.push(10);
    unit.extend(std::iter::repeat_n(b'H', 10));
    unit.extend_from_slice(TABLE);
    unit.push(10);
    unit.extend_from_slice(&body);
    unit.extend_from_slice(STRINGS);
    unit.extend_from_slice(&[0xf8, 4]);
    for word in ["Name", "Offset", name, "Expression"] {
        unit.extend_from_slice(word.as_bytes());
        unit.push(0);
    }
    unit
}

#[test]
fn conflicting_unit_name_and_heap_scale_keep_the_scale_and_report_both() {
    let unit = unit_section(0.001, "in");
    let compressed = unix_compress_literals(&unit);
    let mut visible = b"srf_array\0\xf8\x01".to_vec();
    push_generated_plane_row(
        &mut visible,
        7,
        false,
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 2.0, 4.0],
    );
    let data = build_toc_sections_prt(&[
        ("VisibGeom", &visible, visible.len()),
        ("UnitSystemDef_L03", &compressed, unit.len()),
    ]);
    let decoded = decode(data);
    assert_valid(&decoded);
    let units = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find_map(|d| d.units.as_ref())
        .expect("root units");
    assert_eq!(units.length, cadmpeg_ir::design::units::UnitSymbol::Mm);
    let value = json::to_value(decoded.ir()).expect("CADIR serializes");
    let surface = value["geometry"]["surfaces"]
        .as_array()
        .expect("surfaces")
        .iter()
        .find(|row| row["id"] == "creo:visibgeom:surface#7")
        .expect("plane");
    assert_eq!(
        surface["geometry"]["value"]["origin"],
        cadmpeg_core::json!({"x":1.0, "y":2.0, "z":4.0})
    );
    let losses: Vec<_> = decoded
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::loss::CreoLossCode::GeometryLengthUnitAssumed.kind())
        .collect();
    assert_eq!(losses.len(), 1);
    let message = &losses[0].message;
    assert!(message.contains("`in`"), "{message}");
    assert!(message.contains("25.4"), "{message}");
    assert!(message.contains("0.001"), "{message}");
}

#[test]
fn supported_selector_ignores_a_disagreeing_unit_heap() {
    let unit = unit_section(0.0625, "mm");
    let compressed = unix_compress_literals(&unit);
    let mut visible = b"srf_array\0\xf8\x01".to_vec();
    push_generated_plane_row(
        &mut visible,
        7,
        false,
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 2.0, 4.0],
    );
    let basic = b"_principal_sys_units_id\0\x36".to_vec();
    let data = build_toc_sections_prt(&[
        ("BasicData", &basic, basic.len()),
        ("VisibGeom", &visible, visible.len()),
        ("UnitSystemDef_L03", &compressed, unit.len()),
    ]);
    let decoded = decode(data);
    assert_valid(&decoded);
    let units = decoded
        .ir()
        .model
        .product_definitions
        .iter()
        .find_map(|d| d.units.as_ref())
        .expect("root units");
    assert_eq!(units.length, cadmpeg_ir::design::units::UnitSymbol::In);
    let value = json::to_value(decoded.ir()).expect("CADIR serializes");
    let surface = value["geometry"]["surfaces"]
        .as_array()
        .expect("surfaces")
        .iter()
        .find(|row| row["id"] == "creo:visibgeom:surface#7")
        .expect("plane");
    assert_eq!(
        surface["geometry"]["value"]["origin"],
        cadmpeg_core::json!({"x":25.4, "y":50.8, "z":101.6})
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .all(|loss| loss.code != crate::loss::CreoLossCode::GeometryLengthUnitAssumed.kind()));
}
