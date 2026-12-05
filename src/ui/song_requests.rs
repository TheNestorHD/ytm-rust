//! Streamer.bot interactive operations. UI thread owns the native queue, so even
//! simultaneous lookups recheck duplicates just before enqueueing.
use std::collections::HashMap;
use std::time::{Duration, Instant};

use crate::model::Track;
use crate::remote::{RequestAction, RequestKind};
use serde_json::{Value, json};

use super::App;

const MAX_PENDING: usize = 8;
const HISTORY_MAX: Duration = Duration::from_secs(3600);

#[derive(Default)]
pub(super) struct State {
    recent: HashMap<String, Instant>,
    last_sample: Option<(String, Instant)>,
    searches: Vec<Search>,
    toggle: Option<(RequestAction, bool, Instant)>,
    volume: Option<(RequestAction, u8, Instant)>,
}

struct Search {
    request: RequestAction,
    epoch: u64,
    until: Instant,
    result: crossbeam_channel::Receiver<Result<Option<Track>, ()>>,
}

fn details(t: &Track) -> Value {
    json!({"id": t.id, "title": t.title, "artist": t.artist_line(),
        "duration": t.duration, "url": format!("https://music.youtube.com/watch?v={}", t.id)})
}

fn duplicate(recent: &HashMap<String, Instant>, id: &str, now: Instant, minutes: u32) -> bool {
    recent.get(id).is_some_and(|at| now.saturating_duration_since(*at) < Duration::from_secs(u64::from(minutes) * 60))
}

