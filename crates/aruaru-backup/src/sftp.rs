//! SFTP-compatible backup destination (`BackupDestination::Sftp`) — closes
//! the second half of the "S3/SFTP destination not yet connected" gap
//! flagged in `CLAUDE.md`'s handoff notes (S3 was connected on 2026-07-12
//! in `s3.rs`; SFTP was explicitly scoped out of that pass and is
//! implemented here).
//!
//! **Design (2026-12-11)**: SSH/SFTP now uses the dependency-free,
//! synchronous [`rstd_ssh`](https://github.com/aon-co-jp/RStd) instead of
//! `russh` + `russh-sftp`. The public methods stay `async` and run the
//! blocking work in `tokio::task::spawn_blocking`. Key exchange prefers
//! mlkem768x25519-sha256 (post-quantum hybrid, the OpenSSH 10.0+ default)
//! and falls back to curve25519-sha256 with strict KEX (Terrapin).
//!
//! Each public method opens a fresh SSH connection, does its one
//! operation, and disconnects (a backup destination is touched a handful
//! of times per run, not a hot path).
//!
//! **Credentials**: the password is read from `SFTP_PASSWORD` at connect
//! time and never stored in config. Private keys must be unencrypted
//! (ssh-ed25519, or RSA 2048+ in PEM / openssh-key-v1); encrypted keys
//! (`SFTP_KEY_PASSPHRASE`) are not supported by rstd-ssh and fail with a
//! clear error.
//!
//! **Host keys (trust on first use)**: the old code accepted every host
//! key. Now the first key seen for `[host]:port` is recorded in
//! `SFTP_KNOWN_HOSTS` (default `.aruaru/sftp_known_hosts`, OpenSSH
//! format), and a different key later refuses the connection.

use std::path::PathBuf;
use std::sync::Arc;

use rstd_ssh::client::{self, Handle};
use rstd_ssh::sftp::SftpSession;

use crate::SftpAuth;

struct TofuHostKey {
    host: String,
    port: u16,
    path: PathBuf,
}

fn known_hosts_path() -> PathBuf {
    std::env::var_os("SFTP_KNOWN_HOSTS")
        .map(PathBuf::from)
        .unwrap_or_else(|| PathBuf::from(".aruaru").join("sftp_known_hosts"))
}

impl client::Handler for TofuHostKey {
    fn check_server_key(&mut self, key: &rstd_ssh::PublicKey) -> rstd_ssh::Result<bool> {
        let pattern = rstd_ssh::known_hosts::host_pattern(&self.host, self.port);
        let ours = key.to_openssh();
        let text = std::fs::read_to_string(&self.path).unwrap_or_default();
        let mut known = false;
        for line in text.lines() {
            let mut it = line.split_whitespace();
            if it.next() != Some(pattern.as_str()) {
                continue;
            }
            known = true;
            if it.take(2).collect::<Vec<_>>().join(" ") == ours {
                return Ok(true);
            }
        }
        if known {
            eprintln!("SFTP: host key for {pattern} changed; refusing ({})", self.path.display());
            return Ok(false);
        }
        if let Some(parent) = self.path.parent() {
            let _ = std::fs::create_dir_all(parent);
        }
        use std::io::Write;
        let _ = std::fs::OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.path)
            .and_then(|mut f| writeln!(f, "{pattern} {ours}"));
        eprintln!("SFTP: trusting new host key for {pattern}: {}", key.fingerprint());
        Ok(true)
    }
}

/// Everything needed to talk to one SFTP-compatible remote directory: the
/// connection target (host/port/username, from
/// [`crate::BackupDestination::Sftp`]), how to authenticate ([`SftpAuth`]),
/// and the remote root directory that every key is relative to.
pub struct SftpClient {
    host: String,
    port: u16,
    username: String,
    auth: SftpAuth,
    /// Remote root directory (from `BackupDestination::Sftp::path`),
    /// trailing slashes stripped so [`Self::full_path`] can join it with
    /// exactly one `/`.
    remote_dir: String,
}

impl SftpClient {
    /// Build a client for `host:port`, authenticating as `username` via
    /// `auth`, with every key relative to `remote_dir`. Unlike
    /// [`crate::s3::S3Client::new`], this doesn't touch the environment or
    /// validate anything up front -- there's nothing to validate locally
    /// (no URL parsing, no bucket-name shape) until an actual connection
    /// is attempted, which only happens in `put_object`/`get_object`/
    /// `list_objects`.
    pub fn new(host: &str, port: u16, username: &str, remote_dir: &str, auth: &SftpAuth) -> anyhow::Result<Self> {
        Ok(Self {
            host: host.to_string(),
            port,
            username: username.to_string(),
            auth: auth.clone(),
            remote_dir: remote_dir.trim_end_matches('/').to_string(),
        })
    }

