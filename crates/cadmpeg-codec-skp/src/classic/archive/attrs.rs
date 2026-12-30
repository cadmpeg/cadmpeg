// SPDX-License-Identifier: Apache-2.0
//! Attribute container, named dictionary, and face UV record readers for classic `CArchive`.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use crate::classic::objects::{RawAttrValue, RawObject};

use super::{Archive, ObjFrame, PreambleNext, SlotTarget, WalkError, MAX_ATTR_ARRAY_DEPTH};

impl Archive<'_, '_> {
    pub(in crate::classic) fn read_typed_value(
        &mut self,
        value_type: u8,
    ) -> Result<RawAttrValue, WalkError> {
        if value_type != 11 {
            return self.read_typed_scalar(value_type);
        }
        let root_count = self.u32()?;
        let root_len = self.check_count(root_count, 1, "attribute array")?;
        self.charge_bytes(
            size_of::<(Vec<RawAttrValue>, usize)>(),
            "classic attribute array stack",
        )?;
        let mut stack: Vec<(Vec<RawAttrValue>, usize)> = vec![(Vec::new(), root_len)];
        while let Some((_, rem)) = stack.last_mut() {
            if *rem == 0 {
                let Some((finished, _)) = stack.pop() else {
                    break;
                };
                let value = RawAttrValue::Array(finished);
                if let Some((parent, _)) = stack.last_mut() {
                    parent.push(value);
                } else {
                    return Ok(value);
                }
                continue;
            }
            let Some(next_rem) = rem.checked_sub(1) else {
                break;
            };
            *rem = next_rem;
            self.charge_entities(1, "classic attribute array item")?;
            self.charge_bytes(size_of::<RawAttrValue>(), "classic attribute array item")?;
            let elem_type = self.u8()?;
            if elem_type == 11 {
                if stack.len() >= self.max_depth.min(MAX_ATTR_ARRAY_DEPTH) {
                    return self.fail("attribute array nesting limit exceeded");
                }
                let sub_count = self.u32()?;
                let sub_len = self.check_count(sub_count, 1, "nested attribute array")?;
                self.charge_bytes(
                    size_of::<(Vec<RawAttrValue>, usize)>(),
                    "classic attribute array stack",
                )?;
                stack.push((Vec::new(), sub_len));
            } else {
                let scalar = self.read_typed_scalar(elem_type)?;
                if let Some((curr, _)) = stack.last_mut() {
                    curr.push(scalar);
                }
            }
        }
        Ok(RawAttrValue::Array(Vec::new()))
    }

    fn read_typed_scalar(&mut self, value_type: u8) -> Result<RawAttrValue, WalkError> {
        match value_type {
            0 => Ok(RawAttrValue::Nil),
            2 => {
                self.add_skipped(|s| &mut s.rare_attr_values, 1)?;
                Ok(RawAttrValue::Int32(i32::from(self.u8()?)))
            }
            3 => {
                self.add_skipped(|s| &mut s.rare_attr_values, 1)?;
                Ok(RawAttrValue::Int32(i32::from(self.i16()?)))
            }
            4 => Ok(RawAttrValue::Int32(self.i32()?)),
            5 => {
                self.add_skipped(|s| &mut s.rare_attr_values, 1)?;
                Ok(RawAttrValue::Float64(f64::from(self.f32()?)))
            }
            6 => Ok(RawAttrValue::Float64(self.f64()?)),
            7 => Ok(RawAttrValue::Bool(self.u8()? != 0)),
            8 => {
                self.add_skipped(|s| &mut s.rare_attr_values, 1)?;
                let rgba = self.array::<4>()?;
                // endian-exception: reconstructed-scalar
                Ok(RawAttrValue::Int32(i32::from_le_bytes(rgba)))
            }
            9 => Ok(RawAttrValue::Time(self.u32()?)),
            10 => Ok(RawAttrValue::String(self.cstring()?)),
            12 => Ok(RawAttrValue::Length(self.f64()?)),
            17 => Ok(RawAttrValue::Point3d(self.vec3()?)),
            18 => Ok(RawAttrValue::Vector3d(self.vec3()?)),
            other => self.fail(format!("unknown CAttributeNamed value type {other}")),
        }
    }

