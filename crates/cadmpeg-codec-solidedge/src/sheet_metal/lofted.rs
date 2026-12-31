// SPDX-License-Identifier: Apache-2.0
//! Lofted flanges (`docs/formats/solidedge.md` §15.8): a
//! `JMLoftedFlangeAssocFunc` feature states a thin-walled loft through its open
//! section profiles, with the sheet thickness on one side and the inside bend
//! radius at the corners.
//!
//! A feature with fewer than two stated sections, or without a readable
//! thickness, stays unresolved and adds `sheet-metal.lofted-flange-unread`.
//! Stored lengths are metres; the design states millimetres.
#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sketch::PlanarCurve;
use cadmpeg_ir::design::ops::swept::{Loft, LoftShape, Section};
use cadmpeg_ir::design::options::{
    BodyForm, CornerRound, NativeOption, NativeOptions, Thickness, ThinWall, WallSide,
};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, Length, PositiveLength};

use super::contour::side::thickness_side;
use super::{code_of, option_key};
use crate::extents::{output, positive_length, FeatureSlots};
use crate::feature_list::{feature_id, project_part_functions, Listed};
use crate::layout::lofted_flange_slots as slots;
use crate::loss::SolidEdgeLossCode;
use crate::psm::{Cluster, Object, TypeTable};
use crate::sketches::{
    loft_section_words, profile_side_curves, LOFTED_FLANGE_FUNCTION, LOFT_SECTION_STRIDE,
};
use crate::slots::{is, ScalarSlot::Double};
use crate::units::MM_PER_M;

/// The fewest sections a lofted flange has.
const MIN_SECTIONS: usize = 2;

type RequiredLoft = (Vec<Section>, Dimension<PositiveLength>, Vec<String>);
/// The thickness side values: the left and the right of the profile walk.
const LEFT_OF_WALK: f64 = 1.0;
const RIGHT_OF_WALK: f64 = 2.0;

/// A lofted flange feature.
struct Flange<'c, 'a> {
    cluster: &'c Cluster<'a>,
    types: &'c TypeTable,
    object: &'c Object<'a>,
    /// The end of the function name.
    end: usize,
    /// The section profile identifiers, in loft order.
    profiles: Vec<u32>,
}

impl Flange<'_, '_> {
    /// The value of the slot `base` bytes after the section list start.
    fn value(&self, base: usize, what: &str) -> Result<f64, String> {
        let after = self
            .profiles
            .len()
            .checked_mul(LOFT_SECTION_STRIDE)
            .and_then(|span| span.checked_add(base))
            .ok_or_else(|| format!("the {what} offset overflows"))?;
        FeatureSlots::new(self.cluster, self.types, self.object, self.end)
            .scalar(after, what, Double)
    }

    /// The side of the first sketch curve of each section on which the wall
    /// lies, for a wall on the `left` of the walk. `Err` where a section is
    /// not one open chain of lines and arcs.
    fn wall_sides(&self, ir: &CadIr, left: bool) -> Result<Vec<WallSide>, String> {
        self.profiles
            .iter()
            .map(|&profile| {
                thickness_side(ir, self.cluster, self.types, profile, left).map(|(side, _)| side)
            })
            .collect()
    }

    /// The wall side that each section states, relative to the first curve of
    /// its sketch. The sections must agree.
    fn side(&self, ir: &CadIr) -> Result<WallSide, String> {
        let stored = self.value(slots::THICKNESS_SIDE, "thickness side")?;
        let left = if is(stored, LEFT_OF_WALK) {
            true
        } else if is(stored, RIGHT_OF_WALK) {
            false
        } else {
            return Err(format!("the thickness side {stored} is not stated"));
        };
        let mut sides = self.wall_sides(ir, left)?;
        let first = sides
            .pop()
            .ok_or_else(|| "the feature has no section".to_owned())?;
        if sides.iter().any(|side| *side != first) {
            return Err(
                "the first curves of the section sketches run in opposite directions along the \
                 walk"
                    .to_owned(),
            );
        }
        Ok(first)
    }

    /// The inside bend radius.
    fn radius(&self) -> Result<PositiveLength, String> {
        let metres = self.value(slots::RADIUS, "bend radius")?;
        PositiveLength::new(metres * MM_PER_M)
            .ok_or_else(|| format!("the bend radius {metres} is not positive"))
    }

    /// Whether each section is one open chain of lines.
    fn open_line_chains(&self, ir: &CadIr) -> bool {
        self.wall_sides(ir, true).is_ok()
            && self.profiles.iter().all(|&profile| {
                profile_side_curves(self.cluster, self.types, profile).is_ok_and(|stored| {
                    !stored.unread
                        && stored
                            .curves
                            .iter()
                            .all(|(_, curve)| matches!(curve, PlanarCurve::Line { .. }))
                })
            })
    }

