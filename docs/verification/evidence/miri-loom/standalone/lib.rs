// Needs loom-switch-feedback.patch and loom-extract-signal.patch in the tree.
#![allow(dead_code)]
#[path = "../../../../../pon-runtime/src/feedback.rs"]
pub mod feedback;
#[path = "../../../../../pon-runtime/src/native/pending.rs"]
pub mod pending;
