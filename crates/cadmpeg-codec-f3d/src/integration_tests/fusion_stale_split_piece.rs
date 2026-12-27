// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save whose Join Extrude picks a strip inside the plate, bounded
//! by a projected edge and a line on it, and a piece outside the plate that a
//! later line splits. The stored ring of the piece keeps the piece counts of a
//! line from before later edits.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, rows, wire};
use crate::F3dCodec;

/// The projected left, far and right edges of the plate, the bottom and top
/// edges of the rectangle, the line across the piece and the line that splits
/// the piece.
const LEFT_EDGE: u64 = 112;
const FAR_EDGE: u64 = 116;
const RIGHT_EDGE: u64 = 117;
const BOTTOM: u64 = 122;
const TOP: u64 = 124;
const CROSSING: u64 = 134;
const SPLIT: u64 = 137;

#[test]
fn a_strip_of_coincident_curves_joins_the_halves_of_a_split_piece() {
    let bytes = include_bytes!("../../../../corpus/f3d/extrude_join_split_piece_stale_ring.f3d");
    let result = F3dCodec
        .decode(&mut Cursor::new(&bytes[..]), &DecodeOptions::default())
        .expect("decode the corpus file");
    let validation = cadmpeg_check::validate::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let ir = wire(result.ir());
    let extrude2 = feature(&ir, "Extrude2");
    let id = extrude2["id"].as_str().expect("feature id");
    let losses = result
        .report()
        .losses
        .iter()
        .filter(|loss| loss.message.contains(id))
        .collect::<Vec<_>>();
    // The losses of the assumed reading, and none of a native profile:
    // `feature.profile-region-unresolved`, `feature.definition-incomplete`,
    // `feature.design-operand-native` or `feature.design-operand-omitted`.
    let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
    assert_eq!(codes.len(), 2, "{losses:#?}");
    for code in [
        F3dLossCode::FeatureProfileTransitionRegionAssumed,
        F3dLossCode::FeatureProfileCoincidentDirectionAssumed,
    ] {
        assert!(codes.contains(&&code.kind()), "{code:?}: {losses:#?}");
    }

    // The two halves of the split piece, and the strip over the plate.
    let extrude = operation(extrude2, "extrude");
    let regions = picks(&extrude["profile"])
        .iter()
        .map(|pick| {
            let target = &pick["target"];
            assert_eq!(target["kind"], "sketch_region", "{pick}");
            let region = &target["value"]["region"];
            assert!(rows(&region["holes"]).is_empty(), "{pick}");
            let sketch: SketchId =
                json::from_value(target["value"]["sketch"].clone()).expect("sketch id");
            let uses = rows(&region["outer"])
                .iter()
                .map(|use_| use_["entity"].as_str().expect("entity").to_owned())
                .collect::<BTreeSet<_>>();
            (sketch, uses)
        })
        .collect::<Vec<_>>();
    assert_eq!(regions.len(), 3, "{extrude}");
    let curves = |sketch: &SketchId, ids: [u64; 4]| {
        ids.iter()
            .map(|id| {
                json::to_value(cadmpeg_f3d_native::ids::neutral_sketch_curve_id(
                    sketch, *id, 0,
                ))
                .expect("entity id")
                .as_str()
                .expect("entity id")
                .to_owned()
            })
            .collect::<BTreeSet<_>>()
    };
    let found = regions
        .iter()
        .map(|(_, uses)| uses.clone())
        .collect::<BTreeSet<_>>();
    let sketch = &regions[0].0;
    let expected = BTreeSet::from([
        curves(sketch, [LEFT_EDGE, TOP, CROSSING, SPLIT]),
        curves(sketch, [LEFT_EDGE, BOTTOM, CROSSING, SPLIT]),
        curves(sketch, [LEFT_EDGE, TOP, FAR_EDGE, RIGHT_EDGE]),
    ]);
    assert_eq!(found, expected);
}
