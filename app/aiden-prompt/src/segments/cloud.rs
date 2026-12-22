//! Cloud and infrastructure segments: the Kubernetes context, Terraform
//! workspace and version, AWS profile and Elastic Beanstalk environment, Azure
//! subscription, gcloud configuration and Google application credentials.
//!
//! Ported from zsh's p10k emulation
//! (`lib/term/shell/zsh/native-prompt-segments`): same states, default
//! colors, icons and content. Configuration files are read directly through
//! [`Cx::read`] (which watches every path it reads, so switching a context in
//! another terminal updates the bar on the fly); the CLIs only run when a file
//! cannot be parsed. Only names are ever shown — never keys, tokens or other
//! secrets.

use std::{
	path::{Path, PathBuf},
	time::Duration,
};

use serde_json::Value as Json;
use aiden_term::prompt_bar::model::Generic;
use yaml_rust::{Yaml, YamlLoader};

use crate::{Cx, Family, Out, Segment, Watch};

/// The cloud segments, in the designer's order.
pub(super) fn all() -> Vec<&'static dyn Segment> {
	vec![
		&Kubecontext,
		&Terraform,
		&TerraformVersion,
		&Aws,
		&AwsEbEnv,
		&Azure,
		&Gcloud,
		&GoogleAppCred,
		&DockerContext,
	]
}

/// p10k's default foreground on dark color schemes (zsh's `_npp_color1`).
const COLOR1: &str = "0";

/// How long the gcloud project name lookup may take (it asks Google's API).
const GCLOUD_NAME_TIMEOUT: Duration = Duration::from_secs(5);

/// How often the gcloud project name is fetched again (p10k's
/// `GCLOUD_REFRESH_PROJECT_NAME_SECONDS`).
const GCLOUD_REFRESH: Duration = Duration::from_secs(60);

/// One generic segment.
fn one(state: &str, bg: &str, fg: &str, icon: &str, content: impl Into<String>) -> Out {
	Out::Segments(vec![Generic {
		state:   state.to_owned(),
		bg:      bg.to_owned(),
		fg:      fg.to_owned(),
		icon:    icon.to_owned(),
		content: content.into(),
		tone:    String::new(),
	}])
}

/// A shell variable, when set and not empty.
fn var<'a>(cx: &'a Cx<'_>, name: &str) -> Option<&'a str> {
	cx.env(name).filter(|v| !v.is_empty())
}

/// `path` resolved against the pane's directory (absolute paths stay as they
/// are).
fn absolute(cx: &Cx<'_>, path: impl AsRef<Path>) -> PathBuf {
	cx.cwd().join(path)
}

/// `~/rel`, or None without a home directory.
fn in_home(cx: &Cx<'_>, rel: &str) -> Option<PathBuf> {
	cx.home().map(|home| home.join(rel))
}

/// The first whitespace-separated word of a file (zsh's `${=REPLY}[1]`).
fn first_word(text: &str) -> Option<&str> {
	text.split_whitespace().next()
}

/// `text` without one pair of surrounding quotes (zsh's `(Q)` for the simple
/// cases config files use).
fn unquote(text: &str) -> &str {
	for q in ['"', '\''] {
		if let Some(inner) = text.strip_circumfix(q, q) {
			return inner;
		}
	}
	text
}

// ---------------------------------------------------------------------------
// kubecontext
// ---------------------------------------------------------------------------

/// The current kubectl context and its namespace.
pub struct Kubecontext;

/// One context of a kubeconfig.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct KubeContext {
	name:      String,
	namespace: String,
}

/// What a kubeconfig file (or kubectl's merged view) says about contexts.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
struct KubeConfig {
	current:  String,
	contexts: Vec<KubeContext>,
}

impl KubeConfig {
	/// Merges files the way kubectl does: the first file to set
	/// `current-context` wins, and so does the first file to define a context
	/// name.
	fn merge(&mut self, other: Self) {
		if self.current.is_empty() {
			self.current = other.current;
		}
		for ctx in other.contexts {
			if !self.contexts.iter().any(|c| c.name == ctx.name) {
				self.contexts.push(ctx);
			}
		}
	}

	/// The segment text: `context/namespace` (namespace `default` when the
	/// context sets none), or None without a current context.
	fn text(&self) -> Option<String> {
		if self.current.is_empty() {
			return None;
		}
		let namespace = self
			.contexts
			.iter()
			.find(|c| c.name == self.current)
			.map(|c| c.namespace.as_str())
			.filter(|ns| !ns.is_empty())
			.unwrap_or("default");
		Some(format!("{}/{namespace}", self.current))
	}
}

/// A YAML scalar as kubectl reads it into a string field.
fn yaml_str(y: &Yaml) -> String {
	match y {
		Yaml::String(s) | Yaml::Real(s) => s.clone(),
		Yaml::Integer(i) => i.to_string(),
		Yaml::Boolean(b) => b.to_string(),
		_ => String::new(),
	}
}

/// Parses one kubeconfig file; None when it is not YAML. An empty file is an
/// empty config (kubectl accepts it).
fn parse_kubeconfig_yaml(text: &str) -> Option<KubeConfig> {
	let docs = YamlLoader::load_from_str(text).ok()?;
	let Some(doc) = docs.first() else {
		return Some(KubeConfig::default());
	};
	let contexts = doc["contexts"].as_vec().map_or_default(|list| {
		list
			.iter()
			.map(|c| KubeContext {
				name:      yaml_str(&c["name"]),
				namespace: yaml_str(&c["context"]["namespace"]),
			})
			.filter(|c| !c.name.is_empty())
			.collect()
	});
	Some(KubeConfig { current: yaml_str(&doc["current-context"]), contexts })
}

/// Parses `kubectl config view -o=json`.
fn parse_kubeconfig_json(text: &str) -> Option<KubeConfig> {
	let doc: Json = serde_json::from_str(text).ok()?;
	let str_of = |v: &Json| v.as_str().unwrap_or_default().to_owned();
	let contexts = doc["contexts"].as_array().map_or_default(|list| {
		list
			.iter()
			.map(|c| KubeContext {
				name:      str_of(&c["name"]),
				namespace: str_of(&c["context"]["namespace"]),
			})
			.filter(|c| !c.name.is_empty())
			.collect()
	});
	Some(KubeConfig { current: str_of(&doc["current-context"]), contexts })
}

