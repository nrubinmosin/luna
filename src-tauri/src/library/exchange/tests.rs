use super::*;
use crate::library::testkit::Fixture;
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
    FAIL_PUBLISH.set(true);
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

#[test]
fn layout_review_is_scoped_to_the_exact_target_inventory() {
    let pc = fixture("guest-layout");
    let mut q = Queue::default();
    let v = Vault::open(&pc.dirs).unwrap();
    let layout = |c: &str| Layout {
        name: "work".into(),
        inventory: Inventory { token: c.repeat(64), replacement: false, items: vec!["work/skills/demo".into()] },
        approved: false,
    };
    q.layouts.insert("target".into(), layout("1"));
    let entry = rows(&q, &v, &pc);
    assert!(entry[0]["diff"].as_str().unwrap().contains("work/skills/demo"));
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
    assert!(r.text.contains("2 bytes · SHA-256") && r.text.contains("+ XY"));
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
    for c in ['\u{ad}', '\u{200b}', '\u{2060}', '\u{feff}', '\u{e0001}', '\u{e007f}', '\u{fe00}', '\u{e01ef}', '\u{202e}', '\r'] {
        assert!(!escaped(&c.to_string()).contains(c));
    }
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
    FAIL_PUBLISH.set(true);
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
