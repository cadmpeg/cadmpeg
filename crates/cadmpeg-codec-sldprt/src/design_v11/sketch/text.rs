// SPDX-License-Identifier: Apache-2.0
//! Sketch text and the point that anchors it (§2.3).

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::SketchEntityId;
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, EntityRole, Planar, PlanarCurve, SketchEntity,
    SketchText, TextContent, TextLayout,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::scalar::FinitePoint2;
use cadmpeg_ir::scalar::Length;

use super::relations::native_name;
use super::Sketches;
use crate::design_read::sketches::{SketchText as Stored, SketchTextSize};

const NO_FORMAT: &str = "the text has no character format of its own and takes the \
                                    document's";
const BLANK_FONT: &str = "the character format names a blank font";
const POINT_SIZED: &str =
    "the character format states a point size, kept as `sldprt:text_point_size`";
const SIZE_UNREAD: &str =
    "the character format's size is neither a positive cap height nor a point size";

/// The layout of a text whose letters are at `characters` in their order, along `curve`: a line,
/// or a circle or an arc, which runs counterclockwise.
pub(super) fn laid_along(
    curve: &SketchEntity<Planar>,
    characters: &[Point2],
) -> Option<TextLayout<Planar>> {
    let [first, .., last] = characters else {
        return None;
    };
    let along = match curve.definition.solved_curve()? {
        PlanarCurve::Line { start, end } => {
            let (start, end) = (start.get(), end.get());
            (last.u - first.u) * (end.u - start.u) + (last.v - first.v) * (end.v - start.v)
        }
        PlanarCurve::Circle { center, .. } | PlanarCurve::Arc { center, .. } => {
            let center = center.get();
            let turn = |from: &Point2, to: &Point2| {
                let (from, to) = (
                    [from.u - center.u, from.v - center.v],
                    [to.u - center.u, to.v - center.v],
                );
                (from[0] * to[1] - from[1] * to[0])
                    .portable_atan2(from[0] * to[0] + from[1] * to[1])
            };
            let pairs = characters.iter().zip(characters.iter().skip(1));
            pairs.map(|(from, to)| turn(from, to)).sum()
        }
        _ => return None,
    };
    (along != 0.0).then(|| TextLayout::Path {
        curve: curve.id.clone(),
        reversed: Some(along < 0.0),
    })
}

pub(super) fn restate(stored: &Stored, path: Option<TextLayout<Planar>>, out: &mut Sketches) {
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
    let entity = |id: SketchEntityId, definition, native_options| SketchEntity {
        native_options,
        ..SketchEntity::new(id, stored.sketch.clone(), definition)
    };
    let anchor = stored.anchor.and_then(FinitePoint2::new);
    let anchor_id = SketchEntity::text_anchor_id(id);
    let place = match path {
        Some(path) => Some((Some(path), None)),
        None => anchor.zip(anchor_id).map(|anchor| (None, Some(anchor))),
    };
    let (Some(content), Some((layout, anchor))) = (content.clone(), place) else {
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
            native_options,
        ));
        return;
    };
    let text = SketchText::<Planar> {
        layout,
        ..SketchText::new(TextContent {
            font,
            height: height.map(Dimension::Literal),
            ..TextContent::new(content)
        })
    };
    out.entities.push(entity(
        id.clone(),
        EntityDefinition::Defined {
            form: Box::new(EntityForm::Text(Box::new(text))),
            solved: None,
        },
        native_options,
    ));
    out.entities.extend(anchor.map(|(anchor, anchor_id)| {
        SketchEntity::text_anchor(anchor_id, id.clone(), stored.sketch.clone(), anchor)
    }));
}

fn outline(stored: &Stored, out: &mut Sketches) {
    let id = &stored.id;
    for (loop_index, curves) in stored.outline.iter().flatten().enumerate() {
        for (index, curve) in curves.iter().enumerate() {
            let place = format!("{loop_index}:{index}");
            let Ok(curve_id) = SketchEntityId::mint(format!("{id}:outline:{place}")) else {
                continue;
            };
            out.entities.push(SketchEntity {
                roles: vec![EntityRole {
                    of: id.clone(),
                    role: DefiningRole::Native(native_name(&format!("text_outline:{place}"))),
                }],
                ..SketchEntity::new(
                    curve_id,
                    stored.sketch.clone(),
                    EntityDefinition::Defined {
                        form: Box::new(EntityForm::Native(native_name("text_outline"))),
                        solved: Some(curve.clone()),
                    },
                )
            });
        }
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_ir::design::ids::SketchId;
    use cadmpeg_ir::math::Point2;
    use cadmpeg_ir::scalar::PositiveLength;
    use cadmpeg_test_support::ids::mint;

    use super::*;
    use cadmpeg_ir::design::ops::sketch::PlanarCurve;

    fn stored(size: SketchTextSize, anchor: Option<Point2>) -> Stored {
        Stored {
            id: mint::<SketchEntityId>("synthetic:test:sketch-entity#text"),
            sketch: mint::<SketchId>("synthetic:test:sketch#one"),
            content: "Label A".to_owned(),
            format: Some(("Font A".to_owned(), size)),
            anchor,
            path: None,
            outline: None,
        }
    }

    #[test]
    fn a_text_runs_along_its_curve_or_against_it() {
        let point = |u, v| FinitePoint2::new(Point2::new(u, v)).unwrap();
        let curve = |curve| {
            SketchEntity::new(
                mint::<SketchEntityId>("synthetic:test:sketch-entity#path"),
                mint::<SketchId>("synthetic:test:sketch#one"),
                EntityDefinition::Free(curve),
            )
        };
        let line = curve(PlanarCurve::Line {
            start: point(0.0, 0.0),
            end: point(10.0, 0.0),
        });
        let circle = curve(PlanarCurve::Circle {
            center: point(0.0, 0.0),
            radius: PositiveLength::new(5.0).unwrap(),
        });
        // The letters of a long text go more than half around the circle.
        let around = [(5.0, 0.0), (0.0, 5.0), (-5.0, 0.0), (0.0, -5.0)];
        let around = around.map(|(u, v)| Point2::new(u, v));
        let back = [around[3], around[2], around[1], around[0]];
        let right = [Point2::new(1.0, 0.5), Point2::new(4.0, 0.5)];
        let left = [right[1], right[0]];
        for (curve, letters, expected) in [
            (&line, &right[..], Some(false)),
            (&line, &left, Some(true)),
            (&line, &right[..1], None),
            (&circle, &around, Some(false)),
            (&circle, &back, Some(true)),
        ] {
            let layout = laid_along(curve, letters);
            let against = layout.map(|layout| match layout {
                TextLayout::Path { reversed, .. } => reversed.unwrap(),
                TextLayout::Frame(_) => panic!("a path"),
            });
            assert_eq!(against, expected, "{letters:?}");
        }
    }

    #[test]
    fn a_text_on_a_path_has_a_layout_and_no_anchor() {
        let stored = stored(cap_height(5.0), None);
        let path = TextLayout::Path {
            curve: mint::<SketchEntityId>("synthetic:test:sketch-entity#path"),
            reversed: Some(false),
        };
        let mut out = Sketches::default();
        restate(&stored, Some(path.clone()), &mut out);
        assert_eq!(out.unplaced_texts, []);
        let [entity] = &out.entities[..] else {
            panic!("one entity: {:?}", out.entities)
        };
        let EntityDefinition::Defined { form, .. } = &entity.definition else {
            panic!("a text")
        };
        assert!(matches!(&**form, EntityForm::Text(text) if text.layout == Some(path)));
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
        restate(&outlined, None, &mut out);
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
