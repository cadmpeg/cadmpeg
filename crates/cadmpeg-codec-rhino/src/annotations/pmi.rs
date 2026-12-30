// SPDX-License-Identifier: Apache-2.0
//! Text, leader, and text-dot objects as PMI presentations.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::geometry::nurbs::NurbsCurve;
use cadmpeg_ir::ids::PmiId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::pmi::{
    HorizontalAnchor, Placement, PmiAnnotation, PmiDefinition, Presentation, PresentationForm,
    TextAnchor, TextStyle, VerticalAnchor,
};
use cadmpeg_ir::scalar::{FinitePoint3, FiniteVector};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeReal, PositiveLength};

use super::{AnnotationArrowRecord, AnnotationKind, AnnotationRecord, TextDotRecord};
use crate::history::v11::options::Options;
use crate::rich_text;
use crate::settings::Plane;
use crate::views::layouts::{Layouts, Space};

pub(crate) struct Note {
    pub(crate) source_order: usize,
    pub(crate) annotation: PmiAnnotation,
    /// The line the annotation draws in model space, which no 2D member of its
    /// presentation can hold.
    pub(crate) stroke: Option<NurbsCurve>,
    pub(crate) unstated: Vec<&'static str>,
}

pub(super) struct Source<'a> {
    pub(super) order: usize,
    pub(super) name: &'a str,
    pub(super) visible: Option<bool>,
    pub(super) space: Space,
    pub(super) layouts: &'a Layouts,
}

impl Source<'_> {
    pub(super) fn annotation(&self, record: &AnnotationRecord) -> Result<Note, CodecError> {
        let mut unstated = Vec::new();
        let source = record
            .legacy_user_text
            .as_deref()
            // The rich text of a V2 annotation is the text it shows, and that
            // of a later one the text a formula with a field showed.
            .filter(|text| record.v2_default_text.is_none() && !text.trim().is_empty())
            .filter(|text| !rich_text::has_field(text) || record.rich_text.trim().is_empty())
            .unwrap_or(&record.rich_text);
        let text = text(rich_text::plain(source), &mut unstated);
        let plane = Plane {
            origin: record.plane_origin,
            xaxis: record.plane_x_axis,
            yaxis: record.plane_y_axis,
            zaxis: record.plane_z_axis,
            equation: record.plane_equation,
        };
        let frame = self.layouts.frame(self.space, &plane);
        if frame.is_none() {
            unstated.push("its placement");
        }
        // Only a text record of archive version 6 and later stores a rotation
        // that turns what it shows.
        let modern = record.legacy_text_display_mode.is_none() && record.v2_default_text.is_none();
        let rotation = (modern && matches!(record.kind, AnnotationKind::Text))
            .then_some(record.text_rotation_radians);
        let placement = frame
            .as_ref()
            .map(|frame| frame.placement(Some([0.0, 0.0]), rotation));
        let mut presentation = Presentation::new(text, placement, Vec::new());
        presentation.anchor = anchor(record, presentation.text.as_deref());
        presentation.form = match record.kind {
            AnnotationKind::Text => Some(PresentationForm::Note),
            AnnotationKind::Leader => Some(PresentationForm::Leader {
                path: record
                    .leader_points
                    .iter()
                    .filter_map(|point| frame.as_ref()?.point(point.map(FiniteReal::get)))
                    .collect(),
            }),
            AnnotationKind::Annotation => None,
        };
        let height = match &record.v2_text {
            Some(text) => Some(text.text_height.get()),
            None => record.legacy_text_height.map(NonNegativeReal::get),
        };
        let face = record
            .v2_text
            .as_ref()
            .map_or("", |text| text.face_name.as_str());
        presentation.text_style = style(height, face);
        self.note(&record.id, presentation, unstated)
    }

    pub(super) fn dot(
        &self,
        ctx: &DecodeContext<'_>,
        record: &TextDotRecord,
    ) -> Result<Note, CodecError> {
        let mut unstated = Vec::new();
        let shown = rich_text::line_feeds(&record.data.primary_text);
        let text = text(Some(shown), &mut unstated);
        let center = record.data.center.map(FiniteReal::get);
        let placement = match self.space {
            Space::Model => FinitePoint3::new(Point3::from(center)).map(Placement::Point),
            Space::Page(viewport) => self.layouts.on_page(viewport, [center[0], center[1]]),
            Space::Unknown => None,
        };
        if placement.is_none() {
            unstated.push("its placement");
        }
        let mut presentation = Presentation::new(text, placement, Vec::new());
        presentation.anchor = Some(TextAnchor::CENTER);
        presentation.form = Some(PresentationForm::Note);
        presentation.text_style = style(None, &record.data.font_face);
        let mut note = self.note(&record.id, presentation, unstated)?;
        if !record.data.secondary_text.trim().is_empty() {
            let mut options = Options::new(ctx);
            options.text("secondary_text", &record.data.secondary_text)?;
            note.annotation.native_options = options.into_map();
        }
        Ok(note)
    }

    /// An arrow is a leader whose tip is its head. On a page its path lies in
    /// the sheet. In model space it lies in no stated plane, so the leader
    /// stands at its tip and draws a line from tail to head.
    pub(super) fn arrow(&self, record: &AnnotationArrowRecord) -> Result<Note, CodecError> {
        let mut unstated = Vec::new();
        let [tail, head] = [record.tail, record.head].map(|point| point.map(FiniteReal::get));
        let mut path = Vec::new();
        let mut stroke = None;
        let placement = match self.space {
            Space::Model => {
                stroke = segment(tail, head)?;
                FinitePoint3::new(Point3::from(head)).map(Placement::Point)
            }
            Space::Page(viewport) => self.layouts.on_page(viewport, [head[0], head[1]]),
            Space::Unknown => None,
        };
        match &placement {
            None => unstated.push("its placement"),
            Some(_) if head == tail => unstated.push("its direction"),
            Some(Placement::Drawing { .. }) => path.extend(
                [head, tail]
                    .into_iter()
                    .filter_map(|point| FiniteVector::new([point[0], point[1]])),
            ),
            Some(_) => {}
        }
        let mut presentation = Presentation::new(None, placement, Vec::new());
        presentation.form = Some(PresentationForm::Leader { path });
        let mut note = self.note(&record.id, presentation, unstated)?;
        note.stroke = stroke;
        Ok(note)
    }

    fn note(
        &self,
        record: &str,
        presentation: Presentation,
        unstated: Vec<&'static str>,
    ) -> Result<Note, CodecError> {
        let key = record.rsplit_once('#').map_or(record, |(_, key)| key);
        let id = PmiId::try_from(format!("rhino:presentation:pmi#{key}"))
            .map_err(|error| CodecError::malformed(error.to_string()))?;
        let mut annotation =
            PmiAnnotation::new(id, Vec::new(), PmiDefinition::Presentation(presentation));
        annotation.name = crate::presentation::named(self.name);
        annotation.visible = self.visible;
        annotation.native_ref = cadmpeg_ir::native::native_record_id(record);
        Ok(Note {
            source_order: self.order,
            annotation,
            stroke: None,
            unstated,
        })
    }
}

