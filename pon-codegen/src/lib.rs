//!Cranelift codegen support for Pon.
//!This crate publishes shared ISA configuration, stable runtime helper
//!imports, Phase-B helper signatures, and baseline IR lowering.

use cranelift_codegen::{Context, ir::AbiParam};
use cranelift_frontend::FunctionBuilderContext;
use cranelift_module::{FuncId, Linkage, Module as ClifModule, ModuleError};
use pon_ir::ir::Module as IrModule;

use crate::{
	baseline::{CodegenError, NameMap, compile_function as compile_baseline_function},
	helpers::declare_helpers,
};

/// Stable exported symbol for the zero-argument AoT module wrapper.
pub const AOT_MODULE_MAIN: &str = "pon_module_main";

/// Object-defined AoT hook that seeds runtime name ids before runtime startup.
pub const AOT_INIT_NAMES: &str = "pon_aot_init_names";

/// Runtime helper imported by the AoT name-id seed hook.
pub const AOT_INTERN_NAME: &str = "pon_aot_intern_name";

/// Generated-code safepoint helper.
pub const FT_SAFEPOINT_POLL: &str = "pon_safepoint_poll";

/// The poll at a loop back-edge: [`FT_SAFEPOINT_POLL`], plus an automatic
/// garbage collection when one is due.
pub const FT_LOOP_POLL: &str = "pon_loop_poll";

/// Generated-code write-barrier helper.
pub const FT_GC_WRITE_BARRIER: &str = "pon_gc_write_barrier";

/// Generated-code write-barrier helper for a run of consecutive slots.
pub const FT_GC_WRITE_BARRIER_RANGE: &str = "pon_gc_write_barrier_range";

/// Generated-code stop-request query helper.
pub const FT_GC_STOP_REQUESTED: &str = "pon_gc_stop_requested";

/// Local symbol for the real boxed top-level AoT body.
const AOT_MODULE_BODY: &str = "__pon_module_body";

/// Code-generation consumer mode.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum CompileMode {
	/// JIT mode keeps every lowered IR function local and addressable by
	/// `FuncId`.
	Jit,
	/// AoT mode gives the IR module's top-level body a stable local symbol so
	/// the object backend can export a zero-argument [`AOT_MODULE_MAIN`]
	/// wrapper.
	Aot,
}

/// Declare, lower, and define every function in `ir_module` into `module`.
///
/// This is the public module-agnostic cutover point for the existing baseline
/// lowering: JIT callers may keep using their historical path, while AoT
/// callers can reuse the returned `FuncId`s to wrap the top-level body with the
/// process entry ABI expected by the runtime.
pub fn compile_ir_module<M: ClifModule>(
	module: &mut M,
	ir_module: &IrModule,
	mode: CompileMode,
	ctx: &mut Context,
	fctx: &mut FunctionBuilderContext,
) -> Result<Vec<FuncId>, CodegenError> {
	let helpers = declare_helpers(module)?;
	let func_ids = declare_ir_functions(module, ir_module, mode)?;
	let names = NameMap::from_ir_module(ir_module);
	let entry_arg_counts = baseline::entry_arg_counts(ir_module);

	for (index, function) in ir_module.functions.iter().enumerate() {
		compile_baseline_function(
			module,
			&helpers,
			&func_ids,
			&ir_module.functions,
			&names,
			function,
			entry_arg_counts[index],
			ctx,
			fctx,
			// AoT executables have no map-registration path yet; their
			// frames stay on the conservative scan (see baseline::
			// declare_gc_values).
			mode == CompileMode::Jit,
		)?;
		module.define_function(func_ids[index], ctx)?;
	}

	Ok(func_ids)
}

/// Whether the optimizing tier may compile anything: only if `PON_OPTIMIZE` is
/// set to something other than `0`.
///
/// It is off by default because it is known to change what programs do: it
/// can lose assignments, run them twice, and turn `bool` results into `int`.
#[must_use]
pub fn optimizing_tier_enabled() -> bool {
	static ENABLED: std::sync::LazyLock<bool> = std::sync::LazyLock::new(|| {
		std::env::var_os("PON_OPTIMIZE").is_some_and(|value| !value.is_empty() && value != "0")
	});
	*ENABLED
}

