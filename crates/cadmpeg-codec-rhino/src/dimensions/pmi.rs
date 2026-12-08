// SPDX-License-Identifier: Apache-2.0
//! Dimension objects as PMI: the dimension, with what it measures, and the
//! presentation that depicts it. A centre mark is a presentation alone.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::design::dimension::Dimension as Value;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::ids::{IdentityKey, PmiId};
use cadmpeg_ir::pmi::{
    DimensionDisplay, MeasuredIn, PmiAnnotation, PmiDefinition, PmiDimension, PmiDimensionKind,
    PmiQuantity, PmiValue, Presentation, PresentationForm, TextStyle,
};
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, PositiveLength, PositiveReal};

use super::{Definition, Dimension, DimensionFamily, OrdinateAxis};
use crate::history::v11::options::{boolean, length, real_list, Options};
use crate::loss::RhinoLossCode;
use crate::rich_text;
use crate::views::layouts::{DetailView, Frame, Space};

/// Where a dimension object lies, as the document resolves it.
pub(crate) struct Site<'a> {
    pub(crate) key: &'a IdentityKey,
    pub(crate) name: &'a str,
    pub(crate) visible: Option<bool>,
    /// The object record.
    pub(crate) record: &'a str,
    pub(crate) space: Space,
    pub(crate) frame: Option<Frame>,
    /// The detail view the dimension measures through.
    pub(crate) detail: Option<&'a DetailView>,
    /// Page lengths and model lengths have one unit.
    pub(crate) one_unit: bool,
}

/// The annotations a dimension object states.
pub(crate) struct Projected {
    pub(crate) annotations: Vec<PmiAnnotation>,
    /// The dimension whose nominal is computed from its points.
    pub(crate) derived_nominal: Option<PmiId>,
    /// What is not stated, and why.
    pub(crate) losses: Vec<(RhinoLossCode, &'static str)>,
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    dimension: &Dimension,
    site: &Site<'_>,
) -> Result<Projected, CodecError> {
    Projection {
        dimension,
        site,
        measured: Options::new(ctx),
        shown: Options::new(ctx),
        losses: Vec::new(),
    }
    .project()
}

/// The text a dimension shows in place of its number.
pub(super) enum ShownText {
    Number,
    Text(String),
    /// Text around the number, or text with a field in it.
    Template(String),
}

/// The text that `text` shows, where `<>` stands for the number.
pub(super) fn shown_text(text: &str) -> ShownText {
    let Some(plain) = rich_text::plain(text) else {
        return ShownText::Template(text.to_owned());
    };
    if plain.trim().is_empty() || plain.trim() == "<>" {
        ShownText::Number
    } else if plain.contains("<>") || rich_text::has_field(&plain) {
        ShownText::Template(plain)
    } else {
        ShownText::Text(plain)
    }
}

struct Projection<'a, 'c, 'd> {
    dimension: &'a Dimension,
    site: &'a Site<'a>,
    /// The options of the dimension.
    measured: Options<'c, 'd>,
    /// The options of its presentation.
    shown: Options<'c, 'd>,
    losses: Vec<(RhinoLossCode, &'static str)>,
}

impl Projection<'_, '_, '_> {
    fn project(mut self) -> Result<Projected, CodecError> {
        self.losses.extend(self.unresolved_references());
        let presentation_id = id("presentation", self.site.key)?;
        let dimension_id = id("dimension", self.site.key)?;
        let text = self.text()?;
        self.display_options()?;
        let centre_mark = match self.dimension.definition {
            Definition::CenterMark { radius } => Some(radius),
            _ => None,
        };
        let form = match centre_mark {
            Some(radius) => PresentationForm::CenterMark {
                radius: NonNegativeLength::new(radius.get()),
            },
            None => PresentationForm::Dimension(self.display()?),
        };
        if self.site.frame.is_none() {
            self.unstated("its placement");
        }
        let at = match (centre_mark, self.dimension.use_default_text_point) {
            (Some(_), _) => Some([0.0, 0.0]),
            (None, false) => Some(self.dimension.user_text_point.get()),
            (None, true) => None,
        };
        let mut annotations = Vec::new();
        let mut derived_nominal = None;
        let mut semantics = Vec::new();
        if centre_mark.is_none() {
            let (dimension, derived) = self.semantic()?;
            derived_nominal = derived.then(|| dimension_id.clone());
            let mut annotation = PmiAnnotation::new(
                dimension_id.clone(),
                Vec::new(),
                PmiDefinition::Dimension(dimension),
            );
            annotation.name = self.name();
            annotation.native_ref = cadmpeg_ir::native::native_record_id(self.site.record);
            semantics.push(dimension_id);
            annotations.push(annotation);
        }
        let mut presentation = Presentation::new(
            text,
            self.site
                .frame
                .as_ref()
                .map(|frame| frame.placement(at, None)),
            semantics,
        );
        presentation.form = Some(form);
        presentation.text_style = self.text_style();
        let mut shown = PmiAnnotation::new(
            presentation_id,
            Vec::new(),
            PmiDefinition::Presentation(presentation),
        );
        shown.visible = self.site.visible;
        shown.native_ref = cadmpeg_ir::native::native_record_id(self.site.record);
        shown.native_options = self.shown.into_map();
        match annotations.first_mut() {
            Some(dimension) => dimension.native_options = self.measured.into_map(),
            None => {
                shown.name = (!self.site.name.trim().is_empty()).then(|| self.site.name.to_owned());
                shown.native_options.append(&mut self.measured.into_map());
            }
        }
        annotations.push(shown);
        Ok(Projected {
            annotations,
            derived_nominal,
            losses: self.losses,
        })
    }

