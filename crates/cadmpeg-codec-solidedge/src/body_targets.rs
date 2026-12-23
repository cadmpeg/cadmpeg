// SPDX-License-Identifier: Apache-2.0
//! Targets proved from body entries, body records and ordered feature effects.

use cadmpeg_core::body_count::{single_body_before, BodyEffect};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::{Boolean, Targets};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::body_records::DesignBody;
use crate::construction_features::{EXTRUDE_FUNCTION, INTERSECTION_FUNCTION};
use crate::features::{feature_id, Kind, Listed};
use crate::loss::SolidEdgeLossCode;

pub(crate) mod unrecorded;

/// State the target of each Boolean feature and hole of a document that has one
/// design body in its final state. `record` is the body record of that body.
pub(crate) fn project(
    listed: &[Listed],
    record: Option<&DesignBody>,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let proved = proofs(listed);
    let record = record.filter(|record| holds_one_body(listed, record));
    let mut assumed = 0_usize;
    for (entry, single) in listed.iter().zip(proved) {
        let recorded = !single
            && entry.suppressed == Some(false)
            && record.is_some_and(|record| record.features.contains(&entry.object));
        if !(single || recorded) || entry.suppressed.is_none() {
            continue;
        }
        let Some(feature) = ir
            .design
            .features
            .iter_mut()
            .find(|f| f.id == feature_id(entry.object))
        else {
            continue;
        };
        if let Some(targets) = targets_of(&mut feature.definition.operation) {
            *targets = Some(Targets::All);
            assumed += usize::from(recorded);
        }
    }
    if assumed > 0 {
        losses.push(SolidEdgeLossCode::FeatureBooleanTargetAssumed.note(format!(
            "{assumed} feature(s) take the one design body whose record lists them; the reader \
             assumes that no earlier pattern or protrusion made a second body at their position"
        )));
    }
}

/// The target slot of a hole or of an operation that combines with bodies.
fn targets_of(operation: &mut FeatureOperation) -> Option<&mut Option<Targets>> {
    let output = match operation {
        FeatureOperation::Extrude(op) => &mut op.output,
        FeatureOperation::Revolve(op) => &mut op.output,
        FeatureOperation::Sweep(op) => &mut op.output,
        FeatureOperation::HelicalSweep(op) => &mut op.output,
        FeatureOperation::Loft(op) => &mut op.output,
        FeatureOperation::Hole(op) => return Some(&mut op.targets),
        _ => return None,
    };
    match &mut output.boolean {
        Some(Boolean::Apply { targets, .. }) => Some(targets),
        _ => None,
    }
}

/// Whether the body of `record` comes from the first feature that can change a
/// body, and no listed feature has an unread effect on bodies.
fn holds_one_body(listed: &[Listed], record: &DesignBody) -> bool {
    effects_after_first(listed).is_some_and(|(first, effects)| {
        listed[first].object == record.creator && !effects.contains(&BodyEffect::Unknown)
    })
}

/// The position of the feature that creates the first body, and the effect of
/// each listed feature. `None` where the first feature that can change a body
/// does not create one.
fn effects_after_first(listed: &[Listed]) -> Option<(usize, Vec<BodyEffect>)> {
    let mut effects = listed.iter().map(effect).collect::<Vec<_>>();
    let first = effects
        .iter()
        .position(|effect| *effect != BodyEffect::None)
        .filter(|index| creates_body(&listed[*index]))?;
    effects[first] = BodyEffect::First;
    Some((first, effects))
}

/// Whether each listed feature has the sole design body as its input. The
/// first feature that can change a body creates that body.
fn proofs(listed: &[Listed]) -> Vec<bool> {
    effects_after_first(listed).map_or_else(
        || vec![false; listed.len()],
        |(_, effects)| single_body_before(&effects, Some(1)),
    )
}

/// Whether the active feature can create the first body of a part.
fn creates_body(entry: &Listed) -> bool {
    entry.suppressed == Some(false)
        && matches!(&entry.kind, Kind::Function(Some(name)) if matches!(
            name.as_str(),
            "JMProtrusionFunction"
                | "JMRevolvedProtrusionFunction"
                | "JMMultiSweepProtrusionFunction"
                | "JMHelixProtrusionFunction"
                | "JMLoftedProtrusionFunction"
                | "JMBaseTabFunction"
                | "JMBaseContourFlangeFunction"
        ))
}

