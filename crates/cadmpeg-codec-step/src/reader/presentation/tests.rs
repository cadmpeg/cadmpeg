// SPDX-License-Identifier: Apache-2.0
#![allow(clippy::default_trait_access)]
use crate::test_support::assert_retains;
use crate::test_support::has_loss;
use crate::test_support::retains_record_number;
use cadmpeg_ir::design::options::NativeOptions;

mod layers;
mod occurrence_styles;
mod shared_walks;
mod surface_styles;

#[track_caller]
fn assert_sole_opaque_color(ir: &cadmpeg_ir::CadIr, r: f64, g: f64, b: f64) {
    assert_eq!(ir.model.appearances.len(), 1);
    assert_eq!(
        ir.model.appearances[0].base_color,
        Some(cadmpeg_ir::topology::Color::new(r, g, b, 1.0).expect("valid color"))
    );
}

use cadmpeg_ir::examples::unit_cube;
use cadmpeg_ir::transform::Transform;

use crate::export::write_step;
use crate::loss::StepLossCode;
use crate::test_support::exchange::{
    decode_inline, decode_patched, decode_source, export, written_step,
};
use crate::test_support::{
    assert_carrier_reachable, assert_curve_source, assert_valid, reports_loss, retains_record,
};
use crate::{StepSchema, StepWriteOptions};
use cadmpeg_test_support::appearance::{bare_appearance, bare_binding, shown_color};

#[test]
fn ps04_product_definition_views_keep_identity_when_records_reordered() {
    use cadmpeg_ir::presentation::PresentationItem;

    let decode_fixture = |bytes: &[u8]| decode_source(bytes);
    let product_views = |result: &cadmpeg_ir::codec::DecodeResult| {
        let mut views = result
            .ir()
            .model
            .product_definitions
            .iter()
            .map(|definition| {
                (
                    definition.id.as_str().to_owned(),
                    definition.description.clone(),
                )
            })
            .collect::<Vec<_>>();
        views.sort_by(|left, right| left.0.cmp(&right.0));
        views
    };
    let layer_items = |result: &cadmpeg_ir::codec::DecodeResult| {
        result
            .ir()
            .model
            .presentation_layers
            .first()
            .expect("PS-04 layer")
            .items
            .iter()
            .map(|item| match &item.entity {
                PresentationItem::Product { product } => product.as_str().to_owned(),
                other => panic!("unexpected PS-04 layer item: {other:?}"),
            })
            .collect::<Vec<_>>()
    };

    let source_order = decode_fixture(include_bytes!(
        "tests/data/ps04_product_definition_views_source_order.p21"
    ));
    let reordered = decode_fixture(include_bytes!(
        "tests/data/ps04_product_definition_views_reordered.p21"
    ));

    assert_eq!(product_views(&source_order), product_views(&reordered));
    assert_eq!(
        layer_items(&source_order),
        [
            "step:product:product#3-definition-6",
            "step:product:product#3-definition-8",
        ]
    );
    assert_eq!(
        layer_items(&reordered),
        [
            "step:product:product#3-definition-6",
            "step:product:product#3-definition-8",
        ]
    );
    let mut source_members = layer_items(&source_order);
    let mut reordered_members = layer_items(&reordered);
    source_members.sort();
    reordered_members.sort();
    assert_eq!(source_members, reordered_members);
    for result in [&source_order, &reordered] {
        assert_valid(result.ir());
    }
}

#[test]
fn presentation_layer_preserves_empty_label_and_visibility() {
    use cadmpeg_ir::presentation::PresentationItem;

    let result = decode_inline(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=PRESENTATION_LAYER_ASSIGNMENT('','empty label description',(#1));
#3=INVISIBILITY((#2));",
    );

    let layer = result
        .ir()
        .model
        .presentation_layers
        .first()
        .expect("empty-label presentation layer");
    assert!(layer.name.is_empty());
    assert_eq!(
        layer.description.as_deref(),
        Some("empty label description")
    );
    assert_eq!(layer.visible, Some(false));
    assert!(matches!(
        layer.items.iter().map(|item| &item.entity).collect::<Vec<_>>().as_slice(),
        [PresentationItem::Source { source_id }] if source_id == "#1"
    ));

    assert_valid(result.ir());
}

#[test]
pub(crate) fn step_color_assets_round_trip_names_and_tessellation_targets_strictly() {
    let cases: [(&[u8], StepSchema, &[&str]); 2] = [
        (
            include_bytes!("../../../tests/fixtures/ap214_sheet.p21"),
            StepSchema::Ap214,
            &["override red", "blue green"],
        ),
        (
            include_bytes!("../../../tests/fixtures/ap242_tessellation.p21"),
            StepSchema::Ap242Edition3,
            &["mesh green"],
        ),
    ];
    for (source, schema, expected_names) in cases {
        let ir = decode_source(source).into_parts().0;
        let mut bytes = Vec::new();
        write_step(
            &ir,
            &mut bytes,
            schema,
            &StepWriteOptions {
                ..StepWriteOptions::default()
            },
        )
        .expect("strict styled STEP write");
        let decoded = decode_source(bytes);
        let names = decoded
            .ir()
            .model
            .appearances
            .iter()
            .filter_map(|appearance| appearance.name.as_deref())
            .collect::<std::collections::BTreeSet<_>>();
        for expected in expected_names {
            assert!(names.contains(expected), "missing color name {expected}");
        }
        if expected_names == ["mesh green"] {
            assert!(decoded
                .ir()
                .model
                .appearance_bindings
                .iter()
                .any(|binding| {
                    matches!(
                        &binding.target.entity,
                        cadmpeg_ir::appearance::AppearanceTarget::Tessellation(_)
                    )
                }));
        }
    }
}

#[test]
fn presentation_layers_target_complex_tessellation_surface_sets() {
    let mut source = include_str!("../../../tests/fixtures/ap242_tessellation.p21")
    .replace(
        "#7=COMPLEX_TRIANGULATED_FACE('strip and fan',#6,4,((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.)),$,(4,3,2,1),((1,2,3,4)),((1,2,4)));",
        "#7=COMPLEX_TRIANGULATED_SURFACE_SET('strip and fan',#6,4,((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.)),(4,3,2,1),((1,2,3,4)),((1,2,4)));",
    );
    let end = source.rfind("ENDSEC;").expect("STEP data section end");
    source.insert_str(
        end,
        "#78=PRESENTATION_LAYER_ASSIGNMENT('mesh layer','',(#7));\n",
    );
    let decoded = decode_source(source);

    let layer = decoded
        .ir()
        .model
        .presentation_layers
        .iter()
        .find(|layer| layer.name == "mesh layer")
        .expect("mesh presentation layer");
    assert!(layer.items.iter().any(|item| matches!(
        &item.entity,
        cadmpeg_ir::presentation::PresentationItem::Tessellation { tessellation }
            if tessellation.as_str().ends_with("#7")
    )));
    assert_valid(decoded.ir());

    let (output, report) = written_step(decoded.ir(), StepSchema::Ap242Edition3);
    assert!(!report.losses.iter().any(|loss| {
        loss.message
            .contains("layer 'mesh layer' has 1 item(s) without a writable STEP carrier")
    }));
    let roundtrip = decode_source(output);
    assert!(roundtrip
        .ir()
        .model
        .presentation_layers
        .iter()
        .any(|layer| {
            layer.name == "mesh layer"
                && layer.items.iter().any(|item| {
                    matches!(
                        &item.entity,
                        cadmpeg_ir::presentation::PresentationItem::Tessellation { .. }
                    )
                })
        }));
}

#[test]
fn complex_presentation_annotation_inherits_text_and_placement() {
    use cadmpeg_ir::pmi::PmiDefinition;

    let source = include_str!("../../../tests/fixtures/ap242_presentation_pmi.p21")
    .replace(
        "#7=TEXT_LITERAL('inspect surface',#6,'left',.RIGHT.,$);",
        "#7=(GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('') TEXT_LITERAL('inspect surface',#6,'left',.RIGHT.,$));",
    )
    .replace(
        "#8=ANNOTATION_TEXT_OCCURRENCE('surface note',(),#7);",
        "#8=(ANNOTATION_TEXT_OCCURRENCE() ANNOTATION_OCCURRENCE() DRAUGHTING_ANNOTATION_OCCURRENCE() GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('surface note') STYLED_ITEM((),#7));",
    );
    let result = decode_source(source);

    assert_eq!(result.ir().model.pmi.len(), 1);
    let PmiDefinition::Presentation(presentation) = &result.ir().model.pmi[0].definition else {
        panic!("complex annotation occurrence is not presentation PMI")
    };
    let text = &presentation.text;
    let placement = presentation.at_transform();
    assert_eq!(
        result.ir().model.pmi[0].name.as_deref(),
        Some("surface note")
    );
    assert_eq!(text.as_deref(), Some("inspect surface"));
    let transform = placement.as_ref().expect("annotation placement");
    assert_eq!(transform.rows()[0][3], 10.0);
    assert_eq!(transform.rows()[1][3], 20.0);
    assert_eq!(transform.rows()[2][3], 30.0);
}

#[test]
fn composite_presentation_text_does_not_depend_on_set_order() {
    use cadmpeg_ir::pmi::PmiDefinition;

    let result = decode_inline(
        "#1=TEXT_LITERAL('first',$,'left',.RIGHT.,$);
#2=TEXT_LITERAL('second',$,'left',.RIGHT.,$);
#3=COMPOSITE_TEXT('composite',(#1,#2));
#4=ANNOTATION_TEXT_OCCURRENCE('note',(),#3);",
    );

    let PmiDefinition::Presentation(presentation) = &result.ir().model.pmi[0].definition else {
        panic!("composite annotation is not presentation PMI")
    };
    let text = &presentation.text;
    assert!(text.is_none());
    assert!(has_loss(
        &result.report().losses,
        StepLossCode::PresentationAnnotationTextUnordered.kind(),
        &["2 reachable text carriers"]
    ));
    for id in [1, 2, 3] {
        assert!(
            retains_record_number(result.ir(), id),
            "ambiguous text carrier #{id} was not retained"
        );
    }
}

#[test]
fn presentation_graph_search_does_not_hide_unmodeled_tessellated_carriers() {
    let result = decode_patched(
        include_str!("../../../tests/fixtures/ap242_presentation_pmi.p21"),
        &[
            (
                "#7=TEXT_LITERAL('inspect surface',#6,'left',.RIGHT.,$);",
                "#7=(GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('') TEXT_LITERAL('inspect surface',#6,'left',.RIGHT.,$));",
            ),
            (
                "#8=ANNOTATION_TEXT_OCCURRENCE('surface note',(),#7);",
                "#8=(TESSELLATED_GEOMETRIC_SET((#11)) ANNOTATION_TEXT_OCCURRENCE() ANNOTATION_OCCURRENCE() DRAUGHTING_ANNOTATION_OCCURRENCE() GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('surface note') STYLED_ITEM((),#7));",
            ),
        ],
        "#11=(GEOMETRIC_REPRESENTATION_ITEM() REPRESENTATION_ITEM('tess carrier') TESSELLATED_GEOMETRIC_SET((#12)) TESSELLATED_ITEM());\n#12=TESSELLATED_CURVE_SET('tess curve',#13,((1,2)));\n#13=COORDINATES_LIST('',((0.,0.,0.),(1.,0.,0.)));",
    );

    assert!(
        retains_record_number(result.ir(), 11),
        "unmodeled tessellated wrapper #11 was not retained"
    );
    for id in [12, 13] {
        assert!(
            !retains_record_number(result.ir(), id),
            "decoded tessellated curve carrier #{id} was retained as opaque"
        );
    }
    assert!(result
        .ir()
        .geometry
        .curves
        .iter()
        .any(|curve| curve.id.as_str() == "step:data:curve#12"));
}

#[test]
fn styled_free_curve_is_a_reachable_source_carrier() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
         #2=CARTESIAN_POINT('',(1.,0.,0.));
         #7=POLYLINE('',(#1,#2));
         #10=STYLED_ITEM('',(),#7);",
    );
    assert_curve_source(result.ir(), "step:data:curve#7", "#10");
    assert_carrier_reachable(result.ir(), "step:data:curve#7");
}

