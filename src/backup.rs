//! Portable backups. No archive-provided paths are ever opened or extracted.
//! V1: magic, salt, then five ordered sections (four small profile files and
//! a SQLite online backup). Each section starts with an authenticated u64
//! length, followed by authenticated 1 MiB chunks. All integers are big endian.
use crate::{
    app::{Desk, background},
    archive::Archive,
    rules::validate_rules,
    secrets::Secret,
    store::{self, Library, Settings},
};
use anyhow::{Context as _, Result, anyhow, bail, ensure};
use gpui::{Context, PathPromptOptions, PromptButton, PromptLevel, SharedString, Window};
use ring::{
    aead::{AES_256_GCM, Aad, BoundKey, Nonce, NonceSequence, OpeningKey, SealingKey, UnboundKey},
    pbkdf2::{PBKDF2_HMAC_SHA256, derive},
    rand::{SecureRandom, SystemRandom},
};
use std::{
    fs::{self, File},
    io::{ErrorKind, Read, Write},
    num::NonZeroU32,
    path::{Path, PathBuf},
};
use tempfile::{NamedTempFile, TempDir};

const MAGIC: &[u8; 8] = b"TIDEBK01";
const CHUNK: usize = 1 << 20;
const MAX_DB: u64 = 1 << 40;
const ROUNDS: NonZeroU32 = NonZeroU32::new(600_000).unwrap();

// A new random salt derives an independent key for every exported file.
// Each record (including the lengths) consumes exactly one sequence number.
struct Counter(u64);
impl NonceSequence for Counter {
    fn advance(&mut self) -> Result<Nonce, ring::error::Unspecified> {
        let mut bytes = [0; 12];
        bytes[4..].copy_from_slice(&self.0.to_be_bytes());
        self.0 = self.0.checked_add(1).ok_or(ring::error::Unspecified)?;
        Ok(Nonce::assume_unique_for_key(bytes))
    }
}

fn derive_key(password: &str, salt: &[u8; 32]) -> Result<UnboundKey> {
    ensure!(!password.trim().is_empty(), "请填写备份密码");
    let mut bytes = [0; 32];
    derive(
        PBKDF2_HMAC_SHA256,
        ROUNDS,
        salt,
        password.as_bytes(),
        &mut bytes,
    );
    let key = UnboundKey::new(&AES_256_GCM, &bytes);
    bytes.fill(0);
    key.map_err(|_| anyhow!("无法初始化备份密钥"))
}

fn seal_section(
    key: &mut SealingKey<Counter>,
    output: &mut impl Write,
    mut input: impl Read,
    mut len: u64,
) -> Result<()> {
    let mut buf = Vec::with_capacity(CHUNK + AES_256_GCM.tag_len());
    buf.extend_from_slice(&len.to_be_bytes());
    loop {
        key.seal_in_place_append_tag(Aad::from(MAGIC), &mut buf)
            .map_err(|_| anyhow!("无法加密备份"))?;
        output.write_all(&buf)?;
        if len == 0 {
            return Ok(());
        }
        let n = len.min(CHUNK as u64) as usize;
        buf.resize(n, 0);
        input.read_exact(&mut buf)?;
        len -= n as u64;
    }
}

fn open_section(
    key: &mut OpeningKey<Counter>,
    input: &mut impl Read,
    mut output: impl Write,
    limit: u64,
) -> Result<()> {
    let mut buf = Vec::with_capacity(CHUNK + AES_256_GCM.tag_len());
    let mut remaining = None;
    loop {
        let len = remaining.map_or(8, |n: u64| n.min(CHUNK as u64) as usize);
        buf.resize(len + AES_256_GCM.tag_len(), 0);
        input.read_exact(&mut buf)?;
        let plain = key
            .open_in_place(Aad::from(MAGIC), &mut buf)
            .map_err(|_| anyhow!("密码错误或备份损坏"))?;
        let left = match remaining {
            None => {
                let size = u64::from_be_bytes(plain.try_into()?);
                ensure!(size <= limit, "备份内容超出大小限制");
                size
            }
            Some(n) => {
                output.write_all(plain)?;
                n - len as u64
            }
        };
        if left == 0 {
            return Ok(());
        }
        remaining = Some(left);
    }
}

