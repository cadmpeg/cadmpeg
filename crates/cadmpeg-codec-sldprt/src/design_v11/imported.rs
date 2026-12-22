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
    for record in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|record| is_import_feature(record.input_class.as_deref(), &record.kind))
    {
        stated_import(features, record.id.as_str(), losses);
    }
    let records = histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|record| record.input_class.as_deref() == Some(super::operation::BASE_BODY_CLASS))
        .collect::<Vec<_>>();
    if !records
        .iter()
        .all(|record| record.kind.eq_ignore_ascii_case("Imported"))
    {
        return;
    }
    let sites = all_local_body_streams(scan)
        .into_iter()
        .map(|(site, _)| format!("@{site}"))
        .collect::<Vec<_>>();
    if !imports_stated(records.len(), owns_current(bodies, &sites)) {
        return;
    }
    for record in records {
        stated_import(features, record.id.as_str(), losses);
    }
}

/// Whether a record of `class` and type token `kind` is an import feature whatever bodies the
/// part holds: a multi-CAD import, or a reference surface that the source types as imported.
fn is_import_feature(class: Option<&str>, kind: &str) -> bool {
    match class {
        Some("moMBimport_c") => true,
        Some("moRefSurface_c") => kind.eq_ignore_ascii_case("Surface-Imported"),
        _ => false,
    }
}

fn stated_import(features: &mut [Feature], record: &str, losses: &mut Vec<LossNote>) {
    let mut matching = features
        .iter_mut()
        .filter(|feature| feature.native_ref.as_ref().map(Identity::as_str) == Some(record));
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

/// Whether `count` import records state their features as imports: a lone import owns the current
/// bodies; several imports can merge into the deltas of the features after them.
fn imports_stated(count: usize, owns_current: bool) -> bool {
    count > 1 || (count == 1 && owns_current)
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
    fn import_classes_state_imports_and_a_reference_surface_only_when_typed_imported() {
        assert!(is_import_feature(
            Some("moMBimport_c"),
            "Multi_CAD_Imported"
        ));
        assert!(is_import_feature(
            Some("moRefSurface_c"),
            "Surface-Imported"
        ));
        assert!(!is_import_feature(Some("moRefSurface_c"), "Surface"));
        assert!(!is_import_feature(None, "Surface-Imported"));
        assert!(!is_import_feature(Some("moBaseBody_c"), "Imported"));
    }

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
    fn several_imports_are_stated_whether_or_not_they_own_the_current_bodies() {
        assert!(imports_stated(1, true));
        assert!(!imports_stated(1, false));
        assert!(imports_stated(74, false));
        assert!(imports_stated(2, true));
        assert!(!imports_stated(0, true));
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
