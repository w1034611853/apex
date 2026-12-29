use anyhow::{Context, Result, anyhow, bail};
use apex_store::{HwapexBinding, HwapexOutboxJob, Store, register_hwapex_outbox_listener};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use rand::RngCore;
use reqwest::{
    Method, StatusCode,
    blocking::{Client, Response},
};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::{
    io::{Read, Write},
    net::TcpListener,
    path::{Path, PathBuf},
    sync::{Arc, Condvar, Mutex},
    thread,
    time::{Duration, Instant},
};
use tauri::AppHandle;
use url::Url;

const DEFAULT_ORIGIN: &str = "https://hwapex.misaka.team";
const CLIENT_ID: &str = "apex-replay";
const SCOPE: &str = "profile:read accounts:manage rank:write";
const LOGIN_TIMEOUT: Duration = Duration::from_secs(300);

fn now_unix_ms() -> i64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as i64
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HwapexProfile {
    pub user_id: serde_json::Value,
    pub username: String,
    pub display_name: String,
    pub game_id: String,
    pub platform: String,
    pub device_id: String,
    pub features: Vec<String>,
}

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct HwapexAccount {
    pub id: String,
    pub account_name: String,
    pub name_key: String,
    pub platform: String,
    pub is_primary: bool,
    pub is_published: bool,
    pub current: Option<serde_json::Value>,
    pub updated_at: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct StoredCredential {
    refresh_token: String,
    profile: HwapexProfile,
    accounts: Vec<HwapexAccount>,
}

#[derive(Debug, Deserialize)]
struct TokenResponse {
    access_token: String,
    refresh_token: String,
}

#[derive(Debug, Deserialize)]
struct ActivationResponse {
    unlocked: bool,
}

#[derive(Default)]
struct Session {
    access_token: Option<String>,
    refresh_token: Option<String>,
    profile: Option<HwapexProfile>,
    accounts: Vec<HwapexAccount>,
    login_waiting: bool,
    login_epoch: u64,
    last_error: Option<String>,
}

#[derive(Debug, Clone, Serialize)]
pub struct HwapexStatus {
    pub origin: String,
    pub logged_in: bool,
    pub login_waiting: bool,
    pub profile: Option<HwapexProfile>,
    pub accounts: Vec<HwapexAccount>,
    pub bindings: Vec<HwapexBinding>,
    pub pending_count: u64,
    pub last_synced_at: Option<i64>,
    pub last_error: Option<String>,
}

struct Inner {
    origin: String,
    db_path: PathBuf,
    credential_path: PathBuf,
    client: Client,
    session: Mutex<Session>,
    refresh_lock: Mutex<()>,
    wake: Condvar,
    on_update: Box<dyn Fn() + Send + Sync>,
}

#[derive(Clone)]
pub struct HwapexSync {
    inner: Arc<Inner>,
}

#[derive(Debug)]
struct Pkce {
    verifier: String,
    challenge: String,
    state: String,
}

impl Pkce {
    fn generate() -> Self {
        let random = |size| {
            let mut bytes = vec![0; size];
            rand::rng().fill_bytes(&mut bytes);
            URL_SAFE_NO_PAD.encode(bytes)
        };
        let verifier = random(48);
        Self {
            challenge: URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes())),
            verifier,
            state: random(32),
        }
    }
}

fn callback_code(request: &str, expected_state: &str) -> Result<String> {
    let target = request
        .lines()
        .next()
        .and_then(|line| line.split_whitespace().nth(1))
        .ok_or_else(|| anyhow!("无效的浏览器回调"))?;
    let url = Url::parse("http://127.0.0.1")?.join(target)?;
    if url.path() != "/callback" {
        bail!("浏览器回调路径无效");
    }
    let mut code = None;
    let mut state = None;
    for (key, value) in url.query_pairs() {
        match key.as_ref() {
            "code" => code = Some(value.into_owned()),
            "state" => state = Some(value.into_owned()),
            _ => {}
        }
    }
    if state.as_deref() != Some(expected_state) {
        bail!("浏览器回调 state 校验失败");
    }
    code.filter(|code| !code.is_empty())
        .ok_or_else(|| anyhow!("浏览器回调缺少授权码"))
}

fn write_callback_response(stream: &mut std::net::TcpStream, success: bool) {
    let (status, text) = if success {
        ("200 OK", "登录成功，可以关闭此标签页返回 Apex Replay")
    } else {
        ("400 Bad Request", "登录校验失败，请返回 Apex Replay 重试")
    };
    let html = format!(
        "<!doctype html><html lang=\"zh-CN\"><meta charset=\"utf-8\"><meta name=\"viewport\" content=\"width=device-width\"><title>Apex Replay</title><body style=\"margin:0;min-height:100vh;display:grid;place-items:center;background:#0c0e13;color:#eef2fa;font:16px system-ui\"><main style=\"padding:32px;border:1px solid #71323a;border-radius:12px;background:#161a22;text-align:center\"><div style=\"color:#ff6868;font-size:28px;margin-bottom:12px\">APEX REPLAY</div>{text}</main></body></html>"
    );
    let response = format!(
        "HTTP/1.1 {status}\r\nContent-Type: text/html; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\nCache-Control: no-store\r\n\r\n{html}",
        html.len()
    );
    let _ = stream.write_all(response.as_bytes());
}

pub fn open_browser(url: &str) -> Result<()> {
    let mut command = if cfg!(windows) {
        let mut command = std::process::Command::new("rundll32.exe");
        command.arg("url.dll,FileProtocolHandler").arg(url);
        command
    } else if cfg!(target_os = "macos") {
        let mut command = std::process::Command::new("open");
        command.arg(url);
        command
    } else {
        let mut command = std::process::Command::new("xdg-open");
        command.arg(url);
        command
    };
    command.spawn().context("无法打开系统浏览器")?;
    Ok(())
}

