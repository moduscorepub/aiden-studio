use super::*;

#[cfg(desktop)]
#[test]
fn page_routes_follow_forwarding_and_reused_host_slots() {
	use crate::{
		daemon::{
			client::{self, Welcome},
			identity::Identity,
			wire,
		},
		session::Session,
		settings::{RemoteLocalhost, Settings},
	};

	let mut session = Session::new(Settings::default(), std::env::temp_dir(), true);
	let attach = |session: &mut Session, address: &str| {
		let (client, _) = client::recording(wire::VERSION, None);
		let welcome = Welcome {
			ids:      1 << 20,
			layout:   None,
			identity: Identity::local(),
			conn:     1,
			build:    None,
			version:  wire::VERSION,
			plugins:  None,
			window:   None,
		};
		let id = session
			.attach_client(address, client.clone(), welcome)
			.expect("a host");
		(id, client)
	};
	let mut cache = Rc::default();
	let (slot, first) = attach(&mut session, "box");
	session.settings.remote_localhost = RemoteLocalhost::Host;
	let routes = Routes::snapshot(&mut cache, &session);
	assert!(Rc::ptr_eq(&routes, &Routes::snapshot(&mut cache, &session)));
	session.settings.remote_localhost = RemoteLocalhost::ThisMachine;
	let local = Routes::snapshot(&mut cache, &session);
	assert_eq!(local.localhost, RemoteLocalhost::ThisMachine);
	assert!(local.hosts[&slot].client.same(&first));

	// The same slot and incarnation can name a different link entirely.
	session.detach_host(slot);
	let (reused, second) = attach(&mut session, "other");
	assert_eq!(reused, slot);
	assert!(
		Routes::snapshot(&mut cache, &session).hosts[&slot]
			.client
			.same(&second)
	);
	session.detach_host(slot);
	assert!(Routes::snapshot(&mut cache, &session).hosts.is_empty());
}

const RECORDING: &str = r##"{"t":1,"dir":"out","verb":"o","body":{"id":"s:1","mode":"inline"}}
{"t":1,"dir":"out","verb":"t","body":{"sf":"s:1","dark":{"accent":"#8abeb7"}}}
{"t":2,"dir":"in","verb":"e","body":{"ev":"ack","sf":"s:1","s":1}}
{"t":3,"dir":"out","verb":"f","body":{"sf":"s:1","s":1,"ops":[]}}
{"t":4,"dir":"out","verb":"b","params":{"id":"x"},"body":"<4 base64 chars>"}
{"t":4,"dir":"out","verb":"b","params":{"id":"y","mime":"image/png"},"body":"QUJD"}
{"t":5,"dir":"out","verb":"f","body":{"sf":"s:1","s":2,"ops":[]}}
{"t":6,"dir":"out","verb":"x","body":{"id":"s:1","keep":true}}
"##;

/// The bytes `surface-play` feeds at once: every message's, in order.
fn replay(recording: &str, from: Option<&Mark>, until: Option<&Mark>) -> Result<Vec<u8>, String> {
	Ok(messages(recording, from, until)?
		.into_iter()
		.flat_map(|(_, bytes)| bytes)
		.collect())
}

