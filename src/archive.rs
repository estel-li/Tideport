//! The feed window is a delta, not a list of deletions. SQLite owns the
//! history. Connection settings and the archive key live in OS-protected storage.
use crate::secrets::Secret;
use crate::{
    feed::{ADULT, Item},
    store::Feed,
};
use anyhow::{Context, Result, anyhow, ensure};
use ring::{
    aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey},
    pbkdf2::{self, PBKDF2_HMAC_SHA256},
    rand::{SecureRandom, SystemRandom},
};
use rusqlite::{Connection, OptionalExtension, params};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    collections::HashSet,
    fs,
    num::NonZeroU32,
    path::Path,
    sync::{Arc, Mutex, MutexGuard, OnceLock},
    time::Duration,
};

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS feeds(
    source TEXT PRIMARY KEY,
    namespace TEXT NOT NULL,
    last_success INTEGER NOT NULL
) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS entries(
    source TEXT NOT NULL REFERENCES feeds(source),
    id TEXT NOT NULL,
    published INTEGER NOT NULL,
    first_seen INTEGER NOT NULL,
    changed_at INTEGER NOT NULL,
    fingerprint BLOB NOT NULL,
    payload BLOB NOT NULL,
    PRIMARY KEY(source,id)
) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS by_date ON entries(source,published DESC);
CREATE TABLE IF NOT EXISTS posters(
    key TEXT PRIMARY KEY,
    jpeg BLOB NOT NULL,
    saved_at INTEGER NOT NULL
) WITHOUT ROWID;
PRAGMA user_version=1;";

const PRIVACY_SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS adult_password(
    id INTEGER PRIMARY KEY CHECK(id=1),
    salt BLOB NOT NULL CHECK(length(salt)=16),
    verifier BLOB NOT NULL CHECK(length(verifier)=32)
);
PRAGMA user_version=2;";

// The v2 verifier format is PBKDF2-HMAC-SHA256 with a per-installation salt.
const ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();

#[derive(Clone)]
pub struct Archive(Arc<Inner>);
struct Inner {
    conn: Mutex<Connection>,
    key: OnceLock<LessSafeKey>,
}

#[derive(Default)]
pub struct Snapshot {
    pub dates: Vec<(String, (i64, i64))>,
    pub items: Vec<Item>,
    pub last: Option<i64>,
}

pub struct Delta {
    pub changed: Vec<Item>,
    pub inserted: HashSet<String>,
    pub synced_at: i64,
}

#[derive(Serialize, Deserialize)]
struct Record {
    item: Item,
    // These are deliberately skipped in the existing JSON favorites format.
    download: Option<String>,
    poster: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    gallery: Vec<String>,
    detail: String,
    station_image: bool,
}

impl Record {
    fn encode(item: &Item) -> Result<Vec<u8>> {
        let mut row = Self {
            item: item.clone(),
            download: item.url.clone(),
            poster: item.meta.poster.clone(),
            gallery: item.meta.gallery.clone(),
            detail: item.meta.detail.clone(),
            station_image: item.meta.station_image,
        };
        // A local rename should not rewrite every archived row.
        row.item.source.clear();
        Ok(serde_json::to_vec(&row)?)
    }
    fn decode(bytes: &[u8], label: &str) -> Result<Item> {
        let mut row: Self = serde_json::from_slice(bytes)?;
        row.item.source = label.into();
        row.item.normalize_kind();
        row.item.url = row.download;
        let meta = Arc::make_mut(&mut row.item.meta);
        meta.poster = row.poster;
        meta.gallery = row.gallery;
        meta.detail = row.detail;
        meta.station_image = row.station_image;
        Ok(row.item)
    }
}

