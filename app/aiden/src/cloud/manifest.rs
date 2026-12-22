//! What the window and the machine tell each other about a sent tab.
//!
//! `manifest.json` in the job directory, written by [`super::job`] (each
//! checkout as [`super::capture`] made it) and read by [`super::apply`]: the
//! tab's checkouts, its panes and the omp conversations that travel.
//! `~/.config/aiden/sent.json` ([`Landed`]), written by apply once all is in
//! place, tells the window where each pane starts and which session file
//! each omp pane resumes.

use std::collections::BTreeMap;

use serde::{Deserialize, Serialize};

use super::environment::{Definition, ProjectKey};

/// A sent tab: the checkouts its panes work in, where each pane starts and
/// the omp conversations that travel.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Manifest {
	/// Every checkout, each with a bundle of its own.
	pub checkouts:     Vec<Checkout>,
	/// The focused pane's checkout, or the first when focus is outside git.
	#[serde(default)]
	pub primary:       usize,
	/// Whether a `github-token` file travels in the job directory.
	pub github:        bool,
	/// The tab's panes in reading order: where each starts on the machine.
	#[serde(default)]
	pub panes:         Vec<Pane>,
	/// The omp conversations, one per omp pane.
	#[serde(default)]
	pub conversations: Vec<Conversation>,
	/// Whether `sign-ins.json` (`omp auth export`) travels.
	#[serde(default)]
	pub sign_ins:      bool,
	/// A discovery: omp drafts the primary checkout's environment in the
	/// first pane ([`super::discover`]).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub discover:      Option<Discover>,
}

/// What a discovery's machine runs: omp on the prompt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Discover {
	/// The rendered prompt, which apply writes to
	/// [`super::discover::PROMPT_FILE`].
	pub prompt:      String,
	/// The omp version installed to run it (this computer's, which exported
	/// the sign-ins).
	pub omp_version: String,
}

/// A captured checkout: the commits its bundle carries and how to rebuild
/// the checkout from them.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Checkout {
	/// The project's name ([`super::project_name`]).
	pub name:        String,
	/// Checkout destination (`~/work/project`, or an environment's absolute
	/// dir). Apply rejects traversal components and existing unprepared
	/// destinations.
	pub dir:         String,
	/// Its bundle's file name in the job directory.
	pub bundle:      String,
	/// The checked-out branch (`main`); `None` on a detached HEAD.
	pub branch:      Option<String>,
	/// HEAD's commit; `None` in a repository without commits.
	pub head:        Option<String>,
	/// The synthetic commit whose tree is the index.
	pub index:       String,
	/// The synthetic commit whose tree is the working tree (untracked and
	/// included ignored files too); its parent is `index`, the bundle's
	/// ref points at it.
	pub worktree:    String,
	/// The remote the machine clones; `None` without one (then `full`).
	pub remote:      Option<Remote>,
	/// The branch's upstream ref on the remote (`refs/heads/main`), when
	/// configured.
	pub merge:       Option<String>,
	/// Whether the bundle carries the whole history (no remote, or the thin
	/// bundle could not be applied) rather than what the remote lacks.
	pub full:        bool,
	/// The git identity to set on the machine where none is set.
	pub user:        Option<GitUser>,
	/// Project instructions and whether this repo came from the snapshot.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub environment: Option<EnvPlan>,
}

/// Environment instructions carried with one checkout.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct EnvPlan {
	/// Portable project identity.
	pub project:    ProjectKey,
	/// Instructions revision.
	pub version:    u64,
	/// Scripts, variables and agent notes.
	pub definition: Definition,
	/// The destination already contains the environment build's repository.
	pub prepared:   bool,
}

/// A git remote to clone from.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Remote {
	/// Its name (`origin`).
	pub name: String,
	/// Its fetch URL.
	pub url:  String,
}

/// A git identity (`user.name`, `user.email`).
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct GitUser {
	/// `user.name`.
	pub name:  String,
	/// `user.email`.
	pub email: String,
}

/// One pane of the sent tab.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Pane {
	/// Its key in [`Landed::panes`] and [`Conversation::pane`] (its place in
	/// reading order).
	pub key: String,
	/// Where it starts (`~/work/pi/src`, `~`, or an environment's absolute dir).
	pub dir: String,
}

/// An omp conversation that travels: `omp session pack`'s archive.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Conversation {
	/// The [`Pane::key`] of the pane that resumes it.
	pub pane:        String,
	/// The archive's file name in the job directory.
	pub archive:     String,
	/// The omp version that packed it (`omp --version`), which the machine
	/// installs to unpack and resume it.
	pub omp_version: String,
}

/// `~/.config/aiden/sent.json`: what apply left where, for the window that
/// opens the tab on the machine.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Landed {
	/// The checkouts, in the manifest's order.
	pub checkouts: Vec<LandedCheckout>,
	/// Each pane by its [`Pane::key`].
	pub panes:     BTreeMap<String, LandedPane>,
	/// Nonfatal setup, maintenance and submodule failures.
	#[serde(default, skip_serializing_if = "Vec::is_empty")]
	pub warnings:  Vec<String>,
}

/// A checkout apply rebuilt.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LandedCheckout {
	/// Its project name.
	pub name: String,
	/// Its absolute path on the machine.
	pub dir:  String,
}

/// Where a pane starts on the machine.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct LandedPane {
	/// Its absolute working directory.
	pub cwd:          String,
	/// The unpacked omp session file it resumes.
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub session_file: Option<String>,
	/// What its shell is typed to resume it (`omp --resume '<file>'`,
	/// quoted for the machine user's login shell).
	#[serde(default, skip_serializing_if = "Option::is_none")]
	pub typed:        Option<String>,
}

