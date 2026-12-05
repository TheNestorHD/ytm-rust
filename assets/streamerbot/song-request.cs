    public bool Execute()
    {
        if (!CommandAllowed()) return false;
        if (!ClaimChatCommand("song")) return true;
        string query = Arg("rawInput");
        if (query == "") query = Arg("ytmRequestQuery");
        if (query.Length == 0 || query.Length > 300)
        {
            Reply(Platform(), Broadcast(), "Utilizá !sr seguido del nombre de una canción o su enlace (máximo 300 caracteres).");
            return false;
        }
        return Request("song", query, 0);
    }
