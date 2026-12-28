//! Phase-D JIT tier-up driver.
//!
//! The runtime owns hotness counters and the function dispatch cell; the JIT
//! owns the concrete tier-1 code.  This module bridges the two with a
//! process-wide runtime hook that queues from `pon-runtime`, compiles a tier-1
//! body, installs the entry through `PyFunction::entry`, and keeps the
//! executable module alive for as long as the owning [`TierUpDriver`] lives.

use std::{
	collections::{HashMap, HashSet},
	ffi::c_void,
	ptr,
	sync::{
		Arc, LazyLock, Mutex, OnceLock,
		atomic::{AtomicBool, Ordering},
		mpsc,
	},
	thread::JoinHandle,
};

use cranelift_codegen::ir::{AbiParam, Signature};
use cranelift_frontend::FunctionBuilderContext;
use cranelift_jit::{JITBuilder, JITModule};
use cranelift_module::{FuncId, Linkage, Module as ClifModule, ModuleError, default_libcall_names};
use pon_codegen::{
	baseline::{
		CodeKind, CodegenError, NameMap, compile_function as compile_baseline_function,
		compile_osr_function, osr_live_values,
	},
	can_optimize,
	helpers::declare_helpers,
	isa::{OptLevel, make_isa},
};
use pon_ir::ir::{BlockId, Function, Module as IrModule};
use pon_runtime::{
	abi::{
		HELPERS, TIER1_CALL_THRESHOLD, TIER1_LOOP_THRESHOLD, TierUpRootVisit, pon_tierup_set_hook,
		pon_tierup_set_root_hook, set_tierup_fork_hook,
	},
	feedback::{FeedbackVec, TypeTag},
	object::{
		PyFunction, PyObject, TIER_STATE_DISABLED, TIER_STATE_QUEUED, TIER_STATE_TIER0,
		TIER_STATE_TIER1, Tier1Code,
	},
	thread::start_without_signals,
};

/// Function-entry hotness threshold mirrored from the runtime probe.
pub const CALL_THRESHOLD: u32 = TIER1_CALL_THRESHOLD;
/// Loop-backedge hotness threshold mirrored from the runtime probe.
pub const LOOP_THRESHOLD: u32 = TIER1_LOOP_THRESHOLD;

static SYNC_TIERUP: LazyLock<bool> = LazyLock::new(|| match std::env::var_os("PON_SYNC_TIERUP") {
	Some(value) => !value.as_os_str().is_empty(),
	None => false,
});
static DEBUG_TIER: LazyLock<bool> = LazyLock::new(|| {
	std::env::var("PON_DEBUG").is_ok_and(|value| value.split(',').any(|flag| flag.trim() == "tier"))
});
static TIER_COMPILE_DISABLE_LOGGED: AtomicBool = AtomicBool::new(false);
static TIER_SPAWN_FAILURE_LOGGED: AtomicBool = AtomicBool::new(false);

/// Process-local owner for tier-up metadata and installed tier-1 modules.
pub struct TierUpDriver {
	shared:        Arc<Mutex<DriverShared>>,
	pins:          Arc<Mutex<HashSet<usize>>>,
	compiler:      Mutex<Option<Compiler>>,
	shutting_down: Arc<AtomicBool>,
}

struct Compiler {
	/// `None` if the thread could not be started.
	thread: Option<(mpsc::Sender<CompileRequest>, JoinHandle<()>)>,
}

struct DriverShared {
	modules:   Vec<RegisteredModule>,
	functions: Vec<RegisteredFunction>,
	installed: Vec<Box<Tier1Compilation>>,
	/// The latest entry of `functions` for each tier-0 entry point.
	by_entry:  HashMap<usize, IrSnapshotId>,
	/// Where `installed` has the code of a function for a reason to compile it.
	compiled:  HashMap<(IrSnapshotId, CompileReason), usize>,
}

impl DriverShared {
	fn new() -> Self {
		Self {
			modules:   Vec::new(),
			functions: Vec::new(),
			installed: Vec::new(),
			by_entry:  HashMap::new(),
			compiled:  HashMap::new(),
		}
	}
}

#[derive(Clone)]
struct RegisteredFunction {
	module_index:   usize,
	function_index: usize,
	feedback_len:   usize,
}

struct RegisteredModule {
	ir:      Arc<IrModule>,
	/// The tier-0 entry points of its functions, by index.
	entries: Arc<Vec<usize>>,
}

#[allow(
	dead_code,
	reason = "tier-1 executable modules and plans are retained for dispatch and later precise-root \
	          consumers"
)]
struct Tier1Compilation {
	module:          JITModule,
	entry:           *const u8,
	osr_entry:       *const u8,
	osr_loop_header: Option<BlockId>,
	function_index:  usize,
	feedback_len:    usize,
	feedback:        Vec<Option<(TypeTag, TypeTag)>>,
}

// SAFETY: A finalized `Tier1Compilation` is moved wholesale from the background
// compiler into the driver-retained installed list. Its executable code is
// immutable after `finalize_definitions`; the driver joins the compiler before
// dropping retained modules.
unsafe impl Send for Tier1Compilation {}

#[allow(
	dead_code,
	reason = "tier-up failures are intentionally swallowed by the runtime hook after resetting the \
	          tier state"
)]
#[derive(Debug)]
enum TierUpCompileError {
	Codegen(CodegenError),
	Module(ModuleError),
	MissingFunction { function_index: usize },
}

