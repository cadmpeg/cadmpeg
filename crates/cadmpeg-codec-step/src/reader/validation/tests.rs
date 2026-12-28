// SPDX-License-Identifier: Apache-2.0
//! STEP geometric validation-property tests.

#![allow(clippy::default_trait_access)]

use std::io::Cursor;

use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::declared_measures::{
    DeclaredMeasure, DeclaredQuantity, DeclaredTarget, MeasureBasis,
};
use cadmpeg_ir::unknown::part::{gives_up, record_undecoded_kind};
use cadmpeg_ir::CadIr;

use crate::test_support::exchange::{decode_inline, decode_source};
use crate::test_support::validated_part::{part, validation_property, Item, PartBody};
use crate::test_support::{assert_valid, reports_loss, retains_record_number};
use crate::StepCodec;

const CUBE: PartBody = PartBody::Solid {
    min: [0.0; 3],
    max: [10.0; 3],
};

fn tessellation_fixture() -> String {
    include_str!("../../../tests/fixtures/ap242_tessellation.p21").to_owned()
}

fn of_property(ir: &CadIr, property: u64) -> Vec<&DeclaredMeasure> {
    let prefix = format!("step:data:declared_measure#{property}-");
    ir.model
        .declared_measures
        .iter()
        .filter(|measure| measure.id.as_str().starts_with(&prefix))
        .collect()
}

fn quantities(measures: &[&DeclaredMeasure]) -> Vec<DeclaredQuantity> {
    measures
        .iter()
        .map(|measure| measure.quantity.clone())
        .collect()
}

fn scalar(value: f64) -> cadmpeg_ir::scalar::FiniteReal {
    cadmpeg_ir::scalar::FiniteReal::new(value).unwrap()
}

fn point(x: f64, y: f64, z: f64) -> cadmpeg_ir::units::FinitePoint3 {
    cadmpeg_ir::units::FinitePoint3::new(cadmpeg_ir::math::Point3::new(x, y, z)).unwrap()
}

fn given_up_errors(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<String> {
    let mut errors = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == record_undecoded_kind())
        .filter_map(|loss| loss.message.split_once(": "))
        .filter_map(|(_, error)| error.split("; dropped=").next())
        .map(str::to_owned)
        .collect::<Vec<_>>();
    errors.sort();
    errors
}

fn unsupported_items(result: &cadmpeg_ir::codec::DecodeResult) -> Vec<String> {
    const REASON: &str = "step/validation.item-unsupported: ";
    let mut items = result
        .report()
        .losses
        .iter()
        .filter_map(|loss| {
            if loss.code.local_code() == "validation.item-unsupported" {
                return Some(loss.message.as_str());
            }
            let (_, reason) = loss.message.split_once(REASON)?;
            gives_up(&loss.code).then(|| reason.split("; dropped=").next())?
        })
        .map(str::to_owned)
        .collect::<Vec<_>>();
    items.sort();
    items
}

#[test]
fn complex_validation_measure_carrier_is_decoded() {
    let source = tessellation_fixture()
        .replace(
            "#42=REPRESENTATION('surface area',(#43),#2);",
            "#42=(REPRESENTATION('surface area',(#43),#2) SHAPE_REPRESENTATION());",
        )
        .replace(
            "#43=MEASURE_REPRESENTATION_ITEM('surface area measure',AREA_MEASURE(50.),#44);",
            "#43=(MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(AREA_MEASURE(50.),#44) REPRESENTATION_ITEM('surface area measure'));",
        );
    let result = decode_source(&source);

    assert_eq!(
        quantities(&of_property(result.ir(), 41)),
        [DeclaredQuantity::SolidArea {
            value: scalar(50.0)
        }]
    );
    assert!(unsupported_items(&result).is_empty());
    assert_valid(result.ir());
}

#[test]
fn direct_area_and_volume_unit_subtypes_scale_validation_measures() {
    let source = tessellation_fixture()
        .replace("#44=DERIVED_UNIT((#55));", "#44=AREA_UNIT((#55));")
        .replace("#53=DERIVED_UNIT((#56));", "#53=VOLUME_UNIT((#56));");
    let result = decode_source(&source);

    assert_eq!(
        quantities(&of_property(result.ir(), 41)),
        [DeclaredQuantity::SolidArea {
            value: scalar(50.0)
        }]
    );
    assert_eq!(
        quantities(&of_property(result.ir(), 50)),
        [DeclaredQuantity::Volume { value: scalar(0.0) }]
    );
    assert!(!reports_loss(result.report(), "unit scale did not resolve"));
    for id in [44, 53, 55, 56] {
        assert!(
            !retains_record_number(result.ir(), id),
            "validation unit carrier #{id} was not typed"
        );
    }
}

