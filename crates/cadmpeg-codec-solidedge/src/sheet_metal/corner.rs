// SPDX-License-Identifier: Apache-2.0
//! Close corners (`docs/formats/solidedge.md` §15.7): a
//! `JMCloseCornerAssocFunction` feature closes the corner between two flanges.
//! It states a corner seam. The file names the one sheet edge at the corner and
//! not an edge of each wall, so the two edges of the seam are unread and the
//! stored edge is a native option. No `CadIr` seam form has the wall ends of a
//! close corner, so the seam form is native.
//!
//! The relief is typed where `CadIr` has its shape: no treatment, a round hole,
//! and a square hole whose offset centres it on the corner point. Each other
//! treatment is native. Every stored field is also a native option.
//! Stored lengths are metres; the design states millimetres.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{
    CornerRelief, CornerSeamForm, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Anchor, Picks, Selection, SetSelection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{Angle, FiniteReal, Length, PositiveLength};

use super::{code_of, millimetres, option_key};
use crate::extents::{slot, FeatureSlots};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::corner_slots;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{sheet_edges, PROXY_CLASS, UNREAD_EDGE_RECORD};
use crate::psm::{Cluster, Object, TypeTable};
use crate::slots::{
    named,
    ScalarSlot::{Double, Measure},
};

const FUNCTION: &str = "JMCloseCornerAssocFunction";

const CLOSURE_CLOSED: i64 = 103;
const CLOSURE_OVERLAPPED: i64 = 104;
const TREATMENT_NONE: i64 = 105;
const TREATMENT_INTERSECT: i64 = 106;
const TREATMENT_ROUND: i64 = 107;
const TREATMENT_U: i64 = 220;
const TREATMENT_V: i64 = 221;
const TREATMENT_SQUARE: i64 = 222;
const TREATMENT_MITER: i64 = 232;

/// Difference within which two stored lengths are equal, in millimetres.
const EPS_LENGTH: f64 = 1e-6;

struct Reader<'a, 'b> {
    cluster: &'a Cluster<'b>,
    types: &'a TypeTable,
    object: &'a Object<'b>,
    end: usize,
    options: NativeOptions,
    unread: Vec<String>,
}

impl Reader<'_, '_> {
    fn keep<T: Copy>(
        &mut self,
        name: &str,
        value: Result<T, String>,
        option: impl Fn(T) -> NativeOption,
    ) -> Option<T> {
        match value {
            Ok(value) => {
                if let Some(key) = option_key(name) {
                    self.options.insert(key, option(value));
                }
                Some(value)
            }
            Err(reason) => {
                self.unread
                    .push(format!("the {name} does not read: {reason}"));
                None
            }
        }
    }

    fn double(&self, after: usize, what: &str) -> Result<f64, String> {
        FeatureSlots::new(self.cluster, self.types, self.object, self.end)
            .scalar(after, what, Double)
    }

    fn code(&mut self, after: usize, name: &str, what: &str) -> Option<i64> {
        let code = self.double(after, what).and_then(|stored| {
            code_of(stored).ok_or_else(|| format!("the {what} {stored} is not an integer"))
        });
        self.keep(name, code, |code| {
            NativeOption::Integer(Dimension::Literal(code))
        })
    }

    fn length(&mut self, after: usize, name: &str, what: &str) -> Option<Length> {
        let length = FeatureSlots::new(self.cluster, self.types, self.object, self.end)
            .scalar(after, what, Measure)
            .and_then(|metres| {
                millimetres(metres)
                    .filter(|_| metres >= 0.0)
                    .ok_or_else(|| format!("the {what} {metres} is not a length"))
            });
        self.keep(name, length, |length| {
            NativeOption::Length(Dimension::Literal(length))
        })
    }

    fn overlap(&mut self) {
        let ratio = self
            .double(corner_slots::OVERLAP, "overlap ratio")
            .and_then(|stored| {
                FiniteReal::new(stored)
                    .ok_or_else(|| format!("the overlap ratio {stored} is not finite"))
            });
        self.keep("corner_overlap_ratio", ratio, |ratio| {
            NativeOption::Real(Dimension::Literal(ratio))
        });
    }

    fn angle(&mut self) -> bool {
        let angle = self
            .double(corner_slots::ANGLE, "cut angle")
            .and_then(|stored| {
                Angle::new(stored).ok_or_else(|| format!("the cut angle {stored} is not an angle"))
            });
        self.keep("corner_cut_angle", angle, |angle| {
            NativeOption::Angle(Dimension::Literal(angle))
        })
        .is_some()
    }

    fn edge(&mut self) {
        let edge = slot(self.object, self.end, corner_slots::EDGE)
            .and_then(|id| named(self.cluster, self.types, id, "corner edge"))
            .and_then(|(proxy, class)| {
                if class == PROXY_CLASS {
                    sheet_edges(&proxy)
                } else {
                    Err(format!("the corner edge object is of class {class}"))
                }
            });
        match edge {
            Ok((edge, complete)) => {
                if !complete {
                    self.unread.push(format!(
                        "the corner_edge is incomplete: {UNREAD_EDGE_RECORD}"
                    ));
                }
                if let Some(key) = option_key("corner_edge") {
                    self.options.insert(key, NativeOption::Selection(edge));
                }
            }
            Err(reason) => self
                .unread
                .push(format!("the corner_edge does not read: {reason}")),
        }
    }
}

fn native(name: &str) -> Option<NonBlankString> {
    NonBlankString::new(format!("solidedge:{name}"))
}

