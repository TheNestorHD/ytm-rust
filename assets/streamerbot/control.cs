    public bool Execute()
    {
        CPH.SetArgument("ytmCommandSent", false);
        int index;
        if (!Live(out index))
        {
            CPH.LogWarn("ytm-rs: no connected player client");
            return false;
        }
        // A literal, allowlisted command selected by the package builder.
        string payload = __PAYLOAD__;
        if (__NEEDS_VOLUME__)
        {
            int percent;
            if (!CPH.TryGetArg("ytmVolumePercent", out percent) || percent < 0 || percent > 100)
            {
                CPH.LogWarn("ytm-rs: set ytmVolumePercent to an integer from 0 to 100");
                return false;
            }
            payload = new JObject { ["cmd"] = "set_volume", ["value"] = percent / 100.0 }.ToString(Newtonsoft.Json.Formatting.None);
        }
        try
        {
            CPH.WebsocketSend(payload, index);
            // The original socket does not acknowledge command execution.
            CPH.SetArgument("ytmCommandSent", true);
            return true;
        }
        catch (Exception e)
        {
            CPH.LogWarn("ytm-rs: command send failed: " + e.Message);
            return false;
        }
    }
