//! The lexical tables of TeX math: control-word symbols with their atom
//! classes, large operators, operator names, accents, horizontal braces,
//! extensible arrows, `\not` negations, delimiters and the math alphabets
//! (`\mathbf`, `\mathbb`, …) mapped onto the Unicode mathematical
//! alphanumerics.

use crate::ast::{Class, Limits};

/// Declares a name-keyed table and its reverse lookup by codepoint (for
/// symbols typed directly as Unicode). Aliases share a codepoint; the reverse
/// lookup answers with the first entry.
macro_rules! table {
	(
		$(#[$by_name_doc:meta])* $by_name:ident,
		$(#[$by_char_doc:meta])* $by_char:ident,
		$value:ident { $($name:literal => $ch:literal $v:ident,)* }
	) => {
		$(#[$by_name_doc])*
		pub fn $by_name(name: &str) -> Option<(char, $value)> {
			match name {
				$($name => Some(($ch, $value::$v)),)*
				_ => None,
			}
		}

		$(#[$by_char_doc])*
		#[allow(unreachable_patterns, reason = "aliases share a codepoint; the first entry wins")]
		pub const fn $by_char(ch: char) -> Option<$value> {
			match ch {
				$($ch => Some($value::$v),)*
				_ => None,
			}
		}
	};
}

table! {
	/// The codepoint and class of a symbol control word (`alpha`, `le`,
	/// `to`, …).
	symbol,
	/// The class of a symbol typed directly (`≤`, `→`, `α`).
	symbol_class,
	Class {
		// Greek lowercase.
		"alpha" => 'α' Ord,
		"beta" => 'β' Ord,
		"gamma" => 'γ' Ord,
		"delta" => 'δ' Ord,
		"epsilon" => 'ϵ' Ord,
		"varepsilon" => 'ε' Ord,
		"zeta" => 'ζ' Ord,
		"eta" => 'η' Ord,
		"theta" => 'θ' Ord,
		"vartheta" => 'ϑ' Ord,
		"iota" => 'ι' Ord,
		"kappa" => 'κ' Ord,
		"varkappa" => 'ϰ' Ord,
		"lambda" => 'λ' Ord,
		"mu" => 'μ' Ord,
		"nu" => 'ν' Ord,
		"xi" => 'ξ' Ord,
		"omicron" => 'ο' Ord,
		"pi" => 'π' Ord,
		"varpi" => 'ϖ' Ord,
		"rho" => 'ρ' Ord,
		"varrho" => 'ϱ' Ord,
		"sigma" => 'σ' Ord,
		"varsigma" => 'ς' Ord,
		"tau" => 'τ' Ord,
		"upsilon" => 'υ' Ord,
		"phi" => 'ϕ' Ord,
		"varphi" => 'φ' Ord,
		"chi" => 'χ' Ord,
		"psi" => 'ψ' Ord,
		"omega" => 'ω' Ord,
		"digamma" => 'ϝ' Ord,
		// Greek uppercase.
		"Alpha" => 'Α' Ord,
		"Beta" => 'Β' Ord,
		"Gamma" => 'Γ' Ord,
		"Delta" => 'Δ' Ord,
		"Epsilon" => 'Ε' Ord,
		"Zeta" => 'Ζ' Ord,
		"Eta" => 'Η' Ord,
		"Theta" => 'Θ' Ord,
		"Iota" => 'Ι' Ord,
		"Kappa" => 'Κ' Ord,
		"Lambda" => 'Λ' Ord,
		"Mu" => 'Μ' Ord,
		"Nu" => 'Ν' Ord,
		"Xi" => 'Ξ' Ord,
		"Omicron" => 'Ο' Ord,
		"Pi" => 'Π' Ord,
		"Rho" => 'Ρ' Ord,
		"Sigma" => 'Σ' Ord,
		"Tau" => 'Τ' Ord,
		"Upsilon" => 'Υ' Ord,
		"Phi" => 'Φ' Ord,
		"Chi" => 'Χ' Ord,
		"Psi" => 'Ψ' Ord,
		"Omega" => 'Ω' Ord,
		// Italic uppercase Greek (amsmath `\varGamma`).
		"varGamma" => '𝛤' Ord,
		"varDelta" => '𝛥' Ord,
		"varTheta" => '𝛩' Ord,
		"varLambda" => '𝛬' Ord,
		"varXi" => '𝛯' Ord,
		"varPi" => '𝛱' Ord,
		"varSigma" => '𝛴' Ord,
		"varUpsilon" => '𝛶' Ord,
		"varPhi" => '𝛷' Ord,
		"varPsi" => '𝛹' Ord,
		"varOmega" => '𝛺' Ord,
		// Binary operators.
		"pm" => '±' Bin,
		"mp" => '∓' Bin,
		"times" => '×' Bin,
		"div" => '÷' Bin,
		"ast" => '∗' Bin,
		"*" => '∗' Bin,
		"star" => '⋆' Bin,
		"circ" => '∘' Bin,
		"bullet" => '∙' Bin,
		"cdot" => '⋅' Bin,
		"centerdot" => '·' Bin,
		"cap" => '∩' Bin,
		"cup" => '∪' Bin,
		"Cap" => '⋒' Bin,
		"doublecap" => '⋒' Bin,
		"Cup" => '⋓' Bin,
		"doublecup" => '⋓' Bin,
		"uplus" => '⊎' Bin,
		"sqcap" => '⊓' Bin,
		"sqcup" => '⊔' Bin,
		"vee" => '∨' Bin,
		"lor" => '∨' Bin,
		"wedge" => '∧' Bin,
		"land" => '∧' Bin,
		"setminus" => '∖' Bin,
		"smallsetminus" => '∖' Bin,
		"wr" => '≀' Bin,
		"amalg" => '⨿' Bin,
		"diamond" => '⋄' Bin,
		"bigcirc" => '◯' Bin,
		"bigtriangleup" => '△' Bin,
		"bigtriangledown" => '▽' Bin,
		"triangleleft" => '◁' Bin,
		"triangleright" => '▷' Bin,
		"lhd" => '⊲' Bin,
		"rhd" => '⊳' Bin,
		"unlhd" => '⊴' Bin,
		"unrhd" => '⊵' Bin,
		"oplus" => '⊕' Bin,
		"ominus" => '⊖' Bin,
		"otimes" => '⊗' Bin,
		"oslash" => '⊘' Bin,
		"odot" => '⊙' Bin,
		"dagger" => '†' Bin,
		"ddagger" => '‡' Bin,
		"boxplus" => '⊞' Bin,
		"boxminus" => '⊟' Bin,
		"boxtimes" => '⊠' Bin,
		"boxdot" => '⊡' Bin,
		"ltimes" => '⋉' Bin,
		"rtimes" => '⋊' Bin,
		"leftthreetimes" => '⋋' Bin,
		"rightthreetimes" => '⋌' Bin,
		"curlyvee" => '⋎' Bin,
		"curlywedge" => '⋏' Bin,
		"barwedge" => '⊼' Bin,
		"veebar" => '⊻' Bin,
		"doublebarwedge" => '⩞' Bin,
		"intercal" => '⊺' Bin,
		"circledast" => '⊛' Bin,
		"circledcirc" => '⊚' Bin,
		"circleddash" => '⊝' Bin,
		"divideontimes" => '⋇' Bin,
		"dotplus" => '∔' Bin,
		// Relations.
		"leq" => '≤' Rel,
		"le" => '≤' Rel,
		"geq" => '≥' Rel,
		"ge" => '≥' Rel,
		"ll" => '≪' Rel,
		"gg" => '≫' Rel,
		"lll" => '⋘' Rel,
		"ggg" => '⋙' Rel,
		"neq" => '≠' Rel,
		"ne" => '≠' Rel,
		"equiv" => '≡' Rel,
		"doteq" => '≐' Rel,
		"doteqdot" => '≑' Rel,
		"Doteq" => '≑' Rel,
		"sim" => '∼' Rel,
		"thicksim" => '∼' Rel,
		"backsim" => '∽' Rel,
		"simeq" => '≃' Rel,
		"backsimeq" => '⋍' Rel,
		"eqsim" => '≂' Rel,
		"approx" => '≈' Rel,
		"thickapprox" => '≈' Rel,
		"approxeq" => '≊' Rel,
		"cong" => '≅' Rel,
		"propto" => '∝' Rel,
		"varpropto" => '∝' Rel,
		"asymp" => '≍' Rel,
		"bumpeq" => '≏' Rel,
		"Bumpeq" => '≎' Rel,
		"prec" => '≺' Rel,
		"succ" => '≻' Rel,
		"preceq" => '⪯' Rel,
		"succeq" => '⪰' Rel,
		"preccurlyeq" => '≼' Rel,
		"succcurlyeq" => '≽' Rel,
		"subset" => '⊂' Rel,
		"supset" => '⊃' Rel,
		"subseteq" => '⊆' Rel,
		"supseteq" => '⊇' Rel,
		"subsetneq" => '⊊' Rel,
		"varsubsetneq" => '⊊' Rel,
		"supsetneq" => '⊋' Rel,
		"varsupsetneq" => '⊋' Rel,
		"Subset" => '⋐' Rel,
		"Supset" => '⋑' Rel,
		"subseteqq" => '⫅' Rel,
		"supseteqq" => '⫆' Rel,
		"subsetneqq" => '⫋' Rel,
		"supsetneqq" => '⫌' Rel,
		"sqsubset" => '⊏' Rel,
		"sqsupset" => '⊐' Rel,
		"sqsubseteq" => '⊑' Rel,
		"sqsupseteq" => '⊒' Rel,
		"in" => '∈' Rel,
		"ni" => '∋' Rel,
		"owns" => '∋' Rel,
		"notin" => '∉' Rel,
		"mid" => '∣' Rel,
		"shortmid" => '∣' Rel,
		"nmid" => '∤' Rel,
		"nshortmid" => '∤' Rel,
		"parallel" => '∥' Rel,
		"shortparallel" => '∥' Rel,
		"nparallel" => '∦' Rel,
		"nshortparallel" => '∦' Rel,
		"perp" => '⊥' Rel,
		"vdash" => '⊢' Rel,
		"dashv" => '⊣' Rel,
		"models" => '⊨' Rel,
		"vDash" => '⊨' Rel,
		"Vdash" => '⊩' Rel,
		"Vvdash" => '⊪' Rel,
		"nvdash" => '⊬' Rel,
		"nvDash" => '⊭' Rel,
		"nVdash" => '⊮' Rel,
		"nVDash" => '⊯' Rel,
		"bowtie" => '⋈' Rel,
		"Join" => '⋈' Rel,
		"smile" => '⌣' Rel,
		"frown" => '⌢' Rel,
		"between" => '≬' Rel,
		"pitchfork" => '⋔' Rel,
		"lessgtr" => '≶' Rel,
		"gtrless" => '≷' Rel,
		"lesseqgtr" => '⋚' Rel,
		"gtreqless" => '⋛' Rel,
		"leqslant" => '⩽' Rel,
		"geqslant" => '⩾' Rel,
		"lesssim" => '≲' Rel,
		"gtrsim" => '≳' Rel,
		"lessapprox" => '⪅' Rel,
		"gtrapprox" => '⪆' Rel,
		"leqq" => '≦' Rel,
		"geqq" => '≧' Rel,
		"lneq" => '⪇' Rel,
		"gneq" => '⪈' Rel,
		"lneqq" => '≨' Rel,
		"gneqq" => '≩' Rel,
		"lnsim" => '⋦' Rel,
		"gnsim" => '⋧' Rel,
		"nleq" => '≰' Rel,
		"ngeq" => '≱' Rel,
		"nless" => '≮' Rel,
		"ngtr" => '≯' Rel,
		"nprec" => '⊀' Rel,
		"nsucc" => '⊁' Rel,
		"npreceq" => '⋠' Rel,
		"nsucceq" => '⋡' Rel,
		"precneqq" => '⪵' Rel,
		"succneqq" => '⪶' Rel,
		"precnsim" => '⋨' Rel,
		"succnsim" => '⋩' Rel,
		"nsubseteq" => '⊈' Rel,
		"nsupseteq" => '⊉' Rel,
		"nsim" => '≁' Rel,
		"ncong" => '≇' Rel,
		"triangleq" => '≜' Rel,
		"coloneqq" => '≔' Rel,
		"eqqcolon" => '≕' Rel,
		"risingdotseq" => '≓' Rel,
		"fallingdotseq" => '≒' Rel,
		"circeq" => '≗' Rel,
		"eqcirc" => '≖' Rel,
		"precsim" => '≾' Rel,
		"succsim" => '≿' Rel,
		"precapprox" => '⪷' Rel,
		"succapprox" => '⪸' Rel,
		"curlyeqprec" => '⋞' Rel,
		"curlyeqsucc" => '⋟' Rel,
		"vartriangleleft" => '⊲' Rel,
		"vartriangleright" => '⊳' Rel,
		"trianglelefteq" => '⊴' Rel,
		"trianglerighteq" => '⊵' Rel,
		"ntriangleleft" => '⋪' Rel,
		"ntriangleright" => '⋫' Rel,
		"ntrianglelefteq" => '⋬' Rel,
		"ntrianglerighteq" => '⋭' Rel,
		"vartriangle" => '△' Rel,
		// Latin Modern Math lacks the small triangles and `϶`.
		"blacktriangleleft" => '◀' Rel,
		"blacktriangleright" => '▶' Rel,
		"backepsilon" => '∍' Rel,
		"therefore" => '∴' Rel,
		"because" => '∵' Rel,
		// Arrows.
		"leftarrow" => '←' Rel,
		"gets" => '←' Rel,
		"rightarrow" => '→' Rel,
		"to" => '→' Rel,
		"leftrightarrow" => '↔' Rel,
		"Leftarrow" => '⇐' Rel,
		"Rightarrow" => '⇒' Rel,
		"Leftrightarrow" => '⇔' Rel,
		"uparrow" => '↑' Rel,
		"downarrow" => '↓' Rel,
		"updownarrow" => '↕' Rel,
		"Uparrow" => '⇑' Rel,
		"Downarrow" => '⇓' Rel,
		"Updownarrow" => '⇕' Rel,
		"mapsto" => '↦' Rel,
		"longmapsto" => '⟼' Rel,
		"hookleftarrow" => '↩' Rel,
		"hookrightarrow" => '↪' Rel,
		"leftharpoonup" => '↼' Rel,
		"rightharpoonup" => '⇀' Rel,
		"leftharpoondown" => '↽' Rel,
		"rightharpoondown" => '⇁' Rel,
		"upharpoonleft" => '↿' Rel,
		"upharpoonright" => '↾' Rel,
		"restriction" => '↾' Rel,
		"downharpoonleft" => '⇃' Rel,
		"downharpoonright" => '⇂' Rel,
		"rightleftharpoons" => '⇌' Rel,
		"leftrightharpoons" => '⇋' Rel,
		"longleftarrow" => '⟵' Rel,
		"longrightarrow" => '⟶' Rel,
		"longleftrightarrow" => '⟷' Rel,
		"Longleftarrow" => '⟸' Rel,
		"Longrightarrow" => '⟹' Rel,
		"Longleftrightarrow" => '⟺' Rel,
		"nearrow" => '↗' Rel,
		"searrow" => '↘' Rel,
		"swarrow" => '↙' Rel,
		"nwarrow" => '↖' Rel,
		"nleftarrow" => '↚' Rel,
		"nrightarrow" => '↛' Rel,
		"nleftrightarrow" => '↮' Rel,
		"nLeftarrow" => '⇍' Rel,
		"nRightarrow" => '⇏' Rel,
		"nLeftrightarrow" => '⇎' Rel,
		"leadsto" => '⇝' Rel,
		"rightsquigarrow" => '⇝' Rel,
		"leftrightsquigarrow" => '↭' Rel,
		"twoheadrightarrow" => '↠' Rel,
		"twoheadleftarrow" => '↞' Rel,
		"rightleftarrows" => '⇄' Rel,
		"leftrightarrows" => '⇆' Rel,
		"leftleftarrows" => '⇇' Rel,
		"rightrightarrows" => '⇉' Rel,
		"upuparrows" => '⇈' Rel,
		"downdownarrows" => '⇊' Rel,
		"circlearrowleft" => '↺' Rel,
		"circlearrowright" => '↻' Rel,
		"curvearrowleft" => '↶' Rel,
		"curvearrowright" => '↷' Rel,
		"dashleftarrow" => '⇠' Rel,
		"dashrightarrow" => '⇢' Rel,
		"Lleftarrow" => '⇚' Rel,
		"Rrightarrow" => '⇛' Rel,
		"leftarrowtail" => '↢' Rel,
		"rightarrowtail" => '↣' Rel,
		"looparrowleft" => '↫' Rel,
		"looparrowright" => '↬' Rel,
		"Lsh" => '↰' Rel,
		"Rsh" => '↱' Rel,
		"multimap" => '⊸' Rel,
		// Miscellaneous ordinary symbols.
		"infty" => '∞' Ord,
		"partial" => '∂' Ord,
		"nabla" => '∇' Ord,
		"forall" => '∀' Ord,
		"exists" => '∃' Ord,
		"nexists" => '∄' Ord,
		"emptyset" => '∅' Ord,
		"varnothing" => '∅' Ord,
		"neg" => '¬' Ord,
		"lnot" => '¬' Ord,
		"top" => '⊤' Ord,
		"bot" => '⊥' Ord,
		"angle" => '∠' Ord,
		"measuredangle" => '∡' Ord,
		"sphericalangle" => '∢' Ord,
		"aleph" => 'ℵ' Ord,
		"beth" => 'ℶ' Ord,
		"gimel" => 'ℷ' Ord,
		"daleth" => 'ℸ' Ord,
		"hbar" => 'ℏ' Ord,
		"hslash" => 'ℏ' Ord,
		"ell" => 'ℓ' Ord,
		"imath" => 'ı' Ord,
		"jmath" => 'ȷ' Ord,
		"wp" => '℘' Ord,
		"Re" => 'ℜ' Ord,
		"Im" => 'ℑ' Ord,
		"mho" => '℧' Ord,
		"Finv" => 'Ⅎ' Ord,
		"Game" => '⅁' Ord,
		"Bbbk" => '𝕜' Ord,
		"complement" => '∁' Ord,
		"circledS" => 'Ⓢ' Ord,
		"eth" => 'ð' Ord,
		"surd" => '√' Ord,
		"flat" => '♭' Ord,
		"natural" => '♮' Ord,
		"sharp" => '♯' Ord,
		"clubsuit" => '♣' Ord,
		"diamondsuit" => '♢' Ord,
		"heartsuit" => '♡' Ord,
		"spadesuit" => '♠' Ord,
		"clubs" => '♣' Ord,
		"diamonds" => '♢' Ord,
		"hearts" => '♡' Ord,
		"spades" => '♠' Ord,
		"checkmark" => '✓' Ord,
		"maltese" => '✠' Ord,
		"bigstar" => '★' Ord,
		"dag" => '†' Ord,
		"ddag" => '‡' Ord,
		"S" => '§' Ord,
		"P" => '¶' Ord,
		"copyright" => '©' Ord,
		"circledR" => '®' Ord,
		"pounds" => '£' Ord,
		"yen" => '¥' Ord,
		"euro" => '€' Ord,
		"degree" => '°' Ord,
		"prime" => '′' Ord,
		"backprime" => '‵' Ord,
		"square" => '□' Ord,
		"Box" => '□' Ord,
		"blacksquare" => '■' Ord,
		// As KaTeX draws it: Latin Modern Math has no `◇`.
		"Diamond" => '◊' Ord,
		"lozenge" => '◊' Ord,
		"blacklozenge" => '⧫' Ord,
		"triangle" => '△' Ord,
		"triangledown" => '▽' Ord,
		"blacktriangle" => '▲' Ord,
		"blacktriangledown" => '▼' Ord,
		"diagup" => '╱' Ord,
		"diagdown" => '╲' Ord,
		// Punctuation.
		"colon" => ':' Punct,
		"semicolon" => ';' Punct,
		"ldotp" => '.' Punct,
		"cdotp" => '·' Punct,
		// Dots.
		"ldots" => '…' Inner,
		"dots" => '…' Inner,
		"hdots" => '…' Inner,
		"mathellipsis" => '…' Inner,
		"dotsc" => '…' Inner,
		"dotso" => '…' Inner,
		"cdots" => '⋯' Inner,
		"dotsb" => '⋯' Inner,
		"dotsm" => '⋯' Inner,
		"dotsi" => '⋯' Inner,
		"ddots" => '⋱' Inner,
		"iddots" => '⋰' Inner,
		"adots" => '⋰' Inner,
		"vdots" => '⋮' Ord,
		// Delimiters.
		"langle" => '⟨' Open,
		"rangle" => '⟩' Close,
		"lceil" => '⌈' Open,
		"rceil" => '⌉' Close,
		"lfloor" => '⌊' Open,
		"rfloor" => '⌋' Close,
		"lbrace" => '{' Open,
		"rbrace" => '}' Close,
		"lbrack" => '[' Open,
		"rbrack" => ']' Close,
		"llbracket" => '⟦' Open,
		"rrbracket" => '⟧' Close,
		"lvert" => '|' Open,
		"rvert" => '|' Close,
		"lVert" => '‖' Open,
		"rVert" => '‖' Close,
		"vert" => '|' Ord,
		"Vert" => '‖' Ord,
		"backslash" => '\\' Ord,
		"slash" => '/' Ord,
		"ulcorner" => '⌜' Open,
		"urcorner" => '⌝' Close,
		"llcorner" => '⌞' Open,
		"lrcorner" => '⌟' Close,
		"lmoustache" => '⎰' Open,
		"rmoustache" => '⎱' Close,
		"lgroup" => '⟮' Open,
		"rgroup" => '⟯' Close,
		"bracevert" => '⎪' Ord,
		// Letterlike shortcuts.
		"Reals" => 'ℝ' Ord,
		"reals" => 'ℝ' Ord,
		"Complex" => 'ℂ' Ord,
		"Natural" => 'ℕ' Ord,
		"N" => 'ℕ' Ord,
		"Z" => 'ℤ' Ord,
		"Integer" => 'ℤ' Ord,
		"Rational" => 'ℚ' Ord,
		// Relations and operators without a plain-LaTeX name elsewhere.
		"gtrdot" => '⋗' Bin,
		"lessdot" => '⋖' Bin,
		"llless" => '⋘' Rel,
		"gggtr" => '⋙' Rel,
		"eqslantless" => '⪕' Rel,
		"eqslantgtr" => '⪖' Rel,
		"lesseqqgtr" => '⪋' Rel,
		"gtreqqless" => '⪌' Rel,
		"lnapprox" => '⪉' Rel,
		"gnapprox" => '⪊' Rel,
		"lvertneqq" => '≨' Rel,
		"gvertneqq" => '≩' Rel,
		"smallfrown" => '⌢' Rel,
		"smallsmile" => '⌣' Rel,
		"notni" => '∌' Rel,
		"mapsfrom" => '↤' Rel,
		"origof" => '⊶' Rel,
		"imageof" => '⊷' Rel,
		"dblcolon" => '∷' Rel,
		"coloncolon" => '∷' Rel,
		"vcentcolon" => '∶' Rel,
		"ratio" => '∶' Rel,
		"colonequals" => '≔' Rel,
		"equalscolon" => '≕' Rel,
		"And" => '&' Ord,
		"mathsterling" => '£' Ord,
		// KaTeX's HTML-entity-style aliases.
		"lt" => '<' Rel,
		"gt" => '>' Rel,
		"lang" => '⟨' Open,
		"rang" => '⟩' Close,
		"lparen" => '(' Open,
		"rparen" => ')' Close,
		"larr" => '←' Rel,
		"rarr" => '→' Rel,
		"harr" => '↔' Rel,
		"lrarr" => '↔' Rel,
		"uarr" => '↑' Rel,
		"darr" => '↓' Rel,
		"lArr" => '⇐' Rel,
		"Larr" => '⇐' Rel,
		"rArr" => '⇒' Rel,
		"Rarr" => '⇒' Rel,
		"hArr" => '⇔' Rel,
		"Harr" => '⇔' Rel,
		"lrArr" => '⇔' Rel,
		"Lrarr" => '⇔' Rel,
		"uArr" => '⇑' Rel,
		"Uarr" => '⇑' Rel,
		"dArr" => '⇓' Rel,
		"Darr" => '⇓' Rel,
		"isin" => '∈' Rel,
		"sub" => '⊂' Rel,
		"sube" => '⊆' Rel,
		"supe" => '⊇' Rel,
		"plusmn" => '±' Bin,
		"sdot" => '⋅' Bin,
		"bull" => '∙' Bin,
		"Dagger" => '‡' Bin,
		"exist" => '∃' Ord,
		"empty" => '∅' Ord,
		"infin" => '∞' Ord,
		"alef" => 'ℵ' Ord,
		"alefsym" => 'ℵ' Ord,
		"thetasym" => 'ϑ' Ord,
		"weierp" => '℘' Ord,
		"real" => 'ℜ' Ord,
		"image" => 'ℑ' Ord,
		"sect" => '§' Ord,
		"R" => 'ℝ' Ord,
		"cnums" => 'ℂ' Ord,
		"natnums" => 'ℕ' Ord,
	}
}

table! {
	/// The codepoint and default [`Limits`] of a large-operator control word
	/// (`sum`, `int`, …).
	big_operator,
	/// The default [`Limits`] of a large operator typed directly (`∑`).
	big_operator_limits,
	Limits {
		"sum" => '∑' Display,
		"prod" => '∏' Display,
		"coprod" => '∐' Display,
		"bigcap" => '⋂' Display,
		"bigcup" => '⋃' Display,
		"bigsqcap" => '⨅' Display,
		"bigsqcup" => '⨆' Display,
		"bigvee" => '⋁' Display,
		"bigwedge" => '⋀' Display,
		"bigodot" => '⨀' Display,
		"bigoplus" => '⨁' Display,
		"bigotimes" => '⨂' Display,
		"biguplus" => '⨄' Display,
		"intop" => '∫' Display,
		"int" => '∫' Never,
		"smallint" => '∫' Never,
		"iint" => '∬' Never,
		"iiint" => '∭' Never,
		"iiiint" => '⨌' Never,
		"oint" => '∮' Never,
		"oiint" => '∯' Never,
		"oiiint" => '∰' Never,
		"varointclockwise" => '∲' Never,
		"ointctrclockwise" => '∳' Never,
	}
}

/// The upright name and [`Limits`] of an operator-name control word
/// (`sin`, `lim`, `argmax`, …): the control word itself, or a spaced
/// spelling for compound names.
pub fn function(name: &str) -> Option<(&str, Limits)> {
	use Limits::*;
	Some(match name {
		"sin" | "cos" | "tan" | "cot" | "sec" | "csc" | "sinh" | "cosh" | "tanh" | "coth"
		| "arcsin" | "arccos" | "arctan" | "arccot" | "arcsec" | "arccsc" | "sech" | "csch"
		| "ln" | "log" | "lg" | "exp" | "dim" | "ker" | "hom" | "arg" | "deg" | "lcm" | "sgn"
		| "tr" | "rank" | "diag" | "var" | "cov" | "median" => (name, Never),
		// Russian-school names, as KaTeX spells them.
		"cosec" | "arcctg" | "arctg" | "ch" | "cotg" | "cth" | "ctg" | "sh" | "tg" | "th" => {
			(name, Never)
		},
		"lim" | "max" | "min" | "sup" | "inf" | "det" | "gcd" | "Pr" | "plim" => (name, Display),
		"limsup" => ("lim sup", Display),
		"liminf" => ("lim inf", Display),
		"injlim" => ("inj lim", Display),
		"projlim" => ("proj lim", Display),
		"argmax" => ("arg max", Display),
		"argmin" => ("arg min", Display),
		_ => return None,
	})
}

/// The character a text-mode symbol command stands for (`\ss`, `\S`,
/// `\textdegree`, `\ldots`, …).
pub fn text_symbol(name: &str) -> Option<char> {
	Some(match name {
		"i" => 'ı',
		"j" => 'ȷ',
		"ss" => 'ß',
		"o" => 'ø',
		"O" => 'Ø',
		"ae" => 'æ',
		"AE" => 'Æ',
		"oe" => 'œ',
		"OE" => 'Œ',
		"aa" => 'å',
		"AA" => 'Å',
		"l" => 'ł',
		"L" => 'Ł',
		"S" | "sect" => '§',
		"P" => '¶',
		"dag" | "textdagger" => '†',
		"ddag" | "textdaggerdbl" => '‡',
		"copyright" | "textcopyright" => '©',
		"textregistered" | "circledR" => '®',
		"pounds" | "textsterling" => '£',
		"yen" => '¥',
		"euro" | "texteuro" => '€',
		"degree" | "textdegree" => '°',
		"checkmark" => '✓',
		"maltese" => '✠',
		"textasteriskcentered" => '∗',
		"textdollar" => '$',
		"textunderscore" => '_',
		"textendash" => '–',
		"textemdash" => '—',
		"textasciitilde" => '~',
		"textasciicircum" => '^',
		"textquoteleft" | "lq" => '‘',
		"textquoteright" | "rq" => '’',
		"textquotedblleft" => '“',
		"textquotedblright" => '”',
		"textless" => '<',
		"textgreater" => '>',
		"textbar" => '|',
		"textbardbl" => '‖',
		"textbraceleft" => '{',
		"textbraceright" => '}',
		"textbullet" => '•',
		"ldots" | "dots" | "textellipsis" => '…',
		"vdots" => '⋮',
		_ => return None,
	})
}

/// The combining mark a text-mode accent command puts on its argument
/// (`\'` acute, `\"` diaeresis, `\v` caron, …).
pub fn text_accent(name: &str) -> Option<char> {
	Some(match name {
		"`" => '\u{300}',
		"'" => '\u{301}',
		"^" => '\u{302}',
		"~" => '\u{303}',
		"=" => '\u{304}',
		"u" => '\u{306}',
		"." => '\u{307}',
		"\"" => '\u{308}',
		"r" => '\u{30a}',
		"H" => '\u{30b}',
		"v" => '\u{30c}',
		"c" => '\u{327}',
		"k" => '\u{328}',
		_ => return None,
	})
}

/// How an accent command draws.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Accent {
	/// The spacing (non-combining) accent codepoint where one exists.
	pub ch:       char,
	/// Stretches over the whole body.
	pub stretchy: bool,
	/// Sits below the body.
	pub under:    bool,
}

/// The accent drawn by an accent command (`hat`, `widetilde`, `vec`, …).
pub fn accent(name: &str) -> Option<Accent> {
	let (ch, stretchy, under) = match name {
		"hat" => ('ˆ', false, false),
		"widehat" => ('ˆ', true, false),
		"check" => ('ˇ', false, false),
		"widecheck" => ('ˇ', true, false),
		"tilde" => ('˜', false, false),
		"widetilde" => ('˜', true, false),
		"utilde" => ('˜', true, true),
		"acute" => ('´', false, false),
		"grave" => ('`', false, false),
		"dot" => ('˙', false, false),
		"ddot" => ('¨', false, false),
		// No spacing forms exist for three and four dots.
		"dddot" => ('\u{20db}', false, false),
		"ddddot" => ('\u{20dc}', false, false),
		"breve" => ('˘', false, false),
		"bar" => ('¯', false, false),
		"mathring" => ('˚', false, false),
		// The arrow accent has no spacing form either.
		"vec" => ('\u{20d7}', false, false),
		"overrightarrow" => ('→', true, false),
		"overleftarrow" => ('←', true, false),
		"overleftrightarrow" => ('↔', true, false),
		"Overrightarrow" => ('⇒', true, false),
		"underrightarrow" => ('→', true, true),
		"underleftarrow" => ('←', true, true),
		"underleftrightarrow" => ('↔', true, true),
		"overleftharpoon" => ('↼', true, false),
		"overrightharpoon" => ('⇀', true, false),
		_ => return None,
	};
	Some(Accent { ch, stretchy, under })
}

/// A horizontal brace command (`overbrace`, `underbracket`, …): its glyph
/// and whether it goes above the body.
pub fn brace(name: &str) -> Option<(char, Placement)> {
	Some(match name {
		"overbrace" => ('⏞', Placement::Over),
		"underbrace" => ('⏟', Placement::Under),
		"overbracket" => ('⎴', Placement::Over),
		"underbracket" => ('⎵', Placement::Under),
		"overparen" => ('⏜', Placement::Over),
		"underparen" => ('⏝', Placement::Under),
		_ => return None,
	})
}

/// Above or below a body.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Placement {
	/// Above.
	Over,
	/// Below.
	Under,
}

/// The arrow of an extensible-arrow command (`xrightarrow`, …).
pub fn extensible_arrow(name: &str) -> Option<char> {
	Some(match name {
		"xleftarrow" => '←',
		"xrightarrow" => '→',
		"xleftrightarrow" => '↔',
		"xLeftarrow" => '⇐',
		"xRightarrow" => '⇒',
		"xLeftrightarrow" => '⇔',
		"xhookleftarrow" => '↩',
		"xhookrightarrow" => '↪',
		"xtwoheadleftarrow" => '↞',
		"xtwoheadrightarrow" => '↠',
		"xmapsto" => '↦',
		"xrightharpoonup" => '⇀',
		"xrightharpoondown" => '⇁',
		"xleftharpoonup" => '↼',
		"xleftharpoondown" => '↽',
		"xrightleftharpoons" => '⇌',
		"xleftrightharpoons" => '⇋',
		"xlongequal" => '=',
		_ => return None,
	})
}

/// The precomposed negation of a symbol for `\not` (`=` → `≠`, `∈` → `∉`).
pub const fn negation(ch: char) -> Option<char> {
	Some(match ch {
		'=' => '≠',
		'<' => '≮',
		'>' => '≯',
		'∈' => '∉',
		'∋' => '∌',
		'⊂' => '⊄',
		'⊃' => '⊅',
		'⊆' => '⊈',
		'⊇' => '⊉',
		'≡' => '≢',
		'∃' => '∄',
		'≤' => '≰',
		'≥' => '≱',
		'≈' => '≉',
		'≅' => '≇',
		'∼' => '≁',
		'≃' => '≄',
		'≍' => '≭',
		'∣' => '∤',
		'∥' => '∦',
		'≺' => '⊀',
		'≻' => '⊁',
		'≼' => '⋠',
		'≽' => '⋡',
		'⊑' => '⋢',
		'⊒' => '⋣',
		'≲' => '≴',
		'≳' => '≵',
		'≶' => '≸',
		'≷' => '≹',
		'⊢' => '⊬',
		'⊨' => '⊭',
		'⊩' => '⊮',
		'⊫' => '⊯',
		'⊲' => '⋪',
		'⊳' => '⋫',
		'⊴' => '⋬',
		'⊵' => '⋭',
		'←' => '↚',
		'→' => '↛',
		'↔' => '↮',
		'⇐' => '⇍',
		'⇒' => '⇏',
		'⇔' => '⇎',
		_ => return None,
	})
}

/// The delimiter a token names after `\left`, `\right`, `\middle` or
/// `\big` (`(`, `<`, `\{`, `\langle`); `None` when the token is no
/// delimiter (the null delimiter `.` included).
pub fn delimiter(token: &str) -> Option<char> {
	let ch = match token {
		"<" | "\\lt" => '⟨',
		">" | "\\gt" => '⟩',
		"\\{" => '{',
		"\\}" => '}',
		"\\|" => '‖',
		_ => {
			if let Some(name) = token.strip_prefix('\\') {
				symbol(name)?.0
			} else {
				let mut chars = token.chars();
				let ch = chars.next()?;
				if chars.next().is_some() {
					return None;
				}
				ch
			}
		},
	};
	is_delimiter(ch).then_some(ch)
}

/// Whether `ch` can follow `\left`, `\right`, `\middle` or `\big`.
const fn is_delimiter(ch: char) -> bool {
	matches!(
		ch,
		'(' | ')'
			| '['
			| ']'
			| '{'
			| '}'
			| '|'
			| '‖'
			| '⟨'
			| '⟩'
			| '⌈'
			| '⌉'
			| '⌊'
			| '⌋'
			| '⟦'
			| '⟧'
			| '⟮'
			| '⟯'
			| '⎰'
			| '⎱'
			| '⌜'
			| '⌝'
			| '⌞'
			| '⌟'
			| '/'
			| '\\'
			| '↑'
			| '↓'
			| '↕'
			| '⇑'
			| '⇓'
			| '⇕'
			| '∣'
			| '∥'
			| '⎪'
	)
}

/// A math alphabet: how letters, digits and Greek are drawn.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Alphabet {
	/// TeX's default: italic Latin and lowercase Greek, upright digits and
	/// uppercase Greek.
	Math,
	/// `\mathrm`: everything upright.
	Roman,
	/// `\mathit`: italic letters, upright digits.
	Italic,
	/// `\mathbf`: bold upright.
	Bold,
	/// `\boldsymbol`, `\bm`: bold with the default slant.
	BoldSymbol,
	/// `\mathbfit`: bold italic letters.
	BoldItalic,
	/// `\mathcal`, `\mathscr`.
	Script,
	/// `\mathbfscr`.
	BoldScript,
	/// `\mathfrak`.
	Fraktur,
	/// `\mathbffrak`.
	BoldFraktur,
	/// `\mathbb`.
	DoubleStruck,
	/// `\mathsf`.
	Sans,
	/// `\mathsfbf`.
	SansBold,
	/// `\mathsfit`.
	SansItalic,
	/// `\mathsfbfit`.
	SansBoldItalic,
	/// `\mathtt`.
	Mono,
}

/// The alphabet selected by a math font command (`mathbf`, `mathbb`, …).
pub fn alphabet(name: &str) -> Option<Alphabet> {
	use Alphabet::*;
	Some(match name {
		"mathnormal" => Math,
		"mathrm" | "mathup" => Roman,
		"mathit" => Italic,
		"mathbf" | "bold" => Bold,
		"boldsymbol" | "bm" | "pmb" => BoldSymbol,
		"mathbfit" => BoldItalic,
		"mathcal" | "mathscr" => Script,
		"mathbfscr" | "mathbfcal" => BoldScript,
		"mathfrak" | "frak" => Fraktur,
		"mathbffrak" | "mathfrakbold" => BoldFraktur,
		"mathbb" | "Bbb" | "mathds" | "mathbbm" => DoubleStruck,
		"mathsf" => Sans,
		"mathsfbf" | "mathbfsf" => SansBold,
		"mathsfit" => SansItalic,
		"mathsfbfit" | "mathbfsfit" => SansBoldItalic,
		"mathtt" => Mono,
		_ => return None,
	})
}

/// The alphabet selected by an old-style font declaration (`\rm`, `\bf`,
/// …) for the rest of its group.
pub fn alphabet_declaration(name: &str) -> Option<Alphabet> {
	use Alphabet::*;
	Some(match name {
		"rm" => Roman,
		"it" => Italic,
		"bf" => Bold,
		"cal" => Script,
		"sf" => Sans,
		"tt" => Mono,
		_ => return None,
	})
}

/// Codepoints of the `Α` and `α` of one Unicode math Greek alphabet.
struct GreekPlane {
	upper: u32,
	lower: u32,
}

const BOLD_DIGITS: u32 = 0x1d7ce;
const DOUBLE_STRUCK_DIGITS: u32 = 0x1d7d8;
const SANS_DIGITS: u32 = 0x1d7e2;
const SANS_BOLD_DIGITS: u32 = 0x1d7ec;
const MONO_DIGITS: u32 = 0x1d7f6;

const GREEK_BOLD: GreekPlane = GreekPlane { upper: 0x1d6a8, lower: 0x1d6c2 };
const GREEK_ITALIC: GreekPlane = GreekPlane { upper: 0x1d6e2, lower: 0x1d6fc };
const GREEK_BOLD_ITALIC: GreekPlane = GreekPlane { upper: 0x1d71c, lower: 0x1d736 };
const GREEK_SANS_BOLD: GreekPlane = GreekPlane { upper: 0x1d756, lower: 0x1d770 };
const GREEK_SANS_BOLD_ITALIC: GreekPlane = GreekPlane { upper: 0x1d790, lower: 0x1d7aa };

/// Letter case of a Greek letter.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
	Upper,
	Lower,
}

