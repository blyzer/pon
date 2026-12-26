//! Dynamic code execution builtins and runtime/JIT callback seam.
//!
//! `pon-runtime` deliberately does not depend on `pon-ir` or `pon-jit`.  The
//! embedding frontend installs small function-pointer hooks that validate and
//! execute source through the normal lowering/JIT pipeline.  This module owns
//! the Python-visible code object shell plus namespace defaulting for
//! `compile`/`eval`/`exec`, `globals`, `locals`, and `__import__`.

use std::{
	collections::{HashMap, HashSet},
	hash::{Hash, Hasher},
	mem, ptr,
	sync::{
		LazyLock, Mutex,
		atomic::{AtomicU64, Ordering},
	},
};

use num_traits::ToPrimitive;

use crate::{
	abi::{self, map, pon_const_str, pon_none, return_null_with_error},
	intern::{intern, resolve},
	object::{PyObject, PyObjectHeader, PyType, PyUnicode, is_exact_type},
	rooted::Rooted,
	types::{dict, int, type_},
};

/// Dynamic code compilation mode accepted by Python's `compile` builtin.
#[repr(u8)]
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
pub enum DynCodeMode {
	/// Expression mode used by `eval`.
	Eval   = 0,
	/// Module/statement mode used by `exec`.
	Exec   = 1,
	/// Interactive single-input mode.  Pon currently executes it like `exec`.
	Single = 2,
}

impl DynCodeMode {
	#[must_use]
	pub const fn as_str(self) -> &'static str {
		match self {
			Self::Eval => "eval",
			Self::Exec => "exec",
			Self::Single => "single",
		}
	}

	fn from_str(value: &str) -> Option<Self> {
		match value {
			"eval" => Some(Self::Eval),
			"exec" => Some(Self::Exec),
			"single" => Some(Self::Single),
			_ => None,
		}
	}
}

/// Host-side compile validation request.
pub struct DynCompileRequest<'a> {
	pub source:   &'a str,
	pub filename: &'a str,
	pub mode:     DynCodeMode,
}

/// Host-side execution request.
pub struct DynExecuteRequest<'a> {
	pub source:   &'a str,
	pub filename: &'a str,
	pub mode:     DynCodeMode,
	pub globals:  *mut PyObject,
	pub locals:   *mut PyObject,
}

/// Validate dynamic source without running it.
pub type DynCompileHook = for<'a> fn(DynCompileRequest<'a>) -> Result<(), String>;
/// Compile and execute dynamic source.
pub type DynExecuteHook = for<'a> fn(DynExecuteRequest<'a>) -> Result<*mut PyObject, String>;
/// Parse dynamic source to a neutral `_ast` tree (`compile` with
/// `PyCF_ONLY_AST`, i.e. `ast.parse`).  `Err` means the source failed to
/// parse and surfaces as `SyntaxError`.
pub type DynAstParseHook =
	for<'a> fn(DynCompileRequest<'a>) -> Result<crate::native::AstNode, String>;

#[derive(Default)]
struct DynHooks {
	compile:   Option<DynCompileHook>,
	execute:   Option<DynExecuteHook>,
	ast_parse: Option<DynAstParseHook>,
}

static DYN_HOOKS: LazyLock<Mutex<DynHooks>> = LazyLock::new(|| Mutex::new(DynHooks::default()));

/// Install the host callbacks used by `compile`, `eval`, and `exec`.
pub fn set_dynamic_code_hooks(compile: DynCompileHook, execute: DynExecuteHook) {
	let mut hooks = DYN_HOOKS
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	hooks.compile = Some(compile);
	hooks.execute = Some(execute);
}

/// Install the host callback serving `compile(..., PyCF_ONLY_AST)`.
/// Separate from [`set_dynamic_code_hooks`] so embeddings without an AST
/// bridge (AoT products) keep the typed refusal.
pub fn set_ast_parse_hook(hook: DynAstParseHook) {
	let mut hooks = DYN_HOOKS
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	hooks.ast_parse = Some(hook);
}

#[repr(C)]
#[derive(Debug)]
pub struct PyCodeObject {
	/// Common object header; must remain first.
	pub ob_base: PyObjectHeader,
	source:      String,
	filename:    String,
	mode:        DynCodeMode,
}

unsafe impl Send for PyCodeObject {}

fn code_type() -> *mut PyType {
	static CODE_TYPE: LazyLock<usize> = LazyLock::new(|| {
		let mut ty = PyType::new(ptr::null(), "code", mem::size_of::<PyCodeObject>());
		ty.tp_getattro = Some(code_getattro);
		ty.tp_hash = Some(code_hash);
		ty.tp_richcmp = Some(code_richcmp);
		Box::into_raw(Box::new(ty)) as usize
	});
	*CODE_TYPE as *mut PyType
}

fn alloc_code_object(source: String, filename: String, mode: DynCodeMode) -> *mut PyObject {
	Box::into_raw(Box::new(PyCodeObject {
		ob_base: PyObjectHeader::new(code_type()),
		source,
		filename,
		mode,
	}))
	.cast::<PyObject>()
}

unsafe fn as_code_object<'a>(object: *mut PyObject) -> Option<&'a PyCodeObject> {
	if unsafe { !is_exact_type(object, code_type()) } {
		return None;
	}
	Some(unsafe { &*object.cast::<PyCodeObject>() })
}

/// Returns the private marshal payload for a source-backed Pon code object.
pub(crate) fn marshal_code_object_payload(object: *mut PyObject) -> Option<Vec<u8>> {
	let code = unsafe { as_code_object(object) }?;
	let mut payload = vec![0];
	append_marshal_string(&mut payload, &code.source)?;
	append_marshal_string(&mut payload, &code.filename)?;
	payload.push(code.mode as u8);
	Some(payload)
}

/// Reconstructs a source-backed Pon code object from its private marshal
/// payload.
pub(crate) fn unmarshal_code_object_payload(payload: &[u8]) -> Result<*mut PyObject, String> {
	if payload.first() != Some(&0) {
		return Err("invalid Pon source-code marshal payload".to_owned());
	}
	let mut offset = 1;
	let source = take_marshal_string(payload, &mut offset)?;
	let filename = take_marshal_string(payload, &mut offset)?;
	let mode = match payload.get(offset).copied() {
		Some(0) => DynCodeMode::Eval,
		Some(1) => DynCodeMode::Exec,
		Some(2) => DynCodeMode::Single,
		_ => return Err("invalid Pon code-object mode".to_owned()),
	};
	if offset + 1 != payload.len() {
		return Err("trailing bytes in Pon source-code marshal payload".to_owned());
	}
	Ok(alloc_code_object(source, filename, mode))
}

fn append_marshal_string(output: &mut Vec<u8>, value: &str) -> Option<()> {
	let length = u32::try_from(value.len()).ok()?;
	output.extend_from_slice(&length.to_le_bytes());
	output.extend_from_slice(value.as_bytes());
	Some(())
}

