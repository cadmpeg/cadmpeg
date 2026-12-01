// SPDX-License-Identifier: Apache-2.0
use super::*;
use crate::design::parameters::Display;

#[test]
fn the_parameter_of_a_diameter_dimension_states_its_display() {
    use cadmpeg_ir::design::parameter::DimensionDisplay;
    const OWNER: &str = "f3d:model:feature#sketch:20";
    let stated = Parameter {
        display: Some(Display::Diameter),
        role: Some("Diameter Dimension-1".to_owned()),
        ..parameter("d1", Some(OWNER), "10 mm", "mm", 1.0)
    };
    let scopes = BTreeMap::from([(String::new(), crate::tree::file_root_id())]);
    let mut losses = Vec::new();
    let projected = crate::design_v11::parameters::project(
        std::slice::from_ref(&stated),
        &HashMap::new(),
        &scopes,
        &BTreeSet::new(),
        &BTreeSet::from([OWNER]),
        &mut losses,
    );
    assert!(losses.is_empty(), "{losses:?}");
    let [diameter] = projected.as_slice() else {
        panic!("one parameter: {projected:?}")
    };
    assert_eq!(diameter.display, Some(DimensionDisplay::Diameter));
    let mut ir = cadmpeg_ir::document::CadIr::empty();
    ir.model.parameters = vec![stated.arena()];
    ir.design.parameters = projected;
    let charge = parameter_charge(&ir, "f3d:model:parameter#d1");
    assert!(!charge.iter().any(|field| field == "display"), "{charge:?}");
}
