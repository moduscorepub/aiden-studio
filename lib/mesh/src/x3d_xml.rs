//! X3D XML encoding (`.x3d`, and gzip-compressed `.x3dz` once inflated):
//! translates the XML scene graph via `aiden-xml` into X3D `ClassicVRML`
//! (`#X3D V3.3 utf8`) and evaluates it through [`crate::vrml::parse`].
//!
//! Translating to `ClassicVRML` reuses the entire VRML97 / X3D Classic
//! evaluator: `DEF`/`USE`, `Group`, `Transform`, `Shape`, `IndexedFaceSet`,
//! `IndexedLineSet`, `PointSet`, `ElevationGrid`, `Extrusion`, `Text`,
//! primitives (`Box`, `Sphere`, `Cone`, `Cylinder`), `Appearance`, `Material`,
//! `ImageTexture`, `PixelTexture`, `TextureTransform`, `Viewpoint`,
//! `Background`, `Fog`, `NavigationInfo`, `WorldInfo`, lights, `Switch`,
//! `LOD`, `Collision`, `Billboard`, `Anchor`, `Inline`, `PROTO` and `ROUTE`.
//! Common X3D 3.x/4.x shorthand geometry nodes (`IndexedTriangleSet`,
//! `IndexedTriangleStripSet`, `IndexedTriangleFanSet`, `IndexedQuadSet`,
//! `TriangleSet`, `TriangleStripSet`, `TriangleFanSet`, `QuadSet`, `LineSet`,
//! `ColorRGBA`, `CoordinateDouble`) are lowered into VRML97 equivalents during
//! translation.

use std::fmt::Write as _;

use aiden_xml::{Document, Node, ParsingOptions, RootTag};

use crate::{
	Error, Files, Input, Mesh,
	vrml::interface::{FieldType, standard},
};

/// Maximum XML element nesting depth translated into `ClassicVRML`.
const MAX_DEPTH: usize = 200;
/// Maximum XML nodes allowed when parsing an untrusted X3D XML document.
const MAX_XML_NODES: u32 = 500_000;
/// Maximum size in bytes of the emitted `ClassicVRML` text buffer (128 MiB).
const MAX_OUTPUT_BYTES: usize = 128 << 20;
/// Maximum number of indices emitted for a single synthetic geometry node.
const MAX_SYNTHETIC_INDICES: usize = 10_000_000;

/// Returns `true` when `head` begins with an XML document whose root element
/// is `<X3D>`.
pub fn is_x3d_xml(head: &[u8]) -> bool {
	RootTag::sniff(head).is_some_and(|root| root.tag_name().name() == "X3D")
}

/// Parses an X3D XML document into a [`Mesh`] via `ClassicVRML` translation.
pub fn parse(bytes: &[u8], input: Input, files: &Files) -> Result<Mesh, Error> {
	let text = match std::str::from_utf8(bytes) {
		Ok(text) => text,
		Err(err) if input == Input::Partial && err.error_len().is_none() => {
			return Ok(Mesh::default());
		},
		Err(_) => return Err(Error::Malformed("X3D XML is not valid UTF-8".to_owned())),
	};
	let options = ParsingOptions {
		allow_dtd:              false,
		allow_unbound_prefixes: true,
		nodes_limit:            MAX_XML_NODES,
	};
	let doc = match Document::parse_with_options(text, options) {
		Ok(doc) => doc,
		Err(_) if input == Input::Partial => return Ok(Mesh::default()),
		Err(aiden_xml::Error::UnexpectedEof(_) | aiden_xml::Error::UnclosedTag(_)) => {
			return Err(Error::Truncated);
		},
		Err(err) => return Err(Error::Malformed(err.to_string())),
	};

	let root = doc.root_element();
	let scene = match root.tag_name().name() {
		"X3D" => {
			let Some(scene) = root
				.children()
				.find(|n| n.is_element() && n.tag_name().name() == "Scene")
			else {
				return Ok(Mesh::default());
			};
			scene
		},
		"Scene" => root,
		other => {
			return Err(Error::Malformed(format!("expected <X3D> root element, found <{other}>")));
		},
	};

	let mut writer =
		Writer { out: String::with_capacity(bytes.len().min(1 << 20) + 64), overflow: false };
	writer.push_str("#X3D V3.3 utf8\n");
	for child in scene.children().filter(Node::is_element) {
		writer.emit_statement(child, 0);
		if writer.overflow {
			break;
		}
	}

	crate::vrml::parse(writer.out.as_bytes(), input, files)
}

/// Accumulates generated `ClassicVRML` text with an output size cap.
struct Writer {
	out:      String,
	overflow: bool,
}

impl Writer {
	fn push(&mut self, ch: char) {
		if self.overflow {
			return;
		}
		if self.out.len().saturating_add(ch.len_utf8()) > MAX_OUTPUT_BYTES {
			self.overflow = true;
			return;
		}
		self.out.push(ch);
	}

	fn push_str(&mut self, s: &str) {
		if self.overflow {
			return;
		}
		if self.out.len().saturating_add(s.len()) > MAX_OUTPUT_BYTES {
			self.overflow = true;
			return;
		}
		self.out.push_str(s);
	}

