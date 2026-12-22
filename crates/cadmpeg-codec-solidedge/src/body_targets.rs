// SPDX-License-Identifier: Apache-2.0
//! Targets proved from body entries and ordered feature effects.

use cadmpeg_core::body_count::{single_body_before, BodyEffect};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::Targets;
use cadmpeg_ir::document::CadIr;

use crate::features::{feature_id, Kind, Listed};

/// State the target of each Boolean feature and hole of a document that has one
/// design body in its final state.
pub(crate) fn project(listed: &[Listed], ir: &mut CadIr) {
    let proved = proofs(listed);
    for (entry, single) in listed.iter().zip(proved) {
        if !single || entry.suppressed.is_none() {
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
        let output = match &mut feature.definition.operation {
            FeatureOperation::Extrude(op) => &mut op.output,
            FeatureOperation::Revolve(op) => &mut op.output,
            FeatureOperation::Sweep(op) => &mut op.output,
            FeatureOperation::HelicalSweep(op) => &mut op.output,
            FeatureOperation::Loft(op) => &mut op.output,
            FeatureOperation::Hole(op) => {
                op.targets = Some(Targets::All);
                continue;
            }
            _ => continue,
        };
        if let Some(cadmpeg_ir::design::options::Boolean::Apply { targets, .. }) =
            &mut output.boolean
        {
            *targets = Some(Targets::All);
        }
    }
}

/// Whether each listed feature has the sole design body as its input. The
/// first feature that can change a body creates that body.
fn proofs(listed: &[Listed]) -> Vec<bool> {
    let Some(first) = listed
        .iter()
        .position(|entry| effect(entry) != BodyEffect::None)
        .filter(|index| creates_body(&listed[*index]))
    else {
        return vec![false; listed.len()];
    };
    let mut effects = listed.iter().map(effect).collect::<Vec<_>>();
    effects[first] = BodyEffect::First;
    // A join, pattern or cut of the sole design body keeps that body: a
    // separate design body has an entry of its own. An unknown later feature
    // can remove such a body and its entry.
    let known_from = effects
        .iter()
        .rposition(|effect| *effect == BodyEffect::Unknown)
        .map_or(0, |index| index + 1);
    loop {
        let proved = single_body_before(&effects, Some(1));
        let mut changed = false;
        for (index, single) in proved.iter().enumerate() {
            if *single
                && index >= known_from
                && matches!(
                    effects[index],
                    BodyEffect::MayMergeOrRemove | BodyEffect::MaySplit
                )
            {
                effects[index] = BodyEffect::InPlace;
                changed = true;
            }
        }
        if !changed {
            return proved;
        }
    }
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

fn effect(entry: &Listed) -> BodyEffect {
    if entry.suppressed == Some(true) {
        return BodyEffect::None;
    }
    if entry.suppressed.is_none() && matches!(entry.kind, Kind::Function(_) | Kind::Group) {
        return BodyEffect::Unknown;
    }
    match &entry.kind {
        Kind::Folder(_) => BodyEffect::None,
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
            "JMCutoutFunction" | "JMHoleFunction" | "JMThinwallAssocFunctionNew" => {
                BodyEffect::MaySplit
            }
            "JMRoundFunction" | "JMChamferFunction" => BodyEffect::InPlace,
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
        let mut cut_first = listed;
        cut_first.swap(0, 2);
        assert_eq!(super::proofs(&cut_first), [false; 4]);
    }
}
