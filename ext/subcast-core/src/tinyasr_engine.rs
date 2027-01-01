//! [INPUT]: 内嵌 Silero VAD (silero_vad.onnx.gz) 与 tinylid (tinylid.bin.gz)，按需下载的 TinyASR .tzf 模型，以及 crate::asr::AsrContext 热词。
//! [OUTPUT]: 提供内置纯 Rust 极速离线 ASR 推理、多窗口语种识别与中英模型自动路由/回退、TZF 魔数校验与首端去静音修复（规避 >=300ms 静音吞首句问题）。
//! [POS]: 与 whisper / crispasr 并列的内置 CPU 零依赖引擎，供长音频转写、跟读打分、桌面听写与浏览器桥共用。
//! [PROTOCOL]: Update this header on change, then check AGENTS.md
use crate::asr::{AsrContext, WorkerResult};
use crate::model::{Segment, WordTiming};
use anyhow::{anyhow, Context, Result};
use flate2::read::GzDecoder;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, OnceLock};

const EMBEDDED_VAD_GZ: &[u8] = include_bytes!("../assets/tinyasr/silero_vad.onnx.gz");
const EMBEDDED_LID_GZ: &[u8] = include_bytes!("../assets/tinyasr/tinylid.bin.gz");

const SAMPLE_RATE: usize = 16_000;
const CHUNK_SAMPLES: usize = 5 * SAMPLE_RATE;
const MIN_TZF_BYTES: u64 = 20 * 1_048_576;

pub const MODEL_ZH: &str = "tinyasr-zh";
pub const MODEL_EN: &str = "tinyasr-en";

pub fn sibling_model_id(model_id: &str) -> Option<&'static str> {
    match model_id.trim() {
        MODEL_EN => Some(MODEL_ZH),
        MODEL_ZH => Some(MODEL_EN),
        _ => None,
    }
}

pub fn is_zh_lang(lang: &str) -> bool {
    let base = lang
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-");
    let base = base.split('-').next().unwrap_or("");
    matches!(base, "zh" | "yue")
}

pub fn is_en_ru_uk_lang(lang: &str) -> bool {
    let base = lang
        .trim()
        .to_ascii_lowercase()
        .replace('_', "-");
    let base = base.split('-').next().unwrap_or("");
    matches!(base, "en" | "ru" | "uk")
}

#[derive(Debug, Clone, PartialEq)]
pub struct TinyAsrRoute {
    pub target_model: String,
    pub switched: bool,
    pub detected_lang: Option<String>,
    pub confidence: f32,
    pub auto_download: bool,
}

/// Sample up to 3 bounded windows across the audio so long podcasts with an English intro
/// don't misclassify the whole show and Silero VAD never scans hours of PCM.
/// Returns `Some((lang_code, avg_confidence, all_windows_agree))`.
pub fn detect_tinyasr_language(pcm: &[f32]) -> Option<(String, f32, bool)> {
    if pcm.len() < SAMPLE_RATE / 4 {
        return None;
    }
    let model = lid_model().ok()?;
    let win_len = 45 * SAMPLE_RATE;
    let windows: Vec<&[f32]> = if pcm.len() <= 90 * SAMPLE_RATE {
        vec![pcm]
    } else {
        let mut starts = vec![
            0usize,
            (pcm.len() * 35 / 100).min(pcm.len().saturating_sub(win_len)),
            (pcm.len() * 70 / 100).min(pcm.len().saturating_sub(win_len)),
        ];
        starts.dedup();
        starts
            .into_iter()
            .map(|s| &pcm[s..(s + win_len).min(pcm.len())])
            .collect()
    };

    let candidates = ["zh", "en", "ru", "uk"];
    let mut votes: Vec<(String, f32)> = Vec::new();
    for win in windows {
        if let Some((lang, prob)) = model.detect(win, &candidates) {
            votes.push((lang, prob));
        }
    }
    let total = votes.len();
    if total == 0 {
        return None;
    }

    let zh_probs: Vec<f32> = votes
        .iter()
        .filter(|(l, _)| is_zh_lang(l))
        .map(|(_, p)| *p)
        .collect();
    if !zh_probs.is_empty() {
        let zh_votes = zh_probs.len();
        let avg_zh = zh_probs.iter().sum::<f32>() / zh_votes as f32;
        if (zh_votes * 2 >= total && avg_zh >= 0.50) || (total == 1 && avg_zh >= 0.55) {
            return Some(("zh".to_string(), avg_zh, zh_votes == total));
        }
    }

    let mut best_lang: Option<String> = None;
    let mut best_count = 0usize;
    let mut best_sum = 0.0f32;
    for candidate in ["en", "ru", "uk"] {
        let matching: Vec<f32> = votes
            .iter()
            .filter(|(l, _)| l.eq_ignore_ascii_case(candidate))
            .map(|(_, p)| *p)
            .collect();
        let count = matching.len();
        let sum: f32 = matching.iter().sum();
        if count > best_count || (count == best_count && count > 0 && sum > best_sum) {
            best_lang = Some(candidate.to_string());
            best_count = count;
            best_sum = sum;
        }
    }
    if let Some(lang) = best_lang {
        let avg = best_sum / best_count.max(1) as f32;
        return Some((lang, avg, best_count == total));
    }

    let (lang, prob) = &votes[0];
    Some((lang.clone(), *prob, total == 1))
}

