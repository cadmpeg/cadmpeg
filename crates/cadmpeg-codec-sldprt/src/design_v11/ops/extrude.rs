// SPDX-License-Identifier: Apache-2.0
//! Extrudes.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::swept::{Extrude, ExtrudeDirection, ExtrudeOrigin};
use cadmpeg_ir::design::options::{
    BooleanOp, NativeOption, NativeOptions, SolidOutput, SymmetricMeasure,
};
use cadmpeg_ir::design::selection::{Anchor, Selection, SetSelection};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::features::{FeatureId, ParameterId};
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Length, PositiveLength};

use super::super::profile_check::Unchecked;
use super::super::typed::{listed, profile_differs, profile_unchecked, sketch_empty};
use super::picks::{coincident, named, text};
use super::swept::Profiles;
use super::Reader;
use crate::classification::{native_object_class, NativeClassKind};
use crate::history::classify::{is_legacy_history_extrusion, source_depth};
use crate::history::literals::{
    parse_angle_rad, parse_positive_dimension_length_mm, sole_length_parameter,
};
use crate::loss::SldprtLossCode;
use crate::resolved_features::extrusion_start::StartCondition;
use crate::resolved_features::terminations::{FaceCondition, SecondDirection, Termination};

/// What the extrudes of a part state with a loss.
#[derive(Default)]
pub(super) struct Losses {
    profiles: Profiles,
    /// The extrudes whose depth is their record's only dimension, named
    /// neither `Depth` nor `D1`, with that dimension.
    assumed: Vec<(FeatureId, ParameterId)>,
    draft_sense: Vec<FeatureId>,
    offset_sense: Vec<FeatureId>,
    through_next: Vec<FeatureId>,
}

impl Losses {
    pub(super) fn notes(&self) -> Vec<LossNote> {
        let mut notes = Vec::new();
        let mut note = |code: SldprtLossCode, features: &[FeatureId], what: &str| {
            if !features.is_empty() {
                notes.push(code.note(format!(
                    "{} extrudes retain their {what}: {}",
                    features.len(),
                    listed(features.iter().map(|id| id.as_str().to_owned()))
                )));
            }
        };
        note(
            SldprtLossCode::DesignExtrudeDraftSenseUnread,
            &self.draft_sense,
            "draft angle as a native option because its taper sense is not established",
        );
        note(
            SldprtLossCode::DesignExtrudeOffsetSenseUnread,
            &self.offset_sense,
            "face offset as a native option because its sense is not established",
        );
        note(
            SldprtLossCode::DesignExtrudeThroughNextUnmapped,
            &self.through_next,
            "through-next limit as a native kind because it has no equivalent neutral limit",
        );
        if !self.assumed.is_empty() {
            notes.push(SldprtLossCode::DesignExtrudeDepthAssumed.note(format!(
                "{} extrudes bind their blind depth to their record's only dimension, which is \
                 named neither Depth nor D1: {}",
                self.assumed.len(),
                listed(self.assumed.iter().map(|(feature, parameter)| {
                    format!("{} ({})", feature.as_str(), parameter.as_str())
                })),
            )));
        }
        notes.extend(profile_differs(
            SldprtLossCode::DesignExtrudeProfileDiffers,
            "extrudes",
            &self.profiles.differs,
        ));
        let (empty, unchecked): (Vec<_>, Vec<_>) = self
            .profiles
            .unchecked
            .iter()
            .partition(|(_, _, why)| *why == Unchecked::NoProfileCurve);
        notes.extend(sketch_empty(&empty));
        notes.extend(profile_unchecked(
            SldprtLossCode::DesignExtrudeProfileUnchecked,
            "extrudes",
            &unchecked,
        ));
        notes
    }
}

