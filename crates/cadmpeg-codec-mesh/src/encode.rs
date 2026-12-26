// SPDX-License-Identifier: Apache-2.0
//! Mesh-file synthesis from neutral IR.

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    output_empty, ArenaCoverage, ArenaDisposition, ArenaDispositions, DesignArenaDispositions,
    EncodeInput, ExportBody, NativeDispositions, ProcessArenaDispositions,
};

use crate::collect::{collect, Collected};
use crate::dialect::MeshFormat;
use crate::write;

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
        design: DesignArenaDispositions::uniform(Omitted),
        process: ProcessArenaDispositions::uniform(Omitted),
    }
};

pub(crate) fn encode(
    format: MeshFormat,
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
    row: usize,
) -> Result<ExportBody, CodecError> {
    let Collected { meshes, mut losses } = collect(ctx, input.ir)?;
    if meshes.is_empty() {
        losses.push(output_empty("the document shows no surface to mesh"));
    }
    let bytes = match format {
        MeshFormat::Stl if row == 1 => write::stl_ascii(&meshes),
        MeshFormat::Stl => write::stl_binary(&meshes)?,
        MeshFormat::Obj => write::obj(&meshes),
        MeshFormat::ThreeMf => write::threemf(&meshes)?,
        MeshFormat::Ply => write::ply(&meshes)?,
        MeshFormat::Off => write::off(&meshes),
        MeshFormat::Gltf | MeshFormat::Collada => {
            return Err(CodecError::NotImplemented(
                "the format is read only".to_owned(),
            ))
        }
    };
    let mut body = ExportBody::synthesized(
        bytes,
        input.ir,
        ArenaCoverage::Declared(COVERAGE),
        NativeDispositions::dropped("a mesh file holds no native records"),
    );
    body.losses = losses;
    Ok(body)
}
