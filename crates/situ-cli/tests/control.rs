//! Migration, ownership and backup behavior.
#![forbid(unsafe_code)]
#![cfg(unix)]
use anyhow::Context as _;
use serde_json::{Value, json};
use std::{fs, os::unix::fs::PermissionsExt, path::PathBuf, process::Command};
struct Demo {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    home: PathBuf,
    state: PathBuf,
}
impl Demo {
    fn new(resource: &str) -> anyhow::Result<Self> {
        let t = tempfile::tempdir()?;
        let p = t.path().canonicalize()?;
        let repo = p.join("repo");
        let home = p.join("home");
        fs::create_dir_all(repo.join("demo"))?;
        fs::create_dir(&home)?;
        fs::write(
            repo.join("situ.toml"),
            "repo_id='test'\n[units]\ndemo='demo'\n",
        )?;
        fs::write(
            repo.join("demo/unit.toml"),
            format!(
                "[unit]\nname='demo'\n[[resources]]\ntype='file'\nsource='desired'\ntarget='${{home}}/prefs'\n{resource}\n"
            ),
        )?;
        fs::write(repo.join("demo/desired"), "repo\n")?;
        Ok(Self {
            _dir: t,
            repo,
            home,
            state: p.join("state"),
        })
    }
    fn run(&self, cmd: &[&str], status: i32) -> anyhow::Result<Value> {
        let o = Command::new(env!("CARGO_BIN_EXE_situ"))
            .arg("--repo")
            .arg(&self.repo)
            .arg("--home")
            .arg(&self.home)
            .arg("--state-dir")
            .arg(&self.state)
            .arg("--json")
            .args(cmd)
            .output()?;
        assert_eq!(
            o.status.code(),
            Some(status),
            "{} {}",
            String::from_utf8_lossy(&o.stdout),
            String::from_utf8_lossy(&o.stderr)
        );
        Ok(serde_json::from_slice(&o.stdout)?)
    }
}
#[test]
fn migration_cannot_clobber_a_different_base() -> anyhow::Result<()> {
    let d = Demo::new("")?;
    let target = d.home.join("prefs");
    fs::write(&target, "old\n")?;
    let src = d.state.with_file_name("legacy.json");
    let hash = blake3::hash(b"old\n").to_hex().to_string();
    let legacy = json!({target.display().to_string():{"file":{"unit":"demo","repo":"test","hash":format!("{hash}:None")}}});
    fs::write(&src, legacy.to_string())?;
    let file = src.to_str().context("expected a UTF-8 fixture path")?;
    d.run(&["migrate-doter", "demo", "--from", file, "--preview"], 0)?;
    assert!(!d.state.exists());
    d.run(&["migrate-doter", "demo", "--from", file], 0)?;
    assert_eq!(fs::read_to_string(&target)?, "old\n");
    d.run(&["apply"], 0)?;
    assert_eq!(fs::read_to_string(&target)?, "repo\n");
    let ledger = d.state.join("situ/repos/test.json");
    let before = fs::read(&ledger)?;
    d.run(&["migrate-doter", "demo", "--from", file], 3)?;
    assert_eq!(before, fs::read(&ledger)?);
    assert_eq!(fs::read_to_string(src)?, legacy.to_string());
    Ok(())
}
#[test]
fn backups_from_one_apply_share_a_run_and_keep_only_the_old_bytes() -> anyhow::Result<()> {
    let d = Demo::new("backup=true")?;
    let manifest = d.repo.join("demo/unit.toml");
    let mut unit = fs::read_to_string(&manifest)?;
    unit.push_str(
        "\n[[resources]]\ntype='file'\nsource='desired'\ntarget='${home}/other'\nbackup=true\n",
    );
    fs::write(manifest, unit)?;
    d.run(&["apply"], 0)?;
    fs::write(d.repo.join("demo/desired"), "changed")?;
    let out = d.run(&["apply"], 0)?;
    let backups: Vec<PathBuf> = serde_json::from_value(out["backups"].clone())?;
    assert_eq!(backups.len(), 2);
    assert_ne!(backups[0], backups[1]);
    assert_eq!(backups[0].parent(), backups[1].parent());
    for p in backups {
        assert_eq!(fs::read(&p)?, b"repo\n");
        assert_eq!(fs::metadata(p)?.permissions().mode() & 0o7777, 0o600);
    }
    Ok(())
}
#[test]
fn explicit_adoption_and_private_mode_do_not_backup_contents() -> anyhow::Result<()> {
    let d = Demo::new("private=true\nbackup=true")?;
    let p = d.home.join("prefs");
    fs::write(&p, "local")?;
    fs::set_permissions(&p, fs::Permissions::from_mode(0o644))?;
    d.run(&["adopt", "demo", "--from-local"], 0)?;
    assert_eq!(fs::read_to_string(&p)?, "local");
    d.run(&["apply"], 0)?;
    assert_eq!(fs::metadata(&p)?.permissions().mode() & 0o777, 0o600);
    assert!(!d.state.join("situ/backups").exists());
    assert_eq!(fs::read_to_string(p)?, "repo\n");
    Ok(())
}
#[test]
fn private_reconciliation_checks_special_bits_and_rejects_public_ledger() -> anyhow::Result<()> {
    let d = Demo::new("private=true")?;
    d.run(&["apply"], 0)?;
    let p = d.home.join("prefs");
    fs::set_permissions(&p, fs::Permissions::from_mode(0o4600))?;
    d.run(&["apply"], 0)?;
    assert_eq!(fs::metadata(&p)?.permissions().mode() & 0o7777, 0o600);
    let ledger = d.state.join("situ/repos/test.json");
    let before = fs::read(&ledger)?;
    fs::set_permissions(&ledger, fs::Permissions::from_mode(0o644))?;
    assert_eq!(d.run(&["plan"], 3)?["code"], "E_LEDGER_PERMISSIONS");
    assert_eq!(before, fs::read(&ledger)?);
    assert_eq!(fs::metadata(&ledger)?.permissions().mode() & 0o7777, 0o644);
    Ok(())
}
#[test]
fn static_validation_rejects_literal_link_before_source_lookup() -> anyhow::Result<()> {
    let d = Demo::new("")?;
    fs::write(
        d.repo.join("demo/unit.toml"),
        "[unit]\nname='demo'\n[[resources]]\ntype='link'\ncontent='not a path'\ntarget='${home}/prefs'",
    )?;
    d.run(&["validate"], 3)?;
    assert!(!d.state.exists());
    Ok(())
}
#[test]
fn only_persistent_disable_prunes_a_default_feature_resource() -> anyhow::Result<()> {
    let d = Demo::new("when={features=['base','desktop']}\non_remove='prune'")?;
    fs::write(
        d.repo.join("situ.toml"),
        "repo_id='test'\n[features]\nrequired=['base']\ndefault=['desktop']\noptional=['extra']\n[units]\ndemo='demo'\n",
    )?;
    d.run(&["validate"], 0)?;
    let initial = d.run(&["describe", "--features"], 0)?;
    assert_eq!(initial["default"], json!(["desktop"]));
    assert_eq!(initial["enabled"], json!(["base", "desktop"]));
    assert!(!d.state.exists());

    let target = d.home.join("prefs");
    d.run(&["apply"], 0)?;
    assert_eq!(fs::read(&target)?, b"repo\n");
    let skipped = d.run(&["--disable", "desktop", "plan"], 0)?;
    assert_eq!(skipped["files"], json!([]));
    d.run(&["--disable", "desktop", "apply"], 0)?;
    assert_eq!(fs::read(&target)?, b"repo\n");
    assert_eq!(d.run(&["plan"], 0)?["files"][0]["action"], "ok");

    let off = d.run(&["feature", "disable", "desktop"], 0)?;
    assert_eq!(off["disabled"], json!(["desktop"]));
    assert_eq!(off["enabled"], json!(["base"]));
    let preview = d.run(&["plan", "--enable", "desktop"], 0)?;
    assert_eq!(preview["files"][0]["action"], "ok");
    d.run(&["apply"], 0)?;
    assert!(!target.exists());

    d.run(&["feature", "enable", "desktop", "extra"], 0)?;
    d.run(&["apply"], 0)?;
    assert_eq!(fs::read(target)?, b"repo\n");
    let restored = d.run(&["describe", "--features"], 0)?;
    assert_eq!(restored["disabled"], json!([]));
    assert_eq!(restored["enabled"], json!(["base", "desktop", "extra"]));
    Ok(())
}

