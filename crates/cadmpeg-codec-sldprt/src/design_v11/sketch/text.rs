// SPDX-License-Identifier: Apache-2.0
//! Sketch text and the point that anchors it (§2.3).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, EntityRole, Planar, PlanarCurve, SketchEntity,
    SketchText, TextContent,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::scalar::{Length, PositiveLength};
use cadmpeg_ir::units::FinitePoint2;

use super::relations::native_name;
use super::Sketches;
use crate::carchive::reader::TextSize;
use crate::design_read::sketches::SketchText as Stored;

/// Millimetres per metre, the unit of a stored cap height.
const MM_PER_M: f64 = 1000.0;

/// Restates `stored` as a `Text` entity with its content, font and cap
/// height, and its position as a construction point that anchors it. A
/// blank text states its native kind.
pub(super) fn restate(stored: &Stored, out: &mut Sketches) {
    let entity = |id: SketchEntityId, definition, roles, native_options| SketchEntity {
        id,
        sketch: stored.sketch.clone(),
        definition,
        roles,
        construction: None,
        centerline: None,
        native: None,
        native_options,
        source_settings: NativeOptions::new(),
        native_ref: None,
    };
    let Some(content) = NonBlankString::new(stored.content.clone()) else {
        out.entities.push(entity(
            stored.id.clone(),
            EntityDefinition::Defined {
                form: Box::new(EntityForm::Native(native_name("text"))),
                solved: None,
            },
            Vec::new(),
            NativeOptions::new(),
        ));
        out.native_entities.push(stored.id.clone());
        return;
    };
    let mut native_options = NativeOptions::new();
    let height = match stored.size {
        Some(TextSize::CapHeight(metres)) => PositiveLength::new(metres * MM_PER_M)
            .map(|height| Dimension::Literal(Length::from(height))),
        Some(TextSize::Points(points)) => {
            native_options.insert(
                cadmpeg_ir::codec_name!("sldprt:text_point_size"),
                NativeOption::Integer(Dimension::Literal(i64::from(points))),
            );
            None
        }
        None => None,
    };
    let font = stored.font.clone().and_then(NonBlankString::new);
    if font.is_none() || height.is_none() {
        out.unstyled_texts.push(stored.id.clone());
    }
    out.texts.push(stored.id.clone());
    let text = SketchText::<Planar> {
        text: TextContent {
            content,
            font,
            height,
            width_factor: None,
            angle: None,
            horizontal: None,
            vertical: None,
            horizontal_box: None,
            vertical_box: None,
            tracking: None,
            oblique: None,
            filled: None,
        },
        layout: None,
    };
    out.entities.push(entity(
        stored.id.clone(),
        EntityDefinition::Defined {
            form: Box::new(EntityForm::Text(Box::new(text))),
            solved: None,
        },
        Vec::new(),
        native_options,
    ));
    let anchor = stored
        .anchor
        .and_then(FinitePoint2::new)
        .and_then(|anchor| {
            let id = SketchEntityId::mint(format!("{}:anchor", stored.id)).ok()?;
            Some(SketchEntity {
                construction: Some(true),
                ..entity(
                    id,
                    EntityDefinition::Free(PlanarCurve::Point(anchor)),
                    vec![EntityRole {
                        of: stored.id.clone(),
                        role: DefiningRole::Anchor,
                    }],
                    NativeOptions::new(),
                )
            })
        });
    match anchor {
        Some(anchor) => out.entities.push(anchor),
        None => out.unplaced_texts.push(stored.id.clone()),
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::Point2;

    use super::*;

    fn stored(size: Option<TextSize>, anchor: Option<Point2>) -> Stored {
        Stored {
            id: SketchEntityId::mint("synthetic:test:sketch-entity#text").unwrap(),
            sketch: SketchId::mint("synthetic:test:sketch#one").unwrap(),
            content: "Label A".to_owned(),
            font: Some("Font A".to_owned()),
            size,
            anchor,
        }
    }

    fn content(entity: &SketchEntity<Planar>) -> &SketchText<Planar> {
        let EntityDefinition::Defined { form, solved: None } = &entity.definition else {
            panic!("a defined entity with no solved curve")
        };
        let EntityForm::Text(text) = form.as_ref() else {
            panic!("a text")
        };
        text
    }

    #[test]
    fn a_text_states_its_content_font_cap_height_and_anchor() {
        let mut out = Sketches::default();
        let at = Point2::new(10.0, -20.0);
        restate(
            &stored(Some(TextSize::CapHeight(0.004)), Some(at)),
            &mut out,
        );
        let [text, anchor] = out.entities.as_slice() else {
            panic!("a text and its anchor")
        };
        let stated = content(text);
        assert_eq!(stated.text.content.as_str(), "Label A");
        assert_eq!(
            stated.text.font.as_ref().map(NonBlankString::as_str),
            Some("Font A")
        );
        let Some(Dimension::Literal(height)) = stated.text.height else {
            panic!("a literal cap height")
        };
        assert!((height.get() - 4.0).abs() < 1e-12);
        assert_eq!(stated.layout, None);
        assert_eq!(
            anchor.definition,
            EntityDefinition::Free(PlanarCurve::Point(FinitePoint2::new(at).unwrap()))
        );
        assert_eq!(
            anchor.roles,
            [EntityRole {
                of: text.id.clone(),
                role: DefiningRole::Anchor,
            }]
        );
        assert_eq!(anchor.construction, Some(true));
        assert_eq!(out.texts, std::slice::from_ref(&text.id));
        assert!(out.unplaced_texts.is_empty());
        assert!(out.unstyled_texts.is_empty());
    }

    #[test]
    fn a_text_on_a_path_sized_in_points_states_its_gaps() {
        let mut out = Sketches::default();
        restate(&stored(Some(TextSize::Points(12)), None), &mut out);
        let [text] = out.entities.as_slice() else {
            panic!("a text with no anchor")
        };
        assert_eq!(content(text).text.height, None);
        assert_eq!(
            text.native_options
                .get(&cadmpeg_ir::codec_name!("sldprt:text_point_size")),
            Some(&NativeOption::Integer(Dimension::Literal(12)))
        );
        assert_eq!(out.texts, std::slice::from_ref(&text.id));
        assert_eq!(out.unplaced_texts, std::slice::from_ref(&text.id));
        assert_eq!(out.unstyled_texts, std::slice::from_ref(&text.id));
    }

    #[test]
    fn a_blank_text_states_its_native_kind() {
        let mut out = Sketches::default();
        let mut blank = stored(None, None);
        blank.content = " ".to_owned();
        restate(&blank, &mut out);
        let [text] = out.entities.as_slice() else {
            panic!("one entity")
        };
        assert!(matches!(
            &text.definition,
            EntityDefinition::Defined { form, solved: None }
                if matches!(form.as_ref(), EntityForm::Native(_))
        ));
        assert!(out.texts.is_empty());
        assert_eq!(out.native_entities, std::slice::from_ref(&text.id));
    }
}