impl Kubecontext {
	/// The kubeconfig files kubectl reads: `$KUBECONFIG`'s entries, else
	/// `~/.kube/config`.
	fn files(cx: &Cx<'_>) -> Vec<PathBuf> {
		match var(cx, "KUBECONFIG") {
			Some(list) => std::env::split_paths(list)
				.filter(|p| !p.is_empty())
				.map(|p| absolute(cx, p))
				.collect(),
			None => in_home(cx, ".kube/config").into_iter().collect(),
		}
	}

	/// The merged configuration: the files read directly, or kubectl's view when
	/// one of them is not plain YAML.
	fn config(cx: &Cx<'_>) -> Option<KubeConfig> {
		let files = Self::files(cx);
		let mut merged = KubeConfig::default();
		for file in &files {
			// kubectl skips missing files.
			let Some(text) = cx.read(file) else { continue };
			let Some(cfg) = parse_kubeconfig_yaml(&text) else {
				let deps: Vec<&Path> = files.iter().map(PathBuf::as_path).collect();
				let out = cx.run_keyed("kubectl", &["config", "view", "-o=json"], &deps)?;
				return parse_kubeconfig_json(&out);
			};
			merged.merge(cfg);
		}
		Some(merged)
	}
}

impl Segment for Kubecontext {
	fn name(&self) -> &'static str {
		"kubecontext"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.kubernetes_context")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.the_current_kubectl_context_and_namespace_hidden_without_kub")
	}

	fn family(&self) -> Family {
		Family::Cloud
	}

	fn watch(&self) -> Watch {
		Watch { env: &["KUBECONFIG"], files: &["~/.kube/config"], ..Watch::NONE }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		if cx.which("kubectl").is_none() {
			return Out::Hidden;
		}
		match Self::config(cx).and_then(|cfg| cfg.text()) {
			Some(text) => one("", "magenta", "white", "KUBERNETES_ICON", text),
			None => Out::Hidden,
		}
	}

	fn sample(&self) -> Out {
		one(
			"",
			"magenta",
			"white",
			"KUBERNETES_ICON",
			aiden_i18n::tr!("cloud_preview.prod_default"),
		)
	}
}

// ---------------------------------------------------------------------------
// terraform, terraform_version
// ---------------------------------------------------------------------------

/// The Terraform workspace of the current directory.
pub struct Terraform;

impl Segment for Terraform {
	fn name(&self) -> &'static str {
		"terraform"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.terraform_workspace")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.the_selected_terraform_workspace_hidden_for_default_and_outs")
	}

	fn family(&self) -> Family {
		Family::Cloud
	}

	fn watch(&self) -> Watch {
		Watch { cwd: true, env: &["TF_WORKSPACE", "TF_DATA_DIR"], ..Watch::NONE }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		if cx.which("terraform").is_none() {
			return Out::Hidden;
		}
		let ws = if let Some(ws) = var(cx, "TF_WORKSPACE") {
			ws.to_owned()
		} else {
			let data = absolute(cx, var(cx, "TF_DATA_DIR").unwrap_or(".terraform"));
			let Some(text) = cx.read(&data.join("environment")) else {
				return Out::Hidden;
			};
			first_word(&text).unwrap_or_default().to_owned()
		};
		if ws.is_empty() || ws == "default" {
			return Out::Hidden;
		}
		one("", COLOR1, "blue", "TERRAFORM_ICON", ws)
	}

	fn sample(&self) -> Out {
		one("", COLOR1, "blue", "TERRAFORM_ICON", aiden_i18n::tr!("cloud_preview.staging"))
	}
}

/// The Terraform version (as tfenv selects it for this directory).
pub struct TerraformVersion;

/// The version from `terraform --version`'s output (`Terraform v1.9.5` on its
/// first line).
fn terraform_version(output: &str) -> &str {
	let rest = output.strip_prefix("Terraform v").unwrap_or(output);
	rest.split('\n').next().unwrap_or_default()
}

impl Segment for TerraformVersion {
	fn name(&self) -> &'static str {
		"terraform_version"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.terraform_version")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.the_terraform_version_honoring_terraform_version_hidden_with")
	}

	fn family(&self) -> Family {
		Family::Cloud
	}

	fn watch(&self) -> Watch {
		Watch {
			cwd: true,
			env: &["TFENV_TERRAFORM_VERSION"],
			files: &[".terraform-version"],
			..Watch::NONE
		}
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		if cx.which("terraform").is_none() {
			return Out::Hidden;
		}
		let output = match cx.find_up(".terraform-version").filter(|p| p.is_file()) {
			Some(cfg) => cx.run_keyed("terraform", &["--version"], &[&cfg]),
			None => cx.run("terraform", &["--version"]),
		};
		let Some(output) = output else {
			return Out::Hidden;
		};
		match terraform_version(&output) {
			"" => Out::Hidden,
			v => one("", COLOR1, "blue", "TERRAFORM_ICON", v),
		}
	}

	fn sample(&self) -> Out {
		one("", COLOR1, "blue", "TERRAFORM_ICON", aiden_i18n::tr!("cloud_preview.1_9_5"))
	}
}

// ---------------------------------------------------------------------------
// aws, aws_eb_env
// ---------------------------------------------------------------------------

/// The AWS profile and its region.
pub struct Aws;

/// The variables naming the AWS profile, in p10k's order of precedence.
const AWS_PROFILE_VARS: [&str; 5] =
	["AWS_SSO_PROFILE", "AWS_VAULT", "AWSUME_PROFILE", "AWS_PROFILE", "AWS_DEFAULT_PROFILE"];

/// The inside of an INI section header line (`[profile dev] # x` →
/// `profile dev`), or None when the line is no header.
fn ini_header(line: &str) -> Option<&str> {
	let (inner, tail) = line.strip_prefix('[')?.split_once(']')?;
	let tail = tail.trim_start();
	(tail.is_empty() || tail.starts_with('#') || tail.starts_with(';')).then(|| inner.trim())
}