	/// Emits a top-level `<Scene>` statement (node, `ROUTE`, or prototype
	/// declaration).
	fn emit_statement(&mut self, node: Node<'_, '_>, depth: usize) {
		if self.overflow || depth >= MAX_DEPTH {
			return;
		}
		match node.tag_name().name() {
			"ROUTE" => self.emit_route(node),
			"ProtoDeclare" => self.emit_proto_declare(node, depth),
			"ExternProtoDeclare" => self.emit_extern_proto(node),
			tag if is_ignored_element(tag) => {},
			_ => {
				self.emit_node(node, depth);
				self.push('\n');
			},
		}
	}

	/// Emits a `ROUTE fromNode.fromField TO toNode.toField` statement.
	fn emit_route(&mut self, node: Node<'_, '_>) {
		let (Some(from_node), Some(from_field), Some(to_node), Some(to_field)) = (
			node.attribute("fromNode"),
			node.attribute("fromField"),
			node.attribute("toNode"),
			node.attribute("toField"),
		) else {
			return;
		};
		let from_node = sanitize_id(from_node);
		let from_field = sanitize_id(from_field);
		let to_node = sanitize_id(to_node);
		let to_field = sanitize_id(to_field);
		if from_node.is_empty() || from_field.is_empty() || to_node.is_empty() || to_field.is_empty()
		{
			return;
		}
		self.push_str("ROUTE ");
		self.push_str(&from_node);
		self.push('.');
		self.push_str(&from_field);
		self.push_str(" TO ");
		self.push_str(&to_node);
		self.push('.');
		self.push_str(&to_field);
		self.push('\n');
	}

	/// Emits a `PROTO Name [ ... ] { ... }` declaration.
	fn emit_proto_declare(&mut self, node: Node<'_, '_>, depth: usize) {
		let Some(name) = node
			.attribute("name")
			.map(sanitize_id)
			.filter(|s| !s.is_empty())
		else {
			return;
		};
		self.push_str("PROTO ");
		self.push_str(&name);
		self.push_str(" [\n");
		if let Some(iface) = node
			.children()
			.find(|n| n.is_element() && n.tag_name().name() == "ProtoInterface")
		{
			for field in iface
				.children()
				.filter(|n| n.is_element() && n.tag_name().name() == "field")
			{
				self.emit_proto_field(field, true, depth + 1);
			}
		}
		self.push_str("] {\n");
		if let Some(body) = node
			.children()
			.find(|n| n.is_element() && n.tag_name().name() == "ProtoBody")
		{
			for child in body.children().filter(Node::is_element) {
				self.emit_statement(child, depth + 1);
			}
		}
		self.push_str("}\n");
	}

	/// Emits an `EXTERNPROTO Name [ ... ] [ urls ]` declaration.
	fn emit_extern_proto(&mut self, node: Node<'_, '_>) {
		let Some(name) = node
			.attribute("name")
			.map(sanitize_id)
			.filter(|s| !s.is_empty())
		else {
			return;
		};
		self.push_str("EXTERNPROTO ");
		self.push_str(&name);
		self.push_str(" [\n");
		for field in node
			.children()
			.filter(|n| n.is_element() && n.tag_name().name() == "field")
		{
			self.emit_proto_field(field, false, 0);
		}
		self.push_str("] ");
		self.emit_mfstring(node.attribute("url").unwrap_or(""));
		self.push('\n');
	}

	/// Emits one `<field>` inside a `ProtoInterface` or `ExternProtoDeclare`.
	fn emit_proto_field(&mut self, field: Node<'_, '_>, with_default: bool, depth: usize) {
		let (Some(access), Some(ty_str), Some(name)) =
			(field.attribute("accessType"), field.attribute("type"), field.attribute("name"))
		else {
			return;
		};
		let Some(ty) = FieldType::parse(ty_str.as_bytes()) else {
			return;
		};
		let name = sanitize_id(name);
		if name.is_empty() {
			return;
		}
		let vrml_access = match access {
			"initializeOnly" | "field" => "field",
			"inputOutput" | "exposedField" => "exposedField",
			"inputOnly" | "eventIn" => "eventIn",
			"outputOnly" | "eventOut" => "eventOut",
			_ => return,
		};
		self.push_str(vrml_access);
		self.push(' ');
		self.push_str(ty_str);
		self.push(' ');
		self.push_str(&name);
		if with_default && matches!(vrml_access, "field" | "exposedField") {
			self.push(' ');
			match ty {
				FieldType::SfNode => {
					if let Some(child) = field.children().find(Node::is_element) {
						self.emit_node(child, depth + 1);
					} else {
						self.push_str("NULL");
					}
				},
				FieldType::MfNode => {
					self.push_str("[ ");
					for child in field.children().filter(Node::is_element) {
						self.emit_node(child, depth + 1);
						self.push(' ');
					}
					self.push(']');
				},
				_ => {
					let val = field.attribute("value").unwrap_or("");
					if val.trim().is_empty() {
						self.emit_default_value(ty);
					} else {
						self.emit_typed_value(ty, val);
					}
				},
			}
		}
		self.push('\n');
	}