pub fn decide_tinyasr_route(
    selected_id: &str,
    requested_lang: &str,
    detected: Option<(&str, f32, bool)>,
    sibling_installed: bool,
) -> TinyAsrRoute {
    let keep = || TinyAsrRoute {
        target_model: selected_id.to_string(),
        switched: false,
        detected_lang: detected.map(|(l, _, _)| l.to_string()),
        confidence: detected.map(|(_, p, _)| p).unwrap_or(0.0),
        auto_download: false,
    };
    let Some(sibling) = sibling_model_id(selected_id) else {
        return keep();
    };

    let req = requested_lang.trim().to_ascii_lowercase().replace('_', "-");
    if !req.is_empty() && req != "auto" {
        if is_zh_lang(&req) && selected_id == MODEL_EN {
            return TinyAsrRoute {
                target_model: sibling.to_string(),
                switched: true,
                detected_lang: Some("zh".to_string()),
                confidence: 1.0,
                auto_download: true,
            };
        }
        if is_en_ru_uk_lang(&req) && selected_id == MODEL_ZH {
            let base = req.split('-').next().unwrap_or("en").to_string();
            return TinyAsrRoute {
                target_model: sibling.to_string(),
                switched: true,
                detected_lang: Some(base),
                confidence: 1.0,
                auto_download: true,
            };
        }
        return keep();
    }

    let Some((lang, prob, all_agree)) = detected else {
        return keep();
    };
    if selected_id == MODEL_EN && is_zh_lang(lang) && prob >= 0.50 {
        return TinyAsrRoute {
            target_model: MODEL_ZH.to_string(),
            switched: true,
            detected_lang: Some(lang.to_string()),
            confidence: prob,
            auto_download: true,
        };
    }
    if selected_id == MODEL_ZH {
        if (lang.eq_ignore_ascii_case("ru") || lang.eq_ignore_ascii_case("uk")) && prob >= 0.55 {
            return TinyAsrRoute {
                target_model: MODEL_EN.to_string(),
                switched: true,
                detected_lang: Some(lang.to_string()),
                confidence: prob,
                auto_download: true,
            };
        }
        if lang.eq_ignore_ascii_case("en") && all_agree && prob >= 0.75 && sibling_installed {
            return TinyAsrRoute {
                target_model: MODEL_EN.to_string(),
                switched: true,
                detected_lang: Some(lang.to_string()),
                confidence: prob,
                auto_download: false,
            };
        }
    }
    keep()
}

// 首端去静音：实测 Transcription 分段模式在开头静音 >= 300ms 时会整句丢掉首句；
// 裁剪并保留最多 120ms 前置缓冲即可完整保留首句并保持自然起音。
const WIN_SAMPLES: usize = SAMPLE_RATE / 100; // 10ms
const LEAD_KEEP_SAMPLES: usize = (SAMPLE_RATE * 12) / 100; // 120ms
const ONSET_RMS_THRESHOLD: f32 = 0.008;
const ONSET_PEAK_THRESHOLD: f32 = 0.02;

