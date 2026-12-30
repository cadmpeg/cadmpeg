// SPDX-License-Identifier: Apache-2.0
//! Golden inspect and decode snapshots over synthetic `.skp` inputs built in code.

use cadmpeg_test_support::golden::{decode_snapshot, inspect_snapshot, Branch, Harness};

use crate::classic::tests::build_synthetic_v20_triangle;
use crate::test_support::{build_meta_dat, build_model_dat, build_vff_skp, minimal_png, push_tlv};
use crate::SkpCodec;

const REGENERATE: &str = "UPDATE_GOLDEN=1 cargo test -p cadmpeg-codec-skp golden";

fn harness() -> Harness {
    Harness::new(env!("CARGO_MANIFEST_DIR"), "skp", REGENERATE)
}

fn branches() -> [Branch; 2] {
    [
        Branch::named("inspect", |bytes| inspect_snapshot(&SkpCodec, bytes)),
        Branch::named("decode", |bytes| decode_snapshot(&SkpCodec, bytes)),
    ]
}

fn inputs() -> Vec<(String, Vec<u8>)> {
    vec![
        (
            "vff_minimal_meta_preview".to_owned(),
            vff_minimal_meta_preview(),
        ),
        (
            "vff_geometry_structure_and_attrs".to_owned(),
            vff_geometry_structure_and_attrs(),
        ),
        (
            "vff_looks_notes_and_datums".to_owned(),
            vff_looks_notes_and_datums(),
        ),
        ("classic_v20_triangle".to_owned(), classic_v20_triangle()),
        (
            "classic_v20_truncated_salvage".to_owned(),
            classic_v20_truncated_salvage(),
        ),
        ("invalid_wrong_format".to_owned(), invalid_wrong_format()),
    ]
}

#[test]
fn golden_snapshots_hold() {
    harness().check_inputs(&inputs(), &branches());
}

#[test]
fn golden_output_is_deterministic() {
    harness().check_determinism_inputs(&inputs(), &branches());
}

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
    id.to_le_bytes().to_vec()
}

fn f64s(vals: &[f64]) -> Vec<u8> {
    let mut out = Vec::with_capacity(vals.len() * 8);
    for v in vals {
        out.extend_from_slice(&v.to_le_bytes());
    }
    out
}

fn vff_minimal_meta_preview() -> Vec<u8> {
    let meta = build_meta_dat(
        "23.2.0",
        23,
        3,
        1,
        13,
        "Meter",
        Some("meta/preview_thumbnail.png"),
        Some(("Synthetic Client", 1_700_000_000)),
    );
    let model = build_model_dat(&[]);
    let png = minimal_png();
    build_vff_skp(
        "23.2.0",
        1,
        13,
        &[
            ("meta/meta.dat", &meta),
            ("meta/preview_thumbnail.png", &png),
            ("model.dat", &model),
        ],
    )
}

