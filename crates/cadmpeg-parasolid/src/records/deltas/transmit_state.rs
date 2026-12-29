// SPDX-License-Identifier: Apache-2.0
//! Counted transmit metadata, ending before the first node.

use serde::{Deserialize, Serialize};
use std::num::NonZeroU16;

/// The checked transmit header of a Deltas stream.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(try_from = "TransmitWire")]
pub struct TransmitState {
    description: String,
    schema: String,
    maximum_node_type: NonZeroU16,
    user_field_size: u32,
}

impl TransmitState {
    pub(crate) fn new(
        description: String,
        schema: String,
        maximum_node_type: u16,
        user_field_size: u32,
    ) -> Result<Self, &'static str> {
        if !description.contains("(deltas)")
            || !description
                .bytes()
                .all(|byte| byte.is_ascii_graphic() || byte == b' ')
        {
            return Err("description: require printable ASCII containing (deltas)");
        }
        if !matches!(schema.split('_').count(), 3 | 4)
            || schema.len() <= 4
            || !schema.starts_with("SCH_")
            || !schema
                .bytes()
                .all(|byte| byte.is_ascii_alphanumeric() || byte == b'_')
        {
            return Err("schema: require a plain or embedded SCH_ token");
        }
        if maximum_node_type < 4 {
            return Err("maximum_node_type: must be at least 4");
        }
        let maximum_node_type =
            NonZeroU16::new(maximum_node_type).ok_or("maximum_node_type: must be at least 4")?;
        if user_field_size != 0 {
            return Err("user_field_size: require zero integer words");
        }
        Ok(Self {
            description,
            schema,
            maximum_node_type,
            user_field_size,
        })
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct TransmitWire {
    description: String,
    schema: String,
    maximum_node_type: u16,
    user_field_size: u32,
}

impl TryFrom<TransmitWire> for TransmitState {
    type Error = &'static str;
    fn try_from(wire: TransmitWire) -> Result<Self, Self::Error> {
        Self::new(
            wire.description,
            wire.schema,
            wire.maximum_node_type,
            wire.user_field_size,
        )
    }
}
