//! PDF `/Info` dictionary and XMP XML metadata extraction.

use aiden_hash::HashMap;
use aiden_xml::{Document as XmlDocument, Node as XmlNode, ParsingOptions, XML_NS};

use crate::{
	object::{Dict, Object, decode_pdf_string},
	xref::XRef,
};

const DC_NS: &str = "http://purl.org/dc/elements/1.1/";
const XMP_NS: &str = "http://ns.adobe.com/xap/1.0/";
const PDF_NS: &str = "http://ns.adobe.com/pdf/1.3/";
const RDF_NS: &str = "http://www.w3.org/1999/02/22-rdf-syntax-ns#";

/// Document metadata merged from the PDF `/Info` dictionary and `/Metadata` XMP
/// XML stream.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct PdfMetadata {
	/// Document title (`/Title` or `dc:title`).
	pub title:         Option<String>,
	/// Document author (`/Author` or `dc:creator`).
	pub author:        Option<String>,
	/// Document subject or description (`/Subject` or `dc:description`).
	pub subject:       Option<String>,
	/// Document keywords (`/Keywords`, `pdf:Keywords`, or `dc:subject`).
	pub keywords:      Option<String>,
	/// Creating application (`/Creator` or `xmp:CreatorTool`).
	pub creator:       Option<String>,
	/// PDF producer (`/Producer` or `pdf:Producer`).
	pub producer:      Option<String>,
	/// Creation timestamp string (`/CreationDate` or `xmp:CreateDate`).
	pub creation_date: Option<String>,
	/// Modification timestamp string (`/ModDate` or `xmp:ModifyDate`).
	pub mod_date:      Option<String>,
	/// PDF header version string (for example `"1.7"`).
	pub pdf_version:   String,
	/// Raw XMP XML packet text from the catalog `/Metadata` stream, if present.
	pub xmp_raw:       Option<String>,
	/// Additional custom metadata entries from `/Info` and XMP.
	pub custom:        HashMap<String, String>,
}

impl PdfMetadata {
	/// Parses metadata from the trailer `/Info` dictionary and catalog
	/// `/Metadata` XMP stream.
	pub(crate) fn extract(catalog: Option<&Dict>, xref: &XRef) -> Self {
		let mut meta = Self { pdf_version: xref.version().to_owned(), ..Self::default() };

		if let Some(info_obj) = xref.trailer().get("Info")
			&& let Ok(Some(info_dict)) = xref.resolve_dict(info_obj)
		{
			meta.merge_info_dict(&info_dict, xref);
		}

		if let Some(cat) = catalog
			&& let Some(meta_obj) = cat.get("Metadata")
		{
			let obj_ref = meta_obj.as_ref();
			if let Ok(resolved) = xref.resolve(meta_obj)
				&& let Some(stream) = resolved.as_stream()
				&& let Ok(bytes) = xref.resolve_stream_bytes(stream, obj_ref)
			{
				let xml = decode_xmp_bytes(&bytes);
				if !xml.trim().is_empty() {
					meta.merge_xmp(&xml);
					meta.xmp_raw = Some(xml);
				}
			}
		}

		meta
	}

	/// Merges fields from a PDF `/Info` dictionary.
	fn merge_info_dict(&mut self, dict: &Dict, xref: &XRef) {
		for (key, value) in dict.iter() {
			let Ok(resolved) = xref.resolve(value) else {
				continue;
			};
			let Some(text) = object_to_meta_string(&resolved) else {
				continue;
			};
			if text.is_empty() {
				continue;
			}
			match key {
				"Title" => self.title = Some(text),
				"Author" => self.author = Some(text),
				"Subject" => self.subject = Some(text),
				"Keywords" => self.keywords = Some(text),
				"Creator" => self.creator = Some(text),
				"Producer" => self.producer = Some(text),
				"CreationDate" => self.creation_date = Some(text),
				"ModDate" => self.mod_date = Some(text),
				other => {
					self.custom.insert(other.to_owned(), text);
				},
			}
		}
	}

	/// Parses an XMP XML packet using `aiden-xml` and merges recognized RDF
	/// properties.
	pub fn merge_xmp(&mut self, xml: &str) {
		let trimmed = xml.trim_matches(|c: char| c.is_whitespace() || c == '\0');
		let options = ParsingOptions {
			allow_dtd: false,
			allow_unbound_prefixes: true,
			..ParsingOptions::default()
		};
		let doc = match XmlDocument::parse_with_options(trimmed, options) {
			Ok(doc) => doc,
			Err(_) => match extract_xmp_xml_slice(trimmed)
				.and_then(|slice| XmlDocument::parse_with_options(slice, options).ok())
			{
				Some(doc) => doc,
				None => return,
			},
		};

		for node in doc.descendants() {
			if !node.is_element() {
				continue;
			}
			let tag = node.tag_name();
			let is_description = tag.name() == "Description"
				&& (tag.namespace() == Some(RDF_NS) || tag.namespace().is_none());
			if !is_description {
				continue;
			}

			// RDF shorthand attributes on <rdf:Description>.
			for attr in node.attributes() {
				let ns = attr.namespace();
				let local = attr.name();
				let val = attr.value().trim();
				if val.is_empty() || ns == Some(RDF_NS) {
					continue;
				}
				self.apply_xmp_property(ns, local, val.to_owned());
			}

			// Child property elements of <rdf:Description>.
			for child in node.children().filter(XmlNode::is_element) {
				let ctag = child.tag_name();
				let ns = ctag.namespace();
				let local = ctag.name();
				if ns == Some(RDF_NS) {
					continue;
				}
				if let Some(val) = extract_rdf_property_value(child) {
					self.apply_xmp_property(ns, local, val);
				}
			}
		}
	}

