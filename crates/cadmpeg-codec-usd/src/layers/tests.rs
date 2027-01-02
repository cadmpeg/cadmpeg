// SPDX-License-Identifier: Apache-2.0

use cadmpeg_core::decode::{u64_from_index, DecodeArena, DecodeContext, DecodePolicy};

use super::load;
use crate::test_support::{parse_layer, Files};

const ROOT: &str = "#usda 1.0\n(\n    subLayers = [@./base.usda@, @./absent.usda@]\n)\ndef Xform \"A\" (\n    references = @./part.usda@\n)\n{\n}\n";

#[test]
fn named_layers_open_once_through_every_layer_that_names_them() {
    let files = Files(vec![
        (
            "base.usda",
            "#usda 1.0\ndef Xform \"B\" (\n    references = @./part.usda@</B>\n)\n{\n}\n"
                .as_bytes(),
        ),
        ("part.usda", "#usda 1.0\ndef Xform \"B\"\n{\n}\n".as_bytes()),
    ]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(ROOT.as_bytes(), &arena, &policy).unwrap();
    let ctx = ctx.with_companions(&files);
    let root = parse_layer(&ctx, ROOT.as_bytes()).unwrap();
    let layers = load(&ctx, root, None).unwrap();
    assert_eq!(layers.all.len(), 3);
    let base = layers.resolve(0, "./base.usda").unwrap();
    let part = layers.resolve(0, "./part.usda").unwrap();
    assert_eq!(layers.resolve(base, "./part.usda"), Some(part));
    assert_eq!(layers.stack(0), vec![0, base]);
    assert!(layers.unavailable.contains_key("./absent.usda"));
    ctx.finish_session().unwrap();
}

#[test]
fn a_layer_that_several_layers_name_is_charged_to_the_input_budget_once() {
    let root = "#usda 1.0\n(\n    subLayers = [@./a.usda@, @./b.usda@, @./c.usda@]\n)\n";
    let user = "#usda 1.0\ndef Xform \"User\" (\n    references = @./library.usda@\n)\n{\n}\n";
    let library = "#usda 1.0\ndef Xform \"Library\"\n{\n}\n";
    let files = Files(vec![
        ("a.usda", user.as_bytes()),
        ("b.usda", user.as_bytes()),
        ("c.usda", user.as_bytes()),
        ("library.usda", library.as_bytes()),
    ]);
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_input_bytes = u64_from_index(root.len() + 3 * user.len() + library.len());
    let (ctx, _) = DecodeContext::from_root_bytes(root.as_bytes(), &arena, &policy).unwrap();
    let ctx = ctx.with_companions(&files);
    let root = parse_layer(&ctx, root.as_bytes()).unwrap();
    let layers = load(&ctx, root, None).expect("each file is charged once");
    assert_eq!(layers.all.len(), 5);
    assert!(layers.unavailable.is_empty());
    let referrers: Vec<usize> = ["./a.usda", "./b.usda", "./c.usda"]
        .into_iter()
        .map(|asset| layers.resolve(0, asset).unwrap())
        .collect();
    let library = layers.resolve(referrers[0], "./library.usda").unwrap();
    for referrer in referrers {
        assert_eq!(layers.resolve(referrer, "./library.usda"), Some(library));
    }
    ctx.finish_session().unwrap();
}

#[test]
fn a_package_relative_asset_path_is_reported_as_unavailable() {
    let root = "#usda 1.0\n(\n    subLayers = [@pkg.usdz[sub.usda]@]\n)\ndef Xform \"A\" (\n    references = @pkg.usdz[part.usda]@\n)\n{\n}\n";
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root_view) =
        DecodeContext::from_root_bytes(root.as_bytes(), &arena, &policy).unwrap();
    let _ = root_view;
    let parsed = parse_layer(&ctx, root.as_bytes()).unwrap();
    let layers = load(&ctx, parsed, None).unwrap();
    assert!(
        layers.unavailable.contains_key("pkg.usdz[sub.usda]"),
        "{:?}",
        layers.unavailable
    );
    assert!(
        layers.unavailable.contains_key("pkg.usdz[part.usda]"),
        "{:?}",
        layers.unavailable
    );
    ctx.finish_session().unwrap();
}

