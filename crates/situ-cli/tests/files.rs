//! File reconciliation and link handling.
#![forbid(unsafe_code)]
#![cfg(unix)]
use anyhow::Context as _;
use serde_json::Value;
use std::{
    fs,
    os::unix::fs::{MetadataExt, PermissionsExt, symlink},
    path::{Path, PathBuf},
    process::Command,
};
struct Site {
    _temp: tempfile::TempDir,
    repo: PathBuf,
    home: PathBuf,
    state: PathBuf,
}
impl Site {
    fn new() -> anyhow::Result<Self> {
        let t = tempfile::tempdir()?;
        let root = t.path().canonicalize()?;
        let repo = root.join("repo");
        let home = root.join("home");
        fs::create_dir_all(repo.join("u"))?;
        fs::create_dir(&home)?;
        fs::write(repo.join("situ.toml"), "repo_id='demo'\n[units]\nu='u'\n")?;
        fs::write(repo.join("u/src"), "initial\n")?;
        let s = Self {
            _temp: t,
            repo,
            home,
            state: root.join("state"),
        };
        s.resources("file", concat!("${home}", "/config"))?;
        Ok(s)
    }
    fn resources(&self, kind: &str, target: &str) -> anyhow::Result<()> {
        fs::write(
            self.repo.join("u/unit.toml"),
            format!(
                "[unit]\nname='u'\n[[resources]]\ntype='{kind}'\nsource='src'\ntarget='{target}'\n"
            ),
        )?;
        Ok(())
    }
    fn run(&self, repo: &Path, args: &[&str], code: i32) -> anyhow::Result<Value> {
        let output = Command::new(env!("CARGO_BIN_EXE_situ"))
            .arg("--repo")
            .arg(repo)
            .arg("--home")
            .arg(&self.home)
            .arg("--state-dir")
            .arg(&self.state)
            .args(args)
            .output()?;
        assert_eq!(
            output.status.code(),
            Some(code),
            "{} {}",
            String::from_utf8_lossy(&output.stdout),
            String::from_utf8_lossy(&output.stderr)
        );
        Ok(serde_json::from_slice(&output.stdout)?)
    }
}
#[test]
fn apply_binds_plan_and_does_not_rewrite_converged_files() -> anyhow::Result<()> {
    let s = Site::new()?;
    let plan = s.run(&s.repo, &["plan"], 0)?;
    assert!(!s.state.exists());
    fs::write(s.repo.join("u/src"), "changed\n")?;
    s.run(
        &s.repo,
        &[
            "apply",
            "--expect-plan",
            plan["plan_digest"].as_str().context("expected a string")?,
        ],
        3,
    )?;
    let p = s.home.join("config");
    assert!(!p.exists());
    s.run(&s.repo, &["apply"], 0)?;
    assert_eq!(fs::read(&p)?, b"changed\n");
    let inode = p.metadata()?.ino();
    s.run(&s.repo, &["apply"], 0)?;
    assert_eq!(inode, p.metadata()?.ino());
    let ledger = s.state.join("situ/repos/demo.json");
    assert_eq!(ledger.metadata()?.permissions().mode() & 0o777, 0o600);
    let before = fs::read(&ledger)?;
    fs::write(&p, "mine")?;
    s.run(&s.repo, &["apply"], 3)?;
    assert_eq!(fs::read(&p)?, b"mine");
    assert_eq!(before, fs::read(&ledger)?);
    Ok(())
}
#[test]
fn restore_missing_only_recreates_the_baselined_link() -> anyhow::Result<()> {
    let s = Site::new()?;
    s.resources("link", "~/config")?;
    let p = s.home.join("config");
    symlink("unknown", &p)?;
    for option in [
        "--prefer-repo-if-no-conflict",
        "--restore-missing",
        "--prefer-repo",
    ] {
        s.run(&s.repo, &["apply", option], 3)?;
        assert_eq!(fs::read_link(&p)?, Path::new("unknown"));
    }
    fs::remove_file(&p)?;
    s.run(&s.repo, &["apply"], 0)?;
    fs::remove_file(&p)?;
    s.run(&s.repo, &["plan"], 3)?;
    let plan = s.run(&s.repo, &["plan", "--restore-missing"], 0)?;
    let digest = plan["plan_digest"].as_str().context("missing digest")?;
    symlink("foreign", &p)?;
    let args = ["apply", "--restore-missing", "--expect-plan", digest];
    s.run(&s.repo, &args, 3)?;
    assert_eq!(fs::read_link(&p)?, Path::new("foreign"));
    fs::remove_file(&p)?;
    s.run(&s.repo, &args, 0)?;
    assert_eq!(fs::read_link(p)?, s.repo.join("u/src"));
    Ok(())
}