    fn name(&self) -> Option<String> {
        (!self.site.name.trim().is_empty()).then(|| self.site.name.to_owned())
    }

    fn unstated(&mut self, what: &'static str) {
        self.losses.push((RhinoLossCode::DrawingFactUnstated, what));
    }

    fn unresolved_references(&self) -> Vec<(RhinoLossCode, &'static str)> {
        let mut losses = Vec::new();
        if matches!(
            self.dimension.family,
            DimensionFamily::Modern { dimstyle_id } if !dimstyle_id.is_nil()
        ) {
            losses.push((RhinoLossCode::DimensionStyleUnresolved, "its style"));
        }
        if !self.dimension.detail_measured.is_nil() && self.site.detail.is_none() {
            losses.push((
                RhinoLossCode::DimensionDetailReferenceUnresolved,
                "the detail view it measures through",
            ));
        }
        losses
    }

    /// The dimension, and whether its nominal is computed from its points.
    fn semantic(&mut self) -> Result<(PmiDimension, bool), CodecError> {
        use PmiDimensionKind as Kind;
        let (kind, axis) = match &self.dimension.definition {
            Definition::Linear { .. } => (Kind::Linear, Some([1.0, 0.0])),
            Definition::Ordinate {
                measured_direction: OrdinateAxis::X,
                ..
            } => (Kind::Ordinate, Some([1.0, 0.0])),
            Definition::Ordinate {
                measured_direction: OrdinateAxis::Y,
                ..
            } => (Kind::Ordinate, Some([0.0, 1.0])),
            Definition::Radial { diameter: true, .. } => (Kind::Diameter, None),
            Definition::Radial { .. } | Definition::CenterMark { .. } => (Kind::Radius, None),
            Definition::Angular { .. } => (Kind::Angular, None),
        };
        let angular = matches!(kind, Kind::Angular);
        let mut stated = PmiDimension::new(kind);
        stated.measured = match (self.site.space, self.site.detail) {
            (Space::Model, _) => Some(MeasuredIn::Model),
            (Space::Page(_), Some(detail)) => Some(MeasuredIn::View(detail.id.clone())),
            (Space::Page(_), None) => match &self.site.frame {
                Some(Frame::Sheet { on, .. }) if self.dimension.detail_measured.is_nil() => {
                    Some(MeasuredIn::Sheet(on.clone()))
                }
                _ => None,
            },
            (Space::Unknown, _) => None,
        };
        if stated.measured.is_none() {
            self.unstated("the space it measures");
        }
        if let (Some(axis), Some(frame), Some(_)) = (axis, &self.site.frame, &stated.measured) {
            stated.along = frame.along(axis, self.site.detail);
            if stated.along.is_none() {
                self.unstated("the direction it measures along");
            }
        }
        let quantity = if angular {
            PmiQuantity::Angle
        } else {
            PmiQuantity::Length
        };
        // A page length states a model length where the two have one unit.
        let one_unit = angular
            || self.site.space == Space::Model
            || self.site.one_unit
            || (self.site.detail.is_none() && self.dimension.distance_scale == PositiveReal::ONE);
        if one_unit {
            stated.nominal =
                PmiValue::new(self.dimension.measurement, quantity).map(Value::Literal);
        }
        if stated.nominal.is_none() {
            self.unstated("its measured value");
        }
        let stored = angular && !matches!(self.dimension.family, DimensionFamily::Modern { .. });
        let derived = stated.nominal.is_some() && !stored;
        self.measured
            .integer("annotation_type", self.dimension.annotation_type)?;
        if self.dimension.distance_scale != PositiveReal::ONE {
            self.measured
                .scalar("distance_scale", self.dimension.distance_scale.get())?;
        }
        if !self.dimension.detail_measured.is_nil()
            && !matches!(stated.measured, Some(MeasuredIn::View(_)))
        {
            self.measured.text(
                "detail_measured",
                &self.dimension.detail_measured.to_string(),
            )?;
        }
        Ok((stated, derived))
    }