// The on-disk order and limits are part of the V1 format. Missing files
// are represented as zero-length sections and are removed during import.
#[derive(Clone, Copy)]
enum Part {
    Library,
    Rules,
    Connections,
    ArchiveKey,
}
const PARTS: [Part; 4] = [
    Part::Library,
    Part::Rules,
    Part::Connections,
    Part::ArchiveKey,
];

impl Part {
    fn limit(self) -> u64 {
        match self {
            Self::Library | Self::Rules => 128 << 20,
            Self::Connections => 16 << 20,
            Self::ArchiveKey => 32,
        }
    }
    fn filename(self) -> Option<&'static str> {
        match self {
            Self::Library => Some("library.json"),
            Self::Rules => Some("rules.json"),
            _ => None,
        }
    }
}

// Keep test profiles completely independent of Keychain/DPAPI.
trait Vault {
    fn get(&self, secret: Secret) -> Result<Option<Vec<u8>>>;
    fn set(&self, secret: Secret, bytes: &[u8]) -> Result<()>;
}
struct SystemVault;
impl Vault for SystemVault {
    fn get(&self, secret: Secret) -> Result<Option<Vec<u8>>> {
        secret.read()
    }
    fn set(&self, secret: Secret, bytes: &[u8]) -> Result<()> {
        if bytes.is_empty() {
            secret.remove()
        } else {
            secret.write(bytes)
        }
    }
}

struct Snapshot {
    parts: [Vec<u8>; 4],
    sqlite: PathBuf,
}

impl Snapshot {
    fn validate(&self) -> Result<()> {
        let [library, rules, settings, key] = &self.parts;
        for (part, bytes) in PARTS.into_iter().zip(&self.parts) {
            ensure!(bytes.len() as u64 <= part.limit(), "备份内容超出大小限制");
        }
        if !library.is_empty() {
            let library: Library = serde_json::from_slice(library)?;
            ensure!(library.prefs.limit_gb <= u64::MAX >> 30, "资源偏好无效");
        }
        ensure!(rules.is_empty() || validate_rules(rules), "心愿单格式无效");
        if !settings.is_empty() {
            serde_json::from_slice::<Settings>(settings)?;
        }
        ensure!(
            (1..=MAX_DB).contains(&fs::metadata(&self.sqlite)?.len()),
            "归档大小无效"
        );
        Archive::validate_snapshot(&self.sqlite, (!key.is_empty()).then_some(key.as_slice()))
    }

    fn export(&self, path: &Path, password: &str) -> Result<()> {
        ensure!(!path.try_exists()?, "目标文件已存在，请另选文件名");
        let mut output = NamedTempFile::new_in(path.parent().context("无效的保存位置")?)?;
        let mut salt = [0; 32];
        SystemRandom::new()
            .fill(&mut salt)
            .map_err(|_| anyhow!("无法生成随机盐"))?;
        let mut key = SealingKey::new(derive_key(password, &salt)?, Counter(0));
        output.write_all(MAGIC)?;
        output.write_all(&salt)?;
        for bytes in &self.parts {
            seal_section(&mut key, &mut output, bytes.as_slice(), bytes.len() as u64)?;
        }
        let db = File::open(&self.sqlite)?;
        let len = db.metadata()?.len();
        seal_section(&mut key, &mut output, db, len)?;
        output.as_file().sync_all()?;
        output.persist_noclobber(path)?;
        Ok(())
    }

