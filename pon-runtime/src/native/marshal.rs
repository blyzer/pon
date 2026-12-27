//! Native `marshal` support for Python values and Pon-native code shells.
//!
//! Pon does not produce CPython bytecode. Source-backed dynamic code and
//! function metadata shells use a private Pon payload; CPython code-object
//! records remain unsupported. Ordinary marshal values use the compatible
//! CPython type codes.

use std::{
	collections::{HashMap, HashSet},
	ptr,
};

use num_bigint::{BigInt, Sign};
use num_traits::ToPrimitive;

use super::install_module;
use crate::{
	abi,
	intern::intern,
	object::PyObject,
	types::{bool_, complex_, dict, exc::ExceptionKind, float, int, set_, type_::unicode_text},
};

type BuiltinFn = unsafe extern "C" fn(*mut *mut PyObject, usize) -> *mut PyObject;

// Match CPython's default marshal nesting ceiling; every traversal is
// iterative.
const MAX_DEPTH: usize = 2000;
const MAX_CONTAINER_ITEMS: usize = 10_000_000;
const MAX_FILE_READ: usize = 64 * 1024;
// A container's length is untrusted until its items arrive, and headers nest,
// so reserve little up front and let the vector grow as items are read.
const MAX_RESERVED_ITEMS: usize = 64;

#[derive(Clone, Debug)]
enum MarshalValue {
	None,
	Bool(bool),
	Int(BigInt),
	Float(f64),
	Complex(f64, f64),
	Bytes(Vec<u8>),
	Str(String),
	InternedStr(String),
	Tuple(Vec<Self>),
	List(Vec<Self>),
	Dict(Vec<(Self, Self)>),
	Set(Vec<Self>),
	FrozenSet(Vec<Self>),
	Code(Vec<u8>),
	Slice(Box<[Self; 3]>),
	StopIteration,
	ReferenceTarget(usize, Box<Self>),
	Reference(usize),
}

#[derive(Debug, Eq, PartialEq)]
enum DecodeError {
	Eof,
	Invalid(String),
	Python,
}

struct Decoder {
	data:            Vec<u8>,
	offset:          usize,
	read_method:     *mut PyObject,
	readinto_method: *mut PyObject,
	refs:            Vec<()>,
	allow_code:      bool,
}

enum DecodeFrame {
	Sequence {
		tag:          u8,
		items:        Vec<MarshalValue>,
		expected:     usize,
		child_depth:  usize,
		reference_id: Option<usize>,
	},
	Dict {
		entries:      Vec<(MarshalValue, MarshalValue)>,
		key:          Option<MarshalValue>,
		child_depth:  usize,
		reference_id: Option<usize>,
	},
	Slice {
		items:        Vec<MarshalValue>,
		child_depth:  usize,
		reference_id: Option<usize>,
	},
}

impl DecodeFrame {
	fn child_depth(&self) -> usize {
		match self {
			Self::Sequence { child_depth, .. }
			| Self::Dict { child_depth, .. }
			| Self::Slice { child_depth, .. } => *child_depth,
		}
	}

	fn is_complete(&self) -> bool {
		match self {
			Self::Sequence { items, expected, .. } => items.len() == *expected,
			Self::Dict { .. } => false,
			Self::Slice { items, .. } => items.len() == 3,
		}
	}

	fn push(&mut self, value: MarshalValue) -> Result<(), DecodeError> {
		match self {
			Self::Sequence { items, expected, .. } => {
				if items.len() >= *expected {
					return Err(DecodeError::Invalid("too many marshal sequence values".to_owned()));
				}
				items.push(value);
			},
			Self::Dict { entries, key, .. } => {
				if key.is_none() && entries.len() >= MAX_CONTAINER_ITEMS {
					return Err(DecodeError::Invalid("marshal dictionary is too large".to_owned()));
				}
				if let Some(key_value) = key.take() {
					entries.push((key_value, value));
				} else {
					*key = Some(value);
				}
			},
			Self::Slice { items, .. } => {
				if items.len() >= 3 {
					return Err(DecodeError::Invalid("too many marshal slice fields".to_owned()));
				}
				items.push(value);
			},
		}
		Ok(())
	}

	fn finish(self) -> Result<MarshalValue, DecodeError> {
		let (value, reference_id) = match self {
			Self::Sequence { tag, items, expected, reference_id, .. } => {
				if items.len() != expected {
					return Err(DecodeError::Invalid("truncated marshal sequence".to_owned()));
				}
				let value = match tag {
					b'(' | b')' => MarshalValue::Tuple(items),
					b'[' => MarshalValue::List(items),
					b'<' => MarshalValue::Set(items),
					b'>' => MarshalValue::FrozenSet(items),
					_ => return Err(DecodeError::Invalid("invalid marshal sequence".to_owned())),
				};
				(value, reference_id)
			},
			Self::Dict { entries, key, reference_id, .. } => {
				if key.is_some() {
					return Err(DecodeError::Invalid("incomplete marshal dictionary".to_owned()));
				}
				(MarshalValue::Dict(entries), reference_id)
			},
			Self::Slice { items, reference_id, .. } => {
				let items: [MarshalValue; 3] = items
					.try_into()
					.map_err(|_| DecodeError::Invalid("incomplete marshal slice".to_owned()))?;
				(MarshalValue::Slice(Box::new(items)), reference_id)
			},
		};
		Ok(match reference_id {
			Some(index) => MarshalValue::ReferenceTarget(index, Box::new(value)),
			None => value,
		})
	}
}

impl Decoder {
	fn from_bytes(data: &[u8], allow_code: bool) -> Self {
		Self {
			data: data.to_vec(),
			offset: 0,
			read_method: ptr::null_mut(),
			readinto_method: ptr::null_mut(),
			refs: Vec::new(),
			allow_code,
		}
	}

	fn from_file(
		read_method: *mut PyObject,
		readinto_method: *mut PyObject,
		allow_code: bool,
	) -> Self {
		Self {
			data: Vec::new(),
			offset: 0,
			read_method,
			readinto_method,
			refs: Vec::new(),
			allow_code,
		}
	}

	fn ensure(&mut self, count: usize) -> Result<(), DecodeError> {
		let target = self
			.offset
			.checked_add(count)
			.ok_or_else(|| DecodeError::Invalid("marshal data size overflow".to_owned()))?;
		while self.data.len() < target {
			if self.readinto_method.is_null() && self.read_method.is_null() {
				return Err(DecodeError::Eof);
			}
			let requested = (target - self.data.len()).min(MAX_FILE_READ);
			let requested_i64 = i64::try_from(requested)
				.map_err(|_| DecodeError::Invalid("marshal read size overflow".to_owned()))?;
			if !self.readinto_method.is_null() {
				let zeroes = vec![0; requested];
				let buffer = crate::types::bytearray_::boxed_bytearray(&zeroes).cast::<PyObject>();
				if buffer.is_null() {
					return Err(DecodeError::Python);
				}
				let roots = vec![buffer];
				let _root = abi::scoped_roots(&roots as *const Vec<*mut PyObject>);
				let mut args = [buffer];
				// SAFETY: The method is bound `file.readinto`; its argument is a
				// live writable bytearray of exactly the requested size.
				let count =
					unsafe { abi::pon_call(self.readinto_method, args.as_mut_ptr(), args.len()) };
				if count.is_null() {
					return Err(DecodeError::Python);
				}
				let Some(count) = (unsafe { int::to_i64(count) }) else {
					raise_type_error("marshal.load() file.readinto() must return an integer");
					return Err(DecodeError::Python);
				};
				if count < 0 || count as usize > requested {
					return Err(DecodeError::Invalid(
						"marshal.load() file.readinto() returned an invalid byte count".to_owned(),
					));
				}
				if count == 0 {
					return Err(DecodeError::Eof);
				}
				let bytes =
					unsafe { (&*buffer.cast::<crate::types::bytearray_::PyByteArray>()).as_slice() };
				self.data.extend_from_slice(&bytes[..count as usize]);
			} else {
				let size = int::from_i64(requested_i64);
				if size.is_null() {
					return Err(DecodeError::Python);
				}
				let mut args = [size];
				// SAFETY: The method is a bound `file.read`; its single argument is a
				// live Python integer and the call follows the NULL/error convention.
				let chunk = unsafe { abi::pon_call(self.read_method, args.as_mut_ptr(), args.len()) };
				if chunk.is_null() {
					return Err(DecodeError::Python);
				}
				let Some(bytes) = bytes_payload(chunk) else {
					raise_type_error("marshal.load() file.read() must return bytes");
					return Err(DecodeError::Python);
				};
				if bytes.len() > requested {
					return Err(DecodeError::Invalid(
						"marshal.load() file.read() returned more bytes than requested".to_owned(),
					));
				}
				if bytes.is_empty() {
					return Err(DecodeError::Eof);
				}
				self.data.extend_from_slice(bytes);
			}
		}
		Ok(())
	}

