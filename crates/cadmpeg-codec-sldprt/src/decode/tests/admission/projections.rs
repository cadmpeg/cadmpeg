// SPDX-License-Identifier: Apache-2.0
//! Decode projection resource admission tests.

use crate::loss::SldprtLossCode;
use crate::test_support::container::make_block;
use crate::test_support::container::outer_header;
use crate::SldprtCodec;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use std::io::Cursor;

#[test]
fn a_parameter_expression_past_the_nesting_limit_is_unevaluated() {
    let mut source = outer_header();
    source.extend(make_block(
        0x43, "swXmlContents/KeyWords",
        br#"<Keywords><Feature Name="Equations" Type="EquationDriven" id="10"><Dimension Name="A">- - - - - - - - - - - - 1</Dimension></Feature></Keywords>"#,
    ));
    let mut options = DecodeOptions::default();
    options.policy.limits.max_recursion_depth = 8;
    let decoded = SldprtCodec
        .decode(&mut Cursor::new(&source), &options)
        .expect("one deep formula costs only its own value");
    let code = SldprtLossCode::ParameterUnevaluated.kind();
    assert!(decoded.report().losses.iter().any(|loss| loss.code == code));
}
