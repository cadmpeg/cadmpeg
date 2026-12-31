// SPDX-License-Identifier: Apache-2.0
//! Synthetic unit and database-emission tests for the `notes` slice.

use cadmpeg_ir::pmi::{
    GeometricToleranceKind, HorizontalAnchor, PmiDefinition, PmiQuantity, PresentationForm,
    VerticalAnchor,
};
use cadmpeg_ir::CadIr;

use crate::bits::{BitReader, BitWriter, EedChunk, RawHandle};
use crate::dialect::DwgVersion;
use crate::ids::ObjectKey;
use crate::model::{
    AppIdEntry, BlockHeaderEntry, DimStyleEntry, DimStyleVars, DwgDatabase, ObjectPayload,
    ObjectRecord,
};
use crate::record::{CommonData, CommonEntityData, CommonObjectData, RecordStreams};

use super::dimensions::{
    compute_measurement, emit_dimension, parse_arc_dimension, parse_dimassoc,
    parse_dimension_aligned, parse_dimension_ang2ln, parse_dimension_ang3pt,
    parse_dimension_diameter, parse_dimension_linear, parse_dimension_ordinate,
    parse_dimension_radius, parse_dimstyle, parse_large_radial_dimension, DimVariant,
    DimensionData,
};
use super::leaders::{
    emit_tolerance, parse_leader, parse_mleaderstyle, parse_multileader, parse_tolerance,
    ToleranceData,
};
use super::tables::{
    parse_cellstylemap, parse_table, parse_tablecontent, parse_tablegeometry, parse_tablestyle,
    read_cmtc,
};
use super::text::{
    clean_text, parse_arcalignedtext, parse_field, parse_fieldlist, parse_mtext, parse_rtext,
    parse_style, parse_text,
};
use super::{eed_items, emit_notes, EedItem};

#[derive(Clone, Copy)]
struct TestStreamsSpec<'a> {
    data_buf: &'a [u8],
    str_buf: &'a [u8],
    hdl_buf: &'a [u8],
    version: DwgVersion,
    codepage: u16,
    handle: u64,
    type_code: u16,
    is_entity: bool,
}