fn vff_geometry_structure_and_attrs() -> Vec<u8> {
    let meta = build_meta_dat("24.0.0", 24, 0, 1, 15, "Millimeter", None, None);
    let comp_verts = tlv_many(&[
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(101))),
                (0x09C5, f64s(&[0.0, 0.0, 0.0])),
            ]),
        ),
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(102))),
                (0x09C5, f64s(&[2.0, 0.0, 0.0])),
            ]),
        ),
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(103))),
                (0x09C5, f64s(&[0.0, 3.0, 0.0])),
            ]),
        ),
    ]);
    let comp_edges = tlv_many(&[
        (
            0x0BB8,
            tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(111)))),
                (0x0BB9, var_id(101)),
                (0x0BBA, var_id(102)),
            ]),
        ),
        (
            0x0BB8,
            tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(112)))),
                (0x0BB9, var_id(102)),
                (0x0BBA, var_id(103)),
            ]),
        ),
        (
            0x0BB8,
            tlv_many(&[
                (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(113)))),
                (0x0BB9, var_id(103)),
                (0x0BBA, var_id(101)),
            ]),
        ),
    ]);
    let comp_uses = tlv_many(&[
        (0x0FA0, tlv(0x0FA1, &var_id(111))),
        (0x0FA0, tlv(0x0FA1, &var_id(112))),
        (0x0FA0, tlv(0x0FA1, &var_id(113))),
    ]);
    let comp_face = tlv(
        0x0DAC,
        &tlv_many(&[
            (
                0x07D0,
                tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(121))), (0x07D2, var_id(201))]),
            ),
            (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
            (0x0DAE, tlv(0x1194, &tlv(0x1195, &comp_uses))),
        ]),
    );
    let comp_def = tlv(
        0x1770,
        &tlv(
            0x1771,
            &tlv(
                0x157C,
                &tlv_many(&[
                    (0x157E, b"Bracket".to_vec()),
                    (
                        0x1388,
                        tlv_many(&[
                            (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(130)))),
                            (0x1389, comp_verts),
                            (0x138A, comp_edges),
                            (0x138B, comp_face),
                        ]),
                    ),
                ]),
            ),
        ),
    );
    let attr_dict = tlv(
        0x36B2,
        &tlv(
            0x36B3,
            &tlv_many(&[
                (0x36B4, b"PartInfo".to_vec()),
                (
                    0x36B5,
                    tlv_many(&[(0x36B6, b"code".to_vec()), (0x38A4, tlv(0x38AD, b"A-10"))]),
                ),
            ]),
        ),
    );
    let inst = tlv(
        0x1964,
        &tlv_many(&[
            (
                0x07D0,
                tlv(
                    0x05DC,
                    &tlv_many(&[(0x05DE, var_id(140)), (0x05DD, tlv(0x36B1, &attr_dict))]),
                ),
            ),
            (0x1965, b"Bracket#1".to_vec()),
            (
                0x1966,
                f64s(&[
                    1.0, 0.0, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 10.0, 0.0, 0.0, 1.0,
                ]),
            ),
            (0x1967, var_id(130)),
        ]),
    );
    let folder = tlv(
        0x3E80,
        &tlv_many(&[
            (0x05DC, tlv(0x05DE, &var_id(210))),
            (0x3E81, b"Frame".to_vec()),
            (0x3E82, vec![0]),
            (0x3E84, {
                let mut v = vec![8_u8];
                v.extend_from_slice(&var_id(201));
                v
            }),
        ]),
    );
    let layers = tlv(
        0x3A98,
        &tlv_many(&[
            (
                0x3A99,
                tlv(
                    0x3C8C,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(201))),
                        (0x3C8D, b"SteelTag".to_vec()),
                        (0x3C8E, vec![0]),
                    ]),
                ),
            ),
            (0x3A9B, folder),
        ]),
    );
    let model = build_model_dat(&[
        (0x01F6, &tlv(0x1388, &tlv(0x138C, &inst))),
        (0x01F8, &layers),
        (0x01F9, &comp_def),
    ]);
    build_vff_skp(
        "24.0.0",
        1,
        15,
        &[("meta/meta.dat", &meta), ("model.dat", &model)],
    )
}

