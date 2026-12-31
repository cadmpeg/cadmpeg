// SPDX-License-Identifier: Apache-2.0
//! Unit tests for the VFF header, metadata, `model.dat`, and XML readers.

mod header_tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};

    use super::super::parse_header;
    use super::super::tlv::parse_meta_tlv;
    use crate::test_support::{build_meta_dat, vff_header_bytes};

    #[test]
    fn parses_vff_header_and_meta_tlv() {
        let mut header_buf = vff_header_bytes(1, 13, 0x1234_5678);
        header_buf.extend_from_slice(b"PK\x03\x04");
        let parsed = parse_header(View::over_retained(&header_buf)).expect("header parses");
        assert_eq!(parsed.header_len, 8);
        assert_eq!(parsed.vff_major, 1);
        assert_eq!(parsed.vff_minor, 13);
        assert_eq!(parsed.header_field, 0x1234_5678);
        assert_eq!(parsed.zip_offset, 13);

        let meta_bytes = build_meta_dat(
            "23.2.0",
            23,
            3,
            1,
            13,
            "Meter",
            Some("meta/preview_thumbnail.png"),
            Some(("SketchUp Web", 1_700_000_000)),
        );
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, meta_view) = DecodeContext::from_root_bytes(&meta_bytes, &arena, &policy)
            .expect("decode context initializes");
        let meta = parse_meta_tlv(&ctx, meta_view).expect("meta.dat parses");
        assert_eq!(meta.app_version.as_deref(), Some("23.2.0"));
        assert_eq!(meta.schema_major, Some(23));
        assert_eq!(meta.schema_minor, Some(3));
        assert_eq!(meta.units_name.as_deref(), Some("Meter"));
        assert_eq!(
            meta.preview_thumbnail_path.as_deref(),
            Some("meta/preview_thumbnail.png")
        );
        assert_eq!(meta.last_saved_by.as_deref(), Some("SketchUp Web"));
        assert_eq!(meta.last_saved_timestamp, Some(1_700_000_000));
        assert!(!meta.scan_capped);
    }
}

mod vff_reader_tests {
    use cadmpeg_container::ArchiveSnapshot;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    use crate::model::{AttrValue, DiagnosticKind, InstanceKind};
    use crate::test_support::{build_meta_dat, build_model_dat, build_vff_skp, push_tlv};
    use crate::vff::{parse_header, read_meta_dat, read_vff_model, MAX_VFF_TLV_DEPTH};