fn take_marshal_string(payload: &[u8], offset: &mut usize) -> Result<String, String> {
	let length_end = offset
		.checked_add(4)
		.ok_or_else(|| "invalid Pon code-object marshal payload".to_owned())?;
	let length_bytes: [u8; 4] = payload
		.get(*offset..length_end)
		.ok_or_else(|| "truncated Pon code-object marshal payload".to_owned())?
		.try_into()
		.map_err(|_| "invalid Pon code-object marshal payload".to_owned())?;
	*offset = length_end;
	let length = usize::try_from(u32::from_le_bytes(length_bytes))
		.map_err(|_| "Pon code-object string length is too large".to_owned())?;
	let end = offset
		.checked_add(length)
		.ok_or_else(|| "invalid Pon code-object marshal payload".to_owned())?;
	let value = payload
		.get(*offset..end)
		.ok_or_else(|| "truncated Pon code-object marshal payload".to_owned())?;
	*offset = end;
	String::from_utf8(value.to_vec())
		.map_err(|_| "Pon code-object marshal string is not UTF-8".to_owned())
}

unsafe extern "C" fn code_getattro(object: *mut PyObject, name: *mut PyObject) -> *mut PyObject {
	let Some(name) = (unsafe { type_::unicode_text(name) }) else {
		return return_null_with_error("code attribute name must be str");
	};
	let code = unsafe { &*object.cast::<PyCodeObject>() };
	match name {
		"__class__" => code_type().cast::<PyObject>(),
		"co_filename" => unsafe { pon_const_str(code.filename.as_ptr(), code.filename.len()) },
		"co_name" | "co_qualname" => unsafe { pon_const_str(b"<module>".as_ptr(), 8) },
		"co_argcount" | "co_posonlyargcount" | "co_kwonlyargcount" | "co_nlocals"
		| "co_stacksize" | "co_firstlineno" | "co_flags" => unsafe { abi::pon_const_int(0) },
		"co_consts" | "co_names" | "co_varnames" | "co_freevars" | "co_cellvars" => unsafe {
			abi::seq::pon_build_tuple(ptr::null_mut(), 0)
		},
		"co_code" | "co_linetable" | "co_exceptiontable" => unsafe {
			abi::str_::pon_const_bytes(ptr::null(), 0)
		},
		_ => unsafe { abi::pon_raise_attribute_error(object, intern(name)) },
	}
}

unsafe extern "C" fn code_richcmp(
	left: *mut PyObject,
	right: *mut PyObject,
	op: core::ffi::c_int,
) -> *mut PyObject {
	if op != 2 && op != 3 {
		return unsafe { crate::abi::pon_not_implemented() };
	}
	let equal = if unsafe { is_exact_type(right, code_type()) } {
		let left = unsafe { &*left.cast::<PyCodeObject>() };
		let right = unsafe { &*right.cast::<PyCodeObject>() };
		left.source == right.source && left.filename == right.filename && left.mode == right.mode
	} else {
		false
	};
	crate::types::bool_::from_bool(if op == 2 { equal } else { !equal })
}

unsafe extern "C" fn code_hash(object: *mut PyObject) -> isize {
	let code = unsafe { &*object.cast::<PyCodeObject>() };
	let mut hasher = std::collections::hash_map::DefaultHasher::new();
	code.source.hash(&mut hasher);
	code.filename.hash(&mut hasher);
	code.mode.hash(&mut hasher);
	let hash = hasher.finish() as isize;
	if hash == -1 { -2 } else { hash }
}

#[derive(Clone, Copy, Eq, PartialEq)]
enum GlobalsBindingKind {
	ModuleNamespace,
	DynExecGlobals,
}

#[derive(Clone, Copy)]
struct GlobalsBinding {
	module_name: u32,
	/// Address of the module object, or 0 if there was none. It identifies the
	/// module: a re-import can put another object under the same name.
	module:      usize,
	kind:        GlobalsBindingKind,
}

impl GlobalsBinding {
	fn store(self, name: u32, value: *mut PyObject) {
		if self.module == 0 {
			crate::import::store_module_attr(self.module_name, name, value);
		} else {
			// SAFETY: Bindings hold immortal module objects.
			unsafe { crate::import::store_attr_in(self.module as *mut PyObject, name, value) };
		}
	}

	fn delete(self, name: u32) {
		if self.module == 0 {
			crate::import::delete_module_attr(self.module_name, name);
		} else {
			// SAFETY: Bindings hold immortal module objects.
			unsafe { crate::import::delete_attr_in(self.module as *mut PyObject, name) };
		}
	}

	fn attrs(self) -> Option<Vec<(u32, *mut PyObject)>> {
		if self.module == 0 {
			crate::import::module_attrs_snapshot(self.module_name)
		} else {
			// SAFETY: Bindings hold immortal module objects.
			Some(unsafe { crate::import::attrs_of(self.module as *mut PyObject) })
		}
	}
}

#[derive(Default)]
struct GlobalsRegistry {
	/// Dicts of names without a module object.
	by_name:   HashMap<u32, usize>,
	by_module: HashMap<usize, usize>,
	by_dict:   HashMap<usize, GlobalsBinding>,
}

impl GlobalsRegistry {
	fn dict_of(&self, module_name: u32, module: usize) -> Option<usize> {
		if module == 0 {
			self.by_name.get(&module_name).copied()
		} else {
			self.by_module.get(&module).copied()
		}
	}

	fn bind(&mut self, dict_object: *mut PyObject, binding: GlobalsBinding) {
		if binding.module == 0 {
			self
				.by_name
				.insert(binding.module_name, dict_object as usize);
		} else {
			self.by_module.insert(binding.module, dict_object as usize);
		}
		self.by_dict.insert(dict_object as usize, binding);
	}
}

static GLOBALS_REGISTRY: LazyLock<Mutex<GlobalsRegistry>> =
	LazyLock::new(|| Mutex::new(GlobalsRegistry::default()));
static DYNEXEC_GLOBALS_SEQ: AtomicU64 = AtomicU64::new(0);
static SUSPENDED_GLOBAL_MIRRORS: LazyLock<Mutex<HashMap<u32, usize>>> =
	LazyLock::new(|| Mutex::new(HashMap::new()));

/// GC roots for module globals dictionaries returned by `globals()`.
pub(crate) fn rooted_globals_dicts() -> Vec<*mut PyObject> {
	let registry = GLOBALS_REGISTRY
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	registry
		.by_dict
		.keys()
		.copied()
		.map(|addr| addr as *mut PyObject)
		.collect()
}

fn argv_slice<'a>(
	argv: *mut *mut PyObject,
	argc: usize,
	name: &str,
) -> Result<&'a [*mut PyObject], String> {
	if argv.is_null() && argc != 0 {
		return Err(format!("{name}() received a NULL argv pointer"));
	}
	Ok(if argc == 0 {
		&[]
	} else {
		unsafe { core::slice::from_raw_parts(argv.cast_const(), argc) }
	})
}

