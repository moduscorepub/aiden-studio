// Aiden's mark as a shape: the aiden banking low over the horizon cursor.
import SwiftUI

/// The mark of Aiden's small app icon (`app/aiden/assets/icon/aiden-small.svg`:
/// the heavier aiden and the shorter cursor, made for glyph sizes), fitted
/// into the rectangle it is given and filled with the foreground style.
struct AidenMark: Shape {
	/// The outline on the icon's 1024 grid, and its bounds there.
	private static let art: (path: Path, bounds: CGRect) = {
		var wing = Path()
		wing.move(to: CGPoint(x: 518, y: 448))
		wing.addCurve(
			to: CGPoint(x: 396, y: 300), control1: CGPoint(x: 486, y: 368), control2: CGPoint(x: 446, y: 312))
		wing.addCurve(
			to: CGPoint(x: 158, y: 392), control1: CGPoint(x: 328, y: 284), control2: CGPoint(x: 248, y: 314))
		wing.addCurve(
			to: CGPoint(x: 376, y: 378), control1: CGPoint(x: 248, y: 364), control2: CGPoint(x: 318, y: 362))
		wing.addCurve(
			to: CGPoint(x: 518, y: 548), control1: CGPoint(x: 434, y: 394), control2: CGPoint(x: 478, y: 452))
		wing.closeSubpath()

		var body = Path()
		body.move(to: CGPoint(x: 512, y: 452))
		body.addCurve(
			to: CGPoint(x: 546, y: 520), control1: CGPoint(x: 536, y: 452), control2: CGPoint(x: 548, y: 486))
		body.addCurve(
			to: CGPoint(x: 512, y: 596), control1: CGPoint(x: 544, y: 556), control2: CGPoint(x: 530, y: 584))
		body.addCurve(
			to: CGPoint(x: 478, y: 520), control1: CGPoint(x: 494, y: 584), control2: CGPoint(x: 480, y: 556))
		body.addCurve(
			to: CGPoint(x: 512, y: 452), control1: CGPoint(x: 476, y: 486), control2: CGPoint(x: 488, y: 452))
		body.closeSubpath()

		let mirror = CGAffineTransform(a: -1, b: 0, c: 0, d: 1, tx: 1024, ty: 0)
		var aiden = wing.union(wing.applying(mirror)).union(body)
		aiden = aiden.union(aiden.strokedPath(StrokeStyle(lineWidth: 40, lineJoin: .round)))
		// The icon's `translate(482 442) translate(-512 -512) rotate(-10 512 470)`.
		let bank = CGAffineTransform(translationX: -30, y: -70)
			.translatedBy(x: 512, y: 470)
			.rotated(by: -10 * .pi / 180)
			.translatedBy(x: -512, y: -470)
		let cursor = Path(roundedRect: CGRect(x: 384, y: 704, width: 320, height: 64), cornerRadius: 12)
		let path = aiden.applying(bank).union(cursor)
		return (path, path.boundingRect)
	}()

	func path(in rect: CGRect) -> Path {
		let bounds = Self.art.bounds
		let scale = min(rect.width / bounds.width, rect.height / bounds.height)
		let fit = CGAffineTransform(translationX: rect.midX, y: rect.midY)
			.scaledBy(x: scale, y: scale)
			.translatedBy(x: -bounds.midX, y: -bounds.midY)
		return Self.art.path.applying(fit)
	}
}