#[test]
fn validation_representation_decodes_all_measure_items() {
    let source = tessellation_fixture().replace(
        "#42=REPRESENTATION('surface area',(#43),#2);",
        "#42=REPRESENTATION('surface area',(#43,#52),#2);",
    );
    let result = decode_source(&source);

    assert_eq!(
        quantities(&of_property(result.ir(), 41)),
        [
            DeclaredQuantity::SolidArea {
                value: scalar(50.0)
            },
            DeclaredQuantity::Volume { value: scalar(0.0) },
        ]
    );
    assert!(unsupported_items(&result).is_empty());
}

#[test]
fn a_property_of_a_face_has_no_body_target() {
    let result = decode_source(tessellation_fixture());

    for property in [41, 46, 50, 57] {
        for measure in of_property(result.ir(), property) {
            assert_eq!(measure.target, DeclaredTarget::Unresolved, "{measure:?}");
        }
    }
}

#[test]
fn ps06_combined_validation_items_ignore_set_order_and_keep_siblings() {
    let source_order = decode_source(
        std::str::from_utf8(include_bytes!(
            "tests/data/ps06_combined_validation_properties_source_order.p21"
        ))
        .unwrap(),
    );
    let reordered = decode_source(
        std::str::from_utf8(include_bytes!(
            "tests/data/ps06_combined_validation_properties_reordered.p21"
        ))
        .unwrap(),
    );

    let expected = vec![
        DeclaredQuantity::SolidArea {
            value: scalar(50.0),
        },
        DeclaredQuantity::SolidCentroid {
            value: point(1.0, 2.0, 3.0),
        },
        DeclaredQuantity::Volume { value: scalar(8.0) },
    ];
    assert_eq!(quantities(&of_property(source_order.ir(), 41)), expected);
    assert_eq!(quantities(&of_property(reordered.ir(), 41)), expected);
    assert_eq!(
        unsupported_items(&source_order),
        ["geometric validation property #41 has unsupported item #60"]
    );
    assert_eq!(
        unsupported_items(&source_order),
        unsupported_items(&reordered)
    );
}

#[test]
fn validation_shape_representation_with_parameters_uses_inherited_items() {
    let source = tessellation_fixture().replace(
        "#42=REPRESENTATION('surface area',(#43),#2);",
        "#42=SHAPE_REPRESENTATION_WITH_PARAMETERS('surface area',(#43),#2);",
    );
    let result = decode_source(&source);

    assert_eq!(
        quantities(&of_property(result.ir(), 41)),
        [DeclaredQuantity::SolidArea {
            value: scalar(50.0)
        }]
    );
    assert!(unsupported_items(&result).is_empty());
}

#[test]
fn a_product_definition_shape_property_targets_the_definition() {
    let part = part(&[CUBE]);
    let validation = validation_property(
        &part,
        1000,
        part.shape,
        &[
            Item::Volume("volume measure", 1000.0),
            Item::Area("surface area measure", 600.0),
            Item::Point("centre point", [5.0, 5.0, 5.0]),
        ],
    );
    let result = decode_inline(&format!("{}{validation}", part.records));
    let ir = result.ir();
    let [definition] = ir.model.product_definitions.as_slice() else {
        panic!("one product definition");
    };
    let measures = of_property(ir, 1000);
    assert_eq!(
        quantities(&measures),
        [
            DeclaredQuantity::Volume {
                value: scalar(1000.0)
            },
            DeclaredQuantity::SolidArea {
                value: scalar(600.0)
            },
            DeclaredQuantity::SolidCentroid {
                value: point(5.0, 5.0, 5.0)
            },
        ]
    );
    for measure in &measures {
        assert_eq!(measure.basis, Some(MeasureBasis::Validation));
        assert_eq!(
            measure.target,
            DeclaredTarget::Definition {
                definition: definition.id.clone()
            }
        );
        assert_eq!(measure.label.as_deref(), Some("validated"));
    }
    assert!(ir
        .geometry
        .points
        .iter()
        .all(|point| { !point.id.as_str().ends_with(&format!("#{}", 1009)) }));
}

