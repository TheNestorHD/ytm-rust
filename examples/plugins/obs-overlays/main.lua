-- The host owns the listener and publishes read-only player state. No Lua sockets.
function on_load()
    ytm.copy_button("01 Now playing (760 x 160)", ytm.overlay_url("now-playing"))
    ytm.copy_button("02 Cover (512 x 512)", ytm.overlay_url("cover"))
    ytm.copy_button("03 Progress (600 x 64)", ytm.overlay_url("progress"))
    ytm.copy_button("04 Lyrics (1200 x 180)", ytm.overlay_url("lyrics"))
    ytm.log("OBS browser sources ready. Copy a private URL from this page.")
end

function on_unload()
    ytm.log("OBS browser sources stopped")
end
