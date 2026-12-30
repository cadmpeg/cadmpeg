// SPDX-License-Identifier: Apache-2.0
//! Saved views.

use std::collections::BTreeSet;

use cadmpeg_ir::document::CadIr;
use cadmpeg_ir::ids::ProductDefinitionId;
use cadmpeg_ir::math::portable::Portable;
use cadmpeg_ir::math::Vector3;
use cadmpeg_ir::report::check::{Check, Finding};
use cadmpeg_ir::report::Severity;
use cadmpeg_ir::views::ViewCamera;

use super::{record_finding, record_missing};

/// The greatest cosine between a camera's up direction and its line of sight.
const NORMAL_COSINE: f64 = 1e-6;

pub(super) fn check_saved_views(ir: &CadIr, findings: &mut Vec<Finding>) {
    let mut homes = BTreeSet::new();
    for view in &ir.model.saved_views {
        let id = view.id.as_str();
        let definition = view.definition.as_ref().map(ProductDefinitionId::as_str);
        let definitions = &ir.model.product_definitions;
        if let Some(missing) = definition.filter(|named| {
            !definitions
                .iter()
                .any(|record| record.id.as_str() == *named)
        }) {
            record_missing(
                findings,
                Check::ReferentialIntegrity,
                id,
                missing,
                cadmpeg_ir::rule!(
                    "saved_views.references-missing-product-definition",
                    "references missing product definition `{missing}`"
                ),
            );
        }
        if view.home && !homes.insert(definition) {
            record_finding(
                findings,
                Check::Presentation,
                Severity::Error,
                Some(id),
                cadmpeg_ir::rule!(
                    "saved_views.home-view-repeats",
                    "a definition has more than one home view"
                ),
            );
        }
        if let Some(defect) = view.camera.as_ref().and_then(camera_defect) {
            record_finding(
                findings,
                Check::Presentation,
                Severity::Error,
                Some(id),
                cadmpeg_ir::rule!("saved_views.camera-invalid", "{defect}"),
            );
        }
    }
}

fn camera_defect(camera: &ViewCamera) -> Option<&'static str> {
    let (eye, target) = (camera.eye.get(), camera.target.get());
    let sight = [target.x - eye.x, target.y - eye.y, target.z - eye.z];
    let length = sight[0].portable_hypot(sight[1]).portable_hypot(sight[2]);
    if length == 0.0 {
        return Some("the camera's eye and target coincide");
    }
    let up = Vector3::from(camera.up);
    let along = (sight[0] * up.x + sight[1] * up.y + sight[2] * up.z) / length;
    (along.abs() > NORMAL_COSINE)
        .then_some("the camera's up direction is not normal to its line of sight")
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::json;
    use cadmpeg_core::serde_erase::json;

    use super::check_saved_views;
    use cadmpeg_ir::document::CadIr;
    use cadmpeg_ir::views::SavedView;

    fn view(key: &str, up: [f64; 3]) -> SavedView {
        json::from_value(json!({
            "id": format!("test:model:saved-view#{key}"), "name": key, "home": true,
            "camera": {
                "eye": [0.0, -100.0, 0.0], "target": [0.0, 0.0, 0.0], "up": up,
                "projection": {"kind": "orthographic", "height": 80.0},
            },
            "section": {
                "planes": [{"origin": [0.0, 0.0, 0.0], "normal": [1.0, 0.0, 0.0], "active": true}],
                "hatched": true,
            },
        }))
        .unwrap()
    }

    fn rules(views: Vec<SavedView>) -> Vec<String> {
        let mut ir = CadIr::empty();
        ir.model.saved_views = views;
        let mut findings = Vec::new();
        check_saved_views(&ir, &mut findings);
        findings
            .iter()
            .map(|finding| finding.rule.as_str().to_owned())
            .collect()
    }

    #[test]
    fn a_camera_looks_at_its_target_square_to_its_up_direction() {
        let upright = view("front", [0.0, 0.0, 1.0]);
        assert_eq!(rules(vec![upright.clone()]), Vec::<String>::new());
        assert_eq!(
            rules(vec![view("tilted", [0.0, 1.0, 0.0])]),
            ["saved_views.camera-invalid"]
        );
        let mut coincident = upright;
        let camera = coincident.camera.as_mut().unwrap();
        camera.eye = camera.target;
        assert_eq!(rules(vec![coincident]), ["saved_views.camera-invalid"]);
    }

    #[test]
    fn a_definition_has_one_home_view_and_exists() {
        let first = view("front", [0.0, 0.0, 1.0]);
        let second = view("back", [0.0, 0.0, 1.0]);
        assert_eq!(
            rules(vec![first.clone(), second]),
            ["saved_views.home-view-repeats"]
        );
        let mut placed = first;
        placed.definition = Some("test:model:product-definition#9".try_into().unwrap());
        assert_eq!(
            rules(vec![placed]),
            ["saved_views.references-missing-product-definition"]
        );
    }
}