fn gunzip(data: &[u8], label: &str) -> Result<Vec<u8>> {
    let mut decoder = GzDecoder::new(data);
    let mut out = Vec::new();
    decoder
        .read_to_end(&mut out)
        .with_context(|| format!("解压内置 {label} 失败"))?;
    Ok(out)
}

pub fn vad_bytes() -> Result<&'static [u8]> {
    static CACHE: OnceLock<Vec<u8>> = OnceLock::new();
    if let Some(bytes) = CACHE.get() {
        return Ok(bytes.as_slice());
    }
    let decoded = gunzip(EMBEDDED_VAD_GZ, "Silero VAD")?;
    Ok(CACHE.get_or_init(|| decoded).as_slice())
}

pub fn ensure_vad_file(data_dir: &Path) -> Result<PathBuf> {
    let bytes = vad_bytes()?;
    let models_dir = crate::asr::models_dir(data_dir);
    let path = models_dir.join("tinyasr-silero-vad.onnx");
    if let Ok(meta) = std::fs::metadata(&path) {
        if meta.len() == bytes.len() as u64 {
            return Ok(path);
        }
    }
    std::fs::create_dir_all(&models_dir)?;
    let tmp = models_dir.join(format!("tinyasr-silero-vad-{}.part", uuid::Uuid::new_v4().simple()));
    std::fs::write(&tmp, bytes)?;
    if let Err(err) = std::fs::rename(&tmp, &path) {
        let _ = std::fs::remove_file(&tmp);
        if path.is_file() {
            return Ok(path);
        }
        return Err(err.into());
    }
    Ok(path)
}

pub fn lid_model() -> Result<&'static tinyasr::lid::Model> {
    static CACHE: OnceLock<tinyasr::lid::Model> = OnceLock::new();
    if let Some(model) = CACHE.get() {
        return Ok(model);
    }
    let lid_bytes = gunzip(EMBEDDED_LID_GZ, "tinylid")?;
    let mut model = tinyasr::lid::Model::from_bytes(&lid_bytes)
        .map_err(|e| anyhow!("加载 tinylid 失败: {e}"))?;
    if let Ok(vad) = vad_bytes() {
        let _ = model.set_vad(vad);
    }
    model.set_threads(2);
    Ok(CACHE.get_or_init(|| model))
}

pub fn looks_like_tzf(path: &Path) -> bool {
    let Ok(meta) = std::fs::metadata(path) else {
        return false;
    };
    if meta.len() < MIN_TZF_BYTES {
        return false;
    }
    let mut magic = [0u8; 4];
    if std::fs::File::open(path)
        .and_then(|mut f| f.read_exact(&mut magic))
        .is_err()
    {
        return false;
    }
    matches!(
        &magic,
        b"TZF1" | b"TZF2" | b"TZF3" | b"TZF4" | b"TZF5" | b"TZF6" | b"TZF7"
    )
}

pub fn detect_language(pcm: &[f32], candidates: &[&str]) -> Option<(String, f32)> {
    if pcm.len() < SAMPLE_RATE / 4 {
        return None;
    }
    let model = lid_model().ok()?;
    if candidates.is_empty() {
        let probs = model.predict_parallel(pcm, tinyasr::lid::Mode::Fast);
        let (lang, prob) = model.top(&probs, 1).into_iter().next()?;
        Some((lang.to_string(), prob))
    } else {
        model.detect(pcm, candidates)
    }
}

fn normalize_lang_code(requested: &str) -> String {
    match requested.trim().to_ascii_lowercase().replace('_', "-").as_str() {
        "zh" | "zh-cn" | "zh-sg" | "zh-hans" => "zh-Hans".to_string(),
        "zh-tw" | "zh-hk" | "zh-mo" | "zh-hant" => "zh-Hant".to_string(),
        "en" | "en-us" | "en-gb" | "en-au" => "en".to_string(),
        other => other.to_string(),
    }
}

