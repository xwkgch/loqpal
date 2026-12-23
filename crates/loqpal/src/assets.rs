use crate::storage::*;
use anyhow::{ensure, Context, Result};
use clap::Subcommand;
use serde::Deserialize;
use serde_json::{json, Value};
use std::{collections::BTreeMap, fs, path::Path, process::Command, time::Instant};
use url::Url;

#[derive(Subcommand)]
pub enum Action {
    /// 将 WebM 转为本地透明帧包
    Build {
        #[arg(long,default_value="p1",value_parser=["base","p1","p2","p3","all"])]
        phase: String,
        /// 额外构建备选动作
        #[arg(long)]
        include_optional: bool,
    },
    /// 检查当前帧包的完整性
    Check,
    /// 恢复上一个可用帧包
    Rollback,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Spec {
    source: String,
    bounds: [u32; 2],
    phase: u8,
    tier: String,
}

fn config(p: &Paths, name: &str, default: &str) -> Result<Value> {
    let path = p.cfg.join(name);
    if path.try_exists()? {
        read(&path)
    } else {
        Ok(serde_json::from_str(default)?)
    }
}
fn safe(id: &str) -> bool {
    !id.is_empty()
        && id.len() <= 160
        && id
            .chars()
            .all(|c| c.is_alphanumeric() || "-_·，".contains(c))
}

fn spec(p: &Paths) -> Result<(Value, BTreeMap<String, Spec>)> {
    let mut v = config(p, "acts.json", include_str!("../../../defaults/acts.json"))?;
    v["seasons"] = config(
        p,
        "seasons.json",
        include_str!("../../../defaults/seasons.json"),
    )?;
    let actions: BTreeMap<String, Spec> = serde_json::from_value(v["actions"].clone())?;
    ensure!(v["schema"] == 1 && !actions.is_empty(), "INVALID_SCENE");
    for (id, a) in &actions {
        ensure!(
            safe(id)
                && a.source.strip_suffix(".webm").is_some_and(safe)
                && matches!(a.tier.as_str(), "core" | "pool")
                && a.phase <= 4
                && a.bounds[0] <= a.bounds[1]
                && a.bounds[1] < 640,
            "INVALID_ACTION {id}"
        );
    }
    let check = |ids: &Value| -> Result<()> {
        let ids = ids.as_array().context("INVALID_POOL")?;
        ensure!(
            !ids.is_empty()
                && ids
                    .iter()
                    .all(|x| x.as_str().is_some_and(|id| actions.contains_key(id))),
            "INVALID_ACTION_REF"
        );
        Ok(())
    };
    for ids in v["roles"].as_object().context("ROLES")?.values() {
        check(ids)?;
    }
    let idle = v["roles"]["idle"][0].as_str().context("MISSING_IDLE")?;
    ensure!(actions[idle].phase == 0, "MISSING_BASE_IDLE");
    for group in ["pools", "seasons", "slots"] {
        for item in v[group].as_array().context("INVALID_RULE")? {
            check(&item["ids"])?;
            match group {
                "slots" => {
                    let start = item["start"].as_u64().context("INVALID_SLOT")?;
                    let end = item["end"].as_u64().context("INVALID_SLOT")?;
                    ensure!(start < end && end <= 1440, "INVALID_SLOT");
                }
                "seasons" => {
                    let start = item["start"]
                        .as_str()
                        .context("INVALID_DATE")?
                        .parse::<toml::value::Datetime>()?;
                    let end = item["end"]
                        .as_str()
                        .context("INVALID_DATE")?
                        .parse::<toml::value::Datetime>()?;
                    ensure!(
                        start.date.is_some()
                            && end.date.is_some()
                            && start.time.is_none()
                            && end.time.is_none()
                            && start.to_string() <= end.to_string(),
                        "INVALID_DATE"
                    );
                }
                _ => ensure!(
                    item["weight"].as_u64().is_some_and(|x| x > 0 && x <= 1000),
                    "INVALID_WEIGHT"
                ),
            }
        }
    }
    Ok((v, actions))
}

pub fn validate(p: &Paths) -> Result<()> {
    spec(p).map(|_| ())
}

/// Key the green matte and read the character's alpha bbox via cropdetect so every
/// action can be framed at a consistent character scale. None if undetectable.
fn measure_bbox(source: &Path) -> Option<(u32, u32, u32, u32)> {
    let out = Command::new("ffmpeg")
        .args([
            "-v",
            "info",
            "-i",
            source.to_str()?,
            "-vf",
            "chromakey=0x44ad51:0.30:0.20,alphaextract,cropdetect=24:2:0",
            "-f",
            "null",
            "-",
        ])
        .output()
        .ok()?;
    let err = String::from_utf8_lossy(&out.stderr);
    let (mut minx, mut miny, mut maxx, mut maxy) = (u32::MAX, u32::MAX, 0, 0);
    for line in err.lines() {
        let Some(i) = line.find("crop=") else {
            continue;
        };
        let mut it = line[i + 5..]
            .split(|c: char| !c.is_ascii_digit() && c != ':')
            .filter(|s| !s.is_empty());
        let (Some(w), Some(h), Some(x), Some(y)) = (
            it.next().and_then(|s| s.parse::<u32>().ok()),
            it.next().and_then(|s| s.parse::<u32>().ok()),
            it.next().and_then(|s| s.parse::<u32>().ok()),
            it.next().and_then(|s| s.parse::<u32>().ok()),
        ) else {
            continue;
        };
        minx = minx.min(x);
        miny = miny.min(y);
        maxx = maxx.max(x + w);
        maxy = maxy.max(y + h);
    }
    if maxx > minx && maxy > miny {
        Some((minx, miny, maxx - minx, maxy - miny))
    } else {
        None
    }
}

/// Pad the bbox then expand the smaller side to a 2:3 frame, so the character is
/// fully contained (never cut horizontally, which read as squashed proportions).
fn crop_box((bx, by, bw, bh): (u32, u32, u32, u32)) -> (u32, u32, u32, u32) {
    // Keep the padded bbox's natural aspect; the tier box letterboxes it, so wide
    // scenes are never cut and nothing is stretched.
    let w = ((bw as f32) * 1.12).ceil() as u32;
    let h = ((bh as f32) * 1.12).ceil() as u32;
    let w = w.min(640);
    let h = h.min(360);
    let cx = bx + bw / 2;
    let cy = by + bh / 2;
    let x = cx.saturating_sub(w / 2).min(640u32.saturating_sub(w));
    let y = cy.saturating_sub(h / 2).min(360u32.saturating_sub(h));
    (x, y, w, h)
}

/// Fallback for undetectable sources: the legacy horizontal-bounds crop.
fn bounds_crop([lo, hi]: [u32; 2]) -> (u32, u32, u32, u32) {
    let left = lo.saturating_sub(3);
    let right = (hi + 4).min(640);
    let w = (right - left).max(240);
    let x = 200u32
        .min(640 - w)
        .clamp(right.saturating_sub(w), left.min(640 - w));
    let h = ((w * 3).div_ceil(2)).min(360);
    let y = 360u32.saturating_sub(h);
    (x, y, w, h)
}

fn filter(crop: (u32, u32, u32, u32), tier: &str) -> (String, u32, u32, u32) {
    let (tw, th, fps) = if tier == "core" {
        (200, 300, 10)
    } else {
        (150, 225, 5)
    };
    let (x, y, w, h) = crop;
    // Fit the crop inside the tier box preserving aspect (letterbox), never stretch.
    let scale = ((tw as f32) / (w as f32)).min((th as f32) / (h as f32));
    let ow = ((w as f32) * scale).round().max(1.0) as u32;
    let oh = ((h as f32) * scale).round().max(1.0) as u32;
    let vf = format!(
        "fps={fps},format=rgba,crop={w}:{h}:{x}:{y},scale={ow}:{oh}:flags=lanczos,format=rgba"
    );
    (vf, ow, oh, fps * 10)
}

fn verify_action(dir: &Path, w: u32, h: u32, count: u32) -> Result<(String, u64)> {
    ensure!(
        (count == 100 && w <= 200 && h <= 300) || (count == 50 && w <= 150 && h <= 225),
        "INVALID_TIER"
    );
    ensure!(
        fs::read_dir(dir)?.count() == count as usize,
        "WRONG_FRAME_COUNT"
    );
    let mut hashes = String::new();
    let mut size = 0;
    for n in 1..=count {
        let file = dir.join(format!("{n:03}.png"));
        let meta = fs::symlink_metadata(&file)?;
        ensure!(meta.is_file() && meta.len() < 1024 * 1024, "BAD_FRAME");
        let bytes = fs::read(&file)?;
        size += bytes.len() as u64;
        let mut decoder = png::Decoder::new(&bytes[..]).read_info()?;
        ensure!(
            decoder.info().width == w
                && decoder.info().height == h
                && decoder.info().color_type == png::ColorType::Rgba
                && decoder.info().bit_depth == png::BitDepth::Eight,
            "INVALID_RGBA"
        );
        let mut rgba = vec![0; decoder.output_buffer_size()];
        decoder.next_frame(&mut rgba)?;
        let (pixels, remainder) = rgba.as_chunks::<4>();
        ensure!(
            remainder.is_empty()
                && pixels.iter().any(|px| px[3] < 16)
                && pixels.iter().any(|px| px[3] > 32),
            "INVALID_ALPHA"
        );
        hashes.push_str(&digest(&bytes));
    }
    Ok((digest(hashes.as_bytes()), size))
}

fn valid_version(version: &str) -> bool {
    version.len() == 64 && version.bytes().all(|b| b.is_ascii_hexdigit())
}

fn manifest(p: &Paths, version: &str, deep: bool) -> Result<Value> {
    ensure!(valid_version(version), "INVALID_VERSION");
    let dir = p.data.join("releases").join(version);
    let mut v: Value = read(&dir.join("manifest.json"))?;
    ensure!(
        v["version"] == version && v["schema"] == 1,
        "MANIFEST_MISMATCH"
    );
    let actions = v["actions"].as_object().context("MISSING_ACTIONS")?;
    ensure!(!actions.is_empty(), "EMPTY_MANIFEST");
    for (id, a) in actions {
        ensure!(safe(id), "INVALID_ID");
        if deep {
            let (hash, _) = verify_action(
                &dir.join(id),
                a["width"].as_u64().unwrap_or(0) as u32,
                a["height"].as_u64().unwrap_or(0) as u32,
                a["count"].as_u64().unwrap_or(0) as u32,
            )?;
            ensure!(a["digest"] == hash, "CORRUPT_ACTION {id}");
        }
    }
    v["root"] = json!(Url::from_directory_path(dir)
        .map_err(|_| anyhow::anyhow!("INVALID_ROOT"))?
        .as_str());
    Ok(v)
}

pub fn scene(p: &Paths) -> Result<Value> {
    let current: Value = read(&p.data.join("current"))?;
    manifest(p, current["version"].as_str().context("NO_RELEASE")?, false)
}

fn publish(p: &Paths, version: &str) -> Result<Value> {
    let current = p.data.join("current");
    let prev = read::<Value>(&current).unwrap_or(Value::Null);
    if prev["version"] != version {
        save(
            &current,
            &json!({"version":version,"previous":prev["version"]}),
        )?;
    }
    Ok(json!({"ok":true,"version":version}))
}

pub fn execute(p: &Paths, action: &Action) -> Result<Value> {
    private_dir(&p.data)?;
    let _guard = lock(&p.data.join("assets.lock"))?;
    let (phase, optional) = match action {
        Action::Check | Action::Rollback => {
            let pointer: Value = read(&p.data.join("current"))?;
            let rollback = matches!(action, Action::Rollback);
            let version = pointer[if rollback { "previous" } else { "version" }]
                .as_str()
                .context("NO_RELEASE")?;
            let v = manifest(p, version, true)?;
            if rollback {
                return publish(p, version);
            }
            return Ok(json!({"ok":true,"version":version,"bytes":v["bytes"]}));
        }
        Action::Build {
            phase,
            include_optional,
        } => (phase, *include_optional),
    };
    let start = Instant::now();
    let (mut v, mut actions) = spec(p)?;
    let settings = p.settings()?;
    let source = settings.expand(&settings.assets.source, &p.home)?;
    let dir = Path::new(&source);
    let limit = match phase.as_str() {
        "base" => 0,
        "p1" => 1,
        "p2" => 2,
        _ => 3,
    };
    actions.retain(|_, a| a.phase <= limit || (optional && a.phase == 4));
    let tools = Command::new("ffmpeg").arg("-version").output()?;
    ensure!(tools.status.success(), "FFMPEG_MISSING");
    let mut version = format!("loqpal-frames-v4-letterbox:{v}:{}", digest(&tools.stdout));
    for (id, a) in &actions {
        let bytes =
            fs::read(dir.join(&a.source)).with_context(|| format!("MISSING_SOURCE {id}"))?;
        version.push_str(&digest(&bytes));
    }
    let version = digest(version.as_bytes());
    let releases = p.data.join("releases");
    private_dir(&releases)?;
    let target = releases.join(&version);
    if target.exists() {
        manifest(p, &version, true)?;
        return publish(p, &version);
    }
    let tmp = tempfile::Builder::new()
        .prefix(".build-")
        .tempdir_in(&releases)?;
    fs::set_permissions(
        tmp.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    v["actions"] = json!({});
    let mut bytes = 0;
    for (id, a) in &actions {
        let frames = tmp.path().join(id);
        private_dir(&frames)?;
        let crop = measure_bbox(&dir.join(&a.source))
            .map(crop_box)
            .unwrap_or_else(|| bounds_crop(a.bounds));
        let (vf, width, height, count) = filter(crop, &a.tier);
        let status = Command::new("ffmpeg")
            .args(["-nostdin", "-v", "error", "-c:v", "libvpx-vp9", "-i"])
            .arg(dir.join(&a.source))
            .args(["-an", "-vf", &vf, "-threads", "2", "-start_number", "1"])
            .arg(frames.join("%03d.png"))
            .status()?;
        ensure!(status.success(), "DECODE_FAILED {id}");
        let (hash, size) = verify_action(&frames, width, height, count)?;
        bytes += size;
        v["actions"][id] = json!({"width":width,"height":height,"count":count,"frameMs":10000/count,"digest":hash});
    }
    v["bytes"] = json!(bytes);
    v["version"] = json!(version);
    save(&tmp.path().join("manifest.json"), &v)?;
    fs::rename(tmp.path(), target)?;
    fs::File::open(&releases)?.sync_all()?;
    publish(p, &version)?;
    Ok(
        json!({"ok":true,"version":version,"actions":actions.len(),"bytes":bytes,"elapsedMs":start.elapsed().as_millis()}),
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stock_manifest_and_budgets() -> Result<()> {
        let root = tempfile::tempdir()?;
        let (_, all) = spec(&Paths::fixture(root.path()))?;
        for (limit, expected, count) in [
            (0, 13, 1300),
            (1, 31, 2500),
            (2, 54, 3650),
            (3, 81, 5000),
            (4, 89, 5400),
        ] {
            let selected = all.values().filter(|a| a.phase <= limit);
            assert_eq!(selected.clone().count(), expected);
            assert_eq!(
                selected
                    .map(|a| filter(bounds_crop(a.bounds), &a.tier).3)
                    .sum::<u32>(),
                count
            );
        }
        Ok(())
    }
}
