//! `MaterialX` documents (`.mtlx`) as USD layers, the way USD's `usdMtlx`
//! file format plugin presents them: `/MaterialX/Materials/<material>`
//! Material prims (what stages reference, `@look.mtlx@</MaterialX/Materials>`)
//! whose `outputs:mtlx:surface` connects to the surface shader node. Each
//! material holds copies of the nodes and node graphs it uses, so it reads
//! the same through a reference to the Materials scope: nodes become
//! `Shader` prims with `info:id` set to their node definition
//! (`ND_standard_surface_surfaceshader`, `ND_image_color3`), node graphs
//! `NodeGraph` prims with their outputs, and inputs become `inputs:*`
//! attributes holding values (file names behind their `fileprefix`) or
//! connections (`nodename`, `nodegraph`/`output`, `interfacename`).

use aiden_xml::{Document, Node, ParsingOptions, RootTag};

use super::layer::{Layer, ListOp, Names, Value, set_field};
use crate::Error;

/// Most elements a document may hold (hostile input).
const MAX_ELEMENTS: u32 = 1 << 20;

/// Deepest element nesting read.
const MAX_NESTING: usize = 64;

/// Whether `bytes` begin with a `MaterialX` document; reads only the start
/// (through the root tag), so a partial buffer is recognized too.
pub fn sniff(bytes: &[u8]) -> bool {
	RootTag::sniff(bytes).is_some_and(|root| root.tag_name().name() == "materialx")
}

/// Parses a `MaterialX` document into a layer.
pub fn parse(src: &[u8], names: &mut Names) -> Result<Layer, Error> {
	let text = std::str::from_utf8(src)
		.map_err(|_| Error::Malformed(aiden_i18n::tr!("error.mtlx_not_utf_8").into_owned()))?;
	let limit = || Error::Malformed(aiden_i18n::tr!("error.mtlx_too_many_elements").into_owned());
	let options = ParsingOptions { nodes_limit: MAX_ELEMENTS + 1, ..ParsingOptions::default() };
	let xml = Document::parse_with_options(text, options).map_err(|error| match error {
		aiden_xml::Error::NodesLimitExceeded(_) => limit(),
		_ => Error::Malformed(aiden_i18n::tr!("error.mtlx", error = error.to_string())),
	})?;
	let root = xml.root_element();
	if !root.has_tag_name("materialx") {
		return Err(Error::Malformed(aiden_i18n::tr!("error.mtlx_no_materialx_root").into_owned()));
	}
	let mut ends = [0; MAX_NESTING];
	let mut depth = 0;
	for element in root.descendants().filter(Node::is_element) {
		let range = element.range();
		while depth != 0 && ends[depth - 1] <= range.start {
			depth -= 1;
		}
		if depth == MAX_NESTING {
			return Err(limit());
		}
		ends[depth] = range.end;
		depth += 1;
	}
	let mut doc = Doc {
		root,
		names,
		layer: Layer::default(),
		prefix: root.attribute("fileprefix").unwrap_or(""),
	};
	let top = doc.layer.child(0, doc.names.intern("MaterialX"));
	define(&mut doc.layer, top, "Scope");
	let materials = doc.layer.child(top, doc.names.intern("Materials"));
	define(&mut doc.layer, materials, "Scope");
	set_field(&mut doc.layer.specs[0].fields, "defaultPrim", Value::Token("MaterialX".into()));
	for element in root.children().filter(Node::is_element) {
		if element.has_tag_name("surfacematerial") || element.attribute("type") == Some("material") {
			doc.material(element, materials);
		}
	}
	Ok(doc.layer)
}

/// Marks spec `id` a complete `def` of `type_name`.
fn define(layer: &mut Layer, id: u32, type_name: &str) {
	let spec = &mut layer.specs[id as usize];
	set_field(&mut spec.fields, "specifier", Value::Token("def".into()));
	set_field(&mut spec.fields, "typeName", Value::Token(type_name.into()));
	spec.complete = true;
}

/// The document being translated.
struct Doc<'a, 'input, 'n> {
	/// The document element.
	root:   Node<'a, 'input>,
	/// The stage's names.
	names:  &'n mut Names,
	/// The layer built.
	layer:  Layer,
	/// The document's `fileprefix`.
	prefix: &'a str,
}

