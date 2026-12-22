//! The workflow model read from a YAML tree, matrix expansion and the job
//! graph's columns.

use super::{Action, Input, Job, Matrix, Step, Trigger, Workflow, expr};
use crate::{NodeId, Tree, Value};

/// A scalar's value as text (`None` for null and containers); aliases keep
/// their `*`.
pub(super) fn text(tree: &Tree, id: NodeId) -> Option<String> {
	match &tree.node(id).value {
		Value::Str(s) | Value::Date(s) | Value::Number(s) => Some(s.clone()),
		Value::Int(i) => Some(i.to_string()),
		Value::Float(f) => Some(f.to_string()),
		Value::Bool(b) => Some(b.to_string()),
		Value::Other { tag, text } if tag == "alias" => Some(format!("*{text}")),
		Value::Other { text, .. } => Some(text.clone()),
		Value::Null | Value::Bytes(_) | Value::Map | Value::List => None,
	}
}

/// A member's value as text.
fn field(tree: &Tree, id: NodeId, key: &str) -> Option<String> {
	tree.child(id, key).and_then(|c| text(tree, c))
}

/// The nodes a "string or list of strings" value holds.
pub(super) fn items(tree: &Tree, id: NodeId) -> Vec<NodeId> {
	match tree.node(id).value {
		Value::List => tree.node(id).children.clone(),
		Value::Null | Value::Map => Vec::new(),
		_ => vec![id],
	}
}

/// The texts of a "string or list of strings" value.
fn strings(tree: &Tree, id: NodeId) -> Vec<String> {
	items(tree, id)
		.into_iter()
		.filter_map(|c| text(tree, c))
		.collect()
}

/// Reads `tree`'s workflow.
pub(super) fn workflow(tree: &Tree) -> Workflow {
	let root = NodeId::ROOT;
	if tree.root().value != Value::Map {
		return Workflow::default();
	}
	let mut wf = Workflow { name: field(tree, root, "name"), ..Workflow::default() };
	if let Some(on) = tree.child(root, "on") {
		wf.triggers = triggers(tree, on);
	}
	if let Some(jobs) = tree.child(root, "jobs")
		&& tree.node(jobs).value == Value::Map
	{
		wf.jobs = tree
			.node(jobs)
			.children
			.iter()
			.map(|&j| job(tree, j))
			.collect();
	}
	if let Some(p) = tree.child(root, "permissions") {
		wf.permissions = permissions(tree, p);
	}
	let (mut secrets, mut vars) = (Vec::new(), Vec::new());
	for id in tree.ids() {
		let Value::Str(s) = &tree.node(id).value else {
			continue;
		};
		let whole = tree.node(id).name() == Some("if") && !s.contains("${{");
		let found: Vec<&str> = if whole {
			vec![s.as_str()]
		} else {
			expr::spans(s)
				.filter_map(|r| r.ok())
				.map(|r| &s[r])
				.collect()
		};
		for e in found {
			let Ok(e) = expr::parse(e) else { continue };
			e.walk(&mut |e| {
				if let Some((root, name, _)) = e.member() {
					match root {
						"secrets" => secrets.push(name.to_owned()),
						"vars" => vars.push(name.to_owned()),
						_ => {},
					}
				}
			});
		}
	}
	for list in [&mut secrets, &mut vars] {
		list.sort_unstable();
		list.dedup();
	}
	wf.secrets = secrets;
	wf.vars = vars;
	wf
}

fn triggers(tree: &Tree, on: NodeId) -> Vec<Trigger> {
	let bare = |event: String, node| Trigger {
		event,
		branches: Vec::new(),
		tags: Vec::new(),
		paths: Vec::new(),
		cron: None,
		inputs: Vec::new(),
		node,
	};
	if tree.node(on).value != Value::Map {
		return items(tree, on)
			.into_iter()
			.filter_map(|c| Some(bare(text(tree, c)?, c)))
			.collect();
	}
	let mut out = Vec::new();
	for &member in &tree.node(on).children {
		let event = tree.node(member).name().unwrap_or_default().to_owned();
		if event == "schedule" {
			for item in items(tree, member) {
				let mut t = bare(event.clone(), item);
				t.cron = field(tree, item, "cron");
				out.push(t);
			}
			continue;
		}
		let mut t = bare(event, member);
		if tree.node(member).value == Value::Map {
			let filter = |key: &str| {
				let mut list = tree
					.child(member, key)
					.map_or_else(Vec::new, |c| strings(tree, c));
				let ignore = tree
					.child(member, &format!("{key}-ignore"))
					.map(|c| strings(tree, c));
				list.extend(
					ignore
						.unwrap_or_default()
						.into_iter()
						.map(|s| format!("!{s}")),
				);
				list
			};
			t.branches = filter("branches");
			t.tags = filter("tags");
			t.paths = filter("paths");
			if let Some(inputs) = tree.child(member, "inputs") {
				t.inputs = tree
					.node(inputs)
					.children
					.iter()
					.map(|&i| input(tree, i))
					.collect();
			}
		}
		out.push(t);
	}
	out
}