unsafe fn str_text(object: *mut PyObject) -> Option<String> {
	let unicode_type = abi::runtime_unicode_type();
	if unicode_type.is_null() || unsafe { !is_exact_type(object, unicode_type) } {
		return None;
	}
	let unicode = unsafe { &*object.cast::<PyUnicode>() };
	if unicode.data.is_null() && unicode.len != 0 {
		return None;
	}
	let bytes = unsafe { core::slice::from_raw_parts(unicode.data, unicode.len) };
	core::str::from_utf8(bytes).ok().map(ToOwned::to_owned)
}

unsafe fn is_none(object: *mut PyObject) -> bool {
	let none_type = abi::runtime_none_type();
	!none_type.is_null() && unsafe { is_exact_type(object, none_type) }
}

fn const_str_object(value: &str) -> Result<*mut PyObject, String> {
	let object = unsafe { pon_const_str(value.as_ptr(), value.len()) };
	if object.is_null() {
		Err(format!("failed to allocate string '{value}'"))
	} else {
		Ok(object)
	}
}

fn empty_dict() -> Result<*mut PyObject, String> {
	let dict = unsafe { map::pon_build_map(ptr::null_mut(), 0) };
	if dict.is_null() {
		Err("failed to allocate dict".to_owned())
	} else {
		Ok(dict)
	}
}

unsafe fn require_dict(object: *mut PyObject, name: &str) -> Result<*mut PyObject, String> {
	if unsafe { dict::is_dict(object) } {
		Ok(object)
	} else {
		Err(format!("{name} must be a dict"))
	}
}

/// Other threads use namespace dicts too, so every access takes the dict's
/// lock. The key must exist already: waiting for the lock does not let a
/// collection proceed.
fn locked_dict_get(
	dict_object: *mut PyObject,
	key: *mut PyObject,
) -> Result<Option<*mut PyObject>, String> {
	let _guard = crate::sync::begin_critical_section(dict_object);
	// SAFETY: Callers pass a live dict and key.
	unsafe { dict::dict_get(dict_object, key) }
}

fn locked_dict_insert(
	dict_object: *mut PyObject,
	key: *mut PyObject,
	value: *mut PyObject,
) -> Result<(), String> {
	let _guard = crate::sync::begin_critical_section(dict_object);
	// SAFETY: Callers pass a live dict, key and value.
	unsafe { dict::dict_insert(dict_object, key, value) }.map(|_| ())
}

fn locked_dict_remove(dict_object: *mut PyObject, key: *mut PyObject) -> Result<(), String> {
	let _guard = crate::sync::begin_critical_section(dict_object);
	// SAFETY: Callers pass a live dict and key.
	unsafe { dict::dict_remove(dict_object, key) }.map(|_| ())
}

fn locked_dict_entries(dict_object: *mut PyObject) -> Result<Rooted<dict::DictEntry>, String> {
	let _guard = crate::sync::begin_critical_section(dict_object);
	// SAFETY: Callers pass a live dict.
	unsafe { dict::dict_entries_snapshot(dict_object) }
}

fn sync_module_attrs_into_dict(
	binding: GlobalsBinding,
	dict_object: *mut PyObject,
) -> Result<(), String> {
	for (name, value) in binding.attrs().unwrap_or_default() {
		if scratch_infra_key(name) {
			continue;
		}
		let Some(name_text) = resolve(name) else {
			continue;
		};
		let key = const_str_object(&name_text)?;
		locked_dict_insert(dict_object, key, value)?;
	}
	Ok(())
}

/// Dict of the module whose namespace `globals()`, `eval` and `exec` use: the
/// one that defines the calling function, or else the one whose body is
/// running.
fn module_globals_dict() -> Result<*mut PyObject, String> {
	let (name, module) =
		abi::current_global_module_context().unwrap_or_else(|| (intern("__main__"), ptr::null_mut()));
	module_namespace_dict(name, module)
}

/// Live namespace dict for one module, registered so mutations through it
/// sync back into the module's attrs (`globals()` for the active module,
/// `some_module.__dict__` for any module). `module` may be NULL if only the
/// name is known.
pub(crate) fn module_namespace_dict(
	module_name: u32,
	module: *mut PyObject,
) -> Result<*mut PyObject, String> {
	let module = if module.is_null() {
		crate::import::module_object_named(module_name).unwrap_or(ptr::null_mut())
	} else {
		module
	};
	let registered = || {
		let registry = GLOBALS_REGISTRY
			.lock()
			.unwrap_or_else(|poison| poison.into_inner());
		let dict_addr = registry.dict_of(module_name, module as usize)?;
		let binding = registry.by_dict.get(&dict_addr).copied()?;
		Some((dict_addr as *mut PyObject, binding))
	};
	let (dict_object, binding) = if let Some(registered) = registered() {
		registered
	} else {
		let dict_object = empty_dict()?;
		let binding = GlobalsBinding {
			module_name,
			module: module as usize,
			kind: GlobalsBindingKind::ModuleNamespace,
		};
		let mut registry = GLOBALS_REGISTRY
			.lock()
			.unwrap_or_else(|poison| poison.into_inner());
		if registry.dict_of(module_name, module as usize).is_none() {
			registry.bind(dict_object, binding);
		}
		drop(registry);
		// It may be one that another thread has just registered.
		registered().ok_or("namespace dict is not registered")?
	};
	// The dict is registered first, so that stores to the module reach it while
	// it is filled in.
	if binding.kind == GlobalsBindingKind::ModuleNamespace {
		sync_module_attrs_into_dict(binding, dict_object)?;
	}
	Ok(dict_object)
}

/// Value bound in `module`'s registered namespace dict, or `None` when
/// no dict was ever materialized or it lacks `name`. Read-only peek that
/// never creates the dict: module attr lookups fall back here so dict-only
/// bindings (e.g. `vars(mod)["k"] = v`) resolve like CPython, where the
/// module `__dict__` IS the attribute namespace.
pub(crate) fn peek_module_namespace_value(
	module: *mut PyObject,
	name: &str,
) -> Option<*mut PyObject> {
	let dict_addr = module_dict(0, module)?;
	let key = const_str_object(name).ok()?;
	locked_dict_get(dict_addr as *mut PyObject, key)
		.ok()
		.flatten()
}

fn binding_for_dict(dict_object: *mut PyObject) -> Option<GlobalsBinding> {
	GLOBALS_REGISTRY
		.lock()
		.unwrap_or_else(|poison| poison.into_inner())
		.by_dict
		.get(&(dict_object as usize))
		.copied()
}

fn key_name_id(key: *mut PyObject) -> Option<u32> {
	let text = unsafe { str_text(key) }?;
	Some(intern(&text))
}

fn module_dict(module_name: u32, module: *mut PyObject) -> Option<usize> {
	let module = if module.is_null() {
		crate::import::module_object_named(module_name).unwrap_or(ptr::null_mut())
	} else {
		module
	};
	GLOBALS_REGISTRY
		.lock()
		.unwrap_or_else(|poison| poison.into_inner())
		.dict_of(module_name, module as usize)
}

