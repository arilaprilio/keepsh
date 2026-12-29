fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    println!("cargo::rustc-check-cfg=cfg(feature_libsecret)");
    println!("cargo::rustc-check-cfg=cfg(feature_openssl_crypto)");

    if let Err(err) = pkg_config::Config::new()
        .atleast_version("0.18")
        .probe("libsecret-1")
    {
        println!(
            "cargo::warning=libsecret-1 not found via pkg-config ({err}); credential storage will use encrypted local vault"
        );
    } else {
        println!("cargo::rustc-cfg=feature_libsecret");
    }

    if let Err(err) = pkg_config::Config::new().probe("libcrypto") {
        println!(
            "cargo::warning=libcrypto not found via pkg-config ({err}); encrypted local vault fallback disabled"
        );
    } else {
        println!("cargo::rustc-cfg=feature_openssl_crypto");
    }
}
