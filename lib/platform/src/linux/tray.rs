//! The tray icon: a status notifier item on the session bus, the D-Bus
//! service KDE Plasma's system tray shows (and every other status notifier
//! host: GNOME's `AppIndicator` extension, Waybar, the Xfce panel), with
//! the [`Tray`]'s menu exported beside it as a dbusmenu the host draws as
//! one of its own.
//!
//! Each [`Item`] has its own connection to the bus, served by its own
//! thread (`aiden-tray`). The item is the connection's object
//! [`ITEM_PATH`] (`org.kde.StatusNotifierItem`), its menu the object
//! [`MENU_PATH`] (`com.canonical.dbusmenu`); the connection owns no name
//! beyond its unique one, which also works in a sandbox that may own none.
//! The thread answers the host's calls from what the tray holds
//! ([`model`]) and hands the user's clicks to the window through the event
//! loop's waker: a left click is [`Event::TrayClick`], the right button
//! opens the menu, where choosing a row runs it as a row of the window's own
//! menus runs (an action is [`Event::Menu`](crate::Event::Menu)). Without a
//! menu the right button is a click too. Middle clicks and the wheel over
//! the icon are taken and dropped.
//!
//! A host learns of items from `org.kde.StatusNotifierWatcher`. The item
//! registers there when it starts and again whenever the watcher's name
//! gets an owner (the panel restarted, or it started after the app at
//! login); until a watcher runs there is no icon. Closing the connection is
//! what takes the icon away: the watcher drops an item whose bus name went.
//!
//! The icon goes out as pixmaps ([`model::pixmaps`]); a template image has
//! no color of its own and hosts do not tint pixmaps, so it is drawn in the
//! desktop color scheme's text color ([`model::ink`]) and sent again when
//! the scheme changes. That is the color of the settings portal's scheme: a
//! panel themed apart from it (a dark panel on a light desktop) shows the
//! template in the desktop's color. Without an icon the item names the
//! app's icon in the icon theme. A status notifier item has nowhere to show
//! text beside its icon: [`Tray::title`] is the item's `Title`, which hosts
//! use as its name (in the tray's settings, and as the tooltip when the tray
//! has none), not as a label.

mod model;

use std::{
	collections::HashMap,
	future::{Future, poll_fn},
	mem,
	num::NonZeroU32,
	pin::Pin,
	sync::Arc,
	task::Poll,
	time::Duration,
};

use futures_core::Stream as _;
use aiden_color::Rgb8;
use aiden_thread::{Builder, Qos};
use zbus::{
	Connection, DynamicType, Message, MessageStream, ObjectPath, Signature, Type, Variant,
	as_variant,
	connection::Builder as BusBuilder,
	export::serde::{Serialize, Serializer},
	fdo,
	message::{Flags, Header, Type as MessageType},
};

use self::model::{Ids, Layout, Pixmap, Row, Value};
use super::shared::{self, Waker};
use crate::{Event, Image, Menu, Tray, app_identity};

/// The connection's root object, which lists the other two.
const ROOT_PATH: &str = "/";
/// The item's object, where the watcher's hosts look for it.
const ITEM_PATH: &str = "/StatusNotifierItem";
/// The item's interface.
const ITEM: &str = "org.kde.StatusNotifierItem";
/// The menu's object.
const MENU_PATH: &str = "/MenuBar";
/// What the item names as its menu when the tray has none: hosts then send
/// the right button to the item instead of opening a menu.
const NO_MENU_PATH: &str = "/NO_DBUSMENU";
/// The menu's interface.
const MENU: &str = "com.canonical.dbusmenu";
/// The watcher's bus name and interface.
const WATCHER: &str = "org.kde.StatusNotifierWatcher";
/// The watcher's object.
const WATCHER_PATH: &str = "/StatusNotifierWatcher";
/// The bus's own name and interface.
const BUS: &str = "org.freedesktop.DBus";
/// The bus's object.
const BUS_PATH: &str = "/org/freedesktop/DBus";
/// The interface every object's properties are read through.
const PROPERTIES: &str = "org.freedesktop.DBus.Properties";
/// The interface an object describes itself through.
const INTROSPECTABLE: &str = "org.freedesktop.DBus.Introspectable";
/// How long the bus may take to greet the connection.
const TIMEOUT: Duration = Duration::from_secs(5);

/// How every object's introspection document starts: the document type,
/// the node, and the interface the document is asked for through.
macro_rules! node_start {
	() => {
		r#"<!DOCTYPE node PUBLIC "-//freedesktop//DTD D-BUS Object Introspection 1.0//EN"
"http://www.freedesktop.org/standards/dbus/1.0/introspect.dtd">
<node>
<interface name="org.freedesktop.DBus.Introspectable">
<method name="Introspect"><arg name="xml" type="s" direction="out"/></method>
</interface>
"#
	};
}

