// SPDX-License-Identifier: Apache-2.0
//! The native records that the records of the model name.

use crate::document::CadIr;
use crate::index::ModelIndex;
use crate::report::{
    check::{Check, Finding},
    Severity,
};

/// Every `native_ref` of a PMI annotation, a presentation layer, and a point
/// cloud names a native record of the document (part 10, Scope and linkage).
pub(super) fn check_native_links(ir: &CadIr, ids: &ModelIndex<'_>, findings: &mut Vec<Finding>) {
    let mut check = |owner: &str, native_ref: Option<&String>| {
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
        check(annotation.id.as_str(), annotation.native_ref.as_ref());
    }
    for layer in &model.presentation_layers {
        check(layer.id.as_str(), layer.native_ref.as_ref());
    }
    for cloud in &model.point_clouds {
        check(cloud.id.as_str(), cloud.native_ref.as_ref());
    }
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::serde_erase::json;

    use crate::document::CadIr;
    use crate::ids::Identity;
    use crate::native::NativeRecord;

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
        for target in ["test:native:record#2", "other:native:record#1", "record 1"] {
            let ir = naming(target);
            assert_eq!(unresolved(&ir), ["test:model:layer#1"], "{target}");
        }
    }
}