impl HwapexSync {
    pub fn load(
        db_path: PathBuf,
        credential_path: PathBuf,
        origin: Option<String>,
        on_update: impl Fn() + Send + Sync + 'static,
    ) -> Result<Self> {
        let origin = origin
            .or_else(|| std::env::var("APEX_HWAPEX_ORIGIN").ok())
            .unwrap_or_else(|| DEFAULT_ORIGIN.into());
        let origin = origin.trim_end_matches('/').to_owned();
        Url::parse(&origin).context("HWAPEX origin 无效")?;
        #[allow(deprecated)]
        let _ = rustls::crypto::ring::default_provider().install_default();
        // A failed DPAPI unseal (e.g. a migrated Windows profile) must not
        // prevent local recording. A logout marker overrides stale credentials.
        let mut unreadable = false;
        let stored = if credential_path
            .with_extension("logged-out")
            .try_exists()
            .unwrap_or(true)
        {
            None
        } else {
            match read_credential(&credential_path) {
                Ok(value) => value.filter(|c| !c.refresh_token.trim().is_empty()),
                Err(_) => {
                    unreadable = true;
                    let _ = std::fs::rename(
                        &credential_path,
                        credential_path.with_extension("invalid"),
                    );
                    None
                }
            }
        };
        let session = stored.map_or_else(
            || Session {
                last_error: unreadable.then(|| "本地凭据无法读取，请重新登录".into()),
                ..Default::default()
            },
            |stored| Session {
                refresh_token: Some(stored.refresh_token),
                profile: Some(stored.profile),
                accounts: stored.accounts,
                ..Default::default()
            },
        );
        let inner = Arc::new(Inner {
            origin,
            db_path,
            credential_path,
            client: Client::builder()
                .connect_timeout(Duration::from_secs(10))
                .timeout(Duration::from_secs(25))
                .build()?,
            session: Mutex::new(session),
            refresh_lock: Mutex::new(()),
            wake: Condvar::new(),
            on_update: Box::new(on_update),
        });
        let sync = Self { inner };
        let weak = Arc::downgrade(&sync.inner);
        register_hwapex_outbox_listener(
            &sync.inner.db_path,
            Arc::new(move || {
                if let Some(inner) = weak.upgrade() {
                    inner.wake.notify_one();
                }
            }),
        );
        Ok(sync)
    }

    pub fn spawn_worker(&self) {
        let sync = self.clone();
        thread::Builder::new()
            .name("hwapex-rank-sync".into())
            .spawn(move || sync.worker())
            .expect("spawn HWAPEX sync worker");
    }

    fn emit(&self) {
        (self.inner.on_update)();
    }

    fn store(&self) -> Result<Store> {
        Store::open(&self.inner.db_path).map_err(Into::into)
    }

    fn identity(&self) -> Option<(String, String)> {
        let session = self.inner.session.lock().unwrap();
        session.refresh_token.as_ref()?;
        let user_id = session
            .profile
            .as_ref()?
            .user_id
            .to_string()
            .trim_matches('"')
            .to_owned();
        Some((self.inner.origin.clone(), user_id))
    }

    pub fn has_valid_session(&self) -> bool {
        let session = self.inner.session.lock().unwrap();
        session
            .refresh_token
            .as_ref()
            .is_some_and(|token| !token.trim().is_empty())
            && session.profile.is_some()
    }

    pub fn status(&self) -> HwapexStatus {
        let session = self.inner.session.lock().unwrap();
        let profile = session.profile.clone();
        let identity = profile
            .as_ref()
            .map(|profile| profile.user_id.to_string().trim_matches('"').to_owned());
        let (bindings, summary) = identity
            .and_then(|user_id| {
                self.store().ok().and_then(|store| {
                    Some((
                        store.hwapex_bindings(&self.inner.origin, &user_id).ok()?,
                        store
                            .hwapex_outbox_summary(&self.inner.origin, &user_id)
                            .ok()?,
                    ))
                })
            })
            .unwrap_or_default();
        HwapexStatus {
            origin: self.inner.origin.clone(),
            logged_in: session.refresh_token.is_some() && profile.is_some(),
            login_waiting: session.login_waiting,
            profile,
            accounts: session.accounts.clone(),
            bindings,
            pending_count: summary.pending_count,
            last_synced_at: summary.last_synced_at,
            last_error: session.last_error.clone().or(summary.last_error),
        }
    }

    pub fn verify_activation_code(&self, code: &str) -> Result<()> {
        let code = code.trim().to_uppercase();
        if code.is_empty() {
            bail!("请输入社区认证码");
        }
        let response = self
            .inner
            .client
            .post(self.endpoint("activation/verify"))
            .json(&serde_json::json!({"code": code}))
            .send()
            .map_err(|_| anyhow!("网络连接失败"))?;
        match response.status() {
            StatusCode::OK => {
                let result: ActivationResponse =
                    response.json().map_err(|_| anyhow!("认证服务响应无效"))?;
                if result.unlocked {
                    Ok(())
                } else {
                    bail!("认证码无效或已过期")
                }
            }
            StatusCode::TOO_MANY_REQUESTS => bail!("尝试过于频繁，请稍后再试"),
            status if status.is_server_error() => bail!("认证服务暂时不可用，请稍后再试"),
            _ => bail!("认证码无效或已过期"),
        }
    }

    pub(crate) fn hide(&self, save: impl FnOnce() -> CommandResult<()>) -> CommandResult<()> {
        let mut session = self.inner.session.lock().unwrap();
        if session.refresh_token.is_some() {
            return Err("请先退出登录后再隐藏入口".into());
        }
        session.login_epoch += 1;
        session.login_waiting = false;
        save()
    }