/// The interface an object's properties are read through, in its
/// introspection document.
macro_rules! properties_interface {
	() => {
		r#"<interface name="org.freedesktop.DBus.Properties">
<method name="Get">
<arg name="interface" type="s" direction="in"/>
<arg name="name" type="s" direction="in"/>
<arg name="value" type="v" direction="out"/>
</method>
<method name="GetAll">
<arg name="interface" type="s" direction="in"/>
<arg name="properties" type="a{sv}" direction="out"/>
</method>
<method name="Set">
<arg name="interface" type="s" direction="in"/>
<arg name="name" type="s" direction="in"/>
<arg name="value" type="v" direction="in"/>
</method>
</interface>
"#
	};
}

/// What the root object says of itself.
const ROOT_XML: &str = concat!(
	node_start!(),
	r#"<node name="StatusNotifierItem"/>
<node name="MenuBar"/>
</node>
"#,
);

/// What the item says of itself. It never asks for attention, so its
/// `Status` stays `Active` and `NewStatus` is declared but not emitted.
const ITEM_XML: &str = concat!(
	node_start!(),
	r#"<interface name="org.kde.StatusNotifierItem">
<property name="Category" type="s" access="read"/>
<property name="Id" type="s" access="read"/>
<property name="Title" type="s" access="read"/>
<property name="Status" type="s" access="read"/>
<property name="IconName" type="s" access="read"/>
<property name="IconPixmap" type="a(iiay)" access="read"/>
<property name="OverlayIconPixmap" type="a(iiay)" access="read"/>
<property name="AttentionIconPixmap" type="a(iiay)" access="read"/>
<property name="ToolTip" type="(sa(iiay)ss)" access="read"/>
<property name="ItemIsMenu" type="b" access="read"/>
<property name="Menu" type="o" access="read"/>
<method name="Activate">
<arg name="x" type="i" direction="in"/>
<arg name="y" type="i" direction="in"/>
</method>
<method name="SecondaryActivate">
<arg name="x" type="i" direction="in"/>
<arg name="y" type="i" direction="in"/>
</method>
<method name="ContextMenu">
<arg name="x" type="i" direction="in"/>
<arg name="y" type="i" direction="in"/>
</method>
<method name="Scroll">
<arg name="delta" type="i" direction="in"/>
<arg name="orientation" type="s" direction="in"/>
</method>
<signal name="NewTitle"/>
<signal name="NewIcon"/>
<signal name="NewToolTip"/>
<signal name="NewMenu"/>
<signal name="NewStatus"><arg name="status" type="s"/></signal>
</interface>
"#,
	properties_interface!(),
	"</node>\n",
);

/// What the menu says of itself.
const MENU_XML: &str = concat!(
	node_start!(),
	r#"<interface name="com.canonical.dbusmenu">
<property name="Version" type="u" access="read"/>
<property name="TextDirection" type="s" access="read"/>
<property name="Status" type="s" access="read"/>
<method name="GetLayout">
<arg name="parentId" type="i" direction="in"/>
<arg name="recursionDepth" type="i" direction="in"/>
<arg name="propertyNames" type="as" direction="in"/>
<arg name="revision" type="u" direction="out"/>
<arg name="layout" type="(ia{sv}av)" direction="out"/>
</method>
<method name="GetGroupProperties">
<arg name="ids" type="ai" direction="in"/>
<arg name="propertyNames" type="as" direction="in"/>
<arg name="properties" type="a(ia{sv})" direction="out"/>
</method>
<method name="GetProperty">
<arg name="id" type="i" direction="in"/>
<arg name="name" type="s" direction="in"/>
<arg name="value" type="v" direction="out"/>
</method>
<method name="Event">
<arg name="id" type="i" direction="in"/>
<arg name="eventId" type="s" direction="in"/>
<arg name="data" type="v" direction="in"/>
<arg name="timestamp" type="u" direction="in"/>
</method>
<method name="EventGroup">
<arg name="events" type="a(isvu)" direction="in"/>
<arg name="idErrors" type="ai" direction="out"/>
</method>
<method name="AboutToShow">
<arg name="id" type="i" direction="in"/>
<arg name="needUpdate" type="b" direction="out"/>
</method>
<method name="AboutToShowGroup">
<arg name="ids" type="ai" direction="in"/>
<arg name="updatesNeeded" type="ai" direction="out"/>
<arg name="idErrors" type="ai" direction="out"/>
</method>
<signal name="ItemsPropertiesUpdated">
<arg name="updatedProps" type="a(ia{sv})"/>
<arg name="removedProps" type="a(ias)"/>
</signal>
<signal name="LayoutUpdated">
<arg name="revision" type="u"/>
<arg name="parent" type="i"/>
</signal>
</interface>
"#,
	properties_interface!(),
	"</node>\n",
);