#[test]
fn overriding_style_suppresses_the_base_binding() {
    let result = decode_inline(
        "#1=COLOUR_RGB('blue',0.,0.,1.);
#2=PRESENTATION_STYLE_ASSIGNMENT((#1));
#3=COLOUR_RGB('red',1.,0.,0.);
#4=PRESENTATION_STYLE_ASSIGNMENT((#3));
#10=STYLED_ITEM('',(#2),#20);
#11=OVER_RIDING_STYLED_ITEM('',(#4),#20,#10);
#20=SOURCE_ITEM();",
    );
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    let binding = &result.ir().model.appearance_bindings[0];
    let appearance = result
        .ir()
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.id == binding.appearance)
        .expect("overriding appearance");
    let color = appearance.base_color.expect("override color");
    assert_eq!((color.r(), color.g(), color.b()), (1.0, 0.0, 0.0));
}

#[test]
fn independent_face_style_permutations_do_not_select_by_instance_order() {
    for input in [
        include_bytes!("tests/data/ap05_independent_styles_first.p21").as_slice(),
        include_bytes!("tests/data/ap05_independent_styles_reordered.p21").as_slice(),
    ] {
        let result = decode_source(input);
        let face = result
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id.as_str() == "step:data:face#29")
            .expect("styled face");
        assert!(face.color.is_none());

        let bindings = result
            .ir()
            .model
            .appearance_bindings
            .iter()
            .filter(|binding| {
                matches!(
                    &binding.target.entity,
                    cadmpeg_ir::appearance::AppearanceTarget::Face(face)
                        if face.as_str() == "step:data:face#29"
                )
            })
            .collect::<Vec<_>>();
        assert_eq!(bindings.len(), 2);
        for (red, green, blue) in [(1.0, 0.0, 0.0), (0.0, 0.0, 1.0)] {
            assert!(result.ir().model.appearances.iter().any(|appearance| {
                appearance.base_color.is_some_and(|color| {
                    color.r() == red && color.g() == green && color.b() == blue
                })
            }));
        }
        assert!(has_loss(
            &result.report().losses,
            StepLossCode::ConflictingScalarColors.kind(),
            &["#47", "#76", "scalar color omitted"]
        ));
        assert_valid(result.ir());
    }
}

#[test]
fn independent_same_rgb_styles_choose_lower_alpha_for_scalar_color() {
    const EPS_ALPHA: f64 = 0.000_001;

    let result = decode_patched(
        include_str!("tests/data/ap05_independent_styles_first.p21"),
        &[
            (
                "#60=COLOUR_RGB('independent blue',0.,0.,1.);",
                "#60=COLOUR_RGB('independent red transparent',1.,0.,0.);",
            ),
            (
                "#43=SURFACE_STYLE_FILL_AREA(#42);",
                "#43=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.CONSTANT_SHADING.,#40,(#77));",
            ),
            (
                "#63=SURFACE_STYLE_FILL_AREA(#62);",
                "#63=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.CONSTANT_SHADING.,#60,(#78));",
            ),
        ],
        "#77=SURFACE_STYLE_TRANSPARENT(0.25);\n#78=SURFACE_STYLE_TRANSPARENT(0.75);",
    );
    let face = result
        .ir()
        .geometry
        .faces
        .iter()
        .find(|face| face.id.as_str() == "step:data:face#29")
        .expect("styled face");
    let color = shown_color(result.ir(), &face.id).expect("same-RGB face color");
    assert!((color.a() - 0.25).abs() < EPS_ALPHA);
    assert!(!result
        .report()
        .losses
        .iter()
        .any(|loss| { loss.code == StepLossCode::ConflictingScalarColors.kind() }));
    assert_valid(result.ir());
}

#[test]
fn same_type_surface_colors_do_not_select_by_alpha_or_source_order() {
    let source = "#1=COLOUR_RGB('red',1.,0.,0.);
#2=COLOUR_RGB('blue',0.,0.,1.);
#3=SURFACE_STYLE_TRANSPARENT(0.25);
#4=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.CONSTANT_SHADING.,#1,(#3));
#5=SURFACE_STYLE_TRANSPARENT(0.75);
#6=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.CONSTANT_SHADING.,#2,(#5));
#7=PRESENTATION_STYLE_ASSIGNMENT((#4,#6));
#8=STYLED_ITEM('',(#7),#9);
#9=(ADVANCED_FACE() FACE_SURFACE());";
    let reordered = source.replace("(#4,#6)", "(#6,#4)");

    for input in [source, reordered.as_str()] {
        let result = decode_inline(input);
        assert!(result.ir().model.appearance_bindings.is_empty());
        assert!(has_loss(
            &result.report().losses,
            cadmpeg_ir::unknown::part::record_undecoded_kind(),
            &["STYLED_ITEM #8", "equal-precedence"]
        ));
        assert!(result
            .ir()
            .geometry
            .faces
            .iter()
            .all(|face| face.color.is_none()));
    }
}

#[test]
fn context_dependent_styles_remain_native_for_distinct_contexts() {
    let result = decode_source(include_bytes!("tests/data/ap08_context_styles.p21"));

    assert_eq!(result.ir().model.appearances.len(), 1);
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    assert!(matches!(
        &result.ir().model.appearance_bindings[0].target.entity,
        cadmpeg_ir::appearance::AppearanceTarget::Point(point)
            if point.as_str() == "step:data:point#13"
    ));
    assert!(has_loss(
        &result.report().losses,
        cadmpeg_ir::unknown::part::record_undecoded_kind(),
        &["#10 in #5", "#11 in #7"]
    ));
    assert_retains(
        result.ir(),
        &[
            "step:data:styled_item#12",
            "step:data:presentation_style_by_context#10",
            "step:data:presentation_style_by_context#11",
        ],
    );
    assert!(!retains_record(result.ir(), "step:data:styled_item#15"));
    assert!(result
        .ir()
        .geometry
        .points
        .iter()
        .any(|point| point.id.as_str() == "step:data:point#3"));
}