fn seam(closure: Option<i64>) -> Option<CornerSeamForm> {
    let name = match closure {
        Some(CLOSURE_CLOSED) => "corner-closed".to_owned(),
        Some(CLOSURE_OVERLAPPED) => "corner-overlapped".to_owned(),
        Some(code) => format!("corner-closure-{code}"),
        None => "corner-closure".to_owned(),
    };
    native(&name).map(CornerSeamForm::Native)
}

struct Treatment {
    code: Option<i64>,
    diameter: Option<Length>,
    side: Option<Length>,
    offset: Option<Length>,
}

impl Treatment {
    fn is_native(relief: Option<&CornerRelief>) -> bool {
        matches!(relief, Some(CornerRelief::Native(_)))
    }

    fn is_centred(&self) -> bool {
        self.side.zip(self.offset).is_some_and(|(side, offset)| {
            (offset.get() - side.get() * std::f64::consts::FRAC_1_SQRT_2).abs() <= EPS_LENGTH
        })
    }

    fn relief(&self) -> Option<CornerRelief> {
        let size = |length: Option<Length>| {
            length
                .and_then(|length| PositiveLength::new(length.get()))
                .map(Dimension::Literal)
        };
        let name = match self.code {
            Some(TREATMENT_NONE) => return Some(CornerRelief::Absent),
            Some(TREATMENT_ROUND) => {
                return Some(CornerRelief::Round {
                    diameter: size(self.diameter),
                });
            }
            Some(TREATMENT_SQUARE) if self.is_centred() => {
                return Some(CornerRelief::Square {
                    width: size(self.side),
                });
            }
            Some(TREATMENT_SQUARE) => "corner-relief-square".to_owned(),
            Some(TREATMENT_INTERSECT) => "corner-relief-intersect".to_owned(),
            Some(TREATMENT_U) => "corner-relief-u".to_owned(),
            Some(TREATMENT_V) => "corner-relief-v".to_owned(),
            Some(TREATMENT_MITER) => "corner-relief-miter".to_owned(),
            Some(code) => format!("corner-relief-{code}"),
            None => "corner-relief".to_owned(),
        };
        native(&name).map(CornerRelief::Native)
    }

    fn assumptions(&self, relief: Option<&CornerRelief>, angle: bool) -> Vec<&'static str> {
        let mut assumed = Vec::new();
        match relief {
            Some(CornerRelief::Absent) => {
                assumed.push("treatment 105 is read as no relief");
            }
            Some(CornerRelief::Round { .. }) => {
                assumed.push("the round relief is centred on the corner point");
            }
            Some(CornerRelief::Square { .. }) => {
                assumed.push("the offset centres the square relief on the corner point");
            }
            _ => {}
        }
        if self.diameter.is_some() && self.side.is_some() {
            assumed.push(
                "the length at offset 180 is read as the diameter and the length at offset 420 as \
                 the side of a square",
            );
        }
        if angle {
            assumed.push("the value at offset 392 is read as the cut angle");
        }
        assumed
    }
}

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
        |name| name == FUNCTION,
        ir,
        losses,
        |_, _, object, end, ir, losses| {
            let entry = object.id;
            let mut reader = Reader {
                cluster,
                types,
                object,
                end,
                options: NativeOptions::new(),
                unread: Vec::new(),
            };
            reader.edge();
            let closure = reader.code(corner_slots::CLOSURE, "corner_closure_code", "closure code");
            let treatment = Treatment {
                code: reader.code(corner_slots::RELIEF, "corner_relief_code", "treatment code"),
                diameter: reader.length(corner_slots::SIZE, "corner_relief_size", "relief size"),
                offset: reader.length(
                    corner_slots::OFFSET,
                    "corner_relief_offset",
                    "relief offset",
                ),
                side: reader.length(corner_slots::SIDE, "corner_square_side", "square side"),
            };
            reader.length(corner_slots::GAP, "corner_gap", "corner gap");
            reader.overlap();
            let angle = reader.angle();
            let relief = treatment.relief();
            let Reader {
                options, unread, ..
            } = reader;

            let seam = seam(closure).ok_or_else(|| {
                (
                    SolidEdgeLossCode::SheetMetalCornerFieldUnread,
                    format!("the close corner of feature object {entry:#x} has no seam form"),
                )
            })?;
            for reason in &unread {
                losses.push(SolidEdgeLossCode::SheetMetalCornerFieldUnread.note(format!(
                "the close corner of feature object {entry:#x} does not state a field: {reason}"
            )));
            }
            let form = if Treatment::is_native(relief.as_ref()) {
                "its seam form and its relief are native"
            } else {
                "its seam form is native"
            };
            losses.push(SolidEdgeLossCode::SheetMetalCornerFieldUnread.note(format!(
            "the close corner of feature object {entry:#x} names one sheet edge and not an edge \
             of each wall; the two edges of the seam are unread and {form}"
        )));
            let assumed = treatment.assumptions(relief.as_ref(), angle);
            if !assumed.is_empty() {
                losses.push(SolidEdgeLossCode::SheetMetalCornerAssumed.note(format!(
                    "assumptions for the close corner of feature object {entry:#x}: {}",
                    assumed.join("; ")
                )));
            }
            let wall_edge = || -> SetSelection { Selection::new(Anchor::Input, Picks::Unread) };
            let operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
                native_options: options,
                ..SheetMetal::new(SheetMetalKind::CornerSeam {
                    corners: vec![[wall_edge(), wall_edge()]],
                    seam,
                    relief,
                    rule: ir
                        .design
                        .sheet_metal_rules
                        .first()
                        .map(|rule| rule.id.clone()),
                })
            }));
            Ok((operation, true))
        },
    );
}

#[cfg(test)]
mod tests;
