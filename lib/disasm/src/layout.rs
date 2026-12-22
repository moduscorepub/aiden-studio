//! Sugiyama layered DAG layout and orthogonal Manhattan edge routing for
//! Control-Flow Graphs (CFGs) and Call/Xref Proximity Graphs.
//!
//! Stages:
//! 1. Measure each basic block / symbol box from its tokenized text lines.
//! 2. Iterative DFS from `entry_id` (and any disconnected components) to detect
//!    cycle back-edges.
//! 3. Longest-path layering (rank assignment) on the acyclic core.
//! 4. Multi-pass barycenter crossing minimization with true-left / false-right
//!    tie-breaking.
//! 5. Balanced horizontal coordinate assignment with strict overlap resolution
//!    (`node_gap_x`).
//! 6. Orthogonal Manhattan edge routing with distributed ports, staggered
//!    inter-layer channel tracks, long-edge corridors, and side-gutter
//!    back-edges.

use std::collections::VecDeque;

use aiden_hash::HashMap;

use crate::types::{
	CfgEdge, CfgEdgeKind, CfgGraph, CfgLayout, LayoutEdge, LayoutNode, ProximityGraph,
};

/// Typography and spacing parameters driving [`layout_cfg`] and
/// [`layout_proximity`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LayoutMetrics {
	/// Minimum horizontal spacing between adjacent nodes in the same layer (px).
	pub node_gap_x:     f64,
	/// Base vertical spacing between consecutive layers (px).
	pub layer_gap_y:    f64,
	/// Outer canvas margin around the entire graph (px).
	pub padding:        f64,
	/// Monospace character advance width used for node width estimation (px).
	pub char_width:     f64,
	/// Single disassembly / symbol line height (px).
	pub line_height:    f64,
	/// Block header bar height (px).
	pub header_height:  f64,
	/// Horizontal inner padding on each side of a block (px).
	pub node_pad_x:     f64,
	/// Vertical inner padding at top/bottom of block body (px).
	pub node_pad_y:     f64,
	/// Minimum block width (px).
	pub min_node_width: f64,
	/// Maximum block width before line clipping/wrapping (px).
	pub max_node_width: f64,
}

impl Default for LayoutMetrics {
	fn default() -> Self {
		Self {
			node_gap_x:     36.0,
			layer_gap_y:    52.0,
			padding:        32.0,
			char_width:     7.5,
			line_height:    18.0,
			header_height:  26.0,
			node_pad_x:     12.0,
			node_pad_y:     8.0,
			min_node_width: 180.0,
			max_node_width: 560.0,
		}
	}
}

/// Internal measured node representation shared by CFG and Proximity Graph
/// layout.
struct MeasuredNode {
	id:     u32,
	width:  f64,
	height: f64,
}

/// Internal edge using dense indices into `MeasuredNode`s.
struct DenseEdge {
	from:    usize,
	to:      usize,
	kind:    CfgEdgeKind,
	label:   Option<String>,
	is_back: bool,
}

/// Lay out a function's Control-Flow Graph using Sugiyama layered DAG layout
/// and orthogonal Manhattan edge routing.
pub fn layout_cfg(graph: &CfgGraph, metrics: &LayoutMetrics) -> CfgLayout {
	if graph.blocks.is_empty() {
		return CfgLayout::default();
	}

	let mut id_to_idx = HashMap::default();
	let mut nodes = Vec::with_capacity(graph.blocks.len());
	for (idx, block) in graph.blocks.iter().enumerate() {
		id_to_idx.insert(block.id, idx);

		let header_chars = block
			.label
			.as_ref()
			.map_or(14, |l| l.chars().count())
			.max(14);
		let mut max_chars = header_chars;
		for line in &block.lines {
			let tok_chars: usize = line.tokens.iter().map(|t| t.text.chars().count()).sum();
			let cmt_chars = line.comment.as_ref().map_or(0, |c| c.chars().count() + 4);
			// Address prefix (~11 chars) + instruction tokens + optional comment.
			let total = 11 + tok_chars + cmt_chars;
			if total > max_chars {
				max_chars = total;
			}
		}

		let raw_w = (max_chars as f64) * metrics.char_width + 2.0 * metrics.node_pad_x;
		let width = raw_w.clamp(metrics.min_node_width, metrics.max_node_width);
		let line_count = block.lines.len().max(1) as f64;
		let height =
			metrics.header_height + 2.0 * metrics.node_pad_y + line_count * metrics.line_height;
		nodes.push(MeasuredNode { id: block.id, width, height });
	}

	let entry_idx = id_to_idx.get(&graph.entry_id).copied().unwrap_or(0);
	let edges = resolve_edges(&graph.edges, &id_to_idx);
	run_sugiyama(&nodes, edges, entry_idx, metrics)
}