#[test]
fn context_style_retention_is_independent_of_style_set_order() {
    for source in [
        include_bytes!("tests/data/ap08_context_styles.p21").as_slice(),
        include_bytes!("tests/data/ap08_context_styles_reordered.p21").as_slice(),
    ] {
        let result = decode_source(source);
        assert!(result.ir().model.appearance_bindings.iter().all(|binding| {
            !matches!(
                &binding.target.entity,
                cadmpeg_ir::appearance::AppearanceTarget::Point(point)
                    if point.as_str() == "step:data:point#3"
            )
        }));
        assert!(has_loss(
            &result.report().losses,
            cadmpeg_ir::unknown::part::record_undecoded_kind(),
            &["#10 in #5", "#11 in #7"]
        ));
        let unknowns = result
            .ir()
            .native_unknowns("step")
            .expect("STEP unknown arena");
        for id in [
            "step:data:styled_item#12",
            "step:data:presentation_style_by_context#10",
            "step:data:presentation_style_by_context#11",
        ] {
            assert!(
                unknowns.iter().any(|record| record.id.as_str() == id),
                "missing {id}"
            );
        }
    }
}

#[test]
fn complex_representation_invisibility_reaches_surface_body() {
    let decoded = decode_patched(
        include_str!("../../../tests/fixtures/ap242_tessellation.p21"),
        &[(
            "#39=MANIFOLD_SURFACE_SHAPE_REPRESENTATION('',(#38),#2);",
            "#39=(CHARACTERIZED_REPRESENTATION() REPRESENTATION('',(#38),#2) MANIFOLD_SURFACE_SHAPE_REPRESENTATION());",
        )],
        "#91=INVISIBILITY((#39));",
    );

    let body = decoded
        .ir()
        .geometry
        .bodies
        .iter()
        .find(|body| body.id.as_str() == "step:data:body#38")
        .expect("surface body");
    assert_eq!(body.visible, Some(false));
    assert!(!has_loss(
        &decoded.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["INVISIBILITY #91 targets unsupported item #39"]
    ));
}

#[test]
fn styled_item_invisibility_is_binding_scoped() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('surface origin',(0.,0.,0.));
#2=DIRECTION('surface normal',(0.,0.,1.));
#3=DIRECTION('surface u',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('surface placement',#1,#2,#3);
#5=PLANE('styled surface',#4);
#6=COLOUR_RGB('red',1.,0.,0.);
#7=SURFACE_STYLE_RENDERING(#6,$,$,$,$,$);
#8=PRESENTATION_STYLE_ASSIGNMENT((#7));
#9=STYLED_ITEM('',(#8),#5);
#10=COLOUR_RGB('blue',0.,0.,1.);
#11=SURFACE_STYLE_RENDERING(#10,$,$,$,$,$);
#12=PRESENTATION_STYLE_ASSIGNMENT((#11));
#13=STYLED_ITEM('',(#12),#5);
#14=INVISIBILITY((#13));",
    );
    let bindings = result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .filter(|binding| {
            matches!(
                &binding.target.entity,
                cadmpeg_ir::appearance::AppearanceTarget::Surface(surface)
                    if surface.as_str() == "step:data:surface#5"
            )
        })
        .collect::<Vec<_>>();
    assert_eq!(bindings.len(), 2);
    assert!(bindings
        .iter()
        .all(|binding| binding.source_entity_id.is_none()));
    let rgb = |binding: &&cadmpeg_ir::appearance::AppearanceBinding| {
        result
            .ir()
            .model
            .appearances
            .iter()
            .find(|appearance| appearance.id == binding.appearance)
            .and_then(|appearance| appearance.base_color)
            .map(|color| [color.r(), color.g(), color.b()])
    };
    assert!(bindings.iter().any(|binding| {
        rgb(binding) == Some([0.0, 0.0, 1.0]) && binding.visible == Some(false)
    }));
    assert!(bindings
        .iter()
        .any(|binding| { rgb(binding) == Some([1.0, 0.0, 0.0]) && binding.visible.is_none() }));
    assert!(!has_loss(
        &result.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["INVISIBILITY #14 targets unsupported item #13"]
    ));
    assert!(!retains_record(result.ir(), "step:data:invisibility#14"));
}

#[test]
fn surface_style_transparency_transfers_to_appearance_alpha() {
    const EPS_ALPHA: f64 = 0.000_001;

    let result = decode_inline(
        "#1=CARTESIAN_POINT('surface origin',(0.,0.,0.));
#2=DIRECTION('surface normal',(0.,0.,1.));
#3=DIRECTION('surface u',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('surface placement',#1,#2,#3);
#5=PLANE('styled surface',#4);
#6=COLOUR_RGB('red',1.,0.,0.);
#7=SURFACE_STYLE_TRANSPARENT(0.25);
#8=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.CONSTANT_SHADING.,#6,(#7));
#9=SURFACE_SIDE_STYLE('',(#8));
#10=SURFACE_STYLE_USAGE(.BOTH.,#9);
#11=PRESENTATION_STYLE_ASSIGNMENT((#10));
#12=STYLED_ITEM('',(#11),#5);
#13=SURFACE_STYLE_TRANSPARENT(0.75);
#14=SURFACE_STYLE_RENDERING_WITH_PROPERTIES(.CONSTANT_SHADING.,#6,(#13));
#15=SURFACE_SIDE_STYLE('',(#14));
#16=SURFACE_STYLE_USAGE(.BOTH.,#15);
#17=PRESENTATION_STYLE_ASSIGNMENT((#16));
#18=STYLED_ITEM('',(#17),#5);",
    );

    let alphas = result
        .ir()
        .model
        .appearances
        .iter()
        .filter_map(|appearance| appearance.base_color.map(cadmpeg_ir::topology::Color::a))
        .collect::<Vec<_>>();
    assert_eq!(alphas.len(), 2);
    assert!(alphas.iter().any(|alpha| (*alpha - 0.75).abs() < EPS_ALPHA));
    assert!(alphas.iter().any(|alpha| (*alpha - 0.25).abs() < EPS_ALPHA));
    assert!(result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Surface(surface)
                if surface.as_str() == "step:data:surface#5"
        )));
}

/// ISO 10303-46 admits `SURFACE_STYLE_TRANSPARENT` in a surface side style
/// only through a rendering's properties, so one listed directly in the side
/// style leaves the color opaque and is reported.
#[test]
fn a_transparency_listed_outside_a_rendering_is_reported() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('surface origin',(0.,0.,0.));
#2=DIRECTION('surface normal',(0.,0.,1.));
#3=DIRECTION('surface u',(1.,0.,0.));
#4=AXIS2_PLACEMENT_3D('surface placement',#1,#2,#3);
#5=PLANE('styled surface',#4);
#6=COLOUR_RGB('red',1.,0.,0.);
#7=SURFACE_STYLE_TRANSPARENT(0.25);
#8=SURFACE_STYLE_RENDERING(.CONSTANT_SHADING.,#6);
#9=SURFACE_SIDE_STYLE('',(#8,#7));
#10=SURFACE_STYLE_USAGE(.BOTH.,#9);
#11=PRESENTATION_STYLE_ASSIGNMENT((#10));
#12=STYLED_ITEM('',(#11),#5);",
    );

    let alphas = result
        .ir()
        .model
        .appearances
        .iter()
        .filter_map(|appearance| appearance.base_color.map(cadmpeg_ir::topology::Color::a))
        .collect::<Vec<_>>();
    assert_eq!(alphas, vec![1.0]);
    assert!(has_loss(
        &result.report().losses,
        StepLossCode::SurfaceTransparencyMisplaced.kind(),
        &["SURFACE_SIDE_STYLE #9", "#7"]
    ));
}

#[test]
fn duplicate_surface_transparency_properties_do_not_select_by_set_order() {
    for input in [
        include_bytes!("tests/data/ap10_duplicate_transparency_first.p21").as_slice(),
        include_bytes!("tests/data/ap10_duplicate_transparency_reordered.p21").as_slice(),
    ] {
        let result = decode_source(input);
        let appearance = result
            .ir()
            .model
            .appearances
            .iter()
            .find(|appearance| {
                appearance
                    .base_color
                    .is_some_and(|color| color.r() == 1.0 && color.g() == 0.0 && color.b() == 0.0)
            })
            .expect("red appearance");
        assert_eq!(appearance.base_color.expect("appearance color").a(), 1.0);
        assert!(has_loss(
            &result.report().losses,
            StepLossCode::SurfaceTransparencyConflict.kind(),
            &[
                "rendering #12",
                "#10=0.25",
                "#11=0.75",
                "transparency omitted"
            ]
        ));
        assert_valid(result.ir());
    }
}

