// SPDX-License-Identifier: Apache-2.0
//! Tests of the graphics tables, style precedence and appearance bindings.

#![allow(
    clippy::default_trait_access,
    reason = "Fixtures fill nested records with defaults."
)]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{DecodeArena, DecodeContext, DecodePolicy, View};
use cadmpeg_core::CodecError;
use cadmpeg_ir::appearance::{Appearance, AppearanceTarget};
use cadmpeg_ir::design::configuration::AppearancePrecedence;
use cadmpeg_ir::ids::OccurrenceId;
use cadmpeg_ir::math::Point3;
use cadmpeg_ir::report::loss::LossNote;
use cadmpeg_ir::tessellation::{Tessellation, TessellationMesh, TessellationTriangleGroup};
use cadmpeg_ir::CadIr;

use super::bind::{Looks, MeshEntry, StreamSource};
use super::resolve::AppearancePool;
use crate::ids;
use crate::loss::PrcLossCode;
use crate::model::common::{prc_type, ContentPrcBase, GraphicsContent, Transform2d};
use crate::model::geom::{ExtraGeometryEntry, FileStructureExtraGeometry, GraphicsInformation};
use crate::model::globals::{
    FileStructureGlobals, MaterialEntry, MaterialGeneric, Picture, RgbColor,
    SceneDisplayParameters, Style, TextureApplication, TextureDefinition, TextureTransformation,
};
use crate::model::tess::{Tess3d, Tess3dCompressed, TessFace, TessItem};
use crate::model::tree::{FileStructureTree, ProductOccurrence};
use crate::model::{PrcFileStructure, PrcStreamModel};
use crate::product::Channels;

fn context() -> DecodeContext<'static> {
    let arena = Box::leak(Box::new(DecodeArena::new()));
    DecodeContext::from_root_bytes(&[], arena, &DecodePolicy::default())
        .unwrap()
        .0
}

fn style(color: u32, is_material: bool, transparency: Option<u8>) -> Style {
    Style {
        base: Default::default(),
        line_width: 0.0,
        is_vpicture: false,
        biased_pattern_index: 0,
        is_material,
        biased_color_index: color,
        transparency,
        additional_params: [None; 3],
    }
}

/// Red and green; styles 1 red, 2 half-transparent green, 3 red again.
fn colors_and_styles() -> FileStructureGlobals {
    FileStructureGlobals {
        colors: vec![
            RgbColor {
                r: 1.0,
                g: 0.0,
                b: 0.0,
            },
            RgbColor {
                r: 0.0,
                g: 1.0,
                b: 0.0,
            },
        ],
        styles: vec![
            style(1, false, None),
            style(4, false, Some(51)),
            style(1, false, None),
        ],
        ..Default::default()
    }
}

struct Decoded {
    ir: CadIr,
    looks: Looks,
    losses: Vec<LossNote>,
}

fn resolve(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    globals: FileStructureGlobals,
    uncompressed_files: Vec<(usize, u32)>,
) -> Decoded {
    let structure = PrcFileStructure {
        globals: Some(globals),
        uncompressed_files,
        ..Default::default()
    };
    resolve_structures(ctx, bytes, vec![structure])
}

fn resolve_structures(
    ctx: &DecodeContext<'_>,
    bytes: &[u8],
    file_structures: Vec<PrcFileStructure>,
) -> Decoded {
    let model = PrcStreamModel {
        file_structures,
        ..Default::default()
    };
    let mut ir = CadIr::empty();
    let mut losses = Vec::new();
    let looks = Looks::resolve(
        ctx,
        &StreamSource {
            stream: 0,
            view: View::over_retained(bytes),
            spans: &[],
            model: &model,
        },
        &mut 0,
        &mut ir,
        &mut losses,
    )
    .unwrap();
    Decoded { ir, looks, losses }
}

fn styled(style: u32) -> Channels {
    let mut channels = Channels::default();
    channels.apply(0, style, 1);
    channels
}

fn occurrence(name: &str) -> AppearanceTarget {
    AppearanceTarget::Occurrence(
        OccurrenceId::mint(format!("prc:model:occurrence#{name}")).unwrap(),
    )
}

