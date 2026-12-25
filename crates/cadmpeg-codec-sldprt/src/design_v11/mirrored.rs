// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;

/// The class of a mirrored part: a mirrored copy of another part's bodies.
const MIRRORED_PART_CLASS: &str = "moMirrorStock_c";
/// The class of a saved body: a copy of a body of another part.
const SAVED_BODY_CLASS: &str = "moSavedExtBody_c";
/// The class of an inserted part: a copy of the bodies of another part.
const INSERTED_PART_CLASS: &str = "moStock_c";

/// The loss and the unread link fields of a copy of a body of another part, by its `class`.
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

/// States each mirrored part, inserted part and saved body as a stored copy that keeps its link to
/// the source part.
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
