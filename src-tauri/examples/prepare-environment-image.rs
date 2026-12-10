//! Verifies a signed descriptor with this checkout's app version before
//! producing the source file a release build can embed.

#[allow(dead_code)] // Offline preparation preserves, but does not use, the installer capability.
#[path = "../src/environments/image_claims.rs"]
mod image_claims;
#[allow(dead_code)]
#[path = "../src/release_signature.rs"]
mod release_signature;

use std::{fs::File, io::Read};

fn read(path: &str, limit: u64) -> Result<Vec<u8>, String> {
    let mut buffer = vec![];
    File::open(path).map_err(|e| e.to_string())?.take(limit + 1).read_to_end(&mut buffer).map_err(|e| e.to_string())?;
    if buffer.len() as u64 > limit {
        return Err("baseline preparation input exceeds its size limit".into());
    }
    Ok(buffer)
}

fn prepare() -> Result<(), String> {
    let args = std::env::args().skip(1).collect::<Vec<_>>();
    let [tag, asset, key] = args.as_slice() else {
        return Err("expected <env-vN> <signed descriptor path> <public key path>".into());
    };
    let public = String::from_utf8(read(key, 128)?).map_err(|e| e.to_string())?;
    let baseline = image_claims::prepare(tag, &read(asset, image_claims::MAX as u64)?, public.trim())?;
    println!("{}", serde_json::to_string_pretty(&baseline).map_err(|e| e.to_string())?);
    Ok(())
}

fn main() -> std::process::ExitCode {
    match prepare() {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(error) => {
            eprintln!("{error}");
            std::process::ExitCode::FAILURE
        }
    }
}
