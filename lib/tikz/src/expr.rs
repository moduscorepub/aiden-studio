//! pgfmath expressions: the numbers and lengths of coordinates, options and
//! `\pgfmathsetmacro`.

use crate::Error;

/// A pgfmath result: a number, a length in TeX points when `dim`.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Value {
	/// The number (TeX points when `dim`).
	pub value: f64,
	/// It carries a unit (`2cm`, `3pt + 1`): a length in points.
	pub dim:   bool,
}

impl Value {
	/// A plain number.
	const fn num(value: f64) -> Self {
		Self { value, dim: false }
	}

	/// 1 when `b`, else 0.
	const fn bool(b: bool) -> Self {
		Self::num(if b { 1.0 } else { 0.0 })
	}

	/// pgfmath truth: anything but zero.
	fn truthy(self) -> bool {
		self.value != 0.0
	}
}

/// Evaluates pgfmath expression `src` (macros already expanded).
pub(crate) fn eval(src: &str) -> Result<Value, Error> {
	let mut p = Parser { src, pos: 0 };
	let v = p.ternary()?;
	p.skip_ws();
	if p.pos < src.len() {
		return Err(p.err(p.pos, "unexpected input"));
	}
	Ok(v)
}

/// TeX points per unit `name`, if it is one.
fn unit(name: &str) -> Option<f64> {
	const DD: f64 = 1238.0 / 1157.0;
	Some(match name {
		"pt" => 1.0,
		"cm" => 72.27 / 2.54,
		"mm" => 72.27 / 25.4,
		"in" => 72.27,
		"bp" => 72.27 / 72.0,
		"pc" => 12.0,
		"dd" => DD,
		"cc" => 12.0 * DD,
		"sp" => 1.0 / 65536.0,
		"em" => 10.0,
		"ex" => 4.30554,
		_ => return None,
	})
}

/// Why an operation or function produced no value.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Fail {
	/// No such function.
	Unknown,
	/// The function takes another number of arguments.
	Arity,
	/// Division (or remainder) by zero.
	DivisionByZero,
	/// The result is infinite or NaN.
	NotFinite,
}

impl Fail {
	/// The error text.
	const fn what(self) -> &'static str {
		match self {
			Self::Unknown => "unknown function",
			Self::Arity => "wrong number of arguments",
			Self::DivisionByZero => "division by zero",
			Self::NotFinite => "result is not a finite number",
		}
	}
}

/// `v` when finite.
const fn finite(v: Value) -> Result<Value, Fail> {
	if v.value.is_finite() {
		Ok(v)
	} else {
		Err(Fail::NotFinite)
	}
}

/// A binary operator, shared by infix syntax and the named functions.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Op {
	/// `+`.
	Add,
	/// `-`.
	Sub,
	/// `*`.
	Mul,
	/// `/`.
	Div,
	/// `^`.
	Pow,
	/// `==`.
	Eq,
	/// `!=`.
	Ne,
	/// `<`.
	Lt,
	/// `>`.
	Gt,
	/// `<=`.
	Le,
	/// `>=`.
	Ge,
}

/// Comparison operators by spelling, two-byte ones first.
const COMPARISONS: [(&str, Op); 6] =
	[("==", Op::Eq), ("!=", Op::Ne), ("<=", Op::Le), (">=", Op::Ge), ("<", Op::Lt), (">", Op::Gt)];

/// `l op r` with the unit rules of pgfmath.
fn binary(op: Op, l: Value, r: Value) -> Result<Value, Fail> {
	let (a, b) = (l.value, r.value);
	let either = l.dim || r.dim;
	let cmp = |c: bool| Value { value: if c { 1.0 } else { 0.0 }, dim: either };
	finite(match op {
		Op::Add => Value { value: a + b, dim: either },
		Op::Sub => Value { value: a - b, dim: either },
		Op::Mul => Value { value: a * b, dim: either },
		Op::Div if b == 0.0 => return Err(Fail::DivisionByZero),
		Op::Div => Value { value: a / b, dim: l.dim && !r.dim },
		Op::Pow => Value::num(a.powf(b)),
		Op::Eq => cmp(a == b),
		Op::Ne => cmp(a != b),
		Op::Lt => cmp(a < b),
		Op::Gt => cmp(a > b),
		Op::Le => cmp(a <= b),
		Op::Ge => cmp(a >= b),
	})
}

