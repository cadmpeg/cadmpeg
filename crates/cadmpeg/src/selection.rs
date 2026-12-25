// SPDX-License-Identifier: Apache-2.0
//! Selection of one record by a command-line token.
//!
//! Every command resolves `--scope`, `--config`, `--evaluation`, `--body`,
//! `--feature`, `--parameter`, `--set`, and record ids with one rule, in
//! this order: an exact id; else a unique label; else a unique alias (a
//! source name or an owner-qualified name); else a unique id suffix. A token
//! that matches more than one record at a step is ambiguous and does not
//! fall through to the next step. An empty token matches nothing. A miss and
//! an ambiguity print one wording that names the flag, lists at most
//! [`SHOWN`] candidates, and gives the next step.

/// Candidates a message lists at most.
pub(crate) const SHOWN: usize = 10;

/// A test that one matching step applies to a candidate.
type CandidateTest<'a> = dyn Fn(&Candidate) -> bool + 'a;

/// One record a token can select.
#[derive(Debug, Clone, Default)]
pub(crate) struct Candidate {
    /// The record id.
    pub(crate) id: String,
    /// The record's own name.
    pub(crate) label: Option<String>,
    /// Other names that select the record.
    pub(crate) aliases: Vec<String>,
}

impl Candidate {
    /// A record with an id only.
    pub(crate) fn id(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            ..Self::default()
        }
    }

    /// A record with an id and a label.
    pub(crate) fn labeled(id: impl Into<String>, label: Option<String>) -> Self {
        Self {
            id: id.into(),
            label: label.filter(|label| !label.trim().is_empty()),
            aliases: Vec::new(),
        }
    }

    /// Adds aliases.
    #[must_use]
    pub(crate) fn with_aliases(mut self, aliases: impl IntoIterator<Item = String>) -> Self {
        self.aliases.extend(
            aliases
                .into_iter()
                .filter(|alias| !alias.trim().is_empty() && Some(alias) != self.label.as_ref()),
        );
        self
    }

    fn text(&self) -> String {
        match &self.label {
            Some(label) => format!("{} ({label})", self.id),
            None => self.id.clone(),
        }
    }
}

/// What a token selects, for messages.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Selector<'a> {
    /// The record kind, such as `configuration`.
    pub(crate) kind: &'a str,
    /// The flag that carries the token, such as `--config`.
    pub(crate) flag: &'a str,
    /// A command that lists the candidates, where one does.
    pub(crate) listing: Option<&'a str>,
}

