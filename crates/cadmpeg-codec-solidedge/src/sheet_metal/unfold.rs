// SPDX-License-Identifier: Apache-2.0
//! Unfold and refold (`docs/formats/solidedge.md` §15.6): a
//! `JMUnfoldFunction` feature states an unfold and a `JMRefoldFunction`
//! feature a refold. The bends and the fixed face are `CLSID_JMTopologyProxy`
//! face selections whose roles §15.6 states by function name. A selection that
//! does not read in full adds `sheet-metal.bend-operand-unread`.
//!
//! The bends proxy of an unfold states the width, the two layer radii, the
//! angle and the number of the bend it selects; they are native options of the
//! unfold. Stored lengths
//! are metres; the design states millimetres.

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::sheet_metal::{BendSet, SheetMetal, SheetMetalKind};
use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
use cadmpeg_ir::design::selection::{Picks, SetSelection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::Angle;

use self::bends::bend_faces;
use super::{millimetres, option_key};
use crate::extents::{named_of_class, slot};
use crate::feature_list::{project_part_functions, Listed};
use crate::layout::{refold_slots, unfold_slots};
use crate::loss::SolidEdgeLossCode;
use crate::proxy::{face_selection, PROXY_CLASS};
use crate::psm::{Cluster, Object, TypeTable};

const UNFOLD_FUNCTION: &str = "JMUnfoldFunction";
const REFOLD_FUNCTION: &str = "JMRefoldFunction";

fn bend_options(proxy: &Object<'_>) -> NativeOptions {
    let mut options = NativeOptions::new();
    let Some(faces) = bend_faces(proxy.bytes) else {
        return options;
    };
    for (name, metres) in [
        ("bend_width", faces.width),
        ("bend_inside_radius", faces.inside_radius),
        ("bend_outside_radius", faces.outside_radius),
    ] {
        if let (Some(key), Some(length)) = (option_key(name), millimetres(metres)) {
            options.insert(key, NativeOption::Length(Dimension::Literal(length)));
        }
    }
    if let (Some(key), Some(angle)) = (option_key("bend_angle"), Angle::new(faces.angle)) {
        options.insert(key, NativeOption::Angle(Dimension::Literal(angle)));
    }
    if let Some(key) = option_key("bend_number") {
        options.insert(
            key,
            NativeOption::Integer(Dimension::Literal(i64::from(faces.number))),
        );
    }
    options
}

pub(crate) fn project(
    cluster: &Cluster<'_>,
    types: &TypeTable,
    listed: &[Listed],
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    for (function, name) in [(UNFOLD_FUNCTION, "unfold"), (REFOLD_FUNCTION, "refold")] {
        project_part_functions(
            cluster,
            types,
            listed,
            |name| name == function,
            ir,
            losses,
            |_, _, object, end, _, losses| {
                let mut unread = Vec::new();
                let mut operand = |after: usize, what: &'static str| {
                    let read = slot(object, end, after)
                        .and_then(|id| named_of_class(cluster, types, id, what, PROXY_CLASS));
                    match read {
                        Ok(proxy) => {
                            let (faces, stated): (SetSelection, bool) = face_selection(&proxy);
                            if !stated {
                                unread.push(format!("the {what} selection is not read in full"));
                            }
                            (faces.picks != Picks::Unread).then_some((proxy, faces))
                        }
                        Err(reason) => {
                            unread.push(reason);
                            None
                        }
                    }
                };
                let (kind, native_options) = if function == UNFOLD_FUNCTION {
                    let fixed = operand(unfold_slots::FIXED, "stationary face");
                    let bends = operand(unfold_slots::BENDS, "bends");
                    (
                        SheetMetalKind::Unfold {
                            fixed: fixed.map(|(_, faces)| faces),
                            bends: bends
                                .as_ref()
                                .map(|(_, faces)| BendSet::Selected(faces.clone())),
                        },
                        bends.map_or_else(NativeOptions::new, |(proxy, _)| bend_options(&proxy)),
                    )
                } else {
                    let bends = operand(refold_slots::BENDS, "bends");
                    (
                        SheetMetalKind::Refold {
                            bends: bends.map(|(_, faces)| BendSet::Selected(faces)),
                        },
                        NativeOptions::new(),
                    )
                };
                if !unread.is_empty() {
                    losses.push(SolidEdgeLossCode::SheetMetalBendOperandUnread.note(format!(
                        "the {name} of feature object {:#x} does not state an operand: {}",
                        object.id,
                        unread.join("; ")
                    )));
                }
                Ok((
                    FeatureOperation::SheetMetal(Box::new(SheetMetal {
                        native_options,
                        ..SheetMetal::new(kind)
                    })),
                    !unread.is_empty(),
                ))
            },
        );
    }
}

mod bends;

#[cfg(test)]
mod tests;
