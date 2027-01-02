// SPDX-License-Identifier: Apache-2.0
//! One text B-rep file from the placed bodies of a document.

use std::borrow::Cow;
use std::collections::BTreeSet;

use cadmpeg_core::decode::DecodeContext;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::write::{
    output_empty, without_partial_topology, ArenaCoverage, ArenaDisposition, EncodeInput,
    ExportBody, NativeDispositions,
};
use cadmpeg_ir::display::DisplayIndex;
use cadmpeg_ir::eval::admission::EvaluationAdmission;
use cadmpeg_ir::queries::placed::placed_instances;
use cadmpeg_ir::queries::Standing;
use cadmpeg_ir::transform::Transform;
use cadmpeg_lower::edge_recovery::recover_edge_curves;
use cadmpeg_lower::placed_bodies::placed_bodies;
use cadmpeg_lower::solved_form_pcurves::with_redrawn_pcurves;

use super::reached::Reached;
use crate::loss::FreecadLossCode;

const EMPTY: &[u8] = b"CASCADE Topology V3, (c) Open Cascade\nLocations 0\nCurve2ds 0\nCurves 0\nPolygon3D 0\nPolygonOnTriangulations 0\nSurfaces 0\nTriangulations 0\nTShapes 1\nCo\n\n0101000\n*\n+1 0\n";

/// The export of the shown bodies of `input` as one text B-rep file.
///
/// # Errors
///
/// Returns a resource refusal, or the refusal of an invalid document.
pub fn plan_brep_file(
    ctx: &DecodeContext<'_>,
    input: EncodeInput<'_>,
) -> Result<ExportBody, CodecError> {
    let ir = input.ir();
    let display = DisplayIndex::of(ir);
    let (complete, mut losses) =
        match without_partial_topology(ctx, ir, "BREP", "its shells are written as a compound")? {
            Some((complete, losses)) => (Cow::Owned(complete), losses),
            None => (Cow::Borrowed(ir), Vec::new()),
        };
    let mut unstated = BTreeSet::new();
    let placed: Vec<_> = match placed_instances(&complete, &mut |_| {}) {
        Ok(instances) => {
            // The write wrapper names each record that leaves an instance open.
            let instances = instances.into_iter().map(Standing::or_as_held);
            let instances: Vec<_> = instances.collect();
            let shown = instances.iter().filter(|at| display.is_shown(at.body));
            unstated.extend(shown.filter_map(|at| at.placement.unstated()));
            let placed = instances.iter();
            placed
                .map(|at| (at.body.clone(), at.placement.or_from_origins()))
                .collect()
        }
        Err(failure) => {
            losses.push(FreecadLossCode::WriterRecordOmitted.note(format!(
                "BREP export omits the placements of the occurrences: {}",
                failure.refusal.message()
            )));
            let own = |body: &cadmpeg_ir::topology::Body| (body.id.clone(), Transform::identity());
            complete.geometry.bodies.iter().map(own).collect()
        }
    };
    for occurrence in unstated {
        losses.push(FreecadLossCode::WriterPlacementAssumed.note(format!(
            "BREP export writes {occurrence}, which states no placement, at the origin of its owner"
        )));
    }
    let mut omitted_hidden = BTreeSet::new();
    let placed = placed
        .into_iter()
        .filter(|(id, _)| {
            if display.is_shown(id) {
                true
            } else {
                omitted_hidden.insert(id.clone());
                false
            }
        })
        .collect::<Vec<_>>();
    for id in omitted_hidden {
        losses.push(
            FreecadLossCode::WriterRecordOmitted
                .note(format!("BREP export omits {id}: the body is hidden")),
        );
    }
    let recovered = recover_edge_curves(&complete, ctx)?;
    losses.extend(recovered.sampled.losses(
        |text| FreecadLossCode::EdgePcurveAgreementSampled.note(text),
        |text| FreecadLossCode::EdgePcurveSampledToBspline.note(text),
    ));
    let moved = (recovered.document.geometry.bodies.iter())
        .filter_map(|body| {
            let transform = body.transform.filter(|at| !at.is_proper_rigid())?;
            Some((body.id.clone(), transform))
        })
        .collect();
    let baked = placed_bodies(ctx, &recovered.document, "brep:writer", moved)?;
    for record in &baked.untoleranced {
        losses.push(FreecadLossCode::WriterRecordOmitted.note(format!(
            "BREP export omits {record}: the scale of its body moves its tolerance out of the \
             finite range"
        )));
    }
    let admission = EvaluationAdmission::Write(ctx);
    let (mut shaped, _) = with_redrawn_pcurves(admission, baked.document)?;
    losses.extend(Reached::of(admission, &shaped)?.state(&mut shaped));
    let written =
        super::topology::placed_bodies(&super::topology::Source::new(ctx, &shaped), &placed)?;
    let bytes = match written {
        Some(written) => {
            for member in &written.omitted {
                losses.push(FreecadLossCode::WriterRecordOmitted.note(format!(
                    "BREP export omits {}: {}",
                    member.id, member.reason
                )));
            }
            for face in &written.untrimmed {
                losses.push(FreecadLossCode::WriterRecordOmitted.note(format!(
                    "BREP export leaves {face} untrimmed: its boundary does not close in the \
                     parameters of its surface"
                )));
            }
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

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};
    use cadmpeg_ir::codec::write::EncodeInput;

    use super::plan_brep_file;
    use crate::loss::FreecadLossCode;

    #[test]
    fn hidden_body_omission_names_its_id() {
        let mut ir = cadmpeg_ir::examples::unit_cube().unwrap();
        let body_id = ir.geometry.bodies[0].id.clone();
        ir.geometry.bodies[0].visible = Some(false);
        let arena = DecodeArena::new();
        let (ctx, _) =
            DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).expect("context");
        let export = plan_brep_file(&ctx, EncodeInput::new(&ir, None)).expect("export");
        assert!(export.losses.iter().any(|note| {
            note.code == FreecadLossCode::WriterRecordOmitted.note("").code
                && note.message.contains(body_id.as_str())
        }));
    }
}
