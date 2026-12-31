// SPDX-License-Identifier: Apache-2.0
//! Clean-room synthetic tests for Wave 290 (`PRC-01`, `PRC-03`, `PRC-04`):
//! compressed IEEE-754 double codec, schema-entry skipping, `ModelFileData`
//! extended fields, `FileStructureGlobals` (`303`), `FileStructureTree` (`304`),
//! `FileStructureTessellation` (`305`), wireframe & point-cloud lowering, and
//! honest fallback losses.

use std::io::Cursor;

use cadmpeg_ir::appearance::AppearanceTarget;
use cadmpeg_ir::codec::{Codec, DecodeOptions};
use cadmpeg_ir::design::units::UnitSymbol;
use cadmpeg_ir::geometry::{CurveGeometry, SolvedCurveGeometry};
use cadmpeg_ir::products::ProductDefinitionKind;
use cadmpeg_ir::tessellation::{Meshed, TessellationMesh};

use crate::bitstream::BitReader;
use crate::globals::{
    PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS, PRC_TYPE_GRAPH_MATERIAL, PRC_TYPE_GRAPH_STYLE,
    PRC_TYPE_MISC_CARTESIAN_TRANSFORMATION_3D, PRC_TYPE_MISC_GENERAL_TRANSFORMATION_3D,
};
use crate::loss::PrcLossCode;
use crate::prc::{read_model_file_metadata, PRC_TYPE_ASM_MODEL_FILE};
use crate::tessellation::{
    PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION, PRC_TYPE_TESS_3D, PRC_TYPE_TESS_3D_WIRE,
    PRC_TYPE_TESS_FACE,
};
use crate::test_support::{
    build_3d_pdf_annotation, build_prc_custom, build_prc_with_sections, zlib_compress, BitWriter,
    PrcSections,
};
use crate::tree::{
    PRC_TYPE_ASM_FILE_STRUCTURE_TREE, PRC_TYPE_ASM_PART_DEFINITION,
    PRC_TYPE_ASM_PRODUCT_OCCURRENCE, PRC_TYPE_RI_POINT_SET, PRC_TYPE_RI_POLY_BREP_MODEL,
    PRC_TYPE_RI_POLY_WIRE, PRC_TYPE_RI_SET,
};
use crate::PrcCodec;

#[test]
fn compressed_double_round_trips_special_fractional_delta_and_dict_values() {
    let values = [
        0.0_f64,
        1.0,
        -1.0,
        25.4,
        25.400_000_1,
        25.4, // dictionary repeat
        1.0e-12,
        1.0e12,
        std::f64::consts::PI,
        -0.125,
        0.0,
        -1.0,
    ];
    let mut writer = BitWriter::new();
    for &v in &values {
        writer.write_double(v);
    }
    // Also exercise mode 3 (indexed base byte-diff from history entry 0 = 25.4).
    let near_inch = 25.4 + 1.0e-9;
    writer.write_double_diff_from_index(0, near_inch);
    let encoded = writer.finish();

    let mut reader = BitReader::new(&encoded);
    for &expected in &values {
        let got = reader.read_double().expect("double decodes");
        assert_eq!(got.to_bits(), expected.to_bits());
    }
    let got_near = reader.read_double().expect("indexed diff double decodes");
    assert_eq!(got_near.to_bits(), near_inch.to_bits());
}

#[test]
fn compressed_double_rejects_nan_and_infinities() {
    for bad in [f64::NAN, f64::INFINITY, f64::NEG_INFINITY] {
        let mut writer = BitWriter::new();
        writer.write_double_raw(bad);
        let bytes = writer.finish();
        let mut reader = BitReader::new(&bytes);
        assert!(reader.read_double().is_err(), "must reject {bad}");
    }
}

