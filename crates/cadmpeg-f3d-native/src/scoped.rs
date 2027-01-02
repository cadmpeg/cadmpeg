//! Scoped threads that still work on `wasm32-unknown-unknown`.
//!
//! That target has no threads: `std::thread::scope`'s `spawn` panics there (a trap, in a
//! WebAssembly host), so the decoder would stop on every design with design history. Natively
//! this is `std::thread::scope`. On that target each spawned closure runs to completion when it
//! is spawned and `join` returns its result, so the same code gives the same answer on one
//! thread.
#![cfg_attr(not(test), deny(clippy::disallowed_methods, clippy::indexing_slicing))]

pub fn join<A: Send, B>(
    parallel: bool,
    left: impl FnOnce() -> A + Send,
    right: impl FnOnce() -> B,
) -> (A, B) {
    if !parallel {
        return (left(), right());
    }
    scope(|scope| {
        let first = scope.spawn(left);
        let second = right();
        (
            first
                .join()
                .unwrap_or_else(|error| std::panic::resume_unwind(error)),
            second,
        )
    })
}

#[cfg(not(all(target_arch = "wasm32", target_os = "unknown")))]
pub use std::thread::scope;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub use sequential::scope;

#[cfg(all(target_arch = "wasm32", target_os = "unknown"))]
pub mod sequential {
    use std::marker::PhantomData;

    pub struct Scope<'scope, 'env: 'scope> {
        scope: PhantomData<&'scope mut &'scope ()>,
        env: PhantomData<&'env mut &'env ()>,
    }

    pub struct ScopedJoinHandle<'scope, T> {
        result: std::thread::Result<T>,
        scope: PhantomData<&'scope ()>,
    }

    impl<'scope> Scope<'scope, '_> {
        pub fn spawn<F, T>(&'scope self, work: F) -> ScopedJoinHandle<'scope, T>
        where
            F: FnOnce() -> T + Send + 'scope,
            T: Send + 'scope,
        {
            let Self { scope: _, env: _ } = self;
            ScopedJoinHandle {
                result: Ok(work()),
                scope: PhantomData,
            }
        }
    }

    impl<T> ScopedJoinHandle<'_, T> {
        pub fn join(self) -> std::thread::Result<T> {
            self.result
        }
    }

    pub fn scope<'env, F, T>(body: F) -> T
    where
        F: for<'scope> FnOnce(&'scope Scope<'scope, 'env>) -> T,
    {
        body(&Scope {
            scope: PhantomData,
            env: PhantomData,
        })
    }
}
