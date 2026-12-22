// Exact vendor and harness marks compiled from `app/aiden-studio-icons/svg/`, plus
// clean rounded-square tiles, stacks and progress bars for the Live Activity.
import SwiftUI

/// Scales `path` (bounded by `bounds`) uniformly into `rect`, centered.
private func fitPath(_ path: Path, bounds: CGRect, in rect: CGRect) -> Path {
	guard bounds.width > 0, bounds.height > 0, rect.width > 0, rect.height > 0 else {
		return Path()
	}
	let scale = min(rect.width / bounds.width, rect.height / bounds.height)
	let transform = CGAffineTransform(translationX: rect.midX, y: rect.midY)
		.scaledBy(x: scale, y: scale)
		.translatedBy(x: -bounds.midX, y: -bounds.midY)
	return path.applying(transform)
}

/// Decodes a pre-normalized absolute `M`/`L`/`C`/`Z` path string (converted
/// verbatim from `app/aiden-studio-icons/svg/provider-*.svg`).
private func mlczPath(_ encoded: String) -> (path: Path, bounds: CGRect) {
	var path = Path()
	let tokens = encoded.split(whereSeparator: \.isWhitespace)
	var i = 0
	func num() -> CGFloat {
		let v = Double(tokens[i]) ?? 0
		i += 1
		return CGFloat(v)
	}
	while i < tokens.count {
		let op = tokens[i]
		i += 1
		switch op {
		case "M":
			path.move(to: CGPoint(x: num(), y: num()))
		case "L":
			path.addLine(to: CGPoint(x: num(), y: num()))
		case "C":
			let c1 = CGPoint(x: num(), y: num())
			let c2 = CGPoint(x: num(), y: num())
			let to = CGPoint(x: num(), y: num())
			path.addCurve(to: to, control1: c1, control2: c2)
		case "Z":
			path.closeSubpath()
		default:
			break
		}
	}
	return (path, path.boundingRect)
}

/// Exact vector mark converted verbatim from `app/aiden-studio-icons/svg/`.
struct AnthropicMark: Shape {
	private static let art: (path: Path, bounds: CGRect) = mlczPath("""
		M 4.709 15.955 L 9.429 13.308 L 9.509 13.078 L 9.429 12.95 L 9.2 12.95 L 8.41 12.902 L
		5.712 12.829 L 3.373 12.732 L 1.107 12.61 L 0.536 12.489 L 0 11.784 L 0.055 11.432 L
		0.535 11.111 L 1.221 11.171 L 2.741 11.274 L 5.019 11.432 L 6.671 11.529 L 9.12 11.784 L
		9.509 11.784 L 9.564 11.627 L 9.43 11.529 L 9.327 11.432 L 6.969 9.836 L 4.417 8.148 L
		3.081 7.176 L 2.357 6.685 L 1.993 6.223 L 1.835 5.215 L 2.491 4.493 L 3.372 4.553 L
		3.597 4.614 L 4.49 5.3 L 6.398 6.776 L 8.889 8.609 L 9.254 8.913 L 9.399 8.81 L 9.418
		8.737 L 9.254 8.463 L 7.899 6.017 L 6.453 3.527 L 5.809 2.495 L 5.639 1.876 C 5.574
		1.638 5.539 1.393 5.535 1.147 L 6.283 0.134 L 6.696 0 L 7.692 0.134 L 8.112 0.498 L
		8.732 1.912 L 9.734 4.141 L 11.289 7.171 L 11.745 8.069 L 11.988 8.901 L 12.079 9.156 L
		12.237 9.156 L 12.237 9.01 L 12.365 7.304 L 12.602 5.209 L 12.832 2.514 L 12.912 1.754 L
		13.288 0.844 L 14.035 0.352 L 14.619 0.632 L 15.099 1.317 L 15.032 1.761 L 14.746 3.612
		L 14.187 6.515 L 13.823 8.457 L 14.035 8.457 L 14.278 8.215 L 15.263 6.909 L 16.915
		4.845 L 17.645 4.025 L 18.495 3.121 L 19.042 2.69 L 20.075 2.69 L 20.835 3.819 L 20.495
		4.985 L 19.431 6.332 L 18.55 7.474 L 17.286 9.174 L 16.496 10.534 L 16.569 10.644 L
		16.757 10.624 L 19.613 10.018 L 21.156 9.738 L 22.997 9.423 L 23.83 9.811 L 23.921
		10.206 L 23.593 11.013 L 21.624 11.499 L 19.315 11.961 L 15.876 12.774 L 15.834 12.804 L
		15.883 12.865 L 17.432 13.011 L 18.094 13.047 L 19.716 13.047 L 22.736 13.272 L 23.526
		13.794 L 24 14.432 L 23.921 14.917 L 22.706 15.537 L 21.066 15.148 L 17.237 14.238 L
		15.925 13.909 L 15.743 13.909 L 15.743 14.019 L 16.836 15.087 L 18.842 16.897 L 21.351
		19.227 L 21.478 19.805 L 21.156 20.26 L 20.816 20.211 L 18.611 18.554 L 17.76 17.807 L
		15.834 16.187 L 15.706 16.187 L 15.706 16.357 L 16.15 17.006 L 18.495 20.527 L 18.617
		21.607 L 18.447 21.96 L 17.839 22.173 L 17.171 22.051 L 15.797 20.126 L 14.382 17.959 L
		13.239 16.016 L 13.099 16.096 L 12.425 23.35 L 12.109 23.72 L 11.38 24 L 10.773 23.539 L
		10.451 22.792 L 10.773 21.316 L 11.162 19.392 L 11.477 17.862 L 11.763 15.962 L 11.933
		15.33 L 11.921 15.288 L 11.781 15.306 L 10.347 17.273 L 8.167 20.218 L 6.441 22.063 L
		6.027 22.227 L 5.31 21.857 L 5.377 21.195 L 5.778 20.606 L 8.166 17.57 L 9.606 15.688 L
		10.536 14.602 L 10.53 14.444 L 10.475 14.444 L 4.132 18.56 L 3.002 18.706 L 2.515 18.25
		L 2.576 17.504 L 2.807 17.261 L 4.715 15.949 L 4.709 15.955 Z
		""")