pub(super) fn extrude(mut reader: Reader<'_>) -> FeatureOperation {
    let context = reader.context;
    let objects = &context.read.objects;
    let record = reader.record;
    let spec = objects.end_specs.get(&record.id);
    let termination = spec.and_then(|spec| spec.termination.as_ref());
    let op = objects.operations.get(&record.id);
    let sheet = record.input_class.as_deref().map(native_object_class)
        == Some(NativeClassKind::SurfaceExtrusion);
    let solid = !sheet && !reader.thin();
    let mut native_options = NativeOptions::new();
    let span = reader.span(termination, &mut native_options);
    let depth_is_sole = matches!(reader.out.extrudes.assumed.last(),
        Some((feature, _)) if *feature == reader.feature.id);
    if record.parameters.contains_key("D3") && !depth_is_sole {
        reader.unread("the draft of an extrude");
    }
    if let Some(value) = reader.named_size("D3", Quantity::ANGLE, parse_angle_rad) {
        native_options.insert(
            cadmpeg_ir::codec_name!("sldprt:draft_angle"),
            NativeOption::Angle(value),
        );
        let feature = reader.feature.id.clone();
        reader.out.extrudes.draft_sense.push(feature);
    }
    let reversed = spec.is_some_and(|spec| spec.reversed)
        && matches!(op, Some(BooleanOp::Join))
        && !matches!(termination, Some(Termination::BlindTwoDirections { .. }));
    let direction = reader.direction(reversed);
    let origin = match spec.and_then(|spec| spec.start) {
        Some(StartCondition::Unresolved) => {
            reader.unread("where an extrude starts");
            None
        }
        Some(StartCondition::ProfilePlane) | None => Some(ExtrudeOrigin::ProfilePlane),
    };
    let profile = context
        .read
        .profile(record)
        .and_then(|profile| reader.sketch_of(profile))
        .and_then(|sketch| reader.profile(&sketch, solid, |out| &mut out.extrudes.profiles));
    FeatureOperation::Extrude(Box::new(Extrude {
        profile: profile.unwrap_or_else(|| reader.unread_picks("the profile of an extrude")),
        loops: None,
        direction,
        origin,
        span: Some(span),
        draft: None,
        fit: None,
        outside: None,
        sheet_cut: None,
        output: SolidOutput {
            body: reader.form(sheet),
            boolean: reader.boolean(op, false),
        },
        native_options,
        source_settings: NativeOptions::new(),
    }))
}

/// The names of the dimension of the first depth, and of the second.
const DEPTHS: [[&str; 2]; 2] = [["Depth", "D1"], ["Depth2", "D2"]];

