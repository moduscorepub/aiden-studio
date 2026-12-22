// Opens the sealed text of a pushed notification, which the push gateway,
// Apple and Google carry without being able to read:
//
//   sealed    = base64url(nonce[12] || AES-256-GCM(key, nonce, plaintext, aad)),
//               without padding, the 16-byte tag appended
//   aad       = "aiden-push v1\0" + grant + "\0" + id + "\0" + kind (UTF-8)
//   plaintext = JSON {"v":1,"seq":…,"title":"…","body":"…",…}
//
// A payload is its grant's only for an id of that grant (`Sealed.owns`).
//
// Needs KeyStore.swift (`Data(base64URL:)`).
import CryptoKit
import Foundation

/// What a sealed payload says.
struct PushText: Decodable, Equatable {
	/// The plaintext's format; this code reads 1.
	let v: Int
	/// The sender's counter, increasing per grant: a receiver shows a payload
	/// only when it is above the last it showed for the same grant and id.
	let seq: UInt64
	let title: String
	let body: String
}

enum Sealed {
	/// Why a payload did not open.
	enum Failure: Error, Equatable {
		/// `sealed` is not base64url, or shorter than a nonce and a tag.
		case malformed
		/// The key is not 32 bytes.
		case key
		/// The tag does not match: another key, or the text, grant, id or kind
		/// was changed on the way.
		case forged
		/// It opened to something other than a version 1 plaintext.
		case plaintext
	}

	/// Whether `id` is one of `grant`'s own, `<grant>.pane-<digits>`: the
	/// only ids a payload pushed with the grant may name, so that it can
	/// never replace or withdraw a notification the app posted itself
	/// (`pane:<n>`) or another host's.
	static func owns(grant: String, id: String) -> Bool {
		let prefix = grant + ".pane-"
		guard !grant.isEmpty, id.utf8.starts(with: prefix.utf8) else { return false }
		let pane = id.utf8.dropFirst(prefix.utf8.count)
		return !pane.isEmpty && pane.allSatisfy { (0x30...0x39).contains($0) }
	}

	/// The data a payload is authenticated with besides its text, so one
	/// sealed for a grant, id and kind opens under no other.
	static func aad(grant: String, id: String, kind: String) -> Data {
		Data("aiden-push v1\u{0}\(grant)\u{0}\(id)\u{0}\(kind)".utf8)
	}

	/// The plaintext bytes of `sealed`.
	static func open(_ sealed: String, key: Data, grant: String, id: String, kind: String)
		throws(Failure) -> Data
	{
		guard key.count == 32 else { throw .key }
		guard let combined = Data(base64URL: sealed),
			let box = try? AES.GCM.SealedBox(combined: combined)
		else { throw .malformed }
		do {
			return try AES.GCM.open(
				box, using: SymmetricKey(data: key),
				authenticating: aad(grant: grant, id: id, kind: kind))
		} catch {
			throw .forged
		}
	}

	/// What `sealed` says.
	static func text(_ sealed: String, key: Data, grant: String, id: String, kind: String)
		throws(Failure) -> PushText
	{
		let plaintext = try open(sealed, key: key, grant: grant, id: id, kind: kind)
		guard let text = try? JSONDecoder().decode(PushText.self, from: plaintext), text.v == 1 else {
			throw .plaintext
		}
		return text
	}
}
