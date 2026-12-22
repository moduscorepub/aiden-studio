use crate::patch::{Diffstat, HunkHeader, LineKind, parse_patch, parse_patch_bytes};

#[test]
fn headers_cover_default_zero_and_section_ranges() {
	let h = HunkHeader::parse("@@ -3 +4,0 @@ function").unwrap();
	assert_eq!((h.old.start, h.old.count, h.new.start, h.new.count), (3, 1, 4, 0));
	assert_eq!(h.section, Some("function"));
	assert_eq!(h.to_string(), "@@ -3 +4,0 @@ function");
	assert!(HunkHeader::parse("@@ rename metadata @@").is_none());
	assert_eq!(Diffstat { added: 2, removed: 3 }.to_string(), "+2 −3");
}

#[test]
fn files_hunks_and_header_lookalikes() {
	let text = "diff --git a/src/a.rs b/src/a.rs\nindex 1..2 100644\n--- a/src/a.rs\n+++ \
	            b/src/a.rs\n@@ -1,2 +1 @@ fn main() {\n--- x\n a\n@@ -10 +10,2 @@\n x\n+y\n\\ No \
	            newline at end of file\n";
	let files = parse_patch(text);
	let file = &files[0];
	assert_eq!(file.path.as_deref(), Some(&b"src/a.rs"[..]));
	assert_eq!(file.hunks.len(), 2);
	assert_eq!(file.hunks[0].lines[0].text, b"-- x");
	assert_eq!(file.hunks[0].lines[0].kind, LineKind::Removed);
	assert_eq!(file.hunks[0].context(), b" fn main() {");
	assert!(file.hunks[1].lines[1].no_eol);
	assert_eq!(file.counts(), (1, 1));
}

#[test]
fn empty_context_binary_rename_and_non_utf8() {
	let text = b"diff --git a/a b/a\n@@ -3 +3,2 @@\n\n+caf\xe9\n@@ -9,0 +11 @@\n+y\ndiff --git a/old b/new\nrename from old\nrename to new\nBinary files a/old and b/new differ\n";
	let files = parse_patch_bytes(text);
	assert_eq!(files.len(), 2);
	assert_eq!(files[0].hunks[0].lines[0].text, b"");
	assert_eq!(files[0].hunks[0].lines[1].text, b"caf\xe9");
	assert_eq!(files[0].hunks[1].old_lines, 0);
	assert!(files[1].renames());
	assert!(files[1].binary);
	assert_eq!(files[1].path.as_deref(), Some(&b"new"[..]));
}

#[test]
fn plain_multifile_patch_keeps_header_lookalikes_in_hunks() {
	let text = "--- a/one\n+++ b/one\n@@ -1,2 +1,2 @@\n--- old\n+++ new\n keep\n--- a/two\n+++ \
	            b/two\n@@ -1 +1 @@\n-a\n+b\n";
	let files = parse_patch(text);
	assert_eq!(files.len(), 2);
	assert_eq!(files[0].path.as_deref(), Some(&b"one"[..]));
	assert_eq!(files[0].hunks[0].lines[0].text, b"-- old");
	assert_eq!(files[0].hunks[0].lines[1].text, b"++ new");
	assert_eq!(files[1].path.as_deref(), Some(&b"two"[..]));
}

#[test]
fn body_preserves_carriage_returns() {
	let files = parse_patch_bytes(b"--- a/f\r\n+++ b/f\r\n@@ -1 +1 @@\r\n-old\r\n+new\r\n");
	assert_eq!(files[0].hunks[0].lines[0].text, b"old\r");
	assert_eq!(files[0].hunks[0].lines[1].text, b"new\r");
}

#[test]
fn c_quoted_paths_decode_old_new_and_diff_header() {
	let files = parse_patch(
		"diff --git \"a/sp\\303\\251cial\" \"b/sp\\303\\251cial\"\n--- \"a/sp\\303\\251cial\"\n+++ \
		 \"b/sp\\303\\251cial\"\n@@ -1 +1 @@\n-a\n+b\n",
	);
	assert_eq!(files[0].path.as_deref(), Some("spécial".as_bytes()));
	let deleted = parse_patch("--- \"a/old\\040name\"\n+++ /dev/null\n@@ -1 +0,0 @@\n-a\n");
	assert_eq!(deleted[0].path.as_deref(), Some(&b"old name"[..]));
	let rename =
		parse_patch("diff --git a/old \"b/new\\040name\"\nrename from old\nrename to new name\n");
	assert_eq!(rename[0].path.as_deref(), Some(&b"new name"[..]));
}
