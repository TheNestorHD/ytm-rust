//! Account-scoped, bounded browser library. Continuations stay server-side.
//! No mutation of saved playlists; playback commands use the native UI actions.
use super::{TrackInfo, valid_id};
use crate::model::{Card, Target, Track};
use serde::Serialize;

const CATALOG_PAGE: usize = 40;
const MAX_CATALOG: usize = 2000;
const MAX_TRACK_PAGE: usize = 200;
const MAX_HISTORY: usize = 200;

#[derive(Clone, Serialize)]
struct PlaylistCard {
    id: String,
    title: String,
    subtitle: String,
    cover_url: Option<String>,
}

struct Opened {
    id: String,
    title: String,
    ticket: u64,
    busy: bool,
    error: Option<String>,
    tracks: Vec<Track>,
    cursor: Option<String>,
    previous: Vec<Option<String>>,
    next: Option<String>,
}

#[derive(Default)]
pub(super) struct Library {
    pub available: bool,
    sequence: u64,
    catalog_ticket: u64,
    busy: bool,
    loaded: bool,
    error: Option<String>,
    cards: Vec<PlaylistCard>,
    truncated: bool,
    catalog_page: usize,
    opened: Option<Opened>,
}

impl Library {
    fn ticket(&mut self) -> u64 {
        self.sequence = self.sequence.wrapping_add(1).max(1);
        self.sequence
    }

    pub fn reset(&mut self, available: bool) {
        let sequence = self.ticket();
        *self = Self { available, sequence, ..Default::default() };
    }

    pub fn begin_catalog(&mut self) -> Option<u64> {
        if !self.available || self.busy { return None; }
        self.catalog_ticket = self.ticket();
        self.busy = true;
        self.error = None;
        Some(self.catalog_ticket)
    }

    pub fn finish_catalog(&mut self, ticket: u64, result: Result<Vec<Card>, String>) {
        if !self.available || !self.busy || self.catalog_ticket != ticket { return; }
        self.busy = false;
        match result {
            Ok(cards) => {
                let mut seen = std::collections::HashSet::new();
                let mut out = Vec::new();
                for card in cards {
                    let Target::Playlist(id) = card.target else { continue; };
                    if id == "LM" || id == "SE" || id.starts_with("MPSP") || !valid_id(&id) || !seen.insert(id.clone()) { continue; }
                    out.push(PlaylistCard {
                        id,
                        title: card.title.chars().take(160).collect(),
                        subtitle: card.subtitle.chars().take(120).collect(),
                        cover_url: card.thumbs.into_iter().map(|t| t.url).find(|u| u.starts_with("https://") && u.len() <= 1024),
                    });
                    if out.len() > MAX_CATALOG { break; }
                }
                self.truncated = out.len() > MAX_CATALOG;
                out.truncate(MAX_CATALOG);
                self.cards = out;
                self.loaded = true;
                self.catalog_page = self.catalog_page.min(self.cards.len().saturating_sub(1) / CATALOG_PAGE);
                self.error = None;
            }
            Err(error) => self.error = Some(error),
        }
    }

    pub fn catalog_page(&mut self, page: usize) -> bool {
        if !self.available || page > self.cards.len().saturating_sub(1) / CATALOG_PAGE { return false; }
        self.catalog_page = page;
        true
    }

    pub fn back(&mut self) { self.opened = None; }

    pub fn open(&mut self, id: &str) -> Option<(u64, String, Option<String>)> {
        if !self.available { return None; }
        let title = if id == "LM" { String::new() } else {
            self.cards.iter().find(|p| p.id == id)?.title.clone()
        };
        let ticket = self.ticket();
        self.opened = Some(Opened { id: id.to_owned(), title, ticket, busy: true, error: None, tracks: vec![], cursor: None, previous: vec![], next: None });
        Some((ticket, id.to_owned(), None))
    }

    pub fn page(&mut self, ticket: u64, forward: bool) -> Option<(u64, String, Option<String>)> {
        let opened = self.opened.as_mut()?;
        if !self.available || opened.busy || opened.ticket != ticket { return None; }
        let cursor = if forward {
            if opened.previous.len() >= MAX_HISTORY { return None; }
            let token = opened.next.clone()?;
            if opened.cursor.as_deref() == Some(token.as_str()) { return None; }
            opened.previous.push(opened.cursor.clone());
            Some(token)
        } else { opened.previous.pop()? };
        opened.cursor = cursor.clone();
        opened.busy = true;
        opened.error = None;
        opened.tracks.clear();
        opened.next = None;
        let id = opened.id.clone();
        let ticket = self.ticket();
        self.opened.as_mut()?.ticket = ticket;
        Some((ticket, id, cursor))
    }

