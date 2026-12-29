use std::sync::Arc;

// Compile only. The deprecated provider is still public in Assay 9.x (#3782).
#[allow(deprecated)]
pub async fn key(
    provider: &assay_mcp_server::auth::JwksProvider,
) -> Arc<jsonwebtoken::DecodingKey> {
    provider.get_key("fixture").await.unwrap()
}

fn main() {}