fn random<const N: usize>() -> Result<[u8; N]> {
    let mut buf = [0; N];
    SystemRandom::new()
        .fill(&mut buf)
        .map_err(|_| anyhow!("无法生成归档密钥或随机数"))?;
    Ok(buf)
}
fn cipher(key: &[u8]) -> Result<LessSafeKey> {
    Ok(LessSafeKey::new(
        UnboundKey::new(&AES_256_GCM, key).map_err(|_| anyhow!("归档密钥无效"))?,
    ))
}
fn seal(key: &LessSafeKey, aad: &str, mut plain: Vec<u8>) -> Result<Vec<u8>> {
    let nonce = random::<12>()?;
    key.seal_in_place_append_tag(
        Nonce::assume_unique_for_key(nonce),
        Aad::from(aad.as_bytes()),
        &mut plain,
    )
    .map_err(|_| anyhow!("无法加密订阅条目"))?;
    plain.extend_from_slice(&nonce);
    Ok(plain)
}
fn unseal<'a>(key: &LessSafeKey, aad: &str, data: &'a mut [u8]) -> Result<&'a [u8]> {
    let offset = data.len().checked_sub(12).context("归档内容不完整")?;
    let (body, n) = data.split_at_mut(offset);
    let nonce = Nonce::try_assume_unique_for_key(n).map_err(|_| anyhow!("归档内容不完整"))?;
    key.open_in_place(nonce, Aad::from(aad.as_bytes()), body)
        .map(|p| &*p)
        .map_err(|_| anyhow!("归档无法解密，请检查系统凭据和本机数据库"))
}