/// `n!` for natural `n`; NaN otherwise, infinite past `f64` range.
fn factorial(n: f64) -> f64 {
	if n < 0.0 || n.fract() != 0.0 {
		return f64::NAN;
	}
	if n > 170.0 {
		return f64::INFINITY;
	}
	(2..=n as u32).fold(1.0, |acc, k| acc * f64::from(k))
}

/// A function's arguments, gathered without allocating: the first three as
/// given, plus the running extremes for `min`/`max`.
#[derive(Clone, Copy, Debug)]
struct Args {
	/// How many were given.
	n:    usize,
	/// The first three.
	head: [Value; 3],
	/// The smallest.
	min:  Value,
	/// The largest.
	max:  Value,
	/// Any has a unit.
	dim:  bool,
}

impl Args {
	/// No arguments.
	const NONE: Self = {
		let zero = Value::num(0.0);
		Self { n: 0, head: [zero; 3], min: zero, max: zero, dim: false }
	};

	/// Adds the next argument.
	fn push(&mut self, v: Value) {
		if self.n < self.head.len() {
			self.head[self.n] = v;
		}
		if self.n == 0 || v.value < self.min.value {
			self.min = v;
		}
		if self.n == 0 || v.value > self.max.value {
			self.max = v;
		}
		self.dim |= v.dim;
		self.n += 1;
	}

	/// Exactly `N` (at most 3) arguments.
	fn get<const N: usize>(&self) -> Result<[Value; N], Fail> {
		if self.n == N {
			Ok(std::array::from_fn(|i| self.head[i]))
		} else {
			Err(Fail::Arity)
		}
	}
}

/// One-argument functions of the plain number returning a plain number.
fn plain_unary(name: &str) -> Option<fn(f64) -> f64> {
	Some(match name {
		"sin" => |x: f64| x.to_radians().sin(),
		"cos" => |x: f64| x.to_radians().cos(),
		"tan" => |x: f64| x.to_radians().tan(),
		"sec" => |x: f64| 1.0 / x.to_radians().cos(),
		"cosec" => |x: f64| 1.0 / x.to_radians().sin(),
		"cot" => |x: f64| 1.0 / x.to_radians().tan(),
		"asin" => |x: f64| x.asin().to_degrees(),
		"acos" => |x: f64| x.acos().to_degrees(),
		"atan" => |x: f64| x.atan().to_degrees(),
		"deg" => f64::to_degrees,
		"rad" => f64::to_radians,
		"sqrt" => f64::sqrt,
		"exp" => f64::exp,
		"ln" => f64::ln,
		"log10" => f64::log10,
		"log2" => f64::log2,
		"sign" => |x: f64| if x == 0.0 { 0.0 } else { x.signum() },
		"sinh" => f64::sinh,
		"cosh" => f64::cosh,
		"tanh" => f64::tanh,
		"factorial" => factorial,
		"not" => |x: f64| if x == 0.0 { 1.0 } else { 0.0 },
		_ => return None,
	})
}

/// One-argument functions that keep their argument's unit.
fn dim_unary(name: &str) -> Option<fn(f64) -> f64> {
	Some(match name {
		"abs" => f64::abs,
		"floor" => f64::floor,
		"ceil" => f64::ceil,
		"round" => f64::round,
		"int" => f64::trunc,
		"frac" => |x: f64| x - x.floor(),
		"neg" => |x: f64| -x,
		"real" => |x: f64| x,
		_ => return None,
	})
}