/// Lay out a Call Graph or Xrefs Proximity Graph using the same Sugiyama
/// layered DAG engine with compact single-line symbol boxes.
pub fn layout_proximity(graph: &ProximityGraph, metrics: &LayoutMetrics) -> CfgLayout {
	if graph.nodes.is_empty() {
		return CfgLayout::default();
	}

	let mut id_to_idx = HashMap::default();
	let mut nodes = Vec::with_capacity(graph.nodes.len());
	let mut center_idx = 0usize;

	let min_w = (metrics.min_node_width * 0.75).max(120.0);
	let box_h = metrics.header_height + metrics.line_height + metrics.node_pad_y;

	for (idx, node) in graph.nodes.iter().enumerate() {
		id_to_idx.insert(node.id, idx);
		if node.is_center || node.ea == graph.center_ea {
			center_idx = idx;
		}
		let label_chars = node.name.chars().count() + node.kind.chars().count() + 6;
		let raw_w = (label_chars as f64) * metrics.char_width + 2.0 * metrics.node_pad_x;
		let width = raw_w.clamp(min_w, metrics.max_node_width);
		nodes.push(MeasuredNode { id: node.id, width, height: box_h });
	}

	let edges = resolve_edges(&graph.edges, &id_to_idx);
	run_sugiyama(&nodes, edges, center_idx, metrics)
}

fn resolve_edges(raw: &[CfgEdge], id_to_idx: &HashMap<u32, usize>) -> Vec<DenseEdge> {
	let mut edges = Vec::with_capacity(raw.len());
	for e in raw {
		let (Some(&from), Some(&to)) = (id_to_idx.get(&e.from), id_to_idx.get(&e.to)) else {
			continue;
		};
		edges.push(DenseEdge { from, to, kind: e.kind, label: e.label.clone(), is_back: false });
	}
	edges
}