    /// Join this client's remote root with `key` (e.g.
    /// `"<backup_id>/MANIFEST.json"`), producing an absolute-or-relative
    /// remote path exactly one `/` apart -- mirrors
    /// [`crate::s3::S3Client::full_key`].
    fn full_path(&self, key: &str) -> String {
        if self.remote_dir.is_empty() {
            key.to_string()
        } else {
            format!("{}/{}", self.remote_dir, key)
        }
    }

    /// Open a fresh SSH connection and authenticate (blocking).
    fn connect(&self) -> anyhow::Result<Handle> {
        let config = Arc::new(client::Config::default());
        let handler = TofuHostKey { host: self.host.clone(), port: self.port, path: known_hosts_path() };
        let mut session = client::connect(config, (self.host.as_str(), self.port), handler)
            .map_err(|e| anyhow::anyhow!("SFTP: failed to connect to {}:{}: {e}", self.host, self.port))?;
        let ok = match &self.auth {
            SftpAuth::Password => {
                let password = std::env::var("SFTP_PASSWORD").map_err(|_| {
                    anyhow::anyhow!("SFTP_PASSWORD is not set; required for password-authenticated SFTP backup destination")
                })?;
                session.authenticate_password(&self.username, &password)?
            }
            SftpAuth::PrivateKey { key_path } => {
                let text = std::fs::read_to_string(key_path)
                    .map_err(|e| anyhow::anyhow!("SFTP: failed to read private key {}: {e}", key_path.display()))?;
                let pass = key_passphrase().map_err(|e| anyhow::anyhow!("SFTP: failed to read SFTP_KEY_PASSPHRASE_FILE: {e}"))?;
                let key = rstd_ssh::PrivateKey::from_openssh_with_passphrase(&text, pass.as_deref())
                    .map_err(|e| anyhow::anyhow!("SFTP: failed to load private key {}: {e}", key_path.display()))?;
                session.authenticate_publickey(&self.username, &key)?
            }
        };
        if !ok {
            anyhow::bail!("SFTP: authentication rejected by {} for user {}", self.host, self.username);
        }
        Ok(session)
    }

    /// Connect, start the SFTP subsystem, run `f`, then close (blocking).
    fn with_sftp<T>(&self, f: impl FnOnce(&mut SftpSession<'_>) -> anyhow::Result<T>) -> anyhow::Result<T> {
        let mut session = self.connect()?;
        let out = {
            let mut channel = session.channel_open_session()?;
            channel.request_subsystem(true, "sftp")?;
            let mut sftp = SftpSession::new(channel)
                .map_err(|e| anyhow::anyhow!("SFTP: failed to start SFTP subsystem: {e}"))?;
            let out = f(&mut sftp);
            let _ = sftp.close();
            out
        };
        let _ = session.disconnect(11, "bye", "");
        out
    }

    /// `mkdir -p`-equivalent; `create_dir` errors are ignored (usually
    /// "already exists"; real problems surface on the following write).
    fn ensure_dir(sftp: &mut SftpSession<'_>, dir: &str) {
        let mut built = if dir.starts_with('/') { String::from("/") } else { String::new() };
        for segment in dir.split('/').filter(|s| !s.is_empty()) {
            if !built.is_empty() && !built.ends_with('/') {
                built.push('/');
            }
            built.push_str(segment);
            let _ = sftp.create_dir(&built);
        }
    }

    async fn blocking<T: Send + 'static>(
        self: &Arc<Self>,
        f: impl FnOnce(&Self) -> anyhow::Result<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let me = self.clone();
        tokio::task::spawn_blocking(move || f(&me)).await?
    }

    /// Upload `bytes` to `key` (relative to this client's remote root),
    /// creating any missing parent directories first.
    pub async fn put_object(&self, key: &str, bytes: Vec<u8>) -> anyhow::Result<()> {
        let me = Arc::new(self.clone_config());
        let key = key.to_string();
        me.blocking(move |c| {
            let full_path = c.full_path(&key);
            c.with_sftp(|sftp| {
                if let Some((dir, _)) = full_path.rsplit_once('/') {
                    Self::ensure_dir(sftp, dir);
                }
                sftp.write(&full_path, &bytes).map_err(|e| anyhow::anyhow!("SFTP PUT {key} failed: {e}"))
            })
        })
        .await
    }

    /// Download the object at `key` (relative to this client's remote root).
    pub async fn get_object(&self, key: &str) -> anyhow::Result<Vec<u8>> {
        let me = Arc::new(self.clone_config());
        let key = key.to_string();
        me.blocking(move |c| {
            let full_path = c.full_path(&key);
            c.with_sftp(|sftp| sftp.read(&full_path).map_err(|e| anyhow::anyhow!("SFTP GET {key} failed: {e}")))
        })
        .await
    }

