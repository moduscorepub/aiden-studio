//! DRM client usage stats as Linux drivers print them in
//! `/proc/<pid>/fdinfo/<fd>` (the kernel's `drm-usage-stats` format): engine
//! busy time in nanoseconds (`drm-engine-<class>`, i915, amdgpu, msm,
//! panfrost…) or busy and total GPU cycles (`drm-cycles-<class>` /
//! `drm-total-cycles-<class>`, xe), engines per
//! class (`drm-engine-capacity-<class>`), and memory per region
//! (`drm-total-<region>`, or `drm-memory-<region>` on older amdgpu).

/// Usage counters of one DRM client.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Client {
	/// `drm-client-id`: one client may sit behind several (duplicated) fds.
	pub id:      Option<u64>,
	/// Counters per engine class.
	pub engines: Vec<Engine>,
	/// Bytes summed over the `drm-total-<region>` keys.
	pub total:   Option<u64>,
	/// Bytes summed over the `drm-memory-<region>` keys.
	pub memory:  Option<u64>,
}

/// Busy counters of one engine class.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Engine {
	/// Class name (`render`, `gfx`, `rcs`…).
	pub name:     String,
	/// Busy nanoseconds, or busy cycles when `cycles` is set.
	pub busy:     u64,
	/// Total GPU cycles (cycle-counting drivers).
	pub cycles:   Option<u64>,
	/// Engines of this class (`drm-engine-capacity-<class>`), at least 1.
	pub capacity: u32,
}

impl Client {
	/// Parses one fdinfo file; a client without DRM keys comes back empty.
	pub fn parse(text: &str) -> Self {
		let mut client = Self::default();
		for line in text.lines() {
			let Some((key, value)) = line.split_once(':') else {
				continue;
			};
			let Some(key) = key.trim().strip_prefix("drm-") else {
				continue;
			};
			let value = value.trim();
			if key == "client-id" {
				client.id = value.parse().ok();
			} else if let Some(name) = key.strip_prefix("engine-capacity-") {
				if let Ok(capacity) = value.parse::<u32>() {
					client.engine(name).capacity = capacity.max(1);
				}
			} else if let Some(name) = key.strip_prefix("engine-") {
				if let Some(ns) = value.strip_suffix("ns").and_then(|v| v.trim().parse().ok()) {
					client.engine(name).busy = ns;
				}
			} else if let Some(name) = key.strip_prefix("total-cycles-") {
				if let Ok(cycles) = value.parse() {
					client.engine(name).cycles = Some(cycles);
				}
			} else if let Some(name) = key.strip_prefix("cycles-") {
				if let Ok(cycles) = value.parse() {
					client.engine(name).busy = cycles;
				}
			} else if key.starts_with("total-") {
				if let Some(bytes) = bytes(value) {
					client.total = Some(client.total.unwrap_or(0) + bytes);
				}
			} else if key.starts_with("memory-")
				&& let Some(bytes) = bytes(value)
			{
				client.memory = Some(client.memory.unwrap_or(0) + bytes);
			}
		}
		client
	}

	/// Whether the driver reports engine usage for this client.
	pub const fn has_engines(&self) -> bool {
		!self.engines.is_empty()
	}

	/// GPU memory attributed to the client, when the driver reports any.
	pub fn bytes(&self) -> Option<u64> {
		self.total.or(self.memory)
	}

	/// Busy fraction (0..=1) of the client's busiest engine class since
	/// `before`, `wall_ns` nanoseconds earlier.
	pub fn busy(&self, before: &Self, wall_ns: f64) -> f64 {
		self
			.engines
			.iter()
			.filter_map(|e| {
				let b = before.engines.iter().find(|b| b.name == e.name)?;
				let busy = e.busy.saturating_sub(b.busy) as f64;
				let span = match (e.cycles, b.cycles) {
					(Some(now), Some(then)) => now.saturating_sub(then) as f64,
					(None, None) => wall_ns,
					_ => return None,
				};
				(span > 0.0).then(|| busy / span / f64::from(e.capacity))
			})
			.fold(0.0, f64::max)
			.min(1.0)
	}

	/// The engine named `name`, added when new.
	fn engine(&mut self, name: &str) -> &mut Engine {
		let i = self
			.engines
			.iter()
			.position(|e| e.name == name)
			.unwrap_or_else(|| {
				self.engines.push(Engine {
					name:     name.to_owned(),
					busy:     0,
					cycles:   None,
					capacity: 1,
				});
				self.engines.len() - 1
			});
		&mut self.engines[i]
	}
}

/// Bytes of a memory value: a count with an optional `KiB`/`MiB`/`GiB` unit.
fn bytes(value: &str) -> Option<u64> {
	let (count, unit) = value.split_once(' ').unwrap_or((value, ""));
	let scale = match unit.trim() {
		"" => 1,
		"KiB" => 1 << 10,
		"MiB" => 1 << 20,
		"GiB" => 1 << 30,
		_ => return None,
	};
	count.parse::<u64>().ok().map(|n| n * scale)
}

#[cfg(test)]
mod tests {
	use super::*;

	const I915: &str = "pos:\t0\nflags:\t02100002\ndrm-driver:\ti915\ndrm-client-id:\t7\ndrm-pdev:\\
	                    \
	                    t0000:00:02.0\ndrm-engine-render:\t1000000000 ns\ndrm-engine-copy:\t0 \
	                    ns\ndrm-engine-video:\t400000000 \
	                    ns\ndrm-engine-capacity-video:\t2\ndrm-total-system0:\t2048 \
	                    KiB\ndrm-resident-system0:\t1024 KiB\n";

	#[test]
	fn busiest_engine_over_wall_time() {
		let before = Client::parse(I915);
		let after = Client::parse(
			&I915
				.replace("1000000000 ns", "1250000000 ns")
				.replace("400000000 ns", "1400000000 ns"),
		);
		assert_eq!(after.id, Some(7));
		// Render: 0.25 s of 1 s; video: 1 s over 2 engines = 0.5.
		assert!((after.busy(&before, 1e9) - 0.5).abs() < 1e-9);
	}

	#[test]
	fn cycle_counters_divide_by_total_cycles() {
		let before =
			Client::parse("drm-client-id: 3\ndrm-cycles-rcs: 100\ndrm-total-cycles-rcs: 1000\n");
		let after =
			Client::parse("drm-client-id: 3\ndrm-cycles-rcs: 400\ndrm-total-cycles-rcs: 2000\n");
		// 300 busy of 1000 cycles, whatever the wall time.
		assert!((after.busy(&before, 5e9) - 0.3).abs() < 1e-9);
	}

	#[test]
	fn new_engines_and_counter_resets_count_as_idle() {
		let before = Client::parse("drm-engine-gfx: 500 ns\n");
		let after = Client::parse("drm-engine-gfx: 100 ns\ndrm-engine-compute: 900 ns\n");
		assert_eq!(after.busy(&before, 1000.0), 0.0);
	}

	#[test]
	fn memory_prefers_total_over_legacy_keys() {
		assert_eq!(Client::parse(I915).bytes(), Some(2048 << 10));
		let amd =
			Client::parse("drm-memory-vram: 3 MiB\ndrm-memory-gtt: 512 KiB\ndrm-engine-gfx: 0 ns\n");
		assert_eq!(amd.bytes(), Some((3 << 20) + (512 << 10)));
		assert!(amd.has_engines());
		let bare = Client::parse("pos: 0\nflags: 0\n");
		assert_eq!(bare.bytes(), None);
		assert!(!bare.has_engines());
	}
}
