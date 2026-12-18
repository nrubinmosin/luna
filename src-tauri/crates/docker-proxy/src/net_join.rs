//! Network eligibility is checked by both the proxy and the native core.
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::BTreeMap;

pub const LIMIT: usize = 16;
pub const MAX_GRANTS: usize = 128;
pub const DNS_CONFLICT: &str = "A requested DNS name is already in use on the This PC network.";

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Join {
    pub container: Option<String>,
    pub name: String,
    pub hostname: String,
    pub aliases: BTreeMap<String, Vec<String>>,
}

impl Join {
    pub fn valid(&self, ids: &[String]) -> bool {
        self.container.as_deref().is_none_or(valid_id)
            && valid_name(&self.name)
            && valid_name(&self.hostname)
            && self.aliases.keys().eq(ids)
            && self.aliases.values().flatten().all(|alias| valid_name(alias))
    }

    pub fn claims(&self, id: &str, name: &str) -> bool {
        let name = name.trim_start_matches('/').trim_end_matches('.');
        [&self.name, &self.hostname]
            .into_iter()
            .chain(self.aliases[id].iter())
            .any(|candidate| candidate.trim_end_matches('.').eq_ignore_ascii_case(name))
    }
}

#[derive(Clone, Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Network {
    pub id: String,
    pub name: String,
    pub granted: bool,
    // The core keeps this snapshot for its window. The proxy only needs IDs and grants.
    #[serde(skip)]
    pub members: Vec<(String, String)>,
    #[serde(skip)]
    pub omitted: usize,
}

pub fn valid_id(id: &str) -> bool {
    id.len() == 64 && id.bytes().all(|c| c.is_ascii_hexdigit() && !c.is_ascii_uppercase())
}

pub fn valid_grants(ids: &[String]) -> bool {
    ids.len() <= MAX_GRANTS && ids.iter().all(|id| valid_id(id))
}

pub fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 255 && name.bytes().all(|c| c.is_ascii_alphanumeric() || b"-_.".contains(&c))
}

pub fn eligible(network: &Value) -> Option<&str> {
    let name = network["Name"].as_str()?;
    let no_luna_labels = match &network["Labels"] {
        Value::Null => true,
        Value::Object(labels) => !labels.keys().any(|label| label.to_ascii_lowercase().starts_with("io.github.nrubinmosin.luna")),
        _ => false,
    };
    (valid_name(name)
        && !matches!(name, "host" | "none" | "bridge" | "default")
        && !name.starts_with("luna-env-")
        && !name.starts_with("luna-seed-")
        && network["Driver"] == "bridge"
        && network["Scope"] == "local"
        && network["Ingress"] == false
        && network["ConfigOnly"] == false
        && network["Options"]["com.docker.network.bridge.default_bridge"] != "true"
        && no_luna_labels)
        .then_some(name)
}

#[cfg(test)]
#[test]
fn net_join_refuses_luna_owned_and_builtin_networks() {
    use serde_json::json;
    let plain = json!({"Name":"pc-deps","Driver":"bridge","Scope":"local","Ingress":false,"ConfigOnly":false,"Labels":{}});
    assert_eq!(eligible(&plain), Some("pc-deps"));
    let forbidden = [
        ("Labels", json!({ (crate::host_bind::WORKLOAD):"other" })),
        ("Labels", json!({"IO.GITHUB.NRUBINMOSIN.LUNA.role":"bridge"})),
        ("Name", json!("host")),
        ("Name", json!("none")),
        ("Name", json!("bridge")),
        ("Name", json!("luna-env-private")),
        ("Options", json!({"com.docker.network.bridge.default_bridge":"true"})),
        ("Driver", json!("overlay")),
        ("Scope", json!("swarm")),
        ("Ingress", json!(true)),
        ("ConfigOnly", json!(true)),
    ];
    for (field, value) in forbidden {
        let mut network = plain.clone();
        network[field] = value;
        assert!(eligible(&network).is_none(), "{network}");
    }
}
