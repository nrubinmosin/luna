//! Authenticated image selection. The channel names a numbered asset, never
//! an image or a URL. The signed claims are the only remote authority.

use super::{digest, store::Store, ImageDescriptor, PLATFORM, REPOSITORY};
use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path, time::Duration};

pub(crate) const MIN_ENV_IMAGE_VERSION: u32 = 1;
// Bootstrap pins the first published, attested platform manifest here. There
// is no safe bootstrap digest or production key before operator publication.
const BASELINE: Option<(u32, &str)> = None;
const IMAGE_KEY: Option<&str> = None;
const CHANNEL: &str = "https://raw.githubusercontent.com/nrubinmosin/luna/environment-image-channel/env-image.txt";
const RELEASES: &str = "https://github.com/nrubinmosin/luna/releases/download";
const ASSET: &str = "environment-image.json";
const STATE: &str = "image-selection.json";
const MAX: usize = 4096;
const STATE_MAX: usize = MAX + 512;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Claims {
    schema: u32,
    purpose: String,
    version: u32,
    repository: String,
    platform: String,
    digest: String,
    min_luna: String,
    signed_at: u64,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Accepted {
    version: u32,
    digest: String,
    envelope: String,
}

fn authenticate(bytes: &[u8], key: &str) -> Result<ImageDescriptor, String> {
    if bytes.len() > MAX {
        return Err("the environment image descriptor exceeds its size limit".into());
    }
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let body = STANDARD.decode(envelope.payload).map_err(|_| "invalid environment image payload encoding")?;
    let signature = STANDARD.decode(envelope.signature).map_err(|_| "invalid environment image signature encoding")?;
    crate::release_signature::verify_environment_image(&body, &signature, key)?;
    let c: Claims = serde_json::from_slice(&body).map_err(|e| e.to_string())?;
    if c.schema != 1 || c.purpose != "environment-image" || c.signed_at == 0 {
        return Err("wrong environment image schema, purpose or signing time".into());
    }
    let min = semver::Version::parse(&c.min_luna).map_err(|_| "invalid minimum Luna version")?;
    let current = semver::Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo provides Luna's version");
    if !min.pre.is_empty() || !min.build.is_empty() || min > current {
        return Err(format!("the environment image requires Luna {} or later", c.min_luna));
    }
    let image = ImageDescriptor::from_verified_manifest(&c.repository, &c.digest, c.version, &c.platform)?;
    image.check_floor()?;
    Ok(image)
}

impl ImageDescriptor {
    fn check_floor(&self) -> Result<(), String> {
        if self.image_version < MIN_ENV_IMAGE_VERSION {
            return Err("the environment image is below Luna's minimum version".into());
        }
        Ok(())
    }

    fn not_older_than(&self, version: u32, digest: &str) -> Result<(), String> {
        match self.image_version.cmp(&version) {
            std::cmp::Ordering::Less => Err("the environment image would roll back an accepted version".into()),
            std::cmp::Ordering::Equal if self.digest != digest => Err("an accepted environment image version cannot change digest".into()),
            _ => Ok(()),
        }
    }
}

fn read_accepted(store: &Store) -> Result<Option<Accepted>, String> {
    let Some(file) = store.dir.open_file(STATE).map_err(|e| e.to_string())? else { return Ok(None) };
    crate::secret::private_file(&file).map_err(|e| e.to_string())??;
    let mut bytes = Vec::new();
    file.take((STATE_MAX + 1) as u64).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    if bytes.len() > STATE_MAX {
        return Err("environment image rollback state exceeds its size limit".into());
    }
    let record: Accepted = serde_json::from_slice(&bytes).map_err(|e| e.to_string())?;
    if record.version == 0 || !digest(&record.digest) || record.envelope.len() > MAX {
        return Err("invalid environment image rollback state".into());
    }
    Ok(Some(record))
}

fn check(image: &ImageDescriptor, accepted: Option<&Accepted>) -> Result<(), String> {
    image.check_floor()?;
    if let Some((version, digest)) = BASELINE {
        image.not_older_than(version, digest)?;
    }
    if let Some(record) = accepted {
        image.not_older_than(record.version, &record.digest)?;
    }
    Ok(())
}

// Called again while the provisioning lock is held, so another process
// cannot advance the accepted version between the check and container create.
pub(super) fn check_for_create(store: &Store, image: &ImageDescriptor) -> Result<(), String> {
    #[cfg(luna_test)]
    if image.local {
        return Ok(());
    }
    check(image, read_accepted(store)?.as_ref())
}

fn accept(store: &Store, bytes: &[u8], key: &str, version: u32) -> Result<ImageDescriptor, String> {
    let image = authenticate(bytes, key)?;
    if version != image.image_version {
        return Err("the signed environment image version does not match the channel tag".into());
    }
    let accepted = read_accepted(store)?;
    check(&image, accepted.as_ref())?;
    // Drop unauthenticated whitespace before embedding the envelope in
    // the journal. Otherwise JSON escaping can exceed the journal's bound.
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let envelope = serde_json::to_string(&envelope).map_err(|e| e.to_string())?;
    if !accepted.is_some_and(|r| r.envelope == envelope) {
        let record = Accepted { version, digest: image.digest.clone(), envelope };
        store.replace(STATE, &serde_json::to_vec(&record).map_err(|e| e.to_string())?)?;
    }
    Ok(image)
}

fn parse_tag(text: &str) -> Result<u32, String> {
    let number = text.strip_prefix("env-v").ok_or("invalid environment image channel tag")?;
    number.parse::<u32>().ok().filter(|n| *n != 0 && n.to_string() == number).ok_or("invalid environment image channel version".into())
}

fn refresh(root: &Path) -> Result<ImageDescriptor, String> {
    let key = IMAGE_KEY.ok_or("environment image updates are disabled because this Luna build has no image signing key")?;
    let agent = crate::http::Agent::new(crate::http::Timeouts {
        connect: Duration::from_secs(3),
        read: Duration::from_secs(5),
        total: Some(Duration::from_secs(8)),
    })?;
    let get = |url: &str, limit| {
        let response = agent.get(url).call().map_err(|e| e.to_string())?;
        if response.status() != 200 {
            return Err(format!("expected a full environment image channel asset, got HTTP {}", response.status()));
        }
        response.bytes(limit)
    };
    let pointer = get(CHANNEL, 32)?;
    let version = parse_tag(std::str::from_utf8(&pointer).map_err(|e| e.to_string())?.trim_end_matches('\n'))?;
    let envelope = get(&format!("{RELEASES}/env-v{version}/{ASSET}"), MAX)?;
    // Network reads do not hold the lock. A late response cannot lower the floor.
    accept(&Store::open(root)?, &envelope, key, version)
}

/// Run on a blocking worker. Reports a refused update without hiding it
/// behind the baseline, so a caller can distinguish "disabled" from current.
pub(crate) fn latest_supported() -> Result<ImageDescriptor, String> {
    refresh(&crate::paths::data_dir())
}

/// Creation can continue without the channel if a trusted choice is still
/// available. Once a newer version is accepted, the baseline cannot roll it back.
pub(crate) fn for_creation() -> Result<ImageDescriptor, String> {
    let root = crate::paths::data_dir();
    match refresh(&root) {
        Ok(image) => Ok(image),
        Err(error) => {
            crate::log::info("environment-image", &error);
            let store = Store::open(&root)?;
            let accepted = read_accepted(&store)?;
            offline(accepted.as_ref(), IMAGE_KEY, BASELINE).map_err(|why| format!("{error}; {why}"))
        }
    }
}

fn offline(accepted: Option<&Accepted>, key: Option<&str>, baseline: Option<(u32, &str)>) -> Result<ImageDescriptor, String> {
    let cached = accepted.and_then(|record| {
        let image = authenticate(record.envelope.as_bytes(), key?).ok()?;
        (image.image_version == record.version && image.digest == record.digest && check(&image, Some(record)).is_ok()).then_some(image)
    });
    if let Some(image) = cached {
        return Ok(image);
    }
    let (version, hash) = baseline.ok_or("this Luna build has no published baseline environment image")?;
    let image = ImageDescriptor::from_verified_manifest(REPOSITORY, hash, version, PLATFORM)?;
    check(&image, accepted)?;
    Ok(image)
}

#[cfg(all(luna_test, windows))]
pub(super) fn fixture(root: &Path, envelope: &[u8], key: &str, version: u32, port: u16) -> Result<ImageDescriptor, String> {
    let mut image = accept(&Store::open(root)?, envelope, key, version)?;
    // A disposable loopback registry transports the signed fixture digest.
    // The signed claim must still name the production repository exactly.
    image.repository = format!("127.0.0.1:{port}/env-luna");
    Ok(image)
}

#[cfg(test)]
mod tests {
    use super::*;
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::{json, Value};

    fn hash(c: char) -> String {
        format!("sha256:{}", c.to_string().repeat(64))
    }

    fn claims(version: u32, c: char) -> Value {
        json!({
            "schema": 1, "purpose": "environment-image", "version": version,
            "repository": REPOSITORY, "platform": PLATFORM, "digest": hash(c),
            "min_luna": "0.1.0", "signed_at": 1
        })
    }

    fn signed(c: &Value) -> (Vec<u8>, String) {
        let pair = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
        let payload = serde_json::to_vec(c).unwrap();
        let mut message = b"Luna environment-image v1\n".to_vec();
        message.extend_from_slice(&payload);
        let signature = pair.sign(&message);
        (
            serde_json::to_vec(&json!({"payload": STANDARD.encode(payload), "signature": STANDARD.encode(signature.as_ref())})).unwrap(),
            STANDARD.encode(pair.public_key().as_ref()),
        )
    }

    fn verify(c: &Value) -> Result<ImageDescriptor, String> {
        let (body, key) = signed(c);
        authenticate(&body, &key)
    }

    #[test]
    fn manifest_has_exact_repository_and_platform() {
        let c = claims(900, 'a');
        assert_eq!(verify(&c).unwrap().reference(), format!("{REPOSITORY}@{}", hash('a')));
        for (field, invalid) in [("repository", "ghcr.io/other/env-luna"), ("platform", "linux/arm64"), ("digest", "latest")] {
            let mut bad = c.clone();
            bad[field] = json!(invalid);
            assert!(verify(&bad).is_err(), "{field}");
        }
    }

    #[test]
    fn wrong_purpose_is_rejected() {
        let mut c = claims(900, 'a');
        c["purpose"] = json!("environment-core");
        assert!(verify(&c).unwrap_err().contains("purpose"));
    }

    #[test]
    fn signature_must_check_before_claims_are_read() {
        let (body, key) = signed(&claims(900, 'a'));
        let mut altered: Value = serde_json::from_slice(&body).unwrap();
        altered["payload"] = json!(STANDARD.encode(b"not even JSON"));
        assert!(authenticate(&serde_json::to_vec(&altered).unwrap(), &key).unwrap_err().contains("signature"));
        assert!(authenticate(&body, &STANDARD.encode([0; 32])).is_err());
        assert!(authenticate(&vec![0; MAX + 1], &key).is_err());
    }

    #[test]
    fn version_cannot_go_back() {
        let root = tempfile::tempdir().unwrap();
        let (new, key) = signed(&claims(902, 'b'));
        accept(&Store::open(root.path()).unwrap(), &new, &key, 902).unwrap();
        let (old, _) = signed(&claims(901, 'a'));
        // Across separate opens, including the provisioning recheck.
        let reopened = Store::open(root.path()).unwrap();
        assert!(check_for_create(&reopened, &authenticate(&old, &key).unwrap()).is_err());
        assert!(accept(&reopened, &old, &key, 901).unwrap_err().contains("roll back"));
        assert_eq!(authenticate(read_accepted(&reopened).unwrap().unwrap().envelope.as_bytes(), &key).unwrap().digest, hash('b'));
    }

    #[test]
    fn version_cannot_change_digest() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).unwrap();
        let (body, key) = signed(&claims(903, 'a'));
        accept(&store, &body, &key, 903).unwrap();
        accept(&store, &body, &key, 903).unwrap();
        let (other, _) = signed(&claims(903, 'b'));
        assert!(accept(&store, &other, &key, 903).unwrap_err().contains("change digest"));
    }

    #[test]
    fn maximum_size_envelope_whitespace_does_not_break_the_journal() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).unwrap();
        let (mut body, key) = signed(&claims(903, 'a'));
        body.resize(MAX, b'\n');
        accept(&store, &body, &key, 903).unwrap();
        let record = read_accepted(&store).unwrap().unwrap();
        assert_eq!(authenticate(record.envelope.as_bytes(), &key).unwrap().digest, hash('a'));
    }

    #[test]
    fn old_image_below_floor_is_refused() {
        let mut image = verify(&claims(MIN_ENV_IMAGE_VERSION, 'a')).unwrap();
        image.image_version = MIN_ENV_IMAGE_VERSION - 1;
        assert!(image.check_floor().unwrap_err().contains("minimum"));
        assert!(verify(&claims(MIN_ENV_IMAGE_VERSION - 1, 'a')).is_err());
    }

    #[test]
    fn unsupported_or_interrupted_candidate_does_not_replace_cache() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).unwrap();
        let (body, key) = signed(&claims(904, 'a'));
        accept(&store, &body, &key, 904).unwrap();
        assert!(accept(&store, &body, &key, 905).unwrap_err().contains("channel tag"));
        assert!(accept(&store, &body[..body.len() / 2], &key, 905).is_err());
        let mut c = claims(905, 'b');
        c["min_luna"] = json!("900.1.0");
        let (next, _) = signed(&c);
        assert!(accept(&store, &next, &key, 905).unwrap_err().contains("requires Luna"));
        c["min_luna"] = json!("0.1.0");
        c["schema"] = json!(2);
        assert!(verify(&c).is_err());
        let record = read_accepted(&store).unwrap().unwrap();
        assert_eq!(record.version, 904);
        assert_eq!(authenticate(record.envelope.as_bytes(), &key).unwrap().digest, hash('a'));
    }

    #[test]
    fn offline_baseline_cannot_undo_a_previously_accepted_update() {
        let older = hash('a');
        let baseline = Some((906, older.as_str()));
        assert_eq!(offline(None, None, baseline).unwrap().digest, older);
        assert!(offline(None, None, None).unwrap_err().contains("no published baseline"));
        let (body, key) = signed(&claims(907, 'b'));
        let record = Accepted { version: 907, digest: hash('b'), envelope: String::from_utf8(body).unwrap() };
        assert_eq!(offline(Some(&record), Some(&key), baseline).unwrap().digest, record.digest);
        // After key rotation the untrusted envelope can't lower the floor.
        assert!(offline(Some(&record), None, baseline).unwrap_err().contains("roll back"));
    }

    #[test]
    fn channel_only_locates_canonical_numbered_releases() {
        assert_eq!(parse_tag("env-v4294967295").unwrap(), u32::MAX);
        for invalid in ["env-v+1", "env-v01", "env-v0", "env-v4294967296", "env-v1/asset", "https://example.com/env-v1", "env-v1\r"] {
            assert!(parse_tag(invalid).is_err(), "{invalid}");
        }
    }
}
