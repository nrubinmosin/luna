//! Authenticated image selection. The channel names a numbered asset, never
//! an image or a URL. The signed claims are the only remote authority.

use super::{
    digest,
    image_claims::{self, Baseline, Claims, MAX},
    store::Store,
    EnvironmentName, EnvironmentRecord, ImageDescriptor, PLATFORM, REPOSITORY,
};
use serde::{Deserialize, Serialize};
use std::{io::Read, path::Path, time::Duration};

// Bootstrap embeds a prepared signed descriptor and key. Before publication
// this is null: there is no production key or usable baseline yet.
const BASELINE: &str = include_str!("image-baseline.json");
const CHANNEL: &str = "https://raw.githubusercontent.com/nrubinmosin/luna/environment-image-channel/env-image.txt";
const RELEASES: &str = "https://github.com/nrubinmosin/luna/releases/download";
const ASSET: &str = "environment-image.json";
const STATE: &str = "image-selection.json";
const STATE_MAX: usize = MAX + 512;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Accepted {
    version: u32,
    digest: String,
    envelope: String,
}

struct VerifiedBaseline {
    image: ImageDescriptor,
    source: Baseline,
}

fn compiled_baseline() -> Result<Option<VerifiedBaseline>, String> {
    // Unit tests pass their own baselines; the shipped one would set a
    // floor their fixture versions fall under. It has a test of its own.
    parse_baseline(if cfg!(test) { "null" } else { BASELINE })
}

fn parse_baseline(config: &str) -> Result<Option<VerifiedBaseline>, String> {
    let source: Option<Baseline> = serde_json::from_str(config).map_err(|e| e.to_string())?;
    source
        .map(|source| {
            let image = authenticate(source.envelope.as_bytes(), &source.public_key)?;
            Ok(VerifiedBaseline { image, source })
        })
        .transpose()
}

pub(crate) const PROXY_IMAGE: u32 = 4;
pub(crate) fn environments_enabled() -> bool {
    static AVAILABLE: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *AVAILABLE.get_or_init(|| enabled_for(cfg!(all(windows, target_arch = "x86_64")), cfg!(luna_test), BASELINE))
}

fn enabled_for(windows_x64: bool, test_build: bool, config: &str) -> bool {
    // The signed env-v3 baseline still supplies the channel trust anchor.
    // Provisioning independently requires a layout 3 image.
    windows_x64
        && (test_build
            || parse_baseline(config)
                .ok()
                .flatten()
                .is_some_and(|baseline| baseline.image.image_version >= 3 && super::update::installer_advertised(&baseline.image)))
}

fn descriptor(claims: Claims) -> Result<ImageDescriptor, String> {
    let mut image = ImageDescriptor::from_verified_manifest(REPOSITORY, &claims.digest, claims.version, PLATFORM)?;
    image.installer_contract = claims.installer_contract;
    Ok(image)
}

fn authenticate(bytes: &[u8], key: &str) -> Result<ImageDescriptor, String> {
    descriptor(image_claims::authenticate(bytes, key)?.0)
}

impl ImageDescriptor {
    fn check_floor(&self) -> Result<(), String> {
        image_claims::check_floor(self.image_version)
    }

    fn not_older_than(&self, version: u32, digest: &str) -> Result<(), String> {
        match self.image_version.cmp(&version) {
            std::cmp::Ordering::Less => Err("the environment image would roll back an accepted version".into()),
            std::cmp::Ordering::Equal if self.digest != digest => Err("an accepted environment image version cannot change digest".into()),
            _ => Ok(()),
        }
    }
}