fn input(tree: &Tree, id: NodeId) -> Input {
	Input {
		name:        tree.node(id).name().unwrap_or_default().to_owned(),
		description: field(tree, id, "description"),
		required:    field(tree, id, "required").is_some_and(|r| r == "true"),
		default:     field(tree, id, "default"),
		kind:        field(tree, id, "type").unwrap_or_else(|| "string".into()),
		options:     tree
			.child(id, "options")
			.map_or_else(Vec::new, |c| strings(tree, c)),
	}
}

fn permissions(tree: &Tree, id: NodeId) -> Vec<(String, String)> {
	match tree.node(id).value {
		Value::Map => tree
			.node(id)
			.children
			.iter()
			.filter_map(|&c| Some((tree.node(c).name()?.to_owned(), text(tree, c)?)))
			.collect(),
		_ => text(tree, id).map_or_else(Vec::new, |level| vec![(String::new(), level)]),
	}
}

fn job(tree: &Tree, id: NodeId) -> Job {
	let runs_on = tree.child(id, "runs-on").map_or_else(Vec::new, |r| {
		if tree.node(r).value == Value::Map {
			let mut labels: Vec<String> = field(tree, r, "group").into_iter().collect();
			labels.extend(
				tree
					.child(r, "labels")
					.map_or_else(Vec::new, |l| strings(tree, l)),
			);
			labels
		} else {
			strings(tree, r)
		}
	});
	let environment = tree.child(id, "environment").and_then(|e| {
		if tree.node(e).value == Value::Map {
			field(tree, e, "name")
		} else {
			text(tree, e)
		}
	});
	let steps = tree.child(id, "steps").map_or_else(Vec::new, |s| {
		let items = if tree.node(s).value == Value::List {
			tree.node(s).children.as_slice()
		} else {
			&[]
		};
		items.iter().map(|&i| step(tree, i)).collect()
	});
	Job {
		id: tree.node(id).name().unwrap_or_default().to_owned(),
		name: field(tree, id, "name"),
		needs: tree
			.child(id, "needs")
			.map_or_else(Vec::new, |n| strings(tree, n)),
		runs_on,
		matrix: tree
			.child(id, "strategy")
			.and_then(|s| tree.child(s, "matrix"))
			.map(|m| matrix(tree, m)),
		condition: field(tree, id, "if"),
		environment,
		uses: uses(tree, id),
		steps,
		node: id,
	}
}

fn step(tree: &Tree, id: NodeId) -> Step {
	Step {
		name:      field(tree, id, "name"),
		id:        field(tree, id, "id"),
		uses:      uses(tree, id),
		run:       field(tree, id, "run"),
		shell:     field(tree, id, "shell"),
		condition: field(tree, id, "if"),
		node:      id,
	}
}

fn uses(tree: &Tree, id: NodeId) -> Option<Action> {
	let node = tree.child(id, "uses")?;
	Some(action(&text(tree, node)?, node))
}

/// `text` as a `uses:` reference.
pub(super) fn action(text: &str, node: NodeId) -> Action {
	let mut a = Action {
		text: text.to_owned(),
		repo: String::new(),
		path: None,
		at: String::new(),
		local: false,
		docker: false,
		node,
	};
	if text.starts_with("docker://") {
		a.docker = true;
	} else if text.starts_with("./") || text.starts_with("../") {
		a.local = true;
		a.path = Some(text.to_owned());
	} else {
		let (name, at) = text.rsplit_once('@').unwrap_or((text, ""));
		at.clone_into(&mut a.at);
		let mut parts = name.splitn(3, '/');
		let owner = parts.next().unwrap_or_default();
		let repo = parts.next().unwrap_or_default();
		a.repo = format!("{owner}/{repo}");
		a.path = parts.next().map(str::to_owned);
	}
	a
}

/// A value of a matrix axis or entry, comparable across them.
fn key_of(tree: &Tree, id: NodeId) -> String {
	tree.to_json(id).to_string()
}

/// Whether `id` is an expression standing for a whole value.
fn is_expr(tree: &Tree, id: NodeId) -> bool {
	matches!(&tree.node(id).value, Value::Str(s) if s.contains("${{"))
}

