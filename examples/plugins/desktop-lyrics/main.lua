-- The host owns the native window and its lifecycle.
function on_load()
    ytm.log("Desktop Lyrics enabled")
end

function on_unload()
    ytm.log("Desktop Lyrics disabled")
end
