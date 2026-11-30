// SPDX-License-Identifier: Apache-2.0

use super::*;

#[test]
fn semantic_writer_keeps_stored_linear_pattern_instances_and_names_omissions() {
    use cadmpeg_ir::features::{
        patterns::{PatternKind, PatternTransform},
        FeatureDefinition, FeatureOperation,
    };
    let mut source = sldprt_with_body(&triangle_body());
    source.extend(make_block(0x42, "swXmlContents/KeyWords", br#"<Keywords>
        <Feature Name="Seed" Type="NativeSeed" id="7"/>
        <Pattern Name="Rows" Type="LinearPattern" id="18" Seeds="7" Direction="1,0,0"><Dimension Name="Count">3</Dimension><Dimension Name="Spacing">10mm</Dimension></Pattern>
    </Keywords>"#));
    let decoded = SldprtCodec
        .decode(
            &mut Cursor::new(crate::test_support::container::native_envelope_fixture(
                &source,
            )),
            &DecodeOptions::default(),
        )
        .unwrap();
    let mut decoded = cadmpeg_test_support::EditableDecodeResult::from(decoded);
    decoded.ir_mut().model.features[1]
        .evaluation
        .edit(|definition, _| {
            let FeatureDefinition::Operation(FeatureOperation::Pattern { pattern, .. }) =
                definition
            else {
                panic!("pattern");
            };
            let mut transform = pattern.definition().clone();
            let PatternTransform::Linear {
                omitted_instances, ..
            } = &mut transform
            else {
                panic!("linear pattern");
            };
            omitted_instances.push([1, 0]);
            *pattern = PatternKind::new(transform).unwrap();
        });
    let (unwritten, _) =
        crate::test_support::unwritten_feature_edits(decoded.ir(), decoded.source_fidelity());
    assert!(
        unwritten
            .iter()
            .any(|message| message.contains("omitted pattern instances")),
        "{unwritten:?}"
    );
}
