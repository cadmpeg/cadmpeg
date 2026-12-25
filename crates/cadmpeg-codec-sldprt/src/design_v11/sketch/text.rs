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
use cadmpeg_ir::scalar::Length;
use cadmpeg_ir::units::FinitePoint2;

use super::relations::native_name;
use super::Sketches;
use crate::design_read::sketches::{SketchText as Stored, SketchTextSize};

/// Why a text states no font or no cap height.
const NO_FORMAT: &str = "the text has no character format of its own and takes the \
                                    document's";
/// See [`NO_FORMAT`].
const BLANK_FONT: &str = "the character format names a blank font";
/// See [`NO_FORMAT`].
const POINT_SIZED: &str =
    "the character format states a point size, kept as `sldprt:text_point_size`";
/// See [`NO_FORMAT`].
const SIZE_UNREAD: &str =
    "the character format's size is neither a positive cap height nor a point size";

/// Restates `stored` as a `Text` entity with its content, font and cap
/// height, and its position as a construction point that anchors it. A text
/// with no anchor (on a path, or at a position that does not project) or a
/// blank text states its native kind, with its content, font and size as
/// native options. Each curve of its outline is an entity whose role of the
/// text states its loop and its place in the loop. A text whose outline is not
/// read is in [`Sketches::texts`].
pub(super) fn restate(stored: &Stored, out: &mut Sketches) {
    let id = &stored.id;
    let content = NonBlankString::new(stored.content.clone());
    if content.is_some() && stored.outline.is_none() {
        out.texts.push(id.clone());
    }
    outline(stored, out);
    let mut native_options = NativeOptions::new();
    let mut unstyled = |reason| out.unstyled_texts.push((id.clone(), reason));
    let (font, height) = match &stored.format {
        None => {
            unstyled(NO_FORMAT);
            (None, None)
        }
        Some((font, size)) => {
            let font = NonBlankString::new(font.clone());
            if font.is_none() {
                unstyled(BLANK_FONT);
            }
            let height = match *size {
                SketchTextSize::CapHeight(height) => Some(Length::from(height)),
                SketchTextSize::Points(points) => {
                    native_options.insert(
                        cadmpeg_ir::codec_name!("sldprt:text_point_size"),
                        NativeOption::Integer(Dimension::Literal(i64::from(points.get()))),
                    );
                    unstyled(POINT_SIZED);
                    None
                }
                SketchTextSize::Unread => {
                    unstyled(SIZE_UNREAD);
                    None
                }
            };
            (font, height)
        }
    };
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
    let anchor = stored.anchor.and_then(FinitePoint2::new);
    let anchor_id = SketchEntityId::mint(format!("{id}:anchor")).ok();
    let (Some(content), Some(anchor), Some(anchor_id)) = (content.clone(), anchor, anchor_id)
    else {
        native_options.insert(
            cadmpeg_ir::codec_name!("sldprt:text_content"),
            NativeOption::text(stored.content.as_str()),
        );
        match content {
            Some(_) => out.unplaced_texts.push(id.clone()),
            None => out.native_entities.push(id.clone()),
        }
        if let Some(font) = font {
            native_options.insert(
                cadmpeg_ir::codec_name!("sldprt:text_font"),
                NativeOption::Text(Dimension::Literal(font)),
            );
        }
        if let Some(height) = height {
            native_options.insert(
                cadmpeg_ir::codec_name!("sldprt:text_cap_height"),
                NativeOption::Length(Dimension::Literal(height)),
            );
        }
        out.entities.push(entity(
            id.clone(),
            EntityDefinition::Defined {
                form: Box::new(EntityForm::Native(native_name("text"))),
                solved: None,
            },
            Vec::new(),
            native_options,
        ));
        return;
    };
    let text = SketchText::<Planar> {
        text: TextContent {
            content,
            font,
            height: height.map(Dimension::Literal),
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
        id.clone(),
        EntityDefinition::Defined {
            form: Box::new(EntityForm::Text(Box::new(text))),
            solved: None,
        },
        Vec::new(),
        native_options,
    ));
    out.entities.push(SketchEntity {
        construction: Some(true),
        ..entity(
            anchor_id,
            EntityDefinition::Free(PlanarCurve::Point(anchor)),
            vec![EntityRole {
                of: id.clone(),
                role: DefiningRole::Anchor,
            }],
            NativeOptions::new(),
        )
    });
}

/// States each curve of the outline of `stored`.
fn outline(stored: &Stored, out: &mut Sketches) {
    let id = &stored.id;
    for (loop_index, curves) in stored.outline.iter().flatten().enumerate() {
        for (index, curve) in curves.iter().enumerate() {
            let place = format!("{loop_index}:{index}");
            let Ok(curve_id) = SketchEntityId::mint(format!("{id}:outline:{place}")) else {
                continue;
            };
            out.entities.push(SketchEntity {
                id: curve_id,
                sketch: stored.sketch.clone(),
                definition: EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(native_name("text_outline"))),
                    solved: Some(curve.clone()),
                },
                roles: vec![EntityRole {
                    of: id.clone(),
                    role: DefiningRole::Native(native_name(&format!("text_outline:{place}"))),
                }],
                construction: None,
                centerline: None,
                native: None,
                native_options: NativeOptions::new(),
                source_settings: NativeOptions::new(),
                native_ref: None,
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::PositiveLength;

    use super::*;

    fn stored(size: SketchTextSize, anchor: Option<Point2>) -> Stored {
        Stored {
            id: SketchEntityId::mint("synthetic:test:sketch-entity#text").unwrap(),
            sketch: SketchId::mint("synthetic:test:sketch#one").unwrap(),
            content: "Label A".to_owned(),
            format: Some(("Font A".to_owned(), size)),
            anchor,
            outline: None,
        }
    }

    fn cap_height(millimetres: f64) -> SketchTextSize {
        SketchTextSize::CapHeight(PositiveLength::new(millimetres).unwrap())
    }

    #[test]
    fn a_text_states_each_outline_curve_with_its_loop_and_place() {
        let point = |u, v| FinitePoint2::new(Point2::new(u, v)).unwrap();
        let corners = [point(0.0, 0.0), point(1.0, 0.0), point(0.0, 1.0)];
        let triangle = (0..3)
            .map(|index| PlanarCurve::Line {
                start: corners[index],
                end: corners[(index + 1) % 3],
            })
            .collect::<Vec<_>>();
        let mut out = Sketches::default();
        let mut outlined = stored(cap_height(4.0), None);
        outlined.outline = Some(vec![triangle.clone(), triangle.clone()]);
        restate(&outlined, &mut out);
        assert!(out.texts.is_empty());
        let curves = out
            .entities
            .iter()
            .filter(|entity| !entity.roles.is_empty())
            .collect::<Vec<_>>();
        assert_eq!(curves.len(), 6);
        for (at, entity) in curves.into_iter().enumerate() {
            let (loop_index, index) = (at / 3, at % 3);
            assert_eq!(
                entity.definition,
                EntityDefinition::Defined {
                    form: Box::new(EntityForm::Native(native_name("text_outline"))),
                    solved: Some(triangle[index].clone()),
                }
            );
            assert_eq!(
                entity.roles,
                [EntityRole {
                    of: outlined.id.clone(),
                    role: DefiningRole::Native(native_name(&format!(
                        "text_outline:{loop_index}:{index}"
                    ))),
                }]
            );
        }
    }
}
