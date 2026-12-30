// SPDX-License-Identifier: Apache-2.0
//! Top-level `CSketchUpModel` sequential section reader.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use super::archive::{Archive, TagOutcome, WalkError};
use super::objects::{ParsedClassic, RawDimStyle, RawObject, RawSlot, RawTextStyle};
use super::ClassicHeader;

// resource-cap: MAX_OPTIONS_PROVIDERS = 4
const MAX_OPTIONS_PROVIDERS: u32 = 100;

/// Walks a classic `SketchUp` stream from `header.version_map_offset` through
/// EOF, keeping every decoded section and slot if the stream halts early.
pub(super) fn parse_classic(
    ctx: &DecodeContext<'_>,
    root: View<'_>,
    header: &ClassicHeader,
    version_text: &str,
) -> Result<ParsedClassic, CodecError> {
    let major = version_text
        .split('.')
        .next()
        .and_then(|s| s.parse::<u32>().ok())
        .unwrap_or(0);
    let mut parsed = ParsedClassic {
        version: version_text.to_owned(),
        guid: header.model_guid,
        saved_path: header.saved_path.clone(),
        timestamp: header.saved_timestamp,
        ..ParsedClassic::default()
    };
    let Some(stream) = root.child(header.version_map_offset, root.end()) else {
        parsed.stop_reason = Some(format!(
            "CSketchUpModel@{}: version map offset escapes input",
            header.version_map_offset
        ));
        return Ok(parsed);
    };
    let mut ar = Archive::new(ctx, stream, major);
    match walk_sections(&mut ar, &mut parsed) {
        Ok(()) => {
            if ar.view.remaining() != 0 {
                parsed.stop_reason = Some(format!(
                    "CSketchUpModel@{}: {} unexpected trailing bytes after end of model stream",
                    ar.view.position(),
                    ar.view.remaining()
                ));
            }
        }
        Err(WalkError::Fatal(error)) => return Err(error),
        Err(WalkError::Stop {
            offset,
            context,
            reason,
        }) => {
            parsed.stop_reason = Some(format!("{context}@{offset}: {reason}"));
        }
    }
    parsed.slots = ar.slots;
    parsed.root_layer_folder_slots = ar.root_layer_folder_slots;
    parsed.skipped = ar.skipped;
    Ok(parsed)
}

