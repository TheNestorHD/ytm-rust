    public bool Execute()
    {
        string url = Arg("wsUrl"), client = Arg("wsId");
        if (!IsPlayerEndpoint(url) || String.IsNullOrEmpty(client)
            || client != CPH.GetGlobalVar<string>(ClientKey, false))
            return false;
        if (!CPH.GetGlobalVar<bool>(ConnectedKey, false)) return true;
        CPH.SetGlobalVar(ConnectedKey, false, false);
        CPH.SetGlobalVar(SnapshotKey, "", false);
        CPH.SetGlobalVar(ClientKey, "", false);
        CPH.SetGlobalVar(IndexKey, -1, false);
        var data = Variables(null, false);
        Arguments(data);
        CPH.TriggerCodeEvent("ytm.disconnected", data);
        return true;
    }
