// SPDX-License-Identifier: Apache-2.0
//! Sketch text and the relation that places it (§3.1).

use cadmpeg_ir::design::parameter::{dimension_binding, DimensionBinding};
use cadmpeg_ir::scalar::scalar_close;
use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::sketch::{
    EntityForm, Planar, PlanarCurve, SketchEntity, SketchText, TextAlign, TextContent, TextLayout,
    TextMirror,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Point2;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FinitePoint2, FiniteReal, Length};

use super::{PlanarRecords, Points, Scope, Sketches};
use crate::design::decode::sketch::sketch_text_flips;
use crate::design::sketches::{
    SketchConstraint, SketchConstraintDefinition as Kind, SketchEntity as Stored,
};
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::unique_index;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::sketch_geometry::{
    SketchText as Record, SketchTextLayout, TextPlacement,
};

pub(super) struct Layouts<'a> {
    records: HashMap<&'a SketchEntityId, Option<&'a SketchConstraint>>,
    consumed: HashSet<&'a SketchConstraintId>,
}

impl<'a> Layouts<'a> {
    pub(super) fn new(held: &PlanarRecords<'a>) -> Self {
        let records = unique_index(held.constraints.iter().filter_map(|constraint| {
            match &constraint.definition {
                Kind::TextFrame { text, .. } | Kind::TextPath { text, .. } => {
                    Some((text, *constraint))
                }
                _ => None,
            }
        }));
        Self {
            records,
            consumed: HashSet::new(),
        }
    }

    pub(super) fn consumed(&self, id: &SketchConstraintId) -> bool {
        self.consumed.contains(id)
    }

    pub(super) fn project(
        &mut self,
        entity: &Stored,
        stored: &Record,
        scope: &Scope<'_>,
        points: &Points<'_>,
        out: &mut Sketches,
        losses: &mut Vec<LossNote>,
    ) -> (EntityForm<Planar>, NativeOptions) {
        let id = entity.id();
        let native = |reason: &str, losses: &mut Vec<LossNote>| {
            losses.push(F3dLossCode::DesignSketchEntityNative.note(format!(
                "sketch text {id} {reason}; it states its native kind"
            )));
            (
                EntityForm::Native(cadmpeg_core::nonblank_literal!("f3d:text")),
                NativeOptions::new(),
            )
        };
        let mut text = match content(stored, scope) {
            Ok(text) => text,
            Err(reason) => return native(&reason, losses),
        };
        let relation = self.records.get(id).copied();
        let layout = match relation {
            Some(Some(constraint)) => match &constraint.definition {
                Kind::TextFrame { frame, .. }
                    if !frame.is_empty()
                        && frame
                            .iter()
                            .all(|of| !points.is_origin(of) && points.curve(of).is_some()) =>
                {
                    Some(TextLayout::Frame(frame.clone()))
                }
                Kind::TextPath {
                    path,
                    glyph_transforms,
                    ..
                } if !glyph_transforms.is_empty()
                    && points
                        .curve(path)
                        .is_some_and(|curve| !matches!(curve, PlanarCurve::Point(_))) =>
                {
                    if text.mirror.is_some() {
                        return native("is mirrored along a path", losses);
                    }
                    Some(TextLayout::Path {
                        curve: path.clone(),
                        reversed: None,
                    })
                }
                _ => return native("has an unresolved layout", losses),
            },
            Some(None) => return native("has multiple layout relations", losses),
            None if stored.placement().is_some() => None,
            None => return native("has no anchor, frame or path", losses),
        };
        if let Some(placement) = stored.placement() {
            let at = if placement.turned_over {
                let Some(at) = layout.as_ref().and_then(|layout| match layout {
                    TextLayout::Frame(frame) => {
                        turned_over_start(frame, &placement, points, scope.linear)
                    }
                    TextLayout::Path { .. } => None,
                }) else {
                    return native(
                        "is turned over and has no frame of lines at its anchor",
                        losses,
                    );
                };
                at
            } else {
                placement.anchor
            };
            let Some(anchor) = SketchEntity::text_anchor_id(id) else {
                return native("has no valid anchor identity", losses);
            };
            if points.contains(&anchor) {
                return native("has an occupied anchor identity", losses);
            }
            out.entities.push(SketchEntity::text_anchor(
                anchor,
                id.clone(),
                entity.sketch.clone(),
                at,
            ));
            if placement.turned_over
                && matches!(text.vertical, Some(TextAlign::Start | TextAlign::End))
            {
                losses.push(F3dLossCode::SketchTextAlignmentAssumed.note(format!(
                    "sketch text {id} is turned over; its vertical alignment is stated on the assumption that the top and the bottom of its frame turn over with it"
                )));
            }
            if stored.alignment().is_none() && text.mirror.is_some() {
                losses.push(F3dLossCode::SketchTextAlignmentAssumed.note(format!(
                    "sketch text {id} has a horizontal flip and stores no alignment; it is aligned on the assumption that the flip mirrors it about its anchor"
                )));
            }
        }
        if let Some(Some(constraint)) = relation {
            self.consumed.insert(&constraint.id);
        }
        let mut options = NativeOptions::new();
        let mut native_fields = Vec::new();
        if !matches!(stored.font_family.as_str(), "Arial" | "Verdana") {
            if let Some(height) = text.height.take() {
                native_fields.push("nominal height");
                options.insert(
                    cadmpeg_ir::codec_name!("f3d:text_height"),
                    NativeOption::Length(height),
                );
            }
        }
        if stored.font_weight != 400 {
            native_fields.push("font weight");
            options.insert(
                cadmpeg_ir::codec_name!("f3d:font_weight"),
                NativeOption::Integer(Dimension::Literal(i64::from(stored.font_weight))),
            );
        }
        if matches!(layout, Some(TextLayout::Path { .. })) {
            native_fields.push("per-glyph placements");
        }
        if content_owner(stored).is_some() {
            native_fields.push("the parameter of its content");
        }
        if !native_fields.is_empty() {
            losses.push(F3dLossCode::SketchTextStyleUnprojected.note(format!(
                "sketch text {id} retains {} as native data",
                native_fields.join(", ")
            )));
        }
        (
            EntityForm::Text(Box::new(SketchText {
                layout,
                ..SketchText::new(text)
            })),
            options,
        )
    }
}

