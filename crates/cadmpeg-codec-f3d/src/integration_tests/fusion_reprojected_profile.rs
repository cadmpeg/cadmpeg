// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save whose Extrude stores a profile with a curve that a later
//! Project gave a new identity. A line touches an arc, and the Extrude picks
//! the two slivers on either side of the touching point.

use std::collections::BTreeSet;
use std::io::Cursor;

use cadmpeg_core::serde_erase::json;
use cadmpeg_ir::design::ids::SketchId;
use cadmpeg_ir::{Codec, DecodeOptions};

use crate::loss::F3dLossCode;
use crate::test_support::design_facts::{feature, operation, picks, rows, wire};
use crate::F3dCodec;

/// The upper and lower tab sides, the arc and the line of the slivers. The
/// Sketch lost the upper tab side `138` and holds `149` in its place.
const LOWER_SIDE: u64 = 126;
const ARC: u64 = 139;
const LINE: u64 = 142;
const UPPER_SIDE: u64 = 149;

#[test]
fn a_reprojected_side_replaces_the_lost_side_of_one_sliver() {
    let bytes =
        include_bytes!("../../../../corpus/f3d/extrude_reprojected_side_touching_slivers.f3d");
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
    // The one loss of the assumed reading, and none of a native profile:
    // `feature.profile-region-unresolved`, `feature.definition-incomplete`,
    // `feature.design-operand-native` or `feature.design-operand-omitted`.
    let codes = losses.iter().map(|loss| &loss.code).collect::<Vec<_>>();
    assert_eq!(
        codes,
        [&F3dLossCode::FeatureProfileRegionIdentitiesStale.kind()],
        "{losses:#?}"
    );

    // The two slivers, each closed by its tab side.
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
    assert_eq!(regions.len(), 2, "{extrude}");
    let curves = |sketch: &SketchId, ids: [u64; 3]| {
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
        curves(sketch, [UPPER_SIDE, ARC, LINE]),
        curves(sketch, [LOWER_SIDE, ARC, LINE]),
    ]);
    assert_eq!(found, expected);
}