#[test]
fn double_left_reenters_the_tray_as_soon_as_an_agent_hands_back_focus() {
	use aiden_ui::InputEvent;
	use aiden_window::Doc;

	use crate::{
		session::{Session, tests::heard_pane},
		settings::Settings,
	};

	let settings = Settings { shell: String::from("/bin/sh"), ..Settings::default() };
	let mut app = Aiden::new(Session::new(settings, std::env::temp_dir(), true));
	app.session.set_wake(aiden_thread::Wake::Noop);
	app.ui.set_viewport(1280.0, 800.0, 1.0);
	let pane = app.session.focus_id().unwrap();
	let (_inbox, written) = heard_pane(&mut app.session, pane);
	let recording = include_str!("../../../goldens/fixtures/omp-tray-viewing.jsonl");
	let first = "1".parse().unwrap();
	let term = app.session.pane_mut(pane).unwrap().term.as_mut().unwrap();
	term
		.screen_mut()
		.feed(&replay(recording, None, Some(&first)).unwrap());
	let draw = |app: &mut Aiden| {
		app.render();
		app.ui.dispatch_pending();
		app.drain_deferred();
		crate::view::keys::publish(app);
	};
	let press = |app: &mut Aiden, key| {
		let mods = Modifiers::default();
		let physical = Default::default();
		app.ui()
			.handle_input(InputEvent::KeyDown { key, mods, physical, repeat: false });
		app.ui()
			.handle_input(InputEvent::KeyUp { key, mods, physical });
		app.stage.reclaim_terms(&mut app.session);
		app.drain_deferred();
	};
	let in_tray = |app: &Aiden| app.stage.surfaces(pane).unwrap().tray_focused(&app.ui);

	draw(&mut app);
	press(&mut app, Key::Left);
	press(&mut app, Key::Left);
	assert!(in_tray(&app));
	press(&mut app, Key::Right);
	press(&mut app, Key::Enter);
	let term = app.session.pane_mut(pane).unwrap().term.as_mut().unwrap();
	term
		.screen_mut()
		.feed(&replay(recording, Some(&first), Some(&"2".parse().unwrap())).unwrap());
	draw(&mut app);
	assert!(in_tray(&app));

	// Both Left presses can arrive before another frame publishes the new focus.
	press(&mut app, Key::Down);
	assert!(app.stage.grid(&app.ui, pane).unwrap().focused(&app.ui));
	press(&mut app, Key::Left);
	press(&mut app, Key::Left);
	assert!(in_tray(&app));

	// Now start with the composer published. Switch again and type before
	// the next frame publishes the tray.
	press(&mut app, Key::Down);
	draw(&mut app);
	press(&mut app, Key::Left);
	press(&mut app, Key::Left);
	press(&mut app, Key::Right);
	press(&mut app, Key::Enter);
	assert!(in_tray(&app));
	written.lock().clear();
	let key = Key::Char('a');
	let mods = Modifiers::default();
	let physical = Default::default();
	assert!(
		!app
			.ui()
			.handle_input(InputEvent::KeyDown { key, mods, physical, repeat: false })
	);
	assert!(app.stage.grid(&app.ui, pane).unwrap().focused(&app.ui));
	app.ui().handle_input(InputEvent::Text("a".into()));
	app.ui()
		.handle_input(InputEvent::KeyUp { key, mods, physical });
	app.stage.reclaim_terms(&mut app.session);
	app.drain_deferred();
	assert_eq!(&*written.lock(), b"a");
}

fn verbs(bytes: &[u8]) -> Vec<String> {
	String::from_utf8_lossy(bytes)
		.split("\x1b_asp;")
		.skip(1)
		.map(|m| m.split(';').next().unwrap_or_default().to_owned())
		.collect()
}

#[test]
fn replays_only_what_the_program_sent_between_the_bounds() {
	let all = replay(RECORDING, None, None).expect("replays");
	// A blob kept as its size only is dropped; one with its data replays with
	// its params.
	assert_eq!(verbs(&all), ["o", "t", "f", "b", "f", "x"]);
	assert!(String::from_utf8_lossy(&all).contains("\x1b_asp;b;id=y;mime=image/png;QUJD\x1b\\"));
	let mark = |w: &str| w.parse::<Mark>().expect("mark");
	assert_eq!(verbs(&replay(RECORDING, None, Some(&mark("1"))).expect("replays")), ["o", "t", "f"]);
	assert_eq!(verbs(&replay(RECORDING, None, Some(&mark("s:1#2"))).expect("replays")), [
		"o", "t", "f", "b", "f"
	]);
	// Another surface's frame 1 never matches.
	assert_eq!(verbs(&replay(RECORDING, None, Some(&mark("s:2#1"))).expect("replays")), [
		"o", "t", "f", "b", "f", "x"
	]);
	// `from` continues after that frame, never reopening the surface.
	assert_eq!(verbs(&replay(RECORDING, Some(&mark("1")), None).expect("replays")), ["b", "f", "x"]);
	assert!(replay("not json", None, None).is_err());
}

