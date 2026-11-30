// SPDX-License-Identifier: Apache-2.0
//! Body splits and patterns.

use std::collections::BTreeMap;

use cadmpeg_ir::design::dimension::Dimension;
use cadmpeg_ir::design::feature::FeatureOperation;
use cadmpeg_ir::design::ops::body as new;

pub(super) mod patterns;

pub(super) fn split(
    targets: cadmpeg_ir::design::selection::SetSelection,
    tools: new::SplitTool,
    kept: Option<new::Kept<Dimension<bool>>>,
) -> FeatureOperation {
    FeatureOperation::Split(Box::new(new::Split {
        mode: new::SplitMode::ByTools {
            targets: Some(targets),
            tools,
            method: Some(new::SplitMethod::Intersect),
            kept,
        },
        native_options: BTreeMap::default(),
        source_settings: BTreeMap::default(),
    }))
}