impl Alphabet {
	/// Draws `ch` in this alphabet: Latin letters, digits and Greek letters
	/// move to their Unicode math alphanumeric (or Letterlike "hole")
	/// codepoint, everything else is unchanged.
	pub fn apply(self, ch: char) -> char {
		match ch {
			'A'..='Z' | 'a'..='z' => self.latin(ch),
			'0'..='9' => self.digit(ch),
			'ı' | 'ȷ' => self.dotless(ch),
			_ => greek_index(ch).map_or(ch, |(case, index)| self.greek(ch, case, index)),
		}
	}

	fn latin(self, ch: char) -> char {
		use Alphabet::*;
		// Codepoints of `A` and `a` in each Unicode math alphabet.
		let (upper, lower) = match self {
			Roman => return ch,
			Math | Italic => (0x1d434, 0x1d44e),
			Bold => (0x1d400, 0x1d41a),
			BoldSymbol | BoldItalic => (0x1d468, 0x1d482),
			Script => (0x1d49c, 0x1d4b6),
			BoldScript => (0x1d4d0, 0x1d4ea),
			Fraktur => (0x1d504, 0x1d51e),
			BoldFraktur => (0x1d56c, 0x1d586),
			DoubleStruck => (0x1d538, 0x1d552),
			Sans => (0x1d5a0, 0x1d5ba),
			SansBold => (0x1d5d4, 0x1d5ee),
			SansItalic => (0x1d608, 0x1d622),
			SansBoldItalic => (0x1d63c, 0x1d656),
			Mono => (0x1d670, 0x1d68a),
		};
		if let Some(hole) = self.hole(ch) {
			return hole;
		}
		let code = if ch.is_ascii_uppercase() {
			upper + (ch as u32 - 'A' as u32)
		} else {
			lower + (ch as u32 - 'a' as u32)
		};
		char::from_u32(code).unwrap_or(ch)
	}