	/// Emits a zero/empty `ClassicVRML` default for a valued `PROTO` field.
	fn emit_default_value(&mut self, ty: FieldType) {
		self.push_str(match ty {
			FieldType::SfBool => "FALSE",
			FieldType::SfFloat | FieldType::SfInt32 | FieldType::SfTime => "0",
			FieldType::SfVec2f => "0 0",
			FieldType::SfVec3f | FieldType::SfColor | FieldType::SfImage => "0 0 0",
			FieldType::SfRotation => "0 0 1 0",
			FieldType::SfString => "\"\"",
			FieldType::SfNode => "NULL",
			FieldType::MfColor
			| FieldType::MfFloat
			| FieldType::MfInt32
			| FieldType::MfNode
			| FieldType::MfRotation
			| FieldType::MfString
			| FieldType::MfTime
			| FieldType::MfVec2f
			| FieldType::MfVec3f => "[]",
		});
	}

	/// Emits a single X3D node (standard, shorthand geometry, or
	/// `ProtoInstance`).
	fn emit_node(&mut self, node: Node<'_, '_>, depth: usize) {
		if self.overflow || depth >= MAX_DEPTH {
			return;
		}
		if let Some(use_name) = node
			.attribute("USE")
			.map(sanitize_id)
			.filter(|s| !s.is_empty())
		{
			self.push_str("USE ");
			self.push_str(&use_name);
			return;
		}
		let tag = node.tag_name().name();
		if tag == "ProtoInstance" {
			self.emit_proto_instance(node, depth);
			return;
		}
		if let Some(def) = node
			.attribute("DEF")
			.map(sanitize_id)
			.filter(|s| !s.is_empty())
		{
			self.push_str("DEF ");
			self.push_str(&def);
			self.push(' ');
		}

		// Lower X3D 3.x/4.x geometry and color shorthand nodes into VRML97
		// equivalents.
		match tag {
			"IndexedTriangleSet"
			| "IndexedQuadSet"
			| "IndexedTriangleStripSet"
			| "IndexedTriangleFanSet"
			| "TriangleSet"
			| "QuadSet"
			| "TriangleStripSet"
			| "TriangleFanSet"
			| "LineSet" => {
				self.emit_lowered_geometry(node, tag, depth);
				return;
			},
			"ColorRGBA" => {
				self.emit_color_rgba(node);
				return;
			},
			_ => {},
		}

		let vrml_kind = match tag {
			"CoordinateDouble" => "Coordinate",
			other => other,
		};
		let decls = standard(vrml_kind.as_bytes());

		self.push_str(vrml_kind);
		self.push_str(" {\n");

		// Emit attributes mapped to VRML97 fields.
		if let Some(decls) = decls {
			for attr in node.attributes() {
				if attr.namespace().is_some() {
					continue;
				}
				let raw_name = attr.name();
				if matches!(raw_name, "DEF" | "USE" | "containerField" | "class" | "id" | "style") {
					continue;
				}
				let field_name = map_attr_name(vrml_kind, raw_name);
				let Some(decl) = decls.iter().find(|d| d.name == field_name.as_bytes()) else {
					continue;
				};
				if matches!(decl.ty, FieldType::SfNode | FieldType::MfNode) {
					continue;
				}
				self.push_str(field_name);
				self.push(' ');
				self.emit_typed_value(decl.ty, attr.value());
				self.push('\n');
			}
		}

		self.emit_children(node, vrml_kind, decls, depth);
		self.push('}');
	}

	/// Emits a `<ProtoInstance name="..."/>`.
	fn emit_proto_instance(&mut self, node: Node<'_, '_>, depth: usize) {
		let Some(name) = node
			.attribute("name")
			.map(sanitize_id)
			.filter(|s| !s.is_empty())
		else {
			return;
		};
		if let Some(def) = node
			.attribute("DEF")
			.map(sanitize_id)
			.filter(|s| !s.is_empty())
		{
			self.push_str("DEF ");
			self.push_str(&def);
			self.push(' ');
		}
		self.push_str(&name);
		self.push_str(" {\n");
		for child in node.children().filter(Node::is_element) {
			match child.tag_name().name() {
				"IS" => self.emit_is(child),
				"fieldValue" => {
					let Some(fname) = child
						.attribute("name")
						.map(sanitize_id)
						.filter(|s| !s.is_empty())
					else {
						continue;
					};
					let elem_children: Vec<Node<'_, '_>> =
						child.children().filter(Node::is_element).collect();
					self.push_str(&fname);
					self.push(' ');
					if !elem_children.is_empty() {
						if elem_children.len() == 1 {
							self.emit_node(elem_children[0], depth + 1);
						} else {
							self.push_str("[ ");
							for c in elem_children {
								self.emit_node(c, depth + 1);
								self.push(' ');
							}
							self.push(']');
						}
					} else if let Some(val) = child.attribute("value") {
						self.emit_untyped_value(val);
					} else {
						self.push_str("[]");
					}
					self.push('\n');
				},
				_ => {},
			}
		}
		self.push('}');
	}

