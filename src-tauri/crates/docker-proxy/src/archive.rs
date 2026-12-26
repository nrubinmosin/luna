//! An image archive on its way to the engine. `rebuild` writes an uncompressed
//! tar from the entries read here, and `inspect` takes the image names from
//! that same tar, which is what the engine receives. Both reject ambiguous
//! paths, extended headers, links and legacy unnamed formats.
use crate::{Error, Result, deny, images::Tag, server::unique_json};
use serde_json::Value;
use std::collections::{BTreeMap, BTreeSet};

pub type Targets = BTreeMap<Tag, BTreeSet<String>>;

const BAD: Error = Error::Denied("invalid image archive");
pub const METADATA_KEY: &str = "the image archive's metadata has a key that is not plain ASCII";
pub const FOLDER_SIZE: &str = "the image archive has a folder with a size";
const MAX_METADATA: usize = 1024 * 1024;
const MANIFEST: &str = "manifest.json";
const INDEX: &str = "index.json";

/// The value at `key`, from an object whose keys are ASCII and spell it one
/// way only. Every key the engine knows here is ASCII.
fn member<'a>(object: &'a Value, key: &str) -> Result<&'a Value> {
    let map = object.as_object().ok_or(BAD)?;
    if map.keys().any(|k| !k.is_ascii()) {
        return deny(METADATA_KEY);
    }
    if map.keys().any(|k| k != key && k.eq_ignore_ascii_case(key)) {
        return Err(BAD);
    }
    Ok(&object[key])
}
/// The one name the engine gives an image of the index: the first of these
/// that is not empty. `null` is an empty name to it, and any other type is
/// refused.
fn index_name(annotations: &Value) -> Result<Option<&Value>> {
    let map = annotations.as_object().ok_or(BAD)?;
    let mut name = None;
    for key in ["io.containerd.image.name", "org.opencontainers.image.ref.name"] {
        match map.get(key) {
            None | Some(Value::Null) => {}
            Some(Value::String(s)) if s.is_empty() => {}
            Some(value @ Value::String(_)) => name = name.or(Some(value)),
            Some(_) => return Err(BAD),
        }
    }
    Ok(name)
}

fn names(data: &[u8], index: bool, tags: &mut Targets) -> Result<()> {
    let v: Value = unique_json(data)?;
    let entries = if index { member(&v, "manifests")? } else { &v };
    let mut add = |value: &Value, source: &Value| -> Result<()> {
        let expected = tags.entry(Tag::parse(value.as_str().ok_or(BAD)?)?).or_default();
        if let Some(raw) = source.as_str() {
            let hex = raw.trim_start_matches("blobs/sha256/").trim_start_matches("sha256:").trim_end_matches(".json");
            if hex.len() == 64 && hex.bytes().all(|c| c.is_ascii_hexdigit()) {
                expected.insert(format!("sha256:{hex}"));
            }
        }
        if tags.len() > 32 {
            return deny("too many image names");
        }
        Ok(())
    };
    for entry in entries.as_array().ok_or(BAD)? {
        if index {
            let annotations = member(entry, "annotations")?;
            if !annotations.is_null()
                && let Some(name) = index_name(annotations)?
            {
                add(name, member(entry, "digest")?)?
            }
        } else {
            let names = member(entry, "RepoTags")?;
            if !names.is_null() {
                for name in names.as_array().ok_or(BAD)? {
                    add(name, member(entry, "Config")?)?
                }
            }
        }
    }
    Ok(())
}

/// Calls `each` with the path of every entry and its bytes, `None` for a
/// folder.
fn entries<'a>(data: &'a [u8], mut each: impl FnMut(&str, Option<&'a [u8]>) -> Result<()>) -> Result<()> {
    let mut archive = tar::Archive::new(data);
    let mut seen = BTreeSet::new();
    for entry in archive.entries().map_err(|_| BAD)?.raw(true) {
        let entry = entry.map_err(|_| BAD)?;
        let ty = entry.header().entry_type();
        let path = entry.path_bytes();
        let path = std::str::from_utf8(&path).map_err(|_| BAD)?;
        let path = if ty.is_dir() { path.trim_end_matches('/') } else { path };
        if ty.is_dir() && entry.size() != 0 {
            return deny(FOLDER_SIZE);
        }
        if seen.len() >= 8192
            || (!ty.is_file() && !ty.is_dir())
            || path == "repositories"
            || path.contains('\\')
            || path.split('/').any(|p| matches!(p, "" | "." | ".."))
            || !seen.insert(path.to_owned())
        {
            return Err(BAD);
        }
        let start = usize::try_from(entry.raw_file_position()).map_err(|_| BAD)?;
        let size = usize::try_from(entry.size()).map_err(|_| BAD)?;
        let body = start.checked_add(size).and_then(|end| data.get(start..end)).ok_or(BAD)?;
        each(path, ty.is_file().then_some(body))?;
    }
    if !seen.contains(MANIFEST) || archive.into_inner().iter().any(|b| *b != 0) {
        return Err(BAD);
    }
    Ok(())
}