    fn check_login(&self, epoch: u64) -> Result<()> {
        let session = self.inner.session.lock().unwrap();
        if session.login_epoch != epoch || !session.login_waiting {
            bail!("已取消浏览器登录");
        }
        Ok(())
    }
    pub fn login_start(&self, unlocked: impl FnOnce() -> bool) -> Result<HwapexStatus> {
        let epoch = {
            let mut session = self.inner.session.lock().unwrap();
            if !unlocked() {
                bail!("入口尚未开启");
            }
            if session.login_waiting {
                drop(session);
                return Ok(self.status());
            }
            session.login_epoch += 1;
            session.login_waiting = true;
            session.last_error = None;
            session.login_epoch
        };
        let result = (|| {
            let pkce = Pkce::generate();
            let listener = TcpListener::bind("127.0.0.1:0")?;
            listener.set_nonblocking(true)?;
            let port = listener.local_addr()?.port();
            let redirect_uri = format!("http://127.0.0.1:{port}/callback");
            let mut authorize = Url::parse(&format!("{}/desktop/authorize/", self.inner.origin))?;
            authorize
                .query_pairs_mut()
                .append_pair("client_id", CLIENT_ID)
                .append_pair("response_type", "code")
                .append_pair("redirect_uri", &redirect_uri)
                .append_pair("code_challenge", &pkce.challenge)
                .append_pair("code_challenge_method", "S256")
                .append_pair("state", &pkce.state)
                .append_pair("scope", SCOPE);
            self.check_login(epoch)?;
            open_browser(authorize.as_str())?;
            Ok((pkce, listener, redirect_uri))
        })();
        let (pkce, listener, redirect_uri) = match result {
            Ok(value) => value,
            Err(error) => {
                let mut session = self.inner.session.lock().unwrap();
                if session.login_epoch != epoch {
                    return Err(error);
                }
                session.login_waiting = false;
                session.last_error = Some(format!("{error:#}"));
                drop(session);
                self.emit();
                return Err(error);
            }
        };
        let sync = self.clone();
        let spawn = thread::Builder::new()
            .name("hwapex-loopback-login".into())
            .spawn(move || {
                let result = sync.complete_login(listener, &pkce, &redirect_uri, epoch);
                let mut session = sync.inner.session.lock().unwrap();
                if session.login_epoch == epoch {
                    session.login_waiting = false;
                    if let Err(error) = result {
                        session.last_error = Some(format!("{error:#}"));
                    }
                }
                drop(session);
                sync.inner.wake.notify_all();
                sync.emit();
            });
        if let Err(error) = spawn {
            let mut session = self.inner.session.lock().unwrap();
            if session.login_epoch != epoch {
                return Err(error.into());
            }
            session.login_waiting = false;
            session.last_error = Some(error.to_string());
            drop(session);
            self.emit();
            return Err(error.into());
        }
        self.emit();
        Ok(self.status())
    }

    pub fn login_cancel(&self) -> HwapexStatus {
        let mut session = self.inner.session.lock().unwrap();
        session.login_epoch += 1;
        session.login_waiting = false;
        drop(session);
        self.emit();
        self.status()
    }