    fn import(path: &Path, password: &str, sqlite: PathBuf) -> Result<Self> {
        let mut input = File::open(path)?;
        ensure!(input.metadata()?.is_file(), "请选择备份文件");
        let mut magic = [0; 8];
        input.read_exact(&mut magic)?;
        ensure!(magic == *MAGIC, "备份格式不支持");
        let mut salt = [0; 32];
        input.read_exact(&mut salt)?;
        let mut key = OpeningKey::new(derive_key(password, &salt)?, Counter(0));
        let mut parts: [Vec<u8>; 4] = Default::default();
        for (part, buf) in PARTS.into_iter().zip(&mut parts) {
            open_section(&mut key, &mut input, buf, part.limit())?;
        }
        let output = store::private_file(&sqlite, true)?;
        open_section(&mut key, &mut input, output, MAX_DB)?;
        ensure!(input.read(&mut [0])? == 0, "备份尾部有多余数据");
        let snapshot = Self { parts, sqlite };
        snapshot.validate()?;
        Ok(snapshot)
    }
}

struct Profile<'a> {
    root: &'a Path,
    db: &'a Archive,
    vault: &'a dyn Vault,
}

impl Profile<'_> {
    fn capture(&self, sqlite: PathBuf) -> Result<Snapshot> {
        let mut parts: [Vec<u8>; 4] = Default::default();
        for (part, buf) in PARTS.into_iter().zip(&mut parts) {
            let data = match part {
                Part::Connections => self.vault.get(Secret::Connections)?,
                Part::ArchiveKey => self.vault.get(Secret::Archive)?,
                Part::Library | Part::Rules => {
                    let path = self.root.join(part.filename().unwrap());
                    match File::open(path) {
                        Ok(f) => {
                            let mut bytes = Vec::new();
                            f.take(part.limit() + 1).read_to_end(&mut bytes)?;
                            Some(bytes)
                        }
                        Err(e) if e.kind() == ErrorKind::NotFound => None,
                        Err(e) => return Err(e.into()),
                    }
                }
            };
            if let Some(data) = data {
                ensure!(!data.is_empty(), "本机资料不完整");
                *buf = data;
            }
        }
        store::private_file(&sqlite, true)?;
        self.db.snapshot_to(&sqlite)?;
        let snapshot = Snapshot { parts, sqlite };
        snapshot.validate()?;
        Ok(snapshot)
    }

    fn replace(&self, part: Part, data: &[u8]) -> Result<()> {
        match part {
            Part::ArchiveKey => self.vault.set(Secret::Archive, data),
            Part::Connections => self.vault.set(Secret::Connections, data),
            Part::Library | Part::Rules => {
                let path = self.root.join(part.filename().unwrap());
                if !data.is_empty() {
                    return store::write_private(&path, data);
                }
                match fs::remove_file(path) {
                    Ok(()) => Ok(()),
                    Err(e) if e.kind() == ErrorKind::NotFound => Ok(()),
                    Err(e) => Err(e.into()),
                }
            }
        }
    }

    fn install(&self, new: &Snapshot, old: &Snapshot) -> Result<()> {
        // Every individual replace is atomic. Commit SQLite last: it is
        // transactional and no further fallible writes follow it.
        let mut changed = Vec::new();
        let result = (|| -> Result<()> {
            for (i, part) in PARTS.into_iter().enumerate() {
                if new.parts[i] != old.parts[i] {
                    self.replace(part, &new.parts[i])?;
                    changed.push((i, part));
                }
            }
            self.db.install_snapshot(&new.sqlite)
        })();
        if result.is_err() {
            let mut recovered = true;
            for (i, part) in changed.into_iter().rev() {
                recovered &= self.replace(part, &old.parts[i]).is_ok();
            }
            ensure!(
                recovered,
                "回退未完成，请退出并使用数据目录 backups 中的回退副本"
            );
            bail!("恢复失败，已回退至原资料。请检查凭据权限和可用空间");
        }
        Ok(())
    }

    fn run(&self, path: &Path, import: bool, password: &str) -> Result<()> {
        let work = staging().context("无法创建临时目录")?;
        if !import && path.try_exists().unwrap_or(true) {
            bail!("无法写入或文件已存在，请另选文件名");
        }
        // Authenticate the entire input before reading or modifying the live profile.
        let incoming = if import {
            Some(
                Snapshot::import(path, password, work.path().join("incoming.sqlite3"))
                    .context("无法验证备份，请检查密码、文件版本和可用空间")?,
            )
        } else {
            None
        };
        let current = self
            .capture(work.path().join("current.sqlite3"))
            .context("无法备份本机资料，请检查归档、凭据权限和可用空间")?;
        if let Some(incoming) = incoming {
            let folder = self.root.join("backups");
            fs::create_dir_all(&folder).context("无法创建回退目录，未更改资料")?;
            let name = chrono::Local::now()
                .format("Tideport-before-restore-%Y%m%d-%H%M%S-%f.tideport")
                .to_string();
            current
                .export(&folder.join(name), password)
                .context("无法创建回退副本，未更改资料")?;
            self.install(&incoming, &current)
        } else {
            current
                .export(path, password)
                .context("无法导出，请检查写入权限、文件名和可用空间")
        }
    }
}