impl From<CodegenError> for TierUpCompileError {
	fn from(error: CodegenError) -> Self {
		Self::Codegen(error)
	}
}

impl From<ModuleError> for TierUpCompileError {
	fn from(error: ModuleError) -> Self {
		Self::Module(error)
	}
}

impl TierUpDriver {
	/// Build an empty driver. Imported modules may never queue a compilation,
	/// so defer reserving a worker stack until the first valid request.
	#[must_use]
	pub fn new() -> Self {
		let shared = Arc::new(Mutex::new(DriverShared::new()));
		let pins = Arc::new(Mutex::new(HashSet::new()));
		let shutting_down = Arc::new(AtomicBool::new(false));
		Self { shared, pins, compiler: Mutex::new(None), shutting_down }
	}

	fn start_compiler(&self) -> Option<(mpsc::Sender<CompileRequest>, JoinHandle<()>)> {
		let (tx, rx) = mpsc::channel();
		let shared = Arc::clone(&self.shared);
		let pins = Arc::clone(&self.pins);
		let shutdown = Arc::clone(&self.shutting_down);
		let compiler = std::thread::Builder::new().name("pon-tierup".to_owned());
		let handle = match start_without_signals(move || {
			compiler.spawn(move || compiler_loop(shared, pins, shutdown, rx))
		}) {
			Ok(handle) => handle,
			Err(error) => {
				log_spawn_failure_once(&error);
				return None;
			},
		};
		Some((tx, handle))
	}

	/// Record finalized tier-0 entrypoints for a just-compiled IR module, both
	/// in this driver's registry and in the process-wide inspection registry.
	pub fn register_module(&self, ir_module: &IrModule, func_ids: &[FuncId], module: &JITModule) {
		let ir = Arc::new(ir_module.clone());
		let mut inspect_entries = Vec::new();
		let mut entries = Vec::with_capacity(func_ids.len());
		{
			let mut shared = self.shared.lock().expect("tier-up registry mutex poisoned");
			let module_index = shared.modules.len();

			for (function_index, function) in ir_module.functions.iter().enumerate() {
				let Some(func_id) = func_ids.get(function_index) else {
					continue;
				};
				let tier0_entry = module.get_finalized_function(*func_id);
				inspect_entries.push((function_index, tier0_entry));
				entries.push(tier0_entry.expose_provenance());
				let id = IrSnapshotId(shared.functions.len() as u32);
				shared.by_entry.insert(tier0_entry.addr(), id);
				shared.functions.push(RegisteredFunction {
					module_index,
					function_index,
					feedback_len: feedback_len(function),
				});
			}
			shared
				.modules
				.push(RegisteredModule { ir: Arc::clone(&ir), entries: Arc::new(entries) });
		}
		crate::inspect::register_functions(&ir, inspect_entries);
	}

	/// Compile and install a queued function on the current thread.
	///
	/// Request preparation, pinning, state transitions, and retirement all flow
	/// through the same processor used by the background compiler.
	unsafe fn compile_and_install(&self, function: *mut PyFunction, reason: CompileReason) {
		let Some(request) = (unsafe { self.prepare_request(function, reason) }) else {
			return;
		};
		process_request(&self.shared, &self.pins, &self.shutting_down, request);
	}

	unsafe fn enqueue(&self, function: *mut PyFunction, reason: CompileReason) {
		let Some(request) = (unsafe { self.prepare_request(function, reason) }) else {
			return;
		};
		let mut compiler = self.compiler.lock().expect("tier-up compiler poisoned");
		let compiler = compiler.get_or_insert_with(|| Compiler { thread: self.start_compiler() });
		let sent = compiler
			.thread
			.as_ref()
			.is_some_and(|(tx, _)| tx.send(request).is_ok());
		if !sent {
			retire_queued_to_tier0(function);
			unpin(&self.pins, function);
		}
	}

	/// A forked child has no compiler thread, so what the parent had queued
	/// stays undone there. Lets go of that. Functions that are still hot queue
	/// again, and the child then starts its own thread.
	fn leave_parent_compiler(&self) {
		let mut compiler = self.compiler.lock().expect("tier-up compiler poisoned");
		// There is no thread to join or detach.
		std::mem::forget(compiler.take());
		let mut pins = self.pins.lock().expect("tier-up pin mutex poisoned");
		for function in pins.drain() {
			retire_queued_to_tier0(function as *mut PyFunction);
		}
	}

	unsafe fn prepare_request(
		&self,
		function: *mut PyFunction,
		reason: CompileReason,
	) -> Option<CompileRequest> {
		if function.is_null() {
			return None;
		}
		let function_ref = unsafe { &*function };
		if function_ref.tier_state.load(Ordering::Acquire) != TIER_STATE_QUEUED {
			return None;
		}
		let Some(ir_snapshot_id) = self.find_record_id(function_ref.code) else {
			disable_queued(function_ref);
			return None;
		};
		let feedback_len = {
			let shared = self.shared.lock().expect("tier-up registry mutex poisoned");
			shared
				.functions
				.get(ir_snapshot_id.0 as usize)
				.map(|record| record.feedback_len)
				.unwrap_or(0)
		};
		unsafe { ensure_feedback(function_ref, feedback_len) };
		let feedback_snapshot = unsafe { feedback_snapshot(function_ref, feedback_len) };
		pin(&self.pins, function);
		Some(CompileRequest {
			// SAFETY: `pin` inserted the function into the GC-visible pin set.
			function: unsafe { SendPtr::new(function) },
			ir_snapshot_id,
			feedback_snapshot,
			reason,
		})
	}

