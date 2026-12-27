use reqwest::Url;
use serde::{Deserialize, Serialize};
use std::{fs, io, net::IpAddr, path::Path};
use uuid::Uuid;

const FILE: &str = "desktop-update.json";

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Config {
    pub endpoint: String,
    pub public_key: String,
}

pub fn lan(url: &Url) -> bool {
    if !matches!(url.scheme(), "http" | "https")
        || !url.username().is_empty()
        || url.password().is_some()
        || url.fragment().is_some()
    {
        return false;
    }
    match url
        .host_str()
        .and_then(|host| host.trim_matches(['[', ']']).parse::<IpAddr>().ok())
    {
        Some(IpAddr::V4(ip)) => ip.is_loopback() || ip.is_private(),
        Some(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local(),
        None => false,
    }
}

impl Config {
    pub fn validate(&self) -> Result<Url, &'static str> {
        let url = Url::parse(self.endpoint.trim())
            .map_err(|_| "La dirección de actualización no es válida.")?;
        if !lan(&url)
            || self.endpoint.len() > 2048
            || !(16..=4096).contains(&self.public_key.trim().len())
        {
            return Err("Usá una IP privada de tu red local y una clave pública de actualización.");
        }
        Ok(url)
    }

    pub fn read(directory: &Path) -> io::Result<Option<Self>> {
        match fs::read_to_string(directory.join(FILE)) {
            Ok(text) => serde_json::from_str(&text)
                .map(Some)
                .map_err(io::Error::other),
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(error) => Err(error),
        }
    }

    pub fn clear(directory: &Path) -> io::Result<()> {
        match fs::remove_file(directory.join(FILE)) {
            Err(error) if error.kind() == io::ErrorKind::NotFound => Ok(()),
            result => result,
        }
    }

    pub fn save(&self, directory: &Path) -> io::Result<()> {
        fs::create_dir_all(directory)?;
        let path = directory.join(FILE);
        let temp = directory.join(format!(".desktop-update-{}.tmp", Uuid::new_v4()));
        let content = serde_json::to_vec_pretty(self).map_err(io::Error::other)?;
        let result = fs::write(&temp, content).and_then(|_| fs::rename(&temp, &path));
        if result.is_err() {
            let _ = fs::remove_file(temp);
        }
        result
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn accepts_only_literal_private_hosts_without_user_info() {
        for address in [
            "http://127.0.0.1:8123/latest.json",
            "https://192.168.2.4/update",
            "http://10.0.0.4/",
            "http://[fd12::55]:8123/latest.json",
        ] {
            assert!(lan(&Url::parse(address).unwrap()), "{address}");
        }
        for address in [
            "https://example.com/update",
            "http://public.lan/",
            "http://169.254.169.254/",
            "http://8.8.8.8/",
            "http://192.168.1.1@8.8.8.8/",
            "ftp://127.0.0.1/update",
            "http://100.64.1.1/",
        ] {
            assert!(!lan(&Url::parse(address).unwrap()), "{address}");
        }
    }
}
