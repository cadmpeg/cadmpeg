// SPDX-License-Identifier: Apache-2.0
//! Bind the operands of a merged archive to the histories of their own
//! document.

use super::native_edge_recipe_faces;
use crate::history_records::AsmHistory;
use crate::ids::document_prefix;
use crate::{history, native};
use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet, HashMap};

/// The ASM histories of the native namespace by the document that holds them.
/// Each document releases its projection rows alone, and a history state id is
/// unique in one document only.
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

    /// The histories of the document that holds the record `id`.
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

    /// Whether the document that holds the record `id` has released the
    /// projection rows of its histories.
    pub(super) fn is_finalized(&self, id: &str) -> bool {
        self.finalized.contains(document_prefix(id))
    }

    /// Run `bind` over the operands of each document with the histories of
    /// that document.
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

    /// The history that each scope of `native` binds, by scope id. The scopes
    /// of a document that keeps its projection rows bind the histories of that
    /// document.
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

#[cfg(test)]
mod tests {
    use super::*;
    use crate::history::edge_operand_history::bind_edge_operand_history_candidates;
    use crate::history_records::{AsmHistoricalPickTags, AsmHistoricalTopology};
    use crate::records::feature::scope::DesignFeatureKind;
    use crate::records::topology::body_recipe::AsmHistoricalEntityKind;
    use crate::test_support::history::{edge_operand, history, history_scope, linked_state};

    #[test]
    fn a_pick_takes_the_tagged_edge_of_its_own_document() {
        // Both documents hold a pick with record index 20 and equal state ids.
        let edges = [("inner-a", 17), ("inner-b", 18)];
        let mut scopes = Vec::new();
        let mut histories = Vec::new();
        let mut operands = Vec::new();
        for (document, edge) in edges {
            let stream = format!("f3d:{document}@Design/BulkStream.dat");
            let mut previous = linked_state(1, None);
            previous.1 = Some(AsmHistoricalTopology {
                edges: vec![17, 18].into(),
                pick_tags: vec![AsmHistoricalPickTags {
                    entity_ref: edge,
                    entity_kind: AsmHistoricalEntityKind::Edge,
                    picks: vec![20],
                }]
                .into(),
                ..AsmHistoricalTopology::default()
            });
            let current = linked_state(2, Some(1));
            histories.push(history(
                format!("f3d:{document}@history:asm#1"),
                0,
                None,
                false,
                vec![current, previous],
            ));
            scopes.push(history_scope(
                &format!("{stream}:design-parameter-scope#10"),
                DesignFeatureKind::Fillet,
                10,
                Some(2),
                Some(1),
            ));
            operands.push(edge_operand(&stream, 20));
        }
        let bound = DocumentHistories::new(&histories)
            .bind(
                operands,
                |operand| &operand.id,
                |operands, histories| {
                    bind_edge_operand_history_candidates(
                        operands,
                        &scopes,
                        &[],
                        crate::history::binding_histories::BindingHistories::Shared(histories),
                        &HashMap::new(),
                    )
                    .map(drop)
                },
            )
            .unwrap();
        let slots = bound.iter().map(|operand| operand.resolved_edge_slot);
        assert_eq!(slots.collect::<Vec<_>>(), [Some(17), Some(18)]);
    }
}