/// The profile an AWS config section header names: `default` for `[default]`,
/// NAME for `[profile NAME]`, None for other sections (`[sso-session …]`).
fn aws_profile(header: &str) -> Option<&str> {
	if header == "default" {
		return Some(header);
	}
	let name = header.strip_prefix("profile")?;
	(name.starts_with(char::is_whitespace) && !name.trim().is_empty()).then(|| unquote(name.trim()))
}

/// The region an AWS config file sets for `profile` (p10k's
/// `_p9k_parse_aws_config`, ignoring regions of non-profile sections).
fn aws_region(config: &str, profile: &str) -> Option<String> {
	let mut section = None;
	for line in config.lines() {
		let line = line.trim();
		if let Some(header) = ini_header(line) {
			section = aws_profile(header);
			continue;
		}
		if section != Some(profile) {
			continue;
		}
		let Some((key, value)) = line.split_once('=') else {
			continue;
		};
		if key.trim() == "region" && !value.trim().is_empty() {
			return Some(value.trim().to_owned());
		}
	}
	None
}

impl Segment for Aws {
	fn name(&self) -> &'static str {
		"aws"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.aws_profile")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.the_active_aws_profile_and_its_region_hidden_when_no_profile")
	}

	fn family(&self) -> Family {
		Family::Cloud
	}

	fn watch(&self) -> Watch {
		Watch {
			env: &[
				"AWS_SSO_PROFILE",
				"AWS_VAULT",
				"AWSUME_PROFILE",
				"AWS_PROFILE",
				"AWS_DEFAULT_PROFILE",
				"AWS_REGION",
				"AWS_DEFAULT_REGION",
				"AWS_CONFIG_FILE",
			],
			files: &["~/.aws/config"],
			..Watch::NONE
		}
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		let Some(profile) = AWS_PROFILE_VARS.iter().find_map(|v| var(cx, v)) else {
			return Out::Hidden;
		};
		let region = match var(cx, "AWS_REGION").or_else(|| var(cx, "AWS_DEFAULT_REGION")) {
			Some(region) => Some(region.to_owned()),
			None => var(cx, "AWS_CONFIG_FILE")
				.map(|f| absolute(cx, f))
				.or_else(|| in_home(cx, ".aws/config"))
				.and_then(|file| cx.read(&file))
				.and_then(|text| aws_region(&text, profile)),
		};
		let content = match region {
			Some(region) => format!("{profile} {region}"),
			None => profile.to_owned(),
		};
		one("", "red", "white", "AWS_ICON", content)
	}

	fn sample(&self) -> Out {
		one("", "red", "white", "AWS_ICON", aiden_i18n::tr!("cloud_preview.dev_us_east_1"))
	}
}

/// The Elastic Beanstalk environment of the enclosing project.
pub struct AwsEbEnv;

/// The selected environment in `eb list`'s output (the line marked `* `).
fn eb_selected(output: &str) -> Option<&str> {
	output
		.lines()
		.find_map(|l| l.strip_prefix("* "))
		.filter(|e| !e.is_empty())
}

impl Segment for AwsEbEnv {
	fn name(&self) -> &'static str {
		"aws_eb_env"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.aws_elastic_beanstalk")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.the_project_s_selected_elastic_beanstalk_environment_hidden_")
	}

	fn family(&self) -> Family {
		Family::Cloud
	}

	fn watch(&self) -> Watch {
		Watch { cwd: true, files: &[".elasticbeanstalk"], ..Watch::NONE }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		if cx.which("eb").is_none() {
			return Out::Hidden;
		}
		let Some(project) = cx.find_up(".elasticbeanstalk").filter(|p| p.is_dir()) else {
			return Out::Hidden;
		};
		let Some(output) = cx.run_keyed("eb", &["list"], &[&project.join("config.yml")]) else {
			return Out::Hidden;
		};
		match eb_selected(&output) {
			Some(env) => one("", "black", "green", "AWS_EB_ICON", env),
			None => Out::Hidden,
		}
	}

	fn sample(&self) -> Out {
		one("", "black", "green", "AWS_EB_ICON", aiden_i18n::tr!("cloud_preview.web_prod"))
	}
}

// ---------------------------------------------------------------------------
// azure
// ---------------------------------------------------------------------------

/// The default Azure subscription.
pub struct Azure;

/// The default subscription's name in `azureProfile.json`: Some("") when none
/// is the default, None when the file has no subscription list (then zsh asked
/// `az`).
fn azure_default(profile: &str) -> Option<String> {
	let doc: Json = serde_json::from_str(profile.trim_start_matches('\u{feff}')).ok()?;
	let subs = doc["subscriptions"].as_array()?;
	Some(
		subs
			.iter()
			.filter(|s| s["isDefault"] == Json::Bool(true))
			.find_map(|s| s["name"].as_str())
			.and_then(|n| n.lines().next())
			.unwrap_or_default()
			.to_owned(),
	)
}

impl Segment for Azure {
	fn name(&self) -> &'static str {
		"azure"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.azure_subscription")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.the_default_azure_subscription_hidden_without_the_az_cli_or_")
	}

	fn family(&self) -> Family {
		Family::Cloud
	}

	fn watch(&self) -> Watch {
		Watch { env: &["AZURE_CONFIG_DIR"], files: &["~/.azure/azureProfile.json"], ..Watch::NONE }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		if cx.which("az").is_none() {
			return Out::Hidden;
		}
		let Some(dir) = var(cx, "AZURE_CONFIG_DIR")
			.map(|d| absolute(cx, d))
			.or_else(|| in_home(cx, ".azure"))
		else {
			return Out::Hidden;
		};
		let cfg = dir.join("azureProfile.json");
		let name = match cx.read(&cfg).and_then(|text| azure_default(&text)) {
			Some(name) => name,
			None => cx
				.run_keyed("az", &["account", "show", "--query", "name", "--output", "tsv"], &[&cfg])
				.unwrap_or_default(),
		};
		if name.is_empty() {
			return Out::Hidden;
		}
		one("", "blue", "white", "AZURE_ICON", name)
	}

	fn sample(&self) -> Out {
		one("", "blue", "white", "AZURE_ICON", aiden_i18n::tr!("cloud_preview.pay_as_you_go"))
	}
}

