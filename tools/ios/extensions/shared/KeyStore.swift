// The keys pushed payloads are opened with. The app writes them
// (`Host::set_push_keys`, lib/platform/src/ios/push.rs) and its extensions
// read them here, from one generic-password keychain item:
//
//   access group  group.<app bundle id> (the app group, which every target
//                 has in `com.apple.security.application-groups`)
//   service       <app bundle id>.push-keys
//   account       keys
//   accessible    after first unlock, this device only (an extension runs
//                 while the device is locked; the keys are in no backup)
//   value         UTF-8 JSON {"v":1,"keys":[{"grant":"…","key":"…","host":"…"}]}
//                 with `key` the 32 bytes as base64url without padding
//
// A missing item, another `v` and a grant that is not listed all mean "no
// key".
import Foundation
import Security

/// A grant's key and the name the user knows its host by.
struct PushKey: Equatable {
	/// The AES-256-GCM key (32 bytes).
	let key: Data
	/// The host's label, shown as the notification's subtitle.
	let host: String
}

enum KeyStore {
	/// The account of the one item.
	static let account = "keys"

	/// The app's bundle identifier, from the app or one of its extensions: an
	/// extension's identifier is the app's plus one component.
	static func appIdentifier(of bundle: Bundle = .main) -> String? {
		guard let identifier = bundle.bundleIdentifier else { return nil }
		guard bundle.bundleURL.pathExtension == "appex" else { return identifier }
		guard let dot = identifier.lastIndex(of: ".") else { return nil }
		return String(identifier[..<dot])
	}

	/// The app group of the app `app`: the item's access group, and the suite
	/// of the defaults its targets share.
	static func group(app: String) -> String {
		"group." + app
	}

	/// The item's service for the app `app`.
	static func service(app: String) -> String {
		app + ".push-keys"
	}

	/// Every stored key by its grant; empty when there is no item or it
	/// cannot be read (before the first unlock after a restart).
	static func keys(app: String) -> [String: PushKey] {
		let query: [CFString: Any] = [
			kSecClass: kSecClassGenericPassword,
			kSecAttrAccessGroup: group(app: app),
			kSecAttrService: service(app: app),
			kSecAttrAccount: account,
			kSecReturnData: true,
			kSecMatchLimit: kSecMatchLimitOne,
		]
		var value: CFTypeRef?
		guard SecItemCopyMatching(query as CFDictionary, &value) == errSecSuccess,
			let value = value as? Data
		else { return [:] }
		return decode(value)
	}

	/// The keys in an item's value, by grant. Entries whose key is not 32
	/// bytes of base64url are left out.
	static func decode(_ value: Data) -> [String: PushKey] {
		struct Stored: Decodable {
			struct Entry: Decodable {
				let grant: String
				let key: String
				let host: String
			}
			let v: Int
			let keys: [Entry]
		}
		guard let stored = try? JSONDecoder().decode(Stored.self, from: value), stored.v == 1 else {
			return [:]
		}
		var keys: [String: PushKey] = [:]
		for entry in stored.keys {
			if let key = Data(base64URL: entry.key), key.count == 32 {
				keys[entry.grant] = PushKey(key: key, host: entry.host)
			}
		}
		return keys
	}
}

extension Data {
	/// Decodes base64url without padding (RFC 4648 §5), the encoding of the
	/// stored keys and of sealed payloads; nil for anything else.
	init?(base64URL text: String) {
		guard text.utf8.allSatisfy({ byte in
			(0x30...0x39).contains(byte) || (0x41...0x5a).contains(byte)
				|| (0x61...0x7a).contains(byte) || byte == 0x2d || byte == 0x5f
		}), text.utf8.count % 4 != 1 else { return nil }
		var standard = text.replacingOccurrences(of: "-", with: "+")
			.replacingOccurrences(of: "_", with: "/")
		standard += String(repeating: "=", count: (4 - standard.utf8.count % 4) % 4)
		self.init(base64Encoded: standard)
	}
}
