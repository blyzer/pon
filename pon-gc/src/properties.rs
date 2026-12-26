//! Property-based tests: collections on random object graphs.

use std::collections::BTreeSet;

use proptest::{collection::vec, prelude::*};

use super::{
	GcTypeInfo, Heap, TypeId,
	tests::{Roots, reset_write_barrier_for_test},
};

const NODE: TypeId = TypeId(1);
const EDGES: usize = 3;
/// Edge slots, followed by the node's index.
const HEADER: usize = (EDGES + 1) * size_of::<usize>();

unsafe extern "C" fn trace_node(object: *mut u8, visitor: &mut dyn FnMut(*mut u8)) {
	for slot in 0..EDGES {
		visitor(unsafe { *object.cast::<*mut u8>().add(slot) });
	}
}

#[derive(Clone, Debug)]
struct Round {
	/// Bytes after the header of each new node.
	new_nodes: Vec<usize>,
	/// Source, slot and target. All indices wrap around the live nodes.
	edges:     Vec<(usize, usize, Option<usize>)>,
	/// Node and an offset into it, since interior pointers keep objects alive.
	/// `usize::MAX` is the last byte.
	roots:     Vec<(usize, usize)>,
}

fn round() -> impl Strategy<Value = Round> {
	let size = prop_oneof![4 => 0usize..64, 2 => 0usize..1100, 1 => 1000usize..9000];
	// More nodes of one size than a span or a word of its bitmaps holds.
	let burst =
		(900usize..992, 60usize..150).prop_map(|(size, count)| std::vec::from_elem(size, count));
	let new_nodes = prop_oneof![4 => vec(size, 0..30), 1 => burst];
	let edge = (any::<usize>(), 0..EDGES, proptest::option::weighted(0.8, any::<usize>()));
	let offset = prop_oneof![any::<usize>(), Just(usize::MAX)];
	(new_nodes, vec(edge, 0..60), vec((any::<usize>(), offset), 0..5))
		.prop_map(|(new_nodes, edges, roots)| Round { new_nodes, edges, roots })
}

#[derive(Clone, Copy)]
struct Node {
	address: *mut u8,
	size:    usize,
	edges:   [Option<usize>; EDGES],
}

proptest! {
	/// A collection keeps the nodes that a root reaches, intact, and those
	/// allocated since the last collection. It frees all others.
	#[test]
	fn collections_keep_exactly_what_is_reachable(rounds in vec(round(), 1..6)) {
		let _marking = reset_write_barrier_for_test();
		let heap = Heap::new();
		heap.register_type(NODE, GcTypeInfo { size: HEADER, trace: trace_node, finalize: None });
		let mut nodes: Vec<Node> = Vec::new();
		let mut live: BTreeSet<usize> = BTreeSet::new();
		for round in rounds {
			let first_new = nodes.len();
			for extra in round.new_nodes {
				let size = HEADER + extra;
				let address = heap.alloc(size, NODE);
				unsafe { *address.cast::<usize>().add(EDGES) = nodes.len() };
				live.insert(nodes.len());
				nodes.push(Node { address, size, edges: [None; EDGES] });
			}
			let ids: Vec<usize> = live.iter().copied().collect();
			if ids.is_empty() {
				continue;
			}
			for (from, slot, to) in round.edges {
				let from = ids[from % ids.len()];
				let to = to.map(|to| ids[to % ids.len()]);
				nodes[from].edges[slot] = to;
				let target = to.map_or(std::ptr::null_mut(), |to| nodes[to].address);
				unsafe { *nodes[from].address.cast::<*mut u8>().add(slot) = target };
			}
			let mut roots = Vec::new();
			let mut pending = Vec::new();
			for (node, offset) in round.roots {
				let id = ids[node % ids.len()];
				let size = nodes[id].size;
				let offset = if offset == usize::MAX {
					size - 1
				} else {
					offset % size
				};
				roots.push(nodes[id].address.wrapping_add(offset));
				pending.push(id);
			}
			live.clear();
			while let Some(id) = pending.pop() {
				if live.insert(id) {
					pending.extend(nodes[id].edges.iter().flatten());
				}
			}

			heap.collect(&mut Roots(roots));

			let new_garbage = (first_new..nodes.len()).filter(|id| !live.contains(id)).count();
			prop_assert_eq!(heap.stats().objects, live.len() + new_garbage);
			for &id in &live {
				let node = nodes[id];
				prop_assert!(heap.describe_objects(&[node.address])[0].is_some());
				prop_assert_eq!(unsafe { *node.address.cast::<usize>().add(EDGES) }, id);
				for (slot, edge) in node.edges.iter().enumerate() {
					let target = edge.map_or(std::ptr::null_mut(), |to| nodes[to].address);
					prop_assert_eq!(unsafe { *node.address.cast::<*mut u8>().add(slot) }, target);
				}
			}
		}
	}
}