	fn take(&mut self, count: usize) -> Result<&[u8], DecodeError> {
		self.ensure(count)?;
		let start = self.offset;
		self.offset += count;
		Ok(&self.data[start..self.offset])
	}

	fn byte(&mut self) -> Result<u8, DecodeError> {
		Ok(self.take(1)?[0])
	}

	fn peek_byte(&mut self) -> Result<u8, DecodeError> {
		self.ensure(1)?;
		Ok(self.data[self.offset])
	}

	fn i32(&mut self) -> Result<i32, DecodeError> {
		let bytes: [u8; 4] = self.take(4)?.try_into().map_err(|_| DecodeError::Eof)?;
		Ok(i32::from_le_bytes(bytes))
	}

	fn length(&mut self) -> Result<usize, DecodeError> {
		let count = self.i32()?;
		// Only containers have an item limit. Text and bytes may be as long as
		// `dumps` can write, and `ensure` reads them without trusting the length.
		usize::try_from(count)
			.map_err(|_| DecodeError::Invalid("negative marshal object length".to_owned()))
	}

	fn string(&mut self, count: usize) -> Result<Vec<u8>, DecodeError> {
		Ok(self.take(count)?.to_vec())
	}

	fn value(&mut self, depth: usize) -> Result<MarshalValue, DecodeError> {
		let mut frames = Vec::<DecodeFrame>::new();
		let mut pending = None;
		let mut next_depth = depth;
		loop {
			if pending.is_none() {
				if matches!(frames.last(), Some(DecodeFrame::Dict { .. })) && self.peek_byte()? == b'0'
				{
					self.byte()?;
					pending = Some(frames.pop().expect("checked dict frame").finish()?);
				} else {
					if next_depth >= MAX_DEPTH {
						return Err(DecodeError::Invalid("marshal data too deeply nested".to_owned()));
					}
					let raw_tag = self.byte()?;
					let has_ref = raw_tag & 0x80 != 0;
					let tag = raw_tag & 0x7f;
					if tag == b'r' || tag == b'R' {
						let index = self.i32()?;
						let index = usize::try_from(index)
							.map_err(|_| DecodeError::Invalid("invalid marshal reference".to_owned()))?;
						if index >= self.refs.len() {
							return Err(DecodeError::Invalid("invalid marshal reference".to_owned()));
						}
						pending = Some(MarshalValue::Reference(index));
					} else {
						let reference_id = if has_ref {
							let index = self.refs.len();
							self.refs.push(());
							Some(index)
						} else {
							None
						};
						let container = match tag {
							b'(' | b'[' | b'<' | b'>' => {
								let count = self.length()?;
								Some((tag, count))
							},
							b')' => Some((tag, usize::from(self.byte()?))),
							_ => None,
						};
						if let Some((tag, count)) = container {
							if count > MAX_CONTAINER_ITEMS {
								return Err(DecodeError::Invalid("marshal object is too large".to_owned()));
							}
							if count == 0 {
								let value = match tag {
									b'(' | b')' => MarshalValue::Tuple(Vec::new()),
									b'[' => MarshalValue::List(Vec::new()),
									b'<' => MarshalValue::Set(Vec::new()),
									b'>' => MarshalValue::FrozenSet(Vec::new()),
									_ => {
										return Err(DecodeError::Invalid(
											"invalid marshal sequence".to_owned(),
										));
									},
								};
								pending = Some(match reference_id {
									Some(index) => MarshalValue::ReferenceTarget(index, Box::new(value)),
									None => value,
								});
							} else {
								frames.push(DecodeFrame::Sequence {
									tag,
									items: Vec::with_capacity(count.min(MAX_RESERVED_ITEMS)),
									expected: count,
									child_depth: next_depth + 1,
									reference_id,
								});
								next_depth += 1;
							}
						} else if tag == b'{' {
							frames.push(DecodeFrame::Dict {
								entries: Vec::new(),
								key: None,
								child_depth: next_depth + 1,
								reference_id,
							});
							next_depth += 1;
						} else if tag == b':' {
							frames.push(DecodeFrame::Slice {
								items: Vec::with_capacity(3),
								child_depth: next_depth + 1,
								reference_id,
							});
							next_depth += 1;
						} else {
							let value = self.scalar(tag)?;
							pending = Some(match reference_id {
								Some(index) => MarshalValue::ReferenceTarget(index, Box::new(value)),
								None => value,
							});
						}
					}
				}
			}
			if let Some(value) = pending.take() {
				let Some(frame) = frames.last_mut() else {
					return Ok(value);
				};
				frame.push(value)?;
				if frame.is_complete() {
					pending = Some(frames.pop().expect("completed frame exists").finish()?);
				} else {
					next_depth = frame.child_depth();
				}
			}
		}
	}

	fn scalar(&mut self, tag: u8) -> Result<MarshalValue, DecodeError> {
		match tag {
			b'N' => Ok(MarshalValue::None),
			b'F' => Ok(MarshalValue::Bool(false)),
			b'T' => Ok(MarshalValue::Bool(true)),
			b'S' => Ok(MarshalValue::StopIteration),
			b'i' => Ok(MarshalValue::Int(BigInt::from(self.i32()?))),
			b'I' => {
				let bytes: [u8; 8] = self.take(8)?.try_into().map_err(|_| DecodeError::Eof)?;
				Ok(MarshalValue::Int(BigInt::from(i64::from_le_bytes(bytes))))
			},
			b'l' => self.long(),
			b'f' => Ok(MarshalValue::Float(self.ascii_float()?)),
			b'g' => {
				let bytes: [u8; 8] = self.take(8)?.try_into().map_err(|_| DecodeError::Eof)?;
				Ok(MarshalValue::Float(f64::from_le_bytes(bytes)))
			},
			b'x' => Ok(MarshalValue::Complex(self.ascii_float()?, self.ascii_float()?)),
			b'y' => {
				let real: [u8; 8] = self.take(8)?.try_into().map_err(|_| DecodeError::Eof)?;
				let imag: [u8; 8] = self.take(8)?.try_into().map_err(|_| DecodeError::Eof)?;
				Ok(MarshalValue::Complex(f64::from_le_bytes(real), f64::from_le_bytes(imag)))
			},
			b's' => {
				let count = self.length()?;
				Ok(MarshalValue::Bytes(self.string(count)?))
			},
			b't' => {
				let count = self.length()?;
				let bytes = self.string(count)?;
				match self.unicode(bytes)? {
					MarshalValue::Str(value) => Ok(MarshalValue::InternedStr(value)),
					_ => unreachable!(),
				}
			},
			b'u' | b'a' | b'A' => {
				let count = self.length()?;
				let bytes = self.string(count)?;
				self.unicode(bytes)
			},
			b'z' | b'Z' => {
				let count = usize::from(self.byte()?);
				let bytes = self.string(count)?;
				self.unicode(bytes)
			},
			b'C' => {
				if !self.allow_code {
					return Err(DecodeError::Invalid("code objects are not allowed".to_owned()));
				}
				let count = self.length()?;
				Ok(MarshalValue::Code(self.string(count)?))
			},
			b'c' => Err(DecodeError::Invalid(
				"CPython bytecode code objects are not supported by Pon".to_owned(),
			)),
			_ => Err(DecodeError::Invalid("unknown marshal data type code".to_owned())),
		}
	}

	fn long(&mut self) -> Result<MarshalValue, DecodeError> {
		let signed_count = self.i32()?;
		let count = signed_count
			.checked_abs()
			.ok_or_else(|| DecodeError::Invalid("invalid marshal long integer".to_owned()))?;
		let count = usize::try_from(count)
			.map_err(|_| DecodeError::Invalid("invalid marshal long integer".to_owned()))?;
		// Repack the 15-bit digits into 32-bit words in one pass.
		let digits = self.take(
			count
				.checked_mul(2)
				.ok_or_else(|| DecodeError::Invalid("marshal data size overflow".to_owned()))?,
		)?;
		let mut words = Vec::with_capacity(count / 2 + 1);
		let mut pending = 0_u64;
		let mut pending_bits = 0;
		let mut last_digit = 0;
		for pair in digits.chunks_exact(2) {
			let digit = u16::from_le_bytes([pair[0], pair[1]]);
			if digit > 0x7fff {
				return Err(DecodeError::Invalid("invalid marshal long digit".to_owned()));
			}
			last_digit = digit;
			pending |= u64::from(digit) << pending_bits;
			pending_bits += 15;
			if pending_bits >= 32 {
				words.push(pending as u32);
				pending >>= 32;
				pending_bits -= 32;
			}
		}
		words.push(pending as u32);
		if count != 0 && last_digit == 0 {
			return Err(DecodeError::Invalid("non-normalized marshal long integer".to_owned()));
		}
		let mut value = BigInt::from(num_bigint::BigUint::new(words));
		if signed_count < 0 {
			value = -value;
		}
		Ok(MarshalValue::Int(value))
	}