	/// Lowers X3D triangle/quad/line set shorthand nodes into `IndexedFaceSet`
	/// or `IndexedLineSet`.
	fn emit_lowered_geometry(&mut self, node: Node<'_, '_>, tag: &str, depth: usize) {
		let vrml_kind = if tag == "LineSet" {
			"IndexedLineSet"
		} else {
			"IndexedFaceSet"
		};
		let decls = standard(vrml_kind.as_bytes());

		self.push_str(vrml_kind);
		self.push_str(" {\n");

		// Forward compatible attributes (ccw, colorPerVertex, normalPerVertex,
		// solid).
		if let Some(decls) = decls {
			for attr in node.attributes() {
				if attr.namespace().is_some() {
					continue;
				}
				let raw_name = attr.name();
				if matches!(
					raw_name,
					"DEF"
						| "USE"
						| "containerField"
						| "index"
						| "stripCount"
						| "fanCount"
						| "vertexCount"
				) {
					continue;
				}
				let Some(decl) = decls.iter().find(|d| d.name == raw_name.as_bytes()) else {
					continue;
				};
				if matches!(decl.ty, FieldType::SfNode | FieldType::MfNode) {
					continue;
				}
				self.push_str(raw_name);
				self.push(' ');
				self.emit_typed_value(decl.ty, attr.value());
				self.push('\n');
			}
		}

		// Build synthetic coordIndex.
		let indices = build_lowered_indices(node, tag);
		if !indices.is_empty() {
			self.push_str("coordIndex [ ");
			for idx in indices {
				let _ = write!(self.out, "{idx} ");
				if self.out.len() > MAX_OUTPUT_BYTES {
					self.overflow = true;
					break;
				}
			}
			self.push_str("]\n");
		}

		self.emit_children(node, vrml_kind, decls, depth);
		self.push('}');
	}

	/// Lowers `<ColorRGBA color="r g b a ..."/>` into `Color { color [ r g b ...
	/// ] }`.
	fn emit_color_rgba(&mut self, node: Node<'_, '_>) {
		self.push_str("Color {\n");
		if let Some(raw) = node.attribute("color") {
			self.push_str("color [ ");
			let mut tokens = split_numeric_tokens(raw);
			let mut count = 0usize;
			while let (Some(r), Some(g), Some(b), Some(_a)) =
				(tokens.next(), tokens.next(), tokens.next(), tokens.next())
			{
				if count >= MAX_SYNTHETIC_INDICES {
					break;
				}
				self.push_str(r);
				self.push(' ');
				self.push_str(g);
				self.push(' ');
				self.push_str(b);
				self.push(' ');
				count += 1;
				if self.overflow {
					break;
				}
			}
			self.push_str("]\n");
		}
		self.push('}');
	}

	/// Emits child elements grouped by their resolved `containerField`, plus
	/// `<IS>` and `<ROUTE>` children.
	fn emit_children(
		&mut self,
		node: Node<'_, '_>,
		parent_kind: &str,
		decls: Option<&'static [crate::vrml::interface::Decl]>,
		depth: usize,
	) {
		let mut grouped: Vec<(&str, Vec<Node<'_, '_>>)> = Vec::new();
		for child in node.children().filter(Node::is_element) {
			let ctag = child.tag_name().name();
			match ctag {
				"IS" => self.emit_is(child),
				"ROUTE" => self.emit_route(child),
				"ProtoDeclare" => self.emit_proto_declare(child, depth + 1),
				"ExternProtoDeclare" => self.emit_extern_proto(child),
				t if is_ignored_element(t) => {},
				_ => {
					let raw_field = child
						.attribute("containerField")
						.unwrap_or_else(|| default_container_field(ctag));
					let field = map_container_field(parent_kind, raw_field);
					if let Some((_, list)) = grouped.iter_mut().find(|(f, _)| *f == field) {
						list.push(child);
					} else {
						grouped.push((field, vec![child]));
					}
				},
			}
		}

		for (field, children) in grouped {
			let ty = decls.and_then(|d| {
				d.iter()
					.find(|decl| decl.name == field.as_bytes())
					.map(|decl| decl.ty)
			});
			match ty {
				Some(FieldType::SfNode) => {
					if let Some(&first) = children.first() {
						self.push_str(field);
						self.push(' ');
						self.emit_node(first, depth + 1);
						self.push('\n');
					}
				},
				Some(FieldType::MfNode) => {
					self.push_str(field);
					self.push_str(" [\n");
					for child in children {
						self.emit_node(child, depth + 1);
						self.push('\n');
					}
					self.push_str("]\n");
				},
				// Skip unknown child fields (such as `metadata`) on standard nodes.
				_ => {},
			}
		}
	}

