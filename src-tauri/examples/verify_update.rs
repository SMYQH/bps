//! Verify the staged installer using the same public key and signature format as the updater.
use base64::{engine::general_purpose::STANDARD, Engine};
use minisign_verify::{PublicKey, Signature};
use std::{env, fs};

fn decode(value: &str) -> Result<String, Box<dyn std::error::Error>> {
    Ok(String::from_utf8(STANDARD.decode(value.trim())?)?)
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let mut args = env::args_os().skip(1);
    let installer = args.next().ok_or("missing installer")?;
    let signature = args.next().ok_or("missing signature")?;
    let key = PublicKey::decode(&decode(&env::var("SMARTER_GPT_UPDATE_PUBKEY")?)?)?;
    let signature = Signature::decode(&decode(&fs::read_to_string(signature)?)?)?;
    key.verify(&fs::read(installer)?, &signature, true)?;
    Ok(())
}
