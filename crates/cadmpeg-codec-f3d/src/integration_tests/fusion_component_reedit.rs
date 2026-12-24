// SPDX-License-Identifier: Apache-2.0
//! A CC0 Fusion save whose first component is edited again after a second
//! component was created.

use std::collections::BTreeMap;

use super::decode;

/// The component of each named design feature.
fn components(ir: &cadmpeg_ir::document::CadIr) -> BTreeMap<String, Option<String>> {
    ir.design
        .features
        .iter()
        .filter_map(|feature| {
            Some((
                feature.name.clone()?,
                feature
                    .component
                    .as_ref()
                    .map(|owner| owner.as_str().to_owned()),
            ))
        })
        .collect()
}

#[test]
fn features_made_on_a_component_after_a_later_one_stay_in_that_component() {
    let result = decode(
        include_bytes!("../../../../corpus/f3d/component_reedit_after_later_component.f3d")
            .to_vec(),
    );
    let validation = cadmpeg_ir::validate_neutral(result.ir()).unwrap();
    assert!(validation.is_ok(), "{validation:#?}");
    let components = components(result.ir());
    let component = |name: &str| {
        components
            .get(name)
            .unwrap_or_else(|| panic!("{name} in {components:#?}"))
            .clone()
            .unwrap_or_else(|| panic!("{name} has a component in {components:#?}"))
    };
    // Fusion: the box component gets Hole1 and Fillet1 after the cylinder
    // component exists, and the cylinder component then gets Chamfer1 and
    // the pasted, moved copy of the box.
    let box_component = component("BoxPrimitive1");
    let cylinder_component = component("CylinderPrimitive1");
    assert_ne!(box_component, cylinder_component);
    for name in ["Hole1", "Fillet1"] {
        assert_eq!(component(name), box_component, "{name}");
    }
    for name in ["Chamfer1", "CopyPasteBodies1", "Move1"] {
        assert_eq!(component(name), cylinder_component, "{name}");
    }
}
