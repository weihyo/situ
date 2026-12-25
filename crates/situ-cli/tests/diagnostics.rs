//! Diagnostic locations and executable resolutions.
#![forbid(unsafe_code)]
use anyhow::Context as _;
use serde_json::Value;
use std::{
    fs,
    path::PathBuf,
    process::{Command, Output},
};

struct Fixture {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    home: PathBuf,
    state: PathBuf,
}
impl Fixture {
    fn new(unit: &str) -> anyhow::Result<Self> {
        let dir = tempfile::tempdir()?;
        let p = dir.path().canonicalize()?;
        let repo = p.join("repo");
        let home = p.join("home");
        let state = p.join("state");
        fs::create_dir_all(repo.join("u"))?;
        fs::create_dir(&home)?;
        fs::write(repo.join("situ.toml"), "repo_id='diag'\n[units]\nu='u'\n")?;
        fs::write(repo.join("u/unit.toml"), unit)?;
        Ok(Self {
            _dir: dir,
            repo,
            home,
            state,
        })
    }
    fn run(&self, args: &[&str], status: i32) -> anyhow::Result<Output> {
        let out = Command::new(env!("CARGO_BIN_EXE_situ"))
            .arg("--repo")
            .arg(&self.repo)
            .arg("--home")
            .arg(&self.home)
            .arg("--state-dir")
            .arg(&self.state)
            .args(args)
            .output()?;
        assert_eq!(out.status.code(), Some(status), "{out:?}");
        Ok(out)
    }
}
fn doc(out: &Output) -> anyhow::Result<Value> {
    Ok(serde_json::from_slice(&out.stdout)?)
}
fn follow(res: &Value, status: i32) -> anyhow::Result<Value> {
    assert_eq!(res["policy"], "ask_user");
    let argv = res["argv"].as_array().context("expected an array")?;
    assert_eq!(argv[0], "situ");
    let out = Command::new(env!("CARGO_BIN_EXE_situ"))
        .args(
            argv[1..]
                .iter()
                .map(Value::as_str)
                .collect::<Option<Vec<_>>>()
                .context("expected string arguments")?,
        )
        .output()?;
    assert_eq!(out.status.code(), Some(status), "{out:?}");
    doc(&out)
}
#[test]
fn feature_flags_before_and_after_the_command_both_apply_to_units() -> anyhow::Result<()> {
    let f = Fixture::new(
        "[unit]\nname='u'\nwhen={feature='desktop'}\n[[resources]]\ntype='file'\ncontent='prefs'\ntarget='${home}/prefs'\non_remove='prune'\n",
    )?;
    fs::write(
        f.repo.join("situ.toml"),
        "repo_id='diag'\n[features]\ndefault=['desktop','sound']\n[units]\nu='u'\n",
    )?;
    let target = f.home.join("prefs");
    f.run(&["--disable", "desktop", "apply", "--disable", "sound"], 0)?;
    assert!(!target.exists());
    f.run(&["feature", "disable", "desktop", "sound"], 0)?;
    f.run(&["--feature", "desktop", "apply", "--enable", "sound"], 0)?;
    assert_eq!(fs::read(&target)?, b"prefs");
    // Disabling an entire unit freezes its claims, even for resources marked for pruning.
    f.run(&["apply"], 0)?;
    assert_eq!(fs::read(target)?, b"prefs");
    Ok(())
}

#[test]
fn feature_declarations_and_overrides_are_checked_before_saving() -> anyhow::Result<()> {
    let f = Fixture::new("[unit]\nname='u'\nwhen={feature='desktop'}\n")?;
    let manifest = f.repo.join("situ.toml");
    for other in ["required", "optional"] {
        fs::write(
            &manifest,
            format!(
                "repo_id='diag'\n[features]\ndefault=['desktop']\n{other}=['desktop']\n[units]\nu='u'\n"
            ),
        )?;
        let validation = doc(&f.run(&["validate"], 3)?)?;
        assert_eq!(validation["items"][0]["code"], "E_FEATURE_DUPLICATE");
        assert_eq!(doc(&f.run(&["plan"], 3)?)?["code"], "E_FEATURE_DUPLICATE");
    }
    fs::write(
        manifest,
        "repo_id='diag'\n[features]\nrequired=['base']\ndefault=['desktop']\n[units]\nu='u'\n",
    )?;
    for (args, code) in [
        (vec!["--disable", "base", "plan"], "E_FEATURE_REQUIRED"),
        (vec!["--disable", "missing", "plan"], "E_FEATURE_UNKNOWN"),
        (
            vec!["--enable", "desktop", "--disable", "desktop", "plan"],
            "E_FEATURE_CONFLICT",
        ),
        (
            vec!["feature", "disable", "desktop", "base"],
            "E_FEATURE_REQUIRED",
        ),
    ] {
        assert_eq!(doc(&f.run(&args, 3)?)?["code"], code);
    }
    assert!(!f.state.join("situ/repos/diag.json").exists());
    Ok(())
}

