//! Math lists to horizontal boxes: each node becomes an atom, binary
//! operators without operands demote to ordinary symbols, and TeX's
//! inter-atom spacing table (TeX book chapter 18) puts thin, medium and thick
//! spaces between atoms. `\color` and style switches are transparent: their
//! contents join the surrounding list.

use super::{Ctx, St, boxes::MathBox, delimiter, node};
use crate::ast::{Class, Node};

/// A laid-out atom awaiting spacing.
struct Atom {
	/// `None` for explicit spaces, which spacing looks through.
	class: Option<Class>,
	/// Style the atom was set in; its spacing uses it.
	style: St,
	bx:    MathBox,
}

/// Typesets `list` in `st` as one horizontal box.
pub(super) fn hlist(list: &[Node<'_>], st: St, ctx: Ctx) -> MathBox {
	let mut atoms = Vec::with_capacity(list.len());
	collect(list, st, ctx, &mut atoms);
	pack(atoms)
}

/// `\left open body \right close`: an inner atom whose delimiters grow with
/// the body (Appendix G rule 19); `\middle` delimiters in the body share their
/// size.
pub(super) fn left_right(
	open: Option<char>,
	body: &[Node<'_>],
	close: Option<char>,
	st: St,
	ctx: Ctx,
) -> MathBox {
	let mut atoms = Vec::with_capacity(body.len() + 2);
	collect(body, st, ctx.nested(), &mut atoms);
	let (height, depth) = atoms
		.iter()
		.fold((0.0_f32, 0.0_f32), |(h, d), atom| (h.max(atom.bx.height), d.max(atom.bx.depth)));
	let size = delimiter::enclosing_size(height, depth, st);
	if contains_middle(body) {
		atoms.clear();
		collect(body, st, Ctx { middle: Some(size), ..ctx }, &mut atoms);
	}
	atoms.insert(0, Atom {
		class: Some(Class::Open),
		style: st,
		bx:    delimiter::delimiter(open, size, st, ctx.color),
	});
	atoms.push(Atom {
		class: Some(Class::Close),
		style: st,
		bx:    delimiter::delimiter(close, size, st, ctx.color),
	});
	pack(atoms)
}

/// The spacing class of a node standing as an atom.
pub(super) fn class_of(node: &Node<'_>) -> Class {
	match node {
		Node::Symbol { class, .. } | Node::SizedDelim { class, .. } | Node::Stack { class, .. } => {
			*class
		},
		Node::Scripts { base, .. } => class_of(base),
		Node::Negate(inner) => class_of(inner),
		Node::Op { .. } => Class::Op,
		Node::LeftRight { .. } => Class::Inner,
		Node::Middle(_) => Class::Open,
		Node::Arrow { .. } => Class::Rel,
		Node::Array(array) if array.open.is_some() || array.close.is_some() => Class::Inner,
		_ => Class::Ord,
	}
}

fn contains_middle(list: &[Node<'_>]) -> bool {
	list.iter().any(|node| match node {
		Node::Middle(_) => true,
		Node::Color { body, .. } | Node::Style { body, .. } => contains_middle(body),
		_ => false,
	})
}

fn collect(list: &[Node<'_>], st: St, ctx: Ctx, atoms: &mut Vec<Atom>) {
	for node in list {
		match node {
			Node::Color { color, body } => collect(body, st, ctx.with_color(*color), atoms),
			Node::Style { style, body } => collect(body, St::new(*style), ctx, atoms),
			Node::Space(width) => {
				atoms.push(Atom { class: None, style: st, bx: MathBox::kern(width * st.scale()) });
			},
			Node::Middle(ch) => {
				let bx = ctx
					.middle
					.map_or_default(|size| delimiter::delimiter(*ch, size, st, ctx.color));
				atoms.push(Atom { class: Some(Class::Open), style: st, bx });
			},
			_ => {
				let bx = node::layout(node, st, ctx.nested()).bx;
				atoms.push(Atom { class: Some(class_of(node)), style: st, bx });
			},
		}
	}
}

/// Inter-atom spacing (TeX book p. 170), rows the left atom, columns the
/// right one, both in [`Class`] order: 0 none, 1 thin only outside script
/// styles, 2 thin, 3 medium and 4 thick only outside script styles. Pairs
/// that cannot occur after binary demotion are 0.
const SPACING: [[u8; 8]; 8] = [
	[0, 2, 3, 4, 0, 0, 0, 1],
	[2, 2, 0, 4, 0, 0, 0, 1],
	[3, 3, 0, 0, 3, 0, 0, 3],
	[4, 4, 0, 0, 4, 0, 0, 4],
	[0, 0, 0, 0, 0, 0, 0, 0],
	[0, 2, 3, 4, 0, 0, 0, 1],
	[1, 1, 0, 1, 1, 1, 1, 1],
	[1, 2, 3, 4, 1, 0, 1, 1],
];

const fn index(class: Class) -> usize {
	match class {
		Class::Ord => 0,
		Class::Op => 1,
		Class::Bin => 2,
		Class::Rel => 3,
		Class::Open => 4,
		Class::Close => 5,
		Class::Punct => 6,
		Class::Inner => 7,
	}
}

/// The space between a `left` and a `right` atom, in em.
fn space(left: Class, right: Class, st: St) -> f32 {
	let mu = match SPACING[index(left)][index(right)] {
		1 if !st.is_script() => 3.0,
		2 => 3.0,
		3 if !st.is_script() => 4.0,
		4 if !st.is_script() => 5.0,
		_ => 0.0,
	};
	mu * st.mu()
}

/// Demotes binary operators that lack an operand on either side (Appendix G
/// rules 5 and 6) and joins the atoms with their spacing.
fn pack(mut atoms: Vec<Atom>) -> MathBox {
	let mut previous: Option<usize> = None;
	for i in 0..atoms.len() {
		let Some(class) = atoms[i].class else {
			continue;
		};
		let before = previous.and_then(|p| atoms[p].class);
		if class == Class::Bin
			&& matches!(
				before,
				None | Some(Class::Bin | Class::Op | Class::Rel | Class::Open | Class::Punct)
			) {
			atoms[i].class = Some(Class::Ord);
		}
		if matches!(class, Class::Rel | Class::Close | Class::Punct)
			&& let Some(p) = previous
			&& before == Some(Class::Bin)
		{
			atoms[p].class = Some(Class::Ord);
		}
		previous = Some(i);
	}
	if let Some(last) = previous
		&& atoms[last].class == Some(Class::Bin)
	{
		atoms[last].class = Some(Class::Ord);
	}

	let mut out = MathBox::default();
	let mut left: Option<Class> = None;
	for atom in atoms {
		if let Some(class) = atom.class {
			if let Some(left) = left {
				out.width += space(left, class, atom.style);
			}
			left = Some(class);
		}
		out.append(atom.bx);
	}
	out
}
