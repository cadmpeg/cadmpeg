// SPDX-License-Identifier: Apache-2.0
//! ZIP-prefix and complete-bundle recognition.
use cadmpeg_container::ArchiveSnapshot;
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

pub(super) fn prefix(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Confidence, CodecError> {
    // The directory image of a source longer than the prefix has no local frame.
    let framed = root.window().starts_with(b"PK\x03\x04");
    let unproven = if framed {
        Confidence::Low
    } else {
        Confidence::No
    };
    if !ArchiveSnapshot::has_footer(root.window()) {
        return Ok(unproven);
    }
    if framed && crate::archive::directory(root).is_none() {
        return Ok(unproven);
    }
    let mut manifest = false;
    let mut features = false;
    let mut rollback = false;
    let mut assembly = false;
    let named = ArchiveSnapshot::contains_matching_name(ctx, root, |name| {
        manifest |= name == "manifest.json";
        features |= name.starts_with("partstudios/") && name.ends_with("/features.json");
        rollback |= name.starts_with("partstudios/") && name.ends_with("/bodydetails/index.json");
        assembly |= name.starts_with("assemblies/") && name.ends_with("/definition.json");
        manifest && (assembly || features && rollback)
    });
    match named {
        Ok(true) => Ok(Confidence::Medium),
        Err(error @ CodecError::ResourceLimit(_)) => Err(error),
        Ok(false) | Err(_) => Ok(unproven),
    }
}

pub(super) fn whole(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Confidence, CodecError> {
    let manifest = match crate::archive::manifest(ctx, root) {
        Ok(value) => value,
        Err(crate::error::Error::Codec(
            error @ (CodecError::ResourceLimit(_) | CodecError::NotImplemented(_)),
        )) => return Err(error),
        Err(_) => return prefix(ctx, root),
    };
    Ok(if crate::archive::is_schema_1(&manifest["schema"]) {
        Confidence::High
    } else {
        Confidence::Low
    })
}

#[cfg(test)]
mod tests {
    use super::{prefix, whole};
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

    #[test]
    fn schema_version_1_spellings_have_high_confidence() {
        for schema in crate::archive::SCHEMAS {
            let bytes = crate::test_support::assembly::edited(
                crate::test_support::assembly::definition(),
                |members| members["manifest.json"]["schema"] = schema.into(),
            );
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
            assert_eq!(
                whole(&ctx, root).unwrap(),
                cadmpeg_ir::codec::Confidence::High
            );
            ctx.finish_session().unwrap();
        }
    }

    #[test]
    fn an_assembly_definition_beside_a_manifest_identifies_a_bundle_without_part_studios() {
        use std::io::{Cursor, Write};
        let archive = |names: &[&str]| {
            let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
            for name in names {
                zip.start_file(*name, zip::write::SimpleFileOptions::default())
                    .unwrap();
                zip.write_all(b"{}").unwrap();
            }
            zip.finish().unwrap().into_inner()
        };
        let definition = "assemblies/assembly/definition.json";
        for (names, expected) in [
            (
                vec!["manifest.json", definition],
                cadmpeg_ir::codec::Confidence::Medium,
            ),
            (vec!["manifest.json"], cadmpeg_ir::codec::Confidence::Low),
            (vec![definition], cadmpeg_ir::codec::Confidence::Low),
        ] {
            let bytes = archive(&names);
            let arena = DecodeArena::new();
            let policy = DecodePolicy::default();
            let (ctx, root) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
            assert_eq!(prefix(&ctx, root).unwrap(), expected, "{names:?}");
            ctx.finish_session().unwrap();
        }
    }
}
