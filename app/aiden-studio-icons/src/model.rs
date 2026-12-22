//! A model's vendor logo, from its name.

use super::Icon;

impl Icon {
	/// The `provider-*` logo of the vendor that makes model `model` (an id
	/// such as `anthropic/claude-opus-4-5` or a display name such as `Opus
	/// 5.5`), best effort, preferring the model's own name over the host in
	/// front of it (`openai-compatible/deepseek-v3` is `DeepSeek`'s). `None`
	/// for a vendor it doesn't know. Provider badges and a compact
	/// chat's model button show it.
	pub fn of_model(model: &str) -> Option<Self> {
		let id = model.to_ascii_lowercase();
		let name = id.rsplit('/').next().unwrap_or(&id);
		vendor(name).or_else(|| vendor(&id))
	}
}

/// The vendor logo `id` (lowercase) names by a token it contains.
fn vendor(id: &str) -> Option<Icon> {
	let has = |tokens: &[&str]| tokens.iter().any(|token| id.contains(token));
	if has(&["anthropic", "claude", "sonnet", "opus", "haiku"]) {
		Some(Icon::ProviderAnthropic)
	} else if has(&["deepseek"]) {
		Some(Icon::ProviderDeepseek)
	} else if has(&["qwen", "alibaba", "dashscope"]) {
		Some(Icon::ProviderQwenPortal)
	} else if has(&["gemini", "gemma", "google"]) {
		Some(Icon::ProviderGemini)
	} else if has(&["z.ai", "z-ai", "zai", "zhipu", "glm"]) {
		Some(Icon::ProviderZai)
	} else if has(&["kimi", "moonshot"]) {
		Some(Icon::ProviderKimiCode)
	} else if has(&["grok", "xai", "x-ai"]) {
		Some(Icon::ProviderXai)
	} else if has(&["mistral", "codestral", "devstral", "ministral", "pixtral", "magistral"]) {
		Some(Icon::ProviderMistral)
	} else if has(&["minimax"]) {
		Some(Icon::ProviderMinimax)
	} else if has(&["openai", "gpt", "codex"]) {
		Some(Icon::ProviderOpenai)
	} else {
		None
	}
}
