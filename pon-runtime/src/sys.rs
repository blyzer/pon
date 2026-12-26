//! Process-boundary `sys` and stdio hooks shared by AoT entry code.

use std::{
	ffi::{CStr, c_char},
	fs::File,
	io::{self, Write},
	mem::ManuallyDrop,
	os::fd::FromRawFd,
	panic::{AssertUnwindSafe, catch_unwind},
	ptr,
	sync::{
		Mutex,
		atomic::{AtomicPtr, Ordering},
	},
};

use crate::{
	abi::{pon_const_str, return_minus_one_with_error},
	import::cached_module,
	intern::intern,
	object::PyObject,
};

/// Decodes process arguments and installs them as `sys.argv`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_sys_set_argv(argc: i32, argv: *const *const u8) -> i32 {
	match catch_unwind(AssertUnwindSafe(|| unsafe { set_argv_impl(argc, argv) })) {
		Ok(Ok(())) => 0,
		Ok(Err(message)) => return_minus_one_with_error(message),
		Err(_) => return_minus_one_with_error("setting sys.argv panicked"),
	}
}

unsafe fn set_argv_impl(argc: i32, argv: *const *const u8) -> Result<(), String> {
	if argc < 0 {
		return Err("argc is negative".to_owned());
	}
	let argc = argc as usize;
	if argv.is_null() && argc != 0 {
		return Err("argv pointer is NULL".to_owned());
	}

	let mut values = Vec::with_capacity(argc);
	for index in 0..argc {
		let raw = unsafe { *argv.add(index) };
		if raw.is_null() {
			return Err(format!("argv[{index}] is NULL"));
		}
		let text = unsafe { CStr::from_ptr(raw.cast::<c_char>()) }
			.to_str()
			.map_err(|_| format!("argv[{index}] is not valid UTF-8"))?;
		let object = unsafe { pon_const_str(text.as_ptr(), text.len()) };
		if object.is_null() {
			return Err(format!("failed to allocate sys.argv[{index}]"));
		}
		values.push(object);
	}

	let argv_object = if values.is_empty() {
		unsafe { crate::abi::seq::pon_build_list(ptr::null_mut(), 0) }
	} else {
		unsafe { crate::abi::seq::pon_build_list(values.as_mut_ptr(), values.len()) }
	};
	if argv_object.is_null() {
		return Err("failed to allocate sys.argv".to_owned());
	}

	install_sys_argv(argv_object)
}

fn install_sys_argv(argv_object: *mut PyObject) -> Result<(), String> {
	let sys =
		cached_module(intern("sys")).ok_or_else(|| "sys module is not initialized".to_owned())?;
	crate::import::store_module_object_attr(sys, intern("argv"), argv_object);
	Ok(())
}

/// Flushes process stdout and stderr before returning from an AoT executable.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn pon_io_flush_std() -> i32 {
	match catch_unwind(AssertUnwindSafe(flush_std_impl)) {
		Ok(Ok(())) => 0,
		Ok(Err(message)) => return_minus_one_with_error(message),
		Err(_) => return_minus_one_with_error("stdio flush panicked"),
	}
}

/// Where [`write_stdio`] writes.
#[derive(Clone, Copy)]
pub(crate) enum Stdio {
	Out = 1,
	Err = 2,
}

/// Keeps the text of concurrent [`write_stdio`] calls apart. Each stream has
/// its own lock: errors are reported even while a full stdout blocks. Null
/// stands for the initial lock.
static STDIO_LOCKS: [AtomicPtr<Mutex<()>>; 2] = [const { AtomicPtr::new(ptr::null_mut()) }; 2];

/// Writes all of `text` in a blocking region: a full pipe can block for long.
///
/// This bypasses the handles of `std`. A child forked meanwhile would inherit
/// their lock taken, and cannot replace it.
pub(crate) fn write_stdio(stream: Stdio, text: &[u8]) -> io::Result<()> {
	static INITIAL_LOCKS: [Mutex<()>; 2] = [const { Mutex::new(()) }; 2];
	let index = stream as usize - 1;
	crate::sync::blocking(|| {
		// SAFETY: A lock that was stored is never freed.
		let lock = unsafe { STDIO_LOCKS[index].load(Ordering::Acquire).as_ref() }
			.unwrap_or(&INITIAL_LOCKS[index]);
		let _guard = lock.lock().unwrap_or_else(|poison| poison.into_inner());
		// SAFETY: The descriptor is only borrowed: `ManuallyDrop` keeps it open.
		let mut file = ManuallyDrop::new(unsafe { File::from_raw_fd(stream as i32) });
		match file.write_all(text) {
			// Without the stream, output is discarded, as by `std`.
			Err(error) if error.raw_os_error() == Some(libc::EBADF) => Ok(()),
			result => result,
		}
	})
}

/// Writes a diagnostic line to stderr. Nothing can be done about a failure.
pub(crate) fn report(line: &str) {
	let _ = write_stdio(Stdio::Err, format!("{line}\n").as_bytes());
}

/// Replaces the locks in a forked child: a thread of the parent may hold one.
pub(crate) fn stdio_after_fork_in_child() {
	for lock in &STDIO_LOCKS {
		lock.store(Box::into_raw(Box::new(Mutex::new(()))), Ordering::Release);
	}
}

fn flush_std_impl() -> Result<(), String> {
	io::stdout().flush().map_err(|error| error.to_string())?;
	io::stderr().flush().map_err(|error| error.to_string())?;
	Ok(())
}