/// The result of matching a token.
#[derive(Debug, PartialEq, Eq)]
pub(crate) enum Match {
    /// The index of the one record the token selects.
    One(usize),
    /// The step that matched more than one record, and the records.
    Ambiguous(&'static str, Vec<usize>),
    /// No record matches.
    Missing,
}

/// Matches `request` against `candidates` by the rule of this module.
pub(crate) fn find(request: &str, candidates: &[Candidate]) -> Match {
    if request.is_empty() {
        return Match::Missing;
    }
    if let Some(index) = candidates
        .iter()
        .position(|candidate| candidate.id == request)
    {
        return Match::One(index);
    }
    let steps: [(&'static str, &CandidateTest<'_>); 3] = [
        ("name", &|candidate| {
            candidate.label.as_deref() == Some(request)
        }),
        ("alias", &|candidate| {
            candidate.aliases.iter().any(|alias| alias == request)
        }),
        ("id suffix", &|candidate| candidate.id.ends_with(request)),
    ];
    for (step, keep) in steps {
        let hits: Vec<usize> = candidates
            .iter()
            .enumerate()
            .filter(|(_, candidate)| keep(candidate))
            .map(|(index, _)| index)
            .collect();
        match hits.as_slice() {
            [] => {}
            [index] => return Match::One(*index),
            _ => return Match::Ambiguous(step, hits),
        }
    }
    Match::Missing
}

/// Selects one of `candidates`, or returns the miss or ambiguity message.
pub(crate) fn select(
    selector: &Selector<'_>,
    request: &str,
    candidates: &[Candidate],
) -> Result<usize, String> {
    if request.is_empty() {
        return Err(format!(
            "{} is empty; pass an exact {} id, a name, or a unique id suffix",
            selector.flag, selector.kind
        ));
    }
    match find(request, candidates) {
        Match::One(index) => Ok(index),
        Match::Ambiguous(step, hits) => Err(ambiguity(selector, request, step, candidates, &hits)),
        Match::Missing => Err(miss(selector, request, candidates)),
    }
}

fn miss(selector: &Selector<'_>, request: &str, candidates: &[Candidate]) -> String {
    let Selector {
        kind,
        flag,
        listing,
    } = *selector;
    if candidates.is_empty() {
        return format!("no {kind} matches \"{request}\" ({flag}); the document has no {kind}");
    }
    let is_near = near(request);
    let shown = suggestions(
        candidates.iter(),
        |candidate| {
            is_near(&candidate.id)
                || candidate
                    .label
                    .iter()
                    .chain(&candidate.aliases)
                    .any(|name| is_near(name))
        },
        Candidate::text,
        ["close candidates", "candidates"],
    );
    let mut message = format!(
        "no {kind} matches \"{request}\" ({flag}); {shown}; pass an exact id, a name, or a \
         unique id suffix"
    );
    if let Some(listing) = listing {
        message = format!("{message}; `{listing}` lists all {}", candidates.len());
    }
    message
}

fn ambiguity(
    selector: &Selector<'_>,
    request: &str,
    step: &str,
    candidates: &[Candidate],
    hits: &[usize],
) -> String {
    let shown: Vec<&Candidate> = hits
        .iter()
        .filter_map(|index| candidates.get(*index))
        .collect();
    let shown = listed(&shown, |candidate| candidate.text());
    format!(
        "ambiguous {} \"{request}\" ({}): it matches {} by {step}: {}; pass the full id",
        selector.kind,
        selector.flag,
        hits.len(),
        shown
    )
}

/// The first [`SHOWN`] of `items` as `text` writes them, and the count of the
/// rest.
pub(crate) fn listed<T>(items: &[T], text: impl Fn(&T) -> String) -> String {
    let mut shown: Vec<String> = items.iter().take(SHOWN).map(text).collect();
    if items.len() > SHOWN {
        shown.push(format!("and {} more", items.len() - SHOWN));
    }
    shown.join(", ")
}

/// The test that a name contains `request` in any case. An empty request is in
/// no name.
pub(crate) fn near(request: &str) -> impl Fn(&str) -> bool {
    let lower = request.to_lowercase();
    move |name| !lower.is_empty() && name.to_lowercase().contains(&lower)
}

/// The items to suggest for a name that selects none: those that `is_near`
/// accepts, under the first label, or all items under the second.
pub(crate) fn suggestions<T: Copy>(
    items: impl Iterator<Item = T> + Clone,
    is_near: impl Fn(T) -> bool,
    text: impl Fn(T) -> String,
    [close, any]: [&str; 2],
) -> String {
    let near: Vec<T> = items.clone().filter(|item| is_near(*item)).collect();
    let (label, shown) = if near.is_empty() {
        (any, items.collect())
    } else {
        (close, near)
    };
    format!("{label}: {}", listed(&shown, |item| text(*item)))
}

/// Failure to select one record by ID.
pub(crate) enum ResolveError {
    Missing,
    Ambiguous(Vec<String>),
}

/// Resolves a record by id: the first exact id, else one unique id suffix.
pub(crate) fn resolve_one<'a, T: Copy>(
    request: &str,
    indexed: impl Iterator<Item = (Option<&'a str>, T)> + Clone,
) -> Result<T, ResolveError> {
    let records: Vec<(Option<&str>, T)> = indexed.collect();
    let candidates: Vec<Candidate> = records
        .iter()
        .map(|(id, _)| Candidate::id(id.unwrap_or_default()))
        .collect();
    let usable = |index: &usize| records[*index].0.is_some();
    match find(request, &candidates) {
        Match::One(index) if usable(&index) => Ok(records[index].1),
        Match::Ambiguous(_, hits) => Err(ResolveError::Ambiguous(
            hits.into_iter()
                .filter(usable)
                .map(|index| candidates[index].id.clone())
                .collect(),
        )),
        Match::One(_) | Match::Missing => Err(ResolveError::Missing),
    }
}

/// The miss message of a record id: the arena, its entry count and close IDs.
pub(crate) fn miss_id_message(
    arena: &str,
    request: &str,
    entry_count: u64,
    all_ids: &[String],
) -> String {
    if all_ids.is_empty() {
        format!(
            "no record in {arena} ({entry_count} entries) has string id {request:?}; \
             none of the entries carry a JSON-string `id` field"
        )
    } else {
        let is_near = near(request);
        let shown = suggestions(
            all_ids.iter(),
            |id| is_near(id),
            String::clone,
            ["close ids", "ids include"],
        );
        format!(
            "no record in {arena} ({entry_count} entries) has id {request:?}; {shown}; \
             pass a longer suffix or the full id"
        )
    }
}

/// The ambiguity message of a record id: the suffix and the IDs it matches.
pub(crate) fn ambiguous_message(request: &str, arena: &str, matches: &[String]) -> String {
    format!(
        "ambiguous id suffix {request:?} in {arena}; matches: {}; pass a longer \
         suffix or the full id",
        listed(matches, String::clone)
    )
}

#[cfg(test)]
mod tests {
    use super::{find, select, Candidate, Match, Selector};

