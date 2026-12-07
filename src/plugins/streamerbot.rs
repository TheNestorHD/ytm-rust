//! Streamer.bot action package using the existing Stream Deck WebSocket.
//! No extra listener or credentials. The original Stream Deck wire format is retained;
//! interactive Streamer.bot requests opt into correlated replies.
//! Export schema 24 follows a real Streamer.bot 1.0.7 export containing the
//! WebSocket client, its message/closed triggers and the three chat sources.
use base64::{Engine, engine::general_purpose::STANDARD};
use flate2::{Compression, write::GzEncoder};
use serde_json::{Value, json};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const URL: &str = "ws://127.0.0.1:26540";
// Stable IDs retain the existing client and bindings on upgrades of the tested package.
const CLIENT_ID: &str = "bb9af51b-0930-47dc-8191-c8117fb0e568";
const RECEIVE_TRIGGER_ID: &str = "04f983c2-945a-4721-a511-128ce5536f71";
const CLOSED_TRIGGER_ID: &str = "bfba65b7-e8ff-49fb-935a-f984498057c7";
// Exact mask from a 1.0.7 export with only Twitch, YouTube and Kick Message selected.
const CHAT_SOURCES: u32 = 2_098_177;

#[derive(Clone, Copy, serde::Serialize, serde::Deserialize)]
#[serde(default)]
pub struct RequestPrefs {
    pub enabled: bool,
    pub queued: bool,
    pub current: bool,
    pub recent: bool,
    pub minutes: u32,
}

impl Default for RequestPrefs {
    fn default() -> Self { Self { enabled: true, queued: true, current: true, recent: true, minutes: 15 } }
}

impl RequestPrefs {
    pub fn normalized(mut self) -> Self { self.minutes = self.minutes.clamp(1, 60); self }
}
const COMMON: &str = include_str!("../../assets/streamerbot/common.cs");
const RECEIVE: &str = include_str!("../../assets/streamerbot/receive.cs");
const DISCONNECTED: &str = include_str!("../../assets/streamerbot/disconnected.cs");
const NOW_PLAYING: &str = include_str!("../../assets/streamerbot/now-playing.cs");
const CONTROL: &str = include_str!("../../assets/streamerbot/control.cs");
const SONG_REQUEST: &str = include_str!("../../assets/streamerbot/song-request.cs");
const LYRIC_SELECT: &str = include_str!("../../assets/streamerbot/lyrics-select.cs");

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
    let toggle = payload["cmd"] == "toggle";
    let skip = payload["cmd"] == "next";
    let payload = format!("@\"{}\"", payload.to_string().replace('"', "\"\""));
    CONTROL.replace("__PAYLOAD__", &payload)
        .replace("__NEEDS_VOLUME__", if needs_volume { "true" } else { "false" })
        .replace("__CHAT_FEEDBACK__", if needs_volume || toggle || skip { "true" } else { "false" })
        .replace("__TOGGLE_FEEDBACK__", if toggle { "true" } else { "false" })
        .replace("__SKIP_FEEDBACK__", if skip { "true" } else { "false" })
}

// Command triggers use type 401 and permittedGroups uses group names.
// The exact three-source mask is verified against the native schema 24 export.
fn command(n: usize, alias: &str, title: &str) -> Value {
    json!({
        "permittedUsers": [], "permittedGroups": ["Moderators"],
        "id": id(2000+n), "name": format!("[ytm-rs] {title}"), "enabled": true,
        "include": false, "mode": 0, "command": alias, "regexExplicitCapture": false,
        "location": 0, "ignoreBotAccount": true, "ignoreInternal": true, "sources": CHAT_SOURCES,
        "persistCounter": false, "persistUserCounter": false, "caseSensitive": false,
        "globalCooldown": 0, "userCooldown": 0, "group": "ytm-rs", "grantType": 0
    })
}