fn read_accepted(dir: &crate::held::Dir) -> Result<Option<Accepted>, String> {
    let Some(file) = dir.open_file(STATE).map_err(|e| e.to_string())? else { return Ok(None) };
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

fn check(image: &ImageDescriptor, accepted: Option<&Accepted>, baseline: Option<&ImageDescriptor>) -> Result<(), String> {
    image.check_floor()?;
    if let Some(baseline) = baseline {
        image.not_older_than(baseline.image_version, &baseline.digest)?;
    }
    if let Some(record) = accepted {
        image.not_older_than(record.version, &record.digest)?;
    }
    Ok(())
}

pub(super) fn pin(root: &Path, image: &ImageDescriptor) -> Result<super::store::StoreLock, String> {
    let store = Store::open(root)?;
    let pin = store.image_lock(true)?;
    check_for_create(&store, image)?;
    Ok(pin)
}

pub(super) fn check_for_create(store: &Store, image: &ImageDescriptor) -> Result<(), String> {
    #[cfg(luna_test)]
    if image.local {
        return Ok(());
    }
    #[cfg(luna_test)]
    if image.repository.starts_with("127.0.0.1:") {
        return check(image, read_accepted(&store.dir)?.as_ref(), None);
    }
    check(image, read_accepted(&store.dir)?.as_ref(), compiled_baseline()?.as_ref().map(|b| &b.image))
}

fn accept_candidate(
    store: &Store,
    bytes: &[u8],
    key: &str,
    version: u32,
    baseline: Option<&ImageDescriptor>,
) -> Result<ImageDescriptor, String> {
    let (claims, envelope) = image_claims::authenticate(bytes, key)?;
    let image = descriptor(claims)?;
    if version != image.image_version {
        return Err("the signed environment image version does not match the channel tag".into());
    }
    let accepted = read_accepted(&store.dir)?;
    check(&image, accepted.as_ref(), baseline)?;
    // Drop unauthenticated whitespace before embedding the envelope in
    // the journal. Otherwise JSON escaping can exceed the journal's bound.
    let envelope = serde_json::to_string(&envelope).map_err(|e| e.to_string())?;
    persist(store, &image, envelope, accepted.as_ref())?;
    Ok(image)
}

fn persist(store: &Store, image: &ImageDescriptor, envelope: String, previous: Option<&Accepted>) -> Result<(), String> {
    if !previous.is_some_and(|r| r.version == image.image_version && r.digest == image.digest && r.envelope == envelope) {
        let _exclusive = store.image_lock(false)?;
        let record = Accepted { version: image.image_version, digest: image.digest.clone(), envelope };
        store.replace(STATE, &serde_json::to_vec(&record).map_err(|e| e.to_string())?)?;
    }
    Ok(())
}

fn refresh(root: &Path) -> Result<ImageDescriptor, String> {
    let baseline = compiled_baseline()?.ok_or("environment image updates are disabled because this Luna build has no image signing key")?;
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
    let version = image_claims::parse_tag(std::str::from_utf8(&pointer).map_err(|e| e.to_string())?.trim_end_matches('\n'))?;
    let envelope = get(&format!("{RELEASES}/env-v{version}/{ASSET}"), MAX)?;
    // Network reads do not hold the lock. A late response cannot lower the floor.
    accept_candidate(&Store::open(root)?, &envelope, &baseline.source.public_key, version, Some(&baseline.image))
}

/// Run on a blocking worker. Reports a refused update without hiding it
/// behind the baseline, so a caller can distinguish "disabled" from current.
pub(crate) fn latest_supported() -> Result<ImageDescriptor, String> {
    refresh(&crate::paths::data_dir())
}

pub(crate) fn update_offer() -> Result<ImageDescriptor, String> {
    #[cfg(all(luna_test, windows))]
    if let Some(port) = std::env::var_os("LUNA_TEST_UPDATE_REGISTRY") {
        let port = port.to_str().and_then(|n| n.parse::<u16>().ok()).filter(|n| *n != 0).ok_or("invalid fixture registry port")?;
        let root = crate::paths::data_dir();
        let stage = crate::held::Dir::open_itself(&root.join("environment-test")).map_err(|e| e.to_string())?;
        let read = |name| -> Result<Vec<u8>, String> {
            let file = stage.open_file(name).map_err(|e| e.to_string())?.ok_or("missing signed update fixture")?;
            let mut bytes = vec![];
            file.take((MAX + 1) as u64).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
            if bytes.len() > MAX {
                return Err("signed update fixture exceeds its limit".into());
            }
            Ok(bytes)
        };
        let key = String::from_utf8(read("image-fixture-key.txt")?).map_err(|e| e.to_string())?;
        let version = String::from_utf8(read("update-version.txt")?).map_err(|e| e.to_string())?;
        let version = image_claims::parse_tag(version.trim())?;
        return fixture(&root, &read("update-fixture.json")?, key.trim(), version, port);
    }
    latest_supported()
}

/// Creation can continue without the channel if a trusted choice is still
/// available. Once a newer version is accepted, the baseline cannot roll it back.
pub(crate) fn for_creation(name: &EnvironmentName) -> Result<ImageDescriptor, String> {
    let root = crate::paths::data_dir();
    creation_named_at(&root, name, refresh, compiled_baseline)
}

pub(super) const CHOOSE_NEW_NAME: &str = "The original signed image can no longer be used. Create a new environment with a different name.";

fn creation_named_at(
    root: &Path,
    name: &EnvironmentName,
    fetch: impl FnOnce(&Path) -> Result<ImageDescriptor, String>,
    baseline: impl FnOnce() -> Result<Option<VerifiedBaseline>, String>,
) -> Result<ImageDescriptor, String> {
    if let Some(entry) = Store::snapshot(root)?.into_iter().find(|e| e.record.name == *name) {
        entry.require_current()?;
        if entry.removal.is_some() {
            return Err("Finish removing it in Environments first.".into());
        }
        if entry.recovery {
            return Err("An environment has this name already, and it cannot be made again as it is. See why in Environments.".into());
        }
        // Do not advance the floor by consulting the channel first. The
        // driver checks this choice again under the provisioning lock.
        if !entry.ready {
            return ResumeImages::new(root, baseline())
                .and_then(|images| images.recorded(&entry.record))
                .map_err(|why| format!("{CHOOSE_NEW_NAME} {why}"));
        }
    }
    creation_at(root, fetch, baseline)
}

pub(super) struct ResumeImages {
    accepted: Option<Accepted>,
    baseline: VerifiedBaseline,
}

impl ResumeImages {
    pub(super) fn compiled(root: &Path) -> Result<Self, String> {
        Self::new(root, compiled_baseline())
    }

    fn new(root: &Path, baseline: Result<Option<VerifiedBaseline>, String>) -> Result<Self, String> {
        let baseline = baseline?.ok_or("this Luna build has no published baseline environment image")?;
        let dir = crate::held::Dir::open_itself(root).map_err(|e| e.to_string())?;
        let registry = dir.read_child(super::store::DIRECTORY).map_err(|e| e.to_string())?;
        let accepted = registry.as_ref().map(read_accepted).transpose()?.flatten();
        Ok(Self { accepted, baseline })
    }

    pub(super) fn recorded(&self, record: &EnvironmentRecord) -> Result<ImageDescriptor, String> {
        let matches = |image: &ImageDescriptor| image.image_version == record.image_version && image.digest == record.image_digest;
        let source = &self.baseline.source;
        let accepted = self.accepted.as_ref();
        let envelope = if matches(&self.baseline.image) {
            &source.envelope
        } else {
            &accepted
                .filter(|a| a.version == record.image_version && a.digest == record.image_digest)
                .ok_or("no accepted descriptor matches the interrupted creation")?
                .envelope
        };
        let image = authenticate(envelope.as_bytes(), &source.public_key)?;
        if !matches(&image) {
            return Err("the signed descriptor differs from the recorded environment image".into());
        }
        check(&image, accepted, Some(&self.baseline.image))?;
        Ok(image)
    }
}

fn creation_at(
    root: &Path,
    fetch: impl FnOnce(&Path) -> Result<ImageDescriptor, String>,
    baseline: impl FnOnce() -> Result<Option<VerifiedBaseline>, String>,
) -> Result<ImageDescriptor, String> {
    match fetch(root) {
        Ok(image) => Ok(image),
        Err(error) => {
            crate::log::info("environment-image", &error);
            let store = Store::open(root)?;
            offline(&store, baseline()?).map_err(|why| format!("{error}; {why}"))
        }
    }
}

fn offline(store: &Store, baseline: Option<VerifiedBaseline>) -> Result<ImageDescriptor, String> {
    let baseline = baseline.ok_or("this Luna build has no published baseline environment image")?;
    let accepted = read_accepted(&store.dir)?;
    let cached = accepted.as_ref().and_then(|record| {
        let image = authenticate(record.envelope.as_bytes(), &baseline.source.public_key).ok()?;
        (image.image_version == record.version
            && image.digest == record.digest
            && check(&image, Some(record), Some(&baseline.image)).is_ok())
        .then_some(image)
    });
    if let Some(image) = cached {
        return Ok(image);
    }
    check(&baseline.image, accepted.as_ref(), None)?;
    // Baselines advance the same high-water mark, even without network access.
    persist(store, &baseline.image, baseline.source.envelope, accepted.as_ref())?;
    Ok(baseline.image)
}

#[cfg(all(luna_test, windows))]
pub(super) fn fixture(root: &Path, envelope: &[u8], key: &str, version: u32, port: u16) -> Result<ImageDescriptor, String> {
    let mut image = accept_candidate(&Store::open(root)?, envelope, key, version, None)?;
    // A disposable loopback registry transports the signed fixture digest.
    // The signed claim must still name the production repository exactly.
    image.repository = format!("127.0.0.1:{port}/env-luna");
    Ok(image)
}

// Fixed public test-fixture material, not a release signing key.
#[cfg(any(test, all(luna_test, windows)))]
pub(super) fn fixture_signature(claims: &serde_json::Value) -> (Vec<u8>, String) {
    use base64::{engine::general_purpose::STANDARD, Engine};
    use ring::signature::{Ed25519KeyPair, KeyPair};
    use serde_json::json;
    let pair = Ed25519KeyPair::from_seed_unchecked(&[42; 32]).unwrap();
    let payload = serde_json::to_vec(claims).unwrap();
    let mut message = b"Luna environment-image v1\n".to_vec();
    message.extend_from_slice(&payload);
    let signature = pair.sign(&message);
    (
        serde_json::to_vec(&json!({"payload": STANDARD.encode(payload), "signature": STANDARD.encode(signature.as_ref())})).unwrap(),
        STANDARD.encode(pair.public_key().as_ref()),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::{engine::general_purpose::STANDARD, Engine};
    use image_claims::{parse_tag, MIN_ENV_IMAGE_VERSION};
    use serde_json::{json, Value};

    #[test]
    fn interrupted_creation_uses_its_signed_image_until_the_floor_advances() {
        let root = tempfile::tempdir().unwrap();
        let mut entry = super::super::driver::test_creation_entry("work");
        entry.sidecar = Some(super::super::store::Sidecar::new());
        entry.record.image_version = 908;
        let name = entry.record.name.clone();
        let load_baseline = || Ok(Some(baseline(907, 'c')));
        let (old, key) = signed(&claims(908, 'a'));
        let (new, _) = signed(&claims(909, 'b'));
        {
            let mut store = Store::open(root.path()).unwrap();
            accept(&store, &old, &key, 908).unwrap();
            store.entries.push(entry);
            store.save().unwrap();
        }
        let retry = || creation_named_at(root.path(), &name, |_| panic!("a retry must not advance the channel floor"), load_baseline);
        assert_eq!(retry().unwrap().digest, hash('a'));
        {
            let store = Store::open(root.path()).unwrap();
            let mut corrupted = read_accepted(&store.dir).unwrap().unwrap();
            corrupted.envelope = String::from_utf8(new.clone()).unwrap();
            store.replace(STATE, &serde_json::to_vec(&corrupted).unwrap()).unwrap();
        }
        assert!(retry().unwrap_err().starts_with(CHOOSE_NEW_NAME));
        accept(&Store::open(root.path()).unwrap(), &new, &key, 909).unwrap();
        assert!(retry().unwrap_err().starts_with(CHOOSE_NEW_NAME));
    }

    #[test]
    fn release_creation_requires_an_authenticated_usable_compiled_baseline() {
        let release_on_windows = |config: &str| enabled_for(true, false, config);
        assert!(!release_on_windows("null"));
        let mut payload = claims(907, 'a');
        let config = |payload: &Value| {
            let (envelope, public_key) = signed(payload);
            image_claims::prepare("env-v907", &envelope, &public_key).unwrap()
        };
        assert!(!release_on_windows(&serde_json::to_string(&config(&payload)).unwrap()));
        payload["installer_contract"] = json!(super::super::update::MAINTENANCE_VERSION);
        let mut older = payload.clone();
        older["version"] = json!(2);
        let (envelope, key) = signed(&older);
        let old = image_claims::prepare("env-v2", &envelope, &key).unwrap();
        assert!(!release_on_windows(&serde_json::to_string(&old).unwrap()));
        let mut baseline = config(&payload);
        let configured = serde_json::to_string(&baseline).unwrap();
        assert!(release_on_windows(&configured));
        assert!(!enabled_for(false, false, &configured));
        baseline.public_key.clear();
        assert!(!release_on_windows(&serde_json::to_string(&baseline).unwrap()));

        let root = tempfile::tempdir().unwrap();
        let selected = creation_at(root.path(), |_| Err("fixture channel unavailable".into()), || parse_baseline(&configured)).unwrap();
        assert_eq!(selected.digest, hash('a'));
        assert!(creation_at(root.path(), |_| Err("channel unavailable".into()), || parse_baseline("null")).is_err());
    }

    #[test]
    fn the_shipped_baseline_is_null_or_turns_environments_on() {
        let shipped = parse_baseline(BASELINE).expect("image-baseline.json authenticates");
        assert_eq!(shipped.is_some(), enabled_for(true, false, BASELINE));
    }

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
        fixture_signature(c)
    }

    fn verify(c: &Value) -> Result<ImageDescriptor, String> {
        let (body, key) = signed(c);
        authenticate(&body, &key)
    }

    #[test]
    fn a_create_pin_reports_a_busy_offer_without_advancing_the_floor() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).unwrap();
        let _pin = store.image_lock(true).unwrap();
        let (body, key) = signed(&claims(907, 'a'));
        let error = accept(&store, &body, &key, 907).unwrap_err();
        assert_eq!(error, super::super::store::BUSY);
        assert!(read_accepted(&store.dir).unwrap().is_none());
    }

    fn accept(store: &Store, bytes: &[u8], key: &str, version: u32) -> Result<ImageDescriptor, String> {
        accept_candidate(store, bytes, key, version, None)
    }

    fn baseline(version: u32, value: char) -> VerifiedBaseline {
        let (body, key) = signed(&claims(version, value));
        let source = image_claims::prepare(&format!("env-v{version}"), &body, &key).unwrap();
        VerifiedBaseline { image: authenticate(source.envelope.as_bytes(), &source.public_key).unwrap(), source }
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
        assert_eq!(authenticate(read_accepted(&reopened.dir).unwrap().unwrap().envelope.as_bytes(), &key).unwrap().digest, hash('b'));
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
        let record = read_accepted(&store.dir).unwrap().unwrap();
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
        let record = read_accepted(&store.dir).unwrap().unwrap();
        assert_eq!(record.version, 904);
        assert_eq!(authenticate(record.envelope.as_bytes(), &key).unwrap().digest, hash('a'));
    }

    #[test]
    fn offline_baseline_cannot_undo_a_previously_accepted_update() {
        let root = tempfile::tempdir().unwrap();
        let store = Store::open(root.path()).unwrap();
        assert!(offline(&store, None).unwrap_err().contains("no published baseline"));
        let (body, key) = signed(&claims(907, 'b'));
        accept(&store, &body, &key, 907).unwrap();
        assert_eq!(offline(&store, Some(baseline(906, 'a'))).unwrap().digest, hash('b'));
    }

    #[test]
    fn selecting_an_offline_baseline_persists_its_floor_across_app_downgrades() {
        let root = tempfile::tempdir().unwrap();
        let latest = baseline(908, 'b');
        assert_eq!(offline(&Store::open(root.path()).unwrap(), Some(latest)).unwrap().digest, hash('b'));
        let store = Store::open(root.path()).unwrap();
        let old = baseline(907, 'a');
        let record = read_accepted(&store.dir).unwrap().unwrap();
        assert_eq!((record.version, record.digest), (908, hash('b')));
        assert!(accept_candidate(&store, old.source.envelope.as_bytes(), &old.source.public_key, 907, Some(&old.image))
            .unwrap_err()
            .contains("roll back"));
        assert_eq!(offline(&store, Some(old)).unwrap().digest, hash('b'));
    }

    #[test]
    fn baseline_preparation_checks_compatibility_and_keeps_all_claims() {
        let mut c = claims(909, 'c');
        c["min_luna"] = json!("999.1.0");
        let (incompatible, key) = signed(&c);
        assert!(image_claims::prepare("env-v909", &incompatible, &key).unwrap_err().contains("requires Luna"));
        c["min_luna"] = json!("0.1.0");
        c["signed_at"] = json!(0);
        let (untimed, _) = signed(&c);
        assert!(image_claims::prepare("env-v909", &untimed, &key).unwrap_err().contains("signing time"));
        c["signed_at"] = json!(123);
        let (valid, _) = signed(&c);
        assert!(image_claims::prepare("env-v910", &valid, &key).unwrap_err().contains("baseline tag"));
        let prepared = image_claims::prepare("env-v909", &valid, &key).unwrap();
        let raw: Value = serde_json::from_str(&prepared.envelope).unwrap();
        let payload = STANDARD.decode(raw["payload"].as_str().unwrap()).unwrap();
        assert_eq!(serde_json::from_slice::<Value>(&payload).unwrap(), c);
    }

    #[test]
    fn channel_only_locates_canonical_numbered_releases() {
        assert_eq!(parse_tag("env-v4294967295").unwrap(), u32::MAX);
        for invalid in ["env-v+1", "env-v01", "env-v0", "env-v4294967296", "env-v1/asset", "https://example.com/env-v1", "env-v1\r"] {
            assert!(parse_tag(invalid).is_err(), "{invalid}");
        }
    }
}