/// Calls function `name` on `a`.
fn apply(name: &str, a: &Args) -> Result<Value, Fail> {
	if let Some(f) = plain_unary(name) {
		let [x] = a.get()?;
		return finite(Value::num(f(x.value)));
	}
	if let Some(f) = dim_unary(name) {
		let [x] = a.get()?;
		return finite(Value { value: f(x.value), dim: x.dim });
	}
	let op = match name {
		"add" => Some(Op::Add),
		"subtract" => Some(Op::Sub),
		"multiply" => Some(Op::Mul),
		"divide" => Some(Op::Div),
		"pow" => Some(Op::Pow),
		"equal" => Some(Op::Eq),
		"notequal" => Some(Op::Ne),
		"less" => Some(Op::Lt),
		"greater" => Some(Op::Gt),
		_ => None,
	};
	if let Some(op) = op {
		let [x, y] = a.get()?;
		return binary(op, x, y);
	}
	let v = match name {
		"pi" | "e" | "rnd" | "rand" | "true" | "false" => {
			let [] = a.get()?;
			Value::num(match name {
				"pi" => std::f64::consts::PI,
				"e" => std::f64::consts::E,
				"rnd" => 0.5,
				"true" => 1.0,
				_ => 0.0,
			})
		},
		"min" | "max" if a.n == 0 => return Err(Fail::Arity),
		"min" => Value { value: a.min.value, dim: a.dim },
		"max" => Value { value: a.max.value, dim: a.dim },
		"atan2" => {
			let [y, x] = a.get()?;
			Value::num(y.value.atan2(x.value).to_degrees())
		},
		"veclen" => {
			let [x, y] = a.get()?;
			Value { value: x.value.hypot(y.value), dim: a.dim }
		},
		"mod" | "Mod" => {
			let [x, y] = a.get()?;
			if y.value == 0.0 {
				return Err(Fail::DivisionByZero);
			}
			let r = x.value % y.value;
			let r = if name == "Mod" && r != 0.0 && (r < 0.0) != (y.value < 0.0) {
				r + y.value
			} else {
				r
			};
			Value { value: r, dim: a.dim }
		},
		"and" => {
			let [x, y] = a.get()?;
			Value::bool(x.truthy() && y.truthy())
		},
		"or" => {
			let [x, y] = a.get()?;
			Value::bool(x.truthy() || y.truthy())
		},
		"ifthenelse" => {
			let [c, yes, no] = a.get()?;
			if c.truthy() { yes } else { no }
		},
		_ => return Err(Fail::Unknown),
	};
	finite(v)
}

/// Whether `b` continues an identifier.
const fn is_ident(b: Option<u8>) -> bool {
	matches!(b, Some(b) if b.is_ascii_alphanumeric())
}

/// Recursive-descent parser over the source bytes.
struct Parser<'a> {
	/// The expression.
	src: &'a str,
	/// Byte offset of the next unread input (always ASCII-aligned).
	pos: usize,
}

impl<'a> Parser<'a> {
	/// A syntax error `what` at byte `at`.
	fn err(&self, at: usize, what: &'static str) -> Error {
		crate::syntax(what, &self.src[at..])
	}

	/// The byte at `at`.
	fn byte(&self, at: usize) -> Option<u8> {
		self.src.as_bytes().get(at).copied()
	}

	/// Skips whitespace.
	fn skip_ws(&mut self) {
		while self.byte(self.pos).is_some_and(|b| b.is_ascii_whitespace()) {
			self.pos += 1;
		}
	}

	/// Consumes `tok` after whitespace when it comes next.
	fn eat(&mut self, tok: &str) -> bool {
		self.skip_ws();
		let found = self.src[self.pos..].starts_with(tok);
		if found {
			self.pos += tok.len();
		}
		found
	}

