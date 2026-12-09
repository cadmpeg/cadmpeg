// SPDX-License-Identifier: Apache-2.0
//! Bundle refusal kinds, the root STEP asset, and STEP text admission.
use crate::test_support::review::{decode, edit, members, validate};
use crate::test_support::{codec, fixture, Charge};
use cadmpeg_core::json;
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::{Codec, DecodeFailure, DecodeOptions};
use std::io::{Cursor, Write};

const ROOT_STEP: &str = "partstudios/studio/export.step";

fn refusal(bytes: &[u8]) -> CodecError {
    match codec().decode(&mut Cursor::new(bytes), &DecodeOptions::default()) {
        Err(DecodeFailure::Codec(error)) => error,
        Err(other) => panic!("the decode refuses through the codec: {other}"),
        Ok(_) => panic!("the decode refuses the bundle"),
    }
}

/// The message of an unsupported-dialect refusal and its primary dialect.
/// The refusal identifies the dialect it refused, not an admitted one.
fn unsupported(error: CodecError) -> (String, String) {
    let CodecError::UnsupportedDialect { dialects, message } = error else {
        panic!("a refusal that is not damage is an unsupported dialect: {error}")
    };
    assert_eq!(
        dialects.primary().admission(),
        &cadmpeg_core::dialect::Admission::Refused
    );
    (message, dialects.primary().dialect().as_str().to_owned())
}

#[test]
fn inconsistent_manifest_decodes_with_a_named_loss() {
    let bytes = edit(&fixture("plate-fillet"), |path, response| {
        if path == "manifest.json" {
            response["consistent"] = json!(false);
        }
    });
    let result = decode(&bytes);
    assert_eq!(result.ir().design.features.len(), 3);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert!(result.report().losses.iter().any(|loss| {
        crate::loss::OnshapeLossCode::RecordMalformed.matches(loss)
            && loss.message.contains("bundle consistency is false")
    }));
    validate(result);
}

#[test]
fn unsupported_schema_is_refused_as_unsupported_input() {
    let bytes = edit(&fixture("plate-fillet"), |path, response| {
        if path == "manifest.json" {
            response["schema"] = json!("dutchman.onshape-bundle/2");
        }
    });
    let (_, dialect) = unsupported(refusal(&bytes));
    assert_eq!(dialect, "onshape:unknown");
}

#[test]
fn bundle_without_history_or_geometry_is_refused_as_unsupported_input() {
    let bytes = members(
        &edit(&fixture("plate-fillet"), |path, response| {
            if path.ends_with("features.json") {
                response["features"] = json!([]);
            }
        }),
        |members| {
            members.remove(ROOT_STEP);
        },
    );
    let error = refusal(&bytes);
    let CodecError::UnsupportedDialect { dialects, .. } = &error else {
        panic!("a bundle without history or geometry is an unsupported dialect: {error}")
    };
    assert_eq!(
        dialects
            .primary()
            .declared()
            .values()
            .map(String::as_str)
            .collect::<Vec<_>>(),
        ["dutchman.onshape-bundle/1"]
    );
    let (message, dialect) = unsupported(error);
    assert_eq!(message, "Onshape bundle has no history or final geometry");
    assert_eq!(dialect, "onshape:bundle-1");
}

#[test]
fn over_limit_manifest_is_refused_as_unsupported_input() {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file(
        "manifest.json",
        zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated),
    )
    .unwrap();
    zip.write_all(&vec![b' '; (32 << 20) + 1]).unwrap();
    let (message, _) = unsupported(refusal(&zip.finish().unwrap().into_inner()));
    assert!(message.contains("the expanded data exceeds the bundle limit"));
}

#[test]
fn over_limit_member_count_is_refused_as_unsupported_input() {
    let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
    for index in 0..4097 {
        zip.start_file(
            format!("member-{index}"),
            zip::write::SimpleFileOptions::default()
                .compression_method(zip::CompressionMethod::Stored),
        )
        .unwrap();
    }
    let (message, _) = unsupported(refusal(&zip.finish().unwrap().into_inner()));
    assert!(message.contains("the ZIP directory exceeds the bundle limits"));
}

#[test]
fn broken_zip_and_missing_manifest_stay_malformed() {
    assert!(matches!(
        refusal(b"PK\x03\x04broken"),
        CodecError::Malformed(_)
    ));
    let bytes = members(&fixture("plate-fillet"), |members| {
        members.remove("manifest.json");
    });
    assert!(matches!(refusal(&bytes), CodecError::Malformed(_)));
}

#[test]
fn broken_manifest_json_stays_malformed() {
    let bytes = members(&fixture("plate-fillet"), |members| {
        members.insert("manifest.json".into(), b"{\"schema\": }".to_vec());
    });
    assert!(matches!(refusal(&bytes), CodecError::Malformed(_)));
}

#[test]
fn root_part_studio_step_asset_is_named_by_the_root_element() {
    let result = decode(&fixture("plate-fillet"));
    let ir = result.ir();
    let root = ir
        .model
        .product_definitions
        .iter()
        .find(|definition| definition.is_root())
        .expect("root definition");
    let cadmpeg_ir::products::Storage::File { document, .. } = &root.storage else {
        panic!("the root definition is stored in the root file")
    };
    let element = document.object.as_ref().expect("root element").as_str();
    assert_eq!(element, "studio");
    let asset = ir
        .model
        .assets
        .iter()
        .find(|asset| {
            asset
                .name
                .as_ref()
                .map(cadmpeg_core::text::NonBlankString::as_str)
                == Some(format!("partstudios/{element}/export.step").as_str())
        })
        .expect("root STEP asset");
    assert_eq!(
        asset
            .media_type
            .as_ref()
            .map(cadmpeg_core::text::NonBlankString::as_str),
        Some("application/step")
    );
    validate(result);
}

#[test]
fn non_utf8_step_keeps_final_geometry_with_a_text_loss() {
    let bytes = members(&fixture("plate-fillet"), |members| {
        let step = members.get_mut(ROOT_STEP).expect("root STEP member");
        let at = step
            .windows(5)
            .position(|w| w == b"DATA;")
            .expect("data section")
            + 5;
        step.splice(at..at, b"\n/* \xE9 */".iter().copied());
        assert!(std::str::from_utf8(step).is_err());
    });
    let result = decode(&bytes);
    assert_eq!(result.ir().geometry.bodies.len(), 1);
    assert_eq!(result.ir().design.features.len(), 3);
    let losses = &result.report().losses;
    assert!(losses.iter().any(|note| {
        crate::test_support::states(
            "onshape/step.source-text-unavailable",
            Charge::Note,
            &note.code.to_string(),
            &note.message,
        ) && note.message.contains(ROOT_STEP)
    }));
    assert!(!losses.iter().any(|note| {
        crate::test_support::states(
            "onshape/step.unreadable",
            Charge::Any,
            &note.code.to_string(),
            &note.message,
        )
    }));
    assert!(result.ir().model.assets.iter().any(|asset| asset
        .name
        .as_ref()
        .map(cadmpeg_core::text::NonBlankString::as_str)
        == Some(ROOT_STEP)));
    validate(result);
}