	fn ascii_float(&mut self) -> Result<f64, DecodeError> {
		let count = usize::from(self.byte()?);
		let bytes = self.take(count)?;
		let text = std::str::from_utf8(bytes)
			.map_err(|_| DecodeError::Invalid("invalid marshal float".to_owned()))?;
		text
			.parse::<f64>()
			.map_err(|_| DecodeError::Invalid("invalid marshal float".to_owned()))
	}

	fn unicode(&self, bytes: Vec<u8>) -> Result<MarshalValue, DecodeError> {
		String::from_utf8(bytes)
			.map(MarshalValue::Str)
			.map_err(|_| DecodeError::Invalid("marshal unicode string is not UTF-8".to_owned()))
	}
}

#[derive(Clone, Copy)]
enum ObjectContainerKind {
	Tuple,
	List,
	Dict,
	Set,
	FrozenSet,
	Slice,
}

enum ObjectBuildTask {
	Visit(*mut PyObject, usize),
	Finish {
		address:      usize,
		kind:         ObjectContainerKind,
		child_count:  usize,
		reference_id: Option<usize>,
	},
}

fn object_to_value(
	object: *mut PyObject,
	depth: usize,
	active: &mut HashSet<usize>,
	allow_code: bool,
	version: i64,
	seen: &mut HashSet<usize>,
) -> Result<MarshalValue, String> {
	let mut tasks = vec![ObjectBuildTask::Visit(object, depth)];
	let mut values = Vec::new();
	while let Some(task) = tasks.pop() {
		match task {
			ObjectBuildTask::Visit(object, depth) => {
				if depth >= MAX_DEPTH {
					return Err("object too deeply nested to marshal".to_owned());
				}
				if object.is_null() {
					return Err("NULL cannot be marshalled".to_owned());
				}
				let singleton =
					unsafe { bool_::to_bool(object) }.is_some() || object == unsafe { abi::pon_none() };
				let address = object as usize;
				let reference_id = if version >= 3 && !singleton {
					if !seen.insert(address) {
						values.push(MarshalValue::Reference(address));
						continue;
					}
					Some(address)
				} else {
					None
				};
				let type_name = unsafe { dict::type_name(object) }.unwrap_or("object");
				let container = if let Some(items) = unsafe { abi::seq::exact_tuple_slice(object) } {
					Some((ObjectContainerKind::Tuple, items.to_vec()))
				} else if let Some(items) = unsafe { abi::seq::exact_list_items(object) } {
					Some((ObjectContainerKind::List, items.to_vec()))
				} else if unsafe { dict::is_dict(object) } {
					let entries = unsafe { dict::dict_entries_snapshot(object) }
						.map_err(|_| "could not read dictionary for marshal".to_owned())?;
					let mut items = Vec::with_capacity(entries.len() * 2);
					for entry in entries {
						items.push(entry.key);
						items.push(entry.value);
					}
					Some((ObjectContainerKind::Dict, items))
				} else if type_name == "set" {
					let mut items = unsafe { set_::set_ref(object) }
						.map_err(|_| "could not read set for marshal".to_owned())?
						.entries
						.clone();
					if version >= 3 {
						let mut keyed = items
							.into_iter()
							.map(|value| Ok((object_sort_key(value, depth + 1, allow_code)?, value)))
							.collect::<Result<Vec<_>, String>>()?;
						keyed.sort_by(|left, right| left.0.cmp(&right.0));
						items = keyed.into_iter().map(|(_, value)| value).collect();
					}
					Some((ObjectContainerKind::Set, items))
				} else if type_name == "frozenset" {
					let mut items = unsafe { crate::types::frozenset::entries_snapshot(object) }
						.map_err(|_| "could not read frozenset for marshal".to_owned())?
						.into_vec();
					if version >= 3 {
						let mut keyed = items
							.into_iter()
							.map(|value| Ok((object_sort_key(value, depth + 1, allow_code)?, value)))
							.collect::<Result<Vec<_>, String>>()?;
						keyed.sort_by(|left, right| left.0.cmp(&right.0));
						items = keyed.into_iter().map(|(_, value)| value).collect();
					}
					Some((ObjectContainerKind::FrozenSet, items))
				} else if type_name == "slice" {
					let slice = unsafe { &*object.cast::<crate::types::slice_::PySlice>() };
					Some((ObjectContainerKind::Slice, vec![slice.start, slice.stop, slice.step]))
				} else {
					None
				};
				let Some((kind, children)) = container else {
					let value = object_to_value_legacy(
						object,
						depth,
						&mut HashSet::new(),
						allow_code,
						version,
						&mut HashSet::new(),
					)?;
					values.push(match value {
						MarshalValue::ReferenceTarget(_, value) => *value,
						value => value,
					});
					if let Some(address) = reference_id {
						let value = values
							.pop()
							.ok_or_else(|| "missing marshal value".to_owned())?;
						values.push(MarshalValue::ReferenceTarget(address, Box::new(value)));
					}
					continue;
				};
				if version < 3 && !active.insert(address) {
					return Err("recursive object cannot be marshalled".to_owned());
				}
				let child_count = children.len();
				if child_count > MAX_CONTAINER_ITEMS {
					return Err("marshal object is too large".to_owned());
				}
				tasks.push(ObjectBuildTask::Finish { address, kind, child_count, reference_id });
				for child in children.into_iter().rev() {
					tasks.push(ObjectBuildTask::Visit(child, depth + 1));
				}
			},
			ObjectBuildTask::Finish { address, kind, child_count, reference_id } => {
				if values.len() < child_count {
					return Err("invalid marshal container traversal".to_owned());
				}
				let children = values.split_off(values.len() - child_count);
				let value = match kind {
					ObjectContainerKind::Tuple => MarshalValue::Tuple(children),
					ObjectContainerKind::List => MarshalValue::List(children),
					ObjectContainerKind::Dict => {
						if children.len() % 2 != 0 {
							return Err("invalid marshal dictionary traversal".to_owned());
						}
						let mut children = children.into_iter();
						let mut entries = Vec::with_capacity(children.len() / 2);
						while let Some(key) = children.next() {
							let value = children
								.next()
								.ok_or_else(|| "invalid marshal dictionary traversal".to_owned())?;
							entries.push((key, value));
						}
						MarshalValue::Dict(entries)
					},
					ObjectContainerKind::Set => MarshalValue::Set(children),
					ObjectContainerKind::FrozenSet => MarshalValue::FrozenSet(children),
					ObjectContainerKind::Slice => {
						let values: [MarshalValue; 3] = children
							.try_into()
							.map_err(|_| "slice has invalid marshal fields".to_owned())?;
						MarshalValue::Slice(Box::new(values))
					},
				};
				active.remove(&address);
				values.push(match reference_id {
					Some(address) => MarshalValue::ReferenceTarget(address, Box::new(value)),
					None => value,
				});
			},
		}
	}
	if values.len() != 1 {
		return Err("invalid marshal object traversal".to_owned());
	}
	values
		.pop()
		.ok_or_else(|| "missing marshal root value".to_owned())
}

fn object_to_value_legacy(
	object: *mut PyObject,
	depth: usize,
	active: &mut HashSet<usize>,
	allow_code: bool,
	version: i64,
	seen: &mut HashSet<usize>,
) -> Result<MarshalValue, String> {
	if depth >= MAX_DEPTH {
		return Err("object too deeply nested to marshal".to_owned());
	}
	if object.is_null() {
		return Err("NULL cannot be marshalled".to_owned());
	}
	let is_singleton =
		unsafe { bool_::to_bool(object) }.is_some() || object == unsafe { abi::pon_none() };
	let address = object as usize;
	if version >= 3 && !is_singleton {
		if !seen.insert(address) {
			return Ok(MarshalValue::Reference(address));
		}
		let value = object_to_value_inner(object, depth, active, allow_code, version, seen)?;
		return Ok(MarshalValue::ReferenceTarget(address, Box::new(value)));
	}
	object_to_value_inner(object, depth, active, allow_code, version, seen)
}