	func path(in rect: CGRect) -> Path {
		fitPath(Self.art.path, bounds: Self.art.bounds, in: rect)
	}
}

/// Exact vector mark converted verbatim from `app/aiden-studio-icons/svg/`.
struct OpenAIMark: Shape {
	private static let art: (path: Path, bounds: CGRect) = mlczPath("""
		M 9.205 8.658 L 9.205 6.398 C 9.205 6.208 9.277 6.065 9.443 5.97 L 13.986 3.354 C 14.605
		2.997 15.342 2.831 16.103 2.831 C 18.957 2.831 20.765 5.043 20.765 7.397 C 20.765 7.564
		20.765 7.754 20.741 7.944 L 16.031 5.185 C 15.77 5.019 15.436 5.019 15.175 5.185 L 9.205
		8.658 Z M 19.814 17.458 L 19.814 12.06 C 19.814 11.727 19.671 11.49 19.385 11.323 L
		13.415 7.85 L 15.365 6.732 C 15.509 6.637 15.697 6.637 15.841 6.732 L 20.384 9.349 C
		21.693 10.109 22.573 11.727 22.573 13.297 C 22.573 15.105 21.503 16.77 19.813 17.46 Z M
		7.802 12.703 L 5.852 11.561 C 5.685 11.466 5.613 11.323 5.613 11.133 L 5.613 5.899 C
		5.613 3.354 7.563 1.427 10.204 1.427 C 11.204 1.427 12.131 1.76 12.916 2.355 L 8.23
		5.067 C 7.945 5.233 7.802 5.471 7.802 5.804 L 7.802 12.702 Z M 12 15.128 L 9.205 13.558
		L 9.205 10.228 L 12 8.658 L 14.795 10.228 L 14.795 13.558 L 12 15.128 Z M 13.796 22.358
		C 12.796 22.358 11.869 22.026 11.084 21.431 L 15.77 18.719 C 16.055 18.553 16.198 18.315
		16.198 17.982 L 16.198 11.084 L 18.172 12.226 C 18.339 12.321 18.41 12.464 18.41 12.654
		L 18.41 17.887 C 18.41 20.432 16.436 22.359 13.796 22.359 Z M 8.159 17.055 L 3.615
		14.438 C 2.307 13.677 1.427 12.06 1.427 10.49 C 1.421 8.665 2.521 7.019 4.21 6.327 L
		4.21 11.75 C 4.21 12.083 4.353 12.321 4.638 12.488 L 10.585 15.937 L 8.635 17.055 C
		8.491 17.15 8.303 17.15 8.159 17.055 Z M 7.897 20.955 C 5.209 20.955 3.235 18.934 3.235
		16.436 C 3.235 16.246 3.259 16.056 3.282 15.866 L 7.968 18.576 C 8.254 18.743 8.539
		18.743 8.824 18.576 L 14.794 15.128 L 14.794 17.388 C 14.794 17.578 14.724 17.721 14.557
		17.816 L 10.014 20.432 C 9.395 20.789 8.658 20.955 7.897 20.955 Z M 13.796 23.785 C
		16.622 23.785 19.057 21.797 19.623 19.029 C 22.287 18.339 24 15.84 24 13.296 C 24 11.631
		23.287 10.014 22.002 8.848 C 22.121 8.348 22.192 7.849 22.192 7.35 C 22.192 3.949 19.433
		1.403 16.246 1.403 C 15.604 1.403 14.986 1.498 14.366 1.713 C 13.256 0.62 11.763 0.006
		10.205 0 C 7.379 0 4.943 1.988 4.378 4.757 C 1.713 5.447 0 7.945 0 10.49 C 0 12.156
		0.713 13.773 1.998 14.938 C 1.879 15.438 1.808 15.938 1.808 16.437 C 1.808 19.838 4.567
		22.383 7.754 22.383 C 8.396 22.383 9.014 22.288 9.634 22.074 C 10.744 23.167 12.238
		23.782 13.796 23.787 Z
		""")

