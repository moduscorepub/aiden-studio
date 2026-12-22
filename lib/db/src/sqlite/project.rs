//! The project state DB4S keeps in `.sqbpro` files.
//!
//! Its `MainWindow::saveProject`/`loadProject`: the database and how it was
//! opened, attached databases, open tabs, every browsed table's settings
//! (`BrowseDataTableSettings`: sort, filters, widths, formats, plot) and
//! the SQL editor tabs.
//!
//! Aiden keeps one [`Project`] per SQLite block in its session (serde JSON);
//! [`read`] and [`write`] translate it from and to DB4S's XML so `.sqbpro`
//! files move both ways between the two applications.
//!
//! DB4S stores sort and filter columns by their position in the table, so
//! reading and writing need the tables' column names: the `columns`
//! callback answers them from the open database's schema
//! ([`schema_columns`]). Reading happens in two steps: [`head`] tells which
//! database to open (and how), then [`read`] the whole project once its
//! schema is loaded.

use std::{
	collections::BTreeMap,
	path::{Path, PathBuf},
};

use serde::{Deserialize, Serialize};
use aiden_xml::{Document, Node as XmlNode, RootTag, Writer};

use crate::sqlite::{
	Error, ObjectId, Result,
	format::{Align, CondFormat},
	query::{Direction, OrderBy},
};

/// The extension of project files.
pub const EXTENSION: &str = ".sqbpro";

/// The main tabs DB4S opens by default, by their object names.
pub const DEFAULT_TABS: [&str; 4] = ["structure", "browser", "pragmas", "query"];

/// Everything a project stores. Cheap to clone; serde-friendly (every
/// field defaults, so older sessions keep loading).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Project {
	/// The database file; `None` for an in-memory database.
	pub db:                 Option<PathBuf>,
	/// Whether the database is opened read-only.
	pub read_only:          bool,
	/// The pragmas DB4S restores when opening the project.
	pub pragmas:            Pragmas,
	/// Attached databases, in attach order.
	pub attached:           Vec<Attached>,
	/// The open main tabs by DB4S object name (`structure`, `browser`,
	/// `pragmas`, `query`), in order.
	pub main_tabs:          Vec<String>,
	/// The current main tab, an index into [`Self::main_tabs`].
	pub current_main_tab:   usize,
	/// The Database Structure tree's column widths and expanded rows.
	pub structure:          StructureState,
	/// The Browse Data tabs, in order.
	pub browse_tabs:        Vec<BrowseTab>,
	/// The current browse tab, an index into [`Self::browse_tabs`] (Aiden;
	/// DB4S keeps it inside [`Self::dock_state`]).
	pub current_browse_tab: usize,
	/// DB4S's opaque browse dock layout (hex of `QMainWindow::saveState`),
	/// kept so it survives a round trip.
	pub dock_state:         String,
	/// The text encoding of tables without their own (empty: UTF-8).
	pub default_encoding:   String,
	/// Per-table browse settings.
	pub tables:             Vec<TableSettings>,
	/// The Execute SQL tabs, in order.
	pub sql_tabs:           Vec<SqlTab>,
	/// The current SQL tab, an index into [`Self::sql_tabs`].
	pub current_sql_tab:    usize,
}

impl Default for Project {
	fn default() -> Self {
		Self {
			db:                 None,
			read_only:          false,
			pragmas:            Pragmas::default(),
			attached:           Vec::new(),
			main_tabs:          DEFAULT_TABS.iter().map(|t| (*t).to_owned()).collect(),
			current_main_tab:   0,
			structure:          StructureState::default(),
			browse_tabs:        Vec::new(),
			current_browse_tab: 0,
			dock_state:         String::new(),
			default_encoding:   String::new(),
			tables:             Vec::new(),
			sql_tabs:           Vec::new(),
			current_sql_tab:    0,
		}
	}
}

impl Project {
	/// The browse settings of `table`, if it has any.
	pub fn settings(&self, table: &ObjectId) -> Option<&BrowseSettings> {
		self
			.tables
			.iter()
			.find(|t| t.table == *table)
			.map(|t| &t.settings)
	}

	/// The browse settings of `table`, created with defaults on first use
	/// (DB4S `TableBrowser::settings`).
	pub fn settings_mut(&mut self, table: &ObjectId) -> &mut BrowseSettings {
		let index = self
			.tables
			.iter()
			.position(|t| t.table == *table)
			.unwrap_or_else(|| {
				self.tables.push(TableSettings {
					table:    table.clone(),
					settings: BrowseSettings::default(),
				});
				self.tables.len() - 1
			});
		&mut self.tables[index].settings
	}

	/// Refreshes what DB4S reads live from the connection when saving a
	/// project: read-only state, the five pragmas and attached databases.
	#[cfg(native)]
	pub fn sync_from(&mut self, conn: &crate::sqlite::conn::Conn) -> Result<()> {
		self.read_only = conn.read_only();
		self.pragmas = Pragmas::read(conn)?;
		self.attached = conn
			.databases()?
			.into_iter()
			.filter(|(schema, _)| schema != "main" && schema != "temp")
			.map(|(schema, path)| Attached { schema, path: PathBuf::from(path) })
			.collect();
		Ok(())
	}
}

/// The pragmas a project restores, as text (`None`: not stored).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Pragmas {
	/// `foreign_keys`.
	pub foreign_keys:        Option<String>,
	/// `case_sensitive_like`.
	pub case_sensitive_like: Option<String>,
	/// `temp_store`.
	pub temp_store:          Option<String>,
	/// `wal_autocheckpoint`.
	pub wal_autocheckpoint:  Option<String>,
	/// `synchronous`.
	pub synchronous:         Option<String>,
}

