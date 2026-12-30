//! Only fetch HTTPS artwork from known image hosts. No feed cookies, account
//! headers, or signed URLs are shared. SQLite stores one scaled JPEG per image URL.
use crate::{app::Desk, archive::Archive, metadata::Meta};
use anyhow::{Context as _, Result};
use directories::ProjectDirs;
use gpui::{Context, RenderImage};
use image::{DynamicImage, ImageReader, Limits, codecs::jpeg::JpegEncoder};
use reqwest::{blocking::Client, redirect::Policy};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::{Cursor, Read},
    path::PathBuf,
    sync::{Arc, LazyLock},
    time::{Duration, Instant},
};
use url::Url;

const MAX_BYTES: u64 = 6 * 1024 * 1024;
const MAX_TEXTURES: usize = 72;
static HTTP: LazyLock<Option<Client>> = LazyLock::new(|| {
    Client::builder()
        .redirect(Policy::custom(|a| {
            let same_host = a
                .previous()
                .first()
                .is_some_and(|url| url.host_str() == a.url().host_str());
            if same_host && a.previous().len() < 3 && approved(a.url().as_str()).is_some() {
                a.follow()
            } else {
                a.stop()
            }
        }))
        .timeout(Duration::from_secs(12))
        .connect_timeout(Duration::from_secs(5))
        .user_agent("Tideport/0.2")
        .referer(false)
        .build()
        .ok()
});

pub fn approved(value: &str) -> Option<String> {
    if value.is_empty() || value.len() > 2048 {
        return None;
    }
    let mut u = Url::parse(value.trim()).ok()?;
    if u.scheme() != "https"
        || !u.username().is_empty()
        || u.password().is_some()
        || u.port().is_some()
    {
        return None;
    }
    let host = u.host_str()?;
    if !matches!(
        host,
        "img.m-team.cc"
            | "img.hdkylin.com"
            | "img.ptscreens.com"
            | "iili.io"
            | "imgs.longpt.org"
            | "p.sda1.dev"
            | "img.pterclub.net"
            | "static.hdcmct.org"
            | "api.gateway996.com"
            | "img.seedvault.cn"
            | "stor.picx.cx"
            | "image.tmdb.org"
            | "m.media-amazon.com"
            | "upload.wikimedia.org"
            | "i.imgur.com"
            | "img.hdchina.org"
            | "imgbox.com"
    ) && ![
        ".pixhost.to",
        ".doubanio.com",
        ".imgbox.com",
        ".ptimg.org",
        ".ptpimg.me",
        ".mzstatic.com",
    ]
    .iter()
    .any(|d| host.ends_with(d))
    {
        return None;
    }
    if u.query_pairs().any(|(k, _)| {
        matches!(
            k.to_lowercase().as_str(),
            "passkey" | "token" | "sign" | "uid" | "authkey" | "apikey" | "rsskey"
        )
    }) {
        return None;
    }
    u.set_fragment(None);
    Some(u.into())
}
pub fn key(url: &str) -> String {
    format!("{:x}", Sha256::digest(url.as_bytes()))
}
fn directory() -> Option<PathBuf> {
    ProjectDirs::from("app", "Tideport", "Tideport").map(|d| d.cache_dir().join("posters"))
}
// Only import a matching legacy thumbnail. Never delete pre-upgrade files.
fn legacy(key: &str) -> Option<DynamicImage> {
    let path = directory()?.join(format!("{key}.jpg"));
    if path.metadata().ok()?.len() > MAX_BYTES {
        return None;
    }
    decode(fs::read(path).ok()?)
}

fn decode(data: Vec<u8>) -> Option<DynamicImage> {
    let mut r = ImageReader::new(Cursor::new(data))
        .with_guessed_format()
        .ok()?;
    if !matches!(
        r.format()?,
        image::ImageFormat::Jpeg | image::ImageFormat::Png | image::ImageFormat::WebP
    ) {
        return None;
    }
    let mut limits = Limits::default();
    limits.max_image_width = Some(6000);
    limits.max_image_height = Some(6000);
    limits.max_alloc = Some(64 * 1024 * 1024);
    r.limits(limits);
    let img = r.decode().ok()?;
    if img.width() < 60 || img.height() < 52 {
        return None;
    }
    Some(if img.width() > 400 || img.height() > 580 {
        img.thumbnail(400, 580)
    } else {
        img
    })
}

