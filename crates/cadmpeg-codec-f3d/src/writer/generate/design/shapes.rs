// SPDX-License-Identifier: Apache-2.0
//! The Design records that a document with retained native records and a
//! document with a neutral design both write (f3d.md §3.1): sketch points and
//! their companions, sketch curves, sketch relations and parameters.

#![cfg_attr(not(test), deny(clippy::arithmetic_side_effects))]

use cadmpeg_core::CodecError;
use cadmpeg_f3d_native::bytes::push_count;
use cadmpeg_f3d_native::records::references::DesignClassTag;

use super::frames::DesignRecords;
use crate::layout::{
    sketch_curve_members_end as members_end, sketch_curve_members_v7 as members_v7,
    sketch_curve_members_v8 as members_v8, sketch_curve_members_v9 as members_v9,
};

pub(in crate::writer::generate) struct SketchPointShape<'a> {
    pub(in crate::writer::generate) class: &'a DesignClassTag,
    pub(in crate::writer::generate) record: u32,
    pub(in crate::writer::generate) genesis: Option<u64>,
    pub(in crate::writer::generate) identity: u64,
    pub(in crate::writer::generate) companion: u32,
    pub(in crate::writer::generate) companion_padding: usize,
    pub(in crate::writer::generate) flags: [u8; 8],
    /// The position in centimetres.
    pub(in crate::writer::generate) at: [f64; 3],
    pub(in crate::writer::generate) closure: (u64, u8),
    pub(in crate::writer::generate) owner: u32,
}

pub(in crate::writer::generate) struct SketchRelationShape<'a> {
    pub(in crate::writer::generate) class: &'a DesignClassTag,
    pub(in crate::writer::generate) record: u32,
    /// Each member with its ordinal among the relations that hold it.
    pub(in crate::writer::generate) members: &'a [(u32, u32)],
    pub(in crate::writer::generate) genesis: Option<u64>,
    pub(in crate::writer::generate) subclass: &'a [u8],
    pub(in crate::writer::generate) references: &'a [u32],
    pub(in crate::writer::generate) state: u64,
    pub(in crate::writer::generate) results: &'a [u32],
    pub(in crate::writer::generate) last: u8,
}

pub(in crate::writer::generate) struct ParameterShape<'a> {
    pub(in crate::writer::generate) class: &'a DesignClassTag,
    pub(in crate::writer::generate) record: u32,
    pub(in crate::writer::generate) discriminator: u32,
    pub(in crate::writer::generate) comment: &'a str,
    pub(in crate::writer::generate) ordinal: u32,
    pub(in crate::writer::generate) owner: Option<u32>,
    pub(in crate::writer::generate) expression: &'a str,
    pub(in crate::writer::generate) trailer: &'a [u8],
    pub(in crate::writer::generate) kind: &'a str,
    pub(in crate::writer::generate) unit: &'a str,
    pub(in crate::writer::generate) name: &'a str,
    pub(in crate::writer::generate) value: f64,
    pub(in crate::writer::generate) collection: u32,
}

impl DesignRecords {
    pub(in crate::writer::generate) fn count(
        &mut self,
        count: usize,
        what: &str,
    ) -> Result<&mut Self, CodecError> {
        push_count(&mut self.bytes, count, what)?;
        Ok(self)
    }

    pub(in crate::writer::generate) fn references(
        &mut self,
        targets: &[u32],
        what: &str,
    ) -> Result<&mut Self, CodecError> {
        self.count(targets.len(), what)?;
        for target in targets {
            self.reference(*target);
        }
        Ok(self)
    }

    pub(super) fn genesis(&mut self, value: u64) -> Result<&mut Self, CodecError> {
        self.property("EntityGenesis", value)
    }

    pub(super) fn property(&mut self, name: &str, value: u64) -> Result<&mut Self, CodecError> {
        Ok(self
            .lp_ascii(name)?
            .lp_ascii("IntrinsicMetaTypeuint64")?
            .u64(value))
    }

    fn properties(
        &mut self,
        genesis: Option<u64>,
        named: &[(&str, u64)],
    ) -> Result<&mut Self, CodecError> {
        let property_count = named
            .len()
            .checked_add(usize::from(genesis.is_some()))
            .ok_or_else(|| CodecError::NotImplemented("sketch property count overflow".into()))?;
        self.zeros(9)
            .byte(1)
            .count(property_count, "sketch property")?;
        if let Some(value) = genesis {
            self.genesis(value)?;
        }
        for (name, value) in named {
            self.property(name, *value)?;
        }
        Ok(self)
    }

