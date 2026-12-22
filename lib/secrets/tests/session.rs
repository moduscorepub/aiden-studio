//! The store [`aiden_secrets::boot`] picks for headless sessions, and the
//! [`Accounts`] extension's `secrets` word.

use std::path::PathBuf;

use serde_json::json;
use aiden_harness::{Harness, Session, Viewport, scenario::NoWorld};
use aiden_platform as platform;
use aiden_secrets::{Accounts, Secrets};
use aiden_ui::{Document, EventKind};
use aiden_window::{App, Doc, Extensions, Mode};

/// A document that keeps a secret from a button.
struct Keeper {
	/// The UI.
	ui:      Document,
	/// Its secure storage, taken at boot.
	secrets: Secrets,
}

impl Doc for Keeper {
	fn ui(&mut self) -> &mut Document {
		&mut self.ui
	}
}

impl Harness for Keeper {
	type World = NoWorld<Self>;
}

impl App for Keeper {
	const ID: &'static str = "com.example.keeper";
	const NAME: &'static str = "keeper";

	fn window() -> platform::WindowOptions {
		platform::WindowOptions::default()
	}

	fn extensions<D: Doc>() -> Extensions<D> {
		Extensions::default().with(Accounts)
	}

	fn boot(_: &[String], mode: Mode) -> Result<Self, String> {
		aiden_secrets::boot(mode);
		let mut ui = Document::new();
		ui.add_sheet("keeper.css", "div{height:50px}");
		let body = ui.body();
		let keep = ui.create(aiden_ui::Tag::Div);
		ui.append(body, keep);
		ui.add_class(keep, "keep");
		let secrets = aiden_secrets::secrets();
		let store = secrets.clone();
		ui.on(keep, EventKind::Click, move |_, _| {
			store
				.set("token", b"s3cret")
				.expect("the headless store takes it");
		});
		Ok(Self { ui, secrets })
	}
}

#[test]
fn headless_secrets_stay_in_memory_per_boot() {
	let mut session = Session::<Keeper>::new(Vec::new()).expect("a GPU");
	let viewport = Viewport { width: 400.0, height: 300.0, scale: 1.0 };
	session
		.open("keep", PathBuf::new(), viewport, false, "")
		.expect("boots");
	session.control("click .keep").0.expect("keeps a secret");
	let accounts = session
		.control("secrets")
		.0
		.expect("secrets")
		.expect("json");
	assert_eq!(accounts, json!(["token"]), "account names only");
	let secrets = session.app().secrets.clone();
	assert_eq!(secrets.get("token"), Ok(Some(b"s3cret".to_vec())));
	let cipher = secrets.encrypt(b"plain").expect("encrypts");
	assert_ne!(cipher, b"plain");
	assert_eq!(secrets.decrypt(&cipher), Ok(b"plain".to_vec()));
	assert!(secrets.decrypt(b"plain").is_err(), "foreign ciphertext is refused");
	assert_eq!(secrets.delete("token"), Ok(true));
	assert_eq!(secrets.get("token"), Ok(None));

	secrets.set("left", b"over").expect("stores");
	session
		.open("again", PathBuf::new(), viewport, false, "")
		.expect("boots again");
	assert_eq!(session.app().secrets.get("left"), Ok(None), "every boot starts empty");
	let accounts = session
		.control("secrets")
		.0
		.expect("secrets")
		.expect("json");
	assert_eq!(accounts, json!([]));
	assert_eq!(
		session.control("secrets token").0,
		Err("secrets: expected 0 argument(s), got 1".to_owned())
	);
}
