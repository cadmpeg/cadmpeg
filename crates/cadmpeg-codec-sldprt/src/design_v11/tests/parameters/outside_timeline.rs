// SPDX-License-Identifier: Apache-2.0
//! Dimensions of a feature-tree node that is no timeline member.

use super::*;
use crate::test_support::history::with_history;

/// A reference dimension of the annotations node states no design parameter,
/// and the note names its decoder's parameter.
#[test]
fn a_dimension_of_the_annotations_node_is_named_in_a_note() {
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&with_history(
                sldprt_with_body(&triangle_body()),
                br#"<Keywords Name="Bracket">
                    <Feature Name="Annotations" Type="Annotations" id="101">
                        <Dimension Name="RD1">7.5mm</Dimension>
                    </Feature>
                    <Extrusion Name="Boss" Type="BossExtrude" id="7">
                        <Dimension Name="D1">12.5mm</Dimension>
                    </Extrusion>
                </Keywords>"#,
                &[("moDetailCabinet_c", "Annotations", 101)],
            ))),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = result.ir();
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let parameters = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &native.feature_histories,
    )
    .unwrap();
    let parameter = parameters
        .iter()
        .find(|parameter| parameter.name == "RD1")
        .unwrap();
    assert!(ir
        .design
        .parameters
        .iter()
        .all(|stated| stated.id != parameter.id));
    let note = note_of(
        &result.report().losses,
        SldprtLossCode::DesignParameterOwnerOutsideTimeline,
    )
    .expect("the note names the dimension");
    assert!(
        note.message.ends_with(parameter.id.as_str()),
        "{}",
        note.message
    );
    assert_eq!(
        parameter_named(ir, "D1").name.as_ref().unwrap().as_str(),
        "D1"
    );
}

#[test]
fn every_dimension_of_a_large_annotations_node_is_named() {
    use std::fmt::Write;
    let mut dimensions = String::new();
    for i in 0..19 {
        write!(dimensions, "<Dimension Name=\"D{i}\">7.5mm</Dimension>").unwrap();
    }
    let xml = format!("<Keywords Name=\"Part\"><Feature Name=\"Annotations\" Type=\"Annotations\" id=\"101\">{dimensions}</Feature><Extrusion Name=\"Boss\" Type=\"BossExtrude\" id=\"7\"/></Keywords>");
    let source = with_history(
        sldprt_with_body(&triangle_body()),
        xml.as_bytes(),
        &[("moDetailCabinet_c", "Annotations", 101)],
    );
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&source)),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = result.ir();
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let parameters = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &native.feature_histories,
    )
    .unwrap();
    assert_eq!(parameters.len(), 19);
    for parameter in &parameters {
        assert!(
            result.report().losses.iter().any(|note| note.code
                == SldprtLossCode::DesignParameterOwnerOutsideTimeline.kind()
                && note.message.contains(parameter.id.as_str())),
            "missing {} in {:?}",
            parameter.id,
            result.report().losses
        );
    }
}

/// A feature node under the annotations node states no design feature, a
/// note names it, and the note on its dimension names its owner as a feature
/// under that node.
#[test]
fn a_feature_under_the_annotations_node_is_named_with_its_dimension() {
    let result = SldprtCodec
        .decode(
            &mut Cursor::new(native_envelope_fixture(&with_history(
                sldprt_with_body(&triangle_body()),
                br#"<Keywords Name="Bracket">
                    <Feature Name="Annotations" Type="Annotations" id="101">
                        <Extrusion Name="Hidden" Type="BossExtrude" id="12">
                            <Dimension Name="D3">4mm</Dimension>
                        </Extrusion>
                    </Feature>
                    <Extrusion Name="Boss" Type="BossExtrude" id="7">
                        <Dimension Name="D1">12.5mm</Dimension>
                    </Extrusion>
                </Keywords>"#,
                &[("moDetailCabinet_c", "Annotations", 101)],
            ))),
            &DecodeOptions::default(),
        )
        .unwrap();
    let ir = result.ir();
    let losses = &result.report().losses;
    let native = crate::test_support::native::load_under(
        ir.native.namespace_any("sldprt").unwrap(),
        cadmpeg_core::decode::ResourceLimits::default(),
        ir.tolerances.linear,
    )
    .unwrap();
    let hidden = native
        .feature_histories
        .iter()
        .flat_map(|history| &history.features)
        .find(|feature| feature.name == "Hidden")
        .unwrap();
    let hidden = crate::history::project::neutral_feature_id(&hidden.id).unwrap();
    assert!(ir
        .design
        .features
        .iter()
        .all(|feature| feature.id != hidden));
    let note = note_of(losses, SldprtLossCode::DesignFeatureOutsideTimeline)
        .expect("the note names the feature");
    assert!(
        note.message.starts_with("1 feature nodes") && note.message.ends_with(hidden.as_str()),
        "{}",
        note.message
    );
    let parameters = crate::history::parameters::project_parameters(
        &cadmpeg_core::decode::test_support::service_decode_context(),
        &native.feature_histories,
    )
    .unwrap();
    let dimension = parameters
        .iter()
        .find(|parameter| parameter.name == "D3")
        .unwrap();
    let [owner] = losses
        .iter()
        .filter(|loss| loss.code == SldprtLossCode::DesignParameterOwnerOutsideTimeline.kind())
        .collect::<Vec<_>>()[..]
    else {
        panic!("one note: {losses:#?}");
    };
    assert!(
        owner
            .message
            .contains("owner is a feature under a feature-tree node")
            && owner.message.ends_with(dimension.id.as_str()),
        "{}",
        owner.message
    );
}