#[test]
fn messages_keep_their_recorded_times() {
	let times = |recording: &str| -> Vec<f64> {
		messages(recording, None, None)
			.expect("replays")
			.into_iter()
			.map(|(t, _)| t)
			.collect()
	};
	// The `in` ack (t 2) and the size-only blob are not played.
	assert_eq!(times(RECORDING), [1.0, 1.0, 3.0, 4.0, 5.0, 6.0]);
	// A hand-written line without a time plays with the previous one.
	let osc = r#"{"t":7,"dir":"out","verb":"osc","body":"2;omp"}
{"dir":"out","verb":"f","body":{"sf":"s:1","s":3,"ops":[]}}"#;
	assert_eq!(times(osc), [7.0, 7.0]);
	// A `pty` line prints its body as it is, at its time.
	let pty = r#"{"t":9,"dir":"out","verb":"pty","body":"\u001b[6 q"}"#;
	assert_eq!(messages(pty, None, None), Ok(vec![(9.0, b"\x1b[6 q".to_vec())]));
}

#[test]
fn long_bodies_go_out_in_chunks_that_join_back() {
	let text = "x".repeat(CHUNK * 2);
	let line = json!({"dir": "out", "verb": "f", "body": {"sf": "s:1", "s": 1, "ops": [["text", "a", "append", text]]}});
	let bytes = replay(&line.to_string(), None, None).expect("replays");
	let messages: Vec<String> = String::from_utf8_lossy(&bytes)
		.split("\x1b\\")
		.filter(|m| !m.is_empty())
		.map(str::to_owned)
		.collect();
	assert_eq!(messages.len(), 3);
	assert!(messages[0].starts_with("\x1b_asp;f;c=p1;m=1;"));
	assert!(!messages[2].contains("m=1"));
	let joined: String = messages
		.iter()
		.map(|m| {
			let rest = m.strip_prefix("\x1b_asp;f;c=p1;").unwrap_or_default();
			rest.strip_prefix("m=1;").unwrap_or(rest)
		})
		.collect();
	assert_eq!(serde_json::from_str::<Value>(&joined).ok(), Some(line["body"].clone()));
}

#[test]
fn chunks_never_start_with_a_parameter_shaped_segment() {
	use aiden_term::{Config, Screen};
	let marker = "abc=def;ghi";
	let frame = |text: &str| {
		json!({"sf": "s:1", "s": 1, "ops": [
			["add", "t", "s:1", null, {"id": "t", "k": "text", "p": {"text": text}}],
		]})
	};
	// Pad the text so a fixed-size cut lands right on the marker.
	let at = frame(marker).to_string().find(marker).expect("the marker");
	let text = format!("{}{marker}", ".".repeat(CHUNK - at));
	let open = json!({"dir": "out", "verb": "o", "body": {"id": "s:1", "mode": "screen"}});
	let line = json!({"dir": "out", "verb": "f", "body": frame(&text)});
	let bytes = replay(&format!("{open}\n{line}"), None, None).expect("replays");
	let mut screen = Screen::with_config(80, 24, Config { surfaces: true, ..Config::default() });
	screen.feed(&bytes);
	let surface = screen
		.surfaces()
		.iter()
		.find(|s| s.is_open())
		.expect("open surface");
	assert_eq!(surface.doc().node_text("t"), Some(text.as_str()));
}