fn object_to_value_inner(
	object: *mut PyObject,
	depth: usize,
	active: &mut HashSet<usize>,
	allow_code: bool,
	version: i64,
	seen: &mut HashSet<usize>,
) -> Result<MarshalValue, String> {
	if depth >= MAX_DEPTH {
		return Err("object too deeply nested to marshal".to_owned());
	}
	if object.is_null() {
		return Err("NULL cannot be marshalled".to_owned());
	}
	if let Some(value) = unsafe { bool_::to_bool(object) } {
		return Ok(MarshalValue::Bool(value));
	}
	// SAFETY: `pon_none` returns the process-wide None singleton.
	if object == unsafe { abi::pon_none() } {
		return Ok(MarshalValue::None);
	}
	if unsafe { int::is_exact_int(object) } {
		return unsafe { int::to_bigint(object) }
			.map(MarshalValue::Int)
			.ok_or_else(|| "could not read integer for marshal".to_owned());
	}
	if unsafe { float::is_exact_float(object) }
		&& let Some(value) = unsafe { float::to_f64(object) }
	{
		return Ok(MarshalValue::Float(value));
	}
	if let Some((real, imag)) = unsafe { complex_::to_f64s(object) } {
		return Ok(MarshalValue::Complex(real, imag));
	}
	if let Some(text) = unsafe { unicode_text(object) } {
		return Ok(if version >= 3 && crate::capi::is_interned_python_unicode(object) {
			MarshalValue::InternedStr(text.to_owned())
		} else {
			MarshalValue::Str(text.to_owned())
		});
	}
	if unsafe { dict::type_name(object) } == Some("bytes") {
		// SAFETY: Exact bytes values use the `PyBytes` layout established by the
		// runtime's bytes constructors.
		let bytes = unsafe { (*object.cast::<crate::types::bytes_::PyBytes>()).as_slice() };
		return Ok(MarshalValue::Bytes(bytes.to_vec()));
	}
	if object
		== crate::import::module_attr(intern("builtins"), intern("StopIteration"))
			.unwrap_or(ptr::null_mut())
	{
		return Ok(MarshalValue::StopIteration);
	}
	if let Some(bytes) = marshal_buffer_bytes(object)? {
		return Ok(MarshalValue::Bytes(bytes));
	}
	if let Some(payload) = crate::dynexec::marshal_code_object_payload(object) {
		return if allow_code {
			Ok(MarshalValue::Code(payload))
		} else {
			Err("code objects are not allowed".to_owned())
		};
	}
	if let Some(payload) = crate::types::function::marshal_function_code_object_payload(object)? {
		return if allow_code {
			Ok(MarshalValue::Code(payload))
		} else {
			Err("code objects are not allowed".to_owned())
		};
	}

	let address = object as usize;
	let type_name = unsafe { dict::type_name(object) }.unwrap_or("object");
	let mut nested = |mut values: Vec<*mut PyObject>, active: &mut HashSet<usize>| {
		if version >= 3 && (type_name == "set" || type_name == "frozenset") {
			let mut keyed = values
				.into_iter()
				.map(|value| Ok((object_sort_key(value, depth + 1, allow_code)?, value)))
				.collect::<Result<Vec<_>, String>>()?;
			keyed.sort_by(|left, right| left.0.cmp(&right.0));
			values = keyed.into_iter().map(|(_, value)| value).collect();
		}
		values
			.into_iter()
			.map(|value| object_to_value(value, depth + 1, active, allow_code, version, seen))
			.collect::<Result<Vec<_>, _>>()
	};
	if let Some(values) = unsafe { abi::seq::exact_tuple_slice(object) } {
		if !active.insert(address) {
			return Err("recursive object cannot be marshalled".to_owned());
		}
		let result = nested(values.to_vec(), active).map(MarshalValue::Tuple);
		active.remove(&address);
		return result;
	}
	if let Some(values) = unsafe { abi::seq::exact_list_items(object) } {
		if !active.insert(address) {
			return Err("recursive object cannot be marshalled".to_owned());
		}
		let result = nested(values.to_vec(), active).map(MarshalValue::List);
		active.remove(&address);
		return result;
	}
	if unsafe { dict::is_dict(object) } {
		if !active.insert(address) {
			return Err("recursive object cannot be marshalled".to_owned());
		}
		let entries = unsafe { dict::dict_entries_snapshot(object) }
			.map_err(|_| "could not read dictionary for marshal".to_owned())?;
		let result = entries
			.into_iter()
			.map(|entry| {
				Ok((
					object_to_value(entry.key, depth + 1, active, allow_code, version, seen)?,
					object_to_value(entry.value, depth + 1, active, allow_code, version, seen)?,
				))
			})
			.collect::<Result<Vec<_>, String>>()
			.map(MarshalValue::Dict);
		active.remove(&address);
		return result;
	}
	if type_name == "set" {
		if !active.insert(address) {
			return Err("recursive object cannot be marshalled".to_owned());
		}
		let values = unsafe { set_::set_ref(object) }
			.map_err(|_| "could not read set for marshal".to_owned())?
			.entries
			.clone();
		let result = nested(values, active).map(MarshalValue::Set);
		active.remove(&address);
		return result;
	}
	if type_name == "frozenset" {
		if !active.insert(address) {
			return Err("recursive object cannot be marshalled".to_owned());
		}
		let values = unsafe { crate::types::frozenset::entries_snapshot(object) }
			.map_err(|_| "could not read frozenset for marshal".to_owned())?;
		let result = nested(values.into_vec(), active).map(MarshalValue::FrozenSet);
		active.remove(&address);
		return result;
	}
	if type_name == "slice" {
		let slice = unsafe { &*object.cast::<crate::types::slice_::PySlice>() };
		let values = [slice.start, slice.stop, slice.step]
			.into_iter()
			.map(|value| object_to_value(value, depth + 1, active, allow_code, version, seen))
			.collect::<Result<Vec<_>, _>>()?;
		let values: [MarshalValue; 3] = values
			.try_into()
			.map_err(|_| "slice has invalid marshal fields".to_owned())?;
		return Ok(MarshalValue::Slice(Box::new(values)));
	}
	Err(format!("unmarshallable object of type {type_name}"))
}

fn encode(value: &MarshalValue, version: i64) -> Result<Vec<u8>, String> {
	let mut output = Vec::new();
	let mut state = EncodeState::default();
	encode_value(value, version, 0, &mut output, &mut state)?;
	Ok(output)
}

#[derive(Default)]
struct EncodeState {
	references: HashMap<usize, usize>,
}

