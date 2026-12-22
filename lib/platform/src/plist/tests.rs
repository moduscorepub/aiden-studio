use std::collections::BTreeMap;

use quick_xml::{Reader, events::Event, name::QName};
use serde::Serialize;
use serde_json::{Map, Value, json};
use aiden_encoding::base64::{Engine as _, STANDARD};

use super::*;

/// Reads the XML wire format independently of the serializer, ignoring layout.
fn parse(xml: &str) -> Value {
	fn value(reader: &mut Reader<&[u8]>) -> Value {
		loop {
			match reader.read_event().unwrap() {
				Event::Start(start) => match start.name().as_ref() {
					"plist" => {},
					"dict" => {
						let mut entries = Map::new();
						loop {
							match reader.read_event().unwrap() {
								Event::Start(key) if key.name() == QName("key") => {
									let key = reader.read_text(QName("key")).unwrap();
									let key = quick_xml::escape::unescape(&key).unwrap().into_owned();
									assert!(entries.insert(key, value(reader)).is_none(), "duplicate key");
								},
								Event::End(end) if end.name() == QName("dict") => break,
								event => panic!("expected dictionary key, got {event:?}"),
							}
						}
						return Value::Object(entries);
					},
					"array" => {
						let mut items = Vec::new();
						loop {
							let mut next = reader.clone();
							if let Event::End(end) = next.read_event().unwrap()
								&& end.name() == QName("array")
							{
								*reader = next;
								return Value::Array(items);
							}
							items.push(value(reader));
						}
					},
					"string" | "integer" | "real" | "data" => {
						let text = reader.read_text(start.name()).unwrap();
						return match start.name().as_ref() {
							"string" => json!(quick_xml::escape::unescape(&text).unwrap()),
							"integer" | "real" => serde_json::from_str(&text).unwrap(),
							"data" => json!(STANDARD.decode(text.as_bytes()).unwrap()),
							_ => unreachable!(),
						};
					},
					name => panic!("unexpected plist tag {name:?}"),
				},
				Event::Empty(tag) => {
					return match tag.name().as_ref() {
						"true" => json!(true),
						"false" => json!(false),
						"dict" => json!({}),
						"array" => json!([]),
						name => panic!("unexpected empty plist tag {name:?}"),
					};
				},
				Event::Decl(_) | Event::DocType(_) => {},
				event => panic!("expected plist value, got {event:?}"),
			}
		}
	}
	let mut reader = Reader::from_str(xml);
	reader.config_mut().trim_text(true);
	value(&mut reader)
}

fn app() -> AppIdentity {
	AppIdentity {
		id:     "ca.rbc.aidenstudio.example".into(),
		name:   "Example & Co".into(),
		icon:   None,
		bundle: crate::BundleConfig::DEFAULT,
	}
}

fn base_info() -> Value {
	json!({
		"CFBundleIdentifier": "ca.rbc.aidenstudio.example",
		"CFBundleName": "Example & Co",
		"CFBundleDisplayName": "Example & Co",
		"CFBundleExecutable": "example",
		"CFBundlePackageType": "APPL",
		"CFBundleShortVersionString": "1",
		"CFBundleVersion": "1",
		"CFBundleInfoDictionaryVersion": "6.0",
		"LSMinimumSystemVersion": "13.0",
		"NSHighResolutionCapable": true,
		"NSSupportsAutomaticGraphicsSwitching": true
	})
}

fn expected_agent(arguments: Value) -> Value {
	json!({
		"Label": "ca.rbc.aidenstudio.example.daemon",
		"BundleProgram": "Contents/MacOS/example",
		"ProgramArguments": arguments,
		"AssociatedBundleIdentifiers": ["ca.rbc.aidenstudio.example"],
		"ProcessType": "Interactive",
		"AbandonProcessGroup": true,
		"MaterializeDatalessFiles": true
	})
}

#[test]
fn default_bundle_and_agent_contract() {
	assert_eq!(
		parse(&info_plist(&app(), &Associations::default(), "example", "1", None)),
		base_info()
	);
	assert_eq!(
		parse(&agent_plist(&app(), &Agent::new("daemon", &[]), "example")),
		expected_agent(json!(["example"]))
	);
}

