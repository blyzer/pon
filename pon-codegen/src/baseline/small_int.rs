//! Inline paths for small ints, for the optimizing tier.
//!
//! Every value stays in one of the forms that the baseline uses. Each path
//! tests its operands, and calls the baseline's helper if they are not both
//! small ints or if the result does not fit. So there is no second copy of a
//! value to keep up to date, and no other version of the function to continue
//! in.
//!
//! A small int `n` is the word `2 * n + 1` (see `pon_runtime::tag`).

use std::collections::HashSet;

use cranelift_codegen::ir::{self, BlockArg, FuncRef, InstBuilder, condcodes::IntCC};
use cranelift_frontend::FunctionBuilder;
use pon_ir::ir::{BinOp, Block, CmpOp, Function, InstKind, Terminator, UnOp, Value as IrValue};
use pon_runtime::tag::TAG_INT_BIT;

use super::{CodegenError, HelperFuncRefs, LowerState, compare, control};
use crate::operands::{inst_operands, terminator_operands};

const TAG: i64 = TAG_INT_BIT as i64;

/// Where an inline path and its helper call come together.
struct Paths {
	slow: ir::Block,
	done: ir::Block,
}

impl Paths {
	fn new(builder: &mut FunctionBuilder<'_>, result: ir::Type) -> Self {
		let paths = Self { slow: builder.create_block(), done: builder.create_block() };
		builder.set_cold_block(paths.slow);
		builder.append_block_param(paths.done, result);
		paths
	}

	/// Goes on inline with the tagged forms of `operands` if they all have one.
	fn small<const N: usize>(
		&self,
		builder: &mut FunctionBuilder<'_>,
		small_int: FuncRef,
		operands: [ir::Value; N],
	) -> [ir::Value; N] {
		let boxed = builder.create_block();
		builder.set_cold_block(boxed);
		let inline = builder.create_block();
		for operand in operands {
			let ty = builder.func.dfg.value_type(operand);
			builder.append_block_param(inline, ty);
		}
		let args = operands.map(BlockArg::Value);
		let tagged = all_tagged(builder, operands);
		builder.ins().brif(tagged, inline, &args, boxed, &[]);

		builder.switch_to_block(boxed);
		builder.seal_block(boxed);
		let operands = operands.map(|operand| small_form(builder, small_int, operand));
		let args = operands.map(BlockArg::Value);
		let tagged = all_tagged(builder, operands);
		builder.ins().brif(tagged, inline, &args, self.slow, &[]);

		builder.switch_to_block(inline);
		builder.seal_block(inline);
		core::array::from_fn(|index| builder.block_params(inline)[index])
	}

	/// Goes on inline if `cond` holds, and calls the helper otherwise.
	fn require(&self, builder: &mut FunctionBuilder<'_>, cond: ir::Value) {
		let inline = builder.create_block();
		builder.ins().brif(cond, inline, &[], self.slow, &[]);
		builder.switch_to_block(inline);
		builder.seal_block(inline);
	}