#[track_caller]
fn assert_binding_hidden(
    result: &cadmpeg_ir::codec::DecodeResult,
    is_target: impl Fn(&cadmpeg_ir::appearance::AppearanceTarget) -> bool,
    warning: &str,
) {
    let binding = result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .find(|binding| is_target(&binding.target.entity))
        .expect("styled item appearance binding");
    assert_eq!(binding.visible, Some(false));
    assert!(!has_loss(
        &result.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &[warning]
    ));
}

#[test]
fn point_style_invisibility_on_a_point_set_is_binding_scoped() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('point',(0.,0.,0.));
#2=GEOMETRIC_CURVE_SET('point set',(#1));
#3=COLOUR_RGB('red',1.,0.,0.);
#4=PRE_DEFINED_MARKER('dot');
#5=POINT_STYLE('point style',#4,1.,#3);
#6=PRESENTATION_STYLE_ASSIGNMENT((#5));
#7=STYLED_ITEM('',(#6),#2);
#8=INVISIBILITY((#7));",
    );
    assert_binding_hidden(
        &result,
        |target| matches!(target, cadmpeg_ir::appearance::AppearanceTarget::Point(id) if id.as_str() == "step:data:point#1"),
        "INVISIBILITY #8 targets unsupported item #7",
    );
}

#[test]
fn invisibility_on_a_base_styled_item_hides_overriding_bindings() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('start',(0.,0.,0.));
#2=CARTESIAN_POINT('end',(1.,0.,0.));
#3=POLYLINE('line',(#1,#2));
#4=COLOUR_RGB('red',1.,0.,0.);
#5=CURVE_STYLE('line style',1.,.POSITIVE.,#4);
#6=PRESENTATION_STYLE_ASSIGNMENT((#5));
#7=STYLED_ITEM('',(#6),#3);
#8=OVER_RIDING_STYLED_ITEM('',(#6),#3,#7);
#9=INVISIBILITY((#7));",
    );
    assert_binding_hidden(
        &result,
        |target| matches!(target, cadmpeg_ir::appearance::AppearanceTarget::Curve(id) if id.as_str() == "step:data:curve#3"),
        "INVISIBILITY #9 targets unsupported item #7",
    );
}

#[test]
fn presentation_layer_invisibility_is_layer_scoped() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('layer point',(0.,0.,0.));
#2=PRESENTATION_LAYER_ASSIGNMENT('hidden layer','',(#1));
#3=INVISIBILITY((#2));",
    );
    let layer = result
        .ir()
        .model
        .presentation_layers
        .iter()
        .find(|layer| layer.name == "hidden layer")
        .expect("hidden presentation layer");
    assert_eq!(layer.visible, Some(false));
    assert!(!has_loss(
        &result.report().losses,
        StepLossCode::DecodeWarning.kind(),
        &["INVISIBILITY #3 targets unsupported item #2"]
    ));
    assert!(!retains_record(result.ir(), "step:data:invisibility#3"));
}

#[test]
fn presentation_records_retain_non_color_geometry_owners() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(1.,0.,0.));
#3=POLYLINE('styled curve',(#1,#2));
#4=CURVE_STYLE('line style',$,$,$);
#5=PRESENTATION_STYLE_ASSIGNMENT((#4));
#6=STYLED_ITEM('',(#5),#3);
#7=DIRECTION('',(0.,0.,1.));
#8=AXIS2_PLACEMENT_3D('',#1,#7,$);
#9=PLANE('annotation support',#8);
#10=ANNOTATION_PLANE('annotation plane',(),#9,());",
    );

    let curve = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "step:data:curve#3")
        .expect("styled curve");
    assert_eq!(
        curve
            .source_object
            .as_ref()
            .expect("styled curve owner")
            .object_id,
        "#6"
    );
    let surface = result
        .ir()
        .geometry
        .surfaces
        .iter()
        .find(|surface| surface.id.as_str() == "step:data:surface#9")
        .expect("annotation support surface");
    assert_eq!(
        surface
            .source_object
            .as_ref()
            .expect("annotation plane owner")
            .object_id,
        "#10"
    );
    assert_valid(result.ir());
}

#[test]
fn complex_styled_item_decodes_color_and_owns_its_curve() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=CARTESIAN_POINT('',(1.,0.,0.));
#3=POLYLINE('styled curve',(#1,#2));
#4=COLOUR_RGB('red',1.,0.,0.);
#5=PRESENTATION_STYLE_ASSIGNMENT((#4));
#6=(ANNOTATION_CURVE_OCCURRENCE() STYLED_ITEM((#5),#3));
#7=COLOUR_RGB('blue',0.,0.,1.);
#8=PRESENTATION_STYLE_ASSIGNMENT((#7));
#9=(ANNOTATION_CURVE_OCCURRENCE() OVER_RIDING_STYLED_ITEM((#8),#3,#6));",
    );

    let curve = result
        .ir()
        .geometry
        .curves
        .iter()
        .find(|curve| curve.id.as_str() == "step:data:curve#3")
        .expect("complex styled curve");
    assert_eq!(
        curve
            .source_object
            .as_ref()
            .expect("complex styled curve owner")
            .object_id,
        "#6"
    );
    assert!(result.ir().model.appearance_bindings.iter().any(|binding| {
        matches!(
            &binding.target.entity,
            cadmpeg_ir::appearance::AppearanceTarget::Curve(ref curve)
                if curve.as_str() == "step:data:curve#3"
        )
    }));
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    let appearance = result
        .ir()
        .model
        .appearances
        .iter()
        .find(|appearance| appearance.id == result.ir().model.appearance_bindings[0].appearance)
        .expect("overriding appearance");
    assert_eq!(appearance.name.as_deref(), Some("blue"));
    assert!(result
        .ir()
        .native_unknowns("step")
        .expect("STEP unknown arena")
        .iter()
        .all(|record| record.id.as_str() != "step:data:styled_item#6"));
    assert_valid(result.ir());
}

#[test]
fn complex_colour_rgb_inherits_name_and_components() {
    let result = decode_inline(
        "#1=(COLOUR_RGB(1.,0.,0.) COLOUR_SPECIFICATION('red') COLOUR());
#2=PRESENTATION_STYLE_ASSIGNMENT((#1));
#3=STYLED_ITEM('',(#2),#4);
#4=SOURCE_ITEM();",
    );
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    let appearance = result
        .ir()
        .model
        .appearances
        .first()
        .expect("complex RGB appearance");
    assert_eq!(appearance.name.as_deref(), Some("red"));
    assert_eq!(appearance.base_color.unwrap().r(), 1.0);
}

#[test]
fn complex_surface_targets_use_surface_style_domain() {
    let result = decode_inline(
        "#1=COLOUR_RGB('red',1.,0.,0.);
#2=COLOUR_RGB('blue',0.,0.,1.);
#3=CURVE_STYLE('',#1,$,$);
#4=SURFACE_STYLE_RENDERING(#2,$,$,$,$,$);
#5=PRESENTATION_STYLE_ASSIGNMENT((#3,#4));
#6=STYLED_ITEM('',(#5),#7);
#7=(ADVANCED_FACE() FACE_SURFACE());",
    );
    assert_sole_opaque_color(result.ir(), 0.0, 0.0, 1.0);
}

#[test]
fn surface_style_usage_permutations_keep_positive_side_scalar_color() {
    for input in [
        include_bytes!("tests/data/ap06_surface_sides_positive_negative_first.p21").as_slice(),
        include_bytes!("tests/data/ap06_surface_sides_positive_negative_reordered.p21").as_slice(),
    ] {
        let result = decode_source(input);
        assert_eq!(result.ir().model.appearances.len(), 1);
        assert_eq!(
            result.ir().model.appearances[0].base_color,
            Some(cadmpeg_ir::topology::Color::new(0.0, 1.0, 0.0, 1.0).expect("valid color"))
        );
        let face = result
            .ir()
            .geometry
            .faces
            .iter()
            .find(|face| face.id.as_str() == "step:data:face#29")
            .expect("styled face");
        assert_eq!(
            shown_color(result.ir(), &face.id),
            cadmpeg_ir::topology::Color::new(0.0, 1.0, 0.0, 1.0)
        );
        assert!(result.report().losses.is_empty());
        assert_valid(result.ir());
    }
}

#[test]
fn curve_targets_use_curve_style_domain() {
    let result = decode_inline(
        "#1=COLOUR_RGB('surface',1.,0.,0.);
#2=SURFACE_STYLE_RENDERING(#1,$,$,$,$,$);
#3=COLOUR_RGB('curve',0.,1.,0.);
#4=CURVE_STYLE('',#3,$,$);
#5=PRESENTATION_STYLE_ASSIGNMENT((#2,#4));
#6=STYLED_ITEM('',(#5),#7);
#7=POLYLINE('styled curve',());",
    );
    assert_sole_opaque_color(result.ir(), 0.0, 1.0, 0.0);
}

