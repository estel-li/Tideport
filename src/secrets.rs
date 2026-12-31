//! Keep the existing macOS Keychain identifiers. On Windows store DPAPI
//! ciphertext in the user's local application-data directory.
use anyhow::Result;

#[derive(Clone, Copy)]
pub enum Secret {
    Connections,
    Archive,
}

#[cfg(target_os = "macos")]
mod platform {
    use super::*;
    use anyhow::Context;
    use security_framework::passwords::{
        delete_generic_password, get_generic_password, set_generic_password,
    };

    impl Secret {
        fn key(self) -> (&'static str, &'static str) {
            match self {
                Self::Connections => ("app.tideport.desktop", "connections"),
                Self::Archive => ("app.tideport.desktop.archive", "archive-v1"),
            }
        }
        pub fn read(self) -> Result<Option<Vec<u8>>> {
            let (service, account) = self.key();
            match get_generic_password(service, account) {
                Ok(bytes) => Ok(Some(bytes)),
                Err(e) if e.code() == -25300 => Ok(None),
                Err(_) => anyhow::bail!("无法读取 macOS 钥匙串，请允许访问后重试"),
            }
        }
        pub fn write(self, data: &[u8]) -> Result<()> {
            let (service, account) = self.key();
            set_generic_password(service, account, data).context("无法写入 macOS 钥匙串")
        }
        pub fn remove(self) -> Result<()> {
            let (service, account) = self.key();
            match delete_generic_password(service, account) {
                Err(e) if e.code() != -25300 => anyhow::bail!("无法移除钥匙串记录"),
                _ => Ok(()),
            }
        }
    }
}

#[cfg(windows)]
mod platform {
    use super::*;
    use anyhow::{Context, ensure};
    use std::{
        fs,
        path::PathBuf,
        ptr::{null, null_mut},
    };
    use windows_sys::Win32::{
        Foundation::LocalFree,
        Security::Cryptography::{
            CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
        },
    };

    fn dpapi(data: &[u8], protect: bool) -> Result<Vec<u8>> {
        ensure!(!data.is_empty(), "凭据数据为空");
        let input = CRYPT_INTEGER_BLOB {
            cbData: data.len().try_into()?,
            pbData: data.as_ptr().cast_mut(),
        };
        let mut output = CRYPT_INTEGER_BLOB::default();
        // SAFETY: DPAPI treats input as read-only, valid throughout the call.
        // Output is allocated by DPAPI and released once after copying it.
        unsafe {
            let ok = if protect {
                CryptProtectData(
                    &input,
                    null(),
                    null(),
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            } else {
                CryptUnprotectData(
                    &input,
                    null_mut(),
                    null(),
                    null(),
                    null(),
                    CRYPTPROTECT_UI_FORBIDDEN,
                    &mut output,
                )
            };
            if ok == 0 {
                return Err(std::io::Error::last_os_error()).context("Windows 无法访问加密凭据");
            }
            ensure!(!output.pbData.is_null(), "Windows 未返回凭据数据");
            let result = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
            LocalFree(output.pbData.cast());
            Ok(result)
        }
    }
    impl Secret {
        fn path(self) -> Result<PathBuf> {
            Ok(crate::store::data_dir()?.join(match self {
                Self::Connections => "connections.dpapi",
                Self::Archive => "archive-key.dpapi",
            }))
        }
        pub fn read(self) -> Result<Option<Vec<u8>>> {
            match fs::read(self.path()?) {
                Ok(bytes) => Ok(Some(dpapi(&bytes, false)?)),
                Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
                Err(e) => Err(e.into()),
            }
        }
        pub fn write(self, data: &[u8]) -> Result<()> {
            crate::store::write_private(&self.path()?, &dpapi(data, true)?)
        }
        pub fn remove(self) -> Result<()> {
            match fs::remove_file(self.path()?) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => Err(e.into()),
                _ => Ok(()),
            }
        }
    }

    #[test]
    fn dpapi_protects_binary_keys_and_long_profiles() {
        for sample in [vec![0u8; 32], "测试".repeat(1024).into_bytes()] {
            let ciphertext = dpapi(&sample, true).unwrap();
            assert_ne!(ciphertext, sample);
            assert_eq!(dpapi(&ciphertext, false).unwrap(), sample);
        }
    }
}
