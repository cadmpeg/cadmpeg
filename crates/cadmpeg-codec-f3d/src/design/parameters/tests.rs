// SPDX-License-Identifier: Apache-2.0

use super::{read, Inputs};
use crate::records::parameters::{DesignParameter, DesignParameterDraft, DesignParameterSource};

fn parameter(
    record_index: u32,
    name: &str,
    expression: &str,
    owner: Option<u32>,
) -> DesignParameter {
    let kind = owner.map_or("User Parameter", |_| "AlongDistance");
    DesignParameter::try_from(DesignParameterDraft {
        id: format!("f3d:Design/BulkStream.dat:design-parameter#{record_index}"),
        byte_offset: 0,
        class_tag: "301".to_owned().try_into().unwrap(),
        record_index,
        source_ordinal: record_index,
        source: DesignParameterSource::new(kind.into(), owner, None).unwrap(),
        expression: expression.into(),
        expression_offset: 40,
        source_kind_offset: 60,
        unit: None,
        name: name.into(),
        name_offset: 80,
        evaluated_value: 2.0,
        evaluated_value_offset: 90,
    })
    .unwrap()
}

#[test]
fn a_parameter_whose_owner_is_not_read_gives_the_document_no_name() {
    let width = parameter(1, "Width", "2", None);
    let half = parameter(2, "Half", "Width / 2", None);
    let depth = parameter(3, "Depth", "Elsewhere", None);
    let same = parameter(4, "Width", "3", Some(99));
    let other = parameter(5, "Elsewhere", "3", Some(99));
    let parameters = [width, half, depth, same, other];
    let inputs = Inputs {
        parameters: &parameters,
        ..Inputs::default()
    };
    let stated = read(&inputs, &mut Vec::new()).unwrap();
    let dependencies = |name: &str| {
        let parameter = stated.iter().find(|parameter| parameter.name == name);
        parameter.unwrap().dependencies.clone()
    };
    let width = crate::ids::neutral_parameter_id(&parameters[0]);
    assert_eq!(dependencies("Half"), [width]);
    assert_eq!(dependencies("Depth"), []);
}
