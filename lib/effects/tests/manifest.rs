//! The compiler's effect grammars agree with the live plugin registry.

use aiden_ui::css::{
	Property, filter_fn, image_fn, parse_value,
	syntax::{Extensions, FunctionKind, ValueSyntax},
};

#[test]
fn compiled_effects_match_registered_grammars() {
	<aiden_effects::Effects as aiden_ui::Plugin>::register();
	let mut extensions = Extensions::default();
	extensions.effects();
	assert!(!extensions.properties.is_empty() && !extensions.functions.is_empty());
	for extension in &extensions.properties {
		let property = Property::from_name(extension.name)
			.unwrap_or_else(|| panic!("`{}` is not registered", extension.name));
		for sample in extension.syntax.samples().unwrap_or_default() {
			assert!(
				parse_value(property, &sample).is_ok(),
				"`{}: {sample}` matches `{}` but the registered parser refuses it",
				extension.name,
				extension.syntax
			);
		}
		if extension.syntax != ValueSyntax::Universal {
			// The initial value is in the grammar the linker holds sheets to.
			let initial = property
				.initial_css()
				.unwrap_or_else(|| panic!("`{}` has an initial value", extension.name));
			assert!(
				extension.syntax.matches(initial),
				"`{}`'s initial value `{initial}` is outside `{}`",
				extension.name,
				extension.syntax
			);
		}
	}
	for (name, kind) in &extensions.functions {
		let registered = match kind {
			FunctionKind::Image => image_fn(name).is_some(),
			FunctionKind::Filter => filter_fn(name).is_some(),
		};
		assert!(registered, "`{name}()` is not registered as a {kind:?} function");
	}
}
