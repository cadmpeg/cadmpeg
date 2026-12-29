// SPDX-License-Identifier: Apache-2.0
//! The type signature of a relation: `(#1_ : #In Length, ...) : Real`.

use std::collections::HashSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct Clause<'a> {
    pub(crate) parameter: &'a str,
    pub(crate) value_type: &'a str,
}

#[derive(Debug, PartialEq, Eq)]
pub(crate) struct RelationSignature<'a> {
    pub(crate) inputs: Vec<Clause<'a>>,
    pub(crate) outputs: Vec<Clause<'a>>,
    pub(crate) result_type: &'a str,
    pub(crate) exact: bool,
}

impl<'a> RelationSignature<'a> {
    pub(crate) fn parse(source: &'a str) -> Option<Self> {
        let source = source.strip_suffix('\n').unwrap_or(source);
        let (clauses, result_type) = source.rsplit_once(") : ")?;
        let clauses = clauses.strip_prefix('(')?;
        let mut signature = Self {
            inputs: Vec::new(),
            outputs: Vec::new(),
            result_type: result_type.trim(),
            exact: result_type.trim() == result_type
                && (clauses.is_empty() || !clauses.trim().is_empty()),
        };
        if signature.result_type.is_empty() {
            return None;
        }
        let mut names = HashSet::new();
        for clause in clauses.split(',').filter(|_| !clauses.trim().is_empty()) {
            let (parameter, role) = clause.split_once(':')?;
            let (parameter, role) = (parameter.trim(), role.trim());
            let (stated, value_type) = match role.strip_prefix("#In") {
                Some(value_type) => (&mut signature.inputs, value_type.trim()),
                None => (&mut signature.outputs, role.strip_prefix("#Out")?.trim()),
            };
            if parameter.is_empty() || value_type.is_empty() || !names.insert(parameter) {
                return None;
            }
            stated.push(Clause {
                parameter,
                value_type,
            });
        }
        Some(signature)
    }

    pub(crate) fn outputs_match_result(&self, allow_multiple: bool) -> bool {
        match (self.result_type, self.outputs.as_slice()) {
            ("VoidType", [_]) => true,
            ("VoidType", [_, ..]) => allow_multiple,
            ("VoidType", []) | (_, [_, ..]) => false,
            (_, []) => true,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::{Clause, RelationSignature};

    #[test]
    fn a_signature_states_its_inputs_outputs_and_result() {
        let clause = |parameter, value_type| Clause {
            parameter,
            value_type,
        };
        assert_eq!(
            RelationSignature::parse("(#2_ : #Out Real,#1_ :  #In Length) : VoidType\n"),
            Some(RelationSignature {
                inputs: vec![clause("#1_", "Length")],
                outputs: vec![clause("#2_", "Real")],
                result_type: "VoidType",
                exact: true,
            })
        );
        let empty = RelationSignature::parse("() : Real").expect("no parameters");
        assert!(empty.inputs.is_empty() && empty.outputs.is_empty());
        for source in ["( ) : Real", "() :  Real", "() : Real "] {
            let blank = RelationSignature::parse(source).expect("a signature");
            assert_eq!((blank.result_type, blank.exact), ("Real", false));
        }
    }

    #[test]
    fn a_signature_refuses_repeated_names_and_absent_types() {
        for source in [
            "(#1_ : #In Real,#1_ : #In Real) : Real",
            "(#1_ : #In ) : Real",
            "( : #In Real) : Real",
            "(#1_ : Real) : Real",
            "(#1_ : #In Real) : ",
            "#1_ : #In Real) : Real",
        ] {
            assert_eq!(RelationSignature::parse(source), None, "{source}");
        }
    }
}
