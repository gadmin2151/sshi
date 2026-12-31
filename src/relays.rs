//! Explicit, single-region public routes. The peer must use the same relay.
use std::sync::LazyLock;

use iroh::{Endpoint, RelayConfig, RelayUrl, defaults::prod, endpoint::presets};
use serde::Serialize;

#[derive(Serialize)]
pub struct PublicRelay {
    pub id: &'static str,
    pub url: RelayUrl,
}

pub fn public_relays() -> &'static [PublicRelay] {
    static RELAYS: LazyLock<[PublicRelay; 4]> = LazyLock::new(|| {
        [
            ("public-eu", prod::default_eu_relay()),
            ("public-us-east", prod::default_na_east_relay()),
            ("public-us-west", prod::default_na_west_relay()),
            ("public-ap", prod::default_ap_relay()),
        ]
        .map(|(id, config)| PublicRelay {
            id,
            url: config.url,
        })
    });
    &*RELAYS
}

pub fn preset(value: &str) -> Option<&'static PublicRelay> {
    let id = if value == "public" {
        "public-eu"
    } else {
        value
    };
    public_relays().iter().find(|relay| relay.id == id)
}

fn public_host(url: &RelayUrl) -> Option<&'static PublicRelay> {
    let host = url.host_str()?.trim_end_matches('.');
    public_relays().iter().find(|relay| {
        relay
            .url
            .host_str()
            .is_some_and(|name| name.trim_end_matches('.') == host)
    })
}

/// Even when entered manually (including a different path or port), a public
/// hostname must never inherit credentials meant for a private relay.
pub fn is_public(url: &RelayUrl) -> bool {
    public_host(url).is_some()
}

/// Test registration using a temporary ID without locking the user's active
/// identity or opening an SSH listener. Close the endpoint even on failure.
pub async fn check(url: &RelayUrl, token: Option<String>) -> anyhow::Result<()> {
    // A connectivity check has no peer and must test the relay itself.
    let endpoint = Endpoint::builder(presets::Minimal)
        .clear_ip_transports()
        .relay_mode(crate::relay_mode(
            RelayConfig::new(url.clone(), None),
            token,
        )?)
        .bind()
        .await?;
    let result = crate::tunnel::wait_for_relay(&endpoint, url).await;
    endpoint.close().await;
    result
}

pub(crate) fn canonical(url: RelayUrl) -> RelayUrl {
    if let Some(relay) = public_host(&url)
        && url.scheme() == relay.url.scheme()
        && url.port() == relay.url.port()
        && url.path() == relay.url.path()
        && url.query().is_none()
        && url.fragment().is_none()
    {
        return relay.url.clone();
    }
    url
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::relay_url;

    #[test]
    fn presets_resolve_to_production_urls_including_manual_spelling() {
        assert_eq!(relay_url("public").unwrap(), prod::default_eu_relay().url);
        for option in public_relays() {
            let url = relay_url(option.id).unwrap();
            assert_eq!(url, option.url);
            assert_eq!(url.scheme(), "https");
            assert!(is_public(&url));
            let host = url.host_str().unwrap().trim_end_matches('.');
            let manual = format!("https://{host}:443/");
            assert_eq!(relay_url(&manual).unwrap(), url);
            assert!(is_public(
                &relay_url(&format!("https://{host}:9999/test")).unwrap()
            ));
            assert!(!is_public(
                &relay_url(&format!("https://{host}.example/")).unwrap()
            ));
            assert!(relay_url(&format!("https://invalid@{host}/")).is_err());
        }
        assert!(relay_url("public-unknown").is_err());
    }
}