/// Compile typed IR through the Phase-D optimizing entry point.
///
/// Functions with a typed region that the optimizing lowerer can currently
/// handle are emitted through the unboxed fast-path compiler.  Everything else
/// is lowered by the baseline boxed compiler, preserving tier-0 semantics for
/// functions that have no safe typed region yet.
pub fn compile_optimized_ir_module<M: ClifModule>(
	module: &mut M,
	ir_module: &IrModule,
	mode: CompileMode,
	ctx: &mut Context,
	fctx: &mut FunctionBuilderContext,
) -> Result<Vec<FuncId>, CodegenError> {
	let helpers = declare_helpers(module)?;
	let func_ids = declare_ir_functions(module, ir_module, mode)?;
	let names = NameMap::from_ir_module(ir_module);
	let entry_arg_counts = baseline::entry_arg_counts(ir_module);

	for (index, function) in ir_module.functions.iter().enumerate() {
		match optimizing::plan_function(function).filter(optimizing::can_compile_plan) {
			Some(plan) => optimizing::compile_function(
				module, &helpers, &func_ids, &names, function, &plan, ctx, fctx,
			)?,
			None => compile_baseline_function(
				module,
				&helpers,
				&func_ids,
				&ir_module.functions,
				&names,
				function,
				entry_arg_counts[index],
				ctx,
				fctx,
				mode == CompileMode::Jit,
			)?,
		}
		module.define_function(func_ids[index], ctx)?;
	}

	Ok(func_ids)
}

fn declare_ir_functions<M: ClifModule>(
	module: &mut M,
	ir_module: &IrModule,
	mode: CompileMode,
) -> Result<Vec<FuncId>, ModuleError> {
	let mut sig = module.make_signature();
	let ptr_ty = module.target_config().pointer_type();
	sig.params.push(AbiParam::new(ptr_ty));
	sig.params.push(AbiParam::new(ptr_ty));
	sig.returns.push(AbiParam::new(ptr_ty));

	ir_module
		.functions
		.iter()
		.enumerate()
		.map(|(index, _function)| {
			let is_main = index == ir_module.main.0 as usize;
			let (symbol, linkage) = match (mode, is_main) {
				(CompileMode::Aot, true) => (AOT_MODULE_BODY.to_owned(), Linkage::Local),
				_ => (format!("__pon_fn_{index}"), Linkage::Local),
			};
			module.declare_function(&symbol, linkage, &sig)
		})
		.collect()
}

/// Ruff-AST annotation reader and opt-only annotation scrubber.
pub mod annotations;
/// Baseline Cranelift lowering for boxed Python IR with Phase-B family hubs.
pub mod baseline;
/// Runtime helper import declaration and Phase-B signature metadata.
pub mod helpers;
/// Local typed metadata inference for Phase-D AoT.
pub mod infer;
/// Shared Cranelift ISA and flag construction helpers.
pub mod isa;
/// Phase-D optimizing codegen planning and cold-twin lowering skeleton.
pub mod optimizing;
/// Typed-region discovery for future optimizing-tier entry points.
pub mod region;

pub use annotations::{
	AnnotationSource, FunctionAnnotations, LocalAnnotation, ModuleAnnotations,
	read_module_annotations, strip_annotations_for_lowering,
};
pub use infer::infer_module_types;
pub use optimizing::{
	ColdCallSite, ColdTwinPlan, EntryGuard, FastPathPlan, GuardFailure, LoweringStep,
	OptimizingPlan, StackMapDecl, lowering_steps, plan_function, plan_region,
};
pub use region::{
	RegionExit, RegionExitKind, TypedInput, TypedRegion, TypedValue, find_maximal_typed_region,
	inst_operands, inst_unboxed_type, is_fast_path_kind, terminator_operands,
};

#[cfg(test)]
mod tests {
	use cranelift_codegen::{binemit::Reloc, control::ControlPlane, ir::Signature, isa::TargetIsa};
	use cranelift_frontend::FunctionBuilderContext;
	use cranelift_module::{
		DataDescription, DataId, Module, ModuleDeclarations, ModuleReloc, ModuleResult,
		default_libcall_names,
	};
	use pon_ir::{
		ir::{
			Block, BlockId, Function, FunctionId, Inst, InstKind, LocalId, Module as IrModule,
			Terminator, Value,
		},
		types::Type,
	};
	use pon_runtime::abi::HELPERS;

	use super::*;

	fn jit_module() -> cranelift_jit::JITModule {
		let isa = crate::isa::make_isa(crate::isa::OptLevel::None, false);
		let mut builder = cranelift_jit::JITBuilder::with_isa(isa, default_libcall_names());
		for helper in HELPERS {
			builder.symbol(helper.symbol, helper.address.cast::<u8>());
		}
		builder.symbol(
			pon_runtime::abi::CURRENT_LINE_SYMBOL,
			pon_runtime::abi::current_line_cell_address(),
		);
		register_threading_symbols(&mut builder);
		cranelift_jit::JITModule::new(builder)
	}

