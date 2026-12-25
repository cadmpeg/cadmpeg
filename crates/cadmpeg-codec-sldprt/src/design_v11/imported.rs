// SPDX-License-Identifier: Apache-2.0

use cadmpeg_ir::design::feature::{Feature, FeatureOperation, StoredOrigin};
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
    let Some(feature) = super::sole_feature_of_record(features, record) else {
        return false;
    };
    if !state(&mut feature.definition.operation) {
        return false;
    }
    losses.push(SldprtLossCode::FeatureImportedOptionsUnread.note(format!(
        "feature {}: import options remain unread; current bodies and native values are retained without a feature body binding.",
        feature.id
    )));
    true
}

fn state(operation: &mut FeatureOperation) -> bool {
    super::keep_stored(operation, || StoredOrigin::Imported {})
}
