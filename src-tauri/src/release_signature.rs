//! The cryptographic check shared by release artifacts. Each reader decides
//! which signed bytes and trusted comment it accepts.

pub(crate) fn verify(data: &[u8], signature: &str, pubkey: &str, allow_legacy: bool) -> Result<minisign_verify::Signature, String> {
    use base64::Engine;
    let decode = |what: &str, b64: &str| {
        let bytes = base64::engine::general_purpose::STANDARD.decode(b64.trim()).map_err(|e| format!("{what} is not base64: {e}"))?;
        String::from_utf8(bytes).map_err(|_| format!("{what} is not text"))
    };
    let key = minisign_verify::PublicKey::decode(&decode("the public key", pubkey)?).map_err(|e| format!("the public key: {e}"))?;
    let sig = minisign_verify::Signature::decode(&decode("the signature", signature)?).map_err(|e| format!("the signature: {e}"))?;
    key.verify(data, &sig, allow_legacy).map_err(|e| format!("the signature does not check out: {e}"))?;
    Ok(sig)
}
