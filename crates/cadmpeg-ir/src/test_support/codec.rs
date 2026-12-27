// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `codec` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::codec::{ContentDigest, DecodeBody, DecodeResult, Decoded};
use crate::report::loss::LossNote;
use crate::source_fidelity::SourceFidelity;
use crate::CadIr;
use cadmpeg_core::decode::{DecodeContext, DecodeDepth, DecodePolicy};
use cadmpeg_core::serde_erase::json;

pub fn decoded(ir: CadIr) -> Decoded {
    Decoded {
        ir,
        body: DecodeBody::new(crate::report::decode::DecodeTransfer::at(
            cadmpeg_core::decode::DecodeDepth::Design,
            true,
        )),
        source_fidelity: SourceFidelity::new(crate::hash::digest::Sha256Digest::digest(
            b"test source",
        )),
    }
}

pub fn decode_result(ir: CadIr) -> DecodeResult {
    DecodeResult::new(
        decoded(ir),
        crate::format_id!("test"),
        DecodeDepth::Design,
        &DecodePolicy::default(),
    )
    .unwrap()
}

pub fn deep_line() -> crate::geometry::SolvedCurveGeometry {
    use crate::geometry::analytic::LineCurve;
    use crate::geometry::{PlacedCurve, SolvedCurveGeometry};
    use crate::math::{Point3, Vector3};
    let line = LineCurve::try_new(Point3::new(0.0, 0.0, 0.0), Vector3::new(1.0, 0.0, 0.0)).unwrap();
    (0..crate::bounds::MAX_DOCUMENT_DEPTH).fold(SolvedCurveGeometry::Line(line), |basis, _| {
        SolvedCurveGeometry::Transformed(
            PlacedCurve::try_new(Box::new(basis), crate::transform::Transform::identity()).unwrap(),
        )
    })
}

pub fn add_procedural_curve(
    ir: &mut CadIr,
    key: &str,
    pcurve: Option<crate::geometry::pcurve::PcurveGeometry>,
    cache: Option<crate::geometry::SolvedCurveGeometry>,
) {
    use crate::geometry::intersection_curves::{IntcurveSupportContext, IntcurveSupportSide};
    use crate::geometry::procedural_curves::{ProceduralCurveDefinition, SupportPcurve};
    use crate::geometry::{Curve, CurveGeometry, ProceduralCurve};
    use crate::ids::{CurveId, ProceduralCurveId};
    let construction = ProceduralCurveId::mint(format!("test:model:construction#{key}")).unwrap();
    let side = |pcurve: Option<crate::geometry::pcurve::PcurveGeometry>| IntcurveSupportSide {
        surface: None,
        pcurve: pcurve.map(SupportPcurve::from),
    };
    let context = IntcurveSupportContext::try_new(
        [side(pcurve), side(None)],
        [0.0, 1.0],
        [Vec::new(), Vec::new(), Vec::new()],
    )
    .unwrap();
    ir.geometry.procedural_curves.push(ProceduralCurve::new(
        construction.clone(),
        ProceduralCurveDefinition::Intersection {
            context,
            asm: None,
            cache: None,
        },
    ));
    ir.geometry.curves.push(Curve {
        parameter_range: None,
        id: CurveId::mint(format!("test:model:curve#{key}")).unwrap(),
        geometry: CurveGeometry::Procedural {
            construction,
            cache,
        },
        source_object: None,
    });
}

pub fn given_up(ir: CadIr) -> (DecodeResult, Vec<LossNote>) {
    let mut omitted = decode_result(ir.clone());
    let mut result = decode_result(ir);
    let arena = cadmpeg_core::decode::DecodeArena::new();
    let (ctx, _) = DecodeContext::from_root_bytes(&[], &arena, &DecodePolicy::service()).unwrap();
    for (result, digest) in [
        (&mut result, ContentDigest::Record),
        (&mut omitted, ContentDigest::Omit),
    ] {
        result
            .record_content_digest(&ctx, crate::format_id!("test"), digest)
            .expect("a record past the bound does not refuse the decode");
    }
    assert_same_give_ups(&result, &omitted);
    let undecoded = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.code == crate::unknown::part::record_undecoded_kind())
        .cloned()
        .collect();
    (result, undecoded)
}

pub fn assert_same_give_ups(recorded: &DecodeResult, omitted: &DecodeResult) {
    assert_eq!(
        json::to_string(omitted.ir()).unwrap(),
        json::to_string(recorded.ir()).unwrap()
    );
    assert_eq!(
        format!("{:?}", omitted.report()),
        format!("{:?}", recorded.report())
    );
    assert!(recorded.source_fidelity().content_digest.is_some());
    assert_eq!(omitted.source_fidelity().content_digest, None);
    let mut fidelity = recorded.source_fidelity().clone();
    fidelity.content_digest = None;
    assert_eq!(omitted.source_fidelity(), &fidelity);
}