	func path(in rect: CGRect) -> Path {
		fitPath(Self.art.path, bounds: Self.art.bounds, in: rect)
	}
}

/// Exact vector mark converted verbatim from `app/aiden-studio-icons/svg/`.
struct GoogleMark: Shape {
	private static let art: (path: Path, bounds: CGRect) = mlczPath("""
		M 20.616 10.835 C 18.955 10.128 17.444 9.109 16.166 7.834 C 14.386 6.05 13.116 3.822
		12.488 1.382 C 12.431 1.159 12.231 1.003 12 1.003 C 11.77 1.003 11.57 1.159 11.513 1.382
		C 10.884 3.822 9.614 6.05 7.834 7.834 C 6.556 9.109 5.045 10.128 3.384 10.835 C 2.734
		11.115 2.066 11.34 1.382 11.513 C 1.158 11.568 1 11.769 1 12.001 C 1 12.232 1.158 12.433
		1.382 12.488 C 2.066 12.66 2.732 12.885 3.384 13.165 C 5.045 13.872 6.556 14.891 7.834
		16.166 C 9.615 17.95 10.885 20.178 11.513 22.619 C 11.568 22.843 11.769 23.001 12 23.001
		C 12.232 23.001 12.433 22.843 12.488 22.619 C 12.66 21.934 12.885 21.268 13.165 20.616 C
		13.872 18.955 14.891 17.444 16.166 16.166 C 17.95 14.386 20.178 13.116 22.619 12.488 C
		22.842 12.431 22.998 12.231 22.998 12 C 22.998 11.77 22.842 11.57 22.619 11.513 C 21.934
		11.341 21.265 11.114 20.616 10.835 Z
		""")

	func path(in rect: CGRect) -> Path {
		fitPath(Self.art.path, bounds: Self.art.bounds, in: rect)
	}
}

/// Exact vector mark converted verbatim from `app/aiden-studio-icons/svg/`.
struct XaiMark: Shape {
	private static let art: (path: Path, bounds: CGRect) = mlczPath("""
		M 6.469 8.776 L 16.512 23 L 12.048 23 L 2.005 8.776 L 6.47 8.776 Z M 6.465 16.676 L
		8.698 19.84 L 6.467 23 L 2 23 L 6.465 16.676 Z M 22 2.582 L 22 23 L 18.341 23 L 18.341
		7.764 L 22 2.582 Z M 22 1 L 12.048 15.095 L 9.815 11.932 L 17.533 1 L 22 1 Z
		""")

	func path(in rect: CGRect) -> Path {
		fitPath(Self.art.path, bounds: Self.art.bounds, in: rect)
	}
}

