//! The Network widget's card: the meters' host's traffic and the link it runs
//! over, where the bar only fits the two speeds.
//!
//! - Download and upload now, as two figures, over a mirrored graph of the
//!   meters' window (received above the axis, sent below, on one scale so their
//!   sizes compare), its scale named in its corner.
//! - The window's peak and average speeds and what it moved, beside what the
//!   link moved since boot (its interface's counters).
//! - The link: its kind and name in the header (`Wi-Fi · en0`), then its IP
//!   address (a button copies it), router and any other interface with an
//!   address of its own (a VPN, a second link); "Not connected" offline.
//! - The foot says how often it measures, and (macOS) opens the network
//!   settings.
//!
//! The speeds come from the meters' samples ([`super::super::feeds`]); the
//! link is looked up off the UI thread ([`look`]: the system's primary
//! interface, its addresses and counters) when the card opens and every
//! [`LOOK`] while it shows. Under `widgets fixture` a fixed link stands in.
//!
//! For a remote host the speeds are the host's; the header names the host,
//! and the link (this machine's) and the settings button hide.

use std::{
	net::{IpAddr, Ipv4Addr, Ipv6Addr},
	rc::Rc,
};

use aiden_i18n::tr;
use aiden_math::{DSize, DVec2};
use aiden_procs::Vitals;
use aiden_ui::{Document, NodeId, ui};
use aiden_studio_icons::Icon;

use super::{
	super::{draw::SPAN, feeds::EVERY},
	Card,
};
use crate::view::{procs::units, widgets::face::Cx};

/// The graph's box (px): the card's inner width, and its height.
const GRAPH: DSize = DSize::new(272.0, 60.0);
/// The least the graph's scale reads (bytes/s), so an idle line stays low.
const FLOOR: u64 = 64 << 10;
/// How often the link is looked up again while the card shows.
#[cfg(desktop)]
const LOOK: std::time::Duration = std::time::Duration::from_secs(5);

/// The Network widget's card.
pub fn card() -> Box<dyn Card> {
	Box::new(Network::default())
}

/// Received and sent figures (bytes, or bytes per second).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Pair {
	/// Received.
	rx: u64,
	/// Sent.
	tx: u64,
}

/// What kind of link carries the traffic.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
#[cfg_attr(not(desktop), expect(dead_code, reason = "only the native lookup finds these links"))]
enum Kind {
	/// Wi-Fi.
	WiFi,
	/// A cable.
	Ethernet,
	/// A cellular modem.
	Cellular,
	/// A tunnel.
	Vpn,
	/// Anything else.
	Other,
}

impl Kind {
	/// Its name, where the system gives the link none.
	fn word(self) -> std::borrow::Cow<'static, str> {
		match self {
			Self::WiFi => tr!("widgets.cards_network.kind_wifi"),
			Self::Ethernet => tr!("widgets.cards_network.kind_ethernet"),
			Self::Cellular => tr!("widgets.cards_network.kind_cellular"),
			Self::Vpn => tr!("widgets.cards_network.kind_vpn"),
			Self::Other => tr!("widgets.cards_network.kind_other"),
		}
	}

	/// Its icon.
	const fn icon(self) -> Icon {
		match self {
			Self::WiFi => Icon::Wifi,
			Self::Ethernet => Icon::Ethernet,
			Self::Vpn => Icon::Shield,
			Self::Cellular | Self::Other => Icon::Globe,
		}
	}
}

/// The link the traffic runs over: the system's primary interface.
#[derive(Clone, Debug, PartialEq, Eq)]
struct Link {
	/// Its interface (`en0`).
	interface: String,
	/// Its kind.
	kind:      Kind,
	/// What the network settings call it (`Wi-Fi`), if they do.
	label:     Option<String>,
	/// Its router.
	router:    Option<IpAddr>,
	/// Its IPv4 address.
	ipv4:      Option<Ipv4Addr>,
	/// Its global IPv6 address.
	ipv6:      Option<Ipv6Addr>,
	/// What it moved since boot (its counters), where they read.
	boot:      Option<Pair>,
	/// Other interfaces up with a routable IPv4 address of their own.
	others:    Vec<(String, IpAddr)>,
}

impl Link {
	/// Its name: the settings' label, else its kind's.
	fn name(&self) -> std::borrow::Cow<'_, str> {
		self
			.label
			.as_deref()
			.map_or_else(|| self.kind.word(), std::borrow::Cow::Borrowed)
	}

	/// The address worth copying: IPv4, else IPv6.
	fn address(&self) -> Option<IpAddr> {
		self
			.ipv4
			.map(IpAddr::V4)
			.or_else(|| self.ipv6.map(IpAddr::V6))
	}
}