fn image_request(url: &str, station_image: bool) -> Option<reqwest::blocking::RequestBuilder> {
    let url = approved(url)?;
    let same_site = station_image && url.starts_with("https://img.m-team.cc/");
    let request = HTTP
        .as_ref()?
        .get(url)
        .header(reqwest::header::ACCEPT, "image/webp,image/jpeg,image/png");
    // Send the bare origin for first-party artwork. Never use the feed URL here.
    Some(if same_site {
        request.header(reqwest::header::REFERER, "https://rss.m-team.cc/")
    } else {
        request
    })
}
fn download(url: &str, station_image: bool) -> Option<DynamicImage> {
    let response = image_request(url, station_image)?
        .send()
        .ok()?
        .error_for_status()
        .ok()?;
    if response.content_length().is_some_and(|n| n > MAX_BYTES) {
        return None;
    }
    let mut data = vec![];
    response.take(MAX_BYTES + 1).read_to_end(&mut data).ok()?;
    if data.len() as u64 > MAX_BYTES {
        return None;
    }
    decode(data)
}

pub fn read(
    db: &Archive,
    key: &str,
    url: &str,
    station_image: bool,
) -> Result<Option<Arc<RenderImage>>> {
    if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return Ok(None);
    }
    let image = if let Some(img) = db.poster(key)?.and_then(decode) {
        img
    } else {
        let Some(picture) = legacy(key).or_else(|| download(url, station_image)) else {
            return Ok(None);
        };
        let mut jpeg = Vec::new();
        JpegEncoder::new_with_quality(&mut jpeg, 90)
            .encode_image(&picture.to_rgb8())
            .context("海报编码失败")?;
        db.store_poster(key, &jpeg)?;
        picture
    };
    let mut pixels = image.into_rgba8();
    for px in pixels.pixels_mut() {
        px.0.swap(0, 2)
    }
    Ok(Some(Arc::new(RenderImage::new([image::Frame::new(
        pixels,
    )]))))
}

#[derive(Clone)]
struct Job {
    key: String,
    url: String,
    station_image: bool,
}
impl From<&Meta> for Job {
    fn from(m: &Meta) -> Self {
        Self {
            key: m.poster_key.clone(),
            url: m.poster.clone(),
            station_image: m.station_image,
        }
    }
}

#[derive(Default)]
pub struct Covers {
    textures: HashMap<String, (Arc<RenderImage>, Instant)>,
    pending: VecDeque<Job>,
    backlog: VecDeque<Job>,
    loading: HashSet<String>,
    wanted: HashSet<String>,
    pub stored: HashSet<String>,
    targets: HashSet<String>,
    pub saved: usize,
    errors: HashMap<String, Instant>,
}
impl Covers {
    pub fn total(&self) -> usize {
        self.targets.len()
    }
    pub fn archiving(&self) -> bool {
        !self.backlog.is_empty()
            || self
                .loading
                .iter()
                .any(|k| self.targets.contains(k) && !self.stored.contains(k))
    }
    fn cooling(&self, key: &str) -> bool {
        self.errors
            .get(key)
            .is_some_and(|t| t.elapsed().as_secs() < 900)
    }

