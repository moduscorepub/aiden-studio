// AidenNotify.appex, the Notification Service Extension: the system hands it
// each pushed alert before showing it. The alert arrives with the gateway's
// fallback text and, in `userInfo["aiden"]`, the real text sealed by the host
// (`{"v":1,"grant":"…","id":"…","kind":"…","sealed":"…"}`); the extension
// opens it with the grant's key and shows that instead, under the label the
// app stored for the host. An alert it cannot open, one about an id that is
// not its grant's, or one not newer than what it showed for the same
// notification, is delivered as it arrived.
//
// Nothing here logs a title, a body, a host or a key.
import Foundation
import UserNotifications
import os

/// What a notification shows once its payload is opened.
struct Notice: Equatable {
	let title: String
	let subtitle: String
	let body: String
	/// What the system groups it under: the grant, so one group per host.
	let thread: String
}

/// Why a notification stays as it arrived.
enum Refusal: Error, Equatable {
	/// It carries no version 1 `aiden` dictionary.
	case foreign
	/// Its id is not one of its grant's (`Sealed.owns`).
	case strayID
	/// It takes a notification back (kind `clear`): it has nothing to show.
	case withdrawal
	/// The app stored no key for its grant.
	case noKey
	/// Its sealed text does not open.
	case sealed(Sealed.Failure)
	/// A payload at least as new was already shown for its grant and id.
	case stale
}

// Info.plist's NSExtensionPrincipalClass names the Objective-C class, so the
// name is pinned rather than left as <module>.NotificationService.
@objc(AidenNotificationService)
final class NotificationService: UNNotificationServiceExtension {
	private static let log = Logger(
		subsystem: Bundle.main.bundleIdentifier ?? "ca.rbc.aidenstudio.AidenNotify", category: "push")
	/// Serializes reading, updating and storing the ledger: the system may
	/// hand one process several notifications at once.
	private static let ledgerLock = NSLock()

	private let lock = NSLock()
	/// Takes the content to show; nil once called.
	private var deliver: ((UNNotificationContent) -> Void)?
	/// The content to show: the request's until its payload is opened.
	private var content: UNNotificationContent?

	override func didReceive(
		_ request: UNNotificationRequest,
		withContentHandler contentHandler: @escaping (UNNotificationContent) -> Void
	) {
		lock.withLock {
			deliver = contentHandler
			content = request.content
		}
		if let opened = Self.opened(request.content) {
			lock.withLock { content = opened }
		}
		finish()
	}

	override func serviceExtensionTimeWillExpire() {
		finish()
	}

	/// Delivers the content, once.
	private func finish() {
		let (deliver, content) = lock.withLock {
			defer { self.deliver = nil }
			return (self.deliver, self.content)
		}
		if let deliver, let content {
			deliver(content)
		}
	}

	/// `original` with the text of its payload, or nil when it stays as it
	/// arrived. Records the payload as shown.
	///
	/// The interruption level stays `.active`: `.timeSensitive` (through a
	/// Focus) needs the app to have the
	/// `com.apple.developer.usernotifications.time-sensitive` entitlement.
	/// No category either, whatever the push named: a pushed notification
	/// has no action buttons.
	private static func opened(_ original: UNNotificationContent) -> UNNotificationContent? {
		guard let app = KeyStore.appIdentifier(),
			let defaults = UserDefaults(suiteName: KeyStore.group(app: app)),
			let content = original.mutableCopy() as? UNMutableNotificationContent
		else { return nil }
		let keys = KeyStore.keys(app: app)
		return ledgerLock.withLock {
			var ledger = SeqLedger(defaults: defaults)
			do {
				let notice = try notice(for: original.userInfo, keys: keys, ledger: &ledger)
				ledger.retain(grants: keys.keys)
				ledger.save(to: defaults)
				content.title = notice.title
				content.subtitle = notice.subtitle
				content.body = notice.body
				content.threadIdentifier = notice.thread
				content.categoryIdentifier = ""
				return content
			} catch {
				log.notice("left as it arrived: \(String(describing: error), privacy: .public)")
				return nil
			}
		}
	}

	/// What the notification with `userInfo` shows, given the stored `keys`
	/// and what `ledger` says was shown; records it in `ledger` as shown.
	static func notice(
		for userInfo: [AnyHashable: Any], keys: [String: PushKey], ledger: inout SeqLedger
	) throws(Refusal) -> Notice {
		guard let aiden = userInfo["aiden"] as? [String: Any],
			aiden["v"] as? Int == 1,
			let grant = aiden["grant"] as? String,
			let id = aiden["id"] as? String,
			let kind = aiden["kind"] as? String,
			let sealed = aiden["sealed"] as? String
		else { throw .foreign }
		guard Sealed.owns(grant: grant, id: id) else { throw .strayID }
		guard kind != "clear" else { throw .withdrawal }
		guard let key = keys[grant] else { throw .noKey }
		let text: PushText
		do {
			text = try Sealed.text(sealed, key: key.key, grant: grant, id: id, kind: kind)
		} catch {
			throw .sealed(error)
		}
		guard ledger.admit(grant: grant, id: id, seq: text.seq) else { throw .stale }
		return Notice(title: text.title, subtitle: key.host, body: text.body, thread: grant)
	}
}
