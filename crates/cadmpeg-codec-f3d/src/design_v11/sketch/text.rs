// SPDX-License-Identifier: Apache-2.0
//! Sketch text and the relation that places it (§3.1).

use std::collections::{HashMap, HashSet};

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::ids::{SketchConstraintId, SketchEntityId};
use cadmpeg_ir::design::ops::sketch::{
    DefiningRole, EntityDefinition, EntityForm, EntityRole, Planar, PlanarCurve, SketchEntity,
    SketchText, TextAlign, TextContent, TextLayout,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::units::{Quantity, ValueKind};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length};

use super::{PlanarRecords, Points, Scope, Sketches};
use crate::design::constraints::scalar_close;
use crate::design::sketches::{
    SketchConstraint, SketchConstraintDefinition as Kind, SketchEntity as Stored,
};
use crate::loss::F3dLossCode;
use cadmpeg_core::decode::unique_index;
use cadmpeg_f3d_native::ids::native_stream;
use cadmpeg_f3d_native::records::sketch_geometry::{SketchText as Record, SketchTextLayout};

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
            let Ok(anchor) = SketchEntityId::mint(format!("{id}:anchor")) else {
                return native("has no valid anchor identity", losses);
            };
            if points.contains(&anchor) {
                return native("has an occupied anchor identity", losses);
            }
            out.entities.push(SketchEntity {
                roles: vec![EntityRole {
                    of: id.clone(),
                    role: DefiningRole::Anchor,
                }],
                construction: Some(true),
                ..SketchEntity::new(
                    anchor,
                    entity.sketch.clone(),
                    EntityDefinition::Free(PlanarCurve::Point(placement.anchor)),
                )
            });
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

fn content(stored: &Record, scope: &Scope<'_>) -> Result<TextContent, String> {
    let height = match stored.layout {
        SketchTextLayout::TextexTag {
            second_reference: Some(index),
            ..
        } => {
            return Err(format!(
                "has content driven by the parameter of owner record {index}"
            ))
        }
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
            if !value.is_some_and(|v| scalar_close(v.get(), stored.height.get()))
                || !scope.parameters.iter().any(|p| {
                    p.id == *parameter && p.kind == Some(ValueKind::Quantity(Quantity::LENGTH))
                })
            {
                return Err(format!("cannot bind its height to {parameter}"));
            }
            Dimension::Parameter(parameter.clone())
        }
        _ => Dimension::Literal(Length::new(stored.height.get()).ok_or("has invalid height")?),
    };
    let (horizontal, vertical) = match stored.alignment() {
        None => (None, None),
        Some(alignment) => {
            let horizontal = match alignment.horizontal {
                1 => TextAlign::Start,
                2 => TextAlign::End,
                3 => TextAlign::Center,
                unknown => return Err(format!("has unknown horizontal alignment {unknown}")),
            };
            let vertical = match alignment.vertical {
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
        horizontal,
        vertical,
        ..TextContent::new(NonBlankString::new(stored.text.clone()).ok_or("has blank content")?)
    })
}
