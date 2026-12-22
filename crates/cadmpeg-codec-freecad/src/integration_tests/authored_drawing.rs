// SPDX-License-Identifier: Apache-2.0
use crate::FcstdCodec;
use cadmpeg_ir::drawings::{DrawingCurveGeometry, DrawingDefinition, ScaleFrom};
use cadmpeg_ir::pmi::{Placement, PmiDimensionKind, PresentationForm};
use cadmpeg_ir::{Codec, DecodeOptions};
use std::io::Cursor;
const LENGTH_TOLERANCE: f64 = 1.0e-12;
const SCALE_TOLERANCE: f64 = 1.0e-12;

#[test]
fn authored_drawing_keeps_page_view_dimension_and_note() {
    let bytes =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw_annotations.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let model = &decoded.ir().model;
    let drawing = |name: &str| {
        model
            .drawings
            .iter()
            .find(|d| d.id.as_str().ends_with(&format!("#{name}:entity")))
            .unwrap()
    };
    // The dimension, note, and symbol are semantic annotations.
    assert_eq!(model.drawings.len(), 3);
    let DrawingDefinition::Sheet(page) = &drawing("Page").definition else {
        panic!("sheet")
    };
    assert_eq!(page.template.as_ref(), Some(&drawing("Template").id));
    let [placed] = page.items.as_slice() else {
        panic!("one placed view")
    };
    assert_eq!(placed.drawing, drawing("View").id);
    let [x, y] = placed.position.unwrap().get();
    assert!((x - 105.0).abs() < LENGTH_TOLERANCE);
    assert!((y - 148.5).abs() < LENGTH_TOLERANCE);
    assert!(!decoded.report().losses.iter().any(|loss| {
        loss.code.local_code() == "drawing.fact-unstated" && loss.message.contains("the listed")
    }));
    let template = drawing("Template");
    let DrawingDefinition::Template(stated) = &template.definition else {
        panic!("template")
    };
    let sheet = stated.size.as_ref().unwrap();
    assert!((sheet.width.get() - 210.0).abs() < LENGTH_TOLERANCE);
    assert!((sheet.height.get() - 297.0).abs() < LENGTH_TOLERANCE);
    let [file] = decoded.ir().model.assets.as_slice() else {
        panic!("the template's file");
    };
    assert_eq!(template.assets, std::slice::from_ref(&file.id));
    assert_eq!(
        file.name
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("cc0_template.svg")
    );
    let entries = decoded
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::EntryRecord>("entries")
        .unwrap();
    let svg = entries
        .iter()
        .find(|entry| entry.name() == "cc0_template.svg")
        .unwrap();
    assert_eq!(svg.data(), br#"<svg xmlns="http://www.w3.org/2000/svg" width="210mm" height="297mm" viewBox="0 0 210 297"><rect x="5" y="5" width="200" height="287" fill="none" stroke="black"/><text x="10" y="288">cadmpeg CC0</text></svg>"#);
    let geometry = stated.geometry.as_ref().unwrap();
    assert_eq!(geometry.curves.len(), 4);
    let [label] = geometry.texts.as_slice() else {
        panic!("one template label")
    };
    assert_eq!(label.text, "cadmpeg CC0");
    for (actual, expected) in label.position.get().into_iter().zip([10.0, 9.0]) {
        assert!((actual - expected).abs() < LENGTH_TOLERANCE);
    }
    assert!(label.height.is_none());
    let corners = [
        [5.0, 292.0],
        [205.0, 292.0],
        [205.0, 5.0],
        [5.0, 5.0],
        [5.0, 292.0],
    ];
    for (curve, pair) in geometry.curves.iter().zip(corners.windows(2)) {
        let DrawingCurveGeometry::Line { start, end } = curve else {
            panic!("template border")
        };
        for (actual, expected) in start
            .get()
            .into_iter()
            .chain(end.get())
            .zip(pair[0].into_iter().chain(pair[1]))
        {
            assert!((actual - expected).abs() < LENGTH_TOLERANCE);
        }
    }
    let DrawingDefinition::View(view) = &drawing("View").definition else {
        panic!("view")
    };
    assert_eq!(view.scale, None);
    assert_eq!(view.scale_from, Some(ScaleFrom::Sheet));
    assert!((page.scale.unwrap().get() - 1.0).abs() < SCALE_TOLERANCE);
    let model_box = decoded
        .ir()
        .design
        .features
        .iter()
        .find(|feature| crate::test_support::of_object(feature, "Model"))
        .unwrap();
    assert!(view.shows.iter().any(|shown| matches!(
        &shown.entity,
        cadmpeg_ir::pmi::PmiTarget::Feature { feature } if feature == &model_box.id
    )));
    let (measured, dimension) = crate::test_support::dimension(decoded.ir(), "Dimension");
    assert_eq!(dimension.dimension, PmiDimensionKind::Linear);
    let view_id = drawing("View").id.clone();
    assert!(matches!(
        &measured.targets.as_slice(),
        [target] if matches!(
            &target.entity,
            cadmpeg_ir::pmi::PmiTarget::ViewElement { view, element: Some(_) } if *view == view_id
        )
    ));
    let (_, shown) = crate::test_support::presentation(decoded.ir(), "Dimension");
    assert_eq!(
        shown.placement,
        Some(Placement::Drawing {
            on: view_id,
            at: cadmpeg_ir::units::FiniteVector::new([80.0, 125.0]),
            rotation: None,
        })
    );
    let Some(PresentationForm::Dimension(display)) = &shown.form else {
        panic!("dimension display")
    };
    assert_eq!(display.number_format.as_ref().unwrap().decimals, Some(2));
    let (_, note) = crate::test_support::presentation(decoded.ir(), "Note");
    assert_eq!(note.form, Some(PresentationForm::Note));
    assert_eq!(note.text.as_deref(), Some("CC0 INSPECTION NOTE"));
    assert_eq!(
        note.placement,
        Some(Placement::Drawing {
            on: drawing("Page").id.clone(),
            at: cadmpeg_ir::units::FiniteVector::new([105.0, 148.5]),
            rotation: cadmpeg_ir::scalar::Angle::new(0.0),
        })
    );
    let properties = decoded
        .ir()
        .native
        .namespace_any("fcstd")
        .unwrap()
        .arena_as::<crate::native::PropertyRecord>("properties")
        .unwrap();
    assert!(properties.iter().any(|property| {
        property.owner == crate::native::native_id("object", "Symbol")
            && property.name == "Symbol"
            && property.values().iter().any(|value| {
                value
                    .attributes
                    .get("value")
                    .is_some_and(|path| path.ends_with("cc0_template.svg"))
            })
    }));
}

#[test]
fn authored_drawing_box_matches_source_dimensions() {
    use cadmpeg_measure::test_support::round_trip::measured;
    const VOLUME_TOLERANCE: f64 = 1.0e-6;
    const AREA_TOLERANCE: f64 = 1.0e-6;
    const BOX_TOLERANCE: f64 = 1.0e-6;
    let bytes =
        include_bytes!("../../../../corpus/freecad_fcstd/fixtures/techdraw_annotations.FCStd");
    let decoded = FcstdCodec
        .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
        .unwrap();
    let report = measured("techdraw_annotations", decoded.ir()).unwrap();
    let [body] = report.bodies().as_slice() else {
        panic!("one model box")
    };
    let volume = body
        .volume()
        .as_ref()
        .unwrap()
        .measured()
        .unwrap()
        .value()
        .value
        .get();
    let area = body
        .area()
        .as_ref()
        .unwrap()
        .measured()
        .unwrap()
        .value()
        .value
        .get();
    assert!((volume - 25.0 * 15.0 * 8.0).abs() < VOLUME_TOLERANCE);
    assert!((area - 2.0 * (25.0 * 15.0 + 25.0 * 8.0 + 15.0 * 8.0)).abs() < AREA_TOLERANCE);
    let bbox = body.bbox().measured().unwrap().value();
    for (actual, expected) in bbox
        .min
        .coordinates()
        .into_iter()
        .chain(bbox.max.coordinates())
        .zip([0.0, 0.0, 0.0, 25.0, 15.0, 8.0])
    {
        assert!((actual.get() - expected).abs() < BOX_TOLERANCE);
    }
}
