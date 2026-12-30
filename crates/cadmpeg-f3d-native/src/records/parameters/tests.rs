// SPDX-License-Identifier: Apache-2.0

use super::DesignParameterSource;

#[test]
fn a_source_without_an_owner_is_a_user_parameter_in_every_language() {
    for kind in ["User Parameter", "Benutzerparameter"] {
        let source = DesignParameterSource::new(kind.to_owned(), None, None).unwrap();
        assert!(
            matches!(source, DesignParameterSource::User { .. }),
            "{kind}: {source:?}"
        );
    }
}