pub fn resolve_lang(model_langs: &[&str], requested: &str, pcm: &[f32]) -> String {
    if model_langs.is_empty() {
        return "en".to_string();
    }
    let norm = normalize_lang_code(requested);
    if !norm.is_empty() && norm != "auto" {
        if let Some(&exact) = model_langs
            .iter()
            .find(|c| c.eq_ignore_ascii_case(&norm))
        {
            return exact.to_string();
        }
        let base = norm.split('-').next().unwrap_or(&norm);
        if let Some(&matched) = model_langs
            .iter()
            .find(|c| c.split('-').next().is_some_and(|b| b.eq_ignore_ascii_case(base)))
        {
            return matched.to_string();
        }
    }
    // 中文包实测已兼顾纯中文、中英混读与英文音频，自动模式下优先选 zh-Hans
    if model_langs.iter().all(|c| c.starts_with("zh")) {
        if let Some(&zh) = model_langs.iter().find(|c| **c == "zh-Hans") {
            return zh.to_string();
        }
    }
    if let Some((detected, _)) = detect_language(pcm, model_langs) {
        if let Some(&exact) = model_langs
            .iter()
            .find(|c| c.eq_ignore_ascii_case(&detected))
        {
            return exact.to_string();
        }
        if let Some(&matched) = model_langs
            .iter()
            .find(|c| c.split('-').next().is_some_and(|b| b.eq_ignore_ascii_case(&detected)))
        {
            return matched.to_string();
        }
    }
    model_langs[0].to_string()
}

/// 裁剪开头多余静音，保留最多 120ms 前置缓冲以规避 TinyASR 分段模式 >=300ms 吞首句问题。
pub fn trim_leading_silence(pcm: &[f32]) -> (&[f32], f64) {
    if pcm.len() < WIN_SAMPLES {
        return (pcm, 0.0);
    }
    let mut onset: Option<usize> = None;
    for (idx, win) in pcm.chunks(WIN_SAMPLES).enumerate() {
        let mut sum_sq = 0.0f32;
        let mut peak = 0.0f32;
        for &s in win {
            let a = s.abs();
            if a > peak {
                peak = a;
            }
            sum_sq += s * s;
        }
        let rms = (sum_sq / win.len() as f32).sqrt();
        if rms >= ONSET_RMS_THRESHOLD || peak >= ONSET_PEAK_THRESHOLD {
            onset = Some(idx * WIN_SAMPLES);
            break;
        }
    }
    let Some(first) = onset else {
        return (pcm, 0.0);
    };
    let cut = first.saturating_sub(LEAD_KEEP_SAMPLES);
    (&pcm[cut..], cut as f64 / SAMPLE_RATE as f64)
}

fn piece_to_segment(words: Vec<tinyasr::Word>, lead_offset: f64) -> Option<Segment> {
    if words.is_empty() {
        return None;
    }
    let mut text = String::new();
    let mut timings = Vec::with_capacity(words.len());
    for (i, w) in words.iter().enumerate() {
        if i > 0 && !w.join && !w.text.is_empty() && !text.ends_with('\n') {
            text.push(' ');
        }
        let sb = text.len();
        text.push_str(&w.text);
        let eb = text.len();
        if !w.text.trim().is_empty() {
            timings.push(WordTiming {
                s: w.start as f64 + lead_offset,
                e: w.end as f64 + lead_offset,
                w: w.text.clone(),
                score: None,
                sb: u32::try_from(sb).ok(),
                eb: u32::try_from(eb).ok(),
            });
        }
    }
    let trimmed = text.trim();
    if trimmed.is_empty() {
        return None;
    }
    let lead_ws = text.len() - text.trim_start().len();
    let lead_ws_u32 = lead_ws as u32;
    let max_len = trimmed.len() as u32;
    for wt in &mut timings {
        if let (Some(sb), Some(eb)) = (wt.sb, wt.eb) {
            wt.sb = Some(sb.saturating_sub(lead_ws_u32).min(max_len));
            wt.eb = Some(eb.saturating_sub(lead_ws_u32).min(max_len));
        }
    }
    let start = words.first().map(|w| w.start as f64 + lead_offset).unwrap_or(lead_offset);
    let end = words
        .last()
        .map(|w| w.end as f64 + lead_offset)
        .unwrap_or(start)
        .max(start);
    Some(Segment {
        start,
        end,
        text: trimmed.to_string(),
        words: if timings.is_empty() { None } else { Some(timings) },
        speaker: None,
    })
}