	fn register_threading_symbols(builder: &mut cranelift_jit::JITBuilder) {
		unsafe extern "C" fn safepoint_poll() -> i32 {
			0
		}
		unsafe extern "C" fn write_barrier(
			_slot: *mut *mut pon_runtime::object::PyObject,
			_new: *mut pon_runtime::object::PyObject,
		) {
		}
		unsafe extern "C" fn stop_requested() -> bool {
			false
		}

		builder.symbol(FT_SAFEPOINT_POLL, safepoint_poll as *const u8);
		builder.symbol(FT_LOOP_POLL, safepoint_poll as *const u8);
		builder.symbol(FT_GC_WRITE_BARRIER, write_barrier as *const u8);
		builder.symbol(FT_GC_STOP_REQUESTED, stop_requested as *const u8);
	}

	fn optimizable_load_local_module() -> IrModule {
		IrModule {
			functions: vec![Function {
				name:               "typed_arg".to_owned(),
				arity:              1,
				is_coroutine:       false,
				is_generator:       false,
				is_async_generator: false,
				params:             Default::default(),
				n_locals:           1,
				blocks:             vec![Block {
					id:    BlockId(0),
					insts: vec![
						Inst::new(Value(0), InstKind::LoadLocal(LocalId(0)))
							.with_inferred_type(Type::IntI64),
					],
					term:  Terminator::Return(Value(0)),
				}],
			}],
			main:      FunctionId(0),
			names:     vec![],
		}
	}

	fn compiled_entry_clif(ir_module: &IrModule, optimized: bool) -> String {
		let mut module = jit_module();
		let mut ctx = module.make_context();
		let mut fctx = FunctionBuilderContext::new();

		let func_ids = if optimized {
			compile_optimized_ir_module(&mut module, ir_module, CompileMode::Jit, &mut ctx, &mut fctx)
		} else {
			compile_ir_module(&mut module, ir_module, CompileMode::Jit, &mut ctx, &mut fctx)
		}
		.expect("module compiles");

		assert_eq!(func_ids.len(), ir_module.functions.len());
		ctx.func.display().to_string()
	}

	#[test]
	fn optimized_module_entry_uses_typed_lowering_for_optimizable_function() {
		let ir_module = optimizable_load_local_module();
		assert!(
			plan_function(&ir_module.functions[0]).is_some(),
			"fixture must remain eligible for the optimizing entry"
		);

		let baseline = compiled_entry_clif(&ir_module, false);
		let optimized = compiled_entry_clif(&ir_module, true);

		assert!(
			!baseline.contains("sshr.i64"),
			"baseline entry should stay on the boxed lowering path:\n{baseline}"
		);
		assert!(
			optimized.contains("sshr.i64"),
			"optimized entry should untag the integer in the typed fast path:\n{optimized}"
		);
		assert!(
			optimized.contains("brif"),
			"optimized entry should emit typed guard control flow rather than pure boxed \
			 CLIF:\n{optimized}"
		);
	}

	/// Forwards to a JIT module and keeps the kinds of references in its code.
	struct Recorder {
		module: cranelift_jit::JITModule,
		kinds:  Vec<Reloc>,
	}

	impl ClifModule for Recorder {
		fn isa(&self) -> &dyn TargetIsa {
			self.module.isa()
		}

		fn declarations(&self) -> &ModuleDeclarations {
			self.module.declarations()
		}

		fn declare_function(
			&mut self,
			name: &str,
			linkage: Linkage,
			signature: &Signature,
		) -> ModuleResult<FuncId> {
			self.module.declare_function(name, linkage, signature)
		}

		fn declare_anonymous_function(&mut self, signature: &Signature) -> ModuleResult<FuncId> {
			self.module.declare_anonymous_function(signature)
		}

		fn declare_data(
			&mut self,
			name: &str,
			linkage: Linkage,
			writable: bool,
			tls: bool,
		) -> ModuleResult<DataId> {
			self.module.declare_data(name, linkage, writable, tls)
		}

		fn declare_anonymous_data(&mut self, writable: bool, tls: bool) -> ModuleResult<DataId> {
			self.module.declare_anonymous_data(writable, tls)
		}