    fn tlv(tag: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + payload.len());
        push_tlv(&mut out, tag, payload);
        out
    }

    fn tlv_many(items: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (tag, payload) in items {
            push_tlv(&mut out, *tag, payload);
        }
        out
    }

    fn var_id(id: u64) -> Vec<u8> {
        if let Ok(v) = u8::try_from(id) {
            vec![v]
        } else if let Ok(v) = u16::try_from(id) {
            v.to_le_bytes().to_vec()
        } else {
            u32::try_from(id)
                .expect("test id fits u32")
                .to_le_bytes()
                .to_vec()
        }
    }

    fn f64s(vals: &[f64]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 8);
        for v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn decode_vff_model(
        entries: &[(&str, &[u8])],
    ) -> (
        crate::model::SkpModel,
        Vec<cadmpeg_ir::report::loss::LossNote>,
    ) {
        let bytes = build_vff_skp("25.0.571", 1, 17, entries);
        let arena = DecodeArena::new();
        let policy = DecodePolicy::service();
        let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
        let pre = crate::container::parse_preamble(root);
        let crate::container::PreambleOutcome::Ok(pre) = pre else {
            panic!("preamble parses");
        };
        let after = root.child(pre.body_offset, root.end()).unwrap();
        let hdr = parse_header(after).expect("vff header parses");
        let zip_view = root.child(hdr.zip_offset, root.end()).unwrap();
        let snapshot = ArchiveSnapshot::new(&ctx, zip_view).expect("zip snapshot opens");
        let mut losses = Vec::new();
        let meta = read_meta_dat(&ctx, &snapshot, &mut losses).unwrap();
        let (model, _summary) = read_vff_model(
            &ctx,
            &snapshot,
            &pre.version,
            &hdr,
            meta.as_ref(),
            &mut losses,
        )
        .unwrap()
        .expect("model.dat decodes");
        ctx.finish_session().unwrap();
        (model, losses)
    }

    #[test]
    fn decodes_full_vff_tables_and_xml_metadata() {
        let meta = build_meta_dat(
            "25.0.571",
            24,
            0,
            1,
            17,
            "Meter",
            None,
            Some(("SketchUp Client (Windows) 25.0.571", 1_750_000_000)),
        );
        let mat_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns="http://sketchup.google.com/schemas/sketchup/1.0/material" xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="Brick [Red]" type="1" workflow="0" colorRed="180" colorGreen="60" colorBlue="40" colorizeType="0" trans="0.75" useTrans="1" hasTexture="1" xmlns:n0="http://sketchup.google.com/schemas/1.0/types">
    <mat:texture textureFilename="brick.png" xScale="12" yScale="24" avgColor="4280826282">
      <mat:images><mat:image id="1" path="./brick.png" file_name="brick.png"/></mat:images>
    </mat:texture>
    <mat:pbrMR xScale="12" yScale="24">
      <mat:enable_metalness>1</mat:enable_metalness>
      <mat:metallicFactor>0.25</mat:metallicFactor>
      <mat:enable_roughness>1</mat:enable_roughness>
      <mat:roughnessFactor>0.6</mat:roughnessFactor>
      <mat:roughness_texture id="1" path="./brick.png" file_name="brick.png"/>
    </mat:pbrMR>
    <n0:AttributeDictionaries count="1">
      <n0:AttributeDictionary name="Finish" count="1">
        <n0:Attribute key="grade" type="10">Matte</n0:Attribute>
      </n0:AttributeDictionary>
    </n0:AttributeDictionaries>
  </mat:material>
</materialDocument>"#;
        let sty_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<styleDocument xmlns="http://sketchup.google.com/schemas/sketchup/1.0/style" xmlns:sty="http://sketchup.google.com/schemas/sketchup/1.0/style">
  <sty:style xmlns:t="http://sketchup.google.com/schemas/1.0/types" name="Clean" desc="Flat">
    <sty:item id="1000"><t:variant type="4">1</t:variant></sty:item>
  </sty:style>
</styleDocument>"#;

        let mats_sec = tlv(
            0x30D4,
            &tlv(
                0x30D5,
                &tlv(
                    0x32C8,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(10))),
                        (0x32CC, b"Brick _Red_".to_vec()),
                    ]),
                ),
            ),
        );
        let ls_sec = tlv(
            0x4074,
            &tlv(
                0x4075,
                &tlv(
                    0x4076,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(12))),
                        (0x4077, b"Dashed".to_vec()),
                        (0x4078, b"4,2".to_vec()),
                    ]),
                ),
            ),
        );
        let layer_sec = tlv(
            0x3A98,
            &tlv_many(&[
                (
                    0x3A99,
                    tlv(
                        0x3C8C,
                        &tlv_many(&[
                            (0x05DC, tlv(0x05DE, &var_id(11))),
                            (0x3C8D, b"Walls".to_vec()),
                            (0x3C8E, vec![0]),
                            (0x3C91, var_id(12)),
                        ]),
                    ),
                ),
                (0x3A9A, var_id(11)),
                (
                    0x3A9B,
                    tlv(
                        0x3E80,
                        &tlv_many(&[
                            (0x3E81, b"Arch".to_vec()),
                            (0x3E82, vec![0]),
                            (0x3E84, vec![1, 11]),
                        ]),
                    ),
                ),
            ]),
        );
        let font_sec = tlv(
            0x4E20,
            &tlv(
                0x4E21,
                &tlv(
                    0x5014,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(13))),
                        (0x5015, b"Arial".to_vec()),
                        (0x5018, 12_u32.to_le_bytes().to_vec()),
                    ]),
                ),
            ),
        );
        let style_sec = tlv(
            0x6978,
            &tlv_many(&[
                (
                    0x6979,
                    tlv(
                        0x6B6C,
                        &tlv_many(&[
                            (0x05DC, tlv(0x05DE, &var_id(14))),
                            (0x6B6F, b"Clean".to_vec()),
                            (0x6B70, b"Flat".to_vec()),
                        ]),
                    ),
                ),
                (0x697A, var_id(14)),
            ]),
        );

        // Root geometry: triangle face (v1, v2, v3), edges (e4, e5, e6), face (f7)
        let verts = tlv_many(&[
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(1))),
                    (0x09C5, f64s(&[0.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(2))),
                    (0x09C5, f64s(&[10.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(3))),
                    (0x09C5, f64s(&[0.0, 10.0, 0.0])),
                ]),
            ),
        ]);
        let edges = tlv_many(&[
            (
                0x0BB8,
                tlv_many(&[
                    (
                        0x07D0,
                        tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(4))), (0x07D3, vec![0x06])]),
                    ),
                    (0x0BB9, var_id(1)),
                    (0x0BBA, var_id(2)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (
                        0x07D0,
                        tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(5))), (0x07D3, vec![0x1E])]),
                    ),
                    (0x0BB9, var_id(2)),
                    (0x0BBA, var_id(3)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (
                        0x07D0,
                        tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(6))), (0x07D3, vec![0x07])]),
                    ),
                    (0x0BB9, var_id(3)),
                    (0x0BBA, var_id(1)),
                ]),
            ),
        ]);
        let edge_uses = tlv_many(&[
            (0x0FA0, tlv_many(&[(0x0FA1, var_id(4)), (0x0FA2, vec![0])])),
            (0x0FA0, tlv_many(&[(0x0FA1, var_id(5)), (0x0FA2, vec![0])])),
            (0x0FA0, tlv_many(&[(0x0FA1, var_id(6)), (0x0FA2, vec![0])])),
        ]);
        let face = tlv(
            0x0DAC,
            &tlv_many(&[
                (
                    0x07D0,
                    tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(7))),
                        (0x07D1, var_id(10)),
                        (0x07D2, var_id(11)),
                        (0x07D3, vec![0x06]),
                    ]),
                ),
                (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
                (0x0DAE, tlv(0x1194, &tlv(0x1195, &edge_uses))),
            ]),
        );
        let gline = tlv(
            0x4269,
            &tlv_many(&[
                (
                    0x4268,
                    tlv(
                        0x07D0,
                        &tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(30))), (0x07D3, vec![0x06])]),
                    ),
                ),
                (0x426A, f64s(&[1.0, 2.0, 3.0, 0.0, 0.0, 1.0, 0.0, 5.0])),
                (0x426B, 0xFFFF_u16.to_le_bytes().to_vec()),
            ]),
        );
        let gpoint = tlv(
            0x426C,
            &tlv_many(&[
                (
                    0x4268,
                    tlv(
                        0x07D0,
                        &tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(31))), (0x07D3, vec![0x07])]),
                    ),
                ),
                (0x426D, f64s(&[4.0, 5.0, 6.0])),
                (0x426E, f64s(&[1.0, 2.0, 3.0])),
                (0x426F, vec![1]),
            ]),
        );
        let sec_plane = tlv(
            0x445C,
            &tlv_many(&[
                (
                    0x07D0,
                    tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(32))), (0x07D3, vec![0x06])]),
                ),
                (0x445D, f64s(&[0.0, 0.0, 1.0, -2.0])),
                (0x445E, b"Cut A".to_vec()),
                (0x445F, b"A".to_vec()),
            ]),
        );
        let def_rec = tlv(
            0x157C,
            &tlv_many(&[
                (0x1388, tlv(0x07D0, &tlv(0x05DC, &tlv(0x05DE, &var_id(40))))),
                (0x157E, b"Box".to_vec()),
                (0x1583, 0_u32.to_le_bytes().to_vec()),
            ]),
        );
        let inst = tlv(
            0x1964,
            &tlv_many(&[
                (
                    0x07D0,
                    tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(41))), (0x07D3, vec![0x06])]),
                ),
                (0x1965, b"Box1".to_vec()),
                (
                    0x1966,
                    f64s(&[
                        1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 5.0, 6.0, 7.0, 1.0,
                    ]),
                ),
                (0x1967, var_id(40)),
            ]),
        );
        let rad_dim = tlv(
            0x5DC0,
            &tlv_many(&[
                (
                    0x59D8,
                    tlv_many(&[
                        (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(60)))),
                        (0x59D9, b"D=10".to_vec()),
                        (0x59DA, var_id(13)),
                        (0x59DC, 1_u32.to_le_bytes().to_vec()),
                    ]),
                ),
                (0x5DC1, var_id(4)),
                (0x5DC4, f64s(&[-12.5])),
                (0x5DC5, vec![1]),
            ]),
        );
        let entities = tlv(
            0x1388,
            &tlv_many(&[
                (0x1389, verts),
                (0x138A, edges),
                (0x138B, face),
                (0x138C, inst),
                (0x1391, gline),
                (0x1392, gpoint),
                (0x1393, sec_plane),
                (0x1394, var_id(32)),
                (0x139A, rad_dim),
            ]),
        );
        let opts = tlv(
            0x61A8,
            &tlv(
                0x61A9,
                &tlv(
                    0x61AA,
                    &tlv_many(&[
                        (0x61AB, b"UnitsOptions".to_vec()),
                        (
                            0x61AC,
                            tlv_many(&[
                                (0x61AD, b"LengthUnit".to_vec()),
                                (0x38A4, tlv(0x38A7, &2_i32.to_le_bytes())),
                            ]),
                        ),
                    ]),
                ),
            ),
        );
        let shadows = tlv(
            0x6590,
            &tlv_many(&[
                (0x6593, b"Boulder".to_vec()),
                (0x6595, f64s(&[-105.2])),
                (0x6596, f64s(&[40.0])),
                (0x6598, f64s(&[0.0, 1.0, 0.0])),
            ]),
        );
        let props = tlv(
            0x36B1,
            &tlv(
                0x36B2,
                &tlv(
                    0x36B3,
                    &tlv_many(&[
                        (0x36B4, b"ModelProperties".to_vec()),
                        (
                            0x36B5,
                            tlv_many(&[
                                (0x36B6, b"IsDynamic".to_vec()),
                                (0x38A4, tlv(0x38AA, &[1])),
                            ]),
                        ),
                    ]),
                ),
            ),
        );
        let page = tlv(
            0x6D60,
            &tlv(
                0x6D61,
                &tlv(
                    0x7148,
                    &tlv_many(&[
                        (
                            0x6F54,
                            tlv_many(&[
                                (0x05DC, tlv(0x05DE, &var_id(50))),
                                (0x6F55, b"Plan".to_vec()),
                            ]),
                        ),
                        (0x7149, 0x0FFF_u32.to_le_bytes().to_vec()),
                        (0x7150, vec![1, 11]),
                        (0x714C, var_id(14)),
                        (0x7152, vec![1]),
                    ]),
                ),
            ),
        );
        let model_dat = build_model_dat(&[
            (0x01F6, &entities),
            (0x01F7, &mats_sec),
            (0x01F8, &layer_sec),
            (0x01F9, &tlv(0x1770, &tlv(0x1771, &def_rec))),
            (0x01FD, &font_sec),
            (0x0200, &opts),
            (0x0204, &shadows),
            (0x0206, &style_sec),
            (0x0207, &page),
            (0x0208, &ls_sec),
            (0x0209, &props),
        ]);
        let png = crate::test_support::minimal_png();
        let (model, losses) = decode_vff_model(&[
            ("meta/meta.dat", &meta),
            ("materials/Brick _Red_/material.xml", mat_xml),
            ("materials/Brick _Red_/brick.png", &png),
            ("styles/Clean/style.xml", sty_xml),
            ("model.dat", &model_dat),
        ]);
        assert!(losses.is_empty(), "unexpected losses: {losses:?}");
        assert!(
            model.diagnostics.is_empty(),
            "unexpected diags: {:?}",
            model.diagnostics
        );
        assert_eq!(model.metadata.units_name.as_deref(), Some("Meter"));
        assert_eq!(model.definitions.len(), 2);
        let root = model.root().unwrap();
        assert_eq!(root.vertices.len(), 3);
        assert_eq!(root.edges.len(), 3);
        assert!(root.edges[1].flags.is_soft() && root.edges[1].flags.is_smooth());
        assert!(root.edges[2].flags.is_hidden());
        assert_eq!(root.faces.len(), 1);
        assert_eq!(root.instances.len(), 1);
        assert_eq!(root.instances[0].kind, InstanceKind::Component);
        assert_eq!(root.guide_lines.len(), 1);
        assert_eq!(root.guide_points.len(), 1);
        assert!(root.guide_points[0].flags.is_hidden());
        assert_eq!(root.section_planes.len(), 1);
        assert!(root.section_planes[0].active);
        assert_eq!(root.dimensions.len(), 1);
        assert_eq!(
            root.dimensions[0].kind,
            crate::model::DimensionKind::Diameter
        );
        assert_eq!(root.dimensions[0].text.as_deref(), Some("D=10"));
        assert_eq!(root.dimensions[0].start.target_entity_id, Some(4));
        assert_eq!(root.dimensions[0].offset, Some(-12.5));
        assert_eq!(model.materials.len(), 1);
        assert_eq!(
            model.materials[0].display_name.as_deref(),
            Some("Brick [Red]")
        );
        assert!(model.materials[0]
            .texture
            .as_ref()
            .unwrap()
            .image_bytes
            .is_some());
        assert_eq!(
            model.materials[0].pbr.as_ref().unwrap().metallic_factor,
            Some(0.25)
        );
        let diffuse_tex = model.materials[0].texture.as_ref().unwrap();
        let rough_tex = model.materials[0]
            .pbr
            .as_ref()
            .unwrap()
            .roughness_texture
            .as_ref()
            .unwrap();
        assert_eq!(rough_tex.member_path, diffuse_tex.member_path);
        assert!(rough_tex.image_bytes.is_none());
        assert_eq!(model.dicts(model.materials[0].attr_dicts).len(), 1);
        assert_eq!(model.layers.len(), 1);
        assert!(model.layers[0].line_style.is_some());
        assert_eq!(model.layer_folders.len(), 1);
        assert_eq!(
            model.layer_folders[0].layers,
            vec![crate::model::LayerIdx(0)]
        );
        assert_eq!(
            model.layers[0].folder,
            Some(crate::model::LayerFolderIdx(0))
        );
        assert_eq!(model.styles.len(), 1);
        assert_eq!(
            model.styles[0].properties.get("1000").map(String::as_str),
            Some("1")
        );
        assert_eq!(model.scenes.len(), 1);
        assert_eq!(model.scenes[0].hidden_layer_ids, vec![11]);
        assert_eq!(model.scenes[0].style, Some(crate::model::StyleIdx(0)));
        assert_eq!(model.fonts.len(), 1);
        assert_eq!(
            model.shadows.as_ref().unwrap().city.as_deref(),
            Some("Boulder")
        );
        assert_eq!(model.shadows.as_ref().unwrap().north_angle_deg, Some(0.0));
        let units = model.options_provider("UnitsOptions").unwrap();
        assert_eq!(units.entries.get("LengthUnit"), Some(&AttrValue::Int32(2)));
    }

    #[test]
    fn enforces_vff_tlv_nesting_limit() {
        let mut inner = tlv(0x38AD, b"leaf");
        for _ in 0..(MAX_VFF_TLV_DEPTH + 4) {
            inner = tlv(0x38AE, &tlv(0x38A4, &inner));
        }
        let attrs = tlv(
            0x36B1,
            &tlv(
                0x36B2,
                &tlv(
                    0x36B3,
                    &tlv_many(&[
                        (0x36B4, b"D".to_vec()),
                        (
                            0x36B5,
                            tlv_many(&[(0x36B6, b"k".to_vec()), (0x38A4, inner)]),
                        ),
                    ]),
                ),
            ),
        );
        let model_dat = build_model_dat(&[(0x0209, &attrs)]);
        let (model, losses) = decode_vff_model(&[("model.dat", &model_dat)]);
        assert!(model
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::NestingExceeded));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::NestingLimit.matches(n)));
    }

    #[test]
    fn isolates_truncated_record_and_keeps_valid_siblings() {
        let v1 = tlv(
            0x09C4,
            &tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(1))),
                (0x09C5, f64s(&[0.0, 0.0, 0.0])),
            ]),
        );
        let mut bad_v2 = tlv(0x09C4, &tlv(0x05DC, &tlv(0x05DE, &var_id(2))));
        bad_v2.truncate(bad_v2.len() - 2);
        let mut verts = v1;
        verts.extend_from_slice(&bad_v2);
        let entities = tlv(0x1388, &tlv(0x1389, &verts));
        let model_dat = build_model_dat(&[(0x01F6, &entities)]);
        let (model, losses) = decode_vff_model(&[("model.dat", &model_dat)]);
        assert_eq!(model.root().unwrap().vertices.len(), 1);
        assert!(model
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::TruncatedRecord));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::RecordMalformed.matches(n)));
    }

    #[test]
    fn drops_dangling_edge_and_instance_references() {
        let bad_edge = tlv(
            0x0BB8,
            &tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(10)))),
                (0x0BB9, var_id(999)),
                (0x0BBA, var_id(998)),
            ]),
        );
        let bad_inst = tlv(
            0x1964,
            &tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(20)))),
                (0x1967, var_id(777)),
            ]),
        );
        let entities = tlv(0x1388, &tlv_many(&[(0x138A, bad_edge), (0x138C, bad_inst)]));
        let model_dat = build_model_dat(&[(0x01F6, &entities)]);
        let (model, losses) = decode_vff_model(&[("model.dat", &model_dat)]);
        assert!(model.root().unwrap().edges.is_empty());
        assert!(model.root().unwrap().instances.is_empty());
        assert!(
            model
                .diagnostics
                .iter()
                .filter(|d| d.kind == DiagnosticKind::DanglingReference)
                .count()
                >= 2
        );
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::DanglingReference.matches(n)));
    }

    #[test]
    fn breaks_component_definition_cycles() {
        let def_a = tlv(
            0x157C,
            &tlv_many(&[
                (
                    0x1388,
                    tlv_many(&[
                        (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(100)))),
                        (
                            0x138C,
                            tlv(
                                0x1964,
                                &tlv_many(&[
                                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(101)))),
                                    (0x1967, var_id(200)),
                                ]),
                            ),
                        ),
                    ]),
                ),
                (0x157E, b"A".to_vec()),
            ]),
        );
        let def_b = tlv(
            0x157C,
            &tlv_many(&[
                (
                    0x1388,
                    tlv_many(&[
                        (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(200)))),
                        (
                            0x138C,
                            tlv(
                                0x1964,
                                &tlv_many(&[
                                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(201)))),
                                    (0x1967, var_id(100)),
                                ]),
                            ),
                        ),
                    ]),
                ),
                (0x157E, b"B".to_vec()),
            ]),
        );
        let mut defs = def_a;
        defs.extend_from_slice(&def_b);
        let model_dat = build_model_dat(&[(0x01F9, &tlv(0x1770, &tlv(0x1771, &defs)))]);
        let (model, losses) = decode_vff_model(&[("model.dat", &model_dat)]);
        assert_eq!(model.definitions.len(), 3);
        assert!(model
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::CycleSkipped));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::DefinitionCycle.matches(n)));
        let total_insts: usize = model.definitions.iter().map(|d| d.instances.len()).sum();
        assert_eq!(total_insts, 1);
    }

    #[test]
    fn reports_malformed_material_xml_and_missing_texture() {
        let mats_sec = tlv(
            0x30D4,
            &tlv(
                0x30D5,
                &tlv(
                    0x32C8,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(10))),
                        (0x32CC, b"Broken".to_vec()),
                    ]),
                ),
            ),
        );
        let model_dat = build_model_dat(&[(0x01F7, &mats_sec)]);
        let (_, xml_losses) = decode_vff_model(&[
            ("materials/Broken/material.xml", b"<materialDocument"),
            ("model.dat", &model_dat),
        ]);
        assert!(xml_losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::MaterialXmlUnreadable.matches(n)));

        let tex_xml = br#"<materialDocument><mat:material xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material" name="MissingTex"><mat:texture textureFilename="gone.png"/></mat:material></materialDocument>"#;
        let (_, tex_losses) = decode_vff_model(&[
            ("materials/MissingTex/material.xml", tex_xml),
            (
                "model.dat",
                &build_model_dat(&[(
                    0x01F7,
                    &tlv(
                        0x30D4,
                        &tlv(
                            0x30D5,
                            &tlv(
                                0x32C8,
                                &tlv_many(&[
                                    (0x05DC, tlv(0x05DE, &var_id(10))),
                                    (0x32CC, b"MissingTex".to_vec()),
                                ]),
                            ),
                        ),
                    ),
                )]),
            ),
        ]);
        assert!(tex_losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::TextureUnreadable.matches(n)));
    }

    #[test]
    fn skips_face_without_outer_loop_and_fixes_closed_curves_and_merging() {
        let verts = tlv_many(&[
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(1))),
                    (0x09C5, f64s(&[0.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(2))),
                    (0x09C5, f64s(&[1.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(3))),
                    (0x09C5, f64s(&[0.0, 1.0, 0.0])),
                ]),
            ),
        ]);
        let edges = tlv_many(&[
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(4)))),
                    (0x0BB9, var_id(1)),
                    (0x0BBA, var_id(2)),
                    (0x0BBB, var_id(30)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(5)))),
                    (0x0BB9, var_id(2)),
                    (0x0BBA, var_id(3)),
                    (0x0BBB, var_id(30)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(6)))),
                    (0x0BB9, var_id(1)),
                    (0x0BBA, var_id(2)),
                    (0x0BBB, var_id(31)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(7)))),
                    (0x0BB9, var_id(2)),
                    (0x0BBA, var_id(3)),
                    (0x0BBB, var_id(31)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(8)))),
                    (0x0BB9, var_id(3)),
                    (0x0BBA, var_id(1)),
                    (0x0BBB, var_id(31)),
                ]),
            ),
        ]);
        let curves = tlv_many(&[
            (
                0x4A38,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(30))),
                    (0x4A39, 2_u32.to_le_bytes().to_vec()),
                    (0x4A3A, vec![1]),
                    (0x4A3B, var_id(4)),
                    (0x4A3C, var_id(5)),
                ]),
            ),
            (
                0x4A38,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(31))),
                    (0x4A39, 3_u32.to_le_bytes().to_vec()),
                    (0x4A3B, var_id(6)),
                    (0x4A3C, var_id(8)),
                ]),
            ),
        ]);
        // Outer loop references missing edge 999; inner loop references valid edge 4.
        let bad_outer_loop = tlv(
            0x1194,
            &tlv(0x1195, &tlv(0x0FA0, &tlv(0x0FA1, &var_id(999)))),
        );
        let valid_inner_loop = tlv(0x1194, &tlv(0x1195, &tlv(0x0FA0, &tlv(0x0FA1, &var_id(4)))));
        let mut loops_payload = bad_outer_loop;
        loops_payload.extend_from_slice(&valid_inner_loop);
        let face = tlv(
            0x0DAC,
            &tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(9)))),
                (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
                (0x0DAE, loops_payload),
            ]),
        );
        let entities = tlv(
            0x1388,
            &tlv_many(&[
                (0x1389, verts),
                (0x138A, edges),
                (0x138B, face),
                (0x1396, curves),
            ]),
        );
        // Material with binary dict "Bin" and XML dicts "Bin" (dup) + "Xml" (new).
        let bin_attrs = tlv(
            0x36B1,
            &tlv(
                0x36B2,
                &tlv(
                    0x36B3,
                    &tlv_many(&[
                        (0x36B4, b"Bin".to_vec()),
                        (
                            0x36B5,
                            tlv_many(&[
                                (0x36B6, b"k".to_vec()),
                                (0x38A4, tlv(0x38AD, b"from-bin")),
                            ]),
                        ),
                    ]),
                ),
            ),
        );
        let mats = tlv(
            0x30D4,
            &tlv_many(&[
                (
                    0x30D5,
                    tlv(
                        0x32C8,
                        &tlv_many(&[
                            (
                                0x05DC,
                                tlv_many(&[(0x05DE, var_id(10)), (0x05DD, bin_attrs)]),
                            ),
                            (0x32CC, b"MergeMat".to_vec()),
                        ]),
                    ),
                ),
                (0x30D6, var_id(10)),
            ]),
        );
        let mat_xml = br#"<materialDocument><mat:material xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material" name="MergeMat" xmlns:n0="http://sketchup.google.com/schemas/1.0/types"><mat:texture textureFilename="..dot.bmp"><mat:images><mat:image path="./..dot.bmp"/></mat:images></mat:texture><n0:AttributeDictionaries><n0:AttributeDictionary name="Bin"><n0:Attribute key="k" type="10">from-xml</n0:Attribute></n0:AttributeDictionary><n0:AttributeDictionary name="Xml"><n0:Attribute key="v" type="4">7</n0:Attribute></n0:AttributeDictionary></n0:AttributeDictionaries></mat:material></materialDocument>"#;
        // Two folders claiming the same layer 11; scene 50 active.
        let layers = tlv(
            0x3A98,
            &tlv_many(&[
                (
                    0x3A99,
                    tlv(
                        0x3C8C,
                        &tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(11))), (0x3C8D, b"L".to_vec())]),
                    ),
                ),
                (
                    0x3A9B,
                    tlv_many(&[
                        (
                            0x3E80,
                            tlv_many(&[(0x3E81, b"F1".to_vec()), (0x3E84, vec![1, 11])]),
                        ),
                        (
                            0x3E80,
                            tlv_many(&[(0x3E81, b"F2".to_vec()), (0x3E84, vec![1, 11])]),
                        ),
                    ]),
                ),
            ]),
        );
        let pages = tlv(
            0x6D60,
            &tlv_many(&[
                (
                    0x6D61,
                    tlv(
                        0x7148,
                        &tlv(0x6F54, &tlv(0x05DC, &tlv(0x05DE, &var_id(50)))),
                    ),
                ),
                (0x6D62, var_id(50)),
            ]),
        );
        let model_dat = build_model_dat(&[
            (0x01F6, &entities),
            (0x01F7, &mats),
            (0x01F8, &layers),
            (0x0207, &pages),
        ]);
        let png = crate::test_support::minimal_png();
        let (model, losses) = decode_vff_model(&[
            ("materials/MergeMat/material.xml", mat_xml),
            ("materials/MergeMat/..dot.bmp", &png),
            ("model.dat", &model_dat),
        ]);
        let root = model.root().unwrap();
        assert!(
            root.faces.is_empty(),
            "face with missing outer loop dropped"
        );
        assert_eq!(root.curves.len(), 2);
        assert_eq!(root.curves[0].edges.len, 2, "2-edge open curve");
        assert_eq!(root.curves[1].edges.len, 3, "3-edge triangle curve");
        assert_eq!(model.active_scene, Some(crate::model::SceneIdx(0)));
        let tex = model.materials[0].texture.as_ref().unwrap();
        assert_eq!(
            tex.member_path.as_deref(),
            Some("materials/MergeMat/..dot.bmp")
        );
        assert_eq!(tex.mime.as_deref(), Some("image/png"));
        let dicts = model.dicts(model.materials[0].attr_dicts);
        assert_eq!(dicts.len(), 2);
        assert_eq!(dicts[0].name, "Bin");
        assert_eq!(dicts[1].name, "Xml");
        assert_eq!(
            model.layers[0].folder,
            Some(crate::model::LayerFolderIdx(0))
        );
        assert_eq!(
            model.layer_folders[0].layers,
            vec![crate::model::LayerIdx(0)]
        );
        assert!(model.layer_folders[1].layers.is_empty());
        assert!(model
            .diagnostics
            .iter()
            .any(|d| d.kind == DiagnosticKind::MalformedRecord));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::DanglingReference.matches(n)));
        assert!(losses
            .iter()
            .any(|n| crate::loss::SkpLossCode::RecordUnsupported.matches(n)
                && n.message.contains("0x4a3a")));
    }

    #[test]
    fn technical_tags_emit_no_loss_and_unmapped_tags_aggregate_once() {
        let meta = build_meta_dat("25.0.571", 25, 0, 1, 17, "Inches", None, None);
        let empty_conn = [
            0xFC, 0x53, 0x06, 0x00, 0x00, 0x00, 0xFE, 0x53, 0x00, 0x00, 0x00, 0x00,
        ];
        let text_rec = tlv(
            0x55F0,
            &tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(1)))),
                (0x55F4, tlv(0x5208, &tlv(0x520C, &empty_conn))),
                (0x55FF, Vec::new()),
            ]),
        );
        let defc = tlv(
            0x1388,
            &tlv_many(&[
                (0x138E, vec![1, 1]),
                (0x139B, vec![0; 12]),
                (0x139E, Vec::new()),
                (0x1398, text_rec),
            ]),
        );
        let ro = tlv(
            0x733C,
            &tlv_many(&[(0x733E, vec![0]), (0x733F, vec![1]), (0x733E, vec![0])]),
        );
        let model_dat = build_model_dat(&[
            (0x0063, &[0, 0, 0, 0]),
            (0x01F5, &tlv(0x03E8, &tlv(0x03E9, &var_id(10)))),
            (0x01F6, &defc),
            (0x01FB, &ro),
            (0x020A, b"meta/meta.dat"),
            (0x020F, &[0, 0, 0, 0]),
            (0x0210, &[0; 12]),
            (0x0211, &[0; 12]),
            (0x0213, &[0; 12]),
            (0x0214, &[0]),
            (0x0215, &[0; 6]),
            (0x0218, &[0; 6]),
        ]);
        let (_model, losses) =
            decode_vff_model(&[("meta/meta.dat", &meta), ("model.dat", &model_dat)]);
        let ro_losses: Vec<_> = losses
            .iter()
            .filter(|n| crate::loss::SkpLossCode::RecordUnsupported.matches(n))
            .collect();
        assert_eq!(
            ro_losses.len(),
            1,
            "expected one grouped RO loss: {losses:?}"
        );
        assert!(ro_losses[0].message.contains("3 record(s) across 2 tag(s)"));
    }
}

