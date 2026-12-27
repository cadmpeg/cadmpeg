// SPDX-License-Identifier: Apache-2.0
//! Builders that the tests of `document::read` in
//! cadmpeg-ir and cadmpeg-check share.

use crate::document::read::{CadirRead, ReadOptions};
use crate::report::loss::LossNote;
use crate::CadIr;
use serde_json::Value;

pub fn read(bytes: &[u8]) -> CadirRead {
    CadIr::read(bytes, &ReadOptions::default()).unwrap()
}

pub fn codes(report: &[LossNote]) -> Vec<String> {
    report
        .iter()
        .map(|entry| format!("{}/{}", entry.code.namespace(), entry.code.local_code()))
        .collect()
}

pub fn points(value: &mut Value) -> &mut Vec<Value> {
    value["geometry"]["points"].as_array_mut().unwrap()
}

pub fn listed<'m>(message: &'m str, field: &str) -> Vec<&'m str> {
    message
        .split(&format!("{field}=["))
        .nth(1)
        .and_then(|tail| tail.split(']').next())
        .map(|list| list.split(", ").filter(|id| !id.is_empty()).collect())
        .unwrap_or_default()
}
