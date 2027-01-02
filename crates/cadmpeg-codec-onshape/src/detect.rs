// SPDX-License-Identifier: Apache-2.0
//! ZIP-prefix and complete-bundle recognition.
use cadmpeg_container::{LocalMember, PackagePolicy};
use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::codec::Confidence;

pub(super) fn prefix(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Confidence, CodecError> {
    let mut manifest = false;
    let mut features = false;
    let mut rollback = false;
    let mut assembly = false;
    PackagePolicy {
        forbids: |_: &str| false,
        identifies: |name: &str| {
            manifest |= name == "manifest.json";
            features |= name.starts_with("partstudios/") && name.ends_with("/features.json");
            rollback |=
                name.starts_with("partstudios/") && name.ends_with("/bodydetails/index.json");
            assembly |= name.starts_with("assemblies/") && name.ends_with("/definition.json");
            manifest && (assembly || features && rollback)
        },
        proves: |_: &LocalMember<'_>| Ok(false),
        member_limit: usize::MAX,
        named: Confidence::Medium,
        bare: Confidence::Low,
        forbidden: Confidence::No,
    }
    .confidence(ctx, root.window())
}

pub(super) fn whole(ctx: &DecodeContext<'_>, root: View<'_>) -> Result<Confidence, CodecError> {
    let manifest = match crate::archive::manifest(ctx, root) {
        Ok(value) => value,
        Err(crate::error::Error::Codec(
            error @ (CodecError::ResourceLimit(_) | CodecError::NotImplemented(_)),
        )) => return Err(error),
        Err(_) => return prefix(ctx, root),
    };
    Ok(if crate::dialect::is_schema_1(&manifest["schema"]) {
        Confidence::High
    } else {
        Confidence::Low
    })
}

#[cfg(test)]
mod tests {
    use super::prefix;
    use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy};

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

    #[test]
    fn detects_truncated_prefix_without_footer_from_local_headers() {
        use std::io::{Cursor, Write};
        let mut zip = zip::ZipWriter::new(Cursor::new(Vec::new()));
        let opts = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored);
        zip.start_file("manifest.json", opts).unwrap();
        zip.write_all(b"{}").unwrap();
        zip.start_file("assemblies/assembly/definition.json", opts)
            .unwrap();
        zip.write_all(b"{}").unwrap();
        zip.start_file("partstudios/large/blob.bin", opts).unwrap();
        zip.write_all(&vec![0_u8; 256 * 1024]).unwrap();
        let bytes = zip.finish().unwrap().into_inner();
        let prefix_bytes = &bytes[..128 * 1024];
        let arena = DecodeArena::new();
        let policy = DecodePolicy::default();
        let (ctx, root) = DecodeContext::from_root_bytes(prefix_bytes, &arena, &policy).unwrap();
        assert_eq!(
            prefix(&ctx, root).unwrap(),
            cadmpeg_ir::codec::Confidence::Medium
        );
        ctx.finish_session().unwrap();
    }
}
