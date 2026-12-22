aiden_i18n::catalog! {
	domain: "aiden-git",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	use aiden_i18n::{Locale, with_locale};

	use super::CATALOG;
	use crate::{
		GitError,
		model::{Record, Whitespace},
	};

	#[test]
	fn validates_catalog() {
		assert_eq!(CATALOG.validate(), Ok(()));
	}

	#[test]
	fn localizes_labels_errors_and_toasts() {
		let error = GitError::PureJj("example-repo".into());
		let record = Record::BranchRename { from: "topic/old".into(), to: "topic/new".into() };
		with_locale(Locale::EN, || {
			assert_eq!(Whitespace::IgnoreSpace.label(), "Ignore whitespace");
			assert_eq!(
				error.to_string(),
				"example-repo is a Jujutsu workspace without a colocated git checkout"
			);
			assert_eq!(record.undo_label(), "Undid rename topic/old → topic/new");
			assert_eq!(record.redo_label(), "Redid rename topic/old → topic/new");
		});
		with_locale(Locale::EN_XA, || {
			assert!(Whitespace::IgnoreSpace.label().starts_with("[Ï"));
			let error = error.to_string();
			assert!(error.starts_with("[example-repo ïš"), "{error}");
			let toast = record.undo_label();
			assert!(toast.starts_with("[Ü"), "{toast}");
			assert!(toast.contains("topic/old → topic/new"), "{toast}");
		});
	}
}
