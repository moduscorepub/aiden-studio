// AidenShare.appex, the Share Extension that puts Aiden in the share sheet for
// images. It writes the shared images into the app group's inbox
// (shared/Inbox.swift) and opens aiden://share, which brings Aiden forward; as
// Aiden becomes active it takes the share from the inbox and asks which chat
// the images go to.
//
// Nothing here logs a file's name or contents.
import ImageIO
import UIKit
import UniformTypeIdentifiers
import os

// Info.plist's NSExtensionPrincipalClass names the Objective-C class, so the
// name is pinned rather than left as <module>.ShareViewController.
@objc(AidenShareViewController)
final class ShareViewController: UIViewController {
	private static let log = Logger(
		subsystem: Bundle.main.bundleIdentifier ?? "ca.rbc.aidenstudio.AidenShare", category: "share")
	/// The most images one share takes, as Info.plist's activation rule.
	private static let limit = 10

	private var started = false
	private let lock = NSLock()
	/// Whether an image could not be read or written.
	private var failed = false

	override func viewDidLoad() {
		super.viewDidLoad()
		view.backgroundColor = .clear
		let spinner = UIActivityIndicatorView(style: .medium)
		spinner.startAnimating()
		let label = UILabel()
		label.text = "Sending to Aiden…"
		label.font = .preferredFont(forTextStyle: .subheadline)
		label.adjustsFontForContentSizeCategory = true
		label.textColor = .secondaryLabel
		let row = UIStackView(arrangedSubviews: [spinner, label])
		row.axis = .horizontal
		row.alignment = .center
		row.spacing = 10
		row.translatesAutoresizingMaskIntoConstraints = false
		let card = UIVisualEffectView(effect: UIBlurEffect(style: .systemMaterial))
		card.layer.cornerRadius = 16
		card.layer.cornerCurve = .continuous
		card.clipsToBounds = true
		card.translatesAutoresizingMaskIntoConstraints = false
		card.contentView.addSubview(row)
		view.addSubview(card)
		NSLayoutConstraint.activate([
			row.leadingAnchor.constraint(equalTo: card.contentView.leadingAnchor, constant: 20),
			row.trailingAnchor.constraint(equalTo: card.contentView.trailingAnchor, constant: -20),
			row.topAnchor.constraint(equalTo: card.contentView.topAnchor, constant: 16),
			row.bottomAnchor.constraint(equalTo: card.contentView.bottomAnchor, constant: -16),
			card.centerXAnchor.constraint(equalTo: view.centerXAnchor),
			card.centerYAnchor.constraint(equalTo: view.centerYAnchor),
		])
	}

	override func viewDidAppear(_ animated: Bool) {
		super.viewDidAppear(animated)
		guard !started else { return }
		started = true
		send()
	}

	/// Writes the shared images into a new share in the inbox, then hands it
	/// to Aiden.
	private func send() {
		let providers = (extensionContext?.inputItems as? [NSExtensionItem] ?? [])
			.flatMap { $0.attachments ?? [] }
			.filter { Inbox.representation(of: $0.registeredTypeIdentifiers) != nil }
			.prefix(Self.limit)
		guard !providers.isEmpty else {
			Self.log.error("the share has no image")
			return fail("There are no images to send to Aiden.")
		}
		guard let group = Bundle.main.object(forInfoDictionaryKey: "AidenAppGroup") as? String,
			let inbox = Inbox.directory(group: group),
			let share = try? Inbox.Share(inbox: inbox)
		else {
			Self.log.error("cannot write to the app group's inbox")
			return fail("Aiden could not save these images.")
		}
		let loads = DispatchGroup()
		for (index, provider) in providers.enumerated() {
			loads.enter()
			load(provider, as: index, into: share) { [self] stored in
				if !stored {
					lock.withLock { failed = true }
				}
				loads.leave()
			}
		}
		loads.notify(queue: .main) { [self] in
			guard !lock.withLock({ failed }) else {
				share.discard()
				return fail("Aiden could not read one of these images.")
			}
			do {
				try share.commit()
			} catch {
				Self.log.error("cannot complete the share: \(error.localizedDescription, privacy: .public)")
				share.discard()
				return fail("Aiden could not save these images.")
			}
			Self.log.info("shared \(providers.count) images")
			openAiden { [self] in
				extensionContext?.completeRequest(returningItems: nil)
			}
		}
	}

