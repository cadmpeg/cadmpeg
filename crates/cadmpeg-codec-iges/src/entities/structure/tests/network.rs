// SPDX-License-Identifier: Apache-2.0

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};

use crate::loss::IgesLossCode;
use crate::test_support::test_owned::{
    owned_test_file_with_global, owned_test_file_with_global_and_line_fonts, OwnedTestEntity,
};
use crate::IgesCodec;

#[test]
fn reference_designator_and_template_default_to_null_in_v4_and_v5() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";

    for global in [&global_v4[..], &global_v5[..]] {
        let result = IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file_with_global_and_line_fonts(
                    &[
                        OwnedTestEntity {
                            entity_type: 320,
                            form: 0,
                            label: "NETWORK".into(),
                            status: "00000200",
                            parameters: "320,0,3HNET,0,1,,,0;".into(),
                        },
                        OwnedTestEntity {
                            entity_type: 420,
                            form: 0,
                            label: "INSTANCE".into(),
                            status: "00000000",
                            parameters: "420,1,0,0,0,1,,,1,,,0;".into(),
                        },
                    ],
                    global,
                    &[(1, 1)],
                )),
                &DecodeOptions::default(),
            )
            .unwrap();
        let native = result.ir().native.namespace_any("iges").unwrap();

        assert_eq!(native.arenas()["network_definitions"].len(), 1);
        assert_eq!(native.arenas()["network_instances"].len(), 1);
        let definition = &native.arenas()["network_definitions"][0];
        assert!(definition.fields().unwrap()["primary_reference_designator"].is_null());
        assert!(definition.fields().unwrap()["display_template"].is_null());
        let instance = &native.arenas()["network_instances"][0];
        assert_eq!(instance.fields().unwrap()["type_flag"], 1);
        assert!(instance.fields().unwrap()["primary_reference_designator"].is_null());
        assert!(instance.fields().unwrap()["display_template"].is_null());
        assert!(!result
            .report()
            .losses
            .iter()
            .any(|loss| loss.code == IgesLossCode::EntityNotProjected.kind()));
    }
}

#[test]
fn v4_subfigure_definitions_require_line_font_and_independence() {
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    let global_v5 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,8,0,0H;";
    let entities = [
        OwnedTestEntity {
            entity_type: 320,
            form: 0,
            label: "NETWORK".into(),
            status: "00010200",
            parameters: "320,0,3HNET,0,1,,,0;".into(),
        },
        OwnedTestEntity {
            entity_type: 420,
            form: 0,
            label: "INSTANCE".into(),
            status: "00000000",
            parameters: "420,1,0,0,0,1,,,1,,,0;".into(),
        },
    ];

    let v4 = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global_and_line_fonts(
                &entities,
                global_v4,
                &[(1, 1)],
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(v4.report().losses.iter().any(|loss| {
        crate::test_support::reports(loss, IgesLossCode::EntityNotProjected)
            && loss
                .message
                .contains("network definition fields or nesting depth is invalid")
    }));

    let v5 = IgesCodec
        .decode(
            &mut Cursor::new(owned_test_file_with_global(&entities, global_v5)),
            &DecodeOptions::default(),
        )
        .unwrap();
    assert!(!v5
        .report()
        .losses
        .iter()
        .any(|loss| { crate::test_support::reports(loss, IgesLossCode::EntityNotProjected) }));
}

#[test]
fn the_give_up_of_a_definition_names_each_instance_that_needs_it() {
    // In V4 a physically dependent definition breaks its rules, so it is
    // given up; the instance that places it is dropped with it.
    let global_v4 = b"1H,,1H;,7Hproduct,8Hpart.igs,7Hcadmpeg,3H0.1,32,38,6,308,15,0H,1.0,2,2HMM,1,1.0,13H260714.000000,0.001,1000.0,6Hauthor,3Horg,6,0;";
    for (definition, instance) in [
        (
            (308, "SUB", "308,0,3HSUB,0;"),
            (408, "408,1,0.0,0.0,0.0,1.0;"),
        ),
        (
            (320, "NETWORK", "320,0,3HNET,0,1,,,0;"),
            (420, "420,1,0,0,0,1,,,1,,,0;"),
        ),
    ] {
        let entities = [
            OwnedTestEntity {
                entity_type: definition.0,
                form: 0,
                label: definition.1.into(),
                status: "00010200",
                parameters: definition.2.into(),
            },
            OwnedTestEntity {
                entity_type: instance.0,
                form: 0,
                label: "INSTANCE".into(),
                status: "00000000",
                parameters: instance.1.into(),
            },
        ];
        let result = IgesCodec
            .decode(
                &mut Cursor::new(owned_test_file_with_global_and_line_fonts(
                    &entities,
                    global_v4,
                    &[(1, 1)],
                )),
                &DecodeOptions::default(),
            )
            .unwrap();
        let losses = &result.report().losses;
        let given_up = losses
            .iter()
            .filter(|loss| cadmpeg_ir::unknown::part::gives_up(&loss.code))
            .collect::<Vec<_>>();
        assert_eq!(given_up.len(), 1, "{losses:#?}");
        assert!(
            given_up[0]
                .message
                .contains(&format!("iges:entity:directory#3 (Type {})", instance.0)),
            "{losses:#?}"
        );
        let native = result.ir().native.namespace_any("iges").unwrap();
        assert!(native.arenas()["entities"]
            .iter()
            .any(|record| record.id() == "iges:entity:directory#3"));
    }
}
