// SPDX-License-Identifier: Apache-2.0
//! The rules on the start wall of a thin wall.

use super::*;
use cadmpeg_ir::design::options::{Thickness, ThinWall, WallSide};

#[test]
fn a_thin_wall_states_a_start_wall_only_on_a_two_sided_extrude() {
    let wall = |side| Thickness::OneSide {
        value: Some(Dimension::Literal(positive(1.0))),
        side: Some(side),
    };
    let thin = |e: &mut Extrude, span| {
        e.span = Some(span);
        e.output.body = Some(BodyForm::Thin(ThinWall {
            start: Some(wall(WallSide::Native(cadmpeg_core::nonblank_literal!(
                "side"
            )))),
            ..ThinWall::new(wall(WallSide::Native(cadmpeg_core::nonblank_literal!(
                "side"
            ))))
        }));
    };
    let amount = |value| Box::new(Limit::Amount(Dimension::Literal(length(value))));
    assert_no_design_finding(&extruding(|e| {
        thin(
            e,
            Span::Between {
                start: amount(3.0),
                end: amount(5.0),
            },
        );
    }));
    for span in [
        Span::Between {
            start: Box::new(Limit::AtOrigin),
            end: amount(5.0),
        },
        Span::Symmetric {
            amount: Some(Dimension::Literal(length(2.0))),
            measure: None,
            limit: None,
        },
    ] {
        assert_finding(
            &extruding(|e| thin(e, span)),
            "design.thinwall-start-occurs-only-two-sided-extrude",
        );
    }
}