impl Reader<'_> {
    /// The direction of an extrude whose record states that it is
    /// `reversed`, as its solid settles it.
    fn direction(&mut self, reversed: bool) -> Option<ExtrudeDirection> {
        let travel = self.context.read.objects.witnessed.travel;
        let contradicted = travel.contradicted.contains(&self.feature.id);
        if contradicted && !reversed {
            self.unread("the direction of an extrude that its solid contradicts");
            return None;
        }
        let confirmed = travel.confirmed.contains(&self.feature.id);
        Some(ExtrudeDirection::ProfileNormal {
            reversed: ((reversed && !contradicted) || confirmed)
                .then_some(Dimension::Literal(true)),
        })
    }

    /// The span that `termination` states, which ends the extrude where its
    /// depth ends it if there is no termination.
    fn span(
        &mut self,
        termination: Option<&Termination>,
        native_options: &mut NativeOptions,
    ) -> Span<Length> {
        let end = match termination {
            Some(Termination::Symmetric) => {
                let amount = self.depth(0).or_else(|| self.sole_depth());
                if amount.is_none() {
                    self.unread("the depth of an extrude");
                }
                return Span::Symmetric {
                    amount,
                    measure: Some(SymmetricMeasure::Total),
                };
            }
            Some(Termination::ThroughAllBoth) => {
                return Span::Between {
                    start: Box::new(Limit::ThroughAll),
                    end: Box::new(Limit::ThroughAll),
                }
            }
            Some(Termination::BlindTwoDirections { depth_m, second }) => {
                let parameters = &self.record.parameters;
                let second_only = DEPTHS[1].iter().any(|name| parameters.contains_key(*name));
                let end = self
                    .depth(0)
                    .or_else(|| self.lane_depth(0, *depth_m))
                    .or_else(|| (!second_only).then(|| self.sole_depth()).flatten());
                let start = match second {
                    SecondDirection::Blind { depth_m } => self
                        .depth(1)
                        .or_else(|| self.lane_depth(1, *depth_m))
                        .map(Limit::Amount),
                    SecondDirection::ThroughAll => Some(Limit::ThroughAll),
                    SecondDirection::Unresolved => None,
                };
                return Span::Between {
                    start: Box::new(self.limit(start)),
                    end: Box::new(self.limit(end.map(Limit::Amount))),
                };
            }
            Some(Termination::Blind { depth_m }) => self
                .depth(0)
                .or_else(|| self.sole_depth())
                .or_else(|| self.lane_depth(0, *depth_m))
                .map(Limit::Amount),
            Some(Termination::ThroughAll) => Some(Limit::ThroughAll),
            Some(Termination::ThroughNext) => {
                self.out.extrudes.through_next.push(self.feature.id.clone());
                Some(Limit::Native(cadmpeg_core::nonblank_literal!(
                    "sldprt:ThroughNext"
                )))
            }
            Some(Termination::ToVertex { reference }) => vertex(reference),
            Some(Termination::Face {
                condition,
                reference,
                selection,
                ..
            }) => {
                if *condition == FaceCondition::OffsetFromFace {
                    match self.depth(0).or_else(|| self.sole_depth()) {
                        Some(offset) => {
                            native_options.insert(
                                cadmpeg_ir::codec_name!("sldprt:face_offset"),
                                NativeOption::Length(offset),
                            );
                            self.out.extrudes.offset_sense.push(self.feature.id.clone());
                            self.unread("the sense of an extrude's offset from its face");
                        }
                        None => self.unread("the offset of an extrude from its face"),
                    }
                }
                Some(Limit::ToGeometry {
                    target: self.face(selection.as_deref(), reference.as_str()),
                    offset: None,
                    extend: None,
                    far: None,
                })
            }
            None => self.unstated_depth(),
        };
        Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: Box::new(self.limit(end)),
        }
    }

    fn limit(&mut self, limit: Option<Limit<Length>>) -> Limit<Length> {
        limit.unwrap_or_else(|| {
            self.unread("where an extrude ends");
            Limit::Unread
        })
    }

    /// The depth of an extrude whose lanes state no termination.
    fn unstated_depth(&mut self) -> Option<Limit<Length>> {
        let record = self.record;
        let named = DEPTHS[0]
            .iter()
            .any(|name| record.parameters.contains_key(*name));
        let blind = named
            || is_legacy_history_extrusion(record)
            || (record.input_class.as_deref() == Some("moExtrusion_c")
                && source_depth(record).is_some());
        if !blind {
            return None;
        }
        let depth = self.depth(0).or_else(|| self.sole_depth());
        depth.map(Limit::Amount)
    }

    /// The depth that a dimension of `DEPTHS[side]` holds.
    fn depth(&mut self, side: usize) -> Option<Dimension<Length>> {
        DEPTHS[side]
            .iter()
            .find_map(|name| self.named_size(name, Quantity::LENGTH, length))
    }

    /// The depth that the one dimension of the record holds.
    fn sole_depth(&mut self) -> Option<Dimension<Length>> {
        let (name, value) = sole_length_parameter(&self.record.parameters)?;
        let depth = self.dimension(name.as_str(), Quantity::LENGTH, Length::from(value));
        if let Dimension::Parameter(parameter) = &depth {
            let assumed = (self.feature.id.clone(), parameter.clone());
            self.out.extrudes.assumed.push(assumed);
        }
        Some(depth)
    }

    /// The depth that the lanes hold as `depth_m` metres.
    fn lane_depth(&mut self, side: usize, depth_m: Option<f64>) -> Option<Dimension<Length>> {
        let depth = PositiveLength::new(depth_m? * 1000.0)?;
        Some(self.dimension(DEPTHS[side][1], Quantity::LENGTH, Length::from(depth)))
    }

    /// The face that the surface selection `selection` holds, whose reference
    /// in the lanes is `reference`.
    fn face(&mut self, selection: Option<&str>, reference: Option<&str>) -> SetSelection {
        let read = self.context.read;
        let stored = selection.and_then(|selection| read.face(selection));
        let faces = stored.and_then(|face| self.faces(std::iter::once(&face)));
        faces.unwrap_or_else(|| {
            let mut unread = self.unread_picks("the face an extrude ends at");
            unread.native = reference.and_then(|text| vec![text.to_owned()].try_into().ok());
            unread
        })
    }
}

/// The vertex whose reference in the lanes is `reference`.
fn vertex(reference: &str) -> Option<Limit<Length>> {
    let vertex = Selection {
        at: Anchor::Input,
        picks: named(std::iter::once(text(reference, None)))?,
        native: None,
    };
    Some(Limit::ToPoint(coincident(vertex)))
}

fn length(text: &str) -> Option<Length> {
    parse_positive_dimension_length_mm(text).map(Length::from)
}