fn default_threads() -> usize {
    std::thread::available_parallelism()
        .map(|n| (n.get() / 2).clamp(1, 4))
        .unwrap_or(4)
}

#[allow(clippy::too_many_arguments)]
pub fn transcribe(
    data_dir: &Path,
    model_path: &Path,
    pcm: &[f32],
    language: &str,
    ctx: &AsrContext,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(f64),
    mut on_segment: impl FnMut(Segment),
) -> Result<WorkerResult> {
    if pcm.is_empty() {
        return Ok(WorkerResult {
            language: normalize_lang_code(language),
            segments: vec![],
        });
    }
    let vad_path = ensure_vad_file(data_dir)?;
    let mut models = tinyasr::Models::load_file(model_path, &vad_path)
        .map_err(|e| anyhow!("加载 TinyASR 模型失败: {e}"))?;
    models.set_threads(default_threads());

    let (trimmed, lead_offset) = trim_leading_silence(pcm);
    let langs = models.langs();
    let chosen_lang = resolve_lang(&langs, language, trimmed);

    let mut tr = tinyasr::Transcription::new(&models, &chosen_lang, tinyasr::DEFAULT_BEAM)
        .map_err(|e| anyhow!("初始化 TinyASR 转写失败: {e}"))?;

    if !ctx.hotwords.is_empty() {
        let refs: Vec<&str> = ctx
            .hotwords
            .iter()
            .map(|s| s.trim())
            .filter(|s| !s.is_empty())
            .collect();
        if !refs.is_empty() {
            tr.set_context_phrases(&refs, 0.0);
        }
    } else if !ctx.background.trim().is_empty() {
        tr.set_context(&[(ctx.background.trim(), 1.0)], 0.0);
    }

    let total = trimmed.len().max(1) as f64;
    let mut done = 0usize;
    let mut segments = Vec::new();

    for chunk in trimmed.chunks(CHUNK_SAMPLES) {
        if cancel.load(Ordering::Relaxed) {
            return Err(anyhow!("已取消"));
        }
        tr.push(chunk);
        done += chunk.len();
        while let Some(piece) = tr.next() {
            if let Some(seg) = piece_to_segment(piece, lead_offset) {
                on_segment(seg.clone());
                segments.push(seg);
            }
        }
        on_progress((done as f64 / total).clamp(0.0, 0.96));
    }

    tr.finish();
    for piece in tr {
        if cancel.load(Ordering::Relaxed) {
            return Err(anyhow!("已取消"));
        }
        if let Some(seg) = piece_to_segment(piece, lead_offset) {
            on_segment(seg.clone());
            segments.push(seg);
        }
    }
    on_progress(0.98);

    let lang_out = if chosen_lang.starts_with("zh") {
        "zh".to_string()
    } else {
        chosen_lang
    };
    Ok(WorkerResult {
        language: lang_out,
        segments,
    })
}