	/// The identifier starting at `at` (empty when none).
	fn ident(&self, at: usize) -> &'a str {
		let bytes = &self.src.as_bytes()[at..];
		let len = match bytes.first() {
			Some(b) if b.is_ascii_alphabetic() => bytes
				.iter()
				.take_while(|b| b.is_ascii_alphanumeric())
				.count(),
			_ => 0,
		};
		&self.src[at..at + len]
	}

	/// `c ? a : b`, right associative.
	fn ternary(&mut self) -> Result<Value, Error> {
		let cond = self.or()?;
		if !self.eat("?") {
			return Ok(cond);
		}
		let yes = self.ternary()?;
		if !self.eat(":") {
			return Err(self.err(self.pos, "expected `:`"));
		}
		let no = self.ternary()?;
		Ok(if cond.truthy() { yes } else { no })
	}

	/// `a || b`.
	fn or(&mut self) -> Result<Value, Error> {
		let mut l = self.and()?;
		while self.eat("||") {
			let r = self.and()?;
			l = Value::bool(l.truthy() || r.truthy());
		}
		Ok(l)
	}

	/// `a && b`.
	fn and(&mut self) -> Result<Value, Error> {
		let mut l = self.comparison()?;
		while self.eat("&&") {
			let r = self.comparison()?;
			l = Value::bool(l.truthy() && r.truthy());
		}
		Ok(l)
	}

	/// `==` `!=` `<` `>` `<=` `>=`.
	fn comparison(&mut self) -> Result<Value, Error> {
		let mut l = self.additive()?;
		loop {
			self.skip_ws();
			let at = self.pos;
			let rest = &self.src[at..];
			let Some(&(tok, op)) = COMPARISONS.iter().find(|(tok, _)| rest.starts_with(tok)) else {
				return Ok(l);
			};
			self.pos += tok.len();
			let r = self.additive()?;
			l = self.binary(at, op, l, r)?;
		}
	}

	/// `a + b`, `a - b`.
	fn additive(&mut self) -> Result<Value, Error> {
		let mut l = self.multiplicative()?;
		loop {
			self.skip_ws();
			let at = self.pos;
			let op = match self.byte(at) {
				Some(b'+') => Op::Add,
				Some(b'-') => Op::Sub,
				_ => return Ok(l),
			};
			self.pos += 1;
			let r = self.multiplicative()?;
			l = self.binary(at, op, l, r)?;
		}
	}

	/// `a * b`, `a / b`.
	fn multiplicative(&mut self) -> Result<Value, Error> {
		let mut l = self.prefix()?;
		loop {
			self.skip_ws();
			let at = self.pos;
			let op = match self.byte(at) {
				Some(b'*') => Op::Mul,
				Some(b'/') => Op::Div,
				_ => return Ok(l),
			};
			self.pos += 1;
			let r = self.prefix()?;
			l = self.binary(at, op, l, r)?;
		}
	}

	/// Prefix `-`, `+`, `!`.
	fn prefix(&mut self) -> Result<Value, Error> {
		if self.eat("-") {
			let v = self.prefix()?;
			return Ok(Value { value: -v.value, dim: v.dim });
		}
		if self.eat("+") {
			return self.prefix();
		}
		if self.eat("!") {
			let v = self.prefix()?;
			return Ok(Value { value: if v.truthy() { 0.0 } else { 1.0 }, dim: v.dim });
		}
		self.power()
	}

	/// `a ^ b`, right associative, the exponent may carry a sign.
	fn power(&mut self) -> Result<Value, Error> {
		let base = self.postfix()?;
		self.skip_ws();
		let at = self.pos;
		if !self.eat("^") {
			return Ok(base);
		}
		let exp = self.prefix()?;
		self.binary(at, Op::Pow, base, exp)
	}

	/// Postfix `r` (radians to degrees) and `!` (factorial).
	fn postfix(&mut self) -> Result<Value, Error> {
		let mut v = self.primary()?;
		loop {
			self.skip_ws();
			let at = self.pos;
			let next = self.byte(at + 1);
			let f: fn(f64) -> f64 = match self.byte(at) {
				Some(b'r') if !is_ident(next) => f64::to_degrees,
				Some(b'!') if next != Some(b'=') => factorial,
				_ => return Ok(v),
			};
			self.pos += 1;
			v = finite(Value::num(f(v.value))).map_err(|fail| self.err(at, fail.what()))?;
		}
	}

	/// A number (with unit), a group, a function call or a constant.
	fn primary(&mut self) -> Result<Value, Error> {
		self.skip_ws();
		let at = self.pos;
		match self.byte(at) {
			Some(b'0'..=b'9' | b'.') => self.number(),
			Some(b'(') => self.group(b')', "unbalanced parentheses"),
			Some(b'{') => self.group(b'}', "unbalanced braces"),
			Some(b) if b.is_ascii_alphabetic() => self.call(),
			_ => Err(self.err(at, "expected a number")),
		}
	}

	/// `( … )` or `{ … }` opening at the cursor.
	fn group(&mut self, close: u8, what: &'static str) -> Result<Value, Error> {
		let at = self.pos;
		self.pos += 1;
		let v = self.ternary()?;
		self.skip_ws();
		if self.byte(self.pos) != Some(close) {
			return Err(self.err(at, what));
		}
		self.pos += 1;
		Ok(v)
	}

	/// A number literal, then an optional unit.
	fn number(&mut self) -> Result<Value, Error> {
		let at = self.pos;
		let digits = |p: &Self, mut i: usize| {
			while p.byte(i).is_some_and(|b| b.is_ascii_digit()) {
				i += 1;
			}
			i
		};
		let mut end = digits(self, at);
		if self.byte(end) == Some(b'.') {
			end = digits(self, end + 1);
		}
		if end == at + 1 && self.byte(at) == Some(b'.') {
			return Err(self.err(at, "expected a number"));
		}
		if matches!(self.byte(end), Some(b'e' | b'E')) {
			let sign = usize::from(matches!(self.byte(end + 1), Some(b'+' | b'-')));
			if self
				.byte(end + 1 + sign)
				.is_some_and(|b| b.is_ascii_digit())
			{
				end = digits(self, end + 1 + sign);
			}
		}
		let mut value: f64 = self.src[at..end]
			.parse()
			.map_err(|_| self.err(at, "malformed number"))?;
		self.pos = end;
		self.skip_ws();
		let name = self.ident(self.pos);
		let dim = if let Some(pt) = unit(name) {
			value *= pt;
			self.pos += name.len();
			true
		} else {
			self.pos = end;
			false
		};
		if !value.is_finite() {
			return Err(self.err(at, Fail::NotFinite.what()));
		}
		Ok(Value { value, dim })
	}

	/// `name(arg, …)` or a bare zero-argument `name`.
	fn call(&mut self) -> Result<Value, Error> {
		let at = self.pos;
		let name = self.ident(at);
		self.pos += name.len();
		let mut args = Args::NONE;
		if self.eat("(") {
			if !self.eat(")") {
				loop {
					args.push(self.ternary()?);
					if self.eat(",") {
						continue;
					}
					if self.eat(")") {
						break;
					}
					return Err(self.err(at, "unbalanced parentheses"));
				}
			}
			return apply(name, &args).map_err(|fail| self.err(at, fail.what()));
		}
		apply(name, &args).map_err(|fail| {
			self.err(at, match fail {
				Fail::Unknown => "unknown identifier",
				Fail::Arity => "expected `(` after function name",
				_ => fail.what(),
			})
		})
	}

	/// `l op r`, a failure reported at the operator `at`.
	fn binary(&self, at: usize, op: Op, l: Value, r: Value) -> Result<Value, Error> {
		binary(op, l, r).map_err(|fail| self.err(at, fail.what()))
	}
}