#[test]
fn an_activated_lens_row_names_its_file() {
	use aiden_term::{Config, Screen};

	let path = |p: &str| json!({"t": p, "s": "path", "href": format!("file:///r/{p}")});
	let item = |id: &str, label: Value| json!({"id": id, "k": "item", "p": {"label": label}});
	let frame = json!({"sf": "s:1", "s": 1, "ops": [["add", "r", "s:1", null, {"id": "r", "k": "col", "c": [
		{"id": "l", "k": "list", "c": [
			item("plain", json!([path("a.rs")])),
			// A rename names its new path last.
			item("moved", json!([path("old.rs"), {"t": " → ", "s": "muted"}, path("new.rs")])),
			item("text", json!([{"t": "no file"}])),
			// A home path stays as written, for the pane's host to expand.
			item("home", json!([{"t": "n.md", "s": "path", "href": "~/n.md"}])),
			item("web", json!([{"t": "site", "href": "https://example.com/a"}])),
		]},
		{"id": "t", "k": "table", "p": {"rows": [
			{"id": "r0", "cells": {"name": {"spans": [path("t.rs")]}}},
		]}},
	]}]]});
	let open = json!({"dir": "out", "verb": "o", "body": {"id": "s:1", "mode": "screen"}});
	let line = json!({"dir": "out", "verb": "f", "body": frame});
	let bytes = replay(&format!("{open}\n{line}"), None, None).expect("replays");
	let mut screen = Screen::with_config(80, 24, Config { surfaces: true, ..Config::default() });
	screen.feed(&bytes);
	let doc = screen
		.surfaces()
		.iter()
		.find(|s| s.is_open())
		.expect("open surface")
		.doc();
	let ev = |ev: &str, id: &str, item: &str| json!({"ev": ev, "id": id, "item": item});
	let file = |e: Value| activated_file(doc, &e);
	assert_eq!(file(ev("activate", "l", "plain")).as_deref(), Some("file:///r/a.rs"));
	assert_eq!(file(ev("activate", "l", "moved")).as_deref(), Some("file:///r/new.rs"));
	assert_eq!(file(ev("activate", "t", "r0")).as_deref(), Some("file:///r/t.rs"));
	assert_eq!(file(ev("activate", "l", "text")), None);
	assert_eq!(file(ev("activate", "l", "home")).as_deref(), Some("~/n.md"));
	assert_eq!(file(ev("activate", "l", "web")), None);
	assert_eq!(file(ev("select", "l", "plain")), None);
	assert_eq!(file(ev("activate", "l", "gone")), None);
}

#[test]
fn parses_bounds_and_pace() {
	// An absolute path reads as given (a relative one resolves under the
	// crate).
	let play: Play = "surface-play /a.jsonl from 3 until s:2#9"
		.parse()
		.expect("parses");
	let Play::Recording { from, until, paced, .. } = &play else {
		panic!("a recording played at once: {play:?}");
	};
	assert_eq!(*from, Some(Mark { sf: None, seq: 3 }));
	assert_eq!(*until, Some(Mark { sf: Some(String::from("s:2")), seq: 9 }));
	assert!(!paced);
	assert_eq!(play.to_string(), "surface-play /a.jsonl from 3 until s:2#9");
	assert!("surface-play /a.jsonl until".parse::<Play>().is_err());
	assert!("surface-play".parse::<Play>().is_err());
	// `paced` takes an optional speed, after the bounds.
	let pace = |line: &str| line.parse::<Play>().map(|p| p.pace());
	assert_eq!(pace("surface-play /a.jsonl paced"), Ok(Some(1.0)));
	assert_eq!(pace("surface-play /a.jsonl from 3 paced 4"), Ok(Some(4.0)));
	assert_eq!(pace("surface-play /a.jsonl until 3 paced 0.5"), Ok(Some(0.5)));
	assert!(pace("surface-play /a.jsonl paced 0").is_err());
	assert!(pace("surface-play /a.jsonl paced -2").is_err());
	let play: Play = "surface-play /a.jsonl until s:1#4 paced 2"
		.parse()
		.expect("parses");
	assert_eq!(play.to_string(), "surface-play /a.jsonl until s:1#4 paced 2");
}