pub fn inspect(data: &[u8]) -> Result<Targets> {
    let mut tags = Targets::new();
    entries(data, |path, body| {
        if matches!(path, MANIFEST | INDEX) {
            let json = body.filter(|json| json.len() <= MAX_METADATA).ok_or(BAD)?;
            names(json, path == INDEX, &mut tags)?;
        }
        Ok(())
    })?;
    Ok(tags)
}

/// The same entries under headers made here: name, size and type as read, all
/// else fixed. `manifest.json` goes first, so every upload starts with the same
/// bytes.
pub fn rebuild(data: &[u8]) -> Result<Vec<u8>> {
    let mut files = Vec::new();
    entries(data, |path, body| {
        files.push((path.to_owned(), body));
        Ok(())
    })?;
    files.sort_by_key(|(path, _)| path != MANIFEST);
    let mut tar = tar::Builder::new(Vec::with_capacity(data.len() + 1024));
    for (path, body) in files {
        let mut header = tar::Header::new_ustar();
        header.set_path(&path).map_err(|_| BAD)?;
        let (kind, mode) = if body.is_some() { (tar::EntryType::Regular, 0o644) } else { (tar::EntryType::Directory, 0o755) };
        header.set_entry_type(kind);
        header.set_mode(mode);
        header.set_uid(0);
        header.set_gid(0);
        header.set_mtime(0);
        let body = body.unwrap_or_default();
        header.set_size(body.len() as u64);
        header.set_cksum();
        tar.append(&header, body).map_err(|_| BAD)?;
    }
    tar.into_inner().map_err(|_| BAD)
}
#[cfg(test)]
pub fn fixture(files: &[(&str, &str)]) -> Vec<u8> {
    let mut tar = tar::Builder::new(Vec::new());
    for (name, data) in files {
        let mut header = tar::Header::new_ustar();
        header.set_size(data.len() as u64);
        header.set_cksum();
        tar.append_data(&mut header, name, data.as_bytes()).unwrap();
    }
    tar.into_inner().unwrap()
}
#[test]
fn metadata_names_are_combined_and_unambiguous() {
    let docker = ("manifest.json", r#"[{"RepoTags":["one","two:tag"]}]"#);
    let oci = (
        "index.json",
        r#"{"manifests":[
            {"annotations":{"org.opencontainers.image.ref.name":"latest","io.containerd.image.name":"other/four"}},
            {"annotations":{"org.opencontainers.image.ref.name":"three"}}]}"#,
    );
    let tags = inspect(&fixture(&[docker, oci])).unwrap();
    assert_eq!(tags.len(), 4);
    for name in ["one", "two:tag", "three", "other/four"] {
        assert!(tags.contains_key(&Tag::parse(name).unwrap()))
    }
    for data in [
        fixture(&[docker, docker]),
        fixture(&[oci]),
        fixture(&[oci, ("repositories", "{}")]),
        fixture(&[docker, ("repositories", "{}")]),
        fixture(&[("manifest.json", r#"[{"repotags":[]}]"#)]),
        fixture(&[("manifest.json", r#"[{"RepoTags":[],"RepoTags":["foreign"]}]"#)]),
        [fixture(&[docker]), fixture(&[oci])].concat(),
        vec![0; 1024],
    ] {
        assert!(inspect(&data).is_err())
    }
}

#[test]
fn an_index_entry_has_the_one_name_the_engine_gives_it() {
    let found = |annotations: &str| {
        let index = format!(r#"{{"manifests":[{{"annotations":{{{annotations}}}}}]}}"#);
        inspect(&fixture(&[("manifest.json", "[]"), ("index.json", &index)])).map(|tags| tags.into_keys().collect::<Vec<_>>())
    };
    let is = |name: &str| vec![Tag::parse(name).unwrap()];
    let (first, second) = (r#""io.containerd.image.name":"#, r#""org.opencontainers.image.ref.name":"#);
    assert_eq!(found(&format!(r#"{first}"app:one",{second}"one""#)).unwrap(), is("app:one"));
    // The second is no name of the image then, so it need not be a valid one.
    assert_eq!(found(&format!(r#"{first}"app:one",{second}"Not A Name""#)).unwrap(), is("app:one"));
    for none in ["", r#""io.containerd.image.name":null,"#, r#""io.containerd.image.name":"","#] {
        assert_eq!(found(&format!(r#"{none}{second}"app:two""#)).unwrap(), is("app:two"));
        assert!(found(&format!(r#"{none}{second}null"#)).unwrap().is_empty());
        assert!(found(&format!(r#"{none}{second}"Not A Name""#)).is_err());
    }
    for bad in [r#""Not A Name""#, "1", "[]", "{}", "false"] {
        assert!(found(&format!(r#"{first}{bad},{second}"app:two""#)).is_err(), "{bad}");
    }
    assert!(found(&format!(r#"{first}"app:one",{second}1"#)).is_err());
}

#[test]
fn metadata_keys_are_ascii() {
    for (manifest, index) in [
        ("[{\"caf\u{e9}\":1}]", "{\"manifests\":[]}"),
        (r#"[{"caf\u00e9":1}]"#, "{\"manifests\":[]}"),
        ("[]", "{\"manifests\":[],\"caf\u{e9}\":1}"),
        ("[]", "{\"manifests\":[{\"caf\u{e9}\":1}]}"),
    ] {
        let refused = inspect(&fixture(&[("manifest.json", manifest), ("index.json", index)]));
        assert!(matches!(refused, Err(Error::Denied(METADATA_KEY))), "{manifest} {index}");
    }
    // An annotation is named freely.
    let index = "{\"manifests\":[{\"annotations\":{\"org.example.caf\u{e9}\":\"x\"}}]}";
    assert!(inspect(&fixture(&[("manifest.json", "[]"), ("index.json", index)])).unwrap().is_empty());
}

#[test]
fn a_rebuilt_archive_keeps_entries_and_nothing_of_their_headers() {
    let long = format!("blobs/{}/{}", "d".repeat(90), "f".repeat(90));
    let manifest = r#"[{"RepoTags":["one"]}]"#;
    let mut source = tar::Builder::new(Vec::new());
    let mut add = |path: &str, ty: tar::EntryType, body: &str| {
        let mut header = tar::Header::new_ustar();
        header.set_path(path).unwrap();
        header.set_entry_type(ty);
        header.set_mode(0o4777);
        header.set_uid(1000);
        header.set_mtime(1_700_000_000);
        header.set_username("someone").unwrap();
        header.set_size(body.len() as u64);
        header.set_cksum();
        source.append(&header, body.as_bytes()).unwrap();
    };
    add("a-blob", tar::EntryType::Regular, "first");
    add("blobs/", tar::EntryType::Directory, "");
    add(&long, tar::EntryType::Regular, &"x".repeat(1500));
    add("manifest.json", tar::EntryType::Regular, manifest);
    let source = source.into_inner().unwrap();
    let rebuilt = rebuild(&source).unwrap();
    assert!(rebuilt.starts_with(b"manifest.json\0"));
    let mut found = Vec::new();
    entries(&rebuilt, |path, body| {
        found.push((path.to_owned(), body.map(<[u8]>::to_vec)));
        Ok(())
    })
    .unwrap();
    assert_eq!(
        found,
        [
            ("manifest.json".to_owned(), Some(manifest.into())),
            ("a-blob".to_owned(), Some(b"first".to_vec())),
            ("blobs".to_owned(), None),
            (long, Some(vec![b'x'; 1500])),
        ]
    );
    assert_eq!(inspect(&rebuilt).unwrap(), inspect(&source).unwrap());
    for entry in tar::Archive::new(&rebuilt[..]).entries().unwrap() {
        let entry = entry.unwrap();
        let header = entry.header();
        assert_eq!((header.uid().unwrap(), header.mtime().unwrap(), header.username_bytes()), (0, 0, Some(&b""[..])));
        assert_eq!(header.mode().unwrap() & 0o7022, 0);
    }
    assert_eq!(rebuild(&rebuilt).unwrap(), rebuilt);
}

#[test]
fn a_folder_with_a_size_is_refused() {
    let mut header = tar::Header::new_ustar();
    header.set_path("folder/").unwrap();
    header.set_entry_type(tar::EntryType::Directory);
    header.set_size(512);
    header.set_cksum();
    let mut tar = tar::Builder::new(fixture(&[("manifest.json", "[]")])[..1024].to_vec());
    tar.append(&header, &[0; 512][..]).unwrap();
    let data = tar.into_inner().unwrap();
    assert!(matches!(inspect(&data), Err(Error::Denied(FOLDER_SIZE))));
    assert!(matches!(rebuild(&data), Err(Error::Denied(FOLDER_SIZE))));
}
