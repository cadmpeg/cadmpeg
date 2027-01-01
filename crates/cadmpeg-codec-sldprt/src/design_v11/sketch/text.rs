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
use cadmpeg_ir::math::{Point2, Point3};
use cadmpeg_ir::scalar::{FinitePoint2, FinitePoint3, Length};

use super::relations::native_name;
use super::Sketches;
use crate::design_read::sketches::{SketchText as Stored, SketchTextPath, SketchTextSize};

const NO_FORMAT: &str = "neither the text nor the detailing settings of the document state a \
                                    character format";
const BLANK_FONT: &str = "the character format names a blank font";
/// The cap height of one point of a point size: 1/96 inch.
const MILLIMETRES_PER_POINT: f64 = 25.4 / 96.0;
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
                    Length::new(f64::from(points.get()) * MILLIMETRES_PER_POINT)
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
    if let Some(path) = &stored.path {
        characters(path, &mut native_options);
    }
    // A text on a path stores no position of its own: it starts at its first character.
    let anchor = match (&path, &stored.path) {
        (Some(_), Some(path)) => path.characters.first().copied(),
        _ => stored.anchor,
    };
    let anchor = anchor.and_then(FinitePoint2::new);
    let anchor = anchor.zip(SketchEntity::text_anchor_id(id));
    let (Some(content), Some((anchor, anchor_id))) = (content.clone(), anchor) else {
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
        layout: path,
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
    out.entities.push(SketchEntity::text_anchor(
        anchor_id,
        id.clone(),
        stored.sketch.clone(),
        anchor,
    ));
}

/// Keep the position of each character of a text on `path` and the vector at right angles to its
/// baseline, which a layout along a curve does not state.
fn characters(path: &SketchTextPath, options: &mut NativeOptions) {
    let places = path.characters.iter();
    let places = places.filter_map(|at| FinitePoint3::new(Point3::new(at.u, at.v, 0.0)));
    options.insert(
        cadmpeg_ir::codec_name!("sldprt:text_character_positions"),
        NativeOption::List(places.map(NativeOption::Point).collect()),
    );
    let normals = path.normals.iter().copied().map(NativeOption::Vector);
    options.insert(
        cadmpeg_ir::codec_name!("sldprt:text_character_normals"),
        NativeOption::List(normals.collect()),
    );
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
    use crate::design_read::relations::ArrayKind;
    use cadmpeg_ir::math::Vector3;
    use cadmpeg_ir::scalar::FiniteVector3;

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
    fn a_text_on_a_path_starts_at_its_first_character_and_keeps_the_place_of_each() {
        let characters = vec![Point2::new(1.0, 0.0), Point2::new(2.0, 0.0)];
        let up = FiniteVector3::new(Vector3::new(0.0, 1.0, 0.0)).unwrap();
        let mut stored = stored(cap_height(5.0), None);
        stored.path = Some(SketchTextPath {
            kind: ArrayKind::Line,
            slot: 0,
            characters: characters.clone(),
            normals: vec![up; 2],
        });
        let path = TextLayout::Path {
            curve: mint::<SketchEntityId>("synthetic:test:sketch-entity#path"),
            reversed: Some(false),
        };
        let mut out = Sketches::default();
        restate(&stored, Some(path.clone()), &mut out);
        assert_eq!(out.unplaced_texts, []);
        let [entity, anchor] = &out.entities[..] else {
            panic!("a text and its anchor: {:?}", out.entities)
        };
        let EntityDefinition::Defined { form, .. } = &entity.definition else {
            panic!("a text")
        };
        assert!(matches!(&**form, EntityForm::Text(text) if text.layout == Some(path)));
        let point = |at: &Point2| FinitePoint3::new(Point3::new(at.u, at.v, 0.0)).unwrap();
        let options = &entity.native_options;
        assert_eq!(
            options.get("sldprt:text_character_positions"),
            Some(&NativeOption::List(
                characters
                    .iter()
                    .map(|at| NativeOption::Point(point(at)))
                    .collect()
            ))
        );
        assert_eq!(
            options.get("sldprt:text_character_normals"),
            Some(&NativeOption::List(vec![NativeOption::Vector(up); 2]))
        );
        assert_eq!(anchor.roles[0].role, DefiningRole::Anchor);
        assert_eq!(
            anchor.definition,
            EntityDefinition::Free(PlanarCurve::Point(
                FinitePoint2::new(characters[0]).unwrap()
            ))
        );
    }

    /// `docs/formats/sldprt.md`, "Sketch objects": a point is 1/96 inch of cap height.
    #[test]
    fn a_point_size_is_a_cap_height_and_a_native_option() {
        let anchor = Some(Point2::new(1.0, 2.0));
        let stored = stored(SketchTextSize::Points(18.try_into().unwrap()), anchor);
        let mut out = Sketches::default();
        restate(&stored, None, &mut out);
        assert_eq!(out.unstyled_texts, []);
        let EntityDefinition::Defined { form, .. } = &out.entities[0].definition else {
            panic!("a text")
        };
        let EntityForm::Text(text) = &**form else {
            panic!("a text")
        };
        let Some(Dimension::Literal(height)) = &text.text.height else {
            panic!("a cap height")
        };
        assert!((height.get() - 4.7625).abs() < 1e-9);
        let size = cadmpeg_ir::codec_name!("sldprt:text_point_size");
        assert!(out.entities[0].native_options.contains_key(&size));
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
