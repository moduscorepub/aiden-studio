// Which pushed payloads were already shown, so one that arrives again, or
// after a newer one for the same notification, changes nothing: per grant,
// the `seq` last shown for each notification id.
//
// The ledger stays small. A grant remembers `capacity` ids; past that it
// forgets the id with the lowest `seq` and keeps that `seq` as the grant's
// floor, which an id it does not remember must exceed. A sender's `seq`
// increases across all its ids, so the floor only turns away payloads older
// than `capacity` newer notifications of the same host.
import Foundation

struct SeqLedger: Codable, Equatable {
	/// What one grant showed.
	struct Grant: Codable, Equatable {
		/// The highest `seq` among the ids forgotten.
		var floor: UInt64?
		/// The `seq` last shown per notification id.
		var shown: [String: UInt64] = [:]
	}

	/// The ids remembered per grant.
	static let capacity = 128
	/// The key of the ledger in the app group's defaults.
	static let defaultsKey = "push-seq"

	private(set) var grants: [String: Grant] = [:]

	/// Whether a payload with `seq` for `id` of `grant` is newer than what
	/// was shown; if so, records it as shown.
	mutating func admit(grant: String, id: String, seq: UInt64) -> Bool {
		var entry = grants[grant] ?? Grant()
		if let last = entry.shown[id] ?? entry.floor, seq <= last {
			return false
		}
		entry.shown[id] = seq
		while entry.shown.count > Self.capacity,
			let oldest = entry.shown.min(by: { $0.value < $1.value })
		{
			entry.shown[oldest.key] = nil
			entry.floor = max(entry.floor ?? 0, oldest.value)
		}
		grants[grant] = entry
		return true
	}

	/// Forgets every grant not in `grants` (the app revoked them).
	mutating func retain(grants kept: some Collection<String>) {
		let kept = Set(kept)
		grants = grants.filter { kept.contains($0.key) }
	}

	/// The ledger stored in `defaults`; empty when there is none.
	init(defaults: UserDefaults) {
		if let stored = defaults.data(forKey: Self.defaultsKey),
			let ledger = try? JSONDecoder().decode(SeqLedger.self, from: stored)
		{
			self = ledger
		}
	}

	init() {}

	/// Stores the ledger in `defaults`.
	func save(to defaults: UserDefaults) {
		if let stored = try? JSONEncoder().encode(self) {
			defaults.set(stored, forKey: Self.defaultsKey)
		}
	}
}
