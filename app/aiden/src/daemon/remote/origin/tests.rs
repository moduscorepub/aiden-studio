use std::sync::Weak;

use tokio::io::AsyncReadExt as _;

use super::*;

/// A current-thread runtime.
fn runtime() -> tokio::runtime::Runtime {
	tokio::runtime::Builder::new_current_thread()
		.enable_all()
		.build()
		.expect("runtime")
}

/// The grant token in loopback address `loaded` of `origin`'s files.
fn token_of<'a>(origin: &Origin, loaded: &'a str) -> &'a str {
	let prefix = format!("http://127.0.0.1:{}/", origin.port);
	let rest = loaded.strip_prefix(&prefix).expect("the files server");
	rest.split('/').next().expect("a token")
}

/// A `file:` address loads from the files server under its folder's grant,
/// query and fragment kept; what the page reports there (itself, a page
/// beside it, one in a subfolder) maps back to the host's `file:` address,
/// and the same folder keeps its grant. A Windows drive keeps its letter;
/// anything else, a file on another server and (without forwarding)
/// `localhost` load as written.
#[test]
fn file_addresses_load_from_the_files_server_and_map_back() {
	let rt = runtime();
	let origin =
		Origin::start(rt.handle().clone(), Weak::new(), aiden_thread::Wake::Noop).expect("starts");
	let page = "file:///Users/me/My%20Report/index.html?tab=2#top";
	let loaded = origin.load(page, false).expect("mapped");
	let token = token_of(&origin, &loaded).to_owned();
	assert_eq!(loaded, format!("http://127.0.0.1:{}/{token}/index.html?tab=2#top", origin.port));
	assert_eq!(origin.shown(&loaded).as_deref(), Some(page));
	let beside = format!("http://127.0.0.1:{}/{token}/css/app.css", origin.port);
	assert_eq!(origin.shown(&beside).as_deref(), Some("file:///Users/me/My%20Report/css/app.css"));
	let again = origin
		.load("file://localhost/Users/me/My%20Report/other.html", false)
		.expect("mapped");
	assert_eq!(token_of(&origin, &again), token, "one grant per folder");
	let elsewhere = origin.load("file:///tmp/test.html", false).expect("mapped");
	assert_ne!(token_of(&origin, &elsewhere), token, "another folder, another grant");

	let windows = origin
		.load("file:///C:/Users/me/r.html", false)
		.expect("mapped");
	assert_eq!(origin.root(token_of(&origin, &windows)).as_deref(), Some("C:/Users/me/"));
	assert_eq!(origin.shown(&windows).as_deref(), Some("file:///C:/Users/me/r.html"));

	assert!(origin.serves("127.0.0.1", origin.port), "the page proxy reaches it here");
	assert!(!origin.serves("10.0.0.2", origin.port), "another machine's");

	assert_eq!(origin.load("file://server/share/x.html", false), None);
	assert_eq!(origin.load("https://example.com/", false), None);
	assert_eq!(origin.load("http://localhost:3000/", false), None, "not forwarding");
	assert_eq!(origin.shown("http://127.0.0.1:1/x"), None, "not its own");
	let unknown = format!("http://127.0.0.1:{}/0000/x.html", origin.port);
	assert_eq!(origin.shown(&unknown), None, "no such grant");
}

/// Only `http:` addresses on the loopback are forwarded, port 80 by
/// default and the path at least `/`.
#[test]
fn loopback_addresses_name_the_hosts_port() {
	let target = |url: &str| loopback_target(url);
	let named = |name: &str, port: u16, path: &str| Some((name.to_owned(), port, path.to_owned()));
	assert_eq!(target("http://localhost:8765/a?b"), named("localhost", 8765, "/a?b"));
	assert_eq!(target("http://127.0.0.1"), named("127.0.0.1", 80, "/"));
	assert_eq!(target("HTTP://[::1]:3000#x"), named("::1", 3000, "/#x"));
	assert_eq!(target("https://localhost:8443/"), None, "its certificate names the host");
	assert_eq!(target("http://example.com/"), None);
	assert_eq!(target("http://localhost:0/"), None);
}