	/// The Letterlike Symbols codepoints Unicode reserved in the math
	/// alphabets.
	const fn hole(self, ch: char) -> Option<char> {
		use Alphabet::*;
		Some(match (self, ch) {
			(Math | Italic, 'h') => 'ℎ',
			(Script, 'B') => 'ℬ',
			(Script, 'E') => 'ℰ',
			(Script, 'F') => 'ℱ',
			(Script, 'H') => 'ℋ',
			(Script, 'I') => 'ℐ',
			(Script, 'L') => 'ℒ',
			(Script, 'M') => 'ℳ',
			(Script, 'R') => 'ℛ',
			(Script, 'e') => 'ℯ',
			(Script, 'g') => 'ℊ',
			(Script, 'o') => 'ℴ',
			(Fraktur, 'C') => 'ℭ',
			(Fraktur, 'H') => 'ℌ',
			(Fraktur, 'I') => 'ℑ',
			(Fraktur, 'R') => 'ℜ',
			(Fraktur, 'Z') => 'ℨ',
			(DoubleStruck, 'C') => 'ℂ',
			(DoubleStruck, 'H') => 'ℍ',
			(DoubleStruck, 'N') => 'ℕ',
			(DoubleStruck, 'P') => 'ℙ',
			(DoubleStruck, 'Q') => 'ℚ',
			(DoubleStruck, 'R') => 'ℝ',
			(DoubleStruck, 'Z') => 'ℤ',
			_ => return None,
		})
	}