fn scratch_infra_key(name: u32) -> bool {
	resolve(name).is_some_and(|name| name.starts_with(EVAL_RESULT_PREFIX))
}

const EVAL_RESULT_PREFIX: &str = "__pon_dyn_eval_result_";

/// Global that the host's `eval` code assigns its value to. Threads that
/// evaluate in the same module must not get each other's.
#[must_use]
pub fn eval_result_name() -> String {
	format!("{EVAL_RESULT_PREFIX}{:x}", crate::thread::current_thread_key())
}

/// Takes the value that the `eval` code just run by this thread has assigned.
#[must_use]
pub fn take_eval_result() -> Option<*mut PyObject> {
	let name = intern(&eval_result_name());
	let (module_name, module) = abi::current_global_module_context()?;
	if module.is_null() {
		let value = crate::import::module_attr(module_name, name)?;
		crate::import::delete_module_attr(module_name, name);
		Some(value)
	} else {
		let value = crate::import::module_object_attr(module, name)?;
		crate::import::delete_module_object_attr(module, name);
		Some(value)
	}
}

fn global_mirror_suspended(module_name: u32) -> bool {
	SUSPENDED_GLOBAL_MIRRORS
		.lock()
		.unwrap_or_else(|poison| poison.into_inner())
		.contains_key(&module_name)
}

fn global_mirror_blocked(module_name: u32) -> bool {
	global_mirror_suspended(module_name)
		&& crate::abi::current_defining_module() != Some(module_name)
}

/// Mirror a compiled global store into `module_name`'s previously-returned
/// globals dict (defining-module scoping: the store may target a module other
/// than the active one when a cross-module function body rebinds a global).
pub(crate) fn sync_global_store_for_module(
	(module_name, module): (u32, *mut PyObject),
	name: u32,
	value: *mut PyObject,
) {
	if value.is_null() || global_mirror_blocked(module_name) {
		return;
	}
	let Some(dict_addr) = module_dict(module_name, module) else {
		return;
	};
	if scratch_infra_key(name) {
		return;
	}
	let Some(name_text) = resolve(name) else {
		return;
	};
	if let Ok(key) = const_str_object(&name_text) {
		let _ = locked_dict_insert(dict_addr as *mut PyObject, key, value);
	}
}

/// Mirror a compiled global deletion into `module_name`'s previously-returned
/// globals dict (defining-module scoping, matching
/// `sync_global_store_for_module`).
pub(crate) fn sync_global_delete_for_module(
	(module_name, module): (u32, *mut PyObject),
	name: u32,
) {
	if global_mirror_blocked(module_name) {
		return;
	}
	let Some(dict_addr) = module_dict(module_name, module) else {
		return;
	};
	if scratch_infra_key(name) {
		return;
	}
	let Some(name_text) = resolve(name) else {
		return;
	};
	if let Ok(key) = const_str_object(&name_text) {
		let _ = locked_dict_remove(dict_addr as *mut PyObject, key);
	}
}

/// Called by dict item-assignment helpers after a successful write.
pub(crate) fn sync_globals_dict_set(
	dict_object: *mut PyObject,
	key: *mut PyObject,
	value: *mut PyObject,
) {
	if dict_object.is_null() || value.is_null() {
		return;
	}
	let Some(binding) = binding_for_dict(dict_object) else {
		return;
	};
	let Some(name) = key_name_id(key) else {
		return;
	};
	if binding.kind == GlobalsBindingKind::ModuleNamespace || !scratch_infra_key(name) {
		binding.store(name, value);
	}
}

/// Called by dict item-deletion helpers after a successful delete.
pub(crate) fn sync_globals_dict_delete(dict_object: *mut PyObject, key: *mut PyObject) {
	if dict_object.is_null() {
		return;
	}
	let Some(binding) = binding_for_dict(dict_object) else {
		return;
	};
	let Some(name) = key_name_id(key) else {
		return;
	};
	if binding.kind == GlobalsBindingKind::ModuleNamespace || !scratch_infra_key(name) {
		binding.delete(name);
	}
}

/// Called by `dict.update` after a successful bulk write. The write itself has
/// already mirrored each item (`sync_globals_dict_set`). Copying the whole dict
/// into a module would bring back bindings that are out of date.
pub(crate) fn sync_globals_dict_bulk(dict_object: *mut PyObject) {
	if dict_object.is_null() {
		return;
	}
	if let Some(binding) = binding_for_dict(dict_object)
		&& binding.kind == GlobalsBindingKind::DynExecGlobals
	{
		let _ = restore_backing_module_to_globals(binding, dict_object);
	}
}

/// Dynamic-compile failure split by Python-visible type: `Syntax` raises a
/// catchable `SyntaxError` (the parse/lower pipeline rejected the source);
/// `Unavailable` stays on the untyped diagnostic path (no compile hook is
/// installed in this embedding, an embedder defect rather than user code).
enum CompileError {
	Syntax(String),
	Unavailable(String),
}

fn raise_compile_error(error: CompileError) -> *mut PyObject {
	match error {
		CompileError::Syntax(message) => raise_dyn_syntax_error(&message),
		CompileError::Unavailable(message) => return_null_with_error(message),
	}
}

fn raise_dyn_type_error(message: &str) -> *mut PyObject {
	abi::exc::raise_kind_error_text(crate::types::exc::ExceptionKind::TypeError, message)
}

fn raise_dyn_value_error(message: &str) -> *mut PyObject {
	abi::exc::raise_kind_error_text(crate::types::exc::ExceptionKind::ValueError, message)
}

fn raise_dyn_syntax_error(message: &str) -> *mut PyObject {
	abi::exc::raise_kind_error_text(crate::types::exc::ExceptionKind::SyntaxError, message)
}

fn compile_source(
	source: String,
	filename: String,
	mode: DynCodeMode,
) -> Result<*mut PyObject, CompileError> {
	let hook = DYN_HOOKS
		.lock()
		.unwrap_or_else(|poison| poison.into_inner())
		.compile;
	let Some(hook) = hook else {
		return Err(CompileError::Unavailable(
			"dynamic code compilation is not available in this runtime".to_owned(),
		));
	};
	hook(DynCompileRequest { source: &source, filename: &filename, mode })
		.map_err(CompileError::Syntax)?;
	Ok(alloc_code_object(source, filename, mode))
}

/// Source-encoding classes the PEP 263 decoder understands.  CPython accepts
/// any registered codec; pon supports the encodings that appear in practice
/// (UTF-8 default, the Latin-1 family, ASCII) and reports the rest as
/// `SyntaxError: unknown encoding`.
enum SourceEncoding {
	Utf8,
	Latin1,
	Ascii,
	Unknown,
}