/// The grant's folder, as [`Origin::root`] answers for `"tok"`.
fn root(token: &str) -> Option<String> {
	(token == "tok").then(|| String::from("/srv/site/"))
}

/// A request `line`, with `headers`, read as the files server reads it.
fn asked(line: &str, headers: &[&str]) -> Result<Asked, Status> {
	let mut head = format!("{line}\r\nHost: 127.0.0.1\r\n");
	for header in headers {
		head.push_str(header);
		head.push_str("\r\n");
	}
	head.push_str("\r\n");
	parse(head.as_bytes(), root)
}

/// A request names a file under its grant's folder: a folder its
/// `index.html`, escapes decoded, the query dropped; nothing climbs out of
/// the folder, an unknown grant reads nothing and only `GET` and `HEAD` are
/// served.
#[test]
fn requests_resolve_under_their_grants_folder_alone() {
	let path = |line| asked(line, &[]).map(|a| a.path);
	assert_eq!(path("GET /tok/index.html HTTP/1.1"), Ok("/srv/site/index.html".into()));
	assert_eq!(path("GET /tok/ HTTP/1.1"), Ok("/srv/site/index.html".into()));
	assert_eq!(path("GET /tok HTTP/1.1"), Ok("/srv/site/index.html".into()));
	assert_eq!(path("GET /tok/js/app.mjs?v=2 HTTP/1.1"), Ok("/srv/site/js/app.mjs".into()));
	assert_eq!(path("GET /tok/docs/ HTTP/1.1"), Ok("/srv/site/docs/index.html".into()));
	assert_eq!(path("GET /tok/my%20file.css HTTP/1.1"), Ok("/srv/site/my file.css".into()));
	assert_eq!(path("GET /tok/./a//b.png HTTP/1.1"), Ok("/srv/site/a/b.png".into()));
	assert_eq!(path("GET /tok/../secret HTTP/1.1"), Err(Status::Forbidden));
	assert_eq!(path("GET /tok/a/%2e%2e/%2E%2E/secret HTTP/1.1"), Err(Status::Forbidden));
	assert_eq!(path("GET /tok/..%2Fsecret HTTP/1.1"), Err(Status::Forbidden));
	assert_eq!(path("GET /tok/a%5C..%5Csecret HTTP/1.1"), Err(Status::Forbidden));
	assert_eq!(path("GET /other/index.html HTTP/1.1"), Err(Status::Forbidden));
	assert_eq!(path("POST /tok/index.html HTTP/1.1"), Err(Status::Method));
	assert_eq!(path("GET tok/index.html HTTP/1.1"), Err(Status::Bad));
}

/// A file answers with its media type by extension and its length; a
/// range asked for answers that part (`206`), a range past the end `416`,
/// and `HEAD` the whole file's head.
#[test]
fn responses_carry_the_files_type_length_and_range() {
	let module = asked("GET /tok/app.mjs HTTP/1.1", &[]).expect("asked");
	assert_eq!(module.hub_range(), 0..u64::MAX);
	let head = module.head(1234).expect("a head");
	assert!(head.starts_with("HTTP/1.1 200 OK\r\n"), "{head}");
	assert!(head.contains("Content-Type: text/javascript; charset=utf-8\r\n"), "{head}");
	assert!(head.contains("Content-Length: 1234\r\n"), "{head}");
	assert_eq!(content_type("/srv/site/index.HTML"), "text/html; charset=utf-8");
	assert_eq!(content_type("/srv/site/style.css"), "text/css; charset=utf-8");
	assert_eq!(content_type("/srv/site/model.wasm"), "application/wasm");
	assert_eq!(content_type("/srv/site/.hidden/README"), "application/octet-stream");

	let part = asked("GET /tok/v.mp4 HTTP/1.1", &["Range: bytes=10-19"]).expect("asked");
	assert_eq!(part.hub_range(), 10..20);
	let head = part.head(1234).expect("a head");
	assert!(head.starts_with("HTTP/1.1 206 Partial Content\r\n"), "{head}");
	assert!(head.contains("Content-Range: bytes 10-19/1234\r\n"), "{head}");
	assert!(head.contains("Content-Length: 10\r\n"), "{head}");
	let open = asked("GET /tok/v.mp4 HTTP/1.1", &["range: bytes=1000-"]).expect("asked");
	let head = open.head(1234).expect("a head");
	assert!(head.contains("Content-Range: bytes 1000-1233/1234\r\n"), "{head}");
	assert_eq!(open.head(10), Err(Status::Range(10)));
	let several = asked("GET /tok/v.mp4 HTTP/1.1", &["Range: bytes=0-1,5-6"]).expect("asked");
	assert_eq!(several.range, None, "answered whole");

	let peek = asked("HEAD /tok/v.mp4 HTTP/1.1", &["Range: bytes=10-19"]).expect("asked");
	assert_eq!(peek.hub_range(), 0..0, "no bytes but the size");
	let head = peek.head(1234).expect("a head");
	assert!(head.contains("Content-Length: 1234\r\n"), "{head}");
}