#[test]
fn point_targets_use_point_style_domain() {
    let result = decode_inline(
        "#1=COLOUR_RGB('surface',1.,0.,0.);
#2=SURFACE_STYLE_RENDERING(#1,$,$,$,$,$);
#3=COLOUR_RGB('point',0.,1.,0.);
#4=POINT_STYLE('',.DOT.,POSITIVE_LENGTH_MEASURE(1.),#3);
#5=PRESENTATION_STYLE_ASSIGNMENT((#2,#4));
#6=STYLED_ITEM('',(#5),#7);
#7=CARTESIAN_POINT('styled point',(0.,0.,0.));",
    );
    assert_sole_opaque_color(result.ir(), 0.0, 1.0, 0.0);
}

#[test]
fn null_style_branch_does_not_suppress_a_sibling_color() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=COLOUR_RGB('red',1.,0.,0.);
#3=PRESENTATION_STYLE_ASSIGNMENT((NULL_STYLE(.NULL.),#2));
#4=STYLED_ITEM('',(#3),#1);",
    );
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
}

#[test]
fn complex_null_style_inherited_partial_suppresses_false_color_warning() {
    let result = decode_inline(
        "#1=CARTESIAN_POINT('',(0.,0.,0.));
#2=(PRESENTATION_STYLE_ASSIGNMENT(()) STYLE_ASSIGNMENT((NULL_STYLE(.NULL.))));
#3=STYLED_ITEM('',(#2),#1);",
    );
    assert!(!reports_loss(
        result.report(),
        "STYLED_ITEM #3 has no resolved surface color"
    ));
}

#[test]
fn body_layers_and_visibility_cover_every_region_shape_item() {
    use cadmpeg_ir::ids::LayerId;
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    let mut region = ir.geometry.regions[0].clone();
    region.id = "zzzz:test:region#second"
        .try_into()
        .expect("valid identity");
    ir.geometry.regions.push(region);
    ir.geometry.bodies[0].visible = Some(false);
    ir.model.presentation_layers.push(PresentationLayer {
        items: std::collections::BTreeSet::from([PresentationItem::Body { body }.into()]),
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#body").expect("identity grammar"),
            "all body regions".into(),
        )
    });

    let bytes = written_step(&ir, StepSchema::Ap214).0;
    let (exchange, diagnostics) =
        crate::test_support::with_service_context(bytes.as_bytes(), crate::parse::parse_inner)
            .expect("parse body presentation");
    assert!(diagnostics.is_empty());
    let layer = exchange
        .records()
        .values()
        .find(|record| {
            record
                .partials
                .iter()
                .any(|partial| partial.name == "PRESENTATION_LAYER_ASSIGNMENT")
        })
        .expect("body presentation layer");
    let layer_partial = layer
        .partials
        .iter()
        .find(|partial| partial.name == "PRESENTATION_LAYER_ASSIGNMENT")
        .unwrap();
    let crate::parse::Value::List(layer_items) = &layer_partial.parameters[2] else {
        panic!("layer items are not an aggregate")
    };
    assert_eq!(layer_items.len(), 2);
    let visibility = exchange
        .records()
        .values()
        .find(|record| {
            record
                .partials
                .iter()
                .any(|partial| partial.name == "INVISIBILITY")
        })
        .expect("body invisibility");
    let visibility_partial = visibility
        .partials
        .iter()
        .find(|partial| partial.name == "INVISIBILITY")
        .unwrap();
    let crate::parse::Value::List(hidden_items) = &visibility_partial.parameters[0] else {
        panic!("visibility items are not an aggregate")
    };
    assert_eq!(hidden_items.len(), 2);
}

#[test]
pub(crate) fn presentation_reader_normalizes_invalid_layer_and_common_datum_inputs() {
    use cadmpeg_ir::pmi::PmiDefinition;
    use cadmpeg_ir::presentation::PresentationItem;

    let result = decode_inline(
        "#1=PRESENTATION_LAYER_ASSIGNMENT('','',());
#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);
#7=DATUM('',$,#5,.F.,'A');
#8=DATUM_SYSTEM('system','',#5,.F.,(#20));
#20=DATUM_REFERENCE_COMPARTMENT('',$,#5,.F.,COMMON_DATUM_LIST((#21)),());
#21=DATUM_REFERENCE_ELEMENT('',$,#5,.F.,#7,());
#30=PLUS_MINUS_TOLERANCE(#31,#32);
#31=UNKNOWN_LIMIT();
#32=UNKNOWN_CHARACTERISTIC();
#40=PRESENTATION_LAYER_ASSIGNMENT('inspection','',(#30));
#41=PRESENTATION_LAYER_ASSIGNMENT('invalid empty set','',());
#99=UNRESOLVED_PRODUCT();",
    );
    assert_eq!(result.ir().model.presentation_layers.len(), 1);
    assert_eq!(result.ir().model.presentation_layers[0].name, "inspection");
    assert!(matches!(
        result.ir().model.presentation_layers[0].items.iter().map(|item| &item.entity).collect::<Vec<_>>().as_slice(),
        [PresentationItem::Source { source_id }] if source_id == "#30"
    ));
    assert!(result.ir().model.pmi.iter().any(|annotation| matches!(
        &annotation.definition,
        PmiDefinition::DatumSystem { references }
            if references.len() == 1
    )));
    assert_valid(result.ir());
}

#[test]
fn presentation_reader_resolves_complex_datum_reference_inheritance() {
    use cadmpeg_ir::pmi::PmiDefinition;

    let result = decode_inline(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);
#7=DATUM('',$,#5,.F.,'A');
#8=DATUM_SYSTEM('system','',#5,.F.,(#20));
#20=(DATUM_REFERENCE_COMPARTMENT() GENERAL_DATUM_REFERENCE(COMMON_DATUM_LIST((#21)),(#22)) SHAPE_ASPECT('','',#5,.F.));
#21=(DATUM_REFERENCE_ELEMENT() GENERAL_DATUM_REFERENCE(#7,()) SHAPE_ASPECT('','',#5,.F.));
#22=DATUM_REFERENCE_MODIFIER_WITH_VALUE(.DISTANCE.,#23);
#23=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE(0.2),#1);
#99=UNRESOLVED_PRODUCT();",
    );
    let system = result
        .ir()
        .model
        .pmi
        .iter()
        .find(|annotation| annotation.name.as_deref() == Some("system"))
        .expect("complex datum system");
    assert!(matches!(
        &system.definition,
        PmiDefinition::DatumSystem { references }
            if references.as_slice().len() == 1
                && references.as_slice()[0].datum.as_str() == "step:presentation:pmi#7"
                && references.as_slice()[0].modifiers == [cadmpeg_ir::pmi::modifiers::DatumModifier::Distance {
                        distance: cadmpeg_ir::scalar::Length::new(0.2).expect("finite")
                    }]
    ));
    assert!(result
        .report()
        .losses
        .iter()
        .all(|loss| { !loss.message.contains("DATUM_REFERENCE_COMPARTMENT #20") }));
}

#[test]
pub(crate) fn hidden_body_geometry_and_visibility_round_trip() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].visible = Some(false);
    let (s, report) = written_step(&ir, StepSchema::Ap214);
    assert!(s.contains("MANIFOLD_SOLID_BREP"));
    assert!(s.contains("ADVANCED_FACE"));
    assert!(s.contains("INVISIBILITY"));
    assert!(report.losses.is_empty());
    let decoded = decode_source(s.into_bytes());
    assert_eq!(decoded.ir().geometry.bodies[0].visible, Some(false));

    let mut transformed = unit_cube().expect("unit cube fixture is admitted");
    transformed.geometry.bodies[0].visible = Some(false);
    transformed.geometry.bodies[0].transform = Some(
        cadmpeg_ir::transform::Transform::affine([
            [1.0, 0.0, 0.0, 10.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
        ])
        .expect("affine transform"),
    );
    let transformed_text = export(&transformed);
    assert!(transformed_text.contains("MAPPED_ITEM"));
    assert!(transformed_text.contains("ADVANCED_BREP_SHAPE_REPRESENTATION"));
    let decoded = decode_source(transformed_text);
    assert_eq!(decoded.ir().geometry.bodies[0].visible, Some(false));

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].visible = Some(true);
    let s = export(&ir);
    assert!(s.contains("MANIFOLD_SOLID_BREP"));
}

