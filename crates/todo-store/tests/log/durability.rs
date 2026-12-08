//! §4.3's mutation-time durability guard: under an open writer, an
//! out-of-band rename-replace (equal-length too, on Unix), an in-place
//! truncation or an external append is detected before the next append
//! writes a byte — `corrupt_store` with nothing written — and a reopen
//! reads what actually sits on the path.

use std::fs;
use std::io::Write;
use std::path::Path;

use tempfile::TempDir;
use todo_domain::{Epic, References, Status};
use todo_store::{Event, JsonlStore, Store, StoreError, to_bytes};

use super::fixtures::{at, epic_draft, line_offsets, lines, log_path, repo};

/// Creates the log at `path`, adds one epic, and answers the open store
/// plus the committed bytes it wrote.
fn seeded(path: &Path) -> (JsonlStore, Vec<u8>) {
    let mut store = JsonlStore::create_log(path, repo()).unwrap();
    store
        .add_epic(epic_draft("the original epic"), at("2026-12-01T00:00:00Z"))
        .unwrap();
    let bytes = fs::read(path).unwrap();
    (store, bytes)
}

/// A valid external log: the original bytes plus one `epic_add` line
/// built through the public [`Event`]/[`to_bytes`] API, so a reopen
/// replays both epics.
fn external_bytes(original: &[u8]) -> Vec<u8> {
    let epic = Epic {
        id: "camera:E2".parse().unwrap(),
        repo: "camera".parse().unwrap(),
        title: "the external epic".to_owned(),
        description: String::new(),
        status: Status::Open,
        references: References::new(),
    };
    let event = Event::EpicAdd {
        ts: at("2026-12-02T00:00:00Z"),
        epic,
    };
    let mut bytes = original.to_vec();
    bytes.extend_from_slice(&to_bytes(&event).unwrap());
    bytes.push(b'\n');
    bytes
}

/// The detail-only `corrupt_store` shape the guard answers: no offset, a
/// deterministic path-free detail.
fn guard_detail(error: &StoreError) -> &str {
    assert_eq!(error.code(), "corrupt_store");
    match error {
        StoreError::CorruptStore {
            offset: None,
            detail,
        } => {
            assert!(!detail.contains('/'), "a detail carries no path: {error}");
            detail
        }
        other => panic!("expected a detail-only corrupt_store, got {other:?}"),
    }
}

/// The rename branch's detail names the inode, never the length: the
/// equal-length test below depends on telling the two refusals apart.
#[cfg(unix)]
fn expect_replaced_refusal(error: &StoreError) {
    let detail = guard_detail(error);
    assert!(detail.contains("out of band"), "{error}");
    assert!(detail.contains("inode"), "{error}");
    assert!(!detail.contains("its length is"), "{error}");
}

/// The length branch's detail carries both lengths and never the inode.
fn expect_length_refusal(error: &StoreError) {
    let detail = guard_detail(error);
    assert!(detail.contains("out of band"), "{error}");
    assert!(detail.contains("its length is"), "{error}");
    assert!(!detail.contains("inode"), "{error}");
}

#[test]
fn a_rename_replacement_is_refused_before_any_append() {
    let dir = TempDir::new().unwrap();
    let path = log_path(&dir);
    let (mut store, original) = seeded(&path);
    // A hard link keeps the original inode readable after the rename, so
    // "the orphaned inode is unchanged" is an assertion rather than an
    // inference.
    let original_link = dir.path().join("original-inode.jsonl");
    fs::hard_link(&path, &original_link).unwrap();

    let replacement = external_bytes(&original);
    assert_ne!(replacement, original, "the replacement must differ");
    let replacement_path = dir.path().join("replacement.jsonl");
    fs::write(&replacement_path, &replacement).unwrap();
    fs::rename(&replacement_path, &path).unwrap();

    let error = store
        .add_epic(
            epic_draft("one after the replacement"),
            at("2026-12-03T00:00:00Z"),
        )
        .unwrap_err();
    // The longer replacement is refused by the inode check on Unix and by
    // the length check elsewhere; both are the same guard, distinct arms.
    #[cfg(unix)]
    expect_replaced_refusal(&error);
    #[cfg(not(unix))]
    expect_length_refusal(&error);

    assert_eq!(
        fs::read(&path).unwrap(),
        replacement,
        "the external bytes are untouched"
    );
    assert_eq!(
        fs::read(&original_link).unwrap(),
        original,
        "the orphaned inode's bytes are unchanged"
    );
}

