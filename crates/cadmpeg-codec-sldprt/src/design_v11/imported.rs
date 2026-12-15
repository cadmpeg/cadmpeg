// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::{Feature, FeatureOperation, StoredOrigin};
use cadmpeg_ir::ids::{BodyId, Identity};
use cadmpeg_ir::report::loss::LossNote;

use crate::container::ContainerScan;
use crate::decode::all_local_body_streams;
use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;

pub(super) fn project(
    features: &mut [Feature],
    histories: &[FeatureHistory],
    scan: &ContainerScan<'_>,
    bodies: &[BodyId],
    losses: &mut Vec<LossNote>,
) {
    let records = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|record| record.input_class.as_deref() == Some(super::operation::BASE_BODY_CLASS))
        .collect::<Vec<_>>();
    let [record] = records.as_slice() else {
        return;
    };
    if !record.kind.eq_ignore_ascii_case("Imported") {
        return;
    }
    let sites = all_local_body_streams(scan)
        .into_iter()
        .map(|(site, _)| format!("@{site}"))
        .collect::<Vec<_>>();
    if !owns_current(bodies, &sites) {
        return;
    }
    let mut matching = features.iter_mut().filter(|feature| {
        feature.native_ref.as_ref().map(Identity::as_str) == Some(record.id.as_str())
    });
    let Some(feature) = matching.next() else {
        return;
    };
    if matching.next().is_some() {
        return;
    }
    if state(&mut feature.definition.operation) {
        losses.push(SldprtLossCode::FeatureImportedOptionsUnread.note(format!(
            "feature {}: import options remain unread; current bodies and native values are retained without a feature body binding.",
            feature.id
        )));
    }
}

fn owns_current(bodies: &[BodyId], sites: &[String]) -> bool {
    !bodies.is_empty()
        && bodies
            .iter()
            .all(|body| sites.iter().any(|site| body.as_str().ends_with(site)))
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
        origin: StoredOrigin::Imported {},
        native_options: std::mem::take(native_options),
        source_settings: std::mem::take(source_settings),
    };
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn current_bodies_must_all_belong_to_import_streams() {
        let body = |site| BodyId::mint(format!("sldprt:model:body#1@{site}")).unwrap();
        let sites = vec!["@block@1+2".to_owned()];
        assert!(owns_current(&[body("block@1+2")], &sites));
        assert!(!owns_current(&[], &sites));
        assert!(!owns_current(&[body("block@1+2"), body("block@3")], &sites));
        assert!(!owns_current(&[body("block@1+20")], &sites));
    }

    #[test]
    fn stored_import_has_no_body_binding_and_preserves_options() {
        let options = [(
            cadmpeg_ir::codec_name!("sldprt:synthetic-option"),
            cadmpeg_ir::design::options::NativeOption::Bool(
                cadmpeg_ir::design::dimension::Dimension::Literal(true),
            ),
        )]
        .into_iter()
        .collect::<cadmpeg_ir::design::options::NativeOptions>();
        let mut operation = FeatureOperation::Native {
            kind: cadmpeg_ir::codec_name!("sldprt:Imported"),
            marker: None,
            native_options: options.clone(),
            source_settings: options.clone(),
        };
        assert!(state(&mut operation));
        assert!(matches!(operation, FeatureOperation::Stored {
            bodies: None, origin: StoredOrigin::Imported {},
            ref native_options, ref source_settings, ..
        } if native_options == &options && source_settings == &options));
        assert!(!state(&mut operation));
    }
}