	/// Emits `<connect nodeField="..." protoField="..."/>` inside `<IS>`.
	fn emit_is(&mut self, is_node: Node<'_, '_>) {
		for conn in is_node
			.children()
			.filter(|n| n.is_element() && n.tag_name().name() == "connect")
		{
			let (Some(nf), Some(pf)) = (conn.attribute("nodeField"), conn.attribute("protoField"))
			else {
				continue;
			};
			let nf = sanitize_id(nf);
			let pf = sanitize_id(pf);
			if !nf.is_empty() && !pf.is_empty() {
				self.push_str(&nf);
				self.push_str(" IS ");
				self.push_str(&pf);
				self.push('\n');
			}
		}
	}

	/// Emits an XML attribute value formatted according to its VRML97
	/// [`FieldType`].
	fn emit_typed_value(&mut self, ty: FieldType, raw: &str) {
		match ty {
			FieldType::SfBool => {
				let trimmed = raw.trim();
				if trimmed.eq_ignore_ascii_case("true") || trimmed == "1" {
					self.push_str("TRUE");
				} else {
					self.push_str("FALSE");
				}
			},
			FieldType::SfString => self.emit_quoted_string(raw),
			FieldType::MfString => self.emit_mfstring(raw),
			FieldType::SfFloat
			| FieldType::SfInt32
			| FieldType::SfTime
			| FieldType::SfVec2f
			| FieldType::SfVec3f
			| FieldType::SfColor
			| FieldType::SfRotation
			| FieldType::SfImage => self.emit_numbers(raw),
			FieldType::MfFloat
			| FieldType::MfInt32
			| FieldType::MfTime
			| FieldType::MfVec2f
			| FieldType::MfVec3f
			| FieldType::MfColor
			| FieldType::MfRotation => {
				self.push_str("[ ");
				self.emit_numbers(raw);
				self.push_str(" ]");
			},
			FieldType::SfNode => self.push_str("NULL"),
			FieldType::MfNode => self.push_str("[]"),
		}
	}

	/// Emits a `ProtoInstance` `<fieldValue>` whose declared type is not
	/// looked up here: booleans become `TRUE`/`FALSE`, quoted strings pass
	/// through, numeric lists become `[ ... ]` or bare numbers.
	fn emit_untyped_value(&mut self, raw: &str) {
		let trimmed = raw.trim();
		if trimmed.is_empty() {
			self.push_str("\"\"");
		} else if trimmed.eq_ignore_ascii_case("true") {
			self.push_str("TRUE");
		} else if trimmed.eq_ignore_ascii_case("false") {
			self.push_str("FALSE");
		} else if trimmed.starts_with('"') {
			self.emit_mfstring(trimmed);
		} else if split_numeric_tokens(trimmed).next().is_some_and(|t| {
			t.starts_with(|c: char| c.is_ascii_digit() || matches!(c, '+' | '-' | '.'))
		}) {
			let mut tokens = split_numeric_tokens(trimmed);
			let first = tokens.next();
			let has_many = tokens.nth(3).is_some();
			if has_many {
				self.push_str("[ ");
				self.emit_numbers(trimmed);
				self.push_str(" ]");
			} else if first.is_some() {
				self.emit_numbers(trimmed);
			}
		} else {
			self.emit_quoted_string(trimmed);
		}
	}

	/// Emits a `ClassicVRML` double-quoted string with `\` and `"` escaped.
	fn emit_quoted_string(&mut self, s: &str) {
		self.push('"');
		for ch in s.chars() {
			match ch {
				'\\' => self.push_str("\\\\"),
				'"' => self.push_str("\\\""),
				'\0' => {},
				_ => self.push(ch),
			}
		}
		self.push('"');
	}

	/// Emits an X3D XML `MFString` attribute (`'"a" "b"'`, or leniently a bare
	/// string `'a'`) as `[ "a" "b" ]`.
	fn emit_mfstring(&mut self, raw: &str) {
		let trimmed = raw.trim();
		if trimmed.is_empty() {
			self.push_str("[]");
			return;
		}
		if !trimmed.contains('"') {
			self.push_str("[ ");
			self.emit_quoted_string(trimmed);
			self.push_str(" ]");
			return;
		}
		self.push_str("[ ");
		let bytes = trimmed.as_bytes();
		let mut i = 0;
		while i < bytes.len() {
			while i < bytes.len() && bytes[i] != b'"' {
				i += 1;
			}
			if i >= bytes.len() {
				break;
			}
			i += 1; // opening quote
			let mut item = String::new();
			while i < bytes.len() {
				if bytes[i] == b'\\' && i + 1 < bytes.len() {
					i += 1;
					let ch = trimmed[i..].chars().next().unwrap_or_default();
					item.push(ch);
					i += ch.len_utf8();
				} else if bytes[i] == b'"' {
					i += 1;
					break;
				} else {
					let ch = trimmed[i..].chars().next().unwrap_or_default();
					item.push(ch);
					i += ch.len_utf8();
				}
			}
			self.emit_quoted_string(&item);
			self.push(' ');
		}
		self.push(']');
	}

	/// Emits sanitized numeric tokens separated by spaces so untrusted
	/// attribute text cannot inject `ClassicVRML` delimiters (`{`, `}`, `[`,
	/// `]`, `#`, `"`).
	fn emit_numbers(&mut self, raw: &str) {
		let mut first = true;
		for tok in split_numeric_tokens(raw) {
			if !first {
				self.push(' ');
			}
			first = false;
			self.push_str(tok);
			if self.overflow {
				break;
			}
		}
	}
}