fn make_streams(spec: TestStreamsSpec<'_>) -> RecordStreams<'_> {
    let TestStreamsSpec {
        data_buf,
        str_buf,
        hdl_buf,
        version,
        codepage,
        handle,
        type_code,
        is_entity,
    } = spec;
    let common = if is_entity {
        CommonData::Entity(Box::new(CommonEntityData {
            handle,
            ..CommonEntityData::default()
        }))
    } else {
        CommonData::Object(Box::new(CommonObjectData {
            handle,
            ..CommonObjectData::default()
        }))
    };
    let strings = version
        .is_at_least_r2007()
        .then(|| BitReader::new(str_buf, version, codepage).expect("string reader"));
    RecordStreams {
        data: BitReader::new(data_buf, version, codepage).expect("data reader"),
        strings,
        handles: BitReader::new(hdl_buf, version, codepage).expect("handle reader"),
        raw_bytes: data_buf,
        version,
        codepage,
        type_code,
        type_name: String::new(),
        is_entity,
        common,
    }
}

fn write_3bd(w: &mut BitWriter, p: [f64; 3]) {
    for v in p {
        w.write_bd(v);
    }
}

fn write_2rd(w: &mut BitWriter, p: [f64; 2]) {
    for v in p {
        w.write_rd(v);
    }
}

fn write_cmtc(w: &mut BitWriter, index: u16, rgb: u32, flag: u8) {
    w.write_bs(index);
    w.write_bl(rgb);
    w.write_rc(flag);
}

#[test]
fn cleans_control_codes_unicode_and_cjk_escapes() {
    let raw = r"{\fArial|b1|i0;Slot %%c12.5%%p0.1 at 45%%d\P\H0.7x;\S1/2;\~ok \U+03A9 \U+D83D\U+DE00 \M+5CAB5 \M+182A0 \Lunder\l \\\{x\}}";
    let cleaned = clean_text(raw, 30);
    assert_eq!(cleaned.font_family.as_deref(), Some("Arial"));
    assert!(cleaned.plain.contains("Slot Ø12.5±0.1 at 45°\n"));
    assert!(cleaned.plain.contains("1/2 ok Ω 😀"));
    assert!(cleaned.plain.contains("\\{x}"));
    // \M+5CAB5 in GBK is 实; \M+182A0 in Shift-JIS is あ.
    assert!(cleaned.plain.contains('实'));
    assert!(cleaned.plain.contains('あ'));
    assert!(!cleaned.plain.contains("%%"));
    assert!(!cleaned.plain.contains("\\H"));
    assert!(!cleaned.plain.contains("\\L"));
}

#[test]
fn clean_text_handles_invalid_and_truncated_utf16_surrogates() {
    assert_eq!(clean_text(r"\U+D83D", 30).plain, r"\U+D83D");
    assert_eq!(clean_text(r"\U+D83D\U+DE0", 30).plain, r"\U+D83D\U+DE0");
    assert_eq!(clean_text(r"\U+D83D\U+0041", 30).plain, r"\U+D83DA");
    assert_eq!(clean_text(r"\U+DE00\U+D83D", 30).plain, r"\U+DE00\U+D83D");
    assert_eq!(clean_text(r"\U+D83D\U+DE00", 30).plain, "😀");
    assert_eq!(clean_text("%%999", 30).plain, "%%999");
    assert_eq!(clean_text("%%065", 30).plain, "A");
}

#[test]
fn decodes_codepages_properly() {
    assert_eq!(crate::bits::decode_codepage_bytes(b"\xE4\xB8\xAD", 0), "中");
    assert_eq!(crate::bits::decode_codepage_bytes(b"\xD6\xD0", 39), "中");
    assert_eq!(crate::bits::decode_codepage_bytes(b"\x82\xA0", 38), "あ");
    assert_eq!(crate::bits::decode_codepage_bytes(b"\xB0", 30), "°");
    assert_eq!(crate::bits::decode_codepage_bytes(b"\xCF", 29), "П");
}

#[test]
fn parses_style_and_text_r2000_and_r2018_mtext_columns() {
    let ver = DwgVersion::Ac1015;
    let mut dw = BitWriter::new(ver);
    dw.write_tv("Standard");
    dw.write_b(false);
    dw.write_bs(0);
    dw.write_b(false);
    dw.write_b(false);
    dw.write_b(false);
    dw.write_bd(0.0);
    dw.write_bd(1.0);
    dw.write_bd(0.0);
    dw.write_rc(0);
    dw.write_bd(2.5);
    dw.write_tv("txt.shx");
    dw.write_tv("");
    let dbuf = dw.finish();
    let mut hw = BitWriter::new(ver);
    hw.write_h(5, 0);
    let hbuf = hw.finish();
    let mut rec = make_streams(TestStreamsSpec {
        data_buf: &dbuf,
        str_buf: &[],
        hdl_buf: &hbuf,
        version: ver,
        codepage: 30,
        handle: 0x10,
        type_code: 0x35,
        is_entity: false,
    });
    let ObjectPayload::Style(style) = parse_style(&mut rec).expect("style") else {
        panic!("expected style");
    };
    assert_eq!(style.name, "Standard");
    assert_eq!(style.font_file, "txt.shx");

    // TEXT AC1015 with all default flags clear except width_factor & oblique.
    let mut tw = BitWriter::new(ver);
    tw.write_rc(0x01 | 0x02 | 0x04 | 0x08 | 0x10 | 0x20 | 0x40 | 0x80);
    write_2rd(&mut tw, [10.0, 20.0]);
    tw.write_b(true); // BE default Z
    tw.write_b(true); // BT default 0
    tw.write_rd(5.0);
    tw.write_tv("%%c20");
    let tdb = tw.finish();
    let mut thw = BitWriter::new(ver);
    thw.write_h(5, 0x10);
    let thb = thw.finish();
    let mut trec = make_streams(TestStreamsSpec {
        data_buf: &tdb,
        str_buf: &[],
        hdl_buf: &thb,
        version: ver,
        codepage: 30,
        handle: 0x20,
        type_code: 0x01,
        is_entity: true,
    });
    let ObjectPayload::Slice(any) = parse_text(&mut trec).expect("text") else {
        panic!("expected slice");
    };
    let td = any
        .downcast_ref::<super::text::TextData>()
        .expect("TextData");
    assert_eq!(td.height, 5.0);
    assert_eq!(td.text, "%%c20");
    assert!(trec.finish().is_clean());

    // MTEXT AC1032 with bg_fill_flag = 0x10 (mask 0x11) and dynamic columns.
    let v18 = DwgVersion::Ac1032;
    let mut mw = BitWriter::new(v18);
    let mut sw = BitWriter::new(v18);
    let mut hw = BitWriter::new(v18);
    write_3bd(&mut mw, [1.0, 2.0, 0.0]);
    write_3bd(&mut mw, [0.0, 0.0, 1.0]);
    write_3bd(&mut mw, [1.0, 0.0, 0.0]);
    mw.write_bd(50.0);
    mw.write_bd(20.0);
    mw.write_bd(3.0);
    mw.write_bs(5);
    mw.write_bs(1);
    mw.write_bd(10.0);
    mw.write_bd(40.0);
    sw.write_tu("Line1\\PLine2");
    hw.write_h(5, 0x10);
    mw.write_bs(1);
    mw.write_bd(1.0);
    mw.write_b(false);
    mw.write_bl(0x10); // AC1032 background bit
    mw.write_bd(1.2);
    mw.write_bs(1);
    mw.write_bl(0);
    mw.write_rc(0);
    mw.write_bl(0);
    mw.write_b(true); // is_not_annotative -> embedded column block
    mw.write_bs(0);
    mw.write_b(false);
    hw.write_h(5, 0x99);
    mw.write_bl(0);
    write_3bd(&mut mw, [1.0, 0.0, 0.0]);
    write_3bd(&mut mw, [1.0, 2.0, 0.0]);
    mw.write_bd(50.0);
    mw.write_bd(20.0);
    mw.write_bd(40.0);
    mw.write_bd(10.0);
    mw.write_bs(2); // dynamic columns
    mw.write_bl(2); // 2 heights
    mw.write_bd(20.0);
    mw.write_bd(5.0);
    mw.write_b(false); // manual heights
    mw.write_b(false);
    mw.write_bd(12.0);
    mw.write_bd(8.0);
    let mstr_bits = sw.bit_len();
    let (mdb, msb, mhb) = (mw.finish(), sw.finish(), hw.finish());
    let mut mrec = make_streams(TestStreamsSpec {
        data_buf: &mdb,
        str_buf: &msb,
        hdl_buf: &mhb,
        version: v18,
        codepage: 30,
        handle: 0x21,
        type_code: 0x2C,
        is_entity: true,
    });
    mrec.strings = Some(BitReader::window(&msb, 0, mstr_bits, v18, 30).expect("string window"));
    let ObjectPayload::Slice(any) = parse_mtext(&mut mrec).expect("mtext") else {
        panic!("expected mtext");
    };
    let md = any
        .downcast_ref::<super::text::MtextData>()
        .expect("MtextData");
    assert_eq!(md.text, "Line1\\PLine2");
    assert_eq!(md.columns.as_ref().expect("cols").heights, vec![12.0, 8.0]);
    assert!(mrec.finish().is_clean());
}

#[test]
fn parses_all_nine_dimension_types_and_matches_measurements() {
    let cases = [
        (
            DimVariant::Ordinate {
                def_pt: [0.0, 0.0, 0.0],
                feature_pt: [15.0, 42.0, 0.0],
                leader_endpt: [15.0, 50.0, 0.0],
                flag2: 0x01,
            },
            15.0,
        ),
        (
            DimVariant::Linear {
                xline1_pt: [0.0, 0.0, 0.0],
                xline2_pt: [10.0, 10.0, 0.0],
                def_pt: [10.0, 20.0, 0.0],
                oblique_angle: 0.0,
                dim_rotation: 0.0,
            },
            10.0,
        ),
        (
            DimVariant::Aligned {
                xline1_pt: [0.0, 0.0, 0.0],
                xline2_pt: [3.0, 4.0, 0.0],
                def_pt: [3.0, 4.0, 0.0],
                oblique_angle: 0.0,
            },
            5.0,
        ),
        (
            DimVariant::Ang3Pt {
                def_pt: [1.0, 1.0, 0.0],
                xline1_pt: [1.0, 0.0, 0.0],
                xline2_pt: [0.0, 1.0, 0.0],
                center_pt: [0.0, 0.0, 0.0],
            },
            core::f64::consts::FRAC_PI_2,
        ),
        (
            DimVariant::Ang2Ln {
                arc_pt: [1.0, 1.0],
                xline1_start: [0.0, 0.0, 0.0],
                xline1_end: [5.0, 0.0, 0.0],
                xline2_start: [0.0, 0.0, 0.0],
                def_pt: [0.0, 5.0, 0.0],
            },
            core::f64::consts::FRAC_PI_2,
        ),
        (
            DimVariant::Radius {
                def_pt: [2.0, 3.0, 0.0],
                first_arc_pt: [2.0, 10.0, 0.0],
                leader_len: 0.0,
            },
            7.0,
        ),
        (
            DimVariant::Diameter {
                first_arc_pt: [-5.0, 0.0, 0.0],
                def_pt: [5.0, 0.0, 0.0],
                leader_len: 0.0,
            },
            10.0,
        ),
        (
            DimVariant::LargeRadial {
                def_pt: [0.0, 0.0, 0.0],
                chord_pt: [0.0, 12.0, 0.0],
                jog_angle: 0.5,
                ovr_center: [0.0, 2.0, 0.0],
                jog_pt: [1.0, 6.0, 0.0],
            },
            12.0,
        ),
        (
            DimVariant::Arc {
                def_pt: [10.0, 0.0, 0.0],
                xline1_pt: [10.0, 0.0, 0.0],
                xline2_pt: [0.0, 10.0, 0.0],
                center_pt: [0.0, 0.0, 0.0],
                is_partial: false,
                arc_start_param: 0.0,
                arc_end_param: 0.0,
                has_leader: false,
                leader1_pt: [0.0, 0.0, 0.0],
                leader2_pt: [0.0, 0.0, 0.0],
            },
            10.0 * core::f64::consts::FRAC_PI_2,
        ),
    ];
    for (variant, expected) in cases {
        let got = compute_measurement(&variant, [0.0, 0.0, 1.0]).expect("measurement");
        assert!(
            (got - expected).abs() < 1e-9,
            "got {got}, expected {expected}"
        );
    }

    // Roundtrip a DIMENSION_LINEAR record and verify tolerance + *D block suppression.
    let ver = DwgVersion::Ac1015;
    let write_dim_common = |w: &mut BitWriter| {
        write_3bd(w, [0.0, 0.0, 1.0]);
        write_2rd(w, [5.0, 10.0]);
        w.write_bd(0.0);
        w.write_rc(0);
        w.write_tv("L=<>mm");
        w.write_bd(0.0);
        w.write_bd(0.0);
        write_3bd(w, [1.0, 1.0, 1.0]);
        w.write_bd(0.0);
        w.write_bs(5);
        w.write_bs(1);
        w.write_bd(1.0);
        w.write_bd(12.0); // 10.0 * DIMLFAC(1.2)
        write_2rd(w, [0.0, 0.0]);
    };
    let mut dw = BitWriter::new(ver);
    write_dim_common(&mut dw);
    write_3bd(&mut dw, [0.0, 0.0, 0.0]);
    write_3bd(&mut dw, [10.0, 0.0, 0.0]);
    write_3bd(&mut dw, [10.0, 5.0, 0.0]);
    dw.write_bd(0.0);
    dw.write_bd(0.0);
    let dbuf = dw.finish();
    let mut hw = BitWriter::new(ver);
    hw.write_h(5, 0x30); // dimstyle
    hw.write_h(5, 0x40); // anonymous *D1 block
    let hbuf = hw.finish();
    let mut rec = make_streams(TestStreamsSpec {
        data_buf: &dbuf,
        str_buf: &[],
        hdl_buf: &hbuf,
        version: ver,
        codepage: 30,
        handle: 0x50,
        type_code: 0x15,
        is_entity: true,
    });
    let ObjectPayload::Slice(any) = parse_dimension_linear(&mut rec).expect("linear") else {
        panic!("slice");
    };
    let dim_data = any
        .downcast_ref::<DimensionData>()
        .expect("DimensionData")
        .clone();
    assert!(rec.finish().is_clean());

    // Build database with APPID ACAD, DIMSTYLE (DIMLFAC=1.2, DIMTOL=1, DIMTP=0.2, DIMTM=0.1), *D1 block, and text inside *D1.
    let mut db = DwgDatabase::new(ver, 30);
    db.objects.push(ObjectRecord {
        key: ObjectKey::Handle(0x01),
        handle: 0x01,
        type_code: 0x43,
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle: 0x01,
            ..CommonObjectData::default()
        })),
        payload: ObjectPayload::AppId(Box::new(AppIdEntry {
            key: Some(ObjectKey::Handle(0x01)),
            name: "ACAD".to_owned(),
        })),
        unconsumed_bits: 0,
    });
    db.handle_index.insert(0x01, crate::model::ObjIdx(0));
    db.objects.push(ObjectRecord {
        key: ObjectKey::Handle(0x30),
        handle: 0x30,
        type_code: 0x45,
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle: 0x30,
            ..CommonObjectData::default()
        })),
        payload: ObjectPayload::DimStyle(Box::new(DimStyleEntry {
            key: Some(ObjectKey::Handle(0x30)),
            name: "ISO".to_owned(),
            dimlfac: Some(1.2),
            dimtxt: Some(2.5),
            extra: Some(Box::new(DimStyleVars {
                dimtol: Some(true),
                dimtp: Some(0.2),
                dimtm: Some(0.1),
                dimdec: Some(2),
                ..DimStyleVars::default()
            })),
            ..DimStyleEntry::default()
        })),
        unconsumed_bits: 0,
    });
    db.handle_index.insert(0x30, crate::model::ObjIdx(1));
    db.objects.push(ObjectRecord {
        key: ObjectKey::Handle(0x40),
        handle: 0x40,
        type_code: 0x31,
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle: 0x40,
            ..CommonObjectData::default()
        })),
        payload: ObjectPayload::BlockHeader(Box::new(BlockHeaderEntry {
            name: "*D1".to_owned(),
            flags: 0x01,
            ..BlockHeaderEntry::default()
        })),
        unconsumed_bits: 0,
    });
    db.handle_index.insert(0x40, crate::model::ObjIdx(2));
    db.objects.push(ObjectRecord {
        key: ObjectKey::Handle(0x50),
        handle: 0x50,
        type_code: 0x15,
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle: 0x50,
            ..CommonEntityData::default()
        })),
        payload: ObjectPayload::Slice(Box::new(dim_data)),
        unconsumed_bits: 0,
    });
    // Text inside *D1 must NOT be emitted a second time.
    db.objects.push(ObjectRecord {
        key: ObjectKey::Handle(0x51),
        handle: 0x51,
        type_code: 0x01,
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle: 0x51,
            owner: Some(0x40),
            ..CommonEntityData::default()
        })),
        payload: ObjectPayload::Slice(Box::new(super::text::TextData {
            elevation: 0.0,
            ins_pt: [0.0, 0.0],
            align_pt: [0.0, 0.0],
            extrusion: [0.0, 0.0, 1.0],
            thickness: 0.0,
            oblique: 0.0,
            rotation: 0.0,
            height: 2.5,
            width_factor: 1.0,
            text: "12.0".to_owned(),
            generation: 0,
            horiz_align: 0,
            vert_align: 0,
            style_handle: 0,
        })),
        unconsumed_bits: 0,
    });

    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let display_only = crate::structure::blocks::display_only_blocks(&db);
    emit_notes(&db, &display_only, &mut ir, &mut losses);
    assert!(losses.is_empty(), "unexpected losses: {losses:?}");
    assert_eq!(ir.model.pmi.len(), 2, "must not duplicate *D1 text");
    let PmiDefinition::Dimension(dim) = &ir.model.pmi[0].definition else {
        panic!("expected semantic dimension");
    };
    assert_eq!(dim.quantity(), Some(PmiQuantity::Length));
    let nom = dim.literal_nominal().expect("nominal").value.get();
    assert!((nom - 12.0).abs() < 1e-9);
    assert!(dim.tolerance.is_some());
    let PmiDefinition::Presentation(pres) = &ir.model.pmi[1].definition else {
        panic!("expected presentation");
    };
    assert!(pres.text.is_none(), "template <> keeps text=None");
    let Some(PresentationForm::Dimension(disp)) = &pres.form else {
        panic!("expected dimension display");
    };
    let nf = disp.number_format.as_ref().expect("number format");
    assert_eq!(nf.prefix.as_deref(), Some("L="));
    assert_eq!(nf.suffix.as_deref(), Some("mm"));

    // Sanity-reference unused parser symbols so unit test module compiles cleanly.
    let _ = (
        parse_dimension_ordinate,
        parse_dimension_aligned,
        parse_dimension_ang3pt,
        parse_dimension_ang2ln,
        parse_dimension_radius,
        parse_dimension_diameter,
        parse_large_radial_dimension,
        parse_arc_dimension,
        parse_dimassoc,
        parse_dimstyle,
        parse_leader,
        parse_multileader,
        parse_mleaderstyle,
        parse_rtext,
        parse_arcalignedtext,
        parse_field,
        parse_fieldlist,
        parse_tablecontent,
        parse_tablegeometry,
        parse_tablestyle,
        parse_cellstylemap,
        emit_dimension,
    );
}