    /// The text that stands in place of the number.
    fn text(&mut self) -> Result<Option<String>, CodecError> {
        let dimension = self.dimension;
        let source = match &dimension.family {
            DimensionFamily::Legacy { .. } if dimension.user_text.trim().is_empty() => {
                &dimension.rich_text
            }
            _ => &dimension.user_text,
        };
        let text = match shown_text(source) {
            ShownText::Number => None,
            ShownText::Text(text) => Some(text),
            ShownText::Template(template) => {
                self.shown.text("user_text", &template)?;
                if rich_text::has_field(&template) || rich_text::plain(&template).is_none() {
                    self.unstated("its text");
                }
                None
            }
        };
        let shown = &dimension.rich_text;
        if !matches!(shown_text(shown), ShownText::Number) && shown != source {
            self.shown.text("rich_text", shown)?;
        }
        if let DimensionFamily::V2 { default_text, .. } = &dimension.family {
            if !default_text.trim().is_empty() && default_text != source && default_text != shown {
                self.shown.text("default_text", default_text)?;
            }
        }
        Ok(text)
    }

    fn text_style(&self) -> Option<TextStyle> {
        let DimensionFamily::Legacy { text_height, .. } = &self.dimension.family else {
            return None;
        };
        let height = PositiveLength::new(text_height.get())?;
        Some(TextStyle {
            height: Some(height),
            font_family: None,
        })
    }

