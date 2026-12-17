use anyhow::{anyhow, ensure, Context, Result};
use loqpal_core::{Registry, Selection, Settings};
use serde::{de::DeserializeOwned, Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::{
    env,
    fs::{self, File, OpenOptions},
    io::Write,
    os::unix::fs::{DirBuilderExt, MetadataExt, OpenOptionsExt},
    path::{Path, PathBuf},
};

#[derive(Clone)]
pub struct Paths {
    pub home: String,
    pub cfg: PathBuf,
    pub state: PathBuf,
    pub data: PathBuf,
    runtime: Option<PathBuf>,
}

pub fn uid() -> u32 {
    unsafe { libc::geteuid() }
}

pub fn private_dir(dir: &Path) -> Result<()> {
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(dir)?;
    let m = fs::symlink_metadata(dir)?;
    ensure!(
        m.is_dir() && m.uid() == uid() && m.mode() & 0o077 == 0,
        "NOT_PRIVATE {}",
        dir.display()
    );
    Ok(())
}

pub fn lock(path: &Path) -> Result<File> {
    let file = OpenOptions::new()
        .write(true)
        .create(true)
        .mode(0o600)
        .custom_flags(libc::O_NOFOLLOW)
        .open(path)?;
    file.try_lock().map_err(|_| anyhow!("LOCK_BUSY"))?;
    Ok(file)
}

pub fn id() -> String {
    fs::read_to_string("/proc/sys/kernel/random/uuid")
        .expect("Linux random UUID")
        .trim()
        .to_owned()
}

pub fn digest(data: &[u8]) -> String {
    format!("{:x}", Sha256::digest(data))
}

pub fn read<T: DeserializeOwned>(path: &Path) -> Result<T> {
    let bytes = fs::read(path).with_context(|| format!("READ {}", path.display()))?;
    serde_json::from_slice(&bytes).map_err(|e| {
        anyhow!(
            "INVALID_JSON {}:{}:{}",
            path.display(),
            e.line(),
            e.column()
        )
    })
}

pub fn atomic(path: &Path, bytes: &[u8]) -> Result<()> {
    let dir = path.parent().context("INVALID_PARENT")?;
    private_dir(dir)?;
    let mut file = tempfile::NamedTempFile::new_in(dir)?;
    file.write_all(bytes)?;
    file.as_file().sync_all()?;
    file.persist(path)?;
    File::open(dir)?.sync_all()?;
    Ok(())
}

pub fn save<T: Serialize>(path: &Path, value: &T) -> Result<()> {
    atomic(path, &serde_json::to_vec_pretty(value)?)
}

impl Paths {
    pub fn new() -> Result<Self> {
        let home = env::var("HOME")?;
        ensure!(Path::new(&home).is_absolute(), "INVALID_HOME");
        let base = |key: &str, default: &str| {
            env::var_os(key)
                .map(PathBuf::from)
                .filter(|p| p.is_absolute())
                .unwrap_or_else(|| Path::new(&home).join(default))
                .join("loqpal")
        };
        Ok(Self {
            cfg: base("XDG_CONFIG_HOME", ".config"),
            state: base("XDG_STATE_HOME", ".local/state"),
            data: base("XDG_DATA_HOME", ".local/share"),
            runtime: env::var_os("XDG_RUNTIME_DIR")
                .map(PathBuf::from)
                .filter(|p| p.is_absolute()),
            home,
        })
    }

    pub fn runtime(&self) -> Result<PathBuf> {
        let root = self.runtime.as_ref().context("MISSING_XDG_RUNTIME_DIR")?;
        let meta = fs::symlink_metadata(root)?;
        ensure!(
            meta.is_dir() && meta.uid() == uid() && meta.mode() & 0o077 == 0,
            "INVALID_RUNTIME_DIR"
        );
        let dir = root.join("loqpal");
        private_dir(&dir)?;
        Ok(dir)
    }

    pub fn control(&self) -> PathBuf {
        self.state.join("control.json")
    }

    pub fn settings(&self) -> Result<Settings> {
        let text =
            fs::read_to_string(self.cfg.join("settings.toml")).context("MISSING_SETTINGS")?;
        let s: Settings = toml::from_str(&text).map_err(|_| anyhow!("INVALID_SETTINGS"))?;
        s.validate()?;
        Ok(s)
    }

    pub fn load(&self) -> Result<Config> {
        let c = Config {
            reg: read(&self.cfg.join("registry.json"))?,
            settings: self.settings()?,
        };
        c.validate(self)?;
        Ok(c)
    }

    pub fn initial(&self) -> Result<Selection> {
        read(&self.cfg.join("initial.json"))
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Config {
    pub reg: Registry,
    pub settings: Settings,
}

impl Config {
    pub fn version(&self) -> String {
        digest(&serde_json::to_vec(self).expect("catalog"))
    }

    pub fn validate(&self, p: &Paths) -> Result<()> {
        self.reg.validate()?;
        self.settings.validate()?;
        for f in &self.reg.frameworks {
            self.settings.expand(&f.executable, &p.home)?;
            self.settings.expand(&f.cwd, &p.home)?;
        }
        for m in &self.reg.models {
            self.settings.expand(
                m.config
                    .as_ref()
                    .or(m.pack.as_ref())
                    .context("MISSING_PATH")?,
                &p.home,
            )?;
        }
        Ok(())
    }
}

#[derive(clap::Args, Default)]
pub struct Init {
    /// 增加 Strata 和另一款 Basalt 模型示例
    #[arg(long)]
    pub with_strata: bool,
    /// 启用翻译代理，安装时也需选用 --with-translation
    #[arg(long)]
    pub with_translation: bool,
    /// 仅允许本机访问推理和翻译端口
    #[arg(long)]
    pub local_only: bool,
    /// 仅查看初始化方案，不写文件或生成密钥
    #[arg(long)]
    pub dry_run: bool,
}

pub fn initialize(p: &Paths, options: &Init) -> Result<Value> {
    let mut settings: Settings = toml::from_str(include_str!("../../../defaults/settings.toml"))?;
    if options.local_only {
        settings.server.host = "127.0.0.1".into();
        settings.translation.host = "127.0.0.1".into();
        settings.server.allow_lan = false;
    }
    settings.translation.enabled = options.with_translation;
    let reg: Registry = serde_json::from_str(if options.with_strata {
        include_str!("../../../defaults/registry.dual.json")
    } else {
        include_str!("../../../defaults/registry.example.json")
    })?;
    let sel = Selection {
        model: "qwen4-35b-basalt".into(),
        context: "1M".into(),
    };
    let config = Config { reg, settings };
    config.validate(p)?;
    config.reg.check(&sel)?;
    let mut result = json!({
        "ok":true, "changed":false, "destination":p.cfg,
        "models":config.reg.models.len(), "selected":config.reg.display(&sel),
        "server":config.settings.server, "translation":config.settings.translation
    });
    if options.with_translation && !options.local_only {
        result["notice"] =
            json!("Translation clients can use the upstream model without providing a key.");
    }
    if options.dry_run {
        return Ok(result);
    }
    if p.cfg.exists() && fs::read_dir(&p.cfg)?.next().is_some() {
        ensure!(
            p.load()?.version() == config.version() && p.initial()? == sel,
            "TARGET_NOT_EMPTY"
        );
        return Ok(result);
    }
    let parent = p.cfg.parent().context("CONFIG_ROOT")?;
    fs::DirBuilder::new()
        .recursive(true)
        .mode(0o700)
        .create(parent)?;
    let staging = tempfile::Builder::new()
        .prefix(".loqpal-")
        .tempdir_in(parent)?;
    fs::set_permissions(
        staging.path(),
        std::os::unix::fs::PermissionsExt::from_mode(0o700),
    )?;
    save(&staging.path().join("registry.json"), &config.reg)?;
    save(&staging.path().join("initial.json"), &sel)?;
    atomic(
        &staging.path().join("settings.toml"),
        toml::to_string_pretty(&config.settings)?.as_bytes(),
    )?;
    let mut entropy = [0u8; 32];
    getrandom::fill(&mut entropy).map_err(|_| anyhow!("KEY_GENERATION_FAILED"))?;
    atomic(
        &staging.path().join(&config.settings.server.credential_file),
        digest(&entropy).as_bytes(),
    )?;
    fs::rename(staging.path(), &p.cfg)?;
    File::open(parent)?.sync_all()?;
    result["changed"] = json!(true);
    Ok(result)
}

#[cfg(test)]
impl Paths {
    pub fn fixture(dir: &Path) -> Self {
        Self {
            home: dir.to_string_lossy().to_string(),
            cfg: dir.join("cfg"),
            state: dir.join("state"),
            data: dir.join("data"),
            runtime: Some(dir.to_owned()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn init_is_non_destructive() -> Result<()> {
        let root = tempfile::tempdir()?;
        let p = Paths::fixture(root.path());
        assert_eq!(
            initialize(
                &p,
                &Init {
                    dry_run: true,
                    ..Default::default()
                }
            )?["changed"],
            false
        );
        assert!(!p.cfg.exists());
        assert_eq!(initialize(&p, &Init::default())?["changed"], true);
        assert_eq!(initialize(&p, &Init::default())?["changed"], false);
        atomic(&p.cfg.join("registry.json"), b"bad")?;
        assert!(initialize(&p, &Init::default()).is_err());
        assert_eq!(fs::read(p.cfg.join("registry.json"))?, b"bad");
        Ok(())
    }
}
