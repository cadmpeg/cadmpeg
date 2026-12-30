// SPDX-License-Identifier: Apache-2.0
//! VFF attribute dictionaries, classifications, and options providers.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use std::collections::BTreeMap;

use cadmpeg_core::decode::{u64_from_index, DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::model::{
    AttrDict, AttrEntry, AttrValue, ClassificationSchema, DiagnosticKind, OptionsProvider, Span,
    UvMapping,
};

use super::super::tags::{
    TAG_ATTR_DICT, TAG_ATTR_ENTRIES, TAG_ATTR_KEY, TAG_ATTR_LIST, TAG_ATTR_NAME, TAG_ATTR_SET,
    TAG_ATTR_VALUE, TAG_ATTR_VAL_ARRAY, TAG_ATTR_VAL_BOOL, TAG_ATTR_VAL_DOUBLE, TAG_ATTR_VAL_INT,
    TAG_ATTR_VAL_LENGTH, TAG_ATTR_VAL_POINT3D, TAG_ATTR_VAL_STRING, TAG_ATTR_VAL_TIME,
    TAG_ATTR_VAL_VECTOR3D, TAG_CLASSIF_DIR, TAG_CLASSIF_MEMBER, TAG_CLASSIF_NAME,
    TAG_CLASSIF_SCHEMA, TAG_FACE_UV, TAG_OPTIONS_KEY, TAG_OPTIONS_MGR, TAG_OPTIONS_PROVIDER,
    TAG_OPTIONS_PROVIDERS, TAG_OPTIONS_PROV_ENTRIES, TAG_OPTIONS_PROV_NAME,
};
use super::super::tlv::{read_f64_array, read_i32_exact, read_u32_exact, read_utf8_charged};
use super::super::MAX_ATTR_ARRAY_DEPTH;
use super::{add_depth, ParsedAttrDict, VffBuilder};

impl VffBuilder {
    pub(super) fn parse_attr_list(
        &mut self,
        ctx: &DecodeContext<'_>,
        payload: View<'_>,
        depth: usize,
        uv_out: Option<&mut [Option<UvMapping>; 2]>,
    ) -> Result<Span, CodecError> {
        let mut dicts = Vec::new();
        self.collect_attr_dicts(ctx, payload, depth, &mut dicts, uv_out)?;
        Ok(self.model.push_attr_dicts(dicts))
    }

    pub(super) fn collect_attr_dicts(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        out: &mut Vec<ParsedAttrDict>,
        mut uv_out: Option<&mut [Option<UvMapping>; 2]>,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "nested attr list") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp nested attr list")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "attr list") {
            if tag == TAG_ATTR_LIST {
                self.collect_attr_dicts(
                    ctx,
                    val,
                    add_depth(depth, 1)?,
                    out,
                    uv_out.as_deref_mut(),
                )?;
                continue;
            }
            if tag != TAG_ATTR_SET {
                continue;
            }
            while let Some((st, sval)) = self.next_tlv(&mut val, "attr set") {
                if st == TAG_ATTR_DICT {
                    if let Some(dict) = self.parse_attr_dict(ctx, sval, add_depth(depth, 2)?)? {
                        out.push(dict);
                    }
                } else if st == TAG_FACE_UV {
                    if let Some(target) = uv_out.as_deref_mut() {
                        self.parse_face_uv_record(ctx, sval, add_depth(depth, 2)?, target)?;
                    }
                }
            }
        }
        Ok(())
    }

    pub(super) fn parse_classifications_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "classifications") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp classifications")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "classifications") {
            if tag != TAG_CLASSIF_SCHEMA {
                continue;
            }
            let mut name = String::new();
            let mut dir_path = None;
            let mut member_path = None;
            while let Some((ft, fval)) = self.next_tlv(&mut val, "classification schema") {
                let bytes = fval.window();
                match ft {
                    TAG_CLASSIF_NAME => {
                        if let Some(s) = read_utf8_charged(
                            ctx,
                            bytes,
                            &mut self.model,
                            "skp classification schema name",
                        ) {
                            name = s;
                        }
                    }
                    TAG_CLASSIF_DIR => {
                        dir_path = read_utf8_charged(
                            ctx,
                            bytes,
                            &mut self.model,
                            "skp classification schema dir path",
                        )
                        .filter(|s| !s.is_empty());
                    }
                    TAG_CLASSIF_MEMBER => {
                        member_path = read_utf8_charged(
                            ctx,
                            bytes,
                            &mut self.model,
                            "skp classification schema member path",
                        )
                        .filter(|s| !s.is_empty());
                    }
                    _ => {}
                }
            }
            if !name.is_empty()
                && ctx
                    .admit_optional(
                        u64_from_index(size_of::<ClassificationSchema>()),
                        1,
                        "skp classification schema",
                    )
                    .is_ok()
            {
                self.model
                    .classification_schemas
                    .push(ClassificationSchema {
                        name,
                        dir_path,
                        member_path,
                    });
            }
        }
        Ok(())
    }

    fn parse_attr_dict(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<Option<ParsedAttrDict>, CodecError> {
        if !self.enter_tlv_depth(depth, "attr dict") {
            return Ok(None);
        }
        let _d = ctx.enter_nested("skp attr dict")?;
        let mut name: Option<String> = None;
        let mut entries = Vec::new();
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "attr dict") {
            match tag {
                TAG_ATTR_NAME => {
                    name =
                        read_utf8_charged(ctx, val.window(), &mut self.model, "skp attr dict name");
                }
                TAG_ATTR_ENTRIES => {
                    let mut pending_key: Option<String> = None;
                    while let Some((et, eval)) = self.next_tlv(&mut val, "attr entries") {
                        match et {
                            TAG_ATTR_KEY => {
                                pending_key = read_utf8_charged(
                                    ctx,
                                    eval.window(),
                                    &mut self.model,
                                    "skp attr key",
                                );
                            }
                            TAG_ATTR_VALUE => {
                                if let Some(key) = pending_key.take() {
                                    let v =
                                        self.parse_attr_value(ctx, eval, add_depth(depth, 2)?, 0)?;
                                    if ctx
                                        .admit_optional(
                                            u64_from_index(size_of::<AttrEntry>()),
                                            1,
                                            "skp attr entry",
                                        )
                                        .is_err()
                                    {
                                        self.model.push_diagnostic(
                                            DiagnosticKind::ResourceSkipped,
                                            "attribute entry exceeds decode budget",
                                            None,
                                        );
                                        break;
                                    }
                                    entries.push((key, v));
                                }
                            }
                            _ => {}
                        }
                    }
                }
                _ => {}
            }
        }
        let Some(n) = name else {
            return Ok(None);
        };
        if ctx
            .admit_optional(u64_from_index(size_of::<AttrDict>()), 1, "skp attr dict")
            .is_err()
        {
            self.model.push_diagnostic(
                DiagnosticKind::ResourceSkipped,
                "attribute dictionary exceeds decode budget",
                None,
            );
            return Ok(None);
        }
        Ok(Some((n, entries)))
    }

    fn parse_attr_value(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
        arr_depth: usize,
    ) -> Result<AttrValue, CodecError> {
        if payload.is_empty() {
            return Ok(AttrValue::Nil);
        }
        if arr_depth > MAX_ATTR_ARRAY_DEPTH {
            self.model.push_diagnostic(
                DiagnosticKind::NestingExceeded,
                "attribute array nesting limit exceeded",
                None,
            );
            return Ok(AttrValue::Nil);
        }
        if !self.enter_tlv_depth(depth, "attr value") {
            return Ok(AttrValue::Nil);
        }
        let _d = ctx.enter_nested("skp attr value")?;
        let Some((tag, mut val)) = self.next_tlv(&mut payload, "attr value") else {
            return Ok(AttrValue::Nil);
        };
        let bytes = val.window();
        Ok(match tag {
            TAG_ATTR_VAL_INT => read_i32_exact(bytes).map_or(AttrValue::Nil, AttrValue::Int32),
            TAG_ATTR_VAL_DOUBLE => {
                read_f64_array::<1>(bytes).map_or(AttrValue::Nil, |v| AttrValue::Float64(v[0]))
            }
            TAG_ATTR_VAL_LENGTH => {
                read_f64_array::<1>(bytes).map_or(AttrValue::Nil, |v| AttrValue::Length(v[0]))
            }
            TAG_ATTR_VAL_BOOL => bytes
                .first()
                .map_or(AttrValue::Nil, |&b| AttrValue::Bool(b != 0)),
            TAG_ATTR_VAL_TIME => read_u32_exact(bytes).map_or(AttrValue::Nil, AttrValue::Time),
            TAG_ATTR_VAL_STRING => {
                read_utf8_charged(ctx, bytes, &mut self.model, "skp attr string")
                    .map_or(AttrValue::Nil, AttrValue::String)
            }
            TAG_ATTR_VAL_POINT3D => {
                read_f64_array::<3>(bytes).map_or(AttrValue::Nil, AttrValue::Point3d)
            }
            TAG_ATTR_VAL_VECTOR3D => {
                read_f64_array::<3>(bytes).map_or(AttrValue::Nil, AttrValue::Vector3d)
            }
            TAG_ATTR_VAL_ARRAY => {
                let mut items = Vec::new();
                while let Some((it, ival)) = self.next_tlv(&mut val, "attr array") {
                    if it == TAG_ATTR_VALUE {
                        let item = self.parse_attr_value(
                            ctx,
                            ival,
                            add_depth(depth, 1)?,
                            add_depth(arr_depth, 1)?,
                        )?;
                        if ctx
                            .admit_optional(
                                u64_from_index(size_of::<AttrValue>()),
                                1,
                                "skp attr array item",
                            )
                            .is_err()
                        {
                            self.model.push_diagnostic(
                                DiagnosticKind::ResourceSkipped,
                                "attribute array item exceeds decode budget",
                                None,
                            );
                            break;
                        }
                        items.push(item);
                    }
                }
                AttrValue::Array(self.model.push_attr_array(items))
            }
            _ => AttrValue::Nil,
        })
    }

    pub(super) fn parse_options_section(
        &mut self,
        ctx: &DecodeContext<'_>,
        mut payload: View<'_>,
        depth: usize,
    ) -> Result<(), CodecError> {
        if !self.enter_tlv_depth(depth, "options") {
            return Ok(());
        }
        let _d = ctx.enter_nested("skp options")?;
        while let Some((tag, mut val)) = self.next_tlv(&mut payload, "options") {
            if tag != TAG_OPTIONS_MGR {
                continue;
            }
            while let Some((pt, mut provs)) = self.next_tlv(&mut val, "options mgr") {
                if pt != TAG_OPTIONS_PROVIDERS {
                    continue;
                }
                while let Some((ot, mut prov)) = self.next_tlv(&mut provs, "options providers") {
                    if ot != TAG_OPTIONS_PROVIDER {
                        continue;
                    }
                    let mut name = String::new();
                    let mut entries = BTreeMap::new();
                    while let Some((ft, mut fval)) = self.next_tlv(&mut prov, "options provider") {
                        match ft {
                            TAG_OPTIONS_PROV_NAME => {
                                if let Some(s) = read_utf8_charged(
                                    ctx,
                                    fval.window(),
                                    &mut self.model,
                                    "skp options provider name",
                                ) {
                                    name = s;
                                }
                            }
                            TAG_OPTIONS_PROV_ENTRIES => {
                                let mut pending_key: Option<String> = None;
                                while let Some((et, eval)) =
                                    self.next_tlv(&mut fval, "options entries")
                                {
                                    match et {
                                        TAG_OPTIONS_KEY => {
                                            pending_key = read_utf8_charged(
                                                ctx,
                                                eval.window(),
                                                &mut self.model,
                                                "skp options key",
                                            );
                                        }
                                        TAG_ATTR_VALUE => {
                                            if let Some(key) = pending_key.take() {
                                                let v = self.parse_attr_value(
                                                    ctx,
                                                    eval,
                                                    add_depth(depth, 4)?,
                                                    0,
                                                )?;
                                                if ctx
                                                    .admit_optional(
                                                        u64_from_index(size_of::<(
                                                            String,
                                                            AttrValue,
                                                        )>(
                                                        )),
                                                        1,
                                                        "skp options entry",
                                                    )
                                                    .is_err()
                                                {
                                                    self.model.push_diagnostic(
                                                        DiagnosticKind::ResourceSkipped,
                                                        "options entry exceeds decode budget",
                                                        None,
                                                    );
                                                    break;
                                                }
                                                entries.insert(key, v);
                                            }
                                        }
                                        _ => {}
                                    }
                                }
                            }
                            _ => {}
                        }
                    }
                    if !name.is_empty() {
                        if ctx
                            .admit_optional(
                                u64_from_index(size_of::<OptionsProvider>()),
                                1,
                                "skp options provider",
                            )
                            .is_err()
                        {
                            self.model.push_diagnostic(
                                DiagnosticKind::ResourceSkipped,
                                "options provider exceeds decode budget",
                                None,
                            );
                            continue;
                        }
                        self.model.options.push(OptionsProvider { name, entries });
                    }
                }
            }
        }
        Ok(())
    }
}