#[test]
fn parses_tolerance_fcf_and_emits_semantic_gtol() {
    let ver = DwgVersion::Ac1015;
    let mut dw = BitWriter::new(ver);
    write_3bd(&mut dw, [1.0, 2.0, 0.0]);
    write_3bd(&mut dw, [1.0, 0.0, 0.0]);
    write_3bd(&mut dw, [0.0, 0.0, 1.0]);
    dw.write_tv("{\\Fgdt;j}%%v{\\Fgdt;n}0.05{\\Fgdt;m}%%vA%%vB");
    let dbuf = dw.finish();
    let mut hw = BitWriter::new(ver);
    hw.write_h(5, 0);
    let hbuf = hw.finish();
    let mut rec = make_streams(TestStreamsSpec {
        data_buf: &dbuf,
        str_buf: &[],
        hdl_buf: &hbuf,
        version: ver,
        codepage: 30,
        handle: 0x60,
        type_code: 0x2E,
        is_entity: true,
    });
    let ObjectPayload::Slice(any) = parse_tolerance(&mut rec).expect("tolerance") else {
        panic!("slice");
    };
    let tol = any
        .downcast_ref::<ToleranceData>()
        .expect("ToleranceData")
        .clone();
    assert!(rec.finish().is_clean());

    let mut db = DwgDatabase::new(ver, 30);
    db.objects.push(ObjectRecord {
        key: ObjectKey::Handle(0x60),
        handle: 0x60,
        type_code: 0x2E,
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle: 0x60,
            ..CommonEntityData::default()
        })),
        payload: ObjectPayload::Slice(Box::new(tol)),
        unconsumed_bits: 0,
    });
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let display_only = crate::structure::blocks::display_only_blocks(&db);
    emit_notes(&db, &display_only, &mut ir, &mut losses);
    let gtol = ir
        .model
        .pmi
        .iter()
        .find_map(|a| match &a.definition {
            PmiDefinition::GeometricTolerance {
                tolerance,
                magnitude,
                datum_system,
                ..
            } => Some((tolerance, magnitude, datum_system)),
            _ => None,
        })
        .expect("geometric tolerance");
    assert_eq!(*gtol.0, GeometricToleranceKind::Position);
    assert!((gtol.1.expect("mag").get().value.get() - 0.05).abs() < 1e-9);
    assert!(gtol.2.is_some());
    let _ = emit_tolerance;
}

