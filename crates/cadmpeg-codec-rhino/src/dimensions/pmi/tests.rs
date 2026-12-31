// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::ids::IdentityKey;
use cadmpeg_ir::pmi::{
    MeasuredAlong, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind, PmiQuantity,
    PmiValue, Presentation, PresentationForm,
};
use cadmpeg_ir::scalar::NonNegativeLength;
use cadmpeg_ir::scalar::{FiniteVector, NonzeroVector};

use super::{project, shown_text, Projected, ShownText, Site};
use crate::chunks::ArchiveVersion;
use crate::dimensions::tests::{dimension_payload_with_arrow_fit, plane_bytes};
use crate::dimensions::{CENTERMARK, ORDINATE, RADIAL};
use crate::loss::RhinoLossCode;
use crate::settings::MillimeterScale;
use crate::test_support::{length_option, text_option};
use crate::views::layouts::{Layouts, Space};
use crate::wire::Uuid;

fn doubles(values: &[f64]) -> Vec<u8> {
    values.iter().copied().flat_map(f64::to_le_bytes).collect()
}

fn projected(class: Uuid, kind: i32, family: &[u8], user_text: &str) -> Projected {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let plane = plane_bytes(
        [0.0, 5.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, -1.0, 0.0, 5.0],
    );
    let bytes = dimension_payload_with_arrow_fit(kind, family, [0; 16], &plane, None, 0, user_text);
    let dimension = crate::dimensions::decode(
        &ctx,
        &bytes,
        class,
        0..bytes.len(),
        MillimeterScale::IDENTITY,
        ArchiveVersion::V8,
        None,
    )
    .expect("dimension payload");
    let key = IdentityKey::try_new("test".to_owned()).expect("key");
    project(
        &ctx,
        &dimension,
        &Site {
            key: &key,
            name: "",
            visible: None,
            record: "rhino:object:record#000000",
            space: Space::Model,
            frame: Layouts::without_pages().frame(Space::Model, dimension.plane()),
            detail: None,
            one_unit: true,
        },
    )
    .expect("projection")
}

fn dimension(projected: &Projected) -> &PmiDimension {
    match &projected.annotations[0].definition {
        PmiDefinition::Dimension(dimension) => dimension,
        other => panic!("a dimension: {other:?}"),
    }
}

fn presentation(projected: &Projected) -> (&PmiAnnotation, &Presentation) {
    match projected.annotations.last() {
        Some(annotation) => match &annotation.definition {
            PmiDefinition::Presentation(shown) => (annotation, shown),
            other => panic!("a presentation: {other:?}"),
        },
        None => panic!("no annotation"),
    }
}

#[test]
fn a_diameter_measures_twice_the_distance_to_its_point() {
    let stated = projected(RADIAL, 3, &doubles(&[3.0, 4.0, 8.0, 9.0]), "");
    assert_eq!(dimension(&stated).dimension, PmiDimensionKind::Diameter);
    assert_eq!(
        dimension(&stated).literal_nominal(),
        PmiValue::new(20.0, PmiQuantity::Length)
    );
    assert_eq!(dimension(&stated).along, None);
    assert_eq!(
        stated.derived_nominal.as_ref(),
        Some(&stated.annotations[0].id)
    );
    let (_, shown) = presentation(&stated);
    let Some(PresentationForm::Dimension(display)) = &shown.form else {
        panic!("a dimension's display");
    };
    assert_eq!(
        Some(display.anchors.clone()),
        FiniteVector::new([3.0, 4.0]).map(|point| vec![point])
    );
    assert_eq!(display.line_at, FiniteVector::new([8.0, 9.0]));
    assert!(stated.losses.is_empty());
}

#[test]
fn an_ordinate_measures_along_an_axis_of_its_plane() {
    let mut family = 2_i32.to_le_bytes().to_vec();
    family.extend(doubles(&[-3.0, 8.0, 2.0, 12.0, 1.5, 0.75]));
    let stated = projected(ORDINATE, 6, &family, "");
    assert_eq!(dimension(&stated).dimension, PmiDimensionKind::Ordinate);
    assert_eq!(
        dimension(&stated).along,
        NonzeroVector::new([0.0, 0.0, 1.0]).map(MeasuredAlong::Direction)
    );
    assert_eq!(
        dimension(&stated).literal_nominal(),
        PmiValue::new(16.0, PmiQuantity::Length)
    );
    let (annotation, _) = presentation(&stated);
    assert_eq!(
        annotation.native_options.get("rhino:kink_offsets"),
        Some(&NativeOption::List(vec![
            length_option(1.5),
            length_option(0.75)
        ]))
    );
}