fn staging() -> Result<TempDir> {
    let mut builder = tempfile::Builder::new();
    builder.prefix("tideport-");
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        builder.permissions(fs::Permissions::from_mode(0o700));
    }
    Ok(builder.tempdir()?)
}

impl Desk {
    pub fn backup_dialog(
        &mut self,
        import: bool,
        values: &[SharedString],
        w: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let password = values.first().map(ToString::to_string).unwrap_or_default();
        if password.trim().is_empty() {
            self.error = Some("请输入备份密码".into());
            return;
        }
        if !import && values.get(1).map(AsRef::as_ref) != Some(password.as_str()) {
            self.error = Some("两次输入的备份密码不一致".into());
            return;
        }
        if self.schedule.active() || self.restoring || self.media.busy || self.archive.is_none() {
            self.error = Some("资料正在同步，请在同步结束后重试".into());
            return;
        }
        self.start();
        self.desktop.restoring_backup = true;
        self.desktop.backup_message = None;
        cx.notify();
        if import {
            let picker = cx.prompt_for_paths(PathPromptOptions {
                files: true,
                directories: false,
                multiple: false,
                prompt: Some("选择加密备份".into()),
            });
            cx.spawn_in(w, async move |this,cx| {
                let path=match picker.await {
                    Ok(Ok(Some(mut files)))=>files.pop(),
                    Ok(Ok(None))=>None,
                    _=>{
                        let _=this.update(cx,|app,cx|app.cancel_backup(true,cx));
                        return;
                    }
                };
                let Some(path)=path else {
                    let _=this.update(cx,|app,cx|app.cancel_backup(false,cx));
                    return;
                };
                let detail=format!("仅恢复自己信任的备份「{}」。当前订阅、连接、归档、规则和设置会被替换。汐港将在数据目录 backups 下保留使用相同密码的回退副本，恢复后退出。",path.file_name().unwrap_or_default().to_string_lossy());
                let Ok(answer)=this.update_in(cx,|_,w,cx|w.prompt(
                    PromptLevel::Warning, "替换本机资料并退出汐港？",Some(&detail),
                    &[PromptButton::cancel("取消"),PromptButton::new("确认替换")],cx
                )) else {return};
                let confirmed=matches!(answer.await,Ok(1));
                let _=this.update(cx, |app,cx|{
                    if confirmed {app.run_backup(true,path,password,cx)} else {app.cancel_backup(false,cx)}
                });
            }).detach();
        } else {
            let filename = chrono::Local::now()
                .format("Tideport-%Y%m%d-%H%M%S.tideport")
                .to_string();
            let folder = directories::UserDirs::new()
                .map(|u| u.document_dir().unwrap_or(u.home_dir()).to_owned())
                .unwrap_or_default();
            let picker = cx.prompt_for_new_path(&folder, Some(&filename));
            cx.spawn_in(w, async move |this, cx| {
                let result = picker.await;
                let _ = this.update(cx, |app, cx| match result {
                    Ok(Ok(Some(path))) => app.run_backup(false, path, password, cx),
                    Ok(Ok(None)) => app.cancel_backup(false, cx),
                    _ => app.cancel_backup(true, cx),
                });
            })
            .detach();
        }
    }