#[test]
fn static_issues_point_to_the_actual_manifest_spans_even_in_event_mode() -> anyhow::Result<()> {
    let f = Fixture::new(
        "[unit]\nname='u'\n# [[resources]] is not a declaration\n\n[[resources]]\ntype='file'\ntarget='${home}/never'\n",
    )?;
    let v = doc(&f.run(&["validate", "--json"], 3)?)?;
    let i = &v["items"][0];
    assert_eq!(i["code"], "E_RESOURCE_SOURCE");
    assert_eq!(i["origin"]["line"], 5);
    assert_eq!(i["origin"]["column"], 1);
    assert_eq!(
        i["origin"]["file"],
        f.repo
            .join("u/unit.toml")
            .to_str()
            .context("expected a UTF-8 fixture path")?
    );
    assert_eq!(v["summary"]["by_status"]["blocked"], 1);
    fs::write(
        f.repo.join("u/unit.toml"),
        "[unit]\nname='u'\n\n  @invalid = 'PRIVATE_INVALID_TOML'\n",
    )?;
    let out = f.run(&["validate", "--json-events"], 3)?;
    let s = String::from_utf8(out.stdout)?;
    assert!(!s.contains("PRIVATE_INVALID_TOML"));
    let events = s
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<serde_json::Result<Vec<_>>>()?;
    assert_eq!(
        events.first().context("missing expected item")?["event"],
        "preflight"
    );
    assert_eq!(
        events.last().context("missing expected item")?["event"],
        "summary"
    );
    let v = &events.last().context("missing expected item")?["data"];
    let i = &v["items"][0];
    assert_eq!(i["code"], "E_MANIFEST_INVALID");
    assert_eq!(i["origin"]["line"], 4);
    assert_eq!(i["origin"]["column"], 3);
    assert_eq!(*v, doc(&f.run(&["validate", "--json"], 3)?)?);
    assert!(!f.state.exists());
    Ok(())
}
#[test]
fn approved_side_choice_changes_only_one_atom_and_expires_if_that_atom_changes()
-> anyhow::Result<()> {
    let f = Fixture::new(
        "[unit]\nname='u'\n[[resources]]\ntype='file'\nsource='a'\ntarget='${home}/a'\ndirection='two_way'\nsensitive=true\n[[resources]]\ntype='file'\nsource='b'\ntarget='${home}/b'\ndirection='two_way'\n",
    )?;
    for name in ["a", "b"] {
        fs::write(f.repo.join("u").join(name), "PRIVATE_REPO")?;
        fs::write(f.home.join(name), "PRIVATE_LOCAL")?;
    }
    let raw = f.run(&["plan", "--json"], 3)?.stdout;
    assert_eq!(raw.split(|&b| b == b'\n').count() - 1, 1);
    assert_eq!(raw, f.run(&["plan", "--json"], 3)?.stdout);
    let blocked: Value = serde_json::from_slice(&raw)?;
    assert!(!blocked.to_string().contains("PRIVATE_"));
    let items = blocked["items"].as_array().context("expected an array")?;
    assert_eq!(items.len(), 2);
    let a = items
        .iter()
        .find(|i| i["target"] == f.home.join("a").to_string_lossy().as_ref())
        .context("missing expected item")?;
    assert_eq!(a["origin"]["line"], 3);
    assert_eq!(a["local"], "[redacted]");
    assert!(
        blocked["files"]
            .as_array()
            .context("missing expected item")?
            .iter()
            .any(|r| r["target"] == a["target"] && r["local"] == "[redacted]")
    );
    let rs = a["resolutions"].as_array().context("expected an array")?;
    let repo = rs
        .iter()
        .find(|r| r["id"] == "prefer-repo")
        .context("missing expected item")?;
    let local = rs
        .iter()
        .find(|r| r["id"] == "prefer-local")
        .context("missing expected item")?;
    let preview = follow(repo, 0)?;
    let stale = &preview["resolutions"][0];
    assert!(
        stale["argv"]
            .as_array()
            .context("missing expected item")?
            .contains(&preview["plan_digest"])
    );
    fs::write(f.home.join("a"), "PRIVATE_NEW")?;
    assert_eq!(follow(stale, 3)?["code"], "E_PLAN_CHANGED");
    let preview = follow(local, 0)?;
    let approved = &preview["resolutions"][0];
    assert!(
        approved["argv"]
            .as_array()
            .context("missing expected item")?
            .contains(&preview["plan_digest"])
    );
    let done = follow(approved, 0)?;
    assert!(!done.to_string().contains("PRIVATE_"));
    assert_eq!(fs::read(f.repo.join("u/a"))?, b"PRIVATE_NEW");
    assert_eq!(fs::read(f.repo.join("u/b"))?, b"PRIVATE_REPO");
    assert_eq!(fs::read(f.home.join("b"))?, b"PRIVATE_LOCAL");
    fs::write(f.home.join("a"), "PRIVATE_WATCH")?;
    let watch = doc(&f.run(
        &[
            "watch",
            "--once",
            "u",
            "--only",
            f.home
                .join("a")
                .to_str()
                .context("expected a UTF-8 fixture path")?,
            "--json-events",
        ],
        0,
    )?)?;
    assert_eq!(watch["summary"]["items"], 1);
    assert_eq!(watch["atoms"][0]["local"], "[redacted]");
    assert_eq!(fs::read(f.repo.join("u/a"))?, b"PRIVATE_NEW");
    let args = watch["resolutions"][0]["argv"]
        .as_array()
        .context("expected an array")?;
    assert!(args.contains(&watch["plan_digest"]));
    assert!(args.iter().any(|v| v == "--only-drift"));
    Ok(())
}

