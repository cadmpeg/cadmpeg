// SPDX-License-Identifier: Apache-2.0
//! A `TOLERANCE_VALUE` that stores its upper deviation as `lower_bound`
//! states its deviations in order, and is written in order.

use cadmpeg_ir::design::parameter::Tolerance;
use cadmpeg_ir::pmi::PmiDefinition;
use cadmpeg_ir::CadIr;

use crate::export::write_step;
use crate::parse::Value;
use crate::test_support::exchange::decode_inline;
use crate::{StepSchema, StepWriteOptions};

const EPS_DEVIATION: f64 = 1.0e-12;

fn plus_minus(lower_bound: &str, upper_bound: &str) -> String {
    format!(
        "#1=(LENGTH_UNIT() NAMED_UNIT(*) SI_UNIT(.MILLI.,.METRE.));
#5=PRODUCT_DEFINITION_SHAPE('PMI shape','',#99);
#6=SHAPE_ASPECT('feature','',#5,.T.);
#10=DIMENSIONAL_SIZE(#6,'diameter');
#11=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({lower_bound}),#1);
#12=LENGTH_MEASURE_WITH_UNIT(LENGTH_MEASURE({upper_bound}),#1);
#13=TOLERANCE_VALUE(#11,#12);
#14=PLUS_MINUS_TOLERANCE(#13,#10);
#99=UNRESOLVED_PRODUCT();"
    )
}

fn deviations(ir: &CadIr) -> [f64; 2] {
    ir.model
        .pmi
        .iter()
        .find_map(|annotation| match &annotation.definition {
            PmiDefinition::Dimension(dimension) => match &dimension.tolerance {
                Some(Tolerance::Deviations(deviations)) => {
                    Some([deviations.lower.get(), deviations.upper.get()])
                }
                other => panic!("deviations: {other:?}"),
            },
            _ => None,
        })
        .expect("dimension annotation")
}

/// ISO 10303-47 `tolerance_value` WR1: `upper_bound` exceeds `lower_bound`.
#[test]
fn deviations_stored_upper_first_are_stated_and_written_in_order() {
    for (lower_bound, upper_bound) in [("0.1", "-0.1"), ("-0.1", "0.1")] {
        let result = decode_inline(&plus_minus(lower_bound, upper_bound));
        let [lower, upper] = deviations(result.ir());
        assert!((lower + 0.1).abs() < EPS_DEVIATION, "{lower}");
        assert!((upper - 0.1).abs() < EPS_DEVIATION, "{upper}");

        let mut output = Vec::new();
        write_step(
            result.ir(),
            &mut output,
            StepSchema::Ap242Edition3,
            &StepWriteOptions::default(),
        )
        .expect("write the tolerance");
        let text = String::from_utf8(output).expect("STEP text");
        let (exchange, _) =
            crate::test_support::with_service_context(text.as_bytes(), crate::parse::parse_inner)
                .expect("parse");
        let written = exchange.entities("TOLERANCE_VALUE").map(|(_, value)| {
            let bounds = value.partials.first().parameters.iter();
            let bounds = bounds.map(|bound| {
                let Value::Reference(bound) = bound else {
                    panic!("{bound:?}")
                };
                let measure = &exchange.records()[bound].partials.first().parameters[0];
                match measure {
                    Value::Typed(_, value) => match **value {
                        Value::Real(value) => value.get(),
                        ref value => panic!("{value:?}"),
                    },
                    value => panic!("{value:?}"),
                }
            });
            bounds.collect::<Vec<_>>()
        });
        assert_eq!(written.collect::<Vec<_>>(), [[-0.1, 0.1]]);
    }
}