/// The line from `tail` to `head` over its length, or nothing where the two
/// are one point.
fn segment(tail: [f64; 3], head: [f64; 3]) -> Result<Option<NurbsCurve>, CodecError> {
    let [tail, head] = [tail, head].map(Point3::from);
    let length = tail.distance(head);
    if length == 0.0 {
        return Ok(None);
    }
    NurbsCurve::from_lanes(
        1,
        vec![0.0, 0.0, length, length],
        vec![tail, head],
        None,
        false,
    )
    .map(Some)
    .map_err(|error| CodecError::malformed(error.to_string()))
}

fn text(plain: Option<String>, unstated: &mut Vec<&'static str>) -> Option<String> {
    let plain = plain.filter(|plain| !rich_text::has_field(plain));
    if plain.is_none() {
        unstated.push("its text");
    }
    plain.filter(|plain| !plain.trim().is_empty())
}

fn anchor(record: &AnnotationRecord, text: Option<&str>) -> Option<TextAnchor> {
    if !matches!(record.kind, AnnotationKind::Text) || record.v2_default_text.is_some() {
        return None;
    }
    let one_line = !record.wrapped && text.is_some_and(|text| !text.trim_end().contains('\n'));
    let last_baseline = one_line.then_some(VerticalAnchor::Baseline);
    let (horizontal, vertical) = match record.legacy_justification {
        Some(bits) => (
            match bits & 0b111 {
                0b000 | 0b001 => HorizontalAnchor::Left,
                0b010 => HorizontalAnchor::Center,
                0b100 => HorizontalAnchor::Right,
                _ => return None,
            },
            match (bits >> 16) & 0b111 {
                0b000 | 0b001 => last_baseline?,
                0b010 => VerticalAnchor::Middle,
                0b100 => VerticalAnchor::Top,
                _ => return None,
            },
        ),
        None => (
            match record.horizontal_alignment {
                0 => HorizontalAnchor::Left,
                1 => HorizontalAnchor::Center,
                2 => HorizontalAnchor::Right,
                _ => return None,
            },
            match record.vertical_alignment {
                0 => VerticalAnchor::Top,
                2 => VerticalAnchor::Baseline,
                3 => VerticalAnchor::Middle,
                5 => last_baseline?,
                6 => VerticalAnchor::Bottom,
                _ => return None,
            },
        ),
    };
    Some(TextAnchor {
        horizontal,
        vertical,
    })
}

fn style(height: Option<f64>, font_face: &str) -> Option<TextStyle> {
    let style = TextStyle {
        height: height.and_then(PositiveLength::new),
        font_family: crate::presentation::named(font_face),
        ..TextStyle::new()
    };
    (!style.is_empty()).then_some(style)
}