#[test]
fn configured_bundle_and_agent_contract() {
	let app = AppIdentity {
		bundle: crate::BundleConfig {
			usage: &[("NSMicrophoneUsageDescription", "Programs <run> here")],
			..crate::BundleConfig::DEFAULT
		},
		..app()
	};
	let associations = Associations {
		schemes:    vec![UrlScheme { scheme: "example".into(), name: "Example link".into() }],
		file_types: vec![
			FileType {
				name:       "Example workspace".into(),
				extensions: vec!["example".into()],
				mime_types: Vec::new(),
				role:       FileRole::Editor,
				uti:        Some("ca.rbc.aidenstudio.example.workspace".into()),
				icon:       Some("assets/doc.icns".into()),
			},
			FileType {
				name:       "Markdown".into(),
				extensions: vec!["md".into()],
				mime_types: vec!["text/markdown".into()],
				role:       FileRole::Viewer,
				uti:        None,
				icon:       None,
			},
		],
		folders:    true,
	};
	let mut expected = base_info();
	expected["CFBundleIconFile"] = json!("Example");
	expected["NSMicrophoneUsageDescription"] = json!("Programs <run> here");
	expected["CFBundleURLTypes"] = json!([{
		"CFBundleURLName": "Example link", "CFBundleTypeRole": "Viewer", "CFBundleURLSchemes": ["example"]
	}]);
	expected["CFBundleDocumentTypes"] = json!([
		{"CFBundleTypeName": "Example workspace", "CFBundleTypeRole": "Editor", "LSHandlerRank": "Owner",
		 "LSItemContentTypes": ["ca.rbc.aidenstudio.example.workspace"], "CFBundleTypeIconFile": "doc.icns"},
		{"CFBundleTypeName": "Markdown", "CFBundleTypeRole": "Viewer", "LSHandlerRank": "Alternate",
		 "CFBundleTypeExtensions": ["md"], "CFBundleTypeMIMETypes": ["text/markdown"]},
		{"CFBundleTypeName": "Folder", "CFBundleTypeRole": "Viewer", "LSHandlerRank": "Alternate", "LSItemContentTypes": ["public.folder"]}
	]);
	expected["NSServices"] = json!([{
		"NSMenuItem": {"default": "Open in Example & Co"}, "NSMessage": "openFolders",
		"NSPortName": "Example & Co", "NSRequiredContext": {}, "NSSendFileTypes": ["public.folder"]
	}]);
	expected["UTExportedTypeDeclarations"] = json!([{
		"UTTypeIdentifier": "ca.rbc.aidenstudio.example.workspace", "UTTypeDescription": "Example workspace",
		"UTTypeConformsTo": ["public.data"], "UTTypeTagSpecification": {"public.filename-extension": ["example"]},
		"UTTypeIconFile": "doc.icns"
	}]);
	assert_eq!(parse(&info_plist(&app, &associations, "example", "1", Some("Example"))), expected);
	assert_eq!(
		parse(&agent_plist(&app, &Agent::new("daemon", &["daemon", "--quiet"]), "example")),
		expected_agent(json!(["example", "daemon", "--quiet"]))
	);
}

#[test]
fn the_apps_mac_policy_and_own_keys_are_declared() {
	let app = AppIdentity {
		bundle: crate::BundleConfig {
			mac: crate::MacBundle {
				min_version: "14.0",
				web_content_arbitrary_loads: true,
				one_time_codes_need_content_type: true,
				plist: &[
					("LSUIElement", PlistValue::Bool(true)),
					("ExampleLevel", PlistValue::Integer(3)),
					("ExampleNames", PlistValue::Array(&[PlistValue::String("a & b")])),
					("ExampleDict", PlistValue::Dict(&[("Key", PlistValue::String("v"))])),
				],
				..crate::MacBundle::DEFAULT
			},
			..crate::BundleConfig::DEFAULT
		},
		..app()
	};
	let mut expected = base_info();
	expected["LSMinimumSystemVersion"] = json!("14.0");
	expected["NSAutoFillRequiresTextContentTypeForOneTimeCodeOnMac"] = json!(true);
	expected["NSAppTransportSecurity"] = json!({"NSAllowsArbitraryLoadsInWebContent": true});
	expected["LSUIElement"] = json!(true);
	expected["ExampleLevel"] = json!(3);
	expected["ExampleNames"] = json!(["a & b"]);
	expected["ExampleDict"] = json!({"Key": "v"});
	assert_eq!(parse(&info_plist(&app, &Associations::default(), "example", "1", None)), expected);
}

