//! Shared by the host and the offline baseline preparation example.

use base64::{engine::general_purpose::STANDARD, Engine};
use serde::{Deserialize, Serialize};

pub(crate) const REPOSITORY: &str = "ghcr.io/nrubinmosin/env-luna";
pub(crate) const PLATFORM: &str = "linux/amd64";
pub(crate) const MIN_ENV_IMAGE_VERSION: u32 = 1;
pub(crate) const MAX: usize = 4096;

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Envelope {
    payload: String,
    signature: String,
}

#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Claims {
    schema: u32,
    purpose: String,
    pub(crate) version: u32,
    repository: String,
    platform: String,
    pub(crate) digest: String,
    #[serde(default)]
    pub(crate) installer_contract: u32,
    min_luna: String,
    signed_at: u64,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Baseline {
    pub(crate) public_key: String,
    pub(crate) envelope: String,
}

pub(crate) fn authenticate(bytes: &[u8], key: &str) -> Result<(Claims, Envelope), String> {
    if bytes.len() > MAX {
        return Err("the environment image descriptor exceeds its size limit".into());
    }
    let envelope: Envelope = serde_json::from_slice(bytes).map_err(|e| e.to_string())?;
    let body = STANDARD.decode(&envelope.payload).map_err(|_| "invalid environment image payload encoding")?;
    let signature = STANDARD.decode(&envelope.signature).map_err(|_| "invalid environment image signature encoding")?;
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
    let digest_ok =
        c.digest.strip_prefix("sha256:").is_some_and(|s| s.len() == 64 && s.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f')));
    if c.repository != REPOSITORY || c.platform != PLATFORM || !digest_ok {
        return Err("invalid verified environment image descriptor".into());
    }
    check_floor(c.version)?;
    Ok((c, envelope))
}

pub(crate) fn check_floor(version: u32) -> Result<(), String> {
    if version < MIN_ENV_IMAGE_VERSION {
        return Err("the environment image is below Luna's minimum version".into());
    }
    Ok(())
}

pub(crate) fn parse_tag(text: &str) -> Result<u32, String> {
    let number = text.strip_prefix("env-v").ok_or("invalid environment image channel tag")?;
    number.parse::<u32>().ok().filter(|n| *n != 0 && n.to_string() == number).ok_or("invalid environment image channel version".into())
}

pub(crate) fn prepare(tag: &str, body: &[u8], public_key: &str) -> Result<Baseline, String> {
    let (claims, envelope) = authenticate(body, public_key)?;
    if claims.version != parse_tag(tag)? {
        return Err("the signed environment image version does not match the baseline tag".into());
    }
    // Keep the entire authenticated payload, including min_luna and signed_at.
    let envelope = serde_json::to_string(&envelope).map_err(|e| e.to_string())?;
    Ok(Baseline { public_key: public_key.into(), envelope })
}