#[test]
fn model_file_skips_schema_entries_and_decodes_real_attr_unit_and_roots() {
    let mut writer = BitWriter::new();
    writer.write_schema_entries(&[(301, &[1, 2, 3]), (303, &[10, 20])]);
    writer.write_u32(PRC_TYPE_ASM_MODEL_FILE);
    writer.write_u32(2); // attribute count
                         // Attribute 0: internal version integer pair
    writer.write_u32(201);
    writer.write_bit(false);
    writer.write_string("__PRC_RESERVED_ATTRIBUTE_PRCInternalVersion");
    writer.write_u32(1);
    writer.write_bit(false);
    writer.write_string("");
    writer.write_u32(1);
    writer.write_i32(10001);
    // Attribute 1: real pair (pair_type == 2)
    writer.write_u32(201);
    writer.write_bit(false);
    writer.write_string("PartMass");
    writer.write_u32(1);
    writer.write_bit(false);
    writer.write_string("kg");
    writer.write_u32(2);
    writer.write_double(2.75);

    writer.write_bit(false); // new model name
    writer.write_string("InchAssembly");
    writer.write_bit(true); // unit_from_CAD_file
    writer.write_double(25.4); // unit (mm per unit = inch)
    writer.write_u32(1); // root occurrence count
    writer.write_uuid([0x0102_0304, 0x0506_0708, 1, 0xa5a5_5a5a]);
    writer.write_u32(0); // occurrence index 0

    let meta = read_model_file_metadata(&writer.finish()).expect("ModelFileData decodes");
    assert_eq!(meta.schema_entry_count, 2);
    assert_eq!(meta.entity_type, PRC_TYPE_ASM_MODEL_FILE);
    assert_eq!(meta.internal_version, Some(10001));
    assert_eq!(meta.model_name.as_deref(), Some("InchAssembly"));
    assert_eq!(meta.real_attributes.len(), 1);
    assert_eq!(meta.real_attributes[0].value, 2.75);
    assert_eq!(meta.unit_from_cad_file, Some(true));
    assert_eq!(meta.unit_mm, Some(25.4));
    assert_eq!(meta.root_occurrences.len(), 1);
    assert_eq!(meta.root_occurrences[0].occurrence_index, 0);
}

struct OwnedSections {
    globals: Vec<u8>,
    tree: Vec<u8>,
    tess: Vec<u8>,
    geom: Vec<u8>,
    extra: Vec<u8>,
    model_file: Vec<u8>,
}

impl OwnedSections {
    fn as_ref(&self) -> PrcSections<'_> {
        PrcSections {
            globals: &self.globals,
            tree: &self.tree,
            tess: &self.tess,
            geom: &self.geom,
            extra: &self.extra,
            model_file: &self.model_file,
        }
    }
}