fn aspect_part(
    association: impl Fn(&crate::test_support::validated_part::Part) -> String,
) -> (CadIr, Vec<cadmpeg_ir::ids::BodyId>) {
    let part = part(&[
        CUBE,
        PartBody::Solid {
            min: [20.0, 0.0, 0.0],
            max: [30.0, 10.0, 10.0],
        },
    ]);
    let validation =
        validation_property(&part, 1000, 900, &[Item::Volume("volume measure", 1000.0)]);
    let records = format!(
        "{}#900=SHAPE_ASPECT('','first box',#{},.F.);\n{}{validation}",
        part.records,
        part.shape,
        association(&part)
    );
    let result = decode_inline(&records);
    let first = format!("step:data:body#{}", part.items[0]);
    let bodies = result
        .ir()
        .geometry
        .bodies
        .iter()
        .filter(|body| body.id.as_str() == first)
        .map(|body| body.id.clone())
        .collect();
    (result.ir().clone(), bodies)
}

#[test]
fn a_shape_aspect_resolves_through_a_shape_definition_representation() {
    let (ir, first) = aspect_part(|part| {
        format!(
            "#901=PROPERTY_DEFINITION('','shape for validation properties',#900);\n\
             #902=SHAPE_REPRESENTATION('',(#{}),#{});\n\
             #903=SHAPE_DEFINITION_REPRESENTATION(#901,#902);\n",
            part.items[0], part.context
        )
    });
    assert_eq!(first.len(), 1);
    let [measure] = of_property(&ir, 1000).try_into().unwrap();
    assert_eq!(measure.target, DeclaredTarget::Bodies { bodies: first });
}

#[test]
fn a_shape_aspect_resolves_through_a_geometric_item_specific_usage() {
    let (ir, first) = aspect_part(|part| {
        format!(
            "#901=GEOMETRIC_ITEM_SPECIFIC_USAGE('','shape for validation properties',#900,#{},#{});\n",
            part.representation, part.items[0]
        )
    });
    let [measure] = of_property(&ir, 1000).try_into().unwrap();
    assert_eq!(measure.target, DeclaredTarget::Bodies { bodies: first });
}

#[test]
fn a_shape_aspect_of_a_face_has_no_body_target() {
    let (ir, _) = aspect_part(|part| {
        format!(
            "#901=GEOMETRIC_ITEM_SPECIFIC_USAGE('','face',#900,#{},#{});\n",
            part.representation,
            part.items[0] - 2
        )
    });
    let [measure] = of_property(&ir, 1000).try_into().unwrap();
    assert_eq!(measure.target, DeclaredTarget::Unresolved);
}

#[test]
fn a_shape_aspect_without_geometry_has_no_body_target() {
    let (ir, _) = aspect_part(|_| String::new());
    let [measure] = of_property(&ir, 1000).try_into().unwrap();
    assert_eq!(measure.target, DeclaredTarget::Unresolved);
}

#[test]
fn item_names_select_the_class_of_each_quantity() {
    let part = part(&[
        CUBE,
        PartBody::Sheet {
            min: [20.0, 0.0, 0.0],
            max: [30.0, 10.0, 10.0],
        },
    ]);
    let validation = validation_property(
        &part,
        1000,
        part.shape,
        &[
            Item::Area("wetted area measure", 600.0),
            Item::Area("independent surface area measure", 500.0),
            Item::Point("surface centre point", [25.0, 5.0, 4.0]),
            Item::Length("curve length measure", 0.0),
            Item::Point("curve centre point", [0.0, 0.0, 0.0]),
            Item::Point("bounding box corner point", [0.0, 0.0, 0.0]),
            Item::Volume("surface area measure", 1.0),
        ],
    );
    let result = decode_inline(&format!("{}{validation}", part.records));
    assert_eq!(
        quantities(&of_property(result.ir(), 1000)),
        [
            DeclaredQuantity::WettedArea {
                value: scalar(600.0)
            },
            DeclaredQuantity::SheetArea {
                value: scalar(500.0)
            },
            DeclaredQuantity::SheetCentroid {
                value: point(25.0, 5.0, 4.0)
            },
        ]
    );
    let first = 1007;
    assert_eq!(
        unsupported_items(&result),
        (first + 3..first + 7)
            .map(|item| format!("geometric validation property #1000 has unsupported item #{item}"))
            .collect::<Vec<_>>()
    );
    assert_eq!(
        given_up_errors(&result),
        (first + 3..first + 7)
            .map(|item| format!(
                "malformed container: step/validation.item-unsupported: \
                 geometric validation property #1000 has unsupported item #{item}"
            ))
            .collect::<Vec<_>>()
    );
    for id in first..first + 7 {
        assert!(
            !result
                .ir()
                .geometry
                .points
                .iter()
                .any(|point| point.id.as_str().ends_with(&format!("#{id}"))),
            "validation point #{id} is a model point"
        );
    }
}