#[test]
fn color_indices_count_components_and_equal_styles_share_one_appearance() {
    let ctx = context();
    let mut d = resolve(&ctx, &[], colors_and_styles(), Vec::new());
    let mut ids = Vec::new();
    for (name, index) in [("a", 1), ("b", 2), ("c", 3)] {
        ids.push(
            d.looks
                .bind(
                    &ctx,
                    &mut d.ir,
                    occurrence(name),
                    &styled(index),
                    &mut d.losses,
                )
                .unwrap()
                .unwrap(),
        );
    }
    d.looks.finish(&mut d.ir);
    assert_eq!(ids[0], ids[2]);
    assert_eq!(d.ir.model.appearances.len(), 2);
    assert_eq!(d.ir.model.appearance_bindings.len(), 3);
    let green =
        d.ir.model
            .appearances
            .iter()
            .find(|a| a.id == ids[1])
            .unwrap();
    let color = green.base_color.unwrap();
    assert_eq!((color.r(), color.g()), (0.0, 1.0));
    assert!((color.a() - 0.2).abs() < 1e-6);
    assert!(d.losses.is_empty(), "{:?}", d.losses);
}

#[test]
fn a_partial_style_transparency_is_the_opacity_and_a_zero_diffuse_alpha_states_none() {
    let ctx = context();
    // (diffuse alpha of the material, transparency byte of the style, opacity)
    let cases = [
        (0.0, Some(255), 1.0),
        (0.0, None, 1.0),
        (0.4, Some(102), 0.4),
        (0.25, Some(127), 127.0 / 255.0),
        (0.4, Some(255), 0.4),
        (0.4, None, 0.4),
        (1.0, Some(0), 0.0),
    ];
    let mut globals = colors_and_styles();
    globals.materials = cases
        .iter()
        .map(|&(diffuse_alpha, _, _)| {
            MaterialEntry::Generic(MaterialGeneric {
                base: Default::default(),
                biased_ambient_index: 1,
                biased_diffuse_index: 1,
                biased_emissive_index: 0,
                biased_specular_index: 0,
                shininess: 0.0,
                ambient_alpha: 1.0,
                diffuse_alpha,
                emissive_alpha: 0.0,
                specular_alpha: 0.0,
            })
        })
        .collect();
    globals.styles = (1..)
        .zip(cases)
        .map(|(material, (_, transparency, _))| style(material, true, transparency))
        .collect();
    let mut d = resolve(&ctx, &[], globals, Vec::new());
    let ids: Vec<_> = (1..)
        .take(cases.len())
        .map(|index| {
            let target = occurrence(&format!("o{index}"));
            d.looks
                .bind(&ctx, &mut d.ir, target, &styled(index), &mut d.losses)
                .unwrap()
                .unwrap()
        })
        .collect();
    d.looks.finish(&mut d.ir);
    for (index, (id, (_, _, opacity))) in ids.into_iter().zip(cases).enumerate() {
        let appearance = d.ir.model.appearances.iter().find(|a| a.id == id).unwrap();
        let alpha = appearance.base_color.unwrap().a();
        assert!((alpha - opacity).abs() < 1e-6, "case {index}: {alpha}");
    }
}

#[test]
fn a_color_or_alpha_outside_the_unit_range_is_reported() {
    let ctx = context();
    let mut globals = colors_and_styles();
    globals.colors[0].r = 1.5;
    globals.materials = vec![MaterialEntry::Generic(MaterialGeneric {
        base: Default::default(),
        biased_ambient_index: 0,
        biased_diffuse_index: 1,
        biased_emissive_index: 0,
        biased_specular_index: 0,
        shininess: 0.0,
        ambient_alpha: 1.0,
        diffuse_alpha: -0.5,
        emissive_alpha: 0.0,
        specular_alpha: 0.0,
    })];
    globals.styles = vec![style(1, true, None)];
    let mut d = resolve(&ctx, &[], globals, Vec::new());
    let id = d
        .looks
        .bind(&ctx, &mut d.ir, occurrence("a"), &styled(1), &mut d.losses)
        .unwrap()
        .unwrap();
    d.looks.finish(&mut d.ir);
    let color = d.ir.model.appearances.iter().find(|a| a.id == id);
    let color = color.unwrap().base_color.unwrap();
    assert_eq!((color.r(), color.a()), (1.0, 1.0));
    assert_eq!(
        d.losses
            .iter()
            .filter(|loss| PrcLossCode::ColorOutOfRange.matches(loss))
            .count(),
        2,
        "{:?}",
        d.losses
    );
}

