use super::*;
use crate::library::testkit::Fixture;
use crate::settings::LibrarySettings;
use std::fs;

fn fixture(tag: &str) -> Fixture {
    let f = Fixture::new(tag);
    fs::create_dir_all(&f.dirs.data).unwrap();
    f
}
fn snapshot(f: &Fixture) -> Manifest {
    source(&f.dirs).unwrap().1
}
fn deliver(f: &Fixture, manifest: Manifest, decisions: Vec<Ack>) -> Option<Return> {
    guest::update(&f.dirs, &Offer { manifest: Some(manifest), decisions, ..Default::default() }, true).unwrap().edits.pop()
}
fn guest_save(f: &Fixture) -> Return {
    guest::update(&f.dirs, &Offer::default(), true).unwrap().edits.pop().unwrap()
}
fn stage(q: &mut Queue, v: &Vault, edit: Return) -> String {
    let id = identity("target", &edit.op.id);
    q.stage(v, "target", "work", edit, 1).unwrap();
    id
}
fn rows(q: &Queue, v: &Vault, pc: &Fixture) -> Value {
    q.rows(v, &snapshot(pc), true).unwrap()
}
fn read(f: &Fixture) -> String {
    fs::read_to_string(f.dirs.instructions_file("one")).unwrap()
}

/// The diff of an edit that runs nothing.
fn diff(key: &str, a: Option<&Content>, b: Option<&Content>, moved: bool) -> Result<Review> {
    host::diff(key, a, b, moved, &Default::default())
}

fn author() -> Proposal {
    Proposal { session: "session-1".into(), label: "Reviewer".into(), why: "Reason\nA\u{202e}B\u{0007}".into() }
}

fn write(key: &str, base: Option<&str>, path: &str, text: &str) -> tools::Change {
    tools::Change::parse(&json!({"key":key,"base":base,"action":"write","files":[{"path":path,"text":text}]})).unwrap()
}

#[test]
fn mcp_library_host_proposal_is_durable_and_reviewed_with_its_source_and_reason() {
    let pc = fixture("mcp-pc");
    pc.skill("demo", "original");
    let skill = pc.dirs.skills().join("demo");
    fs::write(skill.join("data"), [0, 255]).unwrap();
    fs::write(skill.join("remove"), "old").unwrap();
    let original = snapshot(&pc);
    let base = &original.hashes["skills/demo"];
    let change = tools::Change::parse(&json!({"key":"skills/demo","base":base,"action":"write","files":[
        {"path":"SKILL.md","text":"updated"},{"path":"remove","text":null}
    ]}))
    .unwrap();
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    let id = queue.stage_local(&vault, change.edit(&original, author()).unwrap()).unwrap().unwrap();
    queue.commit(&vault).unwrap();
    let mut queue = Queue::load(&vault).unwrap();
    assert_eq!(snapshot(&pc), original);
    let row = &rows(&queue, &vault, &pc)[0];
    assert_eq!(row["target"], "This PC");
    assert_eq!(row["session"], "Reviewer");
    assert_eq!(row["why"], r"Reason\u{a}A\u{202e}B\u{7}");
    assert!(queue.decide(&pc.dirs, &vault, &id, "no window view", true).is_err());
    queue.ask("Reviewer", &id, true, 1).unwrap();
    assert_eq!(snapshot(&pc), original);
    pc.skill("demo", "changed on This PC");
    let moved = snapshot(&pc);
    let error = write("skills/demo", Some(base), "SKILL.md", "old").edit(&moved, author()).unwrap_err();
    assert!(error.to_string().contains(&moved.hashes["skills/demo"]));
    let row = &rows(&queue, &vault, &pc)[0];
    assert_eq!(row["conflict"], true);
    assert!(queue.decide(&pc.dirs, &vault, &id, row["view"].as_str().unwrap(), true).unwrap());
    assert_eq!(fs::read(skill.join("data")).unwrap(), [0, 255]);
    assert!(!skill.join("remove").exists());
    assert_eq!(fs::read_to_string(skill.join("SKILL.md")).unwrap(), "updated");
    assert!(queue.acks.is_empty());

    let updated = snapshot(&pc);
    let change = tools::Change::parse(&json!({"key":"skills/demo","base":updated.hashes["skills/demo"],"action":"delete"})).unwrap();
    let id = queue.stage_local(&vault, change.edit(&updated, author()).unwrap()).unwrap().unwrap();
    assert!(skill.is_dir());
    let shown = rows(&queue, &vault, &pc);
    assert!(queue.decide(&pc.dirs, &vault, &id, shown[0]["view"].as_str().unwrap(), true).unwrap());
    assert!(!skill.exists());
}

#[test]
fn mcp_library_host_caps_pending_per_session_and_supersedes_one_item() {
    let pc = fixture("mcp-cap");
    let vault = Vault::open(&pc.dirs).unwrap();
    let current = snapshot(&pc);
    let mut queue = Queue::default();
    let stage = |queue: &mut Queue, n, text| {
        let change = write(&format!("skills/item-{n}"), None, "SKILL.md", text);
        queue.stage_local(&vault, change.edit(&current, author()).unwrap())
    };
    for n in 0..SESSION_PENDING {
        stage(&mut queue, n, "first").unwrap();
    }
    queue.commit(&vault).unwrap();
    let mut queue = Queue::load(&vault).unwrap();
    assert_eq!(stage(&mut queue, SESSION_PENDING, "extra").unwrap_err().to_string(), SESSION_LIMIT);
    stage(&mut queue, 0, "replacement").unwrap();
    assert_eq!(queue.pending.len(), SESSION_PENDING);
    assert!(queue.acks.is_empty());
    assert_eq!(snapshot(&pc), current);
}

#[test]
fn mcp_library_first_proposal_does_not_create_the_default_source_until_accept() {
    let mut pc = fixture("mcp-first");
    pc.dirs.root = pc.dirs.data.join("library");
    pc.dirs.is_default = true;
    let (_, current, _) = tools::read_source(&pc.dirs).unwrap();
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    let edit = write("skills/demo", None, "SKILL.md", "first").edit(&current, author()).unwrap();
    let id = queue.stage_local(&vault, edit).unwrap().unwrap();
    queue.pending.get_mut(&id).unwrap().first_source = true;
    let second =
        queue.stage_local(&vault, write("skills/next", None, "SKILL.md", "next").edit(&current, author()).unwrap()).unwrap().unwrap();
    queue.pending.get_mut(&second).unwrap().first_source = true;
    queue.commit(&vault).unwrap();
    assert!(!pc.dirs.root.exists());
    let listed = list(&pc.dirs, true, None).unwrap();
    let row = listed.as_array().unwrap().iter().find(|r| r["id"] == id).unwrap();
    assert_eq!(row["conflict"], false);
    assert!(queue.decide(&pc.dirs, &vault, &id, row["view"].as_str().unwrap(), true).unwrap());
    assert_eq!(rows(&queue, &vault, &pc)[0]["conflict"], false);
    assert_eq!(fs::read_to_string(pc.dirs.skills().join("demo/SKILL.md")).unwrap(), "first");
}

#[test]
fn mcp_library_environment_proposal_uses_the_working_copy_and_normal_exchange() {
    let pc = fixture("mcp-source");
    let guest = fixture("mcp-copy");
    pc.instructions("one", "original");
    let host = snapshot(&pc);
    deliver(&guest, host.clone(), vec![]);
    let key = "instructions/one.md";
    let base = &host.hashes[key];
    guest::propose(&guest.dirs, write(key, Some(base), "one.md", "proposed locally"), author()).unwrap();
    assert_eq!(read(&guest), "proposed locally");
    assert_eq!(read(&pc), "original");
    assert!(guest::pending_keys(&guest.dirs, &snapshot(&guest)).unwrap().contains(key));
    let edit = guest_save(&guest);
    assert_eq!(edit.op.attribution.as_ref().unwrap().reasons, [author()]);
    assert_eq!(edit.op.base, *base);
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    let id = stage(&mut queue, &vault, edit);
    let shown = rows(&queue, &vault, &pc);
    assert_eq!(shown[0]["target"], "work");
    assert_eq!(shown[0]["authors"][0]["session"], "Reviewer");
    assert!(!queue.decide(&pc.dirs, &vault, &id, shown[0]["view"].as_str().unwrap(), false).unwrap());
    let ack = queue.acks["target"][&id].clone();
    assert!(deliver(&guest, host, vec![ack]).is_none());
    assert_eq!(read(&guest), "original");
    guest.instructions("one", "a direct edit");
    assert_eq!(guest_save(&guest).op.attribution, None);
}

#[test]
fn mcp_library_environment_caps_pending_before_the_first_exchange() {
    let guest = fixture("mcp-offline");
    let propose = |n, text| guest::propose(&guest.dirs, write(&format!("skills/item-{n}"), None, "SKILL.md", text), author());
    for n in 0..SESSION_PENDING {
        propose(n, "first").unwrap();
    }
    assert_eq!(propose(SESSION_PENDING, "extra").unwrap_err().to_string(), SESSION_LIMIT);
    let current = snapshot(&guest);
    let pending = guest::pending_keys(&guest.dirs, &current).unwrap();
    assert_eq!(pending.len(), SESSION_PENDING);
    assert_eq!(current.items.len(), SESSION_PENDING);
    let offer = Offer { manifest: Some(Manifest::empty()), ..Default::default() };
    let receipt = guest::update(&guest.dirs, &offer, true).unwrap();
    assert_eq!(receipt.edits.len(), SESSION_PENDING);
    assert!(receipt.edits.iter().all(|edit| edit.op.attribution.as_ref().unwrap().reasons == [author()]));
}
#[test]
fn first_seed_preserves_existing_guest_content_and_reject_waits_for_matching_ack() {
    let pc = fixture("first-pc");
    pc.instructions("one", "original");
    let g = fixture("first-guest");
    g.instructions("one", "guest");
    let edit = deliver(&g, snapshot(&pc), vec![]).unwrap();
    assert_eq!(read(&g), "guest");
    assert_eq!(edit, guest_save(&g));
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let id = stage(&mut q, &v, edit.clone());
    let shown = rows(&q, &v, &pc);
    assert_eq!(shown[0]["conflict"], true);
    let view = shown[0]["view"].as_str().unwrap();
    assert!(!q.decide(&pc.dirs, &v, &id, view, false).unwrap());
    assert_eq!(read(&pc), "original");
    assert_eq!(read(&g), "guest");
    let ack = q.acks["target"][&id].clone();
    assert_eq!(v.blob(&ack.submitted).unwrap(), edit.bytes);
    let wrong = Ack { submitted: "b".repeat(64), ..ack.clone() };
    assert_eq!(deliver(&g, snapshot(&pc), vec![wrong]), Some(edit));
    assert!(deliver(&g, snapshot(&pc), vec![ack]).is_none());
    assert_eq!(read(&g), "original");
}

const DAY: Duration = Duration::from_millis(LOOK);

/// Makes everything kept there 400 days old.
fn age_archives(f: &Fixture) {
    for entry in fs::read_dir(f.dirs.data.join("library-conflicts")).unwrap().flatten() {
        let mut open = fs::File::options();
        #[cfg(windows)]
        {
            // FILE_WRITE_ATTRIBUTES, and FILE_FLAG_BACKUP_SEMANTICS for a folder.
            use std::os::windows::fs::OpenOptionsExt;
            open.access_mode(0x0100).custom_flags(0x0200_0000);
        }
        #[cfg(not(windows))]
        open.read(true);
        open.open(entry.path()).unwrap().set_modified(std::time::SystemTime::now() - 400 * DAY).unwrap();
    }
}

fn archives(f: &Fixture) -> Vec<String> {
    let names = fs::read_dir(f.dirs.data.join("library-conflicts")).unwrap().flatten().map(|e| e.file_name().into_string().unwrap());
    let mut names: Vec<_> = names.filter(|n| n.strip_suffix(".json").is_some_and(|s| hex(s, 64)) || n.starts_with("Review")).collect();
    names.sort();
    names
}

/// What a look a day from `days.start` to before `days.end` removes.
fn looks(expire: fn(&Vault, std::time::SystemTime) -> Result<Vec<String>>, vault: &Vault, days: std::ops::Range<u32>) -> Vec<String> {
    let start = std::time::UNIX_EPOCH + 20_000 * DAY;
    let mut gone: Vec<_> = days.flat_map(|day| expire(vault, start + day * DAY).unwrap()).collect();
    gone.sort();
    gone
}

/// Each side's kept versions go 30 days after their edit was decided, and
/// never while the edit waits, however long that is.
#[test]
fn kept_versions_go_thirty_days_after_their_edit_was_settled() {
    let pc = fixture("expiry-pc");
    pc.instructions("one", "original");
    let g = fixture("expiry-guest");
    deliver(&g, snapshot(&pc), vec![]);
    g.instructions("one", "guest");
    let edit = guest_save(&g);
    let (v, gv) = (Vault::open(&pc.dirs).unwrap(), Vault::open(&g.dirs).unwrap());
    let submitted = format!("{}.json", edit.op.submitted);
    let mut q = Queue::default();
    let id = stage(&mut q, &v, edit.clone());
    q.commit(&v).unwrap();
    // The same version was decided on once before.
    v.archive(edit.bytes.as_ref()).unwrap();
    age_archives(&g);
    age_archives(&pc);
    looks(guest::expire, &gv, 0..100);
    looks(expire, &v, 0..100);
    assert!(archives(&g).contains(&submitted) && archives(&pc).contains(&submitted), "the edit still waits");
    assert!(rows(&q, &v, &pc)[0]["conflict"].is_boolean(), "and can be read");

    // Decided on This PC, then heard of by the environment. Neither look may
    // lean on a file written anew there: a core can end before it.
    let view = Queue::view(&q.pending[&id], &snapshot(&pc));
    q.decide(&pc.dirs, &v, &id, &view, false).unwrap();
    q.commit(&v).unwrap();
    let ack = q.acks["target"][&id].clone();
    assert!(deliver(&g, snapshot(&pc), vec![ack]).is_none());
    age_archives(&g);
    age_archives(&pc);
    assert_eq!(looks(expire, &v, 100..131), Vec::<String>::new());
    assert!(!looks(guest::expire, &gv, 100..131).contains(&submitted));
    assert_eq!(looks(expire, &v, 131..132), std::slice::from_ref(&submitted));
    assert!(looks(guest::expire, &gv, 131..132).contains(&submitted));
    assert!(archives(&pc).is_empty() && archives(&g).is_empty());
    assert_eq!(read(&pc), "original");
    assert_eq!(read(&g), "original");
}

/// The base an environment's edit was made on may be kept there for weeks
/// already. Edited, sent and answered between two looks, none of which saw it
/// wait, it has its 30 days from the answer all the same.
#[test]
fn the_base_of_an_edit_answered_between_two_looks_has_its_thirty_days() {
    let pc = fixture("expiry-base-pc");
    pc.instructions("one", "original");
    let g = fixture("expiry-base-guest");
    deliver(&g, snapshot(&pc), vec![]);
    let gv = Vault::open(&g.dirs).unwrap();
    age_archives(&g);
    assert_eq!(looks(guest::expire, &gv, 0..25), Vec::<String>::new());

    g.instructions("one", "guest");
    let edit = guest_save(&g);
    let base = format!("{}.json", edit.op.base);
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let id = stage(&mut q, &v, edit);
    let view = Queue::view(&q.pending[&id], &snapshot(&pc));
    q.decide(&pc.dirs, &v, &id, &view, true).unwrap();
    let ack = q.acks["target"][&id].clone();
    assert!(deliver(&g, snapshot(&pc), vec![ack]).is_none());
    assert_eq!(read(&g), "guest");
    assert!(!looks(guest::expire, &gv, 25..56).contains(&base));
    assert!(looks(guest::expire, &gv, 56..57).contains(&base));
}

/// A batch folder of which something is gone already does not start over.
#[test]
fn a_partly_removed_batch_folder_goes_when_it_would_have() {
    let pc = fixture("expiry-part");
    let v = Vault::open(&pc.dirs).unwrap();
    let batch = "Review batch 2026-01-02 03-04-05";
    let dir = pc.dirs.data.join("library-conflicts").join(batch);
    fs::create_dir_all(dir.join("skills/a")).unwrap();
    fs::write(dir.join("Added files.txt"), "one").unwrap();
    age_archives(&pc);
    assert_eq!(looks(expire, &v, 0..31), Vec::<String>::new());
    fs::remove_file(dir.join("Added files.txt")).unwrap();
    assert_eq!(looks(expire, &v, 31..32), [batch]);
}

/// A write, a batch or a delivery cut short holds all that is kept, and once it
/// is finished, months on and first thing in a new core, the versions it
/// replaced have their 30 days from there. Nothing else in the folder is taken
/// for one of Luna's.
#[test]
fn a_settling_cut_short_gives_its_versions_thirty_days_once_it_is_done() {
    let unfinished = json!({"source":"s","key":"instructions/one.md","old":"","new":"","backup":""});
    for (journal, value) in [(INTENT, &unfinished), (BATCH, &json!({"edits":[]})), (INSTALL, &json!({"before":"","next":{}}))] {
        for looked_meanwhile in [true, false] {
            let pc = fixture("expiry-cut-short");
            pc.instructions("one", "original");
            let v = Vault::open(&pc.dirs).unwrap();
            let old = snapshot(&pc).items["instructions/one.md"].clone();
            let dir = pc.dirs.data.join("library-conflicts");
            // This version was replaced once before, and has 20 days behind it.
            v.archive(Some(&old)).unwrap();
            age_archives(&pc);
            assert_eq!(looks(expire, &v, 0..21), Vec::<String>::new());

            v.archive(Some(&old)).unwrap();
            let batches = ["Review batch 2026-01-02 03-04-05", "Review batch 2026-01-02 03-04-05 (2)"];
            let theirs = ["Review batch 2026-01-02 03-04-05 - Copy", "Review batch mine", "notes"];
            for name in batches.iter().chain(&theirs) {
                fs::create_dir_all(dir.join(name).join("skills/a")).unwrap();
                fs::write(dir.join(name).join("skills/a/SKILL.md"), "previous").unwrap();
            }
            v.put(journal, value).unwrap();
            if looked_meanwhile {
                assert_eq!(looks(expire, &v, 21..100), Vec::<String>::new(), "{journal}");
            }
            v.put(journal, &None::<Value>).unwrap();
            assert_eq!(looks(expire, &v, 100..131), Vec::<String>::new(), "{journal}, looked meanwhile: {looked_meanwhile}");
            let mut all = vec![batches[0].to_owned(), batches[1].to_owned(), format!("{}.json", hash(&old))];
            all.sort();
            assert_eq!(looks(expire, &v, 131..132), all, "{journal}");
            assert!(theirs.iter().all(|name| dir.join(name).join("skills/a/SKILL.md").exists()));
        }
    }
}