/// Exact vector mark converted verbatim from `app/aiden-studio-icons/svg/`.
struct DeepSeekMark: Shape {
	private static let art: (path: Path, bounds: CGRect) = mlczPath("""
		M 23.748 4.482 C 23.494 4.358 23.384 4.595 23.236 4.716 C 23.185 4.755 23.142 4.806
		23.099 4.852 C 22.727 5.249 22.293 5.509 21.726 5.478 C 20.897 5.432 20.189 5.692 19.563
		6.326 C 19.43 5.544 18.988 5.078 18.316 4.778 C 17.964 4.622 17.608 4.467 17.361 4.128 C
		17.189 3.887 17.142 3.618 17.056 3.354 C 17.001 3.194 16.946 3.031 16.763 3.004 C 16.563
		2.973 16.485 3.14 16.407 3.28 C 16.094 3.852 15.973 4.482 15.985 5.12 C 16.012 6.556
		16.618 7.7 17.823 8.513 C 17.96 8.606 17.995 8.7 17.952 8.836 C 17.87 9.116 17.772 9.388
		17.686 9.669 C 17.631 9.848 17.549 9.886 17.357 9.809 C 16.708 9.53 16.119 9.13 15.621
		8.629 C 14.764 7.801 13.99 6.887 13.024 6.171 C 12.8 6.006 12.57 5.849 12.335 5.7 C
		11.35 4.743 12.465 3.957 12.723 3.864 C 12.993 3.766 12.816 3.432 11.944 3.436 C 11.072
		3.44 10.274 3.731 9.257 4.12 C 9.106 4.178 8.95 4.224 8.792 4.257 C 7.842 4.078 6.87
		4.044 5.909 4.155 C 4.024 4.365 2.519 5.257 1.412 6.778 C 0.082 8.606 -0.231 10.684
		0.152 12.85 C 0.555 15.134 1.721 17.025 3.512 18.503 C 5.37 20.036 7.509 20.787 9.95
		20.643 C 11.432 20.558 13.083 20.359 14.944 18.783 C 15.414 19.017 15.906 19.11 16.724
		19.18 C 17.354 19.239 17.96 19.15 18.429 19.052 C 19.164 18.896 19.113 18.215 18.848
		18.091 C 16.693 17.087 17.166 17.496 16.735 17.165 C 17.831 15.869 19.481 14.523 20.127
		10.162 C 20.177 9.815 20.134 9.597 20.127 9.317 C 20.123 9.147 20.162 9.08 20.357 9.061
		C 20.898 9.005 21.423 8.844 21.902 8.586 C 23.298 7.823 23.862 6.571 23.995 5.069 C
		24.015 4.839 23.991 4.602 23.748 4.481 Z M 11.581 18 C 9.492 16.358 8.479 15.817 8.061
		15.84 C 7.669 15.864 7.74 16.311 7.826 16.603 C 7.916 16.891 8.033 17.089 8.197 17.342 C
		8.311 17.509 8.389 17.758 8.084 17.945 C 7.411 18.361 6.242 17.805 6.187 17.778 C 4.826
		16.976 3.687 15.918 2.886 14.471 C 2.112 13.078 1.662 11.584 1.588 9.989 C 1.568 9.603
		1.681 9.467 2.065 9.397 C 2.569 9.301 3.086 9.287 3.594 9.358 C 5.726 9.67 7.54 10.623
		9.062 12.132 C 9.93 12.992 10.587 14.019 11.264 15.023 C 11.984 16.089 12.758 17.105
		13.744 17.937 C 14.092 18.229 14.369 18.451 14.635 18.614 C 13.833 18.704 12.495 18.724
		11.581 18 Z M 12.581 11.56 C 12.581 11.459 12.63 11.365 12.713 11.307 C 12.796 11.25
		12.902 11.237 12.996 11.273 C 13.117 11.317 13.198 11.432 13.196 11.561 C 13.196 11.643
		13.164 11.722 13.105 11.779 C 13.047 11.837 12.968 11.869 12.886 11.868 C 12.805 11.868
		12.726 11.836 12.669 11.778 C 12.612 11.72 12.581 11.641 12.582 11.56 Z M 15.691 13.156
		C 15.491 13.237 15.292 13.307 15.101 13.316 C 14.814 13.326 14.532 13.236 14.303 13.062
		C 14.029 12.832 13.833 12.704 13.751 12.304 C 13.723 12.109 13.728 11.91 13.767 11.716 C
		13.837 11.389 13.759 11.179 13.528 10.989 C 13.341 10.833 13.102 10.79 12.84 10.79 C
		12.75 10.785 12.663 10.758 12.586 10.712 C 12.476 10.658 12.386 10.522 12.472 10.354 C
		12.5 10.3 12.632 10.168 12.664 10.144 C 13.02 9.942 13.431 10.008 13.81 10.16 C 14.162
		10.304 14.428 10.568 14.811 10.942 C 15.202 11.393 15.273 11.518 15.496 11.856 C 15.672
		12.121 15.832 12.393 15.941 12.704 C 16.008 12.899 15.922 13.058 15.691 13.156 Z
		""")

	func path(in rect: CGRect) -> Path {
		fitPath(Self.art.path, bounds: Self.art.bounds, in: rect)
	}
}