impl Pragmas {
	/// Names and values in the order DB4S writes and applies them.
	pub fn entries(&self) -> [(&'static str, Option<&str>); 5] {
		[
			("foreign_keys", self.foreign_keys.as_deref()),
			("case_sensitive_like", self.case_sensitive_like.as_deref()),
			("temp_store", self.temp_store.as_deref()),
			("wal_autocheckpoint", self.wal_autocheckpoint.as_deref()),
			("synchronous", self.synchronous.as_deref()),
		]
	}

	/// The stored pragmas as (name, value), in the order DB4S applies them
	/// after opening a project.
	pub fn pairs(&self) -> Vec<(&'static str, String)> {
		self
			.entries()
			.into_iter()
			.filter_map(|(name, value)| value.map(|v| (name, v.to_owned())))
			.collect()
	}

	fn slot(&mut self, name: &str) -> Option<&mut Option<String>> {
		match name {
			"foreign_keys" => Some(&mut self.foreign_keys),
			"case_sensitive_like" => Some(&mut self.case_sensitive_like),
			"temp_store" => Some(&mut self.temp_store),
			"wal_autocheckpoint" => Some(&mut self.wal_autocheckpoint),
			"synchronous" => Some(&mut self.synchronous),
			_ => None,
		}
	}

	/// The live values of `main` (what Save Project stores).
	#[cfg(native)]
	pub fn read(conn: &crate::sqlite::conn::Conn) -> Result<Self> {
		let mut pragmas = Self::default();
		for (name, _) in Self::default().entries() {
			let value = conn.pragma("main", name)?;
			if let Some(slot) = pragmas.slot(name) {
				*slot = Some(value.text().into_owned());
			}
		}
		Ok(pragmas)
	}

	/// Sets every stored pragma on `main` (what opening a project does).
	#[cfg(native)]
	pub fn apply(&self, conn: &mut crate::sqlite::conn::Conn) -> Result<()> {
		for (name, value) in self.entries() {
			if let Some(value) = value {
				conn.set_pragma("main", name, value)?;
			}
		}
		Ok(())
	}
}

/// An attached database.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Attached {
	/// Its alias.
	pub schema: String,
	/// Its file (absolute, as `PRAGMA database_list` reports it).
	pub path:   PathBuf,
}

/// The Database Structure tree's layout.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct StructureState {
	/// Column widths in pixels by column.
	pub column_widths: Vec<ColumnWidth>,
	/// Expanded rows.
	pub expanded:      Vec<ExpandedItem>,
}

/// One tree column's width.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ColumnWidth {
	/// The column.
	pub column: i32,
	/// Its width in pixels.
	pub width:  i32,
}

/// One expanded tree row: `row` under top-level row `parent` (`-1` for a
/// top-level row).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct ExpandedItem {
	/// The row within its parent.
	pub row:    i32,
	/// The parent's top-level row, or `-1`.
	pub parent: i32,
}

/// A Browse Data tab.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowseTab {
	/// Its title.
	pub title:        String,
	/// Whether the user renamed it (else it follows the table's name).
	pub custom_title: bool,
	/// DB4S's dock number (`dockBrowse<N>`), kept for its dock layout.
	pub dock_id:      u32,
	/// The browsed table or view.
	pub table:        ObjectId,
}

/// One table's browse settings, keyed by the table.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct TableSettings {
	/// The table or view.
	pub table:    ObjectId,
	/// Its settings.
	pub settings: BrowseSettings,
}

/// How a table is browsed (DB4S `BrowseDataTableSettings`).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct BrowseSettings {
	/// Sort terms, most significant first.
	pub sort:            Vec<OrderBy>,
	/// Column widths in pixels by model column (0 is the rowid column).
	pub column_widths:   BTreeMap<i32, i32>,
	/// Per-column filter text by column name.
	pub filters:         BTreeMap<String, String>,
	/// Conditional formats by model column, first match wins.
	pub cond_formats:    BTreeMap<usize, Vec<CondFormat>>,
	/// Row formats keyed like [`Self::cond_formats`] (DB4S row-id formats).
	pub row_id_formats:  BTreeMap<usize, Vec<CondFormat>>,
	/// Display-format expressions by 1-based field index.
	pub display_formats: BTreeMap<usize, String>,
	/// Whether the rowid column shows.
	pub show_rowid:      bool,
	/// The table's text encoding (empty: the default encoding).
	pub encoding:        String,
	/// The plot of this table.
	pub plot:            PlotSettings,
	/// A view's pseudo primary key (comma-separated columns; `_rowid_`
	/// when not chosen).
	pub unlock_view_pk:  String,
	/// Hidden state by model column.
	pub hidden_columns:  BTreeMap<i32, bool>,
	/// Global filter terms.
	pub global_filters:  Vec<String>,
	/// How many leading columns are frozen.
	pub frozen_columns:  usize,
}

impl Default for BrowseSettings {
	fn default() -> Self {
		Self {
			sort:            Vec::new(),
			column_widths:   BTreeMap::new(),
			filters:         BTreeMap::new(),
			cond_formats:    BTreeMap::new(),
			row_id_formats:  BTreeMap::new(),
			display_formats: BTreeMap::new(),
			show_rowid:      false,
			encoding:        String::new(),
			plot:            PlotSettings::default(),
			unlock_view_pk:  String::from("_rowid_"),
			hidden_columns:  BTreeMap::new(),
			global_filters:  Vec::new(),
			frozen_columns:  0,
		}
	}
}

/// A table's plot (DB4S `plotXAxis`/`plotYAxes` plus the plot's
/// context-menu toggles, which DB4S keeps only for the session).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlotSettings {
	/// The X column (empty: none; DB4S's `Row #` is stored as is).
	pub x_axis:       String,
	/// Series on the left Y axis by column name.
	pub y1:           BTreeMap<String, PlotSeries>,
	/// Series on the right Y axis by column name.
	pub y2:           BTreeMap<String, PlotSeries>,
	/// Show the legend.
	pub legend:       bool,
	/// Stack bars instead of grouping them.
	pub stacked_bars: bool,
	/// Fixed rather than general number format on the axes.
	pub fixed_format: bool,
	/// Logarithmic X axis.
	pub log_x:        bool,
	/// Logarithmic Y axes.
	pub log_y:        bool,
}

/// One plotted column (DB4S `PlotDock::PlotSettings`).
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct PlotSeries {
	/// How points connect.
	pub line_style:  LineStyle,
	/// The marker at each point.
	pub point_shape: PointShape,
	/// The color, `#rrggbb`.
	pub color:       String,
	/// Whether it is plotted (its Y box checked).
	pub active:      bool,
}