#[cfg(test)]
mod tests {
	use super::*;

	const CM: f64 = 72.27 / 2.54;

	/// Asserts `src` evaluates to `want` (within 1e-9) with unit flag `dim`.
	#[track_caller]
	fn check(src: &str, want: f64, dim: bool) {
		let got = eval(src).unwrap_or_else(|e| panic!("`{src}`: {e}"));
		assert!((got.value - want).abs() < 1e-9, "`{src}` = {}, want {want}", got.value);
		assert_eq!(got.dim, dim, "`{src}` dim");
	}

	/// Asserts `src` fails with `what`.
	#[track_caller]
	fn fails(src: &str, what: &str) {
		match eval(src) {
			Err(Error::Syntax { what: got, .. }) => assert_eq!(got, what, "`{src}`"),
			other => panic!("`{src}`: expected error `{what}`, got {other:?}"),
		}
	}

	#[test]
	fn precedence_and_associativity() {
		check("1+2*3", 7.0, false);
		check("(1+2)*3", 9.0, false);
		check("-2^2", -4.0, false);
		check("2^3^2", 512.0, false);
		check("2^-1", 0.5, false);
		check("10-4-3", 3.0, false);
		check("8/4/2", 1.0, false);
		check("1 ? 2 : 3", 2.0, false);
		check("0 ? 2 : 1 ? 3 : 4", 3.0, false);
		check("1 < 2 && 3 > 4 || 1", 1.0, false);
		check("!0 + !5", 1.0, false);
	}