fn build_multi_part_assembly_sections(include_exact_geom: bool) -> OwnedSections {
    // 1. Globals (303): schema entry, unit=25.4 mm/in, 2 colors, 1 material, 2 styles, 1 general transform
    let mut g = BitWriter::new();
    g.write_schema_entries(&[(303, &[7, 8])]);
    g.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS);
    g.write_u32(0); // referenced file structures
    g.write_bit(true); // tess params present
    g.write_double(0.01);
    g.write_double(15.0);
    g.write_bit(true); // unit present
    g.write_bit(true); // from CAD
    g.write_double(25.4); // inches -> mm
                          // Colors
    g.write_u32(2);
    g.write_vec3([1.0, 0.0, 0.0]); // color 0: red
    g.write_vec3([0.0, 0.5, 1.0]); // color 1: azure
                                   // Materials
    g.write_u32(1);
    g.write_u32(PRC_TYPE_GRAPH_MATERIAL);
    g.write_optional_string(Some("AnodizedBlue"));
    g.write_vec3([0.05, 0.1, 0.2]); // ambient
    g.write_vec3([0.1, 0.4, 0.9]); // diffuse
    g.write_vec3([0.0, 0.0, 0.0]); // emissive
    g.write_vec3([0.8, 0.8, 0.8]); // specular
    g.write_double(0.6); // shininess
    g.write_double(0.2); // transparency (0.8 opacity)
                         // Styles
    g.write_u32(2);
    // style 0 -> color 0 (red)
    g.write_u32(PRC_TYPE_GRAPH_STYLE);
    g.write_bit(false);
    g.write_u32(0);
    g.write_bit(false);
    g.write_bit(false);
    // style 1 -> material 0 (AnodizedBlue)
    g.write_u32(PRC_TYPE_GRAPH_STYLE);
    g.write_bit(true);
    g.write_u32(0);
    g.write_bit(false);
    g.write_bit(false);
    // Global transform 0: general 3x4 affine with translation (2.0, 0.0, 0.0) in inches
    g.write_u32(1);
    g.write_u32(PRC_TYPE_MISC_GENERAL_TRANSFORMATION_3D);
    for cell in [
        1.0, 0.0, 0.0, 2.0, // row 0
        0.0, 0.0, -1.0, 0.0, // row 1 (90 deg rot around X)
        0.0, 1.0, 0.0, 0.0, // row 2
    ] {
        g.write_double(cell);
    }

    // 2. Tessellation (305):
    //    entry 0: PRC_TYPE_TESS_3D (cube-like box with 2 face groups: triangles + strip + fan)
    //    entry 1: PRC_TYPE_TESS_3DWire (polyline)
    let mut t = BitWriter::new();
    t.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION);
    t.write_u32(2); // 2 entries

    // Entry 0: triangulated mesh (unit cube corners in inches)
    t.write_u32(PRC_TYPE_TESS_3D);
    t.write_optional_string(Some("BlockMesh"));
    t.write_bit(true);
    t.write_double(0.005); // chordal deflection
    let cube_verts = [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [1.0, 1.0, 0.0],
        [0.0, 1.0, 0.0],
        [0.0, 0.0, 1.0],
        [1.0, 0.0, 1.0],
        [1.0, 1.0, 1.0],
        [0.0, 1.0, 1.0],
    ];
    t.write_u32(u32::try_from(cube_verts.len()).unwrap());
    for v in cube_verts {
        t.write_vec3(v);
    }
    let normals = [[0.0, 0.0, -1.0], [0.0, 0.0, 1.0], [0.0, -1.0, 0.0]];
    t.write_u32(u32::try_from(normals.len()).unwrap());
    for n in normals {
        t.write_vec3(n);
    }
    t.write_u32(3); // 3 face groups: triangle list, strip, fan
                    // Face 0: triangle list (bottom z=0, style 0 red)
    t.write_u32(PRC_TYPE_TESS_FACE);
    t.write_optional_u32(Some(0));
    t.write_u32(0); // triangles
    t.write_u32(2);
    t.write_bit(true); // with normals
    for (tri, ntri) in [([0, 2, 1], [0, 0, 0]), ([0, 3, 2], [0, 0, 0])] {
        for i in tri {
            t.write_u32(i);
        }
        for ni in ntri {
            t.write_u32(ni);
        }
    }
    // Face 1: triangle strip (front y=0, style 1 AnodizedBlue)
    t.write_u32(PRC_TYPE_TESS_FACE);
    t.write_optional_u32(Some(1));
    t.write_u32(1); // strips
    t.write_u32(1); // 1 strip
    t.write_bit(true); // with normals
    t.write_u32(4); // 4 vertices -> 2 triangles
    for (vi, ni) in [(0, 2), (1, 2), (4, 2), (5, 2)] {
        t.write_u32(vi);
        t.write_u32(ni);
    }
    // Face 2: triangle fan (top z=1, no face style)
    t.write_u32(PRC_TYPE_TESS_FACE);
    t.write_optional_u32(None);
    t.write_u32(2); // fans
    t.write_u32(1); // 1 fan
    t.write_bit(true); // with normals
    t.write_u32(4); // 4 vertices -> 2 triangles
    for (vi, ni) in [(4, 1), (5, 1), (6, 1), (7, 1)] {
        t.write_u32(vi);
        t.write_u32(ni);
    }

    // Entry 1: wireframe polyline
    t.write_u32(PRC_TYPE_TESS_3D_WIRE);
    t.write_optional_string(Some("SketchWire"));
    t.write_u32(1); // 1 polyline
    t.write_u32(3); // 3 points
    for p in [[0.0, 0.0, 0.0], [1.0, 0.0, 0.0], [1.0, 1.0, 0.0]] {
        t.write_vec3(p);
    }

    // 3. Tree (304):
    //    RI 0: PolyBrepModel -> tess 0, style 1
    //    RI 1: PolyWire -> tess 1, style 0
    //    RI 2: PointSet -> 2 points, style 0
    //    RI 3: Set -> [0, 1, 2]
    //    Part 0: "BracketPart", persistent_id="PART-001", RIs=[3]
    //    Occ 0: Root assembly "TopAsm", children=[1, 2]
    //    Occ 1: Child "BracketA", part=0, inline Cartesian transform (rot 90 Z, trans [1, 2, 3] in)
    //    Occ 2: Child "BracketB", part=0, globals transform index 0 (trans [2, 0, 0] in, rot 90 X)
    let mut tr = BitWriter::new();
    tr.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TREE);
    tr.write_u32(8); // 4 RIs + 1 Part + 3 Occs

    // RI 0: PolyBrepModel
    tr.write_u32(PRC_TYPE_RI_POLY_BREP_MODEL);
    tr.write_optional_string(Some("BracketMeshRI"));
    tr.write_optional_u32(Some(1));
    tr.write_optional_bool(Some(true));
    tr.write_u32(0);

    // RI 1: PolyWire
    tr.write_u32(PRC_TYPE_RI_POLY_WIRE);
    tr.write_optional_string(Some("WireRI"));
    tr.write_optional_u32(Some(0));
    tr.write_optional_bool(Some(true));
    tr.write_u32(1);

    // RI 2: PointSet
    tr.write_u32(PRC_TYPE_RI_POINT_SET);
    tr.write_optional_string(Some("ProbePoints"));
    tr.write_optional_u32(Some(0));
    tr.write_optional_bool(Some(true));
    tr.write_u32(2);
    tr.write_vec3([0.5, 0.5, 0.5]);
    tr.write_vec3([1.0, 2.0, 3.0]);

    // RI 3: Set
    tr.write_u32(PRC_TYPE_RI_SET);
    tr.write_optional_string(Some("PartContent"));
    tr.write_optional_u32(None);
    tr.write_optional_bool(Some(true));
    tr.write_u32(3);
    for child in [0_u32, 1, 2] {
        tr.write_u32(child);
    }

    // Part 0
    tr.write_u32(PRC_TYPE_ASM_PART_DEFINITION);
    tr.write_optional_string(Some("BracketPart"));
    tr.write_optional_string(Some("PART-001"));
    tr.write_u32(1);
    tr.write_u32(3);

    // Occ 0: Root assembly
    tr.write_u32(PRC_TYPE_ASM_PRODUCT_OCCURRENCE);
    tr.write_optional_string(Some("TopAsm"));
    tr.write_optional_string(Some("ASM-ROOT"));
    tr.write_optional_u32(None); // part_index
    tr.write_optional_u32(None); // prototype_index
    tr.write_u32(0); // no location
    tr.write_u32(2); // 2 sons
    tr.write_u32(1);
    tr.write_u32(2);
    tr.write_optional_bool(Some(true));

    // Occ 1: BracketA (inline Cartesian transform)
    tr.write_u32(PRC_TYPE_ASM_PRODUCT_OCCURRENCE);
    tr.write_optional_string(Some("BracketA"));
    tr.write_optional_string(Some("OCC-A"));
    tr.write_optional_u32(Some(0)); // part 0
    tr.write_optional_u32(None);
    tr.write_u32(1); // inline location
    tr.write_u32(PRC_TYPE_MISC_CARTESIAN_TRANSFORMATION_3D);
    tr.write_u32(0); // behaviour
    tr.write_vec3([1.0, 2.0, 3.0]); // origin in inches
    tr.write_vec3([0.0, 1.0, 0.0]); // x_axis (90 deg Z)
    tr.write_vec3([-1.0, 0.0, 0.0]); // y_axis
    tr.write_vec3([1.0, 1.0, 1.0]); // scale
    tr.write_u32(0); // no sons
    tr.write_optional_bool(Some(true));

    // Occ 2: BracketB (globals transform index 0)
    tr.write_u32(PRC_TYPE_ASM_PRODUCT_OCCURRENCE);
    tr.write_optional_string(Some("BracketB"));
    tr.write_optional_string(Some("OCC-B"));
    tr.write_optional_u32(Some(0)); // part 0
    tr.write_optional_u32(None);
    tr.write_u32(2); // globals location index
    tr.write_u32(0);
    tr.write_u32(0);
    tr.write_optional_bool(Some(false));

    // 4. ModelFileData (301)
    let mut mf = BitWriter::new();
    mf.write_u32(0);
    mf.write_u32(PRC_TYPE_ASM_MODEL_FILE);
    mf.write_u32(0);
    mf.write_bit(false);
    mf.write_string("MultiPartInches");
    mf.write_bit(true);
    mf.write_double(25.4);
    mf.write_u32(1);
    mf.write_uuid([0x0102_0304, 0x0506_0708, 1, 0xa5a5_5a5a]);
    mf.write_u32(0);

    let (geom, extra) = if include_exact_geom {
        let mut gw = BitWriter::new();
        gw.write_u32(306);
        let mut ew = BitWriter::new();
        ew.write_u32(307);
        (gw.finish(), ew.finish())
    } else {
        (Vec::new(), Vec::new())
    };

    OwnedSections {
        globals: g.finish(),
        tree: tr.finish(),
        tess: t.finish(),
        geom,
        extra,
        model_file: mf.finish(),
    }
}