    fn complete_login(
        &self,
        listener: TcpListener,
        pkce: &Pkce,
        redirect_uri: &str,
        epoch: u64,
    ) -> Result<()> {
        let deadline = Instant::now() + LOGIN_TIMEOUT;
        let (mut stream, _) = loop {
            {
                let session = self.inner.session.lock().unwrap();
                if session.login_epoch != epoch || !session.login_waiting {
                    bail!("已取消浏览器登录");
                }
            }
            match listener.accept() {
                Ok(connection) => break connection,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    if Instant::now() >= deadline {
                        bail!("浏览器登录已超时，请重新发起授权");
                    }
                    thread::sleep(Duration::from_millis(100));
                }
                Err(error) => return Err(error.into()),
            }
        };
        stream.set_read_timeout(Some(Duration::from_secs(5)))?;
        let mut buffer = [0; 16384];
        let size = stream.read(&mut buffer)?;
        let request = String::from_utf8_lossy(&buffer[..size]);
        let code = match callback_code(&request, &pkce.state) {
            Ok(code) => {
                write_callback_response(&mut stream, true);
                code
            }
            Err(error) => {
                write_callback_response(&mut stream, false);
                return Err(error);
            }
        };
        drop(stream);
        drop(listener);
        self.check_login(epoch)?;
        let tokens: TokenResponse = self
            .inner
            .client
            .post(self.endpoint("oauth/token"))
            .form(&[
                ("grant_type", "authorization_code"),
                ("client_id", CLIENT_ID),
                ("code", code.as_str()),
                ("code_verifier", pkce.verifier.as_str()),
                ("redirect_uri", redirect_uri),
            ])
            .send()?
            .error_for_status()?
            .json()?;
        self.check_login(epoch)?;
        let profile: HwapexProfile = self
            .inner
            .client
            .get(self.endpoint("me"))
            .bearer_auth(&tokens.access_token)
            .send()?
            .error_for_status()?
            .json()?;
        self.check_login(epoch)?;
        let accounts: Vec<HwapexAccount> = self
            .inner
            .client
            .get(self.endpoint("accounts"))
            .bearer_auth(&tokens.access_token)
            .send()?
            .error_for_status()?
            .json()?;
        let credential = StoredCredential {
            refresh_token: tokens.refresh_token.clone(),
            profile: profile.clone(),
            accounts: accounts.clone(),
        };
        let mut session = self.inner.session.lock().unwrap();
        if session.login_epoch != epoch || !session.login_waiting {
            bail!("登录完成后授权已取消");
        }
        write_credential(&self.inner.credential_path, &credential)?;
        if let Err(err) =
            std::fs::remove_file(self.inner.credential_path.with_extension("logged-out"))
            && err.kind() != std::io::ErrorKind::NotFound
        {
            return Err(err.into());
        }
        session.access_token = Some(tokens.access_token);
        session.refresh_token = Some(tokens.refresh_token);
        session.profile = Some(profile);
        session.accounts = accounts;
        session.last_error = None;
        Ok(())
    }

    fn endpoint(&self, path: &str) -> String {
        format!("{}/api/desktop/v1/{path}", self.inner.origin)
    }

    fn refresh(&self, epoch: u64) -> Result<String> {
        let _refresh = self.inner.refresh_lock.lock().unwrap();
        let refresh_token = {
            let session = self.inner.session.lock().unwrap();
            if session.login_epoch != epoch {
                bail!("登录状态已更改");
            }
            session
                .refresh_token
                .clone()
                .ok_or_else(|| anyhow!("尚未登录 HWAPEX"))?
        };
        let tokens: TokenResponse = self
            .inner
            .client
            .post(self.endpoint("oauth/token"))
            .form(&[
                ("grant_type", "refresh_token"),
                ("refresh_token", refresh_token.as_str()),
            ])
            .send()?
            .error_for_status()?
            .json()?;
        self.commit_refresh(epoch, &refresh_token, tokens)
    }

    fn commit_refresh(&self, epoch: u64, original: &str, tokens: TokenResponse) -> Result<String> {
        let mut session = self.inner.session.lock().unwrap();
        if session.login_epoch != epoch || session.refresh_token.as_deref() != Some(original) {
            bail!("登录状态已更改");
        }
        let profile = session.profile.clone().context("尚未登录")?;
        write_credential(
            &self.inner.credential_path,
            &StoredCredential {
                refresh_token: tokens.refresh_token.clone(),
                profile,
                accounts: session.accounts.clone(),
            },
        )?;
        session.access_token = Some(tokens.access_token.clone());
        session.refresh_token = Some(tokens.refresh_token);
        Ok(tokens.access_token)
    }

    fn authorized(
        &self,
        method: Method,
        path: &str,
        body: Option<serde_json::Value>,
        job: Option<&HwapexOutboxJob>,
    ) -> Result<Response> {
        let (epoch, access) = {
            let session = self.inner.session.lock().unwrap();
            if session.refresh_token.is_none() {
                bail!("尚未登录");
            }
            (session.login_epoch, session.access_token.clone())
        };
        let send = |access: String| -> Result<Response> {
            // A 401 refresh may take seconds. Revalidate both the principal
            // and the queued revision before using the new access token.
            if let Some(job) = job {
                let session = self.inner.session.lock().unwrap();
                if session.login_epoch != epoch
                    || session
                        .profile
                        .as_ref()
                        .is_none_or(|p| p.user_id.to_string().trim_matches('"') != job.user_id)
                {
                    bail!("同步账号已变更");
                }
                drop(session);
                if self
                    .store()?
                    .next_hwapex_outbox_job(&job.origin, &job.user_id, now_unix_ms())?
                    .as_ref()
                    != Some(job)
                {
                    bail!("同步记录已变更");
                }
            }
            let request = self
                .inner
                .client
                .request(method.clone(), self.endpoint(path))
                .bearer_auth(access);
            Ok(match body.clone() {
                Some(body) => request.json(&body).send()?,
                None => request.send()?,
            })
        };
        let response = send(access.unwrap_or_default())?;
        if response.status() != StatusCode::UNAUTHORIZED {
            return Ok(response);
        }
        let access = self.refresh(epoch)?;
        send(access)
    }

    pub fn logout(&self) -> HwapexStatus {
        let access = {
            let _refresh = self.inner.refresh_lock.lock().unwrap();
            let mut session = self.inner.session.lock().unwrap();
            let old = std::mem::take(&mut *session);
            session.login_epoch = old.login_epoch + 1;
            let path = &self.inner.credential_path;
            let marked = std::fs::write(path.with_extension("logged-out"), b"1").is_ok();
            if let Err(err) = std::fs::remove_file(path)
                && err.kind() != std::io::ErrorKind::NotFound
            {
                session.last_error = Some(
                    if marked {
                        "已注销，旧凭据文件无法删除，已阻止重新加载"
                    } else {
                        "无法清除本地登录凭据，请检查目录权限"
                    }
                    .into(),
                );
            }
            if let Some(profile) = old.profile
                && let Ok(store) = self.store()
            {
                let _ = store.clear_hwapex_session(
                    &self.inner.origin,
                    profile.user_id.to_string().trim_matches('"'),
                );
            }
            old.access_token
        };
        if let Some(access) = access {
            let _ = self
                .inner
                .client
                .post(self.endpoint("logout"))
                .bearer_auth(access)
                .send();
        }
        self.emit();
        self.status()
    }

    pub fn bind_account(
        &self,
        local_account_name: &str,
        remote_account_id: Option<&str>,
    ) -> Result<HwapexStatus> {
        let local_account_name = local_account_name.trim();
        if local_account_name.is_empty() {
            bail!("本地账号名为空");
        }
        let account = if let Some(id) = remote_account_id {
            self.inner
                .session
                .lock()
                .unwrap()
                .accounts
                .iter()
                .find(|account| account.id == id)
                .cloned()
                .ok_or_else(|| anyhow!("云端账号不存在"))?
        } else if let Some(account) = self
            .inner
            .session
            .lock()
            .unwrap()
            .accounts
            .iter()
            .find(|account| account.name_key == local_account_name.to_lowercase())
            .cloned()
        {
            account
        } else {
            let platform = self
                .inner
                .session
                .lock()
                .unwrap()
                .profile
                .as_ref()
                .map(|profile| profile.platform.clone())
                .unwrap_or_else(|| "PC".into());
            let response = self
                .authorized(
                    Method::POST,
                    "accounts",
                    Some(
                        serde_json::json!({"account_name":local_account_name,"platform":platform}),
                    ),
                    None,
                )?
                .error_for_status()?;
            response.json()?
        };
        let (_, user_id) = self.identity().ok_or_else(|| anyhow!("尚未登录 HWAPEX"))?;
        let binding = HwapexBinding {
            origin: self.inner.origin.clone(),
            user_id,
            local_account_name: local_account_name.into(),
            remote_account_id: account.id.clone(),
            remote_account_name: account.account_name.clone(),
            sync_rank: true,
            is_primary: account.is_primary,
            is_published: account.is_published,
            updated_at: now_unix_ms(),
        };
        self.store()?.upsert_hwapex_binding(&binding)?;
        {
            let mut session = self.inner.session.lock().unwrap();
            if !session
                .accounts
                .iter()
                .any(|current| current.id == account.id)
            {
                session.accounts.push(account);
            }
        }
        self.persist_session()?;
        self.inner.wake.notify_all();
        self.emit();
        Ok(self.status())
    }

    pub fn update_binding(
        &self,
        local_account_name: &str,
        sync_rank: Option<bool>,
        is_primary: Option<bool>,
        is_published: Option<bool>,
    ) -> Result<HwapexStatus> {
        let (_, user_id) = self.identity().ok_or_else(|| anyhow!("尚未登录 HWAPEX"))?;
        let mut binding = self
            .store()?
            .hwapex_bindings(&self.inner.origin, &user_id)?
            .into_iter()
            .find(|binding| binding.local_account_name == local_account_name)
            .ok_or_else(|| anyhow!("请先绑定云端账号"))?;
        if is_primary.is_some() || is_published.is_some() {
            let mut patch = serde_json::Map::new();
            if let Some(value) = is_primary {
                patch.insert("is_primary".into(), value.into());
            }
            if let Some(value) = is_published {
                patch.insert("is_published".into(), value.into());
            }
            let account: HwapexAccount = self
                .authorized(
                    Method::PATCH,
                    &format!("accounts/{}", binding.remote_account_id),
                    Some(serde_json::Value::Object(patch)),
                    None,
                )?
                .error_for_status()?
                .json()?;
            binding.is_primary = account.is_primary;
            binding.is_published = account.is_published;
            binding.remote_account_name = account.account_name.clone();
            let mut session = self.inner.session.lock().unwrap();
            if account.is_primary {
                for current in &mut session.accounts {
                    if current.id != account.id {
                        current.is_primary = false;
                        current.is_published = false;
                    }
                }
            }
            if let Some(current) = session
                .accounts
                .iter_mut()
                .find(|current| current.id == account.id)
            {
                *current = account;
            }
        }
        if let Some(value) = sync_rank {
            binding.sync_rank = value;
        }
        let mut store = self.store()?;
        store.upsert_hwapex_binding(&binding)?;
        if binding.is_primary {
            for mut other in store.hwapex_bindings(&self.inner.origin, &user_id)? {
                if other.local_account_name != binding.local_account_name
                    && (other.is_primary || other.is_published)
                {
                    other.is_primary = false;
                    other.is_published = false;
                    store.upsert_hwapex_binding(&other)?;
                }
            }
        }
        drop(store);
        self.persist_session()?;
        self.inner.wake.notify_all();
        self.emit();
        Ok(self.status())
    }

    fn persist_session(&self) -> Result<()> {
        let session = self.inner.session.lock().unwrap();
        if let (Some(refresh_token), Some(profile)) = (&session.refresh_token, &session.profile) {
            write_credential(
                &self.inner.credential_path,
                &StoredCredential {
                    refresh_token: refresh_token.clone(),
                    profile: profile.clone(),
                    accounts: session.accounts.clone(),
                },
            )?;
        }
        Ok(())
    }

    pub fn sync_now(&self) -> Result<HwapexStatus> {
        if let Some((origin, user_id)) = self.identity() {
            self.store()?.reset_hwapex_retries(&origin, &user_id)?;
            self.inner.wake.notify_all();
        }
        Ok(self.status())
    }

    pub fn open_settings(&self) -> Result<()> {
        open_browser(&format!("{}/desktop/settings/", self.inner.origin))
    }

    fn worker(&self) {
        loop {
            match self.sync_next_once() {
                Ok(true) => self.emit(),
                Ok(false) => {
                    let session = self.inner.session.lock().unwrap();
                    let _ = self
                        .inner
                        .wake
                        .wait_timeout(session, Duration::from_secs(1));
                }
                Err(error) => {
                    self.inner.session.lock().unwrap().last_error = Some(format!("{error:#}"));
                    self.emit();
                    thread::sleep(Duration::from_secs(1));
                }
            }
        }
    }

    fn sync_next_once(&self) -> Result<bool> {
        let Some((origin, user_id)) = self.identity() else {
            return Ok(false);
        };
        let Some(job) = self
            .store()?
            .next_hwapex_outbox_job(&origin, &user_id, now_unix_ms())?
        else {
            return Ok(false);
        };
        let mut payload: serde_json::Value = serde_json::from_str(&job.payload_json)?;
        payload["client_version"] = env!("CARGO_PKG_VERSION").into();
        let path = format!(
            "accounts/{}/ranks/{}",
            job.remote_account_id, job.client_match_uuid
        );
        match self.authorized(Method::PUT, &path, Some(payload), Some(&job)) {
            Ok(response) if matches!(response.status(), StatusCode::OK | StatusCode::CREATED) => {
                self.store()?.mark_hwapex_synced(&job, now_unix_ms())?;
            }
            Ok(response) if response.status() == StatusCode::CONFLICT => {
                let body: serde_json::Value = response.json().unwrap_or_default();
                let current_revision = body["current_revision"].as_i64().unwrap_or(job.revision);
                if job.attempts >= 2 {
                    self.store()?.quarantine_hwapex_job(
                        &job,
                        "云端 revision 持续冲突，请检查其他桌面设备的同步记录",
                    )?;
                } else {
                    self.store()?.reconcile_hwapex_job(&job, current_revision)?;
                }
            }
            Ok(response)
                if response.status() == StatusCode::TOO_MANY_REQUESTS
                    || response.status().is_server_error() =>
            {
                let status = response.status();
                self.retry(&job, format!("云端暂时不可用（HTTP {status}）"))?;
            }
            Ok(response) => {
                let status = response.status();
                let detail = response.text().unwrap_or_default();
                self.store()?.quarantine_hwapex_job(
                    &job,
                    &format!(
                        "云端拒绝同步（HTTP {status}）：{}",
                        detail.chars().take(300).collect::<String>()
                    ),
                )?;
            }
            Err(error) => self.retry(&job, format!("{error:#}"))?,
        }
        Ok(true)
    }

    fn retry(&self, job: &HwapexOutboxJob, error: String) -> Result<()> {
        let delay = 2_i64.pow(job.attempts.clamp(0, 8) as u32).min(300);
        self.store()?
            .retry_hwapex_job(job, &error, now_unix_ms() + delay * 1000)?;
        Ok(())
    }
}

