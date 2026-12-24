// SPDX-License-Identifier: Apache-2.0
//! Convert to Sheet Metal (`moSolidToSheetMetal_c`), typed as a `Convert`
//! from `Faces` (§6.6).
//!
//! The thickness and the default radius are the stored lengths, the radius
//! bound to the feature's `D1`; the fixed face is the stored face reference;
//! the body is the solid that owns the fixed face. Each stored bend takes the
//! default radius; its edge is not read, because the stored bend lines do not
//! share the body's frame (CADIR v11 part 11, item 56). The side, the relief
//! and the rips are not read, so the feature states that it holds operands
//! the document does not state. A conversion with a bend of its own radius
//! stays native.

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::{Feature, FeatureOperation};
use cadmpeg_ir::design::ids::{FeatureId, ParameterId};
use cadmpeg_ir::design::names::{NameKind, NativeName, NativeNameValue};
use cadmpeg_ir::design::ops::sheet_metal::{
    BendSpec, Convert, ConvertBend, ConvertFrom, RadiusSide, SheetMetal, SheetMetalKind,
};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{
    Anchor, Members, NativeOwner, PickTarget, Picked, Picks, RuleTerm, SelectionRule, SetSelection,
};
use cadmpeg_ir::design::units::Quantity;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::scalar::{NonNegativeLength, PositiveLength};

use super::names::native;
use super::sketch::pick;
use super::swept::Context;
use crate::loss::{SldprtLossCode, NAMED_INSTANCES_PER_NOTE};
use crate::resolved_features::conversions::{BendRadius, Conversion, Stated};

/// The millimetres in a metre.
const MM_PER_M: f64 = 1000.0;

/// What typing the conversions states.
#[derive(Default)]
pub(super) struct Converted {
    /// The quantity of each parameter a conversion binds.
    pub(super) bound: Vec<(ParameterId, Quantity)>,
    /// The conversions left native, with the reason.
    pub(super) unprojected: Vec<(FeatureId, &'static str)>,
    /// The typed conversions, whose side, relief and rips are not read.
    pub(super) unstated: Vec<FeatureId>,
}

/// Type each native conversion of `features` whose parameters, fixed face and
/// bends the object stream states.
pub(super) fn project(
    features: &mut [Feature],
    context: &Context<'_>,
    conversions: &[Conversion],
) -> Converted {
    let mut out = Converted::default();
    for conversion in conversions {
        let Some(feature) = features.iter_mut().find(|feature| {
            feature
                .native_ref
                .as_ref()
                .map(cadmpeg_ir::ids::Identity::as_str)
                == Some(conversion.feature.as_str())
        }) else {
            continue;
        };
        if !matches!(
            feature.definition.operation,
            FeatureOperation::Native { .. }
        ) {
            continue;
        }
        let built = conversion
            .stated
            .as_ref()
            .ok_or("its parameters, fixed face or bends are not read")
            .and_then(|stated| build(&feature.id, stated, context));
        match built {
            Ok((convert, radius)) => {
                if let Some(radius) = radius {
                    out.bound.push((radius, Quantity::LENGTH));
                }
                feature.definition.operation = FeatureOperation::SheetMetal(Box::new(SheetMetal {
                    kind: SheetMetalKind::Convert(convert),
                    allowance: None,
                    native_options: NativeOptions::new(),
                    source_settings: NativeOptions::new(),
                }));
                feature.unstated = Some(cadmpeg_ir::topology::Unstated::Members);
                out.unstated.push(feature.id.clone());
            }
            Err(reason) => out.unprojected.push((feature.id.clone(), reason)),
        }
    }
    out
}

/// The conversion `stated` describes, with the parameter its default radius
/// binds.
fn build(
    feature: &FeatureId,
    stated: &Stated,
    context: &Context<'_>,
) -> Result<(Convert, Option<ParameterId>), &'static str> {
    if stated
        .bends
        .iter()
        .any(|bend| matches!(bend, BendRadius::Own(_)))
    {
        return Err("a bend states its own radius");
    }
    let fixed = fixed(feature, stated, context).ok_or("the fixed face has no pick")?;
    let body = SetSelection {
        at: Anchor::Input,
        picks: Picks::Rule {
            terms: vec![RuleTerm {
                rule: SelectionRule::Of {
                    kind: NameKind::Body,
                },
                seeds: Members::new(vec![fixed.clone()])
                    .map_err(|_| "the fixed face has no pick")?,
                propagation: None,
            }],
            excluded: Vec::new(),
            resolved: None,
        },
        native: None,
    };
    let fixed = SetSelection {
        at: Anchor::Input,
        picks: Picks::Named(Members::new(vec![fixed]).map_err(|_| "the fixed face has no pick")?),
        native: None,
    };
    let thickness = PositiveLength::new(stated.thickness * MM_PER_M)
        .ok_or("the thickness is not a positive length")?;
    let bound = context.entries.owned(feature, "D1").cloned();
    let radius = match &bound {
        Some(id) => Dimension::Parameter(id.clone()),
        None => Dimension::Literal(
            NonNegativeLength::new(stated.radius * MM_PER_M)
                .ok_or("the default radius is not a length")?,
        ),
    };
    let bends = stated
        .bends
        .iter()
        .map(|_| ConvertBend::Edge {
            edge: SetSelection {
                at: Anchor::Input,
                picks: Picks::Unread,
                native: None,
            },
            radius: None,
        })
        .collect();
    Ok((
        Convert {
            body,
            fixed,
            thickness: Some(Dimension::Literal(thickness)),
            from: ConvertFrom::Faces { side: None, bends },
            rips: Vec::new(),
            bend: BendSpec {
                radius: Some(radius),
                radius_side: Some(RadiusSide::Inside),
                relief: None,
            },
            keep_solid: None,
            rule: None,
        },
        bound,
    ))
}