    pub fn finish_page(&mut self, ticket: u64, result: Result<(Option<String>, Vec<Track>, Option<String>), String>) {
        let Some(opened) = &mut self.opened else { return; };
        if !self.available || !opened.busy || opened.ticket != ticket { return; }
        opened.busy = false;
        match result {
            Ok((title, tracks, next)) => {
                if let Some(title) = title.filter(|t| !t.trim().is_empty()) { opened.title = title.chars().take(160).collect(); }
                // The upstream API normally returns about 100 rows per page. Refuse an
                // unexpected oversized page rather than silently losing rows on pagination.
                if tracks.len() > MAX_TRACK_PAGE {
                    opened.error = Some("page_too_large".into());
                    return;
                }
                opened.tracks = tracks.into_iter().filter(|t| valid_id(&t.id)).collect();
                opened.next = next.filter(|t| !t.is_empty() && t.len() <= 32768 && opened.cursor.as_ref() != Some(t));
            }
            Err(error) => opened.error = Some(error),
        }
    }

    pub fn track(&self, ticket: u64, index: usize, id: &str) -> Option<(Track, String)> {
        let p = self.opened.as_ref()?;
        if !self.available || p.busy || p.ticket != ticket { return None; }
        let track = p.tracks.get(index).filter(|t| t.id == id)?;
        Some((track.clone(), p.id.clone()))
    }

    pub fn playlist_id(&self, ticket: u64) -> Option<String> {
        let p = self.opened.as_ref()?;
        (self.available && !p.busy && p.ticket == ticket && p.error.is_none()).then(|| p.id.clone())
    }

    pub fn view(&self) -> serde_json::Value {
        let from = self.catalog_page.saturating_mul(CATALOG_PAGE);
        let cards: Vec<_> = self.cards.iter().skip(from).take(CATALOG_PAGE).collect();
        let opened = self.opened.as_ref().map(|p| {
            let tracks: Vec<_> = p.tracks.iter().map(|t| {
                // Bound the payload independently of provider response lengths.
                let mut info = TrackInfo::from_track(t);
                info.title = info.title.chars().take(160).collect();
                info.artist = info.artist.chars().take(120).collect();
                info.album = None;
                info.cover_url = info.cover_url.filter(|u| u.len() <= 768);
                info
            }).collect();
            serde_json::json!({"id":p.id,"title":p.title,"ticket":p.ticket,"busy":p.busy,"error":p.error,
                "tracks":tracks,"page":p.previous.len(),"has_previous":!p.previous.is_empty(),
                "has_next":p.next.is_some() && p.previous.len()<MAX_HISTORY})
        });
        serde_json::json!({"available":self.available,"busy":self.busy,"loaded":self.loaded,"error":self.error,
            "cards":cards,"page":self.catalog_page,"total":self.cards.len(),"truncated":self.truncated,
            "has_previous":self.catalog_page>0,"has_next":from+CATALOG_PAGE<self.cards.len(),"opened":opened})
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn account_reset_and_stale_page_tickets() {
        let mut l = Library::default();
        l.reset(true);
        assert!(l.open("not-in-library").is_none());
        let (ticket, _, cursor) = l.open("LM").unwrap();
        assert!(cursor.is_none());
        l.finish_page(ticket, Ok((None, vec![Track { id:"abc".into(), ..Default::default() }], Some("next".into()))));
        assert!(l.track(ticket, 0, "abc").is_some());
        assert!(l.track(ticket, 0, "wrong").is_none());
        let (new, _, cursor) = l.page(ticket, true).unwrap();
        assert_eq!(cursor.as_deref(), Some("next"));
        assert!(l.track(ticket, 0, "abc").is_none());
        l.finish_page(new, Ok((None, vec![], None)));
        let (back, _, cursor) = l.page(new, false).unwrap();
        assert!(cursor.is_none());
        l.reset(false);
        l.finish_page(back, Ok((None, vec![Track { id:"secret".into(), ..Default::default() }], None)));
        assert!(l.open("LM").is_none());
        assert!(l.view()["opened"].is_null());
        l.reset(true);
        assert_ne!(l.open("LM").unwrap().0, back);
    }
}
