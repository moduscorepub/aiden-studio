//! Compiles a view to direct writes at fixed slots, not a runtime element tree.
use super::*;

pub(super) fn expand(
	tokens: &[TokenTree],
	krate: &TokenStream2,
	retain: bool,
) -> syn::Result<TokenStream2> {
	let (document, anchor, markup) = split_context(tokens)?
		.ok_or_else(|| syn::Error::new(Span::call_site(), "expected document, node => markup"))?;
	let mut parser = Parser::new(markup);
	let el = parser.element()?;
	if let Some(token) = parser.peek() {
		return Err(syn::Error::new(token.span(), "expected a single retained root"));
	}
	let ui = Ident::new("__doc", Span::mixed_site());
	let node = Ident::new("__node", Span::mixed_site());
	let mut root = TokenStream2::new();
	let mut update = TokenStream2::new();
	if let Some((path, props)) = component(krate, &el)? {
		root.extend(quote!(let mut __props=Some(||#props);));
		if retain {
			root.extend(quote!(let (#node,__mounted)=#ui.retained_view_root::<__Site>(__anchor,|doc,p|doc.mount_component::<#path>(p,__props.take().unwrap()()));));
		} else {
			root.extend(quote!(let #node=__anchor;let __mounted=false;));
		}
		update.extend(
			quote!(if !__mounted {#ui.patch_component::<#path>(#node,__props.take().unwrap()());}),
		);
	} else if retain {
		let tag = tag(krate, &el)?;
		root.extend(quote!(let (#node,_)=#ui.retained_view_root::<__Site>(__anchor,|doc,p|{let n=doc.create(#tag);doc.append(p,n);n});));
	} else {
		root.extend(quote!(let #node=__anchor;));
	}
	let mut patch = template(krate, &ui, &node, &el, None, update)?;
	let mut domains = Vec::new();
	collect_domains(&el.children, &mut domains)?;
	if !domains.is_empty() {
		validate_domains(&el.children, &mut std::collections::BTreeMap::new())?;
	}
	for domain in domains.into_iter().rev() {
		let plan = format_ident!("{}Plan", domain, span = Span::mixed_site());
		patch = quote!({#[allow(non_camel_case_types)] struct #plan; #ui.patch_key_scope::<#plan,_>(#node,|#ui,#domain| { #patch });});
	}
	Ok(
		quote!({struct __Site; let __anchor=#anchor; let #ui:&mut #krate::Document=&mut *(#document); #root #patch #node}),
	)
}

fn domain(el: &Element) -> syn::Result<Option<Ident>> {
	let Some(attr) = el
		.attrs
		.iter()
		.find(|a| a.ns.is_none() && a.name == "key-scope")
	else {
		return Ok(None);
	};
	let AttrValue::Bare(name) = &attr.value else {
		return Err(syn::Error::new(attr.span, "key-scope requires a scope name"));
	};
	let name = rust_ident(&name.value(), attr.span)
		.ok_or_else(|| syn::Error::new(attr.span, "invalid key scope name"))?;
	Ok(Some(format_ident!("__key_domain_{}", name, span = Span::mixed_site())))
}

/// A shared key identifies one row component. Distinct declaration sites
/// may feed it different expressions, but its compiled slots must denote
/// the same elements and static values. Use ordinary in-row conditionals
/// when one location supplies a different branch of the component.
fn validate_domains<'a>(
	children: &'a [Child],
	domains: &mut std::collections::BTreeMap<String, &'a Element>,
) -> syn::Result<()> {
	for child in children {
		match child {
			Child::Element(e) => validate_domains(&e.children, domains)?,
			Child::Control(Control::For(c)) => {
				if let [Child::Element(row)] = c.body.as_slice()
					&& let Some(d) = domain(row)?
					&& let Some(old) = domains.insert(d.to_string(), row)
					&& !same_shape(old, row)
				{
					return Err(syn::Error::new(
						row.name.span,
						"a key-scope describes one row template; express shape changes as conditional \
						 children of that row",
					));
				}
				validate_domains(&c.body, domains)?;
			},
			Child::Control(Control::If(c)) => {
				for b in &c.branches {
					validate_domains(&b.body, domains)?;
				}
				if let Some(b) = &c.else_body {
					validate_domains(b, domains)?;
				}
			},
			Child::Control(Control::Match(c)) => {
				for a in &c.arms {
					validate_domains(&a.body, domains)?;
				}
			},
			_ => {},
		}
	}
	Ok(())
}

fn same_shape(a: &Element, b: &Element) -> bool {
	fn children(a: &[Child], b: &[Child]) -> bool {
		a.len() == b.len()
			&& a.iter().zip(b).all(|(a, b)| match (a, b) {
				(Child::Element(a), Child::Element(b)) => same_shape(a, b),
				(Child::String(a), Child::String(b)) => a.value() == b.value(),
				(Child::Expr(_), Child::Expr(_)) => true,
				(Child::Control(Control::For(a)), Child::Control(Control::For(b))) => {
					children(&a.body, &b.body)
				},
				(Child::Control(Control::If(a)), Child::Control(Control::If(b))) => {
					a.branches.len() == b.branches.len()
						&& a
							.branches
							.iter()
							.zip(&b.branches)
							.all(|(a, b)| children(&a.body, &b.body))
						&& match (&a.else_body, &b.else_body) {
							(None, None) => true,
							(Some(a), Some(b)) => children(a, b),
							_ => false,
						}
				},
				(Child::Control(Control::Match(a)), Child::Control(Control::Match(b))) => {
					a.arms.len() == b.arms.len()
						&& a
							.arms
							.iter()
							.zip(&b.arms)
							.all(|(a, b)| children(&a.body, &b.body))
				},
				_ => false,
			})
	}
	a.name.text == b.name.text
		&& a.attrs.len() == b.attrs.len()
		&& a.attrs.iter().zip(&b.attrs).all(|(a, b)| {
			a.name == b.name
				&& a.ns == b.ns
				&& match (&a.value, &b.value) {
					(AttrValue::Expr(_), AttrValue::Expr(_)) => true,
					(AttrValue::Flag, AttrValue::Flag) => true,
					(
						AttrValue::Bare(a) | AttrValue::String(a),
						AttrValue::Bare(b) | AttrValue::String(b),
					) => a.value() == b.value(),
					_ => false,
				}
		})
		&& children(&a.children, &b.children)
}

fn collect_domains(children: &[Child], domains: &mut Vec<Ident>) -> syn::Result<()> {
	for child in children {
		match child {
			Child::Element(el) => collect_domains(&el.children, domains)?,
			Child::Control(Control::For(c)) => {
				if let [Child::Element(el)] = c.body.as_slice()
					&& let Some(name) = domain(el)?
					&& !domains.contains(&name)
				{
					domains.push(name);
				}
				collect_domains(&c.body, domains)?;
			},
			Child::Control(Control::If(c)) => {
				for b in &c.branches {
					collect_domains(&b.body, domains)?;
				}
				if let Some(b) = &c.else_body {
					collect_domains(b, domains)?;
				}
			},
			Child::Control(Control::Match(c)) => {
				for a in &c.arms {
					collect_domains(&a.body, domains)?;
				}
			},
			_ => {},
		}
	}
	Ok(())
}

fn component(
	krate: &TokenStream2,
	el: &Element,
) -> syn::Result<Option<(TokenStream2, TokenStream2)>> {
	Ok(match &el.name.kind {
		NameKind::Component(path) if !virtual_items(el) => {
			Some((path.clone(), props(krate, path, el)?))
		},
		NameKind::DynamicIcon(expr) => Some((quote!(Icon), expr.clone())),
		NameKind::Icon(icon) => {
			let variant = camel(icon, el.name.span)?;
			Some((quote!(Icon), quote!(Icon::#variant)))
		},
		_ => None,
	})
}

/// A component's inputs: `props={expr}` whole, or named props as builder
/// setters (`#[derive(Props)]`) on the props type's `Default`, checked by the
/// compiler like any call.
fn props(krate: &TokenStream2, path: &TokenStream2, el: &Element) -> syn::Result<TokenStream2> {
	let whole = el
		.attrs
		.iter()
		.find(|a| a.ns.is_none() && a.name == "props");
	let mut setters = TokenStream2::new();
	let mut first = None;
	for attr in el.attrs.iter().filter(|a| is_prop(a)) {
		first.get_or_insert(attr.span);
		let setter = setter_ident(attr)?;
		let value = attr_value(attr);
		setters.extend(quote!(.#setter(#value)));
	}
	Ok(match (whole, first) {
		(Some(_), Some(span)) => {
			return Err(syn::Error::new(span, "pass either props={…} or named props, not both"));
		},
		(Some(attr), None) => attr_value(attr),
		(None, Some(_)) => quote!(
			<<#path as #krate::RetainedComponent>::Props<'_> as ::core::default::Default>::default()
				#setters
		),
		(None, None) => quote!(()),
	})
}

/// Whether a component tag's attribute is one of its named props: what a
/// DOM element would take as a plain attribute.
fn is_prop(attr: &Attr) -> bool {
	attr.ns.is_none()
		&& !matches!(attr.name.as_str(), "props" | "memo" | "key-scope" | "exit")
		&& matches!(role(attr), Ok(Role::Other))
}

fn virtual_items(el: &Element) -> bool {
	matches!(el.name.text.as_str(), "VirtualList" | "VirtualGrid")
}

/// What a `bind:…={signal}` writes into its node on every change: only that
/// leaf, never a component render.
fn bind_patch(attr: &Attr) -> syn::Result<TokenStream2> {
	if !matches!(attr.value, AttrValue::Expr(_)) {
		return Err(syn::Error::new(attr.span, "`bind:` takes a `{signal}`"));
	}
	Ok(match attr.name.split_once(':') {
		None if attr.name == "text" => {
			quote!(|doc, n, v| doc.set_text(n, ::core::convert::AsRef::<str>::as_ref(v)))
		},
		None if attr.name == "value" => {
			quote!(|doc, n, v| doc.sync_input_value(n, None, ::core::convert::AsRef::<str>::as_ref(v)))
		},
		Some(("class", class)) => {
			let class = LitStr::new(class, attr.name_span);
			quote!(|doc,n,v:&bool|doc.toggle_class(n,#class,*v))
		},
		Some(("style", property)) => {
			let property = LitStr::new(property, attr.name_span);
			quote!(|doc,n,v|doc.bind_style(n,#property,v))
		},
		Some(("attr", name)) => {
			let name = LitStr::new(name, attr.name_span);
			quote!(|doc,n,v|doc.patch_attr(n,#name,::core::clone::Clone::clone(v)))
		},
		_ => {
			return Err(syn::Error::new(
				attr.span,
				"expected `bind:text`, `bind:value`, `bind:class:NAME`, `bind:style:PROPERTY` or \
				 `bind:attr:NAME`",
			));
		},
	})
}

/// The pull renderer of a virtual list or grid: the engine calls it for the
/// rows it shows, with their index and key (and a grid cell's column), and the
/// row's previous root, which keeps its node, focus and compiled slots.
/// What it reads must be owned (`move`): it outlives this patch.
fn row_template(
	krate: &TokenStream2,
	ui: &Ident,
	row: &crate::markup::RowTemplate,
	slot: usize,
) -> syn::Result<TokenStream2> {
	let old = Ident::new("__old", Span::mixed_site());
	// One kind of row: reuse the key's root, or create it detached.
	let root = |el: &Element, arm: usize| -> syn::Result<TokenStream2> {
		if !matches!(el.name.kind, NameKind::Tag) {
			return Err(syn::Error::new(
				el.name.span,
				"a virtual row's root is an element; put components inside it",
			));
		}
		let node = Ident::new("__item", Span::mixed_site());
		let tag = tag(krate, el)?;
		let patch = template(
			krate,
			ui,
			&node,
			el,
			Some(quote!((__Plan,[();#slot],[();#arm]))),
			TokenStream2::new(),
		)?;
		Ok(quote!({
			let #node = #old.unwrap_or_else(|| #ui.create(#tag));
			#patch
			#node
		}))
	};
	let body = match &row.body {
		crate::markup::RowBody::Element(el) => root(el, 0)?,
		crate::markup::RowBody::Match(control) => {
			let mut arms = TokenStream2::new();
			for (arm, branch) in control.arms.iter().enumerate() {
				let [Child::Element(el)] = branch.body.as_slice() else {
					return Err(syn::Error::new(
						row.span,
						"each arm of a row template's match is one root element",
					));
				};
				let prefix = &branch.prefix;
				let made = root(el, arm)?;
				arms.extend(quote!(#prefix => #made,));
			}
			let head = &control.head;
			quote!(#head { #arms })
		},
	};
	let params = &row.params;
	Ok(
		quote!(move |#ui: &mut #krate::Document, #params, #old: ::core::option::Option<#krate::NodeId>| {
			#body
		}),
	)
}

fn tag(krate: &TokenStream2, el: &Element) -> syn::Result<TokenStream2> {
	if el.name.text == "layer" || virtual_items(el) {
		return Ok(quote!(#krate::Tag::Div));
	}
	if !matches!(el.name.kind, NameKind::Tag) {
		return Err(syn::Error::new(el.name.span, "a patch template root is a DOM element"));
	}
	let mut names = el.name.text.split('-');
	let mut name = names.next().unwrap_or_default().to_owned();
	for part in names {
		let mut chars = part.chars();
		if let Some(first) = chars.next() {
			name.extend(first.to_uppercase());
			name.push_str(chars.as_str());
		}
	}
	Ok(
		quote!(const { match #krate::Tag::from_name(#name) { Some(tag)=>tag, None=>panic!(concat!("unknown UI tag: ",#name)) } }),
	)
}

fn template(
	krate: &TokenStream2,
	ui: &Ident,
	node: &Ident,
	el: &Element,
	site: Option<TokenStream2>,
	update: TokenStream2,
) -> syn::Result<TokenStream2> {
	let mut compiler = Compiler { krate, ui, slots: 0 };
	let attrs = compiler.attrs(el, node, 0)?;
	let children = compiler.descend(el, node)?;
	let n = compiler.slots;
	let body = if attrs.is_empty() && children.is_empty() {
		update
	} else {
		quote!(#update #ui.patch_template::<__Plan,#n>(#node,|#ui,__frame,__fresh| { #attrs #children });)
	};
	let wrapped = if let Some(memo) = el.attrs.iter().find(|a| a.ns.is_none() && a.name == "memo") {
		let key = attr_value(memo);
		let mut domains = Vec::new();
		collect_domains(&el.children, &mut domains)?;
		quote!(if !#ui.memo::<__Plan,_>(#node,#key,|#ui,#node|{#body}) {#(#domains.retain_subtree(#node);)*})
	} else {
		body
	};
	if let Some(site) = site {
		Ok(quote!({type __EnclosingSite=#site;{type __Plan=__EnclosingSite;#wrapped}}))
	} else {
		Ok(quote!({struct __Plan; #wrapped}))
	}
}

struct Compiler<'a> {
	krate: &'a TokenStream2,
	ui:    &'a Ident,
	slots: usize,
}
impl Compiler<'_> {
	fn slot(&mut self) -> usize {
		let i = self.slots;
		self.slots += 1;
		i
	}

	fn attrs(&self, el: &Element, node: &Ident, slot: usize) -> syn::Result<TokenStream2> {
		let krate = self.krate;
		let ui = self.ui;
		let mut out = TokenStream2::new();
		let prop = |name: &str| {
			el.attrs
				.iter()
				.find(|a| a.ns.is_none() && a.name == name)
				.map(attr_value)
		};
		let required = |name: &str| {
			prop(name).ok_or_else(|| {
				syn::Error::new(el.name.span, format!("<{}> requires `{name}`", el.name.text))
			})
		};
		if virtual_items(el) {
			let [Child::Row(row)] = el.children.as_slice() else {
				return Err(syn::Error::new(
					el.name.span,
					"virtual rows come from one `|index, key| <row/>` template (a grid's: `|index, \
					 key, column|`)",
				));
			};
			let rows = required("rows")?;
			let estimate = required("estimate")?;
			let selection = required("selection")?;
			let bind = row_template(krate, ui, row, slot)?;
			let renderer = if el.name.text == "VirtualGrid" {
				let columns = required("columns")?;
				quote!(#ui.template_cell_renderer(#node,__fresh || changed,#columns,#bind);)
			} else {
				quote!(#ui.template_row_renderer(#node,__fresh || changed,#bind);)
			};
			out.extend(quote!({
				let changed=#ui.sync_items(#node,#selection,#rows,#estimate);
				#renderer
			}));
		} else if el.name.text == "layer" {
			let tier = required("tier")?;
			let trap = prop("trap").unwrap_or_else(|| quote!(#krate::top_layer::InputTrap::None));
			let anchor = prop("anchor").map(|v| quote!(#ui.set_layer_anchor(#node,Some(#v));));
			let keys = prop("keys").map(|v| quote!(#ui.set_layer_key_scope(#node,#v);));
			let light = prop("dismiss").map(|v| quote!(#ui.set_layer_light_dismiss(#node,#v);));
			out.extend(quote!(#ui.show_top_layer(#node,#tier,#trap); #anchor #keys #light));
		}
		for (attribute, attr) in el.attrs.iter().enumerate() {
			let binding = quote!((__Plan,[();#slot],[();#attribute]));
			if attr.ns.is_none()
				&& (virtual_items(el)
					&& matches!(attr.name.as_str(), "rows" | "estimate" | "selection")
					|| el.name.text == "VirtualGrid" && attr.name == "columns"
					|| el.name.text == "layer"
						&& matches!(attr.name.as_str(), "tier" | "trap" | "anchor" | "keys" | "dismiss"))
			{
				continue;
			}
			let value = attr_value(attr);
			if attr.ns.is_none() && attr.name == "exit" {
				out.extend(quote!(#ui.set_template_exit(#node,#value);));
				continue;
			}
			let component = matches!(el.name.kind, NameKind::Component(_)) && !virtual_items(el);
			if attr.ns.as_deref() == Some("on") && attr.name == "action" {
				let NameKind::Component(path) = &el.name.kind else {
					return Err(syn::Error::new(attr.span, "`on:action` needs a retained component"));
				};
				if virtual_items(el) || !matches!(attr.value, AttrValue::Expr(_)) {
					return Err(syn::Error::new(
						attr.span,
						"use `on:action={handler}` on a retained component",
					));
				}
				out.extend(quote!(#ui.bind_receiver::<#binding,#path,_>(#node,#value);));
				continue;
			}
			if attr.ns.is_none()
				&& (attr.name == "memo"
					|| attr.name == "key-scope"
					|| component && (attr.name == "props" || is_prop(attr)))
			{
				continue;
			}
			if attr.ns.as_deref() == Some("bind") {
				let patch = bind_patch(attr)?;
				out.extend(quote!((#value).bind_site::<#binding>(#ui,#node,#patch);));
				continue;
			}
			let dynamic = matches!(attr.value, AttrValue::Expr(_));
			let apply = match role(attr)? {
				// Written on every patch that visits the element.
				Role::Ref => {
					let AttrValue::Expr(slot) = &attr.value else {
						return Err(syn::Error::new(
							attr.span,
							"patch markup takes `ref={&mut slot}` (a NodeId or Option<NodeId>)",
						));
					};
					quote!(*(#slot)=::core::convert::From::from(#node);)
				},
				Role::Node(NodeAttr::On(kind)) => {
					let AttrValue::Expr(expr) = &attr.value else {
						return Err(syn::Error::new(attr.span, "on: needs a handler or typed action"));
					};
					if matches!(syn::parse2::<Expr>(expr.clone())?, Expr::Closure(_)) {
						quote!(#ui.bind_event::<#binding,_>(#node,#krate::EventKind::#kind,#expr);)
					} else {
						// One listener per site; each patch only replaces the
						// payload it emits.
						quote!(#ui.bind_action::<#binding,_>(#node,#krate::EventKind::#kind,#expr);)
					}
				},
				Role::Node(NodeAttr::Retain) if dynamic => {
					quote!(#ui.patch_retention::<#binding>(#node,#value);)
				},
				Role::Node(NodeAttr::Class) if dynamic => {
					quote!(#ui.patch_classes::<#binding>(#node,(#value).as_ref());)
				},
				Role::Node(NodeAttr::Style) if dynamic => {
					quote!(#ui.patch_style::<#binding>(#node,(#value).as_ref());)
				},
				Role::Node(NodeAttr::Attr) | Role::Other if dynamic => {
					let name = &attr.name;
					quote!(#ui.patch_attr(#node,#name,#value);)
				},
				Role::Node(kind) => node_attr(krate, ui, node, attr, &kind)?,
				Role::Other => {
					let name = &attr.name;
					quote!(#ui.set_attr(#node,#name,#value);)
				},
			};
			if dynamic {
				out.extend(apply);
			} else {
				out.extend(quote!(if __fresh { #apply }));
			}
		}
		Ok(out)
	}

	fn descend(&mut self, el: &Element, node: &Ident) -> syn::Result<TokenStream2> {
		// A virtual list's row template compiles with its attributes.
		if el.children.is_empty() || virtual_items(el) {
			return Ok(TokenStream2::new());
		}
		let ui = self.ui;
		if let Some((ty, _)) = component(self.krate, el)? {
			let slot = Ident::new("__slot", Span::mixed_site());
			let kids = self.children(&el.children, &slot)?;
			Ok(
				quote!(let #slot=#ui.component_slot::<#ty>(#node);let mut __cursor=#ui.patch_cursor(#slot);#kids),
			)
		} else {
			let kids = self.children(&el.children, node)?;
			Ok(quote!(let mut __cursor=#ui.patch_cursor(#node);#kids))
		}
	}

	fn children(&mut self, children: &[Child], parent: &Ident) -> syn::Result<TokenStream2> {
		let ui = self.ui;
		let krate = self.krate;
		let mut out = TokenStream2::new();
		for child in children {
			match child {
				Child::Element(el) => {
					let i = self.slot();
					let node = format_ident!("__child{}", i, span = Span::mixed_site());
					let mut mount = TokenStream2::new();
					let mut update = TokenStream2::new();
					match &el.name.kind {
						_ if virtual_items(el) => {
							mount.extend(quote!(let (#node,__fresh)=__frame.child(#ui,#parent,#i,&mut __cursor,|doc,_|doc.create(#krate::Tag::Div));));
						},
						NameKind::Tag => {
							let tag = tag(krate, el)?;
							mount.extend(quote!(let (#node,__fresh)=__frame.child(#ui,#parent,#i,&mut __cursor,|doc,_|doc.create(#tag));));
						},
						NameKind::Component(_) | NameKind::DynamicIcon(_) => {
							let (path, props) = component(krate, el)?.expect("component tag");
							mount.extend(quote!(let mut __props=Some(||#props);let (#node,__fresh)=__frame.child(#ui,#parent,#i,&mut __cursor,|doc,p|doc.mount_component::<#path>(p,__props.take().unwrap()()));));
							update.extend(
								quote!(if !__fresh {#ui.patch_component::<#path>(#node,__props.take().unwrap()());}),
							);
						},
						NameKind::Icon(icon) => {
							let variant = camel(icon, el.name.span)?;
							mount.extend(quote!(let (#node,__fresh)=__frame.child(#ui,#parent,#i,&mut __cursor,|doc,p|doc.mount_component::<Icon>(p,Icon::#variant));));
						},
					}
					if el.attrs.iter().any(|a| a.ns.is_none() && a.name == "memo") {
						let patch =
							template(krate, ui, &node, el, Some(quote!((__Plan,[();#i]))), update)?;
						out.extend(quote!({ #mount #patch }));
					} else {
						let attrs = self.attrs(el, &node, i + 1)?;
						let kids = self.descend(el, &node)?;
						out.extend(quote!({ #mount #update #attrs #kids }));
					}
				},
				Child::String(text) => {
					let i = self.slot();
					out.extend(
						quote!(__frame.child(#ui,#parent,#i,&mut __cursor,|doc,_|doc.create_text(#text));),
					);
				},
				Child::Expr(expr) => {
					let i = self.slot();
					if matches!(syn::parse2::<Expr>(expr.clone())?, Expr::Closure(_)) {
						// Inline, so the closure's parameters take `view`'s types.
						out.extend(quote!(__frame.view(#ui,#parent,#i,&mut __cursor,#expr);));
					} else {
						out.extend(
							quote!({let __value=#expr;__frame.expr(#ui,#parent,#i,&mut __cursor,__value);}),
						);
					}
				},
				Child::Row(row) => {
					return Err(syn::Error::new(
						row.span,
						"a row template is the one child of <VirtualList> or <VirtualGrid>",
					));
				},
				Child::Control(Control::If(c)) => {
					for (i, b) in c.branches.iter().enumerate() {
						let head = &b.head;
						let body = self.children(&b.body, parent)?;
						if i != 0 {
							out.extend(quote!(else));
						}
						out.extend(quote!(#head {#body}));
					}
					if let Some(b) = &c.else_body {
						let body = self.children(b, parent)?;
						out.extend(quote!(else {#body}));
					}
				},
				Child::Control(Control::Match(c)) => {
					let head = &c.head;
					let mut arms = TokenStream2::new();
					for a in &c.arms {
						let p = &a.prefix;
						let b = self.children(&a.body, parent)?;
						arms.extend(quote!(#p=>{#b},));
					}
					out.extend(quote!(#head {#arms}));
				},
				Child::Control(Control::For(c)) => {
					let Some(key) = &c.key else {
						return Err(syn::Error::new(
							Span::call_site(),
							"retained for loops require `, key = expression`: write `for item in items, \
							 key = item.id { <li>{item.name}</li> }` (any `Hash + Eq` value that \
							 identifies the row; the index works for a static list)",
						));
					};
					let [Child::Element(row)] = c.body.as_slice() else {
						return Err(syn::Error::new(
							Span::call_site(),
							"a keyed row needs one root element",
						));
					};
					let i = self.slot();
					let head = &c.head;
					let node = format_ident!("__row{}", i, span = Span::mixed_site());
					let mut update = TokenStream2::new();
					let mut setup = TokenStream2::new();
					let build = if let Some((ty, props)) = component(krate, row)? {
						setup.extend(quote!(let mut __props=Some(||#props);));
						update.extend(
							quote!(if old.is_some(){#ui.patch_component::<#ty>(#node,__props.take().unwrap()());}),
						);
						quote!(old.unwrap_or_else(||#ui.mount_component::<#ty>(p,__props.take().unwrap()())))
					} else {
						let tag = tag(krate, row)?;
						quote!(old.unwrap_or_else(||{let n=#ui.create(#tag);#ui.append(p,n);n}))
					};
					let domain = domain(row)?;
					let plan = domain
						.as_ref()
						.map(|name| {
							let plan = format_ident!("{}Plan", name, span = Span::mixed_site());
							quote!(#plan)
						})
						.unwrap_or_else(|| quote!((__Plan,[();#i])));
					let patch = template(krate, ui, &node, row, Some(plan), update)?;
					let rows = domain
						.clone()
						.unwrap_or_else(|| Ident::new("__rows", Span::mixed_site()));
					let run = quote!(#head { #rows.item(#ui,#parent,&mut __cursor,#key,|#ui,p,old,_|{#setup let #node=#build; #patch #node }); });
					if domain.is_some() {
						out.extend(run);
					} else {
						out.extend(
							quote!({__frame.region::<(__Plan,[();#i]),_>(#ui,#parent,#i,|#ui,#rows|{#run});}),
						);
					}
				},
			}
		}
		Ok(out)
	}
}
