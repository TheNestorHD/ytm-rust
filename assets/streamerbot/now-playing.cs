    public bool Execute()
    {
        int index;
        bool connected = Live(out index);
        JObject snapshot = connected ? Decode(CPH.GetGlobalVar<string>(SnapshotKey, false)) : null;
        Arguments(Variables(snapshot, connected && snapshot != null));
        // No chat output is sent automatically. Append a chat or other sub-action.
        return true;
    }