/// Splits `raw` on whitespace and commas and yields only characters valid in
/// VRML97 decimal, floating-point or `0x` hex numbers.
fn split_numeric_tokens(raw: &str) -> impl Iterator<Item = &str> {
	raw.split(|c: char| c.is_ascii_whitespace() || c == ',')
		.filter(|tok| {
			!tok.is_empty()
				&& tok
					.bytes()
					.all(|b| b.is_ascii_hexdigit() || matches!(b, b'+' | b'-' | b'.' | b'x' | b'X'))
		})
}

/// Builds a `ClassicVRML` `coordIndex` array (`-1`-terminated faces or
/// polylines) for X3D 3.x/4.x triangle, quad, and line set shorthand nodes.
fn build_lowered_indices(node: Node<'_, '_>, tag: &str) -> Vec<i32> {
	let parse_ints = |attr: &str| -> Vec<i32> {
		node.attribute(attr).map_or_else(Vec::new, |s| {
			split_numeric_tokens(s)
				.take(MAX_SYNTHETIC_INDICES)
				.filter_map(|t| t.parse::<i32>().ok())
				.collect()
		})
	};
	let coord_count = || -> i32 {
		node
			.children()
			.find(|n| {
				n.is_element() && matches!(n.tag_name().name(), "Coordinate" | "CoordinateDouble")
			})
			.and_then(|c| c.attribute("point"))
			.map_or(0, |pts| {
				let floats = split_numeric_tokens(pts)
					.take(MAX_SYNTHETIC_INDICES.saturating_mul(3))
					.count();
				(floats / 3).min(i32::MAX as usize) as i32
			})
	};

	let mut out = Vec::new();
	match tag {
		"IndexedTriangleSet" => {
			let idx = parse_ints("index");
			for tri in idx.as_chunks::<3>().0 {
				if out.len() + 4 > MAX_SYNTHETIC_INDICES {
					break;
				}
				out.extend([tri[0], tri[1], tri[2], -1]);
			}
		},
		"IndexedQuadSet" => {
			let idx = parse_ints("index");
			for quad in idx.as_chunks::<4>().0 {
				if out.len() + 5 > MAX_SYNTHETIC_INDICES {
					break;
				}
				out.extend([quad[0], quad[1], quad[2], quad[3], -1]);
			}
		},
		"IndexedTriangleStripSet" => {
			let idx = parse_ints("index");
			for strip in idx.split(|&v| v < 0) {
				emit_strip_triangles(strip, &mut out);
			}
		},
		"IndexedTriangleFanSet" => {
			let idx = parse_ints("index");
			for fan in idx.split(|&v| v < 0) {
				emit_fan_triangles(fan, &mut out);
			}
		},
		"TriangleSet" => {
			let n = coord_count();
			let mut i = 0;
			while i + 2 < n && out.len() + 4 <= MAX_SYNTHETIC_INDICES {
				out.extend([i, i + 1, i + 2, -1]);
				i += 3;
			}
		},
		"QuadSet" => {
			let n = coord_count();
			let mut i = 0;
			while i + 3 < n && out.len() + 5 <= MAX_SYNTHETIC_INDICES {
				out.extend([i, i + 1, i + 2, i + 3, -1]);
				i += 4;
			}
		},
		"TriangleStripSet" => {
			let counts = parse_ints("stripCount");
			let mut cursor = 0i32;
			for c in counts {
				if c < 3 {
					cursor = cursor.saturating_add(c.max(0));
					continue;
				}
				let strip: Vec<i32> = (0..c.min(1_000_000)).map(|k| cursor + k).collect();
				emit_strip_triangles(&strip, &mut out);
				cursor = cursor.saturating_add(c);
			}
		},
		"TriangleFanSet" => {
			let counts = parse_ints("fanCount");
			let mut cursor = 0i32;
			for c in counts {
				if c < 3 {
					cursor = cursor.saturating_add(c.max(0));
					continue;
				}
				let fan: Vec<i32> = (0..c.min(1_000_000)).map(|k| cursor + k).collect();
				emit_fan_triangles(&fan, &mut out);
				cursor = cursor.saturating_add(c);
			}
		},
		"LineSet" => {
			let counts = parse_ints("vertexCount");
			let mut cursor = 0i32;
			for c in counts {
				if c < 2 {
					cursor = cursor.saturating_add(c.max(0));
					continue;
				}
				let len = c.min(1_000_000);
				if out.len() + len as usize + 1 > MAX_SYNTHETIC_INDICES {
					break;
				}
				for k in 0..len {
					out.push(cursor + k);
				}
				out.push(-1);
				cursor = cursor.saturating_add(c);
			}
		},
		_ => {},
	}
	out
}

