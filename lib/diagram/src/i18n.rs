aiden_i18n::catalog! {
	domain: "aiden-diagram",
	files: ["locales/messages.toml"],
}

#[cfg(test)]
mod tests {
	#[test]
	fn validates_catalog() {
		super::CATALOG.validate().unwrap();
	}
}