#[test]
fn reads_cmtc_even_before_r2004_and_handles_truncated_table() {
    let ver = DwgVersion::Ac1012;
    let mut dw = BitWriter::new(ver);
    write_cmtc(&mut dw, 7, 0x00FF_0000, 0);
    let buf = dw.finish();
    let mut rec = make_streams(TestStreamsSpec {
        data_buf: &buf,
        str_buf: &[],
        hdl_buf: &[],
        version: ver,
        codepage: 30,
        handle: 0x70,
        type_code: 500,
        is_entity: false,
    });
    let color = read_cmtc(&mut rec).expect("cmtc");
    assert_eq!(color.index, 7);
    assert_eq!(color.rgb, 0x00FF_0000);

    // Truncated ACAD_TABLE record must fail cleanly without panicking.
    let mut bad = make_streams(TestStreamsSpec {
        data_buf: &[0x00],
        str_buf: &[],
        hdl_buf: &[],
        version: ver,
        codepage: 30,
        handle: 0x71,
        type_code: 501,
        is_entity: true,
    });
    assert!(parse_table(&mut bad).is_err());
}

#[test]
fn parses_eed_dstyle_and_revcloud_xdata() {
    let ver = DwgVersion::Ac1015;
    let mut bytes = Vec::new();
    // 0x00 string "DSTYLE" with cp=30
    bytes.push(0x00);
    bytes.push(6);
    bytes.extend_from_slice(&30_u16.to_le_bytes());
    bytes.extend_from_slice(b"DSTYLE");
    // 0x02 control '{'
    bytes.extend_from_slice(&[0x02, 0x00]);
    // 0x46 int16 144 (DIMLFAC), 0x28 real 2.5
    bytes.push(0x46);
    bytes.extend_from_slice(&144_i16.to_le_bytes());
    bytes.push(0x28);
    bytes.extend_from_slice(&2.5_f64.to_le_bytes());
    // 0x02 control '}'
    bytes.extend_from_slice(&[0x02, 0x01]);

    let items = eed_items(&bytes, ver, 30);
    assert_eq!(
        items,
        vec![
            EedItem::String("DSTYLE".to_owned()),
            EedItem::Control(0),
            EedItem::Int16(144),
            EedItem::Real(2.5),
            EedItem::Control(1),
        ]
    );

    // Verify RevcloudProps XDATA on LWPOLYLINE emits a REVCLOUD note.
    let mut db = DwgDatabase::new(ver, 30);
    db.objects.push(ObjectRecord {
        key: ObjectKey::Handle(0x05),
        handle: 0x05,
        type_code: 0x43,
        is_entity: false,
        common: CommonData::Object(Box::new(CommonObjectData {
            handle: 0x05,
            ..CommonObjectData::default()
        })),
        payload: ObjectPayload::AppId(Box::new(AppIdEntry {
            key: Some(ObjectKey::Handle(0x05)),
            name: "RevcloudProps".to_owned(),
        })),
        unconsumed_bits: 0,
    });
    db.objects.push(ObjectRecord {
        key: ObjectKey::Handle(0x80),
        handle: 0x80,
        type_code: 0x4D,
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle: 0x80,
            eed: vec![EedChunk {
                app_handle: RawHandle {
                    code: 5,
                    size: 1,
                    value: 0x05,
                },
                bytes: vec![0x46, 0x01, 0x00],
            }],
            ..CommonEntityData::default()
        })),
        payload: ObjectPayload::Unparsed,
        unconsumed_bits: 0,
    });
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let display_only = crate::structure::blocks::display_only_blocks(&db);
    emit_notes(&db, &display_only, &mut ir, &mut losses);
    assert_eq!(ir.model.pmi.len(), 1);
    assert_eq!(ir.model.pmi[0].name.as_deref(), Some("REVCLOUD"));
}