/// The corner of `frame` at which a text with the rotation of `placement` and
/// no turn starts, in a frame that starts at the anchor of `placement` and
/// runs along the turned-over axes.
fn turned_over_start(
    frame: &[SketchEntityId],
    placement: &TextPlacement<FinitePoint2>,
    points: &Points<'_>,
    linear: f64,
) -> Option<FinitePoint2> {
    let (sin, cos) = placement.rotation.get().portable_sin_cos();
    let anchor = placement.anchor.get();
    let mut left = f64::INFINITY;
    let mut top = f64::NEG_INFINITY;
    let mut bottom = f64::INFINITY;
    for line in frame {
        let PlanarCurve::Line { start, end } = points.curve(line)? else {
            return None;
        };
        for point in [start.get(), end.get()] {
            let (u, v) = (point.u - anchor.u, point.v - anchor.v);
            left = left.min(u * cos + v * sin);
            let up = v * cos - u * sin;
            top = top.max(up);
            bottom = bottom.min(up);
        }
    }
    if left.abs() > linear || top.abs() > linear || bottom >= -linear {
        return None;
    }
    FinitePoint2::new(Point2::new(
        anchor.u - bottom * sin,
        anchor.v + bottom * cos,
    ))
}

/// The owner record of the parameter that drives the content of `stored`.
fn content_owner(stored: &Record) -> Option<u32> {
    match stored.layout {
        SketchTextLayout::TextexTag {
            second_reference, ..
        } => second_reference,
        SketchTextLayout::TxtTag { .. } => None,
    }
}

fn content(stored: &Record, scope: &Scope<'_>) -> Result<TextContent, String> {
    if let Some(owner) = content_owner(stored) {
        let parameter = native_stream(&stored.id)
            .and_then(|stream| scope.records.owned_by(stream, owner))
            .ok_or_else(|| {
                format!("names the content owner {owner}, which owns no single parameter")
            })?;
        if scope.records.stored_text(parameter) != Some(stored.text.as_str()) {
            return Err(format!("has other content than {parameter}"));
        }
    }
    let height = match stored.layout {
        SketchTextLayout::TextexTag {
            first_reference: Some(index),
            ..
        } => {
            let parameter = native_stream(&stored.id)
                .and_then(|stream| scope.records.owned_by(stream, index))
                .ok_or_else(|| {
                    format!("names the height owner {index}, which owns no single parameter")
                })?;
            let value = scope.records.stored_value(parameter, Quantity::LENGTH);
            let held = scope.parameters.iter().find(|p| p.id == *parameter);
            let held = held.and_then(|p| p.kind.as_ref());
            if value.is_none_or(|v| !scalar_close(v.get(), stored.height.get()))
                || dimension_binding(held, Quantity::LENGTH, false) != DimensionBinding::Parameter
            {
                return Err(format!("cannot bind its height to {parameter}"));
            }
            Dimension::Parameter(parameter.clone())
        }
        _ => Dimension::Literal(Length::new(stored.height.get()).ok_or("has invalid height")?),
    };
    let flips = sketch_text_flips(stored).ok_or("has a flip of unknown meaning")?;
    let turned_over = stored
        .placement()
        .is_some_and(|placement| placement.turned_over);
    if (turned_over || flips.horizontal || flips.vertical) && stored.text.contains(['\n', '\r']) {
        return Err("is mirrored and has several lines".to_owned());
    }
    let mirror = match (flips.horizontal, flips.vertical != turned_over) {
        (false, false) => None,
        (true, false) => Some(TextMirror::Horizontal),
        (false, true) => Some(TextMirror::Vertical),
        (true, true) => Some(TextMirror::Both),
    };
    let (horizontal, vertical) = match stored.alignment() {
        None => (flips.horizontal.then_some(TextAlign::End), None),
        Some(alignment) => {
            let horizontal = match alignment.horizontal {
                1 => TextAlign::Start,
                2 => TextAlign::End,
                3 => TextAlign::Center,
                unknown => return Err(format!("has unknown horizontal alignment {unknown}")),
            };
            let vertical = match alignment.vertical {
                1 if turned_over => TextAlign::Start,
                2 if turned_over => TextAlign::End,
                1 => TextAlign::End,
                2 => TextAlign::Start,
                3 => TextAlign::Center,
                unknown => return Err(format!("has unknown vertical alignment {unknown}")),
            };
            (Some(horizontal), Some(vertical))
        }
    };
    Ok(TextContent {
        font: Some(
            NonBlankString::new(stored.font_family.clone()).ok_or("has a blank font family")?,
        ),
        height: Some(height),
        width_factor: stored
            .width_factor()
            .filter(|w| w.get() > 0.0)
            .and_then(|w| FiniteReal::new(w.get()))
            .map(Dimension::Literal),
        angle: stored.placement().map(|p| Dimension::Literal(p.rotation)),
        mirror,
        horizontal,
        vertical,
        ..TextContent::new(NonBlankString::new(stored.text.clone()).ok_or("has blank content")?)
    })
}