	fn find_record_id(&self, tier0_entry: *const u8) -> Option<IrSnapshotId> {
		let shared = self.shared.lock().expect("tier-up registry mutex poisoned");
		shared.by_entry.get(&tier0_entry.addr()).copied()
	}
}

impl Default for TierUpDriver {
	fn default() -> Self {
		Self::new()
	}
}

impl Drop for TierUpDriver {
	fn drop(&mut self) {
		self.shutting_down.store(true, Ordering::Release);
		let compiler = self.compiler.get_mut().expect("tier-up compiler poisoned");
		if let Some((tx, handle)) = compiler.take().and_then(|compiler| compiler.thread) {
			drop(tx);
			let _ = handle.join();
		}
	}
}

/// The driver of this process. Every engine registers its modules here, because
/// functions of any module can become hot, whichever was compiled last.
///
/// The first call installs the runtime hooks.
pub fn process_driver() -> &'static TierUpDriver {
	static DRIVER: OnceLock<TierUpDriver> = OnceLock::new();
	DRIVER.get_or_init(|| {
		unsafe { pon_tierup_set_root_hook((tierup_pin_roots as *const ()).cast_mut()) };
		if std::env::var_os("PON_TIER0_ONLY").is_none() && pon_codegen::optimizing_tier_enabled() {
			unsafe { pon_tierup_set_hook((tierup_hook as *const ()).cast_mut()) };
		}
		set_tierup_fork_hook(|| process_driver().leave_parent_compiler());
		TierUpDriver::new()
	})
}

unsafe extern "C" fn tierup_hook(function: *mut PyFunction, reason: u32) {
	let driver = process_driver();
	let reason = decode_reason(reason);
	unsafe {
		if *SYNC_TIERUP {
			driver.compile_and_install(function, reason);
		} else {
			driver.enqueue(function, reason);
		}
	};
}

unsafe extern "C" fn tierup_pin_roots(visit: TierUpRootVisit, ctx: *mut c_void) {
	let pins = process_driver()
		.pins
		.lock()
		.expect("tier-up pin mutex poisoned");
	for address in pins.iter().copied() {
		unsafe { visit(address as *mut u8, ctx) };
	}
}

fn decode_reason(reason: u32) -> CompileReason {
	if reason == 0 {
		CompileReason::Call
	} else {
		CompileReason::LoopBackEdge(BlockId(reason - 1))
	}
}

fn compiler_loop(
	shared: Arc<Mutex<DriverShared>>,
	pins: Arc<Mutex<HashSet<usize>>>,
	shutting_down: Arc<AtomicBool>,
	rx: mpsc::Receiver<CompileRequest>,
) {
	while let Ok(request) = rx.recv() {
		if shutting_down.load(Ordering::Acquire) {
			retire_queued_to_tier0(request.function.as_ptr());
			unpin(&pins, request.function.as_ptr());
			continue;
		}
		process_request(&shared, &pins, &shutting_down, request);
	}
}

fn process_request(
	shared: &Arc<Mutex<DriverShared>>,
	pins: &Arc<Mutex<HashSet<usize>>>,
	shutting_down: &AtomicBool,
	request: CompileRequest,
) {
	let _compiling = pon_runtime::sync::compiling();
	let function = request.function.as_ptr();
	if function.is_null() {
		return;
	}
	if shutting_down.load(Ordering::Acquire) {
		retire_queued_to_tier0(function);
		unpin(pins, function);
		return;
	}
	let function_ref = unsafe { &*function };
	if function_ref.tier_state.load(Ordering::Acquire) != TIER_STATE_QUEUED {
		unpin(pins, function);
		return;
	}

	let Some((record, ir_module, entries)) = registered_ir(shared, request.ir_snapshot_id) else {
		disable_queued(function_ref);
		unpin(pins, function);
		return;
	};
	let optimizable = ir_module
		.functions
		.get(record.function_index)
		.is_some_and(can_optimize);
	if !optimizable {
		disable_queued(function_ref);
		unpin(pins, function);
		return;
	}
	// Every closure of a function runs the same code.
	let key = (request.ir_snapshot_id, request.reason);
	if install_compiled(shared, key, function_ref) {
		unpin(pins, function);
		return;
	}
	let compile = |reason| {
		let feedback = request.feedback_snapshot.clone();
		compile_tier1_module(
			&ir_module,
			&entries,
			record.function_index,
			record.feedback_len,
			feedback,
			reason,
		)
	};
	let compile_result = compile(request.reason).or_else(|error| match request.reason {
		// The loop may be one that cannot be entered half-way. Later calls can
		// still use the function's own entry.
		CompileReason::LoopBackEdge(_) => compile(CompileReason::Call),
		CompileReason::Call => Err(error),
	});
	match compile_result {
		Ok(compilation) => install_compilation(shared, key, function_ref, compilation),
		Err(error) => {
			log_compile_disable_once(record.function_index, request.reason, &error);
			disable_queued(function_ref);
		},
	}
	unpin(pins, function);
}

fn registered_ir(
	shared: &Arc<Mutex<DriverShared>>,
	snapshot: IrSnapshotId,
) -> Option<(RegisteredFunction, Arc<IrModule>, Arc<Vec<usize>>)> {
	let shared = shared.lock().expect("tier-up registry mutex poisoned");
	let record = shared.functions.get(snapshot.0 as usize)?.clone();
	let module = shared.modules.get(record.module_index)?;
	Some((record, Arc::clone(&module.ir), Arc::clone(&module.entries)))
}

