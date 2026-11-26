//! Makes the key that Homeview updates are signed with. Run it once:
//!
//! ```text
//! cargo run -p homeview-system --example signing_key
//! ```
//!
//! The private half goes to `homeview-signing.key` in the folder you run it from. It is
//! what lets you publish updates, so keep a copy somewhere safe and never commit or share
//! it. The public half goes into `deploy/update-key.pub`, which is committed: it is built
//! into Homeview, and displays use it to check that an update really came from you.

use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};

const PRIVATE_FILE: &str = "homeview-signing.key";

fn main() -> Result<()> {
    let private_path = PathBuf::from(PRIVATE_FILE);
    let public_path = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../deploy/update-key.pub");
    let public_file = std::fs::read_to_string(&public_path)
        .with_context(|| format!("could not read {}", public_path.display()))?;

    // Displays that are already installed only accept the key they were built with, so an
    // existing key is never replaced by accident.
    if private_path.exists() {
        bail!(
            "{PRIVATE_FILE} already exists and is left alone. Displays only accept updates \
             signed with the key they were installed with."
        );
    }
    if !homeview_system::update::key_line(&public_file).is_empty() {
        bail!(
            "deploy/update-key.pub already holds a key. Displays installed with it would \
             refuse updates signed with a new one. To start again on purpose, remove the key \
             line from that file first."
        );
    }

    // No password: GitHub has to be able to sign with it unattended. (Asking for one with
    // an empty answer, rather than asking for none, is what gives the key the checksum it
    // is read back with.)
    let minisign::KeyPair { pk, sk } =
        minisign::KeyPair::generate_encrypted_keypair(Some(String::new()))
            .map_err(|err| anyhow!("could not make a key: {err}"))?;
    let private = sk
        .to_box(Some(
            "Homeview update signing key. Private: never share or commit.",
        ))
        .map_err(|err| anyhow!("could not write the key: {err}"))?
        .into_string();
    std::fs::write(&private_path, private)
        .with_context(|| format!("could not write {PRIVATE_FILE}"))?;

    let mut with_key = public_file.trim_end().to_string();
    with_key.push('\n');
    with_key.push_str(&pk.to_base64());
    with_key.push('\n');
    std::fs::write(&public_path, with_key)
        .with_context(|| format!("could not write {}", public_path.display()))?;

    println!("Made a new signing key.");
    println!();
    println!("  Private half: {PRIVATE_FILE}");
    println!("    Keep a copy somewhere safe. Without it you cannot publish updates that");
    println!("    your displays accept. Never commit or share it.");
    println!(
        "  Public half:  deploy/update-key.pub  ({})",
        pk.to_base64()
    );
    println!("    Commit this file. It is built into Homeview from now on.");
    println!();
    println!("Next, give GitHub the private half so it can sign releases:");
    println!("  gh secret set HOMEVIEW_SIGNING_KEY < {PRIVATE_FILE}");
    println!("or on github.com: Settings > Secrets and variables > Actions > New repository");
    println!("secret, named HOMEVIEW_SIGNING_KEY, holding the whole contents of that file.");
    Ok(())
}