#[test]
pub(crate) fn body_color_becomes_per_face_styled_item_presentation() {
    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    ir.geometry.bodies[0].color =
        Some(cadmpeg_ir::topology::Color::new(0.25, 0.5, 0.75, 1.0).expect("valid color"));
    let face_count = ir.geometry.faces.len();
    let s = export(&ir);
    assert!(s.contains("COLOUR_RGB('',0.25,0.5,0.75)"));
    assert!(s.contains("MECHANICAL_DESIGN_GEOMETRIC_PRESENTATION_REPRESENTATION"));
    let styled: Vec<&str> = s.lines().filter(|l| l.contains("STYLED_ITEM")).collect();
    assert_eq!(styled.len(), face_count);
    let solid = s
        .lines()
        .find(|line| line.contains("MANIFOLD_SOLID_BREP"))
        .and_then(|line| line.split(" =").next())
        .unwrap()
        .to_string();
    for item in &styled {
        let target = item
            .rsplit_once(',')
            .map(|(_, tail)| tail.trim_end_matches(");").to_string())
            .unwrap();
        assert_ne!(target, solid, "body color must not style the solid");
        assert!(
            s.lines()
                .any(|line| line.starts_with(&format!("{target} = ADVANCED_FACE"))),
            "styled item must reference a face"
        );
    }
}

#[test]
pub(crate) fn face_appearance_binding_styles_the_advanced_face() {
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::ids::AppearanceId;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let face = ir.geometry.faces[0].id.clone();
    ir.model.appearances.push(bare_appearance(
        AppearanceId::mint("test:model:appearance#black".to_string()).expect("identity grammar"),
        None,
        Some(cadmpeg_ir::topology::Color::new(0.125, 0.125, 0.125, 1.0).expect("valid color")),
    ));
    ir.model.appearance_bindings.push(bare_binding(
        "test:model:appearance-binding#face",
        AppearanceTarget::Face(face),
        AppearanceId::mint("test:model:appearance#black".to_string()).expect("identity grammar"),
    ));
    let s = export(&ir);
    assert!(s.contains("COLOUR_RGB('',0.125,0.125,0.125)"));
    let styled: Vec<&str> = s.lines().filter(|l| l.contains("STYLED_ITEM")).collect();
    assert_eq!(styled.len(), 1);
    let target = styled[0]
        .rsplit_once(',')
        .map(|(_, tail)| tail.trim_end_matches(");").to_string())
        .unwrap();
    let face_line = s
        .lines()
        .find(|line| line.starts_with(&format!("{target} = ADVANCED_FACE")));
    assert!(face_line.is_some(), "styled item must reference a face");
}

#[test]
fn vertex_appearance_binding_styles_the_vertex_point() {
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::ids::AppearanceId;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let vertex = ir.geometry.vertices[0].id.clone();
    ir.model.appearances.push(bare_appearance(
        AppearanceId::mint("test:model:appearance#vertex".to_string()).expect("identity grammar"),
        Some("vertex green"),
        Some(cadmpeg_ir::topology::Color::new(0.125, 0.75, 0.25, 1.0).expect("valid color")),
    ));
    ir.model.appearance_bindings.push(bare_binding(
        "test:model:appearance-binding#vertex",
        AppearanceTarget::Vertex(vertex),
        AppearanceId::mint("test:model:appearance#vertex".to_string()).expect("identity grammar"),
    ));

    let text = export(&ir);
    assert!(text.contains("POINT_STYLE"));
    assert!(text.contains("COLOUR_RGB('vertex green',0.125,0.75,0.25)"));

    let decoded = decode_source(text);
    assert!(decoded
        .ir()
        .model
        .appearance_bindings
        .iter()
        .any(|binding| {
            matches!(
                &binding.target.entity,
                AppearanceTarget::Vertex(vertex) if vertex.as_str().starts_with("step:data:vertex#")
            )
        }));
}

#[test]
fn point_presentation_layer_writes_the_cartesian_point_carrier() {
    use cadmpeg_ir::ids::LayerId;
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let point = ir.geometry.points[0].id.clone();
    ir.model.presentation_layers.push(PresentationLayer {
        description: Some("standalone points".to_string()),
        items: std::collections::BTreeSet::from([PresentationItem::Point { point }.into()]),
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#point".to_string()).expect("identity grammar"),
            "point layer".to_string(),
        )
    });

    let (text, report) = written_step(&ir, StepSchema::Ap214);
    assert!(!report.losses.iter().any(|loss| {
        loss.message
            .contains("layer 'point layer' has 1 item(s) without a writable STEP carrier")
    }));
    assert!(text.contains("PRESENTATION_LAYER_ASSIGNMENT('point layer','standalone points',"));
}