/// How a series' points connect (DB4S line type combo, `QCustomPlot`
/// `QCPGraph::LineStyle` order).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum LineStyle {
	/// Points only.
	None,
	/// Straight lines.
	#[default]
	Line,
	/// Steps with the value on the left.
	StepLeft,
	/// Steps with the value on the right.
	StepRight,
	/// Steps centered on the point.
	StepCenter,
	/// Vertical lines from zero.
	Impulse,
}

impl LineStyle {
	/// Every style in DB4S's combo order.
	pub const ALL: [Self; 6] =
		[Self::None, Self::Line, Self::StepLeft, Self::StepRight, Self::StepCenter, Self::Impulse];

	/// DB4S's number for it.
	pub const fn index(self) -> i32 {
		match self {
			Self::None => 0,
			Self::Line => 1,
			Self::StepLeft => 2,
			Self::StepRight => 3,
			Self::StepCenter => 4,
			Self::Impulse => 5,
		}
	}

	/// The style DB4S numbered `index` (unknown: [`Self::None`]).
	pub fn from_index(index: i32) -> Self {
		usize::try_from(index)
			.ok()
			.and_then(|i| Self::ALL.get(i).copied())
			.unwrap_or(Self::None)
	}
}

/// A series' point marker (`QCustomPlot` `QCPScatterStyle::ScatterShape`
/// numbering, which DB4S stores; `Dot` exists there but DB4S never offers
/// it).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PointShape {
	/// No marker.
	#[default]
	None,
	/// A single pixel.
	Dot,
	/// `×`.
	Cross,
	/// `+`.
	Plus,
	/// An outlined circle.
	Circle,
	/// A filled circle.
	Disc,
	/// An outlined square.
	Square,
	/// An outlined diamond.
	Diamond,
	/// A star.
	Star,
	/// A triangle.
	Triangle,
	/// A triangle pointing down.
	TriangleInverted,
	/// A square with a cross.
	CrossSquare,
	/// A square with a plus.
	PlusSquare,
	/// A circle with a cross.
	CrossCircle,
	/// A circle with a plus.
	PlusCircle,
	/// A peace sign.
	Peace,
}

impl PointShape {
	/// The shapes DB4S's combo offers, in its order.
	pub const CHOICES: [Self; 15] = [
		Self::None,
		Self::Cross,
		Self::Plus,
		Self::Circle,
		Self::Disc,
		Self::Square,
		Self::Diamond,
		Self::Star,
		Self::Triangle,
		Self::TriangleInverted,
		Self::CrossSquare,
		Self::PlusSquare,
		Self::CrossCircle,
		Self::PlusCircle,
		Self::Peace,
	];

	/// The number DB4S stores.
	pub fn index(self) -> i32 {
		match self {
			Self::None => 0,
			Self::Dot => 1,
			other => {
				let at = Self::CHOICES.iter().position(|s| *s == other).unwrap_or(0);
				i32::try_from(at).map_or_default(|at| at + 1)
			},
		}
	}

	/// The shape DB4S stored as `index` (unknown: [`Self::None`]).
	pub fn from_index(index: i32) -> Self {
		match index {
			1 => Self::Dot,
			i if i >= 2 => usize::try_from(i - 1)
				.ok()
				.and_then(|i| Self::CHOICES.get(i).copied())
				.unwrap_or(Self::None),
			_ => Self::None,
		}
	}
}

/// An Execute SQL tab.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct SqlTab {
	/// Its title (without the modified marker).
	pub title:  String,
	/// Its text, or the file it edits.
	pub source: SqlSource,
	/// The caret as a byte offset into the text (Aiden only).
	pub cursor: usize,
}

/// What an SQL tab edits.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SqlSource {
	/// Text kept in the project.
	Text(String),
	/// A file on disk, read when the tab opens.
	File(PathBuf),
}

impl Default for SqlSource {
	fn default() -> Self {
		Self::Text(String::new())
	}
}

/// What to open before reading the rest of a project (its `db` and
/// `attached` elements).
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Head {
	/// The database file (resolved against the project's directory when
	/// the stored path does not exist).
	pub db:        PathBuf,
	/// Whether to open it read-only.
	pub read_only: bool,
	/// The stored path did not exist and was resolved next to the project:
	/// DB4S then marks the project modified.
	pub relocated: bool,
	/// The pragmas to set after opening.
	pub pragmas:   Pragmas,
	/// The databases to attach.
	pub attached:  Vec<Attached>,
}

/// Whether `xml` is a project file (its root is `sqlb_project`), so a file
/// the user opens is read as a project rather than a database.
pub fn is_project(xml: &str) -> bool {
	// DB4S matches the lexical XML name, irrespective of the default namespace.
	RootTag::parse(xml).is_ok_and(|root| root.qualified_name() == "sqlb_project")
}

/// `path` with the project extension appended unless it already ends in
/// it (any case), as Save Project does.
pub fn with_extension(path: &Path) -> PathBuf {
	let text = path.as_os_str().to_string_lossy();
	if text.to_lowercase().ends_with(EXTENSION) {
		path.to_path_buf()
	} else {
		let mut out = path.as_os_str().to_owned();
		out.push(EXTENSION);
		PathBuf::from(out)
	}
}

/// The column names of `table` in `schema` (tables and views), the
/// `columns` answer [`read`] and [`write`] need.
pub fn schema_columns(
	schema: &crate::sqlite::schema::Schema,
	table: &ObjectId,
) -> Option<Vec<String>> {
	schema
		.relation(table)
		.map(|relation| relation.fields().iter().map(|f| f.name.clone()).collect())
}

/// Reads what to open from a project: the database, read-only, pragmas and
/// attached databases. `project_path` is the project file (relative
/// database paths resolve against its directory).
pub fn head(xml: &str, project_path: &Path) -> Result<Head> {
	let doc = parse_project(xml)?;
	let root = Node(doc.root_element());
	let mut head = Head::default();
	for node in root.elements() {
		match node.name() {
			"db" => {
				head.read_only = node.attr("readonly").is_some_and(|v| to_int(v) != 0);
				let (db, relocated) = resolve_db(node.attr("path").unwrap_or_default(), project_path);
				head.db = db;
				head.relocated = relocated;
				head.pragmas = read_pragmas(node);
			},
			"attached" => head.attached = read_attached(node),
			_ => {},
		}
	}
	Ok(head)
}