    /// The sections and the thickness, without which the feature has no
    /// operation.
    fn required(&self, ir: &CadIr) -> Result<RequiredLoft, String> {
        if self.profiles.len() < MIN_SECTIONS {
            return Err(format!(
                "the feature names {} section profile(s)",
                self.profiles.len()
            ));
        }
        let owner = feature_id(self.object.id);
        let mut sections = Vec::new();
        let mut section_notes = Vec::new();
        let mut readable = 0_usize;
        for &profile in &self.profiles {
            let selection = match crate::sketches::profiles_selection(
                ir,
                self.cluster,
                self.types,
                &owner,
                &[profile],
                false,
                "section",
            ) {
                Ok(selection) => {
                    readable = readable
                        .checked_add(1)
                        .ok_or_else(|| "the section count overflowed".to_owned())?;
                    selection
                }
                Err(reason) => {
                    section_notes.push(format!("a section does not read: {reason}"));
                    cadmpeg_ir::design::selection::Selection::new(
                        cadmpeg_ir::design::selection::Anchor::Input,
                        cadmpeg_ir::design::selection::Picks::Unread,
                    )
                }
            };
            sections.push(Section::of(selection));
        }
        if readable == 0 {
            return Err("the feature stores no readable section profile".to_owned());
        }
        let metres = self.value(slots::THICKNESS, "thickness")?;
        let thickness = positive_length(metres, "thickness")?;
        Ok((sections, thickness, section_notes))
    }

    /// The operation of the flange. A field that does not read adds its reason
    /// to `unread`.
    fn operation(&self, ir: &CadIr, unread: &mut Vec<String>) -> Result<Loft, String> {
        let (sections, thickness, section_notes) = self.required(ir)?;
        unread.extend(section_notes);
        let mut native_options = NativeOptions::new();
        let mut keep = |name: &str, option: NativeOption| {
            if let Some(key) = option_key(name) {
                native_options.insert(key, option);
            }
        };
        let side = self
            .side(ir)
            .map_err(|reason| unread.push(format!("the thickness side: {reason}")))
            .ok();
        let corner_round = match self.radius() {
            Ok(radius) if self.open_line_chains(ir) => {
                Some(CornerRound::Round(Dimension::Literal(radius)))
            }
            Ok(radius) => {
                if let Some(radius) = Length::new(radius.get()) {
                    keep(
                        "inside_bend_radius",
                        NativeOption::Length(Dimension::Literal(radius)),
                    );
                }
                unread.push(
                    "a section is not one open chain of lines, so the bend radius stays a \
                     native option"
                        .to_owned(),
                );
                None
            }
            Err(reason) => {
                unread.push(reason);
                None
            }
        };
        match self
            .value(slots::NEUTRAL_FACTOR, "neutral factor")
            .and_then(|stored| {
                FiniteReal::new(stored).ok_or_else(|| "the neutral factor is not finite".to_owned())
            }) {
            Ok(factor) => keep(
                "neutral_factor",
                NativeOption::Real(Dimension::Literal(factor)),
            ),
            Err(reason) => unread.push(reason),
        }
        match self
            .value(slots::OPTION_CODE, "option code")
            .and_then(|stored| {
                code_of(stored)
                    .ok_or_else(|| format!("the option code {stored} is not a whole number"))
            }) {
            Ok(stored) => keep(
                "lofted_flange_option_code",
                NativeOption::Integer(Dimension::Literal(stored)),
            ),
            Err(reason) => unread.push(reason),
        }
        let mut output = output(false);
        let mut wall = ThinWall::new(Thickness::OneSide {
            value: Some(thickness),
            side,
        });
        wall.corner_round = corner_round;
        output.body = Some(BodyForm::Thin(wall));
        Ok(Loft {
            sections,
            native_options,
            ..Loft::new(LoftShape::new(), output)
        })
    }
}

/// State each lofted flange whose sections are stated sketches.
pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    project_part_functions(
        cluster,
        types,
        listed,
        |function| function == LOFTED_FLANGE_FUNCTION,
        ir,
        losses,
        |_, _, object, end, ir, losses| {
            let entry = object.id;
            let profiles = loft_section_words(cluster, types, object, end)
                .into_iter()
                .collect::<Result<Vec<_>, _>>()
                .map_err(|()| {
                    (
                        SolidEdgeLossCode::SheetMetalLoftedFlangeUnread,
                        format!("lofted flange {entry:#x}: the section list does not read"),
                    )
                })?;
            let flange = Flange {
                cluster,
                types,
                object,
                end,
                profiles,
            };
            let mut unread = Vec::new();
            let loft = flange.operation(ir, &mut unread).map_err(|reason| {
                (
                    SolidEdgeLossCode::SheetMetalLoftedFlangeUnread,
                    format!("lofted flange {entry:#x}: {reason}"),
                )
            })?;
            losses.push(SolidEdgeLossCode::SheetMetalLoftedFlangeAssumed.note(format!(
                "lofted flange {entry:#x}: the ordered slots are assumed to give thickness, side, inside bend radius, neutral factor and option code; side 1 is the left of the open section walk"
            )));
            losses.push(
                SolidEdgeLossCode::SheetMetalLoftedFlangeNotTransferred.note(format!(
                "lofted flange {entry:#x}: the neutral factor and option code stay native options"
            )),
            );
            let incomplete = !unread.is_empty();
            for reason in unread {
                losses.push(
                    SolidEdgeLossCode::SheetMetalLoftedFlangeUnread
                        .note(format!("lofted flange {entry:#x}: {reason}")),
                );
            }
            Ok((FeatureOperation::Loft(Box::new(loft)), incomplete))
        },
    );
}