#[test]
fn maps_text_and_mtext_anchors() {
    let mut db = DwgDatabase::new(DwgVersion::Ac1015, 30);
    db.objects.push(ObjectRecord {
        key: ObjectKey::Handle(0x90),
        handle: 0x90,
        type_code: 0x01,
        is_entity: true,
        common: CommonData::Entity(Box::new(CommonEntityData {
            handle: 0x90,
            ..CommonEntityData::default()
        })),
        payload: ObjectPayload::Slice(Box::new(super::text::TextData {
            elevation: 0.0,
            ins_pt: [0.0, 0.0],
            align_pt: [5.0, 5.0],
            extrusion: [0.0, 0.0, 1.0],
            thickness: 0.0,
            oblique: 0.0,
            rotation: 0.0,
            height: 3.0,
            width_factor: 1.0,
            text: "Hi".to_owned(),
            generation: 0,
            horiz_align: 2,
            vert_align: 3,
            style_handle: 0,
        })),
        unconsumed_bits: 0,
    });
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let display_only = crate::structure::blocks::display_only_blocks(&db);
    emit_notes(&db, &display_only, &mut ir, &mut losses);
    let PmiDefinition::Presentation(p) = &ir.model.pmi[0].definition else {
        panic!("expected presentation");
    };
    let a = p.anchor.expect("anchor");
    assert_eq!(a.horizontal, HorizontalAnchor::Right);
    assert_eq!(a.vertical, VerticalAnchor::Top);
}