/// Exact vector mark converted verbatim from `app/aiden-studio-icons/svg/`.
struct MistralMark: Shape {
	private static let art: (path: Path, bounds: CGRect) = mlczPath("""
		M 3.428 3.4 L 6.857 3.4 L 6.857 6.828 L 3.428 6.828 L 3.428 3.4 Z M 17.142 3.4 L 20.572
		3.4 L 20.572 6.828 L 17.142 6.828 L 17.142 3.4 Z M 3.428 6.828 L 10.285 6.828 L 10.285
		10.257 L 3.429 10.257 L 3.429 6.828 Z M 13.714 6.828 L 20.571 6.828 L 20.571 10.257 L
		13.714 10.257 L 13.714 6.828 Z M 3.428 10.258 L 20.572 10.258 L 20.572 13.686 L 3.428
		13.686 L 3.428 10.258 Z M 3.428 13.686 L 6.857 13.686 L 6.857 17.114 L 3.428 17.114 L
		3.428 13.686 Z M 10.286 13.686 L 13.715 13.686 L 13.715 17.114 L 10.286 17.114 L 10.286
		13.686 Z M 17.142 13.686 L 20.572 13.686 L 20.572 17.114 L 17.142 17.114 L 17.142 13.686
		Z M 0 17.114 L 10.286 17.114 L 10.286 20.543 L 0 20.543 L 0 17.114 Z M 13.714 17.114 L
		24 17.114 L 24 20.543 L 13.714 20.543 L 13.714 17.114 Z
		""")

	func path(in rect: CGRect) -> Path {
		fitPath(Self.art.path, bounds: Self.art.bounds, in: rect)
	}
}

/// Exact vector mark converted verbatim from `app/aiden-studio-icons/svg/`.
struct MetaMark: Shape {
	private static let art: (path: Path, bounds: CGRect) = mlczPath("""
		M 6.897 4 L 6.873 4 L 6.842 6.615 L 6.864 6.615 C 8.579 6.615 9.91 7.972 12.804 12.861 L
		12.979 13.158 L 12.991 13.178 L 14.611 10.74 L 14.599 10.721 C 14.245 10.141 13.879
		9.569 13.501 9.005 C 13.129 8.448 12.737 7.905 12.326 7.376 C 10.413 4.932 8.812 4 6.896
		4 Z M 6.873 4 C 4.95 4.01 3.247 5.258 2.02 7.17 C 2.017 7.176 2.013 7.181 2.01 7.187 L
		4.264 8.418 L 4.275 8.401 C 4.993 7.318 5.885 6.627 6.843 6.616 L 6.864 6.616 L 6.896 4
		L 6.873 4 Z M 2.019 7.17 L 2.008 7.187 C 1.2 8.447 0.598 9.995 0.274 11.664 L 0.269
		11.686 L 2.803 12.286 L 2.807 12.264 C 3.077 10.797 3.593 9.436 4.263 8.419 L 4.274
		8.402 L 2.02 7.17 Z M 2.807 12.264 L 0.274 11.664 L 0.269 11.686 C 0.092 12.604 0.002
		13.537 0 14.472 L 0 14.495 L 2.598 14.728 L 2.598 14.705 C 2.589 13.887 2.659 13.07
		2.808 12.265 Z M 2.677 15.537 C 2.63 15.268 2.604 14.997 2.598 14.724 L 2.598 14.702 L 0
		14.468 L 0 14.492 C -0.003 15.046 0.046 15.599 0.146 16.144 L 2.681 15.559 C 2.68 15.552
		2.678 15.544 2.677 15.537 Z M 3.27 16.89 C 2.986 16.58 2.786 16.134 2.681 15.562 L 2.677
		15.541 L 0.142 16.126 L 0.146 16.147 C 0.338 17.157 0.714 17.997 1.252 18.634 L 1.266
		18.651 L 3.284 16.906 C 3.279 16.901 3.274 16.895 3.269 16.89 Z M 10.78 9.654 C 9.252
		12.004 8.326 13.479 8.326 13.479 C 6.291 16.679 5.587 17.396 4.455 17.396 C 4.004 17.408
		3.571 17.222 3.269 16.888 L 1.252 18.632 L 1.266 18.649 C 2.01 19.518 3.058 20 4.356 20
		C 6.319 20 7.73 19.072 10.24 14.67 L 12.006 11.54 C 11.614 10.9 11.205 10.271 10.779
		9.654 Z M 13.502 5.946 L 13.486 5.962 C 13.086 6.392 12.7 6.87 12.326 7.378 C 12.704
		7.861 13.094 8.402 13.501 9.008 C 13.981 8.265 14.429 7.663 14.868 7.201 L 14.884 7.185
		L 13.502 5.945 Z M 20.918 5.713 C 19.853 4.633 18.583 4 17.225 4 C 15.793 4 14.588 4.787
		13.502 5.944 L 13.486 5.96 L 14.868 7.2 L 14.884 7.183 C 15.599 6.436 16.292 6.063 17.06
		6.063 C 17.886 6.063 18.66 6.453 19.33 7.138 L 19.345 7.154 L 20.934 5.729 L 20.918
		5.713 Z M 23.998 14.125 C 23.938 10.658 22.728 7.559 20.934 5.729 L 20.918 5.713 L 19.33
		7.137 L 19.345 7.153 C 20.695 8.545 21.622 11.133 21.706 14.124 L 21.706 14.147 L 23.998
		14.147 L 23.998 14.125 Z M 23.998 14.15 L 23.998 14.127 L 21.706 14.127 L 21.706 14.149
		C 21.71 14.289 21.712 14.431 21.712 14.573 C 21.712 15.388 21.591 16.047 21.344 16.523 L
		21.333 16.545 L 23.041 18.327 L 23.054 18.307 C 23.674 17.347 24 16.014 24 14.397 C 24
		14.314 24 14.232 23.998 14.15 Z M 21.344 16.52 L 21.333 16.54 C 21.119 16.942 20.814
		17.21 20.416 17.327 L 21.194 19.789 C 21.344 19.738 21.49 19.678 21.632 19.607 C 22.186
		19.327 22.657 18.907 22.998 18.389 L 23.042 18.324 L 23.054 18.304 L 21.344 16.52 Z M
		19.92 17.393 C 19.658 17.393 19.428 17.354 19.202 17.253 L 18.404 19.775 C 18.853 19.928
		19.331 19.997 19.864 19.997 C 20.356 19.997 20.807 19.924 21.216 19.782 L 20.436 17.32 C
		20.269 17.37 20.095 17.395 19.919 17.393 Z M 18.323 16.534 L 18.309 16.517 L 16.473
		18.431 L 16.489 18.448 C 17.126 19.13 17.735 19.553 18.426 19.785 L 19.223 17.265 C
		18.932 17.14 18.65 16.912 18.323 16.534 Z M 18.309 16.515 C 17.759 15.873 17.077 14.803
		16.006 13.075 L 14.61 10.739 L 14.599 10.719 L 12.979 13.157 L 12.991 13.177 L 13.98
		14.845 C 14.939 16.455 15.72 17.619 16.473 18.43 L 16.489 18.446 L 18.323 16.532 C
		18.318 16.526 18.314 16.521 18.309 16.515 Z
		""")

