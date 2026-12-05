    // Shared by the independently compiled Streamer.bot actions.
    private const string SnapshotKey = "ytmSnapshot";
    private const string ConnectedKey = "ytmConnected";
    private const string IndexKey = "ytmClientIndex";
    private const string ClientKey = "ytmClientId";
    private const string SeenCommandsKey = "ytmSeenChatCommandsV1";
    private const string SeenResultsKey = "ytmSeenResultsV1";
    // CPHInline is compiled independently for each action. An interned monitor
    // shares the critical section across those assemblies in the same process.
    private static readonly object SeenGate = String.Intern("ytm-rs:seen-events:87e4a5d2:v1");
    private const int SeenLimit = 2048;
    private static readonly long SeenLifetime = TimeSpan.FromMinutes(10).Ticks;

    private bool ClaimOnce(string cacheKey, string eventKey)
    {
        if (String.IsNullOrEmpty(eventKey)) return true;
        lock (SeenGate)
        {
            long now = DateTime.UtcNow.Ticks;
            JObject seen;
            try
            {
                string saved = CPH.GetGlobalVar<string>(cacheKey, false);
                seen = String.IsNullOrEmpty(saved) ? new JObject() : JObject.Parse(saved);
            }
            catch { seen = new JObject(); }
            var expired = new List<string>();
            foreach (var item in seen.Properties())
            {
                long expires;
                if (!Int64.TryParse(item.Value.ToString(), out expires) || expires <= now)
                    expired.Add(item.Name);
            }
            foreach (string key in expired) seen.Remove(key);
            if (seen.Property(eventKey) != null) return false;
            // Bound memory even if a busy stream runs thousands of commands.
            while (seen.Count >= SeenLimit)
            {
                var first = seen.First as JProperty;
                if (first == null) break;
                first.Remove();
            }
            seen[eventKey] = now + SeenLifetime;
            CPH.SetGlobalVar(cacheKey, seen.ToString(Newtonsoft.Json.Formatting.None), false);
            return true;
        }
    }

    // Deduplicate chat commands by the platform's actual message ID, not by
    // command text, timestamp, or user. Separate legitimate messages can be identical.
    private bool ClaimChatCommand(string operation)
    {
        string platform = Arg("commandSource").ToLowerInvariant();
        if (!String.Equals(Arg("commandType"), "message", StringComparison.OrdinalIgnoreCase)
            || (platform != "twitch" && platform != "youtube" && platform != "kick"))
            return true;
        string messageId = Arg("msgId");
        if (messageId == "") messageId = Arg("messageId");
        if (messageId == "" || messageId.Length > 512) return true;
        // Include the operation, but not commandId/actionId: two imported
        // copies of the same command may have different Streamer.bot IDs.
        if (ClaimOnce(SeenCommandsKey, platform + ":" + operation + ":" + messageId)) return true;
        CPH.LogDebug("ytm-rs: duplicate chat command ignored (" + platform + ", " + operation + ")");
        return false;
    }

    private bool ClaimResult(string requestId)
    {
        if (requestId == "" || requestId.Length > 64) return false;
        if (ClaimOnce(SeenResultsKey, requestId)) return true;
        CPH.LogDebug("ytm-rs: duplicate result ignored " + requestId);
        return false;
    }

    private bool IsPlayerEndpoint(string value)
    {
        Uri uri;
        return Uri.TryCreate(value, UriKind.Absolute, out uri)
            && uri.Scheme == "ws" && uri.Host == "127.0.0.1"
            && uri.Port == 26540 && uri.AbsolutePath == "/"
            && String.IsNullOrEmpty(uri.Query) && String.IsNullOrEmpty(uri.UserInfo);
    }

    private bool ValidSnapshot(JObject o)
    {
        if (o == null) return false;
        return o["title"] != null && o["title"].Type == JTokenType.String
            && o["artist"] != null && o["artist"].Type == JTokenType.String
            && o["playing"] != null && o["playing"].Type == JTokenType.Boolean
            && o["liked"] != null && o["liked"].Type == JTokenType.Boolean
            && o["shuffle"] != null && o["shuffle"].Type == JTokenType.Boolean
            && o["position"] != null && o["position"].Type == JTokenType.Integer
            && o["duration"] != null && o["duration"].Type == JTokenType.Integer
            && o["volume"] != null && (o["volume"].Type == JTokenType.Float || o["volume"].Type == JTokenType.Integer)
            && o["repeat"] != null && o["repeat"].Type == JTokenType.String;
    }

    private JObject Decode(string json)
    {
        if (String.IsNullOrWhiteSpace(json) || json.Length > 65536) return null;
        try
        {
            var o = JObject.Parse(json);
            return ValidSnapshot(o) ? o : null;
        }
        catch { return null; }
    }

    private string Str(JObject o, string key)
    {
        var token = o == null ? null : o[key];
        return token == null || token.Type == JTokenType.Null ? "" : token.ToString();
    }

    private bool Flag(JObject o, string key)
    {
        return o != null && o[key] != null && o[key].Type == JTokenType.Boolean && o.Value<bool>(key);
    }

    private long Seconds(JObject o, string key)
    {
        long n;
        return Int64.TryParse(Str(o, key), out n) ? Math.Max(0, n) : 0;
    }

    private double Volume(JObject o)
    {
        if (o == null || o["volume"] == null) return 0;
        double n = o.Value<double>("volume");
        return Double.IsNaN(n) || Double.IsInfinity(n) ? 0 : Math.Max(0, Math.Min(1, n));
    }

    private bool Live(out int index)
    {
        index = -1;
        if (!CPH.GetGlobalVar<bool>(ConnectedKey, false)) return false;
        if (String.IsNullOrEmpty(CPH.GetGlobalVar<string>(ClientKey, false))) return false;
        index = CPH.GetGlobalVar<int>(IndexKey, false);
        return index >= 0 && CPH.WebsocketIsConnected(index);
    }

    private Dictionary<string, object> Variables(JObject o, bool connected)
    {
        string title = Str(o, "title");
        string artist = Str(o, "artist");
        bool hasTrack = connected && !String.IsNullOrWhiteSpace(title);
        bool playing = hasTrack && Flag(o, "playing");
        return new Dictionary<string, object>
        {
            {"ytmConnected", connected},
            {"ytmHasTrack", hasTrack},
            {"ytmTitle", title},
            {"ytmArtist", artist},
            {"ytmAlbum", Str(o, "album")},
            {"ytmCoverUrl", Str(o, "cover_url")},
            {"ytmNowPlaying", hasTrack ? (String.IsNullOrEmpty(artist) ? title : artist + " - " + title) : ""},
            {"ytmPlaying", playing},
            {"ytmState", !connected ? "disconnected" : !hasTrack ? "idle" : playing ? "playing" : "not_playing"},
            {"ytmPosition", Seconds(o, "position")},
            {"ytmDuration", Seconds(o, "duration")},
            {"ytmVolume", (int)Math.Round(Volume(o) * 100)},
            {"ytmLiked", Flag(o, "liked")},
            {"ytmShuffle", Flag(o, "shuffle")},
            {"ytmRepeat", Str(o, "repeat")}
        };
    }

    private void Arguments(Dictionary<string, object> data)
    {
        foreach (var item in data) CPH.SetArgument(item.Key, item.Value);
    }

    private bool SameTrack(JObject a, JObject b)
    {
        return Str(a, "title") == Str(b, "title")
            && Str(a, "artist") == Str(b, "artist")
            && Str(a, "album") == Str(b, "album");
    }

    private string Arg(string key)
    {
        string value;
        if (CPH.TryGetArg(key, out value) && value != null) return value.Trim();
        // Native trigger fields can be Guid, enums or numeric IDs instead of strings.
        object raw;
        return CPH.TryGetArg(key, out raw) && raw != null ? Convert.ToString(raw, System.Globalization.CultureInfo.InvariantCulture).Trim() : "";
    }

    // Command triggers are restricted by the native Moderators group AND the
    // actual platform role. Redemption/donation triggers are configured by the streamer.
    private bool CommandAllowed()
    {
        if (String.IsNullOrEmpty(Arg("commandId")) && String.IsNullOrEmpty(Arg("commandSource")) && String.IsNullOrEmpty(Arg("command"))) return true;
        string platform = Arg("commandSource").ToLowerInvariant();
        if (platform != "twitch" && platform != "kick" && platform != "youtube") return false;
        if (!String.Equals(Arg("commandType"), "message", StringComparison.OrdinalIgnoreCase)) return false;
        bool mod;
        string userId = Arg("userId");
        return (CPH.TryGetArg("isModerator", out mod) && mod)
            || (!String.IsNullOrEmpty(userId) && userId == Arg("broadcastUserId"));
    }

    private string Platform()
    {
        string value = Arg("commandSource");
        if (value == "") value = Arg("ytmRequestPlatform");
        if (value == "") value = Arg("userType");
        value = value.ToLowerInvariant();
        return value == "kick" || value == "twitch" || value == "youtube" ? value : "";
    }

    private string Broadcast()
    {
        string value = Arg("broadcast.id");
        return value == "" ? Arg("broadcastId") : value;
    }

    private string Clean(string text, int max)
    {
        if (String.IsNullOrEmpty(text)) return "";
        text = text.Replace('\r', ' ').Replace('\n', ' ').Trim();
        if (text.Length <= max) return text;
        int end = max - 1;
        if (end > 0 && Char.IsHighSurrogate(text[end - 1])) end--;
        return text.Substring(0, end) + "…";
    }

    private void Reply(string platform, string broadcast, string message)
    {
        message = Clean(message, 195);
        CPH.SetArgument("ytmReply", message);
        try
        {
            switch (platform)
            {
                case "kick": CPH.SendKickMessage(message, true, true); break;
                case "twitch": CPH.SendMessage(message, true, true); break;
                case "youtube":
                    if (String.IsNullOrEmpty(broadcast)) CPH.SendYouTubeMessageToLatestMonitored(message, true, true);
                    else CPH.SendYouTubeMessage(message, true, true, broadcast);
                    break;
                default: CPH.LogInfo("ytm-rs: " + message); break;
            }
        }
        catch (Exception ex) { CPH.LogWarn("ytm-rs: chat reply failed: " + ex.Message); }
    }

    private bool Request(string operation, string query, int percent)
    {
        CPH.SetArgument("ytmCommandSent", false);
        string platform = Platform();
        string broadcast = Broadcast();
        int index;
        if (!Live(out index))
        {
            Reply(platform, broadcast, "El reproductor de música no está disponible en este momento.");
            return false;
        }
        string user = Arg("userName");
        if (user == "") user = Arg("user");
        var id = Guid.NewGuid().ToString("N");
        var payload = new JObject {
            ["cmd"] = "ytm_request", ["request_id"] = id, ["operation"] = operation,
            ["query"] = query, ["percent"] = percent, ["platform"] = platform,
            ["user"] = Clean(user.TrimStart('@'), 100), ["broadcast"] = broadcast
        };
        try
        {
            CPH.WebsocketSend(payload.ToString(Newtonsoft.Json.Formatting.None), index);
            CPH.SetArgument("ytmRequestId", id);
            CPH.SetArgument("ytmCommandSent", true);
            CPH.LogDebug("ytm-rs: request " + operation + " " + id + " (" + platform + ")");
            return true;
        }
        catch (Exception ex)
        {
            CPH.LogWarn("ytm-rs: " + ex.Message);
            Reply(platform, broadcast, "No se pudo comunicar con el reproductor de música.");
            return false;
        }
    }
