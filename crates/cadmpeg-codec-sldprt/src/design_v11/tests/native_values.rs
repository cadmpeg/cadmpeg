// SPDX-License-Identifier: Apache-2.0
//! Features that keep their native kind.

use super::*;

/// The loss names each feature that keeps a kind with values or children of its
/// own, and no other record: a cell of a table holds its text alone.
#[test]
fn a_native_kind_with_values_of_its_own_is_named() {
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        br#"<Keywords Name="Part">
            <Feature Name="Odd" Type="CustomOperation" id="11" Mode="custom"/>
            <Feature Name="Bare" Type="Localized" id="12"/>
            <Cell Name="Text" id="13">TOLERANCES</Cell>
        </Keywords>"#,
        &[],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let id = |name| feature_named(result.ir(), name).id.as_str();
    let note = noted(
        &result.report().losses,
        SldprtLossCode::FeatureNativeKindRetained,
    );
    let message = &note.unwrap().message;
    assert!(message.contains(id("Odd")), "{message}");
    assert!(!message.contains(id("Bare")), "{message}");
    assert!(!message.contains(id("Text")), "{message}");
}
