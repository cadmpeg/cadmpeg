// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;

const MIRRORED_PART_CLASS: &str = "moMirrorStock_c";
const SAVED_BODY_CLASS: &str = "moSavedExtBody_c";
const INSERTED_PART_CLASS: &str = "moStock_c";

fn link_unread(class: Option<&str>) -> Option<(SldprtLossCode, &'static str)> {
    match class? {
        MIRRORED_PART_CLASS => Some((
            SldprtLossCode::FeatureMirroredPartLinkUnread,
            "the source part, its configuration, the mirror plane and the placement of the \
             mirrored copy",
        )),
        SAVED_BODY_CLASS => Some((
            SldprtLossCode::FeatureSavedBodyLinkUnread,
            "the source part, its configuration and the placement of the saved body",
        )),
        INSERTED_PART_CLASS => Some((
            SldprtLossCode::FeatureInsertedPartLinkUnread,
            "the source part, its configuration and the placement of the inserted part",
        )),
        _ => None,
    }
}

pub(super) fn project(
    features: &mut [Feature],
    histories: &[FeatureHistory],
    losses: &mut Vec<LossNote>,
) {
    for record in histories.iter().flat_map(|history| &history.features) {
        let Some((code, unread)) = link_unread(record.input_class.as_deref()) else {
            continue;
        };
        let Some(feature) = super::sole_feature_of_record(features, record.id.as_str()) else {
            continue;
        };
        if state(&mut feature.definition.operation) {
            losses.push(code.note(format!(
                "feature {}: {unread} are unread; current bodies and native values are retained \
                 without a feature body binding.",
                feature.id
            )));
        }
    }
}

fn state(operation: &mut FeatureOperation) -> bool {
    super::keep_stored(operation, || {
        StoredOrigin::Linked(Box::new(Link {
            source: None,
            document: None,
            transform: None,
            scale: None,
            associative: None,
            state: None,
            native_ref: None,
        }))
    })
}