#[cfg(not(windows))]
fn read_credential(path: &Path) -> Result<Option<StoredCredential>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    Ok(Some(serde_json::from_slice(&bytes)?))
}

#[cfg(not(windows))]
fn write_credential(path: &Path, credential: &StoredCredential) -> Result<()> {
    use std::os::unix::fs::OpenOptionsExt;
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let tmp = path.with_extension("tmp");
    let mut file = std::fs::OpenOptions::new()
        .create(true)
        .truncate(true)
        .write(true)
        .mode(0o600)
        .open(&tmp)?;
    file.write_all(&serde_json::to_vec(credential)?)?;
    file.sync_all()?;
    std::fs::rename(tmp, path)?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600))?;
    }
    Ok(())
}

#[cfg(windows)]
fn protect(bytes: &[u8], protect: bool) -> Result<Vec<u8>> {
    use windows::Win32::Security::Cryptography::{
        CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
    };
    let input = CRYPT_INTEGER_BLOB {
        cbData: bytes.len() as u32,
        pbData: bytes.as_ptr() as *mut u8,
    };
    let mut output = CRYPT_INTEGER_BLOB::default();
    unsafe {
        let result = if protect {
            CryptProtectData(
                &input,
                windows::core::PCWSTR::null(),
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        } else {
            CryptUnprotectData(
                &input,
                None,
                None,
                None,
                None,
                CRYPTPROTECT_UI_FORBIDDEN,
                &mut output,
            )
        };
        result?;
        let bytes = std::slice::from_raw_parts(output.pbData, output.cbData as usize).to_vec();
        unsafe extern "system" {
            fn LocalFree(memory: *mut std::ffi::c_void) -> *mut std::ffi::c_void;
        }
        LocalFree(output.pbData.cast());
        Ok(bytes)
    }
}

#[cfg(windows)]
fn read_credential(path: &Path) -> Result<Option<StoredCredential>> {
    let bytes = match std::fs::read(path) {
        Ok(bytes) => bytes,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(error.into()),
    };
    Ok(Some(serde_json::from_slice(&protect(&bytes, false)?)?))
}

#[cfg(windows)]
fn write_credential(path: &Path, credential: &StoredCredential) -> Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let protected = protect(&serde_json::to_vec(credential)?, true)?;
    let tmp = path.with_extension("tmp");
    std::fs::write(&tmp, protected)?;
    std::fs::rename(tmp, path)?;
    Ok(())
}

