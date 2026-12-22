// Cutting text after a whole word, for a line or two that cannot show all of
// it: the system's own truncation stops inside a word.
import Foundation

/// `text` with every run of spaces and line breaks as one space.
func collapsed(_ text: String) -> String {
	text.split(whereSeparator: \.isWhitespace).joined(separator: " ")
}

/// `text` (collapsed) less one word after another from its end, longest
/// first: each ends in an ellipsis, none in a bare separator such as `·`, and
/// none is longer than `longest` characters. A view offers them in turn to
/// the room it has; text of one word has none.
func wordCuts(_ text: String, longest: Int = .max) -> [String] {
	var words = text.split(whereSeparator: \.isWhitespace)
	var cuts: [String] = []
	while words.count > 1 {
		words.removeLast()
		while let last = words.last, words.count > 1, !last.contains(where: { $0.isLetter || $0.isNumber }) {
			words.removeLast()
		}
		let cut = words.joined(separator: " ") + "…"
		if cut.count <= longest {
			cuts.append(cut)
		}
	}
	return cuts
}
