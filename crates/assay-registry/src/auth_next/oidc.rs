use crate::error::{RegistryError, RegistryResult};

use super::super::OidcProvider;
use super::{cache, diagnostics, headers};

#[derive(Debug, serde::Deserialize)]
struct OidcTokenResponse {
    value: String,
}

#[derive(Debug, serde::Deserialize)]
struct RegistryTokenResponse {
    access_token: String,
    expires_in: u64,
    token_type: String,
}

pub(in crate::auth) fn from_github_actions() -> RegistryResult<OidcProvider> {
    let token_request_url = std::env::var("ACTIONS_ID_TOKEN_REQUEST_URL").map_err(|_| {
        RegistryError::Config {
            message: "ACTIONS_ID_TOKEN_REQUEST_URL not set - not in GitHub Actions or id-token permission not granted".into(),
        }
    })?;

    let request_token =
        std::env::var("ACTIONS_ID_TOKEN_REQUEST_TOKEN").map_err(|_| RegistryError::Config {
            message: "ACTIONS_ID_TOKEN_REQUEST_TOKEN not set".into(),
        })?;

    let registry_base = std::env::var("ASSAY_REGISTRY_URL")
        .ok()
        .map(|url| url.trim().to_string())
        .filter(|url| !url.is_empty())
        .ok_or_else(|| RegistryError::Config {
            message:
                "ASSAY_REGISTRY_URL is not set; OIDC exchange needs the registry to exchange with"
                    .into(),
        })?;
    let audience = registry_audience(&registry_base)?;
    let registry_exchange_url =
        format!("{}/auth/oidc/exchange", registry_base.trim_end_matches('/'));

    Ok(OidcProvider {
        token_request_url,
        request_token,
        registry_exchange_url,
        audience,
        cached_token: std::sync::Arc::new(tokio::sync::RwLock::new(None)),
    })
}

/// The audience a token for this registry is requested with: the origin of its base URL
/// (scheme, host and any non-default port), so a token minted for one registry does not name
/// another.
fn registry_audience(registry_base: &str) -> RegistryResult<String> {
    let parsed = url::Url::parse(registry_base).map_err(|error| RegistryError::Config {
        message: format!("ASSAY_REGISTRY_URL is not a valid URL: {error}"),
    })?;
    // Check the scheme itself: ws, wss, ftp and blob URLs have tuple origins too.
    if !matches!(parsed.scheme(), "http" | "https") || parsed.host().is_none() {
        return Err(RegistryError::Config {
            message: "ASSAY_REGISTRY_URL must be an http(s) URL with a host".into(),
        });
    }
    Ok(parsed.origin().ascii_serialization())
}

pub(in crate::auth) fn new(
    token_request_url: impl Into<String>,
    request_token: impl Into<String>,
    registry_exchange_url: impl Into<String>,
    audience: impl Into<String>,
) -> OidcProvider {
    OidcProvider {
        token_request_url: token_request_url.into(),
        request_token: request_token.into(),
        registry_exchange_url: registry_exchange_url.into(),
        audience: audience.into(),
        cached_token: std::sync::Arc::new(tokio::sync::RwLock::new(None)),
    }
}

pub(in crate::auth) async fn exchange_token_with_retry(
    provider: &OidcProvider,
) -> RegistryResult<String> {
    let mut retries = 0;
    let max_retries = 3;

    loop {
        match provider.exchange_token().await {
            Ok(token) => return Ok(token),
            Err(e) if retries < max_retries => {
                retries += 1;

                let backoff = std::time::Duration::from_secs(1 << retries)
                    .min(std::time::Duration::from_secs(30));

                tracing::warn!(
                    error = %e,
                    retry = retries,
                    backoff_secs = backoff.as_secs(),
                    "OIDC token exchange failed, retrying"
                );

                tokio::time::sleep(backoff).await;
            }
            Err(e) => return Err(e),
        }
    }
}

pub(in crate::auth) async fn exchange_token(provider: &OidcProvider) -> RegistryResult<String> {
    let oidc_token = provider.get_github_oidc_token().await?;
    provider.exchange_for_registry_token(&oidc_token).await
}

pub(in crate::auth) async fn get_github_oidc_token(
    provider: &OidcProvider,
) -> RegistryResult<String> {
    let client = reqwest::Client::new();
    let url = headers::github_oidc_request_url(provider);

    let response = client
        .get(&url)
        .header("Authorization", headers::bearer(&provider.request_token))
        .header("Accept", headers::accept_header())
        .header("Content-Type", headers::content_type_header())
        .send()
        .await
        .map_err(diagnostics::github_oidc_network_error)?;

    if !response.status().is_success() {
        let status = response.status();
        let body = response.text().await.unwrap_or_default();
        return Err(diagnostics::github_oidc_request_failed(status, body));
    }

    let token_response: OidcTokenResponse = response
        .json()
        .await
        .map_err(diagnostics::github_oidc_parse_error)?;

    Ok(token_response.value)
}

pub(in crate::auth) async fn exchange_for_registry_token(
    provider: &OidcProvider,
    oidc_token: &str,
) -> RegistryResult<String> {
    let client = reqwest::Client::new();

    let response = client
        .post(&provider.registry_exchange_url)
        .json(&serde_json::json!({
            "token": oidc_token,
            "grant_type": "urn:ietf:params:oauth:grant-type:token-exchange",
            "subject_token_type": "urn:ietf:params:oauth:token-type:jwt"
        }))
        .send()
        .await
        .map_err(diagnostics::token_exchange_network_error)?;

    let status = response.status();

    if status == reqwest::StatusCode::UNAUTHORIZED {
        return Err(diagnostics::token_exchange_unauthorized());
    }

    if !status.is_success() {
        let body = response.text().await.unwrap_or_default();
        return Err(diagnostics::token_exchange_failed(status, body));
    }

    let token_response: RegistryTokenResponse = response
        .json()
        .await
        .map_err(diagnostics::token_exchange_parse_error)?;

    cache::cache_token(
        provider,
        token_response.access_token.clone(),
        token_response.expires_in,
    )
    .await;

    tracing::info!(
        expires_in = token_response.expires_in,
        token_type = %token_response.token_type,
        "obtained registry access token"
    );

    Ok(token_response.access_token)
}

#[cfg(test)]
mod audience_tests {
    use super::registry_audience;
    use crate::error::RegistryError;

    #[test]
    fn audience_is_the_origin_of_an_http_registry_url() {
        assert_eq!(
            registry_audience("https://packs.example.test/v1/").unwrap(),
            "https://packs.example.test"
        );
        assert_eq!(
            registry_audience("http://127.0.0.1:8080/v1").unwrap(),
            "http://127.0.0.1:8080"
        );
        assert_eq!(
            registry_audience("https://packs.example.test:443/v1").unwrap(),
            "https://packs.example.test"
        );
    }

    /// Only http(s) names a registry. Other special schemes have tuple origins too, so the
    /// check must be on the scheme, not on the origin's shape.
    #[test]
    fn audience_refuses_non_http_and_invalid_registry_urls() {
        for url in [
            "ws://packs.example.test/v1",
            "wss://packs.example.test/v1",
            "ftp://packs.example.test/v1",
            "blob:https://packs.example.test/v1",
            "file:///tmp/registry",
            "not a url",
            "",
        ] {
            assert!(
                matches!(registry_audience(url), Err(RegistryError::Config { .. })),
                "{url:?} must be a configuration error"
            );
        }
    }
}
