    public void Init()
    {
        var category = new string[] {"ytm-rs"};
        CPH.RegisterCustomTrigger("Connected / initial state", "ytm.connected", category);
        CPH.RegisterCustomTrigger("Track changed", "ytm.track_changed", category);
        CPH.RegisterCustomTrigger("Playback changed", "ytm.playback_changed", category);
        CPH.RegisterCustomTrigger("Disconnected", "ytm.disconnected", category);
    }

    public bool Execute()
    {
        string url, message, client;
        int index;
        if (!CPH.TryGetArg("wsUrl", out url) || !IsPlayerEndpoint(url)
            || !CPH.TryGetArg("wsId", out client) || String.IsNullOrEmpty(client)
            || !CPH.TryGetArg("wsIdx", out index) || index < 0
            || !CPH.TryGetArg("message", out message)) return false;

        JObject snapshot = Decode(message);
        if (snapshot == null) return false;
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