	/// Ends the inline path with `value` and fills in the helper call.
	fn finish(
		self,
		builder: &mut FunctionBuilder<'_>,
		value: ir::Value,
		helper: impl FnOnce(&mut FunctionBuilder<'_>) -> Result<ir::Value, CodegenError>,
	) -> Result<ir::Value, CodegenError> {
		builder.ins().jump(self.done, &[BlockArg::Value(value)]);
		builder.switch_to_block(self.slow);
		builder.seal_block(self.slow);
		let value = helper(builder)?;
		builder.ins().jump(self.done, &[BlockArg::Value(value)]);
		builder.switch_to_block(self.done);
		builder.seal_block(self.done);
		Ok(builder.block_params(self.done)[0])
	}
}

/// Nonzero if every value is a tagged int.
fn all_tagged<const N: usize>(
	builder: &mut FunctionBuilder<'_>,
	values: [ir::Value; N],
) -> ir::Value {
	let mut bits = values[0];
	for value in &values[1..] {
		bits = builder.ins().band(bits, *value);
	}
	builder.ins().band_imm(bits, TAG)
}

/// The tagged form of an int, or zero for anything else.
fn small_form(
	builder: &mut FunctionBuilder<'_>,
	small_int: FuncRef,
	value: ir::Value,
) -> ir::Value {
	let call = builder.ins().call(small_int, &[value]);
	builder.func.dfg.inst_results(call)[0]
}

/// Loads a local that may be unbound, for which `load_local` raises.
pub(super) fn lower_load_local(
	builder: &mut FunctionBuilder<'_>,
	load_local: FuncRef,
	value: ir::Value,
	ptr_ty: ir::Type,
	exception_exit: ir::Block,
) -> ir::Value {
	let unbound = builder.create_block();
	builder.set_cold_block(unbound);
	let bound = builder.create_block();
	builder.ins().brif(value, bound, &[], unbound, &[]);
	builder.switch_to_block(unbound);
	builder.seal_block(unbound);
	super::call_pyobject_helper(builder, load_local, &[value], ptr_ty, exception_exit);
	builder.ins().jump(bound, &[]);
	builder.switch_to_block(bound);
	builder.seal_block(bound);
	value
}

/// Whether two objects are the same, given whether their words are. An int can
/// have a tagged form and any number of boxed ones.
pub(super) fn lower_same(
	builder: &mut FunctionBuilder<'_>,
	small_int: FuncRef,
	equal: ir::Value,
	lhs: ir::Value,
	rhs: ir::Value,
) -> ir::Value {
	let differ = builder.create_block();
	let done = builder.create_block();
	builder.append_block_param(done, ir::types::I8);
	builder
		.ins()
		.brif(equal, done, &[BlockArg::Value(equal)], differ, &[]);
	builder.switch_to_block(differ);
	builder.seal_block(differ);
	let lhs = small_form(builder, small_int, lhs);
	let rhs = small_form(builder, small_int, rhs);
	let is_int = builder.ins().icmp_imm(IntCC::NotEqual, lhs, 0);
	let equal = builder.ins().icmp(IntCC::Equal, lhs, rhs);
	let same = builder.ins().band(is_int, equal);
	builder.ins().jump(done, &[BlockArg::Value(same)]);
	builder.switch_to_block(done);
	builder.seal_block(done);
	builder.block_params(done)[0]
}

/// Lowers a binary operation, in place or not. Operations without an inline
/// path only call `helper`.
pub(super) fn lower_binary(
	builder: &mut FunctionBuilder<'_>,
	helpers: &HelperFuncRefs,
	state: &LowerState,
	op: BinOp,
	lhs: IrValue,
	rhs: IrValue,
	ptr_ty: ir::Type,
	exception_exit: ir::Block,
	helper: impl FnOnce(&mut FunctionBuilder<'_>) -> Result<ir::Value, CodegenError>,
) -> Result<ir::Value, CodegenError> {
	let inline = matches!(
		op,
		BinOp::Add
			| BinOp::Sub
			| BinOp::Mul
			| BinOp::FloorDiv
			| BinOp::Mod
			| BinOp::And
			| BinOp::Or
			| BinOp::Xor
			| BinOp::RShift
	);
	if !inline || ptr_ty != ir::types::I64 {
		return helper(builder);
	}
	let lhs = state.value(lhs)?;
	let rhs = state.value(rhs)?;
	let paths = Paths::new(builder, ptr_ty);
	let [lhs, rhs] = paths.small(builder, helpers.small_int, [lhs, rhs]);
	let value = match op {
		BinOp::Add => {
			let double = builder.ins().band_imm(lhs, !TAG);
			let (value, overflow) = builder.ins().sadd_overflow(double, rhs);
			fits(builder, &paths, overflow);
			value
		},
		BinOp::Sub => {
			let double = builder.ins().band_imm(rhs, !TAG);
			let (value, overflow) = builder.ins().ssub_overflow(lhs, double);
			fits(builder, &paths, overflow);
			value
		},
		BinOp::Mul => {
			let double = builder.ins().band_imm(lhs, !TAG);
			let factor = builder.ins().sshr_imm(rhs, 1);
			let (value, overflow) = builder.ins().smul_overflow(double, factor);
			fits(builder, &paths, overflow);
			builder.ins().bor_imm(value, TAG)
		},
		BinOp::FloorDiv | BinOp::Mod => {
			let dividend = builder.ins().sshr_imm(lhs, 1);
			let divisor = builder.ins().sshr_imm(rhs, 1);
			// Zero is an error, and dividing the smallest int by -1 does not fit.
			let above = builder.ins().icmp_imm(IntCC::SignedGreaterThan, divisor, 0);
			let below = builder.ins().icmp_imm(IntCC::SignedLessThan, divisor, -1);
			let usual = builder.ins().bor(above, below);
			paths.require(builder, usual);
			let quotient = builder.ins().sdiv(dividend, divisor);
			let product = builder.ins().imul(quotient, divisor);
			let remainder = builder.ins().isub(dividend, product);
			// The machine rounds towards zero, and Python rounds down.
			let inexact = builder.ins().icmp_imm(IntCC::NotEqual, remainder, 0);
			let signs = builder.ins().bxor(remainder, divisor);
			let differ = builder.ins().icmp_imm(IntCC::SignedLessThan, signs, 0);
			let round = builder.ins().band(inexact, differ);
			let value = if op == BinOp::FloorDiv {
				let lower = builder.ins().iadd_imm(quotient, -1);
				builder.ins().select(round, lower, quotient)
			} else {
				let raised = builder.ins().iadd(remainder, divisor);
				builder.ins().select(round, raised, remainder)
			};
			let double = builder.ins().ishl_imm(value, 1);
			builder.ins().bor_imm(double, TAG)
		},
		BinOp::And => builder.ins().band(lhs, rhs),
		BinOp::Or => builder.ins().bor(lhs, rhs),
		BinOp::Xor => {
			let value = builder.ins().bxor(lhs, rhs);
			builder.ins().bor_imm(value, TAG)
		},
		_ => {
			let count = builder.ins().sshr_imm(rhs, 1);
			let in_word = builder.ins().icmp_imm(IntCC::UnsignedLessThan, count, 64);
			paths.require(builder, in_word);
			let value = builder.ins().sshr_imm(lhs, 1);
			let value = builder.ins().sshr(value, count);
			let double = builder.ins().ishl_imm(value, 1);
			builder.ins().bor_imm(double, TAG)
		},
	};
	let value = result(builder, helpers, state, value, exception_exit);
	paths.finish(builder, value, helper)
}

/// Gives a tagged result the form that its readers expect.
fn result(
	builder: &mut FunctionBuilder<'_>,
	helpers: &HelperFuncRefs,
	state: &LowerState,
	value: ir::Value,
	exception_exit: ir::Block,
) -> ir::Value {
	if state.number_value {
		return value;
	}
	let ptr_ty = builder.func.dfg.value_type(value);
	let value = builder.ins().sshr_imm(value, 1);
	super::call_pyobject_helper(builder, helpers.const_int, &[value], ptr_ty, exception_exit)
}

fn fits(builder: &mut FunctionBuilder<'_>, paths: &Paths, overflow: ir::Value) {
	let fits = builder.ins().icmp_imm(IntCC::Equal, overflow, 0);
	paths.require(builder, fits);
}

/// Lowers `-`, `+` or `~`.
pub(super) fn lower_unary(
	builder: &mut FunctionBuilder<'_>,
	helpers: &HelperFuncRefs,
	state: &LowerState,
	op: UnOp,
	operand: IrValue,
	ptr_ty: ir::Type,
	exception_exit: ir::Block,
	helper: impl FnOnce(&mut FunctionBuilder<'_>) -> Result<ir::Value, CodegenError>,
) -> Result<ir::Value, CodegenError> {
	if !matches!(op, UnOp::Neg | UnOp::Pos | UnOp::Invert) || ptr_ty != ir::types::I64 {
		return helper(builder);
	}
	let operand = state.value(operand)?;
	let paths = Paths::new(builder, ptr_ty);
	let [operand] = paths.small(builder, helpers.small_int, [operand]);
	let value = match op {
		// 2 - (2n + 1) = 2(-n) + 1
		UnOp::Neg => {
			let two = builder.ins().iconst(ptr_ty, 2);
			let (value, overflow) = builder.ins().ssub_overflow(two, operand);
			fits(builder, &paths, overflow);
			value
		},
		// -(2n + 1) = 2(-n - 1) + 1
		UnOp::Invert => builder.ins().ineg(operand),
		_ => operand,
	};
	let value = result(builder, helpers, state, value, exception_exit);
	paths.finish(builder, value, helper)
}

/// Compares two small ints. Their words have the same order as their values.
fn compare_words(
	builder: &mut FunctionBuilder<'_>,
	op: CmpOp,
	lhs: ir::Value,
	rhs: ir::Value,
) -> Option<ir::Value> {
	let condition = match op {
		CmpOp::Eq => IntCC::Equal,
		CmpOp::Ne => IntCC::NotEqual,
		CmpOp::Lt => IntCC::SignedLessThan,
		CmpOp::Le => IntCC::SignedLessThanOrEqual,
		CmpOp::Gt => IntCC::SignedGreaterThan,
		CmpOp::Ge => IntCC::SignedGreaterThanOrEqual,
		_ => return None,
	};
	Some(builder.ins().icmp(condition, lhs, rhs))
}

/// Lowers a comparison whose result is an object.
#[allow(clippy::too_many_arguments)]
pub(super) fn lower_compare(
	builder: &mut FunctionBuilder<'_>,
	helpers: &HelperFuncRefs,
	state: &LowerState,
	op: CmpOp,
	lhs: IrValue,
	rhs: IrValue,
	ptr_ty: ir::Type,
	exception_exit: ir::Block,
) -> Result<ir::Value, CodegenError> {
	let left = state.value(lhs)?;
	let right = state.value(rhs)?;
	let paths = Paths::new(builder, ptr_ty);
	let [left, right] = paths.small(builder, helpers.small_int, [left, right]);
	let held =
		compare_words(builder, op, left, right).ok_or(CodegenError::Unsupported("comparison op"))?;
	let value = compare::box_bool_i32(builder, helpers.const_bool, held, ptr_ty, exception_exit);
	paths.finish(builder, value, |builder| {
		compare::lower_compare_op(
			builder,
			helpers.rich_compare,
			state,
			op,
			lhs,
			rhs,
			ptr_ty,
			exception_exit,
		)
	})
}

/// Lowers a comparison to whether it held, without making an object for it.
#[allow(clippy::too_many_arguments)]
pub(super) fn lower_compare_truth(
	builder: &mut FunctionBuilder<'_>,
	helpers: &HelperFuncRefs,
	state: &LowerState,
	op: CmpOp,
	lhs: IrValue,
	rhs: IrValue,
	ptr_ty: ir::Type,
	exception_exit: ir::Block,
) -> Result<ir::Value, CodegenError> {
	let left = state.value(lhs)?;
	let right = state.value(rhs)?;
	let paths = Paths::new(builder, ir::types::I8);
	let [left, right] = paths.small(builder, helpers.small_int, [left, right]);
	let held =
		compare_words(builder, op, left, right).ok_or(CodegenError::Unsupported("comparison op"))?;
	paths.finish(builder, held, |builder| {
		let result = compare::lower_compare_op(
			builder,
			helpers.rich_compare,
			state,
			op,
			lhs,
			rhs,
			ptr_ty,
			exception_exit,
		)?;
		Ok(control::call_is_true(builder, helpers.is_true, result, exception_exit))
	})
}

/// Lowers the truth of a value.
pub(super) fn lower_truth(
	builder: &mut FunctionBuilder<'_>,
	is_true: FuncRef,
	value: ir::Value,
	exception_exit: ir::Block,
) -> Result<ir::Value, CodegenError> {
	let paths = Paths::new(builder, ir::types::I8);
	let small = builder.ins().band_imm(value, TAG);
	paths.require(builder, small);
	let truth = builder.ins().icmp_imm(IntCC::NotEqual, value, TAG);
	paths.finish(builder, truth, |builder| {
		Ok(control::call_is_true(builder, is_true, value, exception_exit))
	})
}

/// The comparison at the end of `block` that nothing but its branch reads.
pub(super) fn branch_compare(function: &Function, block: &Block, enabled: bool) -> Option<IrValue> {
	let (Terminator::Branch { cond, .. } | Terminator::CondBranch { cond, .. }) = block.term else {
		return None;
	};
	let last = block.insts.last()?;
	if !enabled || last.result != cond || !matches!(last.kind, InstKind::Compare { .. }) {
		return None;
	}
	let reads = function
		.blocks
		.iter()
		.flat_map(|block| {
			let insts = block
				.insts
				.iter()
				.flat_map(|inst| inst_operands(&inst.kind));
			insts.chain(terminator_operands(&block.term))
		})
		.filter(|value| *value == cond)
		.count();
	(reads == 1).then_some(cond)
}

/// The results of loads and number operations that only number operations,
/// `is`, branches and assignments to locals read.
///
/// These can be tagged ints. For everything else, inline paths give what the
/// baseline would, which is a boxed int: some native functions still expect
/// that. A local can hold either, and is boxed when it is loaded for them.
pub(super) fn number_values(function: &Function) -> HashSet<IrValue> {
	let insts = || function.blocks.iter().flat_map(|block| &block.insts);
	let is_number = |kind: &InstKind| {
		matches!(
			kind,
			InstKind::BinaryOp { .. } | InstKind::InplaceOp { .. } | InstKind::UnaryOp { .. }
		)
	};
	let mut values: HashSet<_> = insts()
		.filter(|inst| is_number(&inst.kind) || matches!(inst.kind, InstKind::LoadLocal(_)))
		.map(|inst| inst.result)
		.collect();
	for inst in insts() {
		let reads_tagged = is_number(&inst.kind)
			|| matches!(
				inst.kind,
				InstKind::Compare { .. }
					| InstKind::Is { .. }
					| InstKind::BoolTest { .. }
					| InstKind::StoreLocal(..)
			);
		if !reads_tagged {
			for value in inst_operands(&inst.kind) {
				values.remove(&value);
			}
		}
	}
	for block in &function.blocks {
		if !matches!(block.term, Terminator::Branch { .. } | Terminator::CondBranch { .. }) {
			for value in terminator_operands(&block.term) {
				values.remove(&value);
			}
		}
	}
	values
}
