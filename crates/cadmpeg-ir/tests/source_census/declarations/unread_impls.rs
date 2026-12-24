//! Detect impls outside the item walk, including macro and foreign sources.

use std::collections::{BTreeMap, BTreeSet, HashSet};

use super::{
    renamed, test_module_spans, tokens, Declaration, Declarations, FileTokens, MacroTree,
    TraitIndex, TreeKind,
};

impl Declarations {
    /// Why an impl of the trait named `name` outside the wire crates' sources
    /// is unread, or `None`.
    ///
    /// Only an impl in a wire crate's `src` is read; one in another crate,
    /// in `examples/`, in `benches/` or in a build script states a type the
    /// census does not read. The trait is named by `name` and by every name a
    /// `use` there or in the wire crates renames it to. An impl of it, a
    /// macro token tree that names it, and a source that names it and does
    /// not parse each leave it unread.
    pub(super) fn foreign_impl(&self, trait_declaration: &Declaration) -> Option<String> {
        if let Some(found) = self.foreign.borrow().get(trait_declaration) {
            return found.clone();
        }
        let name = trait_declaration.name.as_str();
        let index = self.trait_index();
        let mut names = index.renamed(name);
        let mut scanned: BTreeMap<String, std::rc::Rc<Option<FileTokens>>> = BTreeMap::new();
        let mut found = None;
        let foreign = self.foreign_sources();
        let mut edges = index.rename_edges.clone();
        let mut frontier = names.clone();
        'renames: while !frontier.is_empty() {
            let mut added = false;
            for (relative, text) in foreign {
                if scanned.contains_key(relative) {
                    continue;
                }
                let Some(named) = frontier.iter().find(|named| text.contains(named.as_str()))
                else {
                    continue;
                };
                let entry = {
                    let existing = self.foreign_scanned.borrow().get(relative).cloned();
                    match existing {
                        Some(cached) => cached,
                        None => {
                            let parsed = syn::parse_file(text).ok().and_then(|parsed| {
                                tokens::scan(text, &[], &test_module_spans(&parsed.items))
                            });
                            let rc = std::rc::Rc::new(parsed);
                            self.foreign_scanned
                                .borrow_mut()
                                .insert(relative.clone(), std::rc::Rc::clone(&rc));
                            rc
                        }
                    }
                };
                if entry.is_none() {
                    found = Some(format!(
                        "{relative}, which names {named} and does not parse,"
                    ));
                    break 'renames;
                }
                if let Some(tokens) = entry.as_ref() {
                    for (original, alias) in &tokens.renames {
                        edges
                            .entry(original.clone())
                            .or_default()
                            .push(alias.clone());
                        added = true;
                    }
                }
                scanned.insert(relative.clone(), entry);
            }
            if !added {
                break;
            }
            let previous: HashSet<_> = names.into_iter().collect();
            names = renamed(name, &edges);
            frontier = names
                .iter()
                .filter(|n| !previous.contains(*n))
                .cloned()
                .collect();
        }
        if found.is_none() {
            found = scanned.iter().find_map(|(relative, entry)| {
                let tokens = entry.as_ref().as_ref()?;
                if let Some((named, header)) = tokens.impl_headers.iter().find_map(|header| {
                    Some((
                        self.foreign_stream_names_trait(
                            &header.trait_stream,
                            trait_declaration,
                            &names,
                        )?,
                        header,
                    ))
                }) {
                    return Some(format!("an impl of {named} at {relative}:{}", header.at.0));
                }
                let (tree, named) = tokens.trees.iter().find_map(|tree| {
                    Some((
                        tree,
                        self.foreign_stream_names_trait(&tree.stream, trait_declaration, &names)?,
                    ))
                })?;
                let implementing = tree.kind == TreeKind::Call
                    && (index.implementing_macros.contains(&tree.name)
                        || scanned
                            .values()
                            .filter_map(|rc| rc.as_ref().as_ref())
                            .flat_map(|scan| &scan.trees)
                            .any(|defined| {
                                defined.kind == TreeKind::Definition
                                    && defined.name == tree.name
                                    && defined.tokens.iter().any(|token| token == "impl")
                            }));
                Some(if implementing {
                    format!(
                        "{}, which names {named} and whose macro spells impl,",
                        tree.describe(relative)
                    )
                } else {
                    format!("{}, which names {named},", tree.describe(relative))
                })
            });
        }
        self.foreign
            .borrow_mut()
            .insert(trait_declaration.clone(), found.clone());
        found
    }
}