	func path(in rect: CGRect) -> Path {
		fitPath(Self.art.path, bounds: Self.art.bounds, in: rect)
	}
}

/// Exact vector mark converted verbatim from `app/aiden-studio-icons/svg/`.
struct QwenMark: Shape {
	private static let art: (path: Path, bounds: CGRect) = mlczPath("""
		M 12.604 1.34 C 12.997 2.03 13.388 2.722 13.778 3.415 C 13.81 3.471 13.87 3.506 13.935
		3.506 L 19.487 3.506 C 19.661 3.506 19.809 3.616 19.933 3.833 L 21.387 6.403 C 21.577
		6.74 21.627 6.881 21.411 7.24 C 21.151 7.67 20.898 8.104 20.651 8.54 L 20.284 9.198 C
		20.178 9.394 20.061 9.478 20.244 9.71 L 22.896 14.347 C 23.068 14.648 23.007 14.841
		22.853 15.117 C 22.416 15.902 21.971 16.681 21.518 17.457 C 21.359 17.729 21.166 17.832
		20.838 17.827 C 20.061 17.811 19.286 17.817 18.511 17.843 C 18.477 17.845 18.447 17.864
		18.43 17.893 C 17.536 19.477 16.634 21.057 15.725 22.633 C 15.556 22.926 15.345 22.996
		15 22.997 C 14.003 23 12.998 23.001 11.983 22.999 C 11.791 22.998 11.613 22.895 11.518
		22.728 L 10.183 20.405 C 10.167 20.374 10.135 20.355 10.1 20.356 L 4.982 20.356 C 4.697
		20.386 4.429 20.355 4.177 20.264 L 2.574 17.494 C 2.478 17.327 2.477 17.122 2.572 16.954
		L 3.779 14.834 C 3.814 14.773 3.814 14.698 3.779 14.637 C 3.15 13.548 2.525 12.458 1.904
		11.365 L 1.114 9.97 C 0.954 9.66 0.941 9.474 1.209 9.005 C 1.674 8.192 2.136 7.38 2.596
		6.569 C 2.728 6.335 2.9 6.235 3.18 6.234 C 4.043 6.23 4.906 6.23 5.769 6.233 C 5.813
		6.233 5.854 6.209 5.876 6.17 L 8.682 1.275 C 8.769 1.123 8.929 1.03 9.104 1.029 C 9.628
		1.028 10.157 1.029 10.687 1.023 L 11.704 1 C 12.045 0.997 12.428 1.032 12.604 1.34 Z M
		9.172 1.743 C 9.151 1.743 9.131 1.754 9.12 1.773 L 6.254 6.788 C 6.226 6.836 6.175 6.866
		6.119 6.866 L 3.253 6.866 C 3.197 6.866 3.183 6.891 3.212 6.94 L 9.022 17.096 C 9.047
		17.138 9.035 17.158 8.988 17.159 L 6.193 17.174 C 6.11 17.171 6.032 17.216 5.993 17.29 L
		4.673 19.6 C 4.629 19.678 4.652 19.718 4.741 19.718 L 10.457 19.726 C 10.503 19.726
		10.537 19.746 10.561 19.787 L 11.964 22.241 C 12.01 22.322 12.056 22.323 12.103 22.241 L
		17.109 13.481 L 17.892 12.099 C 17.902 12.082 17.92 12.071 17.94 12.071 C 17.96 12.071
		17.978 12.082 17.988 12.099 L 19.412 14.629 C 19.434 14.668 19.475 14.691 19.519 14.691
		L 22.282 14.671 C 22.296 14.671 22.31 14.663 22.317 14.651 C 22.324 14.639 22.324 14.623
		22.317 14.611 L 19.417 9.525 C 19.396 9.49 19.396 9.447 19.417 9.412 L 19.71 8.905 L
		20.83 6.928 C 20.854 6.887 20.842 6.866 20.795 6.866 L 9.2 6.866 C 9.141 6.866 9.127
		6.84 9.157 6.789 L 10.591 4.284 C 10.613 4.249 10.613 4.205 10.591 4.17 L 9.225 1.774 C
		9.214 1.755 9.194 1.743 9.172 1.743 Z M 15.462 9.763 C 15.508 9.763 15.52 9.783 15.496
		9.823 L 14.664 11.288 L 12.051 15.873 C 12.041 15.891 12.022 15.902 12.001 15.902 C
		11.98 15.902 11.961 15.891 11.951 15.873 L 8.498 9.841 C 8.478 9.807 8.488 9.789 8.526
		9.787 L 8.742 9.775 L 15.464 9.763 Z
		""")

