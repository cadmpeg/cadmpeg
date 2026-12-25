// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::serde_erase::json;
use cadmpeg_test_support::EditableDecodeResult;

use crate::chunks::ArchiveVersion;
use crate::loss::RhinoLossCode;
use crate::presentation::install;
use crate::presentation::parse_hatch_pattern;
use crate::presentation::parse_linetype;
use crate::presentation::tests::anonymous;
use crate::presentation::tests::anonymous_body;
use crate::presentation::PatternTransferError;
use crate::presentation::ANONYMOUS;
use crate::presentation::HATCH_PATTERN;
use crate::presentation::HATCH_PATTERN_TABLE;
use crate::presentation::LINETYPE;
use crate::presentation::LINETYPE_TABLE;
use crate::presentation::MODEL_ATTRIBUTES;
use crate::settings::StandardUnit;
use crate::settings::UnitBinding;
use crate::test_support::test_dump::utf16_bytes;
use cadmpeg_ir::document::CadIr;

fn with_test_context<R>(
    bytes: &[u8],
    f: impl FnOnce(&cadmpeg_core::decode::DecodeContext<'_>) -> R,
) -> R {
    cadmpeg_core::decode::test_support::with_decode_context(
        bytes,
        &cadmpeg_core::decode::DecodePolicy::service(),
        f,
    )
}

fn modern_linetype_record(archive: ArchiveVersion, always_model_distance: bool) -> Vec<u8> {
    let anonymous = modern_linetype(archive, always_model_distance);
    let class =
        crate::test_support::test_dump::class_wrapper(archive, LINETYPE.to_wire(), &anonymous);
    crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x2000_8078,
        &class,
        std::slice::from_ref(&(0..class.len())),
    )
}

fn modern_hatch_pattern_record(
    archive: ArchiveVersion,
    pattern_unit_system: u8,
    always_model_distances: bool,
) -> Vec<u8> {
    let mut line = 0.5_f64.to_le_bytes().to_vec();
    for value in [1.0_f64, 2.0, 3.0, 4.0] {
        line.extend(value.to_le_bytes());
    }
    line.extend(2_i32.to_le_bytes());
    line.extend(5.0_f64.to_le_bytes());
    line.extend((-2.0_f64).to_le_bytes());
    let mut line_list = 1_i32.to_le_bytes().to_vec();
    line_list.extend(anonymous(0, &line));

    let mut component = 1_i32.to_le_bytes().to_vec();
    component.extend(0_i32.to_le_bytes());
    component.push(0);
    component.push(1);
    component.extend([0x22; 16]);
    component.push(0);
    component.push(1);
    component.extend(5_i32.to_le_bytes());
    component.push(1);
    component.extend(utf16_bytes("modern hatch"));
    component.extend(crc32fast::hash(&component).to_le_bytes());
    let mut component_chunk = MODEL_ATTRIBUTES.to_le_bytes().to_vec();
    component_chunk
        .extend((i64::try_from(component.len()).expect("fixture value fits i64")).to_le_bytes());
    component_chunk.extend(component);

    let mut body = component_chunk;
    body.extend(1_i32.to_le_bytes());
    body.extend(utf16_bytes("modern description"));
    body.extend(anonymous_body(&line_list));
    body.push(pattern_unit_system);
    body.push(u8::from(always_model_distances));
    let anonymous = anonymous(0, &body);
    let class =
        crate::test_support::test_dump::class_wrapper(archive, HATCH_PATTERN.to_wire(), &anonymous);
    crate::test_support::test_dump::crc_chunk_excluding(
        archive,
        0x2000_8077,
        &class,
        std::slice::from_ref(&(0..class.len())),
    )
}