    pub(in crate::writer::generate) fn sketch_point(
        &mut self,
        point: &SketchPointShape<'_>,
    ) -> Result<(), CodecError> {
        self.record(point.class, point.record)
            .properties(point.genesis, &[("pt_tag", point.identity)])?
            .reference(point.companion)
            .raw(&point.flags);
        self.f64s(point.at)
            .u64(point.closure.0)
            .byte(point.closure.1)
            .zeros(12)
            .f32(1.0)
            .f32(1.0)
            .raw(&[0, 1, 0, 0, 0])
            .reference(point.companion)
            .zeros(point.companion_padding)
            .reference(point.owner);
        Ok(())
    }

    pub(in crate::writer::generate) fn sketch_point_companion(
        &mut self,
        class: &DesignClassTag,
        record: u32,
        flagged: bool,
        curves: &[u32],
        point: u32,
    ) -> Result<(), CodecError> {
        self.record(class, record).zeros(9);
        if flagged {
            self.byte(1).zeros(4);
        } else {
            self.byte(0);
        }
        self.references(curves, "sketch point curve")?
            .byte(0)
            .reference(point);
        Ok(())
    }

    pub(in crate::writer::generate) fn sketch_curve_head(
        &mut self,
        class: &DesignClassTag,
        record: u32,
        genesis: Option<u64>,
        [primary, secondary]: [u64; 2],
    ) -> Result<&mut Self, CodecError> {
        self.record(class, record).properties(
            genesis,
            &[("crv_primary_id", primary), ("crv_secondary_id", secondary)],
        )
    }

    /// Write the members of the sketch-curve base type of `version`, after the
    /// point references of the curve.
    pub(in crate::writer::generate) fn sketch_curve_members(
        &mut self,
        version: u32,
        construction: bool,
        curve_flag: bool,
    ) -> &mut Self {
        let construction = u8::from(construction);
        match version {
            7 => {
                let mut head = [0; members_v7::LEN];
                head[members_v7::CONSTRUCTION] = construction;
                head[members_v7::FLAG_I] = 1;
                self.raw(&head);
            }
            8 => {
                let mut head = [0; members_v8::LEN];
                head[members_v8::CONSTRUCTION] = construction;
                head[members_v8::FLAG_I] = 1;
                self.raw(&head);
            }
            _ => {
                let mut head = [0; members_v9::LEN];
                head[members_v9::CURVE_FLAG_A] = u8::from(curve_flag);
                head[members_v9::CONSTRUCTION] = construction;
                head[members_v9::FLAG_I] = 1;
                self.raw(&head);
            }
        }
        let start = self.u32(0).bytes.len();
        self.zeros(members_end::LEN);
        let end = &mut self.bytes[start..];
        end[members_end::PROJECTED_MARKER] = 1;
        end[members_end::SCALE_A..][..4].copy_from_slice(&members_end::SCALE_A_VALUE.to_le_bytes());
        end[members_end::SCALE_B..][..4].copy_from_slice(&members_end::SCALE_B_VALUE.to_le_bytes());
        self
    }

    pub(in crate::writer::generate) fn sketch_relation(
        &mut self,
        relation: &SketchRelationShape<'_>,
    ) -> Result<(), CodecError> {
        self.record(relation.class, relation.record)
            .zeros(8)
            .byte(1)
            .count(relation.members.len(), "sketch relation member")?;
        for (member, ordinal) in relation.members {
            self.member(*member, *ordinal);
        }
        match relation.genesis {
            Some(value) => self.byte(1).u32(1).genesis(value)?,
            None => self.byte(0),
        }
        .raw(relation.subclass);
        for reference in relation.references {
            self.reference(*reference);
        }
        self.u64(relation.state)
            .references(relation.results, "sketch relation result")?
            .byte(relation.last);
        Ok(())
    }

    /// Write a parameter in the discriminated form of its type version 8.
    pub(in crate::writer::generate) fn parameter(
        &mut self,
        parameter: &ParameterShape<'_>,
    ) -> Result<(), CodecError> {
        self.record(parameter.class, parameter.record)
            .zeros(11)
            .u32(parameter.discriminator)
            .byte(0)
            .lp_utf16(parameter.comment)?
            .u32(parameter.ordinal);
        match parameter.owner {
            Some(owner) => self.reference(owner),
            None => self.byte(0),
        }
        .lp_utf16(parameter.expression)?
        .raw(parameter.trailer)
        .lp_utf16(parameter.kind)?
        .u32(0)
        .lp_utf16(parameter.unit)?
        .lp_utf16(parameter.name)?
        .f64(parameter.value)
        .byte(0)
        .reference(parameter.collection);
        Ok(())
    }
}
