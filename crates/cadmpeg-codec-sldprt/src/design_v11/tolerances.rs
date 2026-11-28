// SPDX-License-Identifier: Apache-2.0
//! Projection of stored dimension tolerances.

use std::collections::{HashMap, HashSet};

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::options::NativeOption;
use cadmpeg_ir::design::parameter::{DesignParameter, Tolerance};
use cadmpeg_ir::design::units::ValueKind;
use cadmpeg_ir::features::parameters::DesignParameter as ModelParameter;
use cadmpeg_ir::report::loss::LossNote;

use crate::carchive::reader::ParameterTolerance;
use crate::loss::SldprtLossCode;
use crate::records::FeatureInputLane;
use crate::resolved_features::assembly::ConfigurationMaps;

pub(super) fn project(
    model: &[ModelParameter],
    lanes: &[FeatureInputLane],
    maps: &ConfigurationMaps,
    parameters: &mut [DesignParameter],
) -> Vec<LossNote> {
    let mut by_scalar = HashMap::<&str, Vec<usize>>::new();
    for (index, parameter) in model.iter().enumerate() {
        if let Some(scalar) = parameter.native_ref.as_deref() {
            by_scalar.entry(scalar).or_default().push(index);
        }
    }
    let by_id = parameters
        .iter()
        .enumerate()
        .map(|(i, p)| (p.id.clone(), i))
        .collect::<HashMap<_, _>>();
    let mut held = Vec::new();
    for lane in lanes {
        let Some(map) = maps.get(&lane.id) else {
            continue;
        };
        let mut scalars = HashMap::new();
        for scalar in &lane.scalars {
            scalars
                .entry(scalar.offset)
                .and_modify(|entry| *entry = None)
                .or_insert(Some(scalar.id.as_str()));
        }
        for record in &map.parameters {
            let Some(tolerance) = record.tolerance else {
                continue;
            };
            if matches!(tolerance, ParameterTolerance::Values { kind: 0, .. }) {
                continue;
            }
            let scalar = u64::try_from(record.value_at)
                .ok()
                .and_then(|at| scalars.get(&at).copied().flatten());
            let model_index = scalar.and_then(|id| by_scalar.get(id)).and_then(|indices| {
                match indices.as_slice() {
                    [index] => Some(*index),
                    _ => None,
                }
            });
            held.push((
                format!("{}:{}", lane.id, record.value_at),
                model_index,
                tolerance,
            ));
        }
    }
    let mut losses = Vec::new();
    let conflicting = held
        .iter()
        .filter_map(|(_, bound, tol)| {
            (!matches!(tol, ParameterTolerance::Values { kind: 1, .. }))
                .then_some(*bound)
                .flatten()
        })
        .collect::<HashSet<_>>();
    for (index, source) in model.iter().enumerate() {
        if !source.pmi.as_ref().is_some_and(|pmi| pmi.basic) {
            continue;
        }
        let compatible = !conflicting.contains(&index);
        match by_id.get(&source.id).copied().filter(|&target| {
            compatible && matches!(parameters[target].kind, ValueKind::Quantity(_))
        }) {
            Some(target) => parameters[target].tolerance = Some(Tolerance::Basic),
            None => losses.push(SldprtLossCode::DesignParameterToleranceUnread.note(format!(
                "the basic tolerance of {} is not stated on a design parameter",
                source.id
            ))),
        }
    }
    for (name, source, tolerance) in held {
        let target = source.and_then(|index| by_id.get(&model[index].id).copied());
        if matches!(tolerance, ParameterTolerance::Values { kind: 1, .. })
            && target.is_some_and(|index| parameters[index].tolerance == Some(Tolerance::Basic))
        {
            continue;
        }
        if let Some(index) = target {
            if let ParameterTolerance::Values {
                kind,
                limits: [lower, upper],
            } = tolerance
            {
                let text = format!("{kind} {lower} {upper}");
                if let Some(text) = cadmpeg_core::text::NonBlankString::new(text) {
                    parameters[index]
                        .native_options
                        .entry(cadmpeg_ir::codec_name!("sldprt:tolerance"))
                        .or_insert(NativeOption::Text(Dimension::Literal(text)));
                }
            }
            losses.push(SldprtLossCode::DesignParameterToleranceUnread.note(format!(
                "the tolerance of {} in {name} is not stated on a design parameter",
                parameters[index].id
            )));
        } else {
            losses.push(SldprtLossCode::DesignParameterToleranceUnread.note(format!(
                "the tolerance of {name} is not stated on a design parameter"
            )));
        }
    }
    losses
}