    // Backfill even the rows never scrolled into view. Foreground requests
    // jump ahead of archival work; neither queue bypasses the three-job limit.
    pub fn prefetch<'a>(
        &mut self,
        db: &Archive,
        sources: impl Iterator<Item = &'a Meta>,
        cx: &mut Context<Desk>,
    ) {
        self.backlog.clear();
        self.targets.clear();
        self.saved = 0;
        for m in sources {
            let key = &m.poster_key;
            if key.is_empty() || !self.targets.insert(key.clone()) {
                continue;
            }
            if self.stored.contains(key) {
                self.saved += 1;
            } else if !self.loading.contains(key) && !self.cooling(key) {
                self.backlog.push_back(Job::from(m));
            }
        }
        self.pump(db, cx)
    }

    pub fn get(
        &mut self,
        db: &Archive,
        m: &Meta,
        cx: &mut Context<Desk>,
    ) -> Option<Arc<RenderImage>> {
        let key = &m.poster_key;
        if key.is_empty() {
            return None;
        }
        if let Some((texture, time)) = self.textures.get_mut(key) {
            *time = Instant::now();
            return Some(texture.clone());
        }
        if self.cooling(key) {
            return None;
        }
        if self.wanted.insert(key.clone()) && !self.loading.contains(key) {
            if self.pending.len() >= 64
                && let Some(old) = self.pending.pop_front()
            {
                self.wanted.remove(&old.key);
            }
            self.pending.push_back(Job::from(m));
        }
        self.pump(db, cx);
        None
    }
    pub fn reset_queue(&mut self) {
        self.pending.clear();
        self.wanted.clear();
    }
    fn pump(&mut self, db: &Archive, cx: &mut Context<Desk>) {
        while self.loading.len() < 3 {
            let job = if let Some(job) = self.pending.pop_front() {
                job
            } else if let Some(job) = self.backlog.pop_front() {
                if self.stored.contains(&job.key) || self.cooling(&job.key) {
                    continue;
                }
                job
            } else {
                break;
            };
            let key = job.key.clone();
            if !self.loading.insert(key.clone()) {
                continue;
            }
            let db = db.clone();
            let task = cx
                .background_executor()
                .spawn(async move { read(&db, &job.key, &job.url, job.station_image) });
            cx.spawn(async move |this, cx| {
                let result = task.await;
                let _ = this.update(cx, |app, cx| {
                    let visible = app.covers.wanted.remove(&key);
                    app.covers.loading.remove(&key);
                    match result {
                        Ok(Some(texture)) => {
                            if app.covers.stored.insert(key.clone())
                                && app.covers.targets.contains(&key)
                            {
                                app.covers.saved += 1;
                                if app.covers.saved.is_multiple_of(4) {
                                    cx.notify()
                                }
                            }
                            if visible {
                                let cache = &mut app.covers;
                                if cache.textures.len() >= MAX_TEXTURES
                                    && let Some(old) = cache
                                        .textures
                                        .iter()
                                        .min_by_key(|(_, (_, t))| *t)
                                        .map(|(k, _)| k.clone())
                                    && let Some((image, _)) = cache.textures.remove(&old)
                                {
                                    cx.drop_image(image, None)
                                }
                                cache.textures.insert(key, (texture, Instant::now()));
                            }
                        }
                        other => {
                            app.covers.errors.retain(|_, t| t.elapsed().as_secs() < 900);
                            app.covers.errors.insert(key, Instant::now());
                            if other.is_err() {
                                app.flash("无法存取本地海报，请检查可用空间和文件权限", true);
                                cx.notify()
                            }
                        }
                    }
                    if let Some(store) = &app.archive {
                        app.covers.pump(store, cx)
                    }
                    if visible || app.covers.loading.is_empty() {
                        cx.notify()
                    }
                });
            })
            .detach()
        }
    }
}

#[test]
fn restricts_external_artwork() {
    for bad in [
        "file:///tmp/foo",
        "http://img.m-team.cc/a.jpg",
        "https://img.m-team.cc.bad.test/a",
        "https://img.m-team.cc@127.0.0.1/x",
        "https://img.m-team.cc/a.jpg?passkey=test",
        "https://rss.m-team.cc/api/rss/fetch",
    ] {
        assert!(approved(bad).is_none())
    }
    assert!(approved("https://img3.pixhost.to/cover.jpg").is_some());
    assert!(decode(b"<html>login</html>".to_vec()).is_none())
}

#[test]
fn sends_bare_origin_only_to_first_party() {
    let headers = |addr, site| {
        image_request(addr, site)
            .unwrap()
            .build()
            .unwrap()
            .headers()
            .clone()
    };
    let local = "https://img.m-team.cc/example.webp";
    assert_eq!(headers(local, true)["referer"], "https://rss.m-team.cc/");
    assert!(!headers(local, false).contains_key("referer"));
    assert!(!headers("https://img3.pixhost.to/art.jpg", true).contains_key("referer"));
}
