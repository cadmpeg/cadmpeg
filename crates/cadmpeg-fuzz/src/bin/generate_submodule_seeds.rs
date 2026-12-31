// SPDX-License-Identifier: Apache-2.0
//! Writes minimal structural inputs for focused parser fuzz targets.

use std::fs;
use std::io::Write as _;

use cadmpeg_fuzz::seed_paths::seed_dir;
use cadmpeg_fuzz::seeds::solidedge;
use cadmpeg_ir::codec::write::Encoder;

const EPS_SEED_GEOMETRY_COARSE_GEOMETRY: f64 = 1.0e-6;
const EPS_SEED_GEOMETRY_DEGENERATE: f64 = 1.0e-10;

const SLOT_BYTES: usize = 4;

const ZERO_PAD: [u8; 64] = [0; 64];

fn slot_offset(index: usize) -> usize {
    index * SLOT_BYTES
}

fn pad_zeros(bytes: &mut Vec<u8>, count: usize) {
    let mut remaining = count;
    while remaining > 0 {
        let step = remaining.min(ZERO_PAD.len());
        bytes.extend_from_slice(&ZERO_PAD[..step]);
        remaining -= step;
    }
}

type SeedError = Box<dyn std::error::Error>;

fn main() -> Result<(), SeedError> {
    generate_acis_header_seed()?;
    generate_f3d_submodule_seeds()?;
    generate_sldprt_submodule_seeds()?;
    generate_catia_submodule_seeds()?;
    generate_creo_submodule_seeds()?;
    generate_nx_submodule_seeds()?;
    generate_inventor_submodule_seeds()?;
    generate_rhino_submodule_seeds()?;
    generate_ironcad_submodule_seeds()?;
    println!("All sub-module seeds generated.");
    Ok(())
}

fn generate_acis_header_seed() -> Result<(), SeedError> {
    write_seed("seeds/acis_header", "minimal", &acis_header(21_800)?)?;
    Ok(())
}

fn acis_header(save_format: u32) -> Result<Vec<u8>, SeedError> {
    let mut header = b"ACIS BinaryFile".to_vec();
    for value in [save_format, 0, 0, 0] {
        header.extend_from_slice(&value.to_le_bytes());
    }
    for value in ["Synthetic", "ACIS 218", "2000-01-01"] {
        header.push(0x07);
        header.push(u8::try_from(value.len())?);
        header.extend_from_slice(value.as_bytes());
    }
    for value in [
        1.0_f64,
        EPS_SEED_GEOMETRY_COARSE_GEOMETRY,
        EPS_SEED_GEOMETRY_DEGENERATE,
    ] {
        header.push(0x06);
        header.extend_from_slice(&value.to_le_bytes());
    }
    Ok(header)
}

fn write_seed(dir: &str, name: &str, data: &[u8]) -> std::io::Result<()> {
    let path = seed_dir(dir);
    fs::create_dir_all(&path)?;
    fs::write(path.join(name), data)?;
    println!("  {}/{} ({} bytes)", dir, name, data.len());
    Ok(())
}

