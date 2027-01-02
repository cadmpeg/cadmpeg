// SPDX-License-Identifier: Apache-2.0
//! Body display state in the selected assembly instances.

use std::collections::HashMap;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::design::selection::OccurrencePath;
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::ids::{BodyId, OccurrenceId};
use cadmpeg_ir::queries::{DisplayQueries, Standing};
use cadmpeg_ir::references::InstanceTarget;
use cadmpeg_ir::CadIr;

use crate::instances::each_shown;
use crate::Selection;

pub(crate) fn body_instance(
    display: &DisplayQueries<'_>,
    body: &BodyId,
    chain: &[&OccurrenceId],
    ctx: &DecodeContext<'_>,
) -> Result<Option<bool>, CodecError> {
    ctx.charge_entities(1, "measure visibility body")?;
    let path = chain.iter().copied().cloned().collect::<OccurrencePath>();
    let target = InstanceTarget {
        entity: AppearanceTarget::Body(body.clone()),
        path: (!path.0.is_empty()).then_some(path),
        state: None,
    };
    Ok(display.visibility(&target).ok())
}

pub(crate) fn bodies<'ir>(
    ir: &'ir CadIr,
    selection: &Selection,
    ctx: &DecodeContext<'_>,
) -> Result<HashMap<&'ir str, Option<bool>>, CodecError> {
    let display = DisplayIndex::of(ir);
    let placed = DisplayQueries::of(ir);
    let mut out: HashMap<&'ir str, Option<bool>> = HashMap::new();
    let mut visit = |path: &[&'ir OccurrenceId], shown: &'ir [BodyId]| {
        ctx.charge_entities(1, "measure visibility instance")?;
        for body in shown {
            if out.get(body.as_str()) == Some(&Some(true)) {
                continue;
            }
            let visible = if path.is_empty() {
                ctx.charge_entities(1, "measure visibility body")?;
                Some(display.is_shown(body))
            } else {
                body_instance(&placed, body, path, ctx)?
            };
            out.entry(body.as_str())
                .and_modify(|held| *held = either(*held, visible))
                .or_insert(visible);
        }
        Ok::<_, CodecError>(())
    };
    if let Some(id) = &selection.occurrence {
        let path = ir.path_from_root(&selection.occurrence_above, id);
        let instance = path
            .as_ref()
            .and_then(|path| Some((path, ir.current_instance(path)?)));
        if let Some((path, instance)) = instance {
            if let Some(entry) = instance.shown.or_as_held().entry {
                each_shown(&instance.definitions, entry, path, &mut visit)?;
            }
        }
    } else {
        let products = ir.current_products();
        for &top in &products.tops {
            each_shown(&products.definitions, top, &[], &mut visit)?;
        }
        if let Standing::Open { held, .. } = &products.elsewhere {
            for body in held.iter().flat_map(|definition| &definition.bodies) {
                let hidden = !display.is_shown(body);
                out.entry(body.as_str()).or_insert(hidden.then_some(false));
            }
        }
    }
    for body in &ir.geometry.bodies {
        out.entry(body.id.as_str())
            .or_insert_with(|| Some(display.is_shown(&body.id)));
    }
    Ok(out)
}

fn either(left: Option<bool>, right: Option<bool>) -> Option<bool> {
    match (left, right) {
        (Some(true), _) | (_, Some(true)) => Some(true),
        (Some(false), Some(false)) => Some(false),
        _ => None,
    }
}

#[cfg(test)]
mod tests;