fn encode_value(
	value: &MarshalValue,
	version: i64,
	depth: usize,
	output: &mut Vec<u8>,
	state: &mut EncodeState,
) -> Result<(), String> {
	enum Task<'a> {
		Value(&'a MarshalValue, usize, bool),
		Byte(u8),
	}
	let mut tasks = vec![Task::Value(value, depth, false)];
	while let Some(task) = tasks.pop() {
		let Task::Value(value, depth, flagged) = task else {
			let Task::Byte(value) = task else {
				unreachable!()
			};
			output.push(value);
			continue;
		};
		if depth >= MAX_DEPTH {
			return Err("object too deeply nested to marshal".to_owned());
		}
		if let MarshalValue::ReferenceTarget(address, value) = value {
			if version >= 3 {
				if let Some(&index) = state.references.get(address) {
					write_reference(index, output)?;
					continue;
				}
				let index = state.references.len();
				state.references.insert(*address, index);
				tasks.push(Task::Value(value, depth, true));
			} else {
				tasks.push(Task::Value(value, depth, false));
			}
			continue;
		}
		if let MarshalValue::Reference(address) = value {
			let index = state
				.references
				.get(address)
				.copied()
				.ok_or_else(|| "marshal reference precedes its target".to_owned())?;
			write_reference(index, output)?;
			continue;
		}
		let start = output.len();
		match value {
			MarshalValue::None => output.push(b'N'),
			MarshalValue::Bool(value) => output.push(if *value { b'T' } else { b'F' }),
			MarshalValue::Int(value) => encode_int(value, output)?,
			MarshalValue::Float(value) => encode_float(*value, version, output)?,
			MarshalValue::Complex(real, imag) => encode_complex(*real, *imag, version, output)?,
			MarshalValue::Bytes(value) => {
				output.push(b's');
				write_length(value.len(), output)?;
				output.extend_from_slice(value);
			},
			MarshalValue::Str(value) => {
				output.push(b'u');
				write_length(value.len(), output)?;
				output.extend_from_slice(value.as_bytes());
			},
			MarshalValue::InternedStr(value) => {
				output.push(b't');
				write_length(value.len(), output)?;
				output.extend_from_slice(value.as_bytes());
			},
			MarshalValue::Code(payload) => {
				output.push(b'C');
				write_length(payload.len(), output)?;
				output.extend_from_slice(payload);
			},
			MarshalValue::Slice(values) => {
				if version < 4 {
					return Err("slice objects require marshal version 4 or newer".to_owned());
				}
				output.push(b':');
				for value in values.iter().rev() {
					tasks.push(Task::Value(value, depth + 1, false));
				}
			},
			MarshalValue::StopIteration => output.push(b'S'),
			MarshalValue::Tuple(values) => {
				if version >= 4 && values.len() < 256 {
					output.push(b')');
					output.push(values.len() as u8);
				} else {
					output.push(b'(');
					write_length(values.len(), output)?;
				}
				for value in values.iter().rev() {
					tasks.push(Task::Value(value, depth + 1, false));
				}
			},
			MarshalValue::List(values) => {
				output.push(b'[');
				write_length(values.len(), output)?;
				for value in values.iter().rev() {
					tasks.push(Task::Value(value, depth + 1, false));
				}
			},
			MarshalValue::Set(values) | MarshalValue::FrozenSet(values) => {
				output.push(if matches!(value, MarshalValue::Set(_)) {
					b'<'
				} else {
					b'>'
				});
				write_length(values.len(), output)?;
				for value in values.iter().rev() {
					tasks.push(Task::Value(value, depth + 1, false));
				}
			},
			MarshalValue::Dict(entries) => {
				output.push(b'{');
				tasks.push(Task::Byte(b'0'));
				for (key, value) in entries.iter().rev() {
					tasks.push(Task::Value(value, depth + 1, false));
					tasks.push(Task::Value(key, depth + 1, false));
				}
			},
			MarshalValue::ReferenceTarget(..) | MarshalValue::Reference(_) => unreachable!(),
		}
		if flagged {
			let Some(tag) = output.get_mut(start) else {
				return Err("empty marshal reference target".to_owned());
			};
			*tag |= 0x80;
		}
	}
	Ok(())
}

fn write_reference(index: usize, output: &mut Vec<u8>) -> Result<(), String> {
	let index = i32::try_from(index).map_err(|_| "too many marshal references".to_owned())?;
	output.push(b'r');
	output.extend_from_slice(&index.to_le_bytes());
	Ok(())
}

fn object_sort_key(
	object: *mut PyObject,
	depth: usize,
	allow_code: bool,
) -> Result<Vec<u8>, String> {
	let value =
		object_to_value(object, depth, &mut HashSet::new(), allow_code, 2, &mut HashSet::new())?;
	encode(&value, 2)
}

fn encode_int(value: &BigInt, output: &mut Vec<u8>) -> Result<(), String> {
	if let Some(value) = value.to_i32() {
		output.push(b'i');
		output.extend_from_slice(&value.to_le_bytes());
		return Ok(());
	}
	output.push(b'l');
	let count = usize::try_from(value.bits().div_ceil(15))
		.map_err(|_| "integer too large to marshal".to_owned())?;
	let count = i32::try_from(count).map_err(|_| "integer too large to marshal".to_owned())?;
	let signed_count = if value.sign() == Sign::Minus {
		-count
	} else {
		count
	};
	output.extend_from_slice(&signed_count.to_le_bytes());
	// Repack the 32-bit words into 15-bit digits in one pass.
	let mut remaining = count as usize;
	let mut pending = 0_u64;
	let mut pending_bits = 0;
	for word in value.iter_u32_digits() {
		pending |= u64::from(word) << pending_bits;
		pending_bits += 32;
		while pending_bits >= 15 && remaining > 0 {
			output.extend_from_slice(&((pending & 0x7fff) as u16).to_le_bytes());
			pending >>= 15;
			pending_bits -= 15;
			remaining -= 1;
		}
	}
	if remaining > 0 {
		output.extend_from_slice(&((pending & 0x7fff) as u16).to_le_bytes());
	}
	Ok(())
}

fn encode_float(value: f64, version: i64, output: &mut Vec<u8>) -> Result<(), String> {
	if version >= 2 {
		output.push(b'g');
		output.extend_from_slice(&value.to_le_bytes());
		return Ok(());
	}
	output.push(b'f');
	write_ascii_float(value, output)
}

fn encode_complex(real: f64, imag: f64, version: i64, output: &mut Vec<u8>) -> Result<(), String> {
	if version >= 2 {
		output.push(b'y');
		output.extend_from_slice(&real.to_le_bytes());
		output.extend_from_slice(&imag.to_le_bytes());
		return Ok(());
	}
	output.push(b'x');
	write_ascii_float(real, output)?;
	write_ascii_float(imag, output)
}

fn write_ascii_float(value: f64, output: &mut Vec<u8>) -> Result<(), String> {
	let text = format!("{value:?}");
	let len = u8::try_from(text.len()).map_err(|_| "float representation too long".to_owned())?;
	output.push(len);
	output.extend_from_slice(text.as_bytes());
	Ok(())
}

fn write_length(length: usize, output: &mut Vec<u8>) -> Result<(), String> {
	let length = i32::try_from(length).map_err(|_| "marshal object is too large".to_owned())?;
	output.extend_from_slice(&length.to_le_bytes());
	Ok(())
}

#[derive(Clone, Copy)]
enum RebuildKind {
	Tuple,
	List,
	Dict,
	Set,
	FrozenSet,
	Slice,
}

enum RebuildTask {
	Visit(MarshalValue, usize),
	Finish {
		kind:         RebuildKind,
		child_count:  usize,
		reference_id: Option<usize>,
		target:       Option<*mut PyObject>,
	},
	FinishReference(usize),
}