fn walk_sections(ar: &mut Archive<'_, '_>, out: &mut ParsedClassic) -> Result<(), WalkError> {
    // 1. CVersionMap (class slot 1, object slot 2)
    "CVersionMap".clone_into(&mut ar.context_label);
    match ar.read_tag()? {
        TagOutcome::NewObject { name, .. } if name == "CVersionMap" => {
            // discarded-value: CVersionMap reserves object slot 2 in the MFC store map; no caller reads it back
            let _ = ar.alloc_slot(RawSlot::Obj {
                name,
                pid: 0,
                data: Box::new(RawObject::VersionMap),
            })?;
        }
        _ => return ar.fail("expected CVersionMap class declaration"),
    }
    loop {
        ar.charge_entities(1, "classic version map entry")?;
        let cname = ar.cstring()?;
        let cver = ar.u32()?;
        if cname == super::VERSION_MAP_TERMINATOR {
            break;
        }
        ar.version_map.insert(cname, cver);
    }

    // 2. Model header + preview CDib
    "CSketchUpModel.header".clone_into(&mut ar.context_label);
    let w1 = ar.u32()?;
    out.header_flag = Some(w1);
    ar.skip(4)?; // codepage
    if ar.major >= 6 {
        ar.skip(4)?; // format_word
    }
    if ar.has_pid() {
        ar.skip(8)?; // next_persistent_id
    }
    out.preview_slot = ar.read_object(Some("CDib"))?;
    ar.skip(4)?; // post-thumbnail word
    let pad_len = if ar.major >= 17 {
        7
    } else if ar.major >= 4 {
        6
    } else {
        3
    };
    ar.skip(pad_len)?;
    if ar.major >= 7 {
        ar.skip(4)?; // no_scale_mask
    }
    out.description = ar.cstring()?;

    // 3. SUOptionsManager + model attributes (v7+)
    if ar.major >= 7 {
        read_options_manager(ar, out)?;
        "CSketchUpModel.attrs".clone_into(&mut ar.context_label);
        out.model_attrs_slot = ar.read_object(Some("CAttributeContainer"))?;
        ar.read_object(None)?; // duplicate preview CDib ref
    }

    // 4. Start camera
    "CSketchUpModel.camera".clone_into(&mut ar.context_label);
    if ar.major < 4 {
        out.inline_camera = Some(ar.read_inline_v3_camera()?);
    } else {
        out.camera_slot = ar.read_object(Some("CCamera"))?;
    }

    // 5. CRenderingOptions + post_ro
    "CRenderingOptions".clone_into(&mut ar.context_label);
    out.rendering_options = Some(ar.read_rendering_options_body()?);
    ar.skip(if ar.major >= 6 { 8 } else { 4 })?;

    // 6. CComponent base (root CDrawingElement incl. layer ref)
    "CComponent".clone_into(&mut ar.context_label);
    ar.skip_inline_preamble()?;
    ar.skip_inline_draw_base()?;

    // 7. CMaterialManager
    "CMaterialManager".clone_into(&mut ar.context_label);
    ar.skip_inline_preamble()?;
    let mat_count = ar.u32()?;
    let mat_len = ar.check_count(mat_count, 2, "CMaterialManager")?;
    for _ in 0..mat_len {
        if let Some(id) = ar.read_object(Some("CMaterial"))? {
            out.material_slots.push(id);
        }
    }
    // discarded-value: active material is transient editor UI state; advance past the slot reference
    let _ = ar.read_object(Some("CMaterial"))?;

    // 8. CLayerManager
    "CLayerManager".clone_into(&mut ar.context_label);
    ar.skip_inline_preamble()?;
    let layer_count = ar.u32()?;
    let layer_len = ar.check_count(layer_count, 2, "CLayerManager")?;
    for _ in 0..layer_len {
        if let Some(id) = ar.read_object(Some("CLayer"))? {
            out.layer_slots.push(id);
        }
    }
    out.active_layer_slot = ar.read_object(Some("CLayer"))?;

    // 9. CDefinitionList
    "CDefinitionList".clone_into(&mut ar.context_label);
    if ar.schema_of("CLayerManager") >= 7 {
        ar.read_root_layer_group()?;
    }
    let def_count = ar.u32()?;
    let def_len = ar.check_count(def_count, 2, "CDefinitionList")?;
    for _ in 0..def_len {
        if let Some(id) = ar.read_object(Some("CComponentDefinition"))? {
            out.definition_slots.push(id);
        }
    }

    // 10. RootEntities
    "RootEntities".clone_into(&mut ar.context_label);
    let root_count = ar.u32()?;
    let root_len = ar.check_count(root_count, 2, "RootEntities")?;
    for _ in 0..root_len {
        ar.charge_entities(1, "classic root entity")?;
        if let Some(id) = ar.read_object(None)? {
            out.root_entity_slots.push(id);
        }
    }

    // 11. Root relationships + root active section plane ref
    "RootRelationships".clone_into(&mut ar.context_label);
    let rel_count = ar.u32()?;
    let rel_len = ar.check_count(rel_count, 2, "RootRelationships")?;
    for _ in 0..rel_len {
        ar.read_object(Some("CRelationship"))?;
    }
    out.root_active_section_slot = ar.read_entity_ref_non_inline()?;

    // 12. CShadowInfo
    "CShadowInfo".clone_into(&mut ar.context_label);
    out.shadow_info = Some(ar.read_shadow_info_body()?);

    // 13. CPageList
    "CPageList".clone_into(&mut ar.context_label);
    ar.skip_inline_preamble()?;
    let page_count = ar.u32()?;
    let page_len = ar.check_count(page_count, 2, "CPageList")?;
    for _ in 0..page_len {
        if let Some(id) = ar.read_object(Some("CViewPage"))? {
            out.page_slots.push(id);
        }
    }
    // discarded-value: selected page reference is transient editor UI state; advance past it
    let _ = ar.read_object(Some("CViewPage"))?;

    // 14. CSketchCS (axes)
    "CSketchCS".clone_into(&mut ar.context_label);
    if ar.has_entity_preamble() {
        ar.skip_inline_preamble()?;
        if ar.major < 17 {
            ar.skip(1)?;
        }
        ar.skip_inline_preamble()?;
    } else {
        ar.skip(3)?;
    }
    ar.skip(7)?;
    let origin = ar.vec3()?;
    let x = ar.vec3()?;
    let y = ar.vec3()?;
    let z = ar.vec3()?;
    out.axes = Some([origin, x, y, z]);

    // 15. post_axes zero block
    "post_axes".clone_into(&mut ar.context_label);
    let post_axes_len = if ar.major >= 7 {
        68
    } else if ar.major >= 5 {
        64
    } else if ar.major >= 4 {
        63
    } else {
        61
    };
    let post_axes = ar.take(post_axes_len)?;
    if post_axes.iter().any(|b| *b != 0) {
        return ar.fail("non-zero post-axes reserved block");
    }

    // 16. Pre-v7 SUOptionsManager placement
    if ar.major < 7 {
        read_options_manager(ar, out)?;
        ar.skip(4)?;
    }

    // 17. CDimensionStyle
    "CDimensionStyle".clone_into(&mut ar.context_label);
    ar.skip_inline_preamble()?;
    let dim_font = ar.read_object(Some("CSkFont"))?;
    ar.skip(58)?;
    out.dim_style = Some(RawDimStyle {
        font_slot: dim_font,
    });

    // 18. CTextStyle
    "CTextStyle".clone_into(&mut ar.context_label);
    ar.skip_inline_preamble()?;
    let txt_font = ar.read_object(Some("CSkFont"))?;
    ar.skip(if ar.major >= 6 { 22 } else { 18 })?;
    if ar.major >= 6 {
        ar.read_object(Some("CSkFont"))?;
    }
    out.text_style = Some(RawTextStyle {
        font_slot: txt_font,
    });

    // 19. CFontManager (+ CLineStyleManager in v19+)
    "CFontManager".clone_into(&mut ar.context_label);
    ar.skip_inline_preamble()?;
    let font_count = ar.u32()?;
    let font_len = ar.check_count(font_count, 2, "CFontManager")?;
    for _ in 0..font_len {
        if let Some(id) = ar.read_object(Some("CSkFont"))? {
            out.font_slots.push(id);
        }
    }
    if ar.major >= 19 {
        "CLineStyleManager".clone_into(&mut ar.context_label);
        ar.skip_inline_preamble()?;
        let ls_count = ar.u32()?;
        let ls_len = ar.check_count(ls_count, 2, "CLineStyleManager")?;
        for _ in 0..ls_len {
            if let Some(id) = ar.read_object(Some("CCustomLineStyle"))? {
                out.line_style_slots.push(id);
            }
        }
        ar.skip(2)?;
    } else if ar.major >= 6 {
        ar.skip(2)?;
    }

    // 20. CSkpStyleManager (v6+)
    if ar.major >= 6 {
        "CSkpStyleManager".clone_into(&mut ar.context_label);
        ar.skip_inline_preamble()?;
        let style_count = ar.u32()?;
        let style_len = ar.check_count(style_count, 2, "CSkpStyleManager")?;
        for _ in 0..style_len {
            if let Some(id) = ar.read_object(Some("CSkpStyle"))? {
                out.style_slots.push(id);
            }
        }
        out.active_style_slot = ar.read_object(Some("CSkpStyle"))?;
        out.working_style_slot = ar.read_object(Some("CSkpStyle"))?;
        ar.skip(1)?; // style_changed flag
    }

    // 21. CWatermarkManager (v7+; v6 has 6 trailing bytes)
    if ar.major >= 7 {
        "CWatermarkManager".clone_into(&mut ar.context_label);
        ar.skip_inline_preamble()?;
        let wm_count = ar.u32()?;
        let wm_len = ar.check_count(wm_count, 2, "CWatermarkManager")?;
        for _ in 0..wm_len {
            ar.read_object(Some("CWatermark"))?;
        }
        ar.skip(5)?; // selected: u32 + display: u8
    } else if ar.major == 6 {
        ar.skip(6)?;
    }

    // 22. Classification schemas (v14+; optional trailing u32 in v18+)
    if ar.major >= 14 {
        "Schemas".clone_into(&mut ar.context_label);
        let schema_count = ar.u32()?;
        let schema_len = ar.check_count(schema_count, 2, "Schemas")?;
        for _ in 0..schema_len {
            if let Some(id) = ar.read_object(Some("CSchemaZipFile"))? {
                out.schema_slots.push(id);
            }
        }
        if ar.major >= 18 && ar.view.remaining() >= 4 {
            ar.skip(4)?; // trailing file word
        }
    }

    Ok(())
}