pub fn setup(app: &AppHandle) -> Result<HwapexSync> {
    use tauri::Manager;
    let dir = app.path().app_local_data_dir()?;
    std::fs::create_dir_all(&dir)?;
    let handle = app.clone();
    let sync = HwapexSync::load(
        dir.join("review.sqlite"),
        dir.join("hwapex-credential.bin"),
        None,
        move || {
            use tauri::Emitter;
            let _ = handle.emit("hwapex-sync-updated", ());
        },
    )?;
    if sync.has_valid_session()
        && !crate::desktop::get_preferences(app.clone()).is_ok_and(|p| p.hwapex_unlocked)
    {
        if let Err(error) = crate::desktop::set_hwapex_unlocked_setting(app, true) {
            // Keep local history available even when legacy migration cannot be saved.
            eprintln!("{error}");
            *sync.inner.session.lock().unwrap() = Session::default();
        }
    }
    sync.spawn_worker();
    Ok(sync)
}

type CommandResult<T> = std::result::Result<T, String>;
type SyncState<'a> = tauri::State<'a, HwapexSync>;

#[tauri::command]
pub async fn verify_community_activation_code(
    app: AppHandle,
    sync: SyncState<'_>,
    code: String,
) -> CommandResult<()> {
    let sync = sync.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        sync.verify_activation_code(&code)
            .map_err(|error| format!("{error:#}"))
    })
    .await
    .map_err(|error| error.to_string())??;
    crate::desktop::set_hwapex_unlocked_setting(&app, true)
}

#[tauri::command]
pub fn hwapex_sync_status(sync: SyncState<'_>) -> HwapexStatus {
    sync.status()
}