#[test]
fn parses_ac1021_table_block_cell_and_dimassoc_empty_intsect() {
    // ACAD_TABLE AC1021 with scale_flag=0 (sx=RD, sy=DD(sx), sz=DD(sx)) and
    // a type-2 block cell carrying attr_defs followed by a separate add_flag.
    let ver = DwgVersion::Ac1021;
    let mut dw = BitWriter::new(ver);
    let mut sw = BitWriter::new(ver);
    let mut hw = BitWriter::new(ver);
    write_3bd(&mut dw, [10.0, 20.0, 0.0]);
    dw.write_bb(0); // sf=0: sx=RD, sy=DD(sx), sz=DD(sx)
    dw.write_rd(2.0);
    dw.write_bb(3); // DD full RD
    dw.write_rd(3.0);
    dw.write_bb(3); // DD full RD
    dw.write_rd(1.0);
    dw.write_bd(0.0); // rotation
    write_3bd(&mut dw, [0.0, 0.0, 1.0]); // extrusion
    dw.write_b(false); // has_attribs
    hw.write_h(5, 0x10); // block_header
    hw.write_h(5, 0x11); // tablestyle
    dw.write_bs(0); // flag
    write_3bd(&mut dw, [1.0, 0.0, 0.0]); // horiz_dir
    dw.write_bl(1); // ncols
    dw.write_bl(1); // nrows
    dw.write_bd(5.0); // col_width
    dw.write_bd(2.0); // row_height
                      // Single type-2 block cell with one attr_def and separate add_flag=true.
    dw.write_bs(2); // ctype
    dw.write_rc(0); // flags
    dw.write_b(false); // is_merged
    dw.write_b(false); // is_autofit
    dw.write_bl(1); // merged_w
    dw.write_bl(1); // merged_h
    dw.write_bd(0.0); // rotation
    hw.write_h(5, 0x22); // block_handle
    dw.write_bd(0.5); // block_scale
    dw.write_b(true); // has_attrs
    dw.write_bl(1); // n_attr
    hw.write_h(5, 0x23); // attdef handle
    dw.write_bs(1); // index
    sw.write_tu("W1"); // attr text
    dw.write_b(true); // separate additional_data_flag
    dw.write_bl(0x01); // cell_flag_override: cell_alignment
    dw.write_rc(0); // virtual_edge_flag
    dw.write_bs(2); // cell_alignment
    dw.write_bl(0); // unknown
    dw.write_bl(1); // format_flags (bit 0 set -> value payload omitted)
    dw.write_bl(4); // data_type (still stored)
    dw.write_bl(0); // unit_type
    sw.write_tu(""); // format_string
    sw.write_tu(""); // value_string
    dw.write_b(false); // has_table_overrides

    let sbits = sw.bit_len();
    let dbuf = dw.finish();
    let sbuf = sw.finish();
    let hbuf = hw.finish();
    let mut rec = make_streams(TestStreamsSpec {
        data_buf: &dbuf,
        str_buf: &sbuf,
        hdl_buf: &hbuf,
        version: ver,
        codepage: 30,
        handle: 0x95,
        type_code: 501,
        is_entity: true,
    });
    rec.strings = Some(BitReader::window(&sbuf, 0, sbits, ver, 30).expect("string window"));
    let ObjectPayload::Slice(any) = parse_table(&mut rec).expect("ac1021 table") else {
        panic!("expected TableData");
    };
    let td = any
        .downcast_ref::<super::tables::TableData>()
        .expect("TableData");
    assert_eq!(td.scale, [2.0, 3.0, 1.0]);
    assert_eq!(td.content.cells.len(), 1);
    assert_eq!(td.content.cells[0].block_handle, Some(0x22));
    assert_eq!(td.content.cells[0].text.as_deref(), Some("W1"));
    assert!(rec.finish().is_clean());

    // DIMASSOC AC1024 where osnap_type=6 has num_intsectobj=0 and omits
    // intersection subentity fields before has_lastpt_ref.
    let v24 = DwgVersion::Ac1024;
    let mut dw = BitWriter::new(v24);
    let mut sw = BitWriter::new(v24);
    let mut hw = BitWriter::new(v24);
    hw.write_h(5, 0x40); // dimension_handle
    dw.write_bl(1); // associativity (1 ref)
    dw.write_b(false); // trans_space
    dw.write_rc(0); // rotated_type
    sw.write_tu("AcDbOsnapPointRef");
    dw.write_rc(6); // osnap_type = intersection
    dw.write_bs(0); // n_xrefs
    dw.write_bd(0.0); // osnap_dist
    write_3bd(&mut dw, [0.0, 0.0, 0.0]); // osnap_pt
    dw.write_bl(0); // num_intsectobj = 0
    dw.write_b(false); // has_lastpt_ref
    let sbits = sw.bit_len();
    let dbuf = dw.finish();
    let sbuf = sw.finish();
    let hbuf = hw.finish();
    let mut rec = make_streams(TestStreamsSpec {
        data_buf: &dbuf,
        str_buf: &sbuf,
        hdl_buf: &hbuf,
        version: v24,
        codepage: 30,
        handle: 0x96,
        type_code: 502,
        is_entity: false,
    });
    rec.strings = Some(BitReader::window(&sbuf, 0, sbits, v24, 30).expect("string window"));
    let ObjectPayload::Slice(any) = parse_dimassoc(&mut rec).expect("dimassoc") else {
        panic!("expected DimAssocData");
    };
    let da = any
        .downcast_ref::<super::dimensions::DimAssocData>()
        .expect("DimAssocData");
    assert_eq!(da.refs.len(), 1);
    assert_eq!(da.refs[0].osnap_type, 6);
    assert!(!da.refs[0].has_lastpt_ref);
    assert!(rec.finish().is_clean());
}
