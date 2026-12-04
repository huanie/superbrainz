use std::fs;

const ENV_KEYS: &[&str] = &[
    "MB_CLIENT_ID",
    "MB_CLIENT_SECRET",
    "CB_CLIENT_ID",
    "CB_CLIENT_SECRET",
    "OAUTH_CALLBACK_PORT",
];

fn main() {
    println!("cargo:rerun-if-changed=.env");
    for key in ENV_KEYS {
        println!("cargo:rerun-if-env-changed={key}");
    }

    let Ok(contents) = fs::read_to_string(".env") else {
        return;
    };
    for line in contents.lines() {
        let line = line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, raw_value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !ENV_KEYS.contains(&key) || std::env::var_os(key).is_some() {
            continue;
        }
        let value = raw_value.trim();
        let value = value
            .strip_prefix('"')
            .and_then(|v| v.strip_suffix('"'))
            .or_else(|| value.strip_prefix('\'').and_then(|v| v.strip_suffix('\'')))
            .unwrap_or(value);
        println!("cargo:rustc-env={key}={value}");
    }
}