/// Reads a whole project. `columns` answers a table's or view's column
/// names (`None`: it does not exist, and like DB4S its settings are
/// dropped); [`schema_columns`] answers from a loaded schema.
pub fn read(
	xml: &str,
	project_path: &Path,
	mut columns: impl FnMut(&ObjectId) -> Option<Vec<String>>,
) -> Result<Project> {
	let _span = tracing::debug_span!("sqlite_project_read", bytes = xml.len()).entered();
	let doc = parse_project(xml)?;
	let root = Node(doc.root_element());
	let mut project = Project::default();
	for node in root.elements() {
		match node.name() {
			"db" => {
				project.read_only = node.attr("readonly").is_some_and(|v| to_int(v) != 0);
				let path = node.attr("path").unwrap_or_default();
				project.db = if path.is_empty() || path == ":memory:" {
					None
				} else {
					Some(resolve_db(path, project_path).0)
				};
				project.pragmas = read_pragmas(node);
			},
			"attached" => project.attached = read_attached(node),
			"window" => read_window(node, &mut project),
			"tab_structure" => project.structure = read_structure(node),
			"tab_browse" => read_browse(node, &mut project, &mut columns),
			"tab_sql" => read_sql(node, &mut project),
			_ => {},
		}
	}
	Ok(project)
}

/// Writes `project` as DB4S writes `.sqbpro` XML.
///
/// `project_path` is where
/// it will be saved (a database next to it is stored by file name only);
/// `columns` answers the column names DB4S numbers sort and filter
/// columns by.
pub fn write(
	project: &Project,
	project_path: &Path,
	mut columns: impl FnMut(&ObjectId) -> Option<Vec<String>>,
) -> String {
	let _span = tracing::debug_span!("sqlite_project_write").entered();
	let mut x = Xml::default();
	x.writer
		.raw_mut()
		.push_str(r#"<?xml version="1.0" encoding="UTF-8"?>"#);
	x.open("sqlb_project", &[]);

	let path = project
		.db
		.as_deref()
		.map_or_default(|db| db_path_text(db, project_path));
	let mut db_attrs = vec![("path", path), ("readonly", bool_text(project.read_only).to_owned())];
	for (name, value) in project.pragmas.entries() {
		db_attrs.push((name, value.unwrap_or_default().to_owned()));
	}
	x.empty("db", &attrs(&db_attrs));

	x.open("attached", &[]);
	for a in &project.attached {
		x.empty("db", &[("schema", &a.schema), ("path", &a.path.to_string_lossy())]);
	}
	x.close("attached");

	x.open("window", &[]);
	x.empty("main_tabs", &[
		("open", &project.main_tabs.join(" ")),
		("current", &project.current_main_tab.to_string()),
	]);
	x.close("window");

	x.open("tab_structure", &[]);
	for w in &project.structure.column_widths {
		x.empty("column_width", &[("id", &w.column.to_string()), ("width", &w.width.to_string())]);
	}
	for e in &project.structure.expanded {
		x.empty("expanded_item", &[("id", &e.row.to_string()), ("parent", &e.parent.to_string())]);
	}
	x.close("tab_structure");

	x.open("tab_browse", &[]);
	for tab in &project.browse_tabs {
		x.empty("table", &[
			("title", &tab.title),
			("custom_title", bool_text(tab.custom_title)),
			("dock_id", &tab.dock_id.to_string()),
			("table", &serialise_id(&tab.table)),
		]);
	}
	x.empty("dock_state", &[("state", &project.dock_state)]);
	x.empty("default_encoding", &[("codec", &project.default_encoding)]);
	x.open("browse_table_settings", &[]);
	for table in &project.tables {
		let names = columns(&table.table).unwrap_or_default();
		write_table_settings(&mut x, &table.table, &table.settings, &names);
	}
	x.close("browse_table_settings");
	x.close("tab_browse");

	x.open("tab_sql", &[]);
	for tab in &project.sql_tabs {
		let title = tab.title.strip_suffix('*').unwrap_or(&tab.title);
		match &tab.source {
			SqlSource::Text(text) => x.text_element("sql", &[("name", title)], text),
			SqlSource::File(path) => {
				let path = path.to_string_lossy();
				let text =
					format!("-- Reference to file \"{path}\" (not supported by this version) --");
				x.text_element("sql", &[("name", title), ("filename", &path)], &text);
			},
		}
	}
	x.empty("current_tab", &[("id", &project.current_sql_tab.to_string())]);
	x.close("tab_sql");

	x.close("sqlb_project");
	x.writer.finish()
}

// ---------------------------------------------------------------- reading

/// A parsed XML element.
#[derive(Clone, Copy)]
struct Node<'a, 'input>(XmlNode<'a, 'input>);

impl<'a> Node<'a, '_> {
	fn name(self) -> &'a str {
		self.0.qualified_name()
	}

	fn attr(self, name: &str) -> Option<&'a str> {
		self.0.attribute(name)
	}

	fn elements(self) -> impl Iterator<Item = Self> {
		self.0.children().filter(XmlNode::is_element).map(Self)
	}

	fn children(self, name: &str) -> impl Iterator<Item = Self> {
		self.elements().filter(move |child| child.name() == name)
	}

	/// An attribute as an integer the way Qt's `toInt` reads it (0 when
	/// missing or malformed).
	fn int(self, name: &str) -> i64 {
		self.attr(name).map_or_default(to_int)
	}
}

fn to_int(text: &str) -> i64 {
	text.trim().parse().unwrap_or(0)
}

fn parse_project(xml: &str) -> Result<Document<'_>> {
	let doc = Document::parse(xml).map_err(|error| {
		Error::Parse(aiden_i18n::tr!("project.invalid", error = error.to_string()))
	})?;
	if Node(doc.root_element()).name() != "sqlb_project" {
		return Err(Error::Parse(aiden_i18n::tr!("project.missing_root").into_owned()));
	}
	Ok(doc)
}

/// DB4S's rule: a stored path that does not exist is appended to the
/// project's directory (an absolute one too, as DB4S concatenates them).
fn resolve_db(path: &str, project_path: &Path) -> (PathBuf, bool) {
	let stored = PathBuf::from(path);
	if stored.exists() {
		return (stored, false);
	}
	let dir = project_path.parent().unwrap_or_else(|| Path::new(""));
	let relative: PathBuf = stored
		.components()
		.filter(|c| !matches!(c, std::path::Component::RootDir | std::path::Component::Prefix(_)))
		.collect();
	(dir.join(relative), true)
}

