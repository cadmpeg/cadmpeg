// SPDX-License-Identifier: Apache-2.0
//! The element grammar of every expanded PVS stream (§3.4).

use cadmpeg_core::decode::{DecodeContext, View};
use cadmpeg_core::CodecError;

use crate::layout::token;

/// Bit 7 of a descriptor: a child list follows the payload.
const CHILD_LIST: u8 = 0x80;
/// Operation that charges one element of the element tree.
const ADMIT_ELEMENT: &str = "pvz_pvs_element";

/// One element: its family, descriptor, optional type, payload, and child
/// list.
#[derive(Debug)]
pub(crate) struct Element<'a> {
    pub(crate) family: u8,
    pub(crate) descriptor: u8,
    /// The type field, when the descriptor selects one.
    pub(crate) kind: Option<u16>,
    pub(crate) payload: View<'a>,
    /// The child list, when the descriptor selects one.
    pub(crate) children: Option<Vec<Element<'a>>>,
}

impl<'a> Element<'a> {
    /// Reads the one element that fills `stream` exactly.
    pub(crate) fn read_stream(
        ctx: &DecodeContext<'_>,
        mut stream: View<'a>,
    ) -> Result<Self, CodecError> {
        let element = read_element(ctx, &mut stream)?.ok_or_else(|| {
            CodecError::malformed(format_args!(
                "PVS stream at offset {} holds a child-list terminator, not an element",
                stream.start()
            ))
        })?;
        if !stream.is_empty() {
            return Err(CodecError::malformed(format_args!(
                "PVS stream leaves {} bytes after its root element",
                stream.remaining()
            )));
        }
        Ok(element)
    }

    /// The child list, empty for a descriptor without one.
    pub(crate) fn children(&self) -> &[Element<'a>] {
        self.children.as_deref().unwrap_or_default()
    }

    /// Whether the element is `family` with `descriptor` and type `kind`.
    pub(crate) fn is(&self, family: u8, descriptor: u8, kind: Option<u16>) -> bool {
        self.family == family && self.descriptor == descriptor && self.kind == kind
    }
}

/// The optional parts one descriptor selects.
struct Descriptor {
    length_width: usize,
    type_width: usize,
    children: bool,
}

/// The parts of a defined descriptor value.
fn descriptor(value: u8) -> Option<Descriptor> {
    let (length_width, type_width) = match value {
        token::DESC_U8_LENGTH | token::DESC_U8_LENGTH_CHILDREN => (1, 0),
        token::DESC_U16_LENGTH => (2, 0),
        token::DESC_U8_LENGTH_U8_TYPE | token::DESC_U8_LENGTH_U8_TYPE_CHILDREN => (1, 1),
        token::DESC_U8_LENGTH_U16_TYPE => (1, 2),
        token::DESC_CHILDREN => (0, 0),
        _ => return None,
    };
    Some(Descriptor {
        length_width,
        type_width,
        children: value & CHILD_LIST != 0,
    })
}

/// Reads one element, or `None` at the `00 00` that closes a child list.
fn read_element<'a>(
    ctx: &DecodeContext<'_>,
    view: &mut View<'a>,
) -> Result<Option<Element<'a>>, CodecError> {
    let start = view.position();
    let family = view.req_u8()?;
    let descriptor_byte = view.req_u8()?;
    if family == 0 && descriptor_byte == 0 {
        return Ok(None);
    }
    ctx.charge_entities(1, ADMIT_ELEMENT)?;
    let parts = descriptor(descriptor_byte).ok_or_else(|| {
        CodecError::NotImplemented(format!(
            "PVS element at offset {start} has undefined descriptor {descriptor_byte:#04x}"
        ))
    })?;
    let length = match parts.length_width {
        0 => 0,
        1 => usize::from(view.req_u8()?),
        _ => usize::from(view.req_u16_le()?),
    };
    let kind = match parts.type_width {
        0 => None,
        1 => Some(u16::from(view.req_u8()?)),
        _ => Some(view.req_u16_le()?),
    };
    let payload = view.req_take_child(length)?;
    let children = if parts.children {
        let _depth = ctx.enter_nested("pvz_pvs_element")?;
        let mut children = Vec::new();
        while let Some(child) = read_element(ctx, view)? {
            children.push(child);
        }
        Some(children)
    } else {
        None
    };
    Ok(Some(Element {
        family,
        descriptor: descriptor_byte,
        kind,
        payload,
        children,
    }))
}

#[cfg(test)]
mod tests {
    use cadmpeg_core::decode::View;
    use cadmpeg_core::CodecError;

    use super::Element;
    use crate::test_support::pvs::Node;

    #[test]
    fn every_element_is_charged_as_an_entity() {
        let tree = Node::list(0x02, (0..3).map(|_| Node::leaf(0x20, vec![0])).collect()).encode();
        let arena = cadmpeg_core::decode::DecodeArena::new();
        let mut policy = cadmpeg_core::decode::DecodePolicy::service();
        policy.limits.max_entities = 3;
        let (ctx, _) = cadmpeg_core::decode::DecodeContext::from_root_bytes(&[], &arena, &policy)
            .expect("empty root fits the service input limit");
        let error = Element::read_stream(&ctx, View::over_retained(&tree))
            .expect_err("four elements exceed three entities");
        assert!(matches!(error, CodecError::ResourceLimit(limit)
            if limit.dimension == cadmpeg_core::decode::ResourceDimension::Entities
                && limit.operation == super::ADMIT_ELEMENT));

        let ctx = cadmpeg_core::decode::test_support::service_decode_context();
        assert_eq!(
            Element::read_stream(&ctx, View::over_retained(&tree))
                .unwrap()
                .children()
                .len(),
            3
        );
    }
}
