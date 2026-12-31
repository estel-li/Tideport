//! Hash the original bencoded info dictionary. Re-encoding can change the hash.
use anyhow::{Result, anyhow, bail, ensure};
use sha1::{Digest, Sha1};
use sha2::Sha256;

struct Reader<'a>(&'a [u8]);
impl<'a> Reader<'a> {
    fn pop(&mut self) -> Result<u8> {
        let (&c, r) = self.0.split_first().ok_or_else(|| anyhow!("种子不完整"))?;
        self.0 = r;
        Ok(c)
    }
    fn number(&mut self, delimiter: u8) -> Result<i64> {
        let mut n = vec![];
        loop {
            let c = self.pop()?;
            if c == delimiter {
                break;
            }
            ensure!(n.len() < 20, "种子数值异常");
            n.push(c);
        }
        std::str::from_utf8(&n)
            .ok()
            .and_then(|s| s.parse().ok())
            .ok_or_else(|| anyhow!("种子数值无效"))
    }
    fn string(&mut self) -> Result<&'a [u8]> {
        let len = self.number(b':')?;
        ensure!(len >= 0 && len as usize <= self.0.len(), "种子内容不完整");
        let (s, tail) = self.0.split_at(len as usize);
        self.0 = tail;
        Ok(s)
    }
    fn skip(&mut self, depth: usize) -> Result<()> {
        ensure!(depth < 64, "种子层级异常");
        match self.0.first() {
            Some(b'i') => {
                self.pop()?;
                self.number(b'e')?;
            }
            Some(b'l' | b'd') => {
                let dict = self.pop()? == b'd';
                while self.0.first() != Some(&b'e') {
                    if dict {
                        self.string()?;
                    }
                    self.skip(depth + 1)?;
                }
                self.pop()?;
            }
            Some(b'0'..=b'9') => {
                self.string()?;
            }
            _ => bail!("种子格式错误"),
        }
        Ok(())
    }
    fn length(&mut self) -> Result<u64> {
        ensure!(self.pop()? == b'i', "种子文件大小无效");
        u64::try_from(self.number(b'e')?).map_err(|_| anyhow!("种子文件大小无效"))
    }
    // A v2 tree uses an empty key for the file attributes dictionary.
    fn tree_size(&mut self, depth: usize, attributes: bool) -> Result<u64> {
        ensure!(depth < 64 && self.pop()? == b'd', "种子文件列表无效");
        let mut total = 0u64;
        while self.0.first() != Some(&b'e') {
            let key = self.string()?;
            let size = if !attributes {
                self.tree_size(depth + 1, key.is_empty())?
            } else if key == b"length" {
                self.length()?
            } else {
                self.skip(depth + 1)?;
                continue;
            };
            total = total
                .checked_add(size)
                .ok_or_else(|| anyhow!("种子文件大小异常"))?;
        }
        self.pop()?;
        Ok(total)
    }
    fn files_size(&mut self) -> Result<u64> {
        ensure!(self.pop()? == b'l', "种子文件列表无效");
        let mut total = 0u64;
        while self.0.first() != Some(&b'e') {
            total = total
                .checked_add(self.tree_size(2, true)?)
                .ok_or_else(|| anyhow!("种子文件大小异常"))?;
        }
        self.pop()?;
        Ok(total)
    }
}

pub fn hashes(data: &[u8]) -> Result<Vec<String>> {
    inspect(data).map(|(hashes, _)| hashes)
}

pub fn inspect(data: &[u8]) -> Result<(Vec<String>, u64)> {
    let mut r = Reader(data);
    ensure!(r.pop()? == b'd', "未取得种子文件，链接可能已失效或需要登录");
    let mut hashes = vec![];
    let mut size = 0;
    while r.0.first() != Some(&b'e') {
        if r.string()? != b"info" {
            r.skip(0)?;
            continue;
        }
        let start = r.0;
        ensure!(
            hashes.is_empty() && r.pop()? == b'd',
            "种子缺少有效的元数据"
        );
        let (mut name, mut v1, mut v2) = (false, false, false);
        while r.0.first() != Some(&b'e') {
            match r.string()? {
                b"length" => {
                    size = size.max(r.length()?);
                    continue;
                }
                b"files" => {
                    size = size.max(r.files_size()?);
                    continue;
                }
                b"file tree" => {
                    // Hybrid torrents describe the same payload in both formats.
                    size = size.max(r.tree_size(1, false)?);
                    continue;
                }
                b"name" => name = true,
                b"pieces" => v1 = true,
                b"meta version" => v2 = r.0.starts_with(b"i2e"),
                _ => {}
            }
            r.skip(1)?;
        }
        r.pop()?;
        ensure!(name && (v1 || v2), "种子元数据不完整");
        let info = &start[..start.len() - r.0.len()];
        if v1 {
            hashes.push(format!("{:x}", Sha1::digest(info)))
        }
        if v2 {
            let hash = format!("{:x}", Sha256::digest(info));
            hashes.push(hash[..40].to_string());
            hashes.push(hash);
        }
    }
    ensure!(r.0 == b"e" && !hashes.is_empty(), "种子不完整");
    Ok((hashes, size))
}

#[test]
fn payload_sizes_are_taken_from_bencoded_files() {
    for (contents, expected) in [
        ("6:lengthi123e", 123),
        ("5:filesld6:lengthi15eed6:lengthi27eee", 42),
        ("9:file treed1:ad0:d6:lengthi42eeee12:meta versioni2e", 42),
        (
            "9:file treed1:ad0:d6:lengthi42eeee5:filesld6:lengthi42eee",
            42,
        ),
    ] {
        let binary = format!("d4:infod{contents}4:name1:a6:pieces0:ee");
        assert_eq!(inspect(binary.as_bytes()).unwrap().1, expected);
    }
    assert!(inspect(b"d4:infod6:lengthi-1e4:name1:a6:pieces0:ee").is_err());
}

#[test]
fn rejects_html_and_truncation() {
    assert!(hashes(b"<html>login</html>").is_err());
    assert!(hashes(b"d4:infod4:name3:fooe").is_err());
    let exact = b"d4:name3:foo6:pieces20:00000000000000000000e";
    let data = [&b"d4:info"[..], exact, b"e"].concat();
    assert_eq!(
        hashes(&data).unwrap(),
        vec![format!("{:x}", Sha1::digest(exact))]
    );
}