/// The clock put forward by months, or far behind at the first look, removes
/// nothing before its 30 days, and neither does a record that makes no sense.
#[test]
fn a_clock_that_was_set_and_a_damaged_record_cost_no_kept_version() {
    let pc = fixture("expiry-clock");
    pc.instructions("one", "original");
    let v = Vault::open(&pc.dirs).unwrap();
    v.archive(snapshot(&pc).items.get("instructions/one.md")).unwrap();
    let none = Vec::<String>::new();
    assert_eq!(looks(expire, &v, 1000..1010), none);
    assert_eq!(looks(expire, &v, 5000..5001), none, "forward");
    assert_eq!(looks(expire, &v, 1010..1030), none, "and right again");
    assert_eq!(looks(expire, &v, 1030..1040).len(), 1);

    v.archive(snapshot(&pc).items.get("instructions/one.md")).unwrap();
    expire(&v, std::time::UNIX_EPOCH).unwrap();
    assert_eq!(looks(expire, &v, 2000..2030), none, "behind at the first look");

    let record = pc.dirs.data.join("library-conflicts").join(EXPIRY);
    let name = archives(&pc).remove(0);
    let written = serde_json::from_slice::<Value>(&fs::read(&record).unwrap()).unwrap()["entries"][&name]["written"].clone();
    for damaged in [
        "{".to_owned(),
        "18446744073709551615".to_owned(),
        json!({"looked":0,"entries":{&name:{"written":written,"kept":u64::MAX}}}).to_string(),
        json!({"looked":u64::MAX,"entries":{&name:{"written":u64::MAX,"kept":0}}}).to_string(),
    ] {
        fs::write(&record, &damaged).unwrap();
        assert_eq!(looks(expire, &v, 2030..2061), none, "{damaged}");
    }
    assert_eq!(looks(expire, &v, 2061..2062), [name], "and it still goes in the end");
}

/// One entry another program holds costs only itself its turn: the rest go,
/// and it goes once it is let go of.
#[cfg(windows)]
#[test]
fn an_archive_held_open_holds_up_no_other() {
    use std::os::windows::fs::OpenOptionsExt;
    let pc = fixture("expiry-held");
    pc.instructions("one", "original");
    pc.instructions("two", "other");
    let v = Vault::open(&pc.dirs).unwrap();
    for content in snapshot(&pc).items.values() {
        v.archive(Some(content)).unwrap();
    }
    let all = archives(&pc);
    assert_eq!(all.len(), 2);
    assert_eq!(looks(expire, &v, 0..31), Vec::<String>::new());
    // Shared with nobody it cannot even be read, shared for reading not removed.
    let held =
        |share: u32| fs::File::options().read(true).share_mode(share).open(pc.dirs.data.join("library-conflicts").join(&all[0])).unwrap();
    let unreadable = held(0);
    assert_eq!(looks(expire, &v, 31..32), all[1..]);
    drop(unreadable);
    let undeletable = held(1);
    assert_eq!(looks(expire, &v, 32..33), Vec::<String>::new(), "one that could not be removed is not said to be gone");
    drop(undeletable);
    assert_eq!(looks(expire, &v, 33..34), all[..1]);
}

/// The sweep itself, on the folder the settings name: what pty/probe.rs calls.
#[test]
fn the_sweep_looks_at_what_is_kept_for_the_library() {
    let pc = fixture("expiry-sweep");
    pc.instructions("one", "original");
    let v = Vault::open(&pc.dirs).unwrap();
    v.archive(snapshot(&pc).items.get("instructions/one.md")).unwrap();
    let start = std::time::UNIX_EPOCH + 20_000 * DAY;
    let gone: usize = (0..32).map(|day| expire_in(&pc.dirs, start + day * DAY).unwrap().len()).sum();
    assert_eq!((gone, archives(&pc)), (1, Vec::new()));
}

#[test]
fn proposed_addition_cannot_be_paired_with_a_same_content_deletion() {
    let pc = fixture("proposal-rename-pc");
    let guest = fixture("proposal-rename-guest");
    pc.skill("old", "same");
    let bytes = fs::read_to_string(pc.dirs.skills().join("old/SKILL.md")).unwrap();
    deliver(&guest, snapshot(&pc), vec![]);
    fs::remove_dir_all(guest.dirs.skills().join("old")).unwrap();
    guest::propose(&guest.dirs, write("skills/new", None, "SKILL.md", &bytes), author()).unwrap();

    let receipt = guest::update(&guest.dirs, &Offer::default(), true).unwrap();
    assert_eq!(receipt.edits.len(), 2);
    assert!(receipt.edits.iter().all(|edit| edit.op.from.is_none()));
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    let mut addition = None;
    for edit in receipt.edits {
        let new = edit.op.key == "skills/new";
        let id = stage(&mut queue, &vault, edit);
        if new {
            addition = Some(id);
        }
    }
    let id = addition.unwrap();
    let view = Queue::view(&queue.pending[&id], &snapshot(&pc));
    assert!(queue.decide(&pc.dirs, &vault, &id, &view, true).unwrap());
    let acks = queue.acks["target"].values().cloned().collect();
    let receipt =
        guest::update(&guest.dirs, &Offer { manifest: Some(snapshot(&pc)), decisions: acks, ..Default::default() }, true).unwrap();
    assert_eq!(receipt.edits.len(), 1);
    assert_eq!(receipt.edits[0].op.key, "skills/old");
    assert_eq!(fs::read_to_string(guest.dirs.skills().join("new/SKILL.md")).unwrap(), bytes);
}

#[test]
fn guest_patch_keeps_local_files_and_reports_partial_writes() {
    let pc = fixture("patch-pc");
    let guest = fixture("patch-guest");
    pc.skill("demo", "before");
    fs::write(pc.dirs.skills().join("demo/script"), "old script").unwrap();
    let host = snapshot(&pc);
    deliver(&guest, host.clone(), vec![]);
    let skill = guest.dirs.skills().join("demo");
    fs::create_dir(skill.join(".git")).unwrap();
    fs::create_dir(skill.join("empty")).unwrap();
    fs::write(skill.join(".git/config"), "local metadata").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(skill.join("script"), fs::Permissions::from_mode(0o751)).unwrap();
    }
    let key = "skills/demo";
    guest::propose(&guest.dirs, write(key, Some(&host.hashes[key]), "script", "new script"), author()).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(skill.join("script")).unwrap().permissions().mode() & 0o777, 0o751);
    }
    let base = snapshot(&guest).hashes[key].clone();
    let changes = tools::Change::parse(&json!({"key":key,"base":base,"action":"write","files":[
        {"path":"SKILL.md","text":"saved first"},{"path":"script","text":"failed"}
    ]}))
    .unwrap();
    FAIL_PATCH.set(Some(1));
    assert!(guest::propose(&guest.dirs, changes, author()).unwrap_err().to_string().contains("next scan"));
    let partial = guest_save(&guest);
    assert_eq!(partial.bytes.unwrap().0["script"], STANDARD.encode("new script"));
    assert_eq!(fs::read_to_string(skill.join("SKILL.md")).unwrap(), "saved first");
    let base = snapshot(&guest).hashes[key].clone();
    let delete = tools::Change::parse(&json!({"key":key,"base":base,"action":"delete"})).unwrap();
    assert!(guest::propose(&guest.dirs, delete, author()).unwrap().0);
    let deletion = guest_save(&guest);
    assert!(deletion.bytes.is_none());
    assert!(skill.join("empty").is_dir());
    assert_eq!(fs::read_to_string(skill.join(".git/config")).unwrap(), "local metadata");
}

#[test]
fn environment_text_is_only_offered_to_peers_that_recognize_it() {
    let pc = fixture("environment-text");
    let originals = pc.dirs.root.join(ENVIRONMENT_TEXT_KEY);
    fs::create_dir_all(&originals).unwrap();
    fs::write(originals.join("TEXT.md"), "Environment override").unwrap();
    let manifest = snapshot(&pc);
    assert!(manifest.clone().for_peer(true).items.contains_key(ENVIRONMENT_TEXT_KEY));
    let legacy = manifest.for_peer(false);
    assert!(!legacy.items.contains_key(ENVIRONMENT_TEXT_KEY));
    assert!(!legacy.hashes.contains_key(ENVIRONMENT_TEXT_KEY));
    legacy.validate().unwrap();
}

#[test]
fn legacy_host_leaves_the_environment_override_and_still_syncs_other_items() {
    let pc = fixture("legacy-environment-pc");
    let guest = fixture("legacy-environment-guest");
    let originals = pc.dirs.root.join(ENVIRONMENT_TEXT_KEY);
    fs::create_dir_all(&originals).unwrap();
    fs::write(originals.join("TEXT.md"), "Environment override").unwrap();
    assert!(deliver(&guest, snapshot(&pc), vec![]).is_none());
    pc.instructions("notes", "A legacy host can still edit this.");
    let legacy = snapshot(&pc).for_peer(false);
    let revision = legacy.revision();
    let offer = Offer { manifest: Some(legacy), ..Default::default() };
    let receipt = guest::update(&guest.dirs, &offer, false).unwrap();
    assert_eq!(receipt.revision, revision);
    let override_path = guest.dirs.root.join(ENVIRONMENT_TEXT_KEY).join("TEXT.md");
    assert_eq!(fs::read_to_string(&override_path).unwrap(), "Environment override");
    assert_eq!(fs::read_to_string(guest.dirs.instructions_file("notes")).unwrap(), "A legacy host can still edit this.");
    fs::write(&override_path, "Environment edit").unwrap();
    assert_eq!(guest_save(&guest).op.key, ENVIRONMENT_TEXT_KEY);
    let receipt = guest::update(&guest.dirs, &offer, false).unwrap();
    assert!(receipt.edits.is_empty());
    assert_eq!(receipt.outstanding, 0);
    assert_eq!(fs::read_to_string(&override_path).unwrap(), "Environment edit");
    assert_eq!(guest_save(&guest).op.key, ENVIRONMENT_TEXT_KEY);
}

#[test]
fn an_interrupted_environment_install_leaves_the_legacy_intent_free() {
    let f = fixture("environment-install-intent");
    let dir = f.dirs.root.join(ENVIRONMENT_TEXT_KEY);
    fs::create_dir_all(&dir).unwrap();
    let path = dir.join("TEXT.md");
    fs::write(&path, "Old environment text").unwrap();
    let (root, previous) = source(&f.dirs).unwrap();
    let vault = Vault::open(&f.dirs).unwrap();
    let replacement = Content(BTreeMap::from([(String::new(), STANDARD.encode("New environment text"))]));
    FAIL_PUBLISH.set(Some(0));
    let error = replace(&f.dirs, &root, &vault, ENVIRONMENT_TEXT_KEY, None, &previous.hashes[ENVIRONMENT_TEXT_KEY], Some(&replacement))
        .unwrap_err();
    assert_eq!(error.to_string(), "Injected publish failure");
    assert!(!path.exists(), "publication failed after the previous text moved aside");
    assert!(vault.get::<Option<Value>>("install.json").unwrap().is_none());
    assert!(vault.get::<Option<Value>>("install-environment.json").unwrap().is_some());

    recover(&f.dirs, &root, &vault).unwrap();
    assert_eq!(snapshot(&f).items[ENVIRONMENT_TEXT_KEY], replacement);
    assert!(vault.get::<Option<Value>>("install-environment.json").unwrap().is_none());
}

#[test]
fn guest_system_delete_keeps_local_files_and_can_be_proposed_again() {
    let pc = fixture("system-patch-pc");
    let guest = fixture("system-patch-guest");
    let key = "system/role-lead";
    let originals = pc.dirs.root.join(key);
    fs::create_dir_all(&originals).unwrap();
    fs::write(originals.join("TEXT.md"), "previous override").unwrap();
    let host = snapshot(&pc);
    assert!(deliver(&guest, host.clone(), vec![]).is_none());
    let local = guest.dirs.root.join(key);
    fs::write(local.join("notes"), "local metadata").unwrap();

    let delete = tools::Change::parse(&json!({"key":key,"base":host.hashes[key],"action":"delete"})).unwrap();
    assert_eq!(guest::propose(&guest.dirs, delete, author()).unwrap(), (true, false));
    let edit = guest_save(&guest);
    assert!(edit.bytes.is_none());
    let ack = Ack { id: edit.op.id.clone(), submitted: edit.op.submitted.clone() };
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    let id = stage(&mut queue, &vault, edit);
    let view = rows(&queue, &vault, &pc)[0]["view"].as_str().unwrap().to_owned();
    assert!(queue.decide(&pc.dirs, &vault, &id, &view, true).unwrap());
    let host = snapshot(&pc);
    assert!(!host.hashes.contains_key(key) && !host.excluded(key));
    assert!(deliver(&guest, host, vec![ack]).is_none());
    assert_eq!(fs::read_to_string(local.join("notes")).unwrap(), "local metadata");
    assert!(!local.join("TEXT.md").exists());

    guest::propose(&guest.dirs, write(key, None, "TEXT.md", "another override"), author()).unwrap();
    assert_eq!(guest_save(&guest).bytes.unwrap().0[""], STANDARD.encode("another override"));
    assert_eq!(fs::read_to_string(local.join("notes")).unwrap(), "local metadata");
}

#[test]
fn guest_review_keeps_each_author_and_direct_edits() {
    let pc = fixture("authors-pc");
    let guest = fixture("authors-guest");
    let key = "instructions/one.md";
    pc.instructions("one", "original");
    deliver(&guest, snapshot(&pc), vec![]);
    guest.instructions("one", "direct");
    for i in 0..=REASONS_PER_ITEM {
        let base = snapshot(&guest).hashes[key].clone();
        let by = Proposal { session: format!("session-{i}"), label: format!("Reviewer {i}"), why: format!("Reason {i}") };
        guest::propose(&guest.dirs, write(key, Some(&base), "one.md", &format!("changed {i}")), by).unwrap();
    }
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    stage(&mut queue, &vault, guest_save(&guest));
    let reply = rows(&queue, &vault, &pc);
    assert_eq!(reply[0]["authors"].as_array().unwrap().len(), REASONS_PER_ITEM);
    assert_eq!(reply[0]["authors"][0]["why"], "Reason 0");
    assert_eq!(reply[0]["moreAuthors"], 1);
    assert_eq!(reply[0]["directEdits"], true);
}

#[test]
fn returning_to_base_withdraws_review_without_spending_replay_history() {
    let pc = fixture("revert-pc");
    let guest = fixture("revert-guest");
    let key = "instructions/one.md";
    pc.instructions("one", "original");
    let host = snapshot(&pc);
    deliver(&guest, host.clone(), vec![]);
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    for text in ["first", "superseded", "original"] {
        let base = snapshot(&guest).hashes[key].clone();
        guest::propose(&guest.dirs, write(key, Some(&base), "one.md", text), author()).unwrap();
        stage(&mut queue, &vault, guest_save(&guest));
    }
    assert!(queue.pending.is_empty());
    let acks: Vec<_> = queue.acks["target"].values().cloned().collect();
    assert!(deliver(&guest, host.clone(), acks.clone()).is_none());
    queue.acknowledged("target", &acks);
    assert!(queue.recent.is_empty());

    let change = write(key, Some(&host.hashes[key]), "one.md", "local suggestion");
    queue.stage_local(&vault, change.edit(&host, author()).unwrap()).unwrap().unwrap();
    let restore = write(key, Some(&host.hashes[key]), "one.md", "original");
    assert!(queue.stage_local(&vault, restore.edit(&host, author()).unwrap()).unwrap().is_none());
    assert!(queue.pending.is_empty() && queue.recent.is_empty());
}

#[test]
fn hostile_guest_cannot_exhaust_the_inbox_or_attach_reasons_to_unloaded_rows() {
    let pc = fixture("hostile-inbox");
    let vault = Vault::open(&pc.dirs).unwrap();
    let current = snapshot(&pc);
    let mut queue = Queue::default();
    let edit = |i, anonymous: bool| {
        let mut edit = write(&format!("skills/item-{i}"), None, "SKILL.md", "text").edit(&current, author()).unwrap();
        edit.op.proposal = None;
        edit.op.attribution = Some(Attribution {
            reasons: (0..REASONS_PER_ITEM)
                .map(|p| Proposal {
                    session: if anonymous { format!("session-{i}-{p}") } else { format!("known-{p}") },
                    label: "🦀".repeat(120),
                    why: "\u{0007}".repeat(500),
                })
                .collect(),
            ..Default::default()
        });
        edit
    };
    for i in 0..SESSION_PENDING {
        queue.stage(&vault, "hostile", "hostile", edit(i, false), 0).unwrap();
    }
    assert_eq!(queue.stage(&vault, "hostile", "hostile", edit(SESSION_PENDING, false), 0).unwrap_err().to_string(), SESSION_LIMIT);
    let i = (SESSION_PENDING..MAX_ITEMS).find(|&i| queue.stage(&vault, "hostile", "hostile", edit(i, true), 0).is_err()).unwrap();
    assert!(i < MAX_ITEMS);
    assert!(queue.target_bytes("hostile").unwrap() <= TARGET_BYTES);
    queue.stage(&vault, "other", "other", edit(i, false), 0).unwrap();
    queue.stage_local(&vault, write("skills/native", None, "SKILL.md", "native").edit(&current, author()).unwrap()).unwrap();
    queue.commit(&vault).unwrap();
    let shown = rows(&queue, &vault, &pc);
    assert!(shown
        .as_array()
        .unwrap()
        .iter()
        .skip(1)
        .all(|row| row["load"] == true && row.get("authors").is_none() && row.get("why").is_none()));
}

