//! Native `posix` module: the OS-facing half of CPython's `os`.
//!
//! On POSIX hosts CPython's `os.py` is a thin re-export of the C `posix`
//! module (`from posix import *`), and several stdlib modules import `posix`
//! directly (`shutil`, `importlib._bootstrap_external`, `pathlib._os`). pon's
//! curated `os` already serves that surface natively, so `posix` is the same
//! attr set installed under the other name.
//!
//! Divergence note: CPython's `posix.environ` is bytes-keyed; pon serves the
//! str-keyed snapshot shared with `os.environ` (see `os::environ_snapshot`).

use super::install_module;
use crate::{intern::intern, object::PyObject};

pub(super) fn make_module() -> Result<*mut PyObject, String> {
	let attrs = super::os::build_attrs("posix")?;
	let module = install_module("posix", attrs.iter().copied())?;
	register_os_capabilities(&attrs)?;
	Ok(module)
}

fn register_os_capabilities(attrs: &[(u32, *mut PyObject)]) -> Result<(), String> {
	let os = unsafe { crate::import::pon_import_name(intern("os"), std::ptr::null(), 0, 0) };
	if os.is_null() {
		if crate::thread_state::pon_err_occurred() {
			crate::thread_state::pon_err_clear();
		}
		return Ok(());
	}
	for (set_name, functions) in [
		(
			"supports_dir_fd",
			&[
				"access", "chmod", "chown", "link", "mkdir", "mkfifo", "mknod", "open", "readlink",
				"rename", "rmdir", "stat", "symlink", "unlink", "utime", "lstat",
			][..],
		),
		("supports_fd", &["chmod", "chown", "listdir", "stat", "utime"][..]),
		("supports_follow_symlinks", &["access", "chmod", "chown", "link", "stat", "utime"][..]),
	] {
		let set = unsafe { crate::abi::pon_get_attr(os, intern(set_name), std::ptr::null_mut()) };
		if set.is_null() {
			if crate::thread_state::pon_err_occurred() {
				crate::thread_state::pon_err_clear();
			}
			continue;
		}
		for name in functions {
			let name = intern(name);
			let Some((_, function)) = attrs.iter().find(|(attribute, _)| *attribute == name) else {
				return Err(format!("posix.{set_name} references missing function"));
			};
			if unsafe { crate::abi::map::pon_set_add(set, *function) }.is_null() {
				return Err(format!("failed to add posix function to os.{set_name}"));
			}
		}
	}
	Ok(())
}
