// SPDX-License-Identifier: Apache-2.0
//! Sheet-metal Cut operand interpretation.

use super::{PmDcFeature, PmDcFeatureEnumFamily, ProjectionIndex};
use crate::label::ClassId;

pub(super) const CLASS_ID: ClassId = ClassId(cadmpeg_ir::native::bytes::NativeBytes::new([
    0x55, 0xdb, 0xdf, 0x16, 0xd3, 0x11, 0x8c, 0x9b, 0x60, 0x00, 0xf2, 0xb2, 0x1d, 0x6e, 0xef, 0xb0,
]));

const LONG_FORM_NULL_SLOTS: [std::ops::RangeInclusive<usize>; 4] =
    [8..=14, 16..=25, 27..=30, 32..=32];

pub(super) fn accepts(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> bool {
    let slots = source.properties.references();
    matches!(slots.len(), 20 | 34)
        && (slots.len() == 20
            || LONG_FORM_NULL_SLOTS
                .iter()
                .cloned()
                .flatten()
                .all(|slot| slots[slot].index() == 0))
        && super::enum16(source, 0, PmDcFeatureEnumFamily::PartOperation, index) == Some(2)
}

pub(super) fn losses() -> [cadmpeg_ir::report::loss::LossNote; 2] {
    use crate::loss::InventorLossCode;
    [
        InventorLossCode::FeatureSheetMetalCutLayoutAssumed.note(
            "Sheet-metal Cut assumes the extrusion profile, direction polarity, distance, extent, origin, and result slots.",
        ),
        InventorLossCode::FeatureSheetMetalCutControlsNative.note(
            "Sheet-metal Cut retains cut_across_bends and cut_normal_to_flat in native options; the neutral extrusion drops these controls.",
        ),
    ]
}

pub(super) fn control_slots(source: &PmDcFeature) -> [usize; 2] {
    if source.properties.references().len() == 34 {
        [31, 33]
    } else {
        [16, 18]
    }
}

pub(super) fn extent(source: &PmDcFeature, index: &ProjectionIndex<'_>) -> Option<u16> {
    if super::boolean(source, control_slots(source)[0], index) == Some(true) {
        Some(super::EXTENT_THROUGH_ALL)
    } else {
        super::enum16(source, 6, PmDcFeatureEnumFamily::Extent, index)
    }
}

pub(super) fn control_losses(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> Vec<cadmpeg_ir::report::loss::LossNote> {
    let [across, normal] = control_slots(source);
    let mut losses = Vec::new();
    let unread: Vec<_> = [(across, "cut_across_bends"), (normal, "cut_normal_to_flat")]
        .into_iter()
        .filter_map(|(slot, name)| {
            let value = super::boolean(source, slot, index);
            if value == Some(true) && losses.is_empty() {
                losses.push(self::losses()[1].clone());
            }
            value.is_none().then_some(name)
        })
        .collect();
    if !unread.is_empty() {
        losses.push(
            crate::loss::InventorLossCode::FeatureSheetMetalCutControlsNative.note(format!(
                "Sheet-metal Cut control slot(s) for {} do not select a Boolean record and stay unread.",
                unread.join(", ")
            )),
        );
    }
    losses
}

pub(super) fn controls(
    source: &PmDcFeature,
    index: &ProjectionIndex<'_>,
) -> cadmpeg_ir::design::options::NativeOptions {
    use cadmpeg_ir::design::dimension::Dimension;
    use cadmpeg_ir::design::options::{NativeOption, NativeOptions};
    let mut options = NativeOptions::new();
    let [across, normal] = control_slots(source);
    for (slot, key) in [
        (across, cadmpeg_ir::codec_name!("inventor:cut_across_bends")),
        (
            normal,
            cadmpeg_ir::codec_name!("inventor:cut_normal_to_flat"),
        ),
    ] {
        if let Some(value) = super::boolean(source, slot, index) {
            options.insert(key, NativeOption::Bool(Dimension::Literal(value)));
        }
    }
    options
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cut_projects_profile_direction_extent_and_remove() {
        use super::super::operation::{BodyBoolean, Extent, Operation, Termination};
        for count in [20, 34] {
            let (operation, _) = super::super::tests::generated_extrusion_with_class(
                &[4],
                cadmpeg_core::decode::DecodePolicy::service(),
                CLASS_ID,
                count,
            )
            .expect("Cut operands")
            .expect("Cut projection");
            let Operation::Extrude {
                direction,
                extent,
                op: BodyBoolean::Cut,
                solid: true,
                ..
            } = operation
            else {
                panic!("solid Cut extrusion");
            };
            assert_eq!(
                *direction.as_raw(),
                cadmpeg_ir::math::Vector3::new(0.0, 0.0, -1.0)
            );
            let Extent::One(side) = *extent else {
                panic!("one extent")
            };
            assert!(matches!(side.termination, Termination::Blind(length) if length.get() == 12.0));
        }
    }

    #[test]
    fn missing_operands_keep_native_cut_with_operand_loss() {
        use super::super::tests::{test_feature, test_label, test_projection_index};
        let source = test_feature(100, 34, &[]);
        let label = test_label(100, 1, CLASS_ID, &[42]);
        let index = test_projection_index(&[], &[], &[], &[], &[], &[], &[], &[]);
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let policy = cadmpeg_core::decode::DecodePolicy::default();
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("context");
        let mut notes = Vec::new();
        assert!(
            super::super::extrusion::project(&ctx, &source, &label, &index, &mut notes).is_none()
        );
        assert!(index.operations.borrow().is_empty());
        assert_eq!(
            notes[0].code.local_code(),
            "feature.extrusion-operands-native"
        );
    }
}