fn install_compilation(
	shared: &Arc<Mutex<DriverShared>>,
	key: (IrSnapshotId, CompileReason),
	function: &PyFunction,
	compilation: Tier1Compilation,
) {
	{
		let mut shared = shared.lock().expect("tier-up registry mutex poisoned");
		let index = shared.installed.len();
		shared.installed.push(Box::new(compilation));
		shared.compiled.insert(key, index);
	}
	install_compiled(shared, key, function);
}

/// Points a queued function to code compiled earlier, and returns whether there
/// is any.
fn install_compiled(
	shared: &Arc<Mutex<DriverShared>>,
	key: (IrSnapshotId, CompileReason),
	function: &PyFunction,
) -> bool {
	let shared = shared.lock().expect("tier-up registry mutex poisoned");
	let Some(compilation) = shared
		.compiled
		.get(&key)
		.map(|index| &shared.installed[*index])
	else {
		return false;
	};
	if function
		.tier_state
		.compare_exchange(TIER_STATE_QUEUED, TIER_STATE_TIER1, Ordering::AcqRel, Ordering::Acquire)
		.is_err()
	{
		return true;
	}

	let entry = compilation.entry;
	let osr_entry = compilation.osr_entry;
	let osr_loop_header = compilation.osr_loop_header;
	let handle = (&raw const **compilation).cast_mut().cast::<c_void>();

	unsafe {
		*function.tier1.get() = Some(Tier1Code { entry, handle });
	}
	function.deopt_count.store(0, Ordering::Release);
	function.entry.store(entry.cast_mut(), Ordering::Release);
	if let Some(header) = osr_loop_header {
		function.osr_loop_header.store(header.0, Ordering::Relaxed);
		function
			.osr_entry
			.store(osr_entry.cast_mut(), Ordering::Release);
	} else {
		function.osr_entry.store(ptr::null_mut(), Ordering::Release);
	}
	true
}

/// Compiles one function. Functions that it makes start in their tier-0 code,
/// at the entry points in `entries`.
fn compile_tier1_module(
	ir_module: &IrModule,
	entries: &[usize],
	function_index: usize,
	feedback_len: usize,
	feedback: Vec<Option<(TypeTag, TypeTag)>>,
	reason: CompileReason,
) -> Result<Tier1Compilation, TierUpCompileError> {
	let function = ir_module
		.functions
		.get(function_index)
		.ok_or(TierUpCompileError::MissingFunction { function_index })?;
	let mut module = make_tier1_module(entries);
	let helpers = declare_helpers(&mut module)?;
	let func_ids = declare_tier1_functions(&mut module, ir_module)?;
	let osr = prepare_osr_entry(&mut module, ir_module, function_index, reason)?;
	let names = NameMap::from_ir_module(ir_module);
	let entry_arg_counts = pon_codegen::baseline::entry_arg_counts(ir_module);
	let mut ctx = module.make_context();
	let mut fctx = FunctionBuilderContext::new();
	let entry_id =
		module.declare_function("__pon_tier1_fn", Linkage::Local, &tier1_signature(&module))?;
	compile_baseline_function(
		&mut module,
		&helpers,
		&func_ids,
		&ir_module.functions,
		&names,
		function,
		entry_arg_counts[function_index],
		&mut ctx,
		&mut fctx,
		// Tier-1 modules never register safepoint maps; keep them on the
		// conservative scan path.
		false,
		CodeKind::Optimized,
	)?;
	module.define_function(entry_id, &mut ctx)?;
	if let Some((osr_id, header, live_values)) = &osr {
		compile_osr_function(
			&mut module,
			&helpers,
			&func_ids,
			&ir_module.functions,
			&names,
			function,
			*header,
			live_values,
			&mut ctx,
			&mut fctx,
		)?;
		module.define_function(*osr_id, &mut ctx)?;
	}
	module.finalize_definitions()?;
	let entry = module.get_finalized_function(entry_id);
	let (osr_entry, osr_loop_header) = osr
		.as_ref()
		.map(|(id, header, _)| (module.get_finalized_function(*id), Some(*header)))
		.unwrap_or((ptr::null(), None));

	Ok(Tier1Compilation {
		module,
		entry,
		osr_entry,
		osr_loop_header,
		function_index,
		feedback_len,
		feedback,
	})
}

fn make_tier1_module(entries: &[usize]) -> JITModule {
	let isa = make_isa(OptLevel::Speed, false);
	let mut builder = JITBuilder::with_isa(isa, default_libcall_names());
	for helper in HELPERS {
		builder.symbol(helper.symbol, helper.address.cast::<u8>());
	}
	builder
		.symbol(pon_runtime::abi::CURRENT_LINE_SYMBOL, pon_runtime::abi::current_line_cell_address());
	crate::register_threading_symbols(&mut builder);
	for (index, entry) in entries.iter().enumerate() {
		builder.symbol(format!("__pon_fn_{index}"), ptr::with_exposed_provenance(*entry));
	}
	JITModule::new(builder)
}

fn tier1_signature(module: &JITModule) -> Signature {
	let mut sig = module.make_signature();
	let ptr_ty = module.target_config().pointer_type();
	sig.params.push(AbiParam::new(ptr_ty));
	sig.params.push(AbiParam::new(ptr_ty));
	sig.returns.push(AbiParam::new(ptr_ty));
	sig
}

