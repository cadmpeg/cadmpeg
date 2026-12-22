// SPDX-License-Identifier: Apache-2.0
use std::collections::BTreeMap;

use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::names::CodecName;
use cadmpeg_ir::design::options::NativeOption;

use super::{
    double_slot, is, multi_profile_slots, CadIr, Cluster, Dimension, EntityDefinition, Object,
    PlanarCurve, ProfileRun, SketchId, TypeTable,
};

const KEY: &str = "open-profile-side";
const LEFT: &str = "left";
const RIGHT: &str = "right";
const EPS_ENDPOINT: f64 = 1e-6;

fn topology(ir: &CadIr, sketches: &[SketchId]) -> Result<bool, String> {
    let mut open = false;
    for sketch in sketches {
        let mut nodes: Vec<(f64, f64, usize, usize)> = Vec::new();
        let mut nonline = false;
        let mut edges = Vec::new();
        for entity in ir
            .design
            .sketch_entities
            .iter()
            .filter(|e| &e.sketch == sketch)
        {
            let EntityDefinition::Free(curve) = &entity.definition else {
                return Err("a profile member has no free curve".into());
            };
            let (start, end) = match curve {
                PlanarCurve::Line { start, end } => {
                    let (a, b) = (start.get(), end.get());
                    ((a.u, a.v), (b.u, b.v))
                }
                PlanarCurve::Circle { .. } => {
                    nonline = true;
                    continue;
                }
                PlanarCurve::Arc {
                    center,
                    radius,
                    start,
                    end,
                } => {
                    nonline = true;
                    let (c, r) = (center.get(), radius.get());
                    (
                        (c.u + r * start.get().cos(), c.v + r * start.get().sin()),
                        (c.u + r * end.get().cos(), c.v + r * end.get().sin()),
                    )
                }
                _ => return Err("a profile member has unsupported endpoint semantics".into()),
            };
            let mut endpoints = [0; 2];
            for (endpoint, ((u, v), outgoing)) in
                [(start, true), (end, false)].into_iter().enumerate()
            {
                let index = nodes
                    .iter()
                    .position(|n| (n.0 - u).hypot(n.1 - v) <= EPS_ENDPOINT);
                let index = index.unwrap_or_else(|| {
                    nodes.push((u, v, 0, 0));
                    nodes.len() - 1
                });
                endpoints[endpoint] = index;
                if outgoing {
                    nodes[index].2 += 1;
                } else {
                    nodes[index].3 += 1;
                }
            }
            edges.push(endpoints);
        }
        let is_open = nodes.iter().any(|n| n.2 + n.3 == 1);
        if !is_open && nodes.iter().all(|n| n.2 + n.3 == 2) {
            continue;
        }
        if nonline {
            return Err("an open profile contains a non-line member".into());
        }
        if nodes.iter().any(|n| n.2 > 1 || n.3 > 1 || n.2 + n.3 > 2) {
            return Err("profile members are not stored head to tail".into());
        }
        for (index, edge) in edges.iter().enumerate() {
            if edges[..index].iter().any(|earlier| earlier[0] == edge[1]) {
                return Err("profile members are not stored in head-to-tail chain order".into());
            }
        }
        open |= is_open;
    }
    Ok(open)
}

pub(super) fn read(
    ir: &CadIr,
    run: &ProfileRun<'_>,
    cluster: &Cluster<'_>,
    types: &TypeTable,
    object: &Object<'_>,
    end: usize,
) -> Result<BTreeMap<CodecName, NativeOption>, String> {
    let mut options = BTreeMap::new();
    if !topology(ir, run.sketches)? {
        return Ok(options);
    }
    if run.stored != run.sketches.len() {
        return Err("not every profile reads".into());
    }
    let shift = run
        .stored
        .checked_sub(1)
        .and_then(|n| n.checked_mul(crate::sketches::LOFT_SECTION_STRIDE))
        .and_then(|n| end.checked_add(n))
        .ok_or("profile-side offset overflows")?;
    let value = double_slot(
        cluster,
        types,
        object,
        shift,
        multi_profile_slots::PROFILE_SIDE,
        "open-profile side",
    )?;
    let side = if is(value, 1.0) {
        LEFT
    } else if is(value, 2.0) {
        RIGHT
    } else {
        return Err("the open-profile side value is not 1 or 2".into());
    };
    let key = CodecName::new(&cadmpeg_ir::codec_id!("solidedge"), KEY)
        .ok_or("invalid open-profile side key")?;
    let text = NonBlankString::new(side.to_owned()).ok_or("empty open-profile side token")?;
    options.insert(key, NativeOption::Text(Dimension::Literal(text)));
    Ok(options)
}