/// Where a node's connections point: the prim holding its siblings, and
/// the material holding top-level node graphs.
#[derive(Clone)]
struct Scope<'a, 'input> {
	/// Spec of the prim holding the sibling nodes.
	spec:     u32,
	/// Its path.
	path:     String,
	/// Spec of the material.
	material: u32,
	/// The material's path.
	root:     String,
	/// The node graph's elements (None: the document's top level).
	graph:    Option<Node<'a, 'input>>,
	/// The file prefix in effect.
	prefix:   String,
}

impl<'a, 'input> Doc<'a, 'input, '_> {
	/// The top-level element named `name`.
	fn top(&self, name: &str) -> Option<Node<'a, 'input>> {
		Self::named_child(self.root, name)
	}

	/// The child of `parent` (an element) named `name`.
	fn named_child(parent: Node<'a, 'input>, name: &str) -> Option<Node<'a, 'input>> {
		parent
			.children()
			.find(|child| child.attribute("name") == Some(name))
	}

	/// The material element as a Material prim under `parent`.
	fn material(&mut self, element: Node<'a, 'input>, parent: u32) {
		let Some(name) = element.attribute("name") else {
			return;
		};
		let id = self.layer.child(parent, self.names.intern(name));
		define(&mut self.layer, id, "Material");
		let root = format!("/MaterialX/Materials/{name}");
		let scope = Scope {
			spec:     id,
			path:     root.clone(),
			material: id,
			root:     root.clone(),
			graph:    None,
			prefix:   Self::prefix_of(element, self.prefix),
		};
		for input in element.children() {
			if !input.has_tag_name("input") {
				continue;
			}
			let output = match input.attribute("name") {
				Some("surfaceshader") => "outputs:mtlx:surface",
				Some("displacementshader") => "outputs:mtlx:displacement",
				Some("volumeshader") => "outputs:mtlx:volume",
				_ => continue,
			};
			let Some(node) = input.attribute("nodename") else {
				continue;
			};
			if !self.ensure_node(&scope, node) {
				continue;
			}
			let target =
				format!("{root}/{node}.outputs:{}", input.attribute("output").unwrap_or("surface"));
			self.connect(id, output, "token", target);
		}
	}

	/// The `fileprefix` in effect inside element `e` given the outer one.
	fn prefix_of(element: Node<'_, '_>, outer: &str) -> String {
		element.attribute("fileprefix").unwrap_or(outer).to_owned()
	}

	/// Copies sibling node `name` of `scope` into the scope's prim (once);
	/// false when there is no such node.
	fn ensure_node(&mut self, scope: &Scope<'a, 'input>, name: &str) -> bool {
		let key = self.names.intern(name);
		if self.layer.children.contains_key(&(scope.spec, key)) {
			return true;
		}
		let found = match scope.graph {
			Some(graph) => Self::named_child(graph, name),
			None => self.top(name),
		};
		let Some(e) = found else {
			return false;
		};
		if e.has_tag_name("nodegraph") {
			return false;
		}
		self.node(e, scope, key);
		true
	}

	/// Copies the top-level node graph `name` into the scope's material
	/// (once); false when there is no such graph.
	fn ensure_graph(&mut self, scope: &Scope<'a, 'input>, name: &str) -> bool {
		let key = self.names.intern(name);
		if self.layer.children.contains_key(&(scope.material, key)) {
			return true;
		}
		let Some(g) = self.top(name).filter(|g| g.has_tag_name("nodegraph")) else {
			return false;
		};
		let id = self.layer.child(scope.material, key);
		define(&mut self.layer, id, "NodeGraph");
		let path = format!("{}/{name}", scope.root);
		let inner = Scope {
			spec:     id,
			path:     path.clone(),
			material: scope.material,
			root:     scope.root.clone(),
			graph:    Some(g),
			prefix:   Self::prefix_of(g, self.prefix),
		};
		for child in g.children().filter(Node::is_element) {
			match child.tag_name().name() {
				"input" => self.input(id, child, &inner),
				"output" => {
					let (Some(out), Some(node)) = (child.attribute("name"), child.attribute("nodename"))
					else {
						continue;
					};
					if !self.ensure_node(&inner, node) {
						continue;
					}
					let target =
						format!("{path}/{node}.outputs:{}", child.attribute("output").unwrap_or("out"));
					let ty = child.attribute("type").unwrap_or("float");
					self.connect(id, &format!("outputs:{out}"), ty, target);
				},
				_ => {},
			}
		}
		true
	}

	/// Node element `e` as a Shader prim named `key` in `scope`.
	fn node(&mut self, element: Node<'a, 'input>, scope: &Scope<'a, 'input>, key: u32) {
		let id = self.layer.child(scope.spec, key);
		define(&mut self.layer, id, "Shader");
		let nodedef = element.attribute("nodedef").map_or_else(
			|| {
				format!(
					"ND_{}_{}",
					element.tag_name().name(),
					element.attribute("type").unwrap_or("float")
				)
			},
			str::to_owned,
		);
		let spec = self.layer.specs[id as usize].property_mut("info:id");
		set_field(&mut spec.fields, "typeName", Value::Token("token".into()));
		set_field(&mut spec.fields, "default", Value::Token(nodedef.into()));
		let inner = Scope { prefix: Self::prefix_of(element, &scope.prefix), ..scope.clone() };
		for child in element.children() {
			if child.has_tag_name("input") {
				self.input(id, child, &inner);
			}
		}
	}

	/// An `<input>` of the prim `id` (a node or node graph in `scope`).
	fn input(&mut self, id: u32, input: Node<'a, 'input>, scope: &Scope<'a, 'input>) {
		let Some(name) = input.attribute("name") else {
			return;
		};
		let ty = input.attribute("type").unwrap_or("float");
		let attr = format!("inputs:{name}");
		let output = input.attribute("output");
		if let Some(node) = input.attribute("nodename") {
			if self.ensure_node(scope, node) {
				let target = format!("{}/{node}.outputs:{}", scope.path, output.unwrap_or("out"));
				self.connect(id, &attr, ty, target);
			}
			return;
		}
		if let Some(graph) = input.attribute("nodegraph") {
			if self.ensure_graph(scope, graph) {
				let target = format!("{}/{graph}.outputs:{}", scope.root, output.unwrap_or("out"));
				self.connect(id, &attr, ty, target);
			}
			return;
		}
		if let Some(interface) = input.attribute("interfacename")
			&& scope.graph.is_some()
		{
			self.connect(id, &attr, ty, format!("{}.inputs:{interface}", scope.path));
			return;
		}
		let Some(text) = input.attribute("value") else {
			return;
		};
		let prefix = input.attribute("fileprefix").unwrap_or(&scope.prefix);
		let value = value(ty, text, prefix);
		let prop = self.layer.specs[id as usize].property_mut(&attr);
		set_field(&mut prop.fields, "typeName", Value::Token(usd_type(ty).into()));
		set_field(&mut prop.fields, "default", value);
	}

	/// Connects attribute `attr` of prim `id` to `target`.
	fn connect(&mut self, id: u32, attr: &str, ty: &str, target: String) {
		let prop = self.layer.specs[id as usize].property_mut(attr);
		set_field(&mut prop.fields, "typeName", Value::Token(usd_type(ty).into()));
		let op = ListOp { explicit: Some(vec![target.into()]), ..ListOp::default() };
		set_field(&mut prop.fields, "connectionPaths", Value::PathOp(op));
	}
}

