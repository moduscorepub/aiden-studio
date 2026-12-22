// seal: the host's side of a sealed payload, for the preview, run on the Mac.
// Built with the extensions' opener (shared/Sealed.swift, shared/KeyStore.swift),
// which it checks its work against.
//
//   seal KEY_HEX GRANT ID KIND < plaintext   prints `sealed`
//   seal --check VECTOR.json                 opens a known-answer vector
//                                            (tests/sealed-v1.json,
//                                            tests/activity-v1.json) with
//                                            the opener
import CryptoKit
import Foundation

private func fail(_ message: String) -> Never {
	FileHandle.standardError.write(Data("seal: \(message)\n".utf8))
	exit(1)
}

private func bytes(hex: String) -> Data {
	guard hex.count % 2 == 0, hex.allSatisfy(\.isHexDigit) else {
		fail("not hex: \(hex)")
	}
	var data = Data()
	var rest = Substring(hex)
	while !rest.isEmpty {
		data.append(UInt8(rest.prefix(2), radix: 16)!)
		rest = rest.dropFirst(2)
	}
	return data
}

/// What a known-answer vector says, of whatever else it carries.
private struct Vector: Decodable {
	let key_hex: String
	let grant: String
	let id: String
	let kind: String
	let plaintext: String
	let sealed: String
	let tampered_kind: String
}

private func check(vector path: String) {
	guard let file = FileManager.default.contents(atPath: path),
		let vector = try? JSONDecoder().decode(Vector.self, from: file)
	else {
		fail("\(path) is not a vector")
	}
	let key = bytes(hex: vector.key_hex)
	guard
		let opened = try? Sealed.open(vector.sealed, key: key, grant: vector.grant, id: vector.id, kind: vector.kind),
		opened == Data(vector.plaintext.utf8)
	else {
		fail("\(path): the plaintext did not come out")
	}
	if (try? Sealed.open(vector.sealed, key: key, grant: vector.grant, id: vector.id, kind: vector.tampered_kind)) != nil {
		fail("\(path): it opened under kind \(vector.tampered_kind)")
	}
}

@main
private enum Seal {
	static func main() {
		let arguments = Array(CommandLine.arguments.dropFirst())
		if arguments.count == 2, arguments[0] == "--check" {
			return check(vector: arguments[1])
		}
		guard arguments.count == 4 else {
			fail("usage: seal KEY_HEX GRANT ID KIND < plaintext | seal --check VECTOR.json")
		}
		let key = bytes(hex: arguments[0])
		let (grant, id, kind) = (arguments[1], arguments[2], arguments[3])
		let plaintext = FileHandle.standardInput.readDataToEndOfFile()
		guard
			let box = try? AES.GCM.seal(
				plaintext, using: SymmetricKey(data: key), authenticating: Sealed.aad(grant: grant, id: id, kind: kind)),
			let combined = box.combined
		else {
			fail("the key must be 32 bytes")
		}
		let sealed = combined.base64EncodedString()
			.replacingOccurrences(of: "+", with: "-")
			.replacingOccurrences(of: "/", with: "_")
			.replacingOccurrences(of: "=", with: "")
		guard (try? Sealed.open(sealed, key: key, grant: grant, id: id, kind: kind)) == plaintext else {
			fail("the opener does not open what was sealed")
		}
		print(sealed)
	}
}
