//! The SSA values that instructions and terminators read.

use pon_ir::ir::{FStrPart, InstKind, TStrPart, Terminator, Value as IrValue};

/// Return all SSA operands read by an instruction kind.
#[must_use]
pub fn inst_operands(kind: &InstKind) -> Vec<IrValue> {
	let mut operands = Vec::new();
	push_inst_operands(kind, &mut operands);
	operands
}

/// Return all SSA operands read by a terminator.
#[must_use]
pub fn terminator_operands(term: &Terminator) -> Vec<IrValue> {
	let mut operands = Vec::new();
	match term {
		Terminator::Return(value)
		| Terminator::Branch { cond: value, .. }
		| Terminator::CondBranch { cond: value, .. }
		| Terminator::ForLoop { iter: value, .. }
		| Terminator::Suspend { val: value, .. } => operands.push(*value),
		Terminator::Jump(_) | Terminator::RaiseTerm | Terminator::Unreachable => {},
		_ => {},
	}
	operands
}

fn push_inst_operands(kind: &InstKind, operands: &mut Vec<IrValue>) {
	match kind {
		InstKind::Const(_)
		| InstKind::ConstRef(_)
		| InstKind::LoadLocal(_)
		| InstKind::LoadGlobal(_)
		| InstKind::LoadName(_)
		| InstKind::LoadCell(_)
		| InstKind::LoadClosure(_)
		| InstKind::LoadBuiltin(_)
		| InstKind::MakeCell(_)
		| InstKind::SetupAnnotations
		| InstKind::LoadBuildClass => {},
		InstKind::BuildTuple { elts }
		| InstKind::BuildList { elts }
		| InstKind::BuildSet { elts } => {
			operands.extend(elts.iter().copied());
		},
		InstKind::BuildString { parts } => push_fstring_operands(parts, operands),
		InstKind::BuildSlice { lower, upper, step } => {
			operands.push(*lower);
			operands.push(*upper);
			operands.push(*step);
		},
		InstKind::BuildMap { pairs } => {
			for (key, value) in pairs {
				operands.push(*key);
				operands.push(*value);
			}
		},
		InstKind::BuildTemplate { parts } => push_tstring_operands(parts, operands),
		InstKind::ListAppend { list, item }
		| InstKind::SetAdd { set: list, item }
		| InstKind::DictMerge { map: list, other: item }
		| InstKind::DictMergeUnique { map: list, other: item }
		| InstKind::Compare { lhs: list, rhs: item, .. }
		| InstKind::Contains { item: list, container: item, .. }
		| InstKind::Is { lhs: list, rhs: item, .. }
		| InstKind::SubscriptGet { obj: list, index: item }
		| InstKind::MapInsert { map: list, key: item, val: _ } => {
			operands.push(*list);
			operands.push(*item);
			if let InstKind::MapInsert { val, .. } = kind {
				operands.push(*val);
			}
		},
		InstKind::ListExtend { list, iter } | InstKind::SetUpdate { set: list, iter } => {
			operands.push(*list);
			operands.push(*iter);
		},
		InstKind::ListToTuple { list } => operands.push(*list),
		InstKind::StoreLocal(_, value)
		| InstKind::StoreGlobal(_, value)
		| InstKind::StoreName(_, value)
		| InstKind::StoreCell(_, value)
		| InstKind::BoolTest { val: value }
		| InstKind::Not { val: value }
		| InstKind::GetIter { iterable: value }
		| InstKind::GetAIter { iterable: value }
		| InstKind::ForNext { iter: value }
		| InstKind::UnpackSeq { val: value, .. }
		| InstKind::Yield { val: value }
		| InstKind::YieldFrom { iter: value }
		| InstKind::Await { awaitable: value }
		| InstKind::GenDelegateStep { delegate: value }
		| InstKind::MatchExc { exc_type: value }
		| InstKind::CheckExcStar { exc_types: value }
		| InstKind::ExcStarMatch { exc_types: value }
		| InstKind::MatchSequence { subj: value }
		| InstKind::MatchMapping { subj: value }
		| InstKind::GetLen { subj: value }
		| InstKind::ImportFrom { module: value, .. }
		| InstKind::ImportStar { module: value } => operands.push(*value),
		InstKind::BinaryOp { lhs, rhs, .. } | InstKind::InplaceOp { lhs, rhs, .. } => {
			operands.push(*lhs);
			operands.push(*rhs);
		},
		InstKind::UnaryOp { operand, .. } => operands.push(*operand),
		InstKind::StoreAttr { obj, val, .. } => {
			operands.push(*obj);
			operands.push(*val);
		},
		InstKind::LoadAttr { obj, .. }
		| InstKind::DeleteAttr { obj, .. }
		| InstKind::LoadMethod { obj, .. } => {
			operands.push(*obj);
		},
		InstKind::SubscriptSet { obj, index, val } => {
			operands.push(*obj);
			operands.push(*index);
			operands.push(*val);
		},
		InstKind::SubscriptDel { obj, index } => {
			operands.push(*obj);
			operands.push(*index);
		},
		InstKind::Call { callee, args } | InstKind::CallMethod { recv_pair: callee, args } => {
			operands.push(*callee);
			operands.extend(args.iter().copied());
		},
		InstKind::CallEx { callee, args, star, kwargs, dstar } => {
			operands.push(*callee);
			operands.extend(args.iter().copied());
			push_optional_operand(operands, *star);
			operands.extend(kwargs.iter().map(|(_, value)| *value));
			push_optional_operand(operands, *dstar);
		},
		InstKind::UnpackEx { val, .. } => operands.push(*val),
		InstKind::Raise { exc, cause } => {
			push_optional_operand(operands, *exc);
			push_optional_operand(operands, *cause);
		},
		InstKind::Reraise
		| InstKind::PushExcInfo { .. }
		| InstKind::PopExcInfo
		| InstKind::GetCurrentExc => {},
		InstKind::ExcStarEnter
		| InstKind::ExcStarBodyOk
		| InstKind::ExcStarBodyRaised
		| InstKind::ExcStarFinish => {},
		InstKind::BuildExcGroup { excs } | InstKind::MatchKeys { keys: excs, .. } => {
			if let InstKind::MatchKeys { subj, .. } = kind {
				operands.push(*subj);
			}
			operands.extend(excs.iter().copied());
		},
		InstKind::MatchClass { subj, cls, .. } => {
			operands.push(*subj);
			operands.push(*cls);
		},
		InstKind::MatchLenGe { subj, .. } => operands.push(*subj),
		InstKind::ImportName { .. } => {},
		InstKind::BuildClass {
			body: _,
			name: _,
			bases,
			bases_seq,
			keywords,
			dstar,
			decorators,
			closure: _,
		} => {
			operands.extend(bases.iter().copied());
			operands.extend(bases_seq.iter().copied());
			operands.extend(keywords.iter().map(|(_, value)| *value));
			operands.extend(dstar.iter().copied());
			operands.extend(decorators.iter().copied());
		},
		InstKind::MakeFunction { .. } => {},
		InstKind::MakeFunctionFull { defaults, kwdefaults, closure: _, annotations, .. } => {
			operands.extend(defaults.iter().copied());
			operands.extend(kwdefaults.iter().map(|(_, value)| *value));
			operands.extend(annotations.iter().map(|(_, value)| *value));
		},
		InstKind::DeleteLocal(_)
		| InstKind::DeleteGlobal(_)
		| InstKind::DeleteName(_)
		| InstKind::DeleteCell(_) => {},
		_ => {},
	}
}

fn push_optional_operand(operands: &mut Vec<IrValue>, value: Option<IrValue>) {
	if let Some(value) = value {
		operands.push(value);
	}
}

fn push_fstring_operands(parts: &[FStrPart], operands: &mut Vec<IrValue>) {
	for part in parts {
		if let FStrPart::Interp { value, format_spec, .. } = part {
			operands.push(*value);
			push_optional_operand(operands, *format_spec);
		}
	}
}

fn push_tstring_operands(parts: &[TStrPart], operands: &mut Vec<IrValue>) {
	for part in parts {
		if let TStrPart::Interp { value, format_spec, .. } = part {
			operands.push(*value);
			push_optional_operand(operands, *format_spec);
		}
	}
}