// ---------------------------------------------------------------------------
// docker_context
// ---------------------------------------------------------------------------

/// The Docker context (Starship's `docker_context`; p10k has no such segment).
pub struct DockerContext;

/// Starship's whale (nerd font `nf-linux-docker`, its presets' symbol), as a
/// literal icon.
const DOCKER_ICON: &str = "\u{1}\u{f308}";

/// A teal background (xterm 30, `#008787`), like Starship presets' docker
/// block.
const DOCKER_BG: &str = "30";

/// The files Starship's `detect_files` look for in the directory (its
/// `only_with_files` is on by default and in every preset).
const DOCKER_FILES: [&str; 5] =
	["compose.yml", "compose.yaml", "docker-compose.yml", "docker-compose.yaml", "Dockerfile"];

/// `currentContext` of a Docker CLI `config.json` (never its `auths`).
fn docker_current_context(config: &str) -> Option<String> {
	let doc: Json = serde_json::from_str(config).ok()?;
	doc.get("currentContext")?.as_str().map(str::to_owned)
}

impl Segment for DockerContext {
	fn name(&self) -> &'static str {
		"docker_context"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.docker_context")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.the_docker_context_or_host_in_directories_with_a_dockerfile_")
	}

	fn family(&self) -> Family {
		Family::Cloud
	}

	fn watch(&self) -> Watch {
		Watch {
			cwd: true,
			env: &["DOCKER_MACHINE_NAME", "DOCKER_HOST", "DOCKER_CONTEXT", "DOCKER_CONFIG"],
			files: &[
				"~/.docker/config.json",
				"compose.yml",
				"compose.yaml",
				"docker-compose.yml",
				"docker-compose.yaml",
				"Dockerfile",
			],
			..Watch::NONE
		}
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		// Starship scans only the directory itself.
		if !DOCKER_FILES.iter().any(|name| {
			let path = cx.cwd().join(name);
			cx.depend(&path);
			path.is_file()
		}) {
			return Out::Hidden;
		}
		let from_env = ["DOCKER_MACHINE_NAME", "DOCKER_HOST", "DOCKER_CONTEXT"]
			.iter()
			.find_map(|v| var(cx, v));
		let Some(context) = from_env.map(str::to_owned).or_else(|| {
			let dir = var(cx, "DOCKER_CONFIG")
				.map(|d| absolute(cx, d))
				.or_else(|| in_home(cx, ".docker"))?;
			cx.read(&dir.join("config.json"))
				.and_then(|text| docker_current_context(&text))
		}) else {
			return Out::Hidden;
		};
		// Starship hides the defaults: the local daemon is not worth a block.
		if context.is_empty()
			|| context == "default"
			|| context == "desktop-linux"
			|| context.starts_with("unix://")
		{
			return Out::Hidden;
		}
		one("", DOCKER_BG, "white", DOCKER_ICON, context)
	}

	fn sample(&self) -> Out {
		one("", DOCKER_BG, "white", DOCKER_ICON, aiden_i18n::tr!("cloud_preview.orbstack"))
	}
}

// ---------------------------------------------------------------------------
// gcloud, google_app_cred
// ---------------------------------------------------------------------------

/// The active gcloud configuration's account and project.
pub struct Gcloud;

/// The `[core]` account and project of a gcloud configuration file.
fn gcloud_core(config: &str) -> (String, String) {
	let (mut account, mut project) = (String::new(), String::new());
	let mut core = false;
	for line in config.lines() {
		let line = line.trim();
		if let Some(section) = ini_header(line) {
			core = section == "core";
			continue;
		}
		if !core {
			continue;
		}
		let Some((key, value)) = line.split_once('=').or_else(|| line.split_once(':')) else {
			continue;
		};
		match key.trim() {
			"account" => value.trim().clone_into(&mut account),
			"project" => value.trim().clone_into(&mut project),
			_ => {},
		}
	}
	(account, project)
}

impl Segment for Gcloud {
	fn name(&self) -> &'static str {
		"gcloud"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.google_cloud")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.the_active_gcloud_configuration_s_account_and_project_hidden")
	}

	fn family(&self) -> Family {
		Family::Cloud
	}

	fn watch(&self) -> Watch {
		Watch {
			env: &["CLOUDSDK_CONFIG", "CLOUDSDK_ACTIVE_CONFIG_NAME"],
			files: &["~/.config/gcloud/active_config"],
			every: Some(GCLOUD_REFRESH),
			..Watch::NONE
		}
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		if cx.which("gcloud").is_none() {
			return Out::Hidden;
		}
		let Some(dir) = var(cx, "CLOUDSDK_CONFIG")
			.map(|d| absolute(cx, d))
			.or_else(|| in_home(cx, ".config/gcloud"))
		else {
			return Out::Hidden;
		};
		let active = match var(cx, "CLOUDSDK_ACTIVE_CONFIG_NAME") {
			Some(name) => name.to_owned(),
			None => match cx
				.read(&dir.join("active_config"))
				.as_deref()
				.and_then(first_word)
			{
				Some(name) => name.to_owned(),
				None => return Out::Hidden,
			},
		};
		let (account, project) = cx
			.read(&dir.join("configurations").join(format!("config_{active}")))
			.map_or_default(|text| gcloud_core(&text));
		if account.is_empty() && project.is_empty() {
			return Out::Hidden;
		}
		// p10k fetches the project's name in the background and marks the segment
		// COMPLETE once it is known.
		let named = !account.is_empty()
			&& !project.is_empty()
			&& cx
				.run_fresh(
					"gcloud",
					&[
						"projects",
						"describe",
						&project,
						&format!("--configuration={active}"),
						&format!("--account={account}"),
						"--format=value(name)",
					],
					GCLOUD_NAME_TIMEOUT,
				)
				.is_some_and(|name| !name.is_empty());
		let state = if named { "COMPLETE" } else { "PARTIAL" };
		one(state, "blue", "white", "GCLOUD_ICON", format!("{account}:{project}"))
	}

	fn sample(&self) -> Out {
		one(
			"COMPLETE",
			"blue",
			"white",
			"GCLOUD_ICON",
			aiden_i18n::tr!("cloud_preview.me_example_com_my_project"),
		)
	}
}