#[test]
fn a_usdz_root_layer_named_by_a_companion_loads_once() {
    let root_text = b"#usda 1.0\n(\n    subLayers = [@sub.usda@]\n)\ndef Xform \"Root\" {\n}\n";
    let sub_text = b"#usda 1.0\n(\n    subLayers = [@root.usda@]\n)\ndef Xform \"Sub\" {\n}\n";
    let (bytes, _) = crate::usdz::package(&[("root.usda", root_text), ("sub.usda", sub_text)]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, root_view) = DecodeContext::from_root_bytes(&bytes, &arena, &policy).unwrap();
    let mut source = crate::usdz::source::source(&ctx, root_view, None).unwrap();
    let root = crate::usdz::source::parse(&ctx, &mut source, None).unwrap();
    let layers = load(&ctx, root, source.package.take()).unwrap();
    assert_eq!(layers.all.len(), 2);
    assert_eq!(layers.stack(0), vec![0, 1]);
    ctx.finish_session().unwrap();
}

#[test]
fn a_companion_usdz_root_layer_named_by_its_sublayer_loads_once() {
    let pkg_root = b"#usda 1.0\n(\n    subLayers = [@sub.usda@]\n)\ndef Xform \"PkgRoot\" {\n}\n";
    let pkg_sub =
        b"#usda 1.0\n(\n    subLayers = [@pkg_root.usda@]\n)\ndef Xform \"PkgSub\" {\n}\n";
    let (pkg_bytes, _) =
        crate::usdz::package(&[("pkg_root.usda", pkg_root), ("sub.usda", pkg_sub)]);
    let pkg_bytes: &'static [u8] = Box::leak(pkg_bytes.into_boxed_slice());
    let root_text = "#usda 1.0\n(\n    subLayers = [@./pkg.usdz@]\n)\ndef Xform \"Top\" {\n}\n";
    let files = Files(vec![("pkg.usdz", pkg_bytes)]);
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(root_text.as_bytes(), &arena, &policy).unwrap();
    let ctx = ctx.with_companions(&files);
    let root = parse_layer(&ctx, root_text.as_bytes()).unwrap();
    let layers = load(&ctx, root, None).unwrap();
    assert_eq!(layers.all.len(), 3);
    assert_eq!(layers.stack(0), vec![0, 1, 2]);
    ctx.finish_session().unwrap();
}

#[derive(Debug)]
struct RootedFiles {
    root_id: &'static str,
    files: Files,
}

impl cadmpeg_core::decode::Companions for RootedFiles {
    fn root_id(&self) -> Option<String> {
        Some(self.root_id.to_owned())
    }

    fn locate(
        &self,
        anchor: Option<&str>,
        path: &str,
    ) -> Result<String, cadmpeg_core::decode::CompanionError> {
        self.files.locate(anchor, path)
    }

    fn open(
        &self,
        anchor: Option<&str>,
        path: &str,
        max_bytes: u64,
    ) -> Result<cadmpeg_core::decode::Companion, cadmpeg_core::decode::CompanionError> {
        self.files.open(anchor, path, max_bytes)
    }
}

#[test]
fn a_loose_root_file_named_by_a_companion_loads_once() {
    let root_text = b"#usda 1.0\n(\n    subLayers = [@./sub.usda@]\n)\ndef Xform \"Root\" {\n}\n";
    let sub_text = b"#usda 1.0\n(\n    subLayers = [@./root.usda@]\n)\ndef Xform \"Sub\" {\n}\n";
    let files = RootedFiles {
        root_id: "root.usda",
        files: Files(vec![("root.usda", root_text), ("sub.usda", sub_text)]),
    };
    let arena = DecodeArena::new();
    let policy = DecodePolicy::default();
    let (ctx, _) = DecodeContext::from_root_bytes(root_text, &arena, &policy).unwrap();
    let ctx = ctx.with_companions(&files);
    let root = parse_layer(&ctx, root_text).unwrap();
    let layers = load(&ctx, root, None).unwrap();
    assert_eq!(layers.all.len(), 2);
    assert_eq!(layers.stack(0), vec![0, 1]);
    ctx.finish_session().unwrap();
}