/// Appends alternating-winding triangles from a triangle strip to `out`.
fn emit_strip_triangles(strip: &[i32], out: &mut Vec<i32>) {
	if strip.len() < 3 {
		return;
	}
	for i in 0..strip.len() - 2 {
		if out.len() + 4 > MAX_SYNTHETIC_INDICES {
			break;
		}
		if i % 2 == 0 {
			out.extend([strip[i], strip[i + 1], strip[i + 2], -1]);
		} else {
			out.extend([strip[i + 1], strip[i], strip[i + 2], -1]);
		}
	}
}

/// Appends fan triangles anchored at `fan[0]` to `out`.
fn emit_fan_triangles(fan: &[i32], out: &mut Vec<i32>) {
	if fan.len() < 3 {
		return;
	}
	for i in 1..fan.len() - 1 {
		if out.len() + 4 > MAX_SYNTHETIC_INDICES {
			break;
		}
		out.extend([fan[0], fan[i], fan[i + 1], -1]);
	}
}

/// Returns whether an X3D XML element is metadata or header boilerplate with
/// no VRML97 scene representation.
fn is_ignored_element(tag: &str) -> bool {
	matches!(
		tag,
		"head"
			| "meta"
			| "component"
			| "unit"
			| "MetadataString"
			| "MetadataSet"
			| "MetadataFloat"
			| "MetadataDouble"
			| "MetadataInteger"
			| "MetadataBoolean"
	)
}

/// Maps X3D 3.x/4.x attribute names to their VRML97 equivalents.
fn map_attr_name<'a>(vrml_kind: &str, attr: &'a str) -> &'a str {
	match (vrml_kind, attr) {
		("Collision", "enabled") => "collide",
		_ => attr,
	}
}

/// Maps X3D 3.x/4.x `containerField` names to their VRML97 parent field names.
fn map_container_field<'a>(parent_kind: &str, field: &'a str) -> &'a str {
	match (parent_kind, field) {
		("Switch", "children") => "choice",
		("LOD", "children") => "level",
		_ => field,
	}
}

/// Default `containerField` for an X3D XML child element per ISO/IEC 19776-1.
fn default_container_field(tag: &str) -> &'static str {
	match tag {
		"Appearance" => "appearance",
		"Material" | "TwoSidedMaterial" => "material",
		"ImageTexture" | "PixelTexture" | "MovieTexture" | "MultiTexture" => "texture",
		"TextureTransform" => "textureTransform",
		"Box"
		| "Sphere"
		| "Cone"
		| "Cylinder"
		| "IndexedFaceSet"
		| "IndexedLineSet"
		| "PointSet"
		| "ElevationGrid"
		| "Extrusion"
		| "Text"
		| "IndexedTriangleSet"
		| "IndexedTriangleStripSet"
		| "IndexedTriangleFanSet"
		| "IndexedQuadSet"
		| "TriangleSet"
		| "TriangleStripSet"
		| "TriangleFanSet"
		| "QuadSet"
		| "LineSet" => "geometry",
		"Coordinate" | "CoordinateDouble" => "coord",
		"Color" | "ColorRGBA" => "color",
		"Normal" => "normal",
		"TextureCoordinate" => "texCoord",
		"FontStyle" => "fontStyle",
		"AudioClip" => "source",
		_ => "children",
	}
}

/// Sanitizes an X3D `DEF`/`USE`/`ROUTE`/field identifier so it is always a
/// single valid `ClassicVRML` word.
fn sanitize_id(raw: &str) -> String {
	let trimmed = raw.trim();
	if trimmed.is_empty() {
		return String::new();
	}
	let mut out = String::with_capacity(trimmed.len() + 1);
	for (i, ch) in trimmed.chars().enumerate() {
		let bad = ch.is_ascii_whitespace()
			|| matches!(ch, ',' | '{' | '}' | '[' | ']' | '"' | '#' | '\'' | '\\' | '.')
			|| ch.is_control();
		if i == 0 && (ch.is_ascii_digit() || matches!(ch, '+' | '-')) {
			out.push('_');
		}
		out.push(if bad { '_' } else { ch });
	}
	out
}

#[cfg(test)]
mod tests {
	use super::*;
	use crate::{Format, Primitive, parse as parse_any};

	#[test]
	fn box_with_transform_and_material() {
		let xml = br#"<?xml version="1.0" encoding="UTF-8"?>
<X3D version="3.3" profile="Interchange">
  <head><meta name="title" content="Red Box"/></head>
  <Scene>
    <Transform translation="2 3 4">
      <Shape>
        <Appearance>
          <Material diffuseColor="1 0 0" shininess="0.5"/>
        </Appearance>
        <Box size="2 4 6"/>
      </Shape>
    </Transform>
  </Scene>
</X3D>"#;
		assert!(is_x3d_xml(xml));
		let mesh = parse_any(Format::X3dXml, xml, Input::Complete, &Files::default()).unwrap();
		assert_eq!(mesh.stats.triangles, 12);
		assert_eq!(mesh.materials.len(), 1);
		assert_eq!(mesh.materials[0].diffuse, Some([1.0, 0.0, 0.0]));
		let bounds = mesh.bounds().unwrap();
		assert!((bounds.center().x - 2.0).abs() < 1e-4);
		assert!((bounds.center().y - 3.0).abs() < 1e-4);
		assert!((bounds.center().z - 4.0).abs() < 1e-4);
	}

