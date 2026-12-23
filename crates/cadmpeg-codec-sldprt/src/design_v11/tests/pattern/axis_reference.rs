// SPDX-License-Identifier: Apache-2.0
//! What the axis reference of a circular pattern names.

use super::*;

/// An axis reference that the walk resolves to a datum picks the datum. A
/// datum that the document does not hold leaves the native reference.
#[test]
fn a_circular_axis_picks_the_datum_that_its_reference_names() {
    // Feature 8 is the datum plane where `plane_source` holds, else a sketch.
    for (source, plane_source, known) in [(8, true, true), (8, false, false), (999, true, false)] {
        let stored = Stored {
            plane_source,
            axis: Some([0.01, 0.0, 0.005, 0.0, 0.0, 0.0, 1.0]),
            axis_reference: Some(88),
            axis_entity: Some(WalkedEntity::Datum(source)),
            ..Stored::default()
        };
        let dimensions = [("D1", "6"), ("D3", "360°")];
        pattern("moCirPattern_c", &dimensions, stored, |pattern, _, _| {
            let PatternLayout::Circular(layout) = &pattern.layout else {
                panic!("the layout is circular");
            };
            let [input] = &layout.axis.inputs[..] else {
                panic!("the axis has one input");
            };
            let Some(InputReference::Picks(selection)) = &input.reference else {
                panic!("the axis picks its reference");
            };
            let Picks::Named(picks) = &selection.picks else {
                panic!("the pick is named");
            };
            let datum = matches!(picks.as_slice()[0].target, PickTarget::Datum { .. });
            assert_eq!(datum, known);
            assert_eq!(picks.as_slice()[0].native.is_none(), known);
        });
    }
}