fn vff_looks_notes_and_datums() -> Vec<u8> {
    let png = minimal_png();
    let meta = build_meta_dat("26.0.0", 26, 0, 1, 20, "Inches", None, None);
    let mat_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="Paint" type="1" workflow="1" colorRed="200" colorGreen="80" colorBlue="40" colorizeType="0" trans="0.5" useTrans="1" hasTexture="1">
    <mat:texture textureFilename="tile.png" xScale="10" yScale="10" avgColor="4286611584">
      <mat:images><mat:image id="1" path="./tile.png" file_name="tile.png"/></mat:images>
    </mat:texture>
    <mat:pbrMR xScale="10" yScale="10">
      <mat:enable_roughness>1</mat:enable_roughness>
      <mat:roughnessFactor>0.4</mat:roughnessFactor>
    </mat:pbrMR>
  </mat:material>
</materialDocument>"#;
    let tag_mat_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<materialDocument xmlns:mat="http://sketchup.google.com/schemas/sketchup/1.0/material">
  <mat:material name="Layer_Layer0" type="0" colorRed="120" colorGreen="140" colorBlue="160" trans="0" useTrans="0" hasTexture="0"/>
</materialDocument>"#;
    let style_xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<styleDocument xmlns:sty="http://sketchup.google.com/schemas/sketchup/1.0/style" xmlns:t="http://sketchup.google.com/schemas/sketchup/1.0/types">
  <sty:style name="Default">
    <sty:item id="2002"><t:variant type="4">-1</t:variant></sty:item>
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
                    (0x32CC, b"Paint".to_vec()),
                ]),
            ),
        ),
    );
    let layers_sec = tlv(
        0x3A98,
        &tlv(
            0x3A99,
            &tlv(
                0x3C8C,
                &tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(30))),
                    (0x3C8D, b"Layer0".to_vec()),
                    (0x3C8E, vec![0]),
                    (
                        0x3C8F,
                        tlv(
                            0x32C8,
                            &tlv_many(&[
                                (0x05DC, tlv(0x05DE, &var_id(31))),
                                (0x32CC, b"Layer_Layer0".to_vec()),
                                (0x32CA, vec![1]),
                            ]),
                        ),
                    ),
                ]),
            ),
        ),
    );
    let styles_sec = tlv(
        0x6978,
        &tlv_many(&[
            (
                0x6979,
                tlv(
                    0x6B6C,
                    &tlv_many(&[
                        (0x05DC, tlv(0x05DE, &var_id(20))),
                        (0x6B6F, b"Default".to_vec()),
                    ]),
                ),
            ),
            (0x697A, var_id(20)),
        ]),
    );
    let cam_sec = tlv(
        0x34BC,
        &tlv_many(&[
            (0x34BD, f64s(&[10.0, 0.0, 0.0])),
            (0x34BE, f64s(&[0.0, 0.0, 0.0])),
            (0x34BF, f64s(&[0.0, 0.0, 1.0])),
            (0x34C2, vec![1]),
            (0x34C4, f64s(&[35.0])),
        ]),
    );
    let verts = tlv_many(&[
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(1))),
                (0x09C5, f64s(&[5.0, 0.0, 0.0])),
            ]),
        ),
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(2))),
                (0x09C5, f64s(&[0.0, 5.0, 0.0])),
            ]),
        ),
        (
            0x09C4,
            tlv_many(&[
                (0x05DC, tlv(0x05DE, &var_id(3))),
                (0x09C5, f64s(&[0.0, 0.0, 0.0])),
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
                (0x0BBB, var_id(9)),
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
        (0x0FA0, tlv(0x0FA1, &var_id(4))),
        (0x0FA0, tlv(0x0FA1, &var_id(5))),
        (0x0FA0, tlv(0x0FA1, &var_id(6))),
    ]);
    let face = tlv(
        0x0DAC,
        &tlv_many(&[
            (
                0x07D0,
                tlv_many(&[(0x05DC, tlv(0x05DE, &var_id(7))), (0x07D1, var_id(10))]),
            ),
            (0x0DAD, f64s(&[0.0, 0.0, 1.0, 0.0])),
            (0x0DAE, tlv(0x1194, &tlv(0x1195, &uses))),
        ]),
    );
    let arc = tlv(
        0x4C2C,
        &tlv_many(&[
            (
                0x4A38,
                tlv_many(&[
                    (0x05DC, tlv(0x05DE, &var_id(9))),
                    (0x4A39, 4_u32.to_le_bytes().to_vec()),
                ]),
            ),
            (
                0x4C2D,
                f64s(&[
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    0.0,
                    1.0,
                    0.0,
                    0.0,
                    0.0,
                    1.0,
                    0.0,
                    5.0,
                    0.0,
                    std::f64::consts::FRAC_PI_2,
                ]),
            ),
        ]),
    );
    let rad_dim = tlv(
        0x5DC0,
        &tlv_many(&[
            (0x59D8, tlv(0x07D0, &tlv(0x05DC, &tlv(0x05DE, &var_id(50))))),
            (0x5DC1, var_id(4)),
            (0x5DC3, f64s(&[0.5])),
            (0x5DC4, f64s(&[1.25])),
            (0x5DC5, vec![0]),
        ]),
    );
    let guide_pt = tlv(
        0x426C,
        &tlv_many(&[
            (0x07D0, tlv(0x05DC, &tlv(0x05DE, &var_id(60)))),
            (0x426D, f64s(&[1.0, 2.0, 3.0])),
            (0x426E, f64s(&[0.0, 0.0, 0.0])),
            (0x426F, vec![1]),
        ]),
    );
    let entities = tlv(
        0x1388,
        &tlv_many(&[
            (0x1389, verts),
            (0x138A, edges),
            (0x138B, face),
            (0x1392, guide_pt),
            (0x1397, arc),
            (0x139A, rad_dim),
        ]),
    );
    let model = build_model_dat(&[
        (0x01F6, &entities),
        (0x01F7, &mats_sec),
        (0x01F8, &layers_sec),
        (0x01FA, &cam_sec),
        (0x0206, &styles_sec),
    ]);
    build_vff_skp(
        "26.0.0",
        1,
        20,
        &[
            ("meta/meta.dat", &meta),
            ("materials/Paint/material.xml", mat_xml),
            ("materials/Paint/tile.png", &png),
            ("materials/Layer_Layer0/material.xml", tag_mat_xml),
            ("styles/Default/style.xml", style_xml),
            ("model.dat", &model),
        ],
    )
}

fn classic_v20_triangle() -> Vec<u8> {
    build_synthetic_v20_triangle(&[], None)
}

fn classic_v20_truncated_salvage() -> Vec<u8> {
    let full = build_synthetic_v20_triangle(&[], None);
    let cut = full.len().saturating_sub(24);
    full[..cut].to_vec()
}

fn invalid_wrong_format() -> Vec<u8> {
    b"NOT_A_SKETCHUP_MODEL".to_vec()
}