/// The USD type name of a `MaterialX` type.
fn usd_type(ty: &str) -> &'static str {
	match ty {
		"integer" => "int",
		"boolean" => "bool",
		"color3" => "color3f",
		"color4" => "color4f",
		"vector2" => "float2",
		"vector3" => "float3",
		"vector4" => "float4",
		"filename" => "asset",
		"string" => "string",
		"float" => "float",
		_ => "token",
	}
}

/// The value of a `MaterialX` input of type `ty` written `text`.
fn value(ty: &str, text: &str, prefix: &str) -> Value {
	let numbers = || {
		text
			.split(',')
			.filter_map(|n| n.trim().parse::<f64>().ok())
			.collect::<Vec<_>>()
	};
	match ty {
		"float" => text
			.trim()
			.parse::<f64>()
			.map_or(Value::Blocked, Value::Real),
		"integer" => text
			.trim()
			.parse::<i64>()
			.map_or(Value::Blocked, Value::Int),
		"boolean" => Value::Bool(text.trim() == "true"),
		"color3" | "color4" | "vector2" | "vector3" | "vector4" | "matrix33" | "matrix44" => {
			Value::Tuple(numbers())
		},
		"filename" => Value::Asset(format!("{prefix}{}", text.trim()).into()),
		_ => Value::Token(text.into()),
	}
}