impl TraitIndex {
    /// Why a wire-crate impl of a trait named by one of `names` is not one
    /// the census reads, or `None`.
    ///
    /// The census expands no macro. A token tree naming the trait can expand
    /// to an impl no parsed item states: a `macro_rules!` body, a call (to a
    /// renamed macro, to one that calls another, or to one from another
    /// crate), and an attribute a derive or attribute macro reads. An impl
    /// header the item walk does not reach, such as one in a block, is unread
    /// too.
    pub(super) fn unread_impls(
        &self,
        declarations: &Declarations,
        trait_declaration: &Declaration,
        names: &[String],
    ) -> Option<String> {
        let mut candidates = BTreeSet::new();
        for name in names {
            for &(file, i) in self.trees_by_token.get(name).into_iter().flatten() {
                candidates.insert((file, false, i));
            }
            for &(file, i) in self.unread_headers_by_token.get(name).into_iter().flatten() {
                candidates.insert((file, true, i));
            }
        }
        // Preserve file order, with macro trees before headers in each file.
        for (file, is_header, i) in candidates {
            let (relative, found) = &self.tokens[file];
            if !is_header {
                let tree = &found.trees[i];
                let Some(named) =
                    declarations.tree_names_declaration(relative, tree, trait_declaration, names)
                else {
                    continue;
                };
                if tree.kind == TreeKind::Call && self.states_each_trait(tree) {
                    continue;
                }
                let spells_impl =
                    |tree: &MacroTree| tree.tokens.iter().any(|token| token == "impl");
                let why = match tree.kind {
                    TreeKind::Definition if spells_impl(tree) => format!(
                        "the macro at {relative}:{} spells impl and {named}",
                        tree.line
                    ),
                    TreeKind::Call if self.implementing_macros.contains(&tree.name) => {
                        format!(
                            "{} names {named} and the macro spells impl",
                            tree.describe(relative)
                        )
                    }
                    _ => format!(
                        "{} names {named}, and the census does not expand it",
                        tree.describe(relative)
                    ),
                };
                return Some(format!("{why}, so an impl it expands is unread"));
            }
            let header = &found.impl_headers[i];
            if let Some(named) =
                declarations.header_names_trait(relative, header, trait_declaration, names)
            {
                return Some(format!(
                        "the impl of {named} at {relative}:{} sits where the census reads no impl, so its types are unread",
                        header.at.0
                    ));
            }
        }
        None
    }

    /// Whether `call` can expand only to impls whose traits the wire crates'
    /// macro bodies name. A body that names a trait is a tree of its own, so
    /// the call adds no impl of the traits its own tokens name.
    ///
    /// The macro and every macro it reaches must have a wire-crate definition
    /// or be a standard expression macro, and the call's tokens must hold
    /// nothing that a body which repeats them would expand to an impl.
    fn states_each_trait(&self, call: &MacroTree) -> bool {
        self.definitions_by_name.contains_key(&call.name)
            && call.calls.is_empty()
            && !call.spells_any(&["impl", "#"])
            && self.definitions(&call.name).iter().all(|definition| {
                definition.states_its_traits()
                    && definition.calls.iter().all(|called| {
                        self.definitions_by_name.contains_key(called)
                            || tokens::expands_to_expression(called)
                    })
            })
    }
}
