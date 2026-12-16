//! Inspect the same uncompressed tar that the engine will receive. Reject
//! ambiguous paths, extended headers, links and legacy unnamed formats.
use crate::{Error, Result, deny, images::Tag, server::unique_json};
use serde_json::Value;
use std::{
    collections::{BTreeMap, BTreeSet},
    io::Read,
};

pub type Targets = BTreeMap<Tag, BTreeSet<String>>;

const BAD: Error = Error::Denied("invalid image archive");
const MAX_METADATA: u64 = 1024 * 1024;

fn member<'a>(object: &'a Value, key: &str) -> Result<&'a Value> {
    let map = object.as_object().ok_or(BAD)?;
    if map.keys().any(|k| k != key && k.eq_ignore_ascii_case(key)) {
        return Err(BAD);
    }
    Ok(&object[key])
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
            if !annotations.is_null() {
                for key in ["io.containerd.image.name", "org.opencontainers.image.ref.name"] {
                    if let Some(name) = annotations.as_object().ok_or(BAD)?.get(key) {
                        add(name, member(entry, "digest")?)?
                    }
                }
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

pub fn inspect(data: &[u8]) -> Result<Targets> {
    let mut archive = tar::Archive::new(data);
    let mut seen = BTreeSet::new();
    let mut tags = Targets::new();
    for entry in archive.entries().map_err(|_| BAD)?.raw(true) {
        let mut entry = entry.map_err(|_| BAD)?;
        let ty = entry.header().entry_type();
        let path = entry.path_bytes();
        let path = std::str::from_utf8(&path).map_err(|_| BAD)?;
        let path = if ty.is_dir() { path.trim_end_matches('/') } else { path };
        if seen.len() >= 8192
            || (!ty.is_file() && !ty.is_dir())
            || path == "repositories"
            || path.contains('\\')
            || path.split('/').any(|p| matches!(p, "" | "." | ".."))
            || !seen.insert(path.to_owned())
        {
            return Err(BAD);
        }
        if matches!(path, "manifest.json" | "index.json") {
            if !ty.is_file() || entry.size() > MAX_METADATA {
                return Err(BAD);
            }
            let index = path == "index.json";
            let mut json = Vec::new();
            entry.read_to_end(&mut json).map_err(|_| BAD)?;
            names(&json, index, &mut tags)?;
        }
    }
    if !seen.contains("manifest.json") || archive.into_inner().iter().any(|b| *b != 0) {
        return Err(BAD);
    }
    Ok(tags)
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
        r#"{"manifests":[{"annotations":{"org.opencontainers.image.ref.name":"three","io.containerd.image.name":"other/four"}}]}"#,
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