mod public_decode_regression_tests {
    use std::io::Cursor;

    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::assets::AssetContent;
    use cadmpeg_ir::codec::{Codec, DecodeOptions};

    use super::super::{model::VffBuilder, MAX_UNKNOWN_TLV_RECORDS, MAX_UNMAPPED_TAG_KINDS};
    use crate::loss::SkpLossCode;
    use crate::test_support::{
        build_meta_dat, build_model_dat, build_vff_skp, minimal_png, push_tlv,
    };
    use crate::SkpCodec;

    fn tlv(tag: u16, payload: &[u8]) -> Vec<u8> {
        let mut out = Vec::with_capacity(6 + payload.len());
        push_tlv(&mut out, tag, payload);
        out
    }

    fn tlv_many(items: &[(u16, Vec<u8>)]) -> Vec<u8> {
        let mut out = Vec::new();
        for (tag, payload) in items {
            push_tlv(&mut out, *tag, payload);
        }
        out
    }

    fn var_id(id: u64) -> Vec<u8> {
        let raw = id.to_le_bytes();
        let end = raw.iter().rposition(|&b| b != 0).map_or(1, |i| i + 1);
        raw[..end].to_vec()
    }

    fn f64s(vals: &[f64]) -> Vec<u8> {
        let mut out = Vec::with_capacity(vals.len() * 8);
        for v in vals {
            out.extend_from_slice(&v.to_le_bytes());
        }
        out
    }

