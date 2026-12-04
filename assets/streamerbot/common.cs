    // Shared by the independently compiled Streamer.bot actions.
    private const string SnapshotKey = "ytmSnapshot";
    private const string ConnectedKey = "ytmConnected";
    private const string IndexKey = "ytmClientIndex";
    private const string ClientKey = "ytmClientId";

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
