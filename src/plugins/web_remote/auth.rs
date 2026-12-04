//! Host-managed browser pairing. One-use QR codes are short-lived; persistent
//! device credentials are stored only as SHA-256 hashes outside plugin source.
use super::{Pairing, secret_eq};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::fs;
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

const MAX_DEVICES: usize = 16;
const MAX_FILE: usize = 64 * 1024;
const PAIR_TTL: Duration = Duration::from_secs(300);

#[derive(Clone)]
pub struct DeviceInfo {
    pub id: String,
    pub name: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Device {
    id: String,
    name: String,
    hash: String,
}

#[derive(Debug)]
pub(super) enum PairError {
    Invalid,
    Full,
    Unavailable,
}

pub(super) fn valid_token(value: &str) -> bool {
    value.len() == 64 && value.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

fn random_token() -> String {
    format!("{}{}", uuid::Uuid::new_v4().simple(), uuid::Uuid::new_v4().simple())
}

fn hash(token: &str) -> String {
    format!("{:x}", Sha256::digest(token.as_bytes()))
}

fn valid_name(name: &str) -> bool {
    !name.trim().is_empty() && name.len() <= 128 && !name.chars().any(char::is_control)
}

fn load(path: &Path) -> anyhow::Result<Vec<Device>> {
    let meta = match fs::symlink_metadata(path) {
        Ok(m) => m,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(vec![]),
        Err(e) => return Err(e.into()),
    };
    anyhow::ensure!(meta.file_type().is_file() && meta.len() <= MAX_FILE as u64, "invalid remote device store");
    let mut bytes = Vec::new();
    fs::File::open(path)?.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes)?;
    anyhow::ensure!(bytes.len() <= MAX_FILE, "remote device store too large");
    let devices: Vec<Device> = serde_json::from_slice(&bytes)?;
    let mut ids = std::collections::HashSet::new();
    let mut hashes = std::collections::HashSet::new();
    anyhow::ensure!(devices.len() <= MAX_DEVICES && devices.iter().all(|d| {
        d.id.len() == 32 && d.id.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
            && valid_name(&d.name) && valid_token(&d.hash) && ids.insert(&d.id) && hashes.insert(&d.hash)
    }), "invalid remote device store");
    Ok(devices)
}

/// A successful pairing/revocation is persisted before its response. A failed write
/// leaves the prior authorizations in effect; do not silently claim revocation.
fn save(path: &Path, devices: &[Device]) -> anyhow::Result<()> {
    let parent = path.parent().ok_or_else(|| anyhow::anyhow!("missing device store directory"))?;
    fs::create_dir_all(parent)?;
    let temp = parent.join(format!(".remote-{}.tmp", uuid::Uuid::new_v4().simple()));
    let result = (|| -> anyhow::Result<()> {
        let mut options = fs::OpenOptions::new();
        options.create_new(true).write(true);
        #[cfg(unix)]
        {
            use std::os::unix::fs::OpenOptionsExt;
            options.mode(0o600);
        }
        let mut file = options.open(&temp)?;
        file.write_all(&serde_json::to_vec(devices)?)?;
        file.sync_all()?;
        drop(file);
        fs::rename(&temp, path)?;
        Ok(())
    })();
    if result.is_err() { let _ = fs::remove_file(&temp); }
    result
}

fn generate(address: &str, lan: bool) -> anyhow::Result<(String, Pairing)> {
    let code = random_token();
    let url = format!("http://{address}/#{code}");
    let qr = qrcodegen::QrCode::encode_text(&url, qrcodegen::QrCodeEcc::Medium)
        .map_err(|_| anyhow::anyhow!("could not encode pairing QR"))?;
    let size = qr.size();
    let mut modules = Vec::with_capacity((size * size) as usize);
    for y in 0..size { for x in 0..size { modules.push(qr.get_module(x,y)); } }
    Ok((code, Pairing { url, address: address.to_owned(), lan, size, modules: Arc::new(modules), devices: vec![] }))
}

pub(super) struct Auth {
    path: PathBuf,
    devices: Vec<Device>,
    code: String,
    created: Instant,
    pairing: Pairing,
}

impl Auth {
    pub(super) fn new(path: PathBuf, address: String, lan: bool) -> anyhow::Result<Self> {
        let devices = load(&path)?;
        let (code, pairing) = generate(&address, lan)?;
        Ok(Self { path, devices, code, created: Instant::now(), pairing })
    }

    pub(super) fn view(&mut self) -> anyhow::Result<Pairing> {
        if self.created.elapsed() > PAIR_TTL { self.rotate()?; }
        let mut pairing = self.pairing.clone();
        pairing.devices = self.devices.iter().map(|d| DeviceInfo { id:d.id.clone(), name:d.name.clone() }).collect();
        Ok(pairing)
    }

    pub(super) fn rotate(&mut self) -> anyhow::Result<()> {
        let (code, pairing) = generate(&self.pairing.address, self.pairing.lan)?;
        self.code = code;
        self.pairing = pairing;
        self.created = Instant::now();
        Ok(())
    }

    pub(super) fn authorize(&self, token: &str) -> Option<String> {
        if !valid_token(token) { return None; }
        let hash = hash(token);
        self.devices.iter().find(|d| secret_eq(&d.hash, &hash)).map(|d| d.id.clone())
    }

    pub(super) fn has_device(&self, id: &str) -> bool {
        self.devices.iter().any(|d| d.id == id)
    }

    pub(super) fn pair(&mut self, code: &str, name: &str) -> Result<String, PairError> {
        if self.created.elapsed() > PAIR_TTL || !secret_eq(code, &self.code) || !valid_name(name) {
            return Err(PairError::Invalid);
        }
        if self.devices.len() >= MAX_DEVICES { return Err(PairError::Full); }
        let token = random_token();
        let (code, pairing) = generate(&self.pairing.address, self.pairing.lan).map_err(|_| PairError::Unavailable)?;
        let mut next = self.devices.clone();
        next.push(Device { id:uuid::Uuid::new_v4().simple().to_string(), name:name.trim().to_owned(), hash:hash(&token) });
        save(&self.path, &next).map_err(|_| PairError::Unavailable)?;
        self.devices = next;
        self.code = code;
        self.pairing = pairing;
        self.created = Instant::now();
        Ok(token)
    }

    pub(super) fn revoke(&mut self, id: Option<&str>) -> anyhow::Result<()> {
        let mut next = self.devices.clone();
        match id {
            Some(id) => {
                anyhow::ensure!(self.has_device(id), "device not found");
                next.retain(|d| d.id != id);
            }
            None => next.clear(),
        }
        let (code, pairing) = generate(&self.pairing.address, self.pairing.lan)?;
        save(&self.path, &next)?;
        self.devices = next;
        self.code = code;
        self.pairing = pairing;
        self.created = Instant::now();
        Ok(())
    }
}