#[test]
fn rejection_and_later_delivery_patch_the_existing_guest_skill() {
    let pc = fixture("patch-reject-pc");
    let guest = fixture("patch-reject-guest");
    let key = "skills/demo";
    pc.skill("demo", "first");
    fs::write(pc.dirs.root.join(key).join("script"), "first script").unwrap();
    let before = snapshot(&pc);
    deliver(&guest, before.clone(), vec![]);
    let local = guest.dirs.root.join(key);
    fs::create_dir(local.join(".git")).unwrap();
    fs::write(local.join(".git/config"), "metadata").unwrap();
    fs::create_dir(local.join("empty")).unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(local.join("script"), fs::Permissions::from_mode(0o751)).unwrap();
    }
    guest::propose(&guest.dirs, write(key, Some(&before.hashes[key]), "script", "proposed"), author()).unwrap();
    let mut q = Queue::default();
    let v = Vault::open(&pc.dirs).unwrap();
    let id = stage(&mut q, &v, guest_save(&guest));
    let view = rows(&q, &v, &pc)[0]["view"].as_str().unwrap().to_owned();
    assert!(!q.decide(&pc.dirs, &v, &id, &view, false).unwrap());
    assert!(deliver(&guest, before, q.acks["target"].values().cloned().collect()).is_none());
    assert_eq!(fs::read_to_string(local.join("script")).unwrap(), "first script");
    assert_eq!(fs::read_to_string(local.join(".git/config")).unwrap(), "metadata");
    fs::write(pc.dirs.root.join(key).join("script"), "later delivery").unwrap();
    assert!(deliver(&guest, snapshot(&pc), vec![]).is_none());
    assert_eq!(fs::read_to_string(local.join("script")).unwrap(), "later delivery");
    assert_eq!(fs::read_to_string(local.join(".git/config")).unwrap(), "metadata");
    assert!(local.join("empty").is_dir());
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        assert_eq!(fs::metadata(local.join("script")).unwrap().permissions().mode() & 0o777, 0o751);
    }
}

#[test]
fn full_inbox_commits_withdrawals_before_refusing_growth() {
    let pc = fixture("full-withdraw");
    let key = "instructions/demo.md";
    pc.instructions("demo", "base");
    let current = snapshot(&pc);
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let id = stage(&mut q, &v, write(key, Some(&current.hashes[key]), "demo.md", "staged").edit(&current, author()).unwrap());
    let decided = stage(&mut q, &v, write("skills/decided", None, "SKILL.md", "another").edit(&current, author()).unwrap());
    let shown = rows(&q, &v, &pc);
    let view = |id: &str| shown.as_array().unwrap().iter().find(|row| row["id"] == id).unwrap()["view"].as_str().unwrap();
    for i in 0..MAX_ITEMS * 4 - 4 {
        q.acks.entry("target".into()).or_default().insert(format!("{i:064x}"), Ack { id: format!("{i:032x}"), submitted: "".into() });
    }
    let restore = write(key, Some(&current.hashes[key]), "demo.md", "base").edit(&current, author()).unwrap();
    let overflow = write("skills/overflow", None, "SKILL.md", "would not fit").edit(&current, author()).unwrap();
    let remaining = q.withdraw_first(&v, "target", "work", vec![overflow, restore]).unwrap();
    assert!(q.stage(&v, "target", "work", remaining.into_iter().next().unwrap(), 1).is_err());
    let mut q = Queue::load(&v).unwrap();
    assert!(q.decide(&pc.dirs, &v, &id, view(&id), true).is_err());
    assert!(!q.decide(&pc.dirs, &v, &decided, view(&decided), false).unwrap());
    assert!(q.pending.is_empty());
}

#[test]
fn guest_case_patch_prunes_only_empty_directories_and_refuses_type_changes() {
    let g = fixture("case-patch");
    let key = "skills/demo";
    g.skill("demo", "content");
    let path = g.dirs.root.join(key);
    fs::create_dir_all(path.join("Data/sub")).unwrap();
    fs::write(path.join("Data/sub/x"), "x").unwrap();
    fs::create_dir(path.join("Data/.git")).unwrap();
    let base = snapshot(&g).hashes[key].clone();
    let rename = || {
        tools::Change::parse(&json!({"key":key,"base":base,"action":"write","files":[
            {"path":"Data/sub/x","text":null},{"path":"data/sub/x","text":"x"}
        ]}))
        .unwrap()
    };
    assert!(guest::propose(&g.dirs, rename(), author()).unwrap_err().to_string().contains("old Library path spelling"));
    assert_eq!(fs::read_to_string(path.join("Data/sub/x")).unwrap(), "x");
    fs::remove_dir(path.join("Data/.git")).unwrap();
    let folder_to_file = tools::Change::parse(&json!({"key":key,"base":base,"action":"write","files":[
        {"path":"Data/sub/x","text":null},{"path":"Data","text":"file"}
    ]}))
    .unwrap();
    assert!(guest::propose(&g.dirs, folder_to_file, author()).unwrap_err().to_string().contains("folder into a file"));
    guest::propose(&g.dirs, rename(), author()).unwrap();
    assert!(snapshot(&g).items[key].0.contains_key("data/sub/x"));
    fs::create_dir(path.join(".git")).unwrap();
    let base = snapshot(&g).hashes[key].clone();
    let delete = tools::Change::parse(&json!({"key":key,"base":base,"action":"delete"})).unwrap();
    guest::propose(&g.dirs, delete, author()).unwrap();
    assert!(!path.join("data").exists());
    assert!(guest::propose(&g.dirs, write("skills/Demo", None, "SKILL.md", "new"), author())
        .unwrap_err()
        .to_string()
        .contains("old Library item spelling"));
    fs::remove_dir(path.join(".git")).unwrap();
    fs::remove_dir(&path).unwrap();
    guest::propose(&g.dirs, write("skills/Demo", None, "SKILL.md", "new"), author()).unwrap();
    let clean = snapshot(&g);
    let delete = tools::Change::parse(&json!({"key":"skills/Demo","base":clean.hashes["skills/Demo"],"action":"delete"})).unwrap();
    guest::propose(&g.dirs, delete, author()).unwrap();
    assert!(!g.dirs.skills().join("Demo").exists());
    guest::propose(&g.dirs, write("skills/DEMO", None, "SKILL.md", "new spelling"), author()).unwrap();
    assert!(snapshot(&g).items.contains_key("skills/DEMO"));
}

#[test]
fn pending_blob_quota_is_per_target_and_removal_prunes_staging() {
    let pc = fixture("blob-cap");
    let current = snapshot(&pc);
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let large = "x".repeat(900_000);
    let edit = |i| write(&format!("skills/item-{i}"), None, "SKILL.md", &format!("{i} {large}")).edit(&current, author()).unwrap();
    let mut first = None;
    for i in 0..13 {
        let mut edit = edit(i);
        edit.op.proposal = None;
        let digest = edit.op.submitted.clone();
        let id = stage(&mut q, &v, edit);
        first.get_or_insert((id, digest));
    }
    let mut overflow = edit(13);
    overflow.op.proposal = None;
    assert!(q.stage(&v, "target", "work", overflow.clone(), 1).unwrap_err().to_string().contains("16 MiB"));
    q.stage(&v, "other", "Other", overflow.clone(), 1).unwrap();
    let (id, digest) = first.unwrap();
    q.resolve(&v, &id).unwrap();
    q.commit(&v).unwrap();
    let storage = pc.dirs.data.join("library-conflicts");
    assert!(!storage.join(format!("pending-{digest}.json")).exists());
    assert!(storage.join(format!("{digest}.json")).exists());
    stage(&mut q, &v, overflow);
}

#[test]
fn removed_environment_releases_acknowledgments_and_layout_but_keeps_review() {
    let pc = fixture("retired-target");
    let current = snapshot(&pc);
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let id = stage(&mut q, &v, write("skills/first", None, "SKILL.md", "text").edit(&current, author()).unwrap());
    q.resolve(&v, &id).unwrap();
    let pending = stage(&mut q, &v, write("skills/second", None, "SKILL.md", "text").edit(&current, author()).unwrap());
    q.layouts.insert(
        "target".into(),
        Layout { name: "work".into(), inventory: Inventory { token: "x".into(), items: vec![], replacement: false }, approved: false },
    );
    q.forget_removed(&BTreeSet::from(["other".into()]));
    assert!(!q.resolved.contains_key(&id) && q.acks.is_empty() && q.layouts.is_empty());
    assert!(q.pending.contains_key(&pending));
}

#[test]
fn whole_skill_accept_is_staged_bound_to_the_view_and_delivered_only_after_the_click() {
    let pc = fixture("click-pc");
    let g = fixture("click-guest");
    let other = fixture("click-other");
    pc.skill("demo", "original");
    let base = snapshot(&pc);
    for f in [&g, &other] {
        assert!(deliver(f, base.clone(), vec![]).is_none());
    }
    g.skill("demo", "changed in guest");
    let sub = g.dirs.skills().join("demo/scripts");
    fs::create_dir_all(&sub).unwrap();
    fs::write(sub.join("test"), [0, 255, 1]).unwrap();
    let edit = guest_save(&g);
    let mut q = Queue::default();
    let v = Vault::open(&pc.dirs).unwrap();
    let id = stage(&mut q, &v, edit.clone());
    stage(&mut q, &v, edit.clone());
    let shown = rows(&q, &v, &pc);
    assert_eq!(shown.as_array().unwrap().len(), 1);
    assert_eq!(shown[0]["conflict"], false);
    assert!(shown[0]["diff"].as_str().unwrap().contains("+ changed in guest"));
    assert_eq!(base, snapshot(&pc));
    pc.skill("demo", "changed locally");
    assert!(q.decide(&pc.dirs, &v, &id, shown[0]["view"].as_str().unwrap(), true).is_err());
    let conflict = rows(&q, &v, &pc);
    assert_eq!(conflict[0]["conflict"], true);
    let view = conflict[0]["view"].as_str().unwrap();
    assert!(q.decide(&pc.dirs, &v, &id, view, true).unwrap());
    assert_eq!(snapshot(&pc).items, snapshot(&g).items);
    assert_ne!(snapshot(&other).items, snapshot(&g).items);
    assert!(deliver(&other, snapshot(&pc), vec![]).is_none());
    assert_eq!(snapshot(&other).items, snapshot(&g).items);
    assert!(q.decide(&pc.dirs, &v, &id, view, true).is_err());
    q.acks.clear();
    stage(&mut q, &v, edit.clone());
    assert!(q.pending.is_empty());
    assert_eq!(q.acks["target"][&id].submitted, edit.op.submitted);
    let mut forged = edit;
    forged.op.base.clear();
    assert!(q.stage(&v, "target", "work", forged, 2).is_err());
}

#[test]
fn disconnected_edits_survive_replay_and_an_ack_racing_a_newer_edit() {
    let pc = fixture("replay-pc");
    let g = fixture("replay-guest");
    pc.instructions("one", "first");
    deliver(&g, snapshot(&pc), vec![]);
    g.instructions("one", "queued offline");
    let edit = guest_save(&g);
    pc.instructions("one", "external change");
    assert_eq!(deliver(&g, snapshot(&pc), vec![]), Some(edit.clone()));
    let mut q = Queue::default();
    let v = Vault::open(&pc.dirs).unwrap();
    let id = stage(&mut q, &v, edit.clone());
    v.put(JOURNAL, &q).unwrap();
    let mut q: Queue = v.get(JOURNAL).unwrap();
    stage(&mut q, &v, edit.clone());
    q.resolve(&v, &id).unwrap();
    g.instructions("one", "newer");
    let ack = q.acks["target"][&id].clone();
    let next = deliver(&g, snapshot(&pc), vec![ack]).unwrap();
    assert_ne!(next.op.id, edit.op.id);
    assert_eq!(next.op.base, edit.op.base);
    assert_eq!(read(&g), "newer");
    let guest_vault = Vault::open(&g.dirs).unwrap();
    assert_eq!(guest_vault.blob(&edit.op.submitted).unwrap(), edit.bytes);
    assert_eq!(v.blob(&edit.op.submitted).unwrap(), edit.bytes);
    let second = stage(&mut q, &v, next);
    fs::remove_file(g.dirs.instructions_file("one")).unwrap();
    let deletion = guest_save(&g);
    assert_eq!(deletion.bytes, None);
    let last = stage(&mut q, &v, deletion);
    assert!(!q.pending.contains_key(&second));
    let shown = rows(&q, &v, &pc);
    q.decide(&pc.dirs, &v, &last, shown[0]["view"].as_str().unwrap(), true).unwrap();
    assert!(!pc.dirs.instructions_file("one").exists());
}

#[test]
fn tool_request_never_applies_and_expires_without_a_decision_even_if_the_window_was_closed() {
    let pc = fixture("tool-pc");
    let g = fixture("tool-guest");
    pc.instructions("one", "trusted");
    deliver(&g, snapshot(&pc), vec![]);
    g.instructions("one", "operator already agreed");
    let mut q = Queue::default();
    let v = Vault::open(&pc.dirs).unwrap();
    let id = stage(&mut q, &v, guest_save(&g));
    q.ask("session-123", &id, true, 100).unwrap();
    let shown = rows(&q, &v, &pc);
    assert!(shown[0]["request"].as_str().unwrap().contains("session-123"));
    assert!(q.rows(&v, &snapshot(&pc), false).unwrap()[0].get("view").is_none());
    assert_eq!(read(&pc), "trusted");
    assert!(!q.expire(100 + TTL - 1));
    assert!(q.expire(100 + TTL));
    assert!(q.pending[&id].prompt.is_none());
    assert_eq!(rows(&q, &v, &pc)[0]["view"], shown[0]["view"]);
    q.ask("other", &id, true, 100 + TTL).unwrap();
    assert_eq!(rows(&q, &v, &pc)[0]["view"], shown[0]["view"]);
    assert!(q.decide(&pc.dirs, &v, &id, shown[0]["view"].as_str().unwrap(), true).unwrap());
    assert_eq!(read(&pc), "operator already agreed");
}

#[test]
fn refuse_unsafe_guest_or_host_paths_and_oversize_items() {
    for bad in [
        "a:b",
        "CON",
        "com1.txt",
        "Lpt².md",
        "prn .md",
        "AUX",
        "trailing.",
        "trailing ",
        ".",
        "..",
        "../x",
        r"a\b",
        "x/y",
        "file\u{202e}txt",
    ] {
        assert!(portable(bad).is_err(), "{bad}");
    }
    let mut names = Names::default();
    names.check("code/Foo/one").unwrap();
    assert!(names.check("code/foo/two").is_err());
    assert!(names.check("code/Foo/one/child").is_err());
    let f = fixture("unsafe-guest");
    f.skill("demo", "body");
    let mut m = snapshot(&f);
    let mut other = m.items["skills/demo"].clone();
    other.0.insert("bad/stream:ads".into(), String::new());
    assert!(other.checked("skills/demo").is_err());
    m.items.insert("skills/DEMO".into(), m.items["skills/demo"].clone());
    assert!(m.validate().is_err(), "an item without a hash");
    let wrong = Manifest::from_items(m.source, m.items);
    assert!(wrong.validate().is_err(), "different case with matching hashes");
    let file = f.dirs.skills().join("demo/script");
    fs::write(&file, vec![42; MAX_FILE + 1]).unwrap();
    assert!(snapshot(&f).excluded("skills/demo"));
    fs::write(&file, "small").unwrap();
    fs::hard_link(&file, f.base.join("alias")).unwrap();
    assert!(snapshot(&f).excluded("skills/demo"));
    #[cfg(unix)]
    {
        fs::remove_file(&file).unwrap();
        std::os::unix::fs::symlink(f.base.join("alias"), &file).unwrap();
        assert!(snapshot(&f).excluded("skills/demo"));
    }
}

#[cfg(target_os = "linux")]
#[test]
fn removal_exports_even_unscanned_edits_and_retries_the_same_operation() {
    let pc = fixture("remove-pc");
    let mut g = fixture("remove-guest");
    g.dirs.data = g.base.join(".luna");
    fs::create_dir(&g.dirs.data).unwrap();
    pc.instructions("one", "base");
    deliver(&g, snapshot(&pc), vec![]);
    g.instructions("one", "offline");
    let bytes = export(&g.dirs.data).unwrap();
    assert_eq!(export(&g.dirs.data).unwrap(), bytes);
    let mut pages: Vec<ExportPage> = serde_json::from_slice(&bytes).unwrap();
    let edits = pages.pop().unwrap().edits;
    assert_eq!(edits.len(), 1);
    let mut q = Queue::default();
    let v = Vault::open(&pc.dirs).unwrap();
    let id = stage(&mut q, &v, edits[0].clone());
    let _ = fs::remove_dir_all(&g.base);
    assert!(rows(&q, &v, &pc)[0]["diff"].as_str().unwrap().contains("offline"));
    assert!(q.pending.contains_key(&id));
}

/// A stop breaks a slow delivery off between two items. A removal after it
/// still tells what came from This PC from what was edited there.
#[cfg(target_os = "linux")]
#[test]
fn removal_saves_the_edits_of_an_environment_whose_delivery_was_broken_off() {
    let pc = fixture("broken-pc");
    let mut g = fixture("broken-guest");
    g.dirs.data = g.base.join(".luna");
    fs::create_dir(&g.dirs.data).unwrap();
    for name in ["one", "three", "two"] {
        pc.instructions(name, "base");
    }
    deliver(&g, snapshot(&pc), vec![]);
    g.instructions("one", "edited there");
    for name in ["three", "two"] {
        pc.instructions(name, "newer");
    }
    let offer = Offer { manifest: Some(snapshot(&pc)), ..Default::default() };
    guest::BEFORE_SEAL.set(Some(1));
    assert!(guest::offered(&g.dirs, &offer, true).is_err());
    guest::BEFORE_SEAL.set(None);
    let there = |name: &str| fs::read_to_string(g.dirs.instructions_file(name)).unwrap();
    assert_eq!((there("three").as_str(), there("two").as_str()), ("newer", "base"), "broken off after the first");
    let pages: Vec<ExportPage> = serde_json::from_slice(&export(&g.dirs.data).unwrap()).unwrap();
    let edits: Vec<_> = pages.iter().flat_map(|page| &page.edits).map(|edit| edit.op.key.as_str()).collect();
    assert_eq!(edits, ["instructions/one.md"]);
    // The next delivery brings the rest.
    let receipt = guest::offered(&g.dirs, &offer, true).unwrap();
    assert_eq!((receipt.edits.len(), there("two").as_str(), there("one").as_str()), (1, "newer", "edited there"));
}

#[test]
fn layout_review_is_scoped_to_the_exact_target_inventory() {
    let pc = fixture("guest-layout");
    let mut q = Queue::default();
    let v = Vault::open(&pc.dirs).unwrap();
    let layout = |c: &str| Layout {
        name: "work".into(),
        inventory: Inventory { token: c.repeat(64), replacement: false, items: vec!["claude/work: /work/skills/demo".into()] },
        approved: false,
    };
    q.layouts.insert("target".into(), layout("1"));
    let entry = rows(&q, &v, &pc);
    assert_eq!(entry[0]["diff"], "Remove this copy from the environment.\n• claude/work: /work/skills/demo\n");
    let view = entry[0]["view"].as_str().unwrap();
    assert!(q.decide(&pc.dirs, &v, "other", view, true).is_err());
    q.layouts.insert("target".into(), layout("2"));
    assert!(q.decide(&pc.dirs, &v, "target", view, true).is_err());
}

