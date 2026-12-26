// SPDX-License-Identifier: Apache-2.0

use crate::records::feature::path_features::DesignRevolveConstruction;

const PREFIX: &str = r#"{"operation":"join","operation_offset":25"#;
const OWNER: &str = r#""angle_record_index":95,"angle_offset":2040"#;
const ONE_SIDED: &str = r#""targets":{"side_one":{"value":85,"offset":74}}"#;

fn decode(wire: &str) -> Result<DesignRevolveConstruction, String> {
    serde_json::from_str(wire).map_err(|error| error.to_string())
}

#[test]
fn a_construction_states_exactly_one_travel() {
    for wire in [
        format!("{PREFIX},{OWNER}}}"),
        format!(r#"{PREFIX},"angle":1.5,{ONE_SIDED},{OWNER}}}"#),
    ] {
        let error = decode(&wire).expect_err("travel");
        assert!(
            error.contains("exactly one of angle and targets"),
            "{error}"
        );
    }
}
