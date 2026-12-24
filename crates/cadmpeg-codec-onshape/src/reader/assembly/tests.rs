// SPDX-License-Identifier: Apache-2.0

#[test]
fn a_fetched_external_studio_keeps_its_member_prefix() {
    assert_eq!(super::studio_prefix("external/0"), "external/0");
    assert_eq!(
        super::studio_prefix("0123456789abcdef01234567"),
        "partstudios/0123456789abcdef01234567"
    );
}