#[test]
fn lowers_multi_part_assembly_mesh_wire_point_cloud_and_appearances_in_prc_and_pdf() {
    let sections = build_multi_part_assembly_sections(false);
    let prc = build_prc_with_sections(8137, 10001, &[], &sections.as_ref());
    let pdf = build_3d_pdf_annotation(&prc, true);

    for bytes in [prc.as_slice(), pdf.as_slice()] {
        let outcome = PrcCodec
            .decode(&mut Cursor::new(bytes), &DecodeOptions::default())
            .expect("decode succeeds");
        assert!(
            outcome.report().losses.is_empty(),
            "expected zero losses without exact B-rep, got {:?}",
            outcome.report().losses
        );

        let ir = outcome.ir();
        // 1 PartDefinition + 1 Root Assembly
        assert_eq!(ir.model.product_definitions.len(), 2);
        let part = ir
            .model
            .product_definitions
            .iter()
            .find(|p| p.kind == Some(ProductDefinitionKind::Part))
            .expect("part definition");
        assert_eq!(part.label.as_deref(), Some("BracketPart"));
        assert_eq!(part.units.as_ref().map(|u| u.length), Some(UnitSymbol::In));

        let root_asm = ir
            .model
            .product_definitions
            .iter()
            .find(|p| p.kind == Some(ProductDefinitionKind::Assembly))
            .expect("root assembly");
        assert_eq!(root_asm.label.as_deref(), Some("TopAsm"));
        assert_eq!(root_asm.occurrences.len(), 2);

        // Check occurrences have unit-scaled translations (inches -> mm)
        let occ_a = ir
            .model
            .occurrences
            .iter()
            .find(|o| o.name.as_deref() == Some("BracketA"))
            .expect("BracketA");
        let trans_a = occ_a.transform.expect("transform A").translation().get();
        assert!((trans_a.x - 25.4).abs() < 1.0e-9);
        assert!((trans_a.y - 50.8).abs() < 1.0e-9);
        assert!((trans_a.z - 76.2).abs() < 1.0e-9);
        assert_eq!(occ_a.visible, Some(true));

        let occ_b = ir
            .model
            .occurrences
            .iter()
            .find(|o| o.name.as_deref() == Some("BracketB"))
            .expect("BracketB");
        let trans_b = occ_b.transform.expect("transform B").translation().get();
        assert!((trans_b.x - 50.8).abs() < 1.0e-9);
        assert_eq!(occ_b.visible, Some(false));

        // Tessellation: 2 + 2 + 2 = 6 triangles, 3 face groups, corner normals
        assert_eq!(ir.model.tessellations.len(), 1);
        let mesh = &ir.model.tessellations[0];
        assert!(
            matches!(&mesh.of, Meshed::Definition { definition, .. } if definition == &part.id)
        );
        assert_eq!(mesh.triangle_count(), 6);
        assert_eq!(mesh.triangle_groups().len(), 3);
        assert!(matches!(
            mesh.mesh(),
            TessellationMesh::CornerShadedList { .. }
        ));
        assert!(mesh
            .vertices()
            .iter()
            .any(|v| (v.get().x - 25.4).abs() < 1.0e-9));

        // Wireframe curve
        assert_eq!(ir.geometry.curves.len(), 1);
        assert!(matches!(
            ir.geometry.curves[0].geometry,
            CurveGeometry::Solved(SolvedCurveGeometry::Polyline(_))
        ));

        // Point cloud (scaled by 25.4)
        assert_eq!(ir.model.point_clouds.len(), 1);
        let pc = &ir.model.point_clouds[0];
        assert_eq!(pc.positions.len(), 2);
        assert!((pc.positions[0].get().x - 12.7).abs() < 1.0e-9);
        assert!((pc.positions[1].get().z - 76.2).abs() < 1.0e-9);

        // Appearances & bindings (face groups, tessellation, curve, point cloud)
        assert!(!ir.model.appearances.is_empty());
        assert!(ir
            .model
            .appearance_bindings
            .iter()
            .any(|b| matches!(b.target.entity, AppearanceTarget::TriangleGroup { .. })));
        assert!(ir
            .model
            .appearance_bindings
            .iter()
            .any(|b| matches!(b.target.entity, AppearanceTarget::Curve(_))));
    }
}