/// Core Sugiyama layered DAG + orthogonal routing pipeline.
fn run_sugiyama(
	nodes: &[MeasuredNode],
	mut edges: Vec<DenseEdge>,
	entry_idx: usize,
	metrics: &LayoutMetrics,
) -> CfgLayout {
	let n = nodes.len();

	// -----------------------------------------------------------------------
	// Step 2: Iterative DFS cycle detection to classify back-edges.
	// -----------------------------------------------------------------------
	let mut adj: Vec<Vec<usize>> = vec![Vec::new(); n];
	for (ei, e) in edges.iter().enumerate() {
		adj[e.from].push(ei);
	}
	// Visit True branches before False branches so initial DFS discovery puts
	// True left.
	for list in &mut adj {
		list.sort_by_key(|&ei| edge_order_key(edges[ei].kind));
	}

	let mut state = vec![0u8; n]; // 0 = unvisited, 1 = on stack, 2 = finished
	let mut discovery = vec![usize::MAX; n];
	let mut disc_counter = 0usize;

	let mut roots = Vec::with_capacity(n);
	roots.push(entry_idx);
	for i in 0..n {
		if i != entry_idx {
			roots.push(i);
		}
	}

	for root in roots {
		if state[root] != 0 {
			continue;
		}
		state[root] = 1;
		discovery[root] = disc_counter;
		disc_counter += 1;
		let mut stack: Vec<(usize, usize)> = vec![(root, 0)];
		while let Some((u, next_pos)) = stack.last_mut() {
			let u_val = *u;
			if *next_pos < adj[u_val].len() {
				let ei = adj[u_val][*next_pos];
				*next_pos += 1;
				let v = edges[ei].to;
				if v == u_val || state[v] == 1 {
					edges[ei].is_back = true;
				} else if state[v] == 0 {
					state[v] = 1;
					discovery[v] = disc_counter;
					disc_counter += 1;
					stack.push((v, 0));
				}
			} else {
				state[u_val] = 2;
				stack.pop();
			}
		}
	}

	// Build DAG adjacency (excluding back-edges).
	let mut dag_out: Vec<Vec<(usize, CfgEdgeKind)>> = vec![Vec::new(); n];
	let mut dag_in: Vec<Vec<(usize, CfgEdgeKind)>> = vec![Vec::new(); n];
	let mut in_deg = vec![0usize; n];
	for e in &edges {
		if e.is_back {
			continue;
		}
		dag_out[e.from].push((e.to, e.kind));
		dag_in[e.to].push((e.from, e.kind));
		in_deg[e.to] += 1;
	}

	// -----------------------------------------------------------------------
	// Step 3: Longest-path layering (rank assignment).
	// -----------------------------------------------------------------------
	let mut rank = vec![0usize; n];
	let mut queue = VecDeque::new();
	for (i, &deg) in in_deg.iter().enumerate() {
		if deg == 0 {
			queue.push_back(i);
		}
	}
	while let Some(u) = queue.pop_front() {
		let next_rank = rank[u] + 1;
		for &(v, _) in &dag_out[u] {
			if next_rank > rank[v] {
				rank[v] = next_rank;
			}
			in_deg[v] -= 1;
			if in_deg[v] == 0 {
				queue.push_back(v);
			}
		}
	}

	let num_layers = rank.iter().copied().max().unwrap_or(0) + 1;
	let mut layers: Vec<Vec<usize>> = vec![Vec::new(); num_layers];
	for i in 0..n {
		layers[rank[i]].push(i);
	}
	for layer in &mut layers {
		layer.sort_by_key(|&u| discovery[u]);
	}

	// -----------------------------------------------------------------------
	// Step 4: Multi-pass barycenter ordering within layers.
	// -----------------------------------------------------------------------
	let mut order_in_layer = vec![0usize; n];
	update_layer_positions(&layers, &mut order_in_layer);

	for _pass in 0..6 {
		// Downward sweep: order layer `l` by parent positions.
		for layer in layers.iter_mut().skip(1) {
			let mut scored: Vec<(f64, usize, usize)> = layer
				.iter()
				.enumerate()
				.map(|(cur_pos, &u)| {
					let score = barycenter_down(&dag_in[u], &order_in_layer, cur_pos);
					(score, cur_pos, u)
				})
				.collect();
			scored.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
			*layer = scored.into_iter().map(|(_, _, u)| u).collect();
			for (pos, &u) in layer.iter().enumerate() {
				order_in_layer[u] = pos;
			}
		}

		// Upward sweep: order layer `l` by child positions.
		for layer in layers[..num_layers.saturating_sub(1)].iter_mut().rev() {
			let mut scored: Vec<(f64, usize, usize)> = layer
				.iter()
				.enumerate()
				.map(|(cur_pos, &u)| {
					let score = barycenter_up(&dag_out[u], &order_in_layer, cur_pos);
					(score, cur_pos, u)
				})
				.collect();
			scored.sort_by(|a, b| a.0.total_cmp(&b.0).then_with(|| a.1.cmp(&b.1)));
			*layer = scored.into_iter().map(|(_, _, u)| u).collect();
			for (pos, &u) in layer.iter().enumerate() {
				order_in_layer[u] = pos;
			}
		}
	}

	// -----------------------------------------------------------------------
	// Step 5: Vertical & balanced horizontal coordinate assignment.
	// -----------------------------------------------------------------------
	let mut layer_height = vec![0.0f64; num_layers];
	for (l, layer) in layers.iter().enumerate() {
		layer_height[l] = layer
			.iter()
			.map(|&u| nodes[u].height)
			.fold(0.0f64, f64::max);
	}

	// Count forward edges leaving each layer to size vertical routing channels
	// cleanly.
	let mut gap_edge_counts = vec![0usize; num_layers];
	for e in &edges {
		if !e.is_back && rank[e.from] < num_layers {
			gap_edge_counts[rank[e.from]] += 1;
		}
	}

	let mut layer_y = vec![0.0f64; num_layers];
	let mut gap_y = vec![metrics.layer_gap_y; num_layers];
	let mut cursor_y = metrics.padding;
	for l in 0..num_layers {
		layer_y[l] = cursor_y;
		let dynamic_gap = (24.0 + (gap_edge_counts[l] as f64) * 7.0)
			.max(metrics.layer_gap_y)
			.min(metrics.layer_gap_y * 2.5);
		gap_y[l] = dynamic_gap;
		cursor_y += layer_height[l] + dynamic_gap;
	}

	// Initial centered horizontal layout per layer.
	let mut pos_x = vec![0.0f64; n];
	for layer in &layers {
		let total_w: f64 = layer.iter().map(|&u| nodes[u].width).sum::<f64>()
			+ metrics.node_gap_x * (layer.len().saturating_sub(1) as f64);
		let mut x = -total_w * 0.5;
		for &u in layer {
			pos_x[u] = x;
			x += nodes[u].width + metrics.node_gap_x;
		}
	}

	// Iterative parent/child centering with strict overlap resolution.
	for _iter in 0..4 {
		// Downward pass: align children beneath parents.
		for layer in layers.iter().skip(1) {
			let mut desired = Vec::with_capacity(layer.len());
			for &u in layer {
				if dag_in[u].is_empty() {
					desired.push(pos_x[u]);
				} else {
					let avg_cx = dag_in[u]
						.iter()
						.map(|&(p, _)| pos_x[p] + nodes[p].width * 0.5)
						.sum::<f64>()
						/ (dag_in[u].len() as f64);
					desired.push(avg_cx - nodes[u].width * 0.5);
				}
			}
			resolve_layer_x(layer, &desired, nodes, metrics.node_gap_x, &mut pos_x);
		}

		// Upward pass: center parents above children.
		for layer in layers[..num_layers.saturating_sub(1)].iter().rev() {
			let mut desired = Vec::with_capacity(layer.len());
			for &u in layer {
				if dag_out[u].is_empty() {
					desired.push(pos_x[u]);
				} else {
					let avg_cx = dag_out[u]
						.iter()
						.map(|&(c, _)| pos_x[c] + nodes[c].width * 0.5)
						.sum::<f64>()
						/ (dag_out[u].len() as f64);
					desired.push(avg_cx - nodes[u].width * 0.5);
				}
			}
			resolve_layer_x(layer, &desired, nodes, metrics.node_gap_x, &mut pos_x);
		}
	}

	// Shift nodes into positive X coordinates starting at `metrics.padding`.
	let min_x = pos_x.iter().copied().fold(f64::INFINITY, f64::min);
	let shift_x = metrics.padding - min_x;
	for x in &mut pos_x {
		*x += shift_x;
	}

	let mut layout_nodes: Vec<LayoutNode> = (0..n)
		.map(|i| LayoutNode {
			id:     nodes[i].id,
			x:      pos_x[i],
			y:      layer_y[rank[i]],
			width:  nodes[i].width,
			height: nodes[i].height,
			layer:  rank[i] as u32,
		})
		.collect();

	// -----------------------------------------------------------------------
	// Step 6: Orthogonal Manhattan edge routing.
	// -----------------------------------------------------------------------
	let mut out_edges: Vec<Vec<usize>> = vec![Vec::new(); n];
	let mut in_edges: Vec<Vec<usize>> = vec![Vec::new(); n];
	for (ei, e) in edges.iter().enumerate() {
		out_edges[e.from].push(ei);
		in_edges[e.to].push(ei);
	}

	// Order exit ports along bottom edge (True left, False right, then target
	// center X).
	for list in &mut out_edges {
		list.sort_by(|&a, &b| {
			let ea = &edges[a];
			let eb = &edges[b];
			edge_order_key(ea.kind)
				.cmp(&edge_order_key(eb.kind))
				.then_with(|| {
					let xa = layout_nodes[ea.to].x + layout_nodes[ea.to].width * 0.5;
					let xb = layout_nodes[eb.to].x + layout_nodes[eb.to].width * 0.5;
					xa.total_cmp(&xb)
				})
		});
	}
	// Order entry ports along top edge by source center X.
	for list in &mut in_edges {
		list.sort_by(|&a, &b| {
			let ea = &edges[a];
			let eb = &edges[b];
			let xa = layout_nodes[ea.from].x + layout_nodes[ea.from].width * 0.5;
			let xb = layout_nodes[eb.from].x + layout_nodes[eb.from].width * 0.5;
			xa.total_cmp(&xb)
		});
	}

	let mut exit_port = vec![(0.0f64, 0.0f64); edges.len()];
	let mut entry_port = vec![(0.0f64, 0.0f64); edges.len()];
	for (u, list) in out_edges.iter().enumerate() {
		let node = layout_nodes[u];
		let k = list.len();
		for (idx, &ei) in list.iter().enumerate() {
			let frac = ((idx + 1) as f64) / ((k + 1) as f64);
			exit_port[ei] = (node.x + node.width * frac, node.y + node.height);
		}
	}
	for (v, list) in in_edges.iter().enumerate() {
		let node = layout_nodes[v];
		let k = list.len();
		for (idx, &ei) in list.iter().enumerate() {
			let frac = ((idx + 1) as f64) / ((k + 1) as f64);
			entry_port[ei] = (node.x + node.width * frac, node.y);
		}
	}

	// Track per-gap horizontal channels so parallel tracks separate cleanly.
	let mut gap_tracks_used = vec![0usize; num_layers];
	let mut back_gutter_count = 0usize;
	let mut long_corridor_count = 0usize;
	let graph_right = layout_nodes
		.iter()
		.map(|nd| nd.x + nd.width)
		.fold(metrics.padding, f64::max);

	let mut layout_edges = Vec::with_capacity(edges.len());
	for (ei, e) in edges.iter().enumerate() {
		let (sx, sy) = exit_port[ei];
		let (tx, ty) = entry_port[ei];
		let src = layout_nodes[e.from];
		let from_layer = rank[e.from];
		let to_layer = rank[e.to];

		let points = if e.from == e.to {
			// Self-loop: route cleanly around right side of the block.
			let gutter = src.x + src.width + 20.0 + (back_gutter_count as f64) * 12.0;
			back_gutter_count += 1;
			let drop_y = sy + 16.0;
			let rise_y = ty - 16.0;
			vec![(sx, sy), (sx, drop_y), (gutter, drop_y), (gutter, rise_y), (tx, rise_y), (tx, ty)]
		} else if e.is_back || to_layer <= from_layer {
			// Cycle back-edge: route around right side gutter outside intervening
			// layers.
			let span_lo = from_layer.min(to_layer);
			let span_hi = from_layer.max(to_layer);
			let span_right = (span_lo..=span_hi)
				.flat_map(|l| layers[l].iter())
				.map(|&u| layout_nodes[u].x + layout_nodes[u].width)
				.fold(src.x + src.width, f64::max);
			let gutter_x = span_right + 22.0 + (back_gutter_count as f64) * 14.0;
			let drop_y = sy + 14.0 + ((back_gutter_count % 4) as f64) * 5.0;
			let rise_y = ty - 14.0 - ((back_gutter_count % 4) as f64) * 5.0;
			back_gutter_count += 1;
			vec![
				(sx, sy),
				(sx, drop_y),
				(gutter_x, drop_y),
				(gutter_x, rise_y),
				(tx, rise_y),
				(tx, ty),
			]
		} else if to_layer == from_layer + 1 {
			// Adjacent-layer forward edge.
			if (sx - tx).abs() < 1.0 {
				vec![(sx, sy), (tx, ty)]
			} else {
				let track_idx = gap_tracks_used[from_layer];
				gap_tracks_used[from_layer] += 1;
				let track_y = channel_track_y(
					layer_y[from_layer] + layer_height[from_layer],
					layer_y[to_layer],
					track_idx,
					gap_edge_counts[from_layer],
				);
				vec![(sx, sy), (sx, track_y), (tx, track_y), (tx, ty)]
			}
		} else {
			// Multi-layer forward edge: pick a collision-free vertical corridor.
			let leave_idx = gap_tracks_used[from_layer];
			gap_tracks_used[from_layer] += 1;
			let leave_y = channel_track_y(
				layer_y[from_layer] + layer_height[from_layer],
				layer_y[from_layer + 1],
				leave_idx,
				gap_edge_counts[from_layer],
			);

			let enter_gap = to_layer - 1;
			let enter_idx = gap_tracks_used[enter_gap];
			gap_tracks_used[enter_gap] += 1;
			let enter_y = channel_track_y(
				layer_y[enter_gap] + layer_height[enter_gap],
				layer_y[to_layer],
				enter_idx,
				gap_edge_counts[enter_gap],
			);

			let corridor_x = find_vertical_corridor(
				sx,
				tx,
				from_layer + 1,
				to_layer,
				&layers,
				&layout_nodes,
				graph_right,
				&mut long_corridor_count,
			);
			vec![
				(sx, sy),
				(sx, leave_y),
				(corridor_x, leave_y),
				(corridor_x, enter_y),
				(tx, enter_y),
				(tx, ty),
			]
		};

		layout_edges.push(LayoutEdge {
			from:    e.from as u32,
			to:      e.to as u32,
			kind:    e.kind,
			is_back: e.is_back,
			points:  simplify_polyline(points),
			label:   e.label.clone(),
		});
	}

	// Restore original node IDs on edges (not dense indices).
	for edge in &mut layout_edges {
		edge.from = nodes[edge.from as usize].id;
		edge.to = nodes[edge.to as usize].id;
	}

	// Shift entire graph if any routed edge extended above/left of
	// `metrics.padding`.
	let mut min_gx = f64::INFINITY;
	let mut min_gy = f64::INFINITY;
	for nd in &layout_nodes {
		min_gx = min_gx.min(nd.x);
		min_gy = min_gy.min(nd.y);
	}
	for ed in &layout_edges {
		for &(px, py) in &ed.points {
			min_gx = min_gx.min(px);
			min_gy = min_gy.min(py);
		}
	}
	let dx = (metrics.padding - min_gx).max(0.0);
	let dy = (metrics.padding - min_gy).max(0.0);
	if dx > 0.0 || dy > 0.0 {
		for nd in &mut layout_nodes {
			nd.x += dx;
			nd.y += dy;
		}
		for ed in &mut layout_edges {
			for pt in &mut ed.points {
				pt.0 += dx;
				pt.1 += dy;
			}
		}
	}

	// Compute tight bounding dimensions.
	let mut max_gx = 0.0f64;
	let mut max_gy = 0.0f64;
	for nd in &layout_nodes {
		max_gx = max_gx.max(nd.x + nd.width);
		max_gy = max_gy.max(nd.y + nd.height);
	}
	for ed in &layout_edges {
		for &(px, py) in &ed.points {
			max_gx = max_gx.max(px);
			max_gy = max_gy.max(py);
		}
	}

	CfgLayout {
		width:  max_gx + metrics.padding,
		height: max_gy + metrics.padding,
		nodes:  layout_nodes,
		edges:  layout_edges,
	}
}

