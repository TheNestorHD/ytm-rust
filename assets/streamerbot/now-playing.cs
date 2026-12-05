    public bool Execute()
    {
        if (!CommandAllowed()) return false;
        if (!ClaimChatCommand("now")) return true;
        // Chat always asks the player for current state, rather than replying with an
        // older snapshot. Non-chat automation keeps synchronous snapshot arguments.
        if (Platform() != "") return Request("now", "", 0);
        int index;
        bool connected = Live(out index);
        JObject snapshot = connected ? Decode(CPH.GetGlobalVar<string>(SnapshotKey, false)) : null;
        Arguments(Variables(snapshot, connected && snapshot != null));
        return true;
    }