#[test]
fn a_daemon_runs_as_root_when_its_socket_is_used() {
	assert_eq!(
		parse(&daemon_plist(&app(), &Daemon::new("helper", &["sandbox", "--helper"]), "example")),
		json!({
			"Label": "ca.rbc.aidenstudio.example.helper",
			"BundleProgram": "Contents/MacOS/example",
			"ProgramArguments": ["example", "sandbox", "--helper"],
			"AssociatedBundleIdentifiers": ["ca.rbc.aidenstudio.example"],
			"Sockets": {"Listener": {
				"SockPathName": "/var/run/ca.rbc.aidenstudio.example.helper.sock",
				"SockPathMode": 438
			}}
		})
	);
}

#[test]
fn login_agent_runs_at_load() {
	let mut expected = expected_agent(json!(["example", "daemon", "--login"]));
	expected["Label"] = json!("ca.rbc.aidenstudio.example.login");
	expected["RunAtLoad"] = json!(true);
	assert_eq!(
		parse(&agent_plist(&app(), &Agent::login("login", &["daemon", "--login"]), "example")),
		expected
	);
}

#[test]
fn the_helper_is_a_background_app_of_its_own_and_agents_run_as_the_app() {
	assert_eq!(helper_bundle(&app()), None);
	assert_eq!(helper_plist(&app(), "example", "1", None), None);
	let app = AppIdentity {
		bundle: crate::BundleConfig {
			usage: &[("NSMicrophoneUsageDescription", "Programs <run> here")],
			mac: crate::MacBundle { helper: Some("Tray"), ..crate::MacBundle::DEFAULT },
			..crate::BundleConfig::DEFAULT
		},
		..app()
	};
	assert_eq!(helper_bundle(&app).as_deref(), Some("Contents/Helpers/Example & Co Tray.app"));
	assert_eq!(
		parse(&agent_plist(&app, &Agent::new("daemon", &["daemon"]), "example")),
		expected_agent(json!(["example", "daemon"]))
	);
	let mut info = base_info();
	info["CFBundleIdentifier"] = json!("ca.rbc.aidenstudio.example.tray");
	info["CFBundleName"] = json!("Example & Co Tray");
	info["CFBundleDisplayName"] = json!("Example & Co Tray");
	info["CFBundleIconFile"] = json!("example");
	info["LSBackgroundOnly"] = json!(true);
	for window_key in ["NSHighResolutionCapable", "NSSupportsAutomaticGraphicsSwitching"] {
		info
			.as_object_mut()
			.expect("a dictionary")
			.remove(window_key);
	}
	let helper = helper_plist(&app, "example", "1", Some("example")).expect("the helper's plist");
	assert_eq!(parse(&helper), info);
}

#[test]
fn nested_values_preserve_strings_numbers_and_bytes() {
	struct Bytes;
	impl Serialize for Bytes {
		fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
			serializer.serialize_bytes(&[0, 1, 127, 255])
		}
	}
	let text = "<&\"'>\r\n\t雪";
	let input =
		BTreeMap::from([(text, (i64::MIN, u64::MAX, -1.25, true, false, Some(text), Bytes))]);
	assert_eq!(
		parse(&ser::to_string(&input).unwrap()),
		json!({text: [i64::MIN, u64::MAX, -1.25, true, false, text, [0, 1, 127, 255]]})
	);
}

#[test]
fn enums_use_externally_tagged_plist_values() {
	#[derive(Serialize)]
	enum Choice {
		Unit,
		Newtype(u8),
		Tuple(bool, &'static str),
		Struct { value: u8 },
	}
	let values =
		[Choice::Unit, Choice::Newtype(7), Choice::Tuple(false, "<&>"), Choice::Struct { value: 9 }];
	assert_eq!(
		parse(&ser::to_string(&values).unwrap()),
		json!(["Unit", {"Newtype": 7}, {"Tuple": [false, "<&>"]}, {"Struct": {"value": 9}}])
	);
}

#[test]
fn unrepresentable_values_and_non_string_keys_are_errors() {
	assert!(ser::to_string(&None::<bool>).is_err());
	assert!(ser::to_string(&()).is_err());
	assert!(ser::to_string(&f64::NAN).is_err());
	assert!(ser::to_string(&f32::INFINITY).is_err());
	assert!(ser::to_string(&(i128::from(i64::MIN) - 1)).is_err());
	assert!(ser::to_string(&(u128::from(u64::MAX) + 1)).is_err());
	assert!(matches!(ser::to_string(&BTreeMap::from([(1, "not a key")])), Err(ser::Error::Key)));
	assert!(matches!(ser::to_string(&BTreeMap::from([(["nested"], true)])), Err(ser::Error::Key)));
}
