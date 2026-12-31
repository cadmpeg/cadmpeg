// SPDX-License-Identifier: Apache-2.0
//! Mesh-file synthesis from neutral IR.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    output_empty, ArenaCoverage, ArenaDisposition, ArenaDispositions, DesignArenaDispositions,
    EncodeInput, ExportBody, NativeDispositions, ProcessArenaDispositions,
};

use crate::collect::{collect, Collected};
use crate::mesh::Mesh;

const COVERAGE: ArenaDispositions = {
    use ArenaDisposition::{Omitted, Reported, Written};
    ArenaDispositions {
        bodies: Written,
        regions: Written,
        shells: Written,
        faces: Written,
        loops: Written,
        coedges: Written,
        edges: Written,
        vertices: Written,
        points: Written,
        surfaces: Written,
        curves: Written,
        subds: Omitted,
        pcurves: Written,
        procedural_surfaces: Written,
        procedural_curves: Written,
        assets: Omitted,
        product_definitions: Reported,
        occurrences: Reported,
        drawings: Omitted,
        tessellations: Reported,
        appearances: Omitted,
        appearance_bindings: Omitted,
        attributes: Omitted,
        pmi: Omitted,
        presentation_layers: Omitted,
        physical_materials: Omitted,
        mass_properties: Omitted,
        rigid_bodies: Omitted,
        colliders: Omitted,
        articulations: Omitted,
        physics_scenes: Omitted,
        solver_settings: Omitted,
        declared_measures: Omitted,
        point_clouds: Omitted,
        saved_views: Omitted,
        design: DesignArenaDispositions::uniform(Omitted),
        process: ProcessArenaDispositions::uniform(Omitted),
    }
};

/// The export of the shown meshes of `input`, whose bytes `write` states.
///
/// # Errors
///
/// Returns a resource refusal, or the refusal of `write`.
pub fn encode(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    write: impl FnOnce(&[Mesh]) -> Result<Vec<u8>, CodecError>,
) -> Result<ExportBody, CodecError> {
    let Collected { meshes, mut losses } = collect(ctx, input.ir())?;
    if meshes.is_empty() {
        losses.push(output_empty("the document shows no surface to mesh"));
    }
    let mut body = ExportBody::synthesized(
        write(&meshes)?,
        input.ir(),
        ArenaCoverage::Declared(COVERAGE),
        NativeDispositions::dropped("a mesh file holds no native records"),
    );
    body.losses = losses;
    Ok(body)
}
