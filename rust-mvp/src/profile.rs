use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{fmt::Write as _, fs, io, path::Path};

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Profile {
    pub name: String,
    pub version: String,
    pub mission: String,
    pub memory: MemoryPolicy,
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemoryPolicy {
    pub read: bool,
    pub max_observations: usize,
}

impl Profile {
    pub fn load(path: Option<&Path>) -> io::Result<Self> {
        let text = match path {
            Some(path) => fs::read_to_string(path)?,
            None => include_str!("../profiles/lector-proyecto.toml").to_owned(),
        };
        let profile: Self = toml::from_str(&text)
            .map_err(|_| io::Error::other("El perfil TOML tiene un formato inválido."))?;
        let valid_name = !profile.name.is_empty()
            && profile.name.len() <= 64
            && profile
                .name
                .bytes()
                .all(|b| b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_'));
        let version = semver::Version::parse(&profile.version);
        if !valid_name
            || version.is_err()
            || profile.mission.trim().is_empty()
            || profile.mission.len() > 2000
            || !(1..=8).contains(&profile.memory.max_observations)
        {
            return Err(io::Error::other(
                "El perfil necesita nombre, versión semántica, misión y un límite de memoria entre 1 y 8.",
            ));
        }
        Ok(profile)
    }

    pub fn snapshot(&self) -> (String, String) {
        let policy = serde_json::to_string(self).expect("perfil serializable");
        let mut hash = String::with_capacity(64);
        for byte in Sha256::digest(policy.as_bytes()) {
            write!(&mut hash, "{byte:02x}").expect("hash hexadecimal");
        }
        (hash, policy)
    }
}