fn to_object_stack(
	value: MarshalValue,
	depth: usize,
	references: &mut Vec<Option<*mut PyObject>>,
	roots: &mut Vec<*mut PyObject>,
) -> Result<*mut PyObject, String> {
	let mut tasks = vec![RebuildTask::Visit(value, depth)];
	let mut objects = Vec::new();
	while let Some(task) = tasks.pop() {
		match task {
			RebuildTask::Visit(value, depth) => {
				if depth >= MAX_DEPTH {
					return Err("marshal data too deeply nested".to_owned());
				}
				match value {
					MarshalValue::Reference(index) => {
						let object = references
							.get(index)
							.and_then(|object| *object)
							.ok_or_else(|| "invalid marshal reference".to_owned())?;
						objects.push(object);
					},
					MarshalValue::ReferenceTarget(index, value) => {
						if index > references.len() {
							return Err("non-sequential marshal reference".to_owned());
						}
						if index == references.len() {
							references.push(None);
						}
						if let Some(object) = references[index] {
							objects.push(object);
							continue;
						}
						match *value {
							MarshalValue::List(children) => {
								let object = unsafe { abi::seq::pon_build_list(ptr::null_mut(), 0) };
								if object.is_null() {
									return Err("failed to allocate unmarshalled list".to_owned());
								}
								references[index] = Some(object);
								roots.push(object);
								schedule_rebuild(
									&mut tasks,
									RebuildKind::List,
									children,
									depth,
									Some(index),
									Some(object),
								);
							},
							MarshalValue::Dict(entries) => {
								let object = unsafe { abi::map::pon_build_map(ptr::null_mut(), 0) };
								if object.is_null() {
									return Err("failed to allocate unmarshalled dict".to_owned());
								}
								references[index] = Some(object);
								roots.push(object);
								let children = entries
									.into_iter()
									.flat_map(|(key, value)| [key, value])
									.collect();
								schedule_rebuild(
									&mut tasks,
									RebuildKind::Dict,
									children,
									depth,
									Some(index),
									Some(object),
								);
							},
							other => {
								tasks.push(RebuildTask::FinishReference(index));
								tasks.push(RebuildTask::Visit(other, depth));
							},
						}
					},
					MarshalValue::Tuple(children) => {
						schedule_rebuild(&mut tasks, RebuildKind::Tuple, children, depth, None, None)
					},
					MarshalValue::List(children) => {
						schedule_rebuild(&mut tasks, RebuildKind::List, children, depth, None, None)
					},
					MarshalValue::Dict(entries) => {
						let children = entries
							.into_iter()
							.flat_map(|(key, value)| [key, value])
							.collect();
						schedule_rebuild(&mut tasks, RebuildKind::Dict, children, depth, None, None);
					},
					MarshalValue::Set(children) => {
						schedule_rebuild(&mut tasks, RebuildKind::Set, children, depth, None, None)
					},
					MarshalValue::FrozenSet(children) => {
						schedule_rebuild(&mut tasks, RebuildKind::FrozenSet, children, depth, None, None)
					},
					MarshalValue::Slice(children) => schedule_rebuild(
						&mut tasks,
						RebuildKind::Slice,
						Vec::from(*children),
						depth,
						None,
						None,
					),
					other => {
						let object = to_object_scalar(other)?;
						roots.push(object);
						objects.push(object);
					},
				}
			},
			RebuildTask::FinishReference(index) => {
				let object = objects
					.last()
					.copied()
					.ok_or_else(|| "missing marshal reference target".to_owned())?;
				references[index] = Some(object);
			},
			RebuildTask::Finish { kind, child_count, reference_id, target } => {
				if objects.len() < child_count {
					return Err("invalid marshal reconstruction traversal".to_owned());
				}
				let children = objects.split_off(objects.len() - child_count);
				let object = match kind {
					RebuildKind::List => {
						if let Some(target) = target {
							for child in children {
								if unsafe { abi::seq::pon_list_append(target, child) }.is_null() {
									return Err("failed to populate unmarshalled list".to_owned());
								}
							}
							target
						} else {
							unsafe { abi::seq::pon_build_list(items_ptr(&children), children.len()) }
						}
					},
					RebuildKind::Dict => {
						if children.len() % 2 != 0 {
							return Err("invalid marshal dictionary traversal".to_owned());
						}
						if let Some(target) = target {
							for pair in children.chunks_exact(2) {
								if unsafe { abi::map::pon_map_insert(target, pair[0], pair[1]) }.is_null() {
									return Err("failed to populate unmarshalled dict".to_owned());
								}
							}
							target
						} else {
							unsafe { abi::map::pon_build_map(items_ptr(&children), children.len() / 2) }
						}
					},
					RebuildKind::Tuple => unsafe {
						abi::seq::pon_build_tuple(items_ptr(&children), children.len())
					},
					RebuildKind::Set | RebuildKind::FrozenSet => unsafe {
						if matches!(kind, RebuildKind::FrozenSet) {
							abi::map::pon_build_frozenset(items_ptr(&children), children.len())
						} else {
							abi::map::pon_build_set(items_ptr(&children), children.len())
						}
					},
					RebuildKind::Slice => {
						if children.len() != 3 {
							return Err("slice has invalid marshal fields".to_owned());
						}
						let slice_type = crate::import::module_attr(intern("builtins"), intern("slice"))
							.ok_or_else(|| "builtins.slice is unavailable".to_owned())?;
						let mut args = children;
						unsafe { abi::pon_call(slice_type, args.as_mut_ptr(), args.len()) }
					},
				};
				if object.is_null() {
					return Err("failed to allocate unmarshalled object".to_owned());
				}
				if let Some(index) = reference_id {
					references[index] = Some(object);
				}
				roots.push(object);
				objects.push(object);
			},
		}
	}
	if objects.len() != 1 {
		return Err("invalid marshal reconstruction result".to_owned());
	}
	objects
		.pop()
		.ok_or_else(|| "missing unmarshalled root object".to_owned())
}

fn schedule_rebuild(
	tasks: &mut Vec<RebuildTask>,
	kind: RebuildKind,
	children: Vec<MarshalValue>,
	depth: usize,
	reference_id: Option<usize>,
	target: Option<*mut PyObject>,
) {
	let child_count = children.len();
	tasks.push(RebuildTask::Finish { kind, child_count, reference_id, target });
	for child in children.into_iter().rev() {
		tasks.push(RebuildTask::Visit(child, depth + 1));
	}
}

fn items_ptr(items: &[*mut PyObject]) -> *mut *mut PyObject {
	if items.is_empty() {
		ptr::null_mut()
	} else {
		items.as_ptr().cast_mut()
	}
}

fn to_object_scalar(value: MarshalValue) -> Result<*mut PyObject, String> {
	let object = match value {
		MarshalValue::None => unsafe { abi::pon_none() },
		MarshalValue::Bool(value) => bool_::from_bool(value),
		MarshalValue::Int(value) => int::from_bigint(value),
		MarshalValue::Float(value) => float::from_f64(value),
		MarshalValue::Complex(real, imag) => complex_::from_f64s(real, imag),
		MarshalValue::Bytes(value) => unsafe {
			abi::str_::pon_const_bytes(value.as_ptr(), value.len())
		},
		MarshalValue::Str(value) => unsafe { abi::pon_const_str(value.as_ptr(), value.len()) },
		MarshalValue::InternedStr(value) => crate::capi::intern_marshal_unicode(&value),
		MarshalValue::Code(payload) => match payload.first() {
			Some(0) => crate::dynexec::unmarshal_code_object_payload(&payload)?,
			Some(1) => crate::types::function::unmarshal_function_code_object_payload(&payload)?,
			_ => return Err("unknown Pon code-object marshal payload".to_owned()),
		},
		MarshalValue::StopIteration => {
			crate::import::module_attr(intern("builtins"), intern("StopIteration"))
				.ok_or_else(|| "builtins.StopIteration is unavailable".to_owned())?
		},
		MarshalValue::ReferenceTarget(..) | MarshalValue::Reference(_) => {
			return Err("reference marker passed as marshal scalar".to_owned());
		},
		MarshalValue::Tuple(_)
		| MarshalValue::List(_)
		| MarshalValue::Dict(_)
		| MarshalValue::Set(_)
		| MarshalValue::FrozenSet(_)
		| MarshalValue::Slice(_) => return Err("container passed as marshal scalar".to_owned()),
	};
	if object.is_null() {
		return Err("failed to allocate unmarshalled scalar".to_owned());
	}
	Ok(object)
}

fn bytes_payload(object: *mut PyObject) -> Option<&'static [u8]> {
	if object.is_null() || unsafe { dict::type_name(object) } != Some("bytes") {
		return None;
	}
	// SAFETY: Exact bytes instances use the runtime's `PyBytes` layout.
	Some(unsafe { (*object.cast::<crate::types::bytes_::PyBytes>()).as_slice() })
}

fn marshal_buffer_bytes(object: *mut PyObject) -> Result<Option<Vec<u8>>, String> {
	if object.is_null() {
		return Ok(None);
	}
	let type_name = unsafe { dict::type_name(object) }.unwrap_or("object");
	if type_name == "bytearray" {
		// SAFETY: The exact bytearray type uses the `PyByteArray` layout.
		return Ok(Some(
			unsafe { (&*object.cast::<crate::types::bytearray_::PyByteArray>()).as_slice() }.to_vec(),
		));
	}
	if type_name == "memoryview" {
		let view = unsafe { &*object.cast::<crate::types::memoryview::PyMemoryView>() };
		if view.released {
			return Err("cannot marshal a released memoryview".to_owned());
		}
		// SAFETY: The live memoryview retains its exporter and its data/len pair
		// describes the visible contiguous byte span.
		let bytes = unsafe { view.as_slice() }.to_vec();
		return Ok(Some(bytes));
	}
	if type_name == "array.array" {
		// SAFETY: `buffer_view` accepts only the native array type and returns a
		// contiguous span owned by that live object.
		let Some(view) = (unsafe { super::array::buffer_view(object) }) else {
			return Ok(None);
		};
		if view.len == 0 {
			return Ok(Some(Vec::new()));
		}
		// SAFETY: The array remains alive for this call and `view.len` is the
		// byte length of its initialized backing storage.
		return Ok(Some(unsafe { std::slice::from_raw_parts(view.data, view.len) }.to_vec()));
	}
	Ok(None)
}

fn raise_type_error(message: &str) -> *mut PyObject {
	unsafe { abi::exc::pon_raise_type_error(message.as_ptr(), message.len()) }
}

fn raise_value_error(message: &str) -> *mut PyObject {
	crate::abi::exc::raise_kind_error_text(ExceptionKind::ValueError, message)
}

fn raise_decode_error(error: DecodeError) -> *mut PyObject {
	match error {
		DecodeError::Eof => {
			crate::abi::exc::raise_kind_error_text(ExceptionKind::EOFError, "marshal data too short")
		},
		DecodeError::Invalid(message) => raise_value_error(&message),
		DecodeError::Python => ptr::null_mut(),
	}
}