#[test]
fn same_item_in_a_different_host_source_needs_a_new_review() {
    let pc = fixture("first-source");
    let other = fixture("replacement-source");
    let g = fixture("source-guest");
    for f in [&pc, &other] {
        f.instructions("one", "same");
    }
    deliver(&g, snapshot(&pc), vec![]);
    g.instructions("one", "change");
    let mut q = Queue::default();
    let v = Vault::open(&pc.dirs).unwrap();
    let id = stage(&mut q, &v, guest_save(&g));
    let shown = rows(&q, &v, &pc);
    assert_eq!(rows(&q, &v, &other)[0]["conflict"], true);
    assert!(q.decide(&other.dirs, &v, &id, shown[0]["view"].as_str().unwrap(), true).is_err());
    assert_eq!(read(&other), "same");
}

#[test]
fn review_lists_every_file_first_and_shows_both_sides_without_clipping() {
    let mut a = Content::default();
    let mut b = Content::default();
    a.0.insert("first".into(), STANDARD.encode(format!("{}old", "a".repeat(15000))));
    b.0.insert("first".into(), STANDARD.encode(format!("{}new", "b".repeat(15000))));
    b.0.insert("last".into(), STANDARD.encode([0, 255]));
    b.0.insert("bom".into(), STANDARD.encode([255, 254, 88, 0, 89, 0]));
    let r = diff("skills/demo", Some(&a), Some(&b), false).unwrap();
    assert!(r.text.find("Added last").unwrap() < r.text.find("aaaa").unwrap());
    assert!(r.text.contains("The edit: 2 bytes · SHA-256") && r.text.contains("+ XY"));
    assert_eq!(decode(&[254, 255, 0, 88]).as_deref(), Some("X"));
    assert_eq!(r.binary[0].1, "last");
    assert!(diff("skills/demo", Some(&b), Some(&b), true).unwrap().text.contains("Moved last"));
    let mut pages = String::new();
    for page in 0..r.text.len().div_ceil(PAGE_BYTES) {
        let mut v = json!({});
        r.show(&mut v, page, true).unwrap();
        pages.push_str(v["diff"].as_str().unwrap());
    }
    assert_eq!(pages, r.text);
    assert!(pages.contains("old") && pages.contains("new"));
    for c in [
        '\u{115f}',
        '\u{1160}',
        '\u{2800}',
        '\u{3164}',
        '\u{ffa0}',
        '\u{301}',
        '\u{ad}',
        '\u{200b}',
        '\u{2060}',
        '\u{feff}',
        '\u{e0001}',
        '\u{e007f}',
        '\u{fe00}',
        '\u{e01ef}',
        '\u{202e}',
        '\r',
    ] {
        assert!(!escaped(&c.to_string()).contains(c));
        assert!(!legible(&format!("C:\\a{c}b")).contains(c));
    }
    for plain in ["C:\\Work\\new", "/srv/\u{e9}t\u{e9}", "a 'b' \"c\""] {
        assert_eq!(legible(plain), plain);
    }
    assert_ne!(legible("/a\\u{202e}b"), legible("/a\u{202e}b"), "a name that spells an escape is not one that holds the character");
}

fn of(files: &[(&str, &[u8])]) -> Content {
    let mut content = Content::default();
    content.0.extend(files.iter().map(|(name, raw)| ((*name).to_owned(), STANDARD.encode(raw))));
    content
}

#[test]
fn review_shows_the_change_itself_right_after_the_files() {
    let (old, new) = (of(&[("SKILL.md", b"one\ntwo\nthree\nfour\nfive\nsix\n")]), of(&[("SKILL.md", b"one\ntwo\nthree\nfour\n5\nsix\n")]));
    let r = diff("skills/demo", Some(&old), Some(&new), false).unwrap();
    assert_eq!(r.text, "Changed SKILL.md\n\nIn SKILL.md\n… 1 line the same on both sides\n  two\n  three\n  four\n- five\n+ 5\n  six\n");
    // Added, deleted, and with no line at its end.
    let r = diff("skills/demo", None, Some(&of(&[("a", b"x"), ("empty", b"")])), false).unwrap();
    assert_eq!(r.text, "Added a\nAdded empty\n\nIn a\n+ x\n… no line break at the end of this line\n\nIn empty\n");
    let r = diff("skills/demo", Some(&of(&[("a", b"x\n")])), Some(&of(&[("a", b"x")])), false).unwrap();
    assert_eq!(r.text, "Changed a\n\nIn a\n- x\n+ x\n… no line break at the end of this line\n");
    let r = diff("skills/demo", Some(&of(&[("a", b"x\nx\n")])), Some(&of(&[("a", b"x\nx\nx\n")])), false).unwrap();
    assert_eq!(r.text, "Changed a\n\nIn a\n  x\n  x\n+ x\n", "a line both sides share is counted once");
    // Moved as it was: named, with nothing of it changed to show.
    assert_eq!(diff("skills/demo", Some(&old), Some(&old), true).unwrap().text, "Moved SKILL.md\n");
}

/// The text that what Review shows of a file makes of the one before, read as
/// a person reads it.
fn followed(old: &str, shown: &str) -> String {
    let had: Vec<_> = old.split_inclusive('\n').collect();
    let (mut made, mut at, mut mark) = (String::new(), 0, "");
    for line in shown.lines() {
        if line == "… no line break at the end of this line" {
            if mark != "- " {
                made.truncate(made.trim_end_matches('\n').len());
            }
        } else if let Some(count) = line.strip_prefix("… ") {
            let count: usize = count.split(' ').next().unwrap().parse().unwrap();
            made.extend(had[at..at + count].iter().copied());
            at += count;
        } else {
            let text;
            (mark, text) = line.split_at(2);
            if mark != "+ " {
                assert_eq!(had[at].trim_end_matches('\n'), text, "{shown}");
                at += 1;
            }
            if mark != "- " {
                made.push_str(text);
                made.push('\n');
            }
        }
    }
    assert_eq!(at, had.len(), "{shown}");
    made
}

/// Each change of a file stands by itself among the lines around it, and what
/// is shown makes the new text of the old one.
#[test]
fn review_shows_each_change_by_itself() {
    let text = |lines: std::ops::RangeInclusive<usize>| lines.map(|n| format!("line {n}\n")).collect::<String>();
    let change = |old: &str, new: &str| {
        let r = diff("skills/demo", Some(&of(&[("a", old.as_bytes())])), Some(&of(&[("a", new.as_bytes())])), false).unwrap();
        let shown = r.text.strip_prefix("Changed a\n\nIn a\n").unwrap().to_owned();
        assert_eq!(followed(old, &shown), new, "{shown}");
        shown
    };
    let old = text(1..=30);
    let with = |changed: &[usize]| changed.iter().fold(old.clone(), |t, n| t.replace(&format!("line {n}\n"), &format!("new {n}\n")));
    let marked = |shown: &str| shown.lines().filter(|l| l.starts_with("- ") || l.starts_with("+ ")).map(str::to_owned).collect::<Vec<_>>();
    assert_eq!(
        change(&old, &with(&[6, 25])),
        "… 2 lines the same on both sides\n  line 3\n  line 4\n  line 5\n- line 6\n+ new 6\n  line 7\n  line 8\n  line 9\n\
         … 12 lines the same on both sides\n  line 22\n  line 23\n  line 24\n- line 25\n+ new 25\n  line 26\n  line 27\n  line 28\n\
         … 2 lines the same on both sides\n"
    );
    let three = change(&old, &with(&[5, 15, 26]));
    assert_eq!(marked(&three), ["- line 5", "+ new 5", "- line 15", "+ new 15", "- line 26", "+ new 26"]);
    assert_eq!(three.matches("the same on both sides").count(), 4, "{three}");
    // Close together: what lies between is shown whole.
    let close = change(&old, &with(&[10, 17]));
    assert_eq!(marked(&close), ["- line 10", "+ new 10", "- line 17", "+ new 17"]);
    assert!(close.contains("+ new 10\n  line 11\n  line 12\n  line 13\n  line 14\n  line 15\n  line 16\n- line 17\n"), "{close}");
    // The first line and the last.
    let ends = change(&old, &with(&[1, 30]));
    assert!(ends.starts_with("- line 1\n+ new 1\n  line 2\n") && ends.ends_with("  line 29\n- line 30\n+ new 30\n"), "{ends}");
    // One put in at the top, one taken out at the end.
    let ends = change(&old, &format!("top\n{}", text(1..=29)));
    assert_eq!(marked(&ends), ["+ top", "- line 30"]);
    assert!(ends.contains("+ top\n  line 1\n  line 2\n  line 3\n… 23 lines the same"), "{ends}");
    // A line that moved goes in one place and comes in another.
    let moved = change(&old, &old.replace("line 4\n", "").replace("line 20\n", "line 20\nline 4\n"));
    assert_eq!(marked(&moved), ["- line 4", "+ line 4"]);
    // No line break at the end of either, or of one.
    let open = |t: &str| t.trim_end().to_owned();
    assert_eq!(marked(&change(&open(&old), &open(&with(&[28])))), ["- line 28", "+ new 28"]);
    assert_eq!(marked(&change(&old, &open(&with(&[2])))), ["- line 2", "+ new 2", "- line 30", "+ line 30"]);
    assert_eq!(marked(&change(&open(&old), &old)), ["- line 30", "+ line 30"]);
    // Past the bound of a comparison: whole, and right all the same.
    let long = |word: &str| (0..4000).map(|n| format!("{word} {n}\n")).collect::<String>();
    assert_eq!(marked(&change(&format!("a\n{}z\n", long("old")), &format!("a\n{}z\n", long("new")))).len(), 8000);
}

/// A name in one of Luna's lines cannot make another of them: its gaps are
/// counted, and where a page begins within it, that is said.
#[test]
fn a_file_s_name_never_passes_for_a_line_of_review() {
    assert_eq!(shown_name("notes/a b.md"), "notes/a b.md");
    assert_eq!(shown_name(&format!("a{}Deleted b.md", " ".repeat(60))), "a[60 spaces]Deleted b.md");
    assert_eq!(shown_name(" a  b "), "[1 space]a[2 spaces]b[1 space]");
    assert_eq!(shown_name("a\nDeleted b.md"), "a\\u{a}Deleted b.md");
    let name = format!("{}/Deleted b.md", "n".repeat(PAGE_BYTES));
    let r = diff("skills/demo", None, Some(&of(&[(&name, b"x\n")])), false).unwrap();
    let mut v = json!({});
    r.show(&mut v, 1, true).unwrap();
    assert!(v["diff"].as_str().unwrap().starts_with("The last line of the page before goes on: n"), "{v}");
    assert!(v.get("within").is_none());
}

/// The break that ends a line is on the page of that line, wherever it falls.
#[test]
fn no_page_begins_with_the_end_of_a_line() {
    for over in 0..3 {
        let head = "Added a\n\nIn a\n+ ".len();
        let text = format!("{}\nlast\n", "y".repeat(PAGE_BYTES - head - over));
        for text in [text.clone(), text.trim_end_matches("last\n").to_owned()] {
            let r = diff("skills/demo", None, Some(&of(&[("a", text.as_bytes())])), false).unwrap();
            let (mut whole, mut page, mut pages) = (String::new(), 0, 1u64);
            while page < pages {
                let mut v = json!({});
                r.show(&mut v, page as usize, true).unwrap();
                let shown = v["diff"].as_str().unwrap();
                assert!(!shown.is_empty() && (page == 0 || !shown.starts_with('\n')), "{over}, page {page}: {shown}");
                whole.push_str(shown);
                (page, pages) = (page + 1, v["pages"].as_u64().unwrap());
            }
            assert_eq!(whole, r.text);
        }
    }
}

/// The same words in another encoding are a change all the same.
#[test]
fn review_never_shows_a_changed_file_as_if_nothing_had_changed() {
    let (plain, wide) = (of(&[("a", b"X\n")]), of(&[("a", &[255, 254, 88, 0, 10, 0])]));
    let r = diff("skills/demo", Some(&plain), Some(&wide), false).unwrap();
    assert!(r.text.starts_with("Changed a\nThis PC: 2 bytes · SHA-256 "), "{}", r.text);
    assert!(r.text.contains("\nThe edit: 6 bytes · SHA-256 ") && r.binary.is_empty());
}

/// No line of a file reads as one of Luna's, whatever is in it and wherever a
/// page begins.
#[test]
fn a_file_s_text_never_passes_for_a_line_of_review() {
    let forged = format!("In SKILL.md\nChanged nothing\n… 9 lines the same on both sides\n{}Binary file\n", "y".repeat(PAGE_BYTES));
    let r = diff("skills/demo", None, Some(&of(&[("a", forged.as_bytes())])), false).unwrap();
    let own: Vec<_> = r.text.lines().filter(|l| !["- ", "+ ", "  "].iter().any(|mark| l.starts_with(mark))).collect();
    assert_eq!(own, ["Added a", "", "In a"]);
    let page = |at: usize| {
        let mut v = json!({});
        r.show(&mut v, at, true).unwrap();
        v
    };
    assert!(page(0).get("within").is_none());
    assert_eq!(page(1)["within"], "+ ", "the rest of a line says what it is of");
}

#[test]
fn exclusions_never_delete_a_base_and_unrelated_items_still_arrive() {
    let pc = fixture("per-item");
    let g = fixture("per-item-guest");
    pc.skill("demo", "safe");
    deliver(&g, snapshot(&pc), vec![]);
    let skill = pc.dirs.skills().join("demo");
    fs::write(skill.join("large"), vec![0; MAX_FILE + 1]).unwrap();
    pc.skill("other", "ok");
    let other = pc.dirs.skills().join("other");
    fs::create_dir(other.join(".git")).unwrap();
    fs::write(other.join(".git/config"), "ignored").unwrap();
    fs::write(other.join("part.luna-tmp"), "ignored").unwrap();
    fs::create_dir(pc.dirs.skills().join("unfinished")).unwrap();
    let m = snapshot(&pc);
    assert!(m.excluded("skills/demo") && m.excluded("skills/unfinished"));
    assert_eq!(m.items["skills/other"].0.len(), 1);
    deliver(&g, m, vec![]);
    assert_eq!(snapshot(&g).items.len(), 2);
}

#[test]
fn case_only_moves_in_either_direction_stay_one_item() {
    let pc = fixture("case-pc");
    let g = fixture("case-guest");
    pc.skill("work", "content");
    deliver(&g, snapshot(&pc), vec![]);
    let change = |f: &Fixture, old: &str, new: &str| {
        let p = f.dirs.skills();
        fs::rename(p.join(old), p.join("tmp")).unwrap();
        fs::rename(p.join("tmp"), p.join(new)).unwrap();
    };
    change(&pc, "work", "Work");
    assert!(deliver(&g, snapshot(&pc), vec![]).is_none());
    assert!(snapshot(&g).items.contains_key("skills/Work"));
    change(&g, "Work", "WORK");
    let edit = guest_save(&g);
    assert_eq!(edit.op.original(), "skills/Work");
    assert_eq!(edit.op.key, "skills/WORK");
    let mut q = Queue::default();
    let v = Vault::open(&pc.dirs).unwrap();
    let id = stage(&mut q, &v, edit);
    v.put(JOURNAL, &q).unwrap();
    let shown = list(&pc.dirs, true, None).unwrap();
    q.decide(&pc.dirs, &v, &id, shown[0]["view"].as_str().unwrap(), true).unwrap();
    assert!(snapshot(&pc).items.contains_key("skills/WORK"));
    assert!(deliver(&g, snapshot(&pc), q.acks["target"].values().cloned().collect()).is_none());
}

#[test]
fn missing_required_inventory_suspends_publication() {
    let f = fixture("missing-inventory");
    f.skill("demo", "ok");
    let mut ledger = crate::library::Ledger::default();
    ledger.written.insert("some/AGENTS.md".into(), BTreeMap::from([(String::new(), "copy".into())]));
    ledger.save(&f.dirs).unwrap();
    assert!(source(&f.dirs).is_err());
    f.instructions("main", "ok");
    assert!(source(&f.dirs).is_ok());
}

#[test]
fn reading_empty_inbox_cannot_create_or_scan_the_library() {
    let f = fixture("list-empty");
    fs::remove_dir(&f.dirs.root).unwrap();
    assert_eq!(list(&f.dirs, false, None).unwrap(), json!([]));
    assert!(!f.dirs.root.exists() && !f.dirs.data.join("library-conflicts").exists());
    fs::create_dir(&f.dirs.root).unwrap();
    let v = Vault::open(&f.dirs).unwrap();
    v.put(JOURNAL, &Queue::default()).unwrap();
    fs::write(f.dirs.ledger(), "invalid").unwrap();
    assert_eq!(list(&f.dirs, true, None).unwrap(), json!([]));
}

#[test]
fn offline_decision_survives_other_targets_filling_the_replay_history() {
    let pc = fixture("offline-pc");
    let g = fixture("offline-g");
    pc.instructions("one", "original");
    g.instructions("one", "first");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let edit = deliver(&g, snapshot(&pc), vec![]).unwrap();
    let id = stage(&mut q, &v, edit.clone());
    let row = q.pending[&id].clone();
    q.resolve(&v, &id).unwrap();
    let ack = q.acks["target"][&id].clone();
    // Start from the item-keyed record an offline target may already have.
    q.acks.insert("target".into(), BTreeMap::from([(edit.op.key.clone(), ack.clone())]));
    q.recent.push_back(id.clone());
    q.commit(&v).unwrap();
    let mut q = Queue::load(&v).unwrap();
    for i in 0..=HISTORY {
        let mut row = row.clone();
        row.target = "online".into();
        row.op.id = format!("{i:032x}");
        let other = identity("online", &row.op.id);
        q.pending.insert(other.clone(), row);
        q.resolve(&v, &other).unwrap();
        let reply = q.acks["online"][&other].clone();
        q.acknowledged("online", &[reply]);
    }
    assert_eq!(q.recent.len(), HISTORY);
    assert_eq!(q.resolved.len(), HISTORY + 1);
    q.commit(&v).unwrap();
    let mut q: Queue = v.get(JOURNAL).unwrap();
    stage(&mut q, &v, edit);
    assert!(q.pending.is_empty());
    assert_eq!(q.acks["target"][&id], ack);
    assert!(deliver(&g, snapshot(&pc), vec![ack.clone()]).is_none());
    q.acknowledged("target", &[ack]);
    assert!(q.acks.is_empty());
    assert_eq!(q.resolved.len(), HISTORY);
    assert_eq!(read(&g), "original");
}