/// The Google application credentials in use.
pub struct GoogleAppCred;

/// `type:project_id:client_email` of a credentials file (never its keys), or
/// None when it is not a JSON object with plain values (jq's `[.type//"",
/// .project_id//"", .client_email//""]` yielding three lines).
fn google_cred_text(creds: &str) -> Option<String> {
	let doc: Json = serde_json::from_str(creds).ok()?;
	let field = |name: &str| -> Option<String> {
		let value = match doc.get(name) {
			None | Some(Json::Null | Json::Bool(false)) => String::new(),
			Some(Json::String(s)) => s.clone(),
			Some(v @ (Json::Number(_) | Json::Bool(true))) => v.to_string(),
			Some(_) => return None,
		};
		(!value.contains('\n')).then_some(value)
	};
	if !doc.is_object() {
		return None;
	}
	Some(format!("{}:{}:{}", field("type")?, field("project_id")?, field("client_email")?))
}

impl Segment for GoogleAppCred {
	fn name(&self) -> &'static str {
		"google_app_cred"
	}

	fn title(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.google_credentials")
	}

	fn about(&self) -> std::borrow::Cow<'static, str> {
		aiden_i18n::tr!("cloud.the_type_project_and_client_email_of_google_application_cred")
	}

	fn family(&self) -> Family {
		Family::Cloud
	}

	fn watch(&self) -> Watch {
		Watch { env: &["GOOGLE_APPLICATION_CREDENTIALS"], ..Watch::NONE }
	}

	fn compute(&self, cx: &Cx<'_>) -> Out {
		let Some(path) = var(cx, "GOOGLE_APPLICATION_CREDENTIALS") else {
			return Out::Hidden;
		};
		let Some(text) = cx
			.read(&absolute(cx, path))
			.and_then(|creds| google_cred_text(&creds))
		else {
			return Out::Hidden;
		};
		// p10k's default class: `service_account:*` → SERVICE_ACCOUNT.
		let state = if text.starts_with("service_account:") {
			"SERVICE_ACCOUNT"
		} else {
			""
		};
		one(state, "blue", "white", "GCLOUD_ICON", text)
	}

	fn sample(&self) -> Out {
		one(
			"SERVICE_ACCOUNT",
			"blue",
			"white",
			"GCLOUD_ICON",
			"service_account:my-project:ci@my-project.iam.gserviceaccount.com",
		)
	}
}

#[cfg(all(test, unix))]
mod tests {
	use std::{
		fs,
		os::unix::fs::PermissionsExt,
		path::{Path, PathBuf},
	};

	use tempfile::TempDir;

	use super::*;
	use crate::testing::Fixture;

	/// A temporary HOME with a `bin` directory for fake CLIs and a `work`
	/// directory as the pane's cwd.
	struct Home {
		dir: TempDir,
	}

	impl Home {
		fn new() -> Self {
			let home = Self { dir: TempDir::new().unwrap() };
			fs::create_dir_all(home.bin()).unwrap();
			fs::create_dir_all(home.work()).unwrap();
			home
		}

		fn path(&self) -> &Path {
			self.dir.path()
		}

		fn bin(&self) -> PathBuf {
			self.path().join("bin")
		}

		fn work(&self) -> PathBuf {
			self.path().join("work")
		}

		/// Writes `text` to `rel` under HOME, creating directories.
		fn write(&self, rel: &str, text: &str) -> PathBuf {
			let path = self.path().join(rel);
			fs::create_dir_all(path.parent().unwrap()).unwrap();
			fs::write(&path, text).unwrap();
			path
		}

		/// A fake CLI on PATH running the POSIX shell `body`.
		fn tool(&self, name: &str, body: &str) {
			let path = self.bin().join(name);
			fs::write(&path, format!("#!/bin/sh\n{body}\n")).unwrap();
			fs::set_permissions(&path, fs::Permissions::from_mode(0o755)).unwrap();
		}

		/// Computes `seg` in `cwd` with HOME, PATH and `env`.
		fn compute_in(&self, seg: &dyn Segment, cwd: &Path, env: &[(&str, &str)]) -> Out {
			let home = self.path().to_str().unwrap().to_owned();
			let path = self.bin().to_str().unwrap().to_owned();
			let mut all = vec![("HOME", home.as_str()), ("PATH", path.as_str())];
			all.extend_from_slice(env);
			Fixture::new(cwd, &all).compute(seg)
		}

		fn compute(&self, seg: &dyn Segment, env: &[(&str, &str)]) -> Out {
			self.compute_in(seg, &self.work(), env)
		}
	}

	/// The single segment's (state, bg, fg, icon, content), or None when hidden.
	fn shown(out: Out) -> Option<(String, String, String, String, String)> {
		match out {
			Out::Hidden => None,
			Out::Segments(mut segs) => {
				assert_eq!(segs.len(), 1, "one segment");
				let g = segs.remove(0);
				Some((g.state, g.bg, g.fg, g.icon, g.content))
			},
			Out::Core(_) => panic!("cloud segments are generic"),
		}
	}

	/// The single segment's (state, content).
	fn text(out: Out) -> Option<(String, String)> {
		shown(out).map(|(state, _, _, _, content)| (state, content))
	}

	/// The expected [`text`] of a shown segment.
	#[expect(clippy::unnecessary_wraps, reason = "compared with `text`, which is None when hidden")]
	fn some(state: &str, content: &str) -> Option<(String, String)> {
		Some((state.to_owned(), content.to_owned()))
	}

	const KUBECONFIG: &str = r"apiVersion: v1
kind: Config
clusters:
- cluster:
    server: https://prod.example.com
  name: prod-cluster
contexts:
- context:
    cluster: prod-cluster
    namespace: payments
    user: admin
  name: prod
- context:
    cluster: dev-cluster
    user: dev
  name: dev
current-context: prod
users:
- name: admin
  user:
    token: s3cr3t
";