	func path(in rect: CGRect) -> Path {
		fitPath(Self.art.path, bounds: Self.art.bounds, in: rect)
	}
}

/// Exact geometric `T.` mark from `app/aiden-studio-icons/svg/app-omp.svg`.
struct OmpMark: Shape {
	private static let art: (path: Path, bounds: CGRect) = {
		var path = Path()
		path.addLines([
			CGPoint(x: 1.45, y: 2.55),
			CGPoint(x: 14.55, y: 2.55),
			CGPoint(x: 14.55, y: 4.73),
			CGPoint(x: 11.27, y: 4.73),
			CGPoint(x: 11.27, y: 13.45),
			CGPoint(x: 9.09, y: 13.45),
			CGPoint(x: 9.09, y: 4.73),
			CGPoint(x: 6.91, y: 4.73),
			CGPoint(x: 6.91, y: 9.09),
			CGPoint(x: 4.73, y: 9.09),
			CGPoint(x: 4.73, y: 4.73),
			CGPoint(x: 1.45, y: 4.73),
		])
		path.closeSubpath()
		path.addRect(CGRect(x: 4.73, y: 9.09, width: 2.18, height: 2.18))
		return (path, path.boundingRect)
	}()

	func path(in rect: CGRect) -> Path {
		fitPath(Self.art.path, bounds: Self.art.bounds, in: rect)
	}
}

/// Renders the exact vector mark for a vendor (or harness fallback) with its
/// SVG fill rule (`eoFill` where the source SVG uses `fill-rule="evenodd"`).
struct AgentGlyph: View {
	let vendor: String
	var app: String = ""
	var phase: AidenActivityPhase = .working
	let palette: AidenPalette
	var tint: Color?

	var body: some View {
		let color = tint ?? palette.vendorColor(vendor, phase: phase)
		let key = vendor.isEmpty ? app.lowercased() : vendor.lowercased()
		switch key {
		case "anthropic", "claude":
			AnthropicMark().fill(color)
		case "openai", "codex":
			OpenAIMark().fill(color, style: FillStyle(eoFill: true))
		case "google", "gemini":
			GoogleMark().fill(color)
		case "xai", "grok":
			XaiMark().fill(color, style: FillStyle(eoFill: true))
		case "mistral":
			MistralMark().fill(color)
		case "deepseek":
			DeepSeekMark().fill(color)
		case "meta", "llama":
			MetaMark().fill(color)
		case "qwen":
			QwenMark().fill(color)
		case "omp":
			OmpMark().fill(color)
		default:
			AidenMark().fill(color)
		}
	}
}

