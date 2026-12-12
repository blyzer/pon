//! Lossless PEP 383 storage. A surrogate takes three bytes in WTF-8, just
//! like the replacement character in the parallel Rust view. Byte offsets
//! therefore apply to both views without a lookup table.
use crate::object::{PyObject, PyUnicode};

pub(crate) fn push_byte(out: &mut Vec<u8>, byte: u8) {
	debug_assert!(byte >= 0x80);
	out.extend([0xed, 0xb0 | (byte >> 6), 0x80 | (byte & 63)]);
}

pub(crate) fn escaped_byte(bytes: &[u8]) -> Option<u8> {
	match bytes {
		[0xed, mid @ 0xb2..=0xb3, low @ 0x80..=0xbf, ..] => Some((mid & 3) << 6 | (low & 63)),
		_ => None,
	}
}

/// The caller supplies a live Python argument. Copy before allocating a result.
pub(crate) fn raw(object: *mut PyObject) -> Option<Vec<u8>> {
	let object = crate::tag::untag_arg(object);
	if !crate::tag::is_heap(object) || object.is_null() {
		return None;
	}
	// SAFETY: The exact-type check establishes PyUnicode layout.
	if !unsafe { crate::object::is_exact_type(object, super::runtime_unicode_type()) } {
		return None;
	}
	let value = unsafe { &*object.cast::<PyUnicode>() };
	value
		.has_surrogates
		.then(|| unsafe { value.canonical_bytes().to_vec() })
}

pub(crate) fn alloc(mut bytes: Vec<u8>) -> *mut PyObject {
	let len = bytes.len();
	if let Ok(text) = core::str::from_utf8(&bytes) {
		return unsafe { super::pon_const_str(text.as_ptr(), len) };
	}
	bytes.extend_from_within(..);
	let mut i = len;
	while i < bytes.len() {
		if escaped_byte(&bytes[i..]).is_some() {
			bytes[i..i + 3].copy_from_slice("�".as_bytes());
			i += 3;
		} else {
			i += 1;
		}
	}
	if core::str::from_utf8(&bytes[len..]).is_err() {
		return super::return_null_with_error("invalid surrogate string storage");
	}
	super::with_runtime(|runtime| super::alloc_unicode_storage(runtime, bytes, len))
		.unwrap_or_else(|| super::return_null_with_error("runtime is not initialized"))
}

pub(crate) fn concat(
	a: *mut PyObject,
	b: *mut PyObject,
	left: &str,
	right: &str,
) -> Option<*mut PyObject> {
	if !left.contains(char::REPLACEMENT_CHARACTER) && !right.contains(char::REPLACEMENT_CHARACTER) {
		return None;
	}
	let l = raw(a);
	let r = raw(b);
	if l.is_none() && r.is_none() {
		return None;
	}
	Some(alloc(
		[l.as_deref().unwrap_or(left.as_bytes()), r.as_deref().unwrap_or(right.as_bytes())].concat(),
	))
}