#[test]
fn emits_honest_pending_losses_for_exact_geometry_and_unsupported_tree_or_tess() {
    // 1. Empty exact geometry sections (306/307 headers only) decode cleanly with zero losses.
    let sections = build_multi_part_assembly_sections(true);
    let mf = &sections.model_file;
    let prc = build_prc_with_sections(8137, 10001, &[], &sections.as_ref());
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
        .expect("decode succeeds");
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::GeometryPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::TessellationPending.matches(n)));
    assert!(!outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ProductTreePending.matches(n)));

    // 2. Unsupported entity type in Tree -> ProductTreePending emitted.
    let mut bad_tree = BitWriter::new();
    bad_tree.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TREE);
    bad_tree.write_u32(1);
    bad_tree.write_u32(999); // unsupported entity
    let mut empty_g = BitWriter::new();
    empty_g.write_u32(0); // schema_entry_count
    empty_g.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS);
    let mut empty_t = BitWriter::new();
    empty_t.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION);
    let prc_bad_tree = build_prc_with_sections(
        8137,
        8137,
        &[],
        &PrcSections {
            globals: &empty_g.finish(),
            tree: &bad_tree.finish(),
            tess: &empty_t.finish(),
            geom: &[],
            extra: &[],
            model_file: mf,
        },
    );
    let outcome_tree = PrcCodec
        .decode(&mut Cursor::new(&prc_bad_tree), &DecodeOptions::default())
        .expect("decode falls back honestly");
    assert!(outcome_tree
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ProductTreePending.matches(n)));

    // 3. Unsupported tessellation variant -> TessellationPending emitted.
    let mut bad_tess = BitWriter::new();
    bad_tess.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION);
    bad_tess.write_u32(1);
    bad_tess.write_u32(179); // unsupported tessellation type
    let mut empty_g2 = BitWriter::new();
    empty_g2.write_u32(0); // schema_entry_count
    empty_g2.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS);
    let mut empty_tr = BitWriter::new();
    empty_tr.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TREE);
    let prc_bad_tess = build_prc_with_sections(
        8137,
        8137,
        &[],
        &PrcSections {
            globals: &empty_g2.finish(),
            tree: &empty_tr.finish(),
            tess: &bad_tess.finish(),
            geom: &[],
            extra: &[],
            model_file: mf,
        },
    );
    let outcome_tess = PrcCodec
        .decode(&mut Cursor::new(&prc_bad_tess), &DecodeOptions::default())
        .expect("decode falls back honestly");
    assert!(outcome_tess
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::TessellationPending.matches(n)));

    // 4. Corrupt zlib in ModelFileData -> SectionUnreadable; corrupt entity -> ModelFileMetadataUnreadable.
    let corrupt_mf = build_prc_custom(8137, 8137, &[], b"\x78\x9c\xde\xad");
    let out_corrupt = PrcCodec
        .decode(&mut Cursor::new(&corrupt_mf), &DecodeOptions::default())
        .expect("corrupt zlib emits SectionUnreadable");
    assert!(out_corrupt
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::SectionUnreadable.matches(n)));

    let mut bad_mf_entity = BitWriter::new();
    bad_mf_entity.write_u32(0);
    bad_mf_entity.write_u32(777);
    let bad_mf = build_prc_custom(8137, 8137, &[], &zlib_compress(&bad_mf_entity.finish()));
    let out_bad_mf = PrcCodec
        .decode(&mut Cursor::new(&bad_mf), &DecodeOptions::default())
        .expect("bad entity emits ModelFileMetadataUnreadable");
    assert!(out_bad_mf
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ModelFileMetadataUnreadable.matches(n)));
}