/// A forwarded port lets through a connection whose first request carries
/// the secret's cookie; one with another secret, or none, is refused, and
/// so is the gate address there: only the files server opens it.
#[test]
fn forwarded_ports_let_through_only_what_carries_the_secret() {
	let head = |line: &str, cookie: Option<&str>| {
		let cookie = cookie.map_or_else(String::new, |c| format!("Cookie: a=1; {c}\r\n"));
		format!("{line}\r\nHost: 127.0.0.1:9\r\n{cookie}\r\n").into_bytes()
	};
	let carries = |head: &[u8]| carries(head, "aiden-7", "s3cret");
	assert!(carries(&head("GET /api HTTP/1.1", Some("aiden-7=s3cret"))));
	assert!(!carries(&head("GET /api HTTP/1.1", Some("aiden-7=guess1"))));
	assert!(!carries(&head("GET /api HTTP/1.1", Some("aiden-8=s3cret"))));
	assert!(!carries(&head("GET /api HTTP/1.1", None)));
	assert!(!carries(&head("GET /.aiden-gate/s3cret/9/app HTTP/1.1", None)));
}

/// The page's server never sees the gate's cookie: it leaves the request,
/// the page's own cookies stay, and a `Cookie` header holding only it goes.
#[test]
fn forwarded_requests_drop_the_gate_cookie() {
	let mixed = b"GET / HTTP/1.1\r\nHost: 127.0.0.1:9\r\nCookie: a=1; aiden-7=s3cret; b=2\r\n\r\n";
	assert_eq!(
		uncookied(mixed, "aiden-7"),
		b"GET / HTTP/1.1\r\nHost: 127.0.0.1:9\r\nCookie: a=1; b=2\r\n\r\n".to_vec()
	);
	let alone = b"GET / HTTP/1.1\r\ncookie: aiden-7=s3cret\r\nAccept: */*\r\n\r\n";
	assert_eq!(uncookied(alone, "aiden-7"), b"GET / HTTP/1.1\r\nAccept: */*\r\n\r\n".to_vec());
}

