-- The explicitly authorized native host owns the private HTTP listener and QR.
-- No network sockets, credentials or arbitrary player commands are exposed to Lua.
function on_load()
    ytm.log("Remote Control ready. Pair from the plugin settings page.")
end
function on_unload()
    ytm.log("Remote session closed")
end
