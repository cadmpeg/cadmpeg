// SPDX-License-Identifier: Apache-2.0
//! End-to-end contract for the pictures that were put into a part.

use cadmpeg_ir::assets::AssetContent;
use cadmpeg_test_support::losses::charged_kind;

use crate::loss::NxLossCode;
use crate::test_support::test_bytes::png_image;
use crate::test_support::test_prt::prt_with_named_payloads;
use crate::test_support::{assert_valid_ir, decode_prt};

#[test]
fn a_picture_in_the_part_is_an_asset_with_its_own_bytes() {
    let picture = png_image(5, 4);
    let result = decode_prt(prt_with_named_payloads(&[
        ("/Root/UG_PART/UG_PART", vec![0; 16]),
        ("/Root/display/images/plan.png", picture.clone()),
        ("/Root/display/images/old.gif", b"GIF89a".to_vec()),
    ]));
    assert_valid_ir(result.ir());
    let [asset] = result.ir().model.assets.as_slice() else {
        panic!("one asset");
    };
    assert_eq!(asset.name.as_ref().unwrap().as_str(), "plan.png");
    assert_eq!(asset.media_type.as_ref().unwrap().as_str(), "image/png");
    let AssetContent::Embedded { data } = &asset.content else {
        panic!("embedded bytes");
    };
    assert_eq!(data.as_bytes(), picture);
    let losses = &result.report().losses;
    for code in [
        NxLossCode::ImageNotTransferred,
        NxLossCode::ImagePlacementNotTransferred,
    ] {
        assert_eq!(charged_kind(losses, &code.kind()).len(), 1);
    }
}