/// Crisp softly-tinted continuous rounded-square tile holding a vendor glyph.
struct AgentAvatar: View {
	let agent: AidenActivityText.Agent
	let palette: AidenPalette
	var size: CGFloat = 22
	var stale: Bool = false
	var showSubs: Bool = false

	var body: some View {
		let tint = stale ? Color.gray : palette.vendorColor(agent.vendor, phase: agent.phase)
		let radius = size * 0.30
		ZStack {
			RoundedRectangle(cornerRadius: radius, style: .continuous)
				.fill(tint.opacity(stale ? 0.14 : 0.18))
			AgentGlyph(
				vendor: agent.vendor, app: agent.app, phase: agent.phase, palette: palette,
				tint: stale ? .gray : tint
			)
			.frame(width: size * 0.64, height: size * 0.64)
		}
		.frame(width: size, height: size)
		.overlay(alignment: .bottomTrailing) {
			if showSubs, agent.subs > 0 {
				Text("\(agent.subs)")
					.font(.system(size: max(8, size * 0.36), weight: .bold))
					.monospacedDigit()
					.foregroundStyle(.white)
					.padding(.horizontal, 3)
					.frame(minWidth: size * 0.46, minHeight: size * 0.46)
					.background(
						palette.tone(agent.phase),
						in: RoundedRectangle(cornerRadius: 4, style: .continuous))
					.offset(x: 3, y: 2)
			}
		}
	}
}

/// Clean row of up to `limit` vendor tiles with optional `+N` overflow text.
struct AvatarStack: View {
	let agents: [AidenActivityText.Agent]
	let palette: AidenPalette
	var size: CGFloat = 20
	var limit: Int = 3
	var stale: Bool = false
	var showOverflow: Bool = true

	var body: some View {
		let shown = Array(agents.prefix(limit))
		let extra = max(agents.count - shown.count, 0)
		HStack(spacing: 4) {
			ForEach(Array(shown.enumerated()), id: \.offset) { _, agent in
				AgentAvatar(agent: agent, palette: palette, size: size, stale: stale)
			}
			if showOverflow, extra > 0 {
				Text("+\(extra)")
					.font(.caption2.weight(.semibold))
					.monospacedDigit()
					.foregroundStyle(.secondary)
			}
		}
	}
}

/// Thin capsule progress bar with per-agent vendor-coloured segments or
/// proportional fill by progress/tokens.
struct SegmentedProgressBar: View {
	let agents: [AidenActivityText.Agent]
	let palette: AidenPalette
	var height: CGFloat = 5

	var body: some View {
		GeometryReader { geo in
			let width = geo.size.width
			ZStack(alignment: .leading) {
				Capsule().fill(palette.track)
				if agents.count == 1, let only = agents.first {
					let fraction = progressFraction(only.progress) ?? 0.35
					Capsule()
						.fill(palette.vendorColor(only.vendor, phase: only.phase))
						.frame(width: max(height, width * fraction))
				} else if !agents.isEmpty {
					let gap: CGFloat = 2
					let usable = max(0, width - gap * CGFloat(agents.count - 1))
					let weights = segmentWeights(agents)
					let totalWeight = max(weights.reduce(0, +), 0.001)
					HStack(spacing: gap) {
						ForEach(Array(agents.enumerated()), id: \.offset) { index, agent in
							let segWidth = usable * (weights[index] / totalWeight)
							let color = palette.vendorColor(agent.vendor, phase: agent.phase)
							ZStack(alignment: .leading) {
								Capsule().fill(palette.track)
								if let fraction = progressFraction(agent.progress) {
									Capsule()
										.fill(color)
										.frame(width: max(height * 0.8, segWidth * fraction))
								} else {
									Capsule()
										.fill(color.opacity(agent.phase == .finished ? 0.55 : 0.9))
								}
							}
							.frame(width: segWidth)
						}
					}
				}
			}
			.clipShape(Capsule())
		}
		.frame(height: height)
	}

	private func progressFraction(_ progress: Int?) -> CGFloat? {
		guard let progress else {
			return nil
		}
		let clamped = min(max(progress, 0), 100)
		return max(0.06, CGFloat(clamped) / 100)
	}

	private func segmentWeights(_ agents: [AidenActivityText.Agent]) -> [CGFloat] {
		let tokens = agents.map { Double($0.tokens ?? 0) }
		let total = tokens.reduce(0, +)
		guard total > 0 else {
			return Array(repeating: 1, count: agents.count)
		}
		let floor = total * 0.12
		return tokens.map { CGFloat(max($0, floor)) }
	}
}