	#[test]
	fn kubecontext_shows_context_and_namespace_from_kubeconfig() {
		let home = Home::new();
		home.tool("kubectl", "exit 1");
		home.write(".kube/config", KUBECONFIG);
		assert_eq!(
			shown(home.compute(&Kubecontext, &[])),
			Some((
				String::new(),
				"magenta".to_owned(),
				"white".to_owned(),
				"KUBERNETES_ICON".to_owned(),
				"prod/payments".to_owned()
			))
		);
	}

	#[test]
	fn kubecontext_defaults_namespace_and_follows_context_switches() {
		let home = Home::new();
		home.tool("kubectl", "exit 1");
		home.write(".kube/config", KUBECONFIG);
		assert_eq!(text(home.compute(&Kubecontext, &[])), some("", "prod/payments"));
		home.write(
			".kube/config",
			&KUBECONFIG.replace("current-context: prod", "current-context: dev"),
		);
		assert_eq!(text(home.compute(&Kubecontext, &[])), some("", "dev/default"));
	}

	#[test]
	fn kubecontext_hides_without_kubectl_or_current_context() {
		let home = Home::new();
		home.write(".kube/config", KUBECONFIG);
		assert_eq!(text(home.compute(&Kubecontext, &[])), None, "no kubectl");
		home.tool("kubectl", "exit 1");
		home.write(".kube/config", &KUBECONFIG.replace("current-context: prod", ""));
		assert_eq!(text(home.compute(&Kubecontext, &[])), None, "no current context");
		fs::remove_file(home.path().join(".kube/config")).unwrap();
		assert_eq!(text(home.compute(&Kubecontext, &[])), None, "no config");
	}

	#[test]
	fn kubecontext_merges_kubeconfig_files_like_kubectl() {
		let home = Home::new();
		home.tool("kubectl", "exit 1");
		// The first file defines `prod` (without namespace) but no current
		// context; the second selects `prod` and defines it again: the first
		// definition wins. Missing files are skipped. Relative entries resolve
		// against the pane's directory.
		home.write("work/a.yaml", "contexts:\n- context:\n    cluster: c\n  name: prod\n");
		home.write(
			"b.yaml",
			"current-context: prod\ncontexts:\n- context:\n    namespace: other\n  name: prod\n",
		);
		let b = home.path().join("b.yaml");
		let list = format!("a.yaml:{}:{}", home.path().join("missing").display(), b.display());
		assert_eq!(
			text(home.compute(&Kubecontext, &[("KUBECONFIG", &list)])),
			some("", "prod/default")
		);
	}

	#[test]
	fn kubecontext_asks_kubectl_when_a_file_is_not_yaml() {
		let home = Home::new();
		home.tool(
			"kubectl",
			r#"[ "$*" = "config view -o=json" ] || exit 1
printf '%s\n' '{"current-context":"ci","contexts":[{"name":"ci","context":{"namespace":"jobs"}}]}'"#,
		);
		home.write(".kube/config", "contexts: [unclosed\n");
		assert_eq!(text(home.compute(&Kubecontext, &[])), some("", "ci/jobs"));
	}

	#[test]
	fn terraform_shows_the_selected_workspace_but_not_default() {
		let home = Home::new();
		home.tool("terraform", "exit 1");
		assert_eq!(text(home.compute(&Terraform, &[])), None, "no .terraform");
		home.write("work/.terraform/environment", "staging\n");
		assert_eq!(
			shown(home.compute(&Terraform, &[])),
			Some((
				String::new(),
				COLOR1.to_owned(),
				"blue".to_owned(),
				"TERRAFORM_ICON".to_owned(),
				"staging".to_owned()
			))
		);
		assert_eq!(text(home.compute(&Terraform, &[("TF_WORKSPACE", "prod")])), some("", "prod"));
		home.write("work/.terraform/environment", "default\n");
		assert_eq!(text(home.compute(&Terraform, &[])), None, "default workspace");
		home.write("work/data/environment", "custom");
		assert_eq!(text(home.compute(&Terraform, &[("TF_DATA_DIR", "data")])), some("", "custom"));
	}

	#[test]
	fn terraform_hides_without_terraform() {
		let home = Home::new();
		home.write("work/.terraform/environment", "staging\n");
		assert_eq!(text(home.compute(&Terraform, &[])), None);
		assert_eq!(text(home.compute(&TerraformVersion, &[])), None);
	}

	#[test]
	fn terraform_version_reads_the_first_line_of_terraform_version() {
		let home = Home::new();
		home.tool("terraform", "printf 'Terraform v1.9.5\\non darwin_arm64\\n'");
		assert_eq!(
			shown(home.compute(&TerraformVersion, &[])),
			Some((
				String::new(),
				COLOR1.to_owned(),
				"blue".to_owned(),
				"TERRAFORM_ICON".to_owned(),
				"1.9.5".to_owned()
			))
		);
	}

	#[test]
	fn terraform_version_runs_again_for_a_project_pin() {
		let home = Home::new();
		// tfenv's shim picks the version from `.terraform-version` in the
		// directory it runs in.
		home.tool(
			"terraform",
			"if [ -f .terraform-version ]; then printf 'Terraform v1.5.7\\n'; else printf 'Terraform \
			 v1.9.5\\n'; fi",
		);
		assert_eq!(text(home.compute(&TerraformVersion, &[])), some("", "1.9.5"));
		home.write("pinned/.terraform-version", "1.5.7\n");
		let pinned = home.path().join("pinned");
		assert_eq!(text(home.compute_in(&TerraformVersion, &pinned, &[])), some("", "1.5.7"));
	}

	const AWS_CONFIG: &str = r#"[default]
region = us-east-1

[sso-session corp]
sso_region = eu-central-1
region = eu-central-1

[profile dev]   # development
output = json
region=eu-west-1

[profile  "quoted" ]
region = ap-south-1
"#;

