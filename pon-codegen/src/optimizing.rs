//! The optimizing tier: the baseline lowering with inline paths for small ints.
//!
//! Both tiers share one lowering and one form for every value, so they differ
//! in speed only. The paths are in `baseline::small_int`.

use pon_ir::ir::{Function, InstKind, Terminator};

/// Whether the optimizing tier has an inline path for anything in `function`.
///
/// Generators and coroutines stay on the baseline, because a suspended one
/// continues in the code that it started in.
#[must_use]
pub fn can_optimize(function: &Function) -> bool {
	!function.is_generator
		&& function.blocks.iter().any(|block| {
			matches!(block.term, Terminator::Branch { .. } | Terminator::CondBranch { .. })
				|| block.insts.iter().any(|inst| {
					matches!(
						inst.kind,
						InstKind::BinaryOp { .. }
							| InstKind::InplaceOp { .. }
							| InstKind::UnaryOp { .. }
							| InstKind::Compare { .. }
					)
				})
		})
}