    const SELECTOR: Selector<'static> = Selector {
        kind: "parameter",
        flag: "--parameter",
        listing: Some("cadmpeg query params FILE"),
    };

    fn candidate(id: &str, label: Option<&str>, aliases: &[&str]) -> Candidate {
        Candidate::labeled(id, label.map(str::to_owned))
            .with_aliases(aliases.iter().map(|alias| (*alias).to_owned()))
    }

    #[test]
    fn an_empty_token_matches_nothing() {
        let candidates = [candidate("test:parameter#w", Some("w"), &[])];
        assert_eq!(find("", &candidates), Match::Missing);
    }

    #[test]
    fn steps_run_id_then_label_then_alias_then_suffix() {
        let candidates = [
            candidate("test:parameter#raw", Some("raw"), &["Extrude1.w"]),
            candidate("test:parameter#length", Some("w"), &[]),
            candidate("test:parameter#d1", Some("d1"), &["Sketch1.d1"]),
        ];
        assert_eq!(find("test:parameter#raw", &candidates), Match::One(0));
        assert_eq!(find("w", &candidates), Match::One(1));
        assert_eq!(find("Sketch1.d1", &candidates), Match::One(2));
        assert_eq!(find("#length", &candidates), Match::One(1));
    }

    #[test]
    fn an_ambiguous_label_does_not_fall_through() {
        let candidates = [
            candidate("test:parameter#a", Some("D1"), &[]),
            candidate("test:parameter#b", Some("D1"), &[]),
            candidate("test:parameter#xD1", None, &[]),
        ];
        assert_eq!(
            find("D1", &candidates),
            Match::Ambiguous("name", vec![0, 1])
        );
        let message = select(&SELECTOR, "D1", &candidates).unwrap_err();
        assert!(message.starts_with("ambiguous parameter \"D1\" (--parameter)"));
        assert!(message.contains("pass the full id"));
    }

    #[test]
    fn a_miss_lists_a_bounded_number_of_candidates_and_the_listing() {
        let candidates: Vec<Candidate> = (0..25)
            .map(|index| Candidate::id(format!("test:evaluation#after-{index}")))
            .collect();
        let message = select(&SELECTOR, "nope", &candidates).unwrap_err();
        assert!(message.starts_with("no parameter matches \"nope\" (--parameter); candidates: "));
        assert!(message.contains("and 15 more"));
        assert!(message.contains("`cadmpeg query params FILE` lists all 25"));
        let none = select(&SELECTOR, "nope", &[]).unwrap_err();
        assert_eq!(
            none,
            "no parameter matches \"nope\" (--parameter); the document has no parameter"
        );
    }
}
