    public bool Execute()
    {
        CPH.SetArgument("ytmCommandSent", false);
        int value;
        if (!CPH.TryGetArg("__ARG__", out value))
        {
            string raw;
            if (!CPH.TryGetArg("__ARG__", out raw) || !Int32.TryParse(raw, out value))
            {
                CPH.LogWarn("ytm-rs: set __ARG__ to an integer from 0 to __MAX__");
                return false;
            }
        }
        if (value < 0 || value > __MAX__)
        {
            CPH.LogWarn("ytm-rs: lyric selection out of range");
            return false;
        }
        int index;
        if (!Live(out index)) return false;
        try
        {
            string payload = new JObject { ["cmd"] = "__CMD__", ["value"] = value }.ToString(Newtonsoft.Json.Formatting.None);
            CPH.WebsocketSend(payload, index);
            CPH.SetArgument("ytmCommandSent", true);
            return true;
        }
        catch (Exception e)
        {
            CPH.LogWarn("ytm-rs: command send failed: " + e.Message);
            return false;
        }
    }