#[cfg(test)]
mod tests {
	use super::*;

	fn checkout(name: &str, bundle: &str) -> Checkout {
		Checkout {
			name:        String::from(name),
			dir:         format!("~/work/{name}"),
			bundle:      String::from(bundle),
			branch:      Some(String::from("main")),
			head:        Some("a".repeat(40)),
			index:       "b".repeat(40),
			worktree:    "c".repeat(40),
			remote:      Some(Remote {
				name: String::from("origin"),
				url:  format!("https://github.com/x/{name}.git"),
			}),
			merge:       Some(String::from("refs/heads/main")),
			full:        false,
			user:        Some(GitUser {
				name:  String::from("Ada"),
				email: String::from("ada@example.com"),
			}),
			environment: None,
		}
	}

	#[test]
	fn environment_plans_round_trip_with_primary_selection_and_warnings() {
		use super::super::environment::Size;
		let mut root = checkout("pi", "cloud-0.bundle");
		root.environment = Some(EnvPlan {
			project:    ProjectKey("github.com/team/pi".into()),
			version:    4,
			prepared:   true,
			definition: Definition {
				dir:         "~/pi".into(),
				size:        Size::Small,
				setup:       "setup".into(),
				maintenance: "maintenance".into(),
				start:       "start".into(),
				env:         BTreeMap::from([("PROJECT".into(), "pi".into())]),
				notes:       "Notes".into(),
			},
		});
		let manifest = Manifest {
			checkouts:     vec![checkout("web", "cloud-1.bundle"), root],
			primary:       1,
			github:        false,
			panes:         Vec::new(),
			conversations: Vec::new(),
			sign_ins:      false,
			discover:      None,
		};
		let json = serde_json::to_vec(&manifest).unwrap();
		assert_eq!(serde_json::from_slice::<Manifest>(&json).unwrap(), manifest);
		let landed = Landed { warnings: vec!["maintenance failed".into()], ..Landed::default() };
		assert_eq!(
			serde_json::from_slice::<Landed>(&serde_json::to_vec(&landed).unwrap()).unwrap(),
			landed
		);
	}
	#[test]
	fn a_manifest_without_a_destination_is_rejected() {
		let tab = r#"{"checkouts":[{
			"name":"repo","bundle":"x","branch":null,"head":null,"index":"a","worktree":"b",
			"remote":null,"merge":null,"full":true,"user":null
		}],"github":false}"#;
		assert!(serde_json::from_str::<Manifest>(tab).is_err());
	}

	#[test]
	fn a_tab_with_checkouts_and_conversations_round_trips() {
		let manifest = Manifest {
			checkouts:     vec![checkout("pi", "cloud-0.bundle"), checkout("web", "cloud-1.bundle")],
			primary:       0,
			github:        true,
			panes:         vec![
				Pane { key: String::from("0"), dir: String::from("~/work/pi/src") },
				Pane { key: String::from("1"), dir: String::from("~/work/web") },
				Pane { key: String::from("2"), dir: String::from("~") },
			],
			conversations: vec![
				Conversation {
					pane:        String::from("0"),
					archive:     String::from("conversation-0.tar"),
					omp_version: String::from("18.9.4"),
				},
				Conversation {
					pane:        String::from("1"),
					archive:     String::from("conversation-1.tar"),
					omp_version: String::from("18.10.0+b5"),
				},
			],
			sign_ins:      true,
			discover:      None,
		};
		let json = serde_json::to_string(&manifest).unwrap();
		assert_eq!(serde_json::from_str::<Manifest>(&json).unwrap(), manifest);
	}

	#[test]
	fn a_tab_without_conversations_reads_with_defaults() {
		let manifest = Manifest {
			checkouts:     vec![checkout("pi", "cloud-0.bundle")],
			primary:       0,
			github:        false,
			panes:         Vec::new(),
			conversations: Vec::new(),
			sign_ins:      false,
			discover:      None,
		};
		let json = r#"{"checkouts":[{
			"name":"pi","dir":"~/work/pi","bundle":"cloud-0.bundle","branch":"main",
			"head":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa",
			"index":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb",
			"worktree":"cccccccccccccccccccccccccccccccccccccccc",
			"remote":{"name":"origin","url":"https://github.com/x/pi.git"},
			"merge":"refs/heads/main","full":false,
			"user":{"name":"Ada","email":"ada@example.com"}
		}],"github":false}"#;
		assert_eq!(serde_json::from_str::<Manifest>(json).unwrap(), manifest);
	}

	#[test]
	fn landed_panes_keep_their_session_files() {
		let mut landed = Landed {
			checkouts: vec![LandedCheckout {
				name: String::from("pi"),
				dir:  String::from("/home/user/work/pi"),
			}],
			panes:     BTreeMap::new(),
			warnings:  Vec::new(),
		};
		landed.panes.insert(String::from("0"), LandedPane {
			cwd:          String::from("/home/user/work/pi"),
			session_file: Some(String::from("/home/user/.omp/agent/sessions/x/s.jsonl")),
			typed:        Some(String::from(
				"omp --resume '/home/user/.omp/agent/sessions/x/s.jsonl'",
			)),
		});
		landed.panes.insert(String::from("1"), LandedPane {
			cwd:          String::from("/home/user"),
			session_file: None,
			typed:        None,
		});
		let json = serde_json::to_string(&landed).unwrap();
		assert!(!json.contains("null"), "{json}");
		assert_eq!(serde_json::from_str::<Landed>(&json).unwrap(), landed);
	}
}
