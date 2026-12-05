    public void Init()
    {
        var category = new string[] {"ytm-rs"};
        CPH.RegisterCustomTrigger("Connected / initial state", "ytm.connected", category);
        CPH.RegisterCustomTrigger("Track changed", "ytm.track_changed", category);
        CPH.RegisterCustomTrigger("Playback changed", "ytm.playback_changed", category);
        CPH.RegisterCustomTrigger("Disconnected", "ytm.disconnected", category);
        CPH.RegisterCustomTrigger("Request result", "ytm.request_result", category);
    }

    public bool Execute()
    {
        string url, message, client;
        int index;
        if (!CPH.TryGetArg("wsUrl", out url) || !IsPlayerEndpoint(url)
            || !CPH.TryGetArg("wsId", out client) || String.IsNullOrEmpty(client)
            || !CPH.TryGetArg("wsIdx", out index) || index < 0
            || !CPH.TryGetArg("message", out message)) return false;

        if (String.IsNullOrWhiteSpace(message) || message.Length > 65536) return false;
        JObject snapshot;
        try { snapshot = JObject.Parse(message); }
        catch { return false; }
        // A result belongs to the originating WebSocket client, not to the snapshot stream.
        if (Str(snapshot, "type") == "ytm_result")
        {
            if (client != CPH.GetGlobalVar<string>(ClientKey, false)) return false;
            try { return ResultReply(snapshot); }
            catch (Exception ex) { CPH.LogWarn("ytm-rs: result handling failed: " + ex.Message); return false; }
        }
        if (!ValidSnapshot(snapshot)) return false;
        string oldClient = CPH.GetGlobalVar<string>(ClientKey, false);
        bool connected = CPH.GetGlobalVar<bool>(ConnectedKey, false) && oldClient == client;
        JObject previous = connected ? Decode(CPH.GetGlobalVar<string>(SnapshotKey, false)) : null;
        CPH.SetGlobalVar(SnapshotKey, message, false);
        CPH.SetGlobalVar(ClientKey, client, false);
        CPH.SetGlobalVar(IndexKey, index, false);
        CPH.SetGlobalVar(ConnectedKey, true, false);
        var data = Variables(snapshot, true);
        Arguments(data);
        if (previous == null)
        {
            // First snapshot is a baseline, not a fabricated new-track event.
            CPH.TriggerCodeEvent("ytm.connected", data);
            return true;
        }
        if (!SameTrack(previous, snapshot) && (bool)data["ytmHasTrack"])
            CPH.TriggerCodeEvent("ytm.track_changed", data);
        if (Flag(previous, "playing") != Flag(snapshot, "playing"))
            CPH.TriggerCodeEvent("ytm.playback_changed", data);
        return true;
    }

    private bool ResultReply(JObject result)
    {
        string op = Str(result, "operation");
        string status = Str(result, "status");
        string platform = Str(result, "platform");
        string broadcast = Str(result, "broadcast");
        string requestId = Str(result, "request_id");
        if (requestId == "" || (op != "song" && op != "toggle" && op != "volume")) return false;
        string user = Clean(Str(result, "user").TrimStart('@'), 45);
        string mention = user == "" ? "El usuario" : "@" + user;
        var data = result["data"] as JObject;
        string title = Clean(Str(data, "title"), 80);
        string artist = Clean(Str(data, "artist"), 50);
        string song = title + (artist == "" ? "" : " de " + artist);
        string minutes = Str(data, "minutes");
        string message;
        switch (status)
        {
            case "queued": message = mention + " agregó la canción " + song + "."; break;
            case "recent": message = mention + ", la canción " + song + " ya se escuchó en los últimos " + minutes + " minutos. No hagas spam de canciones."; break;
            case "duplicate": message = mention + ", esa canción ya está en la cola."; break;
            case "current": message = mention + ", esa canción se está reproduciendo en este momento."; break;
            case "not_found": message = mention + ", no encontramos la canción que solicitaste."; break;
            case "blocked": message = mention + ", la canción está bloqueada por los filtros del reproductor."; break;
            case "disabled": message = op == "song" ? "Las solicitudes de canciones están desactivadas." : "El reproductor de música no está disponible."; break;
            case "busy": message = "El reproductor está ocupado. Intentá nuevamente en unos segundos."; break;
            case "no_track": message = "No hay ninguna canción en reproducción."; break;
            case "paused": message = "La música se pausó."; break;
            case "resumed": message = "La música se reanudó."; break;
            case "volume_set": message = "El volumen se configuró al " + Str(data, "percent") + "%."; break;
            case "superseded": message = "La solicitud de volumen fue reemplazada por otra."; break;
            default: message = op == "song" ? "La canción solicitada por " + mention + " no pudo agregarse."
                : "No se pudo confirmar el cambio en el reproductor."; break;
        }
        var args = new Dictionary<string, object> {
            {"ytmRequestId", requestId}, {"ytmRequestOperation", op}, {"ytmRequestStatus", status},
            {"ytmRequestPlatform", platform}, {"ytmRequestUser", user},
            {"ytmRequestTitle", Str(data, "title")}, {"ytmRequestArtist", Str(data, "artist")},
            {"ytmRequestVideoId", Str(data, "id")}, {"ytmRequestUrl", Str(data, "url")},
            {"ytmRequestDuration", Seconds(data, "duration")}, {"ytmReply", Clean(message, 195)}
        };
        Arguments(args);
        Reply(platform, broadcast, message);
        CPH.TriggerCodeEvent("ytm.request_result", args);
        return true;
    }