fn modern_linetype(archive: ArchiveVersion, always_model_distance: bool) -> Vec<u8> {
    let mut component = 1_i32.to_le_bytes().to_vec();
    component.extend(0_i32.to_le_bytes());
    component.push(0);
    component.push(1);
    component.extend([0x33; 16]);
    component.push(0);
    component.push(1);
    component.extend(9_i32.to_le_bytes());
    component.push(1);
    component.extend(utf16_bytes("modern dash"));
    component.extend(crc32fast::hash(&component).to_le_bytes());
    let mut attributes = MODEL_ATTRIBUTES.to_le_bytes().to_vec();
    attributes
        .extend((i64::try_from(component.len()).expect("fixture value fits i64")).to_le_bytes());
    attributes.extend(component);

    let mut body = attributes;
    body.extend(2_i32.to_le_bytes());
    body.extend(2.5_f64.to_le_bytes());
    body.extend(0_u32.to_le_bytes());
    body.extend(1.25_f64.to_le_bytes());
    body.extend(1_u32.to_le_bytes());
    body.extend([1, 1, 2, 2]);
    body.push(3);
    body.extend(2.75_f64.to_le_bytes());
    body.extend([4, 2]);
    body.push(5);
    body.extend(3_i32.to_le_bytes());
    for value in [[0.0_f64, 0.5], [0.35_f64, 1.25], [1.0_f64, 2.5]] {
        body.extend(value[0].to_le_bytes());
        body.extend(value[1].to_le_bytes());
    }
    if always_model_distance {
        body.extend([6, 1]);
    }
    body.push(0);

    let mut payload = 2_i32.to_le_bytes().to_vec();
    payload.extend(3_i32.to_le_bytes());
    payload.extend(body);
    crate::test_support::test_dump::crc_chunk(archive, ANONYMOUS, &payload)
}

#[test]
fn modern_linetype_scales_only_model_distance_segments() {
    let model_distance_bytes = modern_linetype(ArchiveVersion::V8, true);
    let model_distance = with_test_context(&model_distance_bytes, |ctx| {
        parse_linetype(
            ctx,
            &model_distance_bytes,
            0..model_distance_bytes.len(),
            ArchiveVersion::V8,
            UnitBinding::Millimeters(StandardUnit::Inches.into()),
            0,
        )
    })
    .expect("model-distance linetype");
    assert_eq!(model_distance.name, "modern dash");
    assert_eq!(model_distance.archive_index, Some(9));
    assert_eq!(
        model_distance.segments[0].length_millimeters,
        crate::test_support::finite(63.5)
    );
    assert_eq!(model_distance.segments[0].segment_type, 0);
    assert_eq!(
        model_distance.segments[1].length_millimeters,
        crate::test_support::finite(31.75)
    );
    assert_eq!(model_distance.segments[1].segment_type, 1);
    assert_eq!(model_distance.line_cap, 1);
    assert_eq!(model_distance.line_join, 2);
    assert_eq!(model_distance.width, crate::test_support::finite(2.75));
    assert_eq!(model_distance.width_units, 2);
    assert_eq!(
        model_distance.taper_points,
        vec![[0.0, 0.5], [0.35, 1.25], [1.0, 2.5]]
            .into_iter()
            .map(crate::test_support::finite_array)
            .collect::<Vec<_>>()
    );
    assert!(model_distance.always_model_distance);

    let unbound_model_distance = with_test_context(&model_distance_bytes, |ctx| {
        parse_linetype(
            ctx,
            &model_distance_bytes,
            0..model_distance_bytes.len(),
            ArchiveVersion::V8,
            UnitBinding::Unavailable,
            0,
        )
    });
    assert!(matches!(
        unbound_model_distance,
        Err(PatternTransferError::UnavailableDocumentUnits)
    ));

    let print_distance_bytes = modern_linetype(ArchiveVersion::V8, false);
    let print_distance = with_test_context(&print_distance_bytes, |ctx| {
        parse_linetype(
            ctx,
            &print_distance_bytes,
            0..print_distance_bytes.len(),
            ArchiveVersion::V8,
            UnitBinding::Millimeters(StandardUnit::Inches.into()),
            0,
        )
    })
    .expect("print-distance linetype");
    assert_eq!(
        print_distance.segments[0].length_millimeters,
        crate::test_support::finite(2.5)
    );
    assert_eq!(
        print_distance.segments[1].length_millimeters,
        crate::test_support::finite(1.25)
    );
    assert!(!print_distance.always_model_distance);
    assert_eq!(print_distance.taper_points, model_distance.taper_points);
}