#[test]
fn temporary_flags_override_profiles_without_changing_saved_choices() -> anyhow::Result<()> {
    let d = Demo::new("when={feature='extra',not_feature='desktop'}")?;
    fs::write(
        d.repo.join("situ.toml"),
        "repo_id='test'\n[features]\ndefault=['desktop']\noptional=['extra']\n[profiles.work]\nfeatures=['desktop']\n[units]\ndemo='demo'\n",
    )?;
    d.run(&["feature", "disable", "desktop"], 0)?;
    d.run(&["profile", "set", "work"], 0)?;
    let selected = d.run(
        &[
            "describe",
            "--features",
            "--feature",
            "extra",
            "--disable",
            "desktop",
        ],
        0,
    )?;
    assert_eq!(selected["effective"], json!(["extra"]));
    d.run(&["--feature", "extra", "--disable", "desktop", "apply"], 0)?;
    assert_eq!(fs::read(d.home.join("prefs"))?, b"repo\n");
    let next = d.run(&["describe", "--features"], 0)?;
    assert_eq!(next["enabled"], json!([]));
    assert_eq!(next["effective"], json!(["desktop"]));
    Ok(())
}

#[test]
fn temp_feature_evaluation_does_not_enable_future_cleanup() -> anyhow::Result<()> {
    let d = Demo::new("when={feature='addon'}\non_remove='prune'")?;
    fs::write(
        d.repo.join("situ.toml"),
        "repo_id='test'\n[features]\noptional=['addon']\n[profiles.dev]\nfeatures=['addon']\n[units]\ndemo='demo'\n",
    )?;
    d.run(&["apply", "--profile", "dev"], 0)?;
    assert!(d.home.join("prefs").exists());
    let ledger: Value = serde_json::from_slice(&fs::read(d.state.join("situ/repos/test.json"))?)?;
    assert_eq!(ledger["enabled_features"], json!([]));
    Ok(())
}