	/// Stores `provider`'s image as image `index` of `share`; `done` hears
	/// whether it was.
	private func load(
		_ provider: NSItemProvider, as index: Int, into share: Inbox.Share, done: @escaping (Bool) -> Void
	) {
		guard let (type, transcode) = Inbox.representation(of: provider.registeredTypeIdentifiers) else {
			return done(false)
		}
		// The file exists only until the handler returns.
		provider.loadFileRepresentation(forTypeIdentifier: type.identifier) { file, _ in
			if let file {
				return done(Self.store(file as NSURL, provider: provider, type: type, transcode: transcode, as: index, into: share))
			}
			// Some providers register only an object (Markup's edited
			// screenshot: a UIImage), which loadItem hands over.
			provider.loadItem(forTypeIdentifier: type.identifier) { item, error in
				if let error {
					Self.log.error("cannot load an image: \(error.localizedDescription, privacy: .public)")
				}
				done(item.map { Self.store($0, provider: provider, type: type, transcode: transcode, as: index, into: share) } ?? false)
			}
		}
	}

	/// Stores `item` (a file URL, the image's data or a UIImage) as image
	/// `index` of `share`, of `type` as the provider has it.
	private static func store(
		_ item: NSSecureCoding, provider: NSItemProvider, type: UTType, transcode: Bool, as index: Int,
		into share: Inbox.Share
	) -> Bool {
		do {
			switch item {
			case let url as URL:
				let name = Inbox.name(
					suggested: provider.suggestedName ?? url.lastPathComponent, type: transcode ? .jpeg : type)
				if transcode {
					guard let source = CGImageSourceCreateWithURL(url as CFURL, nil) else { throw Inbox.Failure.transcode }
					try share.add(index, transcoding: source, name: name)
				} else {
					try share.add(index, copying: url, name: name)
				}
			case let data as Data:
				let name = Inbox.name(suggested: provider.suggestedName, type: transcode ? .jpeg : type)
				if transcode {
					guard let source = CGImageSourceCreateWithData(data as CFData, nil) else { throw Inbox.Failure.transcode }
					try share.add(index, transcoding: source, name: name)
				} else {
					try share.add(index, data: data, name: name)
				}
			case let image as UIImage:
				guard let data = image.jpegData(compressionQuality: Inbox.quality) else { throw Inbox.Failure.transcode }
				try share.add(index, data: data, name: Inbox.name(suggested: provider.suggestedName, type: .jpeg))
			default:
				log.error("an image arrived as \(String(describing: Swift.type(of: item)), privacy: .public)")
				return false
			}
			return true
		} catch {
			log.error("cannot store an image: \(error.localizedDescription, privacy: .public)")
			return false
		}
	}

	/// Opens aiden://share, then calls `done`. Extensions may not call
	/// UIApplication's open(_:options:completionHandler:), which the compiler
	/// enforces (-application-extension); the application at the end of the
	/// responder chain still opens URLs, so it is called through the runtime.
	private func openAiden(then done: @escaping () -> Void) {
		typealias Open = @convention(c) (
			AnyObject, Selector, NSURL, NSDictionary, (@convention(block) (Bool) -> Void)?
		) -> Void
		let selector = NSSelectorFromString("openURL:options:completionHandler:")
		var responder: UIResponder? = self
		while let current = responder {
			if let application = current as? UIApplication, application.responds(to: selector) {
				let open = unsafeBitCast(application.method(for: selector), to: Open.self)
				open(application, selector, NSURL(string: "aiden://share")!, NSDictionary()) { opened in
					if !opened {
						Self.log.error("cannot open Aiden")
					}
					DispatchQueue.main.async(execute: done)
				}
				return
			}
			responder = current.next
		}
		Self.log.error("no application in the responder chain to open Aiden with")
		done()
	}

	/// Cancels the share, telling the user `message`.
	private func fail(_ message: String) {
		let error = NSError(
			domain: Bundle.main.bundleIdentifier ?? "ca.rbc.aidenstudio.AidenShare", code: 1,
			userInfo: [NSLocalizedDescriptionKey: message])
		extensionContext?.cancelRequest(withError: error)
	}
}