/// Installs a document that stores `unit` and holds `record` in the table
/// `typecode`. The `arena` takes a `typed` record. The install gives up any other
/// record for its missing unit binding and keeps the source.
#[track_caller]
fn assert_install_follows_unit_binding(
    unit: Option<i32>,
    typecode: u32,
    record: &[u8],
    arena: &str,
    typed: bool,
) {
    let archive = ArchiveVersion::V8;
    let unit_records = unit
        .map(|value| vec![crate::test_support::test_dump::units_record(archive, value)])
        .unwrap_or_default();
    let bytes = crate::test_support::test_dump::minimal_document(
        "80",
        &[
            crate::test_support::test_dump::table(archive, 0x1000_0014, &[]),
            crate::test_support::test_dump::table(archive, 0x1000_0015, &unit_records),
            crate::test_support::test_dump::table(archive, typecode, &[record.to_vec()]),
            crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
        ],
    );
    let scan = crate::container::scan_owned(bytes.clone()).expect("complete pattern document");
    let mut ir = CadIr::empty();
    let installed = install(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
        &scan,
        &mut ir,
    )
    .expect("pattern install");
    let records = &ir.native.namespace_any("rhino").unwrap().arenas()[arena];
    assert_eq!(records.len(), usize::from(typed), "unit={unit:?}");
    assert_eq!(
        installed.opaque_records.len(),
        usize::from(!typed),
        "unit={unit:?}"
    );
    if !typed {
        assert!(installed
            .opaque_records
            .iter()
            .any(|source| { bytes[source.record.range.clone()] == *record }));
        let [part] = installed.given_up.as_slice() else {
            panic!("one given-up record: {:?}", installed.given_up);
        };
        let loss = part.loss();
        assert_eq!(
            loss.code,
            cadmpeg_ir::unknown::part::record_undecoded_kind()
        );
        assert!(loss.message.contains("no physical millimetre binding"));
        assert!(installed
            .losses
            .iter()
            .all(|loss| loss.code != RhinoLossCode::PresentationRecordDropped.kind()));
    }
}

#[test]
fn linetype_install_retains_model_distances_without_physical_units() {
    for (unit, always_model_distance, typed) in [
        (Some(2), true, true),
        (Some(0), true, false),
        (Some(255), true, false),
        (None, true, false),
        (Some(0), false, true),
        (None, false, true),
    ] {
        assert_install_follows_unit_binding(
            unit,
            LINETYPE_TABLE,
            &modern_linetype_record(ArchiveVersion::V8, always_model_distance),
            "linetypes",
            typed,
        );
    }
}