/// The traffic the meters' window holds.
#[derive(Clone, Debug, Default, PartialEq)]
struct Traffic {
	/// The newest sample's `seq` (0: no sample yet).
	seq:    u64,
	/// The newest speeds.
	now:    Pair,
	/// The window's fastest speeds.
	peak:   Pair,
	/// The window's average speeds.
	avg:    Pair,
	/// What the window moved (bytes).
	moved:  Pair,
	/// How long the window spans (s).
	span:   u64,
	/// Its speeds, oldest first.
	series: Vec<Pair>,
}

impl Traffic {
	/// The traffic in `history` (oldest first).
	fn of(history: &std::collections::VecDeque<Vitals>) -> Self {
		let Some(last) = history.back() else {
			return Self::default();
		};
		let series: Vec<Pair> = history
			.iter()
			.map(|v| Pair { rx: v.net_rx, tx: v.net_tx })
			.collect();
		let n = series.len() as u64;
		let every = EVERY.as_secs();
		let sum = series.iter().fold(Pair::default(), |s, p| Pair {
			rx: s.rx.saturating_add(p.rx),
			tx: s.tx.saturating_add(p.tx),
		});
		Self {
			seq: last.seq,
			now: Pair { rx: last.net_rx, tx: last.net_tx },
			peak: series
				.iter()
				.fold(Pair::default(), |m, p| Pair { rx: m.rx.max(p.rx), tx: m.tx.max(p.tx) }),
			avg: Pair { rx: sum.rx / n, tx: sum.tx / n },
			moved: Pair { rx: sum.rx.saturating_mul(every), tx: sum.tx.saturating_mul(every) },
			span: n * every,
			series,
		}
	}
}

/// Where the link lookup stands.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
enum Linked {
	/// Not looked up yet.
	#[default]
	Unknown,
	/// No route out.
	#[cfg_attr(
		not(desktop),
		expect(dead_code, reason = "only the desktop link lookups find no route")
	)]
	Offline,
	/// Over this link.
	Up(Link),
}

/// The link lookups running for the card.
#[cfg(desktop)]
struct Looks {
	/// Where lookups send what they found.
	tx:    flume::Sender<Option<Link>>,
	/// What they found.
	rx:    flume::Receiver<Option<Link>>,
	/// One runs.
	busy:  bool,
	/// When the last one started.
	asked: Option<web_time::Instant>,
}

/// The last window of samples and the independently sampled link.
#[derive(Default)]
struct Network {
	traffic: Option<Rc<Traffic>>,
	linked:  Linked,
	#[cfg(desktop)]
	looks:   Option<Looks>,
	remote:  Option<String>,
	fixed:   bool,
}

impl Card for Network {
	fn read(&mut self, cx: &Cx<'_>) -> bool {
		let feeds = &cx.app.widgets.feeds;
		let remote = super::super::feeds::remote(cx.app);
		let mut changed = self.remote.as_deref() != remote || self.fixed != feeds.fixed();
		if changed {
			self.remote = remote.map(str::to_owned);
			self.fixed = feeds.fixed();
			self.linked = if self.fixed {
				Linked::Up(fixture())
			} else {
				Linked::Unknown
			};
			#[cfg(desktop)]
			{
				self.looks = None;
			}
		}
		let seq = feeds.vitals.back().map_or(0, |v| v.seq);
		if changed
			|| self
				.traffic
				.as_ref()
				.is_none_or(|t| seq != t.seq || feeds.vitals.len() != t.series.len())
		{
			self.traffic = Some(Rc::new(Traffic::of(&feeds.vitals)));
			changed = true;
		}
		if !self.fixed
			&& remote.is_none()
			&& let Some(linked) = self.poll(cx)
			&& linked != self.linked
		{
			self.linked = linked;
			changed = true;
		}
		changed
	}