    pub(super) fn step_attr_frame(&mut self, frame: &ObjFrame) -> Result<(), WalkError> {
        match *frame {
            ObjFrame::AttrContainerChildren { slot } => {
                if self.peek_u16()? == 0 {
                    self.skip(2)?;
                    return Ok(());
                }
                self.charge_entities(1, "classic attribute container child")?;
                self.push_frame(ObjFrame::AttrContainerChildren { slot })?;
                self.push_frame(ObjFrame::WaitObject {
                    expect: None,
                    target: SlotTarget::AttrContainerChild(slot),
                })?;
                Ok(())
            }
            _ => Ok(()),
        }
    }

    pub(super) fn after_preamble_attr(
        &mut self,
        slot: u32,
        next: PreambleNext,
    ) -> Result<(), WalkError> {
        match next {
            PreambleNext::AttrContainer => {
                self.push_frame(ObjFrame::AttrContainerChildren { slot })
            }
            PreambleNext::AttrNamed => {
                self.skip(4)?; // dict header word
                let dname = self.cstring()?;
                let mut entries = Vec::new();
                loop {
                    self.charge_entities(1, "classic attribute entry")?;
                    let key = self.cstring()?;
                    if key.is_empty() {
                        break;
                    }
                    let ty = self.u8()?;
                    let val = self.read_typed_value(ty)?;
                    self.charge_bytes(
                        size_of::<(String, RawAttrValue)>(),
                        "classic attribute entry pair",
                    )?;
                    entries.push((key, val));
                }
                if self.schema_of("CAttributeNamed") >= 1 || self.major >= 7 {
                    self.skip(4)?;
                }
                if let Some(RawObject::AttrNamed {
                    name, entries: dst, ..
                }) = self.obj_mut(slot)
                {
                    *name = dname;
                    *dst = entries;
                }
                Ok(())
            }
            PreambleNext::FaceTextureCoords => {
                self.skip(4)?; // unknown word
                let a = self.f64s::<24>()?;
                let mut pts = [Vec::new(), Vec::new()];
                for bucket in &mut pts {
                    let count = self.u32()?;
                    let len = self.check_count(count, 32, "CFaceTextureCoords points")?;
                    self.charge_array_bytes(
                        len,
                        size_of::<[f64; 4]>(),
                        "classic face texture pins",
                    )?;
                    bucket.try_reserve_exact(len).map_err(|_| WalkError::Stop {
                        offset: self.view.position(),
                        context: self.context_label.clone(),
                        reason: "CFaceTextureCoords pin allocation failed".to_owned(),
                    })?;
                    for _ in 0..len {
                        bucket.push(self.f64s::<4>()?);
                    }
                }
                let ff = self.u32()?;
                let bf = self.u32()?;
                if let Some(RawObject::FaceTextureCoords {
                    front_matrix,
                    front_plane_vec,
                    back_matrix,
                    back_plane_vec,
                    front_points,
                    back_points,
                    front_flags,
                    back_flags,
                    ..
                }) = self.obj_mut(slot)
                {
                    *front_matrix = [a[0], a[1], a[2], a[3], a[4], a[5], a[6], a[7], a[8]];
                    *front_plane_vec = [a[9], a[10], a[11]];
                    *back_matrix = [
                        a[12], a[13], a[14], a[15], a[16], a[17], a[18], a[19], a[20],
                    ];
                    *back_plane_vec = [a[21], a[22], a[23]];
                    *front_points = std::mem::take(&mut pts[0]);
                    *back_points = std::mem::take(&mut pts[1]);
                    *front_flags = ff;
                    *back_flags = bf;
                }
                Ok(())
            }
            _ => Ok(()),
        }
    }
}
