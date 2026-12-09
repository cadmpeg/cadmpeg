// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::shared::{Limit, Span};
use cadmpeg_ir::design::options::Boolean;
use cadmpeg_ir::design::parameter::ParameterValue;
use cadmpeg_ir::design::selection::{PickTarget, Picks};

#[test]
fn pair5_revolve_operands() {
    let mut directions = Vec::new();
    for file in ["revolve_90_default.SLDPRT", "revolve_90_flipped.SLDPRT"] {
        let path = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../corpus/sldprt/Pair5")
            .join(file);
        let result = super::decode(std::fs::read(path).unwrap());
        let design = &result.ir().design;
        let revolves = design
            .features
            .iter()
            .filter_map(|feature| {
                if let FeatureOperation::Revolve(value) = &feature.definition.operation {
                    Some(value)
                } else {
                    None
                }
            })
            .collect::<Vec<_>>();
        assert_eq!(revolves.len(), 1);
        let revolve = revolves[0];
        let Picks::Named(picks) = &revolve.profile.picks else {
            panic!("resolved profile");
        };
        let [pick] = picks.as_slice() else {
            panic!("one profile");
        };
        let PickTarget::Sketch(sketch) = &pick.target else {
            panic!("sketch profile");
        };
        assert!(design.sketches.iter().any(|value| &value.id == sketch));
        let axis = revolve.axis.as_ref().expect("axis");
        assert_eq!(axis.inputs.len(), 1);
        let axis = axis.resolved.as_ref().expect("placed axis");
        let origin = axis.origin.get();
        assert!(origin.x.abs() < 1e-5 && origin.z.abs() < 1e-5);
        let direction = axis.direction.as_raw();
        assert!(direction.x.abs() < 1e-9 && direction.z.abs() < 1e-9);
        assert!((direction.y.abs() - 1.0).abs() < 1e-9);
        directions.push(direction.y);
        let Some(Span::Between { start, end }) = &revolve.span else {
            panic!("angle span");
        };
        assert!(matches!(**start, Limit::AtOrigin));
        let Limit::Amount(Dimension::Parameter(id)) = &**end else {
            panic!("angle parameter");
        };
        let parameter = design
            .parameters
            .iter()
            .find(|value| &value.id == id)
            .unwrap();
        let Some(ParameterValue::Number(angle)) = parameter.value.as_ref() else {
            panic!("angle value");
        };
        assert!((angle.get() - std::f64::consts::FRAC_PI_2).abs() < 1e-9);
        assert_eq!(revolve.output.boolean, Some(Boolean::NewBody));
        // The part's only body-making member states its Boolean, so the design
        // leaves no operand of a revolve unread.
        assert!(!result.report().losses.iter().any(|loss| loss.code
            == crate::loss::SldprtLossCode::DesignOperandUnread.kind()
            && loss.message.contains("Revolve1")));
    }
    assert!(directions[0] * directions[1] < 0.0);
}
