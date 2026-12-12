// SPDX-License-Identifier: Apache-2.0
//! ASSEMBLY, INSTANCE, and TRANSFORM records of one transmit stream.
//!
//! The records state a [`PartStructure`] in the base field lists that
//! `crate::xt::transfer::assembly` reads. Each ASSEMBLY heads its INSTANCE
//! chain by `sub_instance`, and each INSTANCE links the next one by
//! `next_in_part`. Each placed part names its first INSTANCE by
//! `ref_instance`, and the INSTANCEs of one part link by `next_of_part` and
//! `prev_of_part`. A placement other than the identity states a TRANSFORM
//! that its INSTANCE owns.

use std::collections::BTreeMap;

use cadmpeg_core::CodecError;
use cadmpeg_ir::ids::BodyId;

use super::{metres, node, Sink, Sources};
use crate::records::node_type as kind;
use crate::xt::encode::parts::{PartStructure, PartTarget};

/// The null real of an absent TRANSFORM perspective vector.
const NULL_REAL: f64 = crate::xt::driver::MISSING_TOLERANCE;

/// The INSTANCE `type` of a positive instance.
const POSITIVE_INSTANCE: u8 = 1;

/// The ASSEMBLY `type` of a collective assembly.
const COLLECTIVE_ASSEMBLY: u8 = 1;

/// The ASSEMBLY `state` of a checked assembly.
const CHECKED_ASSEMBLY: u8 = 1;

/// The TRANSFORM `flag` word, which states no classification bit.
const UNCLASSIFIED_TRANSFORM: u32 = 0;

/// The XMT indices of one part structure.
#[derive(Default)]
pub(super) struct PartIndices {
    /// ASSEMBLY identity by structure index.
    assemblies: Vec<u32>,
    /// INSTANCE identities by ASSEMBLY, in chain order.
    instances: Vec<Vec<u32>>,
    /// TRANSFORM identities by ASSEMBLY and INSTANCE.
    transforms: Vec<Vec<Option<u32>>>,
    /// The INSTANCEs that place each part, in stream order.
    of_part: BTreeMap<PartTarget, Vec<u32>>,
}

impl PartIndices {
    /// The first INSTANCE that places one BODY, or the null index.
    pub(super) fn body_instance(&self, body: &BodyId) -> u32 {
        self.first_of(&PartTarget::Body(body.clone()))
    }

    fn first_of(&self, part: &PartTarget) -> u32 {
        self.of_part
            .get(part)
            .and_then(|instances| instances.first())
            .copied()
            .unwrap_or(1)
    }

    /// The INSTANCEs before and after `instance` among those placing `part`.
    fn neighbours_of_part(&self, part: &PartTarget, instance: u32) -> (u32, u32) {
        let Some(instances) = self.of_part.get(part) else {
            return (1, 1);
        };
        let Some(position) = instances.iter().position(|item| *item == instance) else {
            return (1, 1);
        };
        let previous = position
            .checked_sub(1)
            .and_then(|index| instances.get(index))
            .copied()
            .unwrap_or(1);
        let next = instances.get(position + 1).copied().unwrap_or(1);
        (previous, next)
    }
}

/// Assign the XMT indices of every part record.
pub(super) fn allocate(sources: &mut Sources<'_>) -> Result<(), CodecError> {
    let parts: &PartStructure = sources.parts;
    let mut indices = PartIndices::default();
    for assembly in &parts.assemblies {
        indices.assemblies.push(sources.take()?);
        let mut instances = Vec::with_capacity(assembly.instances.len());
        let mut transforms = Vec::with_capacity(assembly.instances.len());
        for instance in &assembly.instances {
            let xmt = sources.take()?;
            instances.push(xmt);
            indices
                .of_part
                .entry(instance.part.clone())
                .or_default()
                .push(xmt);
            transforms.push(match instance.placement {
                Some(_) => Some(sources.take()?),
                None => None,
            });
        }
        indices.instances.push(instances);
        indices.transforms.push(transforms);
    }
    sources.parts_indices = indices;
    Ok(())
}

/// Write every ASSEMBLY, INSTANCE, and TRANSFORM record.
pub(super) fn write(out: &mut Sink, sources: &Sources<'_>) -> Result<(), CodecError> {
    let highest = sources
        .indices
        .next
        .checked_sub(1)
        .ok_or_else(|| CodecError::malformed("XT transmit stream holds no node identity"))?;
    let indices = &sources.parts_indices;
    for (index, assembly) in sources.parts.assemblies.iter().enumerate() {
        let xmt = assembly_xmt(indices, index)?;
        let chain = &indices.instances[index];
        node(out, kind::ASSEMBLY, xmt, |f| {
            f.u32(highest);
            for _ in 0..7 {
                f.ptr(1)?;
            }
            f.real(sources.profile.body_resolution_size);
            f.real(sources.profile.body_linear_resolution);
            f.ptr(indices.first_of(&PartTarget::Assembly(index)))?;
            f.ptr(1)?;
            f.ptr(1)?;
            f.byte(CHECKED_ASSEMBLY);
            f.ptr(1)?;
            f.byte(COLLECTIVE_ASSEMBLY);
            f.ptr(chain.first().copied().unwrap_or(1))
        })?;
        for (position, instance) in assembly.instances.iter().enumerate() {
            let instance_xmt = chain[position];
            let part = match &instance.part {
                PartTarget::Body(body) => {
                    sources.indices.bodies.get(body).copied().ok_or_else(|| {
                        CodecError::malformed("XT INSTANCE places an unwritten body")
                    })?
                }
                PartTarget::Assembly(target) => assembly_xmt(indices, *target)?,
            };
            let transform = indices.transforms[index][position];
            let next_in_part = chain.get(position + 1).copied().unwrap_or(1);
            let previous_in_part = position
                .checked_sub(1)
                .map_or(1, |previous| chain[previous]);
            let (previous_of_part, next_of_part) =
                indices.neighbours_of_part(&instance.part, instance_xmt);
            node(out, kind::INSTANCE, instance_xmt, |f| {
                f.u32(instance_xmt);
                f.ptr(1)?;
                f.byte(POSITIVE_INSTANCE);
                f.ptr(part)?;
                f.ptr(transform.unwrap_or(1))?;
                f.ptr(xmt)?;
                f.ptr(next_in_part)?;
                f.ptr(previous_in_part)?;
                f.ptr(next_of_part)?;
                f.ptr(previous_of_part)
            })?;
            if let (Some(transform), Some(placement)) = (transform, instance.placement) {
                node(out, kind::TRANSFORM, transform, |f| {
                    f.u32(transform);
                    f.ptr(instance_xmt)?;
                    f.ptr(1)?;
                    f.ptr(1)?;
                    for value in placement.rotation {
                        f.real(value);
                    }
                    f.vector(
                        placement
                            .translation
                            .map(|value| metres(value, sources.profile)),
                    );
                    f.real(placement.scale);
                    f.u32(UNCLASSIFIED_TRANSFORM);
                    f.vector([NULL_REAL; 3]);
                    Ok(())
                })?;
            }
        }
    }
    Ok(())
}

fn assembly_xmt(indices: &PartIndices, index: usize) -> Result<u32, CodecError> {
    indices
        .assemblies
        .get(index)
        .copied()
        .ok_or_else(|| CodecError::malformed("XT INSTANCE places an unwritten assembly"))
}
