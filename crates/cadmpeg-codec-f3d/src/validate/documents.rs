// SPDX-License-Identifier: Apache-2.0
//! Bind the operands of a merged archive to the histories of their own
//! document.

use super::native_edge_recipe_faces;
use crate::history;
use cadmpeg_f3d_native::history_records::AsmHistory;
use cadmpeg_f3d_native::ids::document_prefix;
use cadmpeg_f3d_native::native;
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

pub(super) struct DocumentHistories<'a> {
    runs: BTreeMap<&'a str, Vec<&'a [AsmHistory]>>,
    finalized: BTreeSet<&'a str>,
}

impl<'a> DocumentHistories<'a> {
    pub(super) fn empty() -> Self {
        Self {
            runs: BTreeMap::new(),
            finalized: BTreeSet::new(),
        }
    }

    pub(super) fn new(histories: &'a [AsmHistory]) -> Self {
        let mut runs = BTreeMap::<_, Vec<_>>::new();
        for run in histories
            .chunk_by(|left, right| document_prefix(&left.id) == document_prefix(&right.id))
        {
            runs.entry(document_prefix(&run[0].id))
                .or_default()
                .push(run);
        }
        let finalized = runs
            .iter()
            .filter(|(_, runs)| {
                runs.iter()
                    .all(|run| history::projection_was_finalized(run))
            })
            .map(|(document, _)| *document)
            .collect();
        Self { runs, finalized }
    }

    pub(super) fn of(&self, id: &str) -> Cow<'a, [AsmHistory]> {
        self.in_document(document_prefix(id))
    }

    fn in_document(&self, document: &str) -> Cow<'a, [AsmHistory]> {
        match self.runs.get(document).map(Vec::as_slice) {
            None => Cow::Borrowed(&[]),
            Some([run]) => Cow::Borrowed(run),
            Some(runs) => Cow::Owned(runs.concat()),
        }
    }

    pub(super) fn is_finalized(&self, id: &str) -> bool {
        self.finalized.contains(document_prefix(id))
    }

    pub(super) fn bind<T, E>(
        &self,
        operands: Vec<T>,
        id: impl Fn(&T) -> &str,
        mut bind: impl FnMut(&mut [T], &[AsmHistory]) -> Result<(), E>,
    ) -> Result<Vec<T>, E> {
        let mut documents = BTreeMap::<String, Vec<T>>::new();
        for operand in operands {
            documents
                .entry(document_prefix(id(&operand)).to_owned())
                .or_default()
                .push(operand);
        }
        for (document, operands) in &mut documents {
            bind(operands, &self.in_document(document))?;
        }
        Ok(documents.into_values().flatten().collect())
    }

    pub(super) fn scope_histories(&self, native: &native::F3dNative) -> HashMap<String, String> {
        let bind = |histories: &[AsmHistory]| {
            history::scope_histories::bind_scope_histories(
                &native.design_parameter_scopes,
                &native.design_body_bindings,
                &native.design_body_recipe_operands,
                native_edge_recipe_faces(native),
                histories,
                &native.design_feature_timelines,
                &mut Vec::new(),
            )
        };
        let mut bound = bind(&native.asm_histories);
        if self.runs.len() > 1 {
            for document in self.runs.keys() {
                if self.finalized.contains(document) {
                    continue;
                }
                let own = bind(&self.in_document(document));
                bound.retain(|scope, _| document_prefix(scope) != *document);
                bound.extend(
                    own.into_iter()
                        .filter(|(scope, _)| document_prefix(scope) == *document),
                );
            }
        }
        bound
    }
}