#[test]
fn guarded_approval_and_refresh_never_force_a_conflict() -> anyhow::Result<()> {
    let f = Fixture::new(
        "[unit]\nname='u'\n[[resources]]\ntype='file'\nsource='src'\ntarget='~/out'\n",
    )?;
    let source = f.repo.join("u/src");
    let target = f.home.join("out");
    fs::write(&source, "repo")?;
    fs::write(&target, "unmanaged")?;
    let flag = "--prefer-repo-if-no-conflict";
    let plan = doc(&f.run(&["plan", flag], 0)?)?;
    let approval = &plan["resolutions"][0];
    let digest = plan["plan_digest"].as_str().context("missing digest")?;
    let wrong_policy = doc(&f.run(&["apply", "--prefer-repo", "--expect-plan", digest], 3)?)?;
    assert_eq!(wrong_policy["code"], "E_PLAN_CHANGED");
    fs::write(&target, "changed")?;
    let stale = follow(approval, 3)?;
    assert_eq!(stale["code"], "E_PLAN_CHANGED");
    assert_eq!(fs::read_to_string(&target)?, "changed");
    let refreshed = follow(&stale["resolutions"][0], 0)?;
    follow(&refreshed["resolutions"][0], 0)?;
    assert_eq!(fs::read_to_string(&target)?, "repo");

    fs::write(&target, "local")?;
    let plan = doc(&f.run(&[flag, "plan"], 0)?)?;
    fs::write(&source, "upstream")?;
    let conflict = follow(&plan["resolutions"][0], 3)?;
    assert_eq!(conflict["items"][0]["code"], "E_CONFLICT");
    assert_eq!(fs::read_to_string(&target)?, "local");
    f.run(&["apply", "--prefer-repo"], 0)?;
    assert_eq!(fs::read_to_string(&target)?, "upstream");
    fs::remove_file(&target)?;
    f.run(&["apply", "--restore-missing"], 3)?;
    assert!(!target.exists(), "whole files are not links or blocks");
    Ok(())
}

#[test]
fn forward_policies_are_explicit_and_mutually_exclusive() -> anyhow::Result<()> {
    let f = Fixture::new("[unit]\nname='u'\n")?;
    let guarded = "--prefer-repo-if-no-conflict";
    for args in [
        &["apply", guarded, "--prefer-repo"][..],
        &["--restore-missing", "apply", guarded],
        &["plan", "--restore-missing", "--prefer-local"],
        &["sync", "--plan", guarded],
        &["pull", "--restore-missing"],
        &["validate", guarded],
    ] {
        f.run(args, 1)?;
    }
    assert!(!f.state.exists());
    Ok(())
}