/// A `localhost` address loads through the gate on the files server, never
/// on its forwarded port, where a web view sends a page's next load on a
/// connection already let through to the host; the gate sets the cookie
/// and sends the page on to its port (never to another site), and what the
/// web view reports at either maps back to the host's address. A gate
/// address with another secret, or of a port not forwarded, opens nothing.
#[test]
fn localhost_addresses_open_through_the_files_server() {
	let rt = runtime();
	let origin =
		Origin::start(rt.handle().clone(), Weak::new(), aiden_thread::Wake::Noop).expect("starts");
	let page = "http://localhost:8054/app?x=1#top";
	let loaded = origin.load(page, true).expect("forwarded");
	let local = origin.forwards.lock()[0].local;
	let secret = origin.secret.clone();
	assert_eq!(
		loaded,
		format!("http://127.0.0.1:{}{GATE}{secret}/{local}/app?x=1#top", origin.port)
	);
	assert_eq!(origin.load(page, true), Some(loaded.clone()), "one port per host port");
	assert_eq!(origin.shown(&loaded).as_deref(), Some(page));
	let there = format!("http://127.0.0.1:{local}/app?x=1#top");
	assert_eq!(origin.shown(&there).as_deref(), Some(page));

	let head =
		|target: &str| format!("GET {target} HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n").into_bytes();
	let answer = origin
		.opened(&head(&format!("{GATE}{secret}/{local}//evil.example/?x=1")))
		.expect("opened");
	assert!(answer.starts_with("HTTP/1.1 303 See Other\r\n"), "{answer}");
	let location = format!("Location: http://127.0.0.1:{local}/evil.example/?x=1\r\n");
	assert!(answer.contains(&location), "{answer}");
	let cookie = format!("Set-Cookie: {}={secret}; Path=/;", origin.cookie());
	assert!(answer.contains(&cookie), "{answer}");
	let root = origin
		.opened(&head(&format!("{GATE}{secret}/{local}")))
		.expect("opened");
	assert!(root.contains(&format!("Location: http://127.0.0.1:{local}/\r\n")), "{root}");
	let other = "0".repeat(secret.len());
	assert_eq!(origin.opened(&head(&format!("{GATE}{other}/{local}/app"))), None);
	assert_eq!(origin.opened(&head(&format!("{GATE}{secret}/1/app"))), None);
	assert_eq!(origin.opened(&head("/app")), None);
}

/// Reads `stream` to its end.
async fn answer(stream: &mut TcpStream) -> String {
	let mut read = Vec::new();
	stream.read_to_end(&mut read).await.expect("an answer");
	String::from_utf8(read).expect("text")
}

/// A page's request reaches the window as the file to read on the host and
/// the range; what the window hands back, piece by piece, is the response's
/// body, typed by extension. A file the hub cannot find is `404`, and a
/// file outside the grant is refused without asking the window.
#[test]
fn the_files_server_streams_what_the_window_reads_from_the_host() {
	let rt = runtime();
	rt.block_on(async {
		let origin =
			Origin::start(tokio::runtime::Handle::current(), Weak::new(), aiden_thread::Wake::Noop)
				.expect("starts");
		let loaded = origin
			.load("file:///home/me/report/index.html", false)
			.expect("mapped");
		let token = token_of(&origin, &loaded).to_owned();
		let port = origin.port;
		let request = move |path: &str| {
			let path = path.to_owned();
			async move {
				let mut stream = TcpStream::connect((Ipv4Addr::LOCALHOST, port))
					.await
					.expect("connects");
				let head = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\n\r\n");
				stream.write_all(head.as_bytes()).await.expect("asks");
				answer(&mut stream).await
			}
		};
		let window = async {
			let ask = origin.taken.recv_async().await.expect("an ask");
			assert_eq!(
				(ask.path.as_str(), ask.range.clone()),
				("/home/me/report/app.js", 0..u64::MAX)
			);
			assert!(
				ask.piece(bytes::Bytes::from_static(b"export const a "), 19, false),
				"the page reads"
			);
			assert!(ask.piece(bytes::Bytes::from_static(b"= 1;"), 19, true), "the page reads");
		};
		let missing = async {
			let ask = origin.taken.recv_async().await.expect("an ask");
			assert_eq!(ask.path, "/home/me/report/gone.png");
			ask.fail(wire::Error::NotFound);
		};
		let (script, ()) = tokio::join!(request(&format!("/{token}/app.js")), window);
		let (head, body) = script.split_once("\r\n\r\n").expect("a head");
		assert!(head.starts_with("HTTP/1.1 200 OK"), "{head}");
		assert!(head.contains("Content-Type: text/javascript; charset=utf-8"), "{head}");
		assert!(head.contains("Content-Length: 19"), "{head}");
		assert_eq!(body, "export const a = 1;");
		let (gone, ()) = tokio::join!(request(&format!("/{token}/gone.png")), missing);
		assert!(gone.starts_with("HTTP/1.1 404 "), "{gone}");
		let outside = request(&format!("/{token}/../../.ssh/id_ed25519")).await;
		assert!(outside.starts_with("HTTP/1.1 403 "), "{outside}");
		assert!(origin.taken.is_empty(), "nothing asked of the window");
	});
}
