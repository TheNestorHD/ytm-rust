//! Declarative settings, bounded per-plugin storage and explicit clipboard buttons.
use super::{Manifest, Report};
use std::collections::{BTreeMap, HashSet};
use std::sync::{Arc, Mutex};
use mlua::{Lua, Table};
use serde::{Deserialize, Serialize};

const MAX_VALUE: usize = 2048;
const MAX_STORAGE: usize = 32 * 1024;
const MAX_KEYS: usize = 32;
const MAX_COPY: usize = 64 * 1024;

#[derive(Clone, Copy, Debug, Default, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum SettingKind {
    #[default]
    Text,
    Boolean,
    Choice,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Setting {
    pub key: String,
    pub label: String,
    #[serde(default)]
    pub kind: SettingKind,
    #[serde(default)]
    pub default: String,
    #[serde(default)]
    pub choices: Vec<String>,
}

impl Setting {
    pub fn accepts(&self, value: &str) -> bool {
        value.len() <= MAX_VALUE && match self.kind {
            SettingKind::Text => true,
            SettingKind::Boolean => matches!(value, "true" | "false"),
            SettingKind::Choice => self.choices.iter().any(|v| v == value),
        }
    }
}

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct PluginPrefs {
    pub approval: Option<String>,
    pub settings: BTreeMap<String, String>,
    pub storage: BTreeMap<String, String>,
    pub overlay_token: Option<String>,
    pub overlay_lyric_advance_ms: Option<i32>,
    pub streamerbot_dir: Option<String>,
    pub streamerbot_requests: Option<super::streamerbot::RequestPrefs>,
}

impl PluginPrefs {
    pub fn value(&self, setting: &Setting) -> String {
        self.settings.get(&setting.key).filter(|v| setting.accepts(v)).cloned().unwrap_or_else(|| setting.default.clone())
    }
}

fn valid_key(key: &str) -> bool {
    !key.is_empty() && key.len() <= 64 && key.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-' | b'.'))
}

pub(super) fn validate_settings(settings: &[Setting]) -> anyhow::Result<()> {
    let mut keys = HashSet::new();
    anyhow::ensure!(settings.len() <= 12 && settings.iter().all(|s|
        valid_key(&s.key) && keys.insert(&s.key) && !s.label.is_empty() && s.label.len() <= 96
        && s.accepts(&s.default) && s.choices.len() <= 16 && s.choices.iter().all(|v| !v.is_empty() && v.len() <= 128)),
        "invalid or duplicate plugin settings");
    Ok(())
}

fn valid_storage(values: &BTreeMap<String, String>) -> bool {
    values.len() <= MAX_KEYS && values.iter().all(|(k, v)| valid_key(k) && v.len() <= MAX_VALUE)
        && values.iter().map(|(k, v)| k.len() + v.len()).sum::<usize>() <= MAX_STORAGE
}

fn err(message: &str) -> mlua::Error { mlua::Error::RuntimeError(message.to_owned()) }

#[derive(Clone)]
pub(super) struct Shared {
    storage_allowed: bool,
    settings: Arc<BTreeMap<String, String>>,
    storage: Arc<Mutex<BTreeMap<String, String>>>,
    overlay_base: Option<String>,
}

impl Shared {
    pub(super) fn new(manifest: &Manifest, prefs: &PluginPrefs) -> Self {
        let storage = if manifest.has("storage") && valid_storage(&prefs.storage) { prefs.storage.clone() } else { BTreeMap::new() };
        Self { storage_allowed: manifest.has("storage"), settings: Arc::new(manifest.settings.iter().map(|s| (s.key.clone(), prefs.value(s))).collect()), storage: Arc::new(Mutex::new(storage)), overlay_base: None }
    }

    #[cfg(test)]
    pub(super) fn test() -> Self {
        Self { storage_allowed: false, settings: Arc::new(BTreeMap::new()), storage: Arc::new(Mutex::new(BTreeMap::new())), overlay_base: None }
    }

    pub(super) fn set_overlay(&mut self, base: String) {
        self.overlay_base = Some(base);
    }

    pub(super) fn stored(&self) -> Option<BTreeMap<String, String>> {
        if !self.storage_allowed { return None; }
        self.storage.try_lock().ok().map(|s| s.clone())
    }

    pub(super) fn register(&self, lua: &Lua, host: &Table, report: Arc<Mutex<Report>>) -> mlua::Result<()> {
        let base = self.overlay_base.clone();
        host.raw_set("overlay_url", lua.create_function(move |_, kind: String| {
            let base = base.as_deref().ok_or_else(|| err("obs_overlay permission and a running listener required"))?;
            if !super::overlay::is_page(&kind) {
                return Err(err("unknown overlay type"));
            }
            Ok(format!("{base}/{kind}"))
        })?)?;
        let settings = self.settings.clone();
        host.raw_set("get_setting", lua.create_function(move |_, key: String| Ok(settings.get(&key).cloned()))?)?;
        let storage = self.storage.clone();
        let allowed = self.storage_allowed;
        host.raw_set("storage_get", lua.create_function(move |_, key: String| {
            if !allowed { return Err(err("storage permission required")); }
            Ok(storage.lock().unwrap_or_else(|e| e.into_inner()).get(&key).cloned())
        })?)?;
        let storage = self.storage.clone();
        host.raw_set("storage_set", lua.create_function(move |_, (key, value): (String, Option<String>)| {
            if !allowed { return Err(err("storage permission required")); }
            if !valid_key(&key) { return Err(err("invalid storage key")); }
            let mut values = storage.lock().unwrap_or_else(|e| e.into_inner());
            let mut next = values.clone();
            if let Some(value) = value { next.insert(key, value); } else { next.remove(&key); }
            if !valid_storage(&next) { return Err(err("plugin storage limit exceeded")); }
            *values = next;
            Ok(())
        })?)?;
        host.raw_set("copy_button", lua.create_function(move |_, (label, value): (String, String)| {
            if label.is_empty() || label.len() > 96 || value.len() > MAX_COPY { return Err(err("invalid clipboard button")); }
            let mut r = report.lock().unwrap_or_else(|e| e.into_inner());
            if !r.copies.contains_key(&label) && r.copies.len() >= 8 { return Err(err("too many clipboard buttons")); }
            r.copies.insert(label, value);
            Ok(())
        })?)?;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_validate_types_and_defaults() {
        let good: Vec<Setting> = serde_json::from_str(r#"[{"key":"mode","label":"Mode","kind":"choice","choices":["a","b"],"default":"a"}]"#).unwrap();
        assert!(validate_settings(&good).is_ok());
        assert!(good[0].accepts("b"));
        assert!(!good[0].accepts("c"));
        let bad: Vec<Setting> = serde_json::from_str(r#"[{"key":"flag","label":"Flag","kind":"boolean","default":"maybe"}]"#).unwrap();
        assert!(validate_settings(&bad).is_err());
    }

    #[test]
    fn storage_bounds_and_permission() {
        let mut values = BTreeMap::new();
        values.insert("ok".into(), "a".repeat(MAX_VALUE));
        assert!(valid_storage(&values));
        values.insert("bad".into(), "b".repeat(MAX_VALUE + 1));
        assert!(!valid_storage(&values));
        let lua = Lua::new();
        let host = lua.create_table().unwrap();
        Shared::test().register(&lua, &host, Arc::new(Mutex::new(Report::default()))).unwrap();
        lua.globals().raw_set("ytm", host).unwrap();
        assert!(lua.load("ytm.storage_get('ok')").exec().is_err());
    }
}