#[test]
fn an_in_place_truncation_is_refused_before_any_append() {
    let dir = TempDir::new().unwrap();
    let path = log_path(&dir);
    let (mut store, original) = seeded(&path);
    // A shorter but valid log: the header and the seed alone, ending on a
    // line boundary, written through the same inode (O_TRUNC, no rename).
    let offsets = line_offsets(&original);
    let log_lines = lines(&original);
    let seed_end = offsets[1] + log_lines[1].len();
    let truncated = original[..seed_end].to_vec();
    fs::write(&path, &truncated).unwrap();

    let error = store
        .add_epic(
            epic_draft("one after the truncation"),
            at("2026-12-03T00:00:00Z"),
        )
        .unwrap_err();
    expect_length_refusal(&error);

    assert_eq!(
        fs::read(&path).unwrap(),
        truncated,
        "nothing was appended to the truncated log"
    );
}

/// The identity half on its own: the replacement is exactly the committed
/// length, so the length check cannot refuse it — only `dev`/`ino` can.
/// Stubbing `same_file` to `true` makes this test fail (the guard accepts
/// the append), which is the regression it exists to catch.
#[cfg(unix)]
#[test]
fn an_equal_length_replacement_is_refused_on_inode_identity() {
    let dir = TempDir::new().unwrap();
    let path = log_path(&dir);
    let (mut store, original) = seeded(&path);
    let original_link = dir.path().join("original-inode.jsonl");
    fs::hard_link(&path, &original_link).unwrap();

    // Same byte count, different bytes: the title's case changes. It
    // need not parse as a log — the guard refuses before any parsing.
    let text = String::from_utf8(original.clone()).unwrap();
    let replacement = text
        .replacen("the original epic", "the ORIGINAL epic", 1)
        .into_bytes();
    assert_eq!(replacement.len(), original.len(), "the lengths must match");
    assert_ne!(replacement, original, "the bytes must differ");

    let replacement_path = dir.path().join("equal-length.jsonl");
    fs::write(&replacement_path, &replacement).unwrap();
    fs::rename(&replacement_path, &path).unwrap();

    let error = store
        .add_epic(
            epic_draft("one after the equal-length replacement"),
            at("2026-12-03T00:00:00Z"),
        )
        .unwrap_err();
    expect_replaced_refusal(&error);

    assert_eq!(
        fs::read(&path).unwrap(),
        replacement,
        "the external bytes are untouched"
    );
    assert_eq!(
        fs::read(&original_link).unwrap(),
        original,
        "the orphaned inode's bytes are unchanged"
    );
}

/// The length half on its own, platform-neutral: an external append to
/// the same inode makes the path longer than the committed length, and
/// the guard writes nothing.
#[test]
fn an_external_append_is_refused_before_any_append() {
    let dir = TempDir::new().unwrap();
    let path = log_path(&dir);
    let (mut store, original) = seeded(&path);

    let mut external = original.clone();
    external.extend_from_slice(b"{\"kind\":\"external\",\"untorn\":");
    let appended = external[original.len()..].to_vec();
    {
        let mut file = fs::OpenOptions::new().append(true).open(&path).unwrap();
        file.write_all(&appended).unwrap();
        file.sync_all().unwrap();
    }
    assert_eq!(fs::read(&path).unwrap(), external);

    let error = store
        .add_epic(
            epic_draft("one after the external append"),
            at("2026-12-03T00:00:00Z"),
        )
        .unwrap_err();
    expect_length_refusal(&error);

    assert_eq!(
        fs::read(&path).unwrap(),
        external,
        "the guard appended nothing"
    );
}

#[test]
fn a_replaced_log_reopens_to_the_external_state() {
    let dir = TempDir::new().unwrap();
    let path = log_path(&dir);
    let (store, original) = seeded(&path);
    let replacement = external_bytes(&original);
    let replacement_path = dir.path().join("replacement.jsonl");
    fs::write(&replacement_path, &replacement).unwrap();
    fs::rename(&replacement_path, &path).unwrap();
    drop(store);

    let reopened = JsonlStore::open_log(&path).unwrap();
    assert_eq!(fs::read(&path).unwrap(), replacement);
    let titles: Vec<&str> = reopened
        .graph()
        .epics()
        .map(|epic| epic.title.as_str())
        .collect();
    assert_eq!(titles, vec!["the original epic", "the external epic"]);
}