    fn triangle_entities_tlv() -> Vec<u8> {
        let verts = tlv_many(&[
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(1))),
                    (0x09C5, f64s(&[0.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(2))),
                    (0x09C5, f64s(&[4.0, 0.0, 0.0])),
                ]),
            ),
            (
                0x09C4,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(3))),
                    (0x09C5, f64s(&[0.0, 3.0, 0.0])),
                ]),
            ),
        ]);
        let edges = tlv_many(&[
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(4)))),
                    (0x0BB9, var_id(1)),
                    (0x0BBA, var_id(2)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(5)))),
                    (0x0BB9, var_id(2)),
                    (0x0BBA, var_id(3)),
                ]),
            ),
            (
                0x0BB8,
                tlv_many(&[
                    (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(6)))),
                    (0x0BB9, var_id(3)),
                    (0x0BBA, var_id(1)),
                ]),
            ),
        ]);
        let uses = tlv_many(&[
            (0x0FA0, tlv_many(&[(0x0FA1, var_id(4)), (0x0FA2, vec![0])])),
            (0x0FA0, tlv_many(&[(0x0FA1, var_id(5)), (0x0FA2, vec![0])])),
            (0x0FA0, tlv_many(&[(0x0FA1, var_id(6)), (0x0FA2, vec![0])])),
        ]);
        let face = tlv(
            0x0DAC,
            &tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(7)))),
                (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
                (0x0DAE, tlv(0x1194, &tlv(0x1195, &uses))),
            ]),
        );
        tlv(
            0x1388,
            &tlv_many(&[(0x1389, verts), (0x138A, edges), (0x138B, face)]),
        )
    }

    fn basic_meta() -> Vec<u8> {
        build_meta_dat("24.0.100", 24, 0, 1, 16, "Inches", None, None)
    }

    #[test]
    fn unknown_tags_past_cap_do_not_abort_later_entities_or_ro_fields() {
        let meta = basic_meta();
        let overflow = 25_u64;
        let mut defc_body = Vec::new();
        for _ in 0..(MAX_UNKNOWN_TLV_RECORDS + usize::try_from(overflow).unwrap()) {
            push_tlv(&mut defc_body, 0x7FF0, &[]);
        }
        let tri_tlv = triangle_entities_tlv();
        let mut cursor = cadmpeg_core::decode::View::over_retained(&tri_tlv);
        let (_tag, tri_inner) = super::super::tlv::next_tlv(&mut cursor).unwrap().unwrap();
        defc_body.extend_from_slice(tri_inner.window());
        let entities = tlv(0x1388, &defc_body);
        let model_dat = build_model_dat(&[(0x01F6, &entities)]);

        let bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &model_dat)],
        );
        let decoded = SkpCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("decode succeeds past unknown tag cap");
        assert_eq!(
            decoded.ir().geometry.faces.len(),
            1,
            "geometry section after >4096 unknown root tags must still decode"
        );
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|n| SkpLossCode::ModelScanCapped.matches(n)));
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|n| SkpLossCode::RecordUnsupported.matches(n) && n.count == Some(overflow)));

        // Rendering options with >4096 unknown tags followed by display_color_by_layer = 1.
        let mut ro_body = Vec::new();
        for _ in 0..(MAX_UNKNOWN_TLV_RECORDS + 10) {
            push_tlv(&mut ro_body, 0x73F0, &[0]);
        }
        push_tlv(&mut ro_body, 0x7347, &[1]);
        let ro_sec = tlv(0x733C, &ro_body);
        let ro_model = build_model_dat(&[(0x01FB, &ro_sec)]);
        let ro_bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &ro_model)],
        );
        let ro_decoded = SkpCodec
            .decode(&mut Cursor::new(&ro_bytes), &DecodeOptions::default())
            .expect("ro decode succeeds past unknown tag cap");
        assert!(
            ro_decoded
                .report()
                .losses
                .iter()
                .any(|n| SkpLossCode::ColorByTagActive.matches(n)),
            "rendering option flag after >4096 unknown RO tags must still decode"
        );
    }

    #[test]
    fn meta_unmapped_tag_kinds_overflow_emits_summed_loss() {
        let mut body = Vec::new();
        push_tlv(&mut body, 0x0075, b"24.0.100");
        let extra = 5_u64;
        for i in 0..(MAX_UNMAPPED_TAG_KINDS + usize::try_from(extra).unwrap()) {
            let tag = 0x7000_u16 + u16::try_from(i).unwrap();
            push_tlv(&mut body, tag, &[1]);
        }
        let meta = tlv(0x0064, &body);
        let model_dat = build_model_dat(&[]);
        let bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &model_dat)],
        );
        let decoded = SkpCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("meta overflow decodes");
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|n| SkpLossCode::RecordUnsupported.matches(n) && n.count == Some(extra)));
    }

    #[test]
    fn uv_mapping_samples_charged_atomically_and_rolled_back_on_overflow() {
        let mut pins = Vec::new();
        for i in 0..80_u32 {
            let f = f64::from(i);
            push_tlv(
                &mut pins,
                0x2718,
                &tlv_many(&[(0x2719, f64s(&[f, 0.0])), (0x271A, f64s(&[f, 1.0]))]),
            );
        }
        let uv_rec = tlv(
            0x2710,
            &tlv(
                0x2711,
                &tlv(
                    0x2713,
                    &tlv_many(&[(0x2714, 1_u32.to_le_bytes().to_vec()), (0x2717, pins)]),
                ),
            ),
        );
        let arena = DecodeArena::new();
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = 512;
        let (ctx, view) = DecodeContext::from_root_bytes(&uv_rec, &arena, &policy).unwrap();
        let before = ctx.retained_bytes_available();
        let mut builder = VffBuilder::new(crate::model::SkpModel::new(
            crate::model::ModelMetadata::new(crate::model::SkpFamily::Vff, "24.0.100"),
        ));
        let mut out = [None, None];
        let mut cursor = view;
        let (_, payload) = super::super::tlv::next_tlv(&mut cursor).unwrap().unwrap();
        builder
            .parse_face_uv_record(&ctx, payload, 1, &mut out)
            .expect("over-budget UV record is isolated");
        assert!(
            out[0].is_none(),
            "truncated UV sample list must not be emitted"
        );
        assert_eq!(
            ctx.retained_bytes_available(),
            before,
            "rolled-back UV sample charges must not leak session budget"
        );
        assert!(builder
            .model
            .diagnostics
            .iter()
            .any(|d| d.kind == crate::model::DiagnosticKind::ResourceSkipped));

        // Public decode with the same oversized pin list under tight retained-byte cap.
        let attrs = tlv(0x36B1, &tlv(0x36B2, &uv_rec));
        let face = tlv(
            0x0DAC,
            &tlv_many(&[
                (
                    0x07D0,
                    tlv(0x05DC, &tlv_many(&[(0x05DE, var_id(7)), (0x05DD, attrs)])),
                ),
                (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
            ]),
        );
        let model_dat = build_model_dat(&[(0x01F6, &tlv(0x1388, &tlv(0x138B, &face)))]);
        let meta = basic_meta();
        let bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &model_dat)],
        );
        let mut pub_policy = DecodePolicy::service();
        pub_policy.limits.max_retained_bytes = 2_048;
        let decoded = SkpCodec
            .decode(
                &mut Cursor::new(&bytes),
                &DecodeOptions {
                    policy: pub_policy,
                    ..DecodeOptions::default()
                },
            )
            .expect("public decode isolates oversized UV mapping");
        assert!(decoded
            .report()
            .losses
            .iter()
            .any(|n| SkpLossCode::RecordMalformed.matches(n)));
    }

    #[test]
    fn small_nonempty_watermark_section_reports_unsupported_loss() {
        let meta = basic_meta();
        // Empty watermark manager (22 bytes: 0x2CEC -> empty 0x2CED + zero 0x2CEE).
        let empty_wm = tlv(
            0x2CEC,
            &tlv_many(&[(0x2CED, Vec::new()), (0x2CEE, vec![0; 4])]),
        );
        let empty_model = build_model_dat(&[(0x0203, &empty_wm)]);
        let empty_bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &empty_model)],
        );
        let empty_decoded = SkpCodec
            .decode(&mut Cursor::new(&empty_bytes), &DecodeOptions::default())
            .expect("empty watermark decodes");
        assert!(
            !empty_decoded
                .report()
                .losses
                .iter()
                .any(|n| SkpLossCode::RecordUnsupported.matches(n)),
            "empty watermark manager must emit no unsupported loss: {:?}",
            empty_decoded.report().losses
        );

        // Non-empty 12-byte payload (<= 22 B) must NOT be dropped silently.
        let bad_wm = [1_u8, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        let bad_model = build_model_dat(&[(0x0203, &bad_wm)]);
        let bad_bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &bad_model)],
        );
        let bad_decoded = SkpCodec
            .decode(&mut Cursor::new(&bad_bytes), &DecodeOptions::default())
            .expect("nonempty small watermark decodes");
        assert!(
            bad_decoded
                .report()
                .losses
                .iter()
                .any(|n| SkpLossCode::RecordUnsupported.matches(n) && n.message.contains("0x0203")),
            "small non-empty 0x0203 must report RecordUnsupported"
        );
    }

    #[test]
    fn empty_polyline_container_emits_no_loss_and_counts_items_accurately() {
        let meta = basic_meta();
        let empty_model = build_model_dat(&[(0x01F6, &tlv(0x1388, &tlv(0x1395, &[])))]);
        let empty_bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &empty_model)],
        );
        let empty_decoded = SkpCodec
            .decode(&mut Cursor::new(&empty_bytes), &DecodeOptions::default())
            .expect("empty polyline container decodes");
        assert!(
            !empty_decoded
                .report()
                .losses
                .iter()
                .any(|n| SkpLossCode::PolylineSkipped.matches(n)),
            "empty 0x1395 must not fabricate a skipped polyline"
        );

        let two_items = tlv_many(&[(0x4844, Vec::new()), (0x4844, Vec::new())]);
        let two_model = build_model_dat(&[(0x01F6, &tlv(0x1388, &tlv(0x1395, &two_items)))]);
        let two_bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &two_model)],
        );
        let two_decoded = SkpCodec
            .decode(&mut Cursor::new(&two_bytes), &DecodeOptions::default())
            .expect("two-item polyline container decodes");
        assert!(two_decoded
            .report()
            .losses
            .iter()
            .any(|n| SkpLossCode::PolylineSkipped.matches(n) && n.count == Some(2)));

        let weird_model = build_model_dat(&[(0x01F6, &tlv(0x1388, &tlv(0x1395, &[0xAA, 0xBB])))]);
        let weird_bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &weird_model)],
        );
        let weird_decoded = SkpCodec
            .decode(&mut Cursor::new(&weird_bytes), &DecodeOptions::default())
            .expect("unrecognized polyline payload decodes");
        assert!(weird_decoded
            .report()
            .losses
            .iter()
            .any(|n| SkpLossCode::RecordUnsupported.matches(n) && n.message.contains("0x1395")));
    }

    #[test]
    fn over_budget_texture_reports_texture_over_budget_not_unreadable() {
        let meta = basic_meta();
        let mut big_png = minimal_png();
        big_png.resize(8_192, 0x42);
        let mat_xml = br#"<materialDocument><mat:material xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material" name="BigTex" type="1" hasTexture="1"><mat:texture textureFilename="big.png" xScale="10" yScale="10"/></mat:material></materialDocument>"#;
        let mats_sec = tlv(
            0x30D4,
            &tlv(
                0x30D5,
                &tlv(
                    0x32C8,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(10))),
                        (0x32CC, b"BigTex".to_vec()),
                    ]),
                ),
            ),
        );
        let model_dat = build_model_dat(&[(0x01F7, &mats_sec)]);
        let bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[
                ("meta/meta.dat", &meta),
                ("materials/BigTex/material.xml", mat_xml),
                ("materials/BigTex/big.png", &big_png),
                ("model.dat", &model_dat),
            ],
        );
        let mut policy = DecodePolicy::service();
        policy.limits.max_retained_bytes = 4_096;
        let decoded = SkpCodec
            .decode(
                &mut Cursor::new(&bytes),
                &DecodeOptions {
                    policy,
                    ..DecodeOptions::default()
                },
            )
            .expect("over-budget texture decodes cleanly");
        assert!(
            decoded
                .report()
                .losses
                .iter()
                .any(|n| SkpLossCode::TextureOverBudget.matches(n)),
            "expected TextureOverBudget, got {:?}",
            decoded.report().losses
        );
        assert!(
            !decoded
                .report()
                .losses
                .iter()
                .any(|n| SkpLossCode::TextureUnreadable.matches(n)),
            "over-budget texture must not be mislabeled TextureUnreadable"
        );
    }

    #[test]
    fn named_style_ending_with_underscore_one_not_stolen_as_working_style() {
        let meta = basic_meta();
        let clean_xml = br#"<styleDocument><sty:style xmlns:sty="http://sketchup.google.com/schemas/sketchup/1.0/style" xmlns:t="http://sketchup.google.com/schemas/1.0/types" name="Clean"><sty:item id="7011"><t:variant type="7">0</t:variant></sty:item></sty:style></styleDocument>"#;
        let draft_xml = br#"<styleDocument><sty:style xmlns:sty="http://sketchup.google.com/schemas/sketchup/1.0/style" xmlns:t="http://sketchup.google.com/schemas/1.0/types" name="Draft_1"><sty:item id="7011"><t:variant type="7">1</t:variant></sty:item></sty:style></styleDocument>"#;
        let style_list = tlv_many(&[
            (
                0x6B6C,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(1))),
                    (0x6B6F, b"Clean".to_vec()),
                ]),
            ),
            (
                0x6B6C,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(2))),
                    (0x6B6F, b"Draft_1".to_vec()),
                ]),
            ),
        ]);
        let style_sec = tlv(
            0x6978,
            &tlv_many(&[(0x6979, style_list), (0x697A, var_id(1))]),
        );
        let model_dat = build_model_dat(&[(0x0206, &style_sec)]);
        let bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[
                ("meta/meta.dat", &meta),
                ("styles/Clean/style.xml", clean_xml),
                ("styles/Draft_1/style.xml", draft_xml),
                ("model.dat", &model_dat),
            ],
        );
        let decoded = SkpCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("styles decode cleanly");
        assert!(
            !decoded
                .report()
                .losses
                .iter()
                .any(|n| SkpLossCode::ColorByTagActive.matches(n)),
            "saved style named Draft_1 must not override selected Clean style"
        );
    }

    #[test]
    fn zero_and_vertical_north_vectors_omit_north_angle() {
        let meta = basic_meta();
        for vec in [[0.0, 0.0, 0.0], [0.0, 0.0, 1.0], [f64::NAN, 0.0, 0.0]] {
            let shadows = tlv(0x6590, &tlv(0x6598, &f64s(&vec)));
            let model_dat = build_model_dat(&[(0x0204, &shadows)]);
            let bytes = build_vff_skp(
                "24.0.100",
                1,
                16,
                &[("meta/meta.dat", &meta), ("model.dat", &model_dat)],
            );
            let decoded = SkpCodec
                .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
                .expect("shadows decode cleanly");
            assert!(
                !decoded
                    .ir()
                    .model
                    .attributes
                    .iter()
                    .any(|a| a.name == "skp.location.north_angle_deg"),
                "degenerate north vector {vec:?} must not emit north_angle_deg"
            );
        }
    }

    #[test]
    fn owned_deflate_texture_bytes_are_embedded_without_loss() {
        let meta = basic_meta();
        let png = minimal_png();
        let mat_xml = br#"<materialDocument><mat:material xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material" name="Tile" type="1" hasTexture="1"><mat:texture textureFilename="tile.png" xScale="12" yScale="12"/></mat:material></materialDocument>"#;
        let mats_sec = tlv(
            0x30D4,
            &tlv(
                0x30D5,
                &tlv(
                    0x32C8,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(10))),
                        (0x32CC, b"Tile".to_vec()),
                    ]),
                ),
            ),
        );
        let model_dat = build_model_dat(&[(0x01F7, &mats_sec)]);
        let bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[
                ("meta/meta.dat", &meta),
                ("materials/Tile/material.xml", mat_xml),
                ("materials/Tile/tile.png", &png),
                ("model.dat", &model_dat),
            ],
        );
        let decoded = SkpCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("deflated texture decodes cleanly");
        assert!(decoded
            .ir()
            .model
            .assets
            .iter()
            .any(|asset| matches!(&asset.content, AssetContent::Embedded { data } if data.as_bytes() == png.as_slice())));
        assert!(!decoded
            .report()
            .losses
            .iter()
            .any(|n| SkpLossCode::TextureUnreadable.matches(n)
                || SkpLossCode::TextureOverBudget.matches(n)));
    }

    #[test]
    fn always_present_native_vff_tags_emit_one_info_summary() {
        let mut meta_body = Vec::new();
        push_tlv(&mut meta_body, 0x0075, b"24.0.100");
        push_tlv(&mut meta_body, 0x0070, &[1]);
        let meta = tlv(0x0064, &meta_body);
        let ro = tlv(
            0x733C,
            &tlv_many(&[(0x733E, vec![0]), (0x733F, vec![1]), (0x733E, vec![0])]),
        );
        let model_dat = build_model_dat(&[
            (0x01FB, &ro),
            (0x020C, &[1]),
            (0x020D, &1_u32.to_le_bytes()),
        ]);
        let bytes = build_vff_skp(
            "24.0.100",
            1,
            16,
            &[("meta/meta.dat", &meta), ("model.dat", &model_dat)],
        );
        let decoded = SkpCodec
            .decode(&mut Cursor::new(&bytes), &DecodeOptions::default())
            .expect("decodes always-present native tags");
        let unsupported: Vec<_> = decoded
            .report()
            .losses
            .iter()
            .filter(|n| SkpLossCode::RecordUnsupported.matches(n))
            .collect();
        assert_eq!(
            unsupported.len(),
            1,
            "expected one summed loss: {unsupported:?}"
        );
        assert_eq!(unsupported[0].severity, cadmpeg_ir::report::Severity::Info);
        assert_eq!(unsupported[0].count, Some(6));
    }

    #[test]
    fn read_var_le_u64_decodes_all_valid_widths_and_rejects_invalid() {
        use super::super::tlv::read_var_le_u64;
        assert_eq!(read_var_le_u64(&[]), None);
        assert_eq!(read_var_le_u64(&[0x42]), Some(0x42));
        assert_eq!(
            read_var_le_u64(&[0x01, 0x02, 0x03, 0x04, 0x05, 0x06, 0x07, 0x08]),
            Some(0x0807_0605_0403_0201)
        );
        assert_eq!(read_var_le_u64(&[0_u8; 9]), None);
    }
}