fn read_options_manager(
    ar: &mut Archive<'_, '_>,
    out: &mut ParsedClassic,
) -> Result<(), WalkError> {
    "SUOptionsManager".clone_into(&mut ar.context_label);
    ar.skip(4)?; // options version
    let opt_count = ar.u32()?;
    if opt_count > MAX_OPTIONS_PROVIDERS {
        return ar.fail(format!(
            "SUOptionsManager provider count {opt_count} exceeds limit {MAX_OPTIONS_PROVIDERS}"
        ));
    }
    let opt_len = ar.check_count(opt_count, 4, "SUOptionsManager")?;
    for _ in 0..opt_len {
        let name = ar.cstring()?;
        let mut entries = Vec::new();
        loop {
            ar.charge_entities(1, "classic options entry")?;
            let key = ar.cstring()?;
            if key.is_empty() {
                break;
            }
            let ty = ar.u8()?;
            let val = ar.read_typed_value(ty)?;
            ar.charge_bytes(
                size_of::<(String, super::objects::RawAttrValue)>(),
                "classic options pair",
            )?;
            entries.push((key, val));
        }
        ar.charge_bytes(
            size_of::<(String, Vec<(String, super::objects::RawAttrValue)>)>(),
            "classic options provider",
        )?;
        out.options.push((name, entries));
    }
    Ok(())
}
