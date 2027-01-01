/**
 * [INPUT]: wechat_mp、everyinfra 与 social 接口的离线合成状态与本地 Mock HTTP 服务。
 * [OUTPUT]: 验证桌面端微信公众平台扫码登录已停用，无 Key 报错引导 EveryInfra，且 EveryInfra 优先承担公众号搜索、订阅、链接回退与追更刷新。
 * [POS]: wechat_mp 专用离线回归。
 * [PROTOCOL]: Update this header on change, then check AGENTS.md
 */
use super::*;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

async fn spawn_everyinfra_mock(
    handler: impl Fn(&Value) -> (u16, Value) + Send + Sync + 'static,
) -> (String, Arc<AtomicUsize>) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let addr = listener.local_addr().unwrap();
    let count = Arc::new(AtomicUsize::new(0));
    let count_ref = Arc::clone(&count);
    let handler = Arc::new(handler);
    tokio::spawn(async move {
        loop {
            let Ok((mut sock, _)) = listener.accept().await else {
                break;
            };
            let count_ref = Arc::clone(&count_ref);
            let handler = Arc::clone(&handler);
            tokio::spawn(async move {
                let mut buf = Vec::with_capacity(8192);
                let mut chunk = [0u8; 4096];
                let mut content_len: Option<usize> = None;
                let mut header_end: Option<usize> = None;
                loop {
                    let Ok(n) = sock.read(&mut chunk).await else {
                        return;
                    };
                    if n == 0 {
                        break;
                    }
                    buf.extend_from_slice(&chunk[..n]);
                    if header_end.is_none() {
                        if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                            header_end = Some(pos + 4);
                            let headers = String::from_utf8_lossy(&buf[..pos]);
                            for line in headers.lines() {
                                if let Some((k, v)) = line.split_once(':') {
                                    if k.trim().eq_ignore_ascii_case("content-length") {
                                        content_len = v.trim().parse::<usize>().ok();
                                    }
                                }
                            }
                        }
                    }
                    if let Some(he) = header_end {
                        let cl = content_len.unwrap_or(0);
                        if buf.len() >= he + cl {
                            break;
                        }
                    }
                }
                count_ref.fetch_add(1, Ordering::SeqCst);
                let body = header_end
                    .map(|he| String::from_utf8_lossy(&buf[he..]).to_string())
                    .unwrap_or_default();
                let parsed: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                let (status, resp_json) = handler(&parsed);
                let resp_body = resp_json.to_string();
                let raw = format!(
                    "HTTP/1.1 {status} OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{resp_body}",
                    resp_body.len()
                );
                let _ = sock.write_all(raw.as_bytes()).await;
            });
        }
    });
    (format!("http://{addr}"), count)
}

#[test]
fn wechat_mp_login_check_is_disabled_without_network() {
    let dir = tempfile::tempdir().unwrap();
    let state = crate::test_state::make_test_state(dir.path());
    let res = state
        .rt
        .block_on(test_wechat_mp_connection(&state))
        .unwrap();
    assert_eq!(res["ok"], false);
    assert_eq!(res["platform"], "wechat");
    assert_eq!(res["circuitOpen"], false);
    let msg = res["message"].as_str().unwrap_or("");
    assert!(msg.contains("已取消微信公众平台扫码登录"));
}

#[test]
fn social_config_always_reports_wechat_mp_disabled() {
    let dir = tempfile::tempdir().unwrap();
    let state = crate::test_state::make_test_state(dir.path());
    state
        .set_local_api_key(KEY_WECHAT_MP_COOKIE, "legacy_cookie=1")
        .unwrap();
    state
        .set_local_api_key(KEY_WECHAT_MP_TOKEN, "123456789")
        .unwrap();
    let cfg = crate::social::get_social_config(&state);
    assert_eq!(cfg["wechatMpConfigured"], false);
    assert_eq!(cfg["wechatMpCookieConfigured"], false);
    assert_eq!(cfg["wechatMpTokenConfigured"], false);
    assert_eq!(cfg["wechatMpCookieMask"], "");
    assert_eq!(cfg["wechatCircuitOpen"], false);
}