fn matrix(tree: &Tree, id: NodeId) -> Matrix {
	let mut m = Matrix { axes: Vec::new(), keys: Vec::new(), legs: 0, dynamic: false };
	if tree.node(id).value != Value::Map {
		m.dynamic = true;
		return m;
	}
	let mut axes: Vec<(String, Vec<String>)> = Vec::new();
	let mut include = Vec::new();
	let mut exclude = Vec::new();
	for &member in &tree.node(id).children {
		let name = tree.node(member).name().unwrap_or_default();
		let entries = |list: &mut Vec<Vec<(String, String)>>, dynamic: &mut bool| {
			if is_expr(tree, member) {
				*dynamic = true;
			}
			for item in items(tree, member) {
				let node = tree.node(item);
				if node.value == Value::Map {
					list.push(
						node
							.children
							.iter()
							.map(|&c| {
								(tree.node(c).name().unwrap_or_default().to_owned(), key_of(tree, c))
							})
							.collect(),
					);
				}
			}
		};
		match name {
			"include" => entries(&mut include, &mut m.dynamic),
			"exclude" => entries(&mut exclude, &mut m.dynamic),
			_ => {
				if is_expr(tree, member) {
					m.dynamic = true;
				}
				let values = items(tree, member);
				m.axes.push((
					name.to_owned(),
					values
						.iter()
						.map(|&v| text(tree, v).unwrap_or_else(|| tree.to_json(v).to_string()))
						.collect(),
				));
				axes.push((name.to_owned(), values.iter().map(|&v| key_of(tree, v)).collect()));
			},
		}
	}
	m.keys = axes.iter().map(|(k, _)| k.clone()).collect();
	for entry in &include {
		for (k, _) in entry {
			if !m.keys.contains(k) {
				m.keys.push(k.clone());
			}
		}
	}
	m.legs = legs(&axes, &include, &exclude);
	m
}

/// How many legs `axes` expand to after `exclude` and `include`, as
/// GitHub expands them: an `include` entry joins every leg whose axis
/// values it agrees with, or adds a leg when it agrees with none.
fn legs(
	axes: &[(String, Vec<String>)],
	include: &[Vec<(String, String)>],
	exclude: &[Vec<(String, String)>],
) -> usize {
	let axis = |k: &str| axes.iter().position(|(a, _)| a == k);
	let mut combos: Vec<Vec<usize>> = if axes.is_empty() || axes.iter().any(|(_, v)| v.is_empty()) {
		Vec::new()
	} else {
		vec![Vec::new()]
	};
	for (_, values) in axes {
		combos = combos
			.into_iter()
			.flat_map(|c| {
				(0..values.len()).map(move |i| {
					let mut c = c.clone();
					c.push(i);
					c
				})
			})
			.collect();
		if combos.len() > 100_000 {
			break;
		}
	}
	let agrees = |combo: &[usize], entry: &[(String, String)], all: bool| {
		entry.iter().all(|(k, v)| match axis(k) {
			Some(a) => combo.get(a).is_some_and(|&i| axes[a].1[i] == *v),
			None => !all,
		})
	};
	combos.retain(|c| !exclude.iter().any(|e| agrees(c, e, true)));
	let added = include
		.iter()
		.filter(|e| !combos.iter().any(|c| agrees(c, e, false)))
		.count();
	combos.len() + added
}

/// See [`Workflow::columns`].
pub(super) fn columns(wf: &Workflow) -> Vec<Vec<usize>> {
	let index = |id: &str| wf.jobs.iter().position(|j| j.id == id);
	let mut depth: Vec<Option<usize>> = vec![None; wf.jobs.len()];
	fn visit(
		wf: &Workflow,
		i: usize,
		depth: &mut [Option<usize>],
		on_stack: &mut Vec<usize>,
		index: &dyn Fn(&str) -> Option<usize>,
	) -> usize {
		if let Some(d) = depth[i] {
			return d;
		}
		on_stack.push(i);
		let mut d = 0;
		for need in &wf.jobs[i].needs {
			let Some(n) = index(need) else { continue };
			if on_stack.contains(&n) {
				continue;
			}
			d = d.max(visit(wf, n, depth, on_stack, index) + 1);
		}
		on_stack.pop();
		depth[i] = Some(d);
		d
	}
	let mut cols: Vec<Vec<usize>> = Vec::new();
	for i in 0..wf.jobs.len() {
		visit(wf, i, &mut depth, &mut Vec::new(), &index);
	}
	for (i, d) in depth.iter().enumerate() {
		let d = d.unwrap_or_default();
		if cols.len() <= d {
			cols.resize_with(d + 1, Vec::new);
		}
		cols[d].push(i);
	}
	cols.retain(|c| !c.is_empty());
	cols
}