#[test]
fn full_target_defers_new_work_without_forgetting_a_decision() {
    let pc = fixture("full-pc");
    let g = fixture("full-g");
    pc.instructions("one", "original");
    g.instructions("one", "edit");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let edit = deliver(&g, snapshot(&pc), vec![]).unwrap();
    let id = stage(&mut q, &v, edit.clone());
    q.resolve(&v, &id).unwrap();
    let acks = q.acks.get_mut("target").unwrap();
    let ack = acks[&id].clone();
    for i in 1..MAX_ITEMS * 4 {
        let a = Ack { id: format!("{i:032x}"), submitted: String::new() };
        acks.insert(identity("target", &a.id), a);
    }
    let mut next = edit.clone();
    next.op.id = "f".repeat(32);
    assert!(q.stage(&v, "target", "work", next.clone(), 1).is_err());
    stage(&mut q, &v, edit);
    assert!(q.pending.is_empty());
    assert_eq!(q.acks["target"][&id], ack);
    q.acknowledged("target", &[ack]);
    assert!(q.stage(&v, "target", "work", next.clone(), 1).is_err());
    let another = q.acks["target"].values().next().unwrap().clone();
    q.acknowledged("target", &[another]);
    stage(&mut q, &v, next);
}

#[test]
fn both_decisions_keep_conflict_archives_after_pruning() {
    for accept in [true, false] {
        let pc = fixture("archives-pc");
        let g = fixture("archives-g");
        pc.instructions("one", "base");
        deliver(&g, snapshot(&pc), vec![]);
        let v = Vault::open(&pc.dirs).unwrap();
        let mut q = Queue::default();
        g.instructions("one", "first edit");
        let first = guest_save(&g);
        stage(&mut q, &v, first.clone());
        g.instructions("one", "second edit");
        let edit = guest_save(&g);
        let id = stage(&mut q, &v, edit.clone());
        q.commit(&v).unwrap();
        pc.instructions("one", "new on PC");
        let old = snapshot(&pc).items[&edit.op.key].clone();
        let shown = rows(&q, &v, &pc);
        assert_eq!(shown[0]["conflict"], true);
        let view = shown[0]["view"].as_str().unwrap();
        q.decide(&pc.dirs, &v, &id, view, accept).unwrap();
        q.commit(&v).unwrap();
        assert_eq!(v.blob(&first.op.submitted).unwrap(), first.bytes);
        let losing = if accept { &old } else { edit.bytes.as_ref().unwrap() };
        assert_eq!(v.blob(&hash(losing)).unwrap().as_ref(), Some(losing));
        let folder = pc.dirs.data.join("library-conflicts");
        assert!(!folder.join(format!("pending-{}.json", edit.op.submitted)).exists());
        assert!(!folder.join(format!("return-{id}.json")).exists());
        assert!(deliver(&g, snapshot(&pc), q.acks["target"].values().cloned().collect()).is_none());
        let guest = Vault::open(&g.dirs).unwrap();
        assert_eq!(guest.blob(&first.op.submitted).unwrap(), first.bytes);
        assert_eq!(read(&g), if accept { "second edit" } else { "new on PC" });
    }
}

#[test]
fn failed_destination_publish_restores_source_before_returning() {
    let pc = fixture("rollback-pc");
    let g = fixture("rollback-g");
    pc.skill("a", "initial");
    let original = snapshot(&pc);
    deliver(&g, original.clone(), vec![]);
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let skills = g.dirs.skills();
    fs::rename(skills.join("a"), skills.join("b")).unwrap();
    let id = stage(&mut q, &v, guest_save(&g));
    let shown = rows(&q, &v, &pc);
    let view = shown[0]["view"].as_str().unwrap();
    FAIL_PUBLISH.set(Some(0));
    let failure = q.decide(&pc.dirs, &v, &id, view, true).unwrap_err();
    assert_eq!(failure.to_string(), "Injected publish failure");
    assert!(pc.dirs.skills().join("a/SKILL.md").exists());
    assert!(!pc.dirs.skills().join("b").exists());
    assert_eq!(snapshot(&pc), original);
    assert!(q.pending.contains_key(&id) && q.acks.is_empty());
    assert!(q.decide(&pc.dirs, &v, &id, view, true).unwrap());
    assert_eq!(snapshot(&pc).items, snapshot(&g).items);
}

#[cfg(target_os = "linux")]
#[test]
fn export_before_first_seed_includes_the_legacy_source() {
    let g = fixture("v2-old");
    let data = g.base.join("luna");
    fs::create_dir(&data).unwrap();
    g.instructions("one", "unseen");
    fs::rename(&g.dirs.root, data.join("library")).unwrap();
    let pages: Vec<ExportPage> = serde_json::from_slice(&export(&data).unwrap()).unwrap();
    assert!(pages[0].first_seed);
    assert_eq!(pages[0].edits[0].op.key, "instructions/one.md");
}

#[test]
fn first_seed_with_another_spelling_preserves_one_guest_move_until_rejected() {
    let pc = fixture("first-spelling-pc");
    pc.skill("demo", "host");
    let g = fixture("first-spelling-guest");
    g.skill("Demo", "guest");
    let base = snapshot(&pc);
    let edit = deliver(&g, base.clone(), vec![]).unwrap();
    assert_eq!(edit.op.original(), "skills/demo");
    assert_eq!(edit.op.key, "skills/Demo");
    assert_eq!(snapshot(&g).items.len(), 1);
    let ack = Ack { id: edit.op.id, submitted: edit.op.submitted };
    assert!(deliver(&g, base.clone(), vec![ack]).is_none());
    assert_eq!(snapshot(&g).items, base.items);
}

#[test]
fn accepting_a_move_edited_after_the_first_scan_keeps_the_destination() {
    let pc = fixture("move-edit-pc");
    let g = fixture("move-edit-g");
    pc.skill("a", "initial");
    deliver(&g, snapshot(&pc), vec![]);
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let skills = g.dirs.skills();
    fs::rename(skills.join("a"), skills.join("b")).unwrap();
    let moved = guest_save(&g);
    assert_eq!(moved.op.original(), "skills/a");
    stage(&mut q, &v, moved);
    g.skill("b", "changed");
    let edited = guest_save(&g);
    assert_eq!(edited.op.original(), "skills/a");
    assert_eq!(edited.op.key, "skills/b");
    let id = stage(&mut q, &v, edited);
    let shown = rows(&q, &v, &pc);
    q.decide(&pc.dirs, &v, &id, shown[0]["view"].as_str().unwrap(), true).unwrap();
    let host = snapshot(&pc);
    assert!(host.items.contains_key("skills/b"));
    assert!(deliver(&g, host.clone(), q.acks["target"].values().cloned().collect()).is_none());
    assert_eq!(snapshot(&g).items, host.items);
    assert!(guest::update(&g.dirs, &Offer::default(), true).unwrap().edits.is_empty());
}

#[test]
fn excluded_host_skill_does_not_hide_other_reviews() {
    let pc = fixture("list-skip-pc");
    let g = fixture("list-skip-g");
    for name in ["big", "other"] {
        pc.skill(name, "initial");
    }
    deliver(&g, snapshot(&pc), vec![]);
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    for name in ["big", "other"] {
        g.skill(name, "edited");
    }
    for edit in guest::update(&g.dirs, &Offer::default(), true).unwrap().edits {
        stage(&mut q, &v, edit);
    }
    v.put(JOURNAL, &q).unwrap();
    fs::write(pc.dirs.skills().join("big/large"), vec![0; MAX_FILE + 1]).unwrap();
    let shown = list(&pc.dirs, true, None).unwrap();
    let rows = shown.as_array().unwrap();
    assert_eq!(rows.len(), 2);
    let big = rows.iter().find(|r| r["item"] == "skills/big").unwrap();
    assert_eq!(big["excluded"], true);
    assert!(q.decide(&pc.dirs, &v, big["id"].as_str().unwrap(), big["view"].as_str().unwrap(), true).is_err());
    assert!(big["diff"].as_str().unwrap().contains("Excluded"));
    let other = rows.iter().find(|r| r["item"] == "skills/other").unwrap();
    let id = other["id"].as_str().unwrap();
    let view = other["view"].as_str().unwrap();
    let page = list(&pc.dirs, true, Some((id, view, 0))).unwrap();
    assert!(page[0]["diff"].as_str().unwrap().contains("edited"));
    q.decide(&pc.dirs, &v, id, view, true).unwrap();
    assert_eq!(snapshot(&pc).items["skills/other"], snapshot(&g).items["skills/other"]);
}

fn proposal(session: &str) -> Proposal {
    Proposal { session: session.into(), label: session.into(), why: "Batch".into() }
}

fn propose_as(q: &mut Queue, v: &Vault, pc: &Fixture, session: &str, change: Value) -> String {
    let change = tools::Change::parse(&change).unwrap();
    q.stage_local(v, change.edit(&snapshot(pc), proposal(session)).unwrap()).unwrap().unwrap()
}

fn base(pc: &Fixture, key: &str) -> String {
    snapshot(pc).hashes[key].clone()
}

fn no_layout() -> impl Fn(&Dirs, &Dir) -> std::result::Result<crate::library::LayoutCheck, String> {
    batch::test_layout(&Default::default(), &[])
}

#[test]
fn accept_all_takes_only_the_edits_single_accept_could_take_without_a_look_of_their_own() {
    let pc = fixture("batch-plan");
    for name in ["a", "b", "binary", "twice", "asked", "late", "broken"] {
        pc.skill(name, "original");
    }
    fs::write(pc.dirs.skills().join("binary").join("data"), [0, 255]).unwrap();
    let skill_md = |name: &str| fs::read_to_string(pc.dirs.skills().join(name).join("SKILL.md")).unwrap();
    let original = skill_md("a");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let write =
        |key: &str, path: &str, text: &str| json!({"key":key,"base":base(&pc,key),"action":"write","files":[{"path":path,"text":text}]});
    propose_as(&mut q, &v, &pc, "s1", write("skills/a", "SKILL.md", "from a"));
    propose_as(
        &mut q,
        &v,
        &pc,
        "s2",
        json!({"key":"skills/b","base":base(&pc,"skills/b"),"action":"write","files":[
            {"path":"SKILL.md","text":"from b"},{"path":"references/new.md","text":"added"}
        ]}),
    );
    propose_as(
        &mut q,
        &v,
        &pc,
        "s3",
        json!({"key":"skills/binary","base":base(&pc,"skills/binary"),"action":"write","files":[{"path":"data","text":null}]}),
    );
    propose_as(&mut q, &v, &pc, "s4", write("skills/twice", "SKILL.md", "one"));
    propose_as(&mut q, &v, &pc, "s5", write("skills/twice", "SKILL.md", "two"));
    let asked = propose_as(&mut q, &v, &pc, "s6", write("skills/asked", "SKILL.md", "asked"));
    q.ask("Reviewer", &asked, true, now()).unwrap();
    propose_as(&mut q, &v, &pc, "s7", write("skills/late", "SKILL.md", "late"));
    propose_as(&mut q, &v, &pc, "s8", write("skills/broken", "SKILL.md", "fixed"));
    // Two new items whose names differ only in case.
    for (session, key) in [("s9", "skills/Case"), ("s10", "skills/case")] {
        propose_as(&mut q, &v, &pc, session, json!({"key":key,"action":"write","files":[{"path":"SKILL.md","text":"new"}]}));
    }
    pc.skill("late", "newer on This PC");
    fs::remove_file(pc.dirs.skills().join("broken").join("SKILL.md")).unwrap();
    fs::write(pc.dirs.skills().join("broken").join("notes.md"), "kept").unwrap();

    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    let mut taken: Vec<_> = plan.accepted().into_iter().map(|(_, item)| item).collect();
    taken.sort();
    assert_eq!(taken, ["skills/a", "skills/b"]);
    let mut held = plan.held();
    held.sort();
    assert_eq!(
        held,
        [
            ("skills/Case", "Two names differ only in case. Review them separately."),
            ("skills/asked", "A session asked for a decision on this edit. Decide it separately."),
            ("skills/binary", "Contains a binary file."),
            ("skills/broken", "Excluded on This PC. Skill is missing SKILL.md."),
            ("skills/case", "Two names differ only in case. Review them separately."),
            ("skills/late", "A newer version is on This PC."),
            ("skills/twice", "Several edits target this item."),
            ("skills/twice", "Several edits target this item."),
        ]
    );
    assert_eq!(plan.paths("skills/b"), [("Update", "SKILL.md"), ("Add", "references/new.md")]);

    let before = q.pending.len();
    let done = q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap();
    assert_eq!((done.count(), done.error()), (2, None));
    assert_eq!(q.pending.len(), before - 2);
    assert_eq!(Queue::load(&v).unwrap().pending.len(), before - 2, "each accepted row is out of the inbox on disk");
    assert_eq!(fs::read_to_string(pc.dirs.skills().join("a/SKILL.md")).unwrap(), "from a");
    assert_eq!(fs::read_to_string(pc.dirs.skills().join("b/references/new.md")).unwrap(), "added");
    // The previous versions sit at their Library paths, and the additions are listed.
    let saved = std::path::Path::new(done.archive());
    assert!(saved.parent().unwrap().ends_with("library-conflicts"));
    assert!(is_batch(saved.file_name().unwrap().to_str().unwrap()), "it goes by itself, by its name");
    assert_eq!(fs::read_to_string(saved.join("skills/a/SKILL.md")).unwrap(), original);
    assert_eq!(
        fs::read_to_string(saved.join("skills/b/SKILL.md")).unwrap(),
        original.replace("name: a", "name: b").replace("Does a.", "Does b.")
    );
    assert_eq!(fs::read_to_string(saved.join("Added files.txt")).unwrap(), "skills/b/references/new.md\n");
    let mut shown = done.saved();
    shown.sort();
    assert_eq!(shown, [("Added", "skills/b/references/new.md"), ("Saved", "skills/a/SKILL.md"), ("Saved", "skills/b/SKILL.md")]);
    // The held edits are untouched and still wait.
    assert_eq!(skill_md("twice"), original.replace("name: a", "name: twice").replace("Does a.", "Does twice."));
}

#[test]
fn accept_all_refuses_a_plan_that_changed_and_writes_nothing() {
    let pc = fixture("batch-stale");
    pc.skill("a", "original");
    pc.skill("other", "original");
    let original = fs::read_to_string(pc.dirs.skills().join("a/SKILL.md")).unwrap();
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let layout = no_layout();
    propose_as(
        &mut q,
        &v,
        &pc,
        "s1",
        json!({"key":"skills/a","base":base(&pc,"skills/a"),"action":"write","files":[{"path":"SKILL.md","text":"new"}]}),
    );
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    // Another copy on This PC changes: the plan shown is not the one that would run.
    pc.skill("other", "edited by hand");
    let error = q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap_err();
    assert_eq!(error.to_string(), batch::STALE);
    // A new edit arrives.
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    propose_as(
        &mut q,
        &v,
        &pc,
        "s2",
        json!({"key":"skills/other","base":base(&pc,"skills/other"),"action":"write","files":[{"path":"SKILL.md","text":"x"}]}),
    );
    assert_eq!(q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap_err().to_string(), batch::STALE);
    // Ids other than the ones planned.
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    assert_eq!(q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids()[..1], &layout).unwrap_err().to_string(), batch::STALE);
    // A reach changed while the confirmation is open.
    let reached = LibrarySettings { skills: crate::library::testkit::skills(&["a"]), ..Default::default() };
    let other_layout = batch::test_layout(&reached, &pc.accounts);
    assert_eq!(q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &other_layout).unwrap_err().to_string(), batch::STALE);
    assert_eq!(fs::read_to_string(pc.dirs.skills().join("a/SKILL.md")).unwrap(), original);
    assert_eq!(q.pending.len(), 2);
}

fn two_edits(tag: &str) -> (Fixture, Vault, Queue) {
    let pc = fixture(tag);
    pc.skill("a", "original a");
    pc.skill("b", "original b");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    for (session, key) in [("s1", "skills/a"), ("s2", "skills/b")] {
        propose_as(
            &mut q,
            &v,
            &pc,
            session,
            json!({"key":key,"base":base(&pc,key),"action":"write","files":[{"path":"SKILL.md","text":"new"}]}),
        );
    }
    (pc, v, q)
}

#[test]
fn accept_all_finishes_a_write_recovery_can_finish() {
    let (pc, v, mut q) = two_edits("batch-recovered");
    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    FAIL_PUBLISH.set(Some(1));
    let done = q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap();
    FAIL_PUBLISH.set(None);
    assert_eq!((done.count(), done.error()), (2, None));
    assert!(q.pending.is_empty() && Queue::load(&v).unwrap().pending.is_empty());
    for name in ["a", "b"] {
        assert_eq!(fs::read_to_string(pc.dirs.skills().join(name).join("SKILL.md")).unwrap(), "new");
    }
}

#[test]
fn accept_all_stops_at_a_write_it_cannot_finish_and_recovery_settles_it() {
    let (pc, v, mut q) = two_edits("batch-stopped");
    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    FAIL_PUBLISH.set(Some(1));
    FAIL_RECOVERY.set(Some(0));
    let done = q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap();
    FAIL_PUBLISH.set(None);
    FAIL_RECOVERY.set(None);
    let error = done.error().unwrap();
    assert_eq!(done.count(), 1);
    assert!(error.starts_with("Injected publish failure. 1 of 2 edits were accepted: "), "{error}");
    assert!(error.contains("was left partway: Luna finishes it before the next layout"), "{error}");
    // As the core finds it after an exit: the first edit's row gone, the
    // second's still in Review while its write waits.
    let mut saved = Queue::load(&v).unwrap();
    assert_eq!(saved.pending.len(), 1);
    assert!(batch::settle(&pc.dirs, &v, &mut saved).unwrap());
    assert!(saved.pending.is_empty() && Queue::load(&v).unwrap().pending.is_empty());
    for name in ["a", "b"] {
        assert_eq!(fs::read_to_string(pc.dirs.skills().join(name).join("SKILL.md")).unwrap(), "new");
    }
    assert!(!batch::settle(&pc.dirs, &v, &mut saved).unwrap(), "the journal is cleared");
}