    /// List every object key under this client's remote root, one level
    /// of subdirectory deep (`<backup_id>/<file>`). Returns an empty list
    /// if the remote root doesn't exist yet.
    pub async fn list_objects(&self) -> anyhow::Result<Vec<String>> {
        let me = Arc::new(self.clone_config());
        me.blocking(|c| {
            c.with_sftp(|sftp| {
                let Ok(top) = sftp.read_dir(&c.remote_dir) else { return Ok(Vec::new()) };
                let subdirs: Vec<String> = top
                    .into_iter()
                    .filter(|e| e.metadata.is_dir() && e.file_name != "." && e.file_name != "..")
                    .map(|e| e.file_name)
                    .collect();
                let mut keys = Vec::new();
                for subdir in subdirs {
                    let Ok(entries) = sftp.read_dir(&c.full_path(&subdir)) else { continue };
                    for e in entries {
                        let is_file = e.metadata.permissions.is_some_and(|p| p & 0o170000 == 0o100000);
                        if is_file {
                            keys.push(format!("{subdir}/{}", e.file_name));
                        }
                    }
                }
                Ok(keys)
            })
        })
        .await
    }

    fn clone_config(&self) -> Self {
        Self {
            host: self.host.clone(),
            port: self.port,
            username: self.username.clone(),
            auth: self.auth.clone(),
            remote_dir: self.remote_dir.clone(),
        }
    }
}

/// 秘密鍵のパスフレーズを `SFTP_KEY_PASSPHRASE`(値)か `SFTP_KEY_PASSPHRASE_FILE`(ファイルの中身、末尾の改行は除く)から読む。
/// 両方なければ `None`(暗号化されていない鍵)。値はログや誤りの文言に出さない。
fn key_passphrase() -> std::io::Result<Option<String>> {
    if let Ok(path) = std::env::var("SFTP_KEY_PASSPHRASE_FILE") {
        let s = std::fs::read_to_string(&path)?;
        return Ok(Some(s.trim_end_matches(['\r', '\n']).to_string()));
    }
    Ok(std::env::var("SFTP_KEY_PASSPHRASE").ok())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    fn test_client() -> SftpClient {
        SftpClient::new("backup.example.com", 22, "aruaru", "/backups", &SftpAuth::Password).unwrap()
    }

    #[test]
    fn full_path_joins_remote_dir_and_key_with_exactly_one_slash() {
        let client = test_client();
        assert_eq!(client.full_path("backup-1/MANIFEST.json"), "/backups/backup-1/MANIFEST.json");
    }

    #[test]
    fn full_path_strips_trailing_slash_from_remote_dir() {
        let client = SftpClient::new("h", 22, "u", "/backups/", &SftpAuth::Password).unwrap();
        assert_eq!(client.full_path("x"), "/backups/x");
    }

    #[test]
    fn full_path_with_empty_remote_dir_is_passthrough() {
        let client = SftpClient::new("h", 22, "u", "", &SftpAuth::Password).unwrap();
        assert_eq!(client.full_path("x"), "x");
    }

    #[test]
    fn new_accepts_password_auth() {
        let client = SftpClient::new("h", 22, "u", "/backups", &SftpAuth::Password);
        assert!(client.is_ok());
    }

    #[test]
    fn new_accepts_private_key_auth() {
        let auth = SftpAuth::PrivateKey { key_path: PathBuf::from("/home/aruaru/.ssh/id_ed25519") };
        let client = SftpClient::new("h", 22, "u", "/backups", &auth);
        assert!(client.is_ok());
    }

    /// Real-server round trip (`--ignored`): ARUARU_TEST_SFTP_HOST, _USER,
    /// _KEY (private key file), _DIR (remote scratch dir).
    #[tokio::test]
    #[ignore]
    async fn put_get_list_against_a_real_server() {
        let var = |k: &str| std::env::var(k).unwrap_or_else(|_| panic!("{k} not set"));
        let auth = SftpAuth::PrivateKey { key_path: PathBuf::from(var("ARUARU_TEST_SFTP_KEY")) };
        let c = SftpClient::new(&var("ARUARU_TEST_SFTP_HOST"), 22, &var("ARUARU_TEST_SFTP_USER"), &var("ARUARU_TEST_SFTP_DIR"), &auth).unwrap();
        c.put_object("b1/MANIFEST.json", b"{\"a\":1}".to_vec()).await.unwrap();
        c.put_object("b1/data.bin", vec![7u8; 100_000]).await.unwrap();
        assert_eq!(c.get_object("b1/MANIFEST.json").await.unwrap(), b"{\"a\":1}");
        assert_eq!(c.get_object("b1/data.bin").await.unwrap().len(), 100_000);
        let mut keys = c.list_objects().await.unwrap();
        keys.sort();
        assert_eq!(keys, vec!["b1/MANIFEST.json".to_string(), "b1/data.bin".to_string()]);
    }
}