		fn define_function_with_control_plane(
			&mut self,
			id: FuncId,
			ctx: &mut Context,
			plane: &mut ControlPlane,
		) -> ModuleResult<()> {
			self
				.module
				.define_function_with_control_plane(id, ctx, plane)?;
			let code = ctx.compiled_code().expect("compiled just now");
			self
				.kinds
				.extend(code.buffer.relocs().iter().map(|reloc| reloc.kind));
			Ok(())
		}

		fn define_function_bytes(
			&mut self,
			id: FuncId,
			alignment: u64,
			bytes: &[u8],
			relocs: &[ModuleReloc],
		) -> ModuleResult<()> {
			self
				.module
				.define_function_bytes(id, alignment, bytes, relocs)
		}

		fn define_data(&mut self, id: DataId, data: &DataDescription) -> ModuleResult<()> {
			self.module.define_data(id, data)
		}
	}

	/// The optimizing tier has no route from an error to a handler.
	#[test]
	fn functions_with_handlers_stay_on_the_baseline() {
		let source = "
def plain(n):
    while n < 9:
        n = n + 1
    return 'text'
def tries(n):
    while n < 9:
        n = n + 1
    try: return open(n)
    except OSError: return 'text'
def finishes(n):
    while n < 9:
        n = n + 1
    try: return open(n)
    finally: n = 0
def manages(n, lock):
    while n < 9:
        n = n + 1
    with lock: return 'text'
";
		let mut program = pon_ir::lower_source(source).expect("valid source");
		infer_module_types(&mut program, &ModuleAnnotations::default());
		for (name, planned) in
			[("plain", true), ("tries", false), ("finishes", false), ("manages", false)]
		{
			let functions = &program.functions;
			let function = functions
				.iter()
				.find(|function| function.name == name)
				.expect("function");
			assert_eq!(plan_function(function).is_some(), planned, "{name}");
		}
	}

	/// The JIT maps each block of code or data on its own. Two can be further
	/// apart than any shorter reference reaches, which aborts the process.
	#[test]
	fn jit_code_uses_only_full_addresses() {
		let source = "
def outer(a, b=2, *rest, key=3):
    return [lambda x: x + a, lambda: b * key]
def count(n):
    for i in range(n):
        yield 'text'
class Point:
    def __init__(self, x): self.x = x
    def double(self): return self.x * 2
def typed(n):
    while n < 9:
        n = n + 1
    return 'text'
def loop(n):
    while n:
        n = 'text'
";
		let mut program = pon_ir::lower_source(source).expect("valid source");
		infer_module_types(&mut program, &ModuleAnnotations::default());
		let function = |name: &str| {
			let functions = &program.functions;
			functions
				.iter()
				.find(|function| function.name == name)
				.expect("function")
		};
		assert!(
			plan_function(function("typed")).is_some_and(|plan| optimizing::can_compile_plan(&plan)),
			"the optimizing tier must take this function"
		);

		// Each has references to its own module, whichever tier compiles it.
		let check = |compile: &dyn Fn(&mut Recorder, &mut Context, &mut FunctionBuilderContext)| {
			let mut module = Recorder { module: jit_module(), kinds: Vec::new() };
			let mut ctx = module.make_context();
			compile(&mut module, &mut ctx, &mut FunctionBuilderContext::new());
			assert!(!module.kinds.is_empty());
			assert!(module.kinds.iter().all(|kind| *kind == Reloc::Abs8), "{:?}", module.kinds);
		};
		check(&|module, ctx, fctx| {
			compile_ir_module(module, &program, CompileMode::Jit, ctx, fctx).expect("compiles");
		});
		check(&|module, ctx, fctx| {
			compile_optimized_ir_module(module, &program, CompileMode::Jit, ctx, fctx)
				.expect("compiles");
		});
		// The entry that a running loop switches to.
		check(&|module, ctx, fctx| {
			let ir = function("loop");
			let Terminator::Jump(header) = ir.blocks[0].term else {
				panic!("{:?}", ir.blocks[0].term);
			};
			let helpers = declare_helpers(module).expect("declares");
			let func_ids = declare_ir_functions(module, &program, CompileMode::Jit).expect("declares");
			let names = NameMap::from_ir_module(&program);
			baseline::compile_osr_function(
				module,
				&helpers,
				&func_ids,
				&program.functions,
				&names,
				ir,
				header,
				&[],
				ctx,
				fctx,
			)
			.expect("compiles");
			let id = module
				.declare_function("osr", Linkage::Local, &ctx.func.signature)
				.expect("declares");
			module.define_function(id, ctx).expect("compiles");
		});
	}
}