#[test]
fn search_and_subscribe_without_api_keys_explain_supported_channels() {
    let dir = tempfile::tempdir().unwrap();
    let state = crate::test_state::make_test_state(dir.path());
    state
        .set_local_api_key(KEY_WECHAT_MP_COOKIE, "legacy_cookie=1")
        .unwrap();
    state
        .set_local_api_key(KEY_WECHAT_MP_TOKEN, "123456789")
        .unwrap();

    let search_err = state
        .rt
        .block_on(search_wechat_accounts(&state, "不存在的公众号测试", 5))
        .unwrap_err()
        .to_string();
    assert!(search_err.contains("EveryInfra"));
    assert!(search_err.contains("极致了"));
    assert!(!search_err.contains("登录微信公众平台"));

    let sub_err = state
        .rt
        .block_on(subscribe_wechat_by_name(
            &state,
            "肯定不存在的测试公众号-xyz-99999",
            None,
            None,
            None,
            None,
        ))
        .unwrap_err()
        .to_string();
    assert!(sub_err.contains("EveryInfra"));
    assert!(sub_err.contains("极致了"));
    assert!(!sub_err.contains("扫码登录微信公众平台"));
}

#[test]
fn everyinfra_only_search_subscribe_and_refresh_wechat_oa() {
    let dir = tempfile::tempdir().unwrap();
    let state = crate::test_state::make_test_state(dir.path());
    state
        .set_local_api_key(crate::everyinfra::KEY_EVERYINFRA_KEY, "ei_test_wx_only_1234")
        .unwrap();

    let refresh_round = Arc::new(AtomicUsize::new(0));
    let round_ref = Arc::clone(&refresh_round);
    state.rt.block_on(async {
        let _lock = crate::everyinfra::TEST_BASE_URL_LOCK.lock().await;
        crate::everyinfra::clear_cache_for_test();
        WECHAT_SEARCH_CACHE.lock().clear();

        let (base, _count) = spawn_everyinfra_mock(move |req| {
            let platform = req["platform"].as_str().unwrap_or("");
            let action = req["action"].as_str().unwrap_or("");
            match (platform, action) {
                ("wechat_oa", "account_search") => (
                    200,
                    json!({
                        "results": [{
                            "name": "合成测试公众号-EI",
                            "biz": "",
                            "ghid": "gh_ei_only_01",
                            "alias": "ei_demo",
                            "description": "EveryInfra 搜索返回的候选"
                        }]
                    }),
                ),
                ("wechat_oa", "account_articles") => {
                    let r = round_ref.fetch_add(1, Ordering::SeqCst);
                    let mut results = vec![json!({
                        "title": "第一篇公众号文章",
                        "url": "https://mp.weixin.qq.com/s?__biz=MzI0MTI=&mid=1001&idx=1&sn=aaa&chksm=dropme",
                        "summary": "第一篇摘要",
                        "account_name": "合成测试公众号-EI",
                        "account_ghid": "gh_ei_only_01",
                        "posted_at": "2026-12-20T08:00:00Z"
                    })];
                    if r >= 1 {
                        results.push(json!({
                            "title": "第二篇新增公众号文章",
                            "url": "https://mp.weixin.qq.com/s?__biz=MzI0MTI=&mid=1002&idx=1&sn=bbb",
                            "summary": "第二篇摘要",
                            "account_name": "合成测试公众号-EI",
                            "account_ghid": "gh_ei_only_01",
                            "posted_at": "2026-12-21T08:00:00Z"
                        }));
                    }
                    (200, json!({ "results": results }))
                }
                _ => (404, json!({})),
            }
        })
        .await;
        let _guard = crate::everyinfra::override_base_url_for_test(base);

        let (accounts, cached, remain, source) =
            search_wechat_accounts(&state, "合成测试公众号-EI", 5)
                .await
                .unwrap();
        assert!(!cached);
        assert_eq!(remain, None);
        assert_eq!(source, "everyinfra");
        assert_eq!(accounts.len(), 1);
        assert_eq!(accounts[0].ghid, "gh_ei_only_01");

        let (feed, count) = subscribe_wechat_by_name(
            &state,
            "合成测试公众号-EI",
            None,
            Some("gh_ei_only_01"),
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(count, 1);
        assert_eq!(feed.url, "wechat-mp://MzI0MTI=");
        assert_eq!(feed.platform, "wechat");
        assert_eq!(feed.handle, "gh_ei_only_01");

        let articles = state
            .rss_db
            .lock()
            .list_articles(None, Some(&feed.id), None, None, false, false, None, 20)
            .unwrap();
        assert_eq!(articles.len(), 1);
        assert_eq!(articles[0].origin, "personal");
        assert!(articles[0].social_meta_json.is_none());
        assert!(!articles[0].link.contains("chksm="));

        // Clear EveryInfra memory cache to simulate a later refresh returning a new article
        crate::everyinfra::clear_cache_for_test();
        let (total, added) = refresh_wechat_feed(&state, &feed).await.unwrap();
        assert_eq!(total, 2);
        assert_eq!(added, 1);
    });
}

#[test]
fn everyinfra_takes_priority_over_dajiala_when_both_configured() {
    let dir = tempfile::tempdir().unwrap();
    let state = crate::test_state::make_test_state(dir.path());
    state
        .set_local_api_key(crate::everyinfra::KEY_EVERYINFRA_KEY, "ei_priority_key_1234")
        .unwrap();
    state
        .set_local_api_key(KEY_WECHAT_DAJIALA_KEY, "dajiala_unused_key_9999")
        .unwrap();

    state.rt.block_on(async {
        let _lock = crate::everyinfra::TEST_BASE_URL_LOCK.lock().await;
        crate::everyinfra::clear_cache_for_test();
        WECHAT_SEARCH_CACHE.lock().clear();

        let (base, count) = spawn_everyinfra_mock(|req| {
            if req["platform"] == "wechat_oa" && req["action"] == "account_search" {
                (
                    200,
                    json!({
                        "results": [{
                            "name": "优先走EI公众号",
                            "biz": "MzA5OTk=",
                            "ghid": "gh_ei_priority"
                        }]
                    }),
                )
            } else {
                (404, json!({}))
            }
        })
        .await;
        let _guard = crate::everyinfra::override_base_url_for_test(base);

        let (accounts, _cached, _remain, source) =
            search_wechat_accounts(&state, "优先走EI公众号", 5)
                .await
                .unwrap();
        assert_eq!(source, "everyinfra");
        assert_eq!(accounts.len(), 1);
        assert_eq!(count.load(Ordering::SeqCst), 1);
    });
}

#[test]
fn everyinfra_url_subscribe_falls_back_when_direct_html_unavailable() {
    let dir = tempfile::tempdir().unwrap();
    let state = crate::test_state::make_test_state(dir.path());
    state
        .set_local_api_key(crate::everyinfra::KEY_EVERYINFRA_KEY, "ei_url_fallback_1234")
        .unwrap();

    state.rt.block_on(async {
        let _lock = crate::everyinfra::TEST_BASE_URL_LOCK.lock().await;
        crate::everyinfra::clear_cache_for_test();

        let (base, count) = spawn_everyinfra_mock(|req| {
            if req["platform"] == "wechat_oa" && req["action"] == "account_articles" {
                (
                    200,
                    json!({
                        "results": [{
                            "title": "回退订阅文章",
                            "url": "https://mp.weixin.qq.com/s?__biz=MzE4ODg=&mid=2001&idx=1&sn=fb",
                            "summary": "回退摘要",
                            "account_name": "链接回退公众号",
                            "account_ghid": "gh_url_fb",
                            "posted_at": "2026-12-22T09:00:00Z"
                        }]
                    }),
                )
            } else {
                (404, json!({}))
            }
        })
        .await;
        let _guard = crate::everyinfra::override_base_url_for_test(base);

        // Unreachable local mp.weixin.qq.com-shaped URL forces direct HTML failure
        // Actually use a non-matching host so no external network request is made
        let (feed, n) = subscribe_wechat_url(
            &state,
            "http://127.0.0.1:9/mp.weixin.qq.com/s?demo=1",
            None,
            None,
        )
        .await
        .unwrap();
        assert_eq!(n, 1);
        assert_eq!(feed.title, "链接回退公众号");
        assert_eq!(feed.url, "wechat-mp://MzE4ODg=");
        assert_eq!(feed.handle, "gh_url_fb");
        assert_eq!(count.load(Ordering::SeqCst), 1);
    });
}
