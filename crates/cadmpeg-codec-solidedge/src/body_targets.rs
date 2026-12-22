// SPDX-License-Identifier: Apache-2.0
//! Targets proved from body entries and ordered feature effects.

use cadmpeg_core::body_count::{single_body_before, BodyEffect};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::options::Targets;
use cadmpeg_ir::document::CadIr;

use crate::features::{feature_id, Kind, Listed};

pub(crate) fn project(
    listed: &[Listed],
    creator: &str,
    names: &std::collections::BTreeMap<u32, String>,
    ir: &mut CadIr,
) {
    let proved = proofs(listed, creator, names);
    for (entry, single) in listed.iter().zip(proved) {
        if !single || entry.suppressed != Some(false) {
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

fn proofs(
    listed: &[Listed],
    creator: &str,
    names: &std::collections::BTreeMap<u32, String>,
) -> Vec<bool> {
    if listed.iter().any(|entry| entry.suppressed != Some(true) && matches!(&entry.kind, Kind::Function(Some(name)) if matches!(name.as_str(), "JMBodyStateToggleAssocFunction" | "JMPartCopyFunction"))) {
        return vec![false; listed.len()];
    }
    if names
        .values()
        .filter(|name| name.as_str() == creator)
        .count()
        != 1
    {
        return vec![false; listed.len()];
    }
    let mut effects = listed
        .iter()
        .map(|entry| {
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
                Kind::Function(Some(name))
                    if names.get(&entry.object).is_some_and(|name| name == creator)
                        && matches!(
                            name.as_str(),
                            "JMProtrusionFunction"
                                | "JMRevolvedProtrusionFunction"
                                | "JMMultiSweepProtrusionFunction"
                                | "JMHelixProtrusionFunction"
                                | "JMLoftedProtrusionFunction"
                                | "JMBaseTabFunction"
                        ) =>
                {
                    BodyEffect::First
                }
                Kind::Function(Some(name)) => match name.as_str() {
                    "JMProtrusionFunction"
                    | "JMRevolvedProtrusionFunction"
                    | "JMMultiSweepProtrusionFunction"
                    | "JMHelixProtrusionFunction"
                    | "JMLoftedProtrusionFunction" => BodyEffect::MayMergeOrRemove,
                    "JMCutoutFunction" | "JMHoleFunction" => BodyEffect::MaySplit,
                    "JMRoundFunction" | "JMChamferFunction" => BodyEffect::InPlace,
                    _ => BodyEffect::Unknown,
                },
                _ => BodyEffect::Unknown,
            }
        })
        .collect::<Vec<_>>();
    loop {
        let proved = single_body_before(&effects, Some(1));
        let mut changed = false;
        for (effect, single) in effects.iter_mut().zip(&proved) {
            if *single && *effect == BodyEffect::MayMergeOrRemove {
                *effect = BodyEffect::InPlace;
                changed = true;
            }
        }
        if !changed {
            return proved;
        }
    }
}

#[cfg(test)]
mod tests {
    #![allow(clippy::unwrap_used)]

    #[test]
    fn join_cut_and_hole_have_one_input_body() {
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
        let names = [(0, "First".to_owned())].into_iter().collect();
        assert_eq!(
            super::proofs(&listed, "First", &names),
            [false, true, true, true]
        );
        let mut toggled = listed.clone();
        toggled[1].kind =
            crate::features::Kind::Function(Some("JMBodyStateToggleAssocFunction".to_owned()));
        assert_eq!(super::proofs(&toggled, "First", &names), [false; 4]);
        toggled[1].suppressed = Some(true);
        assert_eq!(
            super::proofs(&toggled, "First", &names),
            [false, true, true, true]
        );
    }
}