#[test]
fn unresolved_or_dimensionally_incompatible_units_are_not_compared() {
    for unit in [
        "#44=(AREA_UNIT() NAMED_UNIT(*));",
        "#44=DERIVED_UNIT((#56));",
    ] {
        let source = tessellation_fixture().replace("#44=DERIVED_UNIT((#55));", unit);
        let result = decode_source(&source);
        assert!(of_property(result.ir(), 41).is_empty());
        assert!(!unsupported_items(&result)
            .iter()
            .any(|message| message.ends_with("item #43")));
        assert!(
            reports_loss(
                result.report(),
                "unit scale did not resolve; the quantity is not compared"
            ),
            "{:#?}",
            result.report().losses
        );
    }
}

#[test]
fn validation_unit_conversion_refuses_nonfinite_quantities() {
    let source = tessellation_fixture()
        .replace("SI_UNIT(.MILLI.,.METRE.)", "SI_UNIT($,.METRE.)")
        .replace("AREA_MEASURE(50.)", "AREA_MEASURE(1.E308)");
    let result = decode_source(&source);
    assert!(!result.ir().geometry.bodies.is_empty());
    assert!(of_property(result.ir(), 41).is_empty());
    assert!(retains_record_number(result.ir(), 43));
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == record_undecoded_kind()
                && loss.message.contains("not finite after unit conversion")
        }),
        "{:#?}",
        result.report().losses
    );
}

#[test]
fn complex_geometric_usage_reads_the_inherited_representation_usage_fields() {
    let (ir, first) = aspect_part(|part| {
        format!(
            "#901=(GEOMETRIC_ITEM_SPECIFIC_USAGE() ITEM_IDENTIFIED_REPRESENTATION_USAGE('','shape for validation properties',#900,#{},#{}));\n",
            part.representation, part.items[0]
        )
    });
    let [measure] = of_property(&ir, 1000).try_into().unwrap();
    assert_eq!(measure.target, DeclaredTarget::Bodies { bodies: first });
}

#[test]
fn complex_centroid_reads_coordinates_and_name_from_their_own_partials() {
    let part = part(&[CUBE]);
    let validation = validation_property(
        &part,
        1000,
        part.shape,
        &[Item::Point("centre point", [5.0, 5.0, 5.0])],
    );
    let simple = "#1007=CARTESIAN_POINT('centre point',(5.0,5.0,5.0));";
    assert!(validation.contains(simple));
    let complex = "#1007=(CARTESIAN_POINT((5.,5.,5.)) GEOMETRIC_REPRESENTATION_ITEM() POINT() REPRESENTATION_ITEM('centre point'));";
    let result = decode_inline(&format!(
        "{}{}",
        part.records,
        validation.replace(simple, complex)
    ));
    assert_eq!(
        quantities(&of_property(result.ir(), 1000)),
        [DeclaredQuantity::SolidCentroid {
            value: point(5.0, 5.0, 5.0)
        }]
    );
    assert!(unsupported_items(&result).is_empty());
}

#[test]
fn complex_shape_definition_representation_reads_its_property_representation_partial() {
    let (ir, first) = aspect_part(|part| {
        format!(
            "#901=PROPERTY_DEFINITION('','shape for validation properties',#900);\n\
             #902=SHAPE_REPRESENTATION('',(#{}),#{});\n\
             #903=(PROPERTY_DEFINITION_REPRESENTATION(#901,#902) SHAPE_DEFINITION_REPRESENTATION());\n",
            part.items[0], part.context
        )
    });
    let [measure] = of_property(&ir, 1000).try_into().unwrap();
    assert_eq!(measure.target, DeclaredTarget::Bodies { bodies: first });
}