fn normalize_source_encoding(cookie: &str) -> SourceEncoding {
	let normalized = cookie.to_ascii_lowercase().replace('_', "-");
	match normalized.as_str() {
		"utf-8" | "utf8" => SourceEncoding::Utf8,
		"latin-1" | "latin1" | "latin" | "l1" | "iso-8859-1" | "iso8859-1" | "iso-latin-1"
		| "8859" | "cp819" => SourceEncoding::Latin1,
		"ascii" | "us-ascii" | "646" => SourceEncoding::Ascii,
		_ => SourceEncoding::Unknown,
	}
}

/// PEP 263 cookie scan: a comment on line 1 (or line 2 when line 1 is blank
/// or comment-only) matching `coding[:=][ \t]*([-_.a-zA-Z0-9]+)`.
fn source_coding_cookie(bytes: &[u8]) -> Option<String> {
	let mut lines = bytes.split(|&b| b == b'\n');
	for _ in 0..2 {
		let line = lines.next()?;
		if let Some(cookie) = line_coding_cookie(line) {
			return Some(cookie);
		}
		match line
			.iter()
			.position(|&b| !matches!(b, b' ' | b'\t' | b'\x0c' | b'\r'))
		{
			// Blank line or bare comment: the cookie may still be on line 2.
			None => {},
			Some(index) if line[index] == b'#' => {},
			// Real code before any cookie: no declaration possible.
			Some(_) => return None,
		}
	}
	None
}

fn line_coding_cookie(line: &[u8]) -> Option<String> {
	let start = line
		.iter()
		.position(|&b| !matches!(b, b' ' | b'\t' | b'\x0c'))?;
	if line[start] != b'#' {
		return None;
	}
	let comment = &line[start..];
	let mut index = 0;
	while index + 7 <= comment.len() {
		if &comment[index..index + 6] == b"coding" && matches!(comment[index + 6], b':' | b'=') {
			let mut cursor = index + 7;
			while cursor < comment.len() && matches!(comment[cursor], b' ' | b'\t') {
				cursor += 1;
			}
			let name_start = cursor;
			while cursor < comment.len()
				&& (comment[cursor].is_ascii_alphanumeric()
					|| matches!(comment[cursor], b'-' | b'_' | b'.'))
			{
				cursor += 1;
			}
			if cursor > name_start {
				// The character class above is pure ASCII; from_utf8 cannot fail.
				return core::str::from_utf8(&comment[name_start..cursor])
					.ok()
					.map(str::to_owned);
			}
			return None;
		}
		index += 1;
	}
	None
}

/// PEP 263 source-bytes decoding for `compile`/`eval`/`exec` and source
/// module loading: honors a UTF-8 BOM and a coding cookie on the first two
/// lines, defaulting to UTF-8.  `Err` carries CPython's SyntaxError message
/// shapes (`Non-UTF-8 code starting with ...` for undeclared non-UTF-8
/// bytes, `unknown encoding: ...` for unsupported cookies).
pub fn decode_python_source(bytes: &[u8], filename: &str) -> Result<String, String> {
	let (bytes, bom) = match bytes {
		[0xef, 0xbb, 0xbf, rest @ ..] => (rest, true),
		_ => (bytes, false),
	};
	let declared = source_coding_cookie(bytes);
	let encoding = match &declared {
		Some(cookie) => normalize_source_encoding(cookie),
		None => SourceEncoding::Utf8,
	};
	match encoding {
        SourceEncoding::Unknown => Err(format!("unknown encoding: {}", declared.unwrap_or_default())),
        SourceEncoding::Latin1 | SourceEncoding::Ascii if bom => Err(format!(
            "encoding problem: {} with BOM",
            declared.unwrap_or_default()
        )),
        SourceEncoding::Latin1 => Ok(bytes.iter().map(|&b| char::from(b)).collect()),
        SourceEncoding::Ascii => match bytes.iter().position(|&b| b >= 0x80) {
            None => {
                // All-ASCII bytes are valid UTF-8 by construction.
                Ok(core::str::from_utf8(bytes).unwrap_or_default().to_owned())
            }
            Some(index) => Err(format!(
                "(unicode error) 'ascii' codec can't decode byte 0x{:02x} in position {index}: ordinal not in range(128)",
                bytes[index]
            )),
        },
        SourceEncoding::Utf8 => core::str::from_utf8(bytes).map(str::to_owned).map_err(|error| {
            let index = error.valid_up_to();
            let byte = bytes[index];
            if declared.is_some() {
                format!("(unicode error) 'utf-8' codec can't decode byte 0x{byte:02x} in position {index}: invalid start byte")
            } else {
                let line = bytes[..index].iter().filter(|&&b| b == b'\n').count() + 1;
                format!(
                    "Non-UTF-8 code starting with '\\x{byte:02x}' in file {filename} on line {line}, but no encoding declared; see https://peps.python.org/pep-0263/ for details"
                )
            }
        }),
    }
}

/// Extracts dynamic source text from a `str` or bytes-like argument.
/// `Ok(None)`: the argument is neither (the caller raises its own
/// TypeError).  `Err`: a PEP 263 decode failure, already CPython-shaped for
/// `SyntaxError`.
unsafe fn source_text_arg(object: *mut PyObject, filename: &str) -> Result<Option<String>, String> {
	if let Some(text) = unsafe { str_text(object) } {
		return Ok(Some(text));
	}
	match crate::abi::str_::expect_bytes_like(object) {
		Ok(bytes) => {
			// compile(bytes, ...) reports codec errors, unlike a source file
			// read directly by the interpreter.
			if let Err(err) = core::str::from_utf8(&bytes) {
				if source_coding_cookie(&bytes).is_none() {
					let prefix = &bytes[..err.valid_up_to()];
					let line = prefix.iter().filter(|&&b| b == b'\n').count() + 1;
					let start = prefix.iter().rposition(|&b| b == b'\n').map_or(0, |i| i + 1);
					let input = bytes[start..].split(|&b| b == b'\n').next().unwrap_or_default();
					if let Err(crate::native::codecs::CoreError::Decode(message)) =
						crate::native::codecs::utf8_decode_core(input, "strict", true)
					{
						return Err(format!("(unicode error) {message} ({filename}, line {line})"));
					}
				}
			}
			decode_python_source(&bytes, filename).map(Some)
		},
		Err(_) => Ok(None),
	}
}

struct GlobalMirrorGuard {
	module_name: u32,
}

impl GlobalMirrorGuard {
	fn enter(module_name: u32) -> Self {
		let mut mirrors = SUSPENDED_GLOBAL_MIRRORS
			.lock()
			.unwrap_or_else(|poison| poison.into_inner());
		*mirrors.entry(module_name).or_insert(0) += 1;
		Self { module_name }
	}
}

impl Drop for GlobalMirrorGuard {
	fn drop(&mut self) {
		let mut mirrors = SUSPENDED_GLOBAL_MIRRORS
			.lock()
			.unwrap_or_else(|poison| poison.into_inner());
		if let Some(count) = mirrors.get_mut(&self.module_name) {
			*count -= 1;
			if *count == 0 {
				mirrors.remove(&self.module_name);
			}
		}
	}
}