pub(crate) fn declare_tier1_functions(
	module: &mut JITModule,
	ir_module: &IrModule,
) -> Result<Vec<FuncId>, ModuleError> {
	let sig = tier1_signature(module);
	ir_module
		.functions
		.iter()
		.enumerate()
		.map(|(index, _function)| {
			module.declare_function(&format!("__pon_fn_{index}"), Linkage::Import, &sig)
		})
		.collect()
}

fn prepare_osr_entry(
	module: &mut JITModule,
	ir_module: &IrModule,
	function_index: usize,
	reason: CompileReason,
) -> Result<Option<(FuncId, BlockId, Vec<pon_ir::ir::Value>)>, ModuleError> {
	let CompileReason::LoopBackEdge(header) = reason else {
		return Ok(None);
	};
	let Some(function) = ir_module.functions.get(function_index) else {
		return Ok(None);
	};
	let live_values = osr_live_values(function, header);
	if function.n_locals.saturating_add(live_values.len()) > OSR_MAX_LIVE {
		return Ok(None);
	}
	let mut sig = module.make_signature();
	let ptr_ty = module.target_config().pointer_type();
	sig.params.push(AbiParam::new(ptr_ty));
	sig.returns.push(AbiParam::new(ptr_ty));
	let id = module.declare_function(
		&format!("__pon_tier1_osr_fn_{function_index}_block_{}", header.0),
		Linkage::Local,
		&sig,
	)?;
	Ok(Some((id, header, live_values)))
}

fn feedback_len(function: &Function) -> usize {
	function
		.blocks
		.iter()
		.flat_map(|block| block.insts.iter())
		.filter_map(|inst| inst.feedback_slot)
		.map(|slot| slot.0 as usize + 1)
		.max()
		.unwrap_or(0)
}

unsafe fn feedback_snapshot(function: &PyFunction, len: usize) -> Vec<Option<(TypeTag, TypeTag)>> {
	if len == 0 {
		return Vec::new();
	}

	let feedback = unsafe { &*function.feedback.get() };
	let Some(feedback) = feedback.as_ref() else {
		return vec![None; len];
	};

	(0..len)
		.map(|index| feedback.get(index).and_then(|cell| cell.speculate()))
		.collect()
}

unsafe fn ensure_feedback(function: &PyFunction, len: usize) {
	if len == 0 {
		return;
	}

	let feedback = unsafe { &mut *function.feedback.get() };
	let needs_install = feedback
		.as_ref()
		.map_or(true, |existing| existing.len() < len);
	if needs_install {
		*feedback = Some(FeedbackVec::new(len));
	}
}

fn pin(pins: &Arc<Mutex<HashSet<usize>>>, function: *mut PyFunction) {
	pins
		.lock()
		.expect("tier-up pin mutex poisoned")
		.insert(function as usize);
}

fn unpin(pins: &Arc<Mutex<HashSet<usize>>>, function: *mut PyFunction) {
	pins
		.lock()
		.expect("tier-up pin mutex poisoned")
		.remove(&(function as usize));
}

fn retire_queued_to_tier0(function: *mut PyFunction) {
	if function.is_null() {
		return;
	}
	let function = unsafe { &*function };
	if function
		.tier_state
		.compare_exchange(TIER_STATE_QUEUED, TIER_STATE_TIER0, Ordering::AcqRel, Ordering::Acquire)
		.is_ok()
	{
		function
			.entry
			.store(function.code.cast_mut(), Ordering::Release);
		function.osr_entry.store(ptr::null_mut(), Ordering::Release);
	}
}

fn disable_queued(function: &PyFunction) {
	if function
		.tier_state
		.compare_exchange(TIER_STATE_QUEUED, TIER_STATE_DISABLED, Ordering::AcqRel, Ordering::Acquire)
		.is_ok()
	{
		function
			.entry
			.store(function.code.cast_mut(), Ordering::Release);
		function.osr_entry.store(ptr::null_mut(), Ordering::Release);
	}
}

/// A failed compiler-thread spawn leaves this driver at tier 0 for good (the
/// failure is cached), so say so once instead of degrading silently.
fn log_spawn_failure_once(error: &std::io::Error) {
	if TIER_SPAWN_FAILURE_LOGGED.swap(true, Ordering::AcqRel) {
		return;
	}
	eprintln!(
		"pon tier-up: could not start the background compiler thread ({error}); hot functions will \
		 stay at tier 0"
	);
}

fn log_compile_disable_once(
	function_index: usize,
	reason: CompileReason,
	error: &TierUpCompileError,
) {
	if !*DEBUG_TIER {
		return;
	}
	if TIER_COMPILE_DISABLE_LOGGED.swap(true, Ordering::AcqRel) {
		return;
	}
	eprintln!(
		"pon tier-up: permanently disabled a hot function after tier-1 compile error \
		 (function_index={function_index}, reason={reason:?}): {error:?}"
	);
}

// ─── J0.5 pin: OSR + background compilation (implemented by O1) ─────────────
//
// Frozen interfaces for the background-compilation and OSR-entry contracts.
// See `plans/pon-pin-J05-osr-bg-compile.md` for the full design: queue
// lifecycle, install protocol, tier-state machine, OSR transfer layout, and
// deopt-thrash back-off.

/// Maximum number of boxed slots an [`OsrTransferBuffer`] can carry.
///
/// Functions whose OSR live set exceeds this are OSR-ineligible and tier up
/// through the function-entry path only.
pub const OSR_MAX_LIVE: usize = 16;