#[test]
fn modern_hatch_pattern_uses_its_explicit_unit_binding() {
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    for (document_unit, pattern_unit, always_model_distances, typed, expected_base) in [
        (Some(2), 8, true, true, Some([25.4, 50.8])),
        (None, 8, true, true, Some([25.4, 50.8])),
        (Some(0), 0, true, false, None),
        (None, 255, true, false, None),
        (None, 8, false, true, Some([25.4, 50.8])),
        (Some(3), 8, false, true, Some([25.4, 50.8])),
        (Some(3), 0, false, true, Some([10.0, 20.0])),
        (None, 0, false, false, None),
        (Some(2), 255, true, false, None),
        (Some(2), 255, false, false, None),
        (Some(2), 11, true, false, None),
        (Some(2), 11, false, false, None),
        (Some(2), 26, true, false, None),
    ] {
        let archive = ArchiveVersion::V9;
        let record = modern_hatch_pattern_record(archive, pattern_unit, always_model_distances);
        let unit_records = document_unit
            .map(|value| vec![crate::test_support::test_dump::units_record(archive, value)])
            .unwrap_or_default();
        let bytes = crate::test_support::test_dump::minimal_document(
            "90",
            &[
                crate::test_support::test_dump::table(archive, 0x1000_0014, &[]),
                crate::test_support::test_dump::table(archive, 0x1000_0015, &unit_records),
                crate::test_support::test_dump::table(
                    archive,
                    HATCH_PATTERN_TABLE,
                    std::slice::from_ref(&record),
                ),
                crate::test_support::test_dump::table(archive, 0x1000_0013, &[]),
            ],
        );
        let scan = crate::container::scan_owned(bytes.clone()).expect("complete hatch document");
        let mut ir = CadIr::empty();
        let installed = install(
            &cadmpeg_core::decode::test_support::service_decode_context(),
            cadmpeg_ir::codec::Codec::native_token(&crate::RhinoCodec),
            &scan,
            &mut ir,
        )
        .expect("hatch install");
        let hatch_patterns = &ir.native.namespace_any("rhino").unwrap().arenas()["hatch_patterns"];
        assert_eq!(
            hatch_patterns.len(),
            usize::from(typed),
            "document={document_unit:?} pattern={pattern_unit} always={always_model_distances} losses={:?}",
            installed.losses
        );
        assert_eq!(
            installed.opaque_records.len(),
            usize::from(!typed),
            "document={document_unit:?} pattern={pattern_unit} always={always_model_distances} losses={:?}",
            installed.losses
        );
        match expected_base {
            Some(expected) => {
                let value = json::to_value(&hatch_patterns[0]).expect("hatch JSON");
                assert_eq!(
                    value["lines"][0]["base_millimeters"],
                    cadmpeg_core::json!(expected)
                );
            }
            None => assert!(hatch_patterns.is_empty()),
        }
        let bytes_for_pinned = bytes.clone();
        let decoded = EditableDecodeResult::from(
            crate::RhinoCodec
                .decode(&mut std::io::Cursor::new(bytes), &DecodeOptions::default())
                .expect("complete hatch decode"),
        );
        let admitted: CadIr =
            json::from_slice(&json::to_vec(decoded.ir()).expect("complete hatch CADIR"))
                .expect("complete hatch CADIR admission");
        let records = &admitted.native.namespace_any("rhino").unwrap().arenas()["hatch_patterns"];
        assert_eq!(records.len(), usize::from(typed));
        if let Some(expected) = expected_base {
            let value = json::to_value(&records[0]).expect("admitted hatch JSON");
            assert_eq!(
                value["lines"][0]["base_millimeters"],
                cadmpeg_core::json!(expected)
            );
        } else {
            assert!(decoded
                .source_fidelity()
                .retained_records()
                .values()
                .any(|source| { source.data() == Some(record.as_slice()) }));
            let reason = if matches!(pattern_unit, 11 | 26 | 255) {
                format!("hatch pattern unit code {pattern_unit}")
            } else {
                "no physical millimetre binding".to_owned()
            };
            let offset = format!(
                "offset {}",
                scan.tables
                    .iter()
                    .find(|table| table.typecode == HATCH_PATTERN_TABLE)
                    .unwrap()
                    .records[0]
                    .range
                    .start
            );
            let charges = decoded
                .report()
                .losses
                .iter()
                .filter(|loss| loss.message.contains(&offset))
                .collect::<Vec<_>>();
            let [loss] = charges.as_slice() else {
                panic!("one loss of the hatch pattern record: {charges:?}");
            };
            assert_eq!(
                loss.code,
                cadmpeg_ir::unknown::part::record_undecoded_kind()
            );
            assert!(loss.message.contains(&reason));
            let mut pinned = DecodeOptions::default();
            pinned.strictness.pinned = true;
            crate::RhinoCodec
                .decode(&mut std::io::Cursor::new(bytes_for_pinned.clone()), &pinned)
                .expect("a pinned decode accepts an undecoded hatch pattern record");
        }
    }
}

#[test]
fn solid_hatch_pattern_needs_no_length_binding() {
    let mut bytes = vec![0x12];
    bytes.extend(3_i32.to_le_bytes());
    bytes.extend(0_i32.to_le_bytes());
    bytes.extend(utf16_bytes("solid"));
    bytes.extend(utf16_bytes("solid fill"));
    bytes.extend([0x77; 16]);
    for binding in [UnitBinding::Native, UnitBinding::Unavailable] {
        let pattern = with_test_context(&bytes, |ctx| {
            parse_hatch_pattern(ctx, &bytes, 0..bytes.len(), ArchiveVersion::V5, binding, 23)
        })
        .expect("solid hatch has no dimensional payload");
        assert!(pattern.lines.is_empty());
        assert_eq!(pattern.fill_type, 0);
        let mut ir = CadIr::empty();
        ir.native
            .namespace_any_mut(cadmpeg_ir::codec_id!("rhino"))
            .set_arena(
                &cadmpeg_core::decode::test_support::service_decode_context(),
                "hatch_patterns",
                &[pattern],
            )
            .unwrap();
        let admitted: CadIr = json::from_slice(&json::to_vec(&ir).unwrap()).unwrap();
        assert_eq!(
            admitted.native.namespace_any("rhino").unwrap().arenas()["hatch_patterns"].len(),
            1
        );
    }
}