fn execute_code(
	code: &PyCodeObject,
	globals: *mut PyObject,
	locals: *mut PyObject,
) -> Result<*mut PyObject, String> {
	let hook = DYN_HOOKS
		.lock()
		.unwrap_or_else(|poison| poison.into_inner())
		.execute;
	let Some(hook) = hook else {
		return Err("dynamic code execution is not available in this runtime".to_owned());
	};
	if let Some(binding) = execution_context_module(globals, locals) {
		execute_registered_code(code, hook, binding, globals, locals)
	} else {
		execute_plain_dict_code(code, hook, globals, locals)
	}
}

fn execute_registered_code(
	code: &PyCodeObject,
	hook: DynExecuteHook,
	binding: GlobalsBinding,
	globals: *mut PyObject,
	locals: *mut PyObject,
) -> Result<*mut PyObject, String> {
	if unsafe { dict::is_dict(globals) } {
		copy_dict_to_module(globals, binding)?;
	}
	if locals != globals && unsafe { dict::is_dict(locals) } {
		copy_dict_to_module(locals, binding)?;
	}
	let context = if binding.module == 0 {
		resolve(binding.module_name)
			.filter(|name| crate::import::begin_module_execution(name).is_ok())
			.map(|_| binding.module_name)
	} else {
		// SAFETY: Bindings hold immortal module objects.
		Some(unsafe { crate::import::begin_module_object_execution(binding.module as *mut PyObject) })
	};
	let result = hook(DynExecuteRequest {
		source: &code.source,
		filename: &code.filename,
		mode: code.mode,
		globals,
		locals,
	});
	if let Some(name) = context {
		crate::import::end_module_execution_id(name);
	}
	if unsafe { dict::is_dict(globals) } {
		sync_module_attrs_into_dict(binding, globals)?;
	}
	if locals != globals && unsafe { dict::is_dict(locals) } {
		sync_module_attrs_into_dict(binding, locals)?;
	}
	finish_execute_result(result)
}

fn execute_plain_dict_code(
	code: &PyCodeObject,
	hook: DynExecuteHook,
	globals: *mut PyObject,
	locals: *mut PyObject,
) -> Result<*mut PyObject, String> {
	let binding = ensure_dynexec_globals_binding(globals)?;
	let module_name = binding.module_name;
	let globals_keys_before = dict_key_ids(globals)?;
	let locals_keys_before = (locals != globals)
		.then(|| dict_key_ids(locals))
		.transpose()?;

	restore_backing_module_to_globals(binding, globals)?;
	if locals != globals {
		copy_dict_to_module(locals, binding)?;
	}
	let seeded_name = seed_builtin_name_if_missing(module_name)?;

	let module_text = resolve(module_name)
		.ok_or_else(|| format!("dynamic backing module {module_name} is not interned"))?;
	let result = {
		let _mirror_guard = (locals != globals).then(|| GlobalMirrorGuard::enter(module_name));
		crate::import::begin_module_execution(&module_text)?;
		let result = hook(DynExecuteRequest {
			source: &code.source,
			filename: &code.filename,
			mode: code.mode,
			globals,
			locals,
		});
		crate::import::end_module_execution(&module_text);
		result
	};

	sync_plain_module_attrs(
		module_name,
		globals,
		locals,
		&globals_keys_before,
		locals_keys_before.as_ref(),
		seeded_name,
	)?;
	restore_backing_module_to_globals(binding, globals)?;
	finish_execute_result(result)
}

fn execution_context_module(
	globals: *mut PyObject,
	locals: *mut PyObject,
) -> Option<GlobalsBinding> {
	binding_for_dict(globals)
		.filter(|binding| binding.kind == GlobalsBindingKind::ModuleNamespace)
		.or_else(|| {
			(locals != globals).then(|| {
				binding_for_dict(locals)
					.filter(|binding| binding.kind == GlobalsBindingKind::ModuleNamespace)
			})?
		})
}

fn ensure_dynexec_globals_binding(globals: *mut PyObject) -> Result<GlobalsBinding, String> {
	if let Some(binding) = binding_for_dict(globals) {
		return Ok(binding);
	}
	let sequence = DYNEXEC_GLOBALS_SEQ.fetch_add(1, Ordering::Relaxed);
	let module_text = format!("\0pon_dyn_globals:{sequence}");
	let module_name = crate::import::create_dynexec_backing_module(&module_text)?;
	let binding = GlobalsBinding {
		module_name,
		module: crate::import::module_object_named(module_name).map_or(0, |module| module as usize),
		kind: GlobalsBindingKind::DynExecGlobals,
	};
	let mut registry = GLOBALS_REGISTRY
		.lock()
		.unwrap_or_else(|poison| poison.into_inner());
	if let Some(binding) = registry.by_dict.get(&(globals as usize)).copied() {
		return Ok(binding);
	}
	registry.bind(globals, binding);
	Ok(binding)
}

fn dict_key_ids(dict_object: *mut PyObject) -> Result<HashSet<u32>, String> {
	let entries = locked_dict_entries(dict_object)?;
	let mut keys = HashSet::with_capacity(entries.len());
	for entry in entries {
		if let Some(name) = key_name_id(entry.key) {
			keys.insert(name);
		}
	}
	Ok(keys)
}

fn insert_name_into_dict(
	dict_object: *mut PyObject,
	name: u32,
	value: *mut PyObject,
) -> Result<(), String> {
	let Some(name_text) = resolve(name) else {
		return Ok(());
	};
	let key = const_str_object(&name_text)?;
	locked_dict_insert(dict_object, key, value)?;
	if let Some(binding) = binding_for_dict(dict_object)
		&& binding.kind == GlobalsBindingKind::DynExecGlobals
		&& !scratch_infra_key(name)
	{
		binding.store(name, value);
	}
	Ok(())
}

fn delete_name_from_dict(dict_object: *mut PyObject, name: u32) -> Result<(), String> {
	let Some(name_text) = resolve(name) else {
		return Ok(());
	};
	let key = const_str_object(&name_text)?;
	locked_dict_remove(dict_object, key)?;
	if let Some(binding) = binding_for_dict(dict_object)
		&& binding.kind == GlobalsBindingKind::DynExecGlobals
		&& !scratch_infra_key(name)
	{
		binding.delete(name);
	}
	Ok(())
}

fn restore_backing_module_to_globals(
	binding: GlobalsBinding,
	globals: *mut PyObject,
) -> Result<(), String> {
	let globals_keys = dict_key_ids(globals)?;
	if let Some(attrs) = binding.attrs() {
		for (name, _) in attrs {
			if scratch_infra_key(name) || !globals_keys.contains(&name) {
				binding.delete(name);
			}
		}
	}
	copy_dict_to_module(globals, binding)?;
	Ok(())
}

