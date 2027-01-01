// SPDX-License-Identifier: Apache-2.0

use super::{extract_texture, AssetNode};
use crate::model::AppearancePropValue;

#[test]
fn a_texture_keeps_the_axis_whose_unit_is_known() {
    let prop = |name: &str, value: AppearancePropValue| (name.to_owned(), Some(value), Vec::new());
    let node = AssetNode {
        name: "UnifiedBitmapSchema".to_owned(),
        props: vec![
            prop(
                "unifiedbitmap_Bitmap",
                AppearancePropValue::Text("a.png".to_owned()),
            ),
            prop(
                "texture_RealWorldScaleX",
                AppearancePropValue::Length { mm: Some(300.0) },
            ),
            prop(
                "texture_RealWorldScaleY",
                AppearancePropValue::Length { mm: None },
            ),
        ],
    };

    let texture = extract_texture("generic_diffuse", &node).expect("texture");

    assert_eq!(texture.scale_mm, (Some(300.0), None));
    assert_eq!(texture.unread_distances, 1);
}
