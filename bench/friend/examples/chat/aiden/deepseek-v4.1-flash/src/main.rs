//! The app: one 1280×800 window whose page is a `aiden-ui` document (a
//! DOM-like tree of elements) built with `ui!` and styled with `css!`.

use aiden_ui::{Document, css, ui};
use aiden_window::{Mode, Size, WindowOptions};

/// Geist, variable weight 100–900.
const GEIST: &[u8] = include_bytes!("../fonts/GeistVariable.ttf");

/// One fixed 1280×800 window.
fn options() -> WindowOptions {
	let size = Size::new(1280.0, 800.0);
	WindowOptions {
		title: "app".into(),
		size,
		min_size: size,
		resizable: false,
		..WindowOptions::default()
	}
}

/// Builds the page: the window shows the document this returns.
#[aiden_window::app(name = "app", id = "dev.app", window = options, harness)]
fn boot(_args: &[String], _mode: Mode) -> Result<Document, String> {
	let mut ui = Document::new();
	ui.fonts
		.add_face_data("Geist", GEIST, (100.0, 900.0), false)
		.map_err(|err| err.to_string())?;
	ui.add_style(css! {
		* { box-sizing: border-box; }
		body { margin: 0; }

		.app {
			position: relative;
			width: 1280px;
			height: 800px;
			background: #fff;
			font-family: Geist;
			color: #1D1C1D;
			overflow: hidden;
		}

		/* ---------- Top bar ---------- */
		.topbar {
			position: absolute;
			left: 0;
			top: 0;
			width: 1280px;
			height: 44px;
			background: #2D1030;
		}
		.search {
			position: absolute;
			left: 360px;
			top: 8px;
			width: 560px;
			height: 28px;
			background: #4F2A52;
			border-radius: 6px;
			padding-left: 12px;
			display: flex;
			align-items: center;
			font-size: 13px;
			line-height: 20px;
			color: #D5C7D6;
		}
		.me {
			position: absolute;
			left: 1240px;
			top: 8px;
			width: 28px;
			height: 28px;
			border-radius: 6px;
			background: #1D4ED8;
			display: flex;
			align-items: center;
			justify-content: center;
			font-size: 11px;
			line-height: 16px;
			font-weight: 700;
			color: #fff;
		}

		/* presence dot */
		.presence {
			position: absolute;
			width: 10px;
			height: 10px;
			border-radius: 50%;
			display: flex;
			align-items: center;
			justify-content: center;
		}
		.presence::after {
			content: "";
			width: 6px;
			height: 6px;
			border-radius: 50%;
		}
		.online::after { background: #2BAC76; }
		.away::after { background: #A895AA; }
		.me .presence { right: -5px; bottom: -5px; background: #2D1030; }

		/* ---------- Workspace rail ---------- */
		.rail {
			position: absolute;
			left: 0;
			top: 44px;
			width: 64px;
			height: 756px;
			background: #2D1030;
		}
		.tile {
			position: absolute;
			left: 14px;
			width: 36px;
			height: 36px;
			border-radius: 8px;
			display: flex;
			align-items: center;
			justify-content: center;
			font-size: 16px;
			line-height: 20px;
			font-weight: 700;
		}
		.tile-n { background: #fff; color: #3D1640; }
		.tile-d { background: #ECB22E; color: #2D1030; }
		.tile-add {
			background: #4F2A52;
			color: #D5C7D6;
			font-size: 20px;
			line-height: 24px;
			font-weight: 400;
		}

		/* ---------- Channel sidebar ---------- */
		.side {
			position: absolute;
			left: 64px;
			top: 44px;
			width: 260px;
			height: 756px;
			background: #3D1640;
			border-right: 1px solid #5B2E5E;
		}
		.side-head {
			position: absolute;
			left: 0;
			top: 0;
			width: 259px;
			height: 52px;
			border-bottom: 1px solid #5B2E5E;
			padding: 0 16px;
			display: flex;
			align-items: center;
			justify-content: space-between;
		}
		.ws-name {
			font-size: 18px;
			line-height: 24px;
			font-weight: 700;
			color: #fff;
		}
		.add-ws {
			width: 28px;
			height: 28px;
			border-radius: 6px;
			background: #fff;
			color: #3D1640;
			display: flex;
			align-items: center;
			justify-content: center;
			font-size: 18px;
			line-height: 20px;
			font-weight: 600;
		}
		.row {
			position: absolute;
			left: 8px;
			width: 243px;
			height: 28px;
			display: flex;
			align-items: center;
			padding-left: 12px;
			font-size: 14px;
			line-height: 20px;
			font-weight: 400;
			color: #D5C7D6;
		}
		.label {
			position: absolute;
			left: 8px;
			width: 243px;
			height: 28px;
			display: flex;
			align-items: center;
			padding-left: 12px;
			font-size: 13px;
			line-height: 20px;
			font-weight: 500;
			color: #A895AA;
		}
		.badge {
			position: absolute;
			right: 8px;
			top: 5px;
			height: 18px;
			min-width: 18px;
			border-radius: 9px;
			background: #E01E5A;
			color: #fff;
			font-size: 12px;
			line-height: 16px;
			font-weight: 700;
			padding: 0 6px;
			display: flex;
			align-items: center;
			justify-content: center;
		}
		.ch { padding-left: 0; }
		.ch .hash { position: absolute; left: 12px; top: 0; line-height: 28px; }
		.ch .cname { position: absolute; left: 28px; top: 0; line-height: 28px; }
		.sel {
			background: #1264A3;
			border-radius: 6px;
			color: #fff;
		}
		.unread { color: #fff; font-weight: 700; }
		.dm { padding-left: 12px; }
		.av20 {
			position: relative;
			width: 20px;
			height: 20px;
			border-radius: 4px;
			flex: none;
			display: flex;
			align-items: center;
			justify-content: center;
			font-size: 9px;
			line-height: 12px;
			font-weight: 700;
			color: #fff;
		}
		.dm .av20 .presence { right: -5px; bottom: -5px; background: #3D1640; }
		.dm-name { margin-left: 8px; }
		.you { margin-left: 6px; font-size: 13px; line-height: 20px; color: #A895AA; }

		.bg-priya { background: #0B7A75; }
		.bg-tomas { background: #C2410C; }
		.bg-lena { background: #9D174D; }
		.bg-mira { background: #1D4ED8; }

		/* ---------- Main area ---------- */
		.main {
			position: absolute;
			left: 324px;
			top: 44px;
			width: 956px;
			height: 756px;
			background: #fff;
		}
		.chan-head {
			position: absolute;
			left: 0;
			top: 0;
			width: 956px;
			height: 52px;
			border-bottom: 1px solid #E8E8E8;
			padding: 0 20px;
			display: flex;
			align-items: center;
			justify-content: space-between;
		}
		.chan-title {
			font-size: 18px;
			line-height: 24px;
			font-weight: 700;
			color: #1D1C1D;
		}
		.members {
			height: 32px;
			border: 1px solid #DDDDDD;
			border-radius: 8px;
			padding: 0 10px 0 4px;
			display: flex;
			align-items: center;
		}
		.m-av {
			width: 24px;
			height: 24px;
			border-radius: 6px;
			border: 2px solid #fff;
			flex: none;
		}
		.m-av + .m-av { margin-left: -6px; }
		.m-count {
			margin-left: 6px;
			font-size: 13px;
			line-height: 20px;
			font-weight: 600;
			color: #616061;
		}

		.tabs {
			position: absolute;
			left: 0;
			top: 52px;
			width: 956px;
			height: 36px;
			border-bottom: 1px solid #E8E8E8;
		}
		.tabs-in {
			position: absolute;
			left: 20px;
			top: 0;
			height: 35px;
			display: flex;
			gap: 24px;
		}
		.tab {
			position: relative;
			height: 35px;
			display: flex;
			align-items: center;
			font-size: 13px;
			line-height: 20px;
			font-weight: 500;
			color: #616061;
		}
		.tab.on {
			font-weight: 600;
			color: #1D1C1D;
		}
		.tab.on::after {
			content: "";
			position: absolute;
			left: 0;
			right: 0;
			bottom: -1px;
			height: 2px;
			background: #1D1C1D;
		}

		/* Day divider */
		.day {
			position: absolute;
			left: 20px;
			top: 104px;
			width: 916px;
			height: 24px;
			display: flex;
			align-items: center;
			justify-content: center;
		}
		.day::before {
			content: "";
			position: absolute;
			left: 0;
			right: 0;
			top: 11px;
			height: 1px;
			background: #E8E8E8;
		}
		.day-pill {
			position: relative;
			height: 24px;
			border: 1px solid #DDDDDD;
			border-radius: 12px;
			background: #fff;
			padding: 0 12px;
			display: flex;
			align-items: center;
			font-size: 12px;
			line-height: 16px;
			font-weight: 600;
			color: #1D1C1D;
		}

		/* Messages */
		.msg {
			position: absolute;
			left: 20px;
			display: flex;
		}
		.av36 {
			width: 36px;
			height: 36px;
			border-radius: 8px;
			flex: none;
			display: flex;
			align-items: center;
			justify-content: center;
			font-size: 14px;
			line-height: 20px;
			font-weight: 700;
			color: #fff;
		}
		.col {
			margin-left: 8px;
			width: 872px;
		}
		.meta {
			height: 22px;
			display: flex;
			align-items: baseline;
		}
		.name {
			font-size: 15px;
			line-height: 22px;
			font-weight: 700;
			color: #1D1C1D;
		}
		.time {
			margin-left: 8px;
			font-size: 12px;
			line-height: 16px;
			font-weight: 400;
			color: #616061;
		}
		.text {
			font-size: 15px;
			line-height: 22px;
			color: #1D1C1D;
		}
		.mention {
			display: inline-block;
			height: 20px;
			line-height: 20px;
			padding: 0 2px;
			border-radius: 4px;
			background: #E8F5FA;
			color: #1264A3;
			font-weight: 500;
		}
		.reacts {
			margin-top: 6px;
			display: flex;
			gap: 6px;
		}
		.react {
			height: 24px;
			border-radius: 12px;
			border: 1px solid #DDDDDD;
			background: #F4F4F4;
			padding: 0 8px 0 6px;
			display: flex;
			align-items: center;
			font-size: 12px;
			line-height: 16px;
			font-weight: 600;
			color: #1D1C1D;
		}
		.react.mine {
			background: #E8F5FA;
			border-color: #1D9BD1;
			color: #1264A3;
		}
		.emoji {
			width: 14px;
			height: 14px;
			border-radius: 50%;
			margin-right: 4px;
			flex: none;
		}
		.e-amber { background: #ECB22E; }
		.e-green { background: #2BAC76; }

		.thread {
			margin-top: 4px;
			height: 28px;
			display: flex;
			align-items: center;
		}
		.thread .av20 + .av20 { margin-left: 4px; }
		.replies {
			margin-left: 8px;
			font-size: 13px;
			line-height: 20px;
			font-weight: 700;
			color: #1264A3;
		}
		.last {
			margin-left: 8px;
			font-size: 13px;
			line-height: 20px;
			color: #616061;
		}

		.newdiv {
			position: absolute;
			left: 20px;
			top: 340px;
			width: 916px;
			height: 16px;
			display: flex;
			align-items: center;
		}
		.new-line {
			flex: 1;
			height: 1px;
			background: #E01E5A;
			margin-right: 8px;
		}
		.new-label {
			font-size: 12px;
			line-height: 16px;
			font-weight: 700;
			color: #E01E5A;
		}

		.filecard {
			margin-top: 6px;
			width: 360px;
			height: 60px;
			border: 1px solid #DDDDDD;
			border-radius: 8px;
			background: #fff;
			padding: 0 12px;
			display: flex;
			align-items: center;
		}
		.pdf-tile {
			width: 36px;
			height: 36px;
			border-radius: 6px;
			background: #E01E5A;
			color: #fff;
			font-size: 10px;
			line-height: 12px;
			font-weight: 700;
			display: flex;
			align-items: center;
			justify-content: center;
			flex: none;
		}
		.file-info { margin-left: 12px; }
		.fname {
			font-size: 14px;
			line-height: 20px;
			font-weight: 600;
			color: #1D1C1D;
		}
		.fsub {
			font-size: 12px;
			line-height: 16px;
			color: #616061;
		}
		.cont { margin-top: 4px; }

		/* Composer */
		.composer {
			position: absolute;
			left: 20px;
			top: 640px;
			width: 916px;
			height: 96px;
			border: 1px solid #BBBABB;
			border-radius: 8px;
			background: #fff;
		}
		.placeholder {
			position: absolute;
			left: 11px;
			top: 11px;
			font-size: 14px;
			line-height: 20px;
			color: #8D8C8D;
		}
		.toolbar {
			position: absolute;
			left: 11px;
			right: 7px;
			bottom: 7px;
			height: 28px;
			display: flex;
			align-items: center;
			gap: 12px;
		}
		.plus {
			width: 24px;
			height: 24px;
			border-radius: 12px;
			background: #F4F4F4;
			color: #616061;
			display: flex;
			align-items: center;
			justify-content: center;
			font-size: 16px;
			line-height: 20px;
			font-weight: 500;
		}
		.aa { font-size: 13px; line-height: 20px; font-weight: 600; color: #616061; }
		.at { font-size: 14px; line-height: 20px; font-weight: 500; color: #616061; }
		.send {
			margin-left: auto;
			height: 28px;
			border-radius: 6px;
			padding: 0 12px;
			background: #007A5A;
			color: #fff;
			display: flex;
			align-items: center;
			font-size: 13px;
			line-height: 20px;
			font-weight: 600;
		}
	});
	let body = ui.body();
	ui!(retain &mut ui, body =>
		<div class="app">
			<div class="topbar">
				<div class="search">"Search Northwind"</div>
				<div class="me">
					"MK"
					<div class="presence online"></div>
				</div>
			</div>

			<div class="rail">
				<div class="tile tile-n" style:top={12.0}>"N"</div>
				<div class="tile tile-d" style:top={60.0}>"D"</div>
				<div class="tile tile-add" style:top={108.0}>"+"</div>
			</div>

			<div class="side">
				<div class="side-head">
					<span class="ws-name">"Northwind"</span>
					<div class="add-ws">"+"</div>
				</div>

				<div class="row" style:top={60.0}>"Threads"</div>
				<div class="row" style:top={88.0}>
					"Mentions & reactions"
					<div class="badge">"2"</div>
				</div>
				<div class="row" style:top={116.0}>"Drafts & sent"</div>

				<div class="label" style:top={160.0}>"Channels"</div>
				<div class="row ch" style:top={188.0}><span class="hash">"#"</span><span class="cname">"general"</span></div>
				<div class="row ch sel" style:top={216.0}><span class="hash">"#"</span><span class="cname">"design-system"</span></div>
				<div class="row ch unread" style:top={244.0}><span class="hash">"#"</span><span class="cname">"engineering"</span></div>
				<div class="row ch" style:top={272.0}><span class="hash">"#"</span><span class="cname">"launches"</span></div>
				<div class="row ch" style:top={300.0}><span class="hash">"#"</span><span class="cname">"random"</span></div>

				<div class="label" style:top={344.0}>"Direct messages"</div>
				<div class="row dm" style:top={372.0}>
					<div class="av20 bg-priya">"PR"<div class="presence online"></div></div>
					<span class="dm-name">"Priya Raman"</span>
				</div>
				<div class="row dm" style:top={400.0}>
					<div class="av20 bg-tomas">"TO"<div class="presence away"></div></div>
					<span class="dm-name">"Tomás Ortega"</span>
				</div>
				<div class="row dm unread" style:top={428.0}>
					<div class="av20 bg-lena">"LF"<div class="presence online"></div></div>
					<span class="dm-name">"Lena Fischer"</span>
					<div class="badge">"1"</div>
				</div>
				<div class="row dm" style:top={456.0}>
					<div class="av20 bg-mira">"MK"<div class="presence online"></div></div>
					<span class="dm-name">"Mira Kowalski"</span>
					<span class="you">"you"</span>
				</div>
			</div>

			<div class="main">
				<div class="chan-head">
					<span class="chan-title">"# design-system"</span>
					<div class="members">
						<div class="m-av bg-priya"></div>
						<div class="m-av bg-tomas"></div>
						<div class="m-av bg-lena"></div>
						<span class="m-count">"24"</span>
					</div>
				</div>

				<div class="tabs">
					<div class="tabs-in">
						<div class="tab on">"Messages"</div>
						<div class="tab">"Files"</div>
						<div class="tab">"Pins"</div>
					</div>
				</div>

				<div class="day">
					<div class="day-pill">"Today"</div>
				</div>

				<div class="msg" style:top={136.0}>
					<div class="av36 bg-priya">"PR"</div>
					<div class="col">
						<div class="meta"><span class="name">"Priya Raman"</span><span class="time">"10:02 AM"</span></div>
						<div class="text">"Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the Figma variables sync on each merge to main. Shout if anything looks off."</div>
						<div class="reacts">
							<div class="react mine"><span class="emoji e-amber"></span>"3"</div>
							<div class="react"><span class="emoji e-green"></span>"2"</div>
						</div>
					</div>
				</div>

				<div class="msg" style:top={248.0}>
					<div class="av36 bg-tomas">"TO"</div>
					<div class="col">
						<div class="meta"><span class="name">"Tomás Ortega"</span><span class="time">"10:14 AM"</span></div>
						<div class="text">"Ported the button and input specs to the new tokens. "<span class="mention">"@Priya Raman"</span>" can you check the focus states before Thursday?"</div>
						<div class="thread">
							<div class="av20 bg-priya">"PR"</div>
							<div class="av20 bg-lena">"LF"</div>
							<span class="replies">"3 replies"</span>
							<span class="last">"Last reply 12 minutes ago"</span>
						</div>
					</div>
				</div>

				<div class="newdiv">
					<div class="new-line"></div>
					<span class="new-label">"New"</span>
				</div>

				<div class="msg" style:top={372.0}>
					<div class="av36 bg-lena">"LF"</div>
					<div class="col">
						<div class="meta"><span class="name">"Lena Fischer"</span><span class="time">"10:31 AM"</span></div>
						<div class="text">"Uploaded the component audit for the dashboard:"</div>
						<div class="filecard">
							<div class="pdf-tile">"PDF"</div>
							<div class="file-info">
								<div class="fname">"dashboard-audit.pdf"</div>
								<div class="fsub">"PDF · 2.4 MB"</div>
							</div>
						</div>
						<div class="text cont">"Biggest gaps are empty states and the table density toggle."</div>
					</div>
				</div>

				<div class="msg" style:top={524.0}>
					<div class="av36 bg-mira">"MK"</div>
					<div class="col">
						<div class="meta"><span class="name">"Mira Kowalski"</span><span class="time">"10:40 AM"</span></div>
						<div class="text">"Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here."</div>
					</div>
				</div>

				<div class="composer">
					<div class="placeholder">"Message #design-system"</div>
					<div class="toolbar">
						<div class="plus">"+"</div>
						<span class="aa">"Aa"</span>
						<span class="at">"@"</span>
						<div class="send">"Send"</div>
					</div>
				</div>
			</div>
		</div>
	);
	Ok(ui)
}