#[test]
fn another_writer_cannot_take_existing_claim() -> anyhow::Result<()> {
    let s = Site::new()?;
    s.run(&s.repo, &["apply"], 0)?;
    let other = s.repo.with_file_name("other");
    fs::create_dir_all(other.join("u"))?;
    for f in ["situ.toml", "u/unit.toml", "u/src"] {
        fs::copy(s.repo.join(f), other.join(f))?;
    }
    assert_eq!(s.run(&other, &["apply"], 3)?["code"], "E_WORKTREE_MISMATCH");
    fs::write(other.join("situ.toml"), "repo_id='other'\n[units]\nu='u'\n")?;
    assert_eq!(s.run(&other, &["apply"], 3)?["code"], "E_OWNER_CONFLICT");
    Ok(())
}
#[test]
fn isolation_follows_parents_not_leaf_links() -> anyhow::Result<()> {
    let s = Site::new()?;
    symlink(&s.repo, s.home.join("escape"))?;
    s.resources("file", "${home}/escape/out")?;
    assert_eq!(
        s.run(&s.repo, &["apply"], 3)?["code"],
        "E_ISOLATED_WRITE_ESCAPE"
    );
    assert!(!s.repo.join("out").exists());
    s.resources("link", "${home}/config")?;
    s.run(&s.repo, &["apply"], 0)?;
    assert_eq!(fs::read_link(s.home.join("config"))?, s.repo.join("u/src"));
    s.run(&s.repo, &["status"], 0)?;
    Ok(())
}
#[test]
fn recursive_glob_prunes_only_unchanged_links() -> anyhow::Result<()> {
    let s = Site::new()?;
    let sub = s.repo.join("u/srcdir/sub");
    fs::create_dir_all(&sub)?;
    fs::write(sub.join("one.ini"), "1")?;
    fs::write(sub.join("two.ini"), "2")?;
    fs::write(
        s.repo.join("u/unit.toml"),
        "[unit]\nname='u'\n[[resources]]\ntype='link'\nsource_glob='srcdir/**/*.ini'\ntarget_dir='${home}/links'\non_remove='prune'\n",
    )?;
    s.run(&s.repo, &["apply"], 0)?;
    let link = s.home.join("links/sub/one.ini");
    assert_eq!(fs::read_link(&link)?, sub.join("one.ini"));
    fs::remove_file(sub.join("one.ini"))?;
    s.run(&s.repo, &["apply"], 0)?;
    assert!(fs::symlink_metadata(link).is_err());
    assert!(s.home.join("links/sub/two.ini").is_symlink());
    Ok(())
}
#[test]
fn shallow_source_glob_skips_unreadable_nested_directories() -> anyhow::Result<()> {
    struct RestoreMode(PathBuf);
    impl Drop for RestoreMode {
        fn drop(&mut self) {
            let _ = fs::set_permissions(&self.0, fs::Permissions::from_mode(0o700));
        }
    }

    let s = Site::new()?;
    let srcdir = s.repo.join("u/srcdir");
    let blocked = srcdir.join("blocked");
    fs::create_dir_all(&blocked)?;
    fs::write(srcdir.join("top.ini"), "top")?;
    fs::write(blocked.join("deep.ini"), "deep")?;
    fs::set_permissions(&blocked, fs::Permissions::from_mode(0o000))?;
    let _guard = RestoreMode(blocked);

    fs::write(
        s.repo.join("u/unit.toml"),
        "[unit]\nname='u'\n[[resources]]\ntype='link'\nsource_glob='srcdir/*.ini'\ntarget_dir='${home}/links'\non_remove='prune'\n",
    )?;
    s.run(&s.repo, &["apply"], 0)?;
    assert_eq!(
        fs::read_link(s.home.join("links/top.ini"))?,
        srcdir.join("top.ini")
    );
    assert!(!s.home.join("links/blocked").exists());
    Ok(())
}
#[test]
fn disabling_feature_prunes_only_its_resource() -> anyhow::Result<()> {
    let s = Site::new()?;
    fs::write(
        s.repo.join("situ.toml"),
        "repo_id='demo'\n[features]\nrequired=['base']\noptional=['extra']\n[units]\nu='u'\n",
    )?;
    fs::write(
        s.repo.join("u/unit.toml"),
        "[unit]\nname='u'\n[[resources]]\ntype='file'\nsource='src'\ntarget='${home}/main'\n[[resources]]\ntype='link'\nsource='src'\ntarget='${home}/optional'\nwhen={feature='extra'}\non_remove='prune'\n",
    )?;
    s.run(&s.repo, &["feature", "enable", "extra"], 0)?;
    s.run(&s.repo, &["apply"], 0)?;
    assert!(s.home.join("optional").is_symlink());
    s.run(&s.repo, &["feature", "disable", "base"], 3)?;
    s.run(&s.repo, &["feature", "disable", "extra"], 0)?;
    s.run(&s.repo, &["apply"], 0)?;
    assert!(!s.home.join("optional").is_symlink());
    assert_eq!(fs::read(s.home.join("main"))?, b"initial\n");
    Ok(())
}
#[test]
fn shared_jsonc_binds_managed_atoms_not_application_state() -> anyhow::Result<()> {
    let s = Site::new()?;
    fs::write(s.home.join("app.lock"), "")?;
    let p = s.home.join("settings.jsonc");
    fs::write(&p, "{\n // ui comment\n \"recent\": 1,\n}\n")?;
    let res = "[[resources]]\ntype='patch'\nformat='jsonc'\ntarget='${home}/settings.jsonc'\nlock_strategy={file='${home}/app.lock'}\non_remove='prune'\n";
    let first = format!("[unit]\nname='u'\n{res}[resources.set]\nlang='en'\n");
    let file = s.repo.join("u/unit.toml");
    fs::write(
        &file,
        format!("{first}{res}[resources.set]\nfont.size=12\n"),
    )?;
    let plan = s.run(&s.repo, &["plan"], 0)?;
    fs::write(&p, "{\n // ui comment\n \"recent\": 84,\n}\n")?;
    let f = fs::File::open(s.home.join("app.lock"))?;
    f.try_lock()?;
    assert_eq!(s.run(&s.repo, &["apply"], 3)?["code"], "E_SHARED_LOCK_BUSY");
    assert!(!s.state.join("situ/repos/demo.json").exists());
    drop(f);
    s.run(
        &s.repo,
        &[
            "apply",
            "--expect-plan",
            plan["plan_digest"].as_str().context("expected a string")?,
        ],
        0,
    )?;
    let text = fs::read_to_string(&p)?;
    for needle in ["// ui comment", "\"recent\": 84", "\"lang\"", "\"size\""] {
        assert!(text.contains(needle), "{text}");
    }
    fs::write(&file, first)?;
    s.run(&s.repo, &["apply"], 0)?;
    let text = fs::read_to_string(&p)?;
    assert!(!text.contains("size"));
    assert!(text.contains("\"recent\": 84"));
    fs::write(&p, text.replace("\"en\"", "\"fr\""))?;
    s.run(&s.repo, &["apply"], 3)?;
    assert!(fs::read_to_string(p)?.contains("\"fr\""));
    Ok(())
}
#[test]
fn block_preserves_bom_eol_and_prunes_only_its_lines() -> anyhow::Result<()> {
    let s = Site::new()?;
    let p = s.home.join("rc");
    fs::write(&p, "\u{feff}mine\r\n")?;
    let unit = s.repo.join("u/unit.toml");
    let block = "[unit]\nname='u'\n[[resources]]\ntype='block'\ntarget='${home}/rc'\nmarker='aliases'\nsource='src'\non_remove='prune'\n";
    // Explicit lock_strategy still enforces the lock file when declared.
    fs::write(
        &unit,
        format!("{block}lock_strategy={{file='${{home}}/missing.lock'}}\n"),
    )?;
    assert_eq!(
        s.run(&s.repo, &["apply"], 3)?["code"],
        "E_SHARED_LOCK_REQUIRED"
    );
    // Omitting lock_strategy falls back to atomic replacement and identity checks.
    fs::write(&unit, block)?;
    s.run(&s.repo, &["apply"], 0)?;
    assert_eq!(
        fs::read_to_string(&p)?,
        "\u{feff}mine\r\n# >>> aliases\r\ninitial\r\n# <<< aliases\r\n"
    );
    fs::write(&unit, "[unit]\nname='u'\n")?;
    s.run(&s.repo, &["apply"], 0)?;
    assert_eq!(fs::read_to_string(&p)?, "\u{feff}mine\r\n");
    Ok(())
}
#[test]
fn nonexistent_home_supports_read_only_plan_and_status_without_creating_home() -> anyhow::Result<()>
{
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let repo = root.join("repo");
    let home = root.join("missing home");
    let state = home.join(".local/state");
    fs::create_dir_all(repo.join("u"))?;
    fs::write(repo.join("u/src"), "hello\n")?;
    fs::write(repo.join("situ.toml"), "repo_id='demo'\n[units]\nu='u'\n")?;
    fs::write(
        repo.join("u/unit.toml"),
        "[unit]\nname='u'\n[[resources]]\ntype='link'\nsource='src'\ntarget='${xdg_config}/u/src'\n",
    )?;
    let run = |args: &[&str], expected: i32| -> anyhow::Result<Value> {
        let out = Command::new(env!("CARGO_BIN_EXE_situ"))
            .arg("--repo")
            .arg(&repo)
            .arg("--home")
            .arg(&home)
            .arg("--state-dir")
            .arg(&state)
            .arg("--json")
            .args(args)
            .output()?;
        assert_eq!(
            out.status.code(),
            Some(expected),
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(serde_json::from_slice(&out.stdout)?)
    };
    let plan = run(&["plan"], 0)?;
    assert!(!home.exists());
    assert_eq!(plan["items"][0]["status"], "publish");
    run(&["status"], 2)?;
    assert!(!home.exists());
    run(&["apply"], 0)?;
    assert!(home.join(".config/u/src").is_symlink());
    run(&["status"], 0)?;
    Ok(())
}
#[test]
fn pull_binds_all_drift_and_respects_linked_gitdir() -> anyhow::Result<()> {
    let s = Site::new()?;
    let unit = s.repo.join("u/unit.toml");
    let before = "[unit]\nname='u'\n[[resources]]\ntype='patch'\ndirection='two_way'\ntarget='${home}/settings.toml'\nlock_strategy={file='${home}/app.lock'}\nformat='toml'\n[resources.set]\nzoom = 12 # preferred\nwidth = 400\n";
    fs::write(&unit, before)?;
    fs::write(s.home.join("app.lock"), "")?;
    s.run(&s.repo, &["apply"], 0)?;
    let ledger = s.state.join("situ/repos/demo.json");
    let saved = fs::read(&ledger)?;
    let p = s.home.join("settings.toml");
    fs::write(&p, "zoom=16\nwidth=400\nother='unmanaged'\n")?;
    let preview = s.run(&s.repo, &["watch", "u", "--once", "--json-events"], 0)?;
    assert!(
        preview["suggested_argv"]
            .as_array()
            .context("missing expected item")?
            .iter()
            .any(|v| v == "--expect-plan")
    );
    assert_eq!(fs::read(&ledger)?, saved);
    fs::write(&p, "zoom=16\nwidth=500\nother='unmanaged'\n")?;
    assert_eq!(
        s.run(
            &s.repo,
            &[
                "pull",
                "u",
                "--only-drift",
                "--expect-plan",
                preview["plan_digest"]
                    .as_str()
                    .context("expected a string")?
            ],
            3
        )?["code"],
        "E_PLAN_CHANGED"
    );
    let gd = s.repo.with_file_name("worktree-gitdir");
    fs::create_dir_all(gd.join("rebase-merge"))?;
    fs::write(s.repo.join(".git"), "gitdir: ../worktree-gitdir\n")?;
    assert_eq!(
        s.run(&s.repo, &["pull", "u", "--only-drift"], 3)?["code"],
        "E_GIT_BUSY"
    );
    assert_eq!(fs::read_to_string(&unit)?, before);
    assert_eq!(fs::read(&ledger)?, saved);
    fs::remove_dir(gd.join("rebase-merge"))?;
    s.run(&s.repo, &["pull", "u", "--only-drift"], 0)?;
    let after = fs::read_to_string(unit)?;
    assert!(after.contains("zoom = 16 # preferred"));
    assert!(after.contains("width = 500"));
    assert!(!after.contains("unmanaged"));
    s.run(&s.repo, &["status"], 0)?;
    Ok(())
}
#[test]
fn update_does_not_break_hardlinks() -> anyhow::Result<()> {
    let s = Site::new()?;
    s.run(&s.repo, &["apply"], 0)?;
    fs::hard_link(s.home.join("config"), s.home.join("alias"))?;
    fs::write(s.repo.join("u/src"), "new")?;
    assert_eq!(s.run(&s.repo, &["apply"], 3)?["code"], "E_TARGET_HARDLINK");
    assert_eq!(fs::read(s.home.join("alias"))?, b"initial\n");
    Ok(())
}

#[test]
fn template_escaping_file_glob_default_direction_and_persistent_profile() -> anyhow::Result<()> {
    let s = Site::new()?;
    fs::write(
        s.repo.join("situ.toml"),
        r"repo_id='demo'
[defaults]
direction='two_way'
[features]
optional=['work']
[profiles.office]
features=['work']
[profiles.office.vars]
greeting='hello-office'
[units]
u='u'
",
    )?;
    let tree = s.repo.join("u/tree/sub");
    fs::create_dir_all(&tree)?;
    fs::write(tree.join("a.txt"), "alpha\n")?;
    let outside = s.repo.join("u/outside");
    fs::create_dir(&outside)?;
    fs::write(outside.join("outside.txt"), "not a glob source")?;
    symlink(&outside, tree.join("linked-dir"))?;
    symlink(outside.join("outside.txt"), tree.join("linked.txt"))?;
    fs::write(s.repo.join("u/regular.txt"), "initial\n")?;
    fs::write(
        s.repo.join("u/tmpl"),
        "echo $$ ${greeting} $${PATH} ${os}\n",
    )?;
    fs::write(
        s.repo.join("u/unit.toml"),
        r"[unit]
name='u'
[[resources]]
type='link'
source='src'
target='${home}/linked'
[[resources]]
type='file'
template='tmpl'
target='${home}/rendered.sh'
direction='one_way'
when={os=['unix'], feature='work'}
on_remove='prune'
[[resources]]
type='file'
source_glob='tree/**/*.txt'
target_dir='${home}/copied'
direction='one_way'
on_remove='prune'
[[resources]]
type='file'
source='regular.txt'
target='${home}/regular'
when={os=['unix']}
",
    )?;

    // Activate persistent profile and apply.
    let prof = s.run(&s.repo, &["profile", "set", "office"], 0)?;
    assert_eq!(prof["active_profile"], "office");
    s.run(&s.repo, &["apply"], 0)?;

    // Default direction='two_way' does not break links.
    assert!(s.home.join("linked").is_symlink());
    // Escaped $${PATH} becomes literal ${PATH}, $$ stays $$, vars expand.
    let rendered = fs::read_to_string(s.home.join("rendered.sh"))?;
    assert!(
        rendered.starts_with("echo $$ hello-office ${PATH} "),
        "{rendered}"
    );
    // File source_glob copies files into target_dir.
    assert_eq!(
        fs::read_to_string(s.home.join("copied/sub/a.txt"))?,
        "alpha\n"
    );
    assert!(!s.home.join("copied/sub/linked-dir").exists());
    assert!(!s.home.join("copied/sub/linked.txt").exists());
    // Non-private regular files inherit umask instead of forced 0o600.
    let baseline = s.home.join("umask-probe");
    fs::write(&baseline, b"x")?;
    assert_eq!(
        fs::metadata(s.home.join("regular"))?.permissions().mode() & 0o777,
        fs::metadata(&baseline)?.permissions().mode() & 0o777
    );
    // two_way pull works even when resource declares when={os=['unix']}.
    fs::write(s.home.join("regular"), "edited-locally\n")?;
    let diff = s.run(&s.repo, &["pull-diff", "--only-drift", "--diff"], 0)?;
    assert!(
        diff["diffs"][0]["unified"]
            .as_str()
            .is_some_and(|u| u.contains("+edited-locally")),
        "{diff}"
    );
    s.run(&s.repo, &["pull", "--only-drift"], 0)?;
    assert_eq!(
        fs::read_to_string(s.repo.join("u/regular.txt"))?,
        "edited-locally\n"
    );

    // Clearing persistent profile prunes resources gated on its feature (not skipped as temporary).
    s.run(&s.repo, &["profile", "clear"], 0)?;
    s.run(&s.repo, &["apply"], 0)?;
    assert!(!s.home.join("rendered.sh").exists());
    Ok(())
}