fn options(
	positional: &[*mut PyObject],
	keywords: &[(u32, *mut PyObject)],
	version_position: Option<usize>,
	allow_code_position: Option<usize>,
	function: &str,
) -> Result<(i64, bool), *mut PyObject> {
	let mut version = 5;
	let mut allow_code = true;
	let mut version_seen = false;
	let mut allow_code_seen = false;
	if let Some(index) = version_position {
		if let Some(&value) = positional.get(index) {
			version = unsafe { int::to_i64(value) }
				.ok_or_else(|| raise_type_error("marshal version must be an integer"))?;
			version_seen = true;
		}
	}
	if let Some(index) = allow_code_position
		&& let Some(&value) = positional.get(index)
	{
		allow_code = unsafe { bool_::to_bool(value) }
			.ok_or_else(|| raise_type_error("allow_code must be a bool"))?;
		allow_code_seen = true;
	}
	for &(name, value) in keywords {
		let Some(name) = crate::intern::resolve(name) else {
			return Err(raise_type_error("marshal keyword name is invalid"));
		};
		match name.as_str() {
			"version" if version_position.is_some() => {
				if version_seen {
					return Err(raise_type_error("marshal got multiple values for version"));
				}
				version = unsafe { int::to_i64(value) }
					.ok_or_else(|| raise_type_error("marshal version must be an integer"))?;
				version_seen = true;
			},
			"allow_code" => {
				if allow_code_seen {
					return Err(raise_type_error("marshal got multiple values for allow_code"));
				}
				let truth = unsafe { abi::pon_is_true(value) };
				if truth < 0 {
					return Err(ptr::null_mut());
				}
				allow_code = truth != 0;
				allow_code_seen = true;
			},
			other => {
				return Err(raise_type_error(&format!(
					"{function}() got an unexpected keyword argument '{other}'"
				)));
			},
		}
	}
	if !(0..=5).contains(&version) {
		return Err(raise_value_error("marshal version must be between 0 and 5"));
	}
	Ok((version, allow_code))
}

unsafe extern "C" fn dumps_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let Some(args) = (unsafe { phase_b_args(argv, argc) }) else {
		return raise_type_error("dumps() received invalid argument storage");
	};
	if args.len() != 3 {
		return raise_type_error("dumps() takes 1 or 2 positional arguments");
	}
	let (version, allow_code) = match options(args, &[], Some(1), Some(2), "dumps") {
		Ok(options) => options,
		Err(error) => return error,
	};
	let value = match object_to_value(
		args[0],
		0,
		&mut HashSet::new(),
		allow_code,
		version,
		&mut HashSet::new(),
	) {
		Ok(value) => value,
		Err(message) => return raise_value_error(&message),
	};
	let encoded = match encode(&value, version) {
		Ok(bytes) => bytes,
		Err(message) => return raise_value_error(&message),
	};
	unsafe { abi::str_::pon_const_bytes(encoded.as_ptr(), encoded.len()) }
}

unsafe extern "C" fn dump_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let Some(args) = (unsafe { phase_b_args(argv, argc) }) else {
		return raise_type_error("dump() received invalid argument storage");
	};
	if args.len() != 4 {
		return raise_type_error("dump() takes 2 or 3 positional arguments");
	}
	let (version, allow_code) = match options(args, &[], Some(2), Some(3), "dump") {
		Ok(options) => options,
		Err(error) => return error,
	};
	let value = match object_to_value(
		args[0],
		0,
		&mut HashSet::new(),
		allow_code,
		version,
		&mut HashSet::new(),
	) {
		Ok(value) => value,
		Err(message) => return raise_value_error(&message),
	};
	let encoded = match encode(&value, version) {
		Ok(bytes) => bytes,
		Err(message) => return raise_value_error(&message),
	};
	let write_method = unsafe { abi::pon_get_attr(args[1], intern("write"), ptr::null_mut()) };
	if write_method.is_null() {
		return ptr::null_mut();
	}
	let bytes = unsafe { abi::str_::pon_const_bytes(encoded.as_ptr(), encoded.len()) };
	if bytes.is_null() {
		return ptr::null_mut();
	}
	let mut write_args = [bytes];
	if unsafe { abi::pon_call(write_method, write_args.as_mut_ptr(), 1) }.is_null() {
		return ptr::null_mut();
	}
	unsafe { abi::pon_none() }
}

unsafe extern "C" fn loads_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let Some(args) = (unsafe { phase_b_args(argv, argc) }) else {
		return raise_type_error("loads() received invalid argument storage");
	};
	if args.len() != 2 {
		return raise_type_error("loads() takes exactly one positional argument");
	}
	let (_, allow_code) = match options(args, &[], None, Some(1), "loads") {
		Ok(options) => options,
		Err(error) => return error,
	};
	let Some(bytes) = bytes_payload(args[0]) else {
		return raise_type_error("marshal.loads() argument must be a bytes object");
	};
	let mut decoder = Decoder::from_bytes(bytes, allow_code);
	let value = match decoder.value(0) {
		Ok(value) => value,
		Err(error) => return raise_decode_error(error),
	};
	let mut references = Vec::new();
	let mut roots = Vec::new();
	let _roots = abi::scoped_roots(&roots as *const Vec<*mut PyObject>);
	match to_object_stack(value, 0, &mut references, &mut roots) {
		Ok(object) => object,
		Err(message) => raise_value_error(&message),
	}
}

unsafe extern "C" fn load_entry(argv: *mut *mut PyObject, argc: usize) -> *mut PyObject {
	let Some(args) = (unsafe { phase_b_args(argv, argc) }) else {
		return raise_type_error("load() received invalid argument storage");
	};
	if args.len() != 2 {
		return raise_type_error("load() takes exactly one positional argument");
	}
	let (_, allow_code) = match options(args, &[], None, Some(1), "load") {
		Ok(options) => options,
		Err(error) => return error,
	};
	let file = crate::tag::untag_arg(args[0]);
	if file.is_null() || !crate::tag::is_heap(file) {
		let type_name = unsafe { dict::type_name(args[0]) }.unwrap_or("object");
		return raise_type_error(&format!("marshal.load() expected a file, got '{type_name}'"));
	}
	let readinto_method = unsafe { abi::pon_get_attr(file, intern("readinto"), ptr::null_mut()) };
	let read_method = if readinto_method.is_null() {
		crate::thread_state::pon_err_clear();
		unsafe { abi::pon_get_attr(file, intern("read"), ptr::null_mut()) }
	} else {
		ptr::null_mut()
	};
	if read_method.is_null() && readinto_method.is_null() {
		return ptr::null_mut();
	}
	let mut decoder = Decoder::from_file(read_method, readinto_method, allow_code);
	let value = match decoder.value(0) {
		Ok(value) => value,
		Err(error) => return raise_decode_error(error),
	};
	let mut references = Vec::new();
	let mut roots = Vec::new();
	let _roots = abi::scoped_roots(&roots as *const Vec<*mut PyObject>);
	match to_object_stack(value, 0, &mut references, &mut roots) {
		Ok(object) => object,
		Err(message) => raise_value_error(&message),
	}
}

unsafe fn phase_b_args<'a>(argv: *mut *mut PyObject, argc: usize) -> Option<&'a [*mut PyObject]> {
	if argc == 0 {
		return Some(&[]);
	}
	if argv.is_null() {
		return None;
	}
	// SAFETY: Phase-B invocation supplies `argc` normalized argument slots.
	Some(unsafe { std::slice::from_raw_parts(argv, argc) })
}

/// Builds the native `marshal` module.
pub(super) fn make_module() -> Result<*mut PyObject, String> {
	let name = unsafe { abi::pon_const_str(b"marshal".as_ptr(), 7) };
	let version = int::from_i64(5);
	if name.is_null() || version.is_null() {
		return Err("failed to allocate marshal module attributes".to_owned());
	}
	let mut attrs = vec![(intern("__name__"), name), (intern("version"), version)];
	let mut dump_version = [int::from_i64(5)];
	let mut dumps_version = [int::from_i64(5)];
	let mut dump_allow_code = [bool_::from_bool(true)];
	let mut dumps_allow_code = [bool_::from_bool(true)];
	let mut load_allow_code = [bool_::from_bool(true)];
	let mut loads_allow_code = [bool_::from_bool(true)];
	for function in [
		marshal_function_attr(
			"dump",
			dump_entry,
			&["value", "file", "version", "allow_code"],
			3,
			0,
			1,
			&mut dump_version,
			&["allow_code"],
			&mut dump_allow_code,
		)?,
		marshal_function_attr(
			"dumps",
			dumps_entry,
			&["value", "version", "allow_code"],
			2,
			0,
			1,
			&mut dumps_version,
			&["allow_code"],
			&mut dumps_allow_code,
		)?,
		marshal_function_attr(
			"load",
			load_entry,
			&["file", "allow_code"],
			1,
			0,
			1,
			&mut [],
			&["allow_code"],
			&mut load_allow_code,
		)?,
		marshal_function_attr(
			"loads",
			loads_entry,
			&["data", "allow_code"],
			1,
			0,
			1,
			&mut [],
			&["allow_code"],
			&mut loads_allow_code,
		)?,
	] {
		attrs.push(function);
	}
	install_module("marshal", attrs)
}

