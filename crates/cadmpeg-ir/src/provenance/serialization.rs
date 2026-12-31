// SPDX-License-Identifier: Apache-2.0
//! Borrow provenance location and tag data during serialization.

use super::{AnnotationLocation, Provenance, SourceLocation, StreamName};
use serde::{Serialize, Serializer};

impl Serialize for StreamName {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(self.as_str())
    }
}

#[derive(Serialize)]
struct Wire<'a> {
    #[serde(skip_serializing_if = "Option::is_none")]
    format: Option<&'a str>,
    #[serde(skip_serializing_if = "Option::is_none")]
    stream: Option<&'a StreamName>,
    #[serde(skip_serializing_if = "Option::is_none")]
    offset: Option<u64>,
    #[serde(skip_serializing_if = "Option::is_none")]
    tag: Option<&'a str>,
}

impl Serialize for Provenance<AnnotationLocation, Option<u64>> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Wire {
            format: None,
            stream: Some(&self.location.stream),
            offset: self.offset,
            tag: self.tag.as_deref(),
        }
        .serialize(serializer)
    }
}

impl Serialize for Provenance<SourceLocation> {
    fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        Wire {
            format: Some(&self.location.format),
            stream: self.location.stream.as_ref(),
            offset: Some(self.offset),
            tag: self.tag.as_deref(),
        }
        .serialize(serializer)
    }
}