/// Deopt count within one tier-1 epoch that triggers a thrash reset (J0.5
/// back-off policy; see the design doc, §5).
pub const DEOPT_THRASH_THRESHOLD: u32 = 64;
/// Maximum exponent for the thrash re-try hotness backoff (`threshold <<
/// epoch`).
pub const DEOPT_BACKOFF_MAX_SHIFT: u32 = 6;
/// Tier epoch after which a thrashing function is pinned to tier-0 for good.
pub const DEOPT_PIN_EPOCH: u8 = 8;

/// A `*mut PyFunction` that may cross onto the background compiler thread.
///
/// `PyFunction` allocations live on the non-moving `pon-gc` heap, so the
/// address itself is stable for the allocation's whole lifetime.  Liveness is
/// NOT automatic: functions are collectible (`finalize_function` in
/// `pon-runtime/src/abi.rs` runs for unreachable functions), so the enqueue
/// protocol must pin the function in the driver's GC-visible pin set before a
/// `SendPtr` is constructed and unpin it only after the request retires.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[allow(dead_code, reason = "J0.5 pin: consumed by O1 in a later wave")]
pub struct SendPtr(*mut PyFunction);

// SAFETY: The pointer is only dereferenced by the compiler thread while the
// pointee is pinned in the driver's GC pin set (enqueue pins, retire unpins),
// so the allocation cannot be swept, and the pon-gc heap is non-moving, so the
// address cannot change.  All cross-thread field accesses go through the
// pointee's atomics (`tier_state`, `entry`); the `tier1` UnsafeCell is written
// only after winning the QUEUED->TIER1 claim (design doc, §3).
unsafe impl Send for SendPtr {}

impl SendPtr {
	/// Wrap a function pointer for the compile queue.
	///
	/// # Safety
	/// The caller must guarantee the pointee stays pinned (GC-reachable via the
	/// driver's pin set or another root) for the whole lifetime of this value.
	#[must_use]
	#[allow(dead_code, reason = "J0.5 pin: consumed by O1 in a later wave")]
	pub unsafe fn new(function: *mut PyFunction) -> Self {
		Self(function)
	}

	/// The wrapped raw pointer.
	#[must_use]
	#[allow(dead_code, reason = "J0.5 pin: consumed by O1 in a later wave")]
	pub fn as_ptr(self) -> *mut PyFunction {
		self.0
	}
}

/// Why a function was submitted for tier-1 compilation.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[allow(dead_code, reason = "J0.5 pin: consumed by O1 in a later wave")]
pub enum CompileReason {
	/// The function-entry hotness probe crossed [`CALL_THRESHOLD`].
	Call,
	/// A loop back-edge probe crossed [`LOOP_THRESHOLD`]; the payload names the
	/// loop-header block that identifies the OSR point.
	LoopBackEdge(BlockId),
}

/// Stable identity of a registered IR snapshot: an index into the driver's
/// append-only `functions` registry (which names its module and function).
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
#[allow(dead_code, reason = "J0.5 pin: consumed by O1 in a later wave")]
pub struct IrSnapshotId(pub u32);

/// One unit of tier-1 compilation work.
///
/// Everything the compiler needs is captured on the submitting thread: the
/// feedback snapshot is taken before compilation so the compiler never reads
/// the function's live `FeedbackVec` cells concurrently with mutator writes.
#[allow(dead_code, reason = "J0.5 pin: consumed by O1 in a later wave")]
pub struct CompileRequest {
	/// The queued function; pinned by the driver until this request retires.
	pub function:          SendPtr,
	/// Registered IR snapshot to compile (resolved at enqueue time).
	pub ir_snapshot_id:    IrSnapshotId,
	/// Monomorphic speculation snapshot, indexed by feedback slot.
	pub feedback_snapshot: Vec<Option<(TypeTag, TypeTag)>>,
	/// What made the function hot.
	pub reason:            CompileReason,
}

const _: () = {
	const fn assert_send<T: Send>() {}
	assert_send::<CompileRequest>();
};

/// Stack-allocated live-state carrier for an OSR-entry transfer (J0.5).
///
/// Layout contract (repr(C); on 64-bit: 8-byte header words, then pointers):
///
/// ```text
/// offset 0                : loop_header (u32)  — IR BlockId of the OSR point
/// offset 4                : live_count  (u32)  — occupied prefix of `slots`
/// offset 8 .. 8 + 16*ptr  : slots[OSR_MAX_LIVE] — boxed live values
/// ```
///
/// Slot order is the canonical OSR live set for `loop_header`: every function
/// local slot in ascending `LocalId` order (NULL for unbound locals), then SSA
/// values live-in at the loop header (backward liveness on the raw IR) in
/// ascending `Value` index order.  Tier-0 writes the buffer at the back-edge;
/// the OSR body's entry block reads it with the same ordering rule.
#[repr(C)]
#[derive(Debug)]
#[allow(dead_code, reason = "J0.5 pin: consumed by O1 in a later wave")]
pub struct OsrTransferBuffer {
	/// IR `BlockId.0` of the loop header this transfer targets.
	pub loop_header: u32,
	/// Number of occupied leading `slots`.
	pub live_count:  u32,
	/// Boxed live values, canonical order; entries past `live_count` are NULL.
	pub slots:       [*mut PyObject; OSR_MAX_LIVE],
}