fn generate_f3d_submodule_seeds() -> Result<(), SeedError> {
    let mut asm_header = Vec::new();
    asm_header.extend_from_slice(b"ASM BinaryFile");
    asm_header.extend_from_slice(&[0u8; 16]);
    write_seed("seeds/f3d_asm_header", "minimal", &asm_header)?;

    let sab_frame = vec![
        0x04, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/f3d_sab_frame", "minimal", &sab_frame)?;

    let nurbs_surface = vec![
        0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00,
    ];
    write_seed("seeds/f3d_nurbs_surfaces", "minimal", &nurbs_surface)?;

    let nurbs_curve = vec![
        0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/f3d_nurbs_curves", "minimal", &nurbs_curve)?;

    let nurbs_pcurve = vec![
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/f3d_nurbs_pcurves", "minimal", &nurbs_pcurve)?;
    Ok(())
}

fn generate_sldprt_submodule_seeds() -> Result<(), SeedError> {
    let parasolid = vec![
        0x00, 0x00, 0x00, 0x00, b'P', b'a', b'r', b'a', b's', b'o', b'l', b'i', b'd', 0x00, 0x00,
        0x00, 0x00,
    ];
    write_seed("seeds/sldprt_parasolid", "minimal", &parasolid)?;

    let mut xt_stream = b"PS\0\0".to_vec();
    let description: &[u8] = b": TRANSMIT FILE (partition) created by modeller version 3501251";
    xt_stream.extend_from_slice(&[0x00, 0x3f]);
    xt_stream.extend_from_slice(description);
    xt_stream.extend_from_slice(&[0x00, 0x00, 0x17]);
    xt_stream.extend_from_slice(b"SCH_3501251_35102_13006");
    xt_stream.extend_from_slice(&[0x00, 0x01]);
    write_seed("seeds/sldprt_xt_stream", "minimal", &xt_stream)?;

    let entity = vec![
        0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/sldprt_entity", "minimal", &entity)?;

    let container = vec![
        0x14, 0x00, 0x06, 0x00, 0x08, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/sldprt_container_scan", "minimal", &container)?;

    write_seed(
        "seeds/sldprt_pmi",
        "minimal",
        &sldprt_pmi_seed(&[("Linear", 0.025)], false, false)?,
    )?;
    write_seed(
        "seeds/sldprt_pmi",
        "array16",
        &sldprt_pmi_seed(&[("Linear", 0.025); 16], false, false)?,
    )?;
    write_seed(
        "seeds/sldprt_pmi",
        "reordered",
        &sldprt_pmi_seed(&[("Linear", 0.025)], true, false)?,
    )?;
    write_seed(
        "seeds/sldprt_pmi",
        "malformed",
        &sldprt_pmi_seed(&[("Linear", 0.025)], false, true)?,
    )?;
    Ok(())
}

fn sldprt_pmi_seed(
    items: &[(&str, f64)],
    reorder: bool,
    truncate: bool,
) -> std::io::Result<Vec<u8>> {
    fn fixstr(bytes: &mut Vec<u8>, value: &str) -> std::io::Result<()> {
        bytes.push(
            0xa0 | u8::try_from(value.len())
                .map_err(|_| std::io::Error::other("fixstr length fits u8"))?,
        );
        bytes.extend_from_slice(value.as_bytes());
        Ok(())
    }
    let mut payload = b"unqlite".to_vec();
    payload.extend_from_slice(&[0; 57]);
    payload.extend_from_slice(b"01234567-89ab-cdef-0123-456789abcdef");
    let outer = if reorder { 8 } else { 7 };
    payload.push(0x80 | outer);
    if reorder {
        fixstr(&mut payload, "cadText")?;
        fixstr(&mut payload, "D1@Sketch1")?;
        fixstr(&mut payload, "extraKey")?;
        fixstr(&mut payload, "ignored")?;
        fixstr(&mut payload, "annoType")?;
        payload.push(1);
    } else {
        fixstr(&mut payload, "annoType")?;
        payload.push(1);
        fixstr(&mut payload, "cadText")?;
        fixstr(&mut payload, "D1@Sketch1")?;
    }
    fixstr(&mut payload, "dimItems")?;
    if truncate {
        payload.push(0x91);
        return Ok(payload);
    }
    if items.len() < 16 {
        payload.push(
            0x90 | u8::try_from(items.len())
                .map_err(|_| std::io::Error::other("fixarray length fits u8"))?,
        );
    } else {
        payload.push(0xdc);
        let count = u16::try_from(items.len())
            .map_err(|_| std::io::Error::other("array16 length fits u16"))?;
        payload.extend_from_slice(&count.to_be_bytes());
    }
    for (subtype, value) in items {
        payload.push(0x87);
        fixstr(&mut payload, "class")?;
        fixstr(&mut payload, "DimSemData")?;
        fixstr(&mut payload, "dimSubType")?;
        fixstr(&mut payload, subtype)?;
        fixstr(&mut payload, "isBasic")?;
        payload.push(0xc3);
        fixstr(&mut payload, "isInspection")?;
        payload.push(0xc2);
        fixstr(&mut payload, "isReferenceOnly")?;
        payload.push(0xc3);
        fixstr(&mut payload, "valPrecision")?;
        payload.push(3);
        fixstr(&mut payload, "value")?;
        payload.push(0xcb);
        payload.extend_from_slice(&value.to_be_bytes());
    }
    fixstr(&mut payload, "dimText")?;
    fixstr(&mut payload, "25.000 mm")?;
    fixstr(&mut payload, "dimType")?;
    payload.push(0);
    fixstr(&mut payload, "iDString")?;
    fixstr(&mut payload, "native-id")?;
    fixstr(&mut payload, "reserved")?;
    payload.push(0xc0);
    Ok(payload)
}

fn generate_catia_submodule_seeds() -> Result<(), SeedError> {
    let vertices = vec![
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/catia_geometry_vertices", "minimal", &vertices)?;

    let surfaces = vec![0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    write_seed("seeds/catia_geometry_surfaces", "minimal", &surfaces)?;

    let a8_surfaces = vec![
        0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/catia_a8_surfaces", "minimal", &a8_surfaces)?;

    let a5_surfaces = vec![0x01, 0x00, 0x00, 0x00, 0x05, 0x00, 0x00, 0x00];
    write_seed("seeds/catia_a5_surfaces", "minimal", &a5_surfaces)?;

    let b5 = vec![0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00];
    write_seed("seeds/catia_b5", "minimal", &b5)?;

    let e5 = vec![0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00];
    write_seed("seeds/catia_e5", "minimal", &e5)?;

    let zero_entity = vec![0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    write_seed("seeds/catia_zero_entity", "minimal", &zero_entity)?;

    let container_dir = vec![0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00];
    write_seed("seeds/catia_container_dir", "minimal", &container_dir)?;

    let catalog_entries = ["CATCatalogManager", "catalogManager", "catalogLinks", ""];
    let mut catalog = vec![0x7c, 0x02, 0, 0, 0, 0];
    catalog.push(0x80 + u8::try_from(catalog_entries.len() + 1)?);
    for entry in catalog_entries {
        catalog.push(u8::try_from(entry.len() + 1)?);
        catalog.extend_from_slice(entry.as_bytes());
    }
    let catalog_len = u32::try_from(catalog.len())?;
    catalog[2..6].copy_from_slice(&catalog_len.to_le_bytes());
    write_seed("seeds/catia_catalog", "minimal", &catalog)?;

    let mut value_block = vec![0x7c, 0x0b, 0, 0, 0, 0, 0x32, 1, 0, 0, 0];
    let value_len = u32::try_from(value_block.len())?;
    value_block[2..6].copy_from_slice(&value_len.to_le_bytes());
    value_block.push(0xfe);
    write_seed("seeds/catia_value_block", "minimal", &value_block)?;

    let record_body = [0x04, 0x01, 0x82];
    let mut object_record = vec![0x7c, 0x09];
    object_record.extend_from_slice(&(6_u32 + u32::try_from(record_body.len())?).to_le_bytes());
    object_record.extend_from_slice(&record_body);
    let mut object_graph = vec![0x7c, 0x08];
    object_graph.extend_from_slice(&(6_u32 + u32::try_from(object_record.len())?).to_le_bytes());
    object_graph.extend_from_slice(&object_record);
    write_seed("seeds/catia_object_graph", "minimal", &object_graph)?;

    let mut topology = vec![0x01, 0x44, 0x01, 0xff, 10, 0, 0, 0, 10];
    for handle in [1u16, 10, 11, 12, 13, 14, 15, 16, 17, 10] {
        topology.extend_from_slice(&handle.to_be_bytes());
    }
    topology.extend_from_slice(&[0x30, 0x04, 0x04, 0xff, 0xd2, 0xd2, 0xd2, 0xd2]);
    write_seed("seeds/catia_topology", "minimal", &topology)?;

    write_seed("seeds/catia_e5_orientation", "minimal", &e5)?;
    Ok(())
}

fn generate_creo_submodule_seeds() -> Result<(), SeedError> {
    let psb_tokens = vec![0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    write_seed("seeds/creo_psb_tokens", "minimal", &psb_tokens)?;

    let compact_int = vec![
        0x05, // value (encoded as (value * 4) + 1)
    ];
    write_seed("seeds/creo_compact_int", "minimal", &compact_int)?;

    let short_float = vec![0x00, 0x00, 0x00];
    write_seed("seeds/creo_short_form_float", "minimal", &short_float)?;

    let container = vec![0x00, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00];
    write_seed("seeds/creo_container_scan", "minimal", &container)?;

    let surface_rows = vec![0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    write_seed("seeds/creo_surface_rows", "minimal", &surface_rows)?;

    let curve_protos = vec![0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    write_seed("seeds/creo_curve_prototypes", "minimal", &curve_protos)?;

    write_seed("seeds/creo_datum", "minimal", &surface_rows)?;
    write_seed("seeds/creo_scalar", "minimal", &compact_int)?;
    Ok(())
}

fn generate_nx_submodule_seeds() -> Result<(), SeedError> {
    let parasolid = vec![0x78, 0x9c, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    write_seed("seeds/nx_parasolid", "minimal", &parasolid)?;

    let points = vec![
        0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
        0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/nx_geometry_points", "minimal", &points)?;

    let surfaces = vec![0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    write_seed("seeds/nx_geometry_surfaces", "minimal", &surfaces)?;

    let curves = vec![0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00];
    write_seed("seeds/nx_geometry_curves", "minimal", &curves)?;

    let nurbs_surfaces = vec![
        0x01, 0x00, 0x00, 0x00, 0x02, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/nx_nurbs_surfaces", "minimal", &nurbs_surfaces)?;

    let nurbs_curves = vec![
        0x01, 0x00, 0x00, 0x00, 0x01, 0x00, 0x00, 0x00, 0x03, 0x00, 0x00, 0x00,
    ];
    write_seed("seeds/nx_nurbs_curves", "minimal", &nurbs_curves)?;

    let mut om = b"\x04\x01\x0eNX \x00hostglobalvariables".to_vec();
    om.extend_from_slice(&[0x00, 0x01, 0xff]);
    write_seed("seeds/nx_om", "minimal", &om)?;

    write_seed(
        "seeds/nx_deltas",
        "minimal",
        &[0x00, 0x1e, 0x01, 0x00, 0x00, 0x00],
    )?;
    write_seed("seeds/nx_topology", "minimal", &[0x00, 0x0c, 0x00, 0x00])?;

    let mut intersection = vec![0x00, 0x28];
    intersection.extend_from_slice(&[0; 52]);
    write_seed("seeds/nx_intersection", "minimal", &intersection)?;
    Ok(())
}

fn generate_inventor_submodule_seeds() -> Result<(), SeedError> {
    for (name, bytes) in solidedge::documents() {
        write_seed("seeds/solidedge_codec", name, &bytes)?;
    }
    let cfb = synthetic_cfb_seed()?;
    write_seed("seeds/inventor_codec", "minimal", &cfb)?;
    write_seed(
        "seeds/solidedge_codec",
        "minimal",
        &synthetic_solidedge_seed()?,
    )?;
    write_seed("seeds/ironcad_codec", "minimal", &synthetic_ironcad_seed()?)?;
    write_seed("seeds/shapr3d_codec", "minimal", &synthetic_shapr3d_seed()?)?;
    write_seed("seeds/vwx_codec", "minimal", &synthetic_vwx_seed())?;
    write_seed("seeds/threedxml_codec", "minimal", &synthetic_3dxml_seed()?)?;
    write_seed("seeds/skp_codec", "minimal", &synthetic_skp_vff_seed()?)?;
    write_seed("seeds/skp_codec", "classic", &synthetic_skp_classic_seed())?;
    let prc = synthetic_prc_seed()?;
    write_seed("seeds/prc_codec", "minimal", &prc)?;
    write_seed("seeds/prc_codec", "pdf3d", &synthetic_3d_pdf_seed(&prc))?;
    let u3d = synthetic_u3d_seed();
    write_seed("seeds/u3d_codec", "minimal", &u3d)?;
    write_seed("seeds/u3d_codec", "pdf3d", &synthetic_u3d_3d_pdf_seed(&u3d))?;
    write_seed("seeds/rvt_codec", "minimal", &synthetic_rvt_seed()?)?;
    write_seed("seeds/jt_codec", "minimal", &synthetic_jt_seed()?)?;
    write_seed("seeds/dwg_codec", "minimal", &synthetic_dwg_seed())?;
    write_seed("seeds/dwf_codec", "minimal", &synthetic_dwf_seed()?)?;
    write_seed("seeds/fbx_codec", "minimal", SYNTHETIC_FBX_SEED)?;
    write_seed("seeds/vda_codec", "minimal", SYNTHETIC_VDA_SEED)?;

    write_seed("seeds/nwd_codec", "minimal", &synthetic_nwd_seed()?)?;
    write_seed("seeds/mjcf_codec", "minimal", b"<mujoco model=\"seed\"><worldbody><body><joint/><geom size=\"1\"/></body></worldbody></mujoco>\n")?;
    write_seed("seeds/urdf_codec", "minimal", b"<robot name=\"seed\"><link name=\"a\"/><link name=\"b\"/><joint name=\"c\" type=\"fixed\"><parent link=\"a\"/><child link=\"b\"/></joint></robot>\n")?;
    write_seed("seeds/ckd_codec", "minimal", &synthetic_ckd_seed())?;

    write_seed("seeds/kompas_codec", "minimal", &synthetic_kompas_seed()?)?;

    write_seed("seeds/c3d_codec", "minimal", &synthetic_c3d_seed()?)?;

    write_seed(
        "seeds/topsolid_codec",
        "minimal",
        &synthetic_topsolid_seed()?,
    )?;
    write_seed("seeds/ifc_codec", "minimal", &synthetic_ifc_seed())?;
    write_seed("seeds/idf_codec", "minimal", &synthetic_idf_seed())?;

    write_seed("seeds/idx_codec", "minimal", &synthetic_idx_seed())?;

    write_seed("seeds/qif_codec", "minimal", &synthetic_qif_seed())?;

    write_seed(
        "seeds/svg_codec",
        "minimal",
        b"<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<svg xmlns=\"http://www.w3.org/2000/svg\" version=\"1.1\" width=\"100mm\" height=\"50mm\" viewBox=\"0 0 100 50\"><g id=\"layer1\"><rect x=\"5\" y=\"5\" width=\"20\" height=\"10\" rx=\"2\"/><path d=\"M30 5 L50 5 A10 10 0 0 1 60 15 Z\"/></g></svg>\n",
    )?;
    write_seed(
        "seeds/cocreate_codec",
        "minimal",
        &synthetic_cocreate_seed(),
    )?;

    write_seed("seeds/brlcad_codec", "minimal", &synthetic_brlcad_seed())?;
    write_seed("seeds/onshape_codec", "minimal", &synthetic_onshape_seed()?)?;
    write_seed("seeds/xt_codec", "minimal", SYNTHETIC_XT_SEED)?;
    write_seed("seeds/xt_codec", "cube", &synthetic_xt_cube()?)?;
    write_seed("seeds/xt_roundtrip", "minimal", SYNTHETIC_XT_SEED)?;
    write_seed("seeds/xt_roundtrip", "cube", &synthetic_xt_cube()?)?;
    write_seed("seeds/onshape_codec", "plate", &synthetic_onshape_plate()?)?;
    write_seed(
        "seeds/solidcraft_source",
        "box",
        &synthetic_solidcraft_box()?,
    )?;
    write_seed("seeds/step_decode", "cube", &synthetic_step_cube()?)?;
    write_seed("seeds/alibre_sab", "minimal", &acis_header(21_800)?)?;
    write_seed("seeds/edrawings_model", "minimal", b";; HSF V19.10\n")?;
    write_seed(
        "seeds/solidcraft_source",
        "minimal",
        br#"{"format":"solidcraft-design","params":{},"features":[]}"#,
    )?;
    write_seed(
        "seeds/catia_naming_report",
        "minimal",
        &catia_finjpl_seed(b"naming"),
    )?;
    write_seed(
        "seeds/catia_legacy_run",
        "minimal",
        &catia_finjpl_seed(b"legacy"),
    )?;
    write_seed(
        "seeds/catia_display_tables",
        "minimal",
        &catia_finjpl_seed(b"display"),
    )?;
    write_seed("seeds/zw3d_codec", "minimal", &synthetic_zw3d_seed())?;
    write_seed(
        "seeds/plasticity_codec",
        "minimal",
        &synthetic_plasticity_seed(),
    )?;
    write_seed("seeds/dgn_codec", "minimal_v7", &synthetic_dgn_v7_seed())?;
    write_seed("seeds/dgn_codec", "minimal_v8", &synthetic_dgn_v8_seed()?)?;
    write_seed("seeds/catiav4_codec", "minimal", &synthetic_catiav4_seed())?;
    write_seed("seeds/wire_codec", "minimal", &synthetic_wire_seed())?;
    write_seed("seeds/scdoc_codec", "minimal", &synthetic_scdoc_seed()?)?;
    write_seed("seeds/dxf_codec", "minimal", &synthetic_dxf_seed())?;
    write_seed("seeds/pln_codec", "minimal", &synthetic_pln_seed())?;
    write_seed("seeds/slvs_codec", "minimal", &synthetic_slvs_seed())?;
    write_seed(
        "seeds/openscad_codec",
        "minimal",
        &synthetic_openscad_seed(),
    )?;
    write_seed("seeds/compound_snapshot", "minimal", &cfb)?;
    write_seed(
        "seeds/inventor_database",
        "minimal",
        &synthetic_database_seed()?,
    )?;

    let metadata_body = synthetic_meta_table_body()?;
    let mut metadata = Vec::new();
    push_u32(&mut metadata, 24);
    metadata.extend_from_slice(b"RSe Meta Stream Version 8");
    push_u16(&mut metadata, 8);
    for value in [1_u16, 0, 2, 0, 3, 0, 4, 0] {
        push_u16(&mut metadata, value);
    }
    push_utf16(&mut metadata, "Synthetic PmBRep")?;
    metadata.extend_from_slice(&[0x5a; 16]);
    for value in [1_u32, 0, 0] {
        push_u32(&mut metadata, value);
    }
    push_utf8(&mut metadata, "2000-01-01")?;
    push_utf8(&mut metadata, "2000-01-02")?;
    metadata.push(0);
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&metadata_body)?;
    metadata.extend_from_slice(&encoder.finish()?);
    write_seed("seeds/inventor_rse_meta", "minimal", &metadata)?;

    let mut records = metadata_body.clone();
    let mut bulk = Vec::new();
    push_u32(&mut bulk, 0);
    push_u32(&mut bulk, 0);
    push_u32(&mut bulk, u32::MAX);
    records.extend_from_slice(&pad_rse_bulk(bulk, metadata_body.len())?);
    write_seed("seeds/inventor_rse_records", "minimal", &records)?;

    write_seed(
        "seeds/inventor_property_set",
        "minimal",
        &synthetic_property_set_seed(),
    )?;
    write_seed(
        "seeds/inventor_protein_envelope",
        "empty",
        &0_u32.to_le_bytes(),
    )?;
    write_seed("seeds/protein_decode", "malformed_page", &[0; 304])?;
    Ok(())
}

fn pad_rse_bulk(mut bulk: Vec<u8>, body_len: usize) -> Result<Vec<u8>, SeedError> {
    let Some(padding) = body_len.checked_sub(bulk.len()) else {
        return Err(format!(
            "the RSe bulk record pads out to the {body_len}-byte metadata body; this one states {}",
            bulk.len()
        )
        .into());
    };
    pad_zeros(&mut bulk, padding);
    Ok(bulk)
}

fn generate_rhino_submodule_seeds() -> Result<(), SeedError> {
    let cage_body = {
        let mut body = Vec::new();
        for value in [1_i32, 0, 1, 0, 2, 2, 2, 2, 2, 2] {
            body.extend_from_slice(&value.to_le_bytes());
        }
        body
    };
    let mut cage = vec![0];
    cage.extend(rhino_crc_chunk(0x4000_0000, &cage_body)?);
    write_seed("seeds/rhino_cage", "minimal", &cage)?;

    let mut hatch_body = Vec::new();
    for _ in 0..12 {
        hatch_body.extend_from_slice(&0.0_f64.to_le_bytes());
    }
    let mut hatch = vec![0];
    hatch.extend(rhino_crc_chunk(0x4000_0000, &hatch_body)?);
    write_seed("seeds/rhino_hatch", "minimal", &hatch)?;

    let mut polyedge_body = vec![0x10];
    for value in [1_i32, 0, 0] {
        polyedge_body.extend_from_slice(&value.to_le_bytes());
    }
    polyedge_body.extend_from_slice(&[0; 48]);
    polyedge_body.extend_from_slice(&2_i32.to_le_bytes());
    polyedge_body.extend_from_slice(&0.0_f64.to_le_bytes());
    polyedge_body.extend_from_slice(&10.0_f64.to_le_bytes());
    let mut polyedge = vec![0];
    polyedge.extend(rhino_crc_chunk(0x4000_0000, &polyedge_body)?);
    write_seed("seeds/rhino_polyedge", "minimal", &polyedge)?;
    Ok(())
}

fn rhino_crc_chunk(typecode: u32, body: &[u8]) -> Result<Vec<u8>, SeedError> {
    let mut with_crc = body.to_vec();
    with_crc.extend(crc32fast::hash(body).to_le_bytes());
    let mut bytes = (typecode | 0x8000).to_le_bytes().to_vec();
    let len = i32::try_from(with_crc.len())?;
    bytes.extend_from_slice(&len.to_le_bytes());
    bytes.extend(with_crc);
    Ok(bytes)
}

fn synthetic_cfb_seed() -> std::io::Result<Vec<u8>> {
    const SECTOR: usize = 512;
    const FREE: u32 = 0xffff_ffff;
    const END: u32 = 0xffff_fffe;
    const FAT: u32 = 0xffff_fffd;
    let mut file = [0_u8].repeat(6656);
    file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    put_u16(&mut file, 24, 0x003e);
    put_u16(&mut file, 26, 3);
    put_u16(&mut file, 28, 0xfffe);
    put_u16(&mut file, 30, 9);
    put_u16(&mut file, 32, 6);
    put_u32(&mut file, 44, 1);
    put_u32(&mut file, 48, 0);
    put_u32(&mut file, 56, 4096);
    put_u32(&mut file, 60, 10);
    put_u32(&mut file, 64, 1);
    put_u32(&mut file, 68, END);
    put_u32(&mut file, 72, 0);
    for index in 0..109 {
        put_u32(&mut file, 76 + index * 4, FREE);
    }
    put_u32(&mut file, 76, 11);

    let directory = sector_mut(&mut file, SECTOR, 0);
    for entry in directory.chunks_exact_mut(128) {
        entry.fill(0);
        entry[68..80].fill(0xff);
    }
    directory_entry(
        directory,
        0,
        DirectoryEntry {
            name: "Root Entry",
            object_type: 5,
            left: FREE,
            right: FREE,
            child: 1,
            start_sector: 1,
            size: 64,
        },
    )?;
    directory_entry(
        directory,
        1,
        DirectoryEntry {
            name: "RSeStorage",
            object_type: 1,
            left: FREE,
            right: FREE,
            child: 2,
            start_sector: END,
            size: 0,
        },
    )?;
    directory_entry(
        directory,
        2,
        DirectoryEntry {
            name: "RSeSegInfo",
            object_type: 2,
            left: FREE,
            right: FREE,
            child: FREE,
            start_sector: 0,
            size: 16,
        },
    )?;

    let root_mini = sector_mut(&mut file, SECTOR, 1);
    root_mini[..16].copy_from_slice(&synthetic_registry_seed());
    let mini_fat = sector_mut(&mut file, SECTOR, 10);
    mini_fat.fill(0xff);
    put_u32(mini_fat, 0, END);

    let fat = sector_mut(&mut file, SECTOR, 11);
    fat.fill(0xff);
    put_u32(fat, 0, END);
    put_u32(fat, slot_offset(1), END);
    put_u32(fat, slot_offset(10), END);
    put_u32(fat, slot_offset(11), FAT);
    Ok(file)
}

const NO_SECTOR: u32 = 0xffff_ffff;

fn synthetic_storage_cfb(
    root_child: u32,
    root_class: [u8; 16],
    streams: &[(usize, &str, u32, u32)],
) -> std::io::Result<Vec<u8>> {
    const SECTOR: usize = 512;
    const END: u32 = 0xffff_fffe;
    const FAT: u32 = 0xffff_fffd;
    let mut file = [0_u8; 1536].to_vec();
    file[..8].copy_from_slice(&[0xd0, 0xcf, 0x11, 0xe0, 0xa1, 0xb1, 0x1a, 0xe1]);
    put_u16(&mut file, 24, 0x003e);
    put_u16(&mut file, 26, 3);
    put_u16(&mut file, 28, 0xfffe);
    put_u16(&mut file, 30, 9);
    put_u16(&mut file, 32, 6);
    put_u32(&mut file, 44, 1);
    put_u32(&mut file, 48, 0);
    put_u32(&mut file, 56, 4096);
    put_u32(&mut file, 60, END);
    put_u32(&mut file, 68, END);
    for index in 0..109 {
        put_u32(&mut file, 76 + index * 4, NO_SECTOR);
    }
    put_u32(&mut file, 76, 1);

    let directory = sector_mut(&mut file, SECTOR, 0);
    for entry in directory.chunks_exact_mut(128) {
        entry.fill(0);
        entry[68..80].fill(0xff);
    }
    directory_entry(
        directory,
        0,
        DirectoryEntry {
            name: "Root Entry",
            object_type: 5,
            left: NO_SECTOR,
            right: NO_SECTOR,
            child: root_child,
            start_sector: END,
            size: 0,
        },
    )?;
    directory[80..96].copy_from_slice(&root_class);
    for &(index, name, left, right) in streams {
        directory_entry(
            directory,
            index,
            DirectoryEntry {
                name,
                object_type: 2,
                left,
                right,
                child: NO_SECTOR,
                start_sector: END,
                size: 0,
            },
        )?;
    }

    let fat = sector_mut(&mut file, SECTOR, 1);
    fat.fill(0xff);
    put_u32(fat, 0, END);
    put_u32(fat, slot_offset(1), FAT);
    Ok(file)
}

fn synthetic_solidedge_seed() -> std::io::Result<Vec<u8>> {
    // Part root class 23c52e80-4698-11ce-b307-0800363a1e02, first three fields little-endian.
    synthetic_storage_cfb(
        1,
        [
            0x80, 0x2e, 0xc5, 0x23, 0x98, 0x46, 0xce, 0x11, 0xb3, 0x07, 0x08, 0x00, 0x36, 0x3a,
            0x1e, 0x02,
        ],
        &[
            (1, "PSMroots", NO_SECTOR, 2),
            (2, "JSitesList", NO_SECTOR, NO_SECTOR),
        ],
    )
}

fn synthetic_ironcad_seed() -> std::io::Result<Vec<u8>> {
    // Scene root class 0002c52b-0000-0000-c000-000000000046, first three fields little-endian.
    synthetic_storage_cfb(
        2,
        [
            0x2b, 0xc5, 0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0xc0, 0x00, 0x00, 0x00, 0x00, 0x00,
            0x00, 0x46,
        ],
        &[
            (1, "Brep Data", NO_SECTOR, NO_SECTOR),
            (2, "Shape Data", 1, 3),
            (3, "Document Data", NO_SECTOR, NO_SECTOR),
        ],
    )
}

fn synthetic_rvt_seed() -> std::io::Result<Vec<u8>> {
    synthetic_storage_cfb(
        1,
        [0_u8; 16],
        &[
            (1, "BasicFileInfo", NO_SECTOR, 2),
            (2, "RevitPreview4.0", NO_SECTOR, 3),
            (3, "TransmissionData", NO_SECTOR, NO_SECTOR),
        ],
    )
}

fn synthetic_shapr3d_seed() -> std::io::Result<Vec<u8>> {
    let mut page = vec![0_u8; 512];
    page[..16].copy_from_slice(b"SQLite format 3\0");
    page[16..18].copy_from_slice(&512_u16.to_be_bytes());
    page[18] = 1;
    page[19] = 1;
    page[21] = 64;
    page[22] = 32;
    page[23] = 32;
    page[28..32].copy_from_slice(&1_u32.to_be_bytes());
    page[56..60].copy_from_slice(&1_u32.to_be_bytes());
    page[100] = 0x0d; // empty leaf table B-tree page 1 (sqlite_master)

    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        writer
            .start_file("workspace", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut writer, &page)?;
        writer
            .start_file(".metadata", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(
            &mut writer,
            br#"{"remoteID":"00000000-0000-0000-0000-000000000001","revisionID":1,"changeSeqNo":1}"#,
        )?;
        writer.finish().map_err(std::io::Error::other)?;
    }
    Ok(cursor.into_inner())
}

fn synthetic_vwx_seed() -> Vec<u8> {
    const HDR_LEN: usize = 0x94;
    const DOC_LEN: usize = 0x10;
    // Uncompressed body holding one 16-byte record (8-byte LE length + 8-byte payload).
    const BODY_LEN: usize = 16;
    const TOTAL_LEN: usize = HDR_LEN + DOC_LEN + BODY_LEN;
    const TOTAL_LEN_U32: u32 = 0x94 + 0x10 + 16;

    let mut file = [0_u8; TOTAL_LEN];
    file[0x00..0x04].copy_from_slice(&0x10_u32.to_be_bytes());
    file[0x08..0x0c].copy_from_slice(&0x94_u32.to_be_bytes());
    file[0x0c..0x0e].copy_from_slice(&[0x00, 0x20]);
    let banner = b"VectorWorks 210";
    file[0x0e..0x0e + banner.len()].copy_from_slice(banner);
    file[0x34..0x38].copy_from_slice(&210_u32.to_be_bytes());
    file[0x38..0x3a].copy_from_slice(&0x0100_u16.to_be_bytes());
    file[0x3a..0x46].copy_from_slice(b"VectorWorks\0");
    file[0x54..0x58].copy_from_slice(&TOTAL_LEN_U32.to_be_bytes());
    file[0x90..0x92].copy_from_slice(&0_u16.to_be_bytes());
    file[HDR_LEN..HDR_LEN + 4].copy_from_slice(&0x10_u32.to_le_bytes());
    file[HDR_LEN + DOC_LEN..HDR_LEN + DOC_LEN + 8].copy_from_slice(&16_u64.to_le_bytes());
    file[HDR_LEN + DOC_LEN + 8..TOTAL_LEN].copy_from_slice(b"VWXSEED!");
    file.to_vec()
}

const SYNTHETIC_XT_SEED: &[u8] = b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ****************\n\
**PARASOLID !\"#$%&'()*+,-./:;<=>?@[\\]^_`{|}~0123456789\n\
**PART1;\n\
T51 : TRANSMIT FILE\n";

fn catia_finjpl_seed(payload: &[u8]) -> Vec<u8> {
    let mut bytes = b"FINJPL  ".to_vec();
    bytes.extend(12_u32.to_be_bytes());
    bytes.extend([0; 8]);
    bytes.extend(payload);
    bytes
}

fn synthetic_xt_cube() -> Result<Vec<u8>, SeedError> {
    let ir = cadmpeg_ir::examples::unit_cube()?;
    let stream = cadmpeg_parasolid::xt::encode::write_transmit_stream(
        &ir,
        &cadmpeg_parasolid::test_support::mesh::profile(),
    )?;
    let mut bytes =
        cadmpeg_parasolid::test_support::transmit::transmit_file_preamble("binary", "\n");
    bytes.extend_from_slice(&stream);
    Ok(bytes)
}

fn synthetic_step_cube() -> Result<Vec<u8>, SeedError> {
    let ir = cadmpeg_ir::examples::unit_cube()?;
    let plan = cadmpeg_codec_step::StepCodec::default().plan(
        cadmpeg_ir::codec::write::EncodeInput::new(&ir, None).with_target(
            cadmpeg_ir::codec::write::target::TargetRequest::Explicit("step:ap214"),
        ),
    )?;
    let mut bytes = Vec::new();
    plan.write_to(&mut bytes)?;
    Ok(bytes)
}

fn synthetic_solidcraft_box() -> Result<Vec<u8>, SeedError> {
    let document = br#"{"format":"solidcraft/57","name":"Block","units":"mm","params":[{"name":"w","expr":"20 mm","unit":"mm","model":false}],"features":[{"id":1,"name":"Box1","suppressed":false,"type":"box","corner":[0.0,0.0,0.0],"length":"w","width":"10 mm","height":"5 mm","operation":"new_body"}],"appearances":{"bodies":{}}}"#;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        writer
            .start_file("document.json", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut writer, document)?;
        writer
            .start_file("container.json", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut writer, br#"{"format":"solidcraft-container/1"}"#)?;
        writer.finish().map_err(std::io::Error::other)?;
    }
    Ok(cursor.into_inner())
}

fn synthetic_onshape_plate() -> Result<Vec<u8>, SeedError> {
    let step = synthetic_step_cube()?;
    let members: &[(&str, &[u8])] = &[
        (
            "manifest.json",
            br#"{"schema":"dutchman.onshape-bundle/1","document":{"id":"synthetic-document","microversion":"synthetic-microversion"},"elements":[{"id":"studio","type":"PARTSTUDIO"}]}"#,
        ),
        (
            "partstudios/studio/features.json",
            br#"{"btType":"BTFeatureListResponse-2457","rollbackIndex":2,"defaultFeatures":[],"features":[{"btType":"BTMSketch-151","constraints":[],"entities":[{"btType":"BTMSketchCurveSegment-155","endParam":0.02,"endPointId":"line0.end","entityId":"line0","geometry":{"btType":"BTCurveGeometryLine-117","dirX":1.0,"dirY":0.0,"pntX":0,"pntY":0},"startParam":0,"startPointId":"line0.start"},{"btType":"BTMSketchCurveSegment-155","endParam":0.01,"endPointId":"line1.end","entityId":"line1","geometry":{"btType":"BTCurveGeometryLine-117","dirX":0.0,"dirY":1.0,"pntX":0.02,"pntY":0},"startParam":0,"startPointId":"line1.start"},{"btType":"BTMSketchCurveSegment-155","endParam":0.02,"endPointId":"line2.end","entityId":"line2","geometry":{"btType":"BTCurveGeometryLine-117","dirX":-1.0,"dirY":0.0,"pntX":0.02,"pntY":0.01},"startParam":0,"startPointId":"line2.start"},{"btType":"BTMSketchCurveSegment-155","endParam":0.01,"endPointId":"line3.end","entityId":"line3","geometry":{"btType":"BTCurveGeometryLine-117","dirX":0.0,"dirY":-1.0,"pntX":0,"pntY":0.01},"startParam":0,"startPointId":"line3.start"}],"featureId":"Base sketch","featureType":"newSketch","name":"Base sketch","parameters":[{"btType":"BTMParameterQueryList-148","parameterId":"sketchPlane","queries":[{"btType":"BTMIndividualCreatedByQuery-137","featureId":"Top"}]}]},{"btType":"BTMFeature-134","featureId":"Plate","featureType":"extrude","name":"Plate","parameters":[{"btType":"BTMParameterEnum-145","parameterId":"bodyType","value":"SOLID"},{"btType":"BTMParameterEnum-145","parameterId":"operationType","value":"NEW"},{"btType":"BTMParameterQueryList-148","parameterId":"entities","queries":[{"btType":"BTMIndividualSketchRegionQuery-140","featureId":"Base sketch"}]},{"btType":"BTMParameterEnum-145","parameterId":"endBound","value":"BLIND"},{"btType":"BTMParameterQuantity-147","expression":"2 mm","parameterId":"depth"}]}],"sourceMicroversion":"synthetic-microversion"}"#,
        ),
        ("partstudios/studio/bodydetails/index.json", b"[0]"),
        (
            "partstudios/studio/bodydetails/0.json",
            br#"{"bodies":[{"edges":[],"faces":[],"id":"body","type":"SOLID","vertices":[]}],"microversionId":"synthetic-microversion"}"#,
        ),
        ("partstudios/studio/export.step", &step),
    ];
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        for &(name, bytes) in members {
            writer
                .start_file(name, options)
                .map_err(std::io::Error::other)?;
            std::io::Write::write_all(&mut writer, bytes)?;
        }
        writer.finish().map_err(std::io::Error::other)?;
    }
    Ok(cursor.into_inner())
}

fn synthetic_onshape_seed() -> std::io::Result<Vec<u8>> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        writer
            .start_file("manifest.json", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(
            &mut writer,
            br#"{"schema":"dutchman.onshape-bundle/1","document":{"id":"synthetic-document","microversion":"synthetic-microversion"},"elements":[{"id":"studio","type":"PARTSTUDIO"}]}"#,
        )?;
        writer
            .start_file("partstudios/studio/features.json", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(
            &mut writer,
            br#"{"btType":"BTFeatureListResponse-2457","rollbackIndex":1,"defaultFeatures":[],"features":[],"sourceMicroversion":"synthetic-microversion"}"#,
        )?;
        writer
            .start_file("partstudios/studio/bodydetails/index.json", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut writer, b"[]")?;
        writer.finish().map_err(std::io::Error::other)?;
    }
    Ok(cursor.into_inner())
}

fn synthetic_3dxml_seed() -> std::io::Result<Vec<u8>> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        writer
            .start_file("Manifest.xml", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(
            &mut writer,
            br#"<?xml version="1.0" encoding="utf-8"?><Manifest><Root>Part.3dxml</Root></Manifest>"#,
        )?;
        writer
            .start_file("Part.3dxml", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(
            &mut writer,
            br#"<?xml version="1.0" encoding="utf-8"?><Model_3dxml xmlns="http://www.3ds.com/xsd/3DXML"><Header><SchemaVersion>4.3</SchemaVersion><Title>Seed</Title></Header><ProductStructure root="1"><Reference3D id="1" name="Part"/></ProductStructure></Model_3dxml>"#,
        )?;
        writer.finish().map_err(std::io::Error::other)?;
    }
    Ok(cursor.into_inner())
}

fn synthetic_dwf_seed() -> std::io::Result<Vec<u8>> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        writer
            .start_file("manifest.xml", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(
            &mut writer,
            br#"<?xml version="1.0" encoding="utf-8"?><dwf:Manifest version="6.0" xmlns:dwf="http://schemas.autodesk.com/dwf/2003/manifest"><dwf:Sections><dwf:Section type="com.autodesk.dwf.eModel" name="com.autodesk.dwf.eModel_01" title="Seed"><dwf:Toc><dwf:Resource role="descriptor" mime="text/xml" href="com.autodesk.dwf.eModel_01/descriptor.xml"/><dwf:Resource role="3d graphics" mime="application/x-w3d" href="com.autodesk.dwf.eModel_01/model.w3d"/></dwf:Toc></dwf:Section></dwf:Sections></dwf:Manifest>"#,
        )?;
        writer
            .start_file("com.autodesk.dwf.eModel_01/descriptor.xml", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(
            &mut writer,
            br#"<?xml version="1.0" encoding="utf-8"?><eModel:Section version="1.0" name="com.autodesk.dwf.eModel_01" title="Seed" xmlns:eModel="http://schemas.autodesk.com/dwf/eModel"><eModel:Units type="millimeters"/></eModel:Section>"#,
        )?;
        writer
            .start_file("com.autodesk.dwf.eModel_01/model.w3d", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut writer, b";; HSF V10.00 \nZseed")?;
        writer.finish().map_err(std::io::Error::other)?;
    }
    let mut out = b"(DWF V06.00)".to_vec();
    out.extend_from_slice(&cursor.into_inner());
    Ok(out)
}

const SYNTHETIC_FBX_SEED: &[u8] = concat!(
    "; FBX 7.4.0 project file\n",
    "FBXHeaderExtension: {\n",
    "\tFBXHeaderVersion: 1003\n",
    "\tFBXVersion: 7400\n",
    "}\n",
    "GlobalSettings: {\n",
    "\tProperties70: {\n",
    "\t\tP: \"UnitScaleFactor\", \"double\", \"Number\", \"\",1\n",
    "\t}\n",
    "}\n",
    "Objects: {\n",
    "\tGeometry: 100, \"Geometry::Tri\", \"Mesh\" {\n",
    "\t\tVertices: *9 {\n",
    "\t\t\ta: 0,0,0,1,0,0,0,1,0\n",
    "\t\t}\n",
    "\t\tPolygonVertexIndex: *3 {\n",
    "\t\t\ta: 0,1,-3\n",
    "\t\t}\n",
    "\t}\n",
    "\tModel: 200, \"Model::Tri\", \"Mesh\" {\n",
    "\t\tProperties70: {\n",
    "\t\t\tP: \"Lcl Translation\", \"Lcl Translation\", \"\", \"A\", 1, 2, 3\n",
    "\t\t}\n",
    "\t}\n",
    "}\n",
    "Connections: {\n",
    "\tC: \"OO\",100,200\n",
    "\tC: \"OO\",200,0\n",
    "}\n",
)
.as_bytes();

const SYNTHETIC_VDA_SEED: &[u8] = concat!(
    "H1      = HEADER / 2                                                    00000010\n",
    "VDA-FS 2.0 FUZZ SEED                                                    00000020\n",
    "UNIT = MM                                                               00000030\n",
    "P1      = POINT / 0.0, 0.0, 0.0                                         00000040\n",
    "C1      = CURVE / 1, 0.0, 1.0, 2, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0         00000050\n",
    "S1      = SURF / 1, 1, 0.0, 1.0, 0.0, 1.0, 2, 2,                        00000060\n",
    "          0.0, 10.0, 0.0, 0.0, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 0.0, 0.0  00000070\n",
    "END                                                                     00000080\n",
)
.as_bytes();

fn synthetic_nwd_seed() -> std::io::Result<Vec<u8>> {
    let mut out =
        b"#LcUStream-V1.1 binary double release C lichunk-007 navisworks:448 lizlib\n".to_vec();
    out.extend_from_slice(b"LcOpPublish\0Title=Seed Model\0Author=Seed\0");
    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(
        &mut encoder,
        b"LcOaPartition\0LcOaGeometry\0LcOpViewpoint\0LcClTest\0LcOaProperty\0",
    )?;
    out.extend_from_slice(&encoder.finish()?);
    Ok(out)
}

fn synthetic_ckd_seed() -> Vec<u8> {
    let mut out = b"KeyCreator CKD V2024.0\n".to_vec();
    out.extend_from_slice(
        b"Title=Seed Block\0Author=Seed\0Units=mm\0EntityTable\0LevelTable\0LayoutData\0NotesData\0",
    );
    out.extend_from_slice(b"ACIS BinaryFile");
    for word in [21_800_u32, 0, 1, 0] {
        out.extend_from_slice(&word.to_le_bytes());
    }
    out.extend_from_slice(b"\x0d\x04body\x0c\xff\xff\xff\xff\x11\x0d\x10End-of-ACIS-data");
    out
}

fn synthetic_kompas_seed() -> std::io::Result<Vec<u8>> {
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        writer
            .start_file("MetaInfo", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(
            &mut writer,
            br#"<?xml version="1.0" encoding="utf-8"?><MetaInfo kompasVersion="V22.0" docType="part"/>"#,
        )?;
        writer
            .start_file("MetaProductInfo", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(
            &mut writer,
            br#"<?xml version="1.0" encoding="utf-8"?><MetaProductInfo docType="m3d" designation="SEED.001" name="Seed Part" material="Steel 45" mass="1.0 kg"/>"#,
        )?;
        writer
            .start_file("Model", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut writer, b"C3D\x00Math3D\x00MbSolid\x00seed")?;
        writer.finish().map_err(std::io::Error::other)?;
    }
    Ok(cursor.into_inner())
}

fn push_skp_mfc_utf16(out: &mut Vec<u8>, text: &str) {
    let units: Vec<u16> = text.encode_utf16().collect();
    out.extend_from_slice(&[0xFF, 0xFE, 0xFF]);
    out.push(u8::try_from(units.len()).expect("seed string length fits u8"));
    for unit in units {
        out.extend_from_slice(&unit.to_le_bytes());
    }
}

fn push_skp_tlv(out: &mut Vec<u8>, tag: u16, payload: &[u8]) {
    out.extend_from_slice(&tag.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(payload.len())
            .expect("seed tlv payload fits u32")
            .to_le_bytes(),
    );
    out.extend_from_slice(payload);
}

fn synthetic_skp_vff_seed() -> std::io::Result<Vec<u8>> {
    let mut out = Vec::new();
    push_skp_mfc_utf16(&mut out, "SketchUp Model");
    push_skp_mfc_utf16(&mut out, "{23.2.0}");
    out.extend_from_slice(b"VFF");
    out.extend_from_slice(&8_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&13_u16.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());

    let mut meta_body = Vec::new();
    push_skp_tlv(&mut meta_body, 0x0075, b"23.2.0");
    push_skp_tlv(&mut meta_body, 0x0076, &23_u16.to_le_bytes());
    push_skp_tlv(&mut meta_body, 0x0077, &3_u16.to_le_bytes());
    push_skp_tlv(&mut meta_body, 0x0073, &1_u16.to_le_bytes());
    push_skp_tlv(&mut meta_body, 0x0074, &13_u16.to_le_bytes());
    push_skp_tlv(&mut meta_body, 0x006D, b"Meter");
    let mut meta = Vec::new();
    push_skp_tlv(&mut meta, 0x0064, &meta_body);

    let mut model_body = Vec::new();
    push_skp_tlv(&mut model_body, 501, &[0, 0, 0, 0]);
    let mut model = Vec::new();
    push_skp_tlv(&mut model, 0x01F4, &model_body);

    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let options = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .last_modified_time(zip::DateTime::default());
        writer
            .start_file("meta/meta.dat", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut writer, &meta)?;
        writer
            .start_file("model.dat", options)
            .map_err(std::io::Error::other)?;
        std::io::Write::write_all(&mut writer, &model)?;
        writer.finish().map_err(std::io::Error::other)?;
    }
    out.extend_from_slice(&cursor.into_inner());
    Ok(out)
}

fn synthetic_skp_classic_seed() -> Vec<u8> {
    let mut out = Vec::new();
    push_skp_mfc_utf16(&mut out, "SketchUp Model");
    push_skp_mfc_utf16(&mut out, "{16.1.1449}");
    out.extend_from_slice(&[0_u8; 16]);
    push_skp_mfc_utf16(&mut out, "");
    out.extend_from_slice(&1_480_176_499_u32.to_le_bytes());
    out.extend_from_slice(b"\xff\xff\x00\x00\x0b\x00CVersionMap");
    push_skp_mfc_utf16(&mut out, "CArcCurve");
    out.extend_from_slice(&3_u32.to_le_bytes());
    push_skp_mfc_utf16(&mut out, "End-Of-Version-Map");
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&1200_u32.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out
}

fn synthetic_prc_seed() -> std::io::Result<Vec<u8>> {
    use flate2::write::ZlibEncoder;
    use flate2::Compression;
    use std::io::Write;

    let zlib = |payload: &[u8]| -> std::io::Result<Vec<u8>> {
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(payload)?;
        enc.finish()
    };

    // Valid zlib payloads opening with PRC section entity tags (303..307 and 301).
    let globals = zlib(&[0x4b, 0xe0, 0x28])?;
    let tree = zlib(&[0x98, 0x40, 0x4c])?;
    let tess = zlib(&[0x98, 0xc0, 0x48])?;
    let geom = zlib(&[0x99, 0x40, 0x4c])?;
    let extra = zlib(&[0x99, 0xc0, 0x4c])?;
    let model_file = zlib(&[0x4b, 0x60, 0x28, 0x00])?;

    let mut fs_header = Vec::with_capacity(47);
    fs_header.extend_from_slice(b"PRC");
    push_u32(&mut fs_header, 8137);
    push_u32(&mut fs_header, 8137);
    for word in [0x0102_0304_u32, 0x0506_0708, 1, 0xa5a5_5a5a] {
        push_u32(&mut fs_header, word);
    }
    for _ in 0..4 {
        push_u32(&mut fs_header, 0);
    }
    push_u32(&mut fs_header, 0);

    let off0 = 107_usize;
    let off1 = off0 + fs_header.len();
    let off2 = off1 + globals.len();
    let off3 = off2 + tree.len();
    let off4 = off3 + tess.len();
    let off5 = off4 + geom.len();
    let mf_off = off5 + extra.len();
    let file_size = mf_off + model_file.len();

    let mut out = Vec::with_capacity(file_size);
    out.extend_from_slice(b"PRC");
    push_u32(&mut out, 8137);
    push_u32(&mut out, 8137);
    for word in [0x0102_0304_u32, 0x0506_0708, 2, 0xa5a5_5a5a] {
        push_u32(&mut out, word);
    }
    for _ in 0..4 {
        push_u32(&mut out, 0);
    }
    push_u32(&mut out, 1);
    for word in [0x0102_0304_u32, 0x0506_0708, 1, 0xa5a5_5a5a] {
        push_u32(&mut out, word);
    }
    push_u32(&mut out, 0);
    push_u32(&mut out, 6);
    for offset in [off0, off1, off2, off3, off4, off5] {
        push_u32(
            &mut out,
            u32::try_from(offset).map_err(|_| std::io::Error::other("PRC offset fits u32"))?,
        );
    }
    push_u32(
        &mut out,
        u32::try_from(mf_off).map_err(|_| std::io::Error::other("PRC offset fits u32"))?,
    );
    push_u32(
        &mut out,
        u32::try_from(file_size).map_err(|_| std::io::Error::other("PRC size fits u32"))?,
    );
    push_u32(&mut out, 0);
    out.extend_from_slice(&fs_header);
    out.extend_from_slice(&globals);
    out.extend_from_slice(&tree);
    out.extend_from_slice(&tess);
    out.extend_from_slice(&geom);
    out.extend_from_slice(&extra);
    out.extend_from_slice(&model_file);
    Ok(out)
}

fn synthetic_3d_pdf_seed(prc: &[u8]) -> Vec<u8> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /PRC /Length ");
    pdf.extend_from_slice(prc.len().to_string().as_bytes());
    pdf.extend_from_slice(b" >>\nstream\n");
    pdf.extend_from_slice(prc);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
    pdf
}

fn synthetic_u3d_seed() -> Vec<u8> {
    // Minimal ECMA-363 File Header Block (no-compression + defined-units = 0x0c,
    // 32-byte data section, 0.001 m/unit) followed by a 1-triangle CLOD Base Mesh
    // Continuation block (0xFFFFFF3B).
    let mut mesh_data = Vec::new();
    push_u16(&mut mesh_data, 3);
    mesh_data.extend_from_slice(b"Tri");
    push_u32(&mut mesh_data, 0); // chain index
    push_u32(&mut mesh_data, 1); // base face count
    push_u32(&mut mesh_data, 3); // base position count
    push_u32(&mut mesh_data, 0); // base normal count
    push_u32(&mut mesh_data, 0); // diffuse
    push_u32(&mut mesh_data, 0); // specular
    push_u32(&mut mesh_data, 0); // texcoord
    for coord in [0.0_f32, 0.0, 0.0, 10.0, 0.0, 0.0, 0.0, 10.0, 0.0] {
        mesh_data.extend_from_slice(&coord.to_le_bytes());
    }
    for word in [0_u32, 0, 1, 2] {
        push_u32(&mut mesh_data, word);
    }

    let mut mesh_block = Vec::new();
    push_u32(&mut mesh_block, 0xFFFF_FF3B);
    push_u32(&mut mesh_block, u32::try_from(mesh_data.len()).unwrap_or(0));
    push_u32(&mut mesh_block, 0);
    mesh_block.extend_from_slice(&mesh_data);
    while !mesh_block.len().is_multiple_of(4) {
        mesh_block.push(0);
    }

    let header_len: usize = 12 + 32;
    let total_len = header_len + mesh_block.len();
    let mut out = Vec::with_capacity(total_len);
    out.extend_from_slice(b"U3D\0");
    push_u32(&mut out, 32); // data_size
    push_u32(&mut out, 0); // meta_size
    out.extend_from_slice(&0_i16.to_le_bytes()); // major
    out.extend_from_slice(&0_i16.to_le_bytes()); // minor
    push_u32(&mut out, 0x0000_000c); // no-compression + defined-units
    push_u32(&mut out, u32::try_from(header_len).unwrap_or(44));
    out.extend_from_slice(&(u64::try_from(total_len).unwrap_or(44)).to_le_bytes());
    push_u32(&mut out, 106); // UTF-8
    out.extend_from_slice(&0.001_f64.to_le_bytes()); // mm
    out.extend_from_slice(&mesh_block);
    out
}

fn synthetic_u3d_3d_pdf_seed(u3d: &[u8]) -> Vec<u8> {
    let mut pdf = Vec::new();
    pdf.extend_from_slice(b"%PDF-1.7\n1 0 obj\n<< /Type /3D /Subtype /U3D /Length ");
    pdf.extend_from_slice(u3d.len().to_string().as_bytes());
    pdf.extend_from_slice(b" >>\nstream\n");
    pdf.extend_from_slice(u3d);
    pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF\n");
    pdf
}

fn synthetic_dwg_seed() -> Vec<u8> {
    // Minimal valid AC1015 (AutoCAD 2000) header with 3 section locators, CRC-16, and sentinel.
    const LOCATOR_COUNT: usize = 3;
    const CRC_OFF: usize = 0x19 + LOCATOR_COUNT * 9;
    const TOTAL_LEN: usize = 0x80;
    const SENTINEL: [u8; 16] = [
        0x95, 0xA0, 0x4E, 0x28, 0x99, 0x82, 0x1A, 0xE5, 0x5E, 0x41, 0xE0, 0x5F, 0x9D, 0x3A, 0x4D,
        0x00,
    ];
    let mut file = [0_u8; TOTAL_LEN];
    file[0x00..0x06].copy_from_slice(b"AC1015");
    file[0x0B] = 0x0F;
    file[0x0C] = 0x01;
    file[0x13..0x15].copy_from_slice(&30_u16.to_le_bytes());
    file[0x15..0x19].copy_from_slice(&3_u32.to_le_bytes());
    let mut off = 0x19;
    for (rec_no, seeker, size) in [(0_u8, 0x50_u32, 16_u32), (1, 0x60, 16), (2, 0x70, 16)] {
        file[off] = rec_no;
        file[off + 1..off + 5].copy_from_slice(&seeker.to_le_bytes());
        file[off + 5..off + 9].copy_from_slice(&size.to_le_bytes());
        off += 9;
    }
    let mut crc: u16 = 0;
    for &byte in &file[..CRC_OFF] {
        crc ^= u16::from(byte);
        for _ in 0..8 {
            if crc & 1 != 0 {
                crc = (crc >> 1) ^ 0xA001;
            } else {
                crc >>= 1;
            }
        }
    }
    crc ^= 0xA598;
    file[CRC_OFF..CRC_OFF + 2].copy_from_slice(&crc.to_le_bytes());
    file[CRC_OFF + 2..CRC_OFF + 18].copy_from_slice(&SENTINEL);
    file.to_vec()
}

fn synthetic_ifc_seed() -> Vec<u8> {
    b"ISO-10303-21;\n\
      HEADER;\n\
      FILE_DESCRIPTION(('ViewDefinition [ReferenceView]'),'2;1');\n\
      FILE_NAME('seed.ifc','2026-01-01T00:00:00',(''),(''),'','','');\n\
      FILE_SCHEMA(('IFC4'));\n\
      ENDSEC;\n\
      DATA;\n\
      #1=IFCPROJECT('0123456789abcdef012345',$,'Seed',$,$,$,$,$,$);\n\
      ENDSEC;\n\
      END-ISO-10303-21;\n"
        .to_vec()
}

fn synthetic_zw3d_seed() -> Vec<u8> {
    // Minimal 768-byte Z3 asterisk-padded preamble plus representative body markers.
    let mut file = vec![b'*'; 0x300];
    file[0x000..0x002].copy_from_slice(b"Z3");
    file[0x07F] = b'\n';
    file[0x080..0x082].copy_from_slice(b"@,");
    file[0x0FF] = b'\n';
    file[0x17F] = b'\n';
    file[0x1FF] = b'\n';
    file[0x2FF] = b'\n';
    file.extend_from_slice(b"WINDOWSNT 0000 CGAT DMAT");
    file
}

fn synthetic_dgn_v7_seed() -> Vec<u8> {
    let mut tcb = vec![0_u8; 1536];
    let w0: u16 = (9 << 8) | 8;
    let wtf: u16 = 766;
    tcb[0..2].copy_from_slice(&w0.to_le_bytes());
    tcb[2..4].copy_from_slice(&wtf.to_le_bytes());
    tcb[1114..1116].copy_from_slice(&10_u16.to_le_bytes());
    tcb[1118..1120].copy_from_slice(&1000_u16.to_le_bytes());
    tcb[1120..1124].copy_from_slice(b"musu");
    tcb.extend_from_slice(&0xFFFF_u16.to_le_bytes());
    tcb
}

fn synthetic_dgn_v8_seed() -> std::io::Result<Vec<u8>> {
    synthetic_storage_cfb(
        1,
        [0_u8; 16],
        &[
            (1, "Dgn~H", NO_SECTOR, 2),
            (2, "Dgn~Mf", NO_SECTOR, 3),
            (3, "Dgn-Md", NO_SECTOR, NO_SECTOR),
        ],
    )
}

fn synthetic_catiav4_seed() -> Vec<u8> {
    // Minimal valid 80-byte-framed CATIA V4 .model container with control, empty data, and terminator records.
    const REC: usize = 80;
    const SPACE: u8 = 0x40;
    let mut out = Vec::with_capacity(REC * 9);
    // Record 0: EBCDIC space-padded model name ("MIN")
    let mut rec0 = [SPACE; REC];
    rec0[0..3].copy_from_slice(&[0xD4, 0xC9, 0xD5]);
    out.extend_from_slice(&rec0);
    // Record 1: ASCII "CATIA   " + header version 7
    let mut rec1 = [0_u8; REC];
    rec1[0..8].copy_from_slice(b"CATIA   ");
    rec1[0x20..0x24].copy_from_slice(&7_u32.to_be_bytes());
    out.extend_from_slice(&rec1);
    // Record 2: EBCDIC "ASCI" charset tag + platform code 120
    let mut rec2 = [0_u8; REC];
    rec2[48..52].copy_from_slice(&[0xC1, 0xE2, 0xC3, 0xC9]);
    rec2[52..56].copy_from_slice(&120_u32.to_be_bytes());
    out.extend_from_slice(&rec2);
    // Chunk 0: 0xB0-byte (176B) control header padded to 240B
    let ctrl_len: u32 = 0xB0;
    let mut hdr0 = [SPACE; REC];
    hdr0[0..4].copy_from_slice(&ctrl_len.to_be_bytes());
    out.extend_from_slice(&hdr0);
    let mut ctrl = vec![0_u8; 0xB0];
    ctrl[0..4].copy_from_slice(&ctrl_len.to_be_bytes());
    ctrl[0x50..0x58].copy_from_slice(&1.0_f64.to_be_bytes());
    out.extend_from_slice(&ctrl);
    out.resize(out.len() + (REC - (ctrl.len() % REC)), SPACE);
    // Terminator records
    for _ in 0..2 {
        let mut sent = [SPACE; REC];
        sent[0..4].copy_from_slice(&0xFFFF_FFFF_u32.to_be_bytes());
        out.extend_from_slice(&sent);
    }
    out
}

fn synthetic_wire_seed() -> Vec<u8> {
    let mut file = [0_u8; 0x30];
    file[0x0C..0x1F].copy_from_slice(b"Alias PowerAnimator");
    file[0x24..0x27].copy_from_slice(b"07.");
    file.to_vec()
}

fn synthetic_dxf_seed() -> Vec<u8> {
    b"0\nSECTION\n2\nHEADER\n9\n$ACADVER\n1\nAC1015\n9\n$INSUNITS\n70\n4\n0\nENDSEC\n0\nSECTION\n2\nENTITIES\n0\nLINE\n8\n0\n10\n0.0\n20\n0.0\n11\n1.0\n21\n0.0\n0\nENDSEC\n0\nEOF\n".to_vec()
}

fn synthetic_slvs_seed() -> Vec<u8> {
    let mut out = b"\xb1\xb2\xb3SolveSpaceREVa\n\n".to_vec();
    out.extend_from_slice(
        br"Group.h.v=00000001
Group.type=5000
Group.name=#references
Group.visible=1
Group.suppress=0
Group.remap={
}
Group.impFile=
Group.impFileRel=
AddGroup

Entity.h.v=00010001
Entity.type=2000
Entity.construction=0
Entity.actVisible=1
AddEntity

Entity.h.v=00010002
Entity.type=2000
Entity.construction=0
Entity.actPoint.x=10.0
Entity.actVisible=1
AddEntity

Entity.h.v=00010000
Entity.type=11000
Entity.construction=0
Entity.point[0].v=00010001
Entity.point[1].v=00010002
Entity.actVisible=1
AddEntity
",
    );
    out
}

fn synthetic_registry_seed() -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u32(&mut bytes, 0);
    push_u16(&mut bytes, 0);
    push_u16(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    bytes
}

fn synthetic_database_seed() -> std::io::Result<Vec<u8>> {
    let mut bytes = [0x42; 16].to_vec();
    push_u32(&mut bytes, 31);
    push_version(&mut bytes, 24);
    bytes.extend_from_slice(&17_u64.to_le_bytes());
    push_version(&mut bytes, 25);
    bytes.extend_from_slice(&18_u64.to_le_bytes());
    push_utf16(&mut bytes, "synthetic database")?;
    Ok(bytes)
}

fn synthetic_meta_table_body() -> std::io::Result<Vec<u8>> {
    let mut body = Vec::new();
    for value in [3_u16, 0, 2, 1, 0, 4, 0] {
        push_u16(&mut body, value);
    }
    push_counted(&mut body, &[0x8000_0000], 4)?;
    push_counted(&mut body, &[], 10)?;
    push_counted(&mut body, &[], 28)?;
    push_u32(&mut body, 1);
    body.extend_from_slice(&[
        0x5c, 0x59, 0x45, 0xf6, 0xd5, 0x11, 0x33, 0x13, 0x10, 0x00, 0x60, 0xa6, 0xbb, 0xa6, 0x47,
        0xb5,
    ]);
    push_u16(&mut body, 1);
    push_u32(&mut body, 2);
    push_u16(&mut body, 3);
    push_u32(&mut body, 4);
    push_u32(&mut body, 32);
    let payloads = [0_usize, 0, 0, 0, 0, 0, 72];
    let counts = [u32::MAX, 0, 0, 0, 0, 0, 18];
    push_u32(&mut body, counts[0]);
    pad_zeros(&mut body, payloads[0]);
    for index in 1..payloads.len() {
        push_u32(
            &mut body,
            u32::try_from(payloads[index - 1] + 4)
                .map_err(|_| std::io::Error::other("payload offset fits u32"))?,
        );
        push_u32(&mut body, counts[index]);
        pad_zeros(&mut body, payloads[index]);
    }
    body.extend_from_slice(&[0x77; 16]);
    Ok(body)
}

fn synthetic_property_set_seed() -> Vec<u8> {
    let mut bytes = Vec::new();
    push_u16(&mut bytes, 0xfffe);
    push_u16(&mut bytes, 0);
    push_u32(&mut bytes, 0);
    bytes.extend_from_slice(&[0; 16]);
    push_u32(&mut bytes, 1);
    bytes.extend_from_slice(&[0x11; 16]);
    push_u32(&mut bytes, 48);
    push_u32(&mut bytes, 8);
    push_u32(&mut bytes, 0);
    bytes
}

fn push_counted(bytes: &mut Vec<u8>, values: &[u32], item_size: usize) -> std::io::Result<()> {
    push_u32(
        bytes,
        u32::try_from(values.len())
            .map_err(|_| std::io::Error::other("counted length fits u32"))?,
    );
    for value in values {
        push_u32(bytes, *value);
    }
    pad_zeros(bytes, values.len() * (item_size - SLOT_BYTES));
    push_u32(
        bytes,
        u32::try_from(4 + values.len() * item_size)
            .map_err(|_| std::io::Error::other("counted size fits u32"))?,
    );
    Ok(())
}

fn push_u16(bytes: &mut Vec<u8>, value: u16) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn push_u32(bytes: &mut Vec<u8>, value: u32) {
    bytes.extend_from_slice(&value.to_le_bytes());
}

fn generate_ironcad_submodule_seeds() -> Result<(), SeedError> {
    println!("Generating IronCAD sub-module seeds...");
    let too_long = || std::io::Error::other("IronCAD seed name exceeds its length byte");
    let mut acis = acis_header(3200)?;
    acis.extend(interned_acis_records().ok_or_else(too_long)?);
    write_seed("seeds/sab_solved_records", "interned_body_lump", &acis)?;
    write_seed("seeds/parasolid_native", "point", &native_parasolid_seed())?;
    let mut tree = vec![0];
    tree.extend(ironcad_tree_seed());
    write_seed("seeds/ironcad_scene", "record_tree", &tree)?;
    let mut records = vec![1];
    records.extend(public_access_seed().ok_or_else(too_long)?);
    write_seed("seeds/ironcad_scene", "public_access", &records)?;
    let mut units = vec![2];
    for name in [
        "Millimeters",
        "mm",
        "Degrees",
        "deg",
        "Centimeters",
        "Kilograms",
    ] {
        units.extend(scene_name(name).ok_or_else(too_long)?);
    }
    write_seed("seeds/ironcad_scene", "document_units", &units)?;
    Ok(())
}

/// An interned identifier token: text, `%`, and the little-endian name id.
fn interned_name(text: &str, id: u32) -> Option<Vec<u8>> {
    let mut out = vec![0x0d, u8::try_from(text.len() + 5).ok()?];
    out.extend_from_slice(text.as_bytes());
    out.push(b'%');
    out.extend_from_slice(&id.to_le_bytes());
    Some(out)
}

fn sab_ref(value: i32) -> Vec<u8> {
    let mut out = vec![0x0c];
    out.extend_from_slice(&value.to_le_bytes());
    out
}

fn sab_long(value: i32) -> Vec<u8> {
    let mut out = vec![0x04];
    out.extend_from_slice(&value.to_le_bytes());
    out
}

fn interned_acis_records() -> Option<Vec<u8>> {
    let prefix = [sab_ref(-1), sab_long(-1), sab_long(-1), sab_ref(-1)].concat();
    let mut out = vec![0x0a, 0x07, 3];
    out.extend_from_slice(b"key");
    out.extend(interned_name("body", 1)?);
    out.extend_from_slice(&prefix);
    out.extend([sab_long(0), sab_ref(1), sab_ref(-1), sab_ref(-1)].concat());
    out.push(0x11);
    out.extend(interned_name("lump", 2)?);
    out.extend_from_slice(&prefix);
    out.extend([sab_ref(-1), sab_ref(-1), sab_ref(0)].concat());
    out.push(0x11);
    out.extend(interned_name("", 2)?);
    out.extend_from_slice(&prefix);
    out.extend([sab_ref(-1), sab_ref(-1), sab_ref(0)].concat());
    out.push(0x11);
    out.extend_from_slice(&[0x0d, 16]);
    out.extend_from_slice(b"End-of-ACIS-data");
    Some(out)
}

fn native_parasolid_seed() -> Vec<u8> {
    let description = b": TRANSMIT FILE created by modeller version 3401176";
    let schema = b"SCH_3401176_34101_13006";
    let mut out = vec![0x41];
    out.extend_from_slice(&u16::try_from(description.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(description);
    out.extend_from_slice(&u32::try_from(schema.len()).unwrap_or(0).to_le_bytes());
    out.extend_from_slice(schema);
    out.extend_from_slice(&231_u16.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(&29_u16.to_le_bytes());
    out.push(7);
    out.extend_from_slice(b"CCCCCCA\x05extra");
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&0_u32.to_le_bytes());
    out.extend_from_slice(b"\x01dZ");
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&7_u32.to_le_bytes());
    for _ in 0..4 {
        out.extend_from_slice(&0_u32.to_le_bytes());
    }
    for value in [1.0_f64, 2.0, 3.0] {
        out.extend_from_slice(&value.to_le_bytes());
    }
    out.extend_from_slice(&9_u32.to_le_bytes());
    out.extend_from_slice(&[1, 0, 0, 0, 0, 0]);
    out
}

fn tree_node(items: &[Vec<u8>]) -> Vec<u8> {
    let content = items.concat();
    let mut out = u64::try_from(content.len() + 8)
        .unwrap_or(0)
        .to_le_bytes()
        .to_vec();
    out.extend(content);
    out
}

fn kernel_record(kernel: u32, body: &[u8]) -> Vec<u8> {
    let mut out = u32::try_from(24 + body.len())
        .unwrap_or(0)
        .to_le_bytes()
        .to_vec();
    for word in [0x0009_b401, kernel, 1, 1, 1, 0] {
        out.extend_from_slice(&u32::to_le_bytes(word));
    }
    out.extend_from_slice(body);
    out
}

fn ironcad_tree_seed() -> Vec<u8> {
    tree_node(&[
        tree_node(&[
            tree_node(&[tree_node(&[])]),
            kernel_record(0x8000_0002, b"feature"),
        ]),
        kernel_record(0x8000_0002, b"result"),
        tree_node(&[]),
    ])
}

fn scene_name(text: &str) -> Option<Vec<u8>> {
    let mut out = vec![0xff, 0xff, 0xfe];
    out.push(u8::try_from(text.encode_utf16().count()).ok()?);
    out.extend(text.encode_utf16().flat_map(u16::to_le_bytes));
    Some(out)
}

fn scene_property(name: &str, kind: u16, value: &[u8]) -> Vec<u8> {
    let name: Vec<u8> = name
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut out = vec![0xf4, 0xff];
    out.extend_from_slice(&u32::try_from(name.len()).unwrap_or(0).to_le_bytes());
    out.extend(name);
    out.extend_from_slice(&kind.to_le_bytes());
    out.extend_from_slice(value);
    out
}

fn scene_text(text: &str) -> Vec<u8> {
    let units: Vec<u8> = text
        .encode_utf16()
        .chain([0])
        .flat_map(u16::to_le_bytes)
        .collect();
    let mut out = u32::try_from(units.len())
        .unwrap_or(0)
        .to_le_bytes()
        .to_vec();
    out.extend(units);
    out
}

fn public_access_seed() -> Option<Vec<u8>> {
    const PROPERTY_SET: [u8; 20] = [
        0x02, 0x00, 0x00, 0x00, 0x4a, 0x00, 0xe1, 0x3d, 0x2d, 0x92, 0xcf, 0x11, 0xac, 0x2e, 0x00,
        0xa0, 0x24, 0x58, 0x1e, 0x5c,
    ];
    let part = |name: &str, translation: [f64; 3]| {
        let mut out = scene_name(name)?;
        out.extend_from_slice(&PROPERTY_SET);
        out.extend(scene_property("MassDensity", 5, &7800.0_f64.to_le_bytes()));
        out.extend(scene_property("PartName", 8, &scene_text(name)));
        out.extend(scene_property("ModelGUID", 8, &scene_text("{0}")));
        out.extend_from_slice(&[0; 41]);
        let mut matrix = [0.0_f64; 16];
        for index in [0, 5, 10, 15] {
            matrix[index] = 1.0;
        }
        matrix[12..15].copy_from_slice(&translation);
        for value in matrix {
            out.extend_from_slice(&value.to_le_bytes());
        }
        Some(out)
    };
    let mut out = scene_name("Block")?;
    out.extend_from_slice(&[0, 0, 0, 0, 1, 0, 0, 0]);
    out.extend(part("Part", [0.02, 0.03, 0.05])?);
    out.extend(part("Assembly", [0.0; 3])?);
    Some(out)
}

fn put_u16(bytes: &mut [u8], offset: usize, value: u16) {
    bytes[offset..offset + 2].copy_from_slice(&value.to_le_bytes());
}

fn put_u32(bytes: &mut [u8], offset: usize, value: u32) {
    bytes[offset..offset + 4].copy_from_slice(&value.to_le_bytes());
}

fn push_utf8(bytes: &mut Vec<u8>, value: &str) -> std::io::Result<()> {
    push_u32(
        bytes,
        u32::try_from(value.len()).map_err(|_| std::io::Error::other("UTF-8 length fits u32"))?,
    );
    bytes.extend_from_slice(value.as_bytes());
    Ok(())
}

fn push_utf16(bytes: &mut Vec<u8>, value: &str) -> std::io::Result<()> {
    let units = value.encode_utf16().collect::<Vec<_>>();
    push_u32(
        bytes,
        u32::try_from(units.len()).map_err(|_| std::io::Error::other("UTF-16 length fits u32"))?,
    );
    for unit in units {
        push_u16(bytes, unit);
    }
    Ok(())
}

fn push_version(bytes: &mut Vec<u8>, major: u8) {
    bytes.extend_from_slice(&[1, 2, major, 4, 5, 6, 7, 8]);
}

fn sector_mut(file: &mut [u8], sector_size: usize, id: usize) -> &mut [u8] {
    let start = sector_size * (id + 1);
    &mut file[start..start + sector_size]
}

struct DirectoryEntry<'a> {
    name: &'a str,
    object_type: u8,
    left: u32,
    right: u32,
    child: u32,
    start_sector: u32,
    size: u64,
}

fn directory_entry(
    directory: &mut [u8],
    index: usize,
    fields: DirectoryEntry<'_>,
) -> std::io::Result<()> {
    let DirectoryEntry {
        name,
        object_type,
        left,
        right,
        child,
        start_sector,
        size,
    } = fields;
    let offset = index * 128;
    let entry = &mut directory[offset..offset + 128];
    entry.fill(0);
    let mut name_offset = 0;
    for unit in name.encode_utf16() {
        entry[name_offset..name_offset + 2].copy_from_slice(&unit.to_le_bytes());
        name_offset += 2;
    }
    entry[name_offset..name_offset + 2].copy_from_slice(&0_u16.to_le_bytes());
    entry[64..66].copy_from_slice(
        &u16::try_from(name_offset + 2)
            .map_err(|_| std::io::Error::other("directory entry name length fits u16"))?
            .to_le_bytes(),
    );
    entry[66] = object_type;
    entry[67] = 1;
    entry[68..72].copy_from_slice(&left.to_le_bytes());
    entry[72..76].copy_from_slice(&right.to_le_bytes());
    entry[76..80].copy_from_slice(&child.to_le_bytes());
    entry[116..120].copy_from_slice(&start_sector.to_le_bytes());
    entry[120..128].copy_from_slice(&size.to_le_bytes());
    Ok(())
}

fn synthetic_jt_seed() -> Result<Vec<u8>, SeedError> {
    let lsg_id: [u8; 16] = [
        0x10, 0x20, 0x30, 0x40, 0x50, 0x60, 0x70, 0x80, 0x90, 0xa0, 0xb0, 0xc0, 0xd0, 0xe0, 0xf0,
        0x01,
    ];
    let mut lsg = Vec::new();
    // Minimal end-terminated LSG + empty property atoms + empty property table.
    lsg.extend_from_slice(&16_u32.to_le_bytes());
    lsg.extend_from_slice(&[0xff_u8; 16]);
    lsg.extend_from_slice(&16_u32.to_le_bytes());
    lsg.extend_from_slice(&[0xff_u8; 16]);
    lsg.extend_from_slice(&1_u16.to_le_bytes());
    lsg.extend_from_slice(&0_u32.to_le_bytes());

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    encoder.write_all(&lsg)?;
    let compressed = encoder.finish()?;

    let mut seg_payload = Vec::with_capacity(9 + compressed.len());
    seg_payload.extend_from_slice(&2_u32.to_le_bytes());
    seg_payload.extend_from_slice(
        &u32::try_from(compressed.len() + 1)
            .map_err(|_| std::io::Error::other("jt seed length exceeds u32"))?
            .to_le_bytes(),
    );
    seg_payload.push(2);
    seg_payload.extend_from_slice(&compressed);

    let seg_len = u32::try_from(24 + seg_payload.len())
        .map_err(|_| std::io::Error::other("jt segment length exceeds u32"))?;

    let mut out = Vec::new();
    out.extend_from_slice(format!("{:<80}", "Version 9.5 JT").as_bytes());
    out.push(0); // little-endian
    out.extend_from_slice(&0_u32.to_le_bytes()); // reserved
    out.extend_from_slice(&105_u32.to_le_bytes()); // toc_offset
    out.extend_from_slice(&lsg_id);
    // TOC (1 entry = 4 + 28 = 32 bytes; segment starts at 137)
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&lsg_id);
    out.extend_from_slice(&137_u32.to_le_bytes());
    out.extend_from_slice(&seg_len.to_le_bytes());
    out.extend_from_slice(&[0, 0, 0, 1]);
    // Segment 0
    out.extend_from_slice(&lsg_id);
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&seg_len.to_le_bytes());
    out.extend_from_slice(&seg_payload);
    Ok(out)
}

fn synthetic_plasticity_seed() -> Vec<u8> {
    let manifest = br#"{"asset":{"version":2},"units":{"length":"millimeter","angle":"degree"},"nodes":[],"items":[],"groups":[],"meshes":[],"materials":[],"bufferViews":[]}"#;
    let total = 18_u32 + 8 + u32::try_from(manifest.len()).expect("seed manifest fits u32");
    let mut out = Vec::with_capacity(usize::try_from(total).expect("seed total fits usize"));
    out.extend_from_slice(b"plasticity");
    out.extend_from_slice(&1_u32.to_le_bytes());
    out.extend_from_slice(&total.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(manifest.len())
            .expect("seed manifest fits u32")
            .to_le_bytes(),
    );
    out.extend_from_slice(b"JSON");
    out.extend_from_slice(manifest);
    out
}

#[cfg(test)]
mod tests {
    use super::pad_rse_bulk;

    #[test]
    fn rse_bulk_longer_than_metadata_body_is_refused() {
        let error =
            pad_rse_bulk([1; 13].to_vec(), 12).expect_err("13-byte bulk over a 12-byte body");
        assert_eq!(
            error.to_string(),
            "the RSe bulk record pads out to the 12-byte metadata body; this one states 13"
        );
    }

    #[test]
    fn rse_bulk_of_metadata_body_length_is_admitted_unpadded() {
        let bulk = vec![1, 2, 3, 4, 5, 6, 7, 8, 9, 10, 11, 12];
        assert_eq!(pad_rse_bulk(bulk.clone(), 12).expect("equal length"), bulk);
    }
}

fn synthetic_scdoc_seed() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    use zip::write::SimpleFileOptions;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        writer.start_file("docProps/app.xml", opts)?;
        writer.write_all(
            br#"<?xml version="1.0"?><Properties xmlns="http://www.spaceclaim.com/designDocument/appProperties"><Application>SpaceClaim</Application><LengthType>MM</LengthType><AppVersion>1.0.0.0</AppVersion></Properties>"#,
        )?;
        writer.start_file("SpaceClaim/document.xml", opts)?;
        writer.write_all(
            br#"<?xml version="1.0" encoding="utf-8"?><Document version="1.610" xmlns="urn:core"><Design Id="0:1" xmlns="urn:nom"><PartDef Id="0:2" /></Design></Document>"#,
        )?;
        writer.start_file("SpaceClaim/Geometry/part1bodies.sab", opts)?;
        writer.write_all(b"ACIS BinaryFileT\x0b\x00\x00\x00\x00\x00\x00\x01\x00")?;
        writer.finish()?;
    }
    Ok(cursor.into_inner())
}

fn synthetic_pln_seed() -> Vec<u8> {
    // Minimal valid ROF FDB v2 header (32 bytes) followed by a 64-byte root BL (0xFDE8) block.
    let mut file = vec![0_u8; 0x60];
    file[0x00..0x08].copy_from_slice(b"ROF FDB ");
    file[0x08..0x0A].copy_from_slice(&16_u16.to_le_bytes());
    file[0x0A..0x0C].copy_from_slice(&2_u16.to_le_bytes());
    file[0x0E] = 0x01;
    file[0x0F] = 0x01;
    file[0x20..0x22].copy_from_slice(b"BL");
    file[0x22..0x26].copy_from_slice(&4_u32.to_le_bytes());
    file[0x26..0x28].copy_from_slice(&0xFDE8_u16.to_le_bytes());
    file[0x28] = 0x01;
    file[0x29] = 0xB1;
    file[0x2A] = 0x80;
    file[0x3B..0x3F].copy_from_slice(&0x14_u32.to_le_bytes());
    file[0x3F..0x43].copy_from_slice(&0x8236_u32.to_le_bytes());
    file
}

fn synthetic_idf_seed() -> Vec<u8> {
    concat!(
        ".HEADER\n",
        "BOARD_FILE 3.0 \"FuzzECAD\" 2026/01/01.00:00:00 1\n",
        "\"SEED_BRD\" MM\n",
        ".END_HEADER\n",
        ".BOARD_OUTLINE\n",
        "MCAD\n",
        "1.6\n",
        "0 0.0 0.0 0.0\n",
        "0 20.0 0.0 0.0\n",
        "0 20.0 10.0 0.0\n",
        "0 0.0 10.0 0.0\n",
        "0 0.0 0.0 0.0\n",
        ".END_BOARD_OUTLINE\n",
        ".DRILLED_HOLES\n",
        "1.0 5.0 5.0 PTH BOARD VIA ECAD\n",
        ".END_DRILLED_HOLES\n",
        ".PLACEMENT\n",
        "\"R0603\" \"RES10K\" \"R1\"\n",
        "10.0 5.0 0.0 0.0 TOP PLACED\n",
        ".END_PLACEMENT\n",
    )
    .as_bytes()
    .to_vec()
}

fn synthetic_idx_seed() -> Vec<u8> {
    concat!(
        "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n",
        "<foundation:EDMDDataSet xmlns:foundation=\"http://www.prostep.org/EDMD/Foundation\" ",
        "xmlns:pdm=\"http://www.prostep.org/EDMD/PDM\" ",
        "xmlns:d2=\"http://www.prostep.org/EDMD/D2\" ",
        "xmlns:xsi=\"http://www.w3.org/2001/XMLSchema-instance\">\n",
        "  <foundation:Header>\n",
        "    <foundation:Version>4.5</foundation:Version>\n",
        "    <foundation:GlobalUnitLength>UNIT_MM</foundation:GlobalUnitLength>\n",
        "  </foundation:Header>\n",
        "  <foundation:Body>\n",
        "    <d2:CurveSet2d id=\"CS1\" xsi:type=\"d2:EDMDCurveSet2d\">\n",
        "      <d2:LowerBound>0.0</d2:LowerBound>\n",
        "      <d2:UpperBound>1.6</d2:UpperBound>\n",
        "      <d2:DetailedGeometricModelElement xsi:type=\"d2:EDMDPolyLine\" Closed=\"true\">\n",
        "        <d2:Point><d2:X>0</d2:X><d2:Y>0</d2:Y></d2:Point>\n",
        "        <d2:Point><d2:X>20</d2:X><d2:Y>0</d2:Y></d2:Point>\n",
        "        <d2:Point><d2:X>20</d2:X><d2:Y>10</d2:Y></d2:Point>\n",
        "        <d2:Point><d2:X>0</d2:X><d2:Y>10</d2:Y></d2:Point>\n",
        "      </d2:DetailedGeometricModelElement>\n",
        "    </d2:CurveSet2d>\n",
        "    <pdm:ShapeElement id=\"SE1\"><pdm:DefiningShape>CS1</pdm:DefiningShape></pdm:ShapeElement>\n",
        "    <pdm:Item id=\"BOARD\" ItemType=\"single\" geometryType=\"BOARD_OUTLINE\"><pdm:Shape>SE1</pdm:Shape></pdm:Item>\n",
        "  </foundation:Body>\n",
        "  <foundation:ProcessInstruction xsi:type=\"foundation:SendInformation\"/>\n",
        "</foundation:EDMDDataSet>\n",
    )
    .as_bytes()
    .to_vec()
}

fn synthetic_openscad_seed() -> Vec<u8> {
    b"$fn = 24;\nw = 10;\ndifference() {\n  cube([w, 8, 4], center = true);\n  translate([0, 0, -3]) cylinder(h = 6, r = 2);\n}\npolyhedron(points = [[0,0,0],[2,0,0],[0,2,0],[0,0,2]], faces = [[0,2,1],[0,1,3],[1,2,3],[2,0,3]]);\n".to_vec()
}

fn synthetic_qif_seed() -> Vec<u8> {
    br#"<?xml version="1.0" encoding="UTF-8"?>
<QIFDocument xmlns="http://qifstandards.org/xsd/qif3" versionQIF="3.0.0" idMax="6">
  <QPId>a1b2c3d4-e5f6-4789-80ab-cdef01234567</QPId>
  <Header><Application><Name>Seed</Name></Application></Header>
  <FileUnits><PrimaryUnits><LinearUnit><SIUnitName>meter</SIUnitName><UnitName>mm</UnitName><UnitConversion><Factor>0.001</Factor></UnitConversion></LinearUnit></PrimaryUnits></FileUnits>
  <Product>
    <PartSet n="1"><Part id="1"><Name>P1</Name><DefinitionInternal id="2"><BodyIds n="1"><Id>3</Id></BodyIds></DefinitionInternal></Part></PartSet>
    <TopologySet><FaceSet n="1"><FaceMesh id="4"><Surface><Id>5</Id></Surface><Triangles>0 1 2</Triangles></FaceMesh></FaceSet><BodySet n="1"><Body id="3"><FaceIds n="1"><Id>4</Id></FaceIds></Body></BodySet></TopologySet>
    <GeometrySet><SurfaceSet n="1"><SurfaceMesh id="5"><Vertices>0 0 0 1 0 0 0 1 0</Vertices></SurfaceMesh></SurfaceSet></GeometrySet>
  </Product>
</QIFDocument>
"#
    .to_vec()
}

fn synthetic_cocreate_seed() -> Vec<u8> {
    concat!(
        "SD-Package 3.0\n",
        "product: Creo Elements/Direct Modeling 20.5\n",
        "release: 20.5.0.0\n",
        "units: mm\n",
        "model_name: SeedPart\n",
        "BEGIN contents\n",
        "member body.sdpc type=part size=8\n",
        "END contents\n",
        "part P1 name=\"SeedPart\"\n",
        "BREP solid_01\n",
        "FEATURE blend_01\n",
    )
    .as_bytes()
    .to_vec()
}

fn synthetic_brlcad_seed() -> Vec<u8> {
    fn pack_v5_record(
        major: u8,
        minor: u8,
        name: &str,
        attrs: Option<&[u8]>,
        body: Option<&[u8]>,
    ) -> Vec<u8> {
        let mut name_bytes = name.as_bytes().to_vec();
        name_bytes.push(0);
        let mut interior = Vec::new();
        interior.push(u8::try_from(name_bytes.len()).expect("name len"));
        interior.extend_from_slice(&name_bytes);
        let aflags = if let Some(a) = attrs {
            interior.push(u8::try_from(a.len()).expect("attr len"));
            interior.extend_from_slice(a);
            0x20
        } else {
            0x00
        };
        let bflags = if let Some(b) = body {
            interior.push(u8::try_from(b.len()).expect("body len"));
            interior.extend_from_slice(b);
            0x20
        } else {
            0x00
        };
        let raw_len = 6 + 1 + interior.len() + 1;
        let total = raw_len.div_ceil(8) * 8;
        let chunks = u8::try_from(total / 8).expect("chunks");
        let mut rec = Vec::with_capacity(total);
        rec.extend_from_slice(&[0x76, 0x20, aflags, bflags, major, minor, chunks]);
        rec.extend_from_slice(&interior);
        while rec.len() + 1 < total {
            rec.push(0);
        }
        rec.push(0x35);
        rec
    }

    let mut out = Vec::new();
    // 8-byte BRL-CAD v5 Header Object.
    out.extend_from_slice(&[0x76, 0x01, 0x00, 0x00, 0x00, 0x00, 0x01, 0x35]);
    // _GLOBAL metadata record.
    let global_avs = b"title\0Seed\0units\01.0\0\0";
    out.extend_from_slice(&pack_v5_record(2, 0, "_GLOBAL", Some(global_avs), None));
    // Single-triangle f32 ID_BOT mesh.
    let mut bot = Vec::new();
    bot.extend_from_slice(&3_u32.to_be_bytes());
    bot.extend_from_slice(&1_u32.to_be_bytes());
    bot.push(2); // CCW
    bot.push(2); // Solid
    bot.extend_from_slice(&0x0004_u16.to_be_bytes()); // RT_BOT_USE_FLOATS
    for v in [0.0_f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
        bot.extend_from_slice(&v.to_be_bytes());
    }
    for idx in [0_u32, 1, 2] {
        bot.extend_from_slice(&idx.to_be_bytes());
    }
    out.extend_from_slice(&pack_v5_record(1, 30, "tri.bot", None, Some(&bot)));
    out
}

fn synthetic_c3d_seed() -> std::io::Result<Vec<u8>> {
    let tag = b"C3D-Seed-2024";
    let mut out = Vec::new();
    out.extend_from_slice(b"C3D\0");
    out.push(0x0A); // LE | zlib | double | extended header
    out.push(0x01); // binary mode
    out.extend_from_slice(&2024_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(
        &u16::try_from(tag.len())
            .expect("tag fits u16")
            .to_le_bytes(),
    );
    out.extend_from_slice(tag);

    let meta = b"MbModel\0Name=SeedModel\0Units=mm\0";
    out.extend_from_slice(b"C3DS");
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(&0_u16.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(meta.len())
            .expect("meta fits u32")
            .to_le_bytes(),
    );
    out.extend_from_slice(meta);

    let mut encoder = flate2::write::ZlibEncoder::new(Vec::new(), flate2::Compression::default());
    std::io::Write::write_all(
        &mut encoder,
        b"MbSolid\0MbFace\0MbSurface\0MbCurve3D\0MbAssembly\0MbInstance\0MbAttribute\0",
    )?;
    let compressed = encoder.finish()?;
    out.extend_from_slice(b"C3DS");
    out.extend_from_slice(&2_u16.to_le_bytes());
    out.extend_from_slice(&1_u16.to_le_bytes());
    out.extend_from_slice(
        &u32::try_from(compressed.len())
            .expect("compressed fits u32")
            .to_le_bytes(),
    );
    out.extend_from_slice(&compressed);
    Ok(out)
}

fn synthetic_topsolid_seed() -> Result<Vec<u8>, Box<dyn std::error::Error>> {
    use zip::write::SimpleFileOptions;
    let mut cursor = std::io::Cursor::new(Vec::new());
    {
        let mut writer = zip::ZipWriter::new(&mut cursor);
        let opts = SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Stored)
            .last_modified_time(zip::DateTime::default());
        writer.start_file("TopSolid/manifest.xml", opts)?;
        writer.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><TopSolidDocument Version="7.18" DocumentType="Part"><Header><Application>TopSolid 7.18</Application><Author>Seed</Author><Title>Bracket</Title></Header><FeatureTree/></TopSolidDocument>"#,
        )?;
        writer.start_file("TopSolid/PdmProperties.xml", opts)?;
        writer.write_all(
            br#"<?xml version="1.0" encoding="UTF-8"?><PdmProperties><Property Name="PartNumber" Value="TS-001"/></PdmProperties>"#,
        )?;
        writer.start_file("TopSolid/BrepData.x_t", opts)?;
        writer.write_all(
            b"**ABCDEFGHIJKLMNOPQRSTUVWXYZ**\n**PART1;MC=TopSolid;SCH=SCH_3401176_13006;\n**END_OF_HEADER**\nbody\n**END_OF_DATA**\n",
        )?;
        writer.finish()?;
    }
    Ok(cursor.into_inner())
}