#[test]
fn lowers_uniform_shaded_strip_mesh_and_uses_globals_unit_fallback() {
    // Globals specifies unit = 10.0 mm/cm (ModelFileData omits unit tail).
    let mut g = BitWriter::new();
    g.write_u32(0);
    g.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS);
    g.write_u32(0); // refs
    g.write_bit(false); // no tess params
    g.write_bit(true); // unit present
    g.write_bit(false); // from CAD
    g.write_double(10.0); // cm -> mm
    g.write_u32(1); // 1 color
    g.write_vec3([0.2, 0.8, 0.4]);
    g.write_u32(0); // 0 materials
    g.write_u32(1); // 1 style
    g.write_u32(PRC_TYPE_GRAPH_STYLE);
    g.write_bit(false);
    g.write_u32(0);
    g.write_bit(false);
    g.write_bit(false);
    g.write_u32(0); // 0 transforms

    let mut tess = BitWriter::new();
    tess.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION);
    tess.write_u32(1);
    tess.write_u32(PRC_TYPE_TESS_3D);
    tess.write_optional_string(Some("StripQuad"));
    tess.write_bit(false);
    tess.write_u32(4);
    for v in [
        [0.0, 0.0, 0.0],
        [1.0, 0.0, 0.0],
        [0.0, 1.0, 0.0],
        [1.0, 1.0, 0.0],
    ] {
        tess.write_vec3(v);
    }
    tess.write_u32(1);
    tess.write_vec3([0.0, 0.0, 2.0]); // non-unit normal normalized to [0, 0, 1]
    tess.write_u32(1);
    tess.write_u32(PRC_TYPE_TESS_FACE);
    tess.write_optional_u32(Some(0));
    tess.write_u32(1); // strips
    tess.write_u32(1);
    tess.write_bit(true); // normals present
    tess.write_u32(4);
    for vi in 0..4_u32 {
        tess.write_u32(vi);
        tess.write_u32(0);
    }

    let mut tr = BitWriter::new();
    tr.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TREE);
    tr.write_u32(2);
    tr.write_u32(PRC_TYPE_RI_POLY_BREP_MODEL);
    tr.write_optional_string(Some("QuadRI"));
    tr.write_optional_u32(Some(0));
    tr.write_optional_bool(Some(true));
    tr.write_u32(0);
    tr.write_u32(PRC_TYPE_ASM_PART_DEFINITION);
    tr.write_optional_string(Some("StripPart"));
    tr.write_optional_string(None);
    tr.write_u32(1);
    tr.write_u32(0);

    let mut mf = BitWriter::new();
    mf.write_u32(0);
    mf.write_u32(PRC_TYPE_ASM_MODEL_FILE);
    mf.write_u32(0);
    mf.write_bit(false);
    mf.write_string("CmStrip");

    let prc = build_prc_with_sections(
        8137,
        8137,
        &[],
        &PrcSections {
            globals: &g.finish(),
            tree: &tr.finish(),
            tess: &tess.finish(),
            geom: &[],
            extra: &[],
            model_file: &mf.finish(),
        },
    );
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
        .expect("strip PRC decodes");
    assert!(outcome.report().losses.is_empty());
    let ir = outcome.ir();
    assert_eq!(ir.model.product_definitions.len(), 1);
    assert_eq!(
        ir.model.product_definitions[0]
            .units
            .as_ref()
            .map(|u| u.length),
        Some(UnitSymbol::Cm)
    );
    assert_eq!(ir.model.tessellations.len(), 1);
    let mesh = &ir.model.tessellations[0];
    assert!(matches!(mesh.mesh(), TessellationMesh::ShadedStrips { .. }));
    assert_eq!(mesh.triangle_count(), 2);
    // Vertex (1, 1, 0) cm -> (10, 10, 0) mm; normal [0, 0, 2] -> [0, 0, 1].
    assert!(mesh
        .vertices()
        .iter()
        .any(|p| (p.get().x - 10.0).abs() < 1.0e-9 && (p.get().y - 10.0).abs() < 1.0e-9));
    assert!(mesh
        .vertex_normals()
        .iter()
        .all(|n| (n.get().z - 1.0).abs() < 1.0e-9));
}

