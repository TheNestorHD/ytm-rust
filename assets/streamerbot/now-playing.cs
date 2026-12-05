    public bool Execute()
    {
        if (!CommandAllowed()) return false;
        int index;
        bool connected = Live(out index);
        JObject snapshot = connected ? Decode(CPH.GetGlobalVar<string>(SnapshotKey, false)) : null;
        Arguments(Variables(snapshot, connected && snapshot != null));
        if (Platform() != "")
        {
            string message = snapshot == null ? "El reproductor de música no está disponible en este momento."
                : String.IsNullOrWhiteSpace(Str(snapshot, "title")) ? "No hay ninguna canción en reproducción."
                : (Flag(snapshot, "playing") ? "Estamos escuchando " : "La música está pausada: ")
                    + Clean(Str(snapshot, "title"), 90) + " de " + Clean(Str(snapshot, "artist"), 65) + ".";
            Reply(Platform(), Broadcast(), message);
        }
        return true;
    }
