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
		body { margin: 0; }
		div, p, span, i, b { box-sizing: border-box; }
		.app { position: relative; width: 1280px; height: 800px; background: #fff; font-family: Geist; overflow: hidden; color: #1D1C1D; }
		.abs { position: absolute; }
		.topbar { position: absolute; left: 0; top: 0; width: 1280px; height: 44px; background: #2D1030; }
		.search { position: absolute; left: 360px; top: 8px; width: 560px; height: 28px; background: #4F2A52; border-radius: 6px; padding-left: 12px; font-size: 13px; line-height: 28px; color: #D5C7D6; }
		.me { position: absolute; left: 1240px; top: 8px; width: 28px; height: 28px; border-radius: 6px; background: #1D4ED8; color: #fff; font-size: 11px; line-height: 28px; font-weight: 700; text-align: center; }
		.rail { position: absolute; left: 0; top: 44px; width: 64px; height: 756px; background: #2D1030; }
		.tile { position: absolute; left: 14px; width: 36px; height: 36px; border-radius: 8px; text-align: center; font-size: 16px; line-height: 36px; font-weight: 700; }
		.t1 { top: 12px; background: #fff; color: #3D1640; }
		.t2 { top: 60px; background: #ECB22E; color: #2D1030; }
		.t3 { top: 108px; background: #4F2A52; color: #D5C7D6; font-size: 20px; font-weight: 400; }
		.side { position: absolute; left: 64px; top: 44px; width: 260px; height: 756px; background: #3D1640; border-right: 1px solid #5B2E5E; }
		.side-line { position: absolute; left: 0; right: 0; top: 51px; height: 1px; background: #5B2E5E; }
		.brand { position: absolute; left: 16px; top: 14px; font-size: 18px; line-height: 24px; font-weight: 700; color: #fff; }
		.plus { position: absolute; left: 215px; top: 12px; width: 28px; height: 28px; border-radius: 6px; background: #fff; color: #3D1640; font-size: 18px; line-height: 28px; font-weight: 600; text-align: center; }
		.row { position: absolute; left: 8px; width: 243px; height: 28px; display: flex; align-items: center; padding-left: 12px; font-size: 14px; line-height: 20px; color: #D5C7D6; white-space: nowrap; }
		.label { font-size: 13px; font-weight: 500; color: #A895AA; }
		.hash { display: inline-block; width: 16px; }
		.sel { background: #1264A3; border-radius: 6px; color: #fff; }
		.unread { color: #fff; font-weight: 700; }
		.badge { min-width: 18px; text-align: center; margin-left: auto; margin-right: 8px; height: 18px; border-radius: 9px; padding: 0 6px; background: #E01E5A; color: #fff; font-size: 12px; line-height: 18px; font-weight: 700; }
		.you { margin-left: 6px; font-size: 13px; line-height: 20px; color: #A895AA; font-weight: 400; }
		.av { position: relative; display: block; flex: none; color: #fff; font-weight: 700; text-align: center; }
		.pr { background: #0B7A75; }
		.to { background: #C2410C; }
		.lf { background: #9D174D; }
		.mk { background: #1D4ED8; }
		.av20 { width: 20px; height: 20px; border-radius: 4px; font-size: 9px; line-height: 20px; }
		.dm-av { margin-right: 8px; }
		.dot { position: absolute; left: 15px; top: 15px; width: 10px; height: 10px; border-radius: 5px; background: #3D1640; }
		.dot i { position: absolute; left: 2px; top: 2px; width: 6px; height: 6px; border-radius: 3px; background: #2BAC76; }
		.dot.away i { background: #A895AA; }
		.dot.night { background: #2D1030; left: 23px; top: 23px; }
		.main { position: absolute; left: 324px; top: 44px; width: 956px; height: 756px; background: #fff; }
		.hline { position: absolute; left: 0; width: 956px; height: 1px; background: #E8E8E8; }
		.chan { position: absolute; left: 20px; top: 14px; font-size: 18px; line-height: 24px; font-weight: 700; color: #1D1C1D; white-space: nowrap; }
		.members { position: absolute; right: 20px; top: 10px; height: 32px; border: 1px solid #DDDDDD; border-radius: 8px; padding: 0 10px 0 4px; display: flex; align-items: center; }
		.stack { position: relative; width: 60px; height: 24px; margin-right: 6px; }
		.stack i { position: absolute; top: 0; width: 24px; height: 24px; border-radius: 6px; border: 2px solid #fff; }
		.count { font-size: 13px; line-height: 20px; font-weight: 600; color: #616061; }
		.tabs { position: absolute; left: 20px; top: 52px; height: 36px; display: flex; gap: 24px; }
		.tab { position: relative; height: 36px; font-size: 13px; line-height: 36px; font-weight: 500; color: #616061; white-space: nowrap; }
		.tab.on { font-weight: 600; color: #1D1C1D; }
		.tab.on i { position: absolute; left: 0; right: 0; bottom: 0; height: 2px; background: #1D1C1D; }
		.day { position: absolute; left: 20px; top: 104px; width: 916px; height: 24px; }
		.day-line { position: absolute; left: 0; top: 12px; width: 916px; height: 1px; background: #E8E8E8; }
		.day-wrap { position: absolute; left: 0; top: 0; width: 916px; height: 24px; display: flex; justify-content: center; }
		.pill { height: 24px; border: 1px solid #DDDDDD; border-radius: 12px; padding: 0 12px; background: #fff; font-size: 12px; line-height: 22px; font-weight: 600; color: #1D1C1D; }
		.msg { position: absolute; left: 20px; width: 916px; }
		.msg .av36 { position: absolute; left: 0; top: 0; width: 36px; height: 36px; border-radius: 8px; font-size: 14px; line-height: 36px; }
		.col { position: absolute; left: 44px; top: 0; width: 872px; }
		.nameline { height: 22px; display: flex; align-items: baseline; white-space: nowrap; }
		.name { font-size: 15px; line-height: 22px; font-weight: 700; color: #1D1C1D; }
		.time { margin-left: 8px; font-size: 12px; line-height: 16px; color: #616061; }
		.text { margin: 0; font-size: 15px; line-height: 22px; color: #1D1C1D; }
		.mention { display: inline-block; padding: 0 2px; height: 20px; line-height: 20px; border-radius: 4px; background: #E8F5FA; color: #1264A3; font-weight: 500; }
		.reactions { display: flex; gap: 6px; margin-top: 6px; }
		.react { display: flex; align-items: center; height: 24px; border-radius: 12px; border: 1px solid #DDDDDD; background: #F4F4F4; padding: 0 8px 0 6px; font-size: 12px; line-height: 16px; font-weight: 600; color: #1D1C1D; }
		.react i { width: 14px; height: 14px; border-radius: 7px; margin-right: 4px; background: #2BAC76; }
		.react.mine { background: #E8F5FA; border-color: #1D9BD1; color: #1264A3; }
		.react.mine i { background: #ECB22E; }
		.thread { margin-top: 4px; height: 28px; display: flex; align-items: center; }
		.thread .av20 { margin-right: 4px; }
		.replies { margin-left: 4px; font-size: 13px; line-height: 20px; font-weight: 700; color: #1264A3; }
		.last { margin-left: 8px; font-size: 13px; line-height: 20px; color: #616061; }
		.newdiv { position: absolute; left: 20px; top: 340px; width: 916px; height: 16px; display: flex; }
		.new-line { flex: 1; height: 1px; margin-top: 8px; margin-right: 8px; background: #E01E5A; }
		.new-text { font-size: 12px; line-height: 16px; font-weight: 700; color: #E01E5A; }
		.card { margin-top: 6px; width: 360px; height: 60px; border: 1px solid #DDDDDD; border-radius: 8px; padding: 0 12px; display: flex; align-items: center; background: #fff; }
		.pdf { width: 36px; height: 36px; border-radius: 6px; background: #E01E5A; color: #fff; font-size: 10px; line-height: 36px; font-weight: 700; text-align: center; margin-right: 12px; }
		.fname { font-size: 14px; line-height: 20px; font-weight: 600; color: #1D1C1D; }
		.fmeta { font-size: 12px; line-height: 16px; color: #616061; }
		.cont { margin-top: 4px; }
		.composer { position: absolute; left: 20px; top: 640px; width: 916px; height: 96px; border: 1px solid #BBBABB; border-radius: 8px; background: #fff; }
		.ph { position: absolute; left: 11px; top: 11px; font-size: 14px; line-height: 20px; color: #8D8C8D; }
		.tool { position: absolute; left: 11px; bottom: 7px; height: 28px; display: flex; align-items: center; }
		.plus-c { width: 24px; height: 24px; border-radius: 12px; background: #F4F4F4; color: #616061; text-align: center; font-size: 16px; line-height: 24px; font-weight: 500; margin-right: 12px; }
		.aa { font-size: 13px; line-height: 20px; font-weight: 600; color: #616061; margin-right: 12px; }
		.at { font-size: 14px; line-height: 20px; font-weight: 500; color: #616061; }
		.send { position: absolute; right: 7px; bottom: 7px; height: 28px; border-radius: 6px; padding: 0 12px; background: #007A5A; color: #fff; font-size: 13px; line-height: 28px; font-weight: 600; }
	});
	let body = ui.body();
	ui!(retain &mut ui, body =>
		<div class="app">
			<div class="topbar">
				<div class="search">"Search Northwind"</div>
				<div class="me">"MK"<span class="dot night on"><i></i></span></div>
			</div>
			<div class="rail">
				<div class="tile t1">"N"</div>
				<div class="tile t2">"D"</div>
				<div class="tile t3">"+"</div>
			</div>
			<div class="side">
				<div class="brand">"Northwind"</div>
				<div class="plus">"+"</div>
				<div class="side-line"></div>
				<div class="row" style:top={60}>"Threads"</div>
				<div class="row" style:top={88}>"Mentions & reactions"<span class="badge">"2"</span></div>
				<div class="row" style:top={116}>"Drafts & sent"</div>
				<div class="row label" style:top={160}>"Channels"</div>
				<div class="row" style:top={188}><span class="hash">"#"</span>"general"</div>
				<div class="row sel" style:top={216}><span class="hash">"#"</span>"design-system"</div>
				<div class="row unread" style:top={244}><span class="hash">"#"</span>"engineering"</div>
				<div class="row" style:top={272}><span class="hash">"#"</span>"launches"</div>
				<div class="row" style:top={300}><span class="hash">"#"</span>"random"</div>
				<div class="row label" style:top={344}>"Direct messages"</div>
				<div class="row" style:top={372}><span class="av av20 dm-av pr">"PR"<span class="dot on"><i></i></span></span>"Priya Raman"</div>
				<div class="row" style:top={400}><span class="av av20 dm-av to">"TO"<span class="dot away"><i></i></span></span>"Tomás Ortega"</div>
				<div class="row unread" style:top={428}><span class="av av20 dm-av lf">"LF"<span class="dot on"><i></i></span></span>"Lena Fischer"<span class="badge">"1"</span></div>
				<div class="row" style:top={456}><span class="av av20 dm-av mk">"MK"<span class="dot on"><i></i></span></span>"Mira Kowalski"<span class="you">"you"</span></div>
			</div>
			<div class="main">
				<div class="chan">"# design-system"</div>
				<div class="members">
					<div class="stack"><i class="pr" style:left={0}></i><i class="to" style:left={18}></i><i class="lf" style:left={36}></i></div>
					<span class="count">"24"</span>
				</div>
				<div class="hline" style:top={51}></div>
				<div class="hline" style:top={87}></div>
				<div class="tabs">
					<div class="tab on">"Messages"<i></i></div>
					<div class="tab">"Files"</div>
					<div class="tab">"Pins"</div>
				</div>
				<div class="day">
					<div class="day-line"></div>
					<div class="day-wrap"><div class="pill">"Today"</div></div>
				</div>
				<div class="msg" style:top={136}>
					<div class="av av36 pr">"PR"</div>
					<div class="col">
						<div class="nameline"><span class="name">"Priya Raman"</span><span class="time">"10:02 AM"</span></div>
						<p class="text">"Morning! The new token pipeline is live on staging: every color, radius and spacing value now comes from one source, and the Figma variables sync on each merge to main. Shout if anything looks off."</p>
						<div class="reactions">
							<div class="react mine"><i></i>"3"</div>
							<div class="react"><i></i>"2"</div>
						</div>
					</div>
				</div>
				<div class="msg" style:top={248}>
					<div class="av av36 to">"TO"</div>
					<div class="col">
						<div class="nameline"><span class="name">"Tomás Ortega"</span><span class="time">"10:14 AM"</span></div>
						<p class="text">"Ported the button and input specs to the new tokens. "<span class="mention">"@Priya Raman"</span>" can you check the focus states before Thursday?"</p>
						<div class="thread">
							<span class="av av20 pr">"PR"</span><span class="av av20 lf">"LF"</span>
							<span class="replies">"3 replies"</span><span class="last">"Last reply 12 minutes ago"</span>
						</div>
					</div>
				</div>
				<div class="newdiv"><div class="new-line"></div><span class="new-text">"New"</span></div>
				<div class="msg" style:top={372}>
					<div class="av av36 lf">"LF"</div>
					<div class="col">
						<div class="nameline"><span class="name">"Lena Fischer"</span><span class="time">"10:31 AM"</span></div>
						<p class="text">"Uploaded the component audit for the dashboard:"</p>
						<div class="card">
							<div class="pdf">"PDF"</div>
							<div><div class="fname">"dashboard-audit.pdf"</div><div class="fmeta">"PDF · 2.4 MB"</div></div>
						</div>
						<p class="text cont">"Biggest gaps are empty states and the table density toggle."</p>
					</div>
				</div>
				<div class="msg" style:top={524}>
					<div class="av av36 mk">"MK"</div>
					<div class="col">
						<div class="nameline"><span class="name">"Mira Kowalski"</span><span class="time">"10:40 AM"</span></div>
						<p class="text">"Thanks both, I'll pair with Priya on focus rings tomorrow and post the before and after here."</p>
					</div>
				</div>
				<div class="composer">
					<div class="ph">"Message #design-system"</div>
					<div class="tool"><div class="plus-c">"+"</div><span class="aa">"Aa"</span><span class="at">"@"</span></div>
					<div class="send">"Send"</div>
				</div>
			</div>
		</div>
	);
	Ok(ui)
}