	#[test]
	fn aws_shows_profile_and_its_region_from_the_config_file() {
		let home = Home::new();
		home.write(".aws/config", AWS_CONFIG);
		assert_eq!(
			shown(home.compute(&Aws, &[("AWS_PROFILE", "dev")])),
			Some((
				String::new(),
				"red".to_owned(),
				"white".to_owned(),
				"AWS_ICON".to_owned(),
				"dev eu-west-1".to_owned()
			))
		);
		assert_eq!(
			text(home.compute(&Aws, &[("AWS_PROFILE", "default")])),
			some("", "default us-east-1")
		);
		assert_eq!(
			text(home.compute(&Aws, &[("AWS_PROFILE", "quoted")])),
			some("", "quoted ap-south-1")
		);
		// A section that is no profile does not lend its region.
		assert_eq!(text(home.compute(&Aws, &[("AWS_PROFILE", "corp")])), some("", "corp"));
		assert_eq!(text(home.compute(&Aws, &[("AWS_PROFILE", "unknown")])), some("", "unknown"));
	}

	#[test]
	fn aws_prefers_environment_region_and_profile_precedence() {
		let home = Home::new();
		home.write(".aws/config", AWS_CONFIG);
		let env = [("AWS_PROFILE", "dev"), ("AWS_VAULT", "vault"), ("AWS_REGION", "sa-east-1")];
		assert_eq!(text(home.compute(&Aws, &env)), some("", "vault sa-east-1"));
		let env = [("AWS_DEFAULT_PROFILE", "dev"), ("AWS_DEFAULT_REGION", "us-west-2")];
		assert_eq!(text(home.compute(&Aws, &env)), some("", "dev us-west-2"));
		let other = home.write("other-config", "[profile dev]\nregion = ca-central-1\n");
		let env = [("AWS_PROFILE", "dev"), ("AWS_CONFIG_FILE", other.to_str().unwrap())];
		assert_eq!(text(home.compute(&Aws, &env)), some("", "dev ca-central-1"));
	}

	#[test]
	fn aws_hides_without_a_profile() {
		let home = Home::new();
		home.write(".aws/config", AWS_CONFIG);
		assert_eq!(
			text(home.compute(&Aws, &[("AWS_REGION", "us-east-1"), ("AWS_PROFILE", "")])),
			None
		);
	}

	#[test]
	fn aws_eb_env_shows_the_selected_environment_inside_a_project() {
		let home = Home::new();
		home.tool("eb", "printf '  web-dev\\n* web-prod\\n'");
		assert_eq!(text(home.compute(&AwsEbEnv, &[])), None, "outside a project");
		home.write("work/.elasticbeanstalk/config.yml", "branch-defaults: {}\n");
		let sub = home.work().join("src");
		fs::create_dir_all(&sub).unwrap();
		assert_eq!(
			shown(home.compute_in(&AwsEbEnv, &sub, &[])),
			Some((
				String::new(),
				"black".to_owned(),
				"green".to_owned(),
				"AWS_EB_ICON".to_owned(),
				"web-prod".to_owned()
			))
		);
	}

	#[test]
	fn azure_reads_the_default_subscription() {
		let home = Home::new();
		home.tool("az", "exit 1");
		home.write(
			".azure/azureProfile.json",
			"\u{feff}{\"installationId\":\"x\",\"subscriptions\":[{\"name\":\"Dev\",\"isDefault\":\
			 false},{\"name\":\"Prod\",\"isDefault\":true}]}",
		);
		assert_eq!(
			shown(home.compute(&Azure, &[])),
			Some((
				String::new(),
				"blue".to_owned(),
				"white".to_owned(),
				"AZURE_ICON".to_owned(),
				"Prod".to_owned()
			))
		);
		home.write(
			".azure/azureProfile.json",
			"{\"subscriptions\":[{\"name\":\"Dev\",\"isDefault\":false}]}",
		);
		assert_eq!(text(home.compute(&Azure, &[])), None, "no default subscription");
	}

	#[test]
	fn azure_asks_az_without_a_profile_file() {
		let home = Home::new();
		home.tool("az", "printf 'From CLI\\n'");
		assert_eq!(text(home.compute(&Azure, &[])), some("", "From CLI"));
		home.write(
			"custom/azureProfile.json",
			"{\"subscriptions\":[{\"name\":\"Custom\",\"isDefault\":true}]}",
		);
		let dir = home.path().join("custom");
		assert_eq!(
			text(home.compute(&Azure, &[("AZURE_CONFIG_DIR", dir.to_str().unwrap())])),
			some("", "Custom")
		);
	}

	#[test]
	fn azure_hides_without_az() {
		let home = Home::new();
		home.write(
			".azure/azureProfile.json",
			"{\"subscriptions\":[{\"name\":\"Prod\",\"isDefault\":true}]}",
		);
		assert_eq!(text(home.compute(&Azure, &[])), None);
	}

	/// A gcloud whose `projects describe` prints `name` (nothing: fails).
	fn gcloud_tool(home: &Home, name: &str) {
		let body = if name.is_empty() {
			"exit 1".to_owned()
		} else {
			format!("[ \"$1 $2\" = \"projects describe\" ] || exit 1\nprintf '%s\\n' '{name}'")
		};
		home.tool("gcloud", &body);
	}

	fn gcloud_config(home: &Home) {
		home.write(".config/gcloud/active_config", "work\n");
		home.write(
			".config/gcloud/configurations/config_work",
			"[core]\naccount = me@example.com\nproject = my-project\n\n[compute]\nregion = \
			 us-central1\n",
		);
		home.write(".config/gcloud/configurations/config_home", "[core]\naccount = me@home.net\n");
	}

	#[test]
	fn gcloud_is_complete_once_the_project_name_is_known() {
		let home = Home::new();
		gcloud_config(&home);
		gcloud_tool(&home, "My Project");
		assert_eq!(
			shown(home.compute(&Gcloud, &[])),
			Some((
				"COMPLETE".to_owned(),
				"blue".to_owned(),
				"white".to_owned(),
				"GCLOUD_ICON".to_owned(),
				"me@example.com:my-project".to_owned()
			))
		);
	}