	#[test]
	fn indexed_face_set_lines_points_and_def_use() {
		let xml = br#"<X3D version="3.3">
  <Scene>
    <Group>
      <Shape DEF="Tri">
        <Appearance>
          <Material DEF="Blue" diffuseColor="0 0 1"/>
          <ImageTexture url='"albedo.png" "fallback.png"' repeatS="false"/>
        </Appearance>
        <IndexedFaceSet coordIndex="0 1 2 -1" solid="false">
          <Coordinate point="0 0 0, 1 0 0, 0 1 0"/>
        </IndexedFaceSet>
      </Shape>
      <Transform translation="2 0 0">
        <Shape USE="Tri"/>
      </Transform>
      <Shape>
        <IndexedLineSet coordIndex="0 1 -1">
          <Coordinate point="0 0 0 0 0 1"/>
        </IndexedLineSet>
      </Shape>
      <Shape>
        <PointSet>
          <Coordinate point="5 5 5"/>
          <Color color="1 1 0"/>
        </PointSet>
      </Shape>
    </Group>
  </Scene>
</X3D>"#;
		let mesh = parse_any(Format::X3dXml, xml, Input::Complete, &Files::default()).unwrap();
		assert_eq!(mesh.stats.triangles, 2, "original triangle + DEF/USE copy");
		assert_eq!(mesh.stats.lines, 1);
		assert_eq!(mesh.stats.points, 1);
		assert!(
			mesh
				.parts
				.iter()
				.any(|p| p.primitive == Primitive::Triangles)
		);
		assert!(mesh.parts.iter().any(|p| p.primitive == Primitive::Lines));
		assert!(mesh.parts.iter().any(|p| p.primitive == Primitive::Points));
		assert!(mesh.materials.iter().any(|m| m.diffuse_map.is_some()));
	}

	#[test]
	fn primitives_viewpoint_background_and_lights() {
		let xml = br#"<X3D version="3.3">
  <Scene>
    <Viewpoint description="Front" position="0 2 8"/>
    <Background skyColor="0.1 0.2 0.3"/>
    <DirectionalLight direction="0 -1 0" color="1 1 0.9" intensity="0.8"/>
    <PointLight location="1 2 3" intensity="0.5"/>
    <Shape><Sphere radius="1.5"/></Shape>
    <Shape><Cone bottomRadius="1" height="2"/></Shape>
    <Shape><Cylinder radius="0.5" height="3"/></Shape>
  </Scene>
</X3D>"#;
		let mesh = parse_any(Format::X3dXml, xml, Input::Complete, &Files::default()).unwrap();
		assert!(mesh.stats.triangles > 30);
		let vp = mesh.viewpoint.as_ref().expect("viewpoint parsed");
		assert_eq!(vp.description, "Front");
		assert!((vp.position.y - 2.0).abs() < 1e-4);
		assert!(mesh.environment.background.is_some());
		let lighting = mesh.environment.lighting.as_ref().expect("lighting parsed");
		assert_eq!(lighting.lights.len(), 2);
	}

	#[test]
	fn x3d_indexed_triangle_set_and_switch_lowering() {
		let xml = br#"<X3D version="3.3">
  <Scene>
    <Switch whichChoice="0">
      <Shape>
        <IndexedTriangleSet index="0 1 2 0 2 3" solid="false">
          <Coordinate point="0 0 0 1 0 0 1 1 0 0 1 0"/>
          <ColorRGBA color="1 0 0 1 0 1 0 1 0 0 1 1 1 1 0 1"/>
        </IndexedTriangleSet>
      </Shape>
      <Shape><Box/></Shape>
    </Switch>
  </Scene>
</X3D>"#;
		let mesh = parse_any(Format::X3dXml, xml, Input::Complete, &Files::default()).unwrap();
		assert_eq!(mesh.stats.triangles, 2);
		assert!(mesh.colors.is_some());
	}

	#[test]
	fn truncated_corrupt_and_empty_inputs() {
		assert!(matches!(
			parse_any(Format::X3dXml, b"", Input::Complete, &Files::default()),
			Err(Error::Truncated | Error::Malformed(_))
		));
		assert!(matches!(
			parse_any(Format::X3dXml, b"<X3D><Scene><Shape><Box", Input::Complete, &Files::default()),
			Err(Error::Truncated | Error::Malformed(_))
		));
		assert!(matches!(
			parse_any(Format::X3dXml, b"<NotX3D/>", Input::Complete, &Files::default()),
			Err(Error::Malformed(_))
		));
		assert!(matches!(
			parse_any(Format::X3dXml, b"<X3D><Scene/></X3D>", Input::Complete, &Files::default()),
			Err(Error::Empty)
		));
		// Partial streaming returns an empty Ok mesh until complete XML arrives.
		let partial =
			parse_any(Format::X3dXml, b"<X3D><Scene><Shape>", Input::Partial, &Files::default())
				.unwrap();
		assert!(partial.is_empty());
	}
}
