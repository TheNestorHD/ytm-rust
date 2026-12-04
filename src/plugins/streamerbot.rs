//! Streamer.bot action package using the existing Stream Deck WebSocket.
//! No extra listener, no credentials, and no changes to the native wire format.
//! Export schema 23 follows the official Streamer.bot 1.0.1 documentation example.
//! The native WebSocket client and its two trigger bindings are configured once
//! in Streamer.bot; their serialized schemas are not assumed here.
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use std::io::Write;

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

fn action(n: usize, name: &str, description: &str, body: &str, receiver: bool) -> Value {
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
            "references": ["Newtonsoft.Json.dll"],
            "byteCode": STANDARD.encode(source(body).as_bytes()),
            "precompile": receiver,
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

fn package() -> Value {
    let mut actions = vec![
        action(0, "Receive snapshot", "Bind only the ytm-rs WebSocket Client Message trigger. Precompile on startup to register custom triggers.", RECEIVE, true),
        action(1, "Disconnected", "Bind the ytm-rs WebSocket Client Connection Closed trigger.", DISCONNECTED, false),
        action(2, "Now playing", "Populates ytmTitle, ytmArtist, ytmNowPlaying and other arguments for following sub-actions.", NOW_PLAYING, false),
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
            "Set ytmVolumePercent (0-100) with a preceding Set Argument sub-action."
        } else { "Send an allowlisted command through the configured ytm-rs WebSocket client." };
        actions.push(action(n+3, name, description, &control(payload, volume), false));
    }
    json!({
        "meta": {
            "name": "ytm-rs Streamer.bot integration",
            "author": "ytm-rs contributors",
            "version": "1.0.0",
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

/// Streamer.bot's SBAE envelope: the four-byte magic, gzip JSON, then Base64.
pub fn import_string() -> anyhow::Result<String> {
    let mut encoder = GzEncoder::new(b"SBAE".to_vec(), Compression::default());
    encoder.write_all(&serde_json::to_vec(&package())?)?;
    Ok(STANDARD.encode(encoder.finish()?))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::read::GzDecoder;
    use std::{collections::HashSet, io::Read};

    #[test]
    fn export_envelope_round_trips_and_actions_have_unique_ids() {
        let encoded = import_string().unwrap();
        assert!(!encoded.contains('\n'));
        let bytes = STANDARD.decode(encoded).unwrap();
        assert_eq!(&bytes[..4], b"SBAE");
        let mut decoded = String::new();
        GzDecoder::new(&bytes[4..]).read_to_string(&mut decoded).unwrap();
        let result: Value = serde_json::from_str(&decoded).unwrap();
        assert_eq!(result, package());
        let actions = result["data"]["actions"].as_array().unwrap();
        assert_eq!(actions.len(), 17);
        assert!(result["data"]["websocketClients"].as_array().unwrap().is_empty());
        let mut ids = HashSet::new();
        for a in actions {
            assert!(ids.insert(a["id"].as_str().unwrap()));
            let sub = &a["subActions"][0];
            assert!(ids.insert(sub["id"].as_str().unwrap()));
            assert_eq!(sub["type"], 99999);
            let code = String::from_utf8(STANDARD.decode(sub["byteCode"].as_str().unwrap()).unwrap()).unwrap();
            assert!(code.contains("class CPHInline"));
            assert!(!code.contains("__PAYLOAD__"));
            assert!(!code.contains("__NEEDS_VOLUME__"));
        }
    }
}
