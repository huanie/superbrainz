//! Embeds optional OAuth build configuration from `.env` into `option_env!` at compile time.

use std::{fs, path::PathBuf};

const KEYS: &[&str] = &[
    "MB_CLIENT_ID",
    "MB_CLIENT_SECRET",
    "CB_CLIENT_ID",
    "CB_CLIENT_SECRET",
    "OAUTH_CALLBACK_PORT",
];

fn main() {
    let manifest_dir = PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap_or_default());
    let env_path = manifest_dir.join(".env");
    println!("cargo:rerun-if-changed={}", env_path.display());
    for key in KEYS {
        println!("cargo:rerun-if-env-changed={key}");
    }

    let Ok(contents) = fs::read_to_string(&env_path) else {
        return;
    };

    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else {
            continue;
        };
        let key = key.trim();
        if !KEYS.contains(&key) || std::env::var_os(key).is_some() {
            continue;
        }
        let value = unquote(value.trim());
        if !value.is_empty() {
            println!("cargo:rustc-env={key}={value}");
        }
    }
}

fn unquote(value: &str) -> &str {
    if value.len() >= 2
        && ((value.starts_with('"') && value.ends_with('"'))
            || (value.starts_with('\'') && value.ends_with('\'')))
    {
        &value[1..value.len() - 1]
    } else {
        value
    }
}
