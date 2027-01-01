// SPDX-License-Identifier: Apache-2.0
//! Profiles that a projected curve bounds.

use super::*;
use cadmpeg_ir::design::ops::sketch::{
    Derivation, DerivationMode, EntityDefinition, EntityForm, PlanarCurve,
};
use cadmpeg_ir::scalar::{PositiveLength, UnitVector2};
use cadmpeg_test_support::losses::charged_kind;

fn extrusion_with_projected_curve(curves: Vec<PlanarCurve>) -> CadIr {
    let mut ir = design::cube();
    let frame = design::frame(UnitVector3::Z_AXIS);
    design::push_sketch(&mut ir, "Sketch", frame, curves);
    let id = design::entity_id("Sketch-0");
    let mut entities = ir.design.sketch_entities.iter_mut();
    let entity = entities.find(|entity| entity.id == id).unwrap();
    let source = design::picked(PickTarget::Principal {
        entity: PrincipalEntity::Origin,
        container: None,
    });
    let derivation = Derivation::new(DerivationMode::Project, source);
    entity.definition = EntityDefinition::Defined {
        form: Box::new(EntityForm::Derived(Box::new(derivation))),
        solved: entity.definition.solved_curve().cloned(),
    };
    design::push_extrusion(&mut ir, "Extrude", "Sketch", Boolean::NewBody, 2.0);
    ir
}

#[test]
fn an_extrusion_of_a_projected_boundary_stays_an_extrusion() {
    let rectangle = design::polygon(&[[0.0, 0.0], [10.0, 0.0], [10.0, 6.0], [0.0, 6.0]]);
    let ellipse = PlanarCurve::Ellipse {
        center: design::point(0.0, 0.0),
        major: UnitVector2::new([1.0, 0.0]).unwrap(),
        radii: [5.0, 3.0].map(|radius| PositiveLength::new(radius).unwrap()),
        range: None,
    };
    let whole = PickTarget::Sketch(design::sketch_id("Sketch"));
    let boundary = PickTarget::SketchEntity(design::entity_id("Sketch-0"));
    for (curves, target, profiles) in [
        (rectangle, whole, "all"),
        (vec![ellipse], boundary, "curves"),
    ] {
        let mut ir = extrusion_with_projected_curve(curves);
        design::extrude(&mut ir, "Extrude").profile = design::picked(target);
        let (output, _, imported, _, losses) = document(&ir, Encoding::Json, None).unwrap();
        assert!(!imported);
        let sketch = &feature(&output, "Sketch")["sketch"];
        assert_eq!(sketch["curves"][0]["fixed"], true);
        let extrude = feature(&output, "Extrude");
        assert_eq!(extrude["type"], "extrude");
        assert_eq!(extrude["profiles"]["type"], profiles);
        let baked = crate::loss::SolidcraftLossCode::WriterSketchCurveBaked.kind();
        assert_eq!(charged_kind(&losses, &baked).len(), 1);
    }
}
