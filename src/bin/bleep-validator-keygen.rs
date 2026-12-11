use bleep_consensus::validator_identity::{ValidatorIdentity, ValidatorRegistry};
use bleep_crypto::{generate_tx_keypair, sign_tx_payload, tx_payload, KyberKem, KyberPublicKey};
use std::env;
use std::collections::HashSet;
use std::fs::{self, OpenOptions};
use std::io::Write;
#[cfg(unix)]
use std::os::unix::fs::PermissionsExt;
use std::path::PathBuf;

fn write_private(path: PathBuf, bytes: &[u8]) -> Result<(), Box<dyn std::error::Error>> {
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(&path)?;
    file.write_all(hex::encode(bytes).as_bytes())?;
    #[cfg(unix)]
    fs::set_permissions(&path, std::fs::Permissions::from_mode(0o600))?;
    Ok(())
}

fn create_registry(args: &[String]) -> Result<(), Box<dyn std::error::Error>> {
    if args.len() < 5 || (args.len() - 2) % 3 != 0 {
        return Err(
            "usage: bleep-validator-keygen registry OUTPUT ID STATE_DIR STAKE [ID STATE_DIR STAKE ...]"
                .into(),
        );
    }

    let output = PathBuf::from(&args[1]);
    let mut registry = ValidatorRegistry::new();
    let mut signing_keys = HashSet::new();
    for validator_args in args[2..].chunks_exact(3) {
        let id = &validator_args[0];
        let state_dir = PathBuf::from(&validator_args[1]);
        let stake = validator_args[2].parse::<u64>()?;
        if stake == 0 {
            return Err(format!("validator {id} stake must be greater than zero").into());
        }

        let signing_public_key =
            hex::decode(fs::read_to_string(state_dir.join("sphincs.public"))?.trim())?;
        let signing_secret_key =
            hex::decode(fs::read_to_string(state_dir.join("sphincs.secret"))?.trim())?;
        let kyber_public_key =
            hex::decode(fs::read_to_string(state_dir.join("kyber.public"))?.trim())?;
        if signing_public_key.len() != 64 || signing_secret_key.len() != 128 {
            return Err(format!("validator {id} has invalid SPHINCS+ key lengths").into());
        }
        if !signing_keys.insert(signing_public_key.clone()) {
            return Err(format!("validator {id} reuses another validator's SPHINCS+ key").into());
        }
        let kyber_public_key = KyberPublicKey::from_bytes(kyber_public_key)?;
        kyber_public_key.validate()?;
        let challenge = tx_payload(
            bleep_crypto::DEFAULT_CHAIN_ID,
            id,
            "validator-registry-bootstrap",
            stake,
            1,
            0,
        );
        let signature = sign_tx_payload(&challenge, &signing_secret_key)?;
        if !bleep_crypto::tx_signer::verify_tx_signature(
            &challenge,
            &signature,
            &signing_public_key,
        ) {
            return Err(format!("validator {id} SPHINCS+ keypair does not match").into());
        }
        let vrf_public_key =
            bleep_consensus::pos_engine::PoSConsensusEngine::derive_vrf_public_key(
                &signing_secret_key,
            )?;
        let identity = ValidatorIdentity::new_with_vrf_public_key(
            id.clone(),
            kyber_public_key.to_vec(),
            hex::encode(signing_public_key),
            vrf_public_key,
            u128::from(stake),
            0,
        )?;
        registry.register_validator(identity)?;
        registry.activate_validator(id)?;
    }

    let snapshot = registry.to_persistent_bytes()?;
    fs::write(&output, snapshot)?;
    println!(
        "wrote {} active validators to {}",
        registry.active_validator_count(),
        output.display()
    );
    Ok(())
}

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let args: Vec<String> = env::args().skip(1).collect();
    if args.first().map(String::as_str) == Some("registry") {
        return create_registry(&args);
    }
    if env::args().nth(1).as_deref() == Some("sign") {
        let state_dir = PathBuf::from(env::args().nth(2).ok_or("missing state directory")?);
        let label = env::args().nth(3).ok_or("missing validator label")?;
        let amount: u64 = env::args().nth(4).ok_or("missing stake amount")?.parse()?;
        let timestamp: u64 = env::args()
            .nth(5)
            .ok_or("missing challenge timestamp")?
            .parse()?;
        let secret = hex::decode(fs::read_to_string(state_dir.join("sphincs.secret"))?.trim())?;
        let signature = sign_tx_payload(
            &tx_payload(
                bleep_crypto::DEFAULT_CHAIN_ID,
                &label,
                "validator",
                amount,
                timestamp,
                0,
            ),
            &secret,
        )?;
        println!("{}", hex::encode(signature));
        return Ok(());
    }
    let state_dir = args.first().ok_or(
        "usage: bleep-validator-keygen STATE_DIR | registry OUTPUT ID STATE_DIR STAKE [...]",
    )?;
    let dir = PathBuf::from(state_dir);
    fs::create_dir_all(&dir)?;
    let sphincs_secret = dir.join("sphincs.secret");
    let kyber_secret = dir.join("kyber.secret");
    if sphincs_secret.exists() || kyber_secret.exists() {
        println!("existing");
        return Ok(());
    }
    let (sphincs_public, sphincs_secret_bytes) = generate_tx_keypair();
    let (kyber_public, kyber_secret_value) = KyberKem::keygen()?;
    write_private(dir.join("validator.key"), &sphincs_secret_bytes)?;
    write_private(sphincs_secret, &sphincs_secret_bytes)?;
    write_private(kyber_secret, kyber_secret_value.as_bytes())?;
    fs::write(dir.join("sphincs.public"), hex::encode(sphincs_public))?;
    fs::write(
        dir.join("kyber.public"),
        hex::encode(kyber_public.as_bytes()),
    )?;
    println!("created");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn registry_command_creates_shared_active_committee() {
        let temp_dir = tempfile::tempdir().expect("temporary directory");
        let output = temp_dir.path().join("validator-registry.json");
        let mut args = vec!["registry".to_string(), output.display().to_string()];

        for index in 1..=4 {
            let id = format!("validator-{index}");
            let state_dir = temp_dir.path().join(&id);
            fs::create_dir_all(&state_dir).expect("create validator directory");
            let (signing_public_key, signing_secret_key) = generate_tx_keypair();
            let (kyber_public_key, _) = KyberKem::keygen().expect("generate Kyber key");
            fs::write(
                state_dir.join("sphincs.public"),
                hex::encode(signing_public_key),
            )
            .expect("write signing public key");
            fs::write(
                state_dir.join("sphincs.secret"),
                hex::encode(signing_secret_key),
            )
            .expect("write signing secret key");
            fs::write(
                state_dir.join("kyber.public"),
                hex::encode(kyber_public_key.as_bytes()),
            )
            .expect("write Kyber public key");
            args.extend([id, state_dir.display().to_string(), "1000000".to_string()]);
        }

        create_registry(&args).expect("create validator registry");
        let registry = ValidatorRegistry::from_persistent_bytes(
            &fs::read(output).expect("read validator registry"),
        )
        .expect("decode validator registry");
        assert_eq!(registry.active_validator_count(), 4);
        assert!(registry
            .get_active_validators()
            .iter()
            .all(|validator| validator.can_participate()));
    }
}