/// Deterministic ordering key placing True branches left and False branches
/// right.
const fn edge_order_key(kind: CfgEdgeKind) -> u8 {
	match kind {
		CfgEdgeKind::True => 0,
		CfgEdgeKind::Unconditional => 1,
		CfgEdgeKind::Switch => 2,
		CfgEdgeKind::Indirect => 3,
		CfgEdgeKind::False => 4,
	}
}

fn update_layer_positions(layers: &[Vec<usize>], order: &mut [usize]) {
	for layer in layers {
		for (pos, &u) in layer.iter().enumerate() {
			order[u] = pos;
		}
	}
}

fn barycenter_down(parents: &[(usize, CfgEdgeKind)], order: &[usize], fallback: usize) -> f64 {
	if parents.is_empty() {
		return fallback as f64;
	}
	let sum: f64 = parents.iter().map(|&(p, _)| order[p] as f64).sum();
	let avg = sum / (parents.len() as f64);
	// Break ties deterministically so True branch stays left and False branch
	// stays right.
	let has_true = parents.iter().any(|&(_, k)| k == CfgEdgeKind::True);
	let has_false = parents.iter().any(|&(_, k)| k == CfgEdgeKind::False);
	let bias = match (has_true, has_false) {
		(true, false) => -0.05,
		(false, true) => 0.05,
		_ => 0.0,
	};
	avg + bias
}

