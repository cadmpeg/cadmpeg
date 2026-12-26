// SPDX-License-Identifier: Apache-2.0

use super::*;
use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::topology::IncreasingParameterInterval;

fn sampled(target: [f64; 3], source: [f64; 3]) -> Class25SourceRelation {
    Class25SourceRelation::Sampled {
        range: IncreasingParameterInterval::new([
            source[0].min(source[2]),
            source[0].max(source[2]),
        ])
        .expect("finite fixture interval"),
        samples: Box::new(
            json::from_value(cadmpeg_core::json!({
                "target": target,
                "source": source,
            }))
            .expect("monotone paired samples"),
        ),
    }
}

#[test]
fn sampled_identity_preserves_interior_stations_across_parameter_scales() {
    for scale in [1.0_f64, 1.0e3, 1.0e7, 1.0e12] {
        let target = [-scale, 0.0, scale];
        let source = target.map(|t| t.next_up().next_up().next_up());
        let relation = sampled(target, source);
        for axis in [0, 1] {
            for t in [-scale / 2.0, scale / 2.0] {
                assert_eq!(map_parameter(&relation, axis, t), Some(t));
            }
        }
    }
}