#[test]
fn shared_resolution_from_reverse_preview_never_scopes_by_selector_alone() -> anyhow::Result<()> {
    let body = |name: &str| {
        format!(
            "[[resources]]\ntype='patch'\ndirection='two_way'\nformat='json'\ntarget='${{home}}/{name}'\nlock_strategy={{file='${{home}}/{name}.lock'}}\n[resources.set]\nzoom=1\n"
        )
    };
    let f = Fixture::new(&format!(
        "[unit]\nname='u'\n{}{}",
        body("first"),
        body("second")
    ))?;
    let bytes = br#"{"zoom":2,"unowned":"PRIVATE_SIBLING"}"#;
    for n in ["first", "second"] {
        fs::write(f.home.join(n), bytes)?;
        fs::write(f.home.join(format!("{n}.lock")), "")?;
    }
    let blocked = doc(&f.run(&["pull-diff", "--json"], 3)?)?;
    assert!(!blocked.to_string().contains("PRIVATE_SIBLING"));
    let first = blocked["items"]
        .as_array()
        .context("missing expected item")?
        .iter()
        .find(|v| v["target"] == f.home.join("first").to_string_lossy().as_ref())
        .context("missing expected item")?;
    let preview = follow(
        first["resolutions"]
            .as_array()
            .context("missing expected item")?
            .iter()
            .find(|r| r["id"] == "prefer-repo")
            .context("missing expected item")?,
        0,
    )?;
    let done = follow(&preview["resolutions"][0], 0)?;
    assert!(!done.to_string().contains("PRIVATE_SIBLING"));
    let after: Value = serde_json::from_slice(&fs::read(f.home.join("first"))?)?;
    assert_eq!(after["zoom"], 1);
    assert_eq!(after["unowned"], "PRIVATE_SIBLING");
    assert_eq!(fs::read(f.home.join("second"))?, bytes);
    Ok(())
}

#[test]
fn health_never_echoes_plugin_text_and_static_validation_defers_the_probe() -> anyhow::Result<()> {
    let f = Fixture::new("[unit]\nname='u'\n[[effects]]\nname='check'\neffector='fixture'\n")?;
    let dir = f.repo.join("lua/fixture");
    fs::create_dir_all(&dir)?;
    fs::write(dir.join("init.lua"), "return situ.effector({})")?;
    fs::write(
        dir.join("health.lua"),
        "return function(req) return {checks={situ.health.error('PRIVATE_UNOWNED')}} end",
    )?;
    let static_doc = doc(&f.run(&["validate", "--json"], 0)?)?;
    assert_eq!(static_doc["items"][0]["status"], "deferred");
    assert!(!f.state.exists());
    f.run(&["trust"], 0)?;
    let out = f.run(&["health", "--json-events"], 3)?;
    let text = String::from_utf8(out.stdout)?;
    assert!(!text.contains("PRIVATE_UNOWNED"));
    let event: Value = serde_json::from_str(text.lines().last().context("missing expected item")?)?;
    let item = &event["data"]["items"][0];
    assert_eq!(item["status"], "blocked");
    assert_eq!(item["origin"]["line"], 3);
    assert_ne!(
        item["resolutions"]
            .as_array()
            .context("expected an array")?
            .as_slice(),
        Vec::<Value>::new()
    );
    Ok(())
}

#[test]
fn writer_mismatch_streams_a_nonfatal_warning_without_suggesting_a_write() -> anyhow::Result<()> {
    let mut f = Fixture::new(
        "[unit]\nname='u'\n[[resources]]\ntype='file'\ncontent='initial'\ntarget='${home}/file'\n",
    )?;
    f.run(&["apply"], 0)?;
    let other = f.repo.with_file_name("other");
    fs::rename(&f.repo, &other)?;
    f.repo = other;
    let unit = f.repo.join("u/unit.toml");
    let src = fs::read_to_string(&unit)?;
    fs::write(unit, src.replace("initial", "changed"))?;
    let out = f.run(&["plan", "--json-events"], 0)?;
    let events = std::str::from_utf8(&out.stdout)?
        .lines()
        .map(serde_json::from_str::<Value>)
        .collect::<serde_json::Result<Vec<_>>>()?;
    let warning = &events
        .iter()
        .find(|e| e["event"] == "warning")
        .context("missing expected item")?["data"];
    let report = &events.last().context("missing expected item")?["data"];
    assert_eq!(warning["code"], "W_WORKTREE_MISMATCH");
    assert!(
        report["warnings"]
            .as_array()
            .context("expected an array")?
            .contains(warning)
    );
    assert_eq!(report["summary"]["exit_code"], 0);
    assert!(report["resolutions"].is_null());
    assert_eq!(fs::read(f.home.join("file"))?, b"initial");
    Ok(())
}

