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
		body {
			margin: 0;
		}

		* {
			box-sizing: border-box;
		}

		.app {
			position: relative;
			width: 1280px;
			height: 800px;
			overflow: hidden;
			background: #fff;
			font-family: Geist;
			color: #1D1C1D;
		}

		/* Avatars */
		.av {
			position: relative;
			display: flex;
			align-items: center;
			justify-content: center;
			flex: none;
			color: #fff;
			font-weight: 700;
		}
		.pr { background: #0B7A75; }
		.to { background: #C2410C; }
		.lf { background: #9D174D; }
		.mk { background: #1D4ED8; }

		.dot {
			position: absolute;
			right: -5px;
			bottom: -5px;
			width: 10px;
			height: 10px;
			border-radius: 5px;
			border: 2px solid #3D1640;
			background: #2BAC76;
		}
		.dot.away { background: #A895AA; }
		.dot.night { border-color: #2D1030; }

		/* Top bar */
		.top {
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
			padding-left: 12px;
			border-radius: 6px;
			background: #4F2A52;
			color: #D5C7D6;
			font-size: 13px;
			line-height: 28px;
		}
		.me {
			position: absolute;
			left: 1240px;
			top: 8px;
			width: 28px;
			height: 28px;
			border-radius: 6px;
			font-size: 11px;
			line-height: 16px;
		}

		/* Workspace rail */
		.rail {
			position: absolute;
			left: 0;
			top: 44px;
			width: 64px;
			height: 756px;
			background: #2D1030;
			padding: 12px 0 0 14px;
		}
		.ws {
			display: flex;
			align-items: center;
			justify-content: center;
			width: 36px;
			height: 36px;
			border-radius: 8px;
			margin-bottom: 12px;
			font-size: 16px;
			line-height: 20px;
			font-weight: 700;
		}
		.ws1 { background: #fff; color: #3D1640; }
		.ws2 { background: #ECB22E; color: #2D1030; }
		.ws3 {
			background: #4F2A52;
			color: #D5C7D6;
			font-size: 20px;
			line-height: 24px;
			font-weight: 400;
		}

		/* Channel sidebar */
		.side {
			position: absolute;
			left: 64px;
			top: 44px;
			width: 260px;
			height: 756px;
			background: #3D1640;
			border-right: 1px solid #5B2E5E;
			color: #D5C7D6;
		}
		.side-head {
			position: relative;
			height: 52px;
			border-bottom: 1px solid #5B2E5E;
			padding-left: 16px;
			display: flex;
			align-items: center;
			color: #fff;
			font-size: 18px;
			line-height: 24px;
			font-weight: 700;
		}
		.compose {
			position: absolute;
			left: 215px;
			top: 12px;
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
		.rows {
			padding: 8px 0 0 8px;
		}
		.row {
			position: relative;
			display: flex;
			align-items: center;
			width: 243px;
			height: 28px;
			padding-left: 12px;
			font-size: 14px;
			line-height: 20px;
		}
		.label {
			margin-top: 16px;
			color: #A895AA;
			font-size: 13px;
			font-weight: 500;
		}
		.hash {
			width: 16px;
		}
		.sel {
			background: #1264A3;
			border-radius: 6px;
			color: #fff;
		}
		.unread {
			color: #fff;
			font-weight: 700;
		}
		.badge {
			position: absolute;
			right: 8px;
			top: 5px;
			height: 18px;
			min-width: 18px;
			text-align: center;
			border-radius: 9px;
			padding: 1px 6px;
			background: #E01E5A;
			color: #fff;
			font-size: 12px;
			line-height: 16px;
			font-weight: 700;
		}
		.dm-av {
			width: 20px;
			height: 20px;
			border-radius: 4px;
			font-size: 9px;
			line-height: 12px;
			margin-right: 8px;
		}
		.you {
			margin-left: 6px;
			color: #A895AA;
			font-size: 13px;
		}

		/* Main area */
		.main {
			position: absolute;
			left: 324px;
			top: 44px;
			width: 956px;
			height: 756px;
			background: #fff;
		}
		.ch-head {
			position: relative;
			height: 52px;
			border-bottom: 1px solid #E8E8E8;
			padding: 0 20px;
			display: flex;
			align-items: center;
			justify-content: space-between;
		}
		.ch-name {
			font-size: 18px;
			line-height: 24px;
			font-weight: 700;
		}
		.members {
			display: flex;
			align-items: center;
			height: 32px;
			border: 1px solid #DDDDDD;
			border-radius: 8px;
			padding: 0 10px 0 4px;
			color: #616061;
			font-size: 13px;
			line-height: 20px;
			font-weight: 600;
		}
		.mem {
			width: 24px;
			height: 24px;
			border-radius: 6px;
			border: 2px solid #fff;
			flex: none;
		}
		.mem + .mem {
			margin-left: -6px;
		}
		.count {
			margin-left: 6px;
		}
		.tabs {
			position: relative;
			height: 36px;
			border-bottom: 1px solid #E8E8E8;
			padding-left: 20px;
			display: flex;
			gap: 24px;
			font-size: 13px;
			line-height: 20px;
			font-weight: 500;
			color: #616061;
		}
		.tab {
			position: relative;
			display: flex;
			align-items: center;
			height: 36px;
		}
		.tab.on {
			color: #1D1C1D;
			font-weight: 600;
		}
		.bar {
			position: absolute;
			left: 0;
			right: 0;
			bottom: 0;
			height: 2px;
			background: #1D1C1D;
		}

		.msgs {
			padding: 16px 20px 0 20px;
		}
		.day {
			position: relative;
			height: 24px;
			display: flex;
			justify-content: center;
		}
		.day-line {
			position: absolute;
			left: 0;
			right: 0;
			top: 11px;
			height: 1px;
			background: #E8E8E8;
		}
		.pill {
			position: relative;
			height: 24px;
			border: 1px solid #DDDDDD;
			border-radius: 12px;
			padding: 3px 12px;
			background: #fff;
			font-size: 12px;
			line-height: 16px;
			font-weight: 600;
		}
		.msg {
			display: flex;
			margin-top: 16px;
		}
		.msg.first {
			margin-top: 8px;
		}
		.msg-av {
			width: 36px;
			height: 36px;
			border-radius: 8px;
			font-size: 14px;
			line-height: 20px;
			margin-right: 8px;
		}
		.col {
			width: 872px;
		}
		.name-line {
			display: flex;
			align-items: baseline;
			height: 22px;
		}
		.name {
			font-size: 15px;
			line-height: 22px;
			font-weight: 700;
		}
		.time {
			margin-left: 8px;
			color: #616061;
			font-size: 12px;
			line-height: 16px;
		}
		.text {
			font-size: 15px;
			line-height: 22px;
		}
		.cont {
			margin: 4px 0 0 44px;
		}
		.mention {
			display: inline-block;
			height: 20px;
			padding: 0 2px;
			border-radius: 4px;
			background: #E8F5FA;
			color: #1264A3;
			font-weight: 500;
			line-height: 20px;
		}
		.reacts {
			display: flex;
			gap: 6px;
			margin-top: 6px;
		}
		.react {
			display: flex;
			align-items: center;
			height: 24px;
			border: 1px solid #F4F4F4;
			border-radius: 12px;
			padding: 0 8px 0 6px;
			background: #F4F4F4;
			font-size: 12px;
			line-height: 16px;
			font-weight: 600;
		}
		.react.mine {
			background: #E8F5FA;
			border-color: #1D9BD1;
			color: #1264A3;
		}
		.emoji {
			width: 14px;
			height: 14px;
			border-radius: 7px;
			margin-right: 4px;
			background: #2BAC76;
		}
		.mine .emoji {
			background: #ECB22E;
		}
		.thread {
			display: flex;
			align-items: center;
			height: 28px;
			margin-top: 4px;
			font-size: 13px;
			line-height: 20px;
		}
		.th-av {
			width: 20px;
			height: 20px;
			border-radius: 4px;
			font-size: 9px;
			line-height: 12px;
			margin-right: 4px;
		}
		.replies {
			margin-left: 4px;
			color: #1264A3;
			font-weight: 700;
		}
		.last {
			margin-left: 8px;
			color: #616061;
		}
		.new {
			display: flex;
			align-items: center;
			height: 16px;
			margin-top: 16px;
			color: #E01E5A;
			font-size: 12px;
			line-height: 16px;
			font-weight: 700;
		}
		.new-line {
			flex: 1;
			height: 1px;
			margin-right: 8px;
			background: #E01E5A;
		}
		.file {
			display: flex;
			align-items: center;
			width: 360px;
			height: 60px;
			margin-top: 6px;
			padding: 0 12px;
			border: 1px solid #DDDDDD;
			border-radius: 8px;
			background: #fff;
		}
		.pdf {
			display: flex;
			align-items: center;
			justify-content: center;
			width: 36px;
			height: 36px;
			border-radius: 6px;
			margin-right: 12px;
			background: #E01E5A;
			color: #fff;
			font-size: 10px;
			line-height: 12px;
			font-weight: 700;
		}
		.fname {
			font-size: 14px;
			line-height: 20px;
			font-weight: 600;
		}
		.fmeta {
			color: #616061;
			font-size: 12px;
			line-height: 16px;
		}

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
		.ph {
			position: absolute;
			left: 11px;
			top: 11px;
			color: #8D8C8D;
			font-size: 14px;
			line-height: 20px;
		}
		.tools {
			position: absolute;
			left: 11px;
			right: 7px;
			bottom: 7px;
			height: 28px;
			display: flex;
			align-items: center;
			gap: 12px;
			color: #616061;
		}
		.plus {
			display: flex;
			align-items: center;
			justify-content: center;
			width: 24px;
			height: 24px;
			border-radius: 12px;
			background: #F4F4F4;
			font-size: 16px;
			line-height: 20px;
			font-weight: 500;
		}
		.aa {
			font-size: 13px;
			line-height: 20px;
			font-weight: 600;
		}
		.at {
			font-size: 14px;
			line-height: 20px;
			font-weight: 500;
		}
		.send {
			margin-left: auto;
			height: 28px;
			padding: 4px 12px;
			border-radius: 6px;
			background: #007A5A;
			color: #fff;
			font-size: 13px;
			line-height: 20px;
			font-weight: 600;
		}
	});
	let body = ui.body();
	ui!(retain &mut ui, body =>
		<div class="app">
			<div class="top">
				<div class="search">"Search Northwind"</div>
				<div class="av mk me">"MK"<span class="dot night"></span></div>
			</div>
			<div class="rail">
				<div class="ws ws1">"N"</div>
				<div class="ws ws2">"D"</div>
				<div class="ws ws3">"+"</div>
			</div>
			<div class="side">
				<div class="side-head">"Northwind"<div class="compose">"+"</div></div>
				<div class="rows">
					<div class="row">"Threads"</div>
					<div class="row">"Mentions & reactions"<span class="badge">"2"</span></div>
					<div class="row">"Drafts & sent"</div>
					<div class="row label">"Channels"</div>
					<div class="row"><span class="hash">"#"</span>"general"</div>
					<div class="row sel"><span class="hash">"#"</span>"design-system"</div>
					<div class="row unread"><span class="hash">"#"</span>"engineering"</div>
					<div class="row"><span class="hash">"#"</span>"launches"</div>
					<div class="row"><span class="hash">"#"</span>"random"</div>
					<div class="row label">"Direct messages"</div>
					<div class="row"><div class="av pr dm-av">"PR"<span class="dot"></span></div>"Priya Raman"</div>
					<div class="row"><div class="av to dm-av">"TO"<span class="dot away"></span></div>"Tomás Ortega"</div>
					<div class="row unread"><div class="av lf dm-av">"LF"<span class="dot"></span></div>"Lena Fischer"<span class="badge">"1"</span></div>
					<div class="row"><div class="av mk dm-av">"MK"<span class="dot"></span></div>"Mira Kowalski"<span class="you">"you"</span></div>
				</div>
			</div>
			<div class="main">
				<div class="ch-head">
					<div class="ch-name">"# design-system"</div>
					<div class="members">
						<div class="mem pr"></div>
						<div class="mem to"></div>
						<div class="mem lf"></div>
						<span class="count">"24"</span>
					</div>
				</div>
				<div class="tabs">
					<div class="tab on">"Messages"<div class="bar"></div></div>
					<div class="tab">"Files"</div>
					<div class="tab">"Pins"</div>
				</div>
				<div class="msgs">
					<div class="day"><div class="day-line"></div><div class="pill">"Today"</div></div>
					<div class="msg first">
						<div class="av pr msg-av">"PR"</div>
						<div class="col">
							<div class="name-line"><span class="name">"Priya Raman"</span><span class="time">"10:02 AM"</span></div>
							<div class="text">"Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the Figma variables sync on each merge to main. Shout if anything looks off."</div>
							<div class="reacts">
								<div class="react mine"><span class="emoji"></span>"3"</div>
								<div class="react"><span class="emoji"></span>"2"</div>
							</div>
						</div>
					</div>
					<div class="msg">
						<div class="av to msg-av">"TO"</div>
						<div class="col">
							<div class="name-line"><span class="name">"Tomás Ortega"</span><span class="time">"10:14 AM"</span></div>
							<div class="text">"Ported the button and input specs to the new tokens. "<span class="mention">"@Priya Raman"</span>" can you check the focus states before Thursday?"</div>
							<div class="thread">
								<div class="av pr th-av">"PR"</div>
								<div class="av lf th-av">"LF"</div>
								<span class="replies">"3 replies"</span>
								<span class="last">"Last reply 12 minutes ago"</span>
							</div>
						</div>
					</div>
					<div class="new"><div class="new-line"></div>"New"</div>
					<div class="msg">
						<div class="av lf msg-av">"LF"</div>
						<div class="col">
							<div class="name-line"><span class="name">"Lena Fischer"</span><span class="time">"10:31 AM"</span></div>
							<div class="text">"Uploaded the component audit for the dashboard:"</div>
							<div class="file">
								<div class="pdf">"PDF"</div>
								<div>
									<div class="fname">"dashboard-audit.pdf"</div>
									<div class="fmeta">"PDF · 2.4 MB"</div>
								</div>
							</div>
						</div>
					</div>
					<div class="text cont">"Biggest gaps are empty states and the table density toggle."</div>
					<div class="msg">
						<div class="av mk msg-av">"MK"</div>
						<div class="col">
							<div class="name-line"><span class="name">"Mira Kowalski"</span><span class="time">"10:40 AM"</span></div>
							<div class="text">"Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here."</div>
						</div>
					</div>
				</div>
				<div class="composer">
					<div class="ph">"Message #design-system"</div>
					<div class="tools">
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