#[test]
fn presentation_layer_round_trips_product_occurrence_and_pmi_items() {
    use cadmpeg_ir::ids::{LayerId, OccurrenceId, PmiId, ProductDefinitionId};
    use cadmpeg_ir::pmi::{PmiAnnotation, PmiDefinition};
    use cadmpeg_ir::presentation::{PresentationItem, PresentationLayer};
    use cadmpeg_ir::products::{Occurrence, ProductDefinition, ProductDefinitionKind, Storage};
    use cadmpeg_ir::ExternalDocument;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let body = ir.geometry.bodies[0].id.clone();
    let parent_product =
        ProductDefinitionId::mint("test:model:product#parent").expect("identity grammar");
    let child_product =
        ProductDefinitionId::mint("test:model:product#child").expect("identity grammar");
    let child = OccurrenceId::mint("test:model:occurrence#child").expect("identity grammar");
    let mut parent = ProductDefinition::root(parent_product.clone(), ExternalDocument::default());
    parent.kind = Some(ProductDefinitionKind::Part);
    parent.source_name = Some("Parent assembly".into());
    parent.label = Some("Parent assembly".into());
    parent.occurrences = vec![child.clone()];
    let mut child_definition = ProductDefinition::new(child_product.clone(), Storage::Embedded);
    child_definition.kind = Some(ProductDefinitionKind::Part);
    child_definition.source_name = Some("Child part".into());
    child_definition.label = Some("Child part".into());
    child_definition.bodies = vec![body];
    ir.model
        .product_definitions
        .extend([parent, child_definition]);
    let mut child_occurrence = Occurrence::new(
        child.clone(),
        child_product,
        Some(
            Transform::affine([
                [1.0, 0.0, 0.0, 25.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
            ])
            .expect("affine transform"),
        ),
    );
    child_occurrence.name = Some("Child occurrence".into());
    ir.model.occurrences.push(child_occurrence);
    let annotation = PmiId::mint("test:model:pmi#note").expect("identity grammar");
    ir.model.pmi.push(PmiAnnotation {
        unstated: None,
        id: annotation.clone(),
        name: Some("inspection note".into()),
        visible: None,
        targets: Vec::new(),
        definition: PmiDefinition::Presentation(cadmpeg_ir::pmi::Presentation::new(
            Some("inspect this assembly".into()),
            Some(cadmpeg_ir::pmi::Placement::plane(Transform::identity())),
            Vec::new(),
        )),
        native_ref: None,
        native_options: NativeOptions::new(),
        source_settings: NativeOptions::new(),
    });
    ir.model.presentation_layers.push(PresentationLayer {
        items: std::collections::BTreeSet::from([
            PresentationItem::Product {
                product: parent_product,
            }
            .into(),
            PresentationItem::Occurrence { occurrence: child }.into(),
            PresentationItem::Pmi { annotation }.into(),
        ]),
        ..PresentationLayer::new(
            LayerId::mint("test:model:layer#mixed").expect("identity grammar"),
            "mixed layer".into(),
        )
    });

    let mut bytes = Vec::new();
    let report = write_step(
        &ir,
        &mut bytes,
        StepSchema::Ap242Edition3,
        &StepWriteOptions {
            ..StepWriteOptions::default()
        },
    )
    .expect("write mixed presentation layer");
    assert!(!report.losses.iter().any(|loss| {
        loss.message
            .contains("layer 'mixed layer' has 3 item(s) without a writable STEP carrier")
    }));

    let decoded = decode_source(bytes);
    let layer = decoded
        .ir()
        .model
        .presentation_layers
        .iter()
        .find(|layer| layer.name == "mixed layer")
        .expect("mixed presentation layer");
    let items = layer.items.iter().collect::<Vec<_>>();
    assert_eq!(items.len(), 3);
    assert!(matches!(&items[0].entity, PresentationItem::Product { .. }));
    assert!(matches!(
        &items[1].entity,
        PresentationItem::Occurrence { .. }
    ));
    assert!(matches!(&items[2].entity, PresentationItem::Pmi { .. }));
}

#[test]
pub(crate) fn face_override_wins_over_body_color_and_body_fills_the_rest() {
    use cadmpeg_ir::appearance::AppearanceTarget;
    use cadmpeg_ir::ids::AppearanceId;

    let mut ir = unit_cube().expect("unit cube fixture is admitted");
    let face_count = ir.geometry.faces.len();
    ir.geometry.bodies[0].color =
        Some(cadmpeg_ir::topology::Color::new(1.0, 1.0, 1.0, 1.0).expect("valid color"));
    let face = ir.geometry.faces[0].id.clone();
    ir.model.appearances.push(bare_appearance(
        AppearanceId::mint("test:model:appearance#black".to_string()).expect("identity grammar"),
        None,
        Some(cadmpeg_ir::topology::Color::new(0.0, 0.0, 0.0, 1.0).expect("valid color")),
    ));
    ir.model.appearance_bindings.push(bare_binding(
        "test:model:appearance-binding#face",
        AppearanceTarget::Face(face),
        AppearanceId::mint("test:model:appearance#black".to_string()).expect("identity grammar"),
    ));

    let s = export(&ir);
    assert!(s.contains("COLOUR_RGB('',1.,1.,1.)"));
    assert!(s.contains("COLOUR_RGB('',0.,0.,0.)"));
    let styled: Vec<&str> = s.lines().filter(|l| l.contains("STYLED_ITEM")).collect();
    assert_eq!(styled.len(), face_count);
    let mut per_style = std::collections::BTreeMap::<String, usize>::default();
    for item in &styled {
        let psa = item
            .split_once(",(")
            .and_then(|(_, tail)| tail.split(')').next())
            .unwrap()
            .to_string();
        *per_style.entry(psa).or_default() += 1;
    }
    let mut counts: Vec<usize> = per_style.values().copied().collect();
    counts.sort_unstable();
    assert_eq!(counts, vec![1, face_count - 1]);
}

#[test]
fn face_overriding_styled_item_keeps_body_styled_item_active_and_typed() {
    let source = include_str!("../../../tests/fixtures/ap214_sheet.p21")
        .replace("#47=OVER_RIDING_STYLED_ITEM('',(#46),#29,#67);\n", "")
        .replace("#67=STYLED_ITEM('',(#66),#29);\n", "");
    let end = source.rfind("ENDSEC;").expect("DATA section end");
    let mut with_styles = source;
    with_styles.insert_str(
        end,
        "#900=COLOUR_RGB('body_yellow',1.,1.,0.);\n\
         #901=FILL_AREA_STYLE_COLOUR('',#900);\n\
         #902=FILL_AREA_STYLE('',(#901));\n\
         #903=SURFACE_STYLE_FILL_AREA(#902);\n\
         #904=SURFACE_SIDE_STYLE('',(#903));\n\
         #905=SURFACE_STYLE_USAGE(.BOTH.,#904);\n\
         #906=PRESENTATION_STYLE_ASSIGNMENT((#905));\n\
         #907=STYLED_ITEM('',(#906),#31);\n\
         #910=COLOUR_RGB('face_red',1.,0.,0.);\n\
         #911=FILL_AREA_STYLE_COLOUR('',#910);\n\
         #912=FILL_AREA_STYLE('',(#911));\n\
         #913=SURFACE_STYLE_FILL_AREA(#912);\n\
         #914=SURFACE_SIDE_STYLE('',(#913));\n\
         #915=SURFACE_STYLE_USAGE(.BOTH.,#914);\n\
         #916=PRESENTATION_STYLE_ASSIGNMENT((#915));\n\
         #917=OVER_RIDING_STYLED_ITEM('',(#916),#29,#907);\n",
    );
    let result = decode_source(with_styles);
    let body_id = result.ir().geometry.bodies[0].id.clone();
    let appearance_color = |appearance_id: &cadmpeg_ir::ids::AppearanceId| {
        result
            .ir()
            .model
            .appearances
            .iter()
            .find(|a| a.id == *appearance_id)
            .and_then(|a| a.base_color)
            .expect("appearance base color")
    };
    let body_binding = result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .find(|binding| {
            matches!(
                &binding.target.entity,
                cadmpeg_ir::appearance::AppearanceTarget::Body(id) if *id == body_id
            )
        })
        .expect("body keeps its base yellow appearance binding");
    let body_color = appearance_color(&body_binding.appearance);
    assert_eq!(
        (body_color.r(), body_color.g(), body_color.b()),
        (1.0, 1.0, 0.0)
    );
    let face_binding = result
        .ir()
        .model
        .appearance_bindings
        .iter()
        .find(|binding| {
            matches!(
                &binding.target.entity,
                cadmpeg_ir::appearance::AppearanceTarget::Face(id)
                    if id.as_str() == "step:data:face#29"
            )
        })
        .expect("face keeps its override red appearance binding");
    let face_color = appearance_color(&face_binding.appearance);
    assert_eq!(
        (face_color.r(), face_color.g(), face_color.b()),
        (1.0, 0.0, 0.0)
    );
    for id in 900..=907 {
        assert!(
            !crate::test_support::retains_record_number(result.ir(), id),
            "base style chain record #{id} should be typed"
        );
    }
    assert_valid(result.ir());
}

#[test]
fn invisibility_hides_typed_styled_item_reference() {
    let result = decode_inline(
        "#1=COLOUR_RGB('red',1.,0.,0.);
#2=SURFACE_STYLE_RENDERING(#1,$,$,$,$,$);
#3=PRESENTATION_STYLE_ASSIGNMENT((#2));
#4=STYLED_ITEM('',(#3),#5);
#5=(ADVANCED_FACE() FACE_SURFACE());
#6=INVISIBILITY((STYLED_ITEM(#4)));",
    );
    assert_eq!(result.ir().model.appearance_bindings.len(), 1);
    assert_eq!(
        result.ir().model.appearance_bindings[0].visible,
        Some(false),
        "INVISIBILITY wrapping STYLED_ITEM(#4) in a typed select must hide the binding"
    );
}

#[test]
fn incompatible_style_branch_is_not_claimed_as_decoded() {
    let result = decode_inline(
        "#1=COLOUR_RGB('red',1.,0.,0.);
#2=COLOUR_RGB('blue',0.,0.,1.);
#3=CURVE_STYLE('',#1,$,$);
#4=SURFACE_STYLE_RENDERING(#2,$,$,$,$,$);
#5=PRESENTATION_STYLE_ASSIGNMENT((#3,#4));
#6=STYLED_ITEM('',(#5),#7);
#7=(ADVANCED_FACE() FACE_SURFACE());",
    );
    assert_sole_opaque_color(result.ir(), 0.0, 0.0, 1.0);
    for id in [1u64, 3] {
        assert!(
            crate::test_support::retains_record_number(result.ir(), id),
            "incompatible curve style record #{id} must not be silently claimed as decoded"
        );
    }
}

#[test]
fn curve_bounded_and_linear_extrusion_surfaces_use_surface_style_domain() {
    use super::StyleDomain;
    let domain_cases = [
        // Points and vertices
        ("CARTESIAN_POINT", StyleDomain::Point),
        ("APLL_POINT", StyleDomain::Point),
        ("APLL_POINT_WITH_SURFACE", StyleDomain::Point),
        ("VERTEX_POINT", StyleDomain::Point),
        ("VERTEX_SHELL", StyleDomain::Point),
        // Surfaces, faces, shells, and solids
        ("ADVANCED_FACE", StyleDomain::Surface),
        ("FACE", StyleDomain::Surface),
        ("FACE_SURFACE", StyleDomain::Surface),
        ("ORIENTED_FACE", StyleDomain::Surface),
        ("SUBFACE", StyleDomain::Surface),
        ("COMPLEX_TRIANGULATED_FACE", StyleDomain::Surface),
        ("TESSELLATED_FACE", StyleDomain::Surface),
        ("TRIANGULATED_FACE", StyleDomain::Surface),
        ("PLANE", StyleDomain::Surface),
        ("CYLINDER", StyleDomain::Surface),
        ("CYLINDRICAL_SURFACE", StyleDomain::Surface),
        ("CONE", StyleDomain::Surface),
        ("CONICAL_SURFACE", StyleDomain::Surface),
        ("ECCENTRIC_CONE", StyleDomain::Surface),
        ("RIGHT_CIRCULAR_CONE", StyleDomain::Surface),
        ("RIGHT_CIRCULAR_CYLINDER", StyleDomain::Surface),
        ("SPHERE", StyleDomain::Surface),
        ("SPHERICAL_SURFACE", StyleDomain::Surface),
        ("TORUS", StyleDomain::Surface),
        ("DEGENERATE_TORUS", StyleDomain::Surface),
        ("TOROIDAL_SURFACE", StyleDomain::Surface),
        ("DEGENERATE_TOROIDAL_SURFACE", StyleDomain::Surface),
        ("BEZIER_SURFACE", StyleDomain::Surface),
        ("B_SPLINE_SURFACE", StyleDomain::Surface),
        ("B_SPLINE_SURFACE_WITH_KNOTS", StyleDomain::Surface),
        ("QUASI_UNIFORM_SURFACE", StyleDomain::Surface),
        ("RATIONAL_B_SPLINE_SURFACE", StyleDomain::Surface),
        ("UNIFORM_SURFACE", StyleDomain::Surface),
        ("RECTANGULAR_TRIMMED_SURFACE", StyleDomain::Surface),
        ("OFFSET_SURFACE", StyleDomain::Surface),
        ("CURVE_BOUNDED_SURFACE", StyleDomain::Surface),
        ("SURFACE_OF_LINEAR_EXTRUSION", StyleDomain::Surface),
        ("SURFACE_OF_REVOLUTION", StyleDomain::Surface),
        ("SURFACE_REPLICA", StyleDomain::Surface),
        ("SHELL_BASED_SURFACE_MODEL", StyleDomain::Surface),
        ("FACE_BASED_SURFACE_MODEL", StyleDomain::Surface),
        ("TESSELLATED_SURFACE_SET", StyleDomain::Surface),
        ("TRIANGULATED_SURFACE_SET", StyleDomain::Surface),
        ("COMPLEX_TRIANGULATED_SURFACE_SET", StyleDomain::Surface),
        ("CONNECTED_FACE_SET", StyleDomain::Surface),
        ("CONNECTED_FACE_SUB_SET", StyleDomain::Surface),
        ("SHELL_BASED_WIREFRAME_MODEL", StyleDomain::Surface),
        ("OPEN_SHELL", StyleDomain::Surface),
        ("CLOSED_SHELL", StyleDomain::Surface),
        ("ORIENTED_OPEN_SHELL", StyleDomain::Surface),
        ("ORIENTED_CLOSED_SHELL", StyleDomain::Surface),
        ("TESSELLATED_SHELL", StyleDomain::Surface),
        ("BREP_WITH_VOIDS", StyleDomain::Surface),
        ("FACETED_BREP", StyleDomain::Surface),
        ("MANIFOLD_SOLID_BREP", StyleDomain::Surface),
        ("CSG_SOLID", StyleDomain::Surface),
        ("EXTRUDED_AREA_SOLID", StyleDomain::Surface),
        ("REVOLVED_AREA_SOLID", StyleDomain::Surface),
        ("TESSELLATED_SOLID", StyleDomain::Surface),
        // Curves and edges (including Review 2 & 3 exceptions)
        ("LINE", StyleDomain::Curve),
        ("POLYLINE", StyleDomain::Curve),
        ("CIRCLE", StyleDomain::Curve),
        ("ELLIPSE", StyleDomain::Curve),
        ("HYPERBOLA", StyleDomain::Curve),
        ("PARABOLA", StyleDomain::Curve),
        ("PCURVE", StyleDomain::Curve),
        ("TRIMMED_CURVE", StyleDomain::Curve),
        ("OFFSET_CURVE_2D", StyleDomain::Curve),
        ("OFFSET_CURVE_3D", StyleDomain::Curve),
        ("CURVE_REPLICA", StyleDomain::Curve),
        ("BEZIER_CURVE", StyleDomain::Curve),
        ("B_SPLINE_CURVE", StyleDomain::Curve),
        ("B_SPLINE_CURVE_WITH_KNOTS", StyleDomain::Curve),
        ("QUASI_UNIFORM_CURVE", StyleDomain::Curve),
        ("RATIONAL_B_SPLINE_CURVE", StyleDomain::Curve),
        ("UNIFORM_CURVE", StyleDomain::Curve),
        ("COMPOSITE_CURVE", StyleDomain::Curve),
        ("COMPOSITE_CURVE_ON_SURFACE", StyleDomain::Curve),
        ("BOUNDARY_CURVE", StyleDomain::Curve),
        (
            "BOUNDARY_CURVE_OF_B_SPLINE_OR_RECTANGULAR_COMPOSITE_SURFACE",
            StyleDomain::Curve,
        ),
        ("BOUNDED_SURFACE_CURVE", StyleDomain::Curve),
        ("OUTER_BOUNDARY_CURVE", StyleDomain::Curve),
        ("INTERSECTION_CURVE", StyleDomain::Curve),
        ("SEAM_CURVE", StyleDomain::Curve),
        ("SURFACE_CURVE", StyleDomain::Curve),
        ("SURFACE_STYLE_SEGMENTATION_CURVE", StyleDomain::Curve),
        ("EDGE", StyleDomain::Curve),
        ("EDGE_CURVE", StyleDomain::Curve),
        ("ORIENTED_EDGE", StyleDomain::Curve),
        ("SUBEDGE", StyleDomain::Curve),
        ("SEAM_EDGE", StyleDomain::Curve),
        ("CONNECTED_EDGE_SET", StyleDomain::Curve),
        ("CONNECTED_EDGE_SUB_SET", StyleDomain::Curve),
        ("TESSELLATED_CURVE_SET", StyleDomain::Curve),
        ("ANNOTATION_CURVE_OCCURRENCE", StyleDomain::Curve),
        ("EDGE_BASED_WIREFRAME_MODEL", StyleDomain::Curve),
        ("WIRE_SHELL", StyleDomain::Curve),
    ];
    for (entity, expected) in domain_cases {
        let source = format!(
            "ISO-10303-21;HEADER;FILE_DESCRIPTION(('t'),'2;1');FILE_NAME('t','2026-07-14T00:00:00',('c'),('c'),'c','','');FILE_SCHEMA(('AP242'));ENDSEC;DATA;#7={entity}('',$);ENDSEC;END-ISO-10303-21;"
        );
        let (exchange, _) =
            crate::test_support::with_service_context(source.as_bytes(), crate::parse::parse_inner)
                .expect("parses");
        let got = crate::test_support::with_service_context(b"", |_, ctx| {
            super::record_style_domain(
                7,
                &exchange,
                &mut std::collections::BTreeSet::new(),
                &mut std::collections::BTreeMap::new(),
                ctx,
            )
            .expect("domain")
        });
        assert!(got == expected, "{entity}");
    }
    for (entity, (r, g, b)) in [
        ("SURFACE_OF_LINEAR_EXTRUSION", (1.0, 0.0, 0.0)),
        ("CURVE_BOUNDED_SURFACE", (1.0, 0.0, 0.0)),
        ("COMPOSITE_CURVE_ON_SURFACE", (0.0, 0.0, 0.0)),
        ("SURFACE_CURVE", (0.0, 0.0, 0.0)),
    ] {
        let result = decode_inline(&format!(
            "#1=COLOUR_RGB('curve_black',0.,0.,0.);
#2=COLOUR_RGB('surface_red',1.,0.,0.);
#3=CURVE_STYLE('',#1,$,$);
#4=SURFACE_STYLE_RENDERING(#2,$,$,$,$,$);
#5=PRESENTATION_STYLE_ASSIGNMENT((#3,#4));
#6=STYLED_ITEM('',(#5),#7);
#7={entity}('',$);"
        ));
        assert_sole_opaque_color(result.ir(), r, g, b);
    }
}

#[test]
fn a_typed_select_member_of_a_layer_is_its_reference() {
    let mut source = include_str!("../../../tests/fixtures/ap242_tessellation.p21").replace(
        "#7=COMPLEX_TRIANGULATED_FACE('strip and fan',#6,4,((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.)),$,(4,3,2,1),((1,2,3,4)),((1,2,4)));",
        "#7=COMPLEX_TRIANGULATED_SURFACE_SET('strip and fan',#6,4,((1.,0.,0.),(0.,1.,0.),(0.,0.,1.),(0.,0.,-1.)),(4,3,2,1),((1,2,3,4)),((1,2,4)));",
    );
    let end = source.rfind("ENDSEC;").expect("STEP data section end");
    source.insert_str(
        end,
        "#78=PRESENTATION_LAYER_ASSIGNMENT('mesh layer','',(LAYERED_ITEM(#7)));\n",
    );
    let decoded = decode_source(source);
    let layer = decoded
        .ir()
        .model
        .presentation_layers
        .iter()
        .find(|layer| layer.name == "mesh layer")
        .expect("mesh presentation layer");
    assert_eq!(layer.items.iter().count(), 1);
}

#[test]
fn a_surface_side_branch_of_a_curve_style_is_not_claimed() {
    let result = decode_inline(
        "#1=COLOUR_RGB('red',1.,0.,0.);
#2=COLOUR_RGB('blue',0.,0.,1.);
#3=CURVE_STYLE('',$,$,#2);
#4=FILL_AREA_STYLE_COLOUR('',#1);
#5=FILL_AREA_STYLE('',(#4));
#6=SURFACE_STYLE_FILL_AREA(#5);
#7=SURFACE_SIDE_STYLE('',(#6));
#8=PRESENTATION_STYLE_ASSIGNMENT((#3,#7));
#9=STYLED_ITEM('',(#8),#10);
#10=(BOUNDED_CURVE() CURVE());",
    );
    assert!(retains_record_number(result.ir(), 7));
}

#[test]
fn a_colour_that_states_no_colour_is_not_claimed() {
    let result = decode_inline(
        "#1=COLOUR_RGB('wrong',2.,0.,0.);
#2=COLOUR_RGB('green',0.,1.,0.);
#3=PRESENTATION_STYLE_ASSIGNMENT((#1,#2));
#4=STYLED_ITEM('',(#3),#5);
#5=SOURCE_ITEM();",
    );
    assert!(retains_record_number(result.ir(), 1));
}
