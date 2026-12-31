//! Only fetch HTTPS artwork from known image hosts. No feed cookies, account
//! headers, or signed URLs are shared. SQLite stores one scaled JPEG per image URL.
use crate::{app::Desk, archive::Archive, feed::Item, metadata::Meta};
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
const GALLERY_PAGE_SIZE: usize = 6;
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

#[derive(Clone, Copy, PartialEq, Eq)]
enum Purpose {
    Poster,
    Gallery,
}

pub enum Picture {
    Ready(Arc<RenderImage>),
    Loading,
    Unavailable,
}

pub struct GalleryPage {
    pub index: usize,
    pub pages: usize,
    pub pictures: Vec<Picture>,
}

#[derive(Default)]
pub struct Covers {
    textures: HashMap<String, (Arc<RenderImage>, Instant)>,
    pending: VecDeque<Job>,
    backlog: VecDeque<Job>,
    loading: HashSet<String>,
    wanted: HashMap<String, Purpose>,
    gallery_item: Option<String>,
    gallery_page: usize,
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
        self.plan_backlog(sources);
        self.pump(db, cx)
    }
    fn plan_backlog<'a>(&mut self, sources: impl Iterator<Item = &'a Meta>) {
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
    }

    pub fn get(
        &mut self,
        db: &Archive,
        m: &Meta,
        cx: &mut Context<Desk>,
    ) -> Option<Arc<RenderImage>> {
        match self.request(&m.poster_key, &m.poster, m.station_image, Purpose::Poster) {
            Picture::Ready(image) => Some(image),
            Picture::Loading => {
                self.pump(db, cx);
                None
            }
            Picture::Unavailable => None,
        }
    }
    fn request(&mut self, key: &str, url: &str, station_image: bool, purpose: Purpose) -> Picture {
        if key.is_empty() {
            return Picture::Unavailable;
        }
        if let Some((texture, time)) = self.textures.get_mut(key) {
            *time = Instant::now();
            return Picture::Ready(texture.clone());
        }
        if self.cooling(key) {
            return Picture::Unavailable;
        }
        if let Some(existing) = self.wanted.get_mut(key) {
            // A shared URL can be a still here and another item's list poster.
            if purpose == Purpose::Poster {
                *existing = Purpose::Poster;
            }
            return Picture::Loading;
        }
        self.wanted.insert(key.to_owned(), purpose);
        if !self.loading.contains(key) {
            if self.pending.len() >= 64
                && let Some(old) = self.pending.pop_front()
            {
                self.wanted.remove(&old.key);
            }
            self.pending.push_back(Job {
                key: key.to_owned(),
                url: url.to_owned(),
                station_image,
            });
        }
        Picture::Loading
    }
    // Only pointer and keyboard selection opt in. An automatically highlighted
    // first row (including after searching or filtering) stays poster-only.
    pub fn select_gallery(&mut self, id: &str) {
        if self.gallery_item.as_deref() != Some(id) {
            self.clear_gallery();
            self.gallery_item = Some(id.to_owned());
        }
    }
    pub fn clear_gallery(&mut self) {
        self.gallery_item = None;
        self.show_gallery_page(0);
    }
    pub fn show_gallery_page(&mut self, index: usize) {
        self.gallery_page = index;
        self.wanted.retain(|_, purpose| *purpose == Purpose::Poster);
        self.pending
            .retain(|job| self.wanted.contains_key(&job.key));
    }
    fn prepare_gallery(&mut self, item: &Item) -> Option<GalleryPage> {
        let m = &item.meta;
        if self.gallery_item.as_deref() != Some(&item.id) || m.gallery.is_empty() {
            return None;
        }
        let pages = m.gallery.len().div_ceil(GALLERY_PAGE_SIZE);
        let index = self.gallery_page.min(pages - 1);
        let pictures = m
            .gallery
            .iter()
            .skip(index * GALLERY_PAGE_SIZE)
            .take(GALLERY_PAGE_SIZE)
            .map(|url| self.request(&key(url), url, m.station_image, Purpose::Gallery))
            .collect();
        Some(GalleryPage {
            index,
            pages,
            pictures,
        })
    }
    pub fn gallery(
        &mut self,
        db: &Archive,
        item: &Item,
        cx: &mut Context<Desk>,
    ) -> Option<GalleryPage> {
        let page = self.prepare_gallery(item)?;
        self.pump(db, cx);
        Some(page)
    }
    pub fn preview(
        &mut self,
        db: &Archive,
        item: &Item,
        index: usize,
        cx: &mut Context<Desk>,
    ) -> Picture {
        let m = &item.meta;
        let picture = if index == 0 {
            self.request(&m.poster_key, &m.poster, m.station_image, Purpose::Poster)
        } else if let Some(url) = m.gallery.get(index - 1) {
            self.request(&key(url), url, m.station_image, Purpose::Gallery)
        } else {
            Picture::Unavailable
        };
        self.pump(db, cx);
        picture
    }
    pub fn reset_queue(&mut self) {
        self.pending.clear();
        self.wanted.clear();
        self.clear_gallery();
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
                    let visible = app.covers.wanted.remove(&key).is_some();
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

#[cfg(test)]
mod gallery_tests {
    use super::*;

    fn item() -> Item {
        let poster = "https://img.m-team.cc/front.jpg".to_string();
        Item {
            id: "landscapes".into(),
            meta: Arc::new(Meta {
                poster_key: key(&poster),
                poster,
                gallery: (0..=GALLERY_PAGE_SIZE)
                    .map(|index| format!("https://img.m-team.cc/view-{index}.jpg"))
                    .collect(),
                ..Default::default()
            }),
            ..Default::default()
        }
    }

    #[test]
    fn auto_selection_and_archive_only_need_the_poster() {
        let item = item();
        let mut cache = Covers::default();
        cache.plan_backlog(std::iter::once(item.meta.as_ref()));
        assert_eq!(cache.total(), 1);
        assert_eq!(cache.backlog.len(), 1);
        assert_eq!(cache.backlog[0].key, item.meta.poster_key);
        assert!(cache.prepare_gallery(&item).is_none());
        assert!(cache.pending.is_empty());

        cache.select_gallery(&item.id);
        let page = cache.prepare_gallery(&item).unwrap();
        assert_eq!((page.index, page.pages), (0, 2));
        assert_eq!(page.pictures.len(), GALLERY_PAGE_SIZE);
        cache.prepare_gallery(&item).unwrap();
        assert_eq!(cache.pending.len(), GALLERY_PAGE_SIZE);
        assert_eq!(cache.total(), 1);
        cache.show_gallery_page(1);
        assert!(cache.pending.is_empty());
        let page = cache.prepare_gallery(&item).unwrap();
        assert_eq!(page.pictures.len(), 1);
        assert_eq!(cache.pending[0].url, item.meta.gallery[GALLERY_PAGE_SIZE]);
        cache.reset_queue();
        assert!(cache.prepare_gallery(&item).is_none());
        assert!(cache.pending.is_empty());
    }

    #[test]
    fn changing_selection_drops_only_gallery_work_and_reuses_cached_images() {
        let item = item();
        let mut cache = Covers::default();
        let urls = &item.meta.gallery;
        let texture = Arc::new(RenderImage::new([image::Frame::new(
            image::RgbaImage::new(8, 8),
        )]));
        cache
            .textures
            .insert(key(&urls[0]), (texture, Instant::now()));
        cache.errors.insert(key(&urls[1]), Instant::now());
        cache.loading.insert(key(&urls[2]));
        cache.select_gallery(&item.id);
        let page = cache.prepare_gallery(&item).unwrap();
        assert!(matches!(page.pictures[0], Picture::Ready(_)));
        assert!(matches!(page.pictures[1], Picture::Unavailable));
        assert!(matches!(page.pictures[2], Picture::Loading));
        assert_eq!(cache.pending.len(), GALLERY_PAGE_SIZE - 3);
        // Another list row uses one of these pictures as its poster.
        cache.request(&key(&urls[3]), &urls[3], false, Purpose::Poster);
        cache.select_gallery("other");
        assert!(cache.prepare_gallery(&item).is_none());
        assert_eq!(cache.wanted.len(), 1);
        assert_eq!(cache.pending.len(), 1);
        assert_eq!(cache.pending[0].url, urls[3]);
    }
}