/// A shown tray icon; dropping it removes the icon.
pub struct Item {
	/// To the item's thread, which closes its connection (and with it the
	/// icon) once this is dropped.
	changes: flume::Sender<Change>,
}

/// What the window tells the item's thread.
enum Change {
	/// The app set the tray again.
	Tray(Tray),
	/// The desktop's color scheme is dark, or light.
	Dark(bool),
}

impl Item {
	/// Shows `tray` for window `window`, whose clicks arrive through
	/// `waker`; `app` names the app in the menu's labels and `dark` is the
	/// desktop's color scheme. `None` when its thread cannot start.
	pub fn show(
		waker: &Arc<Waker>,
		window: u64,
		app: &str,
		tray: &Tray,
		dark: bool,
	) -> Option<Self> {
		let (changes, inbox) = flume::unbounded();
		let (waker, app, tray) = (Arc::clone(waker), app.to_owned(), tray.clone());
		let spawned = Builder::new("aiden-tray", Qos::User)
			.spawn(move || serve(State::new(waker, window, app, tray, dark), &inbox));
		match spawned {
			Ok(_) => Some(Self { changes }),
			Err(error) => {
				tracing::warn!(%error, "cannot start the tray thread");
				None
			},
		}
	}

	/// Shows `tray` in place of what the item showed. False when the item
	/// is gone (no session bus, or it closed): the tray wants a new one.
	pub fn update(&self, tray: &Tray) -> bool {
		self.changes.send(Change::Tray(tray.clone())).is_ok()
	}

	/// Draws template images for a `dark` or light desktop from now on.
	pub fn set_dark(&self, dark: bool) {
		let _ = self.changes.send(Change::Dark(dark));
	}
}

/// One size of an icon on the wire: width, height, pixels (`(iiay)`).
type Bitmap<'a> = (i32, i32, &'a [u8]);

/// A property's value on its way into a variant, typed so that it is
/// written as it is held (a pixmap is one byte string, not a list of boxed
/// bytes).
enum Prop<'a> {
	/// Text.
	Text(&'a str),
	/// A switch.
	Flag(bool),
	/// A signed number.
	Number(i32),
	/// An unsigned number.
	Count(u32),
	/// A file's bytes.
	Bytes(&'a [u8]),
	/// An object.
	Path(ObjectPath<'static>),
	/// An icon in several sizes.
	Pixmaps(Vec<Bitmap<'a>>),
	/// A tooltip of just its title: no icon name, no pixmaps, the text, no
	/// further description.
	ToolTip(&'a str),
	/// A menu row with the rows under it.
	Rows(Node<'a>),
}

impl Serialize for Prop<'_> {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		match self {
			Self::Text(text) => as_variant::Serialize(text).serialize(serializer),
			Self::Flag(flag) => as_variant::Serialize(flag).serialize(serializer),
			Self::Number(number) => as_variant::Serialize(number).serialize(serializer),
			Self::Count(count) => as_variant::Serialize(count).serialize(serializer),
			Self::Bytes(bytes) => as_variant::Serialize(bytes).serialize(serializer),
			Self::Path(path) => as_variant::Serialize(path).serialize(serializer),
			Self::Pixmaps(pixmaps) => as_variant::Serialize(pixmaps).serialize(serializer),
			Self::ToolTip(text) => {
				let tip: (&str, Vec<Bitmap<'_>>, &str, &str) = ("", Vec::new(), *text, "");
				as_variant::Serialize(&tip).serialize(serializer)
			},
			Self::Rows(node) => as_variant::Serialize(node).serialize(serializer),
		}
	}
}

impl Type for Prop<'_> {
	const SIGNATURE: &'static Signature = &Signature::Variant;
}

impl<'a> From<&'a Value> for Prop<'a> {
	fn from(value: &'a Value) -> Self {
		match value {
			Value::Text(text) => Self::Text(text),
			Value::Flag(flag) => Self::Flag(*flag),
			Value::Number(number) => Self::Number(*number),
			Value::Bytes(bytes) => Self::Bytes(bytes),
		}
	}
}

/// A menu row as `GetLayout` answers it, `(ia{sv}av)`: its id, the
/// properties asked for, and the rows under it down to a depth.
struct Node<'a> {
	/// The row.
	row:   &'a Row,
	/// How many levels of rows under it go along; negative for all.
	depth: i32,
	/// The properties asked for; none asks for all.
	names: &'a [&'a str],
}