fn barycenter_up(children: &[(usize, CfgEdgeKind)], order: &[usize], fallback: usize) -> f64 {
	if children.is_empty() {
		return fallback as f64;
	}
	let sum: f64 = children.iter().map(|&(c, _)| order[c] as f64).sum();
	sum / (children.len() as f64)
}

/// Apply desired X coordinates to one layer while preserving node order and
/// guaranteeing `x[i+1] >= x[i] + width[i] + node_gap_x`, without drifting the
/// layer's centroid.
fn resolve_layer_x(
	layer: &[usize],
	desired: &[f64],
	nodes: &[MeasuredNode],
	gap_x: f64,
	pos_x: &mut [f64],
) {
	if layer.is_empty() {
		return;
	}
	let k = layer.len();
	let mut xs = desired.to_vec();

	// Forward pass: push overlapping right neighbors right.
	for i in 1..k {
		let min_x = xs[i - 1] + nodes[layer[i - 1]].width + gap_x;
		if xs[i] < min_x {
			xs[i] = min_x;
		}
	}

	// Re-center so the average shift relative to desired positions is zero
	// (prevents rightward drift).
	let avg_drift = xs
		.iter()
		.zip(desired.iter())
		.map(|(a, b)| a - b)
		.sum::<f64>()
		/ (k as f64);
	for x in &mut xs {
		*x -= avg_drift;
	}

	// Final guard pass ensuring no floating-point rounding breaks `gap_x`.
	for i in 1..k {
		let min_x = xs[i - 1] + nodes[layer[i - 1]].width + gap_x;
		if xs[i] < min_x {
			xs[i] = min_x;
		}
	}

	for (&u, x) in layer.iter().zip(xs) {
		pos_x[u] = x;
	}
}