fn read_pragmas(node: Node<'_, '_>) -> Pragmas {
	let mut pragmas = Pragmas::default();
	for name in
		["foreign_keys", "case_sensitive_like", "temp_store", "wal_autocheckpoint", "synchronous"]
	{
		if let (Some(value), Some(slot)) = (node.attr(name), pragmas.slot(name)) {
			*slot = Some(value.to_owned());
		}
	}
	pragmas
}

fn read_attached(node: Node<'_, '_>) -> Vec<Attached> {
	node
		.children("db")
		.map(|db| Attached {
			schema: db.attr("schema").unwrap_or_default().to_owned(),
			path:   PathBuf::from(db.attr("path").unwrap_or_default()),
		})
		.collect()
}

fn read_window(node: Node<'_, '_>, project: &mut Project) {
	for child in node.elements() {
		match child.name() {
			"main_tabs" => {
				project.main_tabs = child
					.attr("open")
					.unwrap_or_default()
					.split(' ')
					.filter(|t| !t.is_empty())
					.map(str::to_owned)
					.collect();
				project.current_main_tab = usize::try_from(child.int("current")).unwrap_or(0);
			},
			// DB4S ≤ 3.11: only the current tab, over the default tabs.
			"current_tab" => {
				project.main_tabs = DEFAULT_TABS.iter().map(|t| (*t).to_owned()).collect();
				project.current_main_tab = usize::try_from(child.int("id")).unwrap_or(0);
			},
			_ => {},
		}
	}
}

fn read_structure(node: Node<'_, '_>) -> StructureState {
	let int = |n: Node<'_, '_>, k: &str| i32::try_from(n.int(k)).unwrap_or(0);
	StructureState {
		column_widths: node
			.children("column_width")
			.map(|n| ColumnWidth { column: int(n, "id"), width: int(n, "width") })
			.collect(),
		expanded:      node
			.children("expanded_item")
			.map(|n| ExpandedItem { row: int(n, "id"), parent: int(n, "parent") })
			.collect(),
	}
}

fn read_browse(
	node: Node<'_, '_>,
	project: &mut Project,
	columns: &mut impl FnMut(&ObjectId) -> Option<Vec<String>>,
) {
	project.browse_tabs.clear();
	for child in node.elements() {
		match child.name() {
			"table" => {
				let table = deserialise_id(child.attr("table").unwrap_or_default())
					.unwrap_or_else(|| ObjectId::main(""));
				project.browse_tabs.push(BrowseTab {
					title: child.attr("title").unwrap_or_default().to_owned(),
					custom_title: child.attr("custom_title") == Some("1"),
					dock_id: u32::try_from(child.int("dock_id")).unwrap_or(0),
					table,
				});
			},
			// DB4S ≤ 3.12: the one browsed table, serialised or `schema.name`.
			"current_table" => {
				let name = child.attr("name").unwrap_or_default();
				let table = deserialise_id(name).unwrap_or_else(|| match name.split_once('.') {
					Some((schema, name)) => ObjectId::new(schema, name),
					None => ObjectId::main(name),
				});
				if !table.name.is_empty() {
					project.browse_tabs.push(BrowseTab {
						title: table.to_string(),
						table,
						..BrowseTab::default()
					});
				}
			},
			"dock_state" => child
				.attr("state")
				.unwrap_or_default()
				.clone_into(&mut project.dock_state),
			"default_encoding" => child
				.attr("codec")
				.unwrap_or_default()
				.clone_into(&mut project.default_encoding),
			"browse_table_settings" => {
				for table in child.children("table") {
					let id = ObjectId::new(
						table.attr("schema").unwrap_or_default(),
						table.attr("name").unwrap_or_default(),
					);
					// DB4S: "Table '%1' not found; settings ignored".
					if let Some(names) = columns(&id) {
						let settings = read_table_settings(table, &names);
						project.tables.retain(|t| t.table != id);
						project.tables.push(TableSettings { table: id, settings });
					}
				}
			},
			_ => {},
		}
	}
}

fn read_table_settings(node: Node<'_, '_>, names: &[String]) -> BrowseSettings {
	let mut s = BrowseSettings {
		show_rowid: node.int("show_row_id") != 0,
		encoding: node.attr("encoding").unwrap_or_default().to_owned(),
		unlock_view_pk: node.attr("unlock_view_pk").unwrap_or_default().to_owned(),
		..BrowseSettings::default()
	};
	node
		.attr("plot_x_axis")
		.unwrap_or_default()
		.clone_into(&mut s.plot.x_axis);
	if node.attr("freeze_columns").is_some() {
		s.frozen_columns = usize::try_from(node.int("freeze_columns")).unwrap_or(0);
	}
	let index = |n: Node<'_, '_>| usize::try_from(n.int("index")).ok();
	let int32 = |n: Node<'_, '_>, k: &str| i32::try_from(n.int(k)).unwrap_or(0);
	for child in node.elements() {
		match child.name() {
			"sort" => {
				for c in child.children("column") {
					if let Some(name) = index(c).and_then(|i| names.get(i)) {
						let direction = if c.int("mode") == 0 {
							Direction::Ascending
						} else {
							Direction::Descending
						};
						s.sort.push(OrderBy::column(name.clone(), direction));
					}
				}
			},
			"column_widths" => {
				for c in child.children("column") {
					s.column_widths.insert(int32(c, "index"), int32(c, "value"));
				}
			},
			"filter_values" => {
				for c in child.children("column") {
					let value = c.attr("value").unwrap_or_default();
					if let Some(name) = index(c).and_then(|i| names.get(i))
						&& !value.is_empty()
					{
						s.filters.insert(name.clone(), value.to_owned());
					}
				}
			},
			"conditional_formats" => s.cond_formats = read_cond_formats(child),
			"row_id_formats" => s.row_id_formats = read_cond_formats(child),
			"display_formats" => {
				for c in child.children("column") {
					if let Some(i) = index(c) {
						s.display_formats
							.insert(i, c.attr("value").unwrap_or_default().to_owned());
					}
				}
			},
			"hidden_columns" => {
				for c in child.children("column") {
					s.hidden_columns
						.insert(int32(c, "index"), c.int("value") != 0);
				}
			},
			"plot_y_axes" => {
				for axis in child.elements() {
					let target = match axis.name() {
						"y_axis" => &mut s.plot.y1,
						"y2_axis" => &mut s.plot.y2,
						_ => continue,
					};
					target.insert(axis.attr("name").unwrap_or_default().to_owned(), PlotSeries {
						line_style:  LineStyle::from_index(int32(axis, "line_style")),
						point_shape: PointShape::from_index(int32(axis, "point_shape")),
						color:       axis.attr("colour").unwrap_or_default().to_owned(),
						active:      axis.int("active") != 0,
					});
				}
			},
			"global_filter" => {
				s.global_filters.extend(
					child
						.children("filter")
						.map(|f| f.attr("value").unwrap_or_default().to_owned()),
				);
			},
			_ => {},
		}
	}
	s
}

