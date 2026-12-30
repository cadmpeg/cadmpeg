// SPDX-License-Identifier: Apache-2.0
//! Owners and next siblings of the bodies, regions and shells of a model.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::HashMap;
use std::hash::Hash;

use cadmpeg_core::CodecError;
use cadmpeg_ir::brep::Topology;
use cadmpeg_ir::topology::Shell;

pub(super) fn first_positions<'a, K: Eq + Hash + 'a>(
    ids: impl Iterator<Item = &'a K>,
) -> HashMap<&'a K, usize> {
    let mut positions = HashMap::new();
    for (position, id) in ids.enumerate() {
        positions.entry(id).or_insert(position);
    }
    positions
}

pub(super) fn source_less_wire_count(shell: &Shell) -> Result<usize, CodecError> {
    usize::from(shell.wire_edges().next().is_some())
        .checked_add(shell.free_vertices().count())
        .ok_or_else(|| CodecError::NotImplemented("shell wire count overflows usize".into()))
}

pub(super) fn partial_owner(id: &str) -> CodecError {
    CodecError::malformed(format_args!(
        "{id} does not state every child; F3D writes no partial body"
    ))
}

pub(super) struct BodyLinks {
    pub(super) first_region: usize,
    pub(super) first_wire_shell: Option<usize>,
}

#[derive(Clone, Copy)]
pub(super) struct RegionLinks {
    pub(super) body: usize,
    pub(super) next: Option<usize>,
    pub(super) first_shell: usize,
}

#[derive(Clone, Copy)]
pub(super) struct ShellLinks {
    pub(super) region: usize,
    pub(super) next: Option<usize>,
}

pub(super) struct OwnerLinks {
    pub(super) bodies: Vec<BodyLinks>,
    pub(super) regions: Vec<RegionLinks>,
    pub(super) shells: Vec<ShellLinks>,
}

impl OwnerLinks {
    pub(super) fn new(geometry: &Topology) -> Result<Self, CodecError> {
        let lists = geometry.child_lists();
        let region_positions = first_positions(geometry.regions.iter().map(|region| &region.id));
        let shell_positions = first_positions(geometry.shells.iter().map(|shell| &shell.id));
        let mut bodies = Vec::with_capacity(geometry.bodies.len());
        let mut regions = vec![None; geometry.regions.len()];
        let mut shells = vec![None; geometry.shells.len()];
        for (body_position, body) in geometry.bodies.iter().enumerate() {
            let owned = lists
                .complete_body_regions(&body.id)
                .ok_or_else(|| partial_owner(body.id.as_str()))?;
            let mut first_wire_shell = None;
            let mut next = None;
            for region in owned.iter().rev() {
                let position = region_positions[&region.id];
                let stated = lists
                    .complete_shells(region)
                    .ok_or_else(|| partial_owner(region.id.as_str()))?;
                let mut next_shell = None;
                for id in stated.iter().rev() {
                    let shell_position = shell_positions.get(id).copied().ok_or_else(|| {
                        CodecError::malformed(format_args!("region references missing shell {id}"))
                    })?;
                    let shell = &geometry.shells[shell_position];
                    if shell.region == region.id {
                        shells[shell_position] = Some(ShellLinks {
                            region: position,
                            next: next_shell,
                        });
                    }
                    if source_less_wire_count(shell)? != 0 {
                        first_wire_shell = Some(shell_position);
                    }
                    next_shell = Some(shell_position);
                }
                regions[position] = Some(RegionLinks {
                    body: body_position,
                    next,
                    first_shell: next_shell.ok_or_else(|| {
                        CodecError::malformed(format_args!("region {} has no shell", region.id))
                    })?,
                });
                next = Some(position);
            }
            bodies.push(BodyLinks {
                first_region: next.ok_or_else(|| {
                    CodecError::malformed(format_args!("body {} has no region", body.id))
                })?,
                first_wire_shell,
            });
        }
        Ok(Self {
            bodies,
            regions: regions
                .into_iter()
                .zip(&geometry.regions)
                .map(|(links, region)| {
                    links.ok_or_else(|| {
                        CodecError::malformed(format_args!("region {} has no body", region.id))
                    })
                })
                .collect::<Result<_, _>>()?,
            shells: shells
                .into_iter()
                .zip(&geometry.shells)
                .map(|(links, shell)| {
                    links.ok_or_else(|| {
                        if region_positions.contains_key(&shell.region) {
                            CodecError::malformed(format_args!(
                                "region does not own shell {}",
                                shell.id
                            ))
                        } else {
                            CodecError::malformed(format_args!("shell {} has no region", shell.id))
                        }
                    })
                })
                .collect::<Result<_, _>>()?,
        })
    }
}
