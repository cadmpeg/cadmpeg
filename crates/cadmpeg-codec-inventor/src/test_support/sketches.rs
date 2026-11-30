// SPDX-License-Identifier: Apache-2.0
//! A sketch read beside the arena copies of it.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::sketches::{Sketch, SketchConstraint, SketchEntity};

use crate::design::ReadParameter;
use crate::sketch::{read, SketchInventory, SketchProjection};

pub(crate) struct Projected {
    pub(crate) read: SketchProjection,
    pub(crate) sketches: Vec<Sketch>,
    pub(crate) entities: Vec<SketchEntity>,
    pub(crate) constraints: Vec<SketchConstraint>,
}

impl std::ops::Deref for Projected {
    type Target = SketchProjection;

    fn deref(&self) -> &SketchProjection {
        &self.read
    }
}

pub(crate) fn project(
    ctx: &DecodeContext<'_>,
    inventory: &SketchInventory,
    parameters: &[ReadParameter],
) -> Result<Projected, CodecError> {
    let read = crate::sketch::project(ctx, inventory, parameters)?;
    Ok(Projected {
        sketches: read
            .reads
            .sketches
            .iter()
            .map(|sketch| read::arena_sketch(sketch, &[]))
            .collect::<Result<_, _>>()?,
        entities: read
            .reads
            .entities
            .iter()
            .filter_map(read::arena_entity)
            .collect(),
        constraints: read
            .relations
            .iter()
            .filter_map(read::arena_constraint)
            .collect(),
        read,
    })
}

/// The reads that the arena entities copy.
pub(crate) fn entities(copies: &[SketchEntity]) -> &'static [read::ReadEntity] {
    Box::leak(copies.iter().map(read::entity_read).collect())
}

/// The read that the arena sketch copies.
pub(crate) fn sketch(copy: &Sketch) -> &'static read::ReadSketch {
    Box::leak(Box::new(read::sketch_read(copy)))
}