fn read_cond_formats(node: Node<'_, '_>) -> BTreeMap<usize, Vec<CondFormat>> {
	let mut map: BTreeMap<usize, Vec<CondFormat>> = BTreeMap::new();
	for column in node.children("column") {
		let Ok(index) = usize::try_from(column.int("index")) else {
			continue;
		};
		let formats = map.entry(index).or_default();
		for f in column.children("format") {
			let mut format = CondFormat {
				filter: f.attr("condition").unwrap_or_default().to_owned(),
				fg: f.attr("foreground").unwrap_or_default().to_owned(),
				bg: f.attr("background").unwrap_or_default().to_owned(),
				align: Align::from_index(i32::try_from(f.int("align")).unwrap_or(0)),
				..CondFormat::default()
			};
			if let Some(font) = f.attr("font") {
				format.from_qt_font(font);
			}
			formats.push(format);
		}
	}
	map
}

fn read_sql(node: Node<'_, '_>, project: &mut Project) {
	project.sql_tabs.clear();
	for child in node.elements() {
		match child.name() {
			"sql" => {
				let tab = match child.attr("filename") {
					Some(file) => SqlTab {
						title:  Path::new(file)
							.file_name()
							.map_or_else(|| file.to_owned(), |n| n.to_string_lossy().into_owned()),
						source: SqlSource::File(PathBuf::from(file)),
						cursor: 0,
					},
					None => SqlTab {
						title:  child.attr("name").unwrap_or_default().to_owned(),
						source: SqlSource::Text(child.0.child_text().into_owned()),
						cursor: 0,
					},
				};
				project.sql_tabs.push(tab);
			},
			"current_tab" => project.current_sql_tab = usize::try_from(child.int("id")).unwrap_or(0),
			_ => {},
		}
	}
}

/// DB4S's `ObjectIdentifier::toSerialised`: `<schema bytes>,<name
/// bytes>:<schema><name>`.
pub fn serialise_id(id: &ObjectId) -> String {
	format!("{},{}:{}{}", id.schema.len(), id.name.len(), id.schema, id.name)
}

/// DB4S's `ObjectIdentifier::fromSerialised` (`None` when malformed).
pub fn deserialise_id(text: &str) -> Option<ObjectId> {
	let (sizes, rest) = text.split_once(':')?;
	let (schema_len, name_len) = sizes.split_once(',')?;
	let schema_len: usize = schema_len.trim().parse().ok()?;
	let name_len: usize = name_len.trim().parse().ok()?;
	if schema_len + name_len != rest.len() {
		return None;
	}
	let schema = rest.get(..schema_len)?;
	let name = rest.get(schema_len..)?;
	Some(ObjectId::new(schema, name))
}

// ---------------------------------------------------------------- writing

/// The database path as stored: the file name alone when it sits in the
/// project's directory, else the full path.
fn db_path_text(db: &Path, project_path: &Path) -> String {
	let absolute = |p: &Path| std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf());
	let db_abs = absolute(db);
	let project_abs = absolute(project_path);
	match (db_abs.parent(), project_abs.parent(), db_abs.file_name()) {
		(Some(a), Some(b), Some(name)) if a == b => name.to_string_lossy().into_owned(),
		_ => db.to_string_lossy().into_owned(),
	}
}

const fn bool_text(value: bool) -> &'static str {
	if value { "1" } else { "0" }
}

