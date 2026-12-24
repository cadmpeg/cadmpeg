// SPDX-License-Identifier: Apache-2.0
//! The native records that the records of the model name.

use crate::document::CadIr;
use crate::index::ModelIndex;
use crate::native_refs;
use crate::report::{
    check::{Check, Finding},
    Severity,
};

/// Every `native_ref` of a model record names a native record of the document
/// (part 10, Scope and linkage). That of an appearance binding is a finding of
/// the rule of its own check.
pub(super) fn check_native_links(ir: &CadIr, ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    native_refs::of_model(&ir.model, &mut |owner, target| {
        if !ids.native_record_owns(target.as_str()) {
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
    });
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    use crate::assets::{Asset, AssetContent, AssetId};
    use crate::declared_measures::{DeclaredMeasure, DeclaredQuantity, DeclaredTarget};
    use crate::document::CadIr;
    use crate::drawings::{Drawing, DrawingDefinition, DrawingId};
    use crate::ids::{DeclaredMeasureId, Identity, OccurrenceId, ProductDefinitionId};
    use crate::native::NativeRecord;
    use crate::products::{Occurrence, ProductDefinition, Storage};
    use crate::scalar::FiniteReal;

    const RECORD: &str = "test:native:record#1";

    fn unresolved(ir: &CadIr) -> Vec<String> {
        let report = crate::validate::validate_neutral(ir).unwrap();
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
            .namespace_any_mut(crate::codec_id!("test"))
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
    fn a_drawing_names_a_native_record_and_no_model_record() {
        for (target, resolves) in [(RECORD, true), ("test:model:layer#1", false)] {
            let mut ir = naming(RECORD);
            let id = DrawingId::mint("test:model:drawing#1").unwrap();
            let mut drawing = Drawing::new(id, DrawingDefinition::View(Box::default()));
            drawing.native_ref = Identity::new(target).ok();
            ir.model.drawings.push(drawing);
            assert_eq!(unresolved(&ir).is_empty(), resolves, "{target}");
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