	fn apply_xmp_property(&mut self, ns: Option<&str>, local: &str, value: String) {
		let value = value.trim().to_owned();
		if value.is_empty() {
			return;
		}
		match (ns, local) {
			(Some(DC_NS), "title") => self.title = Some(value),
			(Some(DC_NS), "creator") => self.author = Some(value),
			(Some(DC_NS), "description") => self.subject = Some(value),
			(Some(DC_NS), "subject") => {
				if self.keywords.is_none() {
					self.keywords = Some(value);
				}
			},
			(Some(XMP_NS), "CreatorTool") => self.creator = Some(value),
			(Some(XMP_NS), "CreateDate") => self.creation_date = Some(value),
			(Some(XMP_NS), "ModifyDate") => self.mod_date = Some(value),
			(Some(PDF_NS), "Producer") => self.producer = Some(value),
			(Some(PDF_NS), "Keywords") => self.keywords = Some(value),
			_ => {
				let key = match ns {
					Some(DC_NS) => format!("dc:{local}"),
					Some(XMP_NS) => format!("xmp:{local}"),
					Some(PDF_NS) => format!("pdf:{local}"),
					Some(uri) => format!("{uri}#{local}"),
					None => local.to_owned(),
				};
				self.custom.insert(key, value);
			},
		}
	}
}

fn object_to_meta_string(obj: &Object) -> Option<String> {
	match obj {
		Object::String(bytes) => Some(decode_pdf_string(bytes)),
		Object::Name(name) => Some(name.to_string()),
		_ => None,
	}
}

fn decode_xmp_bytes(bytes: &[u8]) -> String {
	if bytes.len() >= 2 && bytes[0] == 0xfe && bytes[1] == 0xff {
		let units: Vec<u16> = bytes[2..]
			.as_chunks::<2>()
			.0
			.iter()
			.map(|c| u16::from_be_bytes([c[0], c[1]]))
			.collect();
		return String::from_utf16_lossy(&units);
	}
	if bytes.len() >= 2 && bytes[0] == 0xff && bytes[1] == 0xfe {
		let units: Vec<u16> = bytes[2..]
			.as_chunks::<2>()
			.0
			.iter()
			.map(|c| u16::from_le_bytes([c[0], c[1]]))
			.collect();
		return String::from_utf16_lossy(&units);
	}
	let slice = if bytes.starts_with(&[0xef, 0xbb, 0xbf]) {
		&bytes[3..]
	} else {
		bytes
	};
	String::from_utf8_lossy(slice).into_owned()
}

fn extract_xmp_xml_slice(input: &str) -> Option<&str> {
	for (open, close) in [("<x:xmpmeta", "</x:xmpmeta>"), ("<rdf:RDF", "</rdf:RDF>")] {
		if let Some(start) = input.find(open)
			&& let Some(end_rel) = input[start..].rfind(close)
		{
			return Some(&input[start..start + end_rel + close.len()]);
		}
	}
	None
}

fn extract_rdf_property_value(prop: XmlNode<'_, '_>) -> Option<String> {
	// Look for <rdf:Alt>, <rdf:Seq>, or <rdf:Bag> container children.
	for child in prop.children().filter(XmlNode::is_element) {
		let name = child.tag_name().name();
		if matches!(name, "Alt" | "Seq" | "Bag") {
			let items: Vec<(Option<&str>, String)> = child
				.children()
				.filter(|n| n.is_element() && n.tag_name().name() == "li")
				.filter_map(|li| {
					let text = li.child_text();
					let trimmed = text.trim();
					if trimmed.is_empty() {
						None
					} else {
						let lang = li.attribute((XML_NS, "lang"));
						Some((lang, trimmed.to_owned()))
					}
				})
				.collect();
			if items.is_empty() {
				return None;
			}
			if name == "Alt" {
				if let Some((_, val)) = items.iter().find(|(lang, _)| *lang == Some("x-default")) {
					return Some(val.clone());
				}
				return Some(items[0].1.clone());
			}
			let joined = items
				.into_iter()
				.map(|(_, val)| val)
				.collect::<Vec<_>>()
				.join(", ");
			return Some(joined);
		}
	}

	let text = prop.child_text();
	let trimmed = text.trim();
	if trimmed.is_empty() {
		None
	} else {
		Some(trimmed.to_owned())
	}
}