#[test]
fn tessellated_input_keeps_the_stated_quantities_without_a_decode_time_comparison() {
    let result = decode_source(tessellation_fixture());
    let actual: Vec<_> = [41, 46, 50, 57]
        .into_iter()
        .flat_map(|property| quantities(&of_property(result.ir(), property)))
        .collect();
    assert_eq!(
        actual,
        [
            DeclaredQuantity::SolidArea {
                value: scalar(50.0)
            },
            DeclaredQuantity::SolidCentroid {
                value: point(3.333_333_333_333_333, 3.333_333_333_333_333, 0.0)
            },
            DeclaredQuantity::Volume { value: scalar(0.0) },
            DeclaredQuantity::SolidArea {
                value: scalar(51.0)
            },
        ]
    );
    assert!(!result
        .report()
        .notes
        .iter()
        .any(|note| note.contains("tessellation approximation")));
}

#[test]
fn validation_property_claims_shape_aspect_chain() {
    let part = part(&[CUBE]);
    let validation =
        validation_property(&part, 1000, 900, &[Item::Volume("volume measure", 1000.0)]);
    let source = format!(
        "{}#900=SHAPE_ASPECT('','solid data',#{},.F.);\n\
         #901=PROPERTY_DEFINITION('','shape for solid data',#900);\n\
         #902=SHAPE_REPRESENTATION('',(#{}),#{});\n\
         #903=SHAPE_DEFINITION_REPRESENTATION(#901,#902);\n\
         {validation}",
        part.records, part.shape, part.items[0], part.context
    );
    let result = decode_inline(&source);
    let [measure] = of_property(result.ir(), 1000).try_into().unwrap();
    assert_eq!(
        measure.quantity,
        DeclaredQuantity::Volume {
            value: scalar(1000.0)
        }
    );
    assert!(matches!(measure.target, DeclaredTarget::Bodies { .. }));
    for id in [900, 901, 903, 1000] {
        assert!(
            !retains_record_number(result.ir(), id),
            "resolved validation record #{id} should be typed"
        );
    }
    assert_valid(result.ir());
}

#[test]
fn composite_shape_aspect_resolves_validation_target_bodies() {
    let part = part(&[
        CUBE,
        PartBody::Solid {
            min: [20.0, 0.0, 0.0],
            max: [30.0, 10.0, 10.0],
        },
    ]);
    let validation =
        validation_property(&part, 1000, 900, &[Item::Volume("volume measure", 2000.0)]);
    let source = format!(
        "{}#900=COMPOSITE_SHAPE_ASPECT('','two boxes',#{},.F.);\n\
         #901=SHAPE_ASPECT('','first',#{},.F.);\n\
         #902=SHAPE_ASPECT('','second',#{},.F.);\n\
         #903=SHAPE_ASPECT_RELATIONSHIP('','',#900,#901);\n\
         #904=SHAPE_ASPECT_RELATIONSHIP('','',#900,#902);\n\
         #905=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#901,#{},(#{}));\n\
         #906=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#902,#{},(#{}));\n\
         {validation}",
        part.records,
        part.shape,
        part.shape,
        part.shape,
        part.representation,
        part.items[0],
        part.representation,
        part.items[1],
    );
    let result = decode_inline(&source);
    let [measure] = of_property(result.ir(), 1000).try_into().unwrap();
    let expected = result
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), 2);
    assert_eq!(measure.target, DeclaredTarget::Bodies { bodies: expected });
}

#[test]
fn validation_measure_states_precision_from_source_literal() {
    let source = tessellation_fixture().replace(
        "#43=MEASURE_REPRESENTATION_ITEM('surface area measure',AREA_MEASURE(50.),#44);",
        "#43=(DESCRIPTIVE_REPRESENTATION_ITEM('AREA_MEASURE(1.0)') MEASURE_REPRESENTATION_ITEM() MEASURE_WITH_UNIT(/* AREA_MEASURE(1.0) */ AREA_MEASURE (50.25),#44) REPRESENTATION_ITEM('surface area measure'));",
    );
    let result = decode_source(&source);
    let [measure] = of_property(result.ir(), 41).try_into().unwrap();
    let precision = measure.precision.expect("stated literal precision").get();
    assert!(
        (precision - 0.005).abs() < 1e-12,
        "got precision {precision}"
    );
    let [centroid] = of_property(result.ir(), 46).try_into().unwrap();
    assert_eq!(
        centroid.precision, None,
        "mixed-precision centroid must not loosen higher-precision axes"
    );
}