#[test]
fn init_completions_human_output_static_validation_and_skill_events() -> anyhow::Result<()> {
    const INVALID: &str = "[unit]\nname='example'\n[[resources]]\ntype='file'\nsource='greeting.txt'\ntarget='${home}/g'\nwhen={feature='missing'}\n";
    let dir = tempfile::tempdir()?;
    let repo = dir.path().join("fresh");
    let home = dir.path().join("home");
    let state = dir.path().join("state");
    fs::create_dir(&home)?;

    // situ init scaffolds a valid repo.
    let init = Command::new(env!("CARGO_BIN_EXE_situ"))
        .args([
            "--repo",
            repo.to_str().context("expected a UTF-8 fixture path")?,
            "--json",
            "init",
        ])
        .output()?;
    assert_eq!(init.status.code(), Some(0));
    let init_doc = doc(&init)?;
    assert_eq!(init_doc["initialized"], true);

    // situ validate passes on scaffolded repo and catches static feature/os mistakes.
    let ok = Command::new(env!("CARGO_BIN_EXE_situ"))
        .args([
            "--repo",
            repo.to_str().context("expected a UTF-8 fixture path")?,
            "--json",
            "validate",
        ])
        .output()?;
    assert_eq!(ok.status.code(), Some(0));

    // Human mode renders readable summary and unified diff.
    let human_plan = Command::new(env!("CARGO_BIN_EXE_situ"))
        .args([
            "--repo",
            repo.to_str().context("expected a UTF-8 fixture path")?,
            "--home",
            home.to_str().context("expected a UTF-8 fixture path")?,
            "--state-dir",
            state.to_str().context("expected a UTF-8 fixture path")?,
            "--human",
            "plan",
            "--diff",
        ])
        .output()?;
    assert_eq!(human_plan.status.code(), Some(0));
    let text = String::from_utf8(human_plan.stdout)?;
    assert!(text.contains("situ: success"), "{text}");
    assert!(text.contains("+Hello from situ"), "{text}");
    assert!(text.contains("plan_digest:"), "{text}");

    // Static validate catches unknown when.feature without touching state.

    fs::write(repo.join("example/unit.toml"), INVALID)?;
    let bad = Command::new(env!("CARGO_BIN_EXE_situ"))
        .args([
            "--repo",
            repo.to_str().context("expected a UTF-8 fixture path")?,
            "--json",
            "validate",
        ])
        .output()?;
    assert_eq!(bad.status.code(), Some(3));
    assert_eq!(doc(&bad)?["items"][0]["code"], "E_FEATURE_UNKNOWN");

    // --json-events on skill emits pure valid NDJSON (no mixed plain text).
    let skill = Command::new(env!("CARGO_BIN_EXE_situ"))
        .args(["--json-events", "skill"])
        .output()?;
    assert_eq!(skill.status.code(), Some(0));
    for line in String::from_utf8(skill.stdout)?.lines() {
        serde_json::from_str::<Value>(line)?;
    }

    // --json-events on schema --lua-meta does not prepend stray preflight JSON.
    let meta = Command::new(env!("CARGO_BIN_EXE_situ"))
        .args(["--json-events", "schema", "--lua-meta"])
        .output()?;
    assert_eq!(meta.status.code(), Some(0));
    assert!(String::from_utf8(meta.stdout)?.starts_with("---@meta"));

    // completions outputs shell script.
    let comp = Command::new(env!("CARGO_BIN_EXE_situ"))
        .args(["completions", "zsh"])
        .output()?;
    assert_eq!(comp.status.code(), Some(0));
    assert!(String::from_utf8(comp.stdout)?.contains("#compdef situ"));
    Ok(())
}