fn package(references: &[String]) -> Value {
    let mut actions = vec![
        action(0, "Receive snapshot", "Receives messages from the imported ytm-rs WebSocket client. Precompile on startup to register custom triggers.", RECEIVE, true, references),
        action(1, "Disconnected", "Handles the imported ytm-rs WebSocket client closing.", DISCONNECTED, false, references),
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
    actions.push(action(17, "Song Request", "Uses rawInput (or ytmRequestQuery), with results routed to the originating platform.", SONG_REQUEST, false, references));
    // Append only: existing imported action IDs and five moderator commands stay stable.
    for (n, name, cmd) in [(18, "Show Desktop Lyrics", "lyrics_show"), (19, "Hide Desktop Lyrics", "lyrics_hide"), (20, "Toggle Desktop Lyrics", "lyrics_toggle")] {
        actions.push(action(n, name, "Controls the desktop lyric overlay; no chat trigger is assigned.", &control(json!({"cmd":cmd}), false), false, references));
    }
    for (n, name, arg, cmd, max) in [(21, "Set Lyrics Theme", "ytmLyricsTheme", "lyrics_theme", "9"), (22, "Set Lyrics Profile", "ytmLyricsProfile", "lyrics_profile", "3")] {
        let body = LYRIC_SELECT.replace("__ARG__", arg).replace("__CMD__", cmd).replace("__MAX__", max);
        actions.push(action(n, name, &format!("Set {arg} to an integer from 0 to {max}; no chat trigger is assigned."), &body, false, references));
    }
    let defaults = [(2, "!np", "Now playing"), (3, "!pp", "Play / pause"), (4, "!skip", "Next"), (8, "!vol", "Set volume"), (17, "!sr", "Song Request")];
    let mut commands = Vec::new();
    for (n, alias, title) in defaults {
        commands.push(command(n, alias, title));
        actions[n]["triggers"] = json!([{"commandId": id(2000+n), "id": id(3000+n), "type": 401, "enabled": true, "exclusions": []}]);
    }
    actions[0]["triggers"] = json!([{
        "clientId": CLIENT_ID, "id": RECEIVE_TRIGGER_ID, "type": 805, "enabled": true, "exclusions": []
    }]);
    actions[1]["triggers"] = json!([{
        "clientId": CLIENT_ID, "id": CLOSED_TRIGGER_ID, "type": 804, "enabled": true, "exclusions": []
    }]);
    // Keep the client disconnected on import, so the user chooses when to connect.
    // Subsequent involuntary disconnects use Streamer.bot's native reconnection.
    let client = json!({
        "id": CLIENT_ID, "name": "ytm-rs", "endpoint": URL,
        "tlsProtocols": 4032, "autoConnect": false, "reconnectOnDisconnect": true,
        "retryInterval": 30, "enableCompression": false, "messageQueue": false
    });
    // Preserve native 1.0.7 export compatibility metadata. An explicit meta
    // minimum of 1.0.7 was rejected by Streamer.bot 1.0.7 itself.
    json!({
        "meta": {
            "name": "ytm-rs Streamer.bot integration",
            "author": "ytm-rs contributors",
            "version": "1.3.0",
            "description": "23 actions, five moderator chat commands and a preconfigured local WebSocket client with both triggers. Connect ytm-rs after importing.",
            "autoRunAction": null,
            "minimumVersion": null
        },
        "data": {
            "actions": actions,
            "queues": [],
            "commands": commands,
            "websocketServers": [],
            "websocketClients": [client],
            "timers": []
        },
        "version": 24,
        "exportedFrom": "1.0.7",
        "minimumVersion": "1.0.0-alpha.1"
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
        assert_eq!(actions.len(), 23);
        let commands = result["data"]["commands"].as_array().unwrap();
        assert_eq!(commands.len(), 5);
        for (i, (n, alias)) in [(2, "!np"), (3, "!pp"), (4, "!skip"), (8, "!vol"), (17, "!sr")].into_iter().enumerate() {
            assert_eq!(commands[i]["permittedGroups"], json!(["Moderators"]));
            assert_eq!(commands[i]["command"], alias);
            assert_eq!(commands[i]["sources"], 2_098_177);
            assert_eq!(commands[i]["grantType"], 0);
            assert_eq!(commands[i]["include"], false);
            assert_eq!(commands[i]["enabled"], true);
            assert_eq!(actions[n]["triggers"][0]["commandId"], commands[i]["id"]);
            assert_eq!(actions[n]["triggers"][0]["type"], 401);
        }
        for (n, action) in actions.iter().enumerate() {
            assert_eq!(action["triggers"].as_array().unwrap().len(), usize::from([0, 1, 2, 3, 4, 8, 17].contains(&n)));
        }
        assert_eq!(result["version"], 24);
        assert_eq!(result["exportedFrom"], "1.0.7");
        assert_eq!(result["minimumVersion"], "1.0.0-alpha.1");
        assert!(result["meta"]["minimumVersion"].is_null());
        let clients = result["data"]["websocketClients"].as_array().unwrap();
        assert_eq!(clients.len(), 1);
        let client = &clients[0];
        // Fields and trigger types are taken from the native 1.0.7 export.
        assert_eq!(*client, json!({
            "id": CLIENT_ID, "name": "ytm-rs", "endpoint": URL,
            "tlsProtocols": 4032, "autoConnect": false, "reconnectOnDisconnect": true,
            "retryInterval": 30, "enableCompression": false, "messageQueue": false
        }));
        assert_eq!(actions[0]["triggers"][0], json!({
            "clientId": CLIENT_ID, "id": RECEIVE_TRIGGER_ID, "type": 805, "enabled": true, "exclusions": []
        }));
        assert_eq!(actions[1]["triggers"][0], json!({
            "clientId": CLIENT_ID, "id": CLOSED_TRIGGER_ID, "type": 804, "enabled": true, "exclusions": []
        }));
        let mut ids = HashSet::new();
        assert!(ids.insert(client["id"].as_str().unwrap()));
        for command in commands {
            assert!(ids.insert(command["id"].as_str().unwrap()));
        }
        for a in actions {
            assert!(ids.insert(a["id"].as_str().unwrap()));
            for trigger in a["triggers"].as_array().unwrap() {
                assert!(ids.insert(trigger["id"].as_str().unwrap()));
            }
            let sub = &a["subActions"][0];
            assert!(ids.insert(sub["id"].as_str().unwrap()));
            assert_eq!(sub["type"], 99999);
            assert_eq!(sub["references"], json!(references));
            assert_eq!(sub["precompile"], true);
            let code = String::from_utf8(STANDARD.decode(sub["byteCode"].as_str().unwrap()).unwrap()).unwrap();
            assert!(code.contains("class CPHInline"));
            assert!(code.contains("private bool ClaimOnce("));
            assert!(code.contains("String.Intern("));
            // Each default command must claim the chat message before acting.
            // The receiver must claim its request ID before Reply/TriggerCodeEvent.
            let action_name = a["name"].as_str().unwrap();
            if action_name == "[ytm-rs] Receive snapshot" {
                assert!(code.contains("if (!ClaimResult(requestId)) return true;"));
                assert!(code.find("if (!ClaimResult(requestId))").unwrap()
                    < code.find("Reply(platform, broadcast, message);").unwrap());
            }
            if matches!(action_name, "[ytm-rs] Now playing" | "[ytm-rs] Play / pause" | "[ytm-rs] Next" | "[ytm-rs] Set volume" | "[ytm-rs] Song Request") {
                assert!(code.contains("if (!ClaimChatCommand("));
            }
            assert!(!code.contains("__PAYLOAD__"));
            assert!(!code.contains("__NEEDS_VOLUME__"));
            assert!(!code.contains("__CHAT_FEEDBACK__"));
            assert!(!code.contains("__TOGGLE_FEEDBACK__"));
            assert!(!code.contains("__SKIP_FEEDBACK__"));
        }
    }
}