impl App {
    pub(super) fn sync_song_requests(&mut self, ctx: &egui::Context) {
        let now = Instant::now();
        // Track actual playback, including songs started manually and both IDs if
        // the player substitutes the song version of a video.
        if self.playing() && !self.buffering && self.audio.status.started(self.generation) {
            if let Some(id) = self.playing_id().map(str::to_owned) {
                if self.song_requests.last_sample.as_ref().is_none_or(|(last, at)| last != &id || now.duration_since(*at) >= Duration::from_secs(1)) {
                    self.song_requests.recent.retain(|_, at| now.duration_since(*at) < HISTORY_MAX);
                    self.song_requests.recent.insert(id.clone(), now);
                    if let Some(id) = self.current().map(|t| t.id.clone()) {
                        self.song_requests.recent.insert(id, now);
                    }
                    self.song_requests.last_sample = Some((id, now));
                }
            }
        } else {
            self.song_requests.last_sample = None;
        }

        let prefs = self.plugins.song_request_prefs();
        let requests = self.remote.drain_requests();
        let Some(prefs) = prefs else {
            for request in requests { request.finish("disabled", Value::Null); }
            for pending in self.song_requests.searches.drain(..) { pending.request.finish("disabled", Value::Null); }
            if let Some((request, ..)) = self.song_requests.toggle.take() { request.finish("disabled", Value::Null); }
            if let Some((request, ..)) = self.song_requests.volume.take() { request.finish("disabled", Value::Null); }
            return;
        };

        if let Some((request, desired, until)) = self.song_requests.toggle.take() {
            if request.live() {
                if self.playing() == desired && !self.buffering {
                    request.finish(if desired { "resumed" } else { "paused" }, Value::Null);
                } else if now >= until || self.current().is_none() {
                    request.finish("unconfirmed", Value::Null);
                } else { self.song_requests.toggle = Some((request, desired, until)); }
            }
        }
        if let Some((request, target, until)) = self.song_requests.volume.take() {
            if request.live() {
                if (self.audio.volume() - f32::from(target) / 100.0).abs() < 0.0001 {
                    request.finish("volume_set", json!({"percent": target}));
                } else if now >= until {
                    request.finish("unconfirmed", Value::Null);
                } else { self.song_requests.volume = Some((request, target, until)); }
            }
        }
        // Lookups run concurrently, but queue successful requests in arrival order.
        let mut waiting_for_earlier = false;
        for pending in std::mem::take(&mut self.song_requests.searches) {
            if !pending.request.live() { continue; }
            if !prefs.enabled || pending.epoch != self.backend.api().epoch() || self.jam.guest() {
                pending.request.finish("unavailable", Value::Null);
                continue;
            }
            if waiting_for_earlier {
                self.song_requests.searches.push(pending);
                continue;
            }
            match pending.result.try_recv() {
                Ok(Ok(Some(track))) => {
                    let data = details(&track);
                    let id = &track.id;
                    let status = if self.hide_explicit && track.explicit { "blocked" }
                    else if prefs.current && (self.current().is_some_and(|t| &t.id == id) || self.playing_id() == Some(id.as_str())) { "current" }
                    else if prefs.queued && self.queue.entries.iter().skip(self.queue.index.map_or(0, |i| i + 1)).any(|e| &e.track.id == id) { "duplicate" }
                    else if prefs.recent && duplicate(&self.song_requests.recent, id, now, prefs.minutes) { "recent" }
                    else {
                        let before = self.queue.entries.len();
                        let entry = super::jam::host_entry(self, track, false);
                        let start = self.queue.request_next(entry);
                        super::jam::reorder(self);
                        self.toast(crate::tr!("status-playing-next"));
                        if start {
                            self.play_current();
                        } else {
                            self.clear_staged();
                            self.prefetch_next();
                        }
                        if self.queue.entries.len() > before { "queued" } else { "failed" }
                    };
                    let mut data = data;
                    data["minutes"] = json!(prefs.minutes);
                    pending.request.finish(status, data);
                }
                Ok(Ok(None)) => pending.request.finish("not_found", Value::Null),
                Ok(Err(())) | Err(crossbeam_channel::TryRecvError::Disconnected) => pending.request.finish("failed", Value::Null),
                Err(crossbeam_channel::TryRecvError::Empty) if now < pending.until => {
                    waiting_for_earlier = true;
                    self.song_requests.searches.push(pending);
                }
                Err(crossbeam_channel::TryRecvError::Empty) => pending.request.finish("timeout", Value::Null),
            }
        }
        for request in requests {
            if !request.live() { continue; }
            match &request.kind {
                RequestKind::Now => {
                    let mut data = serde_json::to_value(self.remote_snapshot()).unwrap_or(Value::Null);
                    if let Some(object) = data.as_object_mut() {
                        let state = if self.current().is_none() { "idle" }
                            else if self.buffering { "buffering" }
                            else if self.playing() { "playing" } else { "paused" };
                        object.insert("state".to_owned(), json!(state));
                    }
                    request.finish("now", data);
                }
                RequestKind::Skip => {
                    if self.jam.guest() {
                        request.finish("unavailable", Value::Null);
                    } else {
                        let before = self.generation;
                        self.next();
                        if self.generation != before {
                            let data = self.current().map(details).unwrap_or(Value::Null);
                            request.finish("skipped", data);
                        } else {
                            request.finish("no_next", Value::Null);
                        }
                    }
                }
                RequestKind::Toggle => {
                    if self.current().is_none() { request.finish("no_track", Value::Null); }
                    else if self.jam.guest() { request.finish("unavailable", Value::Null); }
                    else if self.buffering || self.song_requests.toggle.is_some() { request.finish("busy", Value::Null); }
                    else {
                        let desired = !self.playing();
                        self.toggle();
                        self.song_requests.toggle = Some((request, desired, now + Duration::from_secs(15)));
                    }
                }
                RequestKind::Volume(target) => {
                    let target = *target;
                    if let Some((old, ..)) = self.song_requests.volume.take() { old.finish("superseded", Value::Null); }
                    self.audio.ramp_volume(f32::from(target) / 100.0);
                    self.song_requests.volume = Some((request, target, now + Duration::from_secs(8)));
                }
                RequestKind::Song(query) => {
                    if !prefs.enabled { request.finish("disabled", Value::Null); continue; }
                    if self.jam.guest() { request.finish("unavailable", Value::Null); continue; }
                    if self.song_requests.searches.len() >= MAX_PENDING { request.finish("busy", Value::Null); continue; }
                    let query = query.clone();
                    let api = self.backend.api();
                    let epoch = api.epoch();
                    let auth = self.logged_in;
                    let hide = self.hide_explicit;
                    let (tx, result) = crossbeam_channel::bounded(1);
                    let wake = ctx.clone();
                    self.backend.spawn(async move {
                        let found = tokio::time::timeout(Duration::from_secs(15), async {
                            match crate::link::parse(&query) {
                                Some(crate::link::Link::Song { id, .. }) => crate::ytm::song(&api, &id, auth).await.map_err(|_| ()),
                                Some(_) => Ok(None),
                                None => {
                                    let (songs, videos) = tokio::join!(
                                        crate::ytm::search_songs_page(&api, &query, auth),
                                        crate::ytm::search_videos_page(&api, &query, auth)
                                    );
                                    if songs.is_err() && videos.is_err() { return Err(()); }
                                    Ok(songs.ok().into_iter().flat_map(|p| p.tracks)
                                        .chain(videos.ok().into_iter().flat_map(|p| p.tracks))
                                        .find(|t| !hide || !t.explicit))
                                }
                            }
                        }).await.unwrap_or(Err(()));
                        let _ = tx.send(found);
                        wake.request_repaint();
                    });
                    self.song_requests.searches.push(Search { request, epoch, until: now + Duration::from_secs(18), result });
                }
            }
        }
        if !self.song_requests.searches.is_empty() || self.song_requests.toggle.is_some() || self.song_requests.volume.is_some() {
            ctx.request_repaint_after(Duration::from_millis(100));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn recent_window_uses_track_id_and_expires_at_the_boundary() {
        let start = Instant::now();
        let history = HashMap::from([("abc".to_owned(), start)]);
        assert!(duplicate(&history, "abc", start + Duration::from_secs(899), 15));
        assert!(!duplicate(&history, "abc", start + Duration::from_secs(900), 15));
        assert!(!duplicate(&history, "different", start, 15));
    }
}