/// Compute a horizontal channel Y coordinate strictly between `top_y` and
/// `bottom_y`.
fn channel_track_y(top_y: f64, bottom_y: f64, track_idx: usize, total_tracks: usize) -> f64 {
	let usable = (bottom_y - top_y - 16.0).max(4.0);
	let slots = total_tracks.max(track_idx + 1).max(1);
	let frac = ((track_idx + 1) as f64) / ((slots + 1) as f64);
	top_y + 8.0 + usable * frac
}

/// Pick a vertical X corridor between `first_mid_layer..to_layer` that clears
/// all intervening nodes.
fn find_vertical_corridor(
	sx: f64,
	tx: f64,
	first_mid_layer: usize,
	to_layer: usize,
	layers: &[Vec<usize>],
	layout_nodes: &[LayoutNode],
	graph_right: f64,
	fallback_count: &mut usize,
) -> f64 {
	let margin = 10.0;
	let is_clear = |x: f64| -> bool {
		for layer in &layers[first_mid_layer..to_layer] {
			for &u in layer {
				let nd = layout_nodes[u];
				if x >= nd.x - margin && x <= nd.x + nd.width + margin {
					return false;
				}
			}
		}
		true
	};

	let mid = f64::midpoint(sx, tx);
	for candidate in [mid, sx, tx] {
		if is_clear(candidate) {
			return candidate;
		}
	}

	// Try midpoints of horizontal gaps between adjacent nodes in intervening
	// layers.
	let mut candidates = Vec::new();
	for layer in &layers[first_mid_layer..to_layer] {
		for pair in layer.windows(2) {
			let left = layout_nodes[pair[0]];
			let right = layout_nodes[pair[1]];
			let gap_mid = f64::midpoint(left.x + left.width, right.x);
			candidates.push(gap_mid);
		}
	}
	candidates.sort_by(|a, b| (a - mid).abs().total_cmp(&(b - mid).abs()));
	for c in candidates {
		if is_clear(c) {
			return c;
		}
	}

	// Fallback: dedicated right-side corridor.
	let x = graph_right + 18.0 + (*fallback_count as f64) * 12.0;
	*fallback_count += 1;
	x
}

