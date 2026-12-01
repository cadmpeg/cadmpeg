// SPDX-License-Identifier: Apache-2.0
//! The native records that the records of the model name.

use crate::document::CadIr;
use crate::ids::Identity;
use crate::index::ModelIndex;
use crate::report::{
    check::{Check, Finding},
    Severity,
};

/// Every `native_ref` of a PMI annotation, a presentation layer, a product
/// definition, an occurrence, a declared measure, and an asset names a native
/// record of the document (part 10, Scope and linkage).
pub(super) fn check_native_links(ir: &CadIr, ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    let mut check = |owner: &str, native_ref: Option<&str>| {
        let Some(target) = native_ref else { return };
        if !ids.native_record_owns(target) {
            super::record_finding(
                findings,
                Check::NativeLinks,
                Severity::Error,
                Some(owner),
                crate::rule!(
                    "native_links.native-ref-does-not-resolve",
                    "native_ref `{target}` does not resolve"
                ),
            );
        }
    };
    let model = &ir.model;
    for annotation in &model.pmi {
        check(annotation.id.as_str(), annotation.native_ref.as_deref());
    }
    for layer in &model.presentation_layers {
        check(
            layer.id.as_str(),
            layer.native_ref.as_ref().map(Identity::as_str),
        );
    }
    for definition in &model.product_definitions {
        check(
            definition.id.as_str(),
            definition.native_ref.as_ref().map(Identity::as_str),
        );
    }
    for occurrence in &model.occurrences {
        check(
            occurrence.id.as_str(),
            occurrence.native_ref.as_ref().map(Identity::as_str),
        );
    }
    for measure in &model.declared_measures {
        check(
            measure.id.as_str(),
            measure.native_ref.as_ref().map(Identity::as_str),
        );
    }
    for asset in &model.assets {
        check(
            asset.id.as_str(),
            asset.native_ref.as_ref().map(Identity::as_str),
        );
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    use crate::assets::{Asset, AssetContent, AssetId};
    use crate::declared_measures::{DeclaredMeasure, DeclaredQuantity, DeclaredTarget};
    use crate::document::CadIr;
    use crate::ids::{DeclaredMeasureId, Identity, OccurrenceId, ProductDefinitionId};
    use crate::native::NativeRecord;
    use crate::products::{Occurrence, ProductDefinition, Storage};
    use crate::scalar::FiniteReal;

    const RECORD: &str = "test:native:record#1";

    fn unresolved(ir: &CadIr) -> Vec<String> {
        let report = crate::validate::validate_neutral(ir, Vec::new()).unwrap();
        report
            .findings
            .into_iter()
            .filter(|finding| finding.rule.as_str() == "native_links.native-ref-does-not-resolve")
            .filter_map(|finding| finding.entity)
            .collect()
    }

    fn naming(target: &str) -> CadIr {
        let mut ir = crate::examples::unit_cube().unwrap();
        ir.native
            .namespace_mut(crate::codec_id!("test"))
            .arenas_mut()
            .insert(
                cadmpeg_core::nonblank_literal!("records"),
                vec![
                    NativeRecord::new(Identity::new(RECORD).unwrap(), serde_json::Map::new())
                        .unwrap(),
                ],
            );
        ir.native.finalize();
        let body = ir.geometry.bodies[0].id.as_str().to_owned();
        ir.model.presentation_layers.push(
            json::from_value(cadmpeg_core::json!({
                "id": "test:model:layer#1",
                "name": "Layer",
                "items": [{"entity": {"kind": "body", "body": body}}],
                "native_ref": target,
            }))
            .unwrap(),
        );
        ir
    }

    #[test]
    fn a_native_ref_of_the_model_names_a_native_record() {
        let ir = naming(RECORD);
        assert!(unresolved(&ir).is_empty());
        for target in ["test:native:record#2", "other:native:record#1"] {
            let ir = naming(target);
            assert_eq!(unresolved(&ir), ["test:model:layer#1"], "{target}");
        }
    }

    #[test]
    fn products_occurrences_measures_and_assets_name_native_records() {
        let state = |target: &str| {
            let mut ir = naming(RECORD);
            let native_ref = Identity::new(target).ok();
            let definition = ProductDefinitionId::mint("test:model:product-definition#1").unwrap();
            let mut product = ProductDefinition::new(definition.clone(), Storage::Embedded);
            product.native_ref.clone_from(&native_ref);
            ir.model.product_definitions.push(product);
            let mut occurrence = Occurrence::new(
                OccurrenceId::mint("test:model:occurrence#1").unwrap(),
                definition,
                None,
            );
            occurrence.native_ref.clone_from(&native_ref);
            ir.model.occurrences.push(occurrence);
            let mut measure = DeclaredMeasure::new(
                DeclaredMeasureId::mint("test:model:declared-measure#1").unwrap(),
                DeclaredTarget::Unresolved,
                DeclaredQuantity::Volume {
                    value: FiniteReal::new(1.0).unwrap(),
                },
            );
            measure.native_ref.clone_from(&native_ref);
            ir.model.declared_measures.push(measure);
            let content = AssetContent::External {
                uri: cadmpeg_core::nonblank_literal!("image.png"),
            };
            let id = AssetId::mint("test:model:asset#1").unwrap();
            let asset = Asset::try_new(id, None, None, content, native_ref);
            ir.model.assets.push(asset.unwrap());
            let mut named = unresolved(&ir);
            named.sort();
            named
        };
        assert!(state(RECORD).is_empty());
        assert_eq!(
            state("other:native:record#1"),
            [
                "test:model:asset#1",
                "test:model:declared-measure#1",
                "test:model:occurrence#1",
                "test:model:product-definition#1",
            ]
        );
    }
}
