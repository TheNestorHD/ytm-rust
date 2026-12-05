    public bool Execute()
    {
        if (__CHAT_FEEDBACK__)
        {
            if (!CommandAllowed()) return false;
            string operation = __NEEDS_VOLUME__ ? "volume" : __TOGGLE_FEEDBACK__ ? "toggle" : "skip";
            if (!ClaimChatCommand(operation)) return true;
        }
        CPH.SetArgument("ytmCommandSent", false);
        int index;
        if (!Live(out index))
        {
            CPH.LogWarn("ytm-rs: no connected player client");
            if (__CHAT_FEEDBACK__) Reply(Platform(), Broadcast(), "El reproductor de música no está disponible en este momento.");
            return false;
        }
        // A literal, allowlisted command selected by the package builder.
        string payload = __PAYLOAD__;
        if (__NEEDS_VOLUME__)
        {
            int percent;
            string input;
            // Explicit action arguments take precedence over the chat command.
            bool valid = CPH.TryGetArg("ytmVolumePercent", out percent);
            if (!valid)
            {
                if (!CPH.TryGetArg("ytmVolumePercent", out input))
                {
                    if (!CPH.TryGetArg("rawInput", out input) || String.IsNullOrWhiteSpace(input))
                        CPH.TryGetArg("input0", out input);
                }
                valid = Int32.TryParse(input == null ? "" : input.Trim(), out percent);
            }
            if (!valid || percent < 0 || percent > 100)
            {
                CPH.SetArgument("ytmVolumeError", "Expected an integer from 0 to 100");
                if (Platform() != "") Reply(Platform(), Broadcast(), "Indicá un volumen entre 0 y 100%.");
                CPH.LogWarn("ytm-rs: use !vol 50 (your configured command) or set ytmVolumePercent to an integer from 0 to 100");
                return false;
            }
            CPH.SetArgument("ytmVolumePercent", percent);
            CPH.SetArgument("ytmVolumeError", "");
            if (Platform() != "") return Request("volume", "", percent);
            payload = new JObject { ["cmd"] = "set_volume", ["value"] = percent / 100.0 }.ToString(Newtonsoft.Json.Formatting.None);
        }
        if (__TOGGLE_FEEDBACK__ && Platform() != "") return Request("toggle", "", 0);
        if (__SKIP_FEEDBACK__ && Platform() != "") return Request("skip", "", 0);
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