fn seed_builtin_name_if_missing(module_name: u32) -> Result<Option<*mut PyObject>, String> {
	let name_key = intern("__name__");
	if crate::import::module_attr(module_name, name_key).is_some() {
		return Ok(None);
	}
	let value = const_str_object("builtins")?;
	crate::import::store_module_attr(module_name, name_key, value);
	Ok(Some(value))
}

fn seeded_builtin_name(
	name: u32,
	value: *mut PyObject,
	seeded_name: Option<*mut PyObject>,
) -> bool {
	name == intern("__name__") && seeded_name == Some(value)
}

fn sync_plain_module_attrs(
	module_name: u32,
	globals: *mut PyObject,
	locals: *mut PyObject,
	globals_keys_before: &HashSet<u32>,
	locals_keys_before: Option<&HashSet<u32>>,
	seeded_name: Option<*mut PyObject>,
) -> Result<(), String> {
	let Some(attrs) = crate::import::module_attrs_snapshot(module_name) else {
		return Ok(());
	};
	let present_keys: HashSet<u32> = attrs.iter().map(|(name, _)| *name).collect();
	if locals == globals {
		for &name in globals_keys_before {
			if !scratch_infra_key(name) && !present_keys.contains(&name) {
				delete_name_from_dict(globals, name)?;
			}
		}
	} else {
		if let Some(locals_keys) = locals_keys_before {
			for &name in locals_keys {
				if !scratch_infra_key(name) && !present_keys.contains(&name) {
					delete_name_from_dict(locals, name)?;
				}
			}
		}
		for &name in globals_keys_before {
			if locals_keys_before.is_some_and(|keys| keys.contains(&name)) {
				continue;
			}
			if !scratch_infra_key(name) && !present_keys.contains(&name) {
				delete_name_from_dict(globals, name)?;
			}
		}
	}
	let current_globals_keys = dict_key_ids(globals)?;
	for (name, value) in attrs {
		if scratch_infra_key(name) || seeded_builtin_name(name, value, seeded_name) {
			continue;
		}
		let target = if locals == globals {
			globals
		} else if locals_keys_before.is_some_and(|keys| keys.contains(&name)) {
			locals
		} else if current_globals_keys.contains(&name) || globals_keys_before.contains(&name) {
			globals
		} else {
			locals
		};
		insert_name_into_dict(target, name, value)?;
	}
	Ok(())
}

fn finish_execute_result(result: Result<*mut PyObject, String>) -> Result<*mut PyObject, String> {
	let result = result?;
	if result.is_null() {
		Err("dynamic code execution returned NULL".to_owned())
	} else {
		Ok(result)
	}
}

fn copy_dict_to_module(dict_object: *mut PyObject, binding: GlobalsBinding) -> Result<(), String> {
	let entries = locked_dict_entries(dict_object)?;
	for entry in entries {
		let Some(name) = key_name_id(entry.key) else {
			continue;
		};
		binding.store(name, entry.value);
	}
	Ok(())
}

fn namespace_args(
	args: &[*mut PyObject],
	name: &str,
) -> Result<(*mut PyObject, *mut PyObject), String> {
	if args.len() > 3 {
		return Err(format!("{name}() expected at most 3 arguments, got {}", args.len()));
	}
	let globals = if let Some(&globals) = args.get(1) {
		if unsafe { is_none(globals) } {
			module_globals_dict()?
		} else {
			unsafe { require_dict(globals, "globals")? }
		}
	} else {
		module_globals_dict()?
	};
	let locals = if let Some(&locals) = args.get(2) {
		if unsafe { is_none(locals) } {
			globals
		} else {
			unsafe { require_dict(locals, "locals")? }
		}
	} else {
		globals
	};
	Ok((globals, locals))
}

/// CPython `PyCF_ONLY_AST` (`ast.PyCF_ONLY_AST` / `_ast` re-export): compile
/// to an AST object instead of a code object.  With an installed
/// [`DynAstParseHook`] the host parses the source and the `_ast` builder
/// materializes real node trees; without one (AoT products) the typed
/// refusal below stands.
const PYCF_ONLY_AST: i64 = 0x400;

#[unsafe(no_mangle)]
pub unsafe extern "C" fn builtin_compile(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let args = match argv_slice(argv, argc, "compile") {
		Ok(args) => args,
		Err(message) => return return_null_with_error(message),
	};
	// `compile(source, filename, mode, flags=0, dont_inherit=False,
	// optimize=-1, *, _feature_version=-1)`: the keyword binder flattens the
	// full signature to seven slots (absent = NULL); positional callers pass
	// three to six.  `dont_inherit`/`optimize`/`_feature_version` select
	// CPython pipeline variants pon does not model and are accepted unread
	// (`ast.parse` passes their defaults).  Of the remaining flag bits only
	// `PyCF_ONLY_AST` is honored; `PyCF_TYPE_COMMENTS`/`ALLOW_TOP_LEVEL_AWAIT`
	// /`OPTIMIZED_AST` are accepted unread.
	if args.len() < 3 || args.len() > 7 {
		return raise_dyn_type_error(&format!(
			"compile() expected 3 to 6 arguments, got {}",
			args.len()
		));
	}
	let Some(filename) = (unsafe { str_text(args[1]) }) else {
		return raise_dyn_type_error("compile() arg 2 must be a string");
	};
	let Some(mode_text) = (unsafe { str_text(args[2]) }) else {
		return raise_dyn_type_error("compile() arg 3 must be a string");
	};
	let source = match unsafe { source_text_arg(args[0], &filename) } {
		Ok(Some(source)) => source,
		Ok(None) => {
			return raise_dyn_type_error("compile() arg 1 must be a string, bytes or AST object");
		},
		Err(message) => return raise_dyn_syntax_error(&message),
	};
	let flags = match optional_int_arg(args, 3, "flags") {
		Ok(flags) => flags,
		Err(message) => return raise_dyn_type_error(&message),
	};
	let Some(mode) = DynCodeMode::from_str(&mode_text) else {
		return raise_dyn_value_error("compile() mode must be 'exec', 'eval' or 'single'");
	};
	if flags & PYCF_ONLY_AST != 0 {
		return compile_only_ast(&source, &filename, mode);
	}
	match compile_source(source, filename, mode) {
		Ok(code) => code,
		Err(error) => raise_compile_error(error),
	}
}

/// `compile(source, filename, mode, PyCF_ONLY_AST)`: host hook parses to a
/// neutral tree, the `_ast` builder materializes node objects.  Parse
/// failures raise `SyntaxError`; builder failures surface through the
/// standard dynamic-code error path.
fn compile_only_ast(source: &str, filename: &str, mode: DynCodeMode) -> *mut PyObject {
	let hook = {
		let hooks = DYN_HOOKS
			.lock()
			.unwrap_or_else(|poison| poison.into_inner());
		hooks.ast_parse
	};
	let Some(hook) = hook else {
		const MESSAGE: &str = "pon does not support compile() with ast.PyCF_ONLY_AST (ast.parse) in \
		                       this embedding; only code-object compilation is available";
		return abi::exc::raise_kind_error_text(
			crate::types::exc::ExceptionKind::NotImplementedError,
			MESSAGE,
		);
	};
	match hook(DynCompileRequest { source, filename, mode }) {
		Ok(tree) => match crate::native::build_ast_object(&tree) {
			Ok(object) => object,
			Err(message) => return_null_with_error(message),
		},
		Err(message) => {
			abi::exc::raise_kind_error_text(crate::types::exc::ExceptionKind::SyntaxError, &message)
		},
	}
}

