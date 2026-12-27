// SPDX-License-Identifier: Apache-2.0
//! Attached contour flanges (§15.8). Lengths are metres in the record.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendSpec, FlangeWidth, RadiusSide, Relief, ReliefShape, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::{
    NativeOption, NativeOptions, SymmetricMeasure, Thickness, WallSide,
};
use cadmpeg_ir::design::selection::{Anchor, Members, OrderedSelection, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{FiniteReal, NonNegativeLength, PositiveLength};

use super::contour_controls::Reader;
use super::{option_key, positive, VariableObjects};
use crate::extents::ScalarSlot::Measure;
use crate::extents::{named_of_class, optional_slot, profile_selection, slot, FeatureSlots};
use crate::feature_list::{feature_id, project_part_functions, Kind, Listed};
use crate::layout::attached_contour_slots as slots;
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{edge_line, sheet_edges, PROXY_CLASS};
use crate::psm::{Cluster, TypeTable};

const FUNCTION: &str = "JMContourFlangeFunction";
const EPS_ATTACHMENT: f64 = 1e-6;
const EPS_PARALLEL: f64 = 1e-9;

fn relief_dimension(
    reader: &mut Reader<'_, '_>,
    after: usize,
    name: &str,
    variable: Option<u32>,
) -> Option<Dimension<PositiveLength>> {
    let value = reader.double(after, name);
    let metres = reader.take(value)?;
    if reader.follows(after, variable) {
        return None;
    }
    if variable.is_some() {
        if let Some(key) = option_key(&format!("{name}_overrides_rule")) {
            reader
                .options
                .insert(key, NativeOption::Bool(Dimension::Literal(true)));
        }
    }
    if metres == 0.0 {
        reader.keep_length(name, metres);
        reader.native.push(SolidEdgeLossCode::SheetMetalContourFlangeUnread.note(format!(
            "the contour flange {name} is zero; it stays a native option because Relief requires a positive length"
        )));
        return None;
    }
    let dimension = positive(metres);
    if dimension.is_none() {
        reader
            .unread
            .push(format!("the {name} {metres} is not positive"));
    }
    dimension
}

fn relief(
    reader: &mut Reader<'_, '_>,
    variables: &VariableObjects,
    has_rule: bool,
) -> Option<Relief> {
    let shape = match reader.code(slots::RELIEF_TYPE, "relief_type") {
        Some(53) => return None,
        Some(51) => NonBlankString::new("square".to_owned()).map(ReliefShape::Native),
        Some(52) => Some(ReliefShape::Obround),
        Some(code) => {
            reader.unread.push(format!("unknown relief type {code}"));
            None
        }
        None => None,
    };
    Some(Relief {
        shape,
        width: relief_dimension(
            reader,
            slots::RELIEF_WIDTH,
            "relief_width",
            variables[super::RELIEF_WIDTH].filter(|_| has_rule),
        ),
        depth: relief_dimension(
            reader,
            slots::RELIEF_LENGTH,
            "relief_length",
            variables[super::RELIEF_LENGTH].filter(|_| has_rule),
        ),
        ..Relief::new()
    })
}

fn edges(reader: &mut Reader<'_, '_>, profile: u32) -> Result<(OrderedSelection, bool), String> {
    let id = slot(reader.object, reader.end, slots::EDGE)?;
    let proxy = named_of_class(reader.cluster, reader.types, id, "first edge", PROXY_CLASS)?;
    let (selection, complete) = sheet_edges::<cadmpeg_ir::design::selection::Ordered>(&proxy)?;
    if !complete {
        reader
            .unread
            .push("a first-edge record does not read".to_owned());
    }
    let frame = crate::sketches::profile_frame(reader.cluster, reader.types, profile)
        .ok_or("the contour profile has no frame")?;
    let origin = crate::extents::model_point(&frame, 0.0, 0.0);
    let normal = *frame.z_axis.as_raw();
    let run = edge_line(proxy.bytes).is_some_and(|line| {
        let parallel = (line.direction.dot(normal).abs() - 1.0).abs() <= EPS_PARALLEL;
        parallel
            && [line.start, line.end()]
                .iter()
                .any(|point| (*point - origin).dot(normal).abs() <= EPS_ATTACHMENT)
    });
    let mut picks = match selection.picks {
        Picks::Named(members) => members.into_vec(),
        _ => return Err("the first edge is unread".into()),
    };
    match optional_slot(reader.object, reader.end, slots::MORE_EDGES) {
        Ok(Some(id)) => {
            let further = named_of_class(
                reader.cluster,
                reader.types,
                id,
                "further edges",
                PROXY_CLASS,
            )
            .and_then(|proxy| sheet_edges::<cadmpeg_ir::design::selection::Ordered>(&proxy));
            match further {
                Ok((
                    Selection {
                        picks: Picks::Named(members),
                        ..
                    },
                    complete,
                )) => {
                    picks.extend(members.into_vec());
                    if !complete {
                        reader
                            .unread
                            .push("a further-edge record does not read".into());
                    }
                }
                Ok(_) => reader.unread.push("the further edges are unread".into()),
                Err(reason) => reader.unread.push(reason),
            }
        }
        Ok(None) => {}
        Err(reason) => reader.unread.push(reason),
    }
    Ok((
        Selection::new(
            Anchor::Input,
            Picks::Named(Members::new(picks).map_err(|_| "the edge list is empty")?),
        ),
        run,
    ))
}

fn flange(
    reader: &mut Reader<'_, '_>,
    variables: &VariableObjects,
    alone: bool,
    ir: &CadIr,
) -> Result<(SheetMetal, Vec<&'static str>), String> {
    let profile = slot(reader.object, reader.end, slots::PROFILE)?;
    let sketch = crate::sketches::stated_sketch(
        ir,
        &feature_id(reader.object.id),
        profile,
        "contour flange",
    )?;
    let profile_ref = profile_selection(&sketch)?;
    let edge = slot(reader.object, reader.end, slots::EDGE)?;
    let kind = reader.code(slots::KIND, "extent_kind");
    let projection = reader.code(slots::PROJECTION_SIDE, "projection_side");
    let mut assumptions = Vec::new();
    let (edges, width, extent) = if edge != 0 {
        let (edges, run) = edges(reader, profile)?;
        let width = if kind == Some(14) && run {
            assumptions.push(
                "extent kind 14 is read as the full edge length where the edge is normal to the profile and ends on its plane",
            );
            Some(FlangeWidth::Full)
        } else {
            reader
                .unread
                .push("the attached extent does not establish a full edge width".into());
            None
        };
        if !projection.is_some_and(|side| [1, 2, 3].contains(&side)) {
            reader
                .unread
                .push("the projection side is not 1, 2 or 3".into());
        }
        (Some(edges), width, None)
    } else {
        if kind != Some(13) {
            return Err("a contour flange without an edge requires finite extent kind 13".into());
        }
        let metres = FeatureSlots::new(reader.cluster, reader.types, reader.object, reader.end)
            .scalar(slots::DISTANCE, "extent distance", Measure)?;
        let amount = super::millimetres(metres)
            .filter(|_| metres > 0.0)
            .ok_or("the extent distance is not positive")?;
        let extent = match projection {
            Some(1) => Span::one_side(Limit::Amount(Dimension::Literal(amount))).turned(),
            Some(2) => Span::one_side(Limit::Amount(Dimension::Literal(amount))),
            Some(3) => Span::symmetric(Dimension::Literal(amount), SymmetricMeasure::Total),
            _ => return Err("the projection side is not 1, 2 or 3".into()),
        };
        reader.keep_length("extent_distance", metres);
        assumptions.push("the finite extent uses the projection sides of a base contour flange");
        (None, None, Some(extent))
    };
    let thickness_value = reader.double(slots::THICKNESS, "thickness");
    let thickness_value = reader.take(thickness_value).and_then(|value| {
        let thickness = positive(value);
        if thickness.is_none() {
            reader
                .unread
                .push("the sheet thickness is not positive".into());
        }
        thickness
    });
    let side = match reader.code(slots::THICKNESS_SIDE, "thickness_side") {
        Some(1) => Some(WallSide::Left),
        Some(2) => Some(WallSide::Right),
        Some(code) => {
            reader.unread.push(format!("unknown thickness side {code}"));
            None
        }
        None => None,
    };
    if side.is_some() {
        assumptions.push(
            "the thickness side is read relative to the first profile curve, with side 1 on its left",
        );
    }
    let value = reader.double(slots::RADIUS, "inside bend radius");
    let radius = reader.take(value).and_then(|value| {
        let radius = NonNegativeLength::new(value * crate::units::MM_PER_M)
            .filter(|_| value > 0.0)
            .map(Dimension::Literal);
        if radius.is_none() {
            reader
                .unread
                .push("the inside bend radius is not positive".into());
        }
        radius
    });
    let has_rule = !ir.design.sheet_metal_rules.is_empty();
    let follows_method = reader.method(true, variables, has_rule);
    let value = reader.double(slots::NEUTRAL_FACTOR, "neutral factor");
    if let Some(value) = reader.take(value).and_then(FiniteReal::new) {
        if let Some(key) = option_key("neutral_factor") {
            reader
                .options
                .insert(key, NativeOption::Real(Dimension::Literal(value)));
        }
    }
    let relief = relief(reader, variables, has_rule);
    match reader.code(slots::CORNER_RELIEF, "corner_relief") {
        Some(56) => {}
        Some(54 | 55 | 142) => {
            let one_edge = edges.as_ref().is_none_or(|selection| {
                matches!(&selection.picks, Picks::Named(members) if members.as_slice().len() == 1)
            });
            if !(alone && one_edge) {
                assumptions.push(
                    "the corner relief kind stays native; whether the flange meets another flange is not established",
                );
            }
        }
        Some(code) => reader
            .unread
            .push(format!("unknown corner relief kind {code}")),
        None => {}
    }
    reader.miter(true);
    match optional_slot(reader.object, reader.end, slots::CORNER_TREATMENT) {
        Ok(Some(_)) => match reader.code(slots::CORNER_TREATMENT, "corner_treatment") {
            Some(175) => {}
            Some(176 | 177) => {
                let gap = reader.double(slots::CORNER_GAP, "corner gap");
                if let Some(gap) = reader.take(gap) {
                    reader.keep_length("corner_gap", gap);
                }
                reader.unread.push(
                    "the corner treatment stays native; CADIR has no treatment field on a contour flange".into(),
                );
            }
            Some(code) => reader
                .unread
                .push(format!("unknown corner treatment {code}")),
            None => {}
        },
        Ok(None) => assumptions.push("the missing corner-treatment object is read as no treatment"),
        Err(reason) => reader.unread.push(reason),
    }
    let rule = ir.design.sheet_metal_rules.first().filter(|_| {
        follows_method
            || reader.follows(slots::RELIEF_WIDTH, variables[super::RELIEF_WIDTH])
            || reader.follows(slots::RELIEF_LENGTH, variables[super::RELIEF_LENGTH])
    });
    Ok((
        SheetMetal::new(SheetMetalKind::ContourFlange {
            profile: profile_ref,
            edges,
            width,
            extent,
            thickness: Some(Thickness::OneSide {
                value: thickness_value,
                side,
            }),
            bend: BendSpec {
                radius,
                radius_side: Some(RadiusSide::Inside),
                relief,
                ..BendSpec::new()
            },
            vertex_bends: Vec::new(),
            rule: rule.map(|rule| rule.id.clone()),
        }),
        assumptions,
    ))
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    variables: &VariableObjects,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let alone = listed
        .iter()
        .filter(|entry| {
            matches!(&entry.kind, Kind::Function(Some(name)) if matches!(name.as_str(),
            FUNCTION | "JMMultiFlangeFunction" | "JMFlangeFunction"
            | "JMBaseContourFlangeFunction" | "JMHemAssocFunction" | "JMInsertBendFunction"))
        })
        .count()
        == 1;
    project_part_functions(
        cluster,
        types,
        listed,
        |name| name == FUNCTION,
        ir,
        losses,
        |feature, _, object, end, ir, losses| {
            let entry = object.id;
            let mut reader = Reader {
                cluster,
                types,
                object,
                end,
                options: NativeOptions::new(),
                unread: Vec::new(),
                native: Vec::new(),
            };
            let operation = match flange(&mut reader, variables, alone, ir) {
                Ok((mut sheet, assumed)) => {
                    sheet.native_options = reader.options;
                    for reason in assumed {
                        losses.push(
                            SolidEdgeLossCode::SheetMetalContourFlangeAttachmentAssumed
                                .note(reason),
                        );
                    }
                    FeatureOperation::SheetMetal(Box::new(sheet))
                }
                Err(reason) => {
                    reader.unread.push(reason);
                    let mut operation = feature.definition.operation.clone();
                    if let FeatureOperation::Unresolved { native_options, .. } = &mut operation {
                        native_options.extend(reader.options);
                    }
                    operation
                }
            };
            let incomplete = !reader.unread.is_empty();
            for reason in reader.unread {
                losses.push(
                    SolidEdgeLossCode::SheetMetalContourFlangeUnread
                        .note(format!("contour flange object {entry:#x}: {reason}")),
                );
            }
            losses.extend(reader.native);
            Ok((operation, incomplete))
        },
    );
}

#[cfg(test)]
mod tests;