	fn digit(self, ch: char) -> char {
		use Alphabet::*;
		let base = match self {
			Bold | BoldSymbol | BoldItalic | BoldScript | BoldFraktur => BOLD_DIGITS,
			DoubleStruck => DOUBLE_STRUCK_DIGITS,
			Sans | SansItalic => SANS_DIGITS,
			SansBold | SansBoldItalic => SANS_BOLD_DIGITS,
			Mono => MONO_DIGITS,
			Math | Roman | Italic | Script | Fraktur => return ch,
		};
		char::from_u32(base + (ch as u32 - '0' as u32)).unwrap_or(ch)
	}

	const fn dotless(self, ch: char) -> char {
		match (self, ch) {
			(Self::Math | Self::Italic, 'ı') => '𝚤',
			(Self::Math | Self::Italic, 'ȷ') => '𝚥',
			_ => ch,
		}
	}

	fn greek(self, ch: char, case: Case, index: u32) -> char {
		use Alphabet::*;
		let plane = match (self, case) {
			(Math | Script | Fraktur | DoubleStruck | Sans | SansItalic | Mono, Case::Upper)
			| (Roman, _) => return ch,
			(Math | Italic | Script | Fraktur | DoubleStruck | Sans | SansItalic | Mono, _) => {
				GREEK_ITALIC
			},
			(Bold | BoldFraktur | BoldScript, _) | (BoldSymbol, Case::Upper) => GREEK_BOLD,
			(BoldSymbol | BoldItalic, _) => GREEK_BOLD_ITALIC,
			(SansBold, _) => GREEK_SANS_BOLD,
			(SansBoldItalic, _) => GREEK_SANS_BOLD_ITALIC,
		};
		let base = match case {
			Case::Upper => plane.upper,
			Case::Lower => plane.lower,
		};
		char::from_u32(base + index).unwrap_or(ch)
	}
}