/// The pick of the fixed face: by its name, else by its path in the result
/// that holds it.
fn fixed(feature: &FeatureId, stated: &Stated, context: &Context<'_>) -> Option<Picked> {
    let stored = context.read.paths(std::slice::from_ref(&stated.fixed));
    let [face] = stored.as_slice() else {
        return None;
    };
    if let [list] = face.hops {
        if let Some(name) = context
            .names
            .face(list, |owner| context.precedes(owner, feature))
        {
            let mut picked = pick(PickTarget::Entity(name));
            picked.native = Some(native(list));
            return Some(picked);
        }
    }
    let within = face
        .owner
        .and_then(|owner| context.features.get(owner))
        .filter(|owner| context.precedes(owner, feature))
        .cloned()
        .map(NativeOwner::Feature);
    let mut picked = pick(PickTarget::Native { within });
    picked.native = Some(NativeName {
        codec: cadmpeg_ir::codec_id!("sldprt"),
        value: NativeNameValue::Text(NonBlankString::new(face.path.clone())?),
    });
    Some(picked)
}

/// The notes naming the conversions that stay native, with why, and the
/// typed conversions whose side, relief and rips are not read.
pub(super) fn notes(converted: &Converted) -> Vec<LossNote> {
    let mut notes = Vec::new();
    if !converted.unprojected.is_empty() {
        let shown = converted
            .unprojected
            .iter()
            .take(NAMED_INSTANCES_PER_NOTE)
            .map(|(feature, why)| format!("{} ({why})", feature.as_str()))
            .collect::<Vec<_>>()
            .join(", ");
        notes.push(SldprtLossCode::DesignSheetConvertUnread.note(format!(
            "{} sheet-metal conversions stay native: {shown}{}",
            converted.unprojected.len(),
            more(converted.unprojected.len())
        )));
    }
    if !converted.unstated.is_empty() {
        let shown = converted
            .unstated
            .iter()
            .take(NAMED_INSTANCES_PER_NOTE)
            .map(FeatureId::as_str)
            .collect::<Vec<_>>()
            .join(", ");
        notes.push(SldprtLossCode::DesignSheetConvertUnread.note(format!(
            "{} sheet-metal conversions do not state their side, relief, rips or bend edges: {shown}{}",
            converted.unstated.len(),
            more(converted.unstated.len())
        )));
    }
    notes
}

fn more(count: usize) -> String {
    match count.checked_sub(NAMED_INSTANCES_PER_NOTE) {
        Some(rest) if rest > 0 => format!(", and {rest} more"),
        _ => String::new(),
    }
}

#[cfg(test)]
mod tests;
