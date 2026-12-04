-- Native host capability: reuse the local Stream Deck WebSocket.
-- No additional server or arbitrary Lua socket.
function on_load()
    ytm.log("Streamer.bot integration enabled. Copy the action package in settings.")
end

function on_unload()
    ytm.log("Streamer.bot integration disabled.")
end
