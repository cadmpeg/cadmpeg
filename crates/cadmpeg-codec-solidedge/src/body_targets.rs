// SPDX-License-Identifier: Apache-2.0
//! Targets proved from body entries, body records and ordered feature effects.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]
#![cfg_attr(not(test), deny(clippy::disallowed_methods))]
#![cfg_attr(not(test), deny(clippy::indexing_slicing))]

use cadmpeg_core::body_count::{single_body_before, BodyEffect};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::names::{NativeName, NativeNameValue};
use cadmpeg_ir::design::options::{Boolean, Targets};
use cadmpeg_ir::design::selection::{Anchor, PickTarget, Picked, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::report::loss::LossNote;

use crate::body_records::{BodyRecords, DesignBody, RecordedBody};
use crate::feature_list::{
    feature_id, feature_indices, Kind, Listed, EXTRUDE_FUNCTION, INTERSECTION_FUNCTION,
};
use crate::loss::SolidEdgeLossCode;

pub(crate) mod recorded;
pub(crate) mod unrecorded;

pub(crate) fn project(
    listed: &[Listed],
    record: Option<&DesignBody>,
    records: &BodyRecords,
    one_design_body: bool,
    ir: &mut CadIr,
    losses: &mut Vec<LossNote>,
) {
    let proved = if one_design_body {
        proofs(listed)
    } else {
        listed.iter().map(|_| false).collect()
    };
    let record = record.filter(|record| one_design_body && holds_one_body(listed, record));
    let features = feature_indices(&ir.design.features);
    let mut assumed = 0_usize;
    for (position, (entry, single)) in listed.iter().zip(proved).enumerate() {
        let recorded = !single
            && entry.suppressed == Some(false)
            && record.is_some_and(|record| record.features.contains(&entry.object));
        let copied = if single || recorded {
            None
        } else {
            copy_target(listed, position, records)
        };
        if !(single || recorded || copied.is_some()) || entry.suppressed.is_none() {
            continue;
        }
        let Some(&index) = features.get(&feature_id(entry.object)) else {
            continue;
        };
        let Some(feature) = ir.design.features.get_mut(index) else {
            continue;
        };
        if let Some(targets) = targets_of(&mut feature.definition.operation) {
            if let Some(copied) = copied {
                *targets = Some(copied);
                losses.push(SolidEdgeLossCode::FeatureBooleanTargetAssumed.note(
                    "the part-copy body record alone lists this feature; its body identifier is assumed to name the input target",
                ).with_entity(feature_id(entry.object).to_string()));
            } else {
                *targets = Some(Targets::All);
                if recorded {
                    if let Some(next) = assumed.checked_add(1) {
                        assumed = next;
                    }
                }
            }
        }
    }
    if assumed > 0 {
        losses.push(SolidEdgeLossCode::FeatureBooleanTargetAssumed.note(format!(
            "{assumed} feature(s) take the one design body whose record lists them; the reader \
             assumes that no earlier pattern, protrusion or part copy made a second body at their position"
        )));
    }
}

fn copy_target(listed: &[Listed], position: usize, records: &BodyRecords) -> Option<Targets> {
    let entry = listed.get(position)?;
    if entry.suppressed != Some(false) {
        return None;
    }
    let mut named = records
        .design
        .iter()
        .filter(|record| record.features.contains(&entry.object));
    let record = named.next().filter(|_| named.next().is_none())?;
    if !record.copied || !listed.get(..position)?.iter().any(|earlier| {
        Some(earlier.object) == record.creator
            && earlier.suppressed == Some(false)
            && matches!(&earlier.kind, Kind::Function(Some(name)) if name == "JMPartCopyFunction")
    }) {
        return None;
    }
    Some(Targets::Selected(Selection::one(
        Anchor::Input,
        Picked {
            native: Some(NativeName {
                codec: cadmpeg_ir::codec_id!("solidedge"),
                value: NativeNameValue::Integers(vec![i64::from(record.body_id)]),
            }),
            ..Picked::new(PickTarget::Native { within: None })
        },
    )))
}

fn targets_of(operation: &mut FeatureOperation) -> Option<&mut Option<Targets>> {
    if let FeatureOperation::Hole(op) = operation {
        return Some(&mut op.targets);
    }
    match &mut operation.solid_output_mut()?.boolean {
        Some(Boolean::Apply { targets, .. }) => Some(targets),
        _ => None,
    }
}

fn holds_one_body(listed: &[Listed], record: &DesignBody) -> bool {
    effects_after_first(listed).is_some_and(|(first, effects)| {
        listed.get(first).map(|entry| entry.object) == record.creator
            && first.checked_add(1).is_some_and(|start| {
                effects
                    .iter()
                    .skip(start)
                    .all(|effect| *effect != BodyEffect::Unknown)
            })
    })
}

fn effects_after_first(listed: &[Listed]) -> Option<(usize, Vec<BodyEffect>)> {
    let mut effects = listed.iter().map(effect).collect::<Vec<_>>();
    let first = effects
        .iter()
        .position(|effect| *effect != BodyEffect::None)
        .filter(|&index| listed.get(index).is_some_and(starts_body))?;
    if listed.get(first).is_some_and(creates_body) {
        if let Some(slot) = effects.get_mut(first) {
            *slot = BodyEffect::First;
        }
    }
    Some((first, effects))
}

fn proofs(listed: &[Listed]) -> Vec<bool> {
    effects_after_first(listed).map_or_else(
        || listed.iter().map(|_| false).collect(),
        |(_, effects)| single_body_before(&effects, Some(1)),
    )
}

fn starts_body(entry: &Listed) -> bool {
    creates_body(entry)
        || (entry.suppressed == Some(false)
            && matches!(&entry.kind, Kind::Function(Some(name)) if name == "JMPartCopyFunction"))
}

pub(crate) fn copy_is_unchanged(
    listed: &[Listed],
    index: usize,
    made: &RecordedBody,
    bodies: &[RecordedBody],
) -> bool {
    made.features.iter().all(|object| {
        Some(*object) == made.creator
            || listed
                .iter()
                .any(|entry| entry.object == *object && entry.suppressed == Some(true))
    }) && index.checked_add(1).is_some_and(|start| {
        listed.iter().skip(start).all(|entry| {
            effect(entry) == BodyEffect::None || works_elsewhere(entry, made.body_id, bodies)
        })
    })
}

fn works_elsewhere(entry: &Listed, body: u32, bodies: &[RecordedBody]) -> bool {
    if entry.suppressed != Some(false) {
        return false;
    }
    let Kind::Function(Some(name)) = &entry.kind else {
        return false;
    };
    let mut others = bodies.iter().filter(|record| record.body_id != body);
    if name == "JMPartCopyFunction" {
        return others.any(|body| body.creator == Some(entry.object));
    }
    let listed_kind = creates_body(entry)
        || matches!(
            name.as_str(),
            "JMCutoutFunction"
                | "JMRevolvedCutoutFunction"
                | crate::feature_list::SHEET_CUTOUT_FUNCTION
                | "JMHoleFunction"
                | "JMRoundFunction"
                | "JMChamferFunction"
        );
    listed_kind && others.any(|body| body.features.contains(&entry.object))
}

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
                | crate::sketches::LOFTED_FLANGE_FUNCTION
        ))
}