#[test]
fn rejects_ri_set_and_occurrence_cycles() {
    // RI_Set cycle: RI 0 -> child 0
    let mut tr = BitWriter::new();
    tr.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TREE);
    tr.write_u32(2);
    tr.write_u32(PRC_TYPE_RI_SET);
    tr.write_optional_string(None);
    tr.write_optional_u32(None);
    tr.write_optional_bool(None);
    tr.write_u32(1);
    tr.write_u32(0); // self-cycle
    tr.write_u32(PRC_TYPE_ASM_PART_DEFINITION);
    tr.write_optional_string(Some("CyclicPart"));
    tr.write_optional_string(None);
    tr.write_u32(1);
    tr.write_u32(0);

    let mut empty_g = BitWriter::new();
    empty_g.write_u32(0); // schema_entry_count
    empty_g.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS);
    let mut empty_t = BitWriter::new();
    empty_t.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION);
    let mut mf = BitWriter::new();
    mf.write_u32(0);
    mf.write_u32(PRC_TYPE_ASM_MODEL_FILE);
    mf.write_u32(0);
    mf.write_bit(false);
    mf.write_string("CycleTest");

    let prc = build_prc_with_sections(
        8137,
        8137,
        &[],
        &PrcSections {
            globals: &empty_g.finish(),
            tree: &tr.finish(),
            tess: &empty_t.finish(),
            geom: &[],
            extra: &[],
            model_file: &mf.finish(),
        },
    );
    let outcome = PrcCodec
        .decode(&mut Cursor::new(&prc), &DecodeOptions::default())
        .expect("cycle reports loss instead of looping");
    assert!(outcome
        .report()
        .losses
        .iter()
        .any(|n| PrcLossCode::ProductTreePending.matches(n)));
}

