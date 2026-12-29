// SPDX-License-Identifier: Apache-2.0
//! Semantic writer tests.

use crate::test_support::container::sldprt_with_body;
use crate::test_support::parasolid::triangle_body;

use crate::test_support::decode_bytes;
use crate::test_support::design::assert_native;
use crate::test_support::history::with_history;

fn curve<'a>(
    ir: &'a cadmpeg_ir::CadIr,
    name: &str,
) -> &'a cadmpeg_ir::design::ops::surface::CurveDefinition {
    use cadmpeg_ir::design::feature::FeatureOperation;
    let feature = ir
        .design
        .features
        .iter()
        .find(|feature| feature.name.as_deref() == Some(name))
        .unwrap();
    let FeatureOperation::Curve(curve) = &feature.definition.operation else {
        panic!("{name}: curve")
    };
    &curve.definition
}

#[test]
fn decode_reads_native_axis_helix() {
    use cadmpeg_ir::design::{
        dimension::Dimension,
        ops::{
            surface::CurveDefinition,
            swept::{HelixLaw, HelixShape},
        },
    };
    let source = with_history(sldprt_with_body(&triangle_body()), r#"<Keywords><Feature Name="Helix/Spiral1" Type="Helix/Spiral" id="30"><Dimension Name="D3">3200</Dimension><Dimension Name="D4">12800</Dimension><Dimension Name="D5">0.25</Dimension><Dimension Name="D7">0°</Dimension></Feature></Keywords>"#
            .as_bytes(), &[("moHelix_c", "Helix/Spiral1", 30)]);
    let decoded = decode_bytes(source);
    let CurveDefinition::Helix(helix) = curve(decoded.ir(), "Helix/Spiral1") else {
        panic!("helix")
    };
    assert!(matches!(
        &helix.shape,
        HelixShape::Helix {
            law: Some(HelixLaw::PitchTurns {
                pitch: Some(Dimension::Parameter(_)),
                turns: Some(Dimension::Parameter(_))
            }),
            ..
        }
    ));
    assert_native(
        decoded.ir(),
        "Helix/Spiral1",
        &[],
        &[
            ("D3", "3200"),
            ("D4", "12800"),
            ("D5", "0.25"),
            ("D7", "0°"),
        ],
    );
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::SldprtLossCode::DesignOperandUnread.kind()));
    let findings = cadmpeg_check::validate::validate_neutral(decoded.ir())
        .unwrap()
        .findings;
    assert!(findings.is_empty(), "{findings:#?}");
}
