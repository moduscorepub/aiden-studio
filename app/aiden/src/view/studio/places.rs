//! The places at the head of the window's one sidebar: the legal entity, the
//! three an engineer works in, the three without a terminal and, where no tab
//! is listed under them, the terminal itself. Each says in a word how it
//! stands. The run wears the window's one gold dot while it waits, unless the
//! open page shows something in gold itself.

use aiden_kit::{Menu, MenuItem};
use aiden_studio_icons::Icon;
use aiden_ui::{NodeId, ui};

use super::{ENTITIES, StudioAction, StudioSurface, dispatch, page};
use crate::view::{Aiden, prefs, vtabs};

struct Place {
	to:    StudioSurface,
	name:  &'static str,
	icon:  Icon,
	/// How it stands, in a word.
	count: String,
}

/// Mounts the places over the sidebar's tabs and the Settings row under them.
pub(super) fn mount(app: &mut Aiden) -> (NodeId, NodeId) {
	let side = app.regions.sidebar;
	let ui = &mut app.ui;
	let first = ui.children(side).first().copied();
	let nav = ui!(retain ui, side => <nav class="ad-places" aria-label="Places"/>);
	ui.insert_before(side, nav, first);
	let settings = ui!(retain ui, side =>
		<button class="nav-row ad-settings" type="button"
			on:click={|doc, _| crate::view::defer(doc, |app| {
				if prefs::is_open(app) {
					prefs::close(app);
				} else {
					prefs::open(app, None);
				}
			})}>
			<i:gear/><span class="lbl">{aiden_i18n::tr!("core.tabbar.settings")}</span>
		</button>
	);
	(nav, settings)
}

/// The legal entities, under the one this window works in.
fn open_entities(app: &mut Aiden, anchor: NodeId) {
	let current = app.studio.active_entity.clone();
	let menu = ENTITIES
		.into_iter()
		.fold(Menu::default().label("Legal entity"), |menu, code| {
			menu.item(
				MenuItem::new(page::place(code))
					.detail(code)
					.radio(code.eq_ignore_ascii_case(&current))
					.on_click(move |doc| dispatch(doc, StudioAction::SetEntity(code))),
			)
		})
		.open_below(&mut app.ui, anchor);
	app.studio.entity_menu = Some(menu);
}

pub(super) fn render(app: &mut Aiden) {
	let s = &app.studio;
	let surface = s.surface;
	let snap = &s.snapshot;
	let free = snap.team_workspace.attention.unclaimed_units;
	let units = snap.unit_dag.len();
	let done = snap
		.unit_dag
		.iter()
		.filter(|u| u.status == "completed")
		.count();
	let alerts = s.live_alerts();
	let unsigned = s.unsigned_gates();
	let some = |n: usize, text: String| if n == 0 { String::new() } else { text };

	let mut groups = vec![
		vec![
			Place {
				to:    StudioSurface::RunControl,
				name:  "Run",
				icon:  Icon::Workflow,
				count: if snap.active_intent_id.is_some() {
					snap.current_stage.clone()
				} else {
					String::new()
				},
			},
			Place {
				to:    StudioSurface::TeamWorkspace,
				name:  "Team",
				icon:  Icon::Users,
				count: some(free, format!("{free} free")),
			},
			Place {
				to:    StudioSurface::WorkplaneDeck,
				name:  "Workplane",
				icon:  Icon::Layers,
				count: some(units, format!("{done} of {units}")),
			},
		],
		vec![
			Place {
				to:    StudioSurface::Workbench,
				name:  "Workbench",
				icon:  Icon::Compass,
				count: format!("{:.1}%", s.desk.simulator.collision_pct()),
			},
			Place {
				to:    StudioSurface::Desk,
				name:  "Desk",
				icon:  Icon::Activity,
				count: some(alerts, page::count(alerts, "alert", "alerts")),
			},
			Place {
				to:    StudioSurface::Governance,
				name:  "Governance",
				icon:  Icon::Shield,
				count: some(unsigned, format!("{unsigned} open")),
			},
		],
	];
	if s.persona.is_zero_terminal() || !vtabs::column(app) {
		let tabs = app.session.tabs.len();
		groups.push(vec![Place {
			to:    StudioSurface::Terminals,
			name:  "Terminal",
			icon:  Icon::Terminal,
			count: some(tabs, tabs.to_string()),
		}]);
	}
	// Settings is a page of its own: the place under it gives up its plate, and
	// what waits there is out of sight.
	let settings_open = prefs::is_open(app);
	let gold = s.run_waits() && (settings_open || !s.page_waits());
	let at = (!settings_open).then_some(surface);
	let entity = page::place(&s.active_entity).to_owned();
	let entity_label = format!("Legal entity: {entity}");

	let (nav, settings) = (s.places_root, s.settings_row);
	let doc = &mut app.ui;
	doc.patch_attr(settings, "aria-pressed", page::flag(settings_open));
	ui!(patch doc, nav =>
		<nav class="ad-places" aria-label="Places">
			<button class="nav-row ad-entity" type="button" aria-haspopup="menu" aria-label={entity_label}
				on:click={|doc, ev| {
					let anchor = ev.current;
					crate::view::defer(doc, move |app| open_entities(app, anchor));
				}}>
				<i:lock/><span class="lbl">{entity}</span>
			</button>
			for (n, group) in groups.into_iter().enumerate(), key = n {
				<div class="ad-group">
					for p in group, key = p.name {
						<button class="nav-row" class:on={at == Some(p.to)} type="button"
							aria-current={(at == Some(p.to)).then_some("page")}
							on:click={StudioAction::SetSurface(p.to)}>
							if p.to == StudioSurface::RunControl {
								<span class="ad-run" class:you={gold} aria-hidden="true"/>
							} else {
								{|doc, parent| aiden_kit::decorative_icon(doc, p.icon, parent)}
							}
							<span class="lbl">{p.name}</span>
							<span class="meta">{p.count}</span>
						</button>
					}
				</div>
			}
		</nav>
	);
}