/// Synchronous TinyASR helper for short-audio / offline-only callers (shadowing, dictation,
/// alignment probes). Switches to an already-installed sibling model when language mismatches
/// or retries with the sibling when the primary run fails or returns empty segments.
#[allow(clippy::too_many_arguments)]
pub fn transcribe_with_installed_fallback(
    data_dir: &Path,
    model_id: &str,
    model_path: &Path,
    pcm: &[f32],
    language: &str,
    ctx: &AsrContext,
    cancel: Arc<AtomicBool>,
    mut on_progress: impl FnMut(f64),
    mut on_segment: impl FnMut(Segment),
) -> Result<WorkerResult> {
    let sibling = sibling_model_id(model_id)
        .and_then(|sid| crate::asr::resolve(data_dir, sid))
        .filter(|r| r.path.is_file());

    let (primary_id, primary_path, primary_lang, fallback) = if let Some(ref sib) = sibling {
        let req_auto = language.trim().is_empty() || language.eq_ignore_ascii_case("auto");
        let detected = if req_auto {
            detect_tinyasr_language(pcm)
        } else {
            None
        };
        let route = decide_tinyasr_route(
            model_id,
            language,
            detected.as_ref().map(|(l, p, a)| (l.as_str(), *p, *a)),
            true,
        );
        if route.switched {
            let lang_for_sib = if (route.target_model == MODEL_ZH && is_zh_lang(language))
                || (route.target_model == MODEL_EN && is_en_ru_uk_lang(language))
            {
                language
            } else {
                "auto"
            };
            (
                route.target_model,
                sib.path.clone(),
                lang_for_sib,
                Some((model_id.to_string(), model_path.to_path_buf())),
            )
        } else {
            (
                model_id.to_string(),
                model_path.to_path_buf(),
                language,
                Some((sib.id.to_string(), sib.path.clone())),
            )
        }
    } else {
        (model_id.to_string(), model_path.to_path_buf(), language, None)
    };

    let primary_res = transcribe(
        data_dir,
        &primary_path,
        pcm,
        primary_lang,
        ctx,
        cancel.clone(),
        &mut on_progress,
        &mut on_segment,
    );
    let needs_fallback = match &primary_res {
        Ok(res) => res.segments.is_empty(),
        Err(_) => true,
    };
    if needs_fallback && !cancel.load(Ordering::Relaxed) {
        if let Some((_fb_id, fb_path)) = fallback {
            if fb_id_differs(&primary_id, &_fb_id) && fb_path.is_file() {
                let retry_res = transcribe(
                    data_dir,
                    &fb_path,
                    pcm,
                    "auto",
                    ctx,
                    cancel,
                    &mut on_progress,
                    &mut on_segment,
                );
                match retry_res {
                    Ok(res) if !res.segments.is_empty() => return Ok(res),
                    Ok(_) => return primary_res,
                    Err(e) if primary_res.is_err() => return Err(e),
                    Err(_) => return primary_res,
                }
            }
        }
    }
    primary_res
}