	fn paint(&mut self, doc: &mut Document, body: NodeId) {
		let Some(t) = &self.traffic else { return };
		let none = t.series.is_empty();
		let link = match (&self.linked, self.remote.as_deref()) {
			(Linked::Up(link), None) => Some(link),
			_ => None,
		};
		let offline = self.remote.is_none() && matches!(self.linked, Linked::Offline);
		let name = match (self.remote.as_deref(), link) {
			(Some(host), _) => std::borrow::Cow::Borrowed(host),
			(_, Some(link)) => link.name(),
			_ if offline => tr!("widgets.cards_network.offline"),
			_ => std::borrow::Cow::Borrowed(""),
		};
		let iface = link.map_or("", |l| l.interface.as_str());
		let kind = link.map_or(Kind::Other, |l| l.kind);
		let boot = link.and_then(|l| l.boot);
		let figure = |n| {
			if none {
				(String::from("—"), "")
			} else {
				figure(n)
			}
		};
		let speed = |n| if none { String::from("—") } else { rate(n) };
		let size = |n| {
			if none {
				String::from("—")
			} else {
				units::size(n)
			}
		};
		let every = EVERY.as_secs();
		doc.memo::<NetworkAction, _>(body, (), |doc, body| {
			doc.on_action::<NetworkAction>(body, |doc, &action| {
				match action {
					NetworkAction::Copy(ip) => doc.copy(ip.to_string()),
					NetworkAction::Settings => {
						#[cfg(target_os = "macos")]
						crate::view::defer(doc, |app| {
							app.system
								.open_url("x-apple.systempreferences:com.apple.Network-Settings.extension");
						});
					},
				}
				true
			});
		});
		ui!(patch doc, body =>
			<div>
				<div class="wgc-head">
					<span class="wgc-ico" aria-hidden="true"><i:{kind.icon()}/></span>
					<span class="wgc-title">{tr!("widgets.cards_network.network")}</span>
					<span class="wgc-network-link">
						<span class="wgc-network-kind">{name}</span>
						<span class="wgc-network-if" class:none={iface.is_empty()}>{iface}</span>
					</span>
				</div>
				<div class="wgc-network-heroes" memo={(none, t.now)}>
					for (dir, (num, unit)) in [("rx", figure(t.now.rx)), ("tx", figure(t.now.tx))], key = dir {
						<div class="wgc-network-hero" data-dir={dir}>
							<span class="wgc-network-cap">
								if dir == "rx" { <i:arrow-down/>{tr!("widgets.cards_network.download")} }
								else { <i:arrow-up/>{tr!("widgets.cards_network.upload")} }
							</span>
							<span class="wgc-network-fig"><span class="wgc-num">{num}</span><span class="wgc-unit">{unit}</span></span>
						</div>
					}
				</div>
				{|doc, parent| graph(doc, parent, t)}
				<div class="wgc-sec wgc-network-table">
					<div class="wgc-sh">
						<span>{tr!("widgets.cards_network.traffic")}</span>
						<span class="wgc-network-cols"><span>{tr!("widgets.cards_network.down")}</span><span>{tr!("widgets.cards_network.up")}</span></span>
					</div>
					<div class="wgc-row" memo={(none, t.peak)}>
						<span class="wgc-k">{tr!("widgets.cards_network.peak")}</span>
						<span class="wgc-v wgc-network-c">{speed(t.peak.rx)}</span><span class="wgc-v wgc-network-c">{speed(t.peak.tx)}</span>
					</div>
					<div class="wgc-row" memo={(none, t.avg)}>
						<span class="wgc-k">{tr!("widgets.cards_network.average")}</span>
						<span class="wgc-v wgc-network-c">{speed(t.avg.rx)}</span><span class="wgc-v wgc-network-c">{speed(t.avg.tx)}</span>
					</div>
					<div class="wgc-row" memo={(t.span, t.moved)}>
						<span class="wgc-k">{tr!("widgets.cards_network.last", value = aiden_i18n::Arg::display(&(span(t.span))),)}</span>
						<span class="wgc-v wgc-network-c">{size(t.moved.rx)}</span><span class="wgc-v wgc-network-c">{size(t.moved.tx)}</span>
					</div>
					<div class="wgc-row" memo={boot}>
						<span class="wgc-k">{tr!("widgets.cards_network.since_boot")}</span>
						<span class="wgc-v wgc-network-c">{boot.map_or_else(|| String::from("—"), |b| units::size(b.rx))}</span>
						<span class="wgc-v wgc-network-c">{boot.map_or_else(|| String::from("—"), |b| units::size(b.tx))}</span>
					</div>
				</div>
				<div class="wgc-sec wgc-network-conn" hidden={!offline && link.is_none()}>
					if offline {
						<div class="wgc-row wgc-network-off">
							<span class="wgc-k">{tr!("widgets.cards_network.not_connected")}</span>
							<span class="wgc-network-hint">{tr!("widgets.cards_network.no_route_to_the_internet")}</span>
						</div>
					} else if let Some(link) = link {
						<div class="wgc-sh"><span>{tr!("widgets.cards_network.connection")}</span></div>
						if let Some(ip) = link.address() {
							<div class="wgc-row" memo={ip}>
								<span class="wgc-k">{if ip.is_ipv4() { tr!("widgets.cards_network.ip_address") } else { tr!("widgets.cards_network.ipv6_address") }}</span>
								<span class="wgc-v wgc-network-ip">{ip.to_string()}</span>
								<button class="wgc-act wgc-network-copy" class:done={false} aria-label={tr!("widgets.cards_network.copy_ip_address")} title={tr!("widgets.cards_network.copy_ip_address")}
									on:click={move |doc, ev| {
										ev.stop();
										doc.emit(ev.current, NetworkAction::Copy(ip));
										doc.add_class(ev.current, "done");
										doc.set_attr(ev.current, "title", tr!("widgets.cards_network.copied"));
									}}
									on:pointerleave={|doc, ev| {
										doc.remove_class(ev.current, "done");
										doc.set_attr(ev.current, "title", tr!("widgets.cards_network.copy_ip_address"));
									}}>
									<i:copy class="wgc-ic-copy"/><i:check class="wgc-ic-done"/>
								</button>
							</div>
						}
						if let Some(router) = link.router {
							<div class="wgc-row" memo={router}>
								<span class="wgc-k">{tr!("widgets.cards_network.router")}</span><span class="wgc-v">{router.to_string()}</span>
							</div>
						}
						for (iface, ip) in &link.others, key = iface.clone() {
							<div class="wgc-row" memo={*ip}>
								<span class="wgc-k">{tr!("widgets.cards_network.also_on")}<span class="wgc-network-also">{iface.as_str()}</span></span>
								<span class="wgc-v">{ip.to_string()}</span>
							</div>
						}
					}
				</div>
				<div class="wgc-foot" memo={(none, self.remote.is_some())}>
					<span class="wgc-hint">{if none {
						tr!("widgets.cards_network.waiting_for_the_first_reading").into_owned()
					} else {
						tr!("widgets.cards_network.measured_every_s", every = aiden_i18n::Arg::display(&every))
					}}</span>
					if cfg!(target_os = "macos") {
						<button class="wgc-btn" hidden={self.remote.is_some()} title={tr!("widgets.cards_network.open_system_settings_network")}
							on:click={|doc, ev| { ev.stop(); doc.emit(ev.current, NetworkAction::Settings); }}>
							<i:gear/>{tr!("widgets.cards_network.network_settings")}
						</button>
					}
				</div>
			</div>
		);
	}
}