#[test]
fn a_corrupt_usdz_companion_layer_or_texture_is_reported_without_refusing_the_mesh() {
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};

    let bad_crc = |name: &'static str, bytes: &'static [u8]| {
        let mut entry = RawEntry::stored(name, bytes);
        entry.crc32 ^= 1;
        entry
    };
    let root_layer = b"#usda 1.0\n(\n    subLayers = [@./sub.usda@]\n)\ndef Mesh \"M\"\n{\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n    int[] faceVertexCounts = [3]\n    int[] faceVertexIndices = [0, 1, 2]\n}\n";
    let with_bad_layer = archive(&[
        RawEntry::stored("root.usda", root_layer),
        bad_crc("sub.usda", b"#usda 1.0\ndef Xform \"S\" {}\n"),
    ]);
    let decoded = crate::test_support::decode_bytes(&with_bad_layer);
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    assert!(decoded.report().losses.iter().any(|loss| {
        loss.code == crate::loss::UsdLossCode::CompositionLayerUnavailable.kind()
            && loss.message.contains("sub.usda")
    }));

    let root_tex = b"#usda 1.0\ndef Mesh \"M\"\n{\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n    int[] faceVertexCounts = [3]\n    int[] faceVertexIndices = [0, 1, 2]\n    rel material:binding = </Mat>\n}\ndef Material \"Mat\"\n{\n    token outputs:surface.connect = </Mat/P.outputs:surface>\n    def Shader \"P\"\n    {\n        uniform token info:id = \"UsdPreviewSurface\"\n        color3f inputs:diffuseColor.connect = </Mat/T.outputs:rgb>\n        token outputs:surface\n    }\n    def Shader \"T\"\n    {\n        uniform token info:id = \"UsdUVTexture\"\n        asset inputs:file = @./tex.png@\n        float3 outputs:rgb\n    }\n}\n";
    let with_bad_tex = archive(&[
        RawEntry::stored("root.usda", root_tex),
        bad_crc("tex.png", b"\x89PNG\r\n\x1a\n"),
    ]);
    let decoded = crate::test_support::decode_bytes(&with_bad_tex);
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| { loss.message.contains("tex.png") }));
}

#[test]
fn usdz_expand_part_limit_isolates_companion_layer_without_fusing_session() {
    use cadmpeg_core::decode::{DecodePolicy, ResourceLimits};
    use cadmpeg_ir::codec::{Codec, DecodeOptions};
    use cadmpeg_test_support::zip_fixture::{archive, RawEntry};
    use std::io::Cursor;

    let root_layer = b"#usda 1.0\n(\n    subLayers = [@./sub.usda@]\n)\ndef Mesh \"M\"\n{\n    point3f[] points = [(0, 0, 0), (1, 0, 0), (0, 1, 0)]\n    int[] faceVertexCounts = [3]\n    int[] faceVertexIndices = [0, 1, 2]\n}\n";
    let sub_plain = b"#usda 1.0\ndef Xform \"S\" {}\n";
    let sub_len = u16::try_from(sub_plain.len()).unwrap();
    let sub_inv = !sub_len;
    let mut sub_deflate = vec![
        0x01,
        sub_len.to_le_bytes()[0],
        sub_len.to_le_bytes()[1],
        sub_inv.to_le_bytes()[0],
        sub_inv.to_le_bytes()[1],
    ];
    sub_deflate.extend_from_slice(sub_plain);
    let pkg = archive(&[
        RawEntry::stored("root.usda", root_layer),
        RawEntry::compressed("sub.usda", 8, &sub_deflate, sub_plain),
    ]);
    let options = DecodeOptions {
        policy: DecodePolicy {
            limits: ResourceLimits {
                max_decompressed_bytes_per_expand: 8,
                ..ResourceLimits::default()
            },
            ..DecodePolicy::default()
        },
        ..DecodeOptions::default()
    };
    let decoded = crate::UsdCodec
        .decode(&mut Cursor::new(&pkg), &options)
        .expect("part-scoped expand limit must isolate companion layer");
    assert_eq!(decoded.ir().model.tessellations.len(), 1);
    assert!(decoded
        .report()
        .losses
        .iter()
        .any(|loss| loss.code == crate::loss::UsdLossCode::CompositionLayerUnavailable.kind()));
}