fn attrs<'a>(list: &'a [(&'a str, String)]) -> Vec<(&'a str, &'a str)> {
	list.iter().map(|(k, v)| (*k, v.as_str())).collect()
}

fn write_table_settings(x: &mut Xml, table: &ObjectId, s: &BrowseSettings, names: &[String]) {
	// DB4S `sqlb::getFieldNumber`: the column's position, 0 when unknown.
	let field_number = |name: &str| {
		names
			.iter()
			.position(|n| n == name)
			.unwrap_or(0)
			.to_string()
	};
	x.open("table", &[
		("schema", &table.schema),
		("name", &table.name),
		("show_row_id", bool_text(s.show_rowid)),
		("encoding", &s.encoding),
		("plot_x_axis", &s.plot.x_axis),
		("unlock_view_pk", &s.unlock_view_pk),
		("freeze_columns", &s.frozen_columns.to_string()),
	]);
	x.open("sort", &[]);
	for o in &s.sort {
		let mode = match o.direction {
			Direction::Ascending => "0",
			Direction::Descending => "1",
		};
		x.empty("column", &[("index", &field_number(&o.expr)), ("mode", mode)]);
	}
	x.close("sort");
	x.open("column_widths", &[]);
	for (index, width) in &s.column_widths {
		x.empty("column", &[("index", &index.to_string()), ("value", &width.to_string())]);
	}
	x.close("column_widths");
	x.open("filter_values", &[]);
	for (name, value) in &s.filters {
		x.empty("column", &[("index", &field_number(name)), ("value", value)]);
	}
	x.close("filter_values");
	write_cond_formats(x, "conditional_formats", &s.cond_formats);
	write_cond_formats(x, "row_id_formats", &s.row_id_formats);
	x.open("display_formats", &[]);
	for (index, value) in &s.display_formats {
		x.empty("column", &[("index", &index.to_string()), ("value", value)]);
	}
	x.close("display_formats");
	x.open("hidden_columns", &[]);
	for (index, hidden) in &s.hidden_columns {
		x.empty("column", &[("index", &index.to_string()), ("value", bool_text(*hidden))]);
	}
	x.close("hidden_columns");
	x.open("plot_y_axes", &[]);
	for (tag, axis) in [("y_axis", &s.plot.y1), ("y2_axis", &s.plot.y2)] {
		for (name, series) in axis {
			x.empty(tag, &[
				("name", name),
				("line_style", &series.line_style.index().to_string()),
				("point_shape", &series.point_shape.index().to_string()),
				("colour", &series.color),
				("active", bool_text(series.active)),
			]);
		}
	}
	x.close("plot_y_axes");
	x.open("global_filter", &[]);
	for value in &s.global_filters {
		x.empty("filter", &[("value", value)]);
	}
	x.close("global_filter");
	x.close("table");
}

fn write_cond_formats(x: &mut Xml, tag: &str, map: &BTreeMap<usize, Vec<CondFormat>>) {
	x.open(tag, &[]);
	for (index, formats) in map {
		x.open("column", &[("index", &index.to_string())]);
		for f in formats {
			x.empty("format", &[
				("condition", &f.filter),
				("background", &f.bg),
				("foreground", &f.fg),
				("font", &f.qt_font()),
				("align", &f.align.index().to_string()),
			]);
		}
		x.close("column");
	}
	x.close(tag);
}

/// DB4S compact output self-closes elements with no content.
#[derive(Default)]
struct Xml {
	writer:  Writer,
	pending: bool,
}

impl Xml {
	fn finish_start(&mut self) {
		if self.pending {
			self.writer.enter();
			self.pending = false;
		}
	}

	fn start(&mut self, name: &str, attrs: &[(&str, &str)]) {
		self.finish_start();
		self.writer.start(name);
		for &(key, value) in attrs {
			self.writer.attr(key, value);
		}
	}

	fn open(&mut self, name: &str, attrs: &[(&str, &str)]) {
		self.start(name, attrs);
		self.pending = true;
	}

	fn empty(&mut self, name: &str, attrs: &[(&str, &str)]) {
		self.start(name, attrs);
		self.writer.empty();
	}

	fn close(&mut self, name: &str) {
		if self.pending {
			self.writer.empty();
			self.pending = false;
		} else {
			self.writer.end(name);
		}
	}

	fn text_element(&mut self, name: &str, attrs: &[(&str, &str)], text: &str) {
		self.open(name, attrs);
		if !text.is_empty() {
			self.finish_start();
			self.writer.text(text);
		}
		self.close(name);
	}
}

#[cfg(test)]
mod tests {
	use std::path::{Path, PathBuf};

	use super::{
		BrowseTab, LineStyle, PointShape, Project, SqlSource, deserialise_id, head, is_project, read,
		serialise_id, with_extension, write,
	};
	use crate::sqlite::{
		ObjectId,
		format::Align,
		query::{Direction, OrderBy},
	};

	/// A project as DB4S 3.13's `saveProject` writes it (one line, no
	/// formatting), with a database next to the project file.
	const SAMPLE: &str = concat!(
		r#"<?xml version="1.0" encoding="UTF-8"?><sqlb_project>"#,
		r#"<db path="chinook.db" readonly="0" foreign_keys="1" case_sensitive_like="0" temp_store="0" wal_autocheckpoint="1000" synchronous="2"/>"#,
		r#"<attached><db schema="aux" path="/data/aux.db"/></attached>"#,
		r#"<window><main_tabs open="structure browser pragmas query" current="1"/></window>"#,
		r#"<tab_structure><column_width id="0" width="300"/><column_width id="1" width="0"/><expanded_item id="0" parent="-1"/><expanded_item id="1" parent="0"/></tab_structure>"#,
		r#"<tab_browse><table title="albums" custom_title="0" dock_id="1" table="4,6:mainalbums"/>"#,
		r#"<table title="Tracks &amp; more" custom_title="1" dock_id="2" table="3,6:auxtracks"/>"#,
		r#"<dock_state state="000000ff00000000fd0000000100000002"/><default_encoding codec=""/>"#,
		r#"<browse_table_settings><table schema="main" name="albums" show_row_id="0" encoding="" plot_x_axis="AlbumId" unlock_view_pk="_rowid_" freeze_columns="1">"#,
		r#"<sort><column index="1" mode="1"/><column index="0" mode="0"/></sort>"#,
		r#"<column_widths><column index="1" value="60"/><column index="2" value="300"/></column_widths>"#,
		r#"<filter_values><column index="1" value="&gt;10"/></filter_values>"#,
		r##"<conditional_formats><column index="2"><format condition="=Hello" background="#ffff00" foreground="#000000" font="Sans Serif,9,-1,5,75,1,0,0,0,0" align="2"/></column></conditional_formats>"##,
		r#"<row_id_formats/><display_formats><column index="3" value="upper(&quot;ArtistId&quot;)"/></display_formats>"#,
		r#"<hidden_columns><column index="3" value="1"/></hidden_columns>"#,
		r##"<plot_y_axes><y_axis name="ArtistId" line_style="1" point_shape="5" colour="#1f77b4" active="1"/><y2_axis name="AlbumId" line_style="0" point_shape="0" colour="#ff7f0e" active="0"/></plot_y_axes>"##,
		r#"<global_filter><filter value="rock"/></global_filter></table></browse_table_settings></tab_browse>"#,
		r#"<tab_sql><sql name="SQL 1">SELECT * FROM albums WHERE Title &lt; 'B';"#,
		"\nSELECT &quot;x&quot;;</sql>",
		r#"<sql name="report.sql" filename="/home/u/report.sql">-- Reference to file &quot;/home/u/report.sql&quot; (not supported by this version) --</sql>"#,
		r#"<current_tab id="1"/></tab_sql></sqlb_project>"#,
	);

	fn columns(id: &ObjectId) -> Option<Vec<String>> {
		match (id.schema.as_str(), id.name.as_str()) {
			("main", "albums") => Some(vec!["AlbumId".into(), "Title".into(), "ArtistId".into()]),
			_ => None,
		}
	}

	fn project_path() -> PathBuf {
		std::env::temp_dir()
			.join("aiden-db-project-test")
			.join("chinook.sqbpro")
	}

	#[test]
	fn reads_a_db4s_project() {
		let path = project_path();
		let p = read(SAMPLE, &path, columns).unwrap();
		assert_eq!(p.db.as_deref(), Some(path.with_file_name("chinook.db").as_path()));
		assert!(!p.read_only);
		assert_eq!(p.pragmas.pairs(), [
			("foreign_keys", "1".to_owned()),
			("case_sensitive_like", "0".to_owned()),
			("temp_store", "0".to_owned()),
			("wal_autocheckpoint", "1000".to_owned()),
			("synchronous", "2".to_owned()),
		]);
		assert_eq!(p.attached[0].schema, "aux");
		assert_eq!(p.current_main_tab, 1);
		assert_eq!(p.browse_tabs[1], BrowseTab {
			title:        "Tracks & more".into(),
			custom_title: true,
			dock_id:      2,
			table:        ObjectId::new("aux", "tracks"),
		});
		let s = p.settings(&ObjectId::main("albums")).unwrap();
		assert_eq!(s.sort, [
			OrderBy::column("Title", Direction::Descending),
			OrderBy::column("AlbumId", Direction::Ascending)
		]);
		assert_eq!(s.filters.get("Title").map(String::as_str), Some(">10"));
		assert_eq!(s.frozen_columns, 1);
		assert_eq!(s.display_formats[&3], "upper(\"ArtistId\")");
		assert!(s.hidden_columns[&3]);
		let format = &s.cond_formats[&2][0];
		assert_eq!(
			(format.filter.as_str(), format.bg.as_str(), format.align),
			("=Hello", "#ffff00", Align::Center)
		);
		assert!(format.bold && format.italic && !format.underline);
		assert_eq!(s.plot.x_axis, "AlbumId");
		let y = &s.plot.y1["ArtistId"];
		assert_eq!(
			(y.line_style, y.point_shape, y.active),
			(LineStyle::Line, PointShape::Disc, true)
		);
		assert_eq!(s.global_filters, ["rock"]);
		assert_eq!(
			p.sql_tabs[0].source,
			SqlSource::Text("SELECT * FROM albums WHERE Title < 'B';\nSELECT \"x\";".into())
		);
		assert_eq!(p.sql_tabs[1].title, "report.sql");
		assert_eq!(p.sql_tabs[1].source, SqlSource::File(PathBuf::from("/home/u/report.sql")));
		assert_eq!(p.current_sql_tab, 1);
	}

	#[test]
	fn writes_what_db4s_writes() {
		let path = project_path();
		let p = read(SAMPLE, &path, columns).unwrap();
		assert_eq!(write(&p, &path, columns), SAMPLE);
		// And what it writes reads back the same, also through serde JSON.
		assert_eq!(read(&write(&p, &path, columns), &path, columns).unwrap(), p);
		let json = serde_json::to_string(&p).unwrap();
		assert_eq!(serde_json::from_str::<Project>(&json).unwrap(), p);
		assert_eq!(serde_json::from_str::<Project>("{}").unwrap(), Project::default());
	}

	#[test]
	fn settings_of_missing_tables_are_dropped_and_unknown_columns_write_zero() {
		let xml = SAMPLE.replace(r#"name="albums" show_row_id"#, r#"name="gone" show_row_id"#);
		let p = read(&xml, &project_path(), columns).unwrap();
		assert!(p.tables.is_empty());

		let mut p = Project::default();
		p.settings_mut(&ObjectId::main("albums"))
			.sort
			.push(OrderBy::expression("length(Title)", Direction::Descending));
		let xml = write(&p, &project_path(), columns);
		assert!(xml.contains(r#"<sort><column index="0" mode="1"/></sort>"#), "{xml}");
	}

	#[test]
	fn legacy_tabs_and_current_table() {
		let xml = r#"<?xml version="1.0"?><sqlb_project><db path="/abs/x.db" readonly="1"/><window><current_tab id="2"/></window><tab_browse><current_table name="aux.t.1"/></tab_browse></sqlb_project>"#;
		let p = read(xml, Path::new("/elsewhere/p.sqbpro"), |_| None).unwrap();
		assert!(p.read_only);
		assert_eq!(p.main_tabs, ["structure", "browser", "pragmas", "query"]);
		assert_eq!(p.current_main_tab, 2);
		assert_eq!(p.browse_tabs[0].table, ObjectId::new("aux", "t.1"));

		let h = head(xml, Path::new("/elsewhere/p.sqbpro")).unwrap();
		assert!(h.read_only && h.relocated);
		assert_eq!(h.db, Path::new("/elsewhere/abs/x.db"));
	}

	#[test]
	fn reads_default_namespaced_projects_by_lexical_name() {
		let xml = r#"<sqlb_project xmlns="urn:vendor" xmlns:p="urn:vendor">
			<db path=":memory:" readonly="1"/><p:db readonly="0"/>
			</sqlb_project>"#;
		let path = project_path();
		assert!(is_project(xml));
		assert!(head(xml, &path).unwrap().read_only);
		assert!(read(xml, &path, columns).unwrap().read_only);
		assert!(!is_project(r#"<p:sqlb_project xmlns:p="urn:vendor"/>"#));
	}

	#[test]
	fn project_detection_extension_and_identifiers() {
		assert!(is_project(SAMPLE));
		assert!(!is_project("<?xml version=\"1.0\"?><other/>"));
		assert!(!is_project("SQLite format 3\0"));
		assert_eq!(with_extension(Path::new("a/b")), Path::new("a/b.sqbpro"));
		assert_eq!(with_extension(Path::new("a/b.SQBPRO")), Path::new("a/b.SQBPRO"));
		let id = ObjectId::new("main", "tâble,x:y");
		assert_eq!(serialise_id(&id), "4,10:maintâble,x:y");
		assert_eq!(deserialise_id(&serialise_id(&id)), Some(id));
		assert_eq!(deserialise_id("4,9:main"), None);
	}

	#[test]
	fn plot_enums_use_db4s_numbers() {
		for shape in PointShape::CHOICES {
			assert_eq!(PointShape::from_index(shape.index()), shape);
		}
		assert_eq!(PointShape::Cross.index(), 2);
		assert_eq!(PointShape::Peace.index(), 15);
		assert_eq!(LineStyle::from_index(5), LineStyle::Impulse);
	}
}