#[test]
fn a_missing_style_is_reported_and_binds_nothing() {
    let ctx = context();
    let mut d = resolve(&ctx, &[], colors_and_styles(), Vec::new());
    let none = d
        .looks
        .bind(&ctx, &mut d.ir, occurrence("a"), &styled(9), &mut d.losses)
        .unwrap();
    assert!(none.is_none());
    assert!(d.ir.model.appearance_bindings.is_empty());
    assert!(has(&d.losses, PrcLossCode::StyleIndexUnresolved));
}

#[test]
fn a_father_color_holds_unless_the_son_keeps_its_own() {
    const FATHER: u32 = 0x0010;
    const SON: u32 = 0x0008;
    let mut father = Channels::default();
    father.apply(0, 1, FATHER);

    let mut plain = father;
    plain.apply(0, 2, 1);
    assert_eq!(plain.color.unwrap().style, 1);
    assert_eq!(plain.line_width.unwrap().style, 2);

    let mut keeping = father;
    keeping.apply(0, 2, SON);
    assert_eq!(keeping.color.unwrap().style, 2);
    assert!(!keeping.color_forced());

    let mut replaced = keeping;
    replaced.replace(1, 3);
    assert_eq!(replaced.color.unwrap().style, 3);
    assert!(replaced.color_forced());
}

#[test]
fn an_occurrence_color_that_is_not_forced_yields_to_nearer_ones() {
    let ctx = context();
    let mut d = resolve(&ctx, &[], colors_and_styles(), Vec::new());
    d.looks
        .bind(&ctx, &mut d.ir, occurrence("a"), &styled(1), &mut d.losses)
        .unwrap();
    assert_eq!(
        d.ir.model.appearance_bindings[0].precedence,
        Some(AppearancePrecedence::Nearest)
    );
}

#[test]
fn a_forced_occurrence_color_binds_outermost() {
    let ctx = context();
    let mut d = resolve(&ctx, &[], colors_and_styles(), Vec::new());
    let mut channels = Channels::default();
    channels.apply(0, 1, 0x0010);
    d.looks
        .bind(&ctx, &mut d.ir, occurrence("a"), &channels, &mut d.losses)
        .unwrap();
    assert_eq!(
        d.ir.model.appearance_bindings[0].precedence,
        Some(AppearancePrecedence::Outer)
    );
}

