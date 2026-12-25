// SPDX-License-Identifier: Apache-2.0

use super::classify;
use super::registry_ids::{USD_UNKNOWN, USD_USDA_1_3};
use crate::detect::{Cookie, Header};
use crate::loss::UsdLossCode;

#[test]
fn an_undeclared_text_version_names_the_grammar_it_borrows() {
    let (matched, loss) = classify(&Header::Text {
        cookie: Cookie::Usda,
        version: "9.9".to_owned(),
    })
    .unwrap();
    assert_eq!(matched.dialect(), &USD_UNKNOWN);
    assert_eq!(matched.using(), Some(USD_USDA_1_3));
    assert_eq!(
        matched.declared().values().collect::<Vec<_>>(),
        ["#usda 9.9"]
    );
    assert_eq!(
        loss.map(|loss| loss.code),
        Some(UsdLossCode::SourceDialectUnverified.kind())
    );
}
