//! Packs a built Homeview into the three files a display installs from, and signs them.
//! The release workflow runs it; it also works by hand:
//!
//! ```text
//! cargo run -p homeview-system --example package_release -- <program> <folder>
//! ```
//!
//! The private half of the signing key is read from the environment variable
//! `HOMEVIEW_SIGNING_KEY` (the contents of `homeview-signing.key`), or from that file in
//! the current folder. Before anything is kept, the files are checked exactly as a display
//! checks them, against the public key in `deploy/update-key.pub`: a release that displays
//! would refuse is never produced.

use std::io::Write;
use std::path::{Path, PathBuf};

use anyhow::{anyhow, bail, Context, Result};
use homeview_system::service::UpdateSettings;
use homeview_system::update::{self, ASSET_NAME};
use sha2::{Digest, Sha256};

fn signing_key() -> Result<String> {
    let text = match std::env::var("HOMEVIEW_SIGNING_KEY") {
        Ok(text) if !text.trim().is_empty() => text,
        _ => std::fs::read_to_string("homeview-signing.key").map_err(|_| {
            anyhow!(
                "No signing key. Set HOMEVIEW_SIGNING_KEY to the contents of \
                 homeview-signing.key (in GitHub: the repository secret of that name), or \
                 run this where that file is."
            )
        })?,
    };
    // The key file has a comment line and the key; a secret pasted as the key alone works
    // too.
    let text = text.trim();
    Ok(if text.lines().count() >= 2 {
        format!("{text}\n")
    } else {
        format!("untrusted comment: Homeview update signing key\n{text}\n")
    })
}

fn main() -> Result<()> {
    let mut args = std::env::args().skip(1);
    let (Some(program), Some(folder)) = (args.next(), args.next()) else {
        bail!("usage: package_release <program> <folder>");
    };
    let folder = PathBuf::from(folder);

    let public_key = UpdateSettings::resolve("", "").public_key;
    if public_key.is_empty() {
        bail!(
            "deploy/update-key.pub holds no key yet. Make one first: \
             cargo run -p homeview-system --example signing_key"
        );
    }

    let program_bytes =
        std::fs::read(&program).with_context(|| format!("could not read {program}"))?;
    if program_bytes.is_empty() {
        bail!("{program} is empty");
    }
    let mut encoder = flate2::write::GzEncoder::new(Vec::new(), flate2::Compression::best());
    encoder.write_all(&program_bytes)?;
    let packed = encoder.finish()?;

    let digest: String = Sha256::digest(&packed)
        .iter()
        .map(|byte| format!("{byte:02x}"))
        .collect();
    let checksum = format!("{digest}  {ASSET_NAME}\n");

    let secret = minisign::SecretKeyBox::from_string(&signing_key()?)
        .and_then(|key| key.into_secret_key(Some(String::new())))
        .map_err(|err| anyhow!("the signing key could not be read: {err}"))?;
    let signature = minisign::sign(
        None,
        &secret,
        std::io::Cursor::new(&packed),
        Some(&format!("file:{ASSET_NAME}")),
        Some("signature from the Homeview signing key"),
    )
    .map_err(|err| anyhow!("signing failed: {err}"))?
    .into_string();

    // What a display will do with these three files.
    update::verify_checksum(&packed, &checksum)
        .map_err(|err| anyhow!("the checksum does not check out: {err}"))?;
    update::verify_signature(&packed, &signature, &public_key).map_err(|_| {
        anyhow!(
            "The signing key does not belong to the public key in deploy/update-key.pub, \
             so displays would refuse this release. Nothing was written."
        )
    })?;

    std::fs::create_dir_all(&folder)?;
    let write = |name: String, bytes: &[u8]| -> Result<()> {
        let path: &Path = &folder.join(name);
        std::fs::write(path, bytes).with_context(|| format!("could not write {}", path.display()))
    };
    write(ASSET_NAME.to_string(), &packed)?;
    write(format!("{ASSET_NAME}.sha256"), checksum.as_bytes())?;
    write(format!("{ASSET_NAME}.minisig"), signature.as_bytes())?;

    println!(
        "{ASSET_NAME}: {:.1} MB packed from {:.1} MB, checked and signed, in {}",
        packed.len() as f64 / 1e6,
        program_bytes.len() as f64 / 1e6,
        folder.display()
    );
    Ok(())
}
