// SPDX-License-Identifier: Apache-2.0
//! The checks every typed record passes against the stored `RSe` records.

use std::collections::HashMap;

use cadmpeg_ir::report::check::{Check, Finding};

use super::{finding, unique};
use crate::native::RseRecordRecord;
use crate::pmdc::PmDcReference;
use crate::record_identity::{Located, RecordIdentity, RecordPayload};

pub(super) struct StoredTypes<'a>(HashMap<(&'a str, u32), &'a str>);

impl<'a> StoredTypes<'a> {
    pub(super) fn new(records: &'a [RseRecordRecord]) -> Self {
        Self(
            records
                .iter()
                .map(|record| {
                    (
                        (record.token.as_str(), record.ordinal),
                        record.type_id.as_str(),
                    )
                })
                .collect(),
        )
    }

    pub(super) fn type_at(&self, token: &str, ordinal: u32) -> Option<&'a str> {
        self.0.get(&(token, ordinal)).copied()
    }

    pub(super) fn target(&self, token: &str, reference: PmDcReference) -> Option<&'a str> {
        self.type_at(token, reference.record_ordinal()?)
    }

    pub(super) fn stores(&self, identity: &RecordIdentity) -> bool {
        self.type_at(identity.segment_token.as_str(), identity.record_ordinal)
            == Some(identity.type_id.as_str())
    }

    fn resolves(&self, token: &str, reference: PmDcReference) -> bool {
        reference.record_ordinal().is_none() || self.target(token, reference).is_some()
    }
}

pub(super) fn repeated_records<T>(findings: &mut Vec<Finding>, records: &[Located<T>], kind: &str) {
    unique(
        findings,
        records.iter().map(|record| {
            (
                &record.identity.segment_token,
                record.identity.record_ordinal,
            )
        }),
        kind,
    );
}

pub(super) fn check_records<T: RecordPayload>(
    findings: &mut Vec<Finding>,
    stored: &StoredTypes<'_>,
    kind: &str,
    records: &[Located<T>],
    references: impl Fn(&T, &mut Vec<PmDcReference>),
    rule: impl Fn(&Located<T>) -> bool,
) {
    repeated_records(
        findings,
        records,
        &format!("Inventor PmDc {}", kind.replace('-', " ")),
    );
    let mut stated = Vec::new();
    for record in records {
        let token = record.identity.segment_token.as_str();
        stated.clear();
        references(record, &mut stated);
        if !stored.stores(&record.identity)
            || !stated
                .iter()
                .all(|reference| stored.resolves(token, *reference))
            || !rule(record)
        {
            findings.push(finding(
                Check::NativeLinks,
                format!("Inventor PmDc {kind} record or reference does not resolve"),
                Some(record.id()),
            ));
        }
    }
}

#[cfg(test)]
mod tests;
