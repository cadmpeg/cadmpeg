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
        let names = self.member_names.get_or_init(|| {
            let mut names = super::FastMap::default();
            for (index, attribute) in ir.model.attributes.iter().enumerate() {
                if attribute.name != "name"
                    || attribute.target.path.is_some()
                    || attribute.target.state.is_some()
                {
                    continue;
                }
                let key = match &attribute.target.entity {
                    AttributeTarget::Curve(id) => id.as_str(),
                    AttributeTarget::Surface(id) => id.as_str(),
                    AttributeTarget::Point(id) => id.as_str(),
                    _ => continue,
                };
                names
                    .entry(key)
                    .and_modify(|slot| *slot = None)
                    .or_insert(Some(index));
            }
            names
        });
        let Some(&Some(index)) = names.get(carrier) else {
            return member;
        };
        let attribute = &ir.model.attributes[index];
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
