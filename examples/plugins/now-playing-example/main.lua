-- Example of the local Lua API v1. No permissions beyond playback metadata.
local current = "No track"

function on_load()
    ytm.log("Now playing example ready")
end

function on_track_changed(track)
    current = track and (track.artist .. " - " .. track.title) or "No track"
    ytm.log(current)
end

function on_playback_state_changed(state, snapshot)
    ytm.log(state .. " | " .. current)
end

function on_download_finished(track)
    ytm.log("Downloaded: " .. track.title)
end

function on_action(snapshot)
    ytm.log("Manual action: " .. current)
end

function on_unload()
    ytm.log("Stopped")
end
