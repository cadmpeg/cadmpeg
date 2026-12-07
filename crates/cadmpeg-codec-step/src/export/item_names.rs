// SPDX-License-Identifier: Apache-2.0
//! The `name` source attribute of a free curve, surface or point, written as
//! the name of the representation item that stands for it.

use cadmpeg_ir::attributes::{AttributeTarget, AttributeValue};

use super::Builder;
use crate::writer::Ref;

impl Builder<'_> {
    /// `member`, the geometric set member written for the free carrier
    /// `carrier`, named with the one `name` source attribute of the carrier.
    /// That attribute counts as written.
    pub(super) fn name_member(&mut self, carrier: &str, member: Ref) -> Ref {
        let ir = self.ir;
        let mut stated = ir.model.attributes.iter().filter(|attribute| {
            attribute.name == "name"
                && attribute.target.path.is_none()
                && attribute.target.state.is_none()
                && match &attribute.target.entity {
                    AttributeTarget::Curve(id) => id.as_str() == carrier,
                    AttributeTarget::Surface(id) => id.as_str() == carrier,
                    AttributeTarget::Point(id) => id.as_str() == carrier,
                    _ => false,
                }
        });
        let (Some(attribute), None) = (stated.next(), stated.next()) else {
            return member;
        };
        let [Some(AttributeValue::String(name))] = attribute.values.as_slice() else {
            return member;
        };
        if name.is_empty() {
            return member;
        }
        let Some(named) = self.emitter.named(member, name) else {
            return member;
        };
        self.written_attributes
            .insert(attribute.id.as_str().to_owned());
        named
    }
}