/// The case of a Greek letter and its index in the Unicode math Greek
/// alphabet layout (`Α`…`Ω`, `∇` for capitals; `α`…`ω`, `∂`, `ϵ`, `ϑ`,
/// `ϰ`, `ϕ`, `ϱ`, `ϖ` for lowercase).
const fn greek_index(ch: char) -> Option<(Case, u32)> {
	let code = ch as u32;
	match ch {
		'Α'..='Ω' if ch != '\u{3a2}' => Some((Case::Upper, code - 0x391)),
		'ϴ' => Some((Case::Upper, 0x11)),
		'α'..='ω' => Some((Case::Lower, code - 0x3b1)),
		'∂' => Some((Case::Lower, 0x19)),
		'ϵ' => Some((Case::Lower, 0x1a)),
		'ϑ' => Some((Case::Lower, 0x1b)),
		'ϰ' => Some((Case::Lower, 0x1c)),
		'ϕ' => Some((Case::Lower, 0x1d)),
		'ϱ' => Some((Case::Lower, 0x1e)),
		'ϖ' => Some((Case::Lower, 0x1f)),
		_ => None,
	}
}

/// The class and drawn codepoint of an ASCII character typed in math mode
/// (`-` draws the minus sign `−`, `*` the asterisk operator `∗`).
pub const fn ascii(ch: char) -> (char, Class) {
	match ch {
		'+' => ('+', Class::Bin),
		'-' => ('−', Class::Bin),
		'*' => ('∗', Class::Bin),
		'=' | '<' | '>' | ':' => (ch, Class::Rel),
		'(' | '[' => (ch, Class::Open),
		')' | ']' | '!' | '?' => (ch, Class::Close),
		',' | ';' => (ch, Class::Punct),
		_ => (ch, Class::Ord),
	}
}
