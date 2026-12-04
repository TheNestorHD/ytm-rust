local prefix, mode, downloads
function on_load()
    prefix = ytm.get_setting("prefix") or "Now playing"
    mode = ytm.get_setting("mode") or "track"
    downloads = ytm.get_setting("log_downloads") == "true"
    local count = (tonumber(ytm.storage_get("starts")) or 0) + 1
    ytm.storage_set("starts", tostring(count))
    ytm.copy_button("WebSocket URL", "ws://127.0.0.1:26540")
    ytm.log(prefix .. " | Starts: " .. count)
end
function on_event(kind, json)
    if (mode == "track" and kind == "track.changed")
        or (mode == "state" and kind == "playback.state_changed")
        or (downloads and kind == "download.finished") then
        ytm.log(kind .. " | " .. json)
    end
end
