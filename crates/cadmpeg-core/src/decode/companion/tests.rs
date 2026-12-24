// SPDX-License-Identifier: Apache-2.0

use super::{Companion, CompanionError, CompanionLoad, Companions};
use crate::decode::{DecodeArena, DecodeContext, DecodeDepth, DecodePolicy};

#[derive(Debug)]
struct Fixed {
    bytes: Vec<u8>,
}

impl Companions for Fixed {
    fn open(
        &self,
        anchor: Option<&str>,
        path: &str,
        max_bytes: u64,
    ) -> Result<Companion, CompanionError> {
        if crate::decode::u64_from_index(self.bytes.len()) > max_bytes {
            return Err(CompanionError::Unread("too long".to_owned()));
        }
        Ok(Companion {
            id: format!("{}|{path}", anchor.unwrap_or("input")),
            bytes: self.bytes.clone(),
        })
    }
}

#[test]
fn a_context_without_a_source_reports_the_file_unavailable() {
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design);
    assert!(matches!(
        ctx.open_companion(None, "other.usda"),
        Ok(CompanionLoad::Unavailable(_))
    ));
}

#[test]
fn an_opened_file_carries_its_identity_and_charges_the_input_budget() {
    let source = Fixed {
        bytes: vec![1, 2, 3],
    };
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_input_bytes = 5;
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design).with_companions(&source);
    let Ok(CompanionLoad::Loaded { id, view }) = ctx.open_companion(Some("a"), "b") else {
        panic!("the first file fits the budget");
    };
    assert_eq!(id, "a|b");
    assert_eq!(view.window(), [1, 2, 3]);
    assert!(matches!(
        ctx.open_companion(None, "b"),
        Ok(CompanionLoad::Unavailable(_))
    ));
}

#[derive(Debug)]
struct Located;

impl Companions for Located {
    fn open(&self, _: Option<&str>, _: &str, _: u64) -> Result<Companion, CompanionError> {
        Err(CompanionError::Unread("not read".to_owned()))
    }

    fn locate(&self, anchor: Option<&str>, path: &str) -> Result<String, CompanionError> {
        Ok(format!("{}|{path}", anchor.unwrap_or("input")))
    }
}

#[test]
fn a_located_file_carries_its_identity_and_charges_nothing() {
    let arena = DecodeArena::new();
    let mut policy = DecodePolicy::default();
    policy.limits.max_input_bytes = 0;
    let source = Located;
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design).with_companions(&source);
    assert_eq!(
        ctx.locate_companion(Some("omniverse://host/a.usd"), "./b.png"),
        Ok("omniverse://host/a.usd|./b.png".to_owned())
    );
    let fixed = Fixed { bytes: vec![1] };
    let ctx = DecodeContext::new(&arena, &policy, DecodeDepth::Design).with_companions(&fixed);
    assert!(ctx.locate_companion(None, "b.png").is_err());
    let bare = DecodeContext::new(&arena, &policy, DecodeDepth::Design);
    assert!(bare.locate_companion(None, "b.png").is_err());
}

#[derive(Debug, Default)]
struct Collected(std::cell::RefCell<Vec<u8>>);

impl crate::decode::Spool for Collected {
    fn restart(&self) {
        self.0.borrow_mut().clear();
    }

    fn append(&self, bytes: &[u8]) {
        self.0.borrow_mut().extend_from_slice(bytes);
    }
}

#[test]
fn work_in_a_lent_arena_opens_companions_and_renders_into_the_spool() {
    let source = Fixed { bytes: vec![4, 5] };
    let spool = Collected::default();
    let arena = DecodeArena::new();
    let ctx = DecodeContext::new(&arena, &DecodePolicy::default(), DecodeDepth::Design)
        .with_companions(&source)
        .with_spool(&spool);
    let temporary = DecodeArena::new();
    let opened = ctx.with_arena(&temporary, |local| {
        local
            .spool()
            .expect("the lent context keeps the spool")
            .append(b"{}");
        match local.open_companion(None, "part.bin") {
            Ok(CompanionLoad::Loaded { view, .. }) => view.window().to_vec(),
            _ => panic!("the lent context keeps the companions"),
        }
    });
    drop(temporary);
    assert_eq!(opened, [4, 5]);
    assert_eq!(*spool.0.borrow(), b"{}");
}