#[derive(Clone, Copy)]
enum NetworkAction {
	Copy(IpAddr),
	Settings,
}

impl Network {
	/// Starts a link lookup when none ran for [`LOOK`], and takes what
	/// the last one found.
	#[cfg(desktop)]
	fn poll(&mut self, cx: &Cx<'_>) -> Option<Linked> {
		let looks = self.looks.get_or_insert_with(|| {
			let (tx, rx) = flume::unbounded();
			Looks { tx, rx, busy: false, asked: None }
		});
		let mut found = None;
		while let Ok(link) = looks.rx.try_recv() {
			looks.busy = false;
			found = Some(link.map_or(Linked::Offline, Linked::Up));
		}
		let now = web_time::Instant::now();
		if !looks.busy && looks.asked.is_none_or(|at| now.duration_since(at) >= LOOK) {
			looks.busy = true;
			looks.asked = Some(now);
			let tx = looks.tx.clone();
			let wake = cx.app.widgets.feeds.wake().clone();
			aiden_thread::pool(aiden_thread::Qos::Utility).spawn(move || {
				if tx.send(look()).is_ok() {
					wake.wake();
				}
			});
		}
		found
	}

	/// No link lookups here: nothing to show.
	#[cfg(not(desktop))]
	#[expect(clippy::missing_const_for_fn, reason = "the desktop lookup's signature")]
	fn poll(&mut self, cx: &Cx<'_>) -> Option<Linked> {
		let _ = (self, cx);
		None
	}
}

/// Both directions share one axis and scale. A link lookup alone must
/// not regenerate the sample paths.
fn graph(doc: &mut Document, parent: NodeId, traffic: &Rc<Traffic>) -> NodeId {
	let root = ui!(retain doc, parent => <div class="wgc-network-graph"/>);
	doc.memo::<Traffic, _>(root, Rc::clone(traffic), |doc, root| {
		plot_window(doc, root, traffic);
	});
	root
}

