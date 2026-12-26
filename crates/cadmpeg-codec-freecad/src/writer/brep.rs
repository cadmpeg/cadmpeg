// SPDX-License-Identifier: Apache-2.0
//! One text B-rep file from the placed bodies of a document.

use std::borrow::Cow;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    output_empty, without_partial_topology, ArenaCoverage, ArenaDisposition, EncodeInput,
    ExportBody, NativeDispositions,
};
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::transform::Transform;

use crate::loss::FreecadLossCode;

const EMPTY: &[u8] = b"CASCADE Topology V3, (c) Open Cascade\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nCo\n\n0101000\n*\n+1 0\n";

pub(crate) fn plan(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
) -> Result<ExportBody, CodecError> {
    let ir = input.ir;
    let display = DisplayIndex::of(ir);
    let (complete, mut losses) =
        match without_partial_topology(ctx, ir, "BREP", "its shells are written as a compound")? {
            Some((complete, losses)) => (Cow::Owned(complete), losses),
            None => (Cow::Borrowed(ir), Vec::new()),
        };
    let placed = match cadmpeg_ir::products::placed::placements(&complete) {
        Ok(placements) => placements.bodies,
        Err(reason) => {
            losses.push(FreecadLossCode::WriterRecordOmitted.note(format!(
                "BREP export omits the placements of the occurrences: {}",
                reason.message()
            )));
            let own = |body: &cadmpeg_ir::topology::Body| (body.id.clone(), Transform::identity());
            complete.geometry.bodies.iter().map(own).collect()
        }
    };
    let placed = placed
        .into_iter()
        .filter(|(id, _)| display.is_shown(id))
        .collect::<Vec<_>>();
    let solved = cadmpeg_ir::codec::write::solved_carriers::solved(ctx, &complete);
    let (closed, assumed) = super::closed_faces::closed(&solved);
    let (images, refused) = super::images::images(ctx, &closed);
    losses.extend(refused.into_iter().map(|(face, reason)| {
        FreecadLossCode::WriterRecordOmitted.note(format!(
            "BREP export omits the parameter curves of {face}: {reason}"
        ))
    }));
    let written = super::topology::placed_bodies(
        &super::topology::index(&closed, &assumed),
        &images,
        &closed,
        &placed,
    )?;
    let bytes = match written {
        Some(written) => {
            for member in &written.omitted {
                losses.push(FreecadLossCode::WriterRecordOmitted.note(format!(
                    "BREP export omits {}: {}",
                    member.id, member.reason
                )));
            }
            losses.extend(
                written
                    .assumed
                    .into_iter()
                    .map(|message| FreecadLossCode::WriterIntervalAssumed.note(message)),
            );
            written.bytes
        }
        None => {
            losses.push(output_empty(
                "the BREP file is written with no shape: the document shows no body this writer \
                 encodes",
            ));
            EMPTY.to_vec()
        }
    };
    let mut coverage = super::synthesis::omitted_coverage();
    for arena in [
        &mut coverage.bodies,
        &mut coverage.regions,
        &mut coverage.shells,
        &mut coverage.faces,
        &mut coverage.loops,
        &mut coverage.coedges,
        &mut coverage.edges,
        &mut coverage.vertices,
        &mut coverage.points,
        &mut coverage.surfaces,
        &mut coverage.curves,
        &mut coverage.product_definitions,
        &mut coverage.occurrences,
    ] {
        *arena = ArenaDisposition::Reported;
    }
    let mut body = ExportBody::synthesized(
        bytes,
        ir,
        ArenaCoverage::Declared(coverage),
        NativeDispositions::dropped("a BREP file holds no native records"),
    );
    body.losses = losses;
    Ok(body)
}