/// ABI of a tier-1 OSR entry: consumes a transfer buffer, runs the function to
/// completion from the loop header, and returns the function's return value
/// (NULL with the thread-state exception set on error), so tier-0 forwards the
/// result unchanged.
#[allow(dead_code, reason = "J0.5 pin: consumed by O1 in a later wave")]
pub type OsrEntryFn = unsafe extern "C" fn(buffer: *mut OsrTransferBuffer) -> *mut PyObject;

#[cfg(test)]
mod tests {
	use std::{
		sync::atomic::Ordering,
		time::{Duration, Instant},
	};

	use pon_ir::ir::{
		BinOp, Block, BlockId, Function, FunctionId, Inst, InstKind, LocalId, Module as IrModule,
		NameId, PyConst, Terminator, Value,
	};

	use super::*;

	fn register_test_function(driver: &TierUpDriver, tier0_entry: *const u8) {
		let mut shared = driver.shared.lock().expect("test tier-up mutex");
		shared.modules.push(RegisteredModule {
			ir:      Arc::new(arithmetic_range_loop_module()),
			entries: Arc::new(vec![tier0_entry.addr()]),
		});
		shared.functions.push(RegisteredFunction {
			module_index:   0,
			function_index: 0,
			feedback_len:   0,
		});
		shared.by_entry.insert(tier0_entry.addr(), IrSnapshotId(0));
	}

	#[test]
	fn closures_of_one_function_share_the_compiled_code() {
		let tier0_entry = 1_usize as *const u8;
		let driver = TierUpDriver::new();
		register_test_function(&driver, tier0_entry);
		let entries = [(); 3].map(|()| {
			let mut function = PyFunction::new(std::ptr::null(), tier0_entry, 0, 0);
			function
				.tier_state
				.store(TIER_STATE_QUEUED, Ordering::Release);
			unsafe { driver.compile_and_install(&mut function, CompileReason::Call) };
			assert_eq!(function.tier_state.load(Ordering::Acquire), TIER_STATE_TIER1);
			function.entry.load(Ordering::Acquire)
		});
		assert!(entries.iter().all(|entry| *entry == entries[0]));
		let shared = driver.shared.lock().expect("test tier-up mutex");
		assert_eq!(shared.installed.len(), 1);
	}

	#[test]
	fn synchronous_compile_preserves_loop_backedge_reason_for_osr() {
		let tier0_entry = 1_usize as *const u8;
		let driver = TierUpDriver::new();
		register_test_function(&driver, tier0_entry);

		let mut function = PyFunction::new(std::ptr::null(), tier0_entry, 0, 0);
		function
			.tier_state
			.store(TIER_STATE_QUEUED, Ordering::Release);

		unsafe {
			driver.compile_and_install(&mut function, CompileReason::LoopBackEdge(BlockId(1)));
		};

		assert_eq!(function.tier_state.load(Ordering::Acquire), TIER_STATE_TIER1);
		assert_eq!(
			function.osr_loop_header.load(Ordering::Relaxed),
			1,
			"synchronous tier-up should retain the decoded loop-backedge header"
		);
		assert!(
			!function.osr_entry.load(Ordering::Acquire).is_null(),
			"loop-backedge tier-up should publish an OSR entry"
		);
	}

	#[test]
	fn failed_tier_up_disables_future_queue_attempts() {
		let tier0_entry = 1_usize as *const u8;
		let unknown_entry = 2_usize as *const u8;
		let driver = TierUpDriver::new();
		register_test_function(&driver, tier0_entry);

		let mut function = PyFunction::new(std::ptr::null(), unknown_entry, 0, 0);
		function
			.entry
			.store(unknown_entry.cast_mut(), Ordering::Release);
		function
			.tier_state
			.store(TIER_STATE_QUEUED, Ordering::Release);

		unsafe { driver.compile_and_install(&mut function, CompileReason::Call) };

		assert_eq!(
			function.tier_state.load(Ordering::Acquire),
			TIER_STATE_DISABLED,
			"functions that cannot be mapped to tier-1 metadata should not be re-queued on every hot \
			 probe"
		);
		assert_eq!(
			function.entry.load(Ordering::Acquire).cast_const(),
			unknown_entry,
			"failed tier-up keeps dispatching through the tier-0 entry"
		);
	}

	#[test]
	fn background_queue_installs_and_unpins_function() {
		let tier0_entry = 1_usize as *const u8;
		let driver = TierUpDriver::new();
		register_test_function(&driver, tier0_entry);

		let mut function = PyFunction::new(std::ptr::null(), tier0_entry, 0, 0);
		function
			.tier_state
			.store(TIER_STATE_QUEUED, Ordering::Release);
		assert!(driver.compiler.lock().unwrap().is_none());
		unsafe { driver.enqueue(&mut function, CompileReason::Call) };
		assert!(driver.compiler.lock().unwrap().is_some());

		let deadline = Instant::now() + Duration::from_secs(5);
		while function.tier_state.load(Ordering::Acquire) == TIER_STATE_QUEUED
			&& Instant::now() < deadline
		{
			std::thread::sleep(Duration::from_millis(5));
		}

		assert_eq!(function.tier_state.load(Ordering::Acquire), TIER_STATE_TIER1);
		assert!(
			driver.pins.lock().expect("test pin mutex").is_empty(),
			"completed background request must unpin the function"
		);
		assert_eq!(
			driver
				.shared
				.lock()
				.expect("test tier-up mutex")
				.installed
				.len(),
			1
		);
	}