impl Serialize for Node<'_> {
	fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
		let children: Vec<Prop<'_>> = if self.depth == 0 {
			Vec::new()
		} else {
			let depth = if self.depth > 0 {
				self.depth - 1
			} else {
				self.depth
			};
			self
				.row
				.children
				.iter()
				.map(|row| Prop::Rows(Self { row, depth, names: self.names }))
				.collect()
		};
		(self.row.id, props(self.row, self.names), children).serialize(serializer)
	}
}

impl Type for Node<'_> {
	const SIGNATURE: &'static Signature =
		<(i32, HashMap<&'static str, Prop<'static>>, Vec<Prop<'static>>) as Type>::SIGNATURE;
}

/// The properties of `row` named in `names` (all of them for no names), as
/// `a{sv}`.
fn props<'a>(row: &'a Row, names: &[&str]) -> HashMap<&'static str, Prop<'a>> {
	row.props
		.iter()
		.filter(|(name, _)| names.is_empty() || names.contains(name))
		.map(|(name, value)| (*name, Prop::from(value)))
		.collect()
}

/// What woke the item's thread.
enum Wake {
	/// The window: a change, or an error once the [`Item`] is dropped.
	Change(Result<Change, flume::RecvError>),
	/// The bus: a message, or `None` once the connection closed.
	Bus(Option<zbus::Result<Message>>),
}

/// Waits on the calling thread for `future`, a send or a wait on the bus.
/// The connection's own work (reading its socket) runs on the I/O runtime
/// it was built on.
fn wait<F: Future>(future: F) -> F::Output {
	pollster::block_on(future)
}

/// Waits for the window's next change or the bus's next message, whichever
/// comes first.
fn next(stream: &mut MessageStream, inbox: &flume::Receiver<Change>) -> Wake {
	let mut change = inbox.recv_async();
	wait(poll_fn(|cx| {
		if let Poll::Ready(change) = Pin::new(&mut change).poll(cx) {
			return Poll::Ready(Wake::Change(change));
		}
		Pin::new(&mut *stream).poll_next(cx).map(Wake::Bus)
	}))
}

/// Whether the caller of `header`'s method waits for an answer.
fn wants_reply(header: &Header<'_>) -> bool {
	!header.primary().flags().contains(Flags::NO_REPLY_EXPECTED)
}

