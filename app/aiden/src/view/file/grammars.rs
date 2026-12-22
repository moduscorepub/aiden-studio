//! On-demand Tree-sitter WebAssembly grammar caching and background downloads
//! from `rbc/aiden-grammars`.

use super::*;

/// Result of a background WebAssembly grammar download.
#[cfg(native)]
pub(super) struct DownloadDone {
	lang:     aiden_ast::Lang,
	result:   Result<PathBuf, String>,
	explicit: bool,
}

/// Window-side tracker for on-demand Tree-sitter WASM grammar downloads.
#[derive(Default)]
pub(super) struct GrammarDownloads {
	#[cfg(native)]
	dir_set:   bool,
	#[cfg(native)]
	attempted: aiden_hash::HashSet<aiden_ast::Lang>,
	#[cfg(native)]
	tx:        Option<flume::Sender<DownloadDone>>,
	#[cfg(native)]
	rx:        Option<flume::Receiver<DownloadDone>>,
}

/// Ensures `aiden_ast`'s cache directory points at `<cache>/grammars`.
#[cfg_attr(not(native), allow(dead_code))]
pub(super) fn ensure_dir(files: &mut Files) {
	#[cfg(native)]
	{
		if files.grammars.dir_set {
			return;
		}
		files.grammars.dir_set = true;
		if let Some(dir) = aiden_os::user::Env::current()
			.cache_dir("Aiden")
			.map(|d| d.join("grammars"))
		{
			aiden_ast::set_grammar_dir(dir);
		}
	}
	#[cfg(wasm)]
	{
		let _ = files;
	}
}

/// Automatically downloads missing WebAssembly grammars for open documents when
/// online lookups are enabled (`settings.files.online`) and the session is not
/// ephemeral/headless.
pub(super) fn maybe_auto_download(app: &mut Aiden) {
	#[cfg(desktop)]
	{
		ensure_dir(&mut app.files);
		if !app.session.settings.files.online || app.session.ephemeral() {
			return;
		}
		let missing: Vec<aiden_ast::Lang> = app
			.files
			.docs
			.iter()
			.filter_map(|d| d.text.as_ref())
			.filter_map(|t| t.borrow().ast_missing_wasm_lang())
			.collect();
		for lang in missing {
			if app.files.grammars.attempted.insert(lang) {
				start_download(app, lang, false);
			}
		}
	}
	#[cfg(not(desktop))]
	{
		let _ = app;
	}
}

/// Explicitly downloads (or retries downloading) the Tree-sitter WebAssembly
/// grammar for the focused file block.
pub(super) fn download_for_focused(app: &mut Aiden, id: u64) {
	#[cfg(desktop)]
	{
		ensure_dir(&mut app.files);
		let lang = app
			.files
			.doc_of_block(id)
			.and_then(|d| d.text.as_ref())
			.and_then(|t| t.borrow().ast_lang());
		let Some(lang) = lang else {
			aiden_kit::toast_level(
				&mut app.ui,
				aiden_kit::ToastLevel::Info,
				"No Tree-sitter grammar for this file",
				"",
			);
			return;
		};
		if lang.is_builtin() {
			aiden_kit::toast_level(
				&mut app.ui,
				aiden_kit::ToastLevel::Info,
				&format!("{} grammar is built in", lang.canonical_name()),
				"",
			);
			return;
		}
		if lang.is_available() {
			if let Some(doc) = app.files.doc_of_block(id).and_then(|d| d.text.clone()) {
				doc.borrow_mut().ast_reload_grammar();
			}
			aiden_kit::toast_level(
				&mut app.ui,
				aiden_kit::ToastLevel::Info,
				&format!("{} grammar is already installed", lang.canonical_name()),
				"",
			);
			return;
		}
		aiden_kit::toast_level(
			&mut app.ui,
			aiden_kit::ToastLevel::Info,
			&format!("Downloading {} grammar…", lang.canonical_name()),
			"rbc/aiden-grammars",
		);
		app.files.grammars.attempted.insert(lang);
		start_download(app, lang, true);
	}
	#[cfg(not(desktop))]
	{
		let _ = (app, id);
	}
}

#[cfg(desktop)]
fn start_download(app: &mut Aiden, lang: aiden_ast::Lang, explicit: bool) {
	let tx = if let Some(tx) = &app.files.grammars.tx {
		tx.clone()
	} else {
		let (tx, rx) = flume::unbounded();
		app.files.grammars.tx = Some(tx.clone());
		app.files.grammars.rx = Some(rx);
		tx
	};
	let waker = app.files.waker.clone();
	aiden_ast::download_grammar_async(lang, explicit, move |res| {
		let _ = tx.send(DownloadDone { lang, result: res.map_err(|e| e.to_string()), explicit });
		waker.wake();
	});
}

/// Drains finished background grammar downloads, reloading open documents of
/// that language and showing a toast for explicit user downloads.
pub(super) fn poll(app: &mut Aiden) -> bool {
	#[cfg(native)]
	{
		let Some(rx) = &app.files.grammars.rx else {
			return false;
		};
		let mut done = Vec::new();
		while let Ok(item) = rx.try_recv() {
			done.push(item);
		}
		if done.is_empty() {
			return false;
		}
		for item in done {
			match item.result {
				Ok(_) => {
					for doc in &app.files.docs {
						if let Some(text) = &doc.text {
							let mut doc = text.borrow_mut();
							if doc.ast_lang() == Some(item.lang) {
								doc.ast_reload_grammar();
							}
						}
					}
					if item.explicit {
						aiden_kit::toast_level(
							&mut app.ui,
							aiden_kit::ToastLevel::Info,
							&format!("Installed {} grammar", item.lang.canonical_name()),
							"",
						);
					}
				},
				Err(err) => {
					tracing::warn!(
						language = item.lang.canonical_name(),
						%err,
						"tree-sitter wasm grammar download failed"
					);
					if item.explicit {
						aiden_kit::toast_level(
							&mut app.ui,
							aiden_kit::ToastLevel::Error,
							&format!("Could not download {} grammar", item.lang.canonical_name()),
							&err,
						);
					}
				},
			}
		}
		true
	}
	#[cfg(wasm)]
	{
		let _ = app;
		false
	}
}
