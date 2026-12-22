//! The pre-config-option model picker some agents still speak instead of a
//! `model` config option.
//!
//! A `models: {availableModels: [{modelId, name, description?}],
//! currentModelId}` state on `session/new|load|resume` results (Gemini,
//! Qwen, `OpenCode`) or on `initialize._meta.modelState` (Grok), switched
//! with [`SET_MODEL`] `{sessionId, modelId}`.
//!
//! Parsing is lenient: models without an id are skipped, a missing name
//! reads as the id, a missing current model as the first one.

use serde_json::{Value, json};

use super::text;
use crate::acp;

/// `session/set_model` (request, answered with `{}`).
pub const SET_MODEL: &str = "session/set_model";

/// The models an agent offers and the one in use.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Models {
	/// The id of the model in use.
	pub current:   String,
	/// What to pick from, in the agent's order.
	pub available: Vec<Model>,
}

/// One model of [`Models`].
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Model {
	/// Its id, for [`set_model_params`].
	pub id:          String,
	/// What to show.
	pub name:        String,
	/// A line about it.
	pub description: Option<String>,
}

impl Models {
	/// `models` of a session/new|load|resume result (Gemini, Qwen, `OpenCode`);
	/// `None` without one or without a single model.
	pub fn from_response(result: &Value) -> Option<Self> {
		Self::parse(result.get("models")?)
	}

	/// Grok's `initialize._meta.modelState`; `None` without one or without a
	/// single model.
	pub fn from_init_meta(meta: Option<&acp::Meta>) -> Option<Self> {
		Self::parse(meta?.get("modelState")?)
	}

	/// From `{availableModels, currentModelId}`.
	fn parse(state: &Value) -> Option<Self> {
		let available: Vec<Model> = state
			.get("availableModels")?
			.as_array()?
			.iter()
			.filter_map(|model| {
				let id = text(model, "modelId")?;
				Some(Model {
					name: text(model, "name").unwrap_or_else(|| id.clone()),
					description: text(model, "description"),
					id,
				})
			})
			.collect();
		let current = match text(state, "currentModelId") {
			Some(current) if !available.is_empty() => current,
			_ => available.first()?.id.clone(),
		};
		Some(Self { current, available })
	}
}

/// [`SET_MODEL`] params: `{sessionId, modelId}`.
pub fn set_model_params(session: &acp::SessionId, model: &str) -> Value {
	json!({ "sessionId": session, "modelId": model })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn reads_geminis_session_models() {
		let result = json!({
			"sessionId": "s1",
			"modes": { "availableModes": [], "currentModeId": "default" },
			"models": {
				"availableModels": [
					{ "modelId": "auto-gemini-3", "name": "Auto (Gemini 3)",
						"description": "Let Gemini CLI decide the best model for the task" },
					{ "modelId": "gemini-2.5-pro", "name": "gemini-2.5-pro" },
					{ "modelId": "gemini-2.5-flash" },
					{ "name": "No id" },
				],
				"currentModelId": "gemini-2.5-pro",
			},
		});
		let models = Models::from_response(&result).unwrap();
		assert_eq!(models.current, "gemini-2.5-pro");
		assert_eq!(models.available, [
			Model {
				id:          "auto-gemini-3".into(),
				name:        "Auto (Gemini 3)".into(),
				description: Some("Let Gemini CLI decide the best model for the task".into()),
			},
			Model {
				id:          "gemini-2.5-pro".into(),
				name:        "gemini-2.5-pro".into(),
				description: None,
			},
			Model {
				id:          "gemini-2.5-flash".into(),
				name:        "gemini-2.5-flash".into(),
				description: None,
			},
		]);
	}

	#[test]
	fn malformed_or_empty_model_states_are_none() {
		assert_eq!(Models::from_response(&json!({ "sessionId": "s1" })), None);
		assert_eq!(Models::from_response(&json!({ "models": { "currentModelId": "x" } })), None);
		assert_eq!(
			Models::from_response(
				&json!({ "models": { "availableModels": [], "currentModelId": "x" } })
			),
			None
		);
		let first = json!({ "models": { "availableModels": [{ "modelId": "qwen3-coder-plus" }] } });
		assert_eq!(Models::from_response(&first).unwrap().current, "qwen3-coder-plus");
	}

	#[test]
	fn reads_groks_init_model_state() {
		let meta = json!({
			"grokShell": true,
			"modelState": {
				"currentModelId": "grok-code-fast-1",
				"availableModels": [
					{ "modelId": "grok-code-fast-1", "name": "Grok Code Fast",
						"_meta": { "reasoningEfforts": ["low", "high"] } },
					{ "modelId": "grok-4", "name": "Grok 4" },
				],
			},
		});
		let models = Models::from_init_meta(meta.as_object()).unwrap();
		assert_eq!(models.current, "grok-code-fast-1");
		assert_eq!(
			models
				.available
				.iter()
				.map(|model| model.name.as_str())
				.collect::<Vec<_>>(),
			["Grok Code Fast", "Grok 4"]
		);
		assert_eq!(Models::from_init_meta(json!({ "grokShell": true }).as_object()), None);
		assert_eq!(Models::from_init_meta(None), None);
	}

	#[test]
	fn set_model_params_have_the_wire_shape() {
		assert_eq!(
			set_model_params(&acp::SessionId::new("s1"), "gemini-2.5-flash"),
			json!({ "sessionId": "s1", "modelId": "gemini-2.5-flash" })
		);
	}
}
