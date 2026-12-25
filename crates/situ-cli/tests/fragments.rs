//! Shared document ownership and edits.
#![forbid(unsafe_code)]
use anyhow::Context as _;
use serde_json::{Value, json};
use std::{fs, path::PathBuf, process::Command};
struct Site {
    _dir: tempfile::TempDir,
    repo: PathBuf,
    home: PathBuf,
    state: PathBuf,
}
impl Site {
    fn new() -> anyhow::Result<Self> {
        let dir = tempfile::tempdir()?;
        let root = dir.path().canonicalize()?;
        let home = root.join("home");
        let repo = root.join("repo");
        fs::create_dir_all(repo.join("u"))?;
        fs::create_dir(&home)?;
        fs::write(home.join("app.lock"), "")?;
        fs::write(repo.join("situ.toml"), "repo_id='demo'\n[units]\nu='u'\n")?;
        Ok(Self {
            _dir: dir,
            repo,
            home,
            state: root.join("state"),
        })
    }
    fn unit(&self, body: &str) -> anyhow::Result<()> {
        fs::write(
            self.repo.join("u/unit.toml"),
            format!("[unit]\nname='u'\n{body}"),
        )?;

        Ok(())
    }
    fn run(&self, args: &[&str], status: i32) -> anyhow::Result<Value> {
        let out = Command::new(env!("CARGO_BIN_EXE_situ"))
            .arg("--repo")
            .arg(&self.repo)
            .arg("--home")
            .arg(&self.home)
            .arg("--state-dir")
            .arg(&self.state)
            .args(args)
            .output()?;
        assert_eq!(
            out.status.code(),
            Some(status),
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        Ok(serde_json::from_slice(&out.stdout)?)
    }
    fn doc(&self) -> PathBuf {
        self.home.join("settings")
    }
    fn text(&self) -> anyhow::Result<String> {
        Ok(fs::read_to_string(self.doc())?)
    }
    fn patch(&self, fmt: &str, body: &str) -> anyhow::Result<()> {
        self.unit(&format!("[[resources]]\ntype='patch'\ndirection='two_way'\nformat='{fmt}'\ntarget='${{home}}/settings'\nlock_strategy={{file='${{home}}/app.lock'}}\non_remove='prune'\n{body}"))?;
        Ok(())
    }
}
#[test]
fn unsupported_elevate_field_is_rejected_without_touching_target_or_state() -> anyhow::Result<()> {
    for body in [
        "[[resources]]\ntype='patch'\nelevate=true\ndirection='one_way'\nformat='json'\ntarget='${home}/settings'\nlock_strategy={file='${home}/app.lock'}\nset={owned=9}",
        "[[resources]]\ntype='file'\nelevate=true\ncontent='changed'\ntarget='${home}/settings'",
    ] {
        let site = Site::new()?;
        fs::write(site.doc(), r#"{"owned":7}"#)?;
        site.unit(body)?;
        let plan = site.run(&["plan", "--json"], 3)?;
        assert!(plan.to_string().contains("E_MANIFEST_INVALID"));
        assert_eq!(site.text()?, r#"{"owned":7}"#);
        assert!(!site.state.exists());
    }
    Ok(())
}

const ARRAYS: &str = r"[[resources.lists]]
path=['ignore']
mode='union'
values=['mine','added','removed']
[[resources.lists]]
path=['profiles']
mode='merge_by'
match_key='id'
values=[{id='work',font=12},{id='new',editor={font=10}}]
[[resources.lists]]
path=['replace']
mode='replace'
values=[1,2]
";
#[test]
fn pull_and_prune_only_owned_array_members() -> anyhow::Result<()> {
    let s = Site::new()?;
    s.patch("json", ARRAYS)?;
    fs::write(
        s.doc(),
        r#"{"ignore":["mine","other"],"profiles":[{"id":"work","width":400}],"ui":"keep"}"#,
    )?;
    s.run(&["apply"], 0)?;
    let mut doc: Value = serde_json::from_str(&s.text()?)?;
    assert_eq!(
        doc["profiles"],
        json!([{"id":"work","width":400,"font":12},{"id":"new","editor":{"font":10}}])
    );
    assert_eq!(doc["replace"], json!([1, 2]));
    assert_eq!(doc["ignore"], json!(["mine", "other", "added", "removed"]));
    doc["ignore"] = json!(["other", "mine", "added", "local"]);
    doc["profiles"][0]["font"] = json!(16);
    doc["replace"] = json!([3]);
    fs::write(s.doc(), doc.to_string())?;
    s.run(&["pull", "u", "--only-drift"], 0)?;
    let manifest = fs::read_to_string(s.repo.join("u/unit.toml"))?;
    assert!(
        !manifest.contains("removed") && !manifest.contains("local") && !manifest.contains("width")
    );
    s.run(&["status"], 0)?;
    s.unit("")?;
    s.run(&["apply"], 0)?;
    let after: Value = serde_json::from_str(&s.text()?)?;
    assert_eq!(
        after,
        json!({"ignore":["other","mine","local"],"profiles":[{"id":"work","width":400}],"ui":"keep"})
    );
    Ok(())
}
#[test]
fn block_approval_binds_file_presence_but_not_unmanaged_lines() -> anyhow::Result<()> {
    let s = Site::new()?;
    let block =
        "[[resources]]\ntype='block'\ntarget='~/settings'\nmarker='app'\ncontent='load app'\n";
    s.unit(block)?;
    s.run(&["apply"], 0)?;
    let original = s.text()?;
    fs::remove_file(s.doc())?;
    s.run(&["status"], 3)?;
    let forced = s.run(&["plan", "--prefer-repo"], 0)?;
    let digest = forced["plan_digest"].as_str().context("missing digest")?;
    fs::write(s.doc(), "personal\n")?;
    let stale = s.run(&["apply", "--prefer-repo", "--expect-plan", digest], 3)?;
    assert_eq!(stale["code"], "E_PLAN_CHANGED");
    assert_eq!(s.text()?, "personal\n");

    s.run(&["apply", "--restore-missing"], 3)?;
    assert_eq!(s.text()?, "personal\n");
    let plan = s.run(&["plan", "--prefer-repo-if-no-conflict"], 0)?;
    fs::write(s.doc(), "edited\n")?;
    s.run(
        &[
            "apply",
            "--prefer-repo-if-no-conflict",
            "--expect-plan",
            plan["plan_digest"].as_str().context("missing digest")?,
        ],
        0,
    )?;
    assert_eq!(s.text()?, format!("edited\n{original}"));

    fs::remove_file(s.doc())?;
    s.run(&["status", "--restore-missing"], 2)?;
    let plan = s.run(&["plan", "--restore-missing"], 0)?;
    let args = [
        "apply",
        "--restore-missing",
        "--expect-plan",
        plan["plan_digest"].as_str().context("missing digest")?,
    ];
    s.unit(&block.replace("load app", "new content"))?;
    s.run(&args, 3)?;
    assert!(!s.doc().exists());
    s.unit(block)?;
    s.run(&args, 0)?;
    assert_eq!(s.text()?, original);
    Ok(())
}

#[test]
fn duplicate_match_key_and_both_sides_changed_block_without_replacing() -> anyhow::Result<()> {
    let s = Site::new()?;
    let list = "[[resources.lists]]\npath=['items']\nmode='merge_by'\nmatch_key='key'\nvalues=[{key='one', x=1}]\n";
    s.patch("jsonc", list)?;
    let duplicate = "{\"items\":[{\"key\":\"mine\"},{\"key\":\"mine\"}]}";
    fs::write(s.doc(), duplicate)?;
    s.run(&["apply"], 3)?;
    assert_eq!(s.text()?, duplicate);
    fs::write(s.doc(), "{\n  // keep comment\n  \"items\": []\n}\n")?;
    s.run(&["apply"], 0)?;
    assert!(s.text()?.contains("// keep comment"));
    let before = "{\"items\":[{\"key\":\"one\",\"x\":2,\"local\":true}]}";
    fs::write(s.doc(), before)?;
    s.patch("jsonc", &list.replace("x=1", "x=3"))?;
    s.run(&["apply"], 3)?;
    s.run(&["apply", "--prefer-repo-if-no-conflict"], 3)?;
    s.run(&["pull", "u"], 3)?;
    assert_eq!(s.text()?, before);
    s.run(&["pull", "u", "--only-drift", "--prefer-local"], 3)?;
    s.run(&["pull", "u", "--prefer-local"], 0)?;
    let manifest = fs::read_to_string(s.repo.join("u/unit.toml"))?;
    assert!(manifest.contains("x=2") && !manifest.contains("local"));
    s.run(&["status"], 0)?;
    Ok(())
}
#[test]
fn doter_patch_import_requires_a_witness_and_never_writes_the_target() -> anyhow::Result<()> {
    let s = Site::new()?;
    s.patch("json", "[resources.set]\nzoom=10\n")?;
    fs::write(s.doc(), "{\"zoom\":17,\"ui\":true}")?;
    let document = s.doc();
    let path = document.to_str().context("expected a UTF-8 fixture path")?;
    let entry =
        |hash: &str| json!({path: {"patch:[\"zoom\"]":{"repo":"demo","unit":"u","hash":hash}}});
    let legacy = s.home.join("legacy.json");
    fs::write(&legacy, entry("wrong").to_string())?;
    s.run(
        &[
            "migrate-doter",
            "u",
            "--from",
            legacy.to_str().context("expected a UTF-8 fixture path")?,
        ],
        3,
    )?;
    let old = blake3::hash(b"10").to_hex().to_string();
    fs::write(&legacy, entry(&old).to_string())?;
    s.run(
        &[
            "migrate-doter",
            "u",
            "--from",
            legacy.to_str().context("expected a UTF-8 fixture path")?,
        ],
        0,
    )?;
    assert_eq!(s.text()?, "{\"zoom\":17,\"ui\":true}");
    s.run(&["pull", "u", "--only-drift"], 0)?;
    let manifest = fs::read_to_string(s.repo.join("u/unit.toml"))?;
    assert!(manifest.contains("zoom=17") && !manifest.contains("ui"));
    Ok(())
}
#[test]
fn selecting_one_conflict_never_takes_over_a_sibling() -> anyhow::Result<()> {
    let s = Site::new()?;
    s.patch("json", "[resources.set]\na=1\nb=2\n")?;
    fs::write(s.doc(), r#"{"a":30,"b":40,"extra":true}"#)?;
    let plan = s.run(&["plan"], 3)?;
    let atom = &plan["shared"][s.doc().to_str().context("expected a UTF-8 fixture path")?]["atoms"]
        [r#"{"Field":["a"]}"#];
    let id = atom["id"].as_str().context("expected a string")?;
    s.run(&["adopt", "u", "--only", id, "--from-local"], 0)?;
    s.run(&["apply", "u", "--only", id], 0)?;
    assert_eq!(
        serde_json::from_str::<Value>(&s.text()?)?,
        json!({"a":1,"b":40,"extra":true})
    );
    s.run(&["plan"], 3)?;
    Ok(())
}
#[test]
fn toml_array_of_tables_retains_row_metadata_and_comments() -> anyhow::Result<()> {
    let s = Site::new()?;
    s.patch("toml","[[resources.lists]]\npath=['tasks']\nmode='merge_by'\nmatch_key='id'\nvalues=[{id='old',enabled=true},{id='created',enabled=true}]\n")?;
    let before = "[[tasks]]\nid = 'old' # existing row\nlabel = 'mine'\n";
    fs::write(s.doc(), before)?;
    s.run(&["apply"], 0)?;
    assert!(s.text()?.contains("id = 'old' # existing row"));
    s.unit("")?;
    s.run(&["apply"], 0)?;
    assert_eq!(s.text()?, before);
    Ok(())
}
#[test]
fn historical_lines_migrate_in_place_and_pull_a_literal_block() -> anyhow::Result<()> {
    let s = Site::new()?;
    let block = "[[resources]]\ntype='block'\ndirection='two_way'\ntarget='${home}/settings'\nlock_strategy={file='${home}/app.lock'}\nmarker='current'\ncontent='export X=1'\nlegacy_markers=['previous']\nadopt_lines=['export X=1']\n";
    for legacy in [
        "# >>> previous\r\nexport X=1\r\n# <<< previous",
        "export X=1",
    ] {
        let case = Site::new()?;
        case.unit(&block.replace("content='export X=1'", "content='export X=9'"))?;
        fs::write(
            case.doc(),
            format!("\u{feff}before\r\n{legacy}\r\nafter\r\n"),
        )?;
        case.run(&["apply"], 0)?;
        let expected =
            "\u{feff}before\r\n# >>> current\r\nexport X=9\r\n# <<< current\r\nafter\r\n";
        assert_eq!(case.text()?, expected);
        fs::write(case.doc(), expected.replace("X=9", "X=2"))?;
        case.run(&["pull", "u"], 0)?;
        case.run(&["status"], 0)?;
        assert!(fs::read_to_string(case.repo.join("u/unit.toml"))?.contains("X=2"));
    }
    s.unit(block)?;
    let ambiguous = "export X=1\nkeep\nexport X=1\n";
    fs::write(s.doc(), ambiguous)?;
    s.run(&["apply"], 3)?;
    assert_eq!(s.text()?, ambiguous);
    Ok(())
}
#[test]
fn patch_if_missing_skip_defers_until_target_exists() -> anyhow::Result<()> {
    let s = Site::new()?;
    s.unit(
        "[[resources]]\ntype='patch'\ndirection='one_way'\nformat='json'\ntarget='${home}/settings'\nif_missing='skip'\n[resources.set]\nflags.enabled = true\n",
    )?;
    let status = s.run(&["--json", "status"], 0)?;
    assert_eq!(status["items"][0]["status"], "skipped");
    s.run(&["--json", "apply"], 0)?;
    assert!(!s.doc().exists());
    assert!(!s.state.join("situ/repos/demo.json").exists());

    fs::write(s.doc(), r#"{"existing": 1}"#)?;
    s.run(&["--json", "status"], 2)?;
    s.run(&["--json", "apply"], 0)?;
    assert_eq!(
        serde_json::from_str::<Value>(&s.text()?)?,
        json!({"existing": 1, "flags": {"enabled": true}})
    );
    s.run(&["--json", "status"], 0)?;

    // If the application removes its own file later, keep skipping without recreating a stub.
    fs::remove_file(s.doc())?;
    let skipped = s.run(&["--json", "status"], 0)?;
    assert_eq!(skipped["items"][0]["status"], "skipped");
    s.run(&["--json", "apply"], 0)?;
    assert!(!s.doc().exists());
    Ok(())
}

#[test]
fn block_allows_shell_herestring_and_ini_patch_preserves_comments_and_privacy() -> anyhow::Result<()>
{
    let s = Site::new()?;
    let rc = s.home.join("zshrc");
    let gitcfg = s.home.join("gitconfig");
    fs::write(&gitcfg, "# top\n[user]\n\tname = Old\n\t; keep\n")?;
    s.unit(
        r#"[[resources]]
type='block'
target='${home}/zshrc'
marker='shell'
content='read -r upper <<< "$input"'
[[resources]]
type='patch'
format='ini'
target='${home}/gitconfig'
sensitive=true
private=true
[resources.set.user]
name='New'
email='new@example.com'
"#,
    )?;
    let plan = s.run(&["--json", "plan", "--diff", "--prefer-repo", "u"], 0)?;
    let diffs = plan["diffs"].as_array().context("expected an array")?;
    assert!(
        diffs
            .iter()
            .any(|d| d["target"] == gitcfg.to_string_lossy().as_ref() && d["redacted"] == true),
        "{plan}"
    );
    assert!(
        diffs
            .iter()
            .any(|d| d["target"] == rc.to_string_lossy().as_ref()
                && d["unified"]
                    .as_str()
                    .is_some_and(|u| u.contains("read -r upper <<<"))),
        "{plan}"
    );
    assert!(!plan.to_string().contains("new@example.com"));
    s.run(&["--json", "apply", "--prefer-repo", "u"], 0)?;
    assert!(fs::read_to_string(&rc)?.contains("read -r upper <<< \"$input\""));
    let updated = fs::read_to_string(&gitcfg)?;
    assert!(updated.contains("# top"));
    assert!(updated.contains("; keep"));
    assert!(updated.contains("\tname = New"));
    assert!(updated.contains("\temail = new@example.com"));
    assert!(situ_pal::is_private(&gitcfg)?);
    Ok(())
}

#[test]
fn lock_strategy_create_creates_lock_only_on_write_and_respects_contention() -> anyhow::Result<()> {
    let s = Site::new()?;
    let lock_path = s.home.join("nested/app.lock");
    s.unit(
        r"[[resources]]
type='patch'
direction='two_way'
format='json'
target='${home}/settings'
lock_strategy={file='${home}/nested/app.lock', create=true}
[resources.set]
enabled = true
",
    )?;
    fs::write(s.doc(), r#"{"extra": 1}"#)?;

    // Read-only plan must not create the missing lock file.
    s.run(&["--json", "plan"], 0)?;
    assert!(!lock_path.exists());

    // Apply creates and locks the file, then applies the patch.
    s.run(&["--json", "apply"], 0)?;
    assert!(lock_path.is_file());
    assert_eq!(
        serde_json::from_str::<Value>(&s.text()?)?,
        json!({"extra": 1, "enabled": true})
    );

    // An exclusive lock held by another writer blocks apply without modifying the target.
    let held = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .open(&lock_path)?;
    held.try_lock()?;
    s.unit(
        r"[[resources]]
type='patch'
direction='two_way'
format='json'
target='${home}/settings'
lock_strategy={file='${home}/nested/app.lock', create=true}
[resources.set]
enabled = false
",
    )?;
    let busy = s.run(&["--json", "apply"], 3)?;
    assert_eq!(busy["code"], "E_SHARED_LOCK_BUSY");
    assert_eq!(
        serde_json::from_str::<Value>(&s.text()?)?,
        json!({"extra": 1, "enabled": true})
    );
    drop(held);
    s.run(&["--json", "apply"], 0)?;
    assert_eq!(
        serde_json::from_str::<Value>(&s.text()?)?,
        json!({"extra": 1, "enabled": false})
    );
    Ok(())
}

fn entry_ids(entries: &Value) -> anyhow::Result<Vec<&str>> {
    entries
        .as_array()
        .context("expected an array")?
        .iter()
        .map(|entry| entry["id"].as_str())
        .collect::<Option<_>>()
        .context("expected string IDs")
}

#[test]
fn merge_by_declared_first_orders_managed_entries_preserves_extra_and_pulls_fields()
-> anyhow::Result<()> {
    let s = Site::new()?;
    s.patch(
        "jsonc",
        r"[[resources.lists]]
path=['providers']
mode='merge_by'
match_key='id'
order='declared_first'
values=[
  {id='codex', enabled=true},
  {id='copilot', enabled=true},
]
",
    )?;
    fs::write(
        s.doc(),
        "{\n  \"providers\": [\n    {\"id\": \"local-extra\", \"token\": \"keep\"},\n    {\"id\": \"copilot\", \"enabled\": true, \"cookie\": \"x\"},\n    {\"id\": \"codex\", \"enabled\": true}\n  ]\n}\n",
    )?;

    // First apply on an out-of-order existing array requires explicit resolution.
    s.run(&["--json", "plan"], 3)?;
    s.run(&["--json", "apply", "--prefer-repo"], 0)?;
    let doc: Value = serde_json::from_str(&s.text()?)?;
    let ids = entry_ids(&doc["providers"])?;
    assert_eq!(ids, vec!["codex", "copilot", "local-extra"]);
    assert_eq!(doc["providers"][1]["cookie"], "x");
    assert_eq!(doc["providers"][2]["token"], "keep");
    s.run(&["--json", "status"], 0)?;

    // Appending an undeclared local provider does not trigger order drift.
    let mut updated = doc.clone();
    updated["providers"]
        .as_array_mut()
        .context("missing expected item")?
        .push(json!({"id": "another-local", "enabled": false}));
    fs::write(s.doc(), serde_json::to_string_pretty(&updated)?)?;
    s.run(&["--json", "status"], 0)?;

    // Adding a new declared provider inserts it in declared order before undeclared items.
    s.patch(
        "jsonc",
        r"[[resources.lists]]
path=['providers']
mode='merge_by'
match_key='id'
order='declared_first'
values=[
  {id='codex', enabled=true},
  {id='antigravity', enabled=true},
  {id='copilot', enabled=true},
]
",
    )?;
    s.run(&["--json", "apply"], 0)?;
    let after_add: Value = serde_json::from_str(&s.text()?)?;
    let ids = entry_ids(&after_add["providers"])?;
    assert_eq!(
        ids,
        vec![
            "codex",
            "antigravity",
            "copilot",
            "local-extra",
            "another-local"
        ]
    );

    // Pulling a local field edit updates only that field cleanly.
    let mut edited = after_add.clone();
    edited["providers"][0]["enabled"] = json!(false);
    fs::write(s.doc(), serde_json::to_string_pretty(&edited)?)?;
    s.run(&["--json", "pull", "u", "--only-drift"], 0)?;
    assert!(fs::read_to_string(s.repo.join("u/unit.toml"))?.contains("id='codex', enabled=false"));
    s.run(&["--json", "status"], 0)?;

    // Reordering managed entries locally triggers local drift rather than silent overwrite.
    let mut swapped = edited.clone();
    swapped["providers"]
        .as_array_mut()
        .context("missing expected item")?
        .swap(0, 1);
    fs::write(s.doc(), serde_json::to_string_pretty(&swapped)?)?;
    s.run(&["--json", "plan"], 3)?;
    s.run(&["--json", "apply", "--prefer-repo"], 0)?;
    let restored: Value = serde_json::from_str(&s.text()?)?;
    let ids = entry_ids(&restored["providers"])?;
    assert_eq!(
        ids,
        vec![
            "codex",
            "antigravity",
            "copilot",
            "local-extra",
            "another-local"
        ]
    );
    Ok(())
}

#[test]
fn merge_by_declared_first_orders_toml_array_of_tables_preserving_extra() -> anyhow::Result<()> {
    let s = Site::new()?;
    s.patch(
        "toml",
        r"[[resources.lists]]
path=['tasks']
mode='merge_by'
match_key='id'
order='declared_first'
values=[{id='first', enabled=true}, {id='second', enabled=false}]
",
    )?;
    fs::write(
        s.doc(),
        "[[tasks]]\nid = 'extra'\nnote = 'keep'\n\n[[tasks]]\nid = 'second'\nenabled = false\n",
    )?;
    s.run(&["--json", "apply", "--prefer-repo"], 0)?;
    let parsed: toml::Table = toml::from_str(&s.text()?)?;
    let ids: Vec<&str> = parsed["tasks"]
        .as_array()
        .context("expected tasks")?
        .iter()
        .map(|task| task["id"].as_str())
        .collect::<Option<_>>()
        .context("expected string IDs")?;
    assert_eq!(ids, vec!["first", "second", "extra"]);
    assert_eq!(parsed["tasks"][2]["note"].as_str(), Some("keep"));
    s.run(&["--json", "status"], 0)?;
    Ok(())
}