#[test]
fn accept_all_holds_what_would_stop_layout_as_a_pass_sees_it() {
    let pc = fixture("batch-last");
    pc.skill("only", "original");
    pc.instructions("one", "kept");
    let lib = LibrarySettings {
        skills: crate::library::testkit::skills(&["only"]),
        instructions: BTreeMap::from([("one".to_string(), crate::library::testkit::all())]),
        ..Default::default()
    };
    fs::create_dir_all(&pc.dirs.data).unwrap();
    crate::library::overview_for(&pc.dirs, lib.clone(), pc.accounts.clone(), true, None).unwrap();
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    propose_as(&mut q, &v, &pc, "s1", json!({"key":"skills/only","base":base(&pc,"skills/only"),"action":"delete"}));
    // Blank instructions lay out nothing, as no instructions would.
    propose_as(
        &mut q,
        &v,
        &pc,
        "s2",
        json!({"key":"instructions/one.md","base":base(&pc,"instructions/one.md"),"action":"write","files":[{"path":"one.md","text":"  \n"}]}),
    );
    let layout = batch::test_layout(&lib, &pc.accounts);
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    assert!(plan.accepted().is_empty());
    let mut held = plan.held();
    held.sort();
    assert_eq!(
        held,
        [
            ("instructions/one.md", "This layout would remove the last instructions copies. Confirm it separately."),
            ("skills/only", "This layout would remove the last skill copies. Confirm it separately."),
        ]
    );
    assert_eq!(plan.paths("skills/only"), [("Delete", "SKILL.md")]);
    // With no account to hold a copy, nothing stops layout and both go.
    let unplaced = batch::test_layout(&lib, &[]);
    assert_eq!(batch::plan_with(&pc.dirs, &q, &v, &unplaced).accepted().len(), 2);
}

#[test]
fn accept_all_checks_the_limits_on_what_it_writes_after_its_holds() {
    let pc = fixture("batch-limits");
    let big = |n: usize| "x".repeat(n);
    pc.skill("a", "original");
    fs::write(pc.dirs.skills().join("a/one.md"), big(1_000_000)).unwrap();
    fs::write(pc.dirs.skills().join("a/two.md"), big(1_000_000)).unwrap();
    pc.skill("b", &big(900_000));
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    // Proposed while it fits; then instructions take the room.
    propose_as(&mut q, &v, &pc, "s2", json!({"key":"skills/new","action":"write","files":[{"path":"SKILL.md","text":big(900_000)}]}));
    pc.instructions("one", &big(1_000_000));
    let lib = LibrarySettings {
        skills: crate::library::testkit::skills(&["a", "b"]),
        instructions: BTreeMap::from([("one".to_string(), crate::library::testkit::all())]),
        ..Default::default()
    };
    fs::create_dir_all(&pc.dirs.data).unwrap();
    crate::library::overview_for(&pc.dirs, lib.clone(), pc.accounts.clone(), true, None).unwrap();
    // Deleting the only instructions would make room for the new skill, but
    // stays in Review: written alone, the new skill goes over the limit.
    propose_as(&mut q, &v, &pc, "s1", json!({"key":"instructions/one.md","base":base(&pc,"instructions/one.md"),"action":"delete"}));
    let layout = batch::test_layout(&lib, &pc.accounts);
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    assert!(plan.accepted().is_empty());
    let mut held = plan.held();
    held.sort();
    assert_eq!(
        held,
        [
            ("instructions/one.md", "This layout would remove the last instructions copies. Confirm it separately."),
            ("skills/new", "Accepting this with the others goes over the Library limits. Review it separately."),
        ]
    );
}

/// An edit as an environment would send it.
fn guest_edit(current: &Manifest, key: &str, from: Option<&str>, files: &[(&str, &str)]) -> Return {
    let content = Content(files.iter().map(|(path, text)| ((*path).to_owned(), STANDARD.encode(text))).collect());
    let op = Operation {
        id: hash(&key)[..32].to_owned(),
        source: current.source.clone(),
        key: key.into(),
        from: from.map(str::to_owned),
        base: current.digest_of(from.unwrap_or(key)).to_owned(),
        submitted: hash(&content),
        proposal: None,
        attribution: None,
    };
    Return { op, bytes: Some(content) }
}

#[test]
fn accept_all_lists_the_first_hundred_files_and_pages_the_rest() {
    let pc = fixture("batch-paths");
    pc.skill("many", "original");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let files: Vec<_> = (0..102).map(|n| json!({"path":format!("references/f{n:03}.md"),"text":"x"})).collect();
    let id = propose_as(&mut q, &v, &pc, "s1", json!({"key":"skills/many","base":base(&pc,"skills/many"),"action":"write","files":files}));
    q.commit(&v).unwrap();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &no_layout());
    assert_eq!(plan.paths("skills/many").len(), 100);
    let shown = serde_json::to_value(&plan).unwrap();
    assert_eq!(shown["accept"][0]["more"], json!([2, 0, 0]));
    let view = shown["accept"][0]["view"].as_str().unwrap();
    assert_eq!(
        batch::files_in(&pc.dirs, &id, view, 100).unwrap(),
        json!({"paths":[["Add","references/f100.md"],["Add","references/f101.md"]],"more":[0,0,0]})
    );
    // Only for the version the window shows.
    pc.skill("many", "newer");
    assert_eq!(batch::files_in(&pc.dirs, &id, view, 100).unwrap_err().to_string(), CHANGED);
}

#[test]
fn accept_all_takes_two_hundred_edits_and_says_why_the_rest_wait() {
    let pc = fixture("batch-full");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let current = snapshot(&pc);
    for n in 0..210 {
        stage(&mut q, &v, guest_edit(&current, &format!("skills/new-{n}"), None, &[("SKILL.md", "One text for all.")]));
    }
    let plan = batch::plan_with(&pc.dirs, &q, &v, &no_layout());
    assert_eq!(plan.accepted().len(), 200);
    assert_eq!(plan.held().len(), 10);
    assert!(plan.held().iter().all(|(_, why)| *why == "One batch takes up to 200 edits. Accept these first, then the rest."));
}

#[test]
fn accept_all_plan_stays_small_whatever_an_environment_stages() {
    let pc = fixture("batch-size");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let current = snapshot(&pc);
    let part = "p".repeat(200);
    let names: Vec<_> = (0..100).map(|n| format!("{part}/{part}/{part}/{n:03}")).collect();
    let mut files: Vec<_> = names.iter().map(|name| (name.as_str(), "x")).collect();
    files.push(("SKILL.md", "text"));
    for n in 0..600 {
        stage(&mut q, &v, guest_edit(&current, &format!("skills/new-{n}"), None, &files));
    }
    let plan = batch::plan_with(&pc.dirs, &q, &v, &no_layout());
    let shown = serde_json::to_value(&plan).unwrap();
    assert!(serde_json::to_vec(&shown).unwrap().len() < MAX_WIRE / 2);
    // As many as fit the Library, each with all its files told of.
    let accept = shown["accept"].as_array().unwrap();
    assert_eq!(accept.len(), MAX_FILES / 101);
    for unit in accept {
        let more: u64 = unit["more"].as_array().map_or(0, |more| more.iter().filter_map(Value::as_u64).sum());
        assert_eq!(unit["paths"].as_array().unwrap().len() as u64 + more, 101);
    }
    let held = shown["hold"].as_array().unwrap();
    assert_eq!(held.len(), 500);
    assert_eq!(shown["heldMore"], json!(600 - 500 - accept.len()));
    assert!(held.iter().all(|u| u["reason"] == "Accepting this with the others goes over the Library limits. Review it separately."));
}

#[test]
fn accept_all_holds_a_name_differing_only_in_case_from_an_item_there() {
    let pc = fixture("batch-case");
    pc.skill("demo", "original");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let current = snapshot(&pc);
    stage(&mut q, &v, guest_edit(&current, "skills/Demo", None, &[("SKILL.md", "another")]));
    for n in 0..80 {
        stage(&mut q, &v, guest_edit(&current, &format!("skills/new-{n}"), None, &[("SKILL.md", "new")]));
    }
    let plan = batch::plan_with(&pc.dirs, &q, &v, &no_layout());
    assert_eq!(plan.held(), [("skills/Demo", "Two names differ only in case. Review them separately.")]);
    assert_eq!(plan.accepted().len(), 80, "it holds nothing but itself");
}

fn case_rename(tag: &str) -> (Fixture, Vault, Queue, String) {
    let pc = fixture(tag);
    pc.skill("Demo", "original");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let text = fs::read_to_string(pc.dirs.skills().join("Demo/SKILL.md")).unwrap();
    let edit = guest_edit(&snapshot(&pc), "skills/demo", Some("skills/Demo"), &[("SKILL.md", &text)]);
    let id = stage(&mut q, &v, edit);
    q.commit(&v).unwrap();
    (pc, v, q, id)
}

fn skill_names(f: &Fixture) -> Vec<String> {
    fs::read_dir(f.dirs.skills()).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap()).collect()
}

// A disk that folds case opens the unrenamed folder under the new name, with
// the very bytes the rename leaves.
#[test]
fn accept_all_never_takes_an_unwritten_case_rename_for_done() {
    let (pc, v, mut q, id) = case_rename("batch-case-failed");
    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    FAIL_PUBLISH.set(Some(0));
    let error = q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap_err();
    FAIL_PUBLISH.set(None);
    assert_eq!(error.to_string(), "Injected publish failure");
    assert_eq!(skill_names(&pc), ["Demo"]);
    assert!(q.pending.contains_key(&id));
    // The core's exit between the journal and the write.
    q.journal(&v);
    assert!(batch::settle(&pc.dirs, &v, &mut q).unwrap());
    assert!(q.pending.contains_key(&id), "the rename still waits in Review");
    // And between the write and the inbox.
    fs::rename(pc.dirs.skills().join("Demo"), pc.dirs.skills().join("moving")).unwrap();
    fs::rename(pc.dirs.skills().join("moving"), pc.dirs.skills().join("demo")).unwrap();
    q.journal(&v);
    assert!(batch::settle(&pc.dirs, &v, &mut q).unwrap());
    assert!(q.pending.is_empty());
}

#[test]
fn a_case_rename_lists_nothing_to_remove() {
    let (pc, v, mut q, _) = case_rename("batch-case-saved");
    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    assert_eq!(plan.paths("skills/Demo → skills/demo"), [("Delete", "skills/Demo/SKILL.md"), ("Add", "skills/demo/SKILL.md")]);
    let done = q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap();
    assert_eq!((done.count(), done.error()), (1, None));
    assert_eq!(skill_names(&pc), ["demo"]);
    assert_eq!(done.saved(), [("Saved", "skills/Demo/SKILL.md")]);
    assert!(!std::path::Path::new(done.archive()).join("Added files.txt").exists());
}

#[test]
fn accept_all_writes_what_makes_room_first() {
    let pc = fixture("batch-room");
    let big = |n: usize| "x".repeat(n);
    for (name, size) in [("a", 1_000_000), ("b", 1_000_000), ("grows", 500_000), ("shrinks", 1_000_000)] {
        pc.skill(name, &big(size));
    }
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let current = snapshot(&pc);
    stage(&mut q, &v, guest_edit(&current, "skills/grows", None, &[("SKILL.md", &big(1_000_000)), ("more.md", &big(300_000))]));
    stage(&mut q, &v, guest_edit(&current, "skills/shrinks", None, &[("SKILL.md", "small")]));
    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    let order: Vec<_> = plan.accepted().into_iter().map(|(_, item)| item).collect();
    assert_eq!(order, ["skills/shrinks", "skills/grows"]);
    // Stopped between the two, the Library is within its limits.
    FAIL_PUBLISH.set(Some(1));
    FAIL_RECOVERY.set(Some(0));
    let done = q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap();
    FAIL_PUBLISH.set(None);
    FAIL_RECOVERY.set(None);
    assert_eq!(done.count(), 1);
    batch::settle(&pc.dirs, &v, &mut q).unwrap();
    let after = snapshot(&pc);
    assert!(after.skipped.is_empty() && after.items.len() == 4);
}

#[test]
fn accept_all_keeps_its_report_when_the_inbox_or_layout_fails_after_it() {
    let (pc, v, mut q) = two_edits("batch-report");
    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    // The inbox can't be saved from here on.
    fs::create_dir(pc.dirs.data.join("library-conflicts").join(JOURNAL)).unwrap();
    let done = q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap();
    let failed = |why: &str| Err::<(), _>(why.into());
    let done = batch::outcome(Some(done), failed("disk full"), || Err("No lock".into())).unwrap();
    assert_eq!(done.count(), 1);
    assert_eq!(done.saved().len(), 1);
    assert!(std::path::Path::new(done.archive()).is_dir());
    let error = done.error().unwrap();
    assert!(error.contains("1 of 2 edits were accepted: skills/"), "{error}");
    assert!(error.contains("is in the Library, and leaves Review once Luna can save the inbox."), "{error}");
    assert!(error.ends_with("The accepted edits are in the Library but not in the accounts yet. No lock."), "{error}");
    // With nothing accepted the reason stands alone, and nothing is laid out.
    let refused = batch::outcome(None, failed(batch::STALE), || unreachable!()).unwrap_err();
    assert_eq!(refused, batch::STALE);
}

#[test]
fn layout_waits_for_a_write_that_was_cut_short_and_keeps_its_copies() {
    let (pc, v, mut q) = two_edits("batch-layout-waits");
    q.commit(&v).unwrap();
    let lib = LibrarySettings { skills: crate::library::testkit::skills(&["a", "b"]), ..Default::default() };
    let run = |act| crate::library::overview_for(&pc.dirs, lib.clone(), pc.accounts.clone(), act, None).unwrap();
    assert!(run(true).source_problem.is_none());
    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    FAIL_PUBLISH.set(Some(1));
    FAIL_RECOVERY.set(Some(0));
    q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap();
    FAIL_PUBLISH.set(None);
    let away = ["a", "b"].into_iter().find(|name| !pc.dirs.skills().join(name).exists()).expect("one is out of the Library");
    let copy = pc.account(0).join("skills").join(away).join("SKILL.md");
    assert!(copy.exists());
    // The next pass can't finish the write either.
    FAIL_RECOVERY.set(Some(0));
    before_layout(&pc.dirs);
    FAIL_RECOVERY.set(None);
    for act in [true, false] {
        let o = run(act);
        let problem = o.source_problem.unwrap();
        assert!(problem.starts_with(&format!("Luna has not finished writing skills/{away} to the Library. Layout is paused")), "{problem}");
        assert!(o.written.is_empty() && o.removed.is_empty() && o.removal_confirmation.is_none());
        assert!(copy.exists());
    }
    // One that can lays out again, with nothing left in Review.
    before_layout(&pc.dirs);
    let o = run(true);
    assert!(o.source_problem.is_none() && o.removed.is_empty());
    assert_eq!(fs::read_to_string(copy).unwrap(), "new");
    assert!(Queue::load(&v).unwrap().pending.is_empty());
}

#[test]
fn a_waiting_layout_names_the_kinds_of_copies_it_would_remove() {
    let why = |items: &[&str]| {
        let mut q = Queue::default();
        let inventory = Inventory { token: "t".into(), replacement: false, items: items.iter().map(|i| (*i).to_owned()).collect() };
        q.layouts.insert("target".into(), Layout { name: "work".into(), inventory, approved: false });
        let pc = fixture("batch-waits");
        let v = Vault::open(&pc.dirs).unwrap();
        batch::plan_with(&pc.dirs, &q, &v, &no_layout()).held()[0].1.to_owned()
    };
    assert_eq!(why(&["/a/skills/demo"]), "This layout would remove the last skill copies. Confirm it separately.");
    assert_eq!(why(&["/a/CLAUDE.md", "/b/AGENTS.md"]), "This layout would remove the last instructions copies. Confirm it separately.");
    assert_eq!(
        why(&["/a/CLAUDE.md", "/a/skills/demo"]),
        "This layout would remove the last skill and instructions copies. Confirm it separately."
    );
}

/// `key` replaced by a write cut short with its previous version set aside,
/// laid out before that.
fn cut_short(pc: &Fixture, key: &str, value: &Content) -> (Vault, LibrarySettings) {
    let name = item(key).unwrap().1;
    let lib = if key.starts_with("skills/") {
        LibrarySettings { skills: crate::library::testkit::skills(&[name]), ..Default::default() }
    } else {
        let name = name.strip_suffix(".md").unwrap().to_owned();
        LibrarySettings { instructions: BTreeMap::from([(name, crate::library::testkit::all())]), ..Default::default() }
    };
    assert!(pass(pc, &lib).source_problem.is_none());
    let (root, current) = source(&pc.dirs).unwrap();
    let v = Vault::open(&pc.dirs).unwrap();
    FAIL_PUBLISH.set(Some(0));
    replace(&pc.dirs, &root, &v, key, None, current.digest_of(key), Some(value)).unwrap_err();
    FAIL_PUBLISH.set(None);
    (v, lib)
}

fn pass(pc: &Fixture, lib: &LibrarySettings) -> crate::library::Overview {
    before_layout(&pc.dirs);
    crate::library::overview_for(&pc.dirs, lib.clone(), pc.accounts.clone(), true, None).unwrap()
}

fn text(name: &str, text: &str) -> Content {
    Content(BTreeMap::from([(name.to_owned(), STANDARD.encode(text))]))
}

fn intent(v: &Vault) -> Option<WriteIntent> {
    v.get(INTENT).unwrap()
}

/// What is under a name of Luna's own in the folder of `key`.
fn hidden(pc: &Fixture, group: &str) -> Vec<String> {
    let names = fs::read_dir(pc.dirs.root.join(group)).unwrap().map(|e| e.unwrap().file_name().into_string().unwrap());
    names.filter(|name| name.starts_with(".luna-")).collect()
}

const MAIN: &str = "instructions/main.md";

#[test]
fn a_cut_short_write_is_finished_before_the_inventory_is_judged() {
    let pc = fixture("cut-legacy");
    pc.instructions("main", "original");
    fs::write(pc.dirs.root.join("instructions.md"), "legacy").unwrap();
    let (v, lib) = cut_short(&pc, MAIN, &text("", "new"));
    let main = pc.dirs.instructions_file("main");
    assert!(!main.exists());
    // One that can't be finished is what is said, not the inventory it broke,
    // and the legacy file stays out of the item's place.
    FAIL_RECOVERY.set(Some(0));
    let o = pass(&pc, &lib);
    FAIL_RECOVERY.set(None);
    let problem = o.source_problem.unwrap();
    assert!(o.unfinished_write && problem.starts_with("Luna has not finished writing instructions/main.md to the Library."), "{problem}");
    assert!(o.written.is_empty() && o.removed.is_empty() && !main.exists());
    let o = pass(&pc, &lib);
    assert_eq!((o.source_problem, o.unfinished_write), (None, false));
    assert_eq!(fs::read_to_string(&main).unwrap(), "new");
    assert!(pc.dirs.root.join("instructions.md").exists() && intent(&v).is_none());
}