fn marshal_function_attr(
	name: &str,
	entry: BuiltinFn,
	parameter_names: &[&str],
	positional_only_count: u32,
	positional_count: u32,
	keyword_only_count: u32,
	defaults: &mut [*mut PyObject],
	keyword_default_names: &[&str],
	keyword_defaults: &mut [*mut PyObject],
) -> Result<(u32, *mut PyObject), String> {
	let names = parameter_names
		.iter()
		.map(|name| intern(name))
		.collect::<Vec<_>>();
	let kw_names = keyword_default_names
		.iter()
		.map(|name| intern(name))
		.collect::<Vec<_>>();
	let params = abi::ParamSpec {
		names: if names.is_empty() {
			ptr::null()
		} else {
			names.as_ptr()
		},
		total_param_count: names.len() as u32,
		positional_only_count,
		positional_count,
		keyword_only_count,
		varargs_name: 0,
		varkw_name: 0,
	};
	let code = abi::CodeInfo {
		entry:         entry as *const u8,
		params:        &params,
		name_interned: intern(name),
		n_locals:      0,
		n_feedback:    0,
		flags:         0,
	};
	let function = unsafe {
		abi::call::pon_make_function_full(
			&code,
			if defaults.is_empty() {
				ptr::null_mut()
			} else {
				defaults.as_mut_ptr()
			},
			defaults.len(),
			if kw_names.is_empty() {
				ptr::null()
			} else {
				kw_names.as_ptr()
			},
			if keyword_defaults.is_empty() {
				ptr::null_mut()
			} else {
				keyword_defaults.as_mut_ptr()
			},
			keyword_defaults.len(),
			ptr::null(),
			ptr::null_mut(),
			0,
		)
	};
	if function.is_null() {
		return Err(format!("failed to allocate marshal.{name}"));
	}
	crate::types::function::mark_native_function(function);
	Ok((intern(name), function))
}

#[cfg(test)]
mod tests {
	use proptest::{num::f64::ANY, prelude::*};

	use super::*;

	#[test]
	fn bool_wire_tags_match_cpython() {
		assert_eq!(encode(&MarshalValue::Bool(true), 5).expect("encode true"), b"T");
		assert_eq!(encode(&MarshalValue::Bool(false), 5).expect("encode false"), b"F");
	}

	#[test]
	fn nested_data_values_round_trip() {
		let value = MarshalValue::Dict(vec![
			(MarshalValue::Str("flag".to_owned()), MarshalValue::Bool(true)),
			(
				MarshalValue::Str("values".to_owned()),
				MarshalValue::Tuple(vec![
					MarshalValue::Int(BigInt::from(i64::MAX) + BigInt::from(1)),
					MarshalValue::Bytes(vec![0, 0xff, b'P']),
					MarshalValue::Float(-0.0),
				]),
			),
		]);
		let encoded = encode(&value, 5).expect("encode value");
		let mut decoder = Decoder::from_bytes(&encoded, true);
		let decoded = decoder.value(0).expect("decode value");
		assert!(matches!(decoded, MarshalValue::Dict(_)));
	}

	#[test]
	fn decodes_cpython_reference_flag_on_short_tuple() {
		let mut decoder = Decoder::from_bytes(&[0xa9, 2, b'T', b'F'], true);
		let decoded = decoder.value(0).expect("decode tuple");
		let MarshalValue::ReferenceTarget(0, tuple) = decoded else {
			panic!("tuple reference target")
		};
		assert!(matches!(
			*tuple,
			MarshalValue::Tuple(items)
				if matches!(items.as_slice(), [MarshalValue::Bool(true), MarshalValue::Bool(false)])
		));
	}

	#[test]
	fn truncated_and_non_normalized_data_are_rejected() {
		let mut truncated = Decoder::from_bytes(b"g", true);
		assert!(matches!(truncated.value(0), Err(DecodeError::Eof)));
		let mut non_normalized = Decoder::from_bytes(b"l\x02\x00\x00\x00\x00\x00\x00\x00", true);
		assert!(matches!(non_normalized.value(0), Err(DecodeError::Invalid(_))));
	}

	#[test]
	fn rejects_excessive_nesting_before_stack_exhaustion() {
		let mut data = Vec::with_capacity(MAX_DEPTH * 5 + 1);
		for _ in 0..=MAX_DEPTH {
			data.extend_from_slice(b"[\x01\x00\x00\x00");
		}
		data.push(b'N');
		let mut decoder = Decoder::from_bytes(&data, true);
		assert!(matches!(decoder.value(0), Err(DecodeError::Invalid(_))));
	}

	#[test]
	fn claimed_lengths_do_not_reserve_memory_for_missing_items() {
		// Each 5-byte header claims 10 million items that never follow.
		let data = b"[\x80\x96\x98\x00".repeat(MAX_DEPTH - 1);
		let mut decoder = Decoder::from_bytes(&data, true);
		assert!(matches!(decoder.value(0), Err(DecodeError::Eof)));
	}

	fn any_value() -> impl Strategy<Value = MarshalValue> {
		let leaf = prop_oneof![
			Just(MarshalValue::None),
			Just(MarshalValue::StopIteration),
			any::<bool>().prop_map(MarshalValue::Bool),
			proptest::collection::vec(any::<u8>(), 0..24)
				.prop_map(|bytes| MarshalValue::Int(BigInt::from_signed_bytes_le(&bytes))),
			ANY.prop_map(MarshalValue::Float),
			(ANY, ANY).prop_map(|(real, imag)| MarshalValue::Complex(real, imag)),
			proptest::collection::vec(any::<u8>(), 0..300).prop_map(MarshalValue::Bytes),
			any::<String>().prop_map(MarshalValue::Str),
			// Tuples of 256 and more items have another form.
			(250usize..260).prop_map(|len| MarshalValue::Tuple(vec![MarshalValue::None; len])),
		];
		leaf.prop_recursive(4, 40, 6, |value| {
			let items = proptest::collection::vec(value.clone(), 0..6);
			prop_oneof![
				items.clone().prop_map(MarshalValue::Tuple),
				items.prop_map(MarshalValue::List),
				proptest::collection::vec((value.clone(), value.clone()), 0..4)
					.prop_map(MarshalValue::Dict),
				[value.clone(), value.clone(), value]
					.prop_map(|bounds| MarshalValue::Slice(Box::new(bounds))),
			]
		})
	}

	proptest! {
		#[test]
		fn any_data_value_round_trips(value in any_value()) {
			let encoded = encode(&value, 5).expect("encode");
			let mut decoder = Decoder::from_bytes(&encoded, true);
			let decoded = decoder.value(0).expect("decode");
			prop_assert_eq!(decoder.offset, encoded.len());
			prop_assert_eq!(encode(&decoded, 5).expect("encode again"), encoded);
			// NaN differs from itself, but not in its debug format.
			prop_assert_eq!(format!("{decoded:?}"), format!("{value:?}"));
		}

		/// Damaged data gives a value or an error, never a crash.
		#[test]
		fn damaged_data_is_handled(
			value in any_value(),
			changes in proptest::collection::vec((any::<usize>(), any::<u8>()), 0..6),
			cut in any::<usize>(),
		) {
			let mut data = encode(&value, 5).expect("encode");
			for (at, byte) in changes {
				let len = data.len();
				data[at % len] = byte;
			}
			data.truncate(1 + cut % (2 * data.len()));
			let _ = Decoder::from_bytes(&data, true).value(0);
		}
	}

	#[test]
	fn integers_round_trip_across_digit_boundaries() {
		for bits in [31, 32, 44, 45, 46, 59, 60, 61, 63, 64, 95, 96, 480, 481, 9001] {
			let power: BigInt = BigInt::from(1) << bits;
			for value in [power.clone(), power - 1_i32] {
				for value in [value.clone(), -value] {
					let encoded = encode(&MarshalValue::Int(value.clone()), 5).expect("encode");
					let mut decoder = Decoder::from_bytes(&encoded, true);
					assert!(
						matches!(decoder.value(0), Ok(MarshalValue::Int(decoded)) if decoded == value)
					);
				}
			}
		}
	}
}