	#[test]
	fn gcloud_is_partial_without_the_project_name() {
		let home = Home::new();
		gcloud_config(&home);
		gcloud_tool(&home, "");
		assert_eq!(text(home.compute(&Gcloud, &[])), some("PARTIAL", "me@example.com:my-project"));
	}

	#[test]
	fn gcloud_follows_the_active_configuration() {
		let home = Home::new();
		gcloud_config(&home);
		gcloud_tool(&home, "My Project");
		home.write(".config/gcloud/active_config", "home\n");
		assert_eq!(text(home.compute(&Gcloud, &[])), some("PARTIAL", "me@home.net:"));
		let env = [("CLOUDSDK_ACTIVE_CONFIG_NAME", "work")];
		assert_eq!(text(home.compute(&Gcloud, &env)), some("COMPLETE", "me@example.com:my-project"));
		home.write(".config/gcloud/active_config", "missing\n");
		assert_eq!(text(home.compute(&Gcloud, &[])), None, "unknown configuration");
	}

	#[test]
	fn gcloud_hides_without_gcloud() {
		let home = Home::new();
		gcloud_config(&home);
		assert_eq!(text(home.compute(&Gcloud, &[])), None);
	}

	#[test]
	fn google_app_cred_shows_identity_but_never_keys() {
		let home = Home::new();
		let creds = home.write(
			"creds.json",
			r#"{"type":"service_account","project_id":"proj","private_key_id":"abc",
			"private_key":"-----BEGIN PRIVATE KEY-----\nSECRET\n-----END PRIVATE KEY-----\n",
			"client_email":"ci@proj.iam.gserviceaccount.com"}"#,
		);
		let env = [("GOOGLE_APPLICATION_CREDENTIALS", creds.to_str().unwrap())];
		let (state, bg, fg, icon, content) = shown(home.compute(&GoogleAppCred, &env)).unwrap();
		assert_eq!(
			(state.as_str(), bg.as_str(), fg.as_str(), icon.as_str(), content.as_str()),
			(
				"SERVICE_ACCOUNT",
				"blue",
				"white",
				"GCLOUD_ICON",
				"service_account:proj:ci@proj.iam.gserviceaccount.com"
			)
		);
		assert!(!content.contains("SECRET") && !content.contains("abc"));
	}

	#[test]
	fn docker_context_shows_the_configured_context_in_docker_projects() {
		let home = Home::new();
		home.write(
			".docker/config.json",
			r#"{"auths":{"ghcr.io":{"auth":"c2VjcmV0"}},"currentContext":"orbstack"}"#,
		);
		assert_eq!(text(home.compute(&DockerContext, &[])), None, "no Dockerfile or compose file");
		home.write("work/compose.yaml", "services: {}\n");
		assert_eq!(
			shown(home.compute(&DockerContext, &[])),
			Some((
				String::new(),
				DOCKER_BG.to_owned(),
				"white".to_owned(),
				DOCKER_ICON.to_owned(),
				"orbstack".to_owned()
			))
		);
		home.write(".docker/config.json", r#"{"currentContext":"colima"}"#);
		assert_eq!(
			text(home.compute(&DockerContext, &[])),
			some("", "colima"),
			"follows `docker context use`"
		);
		home.write("custom/config.json", r#"{"currentContext":"remote"}"#);
		let dir = home.path().join("custom");
		let env = [("DOCKER_CONFIG", dir.to_str().unwrap())];
		assert_eq!(text(home.compute(&DockerContext, &env)), some("", "remote"));
	}

	#[test]
	fn docker_context_prefers_the_environment_like_docker() {
		let home = Home::new();
		home.write("work/Dockerfile", "FROM scratch\n");
		home.write(".docker/config.json", r#"{"currentContext":"orbstack"}"#);
		assert_eq!(text(home.compute(&DockerContext, &[("DOCKER_CONTEXT", "ci")])), some("", "ci"));
		let env = [("DOCKER_CONTEXT", "ci"), ("DOCKER_HOST", "tcp://build:2376")];
		assert_eq!(text(home.compute(&DockerContext, &env)), some("", "tcp://build:2376"));
		let env = [("DOCKER_HOST", "tcp://build:2376"), ("DOCKER_MACHINE_NAME", "dev")];
		assert_eq!(text(home.compute(&DockerContext, &env)), some("", "dev"));
	}

	#[test]
	fn docker_context_hides_the_default_contexts() {
		let home = Home::new();
		home.write("work/docker-compose.yml", "services: {}\n");
		assert_eq!(text(home.compute(&DockerContext, &[])), None, "no config");
		home.write(".docker/config.json", r#"{"auths":{}}"#);
		assert_eq!(text(home.compute(&DockerContext, &[])), None, "no current context");
		for context in ["default", "desktop-linux"] {
			home.write(".docker/config.json", &format!(r#"{{"currentContext":"{context}"}}"#));
			assert_eq!(text(home.compute(&DockerContext, &[])), None, "{context}");
		}
		let env = [("DOCKER_HOST", "unix:///var/run/docker.sock")];
		assert_eq!(text(home.compute(&DockerContext, &env)), None, "local socket");
	}

	#[test]
	fn google_app_cred_classifies_other_credentials_and_hides_without_them() {
		let home = Home::new();
		home.write(
			"work/user.json",
			r#"{"type":"authorized_user","client_id":"x","refresh_token":"t"}"#,
		);
		let env = [("GOOGLE_APPLICATION_CREDENTIALS", "user.json")];
		assert_eq!(text(home.compute(&GoogleAppCred, &env)), some("", "authorized_user::"));
		assert_eq!(text(home.compute(&GoogleAppCred, &[])), None, "not set");
		let env = [("GOOGLE_APPLICATION_CREDENTIALS", "missing.json")];
		assert_eq!(text(home.compute(&GoogleAppCred, &env)), None, "missing file");
		home.write("work/bad.json", r#"{"type":{"nested":true}}"#);
		let env = [("GOOGLE_APPLICATION_CREDENTIALS", "bad.json")];
		assert_eq!(text(home.compute(&GoogleAppCred, &env)), None, "not plain values");
	}
}
