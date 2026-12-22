//! YAML access shared by `pnpm-lock.yaml`, Berry's `yarn.lock`,
//! `pnpm-workspace.yaml` and `.yarnrc.yml`.

use yaml_rust::Yaml;

/// A scalar as text (numbers and booleans as written).
pub fn scalar(yaml: &Yaml) -> Option<String> {
	match yaml {
		Yaml::String(s) | Yaml::Real(s) => Some(s.clone()),
		Yaml::Integer(i) => Some(i.to_string()),
		Yaml::Boolean(b) => Some(b.to_string()),
		_ => None,
	}
}

/// A map's entries with scalar keys, in file order.
pub fn entries(yaml: &Yaml) -> impl Iterator<Item = (String, &Yaml)> {
	yaml
		.as_hash()
		.into_iter()
		.flatten()
		.filter_map(|(k, v)| Some((scalar(k)?, v)))
}