impl Archive {
    pub fn open() -> Result<Self> {
        Self::at(&crate::store::data_dir()?.join("archive.sqlite3"))
    }
    pub(crate) fn at(path: &Path) -> Result<Self> {
        fs::create_dir_all(path.parent().context("归档路径无效")?)?;
        crate::store::private_file(path, false)?;
        let mut conn = Connection::open(path)?;
        conn.busy_timeout(Duration::from_secs(4))?;
        conn.execute_batch(
            "PRAGMA foreign_keys=ON; PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL;",
        )?;
        let version: i32 = conn.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(version <= 2, "归档由更新版本创建，请更新汐港");
        if version < 2 {
            let tx = conn.transaction()?;
            if version == 0 {
                tx.execute_batch(SCHEMA)?;
            }
            tx.execute_batch(PRIVACY_SCHEMA)?;
            tx.commit()?;
        }
        Ok(Self(Arc::new(Inner {
            conn: Mutex::new(conn),
            key: OnceLock::new(),
        })))
    }
    fn db(&self) -> Result<MutexGuard<'_, Connection>> {
        self.0
            .conn
            .lock()
            .map_err(|_| anyhow!("本地数据库暂时不可用"))
    }

    /// Take a consistent snapshot, including committed pages still in the WAL.
    pub(crate) fn snapshot_to(&self, path: &Path) -> Result<()> {
        self.db()?
            .backup(rusqlite::MAIN_DB, path, rusqlite::backup::NO_PROGRESS)?;
        Ok(())
    }

    pub(crate) fn validate_snapshot(path: &Path, key: Option<&[u8]>) -> Result<()> {
        // Never consult or generate an OS credential while verifying an import.
        let key = key.map(cipher).transpose()?;
        let db = Connection::open_with_flags(path, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY)?;
        db.execute_batch("PRAGMA trusted_schema=OFF; PRAGMA query_only=ON;")?;
        let version: i32 = db.pragma_query_value(None, "user_version", |r| r.get(0))?;
        ensure!(version == 2, "归档版本不兼容");
        // Backups are produced by this version of Archive. Reject extra
        // objects (including views and triggers), not just missing columns.
        fn schema(db: &Connection) -> Result<Vec<String>> {
            let mut stmt = db.prepare(
                "SELECT sql FROM sqlite_schema WHERE sql IS NOT NULL ORDER BY type,name",
            )?;
            Ok(stmt
                .query_map([], |r| r.get(0))?
                .collect::<rusqlite::Result<_>>()?)
        }
        let expected = Connection::open_in_memory()?;
        expected.execute_batch(SCHEMA)?;
        expected.execute_batch(PRIVACY_SCHEMA)?;
        ensure!(schema(&db)? == schema(&expected)?, "归档结构不兼容");
        let status: String = db.query_row("PRAGMA integrity_check(1)", [], |r| r.get(0))?;
        ensure!(
            status == "ok" && !db.prepare("PRAGMA foreign_key_check")?.exists([])?,
            "归档未通过完整性验证"
        );
        let mut stmt = db.prepare("SELECT source,id,payload,fingerprint FROM entries")?;
        let mut rows = stmt.query([])?;
        while let Some(row) = rows.next()? {
            let source: String = row.get(0)?;
            let id: String = row.get(1)?;
            let mut payload: Vec<u8> = row.get(2)?;
            let bytes = unseal(
                key.as_ref().context("缺少归档凭据")?,
                &format!("{source}/{id}"),
                &mut payload,
            )?;
            ensure!(
                &Sha256::digest(bytes)[..] == row.get_ref(3)?.as_blob()?
                    && Record::decode(bytes, "")?.id == id,
                "归档条目无效"
            );
        }
        Ok(())
    }

    /// Final commit of a validated import. SQLite rolls its destination
    /// transaction back if the online backup fails. The caller quits on
    /// success because existing Archive handles cache the previous key.
    pub(crate) fn install_snapshot(&self, path: &Path) -> Result<()> {
        let mut db = self.db()?;
        db.restore(rusqlite::MAIN_DB, path, rusqlite::backup::NO_PROGRESS)?;
        // Late poster downloads from the old profile must not be committed.
        let _ = db.execute_batch("PRAGMA query_only=ON;");
        Ok(())
    }
    pub fn adult_password_set(&self) -> Result<bool> {
        Ok(self
            .db()?
            .query_row("SELECT EXISTS(SELECT 1 FROM adult_password)", [], |r| {
                r.get(0)
            })?)
    }
    pub fn set_adult_password(&self, password: &str) -> Result<()> {
        ensure!(!password.is_empty(), "请输入密码");
        let salt = random::<16>()?;
        let mut verifier = [0; 32];
        pbkdf2::derive(
            PBKDF2_HMAC_SHA256,
            ROUNDS,
            &salt,
            password.as_bytes(),
            &mut verifier,
        );
        // Two instances may show setup at once. Never replace an existing password.
        self.db()?.execute(
            "INSERT INTO adult_password(id,salt,verifier) VALUES(1,?,?)",
            params![salt, verifier],
        )?;
        Ok(())
    }
    pub fn change_password(&self, old: Option<&str>, password: &str) -> Result<bool> {
        ensure!(!password.is_empty(), "请输入新密码");
        let Some(old) = old else {
            self.set_adult_password(password)?;
            return Ok(true);
        };
        let (salt, verifier): ([u8; 16], [u8; 32]) = self.db()?.query_row(
            "SELECT salt,verifier FROM adult_password WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        if pbkdf2::verify(PBKDF2_HMAC_SHA256, ROUNDS, &salt, old.as_bytes(), &verifier).is_err() {
            return Ok(false);
        }
        let new_salt = random::<16>()?;
        let mut new_verifier = [0; 32];
        pbkdf2::derive(
            PBKDF2_HMAC_SHA256,
            ROUNDS,
            &new_salt,
            password.as_bytes(),
            &mut new_verifier,
        );
        Ok(self.db()?.execute(
            "UPDATE adult_password SET salt=?,verifier=? WHERE id=1 AND verifier=?",
            params![new_salt, new_verifier, verifier],
        )? == 1)
    }
    pub fn verify_adult_password(&self, password: &str) -> Result<bool> {
        let (salt, verifier): ([u8; 16], [u8; 32]) = self.db()?.query_row(
            "SELECT salt,verifier FROM adult_password WHERE id=1",
            [],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?;
        Ok(pbkdf2::verify(
            PBKDF2_HMAC_SHA256,
            ROUNDS,
            &salt,
            password.as_bytes(),
            &verifier,
        )
        .is_ok())
    }
    // Caller holds the DB mutex. Never replace a missing key for existing data.
    fn key(&self, db: &Connection) -> Result<&LessSafeKey> {
        if let Some(key) = self.0.key.get() {
            return Ok(key);
        }
        let bytes = match Secret::Archive.read()? {
            Some(bytes) => bytes,
            None => {
                let exists: bool =
                    db.query_row("SELECT EXISTS(SELECT 1 FROM entries)", [], |r| r.get(0))?;
                ensure!(!exists, "系统凭据中缺少订阅归档密钥");
                let bytes = random::<32>()?;
                Secret::Archive.write(&bytes)?;
                bytes.to_vec()
            }
        };
        let _ = self.0.key.set(cipher(&bytes)?);
        self.0.key.get().context("归档密钥初始化失败")
    }
    // Original profiles used the display label in the item hash. Freeze that
    // namespace once, preserving favorites after subsequent display renames.
    pub fn identify(&self, f: &mut Feed, new_feed: bool) -> Result<()> {
        let source = f.archive_id();
        let known: Option<String> = self
            .db()?
            .query_row(
                "SELECT namespace FROM feeds WHERE source=?1",
                [&source],
                |r| r.get(0),
            )
            .optional()?;
        f.namespace = known.unwrap_or_else(|| if new_feed { source } else { f.label.clone() });
        Ok(())
    }
    fn decode_entry(
        &self,
        db: &Connection,
        source: &str,
        id: &str,
        label: &str,
        mut bytes: Vec<u8>,
    ) -> Result<Item> {
        let data = unseal(self.key(db)?, &format!("{source}/{id}"), &mut bytes)?;
        let item = Record::decode(data, label)?;
        ensure!(item.id == id, "本地条目标识不匹配");
        Ok(item)
    }

    pub fn restore(&self, f: &Feed) -> Result<Snapshot> {
        let source = f.archive_id();
        let db = self.db()?;
        let last = db
            .query_row(
                "SELECT last_success FROM feeds WHERE source=?1",
                [&source],
                |r| r.get(0),
            )
            .optional()?;
        let mut items = Vec::new();
        let mut dates = Vec::new();
        if last.is_some() {
            let mut stmt = db.prepare(
                "SELECT id,payload,first_seen,changed_at FROM entries WHERE source=?1 ORDER BY published DESC",
            )?;
            let mut rows = stmt.query([&source])?;
            while let Some(row) = rows.next()? {
                let id: String = row.get(0)?;
                items.push(self.decode_entry(&db, &source, &id, &f.label, row.get(1)?)?);
                dates.push((id, (row.get(2)?, row.get(3)?)));
            }
        }
        Ok(Snapshot { items, last, dates })
    }

    pub fn merge(&self, f: &Feed, items: Vec<Item>, now: i64) -> Result<Delta> {
        let source = f.archive_id();
        let mut db = self.db()?;
        let tx = db.transaction_with_behavior(rusqlite::TransactionBehavior::Immediate)?;
        tx.execute(
            "INSERT INTO feeds(source,namespace,last_success) VALUES(?,?,?)
            ON CONFLICT(source) DO UPDATE SET last_success=excluded.last_success",
            params![source, f.scope(), now],
        )?;
        let mut changed = vec![];
        let mut inserted = HashSet::new();
        {
            let mut find = tx.prepare("SELECT fingerprint FROM entries WHERE source=? AND id=?")?;
            let mut upsert = tx.prepare(
                "INSERT INTO entries(source,id,published,first_seen,changed_at,fingerprint,payload)
                VALUES(?,?,?,?,?,?,?) ON CONFLICT(source,id) DO UPDATE SET
                published=excluded.published,changed_at=excluded.changed_at,
                fingerprint=excluded.fingerprint,payload=excluded.payload",
            )?;
            for mut item in items {
                ensure!(
                    item.source == f.label && !item.id.starts_with("demo-"),
                    "订阅来源不匹配"
                );
                let old: Option<Vec<u8>> = find
                    .query_row(params![source, item.id], |row| row.get(0))
                    .optional()?;
                let mut bytes = Record::encode(&item)?;
                let mut digest = Sha256::digest(&bytes);
                if old.as_deref() == Some(&digest[..]) {
                    continue;
                }
                // A sparse refresh can omit both the classification and images.
                // Keep an existing 18+ marker for the same source and GUID.
                if old.is_some() {
                    let data = tx.query_row(
                        "SELECT payload FROM entries WHERE source=? AND id=?",
                        params![source, item.id],
                        |row| row.get(0),
                    )?;
                    let prev = self.decode_entry(&tx, &source, &item.id, &f.label, data)?;
                    let keep_adult = prev.kind == ADULT && item.kind != ADULT;
                    if keep_adult {
                        item.kind = prev.kind;
                    }
                    let keep_gallery = item.meta.gallery.is_empty()
                        && !prev.meta.poster_key.is_empty()
                        && (item.meta.poster_key.is_empty()
                            || (prev.meta.poster_key == item.meta.poster_key
                                && !prev.meta.gallery.is_empty()));
                    if keep_gallery {
                        let m = Arc::make_mut(&mut item.meta);
                        m.poster.clone_from(&prev.meta.poster);
                        m.poster_key.clone_from(&prev.meta.poster_key);
                        m.gallery.clone_from(&prev.meta.gallery);
                        m.station_image = prev.meta.station_image;
                    }
                    if keep_adult || keep_gallery {
                        bytes = Record::encode(&item)?;
                        digest = Sha256::digest(&bytes);
                        if old.as_deref() == Some(&digest[..]) {
                            continue;
                        }
                    }
                }
                let data = seal(self.key(&tx)?, &format!("{source}/{}", item.id), bytes)?;
                upsert.execute(params![
                    source,
                    item.id,
                    item.time,
                    now,
                    now,
                    &digest[..],
                    data
                ])?;
                if old.is_none() {
                    inserted.insert(item.id.clone());
                }
                changed.push(item);
            }
        }
        tx.commit()?;
        Ok(Delta {
            changed,
            inserted,
            synced_at: now,
        })
    }
    pub fn poster(&self, key: &str) -> Result<Option<Vec<u8>>> {
        Ok(self
            .db()?
            .query_row("SELECT jpeg FROM posters WHERE key=?", [key], |r| r.get(0))
            .optional()?)
    }
    pub fn store_poster(&self, key: &str, data: &[u8]) -> Result<()> {
        self.db()?.execute(
            "INSERT INTO posters(key,jpeg,saved_at) VALUES(?,?,unixepoch())
            ON CONFLICT(key) DO UPDATE SET jpeg=excluded.jpeg,saved_at=excluded.saved_at
            WHERE posters.jpeg!=excluded.jpeg",
            params![key, data],
        )?;
        Ok(())
    }
    pub fn poster_keys(&self) -> Result<HashSet<String>> {
        let db = self.db()?;
        let mut stmt = db.prepare("SELECT key FROM posters")?;
        Ok(stmt
            .query_map([], |r| r.get(0))?
            .collect::<rusqlite::Result<_>>()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{covers, feed};
    use tempfile::tempdir;

    fn test_db(path: &Path) -> Archive {
        let archive = Archive::at(path).unwrap();
        // Isolate tests from the user's Keychain, including on a fresh install.
        assert!(archive.0.key.set(cipher(&[23; 32]).unwrap()).is_ok());
        archive
    }

    #[test]
    fn snapshot_includes_live_wal_and_checks_all_credentials_before_install() {
        let dir = tempdir().unwrap();
        let db = test_db(&dir.path().join("source.sqlite3"));
        let feed = source();
        let record = item(&feed, "1", "Sea");
        let image = b"test poster";
        db.merge(&feed, vec![record.clone()], 1234).unwrap();
        db.store_poster("cover", image).unwrap();
        let snapshot = dir.path().join("backup.sqlite3");
        db.snapshot_to(&snapshot).unwrap();
        assert!(Archive::validate_snapshot(&snapshot, None).is_err());
        assert!(Archive::validate_snapshot(&snapshot, Some(&[24; 32])).is_err());
        Archive::validate_snapshot(&snapshot, Some(&[23; 32])).unwrap();
        let target = dir.path().join("destination.sqlite3");
        test_db(&target).install_snapshot(&snapshot).unwrap();
        let reopened = test_db(&target);
        assert_eq!(reopened.poster("cover").unwrap().unwrap(), image);
        let loaded = reopened.restore(&feed).unwrap();
        assert_eq!(loaded.last, Some(1234));
        assert_eq!(loaded.items[0].url, record.url);
        let conn = Connection::open(&snapshot).unwrap();
        conn.execute_batch("CREATE VIEW unwanted AS SELECT 1")
            .unwrap();
        assert!(Archive::validate_snapshot(&snapshot, Some(&[23; 32])).is_err());
        conn.execute_batch("DROP VIEW unwanted; UPDATE entries SET payload=x'01'")
            .unwrap();
        assert!(Archive::validate_snapshot(&snapshot, Some(&[23; 32])).is_err());
    }
    fn source() -> Feed {
        Feed {
            label: "样例".into(),
            url: "https://rss.m-team.cc/fixture?sign=SUBSCRIPTION_SECRET".into(),
            ..Default::default()
        }
    }
    fn item(f: &Feed, id: &str, title: &str) -> Item {
        let s = format!(
            r#"<rss><channel><item>
        <title>{title}</title><guid>{id}</guid>
        <category>Movie/HD</category><link>https://kp.m-team.cc/detail/12345</link>
        <enclosure length="12345678" url="https://example.org/download/{id}?key=DOWNLOAD_SECRET"/>
        <description><![CDATA[<img src="https://img.m-team.cc/cover.jpg"><br/>◎导演　示例导演]]></description>
        </item></channel></rss>"#
        );
        feed::parse(&s, f).unwrap().remove(0)
    }

    #[test]
    fn password_migration_keeps_data_and_rejects_replacement() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("v1.sqlite3");
        let old = Connection::open(&path).unwrap();
        old.execute_batch(SCHEMA).unwrap();
        old.execute("INSERT INTO posters VALUES('cover',x'0102',1)", [])
            .unwrap();
        drop(old);
        let db = Archive::at(&path).unwrap();
        assert_eq!(db.poster("cover").unwrap().unwrap(), [1, 2]);
        assert!(!db.adult_password_set().unwrap());
        assert!(db.set_adult_password("").is_err());
        assert!(db.verify_adult_password("any").is_err());
        let password = "  空 格·!🧩 ";
        db.set_adult_password(password).unwrap();
        drop(db);
        let db = Archive::at(&path).unwrap();
        assert!(db.adult_password_set().unwrap());
        assert!(db.set_adult_password("another").is_err());
        assert!(!db.verify_adult_password(password.trim()).unwrap());
        assert!(db.verify_adult_password(password).unwrap());
        drop(db);
        assert!(
            !fs::read(path)
                .unwrap()
                .windows(password.len())
                .any(|s| s == password.as_bytes())
        );
    }

    #[test]
    fn password_change_requires_current_password_and_relocks() {
        let dir = tempdir().unwrap();
        let db = Archive::at(&dir.path().join("db.sqlite3")).unwrap();
        assert!(db.change_password(None, "x").unwrap());
        assert!(!db.change_password(Some("y"), "new").unwrap());
        assert!(db.change_password(Some("x"), "new").unwrap());
        assert!(!db.verify_adult_password("x").unwrap());
        assert!(db.verify_adult_password("new").unwrap());
    }
    #[test]
    fn single_character_password_uses_fresh_random_salt() {
        let dir = tempdir().unwrap();
        let create = |file: &str| {
            let db = Archive::at(&dir.path().join(file)).unwrap();
            db.set_adult_password("7").unwrap();
            assert!(db.verify_adult_password("7").unwrap());
            let conn = db.db().unwrap();
            conn.query_row("SELECT verifier FROM adult_password", [], |r| {
                r.get::<_, [u8; 32]>(0)
            })
            .unwrap()
        };
        assert_ne!(create("one.sqlite3"), create("two.sqlite3"));
    }

    #[test]
    fn sparse_refresh_does_not_move_restricted_posters_into_all() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("db.sqlite3");
        let db = test_db(&path);
        let f = source();
        let mut marked = item(&f, "a", "Example");
        marked.kind = ADULT.into();
        let key = marked.meta.poster_key.clone();
        db.merge(&f, vec![marked], 1).unwrap();
        let mut sparse = item(&f, "a", "Changed");
        sparse.meta = Default::default();
        let updated = db.merge(&f, vec![sparse.clone()], 2).unwrap();
        assert_eq!(updated.changed[0].kind, ADULT);
        assert_eq!(updated.changed[0].meta.poster_key, key);
        assert!(db.merge(&f, vec![sparse], 3).unwrap().changed.is_empty());
        drop(db);
        assert_eq!(test_db(&path).restore(&f).unwrap().items[0].kind, ADULT);
    }

    #[test]
    fn overlapping_windows_and_empty_feed_survive_restart() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("db.sqlite3");
        let f = source();
        let a = item(&f, "a", "FIRST_EXAMPLE");
        let b = item(&f, "b", "OLD");
        let updated = item(&f, "b", "EDITED");
        let c = item(&f, "c", "NEW");
        {
            let db = test_db(&path);
            let delta = db.merge(&f, vec![a.clone(), b.clone()], 100).unwrap();
            assert_eq!(delta.inserted.len(), 2);
            let delta = db.merge(&f, vec![updated.clone(), c.clone()], 110).unwrap();
            assert_eq!(delta.inserted, HashSet::from([c.id.clone()]));
            assert_eq!(delta.changed.len(), 2);
            let repeat = db.merge(&f, vec![updated.clone(), c], 120).unwrap();
            assert!(repeat.inserted.is_empty() && repeat.changed.is_empty());
            db.merge(&f, vec![], 130).unwrap();
            let times: (i64, i64) = db
                .db()
                .unwrap()
                .query_row(
                    "SELECT first_seen,changed_at FROM entries WHERE id=?",
                    [&b.id],
                    |r| Ok((r.get(0)?, r.get(1)?)),
                )
                .unwrap();
            assert_eq!(times, (100, 110));
            for entry in fs::read_dir(dir.path()).unwrap() {
                let bytes = fs::read(entry.unwrap().path()).unwrap();
                for secret in [
                    "SUBSCRIPTION_SECRET",
                    "DOWNLOAD_SECRET",
                    "FIRST_EXAMPLE",
                    "img.m-team.cc",
                ] {
                    assert!(!bytes.windows(secret.len()).any(|w| w == secret.as_bytes()));
                }
            }
        }
        let db = test_db(&path);
        let local = db.restore(&f).unwrap();
        assert_eq!(local.last, Some(130));
        assert!(local.dates.contains(&(b.id.clone(), (100, 110))));
        assert!(local.dates.contains(&(a.id.clone(), (100, 100))));
        assert_eq!(local.items.len(), 3);
        let edited = local.items.iter().find(|i| i.id == b.id).unwrap();
        assert_eq!(edited.title, updated.title);
        let old = local.items.iter().find(|i| i.id == a.id).unwrap();
        assert_eq!(old.url, a.url);
        assert_eq!(old.meta.director, "示例导演");
        assert_eq!(old.meta.detail, "https://kp.m-team.cc/detail/12345");
        assert_eq!(old.meta.poster, "https://img.m-team.cc/cover.jpg");
        assert!(old.meta.station_image);
    }
    #[test]
    fn archive_namespace_survives_rename_without_mixing_addresses() {
        let dir = tempdir().unwrap();
        let db = test_db(&dir.path().join("db.sqlite3"));
        let mut f = source();
        db.identify(&mut f, false).unwrap();
        let a = item(&f, "same", "Original");
        db.merge(&f, vec![a.clone()], 100).unwrap();
        f.label = "改名".into();
        db.identify(&mut f, true).unwrap();
        assert_eq!(item(&f, "same", "Original").id, a.id);
        assert_eq!(db.restore(&f).unwrap().items[0].source, "改名");
        let mut other = source();
        other.url.push_str("&category=another");
        db.identify(&mut other, true).unwrap();
        assert!(db.restore(&other).unwrap().items.is_empty());
        let b = item(&other, "same", "Other");
        assert_ne!(b.id, a.id);
        db.merge(&other, vec![b], 120).unwrap();
        assert_eq!(db.restore(&f).unwrap().items[0].title, "Original");
    }

    #[test]
    fn renewed_signatures_and_sparse_updates_preserve_history() {
        let dir = tempdir().unwrap();
        let db = test_db(&dir.path().join("db.sqlite3"));
        let mut f = source();
        f.url = "https://rss.m-team.cc/api/rss/fetch?uid=1&t=1&sign=old&type=movies".into();
        db.identify(&mut f, true).unwrap();
        let first = item(&f, "1", "Original");
        db.merge(&f, vec![first.clone()], 1).unwrap();
        f.url = "https://rss.m-team.cc/api/rss/fetch?sign=renewed&uid=1&type=movies&t=2".into();
        db.identify(&mut f, true).unwrap();
        let mut updated = item(&f, "1", "Updated");
        let m = Arc::make_mut(&mut updated.meta);
        m.poster.clear();
        m.poster_key.clear();
        updated.url = Some("https://example.org/download/renewed".into());
        let delta = db.merge(&f, vec![updated.clone()], 2).unwrap();
        assert!(delta.inserted.is_empty());
        let local = db.restore(&f).unwrap().items;
        assert_eq!(local.len(), 1);
        assert_eq!(local[0].meta.poster_key, first.meta.poster_key);
        assert_eq!(local[0].url, updated.url);
        f.url = f.url.replace("uid=1", "uid=2");
        assert!(db.restore(&f).unwrap().items.is_empty());
    }
    #[test]
    fn gallery_is_private_and_survives_partial_refreshes() {
        let dir = tempdir().unwrap();
        let db = test_db(&dir.path().join("gallery.sqlite3"));
        let f = source();
        let bare = item(&f, "test", "Sample");
        let old = Record::encode(&bare).unwrap();
        assert!(!String::from_utf8_lossy(&old).contains("gallery"));
        assert!(
            Record::decode(&old, &f.label)
                .unwrap()
                .meta
                .gallery
                .is_empty()
        );
        let mut full = bare.clone();
        let url = "https://img.m-team.cc/forest.jpg";
        Arc::make_mut(&mut full.meta).gallery.push(url.into());
        assert!(!serde_json::to_string(&full).unwrap().contains(url));
        db.merge(&f, vec![full], 10).unwrap();
        assert!(
            db.merge(&f, vec![bare.clone()], 20)
                .unwrap()
                .changed
                .is_empty()
        );
        assert_eq!(db.restore(&f).unwrap().items[0].meta.gallery, [url]);
        let mut changed = bare;
        let meta = Arc::make_mut(&mut changed.meta);
        meta.poster = "https://img.m-team.cc/sea.jpg".into();
        meta.poster_key = covers::key(&meta.poster);
        db.merge(&f, vec![changed], 30).unwrap();
        assert!(db.restore(&f).unwrap().items[0].meta.gallery.is_empty());
    }

    #[test]
    fn failed_batch_rolls_back_rows_and_timestamp() {
        let dir = tempdir().unwrap();
        let db = test_db(&dir.path().join("db.sqlite3"));
        let f = source();
        db.merge(&f, vec![item(&f, "1", "Keep")], 10).unwrap();
        assert!(
            db.merge(
                &f,
                vec![item(&f, "2", "discard"), feed::samples().remove(0)],
                20
            )
            .is_err()
        );
        let snapshot = db.restore(&f).unwrap();
        assert_eq!(snapshot.last, Some(10));
        assert_eq!(snapshot.items.len(), 1);
    }

    #[test]
    fn one_poster_is_shared_and_decoded_offline_after_reopen() {
        let dir = tempdir().unwrap();
        let path = dir.path().join("offline.sqlite3");
        let f = source();
        let items = vec![item(&f, "one", "A"), item(&f, "two", "B")];
        let key = items[0].meta.poster_key.clone();
        let mut jpeg = Vec::new();
        let sample = image::RgbImage::from_pixel(90, 120, image::Rgb([32, 100, 161]));
        image::codecs::jpeg::JpegEncoder::new(&mut jpeg)
            .encode_image(&sample)
            .unwrap();
        {
            let db = test_db(&path);
            db.merge(&f, items, 1).unwrap();
            db.store_poster(&key, &jpeg).unwrap();
            db.store_poster(&key, &jpeg).unwrap();
            assert_eq!(db.poster_keys().unwrap().len(), 1);
        }
        let db = test_db(&path);
        for i in db.restore(&f).unwrap().items {
            let poster = covers::read(&db, &i.meta.poster_key, "", false)
                .unwrap()
                .unwrap();
            assert_eq!(poster.size(0).width.0, 90);
            assert_eq!(poster.size(0).height.0, 120);
        }
    }
    #[test]
    fn damaged_archive_does_not_silently_drop_items() {
        let dir = tempdir().unwrap();
        let db = test_db(&dir.path().join("db.sqlite3"));
        let f = source();
        db.merge(&f, vec![item(&f, "1", "Example")], 10).unwrap();
        db.db()
            .unwrap()
            .execute("UPDATE entries SET payload=x'000102'", [])
            .unwrap();
        assert!(db.restore(&f).is_err());
    }
}