	#[test]
	fn degree_trig() {
		check("sin(30)", 0.5, false);
		check("atan2(1,1)", 45.0, false);
		check("cos(pi r)", -1.0, false);
		check("cos((pi) r)", -1.0, false);
		check("asin(1)", 90.0, false);
		check("rad(180)", std::f64::consts::PI, false);
	}

	#[test]
	fn units() {
		check("1cm", CM, true);
		check("2*3mm", 6.0 * 72.27 / 25.4, true);
		check("4cm/2cm", 2.0, false);
		check("4cm/2", 2.0 * CM, true);
		check("1in-72.27pt", 0.0, true);
		check("1 cm + 1", CM + 1.0, true);
		check("abs(-1cm)", CM, true);
		check("sin(1cm) * 0", 0.0, false);
	}

	#[test]
	fn e_constant_unit_and_exponent() {
		check("e", std::f64::consts::E, false);
		check("2*e", 2.0 * std::f64::consts::E, false);
		check("2em", 20.0, true);
		check("3ex", 3.0 * 4.30554, true);
		check("1e3", 1000.0, false);
		check("1.5e-3", 0.0015, false);
		check(".5", 0.5, false);
		check("1.", 1.0, false);
	}

	#[test]
	fn groups_and_functions() {
		check("{1+2}*3", 9.0, false);
		check("max(1, 7, 3)", 7.0, false);
		check("min(4, -2, 9, 0)", -2.0, false);
		check("max(1cm, 2)", CM, true);
		check("4!", 24.0, false);
		check("3!+1", 7.0, false);
		check("3!=3", 0.0, false);
		check("factorial(5)", 120.0, false);
		check("mod(-7, 3)", -1.0, false);
		check("Mod(-7, 3)", 2.0, false);
		check("ifthenelse(0, 1, 2)", 2.0, false);
		check("veclen(3, 4)", 5.0, false);
		check("rnd + rand() + pi()", 0.5 + std::f64::consts::PI, false);
	}

	#[test]
	fn comparisons() {
		check("2 <= 2", 1.0, false);
		check("2 < 2", 0.0, false);
		check("3 >= 4", 0.0, false);
		check("1 == 1.0", 1.0, false);
		check("1 != 2", 1.0, false);
		check("greater(3, 2)", 1.0, false);
	}

	#[test]
	fn errors() {
		fails("foo(1)", "unknown function");
		fails("foo", "unknown identifier");
		fails("1+", "expected a number");
		fails("(1", "unbalanced parentheses");
		fails("{1", "unbalanced braces");
		fails("1 2", "unexpected input");
		fails("2cmx", "unexpected input");
		fails("1/0", "division by zero");
		fails("mod(1, 0)", "division by zero");
		fails("sin(1, 2)", "wrong number of arguments");
		fails("sqrt(-1)", "result is not a finite number");
		fails("", "expected a number");
		fails("sin", "expected `(` after function name");
	}
}