#[test]
fn a_centre_mark_is_a_presentation_alone() {
    let stated = projected(CENTERMARK, 8, &doubles(&[2.5]), "");
    assert_eq!(stated.annotations.len(), 1);
    let (_, shown) = presentation(&stated);
    assert_eq!(
        shown.form,
        Some(PresentationForm::CenterMark {
            radius: NonNegativeLength::new(2.5)
        })
    );
    assert!(shown.semantics.is_empty());
    assert!(stated.losses.is_empty());
}

#[test]
fn a_text_without_the_number_stands_in_its_place() {
    let family = doubles(&[3.0, 4.0, 8.0, 9.0]);
    let stated = projected(RADIAL, 4, &family, "R, typical");
    let (annotation, shown) = presentation(&stated);
    assert_eq!(shown.text.as_deref(), Some("R, typical"));
    assert!(!annotation.native_options.contains_key("rhino:user_text"));

    let stated = projected(RADIAL, 4, &family, "R <> typical");
    let (annotation, shown) = presentation(&stated);
    assert_eq!(shown.text, None);
    assert_eq!(
        annotation.native_options.get("rhino:user_text"),
        Some(&text_option("R <> typical"))
    );
    assert!(stated.losses.is_empty());

    let stated = projected(RADIAL, 4, &family, "%<Date(\"yyyy\")>%");
    let (_, shown) = presentation(&stated);
    assert_eq!(shown.text, None);
    assert_eq!(
        stated.losses,
        [(RhinoLossCode::DrawingFactUnstated, "its text")]
    );
}

#[test]
fn the_number_alone_is_no_text() {
    assert!(matches!(shown_text(""), ShownText::Number));
    assert!(matches!(shown_text("<>"), ShownText::Number));
    assert!(matches!(
        shown_text("{\\rtf1 {\\b <>}\\par}"),
        ShownText::Number
    ));
}

#[test]
fn zero_suppression_override_maps_trailing_flags_honestly() {
    let ctx = cadmpeg_core::decode::test_support::service_decode_context();
    let plane = plane_bytes(
        [0.0, 5.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0],
        [0.0, -1.0, 0.0, 5.0],
    );
    let family = doubles(&[3.0, 4.0, 8.0, 9.0]);
    let bytes = dimension_payload_with_arrow_fit(1, &family, [0x22; 16], &plane, None, 0, "");
    for (raw, expected_trim, expected_unapplied) in [
        (0_u32, Some(false), 0_usize),
        (2, Some(true), 0),
        (3, Some(true), 1),
        (1, None, 1),
        (4, None, 1),
    ] {
        let mut dimension = crate::dimensions::decode(
            &ctx,
            &bytes,
            crate::dimensions::LINEAR,
            0..bytes.len(),
            MillimeterScale::IDENTITY,
            ArchiveVersion::V8,
            None,
        )
        .expect("dimension payload");
        dimension.style_override = Some(crate::presentation::DimStyleOverride {
            zero_suppression: Some(raw),
            ..Default::default()
        });
        let key = IdentityKey::try_new("test".to_owned()).expect("key");
        let projected = project(
            &ctx,
            &dimension,
            &Site {
                key: &key,
                name: "",
                visible: None,
                record: "rhino:object:record#000000",
                space: Space::Model,
                frame: Layouts::without_pages().frame(Space::Model, dimension.plane()),
                detail: None,
                one_unit: true,
            },
        )
        .expect("projection");
        assert_eq!(
            projected.unapplied_override_count, expected_unapplied,
            "raw={raw}"
        );
        let (_, shown) = presentation(&projected);
        let Some(PresentationForm::Dimension(display)) = &shown.form else {
            panic!("dimension display");
        };
        assert_eq!(
            display.number_format.as_ref().and_then(|f| f.trim_zeros),
            expected_trim,
            "raw={raw}"
        );
    }
}