/// Whether an active listed feature can change a body.
pub(crate) fn can_change_body(listed: &[Listed]) -> bool {
    listed.iter().any(|entry| effect(entry) != BodyEffect::None)
}

fn effect(entry: &Listed) -> BodyEffect {
    if entry.suppressed == Some(true) {
        return BodyEffect::None;
    }
    if entry.suppressed.is_none() && matches!(entry.kind, Kind::Function(_) | Kind::Group) {
        return BodyEffect::Unknown;
    }
    match &entry.kind {
        Kind::Folder(_) => BodyEffect::None,
        // A construction surface or curve is not a design body.
        Kind::Construction(Some(name))
            if matches!(name.as_str(), EXTRUDE_FUNCTION | INTERSECTION_FUNCTION) =>
        {
            BodyEffect::None
        }
        Kind::Other(class)
            if matches!(class.as_str(), "CLSID_JProfile" | "ReferencePlaneObject") =>
        {
            BodyEffect::None
        }
        Kind::Group => BodyEffect::MayMergeOrRemove,
        Kind::Function(Some(name)) => match name.as_str() {
            "JMProtrusionFunction"
            | "JMRevolvedProtrusionFunction"
            | "JMMultiSweepProtrusionFunction"
            | "JMHelixProtrusionFunction"
            | "JMLoftedProtrusionFunction" => BodyEffect::MayMergeOrRemove,
            // A design body can have separate regions, so a cut adds no design body.
            "JMCutoutFunction"
            | "JMRevolvedCutoutFunction"
            | crate::features::SHEET_CUTOUT_FUNCTION
            | "JMHoleFunction"
            | "JMThinwallAssocFunctionNew"
            | "JMRoundFunction"
            | "JMChamferFunction" => BodyEffect::InPlace,
            _ => BodyEffect::Unknown,
        },
        _ => BodyEffect::Unknown,
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    #[test]
    fn one_body_proof_stops_at_a_feature_that_can_combine_bodies() {
        let listed = [
            "JMProtrusionFunction",
            "JMProtrusionFunction",
            "JMCutoutFunction",
            "JMHoleFunction",
        ]
        .into_iter()
        .enumerate()
        .map(|(i, name)| crate::features::Listed {
            object: u32::try_from(i).unwrap(),
            kind: crate::features::Kind::Function(Some(name.to_owned())),
            suppressed: Some(false),
        })
        .collect::<Vec<_>>();
        assert_eq!(super::proofs(&listed), [false, true, true, true]);
        let mut later = listed.clone();
        later[3].kind =
            crate::features::Kind::Function(Some("JMBodyStateToggleAssocFunction".to_owned()));
        assert_eq!(super::proofs(&later), [false, true, false, false]);
        later[3].suppressed = Some(true);
        assert_eq!(super::proofs(&later), [false, true, true, true]);
        let mut cuts = listed.clone();
        cuts[1].kind = cuts[2].kind.clone();
        cuts[3].kind = crate::features::Kind::Group;
        assert_eq!(super::proofs(&cuts), [false, true, true, true]);
        let mut joins = listed.clone();
        joins[2].kind = joins[1].kind.clone();
        assert_eq!(super::proofs(&joins), [false, true, false, true]);
        let mut cut_between = listed.clone();
        cut_between.swap(1, 2);
        assert_eq!(super::proofs(&cut_between), [false, true, true, true]);
        cut_between[3].kind = cut_between[2].kind.clone();
        assert_eq!(super::proofs(&cut_between), [false, true, true, false]);
        let mut cut_first = listed;
        cut_first.swap(0, 2);
        assert_eq!(super::proofs(&cut_first), [false; 4]);
    }

    #[test]
    fn construction_surfaces_and_curves_add_no_design_body() {
        let entry = |object, kind| crate::features::Listed {
            object,
            kind,
            suppressed: Some(false),
        };
        let construction = |object, name: &str| {
            entry(
                object,
                crate::features::Kind::Construction(Some(name.to_owned())),
            )
        };
        let function = |object, name: &str| {
            entry(
                object,
                crate::features::Kind::Function(Some(name.to_owned())),
            )
        };
        let listed = [
            construction(1, "JMExtrudedSurfaceAssocFunc"),
            construction(2, "JMIntersectionCurveAssocFunc"),
            function(3, "JMProtrusionFunction"),
            function(4, "JMCutoutFunction"),
        ];
        assert_eq!(super::proofs(&listed), [false, false, false, true]);
    }
}