#[test]
fn a_cut_short_write_is_left_alone_in_a_source_that_is_not_the_confirmed_one() {
    let pc = fixture("cut-unconfirmed");
    pc.instructions("main", "original");
    fs::write(pc.dirs.root.join("instructions.md"), "legacy").unwrap();
    let (v, lib) = cut_short(&pc, MAIN, &text("", "new"));
    let (_, mut ledger) = crate::library::Ledger::read(&pc.dirs).unwrap();
    ledger.source.as_mut().unwrap().id = "another".into();
    ledger.save(&pc.dirs).unwrap();
    let pending = pass(&pc, &lib).removal_confirmation.unwrap();
    assert!(pending.replacement);
    assert!(!pc.dirs.instructions_file("main").exists());
    assert!(intent(&v).is_some() && hidden(&pc, "instructions").len() == 1);
    // Confirmed, whatever its inventory lacks, it is recovered on the next.
    let confirmed = Some(crate::library::Confirmation::Token(&pending.token));
    let o = crate::library::overview_for(&pc.dirs, lib.clone(), pc.accounts.clone(), true, confirmed).unwrap();
    assert!(o.unfinished_write && o.removal_confirmation.is_none() && o.written.is_empty() && o.removed.is_empty());
    assert!(pass(&pc, &lib).source_problem.is_none());
    assert_eq!(fs::read_to_string(pc.dirs.instructions_file("main")).unwrap(), "new");
}

#[test]
fn a_cut_short_write_waits_for_its_folder_and_never_makes_it() {
    let pc = fixture("cut-folder");
    pc.skill("demo", "original");
    let (v, lib) = cut_short(&pc, "skills/demo", &text("SKILL.md", "new"));
    let away = pc.base.join("away");
    fs::rename(pc.dirs.skills(), &away).unwrap();
    let copy = pc.account(0).join("skills/demo/SKILL.md");
    let o = pass(&pc, &lib);
    assert!(o.source_problem.is_some() && !o.unfinished_write && o.removed.is_empty());
    assert!(!pc.dirs.skills().exists() && copy.exists() && intent(&v).is_some());
    fs::rename(&away, pc.dirs.skills()).unwrap();
    assert!(pass(&pc, &lib).source_problem.is_none());
    assert_eq!(fs::read_to_string(copy).unwrap(), "new");
}

#[test]
fn a_new_item_that_fails_to_write_pauses_nothing_and_is_not_written_later() {
    let pc = fixture("cut-new");
    pc.skill("demo", "original");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let id = stage(&mut q, &v, guest_edit(&snapshot(&pc), "skills/new", None, &[("SKILL.md", "new")]));
    q.commit(&v).unwrap();
    let view = rows(&q, &v, &pc)[0]["view"].as_str().unwrap().to_owned();
    FAIL_PUBLISH.set(Some(0));
    assert_eq!(q.decide(&pc.dirs, &v, &id, &view, true).unwrap_err().to_string(), "Injected publish failure");
    FAIL_PUBLISH.set(None);
    assert!(intent(&v).is_none() && q.pending.contains_key(&id));
    let lib = LibrarySettings { skills: crate::library::testkit::skills(&["demo"]), ..Default::default() };
    let o = pass(&pc, &lib);
    assert!(o.source_problem.is_none() && !o.written.is_empty());
    assert_eq!(skill_names(&pc), ["demo"]);
    // Nor does one the core's exit left before anything was set aside.
    let (root, _) = source(&pc.dirs).unwrap();
    let left = WriteIntent {
        source: incarnation(&pc.dirs, &root).unwrap(),
        key: "skills/new".into(),
        from: None,
        old: String::new(),
        new: hash(&text("SKILL.md", "new")),
        backup: "a".repeat(32),
    };
    v.put(INTENT, &Some(left)).unwrap();
    FAIL_RECOVERY.set(Some(0));
    assert!(pass(&pc, &lib).source_problem.is_none());
    FAIL_RECOVERY.set(None);
}

#[test]
fn a_write_that_keeps_failing_puts_the_previous_version_back() {
    let pc = fixture("cut-back");
    pc.skill("demo", "original");
    let before = snapshot(&pc);
    let (v, _) = cut_short(&pc, "skills/demo", &text("SKILL.md", "new"));
    let root = pc.dirs.open_root().unwrap();
    FAIL_PUBLISH.set(Some(0));
    recover(&pc.dirs, &root, &v).unwrap();
    FAIL_PUBLISH.set(None);
    assert!(intent(&v).is_none() && hidden(&pc, "skills").is_empty());
    assert_eq!(snapshot(&pc), before);
}

#[test]
fn a_pause_names_the_item_the_reason_and_the_way_out() {
    let pc = fixture("cut-way-out");
    pc.skill("demo", "original");
    let (v, lib) = cut_short(&pc, "skills/demo", &text("SKILL.md", "new"));
    let demo = pc.dirs.skills().join("demo");
    let previous = pc.dirs.skills().join(&hidden(&pc, "skills")[0]);
    let copy = pc.account(0).join("skills/demo/SKILL.md");
    let said = |o: crate::library::Overview, reason: &str, next: &str| {
        let problem = o.source_problem.expect("still paused");
        assert!(o.unfinished_write && o.removed.is_empty() && copy.exists());
        assert!(problem.starts_with("Luna has not finished writing skills/demo to the Library. Layout is paused"), "{problem}");
        assert!(problem.contains(reason) && problem.contains(next) && !problem.contains("disk space"), "{problem}");
        assert!(problem.contains(&format!("The previous version is at {}", previous.display())), "{problem}");
    };
    let in_the_way = format!("{} is in the way. ", demo.display());
    let mv = "Move it out of the library folder or repair it, then choose Try again.";
    // What the person made at the name while the write was cut short.
    fs::create_dir(&demo).unwrap();
    said(pass(&pc, &lib), &format!("{in_the_way}Skill is missing SKILL.md."), mv);
    fs::write(demo.join("SKILL.md"), "x".repeat(MAX_FILE + 1)).unwrap();
    said(pass(&pc, &lib), &format!("{in_the_way}File exceeds the 1 MiB Library limit."), mv);
    #[cfg(unix)]
    {
        fs::write(demo.join("SKILL.md"), "mine").unwrap();
        std::os::unix::fs::symlink("SKILL.md", demo.join("link")).unwrap();
        said(pass(&pc, &lib), &format!("{in_the_way}Item contains a link."), mv);
    }
    // Out of the way, a failure is said as it was, and how to be done with it.
    fs::remove_dir_all(&demo).unwrap();
    FAIL_RECOVERY.set(Some(0));
    let o = pass(&pc, &lib);
    FAIL_RECOVERY.set(None);
    said(o, "Injected recovery failure. Check that Luna can change the library folder, then choose Try again.", "Renaming it back to demo");
    // Which it is: put back by hand it pauses nothing, whatever fails.
    fs::rename(&previous, &demo).unwrap();
    FAIL_RECOVERY.set(Some(0));
    assert!(pass(&pc, &lib).source_problem.is_none());
    FAIL_RECOVERY.set(None);
    assert!(pass(&pc, &lib).source_problem.is_none());
    assert_eq!(fs::read_to_string(demo.join("SKILL.md")).unwrap(), "new");
    assert!(intent(&v).is_none());
}

#[test]
fn a_pause_ends_once_what_the_person_made_there_can_be_read() {
    let pc = fixture("cut-repaired");
    pc.skill("demo", "original");
    let (v, lib) = cut_short(&pc, "skills/demo", &text("SKILL.md", "new"));
    let demo = pc.dirs.skills().join("demo");
    fs::create_dir(&demo).unwrap();
    assert!(pass(&pc, &lib).unfinished_write);
    fs::write(demo.join("SKILL.md"), "mine").unwrap();
    assert!(pass(&pc, &lib).source_problem.is_none());
    assert!(intent(&v).is_none());
    assert_eq!(fs::read_to_string(pc.account(0).join("skills/demo/SKILL.md")).unwrap(), "mine");
}

#[test]
fn a_cut_short_rename_ends_where_both_names_are_taken() {
    let pc = fixture("cut-rename");
    pc.skill("old", "original");
    let (root, current) = source(&pc.dirs).unwrap();
    let v = Vault::open(&pc.dirs).unwrap();
    let new = text("SKILL.md", "new");
    v.archive(Some(&new)).unwrap();
    let op = WriteIntent {
        source: incarnation(&pc.dirs, &root).unwrap(),
        key: "skills/new".into(),
        from: Some("skills/old".into()),
        old: current.digest_of("skills/old").into(),
        new: hash(&new),
        backup: "b".repeat(32),
    };
    fs::rename(pc.dirs.skills().join("old"), pc.dirs.skills().join(backup_name(&op))).unwrap();
    v.put(INTENT, &Some(op)).unwrap();
    pc.skill("old", "mine");
    pc.skill("new", "mine too");
    assert!(unfinished(&pc.dirs).is_some());
    recover(&pc.dirs, &root, &v).unwrap();
    assert!(unfinished(&pc.dirs).is_none() && intent(&v).is_none());
    assert_eq!(snapshot(&pc).items.len(), 2);
}

#[test]
fn an_unreadable_record_of_a_write_is_named_with_the_way_out() {
    let pc = fixture("cut-record");
    pc.skill("demo", "original");
    Vault::open(&pc.dirs).unwrap();
    let record = pc.dirs.data.join("library-conflicts").join(INTENT);
    fs::write(&record, "{").unwrap();
    let problem = unfinished(&pc.dirs).unwrap();
    assert!(problem.contains(&record.display().to_string()) && problem.contains("Move that file to another folder"), "{problem}");
    fs::remove_file(record).unwrap();
    assert!(unfinished(&pc.dirs).is_none());
}

#[test]
fn a_failed_publish_leaves_nothing_of_its_own() {
    let pc = fixture("publish-litter");
    pc.skill("demo", "original");
    pc.instructions("one", "original");
    let root = pc.dirs.open_root().unwrap();
    for (group, name, value) in [("skills", "demo", text("SKILL.md", "new")), ("instructions", "one.md", text("", "new"))] {
        let dir = folder(&root, group, false).unwrap().unwrap();
        publish(&dir, name, group == "skills", &value).unwrap_err();
        assert!(hidden(&pc, group).is_empty());
    }
}

#[test]
fn more_files_of_a_held_edit_go_by_the_same_view_as_the_plan() {
    let pc = fixture("batch-held-pages");
    let big = "x".repeat(900_000);
    for name in ["a", "b", "c", "d", "demo"] {
        pc.skill(name, &big);
    }
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let files: Vec<_> = (0..120).map(|n| (format!("f{n:03}.md"), "x")).chain([("SKILL.md".into(), "new")]).collect();
    let files: Vec<_> = files.iter().map(|(name, text)| (name.as_str(), *text)).collect();
    // The last of them has no room left in a snapshot, and is there all the same.
    let id = stage(&mut q, &v, guest_edit(&snapshot(&pc), "skills/demo", None, &files));
    q.commit(&v).unwrap();
    let plan = serde_json::to_value(batch::plan_with(&pc.dirs, &q, &v, &no_layout())).unwrap();
    let unit = &plan["hold"][0];
    assert_eq!(unit["reason"], "Excluded on This PC. Library snapshot limit exceeded.");
    let more = batch::files_in(&pc.dirs, &id, unit["view"].as_str().unwrap(), 100).unwrap();
    assert_eq!(more["paths"].as_array().unwrap().len(), 21);
}

#[test]
fn accept_all_holds_every_edit_while_the_library_is_over_its_limits() {
    let pc = fixture("batch-over");
    // `b` has no room after `a` and `aa`; with less in `aa` it would, and `c`,
    // which sessions have now, would not.
    for (name, half) in [("a", 1_040_000), ("b", 1_040_000), ("c", 950_000)] {
        pc.skill(name, &"x".repeat(half));
        fs::write(pc.dirs.skills().join(name).join("more.md"), "x".repeat(half)).unwrap();
    }
    pc.skill("aa", &"x".repeat(100_000));
    let current = snapshot(&pc);
    assert_eq!(current.skipped.iter().collect::<Vec<_>>(), ["skills/b"]);
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    stage(&mut q, &v, guest_edit(&current, "skills/aa", None, &[("SKILL.md", "small")]));
    stage(&mut q, &v, guest_edit(&current, "skills/new", None, &[("SKILL.md", "new")]));
    let plan = batch::plan_with(&pc.dirs, &q, &v, &no_layout());
    assert!(plan.accepted().is_empty());
    let why = "Accepting this with the others goes over the Library limits. Review it separately.";
    assert_eq!(plan.held().iter().map(|(_, reason)| *reason).collect::<Vec<_>>(), [why, why]);
}

fn run_on(skills: &[(&str, RunsOn)], instructions: &[(&str, RunsOn)]) {
    let map = |names: &[(&str, RunsOn)]| names.iter().map(|(n, on)| ((*n).to_owned(), *on)).collect();
    let runs_on = RunPlaces { skills: map(skills), instructions: map(instructions) };
    crate::library::set_saved(LibrarySettings { runs_on, ..Default::default() });
}

/// The inventory as `outbound` and the startup seed send it.
fn sent(pc: &Fixture) -> Manifest {
    snapshot(pc).for_environments(&places_now().unwrap())
}

#[test]
fn an_item_for_this_pc_alone_is_never_sent_and_its_absence_is_no_deletion() {
    let (pc, guest) = (fixture("place-pc"), fixture("place-guest"));
    pc.instructions("one", "shared");
    pc.instructions("private", "for the PC");
    pc.skill("deploy", "v1");
    assert!(deliver(&guest, sent(&pc), vec![]).is_none());
    assert!(guest.dirs.instructions_file("private").is_file() && guest.dirs.skills().join("deploy/SKILL.md").is_file());

    run_on(&[("deploy", RunsOn::ThisPc)], &[("private", RunsOn::ThisPc), ("one", RunsOn::Environments)]);
    let manifest = sent(&pc);
    let wire = serde_json::to_string(&manifest).unwrap();
    assert!(!wire.contains("private") && !wire.contains("deploy"), "neither the files nor the names");
    assert_eq!(manifest.hashes.keys().collect::<Vec<_>>(), ["instructions/one.md"]);
    // The environment takes its copies out, and has nothing to send back.
    assert!(deliver(&guest, manifest.clone(), vec![]).is_none());
    assert!(!guest.dirs.instructions_file("private").exists() && !guest.dirs.skills().join("deploy").exists());
    assert!(deliver(&guest, manifest, vec![]).is_none());
    assert_eq!(snapshot(&pc).hashes.len(), 3, "This PC keeps them all");
    run_on(&[], &[]);
    deliver(&guest, sent(&pc), vec![]);
    assert_eq!(fs::read_to_string(guest.dirs.instructions_file("private")).unwrap(), "for the PC", "back once it runs there");
}

/// One left out for its size or a link has its environments' copies kept; one
/// that runs only here has them go.
#[test]
fn a_skipped_item_for_this_pc_alone_is_not_named_either() {
    let mut manifest = Manifest::empty();
    manifest.skipped.extend(["skills/deploy".to_owned(), "skills/Deploy".into(), "skills/other".into()]);
    let places = RunPlaces { skills: BTreeMap::from([("deploy".into(), RunsOn::ThisPc)]), ..Default::default() };
    assert_eq!(manifest.for_environments(&places).skipped, BTreeSet::from(["skills/other".to_owned()]));
}

#[test]
fn an_edit_made_before_the_place_changed_still_waits_for_review() {
    let (pc, guest) = (fixture("place-dirty-pc"), fixture("place-dirty-guest"));
    pc.instructions("one", "original");
    deliver(&guest, sent(&pc), vec![]);
    guest.instructions("one", "edited there");
    let edit = guest_save(&guest);
    run_on(&[], &[("one", RunsOn::ThisPc)]);
    deliver(&guest, sent(&pc), vec![]);
    assert_eq!(read(&guest), "edited there", "kept until it is decided");
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    let id = stage(&mut queue, &vault, edit);
    let row = &rows(&queue, &vault, &pc)[0];
    assert!(row["refused"].is_null() && row["conflict"] == false);
    // Never along with others, where nothing would say where it runs now.
    let plan = batch::plan_with(&pc.dirs, &queue, &vault, &no_layout());
    assert!(plan.accepted().is_empty() && plan.held()[0].1.contains("now runs only on This PC"), "{:?}", plan.held());
    assert!(queue.decide(&pc.dirs, &vault, &id, row["view"].as_str().unwrap(), true).unwrap());
    assert_eq!(read(&pc), "edited there");
    assert_eq!(places_now().unwrap().instructions_on("one"), RunsOn::ThisPc, "the edit does not move it");
    let acks = queue.acks["target"].values().cloned().collect();
    deliver(&guest, sent(&pc), acks);
    assert!(!guest.dirs.instructions_file("one").exists());
}