/// Reads an optional int slot from a flattened native argv: absent (short
/// argv), NULL (keyword-binder fill), and None all mean "default 0".
fn optional_int_arg(args: &[*mut PyObject], index: usize, name: &str) -> Result<i64, String> {
	let Some(&object) = args.get(index) else {
		return Ok(0);
	};
	if object.is_null() {
		return Ok(0);
	}
	if let Some(value) = int_of(object) {
		return Ok(value);
	}
	if unsafe { is_none(object) } {
		return Ok(0);
	}
	Err(format!("compile() {name} must be an int"))
}

/// Tagged-immediate-aware i64 extraction (the `_collections` idiom).
fn int_of(object: *mut PyObject) -> Option<i64> {
	unsafe { crate::types::int::to_i64(object) }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn builtin_eval(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let args = match argv_slice(argv, argc, "eval") {
		Ok(args) => args,
		Err(message) => return return_null_with_error(message),
	};
	if args.is_empty() {
		return raise_dyn_type_error("eval() expected at least 1 argument, got 0");
	}
	let (globals, locals) = match namespace_args(args, "eval") {
		Ok(namespaces) => namespaces,
		Err(message) => return raise_dyn_type_error(&message),
	};
	let code_object = if let Some(code) = unsafe { as_code_object(args[0]) } {
		code
	} else {
		let source = match unsafe { source_text_arg(args[0], "<string>") } {
			Ok(Some(source)) => source,
			Ok(None) => {
				return raise_dyn_type_error("eval() arg 1 must be a string, bytes or code object");
			},
			Err(message) => return raise_dyn_syntax_error(&message),
		};
		let code = match compile_source(source, "<string>".to_owned(), DynCodeMode::Eval) {
			Ok(code) => code,
			Err(error) => return raise_compile_error(error),
		};
		unsafe { &*code.cast::<PyCodeObject>() }
	};
	match execute_code(code_object, globals, locals) {
		Ok(result) => result,
		Err(message) => return_null_with_error(message),
	}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn builtin_exec(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let args = match argv_slice(argv, argc, "exec") {
		Ok(args) => args,
		Err(message) => return return_null_with_error(message),
	};
	if args.is_empty() {
		return raise_dyn_type_error("exec() expected at least 1 argument, got 0");
	}
	let (globals, locals) = match namespace_args(args, "exec") {
		Ok(namespaces) => namespaces,
		Err(message) => return raise_dyn_type_error(&message),
	};
	let code_object = if let Some(code) = unsafe { as_code_object(args[0]) } {
		code
	} else {
		let source = match unsafe { source_text_arg(args[0], "<string>") } {
			Ok(Some(source)) => source,
			Ok(None) => {
				return raise_dyn_type_error("exec() arg 1 must be a string, bytes or code object");
			},
			Err(message) => return raise_dyn_syntax_error(&message),
		};
		let code = match compile_source(source, "<string>".to_owned(), DynCodeMode::Exec) {
			Ok(code) => code,
			Err(error) => return raise_compile_error(error),
		};
		unsafe { &*code.cast::<PyCodeObject>() }
	};
	match execute_code(code_object, globals, locals) {
		Ok(_) => unsafe { pon_none() },
		Err(message) => return_null_with_error(message),
	}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn builtin_globals(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let args = match argv_slice(argv, argc, "globals") {
		Ok(args) => args,
		Err(message) => return return_null_with_error(message),
	};
	if !args.is_empty() {
		return return_null_with_error(format!(
			"globals() expected no arguments, got {}",
			args.len()
		));
	}
	match module_globals_dict() {
		Ok(dict) => dict,
		Err(message) => return_null_with_error(message),
	}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn builtin_locals(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let args = match argv_slice(argv, argc, "locals") {
		Ok(args) => args,
		Err(message) => return return_null_with_error(message),
	};
	if !args.is_empty() {
		return return_null_with_error(format!("locals() expected no arguments, got {}", args.len()));
	}
	match module_globals_dict() {
		Ok(dict) => dict,
		Err(message) => return_null_with_error(message),
	}
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn builtin_dunder_import(
	argv: *mut *mut PyObject,
	argc: usize,
) -> *mut PyObject {
	let args = match argv_slice(argv, argc, "__import__") {
		Ok(args) => args,
		Err(message) => return return_null_with_error(message),
	};
	if args.is_empty() || args.len() > 5 {
		return return_null_with_error(format!(
			"__import__() expected 1 to 5 arguments, got {}",
			args.len()
		));
	}
	let Some(name) = (unsafe { str_text(args[0]) }) else {
		return return_null_with_error("__import__() name must be str");
	};
	let level = match args.get(4) {
		// Keyword binding fills absent optionals with None (CPython default 0).
		Some(&level_object) if unsafe { !is_none(level_object) } => {
			match unsafe { int::to_bigint(level_object) }.and_then(|value| value.to_u32()) {
				Some(level) => level,
				None => return return_null_with_error("__import__() level must be int"),
			}
		},
		_ => 0,
	};
	let fromlist = args
		.get(3)
		.copied()
		.filter(|&fromlist| !fromlist.is_null() && unsafe { !is_none(fromlist) });
	let wants_leaf = match fromlist.map(|fromlist| unsafe { abi::pon_is_true(fromlist) }) {
		None | Some(0) => false,
		Some(truth) if truth < 0 => return ptr::null_mut(),
		Some(_) => true,
	};
	let name_id = intern(&name);
	// `pon_import_name` only asks whether there are names.
	let names = [name_id];
	let names = if wants_leaf { &names[..] } else { &[] };
	let module =
		unsafe { crate::import::pon_import_name(name_id, names.as_ptr(), names.len(), level) };
	// As in CPython, only a package's `fromlist` is read.
	match fromlist {
		Some(fromlist)
			if wants_leaf
				&& !module.is_null()
				&& crate::import::is_package(module)
				&& !exhaust_fromlist(fromlist) =>
		{
			ptr::null_mut()
		},
		_ => module,
	}
}

/// Returns `false` with an exception pending when iterating `fromlist` fails.
fn exhaust_fromlist(fromlist: *mut PyObject) -> bool {
	if unsafe { str_text(fromlist) }.is_some() {
		return true;
	}
	let iter = unsafe { abi::pon_get_iter(fromlist, ptr::null_mut()) };
	if iter.is_null() {
		return abi::exc::clear_type_error();
	}
	loop {
		if unsafe { abi::pon_iter_next(iter, ptr::null_mut()) }.is_null() {
			return abi::exc::iteration_finished();
		}
	}
}
