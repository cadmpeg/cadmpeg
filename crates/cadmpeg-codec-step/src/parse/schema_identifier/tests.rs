// SPDX-License-Identifier: Apache-2.0
//! Schema identifier grammar table.
//!
//! The classifier is a total pure function over the identifier text. This table
//! states one form for each grammar rule. The `FILE_SCHEMA` diagnostic surface
//! that reads the recoverable form is pinned in `parse/tests/envelope.rs`.

use super::AdmittedSchemaIdentifier;

/// The admitted form of one identifier, as one comparable value.
#[derive(Debug, PartialEq, Eq)]
enum Admitted {
    /// The classifier rejects the identifier.
    Rejected,
    /// The schema name and the optional object identifier are both valid.
    Valid,
    /// The object identifier holds an out-of-range component. The fields are
    /// the schema name and the first out-of-range component in source order.
    OutOfRange(String, String),
}

fn admitted(identifier: &str) -> Admitted {
    let Some(admitted) = AdmittedSchemaIdentifier::admit(identifier.to_owned()) else {
        return Admitted::Rejected;
    };
    assert_eq!(
        admitted.text(),
        identifier,
        "the admission keeps the source text"
    );
    match admitted.out_of_range() {
        None => Admitted::Valid,
        Some((name, component)) => Admitted::OutOfRange(name.to_owned(), component.to_owned()),
    }
}

#[test]
fn admitted_identifiers_keep_numeric_components_with_named_roots() {
    let admitted = AdmittedSchemaIdentifier::admit("AP242 { iso 0 10303 442 4 1 4 }".to_owned())
        .expect("named ISO root is admitted");
    assert_eq!(
        admitted.numeric_object_identifier().as_deref(),
        Some([1, 0, 10303, 442, 4, 1, 4].as_slice())
    );
}

#[test]
fn classifier_rejects_identifiers_that_do_not_parse() {
    let cases = [
        // A negative number has no leading zero either, so `-01` is not a
        // component number and the component has no form.
        "AP242 { 1 0 10303 442 -01 1 4 }",
        // An ASN.1 identifier uses letters, digits, and hyphens only.
        "AP242 { 1 0 10303 442 invalid_ 1 4 }",
        // An ASN.1 identifier starts with a lowercase letter, so an uppercase
        // spelling of a registered identifier has no component form. The
        // identifier does not parse, so the range rule does not apply to it.
        "AP242 { ISO 40 }",
        "AP242 { Iso 40 }",
        // A numeric component has no leading zero.
        "AP242 { 01 0 }",
        // An object identifier has at least two components.
        "AP242 { 1 }",
        // An identifier that opens a brace closes it at the end.
        "AP242 { 1 40",
        // A schema name is an EXPRESS simple_id: a letter, then letters,
        // digits, or underscores.
        "9AP242",
        "_AP242",
        "",
    ];
    for identifier in cases {
        assert_eq!(admitted(identifier), Admitted::Rejected, "{identifier}");
    }
}

#[test]
fn classifier_admits_a_negative_version_only_for_the_ap214_committee_draft() {
    for draft in [
        "AUTOMOTIVE_DESIGN_CC2 { 1 2 10303 214 -1 1 5 4 }",
        "automotive_design_cc2{1  2 10303 214 -1 1 5 4}",
    ] {
        assert_eq!(admitted(draft), Admitted::Valid, "{draft}");
    }
    for (other, name) in [
        (
            "AUTOMOTIVE_DESIGN { 1 2 10303 214 -1 1 5 4 }",
            "AUTOMOTIVE_DESIGN",
        ),
        (
            "AUTOMOTIVE_DESIGN_CC2 { 1 2 10303 203 -1 1 5 4 }",
            "AUTOMOTIVE_DESIGN_CC2",
        ),
        (
            "AUTOMOTIVE_DESIGN_CC2 { 1 2 10303 214 -1 1 5 }",
            "AUTOMOTIVE_DESIGN_CC2",
        ),
    ] {
        assert_eq!(
            admitted(other),
            Admitted::OutOfRange(name.to_owned(), "-1".to_owned()),
            "{other}"
        );
    }
}
