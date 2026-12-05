//! Streamer.bot action package using the existing Stream Deck WebSocket.
//! No extra listener, no credentials, and no changes to the native wire format.
//! Export schema 23 follows the official Streamer.bot 1.0.1 documentation example.
//! The native WebSocket client and its two trigger bindings are configured once
//! in Streamer.bot; their serialized schemas are not assumed here.
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const URL: &str = "ws://127.0.0.1:26540";
const COMMON: &str = include_str!("../../assets/streamerbot/common.cs");
const RECEIVE: &str = include_str!("../../assets/streamerbot/receive.cs");
const DISCONNECTED: &str = include_str!("../../assets/streamerbot/disconnected.cs");
const NOW_PLAYING: &str = include_str!("../../assets/streamerbot/now-playing.cs");
const CONTROL: &str = include_str!("../../assets/streamerbot/control.cs");

fn source(body: &str) -> String {
    format!("using System;\nusing System.Collections.Generic;\nusing Newtonsoft.Json.Linq;\n\npublic class CPHInline\n{{\n{COMMON}\n{body}\n}}\n")
}

fn id(n: usize) -> String {
    format!("87e4a5d2-1f80-4ab2-88c9-{n:012x}")
}

fn action(n: usize, name: &str, description: &str, body: &str, receiver: bool, references: &[String]) -> Value {
    json!({
        "id": id(100+n),
        "queue": null,
        "enabled": true,
        "excludeFromHistory": receiver,
        "excludeFromPending": receiver,
        "name": format!("[ytm-rs] {name}"),
        "group": "ytm-rs",
        "alwaysRun": false,
        "randomAction": false,
        "concurrent": false,
        "triggers": [],
        "subActions": [{
            "name": name,
            "description": description,
            "references": references,
            "byteCode": STANDARD.encode(source(body).as_bytes()),
            "precompile": true,
            "delayStart": false,
            "saveResultToVariable": false,
            "saveToVariable": "",
            "id": id(1000+n),
            "weight": 0,
            "type": 99999,
            "parentId": null,
            "enabled": true,
            "index": 0
        }],
        "collapsedGroups": []
    })
}

fn control(payload: Value, needs_volume: bool) -> String {
    // JSON payload is generated from fixed literals, not user text.
    // Escape double quotes for a C# verbatim string.
    let payload = format!("@\"{}\"", payload.to_string().replace('"', "\"\""));
    CONTROL.replace("__PAYLOAD__", &payload)
        .replace("__NEEDS_VOLUME__", if needs_volume { "true" } else { "false" })
}

fn package(references: &[String]) -> Value {
    let mut actions = vec![
        action(0, "Receive snapshot", "Bind only the ytm-rs WebSocket Client Message trigger. Precompile on startup to register custom triggers.", RECEIVE, true, references),
        action(1, "Disconnected", "Bind the ytm-rs WebSocket Client Connection Closed trigger.", DISCONNECTED, false, references),
        action(2, "Now playing", "Populates ytmTitle, ytmArtist, ytmNowPlaying and other arguments for following sub-actions.", NOW_PLAYING, false, references),
    ];
    let controls = [
        ("Play / pause", json!({"cmd":"toggle"}), false),
        ("Next", json!({"cmd":"next"}), false),
        ("Previous", json!({"cmd":"prev"}), false),
        ("Volume up", json!({"cmd":"volume_up"}), false),
        ("Volume down", json!({"cmd":"volume_down"}), false),
        ("Set volume", json!({"cmd":"set_volume","value":0}), true),
        ("Toggle like", json!({"cmd":"like"}), false),
        ("Like", json!({"cmd":"like","value":true}), false),
        ("Unlike", json!({"cmd":"like","value":false}), false),
        ("Toggle shuffle", json!({"cmd":"shuffle"}), false),
        ("Cycle repeat", json!({"cmd":"repeat"}), false),
        ("Repeat off", json!({"cmd":"repeat","value":"off"}), false),
        ("Repeat all", json!({"cmd":"repeat","value":"all"}), false),
        ("Repeat one", json!({"cmd":"repeat","value":"one"}), false),
    ];
    for (n, (name, payload, volume)) in controls.into_iter().enumerate() {
        let description = if volume {
            "Accepts an integer from 0 to 100 from ytmVolumePercent, rawInput or input0 (for example !vol 50). No extra sub-action required for chat commands."
        } else { "Send an allowlisted command through the configured ytm-rs WebSocket client." };
        actions.push(action(n+3, name, description, &control(payload, volume), false, references));
    }
    json!({
        "meta": {
            "name": "ytm-rs Streamer.bot integration",
            "author": "ytm-rs contributors",
            "version": "1.0.2",
            "description": "Experimental actions. Add a WebSocket client for ws://127.0.0.1:26540 and bind Message/Connection Closed as documented.",
            "autoRunAction": null,
            "minimumVersion": "1.0.0"
        },
        "data": {
            "actions": actions,
            "queues": [],
            "commands": [],
            "websocketServers": [],
            "websocketClients": [],
            "timers": []
        },
        "version": 23,
        "exportedFrom": "1.0.1",
        "minimumVersion": "1.0.0"
    })
}

