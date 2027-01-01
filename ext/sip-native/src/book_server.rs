/**
 * [INPUT]: bilibili::playback 续签已登记的播放流。book_source 读取在线书。transport 限制自定义书源的网络请求。book_fonts 核实受管路径。font_catalog 提供已校验的预览字节。depends on tokio::net::TcpListener, tokio::io, book_db::BookDb, system_fonts::resolve_system_font_path, hackerbooks::cover, assets/book-engine/, assets/fonts/ 和 Joka 离线脚本
 * [OUTPUT]: B 站播放流拒绝访问时用原请求头重试一次。 按令牌返回在线书清单和章节。自定义代理仅访问启用书源的原站。小红书两类图床共用来源标头。/fonts/catalog/ 只读本次预览，校验会话令牌。提供 /fonts/system/ 本机白名单字体直出、/vault-asset（含视频 MIME、HEAD 与 HTTP Range 206）、/img-proxy 防盗链图片代理（微博/X/公众号）、/site-favicon 网站图标磁盘缓存代理、/discover-avatar 微信公众号与社交平台真实头像磁盘缓存代理（含 8 路并发限流与 30 天/6 小时 TTL）与 /yt-embed（双栈 127.0.0.1+[::1] 绑定、strict-origin-when-cross-origin Referrer-Policy、无边框 yt-shield 交互层与 YT.Player 双向控制桥）。exports BookAssetServer serving embedded offline book engine, fonts, covers, and HTTP Range-streamed book files on localhost/127.0.0.1
 * [POS]: Zero-CORS local loopback HTTP server powering WKWebView book canvas and native Bookshelf cover images
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
use crate::book_db::BookDb;
use anyhow::Result;
use parking_lot::Mutex;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};

const ENGINE_HTML: &[u8] = include_bytes!("../assets/book-engine/index.html");
const ENGINE_JS_GZ: &[u8] = include_bytes!("../assets/book-engine/book-engine.js.gz");
const ENGINE_CSS: &[u8] = include_bytes!("../assets/book-engine/book-engine.css");
const JOKA_JS_GZ: &[u8] = include_bytes!("../assets/sip-joka.js.gz");
const INFOGRAPHIC_JS_GZ: &[u8] = include_bytes!("../assets/infographic.min.js.gz");
pub(crate) const SIP_LOGO_PNG: &[u8] = include_bytes!("../../../assets/sip-logo.png");
const LUMINARY_AVATAR_DYP: &[u8] = include_bytes!("../assets/luminary-avatars/duan-yongping.jpg");
const LUMINARY_AVATAR_ZYM: &[u8] = include_bytes!("../assets/luminary-avatars/zhang-yiming.jpg");

const MAC_SAFARI_UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/18.6 Safari/605.1.15";

pub(crate) fn next_accept_backoff_ms(consecutive_errors: u32) -> u64 {
    let shift = consecutive_errors.saturating_sub(1).min(4);
    (100u64 << shift).min(1000)
}

pub struct BookAssetServer {
    pub port: u16,
    pub token: String,
    vault_roots: Arc<Mutex<Vec<String>>>,
}

impl BookAssetServer {
    pub fn start(
        rt: &tokio::runtime::Runtime,
        book_db: Arc<Mutex<BookDb>>,
        data_dir: PathBuf,
    ) -> Result<Self> {
        let token = format!(
            "{:x}{:x}",
            chrono::Utc::now().timestamp_nanos_opt().unwrap_or(1),
            std::process::id()
        );
        let vault_roots: Arc<Mutex<Vec<String>>> = Arc::new(Mutex::new(Vec::new()));
        let tok_clone = token.clone();
        let roots_clone = Arc::clone(&vault_roots);
        let port = rt.block_on(async move {
            let listener = TcpListener::bind("127.0.0.1:0").await?;
            let port = listener.local_addr()?.port();
            let listener_v6 = TcpListener::bind(("::1", port)).await.ok();
            let spawn_accept = |l: TcpListener| {
                let db = Arc::clone(&book_db);
                let tok = tok_clone.clone();
                let roots = Arc::clone(&roots_clone);
                let dir = data_dir.clone();
                tokio::spawn(async move {
                    let mut accept_err_streak = 0u32;
                    loop {
                        match l.accept().await {
                            Ok((stream, _)) => {
                                accept_err_streak = 0;
                                let db = Arc::clone(&db);
                                let tok = tok.clone();
                                let roots = Arc::clone(&roots);
                                let dir = dir.clone();
                                tokio::spawn(async move {
                                    let _ = handle_conn(stream, port, db, &tok, roots, dir).await;
                                });
                            }
                            Err(err) => {
                                accept_err_streak = accept_err_streak.saturating_add(1);
                                let delay = next_accept_backoff_ms(accept_err_streak);
                                if accept_err_streak == 1 || accept_err_streak % 20 == 0 {
                                    crate::watchdog::record_breadcrumb("net:accept_err", Some(&err.to_string()));
                                }
                                tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                            }
                        }
                    }
                });
            };
            spawn_accept(listener);
            if let Some(v6) = listener_v6 {
                spawn_accept(v6);
            }
            Ok::<u16, anyhow::Error>(port)
        })?;
        Ok(Self {
            port,
            token,
            vault_roots,
        })
    }

    pub fn noop() -> Self {
        Self {
            port: 0,
            token: String::new(),
            vault_roots: Arc::new(Mutex::new(Vec::new())),
        }
    }

    pub fn set_vault_roots(&self, roots: Vec<String>) {
        *self.vault_roots.lock() = roots;
    }

    pub fn base_url(&self) -> String {
        format!("http://127.0.0.1:{}", self.port)
    }

    pub fn engine_url(&self) -> String {
        format!("http://127.0.0.1:{}/engine/index.html?token={}", self.port, self.token)
    }

    pub fn book_url(&self, book_id: &str) -> String {
        format!(
            "http://127.0.0.1:{}/book/{}?token={}",
            self.port,
            urlencoding::encode(book_id),
            self.token
        )
    }

    pub fn legado_manifest_url(&self, book_id: &str) -> String {
        format!(
            "http://127.0.0.1:{}/legado-manifest/{}?token={}",
            self.port,
            urlencoding::encode(book_id),
            self.token
        )
    }

    pub fn cover_url(&self, book_id: &str) -> String {
        format!(
            "http://127.0.0.1:{}/cover/{}",
            self.port,
            urlencoding::encode(book_id)
        )
    }

    pub fn audio_url(&self, book_id: &str) -> String {
        format!(
            "http://127.0.0.1:{}/book-audio/{}?token={}",
            self.port,
            urlencoding::encode(book_id),
            self.token
        )
    }

    pub fn proxy_image_url(&self, raw_url: &str) -> String {
        format!(
            "http://127.0.0.1:{}/img-proxy?url={}&token={}",
            self.port,
            urlencoding::encode(raw_url),
            self.token
        )
    }

    pub fn cached_thumb_url(&self, raw_url: &str) -> String {
        let trimmed = raw_url.trim();
        if trimmed.is_empty()
            || trimmed.starts_with("http://127.0.0.1:")
            || !is_allowed_luminary_thumb_url(trimmed)
        {
            return trimmed.to_string();
        }
        format!(
            "http://127.0.0.1:{}/luminary-thumb?url={}&token={}",
            self.port,
            urlencoding::encode(trimmed),
            self.token
        )
    }

    pub fn luminary_avatar_url(&self, file: &str) -> String {
        format!(
            "http://127.0.0.1:{}/luminary-avatar/{}",
            self.port,
            file.trim_start_matches('/')
        )
    }

    pub fn site_favicon_url(&self, host: &str) -> Option<String> {
        let h = host.trim().to_ascii_lowercase();
        if !is_valid_favicon_host(&h) {
            return None;
        }
        Some(format!(
            "http://127.0.0.1:{}/site-favicon?host={}&token={}",
            self.port,
            urlencoding::encode(&h),
            self.token
        ))
    }

    pub fn discover_wechat_avatar_url(&self, feed_url: &str) -> Option<String> {
        let key = extract_bestblogs_wechat_hash(feed_url)?;
        Some(format!(
            "http://127.0.0.1:{}/discover-avatar?platform=wechat&key={}&token={}",
            self.port,
            urlencoding::encode(&key),
            self.token
        ))
    }

    pub fn discover_social_avatar_url(
        &self,
        platform: &str,
        handle: &str,
        input_url: &str,
    ) -> Option<String> {
        let pf = platform.trim().to_ascii_lowercase();
        if pf == "hn" {
            return self.site_favicon_url("news.ycombinator.com");
        }
        let key = extract_social_avatar_key(&pf, handle, input_url)?;
        Some(format!(
            "http://127.0.0.1:{}/discover-avatar?platform={}&key={}&token={}",
            self.port,
            urlencoding::encode(&pf),
            urlencoding::encode(&key),
            self.token
        ))
    }

    pub fn proxy_media_url(&self, raw_url: &str, leaf: &str) -> String {
        let safe_leaf = if leaf.trim().is_empty() { "video.mp4" } else { leaf.trim() };
        format!(
            "http://127.0.0.1:{}/media-proxy/{}?token={}&url={}",
            self.port,
            safe_leaf,
            self.token,
            urlencoding::encode(raw_url)
        )
    }
}

fn host_matches(host: &str, domain: &str) -> bool {
    host == domain
        || (host.len() > domain.len()
            && host.ends_with(domain)
            && host.as_bytes()[host.len() - domain.len() - 1] == b'.')
}

// -- 扩展书源只能增加自己的来源。页面传入的 ref 不能放宽站点限制。 --
fn source_proxy_origin(db: &BookDb, target: &reqwest::Url) -> Option<String> {
    let origin = target.origin().ascii_serialization();
    let mut stmt = db.conn().prepare("SELECT source_url FROM legado_sources WHERE enabled = 1").ok()?;
    let mut sources = stmt.query_map([], |row| row.get::<_, String>(0)).ok()?;
    sources.any(|row| row.is_ok_and(|url| crate::book_source::transport::same_origin(&url, target)))
        .then(|| format!("{origin}/"))
}

async fn proxy_connection(
    book_db: &Arc<Mutex<BookDb>>,
    target_url: &str,
    media: bool,
) -> Option<(String, reqwest::Client)> {
    if let Some(referer) = allowed_proxy_referer(target_url) {
        let http = if media { crate::http_client::stream_client() } else { crate::http_client::client() };
        return Some((referer.to_owned(), http));
    }
    let target = crate::book_source::transport::validate_safe_url(target_url).ok()?;
    let origin = source_proxy_origin(&book_db.lock(), &target)?;
    let http = crate::book_source::transport::client_for(&target).await.ok()?;
    Some((origin, http))
}

pub(crate) fn allowed_proxy_referer(url: &str) -> Option<&'static str> {
    let parsed = reqwest::Url::parse(url).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    if ["sinaimg.cn", "weibo.cn", "weibocdn.com", "weibo.com", "miaopai.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://weibo.com/");
    }
    if ["twimg.com", "x.com", "twitter.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://x.com/");
    }
    if ["qpic.cn", "qlogo.cn"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://mp.weixin.qq.com/");
    }
    if ["bsky.app", "bsky.network"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://bsky.app/");
    }
    if ["ruguoapp.com", "okjike.com", "jike.city", "jellow.site"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://web.okjike.com/");
    }
    if ["xhscdn.com", "rednotecdn.com", "xiaohongshu.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://www.xiaohongshu.com/");
    }
    // Keep TED media/thumbnail domains before generic CDN rules (e.g. akamaized.net for Bilibili).
    if ["ted.com", "tedcdn.com", "talkstar-assets.s3.amazonaws.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://www.ted.com/");
    }
    if [
        "bilivideo.com",
        "bilivideo.cn",
        "hdslb.com",
        "akamaized.net",
        "szbdyd.com",
    ]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://www.bilibili.com/");
    }
    if ["cdninstagram.com", "fbcdn.net", "threads.net"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://www.threads.net/");
    }
    if ["zhimg.com", "zhihu.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://www.zhihu.com/");
    }
    if ["xyzcdn.net", "xiaoyuzhoufm.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://www.xiaoyuzhoufm.com/");
    }
    if ["redd.it", "redditmedia.com", "redditstatic.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://www.reddit.com/");
    }
    if ["githubusercontent.com", "githubassets.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://github.com/");
    }
    if ["v2ex.co", "v2ex.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://www.v2ex.com/");
    }
    if ["doubanio.com", "douban.com"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        return Some("https://book.douban.com/");
    }
    if host_matches(&host, "pximg.net") {
        return Some("https://www.pixiv.net/");
    }
    None
}

fn build_media_proxy_path(abs_url: &str, token: &str) -> String {
    let path_low = reqwest::Url::parse(abs_url)
        .map(|u| u.path().to_ascii_lowercase())
        .unwrap_or_else(|_| abs_url.to_ascii_lowercase());
    let leaf = if path_low.ends_with(".m3u8") {
        "playlist.m3u8"
    } else if path_low.ends_with(".ts") {
        "seg.ts"
    } else if path_low.ends_with(".m4s") {
        "seg.m4s"
    } else if path_low.ends_with(".aac") {
        "seg.aac"
    } else if path_low.ends_with(".key") {
        "seg.key"
    } else {
        "stream.mp4"
    };
    format!(
        "/media-proxy/{leaf}?token={token}&url={}",
        urlencoding::encode(abs_url)
    )
}

fn resolve_m3u8_target(base: Option<&reqwest::Url>, raw: &str, token: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let abs = if trimmed.starts_with("http://") || trimmed.starts_with("https://") {
        trimmed.to_string()
    } else if let Some(b) = base {
        b.join(trimmed)
            .map(|u| u.to_string())
            .unwrap_or_else(|_| trimmed.to_string())
    } else {
        trimmed.to_string()
    };
    if allowed_proxy_referer(&abs).is_some() {
        build_media_proxy_path(&abs, token)
    } else {
        abs
    }
}

fn rewrite_m3u8_playlist(body: &str, base_url: &str, token: &str) -> String {
    let base = reqwest::Url::parse(base_url).ok();
    let mut out = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            out.push(line.to_string());
            continue;
        }
        if trimmed.starts_with('#') {
            if let Some(mut pos) = line.find("URI=\"") {
                let mut rebuilt = String::new();
                let mut rest = line;
                loop {
                    rebuilt.push_str(&rest[..pos + 5]);
                    let after_open = &rest[pos + 5..];
                    if let Some(close_idx) = after_open.find('"') {
                        let raw_uri = &after_open[..close_idx];
                        rebuilt.push_str(&resolve_m3u8_target(base.as_ref(), raw_uri, token));
                        rebuilt.push('"');
                        rest = &after_open[close_idx + 1..];
                        if let Some(next_pos) = rest.find("URI=\"") {
                            pos = next_pos;
                        } else {
                            rebuilt.push_str(rest);
                            break;
                        }
                    } else {
                        rebuilt.push_str(after_open);
                        break;
                    }
                }
                out.push(rebuilt);
            } else {
                out.push(line.to_string());
            }
            continue;
        }
        out.push(resolve_m3u8_target(base.as_ref(), trimmed, token));
    }
    let mut joined = out.join("\n");
    if body.ends_with('\n') && !joined.ends_with('\n') {
        joined.push('\n');
    }
    joined
}

fn is_valid_youtube_id(id: &str) -> bool {
    id.len() == 11 && id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_')
}

fn build_youtube_embed_html(video_id: &str, start_sec: u64, autoplay: bool, rate: f64) -> Option<String> {
    if !is_valid_youtube_id(video_id) {
        return None;
    }
    let clamped_rate = if rate.is_finite() { rate.clamp(0.5, 2.0) } else { 1.0 };
    let auto_str = if autoplay { "1" } else { "0" };
    Some(format!(
        r#"<!doctype html>
<html lang="zh-CN">
<head>
<meta charset="utf-8" />
<meta name="viewport" content="width=device-width,initial-scale=1" />
<meta name="referrer" content="strict-origin-when-cross-origin" />
<style>
  html, body {{ margin: 0; padding: 0; width: 100%; height: 100%; background: #090908; border: 0; overflow: hidden; }}
  #yt-stage {{ position: absolute; left: 50%; top: 50%; width: min(100vw, 177.78vh); height: min(56.25vw, 100vh); transform: translate(-50%, -50%); overflow: hidden; background: #090908; }}
  #yt-root {{ position: absolute; inset: 0; width: 100%; height: 100%; overflow: hidden; }}
  #yt-root iframe {{ position: absolute; left: 0; top: -64px; width: 100%; height: calc(100% + 128px); border: 0; display: block; }}
  #yt-shield {{ position: fixed; inset: 0; z-index: 5; cursor: pointer; background: transparent; }}
</style>
</head>
<body>
<div id="yt-stage"><div id="yt-root"></div></div>
<div id="yt-shield" tabindex="0"></div>
<script>
(function() {{
  var VIDEO_ID = "{video_id}";
  var START_SEC = {start_sec};
  var AUTOPLAY = {auto_str};
  var RATE = {clamped_rate};
  var hosts = ["https://www.youtube.com", "https://www.youtube-nocookie.com"];
  var hostIdx = 0;
  var player = null;
  var ready = false;
  var started = false;
  var disposed = false;
  var pollTimer = null;
  var readyTimer = null;
  var autoplayTimer = null;
  var desiredRate = RATE;
  var desiredVol = 100;
  var desiredMuted = false;

  function post(payload) {{
    try {{
      if (window.nsh && typeof window.nsh.postMessage === "function") {{
        window.nsh.postMessage(JSON.stringify(payload));
      }}
    }} catch (_) {{}}
  }}

  function hideCaptions() {{
    try {{
      if (player && typeof player.setOption === "function") {{
        player.setOption("captions", "track", {{}});
      }}
      if (player && typeof player.unloadModule === "function") {{
        player.unloadModule("captions");
        player.unloadModule("cc");
      }}
    }} catch (_) {{}}
  }}

  function clearTimers() {{
    if (pollTimer) {{ clearInterval(pollTimer); pollTimer = null; }}
    if (readyTimer) {{ clearTimeout(readyTimer); readyTimer = null; }}
    if (autoplayTimer) {{ clearTimeout(autoplayTimer); autoplayTimer = null; }}
  }}

  function applyPrefs() {{
    try {{ if (player && typeof player.setPlaybackRate === "function") player.setPlaybackRate(desiredRate); }} catch (_) {{}}
    try {{
      if (player && typeof player.setVolume === "function") {{
        player.setVolume(desiredVol);
        if (desiredMuted) player.mute(); else player.unMute();
      }}
    }} catch (_) {{}}
  }}

  function mountPlayer() {{
    if (disposed) return;
    clearTimers();
    ready = false;
    var root = document.getElementById("yt-root");
    if (!root) return;
    try {{ if (player && typeof player.destroy === "function") player.destroy(); }} catch (_) {{}}
    player = null;
    root.innerHTML = "";
    var iframe = document.createElement("iframe");
    iframe.referrerPolicy = "strict-origin-when-cross-origin";
    iframe.allow = "accelerometer; autoplay; clipboard-write; encrypted-media; gyroscope; picture-in-picture; web-share; fullscreen";
    iframe.allowFullscreen = true;
    var origin = (location.origin && location.origin !== "null") ? location.origin : "https://ai.qiaomu.sip";
    var params = new URLSearchParams({{
      enablejsapi: "1",
      playsinline: "1",
      controls: "0",
      disablekb: "1",
      fs: "0",
      rel: "0",
      modestbranding: "1",
      cc_load_policy: "0",
      iv_load_policy: "3",
      autoplay: AUTOPLAY ? "1" : "0",
      start: String(Math.max(0, Math.floor(START_SEC))),
      origin: origin,
      widget_referrer: origin
    }});
    iframe.src = hosts[hostIdx] + "/embed/" + VIDEO_ID + "?" + params.toString();
    root.appendChild(iframe);

    readyTimer = setTimeout(function() {{
      if (!ready && !disposed) post({{ type: "error", code: "timeout" }});
    }}, 20000);

    player = new window.YT.Player(iframe, {{
      events: {{
        onReady: function() {{
          if (disposed) return;
          ready = true;
          clearTimeout(readyTimer);
          readyTimer = null;
          hideCaptions();
          applyPrefs();
          var dur = 0;
          try {{ dur = Number(player.getDuration()) || 0; }} catch (_) {{}}
          post({{ type: "ready", duration: dur }});
          if (AUTOPLAY) {{
            try {{ player.playVideo(); }} catch (_) {{}}
            autoplayTimer = setTimeout(function() {{
              if (disposed || !player || !ready || started) return;
              try {{
                var st = typeof player.getPlayerState === "function" ? player.getPlayerState() : -1;
                if (st === -1 || st === 5) player.playVideo();
              }} catch (_) {{}}
            }}, 3500);
          }}
          pollTimer = setInterval(function() {{
            if (disposed || !player || !ready) return;
            try {{
              var ct = player.getCurrentTime();
              var d = Number(player.getDuration()) || 0;
              if (typeof ct === "number" && isFinite(ct) && (started || ct > 0)) {{
                post({{ type: "time", currentTime: ct, duration: d }});
              }}
            }} catch (_) {{}}
          }}, 250);
        }},
        onStateChange: function(e) {{
          if (disposed) return;
          if (e.data === 1 || e.data === 2 || e.data === 3) started = true;
          if (e.data === 1) {{
            hideCaptions();
            applyPrefs();
          }}
          var ct = 0, d = 0;
          try {{ ct = Number(player.getCurrentTime()) || 0; }} catch (_) {{}}
          try {{ d = Number(player.getDuration()) || 0; }} catch (_) {{}}
          post({{ type: "state", state: e.data, currentTime: ct, duration: d }});
        }},
        onError: function(e) {{
          if (disposed) return;
          clearTimeout(readyTimer);
          readyTimer = null;
          var code = e && e.data;
          if ((code === 152 || code === 153) && hostIdx === 0) {{
            hostIdx = 1;
            post({{ type: "host-switch", host: "youtube-nocookie" }});
            mountPlayer();
            return;
          }}
          post({{ type: "error", code: code }});
        }}
      }}
    }});
  }}

  var shield = document.getElementById("yt-shield");
  if (shield) {{
    var lastMoveAt = 0;
    shield.addEventListener("click", function(e) {{
      e.preventDefault();
      if (e.detail === 1) post({{ type: "surface-click" }});
    }});
    shield.addEventListener("dblclick", function(e) {{
      e.preventDefault();
      post({{ type: "surface-dblclick" }});
    }});
    shield.addEventListener("contextmenu", function(e) {{
      e.preventDefault();
    }});
    shield.addEventListener("mousemove", function() {{
      var now = Date.now();
      if (now - lastMoveAt >= 150) {{
        lastMoveAt = now;
        post({{ type: "surface-move" }});
      }}
    }});
    shield.addEventListener("keydown", function(e) {{
      var k = e.key;
      if (k === " " || k === "f" || k === "F" || k === "Escape" || k === "ArrowLeft" || k === "ArrowRight" || k === "m" || k === "M" || k === "c" || k === "C") {{
        e.preventDefault();
        post({{ type: "key", key: k }});
      }}
    }});
  }}

  window.__sipYtCmd = function(cmd) {{
    if (!cmd || disposed) return;
    if (cmd.type === "destroy") {{
      teardown();
      return;
    }}
    if (!player || !ready) return;
    try {{
      switch (cmd.type) {{
        case "play": player.playVideo(); break;
        case "pause": player.pauseVideo(); break;
        case "seek":
          var sec = Math.max(0, Number(cmd.seconds) || 0);
          START_SEC = sec;
          player.seekTo(sec, true);
          break;
        case "setRate":
          desiredRate = Math.min(2, Math.max(0.5, Number(cmd.rate) || 1));
          player.setPlaybackRate(desiredRate);
          break;
        case "setVolume":
          desiredVol = Math.round(Math.min(1, Math.max(0, Number(cmd.volume))) * 100);
          desiredMuted = !!cmd.muted;
          player.setVolume(desiredVol);
          if (desiredMuted) player.mute(); else player.unMute();
          break;
        case "setQuality":
          if (cmd.quality && typeof player.setPlaybackQualityRange === "function") {{
            if (cmd.quality === "auto") player.setPlaybackQualityRange("small", "hd2160");
            else {{
              player.setPlaybackQualityRange(cmd.quality, "hd2160");
              if (typeof player.setPlaybackQuality === "function") player.setPlaybackQuality(cmd.quality);
            }}
          }}
          break;
      }}
    }} catch (_) {{}}
  }};

  function teardown() {{
    disposed = true;
    clearTimers();
    try {{ if (player && typeof player.destroy === "function") player.destroy(); }} catch (_) {{}}
    player = null;
    try {{
      var root = document.getElementById("yt-root");
      if (root) root.innerHTML = "";
    }} catch (_) {{}}
  }}
  window.addEventListener("pagehide", teardown);
  window.addEventListener("beforeunload", teardown);

  window.onYouTubeIframeAPIReady = mountPlayer;
  var s = document.createElement("script");
  s.async = true;
  s.src = "https://www.youtube.com/iframe_api";
  s.onerror = function() {{
    clearTimers();
    post({{ type: "error", code: "api-load" }});
  }};
  document.head.appendChild(s);
}})();
</script>
</body>
</html>"#
    ))
}

fn parse_query_param(query: &str, key: &str) -> Option<String> {
    for pair in query.split('&') {
        let (k, v) = pair.split_once('=').unwrap_or((pair, ""));
        if k == key {
            return Some(urlencoding::decode(v).unwrap_or_default().into_owned());
        }
    }
    None
}

fn format_cors_headers(allowed_origin: Option<&str>) -> String {
    match allowed_origin {
        Some(origin) => format!("Access-Control-Allow-Origin: {origin}\r\nVary: Origin\r\n"),
        None => "Vary: Origin\r\n".to_string(),
    }
}

pub(crate) fn is_allowed_luminary_thumb_url(url: &str) -> bool {
    let Ok(parsed) = reqwest::Url::parse(url.trim()) else {
        return false;
    };
    if !matches!(parsed.scheme(), "http" | "https") {
        return false;
    }
    let host = parsed.host_str().unwrap_or("").to_ascii_lowercase();
    if host.is_empty() {
        return false;
    }
    [
        "i.ytimg.com",
        "img.youtube.com",
        "yt3.ggpht.com",
        "googleusercontent.com",
        "hdslb.com",
        "mzstatic.com",
        "silicon-valley.tech",
        "elon.qiaomu.ai",
        "qiaomu.ai",
        "wikimedia.org",
        "doubanio.com",
        "douban.com",
        "openlibrary.org",
        "archive.org",
        "tedcdn.com",
        "talkstar-photos.s3.amazonaws.com",
        "talkstar-assets.s3.amazonaws.com",
        "forbes.com",
        "pbs.twimg.com",
        "cdn.bsky.app",
        "xyzcdn.net",
        "xiaoyuzhoufm.com",
        "cloudfront.net",
        "imgix.net",
        "simplecastcdn.com",
        "megaphone.fm",
    ]
    .iter()
    .any(|d| host_matches(&host, d))
}

const FAVICON_POS_TTL_SECS: u64 = 30 * 86_400;
const FAVICON_NEG_TTL_SECS: u64 = 7 * 86_400;
const FAVICON_MIN_BYTES: usize = 16;
const FAVICON_MAX_BYTES: usize = 262_144;

pub(crate) fn is_valid_favicon_host(host: &str) -> bool {
    if host.len() < 3 || host.len() > 253 {
        return false;
    }
    if !host.contains('.')
        || host.starts_with('.')
        || host.ends_with('.')
        || host.starts_with('-')
        || host.ends_with('-')
        || host.contains("..")
    {
        return false;
    }
    if !host
        .bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'.' || b == b'-')
    {
        return false;
    }
    if host.parse::<std::net::IpAddr>().is_ok() {
        return false;
    }
    if matches!(
        host,
        "localhost" | "mp.weixin.qq.com" | "feedburner.com" | "feeds.feedburner.com"
    ) || host.ends_with(".local")
        || host.ends_with(".internal")
        || host.ends_with(".localhost")
    {
        return false;
    }
    true
}

fn favicon_cache_dir() -> PathBuf {
    let cache_dir = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Caches/sip-favicons"))
        .unwrap_or_else(|| std::env::temp_dir().join("sip-favicons"));
    let _ = std::fs::create_dir_all(&cache_dir);
    cache_dir
}

fn favicon_cache_key(host: &str) -> String {
    let key = crate::book_db::sha256_bytes(host.as_bytes());
    key[..24.min(key.len())].to_string()
}

fn is_file_fresh(path: &Path, max_age_secs: u64) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    let Ok(modified) = meta.modified() else {
        return false;
    };
    std::time::SystemTime::now()
        .duration_since(modified)
        .map(|age| age.as_secs() < max_age_secs)
        .unwrap_or(false)
}

enum FaviconCacheEntry {
    Hit(Vec<u8>, String),
    Miss,
    Expired,
}

fn read_favicon_cache(cache_dir: &Path, host: &str) -> FaviconCacheEntry {
    let short = favicon_cache_key(host);
    let img_path = cache_dir.join(format!("{short}.img"));
    let mime_path = cache_dir.join(format!("{short}.mime"));
    if is_file_fresh(&img_path, FAVICON_POS_TTL_SECS) {
        if let Ok(bytes) = std::fs::read(&img_path) {
            if !bytes.is_empty() {
                let ct = std::fs::read_to_string(&mime_path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| s.starts_with("image/"))
                    .unwrap_or_else(|| "image/png".to_string());
                return FaviconCacheEntry::Hit(bytes, ct);
            }
        }
    }
    let miss_path = cache_dir.join(format!("{short}.miss"));
    if is_file_fresh(&miss_path, FAVICON_NEG_TTL_SECS) {
        return FaviconCacheEntry::Miss;
    }
    FaviconCacheEntry::Expired
}

fn write_favicon_cache_hit(cache_dir: &Path, host: &str, bytes: &[u8], mime: &str) {
    let short = favicon_cache_key(host);
    let tmp = cache_dir.join(format!("{short}.tmp"));
    let img_path = cache_dir.join(format!("{short}.img"));
    let mime_path = cache_dir.join(format!("{short}.mime"));
    let miss_path = cache_dir.join(format!("{short}.miss"));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &img_path);
        let _ = std::fs::write(&mime_path, mime.as_bytes());
        let _ = std::fs::remove_file(&miss_path);
    }
}

fn write_favicon_cache_miss(cache_dir: &Path, host: &str) {
    let short = favicon_cache_key(host);
    let miss_path = cache_dir.join(format!("{short}.miss"));
    let _ = std::fs::write(&miss_path, b"");
}

fn detect_favicon_mime(bytes: &[u8], content_type: &str) -> Option<String> {
    if bytes.len() < FAVICON_MIN_BYTES || bytes.len() > FAVICON_MAX_BYTES {
        return None;
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some("image/x-icon".to_string());
    }
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        return Some("image/png".to_string());
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg".to_string());
    }
    if bytes.starts_with(b"GIF8") {
        return Some("image/gif".to_string());
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some("image/webp".to_string());
    }
    let ct = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if ct == "image/svg+xml" || !ct.starts_with("image/") {
        return None;
    }
    let first_non_ws = bytes.iter().copied().find(|b| !b.is_ascii_whitespace());
    if first_non_ws == Some(b'<') {
        return None;
    }
    Some(ct)
}

async fn fetch_favicon_candidate(url: &str, timeout_secs: u64) -> Option<(Vec<u8>, String)> {
    let http = crate::http_client::client();
    let resp = http
        .get(url)
        .header("User-Agent", MAC_SAFARI_UA)
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = resp.bytes().await.ok()?;
    let mime = detect_favicon_mime(&bytes, &ct)?;
    Some((bytes.to_vec(), mime))
}

// ── Discover Avatar Disk Cache & Platform Resolvers ──────────────────────────

const AVATAR_POS_TTL_SECS: u64 = 30 * 24 * 3600;
const AVATAR_NEG_TTL_SECS: u64 = 6 * 3600;
const AVATAR_MIN_BYTES: usize = 64;
const AVATAR_MAX_BYTES: usize = 2 * 1024 * 1024;
const MOBILE_SAFARI_UA: &str = "Mozilla/5.0 (iPhone; CPU iPhone OS 17_5 like Mac OS X) AppleWebKit/605.1.15 (KHTML, like Gecko) Version/17.5 Mobile/15E148 Safari/604.1";

static DISCOVER_AVATAR_SEMAPHORE: once_cell::sync::Lazy<tokio::sync::Semaphore> =
    once_cell::sync::Lazy::new(|| tokio::sync::Semaphore::new(8));

pub(crate) fn extract_bestblogs_wechat_hash(feed_url: &str) -> Option<String> {
    let trimmed = feed_url.trim();
    let rest = trimmed
        .strip_prefix("https://wechat2rss.bestblogs.dev/feed/")
        .or_else(|| trimmed.strip_prefix("http://wechat2rss.bestblogs.dev/feed/"))?;
    let hash = rest.strip_suffix(".xml")?;
    if hash.len() == 40 && hash.bytes().all(|b| b.is_ascii_hexdigit()) {
        Some(hash.to_ascii_lowercase())
    } else {
        None
    }
}

fn parsed_path_segments(input_url: &str) -> Option<(String, Vec<String>)> {
    let parsed = reqwest::Url::parse(input_url.trim()).ok()?;
    if !matches!(parsed.scheme(), "http" | "https") {
        return None;
    }
    let host = parsed.host_str()?.to_ascii_lowercase();
    let segs: Vec<String> = parsed
        .path_segments()
        .map(|it| it.filter(|s| !s.is_empty()).map(|s| s.to_string()).collect())
        .unwrap_or_default();
    Some((host, segs))
}

pub(crate) fn is_valid_discover_avatar_key(platform: &str, key: &str) -> bool {
    let k = key.trim();
    if k.is_empty() || k.contains("..") || k.contains('/') || k.contains('\\') {
        return false;
    }
    match platform {
        "wechat" => k.len() == 40 && k.bytes().all(|b| b.is_ascii_hexdigit()),
        "x" => (1..=32).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
        "github" => (1..=39).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-'),
        "bluesky" => (1..=128).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')),
        "bilibili" | "weibo" => (1..=20).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_digit()),
        "zhihu" => (1..=64).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'.' | b'_' | b'-')),
        "reddit" => (1..=40).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'_'),
        "pinterest" => (1..=64).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        "jike" => (1..=64).contains(&k.len()) && k.bytes().all(|b| b.is_ascii_alphanumeric() || matches!(b, b'_' | b'-')),
        _ => false,
    }
}

pub(crate) fn extract_social_avatar_key(platform: &str, handle: &str, input_url: &str) -> Option<String> {
    let h = handle.trim();
    let candidate = match platform {
        "x" => {
            let from_handle = h.trim_start_matches('@').trim();
            if is_valid_discover_avatar_key("x", from_handle) {
                Some(from_handle.to_ascii_lowercase())
            } else {
                parsed_path_segments(input_url).and_then(|(host, segs)| {
                    if host_matches(&host, "x.com") || host_matches(&host, "twitter.com") {
                        segs.into_iter().next().map(|s| s.trim_start_matches('@').to_ascii_lowercase())
                    } else {
                        None
                    }
                })
            }
        }
        "github" => {
            if h.to_ascii_lowercase().starts_with("trending") {
                Some("github".to_string())
            } else if let Some((owner, _)) = h.split_once('/') {
                let owner = owner.trim().trim_start_matches('@');
                if is_valid_discover_avatar_key("github", owner) {
                    Some(owner.to_string())
                } else {
                    None
                }
            } else {
                parsed_path_segments(input_url).and_then(|(host, segs)| {
                    if host_matches(&host, "github.com") {
                        let first = segs.first()?.as_str();
                        if first.eq_ignore_ascii_case("trending") {
                            Some("github".to_string())
                        } else {
                            Some(first.to_string())
                        }
                    } else {
                        None
                    }
                })
            }
        }
        "bluesky" => {
            let from_handle = h.trim_start_matches('@').trim();
            if is_valid_discover_avatar_key("bluesky", from_handle) {
                Some(from_handle.to_ascii_lowercase())
            } else {
                parsed_path_segments(input_url).and_then(|(host, segs)| {
                    if host_matches(&host, "bsky.app") && segs.len() >= 2 && segs[0] == "profile" {
                        Some(segs[1].trim_start_matches('@').to_ascii_lowercase())
                    } else {
                        None
                    }
                })
            }
        }
        "bilibili" => {
            let from_handle = h.strip_prefix("bili:").unwrap_or(h).trim();
            if is_valid_discover_avatar_key("bilibili", from_handle) {
                Some(from_handle.to_string())
            } else {
                parsed_path_segments(input_url).and_then(|(host, segs)| {
                    if host_matches(&host, "space.bilibili.com") {
                        segs.into_iter().next()
                    } else {
                        None
                    }
                })
            }
        }
        "weibo" => {
            let from_handle = h.strip_prefix("uid:").unwrap_or(h).trim();
            if is_valid_discover_avatar_key("weibo", from_handle) {
                Some(from_handle.to_string())
            } else {
                parsed_path_segments(input_url).and_then(|(host, segs)| {
                    if host_matches(&host, "weibo.com") || host_matches(&host, "weibo.cn") || host_matches(&host, "m.weibo.cn") {
                        if segs.len() >= 2 && segs[0] == "u" {
                            Some(segs[1].clone())
                        } else {
                            segs.into_iter().next()
                        }
                    } else {
                        None
                    }
                })
            }
        }
        "zhihu" => parsed_path_segments(input_url).and_then(|(host, segs)| {
            if host_matches(&host, "zhihu.com") && segs.len() >= 2 && (segs[0] == "people" || segs[0] == "org") {
                Some(segs[1].clone())
            } else {
                None
            }
        }),
        "reddit" => {
            let cleaned = h.strip_prefix("r/").or_else(|| h.strip_prefix("R/")).unwrap_or(h).trim();
            if is_valid_discover_avatar_key("reddit", cleaned) {
                Some(cleaned.to_ascii_lowercase())
            } else {
                parsed_path_segments(input_url).and_then(|(host, segs)| {
                    if host_matches(&host, "reddit.com") && segs.len() >= 2 && segs[0].eq_ignore_ascii_case("r") {
                        Some(segs[1].to_ascii_lowercase())
                    } else {
                        None
                    }
                })
            }
        }
        "pinterest" => {
            let stripped = h.trim_start_matches('@');
            let first = stripped.split('/').next().unwrap_or("").trim();
            if is_valid_discover_avatar_key("pinterest", first) {
                Some(first.to_ascii_lowercase())
            } else {
                parsed_path_segments(input_url).and_then(|(host, segs)| {
                    if host_matches(&host, "pinterest.com") {
                        segs.into_iter().next().map(|s| s.to_ascii_lowercase())
                    } else {
                        None
                    }
                })
            }
        }
        "jike" => parsed_path_segments(input_url).and_then(|(host, segs)| {
            if (host_matches(&host, "okjike.com") || host_matches(&host, "m.okjike.com"))
                && segs.len() >= 2
                && (segs[0] == "u" || segs[0] == "users")
            {
                Some(segs[1].clone())
            } else {
                None
            }
        }),
        _ => None,
    }?;
    is_valid_discover_avatar_key(platform, &candidate).then_some(candidate)
}

fn avatar_cache_dir() -> PathBuf {
    let cache_dir = std::env::var_os("HOME")
        .map(|h| PathBuf::from(h).join("Library/Caches/sip-avatars"))
        .unwrap_or_else(|| std::env::temp_dir().join("sip-avatars"));
    let _ = std::fs::create_dir_all(&cache_dir);
    cache_dir
}

fn avatar_cache_key(platform: &str, key: &str) -> String {
    let raw = format!("{platform}:{key}");
    let digest = crate::book_db::sha256_bytes(raw.as_bytes());
    digest[..24.min(digest.len())].to_string()
}

fn read_avatar_cache(cache_dir: &Path, platform: &str, key: &str) -> FaviconCacheEntry {
    let short = avatar_cache_key(platform, key);
    let img_path = cache_dir.join(format!("{short}.img"));
    let mime_path = cache_dir.join(format!("{short}.mime"));
    if is_file_fresh(&img_path, AVATAR_POS_TTL_SECS) {
        if let Ok(bytes) = std::fs::read(&img_path) {
            if !bytes.is_empty() {
                let ct = std::fs::read_to_string(&mime_path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| s.starts_with("image/"))
                    .unwrap_or_else(|| "image/jpeg".to_string());
                return FaviconCacheEntry::Hit(bytes, ct);
            }
        }
    }
    let miss_path = cache_dir.join(format!("{short}.miss"));
    if is_file_fresh(&miss_path, AVATAR_NEG_TTL_SECS) {
        return FaviconCacheEntry::Miss;
    }
    FaviconCacheEntry::Expired
}

fn write_avatar_cache_hit(cache_dir: &Path, platform: &str, key: &str, bytes: &[u8], mime: &str) {
    let short = avatar_cache_key(platform, key);
    let tmp = cache_dir.join(format!("{short}.tmp"));
    let img_path = cache_dir.join(format!("{short}.img"));
    let mime_path = cache_dir.join(format!("{short}.mime"));
    let miss_path = cache_dir.join(format!("{short}.miss"));
    if std::fs::write(&tmp, bytes).is_ok() {
        let _ = std::fs::rename(&tmp, &img_path);
        let _ = std::fs::write(&mime_path, mime.as_bytes());
        let _ = std::fs::remove_file(&miss_path);
    }
}

fn write_avatar_cache_miss(cache_dir: &Path, platform: &str, key: &str) {
    let short = avatar_cache_key(platform, key);
    let miss_path = cache_dir.join(format!("{short}.miss"));
    let _ = std::fs::write(&miss_path, b"");
}

fn detect_avatar_mime(bytes: &[u8], content_type: &str) -> Option<String> {
    if bytes.len() < AVATAR_MIN_BYTES || bytes.len() > AVATAR_MAX_BYTES {
        return None;
    }
    if bytes.starts_with(&[0x00, 0x00, 0x01, 0x00]) {
        return Some("image/x-icon".to_string());
    }
    if bytes.starts_with(&[0x89, 0x50, 0x4E, 0x47]) {
        return Some("image/png".to_string());
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some("image/jpeg".to_string());
    }
    if bytes.starts_with(b"GIF8") {
        return Some("image/gif".to_string());
    }
    if bytes.starts_with(b"RIFF") && bytes.get(8..12) == Some(b"WEBP") {
        return Some("image/webp".to_string());
    }
    let ct = content_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    if ct == "image/svg+xml" || !ct.starts_with("image/") {
        return None;
    }
    let first_non_ws = bytes.iter().copied().find(|b| !b.is_ascii_whitespace());
    if matches!(first_non_ws, Some(b'<') | Some(b'{') | Some(b'[')) {
        return None;
    }
    Some(ct)
}

fn unescape_basic_html_entities(s: &str) -> String {
    s.replace("&amp;", "&")
        .replace("&#38;", "&")
        .replace("&quot;", "\"")
        .replace("&#39;", "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
}

fn normalize_https_url(raw: &str) -> Option<String> {
    let clean = unescape_basic_html_entities(raw.trim());
    if clean.is_empty() {
        return None;
    }
    let normalized = if let Some(rest) = clean.strip_prefix("http://") {
        format!("https://{rest}")
    } else if clean.starts_with("//") {
        format!("https:{clean}")
    } else if clean.starts_with("https://") {
        clean
    } else {
        return None;
    };
    let parsed = reqwest::Url::parse(&normalized).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if host.is_empty() || host == "localhost" || host == "127.0.0.1" {
        return None;
    }
    Some(normalized)
}

pub(crate) fn extract_rss_channel_image_url(xml_prefix: &str) -> Option<String> {
    let img_start = xml_prefix.find("<image")?;
    let after_img = &xml_prefix[img_start..];
    let tag_end = after_img.find('>')?;
    let inner_start = tag_end + 1;
    let img_end = after_img[inner_start..].find("</image>")?;
    let block = &after_img[inner_start..inner_start + img_end];
    let url_start = block.find("<url>")? + 5;
    let url_end = block[url_start..].find("</url>")?;
    let mut raw = block[url_start..url_start + url_end].trim();
    if let Some(cdata) = raw.strip_prefix("<![CDATA[").and_then(|s| s.strip_suffix("]]>")) {
        raw = cdata.trim();
    }
    let url = normalize_https_url(raw)?;
    let parsed = reqwest::Url::parse(&url).ok()?;
    let host = parsed.host_str()?.to_ascii_lowercase();
    if ["qlogo.cn", "qpic.cn", "bestblogs.dev"]
        .iter()
        .any(|d| host_matches(&host, d))
    {
        Some(url)
    } else {
        None
    }
}

pub(crate) fn extract_og_image_url(html: &str, allowed_domains: &[&str]) -> Option<String> {
    let lower = html.to_ascii_lowercase();
    let mut pos = 0;
    while let Some(rel) = lower[pos..].find("<meta") {
        let start = pos + rel;
        let Some(end_rel) = lower[start..].find('>') else {
            break;
        };
        let end = start + end_rel + 1;
        let tag_lower = &lower[start..end];
        let tag_orig = &html[start..end];
        pos = end;
        if !(tag_lower.contains("property=\"og:image\"")
            || tag_lower.contains("property='og:image'")
            || tag_lower.contains("name=\"og:image\"")
            || tag_lower.contains("name='og:image'"))
        {
            continue;
        }
        let Some(content_idx) = tag_lower.find("content=") else {
            continue;
        };
        let after = &tag_orig[content_idx + 8..];
        let quote = after.chars().next()?;
        let val = if quote == '"' || quote == '\'' {
            let rest = &after[1..];
            let close = rest.find(quote)?;
            &rest[..close]
        } else {
            after.split_whitespace().next()?
        };
        let Some(url) = normalize_https_url(val) else {
            continue;
        };
        let parsed = reqwest::Url::parse(&url).ok()?;
        let host = parsed.host_str()?.to_ascii_lowercase();
        if allowed_domains.iter().any(|d| host_matches(&host, d)) {
            return Some(url);
        }
    }
    None
}

async fn fetch_avatar_bytes(
    url: &str,
    referer: Option<&str>,
    timeout_secs: u64,
) -> Option<(Vec<u8>, String)> {
    let http = crate::http_client::client();
    let mut req = http
        .get(url)
        .header("User-Agent", MAC_SAFARI_UA)
        .timeout(std::time::Duration::from_secs(timeout_secs));
    if let Some(ref_url) = referer {
        req = req.header("Referer", ref_url);
    }
    let resp = req.send().await.ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let ct = resp
        .headers()
        .get("content-type")
        .and_then(|v| v.to_str().ok())
        .unwrap_or("")
        .to_string();
    let bytes = resp.bytes().await.ok()?;
    let mime = detect_avatar_mime(&bytes, &ct)?;
    Some((bytes.to_vec(), mime))
}

async fn fetch_prefix_text(url: &str, max_bytes: usize, stop_marker: Option<&str>, timeout_secs: u64) -> Option<String> {
    let http = crate::http_client::client();
    let mut resp = http
        .get(url)
        .header("User-Agent", MAC_SAFARI_UA)
        .timeout(std::time::Duration::from_secs(timeout_secs))
        .send()
        .await
        .ok()?;
    if !resp.status().is_success() {
        return None;
    }
    let mut buf = Vec::with_capacity(max_bytes.min(16 * 1024));
    while buf.len() < max_bytes {
        let Some(chunk) = resp.chunk().await.ok()? else {
            break;
        };
        let remaining = max_bytes - buf.len();
        buf.extend_from_slice(&chunk[..chunk.len().min(remaining)]);
        if let Some(marker) = stop_marker {
            if String::from_utf8_lossy(&buf).contains(marker) {
                break;
            }
        }
    }
    Some(String::from_utf8_lossy(&buf).into_owned())
}

async fn resolve_discover_avatar(platform: &str, key: &str) -> Option<(Vec<u8>, String)> {
    let http = crate::http_client::client();
    match platform {
        "wechat" => {
            let rss_url = format!("https://wechat2rss.bestblogs.dev/feed/{key}.xml");
            let prefix = fetch_prefix_text(&rss_url, 16 * 1024, Some("</image>"), 8).await?;
            let img_url = extract_rss_channel_image_url(&prefix)?;
            fetch_avatar_bytes(&img_url, Some("https://mp.weixin.qq.com/"), 6).await
        }
        "x" => {
            let fx_url = format!("https://api.fxtwitter.com/{}", urlencoding::encode(key));
            if let Ok(resp) = http
                .get(&fx_url)
                .header("User-Agent", MAC_SAFARI_UA)
                .timeout(std::time::Duration::from_secs(6))
                .send()
                .await
            {
                if resp.status().is_success() {
                    if let Ok(json) = resp.json::<serde_json::Value>().await {
                        if let Some(raw) = json
                            .pointer("/user/avatar_url")
                            .and_then(serde_json::Value::as_str)
                            .and_then(normalize_https_url)
                        {
                            let larger = raw.replace("_normal.", "_200x200.");
                            if larger != raw {
                                if let Some(hit) = fetch_avatar_bytes(&larger, Some("https://x.com/"), 5).await {
                                    return Some(hit);
                                }
                            }
                            if let Some(hit) = fetch_avatar_bytes(&raw, Some("https://x.com/"), 5).await {
                                return Some(hit);
                            }
                        }
                    }
                }
            }
            let fallback = format!("https://unavatar.io/x/{}?fallback=false", urlencoding::encode(key));
            fetch_avatar_bytes(&fallback, None, 6).await
        }
        "github" => {
            let img_url = format!("https://avatars.githubusercontent.com/{}?s=96", urlencoding::encode(key));
            fetch_avatar_bytes(&img_url, None, 6).await
        }
        "bluesky" => {
            let api_url = format!(
                "https://public.api.bsky.app/xrpc/app.bsky.actor.getProfile?actor={}",
                urlencoding::encode(key)
            );
            let resp = http
                .get(&api_url)
                .header("User-Agent", MAC_SAFARI_UA)
                .timeout(std::time::Duration::from_secs(6))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let json = resp.json::<serde_json::Value>().await.ok()?;
            let avatar_url = json.get("avatar").and_then(serde_json::Value::as_str).and_then(normalize_https_url)?;
            fetch_avatar_bytes(&avatar_url, Some("https://bsky.app/"), 6).await
        }
        "bilibili" => {
            let face_url = crate::bilibili::fetch_uploader_face_url(key).await?;
            fetch_avatar_bytes(&face_url, Some("https://www.bilibili.com/"), 6).await
        }
        "weibo" => {
            let api_url = format!(
                "https://m.weibo.cn/api/container/getIndex?type=uid&value={}",
                urlencoding::encode(key)
            );
            let resp = http
                .get(&api_url)
                .header("User-Agent", MOBILE_SAFARI_UA)
                .header("Referer", "https://m.weibo.cn/")
                .header("MWeibo-Pwa", "1")
                .timeout(std::time::Duration::from_secs(6))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let json = resp.json::<serde_json::Value>().await.ok()?;
            let user_info = json.pointer("/data/userInfo")?;
            let raw = user_info
                .get("avatar_hd")
                .or_else(|| user_info.get("profile_image_url"))
                .and_then(serde_json::Value::as_str)?;
            let avatar_url = normalize_https_url(raw)?;
            fetch_avatar_bytes(&avatar_url, Some("https://weibo.com/"), 6).await
        }
        "zhihu" => {
            let api_url = format!(
                "https://www.zhihu.com/api/v4/members/{}?include=avatar_url",
                urlencoding::encode(key)
            );
            let resp = http
                .get(&api_url)
                .header("User-Agent", MAC_SAFARI_UA)
                .header("Referer", "https://www.zhihu.com/")
                .timeout(std::time::Duration::from_secs(6))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let json = resp.json::<serde_json::Value>().await.ok()?;
            let avatar_url = json.get("avatar_url").and_then(serde_json::Value::as_str).and_then(normalize_https_url)?;
            fetch_avatar_bytes(&avatar_url, Some("https://www.zhihu.com/"), 6).await
        }
        "reddit" => {
            let api_url = format!(
                "https://www.reddit.com/r/{}/about.json",
                urlencoding::encode(key)
            );
            let resp = http
                .get(&api_url)
                .header("User-Agent", "SipReader/1.0")
                .timeout(std::time::Duration::from_secs(6))
                .send()
                .await
                .ok()?;
            if !resp.status().is_success() {
                return None;
            }
            let json = resp.json::<serde_json::Value>().await.ok()?;
            let data = json.get("data")?;
            let raw = data
                .get("community_icon")
                .and_then(serde_json::Value::as_str)
                .filter(|s| !s.trim().is_empty())
                .or_else(|| {
                    data.get("icon_img")
                        .and_then(serde_json::Value::as_str)
                        .filter(|s| !s.trim().is_empty())
                })?;
            let avatar_url = normalize_https_url(raw)?;
            fetch_avatar_bytes(&avatar_url, None, 6).await
        }
        "pinterest" => {
            let page_url = format!("https://www.pinterest.com/{}/", urlencoding::encode(key));
            let prefix = fetch_prefix_text(&page_url, 64 * 1024, Some("</head>"), 6).await?;
            let img_url = extract_og_image_url(&prefix, &["pinimg.com"])?;
            fetch_avatar_bytes(&img_url, Some("https://www.pinterest.com/"), 6).await
        }
        "jike" => {
            let page_url = format!("https://web.okjike.com/u/{}", urlencoding::encode(key));
            let prefix = fetch_prefix_text(&page_url, 64 * 1024, Some("</head>"), 6).await?;
            let img_url = extract_og_image_url(&prefix, &["ruguoapp.com", "okjike.com", "jellow.site"])?;
            fetch_avatar_bytes(&img_url, Some("https://web.okjike.com/"), 6).await
        }
        _ => None,
    }
}

async fn write_bytes_response(
    stream: &mut TcpStream,
    status: &str,
    content_type: &str,
    body: &[u8],
    extra_headers: &str,
    allowed_origin: Option<&str>,
) -> Result<()> {
    let normalized_extra = if extra_headers.is_empty() || extra_headers.ends_with("\r\n") {
        std::borrow::Cow::Borrowed(extra_headers)
    } else {
        std::borrow::Cow::Owned(format!("{extra_headers}\r\n"))
    };
    let default_cache = if normalized_extra.to_ascii_lowercase().contains("cache-control:") {
        ""
    } else {
        "Cache-Control: no-cache\r\n"
    };
    let cors_hdr = format_cors_headers(allowed_origin);
    let header = format!(
        "HTTP/1.1 {status}\r\nContent-Type: {content_type}\r\nContent-Length: {}\r\n{cors_hdr}{default_cache}Connection: close\r\n{normalized_extra}\r\n",
        body.len()
    );
    stream.write_all(header.as_bytes()).await?;
    stream.write_all(body).await?;
    stream.flush().await?;
    Ok(())
}

async fn write_precompressed_response(
    stream: &mut TcpStream,
    accepts_gzip: bool,
    content_type: &str,
    gz_bytes: &[u8],
    extra_headers: &str,
    allowed_origin: Option<&str>,
) -> Result<()> {
    if accepts_gzip {
        let combined = format!(
            "Content-Encoding: gzip\r\nVary: Accept-Encoding\r\n{extra_headers}"
        );
        return write_bytes_response(stream, "200 OK", content_type, gz_bytes, &combined, allowed_origin).await;
    }
    let mut dec = flate2::read::GzDecoder::new(gz_bytes);
    let mut raw = Vec::new();
    std::io::Read::read_to_end(&mut dec, &mut raw)?;
    let combined = format!("Vary: Accept-Encoding\r\n{extra_headers}");
    write_bytes_response(stream, "200 OK", content_type, &raw, &combined, allowed_origin).await
}

const MAX_OPEN_RANGE_CHUNK_BYTES: u64 = 4 * 1024 * 1024;

fn vault_asset_mime(path: &Path) -> &'static str {
    match path
        .extension()
        .and_then(|e| e.to_str())
        .unwrap_or("")
        .to_ascii_lowercase()
        .as_str()
    {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "avif" => "image/avif",
        "mp4" | "m4v" => "video/mp4",
        "webm" => "video/webm",
        "mov" => "video/quicktime",
        "m3u8" => "application/vnd.apple.mpegurl",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        _ => "application/octet-stream",
    }
}

async fn serve_file_with_range(
    stream: &mut TcpStream,
    path: &Path,
    content_type: &str,
    range_header: Option<&str>,
    allowed_origin: Option<&str>,
) -> Result<()> {
    let mut file = match std::fs::File::open(path) {
        Ok(f) => f,
        Err(_) => {
            return write_bytes_response(stream, "404 Not Found", "text/plain", b"Not Found", "", allowed_origin).await;
        }
    };
    let total = file.metadata()?.len();
    if let Some(rh) = range_header.and_then(|r| r.strip_prefix("bytes=")) {
        let (s_str, e_str) = rh.split_once('-').unwrap_or((rh, ""));
        let start = s_str.trim().parse::<u64>().unwrap_or(0);
        let end = if e_str.trim().is_empty() && total > MAX_OPEN_RANGE_CHUNK_BYTES {
            (start + MAX_OPEN_RANGE_CHUNK_BYTES - 1).min(total.saturating_sub(1))
        } else {
            e_str
                .trim()
                .parse::<u64>()
                .unwrap_or(total.saturating_sub(1))
                .min(total.saturating_sub(1))
        };
        if start <= end && start < total {
            let len = (end - start + 1) as usize;
            let mut buf = vec![0u8; len];
            file.seek(SeekFrom::Start(start))?;
            file.read_exact(&mut buf)?;
            let extra = format!("Accept-Ranges: bytes\r\nContent-Range: bytes {start}-{end}/{total}\r\n");
            return write_bytes_response(stream, "206 Partial Content", content_type, &buf, &extra, allowed_origin).await;
        }
    }
    let mut buf = Vec::with_capacity(total.min(64 * 1024 * 1024) as usize);
    file.read_to_end(&mut buf)?;
    write_bytes_response(stream, "200 OK", content_type, &buf, "Accept-Ranges: bytes\r\n", allowed_origin).await
}

async fn handle_conn(
    mut stream: TcpStream,
    listen_port: u16,
    book_db: Arc<Mutex<BookDb>>,
    expected_token: &str,
    vault_roots: Arc<Mutex<Vec<String>>>,
    data_dir: PathBuf,
) -> Result<()> {
    let mut req_buf = vec![0u8; 8192];
    let n = stream.read(&mut req_buf).await?;
    if n == 0 {
        return Ok(());
    }
    let req_str = String::from_utf8_lossy(&req_buf[..n]);
    let mut lines = req_str.lines();
    let first_line = lines.next().unwrap_or("");
    let mut parts = first_line.split_whitespace();
    let method = parts.next().unwrap_or("GET");
    let raw_target = parts.next().unwrap_or("/");

    let mut range_hdr: Option<String> = None;
    let mut accepts_gzip = false;
    let mut host_hdr = "";
    let mut origin_hdr = "";
    let mut sec_fetch_site = "";
    let mut sec_fetch_mode = "";
    let mut sec_fetch_dest = "";
    for line in lines {
        if line.is_empty() {
            break;
        }
        if let Some((k, v)) = line.split_once(':') {
            let val = v.trim();
            if k.eq_ignore_ascii_case("range") {
                range_hdr = Some(val.to_string());
            } else if k.eq_ignore_ascii_case("accept-encoding")
                && val.to_ascii_lowercase().contains("gzip")
            {
                accepts_gzip = true;
            } else if k.eq_ignore_ascii_case("host") {
                host_hdr = val;
            } else if k.eq_ignore_ascii_case("origin") {
                origin_hdr = val;
            } else if k.eq_ignore_ascii_case("sec-fetch-site") {
                sec_fetch_site = val;
            } else if k.eq_ignore_ascii_case("sec-fetch-mode") {
                sec_fetch_mode = val;
            } else if k.eq_ignore_ascii_case("sec-fetch-dest") {
                sec_fetch_dest = val;
            }
        }
    }

    let (path_only, query) = raw_target.split_once('?').unwrap_or((raw_target, ""));

    let decision = crate::origin_guard::check_loopback_request(crate::origin_guard::GuardInput {
        server: crate::origin_guard::ServerKind::BookAssets,
        listen_port,
        method,
        path: path_only,
        host: host_hdr,
        origin: origin_hdr,
        sec_fetch_site,
        sec_fetch_mode,
        sec_fetch_dest,
    });
    if !decision.allowed {
        return write_bytes_response(
            &mut stream,
            "403 Forbidden",
            "text/plain; charset=utf-8",
            format!("Forbidden: {}", decision.reason).as_bytes(),
            "",
            None,
        )
        .await;
    }
    let allowed_origin = decision.cors_allow_origin.as_deref();

    if method == "OPTIONS" {
        return write_bytes_response(
            &mut stream,
            "204 No Content",
            "text/plain",
            b"",
            "Access-Control-Allow-Methods: GET, HEAD, OPTIONS\r\nAccess-Control-Allow-Headers: Range\r\n",
            allowed_origin,
        )
        .await;
    }

    match path_only {
        "/joka/index.html" => {
            let page = br#"<!doctype html><meta charset="utf-8"><meta http-equiv="Content-Security-Policy" content="default-src 'none'; script-src 'self'; font-src 'self'; img-src 'self'"><script src="/joka/renderer.js"></script>"#;
            return write_bytes_response(&mut stream, "200 OK", "text/html; charset=utf-8", page, "", allowed_origin).await;
        }
        "/joka/renderer.js" => {
            return write_precompressed_response(
                &mut stream,
                accepts_gzip,
                "application/javascript; charset=utf-8",
                JOKA_JS_GZ,
                "Cache-Control: public, max-age=31536000, immutable\r\n",
             allowed_origin)
            .await;
        }
        "/joka/logo.png" => {
            return write_bytes_response(
                &mut stream,
                "200 OK",
                "image/png",
                SIP_LOGO_PNG,
                "Cache-Control: public, max-age=31536000, immutable\r\n",
             allowed_origin)
            .await;
        }
        "/fonts/wenkai.ttf" => {
            return write_precompressed_response(
                &mut stream,
                accepts_gzip,
                "font/ttf",
                crate::font_assets::wenkai_ttf_gz(),
                "Cache-Control: public, max-age=31536000, immutable\r\n",
             allowed_origin)
            .await;
        }
        "/fonts/notoserif.otf"
        | "/fonts/notosans.otf"
        | "/fonts/zhuque.woff2"
        | "/fonts/smiley.ttf" => {
            let key = path_only.strip_prefix("/fonts/").unwrap_or("");
            let http = crate::http_client::client();
            match crate::font_assets::ensure_font(&data_dir, &http, key).await {
                Ok((path, spec)) => {
                    if spec.is_sfnt {
                        crate::card_art::load_cached_font_into_system(&path);
                    }
                    if let Ok(bytes) = tokio::fs::read(&path).await {
                        return write_bytes_response(
                            &mut stream,
                            "200 OK",
                            spec.mime,
                            &bytes,
                            "Cache-Control: public, max-age=31536000, immutable\r\n",
                         allowed_origin)
                        .await;
                    }
                }
                Err(_) => {}
            }
            return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Font unavailable", "", allowed_origin).await;
        }
        "/engine/index.html" | "/" => {
            return write_bytes_response(&mut stream, "200 OK", "text/html; charset=utf-8", ENGINE_HTML, "", allowed_origin).await;
        }
        "/engine/book-engine.js" => {
            return write_precompressed_response(
                &mut stream,
                accepts_gzip,
                "application/javascript; charset=utf-8",
                ENGINE_JS_GZ,
                "Cache-Control: public, max-age=31536000, immutable\r\n",
             allowed_origin)
            .await;
        }
        "/engine/book-engine.css" => {
            return write_bytes_response(&mut stream, "200 OK", "text/css; charset=utf-8", ENGINE_CSS, "", allowed_origin).await;
        }
        "/engine/infographic.min.js" => {
            return write_precompressed_response(
                &mut stream,
                accepts_gzip,
                "application/javascript; charset=utf-8",
                INFOGRAPHIC_JS_GZ,
                "Cache-Control: public, max-age=31536000, immutable\r\n",
             allowed_origin)
            .await;
        }
        "/yt-embed" => {
            let vid = parse_query_param(query, "v").unwrap_or_default();
            let start = parse_query_param(query, "start")
                .and_then(|s| s.parse::<u64>().ok())
                .unwrap_or(0);
            let autoplay = parse_query_param(query, "autoplay").as_deref() != Some("0");
            let rate = parse_query_param(query, "rate")
                .and_then(|s| s.parse::<f64>().ok())
                .unwrap_or(1.0);
            if let Some(html) = build_youtube_embed_html(&vid, start, autoplay, rate) {
                return write_bytes_response(
                    &mut stream,
                    "200 OK",
                    "text/html; charset=utf-8",
                    html.as_bytes(),
                    "Referrer-Policy: strict-origin-when-cross-origin\r\nCache-Control: no-store\r\n",
                 allowed_origin)
                .await;
            }
            return write_bytes_response(&mut stream, "400 Bad Request", "text/plain", b"Invalid video id", "", allowed_origin).await;
        }
        _ => {}
    }

    if let Some(file) = path_only.strip_prefix("/fonts/catalog/") {
        if parse_query_param(query, "token").as_deref() != Some(expected_token) {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        if let Some((id, mime, ext)) = file
            .strip_suffix(".otf")
            .map(|id| (id, "font/otf", "otf"))
            .or_else(|| file.strip_suffix(".ttf").map(|id| (id, "font/ttf", "ttf")))
        {
            if let Some(bytes) = crate::font_catalog::cached_with_ext(id, ext) {
                return write_bytes_response(
                    &mut stream, "200 OK", mime, &bytes, "Cache-Control: no-store\r\n",
                 allowed_origin).await;
            }
        }
        return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Font unavailable", "", allowed_origin).await;
    }

    if let Some(font_id) = path_only.strip_prefix("/fonts/custom/") {
        let decoded = urlencoding::decode(font_id).unwrap_or_default();
        let font_path = {
            let db = book_db.lock();
            db.get_appearance()
                .custom_fonts
                .into_iter()
                .find(|f| f.id == decoded.as_ref())
                .and_then(|f| crate::book_fonts::managed_path(&db, &f))
        };
        if let Some(fp) = font_path {
            let p = Path::new(&fp);
            let mime = match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
                "woff2" => "font/woff2",
                "woff" => "font/woff",
                "otf" => "font/otf",
                _ => "font/ttf",
            };
            return serve_file_with_range(&mut stream, p, mime, None, allowed_origin).await;
        }
        return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Font not found", "", allowed_origin).await;
    }

    if let Some(font_id) = path_only.strip_prefix("/fonts/system/") {
        let decoded = urlencoding::decode(font_id).unwrap_or_default();
        if let Some(p) = crate::system_fonts::resolve_system_font_path(decoded.as_ref()) {
            let mime = match p.extension().and_then(|e| e.to_str()).unwrap_or("").to_ascii_lowercase().as_str() {
                "woff2" => "font/woff2",
                "woff" => "font/woff",
                "otf" => "font/otf",
                _ => "font/ttf",
            };
            return serve_file_with_range(&mut stream, &p, mime, None, allowed_origin).await;
        }
        return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Font not found", "", allowed_origin).await;
    }

    if let Some(id) = path_only.strip_prefix("/hackerbooks/") {
        if let Some(cover_id) = id.parse::<u64>().ok() {
            let http = crate::http_client::client();
            if let Some((data, mime)) =
                crate::hackerbooks::fetch_cover(&data_dir, &http, cover_id).await
            {
                return write_bytes_response(
                    &mut stream,
                    "200 OK",
                    mime,
                    &data,
                    "Cache-Control: public, max-age=31536000, immutable\r\n",
                 allowed_origin)
                .await;
            }
        }
        return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"No cover", "", allowed_origin).await;
    }

    if path_only == "/ocr" {
        let book_id = parse_query_param(query, "bookId").unwrap_or_default();
        let page_num = parse_query_param(query, "page")
            .and_then(|v| v.parse::<usize>().ok())
            .unwrap_or(1);
        let prefetch = parse_query_param(query, "prefetch")
            .map(|v| v != "0" && v != "false")
            .unwrap_or(true);
        if book_id.is_empty() || page_num == 0 {
            return write_bytes_response(
                &mut stream,
                "400 Bad Request",
                "application/json",
                br#"{"error":"invalid params"}"#,
                "",
             allowed_origin)
            .await;
        }
        match crate::book_ocr::ocr_pdf_page_by_db(&book_db, &book_id, page_num, prefetch).await {
            Ok(val) => {
                let body = serde_json::to_vec(&val).unwrap_or_else(|_| b"{}".to_vec());
                return write_bytes_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    &body,
                    "",
                 allowed_origin)
                .await;
            }
            Err(_) => {
                return write_bytes_response(
                    &mut stream,
                    "404 Not Found",
                    "application/json",
                    br#"{"supported":true,"text":"","lines":[]}"#,
                    "",
                 allowed_origin)
                .await;
            }
        }
    }

    if let Some(enc_id) = path_only.strip_prefix("/cover/") {
        let book_id = urlencoding::decode(enc_id).unwrap_or_default();
        let cover_path = {
            let db = book_db.lock();
            db.get_book(&book_id).ok().flatten().and_then(|b| b.cover_path)
        };
        if let Some(cp) = cover_path {
            let p = Path::new(&cp);
            let mime = if cp.ends_with(".png") { "image/png" } else if cp.ends_with(".webp") { "image/webp" } else { "image/jpeg" };
            return serve_file_with_range(&mut stream, p, mime, None, allowed_origin).await;
        }
        return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"No cover", "", allowed_origin).await;
    }

    if let Some(enc_id) = path_only.strip_prefix("/legado-manifest/") {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let book_id = urlencoding::decode(enc_id).unwrap_or_default();
        let manifest_res: Result<serde_json::Value, (&'static str, &'static str)> = {
            let db = book_db.lock();
            match db.get_book(&book_id) {
                Ok(None) => Err(("404 Not Found", "书架中未找到该书记录")),
                Ok(Some(book)) if book.format != "legado" => {
                    Err(("400 Bad Request", "该书不是网络书源书籍"))
                }
                Ok(Some(book)) => match crate::book_source::db::get_serial_meta(&db, &book_id) {
                    None => Err(("404 Not Found", "缺少网络书源元数据，请重新搜索加入书架或换源")),
                    Some(meta) => match crate::book_source::db::list_chapters_meta(&db, &book_id) {
                        Err(_) => Err(("500 Internal Server Error", "读取网络书源目录缓存失败")),
                        Ok(chaps) if chaps.is_empty() => {
                            Err(("404 Not Found", "当前书源目录为空，请点击顶栏书源胶囊切换书源"))
                        }
                        Ok(chaps) => Ok(serde_json::json!({
                            "bookId": book.id,
                            "title": book.title,
                            "author": book.author,
                            "sourceName": meta.source_name,
                            "chapters": chaps.iter().map(|c| serde_json::json!({
                                "idx": c.chapter_idx,
                                "title": c.title,
                                "cached": c.cached,
                            })).collect::<Vec<_>>(),
                        })),
                    },
                },
                Err(_) => Err(("500 Internal Server Error", "读取书架记录失败")),
            }
        };
        match manifest_res {
            Ok(val) => {
                let body = val.to_string();
                return write_bytes_response(
                    &mut stream,
                    "200 OK",
                    "application/json; charset=utf-8",
                    body.as_bytes(),
                    "Cache-Control: no-store\r\n",
                 allowed_origin)
                .await;
            }
            Err((status, msg)) => {
                return write_bytes_response(
                    &mut stream,
                    status,
                    "text/plain; charset=utf-8",
                    msg.as_bytes(),
                    "Cache-Control: no-store\r\n",
                 allowed_origin)
                .await;
            }
        }
    }

    if let Some(rest) = path_only.strip_prefix("/legado-chapter/") {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        if let Some((enc_id, idx_str)) = rest.rsplit_once('/') {
            let book_id = urlencoding::decode(enc_id).unwrap_or_default().to_string();
            if let Ok(ch_idx) = idx_str.parse::<i64>() {
                let cached = {
                    let db = book_db.lock();
                    crate::book_source::db::get_chapter_body(&db, &book_id, ch_idx)
                        .ok()
                        .flatten()
                        .map(|(_, _, h)| h)
                        .filter(|h| !h.is_empty())
                };
                if let Some(html) = cached {
                    return write_bytes_response(
                        &mut stream,
                        "200 OK",
                        "application/xhtml+xml; charset=utf-8",
                        html.as_bytes(),
                        "Cache-Control: no-store\r\n",
                     allowed_origin)
                    .await;
                }
                if let Ok(state) = crate::state::SipState::global() {
                    match crate::book_source::fetch_and_render_chapter(
                        &state,
                        &book_id,
                        ch_idx,
                        false,
                        crate::book_source::net::ExecutionIntent::InteractiveUser,
                    )
                    .await
                    {
                        Ok((_, html)) => {
                            let bid_bg = book_id.clone();
                            let next_idx = ch_idx + 1;
                            tokio::spawn(async move {
                                if let Ok(st) = crate::state::SipState::global() {
                                    let _ = crate::book_source::fetch_and_render_chapter(
                                        &st,
                                        &bid_bg,
                                        next_idx,
                                        false,
                                        crate::book_source::net::ExecutionIntent::BackgroundPrefetch,
                                    )
                                    .await;
                                }
                            });
                            return write_bytes_response(
                                &mut stream,
                                "200 OK",
                                "application/xhtml+xml; charset=utf-8",
                                html.as_bytes(),
                                "Cache-Control: no-store\r\n",
                             allowed_origin)
                            .await;
                        }
                        Err(e) => {
                            let fallback = crate::book_source::solidify::render_canonical_chapter_xhtml(
                                ch_idx as usize,
                                "本章加载失败",
                                &[format!("当前书源暂时无法加载：{e}。可点击阅读器顶栏书源胶囊一键换源。")],
                            );
                            return write_bytes_response(
                                &mut stream,
                                "200 OK",
                                "application/xhtml+xml; charset=utf-8",
                                fallback.as_bytes(),
                                "Cache-Control: no-store\r\n",
                             allowed_origin)
                            .await;
                        }
                    }
                }
            }
        }
        return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Chapter not found", "", allowed_origin).await;
    }

    if let Some(enc_id) = path_only.strip_prefix("/book/") {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let book_id = urlencoding::decode(enc_id).unwrap_or_default();
        let book_opt = {
            let db = book_db.lock();
            db.get_book(&book_id).ok().flatten()
        };
        if let Some(book) = book_opt {
            if book.format == "legado" {
                return write_bytes_response(
                    &mut stream,
                    "409 Conflict",
                    "text/plain; charset=utf-8",
                    "网络书源书籍请通过 /legado-manifest/ 协议读取".as_bytes(),
                    "Cache-Control: no-store\r\n",
                 allowed_origin)
                .await;
            }
            let mime = match book.format.as_str() {
                "pdf" => "application/pdf",
                "epub" => "application/epub+zip",
                "html" => "text/html; charset=utf-8",
                "txt" | "md" => "text/plain; charset=utf-8",
                _ => "application/octet-stream",
            };
            return serve_file_with_range(&mut stream, Path::new(&book.file_path), mime, range_hdr.as_deref(), allowed_origin).await;
        }
        return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Book not found", "", allowed_origin).await;
    }

    if let Some(enc_id) = path_only.strip_prefix("/book-audio/") {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let book_id = urlencoding::decode(enc_id).unwrap_or_default();
        let audio_path = {
            let db = book_db.lock();
            db.get_book(&book_id)
                .ok()
                .flatten()
                .map(|b| b.audio_path)
                .filter(|p| !p.trim().is_empty())
        };
        if let Some(ap) = audio_path {
            let p = Path::new(&ap);
            let ext = p.extension().and_then(|e| e.to_str()).unwrap_or("");
            let mime = crate::book_read_along::supported_audio_ext(ext)
                .unwrap_or("application/octet-stream");
            return serve_file_with_range(&mut stream, p, mime, range_hdr.as_deref(), allowed_origin).await;
        }
        return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Audio not found", "", allowed_origin).await;
    }

    if path_only == "/vault-asset" || path_only.starts_with("/vault-asset/") {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let raw_path = parse_query_param(query, "path").unwrap_or_default();
        if raw_path.is_empty() {
            return write_bytes_response(&mut stream, "400 Bad Request", "text/plain", b"Missing path", "", allowed_origin).await;
        }
        let Ok(canon_file) = std::fs::canonicalize(&raw_path) else {
            return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Asset not found", "", allowed_origin).await;
        };
        let allowed = {
            let roots = vault_roots.lock();
            roots.iter().any(|r| {
                std::fs::canonicalize(r)
                    .map(|cr| canon_file.starts_with(&cr))
                    .unwrap_or(false)
            })
        };
        if !allowed || !canon_file.is_file() {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Path outside mounted vaults", "", allowed_origin).await;
        }
        let mime = vault_asset_mime(&canon_file);
        if method.eq_ignore_ascii_case("HEAD") {
            let total = std::fs::metadata(&canon_file).map(|m| m.len()).unwrap_or(0);
            let cors_hdr = format_cors_headers(allowed_origin);
            let header = format!(
                "HTTP/1.1 200 OK\r\nContent-Type: {mime}\r\nContent-Length: {total}\r\n{cors_hdr}Accept-Ranges: bytes\r\nCache-Control: no-cache\r\nConnection: close\r\n\r\n"
            );
            stream.write_all(header.as_bytes()).await?;
            stream.flush().await?;
            return Ok(());
        }
        return serve_file_with_range(&mut stream, &canon_file, mime, range_hdr.as_deref(), allowed_origin).await;
    }

    if path_only == "/media-proxy" || path_only.starts_with("/media-proxy/") {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let target_url = parse_query_param(query, "url").unwrap_or_default();
        let Some((dyn_referer, http)) = proxy_connection(&book_db, &target_url, true).await else {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Host not allowed", "", allowed_origin).await;
        };
        let referer = dyn_referer.as_str();
        let is_head = method.eq_ignore_ascii_case("HEAD");
        let origin = referer.trim_end_matches('/');
        let request = |url: &str| {
            let mut req = if is_head { http.head(url) } else { http.get(url) }
                .header("User-Agent", MAC_SAFARI_UA)
                .header("Referer", referer)
                .header("Origin", origin)
                .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
                .header("Accept", "*/*");
            if let Some(ref r) = range_hdr {
                req = req.header("Range", r.as_str());
            }
            req
        };
        let response = if let Some(entry) = crate::bilibili::playback::lookup(&target_url) {
            entry.send(request).await
        } else {
            request(&target_url).send().await
        };
        match response {
            Ok(mut resp) if resp.status().is_success() || resp.status().as_u16() == 206 => {
                let code = resp.status().as_u16();
                let status_line = if code == 206 { "206 Partial Content" } else { "200 OK" };
                let default_mime = if target_url.to_ascii_lowercase().contains(".m3u8") {
                    "application/vnd.apple.mpegurl"
                } else {
                    "video/mp4"
                };
                let mime = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or(default_mime)
                    .to_string();
                let is_m3u8 = !is_head
                    && (mime.to_ascii_lowercase().contains("mpegurl")
                        || target_url.to_ascii_lowercase().contains(".m3u8"));
                if is_m3u8 {
                    let mut raw = Vec::new();
                    let mut too_large = false;
                    while let Ok(Some(chunk)) = resp.chunk().await {
                        if raw.len() + chunk.len() > 2 * 1024 * 1024 {
                            too_large = true;
                            break;
                        }
                        raw.extend_from_slice(&chunk);
                    }
                    if too_large {
                        return write_bytes_response(
                            &mut stream,
                            "502 Bad Gateway",
                            "text/plain",
                            b"Playlist too large",
                            "",
                         allowed_origin)
                        .await;
                    }
                    let text = String::from_utf8_lossy(&raw);
                    let rewritten = rewrite_m3u8_playlist(&text, &target_url, expected_token);
                    return write_bytes_response(
                        &mut stream,
                        "200 OK",
                        "application/vnd.apple.mpegurl",
                        rewritten.as_bytes(),
                        "",
                     allowed_origin)
                    .await;
                }
                let cors_hdr = format_cors_headers(allowed_origin);
                let mut hdr = format!(
                    "HTTP/1.1 {status_line}\r\nContent-Type: {mime}\r\nAccept-Ranges: bytes\r\n{cors_hdr}Cache-Control: no-cache\r\nConnection: close\r\n"
                );
                if let Some(cl) = resp
                    .headers()
                    .get(reqwest::header::CONTENT_LENGTH)
                    .and_then(|v| v.to_str().ok())
                {
                    hdr.push_str(&format!("Content-Length: {cl}\r\n"));
                }
                if let Some(cr) = resp
                    .headers()
                    .get(reqwest::header::CONTENT_RANGE)
                    .and_then(|v| v.to_str().ok())
                {
                    hdr.push_str(&format!("Content-Range: {cr}\r\n"));
                }
                hdr.push_str("\r\n");
                stream.write_all(hdr.as_bytes()).await?;
                if !is_head {
                    while let Ok(Some(chunk)) = resp.chunk().await {
                        if stream.write_all(&chunk).await.is_err() {
                            break;
                        }
                    }
                }
                stream.flush().await?;
                return Ok(());
            }
            _ => {
                return write_bytes_response(&mut stream, "502 Bad Gateway", "text/plain", b"Upstream media error", "", allowed_origin).await;
            }
        }
    }

    if path_only == "/luminary-thumb" {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let target_url = parse_query_param(query, "url").unwrap_or_default();
        let Ok(parsed) = reqwest::Url::parse(&target_url) else {
            return write_bytes_response(&mut stream, "400 Bad Request", "text/plain", b"Invalid url", "", allowed_origin).await;
        };
        if !matches!(parsed.scheme(), "http" | "https") {
            return write_bytes_response(&mut stream, "400 Bad Request", "text/plain", b"Invalid scheme", "", allowed_origin).await;
        }
        if !is_allowed_luminary_thumb_url(&target_url) {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Host not allowed", "", allowed_origin).await;
        }
        let cache_dir = std::env::var_os("HOME")
            .map(|h| std::path::PathBuf::from(h).join("Library/Caches/sip-luminary-thumbs"))
            .unwrap_or_else(|| std::env::temp_dir().join("sip-luminary-thumbs"));
        let _ = std::fs::create_dir_all(&cache_dir);
        let key = crate::book_db::sha256_bytes(target_url.as_bytes());
        let short = &key[..24.min(key.len())];
        let img_path = cache_dir.join(format!("{short}.img"));
        let mime_path = cache_dir.join(format!("{short}.mime"));
        if let Ok(bytes) = std::fs::read(&img_path) {
            if !bytes.is_empty() {
                let ct = std::fs::read_to_string(&mime_path)
                    .ok()
                    .map(|s| s.trim().to_string())
                    .filter(|s| s.starts_with("image/"))
                    .unwrap_or_else(|| "image/jpeg".to_string());
                return write_bytes_response(
                    &mut stream,
                    "200 OK",
                    &ct,
                    &bytes,
                    "Cache-Control: public, max-age=2592000\r\n",
                    allowed_origin,
                )
                .await;
            }
        }
        let http = crate::http_client::client();
        let mut req = http.get(&target_url).header("User-Agent", MAC_SAFARI_UA);
        if let Some(referer) = allowed_proxy_referer(&target_url) {
            req = req.header("Referer", referer).header("Origin", referer.trim_end_matches('/'));
        }
        match req.timeout(std::time::Duration::from_secs(10)).send().await {
            Ok(resp) if resp.status().is_success() => {
                let ct = resp
                    .headers()
                    .get("content-type")
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("image/jpeg")
                    .split(';')
                    .next()
                    .unwrap_or("image/jpeg")
                    .trim()
                    .to_string();
                if !ct.starts_with("image/") {
                    return write_bytes_response(&mut stream, "502 Bad Gateway", "text/plain", b"Not an image", "", allowed_origin).await;
                }
                if let Ok(bytes) = resp.bytes().await {
                    if !bytes.is_empty() && bytes.len() <= 4 * 1024 * 1024 {
                        let tmp = cache_dir.join(format!("{short}.tmp"));
                        if std::fs::write(&tmp, &bytes).is_ok() {
                            let _ = std::fs::rename(&tmp, &img_path);
                            let _ = std::fs::write(&mime_path, ct.as_bytes());
                        }
                        return write_bytes_response(
                            &mut stream,
                            "200 OK",
                            &ct,
                            &bytes,
                            "Cache-Control: public, max-age=2592000\r\n",
                            allowed_origin,
                        )
                        .await;
                    }
                }
                return write_bytes_response(&mut stream, "502 Bad Gateway", "text/plain", b"Empty or oversized image", "", allowed_origin).await;
            }
            _ => {
                return write_bytes_response(&mut stream, "502 Bad Gateway", "text/plain", b"Upstream thumb error", "", allowed_origin).await;
            }
        }
    }

    if path_only == "/site-favicon" {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let host = parse_query_param(query, "host")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        if !is_valid_favicon_host(&host) {
            return write_bytes_response(&mut stream, "400 Bad Request", "text/plain", b"Invalid host", "", allowed_origin).await;
        }
        let cache_dir = favicon_cache_dir();
        match read_favicon_cache(&cache_dir, &host) {
            FaviconCacheEntry::Hit(bytes, ct) => {
                return write_bytes_response(
                    &mut stream,
                    "200 OK",
                    &ct,
                    &bytes,
                    "Cache-Control: public, max-age=2592000\r\n",
                    allowed_origin,
                )
                .await;
            }
            FaviconCacheEntry::Miss => {
                return write_bytes_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain",
                    b"Favicon not found",
                    "Cache-Control: public, max-age=86400\r\n",
                    allowed_origin,
                )
                .await;
            }
            FaviconCacheEntry::Expired => {}
        }
        let direct_url = format!("https://{host}/favicon.ico");
        let fetched = match fetch_favicon_candidate(&direct_url, 4).await {
            Some(hit) => Some(hit),
            None => {
                let s2_url = format!(
                    "https://www.google.com/s2/favicons?domain={}&sz=64",
                    urlencoding::encode(&host)
                );
                fetch_favicon_candidate(&s2_url, 6).await
            }
        };
        if let Some((bytes, mime)) = fetched {
            write_favicon_cache_hit(&cache_dir, &host, &bytes, &mime);
            return write_bytes_response(
                &mut stream,
                "200 OK",
                &mime,
                &bytes,
                "Cache-Control: public, max-age=2592000\r\n",
                allowed_origin,
            )
            .await;
        }
        write_favicon_cache_miss(&cache_dir, &host);
        return write_bytes_response(
            &mut stream,
            "404 Not Found",
            "text/plain",
            b"Favicon not found",
            "Cache-Control: public, max-age=86400\r\n",
            allowed_origin,
        )
        .await;
    }

    if path_only == "/discover-avatar" {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let platform = parse_query_param(query, "platform")
            .unwrap_or_default()
            .trim()
            .to_ascii_lowercase();
        let key = parse_query_param(query, "key")
            .unwrap_or_default()
            .trim()
            .to_string();
        if !is_valid_discover_avatar_key(&platform, &key) {
            return write_bytes_response(&mut stream, "400 Bad Request", "text/plain", b"Invalid avatar key", "", allowed_origin).await;
        }
        let cache_dir = avatar_cache_dir();
        match read_avatar_cache(&cache_dir, &platform, &key) {
            FaviconCacheEntry::Hit(bytes, ct) => {
                return write_bytes_response(
                    &mut stream,
                    "200 OK",
                    &ct,
                    &bytes,
                    "Cache-Control: public, max-age=2592000\r\n",
                    allowed_origin,
                )
                .await;
            }
            FaviconCacheEntry::Miss => {
                return write_bytes_response(
                    &mut stream,
                    "404 Not Found",
                    "text/plain",
                    b"Avatar not found",
                    "Cache-Control: public, max-age=21600\r\n",
                    allowed_origin,
                )
                .await;
            }
            FaviconCacheEntry::Expired => {}
        }
        let fetched = {
            let _permit = DISCOVER_AVATAR_SEMAPHORE.acquire().await.ok();
            match read_avatar_cache(&cache_dir, &platform, &key) {
                FaviconCacheEntry::Hit(bytes, ct) => Some((bytes, ct)),
                FaviconCacheEntry::Miss => None,
                FaviconCacheEntry::Expired => resolve_discover_avatar(&platform, &key).await,
            }
        };
        if let Some((bytes, mime)) = fetched {
            write_avatar_cache_hit(&cache_dir, &platform, &key, &bytes, &mime);
            return write_bytes_response(
                &mut stream,
                "200 OK",
                &mime,
                &bytes,
                "Cache-Control: public, max-age=2592000\r\n",
                allowed_origin,
            )
            .await;
        }
        write_avatar_cache_miss(&cache_dir, &platform, &key);
        return write_bytes_response(
            &mut stream,
            "404 Not Found",
            "text/plain",
            b"Avatar not found",
            "Cache-Control: public, max-age=21600\r\n",
            allowed_origin,
        )
        .await;
    }

    if path_only == "/luminary-avatar/duan-yongping.jpg" {
        return write_bytes_response(
            &mut stream,
            "200 OK",
            "image/jpeg",
            LUMINARY_AVATAR_DYP,
            "Cache-Control: public, max-age=604800\r\n",
            allowed_origin,
        )
        .await;
    }
    if path_only == "/luminary-avatar/zhang-yiming.jpg" {
        return write_bytes_response(
            &mut stream,
            "200 OK",
            "image/jpeg",
            LUMINARY_AVATAR_ZYM,
            "Cache-Control: public, max-age=604800\r\n",
            allowed_origin,
        )
        .await;
    }

    if path_only == "/img-proxy" {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let target_url = parse_query_param(query, "url").unwrap_or_default();
        let Some((dyn_referer, http)) = proxy_connection(&book_db, &target_url, false).await else {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Host not allowed", "", allowed_origin).await;
        };
        let referer = dyn_referer.as_str();
        let origin = referer.trim_end_matches('/');
        let req = http
            .get(&target_url)
            .header("User-Agent", MAC_SAFARI_UA)
            .header("Referer", referer)
            .header("Origin", origin)
            .header("Accept-Language", "zh-CN,zh;q=0.9,en;q=0.8")
            .header("Accept", "image/avif,image/webp,image/apng,image/*,*/*;q=0.8");
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                let mime = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .unwrap_or("image/jpeg")
                    .to_string();
                match crate::book_source::transport::read_limited(resp, 8 * 1024 * 1024).await {
                    Ok(bytes) => {
                        return write_bytes_response(
                            &mut stream,
                            "200 OK",
                            &mime,
                            &bytes,
                            "Cache-Control: private, max-age=86400\r\n",
                         allowed_origin)
                        .await;
                    }
                    _ => {
                        return write_bytes_response(&mut stream, "502 Bad Gateway", "text/plain", b"Image too large or unreadable", "", allowed_origin).await;
                    }
                }
            }
            _ => {
                return write_bytes_response(&mut stream, "502 Bad Gateway", "text/plain", b"Upstream image error", "", allowed_origin).await;
            }
        }
    }

    if path_only == "/plugin-asset" {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let ticket_id = parse_query_param(query, "ticket").unwrap_or_default();
        if ticket_id.is_empty() {
            return write_bytes_response(&mut stream, "400 Bad Request", "text/plain", b"Missing ticket", "", allowed_origin).await;
        }
        let Some(ticket) = crate::plugins::comic::resolve_plugin_asset_ticket(&ticket_id) else {
            return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Ticket expired or not found", "", allowed_origin).await;
        };
        if let Some(cached) = crate::plugins::comic::read_comic_cache(&data_dir, &ticket.url) {
            let mime = crate::plugins::comic::detect_image_mime(&ticket.url, &cached);
            return write_bytes_response(
                &mut stream,
                "200 OK",
                mime,
                &cached,
                "Cache-Control: private, max-age=3600\r\n",
                allowed_origin,
            )
            .await;
        }
        let http = crate::http_client::client();
        let mut req = http.get(&ticket.url);
        for (k, v) in &ticket.headers {
            if let (Ok(hk), Ok(hv)) = (
                reqwest::header::HeaderName::from_bytes(k.as_bytes()),
                reqwest::header::HeaderValue::from_str(v),
            ) {
                req = req.header(hk, hv);
            }
        }
        match req.send().await {
            Ok(resp) if resp.status().is_success() => {
                let upstream_mime = resp
                    .headers()
                    .get(reqwest::header::CONTENT_TYPE)
                    .and_then(|v| v.to_str().ok())
                    .filter(|s| s.to_ascii_lowercase().starts_with("image/"))
                    .map(String::from);
                match crate::book_source::transport::read_limited(
                    resp,
                    crate::plugins::comic::MAX_COMIC_PAGE_BYTES,
                )
                .await
                {
                    Ok(bytes) => {
                        crate::plugins::comic::write_comic_cache_atomic(&data_dir, &ticket.url, &bytes);
                        let mime = upstream_mime
                            .unwrap_or_else(|| crate::plugins::comic::detect_image_mime(&ticket.url, &bytes).to_string());
                        return write_bytes_response(
                            &mut stream,
                            "200 OK",
                            &mime,
                            &bytes,
                            "Cache-Control: private, max-age=3600\r\n",
                            allowed_origin,
                        )
                        .await;
                    }
                    Err(_) => {
                        return write_bytes_response(&mut stream, "502 Bad Gateway", "text/plain", b"Plugin asset too large or unreadable", "", allowed_origin).await;
                    }
                }
            }
            _ => {
                return write_bytes_response(&mut stream, "502 Bad Gateway", "text/plain", b"Upstream plugin asset error", "", allowed_origin).await;
            }
        }
    }

    if let Some(rest) = path_only.strip_prefix("/cbz-page/") {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let mut parts = rest.splitn(2, '/');
        let enc_id = parts.next().unwrap_or("");
        let idx_str = parts.next().unwrap_or("");
        let Ok(page_idx) = idx_str.parse::<usize>() else {
            return write_bytes_response(&mut stream, "400 Bad Request", "text/plain", b"Invalid page index", "", allowed_origin).await;
        };
        let book_id = urlencoding::decode(enc_id).unwrap_or_default();
        match crate::plugins::comic::read_cbz_page_bytes_from_db(&book_db, &book_id, page_idx) {
            Ok((bytes, mime)) => {
                return write_bytes_response(
                    &mut stream,
                    "200 OK",
                    mime,
                    &bytes,
                    "Cache-Control: private, max-age=86400\r\n",
                    allowed_origin,
                )
                .await;
            }
            Err(_) => {
                return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"CBZ page not found", "", allowed_origin).await;
            }
        }
    }

    if let Some(enc_id) = path_only.strip_prefix("/archive/") {
        let tok = parse_query_param(query, "token").unwrap_or_default();
        if tok != expected_token {
            return write_bytes_response(&mut stream, "403 Forbidden", "text/plain", b"Forbidden", "", allowed_origin).await;
        }
        let article_id = urlencoding::decode(enc_id).unwrap_or_default();
        if let Ok(data_dir) = crate::state::sip_data_dir() {
            let hash = crate::rss_api::sha256_short(&article_id);
            let p = data_dir.join("archives").join(format!("{hash}.html"));
            if p.is_file() {
                return serve_file_with_range(&mut stream, &p, "text/html; charset=utf-8", None, allowed_origin).await;
            }
        }
        return write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Archive not found", "", allowed_origin).await;
    }

    write_bytes_response(&mut stream, "404 Not Found", "text/plain", b"Not Found", "", allowed_origin).await
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn allowed_proxy_referer_covers_social_and_media_cdns() {
        assert_eq!(
            allowed_proxy_referer("https://video.twimg.com/ext_tw_video/1/vid.mp4"),
            Some("https://x.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://video.bsky.app/watch/did/playlist.m3u8"),
            Some("https://bsky.app/")
        );
        assert_eq!(
            allowed_proxy_referer("https://f.video.weibocdn.com/o0/abc.mp4"),
            Some("https://weibo.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://ws.miaopai.com/stream.mp4"),
            Some("https://weibo.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://cdnv2.ruguoapp.com/video/1.mp4"),
            Some("https://web.okjike.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://v.jike.city/media/2.m3u8"),
            Some("https://web.okjike.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://cdn.jellow.site/test.jpg"),
            Some("https://web.okjike.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://sns-video-bd.xhscdn.com/stream/3.mp4"),
            Some("https://www.xiaohongshu.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://upos-sz-mirror.bilivideo.com/upgcxcode/1.mp4"),
            Some("https://www.bilibili.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://hls.ted.com/project_masters/1253/manifest.m3u8"),
            Some("https://www.ted.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://py.tedcdn.com/consus/projects/demo-1200k.mp4"),
            Some("https://www.ted.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://pi.tedcdn.com/r/talkstar-assets.s3.amazonaws.com/thumb.jpg"),
            Some("https://www.ted.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://scontent.cdninstagram.com/v/t50/video.mp4"),
            Some("https://www.threads.net/")
        );
        assert_eq!(
            allowed_proxy_referer("https://picx.zhimg.com/v2-abc_r.jpg"),
            Some("https://www.zhihu.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://image.xyzcdn.net/test.jpg"),
            Some("https://www.xiaoyuzhoufm.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://i.redd.it/demo.png"),
            Some("https://www.reddit.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://avatars.githubusercontent.com/u/1?v=4"),
            Some("https://github.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://img1.doubanio.com/view/subject/l/public/s34000000.jpg"),
            Some("https://book.douban.com/")
        );
        assert_eq!(
            allowed_proxy_referer("https://cdn.v2ex.co/avatar/1.png"),
            Some("https://www.v2ex.com/")
        );
        assert_eq!(allowed_proxy_referer("https://evil.example.com/a.mp4"), None);
        assert_eq!(allowed_proxy_referer("file:///etc/passwd"), None);
    }

    #[test]
    fn rewrite_m3u8_playlist_resolves_relative_segments_and_keys() {
        let m3u8 = "#EXTM3U\n\
            #EXT-X-KEY:METHOD=AES-128,URI=\"keys/enc.key\"\n\
            #EXT-X-STREAM-INF:BANDWIDTH=800000\n\
            720p/sub.m3u8\n\
            #EXTINF:4.0,\n\
            seg001.ts\n";
        let rewritten = rewrite_m3u8_playlist(
            m3u8,
            "https://cdnv2.ruguoapp.com/hls/master.m3u8?v=1",
            "tok123",
        );
        assert!(rewritten.contains("/media-proxy/seg.key?token=tok123&url=https%3A%2F%2Fcdnv2.ruguoapp.com%2Fhls%2Fkeys%2Fenc.key"));
        assert!(rewritten.contains("/media-proxy/playlist.m3u8?token=tok123&url=https%3A%2F%2Fcdnv2.ruguoapp.com%2Fhls%2F720p%2Fsub.m3u8"));
        assert!(rewritten.contains("/media-proxy/seg.ts?token=tok123&url=https%3A%2F%2Fcdnv2.ruguoapp.com%2Fhls%2Fseg001.ts"));
    }

    #[test]
    fn youtube_embed_html_validates_id_and_enforces_referrer_policy() {
        assert!(build_youtube_embed_html("bad", 0, true, 1.0).is_none());
        assert!(build_youtube_embed_html("dQw4w9WgXc;", 0, true, 1.0).is_none());
        let html = build_youtube_embed_html("dQw4w9WgXcQ", 42, true, 1.5).expect("valid id");
        assert!(html.contains(r#"<meta name="referrer" content="strict-origin-when-cross-origin" />"#));
        assert!(html.contains(r#"iframe.referrerPolicy = "strict-origin-when-cross-origin";"#));
        assert!(html.contains("https://www.youtube-nocookie.com"));
        assert!(html.contains("window.__sipYtCmd"));
        assert!(html.contains(r#"controls: "0""#));
        assert!(html.contains(r#"id="yt-shield""#));
        assert!(html.contains("surface-click"));
        assert!(html.contains("START_SEC = 42"));
        assert!(html.contains("RATE = 1.5"));
    }

    #[test]
    fn embedded_joka_bundle_decompresses_and_retains_offline_wenkai_fallback() {
        let mut decoder = flate2::read::GzDecoder::new(JOKA_JS_GZ);
        let mut js = String::new();
        decoder.read_to_string(&mut js).expect("valid gzipped sip-joka.js.gz");
        assert!(js.len() > 50_000, "unexpectedly small joka bundle: {}", js.len());
        assert!(js.contains("fallbackFont"), "missing offline fallbackFont flag");
        assert!(js.contains("wenkai.ttf"), "missing bundled wenkai fallback asset");
    }

    #[test]
    fn vault_asset_supports_video_mime_head_and_range() {
        assert_eq!(vault_asset_mime(Path::new("video-01.mp4")), "video/mp4");
        assert_eq!(vault_asset_mime(Path::new("clip.m4v")), "video/mp4");
        assert_eq!(vault_asset_mime(Path::new("clip.webm")), "video/webm");
        assert_eq!(vault_asset_mime(Path::new("clip.mov")), "video/quicktime");
        assert_eq!(vault_asset_mime(Path::new("index.m3u8")), "application/vnd.apple.mpegurl");
        assert_eq!(vault_asset_mime(Path::new("track.mp3")), "audio/mpeg");
        assert_eq!(vault_asset_mime(Path::new("track.m4a")), "audio/mp4");

        let dir = std::env::temp_dir().join(format!("sip-vault-range-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("video-01.mp4");
        std::fs::write(&file, b"0123456789abcdefXYZ").unwrap();

        let rt = tokio::runtime::Runtime::new().unwrap();
        let (head_resp, range_resp) = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let roots = Arc::new(Mutex::new(vec![dir.to_string_lossy().to_string()]));
            let db = Arc::new(Mutex::new(BookDb::open(&dir.join("books.db"), &dir).unwrap()));
            let enc = urlencoding::encode(&file.to_string_lossy()).into_owned();

            let s_head = tokio::spawn({
                let r = Arc::clone(&roots);
                let d = Arc::clone(&db);
                let dd = dir.clone();
                async move {
                    let (s, _) = listener.accept().await.unwrap();
                    handle_conn(s, addr.port(), d, "tok", r, dd).await.unwrap();
                    listener
                }
            });
            let head_req = format!("HEAD /vault-asset/video-01.mp4?path={enc}&token=tok HTTP/1.1\r\nHost: localhost\r\n\r\n");
            let mut c1 = TcpStream::connect(addr).await.unwrap();
            c1.write_all(head_req.as_bytes()).await.unwrap();
            let mut b1 = Vec::new();
            c1.read_to_end(&mut b1).await.unwrap();
            let listener = s_head.await.unwrap();

            let s_range = tokio::spawn({
                let r = Arc::clone(&roots);
                let d = Arc::clone(&db);
                let dd = dir.clone();
                async move {
                    let (s, _) = listener.accept().await.unwrap();
                    handle_conn(s, addr.port(), d, "tok", r, dd).await.unwrap();
                }
            });
            let range_req = format!("GET /vault-asset/video-01.mp4?path={enc}&token=tok HTTP/1.1\r\nHost: localhost\r\nRange: bytes=0-15\r\n\r\n");
            let mut c2 = TcpStream::connect(addr).await.unwrap();
            c2.write_all(range_req.as_bytes()).await.unwrap();
            let mut b2 = Vec::new();
            c2.read_to_end(&mut b2).await.unwrap();
            s_range.await.unwrap();

            (
                String::from_utf8_lossy(&b1).into_owned(),
                String::from_utf8_lossy(&b2).into_owned(),
            )
        });

        let _ = std::fs::remove_dir_all(&dir);
        assert!(head_resp.starts_with("HTTP/1.1 200 OK\r\n"), "head: {head_resp}");
        assert!(head_resp.contains("Content-Type: video/mp4\r\n"), "head: {head_resp}");
        assert!(head_resp.contains("Content-Length: 19\r\n"), "head: {head_resp}");
        assert!(head_resp.contains("Accept-Ranges: bytes\r\n"), "head: {head_resp}");
        assert!(head_resp.ends_with("\r\n\r\n"), "HEAD must have empty body");

        assert!(range_resp.starts_with("HTTP/1.1 206 Partial Content\r\n"), "range: {range_resp}");
        assert!(range_resp.contains("Content-Type: video/mp4\r\n"), "range: {range_resp}");
        assert!(range_resp.contains("Content-Range: bytes 0-15/19\r\n"), "range: {range_resp}");
        assert!(range_resp.ends_with("\r\n\r\n0123456789abcdef"), "range: {range_resp}");
    }

    #[test]
    fn source_proxy_requires_enabled_exact_origin() {
        let dir = tempfile::tempdir().unwrap();
        let db = BookDb::open(&dir.path().join("books.db"), dir.path()).unwrap();
        let url = "https://novels.example.org";
        let source = crate::book_source::schema::LegadoBookSource {
            book_source_url: url.into(),
            book_source_name: "合成书源".into(),
            enabled: true,
            ..Default::default()
        };
        crate::book_source::db::upsert_sources(&db, &[source], "").unwrap();
        let matches = |raw| source_proxy_origin(&db, &reqwest::Url::parse(raw).unwrap()).is_some();
        assert!(matches("https://novels.example.org/cover"));
        assert!(!matches("http://novels.example.org"));
        assert!(!matches("https://novels.example.org:444"));
        assert!(!matches("https://other.example.org"));
        crate::book_source::db::set_source_enabled(&db, url, false).unwrap();
        assert!(!matches(url));
    }

    #[test]
    fn legado_manifest_and_book_route_guards() {
        let dir = std::env::temp_dir().join(format!("sip-legado-guard-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let db = Arc::new(Mutex::new(BookDb::open(&dir.join("books.db"), &dir).unwrap()));

        let make_item = |id: &str, title: &str| crate::book_db::BookItem {
            id: id.to_string(),
            file_path: String::new(),
            file_name: format!("{title}.legado"),
            format: "legado".to_string(),
            file_size: 0,
            file_hash: String::new(),
            title: title.to_string(),
            author: "作者".to_string(),
            language: "zh-CN".to_string(),
            cover_path: None,
            status: "unread".to_string(),
            progress_fraction: 0.0,
            last_cfi: String::new(),
            last_page: 1,
            total_pages: 1,
            current_chapter: "第1章".to_string(),
            reading_seconds: 0,
            is_starter: false,
            starter_id: None,
            linked_only: false,
            source_tag: "book_source".to_string(),
            added_at: 1,
            last_read_at: 1,
            highlight_count: 0,
            description: String::new(),
            tags: "网络书源".to_string(),
            publisher: "阅友小说".to_string(),
            isbn: String::new(),
            rating: 0.0,
            audio_path: String::new(),
            sync_status: String::new(),
            remote_path: String::new(),
            meta_updated_at: 1,
            serial_meta: None,
        };

        {
            let g = db.lock();
            g.upsert_book(&make_item("net:bd809853cd8971b9", "极品赘婿")).unwrap();
            g.conn().execute(
                "INSERT INTO legado_books (book_id, active_source_url, source_name, book_url, total_chapters)
                 VALUES (?1, ?2, ?3, ?4, 1)",
                rusqlite::params!["net:bd809853cd8971b9", "http://m.suixkan.com", "阅友小说", "http://m.suixkan.com/b/1.html"],
            ).unwrap();
            g.conn().execute(
                "INSERT INTO legado_chapters (book_id, chapter_idx, title, chapter_url)
                 VALUES (?1, 0, ?2, ?3)",
                rusqlite::params!["net:bd809853cd8971b9", "第1章 尤物妻子，破碎婚姻", "http://m.suixkan.com/b/1/1.html"],
            ).unwrap();

            g.upsert_book(&make_item("net:nometa", "缺元数据")).unwrap();

            g.upsert_book(&make_item("net:nochaps", "空目录")).unwrap();
            g.conn().execute(
                "INSERT INTO legado_books (book_id, active_source_url, source_name, book_url, total_chapters)
                 VALUES (?1, ?2, ?3, ?4, 0)",
                rusqlite::params!["net:nochaps", "http://m.suixkan.com", "阅友小说", "http://m.suixkan.com/b/2.html"],
            ).unwrap();
        }

        let rt = tokio::runtime::Runtime::new().unwrap();
        let (ok_resp, conflict_resp, nometa_resp, nochaps_resp) = rt.block_on(async {
            let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
            let addr = listener.local_addr().unwrap();
            let roots = Arc::new(Mutex::new(Vec::new()));

            async fn do_get(
                listener: &TcpListener,
                addr: std::net::SocketAddr,
                db: Arc<Mutex<BookDb>>,
                roots: Arc<Mutex<Vec<String>>>,
                data_dir: PathBuf,
                path: &str,
            ) -> String {
                let req = format!("GET {path} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n");
                let mut client = TcpStream::connect(addr).await.unwrap();
                let (server_stream, _) = listener.accept().await.unwrap();
                let srv = tokio::spawn(async move {
                    handle_conn(server_stream, addr.port(), db, "tok", roots, data_dir).await.unwrap();
                });
                client.write_all(req.as_bytes()).await.unwrap();
                let mut buf = Vec::new();
                client.read_to_end(&mut buf).await.unwrap();
                srv.await.unwrap();
                String::from_utf8_lossy(&buf).into_owned()
            }

            let ok = do_get(&listener, addr, Arc::clone(&db), Arc::clone(&roots), dir.clone(), "/legado-manifest/net%3Abd809853cd8971b9?token=tok").await;
            let conflict = do_get(&listener, addr, Arc::clone(&db), Arc::clone(&roots), dir.clone(), "/book/net%3Abd809853cd8971b9?token=tok").await;
            let nometa = do_get(&listener, addr, Arc::clone(&db), Arc::clone(&roots), dir.clone(), "/legado-manifest/net%3Anometa?token=tok").await;
            let nochaps = do_get(&listener, addr, Arc::clone(&db), Arc::clone(&roots), dir.clone(), "/legado-manifest/net%3Anochaps?token=tok").await;
            (ok, conflict, nometa, nochaps)
        });

        let _ = std::fs::remove_dir_all(&dir);
        assert!(ok_resp.starts_with("HTTP/1.1 200 OK\r\n"), "ok: {ok_resp}");
        assert!(ok_resp.contains("极品赘婿"), "ok body: {ok_resp}");
        assert!(conflict_resp.starts_with("HTTP/1.1 409 Conflict\r\n"), "conflict: {conflict_resp}");
        assert!(conflict_resp.contains("网络书源书籍请通过 /legado-manifest/ 协议读取"), "conflict body: {conflict_resp}");
        assert!(nometa_resp.starts_with("HTTP/1.1 404 Not Found\r\n"), "nometa: {nometa_resp}");
        assert!(nometa_resp.contains("缺少网络书源元数据"), "nometa body: {nometa_resp}");
        assert!(nochaps_resp.starts_with("HTTP/1.1 404 Not Found\r\n"), "nochaps: {nochaps_resp}");
        assert!(nochaps_resp.contains("当前书源目录为空"), "nochaps body: {nochaps_resp}");
    }

    #[test]
    fn book_server_origin_guard_enforces_no_wildcard_and_blocks_cross_origin() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Mutex::new(BookDb::open(&dir.path().join("books.db"), dir.path()).unwrap()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let srv = BookAssetServer::start(&rt, Arc::clone(&db), dir.path().to_path_buf()).unwrap();
        let port = srv.port;
        let same_origin = format!("http://127.0.0.1:{port}");

        let (no_origin, same, other_port, evil, rebind, cross_site) = rt.block_on(async {
            async fn raw_get(port: u16, req: &str) -> String {
                let mut s = TcpStream::connect(("127.0.0.1", port)).await.unwrap();
                s.write_all(req.as_bytes()).await.unwrap();
                let mut buf = Vec::new();
                s.read_to_end(&mut buf).await.unwrap();
                String::from_utf8_lossy(&buf).into_owned()
            }
            let r1 = raw_get(port, &format!("GET /engine/index.html HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nConnection: close\r\n\r\n")).await;
            let r2 = raw_get(port, &format!("GET /engine/index.html HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: {same_origin}\r\nConnection: close\r\n\r\n")).await;
            let r3 = raw_get(port, &format!("GET /ocr?bookId=a&page=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: http://127.0.0.1:9999\r\nConnection: close\r\n\r\n")).await;
            let r4 = raw_get(port, &format!("GET /engine/index.html HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nOrigin: https://evil.example\r\nConnection: close\r\n\r\n")).await;
            let r5 = raw_get(port, &format!("GET /engine/index.html HTTP/1.1\r\nHost: evil.example:{port}\r\nConnection: close\r\n\r\n")).await;
            let r6 = raw_get(port, &format!("GET /ocr?bookId=a&page=1 HTTP/1.1\r\nHost: 127.0.0.1:{port}\r\nSec-Fetch-Site: cross-site\r\nConnection: close\r\n\r\n")).await;
            (r1, r2, r3, r4, r5, r6)
        });

        assert!(no_origin.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(!no_origin.contains("Access-Control-Allow-Origin"));
        assert!(same.starts_with("HTTP/1.1 200 OK\r\n"));
        assert!(same.contains(&format!("Access-Control-Allow-Origin: {same_origin}\r\n")));
        assert!(other_port.starts_with("HTTP/1.1 403 Forbidden\r\n"));
        assert!(evil.starts_with("HTTP/1.1 403 Forbidden\r\n"));
        assert!(rebind.starts_with("HTTP/1.1 403 Forbidden\r\n"));
        assert!(cross_site.starts_with("HTTP/1.1 403 Forbidden\r\n"));
    }

    #[test]
    fn luminary_avatar_and_thumb_routes_return_valid_http_headers_and_jpeg_bytes() {
        let dir = tempfile::tempdir().unwrap();
        let db = Arc::new(Mutex::new(BookDb::open(&dir.path().join("books.db"), dir.path()).unwrap()));
        let rt = tokio::runtime::Runtime::new().unwrap();
        let srv = BookAssetServer::start(&rt, Arc::clone(&db), dir.path().to_path_buf()).unwrap();

        let unlisted = "https://unlisted.example.com/cover.jpg";
        assert_eq!(srv.cached_thumb_url(unlisted), unlisted);
        assert!(srv.cached_thumb_url("https://covers.openlibrary.org/b/id/1-L.jpg").contains("/luminary-thumb?"));
        assert!(srv.cached_thumb_url("https://i.ytimg.com/vi/abc/hqdefault.jpg").contains("/luminary-thumb?"));

        let unique_thumb = format!("https://i.ytimg.com/vi/sip_test_{}/hqdefault.jpg", std::process::id());
        let fake_jpeg = vec![0xFFu8, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0xFF, 0xD9];
        let cache_dir = std::env::var_os("HOME")
            .map(|h| std::path::PathBuf::from(h).join("Library/Caches/sip-luminary-thumbs"))
            .unwrap_or_else(|| std::env::temp_dir().join("sip-luminary-thumbs"));
        std::fs::create_dir_all(&cache_dir).unwrap();
        let key = crate::book_db::sha256_bytes(unique_thumb.as_bytes());
        let short = &key[..24.min(key.len())];
        let img_path = cache_dir.join(format!("{short}.img"));
        let mime_path = cache_dir.join(format!("{short}.mime"));
        std::fs::write(&img_path, &fake_jpeg).unwrap();
        std::fs::write(&mime_path, b"image/jpeg").unwrap();

        let dyp_url = srv.luminary_avatar_url("duan-yongping.jpg");
        let zym_url = srv.luminary_avatar_url("zhang-yiming.jpg");
        let thumb_url = srv.cached_thumb_url(&unique_thumb);

        let res = rt.block_on(async {
            let client = reqwest::Client::builder().no_proxy().build().unwrap();
            let fetch = |u: String| {
                let c = client.clone();
                async move {
                    let r = c.get(&u).send().await.unwrap();
                    let status = r.status();
                    let ct = r.headers().get("content-type").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    let cc = r.headers().get("cache-control").and_then(|v| v.to_str().ok()).unwrap_or("").to_string();
                    let body = r.bytes().await.unwrap().to_vec();
                    (status, ct, cc, body)
                }
            };
            (fetch(dyp_url).await, fetch(zym_url).await, fetch(thumb_url).await)
        });

        let _ = std::fs::remove_file(&img_path);
        let _ = std::fs::remove_file(&mime_path);

        let (dyp, zym, th) = res;
        assert_eq!(dyp.0, reqwest::StatusCode::OK);
        assert_eq!(dyp.1, "image/jpeg");
        assert_eq!(dyp.2, "public, max-age=604800");
        assert!(dyp.3.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert_eq!(dyp.3, LUMINARY_AVATAR_DYP);

        assert_eq!(zym.0, reqwest::StatusCode::OK);
        assert_eq!(zym.1, "image/jpeg");
        assert_eq!(zym.2, "public, max-age=604800");
        assert!(zym.3.starts_with(&[0xFF, 0xD8, 0xFF]));
        assert_eq!(zym.3, LUMINARY_AVATAR_ZYM);

        assert_eq!(th.0, reqwest::StatusCode::OK);
        assert_eq!(th.1, "image/jpeg");
        assert_eq!(th.2, "public, max-age=2592000");
        assert_eq!(th.3, fake_jpeg);
    }

    #[test]
    fn accept_backoff_is_bounded_exponential() {
        assert_eq!(next_accept_backoff_ms(0), 100);
        assert_eq!(next_accept_backoff_ms(1), 100);
        assert_eq!(next_accept_backoff_ms(2), 200);
        assert_eq!(next_accept_backoff_ms(3), 400);
        assert_eq!(next_accept_backoff_ms(4), 800);
        assert_eq!(next_accept_backoff_ms(5), 1000);
        assert_eq!(next_accept_backoff_ms(100), 1000);
    }

    #[test]
    fn valid_favicon_host_accepts_public_dns_and_rejects_unsafe_inputs() {
        assert!(is_valid_favicon_host("paulgraham.com"));
        assert!(is_valid_favicon_host("blog.qiaomu.ai"));
        assert!(is_valid_favicon_host("simonwillison.net"));
        assert!(is_valid_favicon_host("a.b"));

        for bad in [
            "127.0.0.1",
            "[::1]",
            "::1",
            "localhost",
            "foo.local",
            "svc.internal",
            "sub.localhost",
            "mp.weixin.qq.com",
            "feedburner.com",
            "feeds.feedburner.com",
            "../etc",
            "http://a.com",
            "a..b.com",
            ".example.com",
            "example.com.",
            "-example.com",
            "example.com-",
            "ab",
            "Example.com",
            " example.com",
        ] {
            assert!(!is_valid_favicon_host(bad), "expected reject for {bad}");
        }
    }

    #[test]
    fn detect_favicon_mime_validates_magic_bytes_and_rejects_html_or_tiny() {
        let mut png = vec![0x89, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A];
        png.extend_from_slice(&[0u8; 16]);
        assert_eq!(detect_favicon_mime(&png, "application/octet-stream").as_deref(), Some("image/png"));

        let mut ico = vec![0x00, 0x00, 0x01, 0x00];
        ico.extend_from_slice(&[0u8; 16]);
        assert_eq!(detect_favicon_mime(&ico, "text/plain").as_deref(), Some("image/x-icon"));

        let mut jpeg = vec![0xFF, 0xD8, 0xFF, 0xE0];
        jpeg.extend_from_slice(&[0u8; 16]);
        assert_eq!(detect_favicon_mime(&jpeg, "").as_deref(), Some("image/jpeg"));

        let mut gif = b"GIF89a".to_vec();
        gif.extend_from_slice(&[0u8; 16]);
        assert_eq!(detect_favicon_mime(&gif, "").as_deref(), Some("image/gif"));

        let mut webp = b"RIFF\x10\x00\x00\x00WEBP".to_vec();
        webp.extend_from_slice(&[0u8; 16]);
        assert_eq!(detect_favicon_mime(&webp, "").as_deref(), Some("image/webp"));

        let html = b"<html><body>404 Not Found</body></html>";
        assert_eq!(detect_favicon_mime(html, "text/html"), None);
        assert_eq!(detect_favicon_mime(html, "image/png"), None);
        assert_eq!(detect_favicon_mime(b"<svg xmlns='http://www.w3.org/2000/svg'></svg>", "image/svg+xml"), None);
        assert_eq!(detect_favicon_mime(&[0x89, 0x50, 0x4E, 0x47, 0x00], "image/png"), None);
        let oversized = vec![0x89u8; FAVICON_MAX_BYTES + 1];
        assert_eq!(detect_favicon_mime(&oversized, "image/png"), None);
    }

    #[test]
    fn site_favicon_url_encodes_valid_host_and_rejects_invalid() {
        let srv = BookAssetServer {
            port: 12345,
            token: "tok123".to_string(),
            vault_roots: Arc::new(Mutex::new(Vec::new())),
        };
        assert_eq!(
            srv.site_favicon_url("  PaulGraham.COM "),
            Some("http://127.0.0.1:12345/site-favicon?host=paulgraham.com&token=tok123".to_string())
        );
        assert_eq!(srv.site_favicon_url("localhost"), None);
        assert_eq!(srv.site_favicon_url("127.0.0.1"), None);
        assert_eq!(srv.site_favicon_url("mp.weixin.qq.com"), None);
    }

    #[test]
    fn favicon_cache_round_trip_in_temp_dir() {
        let dir = tempfile::tempdir().unwrap();
        let host = "blog.qiaomu.ai";
        assert!(matches!(read_favicon_cache(dir.path(), host), FaviconCacheEntry::Expired));

        write_favicon_cache_miss(dir.path(), host);
        assert!(matches!(read_favicon_cache(dir.path(), host), FaviconCacheEntry::Miss));

        let payload = vec![0x89u8, 0x50, 0x4E, 0x47, 0x0D, 0x0A, 0x1A, 0x0A, 1, 2, 3, 4, 5, 6, 7, 8];
        write_favicon_cache_hit(dir.path(), host, &payload, "image/png");
        match read_favicon_cache(dir.path(), host) {
            FaviconCacheEntry::Hit(bytes, mime) => {
                assert_eq!(bytes, payload);
                assert_eq!(mime, "image/png");
            }
            _ => panic!("expected cache hit"),
        }
        let short = favicon_cache_key(host);
        assert!(!dir.path().join(format!("{short}.miss")).exists());
        assert!(!dir.path().join(format!("{short}.tmp")).exists());
    }

    #[test]
    fn discover_avatar_url_builders_validate_keys_and_block_ssrf() {
        let srv = BookAssetServer {
            port: 12345,
            token: "tok123".to_string(),
            vault_roots: Arc::new(Mutex::new(Vec::new())),
        };
        let hash = "e531a18b21c34cf787b83ab444eef659d7a980de";
        assert_eq!(
            srv.discover_wechat_avatar_url(&format!("https://wechat2rss.bestblogs.dev/feed/{hash}.xml")),
            Some(format!("http://127.0.0.1:12345/discover-avatar?platform=wechat&key={hash}&token=tok123"))
        );
        assert_eq!(srv.discover_wechat_avatar_url("https://evil.example/feed/123.xml"), None);
        assert_eq!(srv.discover_wechat_avatar_url("https://wechat2rss.bestblogs.dev/feed/../../etc/passwd.xml"), None);

        assert_eq!(
            srv.discover_social_avatar_url("x", "@Karpathy", "https://x.com/karpathy"),
            Some("http://127.0.0.1:12345/discover-avatar?platform=x&key=karpathy&token=tok123".to_string())
        );
        assert_eq!(
            srv.discover_social_avatar_url("github", "ggml-org/llama.cpp", "https://github.com/ggml-org/llama.cpp"),
            Some("http://127.0.0.1:12345/discover-avatar?platform=github&key=ggml-org&token=tok123".to_string())
        );
        assert_eq!(
            srv.discover_social_avatar_url("github", "trending/daily", "https://github.com/trending"),
            Some("http://127.0.0.1:12345/discover-avatar?platform=github&key=github&token=tok123".to_string())
        );
        assert_eq!(
            srv.discover_social_avatar_url("bluesky", "@simonwillison.net", "https://bsky.app/profile/simonwillison.net"),
            Some("http://127.0.0.1:12345/discover-avatar?platform=bluesky&key=simonwillison.net&token=tok123".to_string())
        );
        assert_eq!(
            srv.discover_social_avatar_url("bilibili", "bili:946974", "https://space.bilibili.com/946974"),
            Some("http://127.0.0.1:12345/discover-avatar?platform=bilibili&key=946974&token=tok123".to_string())
        );
        assert_eq!(
            srv.discover_social_avatar_url("weibo", "uid:1749127163", "https://weibo.com/u/1749127163"),
            Some("http://127.0.0.1:12345/discover-avatar?platform=weibo&key=1749127163&token=tok123".to_string())
        );
        assert_eq!(
            srv.discover_social_avatar_url("hn", "HN Front Page", "https://news.ycombinator.com/"),
            Some("http://127.0.0.1:12345/site-favicon?host=news.ycombinator.com&token=tok123".to_string())
        );
        assert!(!is_valid_discover_avatar_key("x", "../admin"));
        assert!(!is_valid_discover_avatar_key("bilibili", "abc"));
        assert!(!is_valid_discover_avatar_key("unknown", "foo"));
    }

    #[test]
    fn rss_and_og_image_extractors_and_avatar_cache_round_trip() {
        let xml = r#"<rss><channel><title>新智元</title><image>
            <url><![CDATA[http://wx.qlogo.cn/mmhead/abc123/0?a=1&amp;b=2]]></url>
            <title>新智元</title>
        </image></channel></rss>"#;
        assert_eq!(
            extract_rss_channel_image_url(xml).as_deref(),
            Some("https://wx.qlogo.cn/mmhead/abc123/0?a=1&b=2")
        );
        let evil_xml = r#"<rss><channel><image><url>https://127.0.0.1/secret.png</url></image></channel></rss>"#;
        assert_eq!(extract_rss_channel_image_url(evil_xml), None);

        let html = r#"<html><head><meta property="og:image" content="https://i.pinimg.com/280x280_RS/ab/cd.jpg"/></head></html>"#;
        assert_eq!(
            extract_og_image_url(html, &["pinimg.com"]).as_deref(),
            Some("https://i.pinimg.com/280x280_RS/ab/cd.jpg")
        );
        assert_eq!(extract_og_image_url(html, &["ruguoapp.com"]), None);

        let dir = tempfile::tempdir().unwrap();
        assert!(matches!(read_avatar_cache(dir.path(), "x", "karpathy"), FaviconCacheEntry::Expired));
        write_avatar_cache_miss(dir.path(), "x", "karpathy");
        assert!(matches!(read_avatar_cache(dir.path(), "x", "karpathy"), FaviconCacheEntry::Miss));
        let mut jpeg = vec![0xFFu8, 0xD8, 0xFF, 0xE0];
        jpeg.resize(128, 0x42);
        assert_eq!(detect_avatar_mime(&jpeg, "application/octet-stream").as_deref(), Some("image/jpeg"));
        write_avatar_cache_hit(dir.path(), "x", "karpathy", &jpeg, "image/jpeg");
        match read_avatar_cache(dir.path(), "x", "karpathy") {
            FaviconCacheEntry::Hit(bytes, mime) => {
                assert_eq!(bytes, jpeg);
                assert_eq!(mime, "image/jpeg");
            }
            _ => panic!("expected avatar cache hit"),
        }
    }
}
