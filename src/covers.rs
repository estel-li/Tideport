//! Only fetch HTTPS artwork from known image hosts. No feed cookies, account
//! headers, or signed URLs are shared. The disk cache contains scaled JPEGs only.
use crate::{app::Desk, metadata::Meta};
use directories::ProjectDirs;
use gpui::{Context, RenderImage};
use image::{DynamicImage, ImageReader, Limits, codecs::jpeg::JpegEncoder};
use reqwest::{blocking::Client, redirect::Policy};
use sha2::{Digest, Sha256};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs,
    io::{Cursor, Read, Write},
    os::unix::fs::OpenOptionsExt,
    path::{Path, PathBuf},
    sync::{Arc, LazyLock},
    time::{Duration, Instant, SystemTime},
};
use url::Url;

const MAX_BYTES: u64 = 6 * 1024 * 1024;
const MAX_TEXTURES: usize = 72;
const TTL: Duration = Duration::from_secs(30 * 86400);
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
fn fresh(path: &Path) -> bool {
    path.metadata().ok().is_some_and(|m| {
        m.len() <= MAX_BYTES
            && m.modified()
                .ok()
                .and_then(|t| t.elapsed().ok())
                .is_some_and(|e| e < TTL)
    })
}

fn prune(dir: &Path) {
    let Ok(files) = fs::read_dir(dir) else { return };
    let mut entries: Vec<_> = files
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|s| s == "jpg"))
        .filter_map(|e| {
            Some((
                e.metadata().ok()?.modified().ok()?,
                e.path(),
                e.metadata().ok()?.len(),
            ))
        })
        .collect();
    entries.sort_by_key(|e| std::cmp::Reverse(e.0));
    let mut bytes = 0;
    for (date, path, size) in entries {
        bytes += size;
        if bytes > 128 * 1024 * 1024
            || SystemTime::now().duration_since(date).unwrap_or_default() > TTL
        {
            let _ = fs::remove_file(path);
        }
    }
}
fn save(dir: &Path, path: &Path, img: &DynamicImage) {
    if fs::create_dir_all(dir).is_err() {
        return;
    }
    let tmp = path.with_extension("partial");
    if let Ok(mut f) = fs::OpenOptions::new()
        .create(true)
        .write(true)
        .truncate(true)
        .mode(0o600)
        .open(&tmp)
    {
        let mut enc = JpegEncoder::new_with_quality(&mut f, 88);
        if enc.encode_image(&img.to_rgb8()).is_ok() && f.flush().is_ok() {
            let _ = fs::rename(&tmp, path);
        } else {
            let _ = fs::remove_file(&tmp);
        }
    }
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

pub fn read(key: &str, url: &str, station_image: bool) -> Option<Arc<RenderImage>> {
    if key.len() != 64 || !key.bytes().all(|c| c.is_ascii_hexdigit()) {
        return None;
    }
    let dir = directory()?;
    let path = dir.join(format!("{key}.jpg"));
    static CLEAN: std::sync::Once = std::sync::Once::new();
    CLEAN.call_once(|| prune(&dir));
    let data = if fresh(&path) {
        fs::read(&path).ok().and_then(decode)
    } else {
        None
    };
    let image = data.or_else(|| {
        let picture = download(url, station_image)?;
        save(&dir, &path, &picture);
        Some(picture)
    })?;
    let mut pixels = image.into_rgba8();
    for px in pixels.pixels_mut() {
        px.0.swap(0, 2)
    }
    Some(Arc::new(RenderImage::new([image::Frame::new(pixels)])))
}

#[derive(Default)]
pub struct Covers {
    textures: HashMap<String, (Arc<RenderImage>, Instant)>,
    pending: VecDeque<(String, String, bool)>,
    loading: HashSet<String>,
    errors: HashMap<String, Instant>,
}
impl Covers {
    pub fn get(&mut self, m: &Meta, cx: &mut Context<Desk>) -> Option<Arc<RenderImage>> {
        let key = &m.poster_key;
        if key.is_empty() {
            return None;
        }
        if let Some((texture, time)) = self.textures.get_mut(key) {
            *time = Instant::now();
            return Some(texture.clone());
        }
        if self
            .errors
            .get(key)
            .is_some_and(|t| t.elapsed().as_secs() < 900)
            || self.loading.contains(key)
        {
            return None;
        }
        if !self.pending.iter().any(|(k, _, _)| k == key) {
            if self.pending.len() >= 40 {
                self.pending.pop_front();
            }
            self.pending
                .push_back((key.clone(), m.poster.clone(), m.station_image));
        }
        self.pump(cx);
        None
    }
    pub fn reset_queue(&mut self) {
        self.pending.clear()
    }
    fn pump(&mut self, cx: &mut Context<Desk>) {
        while self.loading.len() < 3 {
            let Some((key, url, station_image)) = self.pending.pop_front() else {
                break;
            };
            self.loading.insert(key.clone());
            let id = key.clone();
            crate::app::background(
                cx,
                move || read(&id, &url, station_image),
                move |app, result, cx| {
                    let cache = &mut app.covers;
                    cache.loading.remove(&key);
                    if let Some(texture) = result {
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
                    } else {
                        cache.errors.retain(|_, t| t.elapsed().as_secs() < 900);
                        cache.errors.insert(key, Instant::now());
                    }
                    cache.pump(cx);
                },
            )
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