    fn display_options(&mut self) -> Result<(), CodecError> {
        let dimension = self.dimension;
        let shown = &mut self.shown;
        shown.set(
            "flip_arrows",
            NativeOption::List(dimension.flip_arrows.map(boolean).to_vec()),
        )?;
        shown.integer("arrow_position", dimension.arrow_position)?;
        shown.bool("allow_text_scaling", dimension.allow_text_scaling)?;
        shown.set(
            "horizontal_direction",
            real_list(&dimension.horizontal_direction.get()),
        )?;
        match &dimension.family {
            DimensionFamily::Modern { dimstyle_id } => {
                if !dimstyle_id.is_nil() {
                    shown.text("dimstyle_id", &dimstyle_id.to_string())?;
                }
            }
            DimensionFamily::Legacy {
                dimstyle_index,
                text_display_mode,
                justification,
                ..
            } => {
                shown.integer("dimstyle_index", *dimstyle_index)?;
                shown.integer("text_display_mode", *text_display_mode)?;
                shown.integer("justification", *justification)?;
            }
            DimensionFamily::V2 {
                points,
                angular_radius,
                ..
            } => {
                let points = points
                    .iter()
                    .map(|point| NativeOption::List(lengths(point.get())))
                    .collect();
                shown.set("points", NativeOption::List(points))?;
                if let Some(radius) = angular_radius {
                    shown.length("radius", FiniteReal::from(*radius))?;
                }
            }
        }
        if matches!(self.site.frame, Some(Frame::Sheet { .. }))
            && !matches!(dimension.definition, Definition::Linear { .. })
        {
            self.point_option("plane_origin", [0.0, 0.0])?;
        }
        Ok(())
    }

    /// The point `point` of the dimension's plane, in the placement's frame.
    fn point_option(&mut self, key: &str, point: [f64; 2]) -> Result<(), CodecError> {
        match self
            .site
            .frame
            .as_ref()
            .and_then(|frame| frame.point(point))
        {
            Some(point) => self
                .shown
                .set(key, NativeOption::List(lengths(point.get()))),
            None => Ok(()),
        }
    }

    fn display(&mut self) -> Result<DimensionDisplay, CodecError> {
        let empty = DimensionDisplay {
            number_format: None,
            negated: None,
            line_directions: None,
            anchors: Vec::new(),
            line_at: None,
        };
        let (anchors, line_at) = match &self.dimension.definition {
            Definition::Linear {
                definition_point,
                dimension_line_point,
            } => (
                vec![[0.0, 0.0], definition_point.get()],
                dimension_line_point.get(),
            ),
            Definition::Angular {
                first_direction,
                second_direction,
                first_extension_offset,
                second_extension_offset,
                dimension_line_point,
            } => {
                for (key, direction) in [
                    ("first_direction", first_direction),
                    ("second_direction", second_direction),
                ] {
                    self.shown.set(key, real_list(&direction.get()))?;
                }
                self.shown.set(
                    "extension_offsets",
                    NativeOption::List(vec![
                        length(*first_extension_offset),
                        length(*second_extension_offset),
                    ]),
                )?;
                (Vec::new(), dimension_line_point.get())
            }
            Definition::Radial {
                radius_point,
                dimension_line_point,
                ..
            } => (vec![radius_point.get()], dimension_line_point.get()),
            Definition::Ordinate {
                definition_point,
                leader_point,
                kink_offsets,
                ..
            } => {
                self.shown.set(
                    "kink_offsets",
                    NativeOption::List(kink_offsets.map(length).to_vec()),
                )?;
                (vec![definition_point.get()], leader_point.get())
            }
            Definition::CenterMark { .. } => return Ok(empty),
        };
        let Some(frame) = &self.site.frame else {
            return Ok(empty);
        };
        Ok(DimensionDisplay {
            anchors: anchors
                .into_iter()
                .filter_map(|point| frame.point(point))
                .collect(),
            line_at: frame.point(line_at),
            ..empty
        })
    }
}

fn lengths(point: [f64; 2]) -> Vec<NativeOption> {
    point
        .into_iter()
        .filter_map(FiniteReal::new)
        .map(length)
        .collect()
}

fn id(kind: &'static str, key: &IdentityKey) -> Result<PmiId, CodecError> {
    PmiId::try_from(format!("rhino:{kind}:pmi#{}", key.as_str()))
        .map_err(|error| CodecError::malformed(error.to_string()))
}

#[cfg(test)]
mod tests;