/// Answers the call `header` with `body`.
fn reply<B>(conn: &Connection, header: &Header<'_>, body: &B)
where
	B: Serialize + DynamicType,
{
	if wants_reply(header)
		&& let Err(error) = wait(conn.reply(header, body))
	{
		tracing::debug!(%error, "cannot answer the tray's host");
	}
}

/// Answers the call `header` with `error`.
fn refuse(conn: &Connection, header: &Header<'_>, error: fdo::Error) {
	if wants_reply(header)
		&& let Err(error) = wait(conn.reply_dbus_error(header, error))
	{
		tracing::debug!(%error, "cannot answer the tray's host");
	}
}

/// Emits `signal` of `interface` from the object `path`.
fn emit<B>(conn: &Connection, path: &str, interface: &str, signal: &str, body: &B)
where
	B: Serialize + DynamicType,
{
	if let Err(error) = wait(conn.emit_signal(None::<&str>, path, interface, signal, body)) {
		tracing::debug!(%error, signal, "cannot tell the tray's host of a change");
	}
}

/// Calls `method` of `interface` on `destination`'s object `path` without
/// waiting for the answer, which arrives among the connection's other
/// messages: a watcher that asks the item something before it answers
/// would otherwise wait on a thread that waits on it. The call's serial,
/// which the answer names.
fn call<B>(
	conn: &Connection,
	destination: &str,
	path: &str,
	interface: &str,
	method: &str,
	body: &B,
) -> zbus::Result<NonZeroU32>
where
	B: Serialize + DynamicType,
{
	let message = Message::method_call(path, method)
		.destination(destination)
		.interface(interface)
		.build(body)?;
	wait(conn.send(&message))?;
	Ok(message.primary_header().serial_num())
}

/// Asks the bus to tell the connection when the watcher's name changes
/// hands.
fn follow_watcher(conn: &Connection) {
	let rule = format!(
		"type='signal',sender='{BUS}',path='{BUS_PATH}',interface='{BUS}',member='NameOwnerChanged',\
		 arg0='{WATCHER}'"
	);
	if let Err(error) = call(conn, BUS, BUS_PATH, BUS, "AddMatch", &rule) {
		tracing::debug!(%error, "cannot follow the status notifier watcher");
	}
}

/// Whether `message` is the bus saying that the watcher's name has a (new)
/// owner.
fn watcher_appeared(message: &Message, header: &Header<'_>) -> bool {
	let from_bus = header.sender().is_some_and(|sender| sender.as_str() == BUS)
		&& header
			.interface()
			.is_some_and(|interface| interface.as_str() == BUS)
		&& header
			.member()
			.is_some_and(|member| member.as_str() == "NameOwnerChanged");
	if !from_bus {
		return false;
	}
	let body = message.body();
	matches!(
		body.deserialize::<(&str, &str, &str)>(),
		Ok((WATCHER, _, owner)) if !owner.is_empty()
	)
}

/// A row icon as a PNG file, a template image in `ink`.
fn png(image: &Image, ink: Rgb8) -> Option<Vec<u8>> {
	let pixels = model::tinted(image, ink)?;
	let mut png = Vec::new();
	match aiden_image::encode_png(image.width, image.height, &pixels, &mut png) {
		Ok(()) => Some(png),
		Err(error) => {
			tracing::debug!(%error, "cannot encode a tray menu icon");
			None
		},
	}
}

/// `menu` laid out with `ids`, its icons drawn for a `dark` or light
/// desktop.
fn lay_out(menu: Option<&Menu>, app: &str, ids: &mut Ids, dark: bool) -> Layout {
	let ink = model::ink(dark);
	Layout::new(menu, app, ids, &|image: &Image| png(image, ink))
}

/// `icon` as the pixmaps the item sends, drawn for a `dark` or light
/// desktop; none without an icon.
fn render(icon: Option<&Image>, dark: bool) -> Vec<Pixmap> {
	icon.map_or_default(|image| model::pixmaps(image, model::ink(dark)))
}

/// Why the menu has no row `id`.
fn no_row(id: i32) -> fdo::Error {
	fdo::Error::InvalidArgs(format!("the menu has no row {id}"))
}

/// Why the object `path` does not answer `member`.
fn no_method(path: &str, member: &str) -> fdo::Error {
	fdo::Error::UnknownMethod(format!("{path} has no method {member}"))
}

/// Why a call's arguments could not be read.
fn invalid(error: zbus::Error) -> fdo::Error {
	fdo::Error::InvalidArgs(error.to_string())
}

/// What the item's thread holds: the tray and what it answers hosts from.
struct State {
	/// The event loop's waker.
	waker:       Arc<Waker>,
	/// The window the tray belongs to.
	window:      u64,
	/// The app's name, for the menu's labels.
	app:         String,
	/// The tray as the app set it last.
	tray:        Tray,
	/// The desktop's color scheme is dark.
	dark:        bool,
	/// The icon in the sizes hosts pick from; empty without one.
	pixmaps:     Vec<Pixmap>,
	/// The ids of the menu's rows.
	ids:         Ids,
	/// The menu as hosts read it.
	layout:      Layout,
	/// Counts the menu's changes, so a host can tell a layout it holds is
	/// old.
	revision:    u32,
	/// The [`revision`](Self::revision) a host last fetched whole.
	fetched:     u32,
	/// The serial of the registration the watcher has yet to answer.
	registering: Option<NonZeroU32>,
}

impl State {
	/// The state of a tray just set.
	fn new(waker: Arc<Waker>, window: u64, app: String, tray: Tray, dark: bool) -> Self {
		let mut ids = Ids::default();
		Self {
			pixmaps: render(tray.icon.as_ref(), dark),
			layout: lay_out(tray.menu.as_ref(), &app, &mut ids, dark),
			waker,
			window,
			app,
			tray,
			dark,
			ids,
			revision: 1,
			fetched: 0,
			registering: None,
		}
	}

	/// Tells the watcher of the item, by the connection's unique name (the
	/// item is at [`ITEM_PATH`], where hosts look).
	fn register(&mut self, conn: &Connection) {
		let Some(name) = conn.unique_name() else {
			return;
		};
		let method = "RegisterStatusNotifierItem";
		match call(conn, WATCHER, WATCHER_PATH, WATCHER, method, &name.as_str()) {
			Ok(serial) => self.registering = Some(serial),
			Err(error) => tracing::debug!(%error, "cannot register the tray item"),
		}
	}

	/// Whether `header` is the watcher's answer to the registration; it is
	/// awaited no longer then.
	fn registered(&mut self, header: &Header<'_>) -> bool {
		let answered = self.registering.is_some() && header.reply_serial() == self.registering;
		if answered {
			self.registering = None;
		}
		answered
	}

	/// Takes in what the window changed and tells hosts what is new.
	fn apply(&mut self, conn: &Connection, change: Change) {
		match change {
			Change::Tray(tray) => {
				let old = mem::replace(&mut self.tray, tray);
				if old.icon != self.tray.icon {
					self.pixmaps = render(self.tray.icon.as_ref(), self.dark);
					emit(conn, ITEM_PATH, ITEM, "NewIcon", &());
				}
				if old.title != self.tray.title {
					emit(conn, ITEM_PATH, ITEM, "NewTitle", &());
				}
				if old.tooltip != self.tray.tooltip {
					emit(conn, ITEM_PATH, ITEM, "NewToolTip", &());
				}
				if old.menu != self.tray.menu {
					self.lay_out(conn);
					if old.menu.is_some() != self.tray.menu.is_some() {
						emit(conn, ITEM_PATH, ITEM, "NewMenu", &());
					}
				}
			},
			Change::Dark(dark) => {
				if dark == self.dark {
					return;
				}
				self.dark = dark;
				if self.tray.icon.as_ref().is_some_and(|icon| icon.template) {
					self.pixmaps = render(self.tray.icon.as_ref(), dark);
					emit(conn, ITEM_PATH, ITEM, "NewIcon", &());
				}
				self.lay_out(conn);
			},
		}
	}

	/// Lays the menu out again and tells hosts what changed: the rows'
	/// properties when the rows are the same, else that the layout is new.
	fn lay_out(&mut self, conn: &Connection) {
		let layout = lay_out(self.tray.menu.as_ref(), &self.app, &mut self.ids, self.dark);
		match layout.updates(&self.layout) {
			Some(updates) if updates.is_empty() => {},
			Some(updates) => {
				self.revision = self.revision.wrapping_add(1);
				let set: Vec<(i32, HashMap<&str, Prop<'_>>)> = updates
					.iter()
					.filter(|update| !update.set.is_empty())
					.map(|update| {
						let set = update
							.set
							.iter()
							.map(|(name, value)| (*name, Prop::from(value)))
							.collect();
						(update.id, set)
					})
					.collect();
				let removed: Vec<(i32, &[&str])> = updates
					.iter()
					.filter(|update| !update.removed.is_empty())
					.map(|update| (update.id, &update.removed[..]))
					.collect();
				emit(conn, MENU_PATH, MENU, "ItemsPropertiesUpdated", &(set, removed));
			},
			None => {
				self.revision = self.revision.wrapping_add(1);
				emit(conn, MENU_PATH, MENU, "LayoutUpdated", &(self.revision, 0_i32));
			},
		}
		self.layout = layout;
	}

	/// Delivers a click on the icon.
	fn click(&self) {
		self
			.waker
			.send(shared::Message::Event(self.window, Event::TrayClick));
	}

	/// Takes the host's `event` on row `id`: a click on a row the user
	/// could choose runs it in the window. False when there is no such row.
	fn event(&self, id: i32, event: &str) -> bool {
		if self.layout.row(id).is_none() {
			return false;
		}
		if event == "clicked"
			&& let Some(command) = self.layout.chosen(id)
		{
			self
				.waker
				.send(shared::Message::Menu(self.window, command.clone()));
		}
		true
	}

	/// The item's properties.
	fn item_properties(&self) -> Vec<(&'static str, Prop<'_>)> {
		let app = app_identity();
		let tray = &self.tray;
		let icon_name = if self.pixmaps.is_empty() {
			app.id.as_str()
		} else {
			""
		};
		let pixmaps = self
			.pixmaps
			.iter()
			.map(|pixmap| (pixmap.side, pixmap.side, &pixmap.argb[..]))
			.collect();
		let menu = if tray.menu.is_some() {
			MENU_PATH
		} else {
			NO_MENU_PATH
		};
		vec![
			("Category", Prop::Text("ApplicationStatus")),
			("Id", Prop::Text(&app.id)),
			("Title", Prop::Text(tray.title.as_deref().unwrap_or(&app.name))),
			("Status", Prop::Text("Active")),
			("IconName", Prop::Text(icon_name)),
			("IconPixmap", Prop::Pixmaps(pixmaps)),
			// Plasma decodes both of these whether or not an item has them.
			("OverlayIconPixmap", Prop::Pixmaps(Vec::new())),
			("AttentionIconPixmap", Prop::Pixmaps(Vec::new())),
			("ToolTip", Prop::ToolTip(tray.tooltip.as_deref().unwrap_or_default())),
			("ItemIsMenu", Prop::Flag(false)),
			("Menu", Prop::Path(ObjectPath::from_static_str_unchecked(menu))),
		]
	}

	/// The properties of `interface` on the object `path` (an empty name
	/// means the object's own interface).
	fn properties(
		&self,
		path: &str,
		interface: &str,
	) -> Result<Vec<(&'static str, Prop<'_>)>, fdo::Error> {
		match (path, interface) {
			(ITEM_PATH, ITEM | "") => Ok(self.item_properties()),
			(MENU_PATH, MENU | "") => Ok(vec![
				("Version", Prop::Count(3)),
				("TextDirection", Prop::Text("ltr")),
				("Status", Prop::Text("normal")),
			]),
			_ => Err(fdo::Error::UnknownInterface(format!("{path} has no interface {interface}"))),
		}
	}

	/// Takes a message from the bus: a host's call, the watcher's answer or
	/// the bus's word that a watcher arrived.
	fn handle(&mut self, conn: &Connection, message: &Message) {
		let header = message.header();
		match header.message_type() {
			MessageType::MethodCall => {
				if let Err(error) = self.answer(conn, message, &header) {
					refuse(conn, &header, error);
				}
			},
			MessageType::Signal => {
				if watcher_appeared(message, &header) {
					self.register(conn);
				}
			},
			MessageType::MethodReturn => {
				if self.registered(&header) {
					tracing::debug!("tray item registered with the status notifier watcher");
				}
			},
			MessageType::Error => {
				let error = header.error_name().map_or("", |name| name.as_str());
				if self.registered(&header) {
					tracing::debug!(error, "no tray icon yet: no status notifier watcher took it");
				} else {
					tracing::debug!(error, "a call of the tray item failed");
				}
			},
		}
	}

	/// Answers a host's call; an error is answered by the caller.
	fn answer(
		&mut self,
		conn: &Connection,
		message: &Message,
		header: &Header<'_>,
	) -> Result<(), fdo::Error> {
		let path = header.path().map_or("", |path| path.as_str());
		let member = header.member().map_or("", |member| member.as_str());
		let interface = header.interface().map(|interface| interface.as_str());
		// A call may leave its interface out: its member alone then names
		// the method.
		let on = |name: &str| interface.is_none_or(|interface| interface == name);
		match (path, member) {
			(ROOT_PATH, "Introspect") if on(INTROSPECTABLE) => reply(conn, header, &ROOT_XML),
			(ITEM_PATH, "Introspect") if on(INTROSPECTABLE) => reply(conn, header, &ITEM_XML),
			(MENU_PATH, "Introspect") if on(INTROSPECTABLE) => reply(conn, header, &MENU_XML),
			(ITEM_PATH | MENU_PATH, "Get" | "GetAll" | "Set") if on(PROPERTIES) => {
				return self.answer_properties(conn, message, header, path, member);
			},
			(ITEM_PATH, "Activate") if on(ITEM) => {
				self.click();
				reply(conn, header, &());
			},
			// Hosts open the menu themselves; the right button comes here
			// only when the item names none.
			(ITEM_PATH, "ContextMenu") if on(ITEM) => {
				if self.tray.menu.is_none() {
					self.click();
				}
				reply(conn, header, &());
			},
			(ITEM_PATH, "SecondaryActivate" | "Scroll") if on(ITEM) => reply(conn, header, &()),
			(MENU_PATH, _) if on(MENU) => return self.answer_menu(conn, message, header, member),
			(ROOT_PATH | ITEM_PATH | MENU_PATH, _) => return Err(no_method(path, member)),
			_ => return Err(fdo::Error::UnknownObject(format!("no object at {path}"))),
		}
		Ok(())
	}

	/// Answers the call `member` for the properties of the object `path`.
	fn answer_properties(
		&self,
		conn: &Connection,
		message: &Message,
		header: &Header<'_>,
		path: &str,
		member: &str,
	) -> Result<(), fdo::Error> {
		let body = message.body();
		match member {
			"Get" => {
				let (interface, name): (&str, &str) = body.deserialize().map_err(invalid)?;
				let value = self
					.properties(path, interface)?
					.into_iter()
					.find_map(|(prop, value)| (prop == name).then_some(value))
					.ok_or_else(|| {
						fdo::Error::UnknownProperty(format!("{interface} has no property {name}"))
					})?;
				reply(conn, header, &value);
			},
			"GetAll" => {
				let interface: &str = body.deserialize().map_err(invalid)?;
				let all: HashMap<&str, Prop<'_>> =
					self.properties(path, interface)?.into_iter().collect();
				reply(conn, header, &all);
			},
			_ => {
				return Err(fdo::Error::PropertyReadOnly(String::from(
					"the tray's properties are the app's to set",
				)));
			},
		}
		Ok(())
	}

	/// Answers the call `member` of the menu.
	fn answer_menu(
		&mut self,
		conn: &Connection,
		message: &Message,
		header: &Header<'_>,
		member: &str,
	) -> Result<(), fdo::Error> {
		let body = message.body();
		match member {
			"GetLayout" => {
				let (parent, depth, names): (i32, i32, Vec<&str>) =
					body.deserialize().map_err(invalid)?;
				let row = self.layout.row(parent).ok_or_else(|| no_row(parent))?;
				if parent == 0 {
					self.fetched = self.revision;
				}
				reply(conn, header, &(self.revision, Node { row, depth, names: &names }));
			},
			"GetGroupProperties" => {
				let (ids, names): (Vec<i32>, Vec<&str>) = body.deserialize().map_err(invalid)?;
				let rows = if ids.is_empty() {
					self.layout.rows()
				} else {
					ids.iter().filter_map(|&id| self.layout.row(id)).collect()
				};
				let found: Vec<(i32, HashMap<&str, Prop<'_>>)> = rows
					.into_iter()
					.map(|row| (row.id, props(row, &names)))
					.collect();
				reply(conn, header, &found);
			},
			"GetProperty" => {
				let (id, name): (i32, &str) = body.deserialize().map_err(invalid)?;
				let row = self.layout.row(id).ok_or_else(|| no_row(id))?;
				let value = row.prop(name).ok_or_else(|| {
					fdo::Error::InvalidArgs(format!("row {id} has no property {name}"))
				})?;
				reply(conn, header, &Prop::from(value));
			},
			"Event" => {
				let (id, event, _data, _time): (i32, &str, Variant<'_>, u32) =
					body.deserialize().map_err(invalid)?;
				if !self.event(id, event) {
					return Err(no_row(id));
				}
				reply(conn, header, &());
			},
			"EventGroup" => {
				let events: Vec<(i32, &str, Variant<'_>, u32)> = body.deserialize().map_err(invalid)?;
				let missing: Vec<i32> = events
					.iter()
					.filter(|(id, event, ..)| !self.event(*id, event))
					.map(|&(id, ..)| id)
					.collect();
				reply(conn, header, &missing);
			},
			"AboutToShow" => {
				let id: i32 = body.deserialize().map_err(invalid)?;
				if self.layout.row(id).is_none() {
					return Err(no_row(id));
				}
				reply(conn, header, &(self.fetched != self.revision));
			},
			"AboutToShowGroup" => {
				let ids: Vec<i32> = body.deserialize().map_err(invalid)?;
				let (mut stale, missing): (Vec<i32>, Vec<i32>) = ids
					.into_iter()
					.partition(|&id| self.layout.row(id).is_some());
				if self.fetched == self.revision {
					stale.clear();
				}
				reply(conn, header, &(stale, missing));
			},
			_ => return Err(no_method(MENU_PATH, member)),
		}
		Ok(())
	}
}

/// The item's thread: connects to the session bus, registers the item and
/// serves it until the [`Item`] is dropped or the bus goes away.
fn serve(mut state: State, inbox: &flume::Receiver<Change>) {
	let conn = {
		// The connection's tasks and timers run on the shared I/O runtime.
		let _runtime = aiden_os::io(Qos::User).enter();
		wait(BusBuilder::session().method_timeout(TIMEOUT).build())
	};
	let conn = match conn {
		Ok(conn) => conn,
		Err(error) => {
			tracing::debug!(%error, "no tray icon: cannot reach the session D-Bus");
			return;
		},
	};
	// Taken before the item is announced, so no host's call is missed.
	let mut stream = MessageStream::from(&conn);
	follow_watcher(&conn);
	state.register(&conn);
	loop {
		match next(&mut stream, inbox) {
			Wake::Change(Ok(change)) => state.apply(&conn, change),
			Wake::Change(Err(_)) => break,
			Wake::Bus(Some(Ok(message))) => state.handle(&conn, &message),
			Wake::Bus(Some(Err(error))) => {
				tracing::debug!(%error, "the tray item's connection failed");
			},
			Wake::Bus(None) => {
				tracing::debug!("the session D-Bus closed: the tray icon is gone");
				return;
			},
		}
	}
	drop(stream);
	if let Err(error) = wait(conn.close()) {
		tracing::debug!(%error, "cannot close the tray item's connection");
	}
}