#[test]
fn parses_ri_brep_model_and_prototype_occurrence_reference() {
    use crate::globals::parse_globals;
    use crate::tessellation::parse_tessellation_section;
    use crate::tree::{parse_tree, PrcRepresentationItemKind, PRC_TYPE_RI_BREP_MODEL};

    let mut g = BitWriter::new();
    g.write_u32(0);
    g.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_GLOBALS);
    let globals = parse_globals(&g.finish()).expect("empty globals parses");
    assert!(globals.colors.is_empty());

    let mut t = BitWriter::new();
    t.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TESSELLATION);
    let tess = parse_tessellation_section(&t.finish()).expect("empty tess parses");
    assert!(tess.entries.is_empty());

    let mut tr = BitWriter::new();
    tr.write_u32(PRC_TYPE_ASM_FILE_STRUCTURE_TREE);
    tr.write_u32(4);
    // RI 0: BrepModel with tessellation_index = Some(0)
    tr.write_u32(PRC_TYPE_RI_BREP_MODEL);
    tr.write_optional_string(Some("ExactFace"));
    tr.write_optional_u32(None);
    tr.write_optional_bool(Some(true));
    tr.write_optional_u32(Some(0));
    // Part 0
    tr.write_u32(PRC_TYPE_ASM_PART_DEFINITION);
    tr.write_optional_string(Some("BrepPart"));
    tr.write_optional_string(None);
    tr.write_u32(1);
    tr.write_u32(0);
    // Occ 0: root assembly with child Occ 1
    tr.write_u32(PRC_TYPE_ASM_PRODUCT_OCCURRENCE);
    tr.write_optional_string(Some("Root"));
    tr.write_optional_string(None);
    tr.write_optional_u32(None);
    tr.write_optional_u32(None);
    tr.write_u32(0);
    tr.write_u32(1);
    tr.write_u32(1);
    tr.write_optional_bool(Some(true));
    // Occ 1: prototype reference to Part 0
    tr.write_u32(PRC_TYPE_ASM_PRODUCT_OCCURRENCE);
    tr.write_optional_string(Some("ProtoCopy"));
    tr.write_optional_string(None);
    tr.write_optional_u32(None);
    tr.write_optional_u32(Some(0));
    tr.write_u32(0);
    tr.write_u32(0);
    tr.write_optional_bool(Some(true));

    let parsed = parse_tree(&tr.finish()).expect("tree parses");
    assert_eq!(parsed.unsupported_entity_count, 0);
    assert!(matches!(
        parsed.representation_items[0].kind,
        PrcRepresentationItemKind::BrepModel {
            tessellation_index: Some(0)
        }
    ));
    assert_eq!(parsed.product_occurrences[1].prototype_index, Some(0));
}
