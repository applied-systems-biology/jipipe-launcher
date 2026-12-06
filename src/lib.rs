//! Intentionally empty.
//!
//! This library target exists only so the package always has at least one
//! buildable target: without it, `cargo build` without a channel feature
//! would silently build nothing instead of failing in `build.rs` (work
//! item #5 - the default feature set must fail the build). All code lives
//! in the two channel binaries; do not add modules here.