/// The exact reference set found by Streamer.bot 1.0.7's Find Refs on Windows.
fn reference_paths(directory: &Path, windows: &Path) -> anyhow::Result<Vec<String>> {
    anyhow::ensure!(directory.is_absolute() && windows.is_absolute(), "Select the absolute Streamer.bot installation folder");
    let framework = windows.join("Microsoft.NET").join("Framework64").join("v4.0.30319");
    let paths = [
        directory.join("Newtonsoft.Json.dll"),
        framework.join("mscorlib.dll"),
        framework.join("System.dll"),
    ];
    paths.into_iter().map(|path| {
        anyhow::ensure!(path.is_file(), "Required Streamer.bot C# reference not found: {}", path.display());
        Ok(path.to_string_lossy().into_owned())
    }).collect()
}

pub fn references(directory: &Path) -> anyhow::Result<Vec<String>> {
    let windows = std::env::var_os("WINDIR").or_else(|| std::env::var_os("SystemRoot"))
        .map(PathBuf::from).ok_or_else(|| anyhow::anyhow!("The local Streamer.bot import requires Windows and .NET Framework 4.x"))?;
    reference_paths(directory, &windows)
}

/// Streamer.bot's SBAE envelope: the four-byte magic, gzip JSON, then Base64.
fn encode_package(references: &[String]) -> anyhow::Result<String> {
    let mut encoder = GzEncoder::new(b"SBAE".to_vec(), Compression::default());
    encoder.write_all(&serde_json::to_vec(&package(references))?)?;
    Ok(STANDARD.encode(encoder.finish()?))
}

pub fn import_string(directory: &Path) -> anyhow::Result<String> {
    encode_package(&references(directory)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use std::{collections::HashSet, io::Read};

    #[test]
    fn resolves_references_without_assuming_drive_or_install_folder() {
        let root = std::env::temp_dir().join(format!("ytm-streamerbot-{}", uuid::Uuid::new_v4()));
        let install = root.join("Streamer.bot custom");
        let windows = root.join("Windows custom");
        let framework = windows.join("Microsoft.NET").join("Framework64").join("v4.0.30319");
        std::fs::create_dir_all(&install).unwrap();
        std::fs::create_dir_all(&framework).unwrap();
        std::fs::write(install.join("Newtonsoft.Json.dll"), []).unwrap();
        std::fs::write(framework.join("mscorlib.dll"), []).unwrap();
        assert!(reference_paths(&install, &windows).is_err());
        std::fs::write(framework.join("System.dll"), []).unwrap();
        let refs = reference_paths(&install, &windows).unwrap();
        assert_eq!(refs.len(), 3);
        assert_eq!(Path::new(&refs[0]), install.join("Newtonsoft.Json.dll"));
        assert_eq!(Path::new(&refs[1]), framework.join("mscorlib.dll"));
        assert_eq!(Path::new(&refs[2]), framework.join("System.dll"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn export_envelope_round_trips_and_actions_have_unique_ids() {
        let references = vec![r"C:\Streamer.bot\Newtonsoft.Json.dll".to_owned(), r"C:\Windows\Microsoft.NET\Framework64\v4.0.30319\mscorlib.dll".to_owned(), r"C:\Windows\Microsoft.NET\Framework64\v4.0.30319\System.dll".to_owned()];
        let encoded = encode_package(&references).unwrap();
        assert!(!encoded.contains('\n'));
        let bytes = STANDARD.decode(encoded).unwrap();
        assert_eq!(&bytes[..4], b"SBAE");
        let mut decoded = String::new();
        GzDecoder::new(&bytes[4..]).read_to_string(&mut decoded).unwrap();
        let result: Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(result, package(&references));
        let actions = result["data"]["actions"].as_array().unwrap();
        assert_eq!(actions.len(), 17);
        assert!(result["data"]["websocketClients"].as_array().unwrap().is_empty());
        let mut ids = HashSet::new();
        for a in actions {
            assert!(ids.insert(a["id"].as_str().unwrap()));
            let sub = &a["subActions"][0];
            assert!(ids.insert(sub["id"].as_str().unwrap()));
            assert_eq!(sub["type"], 99999);
            assert_eq!(sub["references"], json!(references));
            assert_eq!(sub["precompile"], true);
            let code = String::from_utf8(STANDARD.decode(sub["byteCode"].as_str().unwrap()).unwrap()).unwrap();
            assert!(code.contains("class CPHInline"));
            assert!(!code.contains("__PAYLOAD__"));
            assert!(!code.contains("__NEEDS_VOLUME__"));
        }
    }
}
