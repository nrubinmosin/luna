use super::{
    driver::sidecar,
    store::{Entry, Grants, NetworkGrant, Store},
    EnvironmentId,
};
use luna_docker_proxy::net_join::{valid_grants, valid_id, Join, Network, MAX_GRANTS};
use std::path::Path;

const REFUSED: &str = "The This PC network could not be verified.";

pub(super) fn check(entry: &Entry, ids: &[String], join: &Join, verify: bool) -> Result<Vec<Network>, String> {
    let grants = load(entry)?;
    let covers = |grants: &Grants| ids.iter().all(|id| granted(grants, &entry.record.engine_id, id));
    let all_granted = covers(&grants);
    if verify && !all_granted {
        return Err(REFUSED.into());
    }
    // Keep an ungranted request from probing peer DNS names before the operator approves it.
    let inspected = sidecar::inspect_join_networks(entry, ids, verify.then_some(join), !verify && !all_granted);
    if verify && !covers(&load(entry)?) {
        return Err(REFUSED.into());
    }
    Ok(inspected?
        .into_iter()
        .map(|mut network| {
            network.granted = granted(&grants, &entry.record.engine_id, &network.id);
            network
        })
        .collect())
}

fn load(entry: &Entry) -> Result<Grants, String> {
    Ok(Store::grants(&crate::paths::data_dir())?.remove(entry.record.id.as_str()).unwrap_or_default())
}

pub(super) fn visible_ids(entry: &Entry) -> Result<Vec<String>, String> {
    let ids = engine_ids(&load(entry)?, &entry.record.engine_id);
    if valid_grants(&ids) {
        Ok(ids)
    } else {
        Err(REFUSED.into())
    }
}

fn engine_ids(grants: &Grants, engine: &str) -> Vec<String> {
    grants.network_joins.iter().filter(|grant| grant.engine == engine).map(|grant| grant.id.clone()).collect()
}

fn granted(grants: &Grants, engine: &str, id: &str) -> bool {
    grants.network_joins.iter().any(|grant| grant.engine == engine && grant.id == id)
}

pub(super) fn verify_networks(entry: &Entry, ids: &[String]) -> Result<Vec<NetworkGrant>, String> {
    if ids.is_empty() {
        return Ok(Vec::new());
    }
    Ok(sidecar::inspect_join_networks(entry, ids, None, false)?
        .into_iter()
        .map(|network| NetworkGrant { engine: entry.record.engine_id.clone(), id: network.id, name: network.name })
        .collect())
}

pub(super) fn add_networks(grants: &mut Grants, networks: Vec<NetworkGrant>) -> Result<(), String> {
    for network in networks {
        if let Some(grant) = grants.network_joins.iter_mut().find(|g| g.engine == network.engine && g.id == network.id) {
            grant.name = network.name;
        } else {
            if grants.network_joins.len() >= MAX_GRANTS {
                return Err("This environment has too many network grants. Take an unused network back in Environments.".into());
            }
            grants.network_joins.push(network);
        }
    }
    Ok(())
}

pub(super) fn revoke(id: &EnvironmentId, network: &str) -> Result<(), String> {
    revoke_at(&crate::paths::data_dir(), id, network)
}

fn revoke_at(root: &Path, id: &EnvironmentId, network: &str) -> Result<(), String> {
    if !valid_id(network) {
        return Err(REFUSED.into());
    }
    Store::edit_grants(
        root,
        id,
        |_| true,
        |grants| {
            grants.network_joins.retain(|grant| grant.id != network);
            Ok(())
        },
    )
}

#[cfg(test)]
#[test]
fn net_join_grants_persist_and_scope_by_environment_engine_and_network_id() {
    use super::{driver::test_creation_entry, store::Target};
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path();
    let first = test_creation_entry("first");
    let second = test_creation_entry("second");
    let (a, b) = (first.record.id.clone(), second.record.id.clone());
    let engine = first.record.engine_id.clone();
    let old_id = "a".repeat(64);
    let replacement = "b".repeat(64);
    drop(Target::insert(root, first).unwrap());
    drop(Target::insert(root, second).unwrap());
    let add = || {
        Store::edit_grants(
            root,
            &a,
            |_| true,
            |grants| add_networks(grants, vec![NetworkGrant { engine: engine.clone(), id: old_id.clone(), name: "dev".into() }]),
        )
    };
    add().unwrap();
    add().unwrap();
    let grants = Store::grants(root).unwrap();
    assert_eq!(grants[a.as_str()].network_joins.len(), 1);
    assert!(!grants.contains_key(b.as_str()));
    assert!(granted(&grants[a.as_str()], &engine, &old_id));
    assert_eq!(engine_ids(&grants[a.as_str()], &engine).as_slice(), std::slice::from_ref(&old_id));
    assert!(engine_ids(&grants[a.as_str()], "another engine").is_empty());
    assert!(!granted(&grants[a.as_str()], "another engine", &old_id));
    assert!(!granted(&grants[a.as_str()], &engine, &replacement));
    revoke_at(root, &a, &old_id).unwrap();
    let grants = Store::grants(root).unwrap();
    assert!(!granted(&grants[a.as_str()], &engine, &old_id));
    assert!(engine_ids(&grants[a.as_str()], &engine).is_empty());
    add().unwrap();
    Target::open(root, &a).unwrap().remove().unwrap();
    assert!(!Store::grants(root).unwrap().contains_key(a.as_str()));
}