#[test]
fn uniform_centroid_states_precision_and_ignores_comment_parens() {
    let source = tessellation_fixture().replace(
        "#48=CARTESIAN_POINT('centre point',(3.333333333333333,3.333333333333333,0.));",
        "#48=CARTESIAN_POINT('centre point',(3.333,3.333,0.000)) /* (0.) */;",
    );
    let result = decode_source(&source);
    let [centroid] = of_property(result.ir(), 46).try_into().unwrap();
    let precision = centroid
        .precision
        .expect("uniform centroid precision")
        .get();
    assert!(
        (precision - 0.0005).abs() < 1e-12,
        "got precision {precision}"
    );
}

#[test]
fn shape_aspect_with_sdr_and_item_usage_combines_both_bodies() {
    let part = part(&[
        CUBE,
        PartBody::Solid {
            min: [20.0, 0.0, 0.0],
            max: [30.0, 10.0, 10.0],
        },
    ]);
    let validation =
        validation_property(&part, 1000, 900, &[Item::Volume("volume measure", 2000.0)]);
    let source = format!(
        "{}#900=SHAPE_ASPECT('','combined',#{},.F.);\n\
         #901=SHAPE_REPRESENTATION('first',(#{}),#{});\n\
         #902=PROPERTY_DEFINITION('','',#900);\n\
         #903=SHAPE_DEFINITION_REPRESENTATION(#902,#901);\n\
         #904=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#900,#{},(#{}));\n\
         {validation}",
        part.records, part.shape, part.items[0], part.context, part.representation, part.items[1],
    );
    let result = decode_inline(&source);
    let [measure] = of_property(result.ir(), 1000).try_into().unwrap();
    let expected = result
        .ir()
        .geometry
        .bodies
        .iter()
        .map(|body| body.id.clone())
        .collect::<Vec<_>>();
    assert_eq!(expected.len(), 2);
    assert_eq!(measure.target, DeclaredTarget::Bodies { bodies: expected });
}

#[test]
fn reversed_composite_aspect_keeps_direction_assumed_loss() {
    let part = part(&[CUBE]);
    let validation =
        validation_property(&part, 1000, 900, &[Item::Volume("volume measure", 1000.0)]);
    let source = format!(
        "{}#900=COMPOSITE_SHAPE_ASPECT('','outer',#{},.F.);\n\
         #901=SHAPE_ASPECT('','inner',#{},.F.);\n\
         #902=SHAPE_ASPECT_RELATIONSHIP('','',#901,#900);\n\
         #903=ITEM_IDENTIFIED_REPRESENTATION_USAGE('','',#901,#{},(#{}));\n\
         {validation}",
        part.records, part.shape, part.shape, part.representation, part.items[0],
    );
    let result = decode_inline(&source);
    assert!(
        result.report().losses.iter().any(|loss| {
            loss.code == crate::loss::StepLossCode::PmiAspectDirectionAssumed.kind()
        }),
        "losses={:#?}",
        result.report().losses
    );
}

#[test]
fn non_finite_scaled_validation_measure_drops_item_not_file() {
    let part = part(&[CUBE]);
    let validation = validation_property(
        &part,
        1000,
        part.shape,
        &[Item::Volume("volume measure", 1.0e305)],
    );
    let source = format!(
        "{}{validation}",
        part.records
            .replace("SI_UNIT(.MILLI.,.METRE.)", "SI_UNIT($,.METRE.)",)
    );
    let result = decode_inline(&source);
    assert!(!result.ir().geometry.bodies.is_empty());
    assert!(of_property(result.ir(), 1000).is_empty());
    assert!(
        result
            .report()
            .losses
            .iter()
            .any(|loss| loss.message.contains("not finite after unit conversion")),
        "losses={:#?}",
        result.report().losses
    );
}