fn plot_window(doc: &mut Document, parent: NodeId, traffic: &Traffic) {
	let DSize { w, h } = GRAPH;
	let mid = h / 2.0;
	let (top, label) = scale(traffic.peak.rx.max(traffic.peak.tx));
	let n = traffic.series.len().min(SPAN);
	let samples = &traffic.series[traffic.series.len() - n..];
	let plot = |rx: bool| {
		let sign: f64 = if rx { -1.0 } else { 1.0 };
		let mut points = [None; SPAN];
		for (i, sample) in samples.iter().enumerate() {
			let x = aiden_kit::meter::at(SPAN - n + i, SPAN);
			let value = if rx { sample.rx } else { sample.tx };
			#[expect(clippy::cast_precision_loss, reason = "a graph's share")]
			let share = (value as f64 / top as f64).min(1.0);
			let y = sign.mul_add(share * (mid - 3.0), mid);
			points[i] = Some(DVec2::new(x, 1.0 - y / h));
		}
		let points = &points[..n];
		let (line, area) = aiden_kit::meter::paths(points, w, h, mid);
		(rx, line, area, points.last().copied().flatten())
	};
	ui!(retain doc, parent =>
		<svg class="wgc-network-svg" viewBox={format!("0 0 {w} {h}")} aria-hidden="true">
			<line class="wgc-network-axis" x1="0" y1={format!("{mid:.1}")} x2={format!("{w}")} y2={format!("{mid:.1}")} stroke="currentColor" stroke-width="1"/>
			for (rx, line, area, dot) in [plot(true), plot(false)], key = rx {
				<g class={if rx { "wgc-network-rx" } else { "wgc-network-tx" }}>
					<path d={area} fill="currentColor" fill-opacity={if rx { "0.18" } else { "0.14" }} stroke="none"/>
					<path d={line} fill="none" stroke="currentColor" stroke-width="1.25" stroke-linecap="round" stroke-linejoin="round"/>
					<circle r="2" fill="currentColor" hidden={dot.is_none()} cx={dot.map(|p| format!("{:.1}", p.x * w))} cy={dot.map(|p| format!("{:.1}", (1.0 - p.y) * h))}/>
				</g>
			}
		</svg>
	);
	ui!(retain doc, parent => <span class="wgc-network-scale">{(n != 0).then_some(label)}</span>);
}

/// A speed as a figure and its unit: `1.2` `MB/s` (idle: `0` `B/s`).
fn figure(speed: u64) -> (String, &'static str) {
	let text = units::size(speed);
	let (n, unit) = text.split_once(' ').unwrap_or((&text, "B"));
	let unit = match unit {
		"KB" => "KB/s",
		"MB" => "MB/s",
		"GB" => "GB/s",
		"TB" => "TB/s",
		_ => "B/s",
	};
	(n.to_owned(), unit)
}

/// A speed as text: `1.2 MB/s` (idle: `0 B/s`).
fn rate(speed: u64) -> String {
	let (n, unit) = figure(speed);
	format!("{n} {unit}")
}

/// The graph's scale for a window peaking at `peak` bytes/s: a round
/// binary amount at or above it (and [`FLOOR`]), and its name (`1.5 MB/s`).
fn scale(peak: u64) -> (u64, String) {
	let peak = peak.max(FLOOR);
	let mut unit = 1u64;
	while peak / unit >= 1024 {
		unit <<= 10;
	}
	#[expect(clippy::cast_precision_loss, reason = "a graph's scale")]
	let nice = aiden_kit::meter::nice(peak as f64 / unit as f64);
	#[expect(clippy::cast_possible_truncation, clippy::cast_sign_loss, reason = "a positive scale")]
	let top = (nice * unit as f64).ceil() as u64;
	(top, rate(top))
}

/// A window's length: `80 s`, `2 min`, `1 min 20 s`.
fn span(secs: u64) -> String {
	match (secs / 60, secs % 60) {
		(0, s) => tr!("widgets.cards_network.s", s = aiden_i18n::Arg::display(&s)),
		(m, 0) => tr!("widgets.cards_network.min", m = aiden_i18n::Arg::display(&m)),
		(m, s) => tr!(
			"widgets.cards_network.min_s",
			m = aiden_i18n::Arg::display(&m),
			s = aiden_i18n::Arg::display(&s),
		),
	}
}

