// SPDX-License-Identifier: Apache-2.0
//! Mirrored copies.

use cadmpeg_ir::design::construction::{Construction, ConstructionInput};
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ids::FeatureId;
use cadmpeg_ir::design::ops::body::{Pattern, PatternInstances, PatternSeeds};
use cadmpeg_ir::design::ops::shared::{MirrorLayout, PatternLayout};
use cadmpeg_ir::design::options::NativeOptions;
use cadmpeg_ir::design::selection::{OrderedSelection, PickTarget, Picked};

use crate::decode::operation::{MirrorCopy, PlaneFrame};

use super::{selections, Projected, Stated};

pub(super) fn copy(
    value: &MirrorCopy,
    holder: &FeatureId,
    stated: &Stated<'_>,
    native_options: NativeOptions,
) -> Projected {
    let pick = |feature: &FeatureId, target: PickTarget| -> Option<OrderedSelection> {
        stated.names.precedes(feature, holder).then_some(())?;
        selections::named(vec![Picked::new(target)])
    };
    let source = pick(
        &value.source,
        PickTarget::FeatureResult(value.source.clone()),
    );
    let plane = value.plane_feature.as_ref().and_then(|feature| {
        pick(
            feature,
            PickTarget::Datum {
                feature: feature.clone(),
                part: None,
            },
        )
    });
    let partial = source.is_none() || plane.is_none();
    let input = plane.map_or_else(selections::unread_input, ConstructionInput::coincident);
    let layout = PatternLayout::Mirror(MirrorLayout::new(Construction::new(
        vec![input],
        value.plane.as_ref().and_then(PlaneFrame::value),
    )));
    Projected {
        partial,
        operation: FeatureOperation::Pattern(Box::new(Pattern {
            native_options,
            ..Pattern::new(
                PatternSeeds::Features {
                    features: source.unwrap_or_else(selections::unread),
                    method: None,
                },
                layout,
                PatternInstances::Implicit(Vec::new()),
            )
        })),
    }
}
