// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::{Feature, FeatureOperation, Link, StoredOrigin};
use cadmpeg_ir::ids::Identity;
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
        let mut matching = features.iter_mut().filter(|feature| {
            feature.native_ref.as_ref().map(Identity::as_str) == Some(record.id.as_str())
        });
        let Some(feature) = matching.next() else {
            continue;
        };
        if matching.next().is_some() {
            continue;
        }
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
    let FeatureOperation::Native {
        native_options,
        source_settings,
        ..
    } = operation
    else {
        return false;
    };
    *operation = FeatureOperation::Stored {
        bodies: None,
        tessellations: Vec::new(),
        origin: StoredOrigin::Linked(Box::new(Link {
            source: None,
            document: None,
            transform: None,
            scale: None,
            associative: None,
            state: None,
            native_ref: None,
        })),
        native_options: std::mem::take(native_options),
        source_settings: std::mem::take(source_settings),
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mirrored_parts_inserted_parts_and_saved_bodies_charge_their_own_link_losses() {
        assert_eq!(
            link_unread(Some("moMirrorStock_c")).map(|(code, _)| code),
            Some(SldprtLossCode::FeatureMirroredPartLinkUnread)
        );
        assert_eq!(
            link_unread(Some("moSavedExtBody_c")).map(|(code, _)| code),
            Some(SldprtLossCode::FeatureSavedBodyLinkUnread)
        );
        assert_eq!(
            link_unread(Some("moStock_c")).map(|(code, _)| code),
            Some(SldprtLossCode::FeatureInsertedPartLinkUnread)
        );
        assert_eq!(link_unread(Some("moBaseBody_c")), None);
        assert_eq!(link_unread(None), None);
    }

    #[test]
    fn a_mirrored_part_is_a_linked_copy_that_keeps_its_options() {
        let options = [(
            cadmpeg_ir::codec_name!("sldprt:synthetic-option"),
            cadmpeg_ir::design::options::NativeOption::Bool(
                cadmpeg_ir::design::dimension::Dimension::Literal(true),
            ),
        )]
        .into_iter()
        .collect::<cadmpeg_ir::design::options::NativeOptions>();
        let mut operation = FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("sldprt:Mirrored"),
            marker: None,
            native_options: options.clone(),
            source_settings: cadmpeg_ir::design::options::NativeOptions::new(),
        };
        assert!(state(&mut operation));
        let FeatureOperation::Stored {
            bodies,
            origin: StoredOrigin::Linked(link),
            native_options,
            ..
        } = &operation
        else {
            panic!("linked copy: {operation:?}")
        };
        assert_eq!(bodies, &None);
        assert_eq!((&link.source, &link.document), (&None, &None));
        assert_eq!(native_options, &options);
        assert!(!state(&mut operation));
    }
}
