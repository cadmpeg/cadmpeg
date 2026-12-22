// SPDX-License-Identifier: Apache-2.0
//! Bare dimension displays whose feature holds a scalar of the dimension's
//! class under the dimension's name take that scalar's stored value.

use super::decode;
use crate::loss::SldprtLossCode;
use cadmpeg_core::text::NonBlankString;
use cadmpeg_ir::design::parameter::{ParameterOwner, ParameterValue};

/// Relative tolerance within which a parameter's millimetres are a scalar's
/// metres.
const EPS_VALUE: f64 = 1.0e-9;

/// In each part the decoder's parameter of the sketch dimension `D1` gives a
/// length kind and no stored value, and the sketch feature holds a length
/// scalar under `D1` that the display shows: the dimension's value is that
/// scalar's metres in millimetres, and no note names the display's rounded
/// number or an unread class.
#[test]
fn a_displayed_length_takes_the_length_scalar_under_its_name() {
    let root = concat!(env!("CARGO_MANIFEST_DIR"), "/../../corpus/");
    for (file, sketch) in [
        ("sldprt/Pair1/plane_front_blind.SLDPRT", "Sketch1"),
        ("sldprt/Pair1/plane_front_flip.SLDPRT", "Sketch1"),
        ("sldprt/Pair1/plane_right_blind.SLDPRT", "Sketch1"),
        ("sldprt/Pair1/plane_top_blind.SLDPRT", "Sketch1"),
        ("sldprt/Pair2/extrude_start_offset_pos.SLDPRT", "Sketch1"),
        ("sldprt/Pair2/extrude_start_offset_flip.SLDPRT", "Sketch1"),
        (
            "nist-pmi/sldprt/nist_ftc_06_asme1_rd_sw1802.SLDPRT",
            "Sketch2",
        ),
    ] {
        let result = decode(std::fs::read(format!("{root}{file}")).expect("read the corpus file"));
        for code in [
            SldprtLossCode::DesignParameterDisplayRounded,
            SldprtLossCode::DesignParameterClassUnread,
        ] {
            assert!(
                !result
                    .report()
                    .losses
                    .iter()
                    .any(|note| note.code == code.kind()),
                "{file}: {:#?}",
                result.report().losses
            );
        }
        let design = &result.ir().design;
        let feature = design
            .features
            .iter()
            .find(|feature| feature.name.as_deref() == Some(sketch))
            .unwrap_or_else(|| panic!("{file}: the sketch feature"));
        let history = feature
            .native_ref
            .as_ref()
            .unwrap_or_else(|| panic!("{file}: the sketch's history feature"))
            .as_str();
        let owner = ParameterOwner::Feature(feature.id.clone());
        let parameter = design
            .parameters
            .iter()
            .find(|parameter| {
                parameter.owner.as_ref() == Some(&owner)
                    && parameter.name.as_ref().map(NonBlankString::as_str) == Some("D1")
            })
            .unwrap_or_else(|| panic!("{file}: the D1 parameter"));
        let Some(ParameterValue::Number(millimetres)) = parameter.value else {
            panic!("{file}: the D1 value: {parameter:#?}");
        };
        let native = crate::test_support::native::load_under(
            result
                .ir()
                .native
                .namespace_any("sldprt")
                .expect("native records"),
            cadmpeg_core::decode::ResourceLimits::default(),
            result.ir().tolerances.linear,
        )
        .unwrap();
        let stored = native
            .feature_input_lanes
            .iter()
            .flat_map(|lane| {
                lane.scalars.iter().filter(move |scalar| {
                    scalar.feature_ref.as_deref() == Some(history)
                        && lane
                            .names
                            .iter()
                            .any(|name| name.id == scalar.name && name.value == "D1")
                })
            })
            .filter_map(|scalar| scalar.value)
            .map(|metres| metres.get() * 1000.0)
            .collect::<Vec<_>>();
        assert!(
            stored.iter().any(|scalar| {
                (scalar - millimetres.get()).abs() <= EPS_VALUE * scalar.abs().max(1.0)
            }),
            "{file}: {} mm against the scalars {stored:?}",
            millimetres.get()
        );
    }
}