	#[test]
	fn install_publishes_osr_entry_when_compilation_has_one() {
		let tier0_entry = 1_usize as *const u8;
		let tier1_entry = 2_usize as *const u8;
		let osr_entry = 3_usize as *const u8;
		let driver = TierUpDriver::new();
		let compilation = Tier1Compilation {
			module: make_tier1_module(&[]),
			entry: tier1_entry,
			osr_entry,
			osr_loop_header: Some(BlockId(1)),
			function_index: 0,
			feedback_len: 0,
			feedback: Vec::new(),
		};
		let function = PyFunction::new(std::ptr::null(), tier0_entry, 0, 0);
		function
			.tier_state
			.store(TIER_STATE_QUEUED, Ordering::Release);

		let key = (IrSnapshotId(0), CompileReason::LoopBackEdge(BlockId(1)));
		install_compilation(&driver.shared, key, &function, compilation);
		assert_eq!(function.tier_state.load(Ordering::Acquire), TIER_STATE_TIER1);
		assert_eq!(function.entry.load(Ordering::Acquire).cast_const(), tier1_entry);
		assert_eq!(function.osr_loop_header.load(Ordering::Relaxed), 1);
		assert_eq!(function.osr_entry.load(Ordering::Acquire).cast_const(), osr_entry);
	}

	#[test]
	fn deopt_note_defers_then_eventually_disables_thrashing_function() {
		let tier0_entry = 1_usize as *const u8;
		let tier1_entry = 2_usize as *mut u8;
		let mut function = PyFunction::new(std::ptr::null(), tier0_entry, 0, 0);
		function.entry.store(tier1_entry, Ordering::Release);
		function
			.tier_state
			.store(TIER_STATE_TIER1, Ordering::Release);
		function
			.deopt_count
			.store(DEOPT_THRASH_THRESHOLD - 1, Ordering::Release);
		function.hotness.store(CALL_THRESHOLD, Ordering::Release);
		function
			.loop_hotness
			.store(LOOP_THRESHOLD, Ordering::Release);

		unsafe {
			pon_runtime::abi::pon_deopt_note((&mut function as *mut PyFunction).cast::<PyObject>())
		};
		assert_eq!(
			function.tier_state.load(Ordering::Acquire),
			pon_runtime::object::TIER_STATE_DEFERRED
		);
		assert_eq!(function.entry.load(Ordering::Acquire).cast_const(), tier0_entry);
		assert_eq!(function.tier_epoch.load(Ordering::Acquire), 1);
		assert_eq!(function.deopt_count.load(Ordering::Acquire), 0);
		assert_eq!(function.hotness.load(Ordering::Acquire), 0);
		assert_eq!(function.loop_hotness.load(Ordering::Acquire), 0);

		function.entry.store(tier1_entry, Ordering::Release);
		function
			.tier_state
			.store(TIER_STATE_TIER1, Ordering::Release);
		function
			.tier_epoch
			.store(DEOPT_PIN_EPOCH, Ordering::Release);
		function
			.deopt_count
			.store(DEOPT_THRASH_THRESHOLD - 1, Ordering::Release);

		unsafe {
			pon_runtime::abi::pon_deopt_note((&mut function as *mut PyFunction).cast::<PyObject>())
		};
		assert_eq!(function.tier_state.load(Ordering::Acquire), TIER_STATE_DISABLED);
		assert_eq!(function.entry.load(Ordering::Acquire).cast_const(), tier0_entry);
	}

	fn arithmetic_range_loop_module() -> IrModule {
		IrModule {
			functions: vec![Function {
				name:               "sum_range".to_owned(),
				arity:              0,
				params:             Default::default(),
				is_coroutine:       false,
				is_generator:       false,
				is_async_generator: false,
				n_locals:           1,
				blocks:             vec![
					Block {
						id:    BlockId(0),
						insts: vec![
							Inst::new(Value(0), InstKind::LoadBuiltin(NameId(0))),
							Inst::new(Value(1), InstKind::Const(PyConst::Int(0))),
							Inst::new(Value(2), InstKind::Const(PyConst::Int(32))),
							Inst::new(Value(3), InstKind::Call {
								callee: Value(0),
								args:   vec![Value(1), Value(2)],
							}),
							Inst::new(Value(4), InstKind::GetIter { iterable: Value(3) }),
						],
						term:  Terminator::Jump(BlockId(1)),
					},
					Block {
						id:    BlockId(1),
						insts: vec![Inst::new(Value(5), InstKind::ForNext { iter: Value(4) })],
						term:  Terminator::ForLoop { iter: Value(4), body: BlockId(2), done: BlockId(3) },
					},
					Block {
						id:    BlockId(2),
						insts: vec![
							Inst::new(Value(6), InstKind::Const(PyConst::Int(1))),
							Inst::new(Value(7), InstKind::BinaryOp {
								op:  BinOp::Add,
								lhs: Value(5),
								rhs: Value(6),
							}),
							Inst::new(Value(8), InstKind::StoreLocal(LocalId(0), Value(7))),
						],
						term:  Terminator::Jump(BlockId(1)),
					},
					Block {
						id:    BlockId(3),
						insts: vec![Inst::new(Value(9), InstKind::LoadLocal(LocalId(0)))],
						term:  Terminator::Return(Value(9)),
					},
				],
			}],
			main:      FunctionId(0),
			names:     vec!["range".to_owned()],
		}
	}
}