    fn cancel_backup(&mut self, failed: bool, cx: &mut Context<Self>) {
        self.busy = false;
        self.desktop.restoring_backup = false;
        if failed {
            self.error = Some("无法打开文件选择器，请重试".into());
        }
        cx.notify();
    }

    fn run_backup(
        &mut self,
        import: bool,
        path: PathBuf,
        password: String,
        cx: &mut Context<Self>,
    ) {
        let Some(db) = self.archive.clone() else {
            self.cancel_backup(false, cx);
            self.error = Some("本机归档不可用".into());
            return;
        };
        background(
            cx,
            move || {
                let root = store::data_dir()?;
                Profile {
                    root: &root,
                    db: &db,
                    vault: &SystemVault,
                }
                .run(&path, import, &password)
            },
            move |app, result, cx| {
                app.busy = false;
                app.desktop.restoring_backup = false;
                match result {
                    Ok(()) if import => cx.quit(),
                    Ok(()) => {
                        app.hide();
                        let message = "已导出加密备份，请妥善保管备份密码";
                        app.desktop.backup_message = Some(message.to_owned());
                        app.flash(message, false);
                    }
                    Err(error) => app.error = Some(error.to_string()),
                }
            },
        );
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::cell::{Cell, RefCell};

    #[derive(Default)]
    struct TestVault {
        connections: RefCell<Vec<u8>>,
        key: RefCell<Vec<u8>>,
        fail_key: Cell<bool>,
    }

    impl Vault for TestVault {
        fn get(&self, secret: Secret) -> Result<Option<Vec<u8>>> {
            let data = match secret {
                Secret::Connections => self.connections.borrow(),
                Secret::Archive => self.key.borrow(),
            };
            Ok((!data.is_empty()).then(|| data.clone()))
        }
        fn set(&self, secret: Secret, data: &[u8]) -> Result<()> {
            match secret {
                Secret::Connections => self.connections.replace(data.to_vec()),
                Secret::Archive => {
                    ensure!(!self.fail_key.get(), "simulated write failure");
                    self.key.replace(data.to_vec())
                }
            };
            Ok(())
        }
    }

    #[test]
    fn roundtrip_private_profile_and_recovery_copy() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let db = Archive::at(&root.join("archive.sqlite3")).unwrap();
        let vault = TestVault::default();
        let profile = Profile {
            root,
            db: &db,
            vault: &vault,
        };
        let path = root.join("profile.tideport");
        let password = "local test password";
        let rules = br#"{"rules":[{"query":"test show"}],"inbox":[]}"#;
        let library = br#"{"grid":true,"browsed":["oldid"],"history":[]}"#;
        let settings=br#"{"feeds":[],"qb":{"name":"NAS","base":"https://example.org","user":"test","pass":"PRIVATE_MARKER"}}"#;
        vault.set(Secret::Connections, settings).unwrap();
        vault.set(Secret::Archive, &[12; 32]).unwrap();
        fs::write(root.join("rules.json"), rules).unwrap();
        fs::write(root.join("library.json"), library).unwrap();
        db.store_poster("original", &vec![83; CHUNK + 3]).unwrap();
        profile.run(&path, false, password).unwrap();
        let encrypted = fs::read(&path).unwrap();
        for text in [
            "test show",
            "PRIVATE_MARKER",
            "SQLite format 3",
            "oldid",
            "local test password",
        ] {
            assert!(!encrypted.windows(text.len()).any(|b| b == text.as_bytes()));
        }
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            assert_eq!(fs::metadata(&path).unwrap().permissions().mode() & 0o077, 0);
        }
        assert!(profile.run(&path, false, password).is_err());
        assert_eq!(fs::read(&path).unwrap(), encrypted);
        let alternate = br#"{"grid":false}"#;
        fs::write(root.join("library.json"), alternate).unwrap();
        fs::remove_file(root.join("rules.json")).unwrap();
        vault.set(Secret::Connections, &[]).unwrap();
        vault.set(Secret::Archive, &[34; 32]).unwrap();
        db.store_poster("later", b"second poster").unwrap();
        assert!(profile.run(&path, true, "incorrect password").is_err());
        assert!(!root.join("backups").exists());
        assert_eq!(fs::read(root.join("library.json")).unwrap(), alternate);
        let mut damaged = encrypted.clone();
        *damaged.last_mut().unwrap() ^= 1;
        let damaged_path = root.join("damaged.tideport");
        fs::write(&damaged_path, damaged).unwrap();
        assert!(profile.run(&damaged_path, true, password).is_err());
        assert!(!root.join("backups").exists());
        profile.run(&path, true, password).unwrap();
        assert_eq!(fs::read(root.join("rules.json")).unwrap(), rules);
        assert_eq!(fs::read(root.join("library.json")).unwrap(), library);
        assert_eq!(vault.get(Secret::Connections).unwrap().unwrap(), settings);
        assert_eq!(vault.get(Secret::Archive).unwrap().unwrap(), [12; 32]);
        assert!(db.poster("later").unwrap().is_none());
        assert_eq!(db.poster("original").unwrap().unwrap().len(), CHUNK + 3);
        let rollback = fs::read_dir(root.join("backups"))
            .unwrap()
            .next()
            .unwrap()
            .unwrap()
            .path();
        let restored = Snapshot::import(&rollback, password, root.join("old.sqlite3")).unwrap();
        assert_eq!(restored.parts[0], alternate);
        assert!(restored.parts[1].is_empty() && restored.parts[2].is_empty());
        assert_eq!(restored.parts[3], [34; 32]);
        assert_eq!(
            Archive::at(&restored.sqlite)
                .unwrap()
                .poster("later")
                .unwrap()
                .unwrap(),
            b"second poster"
        );
    }

    #[test]
    fn failed_credential_switch_rolls_back_files_and_connections() {
        let dir = tempfile::tempdir().unwrap();
        let root = dir.path();
        let db = Archive::at(&root.join("archive.sqlite3")).unwrap();
        let vault = TestVault::default();
        let profile = Profile {
            root,
            db: &db,
            vault: &vault,
        };
        let old = profile.capture(root.join("old.sqlite3")).unwrap();
        let mut new = profile.capture(root.join("new.sqlite3")).unwrap();
        new.parts[0] = br#"{"grid":true}"#.to_vec();
        new.parts[1] = br#"{"rules":[],"inbox":[]}"#.to_vec();
        new.parts[2] = br#"{"feeds":[],"qb":null}"#.to_vec();
        new.parts[3] = vec![42; 32];
        new.validate().unwrap();
        vault.fail_key.set(true);
        assert!(profile.install(&new, &old).is_err());
        assert!(!root.join("library.json").exists() && !root.join("rules.json").exists());
        assert!(vault.get(Secret::Connections).unwrap().is_none());
        assert!(vault.get(Secret::Archive).unwrap().is_none());
        db.store_poster("ok", b"still writable").unwrap();
    }

    #[test]
    fn section_reader_requires_exact_lengths_and_sequence() {
        let input = vec![11; CHUNK * 2 + 1];
        let mut data = Vec::new();
        let key = || UnboundKey::new(&AES_256_GCM, &[3; 32]).unwrap();
        let mut seal = SealingKey::new(key(), Counter(0));
        seal_section(&mut seal, &mut data, &input[..], input.len() as u64).unwrap();
        let read = |mut bytes: &[u8], max: u64| {
            let mut open = OpeningKey::new(key(), Counter(0));
            open_section(&mut open, &mut bytes, std::io::sink(), max)
        };
        assert!(read(&data, MAX_DB).is_ok());
        assert!(read(&data, CHUNK as u64).is_err());
        assert!(read(&data[..data.len() - 1], MAX_DB).is_err());
        let body = &mut data[8 + AES_256_GCM.tag_len()..];
        let (first, rest) = body.split_at_mut(CHUNK + AES_256_GCM.tag_len());
        first.swap_with_slice(&mut rest[..first.len()]);
        assert!(read(&data, MAX_DB).is_err());
    }
}
