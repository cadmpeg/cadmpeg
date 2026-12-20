// SPDX-License-Identifier: Apache-2.0
#[test]
#[cfg(target_pointer_width = "64")]
fn binomial_coefficient_refuses_inexact_factor() {
    assert_eq!(
        super::super::binomial_coefficient(9_007_199_254_740_993, 1),
        None
    );
}