/// Remove consecutive duplicate and collinear redundant points from a Manhattan
/// polyline.
fn simplify_polyline(pts: Vec<(f64, f64)>) -> Vec<(f64, f64)> {
	let mut out: Vec<(f64, f64)> = Vec::with_capacity(pts.len());
	for p in pts {
		if let Some(&last) = out.last()
			&& (last.0 - p.0).abs() < 0.01
			&& (last.1 - p.1).abs() < 0.01
		{
			continue;
		}
		if out.len() >= 2 {
			let a = out[out.len() - 2];
			let b = out[out.len() - 1];
			let same_x = (a.0 - b.0).abs() < 0.01 && (b.0 - p.0).abs() < 0.01;
			let same_y = (a.1 - b.1).abs() < 0.01 && (b.1 - p.1).abs() < 0.01;
			if same_x || same_y {
				*out.last_mut().unwrap() = p;
				continue;
			}
		}
		out.push(p);
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::types::{CfgBlock, DisasmLine, ProximityNode, Token, TokenKind};

	fn make_block(id: u32, lines: usize) -> CfgBlock {
		CfgBlock {
			id,
			start_ea: 0x1000 + u64::from(id) * 0x20,
			end_ea: 0x1000 + u64::from(id) * 0x20 + (lines as u64) * 4,
			label: Some(format!("loc_{id}")),
			lines: (0..lines)
				.map(|i| DisasmLine {
					ea: 0x1000 + u64::from(id) * 0x20 + (i as u64) * 4,
					tokens: vec![Token {
						text: format!("mov rax, rbx ; line {i}"),
						kind: TokenKind::Mnemonic,
						..Token::default()
					}],
					..DisasmLine::default()
				})
				.collect(),
		}
	}

	fn assert_valid_layout(layout: &CfgLayout, expected_nodes: usize, expected_edges: usize) {
		assert_eq!(layout.nodes.len(), expected_nodes);
		assert_eq!(layout.edges.len(), expected_edges);

		// Verify zero pairwise node overlaps and bounds inside canvas.
		for (i, &a) in layout.nodes.iter().enumerate() {
			assert!(a.x >= 0.0 && a.y >= 0.0);
			assert!(a.x + a.width <= layout.width + 0.01);
			assert!(a.y + a.height <= layout.height + 0.01);
			for &b in &layout.nodes[i + 1..] {
				let sep_x = a.x + a.width <= b.x || b.x + b.width <= a.x;
				let sep_y = a.y + a.height <= b.y || b.y + b.height <= a.y;
				assert!(sep_x || sep_y, "nodes {} and {} overlap: {a:?} vs {b:?}", a.id, b.id);
			}
		}

		// Verify every edge starts on source bottom and ends on target top, with
		// orthogonal segments.
		let by_id: HashMap<u32, LayoutNode> = layout.nodes.iter().map(|&n| (n.id, n)).collect();
		for edge in &layout.edges {
			assert!(edge.points.len() >= 2, "edge {}->{} too short", edge.from, edge.to);
			let src = by_id[&edge.from];
			let dst = by_id[&edge.to];
			let first = edge.points[0];
			let last = *edge.points.last().unwrap();
			assert!(first.0 >= src.x && first.0 <= src.x + src.width);
			assert!((first.1 - (src.y + src.height)).abs() < 0.5);
			assert!(last.0 >= dst.x && last.0 <= dst.x + dst.width);
			assert!((last.1 - dst.y).abs() < 0.5);
			for seg in edge.points.windows(2) {
				let horiz = (seg[0].1 - seg[1].1).abs() < 0.5;
				let vert = (seg[0].0 - seg[1].0).abs() < 0.5;
				assert!(horiz || vert, "non-orthogonal segment: {seg:?}");
			}
		}
	}

	#[test]
	fn empty_graph_returns_empty_layout() {
		let layout = layout_cfg(&CfgGraph::default(), &LayoutMetrics::default());
		assert!(layout.nodes.is_empty());
		assert!(layout.edges.is_empty());
		assert_eq!(layout.width, 0.0);
		assert_eq!(layout.height, 0.0);
	}

	#[test]
	fn diamond_if_else_puts_true_left_of_false_with_zero_overlap() {
		let graph = CfgGraph {
			func_ea:   0x1000,
			func_name: String::from("diamond"),
			entry_id:  0,
			blocks:    vec![make_block(0, 3), make_block(1, 2), make_block(2, 4), make_block(3, 2)],
			edges:     vec![
				CfgEdge { from: 0, to: 1, kind: CfgEdgeKind::True, label: None },
				CfgEdge { from: 0, to: 2, kind: CfgEdgeKind::False, label: None },
				CfgEdge { from: 1, to: 3, kind: CfgEdgeKind::Unconditional, label: None },
				CfgEdge { from: 2, to: 3, kind: CfgEdgeKind::Unconditional, label: None },
			],
		};
		let layout = layout_cfg(&graph, &LayoutMetrics::default());
		assert_valid_layout(&layout, 4, 4);
		assert_eq!(layout.nodes[0].layer, 0);
		assert_eq!(layout.nodes[1].layer, 1);
		assert_eq!(layout.nodes[2].layer, 1);
		assert_eq!(layout.nodes[3].layer, 2);
		assert!(layout.nodes[1].x < layout.nodes[2].x, "True branch should sit left of False");
	}

	#[test]
	fn while_loop_marks_back_edge_and_routes_cleanly() {
		let graph = CfgGraph {
			func_ea:   0x2000,
			func_name: String::from("loop_fn"),
			entry_id:  0,
			blocks:    vec![make_block(0, 2), make_block(1, 2), make_block(2, 3), make_block(3, 1)],
			edges:     vec![
				CfgEdge { from: 0, to: 1, kind: CfgEdgeKind::Unconditional, label: None },
				CfgEdge { from: 1, to: 2, kind: CfgEdgeKind::True, label: None },
				CfgEdge { from: 1, to: 3, kind: CfgEdgeKind::False, label: None },
				CfgEdge { from: 2, to: 1, kind: CfgEdgeKind::Unconditional, label: None },
			],
		};
		let layout = layout_cfg(&graph, &LayoutMetrics::default());
		assert_valid_layout(&layout, 4, 4);
		let back = layout
			.edges
			.iter()
			.find(|e| e.from == 2 && e.to == 1)
			.unwrap();
		assert!(back.is_back);
		assert!(layout.nodes[1].y < layout.nodes[2].y);
	}

	#[test]
	fn multi_case_switch_and_proximity_graph_have_no_overlaps() {
		let mut blocks = vec![make_block(0, 3)];
		let mut edges = Vec::new();
		for c in 1..=6u32 {
			blocks.push(make_block(c, 2));
			edges.push(CfgEdge {
				from:  0,
				to:    c,
				kind:  CfgEdgeKind::Switch,
				label: Some(format!("case {c}")),
			});
			edges.push(CfgEdge { from: c, to: 7, kind: CfgEdgeKind::Unconditional, label: None });
		}
		blocks.push(make_block(7, 2));
		// Long fallthrough edge skipping directly from 0 to 7.
		edges.push(CfgEdge {
			from:  0,
			to:    7,
			kind:  CfgEdgeKind::False,
			label: Some(String::from("default")),
		});

		let graph = CfgGraph {
			func_ea: 0x3000,
			func_name: String::from("switch_fn"),
			entry_id: 0,
			blocks,
			edges,
		};
		let layout = layout_cfg(&graph, &LayoutMetrics::default());
		assert_valid_layout(&layout, 8, 13);

		let prox = ProximityGraph {
			center_ea: 0x1000,
			nodes:     vec![
				ProximityNode {
					id:        0,
					ea:        0x0900,
					name:      String::from("caller"),
					kind:      String::from("func"),
					is_center: false,
				},
				ProximityNode {
					id:        1,
					ea:        0x1000,
					name:      String::from("target"),
					kind:      String::from("func"),
					is_center: true,
				},
				ProximityNode {
					id:        2,
					ea:        0x2000,
					name:      String::from("puts"),
					kind:      String::from("import"),
					is_center: false,
				},
			],
			edges:     vec![
				CfgEdge { from: 0, to: 1, kind: CfgEdgeKind::Indirect, label: None },
				CfgEdge { from: 1, to: 2, kind: CfgEdgeKind::Indirect, label: None },
			],
		};
		let prox_layout = layout_proximity(&prox, &LayoutMetrics::default());
		assert_valid_layout(&prox_layout, 3, 2);
	}
}