#[tauri::command]
pub fn hwapex_login_start(app: AppHandle, sync: SyncState<'_>) -> CommandResult<HwapexStatus> {
    sync.login_start(|| crate::desktop::get_preferences(app).is_ok_and(|p| p.hwapex_unlocked))
        .map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub fn hwapex_login_cancel(sync: SyncState<'_>) -> HwapexStatus {
    sync.login_cancel()
}

#[tauri::command]
pub async fn hwapex_logout(sync: SyncState<'_>) -> CommandResult<HwapexStatus> {
    let sync = sync.inner().clone();
    tauri::async_runtime::spawn_blocking(move || sync.logout())
        .await
        .map_err(|error| error.to_string())
        .map(Ok)?
}

#[tauri::command]
pub async fn hwapex_bind_account(
    sync: SyncState<'_>,
    local_account_name: String,
    remote_account_id: Option<String>,
) -> CommandResult<HwapexStatus> {
    let sync = sync.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        sync.bind_account(&local_account_name, remote_account_id.as_deref())
            .map_err(|error| format!("{error:#}"))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub async fn hwapex_update_binding(
    sync: SyncState<'_>,
    local_account_name: String,
    sync_rank: Option<bool>,
    is_primary: Option<bool>,
    is_published: Option<bool>,
) -> CommandResult<HwapexStatus> {
    let sync = sync.inner().clone();
    tauri::async_runtime::spawn_blocking(move || {
        sync.update_binding(&local_account_name, sync_rank, is_primary, is_published)
            .map_err(|error| format!("{error:#}"))
    })
    .await
    .map_err(|error| error.to_string())?
}

#[tauri::command]
pub fn hwapex_sync_now(sync: SyncState<'_>) -> CommandResult<HwapexStatus> {
    sync.sync_now().map_err(|error| format!("{error:#}"))
}

#[tauri::command]
pub fn hwapex_open_settings(sync: SyncState<'_>) -> CommandResult<()> {
    sync.open_settings().map_err(|error| format!("{error:#}"))
}

#[cfg(test)]
mod tests {
    use super::*;
    use apex_store::{Match, Review, Stats};
    use std::sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    };

    struct MockServer {
        origin: String,
        requests: Arc<Mutex<Vec<String>>>,
        stop: Arc<AtomicBool>,
        thread: Option<thread::JoinHandle<()>>,
    }

    impl MockServer {
        fn start(responses: Vec<&str>) -> Self {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.set_nonblocking(true).unwrap();
            let origin = format!("http://{}", listener.local_addr().unwrap());
            let requests = Arc::new(Mutex::new(Vec::new()));
            let stop = Arc::new(AtomicBool::new(false));
            let captured = requests.clone();
            let stopping = stop.clone();
            let responses: Vec<String> = responses.into_iter().map(str::to_owned).collect();
            let handle = thread::spawn(move || {
                let mut next = 0;
                while !stopping.load(Ordering::SeqCst) {
                    match listener.accept() {
                        Ok((mut stream, _)) => {
                            stream
                                .set_read_timeout(Some(Duration::from_secs(1)))
                                .unwrap();
                            // Accept can inherit nonblocking mode. TCP may split a
                            // PUT into headers and body even on the loopback interface.
                            stream.set_nonblocking(false).unwrap();
                            let mut request = String::new();
                            let mut reader = std::io::BufReader::new(&stream);
                            let mut length = 0;
                            loop {
                                let mut line = String::new();
                                if std::io::BufRead::read_line(&mut reader, &mut line).unwrap() == 0
                                {
                                    break;
                                }
                                request.push_str(&line);
                                if line == "\r\n" {
                                    break;
                                }
                                if let Some((name, value)) = line.split_once(':')
                                    && name.eq_ignore_ascii_case("content-length")
                                {
                                    length = value.trim().parse::<usize>().unwrap();
                                }
                            }
                            let mut bytes = vec![0; length];
                            reader.read_exact(&mut bytes).unwrap();
                            request.push_str(&String::from_utf8_lossy(&bytes));
                            captured.lock().unwrap().push(request);
                            let body = responses.get(next).map(String::as_str).unwrap_or("{}");
                            next += 1;
                            let status = if body == "401" {
                                "401 Unauthorized"
                            } else if body.starts_with("409") {
                                "409 Conflict"
                            } else if next == 1 && body.contains("duplicate") {
                                "200 OK"
                            } else if body.contains("applied") || body.contains("access_token") {
                                if body.contains("access_token") {
                                    "200 OK"
                                } else {
                                    "201 Created"
                                }
                            } else {
                                "200 OK"
                            };
                            let body = if body == "401" {
                                "{\"error\":\"invalid_token\"}"
                            } else {
                                body.strip_prefix("409 ").unwrap_or(body)
                            };
                            let response = format!(
                                "HTTP/1.1 {status}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
                                body.len()
                            );
                            stream.write_all(response.as_bytes()).unwrap();
                        }
                        Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                            thread::sleep(Duration::from_millis(2));
                        }
                        Err(_) => break,
                    }
                }
            });
            Self {
                origin,
                requests,
                stop,
                thread: Some(handle),
            }
        }
    }

    impl Drop for MockServer {
        fn drop(&mut self) {
            self.stop.store(true, Ordering::SeqCst);
            self.thread.take().unwrap().join().unwrap();
        }
    }

    fn profile() -> HwapexProfile {
        HwapexProfile {
            user_id: serde_json::json!(42),
            username: "misaka".into(),
            display_name: "Misaka Mikoto".into(),
            game_id: "MisakaMikoto008".into(),
            platform: "PC".into(),
            device_id: "d7ab9c3e-0947-4423-a45d-52ea39846bb1".into(),
            features: vec!["rank".into()],
        }
    }

    fn sync_with_job(server: &MockServer, root: &Path) -> HwapexSync {
        let db_path = root.join("review.sqlite");
        let mut store = Store::open(&db_path).unwrap();
        store
            .upsert_hwapex_binding(&HwapexBinding {
                origin: server.origin.clone(),
                user_id: "42".into(),
                local_account_name: "MisakaMikoto008".into(),
                remote_account_id: "05c2de62-d548-42f6-9442-48d189a1a2b8".into(),
                remote_account_name: "MisakaMikoto008".into(),
                sync_rank: true,
                is_primary: false,
                is_published: false,
                updated_at: 0,
            })
            .unwrap();
        store
            .save(&Review {
                game: Match {
                    id: "live-ranked".into(),
                    capture: "live".into(),
                    started_at: 1_700_000_000_000,
                    ended_at: Some(1_700_000_100_000),
                    mode: "Ranked".into(),
                    status: "complete".into(),
                    account_name: "MisakaMikoto008".into(),
                    ..Default::default()
                },
                stats: Some(Stats {
                    rank_tier: Some("Diamond III".into()),
                    rank_points: Some(13_000),
                    rp_delta: Some(86),
                    ..Default::default()
                }),
                ..Default::default()
            })
            .unwrap();
        let sync = HwapexSync::load(
            db_path,
            root.join("credential.json"),
            Some(server.origin.clone()),
            || {},
        )
        .unwrap();
        {
            let mut session = sync.inner.session.lock().unwrap();
            session.access_token = Some("old-access".into());
            session.refresh_token = Some("old-refresh".into());
            session.profile = Some(profile());
        }
        assert_eq!(sync.status().pending_count, 1);
        sync
    }

    #[test]
    fn pkce_s256_and_callback_validation_match_rfc() {
        let pkce = Pkce::generate();
        assert_eq!(pkce.verifier.len(), 64);
        assert_eq!(pkce.challenge.len(), 43);
        assert!(
            pkce.verifier
                .chars()
                .all(|ch| ch.is_ascii_alphanumeric() || matches!(ch, '-' | '_'))
        );
        let known = Pkce {
            verifier: "dBjftJeZ4CVP-mB92K27uhbUJU1p1r_wW1gFWFOEjXk".into(),
            challenge: String::new(),
            state: "state".into(),
        };
        assert_eq!(
            URL_SAFE_NO_PAD.encode(Sha256::digest(known.verifier.as_bytes())),
            "E9Melhoa2OwvFrEMTJguCHaoeK1t8URWbuGJSstw-cM"
        );
        let request =
            "GET /callback?code=secret-code&state=state HTTP/1.1\r\nHost: 127.0.0.1\r\n\r\n";
        assert_eq!(callback_code(request, "state").unwrap(), "secret-code");
        assert!(callback_code(request, "other-state").is_err());
        assert!(callback_code("GET /favicon.ico HTTP/1.1\r\n\r\n", "state").is_err());
    }

    #[test]
    fn activation_verification_normalizes_code_and_requires_unlocked_response() {
        let server = MockServer::start(vec!["{\"unlocked\":true}", "{\"unlocked\":false}"]);
        let temp = tempfile::tempdir().unwrap();
        let sync = HwapexSync::load(
            temp.path().join("review.sqlite"),
            temp.path().join("credential.json"),
            Some(server.origin.clone()),
            || {},
        )
        .unwrap();

        sync.verify_activation_code(" hwap-test-code ").unwrap();
        assert_eq!(
            sync.verify_activation_code("expired")
                .unwrap_err()
                .to_string(),
            "认证码无效或已过期"
        );
        let requests = server.requests.lock().unwrap();
        assert!(requests[0].starts_with("POST /api/desktop/v1/activation/verify"));
        assert!(requests[0].contains("{\"code\":\"HWAP-TEST-CODE\"}"));
    }

    #[test]
    fn stored_login_session_is_valid_for_legacy_unlock() {
        let temp = tempfile::tempdir().unwrap();
        let credential_path = temp.path().join("credential.json");
        write_credential(
            &credential_path,
            &StoredCredential {
                refresh_token: "refresh".into(),
                profile: profile(),
                accounts: vec![],
            },
        )
        .unwrap();
        let sync = HwapexSync::load(
            temp.path().join("review.sqlite"),
            credential_path,
            Some("https://example.com".into()),
            || {},
        )
        .unwrap();
        assert!(sync.has_valid_session());
    }

    #[test]
    fn rank_sync_applies_and_marks_job_synced() {
        let server = MockServer::start(vec!["{\"result\":\"applied\",\"revision\":1}"]);
        let temp = tempfile::tempdir().unwrap();
        let sync = sync_with_job(&server, temp.path());
        assert!(sync.sync_next_once().unwrap());
        assert!(!sync.sync_next_once().unwrap());
        assert_eq!(sync.status().pending_count, 0);
        assert!(sync.status().last_synced_at.is_some());
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.len(), 1);
        assert!(requests[0].starts_with(
            "PUT /api/desktop/v1/accounts/05c2de62-d548-42f6-9442-48d189a1a2b8/ranks/"
        ));
        assert!(
            requests[0]
                .to_ascii_lowercase()
                .contains("authorization: bearer old-access")
        );
        assert!(requests[0].contains("\"division\":3"));
    }

    #[test]
    fn rank_sync_accepts_duplicate_response() {
        let server = MockServer::start(vec!["{\"result\":\"duplicate\",\"revision\":1}"]);
        let temp = tempfile::tempdir().unwrap();
        let sync = sync_with_job(&server, temp.path());
        assert!(sync.sync_next_once().unwrap());
        let status = sync.status();
        assert_eq!(status.pending_count, 0, "{:?}", status.last_error);
    }

    #[test]
    fn rank_sync_refreshes_once_and_rotates_refresh_token() {
        let server = MockServer::start(vec![
            "401",
            "{\"access_token\":\"new-access\",\"refresh_token\":\"new-refresh\"}",
            "{\"result\":\"applied\",\"revision\":1}",
        ]);
        let temp = tempfile::tempdir().unwrap();
        let sync = sync_with_job(&server, temp.path());
        assert!(sync.sync_next_once().unwrap());
        assert_eq!(
            sync.status().pending_count,
            0,
            "{:?}",
            sync.status().last_error
        );
        let session = sync.inner.session.lock().unwrap();
        assert_eq!(session.access_token.as_deref(), Some("new-access"));
        assert_eq!(session.refresh_token.as_deref(), Some("new-refresh"));
        drop(session);
        let requests = server.requests.lock().unwrap();
        assert_eq!(requests.len(), 3);
        assert!(requests[1].starts_with("POST /api/desktop/v1/oauth/token"));
        assert!(requests[1].contains("grant_type=refresh_token"));
        assert!(
            requests[2]
                .to_ascii_lowercase()
                .contains("authorization: bearer new-access"),
            "{}",
            requests[2]
        );
        #[cfg(not(windows))]
        {
            let credential = std::fs::read_to_string(temp.path().join("credential.json")).unwrap();
            assert!(credential.contains("new-refresh"));
        }
    }

    #[test]
    fn rank_sync_reconciles_revision_conflict() {
        let server = MockServer::start(vec![
            "409 {\"error\":\"revision_conflict\",\"current_revision\":4}",
        ]);
        let temp = tempfile::tempdir().unwrap();
        let sync = sync_with_job(&server, temp.path());
        assert!(sync.sync_next_once().unwrap());
        let job = sync
            .store()
            .unwrap()
            .next_hwapex_outbox_job(&server.origin, "42", now_unix_ms())
            .unwrap()
            .unwrap();
        assert_eq!(job.revision, 5);
        assert_eq!(job.status, "pending");
        let payload: serde_json::Value = serde_json::from_str(&job.payload_json).unwrap();
        assert_eq!(payload["revision"], 5);
    }

    #[test]
    fn logged_out_and_idle_sync_make_no_requests() {
        let server = MockServer::start(vec![]);
        let temp = tempfile::tempdir().unwrap();
        let sync = HwapexSync::load(
            temp.path().join("review.sqlite"),
            temp.path().join("credential.json"),
            Some(server.origin.clone()),
            || {},
        )
        .unwrap();
        assert!(!sync.sync_next_once().unwrap());
        assert!(server.requests.lock().unwrap().is_empty());
    }

    #[test]
    fn hidden_cancels_callback_and_corrupt_credentials_stay_local() {
        let root = tempfile::tempdir().unwrap();
        let file = root.path().join("credential.json");
        std::fs::write(&file, b"not a credential").unwrap();
        let sync = HwapexSync::load(root.path().join("db"), file.clone(), None, || {}).unwrap();
        assert!(!sync.has_valid_session());
        assert!(file.with_extension("invalid").exists());
        assert!(sync.status().last_error.is_some());
        sync.inner.session.lock().unwrap().login_waiting = true;
        sync.hide(|| Ok(())).unwrap();
        assert!(sync.check_login(0).is_err());
        assert!(!sync.status().login_waiting);
        assert!(sync.login_start(|| false).is_err());
    }

    #[test]
    fn logout_rejects_stale_refresh_and_stale_file() {
        let root = tempfile::tempdir().unwrap();
        let server = MockServer::start(vec![r#"{}"#]);
        let sync = sync_with_job(&server, root.path());
        let tokens = || TokenResponse {
            access_token: "a".into(),
            refresh_token: "r".into(),
        };
        assert!(sync.commit_refresh(0, "other", tokens()).is_err());
        assert!(sync.hide(|| Ok(())).is_err());
        sync.logout();
        assert!(sync.commit_refresh(0, "old-refresh", tokens()).is_err());
        let file = &sync.inner.credential_path;
        write_credential(
            file,
            &StoredCredential {
                profile: profile(),
                refresh_token: "stale".into(),
                accounts: vec![],
            },
        )
        .unwrap();
        assert!(
            !HwapexSync::load(root.path().join("db"), file.clone(), None, || {})
                .unwrap()
                .has_valid_session()
        );
    }

    #[test]
    fn stale_job_is_not_sent_after_a_binding_change() {
        let root = tempfile::tempdir().unwrap();
        let server = MockServer::start(vec![]);
        let sync = sync_with_job(&server, root.path());
        let (origin, user) = sync.identity().unwrap();
        let mut db = sync.store().unwrap();
        let job = db
            .next_hwapex_outbox_job(&origin, &user, now_unix_ms())
            .unwrap()
            .unwrap();
        let mut binding = db.hwapex_bindings(&origin, &user).unwrap().remove(0);
        binding.remote_account_id = "replacement".into();
        db.upsert_hwapex_binding(&binding).unwrap();
        assert!(
            sync.authorized(Method::PUT, "test", None, Some(&job))
                .is_err()
        );
        assert!(server.requests.lock().unwrap().is_empty());
    }
}
