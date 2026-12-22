use std::{
	fs,
	path::{Path, PathBuf},
	process,
	sync::atomic::{AtomicU32, Ordering},
	thread,
	time::{Duration, Instant},
};

use flume::{Receiver, TryRecvError};

use super::{Event, Kind, Pump, files, tree};

/// Latency of the watches under test.
const LATENCY: Duration = Duration::from_millis(50);
/// How long past the latency an event may take: a hang guard, as
/// `FSEvents` and a loaded run delay them.
const SLACK: Duration = Duration::from_secs(10);

/// A fresh directory under the temp dir as the OS spells it (on macOS
/// `/var/…`, a symbolic link to `/private/var/…`), removed on drop.
struct Scratch(PathBuf);

impl Scratch {
	fn new() -> Self {
		static NEXT: AtomicU32 = AtomicU32::new(0);
		let dir = std::env::temp_dir().join(format!(
			"aiden-watch-{}-{}",
			process::id(),
			NEXT.fetch_add(1, Ordering::Relaxed)
		));
		fs::create_dir_all(&dir).unwrap();
		Self(dir)
	}
}

impl Drop for Scratch {
	fn drop(&mut self) {
		let _ = fs::remove_dir_all(&self.0);
	}
}

/// The receiving end of the sink's batches, each with when it arrived.
type Batches = Receiver<(Instant, Vec<Event>)>;

/// A sink feeding a channel, with its receiving end.
fn channel() -> (impl FnMut(Vec<Event>) + Send, Batches) {
	let (send, receive) = flume::unbounded();
	(move |events: Vec<Event>| drop(send.send((Instant::now(), events))), receive)
}

/// Waits until `wanted` arrives (in any batch), failing after the latency
/// plus slack.
fn expect(events: &Batches, wanted: &Event) {
	let deadline = Instant::now() + LATENCY + SLACK;
	let mut seen = Vec::new();
	while let Some(left) = deadline.checked_duration_since(Instant::now()) {
		match events.recv_timeout(left) {
			Ok((_, batch)) => {
				if batch.contains(wanted) {
					return;
				}
				seen.extend(batch);
			},
			Err(_) => break,
		}
	}
	panic!("no {wanted:?}; saw {seen:?}");
}

/// Drops pending batches (setup noise).
fn settle(events: &Batches) {
	thread::sleep(LATENCY * 4);
	while events.try_recv().is_ok() {}
}

#[test]
fn file_watch_follows_writes_atomic_saves_and_removal() {
	let scratch = Scratch::new();
	let path = scratch.0.join("doc.txt");
	fs::write(&path, "one").unwrap();
	let (sink, events) = channel();
	let watch = files(LATENCY, sink).unwrap();
	watch.add(&path);
	settle(&events);

	fs::write(&path, "two, longer").unwrap();
	expect(&events, &Event::File(path.clone()));

	// An atomic save: a new file renamed over the watched one.
	let temp = scratch.0.join(".doc.txt.tmp");
	fs::write(&temp, "three").unwrap();
	fs::rename(&temp, &path).unwrap();
	expect(&events, &Event::File(path.clone()));
	settle(&events);
	// The watch follows the new file.
	fs::write(&path, "four, after the save").unwrap();
	expect(&events, &Event::File(path.clone()));

	fs::remove_file(&path).unwrap();
	expect(&events, &Event::Removed(path.clone()));
	fs::write(&path, "back").unwrap();
	expect(&events, &Event::File(path));
}

#[test]
fn tree_watch_reports_a_file_written_in_place() {
	use std::io::Write as _;

	let scratch = Scratch::new();
	let file = scratch.0.join("f.txt");
	fs::write(&file, "x").unwrap();
	let (sink, events) = channel();
	let watch = tree(&scratch.0, LATENCY, sink).unwrap();
	watch.add(&scratch.0);
	settle(&events);
	// Appending keeps every entry: only the content changes.
	fs::OpenOptions::new()
		.append(true)
		.open(&file)
		.unwrap()
		.write_all(b"y")
		.unwrap();
	expect(&events, &Event::Dir(scratch.0.clone()));
}

#[test]
fn dropped_watches_never_call_the_sink() {
	let scratch = Scratch::new();
	let file = scratch.0.join("f.txt");
	fs::write(&file, "x").unwrap();
	let (tree_sink, tree_events) = channel();
	let (file_sink, file_events) = channel();
	let tree_watch = tree(&scratch.0, LATENCY, tree_sink).unwrap();
	tree_watch.add(&scratch.0);
	let file_watch = files(LATENCY, file_sink).unwrap();
	file_watch.add(&file);
	drop(tree_watch);
	drop(file_watch);
	// What arrived before the drops is setup noise.
	while tree_events.try_recv().is_ok() {}
	while file_events.try_recv().is_ok() {}
	fs::write(&file, "changed").unwrap();
	fs::write(scratch.0.join("new.txt"), "x").unwrap();
	thread::sleep(LATENCY * 6);
	// Nothing arrived, and the sinks are gone (their senders dropped).
	assert!(matches!(tree_events.try_recv(), Err(TryRecvError::Disconnected)));
	assert!(matches!(file_events.try_recv(), Err(TryRecvError::Disconnected)));
}

#[test]
fn pump_dedupes_and_keeps_a_files_last_state() {
	let (sink, events) = channel();
	let (pump, feed) = Pump::start(LATENCY, sink).unwrap();
	let (dir, file) = (Path::new("/w/dir"), Path::new("/w/file"));
	// Under one lock: a stalled test can't split them across batches.
	feed.batch(|batch| {
		for _ in 0..1000 {
			batch.push(dir, Kind::Dir);
		}
		batch.push(file, Kind::File);
		batch.push(file, Kind::Removed);
		batch.push(dir, Kind::Rescan);
	});
	let (_, mut batch) = events.recv_timeout(LATENCY + SLACK).unwrap();
	batch.sort_by_key(|event| format!("{event:?}"));
	assert_eq!(batch, [
		Event::Dir(dir.into()),
		Event::Removed(file.into()),
		Event::Rescan(dir.into())
	]);
	drop(pump);
}