fn fb_id_differs(a: &str, b: &str) -> bool {
    a != b
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trim_leading_silence_caps_lead_pad_at_120ms() {
        // 0ms silence: untouched
        let no_sil = vec![0.1f32; 1600];
        let (sliced, off) = trim_leading_silence(&no_sil);
        assert_eq!(sliced.len(), no_sil.len());
        assert_eq!(off, 0.0);

        // 500ms silence + 200ms speech: trimmed to 120ms lead + 200ms speech
        let mut padded = vec![0.0f32; 8000];
        padded.extend(vec![0.1f32; 3200]);
        let (sliced, off) = trim_leading_silence(&padded);
        assert_eq!(off, 0.38);
        assert_eq!(sliced.len(), LEAD_KEEP_SAMPLES + 3200);

        // All silence: returns input untouched with offset 0
        let all_sil = vec![0.0f32; 16000];
        let (sliced, off) = trim_leading_silence(&all_sil);
        assert_eq!(sliced.len(), all_sil.len());
        assert_eq!(off, 0.0);
    }

    #[test]
    fn resolve_lang_maps_sip_codes_and_defaults_zh() {
        let zh_langs = ["zh-Hans", "zh-Hant"];
        let sil = vec![0.0f32; 4000];
        assert_eq!(resolve_lang(&zh_langs, "zh", &sil), "zh-Hans");
        assert_eq!(resolve_lang(&zh_langs, "zh-TW", &sil), "zh-Hant");
        assert_eq!(resolve_lang(&zh_langs, "auto", &sil), "zh-Hans");
        assert_eq!(resolve_lang(&zh_langs, "en", &sil), "zh-Hans");

        let en_langs = ["en", "ru", "uk"];
        assert_eq!(resolve_lang(&en_langs, "en", &sil), "en");
        assert_eq!(resolve_lang(&en_langs, "en-US", &sil), "en");
        assert_eq!(resolve_lang(&en_langs, "ru", &sil), "ru");
        assert_eq!(resolve_lang(&en_langs, "auto", &sil), "en");
    }

    #[test]
    fn embedded_tinylid_and_vad_load_cleanly() {
        let vad = vad_bytes().expect("vad decompress");
        assert!(vad.len() > 1_000_000);
        let lid = lid_model().expect("tinylid load");
        assert!(lid.has_vad());
        assert!(lid.languages().len() >= 50);
    }

    #[test]
    fn looks_like_tzf_validates_magic_and_size() {
        let dir = tempfile::tempdir().unwrap();
        let bad = dir.path().join("bad.tzf");
        std::fs::write(&bad, b"NOT_TZF").unwrap();
        assert!(!looks_like_tzf(&bad));

        let small = dir.path().join("small.tzf");
        std::fs::write(&small, b"TZF7tiny").unwrap();
        assert!(!looks_like_tzf(&small));
    }

    #[test]
    fn tinyasr_lang_helpers_and_sibling_mapping() {
        assert_eq!(sibling_model_id(MODEL_EN), Some(MODEL_ZH));
        assert_eq!(sibling_model_id(MODEL_ZH), Some(MODEL_EN));
        assert_eq!(sibling_model_id("file:custom.tzf"), None);
        assert_eq!(sibling_model_id("qwen3-asr"), None);

        assert!(is_zh_lang("zh"));
        assert!(is_zh_lang("zh-CN"));
        assert!(is_zh_lang("zh_TW"));
        assert!(is_zh_lang("yue"));
        assert!(!is_zh_lang("en"));

        assert!(is_en_ru_uk_lang("en"));
        assert!(is_en_ru_uk_lang("en-US"));
        assert!(is_en_ru_uk_lang("ru"));
        assert!(is_en_ru_uk_lang("uk-UA"));
        assert!(!is_en_ru_uk_lang("zh"));
    }

    #[test]
    fn decide_tinyasr_route_handles_all_cases() {
        // tinyasr-en + auto + zh detected -> switch to tinyasr-zh with auto_download regardless of install
        let r = decide_tinyasr_route(MODEL_EN, "auto", Some(("zh", 0.85, true)), false);
        assert!(r.switched && r.auto_download && r.target_model == MODEL_ZH);
        let r = decide_tinyasr_route(MODEL_EN, "auto", Some(("zh", 0.85, true)), true);
        assert!(r.switched && r.auto_download && r.target_model == MODEL_ZH);

        // tinyasr-en + explicit zh / zh-CN -> switch to tinyasr-zh
        let r = decide_tinyasr_route(MODEL_EN, "zh", None, false);
        assert!(r.switched && r.auto_download && r.target_model == MODEL_ZH);
        let r = decide_tinyasr_route(MODEL_EN, "zh-CN", None, false);
        assert!(r.switched && r.auto_download && r.target_model == MODEL_ZH);

        // tinyasr-en + auto + en detected -> stay on tinyasr-en
        let r = decide_tinyasr_route(MODEL_EN, "auto", Some(("en", 0.90, true)), true);
        assert!(!r.switched && r.target_model == MODEL_EN);

        // tinyasr-zh + auto + pure en (all_agree, sibling installed) -> switch to tinyasr-en (no download)
        let r = decide_tinyasr_route(MODEL_ZH, "auto", Some(("en", 0.90, true)), true);
        assert!(r.switched && !r.auto_download && r.target_model == MODEL_EN);

        // tinyasr-zh + auto + en intro mixed audio (all_agree = false) -> stay on tinyasr-zh
        let r = decide_tinyasr_route(MODEL_ZH, "auto", Some(("en", 0.90, false)), true);
        assert!(!r.switched && r.target_model == MODEL_ZH);

        // tinyasr-zh + auto + en (sibling not installed) -> stay on tinyasr-zh
        let r = decide_tinyasr_route(MODEL_ZH, "auto", Some(("en", 0.90, true)), false);
        assert!(!r.switched && r.target_model == MODEL_ZH);

        // tinyasr-zh + auto + ru (even without sibling installed) -> switch to tinyasr-en (auto_download)
        let r = decide_tinyasr_route(MODEL_ZH, "auto", Some(("ru", 0.80, true)), false);
        assert!(r.switched && r.auto_download && r.target_model == MODEL_EN);

        // tinyasr-zh + explicit en -> switch to tinyasr-en
        let r = decide_tinyasr_route(MODEL_ZH, "en", None, false);
        assert!(r.switched && r.auto_download && r.target_model == MODEL_EN);

        // Custom file model -> never switches
        let r = decide_tinyasr_route("file:custom.tzf", "zh", Some(("zh", 0.99, true)), true);
        assert!(!r.switched && r.target_model == "file:custom.tzf");
    }
}