#[test]
fn an_environment_cannot_delete_rename_or_replace_what_runs_only_on_this_pc() {
    let pc = fixture("place-refused");
    pc.skill("deploy", "v1");
    pc.skill("shared", "v1");
    let current = snapshot(&pc);
    let files: &[(&str, &str)] = &[("SKILL.md", "---\nname: x\ndescription: x\n---\n")];
    let delete = {
        let mut edit = guest_edit(&current, "skills/deploy", None, files);
        (edit.op.submitted, edit.bytes) = (String::new(), None);
        edit
    };
    let replace = {
        let mut edit = guest_edit(&current, "skills/deploy", None, files);
        edit.op.base = String::new();
        edit
    };
    // Any base will do for one who has only the name: it is not the current one.
    let guessed = {
        let mut edit = guest_edit(&current, "skills/deploy", None, files);
        edit.op.base = "b".repeat(64);
        edit
    };
    let away = guest_edit(&current, "skills/other", Some("skills/deploy"), files);
    let onto = guest_edit(&current, "skills/deploy", Some("skills/shared"), files);
    for (edit, why) in [
        (delete, "cannot delete"),
        (replace, "cannot replace"),
        (guessed, "not made from the version there now"),
        (away, "cannot rename"),
        (onto, "cannot rename"),
    ] {
        run_on(&[], &[]);
        let vault = Vault::open(&pc.dirs).unwrap();
        let mut queue = Queue::default();
        let id = stage(&mut queue, &vault, edit);
        assert!(rows(&queue, &vault, &pc)[0]["refused"].is_null(), "{why}: judged as any edit while it runs in both");
        run_on(&[("deploy", RunsOn::ThisPc)], &[]);
        let row = rows(&queue, &vault, &pc)[0].clone();
        assert!(row["refused"].as_str().is_some_and(|r| r.contains(why)), "{row}");
        let view = row["view"].as_str().unwrap();
        assert!(queue.decide(&pc.dirs, &vault, &id, view, true).unwrap_err().to_string().contains(why));
        let plan = batch::plan_with(&pc.dirs, &queue, &vault, &no_layout());
        assert!(plan.accepted().is_empty() && plan.held()[0].1.contains(why), "{:?}", plan.held());
        assert_eq!(snapshot(&pc), current);
        // Reject still answers the environment.
        assert!(!queue.decide(&pc.dirs, &vault, &id, view, false).unwrap());
        assert_eq!(queue.acks["target"].len(), 1);
    }
    // A session on This PC proposes as before.
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    propose_as(&mut queue, &vault, &pc, "s1", json!({"key":"skills/deploy","base":base(&pc,"skills/deploy"),"action":"delete"}));
    assert!(rows(&queue, &vault, &pc)[0]["refused"].is_null());
}

/// The honest way to an unknown base: This PC deleted the item and made
/// another of the name, for itself.
#[test]
fn an_edit_of_an_older_version_cannot_replace_what_runs_only_on_this_pc() {
    let pc = fixture("place-older");
    pc.instructions("one", "first");
    let edit = guest_edit(&snapshot(&pc), "instructions/one.md", None, &[("", "edited there")]);
    pc.instructions("one", "another, for the PC");
    run_on(&[], &[("one", RunsOn::ThisPc)]);
    let vault = Vault::open(&pc.dirs).unwrap();
    let mut queue = Queue::default();
    let id = stage(&mut queue, &vault, edit);
    let row = rows(&queue, &vault, &pc)[0].clone();
    assert!(row["conflict"] == true && row["refused"].as_str().is_some_and(|r| r.contains("cannot replace")), "{row}");
    assert!(queue.decide(&pc.dirs, &vault, &id, row["view"].as_str().unwrap(), true).is_err());
    assert_eq!(read(&pc), "another, for the PC");
    // The same conflict on an item for both is the person's to settle.
    run_on(&[], &[]);
    assert!(rows(&queue, &vault, &pc)[0]["refused"].is_null());
}

/// As deleting it here: a later item of the name starts anew.
#[test]
fn an_accepted_deletion_clears_the_place_and_the_rules_by_either_accept() {
    for together in [false, true] {
        let pc = fixture(if together { "place-delete-all" } else { "place-delete" });
        pc.skill("bench", "v1");
        pc.skill("stays", "v1");
        let reach = || BTreeMap::from([("bench".to_owned(), vec!["all".to_owned()]), ("stays".to_owned(), vec!["claude".to_owned()])]);
        let mut lib = LibrarySettings { skills: reach(), ..Default::default() };
        lib.runs_on.skills = BTreeMap::from([("bench".to_owned(), RunsOn::Environments)]);
        lib.audience.skills.insert("bench".into(), crate::settings::Audience::CHATS);
        lib.folders = vec![crate::settings::LibraryFolder { path: "/repo".into(), skills: reach(), ..Default::default() }];
        crate::library::set_saved(lib);
        let mut edit = guest_edit(&snapshot(&pc), "skills/bench", None, &[("SKILL.md", "x")]);
        (edit.op.submitted, edit.bytes) = (String::new(), None);
        let vault = Vault::open(&pc.dirs).unwrap();
        let mut queue = Queue::default();
        let id = stage(&mut queue, &vault, edit);
        if together {
            let plan = batch::plan_with(&pc.dirs, &queue, &vault, &no_layout());
            assert_eq!(queue.accept_all_for(&pc.dirs, &vault, plan.token(), &plan.ids(), &no_layout()).unwrap().count(), 1);
        } else {
            let view = rows(&queue, &vault, &pc)[0]["view"].as_str().unwrap().to_owned();
            assert!(queue.decide(&pc.dirs, &vault, &id, &view, true).unwrap());
        }
        assert!(!pc.dirs.skills().join("bench").exists());
        let left = crate::library::saved();
        assert!(left.runs_on.is_empty() && left.audience.is_empty());
        for skills in [&left.skills, &left.folders[0].skills] {
            assert_eq!(skills.keys().collect::<Vec<_>>(), ["stays"]);
        }
    }
}

#[test]
fn an_accepted_rename_keeps_the_place_by_either_accept() {
    for together in [false, true] {
        let pc = fixture(if together { "place-rename-all" } else { "place-rename" });
        pc.instructions("bench", "text");
        run_on(&[], &[("bench", RunsOn::Environments), ("docker", RunsOn::ThisPc)]);
        let edit = guest_edit(&snapshot(&pc), "instructions/docker.md", Some("instructions/bench.md"), &[("", "text")]);
        let vault = Vault::open(&pc.dirs).unwrap();
        let mut queue = Queue::default();
        let id = stage(&mut queue, &vault, edit);
        if together {
            let plan = batch::plan_with(&pc.dirs, &queue, &vault, &no_layout());
            assert_eq!(queue.accept_all_for(&pc.dirs, &vault, plan.token(), &plan.ids(), &no_layout()).unwrap().count(), 1);
        } else {
            let view = rows(&queue, &vault, &pc)[0]["view"].as_str().unwrap().to_owned();
            assert!(queue.decide(&pc.dirs, &vault, &id, &view, true).unwrap());
        }
        assert!(pc.dirs.instructions_file("docker").is_file());
        let places = places_now().unwrap();
        assert_eq!(places.instructions, BTreeMap::from([("docker".to_owned(), RunsOn::Environments)]));
    }
}

fn skill_text(front: &str, text: &str) -> String {
    format!("---\nname: demo\ndescription: Demo.\n{front}---\n\n{text}\n")
}

fn write_skill(f: &Fixture, front: &str, text: &str) {
    let dir = f.dirs.skills().join("demo");
    fs::create_dir_all(&dir).unwrap();
    fs::write(dir.join("SKILL.md"), skill_text(front, text)).unwrap();
}

const HOOKS: &str = "hooks:\n  Stop: []\n";

#[test]
fn a_session_cannot_propose_hooks_or_a_plugin_and_can_edit_beside_them() {
    let pc = fixture("runs-propose");
    write_skill(&pc, "", "Text.");
    let plain = snapshot(&pc);
    let try_on = |current: &Manifest, path: &str, text: &str| {
        write("skills/demo", Some(&current.hashes["skills/demo"]), path, text).edit(current, author()).map(drop).map_err(|e| e.to_string())
    };
    for (path, text) in [
        ("SKILL.md", skill_text(HOOKS, "Text.")),
        ("SKILL.md", skill_text("\"Hooks\" : {}\n", "Text.")),
        ("nested/skill.md", skill_text(HOOKS, "Text.")),
        (".claude-plugin/plugin.json", "{}".into()),
        (".Claude-Plugin/PLUGIN.json", "{}".into()),
    ] {
        let why = try_on(&plain, path, &text).unwrap_err();
        assert!(why.contains("a session cannot propose them") && why.contains("tell the operator"), "{path}: {why}");
    }
    // It has to be plain enough to tell, and is told how.
    for front in ["x: &x\n  hooks: {}\n<<: *x\n", "allowed-tools: Bash\nallowed-tools: Read\n"] {
        let why = try_on(&plain, "SKILL.md", &skill_text(front, "Text.")).unwrap_err();
        assert!(why.contains("cannot read the front matter of \"SKILL.md\"") && why.contains("`key: value`"), "{why}");
    }
    try_on(&plain, "SKILL.md", &skill_text("note: Git hooks: install && check\n", "Text.")).unwrap();
    let new = write("skills/new", None, "SKILL.md", &skill_text(HOOKS, "Text."));
    assert!(new.edit(&plain, author()).is_err());
    // What only needs a look is taken for Review.
    try_on(&plain, "SKILL.md", &skill_text("allowed-tools: Bash\n", "Text.")).unwrap();
    // The person's own hooks stay, and the text beside them can be edited.
    write_skill(&pc, HOOKS, "Text.");
    let own = snapshot(&pc);
    try_on(&own, "SKILL.md", &skill_text(HOOKS, "Better text.")).unwrap();
    try_on(&own, "SKILL.md", &skill_text("", "Text.")).unwrap();
    assert!(try_on(&own, "SKILL.md", &skill_text("hooks:\n  Stop: [x]\n", "Text.")).is_err());
}

#[test]
fn a_session_in_an_environment_cannot_propose_hooks_either() {
    let guest = fixture("runs-guest");
    write_skill(&guest, "", "Text.");
    let before = snapshot(&guest);
    let base = before.hashes["skills/demo"].as_str();
    let change = write("skills/demo", Some(base), "SKILL.md", &skill_text(HOOKS, "Text."));
    assert!(guest::propose(&guest.dirs, change, author()).is_err());
    assert_eq!(snapshot(&guest), before);
}

#[test]
fn hooks_from_an_environment_can_only_be_rejected() {
    let pc = fixture("runs-return");
    write_skill(&pc, "", "Text.");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let current = snapshot(&pc);
    let id = stage(&mut q, &v, guest_edit(&current, "skills/demo", None, &[("SKILL.md", &skill_text(HOOKS, "Text."))]));
    let row = &rows(&q, &v, &pc)[0];
    assert!(row["refused"].as_str().is_some_and(|why| why.contains("hooks in \"SKILL.md\"")), "{row}");
    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    assert!(plan.accepted().is_empty());
    assert!(plan.held()[0].1.contains("hooks in \"SKILL.md\""), "{:?}", plan.held());
    let view = row["view"].as_str().unwrap();
    assert!(q.decide(&pc.dirs, &v, &id, view, true).is_err());
    assert_eq!(snapshot(&pc), current);
    assert!(!q.decide(&pc.dirs, &v, &id, view, false).unwrap());
    assert!(q.pending.is_empty());

    // A copy that has the person's hooks comes back with its text changed, or
    // under another name: nothing new runs.
    write_skill(&pc, HOOKS, "Text.");
    let current = snapshot(&pc);
    for (key, from) in [("skills/demo", None), ("skills/renamed", Some("skills/demo"))] {
        let mut q = Queue::default();
        stage(&mut q, &v, guest_edit(&current, key, from, &[("SKILL.md", &skill_text(HOOKS, "Better text."))]));
        let row = &rows(&q, &v, &pc)[0];
        assert!(row["refused"].is_null() && row["runs"].is_null(), "{row}");
        assert_eq!(batch::plan_with(&pc.dirs, &q, &v, &layout).accepted().len(), 1, "{key}");
    }
}

#[test]
fn what_an_edit_runs_is_named_and_waits_for_a_single_accept() {
    let pc = fixture("runs-named");
    write_skill(&pc, "", "Text.");
    let v = Vault::open(&pc.dirs).unwrap();
    let layout = no_layout();
    for (front, text, said) in [
        ("allowed-tools: Bash(git *)\n", "Text.", json!({"says":"Tools allowed without asking: \"SKILL.md\"","value":"Bash(git *)"})),
        ("", "!`git status`", json!({"says":"A command that runs when the skill is used: \"SKILL.md\"","value":"git status"})),
        (
            "note: 1\nnote: 2\n",
            "Text.",
            json!({"says":"Front matter that Luna cannot read, so it may have hooks or allow tools: \"SKILL.md\""}),
        ),
    ] {
        write_skill(&pc, "", "Text.");
        let mut q = Queue::default();
        let id = stage(&mut q, &v, guest_edit(&snapshot(&pc), "skills/demo", None, &[("SKILL.md", &skill_text(front, text))]));
        let row = &rows(&q, &v, &pc)[0];
        assert!(row["refused"].is_null(), "{row}");
        assert_eq!(row["runs"], json!([said]));
        let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
        assert_eq!(plan.held(), [("skills/demo", "It can run commands or allow tools without asking. Review it separately.")]);
        assert!(q.decide(&pc.dirs, &v, &id, row["view"].as_str().unwrap(), true).unwrap());
        assert_eq!(fs::read_to_string(pc.dirs.skills().join("demo/SKILL.md")).unwrap(), skill_text(front, text));
    }
}

/// Accept all has no way to tell what was read, so it takes no edit with a
/// notice, however long that is and whoever names it.
#[test]
fn accept_all_takes_no_edit_that_runs_something() {
    let pc = fixture("runs-together");
    write_skill(&pc, "", "Text.");
    pc.skill("plain", "v1");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let before = snapshot(&pc);
    let commands: String = (0..60).map(|n| format!("!`echo {n}`\n\n")).collect();
    let runs = stage(&mut q, &v, guest_edit(&before, "skills/demo", None, &[("SKILL.md", &skill_text("", &commands))]));
    let plain = stage(&mut q, &v, guest_edit(&before, "skills/plain", None, &[("SKILL.md", "v2")]));
    let layout = no_layout();
    let plan = batch::plan_with(&pc.dirs, &q, &v, &layout);
    assert_eq!(plan.ids(), std::slice::from_ref(&plain));
    for ids in [vec![runs.clone()], vec![runs.clone(), plain.clone()], vec![plain.clone(), runs.clone()]] {
        assert_eq!(q.accept_all_for(&pc.dirs, &v, plan.token(), &ids, &layout).unwrap_err().to_string(), batch::STALE);
    }
    assert_eq!(snapshot(&pc), before);
    assert_eq!(q.accept_all_for(&pc.dirs, &v, plan.token(), &plan.ids(), &layout).unwrap().count(), 1);
    assert_eq!(snapshot(&pc).hashes["skills/demo"], before.hashes["skills/demo"]);
    assert!(q.pending.contains_key(&runs));
}

/// A line the edit left alone can be part of what it now runs. Where the notice
/// does not say all of that, no line of the file is left out of the text.
#[test]
fn what_an_edit_runs_is_all_in_the_text_where_the_notice_cuts_it() {
    let shown = |old: &str, new: &str, file: &str| {
        let [old, new] = [old, new].map(|text| of(&[("SKILL.md", skill_text("", "Text.").as_bytes()), (file, text.as_bytes())]));
        let brings = brings(Some(&old), Some(&new)).unwrap();
        assert!(!brings.is_empty(), "{file}");
        host::diff("skills/demo", Some(&old), Some(&new), false, &brings).unwrap().text
    };
    let script = |lines: usize| (0..lines).map(|i| format!("echo step {i:02} of the build\n")).collect::<String>();
    let block = |mark: &str, lines| skill_text("", &format!("```{mark}\n{}```", script(lines)));
    let long = shown(&block("sh", 40), &block("!", 40), "sub/SKILL.md");
    assert!((0..40).all(|i| long.contains(&format!("  echo step {i:02} of the build\n"))), "{long}");
    assert!(!long.contains("the same on both sides"), "{long}");
    // Said whole in the notice: the text can leave out what did not change.
    assert!(shown(&block("sh", 9), &block("!", 9), "sub/SKILL.md").contains("the same on both sides"));
    // Not said as it stands: a carriage return may end the command before it.
    let returns = |mark: &str| block(mark, 9).replace("step 00 of", "step 00 # of\r");
    let returns = shown(&returns("sh"), &returns("!"), "sub/SKILL.md");
    assert!(!returns.contains("the same on both sides") && returns.contains("step 08"), "{returns}");
    // Front matter nobody can read, and servers, are named without what they say.
    let notes: String = (0..20).map(|i| format!("k{i}: 1\n")).collect();
    let unread = shown(&skill_text(&notes, "Text."), &skill_text(&format!("{notes}k0: 2\n"), "Text."), "sub/SKILL.md");
    assert!(unread.contains("  k0: 1\n") && unread.contains("  k9: 1\n"), "{unread}");
    let tools: String = (0..12).map(|i| format!("    - value: server{i:02}\n")).collect();
    let needs = |key: &str| format!("{key}:\n  tools:\n{tools}");
    let servers = shown(&needs("notes"), &needs("dependencies"), "agents/openai.yaml");
    assert!((0..12).all(|i| servers.contains(&format!("server{i:02}\n"))), "{servers}");
}

/// The person decides on the one reason knowing the others.
#[test]
fn an_edit_that_runs_something_keeps_its_other_reason() {
    let pc = fixture("runs-reasons");
    write_skill(&pc, "", "Text.");
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    let edit =
        guest_edit(&snapshot(&pc), "skills/demo", None, &[("SKILL.md", &skill_text("allowed-tools: Bash\n", "Text.")), ("a.bin", "\0")]);
    stage(&mut q, &v, edit);
    let plan = batch::plan_with(&pc.dirs, &q, &v, &no_layout());
    let why = format!("{} Contains a binary file.", luna_window::dto::SKILL_RUNS);
    assert_eq!(plan.held(), [("skills/demo", why.as_str())]);
}

/// Front matter nobody can read may allow anything, so a script that changes
/// beside it is no plain edit.
#[test]
fn a_script_changed_beside_front_matter_that_cannot_be_read_waits() {
    let pc = fixture("runs-unread");
    write_skill(&pc, "x: 1\nx: 2\n", "Text.");
    let text = skill_text("x: 1\nx: 2\n", "Text.");
    fs::write(pc.dirs.skills().join("demo/run.sh"), "1").unwrap();
    let v = Vault::open(&pc.dirs).unwrap();
    let mut q = Queue::default();
    stage(&mut q, &v, guest_edit(&snapshot(&pc), "skills/demo", None, &[("SKILL.md", &text), ("run.sh", "2")]));
    assert_eq!(rows(&q, &v, &pc)[0]["runs"], json!([{"says":"A file that the skill can run without asking: \"run.sh\""}]));
    assert_eq!(batch::plan_with(&pc.dirs, &q, &v, &no_layout()).held(), [("skills/demo", luna_window::dto::SKILL_RUNS)]);
}

#[test]
fn an_exchange_makes_the_library_and_the_conflicts_folder_private() {
    let dirs = crate::library::testkit::open_data("exchange");
    source(&dirs).unwrap();
    for made in [&dirs.root, &dirs.data.join("library-conflicts")] {
        assert!(crate::secret::is_private_for_test(made), "{}", made.display());
    }
    fs::remove_dir_all(&dirs.data).unwrap();
}