/// The link scenarios show (`widgets fixture`).
fn fixture() -> Link {
	const GB: u64 = 1 << 30;
	Link {
		interface: String::from("en0"),
		kind:      Kind::WiFi,
		label:     Some(String::from("Wi-Fi")),
		router:    Some(IpAddr::V4(Ipv4Addr::new(192, 168, 1, 1))),
		ipv4:      Some(Ipv4Addr::new(192, 168, 1, 42)),
		ipv6:      None,
		boot:      Some(Pair { rx: 18 * GB + 420 * (GB >> 10), tx: 2 * GB + 130 * (GB >> 10) }),
		others:    vec![(String::from("utun4"), IpAddr::V4(Ipv4Addr::new(100, 101, 7, 12)))],
	}
}

/// Prefixes of interfaces that only carry this machine's own guests
/// (containers, virtual machines) or Apple's peer links: never "also on".
#[cfg(desktop)]
const LOCAL: [&str; 11] =
	["bridge", "docker", "br-", "veth", "virbr", "vmnet", "lxc", "cni", "awdl", "llw", "anpi"];

/// Looks the link up: the system's primary interface (else, where the
/// system names none, the busiest one with a routable IPv4 address), its
/// addresses and counters, and the other interfaces with an address of
/// their own; `None` offline. Off the UI thread: it lists every interface.
#[cfg(desktop)]
fn look() -> Option<Link> {
	use aiden_os::net::{self, LinkKind};
	let addresses = net::addresses().unwrap_or_default();
	let networks = sysinfo::Networks::new_with_refreshed_list().ok();
	let routable = |ip: &IpAddr| match ip {
		IpAddr::V4(v4) => !v4.is_loopback() && !v4.is_link_local() && !v4.is_unspecified(),
		IpAddr::V6(_) => false,
	};
	let counters = |name: &str| {
		networks
			.as_ref()?
			.iter()
			.find(|(n, _)| n.to_str() == Some(name))
			.map(|(_, d)| Pair { rx: d.total_received(), tx: d.total_transmitted() })
	};
	let (interface, kind, label, router) = if let Some(p) = net::primary() {
		let kind = match p.kind {
			LinkKind::WiFi => Kind::WiFi,
			LinkKind::Ethernet => Kind::Ethernet,
			LinkKind::Cellular => Kind::Cellular,
			LinkKind::Vpn => Kind::Vpn,
			LinkKind::Other => Kind::Other,
		};
		(p.interface, kind, p.label, p.router)
	} else {
		let busiest = addresses
			.iter()
			.filter(|a| a.up && routable(&a.ip))
			.max_by_key(|a| counters(&a.interface).map_or(0, |c| c.rx.saturating_add(c.tx)))?;
		(busiest.interface.clone(), Kind::Other, None, None)
	};
	let mine = || {
		addresses
			.iter()
			.filter(|a| a.interface == interface)
			.map(|a| a.ip)
	};
	let ipv4 = mine().find_map(|ip| match ip {
		IpAddr::V4(v4) if routable(&ip) => Some(v4),
		_ => None,
	});
	let ipv6 = mine().find_map(|ip| match ip {
		IpAddr::V6(v6) if v6.segments()[0] & 0xe000 == 0x2000 => Some(v6),
		_ => None,
	});
	let mut others: Vec<(String, IpAddr)> = Vec::new();
	for a in &addresses {
		if a.up
			&& routable(&a.ip)
			&& a.interface != interface
			&& !LOCAL.iter().any(|p| a.interface.starts_with(p))
			&& !others.iter().any(|(n, _)| *n == a.interface)
			&& others.len() < 3
		{
			others.push((a.interface.clone(), a.ip));
		}
	}
	Some(Link { boot: counters(&interface), interface, kind, label, router, ipv4, ipv6, others })
}

#[cfg(test)]
mod tests {
	use super::*;

	#[test]
	fn scale_rounds_up_in_binary_units() {
		assert_eq!(scale(0).1, "80 KB/s", "idle reads the floor, rounded");
		assert_eq!(scale(1_300 << 10).1, "1.5 MB/s");
		assert_eq!(scale(700 << 10).1, "800 KB/s");
		assert!(scale(5 << 20).0 >= 5 << 20, "the scale holds the peak");
	}

	#[test]
	fn figures_split_number_and_unit() {
		assert_eq!(figure(0), (String::from("0"), "B/s"));
		assert_eq!(figure(1_258_291), (String::from("1.2"), "MB/s"));
		assert_eq!(span(80), "1 min 20 s");
		assert_eq!(span(40), "40 s");
	}
}