pub(crate) fn can_change_body(listed: &[Listed]) -> bool {
    !cadmpeg_core::body_count::no_body_before(listed.iter().map(effect))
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
        Kind::Construction(Some(name))
            if matches!(
                name.as_str(),
                EXTRUDE_FUNCTION
                    | INTERSECTION_FUNCTION
                    | crate::feature_list::LOFT_SURFACE_FUNCTION
            ) =>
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
            | "JMLoftedProtrusionFunction"
            | "JMMultibodyBooleanFunction"
            | crate::sketches::LOFTED_FLANGE_FUNCTION => BodyEffect::MayMergeOrRemove,
            "JMCutoutFunction"
            | "JMRevolvedCutoutFunction"
            | crate::feature_list::SHEET_CUTOUT_FUNCTION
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
        .map(|(i, name)| crate::feature_list::Listed {
            object: u32::try_from(i).unwrap(),
            kind: crate::feature_list::Kind::Function(Some(name.to_owned())),
            suppressed: Some(false),
        })
        .collect::<Vec<_>>();
        assert_eq!(super::proofs(&listed), [false, true, true, true]);
        let mut later = listed.clone();
        later[3].kind =
            crate::feature_list::Kind::Function(Some("JMBodyStateToggleAssocFunction".to_owned()));
        assert_eq!(super::proofs(&later), [false, true, false, false]);
        later[3].suppressed = Some(true);
        assert_eq!(super::proofs(&later), [false, true, true, true]);
        let mut cuts = listed.clone();
        cuts[1].kind = cuts[2].kind.clone();
        cuts[3].kind = crate::feature_list::Kind::Group;
        assert_eq!(super::proofs(&cuts), [false, true, true, true]);
        let mut joins = listed.clone();
        joins[2].kind = joins[1].kind.clone();
        assert_eq!(super::proofs(&joins), [false, true, false, true]);
        let mut cut_between = listed.clone();
        cut_between.swap(1, 2);
        assert_eq!(super::proofs(&cut_between), [false, true, true, true]);
        cut_between[3].kind = cut_between[2].kind.clone();
        assert_eq!(super::proofs(&cut_between), [false, true, true, false]);
        let mut cut_first = listed.clone();
        cut_first.swap(0, 2);
        assert_eq!(super::proofs(&cut_first), [false; 4]);
        let mut combine = listed;
        combine[2].kind =
            crate::feature_list::Kind::Function(Some("JMMultibodyBooleanFunction".to_owned()));
        assert_eq!(super::proofs(&combine), [false, true, false, true]);
    }

    #[test]
    fn construction_surfaces_and_curves_add_no_design_body() {
        let entry = |object, kind| crate::feature_list::Listed {
            object,
            kind,
            suppressed: Some(false),
        };
        let construction = |object, name: &str| {
            entry(
                object,
                crate::feature_list::Kind::Construction(Some(name.to_owned())),
            )
        };
        let function = |object, name: &str| {
            entry(
                object,
                crate::feature_list::Kind::Function(Some(name.to_owned())),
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
