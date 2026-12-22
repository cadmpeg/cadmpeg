// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::{Feature, FeatureOperation, StoredOrigin};
use cadmpeg_ir::ids::Identity;
use cadmpeg_ir::report::loss::LossNote;

use crate::loss::SldprtLossCode;
use crate::records::FeatureHistory;

/// The type token of a reference surface that the source types as imported.
const IMPORTED_SURFACE_TOKEN: &str = "Surface-Imported";

pub(super) fn project(
    features: &mut [Feature],
    histories: &[FeatureHistory],
    losses: &mut Vec<LossNote>,
) {
    for record in histories
        .iter()
        .flat_map(|history| &history.features)
        .filter(|record| is_import_feature(record.input_class.as_deref()))
    {
        if stated_import(features, record.id.as_str(), losses)
            && surface_import_assumed(record.input_class.as_deref(), &record.kind)
        {
            losses.push(SldprtLossCode::FeatureImportedSurfaceAssumed.note(format!(
                "feature {}: reference surface of type {} is read as an imported surface.",
                record.id, record.kind
            )));
        }
    }
}

/// Whether a record of `class` is an import feature: an imported body, a multi-CAD import, or a
/// reference surface.
fn is_import_feature(class: Option<&str>) -> bool {
    matches!(
        class,
        Some(super::operation::BASE_BODY_CLASS | "moMBimport_c" | "moRefSurface_c")
    )
}

/// Whether the import reading of a record of `class` and type token `kind` is an assumption: a
/// reference surface whose type token is not the token of an imported surface.
fn surface_import_assumed(class: Option<&str>, kind: &str) -> bool {
    class == Some("moRefSurface_c") && !kind.eq_ignore_ascii_case(IMPORTED_SURFACE_TOKEN)
}

fn stated_import(features: &mut [Feature], record: &str, losses: &mut Vec<LossNote>) -> bool {
    let mut matching = features
        .iter_mut()
        .filter(|feature| feature.native_ref.as_ref().map(Identity::as_str) == Some(record));
    let Some(feature) = matching.next() else {
        return false;
    };
    if matching.next().is_some() || !state(&mut feature.definition.operation) {
        return false;
    }
    losses.push(SldprtLossCode::FeatureImportedOptionsUnread.note(format!(
        "feature {}: import options remain unread; current bodies and native values are retained without a feature body binding.",
        feature.id
    )));
    true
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
    fn import_classes_are_imports_whatever_their_type_token() {
        for class in ["moBaseBody_c", "moMBimport_c", "moRefSurface_c"] {
            assert!(is_import_feature(Some(class)), "{class}");
        }
        assert!(!is_import_feature(Some("moExtrusion_c")));
        assert!(!is_import_feature(None));
    }

    #[test]
    fn a_reference_surface_of_another_type_token_is_an_assumed_import() {
        assert!(!surface_import_assumed(
            Some("moRefSurface_c"),
            "Surface-Imported"
        ));
        assert!(surface_import_assumed(Some("moRefSurface_c"), "Localized"));
        assert!(!surface_import_assumed(Some("moBaseBody_c"), "Localized"));
        assert!(!surface_import_assumed(Some("moMBimport_c"), "Localized"));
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
