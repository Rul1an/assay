//! `ASSAY_ALLOW_UNSIGNED_PACKS` was documented as allowing unsigned packs. `RegistryConfig::from_env`
//! read it into `RegistryConfig::allow_unsigned`, and nothing read that field: the resolver decides
//! with `ResolverConfig::allow_unsigned`, and verification with `VerifyOptions::allow_unsigned`. So
//! the variable switched nothing, and the crate's configuration table said it did.
//!
//! This file is its own test process: it sets an environment variable, which tests in one process
//! would race on.

#[test]
fn the_unsigned_packs_variable_is_not_read_and_not_documented() {
    std::env::set_var("ASSAY_ALLOW_UNSIGNED_PACKS", "1");
    std::env::set_var("ASSAY_REGISTRY_URL", "https://registry.example.test/v1");
    let registry = assay_registry::RegistryConfig::from_env().expect("configured registry");
    let config = serde_json::to_value(&registry).unwrap();
    assert!(
        !assay_registry::ResolverConfig::from_env()
            .unwrap()
            .allow_unsigned
    );
    assert!(!assay_registry::ResolverConfig::new(registry).allow_unsigned);
    assert!(!assay_registry::VerifyOptions::default().allow_unsigned);
    std::env::remove_var("ASSAY_ALLOW_UNSIGNED_PACKS");
    std::env::remove_var("ASSAY_REGISTRY_URL");
    assert!(
        config.get("allow_unsigned").is_none(),
        "the registry client must not advertise an unsigned-pack setting"
    );

    let crate_docs = include_str!("../src/lib.rs");
    assert!(
        !crate_docs.contains("ASSAY_ALLOW_UNSIGNED_PACKS"),
        "the configuration table must not list a variable that switches nothing"
    );
    let config_docs = include_str!("../src/types.rs");
    assert!(
        !config_docs.contains("ASSAY_ALLOW_UNSIGNED_PACKS"),
        "RegistryConfig::from_env must not document the variable"
    );
}