#[test]
fn only_face_groups_that_differ_from_the_item_are_bound() {
    let ctx = context();
    let mut d = resolve(&ctx, &[], colors_and_styles(), Vec::new());
    let id = ids::tessellation_id(0, 0, 0).unwrap();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mesh = TessellationMesh::List {
        vertices: vec![
            origin,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        triangles: vec![[0, 1, 2]; 3],
    };
    let groups = (0..3)
        .map(|face| TessellationTriangleGroup::new(Some(format!("face:{face}")), vec![face]))
        .collect();
    d.ir.model.tessellations.push(
        Tessellation::new(id.clone(), mesh, Vec::new())
            .unwrap()
            .with_triangle_groups(groups)
            .unwrap(),
    );
    // The same color as the item, another color, and two styles in one face.
    let styles: [&[u32]; 3] = [&[3], &[2], &[2, 1]];
    let plain = TessItem::Solid(Tess3d {
        faces: styles
            .iter()
            .map(|styles| TessFace {
                line_attributes: styles.to_vec(),
                ..Default::default()
            })
            .collect(),
        ..Default::default()
    });
    d.looks
        .bind_mesh(
            &ctx,
            &mut d.ir,
            &MeshEntry {
                file_structure: 0,
                tessellation: &id,
                entry: &plain,
            },
            &styled(1),
            &mut d.losses,
        )
        .unwrap();
    let groups: Vec<_> =
        d.ir.model
            .appearance_bindings
            .iter()
            .filter_map(|b| match &b.target.entity {
                AppearanceTarget::TriangleGroup { group, .. } => Some(group.clone()),
                _ => None,
            })
            .collect();
    assert_eq!(groups, ["face:1", "face:2"]);
    assert!(has(&d.losses, PrcLossCode::PrimitiveStyleNotTransferred));
}

fn texture() -> TextureDefinition {
    TextureDefinition {
        base: Default::default(),
        biased_picture_index: 2,
        texture_dimension: 2,
        mapping_type: 1,
        mapping_operator: None,
        mapping_transform: None,
        mapping_attributes: 1,
        mapping_intensities: Vec::new(),
        mapping_components: Vec::new(),
        texture_function: 1,
        blend_src: None,
        blend_src_rgb: 0,
        blend_dst_rgb: None,
        blend_src_alpha: 0,
        blend_dst_alpha: None,
        application_mode: 0,
        alpha_test: None,
        alpha_test_reference: None,
        wrapping_mode_s: 1,
        wrapping_mode_t: Some(1),
        wrapping_mode_r: None,
        texture_transform: None,
    }
}

fn has(losses: &[LossNote], code: PrcLossCode) -> bool {
    losses.iter().any(|note| code.matches(note))
}

fn raw_picture(width: u32, height: u32, file: u32) -> Picture {
    Picture {
        base: ContentPrcBase::default(),
        format: 2,
        biased_uncompressed_file_index: file,
        pixel_width: width,
        pixel_height: height,
    }
}

#[test]
fn a_broken_picture_costs_only_itself_and_a_textured_material_keeps_its_texture() {
    let ctx = context();
    // Two rows of one RGB pixel, the bottom row first.
    let bytes = [255, 0, 0, 0, 0, 255];
    let mut globals = colors_and_styles();
    globals.pictures = vec![raw_picture(1, 2, 2), raw_picture(1, 2, 1)];
    globals.textures = vec![TextureDefinition {
        mapping_type: 1,
        ..texture()
    }];
    globals.materials = vec![
        MaterialEntry::Generic(MaterialGeneric {
            base: Default::default(),
            biased_ambient_index: 1,
            biased_diffuse_index: 4,
            biased_emissive_index: 0,
            biased_specular_index: 0,
            shininess: 0.5,
            ambient_alpha: 1.0,
            diffuse_alpha: 1.0,
            emissive_alpha: 1.0,
            specular_alpha: 1.0,
        }),
        MaterialEntry::TextureApp(TextureApplication {
            base: Default::default(),
            biased_material_generic_index: 1,
            biased_texture_definition_index: 1,
            biased_next_texture_index: 0,
            biased_uv_coordinates_index: 1,
        }),
    ];
    globals.styles = vec![style(2, true, None)];
    let mut d = resolve(&ctx, &bytes, globals, vec![(0, 6)]);
    assert_eq!(d.ir.model.assets.len(), 1);
    // The image lists the top row first.
    let cadmpeg_ir::assets::AssetContent::Embedded { data } = &d.ir.model.assets[0].content else {
        panic!("picture is embedded");
    };
    let rows = [0, 0, 0, 255, 0, 255, 0, 0];
    assert!(data.as_bytes().windows(rows.len()).any(|w| w == rows));
    let id = d
        .looks
        .bind(&ctx, &mut d.ir, occurrence("a"), &styled(1), &mut d.losses)
        .unwrap()
        .unwrap();
    d.looks.finish(&mut d.ir);
    let appearance = d.ir.model.appearances.iter().find(|a| a.id == id).unwrap();
    assert_eq!(appearance.base_color.unwrap().g(), 1.0);
    assert_eq!(appearance.textures.len(), 1);
    assert!(has(&d.losses, PrcLossCode::PictureUnreadable));
    assert_eq!(d.losses.len(), 1, "{:?}", d.losses);
}

#[test]
fn a_compressed_mesh_lists_one_style_per_marked_triangle() {
    let ctx = context();
    let mut d = resolve(&ctx, &[], colors_and_styles(), Vec::new());
    let id = ids::tessellation_id(0, 0, 0).unwrap();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mesh = TessellationMesh::List {
        vertices: vec![
            origin,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        triangles: vec![[0, 1, 2]; 3],
    };
    let groups = vec![
        TessellationTriangleGroup::new(Some("face:0".to_owned()), vec![0, 1]),
        TessellationTriangleGroup::new(Some("face:1".to_owned()), vec![2]),
    ];
    d.ir.model.tessellations.push(
        Tessellation::new(id.clone(), mesh, Vec::new())
            .unwrap()
            .with_triangle_groups(groups)
            .unwrap(),
    );
    // The first face takes two entries, so the third styles the second face.
    let compressed = TessItem::SolidCompressed(Box::new(Tess3dCompressed {
        has_faces: true,
        triangle_faces: vec![0, 0, 1],
        multi_line_attr_on_face: Some(vec![true, false]),
        line_attributes: vec![1, 1, 2],
        ..Default::default()
    }));
    d.looks
        .bind_mesh(
            &ctx,
            &mut d.ir,
            &MeshEntry {
                file_structure: 0,
                tessellation: &id,
                entry: &compressed,
            },
            &styled(1),
            &mut d.losses,
        )
        .unwrap();
    assert!(d.ir.model.appearance_bindings.iter().any(|b| matches!(
        &b.target.entity,
        AppearanceTarget::TriangleGroup { group, .. } if group == "face:1"
    )));
    assert_eq!(d.ir.model.appearance_bindings.len(), 2);
    assert!(d.losses.is_empty(), "{:?}", d.losses);
}

/// Binds `tess`, with the triangles that its face list states, below an item of
/// style 1 and returns the bound face groups.
fn compressed_groups(tess: Tess3dCompressed) -> Vec<String> {
    let ctx = context();
    let mut d = resolve(&ctx, &[], colors_and_styles(), Vec::new());
    let id = ids::tessellation_id(0, 0, 0).unwrap();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mesh = TessellationMesh::List {
        vertices: vec![
            origin,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        triangles: vec![[0, 1, 2]; tess.triangle_faces.len()],
    };
    let mut faces = BTreeMap::<u32, Vec<u32>>::new();
    for (triangle, &face) in (0..).zip(&tess.triangle_faces) {
        faces.entry(face).or_default().push(triangle);
    }
    let groups = faces
        .into_iter()
        .map(|(face, triangles)| {
            TessellationTriangleGroup::new(Some(format!("face:{face}")), triangles)
        })
        .collect();
    d.ir.model.tessellations.push(
        Tessellation::new(id.clone(), mesh, Vec::new())
            .unwrap()
            .with_triangle_groups(groups)
            .unwrap(),
    );
    let entry = TessItem::SolidCompressed(Box::new(tess));
    d.looks
        .bind_mesh(
            &ctx,
            &mut d.ir,
            &MeshEntry {
                file_structure: 0,
                tessellation: &id,
                entry: &entry,
            },
            &styled(1),
            &mut d.losses,
        )
        .unwrap();
    assert!(d.losses.is_empty(), "{:?}", d.losses);
    let mut bound: Vec<_> =
        d.ir.model
            .appearance_bindings
            .iter()
            .filter_map(|b| match &b.target.entity {
                AppearanceTarget::TriangleGroup { group, .. } => Some(group.clone()),
                _ => None,
            })
            .collect();
    bound.sort();
    bound
}

#[test]
fn a_compressed_mesh_lists_styles_in_the_order_its_triangles_use_the_faces() {
    // The entries are for faces 3, 0 and 1. Face 2 has no triangle and takes
    // none. Style 1 is the style of the item and binds no group.
    let bound = compressed_groups(Tess3dCompressed {
        has_faces: true,
        triangle_faces: vec![3, 3, 0, 1],
        line_attributes: vec![2, 1, 2],
        ..Default::default()
    });
    assert_eq!(bound, ["face:1", "face:3"]);
}

#[test]
fn a_face_number_above_the_triangle_count_takes_its_entry() {
    // Face 9 is the second face that a triangle uses; face 1 takes the entry
    // after it. Style 1 is the style of the item and binds no group.
    let bound = compressed_groups(Tess3dCompressed {
        has_faces: true,
        triangle_faces: vec![0, 9, 1],
        line_attributes: vec![1, 2, 2],
        ..Default::default()
    });
    assert_eq!(bound, ["face:1", "face:9"]);
}

#[test]
fn a_compressed_mesh_without_faces_gives_its_one_style_to_all_of_it() {
    let bound = compressed_groups(Tess3dCompressed {
        triangle_faces: vec![1, 0],
        line_attributes: vec![2],
        ..Default::default()
    });
    assert_eq!(bound, ["face:0", "face:1"]);
}

#[test]
fn exact_face_styles_that_miss_the_face_count_bind_nothing() {
    let ctx = context();
    let mut d = resolve(&ctx, &[], colors_and_styles(), Vec::new());
    let extra = FileStructureExtraGeometry {
        entries: vec![ExtraGeometryEntry {
            bodies: Vec::new(),
            context_graphics: vec![GraphicsInformation {
                element_type: prc_type::TOPO_FACE,
                elements: vec![Some(GraphicsContent {
                    biased_index_of_line_style: 2,
                    ..Default::default()
                })],
            }],
        }],
        ..Default::default()
    };
    for faces in [1, 2] {
        d.looks
            .bind_exact_faces(
                &ctx,
                &mut d.ir,
                (0, 0),
                &[(faces, styled(1))],
                &extra,
                &mut d.losses,
            )
            .unwrap();
    }
    // The document holds no face, so the matching list binds nothing either.
    assert!(d.ir.model.appearance_bindings.is_empty());
    assert!(has(&d.losses, PrcLossCode::StyleIndexUnresolved));
    assert_eq!(d.losses.len(), 1, "{:?}", d.losses);
}

#[test]
fn each_record_that_is_not_transferred_names_its_loss() {
    let ctx = context();
    let mut globals = colors_and_styles();
    // An unknown picture format and a file past the dimension limit.
    let mut unknown = raw_picture(1, 2, 1);
    unknown.format = 9;
    globals.pictures = vec![unknown, raw_picture(9000, 1, 1), raw_picture(1, 2, 1)];
    globals.textures = vec![TextureDefinition {
        biased_picture_index: 3,
        mapping_type: 2,
        texture_transform: Some(TextureTransformation {
            invert_s: false,
            invert_t: false,
            transform: Some(Transform2d {
                behavior: 0x40,
                translation: None,
                non_ortho: None,
                rotation: None,
                non_uniform_scale: None,
                scale: None,
                homogeneous: Some([0.0, 0.0, 0.0, 2.0]),
            }),
        }),
        ..texture()
    }];
    // The application names itself as the next one.
    globals.materials = vec![MaterialEntry::TextureApp(TextureApplication {
        base: Default::default(),
        biased_material_generic_index: 0,
        biased_texture_definition_index: 1,
        biased_next_texture_index: 1,
        biased_uv_coordinates_index: 0,
    })];
    let mut hatched = style(1, false, None);
    hatched.is_vpicture = true;
    hatched.biased_pattern_index = 1;
    globals.styles = vec![style(1, true, None), hatched];
    let d = resolve(&ctx, &[0; 6], globals, vec![(0, 6)]);
    for code in [
        PrcLossCode::PictureFormatUnsupported,
        PrcLossCode::PictureLimitExceeded,
        PrcLossCode::TextureMappingNotApplied,
        PrcLossCode::TextureTransformApproximated,
        PrcLossCode::TextureChainTruncated,
        PrcLossCode::FillPatternNotTransferred,
    ] {
        assert!(has(&d.losses, code), "{code:?}: {:?}", d.losses);
    }
}

#[test]
fn scene_display_records_name_their_loss() {
    let ctx = context();
    let scene = SceneDisplayParameters {
        base: Default::default(),
        is_active: true,
        lights: Vec::new(),
        camera: None,
        rotation_center: None,
        clipping_planes: Vec::new(),
        biased_background_style_index: 0,
        biased_default_style_index: 0,
        default_styles_per_type: Vec::new(),
        is_absolute: None,
    };
    let model = PrcStreamModel {
        file_structures: vec![PrcFileStructure {
            tree: Some(FileStructureTree {
                products: vec![ProductOccurrence {
                    scene_display_parameters: vec![scene],
                    ..Default::default()
                }],
                ..Default::default()
            }),
            ..Default::default()
        }],
        ..Default::default()
    };
    let mut losses = Vec::new();
    Looks::resolve(
        &ctx,
        &StreamSource {
            stream: 0,
            view: View::over_retained(&[]),
            spans: &[],
            model: &model,
        },
        &mut 0,
        &mut CadIr::empty(),
        &mut losses,
    )
    .unwrap();
    assert!(has(&losses, PrcLossCode::SceneDisplayNotTransferred));
}

#[test]
fn face_styles_index_the_table_of_the_mesh_structure() {
    let ctx = context();
    // The item takes the red of the first structure; the second structure's
    // style 1 is green.
    let structure = |globals| PrcFileStructure {
        globals: Some(globals),
        ..Default::default()
    };
    let mut second = colors_and_styles();
    second.styles = vec![style(4, false, None)];
    let mut d = resolve_structures(
        &ctx,
        &[],
        vec![structure(colors_and_styles()), structure(second)],
    );
    let id = ids::tessellation_id(0, 1, 0).unwrap();
    let origin = Point3::new(0.0, 0.0, 0.0);
    let mesh = TessellationMesh::List {
        vertices: vec![
            origin,
            Point3::new(1.0, 0.0, 0.0),
            Point3::new(0.0, 1.0, 0.0),
        ],
        triangles: vec![[0, 1, 2]],
    };
    let group = TessellationTriangleGroup::new(Some("face:0".to_owned()), vec![0]);
    d.ir.model.tessellations.push(
        Tessellation::new(id.clone(), mesh, Vec::new())
            .unwrap()
            .with_triangle_groups(vec![group])
            .unwrap(),
    );
    let plain = TessItem::Solid(Tess3d {
        faces: vec![TessFace {
            line_attributes: vec![1],
            ..Default::default()
        }],
        ..Default::default()
    });
    d.looks
        .bind_mesh(
            &ctx,
            &mut d.ir,
            &MeshEntry {
                file_structure: 1,
                tessellation: &id,
                entry: &plain,
            },
            &styled(1),
            &mut d.losses,
        )
        .unwrap();
    d.looks.finish(&mut d.ir);
    let greens =
        d.ir.model
            .appearances
            .iter()
            .filter(|a| a.base_color.is_some_and(|c| c.g() == 1.0))
            .count();
    assert_eq!(greens, 1);
    assert_eq!(d.ir.model.appearance_bindings.len(), 2);
}

#[test]
fn a_picture_that_passes_the_expansion_limit_refuses_the_decode() {
    let mut policy = DecodePolicy::desktop();
    policy.limits.max_decompressed_bytes_per_expand = 16;
    let arena = DecodeArena::new();
    // A zlib block, so that the picture is inflated.
    let block = [0x78, 0x9c, 0x63, 0x60, 0x18, 0x05, 0x00, 0x00, 0x00, 0x00];
    let (ctx, _) = DecodeContext::from_root_bytes(&block, &arena, &policy).expect("context");
    let mut globals = colors_and_styles();
    globals.pictures = vec![raw_picture(8, 8, 1)];
    let model = PrcStreamModel {
        file_structures: vec![PrcFileStructure {
            globals: Some(globals),
            uncompressed_files: vec![(0, 10)],
            ..Default::default()
        }],
        ..Default::default()
    };
    let resolved = Looks::resolve(
        &ctx,
        &StreamSource {
            stream: 0,
            view: View::over_retained(&block),
            spans: &[],
            model: &model,
        },
        &mut 0,
        &mut CadIr::empty(),
        &mut Vec::new(),
    );
    assert!(matches!(resolved, Err(CodecError::ResourceLimit(_))));
}

#[test]
fn a_stream_with_more_appearances_than_the_pool_holds_reports_it_once() {
    let ctx = context();
    let mut pool = AppearancePool::new(0);
    let mut losses = Vec::new();
    let mut last = None;
    for index in 0..=65_537 {
        let candidate = Appearance {
            name: Some(index.to_string()),
            ..Appearance::new(ids::appearance_style_id(0, 0, 0).expect("id"))
        };
        last = pool
            .intern(&ctx, candidate, 0, &mut losses)
            .expect("within the decode budget");
    }
    assert_eq!(last, None);
    assert!(matches!(
        &losses[..],
        [note] if PrcLossCode::AppearanceLimitExceeded.matches(note)
    ));
}
