// SPDX-License-Identifier: Apache-2.0
//! The `MirrorComponents` operation of each `Part::Mirroring` that the
//! product layer states as a reflected occurrence of its source (§6.7).

use std::collections::{BTreeMap, HashMap};

use cadmpeg_ir::design::construction::{Construction, PlaneValue};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::assembly::{MirrorComponents, MirrorResult};
use cadmpeg_ir::design::selection::{Anchor, Members, Picks, Selection};
use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::{OccurrenceId, ProductDefinitionId};
use cadmpeg_ir::products::ProductDefinition;

use crate::product::copies::ComponentMirror;
use crate::product::ProductNodes;

use super::{joints, operations};

/// The operation of each mirror of `nodes`, by its object. A mirror whose
/// source has no occurrence below definition `root` has none.
pub(super) fn project<'a>(
    ir: &CadIr,
    root: &ProductDefinitionId,
    nodes: &'a ProductNodes,
) -> HashMap<&'a str, FeatureOperation> {
    if nodes.mirrors.is_empty() {
        return HashMap::new();
    }
    let owners = ir
        .model
        .product_definitions
        .iter()
        .flat_map(|definition| {
            definition
                .occurrences
                .iter()
                .map(move |id| (id, definition))
        })
        .collect::<HashMap<_, _>>();
    nodes
        .mirrors
        .iter()
        .filter_map(|mirror| Some((mirror.object.as_str(), operation(mirror, root, &owners)?)))
        .collect()
}

fn operation(
    mirror: &ComponentMirror,
    root: &ProductDefinitionId,
    owners: &HashMap<&OccurrenceId, &ProductDefinition>,
) -> Option<FeatureOperation> {
    let result = occurrence(&mirror.object, "instance")?;
    owners.get(&result)?;
    let seed = joints::pick(container_path(&mirror.source, root, owners)?, String::new());
    let seeds = Selection {
        at: Anchor::Current,
        picks: Picks::Named(Members::new(vec![seed]).ok()?),
        native: None,
    };
    Some(FeatureOperation::MirrorComponents(Box::new(
        MirrorComponents {
            seeds,
            plane: Construction {
                inputs: Vec::new(),
                after: Vec::new(),
                solution: None,
                mode: None,
                resolved: Some(PlaneValue {
                    origin: mirror.origin,
                    normal: mirror.normal,
                    x_axis: operations::across(mirror.normal)?,
                }),
                resolved_in: BTreeMap::new(),
            },
            results: vec![MirrorResult {
                occurrence: result,
                orientation: None,
            }],
            native_options: BTreeMap::new(),
            source_settings: BTreeMap::new(),
        },
    )))
}

/// The path from definition `root` to the occurrence its first container
/// places of object `object`.
fn container_path(
    object: &str,
    root: &ProductDefinitionId,
    owners: &HashMap<&OccurrenceId, &ProductDefinition>,
) -> Option<Vec<OccurrenceId>> {
    let mut path = vec![occurrence(object, "container")?];
    for _ in 0..=owners.len() {
        let owner = owners.get(path.last()?)?;
        if owner.id == *root {
            path.reverse();
            return Some(path);
        }
        path.push(occurrence(
            owner.native_ref.as_ref()?.as_str(),
            "container",
        )?);
    }
    None
}

fn occurrence(object: &str, child: &str) -> Option<OccurrenceId> {
    OccurrenceId::mint(crate::native::model_id("occurrence", object, child)).ok()
}
